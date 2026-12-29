use super::*;
use crate::calendar::Calendar;
use tear_pbt::prelude::*;

const BASE: i64 = 1_760_000_000;

const CASES: [(&str, i64, i64); 3] = [
    ("Alpha", 600, 900),
    ("Beta", 660, 960),
    ("Gamma", 1200, 1500),
];

fn title(r: &Reminders) -> Option<&str> {
    r.displayed.as_ref().map(|s| s.meeting.title.as_str())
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
    Empty,
    BetaOnly,
    Restore,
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
        Empty,
        BetaOnly,
        Restore,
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
        let links = "https://zoom.us/j/123456789 https://meet.google.com/abc-defg-hij";
        let events = CASES.map(|(id, start, _)| crate::fixture::event(id, BASE + start, links));
        let meets = sigil_calendar::select(events.into(), BASE, &[]);
        let ends = |m: &Meeting| {
            let (_, _, end) = CASES.iter().find(|(id, _, _)| *id == m.title).unwrap();
            (BASE + end) as f64
        };
        let mut r = Reminders::default();
        let mut present = meets.as_slice();
        let mut now = BASE as f64 + 500.;
        let mut lead = Some(60);
        let mut settled = Vec::new();
        let mut last_token = None;
        for step in steps {
            match step {
                Advance(delta) => now += delta,
                Empty => present = &[],
                BetaOnly => present = &meets[1..2],
                Restore => present = &meets,
                Lead(value) => lead = value,
                Dismiss => {
                    if let Some(s) = r.displayed.clone() {
                        assert!(r.dismiss(&s.meeting.key), "dismiss displayed");
                        settled.push(s.meeting.title);
                    } else {
                        assert!(!r.dismiss(&meets[0].key));
                    }
                }
                Join(opened) => {
                    if let Some(s) = r.displayed.clone() {
                        let choice = &s.meeting.links[usize::from(opened)].key;
                        let token = r.begin_join(&s.meeting.key, choice).expect("join current");
                        assert!(r.begin_join(&s.meeting.key, choice).is_none());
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
                        assert!(r.begin_join(&bogus, &s.meeting.links[0].key).is_none());
                        assert!(r.begin_join(&s.meeting.key, &bogus).is_none());
                    }
                    if let Some(t) = last_token {
                        assert!(!r.finish_join(t, true), "stale completion refused");
                    }
                }
            }
            let prev = r.displayed.clone();
            let (_, wake) = r.evaluate(now, lead, present);
            for m in &meets {
                if settled.contains(&m.title) && now < ends(m) {
                    assert!(r.is_settled(&m.identity()), "settlement survives refresh");
                }
            }
            let Some(lead) = lead else {
                assert!(r.displayed.is_none() && wake.is_none());
                continue;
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
                    assert_eq!(title(&r), Some(old.meeting.title.as_str()), "keep current");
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
    .example(vec![Advance(100.), BetaOnly, Restore])
    .example(vec![Advance(100.), Empty, Restore])
    .example(vec![Advance(100.), Join(false), Join(true), Stale])
    .example(vec![Advance(100.), Dismiss, Empty, Restore])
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
        let mut tree = crate::calendar_props::reminder_tree(&mut rt.state);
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
                    let dest = &card.meeting.links[0].key;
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
            let tree = tree();
            let hidden = rt.state.streamer || rt.state.visible;
            let expected = remaining.as_slice().first().copied().filter(|_| !hidden);
            assert_eq!(title(&rt.state.reminders), expected);
            for name in ["Alpha", "Beta"] {
                assert_eq!(tree.contains(name), expected == Some(name), "{tree}");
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
    rt.update(Shell::hide);
    rt.frame(0.02);
    let alpha = &rt.state.reminders.displayed.as_ref().unwrap().meeting;
    assert_eq!(alpha.title, "Alpha");
    let id = alpha.identity.clone();
    rt.update(|s, _| s.shown());
    assert!(rt.state.visible);
    rt.update(|s, tx| s.submit(tx));
    rt.frame(0.02);
    rt.frame(0.02);
    assert!(!rt.state.visible, "launcher hid after open");
    assert!(rt.state.reminders.is_settled(&id), "completion settles");
    assert_eq!(title(&rt.state.reminders), Some("Beta"));
}
