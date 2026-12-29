//! One-symbol scorer-only adapter over `nucleo-matcher` for Blood.
//!
//! [`sigil_nucleo_score`] scores one query against one text with Rune core
//! search's configuration (`Pattern(Ignore, Smart, Fuzzy)` under
//! `Matcher::new(Config::DEFAULT)`), returning the score (`>= 0`), `-1` for
//! no match, or `-2` for invalid input or a caught panic.
//!
//! The pattern (which copies the query) is a per-call local, never retained.
//! The matcher and its scratch live in thread-local storage, cleared of the
//! haystack after each call, so concurrent worker-thread calls are safe.

use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Scratch {
    matcher: Matcher,
    buf: Vec<char>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::new(Scratch {
        matcher: Matcher::new(Config::DEFAULT),
        buf: Vec::new(),
    });
}

fn score_inner(query: &str, text: &str) -> i64 {
    // Local pattern: the copied needle (the query) is dropped on return and
    // never retained in thread-local storage.
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        let Scratch { matcher, buf } = &mut *scratch;
        let scored = pattern.score(Utf32Str::new(text, buf), matcher);
        scratch.buf.clear();
        match scored {
            Some(score) => i64::from(score),
            None => -1,
        }
    })
}

/// Reborrow `len` bytes at `ptr` as a slice.
///
/// # Safety
///
/// `ptr` must be valid for reads of `len` bytes for the returned lifetime
/// and `len` must not exceed `isize::MAX` (the latter is also checked here
/// and yields `None`). A null `ptr` with `len == 0` yields an empty slice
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

/// Score `query` against `text`; see the crate docs for return values.
///
/// # Safety
///
/// Each pointer must be valid for reads of its length in bytes for the
/// duration of the call, or null exactly when its length is 0, and each
/// length must not exceed `isize::MAX`. Pointer validity cannot be checked
/// here and is the caller's contract (the Blood `[u8]` crossing provides
/// it); null, oversize lengths and non-UTF-8 contents are rejected below.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_nucleo_score(
    query: *const u8,
    query_len: usize,
    text: *const u8,
    text_len: usize,
) -> i64 {
    let run = || -> i64 {
        // SAFETY: the Blood `[u8]` caller upholds this fn's # Safety
        // contract for both ranges, bounded to the call duration.
        let query_bytes = unsafe { slice_or_empty(query, query_len) };
        let text_bytes = unsafe { slice_or_empty(text, text_len) };
        let (Some(query_bytes), Some(text_bytes)) = (query_bytes, text_bytes) else {
            return -2;
        };
        let (Ok(query_str), Ok(text_str)) = (
            std::str::from_utf8(query_bytes),
            std::str::from_utf8(text_bytes),
        ) else {
            return -2;
        };
        score_inner(query_str, text_str)
    };
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(-2)
}
