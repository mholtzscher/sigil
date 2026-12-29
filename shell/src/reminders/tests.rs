use super::*;
use crate::calendar::Calendar;
use tear_pbt::prelude::*;

const BASE: i64 = 1_760_000_000;

fn event(id: &str, start: i64, end: i64) -> sigil_calendar::Event {
    sigil_calendar::Event {
        id: id.into(),
        title: id.into(),
        start,
        end,
        all_day: false,
        cancelled: false,
        declined: false,
        url: Some("https://zoom.us/j/123456789".into()),
        location: None,
        notes: None,
    }
}

fn meeting(id: &str, start: i64, end: i64) -> Meeting {
    let mut event = event(id, start, end);
    event.notes = Some("https://meet.google.com/abc-defg-hij".into());
    sigil_calendar::select(vec![event], start - 1_000, &[])
        .into_iter()
        .next()
        .expect("one meeting")
}

fn meetings() -> Vec<Meeting> {
    vec![
        meeting("Alpha", BASE + 600, BASE + 2400),
        meeting("Beta", BASE + 660, BASE + 2460),
        meeting("Gamma", BASE + 1200, BASE + 3000),
    ]
}

fn subset(meets: &[Meeting], mask: u64) -> Vec<Meeting> {
    meets
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1u64 << i) != 0)
        .map(|(_, m)| m.clone())
        .collect()
}

/// Fixture calendar (no network) with 30-minute meetings at `start`.
fn fixture_calendar(specs: &[(&str, i64)]) -> std::sync::Arc<Calendar> {
    Calendar::fixture(
        specs
            .iter()
            .map(|(id, start)| event(id, *start, start + 1800))
            .collect(),
    )
}

fn title(r: &Reminders) -> Option<String> {
    r.displayed.as_ref().map(|s| s.meeting.title.clone())
}

/// Evaluate one poll and report what is displayed afterwards.
fn shown(r: &mut Reminders, meetings: &[Meeting], now: f64, lead: Option<u64>) -> Option<String> {
    r.evaluate(now, lead, meetings);
    title(r)
}

#[test]
fn thirty_second_boundary_and_expiry() {
    let meets = meetings();
    let mut r = Reminders::default();
    // Independent of the code under test: Alpha starts at BASE+600 and
    // expires at BASE+900 (start+300); Beta expires at BASE+960.
    let (due, alpha_end, beta_end) = (
        (BASE + 570) as f64,
        (BASE + 900) as f64,
        (BASE + 960) as f64,
    );
    assert_eq!(
        r.evaluate(due - 0.5, Some(30), &meets),
        (false, Some(due)),
        "before due"
    );
    assert_eq!(
        r.evaluate(due, Some(30), &meets),
        (true, Some(alpha_end)),
        "at due shows"
    );
    assert_eq!(title(&r).as_deref(), Some("Alpha"));
    assert_eq!(
        r.evaluate(alpha_end - 0.5, Some(30), &meets),
        (false, Some(alpha_end)),
        "before expiry"
    );
    // At Alpha's expiry it settles and Beta (due earlier) takes over.
    assert_eq!(
        r.evaluate(alpha_end, Some(30), &meets),
        (true, Some(beta_end)),
        "expiry reveals next"
    );
    assert_eq!(title(&r).as_deref(), Some("Beta"));
    assert!(r.is_settled(&meets[0].identity()), "expired settles");
    assert_eq!(
        r.evaluate(alpha_end + 1., Some(30), &meets),
        (false, Some(beta_end)),
        "next stays"
    );
}

#[test]
fn transient_loss_reshows_but_settled_stays() {
    let meets = meetings();
    let mut r = Reminders::default();
    let now = (BASE + 601) as f64; // Beta due (660-60) plus a second; Alpha first.
    assert_eq!(
        shown(&mut r, &meets, now, Some(60)).as_deref(),
        Some("Alpha")
    );
    // Failed read clears the snapshot: hides, but does not settle.
    assert_eq!(r.evaluate(now, Some(60), &[]), (true, None), "loss hides");
    assert!(!r.is_settled(&meets[0].identity()), "loss does not settle");
    assert_eq!(
        shown(&mut r, &meets, now, Some(60)).as_deref(),
        Some("Alpha"),
        "restored reshows"
    );
    // Streamer/disable likewise hide without settling.
    assert_eq!(
        r.evaluate(now, None, &meets),
        (true, None),
        "disabled hides"
    );
    assert_eq!(
        shown(&mut r, &meets, now, None),
        None,
        "no lead stays hidden"
    );
    assert_eq!(
        shown(&mut r, &meets, now, Some(60)).as_deref(),
        Some("Alpha"),
        "re-enabled reshows"
    );
}

#[test]
fn join_failure_retry_dismiss_and_stale_completion() {
    let meets = meetings();
    let mut r = Reminders::default();
    let now = (BASE + 550) as f64; // Alpha due (600-60) plus ten seconds.
    r.evaluate(now, Some(60), &meets);
    let showing = r.displayed.clone().expect("showing");
    assert_eq!(showing.meeting.title, "Alpha");
    let bogus = ItemKey::from("stale");
    assert_eq!(
        r.begin_join(&bogus, &showing.meeting.links[0].0),
        None,
        "stale key"
    );
    assert_eq!(
        r.begin_join(&showing.meeting.key, &bogus),
        None,
        "stale choice"
    );
    let token = r
        .begin_join(&showing.meeting.key, &showing.meeting.links[0].0)
        .expect("join");
    assert_eq!(
        r.begin_join(&showing.meeting.key, &showing.meeting.links[0].0),
        None,
        "double join"
    );
    assert!(r.finish_join(token, false), "failure completes");
    let failed = r.displayed.clone().expect("still showing");
    assert_eq!(failed.phase, Phase::Failed, "failed state");
    assert!(
        !r.is_settled(&meets[0].identity()),
        "failure does not settle"
    );
    // Retry succeeds and settles; next due-none stays hidden until Beta due.
    let token = r
        .begin_join(&showing.meeting.key, &showing.meeting.links[1].0)
        .expect("retry");
    assert!(r.finish_join(token, true), "retry completes");
    assert!(r.is_settled(&meets[0].identity()), "joined settles");
    // Settled stays settled even if the snapshot is lost and restored.
    assert_eq!(
        shown(&mut r, &meets, now, Some(60)),
        None,
        "joined stays settled"
    );
    // Dismiss settles Beta and reveals nothing (Gamma not due).
    let beta_now = (BASE + 601) as f64;
    r.evaluate(beta_now, Some(60), &meets);
    let beta = r.displayed.clone().expect("beta");
    assert!(r.dismiss(&beta.meeting.key), "dismiss beta");
    assert!(!r.dismiss(&beta.meeting.key), "second dismiss stale");
    r.evaluate(beta_now, Some(60), &meets);
    assert!(r.is_settled(&meets[1].identity()), "dismissed settles");
    // A stale completion for Alpha cannot close Gamma, the next displayed.
    let gamma_now = (BASE + 1141) as f64; // Gamma due (1200-60) plus a second.
    assert_eq!(
        shown(&mut r, &meets, gamma_now, Some(60)).as_deref(),
        Some("Gamma")
    );
    assert!(!r.finish_join(token, true), "stale token refused");
    assert_eq!(
        title(&r).as_deref(),
        Some("Gamma"),
        "next meeting untouched"
    );
    assert!(
        !r.is_settled(&meets[2].identity()),
        "next not settled by stale"
    );
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Advance,
    Meetings,
    Dismiss,
    Join,
    StaleJoin,
    ToggleEnabled,
    SetLead,
    ClearMeetings,
}

#[tear_pbt::test]
fn reminder_scheduling_stateful() {
    use Step::*;
    let step = gens::constant_from([
        Advance,
        Meetings,
        Dismiss,
        Join,
        StaleJoin,
        ToggleEnabled,
        SetLead,
        ClearMeetings,
    ]);
    property(
        (
            gens::vec(gens::tuple((step, gens::u64_range(0..=900))), 0..=14),
            gens::u64_range(0..=7),
        ),
        |_, (steps, snapshot_mask)| {
            let meets = meetings();
            let mut r = Reminders::default();
            let mut present = subset(&meets, snapshot_mask);
            let mut now = BASE as f64 + 500.;
            let mut enabled = true;
            let mut lead: Option<u64> = Some(60);
            let mut settled_titles: Vec<String> = Vec::new();
            for (kind, arg) in steps {
                match kind {
                    Advance => now += (arg % 601) as f64 + if arg % 2 == 0 { 0.5 } else { 0. },
                    Meetings => present = subset(&meets, arg % 8),
                    ClearMeetings => present.clear(),
                    SetLead => lead = [None, Some(0), Some(30), Some(60)][(arg % 4) as usize],
                    ToggleEnabled => enabled = !enabled,
                    Dismiss => {
                        if let Some(showing) = r.displayed.clone() {
                            settled_titles.push(showing.meeting.title.clone());
                            assert!(r.dismiss(&showing.meeting.key), "dismiss displayed");
                        }
                    }
                    Join => {
                        if let Some(showing) = r.displayed.clone() {
                            let choice = &showing.meeting.links[(arg % 2) as usize].0;
                            if let Some(token) = r.begin_join(&showing.meeting.key, choice) {
                                let opened = arg % 3 != 0;
                                assert!(r.finish_join(token, opened), "finish own join");
                                if opened {
                                    settled_titles.push(showing.meeting.title.clone());
                                }
                            }
                        }
                    }
                    StaleJoin => {
                        let bogus = ItemKey::from("stale");
                        if let Some(showing) = r.displayed.clone() {
                            assert_eq!(
                                r.begin_join(&bogus, &showing.meeting.links[0].0),
                                None,
                                "stale join refused"
                            );
                            assert_eq!(
                                r.begin_join(&showing.meeting.key, &bogus),
                                None,
                                "stale choice refused"
                            );
                        }
                    }
                }
                let effective = if enabled { lead } else { None };
                let (_, wake) = r.evaluate(now, effective, &present);
                if let Some(showing) = &r.displayed {
                    let lead = effective.expect("displayed while disabled");
                    let meeting = &showing.meeting;
                    let ends = meeting.end.min(meeting.start + 300) as f64;
                    assert!(
                        meeting.start as f64 - lead as f64 <= now,
                        "displayed before due"
                    );
                    assert!(now < ends, "displayed after expiry");
                    assert!(
                        present.iter().any(|m| m.identity() == meeting.identity),
                        "displayed removed occurrence"
                    );
                    assert!(
                        !r.is_settled(&meeting.identity)
                            && !settled_titles.contains(&meeting.title),
                        "settled occurrence reshown: {}",
                        meeting.title
                    );
                    assert_eq!(wake, Some(ends), "wake at displayed expiry");
                } else if let Some(lead) = effective {
                    for meeting in &present {
                        let ends = meeting.end.min(meeting.start + 300) as f64;
                        if !r.is_settled(&meeting.identity())
                            && meeting.start as f64 - lead as f64 <= now
                            && now < ends
                        {
                            panic!("due unsettled occurrence not displayed: {}", meeting.title);
                        }
                    }
                    if let Some(wake) = wake {
                        let dues: Vec<f64> = present
                            .iter()
                            .map(|m| m.start as f64 - lead as f64)
                            .collect();
                        assert!(
                            wake > now && dues.contains(&wake),
                            "wake at a future due time"
                        );
                    }
                } else {
                    assert_eq!(wake, None, "disabled has no wake");
                }
            }
        },
    )
    .example((
        vec![
            (SetLead, 2),
            (Meetings, 7),
            (Advance, 70),
            (Join, 1),
            (Advance, 600),
            (Dismiss, 0),
        ],
        7,
    ))
    .example((
        vec![(SetLead, 3), (Meetings, 7), (Advance, 40), (Dismiss, 0)],
        7,
    ))
    .example((
        vec![
            (Meetings, 7),
            (Advance, 100),
            (ClearMeetings, 0),
            (Meetings, 7),
            (Dismiss, 0),
            (ToggleEnabled, 0),
            (Advance, 900),
        ],
        7,
    ))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Clone, Copy, Debug)]
enum OverlayStep {
    Dismiss,
    StaleDismiss,
    ToggleStreamer,
    ShowPanel,
    HidePanel,
    BusyDismiss,
    LauncherJoin,
}

/// Real overlay host (as in streamer_props): the panel runtime skips
/// independent windows, so drain and frame the popup overlay separately.
/// Meetings come from a fixture calendar (no network).
#[tear_pbt::test]
fn overlay_follows_shell_actions_while_hidden() {
    use OverlayStep::*;
    property(
        gens::vec(
            gens::constant_from([
                Dismiss,
                StaleDismiss,
                ToggleStreamer,
                ShowPanel,
                HidePanel,
                BusyDismiss,
                LauncherJoin,
            ]),
            0..=5,
        ),
        |_, steps| {
            let now = crate::calendar::now();
            let mut rt = rune::App::new(crate::spec())
                .with_state(Shell::new(None, vec![], vec![]))
                .headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
            rt.state.calendar = Some(fixture_calendar(&[("Alpha", now + 30), ("Beta", now + 40)]));
            let mut app = rune::App::new(crate::spec());
            let handle = app.handle();
            rt.state.popup = Some(crate::popup::Popup::install(&mut app, handle));
            let mut overlay = app.overlays.pop().unwrap().into_overlay_host();
            rt.update(Shell::hide);
            assert!(!rt.state.visible, "panel hidden");
            rt.frame(0.02);
            overlay.app.drain_updates();
            overlay.app.frame_split(0., 0.02);
            let tree = format!("{:?}", overlay.app.rt().accessibility_json());
            assert!(tree.contains("Alpha") && !tree.contains("Beta"), "{tree}");
            for step in steps {
                match step {
                    Dismiss => {
                        if let Some(key) = rt
                            .state
                            .reminders
                            .displayed
                            .as_ref()
                            .map(|s| s.meeting.key.clone())
                        {
                            rt.update(move |s, tx| s.reminder_action(key, None, tx));
                        }
                    }
                    StaleDismiss => {
                        rt.update(|s, tx| s.reminder_action(ItemKey::from("stale"), None, tx));
                    }
                    ToggleStreamer => rt.update(|s, _| {
                        s.toggle_streamer();
                    }),
                    ShowPanel => rt.update(|s, _| s.shown()),
                    HidePanel => rt.update(Shell::hide),
                    BusyDismiss => {
                        if let Some(showing) = rt.state.reminders.displayed.clone() {
                            let key = showing.meeting.key.clone();
                            let dest = showing.meeting.links[0].0.clone();
                            rt.update(move |s, tx| {
                                let token = s.reminders.begin_join(&key, &dest);
                                s.reminder_action(key, None, tx);
                                if let Some(token) = token {
                                    s.reminders.finish_join(token, false);
                                }
                            });
                            assert!(
                                rt.state.reminders.displayed.is_some(),
                                "busy dismissal refused"
                            );
                        }
                    }
                    LauncherJoin => {
                        if let Some(dest) = rt
                            .state
                            .reminders
                            .displayed
                            .as_ref()
                            .and_then(|s| s.meeting.links.first().map(|(d, _)| d.clone()))
                        {
                            rt.update(move |s, tx| {
                                if let Some(token) = s.begin_launcher_join(&dest) {
                                    s.complete_join(token, true, tx);
                                }
                            });
                        }
                    }
                }
                rt.frame(0.02);
                overlay.app.drain_updates();
                overlay.app.frame_split(0., 0.02);
                let shown = title(&rt.state.reminders);
                let tree = format!("{:?}", overlay.app.rt().accessibility_json());
                for name in ["Alpha", "Beta"] {
                    assert_eq!(
                        tree.contains(name),
                        shown.as_deref() == Some(name) && !rt.state.streamer && !rt.state.visible,
                        "{name} visible={} shown={shown:?} streamer={}: {tree}",
                        tree.contains(name),
                        rt.state.streamer
                    );
                }
            }
        },
    )
    .example(vec![Dismiss, Dismiss])
    .example(vec![ToggleStreamer, ToggleStreamer])
    .example(vec![StaleDismiss, Dismiss, StaleDismiss])
    .example(vec![ShowPanel, HidePanel, Dismiss])
    .example(vec![BusyDismiss, LauncherJoin, Dismiss])
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn launcher_join_completion_settles_before_hide_guard() {
    let now = crate::calendar::now();
    let calendar = fixture_calendar(&[("Alpha", now + 30), ("Beta", now + 40)]);
    let alpha = calendar.reminders()[0].identity.clone();
    let mut rt = rune::App::new(crate::spec())
        .with_state(Shell::new(None, vec![], vec![]))
        .headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
    rt.state.calendar = Some(calendar);
    rt.update(Shell::hide);
    rt.frame(0.02);
    assert_eq!(title(&rt.state.reminders).as_deref(), Some("Alpha"));
    rt.update(|s, _| s.shown());
    assert!(rt.state.visible);
    rt.update(|s, tx| s.submit(tx));
    rt.frame(0.02);
    rt.frame(0.02);
    assert!(!rt.state.visible, "launcher hid after open");
    assert!(rt.state.reminders.is_settled(&alpha), "completion settles");
    assert_eq!(
        title(&rt.state.reminders).as_deref(),
        Some("Beta"),
        "next revealed after hide"
    );
}
