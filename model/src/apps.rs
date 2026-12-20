//! TEAR_DET=1 lets virtual time advances cross the refresh boundary in Instant::now.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sigil_apps::{AppRoots, Apps};
use sigil_core::{Effect, Event, PluginId, Query, Registry, Services};
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World, expect_eq};
use tempfile::TempDir;

pub struct AppsScanTest;
#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Action {
    PanelShown,
    FinishScan(usize),
    Replace,
    AddApp(char),
    RemoveApp(char),
    Advance(u64),
}

type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Queue(Mutex<Vec<Job>>);
impl Services for Queue {
    fn spawn(&self, j: Job) {
        self.0.lock().unwrap().push(j)
    }
    fn spawn_after(&self, _: Duration, _: Job) {
        unreachable!()
    }
    fn wake(&self) {}
    fn emit(&self, _: PluginId, _: Vec<Effect>) {
        unreachable!()
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

pub struct Trial {
    registry: Registry,
    queue: Arc<Queue>,
    root: TempDir,
    // Replace retires the entire queue. Fresh jobs always append.
    retired: usize,
}
impl Drop for Trial {
    fn drop(&mut self) {
        // Pending jobs retain the host which retains the queue.
        self.queue.0.lock().unwrap().clear();
    }
}

fn plugin(root: &TempDir) -> Arc<Apps> {
    Arc::new(Apps::new(AppRoots::from_dirs(vec![root.path().into()])))
}
fn fixture(root: &TempDir, name: char, add: bool) -> std::io::Result<()> {
    if cfg!(target_os = "macos") {
        let path = root.path().join(format!("App{name}.app"));
        if add {
            fs::create_dir(path)
        } else {
            fs::remove_dir(path)
        }
    } else {
        let path = root.path().join(format!("App{name}.desktop"));
        if add {
            fs::write(
                path,
                format!("[Desktop Entry]\nType=Application\nName=App{name}\nExec=true\n"),
            )
        } else {
            fs::remove_file(path)
        }
    }
}

impl Host for AppsScanTest {
    type App = Trial;
    type Action = Action;
    type Reply = ();
    type Snap = Value;
    fn open(&self, _: &HostCtx) -> Result<Trial, Failure> {
        // Prime the shim for this trial before time can advance during the first scan.
        if std::env::var("TEAR_DET").as_deref() == Ok("1") {
            let _ = std::time::Instant::now();
        }
        let root = tempfile::tempdir_in("/dev/shm")
            .or_else(|_| tempfile::tempdir())
            .unwrap();
        fixture(&root, 'A', true).unwrap();
        let queue = Arc::new(Queue::default());
        let registry = Registry::new(vec![plugin(&root)], queue.clone()).unwrap();
        registry.start();
        Ok(Trial {
            registry,
            queue,
            root,
            retired: 0,
        })
    }
    fn act(&self, app: &mut Trial, a: Action, _: &HostCtx) -> Result<(), Failure> {
        match a {
            Action::PanelShown => {
                app.registry.dispatch(&Event::PanelShown);
            }
            Action::Replace => {
                app.retired = app.queue.0.lock().unwrap().len();
                app.registry.replace(plugin(&app.root)).unwrap();
            }
            Action::FinishScan(i) => {
                let job = app.queue.0.lock().unwrap().remove(i);
                let before = app.registry.catalog_version();
                job();
                let after = app.registry.catalog_version();
                if i < app.retired {
                    app.retired -= 1;
                    expect_eq!("retired-scan-silent", after, before);
                } else {
                    expect_eq!("live-scan-publishes-once", after, before + 1);
                }
            }
            Action::AddApp(n) => fixture(&app.root, n, true).unwrap(),
            Action::RemoveApp(n) => fixture(&app.root, n, false).unwrap(),
            Action::Advance(_) => unreachable!(),
        }
        Ok(())
    }
    fn observe(&self, app: &Trial, _: &HostCtx) -> Option<Value> {
        let hits = app
            .registry
            .search_job(Query::new("App"), Default::default(), 20)();
        let mut catalog: Vec<_> = hits.into_iter().map(|h| h.data.title.clone()).collect();
        catalog.sort();
        let live = app.queue.0.lock().unwrap().len() - app.retired;
        Some(json!({"live":live,"retired":app.retired,"catalog":catalog}))
    }
}

#[derive(Serialize)]
pub struct State {
    files: BTreeSet<char>,
    catalog: Vec<String>,
    finished_ns: Option<u64>,
}

impl Test for AppsScanTest {
    type State = State;
    type Action = Action;
    fn info(&self) -> TestInfo {
        TestInfo {
            id: "apps-scan".into(),
            description: None,
            max_steps: Some(12),
            bug: None,
            services: None,
            hosts: self.hosts().names(),
            concurrency: None,
            allow_pending: None,
            processes: None,
            cover: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("apps", Self)
    }

    fn state(&self) -> State {
        State {
            files: BTreeSet::from(['A']),
            catalog: vec![],
            finished_ns: None,
        }
    }
    fn choices(&self, w: &World<'_, State>) -> Vec<Choice<Action>> {
        let mut choices = vec![
            Choice::exact(Action::PanelShown).weight(4),
            Choice::exact(Action::Replace).weight(2),
        ];
        for n in ['A', 'B', 'C'] {
            choices.push(Choice::exact(if w.state.files.contains(&n) {
                Action::RemoveApp(n)
            } else {
                Action::AddApp(n)
            }));
        }
        for i in 0..w.app::<Trial>("apps").queue.0.lock().unwrap().len() {
            choices.push(Choice::exact(Action::FinishScan(i)).weight(4));
        }
        if std::env::var("TEAR_DET").as_deref() == Ok("1") {
            for seconds in [30, 61] {
                choices.push(Choice::exact(Action::Advance(seconds)).weight(2));
            }
        }
        choices
    }
    fn act(&self, w: &mut World<'_, State>, a: Action) -> Result<(), Failure> {
        match a {
            Action::Advance(s) => {
                w.env.advance(s * 1000);
                return Ok(());
            }
            Action::AddApp(n) => {
                w.state.files.insert(n);
            }
            Action::RemoveApp(n) => {
                w.state.files.remove(&n);
            }
            Action::Replace => {
                w.state.catalog.clear();
                w.state.finished_ns = None;
            }
            Action::FinishScan(i) if i >= w.app::<Trial>("apps").retired => {
                w.state.catalog = w.state.files.iter().map(|n| format!("App{n}")).collect();
                w.state.finished_ns = Some(w.now_ns);
            }
            Action::PanelShown
                if w.state
                    .finished_ns
                    .is_some_and(|at| w.now_ns - at > 60_000_000_000) =>
            {
                w.state.finished_ns = None;
            }
            _ => {}
        }
        w.send("apps", a);
        Ok(())
    }
    fn check(&self, w: &World<'_, State>) -> Result<(), Failure> {
        let snap = &w.snapshots["apps"];
        let live = snap["live"].as_u64().unwrap();
        if w.state.finished_ns.is_some() {
            expect_eq!("no-early-rescan", live, 0);
        } else {
            expect_eq!("scan-requested", live, 1);
        }
        expect_eq!(
            "catalog-at-last-scan",
            snap["catalog"],
            json!(w.state.catalog)
        );
        Ok(())
    }
}
