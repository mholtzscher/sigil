//! D3 A4/A7 preferences property: generated edit sequences through the
//! real driver. Each step's reported fields are checked against an
//! independent toml_edit parse of the actual disk text, private mode
//! bits, preserved unrelated content, and adjacent-step transitions.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;
use toml_edit::{DocumentMut, Value};

const SLUGS: [&str; 6] = ["arcane", "swiss", "mon", "cut-glass", "classic", "bogus"];
const ORIGINALS: [Option<&str>; 5] = [
    Some(
        "[appearance]\ntheme='swiss'\nicon_set='mon'\n# keep-me\n[fixture]\nneighbor='keep'\n[plugins.github]\ntoken='x'\n[updates]\nchannel='stable'\ncheck=false\n",
    ),
    Some(""),
    None,
    Some("[appearance]\ntheme='arcane'\nicon_set='arcane'\n[updates]\nchannel='dev'\ncheck=true\n"),
    Some("[appearance\ntheme='mon'\n"),
];
type Fields = (String, Option<String>, bool, bool, String);

#[derive(Clone, Debug, Deserialize)]
struct StepOut {
    ok: bool,
    error: Option<String>,
    disk: Option<String>,
    mode: Option<u64>,
    theme: String,
    icons: Option<String>,
    apps_enabled: bool,
    check: bool,
    channel: String,
}
#[derive(Deserialize)]
struct Out {
    steps: Vec<StepOut>,
}

fn fields(s: &StepOut) -> Fields {
    (
        s.theme.clone(),
        s.icons.clone(),
        s.apps_enabled,
        s.check,
        s.channel.clone(),
    )
}
fn val<'a>(doc: &'a DocumentMut, sec: &str, key: &str) -> Option<&'a Value> {
    doc.get(sec)
        .and_then(|s| s.as_table_like())
        .and_then(|t| t.get(key))
        .and_then(|i| i.as_value())
}
fn disk_fields(disk: &str) -> Fields {
    let doc: DocumentMut = disk.parse().expect("disk toml parses");
    let txt = |sec: &str, key: &str| {
        val(&doc, sec, key)
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    };
    let flag = |sec: &str, key: &str, dflt: bool| {
        val(&doc, sec, key)
            .and_then(|v| v.as_bool())
            .unwrap_or(dflt)
    };
    let apps = doc
        .get("plugins")
        .and_then(|s| s.as_table_like())
        .and_then(|t| t.get("apps"))
        .and_then(|i| i.as_table_like())
        .and_then(|t| t.get("enabled"))
        .and_then(|i| i.as_value())
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    (
        txt("appearance", "theme").unwrap_or_else(|| "arcane".into()),
        txt("appearance", "icon_set"),
        apps,
        flag("updates", "check", true),
        txt("updates", "channel").unwrap_or_else(|| "stable".into()),
    )
}
fn defaults() -> Fields {
    ("arcane".into(), None, true, true, "stable".into())
}
fn keep(f: &Fields, p: &Fields, mask: u8) {
    if mask & 1 == 0 {
        assert_eq!(f.0, p.0)
    }
    if mask & 2 == 0 {
        assert_eq!(f.1, p.1)
    }
    if mask & 4 == 0 {
        assert_eq!(f.2, p.2)
    }
    if mask & 8 == 0 {
        assert_eq!(f.3, p.3)
    }
    if mask & 16 == 0 {
        assert_eq!(f.4, p.4)
    }
}

#[tear_pbt::test]
fn blood_driver_preferences_sequences() {
    let step_gen = gens::tuple((gens::usize_range(0..=7usize), gens::usize_range(0..=5usize)));
    let sequence = gens::tuple((
        gens::usize_range(0..=4usize),
        gens::vec(step_gen, 1..=6usize),
    ));
    property(sequence, |_cx, (ti, raw_steps)| {
        let original = ORIGINALS[ti];
        let malformed = ti == 4;
        let meta: Vec<(usize, String)> = raw_steps
            .iter()
            .map(|&(e, si)| {
                let slug = SLUGS[si];
                let text = match e {
                    0 | 1 => slug.to_string(),
                    6 => if si % 2 == 0 { "stable" } else { "dev" }.to_string(),
                    _ => String::new(),
                };
                (e, text)
            })
            .collect();
        let names = [
            "theme",
            "icons",
            "match",
            "reset",
            "apps",
            "auto-update",
            "channel",
            "reopen",
        ];
        let sent: Vec<serde_json::Value> = meta
            .iter()
            .map(|&(e, ref text)| serde_json::json!({"edit": names[e], "text": text}))
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: Out = d
            .request(serde_json::json!({
                "event": "preferences", "original": original, "preferences": sent,
            }))
            .expect("preferences request");
        assert_eq!(out.steps.len(), meta.len());
        let mut prev_f: Fields = match original {
            Some(t) if !malformed => disk_fields(t),
            _ => defaults(),
        };
        let mut prev_disk: Option<String> = original.map(str::to_owned);
        for ((edit, text), r) in meta.iter().zip(&out.steps) {
            let f = fields(r);
            if malformed {
                assert_eq!(r.disk.as_deref(), original, "malformed disk unchanged");
                assert_eq!(r.ok, *edit == 7, "malformed only reopen ok");
                prev_f = f;
                prev_disk = r.disk.clone();
                continue;
            }
            assert_eq!(r.mode, r.disk.as_ref().map(|_| 0o600), "private disk mode");
            if let Some(disk) = &r.disk {
                assert_eq!(disk_fields(disk), f, "reported fields match disk reload");
                if ti == 0 {
                    assert!(
                        disk.contains("# keep-me") && disk.contains("neighbor='keep'"),
                        "unrelated preserved"
                    );
                }
            }
            let p = &prev_f;
            match edit {
                0 | 1 if text == "bogus" => {
                    assert!(!r.ok && r.error.is_some(), "bogus slug refused");
                    assert_eq!(
                        (&f, &r.disk),
                        (p, &prev_disk),
                        "bogus leaves step unchanged"
                    );
                }
                0 => {
                    assert!(r.ok);
                    assert_eq!(f.0.as_str(), text.as_str(), "theme applied");
                    keep(&f, p, 1);
                }
                1 => {
                    assert!(r.ok);
                    assert_eq!(f.1.as_deref(), Some(text.as_str()), "icons pinned");
                    keep(&f, p, 2);
                }
                2 => {
                    assert!(r.ok);
                    assert_eq!(f.1, None, "match unpins icons");
                    keep(&f, p, 2);
                }
                3 => {
                    assert!(r.ok);
                    assert_eq!(
                        (f.0.as_str(), f.1.as_deref()),
                        ("arcane", None),
                        "reset appearance"
                    );
                    keep(&f, p, 3);
                }
                4 => {
                    assert!(r.ok);
                    assert_eq!(f.2, !p.2, "apps toggled");
                    keep(&f, p, 4);
                }
                5 => {
                    assert!(r.ok);
                    assert_eq!(f.3, !p.3, "auto-update toggled");
                    keep(&f, p, 8);
                }
                6 if text == &p.4 => {
                    assert_eq!(
                        (r.ok, r.error.as_deref()),
                        (false, Some("No change")),
                        "same channel"
                    );
                    assert_eq!(&f, p, "same channel unchanged");
                }
                6 => {
                    assert!(r.ok);
                    assert_eq!(f.4.as_str(), text.as_str(), "channel applied");
                    keep(&f, p, 16);
                }
                _ => {
                    assert!(r.ok, "reopen ok");
                    assert_eq!(
                        (&f, &r.disk),
                        (p, &prev_disk),
                        "reopen reloads same disk state"
                    );
                }
            }
            prev_f = f;
            prev_disk = r.disk.clone();
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
