use super::{feed::Channel, receipt};
use serde_json::json;
use std::{fs, path::Path};
use tear_pbt::prelude::*;

fn record(root: &str) -> String {
    json!({"schema":1,"method":"script","root":root}).to_string()
}

fn read(dir: &Path, bytes: impl AsRef<[u8]>) -> Option<receipt::Receipt> {
    fs::write(dir.join("install.json"), bytes).unwrap();
    receipt::read(dir)
}

#[tear_pbt::test]
fn absolute_roots_round_trip() {
    property(
        (
            gens::string(),
            gens::constant_from([0, 1, 255, 4096, 65536]),
        ),
        |cx, (name, n)| {
            let dir = tempfile::tempdir().unwrap();
            let root = format!("/{}{}", name.replace('\0', ""), "x".repeat(n));
            if n >= 4096 {
                cx.collect("long");
            }
            let got = read(dir.path(), record(&root)).unwrap();
            assert_eq!(got.root().as_os_str(), root.as_str());
        },
    )
    .cover("long", 5.0)
    .check();
}

#[tear_pbt::test]
fn receipt_replacements() {
    let actions = gens::constant_from([
        "valid",
        "valid",
        "delete",
        "missing",
        "rename",
        "extra",
        "duplicate",
        "schema",
        "method",
        "root",
        "wrong type",
        "truncate",
        "garbage",
        "utf8",
        "huge",
    ]);
    property(
        (
            gens::vec(actions, 2..=10),
            gens::constant_from(["schema", "method", "root"]),
            gens::string(),
        ),
        |cx, (steps, key, name)| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("install.json");
            assert!(receipt::read(dir.path()).is_none());
            for (i, action) in steps.into_iter().enumerate() {
                cx.collect(action);
                let root = format!("/{i}/{}", name.replace('\0', ""));
                let mut obj = json!({"schema":1,"method":"script","root":root});
                let mut raw = record(&root).into_bytes();
                match action {
                    "delete" => {
                        if path.exists() {
                            fs::remove_file(&path).unwrap();
                        }
                    }
                    "truncate" => {
                        raw.truncate(i.min(raw.len()));
                    }
                    "garbage" => raw.extend_from_slice(b" {}"),
                    "utf8" => raw.insert(2, 0xff),
                    "huge" => {
                        raw.resize(1024 * 1024, b' ');
                        raw.push(b'!');
                    }
                    "duplicate" => {
                        let suffix = format!(",\"{key}\":{}}}", obj[key]);
                        raw.pop();
                        raw.extend_from_slice(suffix.as_bytes());
                    }
                    _ => {
                        match action {
                            "valid" => (),
                            "missing" => {
                                obj.as_object_mut().unwrap().remove(key);
                            }
                            "rename" => {
                                obj["other"] = obj.as_object_mut().unwrap().remove(key).unwrap();
                            }
                            "extra" => obj["unknown"] = json!(name),
                            "schema" => obj["schema"] = json!([0, -1, 2, 4294967296_i64][i % 4]),
                            "method" => {
                                obj["method"] = json!(["Script", "script ", "", "manual"][i % 4])
                            }
                            "root" => {
                                obj["root"] = json!(["", "relative", "~/app", "../app"][i % 4])
                            }
                            "wrong type" => obj[key] = json!(false),
                            _ => unreachable!(),
                        }
                        raw = serde_json::to_vec(&obj).unwrap();
                    }
                }
                if action != "delete" {
                    fs::write(&path, raw).unwrap();
                }
                let got = receipt::read(dir.path());
                if action == "valid" {
                    assert_eq!(got.unwrap().root().as_os_str(), root.as_str());
                } else {
                    assert!(got.is_none(), "{action}");
                }
            }
        },
    )
    .cover("valid", 5.0)
    .cover("duplicate", 1.0)
    .check();
}

#[tear_pbt::test]
fn nul_root() {
    property(gens::string(), |_, s| {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path(), record(&format!("/{s}\0"))).is_none());
    })
    .check();
}

#[tear_pbt::test]
fn receipt_requires_object() {
    property(gens::string(), |_, s| {
        let dir = tempfile::tempdir().unwrap();
        let array = json!([1, "script", format!("/{s}")]);
        assert!(read(dir.path(), array.to_string()).is_none());
    })
    .check();
}

fn check_config(text: &str, channel: Channel, check: bool, invalid: bool) {
    use crate::config::Config;
    let base = r#"
hotkey='ctrl+space'
hotkeys.open='ctrl+o'
plugins.clipboard.max_entries=7
plugins.clipboard.ignore_apps=['private']
plugins.scripts.extra_dirs=['/scripts']
plugins.gif.cache_max_mb=33
plugins.emoji.skin_tone='dark'
plugins.future.x=1
"#;
    let other = Config::parse(base);
    assert!(other.errors.is_empty(), "{:?}", other.errors);
    let mut c = Config::parse(&format!("{base}{text}"));
    assert_eq!(
        c.errors.len(),
        usize::from(invalid),
        "{text}: {:?}",
        c.errors
    );
    if invalid {
        assert!(c.errors[0].contains("[updates]"));
    }
    assert_eq!(
        (c.updates.channel, c.updates.check),
        (channel, check),
        "{text}"
    );
    assert_eq!(c.hotkey, other.hotkey);
    assert_eq!(c.hotkeys, other.hotkeys);
    let manifests =
        [sigil_core::Manifest::new("clipboard", "Clipboard")
            .subscribe(sigil_core::Topic::Clipboard)];
    assert!(c.capture_enabled(&manifests));
    let errors = c.errors.len();
    c.validate_plugins(&manifests);
    assert_eq!(&c.errors[errors..], ["Unknown plugin: [plugins.future]"]);
    assert_eq!(c.clipboard.max_age_days, other.clipboard.max_age_days);
    assert_eq!(c.clipboard.max_entries, other.clipboard.max_entries);
    assert_eq!(c.clipboard.ignore_apps, other.clipboard.ignore_apps);
    assert_eq!(
        c.scripts.unwrap().extra_dirs,
        other.scripts.unwrap().extra_dirs
    );
    assert_eq!(c.gif.unwrap().cache_max_mb, other.gif.unwrap().cache_max_mb);
    assert_eq!(
        c.quicklinks.unwrap().links.len(),
        other.quicklinks.unwrap().links.len()
    );
    assert_eq!(
        std::mem::discriminant(&c.emoji.unwrap().skin_tone),
        std::mem::discriminant(&other.emoji.unwrap().skin_tone)
    );
}

fn table(dotted: bool, entries: &[String]) -> String {
    let mut text = if dotted {
        String::new()
    } else {
        "[updates]\n".into()
    };
    for entry in entries {
        if dotted {
            text.push_str("updates.");
        }
        text.push_str(entry);
        text.push('\n');
    }
    text
}

#[tear_pbt::test]
fn valid_updates() {
    property(
        (
            gens::constant_from([None, Some("stable"), Some("dev")]),
            gens::constant_from([None, Some(true), Some(false)]),
            gens::constant_from([true, false]),
        ),
        |cx, (channel, check, dotted)| {
            let mut fields = vec![];
            if let Some(name) = channel {
                fields.push(format!("channel='{name}'"));
            }
            if let Some(flag) = check {
                fields.push(format!("check={flag}"));
            }
            cx.collect(if dotted { "dotted" } else { "table" });
            check_config(
                &table(dotted, &fields),
                if channel == Some("dev") {
                    Channel::Dev
                } else {
                    Channel::Stable
                },
                check.unwrap_or(true),
                false,
            );
        },
    )
    .cover("dotted", 10.0)
    .check();
}

#[tear_pbt::test]
fn invalid_updates() {
    let bad = gens::constant_from([
        "0",
        "-1",
        "1.5",
        "nan",
        "1979-05-27",
        "12:00:00",
        "[]",
        "['dev']",
        "{}",
        "{x=1}",
        "'Dev'",
        "'STABLE'",
        "'dev '",
        "'false'",
        "''",
    ]);
    property(
        (
            bad,
            gens::string(),
            gens::constant_from([true, false]),
            gens::constant_from([
                "channel", "check", "both", "unknown", "nested", "string", "bool",
            ]),
        ),
        |cx, (value, s, dotted, kind)| {
            cx.collect(kind);
            let mut channel = "channel='dev'".to_string();
            let mut check = "check=false".to_string();
            let mut fields = vec![];
            match kind {
                "channel" => channel = format!("channel={value}"),
                "check" => check = format!("check={value}"),
                "both" => {
                    channel = format!("channel={value}");
                    check = format!("check={value}");
                }
                "unknown" => fields.push(format!("typo={value}")),
                "nested" => fields.push(format!("extra.key={value}")),
                "string" => {
                    assume!(s != "dev" && s != "stable");
                    channel = format!("channel={}", toml::Value::String(s));
                }
                "bool" => channel = "channel=true".into(),
                _ => unreachable!(),
            }
            fields.extend([channel, check]);
            check_config(&table(dotted, &fields), Channel::Stable, true, true);
        },
    )
    .cover("both", 1.0)
    .check();
}

#[tear_pbt::test]
fn updates_requires_table() {
    property(
        gens::constant_from(["[]", "['dev']", "['dev',false]"]),
        |_, v| {
            check_config(&format!("updates={v}"), Channel::Stable, true, true);
        },
    )
    .check();
}

#[tear_pbt::test]
fn channel_requires_string() {
    property(gens::constant_from(["{dev={}}", "{stable=[]}"]), |_, v| {
        check_config(&format!("updates.channel={v}"), Channel::Stable, true, true);
    })
    .check();
}

#[tear_pbt::test]
fn atomic_receipt_swap() {
    property(
        gens::vec(gens::constant_from(["/a", "/b", "/c"]), 1..=6),
        |_, roots| {
            let dir = tempfile::tempdir().unwrap();
            let dir = dir.path();
            fs::write(dir.join("install.json"), record("/a")).unwrap();
            let mut before = "/a";
            for after in roots {
                let next = dir.join("next");
                fs::write(&next, record(after)).unwrap();
                std::thread::scope(|scope| {
                    let reader = scope.spawn(|| receipt::read(dir).unwrap());
                    fs::rename(next, dir.join("install.json")).unwrap();
                    let got = reader.join().unwrap();
                    assert!([Path::new(before), Path::new(after)].contains(&got.root()));
                });
                assert_eq!(receipt::read(dir).unwrap().root(), Path::new(after));
                before = after;
            }
        },
    )
    .check();
}
