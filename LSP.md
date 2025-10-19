# Plat Language Server Protocol (LSP) Implementation

This document tracks the progress and future plans for editor support in the Plat programming language.

## Overview

Plat provides editor support through two complementary technologies:

1. **TextMate Grammar** - Fast, regex-based syntax highlighting for immediate visual feedback
2. **Language Server Protocol (LSP)** - Semantic analysis for intelligent IDE features

This dual approach ensures both performance (TextMate) and accuracy (LSP).

---

## Architecture

```
┌─────────────────────────────────────────────────────────────┐
│ Editor Layer (VS Code, Vim, Emacs, etc.)                    │
└─────────────────────────────────────────────────────────────┘
                              │
        ┌─────────────────────┴─────────────────────┐
        │                                           │
        ▼                                           ▼
┌──────────────────┐                    ┌──────────────────────┐
│ TextMate Grammar │                    │   LSP Client         │
│ (Basic Syntax)   │                    │   (vscode-langclient)│
└──────────────────┘                    └──────────────────────┘
                                                   │
                                                   │ JSON-RPC
                                                   │
                                        ┌──────────▼──────────┐
                                        │   plat-lsp Server   │
                                        │   (tower-lsp)       │
                                        └──────────┬──────────┘
                                                   │
                        ┌──────────────────────────┼──────────────────────────┐
                        │                          │                          │
                        ▼                          ▼                          ▼
                ┌──────────────┐          ┌──────────────┐          ┌──────────────┐
                │ plat-lexer   │          │ plat-parser  │          │  plat-hir    │
                │ (Tokenize)   │          │ (Parse AST)  │          │ (Type Check) │
                └──────────────┘          └──────────────┘          └──────────────┘
```

---

## Current Status

### 🎉 Recent Updates: Multi-File Support Enabled!

All major LSP features now support **cross-module navigation and completion**:

- **✅ Go-to-Definition (Phase 6)**: Jump to definitions in imported modules (F12 across files!)
- **✅ Autocomplete (Phase 8)**: Symbol completions include imported modules
- **✅ Signature Help (Phase 10)**: Function signatures work for imported functions
- **✅ Hover (Phase 7)**: Already had cross-module support

**How it works**: The LSP maintains a workspace cache of all `.plat` files, indexing them on startup and keeping them updated as you edit. When you import a module with `use`, these features automatically search the imported module for symbols.

---

### ✅ Phase 1: Basic Syntax Highlighting (COMPLETED)

**Location**: `editors/vscode-plat/`

#### TextMate Grammar (`syntaxes/plat.tmLanguage.json`)
- [x] Keywords: `fn`, `class`, `init`, `virtual`, `override`, `let`, `var`, `if`, `else`, `for`, `match`, `return`, `use`, `mod`, `pub`, `test`, `bench`, `concurrent`, `spawn`, etc.
- [x] Types: Primitives (`Int32`, `Bool`, `String`), Collections (`List`, `Dict`, `Set`), Generics (`Option<T>`, `Result<T, E>`)
- [x] String interpolation: `${expression}` syntax
- [x] Numeric literals: Type suffixes (`42i32`, `3.14f64`), underscores (`1_000_000`)
- [x] Enum variants: `Option::Some`, `Result::Ok`, etc.
- [x] Comments: Line (`//`) and block (`/* */`)
- [x] Operators, function calls, method calls, namespaces

#### Language Configuration (`language-configuration.json`)
- [x] Auto-closing brackets, quotes, tags
- [x] Bracket matching and navigation
- [x] Comment toggling (Ctrl+/)
- [x] Code folding
- [x] Smart indentation

#### Extension Metadata (`package.json`)
- [x] VS Code extension configuration
- [x] File association (`.plat` files)
- [x] TypeScript compilation setup
- [x] LSP client dependency (`vscode-languageclient`)

---

### ✅ Phase 2: LSP Server Foundation (COMPLETED)

**Location**: `crates/plat-lsp/`

#### Core Infrastructure
- [x] **plat-lsp crate** - Language server implementation using `tower-lsp`
- [x] **Document Management** - Thread-safe document store with RwLock
- [x] **Parser Integration** - Reuses existing `plat-lexer` and `plat-parser`
- [x] **Error Conversion** - Maps `DiagnosticError` to LSP `Diagnostic` format

#### LSP Features Implemented
- [x] **Server Lifecycle**
  - `initialize` - Advertise server capabilities
  - `initialized` - Server ready notification
  - `shutdown` - Clean shutdown
- [x] **Text Synchronization**
  - `textDocument/didOpen` - Track new documents
  - `textDocument/didChange` - Handle edits (full sync mode)
  - `textDocument/didClose` - Remove documents
  - `textDocument/didSave` - Revalidate on save
- [x] **Diagnostics (Real-time Error Checking)**
  - Lexer errors (invalid tokens, syntax errors)
  - Parser errors (malformed code, unexpected tokens)
  - Publishes errors to editor as you type

#### Server Capabilities Declared
- [x] Text document sync (full mode)
- [x] Completion provider (declared, not yet implemented)
- [x] Hover provider (declared, not yet implemented)
- [x] Definition provider (declared, not yet implemented)
- [x] Document symbols (declared, not yet implemented)
- [x] Semantic tokens (declared, not yet implemented)

---

### ✅ Phase 3: CLI Integration (COMPLETED)

**Location**: `crates/plat-cli/src/main.rs`

- [x] **`plat lsp` command** - Launches the language server
- [x] Binary location detection - Finds `plat-lsp` in same directory as `plat`
- [x] Error handling - Clear messages if LSP server not built

**Usage**:
```bash
# Build the LSP server
cargo build -p plat-lsp

# Start the language server (used by editor clients)
plat lsp
```

---

## Future Work

### ✅ Phase 4: VS Code Client Integration (COMPLETED)

**Location**: `editors/vscode-plat/src/extension.ts`

#### Implementation
- [x] **LanguageClient Integration**
  - Import `LanguageClient`, `LanguageClientOptions`, `ServerOptions` from `vscode-languageclient/node`
  - Global client instance for lifecycle management
  - Proper TypeScript typing with `Thenable<void>` for deactivation

- [x] **Server Configuration**
  - Server command: `plat lsp` (uses PATH resolution)
  - Server arguments: `['lsp']` to invoke LSP mode
  - Communication: stdio (default LSP transport)

- [x] **Client Configuration**
  - Document selector: `[{ scheme: 'file', language: 'plat' }]`
  - File system watcher: `**/*.plat` for change notifications
  - Synchronizes file events to server

- [x] **Lifecycle Management**
  - `activate()`: Creates and starts language client
  - `deactivate()`: Gracefully stops client with proper cleanup
  - Console logging for debugging

#### Testing
To test the LSP integration:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Install extension dependencies**:
   ```bash
   cd editors/vscode-plat
   npm install
   npm run compile
   ```

3. **Launch Extension Development Host**:
   - Open `editors/vscode-plat` in VS Code
   - Press F5 (or Run → Start Debugging)
   - A new VS Code window will open with the extension loaded

4. **Test diagnostics**:
   - Open a `.plat` file (try `test_lsp.plat` in the project root)
   - Introduce syntax errors (missing semicolons, brackets, etc.)
   - Verify errors appear in Problems panel (Ctrl+Shift+M)
   - Fix errors and verify they disappear in real-time

#### What Works
- Real-time syntax error checking
- Lexer and parser error diagnostics
- Error messages update as you type
- Diagnostics clear when errors are fixed
- Multi-file support

#### Implemented `extension.ts`
```typescript
import * as vscode from 'vscode';
import { LanguageClient, LanguageClientOptions, ServerOptions } from 'vscode-languageclient/node';

let client: LanguageClient;

export function activate(context: vscode.ExtensionContext) {
    console.log('Plat language extension activated');

    const serverOptions: ServerOptions = {
        command: 'plat',
        args: ['lsp'],
    };

    const clientOptions: LanguageClientOptions = {
        documentSelector: [{ scheme: 'file', language: 'plat' }],
        synchronize: {
            fileEvents: vscode.workspace.createFileSystemWatcher('**/*.plat')
        }
    };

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
```

---

### ✅ Phase 5: Semantic Tokens (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Accurate, AST-based syntax highlighting

**Why?** TextMate grammar uses regex (fast but limited). Semantic tokens use the actual AST (slower but 100% accurate).

**Benefits**:
- Distinguish between variables, parameters, and fields
- Highlight generic type parameters correctly
- Color method calls differently from function calls
- Mark readonly vs mutable variables

#### Implementation

**Handler**: `semantic_tokens_full()`
- Parses document to AST
- Uses `SemanticTokenBuilder` to walk AST
- Returns semantic tokens in LSP format

**SemanticTokenBuilder**:
- Visits all AST nodes (functions, classes, enums, statements, expressions)
- Emits tokens with precise byte-offset-to-line/column conversion
- Applies token types and modifiers based on AST context

**Token Types Implemented**:
- `KEYWORD` - Bool literals (true, false)
- `FUNCTION` - Function declarations
- `METHOD` - Method declarations
- `CLASS` - Class declarations
- `ENUM` - Enum declarations
- `ENUM_MEMBER` - Enum variant declarations
- `VARIABLE` - Field declarations
- `STRING` - String literals
- `NUMBER` - Integer and float literals

**Token Modifiers Implemented**:
- `DECLARATION` - Applied to all definition sites
- `READONLY` - Applied to immutable fields (let vs var)

**Token Types Available (Not Yet Used)**:
- `TYPE` - Will be used when type spans are added to AST
- `PARAMETER` - Will be used for parameter highlighting
- `COMMENT` - Will be used when comments are exposed in AST
- `OPERATOR` - Will be used for operator highlighting
- `NAMESPACE` - Will be used for module path highlighting

#### What Works
- Real-time semantic highlighting as you type
- Functions, methods, and classes get distinct colors
- Enums and enum variants are highlighted
- String and number literals are highlighted
- Readonly vs mutable fields are distinguished
- Complements TextMate grammar for enhanced accuracy

#### Improvements (Latest - Enhanced Semantic Tokens)
- ✅ **Parameter highlighting**: Function parameters are now highlighted separately with the PARAMETER token type, making them visually distinct from variables
- ✅ **Type highlighting**: All type annotations are now highlighted with precise spans
  - Primitive types (Int32, String, Bool, etc.)
  - Collection types (List, Dict, Set) with recursive highlighting of element types
  - Generic types (Option<T>, Result<T, E>) with type parameter highlighting
  - Custom types and named types with module qualification
- ✅ **Operator highlighting**: All operators have dedicated highlighting
  - Arithmetic operators: +, -, *, /, %
  - Comparison operators: ==, !=, <, <=, >, >=
  - Logical operators: and, or, not (unary)
  - Assignment operator: =
- ✅ **Comment highlighting**: Both line and block comments are highlighted
  - Line comments: // comment text
  - Block comments: /* comment text */ (with support for nesting)

#### Implementation Details
- **Type spans**: Added Span field to all Type enum variants (Bool, Int32, List, Dict, Set, Named, etc.)
- **Operator spans**: Added op_span field to Binary and Unary expressions to capture exact operator token location
- **Comment tokens**: Lexer now emits LineComment and BlockComment tokens (filtered out during parsing)
- **Recursive visiting**: Type highlighting recursively visits nested types in collections and generics

#### What Works
- Real-time semantic highlighting as you type
- Types in function signatures, return types, variables, parameters
- Operators in all binary and unary expressions
- Comments anywhere in the code (line and block)
- Complements TextMate grammar for maximum accuracy

---

### ✅ Phase 6: Go-to-Definition (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Jump to symbol definitions with F12 or Ctrl+Click

#### Implementation

**Handler**: `goto_definition()`
- Receives cursor position in document
- Converts LSP position to byte offset
- Finds identifier at cursor position
- Looks up symbol in symbol table
- Returns location of definition

**SymbolTable**:
- Maps symbol names to their definition locations
- Tracks functions, classes, enums, methods, variants
- Built from AST on each request
- Supports fully-qualified names (e.g., `ClassName::method_name`)

**IdentifierFinder**:
- Walks AST to find identifier at specific byte offset
- Checks all expressions (identifiers, calls, method calls, etc.)
- Returns the symbol name at cursor position

**Helper Functions**:
- `position_to_offset()` - Converts LSP (line, col) to byte offset
- `offset_to_position()` - Converts byte offset to LSP position
- `span_to_range()` - Converts Span to LSP Range

#### What Works
- Jump to function definitions (F12 or Ctrl+Click)
- Jump to class definitions
- Jump to enum definitions
- Jump to method definitions
- Jump to enum variant definitions
- Works with identifiers in function calls
- Works with identifiers in constructor calls
- Works with enum constructor calls
- ✨ **NEW**: Cross-module navigation via imported modules

#### Known Limitations
- No local variable tracking (only top-level symbols)
- No parameter tracking
- Method calls don't resolve to class methods yet
- Requires manual tracking of context (e.g., which class a method belongs to)

#### Future Enhancements
- Local variable and parameter tracking
- Type-aware method resolution
- Workspace-wide symbol search (without requiring imports)

---

### ✅ Phase 7: Hover Information (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Show type info and documentation on hover

#### Implementation

**Handler**: `hover()`
- Receives cursor position in document
- Converts LSP position to byte offset
- Finds identifier at cursor position
- Looks up symbol information in AST
- Returns formatted hover content as markdown

**HoverInfoBuilder**:
- Searches AST for symbol by name
- Formats symbol information with proper signatures
- Supports functions, classes, methods, enums, variants, test/bench functions
- Returns markdown with syntax highlighting

**Formatting Functions**:
- `format_function()` - Shows function signature with visibility and parameters
- `format_class()` - Shows class declaration with parent class, field/method counts
- `format_method()` - Shows method signature with modifiers (virtual/override)
- `format_enum()` - Shows enum declaration with all variants
- `format_variant()` - Shows enum variant with field types
- `format_type()` - Formats type annotations (primitives, generics, collections)

#### What Works
- Hover over function names → See full signature with parameters and return type
- Hover over class names → See class declaration, parent class, field/method counts
- Hover over method names → See method signature with modifiers
- Hover over enum names → See all variants with their fields
- Hover over enum variants → See variant signature
- Hover over symbols in expressions → See their definitions
- Markdown formatting with syntax highlighting
- Proper visibility modifiers (pub, virtual, override)

#### Hover Information Format

**Functions**:
```markdown
```plat
pub fn calculate_sum(a: Int32, b: Int32) -> Int32
```

**Function**: `calculate_sum`
```

**Classes**:
```markdown
```plat
pub class Animal extends BaseClass
```

**Class**: `Animal`

- 2 field(s)
- 3 method(s)
```

**Methods**:
```markdown
```plat
pub virtual fn make_sound(self) -> String
```

**Method**: `Animal::make_sound`
```

**Enums**:
```markdown
```plat
pub enum Result
```

**Enum**: `Result`

**Variants** (2):
- `Ok(T)`
- `Err(E)`
```

#### What Works (Enhanced - Latest Update)
- ✅ **Local variable hover**: Hover over `let` or `var` variables to see their types
  - Shows immutable vs mutable status
  - Works on variable declarations and usages
  - Full type information with generic support
- ✅ **Parameter hover**: Hover over function/method parameters to see their types
  - Works on parameter declarations and usages within function bodies
  - Displays parameter name and type
- Hover over function names → See full signature with parameters and return type
- Hover over class names → See class declaration, parent class, field/method counts
- Hover over method names → See method signature with modifiers
- Hover over enum names → See all variants with their fields
- Hover over enum variants → See variant signature
- Hover over symbols in expressions → See their definitions
- Markdown formatting with syntax highlighting
- Proper visibility modifiers (pub, virtual, override)

#### Implementation Details
The hover system now uses a three-phase approach:
1. **Phase 1 - Local symbols**: `LocalSymbolFinder` searches for local variables and parameters within the current function scope
2. **Phase 2 - Current file symbols**: Searches for functions, classes, enums, and other top-level declarations in the current file
3. **Phase 3 - Imported module symbols**: ✨ **NEW** ✨ Searches for symbols in imported modules via `use` statements

**LocalSymbolFinder**:
- Tracks cursor position and finds the enclosing function
- Collects all parameters (excluding `self`)
- Collects all local variable declarations (`let` and `var` statements)
- Checks if the cursor is on a variable/parameter declaration or usage
- Returns symbol information including type and mutability

**Cross-Module Resolution**:
- Workspace is indexed on initialization, parsing all `.plat` files
- When a symbol is not found locally, searches imported modules via `use` declarations
- Resolves module paths to file paths (supports both user modules and `std::*` stdlib modules)
- Returns hover information from the cached AST of the imported module
- Updates workspace cache automatically when files change

#### Known Limitations
- ✅ ~~No local variable type inference~~ → **FIXED** in latest update
- ✅ ~~No parameter type information on hover~~ → **FIXED** in latest update
- ✅ ~~Single-file only (no cross-module hover)~~ → **FIXED** in latest update
- No documentation comments yet (language feature needed)

#### Testing
To test hover functionality:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Open test files**:
   - Open `test_hover.plat` in the extension host window for top-level symbols
   - Open `test_hover_locals.plat` for local variable and parameter hover testing
   - ✨ **NEW**: Open `test_cross_module_hover.plat` for cross-module hover testing
   - Hover over function names (e.g., `calculate_sum`)
   - Hover over class names (e.g., `Animal`, `Dog`)
   - Hover over method names (e.g., `make_sound`)
   - Hover over enum names and variants (e.g., `Result::Ok`)
   - Hover over local variables (e.g., `local_var`, `counter`)
   - Hover over parameters (e.g., `x`, `name`, `param`)
   - ✨ **NEW**: Hover over imported symbols (e.g., `test_hover_module::calculate_sum`)

4. **Expected behavior**:
   - Hover popup appears with formatted signature
   - Syntax highlighting in code blocks
   - Clear type information
   - Visibility modifiers displayed
   - Local variables show `let` or `var` with type
   - Parameters show name and type
   - ✨ **NEW**: Imported symbols show their definition from the imported module

---

### ✅ Phase 8: Autocomplete (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Intelligent code completion

#### Implementation

**Handler**: `completion()`
- Receives cursor position in document
- Determines completion context from text before cursor
- Returns appropriate completion items based on context

**CompletionContext**:
- `Normal` - Default context: keywords + symbols
- `AfterDot` - After `.`: method completions
- `AfterDoubleColon` - After `::`: enum variants and namespace members

**Completion Types Implemented**:

1. **Keyword Completion** (`get_keyword_completions`)
   - Language keywords: `fn`, `class`, `enum`, `let`, `var`
   - Control flow: `if`, `else`, `for`, `while`, `match`, `return`
   - Visibility: `pub`, `use`, `mod`
   - Test/bench: `test`, `bench`
   - Concurrency: `virtual`, `override`, `concurrent`, `spawn`
   - Literals: `true`, `false`

2. **Method Completion** (`get_method_completions`)
   - List methods: `push`, `pop`, `get`, `length`, `is_empty`, `chunk`
   - Dict methods: `insert`, `remove`, `contains_key`
   - Set methods: `add`, `contains`
   - String methods: `split`, `trim`, `to_uppercase`, `to_lowercase`

3. **Namespace Completion** (`get_namespace_completions`)
   - Enum variants from AST
   - Shows variant name with or without fields
   - Example: `Result::Ok`, `Result::Err`

4. **Symbol Completion** (`get_symbol_completions`)
   - Functions with parameter and return type info
   - Classes with basic class info
   - Enums with enum declaration

**Completion Items Include**:
- Label (what appears in completion list)
- Kind (function, method, variable, keyword, class, enum, etc.)
- Detail (type signature or description)
- Insert text (what gets inserted when selected)

#### What Works
- Autocomplete triggered automatically while typing
- Trigger characters `.` and `:` for context-specific completions
- Keyword suggestions for language constructs
- Function/class/enum symbols from current file
- Method completions after `.` operator
- Enum variant completions after `::` operator
- Proper completion item kinds (icons in VS Code)
- Detail text showing signatures and descriptions
- ✨ **NEW**: Cross-module symbol completions from imported modules

#### Example Behavior
```plat
// Type 'f' → Shows: fn, for, false
// Type 'let list: List<Int32> = [1, 2, 3]; list.' → Shows: push, pop, get, length, is_empty, chunk
// Type 'Result::' → Shows: Ok, Err (enum variants)
// Type 'cal' → Shows: calculate_sum (function from current file AND imported modules)
```

#### Testing
To test autocomplete functionality:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Open test file**:
   - Open `test_completion.plat` in the extension host window
   - Start typing keywords: `f`, `c`, `l`
   - Type variable names followed by `.` to see method completions
   - Type enum names followed by `::` to see variants
   - Use Ctrl+Space to manually trigger completions
   - ✨ **NEW**: Type partial names of imported symbols to see completions from imported modules

4. **Expected behavior**:
   - Completion popup appears automatically
   - Appropriate suggestions based on context
   - Icons indicating item kind (function, class, keyword, etc.)
   - Detail text showing signatures
   - ✨ **NEW**: Symbols from imported modules appear in completion list

#### Known Limitations
- No local variable completions (only top-level symbols)
- No type-aware method completions (shows all methods, not filtered by type)
- No snippet expansions (e.g., `fn` → full function template)
- No documentation strings (language doesn't have doc comments yet)

#### Future Enhancements
- Local variable and parameter tracking
- Type-aware method filtering
- Snippet templates for common patterns
- Documentation from doc comments
- Import statement completions

---

### ✅ Phase 9: Document Symbols (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Provide outline view for navigation

#### Implementation

**Handler**: `document_symbol()`
- Parses document to AST
- Uses `DocumentSymbolBuilder` to walk AST and build hierarchical symbol tree
- Returns nested symbols in LSP format

**DocumentSymbolBuilder**:
- Visits all top-level declarations (functions, classes, enums, test/bench blocks)
- Builds hierarchical symbols with children (class fields/methods, enum variants/methods)
- Emits symbols with proper ranges for navigation
- Supports symbol kinds: Function, Class, Field, Method, Enum, EnumMember, Module

**Symbol Hierarchy**:
- **Functions**: Top-level functions with parameters and return type
- **Classes**: Container with fields and methods as children
  - Fields: Show type and mutability (let/var)
  - Methods: Show modifiers (virtual/override) and signature
- **Enums**: Container with variants and methods as children
  - Variants: Show field types if present
- **Test Blocks**: Module container with test functions as children
- **Benchmark Blocks**: Module container with benchmark functions as children

#### What Works
- Hierarchical outline view in VS Code (Ctrl+Shift+O or breadcrumb)
- Navigate to any symbol definition by clicking
- See all symbols at a glance with their signatures
- Proper icons for different symbol kinds
- Class members (fields and methods) shown as children
- Enum variants and methods shown as children
- Test and benchmark blocks grouped together

#### Testing
To test document symbols:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Open test file**:
   - Open `test_symbols.plat` in the extension host window
   - Press Ctrl+Shift+O (or Cmd+Shift+O on Mac) to open symbol search
   - Click on breadcrumb at top of editor to see outline
   - Observe hierarchical structure of symbols

4. **Expected behavior**:
   - All functions, classes, enums visible in outline
   - Class fields and methods shown as children
   - Enum variants shown as children
   - Test and benchmark blocks grouped
   - Clicking a symbol navigates to its definition
   - Icons indicate symbol type (function, class, field, etc.)

#### Symbol Information Displayed

**Functions**:
```
calculate_sum (a: Int32, b: Int32) -> Int32
```

**Classes**:
```
Animal extends BaseClass
  ├─ name: let String
  ├─ age: var Int32
  ├─ make_sound virtual () -> String
  └─ get_name () -> String
```

**Enums**:
```
Result (2 variant(s))
  ├─ Ok (Int32)
  └─ Err (String)
```

**Test/Bench Blocks**:
```
test (2 test(s))
  ├─ test_calculate_sum test
  └─ test_helper_function test

bench (1 benchmark(s))
  └─ bench_calculate_sum benchmark
```

#### Known Limitations
- Single-file only (no workspace-wide symbols yet)
- No local variable symbols (only top-level declarations)
- No import/use statement symbols

#### Future Enhancements
- Workspace symbols (search across all files)
- Local variable tracking in function bodies
- Import/use statement symbols
- Symbol hierarchy with nested functions/closures

---

### ✅ Phase 10: Signature Help (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Show parameter hints while typing function arguments

#### Implementation

**Handler**: `signature_help()`
- Receives cursor position in document
- Finds function call context (function name and active parameter)
- Looks up function signature in AST
- Returns signature information with parameter details

**CallContext**:
- Parses text before cursor to find function call
- Walks backwards to find opening `(`
- Counts commas to determine active parameter index
- Extracts function name before `(`

**SignatureHelpBuilder**:
- Searches AST for function signature by name
- Supports functions, class methods, enum methods, test/bench functions
- Builds `SignatureInformation` with parameter labels and types
- Uses label offsets to highlight individual parameters

**Trigger Characters**:
- `(` - Opens signature help when starting function call
- `,` - Updates signature help when moving to next parameter

#### What Works
- Signature help appears when typing `(` after function name
- Parameter information updates when typing `,`
- Current parameter is highlighted in signature
- Shows parameter names and types
- Shows return type in signature
- Works with functions, methods, and constructors
- Handles nested function calls
- Real-time updates as you type
- ✨ **NEW**: Cross-module function signature lookup from imported modules

#### Testing
To test signature help functionality:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Open test file**:
   - Open `test_signature_help.plat` in the extension host window
   - Type a function call: `calculate_sum(`
   - Verify signature popup appears with parameter information
   - Type arguments and commas to see parameter highlighting update
   - Test with different functions and methods
   - ✨ **NEW**: Call functions from imported modules to see their signatures

4. **Expected behavior**:
   - Signature popup appears when typing `(`
   - Current parameter is highlighted
   - Signature updates when typing `,`
   - Parameter types and return type are shown
   - Works with methods and nested calls
   - ✨ **NEW**: Works with imported functions from other modules

#### Example Signatures

**Simple Function**:
```
calculate_sum(a: Int32, b: Int32, c: Int32) -> Int32
```

**Method**:
```
add(x: Int32, y: Int32) -> Int32
```

**Mixed Parameters**:
```
format_message(name: String, age: Int32, active: Bool) -> String
```

**Collections**:
```
process_list(items: List<Int32>, multiplier: Int32) -> List<Int32>
```

#### Known Limitations
- Simple parameter extraction (doesn't handle all edge cases)
- No documentation strings (language doesn't support doc comments yet)
- No overload support (Plat doesn't have function overloading)

#### Future Enhancements
- Documentation from doc comments
- Better handling of complex nested calls
- Method call signature help with type-aware resolution

---

### ✅ Phase 11: Document Formatting (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Integrate `plat fmt` for code formatting in editors

#### Implementation

**Handler**: `formatting()`
- Receives document formatting request
- Gets current document content
- Calls `Formatter::format()` from `plat-fmt` crate
- Returns text edit replacing entire document with formatted code

**Handler**: `range_formatting()`
- Similar to `formatting()` but for selected range
- Currently formats entire document (common practice)
- Most formatters work this way to maintain consistency

**Formatter Integration**:
- Uses existing `plat-fmt` crate (already tested and working)
- Formats entire Plat program: functions, classes, enums, test/bench blocks
- Maintains consistent indentation (2 spaces)
- Preserves semantics while improving readability

#### What Works
- Format entire document (Shift+Alt+F or Format Document command)
- Format selection (also formats entire document for consistency)
- Automatic formatting on save (if configured in VS Code)
- Formats all Plat constructs:
  - Functions with parameters and return types
  - Classes with fields and methods
  - Enums with variants and methods
  - Test and benchmark blocks
  - All expressions and statements
- Proper indentation and spacing
- Error handling: Returns None if document has syntax errors

#### Testing
To test formatting functionality:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Test formatting**:
   - Open a `.plat` file with messy formatting
   - Press Shift+Alt+F (or right-click → Format Document)
   - Verify code is properly formatted
   - Test with selection formatting
   - Save file and verify formatting persists

4. **Expected behavior**:
   - Code is reformatted with consistent indentation
   - Functions, classes, enums are properly spaced
   - Expressions and statements are aligned
   - Syntax errors don't crash the formatter

#### Example Formatting

**Before**:
```plat
fn calculate_sum(a:Int32,b:Int32,c:Int32)->Int32{let result:Int32=a+b+c;return result;}

class   Animal {
let name:String;
var  age : Int32  ;
fn   make_sound (  self  )  ->  String  {  return  "sound"  ;  }
}
```

**After**:
```plat
fn calculate_sum(a: Int32, b: Int32, c: Int32) -> Int32 {
  let result: Int32 = a + b + c;
  return result;
}

class Animal {
  let name: String;
  var age: Int32;

  fn make_sound(self) -> String {
    return "sound";
  }
}
```

#### Configuration
To enable format-on-save in VS Code, add to `settings.json`:
```json
{
  "[plat]": {
    "editor.formatOnSave": true
  }
}
```

#### Known Limitations
- Formats entire document even for range formatting
- No configuration options for indentation size or style
- Returns None if document has syntax errors (no partial formatting)

#### Future Enhancements
- True range formatting (format only selected lines)
- Configurable indentation (tabs vs spaces, size)
- Format-on-type for specific triggers (e.g., closing brace)
- Partial formatting even with syntax errors

---

### ✅ Phase 12: Code Actions (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Quick fixes and refactorings

#### Implementation

**Handler**: `code_action()`
- Receives cursor range in document
- Parses document to AST
- Finds let/var statements in the range
- Returns code actions for refactoring

**LetVarFinder**:
- Walks AST to find let and var statements
- Checks if statements overlap with the requested range
- Collects variable names, spans, and types

**Code Actions Implemented**:
1. **Convert `let` to `var`** - Make variable mutable
2. **Convert `var` to `let`** - Make variable immutable
3. **Convert string concatenation to interpolation** - Convert `"Hello " + name` to `"Hello ${name}"`
4. **Add `pub` keyword** - Make private functions, classes, or enums public

#### What Works
- Right-click on `let` or `var` keyword → See "Refactor" options
- Quick fixes appear in lightbulb menu
- Actions convert between let/var automatically
- Works in functions, methods, classes, test blocks
- Preserves variable name and type annotations
- Single-click application of refactorings
- String concatenation refactoring:
  - Detects binary + operations with string operands
  - Converts chained concatenations to single interpolated string
  - Handles identifiers and string literals
  - Simplifies `to_string()` function calls in interpolations
  - Marked as preferred since string interpolation is idiomatic Plat
- Add pub keyword refactoring:
  - Click on any private function, class, or enum
  - Offers to add `pub` keyword to make it public
  - Inserts `pub ` at the beginning of the declaration
  - Works for top-level functions, classes, and enums
- Add missing field initialization refactoring:
  - Detects classes with init() methods that don't initialize all fields
  - Offers to add initialization for missing fields with default values
  - Generates appropriate default values based on type (0, "", false, [], etc.)
  - Inserts initialization at the end of init() body

#### Testing
To test code actions:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Test code actions**:
   - Open `test_code_actions.plat` in the extension host window
   - Click on any `let` or `var` keyword
   - Right-click → "Refactor..." (or press Ctrl+Shift+R / Cmd+Shift+R)
   - Or click the lightbulb icon that appears
   - Select "Convert to mutable (var)" or "Convert to immutable (let)"
   - Verify the change is applied correctly
   - Open `test_add_pub.plat` to test the add pub action
   - Click on any private function, class, or enum declaration
   - See the "Make 'X' public" refactoring option
   - Verify that `pub ` is inserted at the beginning
   - Open `test_missing_field_init.plat` to test missing field initialization
   - Click on any init() method that doesn't initialize all fields
   - See "Initialize field 'field_name'" refactoring options
   - Verify that the initialization is added with appropriate default values

4. **Expected behavior**:
   - Lightbulb or "Refactor" option appears
   - Action title shows variable name
   - Clicking action converts let ↔ var instantly
   - Undo works correctly

#### Example Code Actions

**Before**:
```plat
let x: Int32 = 10;
```

**Action**: "Convert 'x' to mutable (var)"

**After**:
```plat
var x: Int32 = 10;
```

**Before**:
```plat
var counter: Int32 = 0;
```

**Action**: "Convert 'counter' to immutable (let)"

**After**:
```plat
let counter: Int32 = 0;
```

**Before**:
```plat
let message: String = "Hello, " + name;
```

**Action**: "Convert to string interpolation"

**After**:
```plat
let message: String = "Hello, ${name}";
```

**Before** (chained concatenations):
```plat
let info: String = "Name: " + name + ", Age: " + age_str;
```

**Action**: "Convert to string interpolation"

**After**:
```plat
let info: String = "Name: ${name}, Age: ${age_str}";
```

**Before**:
```plat
fn private_function() -> Int32 {
  return 42;
}
```

**Action**: "Make 'private_function' public"

**After**:
```plat
pub fn private_function() -> Int32 {
  return 42;
}
```

**Before** (missing field initialization):
```plat
class Person {
  let name: String;
  var age: Int32;
  let email: String;

  fn init(self, name: String) {
    self.name = name;
    // Missing: self.age and self.email
  }
}
```

**Actions**: "Initialize field 'age'" and "Initialize field 'email'"

**After**:
```plat
class Person {
  let name: String;
  var age: Int32;
  let email: String;

  fn init(self, name: String) {
    self.name = name;
    self.age = 0;
    self.email = "";
  }
}
```

#### Known Limitations
- Limited refactoring types (let/var conversion, string interpolation)
- Doesn't check if variable is actually mutated (for let/var conversions)
- Single-file only (no cross-module refactorings)
- String interpolation conversion doesn't handle all edge cases (e.g., complex nested expressions)

#### Implementation Priority

Code actions are organized into tiers based on **developer impact**, **implementation complexity**, and **frequency of use**. Each tier includes rationale for prioritization and technical requirements.

---

**Tier 1: Quick Wins** (High impact, low-medium complexity - implement first)

These actions fix common errors and provide immediate value with straightforward AST analysis.

**Progress: 8/8 Completed** ✅✅✅
- AST-only actions: Fully implemented (6/6) ✅
- Enum-based actions: Implemented using AST enum declarations (1/1) ✅
- HIR-integrated actions: Type mismatch detection with pragmatic AST approach (1/1) ✅

1. **✅ Add missing `pub` keyword** (COMPLETED)
   - **Why**: Frequent visibility errors when refactoring
   - **Complexity**: Low - simple AST node modification
   - **Requires**: Only AST, no type information needed
   - **Implementation**: PrivateSymbolFinder walks AST, detects private functions/classes/enums, offers to add `pub`

2. **✅ Fix type mismatch with cast()** (COMPLETED)
   - **Why**: Common error when working with numeric types
   - **Complexity**: Low-Medium - pragmatic AST-based approach
   - **Requires**: Type annotation analysis (AST-based)
   - **Implementation**: TypeMismatchFinder detects numeric type mismatches in assignments, offers cast() wrapper

3. **✅ Add missing return statement** (COMPLETED)
   - **Why**: Common beginner mistake and refactoring issue
   - **Complexity**: Low - detect missing returns, insert default value
   - **Requires**: Control flow analysis
   - **Implementation**: MissingReturnFinder walks AST, detects functions with return types but no return statements, offers to add return with default value

4. **✅ Generate missing match arms** (COMPLETED)
   - **Why**: Pattern matching exhaustiveness is core to Plat
   - **Complexity**: Medium - enumerate enum variants, generate patterns
   - **Requires**: Enum declarations from AST (implemented without full HIR)
   - **Implementation**: MissingMatchArmsFinder detects incomplete match expressions, offers individual or bulk arm additions

5. **✅ Remove unused imports** (COMPLETED)
   - **Why**: Clean up code after refactoring
   - **Complexity**: Low - track usage, remove unused use statements
   - **Requires**: Symbol resolution across file (heuristic implementation)
   - **Implementation**: UnusedImportsFinder collects all identifiers used in code, checks if module path components appear in usage, offers to remove unused imports

6. **✅ Add missing field initialization in init()** (COMPLETED)
   - **Why**: Constructors must initialize all fields
   - **Complexity**: Low - compare declared fields vs initialized
   - **Requires**: Class structure analysis
   - **Implementation**: MissingFieldInitFinder walks classes, compares declared fields with initialized fields in init(), generates default initialization statements

7. **✅ Convert string concatenation to interpolation** (COMPLETED)
   - **Why**: String interpolation is idiomatic Plat
   - **Complexity**: Low - pattern match `str1 + str2`, convert to `"${str1}${str2}"`
   - **Requires**: Only AST
   - **Implementation**: StringConcatFinder walks AST, detects binary + with strings, builds interpolated string

8. **✅ Remove unreachable code** (COMPLETED)
   - **Why**: Cleanup after control flow changes
   - **Complexity**: Low - detect code after return/panic
   - **Requires**: Control flow analysis
   - **Implementation**: UnreachableCodeFinder walks AST, detects statements after return, offers to delete them

---

**Tier 1 Summary:**

**✅ ALL COMPLETED (8/8)** - AST-based and HIR-integrated code actions:
1. ✅ Add missing `pub` keyword
2. ✅ Fix type mismatch with cast()
3. ✅ Add missing return statement
4. ✅ Convert string concatenation to interpolation
5. ✅ Add missing field initialization in init()
6. ✅ Remove unreachable code
7. ✅ Generate missing match arms (AST-based enum analysis)
8. ✅ Remove unused imports (heuristic-based identifier tracking)

**Achievement Unlocked: Tier 1 COMPLETE!** 🎉

All "quick win" code actions are now implemented, providing immediate value to developers. The LSP now offers:
- **Syntax error fixes**: Add missing return, initialize fields, add pub keyword
- **Type error fixes**: Insert cast() for type mismatches
- **Code quality improvements**: Remove unused imports, unreachable code, convert to string interpolation
- **Pattern matching support**: Generate missing match arms
- **Refactoring tools**: Let/var conversion, visibility changes

**Next Steps:**
With Tier 1 complete and HIR integration in place, we're ready to tackle Tier 2 high-value refactorings:
- Auto-import missing symbols
- Extract variable/function
- Rename symbol (workspace-wide)
- Type-aware method completions
- And more sophisticated code actions!

---

**Tier 2: High-Value Refactorings** (High impact, medium-high complexity)

**Progress: 5/10 Completed** ✅✅

Implemented actions:
1. ✅ **Organize imports** - Sort and group use statements (std first, then others)
2. ✅ **Extract variable** - Pull complex expressions into named variables
3. ✅ **Inline variable** - Replace variable usages with its value and remove declaration
4. ✅ **Generate getter/setter methods** - Auto-generate accessor methods for class fields
5. ✅ **Implement missing methods** - Generate override stubs for virtual methods from parent classes

Remaining actions:
- ❌ Auto-import missing symbols (requires workspace-wide symbol index)
- ❌ Extract function (requires data flow analysis for parameters)
- ❌ Rename symbol (requires cross-file reference tracking)
- ❌ Wrap in Option/Result (requires type system integration)
- ❌ Add parallel iteration with chunk() (requires loop analysis)

---

These actions require more sophisticated analysis but provide significant productivity gains.

1. **Auto-import missing symbols**
   - **Status**: ❌ TODO
   - **Why**: Most frequently requested IDE feature
   - **Complexity**: High - search workspace, resolve correct module
   - **Requires**: Workspace-wide symbol index, module system integration

2. **✅ Extract variable** (COMPLETED)
   - **Status**: ✅ Implemented
   - **Why**: Improve readability by naming complex expressions
   - **Complexity**: Medium - extract expression, determine scope, generate name
   - **Implementation**: ExpressionExtractor finds complex expressions in selection, suggests variable name, inserts declaration and replaces expression with variable reference

3. **Extract function**
   - **Status**: ❌ TODO
   - **Why**: Core refactoring for code organization
   - **Complexity**: High - determine parameters, return type, update call site
   - **Requires**: Data flow analysis, type inference

4. **Rename symbol**
   - **Status**: ❌ TODO
   - **Why**: Essential refactoring tool
   - **Complexity**: High - find all references across workspace, update correctly
   - **Requires**: Cross-file reference tracking, symbol resolution

5. **✅ Organize imports** (COMPLETED)
   - **Status**: ✅ Implemented
   - **Why**: Maintain consistent code style
   - **Complexity**: Low-Medium - sort and group use statements
   - **Implementation**: OrganizeImportsFinder collects all imports, sorts them (std first, then others alphabetically), replaces import block with organized version

6. **✅ Inline variable** (COMPLETED)
   - **Status**: ✅ Implemented
   - **Why**: Simplify when variable adds no value
   - **Complexity**: Medium - replace all uses with expression
   - **Implementation**: InlineVariableFinder tracks variable declarations with simple values, finds all usages, replaces usages with value and removes declaration

7. **✅ Generate getter/setter methods** (COMPLETED)
   - **Status**: ✅ Implemented
   - **Why**: Boilerplate reduction for encapsulation
   - **Complexity**: Low - template-based code generation
   - **Implementation**: GetterSetterFinder finds class fields, generates get_field() methods and set_field() methods (only for var fields)

8. **✅ Implement missing methods** (COMPLETED)
   - **Status**: ✅ Implemented
   - **Why**: When inheriting or implementing interfaces
   - **Complexity**: Medium - generate method stubs with correct signatures
   - **Implementation**: MissingVirtualMethodsFinder detects classes extending parents with virtual methods, generates override stubs with proper signatures

9. **Wrap in Option/Result**
   - **Status**: ❌ TODO
   - **Why**: Handle nullable/fallible values safely
   - **Complexity**: Medium - wrap expression, propagate type change
   - **Requires**: Type inference, control flow analysis

10. **Add parallel iteration with chunk()**
    - **Status**: ❌ TODO
    - **Why**: Leverage Plat's built-in parallelism
    - **Complexity**: Medium - convert for loop to chunk() pattern
    - **Requires**: Loop analysis, data dependency checking

---

**Tier 3: Plat-Specific Enhancements** (Medium impact, medium complexity)

**Progress: 1/10 Completed** ✅

Actions that leverage Plat's unique features (concurrency, generics, OOP).

1. **Convert to concurrent/spawn blocks**
   - **Why**: Make code concurrent with Plat's green threads
   - **Complexity**: Medium - wrap code, verify no shared state issues
   - **Requires**: Data dependency analysis, escape analysis

2. **Add Mutex/Semaphore synchronization**
   - **Why**: Fix concurrent access to shared state
   - **Complexity**: Medium - detect shared variables, wrap in sync primitives
   - **Requires**: Concurrency analysis, lifetime tracking

3. **Convert to named arguments**
   - **Why**: Improve call site clarity (Plat requires named args)
   - **Complexity**: Low - add parameter names to function calls
   - **Requires**: Function signature lookup

4. **Add default parameter values**
   - **Why**: Make functions more flexible
   - **Complexity**: Low - add default values to signature
   - **Requires**: Type information for sensible defaults

5. **✅ Generate test from function** (COMPLETED)
   - **Status**: ✅ Implemented
   - **Why**: TDD workflow support
   - **Complexity**: Medium - create test scaffolding with assertions
   - **Implementation**: TestGeneratorFinder identifies public functions, generates test block with Arrange/Act/Assert pattern, creates dummy arguments with default values, adds TODO comment for assertions

6. **Generate benchmark**
   - **Why**: Performance testing made easy
   - **Complexity**: Low - template-based bench block generation
   - **Requires**: Function signature

7. **Convert match ↔ if-let**
   - **Why**: Choose pattern matching style based on context
   - **Complexity**: Low-Medium - AST transformation
   - **Requires**: Pattern matching analysis

8. **Replace magic numbers with constants**
   - **Why**: Improve code maintainability
   - **Complexity**: Medium - detect repeated literals, suggest extraction
   - **Requires**: Value flow analysis

9. **Generate builder pattern**
   - **Why**: Fluent APIs for complex objects
   - **Complexity**: High - generate builder class with methods
   - **Requires**: Class structure analysis, code generation

10. **Override parent method**
    - **Why**: Implement polymorphism correctly
    - **Complexity**: Medium - generate override with super call
    - **Requires**: Inheritance tree, method signature

---

**Tier 4: Advanced Transformations** (Lower frequency, high complexity)

Complex refactorings for architectural changes and optimizations.

1. **Move function to class**
   - **Why**: Organize code as methods when appropriate
   - **Complexity**: High - convert function to method, update all call sites
   - **Requires**: Cross-file refactoring, self parameter injection

2. **Move method to superclass**
   - **Why**: Share functionality via inheritance
   - **Complexity**: High - check if safe, update inheritance tree
   - **Requires**: Full type system, inheritance analysis

3. **Inline function**
   - **Why**: Remove unnecessary abstraction
   - **Complexity**: High - replace all calls with function body
   - **Requires**: Control flow analysis, scope tracking

4. **Split long function**
   - **Why**: Improve readability and testability
   - **Complexity**: Very High - AI/heuristic to suggest split points
   - **Requires**: Semantic understanding, natural breakpoints

5. **Convert nested if to guard clauses**
   - **Why**: Reduce cognitive complexity
   - **Complexity**: Medium-High - restructure control flow
   - **Requires**: Control flow analysis, early return insertion

6. **Combine similar if branches**
   - **Why**: Reduce code duplication
   - **Complexity**: High - detect semantic similarity
   - **Requires**: Expression equivalence checking

7. **Cache repeated calculations**
   - **Why**: Performance optimization
   - **Complexity**: High - detect pure expressions computed multiple times
   - **Requires**: Data flow analysis, purity checking

8. **Batch operations**
   - **Why**: Combine repeated I/O or expensive operations
   - **Complexity**: Very High - detect patterns, ensure correctness
   - **Requires**: Semantic understanding, side effect analysis

9. **Add comprehensive error handling**
   - **Why**: Make code production-ready
   - **Complexity**: High - wrap operations in Result, propagate errors
   - **Requires**: Type system, control flow, exception paths

10. **Generate doc comments**
    - **Why**: Documentation for public APIs
    - **Complexity**: Medium - template-based with smart defaults
    - **Requires**: Function signature, parameter semantics (AI-assisted)

---

**Implementation Strategy**:

1. **Start with Tier 1** - Quick wins build momentum and provide immediate value
2. **Integrate HIR** early - Many actions require type information and semantic analysis
3. **Build infrastructure** - Create reusable components (symbol resolution, type inference, code generation)
4. **Cross-file support** - Add workspace-wide operations after single-file actions work
5. **User testing** - Prioritize based on actual developer feedback after initial release
6. **AI-assisted actions** - Advanced transformations may benefit from LLM integration for semantic understanding

**Technical Dependencies**:
- **AST-only actions**: Tier 1 (most), simple code generation
- **HIR-dependent actions**: Type-aware refactorings, auto-imports
- **Workspace index**: Cross-file operations, symbol search
- **Control flow graph**: Advanced analysis, optimization suggestions
- **AI/LLM integration**: Semantic understanding, naming suggestions, complex refactorings

#### Future Code Actions (Detailed Catalog)

This section provides concrete examples of each code action category, showing before/after transformations.

---

**Category 1: Quick Fixes** (Fix compilation errors immediately)

1. **Add missing `pub` keyword**
   ```plat
   // Before (error: function 'foo' is private)
   fn calculate() -> Int32 { return 42; }

   // After
   pub fn calculate() -> Int32 { return 42; }
   ```

2. **Add missing return statement**
   ```plat
   // Before (error: function must return Int32)
   fn get_value() -> Int32 {
     let x: Int32 = 10;
   }

   // After
   fn get_value() -> Int32 {
     let x: Int32 = 10;
     return 0;  // Default value inserted
   }
   ```

3. **Fix type mismatch with cast()**
   ```plat
   // Before (error: expected Int32, found Int64)
   let x: Int64 = 100i64;
   let y: Int32 = x;

   // After
   let x: Int64 = 100i64;
   let y: Int32 = cast(value = x, target = Int32);
   ```

4. **Generate missing match arms**
   ```plat
   // Before (error: non-exhaustive pattern)
   match result {
     Result::Ok(val) => { print(text = "${val}"); }
   }

   // After (generates missing arm)
   match result {
     Result::Ok(val) => { print(text = "${val}"); }
     Result::Err(err) => { print(text = "Error: ${err}"); }
   }
   ```

5. **Add missing field initialization**
   ```plat
   // Before (error: field 'age' not initialized)
   class Person {
     let name: String;
     let age: Int32;

     fn init(self, name: String) {
       self.name = name;
     }
   }

   // After
   class Person {
     let name: String;
     let age: Int32;

     fn init(self, name: String) {
       self.name = name;
       self.age = 0;  // Default value
     }
   }
   ```

6. **Remove unreachable code**
   ```plat
   // Before (warning: unreachable code)
   fn process() -> Int32 {
     return 42;
     print(text = "This will never execute");
   }

   // After
   fn process() -> Int32 {
     return 42;
   }
   ```

---

**Category 2: Refactoring Actions** (Code restructuring)

1. **Extract variable**
   ```plat
   // Before (complex expression)
   let result: Int32 = (x * 2 + y * 3) / (z - 5);

   // After (cursor on expression, invoke action)
   let numerator: Int32 = x * 2 + y * 3;
   let denominator: Int32 = z - 5;
   let result: Int32 = numerator / denominator;
   ```

2. **Extract function**
   ```plat
   // Before (select code block)
   fn main() -> Int32 {
     let x: Int32 = 10;
     let y: Int32 = 20;
     let sum: Int32 = x + y;
     let doubled: Int32 = sum * 2;
     print(text = "${doubled}");
     return 0;
   }

   // After (extract calculation)
   fn calculate_doubled_sum(x: Int32, y: Int32) -> Int32 {
     let sum: Int32 = x + y;
     let doubled: Int32 = sum * 2;
     return doubled;
   }

   fn main() -> Int32 {
     let x: Int32 = 10;
     let y: Int32 = 20;
     let doubled: Int32 = calculate_doubled_sum(x = x, y = y);
     print(text = "${doubled}");
     return 0;
   }
   ```

3. **Inline variable**
   ```plat
   // Before
   let temp: Int32 = 42;
   let result: Int32 = temp;

   // After (inline temp)
   let result: Int32 = 42;
   ```

4. **Rename symbol** (workspace-wide)
   ```plat
   // Before (cursor on 'calculate_sum')
   fn calculate_sum(a: Int32, b: Int32) -> Int32 { return a + b; }
   let x: Int32 = calculate_sum(a = 1, b = 2);

   // After (rename to 'add')
   fn add(a: Int32, b: Int32) -> Int32 { return a + b; }
   let x: Int32 = add(a = 1, b = 2);
   ```

---

**Category 3: Code Generation** (Boilerplate automation)

1. **Generate getter/setter**
   ```plat
   // Before (cursor on field)
   class Person {
     let name: String;
     var age: Int32;
   }

   // After (generate getter for 'name')
   class Person {
     let name: String;
     var age: Int32;

     pub fn get_name(self) -> String {
       return self.name;
     }

     pub fn set_age(self, age: Int32) -> Int32 {
       self.age = age;
       return 0;
     }
   }
   ```

2. **Generate constructor**
   ```plat
   // Before
   class Rectangle {
     let width: Int32;
     let height: Int32;
   }

   // After (generate init with all fields)
   class Rectangle {
     let width: Int32;
     let height: Int32;

     fn init(self, width: Int32, height: Int32) {
       self.width = width;
       self.height = height;
     }
   }
   ```

3. **✅ Generate test from function** (COMPLETED)
   ```plat
   // Before (cursor on function)
   pub fn add(a: Int32, b: Int32) -> Int32 {
     return a + b;
   }

   // After (generate test block)
   pub fn add(a: Int32, b: Int32) -> Int32 {
     return a + b;
   }

   test {
     fn test_add() -> Int32 {
       // Arrange
       let a: Int32 = 0;
       let b: Int32 = 0;

       // Act
       let result: Int32 = add(a = a, b = b);

       // Assert
       // TODO: Add assertions
       return 0;
     }
   }
   ```

4. **Override parent method**
   ```plat
   // Before (cursor on class)
   class Dog extends Animal {
     let breed: String;
   }

   // After (generate override for 'make_sound')
   class Dog extends Animal {
     let breed: String;

     override fn make_sound(self) -> String {
       // TODO: Implement
       return super.make_sound();
     }
   }
   ```

---

**Category 4: Import/Module Actions**

1. **Auto-import symbol**
   ```plat
   // Before (error: undefined function 'tcp_connect')
   let fd: Int32 = tcp_connect(host = "127.0.0.1", port = 8080);

   // After (auto-add import)
   use std::net;

   let fd: Int32 = tcp_connect(host = "127.0.0.1", port = 8080);
   ```

2. **Remove unused imports**
   ```plat
   // Before
   use std::net;
   use std::io;
   use std::regex;  // Unused

   fn main() -> Int32 {
     tcp_listen(host = "0.0.0.0", port = 8080);
     return 0;
   }

   // After
   use std::net;
   use std::io;

   fn main() -> Int32 {
     tcp_listen(host = "0.0.0.0", port = 8080);
     return 0;
   }
   ```

3. **Organize imports**
   ```plat
   // Before (unorganized)
   use std::regex;
   use std::io;
   use myapp::models;
   use std::net;

   // After (sorted and grouped)
   use std::io;
   use std::net;
   use std::regex;

   use myapp::models;
   ```

---

**Category 5: Type Conversions**

1. **Wrap in Option**
   ```plat
   // Before (may return null/invalid)
   fn find_user(id: Int32) -> User {
     // ...
   }

   // After (safer API)
   fn find_user(id: Int32) -> Option<User> {
     // TODO: Return Option::Some or Option::None
   }
   ```

2. **Wrap in Result**
   ```plat
   // Before (doesn't handle errors)
   fn divide(a: Int32, b: Int32) -> Int32 {
     return a / b;  // Can fail if b = 0
   }

   // After (error handling)
   fn divide(a: Int32, b: Int32) -> Result<Int32, String> {
     if b == 0 {
       return Result::Err("Division by zero");
     }
     return Result::Ok(a / b);
   }
   ```

3. **Convert List to Set** (deduplicate)
   ```plat
   // Before
   let numbers: List<Int32> = [1, 2, 2, 3, 3, 3];

   // After
   let numbers_set: Set<Int32> = Set::new();
   // TODO: Add conversion logic
   ```

---

**Category 6: Plat-Specific Actions** (Language features)

1. **Convert to concurrent block**
   ```plat
   // Before (sequential)
   fn process_data() -> Int32 {
     let result1: Int32 = heavy_task_1();
     let result2: Int32 = heavy_task_2();
     return result1 + result2;
   }

   // After (parallel execution)
   fn process_data() -> Int32 {
     concurrent {
       let result1: Int32 = heavy_task_1();
       let result2: Int32 = heavy_task_2();
       return result1 + result2;
     }
   }
   ```

2. **Spawn in new thread**
   ```plat
   // Before (blocking)
   fn start_background_task() -> Int32 {
     long_running_operation();
     return 0;
   }

   // After (non-blocking)
   fn start_background_task() -> Int32 {
     spawn {
       long_running_operation();
     }
     return 0;
   }
   ```

3. **Add parallel iteration with chunk()**
   ```plat
   // Before (sequential loop)
   let numbers: List<Int32> = [1, 2, 3, 4, 5, 6, 7, 8];
   for i in 0..numbers.length() {
     process_item(item = numbers.get(index = i));
   }

   // After (parallel processing)
   let numbers: List<Int32> = [1, 2, 3, 4, 5, 6, 7, 8];
   let chunks: List<List<Int32>> = numbers.chunk(size = 2);
   concurrent {
     for i in 0..chunks.length() {
       let chunk: List<Int32> = chunks.get(index = i);
       for j in 0..chunk.length() {
         process_item(item = chunk.get(index = j));
       }
     }
   }
   ```

4. **Add Mutex synchronization**
   ```plat
   // Before (race condition)
   var counter: Int32 = 0;

   concurrent {
     for i in 0..10 {
       counter = counter + 1;  // Unsafe!
     }
   }

   // After (thread-safe)
   let counter_mutex: Mutex = Mutex::new();
   var counter: Int32 = 0;

   concurrent {
     for i in 0..10 {
       counter_mutex.lock();
       counter = counter + 1;
       counter_mutex.unlock();
     }
   }
   ```

5. **Convert to string interpolation**
   ```plat
   // Before (concatenation)
   let name: String = "Alice";
   let age: Int32 = 30;
   let message: String = "Name: " + name + ", Age: " + int_to_string(value = age);

   // After (interpolation)
   let name: String = "Alice";
   let age: Int32 = 30;
   let message: String = "Name: ${name}, Age: ${age}";
   ```

6. **Convert to named arguments**
   ```plat
   // Before (positional - error in Plat)
   let result: Int32 = calculate(10, 20, 5);

   // After (named - required in Plat)
   let result: Int32 = calculate(x = 10, y = 20, z = 5);
   ```

---

**Category 7: Code Quality** (Maintainability)

1. **Make variable immutable**
   ```plat
   // Before (never reassigned)
   var x: Int32 = 10;
   print(text = "${x}");

   // After (better practice)
   let x: Int32 = 10;
   print(text = "${x}");
   ```

2. **Simplify boolean expression**
   ```plat
   // Before
   if (x > 0 && x < 100) == true {
     // ...
   }

   // After
   if x > 0 && x < 100 {
     // ...
   }
   ```

3. **Convert nested if to guard clauses**
   ```plat
   // Before (nested)
   fn process(value: Int32) -> Int32 {
     if value > 0 {
       if value < 100 {
         return value * 2;
       } else {
         return 0;
       }
     } else {
       return 0;
     }
   }

   // After (early returns)
   fn process(value: Int32) -> Int32 {
     if value <= 0 { return 0; }
     if value >= 100 { return 0; }
     return value * 2;
   }
   ```

4. **Replace magic number**
   ```plat
   // Before
   fn calculate_tax(amount: Int32) -> Int32 {
     return amount * 15 / 100;  // Magic numbers!
   }

   // After
   let TAX_RATE: Int32 = 15;
   let PERCENT: Int32 = 100;

   fn calculate_tax(amount: Int32) -> Int32 {
     return amount * TAX_RATE / PERCENT;
   }
   ```

---

**Category 8: Advanced Transformations**

1. **Move function to class**
   ```plat
   // Before
   fn calculate_area(width: Int32, height: Int32) -> Int32 {
     return width * height;
   }

   class Rectangle {
     let width: Int32;
     let height: Int32;
   }

   // After (move to class)
   class Rectangle {
     let width: Int32;
     let height: Int32;

     fn calculate_area(self) -> Int32 {
       return self.width * self.height;
     }
   }
   ```

2. **Split long function** (AI-suggested breakpoints)
   ```plat
   // Before (50+ lines, doing too much)
   fn process_order(order_id: Int32) -> Int32 {
     // Validate order
     // Calculate totals
     // Apply discounts
     // Process payment
     // Send notifications
     // Update inventory
     // Generate invoice
     return 0;
   }

   // After (split into focused functions)
   fn process_order(order_id: Int32) -> Int32 {
     validate_order(order_id = order_id);
     let total: Int32 = calculate_order_total(order_id = order_id);
     process_payment(order_id = order_id, amount = total);
     send_order_notifications(order_id = order_id);
     update_inventory(order_id = order_id);
     generate_invoice(order_id = order_id);
     return 0;
   }
   ```

3. **Add comprehensive error handling**
   ```plat
   // Before (no error handling)
   fn connect_and_send(host: String, port: Int32, data: String) -> Int32 {
     let fd: Int32 = tcp_connect(host = host, port = port);
     tcp_write(fd = fd, data = data);
     tcp_close(fd = fd);
     return 0;
   }

   // After (Result-based error handling)
   fn connect_and_send(host: String, port: Int32, data: String) -> Result<Int32, String> {
     let fd: Int32 = tcp_connect(host = host, port = port);
     if fd < 0 {
       return Result::Err("Failed to connect");
     }

     let bytes_written: Int32 = tcp_write(fd = fd, data = data);
     if bytes_written < 0 {
       tcp_close(fd = fd);
       return Result::Err("Failed to write data");
     }

     tcp_close(fd = fd);
     return Result::Ok(0);
   }
   ```

---

### ✅ Phase 13: Workspace Infrastructure & Cross-Module Support (COMPLETED)

**Location**: `crates/plat-lsp/src/backend.rs`

**Goal**: Enable workspace-wide indexing and cross-module symbol resolution

#### Implementation

**Workspace Cache**:
- `WorkspaceCache` struct stores parsed ASTs for all `.plat` files in the workspace
- Thread-safe access via `Arc<RwLock<WorkspaceCache>>`
- Maps file URIs to `CachedDocument` (contains URI, path, AST, and content)
- Automatically initialized on LSP server startup with workspace root

**Workspace Indexing**:
- Background indexing on server initialization
- Recursively finds all `.plat` files in workspace (skips hidden dirs, `target/`, `build/`)
- Parses and caches each file's AST
- Updates cache on file open, change, save, and close events

**Cross-Module Resolution**:
- `find_symbol_in_imports()` - Searches imported modules for symbols
- Resolves module paths to file paths (supports both user modules and `std::*`)
- Looks up cached AST for the imported module
- Returns hover information from imported module

**Module Path Resolution**:
- Standard library modules: `std::net` → `<workspace>/stdlib/std/net.plat`
- User modules: `user` → `<current_dir>/user.plat`
- Handles nested module paths: `database::connection` → `database/connection.plat`

#### What Works

**Workspace Features**:
- ✅ Automatic workspace indexing on startup
- ✅ Real-time cache updates when files change
- ✅ Support for any workspace size (efficient incremental updates)
- ✅ Background indexing doesn't block editor

**Cross-Module Hover**:
- ✅ Hover over imported functions shows signature from imported module
- ✅ Hover over imported classes shows class definition
- ✅ Hover over imported enums shows variants
- ✅ Works with both user modules and stdlib modules
- ✅ Respects `use` declarations in current file

#### Testing

To test cross-module features:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Test cross-module hover**:
   - Open `test_cross_module_hover.plat`
   - Verify it has `use test_hover_module;` at the top
   - Hover over `calculate_sum` in `test_hover_module::calculate_sum(...)`
   - Should see the function signature from `test_hover_module.plat`
   - Hover over `Calculator` in `test_hover_module::Calculator`
   - Should see the class definition with fields and methods

4. **Expected behavior**:
   - Workspace indexed message in LSP output
   - Hover shows definitions from imported files
   - Works immediately after opening a file with imports

#### Example

**test_hover_module.plat**:
```plat
mod test_hover_module;

pub fn calculate_sum(a: Int32, b: Int32) -> Int32 {
  return a + b;
}

pub class Calculator {
  pub let result: Int32;
  pub fn init(initial: Int32) { ... }
}
```

**test_cross_module_hover.plat**:
```plat
use test_hover_module;

fn main() -> Int32 {
  // Hover over 'calculate_sum' shows the signature from test_hover_module.plat
  let result: Int32 = test_hover_module::calculate_sum(a = 10, b = 20);
  return 0;
}
```

#### Known Limitations
- No cross-module go-to-definition yet (only hover implemented)
- No cross-module autocomplete yet
- Workspace indexing doesn't persist between sessions (re-indexes on startup)

#### Future Enhancements
- Cross-module go-to-definition
- Cross-module autocomplete
- Workspace symbol search (Ctrl+T in VS Code)
- Persistent index caching
- Incremental re-indexing (only changed files)

---

### 🚧 Phase 14: Multi-Editor Support (TODO)

**Goal**: Make LSP server work with Vim, Emacs, Sublime, etc.

Since we built a proper LSP server (not VS Code-specific), it works with any editor that supports LSP.

**Vim/Neovim** (with `nvim-lspconfig`):
```lua
require'lspconfig'.plat.setup{
  cmd = { 'plat', 'lsp' },
  filetypes = { 'plat' },
  root_dir = function(fname)
    return vim.fn.getcwd()
  end,
}
```

**Emacs** (with `lsp-mode`):
```elisp
(add-to-list 'lsp-language-id-configuration '(plat-mode . "plat"))

(lsp-register-client
 (make-lsp-client :new-connection (lsp-stdio-connection '("plat" "lsp"))
                  :major-modes '(plat-mode)
                  :server-id 'plat-lsp))
```

**Sublime Text** (with LSP package):
```json
{
  "clients": {
    "plat": {
      "enabled": true,
      "command": ["plat", "lsp"],
      "selector": "source.plat"
    }
  }
}
```

---

### 🚧 Phase 15: Advanced Features (FUTURE)

**Refactoring**:
- Rename symbol (across files)
- Extract function/variable
- Auto-import missing modules

**Code Actions**:
- Quick fixes for common errors
- Add missing `pub` keyword
- Convert `let` to `var`
- Implement missing enum variants

**Call Hierarchy**:
- Show all callers of a function
- Show all functions called by a function

**Workspace Symbols**:
- Search for symbols across entire project
- Fuzzy matching

**Signature Help**:
- Show parameter hints as you type function arguments
- Highlight current parameter

---

## Testing Plan

### Unit Tests
- [ ] Document store (insert, update, remove, get)
- [ ] Diagnostic conversion (DiagnosticError → LSP Diagnostic)
- [ ] Symbol table lookups
- [ ] Token position mapping

### Integration Tests
- [ ] Full LSP lifecycle (initialize, shutdown)
- [ ] Document sync (open, edit, close)
- [ ] Diagnostic publishing
- [ ] Each LSP feature end-to-end

### Manual Testing
- [ ] VS Code extension in development mode (F5)
- [ ] Test with syntax errors, type errors
- [ ] Performance with large files (10,000+ lines)
- [ ] Multi-file workspace
- [ ] Concurrent edits

---

## Performance Considerations

### Current Approach
- **Full Document Sync**: Re-parse entire file on every keystroke
- **Synchronous Parsing**: Blocks until parsing completes
- **No Caching**: No incremental parsing

### Future Optimizations
1. **Incremental Parsing**: Only re-parse changed regions
2. **Async Processing**: Use tokio tasks for parallel parsing
3. **Debouncing**: Wait 200-500ms after last keystroke before re-parsing
4. **Symbol Table Caching**: Keep parsed symbols in memory
5. **Lazy Loading**: Only parse visible files

---

## Known Limitations

### Current Implementation
- **No column information** in diagnostics (only line numbers)
  - Plat's Span only tracks byte offsets, not line/column
  - Future: Add line/column tracking to lexer/parser
- **Full sync only** - No incremental updates
- **Limited error recovery** - Parser stops at first error
- **No semantic analysis** - Only lexer/parser errors (HIR not integrated yet)

### TextMate Grammar Limitations
- **Regex-based**: Can't understand context
- **No type information**: All identifiers look the same
- **Nesting issues**: Complex nested structures may not highlight correctly
- **Solution**: Semantic tokens will provide accurate highlighting

---

## File Structure

```
plat2/
├── editors/
│   └── vscode-plat/              # VS Code extension
│       ├── package.json          # Extension metadata
│       ├── tsconfig.json         # TypeScript config
│       ├── language-configuration.json  # Brackets, comments
│       ├── syntaxes/
│       │   └── plat.tmLanguage.json    # TextMate grammar
│       └── src/
│           └── extension.ts      # Extension entry point
├── crates/
│   └── plat-lsp/                 # LSP server crate
│       ├── Cargo.toml            # Dependencies (tower-lsp, tokio)
│       └── src/
│           ├── main.rs           # Server binary
│           ├── lib.rs            # Public API
│           ├── backend.rs        # LSP implementation
│           └── document.rs       # Document management
└── LSP.md                        # This file
```

---

## Dependencies

### Rust Crates
- `tower-lsp` (0.20) - LSP server framework
- `tokio` (1.35) - Async runtime
- `serde`, `serde_json` - JSON serialization
- `plat-lexer`, `plat-parser`, `plat-hir` - Plat compiler
- `plat-diags` - Error reporting

### TypeScript/Node
- `vscode` (^1.75.0) - VS Code API
- `vscode-languageclient` (^8.1.0) - LSP client library
- `typescript` (^5.0.0) - TypeScript compiler

---

## Contributing

### Adding a New LSP Feature

1. **Declare capability** in `backend.rs` `initialize()`:
   ```rust
   capabilities: ServerCapabilities {
       your_feature_provider: Some(...),
       ...
   }
   ```

2. **Implement handler** in `backend.rs`:
   ```rust
   async fn your_feature(&self, params: YourParams) -> Result<YourResult> {
       // Implementation
   }
   ```

3. **Test** with VS Code Extension Development Host

4. **Document** in this file (LSP.md)

### Debugging Tips

- **Enable LSP tracing** in VS Code:
  ```json
  "plat.trace.server": "verbose"
  ```
- **Check Output panel**: View → Output → "Plat Language Server"
- **Server logs**: Written to stderr (captured by VS Code)
- **Use `eprintln!` in Rust** for debug logs (appears in Output)

---

## Resources

### LSP Specification
- [Official LSP Spec](https://microsoft.github.io/language-server-protocol/)
- [tower-lsp Documentation](https://docs.rs/tower-lsp/)
- [VS Code Language Extensions](https://code.visualstudio.com/api/language-extensions/overview)

### Example Implementations
- [rust-analyzer](https://github.com/rust-lang/rust-analyzer) - Rust LSP (reference implementation)
- [typescript-language-server](https://github.com/typescript-language-server/typescript-language-server) - TypeScript LSP

### TextMate Grammars
- [TextMate Manual](https://macromates.com/manual/en/language_grammars)
- [VS Code Syntax Highlighting](https://code.visualstudio.com/api/language-extensions/syntax-highlight-guide)

---

## Changelog

### 2025-01-XX - Initial Implementation
- Created `plat-lsp` crate with tower-lsp
- Implemented basic LSP server (initialize, diagnostics)
- Added TextMate grammar for VS Code
- Added `plat lsp` CLI command
- Set up VS Code extension structure

### 2025-10-18 - VS Code Client Integration
- Implemented VS Code language client with LanguageClient API
- Added file system watcher for .plat files
- Compiled TypeScript extension
- Created test file for LSP diagnostics verification
- Full end-to-end LSP integration working

### 2025-10-18 - Semantic Tokens Implementation
- Implemented `textDocument/semanticTokens/full` handler
- Created `SemanticTokenBuilder` AST visitor
- Added byte-offset-to-line/column conversion
- Semantic highlighting for functions, methods, classes, enums, literals
- Token modifiers for declarations and readonly fields
- Complements TextMate grammar with AST-based precision

### 2025-10-18 - Go-to-Definition Implementation
- Implemented `textDocument/definition` handler (goto_definition)
- Created `SymbolTable` to track symbol definitions
- Created `IdentifierFinder` to locate symbols at cursor position
- Added position/offset conversion helpers
- Support for functions, classes, enums, methods, variants
- Jump to definition with F12 or Ctrl+Click

### 2025-10-18 - Hover Information Implementation
- Implemented `textDocument/hover` handler
- Created `HoverInfoBuilder` to format symbol information
- Comprehensive type formatting for all Plat types
- Hover support for functions, classes, methods, enums, variants
- Markdown-formatted hover content with syntax highlighting
- Shows function signatures with parameters and return types
- Shows class information with field/method counts
- Shows method modifiers (pub, virtual, override)
- Shows enum variants with field types
- Created `test_hover.plat` for testing hover functionality

### 2025-10-18 - Autocomplete Implementation
- Implemented `textDocument/completion` handler
- Created `CompletionContext` to detect completion triggers
- Keyword completions for all Plat language constructs
- Method completions after `.` operator (List, Dict, Set, String methods)
- Namespace completions after `::` operator (enum variants)
- Symbol completions for functions, classes, and enums
- Completion items with proper kinds, details, and insert text
- Trigger characters: `.` and `:` for context-specific completions
- Created `test_completion.plat` for testing autocomplete functionality

### 2025-10-18 - Document Symbols Implementation
- Implemented `textDocument/documentSymbol` handler
- Created `DocumentSymbolBuilder` to build hierarchical symbol tree
- Hierarchical outline view for functions, classes, enums, test/bench blocks
- Class members (fields and methods) shown as children
- Enum variants and methods shown as children
- Test and benchmark blocks grouped in module containers
- Symbol details include signatures, modifiers, and types
- Created `test_symbols.plat` for testing document symbols
- Proper symbol kinds with VS Code icons (function, class, field, method, enum, etc.)

### 2025-10-18 - Signature Help Implementation
- Implemented `textDocument/signatureHelp` handler
- Created `SignatureHelpBuilder` to extract function signatures from AST
- Created `CallContext` to track function name and active parameter
- Added signature help capability with trigger characters `(` and `,`
- Shows function signature with parameter names and types
- Highlights current parameter based on cursor position
- Supports functions, methods, test/bench functions
- Created `test_signature_help.plat` for testing signature help
- Real-time parameter hints as you type function calls

### 2025-10-18 - Document Formatting Implementation
- Implemented `textDocument/formatting` handler
- Implemented `textDocument/rangeFormatting` handler
- Integrated with existing `plat-fmt` crate
- Added plat-fmt as dependency to plat-lsp
- Format entire document with Shift+Alt+F
- Formats all Plat constructs with consistent indentation
- Error handling for documents with syntax errors
- Format-on-save support (when configured)

### 2025-10-18 - Code Actions Implementation
- Implemented `textDocument/codeAction` handler
- Created `LetVarFinder` to locate let/var statements in AST
- Added code_action_provider capability
- Code action: Convert let to var (make mutable)
- Code action: Convert var to let (make immutable)
- Preserves variable names and type annotations
- Works in all contexts (functions, methods, classes, test blocks)
- Created `test_code_actions.plat` for testing refactorings

### 2025-10-18 - String Concatenation to Interpolation Code Action
- Implemented code action to convert string concatenations to interpolation
- Created `StringConcatFinder` to detect binary + operations with strings
- Converts chained concatenations (a + b + c) to single interpolated string
- Handles string literals, identifiers, and function calls
- Simplifies `to_string()` calls in interpolations: `int_to_string(value = x)` → `${x}`
- Marked as preferred refactoring (idiomatic Plat style)
- Created `test_string_concat.plat` for testing string interpolation refactoring
- First implementation from Tier 1 roadmap (Low complexity, AST-only)

### 2025-10-18 - Add pub Keyword Code Action
- Implemented code action to add `pub` keyword to private symbols
- Created `PrivateSymbolFinder` to detect private functions, classes, and enums
- Code action: Make private functions public
- Code action: Make private classes public
- Code action: Make private enums public
- Inserts `pub ` at the beginning of symbol declarations
- Works for all top-level symbols (functions, classes, enums)
- Created `test_add_pub.plat` for testing add pub refactoring
- Second implementation from Tier 1 roadmap (Low complexity, AST-only)

### 2025-10-18 - Remove Unreachable Code Action
- Implemented code action to remove unreachable code after return statements
- Created `UnreachableCodeFinder` to detect statements after return
- Walks through blocks and detects code that follows return statements
- Supports nested blocks (if, for, while, concurrent)
- Code action marked as "Quick Fix" with preferred status (clear fix)
- Shows count of unreachable statements in action title
- Removes all unreachable code in one action
- Created `test_unreachable_code.plat` for testing unreachable code removal
- Third implementation from Tier 1 roadmap (Low complexity, control flow analysis)

### 2025-10-18 - Add Missing Field Initialization Code Action
- Implemented code action to initialize missing fields in init() methods
- Created `MissingFieldInitFinder` to detect classes with incomplete field initialization
- Compares declared fields with initialized fields in init() method
- Generates appropriate default values for each type (0, "", false, [], etc.)
- Supports all built-in types and custom types (using ClassName::new())
- Inserts initialization statements at the end of init() body
- Code action marked as "Quick Fix" with preferred status
- Created `test_missing_field_init.plat` for testing field initialization
- Fourth implementation from Tier 1 roadmap (Low complexity, class structure analysis)

### 2025-10-18 - Add Missing Return Statement Code Action
- Implemented code action to add missing return statements to functions
- Created `MissingReturnFinder` to detect functions with return types but no return statements
- Checks all function types: top-level functions, class methods, enum methods, test/bench functions
- Skips init() methods (they don't need explicit returns)
- Generates appropriate default values for return types (0, "", false, [], etc.)
- Inserts return statement at the end of function body
- Code action marked as "Quick Fix" with preferred status
- Created `test_missing_return.plat` for testing missing return statement action
- Fifth implementation from Tier 1 roadmap (Low complexity, control flow analysis)

### 2025-10-18 - Generate Missing Match Arms Code Action
- Implemented code action to generate missing enum variant arms in match expressions
- Created `MissingMatchArmsFinder` to detect incomplete match expressions
- Analyzes match expressions to determine which enum is being matched
- Compares existing arms against all enum variants from AST declarations
- Generates individual code actions for each missing variant
- Offers bulk "Add all missing arms" action when multiple arms are missing
- Generated arms include proper bindings for variant fields (e.g., `_0`, `_1`)
- Arms include TODO comment placeholders for implementation
- Code actions marked as "Quick Fix" with preferred status
- Works without HIR integration by using enum declarations from AST
- Created `test_missing_match_arms.plat` for testing functionality
- Sixth implementation from Tier 1 roadmap (Medium complexity, enum analysis)
- **Pattern matching exhaustiveness** is now supported in the LSP!

### 2025-10-18 - Remove Unused Imports Code Action
- Implemented code action to remove unused import declarations
- Created `UnusedImportsFinder` to track imported modules and symbol usage
- Collects all identifiers referenced in code (functions, classes, methods, etc.)
- Uses heuristic matching: checks if module path components appear in referenced identifiers
- Offers "Remove unused import" action for each unused module
- Removes entire import line including trailing newline
- Code action marked as "Quick Fix" with preferred status
- Works with AST-only analysis (no HIR required)
- Created `test_unused_imports.plat` for testing functionality
- Seventh implementation from Tier 1 roadmap (Low complexity, identifier tracking)
- **Note**: Heuristic approach catches most cases; full accuracy requires HIR module resolution

---

### 2025-10-18 - HIR Integration and Type Mismatch Code Action
- **Integrated HIR type checker into LSP for semantic analysis**
  - Added `plat-hir` to LSP validation pipeline
  - Created `with_lsp_mode()` method in TypeChecker for LSP-friendly type checking
  - LSP now runs full semantic analysis (lexing → parsing → type checking)
  - Real-time type errors reported to editor (not just syntax errors)
  - Diagnostics now include both syntax and semantic errors

- **Implemented "Fix type mismatch with cast()" code action**
  - Created `TypeMismatchFinder` to detect numeric type mismatches
  - Detects mismatches in variable assignments with explicit type annotations
  - Supports all numeric types: Int8/16/32/64, Float8/16/32/64
  - Handles two cases:
    1. Integer/float literals with wrong type suffix (e.g., `let x: Int32 = 100i64`)
    2. Variable assignments (e.g., `let y: Int32 = x` where x is Int64)
  - Generates cast() calls with proper named arguments
  - Code action marked as "Quick Fix" with preferred status
  - Created `test_type_mismatch.plat` for testing functionality
  - **Completes Tier 1 code actions: 8/8 ✅**

- **Technical details:**
  - AST-based approach for pragmatic implementation
  - Extracts type information from literal suffixes (IntType, FloatType enums)
  - Helper functions for type conversion and literal formatting
  - Future enhancement: Full HIR-based type inference for all expressions

---

### 2025-10-18 - Organize Imports Code Action (Tier 2 #1)
- **Implemented first Tier 2 code action: "Organize imports"**
  - Created `OrganizeImportsFinder` to collect and sort import declarations
  - Analyzes all `use` declarations in the program
  - Groups imports: std library first, then custom modules
  - Sorts imports alphabetically within each group
  - Adds blank line between groups for readability
  - Code action kind: `SOURCE_ORGANIZE_IMPORTS` (standard LSP action)
  - Triggers when cursor is on any import statement
  - Replaces all imports with organized version in single edit
  - Created `test_organize_imports.plat` for testing functionality
  - **First implementation from Tier 2 roadmap (Low-Medium complexity, import management)**

**What Works**:
- Click on any import → See "Organize imports" action
- Automatically sorts std library imports first (alphabetically)
- Groups custom module imports separately (alphabetically)
- Single action reorganizes all imports at once
- Preserves import functionality while improving code style

**Example**:
```plat
// Before (unorganized)
use myapp::models;
use std::regex;
use std::io;
use another::module;
use std::net;
use local::utils;

// After (organized)
use std::io;
use std::net;
use std::regex;

use another::module;
use local::utils;
use myapp::models;
```

**Tier 2 Progress: 3/10** 🚀
- ✅ Organize imports (COMPLETED)
- ✅ Extract variable (COMPLETED)
- ✅ Generate getter/setter methods (COMPLETED)
- Auto-import missing symbols (TODO)
- Extract function (TODO)
- Rename symbol (TODO)
- Inline variable (TODO)
- Implement missing methods (TODO)
- Wrap in Option/Result (TODO)
- Add parallel iteration with chunk() (TODO)

---

### 2025-10-18 - Extract Variable Code Action (Tier 2 #2)
- **Implemented second Tier 2 code action: "Extract variable"**
  - Created `ExpressionExtractor` to find extractable expressions in selected range
  - Analyzes complex expressions that benefit from extraction
  - Excludes simple literals and identifiers (already simple enough)
  - Generates smart variable name suggestions based on expression type
  - Inserts variable declaration before the statement containing the expression
  - Replaces the expression with the variable name
  - Code action kind: `REFACTOR_EXTRACT` (standard LSP extract refactoring)
  - Created `test_extract_variable.plat` for testing functionality
  - **Second implementation from Tier 2 roadmap (Medium complexity, expression analysis)**

**What Works**:
- Select a complex expression → See "Extract variable 'suggested_name'" action
- Automatically suggests meaningful variable names based on context:
  - Binary expressions → `result`
  - Function calls → function name + `_result` or last word
  - Method calls → method name + `_result` or last word
  - Constructor calls → class name (lowercase)
  - Enum constructors → variant name (lowercase)
  - Member access → member name
  - Index operations → `element`
  - Cast expressions → `casted_value`
- Preserves correct indentation
- Works in functions, methods, classes, test blocks
- Single action extracts expression and replaces all occurrences

**Example**:
```plat
// Before (select: (a * 2 + b * 3))
let result: Int32 = (a * 2 + b * 3) / (c - 5);

// After (invoke "Extract variable 'result'")
let result_TODO_TYPE = (a * 2 + b * 3);
let result: Int32 = result_TODO_TYPE / (c - 5);

// User fills in the type annotation:
let result_temp: Int32 = a * 2 + b * 3;
let result: Int32 = result_temp / (c - 5);
```

**Known Limitations**:
- Type annotation must be added manually (placeholder: `_TODO_TYPE`)
- Single-file only (expressions within current file)
- Simple expression detection (doesn't handle all edge cases)
- Future enhancement: Type inference from HIR to auto-fill type

---

### 2025-10-18 - Generate Getter/Setter Methods Code Action (Tier 2 #3)
- **Implemented third Tier 2 code action: "Generate getter/setter methods"**
  - Created `GetterSetterFinder` to find class fields in selected range
  - Analyzes class structure and field definitions
  - Generates getter methods for all fields (let and var)
  - Generates setter methods only for mutable fields (var)
  - Uses proper Plat conventions: `get_field_name()` and `set_field_name()`
  - Inserts methods after existing methods or fields
  - Code action kind: `REFACTOR` (standard LSP refactoring)
  - Created `test_getter_setter.plat` for testing functionality
  - **Third implementation from Tier 2 roadmap (Low complexity, template-based code generation)**

**What Works**:
- Click on any class field → See "Generate getter 'get_field_name'" action
- For mutable fields (var), also see "Generate setter 'set_field_name'" action
- Generated getters:
  - Public methods that return the field value
  - Proper return type matching the field type
  - Simple `return self.field_name;` implementation
- Generated setters:
  - Public methods that update the field value
  - Accept the new value as a parameter
  - Return Int32 (standard Plat practice)
  - Simple `self.field_name = field_name; return 0;` implementation
- Proper indentation (2 spaces for methods inside classes)
- Works with all field types (primitives, collections, custom types)

**Example**:
```plat
// Before (click on "name" field)
class Person {
  let name: String;
  var age: Int32;
}

// After (invoke "Generate getter 'get_name'")
class Person {
  let name: String;
  var age: Int32;

  pub fn get_name(self) -> String {
    return self.name;
  }
}

// After (invoke "Generate setter 'set_age'" on age field)
class Person {
  let name: String;
  var age: Int32;

  pub fn get_name(self) -> String {
    return self.name;
  }

  pub fn set_age(self, age: Int32) -> Int32 {
    self.age = age;
    return 0;
  }
}
```

**Known Limitations**:
- Single-file only (class fields within current file)
- Generates simple getters/setters without validation logic
- No automatic generation of all accessors at once (must invoke per field)
- Future enhancement: Bulk generation option for all fields

---

### 2025-10-18 - Inline Variable Code Action (Tier 2 #7)
- **Implemented fourth Tier 2 code action: "Inline variable"**
  - Created `InlineVariableFinder` to find variables that can be inlined
  - Two-pass analysis: collect declarations and track usages
  - Detects variables that are never reassigned (safe to inline)
  - Replaces all variable usages with the initializer expression
  - Removes the variable declaration completely
  - Code action kind: `REFACTOR_INLINE` (standard LSP inline refactoring)
  - Created `test_inline_variable.plat` for testing functionality
  - **Fourth implementation from Tier 2 roadmap (Medium complexity, usage analysis)**

**What Works**:
- Click on any let/var declaration → See "Inline variable 'var_name'" action
- Automatically detects inlineable variables:
  - Variables that are not reassigned
  - Variables with simple or complex initializer expressions
  - Variables used one or more times
- Performs complete inline refactoring:
  - Replaces all usages with the variable's value
  - Removes the variable declaration line
  - Preserves code semantics
- Works with all expression types:
  - Literals (numbers, strings, booleans)
  - Binary expressions (arithmetic, logical)
  - Function calls and method calls
  - Constructor calls and enum constructors
  - Member access and index operations
  - Cast expressions
- Proper handling of variable scope
- Single action performs all replacements and cleanup

**Example**:
```plat
// Before (cursor on "temp" declaration)
fn calculate_result() -> Int32 {
  let temp: Int32 = 42i32;
  return temp;
}

// After (invoke "Inline variable 'temp'")
fn calculate_result() -> Int32 {
  return 42i32;
}
```

**More Examples**:
```plat
// Before - variable used multiple times
fn multiple_usages() -> Int32 {
  let x: Int32 = 10i32;
  let y: Int32 = x + x;
  return y;
}

// After - all usages inlined
fn multiple_usages() -> Int32 {
  let y: Int32 = 10i32 + 10i32;
  return y;
}
```

```plat
// Before - complex expression
fn with_function_call() -> Int32 {
  let result: Int32 = add(a = 5i32, b = 10i32);
  return result;
}

// After - function call inlined
fn with_function_call() -> Int32 {
  return add(a = 5i32, b = 10i32);
}
```

**Variables NOT Inlined** (correctly excluded):
```plat
// Reassigned variable - NOT inlineable
fn reassigned_variable() -> Int32 {
  var counter: Int32 = 0i32;
  counter = counter + 1i32;  // Reassignment detected
  return counter;
}

// Unused variable - NOT inlineable
fn unused_variable() -> Int32 {
  let unused: Int32 = 100i32;  // Never used
  return 0i32;
}
```

**Known Limitations**:
- Single-file only (variables within current file)
- Simple expression reconstruction (complex expressions show as placeholders)
- No semantic analysis of side effects (assumes expressions are safe to duplicate)
- Future enhancements:
  - Side effect detection (don't inline function calls with side effects if used multiple times)
  - Smarter expression reconstruction for all expression types
  - Cross-function inlining

**Tier 2 Progress: 4/10** 🚀
- ✅ Organize imports (COMPLETED)
- ✅ Extract variable (COMPLETED)
- ✅ Generate getter/setter methods (COMPLETED)
- ✅ Inline variable (COMPLETED)
- Auto-import missing symbols (TODO)
- Extract function (TODO)
- Rename symbol (TODO)
- Implement missing methods (TODO)
- Wrap in Option/Result (TODO)
- Add parallel iteration with chunk() (TODO)

---

### 2025-10-18 - Implement Missing Methods Code Action (Tier 2 #8)
- **Implemented fifth Tier 2 code action: "Implement missing methods"**
  - Created `MissingVirtualMethodsFinder` to detect classes missing virtual method implementations
  - Two-pass analysis: collect all classes, then check for missing overrides
  - Analyzes inheritance hierarchy to find virtual methods from parent classes
  - Detects which virtual methods are not overridden in child classes
  - Generates complete method stubs with proper signatures
  - Code action kind: `REFACTOR` (standard LSP refactoring)
  - Created `test_missing_methods.plat` for testing functionality
  - **Fifth implementation from Tier 2 roadmap (Medium complexity, inheritance analysis)**

**What Works**:
- Click on any class that extends a parent → See "Implement 'method_name' (from parent class)" actions
- Automatically detects missing virtual method implementations:
  - Finds all virtual methods in parent class
  - Checks which ones are not overridden in child class
  - Offers individual code actions for each missing method
- Generated method stubs include:
  - Correct visibility (pub if parent method is public)
  - `override` keyword
  - Complete method signature with parameters and return type
  - Method body with TODO comment
  - Default return value appropriate for the return type
- Proper indentation (2 spaces for class methods)
- Works with all inheritance patterns (single-level and multi-level)
- Inserts methods after existing methods or fields

**Example**:
```plat
// Before (Parent class with virtual methods)
class Animal {
  let name: String;

  pub virtual fn make_sound(self) -> String {
    return "Generic sound";
  }

  pub virtual fn move(self) -> String {
    return "The animal moves";
  }
}

// Child class missing implementations
class Dog extends Animal {
  let breed: String;

  fn init(self, name: String, breed: String) {
    self.name = name;
    self.breed = breed;
  }

  // Missing: make_sound() and move()
  // Click on class name to see both code actions
}

// After invoking "Implement 'make_sound' (from parent class)"
class Dog extends Animal {
  let breed: String;

  fn init(self, name: String, breed: String) {
    self.name = name;
    self.breed = breed;
  }

  pub override fn make_sound(self) -> String {
    // TODO: Implement override
    return "";
  }
}

// After also invoking "Implement 'move' (from parent class)"
class Dog extends Animal {
  let breed: String;

  fn init(self, name: String, breed: String) {
    self.name = name;
    self.breed = breed;
  }

  pub override fn make_sound(self) -> String {
    // TODO: Implement override
    return "";
  }

  pub override fn move(self) -> String {
    // TODO: Implement override
    return "";
  }
}
```

**What Gets Generated**:
- **Visibility**: Preserves `pub` from parent if applicable
- **override keyword**: Always added for virtual method implementations
- **Parameters**: Full parameter list with names and types
- **Return type**: Correct return type from parent signature
- **Default return values**:
  - Numeric types → `0` or `0.0`
  - Bool → `false`
  - String → `""`
  - Collections → `[]`, `Dict::new()`, `Set::new()`
  - Custom types → `TypeName::new()`
  - Option → `Option::None`

**Known Limitations**:
- Single-file only (parent class must be in same file)
- No cross-module inheritance support yet
- Doesn't handle generic type parameters in method signatures
- Future enhancements:
  - Cross-module parent class lookups
  - Super call generation (call parent implementation)
  - Bulk "Implement all missing methods" action
  - Smart default implementations based on method name patterns

**Tier 2 Progress: 5/10** 🚀
- ✅ Organize imports (COMPLETED)
- ✅ Extract variable (COMPLETED)
- ✅ Generate getter/setter methods (COMPLETED)
- ✅ Inline variable (COMPLETED)
- ✅ Implement missing methods (COMPLETED)
- Auto-import missing symbols (TODO)
- Extract function (TODO)
- Rename symbol (TODO)
- Wrap in Option/Result (TODO)
- Add parallel iteration with chunk() (TODO)

---

**Last Updated**: 2025-10-18
**Status**: Phase 1-12 Complete, **Tier 1 Code Actions COMPLETE (8/8)** ✅, **Tier 2 Progress: 5/10** 🚀, Phase 13+ Planned
