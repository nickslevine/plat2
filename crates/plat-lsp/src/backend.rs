use crate::completion::{
    get_imported_symbol_completions, get_keyword_completions, get_method_completions,
    get_namespace_completions, get_symbol_completions, CompletionContext,
};
use crate::diagnostics::validate_document;
use crate::document::DocumentStore;
use crate::document_symbols::DocumentSymbolBuilder;
use crate::formatting::format_document;
use crate::hover::HoverInfoBuilder;
use crate::navigation::{
    IdentifierFinder, LocalSymbolFinder, SymbolTable,
};
use crate::semantic_tokens::SemanticTokenBuilder;
use crate::signature_help::{find_call_context, SignatureHelpBuilder};
use crate::utils::{format_type_simple, offset_to_position, position_to_offset, span_to_range};
use crate::workspace::{CachedDocument, WorkspaceCache};
use crate::code_actions::*;

use plat_ast::*;
use plat_lexer::{IntType, Lexer, Span, Token};
use plat_parser::Parser;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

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

    /// Publish diagnostics for a document
    async fn publish_diagnostics(&self, uri: Url) {
        let diagnostics = validate_document(&self.documents, &uri).await;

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
        let workspace_root = cache.workspace_root()?;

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
        let workspace_root = cache.workspace_root()?;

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


    /// Find signature help from imported modules
    async fn find_signature_in_imports(
        &self,
        function_name: &str,
        use_decls: &[UseDecl],
        current_file_path: &Path,
    ) -> Option<SignatureInformation> {
        let cache = self.workspace_cache.read().await;

        // Get workspace root
        let workspace_root = cache.workspace_root()?;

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
                items.extend(get_method_completions());
            }
            CompletionContext::AfterDoubleColon => {
                // Namespace completions - provide enum variants and static methods
                if let Some(ast) = &ast {
                    items.extend(get_namespace_completions(ast));
                }
            }
            CompletionContext::Normal => {
                // General completions: keywords + symbols
                items.extend(get_keyword_completions());

                if let Some(ast) = &ast {
                    // Add symbols from current file
                    items.extend(get_symbol_completions(ast));

                    // Add symbols from imported modules
                    let file_path = PathBuf::from(filename);
                    items.extend(get_imported_symbol_completions(&self.workspace_cache, &ast.use_decls, &file_path).await);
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
        let call_context = find_call_context(&doc.content, offset)?;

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
        Ok(format_document(&doc.content))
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
