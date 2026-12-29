use super::*;
use crate::KeySource;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use tear_pbt::prelude::*;

const PASSPHRASE: &str = "correct horse battery staple";

struct GeneratedKey {
    _dir: tempfile::TempDir,
    private: PathBuf,
    public_line: String,
}

fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir_in("/dev/shm")
        .or_else(|_| tempfile::tempdir())
        .unwrap()
}

/// Generates a disposable key pair in a temp directory via ssh-keygen.
/// The private key never leaves that directory and is deleted with it.
fn generate_key(kind: &str, passphrase: &str) -> GeneratedKey {
    let dir = temp_dir();
    let private = dir.path().join("id_test");
    let mut command = Command::new("ssh-keygen");
    command
        .args(["-q", "-t", kind])
        .args(["-N", passphrase])
        .args(["-C", ""])
        .arg("-f")
        .arg(&private);
    if kind == "rsa" {
        command.args(["-b", "2048"]);
    }
    let output = command.output().expect("ssh-keygen available");
    assert!(
        output.status.success(),
        "ssh-keygen failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let public_line = fs::read_to_string(format!("{}.pub", private.display()))
        .expect("read generated public key")
        .trim()
        .to_owned();
    GeneratedKey {
        _dir: dir,
        private,
        public_line,
    }
}

fn recipient_for(body: &str) -> Recipient {
    parse_recipient_keys("tester".to_owned(), body).expect("parse generated public keys")
}

fn key_path(key: &GeneratedKey) -> &str {
    key.private.to_str().expect("temp path is UTF-8")
}

fn expected_fingerprint(public_line: &str) -> String {
    let blob = public_line.split_whitespace().nth(1).expect("blob field");
    let decoded = STANDARD.decode(blob).expect("decode public blob");
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(decoded)))
}

struct FakeKeys {
    record: Option<Zeroizing<String>>,
    calls: AtomicUsize,
}

impl FakeKeys {
    fn new(record: Option<Zeroizing<String>>) -> Self {
        Self {
            record,
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl KeySource for FakeKeys {
    fn key_path(&self) -> String {
        String::new()
    }

    fn stored_passphrase(&self) -> Option<Zeroizing<String>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.record.clone()
    }
}

#[tear_pbt::test]
fn encrypt_decrypt_round_trip_for_generated_text() {
    let key = generate_key("ed25519", "");
    let recipient = recipient_for(&key.public_line);
    property(
        gens::tuple((gens::string().max_len(64), gens::u8_range(0..=3))),
        |_, (text, variant)| {
            let armor = encrypt(&recipient, &text).expect("encrypt generated text");
            assert!(
                armor.starts_with("-----BEGIN AGE ENCRYPTED FILE-----"),
                "armor header present"
            );
            assert!(
                armor
                    .trim_end()
                    .ends_with("-----END AGE ENCRYPTED FILE-----"),
                "armor footer present"
            );
            let pasted = match variant {
                0 => armor.clone(),
                1 => armor.trim_end().to_owned(),
                2 => format!("\n  \t{armor}\r\n\n"),
                _ => format!(" \n\t{}\n\n", armor.trim_end()),
            };
            let decrypted = decrypt(&pasted, key_path(&key), None).expect("decrypt with own key");
            assert_eq!(decrypted, text, "exact UTF-8 round trip");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn armor_size_cap_applies_before_trimming() {
    let key = generate_key("ed25519", "");
    let armor = encrypt(&recipient_for(&key.public_line), "hello").expect("encrypt");
    let padded = format!("{}{armor}", " ".repeat(MAX_ARMOR_BYTES));
    assert_eq!(
        decrypt(&padded, key_path(&key), None),
        Err(DecryptError::Failed("Encrypted text is too large")),
        "outer whitespace does not bypass the armor byte cap"
    );
}

#[tear_pbt::test]
fn valid_logins_accepted_and_hyphen_violations_rejected() {
    property(
        gens::tuple((
            gens::vec(gens::u8_range(0..=4), 1..=6),
            gens::bool(),
            gens::u8_range(0..=4),
            gens::u8_range(0..=2),
        )),
        |_, (choices, at_sign, violation, boundary)| {
            let core: String = choices
                .into_iter()
                .map(|choice| ["a", "b", "Z", "0", "9"][choice as usize])
                .collect();
            let typed = if at_sign {
                format!("@{core}")
            } else {
                core.clone()
            };
            assert_eq!(
                valid_login(&typed).as_deref(),
                Ok(core.as_str()),
                "generated valid login accepted with optional @"
            );
            let boundary_len = [38usize, 39, 40][boundary as usize];
            let boundary_login = "a".repeat(boundary_len);
            let typed_boundary = if at_sign {
                format!("@{boundary_login}")
            } else {
                boundary_login.clone()
            };
            if boundary_len <= 39 {
                assert_eq!(
                    valid_login(&typed_boundary).as_deref(),
                    Ok(boundary_login.as_str()),
                    "38 and 39 char logins accepted"
                );
            } else {
                assert!(
                    valid_login(&typed_boundary).is_err(),
                    "40 char login rejected"
                );
            }
            let (bad, label) = match violation {
                1 => (format!("-{core}"), "leading hyphen rejected"),
                2 => (format!("{core}-"), "trailing hyphen rejected"),
                3 => (format!("{core}--x"), "consecutive hyphens rejected"),
                4 => (format!("{core}_x"), "underscore rejected"),
                _ => (format!("@{core}@x"), "second @ rejected"),
            };
            assert!(valid_login(&bad).is_err(), "{label}");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn repeated_keys_dedupe_to_one_fingerprint_matching_the_blob() {
    let key = generate_key("ed25519", "");
    let expected = expected_fingerprint(&key.public_line);
    property(gens::vec(gens::u8_range(0..=2), 0..=4), |_, repeats| {
        let mut body = String::new();
        for (index, _) in repeats.iter().enumerate() {
            body.push_str(&key.public_line);
            body.push('\n');
            body.push_str(&format!("{} comment-{index}\n", key.public_line));
        }
        body.push('\n');
        let parsed = parse_recipient_keys("tester".to_owned(), &body);
        if repeats.is_empty() {
            assert_eq!(
                parsed.map(|_| ()),
                Err("No public SSH keys found for that GitHub user"),
                "empty body has no usable keys"
            );
        } else {
            let recipient = parsed.expect("repeated generated key parses");
            assert_eq!(recipient.login, "tester", "login preserved");
            assert_eq!(recipient.keys.len(), 1, "duplicate keys deduplicated");
            assert_eq!(
                recipient.fingerprints,
                vec![expected.clone()],
                "fingerprint computed from the key blob, not the line"
            );
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn rsa_and_ed25519_recipients_both_decrypt_the_same_armor() {
    let rsa = generate_key("rsa", "");
    let ed25519 = generate_key("ed25519", "");
    let body = format!(
        "{}\n{}\n{}",
        rsa.public_line, ed25519.public_line, rsa.public_line
    );
    let recipient = recipient_for(&body);
    assert_eq!(recipient.keys.len(), 2, "duplicate RSA line deduplicated");
    assert_eq!(recipient.fingerprints.len(), 2, "one fingerprint per key");
    assert_eq!(
        recipient.fingerprints,
        vec![
            expected_fingerprint(&rsa.public_line),
            expected_fingerprint(&ed25519.public_line)
        ],
        "fingerprints match each public blob in order"
    );
    let armor = encrypt(&recipient, "secret text\nsecond line\n").expect("encrypt");
    assert_eq!(
        decrypt(&armor, key_path(&rsa), None).expect("RSA decrypts"),
        "secret text\nsecond line\n",
        "RSA private key recovers exact text"
    );
    assert_eq!(
        decrypt(&armor, key_path(&ed25519), None).expect("Ed25519 decrypts"),
        "secret text\nsecond line\n",
        "Ed25519 private key recovers exact text"
    );
}

#[test]
fn fingerprint_matches_ssh_keygen_listing() {
    let key = generate_key("ed25519", "");
    let recipient = recipient_for(&key.public_line);
    let public_file = key._dir.path().join("listed.pub");
    fs::write(&public_file, format!("{}\n", key.public_line)).unwrap();
    let output = Command::new("ssh-keygen")
        .args(["-l", "-f"])
        .arg(&public_file)
        .output()
        .expect("ssh-keygen available");
    assert!(output.status.success(), "ssh-keygen -l succeeds");
    let listing = String::from_utf8_lossy(&output.stdout);
    let listed = listing
        .split_whitespace()
        .find(|field| field.starts_with("SHA256:"))
        .expect("listing carries a SHA256 fingerprint")
        .to_owned();
    assert_eq!(
        recipient.fingerprints,
        vec![listed],
        "fingerprint equals ssh-keygen -l output"
    );
}

#[test]
fn passphrase_protected_key_requires_and_accepts_passphrase() {
    let protected = generate_key("ed25519", PASSPHRASE);
    let recipient = recipient_for(&protected.public_line);
    let armor = encrypt(&recipient, "locked text").expect("encrypt");
    assert_eq!(
        decrypt(&armor, key_path(&protected), None),
        Err(DecryptError::PassphraseRequired),
        "encrypted key without passphrase asks for one"
    );
    assert_eq!(
        decrypt(&armor, key_path(&protected), Some("wrong")),
        Err(DecryptError::WrongPassphrase),
        "wrong passphrase is actionable"
    );
    assert_eq!(
        decrypt(&armor, key_path(&protected), Some(PASSPHRASE)).expect("correct passphrase"),
        "locked text",
        "passphrase-protected key decrypts"
    );

    let plain = generate_key("ed25519", "");
    let plain_recipient = recipient_for(&plain.public_line);
    let plain_armor = encrypt(&plain_recipient, "open text").expect("encrypt");
    assert_eq!(
        decrypt(&plain_armor, key_path(&plain), Some("ignored")).expect("unencrypted key"),
        "open text",
        "passphrase is ignored for unencrypted keys"
    );

    let other_protected = generate_key("ed25519", "other horse");
    assert_eq!(
        decrypt(
            &plain_armor,
            key_path(&other_protected),
            Some("other horse")
        ),
        Err(DecryptError::Failed(
            "This SSH key doesn't match the encrypted text; choose the key it was encrypted to"
        )),
        "correct passphrase for a nonmatching encrypted key is not a wrong passphrase"
    );
}

#[test]
fn spaced_passphrase_workflow() {
    let spaced = "  spaced horse  ";
    let protected = generate_key("ed25519", spaced);
    let path = key_path(&protected);
    let armor = encrypt(&recipient_for(&protected.public_line), "locked text").expect("encrypt");
    assert_eq!(
        passphrase_record(path, "wrong"),
        Err("That passphrase doesn't unlock this SSH key"),
        "wrong on save"
    );
    let record = passphrase_record(path, spaced).expect("register");
    let (digest, rest) = record.split_once('\n').expect("digest line");
    let expected = format!(
        "{:x}",
        Sha256::digest(fs::read(&protected.private).unwrap())
    );
    assert_eq!(digest, expected, "digest binds key bytes");
    assert_eq!(rest, spaced, "passphrase preserved exactly");
    let private_text = fs::read_to_string(&protected.private).unwrap();
    assert!(
        !record.contains("PRIVATE KEY") && !record.contains(&private_text),
        "no key material in record"
    );
    let fake = FakeKeys::new(Some(record.clone()));
    assert_eq!(
        decrypt_with_keys(&armor, path, None, &fake),
        Ok("locked text".to_string()),
        "stored record decrypts"
    );
    assert_eq!(fake.calls(), 1, "vault consulted once");
    let stored_wrong = FakeKeys::new(Some(Zeroizing::new(format!("{digest}\nwrong"))));
    assert_eq!(
        decrypt_with_keys(&armor, path, None, &stored_wrong),
        Err(DecryptError::PassphraseRequired),
        "stored wrong passphrase falls back"
    );
    assert_eq!(stored_wrong.calls(), 1, "vault consulted once");
    assert_eq!(
        decrypt_with_keys(&armor, path, Some(spaced), &fake),
        Ok("locked text".to_string()),
        "typed overrides stored"
    );
    assert_eq!(
        decrypt_with_keys(&armor, path, Some("wrong"), &fake),
        Err(DecryptError::WrongPassphrase),
        "wrong typed passphrase"
    );
    assert_eq!(fake.calls(), 1, "typed attempts skip vault");
}

#[test]
fn passphrase_record_rejects_unencrypted_key() {
    let plain = generate_key("ed25519", "");
    assert_eq!(
        passphrase_record(key_path(&plain), "anything"),
        Err("That SSH key isn't encrypted"),
        "unencrypted key rejected"
    );
}

#[test]
fn replaced_key_at_same_path_invalidates_stored_record() {
    let first = generate_key("ed25519", PASSPHRASE);
    let record = passphrase_record(key_path(&first), PASSPHRASE).expect("register");
    let second = generate_key("ed25519", PASSPHRASE);
    fs::copy(&second.private, &first.private).expect("replace key at same path");
    let armor = encrypt(&recipient_for(&second.public_line), "replaced text").expect("encrypt");
    let fake = FakeKeys::new(Some(record));
    assert_eq!(
        decrypt_with_keys(&armor, key_path(&first), None, &fake),
        Err(DecryptError::PassphraseRequired),
        "stale record falls back"
    );
    assert_eq!(fake.calls(), 1, "vault consulted once");
    let unavailable = FakeKeys::new(None);
    assert_eq!(
        decrypt_with_keys(&armor, key_path(&first), None, &unavailable),
        Err(DecryptError::PassphraseRequired),
        "unavailable record falls back"
    );
    assert_eq!(unavailable.calls(), 1, "vault consulted once");
    assert_eq!(
        decrypt_with_keys(&armor, key_path(&first), Some(PASSPHRASE), &fake),
        Ok("replaced text".to_string()),
        "typed overrides stale record"
    );
    assert_eq!(fake.calls(), 1, "typed attempt skips vault");
}

#[test]
fn no_vault_calls_for_unencrypted_or_malformed() {
    let plain = generate_key("ed25519", "");
    let fake = FakeKeys::new(Some(Zeroizing::new("garbage".to_string())));
    let armor = encrypt(&recipient_for(&plain.public_line), "open text").expect("encrypt");
    assert_eq!(
        decrypt_with_keys(&armor, key_path(&plain), None, &fake),
        Ok("open text".to_string()),
        "unencrypted skips vault"
    );
    assert_eq!(
        decrypt_with_keys("hello", key_path(&plain), None, &fake),
        Err(DecryptError::Failed(
            "That doesn't look like age-encrypted text"
        )),
        "malformed skips vault"
    );
    assert_eq!(fake.calls(), 0, "vault never consulted");
}

#[tear_pbt::test]
fn record_passphrase_preserves_exact_passphrase_and_rejects_other_digests() {
    property(
        gens::tuple((
            gens::vec(gens::constant_from(['0', 'a', 'f', '-']), 0..=8),
            gens::string().max_len(12),
        )),
        |_, (digest_chars, passphrase)| {
            let digest: String = digest_chars.into_iter().collect();
            let record = format!("{digest}\n{passphrase}");
            assert_eq!(
                record_passphrase(&record, &digest),
                Some(passphrase.as_str()),
                "matching digest preserves the exact passphrase"
            );
            assert_eq!(
                record_passphrase(&record, &format!("{digest}x")),
                None,
                "other digest rejected"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn unusable_stored_records_fall_back_to_prompting() {
    let protected = generate_key("ed25519", PASSPHRASE);
    let armor = encrypt(&recipient_for(&protected.public_line), "locked text").expect("encrypt");
    property(
        gens::tuple((
            gens::vec(gens::constant_from(['a', 'b', '\n', ' ']), 0..=8),
            gens::u8_range(0..=2),
        )),
        |_, (chars, variant)| {
            let head: String = chars.into_iter().collect();
            let record = match variant {
                0 => head.clone(),
                1 => format!("{head}\n{PASSPHRASE}"),
                _ => format!("{:0>64}\n{PASSPHRASE}", head.len()),
            };
            let fake = FakeKeys::new(Some(Zeroizing::new(record)));
            assert_eq!(
                decrypt_with_keys(&armor, key_path(&protected), None, &fake),
                Err(DecryptError::PassphraseRequired),
                "unusable stored record falls back to prompting"
            );
            assert_eq!(fake.calls(), 1, "stored record consulted once per attempt");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn malformed_armor_fails_before_key_access_for_generated_text() {
    let dir = temp_dir();
    let missing = dir.path().join("id_test");
    let missing = missing.to_str().expect("temp path is UTF-8");
    property(
        gens::tuple((gens::string().max_len(24), gens::u8_range(0..=2))),
        |_, (tail, variant)| {
            let malformed = match variant {
                0 => format!("not age armor: {tail}"),
                1 => format!("-----BEGIN AGE ENCRYPTED FILE-----\n{tail}"),
                _ => format!("\n {tail} \n"),
            };
            assert_eq!(
                decrypt(&malformed, missing, None),
                Err(DecryptError::Failed(
                    "That doesn't look like age-encrypted text"
                )),
                "malformed armor reported before nonexistent key"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn wrong_key_malformed_armor_and_bad_paths_fail_safely() {
    let key = generate_key("ed25519", "");
    let other = generate_key("ed25519", "");
    let armor = encrypt(&recipient_for(&key.public_line), "hello").expect("encrypt");
    assert_eq!(
        decrypt(&armor, key_path(&other), None),
        Err(DecryptError::Failed(
            "This SSH key doesn't match the encrypted text; choose the key it was encrypted to"
        )),
        "wrong key reported"
    );
    for malformed in [
        "hello",
        "-----BEGIN AGE ENCRYPTED FILE-----\nnot base64!!!\n-----END AGE ENCRYPTED FILE-----",
        "",
    ] {
        assert_eq!(
            decrypt(malformed, key_path(&key), None),
            Err(DecryptError::Failed(
                "That doesn't look like age-encrypted text"
            )),
            "malformed armor reported for {malformed:?}"
        );
    }
    let missing = key._dir.path().join("does-not-exist");
    assert_eq!(
        decrypt(&armor, missing.to_str().unwrap(), None),
        Err(DecryptError::Failed(
            "SSH key file not found; check the path and try again"
        )),
        "missing key file reported"
    );
    assert_eq!(
        decrypt(&armor, key._dir.path().to_str().unwrap(), None),
        Err(DecryptError::Failed("That SSH key path isn't a file")),
        "directory as key path reported"
    );
    assert_eq!(
        decrypt("hello", "", None),
        Err(DecryptError::Failed(
            "That doesn't look like age-encrypted text"
        )),
        "malformed armor reported before empty key path"
    );
    assert_eq!(
        decrypt(&armor, "", None),
        Err(DecryptError::Failed("Choose an SSH key file")),
        "empty key path reported"
    );
}

#[test]
fn decrypted_text_is_capped_at_one_mib() {
    let key = generate_key("ed25519", "");
    let recipient = recipient_for(&key.public_line);
    let at_cap = "a".repeat(MAX_PLAINTEXT_BYTES);
    let armor = encrypt(&recipient, &at_cap).expect("encrypt at cap");
    assert_eq!(
        decrypt(&armor, key_path(&key), None)
            .expect("at cap decrypts")
            .len(),
        MAX_PLAINTEXT_BYTES,
        "exactly 1 MiB decrypts"
    );
    let over_cap = "a".repeat(MAX_PLAINTEXT_BYTES + 1);
    let armor = encrypt(&recipient, &over_cap).expect("encrypt over cap");
    assert_eq!(
        decrypt(&armor, key_path(&key), None),
        Err(DecryptError::Failed("Decrypted text is larger than 1 MiB")),
        "over 1 MiB refused"
    );
}

#[test]
fn tilde_expansion_examples() {
    let home = Path::new("/home/tester");
    assert_eq!(
        expand_tilde("~/id_ed25519", Some(home)),
        Ok(PathBuf::from("/home/tester/id_ed25519")),
        "~/ expanding under the given home"
    );
    assert_eq!(
        expand_tilde("~", Some(home)),
        Ok(PathBuf::from("/home/tester")),
        "bare ~ is the home directory"
    );
    assert_eq!(
        expand_tilde("/abs/key", Some(home)),
        Ok(PathBuf::from("/abs/key")),
        "absolute path unchanged"
    );
    assert_eq!(
        expand_tilde("relative/key", Some(home)),
        Ok(PathBuf::from("relative/key")),
        "relative path unchanged"
    );
    assert_eq!(
        expand_tilde("~other/key", Some(home)),
        Err("Paths like ~user aren't supported; use ~/... or a full path"),
        "~user rejected"
    );
    assert_eq!(
        expand_tilde("", Some(home)),
        Err("Choose an SSH key file"),
        "empty path rejected"
    );
    assert_eq!(
        expand_tilde("~/key", None),
        Err("Couldn't find your home directory to expand that path"),
        "missing home reported"
    );
}

#[test]
fn unsupported_and_invalid_lines_are_skipped() {
    let ecdsa = generate_key("ecdsa", "");
    let ed25519 = generate_key("ed25519", "");
    let body = format!(
        "{}\nssh-rsa not-base64!!\n{}\n",
        ecdsa.public_line, ed25519.public_line
    );
    let recipient = recipient_for(&body);
    assert_eq!(
        recipient.keys.len(),
        1,
        "only the supported Ed25519 key kept"
    );
    assert_eq!(
        recipient.fingerprints,
        vec![expected_fingerprint(&ed25519.public_line)],
        "kept fingerprint matches the Ed25519 blob"
    );
    assert_eq!(
        parse_recipient_keys("tester".to_owned(), &ecdsa.public_line).map(|_| ()),
        Err("No supported SSH keys found. Use an RSA or Ed25519 key."),
        "ECDSA-only body has no supported keys"
    );
}

#[test]
fn lookup_rejects_invalid_logins_before_any_request() {
    // Length, hyphen, underscore and second-@ cases are covered by the
    // generated login property; these inputs are not generated there.
    for bad in [
        "".to_owned(),
        "@".to_owned(),
        "a b".to_owned(),
        "../x".to_owned(),
    ] {
        assert_eq!(
            lookup(&bad).map(|_| ()),
            Err("That isn't a valid GitHub username"),
            "invalid login {bad:?} rejected without a request"
        );
    }
}
