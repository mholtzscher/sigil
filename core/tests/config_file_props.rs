use sigil_core::{
    config_file::{ConfigEditError as Error, edit},
    settings::{SettingValue, set_value},
};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::{fs, path::Path, sync::Barrier, thread};
use tear_pbt::prelude::*;
mod support;
use support::tempdir;
use toml_edit::{DocumentMut, value};

fn unchanged(path: &Path, before: &fs::Metadata, bytes: &str) {
    let after = fs::metadata(path).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), bytes, "original bytes");
    assert_eq!(
        before.modified().unwrap(),
        after.modified().unwrap(),
        "mtime"
    );
    #[cfg(unix)]
    assert_eq!(before.ino(), after.ino(), "inode");
}

#[tear_pbt::test(runs = 40)]
fn edit_preserves_document_and_skips_repeated_writes() {
    let cases = (
        gens::bool(),
        gens::bool(),
        gens::bool(),
        gens::bool(),
        gens::constant_from([0o600u32, 0o640, 0o644, 0o700]),
        gens::constant_from(["", "字", "  # x", "'quoted'"]),
    );
    property(
        cases,
        |cx, (crlf, mixed, terminated, literal, mode, word)| {
            cx.collect(if crlf { "CRLF" } else { "LF" });
            cx.collect(if mixed { "mixed" } else { "uniform" });
            cx.collect(if terminated {
                "terminated"
            } else {
                "unterminated"
            });
            cx.collect(if literal { "literal" } else { "basic" });
            let dir = tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let nl = if crlf { "\r\n" } else { "\n" };
            let quote = if literal { "'''" } else { "\"\"\"" };
            let prefix = "# start\n[plugin]\n  enabled\t=  false  # local\n\n[other]\n# keep\n";
            let msg = format!("msg = {quote}\n{word}\n\n# data\nlast{quote} # tail\n");
            let end = if terminated { "\n" } else { "" };
            let text = format!("{prefix}{msg}n = 0xFF{end}");
            let normalized = text.replace('\n', nl);
            let mut source = normalized.clone();
            if mixed {
                source = source.replacen(
                    &format!("[plugin]{nl}"),
                    if crlf { "[plugin]\n" } else { "[plugin]\r\n" },
                    1,
                );
            }
            fs::write(&path, &source).unwrap();
            #[cfg(unix)]
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            #[cfg(not(unix))]
            let _ = mode;
            let change = |doc: &mut DocumentMut| {
                set_value(
                    doc["plugin"].as_table_like_mut().unwrap(),
                    "enabled",
                    &SettingValue::Bool(true),
                );
                Ok(())
            };
            edit(&path, change).unwrap();
            let expected = normalized.replacen("false", "true", 1);
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                expected,
                "only edited value and mixed endings change"
            );
            let before = fs::metadata(&path).unwrap();
            #[cfg(unix)]
            assert_eq!(before.mode() & 0o777, mode, "permission bits");
            edit(&path, change).unwrap();
            unchanged(&path, &before, &expected);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn rejected_edits_never_commit() {
    property(
        (
            gens::constant_from(["parse", "cancel", "invalid output", "io"]),
            gens::u8_range(0..=9),
        ),
        |cx, (case, n)| {
            cx.collect(case);
            let dir = tempdir().unwrap();
            let path = dir.path().join("config.toml");
            if case == "io" {
                assert!(
                    matches!(
                        edit(dir.path(), |_| panic!("directory read")),
                        Err(Error::Io(_))
                    ),
                    "io error"
                );
                return;
            }
            let source = format!(
                "n = {n}\nsecret = 'private-canary'{}",
                if case == "parse" { " [" } else { "" }
            );
            fs::write(&path, &source).unwrap();
            let before = fs::metadata(&path).unwrap();
            let error = edit(&path, |doc| {
                assert_ne!(case, "parse", "bad source must skip closure");
                doc["n"] = value(10);
                if case == "cancel" {
                    return Err("cancelled".into());
                }
                doc.set_trailing("\nsecret = 'private-canary'\n");
                Ok(())
            })
            .unwrap_err();
            assert!(
                !error.to_string().contains("private-canary"),
                "redacted parse error"
            );
            match case {
                "parse" => assert!(matches!(error, Error::Parse), "source"),
                "cancel" => assert!(
                    matches!(error,Error::Edit(ref e) if e=="cancelled"),
                    "closure"
                ),
                _ => assert!(matches!(error, Error::InvalidOutput), "reparse"),
            }
            unchanged(&path, &before, &source);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "cleanup");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn concurrent_external_change_wins() {
    property(
        (
            gens::constant_from(["create", "replace", "delete"]),
            gens::bool(),
            gens::u8_range(0..=8),
        ),
        |cx, (case, mutate, n)| {
            cx.collect(case);
            cx.collect(if mutate {
                "modified"
            } else {
                "no closure change"
            });
            let dir = tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let external = format!("n = {}\n", n + 1);
            if case != "create" {
                fs::write(&path, format!("n = {n}\n")).unwrap();
            }
            let error = edit(&path, |doc| {
                if mutate {
                    doc["n"] = value(10);
                }
                if case == "delete" {
                    fs::remove_file(&path).unwrap();
                } else {
                    fs::write(&path, &external).unwrap();
                }
                Ok(())
            })
            .unwrap_err();
            assert!(matches!(error, Error::Changed), "detect stale source");
            assert_eq!(
                error.to_string(),
                "config.toml changed on disk — try again",
                "neutral error"
            );
            if case == "delete" {
                assert!(!path.exists(), "no resurrection");
            } else {
                assert_eq!(
                    fs::read_to_string(&path).unwrap(),
                    external,
                    "external bytes"
                );
            }
            assert_eq!(
                fs::read_dir(dir.path()).unwrap().count(),
                usize::from(case != "delete"),
                "cleanup"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 20)]
fn serialized_edits_observe_all_prior_commits() {
    property(
        (gens::usize_range(2..=5), gens::bool()),
        |cx, (count, missing)| {
            cx.collect(if missing { "create" } else { "existing" });
            cx.collect(format!("{count} threads"));
            let dir = tempdir().unwrap();
            let path = dir.path().join("nested/config.toml");
            if !missing {
                fs::create_dir(path.parent().unwrap()).unwrap();
                fs::write(&path, "# existing\n").unwrap();
            }
            let gate = Barrier::new(count);
            thread::scope(|scope| {
                for i in 0..count {
                    let (gate, path) = (&gate, &path);
                    scope.spawn(move || {
                        gate.wait();
                        edit(path, |doc| {
                            let seen = doc.as_table().len();
                            thread::yield_now();
                            doc[&format!("writer{i}")] = value(seen as i64);
                            Ok(())
                        })
                        .unwrap();
                    });
                }
            });
            let bytes = fs::read_to_string(&path).unwrap();
            assert!(bytes.ends_with('\n'), "newline");
            let doc = bytes.parse::<DocumentMut>().unwrap();
            let mut seen: Vec<_> = (0..count)
                .map(|i| doc[&format!("writer{i}")].as_integer().unwrap())
                .collect();
            seen.sort_unstable();
            assert_eq!(
                seen,
                (0..count as i64).collect::<Vec<_>>(),
                "each writer saw a different committed prefix"
            );
            #[cfg(unix)]
            if missing {
                assert_eq!(
                    fs::metadata(&path).unwrap().mode() & 0o777,
                    0o600,
                    "private creation"
                );
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
