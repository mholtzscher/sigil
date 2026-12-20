//! Race registry calls in parallel rounds, retaining old hosts and releasing queued jobs in generated order.
use serde::{Deserialize, Serialize};
use sigil_core::*;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use tear_host::{
    Choice, Failure, HostCtx, Hosts, Test, TestInfo, World, expect_eq, parallel_round,
};

const ID: PluginId = PluginId("source");
type Job<T> = Box<dyn FnOnce() -> T + Send>;
// Stable slots let two workers race to take the same job.
type Queue<T> = Mutex<Vec<Option<Job<T>>>>;

#[derive(Default)]
struct Log {
    jobs: Queue<()>,
    retired: AtomicUsize,
    effects: Mutex<Vec<(usize, String)>>,
}
impl Services for Log {
    fn spawn(&self, j: Job<()>) {
        self.jobs.lock().unwrap().push(Some(j))
    }
    fn spawn_after(&self, _: Duration, j: Job<()>) {
        self.spawn(j)
    }
    fn wake(&self) {}
    fn emit(&self, _: PluginId, e: Vec<Effect>) {
        for effect in e {
            if let Effect::Hud(tag) = effect {
                self.effects
                    .lock()
                    .unwrap()
                    .push((self.retired.load(SeqCst), tag));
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
fn publish(h: &Host, n: usize) {
    h.publish(vec![Item::new(
        "row",
        format!("row{n}"),
        Action::new("go", Effect::Close),
    )]);
}

struct Source {
    hosts: Arc<Mutex<Vec<Host>>>,
    log: Arc<Log>,
    number: OnceLock<usize>,
}
impl Source {
    fn new(hosts: &Arc<Mutex<Vec<Host>>>, log: &Arc<Log>) -> Arc<Self> {
        Arc::new(Self {
            hosts: hosts.clone(),
            log: log.clone(),
            number: OnceLock::new(),
        })
    }
}
struct Panel(String);
impl View for Panel {
    fn title(&self) -> &str {
        &self.0
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List { sections: &[] }
    }
}
impl Plugin for Source {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Source")
            .command(Command::view("show", "Show"))
            .subscribe(Topic::PanelShown)
    }
    fn start(&self, h: Host) {
        // Registry serializes starts even when two replacements race.
        let mut hosts = self.hosts.lock().unwrap();
        let n = *self.number.get_or_init(|| hosts.len());
        publish(&h, n);
        hosts.push(h);
    }
    fn stop(&self) {
        self.log.retired.fetch_add(1, SeqCst);
    }
    fn suggest(&self, _: &Query) -> Vec<Item> {
        vec![Item::new(
            "suggest",
            format!("row{}", self.number.get().unwrap()),
            Action::new("go", Effect::Close),
        )]
    }
    fn open(&self, _: &CommandId, _: Host) -> Option<Box<dyn View>> {
        Some(Box::new(Panel(self.number.get().unwrap().to_string())))
    }
    fn on_event(&self, _: &Event, h: &Host) {
        h.emit(vec![Effect::Hud(self.number.get().unwrap().to_string())]);
    }
}

// Serialize UI operations with their observations. Workers still race the UI.
struct Ui {
    latest: Latest<usize>,
    completed: usize,
    expected: Option<usize>,
}
pub struct App {
    registry: Registry,
    replacements_started: AtomicUsize,
    hosts: Arc<Mutex<Vec<Host>>>,
    log: Arc<Log>,
    searches: Queue<Vec<Hit>>,
    ui: Mutex<Ui>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Step {
    Replace,
    Publish(usize),
    Emit(usize),
    Dispatch,
    Open,
    StartSearch,
    RunSearch(usize),
    RunJob(usize),
    Request,
    Cancel,
    Take,
}

impl App {
    fn search(&self) -> Job<Vec<Hit>> {
        Box::new(
            self.registry
                .search_job(Query::new("row"), Default::default(), 8),
        )
    }
    fn run(&self, step: Step) -> Result<(), Failure> {
        use Step::*;
        match step {
            Replace => {
                self.replacements_started.fetch_add(1, SeqCst);
                self.registry
                    .replace(Source::new(&self.hosts, &self.log))
                    .map_err(|e| Failure::assert("replace", e))?;
            }
            Publish(n) | Emit(n) => {
                let host = self.hosts.lock().unwrap()[n].clone();
                if matches!(step, Publish(_)) {
                    publish(&host, n);
                } else {
                    host.emit(vec![Effect::Hud(n.to_string())]);
                }
            }
            Dispatch => self.registry.dispatch(&Event::PanelShown),
            Open => {
                let generation = || self.registry.replacement_generation(ID).unwrap();
                let before = generation();
                // A replacement started but not completed before Open may retire the view even during title().
                let overlaps = || self.replacements_started.load(SeqCst) as u64 > before;
                let opened = self.registry.open(&CommandRef {
                    plugin: ID,
                    command: CommandId("show"),
                });
                let after = generation();
                match opened.outcome {
                    Outcome::Push(view) => {
                        let n = opened
                            .generation
                            .filter(|n| (before..=after).contains(n))
                            .ok_or_else(|| {
                                Failure::assert(
                                    "open-generation",
                                    format!("{:?} outside {before}..={after}", opened.generation),
                                )
                            })?;
                        // A bound view loses its title on retirement.
                        let title = view.title();
                        if !title.is_empty() || !overlaps() {
                            expect_eq!("open-instance", title, n.to_string());
                        }
                    }
                    Outcome::Done(effects) => {
                        if !overlaps() {
                            return Err(Failure::assert(
                                "open-ready",
                                "expected a view outside replacement",
                            ));
                        }
                        if !matches!(effects.as_slice(),[Effect::Hud(s)] if s=="Applying settings — try again")
                        {
                            return Err(Failure::assert("open-retry", format!("{effects:?}")));
                        }
                    }
                }
            }
            StartSearch => self.searches.lock().unwrap().push(Some(self.search())),
            RunSearch(i) => {
                let job = self.searches.lock().unwrap()[i].take();
                if let Some(job) = job {
                    let retired = self.log.retired.load(SeqCst);
                    for hit in job() {
                        if hit
                            .data
                            .title
                            .strip_prefix("row")
                            .and_then(|s| s.parse::<usize>().ok())
                            .is_some_and(|n| n < retired)
                        {
                            return Err(Failure::assert("search-live", hit.data.title.clone()));
                        }
                    }
                }
            }
            RunJob(i) => {
                let job = self.log.jobs.lock().unwrap()[i].take();
                if let Some(job) = job {
                    job();
                    let mut ui = self.ui.lock().unwrap();
                    ui.completed = ui.completed.max(i + 1);
                }
            }
            Request => {
                let mut ui = self.ui.lock().unwrap();
                // Only Latest enqueues jobs; slots are never removed or reused.
                let id = self.log.jobs.lock().unwrap().len() + 1;
                ui.expected = Some(id);
                ui.latest.request(move || id);
            }
            Cancel => {
                let mut ui = self.ui.lock().unwrap();
                ui.latest.cancel();
                ui.expected = None;
            }
            Take => {
                let mut ui = self.ui.lock().unwrap();
                let result = ui.latest.take();
                if ui.expected.is_some_and(|id| id <= ui.completed) {
                    expect_eq!("latest-delivered", result, ui.expected);
                }
                if let Some(id) = result {
                    expect_eq!("latest-once", Some(id), ui.expected.take());
                }
            }
        }
        Ok(())
    }
}
pub struct RegistryTest;
impl tear_host::Host for RegistryTest {
    type App = App;
    type Action = Step;
    type Reply = ();
    type Snap = u64;
    fn open(&self, _: &HostCtx) -> Result<App, Failure> {
        let log = Arc::new(Log::default());
        let hosts = Arc::new(Mutex::new(Vec::new()));
        let registry = Registry::new(vec![Source::new(&hosts, &log)], log.clone()).unwrap();
        registry.start();
        // Keep the UI worker alive across source replacements.
        let latest = registry.host(PluginId("ui")).latest();
        Ok(App {
            registry,
            replacements_started: AtomicUsize::new(0),
            hosts,
            log,
            searches: Mutex::default(),
            ui: Mutex::new(Ui {
                latest,
                completed: 0,
                expected: None,
            }),
        })
    }
    fn act(&self, app: &mut App, step: Step, _: &HostCtx) -> Result<(), Failure> {
        app.run(step)
    }
    fn round(&self, app: &mut App, steps: Vec<Step>, _: &HostCtx) -> Result<Vec<()>, Failure> {
        parallel_round(app, steps, App::run)
    }
    fn observe(&self, app: &App, _: &HostCtx) -> Option<u64> {
        app.registry.replacement_generation(ID)
    }
}
#[derive(Default, Serialize)]
pub struct State {
    replacements: u64,
    version: u64,
}
impl Test for RegistryTest {
    type State = State;
    type Action = Step;
    fn info(&self) -> TestInfo {
        TestInfo {
            id: "registry".into(),
            description: None,
            max_steps: Some(16),
            bug: None,
            services: None,
            hosts: self.hosts().names(),
            concurrency: Some(2),
            allow_pending: None,
            processes: None,
            cover: None,
        }
    }
    fn hosts(&self) -> Hosts {
        Hosts::new().host("registry", Self)
    }
    fn state(&self) -> State {
        State::default()
    }
    fn choices(&self, w: &World<'_, State>) -> Vec<Choice<Step>> {
        use Step::*;
        let app = w.app::<App>("registry");
        let current = app.hosts.lock().unwrap().len() - 1;
        let mut steps = vec![
            Replace,
            Replace,
            Publish(current),
            Emit(current),
            Dispatch,
            Open,
            StartSearch,
            Request,
            Request,
            Cancel,
            Take,
        ];
        if current > 0 {
            steps.extend([Publish(current - 1), Emit(current - 1)]);
        }
        for (i, job) in app.searches.lock().unwrap().iter().enumerate() {
            if job.is_some() {
                steps.push(RunSearch(i));
            }
        }
        for (i, job) in app.log.jobs.lock().unwrap().iter().enumerate() {
            if job.is_some() {
                steps.push(RunJob(i));
            }
        }
        steps.into_iter().map(Choice::exact).collect()
    }
    fn act(&self, w: &mut World<'_, State>, step: Step) -> Result<(), Failure> {
        w.state.version = w.app::<App>("registry").registry.catalog_version();
        w.state.replacements += u64::from(matches!(step, Step::Replace));
        w.send("registry", step);
        Ok(())
    }
    fn check(&self, w: &World<'_, State>) -> Result<(), Failure> {
        let app = w.app::<App>("registry");
        expect_eq!(
            "replacement-generation",
            w.snapshot("registry").and_then(serde_json::Value::as_u64),
            Some(w.state.replacements)
        );
        let version = app.registry.catalog_version();
        if version < w.state.version {
            return Err(Failure::assert(
                "catalog-monotone",
                format!("{version} < {}", w.state.version),
            ));
        }
        let current = app.hosts.lock().unwrap().len() - 1;
        let mut titles: Vec<_> = app.search()()
            .into_iter()
            .map(|h| (h.item.key.as_str().to_owned(), h.data.title.clone()))
            .collect();
        titles.sort();
        expect_eq!(
            "catalog-current",
            titles,
            vec![
                ("row", format!("row{current}")),
                ("suggest", format!("row{current}"))
            ]
        );
        for (retired, tag) in app.log.effects.lock().unwrap().iter() {
            expect_eq!("effect-current", tag, &retired.to_string());
        }
        Ok(())
    }
}
