use super::*;
use rune::{Env, Key, KeyEvent, Mods};
use sigil_core::{
    Action, Clip, Command, CommandId, CommandRef, Effect, Host, Item, ItemRef, Manifest, Outcome,
    Payload, PluginId, Query, Shortcut, View,
};
use std::sync::{Mutex, mpsc};
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("fixture");
type Job = Box<dyn FnOnce() + Send>;

// Keep fixture ranking and notebook but identify each shortcut by its payload.
#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);
impl Plugin for Recorder {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Applications").command(Command::view("notes", "Notebook"))
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        fixture::Fixture.open(cmd, host)
    }
    fn start(&self, host: Host) {
        host.publish(
            ["Calendar", "Calculator", "Camera", "Terminal"]
                .map(|name| {
                    Item::new(
                        name,
                        name,
                        Action::new("Open", Payload(format!("{name}:0").into())),
                    )
                    .action(
                        Action::new("Reveal", Payload(format!("{name}:1").into()))
                            .shortcut(Shortcut("cmd+enter")),
                    )
                })
                .into(),
        );
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        self.0.lock().unwrap().push(p.0.to_string());
        let notify = host.clone();
        host.spawn(move || {
            notify.emit(vec![
                Effect::Paste(Clip::text("late")),
                Effect::Hud("Finished".into()),
            ])
        });
        Outcome::Done(vec![])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    U,
    L,
    Back,
    Deliver,
    Up,
    Down,
    Enter,
    Modified,
    Menu,
    Escape,
    Notebook,
    Emit,
    Blur,
    Show,
}

enum RootAction {
    Open,
    Recorded(String),
    ToggleStreamer,
    Quit,
}

fn root_action(item: &ItemRef, index: usize) -> Option<RootAction> {
    if item.key.as_str().starts_with("command/") {
        return (index == 0).then_some(RootAction::Open);
    }
    if item.plugin == streamer::ID {
        if item.key.as_str() == "quit" {
            return (index == 0).then_some(RootAction::Quit);
        }
        assert_eq!(item.key.as_str(), "streamer", "known-shell-item");
        // The toggle has only a primary action and no Cmd+Enter shortcut.
        return (index == 0).then_some(RootAction::ToggleStreamer);
    }
    assert_eq!(item.plugin, ID, "known-recorder-item");
    Some(RootAction::Recorded(format!(
        "{}:{index}",
        item.key.as_str()
    )))
}

#[tear_pbt::test]
fn navigation_contract() {
    use Step::*;
    let step = gens::constant_from([
        U, L, Back, Deliver, Up, Down, Enter, Modified, Menu, Escape, Notebook, Emit, Blur, Show,
        Enter, Deliver, Emit,
    ]);
    let contract = property(gens::vec(step, 0..=12), |cx, steps| {
        let plugin = Arc::new(Recorder::default());
        let shell = Shell::new(None, vec![plugin.clone()], vec![]);
        let mut rt = App::new(spec())
            .with_state(shell)
            .headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        let (send, jobs) = mpsc::channel();
        rt.state.workers.deferred.set(send).unwrap();
        let mut searches: Vec<Job> = Vec::new();
        let mut effects: std::collections::VecDeque<(Job, bool)> =
            std::collections::VecDeque::new();
        let mut edited = false;
        let mut queued = None;
        for step in steps {
            let s = &rt.state;
            let streamer_before = s.streamer;
            let generation_before = s.generation;
            let depth = s.stack.len();
            let text = s.input.text.clone();
            let selected = s.list.selected().map(|h| h.item.clone());
            let mut expected = None;
            let mut invalidate = false;
            match step {
                Deliver => {
                    for job in searches.drain(..).rev() {
                        job();
                    }
                    if edited {
                        let search =
                            s.registry
                                .search_job(Query::new(&text), fixture::scores(), 100);
                        let hits = search();
                        let top = hits.first().map(|h| h.item.clone());
                        if let Some(index) = queued.take() {
                            cx.collect("queued-delivery");
                            expected = top.as_ref().and_then(|id| root_action(id, index));
                        }
                        rt.frame(0.02);
                        assert_eq!(
                            rt.state.list.selected().map(|h| &h.item),
                            top.as_ref(),
                            "fresh-selection"
                        );
                        edited = false;
                    } else {
                        rt.frame(0.02);
                        if let Some(id) = selected
                            && rt.state.list.hits.iter().any(|h| h.item == id)
                        {
                            assert_eq!(
                                rt.state.list.selected().unwrap().item,
                                id,
                                "retain-item-ref"
                            );
                        }
                    }
                }
                Emit => {
                    let Some((job, valid)) = effects.pop_front() else {
                        continue;
                    };
                    job();
                    cx.collect(if valid {
                        "current-effect"
                    } else {
                        "stale-effect"
                    });
                    if !s.visible {
                        // No toast overlay in headless mode: inspect the HUD at the drain boundary.
                        let batches = s.workers.drain(s.generation);
                        assert!(
                            matches!(&batches[..],[(_,_,e)] if matches!(&e[..],[Effect::Hud(t)] if t=="Finished")),
                            "hidden-hud-only"
                        );
                        continue;
                    }
                    rt.frame(0.02);
                    assert_eq!(
                        rt.take_copy_request().as_deref(),
                        valid.then_some("late"),
                        "paste-generation"
                    );
                    assert_eq!(
                        rt.state.hud.as_ref().map(|h| h.message.as_str()),
                        Some("Finished"),
                        "hud-delivered"
                    );
                }
                Notebook => {
                    rt.update(|s, tx| {
                        s.show_command(
                            CommandRef {
                                plugin: ID,
                                command: CommandId("notes"),
                            },
                            tx,
                        )
                    });
                    rt.frame(0.02);
                    assert_eq!(rt.state.stack.len(), 1, "command-pushed");
                    invalidate = true;
                }
                Show if !s.visible => {
                    rt.update(Shell::toggle);
                    rt.frame(0.02);
                    invalidate = true;
                }
                Show => continue,
                _ if !s.visible => continue,
                Blur => {
                    rt.update(Shell::hide);
                    rt.frame(0.02);
                }
                _ => {
                    let menu = s.list.action;
                    let mut note = None;
                    let event = match step {
                        U => Key::Text("u".into()).into(),
                        L => Key::Text("l".into()).into(),
                        Back => Key::Backspace.into(),
                        Up => Key::Up.into(),
                        Down => Key::Down.into(),
                        Escape => Key::Escape.into(),
                        Menu => KeyEvent {
                            key: Key::Command('k'),
                            mods: Mods::CMD,
                        },
                        Enter | Modified => {
                            let shortcut = step == Modified;
                            if edited {
                                queued = Some(usize::from(shortcut));
                            } else if let Some(id) = selected {
                                if depth == 0 {
                                    // Unbound Cmd+Enter falls through to the single-line editor's
                                    // submit handler. Deferred shortcuts only match explicit bindings.
                                    let index = if shortcut
                                        && id.plugin == ID
                                        && !id.key.as_str().starts_with("command/")
                                    {
                                        1
                                    } else {
                                        menu.unwrap_or_default()
                                    };
                                    expected = root_action(&id, index);
                                } else if !shortcut {
                                    note = Some((id, menu.unwrap_or_default()));
                                }
                            }
                            if shortcut {
                                KeyEvent {
                                    key: Key::Enter,
                                    mods: Mods::CMD,
                                }
                            } else {
                                Key::Enter.into()
                            }
                        }
                        _ => unreachable!(),
                    };
                    rt.key(event);
                    rt.frame(0.02);
                    if depth == 0 && rt.state.visible && text != rt.state.input.text {
                        edited = true;
                        if queued.take().is_some() {
                            cx.collect("edit-cancelled");
                        }
                    }
                    if depth > 0
                        && ((step == Escape && menu.is_none()) || (step == Back && text.is_empty()))
                    {
                        assert_eq!(rt.state.stack.len(), depth - 1, "view-popped");
                    }
                    if let Some((id, index)) = note {
                        invalidate = true;
                        if index == 0 {
                            assert_eq!(
                                rt.state.hud.as_ref().unwrap().message,
                                format!("Opened {}", id.key.as_str()),
                                "visible-note"
                            );
                        } else {
                            assert_eq!(rt.state.stack.len(), depth + 1, "nested-notebook");
                        }
                    }
                }
            }
            if matches!(expected, Some(RootAction::Open)) {
                assert_eq!(rt.state.stack.len(), 1, "command-pushed");
                invalidate = true;
            }
            if !rt.state.visible {
                assert!(
                    rt.state.stack.is_empty()
                        && rt.state.list.hits.is_empty()
                        && rt.state.input.text.is_empty(),
                    "hide-resets"
                );
                invalidate = true;
            }
            if invalidate {
                edited = false;
                queued = None;
            }
            // Direct effects bypass Recorder::perform. Check both the state transition
            // and dispatch count, including the absence of an unexpected toggle.
            let toggle = matches!(expected, Some(RootAction::ToggleStreamer));
            assert_eq!(
                rt.state.streamer,
                streamer_before ^ toggle,
                "streamer-state"
            );
            if toggle {
                assert_eq!(
                    rt.state.generation,
                    generation_before.wrapping_add(1),
                    "streamer-once"
                );
                cx.collect("streamer-toggle");
            }
            let calls = std::mem::take(&mut *plugin.0.lock().unwrap());
            assert_eq!(
                calls,
                match &expected {
                    Some(RootAction::Recorded(payload)) => vec![payload.clone()],
                    _ => vec![],
                },
                "visible-or-fresh-action"
            );
            if invalidate || expected.is_some() {
                for (_, valid) in &mut effects {
                    *valid = false;
                }
            }
            // Only the recorder spawns a late Paste. The toggle queues a search.
            if let Some(RootAction::Recorded(_)) = expected {
                cx.collect("root-action");
                effects.push_back((jobs.try_recv().unwrap(), true));
            }
            searches.extend(jobs.try_iter());
        }
    });
    let report = contract
        .example(vec![Up, Enter])
        .example(vec![Up, Modified])
        .example(vec![U, Deliver, Up, Enter])
        .example(vec![Enter, U, Deliver, Up, Enter, Emit, Deliver, Enter])
        .example(vec![U, Deliver, Up, Modified])
        .example(vec![Enter, Emit])
        .example(vec![L, Modified, Deliver])
        .example(vec![Down, L, Enter, Deliver, Enter, Emit])
        .example(vec![U, Modified, L, Deliver])
        .example(vec![Enter, Blur, Show, Emit])
        .example(vec![Notebook, Enter, Escape])
        .runs(16)
        .slow_case_ms(Some(8_000))
        .total_generation_timeout_ms(Some(60_000))
        .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[derive(Default)]
struct QueryLog {
    pending: Option<String>,
    edits: Vec<String>,
    submits: usize,
}

type Log = std::rc::Rc<std::cell::RefCell<QueryLog>>;

struct QueryView {
    multiline: bool,
    log: Log,
    rows: [sigil_core::Section; 1],
}

impl View for QueryView {
    fn title(&self) -> &str {
        "Query"
    }
    fn initial_query(&self) -> String {
        "seed".into()
    }
    fn multiline_query(&self) -> bool {
        self.multiline
    }
    fn take_query(&mut self) -> Option<String> {
        self.log.borrow_mut().pending.take()
    }
    fn set_query(&mut self, q: &str) {
        self.log.borrow_mut().edits.push(q.into());
    }
    fn screen(&self) -> sigil_core::Screen<'_> {
        sigil_core::Screen::List {
            sections: &self.rows,
        }
    }
    fn perform(&mut self, _: Payload, _: &Host) -> Outcome {
        self.log.borrow_mut().submits += 1;
        Outcome::Done(vec![])
    }
}

#[tear_pbt::test]
fn navigation_query_hooks() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Edit {
        Single,
        Multi,
        Secure,
        Type,
        Paste,
        Replace,
        Behind,
        ShiftEnter,
        Enter,
        Pop,
        Up,
        Down,
        Clear,
        Backspace,
        LongPaste,
    }
    use Edit::*;
    let step = gens::constant_from([
        Single, Multi, Secure, Type, Paste, Replace, Behind, ShiftEnter, Enter, Pop, Up, Down,
        Clear, Backspace, LongPaste,
    ]);
    let report = property(gens::vec(step, 1..=10), |_, steps| {
        let mut rt = App::new(spec())
            .with_state(Shell::new(
                None,
                vec![Arc::new(Recorder::default())],
                vec![],
            ))
            .headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        rt.state.streamer = true;
        let mut stack: Vec<(bool, bool, Log)> = vec![];
        for step in steps {
            let mut selected = None;
            let before = &rt.state.input;
            let mut expected = before.text.clone();
            let (a, b) = before.range();
            match step {
                Single | Multi | Secure => {
                    let multiline = step != Single;
                    let mut items: Vec<_> = ["run", "copy", "save"]
                        .into_iter()
                        .map(|id| Item::new(id, id, Action::new("Run", Payload(id.into()))))
                        .collect();
                    if step == Secure {
                        items[2] = items[2].clone().sensitive("Text");
                    }
                    let log = Log::default();
                    log.borrow_mut().pending = Some("first".into());
                    let view = QueryView {
                        multiline,
                        log: log.clone(),
                        rows: [sigil_core::Section { title: None, items }],
                    };
                    rt.update(|s, tx| s.push(ID, Box::new(view), tx));
                    assert_eq!(rt.state.input.is_secure(), step == Secure);
                    assert_eq!(log.borrow().edits, ["seed", "first"]);
                    stack.push((multiline, step == Secure, log));
                    selected = Some("first");
                }
                _ if stack.is_empty() => continue,
                Replace | Clear => {
                    let (multi, _, log) = stack.last().unwrap();
                    let text = if step == Clear {
                        ""
                    } else if *multi {
                        "a\nβ"
                    } else {
                        "β"
                    };
                    log.borrow_mut().pending = Some(text.into());
                    selected = Some(text);
                }
                Behind if stack.len() > 1 => {
                    stack[stack.len() - 2].2.borrow_mut().pending = Some("late".into());
                }
                Up | Down => {
                    let old = rt.state.list.index;
                    let caret = (before.anchor, before.focus);
                    rt.key(if step == Up { Key::Up } else { Key::Down }.into());
                    rt.frame(0.02);
                    assert_eq!(
                        rt.state.list.index,
                        (old + if step == Down { 1 } else { 2 }) % 3
                    );
                    assert_eq!((rt.state.input.anchor, rt.state.input.focus), caret);
                }
                Pop | Backspace if stack.len() > 1 && (step == Pop || before.text.is_empty()) => {
                    stack.pop();
                    let parent = stack.last().unwrap().2.borrow();
                    selected = parent.pending.as_ref().map(|_| "late");
                    expected = parent.edits.last().unwrap().clone();
                    drop(parent);
                    rt.key(
                        if step == Pop {
                            Key::Escape
                        } else {
                            Key::Backspace
                        }
                        .into(),
                    );
                }
                Type => {
                    expected.replace_range(a..b, "x");
                    rt.key(Key::Text("x".into()).into());
                }
                LongPaste if stack.last().unwrap().0 => {
                    let json = format!("[\n{}0\n]", "1,\n".repeat(17));
                    expected.replace_range(a..b, &json);
                    rt.paste(json);
                }
                Paste => {
                    rt.paste("a\nb");
                    if stack.last().unwrap().0 {
                        expected.replace_range(a..b, "a\nb");
                    }
                }
                ShiftEnter | Enter => {
                    let (multi, _, log) = stack.last().unwrap();
                    let count = log.borrow().submits;
                    rt.key(KeyEvent {
                        key: Key::Enter,
                        mods: Mods {
                            shift: step == ShiftEnter,
                            ..Default::default()
                        },
                    });
                    rt.frame(0.02);
                    if step == ShiftEnter && *multi {
                        expected.replace_range(a..b, "\n");
                        assert_eq!(log.borrow().submits, count);
                    }
                    if step == Enter {
                        assert_eq!(log.borrow().submits, count + 1);
                    }
                }
                _ => continue,
            }
            rt.frame(0.02);
            let (multi, _, log) = stack.last().unwrap();
            let input = &rt.state.input;
            assert_eq!(rt.state.stack.len(), stack.len());
            assert_eq!(input.is_secure(), stack.last().unwrap().1);
            if let Some(text) = selected {
                assert_eq!(input.range(), (0, text.len()));
                assert_eq!(input.text, text);
            } else if step != Paste || *multi {
                assert_eq!(input.text, expected);
            }
            if *multi && !input.is_secure() {
                let lines = input.text.split('\n').count();
                let (_, max) = rt.scroll_max_f64("query-scroll").unwrap();
                if lines > 6 && matches!(step, LongPaste | Type | ShiftEnter | Paste) {
                    assert_eq!(input.range(), (input.text.len(), input.text.len()));
                    let (_, offset) = rt.scroll_offset_f64("query-scroll").unwrap();
                    assert!(
                        (offset - max).abs() < 1.,
                        "end caret: offset={offset}, max={max}"
                    );
                }
                assert_eq!(
                    max > 1.,
                    lines > 6,
                    "scroll after six lines: {lines}, {max}"
                );
            }
            if !multi {
                assert!(!input.text.contains(['\n', '\r']));
            }
            assert_eq!(log.borrow().edits.last(), Some(&input.text));
            if step == Behind {
                assert!(stack[stack.len() - 2].2.borrow().pending.is_some());
            }
        }
    })
    .example(vec![
        Multi, Type, ShiftEnter, Paste, Enter, Single, Behind, Replace, Enter, Pop,
    ])
    .example(vec![Multi, LongPaste, Type, ShiftEnter, Up, Down])
    .example(vec![
        Secure, Replace, Type, Multi, Clear, Backspace, Single, Pop,
    ])
    .example(vec![Multi, Paste, Paste, Paste, Paste, Paste, Paste, Paste])
    .example(vec![Secure, Replace, ShiftEnter, Paste, Enter])
    .example(vec![Single, Paste, ShiftEnter, Multi, Replace, Type])
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs", report.runs);
}
