use super::config_props::{ID, hits, run};
use super::*;
use tear_pbt::prelude::*;

type Job = Box<dyn FnOnce() + Send>;
struct Queue(PathBuf, Mutex<Vec<Job>>);
impl Services for Queue {
    fn spawn(&self, job: Job) {
        self.1.lock().unwrap().push(job)
    }
    fn data_dir(&self) -> PathBuf {
        self.0.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn emit(&self, _: PluginId, _: Vec<Effect>) {}
    fn wake(&self) {}
}
fn history(steps: Vec<bool>, race: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path,"[plugins.quicklinks]\nlinks=[{name='Link0',url='https://x.test'}, {name='LinkOther',url='https://y.test'}]\n").unwrap();
    let read = || {
        let doc = fs::read_to_string(&path)
            .unwrap()
            .parse::<toml_edit::DocumentMut>()
            .unwrap();
        doc["plugins"]["quicklinks"]["links"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| LinkSpec {
                name: v
                    .as_inline_table()
                    .unwrap()
                    .get("name")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .into(),
                url: v
                    .as_inline_table()
                    .unwrap()
                    .get("url")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .into(),
                keyword: None,
                icon: None,
            })
            .collect::<Vec<_>>()
    };
    let build = || {
        Arc::new(Quicklinks::new(
            Settings { links: read() },
            Some(path.clone()),
        ))
    };
    let service = Arc::new(Queue(dir.path().into(), Mutex::default()));
    let r = Registry::new(vec![build()], service.clone()).unwrap();
    r.start();
    let catalog = || {
        let mut rows = hits(&r, "Link")
            .into_iter()
            .filter(|h| h.item.key.as_str().starts_with("config:"))
            .collect::<Vec<_>>();
        rows.sort_by_key(|h| h.item.key.as_str().to_owned());
        rows
    };
    for (n, second) in steps.into_iter().enumerate() {
        let i = usize::from(second);
        let mut expected = read().into_iter().map(|l| l.name).collect::<Vec<_>>();
        expected[i] = format!("LinkNew{n}");
        let Outcome::Push(mut form) = run(&r, &catalog()[i], "Edit") else {
            panic!("edit form")
        };
        form.set_field("name", expected[i].clone());
        form.submit(&r.host(ID));
        if race {
            r.replace(build()).unwrap();
        }
        let job = service.1.lock().unwrap().pop().expect("save queued");
        job();
        assert_eq!(
            read().into_iter().map(|l| l.name).collect::<Vec<_>>(),
            expected,
            "preserve both edits"
        );
        if !race {
            r.replace(build()).unwrap();
        }
        assert_eq!(
            catalog()
                .into_iter()
                .map(|h| h.data.title.clone())
                .collect::<Vec<_>>(),
            expected,
            "live catalog matches committed file"
        );
    }
}
#[tear_pbt::test]
fn committed_edits_survive_reload() {
    let report = property(gens::vec(gens::bool(), 1..=5), |cx, steps| {
        cx.collect(if steps.windows(2).any(|w| w[0] != w[1]) {
            "both links"
        } else {
            "same link"
        });
        history(steps, false);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
    eprintln!("{} {:?}", report.runs, report.statistics);
}
#[tear_pbt::test]
fn pending_edit_during_reload() {
    property(gens::vec(gens::bool(), 1..=4), |cx, steps| {
        cx.collect(if steps[0] { "second" } else { "first" });
        history(steps, true);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
}

use std::sync::mpsc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Attempt,
    Editing,
}

pub(super) struct EditGate {
    events: mpsc::Sender<Event>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl EditGate {
    pub(super) fn signal(&self, event: Event) {
        self.events.send(event).unwrap();
    }

    pub(super) fn pause(&self) {
        self.signal(Event::Editing);
        self.release
            .lock()
            .unwrap()
            .recv_timeout(WAIT)
            .expect("release edit");
    }
}

#[test]
fn replacement_waits_for_running_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(
        &path,
        "[plugins.quicklinks]\nlinks=[{name='LinkOld',url='https://x.test'}]\n",
    )
    .unwrap();
    let build = || {
        Arc::new(Quicklinks::new(
            Settings {
                links: config::read(&path).unwrap(),
            },
            Some(path.clone()),
        ))
    };
    let original = build();
    let replacement = build();
    let service = Arc::new(Queue(dir.path().into(), Mutex::default()));
    let registry = Registry::new(vec![original.clone()], service.clone()).unwrap();
    registry.start();
    let Outcome::Push(mut form) = run(&registry, &hits(&registry, "LinkOld")[0], "Edit") else {
        panic!("edit form")
    };
    form.set_field("name", "LinkNew".into());
    form.submit(&registry.host(ID));

    let job = service.1.lock().unwrap().pop().expect("save queued");
    let pending = original.catalog.lock().unwrap().pending.clone().unwrap();
    let (events, observed) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    assert!(
        pending
            .gate
            .set(EditGate {
                events,
                release: Mutex::new(resume)
            })
            .is_ok()
    );

    std::thread::scope(|scope| {
        let worker = scope.spawn(job);
        assert_eq!(observed.recv_timeout(WAIT).unwrap(), Event::Attempt);
        assert_eq!(observed.recv_timeout(WAIT).unwrap(), Event::Editing);
        let reload = scope.spawn(|| registry.replace(replacement).unwrap());
        // The worker owns the OnceLock initializer. stop() has reached the same commit.
        assert_eq!(observed.recv_timeout(WAIT).unwrap(), Event::Attempt);
        assert!(!reload.is_finished());
        release.send(()).unwrap();
        worker.join().unwrap();
        reload.join().unwrap();
    });
    assert!(observed.try_recv().is_err(), "only one edit executed");
    assert_eq!(config::read(&path).unwrap()[0].name, "LinkNew");
    assert_eq!(hits(&registry, "LinkNew")[0].data.title, "LinkNew");
    assert!(hits(&registry, "LinkOld").is_empty());
}
