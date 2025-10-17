use std::sync::Arc;
use parking_lot::{Mutex as ParkingLotMutex, Condvar};
use std::collections::HashMap;
use lazy_static::lazy_static;
use std::sync::atomic::{AtomicI64, Ordering};

// Global barrier registry
lazy_static! {
    static ref BARRIER_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, Arc<PlatBarrier>>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
}

static NEXT_BARRIER_ID: AtomicI64 = AtomicI64::new(1);

/// A barrier for synchronizing multiple tasks
pub struct PlatBarrier {
    id: i64,
    count: Arc<ParkingLotMutex<BarrierState>>,
    condvar: Arc<Condvar>,
}

struct BarrierState {
    threshold: i64,
    current: i64,
    generation: i64,
}

impl PlatBarrier {
    pub fn new(id: i64, count: i64) -> Self {
        PlatBarrier {
            id,
            count: Arc::new(ParkingLotMutex::new(BarrierState {
                threshold: count,
                current: 0,
                generation: 0,
            })),
            condvar: Arc::new(Condvar::new()),
        }
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn wait(&self) -> i64 {
        let mut state = self.count.lock();
        let generation = state.generation;

        state.current += 1;

        if state.current >= state.threshold {
            // Last thread to arrive
            state.current = 0;
            state.generation += 1;
            self.condvar.notify_all();
            0 // Leader returns 0
        } else {
            // Wait for all threads
            while state.generation == generation {
                self.condvar.wait(&mut state);
            }
            state.current.saturating_sub(1) // Return arrival index (approximate)
        }
    }
}

// FFI functions

/// Create a new barrier for count tasks
#[no_mangle]
pub extern "C" fn plat_barrier_new(count: i64) -> i64 {
    let id = NEXT_BARRIER_ID.fetch_add(1, Ordering::SeqCst);
    let barrier = Arc::new(PlatBarrier::new(id, count));

    let mut registry = BARRIER_REGISTRY.lock();
    registry.insert(id, barrier);

    id
}

/// Wait at the barrier
/// Returns 0 if this is the last thread to arrive, otherwise a positive number
#[no_mangle]
pub extern "C" fn plat_barrier_wait(barrier_id: i64) -> i64 {
    let registry = BARRIER_REGISTRY.lock();

    if let Some(barrier) = registry.get(&barrier_id) {
        let bar = Arc::clone(barrier);
        drop(registry); // Release lock before potentially blocking
        bar.wait()
    } else {
        -1
    }
}

/// Free a barrier
#[no_mangle]
pub extern "C" fn plat_barrier_free(barrier_id: i64) -> bool {
    let mut registry = BARRIER_REGISTRY.lock();
    registry.remove(&barrier_id).is_some()
}
