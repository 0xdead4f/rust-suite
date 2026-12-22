//! Text helpers that keep stored rows and header values reading the way older projects wrote them.

use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::{Engine, alphabet};
use chrono::{DateTime, NaiveDateTime, Utc};

/// Trailing empty pieces are dropped, but a text without the separator is its only piece.
pub fn split_rows<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    if !s.contains(sep) {
        return vec![s];
    }
    let mut v: Vec<&str> = s.split(sep).collect();
    while v.last().is_some_and(|p| p.is_empty()) {
        v.pop();
    }
    v
}

/// Over the UTF-16 units.
pub fn string_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, u| h.wrapping_mul(31).wrapping_add(i32::from(u)))
}

/// Padding is optional, and the unused low bits of the last unit are not checked.
pub(crate) const LENIENT_BASE64: GeneralPurposeConfig = GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true);

/// The bytes of standard-alphabet base64, or `None` when `s` is not that.
pub fn lenient_base64_decode(s: &str) -> Option<Vec<u8>> {
    GeneralPurpose::new(&alphabet::STANDARD, LENIENT_BASE64).decode(s).ok()
}

pub fn group_thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(crate) fn utc(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).unwrap_or_default()
}

/// "EEE MMM dd HH:mm:ss zzz yyyy" in the local time zone.
pub fn date_text(ms: i64) -> String {
    let (local, abbr, offset) = local_parts(ms);
    date_string(&local, &abbr, offset)
}

pub fn date_string(local: &NaiveDateTime, abbr: &str, offset_secs: i64) -> String {
    format!("{} {} {}", local.format("%a %b %d %H:%M:%S"), zone_name(abbr, offset_secs), local.format("%Y"))
}

/// A numeric abbreviation ("+07", "-0330") becomes "GMT+07:00", or "GMT" at UTC.
fn zone_name(abbr: &str, offset_secs: i64) -> String {
    if !abbr.is_empty() && !abbr.starts_with(['+', '-']) {
        return abbr.to_string();
    }
    if offset_secs == 0 {
        return "GMT".into();
    }
    let sign = if offset_secs < 0 { '-' } else { '+' };
    let m = offset_secs.abs() / 60;
    format!("GMT{sign}{:02}:{:02}", m / 60, m % 60)
}

/// The local time, the zone abbreviation in force and its offset in seconds.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn local_parts(ms: i64) -> (NaiveDateTime, String, i64) {
    let secs = ms.div_euclid(1000);
    let t = secs as libc::time_t;
    // SAFETY: an all-zero `tm` is a valid value for localtime_r to overwrite.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live locals; localtime_r writes only into `tm`.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return fallback_parts(ms);
    }
    let abbr = if tm.tm_zone.is_null() {
        String::new()
    } else {
        // SAFETY: tm_zone points at a NUL-terminated name owned by the C library.
        unsafe { std::ffi::CStr::from_ptr(tm.tm_zone) }.to_string_lossy().into_owned()
    };
    let local = chrono::NaiveDate::from_ymd_opt(tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32)
        .and_then(|d| d.and_hms_opt(tm.tm_hour as u32, tm.tm_min as u32, tm.tm_sec.min(59) as u32));
    #[allow(clippy::useless_conversion)] // `c_long` is 32 bits on 32-bit targets
    let offset = i64::from(tm.tm_gmtoff);
    match local {
        Some(local) => (local, abbr, offset),
        None => fallback_parts(ms),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn local_parts(ms: i64) -> (NaiveDateTime, String, i64) {
    fallback_parts(ms)
}

/// Without the C library's zone names: "GMT+hh:mm".
fn fallback_parts(ms: i64) -> (NaiveDateTime, String, i64) {
    let t = utc(ms).with_timezone(&chrono::Local);
    (t.naive_local(), String::new(), i64::from(t.offset().local_minus_utc()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(group_thousands(1_234_567), "1,234,567");
        assert_eq!(group_thousands(-1_234_567), "-1,234,567");
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(i64::MIN), "-9,223,372,036,854,775,808");
    }

    #[test]
    fn numeric_zones_are_named_after_gmt() {
        assert_eq!(zone_name("WIB", 25200), "WIB");
        assert_eq!(zone_name("+07", 25200), "GMT+07:00");
        assert_eq!(zone_name("-03", -10800), "GMT-03:00");
        assert_eq!(zone_name("+0545", 20700), "GMT+05:45");
        assert_eq!(zone_name("+00", 0), "GMT");
        assert_eq!(zone_name("", 3600), "GMT+01:00");
    }

    #[test]
    fn string_rules() {
        assert_eq!(split_rows("", "\n"), vec![""]);
        assert!(split_rows("\n", "\n").is_empty());
        assert_eq!(split_rows("a\n\nb\n\n", "\n"), vec!["a", "", "b"]);
        assert_eq!(string_hash("hello"), 99162322);
        assert_eq!(lenient_base64_decode("Ym9iOnMzY3JldA==").as_deref(), Some(&b"bob:s3cret"[..]));
        assert_eq!(lenient_base64_decode("Ym9iOnMzY3JldA").as_deref(), Some(&b"bob:s3cret"[..]));
        assert_eq!(lenient_base64_decode("QQ=").as_deref(), Some(&b"A"[..]));
        assert_eq!(lenient_base64_decode("Q").as_deref(), None);
        assert_eq!(lenient_base64_decode("QQ==x").as_deref(), None);
        assert_eq!(lenient_base64_decode("a b").as_deref(), None);
        assert_eq!(lenient_base64_decode("").as_deref(), Some(&b""[..]));
    }
}
