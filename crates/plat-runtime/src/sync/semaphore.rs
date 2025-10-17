use std::sync::Arc;
use parking_lot::{Mutex as ParkingLotMutex, Condvar};
use std::collections::HashMap;
use lazy_static::lazy_static;
use std::sync::atomic::{AtomicI64, Ordering};

// Global semaphore registry
lazy_static! {
    static ref SEMAPHORE_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, Arc<PlatSemaphore>>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
}

static NEXT_SEMAPHORE_ID: AtomicI64 = AtomicI64::new(1);

/// A counting semaphore
pub struct PlatSemaphore {
    id: i64,
    permits: Arc<ParkingLotMutex<i64>>,
    condvar: Arc<Condvar>,
}

impl PlatSemaphore {
    pub fn new(id: i64, permits: i64) -> Self {
        PlatSemaphore {
            id,
            permits: Arc::new(ParkingLotMutex::new(permits)),
            condvar: Arc::new(Condvar::new()),
        }
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn acquire(&self) {
        let mut permits = self.permits.lock();
        while *permits <= 0 {
            self.condvar.wait(&mut permits);
        }
        *permits -= 1;
    }

    pub fn try_acquire(&self) -> bool {
        let mut permits = self.permits.lock();
        if *permits > 0 {
            *permits -= 1;
            true
        } else {
            false
        }
    }

    pub fn release(&self) {
        let mut permits = self.permits.lock();
        *permits += 1;
        self.condvar.notify_one();
    }

    pub fn available(&self) -> i64 {
        let permits = self.permits.lock();
        *permits
    }
}

// FFI functions

/// Create a new semaphore with initial permits
#[no_mangle]
pub extern "C" fn plat_semaphore_new(permits: i64) -> i64 {
    let id = NEXT_SEMAPHORE_ID.fetch_add(1, Ordering::SeqCst);
    let semaphore = Arc::new(PlatSemaphore::new(id, permits));

    let mut registry = SEMAPHORE_REGISTRY.lock();
    registry.insert(id, semaphore);

    id
}

/// Acquire a permit (blocks until available)
#[no_mangle]
pub extern "C" fn plat_semaphore_acquire(semaphore_id: i64) {
    let registry = SEMAPHORE_REGISTRY.lock();

    if let Some(semaphore) = registry.get(&semaphore_id) {
        let sem = Arc::clone(semaphore);
        drop(registry); // Release lock before potentially blocking
        sem.acquire();
    }
}

/// Try to acquire a permit (non-blocking)
/// Returns true if acquired, false otherwise
#[no_mangle]
pub extern "C" fn plat_semaphore_try_acquire(semaphore_id: i64) -> bool {
    let registry = SEMAPHORE_REGISTRY.lock();

    if let Some(semaphore) = registry.get(&semaphore_id) {
        semaphore.try_acquire()
    } else {
        false
    }
}

/// Release a permit
#[no_mangle]
pub extern "C" fn plat_semaphore_release(semaphore_id: i64) {
    let registry = SEMAPHORE_REGISTRY.lock();

    if let Some(semaphore) = registry.get(&semaphore_id) {
        semaphore.release();
    }
}

/// Get the number of available permits
#[no_mangle]
pub extern "C" fn plat_semaphore_available(semaphore_id: i64) -> i64 {
    let registry = SEMAPHORE_REGISTRY.lock();

    if let Some(semaphore) = registry.get(&semaphore_id) {
        semaphore.available()
    } else {
        0
    }
}

/// Free a semaphore
#[no_mangle]
pub extern "C" fn plat_semaphore_free(semaphore_id: i64) -> bool {
    let mut registry = SEMAPHORE_REGISTRY.lock();
    registry.remove(&semaphore_id).is_some()
}
