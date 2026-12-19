use super::{
    Processes,
    scan::{Row, scan},
    view::items,
};
use sigil_core::{
    Accessory, CommandId, Effect, Host, Outcome, Plugin, PluginId, Registry, Run, Screen, Services,
    View,
};
use std::{
    net::TcpListener,
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::{Child, Command},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[test]
fn searches_snapshot_and_prefers_exact_numbers() {
    let row = |pid, name: &str, command: &str, ports| Row {
        pid,
        name: name.into(),
        executable: format!("/bin/{name}"),
        command: command.into(),
        ports,
        start: 1,
        memory: 512_000,
    };
    let rows = [
        row(9, "helper", "helper :3000 456 --token private", vec![]),
        row(456, "Firefox", "browser --profile willow", vec![3000, 9229]),
        row(21, "editor", "editor", vec![]),
    ];
    let first = |q| items(&rows, q).remove(0);
    for query in [" frfx ", "willow", "3000", " :3000 ", "456", ":456"] {
        assert_eq!(first(query).title, "Firefox", "{query}");
    }
    assert_eq!(first("3000").subtitle.as_deref(), Some(":3000, :9229"));
    let helper = first("private");
    assert_eq!(helper.subtitle.as_deref(), Some("/bin/helper"));
    assert!(
        helper
            .accessories
            .iter()
            .any(|a| matches!(a, Accessory::Text(s) if s == "512 KB"))
    );
    assert!(items(&rows, "missing").is_empty());
    assert_eq!(items(&rows, " ").len(), 3);
}

#[test]
fn finds_own_listening_port() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let rows = scan(0).unwrap();
    let row = rows.iter().find(|r| r.pid == std::process::id()).unwrap();
    assert!(row.ports.contains(&port));
}

struct Sleeper(Child);
impl Sleeper {
    fn new() -> Self {
        Self(Command::new("sleep").arg("30").spawn().unwrap())
    }
}
impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn refuses_reused_pid() {
    let mut child = Sleeper::new();
    let mut row = scan(std::process::id())
        .unwrap()
        .into_iter()
        .find(|r| r.pid == child.0.id())
        .unwrap();
    row.start += 1;
    assert!(row.signal(true).unwrap_err().contains("reused"));
    assert!(child.0.try_wait().unwrap().is_none());
}

#[derive(Default)]
struct Inline {
    messages: Mutex<Vec<String>>,
    delayed: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}
impl Services for Inline {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job();
    }
    fn spawn_after(&self, delay: Duration, job: Box<dyn FnOnce() + Send>) {
        assert_eq!(delay, Duration::from_secs(1));
        assert!(self.delayed.lock().unwrap().replace(job).is_none());
    }
    fn wake(&self) {}
    fn emit(&self, _: PluginId, effects: Vec<Effect>) {
        for effect in effects {
            if let Effect::Hud(message) = effect {
                self.messages.lock().unwrap().push(message);
            }
        }
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

fn confirmation(host: &Host, pid: u32, action: &str) -> (Box<dyn View>, String) {
    let mut view = Processes.open(&CommandId("kill"), host.clone()).unwrap();
    let Screen::List { sections } = view.screen() else {
        panic!()
    };
    assert_eq!(sections[0].title.as_deref(), Some("Loading…"));
    view.set_query(&pid.to_string());
    assert!(view.poll());
    let Screen::List { sections } = view.screen() else {
        panic!()
    };
    assert_eq!(sections[0].title, None);
    let prefix = format!("{pid}:");
    let item = sections[0]
        .items
        .iter()
        .find(|item| item.key.as_str().starts_with(&prefix))
        .unwrap();
    let label = format!("{} ({pid})", item.title);
    let selected = item.actions.iter().find(|a| a.title == action).unwrap();
    let Run::Plugin(payload) = selected.run.clone() else {
        panic!()
    };
    let Outcome::Push(confirm) = view.perform(payload, host) else {
        panic!("expected confirmation")
    };
    assert_eq!(confirm.title(), action);
    let Screen::Form(form) = confirm.screen() else {
        panic!()
    };
    assert!(form.fields.is_empty());
    let verb = if action == "Terminate Process" {
        "Terminate"
    } else {
        "Force Kill"
    };
    assert_eq!(form.submit_title, format!("{verb} {label}"));
    (confirm, label)
}

#[test]
fn leaving_confirmation_sends_no_signal() {
    let mut child = Sleeper::new();
    let pid = child.0.id();
    let services = Arc::new(Inline::default());
    let registry = Registry::new(vec![Arc::new(Processes)], services.clone()).unwrap();
    let host = registry.host(PluginId("processes"));
    for action in ["Terminate Process", "Force Kill"] {
        let (confirm, _) = confirmation(&host, pid, action);
        assert!(child.0.try_wait().unwrap().is_none());
        drop(confirm);
        assert!(services.delayed.lock().unwrap().is_none());
        assert!(services.messages.lock().unwrap().is_empty());
        assert!(child.0.try_wait().unwrap().is_none());
    }
}

fn stop(action: &str, signal: i32, message: &str) {
    let mut child = Sleeper::new();
    let pid = child.0.id();
    let services = Arc::new(Inline::default());
    let registry = Registry::new(vec![Arc::new(Processes)], services.clone()).unwrap();
    let host = registry.host(PluginId("processes"));
    let (mut confirm, label) = confirmation(&host, pid, action);
    let expected = format!("{message}{label}");
    assert!(
        matches!(confirm.submit(&host), Outcome::Done(effects) if matches!(effects.as_slice(), [Effect::Close]))
    );
    drop(confirm);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert_eq!(status.signal(), Some(signal));
            break;
        }
        assert!(Instant::now() < deadline, "child did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(services.messages.lock().unwrap().is_empty());
    let check = services.delayed.lock().unwrap().take().unwrap();
    check();
    assert_eq!(*services.messages.lock().unwrap(), [expected]);
}

#[test]
fn terminate_process() {
    stop("Terminate Process", libc::SIGTERM, "Terminated ");
}
#[test]
fn force_kill() {
    stop("Force Kill", libc::SIGKILL, "Killed ");
}
