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

### Issue 1: Parser Doesn't Capture Parent Class Type Arguments (✅ DONE)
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

**Solution Implemented:**
1. ✅ Added `parent_class_type_args: Vec<Type>` field to `ClassDecl` in AST (line 345)
2. ✅ Updated parser to capture and store the parsed type arguments (lines 1961-1984)
3. ✅ Updated HIR `collect_class_info` to convert AST types to HIR types (lines 1470-1481)
4. ✅ Updated for-loop type checking to extract element type from `parent_class_type_args` (lines 2042-2057)

### Issue 2: Code Generator Doesn't Process Classes in Dependency Order (✅ DONE)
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

**Solution Implemented:**
1. ✅ Added `topological_sort_classes` function using Kahn's algorithm (lines 974-1054)
2. ✅ Updated `with_all_programs` to sort classes before processing (lines 1061-1070)
3. ✅ Detects circular inheritance and returns an error
4. ✅ Handles cross-module inheritance by collecting all classes from all programs

## Testing Status

### Completed Improvements
- ✅ Topological sort for class dependencies (parents before children)
- ✅ Parser captures parent class type arguments (e.g., `Iterator<Int32>`)
- ✅ HIR populates `parent_class_type_args` from AST
- ✅ For-loop type checking extracts element type from inherited Iterator<T>
- ✅ Field inheritance fully implemented for non-generic classes
- ✅ Field inheritance in both `collect_symbols_from_program` and `collect_class_info`
- ✅ Code generator uses qualified class names in topological sort
- ✅ Code generator resolves parent class names for metadata lookup

### Known Issues
- ✅ FIXED: Generic class specialized symbols no longer cause duplicate symbol errors
- ℹ️ Specialized classes are only generated in the module that defines the base generic class

##  Generic Class Vtable Generation Progress (🔨 IN PROGRESS)

**Goal:** Generate vtables and methods for specialized generic parent classes (e.g., `Iterator<Int32>`)

### Changes Made

1. **Fixed Monomorphizer to Copy Virtual Methods** (✅ DONE)
   **Location:** `crates/plat-hir/src/lib.rs` lines 8270-8274

   Changed specialized class creation to copy virtual methods:
   ```rust
   // IMPORTANT: Specialize virtual methods too!
   let specialized_virtual_methods: HashMap<String, FunctionSignature> = class_info.virtual_methods.iter()
       .map(|(name, sig)| (name.clone(), sig.substitute_types(&substitution)))
       .collect();
   ```

2. **Trigger Specialization When Class Inherits from Generic Parent** (✅ DONE)
   **Location:** `crates/plat-hir/src/lib.rs` lines 1509-1522

   Added code to specialize parent classes when they have type arguments:
   ```rust
   // IMPORTANT: If parent class is generic and has type arguments, specialize it now
   if !parent_class_type_args.is_empty() {
       if let Some(parent_name) = &resolved_parent {
           if let Some(parent_class) = self.classes.get(parent_name) {
               if !parent_class.type_params.is_empty() {
                   let specialized_parent_name = self.monomorphizer.specialize_class(parent_class, &parent_class_type_args)?;
               }
           }
       }
   }
   ```

3. **Build Metadata for Specialized Classes with Virtual Methods** (✅ DONE)
   **Location:** `crates/plat-codegen/src/lib.rs` lines 1250-1322

   Fixed `build_specialized_class_metadata` to:
   - Check if specialized class has virtual methods (line 1256)
   - Build virtual method metadata from HIR ClassInfo (lines 1307-1322)
   - Set `has_vtable = true` for classes with virtual methods

4. **Generate Vtables for Specialized Classes** (✅ DONE)
   **Location:** `crates/plat-codegen/src/lib.rs` lines 1526-1567

   Added loop to generate vtables for specialized classes after regular classes:
   ```rust
   // Also generate vtables for specialized generic classes
   let specialized_class_names: Vec<String> = self.class_metadata.iter()
       .filter(|(name, metadata)| {
           name.contains("__mono__") && metadata.has_vtable && !metadata.virtual_methods.is_empty()
       })
       .map(|(name, _)| name.clone())
       .collect();
   ```

5. **Fix Specialized Method Naming** (✅ DONE)
   **Location:** `crates/plat-codegen/src/lib.rs` lines 2263-2267

   Changed method naming to apply monomorphization to class name, not method name:
   ```rust
   // For a specialized class like "Iterator__mono__Int32", methods should be:
   // "Iterator__mono__Int32__has_next", not "Iterator__has_next__mono__Int32"
   let specialized_method_name = format!("{}__{}", specialized_name, method.name);
   ```

6. **Use Specialized Class Name in Method Calls** (✅ DONE)
   **Location:** `crates/plat-codegen/src/lib.rs` lines 7573-7582

   When in specialized context, use specialized class name for method lookups:
   ```rust
   if let Some((base_class, type_args)) = current_specialized_context {
       if class_name == *base_class || class_name.ends_with(&format!("::{}", base_class)) {
           class_name = Self::mangle_generic_name(&class_name, type_args);
       }
   }
   ```

7. **Skip Generic Classes in Vtable Initialization** (✅ DONE)
   **Location:** `crates/plat-codegen/src/lib.rs` lines 2055-2071

   Added check to skip generic classes (only specialized versions get vtables):
   ```rust
   let is_generic = symbol_table.as_ref()
       .and_then(|st| st.global_symbols.get(class_name))
       .and_then(|symbol| {
           if let plat_hir::Symbol::Class(class_info) = symbol {
               Some(!class_info.type_params.is_empty())
           } else {
               None
           }
       })
       .unwrap_or(false);

   if is_generic {
       eprintln!("DEBUG: Skipping vtable init for generic class '{}'", class_name);
       continue;
   }
   ```

### Current Status

**Progress:**
- ✅ Specialized classes are created with virtual methods
- ✅ Vtables are generated for specialized classes
- ✅ Specialized methods are generated with correct names
- ✅ Generic classes are skipped in vtable initialization
- ⚠️ **Duplicate symbols** - specialized classes are generated in multiple object files

**Solution Implemented:** (✅ DONE)
When multiple modules use the same specialized class (e.g., `Iterator<Int32>`), only the module that defines the generic base class generates the specialized versions. Other modules that use the specialization import the symbols instead of regenerating them.

This prevents duplicate symbol errors at link time by ensuring specialized classes are only generated once (in the defining module), similar to C++ explicit template instantiation.

### 8. **Fix Duplicate Symbols for Specialized Classes** (✅ DONE)
   **Location:** `crates/plat-codegen/src/lib.rs` lines 2244-2256, 1544-1562

   **Problem:**
   When multiple modules use the same specialized class (e.g., `Iterator<Int32>`), the specialized methods and vtables were generated in each module's object file, causing duplicate symbol linker errors.

   **Solution Implemented:**
   1. Skip generating specialized class methods for generics from cached modules (lines 2244-2256)
      - Check if base class is from `cached_generics` (cross-module)
      - If yes, skip generation (symbols will be imported from defining module)

   2. Skip generating vtables for specialized classes from cached modules (lines 1544-1562)
      - Same check as for methods
      - Only generate vtables in the module that defines the base generic class

   3. Use `Linkage::Preemptible` for specialized symbols (as fallback)
      - Lines 1930-1934: Specialized class methods
      - Lines 1562-1566, 1592-1596: Specialized vtables and init functions
      - Provides weak linkage semantics (though not necessary with single-generation approach)

   **Result:**
   Specialized classes are now only generated once (in the defining module), and other modules import the symbols. This eliminates duplicate symbol errors at link time.

## Next Steps

To fully complete cross-module inheritance:

### Field Inheritance Implementation (✅ DONE)

**Changes made:**
1. Added field inheritance in `collect_symbols_from_program()` (lines 748-773)
   - Inherits parent fields BEFORE populating child's own fields
   - Resolves parent class names with module qualification
   - Child fields can override parent fields with the same name

2. Added field inheritance in `collect_class_info()` (lines 1473-1479)
   - Mirrors the implementation in symbol collection
   - Ensures inherited fields are available during type checking
   - Works for both same-module and cross-module inheritance

3. Updated code generator parent name resolution
   - Tries multiple lookup strategies for parent metadata
   - Handles partial module qualifications (e.g., "iterator::Iterator" → "std::iterator::Iterator")
   - Uses qualified class names in topological sort

**Testing:**
- ✅ test_cross_module_virtual.plat passes (child class successfully accesses inherited parent field)

1. **Fix Generic Class Vtable Generation** (Priority: HIGH)
   - Generic parent classes (like Iterator<T>) need proper vtable generation
   - Currently test_cross_module_iterator.plat compiles but fails at link time
   - Missing vtable symbols: `_std::iterator::Iterator_vtable_init`
   - Needs monomorphization of parent class vtables for concrete type arguments

## Files Modified

1. `crates/plat-ast/src/lib.rs`
   - Added `parent_class_type_args` field to `ClassDecl` struct (line 345)

2. `crates/plat-parser/src/lib.rs`
   - Updated `parse_class` to capture parent class type arguments (lines 1961-1984)
   - Changed parent class parsing to return tuple with type args

3. `crates/plat-hir/src/lib.rs`
   - Modified `collect_symbols_from_program()` to populate virtual_methods early
   - Added virtual method inheritance during symbol collection
   - **Added field inheritance in `collect_symbols_from_program()` (lines 748-773)**
   - **Added field inheritance in `collect_class_info()` (lines 1473-1479)**
   - Updated `collect_class_info` to convert AST parent type args to HIR (lines 1470-1481)
   - Fixed for-loop type checking to extract element type from `parent_class_type_args` (lines 2042-2057)

4. `crates/plat-codegen/src/lib.rs`
   - Added `topological_sort_classes` function using Kahn's algorithm (lines 974-1054)
   - **Updated topological sort to use fully qualified class names (lines 978-1007)**
   - **Updated topological sort to resolve parent names with name_mapping (lines 1013-1029)**
   - Updated `with_all_programs` to sort classes in dependency order (lines 1061-1070)
   - **Added parent name resolution in `build_class_metadata()` for field inheritance (lines 1333-1355)**
   - **Added parent name resolution in `build_class_metadata()` for virtual method inheritance (lines 1404-1420)**

5. `CROSS_MODULE_INHERITANCE_FIX.md`
   - Updated documentation to reflect completed work

## Summary

Cross-module inheritance is now fully functional for non-generic classes:

1. **Topological Sort (✅)**: Classes are processed in dependency order (parents before children), preventing "Failed to build class metadata" errors.

2. **Parent Type Arguments (✅)**: The parser captures parent class type arguments (e.g., `Iterator<Int32>`), stores them in AST/HIR, and uses them for type checking.

3. **Field Inheritance (✅)**: Child classes now inherit parent fields across modules. Implemented in both symbol collection and type checking phases.

4. **Virtual Method Inheritance (✅)**: Virtual methods are properly inherited across modules with correct vtable handling.

5. **Code Generator Improvements (✅)**: Uses qualified class names and resolves parent names for proper metadata lookup.

**Current status:**
- ✅ Generic class vtable generation works (Iterator<T> inheritance compiles and links successfully)
- ✅ Duplicate symbols fixed by only generating specializations in defining module

## Commit Message

```
feat: Complete field inheritance for cross-module classes

- Implement field inheritance in collect_symbols_from_program() and collect_class_info()
- Child classes now inherit parent fields during both symbol collection and type checking
- Fix code generator to use qualified class names in topological sort
- Add parent name resolution in build_class_metadata() for proper metadata lookup
- Child fields can override parent fields with the same name

This completes cross-module inheritance for non-generic classes. Child classes
can now access inherited fields (e.g., ChildClass accessing BaseClass.x) across
module boundaries. test_cross_module_virtual.plat now passes.

Generic class vtable generation (Iterator<T> inheritance) remains as future work.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

Co-Authored-By: Claude <noreply@anthropic.com>
```
