use super::*;
use rune::{Env, Key, KeyEvent, Mods};
use sigil_core::{
    Action, Clip, Effect, Frecency, Host, Item, ItemRef, Manifest, Outcome, Payload, Plugin,
    PluginId, Query, Shortcut, Stratum,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn exit_requests_quit_without_recording_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.state.history = Some(Frecency::load(dir.path().join("history.json")));
    rt.frame(0.);
    rt.key(Key::Text("exit".into()).into());
    rt.frame(0.02);
    let hit = rt.state.list.selected().unwrap();
    assert_eq!(hit.item.plugin, streamer::ID);
    assert_eq!(hit.data.title, "Quit Sigil");
    let id = hit.item.clone();
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods::CMD,
    });
    rt.frame(0.02);
    assert_eq!(rt.state.list.action, Some(0));
    press(&mut rt, Key::Enter);
    assert!(rt.state.list.action.is_none());
    assert!(rt.state.stack.is_empty());
    assert!(rt.state.visible);
    assert!(rt.state.hud.is_none());
    assert!(rt.take_copy_request().is_none());
    assert!(
        !rt.state
            .history
            .as_ref()
            .unwrap()
            .snapshot(0)
            .contains_usage(&id)
    );
}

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

#[tear_pbt::test]
fn command_titles_keep_transparent_backgrounds_during_navigation() {
    use rune::Color;
    use tear_pbt::prelude::*;

    property(gens::vec(gens::bool(), 1..=4), |_, moves| {
        let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
        // The constants asserted below are the Classic palette values.
        rt.state.appearance.theme = theme::ThemeId::Classic;
        rt.frame(0.);
        rt.key(Key::Text("dev".into()).into());
        rt.frame(0.2);
        for up in moves {
            let title = rt.state.list.selected().unwrap().data.title.clone();
            rt.key(if up { Key::Up } else { Key::Down }.into());
            rt.frame(0.03);
            let outgoing = rt
                .elements()
                .into_iter()
                .find(|el| el.text.as_ref() == Some(&title))
                .expect("outgoing command title");
            assert_eq!(outgoing.fill.a, 0., "{title}: {:?}", outgoing.fill);
        }

        rt.frame(1.);
        let elements = rt.elements();
        let selected = &rt.state.list.selected().unwrap().data.title;
        let [_, y, _, h] = elements
            .iter()
            .find(|el| el.text.as_ref() == Some(selected))
            .expect("selected command title")
            .rect;
        let center = y + h / 2.;
        let spans_title = |[_, y, _, h]: [f32; 4]| y <= center && center < y + h;
        let row = elements
            .iter()
            .find(|el| {
                el.fill == Color::srgb(theme::ThemeId::Classic.theme().colors.selection)
                    && spans_title(el.rect)
            })
            .expect("selected row background");
        assert!(
            elements.iter().any(|el| {
                el.fill == Color::srgb(theme::ThemeId::Classic.theme().colors.accent)
                    && el.rect[0] == row.rect[0]
                    && el.rect[2] == 3.
                    && spans_title(el.rect)
            }),
            "missing leading rail for {selected}"
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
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
        .host(sigil_core::PluginId("fixture"))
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
        assert_eq!(Frecency::load(&path).snapshot(0).usage(&id), 1.);
        for _ in 0..80 {
            rt.frame(0.02);
        }
        assert_eq!(rt.state.visible, after);
        assert!(rt.state.hud.is_none());
    }
}

#[test]
fn whitespace_shows_recent_items_then_catalog() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.key(Key::Text("   ".into()).into());
    rt.frame(0.02);
    let scores = fixture::scores();
    let (recent, rest) = rt.state.list.hits.split_at(scores.usage_len());
    assert!(recent.iter().all(|hit| scores.contains_usage(&hit.item)));
    assert!(!rest.is_empty());
    assert!(rest.iter().all(|hit| !scores.contains_usage(&hit.item)));
    assert!(
        rest.iter()
            .any(|hit| hit.item.key.as_str().starts_with("command/"))
    );
    assert!(format!("{:?}", rt.accessibility_json()).contains("Suggestions"));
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
    assert_eq!(scores.usage_len(), 1);
    assert_eq!(scores.usage(&root), 1.);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.visible);
}

fn alt(rt: &mut rune::Runtime<Shell>, pressed: bool) {
    rt.physical_with_fallback(
        rune::PhysicalInput::Key {
            key: rune::PhysicalKeyCode::AltLeft,
            mods: if pressed { Mods::default() } else { Mods::ALT },
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Default::default(),
        },
        None,
    );
    let mods = if pressed { Mods::ALT } else { Mods::default() };
    rt.physical_with_fallback(rune::PhysicalInput::Modifiers(mods), None);
    rt.frame(0.02);
}

#[test]
fn streamer_only_unmasks_the_history_preview_while_alt_is_held() {
    let mut rt = crate::launcher().headless_runtime(SIZE, Env::new(true, 1.));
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
    assert!(rt.state.hud.is_none());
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
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Text ••••••");
    alt(&mut rt, true);
    assert!(rt.state.preview_hold.is_none());
    alt(&mut rt, false);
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
    alt(&mut rt, true);
    assert!(rt.state.preview_hold.is_some());
    assert!(format!("{:?}", rt.accessibility_json()).contains("sketches"));
    assert!(rt.state.input.is_secure());
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Text ••••••");
    alt(&mut rt, false);
    assert!(!format!("{:?}", rt.accessibility_json()).contains("sketches"));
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
    alt(&mut rt, true);
    assert!(rt.state.preview_hold.is_some());
    press(&mut rt, Key::Escape);
    press(&mut rt, Key::Enter);
    assert!(rt.state.preview_hold.is_none());
    assert!(format!("{:?}", rt.accessibility_json()).contains("Hidden in streamer mode"));
    alt(&mut rt, false);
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
    assert!(rt.state.preview_hold.is_none());
    assert!(rt.state.streamer);
    rt.update(|s, tx| {
        s.show_command(
            sigil_core::CommandRef {
                plugin: PluginId("clipboard"),
                command: sigil_core::CommandId("history"),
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
    use sigil_core::{Screen, Section, View};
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
    rt.update(|s, tx| s.execute(1, tx));
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Extra");
    assert!(rt.state.preview_hold.is_none());
}

#[test]
fn clipboard_crypto_scenes_open_the_message_action_on_the_selected_entry() {
    for (armored, title) in [
        (false, "Encrypt for GitHub User\u{2026}"),
        (true, "Decrypt Message"),
    ] {
        let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        rt.update(|s, _| fixture::clipboard_crypto(s, armored));
        rt.frame(0.02);
        assert_eq!(rt.state.list.action, Some(2), "actions menu open: {title}");
        let selected = rt.state.list.selected().unwrap();
        assert_eq!(selected.data.actions.iter().nth(2).unwrap().title, title);
        assert!(
            format!("{:?}", rt.accessibility_json()).contains(title),
            "menu shows {title}"
        );
    }
}

#[test]
fn message_command_search_finds_the_encrypt_command() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.key(Key::Text("encrypt".into()).into());
    rt.frame(0.02);
    assert!(
        format!("{:?}", rt.accessibility_json()).contains("Encrypt or Decrypt Text"),
        "root search for encrypt finds the message command"
    );
}

#[tear_pbt::test]
fn clipboard_message_action_focuses_the_async_form_field() {
    use tear_pbt::prelude::*;
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    // (armored entry?, generated field input). One runtime is reused like
    // the emoji property; each case pops back to the root first.
    let cases = gens::tuple((
        gens::bool(),
        gens::vec(gens::constant_from(['a', 'b', 'x', '0', '-', '_']), 0..=5),
    ));
    property(cases, |_, (armored, chars)| {
        rt.update(|s, tx| while s.pop(tx) {});
        rt.frame(0.02);
        // Real history, its message action selected, as in the scenes.
        rt.update(|s, _| fixture::clipboard_crypto(s, armored));
        rt.frame(0.02);
        assert!(
            rt.state.stack.last().is_some_and(|f| f.is_history()),
            "history frame is history before its action runs"
        );
        // Drive the real Cmd+E shortcut with the action menu closed.
        rt.update(|s, _| s.list.action = None);
        press(
            &mut rt,
            KeyEvent {
                key: Key::Command('e'),
                mods: Mods::CMD,
            },
        );
        // Armor: automatic decrypt of the malformed fixture fails before
        // any key file is read, landing on key_path with an inline error.
        // Plaintext: username-only form. Nothing is submitted.
        for _ in 0..40 {
            rt.frame(0.02);
            if let navigation::Layout::Form(f) = rt.state.layout()
                && (!armored || f.form.fields.iter().any(|x| x.error.is_some()))
            {
                break;
            }
        }
        // The pushed message view shares the clipboard plugin, but it is a
        // child of history, not history itself: its preview selection must
        // not copy plaintext through the history (watcher-visible) path.
        let frames = &rt.state.stack;
        assert!(
            !frames.last().is_some_and(|f| f.is_history()),
            "message child frame is not history"
        );
        assert!(
            frames.iter().rev().nth(1).is_some_and(|f| f.is_history()),
            "parent history frame stays history"
        );
        let f = fields(&rt);
        assert_eq!(f.form.fields.len(), 1, "single entry field");
        assert_eq!(
            f.form.fields[0].id,
            if armored { "key_path" } else { "username" }
        );
        if armored {
            assert!(
                f.form.fields[0].error.is_some(),
                "inline error after the failed automatic decrypt"
            );
        }
        assert!(f.edits[0].focused, "field model focus after async swap");
        let field = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some("field-0"))
            .expect("entry field rendered");
        assert!(field.focused, "native focus on the entry field");
        let before = f.form.fields[0].value.clone();
        let text: String = chars.iter().collect();
        if !text.is_empty() {
            press(&mut rt, Key::Text(text.clone()));
        }
        assert_eq!(
            fields(&rt).form.fields[0].value,
            format!("{before}{text}"),
            "generated input reaches the async field"
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn launcher_intent_opens_only_the_requested_message_flow() {
    use tear_pbt::prelude::*;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Intent {
        Decrypt,
        Encrypt,
        Hotkey,
    }
    // Untouched typing/Tab traversal is covered by form_props; this
    // property only checks which form each activation opens, and focus.
    let cases = gens::tuple((
        gens::constant_from([Intent::Decrypt, Intent::Encrypt, Intent::Hotkey]),
        gens::bool(),
        gens::bool(),
        gens::usize_range(0..=2),
    ));
    property(cases, |_, (intent, armored, spaces, casing)| {
        // Fresh runtime per case: no state leaks between activations.
        let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        let offer = if armored {
            fixture::AGE_ARMOR
        } else {
            "fixture plaintext"
        };
        rt.state
            .workers
            .fixture_clipboard
            .as_ref()
            .unwrap()
            .set_offer(
                rune::clipboard::ClipboardOffer::new()
                    .mime("text/plain;charset=utf-8", offer.as_bytes().to_vec()),
            );
        if intent == Intent::Hotkey {
            rt.update(|s, tx| {
                s.show_command(
                    sigil_core::CommandRef {
                        plugin: PluginId("devtools"),
                        command: sigil_core::CommandId("message"),
                    },
                    tx,
                )
            });
        } else {
            let word = if intent == Intent::Decrypt {
                "decrypt"
            } else {
                "encrypt"
            };
            let word = match casing {
                0 => word.to_string(),
                1 => word.to_uppercase(),
                _ => format!("{}{}", word[..1].to_uppercase(), &word[1..]),
            };
            let query = if spaces { format!("  {word} ") } else { word };
            press(&mut rt, Key::Text(query));
            for _ in 0..8 {
                rt.frame(0.02);
                if rt
                    .state
                    .list
                    .selected()
                    .is_some_and(|h| h.data.title == "Encrypt or Decrypt Text")
                {
                    break;
                }
            }
            assert_eq!(
                rt.state.list.selected().unwrap().data.title,
                "Encrypt or Decrypt Text",
                "exact intent search selects the message command"
            );
            press(&mut rt, Key::Enter);
        }
        for _ in 0..40 {
            rt.frame(0.02);
            let ready = match rt.state.layout() {
                navigation::Layout::Form(f) => match (intent, armored) {
                    (Intent::Decrypt, true) => f.form.fields.iter().any(|x| x.error.is_some()),
                    (Intent::Hotkey, true) => {
                        f.form.fields.get(1).is_some_and(|x| x.value == offer)
                    }
                    _ => true,
                },
                _ => false,
            };
            if ready {
                break;
            }
        }
        let f = fields(&rt);
        assert!(f.edits[0].focused, "first field model focus");
        let field = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some("field-0"))
            .expect("first field rendered");
        assert!(field.focused, "native focus on the first field");
        let ids: Vec<&str> = f.form.fields.iter().map(|x| x.id).collect();
        let values: Vec<&str> = f.form.fields.iter().map(|x| x.value.as_str()).collect();
        match intent {
            Intent::Encrypt => {
                assert_eq!(ids, ["username", "message"]);
                assert_eq!(values, ["", ""], "encrypt always starts blank");
                assert!(f.form.fields.iter().all(|x| x.error.is_none()));
            }
            Intent::Hotkey => {
                assert_eq!(ids, ["username", "message"]);
                assert_eq!(values[0], "", "generic username blank");
                assert_eq!(
                    values[1],
                    if armored { offer } else { "" },
                    "generic message offers only the clipboard armor/blank"
                );
                assert!(
                    f.form.fields.iter().all(|x| x.error.is_none()),
                    "hotkey never starts a decrypt"
                );
            }
            Intent::Decrypt if armored => {
                assert_eq!(ids, ["key_path"]);
                assert_eq!(values, ["~/.ssh/id_ed25519"], "default key path");
                assert!(
                    f.form.fields[0].error.is_some(),
                    "malformed armor lands on key_path with an inline error"
                );
            }
            Intent::Decrypt => {
                assert_eq!(ids, ["message"], "plain clipboard: focused paste field");
                assert_eq!(values, [""], "paste field starts blank");
                assert!(f.form.fields[0].error.is_none());
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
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

fn command(plugin: &'static str, id: &'static str) -> rune::Runtime<Shell> {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(move |s, tx| {
        s.show_command(
            sigil_core::CommandRef {
                plugin: PluginId(plugin),
                command: sigil_core::CommandId(id),
            },
            tx,
        )
    });
    rt.frame(0.02);
    rt
}
fn press(rt: &mut rune::Runtime<Shell>, key: impl Into<KeyEvent>) {
    rt.key(key.into());
    rt.frame(0.02);
}
#[tear_pbt::test]
fn emoji_grid_geometry() {
    use tear_pbt::prelude::*;

    let mut rt = command("emoji", "pick");
    // The selection fill and cell radius asserted below are Classic values.
    rt.state.appearance.theme = theme::ThemeId::Classic;
    property(gens::usize_range(0..=11), |_, column| {
        rt.update(move |s, _| s.list.index = column);
        press(&mut rt, Key::Right);
        let next = (column + 1) % 12;
        assert_eq!(rt.state.list.index, next);
        press(&mut rt, Key::Down);
        assert_eq!(rt.state.list.index, next + 12);
        rt.frame(1.);
        let elements = rt.elements();
        let tile = |i: usize| {
            let item = &rt.state.list.hits[i].data;
            elements
                .iter()
                .find(|el| el.label.as_ref() == Some(&item.title))
                .expect("visible emoji tile")
        };
        let row = elements
            .iter()
            .find(|el| el.key.as_deref() == Some("grid-0"))
            .expect("first grid row");
        let [x, y, w, h] = tile(next).rect;
        assert_eq!(y - row.rect[1], 30.);
        assert_eq!([w, h], [58., 58.]);
        let selected = tile(next + 12);
        assert_eq!(selected.rect, [x, y + h, w, h]);
        assert_eq!(
            selected.fill,
            rune::Color::srgb(theme::ThemeId::Classic.theme().colors.selection)
        );
        assert!((selected.radius - 8.12).abs() < 0.01);
        let sigil_core::Icon::Emoji(glyph) = &rt.state.list.hits[next + 12].data.icon else {
            panic!("expected emoji")
        };
        let style = elements
            .iter()
            .find(|el| el.text.as_deref() == Some(glyph.as_ref()))
            .and_then(|el| el.text_style.as_ref())
            .expect("rendered emoji");
        assert!((style.size - 32.48).abs() < 0.01);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn grid_wrap_clamp_and_dispatch() {
    use navigation::Grid;
    let grid = Grid {
        columns: 4,
        rows: vec![0..4, 4..6, 6..10],
    };
    for (from, key, to) in [
        (0, Key::Left, 3),
        (5, Key::Right, 4),
        (3, Key::Down, 5),
        (0, Key::Up, 6),
        (9, Key::Down, 3),
        (8, Key::Up, 5),
    ] {
        assert_eq!(grid.step(from, &key), to);
    }
    let mut rt = command("emoji", "pick");
    press(&mut rt, Key::Right);
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.list.index, 13);
    press(
        &mut rt,
        KeyEvent {
            key: Key::Command('k'),
            mods: Mods::CMD,
        },
    );
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.list.action, Some(1));
    assert_eq!(rt.state.list.index, 13);
    press(&mut rt, Key::Enter);
    assert!(rt.take_copy_request().is_some());
}

fn fields(rt: &rune::Runtime<Shell>) -> &form::Fields {
    let navigation::Layout::Form(f) = rt.state.layout() else {
        panic!("expected form")
    };
    f
}
#[test]
fn form_edits_focus_and_submission() {
    let mut rt = command("fixture", "deploy");
    assert!(fields(&rt).edits[0].focused);
    assert!(fields(&rt).edits[1].is_secure());
    press(&mut rt, cmd_enter());
    assert!(format!("{:?}", rt.accessibility_json()).contains("Enter a release version"));
    press(&mut rt, Key::Text("2.1".into()));
    assert_eq!(fields(&rt).form.fields[0].value, "2.1");
    assert!(fields(&rt).form.fields[0].error.is_none());
    press(&mut rt, Key::Tab);
    assert!(fields(&rt).edits[1].focused);
    press(&mut rt, Key::Text("private".into()));
    assert!(fields(&rt).form.fields[1].value.contains("private"));
    assert!(!format!("{:?}", rt.accessibility_json()).contains("private"));
    let back = || KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Default::default()
        },
    };
    press(&mut rt, back());
    assert!(fields(&rt).edits[0].focused);
    press(&mut rt, back());
    assert!(fields(&rt).edits[2].focused);
    press(&mut rt, Key::Right);
    assert_eq!(fields(&rt).form.fields[2].value, "us");
    press(&mut rt, Key::Enter);
    assert!(matches!(rt.state.layout(), navigation::Layout::Detail(_)));
    assert!(format!("{:?}", rt.accessibility_json()).contains("Exit code"));
    press(&mut rt, Key::Escape);
    assert_eq!(fields(&rt).form.fields[0].value, "2.1");
    press(&mut rt, Key::Tab);
    press(&mut rt, cmd_enter());
    assert_eq!(rt.state.stack.len(), 2);
}
#[test]
fn emitted_effects_run_once_and_toggle_silently() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    let host = rt.state.registry.host(PluginId("fixture"));
    std::thread::scope(|scope| {
        scope.spawn(|| host.emit(vec![Effect::Hud("Done".into())]));
    });
    assert!(rt.state.hud.is_none());
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Done");
    host.emit(vec![Effect::ToggleStreamerMode]);
    rt.frame(0.02);
    assert!(rt.state.streamer);
    assert!(rt.state.hud.is_none());
    assert!(format!("{:?}", rt.accessibility_json()).contains("Streamer"));
    host.emit(vec![Effect::Close]);
    rt.frame(0.02);
    assert!(!rt.state.visible);
    host.emit(vec![Effect::ToggleStreamerMode]);
    rt.frame(0.02);
    assert!(!rt.state.streamer);
    assert!(rt.state.hud.is_none());
    rt.frame(0.02);
    assert!(!rt.state.streamer);
}

#[test]
fn confirmation_without_fields_routes_enter_and_dismisses() {
    struct Confirmation;
    impl sigil_core::View for Confirmation {
        fn title(&self) -> &str {
            "Run task"
        }
        fn screen(&self) -> sigil_core::Screen<'_> {
            sigil_core::Screen::Form(sigil_core::Form {
                fields: vec![],
                submit_title: "Run".into(),
            })
        }
        fn submit(&mut self, _: &Host) -> Outcome {
            Outcome::Done(vec![Effect::Close])
        }
    }
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, tx| s.push(PluginId("fixture"), Box::new(Confirmation), tx));
    rt.frame(0.02);
    assert!(rt.state.visible);
    press(&mut rt, Key::Enter);
    assert!(!rt.state.visible);
}

fn clipboard_layout(
    elements: &[rune::runtime::ElementInfo],
) -> ([f32; 4], [[f32; 4]; 3], Option<[f32; 4]>) {
    assert!(
        !elements
            .iter()
            .any(|e| { !e.exiting && matches!(e.text.as_deref(), Some("Copied" | "Last used")) }),
        "date metadata labels absent from clipboard detail tree"
    );
    let preview = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("history-preview"))
        .expect("history preview card")
        .rect;
    let rows = ["Source", "Type", "Size"].map(|label| {
        elements
            .iter()
            .find(|e| !e.exiting && e.text.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("missing {label}"))
            .rect
    });
    // The optional sensitive Filename row (present only for named images);
    // its rect is returned separately so card/public rows can be compared
    // across clips with and without it.
    let filename = elements
        .iter()
        .find(|e| !e.exiting && e.text.as_deref() == Some("Filename"))
        .map(|e| e.rect);
    (preview, rows, filename)
}

#[tear_pbt::test]
fn clipboard_preview_copies_mouse_selection() {
    use tear_pbt::prelude::*;

    const COMMAND: &str = "env -u RUSTUP_TOOLCHAIN cargo run -p sigil";
    property(
        gens::tuple((gens::usize_range(600..=720), gens::bool(), gens::bool())),
        |_, (width, backwards, word)| {
            let mut rt =
                App::new(spec()).headless_runtime((width as f32, 560.), Env::new(true, 1.));
            let board = rune::clipboard::memory();
            rt.use_clipboard(&board);
            rt.update(|s, _| {
                fixture::history(s, false, |s| {
                    for entry in [Clip::text(COMMAND), Clip::text("Résumé\nsecond line")] {
                        s.registry
                            .dispatch(&sigil_core::Event::ClipboardChanged(entry));
                    }
                })
            });
            rt.frame(0.);
            let [x, y, width, _] = clipboard_layout(&rt.elements()).0;
            let (left, right) = (x + 17., x + width - 24.);
            let (from, to) = if backwards {
                (right, left)
            } else {
                (left, right)
            };
            let expected = if word {
                press(&mut rt, Key::Down);
                for _ in 0..2 {
                    rt.pointer_down(left + 80., y + 26.);
                    rt.pointer_up(left + 80., y + 26.);
                }
                "RUSTUP_TOOLCHAIN"
            } else {
                rt.pointer_down(from, y + 26.);
                rt.pointer_move(to, y + 26.);
                rt.pointer_up(to, y + 26.);
                "Résumé"
            };
            rt.frame(0.02);
            assert_eq!(rt.selected_text().as_deref(), Some(expected));
            press(
                &mut rt,
                KeyEvent {
                    key: Key::Command('c'),
                    mods: Mods::CMD,
                },
            );
            assert_eq!(board.text().unwrap().as_str(), expected);
            press(&mut rt, if word { Key::Up } else { Key::Down });
            assert_eq!(rt.state.list.index, usize::from(!word));
            assert_eq!(rt.selected_text(), None);
            rt.update(Shell::clipboard_changed);
            rt.frame(0.02);
            rt.update(|s, tx| {
                s.show_command(
                    sigil_core::CommandRef {
                        plugin: PluginId("clipboard"),
                        command: sigil_core::CommandId("history"),
                    },
                    tx,
                )
            });
            assert_eq!(rt.state.list.hits.len(), 3);
            let preview = rt.state.stack.last().unwrap().preview.as_ref().unwrap();
            assert_eq!(preview.markdown.as_ref(), expected);
            assert!(
                rt.state
                    .list
                    .hits
                    .iter()
                    .any(|hit| hit.data.title == COMMAND)
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn clipboard_preview_stays_put_across_selections() {
    use tear_pbt::prelude::*;

    property(
        gens::tuple((
            gens::usize_range(600..=720),
            gens::usize_range(560..=720),
            gens::bool(),
        )),
        |_, (width, height, masked)| {
            let size = (width as f32, height as f32);
            let mut rt = App::new(spec()).headless_runtime(size, Env::new(true, 1.));
            rt.update(|s, _| {
                fixture::history(s, masked, |s| {
                    let image = rune::ClipboardImage::from_rgba(2, 1, &[255; 8]).unwrap();
                    // Distinct dimensions/pixels from the plain image above
                    // so image dedup keeps this named image as its own
                    // entry; its text duplicates the file path, as Finder
                    // copies do, so the basename belongs in metadata.
                    let named_image = rune::ClipboardImage::from_rgba(3, 2, &[7; 24]).unwrap();
                    for clip in [
                        Clip {
                            url: Some("https://example.org/notes".into()),
                            source_app: Some("org.example.VeryLongBrowserName".repeat(4)),
                            ..Clip::text("https://example.org/notes")
                        },
                        Clip {
                            files: vec!["/tmp/a.txt".into(), "/tmp/b.txt".into()],
                            source_app: Some("Finder".into()),
                            ..Default::default()
                        },
                        Clip {
                            image_png: Some(image.png().into()),
                            ..Default::default()
                        },
                        Clip {
                            text: Some("/tmp/private-screenshot.png".into()),
                            files: vec!["/tmp/private-screenshot.png".into()],
                            image_png: Some(named_image.png().into()),
                            source_app: Some("Finder".into()),
                            ..Default::default()
                        },
                        Clip::text("fn main() {\n    println!(\"hello\");\n}\n".repeat(8)),
                        Clip::text("A line of text.\n".repeat(20)),
                        Clip::text("Hi"),
                    ] {
                        s.registry
                            .dispatch(&sigil_core::Event::ClipboardChanged(clip));
                    }
                });
            });
            rt.frame(0.);
            assert_eq!(rt.state.list.hits.len(), 7);
            let original = clipboard_layout(&rt.elements());
            let mut saw_named_image = false;
            let mut saw_plain_image = false;
            for index in 1..7 {
                let previous = rt.state.list.selected().unwrap().item.clone();
                press(&mut rt, Key::Down);
                assert_ne!(rt.state.list.selected().unwrap().item, previous);
                assert_eq!(rt.state.list.index, index);
                // Identify the named/plain-image clips from the real cached
                // detail (list titles are masked in streamer mode).
                let (named_image, plain_image) = {
                    let preview = rt.state.stack.last().unwrap().preview.as_ref().unwrap();
                    let named = preview
                        .metadata
                        .iter()
                        .any(|(key, _, _)| key.as_ref() == "Filename");
                    let image = preview
                        .metadata
                        .iter()
                        .any(|(key, value, _)| key.as_ref() == "Type" && value.as_ref() == "image");
                    (named, image && !named)
                };
                saw_named_image |= named_image;
                saw_plain_image |= plain_image;
                let (preview, rows, filename) = clipboard_layout(&rt.elements());
                // Card and public metadata rows stay put whether or not the
                // optional Filename row is present (reserved capacity, no
                // visible placeholder row for the other clips).
                assert_eq!(
                    (preview, rows),
                    (original.0, original.1),
                    "selection {index}"
                );
                assert_eq!(
                    filename.is_some(),
                    named_image,
                    "filename row only for the named image at {index}"
                );
                if let Some([x, y, w, h]) = filename {
                    let [rx, _, rw, rh] = rows[0];
                    assert_eq!(
                        (x, w, h),
                        (rx, rw, rh),
                        "filename row aligns with metadata rows"
                    );
                    assert!(
                        !rows.iter().any(|row| row[1] == y),
                        "filename row occupies its own reserved slot"
                    );
                    // The named image has all four reserved rows
                    // (Source/Type/Size/Filename), so its final row ends
                    // at the detail pane's inner bottom (22 padding). A
                    // six-row reserve would leave two blank rows below it.
                    let detail = rt
                        .elements()
                        .iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some("detail"))
                        .expect("detail pane")
                        .rect;
                    let gap = detail[1] + detail[3] - 22. - (y + h);
                    assert!(
                        gap.abs() <= 2.,
                        "filename row reclaims reserved space at {width}x{height}: gap {gap}"
                    );
                    let shows_basename = rt
                        .elements()
                        .iter()
                        .any(|e| !e.exiting && e.text.as_deref() == Some("private-screenshot.png"));
                    assert_eq!(
                        shows_basename, !masked,
                        "sensitive basename shown only when revealed"
                    );
                }
            }
            assert!(saw_named_image, "named image was selected");
            assert!(saw_plain_image, "unnamed image was selected");
            rt.update(|s, _| assert!(s.toggle_streamer().is_none()));
            rt.frame(0.02);
            assert_eq!(rt.state.streamer, !masked);
            let (preview, rows, _) = clipboard_layout(&rt.elements());
            assert_eq!((preview, rows), (original.0, original.1), "streamer toggle");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn clipboard_preview_stays_put_across_streamer_toggles() {
    use tear_pbt::prelude::*;

    property(
        gens::tuple((
            gens::usize_range(420..=720),
            gens::constant_from([
                ("handoff", "sketches"),
                ("notes", "https://example.org"),
                ("image", "Small caption"),
            ]),
        )),
        |_, (width, (query, content))| {
            let size = (width as f32, 460.);
            let mut rt = App::new(spec()).headless_runtime(size, Env::new(true, 1.));
            rt.update(|s, _| {
                fixture::history(s, false, |s| {
                    fixture::seed_clipboard(s);
                    let image = rune::ClipboardImage::from_rgba(2, 1, &[255; 8]).unwrap();
                    let mut clip = Clip::text("Small caption");
                    clip.image_png = Some(image.png().into());
                    clip.files = vec!["/tmp/private-toggle.png".into()];
                    s.registry
                        .dispatch(&sigil_core::Event::ClipboardChanged(clip));
                });
            });
            rt.frame(0.);
            press(&mut rt, Key::Text(query.into()));
            let selected = rt.state.list.selected().unwrap().item.clone();
            let mut original = None;
            for masked in [false, true, false] {
                if masked != rt.state.streamer {
                    rt.update(|s, _| assert!(s.toggle_streamer().is_none()));
                    rt.frame(0.02);
                }
                assert_eq!(rt.state.list.selected().unwrap().item, selected);
                assert!(rt.state.input.focused);
                assert_eq!(rt.state.input.text, query);
                assert_eq!(rt.state.input.is_secure(), masked);
                let elements = rt.elements();
                let layout @ (preview, _, _) = clipboard_layout(&elements);
                let [x, y, w, h] = preview;
                assert!(
                    x > 0. && y >= 0. && w > 0. && h > 0. && x + w <= size.0 && y + h <= size.1
                );

                assert_eq!(*original.get_or_insert(layout), layout);
                let shows = |needle: &str| {
                    elements.iter().any(|e| {
                        !e.exiting
                            && e.text.as_deref().is_some_and(|t| t.contains(needle))
                            && e.rect[0] >= x
                            && e.rect[1] >= y
                            && e.rect[1] < y + h
                    })
                };
                assert_eq!(shows("Hidden in streamer mode"), masked);
                assert_eq!(shows(content), !masked, "{content}");
                // The named image keeps its (masked) Filename row in both
                // modes; the basename itself appears only when revealed.
                // The other selections have no filename at all.
                let shows_basename = elements
                    .iter()
                    .any(|e| !e.exiting && e.text.as_deref() == Some("private-toggle.png"));
                assert_eq!(
                    shows_basename,
                    !masked && query == "image",
                    "sensitive filename present only when revealed"
                );
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn clipboard_previews_survive_rapid_navigation() {
    use sigil_core::{Event, ImageSrc};
    use tear_pbt::prelude::*;

    property(gens::vec(gens::bool(), 1..=6), |_, moves| {
        let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        for width in 60..64 {
            let image =
                rune::ClipboardImage::from_rgba(width, 1, &vec![255; width as usize * 4]).unwrap();
            rt.state.registry.dispatch(&Event::ClipboardChanged(Clip {
                image_png: Some(image.png().into()),
                ..Default::default()
            }));
        }
        press(&mut rt, Key::Text("clipboard history".into()));
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.list.hits.len(), 4);
        for down in moves {
            press(&mut rt, if down { Key::Down } else { Key::Up });
            let list = &rt.state.list;
            let frame = rt.state.stack.last().unwrap();
            let cache = rt.state.icons.as_ref().unwrap();
            for (i, hit) in list.hits.iter().enumerate() {
                if i.abs_diff(list.index) > 1 {
                    continue;
                }
                let detail = frame.view.detail(&hit.item.key).unwrap();
                let Some(ImageSrc::File(path)) = detail.image else {
                    panic!("expected saved image")
                };
                let preview = || cache.file_scaled(&path, 385., 2.);
                let size = preview().wait().unwrap();
                assert_eq!(preview().size(), Some(size), "cold preview at {i}");
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn clipboard_failed_row_keeps_both_errors_while_mounted() {
    use sigil_core::{Event, Icon, ImageSrc};
    use tear_pbt::prelude::*;

    property(gens::vec(gens::bool(), 1..=4), |_, moves| {
        let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        for width in 60..62 {
            let image =
                rune::ClipboardImage::from_rgba(width, 1, &vec![255; width as usize * 4]).unwrap();
            rt.state.registry.dispatch(&Event::ClipboardChanged(Clip {
                image_png: Some(image.png().into()),
                ..Default::default()
            }));
        }
        rt.update(|s, tx| {
            s.show_command(
                sigil_core::CommandRef {
                    plugin: PluginId("clipboard"),
                    command: sigil_core::CommandId("history"),
                },
                tx,
            )
        });

        let hit = &rt.state.list.hits[1];
        let Icon::Image(ImageSrc::File(thumbnail)) = &hit.data.icon else {
            panic!("expected saved thumbnail")
        };
        let frame = rt.state.stack.last().unwrap();
        let original = frame.view.original_image(&hit.item.key).unwrap();
        assert_ne!(thumbnail, original);
        let paths = [thumbnail.clone(), original.to_owned()];
        let png = std::fs::read(original).unwrap();
        let cache = rt.state.icons.as_ref().unwrap();
        let failed = paths.each_ref().map(|path| {
            std::fs::write(path, b"invalid PNG").unwrap();
            let image = cache.file_scaled(path, 28., 2.);
            assert!(image.wait().is_err());
            image
        });
        rt.frame(0.02);
        drop(failed);

        // Repair both files so any fresh read would succeed.
        for path in &paths {
            std::fs::write(path, &png).unwrap();
        }
        for down in moves {
            press(&mut rt, if down { Key::Down } else { Key::Up });
            let cache = rt.state.icons.as_ref().unwrap();
            let errors = paths
                .each_ref()
                .map(|path| cache.file_scaled(path, 28., 2.).wait().is_err());
            assert_eq!(errors, [true, true], "row retried thumbnail or original");

            let elements = rt.elements();
            let [left, top, width, height] = elements
                .iter()
                .filter(|e| !e.exiting && e.key.as_deref() == Some("result-item"))
                .nth(1)
                .expect("second clipboard row")
                .rect;
            assert!(
                elements.iter().any(|e| {
                    let [x, y, w, h] = e.rect;
                    !e.exiting
                        && e.text.as_deref() == Some("I")
                        && e.opacity > 0.
                        && w > 0.
                        && h > 0.
                        && (left..left + width).contains(&(x + w / 2.))
                        && (top..top + height).contains(&(y + h / 2.))
                }),
                "missing visible Image initial in the broken row"
            );
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn clipboard_saved_row_uses_original_after_thumbnail_decode_failure() {
    use sigil_core::{Icon, ImageSrc};

    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    fixture::seed_images(&rt.state);
    rt.update(|s, tx| {
        s.show_command(
            sigil_core::CommandRef {
                plugin: PluginId("clipboard"),
                command: sigil_core::CommandId("history"),
            },
            tx,
        )
    });
    let hit = &rt.state.list.hits[1];
    let key = format!("loaded-{}", hit.item.key.as_str());
    let Icon::Image(ImageSrc::File(thumbnail)) = &hit.data.icon else {
        panic!("expected saved thumbnail")
    };
    let frame = rt.state.stack.last().unwrap();
    let Some(ImageSrc::File(original)) = frame.view.detail(&hit.item.key).unwrap().image else {
        panic!("expected saved clipboard image")
    };
    std::fs::write(thumbnail, b"invalid PNG").unwrap();
    let cache = rt.state.icons.as_ref().unwrap();
    let failed = cache.file_scaled(thumbnail, 28., 2.);
    assert!(failed.wait().is_err());
    let expected = cache.file_scaled(original, 28., 2.);
    expected.wait().unwrap();
    let original_id = expected.pixels().signature().0;

    let assert_original = |rt: &rune::Runtime<Shell>| {
        let tree = &rt.core().tree;
        let row = tree.selects_index(&key).expect("saved row image");
        let pixels = tree.nodes[row].vis.cold.pixels.as_ref().unwrap();
        assert_eq!(pixels.signature().0, original_id);
    };
    rt.frame(0.02);
    assert_original(&rt);
    drop((failed, expected));
    press(&mut rt, Key::Down);
    assert_original(&rt);
}

#[test]
fn clipboard_detail_shows_thumbnail_until_full_image_is_ready() {
    use sigil_core::{Icon, ImageSrc};
    use std::cell::Cell;

    thread_local! {
        static PENDING: Cell<bool> = const { Cell::new(true) };
    }
    let mut app = spec();
    app.view = |s, cx| {
        let Some(detail) = s.stack.last().and_then(|f| f.preview.as_ref()) else {
            return view::panel(s, cx);
        };
        // Observe the actual pixel handles through the headless element tree.
        let pane = if PENDING.get() {
            view::detail_pane_with_size(s, detail, |_| None)
        } else {
            view::detail_pane(s, detail)
        };
        let preview = &pane.children[0];
        let id = |el: &rune::El| el.vis.cold.pixels.as_ref().unwrap().signature().0;
        let retained = preview.children.first().map(id);
        let key = format!("preview-{}-{retained:?}", id(preview));
        pane.key(key)
    };
    let mut rt = App::new(app).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    fixture::seed_images(&rt.state);
    press(&mut rt, Key::Text("clipboard history".into()));
    press(&mut rt, Key::Enter);

    let hit = &rt.state.list.hits[1];
    let Icon::Image(ImageSrc::File(thumbnail_path)) = &hit.data.icon else {
        panic!("expected saved thumbnail")
    };
    let frame = rt.state.stack.last().unwrap();
    let Some(ImageSrc::File(path)) = frame.view.detail(&hit.item.key).unwrap().image else {
        panic!("expected saved clipboard image")
    };
    let cache = rt.state.icons.as_ref().unwrap();
    let thumbnail = cache.file_scaled(thumbnail_path, 28., 2.);
    let full = cache.file_scaled(&path, 385., 2.);
    thumbnail.wait().unwrap();
    full.wait().unwrap();
    let thumb_id = thumbnail.pixels().signature().0;
    let full_id = full.pixels().signature().0;
    assert_ne!(thumb_id, full_id);
    rt.update(|s, _| {
        s.list.index = 1;
        s.refresh_preview();
    });
    rt.frame(0.02);
    assert!(
        rt.find(&format!("preview-{thumb_id}-Some({full_id})"))
            .is_some()
    );

    // A fresh cache guarantees a real decode wake. Avoid rt.update, which
    // would itself invalidate the view and hide a missing redraw.
    let (send, wakes) = std::sync::mpsc::channel();
    rt.state.setup_images(Arc::new(move || {
        let _ = send.send(());
    }));
    PENDING.set(false);
    let ready = rt.state.icons.as_ref().unwrap().file_scaled(path, 385., 2.);
    ready.wait().unwrap();
    wakes
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    rt.frame(0.02);
    let ready_id = ready.pixels().signature().0;
    assert!(rt.find(&format!("preview-{ready_id}-None")).is_some());
}

#[test]
fn clipboard_image_sources_and_masking() {
    use sigil_core::{Icon, ImageSrc};
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    fixture::seed_images(&rt.state);
    rt.update(|s, tx| {
        s.show_command(
            sigil_core::CommandRef {
                plugin: PluginId("clipboard"),
                command: sigil_core::CommandId("history"),
            },
            tx,
        )
    });
    rt.frame(0.02);
    let frame = rt.state.stack.last().unwrap();
    for (i, hit) in rt.state.list.hits.iter().take(2).enumerate() {
        let Icon::Image(source) = &hit.data.icon else {
            panic!("missing thumbnail")
        };
        let detail = frame.view.detail(&hit.item.key).unwrap();
        match (i, source, detail.image) {
            (0, ImageSrc::Bytes { id, .. }, Some(ImageSrc::Bytes { id: preview, .. })) => {
                assert_ne!(*id, preview)
            }
            (1, ImageSrc::File(path), Some(ImageSrc::File(preview))) => assert_ne!(*path, preview),
            _ => panic!("unexpected image source"),
        }
    }
    rt.update(|s, _| {
        assert!(s.toggle_streamer().is_none());
    });
    rt.frame(0.02);
    for i in 0..2 {
        let hit = rt.state.list.selected().unwrap();
        assert!(matches!(hit.data.icon, Icon::Symbol("private")));
        assert_eq!(hit.data.title, "Image ••••••");
        assert!(format!("{:?}", rt.accessibility_json()).contains("Hidden in streamer mode"));
        if i == 0 {
            press(&mut rt, Key::Down);
        }
    }
}

fn run_controlled(effects: Vec<Effect>) -> (rune::Runtime<Shell>, Host) {
    let plugin = Arc::new(Controlled {
        effects,
        calls: AtomicUsize::new(0),
    });
    let shell = Shell::new(None, vec![plugin.clone()], vec![]);
    let host = shell.registry.host(PluginId("controlled"));
    let mut rt = App::new(spec())
        .with_state(shell)
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    press(&mut rt, Key::Text("single".into()));
    press(&mut rt, Key::Enter);
    assert_eq!(plugin.calls.load(Ordering::Relaxed), 1);
    (rt, host)
}

#[test]
fn action_close_allows_delayed_paste_but_user_transitions_cancel_it() {
    let paste = || Effect::Paste(Clip::text("delayed"));
    let (mut rt, host) = run_controlled(vec![Effect::Close]);
    assert!(!rt.state.visible);
    host.emit(vec![paste()]);
    rt.frame(0.02);
    assert_eq!(rt.take_copy_request().as_deref(), Some("delayed"));

    for transition in ["escape", "blur", "hotkey", "reopen"] {
        let (mut rt, host) = run_controlled(if transition == "reopen" {
            vec![Effect::Close]
        } else {
            vec![]
        });
        match transition {
            "escape" => press(&mut rt, Key::Escape),
            "blur" => rt.update(Shell::hide),
            _ => rt.update(Shell::toggle),
        }
        rt.frame(0.02);
        assert_eq!(rt.state.visible, transition == "reopen");
        host.emit(vec![paste(), Effect::Hud("Completed".into())]);
        rt.frame(0.02);
        assert!(rt.take_copy_request().is_none(), "{transition}");
        if rt.state.visible {
            assert_eq!(rt.state.hud.as_ref().unwrap().message, "Completed");
        }
    }
}

#[test]
fn old_worker_cannot_borrow_the_next_action_generation() {
    let (mut rt, host) = run_controlled(vec![]);
    let (send, recv) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    let notify = host.clone();
    host.spawn(move || {
        notify.emit(vec![
            Effect::Paste(Clip::text("old")),
            Effect::Hud("Old job finished".into()),
        ])
    });
    let job = recv.try_recv().unwrap();
    press(&mut rt, Key::Enter);
    std::thread::spawn(job).join().unwrap();
    rt.frame(0.02);
    assert!(rt.take_copy_request().is_none());
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Old job finished");
}

#[test]
fn stale_sensitive_feedback_uses_current_privacy_mode() {
    let (mut rt, host) = run_controlled(vec![]);
    let feedback = || Effect::SensitiveHud {
        text: "Private output".into(),
        masked: "Script finished".into(),
    };
    host.emit(vec![feedback()]);
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Private output");
    host.emit(vec![feedback(), Effect::ToggleStreamerMode]);
    rt.frame(0.02);
    assert!(rt.state.streamer);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Script finished");
    rt.update(Shell::hide);
    rt.update(Shell::toggle);
    host.emit(vec![Effect::Close, feedback()]);
    rt.frame(0.02);
    assert!(rt.state.visible);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Script finished");
    assert!(!format!("{:?}", rt.accessibility_json()).contains("Private output"));
    rt.update(Shell::hide);
    host.emit(vec![
        Effect::Close,
        feedback(),
        Effect::Hud("Finished".into()),
    ]);
    let batches = rt.state.workers.drain(rt.state.generation);
    assert!(matches!(
        batches[0].2.as_slice(),
        [Effect::SensitiveHud { .. }, Effect::Hud(_)]
    ));
}

#[test]
fn emitted_hud_preserves_copy_dismissal() {
    let (mut rt, host) = run_controlled(vec![Effect::Copy(Clip::text("ready"))]);
    let id = rt.take_copy_request().unwrap().id().unwrap();
    assert!(rt.complete_copy(id, Ok(())));
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Copied");
    host.emit(vec![Effect::Hud("Script finished".into())]);
    rt.frame(0.02);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Script finished");
    for _ in 0..80 {
        rt.frame(0.02);
    }
    assert!(!rt.state.visible);
    host.emit(vec![Effect::Paste(Clip::text("still current"))]);
    rt.frame(0.02);
    assert!(rt.take_copy_request().is_some());
}

#[test]
fn unsaved_toggle_still_updates_privacy_and_reports_both_directions() {
    use sigil_core::Services;
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    // A directory at the target path forces rename to fail even as root.
    std::fs::create_dir_all(rt.state.workers.data_dir().join("streamer")).unwrap();
    press(&mut rt, Key::Text("streamer mode".into()));
    for (on, message) in [
        (true, "Streamer mode on (not saved)"),
        (false, "Streamer mode off (not saved)"),
    ] {
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.streamer, on);
        assert_eq!(rt.state.hud.as_ref().unwrap().message, message);
    }
}

#[test]
fn list_detail_is_cached_until_selection_or_snapshot_changes() {
    use sigil_core::{Detail, ItemKey, Screen, Section, View};
    struct Notes {
        selected: Option<ItemKey>,
        sections: Vec<Section>,
        calls: Arc<AtomicUsize>,
    }
    impl View for Notes {
        fn title(&self) -> &str {
            "Notes"
        }
        fn screen(&self) -> Screen<'_> {
            Screen::List {
                sections: &self.sections,
            }
        }
        fn selected(&mut self, key: Option<&ItemKey>) {
            self.selected = key.cloned();
        }
        fn detail(&self, key: &ItemKey) -> Option<Detail> {
            assert_eq!(self.selected.as_ref(), Some(key));
            self.calls.fetch_add(1, Ordering::Relaxed);
            Some(Detail {
                markdown: key.as_str().into(),
                image: None,
                metadata: vec![],
            })
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let items = ["a", "b"]
        .into_iter()
        .map(|key| Item::new(key, key, Action::new("Close", Effect::Close)))
        .collect();
    let notes = Notes {
        selected: None,
        sections: vec![Section { title: None, items }],
        calls: calls.clone(),
    };
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(move |s, tx| s.push(PluginId("fixture"), Box::new(notes), tx));
    for _ in 0..4 {
        rt.frame(0.02);
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    press(&mut rt, Key::Down);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(
        &*rt.state
            .stack
            .last()
            .unwrap()
            .preview
            .as_ref()
            .unwrap()
            .markdown,
        "b"
    );
    rt.state.refresh_view();
    assert_eq!(calls.load(Ordering::Relaxed), 3);
}

#[test]
fn clipboard_placeholder_reads_only_fixture_text_off_thread() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    let host = rt.state.registry.host(PluginId("quicklinks"));
    let board = rt.state.workers.fixture_clipboard.clone().unwrap();
    rt.use_clipboard(&board);
    let ui = std::thread::current().id();
    let read = || {
        let (send, recv) = std::sync::mpsc::channel();
        host.read_clipboard_text(move |text| {
            assert_ne!(std::thread::current().id(), ui);
            send.send(text).unwrap();
        });
        recv.try_recv().unwrap()
    };
    assert!(read().is_none());
    rt.update(|_, tx| tx.copy("Résumé & 東京"));
    rt.frame(0.02);
    assert_eq!(read().as_deref(), Some("Résumé & 東京"));
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = reads.clone();
    board.set_offer(
        rune::clipboard::ClipboardOffer::new()
            .mime("org.nspasteboard.ConcealedType", vec![1])
            .mime_lazy("text/plain;charset=utf-8", move || {
                counter.fetch_add(1, Ordering::Relaxed);
                Some(b"hidden".to_vec())
            }),
    );
    // Installing a memory offer can itself materialize the plain text.
    let before = reads.load(Ordering::Relaxed);
    assert!(read().is_none());
    assert_eq!(reads.load(Ordering::Relaxed), before);
    board.set_content(rune::ClipboardContent::default().with_files(vec!["/fixture/file".into()]));
    assert!(read().is_none());
    board.set_offer(
        rune::clipboard::ClipboardOffer::new().mime("text/plain;charset=utf-8", vec![0xff]),
    );
    assert!(read().is_none());
}

#[test]
fn delayed_job_keeps_its_generation_and_uses_fixture_queue() {
    let (mut rt, host) = run_controlled(vec![]);
    let (send, recv) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    let notify = host.clone();
    host.spawn_after(std::time::Duration::from_millis(300), move || {
        notify.emit(vec![Effect::Close, Effect::Hud("Delayed".into())])
    });
    let job = recv.try_recv().unwrap();
    press(&mut rt, Key::Enter);
    std::thread::spawn(job).join().unwrap();
    rt.frame(0.02);
    assert!(rt.state.visible);
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Delayed");
}

#[test]
fn clipboard_reply_keeps_the_requesting_action_generation() {
    let (mut rt, host) = run_controlled(vec![]);
    let (send, recv) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    let notify = host.clone();
    host.read_clipboard_text(move |_| {
        notify.emit(vec![
            Effect::OpenUrl("https://example.invalid/".into()),
            Effect::Hud("Complete".into()),
        ])
    });
    let job = recv.try_recv().unwrap();
    press(&mut rt, Key::Enter);
    std::thread::spawn(job).join().unwrap();
    let batches = rt.state.workers.drain(rt.state.generation);
    assert!(matches!(batches[0].2.as_slice(), [Effect::Hud(_)]));
}

#[test]
fn pending_file_icon_repaints_without_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.png");
    std::fs::write(&path, include_bytes!("../assets/fixtures/docs.png")).unwrap();
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    let (send, wakes) = std::sync::mpsc::channel();
    rt.update(|s, _| {
        s.setup_images(Arc::new(move || {
            let _ = send.send(());
        }));
        let first = &mut s.list.hits[0];
        first.data = Arc::new(
            (*first.data)
                .clone()
                .icon(sigil_core::Icon::File(path.clone())),
        );
    });
    rt.frame(0.02);
    // The first frame may already contain the decoded image. Drive any further
    // frames only from Rune's decode wakes, without another input event.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.find("loaded-Calendar").is_none() {
        wakes
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .expect("file icon did not wake the renderer");
        rt.frame(0.02);
    }
}

#[test]
fn gif_suggestion_prefills_editable_query_and_tracks_grid_selection() {
    let mut shell = Shell::new(None, vec![], vec![]);
    fixture::scene(&mut shell, "gif-grid");
    let mut rt = App::new(spec())
        .with_state(shell)
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    // Drive lookup, debounced provider replies and preview fetches explicitly.
    // A fixed number of rendered frames does not guarantee a follow-up poll.
    let (send, jobs) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    let settle = |rt: &mut rune::Runtime<Shell>| {
        while let Ok(job) = jobs.try_recv() {
            job();
            rt.update(|s, tx| {
                s.poll(0., tx);
            });
        }
        rt.frame(0.02);
    };
    press(&mut rt, Key::Text("gif kittens".into()));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.input.text, "kittens");
    press(&mut rt, Key::Text("!".into()));
    assert_eq!(rt.state.input.text, "kittens!");
    settle(&mut rt);
    let preview = |s: &Shell| {
        let detail = s.stack.last().unwrap().preview.as_ref().unwrap();
        assert!(detail.image.is_some());
        detail.markdown.to_string()
    };
    assert!(preview(&rt.state).contains("Happy cat"));
    press(&mut rt, Key::Right);
    settle(&mut rt);
    assert!(preview(&rt.state).contains("Hello bear"));
    assert!(rt.find("detail").is_some());
}

#[derive(Default)]
pub(super) struct PopView(Vec<sigil_core::Section>);
impl sigil_core::View for PopView {
    fn title(&self) -> &str {
        "Pop test"
    }
    fn screen(&self) -> sigil_core::Screen<'_> {
        sigil_core::Screen::List { sections: &self.0 }
    }
    fn poll(&mut self) -> bool {
        if let Some(section) = self.0.first_mut()
            && section.items[0].title == "Original link"
        {
            section.items[0].title = "Updated link".into();
            return true;
        }
        false
    }
}

#[test]
fn pop_restores_and_polls_parent_before_draw() {
    let (mut rt, host) = run_controlled(vec![]);

    rt.update(move |s, tx| {
        let id = host.plugin();
        s.finish(id, Outcome::Done(vec![Effect::Pop]), tx);
        assert!(s.visible && s.stack.is_empty());
        let parent = PopView(vec![sigil_core::Section {
            title: None,
            items: vec![Item::new(
                "link",
                "Original link",
                Action::new("Close", Effect::Close),
            )],
        }]);
        s.push(id, Box::new(parent), tx);
        assert_eq!(s.list.selected().unwrap().data.title, "Original link");
        s.push(id, Box::<PopView>::default(), tx);
        s.begin_action();
        s.finish(
            id,
            Outcome::Done(vec![Effect::Hud("Saved".into()), Effect::Pop]),
            tx,
        );
        assert_eq!(s.list.selected().unwrap().data.title, "Updated link");
    });
    rt.frame(0.02);
    assert!(rt.state.visible);
    assert_eq!(rt.state.stack.len(), 1);
    assert!(format!("{:?}", rt.accessibility_json()).contains("Updated link"));
    assert_eq!(rt.state.hud.as_ref().unwrap().message, "Saved");
}

#[test]
fn worker_pop_requires_uninterrupted_view_and_action() {
    for (transition, depth) in [
        ("none", 1),
        ("duplicate", 1),
        ("escape", 1),
        ("push", 3),
        ("roundtrip", 2),
        ("action", 2),
        ("hide", 0),
    ] {
        let (mut rt, host) = run_controlled(vec![]);
        let id = host.plugin();
        let (send, jobs) = std::sync::mpsc::channel();
        rt.state.workers.deferred.set(send).unwrap();
        rt.update(move |s, tx| {
            for _ in 0..2 {
                s.push(id, Box::<PopView>::default(), tx);
            }
            s.begin_action();
        });
        let notify = host.clone();
        host.spawn(move || {
            if transition == "duplicate" {
                notify.emit(vec![Effect::Pop, Effect::Pop]);
            }
            notify.emit(vec![Effect::Hud("Saved".into()), Effect::Pop]);
        });
        let job = jobs.try_recv().unwrap();
        match transition {
            "escape" => press(&mut rt, Key::Escape),
            "push" | "roundtrip" => rt.update(move |s, tx| {
                s.push(id, Box::<PopView>::default(), tx);
                if transition == "roundtrip" {
                    s.pop(tx);
                }
            }),
            "action" => rt.state.begin_action(),
            "hide" => rt.update(|s, tx| s.hide(tx)),
            _ => {}
        }
        job();
        if transition == "hide" {
            let batches = rt.state.workers.drain(rt.state.generation);
            assert!(matches!(&batches[0].2[..], [Effect::Hud(_)]));
        } else {
            rt.frame(0.02);
            rt.frame(0.02);
            assert!(rt.state.visible);
            assert_eq!(rt.state.hud.as_ref().unwrap().message, "Saved");
        }
        assert_eq!(rt.state.stack.len(), depth, "{transition}");
    }
}

#[test]
fn worker_copy_survives_escape_from_originating_view() {
    let (mut rt, host) = run_controlled(vec![]);
    let id = host.plugin();
    let (send, jobs) = std::sync::mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    rt.update(move |s, tx| {
        s.push(id, Box::<PopView>::default(), tx);
        s.begin_action();
    });
    let notify = host.clone();
    host.spawn(move || notify.emit(vec![Effect::Copy(Clip::text("downloaded"))]));
    let job = jobs.try_recv().unwrap();
    press(&mut rt, Key::Escape);
    assert!(rt.state.stack.is_empty() && rt.state.visible);
    job();
    rt.frame(0.02);
    assert_eq!(rt.take_copy_request().as_deref(), Some("downloaded"));
}

#[tear_pbt::test]
fn devtools_new_results_select_copy_and_require_a_fresh_alt_press() {
    use tear_pbt::prelude::*;

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Type,
        Clipboard,
        TypeBeforeReply,
    }
    use Step::*;

    let steps = gens::vec(
        gens::constant_from([Type, Clipboard, TypeBeforeReply]),
        1..=4,
    );
    property((gens::bool(), steps), |_, (json, steps)| {
        let cmd = sigil_core::CommandRef {
            plugin: PluginId("devtools"),
            command: sigil_core::CommandId(if json { "json" } else { "base64" }),
        };
        let mut rt = crate::launcher().headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        rt.state.streamer = true;
        let mut tx = rune::Tx::default();
        let (typed, value, clip, loaded) = if json {
            ("[1]", "[\n  1\n]", "[2]", "[\n  2\n]")
        } else {
            ("YWJj", "abc", "ZGVm", "def")
        };
        let mut query = String::new();
        let mut expected = String::new();
        for (i, step) in steps.into_iter().enumerate() {
            let shell = &mut rt.state;
            if i == 0 || !matches!(step, Type) {
                if i > 0 {
                    assert!(shell.pop(&mut tx));
                }
                let offer = if matches!(step, Type) { "" } else { clip };
                shell.workers.fixture_clipboard.as_ref().unwrap().set_offer(
                    rune::clipboard::ClipboardOffer::new()
                        .mime("text/plain;charset=utf-8", offer.as_bytes().to_vec()),
                );
                assert!(shell.open_command(cmd, &mut tx));
                query.clear();
                expected.clear();
            }
            if matches!(step, Clipboard) {
                query.push_str(clip);
                expected.push_str(loaded);
            } else {
                if json && !query.is_empty() {
                    // Edit the number inside the array so consecutive edits stay valid.
                    query.insert(query.len() - 1, '1');
                    expected.insert(expected.len() - 2, '1');
                } else {
                    query.push_str(typed);
                    expected.push_str(value);
                }
                shell.input.text.clone_from(&query);
                shell.changed(&mut tx);
            }
            shell.poll(0.02, &mut tx);
            assert_eq!(shell.input.text, query);
            let selected = &shell.list.selected().unwrap().data;
            assert_eq!(selected.actions.primary().title, "Copy");
            assert_eq!(
                selected.title,
                if json {
                    "Formatted JSON · 2 spaces ••••••"
                } else {
                    "Decoded text ••••••"
                }
            );
            assert_eq!(preview(shell), ("Hidden in streamer mode", None));
            assert!(shell.preview_hold.is_none());
            if i > 0 {
                alt(&mut rt, false);
            }
            alt(&mut rt, true);
            assert_eq!(
                preview(&rt.state),
                (expected.as_str(), json.then_some("json"))
            );
            assert!(
                rt.state
                    .list
                    .selected()
                    .unwrap()
                    .data
                    .title
                    .ends_with("••••••")
            );
        }
        alt(&mut rt, false);
        assert_eq!(preview(&rt.state), ("Hidden in streamer mode", None));
        rt.update(|shell, tx| shell.submit(tx));
        assert_eq!(rt.take_copy_request().as_deref(), Some(expected.as_str()));
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();

    fn preview(shell: &Shell) -> (&str, Option<&'static str>) {
        let detail = shell.stack.last().unwrap().preview.as_ref().unwrap();
        (&detail.markdown, detail.language)
    }
}

#[cfg(unix)]
static SCRIPT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(unix)]
fn inline_script(
    headers: &str,
) -> (
    std::sync::MutexGuard<'static, ()>,
    tempfile::TempDir,
    rune::Runtime<Shell>,
) {
    use std::{fs, os::unix::fs::PermissionsExt};
    // Serialize executable script writes against concurrent spawns to avoid Linux ETXTBSY.
    let guard = SCRIPT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // /dev/shm is commonly mounted noexec.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("runner.sh");
    fs::write(
        &path,
        format!(
            r#"#!/bin/sh
# @raycast.title Run?
# @raycast.mode silent
{headers}
printf '%s\n' "$@" > "$0.argv"
"#
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let plugin = sigil_scripts::Scripts::from_dirs(vec![dir.path().to_owned()]);
    let mut rt = App::new(spec())
        .with_state(Shell::new(None, vec![Arc::new(plugin)], vec![]))
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    press(&mut rt, Key::Text("Run".into()));
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Run?");
    press(&mut rt, Key::Tab);
    (guard, dir, rt)
}

#[cfg(unix)]
#[test]
fn inline_args_script_encodes_and_masks() {
    let (_guard, dir, mut rt) = inline_script(
        r#"# @raycast.argument1 {"type":"text","percentEncoded":true}
# @raycast.argument2 {"type":"text","secure":true}
# @raycast.argument3 {"type":"dropdown","optional":true,"data":[{"title":"Production","value":"prod"}]}"#,
    );
    press(&mut rt, Key::Text("é /?".into()));
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Text("hidden-42".into()));
    assert!(!format!("{:?}", rt.accessibility_json()).contains("hidden-42"));
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    let argv = dir.path().join("runner.sh.argv");
    assert!(!argv.exists());
    press(&mut rt, Key::Enter);
    assert_eq!(
        std::fs::read_to_string(argv).unwrap(),
        "%C3%A9%20%2F%3F\nhidden-42\nprod\n"
    );
}

#[cfg(unix)]
#[test]
fn inline_args_script_waits_for_confirmation() {
    let (_guard, dir, mut rt) = inline_script(
        r#"# @raycast.needsConfirmation true
# @raycast.argument1 {"type":"text"}
# @raycast.argument2 {"type":"password"}"#,
    );
    press(&mut rt, Key::Text("first value".into()));
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Text("secret".into()));
    press(&mut rt, Key::Enter);
    assert!(rt.state.inline_args.is_none());
    let view = &rt.state.stack.last().unwrap().view;
    assert_eq!(view.title(), "Run?");
    assert!(
        matches!(view.screen(),sigil_core::Screen::Form(f) if f.fields.is_empty() && f.submit_title=="Run")
    );
    let argv = dir.path().join("runner.sh.argv");
    assert!(!argv.exists());
    press(&mut rt, Key::Enter);
    assert_eq!(
        std::fs::read_to_string(argv).unwrap(),
        "first value\nsecret\n"
    );
}

#[test]
fn inline_args_frecency_records_only_the_item() {
    let mut rt = inline_args_props::runtime();
    let dir = tempfile::tempdir_in("/dev/shm")
        .or_else(|_| tempfile::tempdir())
        .unwrap();
    let path = dir.path().join("history.json");
    rt.state.history = Some(Frecency::load(&path));
    let item = rt.state.list.selected().unwrap().item.clone();
    let text = "unique-arg-text-77";
    let password = "super-secret-pw-99";
    for value in [text, password] {
        press(&mut rt, Key::Tab);
        press(&mut rt, Key::Text(value.into()));
    }
    press(&mut rt, Key::Enter);
    // Fixture workers finish the shell's real pending save before returning.
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(Frecency::load(path).snapshot(0).contains_usage(&item));
    assert!(!saved.contains(text));
    assert!(!saved.contains(password));
}

struct Ranking;
impl Plugin for Ranking {
    fn manifest(&self) -> Manifest {
        Manifest::new("ranking", "Ranking test plugin")
    }
    fn start(&self, host: Host) {
        host.publish(vec![
            Item::new(
                "preferred",
                "Signal",
                Action::new("Open", Effect::Hud("Opening Signal".to_string())),
            ),
            Item::new(
                "competing",
                "Slack",
                Action::new("Open", Effect::Hud("Opening Slack".to_string())),
            ),
        ]);
    }
}

fn ranking_ref(key: &str) -> ItemRef {
    ItemRef {
        plugin: PluginId("ranking"),
        key: key.into(),
    }
}

fn ranking_runtime(path: &std::path::Path) -> rune::Runtime<Shell> {
    let mut shell = Shell::new(None, vec![Arc::new(Ranking)], vec![]);
    shell.history = Some(Frecency::load(path));
    let mut rt = App::new(spec())
        .with_state(shell)
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    for _ in 0..3 {
        rt.frame(0.02);
    }
    rt
}

fn ranking_settle(rt: &mut rune::Runtime<Shell>) {
    for _ in 0..5 {
        rt.frame(0.02);
    }
}

fn ranking_select(rt: &mut rune::Runtime<Shell>, item: &ItemRef) {
    let index = rt
        .state
        .list
        .hits
        .iter()
        .position(|hit| &hit.item == item)
        .unwrap_or_else(|| {
            panic!(
                "missing {item:?} among {:?}",
                rt.state
                    .list
                    .hits
                    .iter()
                    .map(|hit| hit.item.key.as_str().to_owned())
                    .collect::<Vec<_>>()
            )
        });
    rt.update(|s, _| s.list.index = index);
}

fn ranking_research(rt: &mut rune::Runtime<Shell>) {
    rt.update(|s, _| s.request());
    ranking_settle(rt);
}

#[test]
fn root_execution_latches_preferred_item_for_query() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frecency.json");
    let mut rt = ranking_runtime(&path);
    let preferred = ranking_ref("preferred");
    let competing = ranking_ref("competing");
    press(&mut rt, Key::Text("sl".into()));
    ranking_settle(&mut rt);
    assert_eq!(
        rt.state.list.hits[0].item, competing,
        "competing starts first"
    );
    assert!(rt.state.list.hits.iter().any(|hit| hit.item == preferred));
    for activation in 1..=2 {
        ranking_select(&mut rt, &preferred);
        press(&mut rt, Key::Enter);
        ranking_settle(&mut rt);
        let snapshot = rt.state.history.as_ref().unwrap().snapshot(0);
        assert_eq!(
            snapshot.usage(&preferred),
            f64::from(activation),
            "usage after activation {activation}"
        );
        ranking_research(&mut rt);
    }
    let snapshot = rt.state.history.as_ref().unwrap().snapshot(0);
    assert!(
        snapshot.affinity(&Query::new("sl"), &preferred) >= sigil_core::AFFINITY_LATCH_THRESHOLD,
        "affinity latches preferred"
    );
    assert_eq!(
        rt.state.list.hits[0].item, preferred,
        "latched item at row 0"
    );
    assert_eq!(rt.state.list.hits[0].stratum, Stratum::Latched);
    assert!(
        rt.state.list.hits[1..]
            .iter()
            .any(|hit| hit.item == competing),
        "competing item remains below latched item"
    );
}

#[test]
fn legacy_v1_history_saves_as_v2_on_next_launch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frecency.json");
    let preferred = ranking_ref("preferred");
    let legacy_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        &path,
        format!("{{\"ranking/preferred\":{{\"count\":3,\"last_used_unix_secs\":{legacy_ts}}}}}"),
    )
    .unwrap();
    let mut rt = ranking_runtime(&path);
    assert_eq!(
        rt.state
            .history
            .as_ref()
            .unwrap()
            .snapshot(legacy_ts)
            .usage(&preferred),
        3.,
        "legacy v1 usage count preserved on load"
    );
    press(&mut rt, Key::Text("sl".into()));
    ranking_settle(&mut rt);
    ranking_select(&mut rt, &preferred);
    press(&mut rt, Key::Enter);
    ranking_settle(&mut rt);
    let raw = std::fs::read_to_string(&path).expect("execution saves migrated history");
    assert!(raw.contains("\"version\":2"), "saved history is v2: {raw}");
    let reloaded = Frecency::load(&path).snapshot(0);
    let usage = reloaded.usage(&preferred);
    assert!(
        (usage - 4.).abs() < 0.01,
        "legacy usage plus new execution: {usage}"
    );
}

#[test]
fn root_config_error_row_executes_without_recording_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frecency.json");
    let mut shell = Shell::new(
        None,
        vec![Arc::new(Ranking)],
        vec!["synthetic config error".into()],
    );
    shell.history = Some(Frecency::load(&path));
    let mut rt = App::new(spec())
        .with_state(shell)
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    ranking_settle(&mut rt);
    let error_ref = ItemRef {
        plugin: PluginId("shell"),
        key: "config/0".into(),
    };
    press(&mut rt, Key::Text("sl".into()));
    ranking_settle(&mut rt);
    ranking_select(&mut rt, &error_ref);
    press(&mut rt, Key::Enter);
    ranking_settle(&mut rt);
    assert_eq!(
        rt.state.hud.as_ref().map(|hud| hud.message.as_str()),
        Some("synthetic config error"),
        "config error HUD action still runs"
    );
    assert!(rt.state.stack.is_empty());
    let snapshot = rt.state.history.as_ref().unwrap().snapshot(0);
    assert_eq!(
        snapshot.usage(&error_ref),
        0.,
        "config error records no usage"
    );
    assert_eq!(
        snapshot.affinity(&Query::new("sl"), &error_ref),
        0.,
        "config error records no affinity"
    );
    assert!(!path.exists(), "config error execution saves no history");
}
#[test]
fn inline_args_dropdown_pointer_toggle_select_and_blur() {
    let mut rt = inline_args_props::runtime();
    for open in [true, false, true] {
        rt.click("inline-arg-2");
        rt.frame(0.02);
        assert_eq!(rt.state.inline_args.as_ref().unwrap().popup.is_some(), open);
    }
    rt.click("inline-option-2");
    rt.frame(0.02);
    let args = rt.state.inline_args.as_ref().unwrap();
    assert!(args.popup.is_none());
    assert_eq!(args.fields[2].selected, Some(1));
    assert_eq!(args.fields[2].edit.text, "Beta");
    rt.click("inline-arg-2");
    rt.frame(0.02);
    assert_eq!(
        rt.state
            .inline_args
            .as_ref()
            .unwrap()
            .popup
            .unwrap()
            .highlight,
        2
    );
    // Left padding of the search header, outside all inputs.
    rt.pointer_move(10., 30.);
    rt.pointer_down(10., 30.);
    rt.pointer_up(10., 30.);
    rt.frame(0.02);
    let args = rt.state.inline_args.as_ref().unwrap();
    assert!(args.popup.is_none());
    assert_eq!(args.fields[2].selected, Some(1));
}

#[test]
fn inline_args_empty_required_dropdown_stays_invalid() {
    let mut rt = inline_args_props::runtime();
    let hit = rt.state.list.selected().unwrap();
    let mut item = (*hit.data).clone();
    item.arguments = vec![sigil_core::Argument {
        placeholder: "Unavailable".into(),
        optional: false,
        kind: sigil_core::FieldKind::Dropdown(vec![]),
    }];
    rt.state.registry.host(hit.item.plugin).publish(vec![item]);
    rt.frame(0.02);
    rt.frame(0.02);
    rt.click("inline-arg-0");
    rt.frame(0.02);
    assert!(rt.state.inline_args.as_ref().unwrap().popup.is_none());
    for key in [Key::Enter, Key::Right, Key::Text(" ".into()), Key::Enter] {
        press(&mut rt, key);
        let a = rt.state.inline_args.as_ref().unwrap();
        assert_eq!(a.focus, inline_args::Focus::Arg(0));
        assert!(a.fields[0].error);
        assert!(a.fields[0].selected.is_none());
        assert!(a.popup.is_none());
    }
}
