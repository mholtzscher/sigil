use super::*;
use launcher_core::{
    Action, Clip, Effect, Frecency, Host, Item, Manifest, Outcome, Payload, Plugin, PluginId,
    Shortcut,
};
use rune::{Env, Key, KeyEvent, Mods};
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn uuid_search_shows_both_generators() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.key(Key::Text("uuid".into()).into());
    rt.frame(0.02);
    let tree = format!("{:?}", rt.accessibility_json());
    for title in ["Generate UUID v4", "Generate UUID v7"] {
        assert!(tree.contains(title), "missing {title}");
    }
}

#[test]
fn fixture_search_and_actions() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    for c in ["c", "a"] {
        rt.key(Key::Text(c.into()).into());
        rt.frame(0.02);
    }
    let tree = format!("{:?}", rt.accessibility_json());
    assert!(tree.contains("Calendar") && tree.contains("Calculator") && tree.contains("Camera"));
    assert!(!tree.contains("Terminal"));
    rt.key(Key::Down.into());
    rt.frame(0.02);
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Calculator");
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods::CMD,
    });
    rt.frame(0.02);
    assert_eq!(rt.state.list.action, Some(0));
    assert!(format!("{:?}", rt.accessibility_json()).contains("Copy Path"));
    rt.key(Key::Down.into());
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Revealed");
    for _ in 0..80 {
        rt.frame(0.02);
    }
    assert!(rt.state.hud.is_none());
    assert!(rt.state.visible);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::CMD,
    });
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Revealed");
}

#[test]
fn enter_waits_for_current_query() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    let (send, jobs) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    rt.key(Key::Down.into());
    rt.key(Key::Text("term".into()).into());
    rt.frame(0.02);
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Calculator");
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    assert!(rt.state.hud.is_none());
    // Publish between completion and poll: the ready result must be consumed first.
    jobs.try_recv().unwrap()();
    rt.state
        .registry
        .host(launcher_core::PluginId("fixture"))
        .publish(vec![]);
    rt.frame(0.02);
    assert_eq!(rt.state.list.index, 0);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Opening Terminal");
}

#[test]
fn edit_or_hide_cancels_queued_activation() {
    for activation in [KeyEvent::from(Key::Enter), cmd_enter()] {
        for cancel in [Key::Text("a".into()), Key::Escape] {
            let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
            rt.frame(0.);
            let (send, jobs) = std::sync::mpsc::channel();
            rt.state.workers.deferred.set(send).unwrap();
            rt.key(Key::Text("c".into()).into());
            rt.key(activation.clone());
            let hide = cancel == Key::Escape;
            rt.key(cancel.into());
            rt.frame(0.02);
            for job in jobs.try_iter() {
                job()
            }
            rt.frame(0.02);
            assert!(rt.state.hud.is_none());
            assert_eq!(rt.state.visible, !hide);
            if hide {
                assert!(rt.state.list.hits.is_empty());
            } else {
                assert_eq!(rt.state.input.text, "ca");
                assert_eq!(
                    rt.state
                        .list
                        .hits
                        .iter()
                        .filter(|h| h.item.plugin == PluginId("fixture"))
                        .count(),
                    3
                );
            }
        }
    }
}

struct Controlled {
    effects: Vec<Effect>,
    calls: AtomicUsize,
}
impl Plugin for Controlled {
    fn manifest(&self) -> Manifest {
        Manifest::new("controlled", "Test plugin")
    }
    fn start(&self, host: Host) {
        host.publish(vec![Item::new(
            "single",
            "Single",
            Action::new("Run", Payload("perform".into())),
        )]);
    }
    fn perform(&self, payload: Payload, host: &Host) -> Outcome {
        assert_eq!(payload.0.as_ref(), "perform");
        assert_eq!(host.plugin(), self.manifest().id);
        self.calls.fetch_add(1, Ordering::Relaxed);
        Outcome::Done(self.effects.clone())
    }
}

#[test]
fn plugin_effect_lists_and_persistence() {
    let hud = Effect::Hud("Last".into());
    let copy = Effect::Copy(Clip::text("hello"));
    for (effects, immediate, after, message) in [
        (vec![copy.clone(), hud.clone()], true, false, Some("Last")),
        (
            vec![Effect::Open("/fixture/application".into()), hud.clone()],
            false,
            false,
            None,
        ),
        (vec![], true, true, None),
        (vec![Effect::Close], false, false, None),
        (vec![Effect::Close, copy], false, false, None),
        (
            vec![Effect::Paste(Clip::text("paste"))],
            true,
            false,
            Some("Copied"),
        ),
        (vec![hud], true, true, Some("Last")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let plugin = Arc::new(Controlled {
            effects,
            calls: AtomicUsize::new(0),
        });
        let mut shell = Shell::new(None, vec![plugin.clone()], vec![]);
        shell.history = Some(Frecency::load(&path));
        let mut rt = App::new(spec())
            .with_state(shell)
            .headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        rt.key(Key::Text("s".into()).into());
        rt.frame(0.02);
        let id = rt.state.list.selected().unwrap().item.clone();
        let (send, jobs) = std::sync::mpsc::channel();
        rt.state.workers.deferred.set(send).unwrap();
        rt.key(Key::Enter.into());
        rt.frame(0.02);
        assert_eq!(plugin.calls.load(Ordering::Relaxed), 1);
        assert_eq!(rt.state.visible, immediate, "{:?}", plugin.effects);
        if let Some(write) = rt.take_copy_request() {
            assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
            rt.frame(0.02);
        }
        assert_eq!(rt.state.hud.as_ref().map(|h| h.message.as_str()), message);
        assert!(!path.exists());
        std::thread::spawn(jobs.try_recv().unwrap()).join().unwrap();
        assert!(jobs.try_recv().is_err());
        assert_eq!(Frecency::load(&path).snapshot(0)[&id], 1.);
        for _ in 0..80 {
            rt.frame(0.02);
        }
        assert_eq!(rt.state.visible, after);
        assert!(rt.state.hud.is_none());
    }
}

#[test]
fn whitespace_shows_recent_items() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.key(Key::Text("   ".into()).into());
    rt.frame(0.02);
    assert_eq!(rt.state.list.hits.len(), 10);
    assert!(format!("{:?}", rt.accessibility_json()).contains("Recently used"));
}

fn cmd_enter() -> KeyEvent {
    KeyEvent {
        key: Key::Enter,
        mods: Mods::CMD,
    }
}

#[test]
fn catalog_refresh_keeps_enter_on_the_selected_row_and_action() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.key(Key::Down.into());
    rt.frame(0.02);
    let (send, jobs) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    fixture::Fixture.start(rt.state.registry.host(PluginId("fixture")));
    rt.frame(0.02);
    let refresh = jobs.try_recv().unwrap();
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Opening Calculator");
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods::CMD,
    });
    rt.key(Key::Down.into());
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Revealed");
    refresh();
    rt.frame(0.02);
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Calculator");
}

#[test]
fn edited_query_resolves_shortcut_on_the_new_top_item_or_drops_it() {
    for supported in [true, false] {
        let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        let mut item = Item::new(
            "fresh",
            "Fresh",
            Action::new("Primary", Effect::Hud("Wrong primary".into())),
        )
        .action(Action::new("Other", Effect::Hud("Wrong index".into())));
        if supported {
            item = item.action(
                Action::new("New action", Effect::Hud("Fresh action".into()))
                    .shortcut(Shortcut("cmd+enter")),
            );
        }
        rt.state.registry.host(PluginId("test")).publish(vec![item]);
        rt.frame(0.02);
        rt.frame(0.02);
        let (send, jobs) = std::sync::mpsc::channel();
        rt.state.workers.deferred.set(send).unwrap();
        rt.key(Key::Text("fresh".into()).into());
        rt.frame(0.02);
        assert_eq!(rt.state.list.selected().unwrap().data.title, "Calendar");
        rt.key(cmd_enter());
        rt.frame(0.02);
        assert!(rt.state.hud.is_none());
        jobs.try_recv().unwrap()();
        rt.frame(0.02);
        assert_eq!(rt.state.list.selected().unwrap().data.title, "Fresh");
        assert_eq!(
            rt.state.hud.as_ref().map(|h| h.message.as_str()),
            supported.then_some("Fresh action")
        );
    }
}

#[test]
fn uuid_primary_pastes_and_cmd_enter_copies() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.key(Key::Text("uuid".into()).into());
    rt.frame(0.02);
    for hit in &rt.state.list.hits {
        let actions = &hit.data.actions;
        assert_eq!(actions.primary().title, "Paste UUID");
        assert_eq!(
            actions
                .iter()
                .find(|a| a.shortcut == Some(Shortcut("cmd+enter")))
                .unwrap()
                .title,
            "Copy UUID"
        );
    }
    rt.key(cmd_enter());
    rt.frame(0.02);
    assert!(rt.state.hud.is_none());
    let id = rt.take_copy_request().unwrap().id().unwrap();
    assert!(rt.complete_copy(id, Ok(())));
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Copied");
    assert!(rt.state.visible);
}

#[test]
fn deferred_shortcut_can_be_unique_to_the_incoming_plugin() {
    struct Documents;
    impl Plugin for Documents {
        fn manifest(&self) -> Manifest {
            Manifest::new("documents", "Documents")
        }
        fn start(&self, host: Host) {
            host.publish(vec![
                Item::new(
                    "report",
                    "Report",
                    Action::new("Preview", Effect::Hud("Previewed".into())),
                )
                .action(
                    Action::new("Open", Effect::Hud("Opened report".into()))
                        .shortcut(Shortcut("cmd+o")),
                ),
            ]);
        }
    }

    let shell = Shell::new(
        None,
        vec![Arc::new(fixture::Fixture), Arc::new(Documents)],
        vec![],
    );
    let mut rt = App::new(spec())
        .with_state(shell)
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    let (send, jobs) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    for text in ["rep", "ort"] {
        rt.key(Key::Text(text.into()).into());
        rt.frame(0.02);
    }
    assert_eq!(rt.state.input.text, "report");
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Calendar");
    rt.key(KeyEvent {
        key: Key::Command('o'),
        mods: Mods::CMD,
    });
    rt.frame(0.02);
    assert!(rt.state.hud.is_none());
    for job in jobs.try_iter() {
        job()
    }
    rt.frame(0.02);
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Report");
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Opened report");
}

#[test]
fn view_stack_preserves_queries_routes_actions_and_limits_history_to_root() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage");
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.state.history = Some(Frecency::load(&path));
    let press = |rt: &mut rune::Runtime<Shell>, key: Key| {
        rt.key(key.into());
        rt.frame(0.02);
    };
    press(&mut rt, Key::Text("notebook".into()));
    let root = rt.state.list.selected().unwrap().item.clone();
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.stack.len(), 1);
    assert!(rt.state.input.text.is_empty());
    press(&mut rt, Key::Text("review".into()));
    assert_eq!(rt.state.list.hits.len(), 1);
    assert_eq!(
        rt.state.list.selected().unwrap().data.title,
        "Design review"
    );
    press(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.hud.as_ref().unwrap().message,
        "Opened Design review"
    );
    rt.key(KeyEvent {
        key: Key::Command('o'),
        mods: Mods::CMD,
    });
    rt.frame(0.02);
    assert_eq!(rt.state.stack.len(), 2);
    press(&mut rt, Key::Backspace);
    assert_eq!(rt.state.input.text, "review");
    press(&mut rt, Key::Backspace);
    assert_eq!(rt.state.input.text, "revie");
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods::CMD,
    });
    rt.frame(0.02);
    assert!(rt.state.list.action.is_some());
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.stack.len(), 1);
    assert!(rt.state.list.action.is_none());
    press(&mut rt, Key::Escape);
    assert!(rt.state.stack.is_empty());
    assert_eq!(rt.state.input.text, "notebook");
    let scores = Frecency::load(path).snapshot(0);
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[&root], 1.);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.visible);
}

#[test]
fn streamer_masks_history_until_revealed_and_resets_on_hide() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    fixture::seed_clipboard(&rt.state);
    rt.state.registry.host(PluginId("private")).publish(vec![
        Item::new(
            "secret",
            "Streamer secret",
            Action::new("Test", Effect::Close),
        )
        .sensitive("Text"),
    ]);
    rt.frame(0.02);
    let press = |rt: &mut rune::Runtime<Shell>, key: Key| {
        rt.key(key.into());
        rt.frame(0.02);
    };
    press(&mut rt, Key::Text("streamer mode".into()));
    assert_eq!(
        rt.state.list.selected().unwrap().data.title,
        "Turn Streamer Mode On"
    );
    press(&mut rt, Key::Enter);
    rt.frame(0.02);
    assert!(rt.state.streamer);
    assert_eq!(
        rt.state.list.selected().unwrap().data.title,
        "Turn Streamer Mode Off"
    );
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods::CMD,
    });
    press(&mut rt, Key::Text("streamer secret".into()));
    assert!(!rt.state.input.is_secure());
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Text ••••••");
    rt.key(KeyEvent {
        key: Key::Command('r'),
        mods: Mods {
            shift: true,
            ..Mods::CMD
        },
    });
    rt.frame(0.02);
    assert_eq!(
        rt.state.list.selected().unwrap().data.title,
        "Streamer secret"
    );
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods::CMD,
    });
    press(&mut rt, Key::Text("clipboard history".into()));
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Text("handoff".into()));
    assert!(rt.state.input.is_secure());
    assert_eq!(rt.state.input.text, "handoff");
    press(&mut rt, Key::Text("z".into()));
    assert!(rt.state.list.hits.is_empty());
    assert!(rt.state.input.is_secure());
    press(&mut rt, Key::Backspace);
    assert_eq!(rt.state.input.text, "handoff");
    assert_eq!(rt.state.list.hits.len(), 1);
    let tree = format!("{:?}", rt.accessibility_json());
    assert!(tree.contains("Hidden in streamer mode"));
    assert!(!tree.contains("handoff"));
    for _ in 0..7 {
        press(&mut rt, Key::Backspace);
    }
    assert!(
        rt.state
            .list
            .hits
            .iter()
            .all(|h| h.data.title.ends_with("••••••"))
    );
    rt.key(KeyEvent {
        key: Key::Command('r'),
        mods: Mods {
            shift: true,
            ..Mods::CMD
        },
    });
    rt.frame(0.02);
    assert_eq!(rt.state.list.hits[0].data.title, "Project handoff");
    assert!(rt.state.list.hits[1].data.title.ends_with("••••••"));
    press(&mut rt, Key::Escape);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.list.hits[0].data.title, "Project handoff");
    press(&mut rt, Key::Down);
    assert!(
        rt.state
            .list
            .selected()
            .unwrap()
            .data
            .title
            .ends_with("••••••")
    );
    rt.key(cmd_enter());
    rt.frame(0.02);
    assert!(rt.state.hud.is_none());
    let id = rt.take_copy_request().unwrap().id().unwrap();
    assert!(rt.complete_copy(id, Ok(())));
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Copied");
    for _ in 0..80 {
        rt.frame(0.02);
    }
    assert!(!rt.state.visible);
    assert!(rt.state.stack.is_empty());
    assert!(rt.state.revealed_commands.is_empty());
    assert!(rt.state.streamer);
    rt.update(|s, tx| {
        s.show_command(
            launcher_core::CommandRef {
                plugin: PluginId("clipboard"),
                command: launcher_core::CommandId("history"),
            },
            tx,
        )
    });
    rt.frame(0.02);
    assert!(rt.state.visible);
    assert!(
        rt.state
            .list
            .hits
            .iter()
            .all(|hit| hit.data.title.ends_with("••••••"))
    );
    assert_eq!(rt.state.stack.len(), 1);
    press(&mut rt, Key::Backspace);
    assert!(rt.state.stack.is_empty());
    assert!(rt.state.input.text.is_empty());
}

#[test]
fn view_poll_preserves_streamer_query_and_dispatches_trailing_action() {
    use launcher_core::{Screen, Section, View};
    struct Delayed {
        clears: Arc<AtomicUsize>,
        sections: Vec<Section>,
        ready: bool,
    }
    impl View for Delayed {
        fn title(&self) -> &str {
            "Delayed"
        }
        fn screen(&self) -> Screen<'_> {
            Screen::List {
                sections: &self.sections,
            }
        }
        fn set_query(&mut self, q: &str) {
            if q.is_empty() {
                self.clears.fetch_add(1, Ordering::Relaxed);
            } else {
                self.ready = true;
            }
        }
        fn poll(&mut self) -> bool {
            if self.ready && self.sections.is_empty() {
                self.sections.push(Section {
                    title: None,
                    items: vec![
                        Item::new("a", "Private", Action::new("Close", Effect::Close))
                            .sensitive("Text"),
                    ],
                });
                return true;
            }
            false
        }
    }
    let clears = Arc::new(AtomicUsize::new(0));
    let view = Delayed {
        clears: clears.clone(),
        sections: vec![],
        ready: false,
    };
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, tx| {
        s.streamer = true;
        s.push(PluginId("test"), Box::new(view), tx)
    });
    rt.frame(0.02);
    rt.key(Key::Text("draft".into()).into());
    rt.frame(0.02);
    rt.frame(0.02);
    rt.state.refresh_view();
    assert_eq!(rt.state.input.text, "draft");
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Text ••••••");
    assert_eq!(clears.load(Ordering::Relaxed), 0);
    let hit = &mut rt.state.list.hits[0];
    hit.data = (*hit.data)
        .clone()
        .action(Action::new("Extra", Effect::Hud("Extra".into())))
        .into();
    rt.update(|s, tx| s.execute(2, tx));
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Extra");
    assert!(rt.state.stack.last().unwrap().revealed.is_empty());
}

#[test]
fn failed_clipboard_write_reports_error_without_dismissal() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.key(Key::Text("uuid".into()).into());
    rt.frame(0.02);
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    assert!(rt.state.hud.is_none());
    let id = rt.take_copy_request().unwrap().id().unwrap();
    assert!(rt.complete_copy(id, Err(rune::CopyError::Failed("denied".into()))));
    rt.frame(0.02);
    assert_eq!(
        rt.state.hud.as_ref().unwrap().message,
        "Clipboard write failed"
    );
    for _ in 0..80 {
        rt.frame(0.02);
    }
    assert!(rt.state.visible);
}
