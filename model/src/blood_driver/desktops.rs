//! Blood desktops parity: generated hi/lo slot contents drive the real
//! Blood driver desktops endpoint and the real Rust scanner
//! (`rust_scan::desktops`) on two tempdir roots. Sorted projections must
//! match on every field; only Rust root prefixes are normalized to
//! /hi and /lo. Entry contents are never executed.

use super::*;
use serde::Deserialize;
use sigil_core::{Effect, Icon, Item, Run, Shortcut};
use std::path::{Path, PathBuf};
use tear_pbt::prelude::*;
use tempfile::tempdir;

#[allow(dead_code)]
#[path = "../../../plugins/apps/src/scan.rs"]
mod rust_scan;

#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    key: String,
    title: String,
    subtitle: String,
    keywords: Vec<String>,
    icon: String,
    open: String,
    copy: String,
    launch_id: String,
}

#[derive(Debug, Deserialize)]
struct Out {
    rows: Vec<Row>,
}

/// Fixed driver slots, in wire order.
const SLOT_PATHS: [&str; 4] = ["a.desktop", "sub/a.desktop", "sub-a.desktop", "b.desktop"];

/// Slot contents by generated index; index 0 is absent. Small distinct
/// values so identical ids/titles collide across hi/lo and across the
/// sub/a.desktop vs sub-a.desktop slots (same desktop id).
const ENTRIES: [&str; 26] = [
    "",
    "[Desktop Entry]\nType=Application\nName=Alpha\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nGenericName=Text Editor\nKeywords=text;code;\nExec=/usr/bin/alpha %U\nIcon=/tmp/alpha.png\n",
    "[Desktop Entry]\nType=Application\nName=Beta\nExec=beta\nIcon=beta-icon\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nHidden=true\n",
    "[Desktop Entry]\nType=Application\nName=Beta\nNoDisplay=TRUE\nExec=beta\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nName=Beta\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nBogusLine\nExec=beta\n",
    "Type=Application\nName=Alpha\n",
    "[Desktop Entry]\nType=Application\n[Other]\nName=Alpha\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nExec=alpha\n[Other]\nName=Beta\nHidden=true\n",
    "[Desktop Entry]\nType=Application\nName=Al\0pha\n",
    "\u{a0}[Desktop Entry]\u{2003}\n\u{a0}Type\u{a0}=\u{a0}Application\u{a0}\n\u{2003}Name = Alpha \nExec=/usr/bin/alpha\u{a0}%U\nKeywords=\u{a0}text\u{2003};\u{2003}code;\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nExec=\"/opt/my app/run\" --flag\nIcon=icons/alpha.png\nKeywords=one;; two ;\n",
    "[Desktop Entry]\nType=Application\nName=Beta\nExec=/usr/bin/beta/\nIcon=/tmp/beta.png\n",
    "[Desktop Entry]\nType=Application\nName=Beta\nExec=/usr/bin/beta/.\n",
    "[Desktop Entry]\nType=Application\nName=Beta\nExec=/usr/bin/..\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nExec=\"/usr/bin/alpha\n",
    "[Desktop Entry]\nType=Link\nName=Alpha\n",
    "[Desktop Entry]\nType=Application\nName= \nGenericName=\n",
    "# hi\r\n\r\n[Desktop Entry]\r\n Type = Application \r\n Name = Beta \r\nExec = beta --x\r\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nKeywords=;\u{a0};\nExec=alpha\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nHidden=false\nNoDisplay=1\nExec=alpha\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nExec=\"\" --x\n",
    "[Desktop Entry]\nType=Application\nName=Beta\nExec=./alpha\n",
    "[Desktop Entry]\nType=Application\nName=Alpha\nExec=alpha\nExec=beta\n",
];

fn slots(indices: &[usize]) -> Vec<Option<String>> {
    indices
        .iter()
        .map(|&i| (i != 0).then(|| ENTRIES[i].to_string()))
        .collect()
}

fn normalize(s: &str, hi: &Path, lo: &Path) -> String {
    for (root, prefix) in [(hi, "/hi"), (lo, "/lo")] {
        let root = root.to_str().expect("utf8 temp root");
        if s == root {
            return prefix.to_string();
        }
        if let Some(rest) = s.strip_prefix(&format!("{root}/")) {
            return format!("{prefix}/{rest}");
        }
    }
    s.to_string()
}

fn project(item: &Item, hi: &Path, lo: &Path) -> Row {
    let open = match &item.actions.primary().run {
        Run::Plugin(payload) => payload.0.to_string(),
        Run::Effect(_) => String::new(),
    };
    let mut copy = String::new();
    for action in item.actions.iter() {
        let title: &str = &action.title;
        if title == "Copy Path"
            && action.shortcut == Some(Shortcut("cmd+shift+c"))
            && let Run::Effect(Effect::Copy(clip)) = &action.run
        {
            copy = clip.text.clone().unwrap_or_default();
        }
    }
    let launch_id = [hi, lo]
        .iter()
        .find_map(|root| rust_scan::desktop_id(root, Path::new(&open)))
        .unwrap_or_default();
    let icon = match &item.icon {
        Icon::File(path) => format!("file:{}", normalize(&path.display().to_string(), hi, lo)),
        Icon::Themed(name) => format!("themed:{name}"),
        Icon::Symbol(name) => format!("symbol:{name}"),
        _ => String::new(),
    };
    Row {
        key: item.key.as_str().to_string(),
        title: item.title.clone(),
        subtitle: item.subtitle.clone().unwrap_or_default(),
        keywords: item.keywords.clone(),
        icon,
        open: normalize(&open, hi, lo),
        copy: normalize(&copy, hi, lo),
        launch_id,
    }
}

fn rust_rows(hi_slots: &[Option<String>], lo_slots: &[Option<String>]) -> Vec<Row> {
    let tmp = tempdir().expect("desktops tempdir");
    let roots: [PathBuf; 2] = [tmp.path().join("hi"), tmp.path().join("lo")];
    for (root, slots) in roots.iter().zip([hi_slots, lo_slots]) {
        fs::create_dir_all(root.join("sub")).expect("desktops root subdir");
        for (i, text) in slots.iter().enumerate() {
            if let Some(text) = text {
                fs::write(root.join(SLOT_PATHS[i]), text).expect("write desktops slot");
            }
        }
    }
    let mut rows: Vec<Row> = rust_scan::desktops(&roots)
        .iter()
        .map(|item| project(item, &roots[0], &roots[1]))
        .collect();
    rows.sort();
    rows
}

#[tear_pbt::test]
fn blood_desktops_match_rust_scan() {
    property(
        (
            gens::vec(gens::usize_range(0..=25usize), 4..=4usize),
            gens::vec(gens::usize_range(0..=25usize), 4..=4usize),
        ),
        |_cx, (hi_idx, lo_idx)| {
            let (hi, lo) = (slots(&hi_idx), slots(&lo_idx));
            let mut driver = Driver::open().expect("open desktops driver");
            let value: Value = driver
                .request(serde_json::json!({"event": "desktops", "hi": hi, "lo": lo}))
                .expect("desktops request");
            assert!(
                value.get("error").is_none(),
                "desktops error hi={hi_idx:?} lo={lo_idx:?}: {value}"
            );
            let out: Out = serde_json::from_value(value).expect("desktops response rows");
            let mut blood_rows = out.rows;
            blood_rows.sort();
            assert_eq!(
                blood_rows,
                rust_rows(&hi, &lo),
                "desktops parity hi={hi_idx:?} lo={lo_idx:?}"
            );
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
