# Cross-Module Virtual Method Inheritance Fix

## Problem
Cross-module inheritance was failing because `ClassInfo.virtual_methods` wasn't propagating correctly between modules. Each TypeChecker instance had its own copy of ClassInfo, and updates didn't propagate back to the global symbol table.

## Solution Implemented

### 1. Virtual Methods Populated During Symbol Collection (✅ DONE)
**Location:** `crates/plat-hir/src/lib.rs`, in `collect_symbols_from_program()` method

**Changes:**
- Virtual methods are now populated in Phase 2 (lines 788-797) when collecting method signatures
- Added code to mark methods with `is_virtual` as virtual methods during symbol collection
- This ensures virtual_methods are in global_symbols when other modules load them

```rust
// IMPORTANT: Also populate virtual_methods here (not later in check_program)
// This ensures virtual methods are in global_symbols for cross-module inheritance
if method.is_virtual {
    class_info.virtual_methods.insert(method.name.clone(), method_sig);
}
```

### 2. Inheritance of Virtual Methods During Symbol Collection (✅ DONE)
**Location:** `crates/plat-hir/src/lib.rs`, in `collect_symbols_from_program()` method (lines 830-850)

**Changes:**
- Added code to inherit virtual methods from parent classes during symbol collection
- Child classes now get parent's virtual methods even across module boundaries
- Virtual methods are inherited for non-overridden methods

```rust
// IMPORTANT: Inherit virtual methods from parent class (if any)
// This must happen during symbol collection so cross-module inheritance works
if let Some(parent_name) = &class_decl.parent_class {
    let resolved_parent = self.module_table.resolve(parent_name)
        .unwrap_or_else(|| parent_name.clone());

    if let Some(parent_class) = self.classes.get(&resolved_parent) {
        let parent_virtual_methods = parent_class.virtual_methods.clone();

        // Inherit virtual methods that are not overridden
        if let Some(class_info) = self.classes.get_mut(&qualified_class_name) {
            for (method_name, parent_virtual_method) in parent_virtual_methods {
                if !class_info.virtual_methods.contains_key(&method_name) {
                    class_info.virtual_methods.insert(method_name, parent_virtual_method);
                }
            }
        }
    }
}
```

### 3. Added parent_class_type_args Field (✅ DONE, not yet used)
**Location:** `crates/plat-hir/src/lib.rs`, `ClassInfo` struct (line 243)

**Changes:**
- Added `parent_class_type_args: Vec<HirType>` field to ClassInfo
- Updated all 4 locations where ClassInfo is instantiated to include this field
- Currently initialized as empty vec - will be populated when parser is updated to capture parent class type arguments

**Locations updated:**
1. Line 720-730: Phase 1 class registration in `collect_symbols_from_program`
2. Line 1291-1301: Class registration before type checking
3. Line 1471-1481: Final ClassInfo creation in `collect_class_info`
4. Line 8215-8225: Specialized class creation in monomorphizer

## Remaining Issues

### Issue 1: Parser Doesn't Capture Parent Class Type Arguments (❌ TODO)
**Location:** `crates/plat-parser/src/lib.rs`, `parse_class()` method (lines 1969-1979)

**Problem:**
The parser currently parses but discards parent class type arguments:
```rust
// Parse but ignore generic type parameters for now (e.g., Iterator<Int32>)
// The type system will handle generic parameter relationships
if self.match_token(&Token::Less) {
    loop {
        let _ = self.parse_type()?;  // Parse but discard ❌
        if !self.match_token(&Token::Comma) {
            break;
        }
    }
    self.consume(Token::Greater, "Expected '>' after parent class type parameters")?;
}
```

**Solution Needed:**
1. Add `parent_class_type_args: Vec<Type>` field to `ClassDecl` in AST
2. Update parser to capture and store the parsed type arguments
3. Update HIR to use these type arguments when creating ClassInfo

### Issue 2: Code Generator Doesn't Process Classes in Dependency Order (❌ TODO)
**Location:** `crates/plat-codegen/src/lib.rs`, `with_all_programs()` method (line 981-986)

**Problem:**
Classes are processed in the order they appear in the AST:
```rust
for class_decl in &program.classes {
    if !self.class_metadata.contains_key(&class_decl.name) {
        self.build_class_metadata(class_decl)?;  // ❌ May fail if parent not yet processed
    }
}
```

If a child class is processed before its parent, `build_class_metadata` fails because it tries to look up the parent in `self.class_metadata` (line 1275).

**Solution Needed:**
1. Add a topological sort function to sort classes by inheritance dependency
2. Process parent classes before their children
3. Handle cross-module inheritance by ensuring parent modules are fully processed first

## Testing Status

### Tests Passing
- Within-module inheritance works (e.g., ListIterator and RangeIterator in std::iterator module)

### Tests Failing
- Cross-module inheritance tests fail due to Issue #2 (code generator class ordering)
- Generic parent class tests not yet possible due to Issue #1 (parser limitation)

## Next Steps

To fully fix cross-module inheritance:

1. **Fix Code Generator Class Ordering** (Priority: HIGH)
   - Implement topological sort for classes based on inheritance
   - Ensure parent classes are always processed before children
   - This will fix the immediate "Failed to build class metadata" error

2. **Add Parser Support for Parent Class Type Args** (Priority: MEDIUM)
   - Update AST ClassDecl to store parent_class_type_args
   - Update parser to capture type arguments from parent class syntax
   - Update HIR to use these type arguments
   - This will enable Iterator<T> style generic inheritance

3. **Add Field Inheritance** (Priority: MEDIUM)
   - Child classes should inherit parent fields
   - Currently child classes can't access parent fields across modules
   - Similar fix to virtual methods - inherit during symbol collection

## Files Modified

1. `crates/plat-hir/src/lib.rs`
   - Modified `collect_symbols_from_program()` to populate virtual_methods early
   - Added virtual method inheritance during symbol collection
   - Added `parent_class_type_args` field to ClassInfo struct
   - Updated all ClassInfo instantiations

## Commit Message

```
feat: Add early population of virtual_methods for cross-module inheritance

- Populate virtual_methods during symbol collection (Phase 2) instead of later during type checking
- Add inheritance of virtual methods from parent classes during symbol collection
- Add parent_class_type_args field to ClassInfo (not yet used, waiting for parser support)

This ensures virtual methods are available in global_symbols for cross-module inheritance.

Remaining work:
- Fix code generator to process classes in dependency order (parents before children)
- Update parser to capture parent class type arguments
- Add field inheritance across modules
```
