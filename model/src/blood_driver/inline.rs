//! D3 inline-args property: stable seed, a variable middle band, then
//! targeted situations (refresh survival, deferred Tab, required
//! validation, primary vs secondary, popup Enter, escape/hide).
//! Assertions are per-phase adjacent invariants, not a full oracle.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

#[derive(Clone, Debug, Deserialize)]
struct StepOut {
    visible: bool,
    focus: Option<u64>,
    required_len: u64,
    required_error: bool,
    popup: bool,
    activation: Option<u64>,
    args: Vec<String>,
}
#[derive(Deserialize)]
struct Out {
    steps: Vec<StepOut>,
}

fn drop_val(variant: usize) -> &'static str {
    if variant == 2 { "a" } else { "" }
}

#[tear_pbt::test]
fn blood_driver_inline_sequences() {
    let mid_gen = gens::vec(
        gens::tuple((gens::usize_range(0..=4usize), gens::usize_range(0..=2usize))),
        1..=3usize,
    );
    let sequence = gens::tuple((mid_gen, gens::bool(), gens::usize_range(1..=2usize)));
    property(sequence, |_cx, (mid, same_survival, vdiff)| {
        let mut steps: Vec<(&str, &str, u64)> = vec![
            ("show", "", 0),
            ("reply_current", "", 0),
            ("tab", "", 0),
            ("text", "x", 0),
        ];
        let mid_names = ["edit", "refresh", "reply_stale", "tab", "shift_tab"];
        let mid_start = steps.len();
        for &(op, v) in &mid {
            steps.push((mid_names[op], if op == 0 { "x" } else { "" }, v as u64));
        }
        let mid_end = steps.len();
        steps.push(("edit", "x", 0));
        let i_stale = steps.len();
        steps.push(("reply_stale", "", vdiff as u64));
        let i_survive = steps.len();
        let cur_variant = if same_survival { 0 } else { vdiff };
        steps.push(("reply_current", "", cur_variant as u64));
        let i_restore = steps.len();
        steps.push(("text", "x", 0));
        let i_shift = steps.len();
        steps.push(("shift_tab", "", 0));
        steps.push(("edit", "x", 0));
        steps.push(("tab", "", 0));
        let i_defreply = steps.len();
        steps.push(("reply_current", "", cur_variant as u64));
        steps.push(("text", "", 0));
        let i_fail = steps.len();
        steps.push(("accept", "", 0));
        steps.push(("text", "x", 0));
        let i_ok = steps.len();
        steps.push(("accept", "", 0));
        steps.push(("text", "x", 0));
        let i_shortcut = steps.len();
        steps.push(("shortcut", "", 0));
        let i_popup_tab = steps.len();
        steps.push(("tab", "", 0));
        let i_popup_accept = steps.len();
        steps.push(("accept", "", 0));
        let i_escape = steps.len();
        steps.push(("escape", "", 0));
        let i_hide = steps.len();
        steps.push(("hide", "", 0));

        let sent: Vec<serde_json::Value> = steps
            .iter()
            .map(|&(e, t, i)| serde_json::json!({"edit": e, "text": t, "index": i}))
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: Out = d
            .request(serde_json::json!({"event": "inline", "inline_steps": sent}))
            .expect("inline request");
        assert_eq!(out.steps.len(), steps.len());
        for r in &out.steps {
            assert!(
                r.args
                    .iter()
                    .all(|x| matches!(x.as_str(), "x" | "a" | "b" | ""))
            );
            if let Some(act) = r.activation {
                assert!(act <= 1 && (act == 0 || r.args.is_empty()));
            }
            if r.popup {
                assert_eq!(r.focus, Some(1));
            }
            if !r.visible {
                assert_eq!(
                    (r.focus, r.required_len, r.required_error, r.popup),
                    (None, 0, false, false)
                );
            }
        }
        let s = |i: usize| &out.steps[i];
        assert_eq!(
            (s(1).visible, s(1).focus, s(1).activation),
            (true, None, None)
        );
        assert_eq!(
            (s(2).focus, s(3).focus, s(3).required_len),
            (Some(0), Some(0), 1)
        );
        let mut prev_len = s(3).required_len;
        for r in &out.steps[mid_start..mid_end] {
            assert_eq!(
                (r.visible, r.required_len, r.required_error, r.activation),
                (true, prev_len, false, None)
            );
            prev_len = r.required_len;
        }
        assert_eq!(
            (s(i_stale).required_len, s(i_stale).activation),
            (prev_len, None)
        );
        if same_survival {
            assert_eq!(
                (s(i_survive).required_len, s(i_survive).activation),
                (1, None)
            );
        } else {
            assert_eq!(
                (
                    s(i_survive).focus,
                    s(i_survive).required_len,
                    s(i_survive).required_error,
                    s(i_survive).popup
                ),
                (None, 0, false, false)
            );
        }
        assert_eq!(
            (s(i_restore).focus, s(i_restore).required_len),
            (Some(0), 1)
        );
        assert_eq!((s(i_shift).focus, s(i_shift).required_len), (None, 1));
        assert_eq!(
            (s(i_defreply).focus, s(i_defreply).required_len),
            (Some(0), 1)
        );
        assert_eq!(
            (
                s(i_fail).activation,
                s(i_fail).required_error,
                s(i_fail).focus
            ),
            (None, true, Some(0))
        );
        assert_eq!(s(i_ok).activation, Some(0));
        assert!(
            s(i_ok).args.len() == 2
                && s(i_ok).args[0] == "x"
                && s(i_ok).args[1] == drop_val(cur_variant)
        );
        assert_eq!(
            (s(i_ok).focus, s(i_ok).required_len, s(i_ok).required_error),
            (None, 0, false)
        );
        assert_eq!(
            (
                s(i_shortcut).activation,
                s(i_shortcut).required_len,
                s(i_shortcut).focus
            ),
            (Some(1), 1, Some(0))
        );
        assert!(s(i_shortcut).args.is_empty());
        assert_eq!(
            (s(i_popup_tab).focus, s(i_popup_tab).popup),
            (Some(1), true)
        );
        assert_eq!(
            (
                s(i_popup_accept).activation,
                s(i_popup_accept).popup,
                s(i_popup_accept).focus,
                s(i_popup_accept).required_len
            ),
            (None, false, Some(1), 1)
        );
        assert!(s(i_popup_accept).args.is_empty() && !s(i_popup_accept).required_error);
        assert_eq!(
            (
                s(i_escape).visible,
                s(i_escape).focus,
                s(i_escape).required_len
            ),
            (true, None, 0)
        );
        assert_eq!(
            (s(i_hide).visible, s(i_hide).focus, s(i_hide).required_len),
            (false, None, 0)
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
