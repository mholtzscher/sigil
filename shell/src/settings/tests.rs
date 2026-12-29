use super::*;
use crate::update::feed::Channel;
use rune::{Env, Key};
use sigil_core::{CommandId, PluginId, Registry, Services};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use store::Vault;

// Observe the first authenticated request without executing network jobs.
#[derive(Default)]
struct Probe(AtomicBool);
impl Services for Probe {
    fn spawn(&self, _: Box<dyn FnOnce() + Send>) {
        self.0.store(true, Ordering::Relaxed);
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
pub(super) fn requests(p: &dyn sigil_core::Plugin) -> bool {
    let probe = Arc::new(Probe::default());
    let id = p.manifest().id;
    let host = Registry::new(vec![], probe.clone()).unwrap().host(id);
    if id == PluginId("gif") {
        let _view = p.open(&CommandId("search"), host).unwrap();
    } else {
        assert_eq!(id, PluginId("github"));
        p.start(host);
    }
    probe.0.load(Ordering::Relaxed)
}

#[derive(Default)]
pub(super) struct Memory(Mutex<std::collections::HashMap<String, Secret>>);
impl Vault for Memory {
    fn get(&self, account: &str) -> Result<Option<Secret>, String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .and_then(store::credential))
    }
    fn put(&self, account: &str, value: Option<&str>) -> Result<(), String> {
        let mut keys = self.0.lock().unwrap();
        if let Some(value) = value {
            keys.insert(account.into(), Secret::new(value.into()));
        } else {
            keys.remove(account);
        }
        Ok(())
    }
}
pub(super) fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in("/dev/shm")
        .or_else(|_| tempfile::tempdir())
        .unwrap()
}
pub(super) fn temporary(text: &str) -> (tempfile::TempDir, Store) {
    let dir = scratch();
    let path = dir.path().join("config.toml");
    fs::write(&path, text).unwrap();
    (
        dir,
        Store {
            path: Some(path),
            vault: Arc::new(Memory::default()),
        },
    )
}
#[test]
fn save_validates_preserves_comments_and_replaces() {
    let original = "# keep\n[plugins.clipboard]\nmax_entries = 42 # limit\nignore_apps = ['app']\n";
    let (_dir, store) = temporary(original);
    let path = store.path.as_ref().unwrap();
    let schema = store::schema("clipboard");
    let save = |key, v| store.save("clipboard", &schema, key, &Change::Field(v), &[]);
    assert!(save("max_entries", V::Integer(-1)).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), original);
    let mut shell = Shell::new(
        None,
        vec![Arc::new(
            sigil_clipboard::Clipboard::new(Default::default()),
        )],
        vec![],
    );
    let version = shell.registry.catalog_version();
    let mut installed = save("max_entries", V::Integer(0))
        .unwrap()
        .install(
            &shell.registry,
            &mut desktop::Active::new(),
            &Shortcuts::default(),
        )
        .unwrap();
    shell.apply_settings(&mut installed);
    assert!(shell.registry.catalog_version() > version);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        original.replace("42", "0")
    );
    save("ignore_apps", V::List(vec![])).unwrap();
    assert!(!fs::read_to_string(path).unwrap().contains("ignore_apps"));
}
#[test]
fn github_and_gif_use_separate_keychain_accounts() {
    let (_dir, store) = temporary("");
    let cases = [
        ("github", "token", "github.token", "repo-secret"),
        ("gif", "api_key", "gif.api_key", "gif-secret"),
    ];
    for (id, key, _, value) in cases {
        let saved = store
            .save(
                id,
                &store::schema(id),
                key,
                &Change::Set(Secret::new(value.into())),
                &[],
            )
            .unwrap();
        assert_eq!(saved.replacement.unwrap().manifest().id.0, id);
    }
    let text = fs::read_to_string(store.path.as_ref().unwrap()).unwrap();
    for (id, key, account, value) in cases {
        assert!(!text.contains(key) && !text.contains(value));
        assert_eq!(store.vault.get(account).unwrap().unwrap().as_str(), value);
        assert_eq!(
            store::secret(store.vault.as_ref(), id)
                .unwrap()
                .unwrap()
                .as_str(),
            value
        );
        let saved = store
            .save(
                id,
                &store::schema(id),
                "enabled",
                &Change::Field(V::Bool(true)),
                &[],
            )
            .unwrap();
        assert!(saved.lookup_error.is_none());
        assert_eq!(saved.replacement.unwrap().manifest().id.0, id);
    }
}

#[test]
fn github_build_prefers_keychain_to_config() {
    let config = Config::parse("[plugins.github]\ntoken='fallback'");
    let settings = config.github.unwrap();
    let injected = store::github_settings(settings.clone(), Some("keychain"));
    assert_eq!(injected.token.as_deref(), Some("keychain"));
    let fallback = store::github_settings(settings, None);
    assert_eq!(fallback.token.as_deref(), Some("fallback"));
}

#[test]
fn github_startup_only_replaces_enabled_plugin_with_a_different_token() {
    let vault = Memory::default();
    let settings = Config::parse("[plugins.github]\ntoken='fallback'\norgs=['example']").github;
    assert!(desktop::github_startup(settings.clone(), &vault).is_none());
    vault.put("github.token", Some("fallback")).unwrap();
    assert!(desktop::github_startup(settings.clone(), &vault).is_none());
    vault.put("github.token", Some("keychain")).unwrap();
    assert!(desktop::github_startup(None, &vault).is_none());
    let replacement = desktop::github_startup(settings, &vault).unwrap();
    assert_eq!(replacement.token.as_deref(), Some("keychain"));
    assert_eq!(replacement.orgs, ["example"]);
}

#[test]
fn broken_github_config_is_isolated_to_its_page() {
    for invalid in [
        "refresh_minutes=4",
        "refresh_minutes=1441",
        "orgs='not-a-list'",
        "unknown=true",
    ] {
        let (_dir, store) = temporary(&format!(
            "[plugins.github]\n{invalid}\n[plugins.gif]\nlocale='US'\n"
        ));
        let (config, raw) = store.read().unwrap();
        assert!(config.github.is_none());
        assert_eq!(config.gif.as_ref().unwrap().locale.as_deref(), Some("US"));
        let prefs = Preferences::new(vec![], &config, &raw);
        assert!(prefs.pages[prefs.page_index("github")].broken.is_some());
        assert!(prefs.pages[prefs.page_index("gif")].broken.is_none());
    }
}

#[test]
fn keychain_round_trip_and_unset() {
    let (_dir, store) = temporary("[plugins.gif]\nlocale='US'\n");
    let schema = store::schema("gif");
    let save = |key, change| store.save("gif", &schema, key, &change, &[]);
    save(
        "api_key",
        Change::Set(Secret::new(" test-credential ".into())),
    )
    .unwrap();
    assert!(save("api_key", Change::Set(Secret::new("  \t ".into()))).is_err());
    let mut s = fixture();
    let index = s.index("gif", "api_key");
    s.row(index).editing = true;
    s.row(index).edit.replace_text(" ");
    s.commit(index);
    assert_eq!(s.row(index).error.as_deref(), Some(EMPTY_SECRET));
    assert_eq!(
        store.vault.get("gif.api_key").unwrap().unwrap().as_str(),
        "test-credential"
    );
    let text = fs::read_to_string(store.path.as_ref().unwrap()).unwrap();
    assert!(!text.contains("test-credential") && !text.contains("api_key"));
    save("locale", Change::Field(V::String(String::new()))).unwrap();
    save("api_key", Change::Remove).unwrap();
    assert_eq!(store.vault.get("gif.api_key").unwrap(), None);
    assert!(
        !fs::read_to_string(store.path.unwrap())
            .unwrap()
            .contains("locale")
    );
}
#[test]
fn all_controls_render_and_streamer_conceals_revealed_key() {
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    let fields = vec![
        ("Toggle test", K::Toggle, V::Bool(true)),
        ("Folder test", K::Folder, V::String(String::new())),
        (
            "Number test",
            K::Number {
                min: 0.,
                max: 10.,
                integer: false,
            },
            V::Float(1.5),
        ),
        ("List test", K::List, V::List(vec![])),
    ];
    let schema = SettingsSchema {
        fields: fields
            .into_iter()
            .map(|(label, kind, default)| SettingField {
                key: label.into(),
                label: label.into(),
                kind,
                default,
                help: String::new(),
            })
            .collect(),
    };
    rt.state.pages.push(Page::new(
        "test",
        "Test",
        "settings",
        schema,
        &Config::default(),
        &toml::Table::new(),
    ));
    for (p, labels) in [
        ("general", &["Show Sigil"][..]),
        (
            "updates",
            &[
                "Installed version",
                &format!("v{}", crate::update::running_version()),
                "Release channel",
                "Stable",
                "Dev",
                "Check automatically",
            ],
        ),
        (
            "test",
            &["Toggle test", "Folder test", "Number test", "List test"],
        ),
        ("gif", &["Stored in Keychain", "Locale", "Content filter"]),
    ] {
        rt.update(move |s, _| s.page = s.page_index(p));
        rt.frame(0.02);
        let tree = format!("{:?}", rt.accessibility_json());
        if p == "general" {
            let heading = tree.find("Plugins").unwrap();
            assert!(tree.find("Updates").unwrap() < heading);
            assert!(heading < tree.find(PLUGINS[0].1).unwrap());
        }
        for label in labels {
            assert!(tree.contains(label), "{label}");
        }
    }
    rt.update(|s, _| s.reveal(s.index("gif", "api_key")));
    rt.frame(0.02);
    assert!(format!("{:?}", rt.accessibility_json()).contains("fixture-only"));
    rt.state.set_streamer(true);
    rt.update(|s, _| s.reveal(s.index("gif", "api_key")));
    rt.frame(0.02);
    assert!(!format!("{:?}", rt.accessibility_json()).contains("fixture-only"));
}
#[test]
fn long_secret_draft_keeps_actions_inside_settings() {
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    rt.update(|s, _| {
        let index = s.index("gif", "api_key");
        s.page = index.0;
        let r = s.row(index);
        r.editing = true;
        r.edit.replace_text("k".repeat(200));
        r.changed();
    });
    rt.frame(0.02);
    let elements = rt.elements();
    let right = |e: &rune::runtime::ElementInfo| e.rect[0] + e.rect[2];
    let setting = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("setting-api_key"))
        .unwrap();
    for action in ["Cancel", "Save"] {
        let button = elements
            .iter()
            .find(|e| e.role == "button" && e.accessible_name.as_deref() == Some(action))
            .unwrap_or_else(|| panic!("no {action} button"));
        assert!(
            right(button) <= right(setting),
            "{action} {:?} overflows {:?}",
            button.rect,
            setting.rect
        );
    }
}
#[derive(Default)]
struct Shortcuts(Mutex<Vec<String>>);
impl desktop::Registrar for Shortcuts {
    fn bind(
        &self,
        _: Option<sigil_core::CommandRef>,
        key: rune::Shortcut,
    ) -> Result<rune::ShortcutId, String> {
        let mut calls = self.0.lock().unwrap();
        calls.push(format!("bind {key}"));
        if key == "ctrl+x".parse().unwrap() {
            return Err("Shortcut unavailable".into());
        }
        Ok(rune::ShortcutId(calls.len() as u32))
    }
    fn unbind(&self, id: rune::ShortcutId) -> Result<(), String> {
        self.0.lock().unwrap().push(format!("unbind {}", id.0));
        Ok(())
    }
}
#[test]
fn recorder_persists_through_registration_and_apply() {
    let (_dir, store) = temporary("");
    let path = store.path.clone().unwrap();
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    let host = Arc::new(Shortcuts::default());
    let log = host.clone();
    let mut active = desktop::Active::new();
    active.insert(None, ("alt+space".parse().unwrap(), rune::ShortcutId(90)));
    let mut panel = Shell::new(None, vec![Arc::new(crate::streamer::Sigil)], vec![]);
    rt.state.submit = Some(Box::new(move |edit| {
        let saved = edit
            .save(
                &store,
                &panel.registry.manifests(),
                &mut active,
                host.as_ref(),
            )
            .map_err(|e| e.to_string())?;
        let mut installed = saved.install(&panel.registry, &mut active, host.as_ref())?;
        panel.apply_settings(&mut installed);
        Ok(())
    }));
    rt.frame(0.);
    let main = rt.state.index("general", "hotkey");
    let command = rt.state.index("hotkeys", "sigil.settings");
    let chord = |c: char| rune::KeyEvent {
        key: Key::Text(c.into()),
        mods: rune::Mods::CTRL,
    };
    macro_rules! record {
        ($index:expr,$key:expr) => {{
            rt.update(move |s, _| {
                s.page = $index.0;
                s.recording = Some($index);
            });
            rt.key($key);
            rt.frame(0.02);
        }};
    }
    record!(main, Key::Backspace.into());
    assert_eq!(rt.state.recording, Some(main));
    record!(main, Key::Escape.into());
    assert!(rt.state.recording.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "");
    record!(main, chord('g'));
    let read = || fs::read_to_string(&path).unwrap();
    assert_eq!(Config::parse(&read()).hotkey, "ctrl+g");
    assert_eq!(*log.0.lock().unwrap(), ["bind ctrl+g", "unbind 90"]);
    let previous = read();
    record!(main, chord('x'));
    assert_eq!(
        rt.state.row(main).error.as_deref(),
        Some("Shortcut unavailable")
    );
    assert_eq!(read(), previous);
    assert_eq!(log.0.lock().unwrap().len(), 3);
    record!(command, chord('g'));
    assert!(
        rt.state
            .row(command)
            .error
            .as_ref()
            .unwrap()
            .contains("Show Sigil")
    );
    assert_eq!(read(), previous);
    record!(command, chord('k'));
    assert_eq!(Config::parse(&read()).hotkeys["sigil.settings"], "ctrl+k");
    record!(command, Key::Backspace.into());
    assert_eq!(Config::parse(&read()).hotkeys["sigil.settings"], "");
    assert_eq!(log.0.lock().unwrap().last().unwrap(), "unbind 4");
}
#[test]
fn section_names_in_unknown_keys_do_not_trigger_repairs() {
    let text = "\"[plugins.clipboard]\" = true\n[plugins.clipboard]\nignore_apps=['private']\n";
    let (_dir, store) = temporary(text);
    assert!(store::broken(&Config::parse(text), "clipboard").is_none());
    store
        .save(
            "clipboard",
            &store::schema("clipboard"),
            "max_entries",
            &Change::Field(V::Integer(15)),
            &[],
        )
        .unwrap();
    assert_eq!(store.read().unwrap().0.clipboard.ignore_apps, ["private"]);
}
#[test]
fn malformed_builtins_show_banner_and_repair() {
    let (_dir, store) = temporary("hotkeys = 123\nhotkey = ''\n[updates]\nchannel = 1\n");
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    for (page, key, spec) in [
        ("hotkeys", "sigil.settings", "ctrl+p"),
        ("general", "hotkey", "ctrl+o"),
        ("updates", "channel", "dev"),
    ] {
        let (config, raw) = store.read().unwrap();
        rt.state = Preferences::new(fixture().manifests, &config, &raw);
        rt.state.page = rt.state.page_index(page);
        assert!(rt.state.pages[rt.state.page].broken.is_some());
        if page == "updates" {
            rt.frame(0.);
            let tree = format!("{:?}", rt.accessibility_json());
            assert!(tree.contains("[updates] channel must be a string"));
            assert!(tree.contains("Showing defaults. Save a setting to repair this section."));
            assert_eq!(
                rt.state.row(rt.state.index(page, "channel")).value,
                V::String("stable".into())
            );
            assert_eq!(
                rt.state.row(rt.state.index(page, "check")).value,
                V::Bool(true)
            );
        }
        store
            .save(
                page,
                &rt.state.pages[rt.state.page].schema,
                key,
                &Change::Field(V::String(spec.into())),
                &rt.state.manifests,
            )
            .unwrap();
        assert!(store::broken(&store.read().unwrap().0, page).is_none());
    }
    let config = store.read().unwrap().0;
    assert_eq!(config.hotkey, "ctrl+o");
    assert_eq!(config.hotkeys["sigil.settings"], "ctrl+p");
    assert_eq!(config.updates.channel, Channel::Dev);
}
#[test]
fn update_saves_reach_the_running_shell() {
    for check_first in [false, true] {
        let original = concat!(
            "# keep\nhotkey = 'alt+k'\n[updates]\n",
            "channel = \"stable\" # track\ncheck = true # automatic\n",
        );
        let (_dir, store) = temporary(original);
        let mut shell = Shell::new(None, vec![], vec![]);
        let mut edits = [
            ("channel", V::String("dev".into())),
            ("check", V::Bool(false)),
        ];
        if check_first {
            edits.reverse();
        }
        for (key, v) in edits {
            let saved = store
                .save(
                    "updates",
                    &store::schema("updates"),
                    key,
                    &Change::Field(v.clone()),
                    &[],
                )
                .unwrap();
            assert!(saved.replacement.is_none());
            let mut installed = saved
                .install(
                    &shell.registry,
                    &mut desktop::Active::new(),
                    &Shortcuts::default(),
                )
                .unwrap();
            shell.apply_settings(&mut installed);
            let (config, raw) = store.read().unwrap();
            assert_eq!(shell.updates.settings, config.updates);
            let mut s = Preferences::new(vec![], &config, &raw);
            assert_eq!(s.row(s.index("updates", key)).value, v);
        }
        assert_eq!(shell.updates.settings.channel, Channel::Dev);
        assert!(!shell.updates.settings.check);
        assert_eq!(
            fs::read_to_string(store.path.unwrap()).unwrap(),
            original.replace("stable", "dev").replace("true", "false")
        );
    }
}
#[test]
fn list_entry_contains_comma() {
    let (_dir, store) = temporary("");
    let path = store.path.clone().unwrap();
    let mut s = fixture();
    let index = s.index("scripts", "extra_dirs");
    s.submit = Some(Box::new(move |edit| {
        store
            .save(edit.page, &edit.schema, &edit.key, &edit.change, &[])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }));
    let entry = "/tmp/files, more";
    s.row(index).entries.push(TextEdit::new(entry));
    s.row(index).dirty = true;
    s.commit(index);
    let text = fs::read_to_string(path).unwrap();
    let s = Preferences::new(
        vec![],
        &Config::parse(&text),
        &toml::from_str(&text).unwrap(),
    );
    let (p, i) = s.index("scripts", "extra_dirs");
    let entries = &s.pages[p].rows[i].entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].text, entry);
}
#[test]
fn broken_quicklinks_explains_manual_repair() {
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    rt.state = Preferences::new(
        vec![],
        &Config::parse("[plugins.quicklinks]\nlinks=42"),
        &toml::Table::new(),
    );
    rt.state.page = rt.state.page_index("quicklinks");
    rt.frame(0.);
    let tree = format!("{:?}", rt.accessibility_json());
    assert!(tree.contains("Reveal config.toml") && tree.contains("Repair [plugins.quicklinks]"));
    assert!(!tree.contains("Showing defaults"));
}
#[test]
fn broken_section_shows_defaults_and_can_be_repaired() {
    let text = "[plugins.clipboard]\nmax_entries='bad'\n";
    let (_dir, store) = temporary(text);
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    rt.state = Preferences::new(vec![], &Config::parse(text), &toml::from_str(text).unwrap());
    rt.state.page = rt.state.page_index("clipboard");
    rt.frame(0.);
    assert!(format!("{:?}", rt.accessibility_json()).contains("Showing defaults"));
    assert_eq!(
        rt.state
            .row(rt.state.index("clipboard", "max_entries"))
            .value,
        V::Integer(0)
    );
    let saved = store
        .save(
            "clipboard",
            &store::schema("clipboard"),
            "max_entries",
            &Change::Field(V::Integer(5)),
            &[],
        )
        .unwrap();
    assert!(saved.config.errors.is_empty());
}

#[test]
fn repaired_plugin_restores_command_with_override() {
    let text = "[hotkeys]\n'gif.search'='ctrl+g'\n[plugins.gif]\ncontent_filter='bad'\n";
    let (_dir, store) = temporary(text);
    let mut config = Config::parse(text);
    let disabled = store::plugin(&mut config, "gif", None);
    let mut panel = Shell::new(None, vec![disabled], vec![]);
    let mut s = Preferences::new(panel.registry.manifests(), &config, &toml::Table::new());
    assert!(s.pages[s.page_index("hotkeys")].rows.is_empty());
    let saved = store
        .save(
            "gif",
            &store::schema("gif"),
            "content_filter",
            &Change::Field(V::String("high".into())),
            &[],
        )
        .unwrap();
    let (config, _) = store.read().unwrap();
    let mut installed = saved
        .install(
            &panel.registry,
            &mut desktop::Active::new(),
            &Shortcuts::default(),
        )
        .unwrap();
    panel.apply_settings(&mut installed);
    s.refresh_commands(panel.registry.manifests(), &config);
    assert_eq!(
        display(&s.row(s.index("hotkeys", "gif.search")).value),
        "ctrl+g"
    );
}

#[test]
fn unavailable_vault_preserves_legacy_fallback() {
    struct Unavailable;
    impl Vault for Unavailable {
        fn get(&self, _: &str) -> Result<Option<Secret>, String> {
            Err("Unavailable".into())
        }
        fn put(&self, _: &str, _: Option<&str>) -> Result<(), String> {
            Err("Unavailable".into())
        }
    }
    let original = "[plugins.gif]\napi_key='legacy'\n";
    let (_dir, mut store) = temporary(original);
    store.vault = Arc::new(Unavailable);
    assert!(
        store
            .save(
                "gif",
                &store::schema("gif"),
                "api_key",
                &Change::Remove,
                &[]
            )
            .is_err()
    );
    assert_eq!(fs::read_to_string(store.path.unwrap()).unwrap(), original);
}

#[test]
fn failed_config_edit_restores_previous_credential() {
    let (_dir, store) = temporary("[invalid");
    store.vault.put("gif.api_key", Some("old")).unwrap();
    let result = store.save(
        "gif",
        &store::schema("gif"),
        "api_key",
        &Change::Set(Secret::new("next".into())),
        &[],
    );
    assert!(matches!(result, Err(SaveError::Parse)));
    assert_eq!(
        store.vault.get("gif.api_key").unwrap().unwrap().as_str(),
        "old"
    );
}

#[test]
fn credential_rebuild_does_not_read_after_put() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Default)]
    struct Flaky {
        memory: Memory,
        reads: AtomicUsize,
    }
    impl Vault for Flaky {
        fn get(&self, account: &str) -> Result<Option<Secret>, String> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            if self.memory.get(account)?.is_some() {
                Err("Temporary lookup failure".into())
            } else {
                Ok(None)
            }
        }
        fn put(&self, account: &str, value: Option<&str>) -> Result<(), String> {
            self.memory.put(account, value)
        }
    }
    let (_dir, mut store) = temporary("[plugins.gif]\napi_key='legacy'\n");
    let vault = Arc::new(Flaky::default());
    store.vault = vault.clone();
    let schema = store::schema("gif");
    let saved = store
        .save(
            "gif",
            &schema,
            "api_key",
            &Change::Set(Secret::new(" submitted ".into())),
            &[],
        )
        .unwrap();
    assert!(saved.replacement.is_some() && saved.lookup_error.is_none());
    assert_eq!(vault.reads.load(Ordering::Relaxed), 1);
    assert_eq!(
        vault.memory.get("gif.api_key").unwrap().unwrap().as_str(),
        "submitted"
    );
    let later = store
        .save(
            "gif",
            &schema,
            "locale",
            &Change::Field(V::String("US".into())),
            &[],
        )
        .unwrap();
    assert_eq!(
        later.lookup_error.as_deref(),
        Some("Temporary lookup failure")
    );
}

#[test]
fn credential_completion_leaves_new_draft_intact() {
    let mut s = fixture();
    let key = s.index("gif", "api_key");
    s.row(key).editing = true;
    s.row(key).edit.replace_text("first");
    let pending = s.begin_save(key);
    s.row(key).edit.replace_text("later");
    s.row(key).changed();
    s.saved(key, pending, V::Bool(true), Ok(()));
    let r = s.row(key);
    assert_eq!(r.edit.text, "later");
    assert!(r.editing && r.dirty && r.pending.is_none());
}

#[test]
fn reload_protects_drafts_pending_edits_and_reused_row_revisions() {
    let mut s = fixture();
    let key = s.index("gif", "api_key");
    let count = s.index("clipboard", "max_entries");
    let snapshot = s.reload_snapshot();
    let pending = s.begin_save(count);
    s.row(key).editing = true;
    s.row(key).edit.replace_text("draft");
    s.row(key).changed();
    let disk = "[plugins.clipboard]\nmax_entries=42\n";
    let config = Config::parse(disk);
    let raw = toml::from_str(disk).unwrap();
    s.merge_reload(snapshot, &config, &raw);
    assert_eq!(s.row(key).edit.text, "draft");
    assert_eq!(s.row(count).pending, Some(pending.input));
    let during = s.reload_snapshot();
    s.merge_reload(during, &config, &raw);
    s.saved(count, pending, V::Integer(12), Ok(()));
    assert_eq!(s.row(count).value, V::Integer(12));
    s.merge_reload(s.reload_snapshot(), &config, &raw);
    assert_eq!(s.row(count).value, V::Integer(42));
    let next = s.begin_save(count);
    assert_eq!(pending.input, next.input);
    assert_ne!(pending.page, next.page);
    s.saved(count, pending, V::Integer(12), Ok(()));
    assert_eq!(s.row(count).value, V::Integer(42));
    s.saved(count, next, V::Integer(99), Ok(()));
    assert_eq!(s.row(count).value, V::Integer(99));
}

#[test]
fn clipboard_toggle_updates_search_capture_and_shortcuts() {
    let (_dir, store) = temporary("[hotkeys]\n'clipboard.history'='ctrl+shift+v'\n");
    let (mut config, raw) = store.read().unwrap();
    let plugin = store::plugin(&mut config, "clipboard", None);
    let mut panel = Shell::new(None, vec![plugin], vec![]);
    panel.registry.start();
    let mut prefs = Preferences::new(panel.registry.manifests(), &config, &raw);
    let host = Shortcuts::default();
    let mut active = desktop::Active::new();
    desktop::read_and_reconcile(&store, &mut active, &host, &prefs.manifests)
        .unwrap()
        .bindings
        .unwrap();
    let cmd = config
        .bindings(&prefs.manifests)
        .into_iter()
        .find(|(cmd, _)| cmd.command.0 == "history")
        .unwrap()
        .0;
    let original = active[&Some(cmd)].1;
    for (key, value, enabled) in [
        ("enabled", V::Bool(false), false),
        ("max_age_days", V::Integer(5), false),
        ("enabled", V::Bool(true), true),
    ] {
        let before = host.0.lock().unwrap().len();
        let saved = store
            .save(
                "clipboard",
                &store::schema("clipboard"),
                key,
                &Change::Field(value),
                &prefs.manifests,
            )
            .unwrap();
        let (config, _) = store.read().unwrap();
        let mut installed = saved.install(&panel.registry, &mut active, &host).unwrap();
        panel.apply_settings(&mut installed);
        prefs.refresh_commands(panel.registry.manifests(), &config);
        assert_eq!(panel.capture_enabled, enabled);
        assert_eq!(!prefs.manifests[0].commands.is_empty(), enabled);
        assert_eq!(
            !prefs.pages[prefs.page_index("hotkeys")].rows.is_empty(),
            enabled
        );
        assert_eq!(active.contains_key(&Some(cmd)), enabled);
        let hits = panel.registry.search_job(
            sigil_core::Query::new("Clipboard History"),
            crate::fixture::scores(),
            100,
        )();
        assert_eq!(!hits.is_empty(), enabled);
        let calls = host.0.lock().unwrap();
        match (key, enabled) {
            ("enabled", false) => assert_eq!(&calls[before..], [format!("unbind {}", original.0)]),
            ("enabled", true) => assert_eq!(&calls[before..], ["bind ctrl+shift+v"]),
            _ => assert_eq!(before, calls.len()),
        }
    }
    assert_eq!(active[&Some(cmd)].0, "ctrl+shift+v".parse().unwrap());
    assert_eq!(
        display(&prefs.row(prefs.index("hotkeys", "clipboard.history")).value),
        "ctrl+shift+v"
    );
    assert_eq!(store.read().unwrap().0.clipboard.max_age_days, 5);
}

#[test]
fn processes_switch_controls_kill_command() {
    let mut config = Config::default();
    let plugins = desktop_plugins(&mut config);
    let processes = plugins
        .iter()
        .map(|p| p.manifest())
        .find(|m| m.id.0 == "processes")
        .unwrap();
    let mut prefs = Preferences::new(vec![processes], &config, &toml::Table::new());
    let index = prefs.index("processes", "enabled");
    assert_eq!(prefs.pages[index.0].rows.len(), 1);
    assert_eq!(prefs.row(index).value, V::Bool(true));
    let (_dir, store) = temporary("");
    for enabled in [false, true] {
        let saved = store
            .save(
                "processes",
                &store::schema("processes"),
                "enabled",
                &Change::Field(V::Bool(enabled)),
                &prefs.manifests,
            )
            .unwrap();
        let manifest = saved.replacement.unwrap().manifest();
        prefs.refresh_commands(vec![manifest], &saved.config);
        let commands = &prefs.pages[prefs.page_index("hotkeys")].schema.fields;
        if enabled {
            assert_eq!(commands[0].key, "processes.kill");
            assert_eq!(commands[0].label, "Kill Process");
        } else {
            assert!(commands.is_empty());
        }
    }
}

#[test]
fn disabled_at_startup_keeps_only_sigil_active() {
    let text = PLUGINS
        .iter()
        .map(|(id, _, _)| format!("[plugins.{id}]\nenabled=false\n"))
        .collect::<String>();
    let mut config = Config::parse(&text);
    let plugins = desktop_plugins(&mut config);
    let manifests = plugins.iter().map(|p| p.manifest()).collect::<Vec<_>>();
    assert!(!config.capture_enabled(&manifests));
    let prefs = Preferences::new(manifests.clone(), &config, &toml::Table::new());
    for (id, _, _) in PLUGINS {
        let m = manifests.iter().find(|m| m.id.0 == id).unwrap();
        assert!(m.commands.is_empty() && m.subscriptions.is_empty());
        assert_eq!(
            prefs.pages[prefs.page_index(id)].rows[0].value,
            V::Bool(false)
        );
    }
    assert!(
        manifests
            .iter()
            .any(|m| m.id.0 == "sigil" && !m.commands.is_empty())
    );
}

#[tear_pbt::test]
fn calendar_config_round_trips_switch_and_reset() {
    use tear_pbt::prelude::*;

    let initial = gens::constant_from([
        "",
        "calendar = []",
        "calendar = { enabled = 'true' }",
        "[plugins.calendar]\nunused = true",
        "[plugins.calendar]\nenabled = true",
    ]);
    let report = property(
        (initial, gens::vec(gens::bool(), 1..=5)),
        |_, (section, edits)| {
            let (dir, store) = temporary(&format!(
                "[plugins]\napps = {{ enabled = false }}\n{section}\n"
            ));
            let schema = store::schema("calendar");
            let [switch, reminder] = schema.fields.as_slice() else {
                panic!("expected a switch and a reminder choice")
            };
            assert_eq!(switch.key, "enabled");
            assert_eq!(switch.default, V::Bool(false));
            assert_eq!(reminder.key, "reminder_seconds");
            assert_eq!(reminder.default, V::String("60".into()));
            for value in edits
                .into_iter()
                .map(V::Bool)
                .chain([V::Bool(true), switch.default.clone()])
            {
                let enabled = value == V::Bool(true);
                let (before, _) = store.read().unwrap();
                let saved = store
                    .save("calendar", &schema, "enabled", &Change::Field(value), &[])
                    .unwrap();
                assert_eq!(
                    saved.repaired.is_some(),
                    before.section_errors.contains_key("calendar")
                );
                assert!(saved.calendar_changed);
                assert_eq!(
                    saved.calendar_prompt,
                    enabled && !before.enabled("calendar")
                );
                assert_eq!(saved.config.calendar_reminder_seconds, Some(60));
                assert_eq!(saved.config.enabled("calendar"), enabled);
                assert_eq!(saved.config.calendar.is_some(), enabled);
                let manifest = saved.replacement.unwrap().manifest();
                assert_eq!(manifest.id, sigil_calendar::ID);
                assert_eq!(
                    manifest
                        .subscriptions
                        .contains(&sigil_core::Topic::PanelShown),
                    enabled
                );
                assert!(manifest.commands.is_empty());
                let (config, raw) = store.read().unwrap();
                assert!(config.errors.is_empty());
                assert_eq!(config.enabled("calendar"), enabled);
                assert!(!config.enabled("apps"));
                let table = raw["plugins"]["calendar"].as_table().unwrap();
                assert_eq!(table.len(), usize::from(enabled));
                assert_eq!(
                    table.get("enabled"),
                    enabled.then_some(&toml::Value::Boolean(true))
                );
                let prefs = Preferences::new(vec![manifest], &config, &raw);
                assert_eq!(
                    prefs.pages[prefs.page_index("calendar")].rows[0].value,
                    V::Bool(enabled)
                );
                assert_eq!(
                    prefs.pages[prefs.page_index("calendar")].rows[1].value,
                    V::String("60".into())
                );
                assert!(table.get("reminder_seconds").is_none());
                assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs", report.runs);
}

#[tear_pbt::test]
fn calendar_reminder_edits_round_trip_without_prompting() {
    use tear_pbt::prelude::*;

    let order = gens::vec(gens::usize_range(0..=6), 1..=7);
    let report = property((order, gens::bool()), |_, (order, start_enabled)| {
        let initial = if start_enabled {
            "[plugins.calendar]\nenabled = true\n"
        } else {
            "[plugins.calendar]\n"
        };
        let (dir, store) = temporary(initial);
        let schema = store::schema("calendar");
        let check = |saved: &store::Saved,
                     stored: &str,
                     seconds: Option<u64>,
                     enabled: bool,
                     prompt: bool| {
            assert!(saved.calendar_changed);
            assert_eq!(saved.calendar_prompt, prompt);
            assert_eq!(saved.config.calendar_reminder_seconds, seconds);
            assert_eq!(saved.config.enabled("calendar"), enabled);
            assert_eq!(saved.config.calendar.is_some(), enabled);
            if enabled {
                assert_eq!(
                    saved.config.calendar.clone().unwrap().reminder_seconds,
                    seconds
                );
            }
            let (config, raw) = store.read().unwrap();
            assert!(config.errors.is_empty());
            assert_eq!(config.calendar_reminder_seconds, seconds);
            let table = raw["plugins"]["calendar"].as_table().unwrap();
            if stored == "60" {
                assert!(table.get("reminder_seconds").is_none());
            } else {
                assert_eq!(
                    table.get("reminder_seconds"),
                    Some(&toml::Value::String(stored.into()))
                );
            }
            let prefs = Preferences::new(vec![], &config, &raw);
            assert_eq!(
                prefs.pages[prefs.page_index("calendar")].rows[1].value,
                V::String(stored.into())
            );
        };
        let mut enabled = start_enabled;
        let mut last = ("60", Some(60));
        for &index in &order {
            let (stored, _, seconds) = crate::config::CALENDAR_REMINDER_OPTIONS[index];
            last = (stored, seconds);
            let saved = store
                .save(
                    "calendar",
                    &schema,
                    "reminder_seconds",
                    &Change::Field(V::String(stored.into())),
                    &[],
                )
                .unwrap();
            check(&saved, stored, seconds, enabled, false);
        }
        for enable in [false, true, false, true] {
            let was = enabled;
            let saved = store
                .save(
                    "calendar",
                    &schema,
                    "enabled",
                    &Change::Field(V::Bool(enable)),
                    &[],
                )
                .unwrap();
            enabled = enable;
            check(&saved, last.0, last.1, enabled, enable && !was);
        }
        let saved = store
            .save(
                "calendar",
                &schema,
                "reminder_seconds",
                &Change::Field(V::String("60".into())),
                &[],
            )
            .unwrap();
        check(&saved, "60", Some(60), true, false);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs", report.runs);
}

#[test]
fn switch_replaces_non_table_plugin_sections() {
    for enabled in [false, true] {
        let (_dir, store) = temporary("[plugins]\nclipboard = []\n");
        let saved = store
            .save(
                "clipboard",
                &store::schema("clipboard"),
                "enabled",
                &Change::Field(V::Bool(enabled)),
                &[],
            )
            .unwrap();
        let (config, raw) = store.read().unwrap();
        assert!(config.errors.is_empty());
        assert_eq!(config.enabled("clipboard"), enabled);
        let section = raw["plugins"]["clipboard"].as_table().unwrap();
        if enabled {
            assert!(section.is_empty());
        } else {
            assert_eq!(section.len(), 1);
            assert_eq!(section["enabled"].as_bool(), Some(false));
        }
        let manifest = saved.replacement.unwrap().manifest();
        assert_eq!(config.capture_enabled(&[manifest]), enabled);
    }
}

#[test]
fn switch_preserves_broken_sections_and_their_banners() {
    for (id, field) in [
        ("quicklinks", "links=[{name='unfinished'}]"),
        ("clipboard", "max_entries='many'"),
    ] {
        let text = format!("[plugins.{id}]\n{field}\n");
        let (_dir, store) = temporary(&text);
        let (config, raw) = store.read().unwrap();
        let mut s = Preferences::new(vec![], &config, &raw);
        let index = s.index(id, "enabled");
        let revision = s.begin_save(index);
        let saved = store
            .save(
                id,
                &store::schema(id),
                "enabled",
                &Change::Field(V::Bool(false)),
                &[],
            )
            .unwrap();
        let manifest = saved.replacement.unwrap().manifest();
        assert!(manifest.commands.is_empty() && manifest.subscriptions.is_empty());
        s.apply_save(
            index,
            revision,
            V::Bool(false),
            &saved.config,
            saved.repaired.as_ref(),
        );
        assert_eq!(s.row(index).value, V::Bool(false));
        assert_eq!(
            s.pages[index.0].broken.as_ref(),
            Some(&config.section_errors[id])
        );
        assert!(
            fs::read_to_string(store.path.as_ref().unwrap())
                .unwrap()
                .contains(field)
        );
        assert!(!store.read().unwrap().0.enabled(id));
    }
}

#[test]
fn repairing_switch_restores_preserved_fields_except_drafts() {
    let (_dir, store) =
        temporary("[plugins.clipboard]\nenabled=1\nmax_age_days=5\nmax_entries=42\n");
    let (config, raw) = store.read().unwrap();
    let mut s = Preferences::new(vec![], &config, &raw);
    let index = s.index("clipboard", "enabled");
    let age = s.index("clipboard", "max_age_days");
    let count = s.index("clipboard", "max_entries");
    let revision = s.begin_save(index);
    s.row(count).edit.replace_text("12");
    s.row(count).changed();
    let saved = store
        .save(
            "clipboard",
            &store::schema("clipboard"),
            "enabled",
            &Change::Field(V::Bool(true)),
            &[],
        )
        .unwrap();
    s.apply_save(
        index,
        revision,
        V::Bool(true),
        &saved.config,
        saved.repaired.as_ref(),
    );
    assert!(s.pages[index.0].broken.is_none());
    assert_eq!(s.row(age).value, V::Integer(5));
    assert_eq!(s.row(age).edit.text, "5");
    assert_eq!(s.row(count).edit.text, "12");
    assert!(s.row(count).dirty);
    assert_eq!(store.read().unwrap().0.clipboard.max_entries, Some(42));
}

#[test]
fn disabled_commands_reserve_only_their_effective_shortcuts() {
    for (overrides, reserved) in [
        ("", "cmd+alt+v"),
        (
            "[hotkeys]\n'clipboard.history'='ctrl+shift+v'\n",
            "ctrl+shift+v",
        ),
    ] {
        let text = format!("{overrides}[plugins.clipboard]\nenabled=false\n");
        let (_dir, store) = temporary(&text);
        let (mut config, raw) = store.read().unwrap();
        let manifests = vec![
            store::plugin(&mut config, "clipboard", None).manifest(),
            Manifest::new("other", "Other").command(sigil_core::Command::view("open", "Open")),
        ];
        let mut s = Preferences::new(manifests.clone(), &config, &raw);
        let index = s.index("hotkeys", "other.open");
        assert_eq!(s.pages[index.0].rows.len(), 1);
        assert!(config.bindings(&manifests).is_empty());
        let value = V::String(reserved.into());
        s.save(index, value.clone());
        assert!(
            s.row(index)
                .error
                .as_deref()
                .unwrap()
                .contains("Clipboard History")
        );
        let host = Shortcuts::default();
        let edit = desktop::Edit {
            page: "hotkeys",
            schema: s.pages[index.0].schema.clone(),
            key: "other.open".into(),
            change: Change::Field(value),
        };
        assert!(
            matches!(edit.save(&store,&manifests,&mut desktop::Active::new(),&host),Err(SaveError::Edit(e)) if e.contains("Clipboard History"))
        );
        assert!(host.0.lock().unwrap().is_empty());
        if !overrides.is_empty() {
            s.save(index, V::String("cmd+alt+v".into()));
            assert!(s.row(index).error.is_none());
        }
    }
}

#[test]
fn manage_button_opens_quicklinks_manager() {
    use sigil_core::{Command, CommandId, CommandRef, Host, Plugin, PluginId, View};
    #[derive(Default)]
    struct Quicklinks(Mutex<Option<CommandRef>>);
    impl Plugin for Quicklinks {
        fn manifest(&self) -> Manifest {
            Manifest::new("quicklinks", "Quicklinks")
                .command(Command::view("create", "Create"))
                .command(Command::view("manage", "Manage"))
        }
        fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
            *self.0.lock().unwrap() = Some(CommandRef {
                plugin: host.plugin(),
                command: *cmd,
            });
            Some(Box::<crate::tests::PopView>::default())
        }
    }
    let (_dir, store) = temporary("");
    let plugin = Arc::new(Quicklinks::default());
    let shell = Shell::new(None, vec![plugin.clone()], vec![]);
    let registry = shell.registry.clone();
    let panel = App::new(crate::spec()).with_state(shell);
    let window = app();
    let native = Native::for_test(panel.handle(), window.handle(), registry, store);
    let mut panel = panel.headless_runtime(crate::SIZE, Env::new(true, 1.));
    let mut rt = window.headless_runtime(SIZE, Env::new(true, 1.));
    rt.state.native = Some(native);
    rt.state.page = rt.state.page_index("quicklinks");
    rt.frame(0.);
    rt.click_by_role("button", "Manage in Sigil");
    rt.frame(0.02);
    panel.frame(0.02);
    assert_eq!(
        *plugin.0.lock().unwrap(),
        Some(CommandRef {
            plugin: PluginId("quicklinks"),
            command: CommandId("manage")
        })
    );
}

#[test]
fn aws_settings_validate_persist_and_replace_live_plugin() {
    let (_dir, store) = temporary("");
    let schema = store::schema("aws");
    assert_eq!(
        schema
            .fields
            .iter()
            .map(|f| f.key.as_str())
            .collect::<Vec<_>>(),
        ["enabled", "start_url", "region", "default_console_region"]
    );
    let plugin = store::plugin(&mut Config::default(), "aws", None);
    let mut panel = Shell::new(None, vec![plugin], vec![]);
    panel.registry.start();
    let mut active = desktop::Active::new();
    let host = Shortcuts::default();
    for (key, value) in [
        ("enabled", V::Bool(false)),
        ("enabled", V::Bool(true)),
        (
            "start_url",
            V::String("https://acme.awsapps.com/start".into()),
        ),
        ("region", V::String("us-east-1".into())),
        ("default_console_region", V::String("eu-west-1".into())),
    ] {
        let version = panel.registry.catalog_version();
        let saved = store
            .save(
                "aws",
                &schema,
                key,
                &Change::Field(value.clone()),
                &panel.registry.manifests(),
            )
            .unwrap();
        let mut installed = saved.install(&panel.registry, &mut active, &host).unwrap();
        panel.apply_settings(&mut installed);
        assert!(panel.registry.catalog_version() > version);
        let manifest = &panel.registry.manifests()[0];
        assert_eq!(manifest.id, PluginId("aws"));
        assert_eq!(
            manifest.commands.iter().any(|c| c.id == CommandId("sync")),
            value != V::Bool(false)
        );
    }
    let (config, _) = store.read().unwrap();
    assert!(config.enabled("aws"));
    let aws = config.aws.unwrap();
    assert_eq!(
        aws.start_url.as_deref(),
        Some("https://acme.awsapps.com/start")
    );
    assert_eq!(aws.region.as_deref(), Some("us-east-1"));
    assert_eq!(aws.default_console_region.as_deref(), Some("eu-west-1"));
    let path = store.path.as_ref().unwrap();
    let before = fs::read(path).unwrap();
    for key in ["start_url", "region", "default_console_region"] {
        assert!(
            store
                .save(
                    "aws",
                    &schema,
                    key,
                    &Change::Field(V::String("invalid".into())),
                    &panel.registry.manifests()
                )
                .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), before);
    }
}
