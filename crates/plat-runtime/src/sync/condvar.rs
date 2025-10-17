use std::sync::Arc;
use parking_lot::Condvar as ParkingLotCondvar;
use std::collections::HashMap;
use lazy_static::lazy_static;
use std::sync::atomic::{AtomicI64, Ordering};

// Global condvar registry
lazy_static! {
    static ref CONDVAR_REGISTRY: Arc<parking_lot::Mutex<HashMap<i64, Arc<ParkingLotCondvar>>>> =
        Arc::new(parking_lot::Mutex::new(HashMap::new()));
}

static NEXT_CONDVAR_ID: AtomicI64 = AtomicI64::new(1);

// FFI functions

/// Create a new condition variable
#[no_mangle]
pub extern "C" fn plat_condvar_new() -> i64 {
    let id = NEXT_CONDVAR_ID.fetch_add(1, Ordering::SeqCst);
    let condvar = Arc::new(ParkingLotCondvar::new());

    let mut registry = CONDVAR_REGISTRY.lock();
    registry.insert(id, condvar);

    id
}

/// Notify one waiting thread
#[no_mangle]
pub extern "C" fn plat_condvar_notify_one(condvar_id: i64) {
    let registry = CONDVAR_REGISTRY.lock();

    if let Some(condvar) = registry.get(&condvar_id) {
        condvar.notify_one();
    }
}

/// Notify all waiting threads
#[no_mangle]
pub extern "C" fn plat_condvar_notify_all(condvar_id: i64) {
    let registry = CONDVAR_REGISTRY.lock();

    if let Some(condvar) = registry.get(&condvar_id) {
        condvar.notify_all();
    }
}

/// Free a condition variable
#[no_mangle]
pub extern "C" fn plat_condvar_free(condvar_id: i64) -> bool {
    let mut registry = CONDVAR_REGISTRY.lock();
    registry.remove(&condvar_id).is_some()
}

// Note: The wait() function is tricky because it needs to work with mutex guards.
// For now, we'll implement a simpler version that works with our mutex guards.
// A full implementation would require more complex integration with the mutex module.
