use super::*;
use sigil_core::{FieldKind, PluginId, Registry, Run, Screen, Services, View};
use std::sync::atomic::{AtomicU64, Ordering};

#[tear_pbt::test]
fn headers_merge_by_key_and_stop_at_line_64() {
    let text = "  // @sigil.title Local name\n# @raycast.title Losing name\n--@raycast.packageName Tools\n# @raycast.mode inline\n// @sigil.mode fullOutput\n# @sigil.description Some text\n# @raycast.schemaVersion 1\n# @sigil.icon icons/test.png\n# @sigil.currentDirectoryPath work\n-- @raycast.needsConfirmation true";
    let h = header::parse(text).unwrap();
    assert_eq!(h.title, "Local name");
    assert_eq!(h.mode, Mode::Full);
    assert_eq!(h.schema, Some(1));
    assert_eq!(h.package.as_deref(), Some("Tools"));
    assert_eq!(h.description.as_deref(), Some("Some text"));
    assert_eq!(h.icon.as_deref(), Some("icons/test.png"));
    assert_eq!(h.cwd.as_deref(), Some("work"));
    assert!(h.confirm);
    assert!(header::parse("echo '# @sigil.title no'\n# @sigil.title  ").is_err());
    assert!(header::parse(&format!("{}# @sigil.title Last", "\n".repeat(63))).is_ok());
    assert!(header::parse(&format!("{}# @sigil.title Late", "\n".repeat(64))).is_err());
    assert!(header::parse("# @launcher.title Legacy").is_err());
    let legacy = header::parse(
        "# @raycast.title Kept
# @launcher.title Ignored",
    )
    .unwrap();
    assert_eq!(legacy.title, "Kept");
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
            parse(&format!("# @sigil.refreshTime {value}"))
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
        assert!(parse(&format!("// @sigil.{bad}")).is_err(), "{bad}");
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
    stdout: String,
    status: Result<i32, String>,
    calls: Mutex<Vec<Vec<String>>>,
}
impl Fake {
    fn new(stdout: &str, status: Result<i32, String>) -> Arc<Self> {
        Arc::new(Self {
            dir: tempfile::tempdir().unwrap(),
            stdout: stdout.to_owned(),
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
    view::run_with_args(
        Arc::new(read_script(path).unwrap()),
        manual(runner),
        vec![],
        host,
    )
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
    fs::write(root.join("plain"), "# @sigil.title Plain").unwrap();
    executable(root, "no-title", "#!/bin/sh");
    executable(
        root,
        "oversized",
        &format!(
            "# @sigil.title Partial\n# @sigil.mode inline\n{}\n# @sigil.needsConfirmation true",
            " ".repeat(256 * 1024)
        ),
    );
    let path = executable(
        root,
        "tool",
        "# @sigil.title Tool\n# @sigil.icon 🔨\n# @sigil.packageName Tools",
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
        ("confirm", "# @sigil.needsConfirmation true"),
        ("args", r#"# @sigil.argument1 {"type":"text"}"#),
    ] {
        executable(
            root,
            name,
            &format!("# @sigil.title {name}\n# @sigil.mode inline\n{extra}"),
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
            &format!("# @sigil.mode {mode}"),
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
        "# @sigil.mode fullOutput",
        Fake::new("result\n", Ok(2)),
        &host,
    ));
    assert!(v.poll());
    assert!(!v.poll());
    let Screen::Detail(d) = v.screen() else {
        panic!()
    };
    assert_eq!(d.markdown, "result\ndiagnostic");
    assert_eq!(d.metadata[0].value, "2");
    assert_eq!(d.metadata[1].key, "Duration");
}

#[tear_pbt::test]
fn list_shows_first_matching_rows_in_order() {
    use tear_pbt::prelude::*;
    property(
        (
            gens::u16_range(210..=260),
            gens::constant_from(["", "rOw", "pHa", "EtA", "missing"]),
        ),
        |_, (count, query)| {
            let rows: Vec<_> = (0..count)
                .map(|i| {
                    let label = if i % 2 == 0 { "Alpha" } else { "Other" };
                    serde_json::json!({
                        "title": format!("Row {i} {label}"),
                        "subtitle": (i % 3 == 0).then_some("Beta"),
                        "actions": [{"title": "Copy", "copy": "text"}]
                    })
                })
                .collect();
            let json = serde_json::json!({"items": rows}).to_string();
            let (host, _) = host();
            let mut v = pushed(run("# @sigil.mode list", Fake::new(&json, Ok(0)), &host));
            v.poll();
            for q in ["", query] {
                v.set_query(q);
                let Screen::List { sections } = v.screen() else {
                    panic!("expected list")
                };
                let actual: Vec<_> = sections
                    .iter()
                    .flat_map(|s| &s.items)
                    .map(|item| item.title.as_str())
                    .collect();
                assert!(actual.len() <= view::LIST_VIEW_LIMIT);
                let expected: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| match q {
                        "" | "rOw" => true,
                        "pHa" => i % 2 == 0,
                        "EtA" => i % 3 == 0,
                        _ => false,
                    })
                    .take(200)
                    .map(|(_, row)| row["title"].as_str().unwrap())
                    .collect();
                assert_eq!(actual, expected);
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn list_actions_filter_and_invalid_output() {
    let (host, _) = host();
    let json = r#"{"items":[{"title":"Example","subtitle":"Site","icon":"icons/icon.png","actions":[{"title":"Open","open_url":"https://example.org"},{"title":"File","open_path":"/a"},{"title":"Copy","copy":"b"},{"title":"Paste","paste":"c"}]}]}"#;
    let mut v = pushed(run("# @sigil.mode list", Fake::new(json, Ok(0)), &host));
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
    let mut v = pushed(run("# @sigil.mode list", Fake::new("{bad", Ok(0)), &host));
    v.poll();
    assert!(
        matches!(v.screen(),Screen::Detail(d) if d.markdown.contains("Invalid list JSON")&&d.markdown.contains("{bad"))
    );
}

#[tear_pbt::test]
fn inline_encoded_argv() {
    let (host, _) = host();
    let runner = Fake::new("", Ok(0));
    let path = executable(
        runner.dir.path(),
        "tool",
        r#"# @sigil.title Tool
# @raycast.argument1 {"type":"text","percentEncoded":true}
# @sigil.argument2 {"type":"password","optional":true}
# @sigil.argument3 {"type":"dropdown","data":[{"title":"Second","value":"b"}]}"#,
    );
    view::run_with_args(
        Arc::new(read_script(path).unwrap()),
        manual(runner.clone()),
        vec!["é /?-._~".into(), "".into(), "b".into()],
        &host,
    );
    assert_eq!(
        runner.calls.lock().unwrap()[0],
        ["%C3%A9%20%2F%3F-._~", "", "b"]
    );
}

#[test]
fn confirmation_cannot_reuse_password_after_output_is_popped() {
    let (host, _) = host();
    let runner = Fake::new("", Ok(0));
    let path = executable(
        runner.dir.path(),
        "tool",
        r#"# @sigil.title Tool
# @sigil.mode fullOutput
# @sigil.needsConfirmation true
# @sigil.argument1 {"type":"password"}"#,
    );
    let mut confirm = pushed(view::run_with_args(
        Arc::new(read_script(path).unwrap()),
        manual(runner.clone()),
        vec!["secret".into()],
        &host,
    ));
    drop(pushed(confirm.submit(&host)));
    assert!(
        matches!(confirm.submit(&host), Outcome::Done(e) if matches!(e.as_slice(), [Effect::Pop]))
    );
    assert_eq!(*runner.calls.lock().unwrap(), [vec!["secret"]]);
}

#[tear_pbt::test]
fn confirm_only_runs_on_submit() {
    let (host, _) = host();
    let runner = Fake::new("", Ok(0));
    let mut v = pushed(run(
        "# @sigil.needsConfirmation true",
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
# @sigil.title Test
# @sigil.currentDirectoryPath sub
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
    let path = executable(dir.path(), "tool", "# @sigil.title RegistryTool");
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
        sigil_core::Query::new("RegistryTool"),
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
    let file = executable(dir.path(), "target", "# @sigil.title Valid");
    symlink(&file, &link).unwrap();
    assert_eq!(read_script(link.clone()).unwrap().path, link);
    fs::remove_file(&file).unwrap();
    assert!(read_script(link.clone()).is_none());
    fs::write(&file, "# @sigil.title Plain").unwrap();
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
        let original = "# @sigil.title Timer\n# @sigil.mode inline\n# @sigil.refreshTime 15s\n";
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
            "confirm" => {
                fs::write(&path, format!("{original}# @sigil.needsConfirmation true")).unwrap()
            }
            "args" => fs::write(
                &path,
                format!("{original}# @sigil.argument1 {{\"type\":\"text\"}}"),
            )
            .unwrap(),
            _ => fs::write(&path, format!("{original}# @sigil.title TimerNew")).unwrap(),
        }
        let version = registry.catalog_version();
        fire();
        assert!(registry.catalog_version() > version);
        assert!(jobs.lock().unwrap().is_empty());
        assert_eq!(runner.calls.lock().unwrap().len(), 2);
        let hits = registry.search_job(sigil_core::Query::new("Timer"), Default::default(), 10)();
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
            let outcome = registry.perform(&hits[0].item, payload.clone());
            if change == "args" {
                assert_eq!(hits[0].data.arguments.len(), 1);
                assert!(
                    matches!(outcome, Outcome::Done(e) if matches!(e.as_slice(), [Effect::Hud(s)] if s == "Invalid script arguments"))
                );
            } else {
                assert!(matches!(pushed(outcome).screen(), Screen::Form(f) if f.fields.is_empty()));
            }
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
        "# @sigil.title Test\n# @sigil.mode fullOutput",
    );
    let mut v = pushed(view::run_with_args(
        Arc::new(read_script(path).unwrap()),
        manual(Arc::new(Flood)),
        vec![],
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
    let path = executable(dir.path(), "tool", "# @sigil.title Tool");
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
        "# @sigil.title Tool\n# @sigil.currentDirectoryPath missing",
    );
    let script = read_script(path).unwrap();
    let (host, services) = host();
    view::run_with_args(
        Arc::new(script),
        manual(Arc::new(Process(Duration::from_secs(10)))),
        vec![],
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
        "#!/bin/sh\n# @sigil.title Slow\nsleep 300\n",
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
        "#!/bin/sh\n# @sigil.title Background\nsleep 300 &\necho $!\n",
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
            "confirm" | "unchanged" | "queued" => "# @sigil.needsConfirmation true",
            "arguments" => r#"# @sigil.argument1 {"type":"text"}"#,
            _ => "",
        };
        let target = executable(
            runner.dir.path(),
            "target",
            &format!("# @sigil.title Original\n{extra}"),
        );
        let path = dir.path().join("command");
        symlink(&target, &path).unwrap();
        let mut plugin = Scripts::from_dirs(vec![dir.path().to_owned()]);
        plugin.runner = runner.clone();
        let services = Arc::new(FakeHost::default());
        let registry = Registry::new(vec![Arc::new(plugin)], services.clone()).unwrap();
        registry.start();
        let search = |q| registry.search_job(sigil_core::Query::new(q), Default::default(), 10)();
        let hit = search("Original").pop().unwrap();
        let Run::Plugin(payload) = &hit.data.actions.primary().run else {
            panic!()
        };
        let activate = || registry.perform(&hit.item, payload.clone());
        let version = registry.catalog_version();
        let host = registry.host(hit.item.plugin);
        let mut form = extra
            .contains("needsConfirmation")
            .then(|| pushed(activate()));
        let replacement = "# @sigil.title Revised\n# @sigil.needsConfirmation true\n# @sigil.argument1 {\"type\":\"password\"}";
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
            assert_eq!(revised.data.arguments[0].kind, FieldKind::Password);
            let v = pushed(registry.perform_with_args(
                &revised.item,
                current.clone(),
                vec!["secret".into()],
            ));
            assert!(matches!(v.screen(),Screen::Form(f) if f.fields.is_empty()));
        }
    }
}

#[tear_pbt::test]
fn body_edit_with_restored_mtime_invalidates_action() {
    for (rescan, confirm) in [(false, false), (false, true), (true, false)] {
        let dir = tempfile::tempdir().unwrap();
        let prefix = format!(
            "# @sigil.title Original\n# @sigil.needsConfirmation {confirm}\n{}",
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
        let hit = registry.search_job(sigil_core::Query::new("Original"), Default::default(), 1)()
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
    use sigil_core::settings::{FieldKind, set_value, validate};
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
            "# @sigil.title Timer\n# @sigil.mode inline",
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
        "#!/bin/sh\n# @sigil.title Slow\n# @sigil.mode inline\necho ready\nsleep 300\n",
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
