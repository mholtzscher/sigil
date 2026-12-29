use super::*;
use crate::navigation::{
    InputSource::{Clipboard, Edited, Pasted},
    QueryMode::{self, Bar, Chip, Editor},
};
use rune::{Env, Key, KeyEvent, Mods};
use sigil_core::{
    Action, Clip, Command, CommandId, CommandRef, Effect, Host, Item, ItemRef, Manifest, Outcome,
    Payload, PluginId, Query, Run, Shortcut, View,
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
    Open,
    Toggle,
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
        Enter, Deliver, Emit, Open, Open, Toggle,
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
            let visible_before = s.visible;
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
                Open => {
                    // Collect first: `continue` arms may have left jobs queued.
                    searches.extend(jobs.try_iter());
                    rt.update(|s, tx| s.open_launcher(tx));
                    rt.frame(0.02);
                    assert!(rt.state.visible, "open-shows");
                    if visible_before {
                        assert_eq!(rt.state.input.text, text, "open-preserves-query");
                        assert_eq!(
                            rt.state.generation, generation_before,
                            "open-preserves-generation"
                        );
                        assert_eq!(
                            rt.state.list.selected().map(|h| &h.item),
                            selected.as_ref(),
                            "open-preserves-selection"
                        );
                        assert!(jobs.try_recv().is_err(), "open-issues-no-search");
                    } else {
                        invalidate = true;
                    }
                }
                Toggle => {
                    rt.update(Shell::toggle);
                    rt.frame(0.02);
                    assert_eq!(rt.state.visible, !visible_before, "toggle-flips-visibility");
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
        .example(vec![Toggle, Open, U, Deliver, Down, Open])
        .example(vec![U, Deliver, Down, Open, Open, Toggle])
        .example(vec![Enter, Open, Emit])
        .runs(16)
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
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

fn check_query(rt: &rune::Runtime<Shell>, multi: bool, secure: bool) {
    let s = &rt.state;
    let elements = rt.elements();
    let rect = |key: &str| {
        elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    };
    let [x, y, w, h] = rect("query-header");
    assert!((h - 60.).abs() <= 0.5, "header height: {h}");
    assert_eq!(s.supports_multiline_query(), multi);
    assert_eq!(s.input.is_secure(), secure);
    assert_eq!(s.chip_input.is_secure(), secure);
    let text = &s.input.text;
    if !multi {
        assert_eq!(s.query_mode, Bar);
    }
    if multi {
        assert_eq!(s.list.hits.len(), 3);
        for hit in &s.list.hits {
            let mut actions = hit
                .data
                .actions
                .iter()
                .enumerate()
                .filter(|(_, a)| matches!(a.run, Run::Effect(Effect::EditInput)));
            let (index, action) = actions.next().expect("missing Edit Input");
            assert!(actions.next().is_none(), "duplicate Edit Input");
            assert_eq!(action.title, "Edit Input");
            if hit.item.key.as_str() == "error" {
                assert_eq!(index, 0);
                assert!(action.shortcut.is_none());
            } else {
                assert_eq!(index, 1);
                assert_eq!(action.shortcut, Some(Shortcut("cmd+e")));
            }
        }
    }
    match s.query_mode {
        Bar => assert!(!text.contains(['\n', '\r'])),
        Chip { source } => {
            assert!(text.contains('\n') && !text.contains('\r'));
            assert!(s.chip_input.text.is_empty());
            assert!(!s.input.focused && s.chip_input.focused);
            if rt.viewport().0 == 420. {
                for key in ["query-header", "query-chip", "query", "query-esc"] {
                    let [left, _, width, _] = rect(key);
                    assert!(
                        left >= 0. && width > 0. && left + width <= 420.5,
                        "{key}: {:?}",
                        rect(key)
                    );
                }
            }
            let [left, top, width, height] = rect("query-chip");
            assert!(
                top >= y && top + height <= y + h && left + width <= rect("query")[0],
                "chip {:?}, query {:?}, header {:?}",
                rect("query-chip"),
                rect("query"),
                rect("query-header")
            );
            if secure {
                assert_eq!(s.chip_summary(), "Masked input");
            } else {
                let origin = match source {
                    Clipboard => "Clipboard · ",
                    Pasted => "Pasted · ",
                    Edited => "",
                };
                let lines = text.lines().count();
                let unit = if lines == 1 { "line" } else { "lines" };
                let size = match text.len() {
                    1023 => "1023 B".to_owned(),
                    1024 | 1025 => "1.0 KB".to_owned(),
                    2049 => "2.0 KB".to_owned(),
                    bytes => format!("{bytes} B"),
                };
                assert_eq!(s.chip_summary(), format!("{origin}{lines} {unit} · {size}"));
            }
        }
        Editor => {
            let [left, top, width, height] = rect("query-editor-scroll");
            assert!(left > x + w / 3. && top >= y + h && width > 0. && height > 0.);
            assert!(rect("query-editor")[0] >= left);
            if !secure && text.lines().count() >= 32 {
                assert!(rt.scroll_max_f64("query-editor-scroll").unwrap().1 > 1.);
            }
        }
    }
}

#[tear_pbt::test]
fn navigation_query_hooks() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum QueryStep {
        Single,
        Multi,
        Secure,
        Type,
        Paste,
        LongPaste,
        PlainPaste,
        Replace,
        Crlf,
        Clear,
        Behind,
        ShiftEnter,
        Enter,
        Escape,
        Toggle,
        Done,
        EditInput,
        Up,
        Down,
        Backspace,
        Delete,
        ClickEdit,
        ClickClear,
        Copy,
        Cut,
        FailedCut,
        StaleCut,
        Menu,
        Narrow,
        Bytes(usize),
    }
    use QueryStep::*;
    struct ViewState {
        kind: QueryStep,
        log: Log,
        parent: (QueryMode, String),
        queued: bool,
    }
    let step = gens::constant_from([
        Single, Multi, Secure, Type, Paste, LongPaste, PlainPaste, Replace, Crlf, Clear, Behind,
        ShiftEnter, Enter, Escape, Toggle, Done, EditInput, Up, Down, Backspace, Delete, ClickEdit,
        ClickClear, Copy, Cut, FailedCut, StaleCut, Menu,
    ]);
    let report = property(gens::vec(step, 1..=12), |_, steps| {
        let mut rt = App::new(spec())
            .with_state(Shell::new(
                None,
                vec![Arc::new(Recorder::default())],
                vec![],
            ))
            .headless_runtime(
                if steps.contains(&Narrow) {
                    (420., SIZE.1)
                } else {
                    SIZE
                },
                Env::new(true, 1.),
            );
        rt.frame(0.);
        rt.state.streamer = true;
        let mut stack: Vec<ViewState> = vec![];
        for step in steps {
            let before = &rt.state.input;
            let mut expected = before.text.clone();
            let mut mode = rt.state.query_mode;
            let editing = mode == Editor;
            let chip = matches!(mode, Chip { .. });
            let multi = rt.state.supports_multiline_query();
            // Rune replaces the whole pristine masked value on its first multiline edit.
            let (a, b) = if before.is_secure()
                && before.is_pristine()
                && (mode == Editor || (multi && step == ShiftEnter))
            {
                (0, expected.len())
            } else {
                before.range()
            };
            let at_end = b == expected.len();
            let mut selected = false;
            let index = rt.state.list.index;
            let caret = (before.anchor, before.focus);
            let cmd = |key| KeyEvent {
                key,
                mods: Mods::CMD,
            };
            match step {
                Single | Multi | Secure => {
                    let mut items: Vec<_> = ["run", "copy", "save"]
                        .into_iter()
                        .map(|id| Item::new(id, id, Action::new("Run", Payload(id.into()))))
                        .collect();
                    if step != Single {
                        items[1] = Item::new(
                            "error",
                            "Invalid input",
                            Action::new("Edit Input", Effect::EditInput),
                        );
                    }
                    if step == Secure {
                        items[2] = items[2].clone().sensitive("Text");
                    }
                    let log = Log::default();
                    log.borrow_mut().pending = Some("first".into());
                    let view = QueryView {
                        multiline: step != Single,
                        log: log.clone(),
                        rows: [sigil_core::Section { title: None, items }],
                    };
                    rt.update(|s, tx| s.push(ID, Box::new(view), tx));
                    assert_eq!(log.borrow().edits, ["seed", "first"]);
                    stack.push(ViewState {
                        kind: step,
                        log,
                        parent: (mode, expected),
                        queued: false,
                    });
                    mode = Bar;
                    expected = "first".into();
                    selected = true;
                }
                _ if stack.is_empty() => {}
                Narrow | Bytes(_) if multi => {
                    expected = match step {
                        Narrow => format!("a\nb\nc\nd\n{}", "x".repeat(105)),
                        Bytes(n) => format!("β\n{}", "x".repeat(n - 3)),
                        _ => unreachable!(),
                    };
                    stack.last().unwrap().log.borrow_mut().pending = Some(expected.clone());
                    mode = Chip { source: Clipboard };
                }
                Replace | Crlf | Clear => {
                    let raw = match step {
                        Clear => "",
                        Crlf if multi => "a\r\nb",
                        Replace if multi => "a\nβ",
                        _ => "β",
                    };
                    stack.last().unwrap().log.borrow_mut().pending = Some(raw.into());
                    expected = raw.replace("\r\n", "\n");
                    selected = !expected.contains('\n');
                    mode = if selected {
                        Bar
                    } else {
                        Chip { source: Clipboard }
                    };
                }
                Behind if stack.len() > 1 => {
                    let parent = stack.iter_mut().rev().nth(1).unwrap();
                    parent.log.borrow_mut().pending = Some("late".into());
                    parent.queued = true;
                }
                Up | Down => {
                    rt.key(if step == Up { Key::Up } else { Key::Down }.into());
                }
                Toggle | Escape | Done if mode == Editor => {
                    rt.key(match step {
                        Escape => Key::Escape.into(),
                        Done => cmd(Key::Enter),
                        _ => cmd(Key::Text("e".into())),
                    });
                    mode = if expected.contains('\n') {
                        Chip { source: Edited }
                    } else {
                        Bar
                    };
                }
                Escape | Backspace if step == Escape || (mode == Bar && expected.is_empty()) => {
                    (mode, expected) = stack.pop().unwrap().parent;
                    if let Some(parent) = stack.last_mut()
                        && std::mem::take(&mut parent.queued)
                    {
                        expected = "late".into();
                        mode = Bar;
                        selected = true;
                    }
                    rt.key(
                        if step == Escape {
                            Key::Escape
                        } else {
                            Key::Backspace
                        }
                        .into(),
                    );
                }
                Toggle => {
                    rt.key(cmd(Key::Text("e".into())));
                    if multi {
                        mode = Editor;
                    }
                }
                EditInput if multi => {
                    let action = rt
                        .state
                        .list
                        .selected()
                        .unwrap()
                        .data
                        .actions
                        .iter()
                        .position(|a| matches!(a.run, Run::Effect(Effect::EditInput)))
                        .unwrap();
                    rt.update(|s, tx| s.execute(action, tx));
                    mode = Editor;
                }
                ClickEdit if chip => {
                    rt.click("query-chip-edit");
                    mode = Editor;
                }
                ClickClear | Backspace | Delete if chip => {
                    match step {
                        ClickClear => rt.click("query-chip-clear"),
                        Backspace => rt.key(Key::Backspace.into()),
                        _ => rt.key(Key::Delete.into()),
                    }
                    expected.clear();
                    mode = Bar;
                }
                Menu if chip => {
                    for open in [true, false] {
                        rt.key(cmd(Key::Command('k')));
                        rt.frame(0.25);
                        assert_eq!(rt.state.list.action.is_some(), open);
                        assert!(!rt.state.input.focused && rt.state.chip_input.focused);
                    }
                }
                Copy | Cut | FailedCut | StaleCut if chip => {
                    let secure = before.is_secure();
                    rt.key(cmd(Key::Text(if step == Copy { "c" } else { "x" }.into())));
                    rt.frame(0.25);
                    assert_eq!(rt.state.input.text, expected, "pending write");
                    let request = rt.take_copy_request();
                    assert_eq!(request.as_deref(), (!secure).then_some(expected.as_str()));
                    if let Some(write) = request {
                        if step == StaleCut {
                            expected.push_str("\nnew");
                            rt.paste(expected.clone());
                            rt.frame(0.25);
                            mode = Chip { source: Pasted };
                        }
                        let result = if step == FailedCut {
                            Err(rune::CopyError::Failed("denied".into()))
                        } else {
                            Ok(())
                        };
                        assert!(rt.complete_copy(write.id().unwrap(), result));
                        rt.frame(0.25);
                        if step == Cut {
                            expected.clear();
                            mode = Bar;
                        }
                        assert_eq!(rt.state.input.text, expected, "completed write");
                        rt.frame(2.0);
                        assert!(rt.state.visible);
                    }
                }
                Type | PlainPaste | Paste | LongPaste => {
                    let text = match step {
                        Type => "x".to_owned(),
                        PlainPaste => "plain".into(),
                        Paste => "a\nb".into(),
                        _ => "1\n".repeat(32),
                    };
                    if multi && mode != Editor && text.contains('\n') {
                        expected.clone_from(&text);
                        mode = Chip { source: Pasted };
                    } else if chip {
                        expected.clone_from(&text);
                        mode = Bar;
                    } else if !multi {
                        expected.replace_range(a..b, &text.replace('\n', ""));
                    } else {
                        expected.replace_range(a..b, &text);
                    }
                    if step == Type {
                        rt.key(Key::Text(text).into());
                    } else {
                        rt.paste(text);
                    }
                }
                ShiftEnter | Enter | Done if step == Enter || (multi && !editing) => {
                    let log = &stack.last().unwrap().log;
                    let count = log.borrow().submits;
                    let primary_edit = !editing && multi && index == 1 && step == Enter;
                    let submit = !editing && step == Enter && !primary_edit;
                    rt.key(KeyEvent {
                        key: Key::Enter,
                        mods: Mods {
                            shift: step == ShiftEnter,
                            cmd: step == Done,
                            ..Default::default()
                        },
                    });
                    if primary_edit || (chip && step == ShiftEnter) {
                        mode = Editor;
                    } else if !submit && step != Done {
                        expected.replace_range(a..b, "\n");
                        mode = Editor;
                    }
                    rt.frame(0.25);
                    assert_eq!(log.borrow().submits, count + usize::from(submit));
                }
                _ => {}
            }
            rt.frame(0.25);
            if editing && at_end && expected.lines().count() >= 32 {
                rt.frame(0.25);
            }
            let s = &rt.state;
            assert_eq!(s.stack.len(), stack.len(), "{step:?}");
            assert_eq!(s.query_mode, mode, "{step:?}");
            assert_eq!(s.input.text, expected, "{step:?}");
            if step == Narrow && multi {
                assert_eq!(s.chip_summary(), "Clipboard · 5 lines · 113 B");
            }
            if editing
                && !s.input.is_secure()
                && matches!(step, LongPaste | Paste | PlainPaste | Type | Enter)
                && at_end
                && expected.lines().count() >= 32
            {
                assert_eq!(s.input.range(), (expected.len(), expected.len()));
                let max = rt.scroll_max_f64("query-editor-scroll").unwrap().1;
                let offset = rt.scroll_offset_f64("query-editor-scroll").unwrap().1;
                assert!(
                    (offset - max).abs() < 1.,
                    "end caret: offset={offset}, max={max}"
                );
            }
            if selected {
                assert_eq!(s.input.range(), (0, expected.len()));
            }
            if !stack.is_empty() && matches!(step, Up | Down) {
                if mode == Editor {
                    assert_eq!(s.list.index, index);
                } else {
                    assert_eq!(s.list.index, (index + if step == Down { 1 } else { 2 }) % 3);
                    assert_eq!((s.input.anchor, s.input.focus), caret);
                }
            }
            for view in &stack {
                assert_eq!(
                    view.log.borrow().pending.as_deref(),
                    view.queued.then_some("late")
                );
            }
            if let Some(view) = stack.last() {
                assert_eq!(view.log.borrow().edits.last(), Some(&s.input.text));
                check_query(&rt, view.kind != Single, view.kind == Secure);
            } else {
                check_query(&rt, false, false);
            }
        }
    })
    .example(vec![Multi, Narrow])
    .example(vec![
        Multi,
        Bytes(1023),
        Bytes(1024),
        Bytes(1025),
        Bytes(2049),
    ])
    .example(vec![
        Multi, EditInput, Escape, Down, EditInput, Escape, Enter,
    ])
    .example(vec![Multi, Done, Paste, Menu, Done, ShiftEnter])
    .example(vec![Multi, Paste, FailedCut, StaleCut, Copy, Cut])
    .example(vec![Multi, Toggle, Enter])
    .example(vec![Multi, Toggle, LongPaste, Type, Enter])
    .example(vec![Secure, Replace, Toggle, Type, Enter, Paste, Escape])
    .example(vec![
        Multi, LongPaste, ClickEdit, Up, Down, Enter, Type, Paste, Done, ClickClear, Backspace,
    ])
    .example(vec![
        Multi, Replace, Single, Paste, Toggle, Escape, Toggle, Single, Escape, Toggle, PlainPaste,
    ])
    .example(vec![
        Secure, Crlf, Copy, Cut, ClickEdit, Escape, Delete, Backspace,
    ])
    .example(vec![
        Multi, ShiftEnter, Multi, Behind, Escape, EditInput, Toggle, Paste, Type,
    ])
    .example(vec![Multi, Paste, Copy, Cut, Replace, Backspace, Backspace])
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs", report.runs);
}

#[tear_pbt::test]
fn section_header_never_inherits_a_result_icon() {
    property(gens::usize_range(420..=720), |_, width| {
        let mut rt = App::new(spec())
            .with_state(Shell::new(
                None,
                vec![Arc::new(Recorder::default())],
                vec![],
            ))
            .headless_runtime((width as f32, SIZE.1), Env::new(true, 1.));
        rt.frame(0.);
        let mut previous_icon = None;
        for titled in [false, true, false] {
            let view = QueryView {
                multiline: false,
                log: Log::default(),
                rows: [sigil_core::Section {
                    title: titled.then(|| "Environments".into()),
                    items: vec![
                        Item::new("aws", "AWS", Action::new("Open", Effect::Close))
                            .icon(sigil_core::Icon::Symbol("cloud")),
                    ],
                }],
            };
            rt.update(|s, tx| s.push(ID, Box::new(view), tx));
            rt.frame(1. / 60.);
            let elements = rt.elements();
            let icon = elements
                .iter()
                .find(|e| !e.exiting && e.rect[2..] == [28., 28.])
                .unwrap();
            if let Some(previous) = previous_icon {
                assert_eq!(icon.path, previous, "section changed the icon identity");
            }
            previous_icon = Some(icon.path.clone());
            assert_eq!(
                elements
                    .iter()
                    .any(|e| !e.exiting && e.text.as_deref() == Some("Environments")),
                titled
            );
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
