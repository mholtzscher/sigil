use super::*;
use tear_pbt::prelude::*;

const BASE: i64 = 1_760_000_000;

fn meeting(id: &str, start: i64, end: i64) -> Reminder {
    let events = vec![sigil_calendar::Event {
        id: id.into(),
        title: id.into(),
        start,
        end,
        all_day: false,
        cancelled: false,
        declined: false,
        url: Some("https://zoom.us/j/123456789".into()),
        location: None,
        notes: Some("https://meet.google.com/abc-defg-hij".into()),
    }];
    let meeting = sigil_calendar::select(events, start - 1_000, &[])
        .into_iter()
        .next()
        .expect("one meeting");
    Reminder {
        title: meeting.title.clone(),
        start: meeting.start,
        end: meeting.end,
        key: meeting.key.clone(),
        links: meeting.labeled_destinations(),
        identity: meeting.identity(),
    }
}

fn meetings() -> Vec<Reminder> {
    vec![
        meeting("Alpha", BASE + 600, BASE + 2400),
        meeting("Beta", BASE + 660, BASE + 2460),
        meeting("Gamma", BASE + 1200, BASE + 3000),
    ]
}

fn title(r: &Reminders) -> Option<String> {
    r.displayed.as_ref().map(|s| s.meeting.title.clone())
}

#[test]
fn thirty_second_boundary_and_expiry() {
    let meets = meetings();
    let mut r = Reminders {
        snapshot: meets.clone(),
        ..Default::default()
    };
    let due = due_at(&meets[0], 30);
    assert!(!r.evaluate(due - 0.5, true, Some(30)), "before due");
    assert_eq!(r.wake, Some(due), "wake at due");
    assert!(r.evaluate(due, true, Some(30)), "at due shows");
    assert_eq!(title(&r).as_deref(), Some("Alpha"));
    assert_eq!(r.wake, Some(expiry(&meets[0])), "wake at expiry");
    assert!(
        !r.evaluate(expiry(&meets[0]) - 0.5, true, Some(30)),
        "before expiry"
    );
    // At Alpha's expiry it settles and Beta (due earlier) takes over.
    assert!(
        r.evaluate(expiry(&meets[0]), true, Some(30)),
        "expiry reveals next"
    );
    assert_eq!(title(&r).as_deref(), Some("Beta"));
    assert!(r.is_settled(&meets[0].identity), "expired settles");
    assert!(
        !r.evaluate(expiry(&meets[0]) + 1., true, Some(30)),
        "next stays"
    );
}

#[test]
fn transient_loss_reshows_but_settled_stays() {
    let meets = meetings();
    let mut r = Reminders {
        snapshot: meets.clone(),
        ..Default::default()
    };
    let now = due_at(&meets[1], 60) + 1.;
    assert!(r.evaluate(now, true, Some(60)));
    assert_eq!(title(&r).as_deref(), Some("Alpha"));
    // Failed read clears the snapshot: hides, but does not settle.
    r.snapshot = Vec::new();
    assert!(r.evaluate(now, true, Some(60)), "loss hides");
    assert!(!r.is_settled(&meets[0].identity), "loss does not settle");
    r.snapshot = meets.clone();
    assert!(r.evaluate(now, true, Some(60)), "restored reshows");
    assert_eq!(title(&r).as_deref(), Some("Alpha"));
    // Streamer/disable likewise hide without settling.
    assert!(r.evaluate(now, false, Some(60)), "disabled hides");
    assert!(!r.evaluate(now, true, None), "no lead stays hidden");
    assert!(r.evaluate(now, true, Some(60)), "re-enabled reshows");
    assert_eq!(title(&r).as_deref(), Some("Alpha"));
}

#[test]
fn join_failure_retry_dismiss_and_stale_completion() {
    let meets = meetings();
    let mut r = Reminders {
        snapshot: meets.clone(),
        ..Default::default()
    };
    let now = due_at(&meets[0], 60) + 10.;
    r.evaluate(now, true, Some(60));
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
    assert!(!failed.busy && failed.failed, "failed state");
    assert!(!r.is_settled(&meets[0].identity), "failure does not settle");
    // Retry succeeds and settles; next due-none stays hidden until Beta due.
    let token = r
        .begin_join(&showing.meeting.key, &showing.meeting.links[1].0)
        .expect("retry");
    assert!(r.finish_join(token, true), "retry completes");
    assert!(r.is_settled(&meets[0].identity), "joined settles");
    // Settled stays settled even if the snapshot is lost and restored.
    r.snapshot = Vec::new();
    r.evaluate(now, true, Some(60));
    r.snapshot = meets.clone();
    r.evaluate(now, true, Some(60));
    assert_eq!(title(&r), None, "joined not reshown after loss");
    // Dismiss settles Beta and reveals nothing (Gamma not due).
    let beta_now = due_at(&meets[1], 60) + 1.;
    r.evaluate(beta_now, true, Some(60));
    let beta = r.displayed.clone().expect("beta");
    assert!(r.dismiss(&beta.meeting.key), "dismiss beta");
    assert!(!r.dismiss(&beta.meeting.key), "second dismiss stale");
    r.evaluate(beta_now, true, Some(60));
    assert!(r.is_settled(&meets[1].identity), "dismissed settles");
    // A stale completion for Alpha cannot close Gamma, the next displayed.
    let gamma_now = due_at(&meets[2], 60) + 1.;
    r.evaluate(gamma_now, true, Some(60));
    assert_eq!(title(&r).as_deref(), Some("Gamma"));
    assert!(!r.finish_join(token, true), "stale token refused");
    assert_eq!(
        title(&r).as_deref(),
        Some("Gamma"),
        "next meeting untouched"
    );
    assert!(
        !r.is_settled(&meets[2].identity),
        "next not settled by stale"
    );
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Advance,
    Snapshot,
    Dismiss,
    Join,
    StaleJoin,
    ToggleEnabled,
    SetLead,
    ClearSnapshot,
    Suppress,
}

fn check(r: &Reminders, now: f64, enabled: bool, lead: Option<u64>, settled_titles: &[String]) {
    if let Some(showing) = &r.displayed {
        assert!(enabled && lead.is_some(), "displayed while disabled");
        let lead = lead.unwrap();
        let meeting = &showing.meeting;
        assert!(due_at(meeting, lead) <= now, "displayed before due");
        assert!(now < expiry(meeting), "displayed after expiry");
        assert!(
            r.snapshot.iter().any(|m| m.identity == meeting.identity),
            "displayed removed occurrence"
        );
        assert!(
            !r.is_settled(&meeting.identity),
            "displayed settled occurrence"
        );
        assert!(
            !settled_titles.contains(&meeting.title),
            "settled occurrence reshown: {}",
            meeting.title
        );
        assert_eq!(r.wake, Some(expiry(meeting)), "wake at displayed expiry");
        assert!(!(showing.busy && showing.failed), "busy and failed");
    } else if enabled && let Some(lead) = lead {
        for meeting in &r.snapshot {
            if !r.is_settled(&meeting.identity)
                && due_at(meeting, lead) <= now
                && now < expiry(meeting)
            {
                panic!("due unsettled occurrence not displayed: {}", meeting.title);
            }
        }
        if let Some(wake) = r.wake {
            let boundaries = [
                600. - lead as f64,
                660. - lead as f64,
                1200. - lead as f64,
                900.,
                960.,
                1500.,
            ];
            assert!(
                wake > now && boundaries.iter().any(|o| wake == BASE as f64 + o),
                "wake at a literal boundary"
            );
        }
    } else {
        assert_eq!(r.wake, None, "disabled has no wake");
    }
}

#[tear_pbt::test]
fn reminder_scheduling_stateful() {
    use Step::*;
    let step = gens::constant_from([
        Advance,
        Snapshot,
        Dismiss,
        Join,
        StaleJoin,
        ToggleEnabled,
        SetLead,
        ClearSnapshot,
        Suppress,
    ]);
    property(
        (
            gens::vec(gens::tuple((step, gens::u64_range(0..=900))), 0..=14),
            gens::u64_range(0..=7),
        ),
        |_, (steps, snapshot_mask)| {
            let meets = meetings();
            let mut r = Reminders {
                snapshot: meets
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| snapshot_mask & (1u64 << i) != 0)
                    .map(|(_, m)| m.clone())
                    .collect(),
                ..Default::default()
            };
            let mut now = BASE as f64 + 500.;
            let mut enabled = true;
            let mut lead: Option<u64> = Some(60);
            let mut settled_titles: Vec<String> = Vec::new();
            for (kind, arg) in steps {
                match kind {
                    Advance => now += (arg % 601) as f64 + if arg % 2 == 0 { 0.5 } else { 0. },
                    Snapshot => {
                        let mask = arg % 8;
                        r.snapshot = meets
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| mask & (1u64 << i) != 0)
                            .map(|(_, m)| m.clone())
                            .collect();
                    }
                    ClearSnapshot => r.snapshot = Vec::new(),
                    SetLead => lead = [None, Some(0), Some(30), Some(60)][(arg % 4) as usize],
                    ToggleEnabled => enabled = !enabled,
                    Dismiss => {
                        if let Some(showing) = r.displayed.clone() {
                            settled_titles.push(showing.meeting.title.clone());
                            assert!(r.dismiss(&showing.meeting.key), "dismiss displayed");
                        }
                    }
                    Suppress => {
                        if let Some(showing) = r.displayed.clone() {
                            settled_titles.push(showing.meeting.title.clone());
                            r.suppress(&showing.meeting.identity);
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
                r.evaluate(now, enabled, lead);
                check(&r, now, enabled, lead, &settled_titles);
            }
        },
    )
    .example((
        vec![
            (SetLead, 2),
            (Snapshot, 7),
            (Advance, 70),
            (Join, 1),
            (Advance, 600),
            (Dismiss, 0),
        ],
        7,
    ))
    .example((
        vec![(SetLead, 3), (Snapshot, 7), (Advance, 40), (Dismiss, 0)],
        7,
    ))
    .example((
        vec![
            (Snapshot, 7),
            (Advance, 100),
            (ClearSnapshot, 0),
            (Snapshot, 7),
            (Suppress, 0),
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
            let event = |id: &str, start: i64| sigil_calendar::Event {
                id: id.into(),
                title: id.into(),
                start,
                end: start + 1800,
                all_day: false,
                cancelled: false,
                declined: false,
                url: Some("https://zoom.us/j/123456789".into()),
                location: None,
                notes: None,
            };
            let mut rt = rune::App::new(crate::spec())
                .with_state(Shell::new(None, vec![], vec![]))
                .headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
            rt.state.calendar = Some(crate::calendar::Calendar::fixture(vec![
                event("Alpha", now + 30),
                event("Beta", now + 40),
            ]));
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
    let event = |id: &str, start: i64| sigil_calendar::Event {
        id: id.into(),
        title: id.into(),
        start,
        end: start + 1800,
        all_day: false,
        cancelled: false,
        declined: false,
        url: Some("https://zoom.us/j/123456789".into()),
        location: None,
        notes: None,
    };
    let calendar =
        crate::calendar::Calendar::fixture(vec![event("Alpha", now + 30), event("Beta", now + 40)]);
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
