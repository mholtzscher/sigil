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
