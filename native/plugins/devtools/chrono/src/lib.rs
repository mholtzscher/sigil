//! Thin chrono adapter for the Blood timestamp tool.
//!
//! Stock Blood std.time cannot cover the cases chrono handles in
//! the original Rust tool: its Timestamp is nanoseconds in an
//! i64 (years 1677..=2262 only) and its RFC 3339 parser
//! normalises a leap second to the next second. This crate exists
//! only to close those two gaps. All tool logic -- unit selection,
//! the millisecond heuristic, acceptance, wall-clock reads and
//! relative formatting -- stays in Blood; the only operations here
//! are an RFC 3339 parse and an exact RFC 3339 format.
//!
//! Instants cross the ABI as signed Unix seconds plus nanoseconds
//! within the second (0..2_000_000_000). A nanosecond count of
//! 1_000_000_000 or more names the leap half of that second,
//! exactly as chrono's timestamp_subsec_nanos reports it, so
//! 2016-12-31T23:59:60.5Z crosses as (1483228799, 1500000000)
//! and formats back unchanged. Nothing crosses that could echo an
//! input value: results are fixed-format RFC 3339 text only.

use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Formatted results are rejected at 64 bytes. The longest
/// possible rendering (signed six-digit year, leap second, nine
/// fraction digits, offset) is 33 bytes, so the cap never fires
/// on a representable instant: it is a guard, not truncation.
const OUTPUT_MAX: usize = 64;

/// Format modes for sigil_chrono_format.
const MODE_UTC: i64 = 0;
const MODE_LOCAL: i64 = 1;
const MODE_FIXED_OFFSET: i64 = 2;

/// Parse RFC 3339 text to chrono's (timestamp, subsec_nanos).
fn parse_inner(text: &str) -> Option<(i64, u32)> {
    let dt = DateTime::parse_from_rfc3339(text).ok()?.to_utc();
    Some((dt.timestamp(), dt.timestamp_subsec_nanos()))
}

/// Render one instant. UTC uses SecondsFormat::AutoSi with Z;
/// Local (the system zone, DST decided by chrono at the instant)
/// and a fixed east offset use chrono's RFC 3339 form. None for
/// an instant or offset chrono cannot represent, or a bad mode.
fn format_inner(secs: i64, nanos: u32, mode: i64, offset: i64) -> Option<String> {
    let dt = DateTime::from_timestamp(secs, nanos)?;
    let text = match mode {
        MODE_UTC => dt.to_rfc3339_opts(SecondsFormat::AutoSi, true),
        MODE_LOCAL => dt.with_timezone(&Local).to_rfc3339(),
        MODE_FIXED_OFFSET => {
            let offset = FixedOffset::east_opt(i32::try_from(offset).ok()?)?;
            dt.with_timezone(&offset).to_rfc3339()
        }
        _ => return None,
    };
    if text.len() >= OUTPUT_MAX {
        return None;
    }
    Some(text)
}

/// Reborrow len bytes at ptr as a slice.
///
/// # Safety
///
/// ptr must be valid for reads of len bytes for the returned
/// lifetime and len must not exceed isize::MAX (checked here,
/// yielding None). A null ptr with len == 0 yields an empty
/// slice without dereferencing.
unsafe fn slice_or_empty<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return None;
    }
    // SAFETY: the caller's contract (see each entry point) gives a
    // readable, isize::MAX-bounded range valid for the returned
    // lifetime; null and oversize are rejected before this point.
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// Parse RFC 3339 text into Unix seconds and sub-second
/// nanoseconds (leap-aware, see the crate docs). Returns 1 on
/// success and writes both outputs; 0 for any invalid input,
/// invalid ABI pointer, or a caught panic. Outputs are written
/// only on success.
///
/// # Safety
///
/// text_ptr must be valid for reads of text_len bytes for the
/// duration of the call, or null exactly when text_len == 0, and
/// text_len must not exceed isize::MAX. out_secs and out_nanos
/// must be valid for writes of one i64 each for the duration of
/// the call; null outputs are rejected. The Blood [u8] and mut
/// crossings provide these guarantees.
#[no_mangle]
pub unsafe extern "C" fn sigil_chrono_parse_rfc3339(
    text_ptr: *const u8,
    text_len: u64,
    out_secs: *mut i64,
    out_nanos: *mut i64,
) -> i64 {
    let run = || -> i64 {
        if out_secs.is_null() || out_nanos.is_null() {
            return 0;
        }
        let Ok(text_len) = usize::try_from(text_len) else {
            return 0;
        };
        // SAFETY: the Blood [u8] caller upholds this fn's Safety
        // contract for the text range.
        let text_bytes = unsafe { slice_or_empty(text_ptr, text_len) };
        let Some(text_bytes) = text_bytes else {
            return 0;
        };
        let Ok(text) = std::str::from_utf8(text_bytes) else {
            return 0;
        };
        let Some((secs, nanos)) = parse_inner(text) else {
            return 0;
        };
        // SAFETY: non-null per the check above, and valid for one
        // i64 write for the call by the caller's contract.
        unsafe {
            *out_secs = secs;
            *out_nanos = i64::from(nanos);
        }
        1
    };
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(0)
}

/// Format the instant (secs, nanos) as RFC 3339 in UTC
/// (mode 0), the system local zone (mode 1), or a fixed east
/// offset of offset seconds (mode 2). Returns the required
/// byte length whether or not it fit, writing only on a full fit
/// (a null/zero probe is permitted); -1 for an unrepresentable
/// instant, offset or mode, invalid ABI pointers, or a caught
/// panic. Callers pass a 64-byte buffer: every representable
/// rendering fits, so a short capacity here is a contract fault
/// reported as the required length, never met in practice.
///
/// # Safety
///
/// out_ptr must be valid for writes of the formatted byte
/// length when that length is non-zero and fits in out_cap; it
/// may be null only when out_cap == 0 -- a null pointer with a
/// non-zero capacity is rejected (-1) even when the result
/// would not fit. The Blood mut [u8] crossing provides this.
#[no_mangle]
pub unsafe extern "C" fn sigil_chrono_format(
    secs: i64,
    nanos: i64,
    mode: i64,
    offset: i64,
    out_ptr: *mut u8,
    out_cap: u64,
) -> i64 {
    let run = || -> i64 {
        let Ok(nanos) = u32::try_from(nanos) else {
            return -1;
        };
        let Some(formatted) = format_inner(secs, nanos, mode, offset) else {
            return -1;
        };
        let required = formatted.len() as i64;
        if formatted.is_empty() {
            return required;
        }
        if out_cap != 0 && out_ptr.is_null() {
            return -1;
        }
        if out_cap < formatted.len() as u64 {
            return required;
        }
        // SAFETY: the length is non-zero, fits in out_cap, and
        // the caller guarantees out_ptr valid for writes of that
        // length for the call. formatted is a live allocation of
        // exactly that length and the copy does not overlap it.
        unsafe {
            std::ptr::copy_nonoverlapping(formatted.as_ptr(), out_ptr, formatted.len());
        }
        required
    };
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (i64, i64, i64) {
        let mut secs: i64 = 0;
        let mut nanos: i64 = 0;
        // SAFETY: text is live for the call; outputs are live.
        let code = unsafe {
            sigil_chrono_parse_rfc3339(text.as_ptr(), text.len() as u64, &mut secs, &mut nanos)
        };
        (code, secs, nanos)
    }

    fn format(secs: i64, nanos: i64, mode: i64, offset: i64, out: &mut [u8]) -> (i64, String) {
        // SAFETY: out is live for the call and sized as passed.
        let n = unsafe {
            sigil_chrono_format(
                secs,
                nanos,
                mode,
                offset,
                out.as_mut_ptr(),
                out.len() as u64,
            )
        };
        let text = if n > 0 && (n as usize) <= out.len() {
            String::from_utf8(out[..n as usize].to_vec()).unwrap()
        } else {
            String::new()
        };
        (n, text)
    }

    #[test]
    fn parse_epoch_and_leap() {
        assert_eq!(parse("1970-01-01T00:00:00Z"), (1, 0, 0));
        assert_eq!(parse("2016-12-31T23:59:60.5Z"), (1, 1483228799, 1500000000));
        assert_eq!(parse("2016-12-15T23:59:60Z").0, 1);
        assert_eq!(parse("1970-01-01 00:00:00Z").0, 1);
        assert_eq!(parse("2024-13-01T00:00:00Z").0, 0);
        assert_eq!(parse("1970-01-01T00:00:00").0, 0);
    }

    #[test]
    fn format_utc_autosi_and_leap() {
        let mut out = [0u8; 64];
        let (n, text) = format(0, 0, MODE_UTC, 0, &mut out);
        assert_eq!(n, 20);
        assert_eq!(text, "1970-01-01T00:00:00Z");
        let (_, text) = format(1483228799, 1500000000, MODE_UTC, 0, &mut out);
        assert_eq!(text, "2016-12-31T23:59:60.500Z");
        let (_, text) = format(0, 123400000, MODE_UTC, 0, &mut out);
        assert_eq!(text, "1970-01-01T00:00:00.123400Z");
        let (n, text) = format(8210266876799, 123456789, MODE_UTC, 0, &mut out);
        assert_eq!(text, "+262142-12-31T23:59:59.123456789Z");
        assert!(n > 0 && n < 64);
    }

    #[test]
    fn format_fixed_offset() {
        let mut out = [0u8; 64];
        let (_, text) = format(0, 0, MODE_FIXED_OFFSET, 19800, &mut out);
        assert_eq!(text, "1970-01-01T05:30:00+05:30");
        let (_, text) = format(0, 0, MODE_FIXED_OFFSET, -3723, &mut out);
        assert_eq!(text, "1969-12-31T22:57:57-01:02");
        let (n, _) = format(0, 0, MODE_FIXED_OFFSET, 86400, &mut out);
        assert_eq!(n, -1);
    }

    #[test]
    fn format_rejects_bad_inputs() {
        let mut out = [0u8; 64];
        assert_eq!(format(0, 2000000000, MODE_UTC, 0, &mut out).0, -1);
        assert_eq!(format(0, -1, MODE_UTC, 0, &mut out).0, -1);
        assert_eq!(format(0, 1500000000, MODE_UTC, 0, &mut out).0, -1);
        assert_eq!(format(0, 0, 9, 0, &mut out).0, -1);
        assert_eq!(format(i64::MAX, 0, MODE_UTC, 0, &mut out).0, -1);
    }

    #[test]
    fn insufficient_cap_reports_required_and_writes_nothing() {
        let mut out = [0xAAu8; 4];
        let (n, _) = format(0, 0, MODE_UTC, 0, &mut out);
        assert_eq!(n, 20);
        assert_eq!(out, [0xAA; 4]);
    }

    #[test]
    fn null_pointers_fail_closed() {
        let mut secs: i64 = 0;
        let mut nanos: i64 = 0;
        let code =
            unsafe { sigil_chrono_parse_rfc3339(std::ptr::null(), 1, &mut secs, &mut nanos) };
        assert_eq!(code, 0);
        let n = unsafe { sigil_chrono_format(0, 0, MODE_UTC, 0, std::ptr::null_mut(), 8) };
        assert_eq!(n, -1);
    }
}
