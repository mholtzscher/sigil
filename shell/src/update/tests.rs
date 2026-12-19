use super::{
    feed::{self, Channel, Offer, Target},
    stage,
    test_support::{DATA, KEY, linux_tar_gz, manifest, parse, signed_target, signing_key, target},
    verify::{self, VerifyError},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
use semver::Version;
use serde_json::json;
use std::fs;
use tear_pbt::prelude::*;

#[test]
fn rejects_invalid_feeds() {
    let valid = manifest();
    parse(&valid);
    for (path, value) in [
        ("/schema", json!(2)),
        ("/app", json!("other")),
        ("/channel", json!("dev")),
        ("/channel", json!("beta")),
        ("/release/version", json!("bad")),
        ("/release/notes_url", json!("file:///tmp/x")),
        ("/release/notes_url", json!("https://example.com/")),
        (
            "/release/targets/linux-x64/url",
            json!("http://github.com/mholtzscher/sigil/releases/download/v1/file"),
        ),
        (
            "/release/targets/linux-x64/url",
            json!("https://other.com/mholtzscher/sigil/releases/download/v1/file"),
        ),
        (
            "/release/targets/linux-x64/url",
            json!("https://github.com/other/sigil/releases/download/v1/file"),
        ),
        ("/release/targets/linux-x64/size", json!(feed::MAX_SIZE + 1)),
        ("/release/targets/linux-x64/sha256", json!("a".repeat(63))),
        ("/release/targets/linux-x64/sha256", json!("F".repeat(64))),
        ("/release/targets/linux-x64/sha256", json!("x".repeat(64))),
        ("/release/targets/linux-x64/signature", json!("!")),
        (
            "/release/targets/linux-x64/signature",
            json!(STANDARD.encode([0; 63])),
        ),
        (
            "/release/targets/linux-x64/signature",
            json!(STANDARD.encode([0; 64]).trim_end_matches('=')),
        ),
    ] {
        let mut bad = valid.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(
            feed::parse(bad.to_string().as_bytes(), Channel::Stable).is_err(),
            "{bad}"
        );
    }
    for path in [
        "",
        "/release",
        "/release/targets",
        "/release/targets/linux-x64",
    ] {
        let mut bad = valid.clone();
        bad.pointer_mut(path).unwrap()["unknown"] = json!(true);
        assert!(feed::parse(bad.to_string().as_bytes(), Channel::Stable).is_err());
    }
}

#[test]
fn only_newer_versions() {
    let mut f = parse(&manifest());
    for (candidate, running, newer) in [
        ("0.3.0", "0.3.0-dev.5", true),
        ("0.3.0-dev.5", "0.3.0", false),
        ("0.3.0", "0.3.0", false),
        ("0.3.0", "0.4.0", false),
        ("0.3.0+2", "0.3.0+1", false),
    ] {
        f.release.version = candidate.parse().unwrap();
        assert_eq!(
            matches!(
                feed::select(&f, &running.parse().unwrap(), KEY),
                Offer::Newer { .. }
            ),
            newer
        );
    }
}

#[tear_pbt::test]
fn dev_run_numbers_order_numerically() {
    property(
        (gens::u8_range(1..=20), gens::u8_range(1..=20)),
        |_, (a, b)| {
            let mut f = parse(&manifest());
            let dev = |n: u8| Version::parse(&format!("0.3.0-dev.{n}")).unwrap();
            f.release.version = dev(a);
            assert_eq!(
                matches!(feed::select(&f, &dev(b), KEY), Offer::Newer { .. }),
                a > b
            );
        },
    )
    .check();
}

#[test]
fn signed_artifact() {
    let v = Version::new(0, 3, 0);
    let key = signing_key().verifying_key();
    let mut t = signed_target(DATA, KEY, &v);
    let check = |data: &[u8], name: &str, version: &Version, target: &Target| {
        verify::verify_with(&key, data, name, version, target)
    };
    assert_eq!(check(DATA, KEY, &v, &t), Ok(()));
    assert_eq!(check(b"brtifact", KEY, &v, &t), Err(VerifyError::Hash));
    assert_eq!(
        check(DATA, "macos-arm64", &v, &t),
        Err(VerifyError::Signature)
    );
    assert_eq!(
        check(DATA, KEY, &Version::new(0, 3, 1), &t),
        Err(VerifyError::Signature)
    );
    assert_eq!(
        verify::verify_with(
            &SigningKey::from_bytes(&[8; 32]).verifying_key(),
            DATA,
            KEY,
            &v,
            &t
        ),
        Err(VerifyError::Signature)
    );
    if include_bytes!("release-key.bin") == &[0; 32] {
        assert_eq!(
            verify::verify(DATA, KEY, &v, &t),
            Err(VerifyError::NoReleaseKey)
        );
    }
    t.size += 1;
    assert_eq!(check(DATA, KEY, &v, &t), Err(VerifyError::Size));
    t.size -= 1;
    t.sha256 = "0".repeat(64);
    assert_eq!(check(DATA, KEY, &v, &t), Err(VerifyError::Hash));
}

#[test]
fn signed_linux_staging() {
    use std::os::unix::fs::PermissionsExt;
    let cache = tempfile::tempdir().unwrap();
    let updates = cache.path().join("updates");
    let v = Version::new(0, 3, 0);
    let key = signing_key().verifying_key();
    let bytes = linux_tar_gz(DATA);
    let t = signed_target(&bytes, KEY, &v);
    let stage = |target: &Target| {
        stage::stage_with(
            &bytes,
            &v,
            KEY,
            target,
            cache.path(),
            |data, name, version, t| verify::verify_with(&key, data, name, version, t),
        )
    };
    let mut invalid = t.clone();
    invalid.signature = STANDARD.encode([0; 64]);
    let err = stage(&invalid).unwrap_err();
    assert_eq!(
        err.downcast_ref::<VerifyError>(),
        Some(&VerifyError::Signature)
    );
    assert!(!updates.exists() || updates.read_dir().unwrap().next().is_none());
    let first = stage(&t).unwrap();
    assert_eq!(fs::read(&first).unwrap(), DATA);
    assert_eq!(
        first.metadata().unwrap().permissions().mode() & 0o777,
        0o755
    );
    let second = stage(&t).unwrap();
    assert_ne!(first, second);
    assert!(!first.exists());
    assert!(second.is_file());
    assert_eq!(updates.read_dir().unwrap().count(), 1);
}

#[test]
fn openssl_signatures() {
    // Fixed test-only vector from openssl genpkey -algorithm ed25519 and pkeyutl -sign -rawin.
    let decode = |s: &str| -> [u8; 32] { STANDARD.decode(s).unwrap().try_into().unwrap() };
    let seed = decode("VQL1spdW5BmRsnAvoFjroHLxC0UBafNq/uuhDAMQ4Wc=");
    let public = decode("7C5U++kr0Vtk/cGFNDUaya9Dy383ywefXMcx0VWlSzg=");
    let key = ed25519_dalek::VerifyingKey::from_bytes(&public).unwrap();
    assert_eq!(SigningKey::from_bytes(&seed).verifying_key(), key);
    let mut t = target();
    let v = Version::new(0, 3, 0);
    assert_eq!(verify::message(KEY,&v,&t.sha256),b"sigil.update.v1\nlinux-x64\n0.3.0\nc7c5c1d70c5dec4416ab6158afd0b223ef40c29b1dc1f97ed9428b94d4cadb1c\n");
    t.signature =
        "DJFaY2vvyl3PTGA3coXzG/2W5ZeMsI1kO90n5T9vXckvYwypQTDIwz2gZ6Try9Lq9Gqf1DDaFCAT9qmM3aV5CQ=="
            .into();
    verify::verify_with(&key, DATA, KEY, &v, &t).unwrap();
    let mut signature = STANDARD.decode(&t.signature).unwrap();
    signature[0] ^= 1;
    t.signature = STANDARD.encode(signature);
    assert_eq!(
        verify::verify_with(&key, DATA, KEY, &v, &t),
        Err(VerifyError::Signature)
    );
}

#[test]
fn bundle_receipt_requires_exact_executable_and_unique_swap_directory() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().canonicalize().unwrap();
    let app = parent.join("Sigil.app");
    let bin = app.join("Contents/MacOS");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("sigil"), DATA).unwrap();
    fs::write(bin.join("helper"), DATA).unwrap();
    fs::write(
        parent.join("install.json"),
        json!({"schema":1,"method":"script","root":app}).to_string(),
    )
    .unwrap();
    let receipt = super::receipt::read(&parent).unwrap();
    assert_eq!(receipt.bundle(&bin.join("sigil")), Some(app));
    assert_eq!(receipt.bundle(&bin.join("helper")), None);
    let residue = stage::bundle_temp(&parent).unwrap().keep();
    let swap = stage::bundle_temp(&parent).unwrap();
    assert_ne!(swap.path(), residue);
    assert_eq!(swap.path().parent(), Some(parent.as_path()));
    let old = swap.path().join("Sigil.app");
    fs::create_dir(&old).unwrap();
    drop(swap);
    assert!(!old.exists());
    assert!(residue.exists());
}
