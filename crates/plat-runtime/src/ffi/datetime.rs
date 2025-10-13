use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, Offset, Timelike, Utc};
use chrono_tz::Tz;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::str::FromStr;

/// Create a DateTime from timestamp in milliseconds (Unix epoch UTC)
#[no_mangle]
pub extern "C" fn plat_datetime_from_millis(millis: i64) -> i64 {
    millis
}

/// Create a DateTime from components (UTC)
/// Returns timestamp in milliseconds, or -1 on error
#[no_mangle]
pub extern "C" fn plat_datetime_from_components(
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> i64 {
    // Validate month (1-12)
    if month < 1 || month > 12 {
        return -1;
    }

    // Validate day (1-31, roughly)
    if day < 1 || day > 31 {
        return -1;
    }

    // Validate hour (0-23)
    if hour < 0 || hour > 23 {
        return -1;
    }

    // Validate minute (0-59)
    if minute < 0 || minute > 59 {
        return -1;
    }

    // Validate second (0-59)
    if second < 0 || second > 59 {
        return -1;
    }

    match NaiveDate::from_ymd_opt(year, month as u32, day as u32) {
        Some(date) => match NaiveTime::from_hms_opt(hour as u32, minute as u32, second as u32) {
            Some(time) => {
                let naive = NaiveDateTime::new(date, time);
                let dt: DateTime<Utc> = DateTime::from_naive_utc_and_offset(naive, Utc);
                dt.timestamp_millis()
            }
            None => -1,
        },
        None => -1,
    }
}

/// Get the current DateTime (UTC) as milliseconds since epoch
#[no_mangle]
pub extern "C" fn plat_datetime_now_utc() -> i64 {
    Utc::now().timestamp_millis()
}

/// Get the current DateTime (local timezone) as milliseconds since epoch
#[no_mangle]
pub extern "C" fn plat_datetime_now_local() -> i64 {
    Local::now().timestamp_millis()
}

/// Parse an ISO 8601 datetime string
/// Returns timestamp in milliseconds, or -1 on error
#[no_mangle]
pub extern "C" fn plat_datetime_parse_iso(s: *const c_char) -> i64 {
    if s.is_null() {
        return -1;
    }

    let c_str = unsafe { CStr::from_ptr(s) };
    let rust_str = match c_str.to_str() {
        Ok(s) => s,
        Err(_) => return -1,
    };

    // Try parsing as RFC3339/ISO8601 with timezone
    if let Ok(dt) = DateTime::parse_from_rfc3339(rust_str) {
        return dt.timestamp_millis();
    }

    // Try parsing as naive datetime (assume UTC)
    if let Ok(naive) = NaiveDateTime::parse_from_str(rust_str, "%Y-%m-%dT%H:%M:%S") {
        let dt: DateTime<Utc> = DateTime::from_naive_utc_and_offset(naive, Utc);
        return dt.timestamp_millis();
    }

    -1
}

/// Format a DateTime as ISO 8601 string (UTC)
#[no_mangle]
pub extern "C" fn plat_datetime_format_iso(millis: i64) -> *mut c_char {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    let formatted = dt.to_rfc3339();

    match CString::new(formatted) {
        Ok(c_str) => c_str.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Format a DateTime with a custom format string
/// Format uses chrono's strftime format: https://docs.rs/chrono/latest/chrono/format/strftime/index.html
#[no_mangle]
pub extern "C" fn plat_datetime_format(millis: i64, fmt: *const c_char) -> *mut c_char {
    if fmt.is_null() {
        return std::ptr::null_mut();
    }

    let c_str = unsafe { CStr::from_ptr(fmt) };
    let format_str = match c_str.to_str() {
        Ok(s) => s,
        Err(_) => return std::ptr::null_mut(),
    };

    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    let formatted = dt.format(format_str).to_string();

    match CString::new(formatted) {
        Ok(c_str) => c_str.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Get the year component of a DateTime (UTC)
#[no_mangle]
pub extern "C" fn plat_datetime_year(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.year()
}

/// Get the month component of a DateTime (UTC, 1-12)
#[no_mangle]
pub extern "C" fn plat_datetime_month(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.month() as i32
}

/// Get the day component of a DateTime (UTC, 1-31)
#[no_mangle]
pub extern "C" fn plat_datetime_day(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.day() as i32
}

/// Get the hour component of a DateTime (UTC, 0-23)
#[no_mangle]
pub extern "C" fn plat_datetime_hour(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.hour() as i32
}

/// Get the minute component of a DateTime (UTC, 0-59)
#[no_mangle]
pub extern "C" fn plat_datetime_minute(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.minute() as i32
}

/// Get the second component of a DateTime (UTC, 0-59)
#[no_mangle]
pub extern "C" fn plat_datetime_second(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.second() as i32
}

/// Get the day of week (0 = Monday, 6 = Sunday)
#[no_mangle]
pub extern "C" fn plat_datetime_day_of_week(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.weekday().num_days_from_monday() as i32
}

/// Get the day of year (1-366)
#[no_mangle]
pub extern "C" fn plat_datetime_day_of_year(millis: i64) -> i32 {
    let dt = DateTime::from_timestamp_millis(millis).unwrap_or_else(|| Utc::now());
    dt.ordinal() as i32
}

/// Check if a year is a leap year
#[no_mangle]
pub extern "C" fn plat_datetime_is_leap_year(year: i32) -> i32 {
    // A year is a leap year if:
    // - It's divisible by 4 AND
    // - (It's NOT divisible by 100 OR it IS divisible by 400)
    let is_leap = (year % 4 == 0) && ((year % 100 != 0) || (year % 400 == 0));
    if is_leap {
        1
    } else {
        0
    }
}

/// Get the number of days in a month for a given year and month
#[no_mangle]
pub extern "C" fn plat_datetime_days_in_month(year: i32, month: i32) -> i32 {
    if month < 1 || month > 12 {
        return -1;
    }

    // Get the first day of the next month
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };

    // Try to create dates for the first of this month and next month
    match (
        NaiveDate::from_ymd_opt(year, month as u32, 1),
        NaiveDate::from_ymd_opt(next_year, next_month as u32, 1),
    ) {
        (Some(current), Some(next)) => {
            let duration = next.signed_duration_since(current);
            duration.num_days() as i32
        }
        _ => -1,
    }
}

/// Add milliseconds to a DateTime
#[no_mangle]
pub extern "C" fn plat_datetime_add_millis(millis: i64, add: i64) -> i64 {
    millis.saturating_add(add)
}

/// Convert a DateTime to a different timezone
/// timezone_name is an IANA timezone name like "America/New_York" or "Europe/London"
/// Returns timestamp in milliseconds (the absolute time doesn't change, just the representation)
#[no_mangle]
pub extern "C" fn plat_datetime_to_timezone(millis: i64, _tz_name: *const c_char) -> i64 {
    // For now, just return the same timestamp since we're storing as UTC internally
    // The timezone is only relevant for component extraction
    millis
}

/// Get the UTC offset in seconds for a timezone at a specific datetime
#[no_mangle]
pub extern "C" fn plat_datetime_timezone_offset(millis: i64, tz_name: *const c_char) -> i32 {
    if tz_name.is_null() {
        return 0;
    }

    let c_str = unsafe { CStr::from_ptr(tz_name) };
    let rust_str = match c_str.to_str() {
        Ok(s) => s,
        Err(_) => return 0,
    };

    // Parse timezone
    let tz: Tz = match rust_str.parse() {
        Ok(tz) => tz,
        Err(_) => return 0,
    };

    // Convert timestamp to DateTime in the target timezone
    let dt_utc = match DateTime::from_timestamp_millis(millis) {
        Some(dt) => dt,
        None => return 0,
    };

    let dt_tz = dt_utc.with_timezone(&tz);
    dt_tz.offset().fix().local_minus_utc()
}

/// Get DateTime components in a specific timezone
/// Returns: [year, month, day, hour, minute, second, offset_seconds]
/// Caller must allocate array of 7 i32s
#[no_mangle]
pub extern "C" fn plat_datetime_components_in_tz(
    millis: i64,
    tz_name: *const c_char,
    out: *mut i32,
) -> i32 {
    if tz_name.is_null() || out.is_null() {
        return -1;
    }

    let c_str = unsafe { CStr::from_ptr(tz_name) };
    let rust_str = match c_str.to_str() {
        Ok(s) => s,
        Err(_) => return -1,
    };

    // Parse timezone
    let tz: Tz = match rust_str.parse() {
        Ok(tz) => tz,
        Err(_) => return -1,
    };

    // Convert timestamp to DateTime in the target timezone
    let dt_utc = match DateTime::from_timestamp_millis(millis) {
        Some(dt) => dt,
        None => return -1,
    };

    let dt_tz = dt_utc.with_timezone(&tz);

    unsafe {
        *out.offset(0) = dt_tz.year();
        *out.offset(1) = dt_tz.month() as i32;
        *out.offset(2) = dt_tz.day() as i32;
        *out.offset(3) = dt_tz.hour() as i32;
        *out.offset(4) = dt_tz.minute() as i32;
        *out.offset(5) = dt_tz.second() as i32;
        *out.offset(6) = dt_tz.offset().fix().local_minus_utc();
    }

    0
}

/// Validate if a timezone name is valid
#[no_mangle]
pub extern "C" fn plat_datetime_validate_timezone(tz_name: *const c_char) -> i32 {
    if tz_name.is_null() {
        return 0;
    }

    let c_str = unsafe { CStr::from_ptr(tz_name) };
    let rust_str = match c_str.to_str() {
        Ok(s) => s,
        Err(_) => return 0,
    };

    match Tz::from_str(rust_str) {
        Ok(_) => 1,
        Err(_) => 0,
    }
}

/// Compare two DateTimes
/// Returns: -1 if dt1 < dt2, 0 if equal, 1 if dt1 > dt2
#[no_mangle]
pub extern "C" fn plat_datetime_compare(millis1: i64, millis2: i64) -> i32 {
    if millis1 < millis2 {
        -1
    } else if millis1 > millis2 {
        1
    } else {
        0
    }
}

/// Get the difference between two DateTimes in milliseconds
#[no_mangle]
pub extern "C" fn plat_datetime_diff_millis(millis1: i64, millis2: i64) -> i64 {
    millis1 - millis2
}
