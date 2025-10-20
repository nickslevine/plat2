# Documentation Comments Implementation Plan

## Overview

Adding Rust-style documentation comments as a first-class language feature to the Plat programming language compiler.

**Syntax**:
- `///` for item documentation (functions, classes, enums, fields, variants, type aliases, modules)
- `//!` for module-level documentation

**Content Format**: Plain text

**Goals**:
1. Parse and store documentation in AST and HIR
2. Generate documentation (HTML/Markdown)
3. Validate documentation completeness and correctness
4. Provide documentation to LSP server
5. Lint: Warn when public APIs lack documentation (allow docs on private items)

**Estimated Total Effort**: 20-30 hours

---

## Phase 1: Lexer Modifications ✅ COMPLETE

**Goal**: Tokenize doc comments as distinct token types

**Complexity**: Low (1-2 hours)

### Tasks:
- [x] Add new token types to `crates/plat-lexer/src/token.rs`
  - [x] `DocComment(String)` for `///` comments
  - [x] `ModuleDocComment(String)` for `//!` comments
- [x] Modify `scan_line_comment()` in `crates/plat-lexer/src/lib.rs`
  - [x] Detect `///` and `//!` patterns
  - [x] Create appropriate token types
  - [x] Preserve comment content without prefix
- [x] Add tests to `crates/plat-lexer/src/tests.rs`
  - [x] Basic doc comment tokenization
  - [x] Module doc comment tokenization
  - [x] Differentiation between regular and doc comments
  - [x] Multi-line doc comments
  - [x] Empty doc comments
  - [x] Special characters in doc comments

**Status**: ✅ All 22 lexer tests passing. Committed.

**Files Modified**:
- `crates/plat-lexer/src/token.rs` (lines 50-51)
- `crates/plat-lexer/src/lib.rs` (lines 192-221)
- `crates/plat-lexer/src/tests.rs` (added 6 new tests)

---

## Phase 2: AST Extensions ✅ COMPLETE

**Goal**: Add documentation fields to all AST node types

**Complexity**: Low (1 hour)

### Tasks:
- [x] Add `doc: Option<String>` field to AST types in `crates/plat-ast/src/lib.rs`:
  - [x] `Function` (line 75)
  - [x] `TypeAlias` (line 36)
  - [x] `NewtypeDecl` (line 45)
  - [x] `EnumDecl` (line 337)
  - [x] `EnumVariant` (line 345)
  - [x] `ClassDecl` (line 380)
  - [x] `FieldDecl` (line 390)
- [x] Add `module_doc: Option<String>` to `ModuleDecl` (line 21)
- [x] Verify compilation

**Status**: ✅ All AST structs updated. Compilation successful. Committed.

**Files Modified**:
- `crates/plat-ast/src/lib.rs` (8 structs modified)

---

## Phase 3: Parser Modifications ✅ COMPLETE

**Goal**: Collect and associate doc comments with their items

**Complexity**: Medium-High (4-6 hours)

### Tasks:
- [x] Remove comment filtering from `Parser::new()` and `Parser::with_filename()`
  - Updated filter comments to preserve doc comment tokens
- [x] Create helper methods in `crates/plat-parser/src/lib.rs`:
  - [x] `collect_doc_comments() -> Option<String>` (lines 2133-2145)
  - [x] `collect_module_doc() -> Option<String>` (lines 2147-2163)
- [x] Modify parsing methods to collect doc comments BEFORE other tokens:
  - [x] `parse_module_decl()` - collects module_doc
  - [x] `parse_type_alias()` / `parse_type_alias_with_doc()` - collects doc
  - [x] `parse_newtype()` / `parse_newtype_with_doc()` - collects doc
  - [x] `parse_function()` / `parse_function_with_doc()` - collects doc
  - [x] `parse_enum()` / `parse_enum_with_doc()` - collect doc for enum AND each variant
  - [x] `parse_class()` / `parse_class_with_doc()` - collect doc for class AND each field
  - [x] Main `parse()` loop - collect docs BEFORE checking for `pub` keyword
- [x] Write parser tests for doc comment association (16 comprehensive tests)
  - [x] Function with doc comment
  - [x] Class with doc comment
  - [x] Class field with doc comment
  - [x] Class method with doc comment
  - [x] Enum with doc comment
  - [x] Enum variant with doc comment
  - [x] Module declaration with doc comment
  - [x] Multiple consecutive doc comments (concatenation verified)
  - [x] Public items with doc comments
  - [x] Type alias with doc comment
  - [x] Newtype with doc comment
  - [x] Functions without doc comments (None case)
  - [x] Mixed regular and doc comments

**Status**: ✅ All parsing methods updated. All 36 parser tests passing. Doc comments properly associated with all declaration types.

**Files Modified**:
- `crates/plat-parser/src/lib.rs`:
  - Added `_with_doc` variants for all parsing methods
  - Updated main `parse()` loop to collect docs before `pub`
  - Fixed module declaration parsing to recognize module doc comments
  - Lines modified: ~100 lines across multiple methods
- `crates/plat-parser/src/tests.rs`:
  - Added 16 comprehensive doc comment tests (lines 586-854)

**Architecture Notes**:
- Created `_with_doc` variants for parsing methods to handle pre-collected docs
- This pattern allows doc collection in parent contexts (like main parse loop) while maintaining backward compatibility
- Doc comments are collected BEFORE any modifiers (pub, virtual, etc.)
- For class members and enum variants, doc comments are collected within their respective parsing contexts

---

## Phase 4: HIR Integration ✅ COMPLETE

**Goal**: Preserve documentation through semantic analysis

**Complexity**: Medium (3-4 hours)

### Tasks:
- [x] Add `doc: Option<String>` fields to HIR types in `crates/plat-hir/src/types.rs`:
  - [x] `FunctionSignature` (for functions and methods)
  - [x] `ClassInfo` (for classes)
  - [x] `EnumInfo` (for enums)
  - [x] `EnumInfo.variant_docs` HashMap (for enum variants)
  - [x] `FieldInfo` (for class fields)
- [x] Update HIR construction in `crates/plat-hir/src/type_checker/mod.rs`:
  - [x] Function registration - copy `doc` from AST Function
  - [x] Class registration - copy `doc` from AST ClassDecl
  - [x] Enum registration - copy `doc` from AST EnumDecl
  - [x] Field construction - copy `doc` from AST FieldDecl
  - [x] Variant construction - copy `doc` from AST EnumVariant (via variant_docs HashMap)
- [x] Update type substitution to preserve docs in `crates/plat-hir/src/substitution.rs`
- [x] Update monomorphization to preserve docs in `crates/plat-hir/src/monomorphizer.rs`

**Status**: ✅ All HIR types updated. All construction sites fixed. Project compiles successfully.

**Files Modified**:
- `crates/plat-hir/src/types.rs` (added doc fields to FunctionSignature, EnumInfo, ClassInfo, FieldInfo)
- `crates/plat-hir/src/type_checker/mod.rs` (23 construction sites updated to copy doc from AST)
- `crates/plat-hir/src/substitution.rs` (preserve doc during type substitution)
- `crates/plat-hir/src/monomorphizer.rs` (preserve doc during monomorphization)

---

## Phase 5: Documentation Validation ✅ COMPLETE

**Goal**: Validate documentation content and structure

**Complexity**: Medium (2-3 hours)

### Tasks:
- [x] Create validation pass in `crates/plat-hir/src/doc_validator.rs`:
  - [x] Check for malformed doc comments (empty, too short)
  - [x] Basic content validation
  - [ ] Validate code examples in documentation (future enhancement)
  - [ ] Check for broken cross-references (future enhancement)
  - [ ] Validate parameter documentation matches function signature (future enhancement)
- [x] Add diagnostic messages using existing diagnostic system
- [x] Integrate into HIR pipeline (CLI)
- [x] Add tests for validation (7 tests, all passing)

**Status**: ✅ Basic validation working. Warnings emitted during compilation for empty/short docs.

**Files Created**:
- `crates/plat-hir/src/doc_validator.rs` (220 lines with comprehensive tests)

**Files Modified**:
- `crates/plat-hir/src/lib.rs` (added doc_validator module)
- `crates/plat-cli/src/main.rs` (integrated validation into build pipeline)

---

## Phase 6: Missing Documentation Linting ✅ COMPLETE

**Goal**: Warn when public APIs lack documentation

**Complexity**: Medium (2-3 hours)

### Tasks:
- [x] Create lint pass in `crates/plat-hir/src/lints/missing_docs.rs`:
  - [x] Check all public functions for documentation
  - [x] Check all public classes for documentation
  - [x] Check all public enums for documentation
  - [x] Check all public type aliases for documentation
  - [x] Check all public newtypes for documentation
  - [x] Allow private items to have documentation (no warning if missing)
- [x] Add diagnostic messages:
  - [x] Warning: "Public function `foo` is missing documentation"
  - [x] Help: "Add documentation with `/// ...` above the function"
- [ ] Add configuration option to make warnings errors (strict mode) (future enhancement)
- [x] Integrate into HIR pipeline
- [x] Add tests for missing docs warnings (10 comprehensive tests, all passing)

**Status**: ✅ Linting functional. Warnings emitted during compilation for missing docs on public APIs.

**Files Created**:
- `crates/plat-hir/src/lints/missing_docs.rs` (590 lines with comprehensive tests)
- `crates/plat-hir/src/lints/mod.rs` (module file)

**Files Modified**:
- `crates/plat-hir/src/lib.rs` (added lints module)
- `crates/plat-cli/src/main.rs` (integrated linting into build pipeline - both single-file and multi-module paths)

---

## Phase 7: Documentation Generation ⏳ NOT STARTED

**Goal**: Generate HTML and Markdown documentation from code

**Complexity**: High (8-12 hours)

### Tasks:
- [ ] Create new crate `crates/plat-docs/`
  - [ ] Set up crate structure with Cargo.toml
  - [ ] Add dependencies (e.g., `pulldown-cmark` for Markdown rendering)
- [ ] Implement doc extraction:
  - [ ] Extract all public items with documentation from HIR
  - [ ] Build documentation tree (modules → items → members)
  - [ ] Handle cross-references between items
- [ ] Implement Markdown generation:
  - [ ] Module overview pages
  - [ ] Item detail pages (functions, classes, enums)
  - [ ] Cross-reference links
  - [ ] Source code links
- [ ] Implement HTML generation:
  - [ ] Create HTML templates
  - [ ] Render Markdown to HTML
  - [ ] Generate navigation sidebar
  - [ ] Add search functionality (optional, stretch goal)
  - [ ] Syntax highlighting for code examples
- [ ] Add CLI command in `crates/plat-cli/src/main.rs`:
  - [ ] `plat doc` - generate docs for current project
  - [ ] `plat doc --format html` - specify output format
  - [ ] `plat doc --output <dir>` - specify output directory
  - [ ] `plat doc --open` - open generated docs in browser
- [ ] Add tests for doc generation:
  - [ ] Test Markdown output
  - [ ] Test HTML output
  - [ ] Test cross-references
  - [ ] Test edge cases (empty docs, special characters)

**Files to Create**:
- `crates/plat-docs/Cargo.toml`
- `crates/plat-docs/src/lib.rs`
- `crates/plat-docs/src/extractor.rs`
- `crates/plat-docs/src/markdown.rs`
- `crates/plat-docs/src/html.rs`
- `crates/plat-docs/src/templates/` (HTML templates)
- `crates/plat-docs/tests/` (integration tests)

**Files to Modify**:
- `Cargo.toml` (workspace members)
- `crates/plat-cli/src/main.rs` (add `doc` subcommand)
- `crates/plat-cli/Cargo.toml` (add plat-docs dependency)

---

## Phase 8: Documentation Updates ⏳ NOT STARTED

**Goal**: Document the doc comments feature itself

**Complexity**: Low (1-2 hours)

### Tasks:
- [ ] Update `PLAT.md` with doc comment documentation:
  - [ ] Add "Documentation Comments" section
  - [ ] Explain `///` and `//!` syntax
  - [ ] Show examples of documenting functions, classes, enums, etc.
  - [ ] Explain how to generate documentation with `plat doc`
  - [ ] Document linting behavior for missing docs
- [ ] Update `CLAUDE.md`:
  - [ ] Add doc comments to "Production Ready" features
  - [ ] Document the architecture (lexer → parser → AST → HIR → doc gen)
  - [ ] Note any caveats or limitations

**Files to Modify**:
- `PLAT.md`
- `CLAUDE.md`

---

## Success Criteria

### Phase 1 ✅
- [x] Lexer correctly tokenizes `///` and `//!` comments
- [x] All existing lexer tests pass
- [x] New doc comment tests pass

### Phase 2 ✅
- [x] All AST types have doc fields
- [x] Code compiles without errors

### Phase 3 ✅
- [x] Parser collects doc comments and associates them with items
- [x] Doc comments are preserved in AST
- [x] Parser tests verify correct association
- [x] Edge cases handled (multiple doc comments concatenated, mixed comment types)

### Phase 4 ✅
- [x] HIR types have doc fields
- [x] Documentation flows from AST to HIR
- [x] Monomorphization preserves docs for generic instantiations

### Phase 5 ✅
- [x] Invalid documentation is detected and reported
- [x] Validation warnings have clear, helpful messages
- [x] Empty and too-short doc comments generate warnings

### Phase 6 ✅
- [x] Missing documentation on public APIs generates warnings
- [x] Warnings are clear and actionable
- [x] Private items can have docs without warnings

### Phase 7 ⏳
- [ ] `plat doc` command generates readable documentation
- [ ] HTML output is well-formatted and navigable
- [ ] Markdown output is clean and usable
- [ ] Cross-references work correctly

### Phase 8 ⏳
- [ ] Feature is fully documented in PLAT.md
- [ ] Development notes are in CLAUDE.md
- [ ] Examples are clear and comprehensive

---

## Testing Strategy

### Unit Tests
- Lexer: Token generation for doc comments
- Parser: Doc comment collection and association
- HIR: Doc preservation through type checking
- Validator: Doc validation logic
- Linter: Missing docs detection
- Doc generator: Output formatting

### Integration Tests
- End-to-end: Source code → parsed AST with docs
- End-to-end: Source code → HIR with docs
- End-to-end: Source code → generated documentation

### Manual Testing
- Create sample Plat projects with comprehensive documentation
- Generate docs and review output quality
- Test edge cases (nested modules, generic types, inheritance)

---

## Known Challenges

1. **Doc Comment Placement**: Must collect doc comments BEFORE other modifiers (pub, virtual, etc.)
2. **Enum Variants**: Each variant needs its own doc comment
3. **Class Fields**: Each field needs its own doc comment
4. **Orphaned Doc Comments**: Need to handle doc comments not followed by an item
5. **Multi-line Docs**: Consecutive doc comments should concatenate with newlines
6. **Generic Monomorphization**: Doc comments should be preserved through specialization
7. **Cross-references**: Need to implement a system for linking between documented items

---

## Future Enhancements (Post-MVP)

- [ ] Markdown formatting in doc comments (bold, italic, code blocks)
- [ ] `@param`, `@return`, `@throws` style annotations
- [ ] Doc tests (executable code examples in documentation)
- [ ] Documentation coverage metrics
- [ ] Integration with LSP for hover documentation
- [ ] Search functionality in generated HTML docs
- [ ] Version comparison (diff docs between versions)
- [ ] Export to other formats (PDF, man pages, etc.)

---

## Progress Log

### 2025-01-XX - Phase 1 Complete ✅
- Added `DocComment` and `ModuleDocComment` token types
- Modified lexer to detect `///` and `//!` patterns
- Added 6 comprehensive tests, all passing
- Fixed test failures (keyword collision with "test")
- Committed changes

### 2025-01-XX - Phase 2 Complete ✅
- Added `doc` fields to all AST declaration types
- Added `module_doc` to ModuleDecl
- Verified compilation successful
- Committed changes

### 2025-01-XX - Phase 3 Complete ✅
- Created `collect_doc_comments()` and `collect_module_doc()` helper methods
- Created `_with_doc` variant methods for all parsing functions to accept pre-collected docs
- Updated ALL parsing methods: `parse_module_decl`, `parse_type_alias`, `parse_newtype`, `parse_function`, `parse_enum`, `parse_class`
- Updated main `parse()` loop to collect docs BEFORE checking for `pub` keyword
- Implemented doc collection for enum variants and class fields/methods
- Fixed module declaration parsing to recognize module doc comments
- Added 16 comprehensive parser tests - all passing
- Total: 36 parser tests passing

### 2025-01-XX - Phase 4 Complete ✅
- Added `doc: Option<String>` to FunctionSignature, EnumInfo, ClassInfo, FieldInfo in types.rs
- Added `variant_docs: HashMap<String, Option<String>>` to EnumInfo for per-variant documentation
- Updated all 23 HIR construction sites in type_checker/mod.rs to copy doc fields from AST:
  - Function/method signatures (8 sites)
  - Class info (3 sites)
  - Enum info (3 sites)
  - Field info (2 sites)
  - Built-in types (Option, Result) initialized with None doc
- Updated substitution.rs to preserve docs during type substitution
- Updated monomorphizer.rs to preserve docs during specialization
- All construction verified: project compiles successfully with no errors

### 2025-01-XX - Phase 5 Complete ✅
- Created `crates/plat-hir/src/doc_validator.rs` with validation infrastructure:
  - `ValidationResult` struct to hold warnings and errors
  - `DocValidator` struct with `validate_program()` method
  - Validates empty documentation (just whitespace)
  - Validates very short documentation (< 3 characters)
  - Validates single-word documentation (< 20 characters)
  - Covers all AST nodes: functions, classes, enums, fields, variants, type aliases, newtypes, modules
- Integrated validator into CLI compilation pipeline:
  - Single-file build: validates after parsing
  - Multi-module build: validates each module after parsing
  - Warnings displayed using Ariadne diagnostics
  - Validation never blocks compilation (warnings only)
- Added 7 comprehensive tests - all passing:
  - Empty doc warning
  - Short doc warning
  - Good doc (no warnings)
  - Class field doc validation
  - Enum variant doc validation
  - Module doc validation
  - No doc (no warnings - missing docs handled by separate lint)
- Project compiles successfully with validation integrated

### 2025-01-XX - Phase 6 Complete ✅
- Created `crates/plat-hir/src/lints/` directory structure:
  - `missing_docs.rs` - main linting logic (590 lines)
  - `mod.rs` - module exports
- Implemented missing documentation linter with `MissingDocsLinter` struct:
  - `LintResult` struct to hold linting warnings
  - `lint_program()` method to check all public declarations
  - Checks public functions, classes, enums, type aliases, newtypes
  - Checks public class fields, methods, enum variants
  - Ignores test functions (starting with `test_`)
  - Private items can have docs without warnings
- Integrated linter into CLI compilation pipeline:
  - Added to both single-file and multi-module build paths
  - Runs after doc validation, before type checking
  - Warnings displayed using Ariadne diagnostics
  - Never blocks compilation (warnings only)
- Added 10 comprehensive tests - all passing:
  - Public function missing docs (warning)
  - Private function missing docs (no warning)
  - Public function with docs (no warning)
  - Public class missing docs (warning)
  - Public enum missing docs (warning for enum and variants)
  - Public field missing docs (warning)
  - Private field missing docs (no warning)
  - Type alias missing docs (warning)
  - Newtype missing docs (warning)
  - Test function missing docs (no warning)
- Project compiles successfully with linting integrated

---

## References

- Rust RFC 1574 (API Documentation Conventions): https://rust-lang.github.io/rfcs/1574-more-api-documentation-conventions.html
- rustdoc documentation: https://doc.rust-lang.org/rustdoc/
- Python docstrings (PEP 257): https://peps.python.org/pep-0257/
