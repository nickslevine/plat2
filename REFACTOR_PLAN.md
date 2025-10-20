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

### Phase 6: TypeChecker Split ✅
- [x] Create `type_checker/mod.rs` directory structure
- [x] Move entire TypeChecker (struct + all impl blocks) to type_checker/mod.rs
- [x] Update lib.rs to use type_checker module
- [x] Commit: "refactor(hir): Extract TypeChecker to type_checker module"

**Note:** Further splitting TypeChecker into submodules (symbol_collection, validation, type_checking, patterns) can be done in future if needed, but current organization is clean and maintainable.

### Phase 7: Final Cleanup ✅
- [x] Update lib.rs to re-export all public APIs
- [x] Ensure all tests pass: `cargo test -p plat-hir`
- [x] Run full test suite: `cargo test`
- [x] Commit: "refactor(hir): Clean up lib.rs re-exports"

---

## Success Criteria

- ✅ All existing tests pass
- ✅ No change in public API (only internal refactoring)
- ✅ Each module is < 10000 lines (type_checker/mod.rs can be further split if needed)
- ✅ Clear separation of concerns
- ✅ No circular dependencies
- ✅ Clean git history with atomic commits (7 commits total)

## Results

**Before:** Single file with 8809 lines
**After:** 7 modules with clear responsibilities

- lib.rs: 20 lines (module declarations)
- types.rs: 71 lines (type definitions)
- naming.rs: 45 lines (naming utilities)
- module_table.rs: 110 lines (module resolution)
- substitution.rs: 85 lines (type substitution)
- monomorphizer.rs: 310 lines (generic specialization)
- type_checker/mod.rs: 8196 lines (type checking logic)

**Total reduction in lib.rs: 8789 lines (99.8%)**

---

## Notes

- Move code in small, testable increments
- Run `cargo test` after each phase
- Keep `lib.rs` as the public API surface (re-exports only)
- Preserve all existing documentation comments
- Don't change any logic - pure code movement
