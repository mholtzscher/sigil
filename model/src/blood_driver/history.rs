//! A2 property: generated steps drive the real Blood history route; the
//! Rust sigil_core::Frecency on a temp file is the oracle, compared after
//! every step. Only the recording gate mirrors shell/src/effects.rs.

use super::*;
use serde::Deserialize;
use sigil_core::{Frecency, ItemKey, ItemRef, PluginId, Query};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use tear_pbt::prelude::*;

const ITEMS: [(&str, &str, &str); 4] = [
    ("apps", "/A.app", "Alpha"),
    ("apps", "/B.app", "Beta"),
    ("p", "x", "Cell"),
    ("calendar", "evt", "Meet"),
];
const QUERIES: [Option<&str>; 6] = [
    None,
    Some("term"),
    Some("TERM "),
    Some("terminal"),
    Some("te"),
    Some("x"),
];
const NOWS: [u64; 10] = [
    0,
    59,
    60,
    863_999,
    864_000,
    864_001,
    2_591_999,
    2_592_000,
    8_640_000,
    1_700_000_000,
];

#[derive(Debug, Deserialize)]
struct StepOut {
    title: String,
    private_icon: bool,
    saved: bool,
    text: Option<String>,
    mode: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct HistoryOut {
    steps: Vec<StepOut>,
}

fn item_ref(index: usize) -> ItemRef {
    let (plugin, key, _) = ITEMS[index];
    ItemRef {
        plugin: PluginId(plugin),
        key: ItemKey::from(key),
    }
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs()))
}

fn compare_states(blood_text: &str, blood_path: &PathBuf, oracle: &Frecency, now: u64) {
    fs::write(blood_path, blood_text).expect("write blood mirror");
    let blood = Frecency::load(blood_path).snapshot(now);
    let want = oracle.snapshot(now);
    for index in 0..ITEMS.len() {
        let id = item_ref(index);
        let (got, expected) = (blood.usage(&id), want.usage(&id));
        assert!(
            approx(got, expected),
            "usage[{index}] blood={got} oracle={expected} now={now}"
        );
    }
    for raw in QUERIES.iter().flatten() {
        let query = Query::new(raw);
        let got_map = blood.query_affinities(&query);
        let want_map = want.query_affinities(&query);
        let got_keys: HashSet<&ItemRef> = got_map.keys().collect();
        let want_keys: HashSet<&ItemRef> = want_map.keys().collect();
        assert_eq!(got_keys, want_keys, "affinity keys for {raw:?} now={now}");
        for (id, expected) in &want_map {
            let got = got_map[id];
            assert!(
                approx(got, *expected),
                "affinity[{raw:?}] blood={got} oracle={expected} now={now}"
            );
        }
    }
}

#[tear_pbt::test]
fn blood_history_recording_matches_rune() {
    let steps = gens::vec(
        gens::tuple((
            gens::usize_range(0..=ITEMS.len() - 1),
            gens::u64_range(0..=5u64),
            gens::constant_from(NOWS),
            gens::u64_range(0..=5u64),
        )),
        1..=8,
    );
    property(steps, |cx, steps| {
        let mut driver = Driver::open().expect("open driver");
        let oracle_dir = tempfile::tempdir().expect("oracle tempdir");
        let oracle_path = oracle_dir.path().join("frecency.json");
        let blood_path = oracle_dir.path().join("blood-mirror.json");
        let mut oracle = Frecency::load(&oracle_path);

        let mut json_steps: Vec<serde_json::Value> = Vec::new();
        for (item, query_idx, now, mode_idx) in steps.iter() {
            let (plugin, key, title) = ITEMS[*item];
            let (sensitive, streamer, suggested) = match mode_idx {
                0 => (false, false, false),
                1 => (true, false, false),
                2 => (false, true, false),
                3 => (false, false, true),
                4 => (true, true, false),
                _ => (true, false, true),
            };
            let mut step = serde_json::json!({
                "plugin": plugin,
                "key": key,
                "title": title,
                "now": now,
                "sensitive": sensitive,
                "streamer": streamer,
                "suggested": suggested,
            });
            if let Some(raw) = QUERIES[*query_idx as usize] {
                step["query"] = serde_json::Value::String(raw.to_string());
            }
            json_steps.push(step);
        }
        let out: HistoryOut = driver
            .request(serde_json::json!({ "event": "history", "steps": json_steps }))
            .expect("history request");
        assert_eq!(out.steps.len(), steps.len(), "step count");

        let mut prev_text: Option<String> = None;
        let mut prev_mode: Option<u64> = None;
        for (step, got) in steps.iter().zip(&out.steps) {
            let (item, query_idx, now, mode_idx) = *step;
            let (_, _, title) = ITEMS[item];
            let (sensitive, streamer, suggested) = match mode_idx {
                0 => (false, false, false),
                1 => (true, false, false),
                2 => (false, true, false),
                3 => (false, false, true),
                4 => (true, true, false),
                _ => (true, false, true),
            };
            let raw_query = QUERIES[query_idx as usize];
            let recorded = raw_query.is_some() && !sensitive && ITEMS[item].0 != "calendar";
            if recorded {
                let oracle_query = if streamer || suggested {
                    None
                } else {
                    raw_query.map(Query::new)
                };
                oracle.record(&item_ref(item), oracle_query.as_ref(), now);
                oracle
                    .pending_save()
                    .expect("pending")
                    .write()
                    .expect("oracle write");
            }
            let label = || format!("item={item} query={query_idx} mode={mode_idx} now={now}");
            let want_title = if sensitive && streamer {
                "Private \u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}"
            } else {
                title
            };
            assert_eq!(got.title, want_title, "mask title {}", label());
            assert_eq!(
                got.private_icon,
                sensitive && streamer,
                "private icon {}",
                label()
            );
            assert_eq!(got.saved, recorded, "saved {}", label());
            if recorded {
                assert!(got.text.is_some(), "recorded writes bytes {}", label());
            } else {
                assert_eq!(
                    got.text,
                    prev_text,
                    "skipped step keeps disk bytes {}",
                    label()
                );
                assert_eq!(got.mode, prev_mode, "skipped step keeps mode {}", label());
            }
            match (&got.text, &got.mode) {
                (Some(text), Some(mode)) => {
                    assert_eq!(*mode, 384, "history mode 0600 {}", label());
                    assert!(
                        serde_json::from_str::<serde_json::Value>(text).is_ok(),
                        "disk text parses {}",
                        label()
                    );
                    compare_states(text, &blood_path, &oracle, now);
                }
                (None, None) => assert!(
                    !recorded && prev_text.is_none(),
                    "no bytes only before first save {}",
                    label()
                ),
                other => panic!("text/mode pairing {other:?} {}", label()),
            }
            prev_text = got.text.clone();
            prev_mode = got.mode;
            if sensitive {
                cx.collect("sensitive");
            }
            if recorded && (streamer || suggested) {
                cx.collect("global-only");
            }
            if !recorded {
                cx.collect("skip");
            }
            if QUERIES[query_idx as usize].is_some_and(|_| !sensitive && !streamer && !suggested) {
                cx.collect("affinity");
            }
        }
        drop(driver);
    })
    .runs(24)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
