# Plat Language Support for VS Code

This extension provides language support for the [Plat programming language](https://github.com/plat-lang/plat).

## Features

### Syntax Highlighting
- Keywords: `fn`, `class`, `init`, `virtual`, `override`, `let`, `var`, `if`, `else`, `for`, `match`, `return`, `use`, `mod`, `pub`, `test`, `bench`, `concurrent`, `spawn`, etc.
- Built-in types: `Int32`, `Int64`, `Float32`, `Float64`, `Bool`, `String`, `Option`, `Result`, `List`, `Dict`, `Set`, etc.
- String interpolation: `${expression}` syntax
- Numeric literals with type suffixes: `42i32`, `3.14f64`
- Comments: line (`//`) and block (`/* */`)
- Enum variants: `Option::Some`, `Result::Ok`, etc.

### Editor Features
- Auto-closing brackets, quotes, and tags
- Bracket matching
- Comment toggling
- Code folding
- Smart indentation

### Language Server Protocol (LSP) Support ✅
The extension includes LSP support for advanced features:
- **Real-time diagnostics** - See syntax and parser errors as you type
- Go-to-definition (planned)
- Hover information (planned)
- Autocomplete (planned)
- Document symbols (planned)
- Semantic syntax highlighting (planned)

## Requirements

- Visual Studio Code 1.75.0 or higher
- Plat compiler installed and available in PATH
- For LSP features: `plat-lsp` server must be built (`cargo build -p plat-lsp`)

## Installation

### From VSIX (Local)
1. Download the `.vsix` file
2. Open VS Code
3. Go to Extensions view (Ctrl+Shift+X)
4. Click the `...` menu → Install from VSIX
5. Select the downloaded file

### From Source
```bash
cd editors/vscode-plat
npm install
npm run compile
# Press F5 in VS Code to launch Extension Development Host
```

## Usage

1. Open any `.plat` file
2. Syntax highlighting will be applied automatically
3. The LSP server will start automatically and provide real-time diagnostics
4. Check the Problems panel (Ctrl+Shift+M) to see syntax errors
5. Use standard VS Code editing features (auto-closing, bracket matching, etc.)

## Extension Settings

This extension contributes the following settings:

* `plat.lsp.enable`: Enable/disable the Language Server (default: `true`)
* `plat.lsp.path`: Path to the Plat LSP server binary (default: auto-detected)

## Known Issues

- Advanced LSP features (go-to-definition, hover, autocomplete) are planned but not yet implemented
- Diagnostics currently show line-level errors (column information coming soon)

## Release Notes

### 0.2.0 (Current)
- **LSP Integration**: Real-time syntax error checking
- Language server connects via `plat lsp` command
- Diagnostics appear in Problems panel as you type
- File system watcher for .plat file changes

### 0.1.0
- Initial release
- Comprehensive syntax highlighting for Plat language
- Language configuration (brackets, comments, auto-closing)
- Basic editor support

## Contributing

Contributions are welcome! Please see the [main repository](https://github.com/plat-lang/plat) for contribution guidelines.

## License

MIT License - see LICENSE file for details
