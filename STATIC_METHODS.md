# Static Methods Implementation Progress

## Overview
Implementation of static methods for Plat classes, allowing methods to be called on the class itself rather than on instances (e.g., `Box::create()` instead of `box.create()`).

## Syntax
```plat
class Box {
    x: int;

    // Instance method (requires self)
    fn get_x(self) -> int {
        return self.x;
    }

    // Static method (no self parameter)
    pub static fn create(x: int) -> Box {
        return Box.init(x = x);
    }
}

// Usage
let box: Box = Box::create(x = 10);  // Static call with ::
let val = box.get_x();                // Instance call with .
```

## Design Decisions
1. **Syntax**: `static` keyword before `fn` (e.g., `pub static fn method_name(...)`)
2. **Call operator**: `::` for static methods, `.` for instance methods
3. **Validation**: Static methods cannot be `virtual`, `override`, or `init`
4. **No implicit self**: Static methods have no access to instance data
5. **Visibility**: Static methods can be `pub` or private (default)

## ✅ Completed Work

### Phase 1: Lexer & AST
- **File**: `crates/plat-lexer/src/token.rs`
  - Added `Static` token to enum (line 38)
  - Added `"static"` keyword mapping (line 144)

- **File**: `crates/plat-ast/src/lib.rs`
  - Added `is_static: bool` field to `Function` struct (line 71)

### Phase 2: Parser
- **File**: `crates/plat-parser/src/lib.rs`
  - Parse `static` modifier in `parse_function()` (line 284)
  - Added `is_static` to Function initialization (line 369)
  - Added validation rules:
    - Reject `static virtual` combination (lines 296-306)
    - Reject `static override` combination (lines 308-318)
    - Reject `static init` combination (lines 320-330)
  - Updated `parse_class()` to recognize `static` methods (line 1971)

### Phase 3: HIR (Type System)
- **File**: `crates/plat-hir/src/lib.rs`
  - Added `static_methods: HashMap<String, FunctionSignature>` to `ClassInfo` (line 246)
  - Initialize `static_methods` HashMap in class collection (line 1269)
  - Separate static methods during registration (lines 1321-1325):
    - Static methods stored in `static_methods` HashMap
    - Instance methods stored in `methods` HashMap
  - Updated all 4 ClassInfo initializations:
    - Line 710: Empty class info during symbol collection
    - Line 1245: Empty class info for module loading
    - Line 1417: Full class info with methods and fields
    - Lines 7815-7826: Specialized class info for generics

### Phase 4: Code Generation
- **File**: `crates/plat-codegen/src/lib.rs`
  - Added `is_static` to specialized function creation (line 2693)

## ⏸️ Remaining Work

### 1. Parser Bug Fix (HIGH PRIORITY)
**Issue**: `pub static fn` not parsing correctly in class bodies

**Location**: `crates/plat-parser/src/lib.rs` line 1971

**Current Code**:
```rust
|| self.check(&Token::Static)
```

**Needs to be**:
```rust
|| (self.check(&Token::Static) && self.peek_next() == Some(&Token::Fn))
```

**Reason**: Without lookahead, `pub static` alone matches and fails to find expected tokens.

### 2. HIR Validation
**Task**: Validate that static methods don't use `self`

**Location**: `crates/plat-hir/src/lib.rs` in method checking phase

**Implementation**:
- During HIR type checking, scan static method bodies for `Expression::Self_`
- Return error: "Static methods cannot access 'self'"

### 3. Type-Checking (Call Resolution)
**Task**: Support `ClassName::static_method()` call syntax

**Location**: `crates/plat-hir/src/lib.rs` in `check_expression()` for `Expression::Call`

**Implementation**:
1. Detect pattern: `Identifier` with `::` that looks like a static call
2. Check if it's a class name + method name pattern
3. Look up in `class_info.static_methods` instead of `class_info.methods`
4. Don't require/inject implicit `self` parameter
5. Type-check arguments and return type normally

**Alternative**: Add new `Expression::StaticMethodCall` variant to AST for clearer distinction

### 4. Code Generation
**Task**: Generate correct function signatures for static methods

**Location**: `crates/plat-codegen/src/lib.rs`

**Implementation**:
- In `create_signature_for_method()`: Check `is_static` flag
- If static: Don't add implicit `self` parameter to signature
- If instance: Add `self` parameter as first argument (current behavior)
- Method name mangling remains the same: `ClassName__method_name`

**Key Functions to Update**:
- `create_signature_for_method()` - Skip self parameter for static methods
- `generate_function_call()` - Don't pass self for static calls
- Track which methods are static in `method_names` HashSet or similar structure

### 5. Testing
**Tasks**:
1. **Parser Tests**:
   - Parse `static fn`
   - Parse `pub static fn`
   - Reject `static virtual`, `static override`, `static init`

2. **Type-Checking Tests**:
   - Static method calling static method
   - Static method calling instance method (should fail)
   - Instance method calling static method
   - Static method using `self` (should fail)

3. **Code Generation Tests**:
   - Simple static method
   - Static factory method returning class instance
   - Cross-module static method calls
   - Static method with generic parameters

4. **Runtime Tests**:
   - Static method execution
   - Static vs instance method call disambiguation
   - Visibility enforcement (pub vs private static methods)

**Test File**: Create `test_static_methods.plat` with comprehensive examples

## Technical Notes

### Method Storage
- **Instance methods**: Stored in `ClassInfo.methods`
- **Virtual methods**: Stored in `ClassInfo.virtual_methods` (subset of methods)
- **Static methods**: Stored in `ClassInfo.static_methods` (separate)

### Inheritance
- Static methods are NOT inherited (no polymorphism)
- Each class has its own static methods namespace
- Child classes can define static methods with same names as parent

### Name Mangling
- Static and instance methods use same mangling: `ClassName__method_name`
- Disambiguation happens at call site based on `::` vs `.` syntax
- Global functions map stores both with qualified names

### Call Syntax Examples
```plat
// Static method call
Box::create(x = 10)           // Calls static method on Box class

// Instance method call
box.get_x()                    // Calls instance method on box object

// Constructor call (always instance)
Box.init(x = 10)              // Special case: constructors are instance methods

// Cross-module static call
std::fs::read_file(path = "test.txt")
```

## Files Modified
1. `crates/plat-lexer/src/token.rs` - Added Static keyword
2. `crates/plat-ast/src/lib.rs` - Added is_static flag
3. `crates/plat-parser/src/lib.rs` - Parser support and validation
4. `crates/plat-hir/src/lib.rs` - Type system integration
5. `crates/plat-codegen/src/lib.rs` - Codegen foundation

## Estimated Remaining Effort
- Parser bug fix: 10 minutes
- HIR validation: 20 minutes
- Type-checking/call resolution: 1-2 hours
- Codegen updates: 1-2 hours
- Testing: 1-2 hours
- **Total**: ~4-6 hours

## Next Steps
1. Fix parser lookahead for `pub static fn`
2. Add HIR validation for self usage
3. Implement static method call resolution
4. Update codegen to skip self parameter
5. Write comprehensive tests
6. Update PLAT.md documentation with static method examples
