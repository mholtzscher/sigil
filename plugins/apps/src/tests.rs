use super::*;
use launcher_core::{Icon, Item, PluginId, Query, Registry, Run, Services, Shortcut};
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

#[test]
fn bundles_keep_distinct_paths_and_stop_at_bundle_boundary() {
    let tmp = Temp::new();
    for dir in [
        "Editor.app/Contents/Helper.app",
        "Utilities/Editor.app",
        "Other",
    ] {
        fs::create_dir_all(tmp.0.path().join(dir)).unwrap();
    }
    tmp.write("file.app", "");
    assert_eq!(scan::bundles(&[tmp.0.path().to_owned()]).len(), 1);
    let items = scan::bundles(&[tmp.0.path().to_owned(), tmp.0.path().join("Utilities")]);
    assert_eq!(items.len(), 2);
    for item in items {
        let path = Path::new(item.key.as_str());
        assert_eq!(item.title, "Editor");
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

fn simulate_launch(results: Vec<std::io::Result<bool>>) -> Vec<Effect> {
    let tmp = Temp::new();
    let path = tmp.write("org.example.app.desktop", ENTRY);
    let roots = AppRoots::from_dirs(vec![tmp.0.path().to_owned()]);
    let mut expected = ["gio", "gtk-launch"].into_iter().zip(results);
    let outcome = launch(&roots, &path, |cmd| {
        let (program, result) = expected.next().expect("unexpected helper call");
        assert_eq!(cmd.get_program(), program);
        result
    });
    assert!(expected.next().is_none());
    let Outcome::Done(effects) = outcome else {
        panic!("unexpected view")
    };
    effects
}

#[test]
fn gio_success_closes_without_fallback() {
    assert!(matches!(
        simulate_launch(vec![Ok(true)]).as_slice(),
        [Effect::Close]
    ));
}

#[test]
fn missing_gio_falls_back_to_gtk() {
    let missing = std::io::ErrorKind::NotFound.into();
    assert!(matches!(
        simulate_launch(vec![Err(missing), Ok(true)]).as_slice(),
        [Effect::Close]
    ));
}

#[test]
fn unsuccessful_gio_exit_falls_back_to_gtk() {
    assert!(matches!(
        simulate_launch(vec![Ok(false), Ok(true)]).as_slice(),
        [Effect::Close]
    ));
}

#[test]
fn both_helpers_fail_with_app_name_and_no_close() {
    assert!(
        matches!(simulate_launch(vec![Ok(false),Ok(false)]).as_slice(),[Effect::Hud(message)] if message.contains("Editor"))
    );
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
    assert!(matches!(
        simulate_launch(vec![result]).as_slice(),
        [Effect::Close]
    ));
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
    assert!(matches!(
        simulate_launch(vec![result, Ok(true)]).as_slice(),
        [Effect::Close]
    ));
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
