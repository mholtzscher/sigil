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

#[cfg(target_os = "macos")]
#[tear_pbt::test]
fn macos_install_migration() {
    // mode, login, shared(final at SYSTEM), ok, personal-after, shared-after("" = none)
    let cases = [
        ("", "enabled", true, true, "disabled", "enabled"),
        ("", "disabled", true, true, "disabled", ""),
        ("", "requires-approval", true, true, "requires-approval", ""),
        ("occupied", "enabled", false, true, "enabled", ""),
        ("legacy", "enabled", false, true, "enabled", ""),
        ("status-fail", "enabled", false, false, "enabled", ""),
        ("disable-fail", "enabled", false, false, "enabled", ""),
        ("race", "enabled", false, false, "enabled", ""),
        (
            "approval",
            "enabled",
            true,
            true,
            "disabled",
            "requires-approval",
        ),
        (
            "receipt-fail",
            "enabled",
            false,
            false,
            "enabled",
            "disabled",
        ),
        (
            "rollback-approval",
            "enabled",
            false,
            false,
            "requires-approval",
            "disabled",
        ),
        ("regfail", "enabled", false, false, "enabled", "disabled"),
        ("open-fail", "enabled", false, false, "enabled", "disabled"),
    ];
    const HELPER_BIN: &str = r#"#!/bin/sh
case $0 in "$HOME"/Applications/*) s=$LOGIN_DIR/personal;; "$SYSTEM"/*) s=$LOGIN_DIR/shared;; *) exit 99;; esac
[ "$1" = --installer-login ] || exit 99
case $2 in
  status) [ "$MODE" != status-fail ] || exit 1; cat "$s"; exit ;;
  enable)
    case "$MODE:$s" in
      regfail:*/shared) exit 1 ;;
      approval:*/shared|rollback-approval:*/personal) token=requires-approval ;;
      *) token=enabled ;;
    esac ;;
  disable)
    if [ "$MODE" = race ]; then mkdir "$SYSTEM"; echo other > "$SYSTEM/marker"; fi
    token=disabled ;;
  *) exit 2 ;;
esac
echo "$token" > "$s"
[ "$MODE" != disable-fail ] || [ "$2" != disable ] || exit 1
echo "$token"
"#;
    const LEGACY_BIN: &str = "#!/bin/sh\n[ \"$1\" = --installer-login ] && exit 0\nexit 99\n";
    const OLD_BIN: &str = "#!/bin/sh\n: > \"$LOGIN_DIR/old-ran\"\nexit 99\n";
    const SCRIPT: &str = r#"
ditto() {
  if [ "$1" = -x ]; then cp -R "$PAYLOAD_DIR/Sigil.app" "$4"/; else cp -R "$1" "$2"; fi
}
quit_macos_app() { :; }
codesign() { :; }
open() { case "$MODE" in open-fail|rollback-approval) return 1 ;; esac; }
mv() {
  if [ "$MODE" = receipt-fail ] && [ "$2" = "$receipt_file" ]; then return 1; fi
  command mv "$@"
}
plutil() {
  IFS= read -r _l < "$4" || [ -n "$_l" ] || return 1
  _r=${_l#*\"$2\":}; [ "$_r" != "$_l" ] || return 1
  case $_r in ' '*) _r=${_r#?};; esac
  case $_r in \"*) _o=${_r#\"}; _o=${_o%%\"*};; *) _o=${_r%%[,\}]*};; esac
  printf '%s\n' "$_o"
}
tmp=$WORK
version='9.9.9'
install_macos "$SYSTEM"
"#;
    let app = |dir: &Path, id: &str, version: &str, marker: &str, bin: &str| {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(dir.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(dir.join("Contents/Resources")).unwrap();
        let plist = format!(
            "{{\"CFBundleIdentifier\":\"{id}\",\"CFBundleExecutable\":\"sigil\",\"CFBundleShortVersionString\":\"{version}\"}}\n"
        );
        fs::write(dir.join("Contents/Info.plist"), plist).unwrap();
        fs::write(
            dir.join("Contents/Resources/marker.txt"),
            format!("{marker}\n"),
        )
        .unwrap();
        let exe = dir.join("Contents/MacOS/sigil");
        fs::write(&exe, bin).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    };
    fn marker(p: &Path) -> String {
        let s = fs::read_to_string(p.join("Contents/Resources/marker.txt")).unwrap();
        s.trim().to_string()
    }
    fn token(dir: &Path, name: &str) -> String {
        let s = fs::read_to_string(dir.join(name)).unwrap_or_default();
        s.trim().to_string()
    }
    let src = include_str!("../../install.sh");
    let (defs, _) = src.split_once("\nmain() {").expect("main()");
    let c: String = defs
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect();
    assert!(
        !c.replace("$HOME/Applications", "")
            .contains("/Applications")
    );
    let script = defs.to_string() + SCRIPT;
    property(gens::constant_from(cases), |_cx, case| {
        let (mode, login, shared, ok, personal, shared_login) = case;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let home = root.join("home with spaces");
        let user = home.join("Applications/Sigil.app");
        let system = root.join("Applications/Sigil.app");
        let support = home.join("Library/Application Support/sigil");
        let settings = support.join("settings.toml");
        let receipt = support.join("install.json");
        fs::create_dir_all(&support).unwrap();
        fs::write(&settings, b"keep-me\n").unwrap();
        let u = user.display().to_string();
        let receipt_orig = format!("{{\"schema\":1,\"method\":\"script\",\"root\":\"{u}\"}}\n");
        fs::write(&receipt, &receipt_orig).unwrap();
        let logins = root.join("logins");
        fs::create_dir_all(&logins).unwrap();
        fs::write(logins.join("personal"), format!("{login}\n")).unwrap();
        let payload = root.join("payload");
        let bin = if mode == "legacy" {
            LEGACY_BIN
        } else {
            HELPER_BIN
        };
        let id = "com.mholtzscher.sigil";
        app(&payload.join("Sigil.app"), id, "9.9.9", "new", bin);
        app(&user, id, "0.1.0", "old", OLD_BIN);
        fs::create_dir_all(system.parent().unwrap()).unwrap();
        if mode == "occupied" {
            app(&system, "org.example.other", "1.0.0", "foreign", OLD_BIN);
        }
        let work = root.join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("archive"), "x").unwrap();
        let out = Command::new("/bin/sh")
            .args(["-c", &script, "sh"])
            .env_clear()
            .env("HOME", &home)
            .env("SYSTEM", &system)
            .env("MODE", mode)
            .env("PAYLOAD_DIR", &payload)
            .env("LOGIN_DIR", &logins)
            .env("WORK", &work)
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", root)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        let final_app = if shared { &system } else { &user };
        let other = if shared { &user } else { &system };
        assert_eq!(out.status.success(), ok, "{stderr}");
        if mode == "rollback-approval" {
            assert!(stderr.contains("Approve Launch at Login"), "{stderr}");
        }
        if mode == "approval" {
            assert!(String::from_utf8_lossy(&out.stdout).contains("needs approval"));
        }
        assert_eq!(marker(final_app), if ok { "new" } else { "old" });
        if mode == "occupied" {
            assert_eq!(marker(&system), "foreign", "unrelated app untouched");
        } else if mode == "race" {
            assert_eq!(fs::read(system.join("marker")).unwrap(), b"other\n");
        } else {
            assert!(!other.exists(), "no duplicate copy at {}", other.display());
        }
        let receipt_now = fs::read_to_string(&receipt).unwrap();
        if ok {
            let parsed: serde_json::Value = serde_json::from_str(&receipt_now).unwrap();
            assert_eq!(
                parsed,
                serde_json::json!({"schema": 1, "method": "script", "root": final_app})
            );
        } else {
            assert_eq!(receipt_now, receipt_orig, "receipt restored exactly");
        }
        assert_eq!(fs::read(&settings).unwrap(), b"keep-me\n");
        assert_eq!(token(&logins, "personal"), personal, "personal login");
        assert_eq!(token(&logins, "shared"), shared_login, "shared login");
        assert!(!logins.join("old-ran").exists(), "old binary never ran");
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
