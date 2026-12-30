//! Bytes-in/out age adapter: canonicalize an SSH public key, encrypt to
//! canonical keys, preflight armor, verify an encrypted key's passphrase,
//! and decrypt armor with borrowed private-key bytes. No file, network,
//! keychain, UI, or caller policy lives here; the caller supplies bytes
//! and buffers and maps codes to user-facing errors. Safe inner fns do
//! the work on slices; the `unsafe extern "C"` fns only cross the
//! pointer/length boundary and convert `Err(code)` results.
//!
//! Output contract (all output fns): `out_len` is set to 0 on entry
//! (when non-null) and to the written length only on `OK`; the output
//! buffer is untouched on every failure. Encrypt is single-shot (no
//! needed-length retry): the caller provides a buffer of up to 4 MiB.
//!
//! Codes (bounded, no strings/diagnostics on failure):
//! `0` OK, `1` INVALID_INPUT, `2` TOO_SMALL, `3` TOO_LARGE,
//! `4` UNSUPPORTED_PUBLIC_KEY, `5` TOO_MANY_KEYS (>100 recipients),
//! `6` INVALID_ARMOR, `7` INVALID_PRIVATE_KEY, `8` UNSUPPORTED_KEY_TYPE,
//! `9` UNSUPPORTED_ENCRYPTED_PEM, `10` UNSUPPORTED_ENCRYPTED_SSH,
//! `11` PASSPHRASE_REQUIRED, `12` WRONG_PASSPHRASE, `13` NO_MATCHING_KEYS,
//! `14` DECRYPT_FAILED, `15` ENCRYPT_FAILED, `16` KEY_NOT_ENCRYPTED,
//! `17` TOO_MUCH_WORK, `18` INTERNAL (panic caught). Decryptor errors
//! map exactly as `message/src/crypto.rs::age_decrypt_error` in both
//! the header and decrypt stages (see `age_error_code`).
//!
//! Secrets: private-key/passphrase inputs are only borrowed here (age
//! parses into its own owned identity, which this crate cannot
//! zeroize). Owned copies made here -- the passphrase `SecretString`
//! handed to age (zeroized by secrecy on drop) and the decrypted
//! plaintext `Zeroizing<Vec<u8>>` -- are zeroized on every path.

use std::io::{Cursor, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use zeroize::Zeroizing;

const OK: i32 = 0;
const INVALID_INPUT: i32 = 1;
const TOO_SMALL: i32 = 2;
const TOO_LARGE: i32 = 3;
const UNSUPPORTED_PUBLIC_KEY: i32 = 4;
const TOO_MANY_KEYS: i32 = 5;
const INVALID_ARMOR: i32 = 6;
const INVALID_PRIVATE_KEY: i32 = 7;
const UNSUPPORTED_KEY_TYPE: i32 = 8;
const UNSUPPORTED_ENCRYPTED_PEM: i32 = 9;
const UNSUPPORTED_ENCRYPTED_SSH: i32 = 10;
const PASSPHRASE_REQUIRED: i32 = 11;
const WRONG_PASSPHRASE: i32 = 12;
const NO_MATCHING_KEYS: i32 = 13;
const DECRYPT_FAILED: i32 = 14;
const ENCRYPT_FAILED: i32 = 15;
const KEY_NOT_ENCRYPTED: i32 = 16;
const TOO_MUCH_WORK: i32 = 17;
const INTERNAL: i32 = 18;

const MAX_PLAINTEXT_BYTES: usize = 1024 * 1024;
const MAX_ARMOR_BYTES: usize = 4 * 1024 * 1024;
const MAX_PUBLIC_KEYS_BYTES: usize = 128 * 1024;
const MAX_KEYS: usize = 100;
const MAX_PRIVATE_KEY_BYTES: usize = 256 * 1024;
const MAX_PASSPHRASE_BYTES: usize = 1024 * 1024;

/// Run an inner fn, converting `Err(code)` and panics to codes.
fn guard<F: FnOnce() -> Result<(), i32>>(f: F) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => OK,
        Ok(Err(code)) => code,
        Err(_) => INTERNAL,
    }
}

/// # Safety
/// `ptr` must be readable for `len` bytes for the call, or null iff
/// `len == 0`. Lengths over `max` are rejected before any read.
unsafe fn slice_or_empty<'a>(ptr: *const u8, len: usize, max: usize) -> Result<&'a [u8], i32> {
    if len > max {
        return Err(TOO_LARGE);
    }
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return Err(INVALID_INPUT);
    }
    // SAFETY: caller contract above; null/oversize rejected before this.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// # Safety
/// Like `slice_or_empty`, but writable; `cap` over `max` is rejected
/// before any write.
unsafe fn out_slice_or_empty<'a>(
    ptr: *mut u8,
    cap: usize,
    max: usize,
) -> Result<&'a mut [u8], i32> {
    if cap > max {
        return Err(INVALID_INPUT);
    }
    if cap == 0 {
        return Ok(&mut []);
    }
    if ptr.is_null() || cap > isize::MAX as usize {
        return Err(INVALID_INPUT);
    }
    // SAFETY: caller contract above; null/oversize rejected before this.
    Ok(unsafe { std::slice::from_raw_parts_mut(ptr, cap) })
}

/// # Safety
/// `ptr` must be valid for one `u64` write, or null (rejected).
unsafe fn write_len(ptr: *mut u64, value: u64) -> Result<(), i32> {
    if ptr.is_null() {
        return Err(INVALID_INPUT);
    }
    // SAFETY: non-null checked above; caller contract.
    unsafe { *ptr = value };
    Ok(())
}

/// Copy into `out` and return the length, or `TOO_SMALL` untouched.
fn emit(out: &mut [u8], data: &[u8]) -> Result<usize, i32> {
    if data.len() > out.len() {
        return Err(TOO_SMALL);
    }
    out[..data.len()].copy_from_slice(data);
    Ok(data.len())
}

/// Parse one supported (`ssh-rsa`/`ssh-ed25519`) recipient from the
/// first two whitespace-separated fields; a trailing comment is dropped.
fn canonical_recipient(text: &str) -> Result<age::ssh::Recipient, i32> {
    let mut fields = text.split_whitespace();
    let key_type = fields.next().ok_or(INVALID_INPUT)?;
    if key_type != "ssh-rsa" && key_type != "ssh-ed25519" {
        return Err(UNSUPPORTED_PUBLIC_KEY);
    }
    let blob = fields.next().ok_or(INVALID_INPUT)?;
    format!("{key_type} {blob}")
        .parse::<age::ssh::Recipient>()
        .map_err(|_| UNSUPPORTED_PUBLIC_KEY)
}

fn canonicalize_inner(key: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    let text = std::str::from_utf8(key).map_err(|_| INVALID_INPUT)?;
    emit(out, canonical_recipient(text)?.to_string().as_bytes())
}

/// Parse borrowed private-key bytes; unsupported keys get distinct codes.
fn parse_identity(key: &[u8]) -> Result<age::ssh::Identity, i32> {
    let identity =
        age::ssh::Identity::from_buffer(Cursor::new(key), None).map_err(|_| INVALID_PRIVATE_KEY)?;
    match &identity {
        age::ssh::Identity::Unsupported(age::ssh::UnsupportedKey::EncryptedPem) => {
            Err(UNSUPPORTED_ENCRYPTED_PEM)
        }
        age::ssh::Identity::Unsupported(age::ssh::UnsupportedKey::EncryptedSsh(_)) => {
            Err(UNSUPPORTED_ENCRYPTED_SSH)
        }
        age::ssh::Identity::Unsupported(_) => Err(UNSUPPORTED_KEY_TYPE),
        _ => Ok(identity),
    }
}

/// The single decryptor-error mapping, identical in the header and
/// decrypt stages, mirroring `age_decrypt_error` in the oracle crate.
fn age_error_code(err: age::DecryptError) -> i32 {
    match err {
        age::DecryptError::NoMatchingKeys => NO_MATCHING_KEYS,
        age::DecryptError::KeyDecryptionFailed => WRONG_PASSPHRASE,
        age::DecryptError::InvalidHeader
        | age::DecryptError::InvalidMac
        | age::DecryptError::UnknownFormat
        | age::DecryptError::Io(_) => INVALID_ARMOR,
        age::DecryptError::ExcessiveWork { .. } => TOO_MUCH_WORK,
        _ => DECRYPT_FAILED,
    }
}

/// Parse only the armor header (`str::trim` first, as in the oracle):
/// no private-key material is touched before this succeeds.
fn preflight_decryptor(
    armor: &[u8],
) -> Result<age::Decryptor<age::armor::ArmoredReader<std::io::BufReader<&[u8]>>>, i32> {
    let text = std::str::from_utf8(armor).map_err(|_| INVALID_ARMOR)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(INVALID_ARMOR);
    }
    let reader = age::armor::ArmoredReader::new(trimmed.as_bytes());
    age::Decryptor::new_buffered(reader).map_err(age_error_code)
}

fn preflight_inner(armor: &[u8]) -> Result<(), i32> {
    preflight_decryptor(armor).map(|_| ())
}

/// Unlock an encrypted identity; `passphrase` is the raw present bytes
/// (empty is a present attempt, distinct from `None`).
fn unlock(
    identity: age::ssh::Identity,
    passphrase: Option<&[u8]>,
) -> Result<age::ssh::Identity, i32> {
    match identity {
        age::ssh::Identity::Encrypted(encrypted) => {
            let passphrase = passphrase.ok_or(PASSPHRASE_REQUIRED)?;
            let passphrase = std::str::from_utf8(passphrase).map_err(|_| INVALID_INPUT)?;
            let secret = age::secrecy::SecretString::from(passphrase.to_owned());
            encrypted
                .decrypt(secret)
                .map(Into::into)
                .map_err(|_| WRONG_PASSPHRASE)
        }
        other => Ok(other),
    }
}

fn encrypt_inner(keys: &[u8], plaintext: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    let text = std::str::from_utf8(keys).map_err(|_| INVALID_INPUT)?;
    let mut recipients: Vec<age::ssh::Recipient> = Vec::new();
    for line in text.lines() {
        if recipients.len() >= MAX_KEYS {
            return Err(TOO_MANY_KEYS);
        }
        let recipient = canonical_recipient(line)?;
        if recipient.to_string() != line {
            return Err(INVALID_INPUT);
        }
        recipients.push(recipient);
    }
    if recipients.is_empty() {
        return Err(INVALID_INPUT);
    }
    let encryptor =
        age::Encryptor::with_recipients(recipients.iter().map(|k| k as &dyn age::Recipient))
            .map_err(|_| ENCRYPT_FAILED)?;
    let mut armored: Vec<u8> = Vec::new();
    let writer =
        age::armor::ArmoredWriter::wrap_output(&mut armored, age::armor::Format::AsciiArmor)
            .map_err(|_| ENCRYPT_FAILED)?;
    let mut writer = encryptor.wrap_output(writer).map_err(|_| ENCRYPT_FAILED)?;
    writer.write_all(plaintext).map_err(|_| ENCRYPT_FAILED)?;
    writer
        .finish()
        .map_err(|_| ENCRYPT_FAILED)?
        .finish()
        .map_err(|_| ENCRYPT_FAILED)?;
    emit(out, &armored)
}

fn verify_inner(key: &[u8], passphrase: &[u8]) -> Result<(), i32> {
    let passphrase = std::str::from_utf8(passphrase).map_err(|_| INVALID_INPUT)?;
    match parse_identity(key)? {
        age::ssh::Identity::Encrypted(encrypted) => {
            let secret = age::secrecy::SecretString::from(passphrase.to_owned());
            encrypted
                .decrypt(secret)
                .map(|_| ())
                .map_err(|_| WRONG_PASSPHRASE)
        }
        _ => Err(KEY_NOT_ENCRYPTED),
    }
}

fn decrypt_inner(
    armor: &[u8],
    key: &[u8],
    passphrase: Option<&[u8]>,
    out: &mut [u8],
) -> Result<usize, i32> {
    let decryptor = preflight_decryptor(armor)?;
    let identity = unlock(parse_identity(key)?, passphrase)?;
    let mut reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(age_error_code)?;
    let mut plaintext = Zeroizing::new(Vec::new());
    reader
        .by_ref()
        .take(MAX_PLAINTEXT_BYTES as u64 + 1)
        .read_to_end(&mut plaintext)
        .map_err(|_| DECRYPT_FAILED)?;
    if plaintext.len() > MAX_PLAINTEXT_BYTES {
        return Err(TOO_LARGE);
    }
    emit(out, &plaintext)
}

/// Canonicalize one SSH public key (age parse, then `Display`).
///
/// # Safety
/// `key` valid for reads of `key_len` bytes (null iff 0); `out` valid
/// for writes of `out_cap` bytes (null iff 0); `out_len` for one write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_age_canonicalize_public_key(
    key: *const u8,
    key_len: usize,
    out: *mut u8,
    out_cap: usize,
    out_len: *mut u64,
) -> i32 {
    guard(|| {
        // SAFETY: caller contract for every pointer below.
        unsafe {
            write_len(out_len, 0)?;
            let key = slice_or_empty(key, key_len, MAX_PUBLIC_KEYS_BYTES)?;
            let out = out_slice_or_empty(out, out_cap, MAX_PUBLIC_KEYS_BYTES)?;
            let len = canonicalize_inner(key, out)?;
            write_len(out_len, len as u64)
        }
    })
}

/// Encrypt to every canonical key in `keys` (newline-separated, no
/// comments). Single-shot: on `TOO_SMALL` nothing is written; the
/// caller supplies a larger (up to 4 MiB) buffer, not a retry.
///
/// # Safety
/// As `sigil_age_canonicalize_public_key`, for each pointer/length pair.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_age_encrypt(
    keys: *const u8,
    keys_len: usize,
    plaintext: *const u8,
    plaintext_len: usize,
    out: *mut u8,
    out_cap: usize,
    out_len: *mut u64,
) -> i32 {
    guard(|| {
        // SAFETY: caller contract.
        unsafe {
            write_len(out_len, 0)?;
            let keys = slice_or_empty(keys, keys_len, MAX_PUBLIC_KEYS_BYTES)?;
            let plaintext = slice_or_empty(plaintext, plaintext_len, MAX_PLAINTEXT_BYTES)?;
            let out = out_slice_or_empty(out, out_cap, MAX_ARMOR_BYTES)?;
            let len = encrypt_inner(keys, plaintext, out)?;
            write_len(out_len, len as u64)
        }
    })
}

/// Preflight an armor header without touching any private key.
///
/// # Safety
/// `armor` valid for reads of `armor_len` bytes (null iff 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_age_preflight_armor(armor: *const u8, armor_len: usize) -> i32 {
    guard(|| {
        // SAFETY: caller contract.
        let armor = unsafe { slice_or_empty(armor, armor_len, MAX_ARMOR_BYTES) }?;
        preflight_inner(armor)
    })
}

/// Verify `passphrase` (present, possibly empty) unlocks `key`.
/// The unlocked identity is dropped inside age and never returned.
///
/// # Safety
/// Both inputs valid for reads of their lengths (null iff 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigil_age_verify_passphrase(
    key: *const u8,
    key_len: usize,
    passphrase: *const u8,
    passphrase_len: usize,
) -> i32 {
    guard(|| {
        // SAFETY: caller contract.
        unsafe {
            let key = slice_or_empty(key, key_len, MAX_PRIVATE_KEY_BYTES)?;
            let passphrase = slice_or_empty(passphrase, passphrase_len, MAX_PASSPHRASE_BYTES)?;
            verify_inner(key, passphrase)
        }
    })
}

/// Decrypt `armor` with borrowed private-key bytes; the header is
/// preflighted before the key is parsed. `has_passphrase` 0 = absent
/// (encrypted key -> `PASSPHRASE_REQUIRED`), 1 = present (empty is a
/// present empty passphrase). Plaintext is raw bytes.
///
/// # Safety
/// As `sigil_age_canonicalize_public_key` for each pair; `passphrase`
/// (when `has_passphrase == 1`) valid for `passphrase_len` (null iff 0).
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn sigil_age_decrypt(
    armor: *const u8,
    armor_len: usize,
    key: *const u8,
    key_len: usize,
    has_passphrase: u32,
    passphrase: *const u8,
    passphrase_len: usize,
    out: *mut u8,
    out_cap: usize,
    out_len: *mut u64,
) -> i32 {
    guard(|| {
        // SAFETY: caller contract.
        unsafe {
            write_len(out_len, 0)?;
            if has_passphrase > 1 {
                return Err(INVALID_INPUT);
            }
            let armor = slice_or_empty(armor, armor_len, MAX_ARMOR_BYTES)?;
            let out = out_slice_or_empty(out, out_cap, MAX_PLAINTEXT_BYTES)?;
            let key = slice_or_empty(key, key_len, MAX_PRIVATE_KEY_BYTES)?;
            let passphrase = slice_or_empty(passphrase, passphrase_len, MAX_PASSPHRASE_BYTES)?;
            let len = decrypt_inner(armor, key, (has_passphrase == 1).then_some(passphrase), out)?;
            write_len(out_len, len as u64)
        }
    })
}

#[cfg(test)]
mod tests;
