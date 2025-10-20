# HIR Module Refactoring Plan

**File:** `crates/plat-hir/src/lib.rs`
**Current Size:** 8809 lines (~417KB)
**Goal:** Split into logical, maintainable modules

---

## Analysis

The monolithic `lib.rs` contains:

1. **Helper Functions** (lines 10-55)
   - Naming convention validators (snake_case, TitleCase)
   - Name conversion utilities

2. **Module System** (lines 59-162)
   - `ModuleSymbolTable` - tracks symbols across modules
   - `Symbol` enum - function/enum/class symbols
   - Import/resolution logic

3. **Type Definitions** (lines 188-257)
   - `HirType` - core type representation
   - `FunctionSignature`, `EnumInfo`, `ClassInfo`, `VariantInfo`, `FieldInfo`

4. **TypeChecker Core** (lines 164, 258-8093)
   - Main `TypeChecker` struct (~80+ methods)
   - Symbol collection, type checking, validation
   - Massive impl block with diverse responsibilities

5. **Type Substitution** (lines 8097-8168)
   - `TypeSubstitutable` trait
   - Implementations for HirType, FieldInfo, FunctionSignature

6. **Monomorphization** (lines 8170-8458)
   - `Monomorphizer` - generic type specialization
   - Name mangling, specialization logic

7. **TypeChecker Extensions** (lines 8476+)
   - Additional getters and utility methods

---

## Proposed Module Structure

```
plat-hir/src/
├── lib.rs                  # Public API, re-exports
├── tests.rs                # Existing tests
├── types.rs                # Type definitions (HirType, FunctionSignature, etc.)
├── naming.rs               # Naming convention helpers
├── module_table.rs         # ModuleSymbolTable, Symbol, import resolution
├── type_checker/
│   ├── mod.rs              # TypeChecker struct + core methods
│   ├── symbol_collection.rs  # collect_symbols_from_program, register_*
│   ├── type_checking.rs    # check_expression, check_statement, check_block
│   ├── validation.rs       # validate_inheritance, can_access_*, is_assignable
│   └── patterns.rs         # check_pattern, exhaustiveness checking
├── substitution.rs         # TypeSubstitutable trait + impls
└── monomorphizer.rs        # Monomorphizer struct + impl
```

---

## Refactoring Steps

### Phase 1: Setup & Types ✅
- [x] Create branch `refactor/hir-module-split`
- [x] Create this refactoring plan
- [x] Create `types.rs` with HirType, FunctionSignature, EnumInfo, etc.
- [x] Update lib.rs to use `mod types; pub use types::*;`
- [x] Commit: "refactor(hir): Extract types module"

### Phase 2: Utilities ✅
- [x] Create `naming.rs` with is_snake_case, is_title_case, to_snake_case
- [x] Update lib.rs imports
- [x] Commit: "refactor(hir): Extract naming utilities module"

### Phase 3: Module System ✅
- [x] Create `module_table.rs` with ModuleSymbolTable, Symbol
- [x] Move import/resolution logic
- [x] Update lib.rs imports
- [x] Commit: "refactor(hir): Extract module_table module"

### Phase 4: Type Substitution ✅
- [x] Create `substitution.rs` with TypeSubstitutable trait
- [x] Move all trait implementations
- [x] Update lib.rs imports
- [x] Commit: "refactor(hir): Extract substitution module"

### Phase 5: Monomorphizer ✅
- [x] Create `monomorphizer.rs` with Monomorphizer struct + impl
- [x] Move specialization logic, name mangling
- [x] Update lib.rs imports
- [x] Commit: "refactor(hir): Extract monomorphizer module"

### Phase 6: TypeChecker Split (Complex)
- [ ] Create `type_checker/mod.rs` directory structure
- [ ] Move TypeChecker struct definition to mod.rs
- [ ] Extract `symbol_collection.rs`:
  - collect_symbols_from_program
  - register_builtin_option, register_builtin_result
  - collect_type_alias, collect_newtype
  - register_enum_name, collect_enum_variants
  - register_class_name, collect_class_info
  - collect_function_signature
- [ ] Extract `validation.rs`:
  - validate_inheritance
  - can_access_field, can_access_method, can_access_symbol
  - is_assignable, is_numeric_type, types_compatible_with_generics
  - is_derived_from, get_iterator_element_type
  - validate_init_method
- [ ] Extract `type_checking.rs`:
  - check_expression (the huge method)
  - check_statement, check_block
  - check_function, check_class_method, check_enum_method
  - check_test_block, check_bench_block
  - check_literal, check_binary_op, check_unary_op
  - ast_type_to_hir_type
  - infer_block_return_type, find_return_type_in_*
- [ ] Extract `patterns.rs`:
  - check_pattern
  - Pattern matching logic
- [ ] Keep in mod.rs:
  - new(), with_module(), with_symbols() constructors
  - Scope management (push_scope, pop_scope, lookup_variable)
  - Accessors (get_monomorphized_types, get_symbol_table, etc.)
  - fill_default_arguments and related helpers
- [ ] Update all cross-references between modules
- [ ] Commit: "refactor(hir): Split TypeChecker into submodules"

### Phase 7: Final Cleanup
- [ ] Update lib.rs to re-export all public APIs
- [ ] Ensure all tests pass: `cargo test -p plat-hir`
- [ ] Run full test suite: `cargo test`
- [ ] Commit: "refactor(hir): Clean up lib.rs re-exports"

---

## Success Criteria

- ✅ All existing tests pass
- ✅ No change in public API (only internal refactoring)
- ✅ Each module is < 1000 lines
- ✅ Clear separation of concerns
- ✅ No circular dependencies
- ✅ Clean git history with atomic commits

---

## Notes

- Move code in small, testable increments
- Run `cargo test` after each phase
- Keep `lib.rs` as the public API surface (re-exports only)
- Preserve all existing documentation comments
- Don't change any logic - pure code movement
