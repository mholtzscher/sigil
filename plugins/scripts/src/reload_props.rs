use super::catalog_props::{Service, executable};
use super::*;
use sigil_core::{Query, Registry};
use tear_pbt::prelude::*;

type Hook = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Auto {
    calls: Mutex<Vec<String>>,
    replace: Mutex<Option<Hook>>,
    timers: Mutex<Vec<(mpsc::Receiver<()>, TimerJob)>>,
}
impl Runner for Auto {
    fn run(&self, _: &Script, _: &[String], _: &mut dyn FnMut(bool, &[u8])) -> Result<i32, String> {
        unreachable!()
    }
    fn run_inline(
        &self,
        s: &Script,
        cancelled: &dyn Fn() -> bool,
        out: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        assert!(!cancelled(), "only live jobs start");
        self.calls.lock().unwrap().push(s.header.title.clone());
        let hook = self.replace.lock().unwrap().take();
        if let Some(reload) = hook {
            reload();
            assert!(cancelled(), "running job cancelled during replacement");
            return Err("cancelled".into());
        }
        out(false, b"ok\n");
        Ok(0)
    }
}

#[tear_pbt::test]
fn automatic_scripts_follow_folders() {
    let report = property(
        gens::vec(
            gens::constant_from(["tick", "running", "idle", "same", "remove"]),
            1..=9,
        ),
        |cx, steps| {
            for &op in &steps {
                cx.collect(op);
            }
            exercise(steps);
        },
    )
    .check();
    eprintln!("{} {:?}", report.runs, report.statistics);
}
fn exercise(steps: Vec<&str>) {
    let tmp = tempfile::tempdir().unwrap();
    let auto = Arc::new(Auto::default());
    for i in 0..2 {
        let dir = tmp.path().join(i.to_string());
        fs::create_dir(&dir).unwrap();
        executable(
            &dir.join("test"),
            &format!("# @sigil.title Tool{i}\n# @sigil.mode inline\n# @sigil.refreshTime 10s\n"),
        );
    }
    let build = |index: usize| {
        let mut p = Scripts::new(Settings {
            extra_dirs: vec![tmp.path().join(index.to_string())],
        });
        // Exclude the developer's platform script directory.
        p.dirs.retain(|d| d.starts_with(tmp.path()));
        p.runner = auto.clone();
        let weak = Arc::downgrade(&auto);
        p.schedule = Arc::new(move |delay, rx, job| {
            assert_eq!(delay, Duration::from_secs(10));
            weak.upgrade()
                .unwrap()
                .timers
                .lock()
                .unwrap()
                .push((rx, job));
        });
        Arc::new(p)
    };
    let mut index = 0;
    let mut current = build(index);
    let r = Arc::new(Registry::new(vec![current.clone()], Arc::new(Service::default())).unwrap());
    r.start();
    for op in steps {
        let old = index;
        index = match op {
            "remove" => 2,
            "same" | "tick" if old != 2 => old,
            _ => usize::from(old == 0),
        };
        let tick = old != 2 && matches!(op, "tick" | "running");
        let replacing = op != "tick" || old == 2;
        let next = build(index);
        auto.calls.lock().unwrap().clear();
        if tick {
            if replacing {
                let registry = r.clone();
                let plugin = next.clone();
                *auto.replace.lock().unwrap() =
                    Some(Box::new(move || registry.replace(plugin).unwrap()));
            }
            let (rx, job) = auto.timers.lock().unwrap().pop().expect("active timer");
            job(rx);
        } else {
            r.replace(next.clone()).unwrap();
        }
        if replacing {
            // Keep the retired instance alive so Drop cannot hide a missing stop.
            let timers = std::mem::take(&mut *auto.timers.lock().unwrap());
            for (rx, job) in timers {
                if matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
                    job(rx)
                } else {
                    auto.timers.lock().unwrap().push((rx, job))
                }
            }
            current = next;
        }
        let mut expected = Vec::new();
        if tick {
            expected.push(format!("Tool{old}"))
        }
        if replacing && index != 2 {
            expected.push(format!("Tool{index}"))
        }
        assert_eq!(
            *auto.calls.lock().unwrap(),
            expected,
            "exactly one run per tick or startup"
        );
        let rows = r.search_job(Query::new("Tool"), Default::default(), 10)();
        assert_eq!(rows.len(), usize::from(index != 2), "folder catalog");
        assert_eq!(
            auto.timers.lock().unwrap().len(),
            rows.len(),
            "one timer per active script"
        );
        if index != 2 {
            assert_eq!(rows[0].data.title, format!("Tool{index}"));
            assert_eq!(rows[0].data.subtitle.as_deref(), Some("ok"))
        }
    }
    drop(current);
    auto.timers.lock().unwrap().clear();
}
