use std::{fs, os::unix::fs::symlink, path::Path, process::Command};
use tear_pbt::prelude::*;

#[derive(Clone, Copy, Debug)]
enum App {
    Absent,
    Unavailable,
    Sigil,
    Foreign,
    Link,
}

#[derive(Clone, Copy, Debug)]
enum Receipt {
    Missing,
    Shared,
    Personal,
    Elsewhere,
    Relative,
    Invalid,
    Linked,
}

#[derive(Clone, Copy, Debug)]
enum Destination {
    System,
    User,
    Refuse,
}

fn prepare(path: &Path, app: App) {
    let parent = path.parent().unwrap();
    if matches!(app, App::Unavailable) {
        // A regular file makes the directory unavailable even to root.
        fs::write(parent, "").unwrap();
        return;
    }
    fs::create_dir_all(parent).unwrap();
    match app {
        App::Sigil | App::Foreign => {
            let id = if matches!(app, App::Sigil) {
                "com.mholtzscher.sigil"
            } else {
                "org.example.other"
            };
            fs::create_dir_all(path.join("Contents")).unwrap();
            fs::write(
                path.join("Contents/Info.plist"),
                serde_json::json!({"CFBundleIdentifier": id}).to_string(),
            )
            .unwrap();
        }
        App::Link => symlink("missing.app", path).unwrap(),
        _ => {}
    }
}

// Linux CI has no plutil. These fixtures contain only flat JSON objects.
#[cfg(not(target_os = "macos"))]
const PLUTIL: &str = r#"
plutil() {
  sed -nE "s/.*\"$2\":\"?([^,\"}]+)\"?.*/\1/p" "$4"
}
"#;
#[cfg(target_os = "macos")]
const PLUTIL: &str = "";

#[tear_pbt::test]
fn macos_install_selection() {
    use App::*;
    use Destination::*;
    use Receipt::*;

    let cases = gens::constant_from([
        // Shared app, per-user app, receipt, expected destination.
        (Absent, Absent, Missing, System),
        (Unavailable, Absent, Missing, User),
        (Foreign, Absent, Missing, User),
        (Sigil, Absent, Missing, Refuse),
        (Absent, Sigil, Missing, User),
        (Absent, Absent, Personal, User),
        (Absent, Sigil, Personal, User),
        (Sigil, Absent, Shared, System),
        (Unavailable, Absent, Shared, Refuse),
        (Absent, Absent, Invalid, Refuse),
        (Absent, Absent, Relative, Refuse),
        (Absent, Absent, Elsewhere, Refuse),
        (Absent, Absent, Linked, Refuse),
        (Absent, Link, Personal, Refuse),
        (Sigil, Sigil, Missing, Refuse),
        (Sigil, Absent, Personal, Refuse),
        (Foreign, Absent, Shared, Refuse),
        (Unavailable, Foreign, Missing, Refuse),
    ]);
    let homes = gens::constant_from(["home", "with space", "home.dotted"]);
    let defs = include_str!("../../install.sh")
        .strip_suffix("\nmain\n")
        .unwrap();
    let script = format!("{defs}\n{PLUTIL}\nselect_macos_root \"$1\" \"$2\" \"$3\"");
    property(
        (cases, homes),
        |_cx, ((shared, personal, record, want), home)| {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let system = root.join("Applications/Sigil.app");
            let user = root.join(home).join("Applications/Sigil.app");
            let receipt = root.join("install.json");
            prepare(&system, shared);
            prepare(&user, personal);
            let write = |file: &Path, path: &Path| {
                let data = serde_json::json!({"schema":1, "method":"script", "root":path});
                fs::write(file, data.to_string()).unwrap();
            };
            match record {
                Missing => {}
                Shared => write(&receipt, &system),
                Personal => write(&receipt, &user),
                Elsewhere => write(&receipt, &root.join("Other.app")),
                Relative => write(&receipt, Path::new("Sigil.app")),
                Invalid => fs::write(&receipt, "invalid").unwrap(),
                Linked => {
                    let other = root.join("other.json");
                    write(&other, &user);
                    symlink(other, &receipt).unwrap();
                }
            }
            let out = Command::new("/bin/sh")
                .args(["-c", &script, "sh"])
                .args([&system, &user, &receipt])
                .output()
                .unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            let expected = match want {
                System => system,
                User => user,
                Refuse => {
                    assert!(!out.status.success() && err.contains("Sigil:"), "{out:?}");
                    return;
                }
            };
            assert!(out.status.success(), "{err}");
            assert_eq!(out.stdout, format!("{}\n", expected.display()).as_bytes());
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
