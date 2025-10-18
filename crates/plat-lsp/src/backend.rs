use crate::document::DocumentStore;
use plat_diags::DiagnosticError;
use plat_parser::Parser;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

#[derive(Debug)]
pub struct PlatLanguageServer {
    client: Client,
    documents: DocumentStore,
}

impl PlatLanguageServer {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: DocumentStore::new(),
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
                    Ok(_ast) => {
                        // Successfully parsed - no errors
                        // In the future, we can add semantic analysis here
                        vec![]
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
}

#[tower_lsp::async_trait]
impl LanguageServer for PlatLanguageServer {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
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

        self.documents.insert(uri.clone(), content, version).await;
        self.publish_diagnostics(uri).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let version = params.text_document.version;

        if let Some(change) = params.content_changes.into_iter().next() {
            self.documents.update(&uri, change.text, version).await;
            self.publish_diagnostics(uri).await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.documents.remove(&uri).await;
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        // Republish diagnostics on save
        self.publish_diagnostics(params.text_document.uri).await;
    }
}
