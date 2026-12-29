use super::*;
use calendar::Calendar;
use rune::{Env, Key, Runtime};
use sigil_calendar::{Access, Event, Failure, ID, Provider};
use sigil_core::{Frecency, Query};
use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};
use tear_pbt::prelude::*;

const LINKS: [&str; 3] = [
    "https://zoom.us/j/123?pwd=secret%2B1#room",
    "https://zoom.us/j/123?pwd=secret%2B2#room",
    "https://meet.google.com/abc-defg-hij",
];

#[derive(Default)]
struct Feed {
    access: Option<Access>,
    prompt: Option<Prompt>,
    empty: bool,
    fail: bool,
    single: bool,
    reversed: bool,
    reads: usize,
}

type Prompt = Box<dyn FnOnce(Result<Access, Failure>) + Send>;

struct Fake {
    epoch: i64,
    feed: Mutex<Feed>,
}

impl Fake {
    fn new() -> Self {
        Self {
            epoch: calendar::now(),
            feed: Default::default(),
        }
    }
}

impl Provider for Fake {
    fn access(&self) -> Access {
        self.feed.lock().unwrap().access.unwrap_or(Access::Readable)
    }
    fn request(&self, done: Prompt) {
        let mut feed = self.feed.lock().unwrap();
        assert!(feed.access.is_some());
        assert!(feed.prompt.replace(done).is_none());
    }
    fn events(&self, from: i64, until: i64) -> Result<Vec<Event>, Failure> {
        let mut feed = self.feed.lock().unwrap();
        assert_eq!(feed.access.unwrap_or(Access::Readable), Access::Readable);
        assert_eq!(until - from, 1801);
        feed.reads += 1;
        if feed.empty {
            return Ok(vec![]);
        }
        if feed.fail {
            return Err(Failure::Unavailable);
        }
        let event = |title: &str, offset, link: &str, notes| Event {
            id: title.into(),
            title: title.into(),
            start: self.epoch + offset,
            end: self.epoch + 3600,
            all_day: false,
            cancelled: false,
            declined: false,
            url: Some(link.into()),
            location: None,
            notes,
        };
        let first = usize::from(feed.reversed);
        let notes = (!feed.single).then(|| LINKS[1 - first].into());
        Ok(vec![
            event("Planning", 900, LINKS[2], None),
            event("Review", -300, LINKS[first], notes),
        ])
    }
}

// Reuse Rune's renderer, installing a fresh shell and isolated workers per case.
fn runtime() -> std::cell::RefCell<Runtime<Shell>> {
    let mut rt = App::new(spec())
        .with_state(Shell::new(None, vec![], vec![]))
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    std::cell::RefCell::new(rt)
}

fn setup(rt: &mut Runtime<Shell>, shell: Shell) {
    let wake = rt.state.workers.wake.get().unwrap().clone();
    rt.state = shell;
    rt.state.setup(wake);
}

type Job = Box<dyn FnOnce() + Send>;

fn settle(rt: &mut Runtime<Shell>, jobs: &mpsc::Receiver<Job>) {
    // Replacement can invalidate the catalog and schedule another search.
    for _ in 0..2 {
        for job in jobs.try_iter().collect::<Vec<_>>().into_iter().rev() {
            job();
        }
        rt.update(|s, tx| {
            s.poll(0., tx);
        });
    }
    assert!(rt.state.is_search_current());
    assert!(jobs.try_recv().is_err());
}

/// Run the next scheduled refresh, asserting the production 60s delay.
/// Timer jobs live on their own queue so `settle` never turns one fire
/// into an endless chain.
fn fire_timer(timers: &mpsc::Receiver<(Duration, Job)>) {
    let (delay, job) = timers.try_recv().expect("missing timer successor");
    assert_eq!(delay, Duration::from_secs(60));
    job();
}

/// Install controllable immediate and delayed queues on a shell's workers.
fn queues(shell: &Shell) -> (mpsc::Receiver<Job>, mpsc::Receiver<(Duration, Job)>) {
    let (send, jobs) = mpsc::channel();
    let (timer_send, timers) = mpsc::channel();
    shell.workers.deferred.set(send).unwrap();
    shell.workers.deferred_after.set(timer_send).unwrap();
    (jobs, timers)
}

fn edit(rt: &mut Runtime<Shell>, text: &str) {
    rt.update(|s, tx| {
        s.input.text = text.into();
        s.changed(tx);
    });
}

fn press(rt: &mut Runtime<Shell>, key: Key) {
    rt.key(key.into());
    rt.frame(0.02);
}

fn refresh(rt: &mut Runtime<Shell>, jobs: &mpsc::Receiver<Job>) {
    rt.state.registry.dispatch(&sigil_core::Event::PanelShown);
    settle(rt, jobs);
}

// One root row per occurrence, in start order, with every link as an
// action; destination payloads and labels are covered by the plugin property.
fn check(s: &Shell, populated: bool) {
    let expected: &[(&str, usize)] = match s.input.text.as_str() {
        _ if !populated || s.streamer => &[],
        "" | "e" => &[("Review", 2), ("Planning", 1)],
        "OoM" => &[("Review", 2)],
        "ANN" => &[("Planning", 1)],
        "secret" => &[],
        _ => unreachable!(),
    };
    let (calls, other) = s.list.hits.split_at(expected.len());
    for (hit, (title, links)) in calls.iter().zip(expected) {
        assert_eq!(hit.item.plugin, ID);
        assert_eq!(hit.item.key, hit.data.key);
        assert_eq!(hit.data.title, *title);
        assert_eq!(hit.data.actions.len(), *links);
    }
    assert!(s.root_hits.iter().all(|h| h.item.plugin != ID));
    assert!(
        other
            .iter()
            .map(|h| &h.item)
            .eq(s.root_hits.iter().map(|h| &h.item))
    );
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Refresh,
    Reverse,
    Deny,
    Fail,
    Replace,
    Toggle,
    Down,
    Type(&'static str),
    Show,
}

#[derive(Debug, Clone, Copy)]
enum Picker {
    Rev,
    Link,
    Invite,
    Streamer,
}

#[derive(Debug, Clone, Copy)]
enum Activation {
    Open,
    OpenError,
    Expire,
    Revoke,
    Stop,
    Replace,
    Edit,
}

#[tear_pbt::test]
fn calendar_session() {
    use Step::*;
    let runtime = runtime();
    let steps = gens::constant_from([
        Refresh,
        Reverse,
        Deny,
        Fail,
        Replace,
        Toggle,
        Down,
        Show,
        Type("OoM"),
        Type("ANN"),
        Type("secret"),
        Type(""),
    ]);
    let activation = gens::constant_from([
        Activation::Open,
        Activation::Expire,
        Activation::Revoke,
        Activation::Stop,
        Activation::Replace,
        Activation::Edit,
        Activation::OpenError,
    ]);
    property(
        (
            gens::vec(steps, 1..=12),
            gens::constant_from([0usize, 1]),
            gens::bool(),
            gens::constant_from([Picker::Rev, Picker::Link, Picker::Invite, Picker::Streamer]),
            activation,
        ),
        |_, (steps, index, second, picker, activation)| {
            let fake = Arc::new(Fake::new());
            let install = || Arc::new(Calendar::new(fake.clone(), Default::default()));
            let calendar = install();
            let mut shell = Shell::new(
                None,
                vec![calendar.clone(), Arc::new(streamer::Sigil)],
                vec![],
            );
            shell.calendar = Some(calendar);
            let path = shell
                .workers
                .sandbox
                .as_ref()
                .unwrap()
                .path()
                .join("frecency.json");
            shell.history = Some(Frecency::load(&path));
            let (jobs, timers) = queues(&shell);
            let mut rt = runtime.borrow_mut();
            setup(&mut rt, shell);
            rt.frame(0.01);
            settle(&mut rt, &jobs);
            assert_eq!(fake.feed.lock().unwrap().reads, 1);
            let mut populated = true;
            let mut reversed = false;
            check(&rt.state, populated);
            assert_eq!(rt.state.list.index, 0);
            for step in steps.into_iter().chain([Type(""), Refresh]) {
                let selected = rt.state.list.selected().map(|h| h.item.clone());
                let reads = fake.feed.lock().unwrap().reads;
                let had_meetings = populated;
                let mut read = false;
                match step {
                    Refresh | Reverse | Deny | Fail | Replace | Show => {
                        reversed ^= matches!(step, Reverse);
                        {
                            let mut feed = fake.feed.lock().unwrap();
                            feed.access = matches!(step, Deny).then_some(Access::Denied);
                            feed.fail = matches!(step, Fail);
                            feed.reversed = reversed;
                        }
                        populated = !matches!(step, Deny | Fail);
                        read = !matches!(step, Deny);
                        if matches!(step, Show) {
                            rt.state.shown();
                        } else {
                            rt.state.registry.dispatch(&sigil_core::Event::PanelShown);
                            rt.state.registry.dispatch(&sigil_core::Event::PanelShown);
                        }
                        if matches!(step, Replace) {
                            let old = rt.state.calendar.replace(install()).unwrap();
                            rt.state
                                .registry
                                .replace(rt.state.calendar.clone().unwrap())
                                .unwrap();
                            settle(&mut rt, &jobs);
                            assert!(old.rows(&Query::new("")).is_empty());
                            // The replaced calendar's queued timer is stale:
                            // firing it queues no read and no successor.
                            let reads = fake.feed.lock().unwrap().reads;
                            fire_timer(&timers);
                            assert!(jobs.try_recv().is_err());
                            assert_eq!(fake.feed.lock().unwrap().reads, reads);
                        }
                    }
                    Toggle => {
                        assert!(rt.state.toggle_streamer().is_none());
                    }
                    Down => {
                        rt.key(Key::Down.into());
                        rt.frame(0.02);
                    }
                    Type(text) => edit(&mut rt, text),
                }
                settle(&mut rt, &jobs);
                assert_eq!(fake.feed.lock().unwrap().reads, reads + usize::from(read));
                check(&rt.state, populated);
                if matches!(step, Refresh | Reverse | Deny | Fail) {
                    let list = &rt.state.list;
                    let retained = list
                        .hits
                        .iter()
                        .position(|h| Some(&h.item) == selected.as_ref());
                    assert_eq!(list.index, retained.unwrap_or_default());
                }
                if matches!(step, Show)
                    && had_meetings
                    && !rt.state.streamer
                    && rt.state.input.text.is_empty()
                {
                    assert_eq!(rt.state.list.index, 0);
                }
            }
            if rt.state.streamer {
                rt.state.toggle_streamer();
                settle(&mut rt, &jobs);
            }
            rt.state.shown();
            settle(&mut rt, &jobs);
            rt.frame(0.01);
            for _ in 0..index {
                rt.key(Key::Down.into());
                rt.frame(0.02);
            }
            assert_eq!(rt.state.list.index, index);
            if index == 0 {
                // OoM keeps Review on top; Escape must retain the actual query.
                // Pending search must not let toggle_actions open the stale
                // Calendar menu; deferred submit opens the chooser, no launch.
                edit(&mut rt, "OoM");
                rt.update(|s, tx| s.toggle_actions(tx));
                assert_eq!(rt.state.list.action, None);
                rt.update(|s, tx| s.submit(tx));
                assert!(rt.take_url_requests().is_empty());
                settle(&mut rt, &jobs);
                assert_eq!(rt.state.list.selected().unwrap().data.title, "Review");
                assert_eq!(rt.state.list.action, Some(0));
                assert!(rt.take_url_requests().is_empty());
                press(&mut rt, Key::Down);
                assert_eq!(rt.state.list.action, Some(1));
                press(&mut rt, Key::Escape);
                assert_eq!(rt.state.list.action, None);
                assert_eq!(rt.state.input.text, "OoM");
                match picker {
                    // Highlight follows the destination, not the index.
                    Picker::Rev => {
                        press(&mut rt, Key::Enter);
                        press(&mut rt, Key::Down);
                        fake.feed.lock().unwrap().reversed = !reversed;
                        reversed = !reversed;
                        refresh(&mut rt, &jobs);
                        assert_eq!(rt.state.list.action, Some(0));
                        press(&mut rt, Key::Escape);
                    }
                    Picker::Link => {
                        press(&mut rt, Key::Enter);
                        press(&mut rt, Key::Down);
                        fake.feed.lock().unwrap().single = true;
                        refresh(&mut rt, &jobs);
                        assert_eq!(rt.state.list.action, None);
                        fake.feed.lock().unwrap().single = false;
                        refresh(&mut rt, &jobs);
                    }
                    Picker::Invite => {
                        press(&mut rt, Key::Enter);
                        fake.feed.lock().unwrap().fail = true;
                        refresh(&mut rt, &jobs);
                        assert_eq!(rt.state.list.action, None);
                        fake.feed.lock().unwrap().fail = false;
                        refresh(&mut rt, &jobs);
                        rt.state.shown();
                        settle(&mut rt, &jobs);
                    }
                    Picker::Streamer => {
                        press(&mut rt, Key::Enter);
                        rt.state.toggle_streamer();
                        settle(&mut rt, &jobs);
                        assert_eq!(rt.state.list.action, None);
                        rt.state.toggle_streamer();
                        settle(&mut rt, &jobs);
                        rt.state.shown();
                        settle(&mut rt, &jobs);
                    }
                }
                assert_eq!(rt.state.list.selected().unwrap().data.title, "Review");
            }
            let zoom = if reversed { [1, 0] } else { [0, 1] };
            let target = if index == 0 {
                zoom[usize::from(second)]
            } else {
                2
            };
            // Open and highlight while valid, then invalidate; synchronous
            // submit runs the stale action through the destination recheck.
            if index == 0 {
                press(&mut rt, Key::Enter);
                assert_eq!(rt.state.list.action, Some(0));
                assert!(rt.take_url_requests().is_empty());
                if second {
                    press(&mut rt, Key::Down);
                }
                assert_eq!(rt.state.list.action, Some(usize::from(second)));
            }
            match activation {
                Activation::Open => {}
                Activation::OpenError => rt.state.calendar_open_failure = true,
                Activation::Expire => rt.state.calendar.as_ref().unwrap().expire_meetings(),
                Activation::Revoke => fake.feed.lock().unwrap().access = Some(Access::Denied),
                Activation::Stop => rt.state.calendar.as_ref().unwrap().stop(),
                Activation::Replace => {
                    let next = install();
                    rt.state.registry.replace(next.clone()).unwrap();
                    rt.state.calendar = Some(next);
                    jobs.try_recv().unwrap()();
                }
                Activation::Edit => edit(&mut rt, "secret"),
            }
            rt.update(|s, tx| s.submit(tx));
            settle(&mut rt, &jobs);
            rt.frame(0.02);
            rt.frame(0.02);
            let requests = rt.take_url_requests();
            if matches!(activation, Activation::Open) {
                assert_eq!(requests, [LINKS[target]]);
                assert!(!rt.state.visible);
            } else {
                if matches!(activation, Activation::OpenError) {
                    assert_eq!(requests, [LINKS[target]]);
                } else {
                    assert!(requests.is_empty());
                }
                assert!(rt.state.visible);
                if !matches!(activation, Activation::Edit) {
                    assert_eq!(
                        rt.state.hud.as_ref().unwrap().message,
                        "Couldn't open meeting"
                    );
                }
            }
            assert!(rt.state.history.as_ref().unwrap().snapshot(0).is_empty());
            assert!(!path.exists());
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Clone, Copy, Debug)]
enum Interaction {
    None,
    Type,
    Navigate,
    Menu,
}

#[tear_pbt::test]
fn cold_refresh() {
    use Interaction::{Menu, Navigate, Type};
    let runtime = runtime();
    property(
        (
            gens::constant_from([Interaction::None, Type, Navigate, Menu]),
            gens::bool(),
            gens::vec(gens::bool(), 1..=5),
        ),
        |_, (interaction, empty, drops)| {
            let fake = Arc::new(Fake::new());
            fake.feed.lock().unwrap().empty = empty;
            let calendar = Arc::new(Calendar::new(fake.clone(), Default::default()));
            let mut shell = Shell::new(
                None,
                vec![calendar.clone(), Arc::new(streamer::Sigil)],
                // Keep two stable ordinary rows even with no usage history.
                vec!["One".into(), "Two".into()],
            );
            shell.calendar = Some(calendar.clone());
            let (jobs, timers) = queues(&shell);
            let mut rt = runtime.borrow_mut();
            setup(&mut rt, shell);
            let initial = jobs.try_recv().unwrap();
            rt.state.shown();
            settle(&mut rt, &jobs);
            rt.frame(0.02);
            assert_eq!(fake.feed.lock().unwrap().reads, 0);
            match interaction {
                Interaction::None => {}
                Type => edit(&mut rt, "e"),
                Navigate => rt.key(Key::Down.into()),
                Menu => rt.click("footer-actions"),
            }
            rt.frame(0.02);
            settle(&mut rt, &jobs);
            let selected = rt.state.list.selected().unwrap().item.clone();
            assert_ne!(selected.plugin, ID);
            if matches!(interaction, Navigate) {
                assert_eq!(rt.state.list.index, 1);
            }
            if matches!(interaction, Menu) {
                assert_eq!(rt.state.list.action, Some(0));
            }
            initial();
            settle(&mut rt, &jobs);
            assert_eq!(fake.feed.lock().unwrap().reads, 1);
            check(&rt.state, !empty);
            if empty {
                assert_eq!(rt.state.list.selected().unwrap().item, selected);
                fake.feed.lock().unwrap().empty = false;
                fire_timer(&timers);
                settle(&mut rt, &jobs);
                check(&rt.state, true);
            }
            if !empty && matches!(interaction, Interaction::None) {
                assert_eq!(rt.state.list.index, 0);
            } else {
                assert_eq!(rt.state.list.selected().unwrap().item, selected);
                if matches!(interaction, Menu) {
                    assert_eq!(rt.state.list.action, Some(0));
                }
            }
            // A discarded current job invalidates the snapshot. An obsolete one
            // must neither clear a newer snapshot nor release its reservation.
            for stale in drops {
                let reads = fake.feed.lock().unwrap().reads;
                fire_timer(&timers);
                let job = jobs.try_recv().unwrap();
                if stale {
                    fake.feed.lock().unwrap().access = Some(Access::Denied);
                    rt.state.registry.dispatch(&sigil_core::Event::PanelShown);
                    fake.feed.lock().unwrap().access = None;
                    rt.state.registry.dispatch(&sigil_core::Event::PanelShown);
                    let newer = jobs.try_recv().unwrap();
                    drop(job);
                    newer();
                } else {
                    drop(job);
                    settle(&mut rt, &jobs);
                    check(&rt.state, false);
                    assert_eq!(fake.feed.lock().unwrap().reads, reads);
                    fire_timer(&timers);
                }
                settle(&mut rt, &jobs);
                check(&rt.state, true);
                assert_eq!(fake.feed.lock().unwrap().reads, reads + 1);
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn permission_lifecycle() {
    property(
        (
            gens::constant_from([Access::Unknown, Access::WriteOnly, Access::Denied]),
            gens::bool(),
            gens::bool(),
        ),
        |_, (initial, grant, replace)| {
            let fake = Arc::new(Fake::new());
            fake.feed.lock().unwrap().access = Some(initial);
            let install = || Arc::new(Calendar::new(fake.clone(), Default::default()));
            let calendar = install();
            let shell = Shell::new(None, vec![calendar.clone()], vec![]);
            let (jobs, timers) = queues(&shell);
            shell.registry.start();
            jobs.try_recv().unwrap()();
            shell.registry.dispatch(&sigil_core::Event::PanelShown);
            assert!(fake.feed.lock().unwrap().prompt.is_none());
            let (done, signals) = mpsc::channel();
            calendar.request_access(move || done.send(()).unwrap());
            calendar.request_access(|| panic!("duplicate prompt"));
            let prompt = fake.feed.lock().unwrap().prompt.take();
            assert_eq!(prompt.is_some(), initial != Access::Denied);
            if let Some(prompt) = prompt {
                if replace {
                    shell.registry.replace(install()).unwrap();
                    jobs.try_recv().unwrap()();
                    // The replaced calendar's queued timer must not read
                    // or reschedule; the replacement's timer stays queued.
                    fire_timer(&timers);
                    assert!(jobs.try_recv().is_err());
                }
                let access = if grant {
                    Access::Readable
                } else {
                    Access::Denied
                };
                fake.feed.lock().unwrap().access = Some(access);
                prompt(Ok(access));
                assert_eq!(signals.try_recv().is_ok(), !replace);
            }
            let readable = initial != Access::Denied && grant && !replace;
            if readable {
                jobs.try_recv().unwrap()();
            }
            assert!(jobs.try_recv().is_err());
            assert_eq!(fake.feed.lock().unwrap().reads, usize::from(readable));
            assert_eq!(
                calendar.rows(&Query::new("")).len(),
                if readable { 2 } else { 0 }
            );
            // Exactly one 60s timer remains pending for the live calendar.
            let (delay, _) = timers.try_recv().unwrap();
            assert_eq!(delay, Duration::from_secs(60));
            assert!(timers.try_recv().is_err());
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

pub(super) fn reminder_tree(shell: &mut Shell) -> impl FnMut() -> String + use<> {
    let mut app = App::new(spec());
    let handle = app.handle();
    shell.popup = Some(popup::Popup::install(&mut app, handle));
    let mut overlay = app.overlays.pop().unwrap().into_overlay_host();
    move || {
        overlay.app.drain_updates();
        overlay.app.frame_split(0., 0.02);
        format!("{:?}", overlay.app.rt().accessibility_json())
    }
}

#[tear_pbt::test]
fn timer_refresh() {
    use Invalidation::*;
    #[derive(Clone, Copy, Debug)]
    enum Invalidation {
        Revoke,
        Fail,
        Stop,
        Replace,
    }
    let runtime = runtime();
    let overlaps = gens::vec(gens::bool(), 1..=5);
    let invalidate = gens::constant_from([Revoke, Fail, Stop, Replace]);
    property((overlaps, invalidate), |_, (overlaps, change)| {
        let mut provider = Fake::new();
        provider.epoch += 300; // Review starts now.
        let fake = Arc::new(provider);
        fake.feed.lock().unwrap().empty = true;
        let calendar = Arc::new(Calendar::new(fake.clone(), Default::default()));
        let mut shell = Shell::new(None, vec![calendar.clone()], vec![]);
        shell.calendar = Some(calendar.clone());
        let (jobs, timers) = queues(&shell);
        let mut tree = reminder_tree(&mut shell);
        let mut visible = || tree().contains("Review");
        let mut rt = runtime.borrow_mut();
        setup(&mut rt, shell);
        settle(&mut rt, &jobs);
        let reads = |fake: &Fake| fake.feed.lock().unwrap().reads;
        assert_eq!(reads(&fake), 1);
        assert!(calendar.rows(&Query::new("")).is_empty());
        // Hidden: nothing dispatches PanelShown, so the timer fire
        // alone discovers the newly scheduled meeting.
        rt.state.visible = false;
        fake.feed.lock().unwrap().empty = false;
        fire_timer(&timers);
        settle(&mut rt, &jobs);
        let mut expected = 2;
        assert_eq!(reads(&fake), expected);
        assert_eq!(calendar.rows(&Query::new("")).len(), 2);
        // The hidden snapshot is not projected into the root list.
        check(&rt.state, false);
        assert!(visible());
        // Showing projects the cached rows before the fresh PanelShown
        // read (still queued) completes.
        rt.state.shown();
        assert_eq!(reads(&fake), expected);
        check(&rt.state, true);
        settle(&mut rt, &jobs);
        assert!(!visible());
        expected += 1;
        assert_eq!(reads(&fake), expected);
        rt.state.visible = false;
        for overlap in overlaps {
            fire_timer(&timers);
            if overlap {
                // A fire while a read is pending queues no second read,
                // but its successor is still scheduled.
                let pending = jobs.try_recv().unwrap();
                fire_timer(&timers);
                assert!(jobs.try_recv().is_err());
                pending();
            }
            settle(&mut rt, &jobs);
            expected += 1;
            assert_eq!(reads(&fake), expected);
            assert_eq!(calendar.rows(&Query::new("")).len(), 2);
            assert!(!rt.state.visible);
            assert!(visible());
        }
        // Exactly one 60s successor remains, including after an overlap.
        let (delay, fire) = timers.try_recv().expect("missing timer successor");
        assert_eq!(delay, Duration::from_secs(60));
        assert!(timers.try_recv().is_err());

        // Hold the old read until after replacement or revocation.
        let old = calendar.reminders().remove(0);
        fire();
        let pending = jobs.try_recv().unwrap();
        match change {
            Revoke => fake.feed.lock().unwrap().access = Some(Access::Denied),
            Fail => fake.feed.lock().unwrap().fail = true,
            Stop => calendar.stop(),
            Replace => {
                fake.feed.lock().unwrap().empty = true;
                let next = Arc::new(Calendar::new(fake.clone(), Default::default()));
                rt.state.registry.replace(next.clone()).unwrap();
                rt.state.calendar = Some(next);
            }
        }
        settle(&mut rt, &jobs);
        assert_eq!(visible(), matches!(change, Fail), "{change:?} before read");
        let before = reads(&fake);
        pending();
        settle(&mut rt, &jobs);
        assert_eq!(reads(&fake), before + usize::from(matches!(change, Fail)));
        assert!(!visible(), "{change:?} after read");
        rt.update(|s, tx| s.reminder_action(old.key, Some(old.links[0].key.clone()), tx));
        rt.frame(0.02);
        assert!(rt.take_url_requests().is_empty());
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
