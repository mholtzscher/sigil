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
    .check();
    eprintln!("{} {:?}", report.runs, report.statistics);
}
#[tear_pbt::test]
fn pending_edit_during_reload() {
    property(gens::vec(gens::bool(), 1..=4), |cx, steps| {
        cx.collect(if steps[0] { "second" } else { "first" });
        history(steps, true);
    })
    .check();
}
