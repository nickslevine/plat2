mod backend;
mod code_actions;
mod completion;
mod diagnostics;
mod document;
mod document_symbols;
mod formatting;
mod hover;
mod navigation;
mod semantic_tokens;
mod signature_help;
mod utils;
mod workspace;

pub use backend::PlatLanguageServer;
pub use document::DocumentStore;
