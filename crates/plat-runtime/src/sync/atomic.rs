use std::sync::atomic::{AtomicI64, AtomicI32, AtomicBool, Ordering};
use std::sync::Arc;
use parking_lot::Mutex as ParkingLotMutex;
use std::collections::HashMap;
use lazy_static::lazy_static;

// Global atomic registries
lazy_static! {
    static ref ATOMIC_I64_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, Arc<AtomicI64>>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
    static ref ATOMIC_I32_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, Arc<AtomicI32>>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
    static ref ATOMIC_BOOL_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, Arc<AtomicBool>>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
}

static NEXT_ATOMIC_I64_ID: AtomicI64 = AtomicI64::new(1);
static NEXT_ATOMIC_I32_ID: AtomicI64 = AtomicI64::new(1);
static NEXT_ATOMIC_BOOL_ID: AtomicI64 = AtomicI64::new(1);

// AtomicInt64 FFI functions

/// Create a new AtomicInt64
#[no_mangle]
pub extern "C" fn plat_atomic_i64_new(value: i64) -> i64 {
    let id = NEXT_ATOMIC_I64_ID.fetch_add(1, Ordering::SeqCst);
    let atomic = Arc::new(AtomicI64::new(value));

    let mut registry = ATOMIC_I64_REGISTRY.lock();
    registry.insert(id, atomic);

    id
}

/// Load value from AtomicInt64
#[no_mangle]
pub extern "C" fn plat_atomic_i64_load(atomic_id: i64) -> i64 {
    let registry = ATOMIC_I64_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.load(Ordering::SeqCst)
    } else {
        0
    }
}

/// Store value to AtomicInt64
#[no_mangle]
pub extern "C" fn plat_atomic_i64_store(atomic_id: i64, value: i64) {
    let registry = ATOMIC_I64_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.store(value, Ordering::SeqCst);
    }
}

/// Fetch and add to AtomicInt64, returns old value
#[no_mangle]
pub extern "C" fn plat_atomic_i64_fetch_add(atomic_id: i64, delta: i64) -> i64 {
    let registry = ATOMIC_I64_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.fetch_add(delta, Ordering::SeqCst)
    } else {
        0
    }
}

/// Fetch and subtract from AtomicInt64, returns old value
#[no_mangle]
pub extern "C" fn plat_atomic_i64_fetch_sub(atomic_id: i64, delta: i64) -> i64 {
    let registry = ATOMIC_I64_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.fetch_sub(delta, Ordering::SeqCst)
    } else {
        0
    }
}

/// Compare and swap AtomicInt64
/// Returns true if the swap was successful
#[no_mangle]
pub extern "C" fn plat_atomic_i64_compare_and_swap(
    atomic_id: i64,
    expected: i64,
    new_val: i64,
) -> bool {
    let registry = ATOMIC_I64_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic
            .compare_exchange(expected, new_val, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    } else {
        false
    }
}

/// Free an AtomicInt64
#[no_mangle]
pub extern "C" fn plat_atomic_i64_free(atomic_id: i64) -> bool {
    let mut registry = ATOMIC_I64_REGISTRY.lock();
    registry.remove(&atomic_id).is_some()
}

// AtomicInt32 FFI functions

/// Create a new AtomicInt32
#[no_mangle]
pub extern "C" fn plat_atomic_i32_new(value: i32) -> i64 {
    let id = NEXT_ATOMIC_I32_ID.fetch_add(1, Ordering::SeqCst);
    let atomic = Arc::new(AtomicI32::new(value));

    let mut registry = ATOMIC_I32_REGISTRY.lock();
    registry.insert(id, atomic);

    id
}

/// Load value from AtomicInt32
#[no_mangle]
pub extern "C" fn plat_atomic_i32_load(atomic_id: i64) -> i32 {
    let registry = ATOMIC_I32_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.load(Ordering::SeqCst)
    } else {
        0
    }
}

/// Store value to AtomicInt32
#[no_mangle]
pub extern "C" fn plat_atomic_i32_store(atomic_id: i64, value: i32) {
    let registry = ATOMIC_I32_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.store(value, Ordering::SeqCst);
    }
}

/// Fetch and add to AtomicInt32, returns old value
#[no_mangle]
pub extern "C" fn plat_atomic_i32_fetch_add(atomic_id: i64, delta: i32) -> i32 {
    let registry = ATOMIC_I32_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.fetch_add(delta, Ordering::SeqCst)
    } else {
        0
    }
}

/// Fetch and subtract from AtomicInt32, returns old value
#[no_mangle]
pub extern "C" fn plat_atomic_i32_fetch_sub(atomic_id: i64, delta: i32) -> i32 {
    let registry = ATOMIC_I32_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.fetch_sub(delta, Ordering::SeqCst)
    } else {
        0
    }
}

/// Compare and swap AtomicInt32
#[no_mangle]
pub extern "C" fn plat_atomic_i32_compare_and_swap(
    atomic_id: i64,
    expected: i32,
    new_val: i32,
) -> bool {
    let registry = ATOMIC_I32_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic
            .compare_exchange(expected, new_val, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    } else {
        false
    }
}

/// Free an AtomicInt32
#[no_mangle]
pub extern "C" fn plat_atomic_i32_free(atomic_id: i64) -> bool {
    let mut registry = ATOMIC_I32_REGISTRY.lock();
    registry.remove(&atomic_id).is_some()
}

// AtomicBool FFI functions

/// Create a new AtomicBool
#[no_mangle]
pub extern "C" fn plat_atomic_bool_new(value: bool) -> i64 {
    let id = NEXT_ATOMIC_BOOL_ID.fetch_add(1, Ordering::SeqCst);
    let atomic = Arc::new(AtomicBool::new(value));

    let mut registry = ATOMIC_BOOL_REGISTRY.lock();
    registry.insert(id, atomic);

    id
}

/// Load value from AtomicBool
#[no_mangle]
pub extern "C" fn plat_atomic_bool_load(atomic_id: i64) -> bool {
    let registry = ATOMIC_BOOL_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.load(Ordering::SeqCst)
    } else {
        false
    }
}

/// Store value to AtomicBool
#[no_mangle]
pub extern "C" fn plat_atomic_bool_store(atomic_id: i64, value: bool) {
    let registry = ATOMIC_BOOL_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.store(value, Ordering::SeqCst);
    }
}

/// Swap AtomicBool value, returns old value
#[no_mangle]
pub extern "C" fn plat_atomic_bool_swap(atomic_id: i64, value: bool) -> bool {
    let registry = ATOMIC_BOOL_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic.swap(value, Ordering::SeqCst)
    } else {
        false
    }
}

/// Compare and swap AtomicBool
#[no_mangle]
pub extern "C" fn plat_atomic_bool_compare_and_swap(
    atomic_id: i64,
    expected: bool,
    new_val: bool,
) -> bool {
    let registry = ATOMIC_BOOL_REGISTRY.lock();

    if let Some(atomic) = registry.get(&atomic_id) {
        atomic
            .compare_exchange(expected, new_val, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    } else {
        false
    }
}

/// Free an AtomicBool
#[no_mangle]
pub extern "C" fn plat_atomic_bool_free(atomic_id: i64) -> bool {
    let mut registry = ATOMIC_BOOL_REGISTRY.lock();
    registry.remove(&atomic_id).is_some()
}
