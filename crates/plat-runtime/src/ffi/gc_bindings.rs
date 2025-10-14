use std::os::raw::c_void;

/// Finalizer callback type: fn(obj: *mut c_void, client_data: *mut c_void)
pub type GCFinalizerProc = Option<extern "C" fn(*mut c_void, *mut c_void)>;

// Boehm GC C API declarations
extern "C" {
    /// Initialize the garbage collector (optional, auto-initializes on first alloc)
    pub fn GC_init();

    /// Allocate memory on GC heap (can return null on OOM)
    pub fn GC_malloc(size: usize) -> *mut c_void;

    /// Allocate atomic (pointer-free) memory - faster, no scanning
    pub fn GC_malloc_atomic(size: usize) -> *mut c_void;

    /// Explicitly trigger garbage collection
    pub fn GC_gcollect();

    /// Get heap size in bytes
    pub fn GC_get_heap_size() -> usize;

    /// Get total bytes allocated
    pub fn GC_get_total_bytes() -> usize;

    /// Get free bytes in heap
    pub fn GC_get_free_bytes() -> usize;

    /// Enable/disable GC
    pub fn GC_enable();
    pub fn GC_disable();

    /// Register a finalizer for an object
    /// When obj is about to be collected, fn(obj, client_data) is called
    pub fn GC_register_finalizer(
        obj: *mut c_void,
        fn_: GCFinalizerProc,
        client_data: *mut c_void,
        old_fn: *mut GCFinalizerProc,
        old_cd: *mut *mut c_void,
    );
}

/// Safety wrapper for GC initialization
pub fn init_gc() {
    unsafe {
        GC_init();
    }
}

/// Safety wrapper for GC allocation
///
/// # Arguments
/// * `size` - Number of bytes to allocate
/// * `atomic` - If true, allocate pointer-free memory (optimization)
///
/// # Returns
/// Pointer to allocated memory, or null on OOM
pub fn gc_alloc(size: usize, atomic: bool) -> *mut u8 {
    unsafe {
        let ptr = if atomic {
            GC_malloc_atomic(size)
        } else {
            GC_malloc(size)
        };
        ptr as *mut u8
    }
}

/// Trigger explicit garbage collection
pub fn gc_collect() {
    unsafe {
        GC_gcollect();
    }
}

/// Get GC statistics
pub fn gc_stats() -> GCStats {
    unsafe {
        GCStats {
            heap_size: GC_get_heap_size(),
            total_bytes: GC_get_total_bytes(),
            free_bytes: GC_get_free_bytes(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GCStats {
    pub heap_size: usize,
    pub total_bytes: usize,
    pub free_bytes: usize,
}

/// Register a finalizer for an object
///
/// # Arguments
/// * `obj` - Pointer to the GC-allocated object
/// * `finalizer` - Callback function to run when object is collected
/// * `client_data` - Optional data to pass to the finalizer
///
/// # Safety
/// - obj must point to a valid GC-allocated object
/// - finalizer must be thread-safe (runs in GC thread)
/// - client_data must remain valid until finalizer runs
pub fn register_finalizer(
    obj: *mut c_void,
    finalizer: extern "C" fn(*mut c_void, *mut c_void),
    client_data: *mut c_void,
) {
    unsafe {
        GC_register_finalizer(
            obj,
            Some(finalizer),
            client_data,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
    }
}
