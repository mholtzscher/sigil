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
            assert_eq!(rt.state.list.hits.len(), if hide { 0 } else { 3 });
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
        (vec![Effect::Paste(Clip::text("paste"))], false, false, None),
        (vec![hud], true, true, Some("Last")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let plugin = Arc::new(Controlled {
            effects,
            calls: AtomicUsize::new(0),
        });
        let mut shell = Shell::new(None, vec![plugin.clone()], None);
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
        None,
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
