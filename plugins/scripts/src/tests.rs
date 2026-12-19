use super::*;
use launcher_core::{FieldKind, PluginId, Registry, Run, Screen, Services, View};
use std::sync::atomic::{AtomicU64, Ordering};

#[tear_pbt::test]
fn headers_merge_by_key_and_stop_at_line_64() {
    let text = "  // @launcher.title Local name\n# @raycast.title Losing name\n--@raycast.packageName Tools\n# @raycast.mode inline\n// @launcher.mode fullOutput\n# @launcher.description Some text\n# @raycast.schemaVersion 1\n# @launcher.icon icons/test.png\n# @launcher.currentDirectoryPath work\n-- @raycast.needsConfirmation true";
    let h = header::parse(text).unwrap();
    assert_eq!(h.title, "Local name");
    assert_eq!(h.mode, Mode::Full);
    assert_eq!(h.schema, Some(1));
    assert_eq!(h.package.as_deref(), Some("Tools"));
    assert_eq!(h.description.as_deref(), Some("Some text"));
    assert_eq!(h.icon.as_deref(), Some("icons/test.png"));
    assert_eq!(h.cwd.as_deref(), Some("work"));
    assert!(h.confirm);
    assert!(header::parse("echo '# @launcher.title no'\n# @launcher.title  ").is_err());
    assert!(header::parse(&format!("{}# @launcher.title Last", "\n".repeat(63))).is_ok());
    assert!(header::parse(&format!("{}# @launcher.title Late", "\n".repeat(64))).is_err());
}

fn parse(extra: &str) -> Result<Header, &'static str> {
    header::parse(&format!("# @raycast.title Test\n{extra}"))
}

#[tear_pbt::test]
fn refresh_units_minimum_and_invalid_headers() {
    for (value, seconds) in [
        ("0s", 10),
        ("9s", 10),
        ("11s", 11),
        ("1m", 60),
        ("2h", 7200),
        ("1d", 86400),
    ] {
        assert_eq!(
            parse(&format!("# @launcher.refreshTime {value}"))
                .unwrap()
                .refresh,
            Duration::from_secs(seconds)
        );
    }
    for bad in [
        "refreshTime 2",
        "refreshTime -1m",
        "refreshTime 1ms",
        "refreshTime 18446744073709551615d",
        "mode unknown",
        "needsConfirmation yes",
        "needsConfirmation",
        "schemaVersion x",
        "argument1 {",
        "argument2 {\"type\":\"text\"}",
        "argument1 {\"type\":\"dropdown\"}",
        "argument1 {\"type\":\"unknown\"}",
        "argument1 {\"type\":\"text\",\"optional\":1}",
    ] {
        assert!(parse(&format!("// @launcher.{bad}")).is_err(), "{bad}");
    }
}

#[derive(Default)]
struct FakeHost(
    Mutex<Vec<Effect>>,
    AtomicU64,
    Mutex<Option<mpsc::Sender<Job>>>,
);
type Job = Box<dyn FnOnce() + Send>;
impl Services for FakeHost {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        let deferred = self.2.lock().unwrap().clone();
        if let Some(queue) = deferred {
            queue.send(job).unwrap()
        } else {
            job()
        }
    }
    fn wake(&self) {
        self.1.fetch_add(1, Ordering::Relaxed);
    }
    fn emit(&self, id: PluginId, effects: Vec<Effect>) {
        assert_eq!(id, PluginId("scripts"));
        self.0.lock().unwrap().extend(effects)
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
fn host() -> (Host, Arc<FakeHost>) {
    let services = Arc::new(FakeHost::default());
    (
        Registry::new(vec![], services.clone())
            .unwrap()
            .host(PluginId("scripts")),
        services,
    )
}

struct Fake {
    dir: tempfile::TempDir,
    stdout: &'static str,
    status: Result<i32, String>,
    calls: Mutex<Vec<Vec<String>>>,
}
impl Fake {
    fn new(stdout: &'static str, status: Result<i32, String>) -> Arc<Self> {
        Arc::new(Self {
            dir: tempfile::tempdir().unwrap(),
            stdout,
            status,
            calls: Mutex::default(),
        })
    }
}
impl Runner for Fake {
    fn run(
        &self,
        _: &Script,
        args: &[String],
        output: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        self.calls.lock().unwrap().push(args.to_vec());
        output(false, self.stdout.as_bytes());
        output(true, b"diagnostic");
        self.status.clone()
    }
}
fn manual(runner: Arc<dyn Runner>) -> Manual {
    Manual {
        state: Arc::default(),
        runner,
    }
}
fn run(extra: &str, runner: Arc<Fake>, host: &Host) -> Outcome {
    let path = executable(
        runner.dir.path(),
        "test",
        &format!("# @raycast.title Test\n{extra}"),
    );
    view::open(Arc::new(read_script(path).unwrap()), manual(runner), host)
}
fn pushed(o: Outcome) -> Box<dyn View> {
    let Outcome::Push(v) = o else {
        panic!("expected view")
    };
    v
}

#[cfg(unix)]
fn executable(dir: &Path, name: &str, text: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[cfg(unix)]
#[tear_pbt::test]
fn scan_extra_dirs_and_rescan_only_after_thirty_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let missing = root.join("missing");
    fs::write(root.join("plain"), "# @launcher.title Plain").unwrap();
    executable(root, "no-title", "#!/bin/sh");
    executable(
        root,
        "oversized",
        &format!(
            "# @launcher.title Partial\n# @launcher.mode inline\n{}\n# @launcher.needsConfirmation true",
            " ".repeat(256 * 1024)
        ),
    );
    let path = executable(
        root,
        "tool",
        "# @launcher.title Tool\n# @launcher.icon 🔨\n# @launcher.packageName Tools",
    );
    let settings: Settings =
        serde_json::from_value(serde_json::json!({"extra_dirs":[root,missing]})).unwrap();
    let mut scripts = Scripts::new(settings);
    assert!(scripts.dirs.contains(&root.to_owned()));
    scripts.dirs.retain(|d| d.starts_with(root));
    let at = Instant::now();
    let seconds = Arc::new(AtomicU64::new(0));
    let clock = seconds.clone();
    scripts.now = Arc::new(move || at + Duration::from_secs(clock.load(Ordering::Relaxed)));
    let (host, _) = host();
    scripts.start(host.clone());
    assert!(!missing.exists());
    {
        let state = scripts.state.lock().unwrap();
        assert_eq!(state.entries.len(), 1);
        let item = &state.entries[path.to_str().unwrap()].item;
        assert_eq!(item.key.as_str(), path.to_str().unwrap());
        assert_eq!(item.subtitle.as_deref(), Some("Tools"));
        assert!(matches!(&item.icon,Icon::Emoji(s) if &**s=="🔨"));
        let actions: Vec<_> = item.actions.iter().collect();
        assert_eq!(actions[1].shortcut, Some(Shortcut("cmd+enter")));
        assert!(matches!(&actions[1].run,Run::Effect(Effect::Reveal(p)) if p==&path));
        assert_eq!(actions[2].shortcut, Some(Shortcut("cmd+shift+c")));
    }
    fs::remove_file(path).unwrap();
    seconds.store(30, Ordering::Relaxed);
    scripts.on_event(&Event::PanelShown, &host);
    assert_eq!(scripts.state.lock().unwrap().entries.len(), 1);
    seconds.store(31, Ordering::Relaxed);
    scripts.on_event(&Event::PanelShown, &host);
    assert!(scripts.state.lock().unwrap().entries.is_empty());
}

#[cfg(unix)]
#[tear_pbt::test]
fn inline_uses_first_line_and_skips_interactive_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (name, extra) in [
        ("active", ""),
        ("confirm", "# @launcher.needsConfirmation true"),
        ("args", r#"# @launcher.argument1 {"type":"text"}"#),
    ] {
        executable(
            root,
            name,
            &format!("# @launcher.title {name}\n# @launcher.mode inline\n{extra}"),
        );
    }
    let runner = Fake::new("first\nsecond", Ok(0));
    let mut scripts = Scripts::from_dirs(vec![root.to_owned()]);
    scripts.runner = runner.clone();
    let (host, _) = host();
    scripts.start(host.clone());
    assert_eq!(runner.calls.lock().unwrap().len(), 1);
    let path = root.join("active");
    assert_eq!(
        scripts.state.lock().unwrap().entries[path.to_str().unwrap()]
            .item
            .subtitle
            .as_deref(),
        Some("first")
    );
    let weak = Arc::downgrade(&scripts.state);
    drop(scripts);
    assert!(weak.upgrade().is_none());
}

#[tear_pbt::test]
fn closes_and_emits_last_line_or_failure() {
    for (mode, status, want) in [
        ("silent", Ok(0), "last"),
        ("compact", Ok(0), "last"),
        ("inline", Ok(0), "last"),
        ("compact", Ok(7), "Script failed: 7"),
        (
            "silent",
            Err("timed out".into()),
            "Script failed: timed out",
        ),
    ] {
        let (host, services) = host();
        let o = run(
            &format!("# @launcher.mode {mode}"),
            Fake::new("one\nlast\n  \n", status),
            &host,
        );
        assert!(matches!(o,Outcome::Done(e) if matches!(&e[..],[Effect::Close])));
        match services.0.lock().unwrap().as_slice() {
            [Effect::SensitiveHud { text, masked }] => {
                assert_eq!(text, want);
                assert_eq!(
                    masked,
                    if want == "last" {
                        "Script finished"
                    } else {
                        "Script failed (7)"
                    }
                )
            }
            [Effect::Hud(s)] => {
                assert_eq!(s, want);
                assert!(s.ends_with("timed out"))
            }
            _ => panic!(),
        }
    }
}

#[tear_pbt::test]
fn full_output_has_both_streams_and_metadata() {
    let (host, _) = host();
    let mut v = pushed(run(
        "# @launcher.mode fullOutput",
        Fake::new("result\n", Ok(2)),
        &host,
    ));
    assert!(v.poll());
    assert!(!v.poll());
    let Screen::Detail(d) = v.screen() else {
        panic!()
    };
    assert_eq!(d.markdown, "result\ndiagnostic");
    assert_eq!(d.metadata[0].1, "2");
    assert_eq!(d.metadata[1].0, "Duration");
}

#[tear_pbt::test]
fn list_actions_filter_and_invalid_output() {
    let (host, _) = host();
    let json = r#"{"items":[{"title":"Example","subtitle":"Site","icon":"icons/icon.png","actions":[{"title":"Open","open_url":"https://example.org"},{"title":"File","open_path":"/a"},{"title":"Copy","copy":"b"},{"title":"Paste","paste":"c"}]}]}"#;
    let mut v = pushed(run("# @launcher.mode list", Fake::new(json, Ok(0)), &host));
    v.poll();
    let Screen::List { sections } = v.screen() else {
        panic!()
    };
    let item = &sections[0].items[0];
    assert_eq!(item.title, "Example");
    assert!(matches!(&item.icon,Icon::Image(ImageSrc::File(p)) if p.ends_with("icons/icon.png")));
    let actions: Vec<_> = item.actions.iter().map(|a| &a.run).collect();
    assert!(matches!(actions[0],Run::Effect(Effect::OpenUrl(url)) if url=="https://example.org"));
    assert!(matches!(actions[1],Run::Effect(Effect::Open(p)) if p==Path::new("/a")));
    assert!(matches!(actions[2],Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some("b")));
    assert!(matches!(actions[3],Run::Effect(Effect::Paste(c)) if c.text.as_deref()==Some("c")));
    v.set_query("missing");
    assert!(matches!(v.screen(),Screen::List{sections} if sections[0].items.is_empty()));
    let mut v = pushed(run(
        "# @launcher.mode list",
        Fake::new("{bad", Ok(0)),
        &host,
    ));
    v.poll();
    assert!(
        matches!(v.screen(),Screen::Detail(d) if d.markdown.contains("Invalid list JSON")&&d.markdown.contains("{bad"))
    );
}

#[tear_pbt::test]
fn form_validation_and_encoded_argv() {
    let (host, _) = host();
    let runner = Fake::new("", Ok(0));
    let mut v = pushed(run(
        r#"# @raycast.argument1 {"type":"text","placeholder":"Query","percentEncoded":true}
 // @launcher.argument2 {"type":"password","optional":true}
 -- @launcher.argument3 {"type":"dropdown","data":[{"title":"First","value":"a"},{"title":"Second","value":"b"}]}"#,
        runner.clone(),
        &host,
    ));
    v.submit(&host);
    assert!(runner.calls.lock().unwrap().is_empty());
    let Screen::Form(f) = v.screen() else {
        panic!()
    };
    assert!(f.fields[0].error.is_some());
    assert_eq!(f.fields[0].placeholder, "Query");
    assert!(f.fields[1].error.is_none());
    assert!(matches!(f.fields[1].kind, FieldKind::Password));
    assert_eq!(f.fields[2].value, "a");
    assert!(
        matches!(&f.fields[2].kind,FieldKind::Dropdown(rows) if rows[1]==("b".into(),"Second".into()))
    );
    v.set_field("argument1", "é /?-._~".into());
    v.set_field("argument3", "bad".into());
    v.submit(&host);
    assert!(runner.calls.lock().unwrap().is_empty());
    v.set_field("argument3", "b".into());
    v.submit(&host);
    assert_eq!(
        runner.calls.lock().unwrap()[0],
        ["%C3%A9%20%2F%3F-._~", "", "b"]
    );
}

#[tear_pbt::test]
fn confirm_only_runs_on_submit() {
    let (host, _) = host();
    let runner = Fake::new("", Ok(0));
    let mut v = pushed(run(
        "# @launcher.needsConfirmation true",
        runner.clone(),
        &host,
    ));
    assert!(matches!(v.screen(),Screen::Form(f) if f.fields.is_empty() && f.submit_title=="Run"));
    assert!(runner.calls.lock().unwrap().is_empty());
    v.submit(&host);
    assert_eq!(runner.calls.lock().unwrap().len(), 1);
}

#[cfg(unix)]
#[tear_pbt::test]
fn real_process_argv_cwd_streams() {
    let _guard = PROCESS_TEST_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    let path = executable(
        dir.path(),
        "test script",
        r#"#!/bin/sh
# @launcher.title Test
# @launcher.currentDirectoryPath sub
read -r x && exit 9
printf '%s:%s' "${PWD##*/}" "$1"
printf error >&2
"#,
    );
    let script = read_script(path).unwrap();
    let mut streams = [vec![], vec![]];
    let status =
        Process(Duration::from_secs(15)).run(&script, &["a; $b".into()], &mut |err, bytes| {
            streams[err as usize].extend_from_slice(bytes)
        });
    assert_eq!(status, Ok(0));
    assert_eq!(streams[0], b"sub:a; $b");
    assert_eq!(streams[1], b"error");
}
#[tear_pbt::test]
fn registry_runs_published_script_and_exposes_path_actions() {
    let dir = tempfile::tempdir().unwrap();
    let path = executable(dir.path(), "tool", "# @launcher.title RegistryTool");
    let runner = Fake::new("secret output", Ok(0));
    let mut scripts = Scripts::from_dirs(vec![dir.path().to_owned()]);
    let clock = Arc::new(Mutex::new(Instant::now()));
    let now = clock.clone();
    scripts.now = Arc::new(move || *now.lock().unwrap());
    scripts.runner = runner.clone();
    let services = Arc::new(FakeHost::default());
    let registry = Registry::new(vec![Arc::new(scripts)], services.clone()).unwrap();
    registry.start();
    let hits = registry.search_job(
        launcher_core::Query::new("RegistryTool"),
        Default::default(),
        10,
    )();
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.item.key.as_str(), path.to_str().unwrap());
    let actions: Vec<_> = hit.data.actions.iter().collect();
    assert_eq!(actions.len(), 3);
    assert!(matches!(&actions[1].run,Run::Effect(Effect::Reveal(p)) if p==&path));
    assert_eq!(actions[1].shortcut, Some(Shortcut("cmd+enter")));
    assert_eq!(actions[2].title, "Copy Path");
    assert_eq!(actions[2].shortcut, Some(Shortcut("cmd+shift+c")));
    assert!(
        matches!(&actions[2].run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==path.to_str())
    );
    // An unchanged rescan preserves the action from the original search hit.
    let version = registry.catalog_version();
    *clock.lock().unwrap() += Duration::from_secs(31);
    registry.dispatch(&Event::PanelShown);
    assert_eq!(registry.catalog_version(), version);
    let Run::Plugin(payload) = &actions[0].run else {
        panic!()
    };
    assert!(
        matches!(registry.perform(&hit.item,payload.clone()),Outcome::Done(e) if matches!(e.as_slice(),[Effect::Close]))
    );
    assert_eq!(runner.calls.lock().unwrap().len(), 1);
    assert!(
        matches!(services.0.lock().unwrap().as_slice(),[Effect::SensitiveHud{text,masked}] if text=="secret output" && masked=="Script finished")
    );
}

#[tear_pbt::test]
fn follow_only_executable_file_symlinks() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link");
    let file = executable(dir.path(), "target", "# @launcher.title Valid");
    symlink(&file, &link).unwrap();
    assert_eq!(read_script(link.clone()).unwrap().path, link);
    fs::remove_file(&file).unwrap();
    assert!(read_script(link.clone()).is_none());
    fs::write(&file, "# @launcher.title Plain").unwrap();
    assert!(read_script(link.clone()).is_none());
    fs::remove_file(&file).unwrap();
    fs::create_dir(file).unwrap();
    assert!(read_script(link).is_none());
}

#[tear_pbt::test]
fn timer_refresh_rescan_and_revalidation() {
    use std::os::unix::fs::PermissionsExt;
    for change in ["replace", "remove", "confirm", "args", "chmod", "header"] {
        let dir = tempfile::tempdir().unwrap();
        let original =
            "# @launcher.title Timer\n# @launcher.mode inline\n# @launcher.refreshTime 15s\n";
        let path = executable(dir.path(), "timer", original);
        let runner = Fake::new("first\nsecond", Ok(0));
        let mut scripts = Scripts::from_dirs(vec![dir.path().to_owned()]);
        scripts.runner = runner.clone();
        let seconds = Arc::new(AtomicU64::default());
        let clock = seconds.clone();
        let start = Instant::now();
        scripts.now = Arc::new(move || start + Duration::from_secs(clock.load(Ordering::Relaxed)));
        let jobs = Arc::new(Mutex::new(vec![]));
        let queue = jobs.clone();
        scripts.schedule = Arc::new(move |delay, rx, job| {
            assert_eq!(delay, Duration::from_secs(15));
            queue.lock().unwrap().push((rx, job));
        });
        let fire = || {
            let (rx, job) = jobs.lock().unwrap().pop().unwrap();
            job(rx);
        };
        let services = Arc::new(FakeHost::default());
        let registry = Registry::new(vec![Arc::new(scripts)], services).unwrap();
        registry.start();
        seconds.store(15, Ordering::Relaxed);
        fire();
        assert_eq!(runner.calls.lock().unwrap().len(), 2);
        seconds.store(31, Ordering::Relaxed);
        registry.dispatch(&Event::PanelShown);
        assert_eq!(jobs.lock().unwrap().len(), 1);
        assert_eq!(runner.calls.lock().unwrap().len(), 2);
        match change {
            "replace" => {
                let new = executable(dir.path(), "new", original);
                fs::rename(new, &path).unwrap()
            }
            "remove" => fs::remove_file(&path).unwrap(),
            "chmod" => fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap(),
            "confirm" => fs::write(
                &path,
                format!("{original}# @launcher.needsConfirmation true"),
            )
            .unwrap(),
            "args" => fs::write(
                &path,
                format!("{original}# @launcher.argument1 {{\"type\":\"text\"}}"),
            )
            .unwrap(),
            _ => fs::write(&path, format!("{original}# @launcher.title TimerNew")).unwrap(),
        }
        let version = registry.catalog_version();
        fire();
        assert!(registry.catalog_version() > version);
        assert!(jobs.lock().unwrap().is_empty());
        assert_eq!(runner.calls.lock().unwrap().len(), 2);
        let hits =
            registry.search_job(launcher_core::Query::new("Timer"), Default::default(), 10)();
        if matches!(change, "remove" | "chmod") {
            assert!(hits.is_empty());
            continue;
        }
        assert_eq!(hits.len(), 1);
        assert!(hits[0].data.subtitle.is_none());
        if change == "header" {
            assert_eq!(hits[0].data.title, "TimerNew")
        }
        if matches!(change, "confirm" | "args") {
            let Run::Plugin(payload) = &hits[0].data.actions.primary().run else {
                panic!()
            };
            let v = pushed(registry.perform(&hits[0].item, payload.clone()));
            assert!(matches!(v.screen(), Screen::Form(_)));
            assert_eq!(runner.calls.lock().unwrap().len(), 2);
        }
    }
}

#[tear_pbt::test]
fn bounded_tail_and_throttled_wakes() {
    struct Flood;
    impl Runner for Flood {
        fn run(
            &self,
            _: &Script,
            _: &[String],
            output: &mut dyn FnMut(bool, &[u8]),
        ) -> Result<i32, String> {
            for _ in 0..512 {
                output(false, &[b'a'; 1024]);
            }
            output(true, b"end");
            Ok(0)
        }
    }
    let (host, services) = host();
    let start = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let path = executable(
        dir.path(),
        "test",
        "# @launcher.title Test\n# @launcher.mode fullOutput",
    );
    let mut v = pushed(view::open(
        Arc::new(read_script(path).unwrap()),
        manual(Arc::new(Flood)),
        &host,
    ));
    let wakes = services.1.load(Ordering::Relaxed);
    assert!(wakes >= 2 && u128::from(wakes) <= 1 + start.elapsed().as_millis() / 50);
    assert!(v.poll());
    let Screen::Detail(d) = v.screen() else {
        panic!()
    };
    assert!(d.markdown.starts_with("…truncated\n"));
    assert!(d.markdown.ends_with("end"));
    assert_eq!(d.markdown.len(), "…truncated\n".len() + 256 * 1024);
}

#[tear_pbt::test]
fn expand_home_and_report_missing_directory() {
    let _guard = PROCESS_TEST_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = executable(dir.path(), "tool", "# @launcher.title Tool");
    let mut script = read_script(path).unwrap();
    for value in ["~", "~/some/path"] {
        script.header.cwd = Some(value.into());
        assert_eq!(
            runner::working_dir(&script),
            env::home_dir()
                .unwrap()
                .join(value.trim_start_matches('~').trim_start_matches('/'))
        );
    }
    let path = executable(
        dir.path(),
        "tool",
        "# @launcher.title Tool\n# @launcher.currentDirectoryPath missing",
    );
    let script = read_script(path).unwrap();
    let (host, services) = host();
    view::open(
        Arc::new(script),
        manual(Arc::new(Process(Duration::from_secs(10)))),
        &host,
    );
    let want = format!(
        "Working directory not found: {}",
        dir.path().join("missing").display()
    );
    assert!(matches!(services.0.lock().unwrap().as_slice(),[Effect::Hud(s)] if s==&want));
}

#[tear_pbt::test]
fn real_timeout() {
    let _guard = PROCESS_TEST_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = executable(
        dir.path(),
        "slow",
        "#!/bin/sh\n# @launcher.title Slow\nsleep 300\n",
    );
    let status =
        Process(Duration::from_millis(250)).run(&read_script(path).unwrap(), &[], &mut |_, _| {});
    assert_eq!(status, Err("timed out".into()));
}

#[tear_pbt::test]
fn normal_exit_kills_background_process_holding_pipes() {
    let _guard = PROCESS_TEST_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = executable(
        dir.path(),
        "bg",
        "#!/bin/sh\n# @launcher.title Background\nsleep 300 &\necho $!\n",
    );
    let mut bytes = vec![];
    let start = Instant::now();
    let status =
        Process(Duration::from_secs(15)).run(&read_script(path).unwrap(), &[], &mut |err, b| {
            if !err {
                bytes.extend_from_slice(b)
            }
        });
    assert_eq!(status, Ok(0));
    assert!(start.elapsed() < Duration::from_secs(5));
    let pid = String::from_utf8(bytes)
        .unwrap()
        .trim()
        .parse::<libc::pid_t>()
        .unwrap();
    assert!(pid > 0);
    // Give init time to reap the orphan. Signal 0 checks existence only.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "background pid {pid} still present"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

fn assert_changed(outcome: Outcome) {
    assert!(
        matches!(outcome,Outcome::Done(effects) if matches!(effects.as_slice(),[Effect::Hud(text)] if text=="Script changed — run it again"))
    );
}

#[tear_pbt::test]
fn manual_activation_and_submit_recheck_the_selected_script() {
    use std::os::unix::fs::symlink;
    for change in [
        "confirm",
        "arguments",
        "remove",
        "retarget",
        "unchanged",
        "queued",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let runner = Fake::new("ok", Ok(0));
        let extra = match change {
            "confirm" | "unchanged" | "queued" => "# @launcher.needsConfirmation true",
            "arguments" => r#"# @launcher.argument1 {"type":"text"}"#,
            _ => "",
        };
        let target = executable(
            runner.dir.path(),
            "target",
            &format!("# @launcher.title Original\n{extra}"),
        );
        let path = dir.path().join("command");
        symlink(&target, &path).unwrap();
        let mut plugin = Scripts::from_dirs(vec![dir.path().to_owned()]);
        plugin.runner = runner.clone();
        let services = Arc::new(FakeHost::default());
        let registry = Registry::new(vec![Arc::new(plugin)], services.clone()).unwrap();
        registry.start();
        let search =
            |q| registry.search_job(launcher_core::Query::new(q), Default::default(), 10)();
        let hit = search("Original").pop().unwrap();
        let Run::Plugin(payload) = &hit.data.actions.primary().run else {
            panic!()
        };
        let activate = || registry.perform(&hit.item, payload.clone());
        let version = registry.catalog_version();
        let host = registry.host(hit.item.plugin);
        let mut form = (!extra.is_empty()).then(|| pushed(activate()));
        if let Some(v) = &mut form {
            v.set_field("argument1", "secret".into());
        }
        let replacement = "# @launcher.title Revised\n# @launcher.needsConfirmation true\n# @launcher.argument1 {\"type\":\"password\"}";
        let mut queued = None;
        match change {
            "unchanged" => {
                form.unwrap().submit(&host);
                assert_eq!(runner.calls.lock().unwrap().len(), 1);
                continue;
            }
            "remove" => fs::remove_file(target).unwrap(),
            "retarget" => {
                let other = executable(runner.dir.path(), "other", replacement);
                fs::remove_file(&path).unwrap();
                symlink(other, &path).unwrap();
            }
            "queued" => {
                let (tx, rx) = mpsc::channel();
                *services.2.lock().unwrap() = Some(tx);
                form.as_mut().unwrap().submit(&host);
                queued = Some(rx.recv().unwrap());
                fs::write(target, replacement).unwrap();
            }
            _ => fs::write(target, replacement).unwrap(),
        }
        if let Some(job) = queued {
            job();
            assert!(
                matches!(services.0.lock().unwrap().as_slice(),[Effect::Hud(s)] if s=="Script changed — run it again")
            );
        } else {
            assert_changed(match form {
                Some(mut v) => v.submit(&host),
                None => activate(),
            });
        }
        assert!(runner.calls.lock().unwrap().is_empty(), "{change}");
        assert!(registry.catalog_version() > version);
        assert!(search("Original").is_empty());
        if change != "remove" {
            assert_changed(activate());
            let revised = search("Revised").pop().unwrap();
            let Run::Plugin(current) = &revised.data.actions.primary().run else {
                panic!()
            };
            let v = pushed(registry.perform(&revised.item, current.clone()));
            assert!(
                matches!(v.screen(),Screen::Form(f) if matches!(f.fields[0].kind,FieldKind::Password))
            );
        }
    }
}

#[tear_pbt::test]
fn body_edit_with_restored_mtime_invalidates_action() {
    for (rescan, confirm) in [(false, false), (false, true), (true, false)] {
        let dir = tempfile::tempdir().unwrap();
        let prefix = format!(
            "# @launcher.title Original\n# @launcher.needsConfirmation {confirm}\n{}",
            "#\n".repeat(62)
        );
        let path = executable(dir.path(), "tool", &format!("{prefix}echo old\n"));
        let before = path.metadata().unwrap();
        let runner = Fake::new("", Ok(0));
        let mut scripts = Scripts::from_dirs(vec![dir.path().to_owned()]);
        scripts.runner = runner.clone();
        let clock = Arc::new(Mutex::new(Instant::now()));
        let now = clock.clone();
        scripts.now = Arc::new(move || *now.lock().unwrap());
        let services = Arc::new(FakeHost::default());
        let registry = Registry::new(vec![Arc::new(scripts)], services.clone()).unwrap();
        registry.start();
        let hit =
            registry.search_job(launcher_core::Query::new("Original"), Default::default(), 1)()
                .pop()
                .unwrap();
        let Run::Plugin(payload) = &hit.data.actions.primary().run else {
            panic!("expected Run")
        };
        fs::write(&path, format!("{prefix}echo new\n")).unwrap();
        fs::File::open(&path)
            .unwrap()
            .set_modified(before.modified().unwrap())
            .unwrap();
        let after = path.metadata().unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        if rescan {
            let version = registry.catalog_version();
            *clock.lock().unwrap() += Duration::from_secs(31);
            registry.dispatch(&Event::PanelShown);
            assert!(
                registry.catalog_version() > version,
                "body edit must replace the published revision"
            );
            assert_changed(registry.perform(&hit.item, payload.clone()));
        } else {
            let (tx, rx) = mpsc::channel();
            *services.2.lock().unwrap() = Some(tx);
            let mut outcome = registry.perform(&hit.item, payload.clone());
            if confirm {
                outcome = pushed(outcome).submit(&registry.host(hit.item.plugin));
            }
            assert!(matches!(outcome,Outcome::Done(e) if matches!(e.as_slice(),[Effect::Close])));
            assert!(services.0.lock().unwrap().is_empty());
            rx.try_recv().expect("execution worker")();
            assert!(
                matches!(services.0.lock().unwrap().as_slice(),[Effect::Hud(text)] if text==CHANGED)
            );
        }
        assert!(runner.calls.lock().unwrap().is_empty());
    }
}

#[tear_pbt::test]
fn schema_round_trips_folder_lists() {
    use launcher_core::settings::{FieldKind, set_value, validate};
    let schema = settings_schema();
    let [field] = schema.fields.as_slice() else {
        panic!("expected one Scripts setting")
    };
    assert_eq!(field.key, "extra_dirs");
    assert_eq!(field.kind, FieldKind::List);
    let mut section = toml_edit::DocumentMut::new();
    let read = |section: &toml_edit::DocumentMut| {
        toml_edit::de::from_str::<Settings>(&section.to_string())
            .unwrap()
            .extra_dirs
    };
    validate(&schema, &field.key, &field.default).unwrap();
    set_value(section.as_table_mut(), &field.key, &field.default);
    assert_eq!(read(&section), Settings::default().extra_dirs);
    let folders = vec!["/opt/my scripts".to_owned(), "/home/dev/tools".to_owned()];
    let value = SettingValue::List(folders.clone());
    validate(&schema, &field.key, &value).unwrap();
    set_value(section.as_table_mut(), &field.key, &value);
    assert_eq!(
        read(&section),
        folders.into_iter().map(PathBuf::from).collect::<Vec<_>>()
    );
    section.remove(&field.key);
    assert_eq!(read(&section), Settings::default().extra_dirs);
}

#[tear_pbt::test]
fn replacement_cancels_timers_and_pending_scans() {
    for defer_scan in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        executable(
            dir.path(),
            "timer",
            "# @launcher.title Timer\n# @launcher.mode inline",
        );
        let runner = Fake::new("tick", Ok(0));
        let mut scripts = Scripts::from_dirs(vec![dir.path().to_owned()]);
        scripts.runner = runner.clone();
        let (tx, timers) = mpsc::channel();
        scripts.schedule = Arc::new(move |_, rx, job| tx.send((rx, job)).unwrap());
        let old = Arc::new(scripts);
        let services = Arc::new(FakeHost::default());
        let (queue, jobs) = mpsc::channel();
        if defer_scan {
            *services.2.lock().unwrap() = Some(queue)
        }
        let registry = Registry::new(vec![old.clone()], services.clone()).unwrap();
        registry.start();
        services.2.lock().unwrap().take();
        registry
            .replace(Arc::new(Scripts::from_dirs(vec![])))
            .unwrap();
        if defer_scan {
            jobs.try_recv().unwrap()();
        } else {
            let (rx, fire) = timers.try_recv().unwrap();
            assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
            fire(rx);
        }
        assert_eq!(runner.calls.lock().unwrap().len(), usize::from(!defer_scan));
        assert!(old.state.lock().unwrap().entries.is_empty());
        assert!(
            timers.try_recv().is_err(),
            "stopped instance scheduled a timer"
        );
    }
}

#[tear_pbt::test]
fn cancelled_inline_process_exits_before_timeout() {
    let _guard = PROCESS_TEST_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = executable(
        dir.path(),
        "slow",
        "#!/bin/sh\n# @launcher.title Slow\n# @launcher.mode inline\necho ready\nsleep 300\n",
    );
    let ready = std::cell::Cell::new(false);
    let result = Process(Duration::from_secs(5)).run_inline(
        &read_script(path).unwrap(),
        &|| ready.get(),
        &mut |_, _| ready.set(true),
    );
    assert!(ready.get());
    assert_eq!(result, Err("cancelled".into()));
}
