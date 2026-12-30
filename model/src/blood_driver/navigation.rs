//! D3 navigation property: stable seed, variable middle band, then
//! targeted phases — protected-query mask edits with exact synthetic
//! content, preview install/hold, child pop restore, exact-Host retire,
//! and form multiline/epoch/submit behavior through Panel.handle.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

#[derive(Clone, Debug, Deserialize)]
struct StepOut {
    visible: bool,
    depth: u64,
    frame_id: Option<u64>,
    frame_host: Option<String>,
    selected: Option<String>,
    preview_installed: bool,
    preview_visible: bool,
    accepted: bool,
    activation: Option<String>,
    query: String,
    rev: u64,
    caret: u64,
    anchor: u64,
    protected: bool,
    mode: String,
    form_value: String,
    form_focus: Option<u64>,
    form_caret: u64,
    form_anchor: u64,
    form_epoch: u64,
    submit_pending: bool,
}
#[derive(Deserialize)]
struct Out {
    steps: Vec<StepOut>,
}

fn push(sent: &mut Vec<serde_json::Value>, v: serde_json::Value) -> usize {
    let i = sent.len();
    sent.push(v);
    i
}

#[tear_pbt::test]
fn blood_driver_navigation_sequences() {
    const TOKENS: [&str; 7] = ["x", "\u{e9}", "e\u{301}", "\u{1f600}", "\u{2022}", "ab", ""];
    let mid_gen = gens::vec(
        gens::tuple((gens::usize_range(0..=5usize), gens::usize_range(0..=1usize))),
        1..=3usize,
    );
    let sequence = gens::tuple((
        mid_gen,
        gens::bool(),
        gens::usize_range(0..=6usize),
        gens::usize_range(0..=6usize),
        gens::usize_range(0..=6usize),
        gens::usize_range(0..=6usize),
    ));
    property(sequence, |_cx, (mid, repeat_first, tpi, tsi, poi, ri)| {
        let (p_tok, s_tok, x_tok, r_tok) = (TOKENS[tpi], TOKENS[tsi], TOKENS[poi], TOKENS[ri]);
        let (plen, slen, postlen, replen) = (
            p_tok.chars().count() as u64,
            s_tok.chars().count() as u64,
            x_tok.chars().count() as u64,
            r_tok.chars().count() as u64,
        );
        let total = plen + slen + postlen;
        let after_repl = plen + replen + postlen;
        let mask = |sent: &mut Vec<serde_json::Value>, edit: &str, text: &str, a: u64, c: u64, f: u64| {
            push(sent, serde_json::json!({"edit": edit, "text": text, "anchor": a, "caret": c, "frame": f}))
        };
        let form = |sent: &mut Vec<serde_json::Value>, edit: &str, text: &str, a: u64, c: u64, index: u64| {
            push(sent, serde_json::json!({"edit": edit, "text": text, "anchor": a, "caret": c, "index": index}))
        };
        let mut sent: Vec<serde_json::Value> = vec![
            serde_json::json!({"edit": "seed"}),
            serde_json::json!({"edit": "streamer", "index": 1}),
            serde_json::json!({"edit": "push", "index": 0}),
        ];
        let mid_names = ["down", "up", "poll", "hold", "hold", "release"];
        let mid_start = sent.len();
        for &(op, v) in &mid {
            let index = if op == 3 { 0 } else if op == 4 { 1 } else { v as u64 };
            push(&mut sent, serde_json::json!({"edit": mid_names[op], "index": index}));
        }
        let mid_end = sent.len();
        push(&mut sent, serde_json::json!({"edit": "pop"}));
        let i_push = push(&mut sent, serde_json::json!({"edit": "push", "index": 0}));
        let i_t1 = mask(&mut sent, "mask_type", p_tok, 0, 0, 0);
        let i_t2 = mask(&mut sent, "mask_type", s_tok, plen, plen, 0);
        let i_t3 = mask(&mut sent, "mask_type", x_tok, plen + slen, plen + slen, 0);
        let i_sel = mask(&mut sent, "mask_select", "", plen, plen + slen, 0);
        let i_repl = mask(&mut sent, "mask_type", r_tok, plen, plen + slen, 0);
        let i_stalerev = mask(&mut sent, "mask_type", "x", plen + replen, plen + replen, 2);
        let i_mchild = push(&mut sent, serde_json::json!({"edit": "push", "index": 1}));
        let i_mpop = push(&mut sent, serde_json::json!({"edit": "pop"}));
        let i_staleframe = mask(&mut sent, "mask_type", "x", 0, 0, 3);
        let i_mdown = push(&mut sent, serde_json::json!({"edit": "down"}));
        let i_mtype = mask(&mut sent, "mask_type", "x", plen + replen, plen + replen, 0);
        let i_mup = push(&mut sent, serde_json::json!({"edit": "up"}));
        let i_mhide = push(&mut sent, serde_json::json!({"edit": "hide"}));
        let i_mseed = push(&mut sent, serde_json::json!({"edit": "seed"}));
        let i_mpush = push(&mut sent, serde_json::json!({"edit": "push", "index": 0}));
        let i_qpush = push(&mut sent, serde_json::json!({"edit": "push_ml"}));
        let i_qedit = push(&mut sent, serde_json::json!({"edit": "qedit", "text": format!("{p_tok}{s_tok}{x_tok}")}));
        let i_qsel = push(&mut sent, serde_json::json!({"edit": "qselect", "anchor": plen, "caret": plen + slen}));
        let i_qshift = push(&mut sent, serde_json::json!({"edit": "qshift_enter"}));
        let i_qtype = push(&mut sent, serde_json::json!({"edit": "qtype", "text": r_tok, "anchor": plen + 1, "caret": plen + 1}));
        let i_qcmd = push(&mut sent, serde_json::json!({"edit": "qcmd_enter"}));
        push(&mut sent, serde_json::json!({"edit": "qticket"}));
        let i_qedit2 = push(&mut sent, serde_json::json!({"edit": "qedit", "text": format!("{p_tok}\n{x_tok}")}));
        let i_qstale = push(&mut sent, serde_json::json!({"edit": "qpoll", "text": "stale"}));
        push(&mut sent, serde_json::json!({"edit": "qticket"}));
        let i_qpoll = push(&mut sent, serde_json::json!({"edit": "qpoll", "text": format!("{p_tok}\n{s_tok}\n{x_tok}")}));
        push(&mut sent, serde_json::json!({"edit": "qticket"}));
        let i_qchild = push(&mut sent, serde_json::json!({"edit": "push", "index": 1}));
        let i_qpop = push(&mut sent, serde_json::json!({"edit": "pop"}));
        let i_qlate = push(&mut sent, serde_json::json!({"edit": "qpoll", "text": "late"}));
        // Real .Query paste through paste_text on the generated
        // tokens: LF/CRLF/CR separators in the raw text must land
        // as plain LF. That order keeps an empty token from fusing
        // a CR before an LF into one CRLF, so the normalized text
        // keeps one LF per separator. The bar step carries a
        // mid-text selection the whole-input replace must ignore;
        // the editor step pastes over the exact middle token only.
        let pasted_bar_raw = format!("{p_tok}\n{s_tok}\r\n{x_tok}\r{r_tok}");
        let pasted_bar = format!("{p_tok}\n{s_tok}\n{x_tok}\n{r_tok}");
        let i_qedit3 = push(&mut sent, serde_json::json!({"edit": "qedit", "text": format!("{p_tok}{s_tok}{x_tok}")}));
        let i_qpaste_bar = push(&mut sent, serde_json::json!({"edit": "qpaste", "text": pasted_bar_raw, "anchor": plen, "caret": plen + slen, "frame": 0}));
        let i_qpaste_stale = push(&mut sent, serde_json::json!({"edit": "qpaste", "text": pasted_bar_raw.clone(), "anchor": plen, "caret": plen + slen, "frame": 2}));
        let i_qpshift = push(&mut sent, serde_json::json!({"edit": "qshift_enter"}));
        let i_qpsel = push(&mut sent, serde_json::json!({"edit": "qselect", "anchor": plen + 1, "caret": plen + 1 + slen}));
        let pasted_ed_raw = format!("{r_tok}\r\n{p_tok}");
        let pasted_ed = format!("{r_tok}\n{p_tok}");
        let i_qpaste_ed = push(&mut sent, serde_json::json!({"edit": "qpaste", "text": pasted_ed_raw.clone(), "anchor": plen + 1, "caret": plen + 1 + slen, "frame": 0}));
        let i_qpaste_ed_stale = push(&mut sent, serde_json::json!({"edit": "qpaste", "text": pasted_ed_raw, "anchor": plen + 1, "caret": plen + 1 + slen, "frame": 2}));
        let i_qpop2 = push(&mut sent, serde_json::json!({"edit": "pop"}));
        let i_wrong = push(&mut sent, serde_json::json!({"edit": "set_preview_wrong"}));
        let i_set = push(&mut sent, serde_json::json!({"edit": "set_preview"}));
        let i_repeat = if repeat_first { Some(push(&mut sent, serde_json::json!({"edit": "hold", "index": 1}))) } else { None };
        let i_hold = push(&mut sent, serde_json::json!({"edit": "hold", "index": 0}));
        let i_poll = push(&mut sent, serde_json::json!({"edit": "poll"}));
        let i_release = push(&mut sent, serde_json::json!({"edit": "release"}));
        let i_hold2 = push(&mut sent, serde_json::json!({"edit": "hold", "index": 0}));
        let i_down = push(&mut sent, serde_json::json!({"edit": "down"}));
        let i_hold_plain = push(&mut sent, serde_json::json!({"edit": "hold", "index": 0}));
        let i_up = push(&mut sent, serde_json::json!({"edit": "up"}));
        let i_set2 = push(&mut sent, serde_json::json!({"edit": "set_preview"}));
        let i_hold3 = push(&mut sent, serde_json::json!({"edit": "hold", "index": 0}));
        let i_child = push(&mut sent, serde_json::json!({"edit": "push", "index": 1}));
        let i_pop = push(&mut sent, serde_json::json!({"edit": "pop"}));
        let i_replace = push(&mut sent, serde_json::json!({"edit": "replace"}));
        let i_retire = push(&mut sent, serde_json::json!({"edit": "retire_old"}));
        let i_retire2 = push(&mut sent, serde_json::json!({"edit": "retire_old"}));
        let i_push_new = push(&mut sent, serde_json::json!({"edit": "push", "index": 2}));
        let i_retire_old2 = push(&mut sent, serde_json::json!({"edit": "retire_old"}));
        let i_accept_new = push(&mut sent, serde_json::json!({"edit": "accept"}));
        let i_escape = push(&mut sent, serde_json::json!({"edit": "escape"}));
        let i_retire_new = push(&mut sent, serde_json::json!({"edit": "retire_new"}));
        let i_accept_root = push(&mut sent, serde_json::json!({"edit": "accept"}));
        let whole = format!("{p_tok}{s_tok}{x_tok}");
        let with_nl = format!("{p_tok}\n{x_tok}");
        push(&mut sent, serde_json::json!({"edit": "streamer", "index": 0}));
        let i_fpush = push(&mut sent, serde_json::json!({"edit": "push", "index": 3}));
        let i_fedit1 = form(&mut sent, "form_edit", &whole, 0, 0, 0);
        let i_fsel1 = form(&mut sent, "form_select", "", plen, plen + slen, 0);
        let i_fenter1 = push(&mut sent, serde_json::json!({"edit": "form_enter"}));
        push(&mut sent, serde_json::json!({"edit": "streamer", "index": 1}));
        let i_feditrej = form(&mut sent, "form_edit", "Q", 0, 0, 0);
        let i_freset = form(&mut sent, "form_change", &whole, 0, plen + 1 + postlen, 0);
        let i_fsel2 = form(&mut sent, "form_select", "", plen, plen + slen, 0);
        let i_fenter2 = push(&mut sent, serde_json::json!({"edit": "form_enter"}));
        let i_frefresh = form(&mut sent, "form_refresh", "", 0, 0, 0);
        let i_ftab = push(&mut sent, serde_json::json!({"edit": "form_tab"}));
        let i_frenamed = form(&mut sent, "form_refresh", "", 0, 0, 1);
        let i_fstale = form(&mut sent, "form_stale", "Q", 0, 0, 0);
        let i_fenter3 = push(&mut sent, serde_json::json!({"edit": "form_enter"}));
        let i_ftake = push(&mut sent, serde_json::json!({"edit": "form_take"}));
        let i_ftake2 = push(&mut sent, serde_json::json!({"edit": "form_take"}));
        let i_fsubmit = push(&mut sent, serde_json::json!({"edit": "form_submit"}));
        let i_fretire = push(&mut sent, serde_json::json!({"edit": "retire_old"}));
        let i_ftake3 = push(&mut sent, serde_json::json!({"edit": "form_take"}));
        let i_hide = push(&mut sent, serde_json::json!({"edit": "hide"}));
        let expected = sent.len();
        let mut d = Driver::open().expect("open driver");
        let out: Out = d.request(serde_json::json!({"event": "navigation", "navigation_steps": sent})).expect("navigation request");
        assert_eq!(out.steps.len(), expected);
        for r in &out.steps {
            assert!(r.activation.as_deref().is_none_or(|a| matches!(a, "old" | "new" | "root")));
            assert_eq!(r.frame_id.is_some(), r.depth > 0);
            if r.preview_visible || r.preview_installed {
                assert_eq!(r.selected.as_deref(), Some("emoji/s"));
            }
            if !r.visible {
                assert_eq!((r.depth, r.selected.as_deref(), r.query.as_str()), (0, None, ""));
            }
        }
        let s = |i: usize| &out.steps[i];
        assert_eq!((s(0).visible, s(0).depth, s(0).selected.as_deref(), s(0).query.as_str()), (true, 0, Some("apps/a"), ""));
        assert_eq!((s(2).accepted, s(2).depth, s(2).frame_host.as_deref(), s(2).selected.as_deref()), (true, 1, Some("old"), Some("emoji/s")));
        for r in &out.steps[mid_start..mid_end] {
            assert_eq!((r.visible, r.depth, r.preview_installed, r.preview_visible, r.activation.as_deref()), (true, 1, false, false, None));
        }
        assert_eq!((s(i_push).accepted, s(i_push).depth, s(i_push).selected.as_deref(), s(i_push).query.as_str()), (true, 1, Some("emoji/s"), ""));
        assert_eq!((s(i_t1).accepted, s(i_t1).query.as_str(), s(i_t1).caret, s(i_t1).anchor, s(i_t1).protected), (true, p_tok, plen, plen, true));
        assert_eq!((s(i_t2).query.as_str(), s(i_t2).caret), (format!("{p_tok}{s_tok}").as_str(), plen + slen));
        assert_eq!((s(i_t3).query.as_str(), s(i_t3).caret), (format!("{p_tok}{s_tok}{x_tok}").as_str(), total));
        assert_eq!((s(i_sel).anchor, s(i_sel).caret, s(i_sel).query.as_str()), (plen, plen + slen, format!("{p_tok}{s_tok}{x_tok}").as_str()));
        assert_eq!((s(i_repl).accepted, s(i_repl).query.as_str(), s(i_repl).caret), (true, format!("{p_tok}{r_tok}{x_tok}").as_str(), plen + replen));
        assert_eq!((s(i_stalerev).query.as_str(), s(i_stalerev).rev, s(i_stalerev).caret), (format!("{p_tok}{r_tok}{x_tok}").as_str(), s(i_repl).rev, plen + replen));
        assert_eq!((s(i_mchild).depth, s(i_mchild).selected.as_deref(), s(i_mchild).query.as_str()), (2, Some("emoji/c"), ""));
        assert_eq!((s(i_mpop).depth, s(i_mpop).selected.as_deref(), s(i_mpop).query.as_str(), s(i_mpop).caret), (1, Some("emoji/s"), format!("{p_tok}{r_tok}{x_tok}").as_str(), after_repl));
        assert_eq!((s(i_staleframe).query.as_str(), s(i_staleframe).rev), (format!("{p_tok}{r_tok}{x_tok}").as_str(), s(i_mpop).rev));
        assert_eq!(s(i_mdown).selected.as_deref(), Some("emoji/p"));
        assert_eq!((s(i_mtype).accepted, s(i_mtype).query.as_str(), s(i_mtype).caret), (true, format!("{p_tok}{r_tok}x{x_tok}").as_str(), plen + replen + 1));
        assert_eq!(s(i_mup).selected.as_deref(), Some("emoji/s"));
        assert_eq!((s(i_mhide).visible, s(i_mhide).query.as_str()), (false, ""));
        assert_eq!((s(i_mseed).visible, s(i_mseed).depth, s(i_mseed).selected.as_deref()), (true, 0, Some("apps/a")));
        assert_eq!((s(i_mpush).depth, s(i_mpush).protected, s(i_mpush).query.as_str(), s(i_mpush).caret), (1, true, "", 0));
        assert_eq!((s(i_qpush).accepted, s(i_qpush).depth, s(i_qpush).protected, s(i_qpush).selected.as_deref()), (true, 2, true, Some("emoji/s")));
        assert_eq!((s(i_qedit).query.as_str(), s(i_qedit).mode.as_str(), s(i_qedit).caret), (format!("{p_tok}{s_tok}{x_tok}").as_str(), "bar", total));
        assert_eq!((s(i_qsel).anchor, s(i_qsel).caret, s(i_qsel).query.as_str()), (plen, plen + slen, format!("{p_tok}{s_tok}{x_tok}").as_str()));
        assert_eq!((s(i_qshift).query.as_str(), s(i_qshift).mode.as_str(), s(i_qshift).caret), (format!("{p_tok}\n{x_tok}").as_str(), "editor", plen + 1));
        assert_eq!((s(i_qtype).query.as_str(), s(i_qtype).caret), (format!("{p_tok}\n{r_tok}{x_tok}").as_str(), plen + 1 + replen));
        assert_eq!(s(i_qcmd).mode.as_str(), "chip_edited");
        assert_eq!((s(i_qstale).accepted, s(i_qstale).query.as_str(), s(i_qstale).rev), (false, format!("{p_tok}\n{x_tok}").as_str(), s(i_qedit2).rev));
        assert_eq!((s(i_qpoll).accepted, s(i_qpoll).query.as_str(), s(i_qpoll).mode.as_str()), (true, format!("{p_tok}\n{s_tok}\n{x_tok}").as_str(), "chip_clipboard"));
        assert_eq!((s(i_qchild).depth, s(i_qchild).selected.as_deref(), s(i_qchild).query.as_str()), (3, Some("emoji/c"), ""));
        assert_eq!((s(i_qpop).depth, s(i_qpop).selected.as_deref(), s(i_qpop).query.as_str(), s(i_qpop).mode.as_str(), s(i_qpop).caret), (2, Some("emoji/s"), format!("{p_tok}\n{s_tok}\n{x_tok}").as_str(), "chip_clipboard", plen + 1 + slen + 1 + postlen));
        assert_eq!((s(i_qlate).accepted, s(i_qlate).query.as_str(), s(i_qlate).rev), (false, format!("{p_tok}\n{s_tok}\n{x_tok}").as_str(), s(i_qpop).rev));
        assert_eq!((s(i_qedit3).query.as_str(), s(i_qedit3).mode.as_str()), (whole.as_str(), "bar"));
        assert_eq!((s(i_qpaste_bar).accepted, s(i_qpaste_bar).query.as_str(), s(i_qpaste_bar).mode.as_str(), s(i_qpaste_bar).caret, s(i_qpaste_bar).anchor), (true, pasted_bar.as_str(), "chip_pasted", plen + 1 + slen + 1 + postlen + 1 + replen, plen + 1 + slen + 1 + postlen + 1 + replen));
        assert_eq!((s(i_qpaste_stale).accepted, s(i_qpaste_stale).query.as_str(), s(i_qpaste_stale).rev, s(i_qpaste_stale).caret), (false, pasted_bar.as_str(), s(i_qpaste_bar).rev, plen + 1 + slen + 1 + postlen + 1 + replen));
        assert_eq!((s(i_qpshift).query.as_str(), s(i_qpshift).mode.as_str()), (pasted_bar.as_str(), "editor"));
        assert_eq!((s(i_qpsel).anchor, s(i_qpsel).caret, s(i_qpsel).query.as_str()), (plen + 1, plen + 1 + slen, pasted_bar.as_str()));
        assert_eq!((s(i_qpaste_ed).accepted, s(i_qpaste_ed).query.as_str(), s(i_qpaste_ed).mode.as_str(), s(i_qpaste_ed).caret, s(i_qpaste_ed).anchor), (true, format!("{p_tok}\n{pasted_ed}\n{x_tok}\n{r_tok}").as_str(), "editor", plen + 1 + replen + 1 + plen, plen + 1 + replen + 1 + plen));
        assert_eq!((s(i_qpaste_ed_stale).accepted, s(i_qpaste_ed_stale).query.as_str(), s(i_qpaste_ed_stale).rev), (false, format!("{p_tok}\n{pasted_ed}\n{x_tok}\n{r_tok}").as_str(), s(i_qpaste_ed).rev));
        assert_eq!((s(i_qpop2).depth, s(i_qpop2).selected.as_deref(), s(i_qpop2).query.as_str()), (1, Some("emoji/s"), ""));
        assert_eq!((s(i_wrong).accepted, s(i_wrong).preview_installed), (false, false));
        assert_eq!((s(i_set).accepted, s(i_set).preview_installed, s(i_set).preview_visible), (true, true, false));
        if let Some(i) = i_repeat {
            assert_eq!((s(i).accepted, s(i).preview_visible, s(i).preview_installed), (false, false, true));
        }
        assert_eq!((s(i_hold).accepted, s(i_hold).preview_visible), (true, true));
        assert!(s(i_poll).preview_visible);
        assert_eq!((s(i_release).preview_visible, s(i_release).preview_installed), (false, true));
        assert!(s(i_hold2).preview_visible);
        assert_eq!((s(i_down).accepted, s(i_down).selected.as_deref(), s(i_down).preview_installed), (true, Some("emoji/p"), false));
        assert_eq!((s(i_hold_plain).accepted, s(i_hold_plain).preview_visible), (false, false));
        assert_eq!((s(i_up).selected.as_deref(), s(i_up).preview_installed), (Some("emoji/s"), false));
        assert!(s(i_set2).preview_installed && s(i_hold3).preview_visible);
        assert_eq!((s(i_child).depth, s(i_child).selected.as_deref(), s(i_child).preview_visible), (2, Some("emoji/c"), false));
        assert_eq!((s(i_pop).depth, s(i_pop).selected.as_deref(), s(i_pop).preview_installed, s(i_pop).preview_visible), (1, Some("emoji/s"), true, false));
        assert_eq!(s(i_pop).frame_id, s(i_set2).frame_id);
        assert_eq!((s(i_replace).accepted, s(i_replace).depth), (true, 1));
        assert_eq!((s(i_retire).depth, s(i_retire).frame_id, s(i_retire).selected.as_deref()), (0, None, Some("apps/a")));
        assert_eq!((s(i_retire2).accepted, s(i_retire2).depth), (false, 0));
        assert_eq!((s(i_push_new).depth, s(i_push_new).frame_host.as_deref(), s(i_push_new).selected.as_deref()), (1, Some("new"), Some("emoji/n")));
        assert_eq!((s(i_retire_old2).accepted, s(i_retire_old2).depth, s(i_retire_old2).frame_host.as_deref()), (false, 1, Some("new")));
        assert_eq!(s(i_accept_new).activation.as_deref(), Some("new"));
        assert_eq!((s(i_escape).depth, s(i_escape).visible, s(i_escape).selected.as_deref()), (0, true, Some("apps/a")));
        assert_eq!((s(i_retire_new).accepted, s(i_retire_new).depth), (false, 0));
        assert_eq!(s(i_accept_root).activation.as_deref(), Some("root"));
        assert_eq!((s(i_fpush).accepted, s(i_fpush).depth, s(i_fpush).form_focus, s(i_fpush).form_value.as_str()), (true, 1, Some(0), ""));
        assert_eq!((s(i_fedit1).form_value.as_str(), s(i_fedit1).form_caret, s(i_fedit1).form_anchor), (whole.as_str(), total, total));
        assert_eq!((s(i_fsel1).form_anchor, s(i_fsel1).form_caret, s(i_fsel1).form_value.as_str()), (plen, plen + slen, whole.as_str()));
        assert_eq!((s(i_fenter1).form_value.as_str(), s(i_fenter1).form_caret, s(i_fenter1).form_focus, s(i_fenter1).submit_pending), (with_nl.as_str(), plen + 1, Some(0), false));
        assert_eq!(s(i_feditrej).form_value.as_str(), with_nl.as_str());
        assert_eq!((s(i_freset).form_value.as_str(), s(i_freset).form_caret), (whole.as_str(), total));
        assert_eq!((s(i_fsel2).form_anchor, s(i_fsel2).form_caret), (plen, plen + slen));
        assert_eq!((s(i_fenter2).form_value.as_str(), s(i_fenter2).form_caret), (with_nl.as_str(), plen + 1));
        assert_eq!((s(i_frefresh).form_epoch, s(i_frefresh).form_value.as_str(), s(i_frefresh).form_caret), (s(i_fenter2).form_epoch + 1, with_nl.as_str(), plen + 1));
        assert_eq!(s(i_ftab).form_focus, Some(1));
        assert_eq!((s(i_frenamed).form_epoch, s(i_frenamed).form_value.as_str(), s(i_frenamed).form_focus, s(i_frenamed).form_caret), (s(i_ftab).form_epoch + 1, with_nl.as_str(), Some(1), plen + 1 + postlen));
        assert_eq!((s(i_fstale).form_value.as_str(), s(i_fstale).form_focus, s(i_fstale).form_epoch, s(i_fstale).form_caret), (with_nl.as_str(), Some(1), s(i_frenamed).form_epoch, plen + 1 + postlen));
        assert!(s(i_fenter3).submit_pending);
        assert_eq!((s(i_ftake).accepted, s(i_ftake).submit_pending), (true, false));
        assert!(!s(i_ftake2).accepted);
        assert!(s(i_fsubmit).submit_pending);
        assert_eq!((s(i_fretire).depth, s(i_fretire).selected.as_deref()), (0, Some("apps/a")));
        assert!(!s(i_ftake3).accepted);
        assert_eq!((s(i_hide).visible, s(i_hide).depth, s(i_hide).selected.as_deref()), (false, 0, None));
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn navigation_editor_undo_history() {
    const TOKENS: [&str; 7] = ["x", "\u{e9}", "e\u{301}", "\u{1f600}", "\u{2022}", "ab", ""];
    let sequence = gens::tuple((
        gens::tuple((
            gens::usize_range(0..=6usize),
            gens::usize_range(0..=6usize),
            gens::usize_range(0..=6usize),
            gens::vec(gens::usize_range(0..=5usize), 1..=3usize),
            gens::usize_range(0..=4usize),
            gens::usize_range(0..=4usize),
            gens::usize_range(0..=5usize),
            gens::usize_range(0..=5usize),
        )),
        gens::tuple((
            gens::vec(gens::usize_range(0..=5usize), 1..=3usize),
            gens::usize_range(0..=4usize),
            gens::usize_range(0..=4usize),
            gens::usize_range(0..=5usize),
        )),
    ));
    property(sequence, |_cx, ((pi, si, xi, q_app, q_undo, q_redo, q_branch, q_str), (f_app, f_undo, f_redo, f_branch))| {
        let (p_tok, s_tok, x_tok) = (TOKENS[pi], TOKENS[si], TOKENS[xi]);
        let plen = p_tok.chars().count() as u64;
        let slen = s_tok.chars().count() as u64;
        let xlen = x_tok.chars().count() as u64;
        let tlen = |i: usize| TOKENS[i].chars().count() as u64;
        let whole = format!("{p_tok}{s_tok}{x_tok}");
        let mut sent: Vec<serde_json::Value> = vec![serde_json::json!({"edit": "seed"})];
        push(&mut sent, serde_json::json!({"edit": "push_ml"}));
        push(&mut sent, serde_json::json!({"edit": "qedit", "text": whole}));
        push(&mut sent, serde_json::json!({"edit": "qselect", "anchor": plen, "caret": plen + slen}));
        let i_qopen = push(&mut sent, serde_json::json!({"edit": "qshift_enter"}));
        let mut q_app_steps = Vec::new();
        let mut cur = plen + 1;
        for &ti in &q_app {
            q_app_steps.push(push(&mut sent, serde_json::json!({"edit": "qtype", "text": TOKENS[ti], "anchor": cur, "caret": cur})));
            cur += tlen(ti);
        }
        let q_n = q_app_steps.len();
        let q_back = q_n.saturating_sub(q_undo);
        let q_undo_steps: Vec<usize> = (0..q_undo).map(|_| push(&mut sent, serde_json::json!({"edit": "qundo"}))).collect();
        let q_redo_steps: Vec<usize> = (0..q_redo).map(|_| push(&mut sent, serde_json::json!({"edit": "qredo"}))).collect();
        let q_pos = (q_back + q_redo).min(q_n);
        let q_caret = plen + 1 + q_app[..q_pos].iter().map(|&i| tlen(i)).sum::<u64>();
        let i_qbranch = push(&mut sent, serde_json::json!({"edit": "qtype", "text": TOKENS[q_branch], "anchor": q_caret, "caret": q_caret}));
        let i_qbranch_redo = push(&mut sent, serde_json::json!({"edit": "qredo"}));
        let i_qstr_on = push(&mut sent, serde_json::json!({"edit": "streamer", "index": 1}));
        let i_qstr_undo = push(&mut sent, serde_json::json!({"edit": "qundo"}));
        let q_str_caret = q_caret + tlen(q_branch);
        let i_qstr_type = push(&mut sent, serde_json::json!({"edit": "qtype", "text": TOKENS[q_str], "anchor": q_str_caret, "caret": q_str_caret}));
        push(&mut sent, serde_json::json!({"edit": "streamer", "index": 0}));
        let i_qstr_undo2 = push(&mut sent, serde_json::json!({"edit": "qundo"}));
        push(&mut sent, serde_json::json!({"edit": "push", "index": 3}));
        push(&mut sent, serde_json::json!({"edit": "form_edit", "text": whole, "anchor": 0, "caret": 0, "index": 0}));
        let i_fsel = push(&mut sent, serde_json::json!({"edit": "form_select", "text": "", "anchor": plen, "caret": plen + slen, "index": 0}));
        let i_fopen = push(&mut sent, serde_json::json!({"edit": "form_enter"}));
        let mut f_app_steps = Vec::new();
        let mut cur = plen + 1;
        for &ti in &f_app {
            f_app_steps.push(push(&mut sent, serde_json::json!({"edit": "form_change", "text": TOKENS[ti], "anchor": cur, "caret": cur, "index": 0})));
            cur += tlen(ti);
        }
        let f_n = f_app_steps.len();
        // form_enter records like any edit (unlike qshift_enter,
        // which clears): snapshot list is pre-enter, open, appends.
        let f_top = f_n + 1;
        let f_back = f_top.saturating_sub(f_undo);
        let fundo = |sent: &mut Vec<serde_json::Value>, frame: u64| push(sent, serde_json::json!({"edit": "fundo", "frame": frame}));
        let fredo = |sent: &mut Vec<serde_json::Value>, frame: u64| push(sent, serde_json::json!({"edit": "fredo", "frame": frame}));
        let f_undo_steps: Vec<usize> = (0..f_undo).map(|_| fundo(&mut sent, 0)).collect();
        let f_redo_steps: Vec<usize> = (0..f_redo).map(|_| fredo(&mut sent, 0)).collect();
        let f_pos = (f_back + f_redo).min(f_top);
        let f_caret = if f_pos == 0 {
            plen + slen + xlen
        } else {
            plen + 1 + xlen + f_app[..f_pos - 1].iter().map(|&i| tlen(i)).sum::<u64>()
        };
        let i_fbranch = push(&mut sent, serde_json::json!({"edit": "form_change", "text": TOKENS[f_branch], "anchor": f_caret, "caret": f_caret, "index": 0}));
        let i_fbranch_redo = fredo(&mut sent, 0);
        let i_fstr_on = push(&mut sent, serde_json::json!({"edit": "streamer", "index": 1}));
        let i_fstr_undo = fundo(&mut sent, 0);
        let i_fstr_off = push(&mut sent, serde_json::json!({"edit": "streamer", "index": 0}));
        let i_fstr_undo2 = fundo(&mut sent, 0);
        let i_frefresh = push(&mut sent, serde_json::json!({"edit": "form_refresh", "index": 0}));
        let f_seed_caret = f_caret + tlen(f_branch);
        let i_fseed = push(&mut sent, serde_json::json!({"edit": "form_change", "text": TOKENS[f_branch], "anchor": f_seed_caret, "caret": f_seed_caret, "index": 0}));
        let i_fstale_undo = fundo(&mut sent, 2);
        let i_fcur_undo = fundo(&mut sent, 0);
        let i_fstale_redo = fredo(&mut sent, 2);
        let i_fcur_redo = fredo(&mut sent, 0);
        let expected = sent.len();
        let mut d = Driver::open().expect("open driver");
        let out: Out = d.request(serde_json::json!({"event": "navigation", "navigation_steps": sent})).expect("navigation request");
        assert_eq!(out.steps.len(), expected);
        let s = |i: usize| &out.steps[i];
        let q = |r: &StepOut| (r.query.clone(), r.caret, r.anchor, r.mode.clone());
        let f = |r: &StepOut| (r.form_value.clone(), r.form_caret, r.form_anchor);
        let fe = |r: &StepOut| (r.form_value.clone(), r.form_caret, r.form_anchor, r.form_epoch);
        let eq_fe = |a: &StepOut, b: &StepOut, msg: &str| assert_eq!(fe(a), fe(b), "{msg}");
        let q_snaps: Vec<_> = std::iter::once(i_qopen).chain(q_app_steps.iter().copied()).map(|i| q(s(i))).collect();
        for (j, &idx) in q_undo_steps.iter().enumerate() {
            assert_eq!(q(s(idx)), q_snaps[q_n.saturating_sub(j + 1)], "query undo {j} restores observed snapshot");
        }
        for (j, &idx) in q_redo_steps.iter().enumerate() {
            assert_eq!(q(s(idx)), q_snaps[(q_back + j + 1).min(q_n)], "query redo {j} restores observed snapshot");
        }
        assert_eq!(q(s(i_qbranch_redo)), q(s(i_qbranch)), "query branch edit invalidates redo");
        assert_eq!(q(s(i_qstr_undo)), q(s(i_qstr_on)), "streamer enable clears query history");
        assert_eq!(q(s(i_qstr_undo2)), q(s(i_qstr_type)), "streamer-era query edit is not recorded");
        let f_snaps: Vec<_> = std::iter::once(i_fsel).chain(std::iter::once(i_fopen)).chain(f_app_steps.iter().copied()).map(|i| f(s(i))).collect();
        for (j, &idx) in f_undo_steps.iter().enumerate() {
            assert_eq!(f(s(idx)), f_snaps[f_top.saturating_sub(j + 1)], "form undo {j} restores observed snapshot");
        }
        for (j, &idx) in f_redo_steps.iter().enumerate() {
            assert_eq!(f(s(idx)), f_snaps[(f_back + j + 1).min(f_top)], "form redo {j} restores observed snapshot");
        }
        assert_eq!(f(s(i_fbranch_redo)), f(s(i_fbranch)), "form branch edit invalidates redo");
        assert_eq!(fe(s(i_fstr_undo)), fe(s(i_fstr_on)), "streamer enable clears form history");
        assert_eq!(fe(s(i_fstr_undo2)), fe(s(i_fstr_off)), "streamer enable clears form history after disable");
        assert!(s(i_frefresh).form_epoch != s(i_fstr_off).form_epoch, "form_refresh bumps epoch so the frame-2 target is stale");
        assert_ne!(fe(s(i_fseed)), fe(s(i_frefresh)), "seed edit on refreshed form is not a no-op");
        eq_fe(s(i_fstale_undo), s(i_fseed), "stale form epoch cannot undo a refreshed-form edit");
        eq_fe(s(i_fcur_undo), s(i_frefresh), "current form undo restores refreshed value");
        eq_fe(s(i_fstale_redo), s(i_frefresh), "stale form epoch cannot redo");
        eq_fe(s(i_fcur_redo), s(i_fseed), "current form redo restores seeded edit");
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
