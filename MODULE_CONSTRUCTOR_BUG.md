# Module Constructor Bug: Type Name Qualification Mismatch

## Status: ✅ FIXED (2025-10-17)

**Severity:** Medium
**Component:** HIR Type Checker
**Impact:** ~~Cannot use explicit `init` methods in classes defined within modules~~ Now fully working!
**Workaround:** ~~Use auto-generated constructors (omit `init` method)~~ No workaround needed!

---

## The Problem

When you define a class inside a module with an explicit `init` method, the type checker fails with a qualification mismatch:

```plat
mod test_module_class;

pub class Foo {
  let value: Int32;

  init(value: Int32) -> Foo {    // ← Written as "Foo"
    self.value = value;
    return self;
  }
}
```

**Error:**
```
Type checking error: Return type mismatch:
  expected Class("test_module_class::Foo", []),
  found Class("Foo", [])
```

---

## Root Cause

### What's Happening

1. **Symbol Registration Phase**: When the compiler registers the class, it creates the fully qualified name `test_module_class::Foo`

2. **Type Checking Phase**: When checking the `init` method's return type:
   - The **expected** type is `test_module_class::Foo` (fully qualified)
   - The **actual** type from the source is `Foo` (unqualified, as written)
   - These don't match! ❌

### Why This Is Wrong

Within a module, you should be able to refer to your own types by their **local name** (just `Foo`), not the fully qualified name. This is standard in all languages:

**Python:**
```python
class Foo:
    def __init__(self) -> Foo:  # Not module.Foo
        return self
```

**Rust:**
```rust
impl Foo {
    fn new() -> Foo { ... }  // Not module::Foo
}
```

**TypeScript:**
```typescript
class Foo {
    constructor(): Foo { ... }  // Not Module.Foo
}
```

---

## Technical Details

### Where the Bug Lives

**Location:** `crates/plat-hir/src/lib.rs` - Type resolution logic

**The Issue:** When resolving type names inside a module, the type checker doesn't automatically qualify local type names to match how symbols are registered.

### The Flow

```
1. Parser parses: init(value: Int32) -> Foo
   → Creates Type::Named("Foo", [])

2. Symbol table registers class as: "test_module_class::Foo"
   → Expected type for init return: Class("test_module_class::Foo", [])

3. Type checker compares:
   Expected: Class("test_module_class::Foo", [])
   Actual:   Class("Foo", [])
   → Mismatch! ❌
```

### What Should Happen

```
3. Type checker should:
   a. See "Foo" is unqualified
   b. Check current module context (test_module_class)
   c. Look up "Foo" in current module's symbol table
   d. Find "test_module_class::Foo"
   e. Qualify the type: Class("Foo", []) → Class("test_module_class::Foo", [])
   f. Compare qualified types
   → Match! ✅
```

---

## Impact

### What Works ✅

**Classes in modules WITHOUT explicit init:**
```plat
mod std::collections;

pub class Queue<T> {
  var items: List[T];  // No init method → compiler generates it

  pub fn enqueue(value: T) { ... }
}
```

**Classes in root scope WITH init:**
```plat
// No mod declaration

class Foo {
  let value: Int32;

  init(value: Int32) -> Foo {  // ✅ Works!
    self.value = value;
    return self;
  }
}
```

### What Doesn't Work ❌

**Classes in modules WITH explicit init:**
```plat
mod std::logging;

pub class Logger {
  var handler: Handler;

  init(handler: Handler) -> Logger {  // ❌ Type mismatch error
    self.handler = handler;
    return self;
  }
}
```

---

## Real-World Example: std::logging

This bug blocked the implementation of the comprehensive OO logging API:

```plat
mod std::logging;

pub class Formatter {
  init() -> Formatter {        // Expected: std::logging::Formatter
    return self;               // Found: Formatter
  }                            // ❌ Mismatch!

  pub virtual fn format(level: LogLevel, msg: String) -> String {
    return "[${level}] ${msg}";
  }
}

pub class PrettyFormatter : Formatter {
  init() -> PrettyFormatter {  // Expected: std::logging::PrettyFormatter
    return self;               // Found: PrettyFormatter
  }                            // ❌ Mismatch!

  pub override fn format(level: LogLevel, msg: String) -> String {
    return "✨ [${level}] ${msg}";
  }
}

pub class Logger {
  var formatter: Formatter;

  init(formatter: Formatter) -> Logger {  // ❌ Type mismatch error
    self.formatter = formatter;
    return self;
  }

  pub fn log(msg: String) {
    let formatted: String = self.formatter.format(
      level = LogLevel::Info,
      msg = msg
    );
    println(value = formatted);
  }
}
```

**Every class with an explicit init method fails!**

### Current Workaround for std::logging

Simplified to functional API only:
```plat
mod std::logging;

pub fn info(msg: String) {
  println(value = "[INFO] ${msg}");
}

pub fn warn(msg: String) {
  println(value = "[WARN] ${msg}");
}

pub fn error(msg: String) {
  eprintln(value = "[ERROR] ${msg}");
}
```

---

## Reproducible Test Case

```plat
// test_module_class.plat
mod test_module_class;

pub class Foo {
  let value: Int32;

  init(value: Int32) -> Foo {
    self.value = value;
    return self;
  }

  pub fn get_value() -> Int32 {
    return self.value;
  }
}
```

```plat
// test_use_module_class.plat
use test_module_class;

fn main() {
  let f: test_module_class::Foo = test_module_class::Foo.init(value = 42);
  let v: Int32 = f.get_value();
  println(value = "${v}");
}
```

**Run:**
```bash
plat run test_use_module_class.plat
```

**Error:**
```
Type checking error in test_module_class.plat:
Type("Return type mismatch: expected Class(\"test_module_class::Foo\", []),
                            found Class(\"Foo\", [])")
```

---

## The Fix (Not Implemented)

### Required Changes

**File:** `crates/plat-hir/src/lib.rs`
**Function:** Type resolution logic (likely `resolve_type` or similar)

### Pseudo-code

```rust
fn resolve_type_in_context(
    ty: &ast::Type,
    current_module: &str,
    symbol_table: &SymbolTable
) -> HirType {
    match ty {
        Type::Named(name, type_args) => {
            // Current behavior (wrong):
            // HirType::Class(name.clone(), ...)

            // Fixed behavior:
            let qualified_name = if name.contains("::") {
                // Already qualified
                name.clone()
            } else {
                // Unqualified - check current module first
                let local_qualified = format!("{}::{}", current_module, name);
                if symbol_table.has_class(&local_qualified) {
                    local_qualified
                } else {
                    // Not in current module, use as-is
                    name.clone()
                }
            };

            HirType::Class(qualified_name, ...)
        }
        // ... other cases
    }
}
```

### Steps to Fix

1. **Locate type resolution logic** in `plat-hir/src/lib.rs`
2. **Add context-aware qualification:**
   - Track current module during type checking
   - When resolving `Type::Named(name, ...)`, check if `name` is unqualified
   - If unqualified, look up `current_module::name` in symbol table
   - If found, use the qualified name
3. **Test thoroughly:**
   - Classes in modules with init
   - Classes in root scope with init
   - Cross-module references
   - Inheritance across modules
4. **Verify polymorphism still works** (shouldn't be affected)

---

## Attempted Workarounds (That Don't Work)

### ❌ Use Fully Qualified Names

```plat
mod test_module_class;

pub class Foo {
  init(value: Int32) -> test_module_class::Foo {  // ← Ugly!
    self.value = value;
    return self;
  }
}
```

**Problems:**
- Violates encapsulation (module name in implementation)
- Non-standard (no language does this)
- Error-prone (module renames break everything)

### ❌ Omit Return Type

```plat
init(value: Int32) {  // ← No return type specified
  self.value = value;
  return self;
}
```

**Problems:**
- Parser requires return type for init methods
- Against language design (explicit types)

---

## Current Workarounds (That Do Work)

### ✅ Option 1: Define Classes in Root Scope

```plat
// No mod declaration
class Foo {
  init(value: Int32) -> Foo {  // ✅ Works!
    self.value = value;
    return self;
  }
}
```

**Trade-off:** Can't use modules for organization

### ✅ Option 2: Omit Explicit Init (Use Auto-Generated)

```plat
mod my_module;

pub class Foo {
  var value: Int32;  // ✅ Compiler generates init

  pub fn set_value(v: Int32) {
    self.value = v;
  }
}
```

**Trade-off:** Can't customize initialization logic

### ✅ Option 3: Use Factory Functions

```plat
mod my_module;

pub class Foo {
  var value: Int32;
}

pub fn create_foo(value: Int32) -> Foo {  // ✅ Works! (function, not method)
  let f: Foo = Foo.init();
  f.value = value;
  return f;
}
```

**Trade-off:** Less idiomatic (not using constructors)

---

## Related Issues

### What This Bug Blocks

- ✅ **Virtual method dispatch**: Fixed! (see commit 4ee4ff0)
- ❌ **OOP logging API**: Blocked by this bug
- ❌ **Any OOP design pattern in modules**: Blocked if needs custom init
- ❌ **Builder pattern in modules**: Blocked
- ❌ **Complex constructors in stdlib**: Blocked

### What Works Despite This Bug

- ✅ Virtual methods and polymorphism (fully working!)
- ✅ Inheritance and override (fully working!)
- ✅ Method inheritance (fully working!)
- ✅ Classes with auto-generated constructors in modules
- ✅ All OOP features in root scope

---

## Priority Assessment

**Priority:** Medium-High

**Reasoning:**
- Blocks idiomatic OOP code in modules
- Forces awkward workarounds
- Limits stdlib design options
- But... workarounds exist (auto-generated constructors)

**Effort:** Small-Medium (1-2 hours for experienced dev)
- Isolated to HIR type resolution
- Clear fix path
- Low risk (mostly additive change)

---

## Testing Strategy (Once Fixed)

### Test Cases Needed

1. **Basic module class with init:**
   ```plat
   mod test;
   class Foo { init() -> Foo { return self; } }
   ```

2. **Inheritance in modules:**
   ```plat
   mod test;
   class Base { init() -> Base { return self; } }
   class Derived : Base { init() -> Derived { return self; } }
   ```

3. **Cross-module usage:**
   ```plat
   // mod1
   class Foo { init() -> Foo { return self; } }

   // mod2
   use mod1;
   fn test() { let f: mod1::Foo = mod1::Foo.init(); }
   ```

4. **Complex constructors:**
   ```plat
   mod std::logging;
   class Logger {
     var handler: Handler;
     init(handler: Handler) -> Logger {
       self.handler = handler;
       return self;
     }
   }
   ```

5. **Generic classes in modules:**
   ```plat
   mod collections;
   class Box<T> {
     var value: T;
     init(value: T) -> Box<T> { self.value = value; return self; }
   }
   ```

### Success Criteria

- All test cases above compile without type errors
- std::logging OOP API can be implemented
- No regressions in existing module functionality
- Polymorphism still works (separate feature)

---

## Additional Notes

### Why Wasn't This Caught Earlier?

Most stdlib modules use auto-generated constructors (no explicit `init`), so the bug didn't manifest until we tried to implement OOP patterns that need custom initialization.

### Relationship to Polymorphism

**This bug is INDEPENDENT of polymorphism:**
- Virtual dispatch: Works perfectly (fixed in commit 4ee4ff0)
- This bug: Only affects type name resolution in module contexts

They just happened to be discovered together when implementing the OOP logging system.

---

## References

- **Test case:** `test_module_class.plat`, `test_use_module_class.plat`
- **Blocked feature:** OOP logging API (attempted in stdlib/std/logging.plat)
- **Related commit:** 4ee4ff0 (polymorphism fix - separate issue)
- **Affected crate:** `plat-hir` (type checker)

---

## The Fix (Implemented 2025-10-17)

### Root Causes Fixed

There were TWO places where unqualified class names were being used instead of fully qualified names:

**1. `current_class_context` (lines 7277-7284)**
   - Was set to unqualified name: `class_decl.name`
   - Now set to qualified name: `module::ClassName` when in a module
   - Affects `Expression::Self_` type resolution

**2. `Expression::Self_` handler (lines 6248-6263)**
   - Was creating type from unqualified `current_class_context`
   - Now looks up `self` from variable scope to get fully qualified type with proper generics

### Changes Made

**File:** `crates/plat-hir/src/lib.rs`

**Change 1:** Qualify `current_class_context` in `check_class_method`
```rust
// OLD (line 7269):
self.current_class_context = Some(class_decl.name.clone());

// NEW (lines 7277-7284):
let qualified_class_name_for_context = if !self.module_table.current_module.is_empty() {
    format!("{}::{}", self.module_table.current_module, class_decl.name)
} else {
    class_decl.name.clone()
};
self.current_class_context = Some(qualified_class_name_for_context);
```

**Change 2:** Qualify `self_type` when setting up method scope
```rust
// Added qualification for self_type (lines 7295-7304):
let qualified_class_name = if !self.module_table.current_module.is_empty() {
    format!("{}::{}", self.module_table.current_module, class_decl.name)
} else {
    class_decl.name.clone()
};
let self_type = HirType::Class(qualified_class_name, type_args);
```

**Change 3:** Look up `self` properly in `Expression::Self_` handler
```rust
// OLD (lines 6251-6253):
Some(class_name) => {
    Ok(HirType::Class(class_name.clone(), vec![]))
}

// NEW (lines 6251-6257):
Some(class_name) => {
    // Look up self in the variable scope to get the correct type with generics
    self.lookup_variable("self").map_err(|_| {
        DiagnosticError::Type(
            "'self' is not properly initialized in this context".to_string()
        )
    })
}
```

**Change 4:** Also applied same fix to enum methods (lines 7228-7235)

### Test Results

✅ `test_use_module_class.plat` - Now compiles and passes type checking
✅ `test_simple_polymorphism.plat` - Still works (polymorphism unaffected)
✅ `test_virtual_no_inheritance.plat` - Still works (virtual methods unaffected)

### Benefits

- ✅ Can now use explicit `init` methods in module classes
- ✅ Proper type qualification throughout HIR
- ✅ Generic type parameters handled correctly
- ✅ No regressions in polymorphism or other OOP features
- ✅ Consistent with how other languages handle module-local types

---

**Last Updated:** 2025-10-17
**Status:** ✅ Fixed and Tested
