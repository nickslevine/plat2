// FFI functions for mathematical operations

#[no_mangle]
pub extern "C" fn plat_math_sqrt(x: f64) -> f64 {
    x.sqrt()
}

#[no_mangle]
pub extern "C" fn plat_math_pow(base: f64, exponent: f64) -> f64 {
    base.powf(exponent)
}

#[no_mangle]
pub extern "C" fn plat_math_sin(x: f64) -> f64 {
    x.sin()
}

#[no_mangle]
pub extern "C" fn plat_math_cos(x: f64) -> f64 {
    x.cos()
}

#[no_mangle]
pub extern "C" fn plat_math_tan(x: f64) -> f64 {
    x.tan()
}

#[no_mangle]
pub extern "C" fn plat_math_asin(x: f64) -> f64 {
    x.asin()
}

#[no_mangle]
pub extern "C" fn plat_math_acos(x: f64) -> f64 {
    x.acos()
}

#[no_mangle]
pub extern "C" fn plat_math_atan(x: f64) -> f64 {
    x.atan()
}

#[no_mangle]
pub extern "C" fn plat_math_atan2(y: f64, x: f64) -> f64 {
    y.atan2(x)
}

#[no_mangle]
pub extern "C" fn plat_math_sinh(x: f64) -> f64 {
    x.sinh()
}

#[no_mangle]
pub extern "C" fn plat_math_cosh(x: f64) -> f64 {
    x.cosh()
}

#[no_mangle]
pub extern "C" fn plat_math_tanh(x: f64) -> f64 {
    x.tanh()
}

#[no_mangle]
pub extern "C" fn plat_math_exp(x: f64) -> f64 {
    x.exp()
}

#[no_mangle]
pub extern "C" fn plat_math_ln(x: f64) -> f64 {
    x.ln()
}

#[no_mangle]
pub extern "C" fn plat_math_log10(x: f64) -> f64 {
    x.log10()
}

#[no_mangle]
pub extern "C" fn plat_math_log2(x: f64) -> f64 {
    x.log2()
}

#[no_mangle]
pub extern "C" fn plat_math_abs_i32(x: i32) -> i32 {
    x.abs()
}

#[no_mangle]
pub extern "C" fn plat_math_abs_i64(x: i64) -> i64 {
    x.abs()
}

#[no_mangle]
pub extern "C" fn plat_math_abs_f64(x: f64) -> f64 {
    x.abs()
}

#[no_mangle]
pub extern "C" fn plat_math_floor(x: f64) -> f64 {
    x.floor()
}

#[no_mangle]
pub extern "C" fn plat_math_ceil(x: f64) -> f64 {
    x.ceil()
}

#[no_mangle]
pub extern "C" fn plat_math_round(x: f64) -> f64 {
    x.round()
}

#[no_mangle]
pub extern "C" fn plat_math_trunc(x: f64) -> f64 {
    x.trunc()
}

#[no_mangle]
pub extern "C" fn plat_math_min_i32(a: i32, b: i32) -> i32 {
    a.min(b)
}

#[no_mangle]
pub extern "C" fn plat_math_min_i64(a: i64, b: i64) -> i64 {
    a.min(b)
}

#[no_mangle]
pub extern "C" fn plat_math_min_f64(a: f64, b: f64) -> f64 {
    a.min(b)
}

#[no_mangle]
pub extern "C" fn plat_math_max_i32(a: i32, b: i32) -> i32 {
    a.max(b)
}

#[no_mangle]
pub extern "C" fn plat_math_max_i64(a: i64, b: i64) -> i64 {
    a.max(b)
}

#[no_mangle]
pub extern "C" fn plat_math_max_f64(a: f64, b: f64) -> f64 {
    a.max(b)
}

#[no_mangle]
pub extern "C" fn plat_math_clamp_i32(value: i32, min: i32, max: i32) -> i32 {
    value.clamp(min, max)
}

#[no_mangle]
pub extern "C" fn plat_math_clamp_i64(value: i64, min: i64, max: i64) -> i64 {
    value.clamp(min, max)
}

#[no_mangle]
pub extern "C" fn plat_math_clamp_f64(value: f64, min: f64, max: f64) -> f64 {
    value.clamp(min, max)
}

// Mathematical constants
#[no_mangle]
pub extern "C" fn plat_math_pi() -> f64 {
    std::f64::consts::PI
}

#[no_mangle]
pub extern "C" fn plat_math_e() -> f64 {
    std::f64::consts::E
}

#[no_mangle]
pub extern "C" fn plat_math_tau() -> f64 {
    std::f64::consts::TAU
}
