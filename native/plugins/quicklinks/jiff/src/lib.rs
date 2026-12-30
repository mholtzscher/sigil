//! One-symbol `strtime` adapter over `jiff` for Blood (Quicklinks
//! `{date}`/`{time}`/`{datetime}` validation and expansion).
//!
//! [`sigil_jiff_format`] formats `fmt` against `wall_ns` (nanoseconds
//! since the Unix epoch, supplied by Blood): `local == false` formats it
//! in UTC (validation passes 0; tests pass a fixed nonzero instant),
//! `local == true` in the system time zone. Returns the required byte
//! length whether or not it fit, writing only on a full fit (a null/zero
//! probe is permitted); `-1` for an invalid format, non-UTF-8 bytes,
//! invalid ABI pointers, a result over the 1 MiB cap, or a caught panic.

use jiff::{Error, Timestamp, fmt::strtime, tz::TimeZone};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Maximum formatted output size in bytes; larger results fail with `-1`.
const MAX_OUTPUT: usize = 1024 * 1024;

/// `fmt::Write` sink that aborts formatting once the output would exceed
/// [`MAX_OUTPUT`], so an over-long result is never materialized.
struct LimitedWriter {
    buf: String,
}

impl jiff::fmt::Write for LimitedWriter {
    fn write_str(&mut self, s: &str) -> Result<(), Error> {
        if s.len() > MAX_OUTPUT - self.buf.len() {
            return Err(Error::from_args(format_args!(
                "formatted output exceeds the 1 MiB cap"
            )));
        }
        self.buf.push_str(s);
        Ok(())
    }
}

/// Format `fmt` against `wall_ns` / `local`; `None` for any invalid input
/// or formatting failure.
fn format_inner(fmt: &str, wall_ns: i64, local: bool) -> Option<String> {
    let timestamp = Timestamp::from_nanosecond(i128::from(wall_ns)).ok()?;
    let zoned = timestamp.to_zoned(if local {
        TimeZone::system()
    } else {
        TimeZone::UTC
    });
    let mut writer = LimitedWriter {
        // Bounded initial allocation: a huge fmt must not defeat the cap.
        buf: String::with_capacity(fmt.len().min(MAX_OUTPUT)),
    };
    strtime::BrokenDownTime::from(&zoned)
        .format(fmt, &mut writer)
        .ok()?;
    Some(writer.buf)
}

/// Reborrow `len` bytes at `ptr` as a slice.
///
/// # Safety
///
/// `ptr` must be valid for reads of `len` bytes for the returned lifetime
/// and `len` must not exceed `isize::MAX` (the latter is checked here and
/// yields `None`). A null `ptr` with `len == 0` yields an empty slice
/// without dereferencing.
unsafe fn slice_or_empty<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return None;
    }
    // SAFETY: the caller's contract (see above) gives a readable,
    // `isize::MAX`-bounded range valid for 'a; null and oversize are
    // rejected before this point.
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// Format a timestamp with a `jiff` strftime-style format; see the crate
/// docs for the exact semantics and return values.
///
/// # Safety
///
/// `fmt_ptr` must be valid for reads of `fmt_len` bytes for the duration
/// of the call, or null exactly when `fmt_len == 0`, and `fmt_len` must
/// not exceed `isize::MAX`. `out_ptr` must be valid for writes of the
/// formatted byte length when that length is non-zero and fits in
/// `out_cap`; it may be null only when `out_cap == 0` — a null pointer
/// with a non-zero capacity is rejected (`-1`) even when the result
/// would not fit. An empty result writes nothing and returns `0`
/// regardless. Pointer validity cannot be checked here and is the caller's
/// contract (the Blood `[u8]` crossing provides it); null/oversize
/// lengths and non-UTF-8 contents are rejected below.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_jiff_format(
    fmt_ptr: *const u8,
    fmt_len: u64,
    wall_ns: i64,
    local: bool,
    out_ptr: *mut u8,
    out_cap: u64,
) -> i64 {
    let run = || -> i64 {
        let Ok(fmt_len) = usize::try_from(fmt_len) else {
            return -1;
        };
        // SAFETY: the Blood `[u8]` caller upholds this fn's # Safety
        // contract for the format range, bounded to the call duration.
        let fmt_bytes = unsafe { slice_or_empty(fmt_ptr, fmt_len) };
        let Some(fmt_bytes) = fmt_bytes else {
            return -1;
        };
        let Ok(fmt_str) = std::str::from_utf8(fmt_bytes) else {
            return -1;
        };
        let Some(formatted) = format_inner(fmt_str, wall_ns, local) else {
            return -1;
        };
        let required = formatted.len() as i64;
        if formatted.is_empty() {
            return required;
        }
        if out_cap != 0 && out_ptr.is_null() {
            // Null output with a non-zero capacity is invalid ABI, even
            // when the result would not fit in that capacity.
            return -1;
        }
        if out_cap < formatted.len() as u64 {
            // Does not fit (including the null/zero sizing probe): report
            // the required length and leave the output untouched.
            return required;
        }
        // SAFETY: the formatted length is non-zero, fits in `out_cap`,
        // and the caller guarantees `out_ptr` valid for writes of that
        // length for the duration of the call. `formatted` is a live
        // allocation of exactly that length, and the copy does not
        // overlap it.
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

    /// Call with `local == false` (supplied instant, UTC) into `out`.
    fn format_utc(fmt: &[u8], wall_ns: i64, out: &mut [u8]) -> i64 {
        // SAFETY: `fmt` and `out` are live for the call; lengths match.
        unsafe {
            sigil_jiff_format(
                fmt.as_ptr(),
                fmt.len() as u64,
                wall_ns,
                false,
                out.as_mut_ptr(),
                out.len() as u64,
            )
        }
    }

    #[test]
    fn extended_format_at_epoch() {
        let mut out = [0u8; 64];
        let n = format_utc(b"%Y-%m-%dT%H:%M:%S%:z %V %G %Z %%", 0, &mut out);
        let expected = b"1970-01-01T00:00:00+00:00 01 1970 UTC %";
        assert_eq!(n, expected.len() as i64);
        assert_eq!(&out[..expected.len()], expected);
    }

    #[test]
    fn local_false_formats_fixed_nonzero_instant_utc() {
        let mut out = [0u8; 32];
        // 1_700_000_000s after the epoch = 2023-11-14T22:13:20Z.
        let n = format_utc(b"%Y-%m-%d %H:%M:%S%:z", 1_700_000_000_000_000_000, &mut out);
        let expected = b"2023-11-14 22:13:20+00:00";
        assert_eq!(n, expected.len() as i64);
        assert_eq!(&out[..expected.len()], expected);
    }

    #[test]
    fn invalid_directives_fail() {
        let mut out = [0u8; 16];
        assert_eq!(format_utc(b"abc%", 0, &mut out), -1, "dangling %");
        assert_eq!(format_utc(b"%Y %J", 0, &mut out), -1, "unknown directive");
        assert_eq!(format_utc(b"%.Y", 0, &mut out), -1, "unknown after dot");
        assert_eq!(format_utc(b"%::::z", 0, &mut out), -1, "too many colons");
        assert_eq!(format_utc(b"%:", 0, &mut out), -1, "incomplete %:");
    }

    #[test]
    fn insufficient_cap_reports_required_and_writes_nothing() {
        let mut out = [0xAAu8; 4];
        let n = format_utc(b"%Y-%m-%d", 0, &mut out);
        assert_eq!(n, 10);
        assert_eq!(out, [0xAA; 4]);
    }

    #[test]
    fn exact_cap_writes_exact_bytes() {
        let mut out = [0u8; 10];
        let n = format_utc(b"%Y-%m-%d", 0, &mut out);
        assert_eq!(n, 10);
        assert_eq!(&out, b"1970-01-01");
    }

    #[test]
    fn null_and_zero_lengths() {
        // Empty format through null/zero: required length 0.
        let n =
            unsafe { sigil_jiff_format(std::ptr::null(), 0, 0, false, std::ptr::null_mut(), 0) };
        assert_eq!(n, 0);
        // Sizing probe: non-empty format, null output, zero capacity.
        let n = unsafe { sigil_jiff_format(b"%Y".as_ptr(), 2, 0, false, std::ptr::null_mut(), 0) };
        assert_eq!(n, 4);
        // Null format pointer with a non-zero length: invalid ABI.
        let n =
            unsafe { sigil_jiff_format(std::ptr::null(), 2, 0, false, std::ptr::null_mut(), 0) };
        assert_eq!(n, -1);
        // Null output with capacity for a non-empty result: invalid ABI.
        let n = unsafe { sigil_jiff_format(b"%Y".as_ptr(), 2, 0, false, std::ptr::null_mut(), 4) };
        assert_eq!(n, -1);
        // Null output with non-zero but too-small capacity: also invalid
        // ABI (-1), not the required length.
        let n = unsafe {
            sigil_jiff_format(b"%Y-%m-%d".as_ptr(), 8, 0, false, std::ptr::null_mut(), 4)
        };
        assert_eq!(n, -1);
    }

    #[test]
    fn invalid_utf8_format_fails() {
        let mut out = [0u8; 8];
        assert_eq!(format_utc(&[b'%', 0xFF], 0, &mut out), -1);
        assert_eq!(format_utc(&[0xC3, 0x28], 0, &mut out), -1);
    }

    #[test]
    fn oversize_output_fails_at_cap() {
        let exact = vec![b'a'; MAX_OUTPUT];
        let mut out = vec![0u8; MAX_OUTPUT];
        assert_eq!(
            format_utc(&exact, 0, &mut out),
            MAX_OUTPUT as i64,
            "exactly at the cap fits"
        );
        let over = vec![b'a'; MAX_OUTPUT + 1];
        let mut big = vec![0u8; MAX_OUTPUT + 1];
        assert_eq!(format_utc(&over, 0, &mut big), -1, "over the cap fails");
    }

    #[test]
    fn iana_name_directive_at_epoch() {
        let mut out = [0u8; 16];
        let n = format_utc(b"%Q %:z", 0, &mut out);
        assert_eq!(n, 10);
        assert_eq!(&out[..10], b"UTC +00:00");
    }
}
