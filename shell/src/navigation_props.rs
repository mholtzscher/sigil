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
