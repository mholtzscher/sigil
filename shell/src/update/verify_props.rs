//! Signing protocol interoperability and verifier error precedence.
use super::{
    test_support::{KEY, signed_target, signing_key},
    verify::{VerifyError, message, verify, verify_with},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
use semver::Version;
use tear_pbt::prelude::*;

fn artifacts() -> Gen<(Vec<u8>, &'static str, Version)> {
    gens::tuple((
        gens::vec(gens::u8_range(0..=255), 1..=65),
        gens::constant_from([KEY, "", "\n", "a\n1.0.0", "a\r\nb", "a+b-c", "λ\0"]),
        gens::u8_range(0..=9),
        gens::constant_from(["", "-rc.1", "+001", "-x-y.0+ci.7"]),
    ))
    .map(|(bytes, key, n, suffix)| {
        (
            bytes,
            key,
            Version::parse(&format!("{n}.0.1{suffix}")).unwrap(),
        )
    })
}

#[tear_pbt::test]
fn signed_artifact_verifies() {
    property(artifacts(), |cx, (bytes, key, v)| {
        cx.collect(if key.contains('\n') {
            "multiline"
        } else {
            "single line"
        });
        let t = signed_target(&bytes, key, &v);
        assert_eq!(
            verify_with(&signing_key().verifying_key(), &bytes, key, &v, &t),
            Ok(())
        );
    })
    .cover("multiline", 5.0)
    .check();
}

#[tear_pbt::test]
fn message_preserves_fields() {
    property(artifacts(), |_, (bytes, key, v)| {
        let sha = signed_target(&bytes, key, &v).sha256;
        // Parse from the right: only the target can contain line breaks.
        let raw = String::from_utf8(message(key, &v, &sha)).unwrap();
        let body = raw
            .strip_prefix("sigil.update.v1\n")
            .unwrap()
            .strip_suffix('\n')
            .unwrap();
        let (prefix, digest) = body.rsplit_once('\n').unwrap();
        let (target, version) = prefix.rsplit_once('\n').unwrap();
        assert_eq!(
            (target, Version::parse(version).unwrap(), digest),
            (key, v, sha.as_str())
        );
    })
    .check();
}

#[tear_pbt::test]
fn content_and_size_precede_signature() {
    property(
        (
            artifacts(),
            gens::u8_range(0..=255),
            gens::u8_range(1..=255),
        ),
        |_, ((mut bytes, key, v), index, mask)| {
            let mut t = signed_target(&bytes, key, &v);
            let public = signing_key().verifying_key();
            let i = usize::from(index) % bytes.len();
            bytes[i] ^= mask;
            assert_eq!(
                verify_with(&public, &bytes, key, &v, &t),
                Err(VerifyError::Hash)
            );
            bytes[i] ^= mask;
            for size in [0, t.size - 1, t.size + 1, u64::MAX] {
                t.size = size;
                assert_eq!(
                    verify_with(&public, &bytes, key, &v, &t),
                    Err(VerifyError::Size)
                );
            }
            t.signature.clear();
            bytes[i] ^= mask;
            assert_eq!(
                verify_with(&public, &bytes, key, &v, &t),
                Err(VerifyError::Size)
            );
            t.size = bytes.len() as u64;
            assert_eq!(
                verify_with(&public, &bytes, key, &v, &t),
                Err(VerifyError::Hash)
            );
        },
    )
    .check();
}

#[tear_pbt::test]
fn changed_digest_is_rejected() {
    property(
        (artifacts(), gens::u8_range(0..=63)),
        |_, ((bytes, key, v), i)| {
            let mut t = signed_target(&bytes, key, &v);
            let i = usize::from(i);
            let replacement = if t.sha256.as_bytes()[i] == b'0' {
                "1"
            } else {
                "0"
            };
            t.sha256.replace_range(i..=i, replacement);
            assert_eq!(
                verify_with(&signing_key().verifying_key(), &bytes, key, &v, &t),
                Err(VerifyError::Hash)
            );
        },
    )
    .check();
}

#[tear_pbt::test]
fn signature_binds_release() {
    property(
        (artifacts(), gens::u8_range(0..=5)),
        |cx, ((bytes, key, mut v), field)| {
            let mut t = signed_target(&bytes, key, &v);
            let mut target = key.to_owned();
            let mut data = bytes;
            cx.collect(match field {
                0 => {
                    target.push('\n');
                    "target"
                }
                1 => {
                    v.patch += 1;
                    "patch"
                }
                2 => {
                    v.pre = "rc.2".parse().unwrap();
                    "prerelease"
                }
                3 => {
                    v.build = "002".parse().unwrap();
                    "build"
                }
                4 => {
                    v.major += 1;
                    "major"
                }
                _ => {
                    data[0] ^= 1;
                    t.sha256 = signed_target(&data, key, &v).sha256;
                    "replacement artifact and checksum"
                }
            });
            assert_eq!(
                verify_with(&signing_key().verifying_key(), &data, &target, &v, &t),
                Err(VerifyError::Signature)
            );
        },
    )
    .cover("build", 1.0)
    .cover("prerelease", 1.0)
    .check();
}

#[tear_pbt::test]
fn signature_corruption_and_restoration() {
    property(
        (
            artifacts(),
            gens::vec(
                gens::tuple((gens::u8_range(0..=63), gens::u8_range(1..=255))),
                1..=4,
            ),
        ),
        |_, ((bytes, key, v), edits)| {
            let mut t = signed_target(&bytes, key, &v);
            let original = STANDARD.decode(&t.signature).unwrap();
            let mut raw = original.clone();
            let public = signing_key().verifying_key();
            for (i, mask) in edits.iter().chain(edits.iter().rev()) {
                raw[usize::from(*i)] ^= mask;
                t.signature = STANDARD.encode(&raw);
                let expected = if raw == original {
                    Ok(())
                } else {
                    Err(VerifyError::Signature)
                };
                assert_eq!(verify_with(&public, &bytes, key, &v, &t), expected);
            }
            for invalid in [
                STANDARD.encode(&raw[..63]),
                STANDARD.encode([0; 65]),
                "!".into(),
            ] {
                t.signature = invalid;
                assert_eq!(
                    verify_with(&public, &bytes, key, &v, &t),
                    Err(VerifyError::Signature)
                );
            }
        },
    )
    .check();
}

#[tear_pbt::test]
fn other_key_rejected() {
    property(
        (artifacts(), gens::u8_range(8..=255)),
        |_, ((bytes, key, v), seed)| {
            let t = signed_target(&bytes, key, &v);
            let other = SigningKey::from_bytes(&[seed; 32]).verifying_key();
            assert_eq!(
                verify_with(&other, &bytes, key, &v, &t),
                Err(VerifyError::Signature)
            );
        },
    )
    .check();
}

#[tear_pbt::test]
fn placeholder_fails_closed() {
    if include_bytes!("release-key.bin") != &[0; 32] {
        return;
    }
    property(artifacts(), |_, (bytes, key, v)| {
        let t = signed_target(&bytes, key, &v);
        assert_eq!(verify(&bytes, key, &v, &t), Err(VerifyError::NoReleaseKey));
    })
    .check();
}

#[tear_pbt::test]
fn readable_errors() {
    use VerifyError::*;
    property(gens::u8_range(0..=4), |_, i| {
        let error = &[NoReleaseKey, InvalidKey, Size, Hash, Signature][usize::from(i)];
        let text = error.to_string();
        assert!(text.starts_with(char::is_uppercase));
        assert!(text.split_whitespace().count() >= 3);
        assert!(!text.contains(&format!("{error:?}")));
    })
    .check();
}
