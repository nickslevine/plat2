use std::sync::Arc;
use parking_lot::{Mutex as ParkingLotMutex, Condvar};
use std::collections::{HashMap, VecDeque};
use lazy_static::lazy_static;
use std::sync::atomic::{AtomicI64, Ordering};

use super::mutex::MutexValue;

// Global channel registry
lazy_static! {
    static ref CHANNEL_REGISTRY: Arc<ParkingLotMutex<HashMap<i64, Arc<PlatChannel>>>> =
        Arc::new(ParkingLotMutex::new(HashMap::new()));
}

static NEXT_CHANNEL_ID: AtomicI64 = AtomicI64::new(1);

/// A channel for sending values between tasks
pub struct PlatChannel {
    id: i64,
    state: Arc<ParkingLotMutex<ChannelState>>,
    sender_cv: Arc<Condvar>,
    receiver_cv: Arc<Condvar>,
}

struct ChannelState {
    queue: VecDeque<MutexValue>,
    capacity: i64, // 0 = unbounded
    closed: bool,
}

impl PlatChannel {
    pub fn new(id: i64, capacity: i64) -> Self {
        PlatChannel {
            id,
            state: Arc::new(ParkingLotMutex::new(ChannelState {
                queue: VecDeque::new(),
                capacity,
                closed: false,
            })),
            sender_cv: Arc::new(Condvar::new()),
            receiver_cv: Arc::new(Condvar::new()),
        }
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn send(&self, value: MutexValue) -> bool {
        let mut state = self.state.lock();

        if state.closed {
            return false;
        }

        // If bounded, wait for space
        if state.capacity > 0 {
            while state.queue.len() as i64 >= state.capacity && !state.closed {
                self.sender_cv.wait(&mut state);
            }

            if state.closed {
                return false;
            }
        }

        state.queue.push_back(value);
        self.receiver_cv.notify_one();
        true
    }

    pub fn recv(&self) -> Option<MutexValue> {
        let mut state = self.state.lock();

        // Wait for data or close
        while state.queue.is_empty() && !state.closed {
            self.receiver_cv.wait(&mut state);
        }

        if let Some(value) = state.queue.pop_front() {
            self.sender_cv.notify_one();
            Some(value)
        } else {
            None
        }
    }

    pub fn try_recv(&self) -> Option<MutexValue> {
        let mut state = self.state.lock();

        if let Some(value) = state.queue.pop_front() {
            self.sender_cv.notify_one();
            Some(value)
        } else {
            None
        }
    }

    pub fn close(&self) {
        let mut state = self.state.lock();
        state.closed = true;
        self.sender_cv.notify_all();
        self.receiver_cv.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        let state = self.state.lock();
        state.closed
    }
}

// FFI functions

/// Create a new channel with capacity (0 = unbounded)
#[no_mangle]
pub extern "C" fn plat_channel_new(capacity: i64) -> i64 {
    let id = NEXT_CHANNEL_ID.fetch_add(1, Ordering::SeqCst);
    let channel = Arc::new(PlatChannel::new(id, capacity));

    let mut registry = CHANNEL_REGISTRY.lock();
    registry.insert(id, channel);

    id
}

/// Send an Int64 value through the channel
/// Returns true on success, false if closed
#[no_mangle]
pub extern "C" fn plat_channel_send_int64(channel_id: i64, value: i64) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);
        chan.send(MutexValue::Int64(value))
    } else {
        false
    }
}

/// Send an Int32 value through the channel
#[no_mangle]
pub extern "C" fn plat_channel_send_int32(channel_id: i64, value: i32) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);
        chan.send(MutexValue::Int32(value))
    } else {
        false
    }
}

/// Send a Float64 value through the channel
#[no_mangle]
pub extern "C" fn plat_channel_send_float64(channel_id: i64, value: f64) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);
        chan.send(MutexValue::Float64(value))
    } else {
        false
    }
}

/// Send a Bool value through the channel
#[no_mangle]
pub extern "C" fn plat_channel_send_bool(channel_id: i64, value: bool) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);
        chan.send(MutexValue::Bool(value))
    } else {
        false
    }
}

/// Receive an Int64 value from the channel (blocking)
/// Returns (success, value) where success is false if channel closed and empty
#[no_mangle]
pub extern "C" fn plat_channel_recv_int64(channel_id: i64, out_value: *mut i64) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);

        if let Some(MutexValue::Int64(value)) = chan.recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Receive an Int32 value from the channel (blocking)
#[no_mangle]
pub extern "C" fn plat_channel_recv_int32(channel_id: i64, out_value: *mut i32) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);

        if let Some(MutexValue::Int32(value)) = chan.recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Receive a Float64 value from the channel (blocking)
#[no_mangle]
pub extern "C" fn plat_channel_recv_float64(channel_id: i64, out_value: *mut f64) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);

        if let Some(MutexValue::Float64(value)) = chan.recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Receive a Bool value from the channel (blocking)
#[no_mangle]
pub extern "C" fn plat_channel_recv_bool(channel_id: i64, out_value: *mut bool) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        let chan = Arc::clone(channel);
        drop(registry);

        if let Some(MutexValue::Bool(value)) = chan.recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Try to receive an Int64 value (non-blocking)
#[no_mangle]
pub extern "C" fn plat_channel_try_recv_int64(channel_id: i64, out_value: *mut i64) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        if let Some(MutexValue::Int64(value)) = channel.try_recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Try to receive an Int32 value (non-blocking)
#[no_mangle]
pub extern "C" fn plat_channel_try_recv_int32(channel_id: i64, out_value: *mut i32) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        if let Some(MutexValue::Int32(value)) = channel.try_recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Try to receive a Float64 value (non-blocking)
#[no_mangle]
pub extern "C" fn plat_channel_try_recv_float64(channel_id: i64, out_value: *mut f64) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        if let Some(MutexValue::Float64(value)) = channel.try_recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Try to receive a Bool value (non-blocking)
#[no_mangle]
pub extern "C" fn plat_channel_try_recv_bool(channel_id: i64, out_value: *mut bool) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        if let Some(MutexValue::Bool(value)) = channel.try_recv() {
            unsafe {
                *out_value = value;
            }
            true
        } else {
            false
        }
    } else {
        false
    }
}

/// Close a channel
#[no_mangle]
pub extern "C" fn plat_channel_close(channel_id: i64) {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        channel.close();
    }
}

/// Check if a channel is closed
#[no_mangle]
pub extern "C" fn plat_channel_is_closed(channel_id: i64) -> bool {
    let registry = CHANNEL_REGISTRY.lock();

    if let Some(channel) = registry.get(&channel_id) {
        channel.is_closed()
    } else {
        true
    }
}

/// Free a channel
#[no_mangle]
pub extern "C" fn plat_channel_free(channel_id: i64) -> bool {
    let mut registry = CHANNEL_REGISTRY.lock();
    registry.remove(&channel_id).is_some()
}
