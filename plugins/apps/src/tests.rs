use super::*;
use sigil_core::{Icon, Item, PluginId, Query, Registry, Run, Services, Shortcut};
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Temp(tempfile::TempDir);
impl Temp {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

fn check_copy(item: &Item, path: &Path) {
    let copy = item.actions.iter().last().unwrap();
    assert_eq!(copy.title, "Copy Path");
    assert_eq!(copy.shortcut, Some(Shortcut("cmd+shift+c")));
    assert!(matches!(&copy.run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==path.to_str()));
}

#[cfg(target_os = "macos")]
#[test]
fn platform_default_includes_macos_coreservices_roots() {
    let roots = AppRoots::platform_default().0;
    assert!(roots.contains(&PathBuf::from("/System/Library/CoreServices/Finder.app")));
    assert!(roots.contains(&PathBuf::from("/System/Library/CoreServices/Applications")));
    assert!(!roots.contains(&PathBuf::from("/System/Library/CoreServices")));
}

#[test]
fn bundles_keep_distinct_paths_and_stop_at_bundle_boundary() {
    let tmp = Temp::new();
    let root = tmp.0.path();
    let motiv = "Shure/MOTIV Mix/MOTIV Mix.app";
    for dir in [
        "Editor.app/Contents/Helper.app",
        "Utilities/Editor.app",
        motiv,
        "Other",
    ] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    tmp.write("file.app", "");
    let expected = [
        root.join("Editor.app"),
        root.join(motiv),
        root.join("Utilities/Editor.app"),
    ];
    for roots in [
        vec![root.to_owned()],
        vec![root.to_owned(), root.join("Utilities")],
        expected.to_vec(),
    ] {
        let items = scan::bundles(&roots);
        let mut paths: Vec<_> = items.iter().map(|i| Path::new(i.key.as_str())).collect();
        paths.sort();
        assert_eq!(paths, expected);
        for item in items {
            let path = Path::new(item.key.as_str());
            assert_eq!(item.title, path.file_stem().unwrap().to_str().unwrap());
            assert!(matches!(&item.icon,Icon::App(p) if p==path));
            let actions: Vec<_> = item.actions.iter().collect();
            assert_eq!(actions.len(), 3);
            assert_eq!(actions[0].title, "Open");
            assert!(matches!(&actions[0].run, Run::Effect(Effect::Open(p)) if p==path));
            assert_eq!(actions[1].title, "Show in Finder");
            assert_eq!(actions[1].shortcut, Some(Shortcut("cmd+enter")));
            assert!(matches!(&actions[1].run,Run::Effect(Effect::Reveal(p)) if p==path));
            check_copy(&item, path);
        }
    }
}

const ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Editor\n";

#[test]
fn desktop_without_icon_uses_app_symbol() {
    let tmp = Temp::new();
    tmp.write("editor.desktop", ENTRY);
    let items = scan::desktops(&[tmp.0.path().to_owned()]);
    assert!(matches!(items[0].icon, Icon::Symbol("app")));
}

#[test]
fn desktop_override_actions_and_launch_arguments() {
    let tmp = Temp::new();
    let path = tmp.write("user/a/b/my editor.desktop",&format!("{ENTRY}Name[de]=Deutsch\nGenericName=Text Editor\nIcon=edit\nKeywords=text;code;;\nExec=\"/opt/My Editor/bin/editor\" %U\n[Desktop Action New]\nName=New"));
    tmp.write("system/a-b-my editor.desktop", ENTRY);
    tmp.write("user/gone.desktop", "[Desktop Entry]\nHidden=true");
    tmp.write("system/gone.desktop", ENTRY);
    let roots = AppRoots::from_dirs(vec![tmp.0.path().join("user"), tmp.0.path().join("system")]);
    let items = scan::desktops(&roots.0);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.key.as_str(), "a-b-my editor.desktop");
    assert_eq!(item.title, "Editor");
    assert_eq!(item.subtitle.as_deref(), Some("Text Editor"));
    assert_eq!(item.keywords, ["text", "code", "editor"]);
    assert!(matches!(&item.icon,Icon::Themed(s) if s=="edit"));
    assert_eq!(item.actions.len(), 2);
    assert_eq!(item.actions.primary().title, "Open");
    assert!(
        matches!(&item.actions.primary().run,Run::Plugin(p) if p.0.as_ref()==path.to_str().unwrap())
    );
    check_copy(item, &path);
    let [gio, gtk] = launch_commands(&roots, &path).unwrap();
    assert_eq!(gio.get_program(), "gio");
    assert!(
        gio.get_args()
            .eq([std::ffi::OsStr::new("launch"), path.as_os_str()])
    );
    assert_eq!(gtk.get_program(), "gtk-launch");
    assert!(gtk.get_args().eq([item.key.as_str()]));
}

#[test]
fn only_visible_valid_applications_are_indexed() {
    let tmp = Temp::new();
    for (i, text) in [
        "Name=Invalid",
        "[Desktop Entry]\nName=Missing",
        "[Desktop Entry]\nType=Link\nName=Link",
        "[Desktop Entry]\nType=Application",
        &format!("{ENTRY}Hidden=true"),
        &format!("{ENTRY}NoDisplay=true"),
        &format!("{ENTRY}broken"),
    ]
    .iter()
    .enumerate()
    {
        tmp.write(&format!("{i}.desktop"), text);
    }
    fs::write(tmp.0.path().join("bad.desktop"), [255]).unwrap();
    tmp.write("ok.desktop", &format!("{ENTRY}Icon=/tmp/editor.png"));
    let items = scan::desktops(&[tmp.0.path().to_owned()]);
    assert_eq!(items.len(), 1);
    assert!(matches!(&items[0].icon,Icon::File(p) if p==Path::new("/tmp/editor.png")));
}

#[derive(Default)]
struct Inline {
    drop_next: std::sync::atomic::AtomicBool,
}
impl Services for Inline {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        if !self.drop_next.swap(false, Ordering::Relaxed) {
            job()
        }
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

#[test]
fn registry_refreshes_only_stale_catalogs() {
    let tmp = Temp::new();
    tmp.write("editor.desktop", ENTRY);
    fs::create_dir(tmp.0.path().join("Editor.app")).unwrap();
    let time = Arc::new(AtomicUsize::new(0));
    let clock = time.clone();
    let start = Instant::now();
    let apps = Apps {
        now: Arc::new(move || start + Duration::from_millis(clock.load(Ordering::Relaxed) as u64)),
        ..Apps::new(AppRoots::from_dirs(vec![tmp.0.path().to_owned()]))
    };
    let registry = Registry::new(vec![Arc::new(apps)], Arc::new(Inline::default())).unwrap();
    registry.start();
    let find = |q| registry.search_job(Query::new(q), Default::default(), 10)();
    assert_eq!(find("Editor")[0].item.plugin, PluginId("apps"));
    fs::remove_file(tmp.0.path().join("editor.desktop")).unwrap();
    fs::remove_dir(tmp.0.path().join("Editor.app")).unwrap();
    tmp.write("paint.desktop", &ENTRY.replace("Editor", "Paint"));
    fs::create_dir(tmp.0.path().join("Paint.app")).unwrap();
    for ms in [59999, 60000] {
        time.store(ms, Ordering::Relaxed);
        registry.dispatch(&Event::PanelShown);
        assert_eq!(find("Editor").len(), 1);
        assert!(find("Paint").is_empty());
    }
    time.store(60001, Ordering::Relaxed);
    registry.dispatch(&Event::PanelShown);
    assert!(find("Editor").is_empty());
    assert_eq!(find("Paint")[0].data.title, "Paint");
}

#[test]
fn dropped_job_can_retry_on_panel_shown() {
    let tmp = Temp::new();
    tmp.write("editor.desktop", ENTRY);
    fs::create_dir(tmp.0.path().join("Editor.app")).unwrap();
    let apps = Apps::new(AppRoots::from_dirs(vec![tmp.0.path().to_owned()]));
    let services = Inline {
        drop_next: true.into(),
    };
    let registry = Registry::new(vec![Arc::new(apps)], Arc::new(services)).unwrap();
    registry.start();
    let find = || registry.search_job(Query::new("Editor"), Default::default(), 10)();
    assert!(find().is_empty());
    registry.dispatch(&Event::PanelShown);
    assert_eq!(find().len(), 1);
}

#[derive(Default)]
struct Deferred {
    jobs: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    emissions: Mutex<Vec<Vec<Effect>>>,
}

impl Services for Deferred {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        self.jobs.lock().unwrap().push(job);
    }
    fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {
        assert_eq!(plugin, PluginId("apps"));
        self.emissions.lock().unwrap().push(effects);
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

fn simulate_launch(results: Vec<std::io::Result<bool>>) {
    let tmp = Temp::new();
    let path = tmp.write("org.example.app.desktop", ENTRY);
    let services = Arc::new(Deferred::default());
    let registry = Registry::new(vec![], services.clone()).unwrap();
    let host = registry.host(PluginId("apps"));
    let mut apps = Apps::new(AppRoots::from_dirs(vec![tmp.0.path().to_owned()]));
    let success = results.iter().any(|result| matches!(result, Ok(true)));
    let count = results.len();
    let expected = Arc::new(Mutex::new(["gio", "gtk-launch"].into_iter().zip(results)));
    let remaining = expected.clone();
    apps.run = Arc::new(move |cmd| {
        let (program, result) = remaining
            .lock()
            .unwrap()
            .next()
            .expect("unexpected helper call");
        assert_eq!(cmd.get_program(), program);
        result
    });

    let outcome = apps.perform(Payload("outside.desktop".into()), &host);
    assert!(
        matches!(outcome, Outcome::Done(effects) if matches!(effects.as_slice(), [Effect::Hud(msg)] if msg == "Invalid application path"))
    );
    assert!(services.jobs.lock().unwrap().is_empty());

    let outcome = apps.perform(Payload(path.to_str().unwrap().into()), &host);
    assert!(
        matches!(outcome, Outcome::Done(effects) if matches!(effects.as_slice(), [Effect::Close]))
    );
    assert!(services.emissions.lock().unwrap().is_empty());
    assert_eq!(
        expected.lock().unwrap().len(),
        count,
        "helper ran synchronously"
    );
    let mut jobs = std::mem::take(&mut *services.jobs.lock().unwrap());
    assert_eq!(jobs.len(), 1);
    jobs.pop().unwrap()();
    assert_eq!(expected.lock().unwrap().len(), 0);
    let emissions = services.emissions.lock().unwrap();
    if success {
        assert!(emissions.is_empty());
    } else {
        assert!(
            matches!(emissions.as_slice(), [effects] if matches!(effects.as_slice(), [Effect::Hud(msg)] if msg == "Could not launch Editor"))
        );
    }
}

#[test]
fn both_helpers_fail_after_close_with_app_name() {
    simulate_launch(vec![Ok(false), Ok(false)]);
}

#[tear_pbt::test]
fn launch_is_deferred() {
    use tear_pbt::prelude::*;
    let result = || gens::constant_from([Some(true), Some(false), None]);
    property((result(), result()), |_, (gio, gtk)| {
        let outcome =
            |status: Option<bool>| status.ok_or_else(|| std::io::ErrorKind::NotFound.into());
        let mut results = vec![outcome(gio)];
        if gio != Some(true) {
            results.push(outcome(gtk));
        }
        simulate_launch(results);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn slow_helper_is_reaped_without_launching_twice() {
    let elapsed = std::cell::Cell::new(Duration::from_millis(3));
    let mut reaped = false;
    let result = poll_helper(
        (),
        |_| Ok(None),
        || elapsed.get(),
        |delay| {
            assert!(delay > Duration::ZERO && delay <= Duration::from_millis(10));
            elapsed.set(elapsed.get() + delay);
        },
        |()| reaped = true,
    );
    assert_eq!(elapsed.get(), Duration::from_secs(1));
    assert!(reaped);
    simulate_launch(vec![result]);
}

#[test]
fn helper_exiting_before_deadline_allows_fallback() {
    let elapsed = std::cell::Cell::new(Duration::ZERO);
    let result = poll_helper(
        (),
        |_| Ok((elapsed.get() >= Duration::from_millis(990)).then_some(false)),
        || elapsed.get(),
        |delay| elapsed.set(elapsed.get() + delay),
        |()| panic!("try_wait already reaped the helper"),
    );
    assert_eq!(elapsed.get(), Duration::from_millis(990));
    simulate_launch(vec![result, Ok(true)]);
}

#[test]
fn failure_seen_only_after_overshot_deadline_counts_as_launched() {
    let elapsed = std::cell::Cell::new(Duration::from_millis(995));
    let mut reaped = false;
    let result = poll_helper(
        (),
        // Still running at 995 ms; by the next poll the sleep overshot to 1.2 s and it "failed".
        |_| Ok((elapsed.get() >= Duration::from_secs(1)).then_some(false)),
        || elapsed.get(),
        |_| elapsed.set(Duration::from_millis(1200)),
        |()| reaped = true,
    );
    assert!(matches!(result, Ok(true)));
    assert!(reaped);
}
