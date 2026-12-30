//! SHA-256 over a borrowed file descriptor, for the Blood/native host.
//!
//! The descriptor belongs to the caller: it is hashed from offset 0 with
//! `pread`, so the file cursor, an already-buffered header, and the open
//! descriptor itself are untouched, and the path is never reopened.
//! Returns 32 and writes the digest on success, -1 otherwise (output
//! untouched). No signing or verification lives here.

use sha2::{Digest, Sha256};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::slice;

const DIGEST_LEN: usize = 32;
const CHUNK: usize = 8 * 1024;

/// Length of a regular file behind `fd`, or `None` for an invalid
/// descriptor, a non-regular file, or a negative size.
fn regular_len(fd: i32) -> Option<u64> {
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `stat` is a valid out-pointer; a bad fd just fails fstat.
    if unsafe { libc::fstat(fd, &mut stat) } != 0
        || stat.st_mode & libc::S_IFMT != libc::S_IFREG
        || stat.st_size < 0
    {
        return None;
    }
    Some(stat.st_size as u64)
}

fn digest(fd: i32, expected_len: u64) -> Option<[u8; DIGEST_LEN]> {
    if fd < 0 || regular_len(fd)? != expected_len {
        return None;
    }
    // `expected_len` now equals a non-negative `st_size`, so it fits `off_t`.
    let mut hasher = Sha256::new();
    let mut buf = [0u8; CHUNK];
    let mut offset = 0u64;
    while offset < expected_len {
        let want = usize::try_from((expected_len - offset).min(CHUNK as u64)).ok()?;
        // SAFETY: `buf` is valid for `want` writes; `pread` never moves the cursor.
        let n = unsafe {
            libc::pread(
                fd,
                buf.as_mut_ptr().cast(),
                want,
                libc::off_t::try_from(offset).ok()?,
            )
        };
        if n < 0 {
            if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
        if n == 0 {
            return None; // shrank under us
        }
        hasher.update(&buf[..n as usize]);
        offset += n as u64;
    }
    if regular_len(fd)? != expected_len {
        return None; // grew or shrank while hashing
    }
    Some(hasher.finalize().into())
}

/// # Safety
/// `out` must be valid for `cap` writable bytes (null only when `cap < 32`,
/// which fails without touching it). `fd` is only borrowed: never closed
/// here, and its cursor is not moved.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_sha256_fd(
    fd: i32,
    expected_len: u64,
    out: *mut u8,
    cap: u64,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if fd < 0 || cap < DIGEST_LEN as u64 || out.is_null() {
            return -1;
        }
        let Some(digest) = digest(fd, expected_len) else {
            return -1;
        };
        // SAFETY: non-null and `cap >= 32` checked above.
        let dst = unsafe { slice::from_raw_parts_mut(out, DIGEST_LEN) };
        dst.copy_from_slice(&digest);
        DIGEST_LEN as i64
    }))
    .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::{Read, Seek};
    use std::os::unix::io::AsRawFd;
    use std::sync::atomic::{AtomicU64, Ordering};

    const EMPTY: [u8; 32] = [
        0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9,
        0x24, 0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52,
        0xb8, 0x55,
    ];
    const ABC: [u8; 32] = [
        0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22,
        0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00,
        0x15, 0xad,
    ];

    fn temp_file(bytes: &[u8]) -> (File, std::path::PathBuf) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "sigil-digest-test-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, bytes).expect("write temp file");
        let file = File::options()
            .read(true)
            .open(&path)
            .expect("open temp file");
        (file, path)
    }

    fn call(fd: i32, len: u64, out: &mut [u8]) -> i64 {
        unsafe { sigil_sha256_fd(fd, len, out.as_mut_ptr(), out.len() as u64) }
    }

    #[test]
    fn empty_and_known_answer_cursor_unchanged() {
        let (file, path) = temp_file(b"");
        let mut out = [0xA5u8; 64];
        assert_eq!(call(file.as_raw_fd(), 0, &mut out), 32);
        assert_eq!(&out[..32], &EMPTY);
        assert!(out[32..].iter().all(|&b| b == 0xA5));
        drop(file);
        let _ = std::fs::remove_file(path);

        let (mut file, path) = temp_file(b"abc");
        // Advance the cursor, as a buffered header read would.
        let mut first = [0u8; 1];
        file.read_exact(&mut first).expect("read one byte");
        let before = file.stream_position().expect("cursor before");
        let mut out = [0xA5u8; 64];
        assert_eq!(call(file.as_raw_fd(), 3, &mut out), 32);
        assert_eq!(&out[..32], &ABC);
        assert_eq!(file.stream_position().expect("cursor after"), before);
        assert_eq!(before, 1);
        // The borrowed descriptor is still open and readable at its cursor.
        let mut rest = [0u8; 2];
        file.read_exact(&mut rest).expect("read rest");
        assert_eq!(&rest, b"bc");
        drop(file);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn failures_leave_output_untouched() {
        let (file, path) = temp_file(b"abc");
        let mut out = [0xA5u8; 64];
        // Size mismatch, both directions.
        assert_eq!(call(file.as_raw_fd(), 2, &mut out), -1);
        assert_eq!(call(file.as_raw_fd(), 4, &mut out), -1);
        // Too-small output capacity.
        assert_eq!(
            unsafe { sigil_sha256_fd(file.as_raw_fd(), 3, out.as_mut_ptr(), 31) },
            -1
        );
        // Null output with room claimed.
        assert_eq!(
            unsafe { sigil_sha256_fd(file.as_raw_fd(), 3, std::ptr::null_mut(), 32) },
            -1
        );
        // Invalid descriptor.
        assert_eq!(call(-1, 0, &mut out), -1);
        assert_eq!(call(-1, 3, &mut out), -1);
        assert!(out.iter().all(|&b| b == 0xA5));
        drop(file);
        let _ = std::fs::remove_file(path);

        // A directory is not a regular file.
        let dir = File::open(std::env::temp_dir()).expect("open dir");
        let mut out = [0xA5u8; 32];
        assert_eq!(call(dir.as_raw_fd(), 0, &mut out), -1);
        assert!(out.iter().all(|&b| b == 0xA5));
    }
}
