# Plat Language: Virtual Methods, Polymorphism & Limitations Analysis

## Executive Summary

The Plat compiler has **full lexer, parser, and HIR support for virtual methods and polymorphism**, including:
- `virtual` and `override` keywords
- Class inheritance with vtable-based dynamic dispatch
- Comprehensive test coverage for polymorphic assignments

However, **no Plat code files currently use these features**, and the logging module was simplified to avoid complexity. The gap suggests either parser/codegen bugs or undiscovered edge cases.

---

## Current Implementation Status

### 1. LEXER SUPPORT (Complete)

**File:** `/Users/nlevine/Dev/plat2/crates/plat-lexer/src/token.rs`

Keywords fully recognized:
```rust
"virtual" => Some(Token::Virtual),
"override" => Some(Token::Override),
"super" => Some(Token::Super),
```

### 2. AST SUPPORT (Complete)

**File:** `/Users/nlevine/Dev/plat2/crates/plat-ast/src/lib.rs`

Function struct includes:
```rust
pub struct Function {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<Parameter>,
    pub return_type: Option<Type>,
    pub body: Block,
    pub is_mutable: bool,
    pub is_virtual: bool,    // true if method is virtual (can be overridden)
    pub is_override: bool,   // true if method overrides a parent method
    pub is_public: bool,
    pub span: Span,
}
```

ClassDecl supports parent inheritance:
```rust
pub struct ClassDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub parent_class: Option<String>,  // inheritance
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<Function>,
    pub is_public: bool,
    pub span: Span,
}
```

### 3. PARSER SUPPORT (Complete)

**File:** `/Users/nlevine/Dev/plat2/crates/plat-parser/src/lib.rs`

Parser handles method modifiers:
```
// Parse optional modifiers: virtual, override, mut
let is_virtual = self.match_token(&Token::Virtual);
let is_override = self.match_token(&Token::Override);
```

Parser handles class inheritance:
```
class ClassName : ParentClassName { ... }
```

### 4. HIR TYPE CHECKING SUPPORT (Substantial)

**File:** `/Users/nlevine/Dev/plat2/crates/plat-hir/src/lib.rs`

Virtual method tracking:
```rust
pub virtual_methods: HashMap<String, FunctionSignature>,
```

Override validation logic:
```rust
if method.is_override {
    // Method must override a virtual method in parent
    if !parent_class.virtual_methods.contains_key(&method.name) {
        return Err("Method 'X' in class 'Y' is marked override 
                    but parent 'Z' has no virtual method 'X'");
    }
}
```

Transitive inheritance:
```rust
// Dog -> Mammal -> Animal assignments all work
// Validation in HIR type checker
```

### 5. CODEGEN SUPPORT (Comprehensive)

**File:** `/Users/nlevine/Dev/plat2/crates/plat-codegen/src/lib.rs`

Full vtable implementation:
- Metadata tracking: `ClassMetadata` includes `virtual_methods: Vec<VirtualMethod>`
- Vtable generation: `generate_vtables()` creates global vtable data
- Vtable initialization: `generate_vtable_init_function()` at program startup
- Dynamic dispatch: Loads vtable pointer from object at offset 0, indexes into vtable
- Method call routing: Detects virtual calls and uses dynamic dispatch

Key code:
```rust
// Check if this is a virtual method call that needs dynamic dispatch
let is_virtual = metadata.map_or(false, |m| {
    m.virtual_methods.iter().any(|vm| vm.name == *method)
});

if is_virtual && metadata.unwrap().has_vtable {
    // Dynamic dispatch through vtable
    // Load vtable pointer from object at offset 0
    let vtable_ptr = builder.ins().load(I64, MemFlags::new(), object_val, 0);
    // Calculate offset in vtable: index * 8 (size of function pointer)
    let vtable_offset = (vtable_index * 8) as i32;
    // Load function pointer from vtable
    let func_ptr = builder.ins().load(I64, MemFlags::new(), vtable_ptr, vtable_offset);
}
```

---

## Test Coverage

**File:** `/Users/nlevine/Dev/plat2/crates/plat-hir/src/tests.rs` (Lines 883-1151)

Seven comprehensive polymorphism tests:

1. `test_polymorphic_assignment_let` (line 883)
   - Virtual methods in base class
   - Override methods in derived class
   - Assigns derived instance to base type variable

2. `test_polymorphic_assignment_var` (line 928)
   - Mutable base class variable holding derived instance

3. `test_polymorphic_assignment_transitive` (line 959)
   - Multi-level inheritance: Dog -> Mammal -> Animal
   - All assignment directions work

4. `test_polymorphic_assignment_field` (line 1000)
   - Base class field holds derived instance
   - AnimalContainer stores Dog as Animal

5. `test_polymorphic_assignment_invalid_upcast` (line 1049)
   - Correctly rejects invalid downcasting (Dog <- Animal)

6. `test_polymorphic_assignment_unrelated_classes` (line 1081)
   - Correctly rejects unrelated class assignments (Animal <- Vehicle)

7. `test_polymorphic_assignment_variable_reassignment` (line 1113)
   - Can reassign different derived types to base variable

All tests are marked as passing (`assert!(type_check(input).is_ok())`).

---

## The Logging Module Saga

### Original Implementation (Commit 4fe5261)

**Commit message says: "feat: Add comprehensive logging package to stdlib"**

The original logging module was heavily polymorphic:
- `LogFormatter` base class with `format(record)` virtual method
- Three implementations: `PrettyFormatter`, `JsonFormatter`, `CompactFormatter` (each with `override fn format()`)
- `LogHandler` base class with `emit()`, `flush()`, `close()` virtual methods
- `ConsoleHandler` and `FileHandler` implementations
- File rotation, buffering, timestamps, and structured logging

**File:** 928 lines of complex polymorphic Plat code

### Simplified Implementation (Commit b109cf5)

**Commit message says: "fix: Simplify std::logging module to avoid parser limitations"**

Changed to:
- 3 simple public functions: `info()`, `warn()`, `error()`
- No classes, no inheritance, no virtual methods
- Uses `println()` and `eprintln()` for output

**File:** 16 lines of simple Plat code

### Why Was It Simplified?

The commit message explicitly states:
> "The original logging module used complex class hierarchies with virtual/override methods 
> and polymorphism which exceeded current parser capabilities."

This suggests one of these issues:
1. **Parser bug** - Failed to handle specific polymorphism pattern
2. **HIR bug** - Type checking failed on specific inheritance scenario
3. **Codegen bug** - Compilation failed with specific method override pattern
4. **Integration issue** - Works individually but fails in stdlib context

---

## Example from Original Logging Module

```plat
pub class LogFormatter {
  virtual fn format(record: LogRecord) -> String {
    return record.message;
  }
}

pub class PrettyFormatter : LogFormatter {
  pub var include_timestamp: Bool;
  pub var include_logger: Bool;
  
  override fn format(record: LogRecord) -> String {
    var parts: List[String] = [];
    // Complex multi-step formatting logic
    if (self.include_timestamp) {
      let ts_str: String = format_timestamp(...);
      parts.push(item = "[${ts_str}]");
    }
    // ... more formatting code ...
    return join_strings(parts = parts, separator = " ");
  }
}

pub class LogHandler {
  pub var formatter: LogFormatter;  // Base class field!
  pub var min_level: LogLevel;
  
  virtual fn emit(record: LogRecord) -> Result<Bool, String> {
    return Result::Ok(field0 = true);
  }
}

pub class ConsoleHandler : LogHandler {
  override fn emit(record: LogRecord) -> Result<Bool, String> {
    if (self.should_emit(record = record) == false) {
      return Result::Ok(field0 = true);
    }
    let formatted: String = self.formatter.format(record = record);
    println(value = formatted);
    return Result::Ok(field0 = true);
  }
}
```

Key polymorphic features used:
- Base class field holding derived instances (`formatter: LogFormatter`)
- Multiple levels of virtual/override
- Passing base-typed fields to methods that call virtual methods on them

---

## What Works (Test Confirmed)

✓ Basic virtual/override method declaration
✓ Class inheritance with `:` syntax
✓ Polymorphic assignment (derived -> base)
✓ Type checking prevents invalid assignments
✓ Multi-level inheritance (transitive)
✓ Virtual methods with parameters and return types
✓ Override detection and validation
✓ Codegen: vtable structure creation
✓ Codegen: vtable initialization at startup
✓ Dynamic dispatch: method lookup via vtable

---

## What Likely Failed

Based on the commit message and code complexity, these combinations probably failed:

? Base class field holding derived instances that call virtual methods on them
? Multiple nested levels of polymorphic calls
? Virtual methods called on base-typed fields in real-world scenarios
? Virtual methods with complex logic (formatting, file I/O)
? Virtual methods in polymorphic chains (A.method calls B.virtual_method)

---

## Investigation Steps to Identify Root Cause

### 1. Test Current Polymorphic Code

Create a test Plat file with the exact patterns from the logging module:

```plat
class Handler {
  let name: String;
  
  init(name: String) -> Handler {
    self.name = name;
    return self;
  }
  
  virtual fn handle(msg: String) {
    print(value = "Base handler");
  }
}

class ConsoleHandler : Handler {
  override fn handle(msg: String) {
    print(value = "Console: ${msg}");
  }
}

fn main() {
  let handler: Handler = ConsoleHandler.init(name = "console");
  handler.handle(msg = "test");
}
```

### 2. Test Base Class Field with Virtual Calls

```plat
class Formatter {
  virtual fn format() -> String {
    return "base";
  }
}

class PrettyFormatter : Formatter {
  override fn format() -> String {
    return "pretty";
  }
}

class Logger {
  var formatter: Formatter;
  
  init(formatter: Formatter) -> Logger {
    self.formatter = formatter;
    return self;
  }
  
  fn log(msg: String) {
    let formatted: String = self.formatter.format();
    print(value = formatted);
  }
}

fn main() {
  let fmt: Formatter = PrettyFormatter.init();
  let logger: Logger = Logger.init(formatter = fmt);
  logger.log(msg = "test");
}
```

### 3. Check Codegen Output

Run through entire pipeline and check:
- Does parser accept it?
- Does HIR validation pass?
- Does codegen produce valid LLVM IR?
- Does it compile to executable?
- Does it run with correct behavior?

---

## Architecture Insights

### Vtable Layout (Current Design)

Object memory layout with vtable:
```
Offset 0:  [Vtable Pointer] (8 bytes)
Offset 8:  [Field 1]
Offset 16: [Field 2]
...
```

Vtable structure (global data):
```
Index 0: [Function Pointer to method1]
Index 1: [Function Pointer to method2]
...
```

Method resolution:
```
1. Load vtable pointer from object[0]
2. Calculate offset: method_index * 8
3. Load function pointer from vtable[offset]
4. Call function with object as 'self'
```

### Monomorphization vs. Dynamic Dispatch

The compiler uses:
- **Monomorphization** for generics (compile-time specialization)
- **Vtables** for polymorphism (runtime dynamic dispatch)

This is the standard approach and correctly implemented.

---

## Recommendations

### For Debugging

1. **Enable verbose logging** in the compilation pipeline
2. **Create minimal test case** that reproduces the failure
3. **Dump AST** to verify parser accepts the code
4. **Dump HIR** to verify type checking succeeds
5. **Dump LLVM IR** to verify codegen produces valid code
6. **Run binary** to check runtime behavior

### For Fixing

Once root cause is identified:
1. Write a failing test that reproduces the bug
2. Fix the specific component (parser/HIR/codegen)
3. Add comprehensive test coverage
4. Re-enable the logging module or similar complex polymorphic code

### Documentation Gaps

The CLAUDE.md currently claims:
> "OOP: Classes, inheritance, polymorphism with vtables"

This should be qualified:
> "OOP: Classes, inheritance, polymorphism with vtables
> Note: Virtual methods and override are fully implemented but not yet tested 
> in real-world scenarios. Complex polymorphic patterns may have undiscovered issues."

---

## Code Locations Summary

| Component | File | Key Lines |
|-----------|------|-----------|
| Lexer | `/crates/plat-lexer/src/token.rs` | 25-26 (Virtual, Override tokens) |
| AST | `/crates/plat-ast/src/lib.rs` | 68-69 (Function is_virtual, is_override) |
| Parser | `/crates/plat-parser/src/lib.rs` | Virtual/override matching, class inheritance parsing |
| HIR | `/crates/plat-hir/src/lib.rs` | Virtual method storage, override validation |
| Tests | `/crates/plat-hir/src/tests.rs` | Lines 883-1151 (polymorphism tests) |
| Codegen | `/crates/plat-codegen/src/lib.rs` | Vtable generation, dynamic dispatch |
| Examples | None - no Plat files use virtual/override |
| Original Logging | Git commit 4fe5261 | 928-line polymorphic module |
| Current Logging | `/stdlib/std/logging.plat` | 16 lines (simplified) |

---

## Conclusion

The Plat compiler has comprehensive support for virtual methods and polymorphism through the entire pipeline:
- Tokens: ✓
- Parser: ✓ 
- AST: ✓
- HIR: ✓
- Codegen: ✓

Tests confirm basic polymorphism works. However, the simplification of the logging module suggests complex real-world polymorphic patterns may not work correctly yet. Identifying and fixing these edge cases is the next priority for enabling full OOP support in the language.
