//! Tear properties for `stage_with` (spec A4, A5): what a signed Linux archive
//! must look like to be staged, and what staging may touch on disk. Every
//! archive is signed with the test key, so verification passes unless a case
//! breaks it on purpose.
#![cfg(target_os = "linux")]
use super::{
    UpdateError,
    feed::Target,
    stage,
    test_support::{KEY, linux_tar_gz, signed_target, signing_key},
    verify::{self, VerifyError},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use semver::Version;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};
use tear_pbt::prelude::*;

fn version() -> Version {
    Version::new(1, 2, 3)
}

/// Stage `bytes` with the test verifying key against `target`.
fn stage_signed(cache: &Path, bytes: &[u8], target: &Target) -> Result<PathBuf, UpdateError> {
    let key = signing_key().verifying_key();
    stage::stage_with(bytes, &version(), KEY, target, cache, |d, k, v, t| {
        verify::verify_with(&key, d, k, v, t)
    })
}

fn stage(cache: &Path, bytes: &[u8]) -> Result<PathBuf, UpdateError> {
    stage_signed(cache, bytes, &signed_target(bytes, KEY, &version()))
}

/// The staged file is `<cache>/updates/<dir>/sigil`, a regular 0755 file
/// holding `data`, and its directory is the only entry left in updates/.
fn check_staged(cache: &Path, path: &Path, data: &[u8]) {
    let updates = cache.join("updates");
    assert_eq!(path.parent().unwrap().parent(), Some(updates.as_path()));
    assert_eq!(path.file_name().unwrap(), "sigil");
    let meta = path.symlink_metadata().unwrap();
    assert!(meta.is_file(), "staged sigil is not a regular file");
    assert_eq!(meta.permissions().mode() & 0o7777, 0o755, "mode");
    assert_eq!(fs::read(path).unwrap(), data, "staged bytes");
    let entries: Vec<_> = updates
        .read_dir()
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(
        entries,
        [path.parent().unwrap()],
        "stale entries in updates/"
    );
}

/// Path -> (mode, size, contents or link target). Never follows links.
type Tree = BTreeMap<PathBuf, (u32, u64, Vec<u8>)>;

fn tree(root: &Path) -> Tree {
    let mut result = Tree::new();
    for entry in root.read_dir().unwrap() {
        let p = entry.unwrap().path();
        let m = p.symlink_metadata().unwrap();
        let bytes = if m.is_dir() {
            result.extend(tree(&p));
            Vec::new()
        } else if m.is_symlink() {
            fs::read_link(&p)
                .unwrap()
                .into_os_string()
                .into_encoded_bytes()
        } else {
            fs::read(&p).unwrap()
        };
        result.insert(p, (m.permissions().mode(), m.len(), bytes));
    }
    result
}

/// Everything under `root` except `<root>/cache/updates/**`.
fn outside(root: &Path) -> Tree {
    let mut all = tree(root);
    all.retain(|p, _| !p.starts_with(root.join("cache/updates")));
    all
}

/// `<root>/cache/{keep, sibling/sigil}` and `<root>/elsewhere/secret`.
fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path().join("cache");
    fs::create_dir_all(cache.join("sibling")).unwrap();
    fs::write(cache.join("sibling/sigil"), b"mine").unwrap();
    fs::write(cache.join("keep"), b"keep").unwrap();
    fs::create_dir(root.path().join("elsewhere")).unwrap();
    fs::write(root.path().join("elsewhere/secret"), b"secret").unwrap();
    root
}

fn run(dir: &Path, cmd: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new(cmd)
        .current_dir(dir)
        .env_remove("TAR_OPTIONS")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// A gzip'd archive in a layout staging must refuse, built with the tar CLI in
/// its own tempdir. With `outside`, links and renamed entries point at
/// `escape`, an absolute path in the staging test's tempdir.
fn bad_archive(kind: &str, data: &[u8], outside: bool, escape: &Path) -> Vec<u8> {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let escape = escape.to_str().unwrap();
    fs::write(dir.join("sigil"), data).unwrap();
    let tar = |args: &[&str]| run(dir, "tar", args);
    let rename = |to: &str| format!("s|^sigil$|{to}|");
    match kind {
        "extra" => {
            fs::write(dir.join("other"), data).unwrap();
            tar(&["-czf", "-", "sigil", "other"])
        }
        "duplicate" => tar(&["-czf", "-", "sigil", "sigil"]),
        "subdir" => {
            fs::create_dir(dir.join("sub")).unwrap();
            tar(&["-czf", "-", "sigil", "sub"])
        }
        "dir-sigil" => {
            fs::remove_file(dir.join("sigil")).unwrap();
            fs::create_dir(dir.join("sigil")).unwrap();
            tar(&["-czf", "-", "sigil"])
        }
        "symlink" => {
            fs::rename(dir.join("sigil"), dir.join("other")).unwrap();
            symlink(if outside { escape } else { "other" }, dir.join("sigil")).unwrap();
            tar(&["-czf", "-", "sigil"])
        }
        "hardlink" => {
            // Archive `a` and its hard link `sigil`, then delete `a`, leaving
            // a lone hard-link entry whose target is `a` or the escape path.
            fs::rename(dir.join("sigil"), dir.join("a")).unwrap();
            fs::hard_link(dir.join("a"), dir.join("sigil")).unwrap();
            let name = if outside { escape } else { "a" };
            let t = format!("s|^a$|{name}|");
            tar(&["-cPf", "x.tar", "--transform", &t, "a", "sigil"]);
            tar(&["--delete", "-Pf", "x.tar", name]);
            run(dir, "gzip", &["-nc", "x.tar"])
        }
        "dot" => tar(&["-czf", "-", "./sigil"]),
        "absolute" => tar(&["-czPf", "-", "--transform", &rename(escape), "sigil"]),
        "parent" => {
            let to = if outside {
                "../../elsewhere/secret"
            } else {
                "../sigil"
            };
            tar(&["-czPf", "-", "--transform", &rename(to), "sigil"])
        }
        "empty" => tar(&["-czf", "-", "-T", "/dev/null"]),
        "truncated" => {
            let mut b = tar(&["-czf", "-", "sigil"]);
            b.truncate(b.len() - 1 - data.len() % 8);
            b
        }
        _ => unreachable!(),
    }
}

const BAD: [&str; 11] = [
    "extra",
    "duplicate",
    "subdir",
    "dir-sigil",
    "symlink",
    "hardlink",
    "dot",
    "absolute",
    "parent",
    "empty",
    "truncated",
];

// 1. A signed archive holding one regular `sigil` stages exactly its bytes.
#[tear_pbt::test]
fn signed_sigil_stages_exact_bytes() {
    property(gens::bytes_len(0..=300), |_, data| {
        let root = fixture();
        let cache = root.path().join("cache");
        let before = outside(root.path());
        let path = stage(&cache, &linux_tar_gz(&data)).unwrap();
        check_staged(&cache, &path, &data);
        assert_eq!(outside(root.path()), before, "touched outside updates/");
    })
    .runs(40)
    .example(vec![])
    .example(vec![0xff; 300])
    .check();
}

// 2. Any other layout is rejected, and a rejection changes nothing on disk:
//    the earlier staged update and everything outside updates/ stay as they were.
#[tear_pbt::test]
fn wrong_layout_is_rejected_without_changes() {
    property(
        (
            gens::constant_from(BAD),
            gens::bool(),
            gens::bytes_len(0..=32),
        ),
        |cx, (kind, outside, data)| {
            cx.collect(kind);
            let root = fixture();
            let cache = root.path().join("cache");
            let previous = stage(&cache, &linux_tar_gz(b"previous")).unwrap();
            let escape = root.path().join("elsewhere/secret");
            let bytes = bad_archive(kind, &data, outside, &escape);
            let before = tree(root.path());
            let result = stage(&cache, &bytes);
            assert!(result.is_err(), "{kind} staged at {result:?}");
            assert_eq!(tree(root.path()), before, "{kind} changed the disk");
            check_staged(&cache, &previous, b"previous");
        },
    )
    .runs(44)
    .total_generation_timeout_ms(Some(90_000))
    .example(("symlink", true, b"x".to_vec()))
    .example(("hardlink", true, b"x".to_vec()))
    .example(("absolute", true, b"x".to_vec()))
    .example(("parent", true, b"x".to_vec()))
    .cover("hardlink", 3.0)
    .cover("symlink", 3.0)
    .check();
}

// 3. Size, checksum and signature mismatches fail in verification, before
//    any directory is created.
#[tear_pbt::test]
fn verification_failure_writes_nothing() {
    property(
        (
            gens::constant_from([
                "size",
                "flip",
                "sha",
                "other-key",
                "other-version",
                "other-target",
            ]),
            gens::bytes_len(1..=32),
            gens::u8_range(0..=255),
        ),
        |cx, (kind, data, at)| {
            cx.collect(kind);
            let root = fixture();
            let cache = root.path().join("cache");
            let mut bytes = linux_tar_gz(&data);
            let good = signed_target(&bytes, KEY, &version());
            let resign = |key: &SigningKey, target_key: &str, v: &Version| Target {
                signature: STANDARD.encode(
                    key.sign(&verify::message(target_key, v, &good.sha256))
                        .to_bytes(),
                ),
                ..good.clone()
            };
            let (target, want) = match kind {
                "size" => {
                    let size = good.size + 1 + u64::from(at % 3);
                    (
                        Target {
                            size,
                            ..good.clone()
                        },
                        VerifyError::Size,
                    )
                }
                "flip" => {
                    let i = usize::from(at) % bytes.len();
                    bytes[i] ^= 1 << (at % 8);
                    (good.clone(), VerifyError::Hash)
                }
                "sha" => {
                    let other = signed_target(&[at], KEY, &version()).sha256;
                    (
                        Target {
                            sha256: other,
                            ..good.clone()
                        },
                        VerifyError::Hash,
                    )
                }
                "other-key" => {
                    let key = SigningKey::from_bytes(&[(at ^ 7) | 8; 32]);
                    (resign(&key, KEY, &version()), VerifyError::Signature)
                }
                "other-version" => {
                    let v = Version::new(1, 2, 4 + u64::from(at));
                    (resign(&signing_key(), KEY, &v), VerifyError::Signature)
                }
                _ => {
                    let t = resign(&signing_key(), "macos-arm64", &version());
                    (t, VerifyError::Signature)
                }
            };
            let before = tree(root.path());
            let error = stage_signed(&cache, &bytes, &target).unwrap_err();
            assert_eq!(
                error.downcast_ref::<VerifyError>(),
                Some(&want),
                "{kind}: {error}"
            );
            assert_eq!(tree(root.path()), before, "{kind} changed the disk");
        },
    )
    .runs(60)
    .check();
}

// 4. Successive stages get distinct directories, each one prunes everything
//    else in updates/, and links or files there are removed, never followed.
#[tear_pbt::test]
fn repeated_stages_prune_without_following_links() {
    property(gens::vec(gens::bytes_len(0..=16), 2..=4), |_, contents| {
        let root = fixture();
        let cache = root.path().join("cache");
        let updates = cache.join("updates");
        let secret = root.path().join("elsewhere/secret");
        let before = outside(root.path());
        let mut seen = HashSet::new();
        for (i, data) in contents.iter().enumerate() {
            if i > 0 {
                // Leftovers in updates/ that point out of it.
                symlink(cache.join("sibling"), updates.join(format!("dir-link-{i}"))).unwrap();
                symlink(&secret, updates.join(format!("file-link-{i}"))).unwrap();
                fs::write(updates.join(format!("loose-{i}")), b"loose").unwrap();
                let partial = updates.join(format!("partial-{i}"));
                fs::create_dir(&partial).unwrap();
                symlink(cache.join("sibling"), partial.join("link")).unwrap();
                symlink(cache.join("keep"), partial.join("sigil")).unwrap();
            }
            let path = stage(&cache, &linux_tar_gz(data)).unwrap();
            assert!(seen.insert(path.clone()), "staging reused {path:?}");
            check_staged(&cache, &path, data);
            assert_eq!(outside(root.path()), before, "touched outside updates/");
        }
    })
    .runs(30)
    .check();
}

// 4b. A symlinked `<cache>/updates` must not let staging or cleanup act on
//     the directory it points to, outside the cache.
#[tear_pbt::test]
fn symlinked_updates_dir_is_not_followed() {
    property(gens::bool(), |_, relative| {
        let root = fixture();
        let cache = root.path().join("cache");
        let link = if relative {
            PathBuf::from("../elsewhere")
        } else {
            root.path().join("elsewhere")
        };
        symlink(link, cache.join("updates")).unwrap();
        let before = tree(root.path());
        let result = stage(&cache, &linux_tar_gz(b"new"));
        assert!(result.is_err());
        assert_eq!(
            tree(root.path()),
            before,
            "wrote through the symlink: {result:?}"
        );
    })
    .check();
}

// 5. Two concurrent stages each return a result or a clean error; at least
//    one succeeds, and exactly one staged directory survives with its own bytes.
#[tear_pbt::test]
fn concurrent_stages_leave_one_intact_result() {
    property(gens::bytes_len(0..=32), |_, mut other| {
        let root = fixture();
        let before = outside(root.path());
        let cache = root.path().join("cache");
        other.push(1);
        let data = [vec![0u8], other];
        let archives = [linux_tar_gz(&data[0]), linux_tar_gz(&data[1])];
        let gate = std::sync::Barrier::new(2);
        let go = |bytes: &[u8]| {
            gate.wait();
            stage(&cache, bytes).map_err(|e| e.to_string())
        };
        let results = std::thread::scope(|s| {
            let first = s.spawn(|| go(&archives[0]));
            let second = go(&archives[1]);
            [first.join().unwrap(), second]
        });
        assert!(
            results.iter().any(Result::is_ok),
            "both failed: {results:?}"
        );
        if let [Ok(a), Ok(b)] = &results {
            assert_ne!(a, b);
        }
        let live: Vec<_> = results
            .iter()
            .zip(&data)
            .filter_map(|(r, d)| Some((r.as_ref().ok()?, d)))
            .filter(|(p, _)| p.exists())
            .collect();
        assert_eq!(live.len(), 1, "surviving stages: {results:?}");
        check_staged(&cache, live[0].0, live[0].1);
        assert_eq!(outside(root.path()), before);
    })
    .runs(40)
    .check();
}
