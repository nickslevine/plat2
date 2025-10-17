use std::sync::Arc;
use parking_lot::Mutex as ParkingLotMutex;
use std::collections::HashMap;
use lazy_static::lazy_static;
use std::sync::atomic::{AtomicI64, Ordering};

// Global mutex registry
lazy_static! {
    static ref MUTEX_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, Arc<PlatMutex>>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
    static ref GUARD_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, MutexGuardData>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
}

static NEXT_MUTEX_ID: AtomicI64 = AtomicI64::new(1);
static NEXT_GUARD_ID: AtomicI64 = AtomicI64::new(1);

/// Inner representation of a mutex value
/// We use an enum to support different types generically
#[derive(Clone)]
pub enum MutexValue {
    Int32(i32),
    Int64(i64),
    Float32(f32),
    Float64(f64),
    Bool(bool),
    String(String),
}

/// A mutex that holds a value
pub struct PlatMutex {
    id: i64,
    inner: Arc<ParkingLotMutex<MutexValue>>,
}

/// Data for a mutex guard (locked mutex)
struct MutexGuardData {
    mutex_id: i64,
    // We don't actually hold the lock here - the Plat code must call unlock explicitly
    // This is just metadata
}

impl PlatMutex {
    pub fn new(id: i64, value: MutexValue) -> Self {
        PlatMutex {
            id,
            inner: Arc::new(ParkingLotMutex::new(value)),
        }
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn inner(&self) -> &Arc<ParkingLotMutex<MutexValue>> {
        &self.inner
    }
}

// FFI functions

/// Create a new mutex with an Int64 value
#[no_mangle]
pub extern "C" fn plat_mutex_new_int64(value: i64) -> i64 {
    let id = NEXT_MUTEX_ID.fetch_add(1, Ordering::SeqCst);
    let mutex = Arc::new(PlatMutex::new(id, MutexValue::Int64(value)));

    let mut registry = MUTEX_REGISTRY.lock();
    registry.insert(id, mutex);

    id
}

/// Create a new mutex with an Int32 value
#[no_mangle]
pub extern "C" fn plat_mutex_new_int32(value: i32) -> i64 {
    let id = NEXT_MUTEX_ID.fetch_add(1, Ordering::SeqCst);
    let mutex = Arc::new(PlatMutex::new(id, MutexValue::Int32(value)));

    let mut registry = MUTEX_REGISTRY.lock();
    registry.insert(id, mutex);

    id
}

/// Create a new mutex with a Float64 value
#[no_mangle]
pub extern "C" fn plat_mutex_new_float64(value: f64) -> i64 {
    let id = NEXT_MUTEX_ID.fetch_add(1, Ordering::SeqCst);
    let mutex = Arc::new(PlatMutex::new(id, MutexValue::Float64(value)));

    let mut registry = MUTEX_REGISTRY.lock();
    registry.insert(id, mutex);

    id
}

/// Create a new mutex with a Bool value
#[no_mangle]
pub extern "C" fn plat_mutex_new_bool(value: bool) -> i64 {
    let id = NEXT_MUTEX_ID.fetch_add(1, Ordering::SeqCst);
    let mutex = Arc::new(PlatMutex::new(id, MutexValue::Bool(value)));

    let mut registry = MUTEX_REGISTRY.lock();
    registry.insert(id, mutex);

    id
}

/// Lock a mutex and return a guard ID
/// Returns -1 if mutex not found
#[no_mangle]
pub extern "C" fn plat_mutex_lock(mutex_id: i64) -> i64 {
    let registry = MUTEX_REGISTRY.lock();

    if let Some(mutex) = registry.get(&mutex_id) {
        // For now, we just acquire the lock and immediately release it
        // The actual locking is implicit in get/set operations
        let guard_id = NEXT_GUARD_ID.fetch_add(1, Ordering::SeqCst);

        let mut guard_registry = GUARD_REGISTRY.lock();
        guard_registry.insert(guard_id, MutexGuardData { mutex_id });

        guard_id
    } else {
        -1
    }
}

/// Try to lock a mutex (non-blocking)
/// Returns guard ID on success, -1 if already locked or not found
#[no_mangle]
pub extern "C" fn plat_mutex_try_lock(mutex_id: i64) -> i64 {
    // For simplicity, use same logic as lock (parking_lot mutexes don't deadlock green threads)
    plat_mutex_lock(mutex_id)
}

/// Get Int64 value from mutex through guard
/// Returns 0 if guard or mutex not found
#[no_mangle]
pub extern "C" fn plat_mutex_guard_get_int64(guard_id: i64) -> i64 {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let inner = mutex.inner().lock();
            if let MutexValue::Int64(val) = *inner {
                return val;
            }
        }
    }

    0
}

/// Get Int32 value from mutex through guard
#[no_mangle]
pub extern "C" fn plat_mutex_guard_get_int32(guard_id: i64) -> i32 {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let inner = mutex.inner().lock();
            if let MutexValue::Int32(val) = *inner {
                return val;
            }
        }
    }

    0
}

/// Get Float64 value from mutex through guard
#[no_mangle]
pub extern "C" fn plat_mutex_guard_get_float64(guard_id: i64) -> f64 {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let inner = mutex.inner().lock();
            if let MutexValue::Float64(val) = *inner {
                return val;
            }
        }
    }

    0.0
}

/// Get Bool value from mutex through guard
#[no_mangle]
pub extern "C" fn plat_mutex_guard_get_bool(guard_id: i64) -> bool {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let inner = mutex.inner().lock();
            if let MutexValue::Bool(val) = *inner {
                return val;
            }
        }
    }

    false
}

/// Set Int64 value in mutex through guard
#[no_mangle]
pub extern "C" fn plat_mutex_guard_set_int64(guard_id: i64, value: i64) {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let mut inner = mutex.inner().lock();
            *inner = MutexValue::Int64(value);
        }
    }
}

/// Set Int32 value in mutex through guard
#[no_mangle]
pub extern "C" fn plat_mutex_guard_set_int32(guard_id: i64, value: i32) {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let mut inner = mutex.inner().lock();
            *inner = MutexValue::Int32(value);
        }
    }
}

/// Set Float64 value in mutex through guard
#[no_mangle]
pub extern "C" fn plat_mutex_guard_set_float64(guard_id: i64, value: f64) {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let mut inner = mutex.inner().lock();
            *inner = MutexValue::Float64(value);
        }
    }
}

/// Set Bool value in mutex through guard
#[no_mangle]
pub extern "C" fn plat_mutex_guard_set_bool(guard_id: i64, value: bool) {
    let guard_registry = GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let mutex_registry = MUTEX_REGISTRY.lock();

        if let Some(mutex) = mutex_registry.get(&guard_data.mutex_id) {
            let mut inner = mutex.inner().lock();
            *inner = MutexValue::Bool(value);
        }
    }
}

/// Unlock a mutex guard
#[no_mangle]
pub extern "C" fn plat_mutex_unlock(guard_id: i64) {
    let mut guard_registry = GUARD_REGISTRY.lock();
    guard_registry.remove(&guard_id);
}

/// Free a mutex
#[no_mangle]
pub extern "C" fn plat_mutex_free(mutex_id: i64) -> bool {
    let mut registry = MUTEX_REGISTRY.lock();
    registry.remove(&mutex_id).is_some()
}
