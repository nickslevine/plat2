use rand::{Rng, SeedableRng};
use rand::rngs::StdRng;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

// Thread-local storage for seeded RNGs
thread_local! {
    static SEEDED_RNGS: RefCell<HashMap<i64, StdRng>> = RefCell::new(HashMap::new());
    static NEXT_RNG_ID: RefCell<i64> = RefCell::new(1);
}

// ============================================================================
// Thread-local default RNG functions
// ============================================================================

/// Generate a random Int32 in the range [min, max]
#[no_mangle]
pub extern "C" fn plat_random_int32(min: i32, max: i32) -> i32 {
    if min > max {
        return min;
    }

    let mut rng = rand::thread_rng();
    rng.gen_range(min..=max)
}

/// Generate a random Int64 in the range [min, max]
#[no_mangle]
pub extern "C" fn plat_random_int64(min: i64, max: i64) -> i64 {
    if min > max {
        return min;
    }

    let mut rng = rand::thread_rng();
    rng.gen_range(min..=max)
}

/// Generate a random Float64 in the range [0.0, 1.0)
#[no_mangle]
pub extern "C" fn plat_random_float64() -> f64 {
    let mut rng = rand::thread_rng();
    rng.gen()
}

/// Generate a random Float32 in the range [0.0, 1.0)
#[no_mangle]
pub extern "C" fn plat_random_float32() -> f32 {
    let mut rng = rand::thread_rng();
    rng.gen()
}

/// Generate a random Float64 in the range [min, max)
#[no_mangle]
pub extern "C" fn plat_random_float64_range(min: f64, max: f64) -> f64 {
    if min >= max {
        return min;
    }

    let mut rng = rand::thread_rng();
    rng.gen_range(min..max)
}

/// Generate a random Float32 in the range [min, max)
#[no_mangle]
pub extern "C" fn plat_random_float32_range(min: f32, max: f32) -> f32 {
    if min >= max {
        return min;
    }

    let mut rng = rand::thread_rng();
    rng.gen_range(min..max)
}

/// Generate a random boolean
#[no_mangle]
pub extern "C" fn plat_random_bool() -> i32 {
    let mut rng = rand::thread_rng();
    if rng.gen::<bool>() { 1 } else { 0 }
}

// ============================================================================
// Seeded RNG functions
// ============================================================================

/// Create a new seeded RNG with the given seed
/// Returns a unique RNG ID for this instance
#[no_mangle]
pub extern "C" fn plat_random_seed_create(seed: i64) -> i64 {
    SEEDED_RNGS.with(|rngs| {
        NEXT_RNG_ID.with(|next_id| {
            let mut rngs = rngs.borrow_mut();
            let mut next_id = next_id.borrow_mut();

            // Generate unique ID for this RNG
            let rng_id = *next_id;
            *next_id += 1;

            // Create a new RNG with the given seed
            let rng = StdRng::seed_from_u64(seed as u64);
            rngs.insert(rng_id, rng);

            rng_id
        })
    })
}

/// Generate a random Int32 with a seeded RNG
#[no_mangle]
pub extern "C" fn plat_random_int32_seeded(rng_id: i64, min: i32, max: i32) -> i32 {
    if min > max {
        return min;
    }

    SEEDED_RNGS.with(|rngs| {
        let mut rngs = rngs.borrow_mut();

        if let Some(rng) = rngs.get_mut(&rng_id) {
            rng.gen_range(min..=max)
        } else {
            // Fallback to thread_rng if the RNG doesn't exist
            let mut rng = rand::thread_rng();
            rng.gen_range(min..=max)
        }
    })
}

/// Generate a random Int64 with a seeded RNG
#[no_mangle]
pub extern "C" fn plat_random_int64_seeded(rng_id: i64, min: i64, max: i64) -> i64 {
    if min > max {
        return min;
    }

    SEEDED_RNGS.with(|rngs| {
        let mut rngs = rngs.borrow_mut();

        if let Some(rng) = rngs.get_mut(&rng_id) {
            rng.gen_range(min..=max)
        } else {
            let mut rng = rand::thread_rng();
            rng.gen_range(min..=max)
        }
    })
}

/// Generate a random Float64 with a seeded RNG
#[no_mangle]
pub extern "C" fn plat_random_float64_seeded(rng_id: i64) -> f64 {
    SEEDED_RNGS.with(|rngs| {
        let mut rngs = rngs.borrow_mut();

        if let Some(rng) = rngs.get_mut(&rng_id) {
            rng.gen()
        } else {
            let mut rng = rand::thread_rng();
            rng.gen()
        }
    })
}

/// Generate a random Float32 with a seeded RNG
#[no_mangle]
pub extern "C" fn plat_random_float32_seeded(rng_id: i64) -> f32 {
    SEEDED_RNGS.with(|rngs| {
        let mut rngs = rngs.borrow_mut();

        if let Some(rng) = rngs.get_mut(&rng_id) {
            rng.gen()
        } else {
            let mut rng = rand::thread_rng();
            rng.gen()
        }
    })
}

/// Generate a random Float64 in range with a seeded RNG
#[no_mangle]
pub extern "C" fn plat_random_float64_range_seeded(rng_id: i64, min: f64, max: f64) -> f64 {
    if min >= max {
        return min;
    }

    SEEDED_RNGS.with(|rngs| {
        let mut rngs = rngs.borrow_mut();

        if let Some(rng) = rngs.get_mut(&rng_id) {
            rng.gen_range(min..max)
        } else {
            let mut rng = rand::thread_rng();
            rng.gen_range(min..max)
        }
    })
}

/// Generate a random Float32 in range with a seeded RNG
#[no_mangle]
pub extern "C" fn plat_random_float32_range_seeded(rng_id: i64, min: f32, max: f32) -> f32 {
    if min >= max {
        return min;
    }

    SEEDED_RNGS.with(|rngs| {
        let mut rngs = rngs.borrow_mut();

        if let Some(rng) = rngs.get_mut(&rng_id) {
            rng.gen_range(min..max)
        } else {
            let mut rng = rand::thread_rng();
            rng.gen_range(min..max)
        }
    })
}

/// Generate a random boolean with a seeded RNG
#[no_mangle]
pub extern "C" fn plat_random_bool_seeded(rng_id: i64) -> i32 {
    SEEDED_RNGS.with(|rngs| {
        let mut rngs = rngs.borrow_mut();

        if let Some(rng) = rngs.get_mut(&rng_id) {
            if rng.gen::<bool>() { 1 } else { 0 }
        } else {
            let mut rng = rand::thread_rng();
            if rng.gen::<bool>() { 1 } else { 0 }
        }
    })
}

// ============================================================================
// Legacy aliases for backwards compatibility
// ============================================================================

/// Generate a random integer in the range [min, max] (Int64 version)
#[no_mangle]
pub extern "C" fn plat_random_int(min: i64, max: i64) -> i64 {
    plat_random_int64(min, max)
}

/// Generate a random float in the range [0.0, 1.0) (Float64 version)
#[no_mangle]
pub extern "C" fn plat_random_float() -> f64 {
    plat_random_float64()
}
