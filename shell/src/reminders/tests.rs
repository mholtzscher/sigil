use super::*;
use crate::calendar::Calendar;
use tear_pbt::prelude::*;

const BASE: i64 = 1_760_000_000;

const LINKS: &str = "https://zoom.us/j/123456789 https://meet.google.com/abc-defg-hij";

/// Alpha/Beta/Gamma at BASE+600/660/1200 (30m), two destinations each.
fn meetings() -> Vec<Meeting> {
    let evs = [("Alpha", 600), ("Beta", 660), ("Gamma", 1200)]
        .iter()
        .map(|(id, s)| crate::fixture::event(id, BASE + s, LINKS))
        .collect();
    sigil_calendar::select(evs, BASE - 1_000, &[])
}

fn subset(meets: &[Meeting], mask: u64) -> Vec<Meeting> {
    meets
        .iter()
        .enumerate()
        .filter(|(i, _)| mask >> i & 1 == 1)
        .map(|(_, m)| m.clone())
        .collect()
}

fn title(r: &Reminders) -> Option<String> {
    r.displayed.as_ref().map(|s| s.meeting.title.clone())
}

// Headless shell on a fixture calendar (no network): Alpha now+30, Beta +40.
fn shell_rt() -> rune::Runtime<Shell> {
    let mut rt = rune::App::new(crate::spec())
        .with_state(Shell::new(None, vec![], vec![]))
        .headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
    let n = crate::calendar::now();
    let ev = |t: &str, s: i64| crate::fixture::event(t, s, "https://zoom.us/j/123456789");
    rt.state.calendar = Some(Calendar::fixture(vec![
        ev("Alpha", n + 30),
        ev("Beta", n + 40),
    ]));
    rt
}
#[derive(Clone, Copy, Debug)]
enum Step {
    Advance(f64),
    Snapshot(u64),
    Lead(Option<u64>),
    Dismiss,
    Join(bool),
    Stale,
}

#[tear_pbt::test]
fn reminder_scheduling_stateful() {
    use Step::*;
    let steps = gens::constant_from([
        Advance(0.5),
        Advance(40.),
        Advance(100.),
        Advance(330.),
        Snapshot(0),
        Snapshot(2),
        Snapshot(7),
        Lead(None),
        Lead(Some(0)),
        Lead(Some(30)),
        Lead(Some(60)),
        Dismiss,
        Join(true),
        Join(false),
        Stale,
    ]);
    property(gens::vec(steps, 1..=16), |_, steps| {
        let meets = meetings();
        let mut r = Reminders::default();
        let mut present = meets.clone();
        let mut now = BASE as f64 + 500.;
        let mut lead = Some(60);
        let mut settled = Vec::new();
        let mut last_token = None;
        let mut last_key: Option<ItemKey> = None;
        for step in steps {
            match step {
                Advance(delta) => now += delta,
                Snapshot(mask) => present = subset(&meets, mask),
                Lead(value) => lead = value,
                Dismiss => {
                    if let Some(s) = r.displayed.clone() {
                        last_key = Some(s.meeting.key.clone());
                        assert!(r.dismiss(&s.meeting.key), "dismiss displayed");
                        settled.push(s.meeting.title);
                    } else if let Some(k) = &last_key {
                        assert!(!r.dismiss(k), "stale dismiss refused");
                    }
                }
                Join(opened) => {
                    if let Some(s) = r.displayed.clone() {
                        let choice = &s.meeting.links[usize::from(opened)].0;
                        let token = r.begin_join(&s.meeting.key, choice).expect("join current");
                        let again = r.begin_join(&s.meeting.key, choice);
                        assert!(again.is_none(), "double join refused");
                        last_token = Some(token);

                        assert!(r.finish_join(token, opened), "finish own join");
                        if opened {
                            settled.push(s.meeting.title);
                        }
                    }
                }
                Stale => {
                    let bogus = ItemKey::from("stale");
                    if let Some(s) = r.displayed.clone() {
                        let bad_key = r.begin_join(&bogus, &s.meeting.links[0].0);
                        let bad_choice = r.begin_join(&s.meeting.key, &bogus);
                        assert!(bad_key.is_none(), "stale key refused");
                        assert!(bad_choice.is_none(), "stale choice refused");
                    }
                    if let Some(t) = last_token {
                        assert!(!r.finish_join(t, true), "stale completion refused");
                    }
                }
            }
            let prev = r.displayed.clone();
            let (_, wake) = r.evaluate(now, lead, &present);
            for m in &meets {
                if settled.contains(&m.title) && now < (m.start + 300) as f64 {
                    assert!(r.is_settled(&m.identity()), "settlement survives refresh");
                }
            }
            let Some(lead) = lead else {
                assert!(r.displayed.is_none() && wake.is_none());
                continue;
            };
            // Fixed fixture deadlines, independent of the production expiry rule.
            let ends = |m: &Meeting| {
                (BASE
                    + match m.title.as_str() {
                        "Alpha" => 900,
                        "Beta" => 960,
                        _ => 1500,
                    }) as f64
            };
            let due = |m: &Meeting| m.start as f64 - lead as f64;
            let mut pending = present
                .iter()
                .filter(|m| !settled.contains(&m.title) && now < ends(m));
            if let Some(old) = &prev {
                let id = &old.meeting.identity;
                let current = present.iter().find(|m| &m.identity() == id);
                assert_eq!(r.is_settled(id), current.is_some_and(|m| now >= ends(m)));
                if current.is_some_and(|m| due(m) <= now && now < ends(m)) {
                    assert_eq!(title(&r).as_ref(), Some(&old.meeting.title), "keep current");
                }
            }
            match &r.displayed {
                Some(s) => {
                    let m = pending
                        .find(|m| m.identity() == s.meeting.identity)
                        .unwrap();
                    assert!(due(m) <= now);
                    assert_eq!(wake, Some(ends(m)));
                    if matches!(step, Join(false)) && prev.is_some() {
                        assert_eq!(s.phase, Phase::Failed);
                    }
                }
                None => {
                    let next = pending.map(due).reduce(f64::min);
                    assert!(next.is_none_or(|at| at > now), "missing due reminder");
                    assert_eq!(wake, next);
                }
            }
        }
    })
    .example(vec![Lead(Some(30)), Advance(69.5), Advance(0.5)])
    .example(vec![Advance(100.), Snapshot(2), Snapshot(7)])
    .example(vec![Advance(100.), Snapshot(0), Snapshot(7)])
    .example(vec![Advance(100.), Join(false), Join(true), Stale])
    .example(vec![Advance(100.), Dismiss, Snapshot(0), Snapshot(7)])
    .example(vec![Advance(100.), Advance(330.)])
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Dismiss,
    Stale,
    Streamer,
    Show,
    Hide,
    BusyDismiss,
    Join,
}

#[tear_pbt::test]
fn overlay_follows_shell_actions_while_hidden() {
    use Action::*;
    let action = gens::constant_from([Dismiss, Stale, Streamer, Show, Hide, BusyDismiss, Join]);
    property(gens::vec(action, 0..=5), |_, steps| {
        let mut rt = shell_rt();
        let mut app = rune::App::new(crate::spec());
        let handle = app.handle();
        rt.state.popup = Some(crate::popup::Popup::install(&mut app, handle));
        let mut overlay = app.overlays.pop().unwrap().into_overlay_host();
        let mut remaining = ["Alpha", "Beta"].into_iter();
        for step in std::iter::once(Hide).chain(steps) {
            let shown = rt.state.reminders.displayed.clone();
            rt.update(|s, tx| match step {
                Stale => s.reminder_action(ItemKey::from("stale"), None, tx),
                Streamer => {
                    s.toggle_streamer();
                }
                Show => s.shown(),
                Hide => s.hide(tx),
                Dismiss | BusyDismiss | Join => {
                    let Some(card) = shown else { return };
                    let key = card.meeting.key;
                    let dest = &card.meeting.links[0].0;
                    match step {
                        Join => {
                            let token = s.begin_launcher_join(dest).unwrap();
                            s.complete_join(token, true, tx);
                        }
                        BusyDismiss => {
                            let token = s.reminders.begin_join(&key, dest).unwrap();
                            s.reminder_action(key, None, tx);
                            s.complete_join(token, false, tx);
                            return;
                        }
                        _ => s.reminder_action(key, None, tx),
                    }
                    remaining.next();
                }
            });
            rt.frame(0.02);
            overlay.app.drain_updates();
            overlay.app.frame_split(0., 0.02);
            let tree = format!("{:?}", overlay.app.rt().accessibility_json());
            let expected = if rt.state.streamer || rt.state.visible {
                None
            } else {
                remaining.clone().next()
            };
            assert_eq!(title(&rt.state.reminders).as_deref(), expected);
            for name in ["Alpha", "Beta"] {
                assert_eq!(
                    tree.contains(name),
                    expected == Some(name),
                    "{step:?}: {tree}"
                );
            }
        }
    })
    .example(vec![Dismiss, Dismiss])
    .example(vec![Streamer, Streamer])
    .example(vec![Stale, Dismiss, Stale])
    .example(vec![Show, Hide, Dismiss])
    .example(vec![BusyDismiss, Join, Dismiss])
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn launcher_join_completion_settles_before_hide_guard() {
    let mut rt = shell_rt();
    let alpha = rt.state.calendar.as_ref().unwrap().reminders()[0]
        .identity
        .clone();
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
