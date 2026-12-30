//! History-store property: one generated `history-store` line through
//! the real driver at a marked temp HOME, every step checked against
//! the previous snapshot, then an empty reopen line on the same HOME.

use super::*;
use serde::Deserialize;
use std::collections::HashSet;
use tear_pbt::prelude::*;

const POOL: [&str; 4] = ["aa", "bb", "cc", "dd"];
const MARKER: &str = "privonly-marker-7f3a";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Row {
    id: String,
    text: Option<String>,
    used: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Step {
    private: bool,
    saved: Vec<Row>,
    temporary: Vec<Row>,
}

#[derive(Clone, Debug, Deserialize)]
struct Out {
    error: Option<String>,
    steps: Vec<Step>,
}

#[derive(Clone, Copy, Debug)]
enum Act {
    Capture(&'static str, bool),
    Toggle(bool),
    Prune,
    Clear,
}

fn act_json(act: &Act, now: i64) -> Value {
    match act {
        Act::Capture(text, concealed) => {
            serde_json::json!({"op":"capture","text":text,"concealed":concealed,"now":now})
        }
        Act::Toggle(value) => serde_json::json!({"op":"toggle","value":value,"now":now}),
        Act::Prune => serde_json::json!({"op":"prune","now":now}),
        Act::Clear => serde_json::json!({"op":"clear","now":now}),
    }
}

fn check_step(step: &Step) {
    for (rows, what) in [(&step.saved, "saved"), (&step.temporary, "temporary")] {
        let (mut ids, mut texts, mut prev) = (HashSet::new(), HashSet::new(), None);
        for row in rows {
            assert!(!row.id.is_empty(), "{what}: id present");
            assert!(ids.insert(row.id.clone()), "{what}: ids unique");
            let text = row.text.as_deref().expect("row text present");
            assert!(!text.is_empty(), "{what}: text nonempty");
            assert!(texts.insert(text.to_owned()), "{what}: texts unique");
            assert!(prev.is_none_or(|p| row.used <= p), "{what}: newest-first");
            prev = Some(row.used);
        }
    }
    assert!(
        step.private || step.temporary.is_empty(),
        "public: temporary empty"
    );
}

fn has(rows: &[Row], text: &str, used: i64) -> bool {
    rows.iter()
        .any(|r| r.text.as_deref() == Some(text) && r.used == used)
}

// Every read failure is fatal: an unread file cannot be cleared of
// carrying the private-only marker.
fn dir_bytes(dir: &std::path::Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).expect("read clipboard dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                bytes.extend_from_slice(&fs::read(&path).expect("read clipboard file"));
            }
        }
    }
    bytes
}

#[tear_pbt::test]
fn blood_history_store_single_line_then_reopen() {
    let generated = gens::vec(
        gens::tuple((
            gens::usize_range(0..=8usize),
            gens::usize_range(0..=3usize),
            gens::u64_range(0..=2u64),
        )),
        3..=8usize,
    );
    property(generated, |cx, seq| {
        use Act::{Capture, Clear, Prune, Toggle};
        // Forced prefix keeps it non-vacuous: saved, incognito-only
        // marker, concealed, toggle off. Generated times only advance.
        let mut acts: Vec<(Act, i64)> = vec![
            (Capture("aa", false), 1000), (Toggle(true), 1001),
            (Capture(MARKER, false), 1002), (Capture("aa", true), 1003), (Toggle(false), 1004),
        ];
        let mut now = 1004;
        acts.extend(seq.iter().map(|(code, idx, dt)| {
            now += *dt as i64;
            (match code {
                0 | 6 | 7 => Capture(POOL[*idx], false),
                1 => Capture(POOL[*idx], true),
                2 | 8 => Toggle(true),
                3 => Toggle(false),
                4 => Prune,
                _ => Clear,
            }, now)
        }));
        let json: Vec<Value> = acts.iter().map(|(a, n)| act_json(a, *n)).collect();
        let mut d = Driver::open().expect("open driver");
        let home = d._home.path().join("home");
        assert!(home.join(".sigil-fixture").exists(), "marked home");
        let request = |actions: Value| serde_json::json!({"event":"history-store","now":1000,"max_age_days":30,"max_entries":0,"actions":actions});
        let out: Out = d.request(request(json.into())).expect("history-store request");
        assert_eq!(out.error, None, "history-store error");
        assert_eq!(out.steps.len(), acts.len() + 1, "snapshot per action plus open");
        check_step(&out.steps[0]);
        let first = &out.steps[0];
        assert!(!first.private && first.saved.is_empty() && first.temporary.is_empty(), "fresh home empty/public");

        for (&(act, now), pair) in acts.iter().zip(out.steps.windows(2)) {
            let (prev, step) = (&pair[0], &pair[1]);
            check_step(step);
            match act {
                Capture(_, true) => {
                    assert_eq!(step, prev, "concealed capture is a noop");
                    cx.collect("concealed");
                }
                Capture(text, false) if prev.private => {
                    assert_eq!(step.saved, prev.saved, "incognito leaves saved untouched");
                    assert!(has(&step.temporary, text, now), "incognito capture present");
                    cx.collect("incognito-capture");
                }
                Capture(text, false) => {
                    assert_eq!(step.temporary, prev.temporary, "saved leaves temporary untouched");
                    assert!(has(&step.saved, text, now), "saved capture present");
                    cx.collect("saved-capture");
                }
                Toggle(true) => {
                    assert!(step.private, "toggle on is private");
                    assert_eq!((&step.saved, &step.temporary), (&prev.saved, &prev.temporary), "toggle on leaves rows");
                    cx.collect("toggle-on");
                }
                Toggle(false) => {
                    assert!(!step.private, "toggle off is public");
                    assert!(step.temporary.is_empty(), "toggle off drops temporary");
                    assert_eq!(step.saved, prev.saved, "toggle off leaves saved");
                    cx.collect("toggle-off");
                }
                // Near 1000 with a 30-day age and no bound, prune expires nothing.
                Prune => {
                    assert_eq!(step, prev, "non-expiring prune is a noop");
                    cx.collect("prune");
                }
                Clear => {
                    assert!(step.saved.is_empty() && step.temporary.is_empty(), "clear empties both");
                    assert_eq!(step.private, prev.private, "clear keeps the flag");
                    cx.collect("clear");
                }
            }
        }

        // The marker was only captured while incognito: no file under
        // clipboard/ (database or sidecar) may contain it.
        let clip_dir = home.join("clipboard");
        assert!(clip_dir.join("history.sqlite3").exists(), "database persisted");
        let bytes = dir_bytes(&clip_dir);
        assert!(!bytes.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()), "marker absent from db/sidecars");

        // Reopen the same marked HOME (the store closed after the line).
        let last = out.steps.last().expect("last step");
        let reopened: Out = d.request(request(serde_json::json!([]))).expect("reopen request");
        assert_eq!(reopened.error, None, "reopen error");
        assert_eq!(reopened.steps.len(), 1, "reopen snapshot only");
        let again = &reopened.steps[0];
        check_step(again);
        assert_eq!(again.private, last.private, "incognito flag persisted");
        assert!(again.temporary.is_empty(), "temporary not reopened");
        assert_eq!(again.saved, last.saved, "saved reopened exactly");
        if last.private { cx.collect("reopen-private"); }
    })
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
