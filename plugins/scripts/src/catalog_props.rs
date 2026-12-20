use super::*;
use sigil_core::{PluginId, Query, Registry, Run, Screen, Services, View};
use std::os::unix::fs::{PermissionsExt, symlink};
use tear_pbt::prelude::*;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(super) struct Service {
    pub effects: Mutex<Vec<Effect>>,
    queue: Mutex<Option<Vec<Job>>>,
}

impl Services for Service {
    fn spawn(&self, job: Job) {
        let mut queue = self.queue.lock().unwrap();
        if let Some(jobs) = queue.as_mut() {
            jobs.push(job);
        } else {
            drop(queue);
            job();
        }
    }
    fn wake(&self) {}
    fn emit(&self, _: PluginId, effects: Vec<Effect>) {
        self.effects.lock().unwrap().extend(effects)
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

#[derive(Default)]
struct Log(Mutex<Vec<(String, Vec<String>)>>);
impl Runner for Log {
    fn run(
        &self,
        script: &Script,
        args: &[String],
        out: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        self.0
            .lock()
            .unwrap()
            .push((script.header.title.clone(), args.to_vec()));
        out(true, b"noise");
        out(false, b"fir");
        out(false, b"st\nsecond");
        Ok(0)
    }
}

pub(super) fn executable(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[derive(Clone, Debug, Copy, PartialEq)]
struct File {
    version: usize,
    kind: &'static str,
}
impl File {
    fn title(self) -> String {
        format!("Tool{}{}", self.version, self.kind)
    }
    fn write(self, path: &Path) {
        let mut text = format!("# @sigil.title {}\n# @sigil.refreshTime 3s\n", self.title());
        if self.kind.starts_with("auto") {
            text.push_str("# @sigil.mode inline\n")
        }
        if self.kind.ends_with("confirm") {
            text.push_str("# @sigil.needsConfirmation true\n")
        }
        if self.kind.contains("arg") {
            text.push_str("# @sigil.argument1 {\"type\":\"text\"}\n")
        }
        executable(path, &text);
    }
}

fn remove(path: &Path) {
    if path.is_dir() {
        fs::remove_dir(path).unwrap()
    } else if path.symlink_metadata().is_ok() {
        fs::remove_file(path).unwrap()
    }
}

fn rejected(out: Outcome) {
    assert!(
        matches!(out,Outcome::Done(e) if matches!(e.as_slice(),[Effect::Hud(s)] if s=="Script changed — run it again")),
        "reject stale action"
    );
}

#[tear_pbt::test]
fn catalog_history() {
    let op = gens::constant_from([
        "write",
        "write",
        "edit",
        "link",
        "unlink",
        "directory",
        "chmod",
        "invalid",
        "scan",
        "scan",
        "boundary",
        "tick",
        "enter",
        "submit",
        "drain",
    ]);
    let kind = gens::constant_from([
        "plain",
        "confirm",
        "argconfirm",
        "auto",
        "autoarg",
        "autoconfirm",
    ]);
    let cases = (kind.clone(), gens::vec(gens::tuple((op, kind)), 1..=20));
    property(cases, |cx, (initial, ops)| {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("scripts");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("tool");
        let first = File {
            version: 0,
            kind: initial,
        };
        first.write(&path);
        let mut disk = Some(first);
        let mut plugin = Scripts::from_dirs(vec![dir.clone(), dir]);
        let clock = inject_clock(&mut plugin);
        let (tx, timers) = mpsc::channel();
        plugin.schedule = Arc::new(move |delay, rx, job| {
            assert_eq!(delay, Duration::from_secs(10));
            tx.send((rx, job)).unwrap();
        });
        let state = plugin.state.clone();
        let calls = Arc::new(Log::default());
        plugin.runner = calls.clone();
        let service = Arc::new(Service::default());
        let registry = Registry::new(vec![Arc::new(plugin)], service.clone()).unwrap();
        let host = registry.host(PluginId("scripts"));
        let mut form: Option<(File, Box<dyn View>)> = None;
        let mut queued = vec![];
        // Disk, visible selection and active timer can all refer to different revisions.
        // A manual revalidation may publish a new inline item without starting it.
        let mut published: Option<File> = None;
        let mut active = None;
        let mut pending = vec![];
        let mut last = *clock.lock().unwrap();
        for (step, (op, kind)) in std::iter::once(("start", initial))
            .chain(ops)
            .chain([("drain", initial), ("scan", initial), ("tick", initial)])
            .enumerate()
        {
            cx.collect(op);
            if let Some(f) = published {
                cx.collect(f.kind);
            }
            let mut expected = None;
            match op {
                "start" | "scan" | "boundary" => {
                    let mut time = clock.lock().unwrap();
                    if op != "start" {
                        *time += Duration::from_secs(if op == "scan" { 31 } else { 30 })
                    }
                    let due = op == "start" || time.duration_since(last) > Duration::from_secs(30);
                    if due {
                        last = *time
                    }
                    drop(time);
                    let version = registry.catalog_version();
                    if op == "start" {
                        registry.start()
                    } else {
                        registry.dispatch(&Event::PanelShown)
                    }
                    assert_eq!(state.lock().unwrap().last, Some(last), "scan throttle");
                    if !due {
                        assert_eq!(registry.catalog_version(), version);
                    }
                    if due {
                        published = disk;
                        let auto = disk.filter(|f| f.kind == "auto");
                        if auto != active {
                            expected = auto.map(|f| (f, vec![]))
                        }
                        active = auto;
                    }
                }
                "tick" => {
                    if let Some(f) = active {
                        let (rx, job): (mpsc::Receiver<()>, TimerJob) = pending.pop().unwrap();
                        job(rx);
                        if disk == active {
                            expected = Some((f, vec![]))
                        } else {
                            active = None;
                            published = disk
                        }
                    }
                }
                "enter" | "submit" => {
                    if op == "submit" && form.is_none() {
                        continue;
                    }
                    *service.queue.lock().unwrap() = Some(vec![]);
                    let (selected, result) = if op == "enter" {
                        let hits = registry.search_job(Query::new("Tool"), Default::default(), 10)();
                        let Some(hit) = hits.first() else {
                            service.queue.lock().unwrap().take();
                            continue;
                        };
                        let Run::Plugin(payload) = &hit.data.actions.primary().run else {
                            panic!()
                        };
                        (
                            published.unwrap(),
                            registry.perform_with_args(&hit.item,payload.clone(),vec!["a b".into();hit.data.arguments.len()]),
                        )
                    } else {
                        let (f, mut view) = form.take().unwrap();
                        (f, view.submit(&host))
                    };
                    let jobs = service.queue.lock().unwrap().take().unwrap();
                    if Some(selected) != disk {
                        rejected(result);
                        // Rejection queues a catalog refresh. The run log below must stay empty.
                        assert_eq!(jobs.len(),1,"refresh changed script metadata");
                        for refresh in jobs {refresh();}
                        if published != disk {
                            active = None;
                            published = disk
                        }
                    } else {
                        let f = selected;
                        if op == "enter" && f.kind.ends_with("confirm") {
                            let Outcome::Push(view) = result else {
                                panic!("form required")
                            };
                            let Screen::Form(fields) = view.screen() else {
                                panic!("form required")
                            };
                            assert!(fields.fields.is_empty());
                            assert_eq!(fields.submit_title, "Run");
                            assert!(jobs.is_empty());
                            form = Some((f, view));
                        } else {
                            assert!(
                                matches!(result,Outcome::Done(e) if matches!(e.as_slice(),[Effect::Close]))
                            );
                            assert_eq!(jobs.len(), 1);
                            queued.push((f, jobs.into_iter().next().unwrap()));
                        }
                    }
                }
                "drain" => {
                    if let Some((f, job)) = queued.pop() {
                        service.effects.lock().unwrap().clear();
                        job();
                        if Some(f) == disk {
                            expected = Some((
                                f,
                                if f.kind.contains("arg") {
                                    vec!["a b".to_string()]
                                } else {
                                    vec![]
                                },
                            ));
                        } else {
                            assert!(
                                matches!(service.effects.lock().unwrap().as_slice(),[Effect::Hud(s)] if s==CHANGED)
                            );
                            if published != disk {
                                active = None;
                                published = disk
                            }
                        }
                    }
                }
                _ => {
                    let file = File {
                        version: step,
                        kind,
                    };
                    if op != "chmod" && (op != "edit" || !path.is_file()) {
                        remove(&path)
                    }
                    disk = match op {
                        "write" | "edit" => {
                            file.write(&path);
                            Some(file)
                        }
                        "link" => {
                            let target = tmp.path().join(step.to_string());
                            file.write(&target);
                            symlink(target, &path).unwrap();
                            Some(file)
                        }
                        "chmod" => {
                            if path.is_file() {
                                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap()
                            }
                            None
                        }
                        "directory" => {
                            fs::create_dir(&path).unwrap();
                            None
                        }
                        "invalid" => {
                            executable(&path, "# no title");
                            None
                        }
                        "unlink" => None,
                        _ => unreachable!(),
                    }
                }
            }
            let actual = std::mem::take(&mut *calls.0.lock().unwrap());
            assert_eq!(
                actual,
                expected
                    .map(|(f, args)| (f.title(), args))
                    .into_iter()
                    .collect::<Vec<_>>(),
                "authorized runs"
            );
            pending.extend(timers.try_iter());
            pending.retain(|(rx, _)| rx.try_recv() == Err(mpsc::TryRecvError::Empty));
            assert_eq!(pending.len(), usize::from(active.is_some()), "live timers");
            let hits = registry.search_job(Query::new("Tool"), Default::default(), 10)();
            assert_eq!(
                hits.len(),
                usize::from(published.is_some()),
                "catalog membership"
            );
            if let Some(f) = published {
                assert_eq!(hits[0].data.title, f.title());
                assert_eq!(hits[0].item.key.as_str(), path.to_str().unwrap());
                assert_eq!(hits[0].data.subtitle.as_deref(), active.map(|_| "first"));
            }
        }
    }).slow_case_ms(Some(10_000)).total_generation_timeout_ms(Some(120_000)).check();
}

#[tear_pbt::test]
fn stale_hit_after_rescan() {
    property(
        (
            gens::constant_from(["confirm", "argconfirm", "plain", "arg"]),
            gens::constant_from(["replace", "edit", "remove", "body"]),
        ),
        |cx, (kind, change)| {
            cx.collect(change);
            cx.collect(kind);
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("tool");
            File { version: 0, kind }.write(&path);
            let mut plugin = Scripts::from_dirs(vec![tmp.path().to_owned()]);
            let log = Arc::new(Log::default());
            plugin.runner = log.clone();
            let clock = inject_clock(&mut plugin);
            let registry =
                Registry::new(vec![Arc::new(plugin)], Arc::new(Service::default())).unwrap();
            registry.start();
            let hit = registry.search_job(Query::new("Tool"), Default::default(), 10)()
                .pop()
                .unwrap();
            let Run::Plugin(payload) = &hit.data.actions.primary().run else {
                panic!()
            };
            match change {
                "remove" => remove(&path),
                "replace" => {
                    let next = tmp.path().join("next");
                    File { version: 0, kind }.write(&next);
                    fs::rename(next, &path).unwrap();
                }
                "body" => executable(
                    &path,
                    &(fs::read_to_string(&path).unwrap() + "echo changed\n"),
                ),
                _ => File {
                    version: 1,
                    kind: "plain",
                }
                .write(&path),
            }
            *clock.lock().unwrap() += Duration::from_secs(31);
            registry.dispatch(&Event::PanelShown);
            let outcome = registry.perform(&hit.item, payload.clone());
            assert!(
                log.0.lock().unwrap().is_empty(),
                "stale selection ran replacement"
            );
            rejected(outcome);
        },
    )
    .check();
}

#[tear_pbt::test]
fn unchanged_rescan() {
    for count in [0usize, 3] {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..count {
            File {
                version: i,
                kind: "plain",
            }
            .write(&tmp.path().join(i.to_string()));
        }
        let mut plugin = Scripts::from_dirs(vec![tmp.path().into()]);
        let clock = inject_clock(&mut plugin);
        let registry = Registry::new(vec![Arc::new(plugin)], Arc::new(Service::default())).unwrap();
        registry.start();
        let version = registry.catalog_version();
        *clock.lock().unwrap() += Duration::from_secs(31);
        registry.dispatch(&Event::PanelShown);
        assert_eq!(
            registry.catalog_version(),
            version,
            "unchanged scan published for {count} scripts"
        );
    }
}

fn inject_clock(plugin: &mut Scripts) -> Arc<Mutex<Instant>> {
    let clock = Arc::new(Mutex::new(Instant::now()));
    let now = clock.clone();
    plugin.now = Arc::new(move || *now.lock().unwrap());
    clock
}

#[tear_pbt::test]
fn independent_inline_timers() {
    property((gens::u8_range(0..=20), gens::bool()), |cx, (seconds, edited)| {
        cx.collect(if seconds < 10 { "clamped" } else { "unclamped" });
        cx.collect(if edited { "edited" } else { "removed" });
        let tmp = tempfile::tempdir().unwrap();
        let tool = tmp.path().join("a");
        let write = |title: &str| {
            executable(
                &tool,
                &format!(
                    "# @sigil.title {title}\n# @sigil.mode inline\n# @sigil.refreshTime {seconds}s"
                ),
            )
        };
        write("ToolA");
        executable(
            &tmp.path().join("b"),
            "# @sigil.title ToolB\n# @sigil.mode inline\n# @sigil.refreshTime 1m",
        );
        let mut plugin = Scripts::from_dirs(vec![tmp.path().into()]);
        let clock = inject_clock(&mut plugin);
        let (tx, timers) = mpsc::channel();
        plugin.schedule = Arc::new(move |delay, rx, job| tx.send((delay.as_secs(), rx, job)).unwrap());
        let log = Arc::new(Log::default());
        plugin.runner = log.clone();
        let registry = Registry::new(vec![Arc::new(plugin)], Arc::new(Service::default())).unwrap();
        registry.start();
        let mut live = timers.try_iter().collect::<Vec<_>>();
        live.sort_by_key(|t| t.0);
        let delay = u64::from(seconds.max(10));
        assert_eq!(live.iter().map(|t| t.0).collect::<Vec<_>>(), [delay, 60]);
        assert_eq!(log.0.lock().unwrap().len(), 2);
        if edited {
            write("ToolC")
        } else {
            remove(&tool)
        }
        for _ in 0..2 {
            *clock.lock().unwrap() += Duration::from_secs(31);
            registry.dispatch(&Event::PanelShown);
        }
        assert_eq!(live[0].1.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        let mut titles = registry.search_job(Query::new("Tool"), Default::default(), 10)()
            .into_iter()
            .map(|hit| {
                assert_eq!(hit.data.subtitle.as_deref(), Some("first"));
                hit.data.title.clone()
            })
            .collect::<Vec<_>>();
        titles.sort();
        assert_eq!(
            titles,
            if edited {
                vec!["ToolB", "ToolC"]
            } else {
                vec!["ToolB"]
            }
        );
        log.0.lock().unwrap().clear();
        let (_, rx, job) = live.pop().unwrap();
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        job(rx);
        assert_eq!(*log.0.lock().unwrap(), [("ToolB".to_string(), vec![])]);
        let delays = timers
            .try_iter()
            .map(|(d, rx, _)| {
                assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
                d
            })
            .collect::<Vec<_>>();
        assert_eq!(delays, if edited { vec![delay, 60] } else { vec![60] });
    }).check();
}
#[tear_pbt::test]
fn confirmation_submission() {
    let cases = (
        gens::constant_from(["confirm", "argconfirm", "autoconfirm"]),
        gens::constant_from(["unchanged", "edit", "remove", "queued edit"]),
        gens::string_of(gens::char(), 0..=16),
    );
    property(cases, |cx, (kind, change, value)| {
        cx.collect(kind);
        cx.collect(change);
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("tool");
        let file = File { version: 0, kind };
        file.write(&path);
        let mut plugin = Scripts::from_dirs(vec![tmp.path().into()]);
        plugin.schedule = Arc::new(|_, _, _| panic!("form must not auto-run"));
        let log = Arc::new(Log::default());
        plugin.runner = log.clone();
        let service = Arc::new(Service::default());
        let registry = Registry::new(vec![Arc::new(plugin)], service.clone()).unwrap();
        registry.start();
        let host = registry.host(PluginId("scripts"));
        let hit = registry.search_job(Query::new("Tool"), Default::default(), 10)()
            .pop()
            .unwrap();
        let Run::Plugin(payload) = &hit.data.actions.primary().run else {
            panic!("run action")
        };
        let args = vec![format!(" {value} '$ "); usize::from(kind.contains("arg"))];
        let Outcome::Push(mut form) =
            registry.perform_with_args(&hit.item, payload.clone(), args.clone())
        else {
            panic!("form required")
        };
        let Screen::Form(fields) = form.screen() else {
            panic!("form required")
        };
        assert_eq!(fields.submit_title, "Run");
        assert!(fields.fields.is_empty());
        assert!(log.0.lock().unwrap().is_empty());
        let edit = || File { version: 1, kind }.write(&path);
        match change {
            "edit" => edit(),
            "remove" => remove(&path),
            _ => {}
        }
        *service.queue.lock().unwrap() = Some(vec![]);
        let result = form.submit(&host);
        let jobs = service.queue.lock().unwrap().take().unwrap();
        if matches!(change, "edit" | "remove") {
            rejected(result);
            assert_eq!(jobs.len(), 1, "refresh changed script metadata");
            for refresh in jobs {
                refresh();
            }
        } else {
            assert!(matches!(result,Outcome::Done(e) if matches!(e.as_slice(),[Effect::Close])));
            assert_eq!(jobs.len(), 1);
            if change == "queued edit" {
                edit()
            }
            for job in jobs {
                job()
            }
            if change == "queued edit" {
                rejected(Outcome::Done(std::mem::take(
                    &mut *service.effects.lock().unwrap(),
                )));
            }
        }
        let expected = if change == "unchanged" {
            vec![(file.title(), args)]
        } else {
            vec![]
        };
        assert_eq!(*log.0.lock().unwrap(), expected);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn inline_validation() {
    let cases = (gens::alphanumeric().max_len(8), gens::bool(), gens::bool());
    property(cases, |_, (prefix, optional, encode)| {
        let tmp = tempfile::tempdir().unwrap();
        executable(
            &tmp.path().join("tool"),
            &format!(
                r#"# @sigil.title Tool
# @sigil.argument1 {{"type":"text","percentEncoded":{encode}}}
# @sigil.argument2 {{"type":"dropdown","optional":{optional},"data":[{{"title":"Option","value":"a b"}}]}}
# @sigil.argument3 {{"type":"password","optional":true}}"#
            ),
        );
        let mut plugin = Scripts::from_dirs(vec![tmp.path().into()]);
        let log = Arc::new(Log::default());
        plugin.runner = log.clone();
        let registry = Registry::new(vec![Arc::new(plugin)], Arc::new(Service::default())).unwrap();
        registry.start();
        let hit = registry.search_job(Query::new("Tool"), Default::default(), 10)()
            .pop()
            .unwrap();
        let Run::Plugin(payload) = &hit.data.actions.primary().run else {
            panic!()
        };
        let run = |args: Vec<&str>| {
            registry.perform_with_args(
                &hit.item,
                payload.clone(),
                args.into_iter().map(String::from).collect(),
            )
        };
        let invalid = |out| {
            assert!(
                matches!(out,Outcome::Done(e) if matches!(e.as_slice(),[Effect::Hud(s)] if s=="Invalid script arguments"))
            )
        };
        invalid(registry.perform(&hit.item, payload.clone()));
        invalid(run(vec!["x", "a b"]));
        invalid(run(vec!["x", "a b", "", "extra"]));
        invalid(run(vec!["", "a b", ""]));
        invalid(run(vec!["x", "Option", ""]));
        if !optional {
            invalid(run(vec!["x", "", ""]));
        }
        assert!(log.0.lock().unwrap().is_empty());
        let choice = if optional { "" } else { "a b" };
        let value = format!("{prefix} /");
        assert!(
            matches!(run(vec![&value,choice,""]),Outcome::Done(e) if matches!(e.as_slice(),[Effect::Close]))
        );
        let expected = if encode {
            format!("{prefix}%20%2F")
        } else {
            value
        };
        assert_eq!(
            *log.0.lock().unwrap(),
            vec![("Tool".into(), vec![expected, choice.into(), "".into()])]
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
