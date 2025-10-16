# Polymorphism Investigation Results

**Date**: October 16, 2025
**Investigation**: Virtual methods and polymorphism runtime behavior
**Status**: ❌ **BROKEN - Runtime crashes**

---

## Executive Summary

**Finding**: Polymorphism infrastructure is **fully implemented** across the compiler pipeline but **crashes at runtime** when virtual methods are called.

**Root Causes**:
1. **Runtime vtable dispatch crashes** - Segfault when calling virtual methods
2. **Method inheritance not implemented** - Child classes don't inherit parent methods

**Impact**: Polymorphism and inheritance are **completely unusable** in real code

---

## What Works ✅

### Compile-Time
- ✅ Lexer recognizes `virtual`, `override`, `super` keywords
- ✅ Parser accepts `class Dog : Animal` inheritance syntax
- ✅ AST stores `is_virtual` and `is_override` flags
- ✅ HIR type checking validates polymorphic assignments (Dog → Animal)
- ✅ HIR prevents invalid assignments (Animal → Dog rejected)
- ✅ Codegen generates vtable structures
- ✅ Codegen generates vtable initialization functions
- ✅ Codegen generates dynamic dispatch code

### Test Evidence
All 7 HIR polymorphism tests pass:
- `test_polymorphic_assignment_let`
- `test_polymorphic_assignment_var`
- `test_polymorphic_assignment_transitive`
- `test_polymorphic_assignment_field`
- `test_polymorphic_assignment_invalid_upcast`
- `test_polymorphic_assignment_unrelated_classes`
- `test_polymorphic_assignment_variable_reassignment`

**However**: These are type-checking tests only, not runtime execution tests.

---

## What Fails ❌

### Runtime Crash

**Test**: `test_virtual_no_inheritance.plat`

```plat
class Animal {
  pub virtual fn speak() -> String {
    return "Some sound";
  }
}

class Dog : Animal {
  pub override fn speak() -> String {
    return "Woof!";
  }
}

fn main() {
  let dog: Dog = Dog.init(name = "Rex");
  let sound: String = dog.speak();  // CRASHES HERE
  println(value = sound);
}
```

**Result**:
```
✓ Compilation successful
✓ Vtables generated
✓ Program starts
✓ First println works
❌ CRASH on virtual method call
```

**Output**:
```
Test 1: Calling speak on Dog type
[GC] Boehm GC initialized
[Silent crash - no error, no output, program terminates]
```

### No Method Inheritance

**Test**: Calling parent method from child class

```plat
class Animal {
  pub fn get_name() -> String {
    return self.name;
  }
}

class Dog : Animal {
  // Dog should inherit get_name() but doesn't
}

fn main() {
  let dog: Dog = Dog.init(name = "Rex");
  dog.get_name();  // COMPILE ERROR: no method 'get_name'
}
```

**Error**:
```
Error: Class 'Dog' has no method 'get_name'
```

---

## Why the Logging Module Was Removed

### Original Implementation (Commit 4fe5261)
- **Size**: 928 lines
- **Features**:
  - `LogFormatter` base class with `virtual fn format()`
  - `PrettyFormatter`, `JsonFormatter`, `CompactFormatter` implementations
  - `LogHandler` base class with `virtual fn emit()`, `flush()`, `close()`
  - `ConsoleHandler`, `FileHandler`, `BufferedHandler`, `MultiHandler`, `NullHandler` implementations
  - Logger class with `handlers: List[LogHandler]`
- **Patterns used**:
  - Virtual methods with override
  - Base class fields holding derived instances
  - Polymorphic collections
  - Method inheritance

### Simplified Implementation (Commit b109cf5)
- **Size**: 16 lines
- **Features**: Three functions: `info()`, `warn()`, `error()`
- **Patterns used**: None, just simple functions

### Commit Message
> "The original logging module used complex class hierarchies with virtual/override methods and polymorphism which exceeded current parser capabilities."

**Analysis**: The commit message says "parser limitations" but this is **incorrect**. The parser works fine. The real issue is **runtime crashes in vtable dispatch**.

---

## Technical Analysis

### Vtable Code Generation

**Evidence from IR output**:
```
DEBUG: Created vtable 'Animal_vtable' with 1 entries
DEBUG: Generated vtable init function 'Animal_vtable_init'
DEBUG: Created vtable 'Dog_vtable' with 1 entries
DEBUG: Generated vtable init function 'Dog_vtable_init'
DEBUG: Using dynamic dispatch for virtual method 'speak' on class 'Dog'
```

**Vtable dispatch in Cranelift IR**:
```cranelift
v7 = load.i64 v1           ; Load vtable pointer from object[0]
v8 = load.i64 v7           ; Load function pointer from vtable[0]
v9 = call_indirect sig4, v8(v1)  ; Call function through vtable
```

The code generation looks correct, suggesting the bug is in:
1. Vtable initialization timing
2. Vtable pointer storage in objects
3. Memory layout/alignment issues
4. Vtable structure content

### Memory Layout

**Expected layout**:
```
Object:
  Offset 0: [Vtable Pointer] (8 bytes)
  Offset 8: [field: name]
  ...

Vtable:
  Index 0: [Function Pointer to speak]
```

**Possible issues**:
- Vtable pointer not set during object construction
- Vtable not initialized before object creation
- Wrong offset calculations
- Null pointer dereference

---

## Reproducibility

### Test Files Created
All test files are in the repository root:

1. **test_virtual_basic.plat** - Basic virtual method test
2. **test_virtual_output.plat** - With explicit println output
3. **test_virtual_no_inheritance.plat** - Demonstrates the crash
4. **test_inheritance_simple.plat** - Demonstrates missing method inheritance
5. **test_println.plat** - Confirms println works

### How to Reproduce

```bash
# This test works
./target/release/plat run test_println.plat

# This test crashes
./target/release/plat run test_virtual_no_inheritance.plat
```

---

## Comparison with Documentation Claims

### CLAUDE.md (Before Investigation)
> "OOP: Classes, inheritance, polymorphism with vtables"

**Status**: **Misleading** - Infrastructure exists but doesn't work

### POLYMORPHISM_STATUS.md (From prior analysis)
> "Production Readiness: NOT YET
> - No end-to-end testing
> - Edge cases not covered
> - Real-world patterns not verified"

**Status**: **Accurate** - This analysis was correct

### POLYMORPHISM_FINDINGS.txt (From prior analysis)
> "The problem is EDGE CASES in real-world usage patterns.
> No one has actually USED these features in Plat code yet."

**Status**: **Partially correct** - Not just edge cases; basic virtual calls crash

---

## Next Steps to Fix

### Phase 1: Debug Runtime Crash (CRITICAL)
1. Add debug logging to vtable initialization
2. Verify vtable pointers are set during object construction
3. Check vtable structure is populated correctly
4. Verify call_indirect is using correct offsets
5. Use debugger/valgrind to find crash location

### Phase 2: Implement Method Inheritance (CRITICAL)
1. When processing child class, copy parent methods
2. Handle method overriding (replace parent version)
3. Test inherited method calls
4. Test override behavior

### Phase 3: Restore Logging Module
1. After fixes, restore original logging.plat
2. Add comprehensive tests
3. Document polymorphism patterns

---

## Recommendation

**Priority**: **CRITICAL** - This blocks all OOP patterns

**Effort**: Medium (2-4 days for experienced developer)
- Debugging vtable crash: 1-2 days
- Implementing method inheritance: 1-2 days
- Testing and validation: 0.5 days

**Impact**: HIGH - Unlocks:
- Proper OOP design patterns
- Plugin systems
- Event handlers
- Comprehensive logging
- Framework development

---

## Files Updated

- `CLAUDE.md` - Updated to reflect actual status
- `test_virtual_*.plat` - Test cases for reproduction
- `POLYMORPHISM_INVESTIGATION_RESULTS.md` - This file

---

**Conclusion**: Polymorphism is **not production ready**. All infrastructure is in place but **crashes at runtime**. The original logging module removal was due to these crashes, not parser limitations.
