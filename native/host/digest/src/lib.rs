//! SHA-256 over a borrowed file descriptor, for the Blood/native host.
//!
//! The descriptor belongs to the caller: it is hashed from offset 0 with
//! `pread`, so the file cursor, an already-buffered header, and the open
//! descriptor itself are untouched, and the path is never reopened.
//! Returns 32 and writes the digest on success, -1 otherwise (output
//! untouched). Ed25519 verification is strict (`verify_strict`, as
//! in the shell updater); no signing lives here and no keys are
//! embedded: the caller supplies the public key bytes per call.
//!
//! `sigil_sha256_bytes` is the same digest over borrowed in-memory
//! bytes instead of a descriptor: the input is read through a
//! raw pointer/length pair and never copied into an owned buffer,
//! empty input (including a null pointer with length 0) hashes as
//! the empty string, and exactly 32 bytes are written on success.

use ed25519_dalek::{Signature, VerifyingKey};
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

/// # Safety
/// `input` must be valid for reads of `len` bytes (null only when
/// `len == 0`, the allowed empty input), and `out` must be valid
/// for `cap` writable bytes (null only when `cap < 32`, which fails
/// without touching it). The input is only borrowed for the hash:
/// the digest is computed into a local array first, so no reference
/// to the input is alive while the output slice is created, and no
/// owned copy of the input is made. On failure `out` is untouched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_sha256_bytes(
    input: *const u8,
    len: u64,
    out: *mut u8,
    cap: u64,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if cap < DIGEST_LEN as u64 || out.is_null() {
            return -1;
        }
        // Both lengths must fit the `isize` limit `from_raw_parts`
        // requires; an oversize input or output claim is refused
        // before either pointer is dereferenced.
        if len > isize::MAX as u64 || cap > isize::MAX as u64 {
            return -1;
        }
        let digest: [u8; DIGEST_LEN] = if len == 0 {
            Sha256::digest([]).into()
        } else {
            if input.is_null() {
                return -1;
            }
            // SAFETY: non-null, `len` fits `isize` and `usize` (checked
            // above), and the caller guarantees `len` readable bytes.
            let bytes = unsafe { slice::from_raw_parts(input, len as usize) };
            Sha256::digest(bytes).into()
        };
        // SAFETY: non-null and `cap >= 32` checked above; `bytes`
        // above is out of scope, so input and output never alias
        // through live references.
        let dst = unsafe { slice::from_raw_parts_mut(out, DIGEST_LEN) };
        dst.copy_from_slice(&digest);
        DIGEST_LEN as i64
    }))
    .unwrap_or(-1)
}

/// Strict Ed25519 verification of `message` under the 32-byte
/// public key `key` and 64-byte `signature`; every malformed input
/// (wrong lengths, null pointers with a nonzero claim, oversize
/// claims) is a plain `false`, never a panic. An empty message
/// (including a null pointer with length 0) is valid input.
///
/// # Safety
/// Each pointer must be valid for reads of its stated length for
/// the call, or null exactly when its length is 0; lengths must
/// fit `isize`. The Blood `[u8]` crossing provides this.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_verify_ed25519(
    key: *const u8,
    key_len: u64,
    message: *const u8,
    message_len: u64,
    signature: *const u8,
    signature_len: u64,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if key_len != 32 || signature_len != 64 || message_len > isize::MAX as u64 {
            return false;
        }
        if key.is_null() || signature.is_null() || (message_len > 0 && message.is_null()) {
            return false;
        }
        // SAFETY: lengths and pointers checked above (32/64 exact,
        // message fits `isize`), per the caller contract.
        let (key, signature, message) = unsafe {
            (
                slice::from_raw_parts(key, 32),
                slice::from_raw_parts(signature, 64),
                if message_len == 0 {
                    &[]
                } else {
                    slice::from_raw_parts(message, message_len as usize)
                },
            )
        };
        let Ok(key) = <[u8; 32]>::try_from(key) else {
            return false;
        };
        let Ok(key) = VerifyingKey::from_bytes(&key) else {
            return false;
        };
        let Ok(signature) = Signature::from_slice(signature) else {
            return false;
        };
        key.verify_strict(message, &signature).is_ok()
    }))
    .unwrap_or(false)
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

    const A_NUL_B: [u8; 32] = [
        0x59, 0xb2, 0x71, 0xae, 0x1b, 0xbc, 0xb1, 0xd3, 0x1d, 0x41, 0x92, 0x98, 0x17, 0xf4, 0xb1,
        0x6f, 0xb4, 0x39, 0xeb, 0x4f, 0x31, 0x52, 0x0b, 0x5a, 0xd1, 0xd5, 0xce, 0x98, 0x92, 0x0a,
        0x71, 0x38,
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

    fn call_bytes(input: *const u8, len: u64, out: &mut [u8]) -> i64 {
        unsafe { sigil_sha256_bytes(input, len, out.as_mut_ptr(), out.len() as u64) }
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
    fn bytes_empty_abc_and_embedded_nul() {
        // Empty input is permitted, including a null pointer.
        let mut out = [0xA5u8; 64];
        assert_eq!(call_bytes(std::ptr::null(), 0, &mut out), 32);
        assert_eq!(&out[..32], &EMPTY);
        assert!(out[32..].iter().all(|&b| b == 0xA5));

        let mut out = [0xA5u8; 64];
        assert_eq!(call_bytes(b"abc".as_ptr(), 3, &mut out), 32);
        assert_eq!(&out[..32], &ABC);
        assert!(out[32..].iter().all(|&b| b == 0xA5));

        // An interior NUL is data, not a terminator.
        let mut out = [0xA5u8; 64];
        assert_eq!(call_bytes(b"a\0b".as_ptr(), 3, &mut out), 32);
        assert_eq!(&out[..32], &A_NUL_B);
        assert!(out[32..].iter().all(|&b| b == 0xA5));
    }

    #[test]
    fn bytes_failures_leave_output_untouched() {
        let mut out = [0xA5u8; 64];
        // Null input with a nonzero length.
        assert_eq!(call_bytes(std::ptr::null(), 3, &mut out), -1);
        // Too-small output capacity.
        assert_eq!(
            unsafe { sigil_sha256_bytes(b"abc".as_ptr(), 3, out.as_mut_ptr(), 31) },
            -1
        );
        // Null output with room claimed.
        assert_eq!(
            unsafe { sigil_sha256_bytes(b"abc".as_ptr(), 3, std::ptr::null_mut(), 32) },
            -1
        );
        // Input length past `isize::MAX` is refused before any read.
        assert_eq!(
            call_bytes(b"abc".as_ptr(), isize::MAX as u64 + 1, &mut out),
            -1
        );
        // Oversize output claim past `isize::MAX` is refused too.
        assert_eq!(
            unsafe {
                sigil_sha256_bytes(b"abc".as_ptr(), 3, out.as_mut_ptr(), isize::MAX as u64 + 1)
            },
            -1
        );
        assert!(out.iter().all(|&b| b == 0xA5));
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

    // RFC 8032 test vector 1 (empty message).
    const RFC8032_KEY: [u8; 32] = [
        0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7, 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64, 0x07,
        0x3a, 0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25, 0xaf, 0x02, 0x1a, 0x68, 0xf7, 0x07,
        0x51, 0x1a,
    ];
    const RFC8032_SIG: [u8; 64] = [
        0xe5, 0x56, 0x43, 0x00, 0xc3, 0x60, 0xac, 0x72, 0x90, 0x86, 0xe2, 0xcc, 0x80, 0x6e, 0x82,
        0x8a, 0x84, 0x87, 0x7f, 0x1e, 0xb8, 0xe5, 0xd9, 0x74, 0xd8, 0x73, 0xe0, 0x65, 0x22, 0x49,
        0x01, 0x55, 0x5f, 0xb8, 0x82, 0x15, 0x90, 0xa3, 0x3b, 0xac, 0xc6, 0x1e, 0x39, 0x70, 0x1c,
        0xf9, 0xb4, 0x6b, 0xd2, 0x5b, 0xf5, 0xf0, 0x59, 0x5b, 0xbe, 0x24, 0x65, 0x51, 0x41, 0x43,
        0x8e, 0x7a, 0x10, 0x0b,
    ];

    fn verify(key: &[u8], message: &[u8], signature: &[u8]) -> bool {
        unsafe {
            sigil_verify_ed25519(
                key.as_ptr(),
                key.len() as u64,
                message.as_ptr(),
                message.len() as u64,
                signature.as_ptr(),
                signature.len() as u64,
            )
        }
    }

    #[test]
    fn verify_ed25519_rfc8032_empty_and_alterations() {
        let (k, s, null) = (RFC8032_KEY.as_ptr(), RFC8032_SIG.as_ptr(), std::ptr::null());
        assert!(verify(&RFC8032_KEY, &[], &RFC8032_SIG));
        assert!(unsafe { sigil_verify_ed25519(k, 32, null, 0, s, 64) });
        assert!(!verify(&RFC8032_KEY, &[0], &RFC8032_SIG));
        let mut bad = RFC8032_SIG;
        bad[0] ^= 1;
        assert!(!verify(&RFC8032_KEY, &[], &bad));
        let mut bad = RFC8032_SIG;
        bad[63] ^= 1;
        assert!(!verify(&RFC8032_KEY, &[], &bad));
    }

    #[test]
    fn verify_ed25519_refuses_malformed_inputs() {
        let (k, s, null) = (RFC8032_KEY.as_ptr(), RFC8032_SIG.as_ptr(), std::ptr::null());
        // (key ptr/len, message ptr/len, signature ptr/len): every
        // row is refused before any pointer is dereferenced.
        let cases: [(*const u8, u64, *const u8, u64, *const u8, u64); 7] = [
            (k, 31, null, 0, s, 64),
            (k, 32, null, 0, s, 63),
            (k, 32, null, 0, s, 65),
            (null, 32, null, 0, s, 64),
            (k, 32, null, 0, null, 64),
            (k, 32, null, 1, s, 64),
            (k, 32, k, isize::MAX as u64 + 1, s, 64),
        ];
        for (kp, kl, mp, ml, sp, sl) in cases {
            assert!(!unsafe { sigil_verify_ed25519(kp, kl, mp, ml, sp, sl) });
        }
    }
}
