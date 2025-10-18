use plat_lsp::PlatLanguageServer;
use tower_lsp::{LspService, Server};

#[tokio::main]
async fn main() {
    // Set up logging to stderr (LSP uses stdout for protocol messages)
    env_logger::Builder::from_default_env()
        .target(env_logger::Target::Stderr)
        .init();

    eprintln!("Starting Plat Language Server...");

    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, socket) = LspService::new(|client| PlatLanguageServer::new(client));

    Server::new(stdin, stdout, socket).serve(service).await;

    eprintln!("Plat Language Server stopped.");
}
