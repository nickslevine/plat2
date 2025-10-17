# Critical Bug: Init Methods Not Being Called

## Summary

The `init` method is not being called for any classes when using `ClassName.init(...)` syntax. This affects all classes in the language, including those inheriting from `Iterator<T>`.

## Root Cause Analysis

Two separate bugs were discovered:

### 1. HIR Type Checker Bug (✅ FIXED)

**Location:** `crates/plat-hir/src/lib.rs`, lines 6925-6942

**Problem:** The type checker was validating constructor arguments against **class fields** instead of **init method parameters**.

**Original Code:**
```rust
for arg in args {
    if let Some(field_info) = class_info.fields.get(&arg.name) {
        let arg_type = self.check_expression(&arg.value, None)?;
        let expected_type = field_info.ty.substitute_types(&substitution);

        if !self.is_assignable(&expected_type, &arg_type) {
            return Err(DiagnosticError::Type(
                format!("Constructor argument '{}' has type {:?}, expected {:?}",
                       arg.name, arg_type, expected_type)
            ));
        }
    } else {
        return Err(DiagnosticError::Type(
            format!("Class '{}' has no field '{}'", class_name, arg.name)
        ));
    }
}
```

**Issue:** This code assumes that constructor arguments must match class field names, which is incorrect. The `init` method can have arbitrary parameters that don't correspond to field names.

**Example that Failed:**
```plat
class SimpleClass {
    var val: Int32;

    pub init(x: Int32) -> SimpleClass {  // Parameter named 'x', not 'val'
        self.val = x;
        return self;
    }
}

fn main() -> Int32 {
    let obj: SimpleClass = SimpleClass.init(x = 123);  // ERROR: Class 'SimpleClass' has no field 'x'
    return 0;
}
```

**Fix Applied:**
Changed validation to check against init method parameters instead of class fields:

```rust
// Validate arguments against init method parameters (not class fields!)
for arg in args {
    // Find the parameter in the init signature
    if let Some((_, param_type)) = init_signature.params.iter().find(|(name, _)| name == &arg.name) {
        let arg_type = self.check_expression(&arg.value, None)?;
        let expected_type = param_type.substitute_types(&substitution);

        if !self.is_assignable(&expected_type, &arg_type) {
            return Err(DiagnosticError::Type(
                format!("Constructor argument '{}' has type {:?}, expected {:?}",
                       arg.name, arg_type, expected_type)
            ));
        }
    } else {
        return Err(DiagnosticError::Type(
            format!("init method for '{}' has no parameter '{}'", class_name, arg.name)
        ));
    }
}
```

**Status:** ✅ Fixed - Type checking now passes correctly

---

### 2. Code Generator Bug (❌ NOT YET FIXED)

**Location:** `crates/plat-codegen/src/lib.rs`, lines 9981-10054

**Problem:** The code generator treats `Expression::ConstructorCall` as direct field initialization rather than a method call.

**Current Implementation:**
```rust
Expression::ConstructorCall { class_name, args, .. } => {
    // Allocate memory for the class
    let class_ptr = /* ... allocate GC memory ... */;

    // Store vtable if needed
    if has_vtable {
        /* ... store vtable pointer ... */
    }

    // Set each field from the named arguments using direct memory stores
    for arg in args {
        let field_name = &arg.name;
        let field_value_expr = &arg.value;

        let field_value = Self::generate_expression_helper(/* ... */)?;

        // Look up field offset from class metadata
        let (offset, _field_type) = Self::get_field_info_static(class_metadata, resolved_class_name, field_name)?;

        // Store the value at the computed offset
        builder.ins().store(MemFlags::new(), field_value, class_ptr, offset);
    }

    // Return the class pointer
    Ok(class_ptr)
}
```

**Issue:** This code assumes:
1. Constructor arguments directly correspond to field names
2. No initialization logic is needed beyond copying values
3. The `init` method doesn't need to be called

This is fundamentally wrong for a language with custom `init` methods.

**What Should Happen:**

When the parser sees `ClassName.init(x = 1, y = 2)`, it creates a `ConstructorCall` expression. The code generator should:

1. Recognize that `init` is a **static method** of the class
2. Call `ClassName__init(x = 1, y = 2)` as a regular static method call
3. Receive back the initialized object pointer
4. Use that pointer as the result

**Correct Approach:**

```rust
Expression::ConstructorCall { class_name, args, .. } => {
    // Option 1: Call the init method like a static method
    let mangled_init_name = format!("{}__init", mangle_class_name(class_name));

    // Generate argument values
    let arg_values = /* ... generate arguments ... */;

    // Call the init function
    let func_ref = module.declare_func_in_func(init_func_id, builder.func);
    let call = builder.ins().call(func_ref, &arg_values);
    let result = builder.inst_results(call)[0];

    Ok(result)
}
```

**Status:** ❌ Not Fixed - Requires architectural changes to code generator

---

## Impact

This bug affects:
- ✅ All class constructors with parameters that don't match field names
- ✅ The `Iterator<T>` base class and all classes inheriting from it
- ✅ Any class where `init` performs logic beyond simple field assignment
- ✅ Cross-module inheritance where init methods need to be called

**Test Case That Demonstrates the Bug:**

```plat
class TestClass {
    var value: Int32;

    pub init(input: Int32) -> TestClass {
        print(value = "TestClass.init called");
        self.value = input * 2;  // Initialization logic
        return self;
    }
}

fn main() -> Int32 {
    let obj: TestClass = TestClass.init(input = 5);
    // Expected: "TestClass.init called" printed, obj.value = 10
    // Actual: Nothing printed, compilation fails with "Class 'TestClass' has no field 'input'"
    return 0;
}
```

## Files Modified

1. **`crates/plat-hir/src/lib.rs`** (lines 6925-6948)
   - Fixed: Constructor argument validation now checks init method parameters
   - Removed: Incorrect validation against class fields

## Files That Need Changes

1. **`crates/plat-codegen/src/lib.rs`** (lines 9981-10054)
   - Needs: Complete rewrite of `Expression::ConstructorCall` handling
   - Should: Generate calls to the static `init` method instead of direct field stores

## Testing

To verify the fix is complete:

```bash
# This should compile and run successfully
./target/release/plat run test_no_inherit.plat

# Expected output:
# SimpleClass.init called
# After init, obj.val = 123

# This should compile and run the iterator tests
./target/release/plat test tests/iterator_test.plat

# Expected: All 14 tests pass
```

## Next Steps

1. **High Priority:** Fix the code generator to call init methods instead of direct field initialization
2. **Medium Priority:** Update documentation to clarify init method semantics
3. **Testing:** Add test cases for classes with non-trivial init methods
4. **Verification:** Re-test Iterator<T> implementation after fix

## Related Issues

- Iterator<T> base class cannot be used (ITERATOR_IMPLEMENTATION.md)
- Cross-module inheritance may have init-related issues
- Generic classes with init methods may need special handling

## Commit Message

```
fix: Validate constructor args against init params, not class fields

The HIR type checker was incorrectly validating constructor arguments
against class field names instead of init method parameter names. This
caused compilation to fail for any class where init parameters didn't
match field names exactly.

Changes:
- Check constructor arguments against init_signature.params instead of class_info.fields
- Update error message to reference "init method" instead of "Class"
- Remove incorrect field-based type inference code

This fixes type checking but code generation still needs work - the
codegen incorrectly tries to directly initialize fields instead of
calling the init method. That remains as a separate issue.

Issue: Iterator<T> base class and all constructors with non-matching
parameter names were broken.

Status: Type checking fixed, code generation still broken.
```
