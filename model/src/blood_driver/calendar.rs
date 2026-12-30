//! Calendar driver: generated snapshot sequences run through the real
//! Blood calendar route in one request; visible rows (content and
//! action titles) must match the Rust sigil_calendar::select + rows
//! oracle, and opaque keys must match as a relation: one stable
//! Rust-key <-> Blood-key bijection across every snapshot, no
//! collisions either way. Keys are never mapped by label.
//! Synthetic events only; no network, profile, or real calendar.

use super::*;
use serde::Deserialize;
use sigil_calendar::Event;
use sigil_core::{Query, Run};
use std::collections::HashMap;
use tear_pbt::prelude::*;

#[derive(Debug, Deserialize)]
struct CalAction {
    key: String,
    title: String,
}

#[derive(Debug, Deserialize)]
struct CalRow {
    key: String,
    title: String,
    subtitle: String,
    sensitive: String,
    attention: bool,
    actions: Vec<CalAction>,
}

const ZOOM: &str = "https://zoom.us/j/123?pwd=private";
const ZOOM2: &str = "https://zoom.us/j/456?pwd=second";
const FRAG: &str = "https://zoom.us/j/123?pwd=private#alt";
const MEET: &str = "https://meet.google.com/abc-defg-hij";

fn ev(id: &str, start: i64, end: i64, title: &str, url: &str) -> Event {
    Event {
        id: id.into(),
        start,
        end,
        title: title.into(),
        all_day: false,
        cancelled: false,
        declined: false,
        url: Some(url.into()),
        location: None,
        notes: None,
    }
}

fn multi_events(reordered: bool) -> Vec<Event> {
    let mut e = ev("series", 120, 3720, "Design Review", ZOOM);
    e.location = Some(MEET.into());
    e.notes = Some(format!("{ZOOM2} {MEET}"));
    let dup = ev("series", 120, 3720, "Design Review", FRAG);
    if reordered {
        let mut r = ev("series", 120, 3720, "Design Review", ZOOM2);
        r.location = Some(FRAG.into());
        r.notes = Some(format!("{MEET} {ZOOM}"));
        vec![r, e]
    } else {
        vec![e, dup]
    }
}

/// One synthetic snapshot: (now, query, events). Kinds cover ongoing,
/// soon multi-destination (incl. reordered repeated providers), the
/// attention/eligibility boundaries, privacy and invalid links,
/// occurrence-level query filters, and the empty clear.
fn snapshot(kind: usize) -> (i64, String, Vec<Event>) {
    match kind {
        0 => (
            0,
            String::new(),
            vec![ev("ongoing", -60, 3540, "Design Review", ZOOM)],
        ),
        1 => (0, String::new(), multi_events(false)),
        2 => (0, String::new(), multi_events(true)),
        3 => (
            0,
            String::new(),
            [1, 300, 301, 1800, 1801]
                .iter()
                .map(|&s| ev(&format!("edge{s}"), s, s + 3600, "Edge", ZOOM))
                .collect(),
        ),
        4 => (
            0,
            String::new(),
            vec![
                ev("ended", -3600, 0, "Ended", ZOOM),
                ev("ending", -3600, 1, "Ending", ZOOM),
                ev("backwards", 60, 59, "Backwards", ZOOM),
                ev("instant", 1800, 1800, "Instant", ZOOM),
                ev("last", 1800, 1801, "Last Chance", MEET),
            ],
        ),
        5 => {
            let invalid = "http://zoom.us/j/42 https://zoom.us:444/j/42 \
                https://user:pw@zoom.us/j/42 https://zoom.us.example.org/j/42 \
                https://meet.google.com/abc-d3fg-hij https://example.org/zoom";
            let mut cancelled = ev("gone", 0, 3600, "Gone", ZOOM);
            cancelled.cancelled = true;
            let mut declined = ev("nope", 0, 3600, "Nope", MEET);
            declined.declined = true;
            let mut all_day = ev("allday", 0, 3600, "All Day", ZOOM);
            all_day.all_day = true;
            let mut notes = ev("notes-id", 0, 3600, "Weekly Review", "");
            notes.notes = Some(format!("{invalid} {ZOOM}"));
            (
                0,
                String::new(),
                vec![
                    ev("source-id", 0, 3600, &format!("Review {MEET}"), MEET),
                    ev("pwd-id", 0, 3600, "Review pwd=abc!", ZOOM),
                    ev("bad-only", 0, 3600, "Bad Links", invalid),
                    ev("  ", 0, 3600, "Blank Id", ZOOM),
                    cancelled,
                    declined,
                    all_day,
                    notes,
                ],
            )
        }
        6 => (
            0,
            "REV".into(),
            vec![
                ev("a", 0, 3600, "Design Review", ZOOM),
                ev("b", 0, 3600, "Planning", MEET),
            ],
        ),
        7 => (
            0,
            "meet".into(),
            vec![
                ev("a", 0, 3600, "Design Review", ZOOM),
                ev("b", 0, 3600, "Planning", MEET),
            ],
        ),
        8 => (
            0,
            "zzz".into(),
            vec![ev("a", 0, 3600, "Design Review", ZOOM)],
        ),
        _ => (0, String::new(), Vec::new()),
    }
}

fn event_json(e: &Event) -> serde_json::Value {
    serde_json::json!({
        "id": e.id, "start": e.start, "end": e.end, "title": e.title,
        "all_day": e.all_day, "cancelled": e.cancelled, "declined": e.declined,
        "url": e.url, "location": e.location, "notes": e.notes,
    })
}

#[tear_pbt::test]
fn blood_calendar_driver_rows_match_rust_oracle() {
    property(
        gens::vec(gens::usize_range(0..=9usize), 1..=5),
        |_cx, kinds| {
            let snapshots: Vec<(i64, String, Vec<Event>)> =
                kinds.iter().map(|&k| snapshot(k)).collect();
            let req = serde_json::json!({
                "event": "calendar",
                "snapshots": snapshots.iter().map(|(now, query, events)| serde_json::json!({
                    "now": now, "query": query,
                    "events": events.iter().map(event_json).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            });
            let mut d = Driver::open().expect("open driver");
            let out: Vec<Vec<CalRow>> = d.request(req).expect("calendar driver request");
            assert_eq!(out.len(), snapshots.len(), "one row set per snapshot");

            // The driver chains select across snapshots of this one request
            // (its counter restarts at 1); the oracle chain does the same.
            let mut rust_to_blood: HashMap<String, String> = HashMap::new();
            let mut blood_to_rust: HashMap<String, String> = HashMap::new();
            // Opaque keys are compared only as a relation: one stable
            // Rust-key <-> Blood-key bijection, no collisions either way.
            let mut note_key = |rust: &str, blood: &str| {
                if let Some(prev) = rust_to_blood.insert(rust.to_string(), blood.to_string()) {
                    assert_eq!(prev, blood, "rust opaque key maps to one blood key");
                }
                if let Some(prev) = blood_to_rust.insert(blood.to_string(), rust.to_string()) {
                    assert_eq!(
                        prev, rust,
                        "blood opaque key maps to one rust key, no collisions"
                    );
                }
            };
            const LEAKS: [&str; 6] = [
                "source-id",
                "pwd-id",
                "notes-id",
                "zoom.us",
                "meet.google.com",
                "pwd=",
            ];
            let mut previous = Vec::new();
            for ((now, query, events), rows_out) in snapshots.iter().zip(&out) {
                let meetings = sigil_calendar::select(events.clone(), *now, &previous);
                let hits = sigil_calendar::rows(&meetings, &Query::new(query), *now);
                assert_eq!(
                    rows_out.len(),
                    hits.len(),
                    "snapshot row count matches Rust rows"
                );
                for (row, hit) in rows_out.iter().zip(&hits) {
                    let data = &hit.data;
                    assert_eq!(
                        row.title.as_str(),
                        data.title.as_str(),
                        "row title matches Rust rows"
                    );
                    assert_eq!(
                        row.subtitle.as_str(),
                        data.subtitle.as_deref().unwrap_or_default(),
                        "row subtitle matches Rust rows"
                    );
                    assert_eq!(
                        row.sensitive.as_str(),
                        data.sensitive.as_deref().unwrap_or_default(),
                        "row sensitive matches Rust rows"
                    );
                    assert_eq!(
                        row.attention,
                        data.attention.is_some(),
                        "row attention matches Rust rows"
                    );
                    assert_eq!(hit.item.key, data.key, "hit ref key is the row opaque key");
                    note_key(data.key.as_str(), &row.key);
                    assert_eq!(
                        row.actions.len(),
                        data.actions.len(),
                        "one driver action per Rust action"
                    );
                    for (action, oracle) in row.actions.iter().zip(data.actions.iter()) {
                        assert_eq!(
                            action.title.as_str(),
                            &*oracle.title,
                            "action title matches Rust rows"
                        );
                        let Run::Plugin(payload) = &oracle.run else {
                            panic!("calendar action carries plugin payload");
                        };
                        note_key(&payload.0, &action.key);
                    }
                    for needle in LEAKS {
                        assert!(
                            !row.key.contains(needle)
                                && !row.title.contains(needle)
                                && !row.subtitle.contains(needle)
                                && row
                                    .actions
                                    .iter()
                                    .all(|a| !a.key.contains(needle) && !a.title.contains(needle)),
                            "visible rows and keys leak no ids urls or secrets"
                        );
                    }
                }
                previous = meetings;
            }
        },
    )
    // PBT_PROFILE=nightly outranks .runs() with 1000 cases.
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
#[derive(Debug, Deserialize)]
struct RemOut {
    title: String,
    key: String,
    start: i64,
    phase: String,
    wake: Option<i64>,
    acted: bool,
}

#[tear_pbt::test]
fn blood_reminders_driver_wake_suppression_and_replacement() {
    // One occurrence (evt-alpha@11000, due 10940, expiry 11300) under
    // a generated offset and small actions, then a deterministic
    // suffix: clear, reappearance, same-id replacement, its expiry.
    const DUE: i64 = 10_940;
    const EXPIRY: i64 = 11_300;
    const DELTAS: [i64; 15] = [
        -120, -61, -60, -59, -1, 0, 1, 59, 60, 120, 299, 300, 301, 360, 720,
    ];
    let input = gens::tuple((
        gens::usize_range(0..=14usize),
        gens::vec(gens::usize_range(0..=7usize), 1..=6),
    ));
    property(input, |_cx, (offset_pick, actions)| {
        let alpha = ev("evt-alpha", 11_000, 12_000, "Alpha", ZOOM);
        // (now, lead, action, events); 6 clears events, 7 drops the lead.
        let mut snaps: Vec<(i64, Option<u64>, &str, Vec<Event>)> = Vec::new();
        let mut now = DUE + DELTAS[offset_pick];
        for &a in &actions {
            let (lead, events) = match a {
                6 => (Some(60), Vec::new()),
                7 => (None, vec![alpha.clone()]),
                _ => (Some(60), vec![alpha.clone()]),
            };
            let action = match a {
                1 => "dismiss",
                2 => "join",
                3 => "ok",
                4 => "fail",
                5 => "stale",
                _ => "",
            };
            snaps.push((now, lead, action, events));
            now += 60;
        }
        // Monotonic suffix. While the old window is still open the
        // replacement starts 31s after the probe (never the old start)
        // and is already due at the probe, within any settlement of
        // the old occurrence; past expiry it follows the sequence.
        let last = now - 60;
        let reappear_now = if last >= EXPIRY { now } else { DUE.max(last) };
        let (repl_start, repl_probe) = if reappear_now < EXPIRY {
            (reappear_now + 31, reappear_now)
        } else {
            (now + 540, now + 480)
        };
        let repl_expiry = repl_start + 300;
        let replacement = ev("evt-alpha", repl_start, repl_start + 1000, "Alpha", ZOOM);
        snaps.push((reappear_now, Some(60), "", Vec::new()));
        snaps.push((reappear_now, Some(60), "", vec![alpha]));
        snaps.push((repl_probe, Some(60), "", vec![replacement.clone()]));
        snaps.push((repl_expiry, Some(60), "", vec![replacement]));
        let req = serde_json::json!({
            "event": "reminders",
            "snapshots": snaps.iter().map(|(now, lead, action, events)| serde_json::json!({
                "now": now, "lead": lead, "action": action,
                "events": events.iter().map(event_json).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        let mut d = Driver::open().expect("open driver");
        let out: Vec<RemOut> = d.request(req).expect("reminders driver request");
        assert_eq!(out.len(), snaps.len(), "one reminder output per snapshot");

        let (mut settled, mut outstanding, mut last_key) = (false, false, String::new());
        for ((now, lead, action, events), row) in snaps[..actions.len()].iter().zip(&out) {
            let shown = !row.title.is_empty();
            if shown {
                last_key = row.key.clone();
            }
            // Expected acceptance from step inputs plus state tracked
            // from observed outputs; completion needs only an
            // outstanding attempt, even while hidden.
            let live = lead.is_some()
                && !events.is_empty()
                && *now >= DUE
                && *now < EXPIRY
                && !settled
                && !outstanding;
            match *action {
                "dismiss" => {
                    assert_eq!(row.acted, live, "dismiss accepted iff a live card is shown");
                    if row.acted {
                        settled = true;
                        assert!(!shown, "dismissed card hides");
                    }
                }
                "join" => {
                    assert_eq!(row.acted, live, "join accepted iff a live card is shown");
                    if row.acted {
                        outstanding = true;
                        assert_eq!(row.phase, "busy", "successful begin shows busy");
                    }
                }
                "ok" => {
                    assert_eq!(
                        row.acted, outstanding,
                        "ok completion accepted iff an attempt is outstanding"
                    );
                    if row.acted {
                        outstanding = false;
                        settled = true;
                        assert!(!shown, "successful opening settles and hides");
                    }
                }
                "fail" => {
                    assert_eq!(
                        row.acted, outstanding,
                        "fail completion accepted iff an attempt is outstanding"
                    );
                    if row.acted {
                        outstanding = false;
                        assert!(
                            !shown || row.phase == "failed",
                            "failed opening shows the failed phase"
                        );
                    }
                }
                "stale" => assert!(!row.acted, "stale completion is refused"),
                _ => {}
            }
            if lead.is_none() {
                assert!(
                    !shown && row.wake.is_none(),
                    "no lead hides transiently with no wake"
                );
            }
            if shown {
                assert!(
                    lead.is_some() && !events.is_empty(),
                    "card shown only with lead and events"
                );
                assert_eq!(
                    (row.start, row.wake),
                    (11_000, Some(EXPIRY)),
                    "shown card wakes at expiry"
                );
                assert!(
                    *now >= DUE && *now < EXPIRY,
                    "card shown only inside the due window"
                );
            } else if lead.is_some() && !events.is_empty() && *now < DUE {
                assert_eq!(row.wake, Some(DUE), "hidden before due wakes at due");
            } else if lead.is_some() && !events.is_empty() && *now >= DUE && *now < EXPIRY {
                assert!(settled, "hidden inside the due window only when settled");
            }
        }

        let reappear = &out[actions.len() + 1];
        if settled || reappear_now >= EXPIRY {
            assert_eq!(
                (reappear.title.as_str(), reappear.wake),
                ("", None),
                "settled or expired occurrence stays suppressed after clear and re-key"
            );
        } else {
            assert_eq!(
                (reappear.title.as_str(), reappear.start, reappear.wake),
                ("Alpha", 11_000, Some(EXPIRY)),
                "unsettled occurrence reappears after clear"
            );
            assert!(
                matches!(reappear.phase.as_str(), "ready" | "busy"),
                "reappeared card is ready or busy, never failed"
            );
            if !last_key.is_empty() {
                assert_ne!(reappear.key, last_key, "reappearance after clear re-keys");
            }
        }
        assert!(
            !reappear.key.contains("evt-alpha") && !reappear.key.contains("zoom"),
            "reminder key leaks no id or url"
        );
        let replacement = &out[actions.len() + 2];
        assert_eq!(
            (
                replacement.title.as_str(),
                replacement.start,
                replacement.phase.as_str(),
                replacement.wake
            ),
            ("Alpha", repl_start, "ready", Some(repl_expiry)),
            "replacement same-id occurrence is not suppressed"
        );
        let gone = &out[actions.len() + 3];
        assert_eq!(
            (gone.title.as_str(), gone.wake),
            ("", None),
            "replacement hides at its expiry"
        );
    })
    // PBT_PROFILE=nightly outranks .runs() with 1000 cases.
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
