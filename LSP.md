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

#### Known Limitations
- Types don't have spans in current AST, so type names aren't highlighted
- Parameters aren't highlighted separately from variables
- Comments aren't exposed in AST, so they rely on TextMate grammar
- Operators aren't highlighted separately from code
- Future: Enhance AST to track spans for all syntax elements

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

#### Known Limitations
- Single-file only (no cross-module navigation yet)
- No local variable tracking (only top-level symbols)
- No parameter tracking
- Method calls don't resolve to class methods yet
- Requires manual tracking of context (e.g., which class a method belongs to)

#### Future Enhancements
- Cross-module symbol resolution
- Local variable and parameter tracking
- Type-aware method resolution
- Support for import paths
- Workspace-wide symbol search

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

#### Known Limitations
- No local variable type inference (only top-level symbols)
- No parameter type information on hover
- No documentation comments yet (language feature needed)
- Single-file only (no cross-module hover)

#### Testing
To test hover functionality:

1. **Build the LSP server**:
   ```bash
   cargo build -p plat-lsp
   ```

2. **Launch VS Code Extension Development Host** (F5)

3. **Open test file**:
   - Open `test_hover.plat` in the extension host window
   - Hover over function names (e.g., `calculate_sum`)
   - Hover over class names (e.g., `Animal`, `Dog`)
   - Hover over method names (e.g., `make_sound`)
   - Hover over enum names and variants (e.g., `Result::Ok`)

4. **Expected behavior**:
   - Hover popup appears with formatted signature
   - Syntax highlighting in code blocks
   - Clear type information
   - Visibility modifiers displayed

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

#### Example Behavior
```plat
// Type 'f' → Shows: fn, for, false
// Type 'let list: List<Int32> = [1, 2, 3]; list.' → Shows: push, pop, get, length, is_empty, chunk
// Type 'Result::' → Shows: Ok, Err (enum variants)
// Type 'cal' → Shows: calculate_sum (function from current file)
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

4. **Expected behavior**:
   - Completion popup appears automatically
   - Appropriate suggestions based on context
   - Icons indicating item kind (function, class, keyword, etc.)
   - Detail text showing signatures

#### Known Limitations
- Single-file only (no cross-module completions yet)
- No local variable completions (only top-level symbols)
- No type-aware method completions (shows all methods, not filtered by type)
- No snippet expansions (e.g., `fn` → full function template)
- No documentation strings (language doesn't have doc comments yet)

#### Future Enhancements
- Cross-module symbol completion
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

4. **Expected behavior**:
   - Signature popup appears when typing `(`
   - Current parameter is highlighted
   - Signature updates when typing `,`
   - Parameter types and return type are shown
   - Works with methods and nested calls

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
- Single-file only (no cross-module function lookups)
- Simple parameter extraction (doesn't handle all edge cases)
- No documentation strings (language doesn't support doc comments yet)
- No overload support (Plat doesn't have function overloading)

#### Future Enhancements
- Cross-module function signature lookup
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

#### What Works
- Right-click on `let` or `var` keyword → See "Refactor" options
- Quick fixes appear in lightbulb menu
- Actions convert between let/var automatically
- Works in functions, methods, classes, test blocks
- Preserves variable name and type annotations
- Single-click application of refactorings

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

#### Known Limitations
- Only supports let/var conversions (no other refactorings yet)
- Doesn't check if variable is actually mutated
- Single-file only (no cross-module refactorings)

#### Implementation Priority

**Tier 1: High Impact** (Implement first - frequent use, clear value)
1. **Auto-import missing symbols** - Automatically add `use` statements
2. **Extract variable** - Extract complex expressions into named variables
3. **Extract function** - Extract code blocks into reusable functions
4. **Generate missing match arms** - Auto-complete exhaustive pattern matching
5. **Add missing return statement** - Fix common compilation errors
6. **Wrap in Option/Result** - Handle nullable/fallible values safely
7. **Rename symbol** - Workspace-wide symbol renaming
8. **Generate getter/setter** - Quick property access boilerplate

**Tier 2: Medium Impact** (Implement second - useful, good ROI)
1. **Add missing `pub` keyword** - Fix visibility errors quickly
2. **Fix type mismatch with cast()** - Suggest appropriate type conversions
3. **Convert to string interpolation** - Modernize string concatenation
4. **Add parallel iteration** - Convert to `list.chunk()` pattern
5. **Generate test scaffolding** - Create test templates quickly
6. **Implement missing methods** - Generate interface implementation stubs
7. **Remove unused imports** - Clean up code automatically
8. **Organize imports** - Sort and group use statements
9. **Inline variable/function** - Simplify code when appropriate
10. **Generate constructor** - Create `init()` with all fields

**Tier 3: Lower Impact** (Nice to have - less frequent use)
1. **Convert List ↔ Set ↔ Dict** - Collection type conversions
2. **Add explicit type annotations** - Make implicit types explicit
3. **Generate builder pattern** - Create fluent builder classes
4. **Move method to superclass** - Pull up method for inheritance
5. **Convert match ↔ if-let** - Pattern matching style conversion
6. **Add Mutex/Semaphore** - Concurrent access protection
7. **Generate benchmark** - Create performance test templates
8. **Convert to named arguments** - Add parameter names to calls
9. **Add default parameter values** - Specify defaults in signatures
10. **Replace magic numbers** - Extract to named constants

**Tier 4: Advanced** (Complex, lower frequency)
1. **Move function to class** - Convert standalone to method
2. **Convert to concurrent/spawn** - Add concurrency wrappers
3. **Generate doc comments** - Documentation templates
4. **Split long function** - Suggest extraction points
5. **Add bounds/null/error checking** - Safety enhancements
6. **Batch operations** - Combine repeated calls
7. **Cache repeated calculations** - Performance optimizations
8. **Combine similar if branches** - Reduce duplication
9. **Convert nested if to guards** - Improve readability
10. **Override parent method** - Generate override with super call

**Implementation Notes**:
- Tier 1 actions provide immediate developer value and should be prioritized
- Each tier requires progressively more complex analysis and AST manipulation
- Start with single-file actions, then add cross-module support
- Consider implementing quick fixes (errors) before refactorings (improvements)
- Actions that generate code are generally easier than those that restructure

#### Future Code Actions

**Quick Fixes** (Fix common compiler errors):
- **Add missing `pub` keyword** - Make private symbols public
- **Add missing return statement** - Insert return with default value
- **Fix type mismatch** - Suggest cast() with appropriate types
- **Add missing field initialization** - Complete constructor init
- **Fix incorrect visibility** - Change pub/private based on usage
- **Add missing enum variant** - Suggest match arm for uncovered variant
- **Implement all match arms** - Generate exhaustive match for enum
- **Remove unreachable code** - Delete code after return/panic

**Refactoring Actions** (Restructure code):
- **Extract variable** - Extract expression into named variable
- **Extract function** - Extract selection into new function
- **Extract method** - Extract code into class method
- **Inline variable** - Replace variable with its value
- **Inline function** - Replace function call with body
- **Rename symbol** - Rename across all files in workspace
- **Move function to class** - Convert function to method
- **Move method to superclass** - Pull up method for reuse
- **Convert to static method** - Remove self parameter
- **Introduce parameter** - Extract value to function parameter

**Code Generation** (Generate boilerplate):
- **Generate getter method** - Create accessor for field
- **Generate setter method** - Create mutator for field
- **Generate constructor** - Create init() with all fields
- **Generate builder pattern** - Create fluent builder class
- **Generate test function** - Create test scaffolding
- **Generate benchmark** - Create bench scaffolding
- **Implement missing methods** - Generate stubs for interface
- **Override parent method** - Generate override with super call

**Import/Module Actions**:
- **Auto-import symbol** - Add use statement for undefined symbol
- **Remove unused imports** - Clean up unused use statements
- **Organize imports** - Sort and group use statements
- **Convert to absolute import** - Change relative to absolute path
- **Convert to relative import** - Change absolute to relative path
- **Add module declaration** - Create mod statement for file

**Type Conversion Actions**:
- **Convert List to Set** - Deduplicate collection
- **Convert Set to List** - Add ordering to collection
- **Convert Dict to pairs** - Convert to List of tuples
- **Add explicit type annotation** - Infer and add type
- **Remove redundant type** - Remove when type is obvious
- **Wrap in Option** - Handle potential None value
- **Wrap in Result** - Handle potential error
- **Unwrap Option** - Add pattern match for Some/None
- **Unwrap Result** - Add pattern match for Ok/Err
- **Add `?` operator** - Propagate Result/Option error

**Plat-Specific Actions**:
- **Convert to concurrent function** - Wrap in concurrent {}
- **Spawn in new thread** - Wrap selection in spawn {}
- **Add parallel iteration** - Convert to list.chunk() pattern
- **Add Mutex synchronization** - Wrap shared state in Mutex
- **Add Semaphore** - Limit concurrent access
- **Convert to string interpolation** - Change concatenation to ${...}
- **Convert to named arguments** - Add parameter names to call
- **Add default parameter** - Specify default value in signature
- **Convert match to if-let** - Simplify single-variant match
- **Convert if-let to match** - Make pattern matching explicit

**Code Quality Actions**:
- **Remove unused variable** - Delete or prefix with _
- **Make variable immutable** - Change var to let when possible
- **Simplify boolean expression** - Reduce complex conditions
- **Convert if-else to match** - Use pattern matching
- **Convert nested if to guard clauses** - Improve readability
- **Split long function** - Suggest extraction points
- **Combine similar if branches** - Reduce duplication
- **Replace magic number** - Extract to named constant

**Documentation Actions**:
- **Generate doc comment** - Add /// documentation template
- **Add parameter documentation** - Document all params
- **Add return documentation** - Explain return value
- **Add example usage** - Generate example in doc comment
- **Add error documentation** - Document error conditions

**Testing Actions**:
- **Generate test from function** - Create test_function_name
- **Generate test cases** - Create tests for edge cases
- **Add assertion** - Insert common assertion patterns
- **Mock method call** - Generate test double
- **Add benchmark** - Create performance test

**Performance Actions**:
- **Cache repeated calculation** - Extract to variable
- **Convert to lazy evaluation** - Defer computation
- **Add parallel map** - Use chunk() for data parallelism
- **Batch operations** - Combine repeated calls
- **Use move semantics** - Avoid unnecessary copies

**Safety Actions**:
- **Add bounds check** - Verify array/list access
- **Add null check** - Handle Option safely
- **Add error handling** - Wrap in Result
- **Add mutex lock** - Protect concurrent access
- **Add atomic operation** - Use Atomic types

---

### 🚧 Phase 13: Multi-Editor Support (TODO)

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

### 🚧 Phase 13: Advanced Features (FUTURE)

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

---

**Last Updated**: 2025-10-18
**Status**: Phase 1-12 Complete, Phase 13+ Planned
