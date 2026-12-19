#![cfg(target_os = "linux")]

use super::{
    linux::{install, self_update_root},
    receipt,
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use tear_pbt::prelude::*;

const VERSIONS: [&str; 4] = ["1.0.0", "0.1.0", "1.0.0-dev.9", "1.0.0-dev.10"];

fn record(data: &Path, root: &Path) -> receipt::Receipt {
    fs::write(
        data.join("install.json"),
        serde_json::json!({"schema":1,"method":"script","root":root}).to_string(),
    )
    .unwrap();
    receipt::read(data).unwrap()
}

#[tear_pbt::test]
fn eligible_current() {
    property(
        (
            gens::constant_from(VERSIONS),
            gens::constant_from([
                "app",
                "app/",
                "app/.",
                "app/versions/..",
                "alias",
                "missing/../app",
                "other",
            ]),
            gens::constant_from([
                "current/sigil",
                "current/./sigil",
                "current/../0.0.7/sigil",
                "alias-exe",
                "current/helper",
                "missing",
                "current/sigil/",
            ]),
        ),
        |cx, (v, r, e)| {
            cx.collect(r);
            let temp = tempfile::tempdir().unwrap();
            let data = temp.path();
            let root = data.join("app");
            let dir = root.join("versions").join(v);
            fs::create_dir_all(&dir).unwrap();
            fs::create_dir(data.join("other")).unwrap();
            fs::create_dir(dir.parent().unwrap().join("0.0.7")).unwrap();
            symlink(&root, data.join("alias")).unwrap();
            symlink(&dir, root.join("current")).unwrap();
            let exe = dir.join("sigil");
            fs::write(&exe, v).unwrap();
            symlink(&exe, root.join("alias-exe")).unwrap();
            fs::hard_link(&exe, dir.join("helper")).unwrap();
            fs::hard_link(&exe, dir.join("../0.0.7/sigil")).unwrap();
            let receipt = record(data, &data.join(r));
            let valid_root = !matches!(r, "other" | "missing/../app");
            let expected = valid_root.then(|| root.canonicalize().unwrap());
            assert_eq!(self_update_root(&receipt, &exe), expected);
            let valid_exe = matches!(e, "current/sigil" | "current/./sigil" | "alias-exe");
            assert_eq!(
                self_update_root(&receipt, &root.join(e)),
                if valid_exe { expected } else { None }
            );
        },
    )
    .cover("alias", 2.0)
    .check();
}

#[tear_pbt::test]
fn bundle_paths() {
    property(
        (
            gens::constant_from([
                "Applications",
                "AppTranslocation",
                "AppTranslocation-backup",
            ]),
            gens::constant_from(["Sigil.app", "Sigil.app.bak", "Sigil"]),
            gens::constant_from(["sigil", "helper", "missing", "directory"]),
        ),
        |cx, (parent, name, file)| {
            cx.collect(parent);
            let temp = tempfile::tempdir().unwrap();
            let data = temp.path();
            let app = data.join(parent).join(name);
            let bin = app.join("Contents/MacOS");
            fs::create_dir_all(bin.join("directory")).unwrap();
            fs::write(bin.join("sigil"), "app").unwrap();
            fs::hard_link(bin.join("sigil"), bin.join("helper")).unwrap();
            symlink(&app, data.join("alias.app")).unwrap();
            let receipt = record(data, &data.join("alias.app/Contents/../"));
            let expected = (parent != "AppTranslocation" && name == "Sigil.app" && file == "sigil")
                .then(|| app.canonicalize().unwrap());
            assert_eq!(receipt.bundle(&bin.join(file)), expected);
            let moved = data.join("Moved.app/Contents/MacOS");
            fs::create_dir_all(&moved).unwrap();
            fs::write(moved.join("sigil"), "app").unwrap();
            assert_eq!(receipt.bundle(&moved.join("sigil")), None);
        },
    )
    .example(("AppTranslocation", "Sigil.app", "sigil"))
    .example(("Applications", "Sigil.app", "sigil"))
    .cover("AppTranslocation", 5.0)
    .check();
}

#[tear_pbt::test]
fn invalid_layout() {
    property(
        gens::constant_from([
            "versions/bad/sigil",
            "versions/01.2.3/sigil",
            "versions/1.0.0/helper",
            "other/1.0.0/sigil",
            "versions/1.0.0/sigil",
        ]),
        |cx, path| {
            cx.collect(path);
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let target = root.join(path);
            let dir = target.parent().unwrap();
            fs::create_dir_all(dir).unwrap();
            if path == "versions/1.0.0/sigil" {
                fs::create_dir(&target).unwrap();
            } else {
                fs::write(&target, "binary").unwrap();
            }
            if path.ends_with("helper") {
                symlink(&target, dir.join("sigil")).unwrap();
            }
            symlink(dir, root.join("current")).unwrap();
            assert_eq!(self_update_root(&record(root, root), &target), None);
        },
    )
    .check();
}

fn complete(path: &Path, bytes: &[u8]) {
    let meta = path.metadata().unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.permissions().mode() & 0o777, 0o755);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

fn put(root: &Path, v: &str, bytes: &[u8]) -> PathBuf {
    let stage = root.join(format!("stage-{v}"));
    fs::write(&stage, bytes).unwrap();
    install(&stage, root, &v.parse().unwrap()).unwrap()
}

#[tear_pbt::test]
fn install_history() {
    let action = gens::tuple((
        gens::constant_from([
            "install", "install", "install", "delete", "crash", "dangling", "run",
        ]),
        gens::constant_from(VERSIONS),
    ));
    property(gens::vec(action, 1..=16), |cx, steps| {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let versions = root.join("versions");
        let current = root.join("current");
        let receipt = record(root, root);
        let mut kept = std::collections::BTreeMap::new();
        let mut active = None;
        let mut running = VERSIONS[0];
        // An explicit deletion or broken link can invalidate current until the next install.
        for (i, (action, v)) in steps
            .into_iter()
            .chain([("install", VERSIONS[0])])
            .enumerate()
        {
            cx.collect(action);
            match action {
                "install" => {
                    if kept.contains_key(v) {
                        cx.collect("reinstall");
                    }
                    let bytes = format!("{v}:{i}");
                    let path = put(root, v, bytes.as_bytes());
                    assert_eq!(path, versions.join(v).join("sigil"));
                    kept.retain(|&name, _| Some(name) == active);
                    kept.insert(v, bytes);
                    active = Some(v);
                }
                "delete" => {
                    if kept.remove(v).is_some() {
                        fs::remove_dir_all(versions.join(v)).unwrap();
                    }
                    if active == Some(v) {
                        active = None;
                    }
                }
                "crash" => {
                    fs::write(root.join(format!(".tmp{i}")), b"partial").unwrap();
                    symlink(versions.join(v), root.join(format!("current.tmp{i}"))).unwrap();
                }
                "dangling" => {
                    if current.is_symlink() {
                        fs::remove_file(&current).unwrap();
                    }
                    symlink("versions/missing", &current).unwrap();
                    active = None;
                }
                "run" => running = v,
                _ => unreachable!(),
            }
            if let Some(name) = active {
                assert!(current.is_symlink());
                assert_eq!(
                    current.canonicalize().unwrap(),
                    versions.join(name).canonicalize().unwrap()
                );
                complete(&current.join("sigil"), kept[name].as_bytes());
            } else {
                assert!(!current.exists());
            }
            assert_eq!(
                fs::read_dir(&versions).map_or(0, Iterator::count),
                kept.len()
            );
            for (name, bytes) in &kept {
                complete(&versions.join(name).join("sigil"), bytes.as_bytes());
            }
            let exe = versions.join(running).join("sigil");
            assert_eq!(
                self_update_root(&receipt, &exe),
                (active == Some(running)).then(|| root.canonicalize().unwrap())
            );
        }
    })
    .cover("reinstall", 2.0)
    .cover("crash", 3.0)
    .cover("dangling", 3.0)
    .check();
}

#[tear_pbt::test]
fn concurrent_switch() {
    property(
        (gens::constant_from(VERSIONS), gens::constant_from(VERSIONS)),
        |cx, (a, b)| {
            assume!(a != b);
            cx.collect(a);
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            put(root, "0.0.1", b"old");
            let start = std::sync::Barrier::new(2);
            std::thread::scope(|s| {
                for v in [a, b] {
                    let barrier = &start;
                    s.spawn(move || {
                        barrier.wait();
                        put(root, v, v.as_bytes());
                    });
                }
            });
            let current = root.join("current");
            let winner = current.canonicalize().unwrap();
            let versions = root.join("versions").canonicalize().unwrap();
            assert!([a, b].iter().any(|v| winner == versions.join(v)));
            complete(
                &current.join("sigil"),
                winner.file_name().unwrap().as_encoded_bytes(),
            );
            for v in [a, b] {
                complete(&versions.join(v).join("sigil"), v.as_bytes());
            }
            assert_eq!(fs::read_dir(versions).unwrap().count(), 2);
        },
    )
    .check();
}

// install obtains the protected path from /proc/self/exe. Run a single helper test
// from the real versions tree, without replacing the test runner's executable.
#[test]
fn install_from_running_version() {
    let Some(root) = std::env::var_os("SIGIL_PRUNE_TEST_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let exe = std::env::current_exe().unwrap();
    assert_eq!(exe, root.join("current/sigil").canonicalize().unwrap());
    let mut installs = VERSIONS
        .into_iter()
        .filter(|v| exe.parent().unwrap().file_name().unwrap() != *v);
    let first = installs.next().unwrap();
    let second = installs.next().unwrap();
    put(&root, first, b"first");
    put(&root, second, b"second");
    assert!(exe.is_file(), "pruned the running version");
    complete(&root.join("versions").join(first).join("sigil"), b"first");
    complete(&root.join("current/sigil"), b"second");
    assert_eq!(fs::read_dir(root.join("versions")).unwrap().count(), 3);
}

#[tear_pbt::test]
fn running_survives_switches() {
    property(gens::constant_from(VERSIONS), |cx, v| {
        cx.collect(v);
        let runner = std::env::current_exe().unwrap();
        let temp = tempfile::tempdir_in(runner.parent().unwrap()).unwrap();
        let root = temp.path();
        let dir = root.join("versions").join(v);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("sigil");
        fs::hard_link(&runner, &exe).unwrap();
        symlink(&dir, root.join("current")).unwrap();
        let output = std::process::Command::new(exe)
            .env("SIGIL_PRUNE_TEST_ROOT", root)
            .args([
                "--exact",
                "update::linux_props::install_from_running_version",
            ])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    })
    .check();
}

#[tear_pbt::test]
fn redirected_versions_leave_outside_untouched() {
    property(gens::constant_from(VERSIONS), |cx, v| {
        cx.collect(v);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), root.join("versions")).unwrap();
        let staged = root.join("stage");
        fs::write(&staged, b"update").unwrap();
        assert!(install(&staged, root, &v.parse().unwrap()).is_err());
        assert!(!root.join("current").is_symlink());
        assert_eq!(
            fs::read_dir(outside.path()).unwrap().count(),
            0,
            "created a version outside the install root"
        );
    })
    .check();
}
