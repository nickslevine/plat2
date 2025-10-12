# Generics System Documentation

This document tracks the implementation, known issues, and fixes for the generics system in Plat.

## Architecture

### HIR (plat-hir)
- Type checking for generic classes and functions
- Type parameter substitution via `TypeSubstitutable` trait
- Monomorphization preparation

### Codegen (plat-codegen)
- Specialized class/function generation
- Name mangling: `ClassName__mono__TypeArg` (e.g., `Queue__mono__Int32`)
- Class metadata management with qualified names

## Known Issues and Fixes

### Generic Class Field Access Returns Wrong Values (2025-01)

**Symptom**: Generic `Queue<T>` methods return 0 instead of actual stored values, while non-generic `Int32Queue` works correctly.

**Root Cause**: When accessing fields of specialized generic class instances (e.g., `container.items` where `container: Queue<Int32>`), the HIR was returning the generic type (`List[T]`) instead of the specialized type (`List[Int32]`). This caused type mismatches in codegen.

**Investigation**:
```plat
// This failed - returned 0 instead of 42
let q: Queue<Int32> = Queue.init(items = []);
q.enqueue(value = 42);
let val: Option<Int32> = q.dequeue(); // Returns Some(0) instead of Some(42)

// This worked correctly - returned 42
let q: Int32Queue = Int32Queue.init(items = []);
q.enqueue(value = 42);
let val: Option<Int32> = q.dequeue(); // Returns Some(42) correctly
```

**Fixes Applied**:

1. **HIR Type Substitution** (`plat-hir/src/lib.rs`):
   - Modified `Expression::MemberAccess` handling in `check_expression` (lines 4863-4906)
   - Modified `Expression::MemberAccess` handling in assignment checking (lines 3524-3581)
   - When accessing a field on a generic class instance, now extracts type arguments from `HirType::Class(class_name, type_args)` and builds a type substitution map
   - Applies substitution to field type using `field_info.ty.substitute_types(&substitution)`

   ```rust
   // Before: field_info.ty.clone() returned List[T]
   // After: Substitutes T → Int32, returns List[Int32]
   let field_type = if !type_args.is_empty() && !class_info.type_params.is_empty() {
       let mut substitution = HashMap::new();
       for (param_name, concrete_type) in class_info.type_params.iter().zip(type_args.iter()) {
           substitution.insert(param_name.clone(), concrete_type.clone());
       }
       field_info.ty.substitute_types(&substitution)
   } else {
       field_info.ty.clone()
   };
   ```

2. **Codegen Metadata Storage** (`plat-codegen/src/lib.rs`, lines 1217-1233):
   - Added qualified name storage for class metadata in `generate_code`
   - When building metadata in a module, now stores both simple name ("Queue") and qualified name ("std::collections::Queue")
   - Ensures specialized methods can look up field info using qualified class names

**Current Status**:
- ✅ HIR type checking correctly returns `List[Int32]` instead of `List[T]`
- ✅ Metadata stored with qualified names (`std::collections::Queue`)
- ❌ Runtime values still returning 0 (deeper codegen issue)
- ❌ Cranelift type mismatch error in simple generic field access cases

**Next Steps**:
- Investigate code generation for specialized generic class field access
- Verify field offset calculations for specialized classes
- Check if specialized class metadata has correct field layouts
- May need to generate specialized class metadata at specialization time rather than using base class metadata

## Testing

### Generic Class Tests
- `test_generic_field.plat` - Basic generic container field access
- `test_direct_list.plat` - Generic class with List field (passes)
- `test_queue_detailed.plat` - Generic Queue operations (fails - returns 0)
- `test_int32queue.plat` - Non-generic Int32Queue (passes)
- `test_simple_generic.plat` - Minimal Box<T> test (Cranelift error)

### Working Examples
- Generic List operations work correctly
- Direct field access on generic classes with public fields works
- Non-generic type-specific classes (Int32Queue, StringQueue) work correctly

### Failing Examples
- Generic Queue/Stack method calls that access internal List fields
- Simple generic Box<T> field storage/retrieval

## Cross-Module Generics

Generic classes from stdlib modules (e.g., `std::collections::Queue`) work with:
- Generic definition caching in `.plat.cache` files
- Qualified name resolution: `collections::Queue` → `std::collections::Queue`
- Specialized method generation: `std::collections::Queue__enqueue__mono__Int32`

The system correctly loads cached generic definitions and generates specialized methods for cross-module usage.
