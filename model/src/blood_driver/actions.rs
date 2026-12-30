//! D3 A7: generated scenarios vs the real driver (pending shortcuts,
//! actions menu, Escape-first, reopen, 1.3s copy-HUD deadline).

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

#[derive(Clone, Debug, Default, Deserialize)]
struct Out {
    state: String,
    generation: u64,
    selected: Option<String>,
    launched: Option<String>,
    focus: Option<String>,
    error: Option<String>,
    action_index: Option<u64>,
    revealed: Option<String>,
    copied: Option<String>,
    #[serde(default)]
    query: String,
    hud: Option<String>,
}

const QUERIES: [(&str, &str); 4] = [
    ("term", "Terminal"),
    ("calc", "Calculator"),
    ("notes", "Notes"),
    ("calen", "Calendar"),
];
const BASE_NS: u64 = 2_000_000_000;
type Fx<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>);
const NOFX: Fx<'static> = (None, None, None);
type Brief<'a> = (
    &'a str,
    Fx<'a>,
    &'a str,
    Option<&'a str>,
    Option<u64>,
    Option<&'a str>,
);

fn brief<'a>(o: &'a Out) -> Brief<'a> {
    (
        o.state.as_str(),
        (
            o.launched.as_deref(),
            o.revealed.as_deref(),
            o.copied.as_deref(),
        ),
        o.query.as_str(),
        o.selected.as_deref(),
        o.action_index,
        o.hud.as_deref(),
    )
}
fn chosen<'a>(path: &'a str, idx: u64, sel: &'a str, q: &'a str) -> Brief<'a> {
    match idx {
        0 => (HIDDEN, (Some(path), None, None), "", None, None, None),
        1 => (HIDDEN, (None, Some(path), None), "", None, None, None),
        _ => (
            CURRENT,
            (None, None, Some(path)),
            q,
            Some(sel),
            None,
            Some("Copied"),
        ),
    }
}
fn ev(event: &str) -> Value {
    serde_json::json!({ "event": event })
}
fn ev_text(event: &str, text: &str) -> Value {
    serde_json::json!({ "event": event, "text": text })
}
fn req(d: &mut Driver, v: Value) -> Out {
    let o: Out = d.request(v).expect("driver request");
    assert_eq!(o.error, None);
    let f = brief(&o).1;
    assert!((f.0.is_some() as u32 + f.1.is_some() as u32 + f.2.is_some() as u32) <= 1);
    o
}

#[tear_pbt::test]
fn blood_driver_actions_scenarios() {
    property(
        (
            gens::usize_range(0..=3usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=5usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=7usize),
        ),
        |_cx, (q1i, q2off, pend, menu, pick, steps, flags)| {
            let (reveal, fail, up) = (flags & 1 == 1, flags & 2 == 2, flags & 4 == 4);
            let (q1, s1) = QUERIES[q1i];
            let (q2, s2) = QUERIES[(q1i + 1 + q2off) % 4];
            let (p1, p2) = (format!("/Applications/{s1}.app"), format!("/Applications/{s2}.app"));
            let (sel1, sel2) = (format!("apps/{p1}"), format!("apps/{p2}"));
            let sc = if reveal { "cmd+enter" } else { "cmd+shift+c" };
            let mut d = Driver::open().expect("open driver");
            let show = req(&mut d, ev("hotkey"));
            assert_eq!(brief(&show), (WAITING, NOFX, "", None, None, None));
            let e1 = req(&mut d, ev_text("type", q1));
            assert_eq!(brief(&e1), (WAITING, NOFX, q1, None, None, None));
            let armed = req(&mut d, ev_text("shortcut", sc));
            assert_eq!(brief(&armed), (WAITING, NOFX, q1, None, None, None));
            assert_eq!(armed.generation, e1.generation);
            let setup: Out = match pend {
                0 => {
                    let e2 = req(&mut d, ev_text("type", q2));
                    assert_eq!(brief(&e2), (WAITING, NOFX, q2, None, None, None));
                    let stale = req(&mut d, serde_json::json!({"event": "reply", "generation": e1.generation}));
                    assert_eq!(brief(&stale), (WAITING, NOFX, q2, None, None, None));
                    assert_eq!(stale.generation, e2.generation);
                    req(&mut d, serde_json::json!({"event": "reply", "generation": e2.generation}))
                }
                1 => {
                    let stale = req(&mut d, serde_json::json!({"event": "reply", "generation": show.generation}));
                    assert_eq!(brief(&stale), (WAITING, NOFX, q1, None, None, None));
                    let fired = req(&mut d, serde_json::json!({"event": "reply", "generation": e1.generation}));
                    let want = chosen(&p1, if reveal { 1 } else { 2 }, &sel1, q1);
                    assert_eq!(brief(&fired), want);
                    let dup = req(&mut d, serde_json::json!({"event": "reply", "generation": e1.generation}));
                    let mut want = want;
                    want.1 = NOFX;
                    assert_eq!(brief(&dup), want);
                    if fired.state == HIDDEN {
                        let s = req(&mut d, ev("hotkey"));
                        assert_eq!(brief(&s), (WAITING, NOFX, "", None, None, None));
                    }
                    let e2 = req(&mut d, ev_text("type", q2));
                    assert_eq!(brief(&e2), (WAITING, NOFX, q2, fired.selected.as_deref(), None, None));
                    req(&mut d, serde_json::json!({"event": "reply", "generation": e2.generation}))
                }
                _ => {
                    let e2 = req(&mut d, ev_text("type", "xyz"));
                    assert_eq!(brief(&e2), (WAITING, NOFX, "xyz", None, None, None));
                    let a2 = req(&mut d, ev_text("shortcut", "cmd+enter"));
                    assert_eq!(brief(&a2), (WAITING, NOFX, "xyz", None, None, None));
                    let cur = req(&mut d, serde_json::json!({"event": "reply", "generation": e2.generation}));
                    assert_eq!(brief(&cur), (CURRENT, NOFX, "xyz", None, None, None));
                    let e3 = req(&mut d, ev_text("type", q2));
                    assert_eq!(brief(&e3), (WAITING, NOFX, q2, None, None, None));
                    req(&mut d, serde_json::json!({"event": "reply", "generation": e3.generation}))
                }
            };
            assert_eq!(brief(&setup), (CURRENT, NOFX, q2, Some(sel2.as_str()), None, None));
            let opened = req(&mut d, ev("actions"));
            assert_eq!(brief(&opened), (CURRENT, NOFX, q2, Some(sel2.as_str()), Some(0), None));
            let mut idx: u64 = 0;
            for _ in 0..steps {
                let o = req(&mut d, ev(if up { "up" } else { "down" }));
                idx = if up { (idx + 2) % 3 } else { (idx + 1) % 3 };
                assert_eq!(brief(&o), (CURRENT, NOFX, q2, Some(sel2.as_str()), Some(idx), None));
            }
            match menu {
                0 => {
                    let o = req(&mut d, serde_json::json!({"event": "pick_action", "index": pick as u64}));
                    assert_eq!(brief(&o), chosen(&p2, pick as u64, &sel2, q2));
                    let a = req(&mut d, serde_json::json!({"event": "tick", "now_ns": 0}));
                    assert_eq!((brief(&a).0, brief(&a).1), (brief(&o).0, NOFX));
                }
                1 => {
                    let o = req(&mut d, ev("escape"));
                    assert_eq!(brief(&o), (CURRENT, NOFX, q2, Some(sel2.as_str()), None, None));
                    assert_eq!(o.focus, None);
                    let o = req(&mut d, ev("escape"));
                    assert_eq!(brief(&o), (HIDDEN, NOFX, "", None, None, None));
                    assert_eq!(o.focus.as_deref(), Some("previous_app"));
                    let o = req(&mut d, ev("hotkey"));
                    assert_eq!(brief(&o), (WAITING, NOFX, "", None, None, None));
                    let t = req(&mut d, ev_text("type", q1));
                    assert_eq!(brief(&t), (WAITING, NOFX, q1, None, None, None));
                    let o = req(&mut d, serde_json::json!({"event": "reply", "generation": t.generation}));
                    assert_eq!(brief(&o), (CURRENT, NOFX, q1, Some(sel1.as_str()), None, None));
                }
                2 => {
                    let o = req(&mut d, ev_text("shortcut", sc));
                    assert_eq!(brief(&o), chosen(&p2, if reveal { 1 } else { 2 }, &sel2, q2));
                    let a = req(&mut d, serde_json::json!({"event": "tick", "now_ns": 0}));
                    assert_eq!((brief(&a).0, brief(&a).1), (brief(&o).0, NOFX));
                }
                3 => {
                    let o = req(&mut d, ev("open"));
                    assert_eq!(brief(&o), (CURRENT, NOFX, q2, Some(sel2.as_str()), Some(idx), None));
                    let o = req(&mut d, serde_json::json!({"event": "pick_action", "index": 1}));
                    assert_eq!(brief(&o), chosen(&p2, 1, &sel2, q2));
                }
                4 => {
                    let o = req(&mut d, serde_json::json!({
                        "event": "pick_action", "index": 2, "now_ns": BASE_NS, "fail_copy": fail,
                    }));
                    let want = if fail {
                        (CURRENT, NOFX, q2, Some(sel2.as_str()), None, Some("Clipboard write failed"))
                    } else {
                        chosen(&p2, 2, &sel2, q2)
                    };
                    assert_eq!(brief(&o), want);
                    let b = req(&mut d, serde_json::json!({"event": "tick", "now_ns": BASE_NS + 1_299_999_999}));
                    let mut want = brief(&o);
                    want.1 = NOFX;
                    assert_eq!(brief(&b), want);
                    let a = req(&mut d, serde_json::json!({"event": "tick", "now_ns": BASE_NS + 1_300_000_000}));
                    let want = if fail {
                        (CURRENT, NOFX, q2, Some(sel2.as_str()), None, None)
                    } else {
                        (HIDDEN, NOFX, "", None, None, None)
                    };
                    assert_eq!(brief(&a), want);
                }
                _ => {
                    let o = req(&mut d, ev("enter"));
                    assert_eq!(brief(&o), chosen(&p2, idx, &sel2, q2));
                    let a = req(&mut d, serde_json::json!({"event": "tick", "now_ns": 0}));
                    assert_eq!((brief(&a).0, brief(&a).1), (brief(&o).0, NOFX));
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ClipboardStepOut {
    #[serde(default)]
    outcome: String,
    #[serde(default)]
    posts: u64,
    #[serde(default)]
    prompts: u64,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    ticket: bool,
    #[serde(default)]
    due_ns: u64,
    #[serde(default)]
    pid: i32,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ClipboardOut {
    #[serde(default)]
    steps: Vec<ClipboardStepOut>,
    #[serde(default)]
    error: Option<String>,
}

// Stateful clipboard scenarios over the real Panel executor:
// capture/frontmost/change/trust/paste/copy/fire steps against the
// fake layer, asserting only on actual posts, prompts, revision,
// and ticket state reported per step (no mirrored executor logic).
// Stateful clipboard scenarios over the real Panel executor. Every
// run starts capture+paste, applies generated intervening changes
// (focus, external revision, trust, copy, recapture, early fires),
// then fires at/after the due time. Assertions are on actual
// posts/prompts/revision/ticket only: a clean ticket at/after due
// MUST post exactly once (an always-false post fails), and any
// blocker since the posted paste must prevent it.
#[tear_pbt::test]
fn blood_driver_clipboard_scenarios() {
    property(
        gens::vec(gens::usize_range(0..=11usize), 0..=8usize),
        |_cx, middle: Vec<usize>| {
            let mut codes: Vec<usize> = vec![0, 7];
            codes.extend(middle.iter().copied());
            codes.push(10);
            let steps: Vec<Value> = codes
                .iter()
                .map(|c| match c {
                    0 => serde_json::json!({ "op": "capture" }),
                    1 => serde_json::json!({ "op": "frontmost", "pid": 4242 }),
                    2 => serde_json::json!({ "op": "frontmost", "pid": 9999 }),
                    3 => serde_json::json!({ "op": "change", "value": 77 }),
                    4 => serde_json::json!({ "op": "change", "value": 78 }),
                    5 => serde_json::json!({ "op": "trust", "value": 1 }),
                    6 => serde_json::json!({ "op": "trust", "value": 0 }),
                    7 => serde_json::json!({ "op": "paste" }),
                    8 => serde_json::json!({ "op": "copy" }),
                    9 => serde_json::json!({ "op": "fire", "value": 30_000_000u64 }),
                    10 => serde_json::json!({ "op": "fire", "value": 70_000_000u64 }),
                    _ => serde_json::json!({ "op": "capture" }),
                })
                .collect();
            let mut d = Driver::open().expect("open driver");
            let out: ClipboardOut = d
                .request(serde_json::json!({
                    "event": "clipboard",
                    "now_ns": BASE_NS,
                    "clipboard_steps": steps,
                }))
                .expect("clipboard request");
            assert_eq!(out.error, None);
            assert_eq!(out.steps.len(), codes.len());
            assert_eq!(out.steps[1].outcome, "posted", "prefix paste must ticket");
            let mut clock: u64 = BASE_NS;
            let mut posts_so_far: u64 = 0;
            let mut paste_count: u64 = 0;
            let mut scripted_pid: i32 = 4242;
            let mut scripted_change: u64 = 77;
            let mut scripted_trust = true;
            let mut ticket_pid: i32 = 0;
            for (i, step) in out.steps.iter().enumerate() {
                let op = codes[i];
                assert!(step.prompts <= 1, "prompt-once violated at step {i}");
                assert!(
                    step.revision == 0 || step.revision == 77,
                    "unexpected revision at step {i}"
                );
                assert!(step.posts >= posts_so_far, "posts regressed at step {i}");
                match op {
                    2 => scripted_pid = 9999,
                    1 => scripted_pid = 4242,
                    4 => scripted_change = 78,
                    3 => scripted_change = 77,
                    6 => scripted_trust = false,
                    5 => scripted_trust = true,
                    _ => {}
                }
                if op == 7 {
                    paste_count += 1;
                    if step.outcome == "posted" {
                        assert!(step.ticket, "posted paste must leave a ticket at step {i}");
                        ticket_pid = step.pid;
                        scripted_change = 77;
                    } else {
                        assert!(
                            !step.ticket,
                            "refused paste must clear the prior ticket at step {i}"
                        );
                    }
                }
                if (9..=10).contains(&op) {
                    clock += if op == 9 { 30_000_000 } else { 70_000_000 };
                    let prev = &out.steps[i - 1];
                    let due_reached = prev.ticket && clock >= prev.due_ns;
                    let blocked =
                        scripted_pid != ticket_pid || scripted_change != 77 || !scripted_trust;
                    if due_reached && !blocked {
                        assert_eq!(
                            step.posts,
                            posts_so_far + 1,
                            "clean ticket at due must post exactly once at step {i}"
                        );
                    } else {
                        assert_eq!(
                            step.posts, posts_so_far,
                            "posts unchanged when not due, no ticket, or blocked at step {i}"
                        );
                    }
                } else {
                    assert_eq!(
                        step.posts, posts_so_far,
                        "post only on fire steps at step {i}"
                    );
                }
                assert!(
                    step.posts <= paste_count,
                    "posts cannot exceed pastes at step {i}"
                );
                if op == 0 || op == 8 || op == 11 {
                    assert!(
                        !step.ticket,
                        "capture/copy must leave no ticket at step {i}"
                    );
                }
                if step.ticket {
                    assert!(
                        step.due_ns >= BASE_NS,
                        "ticket due before base clock at step {i}"
                    );
                }
                posts_so_far = step.posts;
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn cs(op: &str, value: u64) -> Value {
    if value == 0 {
        serde_json::json!({ "op": op })
    } else {
        serde_json::json!({ "op": op, "value": value })
    }
}

const INTERVAL_NS: u64 = 250_000_000;

// Capture-watcher blocks over the real Panel watcher on the fake
// pasteboard copy writes share. Each generated block carries the
// steps and expected queued/absent outcome per step: disabled
// (watch 0/2/3, fresh change, sample, re-enable, immediate prime,
// next fresh change), enabled (fresh change, same-enabled watch,
// pre-beat split, remaining time, duplicate), or own (copy
// observed at revision 77, change 77, sample, next fresh change).
// External revisions increase monotonically from 78; the upfront
// prime at revision 5 and own-write sample run before any of them,
// so the own-write suppression is isolated from the baseline. An
// outage block instead drops the baseline with a zero sample: the
// returning revision is silent, the next change emitted.
#[tear_pbt::test]
fn blood_driver_clipboard_watcher_scenarios() {
    property(
        gens::vec(
            gens::tuple((gens::usize_range(0..=3usize), gens::usize_range(0..=2usize))),
            1..=6usize,
        ),
        |_cx, blocks| {
            let mut steps: Vec<Value> = vec![
                cs("watch", 1),
                cs("change", 5),
                cs("sample", 0),
                cs("copy", 0),
                cs("change", 77),
                cs("sample", INTERVAL_NS),
            ];
            let mut want: Vec<String> = ["", "", "none", "copied", "", "none"]
                .map(String::from)
                .into();
            let mut fresh: u64 = 78;
            for (kind, param) in &blocks {
                match kind {
                    0 => {
                        let (gap, next) = (fresh, fresh + 1);
                        fresh += 2;
                        steps.extend([
                            cs("watch", [0, 2, 3][*param]),
                            cs("change", gap),
                            cs("sample", INTERVAL_NS),
                            cs("watch", 1),
                            cs("sample", 0),
                            cs("change", next),
                            cs("sample", INTERVAL_NS),
                        ]);
                        want.extend(
                            ["", "", "none", "", "none", "", &format!("changed:{next}")]
                                .map(String::from),
                        );
                    }
                    1 => {
                        let split = [0, 1, INTERVAL_NS - 1][*param];
                        let rev = fresh;
                        fresh += 1;
                        steps.extend([
                            cs("change", rev),
                            cs("watch", 1),
                            cs("sample", split),
                            cs("sample", INTERVAL_NS - split),
                            cs("sample", INTERVAL_NS),
                        ]);
                        want.extend(
                            ["", "", "none", &format!("changed:{rev}"), "none"].map(String::from),
                        );
                    }
                    3 => {
                        let (gap, next) = (fresh, fresh + 1);
                        fresh += 2;
                        if *param == 0 {
                            // Cold prime: re-enable at revision 0 and
                            // sample 0 before any valid baseline.
                            steps.extend([
                                cs("watch", 0),
                                cs("change", 0),
                                cs("watch", 1),
                                cs("sample", 0),
                            ]);
                            want.extend(["", "", "", "none"].map(String::from));
                        } else {
                            steps.extend([cs("change", 0), cs("sample", INTERVAL_NS)]);
                            want.extend(["", "none"].map(String::from));
                        }
                        steps.extend([
                            cs("change", gap),
                            cs("sample", INTERVAL_NS),
                            cs("change", next),
                            cs("sample", INTERVAL_NS),
                        ]);
                        want.extend(["", "none", "", &format!("changed:{next}")].map(String::from));
                    }
                    _ => {
                        let rev = fresh;
                        fresh += 1;
                        steps.extend([
                            cs("copy", 0),
                            cs("change", 77),
                            cs("sample", INTERVAL_NS),
                            cs("change", rev),
                            cs("sample", INTERVAL_NS),
                        ]);
                        want.extend(
                            ["copied", "", "none", "", &format!("changed:{rev}")].map(String::from),
                        );
                    }
                }
            }
            let mut d = Driver::open().expect("open driver");
            let out: ClipboardOut = d
                .request(serde_json::json!({
                    "event": "clipboard",
                    "now_ns": 0,
                    "clipboard_steps": steps,
                }))
                .expect("clipboard request");
            assert_eq!(out.error, None);
            assert_eq!(out.steps.len(), want.len());
            for (i, (got, want)) in out.steps.iter().zip(&want).enumerate() {
                assert_eq!(&got.outcome, want, "step {i}");
                assert!(
                    got.revision == 0 || got.revision == 77,
                    "step {i} own revision"
                );
                if want == "copied" {
                    assert_eq!(got.revision, 77, "step {i} own revision after copy");
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
