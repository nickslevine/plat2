use std::sync::Arc;
use parking_lot::RwLock as ParkingLotRwLock;
use std::collections::HashMap;
use lazy_static::lazy_static;
use std::sync::atomic::{AtomicI64, Ordering};

use super::mutex::MutexValue;

// Global rwlock registry
lazy_static! {
    static ref RWLOCK_REGISTRY: Arc<parking_lot::Mutex<HashMap<i64, Arc<PlatRwLock>>>> =
        Arc::new(parking_lot::Mutex::new(HashMap::new()));
    static ref READ_GUARD_REGISTRY: Arc<parking_lot::Mutex<HashMap<i64, ReadGuardData>>> =
        Arc::new(parking_lot::Mutex::new(HashMap::new()));
    static ref WRITE_GUARD_REGISTRY: Arc<parking_lot::Mutex<HashMap<i64, WriteGuardData>>> =
        Arc::new(parking_lot::Mutex::new(HashMap::new()));
}

static NEXT_RWLOCK_ID: AtomicI64 = AtomicI64::new(1);
static NEXT_READ_GUARD_ID: AtomicI64 = AtomicI64::new(1);
static NEXT_WRITE_GUARD_ID: AtomicI64 = AtomicI64::new(1);

/// A read-write lock that holds a value
pub struct PlatRwLock {
    id: i64,
    inner: Arc<ParkingLotRwLock<MutexValue>>,
}

/// Data for a read guard
struct ReadGuardData {
    rwlock_id: i64,
}

/// Data for a write guard
struct WriteGuardData {
    rwlock_id: i64,
}

impl PlatRwLock {
    pub fn new(id: i64, value: MutexValue) -> Self {
        PlatRwLock {
            id,
            inner: Arc::new(ParkingLotRwLock::new(value)),
        }
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn inner(&self) -> &Arc<ParkingLotRwLock<MutexValue>> {
        &self.inner
    }
}

// FFI functions

/// Create a new rwlock with an Int64 value
#[no_mangle]
pub extern "C" fn plat_rwlock_new_int64(value: i64) -> i64 {
    let id = NEXT_RWLOCK_ID.fetch_add(1, Ordering::SeqCst);
    let rwlock = Arc::new(PlatRwLock::new(id, MutexValue::Int64(value)));

    let mut registry = RWLOCK_REGISTRY.lock();
    registry.insert(id, rwlock);

    id
}

/// Create a new rwlock with an Int32 value
#[no_mangle]
pub extern "C" fn plat_rwlock_new_int32(value: i32) -> i64 {
    let id = NEXT_RWLOCK_ID.fetch_add(1, Ordering::SeqCst);
    let rwlock = Arc::new(PlatRwLock::new(id, MutexValue::Int32(value)));

    let mut registry = RWLOCK_REGISTRY.lock();
    registry.insert(id, rwlock);

    id
}

/// Create a new rwlock with a Float64 value
#[no_mangle]
pub extern "C" fn plat_rwlock_new_float64(value: f64) -> i64 {
    let id = NEXT_RWLOCK_ID.fetch_add(1, Ordering::SeqCst);
    let rwlock = Arc::new(PlatRwLock::new(id, MutexValue::Float64(value)));

    let mut registry = RWLOCK_REGISTRY.lock();
    registry.insert(id, rwlock);

    id
}

/// Create a new rwlock with a Bool value
#[no_mangle]
pub extern "C" fn plat_rwlock_new_bool(value: bool) -> i64 {
    let id = NEXT_RWLOCK_ID.fetch_add(1, Ordering::SeqCst);
    let rwlock = Arc::new(PlatRwLock::new(id, MutexValue::Bool(value)));

    let mut registry = RWLOCK_REGISTRY.lock();
    registry.insert(id, rwlock);

    id
}

/// Acquire a read lock and return a read guard ID
#[no_mangle]
pub extern "C" fn plat_rwlock_read(rwlock_id: i64) -> i64 {
    let registry = RWLOCK_REGISTRY.lock();

    if let Some(_rwlock) = registry.get(&rwlock_id) {
        let guard_id = NEXT_READ_GUARD_ID.fetch_add(1, Ordering::SeqCst);

        let mut guard_registry = READ_GUARD_REGISTRY.lock();
        guard_registry.insert(guard_id, ReadGuardData { rwlock_id });

        guard_id
    } else {
        -1
    }
}

/// Try to acquire a read lock (non-blocking)
#[no_mangle]
pub extern "C" fn plat_rwlock_try_read(rwlock_id: i64) -> i64 {
    plat_rwlock_read(rwlock_id)
}

/// Acquire a write lock and return a write guard ID
#[no_mangle]
pub extern "C" fn plat_rwlock_write(rwlock_id: i64) -> i64 {
    let registry = RWLOCK_REGISTRY.lock();

    if let Some(_rwlock) = registry.get(&rwlock_id) {
        let guard_id = NEXT_WRITE_GUARD_ID.fetch_add(1, Ordering::SeqCst);

        let mut guard_registry = WRITE_GUARD_REGISTRY.lock();
        guard_registry.insert(guard_id, WriteGuardData { rwlock_id });

        guard_id
    } else {
        -1
    }
}

/// Try to acquire a write lock (non-blocking)
#[no_mangle]
pub extern "C" fn plat_rwlock_try_write(rwlock_id: i64) -> i64 {
    plat_rwlock_write(rwlock_id)
}

/// Get Int64 value through read guard
#[no_mangle]
pub extern "C" fn plat_rwlock_read_guard_get_int64(guard_id: i64) -> i64 {
    let guard_registry = READ_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Int64(val) = *inner {
                return val;
            }
        }
    }

    0
}

/// Get Int32 value through read guard
#[no_mangle]
pub extern "C" fn plat_rwlock_read_guard_get_int32(guard_id: i64) -> i32 {
    let guard_registry = READ_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Int32(val) = *inner {
                return val;
            }
        }
    }

    0
}

/// Get Float64 value through read guard
#[no_mangle]
pub extern "C" fn plat_rwlock_read_guard_get_float64(guard_id: i64) -> f64 {
    let guard_registry = READ_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Float64(val) = *inner {
                return val;
            }
        }
    }

    0.0
}

/// Get Bool value through read guard
#[no_mangle]
pub extern "C" fn plat_rwlock_read_guard_get_bool(guard_id: i64) -> bool {
    let guard_registry = READ_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Bool(val) = *inner {
                return val;
            }
        }
    }

    false
}

/// Get Int64 value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_get_int64(guard_id: i64) -> i64 {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Int64(val) = *inner {
                return val;
            }
        }
    }

    0
}

/// Get Int32 value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_get_int32(guard_id: i64) -> i32 {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Int32(val) = *inner {
                return val;
            }
        }
    }

    0
}

/// Get Float64 value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_get_float64(guard_id: i64) -> f64 {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Float64(val) = *inner {
                return val;
            }
        }
    }

    0.0
}

/// Get Bool value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_get_bool(guard_id: i64) -> bool {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let inner = rwlock.inner().read();
            if let MutexValue::Bool(val) = *inner {
                return val;
            }
        }
    }

    false
}

/// Set Int64 value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_set_int64(guard_id: i64, value: i64) {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let mut inner = rwlock.inner().write();
            *inner = MutexValue::Int64(value);
        }
    }
}

/// Set Int32 value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_set_int32(guard_id: i64, value: i32) {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let mut inner = rwlock.inner().write();
            *inner = MutexValue::Int32(value);
        }
    }
}

/// Set Float64 value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_set_float64(guard_id: i64, value: f64) {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let mut inner = rwlock.inner().write();
            *inner = MutexValue::Float64(value);
        }
    }
}

/// Set Bool value through write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_guard_set_bool(guard_id: i64, value: bool) {
    let guard_registry = WRITE_GUARD_REGISTRY.lock();

    if let Some(guard_data) = guard_registry.get(&guard_id) {
        let rwlock_registry = RWLOCK_REGISTRY.lock();

        if let Some(rwlock) = rwlock_registry.get(&guard_data.rwlock_id) {
            let mut inner = rwlock.inner().write();
            *inner = MutexValue::Bool(value);
        }
    }
}

/// Release a read guard
#[no_mangle]
pub extern "C" fn plat_rwlock_read_unlock(guard_id: i64) {
    let mut guard_registry = READ_GUARD_REGISTRY.lock();
    guard_registry.remove(&guard_id);
}

/// Release a write guard
#[no_mangle]
pub extern "C" fn plat_rwlock_write_unlock(guard_id: i64) {
    let mut guard_registry = WRITE_GUARD_REGISTRY.lock();
    guard_registry.remove(&guard_id);
}

/// Free a rwlock
#[no_mangle]
pub extern "C" fn plat_rwlock_free(rwlock_id: i64) -> bool {
    let mut registry = RWLOCK_REGISTRY.lock();
    registry.remove(&rwlock_id).is_some()
}
