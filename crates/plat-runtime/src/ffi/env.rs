use std::env;
use std::ffi::CString;
use std::os::raw::c_char;
use super::core::plat_gc_alloc;

/// Compute variant discriminant using same hash as codegen
fn variant_hash(name: &str) -> u32 {
    let mut hash = 0u32;
    for byte in name.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
    }
    hash
}

/// Get an environment variable
/// Returns an Option<String> enum pointer
#[no_mangle]
pub extern "C" fn plat_env_get(name_ptr: *const c_char) -> i64 {
    unsafe fn create_option_none() -> i64 {
        let none_disc = variant_hash("None");
        // Heap-allocated: [discriminant:i32][padding:i32][dummy:i64]
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = none_disc as i32;
        ptr as i64
    }

    unsafe fn create_option_some(value_ptr: i64) -> i64 {
        let some_disc = variant_hash("Some");
        // Heap-allocated: [discriminant:i32][padding:i32][value_ptr:i64]
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = some_disc as i32;
        let val_ptr = ptr.add(2) as *mut i64;
        *val_ptr = value_ptr;
        ptr as i64
    }

    if name_ptr.is_null() {
        return unsafe { create_option_none() };
    }

    let name_str = unsafe {
        match std::ffi::CStr::from_ptr(name_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return create_option_none(),
        }
    };

    match env::var(name_str) {
        Ok(value) => {
            match CString::new(value) {
                Ok(c_string) => {
                    let value_ptr = c_string.into_raw() as i64;
                    unsafe { create_option_some(value_ptr) }
                }
                Err(_) => unsafe { create_option_none() },
            }
        }
        Err(_) => unsafe { create_option_none() },
    }
}

/// Set an environment variable
/// Returns 1 on success, 0 on failure
#[no_mangle]
pub extern "C" fn plat_env_set(name: *const c_char, value: *const c_char) -> i32 {
    if name.is_null() || value.is_null() {
        return 0;
    }

    let name_str = unsafe {
        match std::ffi::CStr::from_ptr(name).to_str() {
            Ok(s) => s,
            Err(_) => return 0,
        }
    };

    let value_str = unsafe {
        match std::ffi::CStr::from_ptr(value).to_str() {
            Ok(s) => s,
            Err(_) => return 0,
        }
    };

    env::set_var(name_str, value_str);
    1
}

/// Get all environment variables as a newline-separated string
/// Returns null pointer on error
#[no_mangle]
pub extern "C" fn plat_env_vars() -> *mut c_char {
    let mut result = String::new();

    for (key, value) in env::vars() {
        result.push_str(&key);
        result.push('=');
        result.push_str(&value);
        result.push('\n');
    }

    match CString::new(result) {
        Ok(c_string) => c_string.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Remove/unset an environment variable
/// Returns 1 on success, 0 on failure
#[no_mangle]
pub extern "C" fn plat_env_remove(name: *const c_char) -> i32 {
    if name.is_null() {
        return 0;
    }

    let name_str = unsafe {
        match std::ffi::CStr::from_ptr(name).to_str() {
            Ok(s) => s,
            Err(_) => return 0,
        }
    };

    env::remove_var(name_str);
    1
}

/// Get current working directory
/// Returns an Option<String> enum pointer
#[no_mangle]
pub extern "C" fn plat_env_current_dir() -> i64 {
    unsafe fn create_option_none() -> i64 {
        let none_disc = variant_hash("None");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = none_disc as i32;
        ptr as i64
    }

    unsafe fn create_option_some(value_ptr: i64) -> i64 {
        let some_disc = variant_hash("Some");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = some_disc as i32;
        let val_ptr = ptr.add(2) as *mut i64;
        *val_ptr = value_ptr;
        ptr as i64
    }

    match env::current_dir() {
        Ok(path) => {
            let path_str = path.to_string_lossy().to_string();
            match CString::new(path_str) {
                Ok(c_string) => {
                    let value_ptr = c_string.into_raw() as i64;
                    unsafe { create_option_some(value_ptr) }
                }
                Err(_) => unsafe { create_option_none() },
            }
        }
        Err(_) => unsafe { create_option_none() },
    }
}

/// Set current working directory
/// Returns 1 on success, 0 on failure
#[no_mangle]
pub extern "C" fn plat_env_set_current_dir(path: *const c_char) -> i32 {
    if path.is_null() {
        return 0;
    }

    let path_str = unsafe {
        match std::ffi::CStr::from_ptr(path).to_str() {
            Ok(s) => s,
            Err(_) => return 0,
        }
    };

    match env::set_current_dir(path_str) {
        Ok(_) => 1,
        Err(_) => 0,
    }
}

/// Get user's home directory
/// Returns an Option<String> enum pointer
#[no_mangle]
pub extern "C" fn plat_env_home_dir() -> i64 {
    unsafe fn create_option_none() -> i64 {
        let none_disc = variant_hash("None");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = none_disc as i32;
        ptr as i64
    }

    unsafe fn create_option_some(value_ptr: i64) -> i64 {
        let some_disc = variant_hash("Some");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = some_disc as i32;
        let val_ptr = ptr.add(2) as *mut i64;
        *val_ptr = value_ptr;
        ptr as i64
    }

    // Rust's home_dir is deprecated, so we implement it manually
    #[cfg(target_os = "windows")]
    let home_result = env::var("USERPROFILE").or_else(|_| {
        env::var("HOMEDRIVE").and_then(|homedrive| {
            env::var("HOMEPATH").map(|homepath| format!("{}{}", homedrive, homepath))
        })
    });

    #[cfg(not(target_os = "windows"))]
    let home_result = env::var("HOME");

    match home_result {
        Ok(home) => match CString::new(home) {
            Ok(c_string) => {
                let value_ptr = c_string.into_raw() as i64;
                unsafe { create_option_some(value_ptr) }
            }
            Err(_) => unsafe { create_option_none() },
        },
        Err(_) => unsafe { create_option_none() },
    }
}

/// Get system temporary directory
/// Returns null pointer on error
#[no_mangle]
pub extern "C" fn plat_env_temp_dir() -> *mut c_char {
    let temp = env::temp_dir();
    let temp_str = temp.to_string_lossy().to_string();

    match CString::new(temp_str) {
        Ok(c_string) => c_string.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Get current executable path
/// Returns an Option<String> enum pointer
#[no_mangle]
pub extern "C" fn plat_env_exe_path() -> i64 {
    unsafe fn create_option_none() -> i64 {
        let none_disc = variant_hash("None");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = none_disc as i32;
        ptr as i64
    }

    unsafe fn create_option_some(value_ptr: i64) -> i64 {
        let some_disc = variant_hash("Some");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = some_disc as i32;
        let val_ptr = ptr.add(2) as *mut i64;
        *val_ptr = value_ptr;
        ptr as i64
    }

    match env::current_exe() {
        Ok(path) => {
            let path_str = path.to_string_lossy().to_string();
            match CString::new(path_str) {
                Ok(c_string) => {
                    let value_ptr = c_string.into_raw() as i64;
                    unsafe { create_option_some(value_ptr) }
                }
                Err(_) => unsafe { create_option_none() },
            }
        }
        Err(_) => unsafe { create_option_none() },
    }
}

/// Get current username
/// Returns an Option<String> enum pointer
#[no_mangle]
pub extern "C" fn plat_env_username() -> i64 {
    unsafe fn create_option_none() -> i64 {
        let none_disc = variant_hash("None");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = none_disc as i32;
        ptr as i64
    }

    unsafe fn create_option_some(value_ptr: i64) -> i64 {
        let some_disc = variant_hash("Some");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = some_disc as i32;
        let val_ptr = ptr.add(2) as *mut i64;
        *val_ptr = value_ptr;
        ptr as i64
    }

    #[cfg(target_os = "windows")]
    let var_name = "USERNAME";

    #[cfg(not(target_os = "windows"))]
    let var_name = "USER";

    match env::var(var_name) {
        Ok(username) => match CString::new(username) {
            Ok(c_string) => {
                let value_ptr = c_string.into_raw() as i64;
                unsafe { create_option_some(value_ptr) }
            }
            Err(_) => unsafe { create_option_none() },
        },
        Err(_) => unsafe { create_option_none() },
    }
}

/// Get system hostname
/// Returns an Option<String> enum pointer
#[no_mangle]
pub extern "C" fn plat_env_hostname() -> i64 {
    unsafe fn create_option_none() -> i64 {
        let none_disc = variant_hash("None");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = none_disc as i32;
        ptr as i64
    }

    unsafe fn create_option_some(value_ptr: i64) -> i64 {
        let some_disc = variant_hash("Some");
        let ptr = plat_gc_alloc(16) as *mut i32;
        *ptr = some_disc as i32;
        let val_ptr = ptr.add(2) as *mut i64;
        *val_ptr = value_ptr;
        ptr as i64
    }

    // For hostname, we need to use platform-specific code or rely on the hostname crate
    // For now, we'll try to get it from environment variables
    #[cfg(target_os = "windows")]
    let var_name = "COMPUTERNAME";

    #[cfg(not(target_os = "windows"))]
    let var_name = "HOSTNAME";

    match env::var(var_name) {
        Ok(hostname) => match CString::new(hostname) {
            Ok(c_string) => {
                let value_ptr = c_string.into_raw() as i64;
                unsafe { create_option_some(value_ptr) }
            }
            Err(_) => unsafe { create_option_none() },
        },
        Err(_) => {
            // Fallback: try reading from /proc/sys/kernel/hostname on Linux
            #[cfg(target_os = "linux")]
            {
                if let Ok(hostname) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
                    let hostname = hostname.trim().to_string();
                    if let Ok(c_string) = CString::new(hostname) {
                        let value_ptr = c_string.into_raw() as i64;
                        return unsafe { create_option_some(value_ptr) };
                    }
                }
            }
            unsafe { create_option_none() }
        }
    }
}
