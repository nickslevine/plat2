# GC Finalizers Implementation Plan

## Problem Statement

Plat uses Boehm GC for memory management, but many objects wrap **external resources** that exist outside the GC's view:

- **Regex handles**: `HashMap<i32, Regex>` in Rust
- **File descriptors**: OS-level file handles  
- **Network sockets**: TCP connections
- **Future resources**: Database connections, GPU buffers, etc.

When a Plat object is garbage collected, the GC frees the object's memory but doesn't clean up these external resources, causing **resource leaks**.

Currently, users must manually call `.free()` methods, which is:
1. Easy to forget (especially in error paths)
2. Verbose and un-ergonomic
3. Un-idiomatic for a GC language

## Solution: Boehm GC Finalizers

Boehm GC supports **finalizers** - callbacks that run when an object is about to be collected. We can use these to automatically clean up external resources.

### How Boehm Finalizers Work

```c
// Register a finalizer for an object
GC_register_finalizer(
    void *obj,                    // The object to finalize
    GC_finalization_proc fn,      // Callback: void fn(void *obj, void *client_data)
    void *client_data,            // Optional data passed to callback
    GC_finalization_proc *old_fn, // Previous finalizer (can be NULL)
    void **old_cd                 // Previous client data (can be NULL)
);
```

When the GC determines `obj` is unreachable, it:
1. Marks the object for finalization
2. Calls `fn(obj, client_data)` 
3. Later reclaims the object's memory

**Important**: The finalizer runs in a separate GC thread, so it must be thread-safe.

## Implementation Plan

### Phase 1: Runtime Infrastructure

**File**: `plat-runtime/src/ffi/core.rs`

Add finalizer support to the runtime:

```rust
use std::os::raw::c_void;

// Finalizer callback type
type FinalizerFn = extern "C" fn(*mut c_void, *mut c_void);

// Register a finalizer for an object
#[no_mangle]
pub extern "C" fn plat_gc_register_finalizer(
    obj: *mut c_void,
    finalizer: FinalizerFn,
    client_data: *mut c_void,
) {
    unsafe {
        bdwgc_alloc::Gc::register_finalizer(
            obj,
            Some(finalizer),
            client_data,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
    }
}
```

### Phase 2: Resource-Specific Finalizers

**File**: `plat-runtime/src/ffi/regex.rs`

Add regex finalizer:

```rust
// Finalizer callback for Regex objects
extern "C" fn finalize_regex(obj: *mut c_void, _client_data: *mut c_void) {
    unsafe {
        // obj points to a Plat Regex object
        // Layout: [regex_id: i32, is_freed: i32, ...]
        let regex_id_ptr = obj as *mut i32;
        let regex_id = *regex_id_ptr;
        
        let is_freed_ptr = regex_id_ptr.add(1);
        let is_freed = *is_freed_ptr;
        
        // Only free if not already freed
        if is_freed == 0 {
            let mut registry = REGEX_REGISTRY.lock().unwrap();
            registry.remove(regex_id);
            
            // Mark as freed to prevent double-free
            *is_freed_ptr = 1;
        }
    }
}

// Modified regex_compile to register finalizer
#[no_mangle]
pub extern "C" fn plat_regex_compile(pattern_ptr: *const c_char) -> i64 {
    // ... existing compilation code ...
    
    match Regex::new(pattern) {
        Ok(regex) => {
            let mut registry = REGEX_REGISTRY.lock().unwrap();
            let id = registry.add(regex);
            
            // Create the Result<Int32, String> enum
            let result_ptr = unsafe { create_result_int32(true, id, "") };
            
            // Register finalizer on the Regex object that will be created
            // NOTE: We need to register this when the Plat Regex object is created,
            // not here (this just creates the Result enum)
            
            result_ptr
        }
        Err(e) => {
            let err_msg = format!("Regex compilation error: {}", e);
            unsafe { create_result_int32(false, 0, &err_msg) }
        }
    }
}
```

**Challenge**: The finalizer needs to be registered on the **Plat Regex object**, not the Result enum. This happens in Plat code, not Rust.

### Phase 3: Codegen Integration

**File**: `plat-codegen/src/lib.rs`

When generating constructor calls for resource-wrapping classes, automatically register finalizers:

```rust
// In ConstructorCall generation
fn generate_constructor_call(&mut self, class_name: &str, ...) -> Value {
    // ... existing constructor code ...
    
    // Check if this class wraps an external resource
    if self.needs_finalizer(class_name) {
        // Generate call to register finalizer
        // plat_gc_register_finalizer(obj_ptr, finalizer_fn, null)
        let finalizer_fn = self.get_finalizer_for_class(class_name);
        let null_ptr = self.builder.ins().iconst(I64, 0);
        self.builder.ins().call(
            self.import_function("plat_gc_register_finalizer"),
            &[obj_ptr, finalizer_fn, null_ptr]
        );
    }
    
    obj_ptr
}

fn needs_finalizer(&self, class_name: &str) -> bool {
    // Hardcode for now, could use attributes later
    matches!(class_name, "Regex" | "File" | "Socket")
}
```

**Challenge**: How does codegen know which finalizer function to use? Options:
1. **Hardcoded map** in codegen (simple, not extensible)
2. **Class attribute**: `@finalize(plat_finalize_regex)` in Plat
3. **Naming convention**: `plat_finalize_<ClassName>`

### Phase 4: Plat-Level Integration

**Option A: Automatic (transparent to user)**

```plat
// User code - no changes needed!
let result = regex::regex_new(pattern = "[0-9]+");
match result {
  Result::Ok(re) -> {
    if (re.is_match(text = "hello 123")) { ... }
    // No need to call re.free() - GC handles it!
  },
  Result::Err(err) -> print(value = err)
};
```

The `Regex.init()` constructor automatically registers the finalizer.

**Option B: Explicit (opt-in)**

```plat
class Regex {
  let regex_id: Int32;
  var is_freed: Bool;
  
  @finalize(plat_finalize_regex)  // <-- Annotation
  init(regex_id: Int32) -> Regex {
    self.regex_id = regex_id;
    self.is_freed = false;
    return self;
  }
}
```

Users can still call `.free()` manually for deterministic cleanup.

## Resource-by-Resource Rollout

### 1. Regex (Phase 1)
- Simplest case: pure Rust-side cleanup
- Good proof-of-concept
- Tests: Verify no leaks in long-running programs

### 2. File Descriptors
- Need to call `close()` syscall
- Already have `plat_file_close()` in FFI
- Finalizer calls existing close function

### 3. Network Sockets
- Similar to file descriptors
- Call `plat_tcp_close()`

### 4. Future Resources
- Database connections
- GPU buffers
- Thread handles

## Testing Strategy

### Leak Detection Tests

```plat
test gc_finalizer_tests {
  fn test_regex_auto_cleanup() {
    // Create many regexes and let them go out of scope
    let i: Int32 = 0;
    for (i in 0..1000) {
      let result = regex::regex_new(pattern = "[0-9]+");
      match result {
        Result::Ok(re) -> {
          // Use it
          let matches = re.is_match(text = "test 123");
          // Don't call free() - let GC handle it
        },
        Result::Err(err) -> {}
      };
    }
    
    // Force GC
    gc_collect();
    
    // Verify: check registry size (would need introspection function)
    // assert(regex_registry_size() < 10);
  }
}
```

### Manual Test

```bash
# Before: memory grows unbounded
./plat run leak_test.plat  # Watch RSS with `top`

# After: memory stays constant
./plat run leak_test.plat  # RSS should not grow
```

## Edge Cases & Considerations

### 1. Manual free() still works
If a user calls `.free()` explicitly, the finalizer should detect this (via `is_freed` flag) and do nothing.

```rust
extern "C" fn finalize_regex(obj: *mut c_void, _: *mut c_void) {
    unsafe {
        let is_freed_ptr = (obj as *mut i32).add(1);
        if *is_freed_ptr != 0 {
            return; // Already freed manually
        }
        // ... cleanup ...
    }
}
```

### 2. Finalizer ordering
If object A holds a reference to object B, and both have finalizers:
- **Problem**: A's finalizer might run after B's, accessing freed memory
- **Solution**: Don't store resource objects in other resource objects (good design anyway)

### 3. Resurrection
A finalizer could theoretically "resurrect" an object by storing it in a global. 
- **Solution**: Boehm GC handles this (re-registers finalizer)
- **Best practice**: Don't do this

### 4. Thread safety
Finalizers run in GC thread, resource cleanup must be thread-safe.
- **Current state**: All our registries use `Mutex`, so we're good
- **Testing**: Add concurrent tests

### 5. GC pressure
Too many finalizers can slow down GC.
- **Mitigation**: Keep finalizers fast (just remove from HashMap)
- **Monitoring**: Add metrics for finalizer run time

### 6. Object layout
Finalizers need to know object layout to extract resource IDs.
- **Solution**: Document memory layout for each finalized class
- **Alternative**: Store metadata in a side table keyed by object address

### 7. Deterministic cleanup
Some resources (files, locks) need deterministic cleanup.
- **Solution**: Keep `.free()` methods for explicit cleanup
- **Finalizers are fallback**: Prevent leaks if user forgets

## Implementation Order

1. ✅ Write this plan
2. Add `plat_gc_register_finalizer()` to runtime
3. Implement regex finalizer in `ffi/regex.rs`
4. Add codegen support for auto-registering finalizers
5. Update `Regex.init()` to register finalizer
6. Write tests (leak detection, concurrent access)
7. Document in CLAUDE.md
8. Roll out to File, Socket, etc.

## Success Criteria

- [ ] Regex objects automatically cleaned up when GC'd
- [ ] No memory leaks in long-running programs
- [ ] Manual `.free()` still works (backward compatible)
- [ ] Tests pass: leak detection, concurrent access
- [ ] Performance: no measurable GC slowdown (< 5%)
- [ ] Documentation: CLAUDE.md updated with finalizer behavior

## Open Questions

1. **How to expose finalizer registration to Plat?**
   - Automatic in constructor? (transparent)
   - `@finalize` attribute? (explicit)
   - Both?

2. **Should we add `gc_collect()` built-in for tests?**
   - Useful for deterministic testing
   - Already exists in Boehm: `GC_gcollect()`

3. **How to introspect resource usage for tests?**
   - Add `regex_registry_size()` debug function?
   - Only in debug builds?

4. **Class attribute syntax?**
   - `@finalize(fn_name)` ?
   - `@resource` (derive finalizer name)?

5. **Should finalizers be opt-in or opt-out?**
   - Opt-in: safer, more explicit
   - Opt-out: more convenient, better default

## References

- [Boehm GC Finalizers Documentation](https://github.com/ivmai/bdwgc/blob/master/doc/gcinterface.md#finalization)
- [bdwgc-alloc crate docs](https://docs.rs/bdwgc-alloc/)
- Plat existing GC usage: `plat-runtime/src/ffi/core.rs`
