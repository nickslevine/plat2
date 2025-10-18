import * as vscode from 'vscode';

export function activate(context: vscode.ExtensionContext) {
    console.log('Plat language extension activated');

    // Language client will be initialized here later when we add LSP support
}

export function deactivate() {
    console.log('Plat language extension deactivated');
}
