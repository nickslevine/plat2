use std::ffi::CStr;
use std::os::raw::c_char;
use std::sync::Mutex;
use std::collections::HashMap;
use regex::Regex;
use super::core::{plat_gc_alloc, plat_gc_alloc_atomic};
use super::array::plat_array_create_string;

// Global registry for compiled regexes (using Int32 handles)
lazy_static::lazy_static! {
    static ref REGEX_REGISTRY: Mutex<RegexRegistry> = Mutex::new(RegexRegistry::new());
}

struct RegexRegistry {
    regexes: HashMap<i32, Regex>,
    next_id: i32,
}

impl RegexRegistry {
    fn new() -> Self {
        RegexRegistry {
            regexes: HashMap::new(),
            next_id: 1,
        }
    }

    fn add(&mut self, regex: Regex) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        self.regexes.insert(id, regex);
        id
    }

    fn get(&self, id: i32) -> Option<&Regex> {
        self.regexes.get(&id)
    }

    fn remove(&mut self, id: i32) -> bool {
        self.regexes.remove(&id).is_some()
    }
}

/// Helper to compute variant discriminant hash
fn variant_hash(name: &str) -> u32 {
    let mut hash: u32 = 0;
    for byte in name.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
    }
    hash
}

/// Helper to create a Result<Int32, String> enum
unsafe fn create_result_int32(is_ok: bool, ok_value: i32, err_msg: &str) -> i64 {
    if is_ok {
        let ok_disc = variant_hash("Ok");
        // Heap-allocated: [discriminant:i32][value:i32]
        let ptr = plat_gc_alloc(8) as *mut i32;
        if ptr.is_null() {
            return 0;
        }
        *ptr = ok_disc as i32;
        *ptr.add(1) = ok_value;
        ptr as i64
    } else {
        let err_disc = variant_hash("Err");
        let err_str = create_string(err_msg);
        // Heap-allocated: [discriminant:i32][padding:i32][error_ptr:i64]
        let ptr = plat_gc_alloc(16) as *mut i32;
        if ptr.is_null() {
            return 0;
        }
        *ptr = err_disc as i32;
        let msg_ptr = ptr.add(2) as *mut i64;
        *msg_ptr = err_str as i64;
        ptr as i64
    }
}

/// Helper to create a Result<Bool, String> enum
unsafe fn create_result_bool(is_ok: bool, ok_value: bool, err_msg: &str) -> i64 {
    if is_ok {
        let ok_disc = variant_hash("Ok");
        // Heap-allocated: [discriminant:i32][value:i32]
        let ptr = plat_gc_alloc(8) as *mut i32;
        if ptr.is_null() {
            return 0;
        }
        *ptr = ok_disc as i32;
        *ptr.add(1) = if ok_value { 1 } else { 0 };
        ptr as i64
    } else {
        let err_disc = variant_hash("Err");
        let err_str = create_string(err_msg);
        // Heap-allocated: [discriminant:i32][padding:i32][error_ptr:i64]
        let ptr = plat_gc_alloc(16) as *mut i32;
        if ptr.is_null() {
            return 0;
        }
        *ptr = err_disc as i32;
        let msg_ptr = ptr.add(2) as *mut i64;
        *msg_ptr = err_str as i64;
        ptr as i64
    }
}

/// Helper to create an Option<String> enum
unsafe fn create_option_string(is_some: bool, value: &str) -> i64 {
    if is_some {
        let some_disc = variant_hash("Some");
        let str_ptr = create_string(value);
        // Heap-allocated: [discriminant:i32][padding:i32][string_ptr:i64]
        let ptr = plat_gc_alloc(16) as *mut i32;
        if ptr.is_null() {
            return 0;
        }
        *ptr = some_disc as i32;
        let val_ptr = ptr.add(2) as *mut i64;
        *val_ptr = str_ptr as i64;
        ptr as i64
    } else {
        let none_disc = variant_hash("None");
        // Heap-allocated: [discriminant:i32][padding:i32]
        let ptr = plat_gc_alloc(8) as *mut i32;
        if ptr.is_null() {
            return 0;
        }
        *ptr = none_disc as i32;
        ptr as i64
    }
}

/// Helper to create a C string
fn create_string(s: &str) -> *const c_char {
    let mut bytes = s.as_bytes().to_vec();
    bytes.push(0); // null terminator

    let size = bytes.len();
    let ptr = unsafe { plat_gc_alloc_atomic(size) };

    if ptr.is_null() {
        return std::ptr::null();
    }

    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, size);
    }

    ptr as *const c_char
}

/// Compile a regex pattern and return a handle ID
/// Returns Result<Int32, String>
#[no_mangle]
pub extern "C" fn plat_regex_compile(pattern_ptr: *const c_char) -> i64 {
    if pattern_ptr.is_null() {
        return unsafe { create_result_int32(false, 0, "Regex pattern is null") };
    }

    let pattern = unsafe {
        match CStr::from_ptr(pattern_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return create_result_int32(false, 0, "Invalid UTF-8 in pattern"),
        }
    };

    match Regex::new(pattern) {
        Ok(regex) => {
            let mut registry = REGEX_REGISTRY.lock().unwrap();
            let id = registry.add(regex);
            unsafe { create_result_int32(true, id, "") }
        }
        Err(e) => {
            let err_msg = format!("Regex compilation error: {}", e);
            unsafe { create_result_int32(false, 0, &err_msg) }
        }
    }
}

/// Check if text matches the regex pattern
#[no_mangle]
pub extern "C" fn plat_regex_is_match(regex_id: i32, text_ptr: *const c_char) -> i32 {
    if text_ptr.is_null() {
        return 0;
    }

    let text = unsafe {
        match CStr::from_ptr(text_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return 0,
        }
    };

    let registry = REGEX_REGISTRY.lock().unwrap();
    match registry.get(regex_id) {
        Some(regex) => if regex.is_match(text) { 1 } else { 0 },
        None => 0,
    }
}

/// Find the first match in text
/// Returns Option<String>
#[no_mangle]
pub extern "C" fn plat_regex_find(regex_id: i32, text_ptr: *const c_char) -> i64 {
    if text_ptr.is_null() {
        return unsafe { create_option_string(false, "") };
    }

    let text = unsafe {
        match CStr::from_ptr(text_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return create_option_string(false, ""),
        }
    };

    let registry = REGEX_REGISTRY.lock().unwrap();
    match registry.get(regex_id) {
        Some(regex) => {
            match regex.find(text) {
                Some(mat) => unsafe { create_option_string(true, mat.as_str()) },
                None => unsafe { create_option_string(false, "") },
            }
        }
        None => unsafe { create_option_string(false, "") },
    }
}

/// Find all matches in text
/// Returns RuntimeArray of strings
#[no_mangle]
pub extern "C" fn plat_regex_find_all(regex_id: i32, text_ptr: *const c_char) -> *mut super::array::RuntimeArray {
    if text_ptr.is_null() {
        return unsafe { plat_array_create_string(std::ptr::null(), 0) };
    }

    let text = unsafe {
        match CStr::from_ptr(text_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return plat_array_create_string(std::ptr::null(), 0),
        }
    };

    let registry = REGEX_REGISTRY.lock().unwrap();
    match registry.get(regex_id) {
        Some(regex) => {
            // Create empty string array
            let array_ptr = unsafe { plat_array_create_string(std::ptr::null(), 0) };
            if array_ptr.is_null() {
                return std::ptr::null_mut();
            }

            for mat in regex.find_iter(text) {
                let match_str = create_string(mat.as_str());
                unsafe {
                    super::array::plat_array_append(array_ptr, match_str as i64);
                }
            }

            array_ptr
        }
        None => unsafe { plat_array_create_string(std::ptr::null(), 0) },
    }
}

/// Replace the first match with replacement string
#[no_mangle]
pub extern "C" fn plat_regex_replace(
    regex_id: i32,
    text_ptr: *const c_char,
    replacement_ptr: *const c_char,
) -> *const c_char {
    if text_ptr.is_null() || replacement_ptr.is_null() {
        return std::ptr::null();
    }

    let text = unsafe {
        match CStr::from_ptr(text_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return std::ptr::null(),
        }
    };

    let replacement = unsafe {
        match CStr::from_ptr(replacement_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return std::ptr::null(),
        }
    };

    let registry = REGEX_REGISTRY.lock().unwrap();
    match registry.get(regex_id) {
        Some(regex) => {
            let result = regex.replace(text, replacement).to_string();
            create_string(&result)
        }
        None => create_string(text), // Return original text if regex not found
    }
}

/// Replace all matches with replacement string
#[no_mangle]
pub extern "C" fn plat_regex_replace_all(
    regex_id: i32,
    text_ptr: *const c_char,
    replacement_ptr: *const c_char,
) -> *const c_char {
    if text_ptr.is_null() || replacement_ptr.is_null() {
        return std::ptr::null();
    }

    let text = unsafe {
        match CStr::from_ptr(text_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return std::ptr::null(),
        }
    };

    let replacement = unsafe {
        match CStr::from_ptr(replacement_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return std::ptr::null(),
        }
    };

    let registry = REGEX_REGISTRY.lock().unwrap();
    match registry.get(regex_id) {
        Some(regex) => {
            let result = regex.replace_all(text, replacement).to_string();
            create_string(&result)
        }
        None => create_string(text),
    }
}

/// Split text by regex pattern
/// Returns RuntimeArray of strings
#[no_mangle]
pub extern "C" fn plat_regex_split(regex_id: i32, text_ptr: *const c_char) -> *mut super::array::RuntimeArray {
    if text_ptr.is_null() {
        return unsafe { plat_array_create_string(std::ptr::null(), 0) };
    }

    let text = unsafe {
        match CStr::from_ptr(text_ptr).to_str() {
            Ok(s) => s,
            Err(_) => return plat_array_create_string(std::ptr::null(), 0),
        }
    };

    let registry = REGEX_REGISTRY.lock().unwrap();
    match registry.get(regex_id) {
        Some(regex) => {
            let array_ptr = unsafe { plat_array_create_string(std::ptr::null(), 0) };
            if array_ptr.is_null() {
                return std::ptr::null_mut();
            }

            for part in regex.split(text) {
                let part_str = create_string(part);
                unsafe {
                    super::array::plat_array_append(array_ptr, part_str as i64);
                }
            }

            array_ptr
        }
        None => {
            // Return array with just the original text
            let array_ptr = unsafe { plat_array_create_string(std::ptr::null(), 0) };
            if !array_ptr.is_null() {
                let text_str = create_string(text);
                unsafe {
                    super::array::plat_array_append(array_ptr, text_str as i64);
                }
            }
            array_ptr
        }
    }
}

/// Free a compiled regex
/// Returns Result<Bool, String>
#[no_mangle]
pub extern "C" fn plat_regex_free(regex_id: i32) -> i64 {
    let mut registry = REGEX_REGISTRY.lock().unwrap();
    if registry.remove(regex_id) {
        unsafe { create_result_bool(true, true, "") }
    } else {
        unsafe { create_result_bool(false, false, "Regex handle not found") }
    }
}

/// Finalizer callback for Regex objects
///
/// Called by GC when a Regex object is about to be collected.
/// Automatically cleans up the regex handle from the registry.
///
/// # Safety
/// - obj must point to a valid Regex object with layout: [regex_id: i32, is_freed: i32, ...]
/// - This runs in the GC thread and must be thread-safe (registry uses Mutex)
///
/// # Object Layout
/// ```text
/// struct Regex {
///   regex_id: Int32,    // offset 0, 4 bytes
///   is_freed: Bool,     // offset 4, 4 bytes (i32 representation)
/// }
/// ```
#[no_mangle]
pub extern "C" fn plat_finalize_regex(obj: *mut std::os::raw::c_void, _client_data: *mut std::os::raw::c_void) {
    unsafe {
        if obj.is_null() {
            return;
        }

        // Cast to i32 pointer to read fields
        let obj_ptr = obj as *mut i32;

        // Read regex_id from offset 0
        let regex_id = *obj_ptr;

        // Read is_freed from offset 1 (4 bytes / sizeof(i32))
        let is_freed_ptr = obj_ptr.add(1);
        let is_freed = *is_freed_ptr;

        // Only clean up if not already freed manually
        if is_freed == 0 {
            let mut registry = REGEX_REGISTRY.lock().unwrap();
            registry.remove(regex_id);

            // Mark as freed to prevent double-free if finalizer runs multiple times
            // (shouldn't happen, but defensive programming)
            *is_freed_ptr = 1;
        }
    }
}
