//! Hold stop() open so each routing assertion runs in a known replacement phase.
use super::*;
use rune::{ClipboardContent, Env, Key, Runtime};
use sigil_core::{
    Action, Command, CommandId, CommandRef, Event, Host, Item, Manifest, Outcome, Payload,
    PluginId, Topic, View,
};
use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};

const ID: PluginId = PluginId("clipboard");
const COMMAND: CommandRef = CommandRef {
    plugin: ID,
    command: CommandId("notes"),
};
const RETRY: &str = "Applying settings — try again";
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Probe {
    pause: Option<(mpsc::Sender<()>, Mutex<mpsc::Receiver<()>>)>,
    calls: Mutex<Vec<String>>,
}
impl Plugin for Probe {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Clipboard")
            .subscribe(Topic::Clipboard)
            .command(Command::view(COMMAND.command.0, "Notebook"))
    }
    fn start(&self, host: Host) {
        host.publish(vec![Item::new(
            "route",
            "Route probe",
            Action::new("Run", Payload("run".into())),
        )]);
    }
    fn stop(&self) {
        if let Some((entered, resume)) = &self.pause {
            entered.send(()).unwrap();
            let _ = resume.lock().unwrap().recv_timeout(TIMEOUT);
        }
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        self.calls.lock().unwrap().push("open".into());
        fixture::Fixture.open(cmd, host)
    }
    fn perform(&self, _: Payload, _: &Host) -> Outcome {
        self.calls.lock().unwrap().push("perform".into());
        Outcome::Done(vec![])
    }
    fn on_event(&self, event: &Event, _: &Host) {
        if let Event::ClipboardChanged(clip) = event {
            self.calls.lock().unwrap().push(clip.text.clone().unwrap());
        }
    }
}

fn replace_while(
    before: impl FnOnce(&mut Runtime<Shell>),
    during: impl FnOnce(&mut Runtime<Shell>, &Probe, &Probe),
) -> (Runtime<Shell>, Arc<Probe>) {
    let (entered, started) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let old = Arc::new(Probe {
        pause: Some((entered, Mutex::new(resume))),
        ..Default::default()
    });
    let new = Arc::new(Probe::default());
    let mut rt = App::new(spec())
        .with_state(Shell::new(None, vec![old.clone()], vec![]))
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    before(&mut rt);
    let registry = rt.state.registry.clone();
    let replacement = new.clone();
    let worker = std::thread::spawn(move || registry.replace(replacement));
    started.recv_timeout(TIMEOUT).unwrap();
    assert!(!rt.state.registry.host(ID).is_active());
    during(&mut rt, &old, &new);
    release.send(()).unwrap();
    worker.join().unwrap().unwrap();
    rt.frame(0.02);
    (rt, new)
}

#[test]
fn replaced_command_and_children_pop_to_original_query() {
    let (mut rt, new) = replace_while(
        |rt| {
            rt.key(Key::Text("Notebook".into()).into());
            rt.frame(0.02);
            rt.key(Key::Enter.into());
            rt.frame(0.02);
            assert_eq!(rt.state.stack.len(), 1);
            rt.update(|s, tx| s.execute(1, tx));
            assert_eq!(rt.state.stack.len(), 2);
        },
        |rt, old, _| {
            rt.frame(0.02);
            assert_eq!(rt.state.stack.len(), 2, "wait for replacement completion");
            rt.update(|s, tx| s.execute(0, tx));
            assert_eq!(rt.state.hud.as_ref().unwrap().message, RETRY);
            assert_eq!(*old.calls.lock().unwrap(), ["open"]);
        },
    );
    assert!(rt.state.stack.is_empty());
    assert_eq!(rt.state.input.text, "Notebook");
    rt.update(|s, tx| assert!(s.open_command(COMMAND, tx)));
    rt.frame(0.02);
    assert_eq!(rt.state.stack.len(), 1);
    assert_eq!(*new.calls.lock().unwrap(), ["open"]);
}

#[test]
fn action_and_command_retry_without_routing_to_retiring_plugin() {
    replace_while(
        |rt| {
            rt.key(Key::Text("Route probe".into()).into());
            rt.frame(0.02);
            assert_eq!(rt.state.list.selected().unwrap().item.plugin, ID);
        },
        |rt, old, new| {
            rt.update(|s, tx| s.execute(0, tx));
            assert_eq!(rt.state.hud.take().unwrap().message, RETRY);
            rt.update(|s, tx| s.show_command(COMMAND, tx));
            assert_eq!(rt.state.hud.as_ref().unwrap().message, RETRY);
            assert!(rt.state.stack.is_empty());
            assert!(old.calls.lock().unwrap().is_empty());
            assert!(new.calls.lock().unwrap().is_empty());
        },
    );
}

#[test]
fn clipboard_reads_during_replacement_reach_new_plugin_in_order() {
    let (_, new) = replace_while(
        |_| {},
        |rt, old, new| {
            for text in ["first", "second"] {
                rt.update(Shell::clipboard_changed);
                let read = rt.take_clipboard_read_requests().pop().unwrap();
                assert!(rt.complete_clipboard_read(read.id, ClipboardContent::new(text)));
                rt.frame(0.02);
            }
            assert!(old.calls.lock().unwrap().is_empty());
            assert!(new.calls.lock().unwrap().is_empty());
        },
    );
    assert_eq!(*new.calls.lock().unwrap(), ["first", "second"]);
}

#[test]
fn replacement_between_open_and_push_retires_only_the_old_view() {
    let (mut rt, _) = replace_while(|_| {}, |_, _, _| {});
    let opened = rt.state.registry.open(&COMMAND);
    rt.state
        .registry
        .replace(Arc::new(Probe::default()))
        .unwrap();
    rt.update(|s, tx| assert!(s.finish_command(COMMAND, opened, tx)));
    rt.frame(0.02);
    assert!(rt.state.stack.is_empty());
    rt.update(|s, tx| assert!(s.open_command(COMMAND, tx)));
    rt.frame(0.02);
    assert_eq!(rt.state.stack.len(), 1);
}
