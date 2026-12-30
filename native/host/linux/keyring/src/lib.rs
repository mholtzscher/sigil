//! Linux Secret Service adapter for the Blood/macOS keychain ABI.
//! Real backend (Linux only): keyring Entry::new("sigil", account).
//! Codes: get = byte count, -1 missing, -3 buffer too small; set/delete = 0; else -2.
//! Values kept byte-for-byte (no trimming here); inputs must be UTF-8.

#![cfg(any(target_os = "linux", test))]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::slice;
use zeroize::Zeroizing;

const SERVICE: &str = "sigil";
const MAX: usize = 1_048_576; // KEYCHAIN_MAX_VALUE_BYTES in keychain.blood
const ACCOUNTS: [&str; 3] = ["github.token", "gif.api_key", "devtools.ssh_passphrase"];

fn guarded(f: impl FnOnce() -> i64) -> i64 {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(-2)
}

fn entry(_account: &str) -> Option<keyring::Entry> {
    #[cfg(target_os = "linux")]
    return keyring::Entry::new(SERVICE, _account).ok();
    #[cfg(not(target_os = "linux"))]
    return None;
}

fn named<'a>(service: &'a [u8], account: &'a [u8]) -> Option<&'a str> {
    let account = std::str::from_utf8(account).ok()?;
    (std::str::from_utf8(service).ok()? == SERVICE && ACCOUNTS.contains(&account))
        .then_some(account)
}

fn get(entry: &keyring::Entry, out: &mut [u8]) -> i64 {
    match entry.get_password() {
        Ok(password) => {
            let secret = Zeroizing::new(password.into_bytes());
            if secret.len() > MAX || secret.len() > out.len() {
                return -3;
            }
            out[..secret.len()].copy_from_slice(&secret);
            secret.len() as i64
        }
        Err(keyring::Error::NoEntry) => -1,
        Err(_) => -2,
    }
}

fn set(entry: &keyring::Entry, value: &[u8]) -> i64 {
    if value.len() > MAX {
        return -2;
    }
    let Ok(value) = std::str::from_utf8(value) else {
        return -2;
    };
    match entry.set_password(value) {
        Ok(()) => 0,
        Err(_) => -2,
    }
}

fn delete(entry: &keyring::Entry) -> i64 {
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => 0,
        Err(_) => -2,
    }
}

/// # Safety
/// ptr valid for len reads, or null exactly when len is 0.
unsafe fn bytes<'a>(ptr: *const u8, len: u64) -> Option<&'a [u8]> {
    let len = usize::try_from(len).ok()?;
    if len == 0 {
        return Some(&[]);
    }
    (!ptr.is_null()).then(|| unsafe { slice::from_raw_parts(ptr, len) })
}

/// # Safety
/// Both pairs valid for their lengths, or null exactly when the length is 0.
unsafe fn checked<'a>(s: *const u8, sl: u64, a: *const u8, al: u64) -> Option<&'a str> {
    let service = unsafe { bytes(s, sl) }?;
    let raw = unsafe { bytes(a, al) }?;
    named(service, raw)
}

/// # Safety
/// Each pointer valid for its length (null iff 0); out writable for cap bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_keychain_get(
    service: *const u8,
    service_len: u64,
    account: *const u8,
    account_len: u64,
    out: *mut u8,
    cap: u64,
) -> i64 {
    guarded(|| {
        let Some(account) = (unsafe { checked(service, service_len, account, account_len) }) else {
            return -2;
        };
        let out = match usize::try_from(cap) {
            Ok(0) => &mut [],
            Ok(n) if !out.is_null() => unsafe { slice::from_raw_parts_mut(out, n) },
            _ => return -2,
        };
        let Some(entry) = entry(account) else {
            return -2;
        };
        get(&entry, out)
    })
}

/// # Safety
/// Each pointer valid for its length, or null exactly when that length is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_keychain_set(
    service: *const u8,
    service_len: u64,
    account: *const u8,
    account_len: u64,
    value: *const u8,
    value_len: u64,
) -> i64 {
    guarded(|| {
        let Some(account) = (unsafe { checked(service, service_len, account, account_len) }) else {
            return -2;
        };
        let Some(value) = (unsafe { bytes(value, value_len) }) else {
            return -2;
        };
        let Some(entry) = entry(account) else {
            return -2;
        };
        set(&entry, value)
    })
}

/// # Safety
/// Each pointer valid for its length, or null exactly when that length is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_keychain_delete(
    service: *const u8,
    service_len: u64,
    account: *const u8,
    account_len: u64,
) -> i64 {
    guarded(|| {
        let Some(account) = (unsafe { checked(service, service_len, account, account_len) }) else {
            return -2;
        };
        let Some(entry) = entry(account) else {
            return -2;
        };
        delete(&entry)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Once;

    fn mock_entry() -> keyring::Entry {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            keyring::set_default_credential_builder(keyring::mock::default_credential_builder())
        });
        keyring::Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()))
    }

    fn p(b: &[u8]) -> (*const u8, u64) {
        (b.as_ptr(), b.len() as u64)
    }

    fn ffi_get(s: &[u8], a: &[u8], out: &mut [u8]) -> i64 {
        let (sp, sl) = p(s);
        let (ap, al) = p(a);
        unsafe { sigil_keychain_get(sp, sl, ap, al, out.as_mut_ptr(), out.len() as u64) }
    }

    fn ffi_set(s: &[u8], a: &[u8], v: &[u8]) -> i64 {
        let (sp, sl) = p(s);
        let (ap, al) = p(a);
        let (vp, vl) = p(v);
        unsafe { sigil_keychain_set(sp, sl, ap, al, vp, vl) }
    }

    fn ffi_delete(s: &[u8], a: &[u8]) -> i64 {
        let (sp, sl) = p(s);
        let (ap, al) = p(a);
        unsafe { sigil_keychain_delete(sp, sl, ap, al) }
    }

    #[test]
    fn mock_entry_round_trip_caps_and_errors() {
        let entry = mock_entry();
        let mock: &keyring::mock::MockCredential = entry.get_credential().downcast_ref().unwrap();
        let invalid = || keyring::Error::Invalid("mock".to_string(), "synthetic".to_string());
        let mut out = [0xA5; 32];
        assert_eq!(get(&entry, &mut out), -1);
        assert!(out.iter().all(|&b| b == 0xA5));
        assert_eq!(set(&entry, b"secret"), 0);
        assert_eq!(get(&entry, &mut out), 6);
        assert_eq!(&out[..6], b"secret");
        assert_eq!(set(&entry, b"  a\0b\t"), 0); // whitespace/NUL preserved
        assert_eq!(get(&entry, &mut out), 6);
        assert_eq!(&out[..6], b"  a\0b\t");
        assert_eq!(set(&entry, b""), 0);
        assert_eq!(get(&entry, &mut out), 0); // empty stored value
        assert_eq!(set(&entry, b"12345678"), 0);
        let mut small = [0xA5; 4];
        assert_eq!(get(&entry, &mut small), -3);
        assert!(small.iter().all(|&b| b == 0xA5));
        assert_eq!(set(&entry, b"\xff"), -2);
        assert_eq!(set(&entry, &vec![b'a'; MAX + 1]), -2);
        assert_eq!(get(&entry, &mut out), 8);
        assert_eq!(&out[..8], b"12345678"); // failed sets did not overwrite
        mock.set_error(invalid());
        assert_eq!(get(&entry, &mut out), -2);
        mock.set_error(invalid());
        assert_eq!(set(&entry, b"new"), -2);
        mock.set_error(invalid());
        assert_eq!(delete(&entry), -2);
        assert_eq!(get(&entry, &mut out), 8);
        entry
            .set_password(&"b".repeat(MAX + 1))
            .expect("mock stores it");
        let mut big = vec![0xA5; MAX + 1];
        assert_eq!(get(&entry, &mut big), -3); // get-side cap, no writes
        assert!(big.iter().all(|&b| b == 0xA5));
        assert_eq!(guarded(|| panic!("synthetic")), -2);
        mock.set_error(invalid());
        assert_eq!(delete(&entry), -2);
        entry.delete_credential().ok();
        assert_eq!(delete(&entry), 0); // deleting missing succeeds
    }

    #[test]
    fn ffi_rejects_invalid_service_account_and_nulls_before_any_access() {
        for account in ACCOUNTS {
            assert_eq!(named(b"sigil", account.as_bytes()), Some(account));
        }
        for (service, account) in [
            (b"other" as &[u8], b"github.token" as &[u8]),
            (b"sigil", b"evil.account"),
            (b"\xff", b"github.token"),
            (b"sigil", b"\xff\xfe"),
        ] {
            let mut out = [0xA5; 16];
            assert_eq!(ffi_get(service, account, &mut out), -2);
            assert!(out.iter().all(|&b| b == 0xA5));
            assert_eq!(ffi_set(service, account, b"x"), -2);
            assert_eq!(ffi_delete(service, account), -2);
        }
        let mut out = [0xA5; 8];
        let (ap, al) = p(b"github.token");
        unsafe {
            assert_eq!(
                sigil_keychain_get(std::ptr::null(), 5, ap, al, out.as_mut_ptr(), 8),
                -2
            );
            assert_eq!(
                sigil_keychain_set(SERVICE.as_ptr(), 5, ap, al, std::ptr::null(), 3),
                -2
            );
        }
        assert!(out.iter().all(|&b| b == 0xA5));
    }
}
