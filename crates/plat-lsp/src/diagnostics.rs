use crate::document::DocumentStore;
use plat_diags::DiagnosticError;
use plat_hir::TypeChecker;
use plat_parser::Parser;
use tower_lsp::lsp_types::*;

/// Convert a DiagnosticError to LSP Diagnostic
pub fn diagnostic_error_to_lsp(error: DiagnosticError, _filename: &str) -> Diagnostic {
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
pub async fn validate_document(
    documents: &DocumentStore,
    uri: &Url,
) -> Vec<Diagnostic> {
    let Some(doc) = documents.get(uri).await else {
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
                            vec![diagnostic_error_to_lsp(error, filename)]
                        }
                    }
                }
                Err(error) => {
                    // Parser error
                    vec![diagnostic_error_to_lsp(error, filename)]
                }
            }
        }
        Err(error) => {
            // Lexer or parser creation error
            vec![diagnostic_error_to_lsp(error, filename)]
        }
    }
}
