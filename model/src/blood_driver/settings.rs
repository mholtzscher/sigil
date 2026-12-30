//! A4 settings property: applies generated typed settings through the real
//! Blood fixture driver (one settings JSON line per case), mirrors the
//! driver's single-field schema with Rust sigil_core::settings::validate,
//! and independently decodes accepted TOML with toml_edit.

use super::*;
use serde::Deserialize;
use sigil_core::settings::{FieldKind, SettingField, SettingValue, SettingsSchema, validate};
use tear_pbt::prelude::*;
use toml_edit::DocumentMut;

#[derive(Deserialize)]
struct Out {
    settings_ok: Option<bool>,
    settings_text: Option<String>,
    settings_mode: Option<u64>,
    error: Option<String>,
}

const KINDS: [&str; 7] = [
    "integer", "float", "text", "toggle", "list", "file", "secret",
];
const WORDS: [&str; 6] = [
    "",
    "a",
    "x,y",
    "a\"b\\c\nd\te\u{1}f",
    "é⌘",
    "private-canary",
];
const FILES: [&str; 8] = [
    "",
    "/tmp/x.toml",
    "~/x.toml",
    "relative-canary-xyzzy",
    "/",
    "~",
    " /abs",
    "/a b",
];
const CANARY: &str = "canary-xyzzy-secret";
const MODE_PRIVATE: u64 = 0o600;

fn field(key: &str, kind: FieldKind, default: SettingValue) -> SettingField {
    SettingField {
        key: key.into(),
        label: key.into(),
        help: String::new(),
        kind,
        default,
    }
}

fn original(idx: usize) -> Option<&'static str> {
    match idx {
        0 => Some("[fixture]\r\n# test\r\nneighbor = 1 # keep\r\n"),
        1 => Some("[fixture]\n# test\nneighbor = 1 # keep"),
        2 => None,
        3 => Some("[fixture\nneighbor = 1\n"),
        _ => Some(""),
    }
}

#[tear_pbt::test]
fn blood_settings_edits_match_core_validate() {
    property(
        (
            gens::usize_range(0..=6usize),
            gens::i64_range(-12..=12i64),
            gens::f64_range(-12.0..=12.0f64),
            gens::constant_from(WORDS),
            gens::usize_range(0..=3usize),
            gens::vec(gens::constant_from(WORDS), 0..=3usize),
            gens::constant_from(FILES),
            gens::usize_range(0..=4usize),
        ),
        |cx, (ki, iv, fv, s, flags, list, file, oi)| {
            let (b, existing) = (flags & 1 == 1, flags & 2 == 2);
            let kind = KINDS[ki];
            let key = if existing { "neighbor" } else { "a.b" };
            cx.collect(kind);
            cx.collect(match oi {
                2 => "missing-original",
                3 => "broken-original",
                4 => "empty-original",
                _ => "present-original",
            });
            let (field_kind, value, json_value, default) = match kind {
                "integer" => (
                    FieldKind::Number {
                        min: -10.0,
                        max: 10.0,
                        integer: true,
                    },
                    SettingValue::Integer(iv),
                    serde_json::json!(iv),
                    SettingValue::Integer(0),
                ),
                "float" => (
                    FieldKind::Number {
                        min: -10.0,
                        max: 10.0,
                        integer: false,
                    },
                    SettingValue::Float(fv),
                    serde_json::json!(fv),
                    SettingValue::Float(0.0),
                ),
                "text" => (
                    FieldKind::Text,
                    SettingValue::String(s.into()),
                    serde_json::json!(s),
                    SettingValue::String(String::new()),
                ),
                "toggle" => (
                    FieldKind::Toggle,
                    SettingValue::Bool(b),
                    serde_json::json!(b),
                    SettingValue::Bool(false),
                ),
                "list" => (
                    FieldKind::List,
                    SettingValue::List(list.iter().map(|x| x.to_string()).collect()),
                    serde_json::json!(list),
                    SettingValue::List(vec![]),
                ),
                "file" => (
                    FieldKind::File,
                    SettingValue::String(file.into()),
                    serde_json::json!(file),
                    SettingValue::String(String::new()),
                ),
                _ => (
                    FieldKind::Secret {
                        account: "fixture.settings".into(),
                    },
                    SettingValue::String(CANARY.into()),
                    serde_json::json!(CANARY),
                    SettingValue::String(String::new()),
                ),
            };
            let schema = SettingsSchema {
                fields: vec![field(key, field_kind, default)],
            };
            let expect_ok = validate(&schema, key, &value).is_ok() && kind != "secret" && oi != 3;
            let orig = original(oi);
            let mut req = serde_json::json!({
                "event": "settings", "kind": kind, "key": key, "value": json_value,
            });
            if let Some(o) = orig {
                req["original"] = serde_json::json!(o);
            }
            let mut d = Driver::open().expect("open driver");
            let out: Out = d.request(req).expect("settings request");
            assert_eq!(out.settings_ok, Some(expect_ok), "settings-ok-agrees");
            if expect_ok {
                assert_eq!(out.error, None, "accepted-no-error");
                assert_eq!(out.settings_mode, Some(MODE_PRIVATE), "accepted-mode-0600");
                let text = out.settings_text.clone().expect("accepted-text");
                match orig {
                    Some(o) if !o.is_empty() => {
                        assert_eq!(
                            text.ends_with('\n'),
                            o.ends_with('\n'),
                            "termination-preserved"
                        );
                        if o.contains("\r\n") {
                            assert!(!text.replace("\r\n", "").contains('\n'), "crlf-preserved");
                        }
                        assert!(text.contains("# test"), "comment-preserved");
                        if key == "neighbor" {
                            assert!(text.contains("# keep"), "neighbor-comment-preserved");
                        } else {
                            assert!(text.contains("neighbor = 1 # keep"), "neighbor-preserved");
                        }
                    }
                    Some(_) => assert!(!text.ends_with('\n'), "empty-original-unterminated"),
                    None => {
                        assert!(text.ends_with('\n'), "created-terminated");
                        assert!(!text.contains('\r'), "created-lf-only");
                    }
                }
                let doc: DocumentMut = text.parse().expect("decode accepted toml");
                let fixture = doc["fixture"].as_table_like().expect("fixture table");
                let stored = fixture
                    .get(key)
                    .and_then(|i| i.as_value())
                    .expect("stored value");
                match &value {
                    SettingValue::Integer(n) => {
                        assert_eq!(stored.as_integer(), Some(*n), "stored-integer")
                    }
                    SettingValue::Float(x) => assert_eq!(
                        stored.as_float().map(f64::to_bits),
                        Some(x.to_bits()),
                        "stored-float-type"
                    ),
                    SettingValue::String(want) => {
                        assert_eq!(stored.as_str(), Some(want.as_str()), "stored-string")
                    }
                    SettingValue::Bool(want) => {
                        assert_eq!(stored.as_bool(), Some(*want), "stored-bool")
                    }
                    SettingValue::List(want) => {
                        let arr = stored.as_array().expect("stored list");
                        let got: Vec<String> = arr
                            .iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect();
                        assert_eq!(&got, want, "stored-list");
                        assert_eq!(arr.len(), want.len(), "stored-list-len");
                    }
                }
                if key == "a.b" {
                    assert!(fixture.get("a").is_none(), "dotted-key-is-literal");
                }
            } else {
                assert_eq!(
                    out.settings_text,
                    orig.map(str::to_owned),
                    "rejected-text-unchanged"
                );
                assert_eq!(
                    out.settings_mode,
                    orig.map(|_| MODE_PRIVATE),
                    "rejected-mode"
                );
                let err = out.error.clone().expect("rejected-error");
                assert!(!err.contains(CANARY), "error-never-echoes-secret");
                if kind == "secret" {
                    let text = out.settings_text.clone().unwrap_or_default();
                    assert!(!text.contains(CANARY), "secret-never-written");
                }
                if kind == "file" && file.contains("canary") {
                    assert!(!err.contains(file), "error-never-echoes-file");
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
