use super::*;
use std::fs;
use std::io::Write;
use std::process::Command;
use std::sync::OnceLock;

const PASS: &[u8] = b"correct horse battery staple";

struct Key {
    private: Vec<u8>,
    public: Vec<u8>,
}

struct Fixture {
    ed: Key,
    ed_enc: Key,
    rsa: Key,
    ecdsa: Key,
    pem: Key,
}

/// One disposable key pair per kind, generated once and shared by all
/// tests. Bytes are read into memory and the temp dir removed at once.
fn generate(kind: &str, passphrase: &[u8], pem: bool) -> Key {
    let dir = tempfile::tempdir().expect("disposable SSH fixture");
    let private = dir.path().join("id_test");
    let mut cmd = Command::new("ssh-keygen");
    cmd.args([
        "-q",
        "-t",
        kind,
        "-N",
        std::str::from_utf8(passphrase).unwrap(),
        "-C",
        "",
    ])
    .arg("-f")
    .arg(&private);
    if kind == "rsa" {
        cmd.args(["-b", "2048"]);
    }
    if pem {
        cmd.args(["-m", "PEM"]);
    }
    let out = cmd.output().expect("ssh-keygen available");
    assert!(
        out.status.success(),
        "ssh-keygen: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Key {
        private: fs::read(&private).expect("read private key"),
        public: fs::read(private.with_extension("pub")).expect("read public key"),
    }
}

fn fx() -> &'static Fixture {
    static FX: OnceLock<Fixture> = OnceLock::new();
    FX.get_or_init(|| Fixture {
        ed: generate("ed25519", b"", false),
        ed_enc: generate("ed25519", PASS, false),
        rsa: generate("rsa", b"", false),
        ecdsa: generate("ecdsa", b"", false),
        pem: generate("rsa", PASS, true),
    })
}

type Call = (i32, Vec<u8>, u64);

fn canon(input: &[u8], cap: usize) -> Call {
    let (mut out, mut len) = (vec![0xAAu8; cap], 777u64);
    let code = unsafe {
        sigil_age_canonicalize_public_key(
            input.as_ptr(),
            input.len(),
            out.as_mut_ptr(),
            cap,
            &mut len,
        )
    };
    (code, out, len)
}

fn enc(keys: &[u8], plaintext: &[u8], cap: usize) -> Call {
    let (mut out, mut len) = (vec![0xAAu8; cap], 777u64);
    let code = unsafe {
        sigil_age_encrypt(
            keys.as_ptr(),
            keys.len(),
            plaintext.as_ptr(),
            plaintext.len(),
            out.as_mut_ptr(),
            cap,
            &mut len,
        )
    };
    (code, out, len)
}

fn dec(armor: &[u8], key: &[u8], has: u32, pass: &[u8], cap: usize) -> Call {
    let (mut out, mut len) = (vec![0xAAu8; cap], 777u64);
    let code = unsafe {
        sigil_age_decrypt(
            armor.as_ptr(),
            armor.len(),
            key.as_ptr(),
            key.len(),
            has,
            pass.as_ptr(),
            pass.len(),
            out.as_mut_ptr(),
            cap,
            &mut len,
        )
    };
    (code, out, len)
}

fn verify(key: &[u8], pass: &[u8]) -> i32 {
    unsafe { sigil_age_verify_passphrase(key.as_ptr(), key.len(), pass.as_ptr(), pass.len()) }
}

fn canonical(key: &Key) -> Vec<u8> {
    let (code, out, len) = canon(&key.public, 8192);
    assert_eq!(code, OK, "canonicalize generated key");
    out[..len as usize].to_vec()
}

fn encrypt_ok(keys: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let (code, out, len) = enc(keys, plaintext, MAX_ARMOR_BYTES);
    assert_eq!(code, OK, "encrypt succeeds");
    out[..len as usize].to_vec()
}

fn decrypt_ok(armor: &[u8], key: &Key) -> Vec<u8> {
    let (code, out, len) = dec(armor, &key.private, 0, b"", MAX_PLAINTEXT_BYTES);
    assert_eq!(code, OK, "decrypt succeeds");
    out[..len as usize].to_vec()
}

fn assert_untouched(out: &[u8], len: u64) {
    assert_eq!(len, 0, "length zeroed on failure");
    assert!(
        out.iter().all(|b| *b == 0xAA),
        "output untouched on failure"
    );
}

#[test]
fn canonicalize_strips_and_rejects() {
    let f = fx();
    let line = String::from_utf8_lossy(&f.ed.public).trim().to_owned();
    let (ty, blob) = (
        line.split_whitespace().next().unwrap().to_owned(),
        line.split_whitespace().nth(1).unwrap().to_owned(),
    );
    for input in [
        format!("{line} a comment\n"),
        format!("  {ty}   {blob}  \r\n"),
        format!("{line}\n"),
    ] {
        let (code, out, len) = canon(input.as_bytes(), 8192);
        assert_eq!(code, OK, "canonicalize accepted");
        assert_eq!(
            &out[..len as usize],
            format!("{ty} {blob}").as_bytes(),
            "canonical form"
        );
    }
    let (code, out, len) = canon(&f.ecdsa.public, 8192);
    assert_eq!(code, UNSUPPORTED_PUBLIC_KEY, "ecdsa unsupported");
    assert_untouched(&out, len);
    for bad in [
        &b""[..],
        b"ssh-ed25519",
        b"ssh-ed25519 not-base64!",
        &[0xFF; 8],
    ] {
        assert_ne!(canon(bad, 8192).0, OK, "malformed rejected: {bad:?}");
    }
    let (code, out, len) = canon(&f.ed.public, 8);
    assert_eq!(code, TOO_SMALL, "small output buffer");
    assert_untouched(&out, len);
    assert_eq!(
        canon(&f.ed.public, MAX_PUBLIC_KEYS_BYTES + 1).0,
        INVALID_INPUT,
        "oversized output cap"
    );
    assert_eq!(
        canon(&vec![b'a'; MAX_PUBLIC_KEYS_BYTES + 1], 8192).0,
        TOO_LARGE,
        "oversized input"
    );
}

#[test]
fn encrypt_to_all_keys_decrypt_with_either() {
    let f = fx();
    let mut keys = canonical(&f.rsa);
    keys.push(b'\n');
    keys.extend_from_slice(&canonical(&f.ed));
    keys.push(b'\n');
    let armor = encrypt_ok(&keys, b"hello\x00binary\xffworld");
    assert!(
        armor.starts_with(b"-----BEGIN AGE ENCRYPTED FILE-----"),
        "armor header"
    );
    assert_eq!(
        decrypt_ok(&armor, &f.rsa),
        b"hello\x00binary\xffworld",
        "rsa decrypts"
    );
    assert_eq!(
        decrypt_ok(&armor, &f.ed),
        b"hello\x00binary\xffworld",
        "ed25519 decrypts"
    );
    // Unicode-whitespace wrapping is trimmed (str::trim) before parsing.
    let wrapped = format!("\u{0085}\u{2003}{}\n", std::str::from_utf8(&armor).unwrap());
    assert_eq!(
        decrypt_ok(wrapped.as_bytes(), &f.ed),
        b"hello\x00binary\xffworld",
        "wrapped armor decrypts"
    );
}

#[test]
fn encrypt_rejects_bad_key_sets_and_bounds() {
    let f = fx();
    let canon_ed = canonical(&f.ed);
    assert_eq!(enc(b"", b"hi", 4096).0, INVALID_INPUT, "no keys");
    assert_eq!(
        enc(b"garbage\n", b"hi", 4096).0,
        UNSUPPORTED_PUBLIC_KEY,
        "garbage key"
    );
    let commented = [canon_ed.clone(), b" comment".to_vec()].concat();
    assert_eq!(
        enc(&commented, b"hi", 4096).0,
        INVALID_INPUT,
        "commented key non-canonical"
    );
    assert_eq!(
        enc(&f.ecdsa.public, b"hi", 4096).0,
        UNSUPPORTED_PUBLIC_KEY,
        "ecdsa recipient"
    );
    let (code, out, len) = enc(&canon_ed, b"hi", 16);
    assert_eq!(code, TOO_SMALL, "small armor buffer");
    assert_untouched(&out, len);
    let big = vec![b'x'; MAX_PLAINTEXT_BYTES + 1];
    assert_eq!(
        enc(&canon_ed, &big, MAX_ARMOR_BYTES).0,
        TOO_LARGE,
        "plaintext bound"
    );
    let mut many = Vec::new();
    for _ in 0..=MAX_KEYS {
        many.extend_from_slice(&canon_ed);
        many.push(b'\n');
    }
    assert_eq!(
        enc(&many, b"hi", MAX_ARMOR_BYTES).0,
        TOO_MANY_KEYS,
        "recipient bound"
    );
}

#[test]
fn preflight_header_only() {
    let f = fx();
    let armor = encrypt_ok(&canonical(&f.ed), b"data");
    let pf = |a: &[u8]| unsafe { sigil_age_preflight_armor(a.as_ptr(), a.len()) };
    assert_eq!(pf(&armor), OK, "valid armor");
    let wrapped = format!("\u{0085}{}\u{2003}", std::str::from_utf8(&armor).unwrap());
    assert_eq!(pf(wrapped.as_bytes()), OK, "unicode-trimmed armor");
    for bad in [
        &b""[..],
        b"not armor",
        &[0xFF, 0xFE],
        b"-----BEGIN AGE ENCRYPTED FILE-----\ngarbage\n",
    ] {
        assert_eq!(pf(bad), INVALID_ARMOR, "malformed armor: {bad:?}");
    }
    assert_eq!(
        pf(&vec![b'a'; MAX_ARMOR_BYTES + 1]),
        TOO_LARGE,
        "armor bound before parsing"
    );
}

#[test]
fn verify_passphrase_outcomes() {
    let f = fx();
    assert_eq!(verify(&f.ed_enc.private, PASS), OK, "correct passphrase");
    assert_eq!(
        verify(&f.ed_enc.private, b"wrong"),
        WRONG_PASSPHRASE,
        "wrong passphrase"
    );
    assert_eq!(
        verify(&f.ed_enc.private, b""),
        WRONG_PASSPHRASE,
        "empty is a present attempt"
    );
    assert_eq!(
        verify(&f.ed_enc.private, &vec![b'x'; 5000]),
        WRONG_PASSPHRASE,
        "long passphrase attempted (no 4 KiB cap)"
    );
    assert_eq!(
        verify(&f.ed.private, b""),
        KEY_NOT_ENCRYPTED,
        "unencrypted key"
    );
    assert_eq!(
        verify(&f.ed.private, PASS),
        KEY_NOT_ENCRYPTED,
        "unencrypted key, any passphrase"
    );
    assert_eq!(
        verify(b"not a key", b"x"),
        INVALID_PRIVATE_KEY,
        "garbage key"
    );
    assert_eq!(
        verify(&f.ecdsa.private, b"x"),
        UNSUPPORTED_KEY_TYPE,
        "ecdsa private key"
    );
    assert_eq!(
        verify(&f.pem.private, PASS),
        UNSUPPORTED_ENCRYPTED_PEM,
        "old encrypted PEM"
    );
    assert_eq!(
        verify(&f.ed_enc.private, &[0xFF]),
        INVALID_INPUT,
        "non-UTF-8 passphrase"
    );
    assert_eq!(
        verify(&f.ed_enc.private, &vec![b'x'; MAX_PASSPHRASE_BYTES + 1]),
        TOO_LARGE,
        "passphrase bound"
    );
}

#[test]
fn decrypt_passphrase_flag_and_failures() {
    let f = fx();
    let armor = encrypt_ok(&canonical(&f.ed_enc), b"secret text");
    for (has, pass, expect) in [
        (0u32, &b""[..], PASSPHRASE_REQUIRED),
        (1, b"", WRONG_PASSPHRASE),
        (1, b"wrong", WRONG_PASSPHRASE),
        (2, PASS, INVALID_INPUT),
    ] {
        let (code, out, len) = dec(&armor, &f.ed_enc.private, has, pass, 4096);
        assert_eq!(code, expect, "flag {has} pass {pass:?}");
        assert_untouched(&out, len);
    }
    let (code, out, len) = dec(&armor, &f.ed_enc.private, 1, PASS, 4096);
    assert_eq!(code, OK, "correct passphrase decrypts");
    assert_eq!(&out[..len as usize], b"secret text", "exact plaintext");

    let plain_armor = encrypt_ok(&canonical(&f.ed), b"data");
    assert_eq!(
        dec(b"not armor", b"not a key", 0, b"", 4096).0,
        INVALID_ARMOR,
        "header before key"
    );
    assert_eq!(
        dec(&plain_armor, b"not a key", 0, b"", 4096).0,
        INVALID_PRIVATE_KEY,
        "garbage key after preflight"
    );
    let (code, out, len) = dec(&plain_armor, &f.rsa.private, 0, b"", 4096);
    assert_eq!(code, NO_MATCHING_KEYS, "wrong key");
    assert_untouched(&out, len);
    assert_eq!(
        dec(
            &vec![b'a'; MAX_ARMOR_BYTES + 1],
            &f.ed.private,
            0,
            b"",
            4096
        )
        .0,
        TOO_LARGE,
        "armor bound"
    );

    // Tampered payload: the reader surfaces it as an io error, which the
    // oracle maps to its generic decrypt failure (DECRYPT_FAILED here).
    let mut tampered = encrypt_ok(&canonical(&f.ed), b"data data data");
    let pos = tampered.len() / 2;
    tampered[pos] = if tampered[pos] == b'A' { b'B' } else { b'A' };
    let (code, out, len) = dec(&tampered, &f.ed.private, 0, b"", 4096);
    assert!(
        matches!(code, INVALID_ARMOR | DECRYPT_FAILED),
        "tampered armor rejected, got {code}"
    );
    assert_untouched(&out, len);
}

#[test]
fn decrypt_plain_bound_and_nulls() {
    let f = fx();
    // Oversized plaintext built with age directly (adapter refuses to encrypt it).
    let recipient: age::ssh::Recipient = String::from_utf8(canonical(&f.ed))
        .unwrap()
        .parse()
        .unwrap();
    let encryptor =
        age::Encryptor::with_recipients([&recipient as &dyn age::Recipient].into_iter()).unwrap();
    let mut armored = Vec::new();
    let mut writer = encryptor
        .wrap_output(
            age::armor::ArmoredWriter::wrap_output(&mut armored, age::armor::Format::AsciiArmor)
                .unwrap(),
        )
        .unwrap();
    writer
        .write_all(&vec![b'x'; MAX_PLAINTEXT_BYTES + 1])
        .unwrap();
    writer.finish().unwrap().finish().unwrap();
    let (code, out, len) = dec(&armored, &f.ed.private, 0, b"", MAX_PLAINTEXT_BYTES);
    assert_eq!(code, TOO_LARGE, "plaintext bound on read");
    assert_untouched(&out, len);

    let mut len = 9u64;
    let code = unsafe {
        sigil_age_decrypt(
            std::ptr::null(),
            4,
            std::ptr::null(),
            0,
            0,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut len,
        )
    };
    assert_eq!(code, INVALID_INPUT, "null armor with length");
    assert_eq!(len, 0, "length zeroed");
    assert_eq!(
        unsafe { sigil_age_preflight_armor(std::ptr::null(), 3) },
        INVALID_INPUT,
        "null preflight"
    );
    let code = unsafe {
        sigil_age_canonicalize_public_key(
            b"ssh-ed25519 AAAA".as_ptr(),
            16,
            std::ptr::null_mut(),
            16,
            std::ptr::null_mut(),
        )
    };
    assert_eq!(code, INVALID_INPUT, "null out_len");
}
