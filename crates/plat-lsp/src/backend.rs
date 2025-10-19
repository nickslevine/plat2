use crate::document::DocumentStore;
use plat_ast::*;
use plat_diags::DiagnosticError;
use plat_fmt::Formatter;
use plat_hir::TypeChecker;
use plat_lexer::{IntType, Lexer, Span, Token};
use plat_modules::ModuleResolver;
use plat_parser::Parser;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

/// Represents a parsed document in the workspace cache
#[derive(Debug, Clone)]
struct CachedDocument {
    /// File URI
    uri: Url,
    /// File path
    path: PathBuf,
    /// Parsed AST
    ast: Program,
    /// Source content
    content: String,
}

/// Workspace-wide cache of parsed documents
#[derive(Clone)]
struct WorkspaceCache {
    /// Map of file URI to parsed document
    documents: HashMap<String, CachedDocument>,
    /// Module resolver for finding files
    module_resolver: Option<Arc<RwLock<ModuleResolver>>>,
    /// Workspace root directory
    workspace_root: Option<PathBuf>,
}

impl std::fmt::Debug for WorkspaceCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceCache")
            .field("documents", &self.documents.len())
            .field("workspace_root", &self.workspace_root)
            .finish()
    }
}

impl WorkspaceCache {
    fn new() -> Self {
        Self {
            documents: HashMap::new(),
            module_resolver: None,
            workspace_root: None,
        }
    }

    /// Initialize the workspace cache with root directory
    fn init(&mut self, workspace_root: PathBuf) {
        self.workspace_root = Some(workspace_root.clone());

        // Create module resolver with workspace root and stdlib directory
        let stdlib_dir = workspace_root.join("stdlib");
        let resolver = ModuleResolver::new(workspace_root, stdlib_dir);
        self.module_resolver = Some(Arc::new(RwLock::new(resolver)));
    }

    /// Get a cached document by URI
    fn get(&self, uri: &str) -> Option<&CachedDocument> {
        self.documents.get(uri)
    }

    /// Add or update a document in the cache
    fn insert(&mut self, uri: String, doc: CachedDocument) {
        self.documents.insert(uri, doc);
    }

    /// Remove a document from the cache
    fn remove(&mut self, uri: &str) {
        self.documents.remove(uri);
    }
}

#[derive(Debug)]
pub struct PlatLanguageServer {
    client: Client,
    documents: DocumentStore,
    workspace_cache: Arc<RwLock<WorkspaceCache>>,
}

impl PlatLanguageServer {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: DocumentStore::new(),
            workspace_cache: Arc::new(RwLock::new(WorkspaceCache::new())),
        }
    }

    /// Convert a DiagnosticError to LSP Diagnostic
    fn diagnostic_error_to_lsp(&self, error: DiagnosticError, _filename: &str) -> Diagnostic {
        match error {
            DiagnosticError::Syntax(msg) | DiagnosticError::Type(msg) | DiagnosticError::Runtime(msg) => {
                // For simple errors without position, report at line 0
                Diagnostic {
                    range: Range {
                        start: Position { line: 0, character: 0 },
                        end: Position { line: 0, character: 1 },
                    },
                    severity: Some(DiagnosticSeverity::ERROR),
                    source: Some("plat".to_string()),
                    message: msg,
                    ..Default::default()
                }
            }
            DiagnosticError::Rich(diag) => {
                // Convert rich diagnostic to LSP diagnostic
                let span = diag.primary_label.span;
                Diagnostic {
                    range: Range {
                        start: Position {
                            line: (span.start.saturating_sub(1)) as u32,
                            character: 0, // We don't have column info readily available
                        },
                        end: Position {
                            line: (span.end.saturating_sub(1)) as u32,
                            character: 80, // Arbitrary end position
                        },
                    },
                    severity: Some(DiagnosticSeverity::ERROR),
                    source: Some("plat".to_string()),
                    message: diag.message,
                    ..Default::default()
                }
            }
        }
    }

    /// Parse a document and return diagnostics
    async fn validate_document(&self, uri: &Url) -> Vec<Diagnostic> {
        let Some(doc) = self.documents.get(uri).await else {
            return vec![];
        };

        let filename = uri.path();

        // Try to parse the document
        match Parser::with_filename(&doc.content, filename) {
            Ok(parser) => {
                // Parsing succeeded, now try to get the AST
                match parser.parse() {
                    Ok(mut ast) => {
                        // Successfully parsed - now run semantic analysis (HIR type checking)
                        // For LSP, we don't require a main function (file might be a library or incomplete)
                        let type_checker = TypeChecker::new()
                            .with_lsp_mode()
                            .with_filename(filename);

                        match type_checker.check_program(&mut ast) {
                            Ok(_) => {
                                // Type checking succeeded - no errors
                                vec![]
                            }
                            Err(error) => {
                                // Type checking error - report it
                                vec![self.diagnostic_error_to_lsp(error, filename)]
                            }
                        }
                    }
                    Err(error) => {
                        // Parser error
                        vec![self.diagnostic_error_to_lsp(error, filename)]
                    }
                }
            }
            Err(error) => {
                // Lexer or parser creation error
                vec![self.diagnostic_error_to_lsp(error, filename)]
            }
        }
    }

    /// Publish diagnostics for a document
    async fn publish_diagnostics(&self, uri: Url) {
        let diagnostics = self.validate_document(&uri).await;

        let version = self.documents.get(&uri).await.map(|doc| doc.version);

        self.client
            .publish_diagnostics(uri, diagnostics, version)
            .await;
    }

    /// Build semantic tokens from AST
    async fn build_semantic_tokens(&self, uri: &Url) -> Option<SemanticTokensResult> {
        let doc = self.documents.get(uri).await?;
        let filename = uri.path();

        // Parse the document
        let parser = Parser::with_filename(&doc.content, filename).ok()?;
        let ast = parser.parse().ok()?;

        let mut builder = SemanticTokenBuilder::new(&doc.content);

        // First, add comment tokens by tokenizing the source
        let lexer = Lexer::with_filename(&doc.content, filename);
        if let Ok(tokens) = lexer.tokenize() {
            for token_with_span in tokens {
                match &token_with_span.token {
                    Token::LineComment(_) | Token::BlockComment(_) => {
                        builder.add_token(&token_with_span.span, SemanticTokenBuilder::COMMENT, 0);
                    }
                    _ => {}
                }
            }
        }

        // Then visit the AST for all other tokens
        builder.visit_program(&ast);

        Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data: builder.build(),
        }))
    }

    /// Find definition location for symbol at position
    async fn find_definition(&self, uri: &Url, position: Position) -> Option<Location> {
        let doc = self.documents.get(uri).await?;
        let filename = uri.path();

        // Parse the document
        let parser = Parser::with_filename(&doc.content, filename).ok()?;
        let ast = parser.parse().ok()?;

        // Convert LSP position to byte offset
        let offset = position_to_offset(&doc.content, position)?;

        // Build symbol table
        let mut symbol_table = SymbolTable::new();
        symbol_table.set_source(doc.content.clone());
        symbol_table.build_from_ast(&ast, uri.clone());

        // Find identifier at cursor position
        let mut finder = IdentifierFinder::new(offset);
        finder.visit_program(&ast);

        let identifier = finder.found_identifier?;

        // Try to find in current file first
        if let Some(definition) = symbol_table.lookup(&identifier) {
            return Some(Location {
                uri: definition.uri.clone(),
                range: definition.range.clone(),
            });
        }

        // If not found in current file, search imported modules
        let file_path = PathBuf::from(filename);
        self.find_definition_in_imports(&identifier, &ast.use_decls, &file_path).await
    }

    /// Get hover information for symbol at position
    async fn get_hover(&self, uri: &Url, position: Position) -> Option<Hover> {
        let doc = self.documents.get(uri).await?;
        let filename = uri.path();

        // Parse the document
        let parser = Parser::with_filename(&doc.content, filename).ok()?;
        let ast = parser.parse().ok()?;

        // Convert LSP position to byte offset
        let offset = position_to_offset(&doc.content, position)?;

        // First, try to find local symbols (variables and parameters)
        let mut local_finder = LocalSymbolFinder::new(offset);
        local_finder.visit_program(&ast);

        if let Some(local_symbol) = local_finder.found_symbol {
            // Found a local symbol
            let hover_info = HoverInfoBuilder::format_local_symbol(&local_symbol);
            return Some(Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: hover_info,
                }),
                range: None,
            });
        }

        // Fall back to top-level symbols (functions, classes, enums)
        let mut finder = IdentifierFinder::new(offset);
        finder.visit_program(&ast);

        let identifier = finder.found_identifier?;

        // Try to find in current file first
        if let Some(hover_info) = HoverInfoBuilder::find_symbol_info(&ast, &identifier) {
            return Some(Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: hover_info,
                }),
                range: None,
            });
        }

        // If not found in current file, search imported modules
        let file_path = PathBuf::from(filename);
        if let Some(hover_info) = self.find_symbol_in_imports(&identifier, &ast.use_decls, &file_path).await {
            return Some(Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: hover_info,
                }),
                range: None,
            });
        }

        None
    }

    /// Index all .plat files in the workspace
    async fn index_workspace(
        cache: Arc<RwLock<WorkspaceCache>>,
        workspace_root: PathBuf,
    ) -> anyhow::Result<()> {
        use std::fs;

        // Find all .plat files recursively
        let plat_files = Self::find_plat_files(&workspace_root)?;

        for file_path in plat_files {
            // Skip if we can't read the file
            let content = match fs::read_to_string(&file_path) {
                Ok(c) => c,
                Err(_) => continue,
            };

            // Parse the file
            let filename = file_path.to_str().unwrap_or("");
            let parser = match Parser::with_filename(&content, filename) {
                Ok(p) => p,
                Err(_) => continue,
            };

            let ast = match parser.parse() {
                Ok(a) => a,
                Err(_) => continue,
            };

            // Create URI from file path
            let uri = match Url::from_file_path(&file_path) {
                Ok(u) => u,
                Err(_) => continue,
            };

            // Store in cache
            let cached_doc = CachedDocument {
                uri: uri.clone(),
                path: file_path.clone(),
                ast,
                content,
            };

            let mut cache_guard = cache.write().await;
            cache_guard.insert(uri.to_string(), cached_doc);

            // Register module with resolver if this file has a module declaration
            // This will be used for cross-module resolution
            // We'll handle this later in the module resolution step
        }

        Ok(())
    }

    /// Recursively find all .plat files in a directory
    fn find_plat_files(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
        use std::fs;

        let mut plat_files = Vec::new();

        if !dir.is_dir() {
            return Ok(plat_files);
        }

        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();

            if path.is_dir() {
                // Skip hidden directories and target/build directories
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with('.') || name == "target" || name == "build" {
                        continue;
                    }
                }
                // Recursively search subdirectories
                plat_files.extend(Self::find_plat_files(&path)?);
            } else if path.extension().and_then(|e| e.to_str()) == Some("plat") {
                plat_files.push(path);
            }
        }

        Ok(plat_files)
    }

    /// Update a single file in the workspace cache
    async fn update_workspace_cache(&self, uri: &Url, content: &str) {
        let filename = uri.path();

        // Try to parse the file
        let parser = match Parser::with_filename(content, filename) {
            Ok(p) => p,
            Err(_) => return, // Can't parse, skip cache update
        };

        let ast = match parser.parse() {
            Ok(a) => a,
            Err(_) => return, // Parse error, skip cache update
        };

        // Get file path
        let file_path = match uri.to_file_path() {
            Ok(p) => p,
            Err(_) => return,
        };

        // Update cache
        let cached_doc = CachedDocument {
            uri: uri.clone(),
            path: file_path,
            ast,
            content: content.to_string(),
        };

        let mut cache = self.workspace_cache.write().await;
        cache.insert(uri.to_string(), cached_doc);
    }

    /// Search for a symbol in imported modules
    async fn find_symbol_in_imports(
        &self,
        identifier: &str,
        use_decls: &[UseDecl],
        current_file_path: &Path,
    ) -> Option<String> {
        let cache = self.workspace_cache.read().await;

        // Get workspace root
        let workspace_root = cache.workspace_root.as_ref()?;

        for use_decl in use_decls {
            // Convert use declaration to module path (e.g., ["std", "net"] -> "std::net")
            let module_path = use_decl.path.join("::");

            // Resolve module path to file path
            let module_file_path = if module_path.starts_with("std::") {
                // Standard library module
                let stdlib_dir = workspace_root.join("stdlib");
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = stdlib_dir;
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            } else {
                // User module - resolve relative to current file's directory
                let current_dir = current_file_path.parent()?;
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = current_dir.to_path_buf();
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            };

            // Check if this module is in the cache
            let module_uri = Url::from_file_path(&module_file_path).ok()?;
            if let Some(cached_doc) = cache.get(&module_uri.to_string()) {
                // Search for the symbol in this module's AST
                if let Some(hover_info) = HoverInfoBuilder::find_symbol_info(&cached_doc.ast, identifier) {
                    return Some(hover_info);
                }
            }
        }

        None
    }

    /// Search for a symbol definition in imported modules
    async fn find_definition_in_imports(
        &self,
        identifier: &str,
        use_decls: &[UseDecl],
        current_file_path: &Path,
    ) -> Option<Location> {
        let cache = self.workspace_cache.read().await;

        // Get workspace root
        let workspace_root = cache.workspace_root.as_ref()?;

        for use_decl in use_decls {
            // Convert use declaration to module path (e.g., ["std", "net"] -> "std::net")
            let module_path = use_decl.path.join("::");

            // Resolve module path to file path
            let module_file_path = if module_path.starts_with("std::") {
                // Standard library module
                let stdlib_dir = workspace_root.join("stdlib");
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = stdlib_dir;
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            } else {
                // User module - resolve relative to current file's directory
                let current_dir = current_file_path.parent()?;
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = current_dir.to_path_buf();
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            };

            // Check if this module is in the cache
            let module_uri = Url::from_file_path(&module_file_path).ok()?;
            if let Some(cached_doc) = cache.get(&module_uri.to_string()) {
                // Build symbol table from the cached module's AST
                let mut symbol_table = SymbolTable::new();
                symbol_table.set_source(cached_doc.content.clone());
                symbol_table.build_from_ast(&cached_doc.ast, module_uri.clone());

                // Look up the symbol in this module
                if let Some(definition) = symbol_table.lookup(identifier) {
                    return Some(Location {
                        uri: definition.uri.clone(),
                        range: definition.range.clone(),
                    });
                }
            }
        }

        None
    }

    /// Get symbol completions from imported modules
    async fn get_imported_symbol_completions(
        &self,
        use_decls: &[UseDecl],
        current_file_path: &Path,
    ) -> Vec<CompletionItem> {
        let mut items = Vec::new();
        let cache = self.workspace_cache.read().await;

        // Get workspace root
        let Some(workspace_root) = cache.workspace_root.as_ref() else {
            return items;
        };

        for use_decl in use_decls {
            // Convert use declaration to module path (e.g., ["std", "net"] -> "std::net")
            let module_path = use_decl.path.join("::");

            // Resolve module path to file path
            let module_file_path = if module_path.starts_with("std::") {
                // Standard library module
                let stdlib_dir = workspace_root.join("stdlib");
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = stdlib_dir;
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            } else {
                // User module - resolve relative to current file's directory
                let Some(current_dir) = current_file_path.parent() else {
                    continue;
                };
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = current_dir.to_path_buf();
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            };

            // Check if this module is in the cache
            let Ok(module_uri) = Url::from_file_path(&module_file_path) else {
                continue;
            };
            if let Some(cached_doc) = cache.get(&module_uri.to_string()) {
                // Get symbol completions from this module's AST
                items.extend(Self::get_symbol_completions(&cached_doc.ast));
            }
        }

        items
    }

    /// Find signature help from imported modules
    async fn find_signature_in_imports(
        &self,
        function_name: &str,
        use_decls: &[UseDecl],
        current_file_path: &Path,
    ) -> Option<SignatureInformation> {
        let cache = self.workspace_cache.read().await;

        // Get workspace root
        let workspace_root = cache.workspace_root.as_ref()?;

        for use_decl in use_decls {
            // Convert use declaration to module path (e.g., ["std", "net"] -> "std::net")
            let module_path = use_decl.path.join("::");

            // Resolve module path to file path
            let module_file_path = if module_path.starts_with("std::") {
                // Standard library module
                let stdlib_dir = workspace_root.join("stdlib");
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = stdlib_dir;
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            } else {
                // User module - resolve relative to current file's directory
                let current_dir = current_file_path.parent()?;
                let parts: Vec<&str> = module_path.split("::").collect();
                let mut file_path = current_dir.to_path_buf();
                for part in &parts {
                    file_path.push(part);
                }
                file_path.set_extension("plat");
                file_path
            };

            // Check if this module is in the cache
            let module_uri = Url::from_file_path(&module_file_path).ok()?;
            if let Some(cached_doc) = cache.get(&module_uri.to_string()) {
                // Search for the function signature in this module's AST
                if let Some(signature) = SignatureHelpBuilder::find_function_signature(&cached_doc.ast, function_name) {
                    return Some(signature);
                }
            }
        }

        None
    }

    /// Get completions for position
    async fn get_completions(&self, uri: &Url, position: Position) -> Option<CompletionResponse> {
        let doc = self.documents.get(uri).await?;
        let filename = uri.path();

        // Parse the document (best effort - may have errors)
        let parser = Parser::with_filename(&doc.content, filename).ok()?;
        let ast = parser.parse().ok();

        // Get the text before the cursor to determine context
        let offset = position_to_offset(&doc.content, position)?;
        let text_before_cursor = &doc.content[..offset];

        // Check what triggered the completion
        let context = CompletionContext::from_text(text_before_cursor);

        let mut items = Vec::new();

        match context {
            CompletionContext::AfterDot => {
                // Method completions - provide common List/Dict/Set/String methods
                items.extend(Self::get_method_completions());
            }
            CompletionContext::AfterDoubleColon => {
                // Namespace completions - provide enum variants and static methods
                if let Some(ast) = &ast {
                    items.extend(Self::get_namespace_completions(ast));
                }
            }
            CompletionContext::Normal => {
                // General completions: keywords + symbols
                items.extend(Self::get_keyword_completions());

                if let Some(ast) = &ast {
                    // Add symbols from current file
                    items.extend(Self::get_symbol_completions(ast));

                    // Add symbols from imported modules
                    let file_path = PathBuf::from(filename);
                    items.extend(self.get_imported_symbol_completions(&ast.use_decls, &file_path).await);
                }
            }
        }

        Some(CompletionResponse::Array(items))
    }

    /// Get document symbols (outline view)
    async fn get_document_symbols(&self, uri: &Url) -> Option<DocumentSymbolResponse> {
        let doc = self.documents.get(uri).await?;
        let filename = uri.path();

        // Parse the document
        let parser = Parser::with_filename(&doc.content, filename).ok()?;
        let ast = parser.parse().ok()?;

        let mut builder = DocumentSymbolBuilder::new(&doc.content);
        let symbols = builder.build_symbols(&ast);

        Some(DocumentSymbolResponse::Nested(symbols))
    }

    /// Get signature help for function at position
    async fn get_signature_help(&self, uri: &Url, position: Position) -> Option<SignatureHelp> {
        let doc = self.documents.get(uri).await?;
        let filename = uri.path();

        // Parse the document (best effort - may have errors)
        let parser = Parser::with_filename(&doc.content, filename).ok()?;
        let ast = parser.parse().ok()?;

        // Convert LSP position to byte offset
        let offset = position_to_offset(&doc.content, position)?;

        // Find the function call context at cursor position
        let call_context = Self::find_call_context(&doc.content, offset)?;

        // Try to find the function signature in the current file first
        let signature_info = if let Some(sig) = SignatureHelpBuilder::find_function_signature(&ast, &call_context.function_name) {
            sig
        } else {
            // If not found in current file, search imported modules
            let file_path = PathBuf::from(filename);
            self.find_signature_in_imports(&call_context.function_name, &ast.use_decls, &file_path).await?
        };

        Some(SignatureHelp {
            signatures: vec![signature_info],
            active_signature: Some(0),
            active_parameter: Some(call_context.active_parameter as u32),
        })
    }

    /// Find the function call context at cursor position
    /// Returns the function name and the active parameter index
    fn find_call_context(source: &str, offset: usize) -> Option<CallContext> {
        // Walk backwards from the cursor to find the opening parenthesis
        // Count commas to determine which parameter we're on
        let mut paren_depth = 0;
        let mut comma_count = 0;
        let mut func_name_end = None;

        // First, find the opening '(' and count commas
        for (i, ch) in source[..offset].char_indices().rev() {
            match ch {
                ')' => paren_depth += 1,
                '(' => {
                    if paren_depth == 0 {
                        // Found the opening paren for our call
                        func_name_end = Some(i);
                        break;
                    } else {
                        paren_depth -= 1;
                    }
                }
                ',' if paren_depth == 0 => {
                    comma_count += 1;
                }
                _ => {}
            }
        }

        let func_name_end = func_name_end?;

        // Now extract the function name before the '('
        // Walk backwards from '(' to find the start of the identifier
        let before_paren = &source[..func_name_end];
        let func_name_start = before_paren
            .char_indices()
            .rev()
            .take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_')
            .last()
            .map(|(i, _)| i)?;

        let function_name = before_paren[func_name_start..].trim().to_string();

        Some(CallContext {
            function_name,
            active_parameter: comma_count,
        })
    }

    /// Get code actions for a range
    async fn get_code_actions(&self, uri: &Url, range: Range) -> Option<Vec<CodeActionOrCommand>> {
        let doc = self.documents.get(uri).await?;
        let filename = uri.path();

        // Parse the document
        let parser = Parser::with_filename(&doc.content, filename).ok()?;
        let ast = parser.parse().ok()?;

        let mut actions = Vec::new();

        // Find let/var statements at the given position
        let start_offset = position_to_offset(&doc.content, range.start)?;
        let end_offset = position_to_offset(&doc.content, range.end)?;

        // Search for let/var statements that overlap with the range
        let mut finder = LetVarFinder::new(start_offset, end_offset);
        finder.visit_program(&ast);

        // Search for string concatenations that overlap with the range
        let mut concat_finder = StringConcatFinder::new(start_offset, end_offset);
        concat_finder.visit_program(&ast);

        // Search for private symbols that could be made public
        let mut private_finder = PrivateSymbolFinder::new(start_offset, end_offset);
        private_finder.visit_program(&ast);

        // Search for unreachable code (statements after return)
        let mut unreachable_finder = UnreachableCodeFinder::new(start_offset, end_offset);
        unreachable_finder.visit_program(&ast);

        // Search for missing field initializations in init()
        let mut field_init_finder = MissingFieldInitFinder::new(start_offset, end_offset);
        field_init_finder.visit_program(&ast);

        // Search for functions with missing return statements
        let mut return_finder = MissingReturnFinder::new(start_offset, end_offset);
        return_finder.visit_program(&ast);

        // Search for incomplete match expressions (missing enum variant arms)
        let mut match_finder = MissingMatchArmsFinder::new(start_offset, end_offset);
        match_finder.visit_program(&ast);

        // Search for unused imports
        let mut imports_finder = UnusedImportsFinder::new(start_offset, end_offset);
        imports_finder.visit_program(&ast);

        // Search for type mismatches that can be fixed with cast()
        let mut type_mismatch_finder = TypeMismatchFinder::new(start_offset, end_offset);
        type_mismatch_finder.visit_program(&ast);

        // Search for imports that can be organized
        let mut organize_imports_finder = OrganizeImportsFinder::new(start_offset, end_offset);
        organize_imports_finder.visit_program(&ast);

        // Search for expressions that can be extracted to variables
        let mut expression_extractor = ExpressionExtractor::new(start_offset, end_offset);
        expression_extractor.visit_program(&ast);

        // Search for class fields that can have getter/setter methods generated
        let mut getter_setter_finder = GetterSetterFinder::new(start_offset, end_offset);
        getter_setter_finder.visit_program(&ast);

        // Search for variables that can be inlined
        let mut inline_variable_finder = InlineVariableFinder::new(start_offset, end_offset);
        inline_variable_finder.visit_program(&ast);

        // Search for classes missing virtual method implementations
        let mut virtual_methods_finder = MissingVirtualMethodsFinder::new(start_offset, end_offset);
        virtual_methods_finder.visit_program(&ast);

        // Search for public functions that could have tests generated
        let mut test_generator_finder = TestGeneratorFinder::new(start_offset, end_offset);
        test_generator_finder.visit_program(&ast);

        // Convert let to var
        for (name, span, _) in &finder.let_statements {
            let _range = span_to_range(&doc.content, span);

            // Find the exact position of "let" keyword in the source
            let let_start = span.start;
            let let_end = let_start + 3; // "let" is 3 characters
            let let_range = Range {
                start: offset_to_position(&doc.content, let_start),
                end: offset_to_position(&doc.content, let_end),
            };

            let action = CodeAction {
                title: format!("Convert '{}' to mutable (var)", name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: let_range,
                            new_text: "var".to_string(),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Convert var to let
        for (name, span, _) in &finder.var_statements {
            let _range = span_to_range(&doc.content, span);

            // Find the exact position of "var" keyword in the source
            let var_start = span.start;
            let var_end = var_start + 3; // "var" is 3 characters
            let var_range = Range {
                start: offset_to_position(&doc.content, var_start),
                end: offset_to_position(&doc.content, var_end),
            };

            let action = CodeAction {
                title: format!("Convert '{}' to immutable (let)", name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: var_range,
                            new_text: "let".to_string(),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Convert string concatenations to interpolation
        for concat in &concat_finder.concatenations {
            let action = CodeAction {
                title: "Convert to string interpolation".to_string(),
                kind: Some(CodeActionKind::REFACTOR_REWRITE),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: span_to_range(&doc.content, &concat.span),
                            new_text: concat.interpolated.clone(),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(true),  // Mark this as preferred since it's idiomatic
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Add pub keyword to private functions
        for (name, span) in &private_finder.private_functions {
            let action = CodeAction {
                title: format!("Make '{}' public", name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, span.start),
                                end: offset_to_position(&doc.content, span.start),
                            },
                            new_text: "pub ".to_string(),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Add pub keyword to private classes
        for (name, span) in &private_finder.private_classes {
            let action = CodeAction {
                title: format!("Make '{}' public", name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, span.start),
                                end: offset_to_position(&doc.content, span.start),
                            },
                            new_text: "pub ".to_string(),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Add pub keyword to private enums
        for (name, span) in &private_finder.private_enums {
            let action = CodeAction {
                title: format!("Make '{}' public", name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, span.start),
                                end: offset_to_position(&doc.content, span.start),
                            },
                            new_text: "pub ".to_string(),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Remove unreachable code
        for (span, description) in &unreachable_finder.unreachable_ranges {
            let unreachable_range = span_to_range(&doc.content, span);

            let action = CodeAction {
                title: format!("Remove unreachable code ({})", description),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: unreachable_range,
                            new_text: String::new(),  // Delete the unreachable code
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(true),  // This is a clear fix
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Add missing field initializations
        for missing_init in &field_init_finder.missing_inits {
            // Generate default value for the type
            let default_value = Self::get_default_value_for_type(&missing_init.field_type);

            // Generate the initialization statement
            let init_statement = format!("\n    self.{} = {};", missing_init.field_name, default_value);

            let action = CodeAction {
                title: format!("Initialize field '{}'", missing_init.field_name),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, missing_init.insert_position),
                                end: offset_to_position(&doc.content, missing_init.insert_position),
                            },
                            new_text: init_statement,
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(true),  // Missing initialization is usually a mistake
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Add missing return statements
        for missing_return in &return_finder.missing_returns {
            // Generate default value for the return type
            let default_value = Self::get_default_value_for_type(&missing_return.return_type);

            // Generate the return statement
            let return_statement = format!("\n  return {};", default_value);

            let action = CodeAction {
                title: format!("Add return statement to '{}'", missing_return.function_name),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, missing_return.insert_position),
                                end: offset_to_position(&doc.content, missing_return.insert_position),
                            },
                            new_text: return_statement,
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(true),  // Missing return is usually an error
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Generate missing match arms
        for incomplete_match in &match_finder.incomplete_matches {
            for missing_arm in &incomplete_match.missing_arms {
                // Generate the match arm code
                let arm_code = Self::generate_match_arm(&missing_arm);
                let match_arm_text = format!("\n    {}", arm_code);

                let action = CodeAction {
                    title: format!("Add missing arm '{}::{}'", missing_arm.enum_name, missing_arm.variant_name),
                    kind: Some(CodeActionKind::QUICKFIX),
                    diagnostics: None,
                    edit: Some(WorkspaceEdit {
                        changes: Some({
                            let mut changes = HashMap::new();
                            changes.insert(uri.clone(), vec![TextEdit {
                                range: Range {
                                    start: offset_to_position(&doc.content, incomplete_match.insert_position),
                                    end: offset_to_position(&doc.content, incomplete_match.insert_position),
                                },
                                new_text: match_arm_text,
                            }]);
                            changes
                        }),
                        document_changes: None,
                        change_annotations: None,
                    }),
                    command: None,
                    is_preferred: Some(true),  // Missing match arms should be fixed
                    disabled: None,
                    data: None,
                };
                actions.push(CodeActionOrCommand::CodeAction(action));
            }

            // Also offer to add ALL missing arms at once
            if incomplete_match.missing_arms.len() > 1 {
                let mut all_arms_text = String::new();
                for missing_arm in &incomplete_match.missing_arms {
                    all_arms_text.push_str("\n    ");
                    all_arms_text.push_str(&Self::generate_match_arm(missing_arm));
                }

                let action = CodeAction {
                    title: format!("Add all {} missing arms for '{}'",
                        incomplete_match.missing_arms.len(),
                        incomplete_match.enum_name),
                    kind: Some(CodeActionKind::QUICKFIX),
                    diagnostics: None,
                    edit: Some(WorkspaceEdit {
                        changes: Some({
                            let mut changes = HashMap::new();
                            changes.insert(uri.clone(), vec![TextEdit {
                                range: Range {
                                    start: offset_to_position(&doc.content, incomplete_match.insert_position),
                                    end: offset_to_position(&doc.content, incomplete_match.insert_position),
                                },
                                new_text: all_arms_text,
                            }]);
                            changes
                        }),
                        document_changes: None,
                        change_annotations: None,
                    }),
                    command: None,
                    is_preferred: Some(true),  // Adding all arms is preferred for exhaustiveness
                    disabled: None,
                    data: None,
                };
                actions.push(CodeActionOrCommand::CodeAction(action));
            }
        }

        // Remove unused imports
        for unused_import in &imports_finder.unused_imports {
            let module_path_str = unused_import.module_path.join("::");

            // Create a code action to remove the entire import line
            // We need to include the newline after the import
            let import_start = unused_import.span.start;
            let import_end = unused_import.span.end;

            // Try to find and include the newline after the import
            let text_after = &doc.content[import_end..];
            let newline_offset = if text_after.starts_with('\n') {
                1
            } else if text_after.starts_with("\r\n") {
                2
            } else {
                0
            };

            let action = CodeAction {
                title: format!("Remove unused import '{}'", module_path_str),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, import_start),
                                end: offset_to_position(&doc.content, import_end + newline_offset),
                            },
                            new_text: String::new(), // Delete the import
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(true), // Removing unused imports is a good practice
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Add cast() for type mismatches
        for mismatch in &type_mismatch_finder.mismatches {
            let value_range = Range {
                start: offset_to_position(&doc.content, mismatch.value_span.start),
                end: offset_to_position(&doc.content, mismatch.value_span.end),
            };

            // Generate cast() call
            let new_text = format!(
                "cast(value = {}, target = {})",
                mismatch.value_text,
                mismatch.expected_type
            );

            let action = CodeAction {
                title: format!("Add cast() to convert to {}", mismatch.expected_type),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: value_range,
                            new_text,
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(true), // Type casts fix type errors
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Add organize imports action if there are imports in the range
        if let Some((organized_text, span)) = organize_imports_finder.get_organized_imports() {
            let imports_range = Range {
                start: offset_to_position(&doc.content, span.start),
                end: offset_to_position(&doc.content, span.end),
            };

            let action = CodeAction {
                title: "Organize imports".to_string(),
                kind: Some(CodeActionKind::SOURCE_ORGANIZE_IMPORTS),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: imports_range,
                            new_text: organized_text,
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Extract variable refactoring
        for extractable in &expression_extractor.extractable_expressions {
            // Get the text of the expression from source
            let expr_text = &doc.content[extractable.span.start..extractable.span.end];
            let suggested_name = &extractable.suggested_name;

            // Create the variable declaration
            // We need to determine the indentation by looking at the statement line
            let stmt_line_start = doc.content[..extractable.statement_start]
                .rfind('\n')
                .map(|pos| pos + 1)
                .unwrap_or(0);

            let indentation: String = doc.content[stmt_line_start..extractable.statement_start]
                .chars()
                .take_while(|c| c.is_whitespace())
                .collect();

            // For now, we'll use "let" and let the user determine the type
            // In a future enhancement with HIR, we could infer the type
            let var_declaration = format!("{}let {}_TODO_TYPE = {};\n",
                indentation, suggested_name, expr_text);

            let action = CodeAction {
                title: format!("Extract variable '{}'", suggested_name),
                kind: Some(CodeActionKind::REFACTOR_EXTRACT),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![
                            // Insert variable declaration before the statement
                            TextEdit {
                                range: Range {
                                    start: offset_to_position(&doc.content, extractable.statement_start),
                                    end: offset_to_position(&doc.content, extractable.statement_start),
                                },
                                new_text: var_declaration,
                            },
                            // Replace the expression with the variable name
                            TextEdit {
                                range: span_to_range(&doc.content, &extractable.span),
                                new_text: suggested_name.clone(),
                            },
                        ]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Generate getter/setter methods for class fields
        for accessor in &getter_setter_finder.generatable_accessors {
            // Determine indentation (2 spaces for method inside class)
            let indentation = "  ";

            // Format the field type for the method signature
            let type_str = format_type_simple(&accessor.field_type);

            // Generate getter method
            let getter_name = format!("get_{}", accessor.field_name);
            let getter_code = format!(
                "\n{}pub fn {}(self) -> {} {{\n{}  return self.{};\n{}}}\n",
                indentation,
                getter_name,
                type_str,
                indentation,
                accessor.field_name,
                indentation
            );

            let getter_action = CodeAction {
                title: format!("Generate getter 'get_{}'", accessor.field_name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![
                            TextEdit {
                                range: Range {
                                    start: offset_to_position(&doc.content, accessor.insert_position),
                                    end: offset_to_position(&doc.content, accessor.insert_position),
                                },
                                new_text: getter_code,
                            },
                        ]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(getter_action));

            // Generate setter method only for mutable fields (var)
            if accessor.is_mutable {
                let setter_name = format!("set_{}", accessor.field_name);
                let setter_code = format!(
                    "\n{}pub fn {}(self, {}: {}) -> Int32 {{\n{}  self.{} = {};\n{}  return 0;\n{}}}\n",
                    indentation,
                    setter_name,
                    accessor.field_name,
                    type_str,
                    indentation,
                    accessor.field_name,
                    accessor.field_name,
                    indentation,
                    indentation
                );

                let setter_action = CodeAction {
                    title: format!("Generate setter 'set_{}'", accessor.field_name),
                    kind: Some(CodeActionKind::REFACTOR),
                    diagnostics: None,
                    edit: Some(WorkspaceEdit {
                        changes: Some({
                            let mut changes = HashMap::new();
                            changes.insert(uri.clone(), vec![
                                TextEdit {
                                    range: Range {
                                        start: offset_to_position(&doc.content, accessor.insert_position),
                                        end: offset_to_position(&doc.content, accessor.insert_position),
                                    },
                                    new_text: setter_code,
                                },
                            ]);
                            changes
                        }),
                        document_changes: None,
                        change_annotations: None,
                    }),
                    command: None,
                    is_preferred: Some(false),
                    disabled: None,
                    data: None,
                };
                actions.push(CodeActionOrCommand::CodeAction(setter_action));
            }
        }

        // Generate inline variable actions
        for var in &inline_variable_finder.inlineable_variables {
            // Create text edits to:
            // 1. Replace all usages with the variable's value
            // 2. Remove the variable declaration

            let mut edits = Vec::new();

            // Replace all usages with the value
            for usage_span in &var.usage_spans {
                edits.push(TextEdit {
                    range: span_to_range(&doc.content, usage_span),
                    new_text: var.value_text.clone(),
                });
            }

            // Remove the variable declaration statement
            // We need to find the line containing the statement and remove it
            // For simplicity, we'll remove from the start of the statement to the end of the line (including newline)
            let decl_start = var.statement_span.start;
            let decl_end = var.statement_span.end;

            // Find the end of the line (including newline)
            let content_bytes = doc.content.as_bytes();
            let mut line_end = decl_end;
            while line_end < content_bytes.len() && content_bytes[line_end] != b'\n' {
                line_end += 1;
            }
            if line_end < content_bytes.len() && content_bytes[line_end] == b'\n' {
                line_end += 1; // Include the newline
            }

            edits.push(TextEdit {
                range: Range {
                    start: offset_to_position(&doc.content, decl_start),
                    end: offset_to_position(&doc.content, line_end),
                },
                new_text: String::new(), // Delete the line
            });

            let action = CodeAction {
                title: format!("Inline variable '{}'", var.name),
                kind: Some(CodeActionKind::REFACTOR_INLINE),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), edits);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Generate code actions for missing virtual method implementations
        for missing in &virtual_methods_finder.missing_methods {
            let method_stub = Self::generate_override_method_stub(&missing.method);

            let action = CodeAction {
                title: format!("Implement '{}' (from parent class)", missing.method_name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, missing.insert_position),
                                end: offset_to_position(&doc.content, missing.insert_position),
                            },
                            new_text: format!("\n\n{}", method_stub),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        // Generate test from function
        for testable in &test_generator_finder.testable_functions {
            let test_block = Self::generate_test_block(&testable.function);

            let action = CodeAction {
                title: format!("Generate test for '{}'", testable.function_name),
                kind: Some(CodeActionKind::REFACTOR),
                diagnostics: None,
                edit: Some(WorkspaceEdit {
                    changes: Some({
                        let mut changes = HashMap::new();
                        changes.insert(uri.clone(), vec![TextEdit {
                            range: Range {
                                start: offset_to_position(&doc.content, testable.insert_position),
                                end: offset_to_position(&doc.content, testable.insert_position),
                            },
                            new_text: format!("\n\n{}", test_block),
                        }]);
                        changes
                    }),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                is_preferred: Some(false),
                disabled: None,
                data: None,
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }

        if actions.is_empty() {
            None
        } else {
            Some(actions)
        }
    }

    /// Generate code for a missing match arm
    fn generate_match_arm(missing_arm: &MissingArm) -> String {
        let mut arm = format!("{}::{}", missing_arm.enum_name, missing_arm.variant_name);

        // Add field bindings if the variant has fields
        if !missing_arm.field_types.is_empty() {
            arm.push('(');
            for (i, _field_type) in missing_arm.field_types.iter().enumerate() {
                if i > 0 {
                    arm.push_str(", ");
                }
                // Generate dummy binding names like _0, _1, etc.
                arm.push_str(&format!("_{}", i));
            }
            arm.push(')');
        }

        // Add the arm body (TODO placeholder)
        arm.push_str(" => {\n      // TODO: Implement\n    }");

        arm
    }

    /// Get a default value for a given type
    fn get_default_value_for_type(type_: &Type) -> String {
        match type_ {
            Type::Int8(_) | Type::Int16(_) | Type::Int32(_) | Type::Int64(_) => "0".to_string(),
            Type::Float8(_) | Type::Float16(_) | Type::Float32(_) | Type::Float64(_) => "0.0".to_string(),
            Type::Bool(_) => "false".to_string(),
            Type::String(_) => "\"\"".to_string(),
            Type::List(_, _) => "[]".to_string(),
            Type::Dict(_, _, _) => "Dict::new()".to_string(),
            Type::Set(_, _) => "Set::new()".to_string(),
            Type::Named(name, _, _) if name == "Option" => "Option::None".to_string(),
            Type::Named(name, _, _) => {
                // For custom types, try to use a constructor
                format!("{}::new()", name)
            }
        }
    }

    /// Generate an override method stub for a virtual method
    fn generate_override_method_stub(method: &Function) -> String {
        let mut stub = String::new();

        // Add indentation (2 spaces for class methods)
        stub.push_str("  ");

        // Add visibility
        if method.is_public {
            stub.push_str("pub ");
        }

        // Add override keyword
        stub.push_str("override fn ");

        // Add method name
        stub.push_str(&method.name);
        stub.push('(');

        // Add parameters
        for (i, param) in method.params.iter().enumerate() {
            if i > 0 {
                stub.push_str(", ");
            }
            stub.push_str(&param.name);
            stub.push_str(": ");
            stub.push_str(&Self::format_type(&param.ty));
        }

        stub.push(')');

        // Add return type
        if let Some(ref return_type) = method.return_type {
            stub.push_str(" -> ");
            stub.push_str(&Self::format_type(return_type));
        }

        // Add method body with TODO and super call
        stub.push_str(" {\n");
        stub.push_str("    // TODO: Implement override\n");

        // Generate a default return statement or super call
        if let Some(ref return_type) = method.return_type {
            let default_value = Self::get_default_value_for_type(return_type);
            stub.push_str(&format!("    return {};\n", default_value));
        } else {
            stub.push_str("    return 0;\n");
        }

        stub.push_str("  }");

        stub
    }

    /// Generate a test block for a function
    fn generate_test_block(function: &Function) -> String {
        let mut test_code = String::new();

        // Start test block
        test_code.push_str("test {\n");

        // Generate test function name
        let test_name = format!("test_{}", function.name);
        test_code.push_str(&format!("  fn {}() -> Int32 {{\n", test_name));

        // Build function call with dummy arguments
        test_code.push_str("    // Arrange\n");

        // Generate dummy arguments
        for param in &function.params {
            let default_value = Self::get_default_value_for_type(&param.ty);
            test_code.push_str(&format!("    let {}: {} = {};\n",
                param.name,
                Self::format_type(&param.ty),
                default_value));
        }

        // Generate the function call
        test_code.push_str("\n    // Act\n");
        test_code.push_str(&format!("    let result"));

        if let Some(ref return_type) = function.return_type {
            test_code.push_str(&format!(": {}", Self::format_type(return_type)));
        }

        test_code.push_str(&format!(" = {}(", function.name));

        for (i, param) in function.params.iter().enumerate() {
            if i > 0 {
                test_code.push_str(", ");
            }
            test_code.push_str(&format!("{} = {}", param.name, param.name));
        }

        test_code.push_str(");\n");

        // Add assertion placeholder
        test_code.push_str("\n    // Assert\n");
        test_code.push_str("    // TODO: Add assertions\n");

        // Return 0 for test success
        test_code.push_str("    return 0;\n");
        test_code.push_str("  }\n");
        test_code.push('}');

        test_code
    }

    /// Format a type as a string
    fn format_type(ty: &Type) -> String {
        match ty {
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::Bool(_) => "Bool".to_string(),
            Type::String(_) => "String".to_string(),
            Type::List(elem, _) => format!("List<{}>", Self::format_type(elem)),
            Type::Dict(key, val, _) => format!("Dict<{}, {}>", Self::format_type(key), Self::format_type(val)),
            Type::Set(elem, _) => format!("Set<{}>", Self::format_type(elem)),
            Type::Named(name, generics, _) => {
                if generics.is_empty() {
                    name.clone()
                } else {
                    let generic_strs: Vec<_> = generics.iter().map(|g| Self::format_type(g)).collect();
                    format!("{}<{}>", name, generic_strs.join(", "))
                }
            }
        }
    }
}

/// Context for function call signature help
#[derive(Debug, Clone)]
struct CallContext {
    function_name: String,
    active_parameter: usize,
}

/// Context for completion - what triggered the completion
#[derive(Debug, Clone, Copy, PartialEq)]
enum CompletionContext {
    Normal,           // Default: keywords + symbols
    AfterDot,         // After '.': methods
    AfterDoubleColon, // After '::': enum variants, namespace members
}

impl CompletionContext {
    fn from_text(text: &str) -> Self {
        // Get last few characters to determine context
        let chars: Vec<char> = text.chars().rev().take(2).collect();

        if chars.len() >= 1 && chars[0] == '.' {
            Self::AfterDot
        } else if chars.len() >= 2 && chars[1] == ':' && chars[0] == ':' {
            Self::AfterDoubleColon
        } else {
            Self::Normal
        }
    }
}

impl PlatLanguageServer {
    /// Get keyword completions
    fn get_keyword_completions() -> Vec<CompletionItem> {
        let keywords = vec![
            ("fn", "fn name(param: Type) -> ReturnType"),
            ("class", "class Name"),
            ("enum", "enum Name"),
            ("let", "let name: Type = value"),
            ("var", "var name: Type = value"),
            ("if", "if condition"),
            ("else", "else"),
            ("for", "for item in iterable"),
            ("while", "while condition"),
            ("match", "match value"),
            ("return", "return value"),
            ("pub", "pub"),
            ("use", "use module::path"),
            ("mod", "mod name"),
            ("test", "test"),
            ("bench", "bench"),
            ("virtual", "virtual"),
            ("override", "override"),
            ("concurrent", "concurrent"),
            ("spawn", "spawn"),
            ("true", "true"),
            ("false", "false"),
        ];

        keywords
            .into_iter()
            .map(|(label, detail)| CompletionItem {
                label: label.to_string(),
                kind: Some(CompletionItemKind::KEYWORD),
                detail: Some(detail.to_string()),
                insert_text: Some(label.to_string()),
                ..Default::default()
            })
            .collect()
    }

    /// Get method completions (for after '.')
    fn get_method_completions() -> Vec<CompletionItem> {
        let methods = vec![
            // List methods
            ("push", "Add element to end", CompletionItemKind::METHOD),
            ("pop", "Remove and return last element", CompletionItemKind::METHOD),
            ("get", "Get element at index", CompletionItemKind::METHOD),
            ("length", "Get number of elements", CompletionItemKind::METHOD),
            ("is_empty", "Check if empty", CompletionItemKind::METHOD),
            ("chunk", "Split into chunks for parallel processing", CompletionItemKind::METHOD),
            // Dict methods
            ("insert", "Insert key-value pair", CompletionItemKind::METHOD),
            ("remove", "Remove entry by key", CompletionItemKind::METHOD),
            ("contains_key", "Check if key exists", CompletionItemKind::METHOD),
            // Set methods
            ("add", "Add element to set", CompletionItemKind::METHOD),
            ("contains", "Check if element exists", CompletionItemKind::METHOD),
            // String methods
            ("split", "Split string by delimiter", CompletionItemKind::METHOD),
            ("trim", "Remove leading/trailing whitespace", CompletionItemKind::METHOD),
            ("to_uppercase", "Convert to uppercase", CompletionItemKind::METHOD),
            ("to_lowercase", "Convert to lowercase", CompletionItemKind::METHOD),
        ];

        methods
            .into_iter()
            .map(|(label, detail, kind)| CompletionItem {
                label: label.to_string(),
                kind: Some(kind),
                detail: Some(detail.to_string()),
                insert_text: Some(format!("{}()", label)),
                ..Default::default()
            })
            .collect()
    }

    /// Get namespace completions (for after '::')
    fn get_namespace_completions(ast: &Program) -> Vec<CompletionItem> {
        let mut items = Vec::new();

        // Add enum variants
        for enum_decl in &ast.enums {
            for variant in &enum_decl.variants {
                let label = variant.name.clone();
                let detail = if variant.fields.is_empty() {
                    format!("{}::{}", enum_decl.name, variant.name)
                } else {
                    format!("{}::{}(...)", enum_decl.name, variant.name)
                };

                items.push(CompletionItem {
                    label,
                    kind: Some(CompletionItemKind::ENUM_MEMBER),
                    detail: Some(detail),
                    ..Default::default()
                });
            }
        }

        items
    }

    /// Get symbol completions (functions, classes, enums)
    fn get_symbol_completions(ast: &Program) -> Vec<CompletionItem> {
        let mut items = Vec::new();

        // Add functions
        for func in &ast.functions {
            let params_str = func
                .params
                .iter()
                .map(|p| format!("{}: {}", p.name, format_type_simple(&p.ty)))
                .collect::<Vec<_>>()
                .join(", ");

            let detail = if let Some(ret_ty) = &func.return_type {
                format!("fn {}({}) -> {}", func.name, params_str, format_type_simple(ret_ty))
            } else {
                format!("fn {}({})", func.name, params_str)
            };

            items.push(CompletionItem {
                label: func.name.clone(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(detail),
                ..Default::default()
            });
        }

        // Add classes
        for class in &ast.classes {
            let detail = format!("class {}", class.name);
            items.push(CompletionItem {
                label: class.name.clone(),
                kind: Some(CompletionItemKind::CLASS),
                detail: Some(detail),
                ..Default::default()
            });
        }

        // Add enums
        for enum_decl in &ast.enums {
            let detail = format!("enum {}", enum_decl.name);
            items.push(CompletionItem {
                label: enum_decl.name.clone(),
                kind: Some(CompletionItemKind::ENUM),
                detail: Some(detail),
                ..Default::default()
            });
        }

        items
    }
}

/// Simple type formatting for completion details
fn format_type_simple(ty: &Type) -> String {
    match ty {
        Type::Int8(_) => "Int8".to_string(),
        Type::Int16(_) => "Int16".to_string(),
        Type::Int32(_) => "Int32".to_string(),
        Type::Int64(_) => "Int64".to_string(),
        Type::Float8(_) => "Float8".to_string(),
        Type::Float16(_) => "Float16".to_string(),
        Type::Float32(_) => "Float32".to_string(),
        Type::Float64(_) => "Float64".to_string(),
        Type::Bool(_) => "Bool".to_string(),
        Type::String(_) => "String".to_string(),
        Type::List(elem_ty, _) => format!("List<{}>", format_type_simple(elem_ty)),
        Type::Dict(key_ty, val_ty, _) => {
            format!("Dict<{}, {}>", format_type_simple(key_ty), format_type_simple(val_ty))
        }
        Type::Set(elem_ty, _) => format!("Set<{}>", format_type_simple(elem_ty)),
        Type::Named(name, _, _) => name.clone(),
    }
}

/// Convert LSP position (line, character) to byte offset
fn position_to_offset(source: &str, position: Position) -> Option<usize> {
    let mut line = 0u32;
    let mut col = 0u32;
    let mut offset = 0;

    for ch in source.chars() {
        if line == position.line && col == position.character {
            return Some(offset);
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
        offset += ch.len_utf8();
    }

    // Handle end of file
    if line == position.line && col == position.character {
        Some(offset)
    } else {
        None
    }
}

/// Convert byte offset to LSP position (line, character)
fn offset_to_position(source: &str, offset: usize) -> Position {
    let mut line = 0u32;
    let mut col = 0u32;
    let mut current = 0;

    for ch in source.chars() {
        if current >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
        current += ch.len_utf8();
    }

    Position { line, character: col }
}

/// Convert Span to LSP Range
fn span_to_range(source: &str, span: &Span) -> Range {
    Range {
        start: offset_to_position(source, span.start),
        end: offset_to_position(source, span.end),
    }
}

/// Symbol definition information
#[derive(Debug, Clone)]
struct SymbolDefinition {
    uri: Url,
    range: Range,
}

/// Symbol table mapping names to definitions
#[derive(Debug)]
struct SymbolTable {
    symbols: HashMap<String, SymbolDefinition>,
    source: String,
}

impl SymbolTable {
    fn new() -> Self {
        Self {
            symbols: HashMap::new(),
            source: String::new(),
        }
    }

    fn build_from_ast(&mut self, program: &Program, uri: Url) {
        // Store source for span conversion
        // Note: We'll need to pass source separately
        self.source = String::new();

        // Register functions
        for func in &program.functions {
            let range = span_to_range(&self.source, &func.span);
            self.symbols.insert(
                func.name.clone(),
                SymbolDefinition {
                    uri: uri.clone(),
                    range,
                },
            );
        }

        // Register classes
        for class in &program.classes {
            let range = span_to_range(&self.source, &class.span);
            self.symbols.insert(
                class.name.clone(),
                SymbolDefinition {
                    uri: uri.clone(),
                    range,
                },
            );

            // Register methods (with class prefix)
            for method in &class.methods {
                let method_name = format!("{}::{}", class.name, method.name);
                let range = span_to_range(&self.source, &method.span);
                self.symbols.insert(
                    method_name,
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }

        // Register enums
        for enum_decl in &program.enums {
            let range = span_to_range(&self.source, &enum_decl.span);
            self.symbols.insert(
                enum_decl.name.clone(),
                SymbolDefinition {
                    uri: uri.clone(),
                    range,
                },
            );

            // Register enum variants
            for variant in &enum_decl.variants {
                let variant_name = format!("{}::{}", enum_decl.name, variant.name);
                let range = span_to_range(&self.source, &variant.span);
                self.symbols.insert(
                    variant_name,
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }

        // Register test functions
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                let range = span_to_range(&self.source, &func.span);
                self.symbols.insert(
                    func.name.clone(),
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }

        // Register benchmark functions
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                let range = span_to_range(&self.source, &func.span);
                self.symbols.insert(
                    func.name.clone(),
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }
    }

    fn set_source(&mut self, source: String) {
        self.source = source;
    }

    fn lookup(&self, name: &str) -> Option<&SymbolDefinition> {
        self.symbols.get(name)
    }
}

/// Find identifier at a specific byte offset in the AST
struct IdentifierFinder {
    target_offset: usize,
    found_identifier: Option<String>,
}

impl IdentifierFinder {
    fn new(offset: usize) -> Self {
        Self {
            target_offset: offset,
            found_identifier: None,
        }
    }

    fn check_span(&mut self, span: &Span, name: &str) {
        if span.start <= self.target_offset && self.target_offset <= span.end {
            self.found_identifier = Some(name.to_string());
        }
    }

    fn visit_program(&mut self, program: &Program) {
        // Search through functions
        for func in &program.functions {
            self.visit_function(func);
        }

        // Search through classes
        for class in &program.classes {
            self.visit_class(class);
        }

        // Search through enums
        for enum_decl in &program.enums {
            self.visit_enum(enum_decl);
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.check_span(&func.span, &func.name);
        self.visit_block(&func.body);
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        self.check_span(&class.span, &class.name);
        for method in &class.methods {
            self.visit_function(method);
        }
    }

    fn visit_enum(&mut self, enum_decl: &EnumDecl) {
        self.check_span(&enum_decl.span, &enum_decl.name);
        for variant in &enum_decl.variants {
            self.check_span(&variant.span, &variant.name);
        }
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression(expr);
                }
            }
            Statement::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.visit_expression(condition);
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression(condition);
                self.visit_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression(iterable);
                self.visit_block(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
        }
    }

    fn visit_expression(&mut self, expr: &Expression) {
        match expr {
            Expression::Identifier { name, span } => {
                self.check_span(span, name);
            }
            Expression::Call { function, span, args, .. } => {
                self.check_span(span, function);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, method, span, args, .. } => {
                self.visit_expression(object);
                // Check if cursor is on method name
                self.check_span(span, method);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression(left);
                self.visit_expression(right);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.visit_expression(operand);
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression(target);
                self.visit_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression(object);
                self.visit_expression(index);
            }
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::EnumConstructor { enum_name, span, args, .. } => {
                self.check_span(span, enum_name);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
            Expression::Try { expression, .. } => {
                self.visit_expression(expression);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression(object);
            }
            Expression::ConstructorCall { class_name, span, args, .. } => {
                self.check_span(span, class_name);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Range { start, end, .. } => {
                self.visit_expression(start);
                self.visit_expression(end);
            }
            Expression::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.visit_expression(condition);
                self.visit_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.visit_expression(else_expr);
                }
            }
            Expression::Cast { value, .. } => {
                self.visit_expression(value);
            }
            Expression::Spawn { body, .. } => {
                self.visit_expression(body);
            }
            Expression::Literal(_) | Expression::Self_ { .. } => {
                // No identifiers to check
            }
        }
    }
}

/// Information about a local symbol (variable or parameter)
#[derive(Debug, Clone)]
struct LocalSymbolInfo {
    name: String,
    ty: Type,
    kind: LocalSymbolKind,
}

#[derive(Debug, Clone, PartialEq)]
enum LocalSymbolKind {
    Parameter,
    LetVariable,
    VarVariable,
}

/// Find local symbols (variables and parameters) at a specific position
struct LocalSymbolFinder {
    target_offset: usize,
    found_symbol: Option<LocalSymbolInfo>,
}

impl LocalSymbolFinder {
    fn new(offset: usize) -> Self {
        Self {
            target_offset: offset,
            found_symbol: None,
        }
    }

    fn check_identifier_at_offset(&mut self, span: &Span, name: &str, ty: &Type, kind: LocalSymbolKind) {
        if span.start <= self.target_offset && self.target_offset <= span.end {
            self.found_symbol = Some(LocalSymbolInfo {
                name: name.to_string(),
                ty: ty.clone(),
                kind,
            });
        }
    }

    fn visit_program(&mut self, program: &Program) {
        // Search through functions
        for func in &program.functions {
            self.visit_function(func);
            if self.found_symbol.is_some() {
                return;
            }
        }

        // Search through classes
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
                if self.found_symbol.is_some() {
                    return;
                }
            }
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
                if self.found_symbol.is_some() {
                    return;
                }
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
                if self.found_symbol.is_some() {
                    return;
                }
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        // Check if cursor is in function body
        if func.body.span.start > self.target_offset || self.target_offset > func.body.span.end {
            return; // Not in this function
        }

        // Check parameters first - collect all parameters
        let mut param_map: Vec<(String, Type)> = Vec::new();
        for param in &func.params {
            if param.name != "self" {
                param_map.push((param.name.clone(), param.ty.clone()));
            }
        }

        // Visit the function body to collect local variables
        self.visit_block_for_locals(&func.body, &param_map);
    }

    fn visit_block_for_locals(&mut self, block: &Block, param_map: &[(String, Type)]) {
        // Collect all let/var declarations in this block
        let mut local_vars: Vec<(String, Type, LocalSymbolKind)> = Vec::new();

        for stmt in &block.statements {
            match stmt {
                Statement::Let { name, ty, span, .. } => {
                    local_vars.push((name.clone(), ty.clone(), LocalSymbolKind::LetVariable));
                    // Check if cursor is on the declaration itself
                    self.check_identifier_at_offset(span, name, ty, LocalSymbolKind::LetVariable);
                }
                Statement::Var { name, ty, span, .. } => {
                    local_vars.push((name.clone(), ty.clone(), LocalSymbolKind::VarVariable));
                    // Check if cursor is on the declaration itself
                    self.check_identifier_at_offset(span, name, ty, LocalSymbolKind::VarVariable);
                }
                _ => {}
            }
        }

        // Now check if cursor is on any identifier usage
        if self.found_symbol.is_none() {
            self.check_identifiers_in_block(block, param_map, &local_vars);
        }
    }

    fn check_identifiers_in_block(
        &mut self,
        block: &Block,
        param_map: &[(String, Type)],
        local_vars: &[(String, Type, LocalSymbolKind)],
    ) {
        for stmt in &block.statements {
            if self.found_symbol.is_some() {
                return;
            }
            self.check_statement_identifiers(stmt, param_map, local_vars);
        }
    }

    fn check_statement_identifiers(
        &mut self,
        stmt: &Statement,
        param_map: &[(String, Type)],
        local_vars: &[(String, Type, LocalSymbolKind)],
    ) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Statement::Expression(expr) => {
                self.check_expression_identifiers(expr, param_map, local_vars);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.check_expression_identifiers(expr, param_map, local_vars);
                }
            }
            Statement::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.check_expression_identifiers(condition, param_map, local_vars);
                self.check_identifiers_in_block(then_branch, param_map, local_vars);
                if let Some(else_block) = else_branch {
                    self.check_identifiers_in_block(else_block, param_map, local_vars);
                }
            }
            Statement::While { condition, body, .. } => {
                self.check_expression_identifiers(condition, param_map, local_vars);
                self.check_identifiers_in_block(body, param_map, local_vars);
            }
            Statement::For { iterable, body, .. } => {
                self.check_expression_identifiers(iterable, param_map, local_vars);
                self.check_identifiers_in_block(body, param_map, local_vars);
            }
            Statement::Print { value, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Statement::Concurrent { body, .. } => {
                self.check_identifiers_in_block(body, param_map, local_vars);
            }
        }
    }

    fn check_expression_identifiers(
        &mut self,
        expr: &Expression,
        param_map: &[(String, Type)],
        local_vars: &[(String, Type, LocalSymbolKind)],
    ) {
        if self.found_symbol.is_some() {
            return;
        }

        match expr {
            Expression::Identifier { name, span } => {
                // Check if this identifier is at the cursor position
                if span.start <= self.target_offset && self.target_offset <= span.end {
                    // Check local variables first
                    for (var_name, var_ty, var_kind) in local_vars {
                        if var_name == name {
                            self.found_symbol = Some(LocalSymbolInfo {
                                name: name.clone(),
                                ty: var_ty.clone(),
                                kind: var_kind.clone(),
                            });
                            return;
                        }
                    }

                    // Check parameters
                    for (param_name, param_ty) in param_map {
                        if param_name == name {
                            self.found_symbol = Some(LocalSymbolInfo {
                                name: name.clone(),
                                ty: param_ty.clone(),
                                kind: LocalSymbolKind::Parameter,
                            });
                            return;
                        }
                    }
                }
            }
            Expression::Binary { left, right, .. } => {
                self.check_expression_identifiers(left, param_map, local_vars);
                self.check_expression_identifiers(right, param_map, local_vars);
            }
            Expression::Unary { operand, .. } => {
                self.check_expression_identifiers(operand, param_map, local_vars);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.check_expression_identifiers(object, param_map, local_vars);
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.check_expression_identifiers(target, param_map, local_vars);
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Expression::Index { object, index, .. } => {
                self.check_expression_identifiers(object, param_map, local_vars);
                self.check_expression_identifiers(index, param_map, local_vars);
            }
            Expression::MemberAccess { object, .. } => {
                self.check_expression_identifiers(object, param_map, local_vars);
            }
            Expression::ConstructorCall { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
                for arm in arms {
                    self.check_expression_identifiers(&arm.body, param_map, local_vars);
                }
            }
            Expression::Try { expression, .. } => {
                self.check_expression_identifiers(expression, param_map, local_vars);
            }
            Expression::Range { start, end, .. } => {
                self.check_expression_identifiers(start, param_map, local_vars);
                self.check_expression_identifiers(end, param_map, local_vars);
            }
            Expression::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.check_expression_identifiers(condition, param_map, local_vars);
                self.check_expression_identifiers(then_branch, param_map, local_vars);
                if let Some(else_expr) = else_branch {
                    self.check_expression_identifiers(else_expr, param_map, local_vars);
                }
            }
            Expression::Cast { value, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Expression::Spawn { body, .. } => {
                self.check_expression_identifiers(body, param_map, local_vars);
            }
            Expression::Block(block) => {
                self.check_identifiers_in_block(block, param_map, local_vars);
            }
            Expression::Literal(_) | Expression::Self_ { .. } => {
                // No identifiers to check
            }
        }
    }
}

/// Find let/var statements within a range for code actions
struct LetVarFinder {
    start_offset: usize,
    end_offset: usize,
    let_statements: Vec<(String, Span, Type)>,  // (name, span, type)
    var_statements: Vec<(String, Span, Type)>,  // (name, span, type)
}

impl LetVarFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            let_statements: Vec::new(),
            var_statements: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        for func in &program.functions {
            self.visit_function(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.visit_block(&func.body);
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { name, ty, span, value } => {
                if self.check_range(span) {
                    self.let_statements.push((name.clone(), span.clone(), ty.clone()));
                }
                self.visit_expression(value);
            }
            Statement::Var { name, ty, span, value } => {
                if self.check_range(span) {
                    self.var_statements.push((name.clone(), span.clone(), ty.clone()));
                }
                self.visit_expression(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression(condition);
                self.visit_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression(iterable);
                self.visit_block(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
        }
    }

    fn visit_expression(&mut self, expr: &Expression) {
        match expr {
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.visit_expression(else_expr);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression(left);
                self.visit_expression(right);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.visit_expression(operand);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression(object);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression(target);
                self.visit_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression(object);
                self.visit_expression(index);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::ConstructorCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Try { expression, .. } => {
                self.visit_expression(expression);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression(object);
            }
            Expression::Range { start, end, .. } => {
                self.visit_expression(start);
                self.visit_expression(end);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression(value);
            }
            Expression::Spawn { body, .. } => {
                self.visit_expression(body);
            }
            Expression::Literal(lit) => {
                self.visit_literal(lit);
            }
            Expression::Identifier { .. } | Expression::Self_ { .. } => {
                // No nested expressions
            }
        }
    }

    fn visit_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.visit_expression(expr);
                    }
                }
            }
            Literal::Array(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            Literal::Dict(pairs, _) => {
                for (key, value) in pairs {
                    self.visit_expression(key);
                    self.visit_expression(value);
                }
            }
            Literal::Set(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            _ => {}
        }
    }
}

/// Find string concatenations that can be converted to interpolation
struct StringConcatFinder {
    start_offset: usize,
    end_offset: usize,
    concatenations: Vec<StringConcatenation>,
}

#[derive(Debug, Clone)]
struct StringConcatenation {
    span: Span,
    interpolated: String,
}

impl StringConcatFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            concatenations: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        for func in &program.functions {
            self.visit_function(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.visit_block(&func.body);
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression(condition);
                self.visit_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression(iterable);
                self.visit_block(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
        }
    }

    fn visit_expression(&mut self, expr: &Expression) {
        // Check if this is a string concatenation
        if let Expression::Binary { left, op, op_span: _, right, span } = expr {
            if matches!(op, BinaryOp::Add) {
                // Check if this looks like a string concatenation
                // We detect this by checking if either operand is a string literal
                // or if the expression contains function calls to string conversion functions
                if self.is_likely_string_concat(left) || self.is_likely_string_concat(right) {
                    if self.check_range(span) {
                        // Try to convert this concatenation to interpolation
                        let mut parts = Vec::new();
                        self.collect_concat_parts(expr, &mut parts);

                        // Build the interpolated string
                        if let Some(interpolated) = self.build_interpolated_string(&parts) {
                            self.concatenations.push(StringConcatenation {
                                span: span.clone(),
                                interpolated,
                            });
                        }
                    }
                }
            }
        }

        // Continue visiting nested expressions
        match expr {
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression(left);
                self.visit_expression(right);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.visit_expression(operand);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression(object);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression(target);
                self.visit_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression(object);
                self.visit_expression(index);
            }
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::ConstructorCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
            Expression::Try { expression, .. } => {
                self.visit_expression(expression);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression(object);
            }
            Expression::Range { start, end, .. } => {
                self.visit_expression(start);
                self.visit_expression(end);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.visit_expression(else_expr);
                }
            }
            Expression::Cast { value, .. } => {
                self.visit_expression(value);
            }
            Expression::Spawn { body, .. } => {
                self.visit_expression(body);
            }
            Expression::Literal(lit) => {
                self.visit_literal(lit);
            }
            Expression::Identifier { .. } | Expression::Self_ { .. } => {
                // Leaf nodes
            }
        }
    }

    fn visit_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::Array(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            Literal::Dict(pairs, _) => {
                for (key, value) in pairs {
                    self.visit_expression(key);
                    self.visit_expression(value);
                }
            }
            Literal::Set(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.visit_expression(expr);
                    }
                }
            }
            _ => {}
        }
    }

    /// Check if an expression is likely a string concatenation
    fn is_likely_string_concat(&self, expr: &Expression) -> bool {
        match expr {
            Expression::Literal(Literal::String(_, _)) => true,
            Expression::Identifier { .. } => true,
            Expression::Call { function, .. } => {
                // Common string conversion functions
                function.contains("to_string") || function == "int_to_string" || function == "float_to_string"
            }
            Expression::MethodCall { .. } => true,
            Expression::Binary { op, op_span: _, .. } => matches!(op, BinaryOp::Add),
            _ => false,
        }
    }

    /// Collect all parts of a concatenation chain (a + b + c becomes [a, b, c])
    fn collect_concat_parts(&self, expr: &Expression, parts: &mut Vec<Expression>) {
        match expr {
            Expression::Binary { left, op, op_span: _, right, .. } if matches!(op, BinaryOp::Add) => {
                // Recursively collect left side
                self.collect_concat_parts(left, parts);
                // Recursively collect right side
                self.collect_concat_parts(right, parts);
            }
            _ => {
                // Base case: this is a leaf expression
                parts.push(expr.clone());
            }
        }
    }

    /// Build an interpolated string from the collected parts
    fn build_interpolated_string(&self, parts: &[Expression]) -> Option<String> {
        let mut result = String::from("\"");

        for part in parts {
            match part {
                Expression::Literal(Literal::String(s, _)) => {
                    // Strip quotes from string literals and add the content
                    result.push_str(s);
                }
                Expression::Identifier { name, .. } => {
                    // Interpolate identifiers
                    result.push_str("${");
                    result.push_str(name);
                    result.push('}');
                }
                Expression::Call { function, args, .. } => {
                    // For function calls, we need to extract the value being converted
                    // Common pattern: int_to_string(value = x) becomes ${x}
                    if function.contains("to_string") && !args.is_empty() {
                        if let Expression::Identifier { name, .. } = &args[0].value {
                            result.push_str("${");
                            result.push_str(name);
                            result.push('}');
                        } else {
                            // Complex expression - use the whole thing
                            result.push_str("${");
                            result.push_str(&self.format_expression(&args[0].value));
                            result.push('}');
                        }
                    } else {
                        // Other function calls - interpolate as is
                        result.push_str("${");
                        result.push_str(function);
                        result.push_str("(...)}");
                    }
                }
                _ => {
                    // For other expressions, interpolate them
                    result.push_str("${");
                    result.push_str(&self.format_expression(part));
                    result.push('}');
                }
            }
        }

        result.push('"');
        Some(result)
    }

    /// Format an expression as a string (simplified)
    fn format_expression(&self, expr: &Expression) -> String {
        match expr {
            Expression::Identifier { name, .. } => name.clone(),
            Expression::Literal(Literal::String(s, _)) => format!("\"{}\"", s),
            Expression::Literal(Literal::Integer(n, _, _)) => n.to_string(),
            Expression::Literal(Literal::Float(f, _, _)) => f.to_string(),
            Expression::Literal(Literal::Bool(b, _)) => b.to_string(),
            Expression::MemberAccess { object, member, .. } => {
                format!("{}.{}", self.format_expression(object), member)
            }
            Expression::Call { function, .. } => format!("{}(...)", function),
            _ => "...".to_string(),
        }
    }
}

/// Find private symbols (functions, classes, enums) that could be made public
struct PrivateSymbolFinder {
    start_offset: usize,
    end_offset: usize,
    private_functions: Vec<(String, Span)>,  // (name, span)
    private_classes: Vec<(String, Span)>,    // (name, span)
    private_enums: Vec<(String, Span)>,      // (name, span)
}

impl PrivateSymbolFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            private_functions: Vec::new(),
            private_classes: Vec::new(),
            private_enums: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // Check top-level functions
        for func in &program.functions {
            if !func.is_public && self.check_range(&func.span) {
                self.private_functions.push((func.name.clone(), func.span.clone()));
            }
        }

        // Check classes
        for class in &program.classes {
            if !class.is_public && self.check_range(&class.span) {
                self.private_classes.push((class.name.clone(), class.span.clone()));
            }
        }

        // Check enums
        for enum_decl in &program.enums {
            if !enum_decl.is_public && self.check_range(&enum_decl.span) {
                self.private_enums.push((enum_decl.name.clone(), enum_decl.span.clone()));
            }
        }
    }
}

/// Finds unreachable code (statements after return)
struct UnreachableCodeFinder {
    start_offset: usize,
    end_offset: usize,
    unreachable_ranges: Vec<(Span, String)>,  // (span of unreachable code, description)
}

impl UnreachableCodeFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            unreachable_ranges: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        for func in &program.functions {
            self.visit_function(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.visit_block(&func.body);
    }

    fn visit_block(&mut self, block: &Block) {
        let mut found_return = false;
        let mut unreachable_start: Option<usize> = None;

        for (i, stmt) in block.statements.iter().enumerate() {
            if found_return {
                // This statement is unreachable
                if unreachable_start.is_none() {
                    unreachable_start = Some(i);
                }
            } else {
                // Check if this statement is a return
                if matches!(stmt, Statement::Return { .. }) {
                    found_return = true;
                }
                // Recursively check nested blocks
                self.visit_statement_nested(stmt);
            }
        }

        // If we found unreachable code, create a span for it
        if let Some(start_idx) = unreachable_start {
            if start_idx < block.statements.len() {
                let first_unreachable = &block.statements[start_idx];
                let last_unreachable = &block.statements[block.statements.len() - 1];

                let start_span = self.statement_span(first_unreachable);
                let end_span = self.statement_span(last_unreachable);

                if let (Some(start), Some(end)) = (start_span, end_span) {
                    let unreachable_span = Span {
                        start: start.start,
                        end: end.end,
                    };

                    if self.check_range(&unreachable_span) {
                        let count = block.statements.len() - start_idx;
                        let description = format!("{} unreachable statement(s)", count);
                        self.unreachable_ranges.push((unreachable_span, description));
                    }
                }
            }
        }
    }

    fn statement_span(&self, stmt: &Statement) -> Option<Span> {
        match stmt {
            Statement::Let { span, .. } => Some(span.clone()),
            Statement::Var { span, .. } => Some(span.clone()),
            Statement::Expression(expr) => self.expression_span(expr),
            Statement::Return { span, .. } => Some(span.clone()),
            Statement::If { span, .. } => Some(span.clone()),
            Statement::For { span, .. } => Some(span.clone()),
            Statement::While { span, .. } => Some(span.clone()),
            Statement::Print { span, .. } => Some(span.clone()),
            Statement::Concurrent { span, .. } => Some(span.clone()),
        }
    }

    fn expression_span(&self, expr: &Expression) -> Option<Span> {
        match expr {
            Expression::Literal(lit) => Some(self.literal_span(lit)),
            Expression::Identifier { span, .. } => Some(span.clone()),
            Expression::Binary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Unary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Call { span, .. } => Some(span.clone()),
            Expression::MethodCall { span, .. } => Some(span.clone()),
            Expression::Assignment { span, .. } => Some(span.clone()),
            Expression::Index { span, .. } => Some(span.clone()),
            Expression::Block(block) => {
                if !block.statements.is_empty() {
                    let first = self.statement_span(&block.statements[0])?;
                    let last = self.statement_span(&block.statements[block.statements.len() - 1])?;
                    Some(Span {
                        start: first.start,
                        end: last.end,
                    })
                } else {
                    None
                }
            }
            Expression::EnumConstructor { span, .. } => Some(span.clone()),
            Expression::Match { span, .. } => Some(span.clone()),
            Expression::Try { span, .. } => Some(span.clone()),
            Expression::MemberAccess { span, .. } => Some(span.clone()),
            Expression::ConstructorCall { span, .. } => Some(span.clone()),
            Expression::SuperCall { span, .. } => Some(span.clone()),
            Expression::Range { span, .. } => Some(span.clone()),
            Expression::If { span, .. } => Some(span.clone()),
            Expression::Cast { span, .. } => Some(span.clone()),
            Expression::Spawn { span, .. } => Some(span.clone()),
            Expression::Self_ { span } => Some(span.clone()),
        }
    }

    fn literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::Bool(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }

    fn visit_statement_nested(&mut self, stmt: &Statement) {
        match stmt {
            Statement::If { then_branch, else_branch, .. } => {
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::For { body, .. } => {
                self.visit_block(body);
            }
            Statement::While { body, .. } => {
                self.visit_block(body);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
            _ => {}
        }
    }
}

/// Information about a missing field initialization
#[derive(Debug, Clone)]
struct MissingFieldInit {
    class_name: String,
    field_name: String,
    field_type: Type,
    insert_position: usize,  // Byte offset where to insert the initialization
}

/// Finds classes with missing field initializations in init()
struct MissingFieldInitFinder {
    start_offset: usize,
    end_offset: usize,
    missing_inits: Vec<MissingFieldInit>,
}

impl MissingFieldInitFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            missing_inits: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        for class in &program.classes {
            self.visit_class(class);
        }
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        // Find the init method
        let init_method = class.methods.iter().find(|m| m.name == "init");

        if let Some(init) = init_method {
            // Check if the init method is in the requested range
            if !self.check_range(&init.span) {
                return;
            }

            // Collect all field names
            let all_fields: Vec<_> = class.fields.iter().collect();

            // Collect initialized fields in init()
            let mut initialized_fields = std::collections::HashSet::new();
            self.collect_initialized_fields(&init.body, &mut initialized_fields);

            // Find uninitialized fields
            for field in &all_fields {
                if !initialized_fields.contains(&field.name) {
                    // Find where to insert the initialization (at the end of init body)
                    let insert_position = if !init.body.statements.is_empty() {
                        // Insert after the last statement
                        let last_stmt = &init.body.statements[init.body.statements.len() - 1];
                        if let Some(span) = self.statement_span(last_stmt) {
                            span.end
                        } else {
                            continue;
                        }
                    } else {
                        // Empty init body - would need more context
                        continue;
                    };

                    self.missing_inits.push(MissingFieldInit {
                        class_name: class.name.clone(),
                        field_name: field.name.clone(),
                        field_type: field.ty.clone(),
                        insert_position,
                    });
                }
            }
        }
    }

    fn collect_initialized_fields(&self, block: &Block, initialized: &mut std::collections::HashSet<String>) {
        for stmt in &block.statements {
            match stmt {
                Statement::Expression(Expression::Assignment { target, .. }) => {
                    // Check if this is self.field_name = ...
                    if let Expression::MemberAccess { object, member, .. } = &**target {
                        if let Expression::Self_ { .. } = &**object {
                            initialized.insert(member.clone());
                        }
                    }
                }
                Statement::If { then_branch, else_branch, .. } => {
                    self.collect_initialized_fields(then_branch, initialized);
                    if let Some(else_block) = else_branch {
                        self.collect_initialized_fields(else_block, initialized);
                    }
                }
                _ => {}
            }
        }
    }

    fn statement_span(&self, stmt: &Statement) -> Option<Span> {
        match stmt {
            Statement::Let { span, .. } => Some(span.clone()),
            Statement::Var { span, .. } => Some(span.clone()),
            Statement::Expression(expr) => self.expression_span(expr),
            Statement::Return { span, .. } => Some(span.clone()),
            Statement::If { span, .. } => Some(span.clone()),
            Statement::For { span, .. } => Some(span.clone()),
            Statement::While { span, .. } => Some(span.clone()),
            Statement::Print { span, .. } => Some(span.clone()),
            Statement::Concurrent { span, .. } => Some(span.clone()),
        }
    }

    fn expression_span(&self, expr: &Expression) -> Option<Span> {
        match expr {
            Expression::Literal(lit) => Some(self.literal_span(lit)),
            Expression::Identifier { span, .. } => Some(span.clone()),
            Expression::Binary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Unary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Call { span, .. } => Some(span.clone()),
            Expression::MethodCall { span, .. } => Some(span.clone()),
            Expression::Assignment { span, .. } => Some(span.clone()),
            Expression::Index { span, .. } => Some(span.clone()),
            Expression::Block(_) => None,
            Expression::EnumConstructor { span, .. } => Some(span.clone()),
            Expression::Match { span, .. } => Some(span.clone()),
            Expression::Try { span, .. } => Some(span.clone()),
            Expression::MemberAccess { span, .. } => Some(span.clone()),
            Expression::ConstructorCall { span, .. } => Some(span.clone()),
            Expression::SuperCall { span, .. } => Some(span.clone()),
            Expression::Range { span, .. } => Some(span.clone()),
            Expression::If { span, .. } => Some(span.clone()),
            Expression::Cast { span, .. } => Some(span.clone()),
            Expression::Spawn { span, .. } => Some(span.clone()),
            Expression::Self_ { span } => Some(span.clone()),
        }
    }

    fn literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::Bool(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }
}

/// Represents a function missing a return statement
struct MissingReturn {
    function_name: String,
    return_type: Type,
    insert_position: usize,  // Byte offset where to insert the return statement
}

/// Finds functions with missing return statements
struct MissingReturnFinder {
    start_offset: usize,
    end_offset: usize,
    missing_returns: Vec<MissingReturn>,
}

impl MissingReturnFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            missing_returns: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // Check top-level functions
        for func in &program.functions {
            if let Some(return_type) = &func.return_type {
                self.visit_function(&func.name, return_type, &func.body, &func.span);
            }
        }

        // Check class methods
        for class in &program.classes {
            for method in &class.methods {
                // Skip init methods (they don't need explicit returns)
                if method.name == "init" {
                    continue;
                }
                if let Some(return_type) = &method.return_type {
                    self.visit_function(&method.name, return_type, &method.body, &method.span);
                }
            }
        }

        // Check enum methods
        for enum_decl in &program.enums {
            for method in &enum_decl.methods {
                if let Some(return_type) = &method.return_type {
                    self.visit_function(&method.name, return_type, &method.body, &method.span);
                }
            }
        }

        // Check test functions
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                if let Some(return_type) = &func.return_type {
                    self.visit_function(&func.name, return_type, &func.body, &func.span);
                }
            }
        }

        // Check benchmark functions
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                if let Some(return_type) = &func.return_type {
                    self.visit_function(&func.name, return_type, &func.body, &func.span);
                }
            }
        }
    }

    fn visit_function(&mut self, name: &str, return_type: &Type, body: &Block, span: &Span) {
        // Check if the function is in the requested range
        if !self.check_range(span) {
            return;
        }

        // Check if function has a return statement
        if self.has_return_statement(body) {
            return;
        }

        // If no return statement, add to missing returns
        // Find where to insert the return (at the end of the function body)
        let insert_position = if !body.statements.is_empty() {
            // Insert after the last statement
            let last_stmt = &body.statements[body.statements.len() - 1];
            if let Some(stmt_span) = self.statement_span(last_stmt) {
                stmt_span.end
            } else {
                return;
            }
        } else {
            // Empty function body - would need more context
            return;
        };

        self.missing_returns.push(MissingReturn {
            function_name: name.to_string(),
            return_type: return_type.clone(),
            insert_position,
        });
    }

    fn has_return_statement(&self, block: &Block) -> bool {
        for stmt in &block.statements {
            match stmt {
                Statement::Return { .. } => return true,
                Statement::If { then_branch, else_branch, .. } => {
                    if self.has_return_statement(then_branch) {
                        return true;
                    }
                    if let Some(else_block) = else_branch {
                        if self.has_return_statement(else_block) {
                            return true;
                        }
                    }
                }
                Statement::For { body, .. } | Statement::While { body, .. } => {
                    if self.has_return_statement(body) {
                        return true;
                    }
                }
                Statement::Concurrent { body, .. } => {
                    if self.has_return_statement(body) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn statement_span(&self, stmt: &Statement) -> Option<Span> {
        match stmt {
            Statement::Let { span, .. } => Some(span.clone()),
            Statement::Var { span, .. } => Some(span.clone()),
            Statement::Expression(expr) => self.expression_span(expr),
            Statement::Return { span, .. } => Some(span.clone()),
            Statement::If { span, .. } => Some(span.clone()),
            Statement::For { span, .. } => Some(span.clone()),
            Statement::While { span, .. } => Some(span.clone()),
            Statement::Print { span, .. } => Some(span.clone()),
            Statement::Concurrent { span, .. } => Some(span.clone()),
        }
    }

    fn expression_span(&self, expr: &Expression) -> Option<Span> {
        match expr {
            Expression::Literal(lit) => Some(self.literal_span(lit)),
            Expression::Identifier { span, .. } => Some(span.clone()),
            Expression::Binary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Unary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Call { span, .. } => Some(span.clone()),
            Expression::MethodCall { span, .. } => Some(span.clone()),
            Expression::Assignment { span, .. } => Some(span.clone()),
            Expression::Index { span, .. } => Some(span.clone()),
            Expression::Block(_) => None,
            Expression::EnumConstructor { span, .. } => Some(span.clone()),
            Expression::Match { span, .. } => Some(span.clone()),
            Expression::Try { span, .. } => Some(span.clone()),
            Expression::MemberAccess { span, .. } => Some(span.clone()),
            Expression::ConstructorCall { span, .. } => Some(span.clone()),
            Expression::SuperCall { span, .. } => Some(span.clone()),
            Expression::Range { span, .. } => Some(span.clone()),
            Expression::If { span, .. } => Some(span.clone()),
            Expression::Cast { span, .. } => Some(span.clone()),
            Expression::Spawn { span, .. } => Some(span.clone()),
            Expression::Self_ { span } => Some(span.clone()),
        }
    }

    fn literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::Bool(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }
}

#[derive(Debug, Clone)]
struct MissingArm {
    enum_name: String,
    variant_name: String,
    field_types: Vec<Type>,
}

#[derive(Debug, Clone)]
struct IncompleteMatch {
    match_span: Span,
    enum_name: String,
    missing_arms: Vec<MissingArm>,
    insert_position: usize, // Where to insert the new match arm
}

/// Finder to detect match expressions missing enum variant arms
struct MissingMatchArmsFinder {
    start_offset: usize,
    end_offset: usize,
    incomplete_matches: Vec<IncompleteMatch>,
    enums: HashMap<String, EnumDecl>, // Cache of enum declarations
}

impl MissingMatchArmsFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            incomplete_matches: Vec::new(),
            enums: HashMap::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // First, collect all enum declarations
        for enum_decl in &program.enums {
            self.enums.insert(enum_decl.name.clone(), enum_decl.clone());
        }

        // Then visit all functions to find match expressions
        for func in &program.functions {
            self.visit_function(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.visit_block(&func.body);
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression(condition);
                self.visit_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression(iterable);
                self.visit_block(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
        }
    }

    fn visit_expression(&mut self, expr: &Expression) {
        match expr {
            Expression::Match { value, arms, span } => {
                // Check if this match is in our range
                if self.check_range(span) {
                    self.check_match_exhaustiveness(value, arms, span);
                }
                // Visit nested expressions
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.visit_expression(else_expr);
                }
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression(left);
                self.visit_expression(right);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.visit_expression(operand);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression(object);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression(target);
                self.visit_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression(object);
                self.visit_expression(index);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::ConstructorCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Try { expression, .. } => {
                self.visit_expression(expression);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression(object);
            }
            Expression::Range { start, end, .. } => {
                self.visit_expression(start);
                self.visit_expression(end);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression(value);
            }
            Expression::Spawn { body, .. } => {
                self.visit_expression(body);
            }
            Expression::Literal(lit) => {
                self.visit_literal(lit);
            }
            Expression::Identifier { .. } | Expression::Self_ { .. } => {
                // No nested expressions
            }
        }
    }

    fn visit_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.visit_expression(expr);
                    }
                }
            }
            Literal::Array(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            Literal::Dict(pairs, _) => {
                for (key, value) in pairs {
                    self.visit_expression(key);
                    self.visit_expression(value);
                }
            }
            Literal::Set(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            _ => {}
        }
    }

    fn check_match_exhaustiveness(&mut self, _value: &Expression, arms: &[MatchArm], span: &Span) {
        // Extract enum name from the first arm pattern (if it's an enum pattern)
        let enum_name = match arms.first() {
            Some(MatchArm { pattern: plat_ast::Pattern::EnumVariant { enum_name: Some(name), .. }, .. }) => {
                name.clone()
            }
            Some(MatchArm { pattern: plat_ast::Pattern::EnumVariant { variant, .. }, .. }) => {
                // Try to infer enum from variant name
                // This is a heuristic - we look for an enum that has this variant
                let mut found_enum = None;
                for (enum_name, enum_decl) in &self.enums {
                    if enum_decl.variants.iter().any(|v| v.name == *variant) {
                        found_enum = Some(enum_name.clone());
                        break;
                    }
                }
                match found_enum {
                    Some(name) => name,
                    None => return, // Can't determine enum, skip
                }
            }
            _ => return, // Not an enum pattern, skip
        };

        // Get the enum declaration
        let enum_decl = match self.enums.get(&enum_name) {
            Some(decl) => decl,
            None => return, // Enum not found
        };

        // Collect all variants present in the match arms
        let mut covered_variants = std::collections::HashSet::new();
        for arm in arms {
            if let plat_ast::Pattern::EnumVariant { variant, .. } = &arm.pattern {
                covered_variants.insert(variant.clone());
            }
        }

        // Find missing variants
        let mut missing = Vec::new();
        for variant in &enum_decl.variants {
            if !covered_variants.contains(&variant.name) {
                missing.push(MissingArm {
                    enum_name: enum_name.clone(),
                    variant_name: variant.name.clone(),
                    field_types: variant.fields.clone(),
                });
            }
        }

        // If there are missing arms, record this match as incomplete
        if !missing.is_empty() {
            // Find insert position (after the last arm)
            let insert_position = if let Some(last_arm) = arms.last() {
                last_arm.span.end
            } else {
                span.end
            };

            self.incomplete_matches.push(IncompleteMatch {
                match_span: span.clone(),
                enum_name,
                missing_arms: missing,
                insert_position,
            });
        }
    }
}

/// Finder for unused import declarations
struct UnusedImportsFinder {
    start_offset: usize,
    end_offset: usize,
    unused_imports: Vec<UnusedImport>,
    referenced_identifiers: HashSet<String>, // Track all identifiers used in the code
}

#[derive(Debug, Clone)]
struct UnusedImport {
    module_path: Vec<String>,  // e.g., ["std", "net"]
    span: Span,
}

impl UnusedImportsFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            unused_imports: Vec::new(),
            referenced_identifiers: HashSet::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // First pass: collect all referenced identifiers
        for func in &program.functions {
            self.collect_identifiers_from_function(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.collect_identifiers_from_function(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.collect_identifiers_from_function(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.collect_identifiers_from_function(func);
            }
        }

        // Second pass: check which imports are unused
        for use_decl in &program.use_decls {
            if !self.check_range(&use_decl.span) {
                continue; // Skip if not in requested range
            }

            // Check if any part of the module path appears in referenced identifiers
            // This is a heuristic: we check if any component of the path is referenced
            let is_used = use_decl.path.iter().any(|component| {
                self.referenced_identifiers.contains(component)
            });

            if !is_used {
                self.unused_imports.push(UnusedImport {
                    module_path: use_decl.path.clone(),
                    span: use_decl.span.clone(),
                });
            }
        }
    }

    fn collect_identifiers_from_function(&mut self, func: &Function) {
        self.collect_identifiers_from_block(&func.body);
    }

    fn collect_identifiers_from_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.collect_identifiers_from_statement(stmt);
        }
    }

    fn collect_identifiers_from_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.collect_identifiers_from_expression(value);
            }
            Statement::Expression(expr) => {
                self.collect_identifiers_from_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.collect_identifiers_from_expression(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.collect_identifiers_from_expression(condition);
                self.collect_identifiers_from_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.collect_identifiers_from_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.collect_identifiers_from_expression(condition);
                self.collect_identifiers_from_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.collect_identifiers_from_expression(iterable);
                self.collect_identifiers_from_block(body);
            }
            Statement::Print { value, .. } => {
                self.collect_identifiers_from_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.collect_identifiers_from_block(body);
            }
        }
    }

    fn collect_identifiers_from_expression(&mut self, expr: &Expression) {
        match expr {
            Expression::Identifier { name, .. } => {
                self.referenced_identifiers.insert(name.clone());
            }
            Expression::Call { function, args, .. } => {
                self.referenced_identifiers.insert(function.clone());
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, method, args, .. } => {
                self.referenced_identifiers.insert(method.clone());
                self.collect_identifiers_from_expression(object);
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::ConstructorCall { class_name, args, .. } => {
                self.referenced_identifiers.insert(class_name.clone());
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::EnumConstructor { enum_name, variant, args, .. } => {
                self.referenced_identifiers.insert(enum_name.clone());
                self.referenced_identifiers.insert(variant.clone());
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                self.collect_identifiers_from_expression(left);
                self.collect_identifiers_from_expression(right);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.collect_identifiers_from_expression(operand);
            }
            Expression::Match { value, arms, .. } => {
                self.collect_identifiers_from_expression(value);
                for arm in arms {
                    self.collect_identifiers_from_expression(&arm.body);
                }
            }
            Expression::Block(block) => {
                self.collect_identifiers_from_block(block);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.collect_identifiers_from_expression(condition);
                self.collect_identifiers_from_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.collect_identifiers_from_expression(else_expr);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.collect_identifiers_from_expression(target);
                self.collect_identifiers_from_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.collect_identifiers_from_expression(object);
                self.collect_identifiers_from_expression(index);
            }
            Expression::MemberAccess { object, member, .. } => {
                self.referenced_identifiers.insert(member.clone());
                self.collect_identifiers_from_expression(object);
            }
            Expression::Range { start, end, .. } => {
                self.collect_identifiers_from_expression(start);
                self.collect_identifiers_from_expression(end);
            }
            Expression::Cast { value, .. } => {
                self.collect_identifiers_from_expression(value);
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::Try { expression, .. } => {
                self.collect_identifiers_from_expression(expression);
            }
            Expression::Spawn { body, .. } => {
                self.collect_identifiers_from_expression(body);
            }
            Expression::Literal(lit) => {
                self.collect_identifiers_from_literal(lit);
            }
            Expression::Self_ { .. } => {
                // No identifiers to track
            }
        }
    }

    fn collect_identifiers_from_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.collect_identifiers_from_expression(expr);
                    }
                }
            }
            Literal::Array(elements, _) => {
                for elem in elements {
                    self.collect_identifiers_from_expression(elem);
                }
            }
            Literal::Dict(pairs, _) => {
                for (key, value) in pairs {
                    self.collect_identifiers_from_expression(key);
                    self.collect_identifiers_from_expression(value);
                }
            }
            Literal::Set(elements, _) => {
                for elem in elements {
                    self.collect_identifiers_from_expression(elem);
                }
            }
            _ => {
                // No identifiers in other literals
            }
        }
    }
}

/// Organize Imports Finder - collects and sorts import declarations
struct OrganizeImportsFinder {
    start_offset: usize,
    end_offset: usize,
    imports: Vec<ImportDecl>,
    has_imports_in_range: bool,
}

#[derive(Debug, Clone)]
struct ImportDecl {
    path: Vec<String>,
    span: Span,
}

impl OrganizeImportsFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            imports: Vec::new(),
            has_imports_in_range: false,
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // Collect all import declarations
        for use_decl in &program.use_decls {
            self.imports.push(ImportDecl {
                path: use_decl.path.clone(),
                span: use_decl.span.clone(),
            });

            // Check if any import is in the requested range
            if self.check_range(&use_decl.span) {
                self.has_imports_in_range = true;
            }
        }
    }

    fn get_organized_imports(&self) -> Option<(String, Span)> {
        if self.imports.is_empty() || !self.has_imports_in_range {
            return None;
        }

        // Sort imports: std library first, then others, all alphabetically
        let mut std_imports: Vec<&ImportDecl> = self.imports.iter()
            .filter(|imp| imp.path.first().map(|s| s.as_str()) == Some("std"))
            .collect();
        let mut other_imports: Vec<&ImportDecl> = self.imports.iter()
            .filter(|imp| imp.path.first().map(|s| s.as_str()) != Some("std"))
            .collect();

        // Sort each group alphabetically
        std_imports.sort_by(|a, b| a.path.cmp(&b.path));
        other_imports.sort_by(|a, b| a.path.cmp(&b.path));

        // Build organized import text
        let mut organized = String::new();
        for imp in &std_imports {
            organized.push_str(&format!("use {};\n", imp.path.join("::")));
        }
        if !std_imports.is_empty() && !other_imports.is_empty() {
            organized.push('\n'); // Blank line between groups
        }
        for imp in &other_imports {
            organized.push_str(&format!("use {};\n", imp.path.join("::")));
        }

        // Find the span covering all imports
        if let (Some(first), Some(last)) = (self.imports.first(), self.imports.last()) {
            let start = first.span.start.min(last.span.start);
            let end = first.span.end.max(last.span.end);
            let span = Span { start, end };
            Some((organized, span))
        } else {
            None
        }
    }
}

/// Type Mismatch Finder - detects potential type mismatches that can be fixed with cast()
struct TypeMismatchFinder {
    start_offset: usize,
    end_offset: usize,
    mismatches: Vec<TypeMismatch>,
}

#[derive(Debug, Clone)]
struct TypeMismatch {
    variable_name: String,
    expected_type: String,  // The type annotation on the variable
    value_span: Span,       // Span of the value being assigned
    value_text: String,     // Text of the value (for generating cast)
}

impl TypeMismatchFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            mismatches: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn get_expression_span(&self, expr: &Expression) -> Span {
        match expr {
            Expression::Literal(lit) => self.get_literal_span(lit),
            Expression::Identifier { span, .. } => span.clone(),
            Expression::Binary { op_span: _, span, .. } => span.clone(),
            Expression::Unary { op_span: _, span, .. } => span.clone(),
            Expression::Call { span, .. } => span.clone(),
            Expression::Assignment { span, .. } => span.clone(),
            Expression::Index { span, .. } => span.clone(),
            Expression::MethodCall { span, .. } => span.clone(),
            Expression::Block(block) => block.span.clone(),
            Expression::EnumConstructor { span, .. } => span.clone(),
            Expression::Match { span, .. } => span.clone(),
            Expression::Try { span, .. } => span.clone(),
            Expression::Self_ { span } => span.clone(),
            Expression::MemberAccess { span, .. } => span.clone(),
            Expression::ConstructorCall { span, .. } => span.clone(),
            Expression::SuperCall { span, .. } => span.clone(),
            Expression::Range { span, .. } => span.clone(),
            Expression::If { span, .. } => span.clone(),
            Expression::Cast { span, .. } => span.clone(),
            Expression::Spawn { span, .. } => span.clone(),
        }
    }

    fn get_literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Bool(_, span) => span.clone(),
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }

    fn visit_program(&mut self, program: &Program) {
        // Check functions
        for func in &program.functions {
            self.visit_function(func);
        }

        // Check classes
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }

        // Check test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }

        // Check bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.visit_block(&func.body);
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { name, ty, value, .. } |
            Statement::Var { name, ty, value, .. } => {
                // Check if the statement is in range
                let value_span = self.get_expression_span(value);
                if self.check_range(&value_span) {
                    self.check_assignment(name, ty, value);
                }
            }
            Statement::If { then_branch, else_branch, .. } => {
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { body, .. } | Statement::For { body, .. } |
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
            _ => {}
        }
    }

    fn check_assignment(&mut self, _var_name: &str, type_ann: &Type, value: &Expression) {
        // Only handle simple identifier or literal assignments for now
        // This is a pragmatic AST-only approach
        let type_name = self.type_to_string(type_ann);

        // Check if this is a numeric type (the common case for type mismatches)
        if !self.is_numeric_type(&type_name) {
            return;  // Only handle numeric types for now
        }

        let value_span = self.get_expression_span(value);

        match value {
            // Case 1: Assigning an identifier (e.g., let y: Int32 = x)
            // We can't know the type of x without HIR, but we can offer to add cast() as a quick fix
            Expression::Identifier { name, .. } => {
                // For identifiers, we always offer cast() as an option
                // The user can apply it if they know there's a type mismatch
                self.mismatches.push(TypeMismatch {
                    variable_name: _var_name.to_string(),
                    expected_type: type_name.clone(),
                    value_span,
                    value_text: name.clone(),
                });
            }

            // Case 2: Assigning an integer literal with a different type suffix
            // (e.g., let x: Int32 = 100i64)
            Expression::Literal(Literal::Integer(_value, int_type, _)) => {
                let literal_type = self.int_type_to_string(*int_type);
                if literal_type != type_name {
                    // Type mismatch detected! Need to construct the literal text
                    let value_text = self.format_int_literal(*_value, *int_type);
                    self.mismatches.push(TypeMismatch {
                        variable_name: _var_name.to_string(),
                        expected_type: type_name.clone(),
                        value_span,
                        value_text,
                    });
                }
            }

            // Case 3: Assigning a float literal with a different type suffix
            // (e.g., let x: Float32 = 3.14f64)
            Expression::Literal(Literal::Float(_value, float_type, _)) => {
                let literal_type = self.float_type_to_string(*float_type);
                if literal_type != type_name {
                    // Type mismatch detected!
                    let value_text = self.format_float_literal(*_value, *float_type);
                    self.mismatches.push(TypeMismatch {
                        variable_name: _var_name.to_string(),
                        expected_type: type_name.clone(),
                        value_span,
                        value_text,
                    });
                }
            }

            _ => {
                // For other expressions, we'd need full type checking
                // Skip for now (future enhancement with HIR integration)
            }
        }
    }

    fn is_numeric_type(&self, type_name: &str) -> bool {
        matches!(
            type_name,
            "Int8" | "Int16" | "Int32" | "Int64" |
            "Float8" | "Float16" | "Float32" | "Float64"
        )
    }

    fn int_type_to_string(&self, int_type: IntType) -> String {
        match int_type {
            IntType::I8 => "Int8".to_string(),
            IntType::I16 => "Int16".to_string(),
            IntType::I32 => "Int32".to_string(),
            IntType::I64 => "Int64".to_string(),
        }
    }

    fn float_type_to_string(&self, float_type: FloatType) -> String {
        match float_type {
            FloatType::F8 => "Float8".to_string(),
            FloatType::F16 => "Float16".to_string(),
            FloatType::F32 => "Float32".to_string(),
            FloatType::F64 => "Float64".to_string(),
        }
    }

    fn format_int_literal(&self, value: i64, int_type: IntType) -> String {
        match int_type {
            IntType::I8 => format!("{}i8", value),
            IntType::I16 => format!("{}i16", value),
            IntType::I32 => format!("{}i32", value),
            IntType::I64 => format!("{}i64", value),
        }
    }

    fn format_float_literal(&self, value: f64, float_type: FloatType) -> String {
        match float_type {
            FloatType::F8 => format!("{}f8", value),
            FloatType::F16 => format!("{}f16", value),
            FloatType::F32 => format!("{}f32", value),
            FloatType::F64 => format!("{}f64", value),
        }
    }

    fn type_to_string(&self, ty: &Type) -> String {
        match ty {
            Type::Bool(_) => "Bool".to_string(),
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::String(_) => "String".to_string(),
            Type::Named(name, _type_args, _) => name.clone(),
            _ => String::new(),  // Skip complex types for now
        }
    }
}

/// Extract Variable - finds extractable expressions that could be extracted to variables
struct ExpressionExtractor {
    start_offset: usize,
    end_offset: usize,
    extractable_expressions: Vec<ExtractableExpression>,
}

#[derive(Debug, Clone)]
struct ExtractableExpression {
    span: Span,
    expression_text: String,  // Text of the expression to extract
    suggested_name: String,    // Suggested variable name
    statement_start: usize,    // Where to insert the variable declaration (before the statement)
}

impl ExpressionExtractor {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            extractable_expressions: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span is exactly within the requested range
        // (for extract variable, we want the user's selection)
        span.start >= self.start_offset && span.end <= self.end_offset
    }

    fn is_extractable(&self, expr: &Expression) -> bool {
        // Don't extract simple literals or identifiers - they're already as simple as can be
        match expr {
            Expression::Literal(Literal::Bool(_, _)) |
            Expression::Literal(Literal::Integer(_, _, _)) |
            Expression::Literal(Literal::Float(_, _, _)) |
            Expression::Literal(Literal::String(_, _)) |
            Expression::Identifier { .. } |
            Expression::Self_ { .. } => false,
            _ => true,  // Everything else is worth extracting
        }
    }

    fn get_expression_span(&self, expr: &Expression) -> Span {
        match expr {
            Expression::Literal(lit) => self.get_literal_span(lit),
            Expression::Identifier { span, .. } => span.clone(),
            Expression::Binary { op_span: _, span, .. } => span.clone(),
            Expression::Unary { op_span: _, span, .. } => span.clone(),
            Expression::Call { span, .. } => span.clone(),
            Expression::Assignment { span, .. } => span.clone(),
            Expression::Index { span, .. } => span.clone(),
            Expression::MethodCall { span, .. } => span.clone(),
            Expression::Block(block) => block.span.clone(),
            Expression::EnumConstructor { span, .. } => span.clone(),
            Expression::Match { span, .. } => span.clone(),
            Expression::Try { span, .. } => span.clone(),
            Expression::Self_ { span } => span.clone(),
            Expression::MemberAccess { span, .. } => span.clone(),
            Expression::ConstructorCall { span, .. } => span.clone(),
            Expression::SuperCall { span, .. } => span.clone(),
            Expression::Range { span, .. } => span.clone(),
            Expression::If { span, .. } => span.clone(),
            Expression::Cast { span, .. } => span.clone(),
            Expression::Spawn { span, .. } => span.clone(),
        }
    }

    fn get_literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Bool(_, span) => span.clone(),
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }

    fn suggest_variable_name(&self, expr: &Expression) -> String {
        // Generate a sensible variable name based on the expression type
        match expr {
            Expression::Binary { op_span: _, .. } => "result".to_string(),
            Expression::Unary { op_span: _, .. } => "value".to_string(),
            Expression::Call { function, .. } => {
                // Use function name as basis
                if function.contains("_") {
                    // Get the last part of the function name
                    function.split("_").last().unwrap_or("result").to_string()
                } else {
                    format!("{}_result", function.to_lowercase())
                }
            }
            Expression::MethodCall { method, .. } => {
                // Use method name as basis
                if method.contains("_") {
                    method.split("_").last().unwrap_or("result").to_string()
                } else {
                    format!("{}_result", method.to_lowercase())
                }
            }
            Expression::Index { .. } => "element".to_string(),
            Expression::EnumConstructor { variant, .. } => {
                format!("{}", variant.to_lowercase())
            }
            Expression::ConstructorCall { class_name, .. } => {
                format!("{}", class_name.to_lowercase())
            }
            Expression::MemberAccess { member, .. } => member.clone(),
            Expression::Cast { .. } => "casted_value".to_string(),
            Expression::Block(_) => "block_result".to_string(),
            Expression::If { .. } => "condition_result".to_string(),
            Expression::Match { .. } => "match_result".to_string(),
            Expression::Range { .. } => "range".to_string(),
            Expression::Spawn { .. } => "spawned_task".to_string(),
            _ => "extracted_var".to_string(),
        }
    }

    fn visit_program(&mut self, program: &Program) {
        // Check functions
        for func in &program.functions {
            self.visit_function(func);
        }

        // Check classes
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }

        // Check test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }

        // Check bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.visit_block(&func.body, func.body.span.start);
    }

    fn visit_block(&mut self, block: &Block, _statement_boundary: usize) {
        for (i, stmt) in block.statements.iter().enumerate() {
            // For each statement, the insertion point is at its start
            let stmt_start = self.get_statement_span(stmt).start;
            self.visit_statement(stmt, stmt_start);

            // For nested blocks, statements can also be inserted
            if i < block.statements.len() {
                self.visit_statement_expressions(stmt, stmt_start);
            }
        }
    }

    fn get_statement_span(&self, stmt: &Statement) -> Span {
        match stmt {
            Statement::Let { span, .. } => span.clone(),
            Statement::Var { span, .. } => span.clone(),
            Statement::Expression(expr) => self.get_expression_span(expr),
            Statement::Return { span, .. } => span.clone(),
            Statement::If { span, .. } => span.clone(),
            Statement::While { span, .. } => span.clone(),
            Statement::For { span, .. } => span.clone(),
            Statement::Print { span, .. } => span.clone(),
            Statement::Concurrent { span, .. } => span.clone(),
        }
    }

    fn visit_statement(&mut self, stmt: &Statement, statement_start: usize) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            Statement::Expression(expr) => {
                self.visit_expression_for_extraction(expr, statement_start);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression_for_extraction(expr, statement_start);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression_for_extraction(condition, statement_start);
                self.visit_block(then_branch, then_branch.span.start);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block, else_block.span.start);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression_for_extraction(condition, statement_start);
                self.visit_block(body, body.span.start);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression_for_extraction(iterable, statement_start);
                self.visit_block(body, body.span.start);
            }
            Statement::Print { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body, body.span.start);
            }
        }
    }

    fn visit_statement_expressions(&mut self, stmt: &Statement, _statement_start: usize) {
        match stmt {
            Statement::If { then_branch, else_branch, .. } => {
                self.visit_block(then_branch, then_branch.span.start);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block, else_block.span.start);
                }
            }
            Statement::While { body, .. } |
            Statement::For { body, .. } |
            Statement::Concurrent { body, .. } => {
                self.visit_block(body, body.span.start);
            }
            _ => {}
        }
    }

    fn visit_expression_for_extraction(&mut self, expr: &Expression, statement_start: usize) {
        let span = self.get_expression_span(expr);

        // Check if this expression is in the selected range and is extractable
        if self.check_range(&span) && self.is_extractable(expr) {
            let suggested_name = self.suggest_variable_name(expr);
            self.extractable_expressions.push(ExtractableExpression {
                span: span.clone(),
                expression_text: String::new(),  // Will be filled in later from source
                suggested_name,
                statement_start,
            });
        }

        // Continue traversing to find nested expressions
        match expr {
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression_for_extraction(left, statement_start);
                self.visit_expression_for_extraction(right, statement_start);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.visit_expression_for_extraction(operand, statement_start);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression_for_extraction(&arg.value, statement_start);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression_for_extraction(object, statement_start);
                for arg in args {
                    self.visit_expression_for_extraction(&arg.value, statement_start);
                }
            }
            Expression::Assignment { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression_for_extraction(object, statement_start);
                self.visit_expression_for_extraction(index, statement_start);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression_for_extraction(object, statement_start);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            _ => {
                // Other expressions don't need deep traversal for extraction
            }
        }
    }
}

/// Represents a class field that can have getter/setter methods generated
#[derive(Debug, Clone)]
struct GeneratableAccessor {
    class_name: String,
    field_name: String,
    field_type: Type,
    is_mutable: bool,  // var vs let
    insert_position: usize,  // Where to insert the method (after the last method or field)
}

/// Finds class fields that could have getter/setter methods generated
struct GetterSetterFinder {
    start_offset: usize,
    end_offset: usize,
    generatable_accessors: Vec<GeneratableAccessor>,
}

impl GetterSetterFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            generatable_accessors: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        for class in &program.classes {
            self.visit_class(class);
        }
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        // Check each field
        for field in &class.fields {
            // Check if the field is in the requested range
            if !self.check_range(&field.span) {
                continue;
            }

            // Determine where to insert the new method
            // Insert after the last method, or after the last field if no methods
            let insert_position = if !class.methods.is_empty() {
                // Insert after the last method
                class.methods.last().unwrap().span.end
            } else if !class.fields.is_empty() {
                // Insert after the last field
                class.fields.last().unwrap().span.end
            } else {
                // Empty class - shouldn't happen
                continue;
            };

            self.generatable_accessors.push(GeneratableAccessor {
                class_name: class.name.clone(),
                field_name: field.name.clone(),
                field_type: field.ty.clone(),
                is_mutable: field.is_mutable,
                insert_position,
            });
        }
    }
}

/// Information about a variable that can be inlined
#[derive(Debug, Clone)]
struct InlineableVariable {
    name: String,
    declaration_span: Span,
    value_span: Span,  // Span of the initializer expression
    value_text: String,  // Text of the initializer expression
    usage_spans: Vec<Span>,  // All places where this variable is used
    statement_span: Span,  // Entire let/var statement including semicolon
}

/// Finds variables that can be inlined (replaced with their initializer)
struct InlineVariableFinder {
    start_offset: usize,
    end_offset: usize,
    inlineable_variables: Vec<InlineableVariable>,
    current_scope_variables: HashMap<String, (Span, Span, String, Span)>,  // name -> (decl_span, value_span, value_text, stmt_span)
    variable_usages: HashMap<String, Vec<Span>>,  // name -> usage spans
    reassigned_variables: HashSet<String>,  // Variables that are reassigned (can't inline)
}

impl InlineVariableFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            inlineable_variables: Vec::new(),
            current_scope_variables: HashMap::new(),
            variable_usages: HashMap::new(),
            reassigned_variables: HashSet::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // First pass: collect variables and track reassignments
        for func in &program.functions {
            self.visit_function_for_declarations(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function_for_declarations(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function_for_declarations(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function_for_declarations(func);
            }
        }

        // Second pass: find variable usages
        for func in &program.functions {
            self.visit_function_for_usages(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function_for_usages(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function_for_usages(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function_for_usages(func);
            }
        }

        // Build list of inlineable variables
        for (name, (decl_span, value_span, value_text, stmt_span)) in &self.current_scope_variables {
            // Skip if variable is reassigned
            if self.reassigned_variables.contains(name) {
                continue;
            }

            // Skip if not in the requested range
            if !self.check_range(decl_span) {
                continue;
            }

            // Get usage spans
            let usage_spans = self.variable_usages.get(name).cloned().unwrap_or_default();

            // Only suggest inlining if variable is actually used
            if usage_spans.is_empty() {
                continue;
            }

            self.inlineable_variables.push(InlineableVariable {
                name: name.clone(),
                declaration_span: decl_span.clone(),
                value_span: value_span.clone(),
                value_text: value_text.clone(),
                usage_spans,
                statement_span: stmt_span.clone(),
            });
        }
    }

    fn visit_function_for_declarations(&mut self, func: &Function) {
        self.visit_block_for_declarations(&func.body);
    }

    fn visit_block_for_declarations(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement_for_declarations(stmt);
        }
    }

    fn visit_statement_for_declarations(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { name, value, span, .. } | Statement::Var { name, value, span, .. } => {
                // Extract the value text from the source (we'll get it from the expression span)
                let value_text = self.expression_to_string(value);

                // Record this variable declaration
                // stmt_span should include the whole statement including semicolon
                // For now, we'll use the span we have (might not include semicolon)
                let value_span = self.get_expression_span(value);
                self.current_scope_variables.insert(
                    name.clone(),
                    (span.clone(), value_span, value_text, span.clone())
                );

                // Visit nested expressions for nested declarations
                self.visit_expression_for_declarations(value);
            }
            Statement::Expression(expr) => {
                // Check for assignments (which would mark variables as reassigned)
                if let Expression::Assignment { target, .. } = expr {
                    if let Expression::Identifier { name, .. } = &**target {
                        self.reassigned_variables.insert(name.clone());
                    }
                }
                self.visit_expression_for_declarations(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression_for_declarations(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression_for_declarations(condition);
                self.visit_block_for_declarations(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block_for_declarations(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression_for_declarations(condition);
                self.visit_block_for_declarations(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression_for_declarations(iterable);
                self.visit_block_for_declarations(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression_for_declarations(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block_for_declarations(body);
            }
        }
    }

    fn visit_expression_for_declarations(&mut self, expr: &Expression) {
        // Recursively visit expressions to find nested let/var (which don't exist in Plat)
        // and to find assignments
        match expr {
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression_for_declarations(left);
                self.visit_expression_for_declarations(right);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression_for_declarations(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression_for_declarations(object);
                for arg in args {
                    self.visit_expression_for_declarations(&arg.value);
                }
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression_for_declarations(object);
                self.visit_expression_for_declarations(index);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression_for_declarations(object);
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression_for_declarations(target);
                self.visit_expression_for_declarations(value);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression_for_declarations(value);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression_for_declarations(&arg.value);
                }
            }
            _ => {}
        }
    }

    fn visit_function_for_usages(&mut self, func: &Function) {
        self.visit_block_for_usages(&func.body);
    }

    fn visit_block_for_usages(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement_for_usages(stmt);
        }
    }

    fn visit_statement_for_usages(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression_for_usages(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression_for_usages(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression_for_usages(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression_for_usages(condition);
                self.visit_block_for_usages(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block_for_usages(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression_for_usages(condition);
                self.visit_block_for_usages(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression_for_usages(iterable);
                self.visit_block_for_usages(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression_for_usages(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block_for_usages(body);
            }
        }
    }

    fn visit_expression_for_usages(&mut self, expr: &Expression) {
        match expr {
            Expression::Identifier { name, span } => {
                // This is a usage of a variable
                self.variable_usages.entry(name.clone()).or_insert_with(Vec::new).push(span.clone());
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression_for_usages(left);
                self.visit_expression_for_usages(right);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression_for_usages(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression_for_usages(object);
                for arg in args {
                    self.visit_expression_for_usages(&arg.value);
                }
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression_for_usages(object);
                self.visit_expression_for_usages(index);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression_for_usages(object);
            }
            Expression::Assignment { target: _, value, .. } => {
                // Don't count the target as a usage (it's being assigned to)
                // Only count the value side
                self.visit_expression_for_usages(value);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression_for_usages(value);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression_for_usages(&arg.value);
                }
            }
            _ => {}
        }
    }

    fn expression_to_string(&self, expr: &Expression) -> String {
        // Simple conversion of expression to string
        // For now, we'll use a basic representation
        match expr {
            Expression::Literal(lit) => self.literal_to_string(lit),
            Expression::Identifier { name, .. } => {
                name.clone()
            }
            Expression::Binary { left, op, op_span: _, right, .. } => {
                format!("{} {} {}", self.expression_to_string(left), Self::binary_op_to_string(op), self.expression_to_string(right))
            }
            Expression::Call { function, args, .. } => {
                let arg_strs: Vec<String> = args.iter().map(|arg| {
                    format!("{} = {}", arg.name, self.expression_to_string(&arg.value))
                }).collect();
                format!("{}({})", function, arg_strs.join(", "))
            }
            Expression::MethodCall { object, method, args, .. } => {
                let arg_strs: Vec<String> = args.iter().map(|arg| {
                    format!("{} = {}", arg.name, self.expression_to_string(&arg.value))
                }).collect();
                format!("{}.{}({})", self.expression_to_string(object), method, arg_strs.join(", "))
            }
            Expression::MemberAccess { object, member, .. } => {
                format!("{}.{}", self.expression_to_string(object), member)
            }
            Expression::ConstructorCall { class_name, .. } => {
                format!("{}::new()", class_name)
            }
            Expression::Cast { value, target_type, .. } => {
                format!("cast(value = {}, target = {})", self.expression_to_string(value), Self::type_to_string(target_type))
            }
            _ => {
                // For complex expressions, we'd need to reconstruct them properly
                // For now, return a placeholder
                "/* complex expression */".to_string()
            }
        }
    }

    fn literal_to_string(&self, lit: &Literal) -> String {
        match lit {
            Literal::Bool(value, _) => value.to_string(),
            Literal::Integer(value, ty, _) => {
                format!("{}{}", value, Self::int_type_to_suffix(ty))
            }
            Literal::Float(value, ty, _) => {
                format!("{}{}", value, Self::float_type_to_suffix(ty))
            }
            Literal::String(value, _) => {
                format!("\"{}\"", value)
            }
            Literal::InterpolatedString(_, _) => {
                "/* interpolated string */".to_string()
            }
            Literal::Array(_, _) => {
                "/* array literal */".to_string()
            }
            Literal::Dict(_, _) => {
                "/* dict literal */".to_string()
            }
            Literal::Set(_, _) => {
                "/* set literal */".to_string()
            }
        }
    }

    fn int_type_to_suffix(ty: &IntType) -> &'static str {
        match ty {
            IntType::I8 => "i8",
            IntType::I16 => "i16",
            IntType::I32 => "i32",
            IntType::I64 => "i64",
        }
    }

    fn float_type_to_suffix(ty: &FloatType) -> &'static str {
        match ty {
            FloatType::F8 => "f8",
            FloatType::F16 => "f16",
            FloatType::F32 => "f32",
            FloatType::F64 => "f64",
        }
    }

    fn binary_op_to_string(op: &BinaryOp) -> &'static str {
        match op {
            BinaryOp::Add => "+",
            BinaryOp::Subtract => "-",
            BinaryOp::Multiply => "*",
            BinaryOp::Divide => "/",
            BinaryOp::Modulo => "%",
            BinaryOp::Equal => "==",
            BinaryOp::NotEqual => "!=",
            BinaryOp::Less => "<",
            BinaryOp::LessEqual => "<=",
            BinaryOp::Greater => ">",
            BinaryOp::GreaterEqual => ">=",
            BinaryOp::And => "&&",
            BinaryOp::Or => "||",
        }
    }

    fn type_to_string(ty: &Type) -> String {
        match ty {
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::String(_) => "String".to_string(),
            Type::Bool(_) => "Bool".to_string(),
            Type::Named(name, _, _) => name.clone(),
            Type::List(elem_ty, _) => format!("List<{}>", Self::type_to_string(elem_ty)),
            Type::Dict(key_ty, val_ty, _) => {
                format!("Dict<{}, {}>", Self::type_to_string(key_ty), Self::type_to_string(val_ty))
            }
            Type::Set(elem_ty, _) => format!("Set<{}>", Self::type_to_string(elem_ty)),
        }
    }

    fn get_expression_span(&self, expr: &Expression) -> Span {
        match expr {
            Expression::Literal(lit) => self.get_literal_span(lit),
            Expression::Identifier { span, .. } => span.clone(),
            Expression::Binary { op_span: _, span, .. } => span.clone(),
            Expression::Unary { op_span: _, span, .. } => span.clone(),
            Expression::Call { span, .. } => span.clone(),
            Expression::Assignment { span, .. } => span.clone(),
            Expression::Index { span, .. } => span.clone(),
            Expression::MethodCall { span, .. } => span.clone(),
            Expression::Block(block) => block.span.clone(),
            Expression::EnumConstructor { span, .. } => span.clone(),
            Expression::Match { span, .. } => span.clone(),
            Expression::Try { span, .. } => span.clone(),
            Expression::Self_ { span } => span.clone(),
            Expression::MemberAccess { span, .. } => span.clone(),
            Expression::ConstructorCall { span, .. } => span.clone(),
            Expression::SuperCall { span, .. } => span.clone(),
            Expression::Range { span, .. } => span.clone(),
            Expression::If { span, .. } => span.clone(),
            Expression::Cast { span, .. } => span.clone(),
            Expression::Spawn { span, .. } => span.clone(),
        }
    }

    fn get_literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Bool(_, span) => span.clone(),
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }
}

/// Information about a missing virtual method that should be implemented
#[derive(Debug, Clone)]
struct MissingVirtualMethod {
    class_name: String,
    method_name: String,
    method: Function,  // The virtual method from parent class
    insert_position: usize,  // Byte offset where to insert the method
}

/// Finds classes that are missing implementations of virtual methods from parent class
struct MissingVirtualMethodsFinder {
    start_offset: usize,
    end_offset: usize,
    missing_methods: Vec<MissingVirtualMethod>,
    // Cache of all classes for parent lookups
    all_classes: HashMap<String, ClassDecl>,
}

impl MissingVirtualMethodsFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            missing_methods: Vec::new(),
            all_classes: HashMap::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // First pass: collect all classes
        for class in &program.classes {
            self.all_classes.insert(class.name.clone(), class.clone());
        }

        // Second pass: check for missing virtual methods
        for class in &program.classes {
            self.visit_class(class);
        }
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        // Only process classes that are in the requested range
        if !self.check_range(&class.span) {
            return;
        }

        // Only process classes that extend a parent
        let Some(ref parent_name) = class.parent_class else {
            return;
        };

        // Look up the parent class
        let Some(parent_class) = self.all_classes.get(parent_name) else {
            return;
        };

        // Collect all virtual methods from parent class
        let virtual_methods: Vec<_> = parent_class
            .methods
            .iter()
            .filter(|m| m.is_virtual)
            .collect();

        if virtual_methods.is_empty() {
            return;
        }

        // Collect method names that are already implemented in this class
        let implemented_methods: std::collections::HashSet<_> = class
            .methods
            .iter()
            .map(|m| m.name.as_str())
            .collect();

        // Find virtual methods that are not implemented
        for virtual_method in virtual_methods {
            if !implemented_methods.contains(virtual_method.name.as_str()) {
                // This virtual method is not overridden
                // Find where to insert it (after existing methods or fields)
                let insert_position = if let Some(last_method) = class.methods.last() {
                    last_method.span.end
                } else if let Some(last_field) = class.fields.last() {
                    last_field.span.end
                } else {
                    // No methods or fields - would insert after class name
                    // This is tricky, so skip for now
                    continue;
                };

                self.missing_methods.push(MissingVirtualMethod {
                    class_name: class.name.clone(),
                    method_name: virtual_method.name.clone(),
                    method: virtual_method.clone(),
                    insert_position,
                });
            }
        }
    }
}

/// Information about a function that can have a test generated
#[derive(Debug, Clone)]
struct TestableFunction {
    function_name: String,
    function: Function,
    insert_position: usize,  // Where to insert the test block (after the function)
}

/// Finds public functions that could have tests generated
struct TestGeneratorFinder {
    start_offset: usize,
    end_offset: usize,
    testable_functions: Vec<TestableFunction>,
}

impl TestGeneratorFinder {
    fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            testable_functions: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    fn visit_program(&mut self, program: &Program) {
        // Find all public functions (not in test blocks) that could have tests
        for func in &program.functions {
            // Skip if not in range
            if !self.check_range(&func.span) {
                continue;
            }

            // Skip if function name starts with test_ (already a test)
            if func.name.starts_with("test_") {
                continue;
            }

            // Skip main function
            if func.name == "main" {
                continue;
            }

            // Only generate tests for public functions
            if !func.is_public {
                continue;
            }

            // Add to testable functions
            self.testable_functions.push(TestableFunction {
                function_name: func.name.clone(),
                function: func.clone(),
                insert_position: func.span.end,
            });
        }
    }
}

/// Helper to build semantic tokens from AST nodes
struct SemanticTokenBuilder {
    tokens: Vec<SemanticToken>,
    source: String,
    prev_line: u32,
    prev_start: u32,
}

impl SemanticTokenBuilder {
    fn new(source: &str) -> Self {
        Self {
            tokens: Vec::new(),
            source: source.to_string(),
            prev_line: 0,
            prev_start: 0,
        }
    }

    fn build(self) -> Vec<SemanticToken> {
        self.tokens
    }

    /// Add a token at the given span
    fn add_token(&mut self, span: &plat_lexer::Span, token_type: u32, modifiers: u32) {
        // Convert byte offsets to line/column
        let (line, col) = self.offset_to_position(span.start);
        let length = (span.end - span.start) as u32;

        let delta_line = if line >= self.prev_line {
            line - self.prev_line
        } else {
            0
        };

        let delta_start = if delta_line == 0 {
            if col >= self.prev_start {
                col - self.prev_start
            } else {
                0
            }
        } else {
            col
        };

        self.tokens.push(SemanticToken {
            delta_line,
            delta_start,
            length,
            token_type,
            token_modifiers_bitset: modifiers,
        });

        self.prev_line = line;
        self.prev_start = col;
    }

    /// Convert byte offset to (line, column)
    fn offset_to_position(&self, offset: usize) -> (u32, u32) {
        let mut line = 0u32;
        let mut col = 0u32;
        let mut current = 0;

        for ch in self.source.chars() {
            if current >= offset {
                break;
            }
            if ch == '\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
            current += ch.len_utf8();
        }

        (line, col)
    }

    // Token type indices matching the legend in initialize()
    const KEYWORD: u32 = 0;
    const TYPE: u32 = 1;
    const FUNCTION: u32 = 2;
    const VARIABLE: u32 = 3;
    const PARAMETER: u32 = 4;
    const STRING: u32 = 5;
    const NUMBER: u32 = 6;
    const COMMENT: u32 = 7;
    const OPERATOR: u32 = 8;
    const NAMESPACE: u32 = 9;
    const CLASS: u32 = 10;
    const ENUM: u32 = 11;
    const ENUM_MEMBER: u32 = 12;
    const METHOD: u32 = 13;

    // Token modifier bitflags
    const DECLARATION: u32 = 1 << 0;
    const READONLY: u32 = 1 << 2;

    fn visit_program(&mut self, program: &Program) {
        for func in &program.functions {
            self.visit_function(func);
        }
        for enum_decl in &program.enums {
            self.visit_enum(enum_decl);
        }
        for class in &program.classes {
            self.visit_class(class);
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        // Function name
        self.add_token(&func.span, Self::FUNCTION, Self::DECLARATION);

        // Parameters
        for param in &func.params {
            // Highlight parameter name
            self.add_token(&param.name_span, Self::PARAMETER, Self::DECLARATION);
            self.visit_type(&param.ty);
        }

        // Return type
        if let Some(ret_ty) = &func.return_type {
            self.visit_type(ret_ty);
        }

        // Body
        self.visit_block(&func.body);
    }

    fn visit_enum(&mut self, enum_decl: &EnumDecl) {
        // Enum name
        self.add_token(&enum_decl.span, Self::ENUM, Self::DECLARATION);

        // Variants
        for variant in &enum_decl.variants {
            self.add_token(&variant.span, Self::ENUM_MEMBER, Self::DECLARATION);
            for field_type in &variant.fields {
                self.visit_type(field_type);
            }
        }

        // Methods
        for method in &enum_decl.methods {
            self.visit_function(method);
        }
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        // Class name
        self.add_token(&class.span, Self::CLASS, Self::DECLARATION);

        // Fields
        for field in &class.fields {
            let modifiers = if field.is_mutable {
                0
            } else {
                Self::READONLY
            };
            self.add_token(&field.span, Self::VARIABLE, Self::DECLARATION | modifiers);
            self.visit_type(&field.ty);
        }

        // Methods
        for method in &class.methods {
            self.add_token(&method.span, Self::METHOD, Self::DECLARATION);
            self.visit_function(method);
        }
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { ty, value, .. } => {
                self.visit_type(ty);
                self.visit_expression(value);
            }
            Statement::Var { ty, value, .. } => {
                self.visit_type(ty);
                self.visit_expression(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression(condition);
                self.visit_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression(iterable);
                self.visit_block(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
        }
    }

    fn visit_expression(&mut self, expr: &Expression) {
        match expr {
            Expression::Literal(lit) => {
                self.visit_literal(lit);
            }
            Expression::Binary { left, op_span, right, .. } => {
                self.visit_expression(left);
                // Highlight the operator
                self.add_token(op_span, Self::OPERATOR, 0);
                self.visit_expression(right);
            }
            Expression::Unary { op_span, operand, .. } => {
                // Highlight the operator
                self.add_token(op_span, Self::OPERATOR, 0);
                self.visit_expression(operand);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression(target);
                self.visit_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression(object);
                self.visit_expression(index);
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression(object);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
            Expression::Try { expression, .. } => {
                self.visit_expression(expression);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression(object);
            }
            Expression::ConstructorCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Range { start, end, .. } => {
                self.visit_expression(start);
                self.visit_expression(end);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.visit_expression(else_expr);
                }
            }
            Expression::Cast { value, target_type, .. } => {
                self.visit_expression(value);
                self.visit_type(target_type);
            }
            Expression::Spawn { body, .. } => {
                self.visit_expression(body);
            }
            Expression::Identifier { .. } | Expression::Self_ { .. } => {
                // Identifiers are handled contextually
            }
        }
    }

    fn visit_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::String(_, span) => {
                self.add_token(span, Self::STRING, 0);
            }
            Literal::Integer(_, _, span) | Literal::Float(_, _, span) => {
                self.add_token(span, Self::NUMBER, 0);
            }
            Literal::Bool(_, span) => {
                self.add_token(span, Self::KEYWORD, 0);
            }
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.visit_expression(expr);
                    }
                }
            }
            Literal::Array(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            Literal::Dict(pairs, _) => {
                for (key, value) in pairs {
                    self.visit_expression(key);
                    self.visit_expression(value);
                }
            }
            Literal::Set(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
        }
    }

    fn visit_type(&mut self, ty: &Type) {
        // Now that Type variants have spans, we can highlight them
        let span = ty.span();
        self.add_token(&span, Self::TYPE, 0);

        // For collection types, recursively visit inner types
        match ty {
            Type::List(inner, _) => self.visit_type(inner),
            Type::Dict(key, value, _) => {
                self.visit_type(key);
                self.visit_type(value);
            }
            Type::Set(inner, _) => self.visit_type(inner),
            Type::Named(_, type_args, _) => {
                // Visit generic type parameters
                for type_arg in type_args {
                    self.visit_type(type_arg);
                }
            }
            _ => {}
        }
    }
}

/// Helper to build hover information from AST nodes
struct HoverInfoBuilder;

impl HoverInfoBuilder {
    /// Find symbol information in the AST and format it as markdown
    fn find_symbol_info(program: &Program, symbol_name: &str) -> Option<String> {
        // Search for functions
        for func in &program.functions {
            if func.name == symbol_name {
                return Some(Self::format_function(func));
            }
        }

        // Search for classes
        for class in &program.classes {
            if class.name == symbol_name {
                return Some(Self::format_class(class));
            }

            // Search for methods
            for method in &class.methods {
                let qualified_name = format!("{}::{}", class.name, method.name);
                if qualified_name == symbol_name || method.name == symbol_name {
                    return Some(Self::format_method(&class.name, method));
                }
            }
        }

        // Search for enums
        for enum_decl in &program.enums {
            if enum_decl.name == symbol_name {
                return Some(Self::format_enum(enum_decl));
            }

            // Search for variants
            for variant in &enum_decl.variants {
                let qualified_name = format!("{}::{}", enum_decl.name, variant.name);
                if qualified_name == symbol_name || variant.name == symbol_name {
                    return Some(Self::format_variant(&enum_decl.name, variant));
                }
            }
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                if func.name == symbol_name {
                    return Some(Self::format_test_function(func));
                }
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                if func.name == symbol_name {
                    return Some(Self::format_bench_function(func));
                }
            }
        }

        None
    }

    /// Format local symbol information (variables and parameters)
    fn format_local_symbol(symbol: &LocalSymbolInfo) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        // Show the kind and declaration
        match symbol.kind {
            LocalSymbolKind::Parameter => {
                result.push_str(&format!("{}: {}", symbol.name, Self::format_type(&symbol.ty)));
            }
            LocalSymbolKind::LetVariable => {
                result.push_str(&format!("let {}: {}", symbol.name, Self::format_type(&symbol.ty)));
            }
            LocalSymbolKind::VarVariable => {
                result.push_str(&format!("var {}: {}", symbol.name, Self::format_type(&symbol.ty)));
            }
        }

        result.push_str("\n```\n");

        // Add description based on kind
        match symbol.kind {
            LocalSymbolKind::Parameter => {
                result.push_str(&format!("\n**Parameter**: `{}`", symbol.name));
            }
            LocalSymbolKind::LetVariable => {
                result.push_str(&format!("\n**Variable** (immutable): `{}`", symbol.name));
            }
            LocalSymbolKind::VarVariable => {
                result.push_str(&format!("\n**Variable** (mutable): `{}`", symbol.name));
            }
        }

        result
    }

    fn format_function(func: &Function) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        // Add visibility and modifiers
        if func.is_public {
            result.push_str("pub ");
        }

        result.push_str("fn ");
        result.push_str(&func.name);
        result.push('(');

        // Parameters
        for (i, param) in func.params.iter().enumerate() {
            if i > 0 {
                result.push_str(", ");
            }
            result.push_str(&param.name);
            result.push_str(": ");
            result.push_str(&Self::format_type(&param.ty));
        }

        result.push(')');

        // Return type
        if let Some(ret_ty) = &func.return_type {
            result.push_str(" -> ");
            result.push_str(&Self::format_type(ret_ty));
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Function**: `{}`", func.name));

        result
    }

    fn format_class(class: &ClassDecl) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        if class.is_public {
            result.push_str("pub ");
        }

        result.push_str("class ");
        result.push_str(&class.name);

        if let Some(parent) = &class.parent_class {
            result.push_str(" extends ");
            result.push_str(parent);
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Class**: `{}`", class.name));

        // Show field count and method count
        result.push_str(&format!("\n\n- {} field(s)", class.fields.len()));
        result.push_str(&format!("\n- {} method(s)", class.methods.len()));

        result
    }

    fn format_method(class_name: &str, method: &Function) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        if method.is_public {
            result.push_str("pub ");
        }
        if method.is_virtual {
            result.push_str("virtual ");
        }
        if method.is_override {
            result.push_str("override ");
        }

        result.push_str("fn ");
        result.push_str(&method.name);
        result.push('(');

        // Parameters (skip 'self' if it's the first param)
        let params_to_show: Vec<_> = method.params.iter()
            .filter(|p| p.name != "self")
            .collect();

        for (i, param) in params_to_show.iter().enumerate() {
            if i > 0 {
                result.push_str(", ");
            }
            result.push_str(&param.name);
            result.push_str(": ");
            result.push_str(&Self::format_type(&param.ty));
        }

        result.push(')');

        // Return type
        if let Some(ret_ty) = &method.return_type {
            result.push_str(" -> ");
            result.push_str(&Self::format_type(ret_ty));
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Method**: `{}::{}`", class_name, method.name));

        result
    }

    fn format_enum(enum_decl: &EnumDecl) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        if enum_decl.is_public {
            result.push_str("pub ");
        }

        result.push_str("enum ");
        result.push_str(&enum_decl.name);
        result.push_str("\n```\n");
        result.push_str(&format!("\n**Enum**: `{}`", enum_decl.name));

        // Show variants
        result.push_str(&format!("\n\n**Variants** ({}):", enum_decl.variants.len()));
        for variant in &enum_decl.variants {
            result.push_str("\n- `");
            result.push_str(&variant.name);
            if !variant.fields.is_empty() {
                result.push('(');
                for (i, field) in variant.fields.iter().enumerate() {
                    if i > 0 {
                        result.push_str(", ");
                    }
                    result.push_str(&Self::format_type(field));
                }
                result.push(')');
            }
            result.push('`');
        }

        result
    }

    fn format_variant(enum_name: &str, variant: &EnumVariant) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");
        result.push_str(enum_name);
        result.push_str("::");
        result.push_str(&variant.name);

        if !variant.fields.is_empty() {
            result.push('(');
            for (i, field) in variant.fields.iter().enumerate() {
                if i > 0 {
                    result.push_str(", ");
                }
                result.push_str(&Self::format_type(field));
            }
            result.push(')');
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Enum Variant**: `{}::{}`", enum_name, variant.name));

        result
    }

    fn format_test_function(func: &Function) -> String {
        let mut result = Self::format_function(func);
        result.push_str("\n\n*Test function*");
        result
    }

    fn format_bench_function(func: &Function) -> String {
        let mut result = Self::format_function(func);
        result.push_str("\n\n*Benchmark function*");
        result
    }

    fn format_type(ty: &Type) -> String {
        match ty {
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::Bool(_) => "Bool".to_string(),
            Type::String(_) => "String".to_string(),
            Type::List(elem_ty, _) => {
                format!("List<{}>", Self::format_type(elem_ty))
            }
            Type::Dict(key_ty, val_ty, _) => {
                format!("Dict<{}, {}>", Self::format_type(key_ty), Self::format_type(val_ty))
            }
            Type::Set(elem_ty, _) => {
                format!("Set<{}>", Self::format_type(elem_ty))
            }
            Type::Named(name, type_args, _) => {
                if type_args.is_empty() {
                    name.clone()
                } else {
                    let mut result = name.clone();
                    result.push('<');
                    for (i, arg) in type_args.iter().enumerate() {
                        if i > 0 {
                            result.push_str(", ");
                        }
                        result.push_str(&Self::format_type(arg));
                    }
                    result.push('>');
                    result
                }
            }
        }
    }
}

/// Helper to build document symbols (outline view) from AST
struct DocumentSymbolBuilder {
    source: String,
}

#[allow(deprecated)]
impl DocumentSymbolBuilder {
    fn new(source: &str) -> Self {
        Self {
            source: source.to_string(),
        }
    }

    /// Build document symbols from the AST
    fn build_symbols(&mut self, program: &Program) -> Vec<DocumentSymbol> {
        let mut symbols = Vec::new();

        // Add functions
        for func in &program.functions {
            symbols.push(self.build_function_symbol(func));
        }

        // Add classes
        for class in &program.classes {
            symbols.push(self.build_class_symbol(class));
        }

        // Add enums
        for enum_decl in &program.enums {
            symbols.push(self.build_enum_symbol(enum_decl));
        }

        // Add test blocks
        for test_block in &program.test_blocks {
            let mut test_symbols = Vec::new();
            for func in &test_block.functions {
                test_symbols.push(self.build_test_symbol(func));
            }

            // Create a container symbol for the test block
            if !test_symbols.is_empty() {
                // Use the span of the first and last test
                let first_span = &test_block.functions[0].span;
                let last_span = &test_block.functions.last().unwrap().span;
                let range = Range {
                    start: offset_to_position(&self.source, first_span.start),
                    end: offset_to_position(&self.source, last_span.end),
                };

                symbols.push(DocumentSymbol {
                    name: "test".to_string(),
                    detail: Some(format!("{} test(s)", test_symbols.len())),
                    kind: SymbolKind::MODULE,
                    range,
                    selection_range: range,
                    children: Some(test_symbols),
                    tags: None,
                    deprecated: None,
                });
            }
        }

        // Add benchmark blocks
        for bench_block in &program.bench_blocks {
            let mut bench_symbols = Vec::new();
            for func in &bench_block.functions {
                bench_symbols.push(self.build_bench_symbol(func));
            }

            // Create a container symbol for the bench block
            if !bench_symbols.is_empty() {
                let first_span = &bench_block.functions[0].span;
                let last_span = &bench_block.functions.last().unwrap().span;
                let range = Range {
                    start: offset_to_position(&self.source, first_span.start),
                    end: offset_to_position(&self.source, last_span.end),
                };

                symbols.push(DocumentSymbol {
                    name: "bench".to_string(),
                    detail: Some(format!("{} benchmark(s)", bench_symbols.len())),
                    kind: SymbolKind::MODULE,
                    range,
                    selection_range: range,
                    children: Some(bench_symbols),
                    tags: None,
                    deprecated: None,
                });
            }
        }

        symbols
    }

    fn build_function_symbol(&self, func: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &func.span);
        let params_str = func
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, format_type_simple(&p.ty)))
            .collect::<Vec<_>>()
            .join(", ");

        let detail = if let Some(ret_ty) = &func.return_type {
            format!("({}) -> {}", params_str, format_type_simple(ret_ty))
        } else {
            format!("({})", params_str)
        };

        DocumentSymbol {
            name: func.name.clone(),
            detail: Some(detail),
            kind: SymbolKind::FUNCTION,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }

    fn build_class_symbol(&self, class: &ClassDecl) -> DocumentSymbol {
        let range = span_to_range(&self.source, &class.span);
        let mut children = Vec::new();

        // Add fields as children
        for field in &class.fields {
            let field_range = span_to_range(&self.source, &field.span);
            let field_kind = if field.is_mutable {
                "var"
            } else {
                "let"
            };

            children.push(DocumentSymbol {
                name: field.name.clone(),
                detail: Some(format!("{}: {}", field_kind, format_type_simple(&field.ty))),
                kind: SymbolKind::FIELD,
                range: field_range,
                selection_range: field_range,
                children: None,
                tags: None,
                deprecated: None,
            });
        }

        // Add methods as children
        for method in &class.methods {
            children.push(self.build_method_symbol(method));
        }

        let detail = if let Some(parent) = &class.parent_class {
            format!("extends {}", parent)
        } else {
            String::new()
        };

        DocumentSymbol {
            name: class.name.clone(),
            detail: if detail.is_empty() { None } else { Some(detail) },
            kind: SymbolKind::CLASS,
            range,
            selection_range: range,
            children: if children.is_empty() { None } else { Some(children) },
            tags: None,
            deprecated: None,
        }
    }

    fn build_method_symbol(&self, method: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &method.span);
        let params_str = method
            .params
            .iter()
            .filter(|p| p.name != "self")
            .map(|p| format!("{}: {}", p.name, format_type_simple(&p.ty)))
            .collect::<Vec<_>>()
            .join(", ");

        let mut modifiers = Vec::new();
        if method.is_virtual {
            modifiers.push("virtual");
        }
        if method.is_override {
            modifiers.push("override");
        }

        let detail = if let Some(ret_ty) = &method.return_type {
            if modifiers.is_empty() {
                format!("({}) -> {}", params_str, format_type_simple(ret_ty))
            } else {
                format!("{} ({}) -> {}", modifiers.join(" "), params_str, format_type_simple(ret_ty))
            }
        } else {
            if modifiers.is_empty() {
                format!("({})", params_str)
            } else {
                format!("{} ({})", modifiers.join(" "), params_str)
            }
        };

        DocumentSymbol {
            name: method.name.clone(),
            detail: Some(detail),
            kind: SymbolKind::METHOD,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }

    fn build_enum_symbol(&self, enum_decl: &EnumDecl) -> DocumentSymbol {
        let range = span_to_range(&self.source, &enum_decl.span);
        let mut children = Vec::new();

        // Add variants as children
        for variant in &enum_decl.variants {
            let variant_range = span_to_range(&self.source, &variant.span);
            let detail = if variant.fields.is_empty() {
                None
            } else {
                let fields_str = variant
                    .fields
                    .iter()
                    .map(|f| format_type_simple(f))
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(format!("({})", fields_str))
            };

            children.push(DocumentSymbol {
                name: variant.name.clone(),
                detail,
                kind: SymbolKind::ENUM_MEMBER,
                range: variant_range,
                selection_range: variant_range,
                children: None,
                tags: None,
                deprecated: None,
            });
        }

        // Add enum methods as children
        for method in &enum_decl.methods {
            children.push(self.build_method_symbol(method));
        }

        DocumentSymbol {
            name: enum_decl.name.clone(),
            detail: Some(format!("{} variant(s)", enum_decl.variants.len())),
            kind: SymbolKind::ENUM,
            range,
            selection_range: range,
            children: if children.is_empty() { None } else { Some(children) },
            tags: None,
            deprecated: None,
        }
    }

    fn build_test_symbol(&self, func: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &func.span);
        DocumentSymbol {
            name: func.name.clone(),
            detail: Some("test".to_string()),
            kind: SymbolKind::FUNCTION,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }

    fn build_bench_symbol(&self, func: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &func.span);
        DocumentSymbol {
            name: func.name.clone(),
            detail: Some("benchmark".to_string()),
            kind: SymbolKind::FUNCTION,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }
}

/// Helper to build signature help from function signatures
struct SignatureHelpBuilder;

impl SignatureHelpBuilder {
    /// Find function signature information in the AST
    fn find_function_signature(program: &Program, function_name: &str) -> Option<SignatureInformation> {
        // Search for functions
        for func in &program.functions {
            if func.name == function_name {
                return Some(Self::build_signature(func));
            }
        }

        // Search for methods in classes
        for class in &program.classes {
            for method in &class.methods {
                if method.name == function_name {
                    return Some(Self::build_signature(method));
                }
            }
        }

        // Search for enum methods
        for enum_decl in &program.enums {
            for method in &enum_decl.methods {
                if method.name == function_name {
                    return Some(Self::build_signature(method));
                }
            }
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                if func.name == function_name {
                    return Some(Self::build_signature(func));
                }
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                if func.name == function_name {
                    return Some(Self::build_signature(func));
                }
            }
        }

        None
    }

    /// Build signature information from a function
    fn build_signature(func: &Function) -> SignatureInformation {
        // Build the signature label
        let mut label = String::new();
        label.push_str(&func.name);
        label.push('(');

        let mut parameters = Vec::new();

        for (i, param) in func.params.iter().enumerate() {
            if i > 0 {
                label.push_str(", ");
            }

            let param_start = label.len();
            label.push_str(&param.name);
            label.push_str(": ");
            label.push_str(&Self::format_type(&param.ty));
            let param_end = label.len();

            parameters.push(ParameterInformation {
                label: ParameterLabel::LabelOffsets([param_start as u32, param_end as u32]),
                documentation: None,
            });
        }

        label.push(')');

        // Add return type
        if let Some(ret_ty) = &func.return_type {
            label.push_str(" -> ");
            label.push_str(&Self::format_type(ret_ty));
        }

        SignatureInformation {
            label,
            documentation: None,
            parameters: Some(parameters),
            active_parameter: None,
        }
    }

    fn format_type(ty: &Type) -> String {
        match ty {
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::Bool(_) => "Bool".to_string(),
            Type::String(_) => "String".to_string(),
            Type::List(elem_ty, _) => {
                format!("List<{}>", Self::format_type(elem_ty))
            }
            Type::Dict(key_ty, val_ty, _) => {
                format!("Dict<{}, {}>", Self::format_type(key_ty), Self::format_type(val_ty))
            }
            Type::Set(elem_ty, _) => {
                format!("Set<{}>", Self::format_type(elem_ty))
            }
            Type::Named(name, type_args, _) => {
                if type_args.is_empty() {
                    name.clone()
                } else {
                    let mut result = name.clone();
                    result.push('<');
                    for (i, arg) in type_args.iter().enumerate() {
                        if i > 0 {
                            result.push_str(", ");
                        }
                        result.push_str(&Self::format_type(arg));
                    }
                    result.push('>');
                    result
                }
            }
        }
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for PlatLanguageServer {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        // Initialize workspace cache if we have a workspace root
        if let Some(root_uri) = params.root_uri {
            if let Ok(root_path) = root_uri.to_file_path() {
                let mut cache = self.workspace_cache.write().await;
                cache.init(root_path.clone());
                drop(cache); // Release lock before indexing

                // Index workspace in the background
                self.client
                    .log_message(MessageType::INFO, format!("Indexing workspace: {}", root_path.display()))
                    .await;

                let cache_clone = self.workspace_cache.clone();
                let client_clone = self.client.clone();
                tokio::spawn(async move {
                    if let Err(e) = Self::index_workspace(cache_clone.clone(), root_path).await {
                        client_clone
                            .log_message(MessageType::ERROR, format!("Failed to index workspace: {}", e))
                            .await;
                    } else {
                        client_clone
                            .log_message(MessageType::INFO, "Workspace indexing complete")
                            .await;
                    }
                });
            }
        }

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                completion_provider: Some(CompletionOptions {
                    resolve_provider: Some(false),
                    trigger_characters: Some(vec![".".to_string(), ":".to_string()]),
                    ..Default::default()
                }),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".to_string(), ",".to_string()]),
                    retrigger_characters: None,
                    work_done_progress_options: WorkDoneProgressOptions::default(),
                }),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: SemanticTokensLegend {
                                token_types: vec![
                                    SemanticTokenType::KEYWORD,
                                    SemanticTokenType::TYPE,
                                    SemanticTokenType::FUNCTION,
                                    SemanticTokenType::VARIABLE,
                                    SemanticTokenType::PARAMETER,
                                    SemanticTokenType::STRING,
                                    SemanticTokenType::NUMBER,
                                    SemanticTokenType::COMMENT,
                                    SemanticTokenType::OPERATOR,
                                    SemanticTokenType::NAMESPACE,
                                    SemanticTokenType::CLASS,
                                    SemanticTokenType::ENUM,
                                    SemanticTokenType::ENUM_MEMBER,
                                    SemanticTokenType::METHOD,
                                ],
                                token_modifiers: vec![
                                    SemanticTokenModifier::DECLARATION,
                                    SemanticTokenModifier::DEFINITION,
                                    SemanticTokenModifier::READONLY,
                                    SemanticTokenModifier::STATIC,
                                ],
                            },
                            full: Some(SemanticTokensFullOptions::Bool(true)),
                            range: Some(false),
                            ..Default::default()
                        },
                    ),
                ),
                document_formatting_provider: Some(OneOf::Left(true)),
                document_range_formatting_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: "plat-lsp".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "Plat Language Server initialized")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        let content = params.text_document.text;
        let version = params.text_document.version;

        self.documents.insert(uri.clone(), content.clone(), version).await;
        // Update workspace cache with opened file
        self.update_workspace_cache(&uri, &content).await;
        self.publish_diagnostics(uri).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let version = params.text_document.version;

        if let Some(change) = params.content_changes.into_iter().next() {
            self.documents.update(&uri, change.text.clone(), version).await;
            // Update workspace cache with new content
            self.update_workspace_cache(&uri, &change.text).await;
            self.publish_diagnostics(uri).await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.documents.remove(&uri).await;
        // Remove from workspace cache
        let mut cache = self.workspace_cache.write().await;
        cache.remove(&uri.to_string());
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        // Update workspace cache on save
        if let Some(doc) = self.documents.get(&uri).await {
            self.update_workspace_cache(&uri, &doc.content).await;
        }
        // Republish diagnostics on save
        self.publish_diagnostics(uri).await;
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let uri = params.text_document.uri;
        Ok(self.build_semantic_tokens(&uri).await)
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let location = self.find_definition(uri, position).await;
        Ok(location.map(GotoDefinitionResponse::Scalar))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        Ok(self.get_hover(uri, position).await)
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;

        Ok(self.get_completions(uri, position).await)
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let uri = &params.text_document.uri;
        Ok(self.get_document_symbols(uri).await)
    }

    async fn signature_help(
        &self,
        params: SignatureHelpParams,
    ) -> Result<Option<SignatureHelp>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        Ok(self.get_signature_help(uri, position).await)
    }

    async fn formatting(
        &self,
        params: DocumentFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        let uri = &params.text_document.uri;

        // Get the document content
        let Some(doc) = self.documents.get(uri).await else {
            return Ok(None);
        };

        // Format the entire document
        match Formatter::format(&doc.content) {
            Ok(formatted) => {
                // Create a text edit that replaces the entire document
                let num_lines = doc.content.lines().count() as u32;
                let last_line = doc.content.lines().last().unwrap_or("");
                let last_char = last_line.chars().count() as u32;

                Ok(Some(vec![TextEdit {
                    range: Range {
                        start: Position {
                            line: 0,
                            character: 0,
                        },
                        end: Position {
                            line: num_lines.saturating_sub(1),
                            character: last_char,
                        },
                    },
                    new_text: formatted,
                }]))
            }
            Err(_) => {
                // If formatting fails (e.g., syntax errors), return None
                Ok(None)
            }
        }
    }

    async fn range_formatting(
        &self,
        params: DocumentRangeFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        // For range formatting, we format the entire document and return it
        // This is simpler than trying to format just a range
        // Most formatters do this anyway
        let formatting_params = DocumentFormattingParams {
            text_document: params.text_document,
            options: params.options,
            work_done_progress_params: params.work_done_progress_params,
        };

        self.formatting(formatting_params).await
    }

    async fn code_action(
        &self,
        params: CodeActionParams,
    ) -> Result<Option<CodeActionResponse>> {
        let uri = &params.text_document.uri;
        let range = params.range;

        let actions = self.get_code_actions(uri, range).await;
        Ok(actions.map(CodeActionResponse::from))
    }
}
