import * as vscode from 'vscode';
import { LanguageClient, LanguageClientOptions, ServerOptions } from 'vscode-languageclient/node';

let client: LanguageClient;

export function activate(context: vscode.ExtensionContext) {
    console.log('Plat language extension activated');

    // Configure the language server
    const serverOptions: ServerOptions = {
        command: 'plat',
        args: ['lsp'],
    };

    // Configure the client options
    const clientOptions: LanguageClientOptions = {
        documentSelector: [{ scheme: 'file', language: 'plat' }],
        synchronize: {
            // Notify the server about file changes to .plat files
            fileEvents: vscode.workspace.createFileSystemWatcher('**/*.plat')
        }
    };

    // Create and start the language client
    client = new LanguageClient(
        'plat-lsp',
        'Plat Language Server',
        serverOptions,
        clientOptions
    );

    client.start();
    console.log('Plat language server started');
}

export function deactivate(): Thenable<void> | undefined {
    if (!client) {
        return undefined;
    }
    console.log('Plat language extension deactivating');
    return client.stop();
}
