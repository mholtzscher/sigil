use super::*;
use std::path::PathBuf;
use tempfile::TempDir;

const ID: PluginId = PluginId("quicklinks");
struct Inline(PathBuf);
impl Services for Inline {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job()
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.0.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

fn registry(dir: &TempDir) -> Registry {
    let settings = serde_json::from_str(
        r#"{"links":[
        {"name":"Lookup","url":"https://example.org/?q={query}","keyword":"go","icon":"🔎"},
        {"name":"Find Docs","url":"docs://find/{query}"},
        {"name":"Twin","url":"https://first.test/{query}"},
        {"name":"Twin","url":"https://second.test/{query}"}
    ]}"#,
    )
    .unwrap();
    let r = Registry::new(
        vec![Arc::new(Quicklinks::new(settings, None))],
        Arc::new(Inline(dir.path().into())),
    )
    .unwrap();
    r.start();
    r
}
fn hits(r: &Registry, q: &str) -> Vec<Hit> {
    r.search_job(Query::new(q), Default::default(), 20)()
}
fn create(r: &Registry) -> Box<dyn View> {
    r.open(&CommandRef {
        plugin: ID,
        command: CommandId("create"),
    })
    .unwrap()
}
fn run(r: &Registry, h: &Hit, title: &str) -> Outcome {
    let action = h.data.actions.iter().find(|a| a.title == title).unwrap();
    let Run::Plugin(p) = &action.run else {
        panic!()
    };
    r.perform(&h.item, p.clone())
}
fn fields(view: &dyn View) -> Vec<Field> {
    let Screen::Form(f) = view.screen() else {
        panic!()
    };
    f.fields
}
fn save(r: &Registry, v: &mut dyn View) {
    assert!(
        matches!(v.submit(&r.host(ID)),Outcome::Done(e) if matches!(&e[..],[Effect::Hud(s),Effect::Close] if s=="Quicklink saved"))
    );
}

#[test]
fn suggestions_and_argument_form() {
    let dir = tempfile::tempdir().unwrap();
    let r = registry(&dir);
    for (q, url) in [
        ("GO a/b &é", "https://example.org/?q=a%2Fb%20%26%C3%A9"),
        ("find docs a+b-._~", "docs://find/a%2Bb-._~"),
    ] {
        let hit = hits(&r, q).remove(0);
        assert!(
            matches!(&hit.data.actions.primary().run,Run::Effect(Effect::OpenUrl(s)) if s==url)
        );
        assert_eq!(hit.data.subtitle.as_deref(), Some(url));
        let copy = hit
            .data
            .actions
            .iter()
            .find(|a| a.title == "Copy URL")
            .unwrap();
        assert_eq!(copy.shortcut, Some(Shortcut("cmd+shift+c")));
        assert!(matches!(&copy.run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some(url)));
    }
    let hit = hits(&r, "Lookup").remove(0);
    let Outcome::Push(mut v) = run(&r, &hit, "Open") else {
        panic!()
    };
    assert_eq!(fields(&*v)[0].id, "query");
    v.set_field("query", "a #".into());
    assert!(
        matches!(v.submit(&r.host(ID)),Outcome::Done(e) if matches!(&e[..],[Effect::OpenUrl(s)] if s=="https://example.org/?q=a%20%23"))
    );
}

#[test]
fn validation() {
    let dir = tempfile::tempdir().unwrap();
    let r = registry(&dir);
    let mut v = create(&r);
    v.set_field("name", "  ".into());
    v.set_field("url", "bad".into());
    v.set_field("keyword", "two words".into());
    assert!(matches!(v.submit(&r.host(ID)),Outcome::Done(e) if e.is_empty()));
    assert!(fields(&*v).iter().all(|f| f.error.is_some()));
    v.set_field("name", "New".into());
    v.set_field("url", "custom://new".into());
    v.set_field("keyword", "GO".into());
    v.submit(&r.host(ID));
    assert!(fields(&*v)[2].error.is_some());
    assert!(!r.host(ID).data_dir().join("links.json").exists());
}

#[test]
fn app_lifecycle_and_read_only_config() {
    let dir = tempfile::tempdir().unwrap();
    let r = registry(&dir);
    let mut v = create(&r);
    v.set_field("name", "Lookup".into());
    v.set_field("url", "https://local.test".into());
    v.set_field("keyword", "local".into());
    save(&r, &mut *v);
    let both = hits(&r, "Lookup");
    assert_eq!(both.len(), 2);
    let config = both
        .iter()
        .find(|h| h.item.key.as_str() == "config:0")
        .unwrap();
    assert!(matches!(&config.data.accessories[..],[Accessory::Tag(s)] if s=="Config"));
    assert_eq!(config.data.actions.len(), 2);
    assert!(matches!(&config.data.icon,Icon::Emoji(s) if s.as_ref()=="🔎"));
    let r = registry(&dir);
    let app = hits(&r, "local").remove(0);
    assert!(app.item.key.as_str().starts_with("app:"));
    assert!(
        matches!(&app.data.actions.primary().run,Run::Effect(Effect::OpenUrl(s)) if s=="https://local.test")
    );
    let Outcome::Push(mut v) = run(&r, &app, "Edit") else {
        panic!()
    };
    for (title, shortcut) in [("Edit", "cmd+e"), ("Delete", "ctrl+x")] {
        let action = app.data.actions.iter().find(|a| a.title == title).unwrap();
        assert_eq!(action.shortcut, Some(Shortcut(shortcut)));
    }
    let values = fields(&*v);
    assert_eq!(
        values
            .iter()
            .map(|f| (f.id, f.value.as_str()))
            .collect::<Vec<_>>(),
        [
            ("name", "Lookup"),
            ("url", "https://local.test"),
            ("keyword", "local")
        ]
    );
    v.set_field("name", "Renamed".into());
    save(&r, &mut *v);
    assert_eq!(hits(&r, "Renamed")[0].item, app.item);
    let r = registry(&dir);
    let edited = hits(&r, "Renamed").remove(0);
    run(&r, &edited, "Delete");
    assert!(hits(&r, "Renamed").is_empty());
    assert!(hits(&registry(&dir), "Renamed").is_empty());
}

#[test]
fn unreadable_store_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quicklinks/links.json");
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, "broken").unwrap();
    let r = registry(&dir);
    let mut v = create(&r);
    v.set_field("name", "Unsaved".into());
    v.set_field("url", "custom://new".into());
    assert!(matches!(v.submit(&r.host(ID)),Outcome::Done(e) if matches!(&e[..],[Effect::Hud(_)])));
    assert!(hits(&r, "Unsaved").is_empty());
    assert_eq!(fs::read_to_string(path).unwrap(), "broken");
}

fn assert_argument(r: &Registry, hit: &Hit, expected: &str) {
    let Outcome::Push(mut v) = run(r, hit, "Open") else {
        panic!()
    };
    v.set_field("query", "a/b".into());
    assert!(
        matches!(v.submit(&r.host(ID)),Outcome::Done(e) if matches!(e.as_slice(),[Effect::OpenUrl(url)] if url==expected))
    );
}

#[test]
fn same_name_config_templates_resolve_independently() {
    let dir = tempfile::tempdir().unwrap();
    let r = registry(&dir);
    let twins = hits(&r, "Twin");
    assert_eq!(twins.len(), 2);
    for (key, url) in [
        ("config:2", "https://first.test/a%2Fb"),
        ("config:3", "https://second.test/a%2Fb"),
    ] {
        let hit = twins.iter().find(|h| h.item.key.as_str() == key).unwrap();
        assert_argument(&r, hit, url);
    }
}

#[test]
fn template_without_keyword_uses_name_after_reload() {
    let dir = tempfile::tempdir().unwrap();
    let r = registry(&dir);
    let mut v = create(&r);
    v.set_field("name", "My Portal".into());
    v.set_field("url", "https://portal.test/{query}".into());
    save(&r, &mut *v);
    let r = registry(&dir);
    let hit = hits(&r, "My Portal").remove(0);
    let suggestion = hits(&r, "My Portal a/b").remove(0);
    assert_eq!(hit.item, suggestion.item);
    let expected = "https://portal.test/a%2Fb";
    assert!(
        matches!(&suggestion.data.actions.primary().run, Run::Effect(Effect::OpenUrl(url)) if url==expected)
    );
    assert_argument(&r, &hit, expected);
}

#[test]
fn duplicate_keywords_across_sources() {
    let dir = tempfile::tempdir().unwrap();
    let r = registry(&dir);
    let mut first = create(&r);
    first.set_field("name", "First".into());
    first.set_field("url", "https://first.test".into());
    first.set_field("keyword", "mine".into());
    save(&r, &mut *first);
    for keyword in ["MINE", "go"] {
        let mut second = create(&r);
        second.set_field("name", "Second".into());
        second.set_field("url", "https://second.test".into());
        second.set_field("keyword", keyword.into());
        assert!(matches!(second.submit(&r.host(ID)),Outcome::Done(e) if e.is_empty()));
        assert_eq!(
            fields(&*second)[2].error.as_deref(),
            Some("Keyword already in use")
        );
    }
    assert!(hits(&r, "Second").is_empty());
}

#[test]
fn failed_edit_and_delete_keep_published_link() {
    let dir = tempfile::tempdir().unwrap();
    let r = registry(&dir);
    let mut v = create(&r);
    v.set_field("name", "Original".into());
    v.set_field("url", "https://original.test".into());
    save(&r, &mut *v);
    let hit = hits(&r, "Original").remove(0);
    let version = r.catalog_version();
    let host = r.host(ID);
    let path = host.data_dir().join("links.json");
    let backup = path.with_extension("bak");
    fs::rename(&path, &backup).unwrap();
    fs::create_dir(&path).unwrap();
    let Outcome::Push(mut edit) = run(&r, &hit, "Edit") else {
        panic!()
    };
    edit.set_field("name", "Changed".into());
    for (result, message) in [
        (edit.submit(&host), "Cannot save quicklink"),
        (run(&r, &hit, "Delete"), "Cannot delete quicklink"),
    ] {
        assert!(
            matches!(result,Outcome::Done(e) if matches!(e.as_slice(),[Effect::Hud(s)] if s.starts_with(message)))
        );
    }
    assert_eq!(version, r.catalog_version());
    assert_eq!(hits(&r, "Original")[0].item, hit.item);
    assert!(hits(&r, "Changed").is_empty());
    let Outcome::Push(editor) = run(&r, &hit, "Edit") else {
        panic!()
    };
    assert_eq!(fields(&*editor)[0].value, "Original");
    fs::remove_dir(&path).unwrap();
    fs::rename(backup, path).unwrap();
    assert_eq!(hits(&registry(&dir), "Original")[0].item, hit.item);
}

struct Capture {
    dir: PathBuf,
    effects: Mutex<Vec<Effect>>,
    clipboard: Mutex<Option<String>>,
}
impl Services for Capture {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job()
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {
        assert_eq!(plugin, ID);
        self.effects.lock().unwrap().extend(effects);
    }
    fn read_clipboard_text(&self, reply: Box<dyn FnOnce(Option<String>) + Send>) {
        reply(self.clipboard.lock().unwrap().take());
    }
}
impl Capture {
    fn take(&self) -> Vec<Effect> {
        std::mem::take(&mut *self.effects.lock().unwrap())
    }
}

fn custom(dir: &TempDir, url: &str, path: Option<PathBuf>) -> (Registry, Arc<Capture>) {
    let services = Arc::new(Capture {
        dir: dir.path().into(),
        effects: Mutex::default(),
        clipboard: Mutex::default(),
    });
    let settings = Settings {
        links: vec![LinkSpec {
            name: "Portal".into(),
            keyword: Some("go".into()),
            url: url.into(),
            icon: None,
        }],
    };
    let r = Registry::new(
        vec![Arc::new(Quicklinks::new(settings, path))],
        services.clone(),
    )
    .unwrap();
    r.start();
    (r, services)
}

#[test]
fn config_round_trip() {
    use std::os::unix::fs::PermissionsExt;
    for body in [
        "[plugins.quicklinks]\nlinks = [{ name = 'Portal', url = 'https://old.test', keyword = 'go' }] # inline\n",
        "[[plugins.quicklinks.links]]\nname = 'Portal' # name\nurl = 'https://old.test'\nkeyword = 'go'\n",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let prefix = "# keep this\nhotkey   = 'alt+space' # untouched\n";
        fs::write(&path, format!("{prefix}{body}")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let (r, c) = custom(&dir, "https://old.test", Some(path.clone()));
        let hit = hits(&r, "Portal").remove(0);
        for (name, key) in [("Edit", "cmd+e"), ("Delete", "ctrl+x")] {
            assert_eq!(
                hit.data
                    .actions
                    .iter()
                    .find(|a| a.title == name)
                    .unwrap()
                    .shortcut,
                Some(Shortcut(key))
            );
        }
        let Outcome::Push(mut editor) = run(&r, &hit, "Edit") else {
            panic!()
        };
        assert_eq!(
            fields(&*editor)
                .into_iter()
                .map(|f| f.value)
                .collect::<Vec<_>>(),
            ["Portal", "https://old.test", "go"]
        );
        editor.set_field("name", "Updated".into());
        editor.set_field("url", "https://new.test".into());
        editor.set_field("keyword", "".into());
        assert!(matches!(editor.submit(&r.host(ID)),Outcome::Done(e) if e.is_empty()));
        assert!(matches!(&c.take()[..],[Effect::Hud(s),Effect::Close] if s=="Quicklink saved"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with(prefix)
                && text.contains("Updated")
                && text.contains("https://new.test")
                && !text.contains("keyword"),
            "{text}"
        );
        assert!(text.contains(if body.starts_with("[[") {
            "# name"
        } else {
            "# inline"
        }));
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let edited = hits(&r, "Updated").remove(0);
        assert!(matches!(&edited.data.icon,Icon::Favicon(url) if url=="https://new.test"));
        run(&r, &edited, "Delete");
        assert!(matches!(&c.take()[..],[Effect::Hud(s)] if s=="Quicklink deleted"));
        assert!(hits(&r, "Updated").is_empty());
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with(prefix) && !text.contains("Updated") && !text.contains("new.test"),
            "{text}"
        );
        text.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn stale_config_is_never_overwritten() {
    for (name, url) in [
        ("Changed", "https://old.test"),
        ("Portal", "https://changed.test"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let (r, c) = custom(&dir, "https://old.test", Some(path.clone()));
        let hit = hits(&r, "Portal").remove(0);
        let text = format!("[plugins.quicklinks]\nlinks=[{{name='{name}',url='{url}'}}]");
        fs::write(&path, &text).unwrap();
        let Outcome::Push(mut editor) = run(&r, &hit, "Edit") else {
            panic!()
        };
        editor.set_field("name", "New".into());
        editor.submit(&r.host(ID));
        run(&r, &hit, "Delete");
        let effects = c.take();
        assert_eq!(effects.len(), 2);
        for effect in effects {
            assert!(
                matches!(effect,Effect::Hud(s) if s=="config.toml changed — reopen the launcher")
            );
        }
        assert_eq!(fs::read_to_string(path).unwrap(), text);
        assert_eq!(hits(&r, "Portal")[0].item, hit.item);
    }
}

#[test]
fn clock_and_uuid() {
    let t=Template::parse(r#"{date}/{time}/{datetime}/{date format="%d.%m.%Y"}/{time format="%T" | raw}/{datetime format="%Y"}/{uuid}"#).unwrap();
    let result = t.expand_with(
        &[],
        "",
        || "2026-12-18T12:34:56+00:00[UTC]".parse().unwrap(),
        uuid::Uuid::nil,
    );
    assert_eq!(
        result,
        "2026-12-18/12%3A34/2026-12-18%2012%3A34/18.12.2026/12:34:56/2026/00000000-0000-0000-0000-000000000000"
    );
    let dir = tempfile::tempdir().unwrap();
    let (r, _) = custom(&dir, "https://x.test/{uuid}", None);
    let hit = hits(&r, "Portal").remove(0);
    let generate = || {
        let Outcome::Done(e) = run(&r, &hit, "Open") else {
            panic!()
        };
        let [Effect::OpenUrl(url)] = e.as_slice() else {
            panic!()
        };
        uuid::Uuid::parse_str(url.strip_prefix("https://x.test/").unwrap()).unwrap()
    };
    let a = generate();
    assert_eq!(a.get_version_num(), 4);
    assert_ne!(a, generate());
}

#[test]
fn ordered_arguments_defaults_raw_and_icons() {
    let dir = tempfile::tempdir().unwrap();
    let (r, _) = custom(
        &dir,
        r#"https://x.test/{argument name="first" default="one"}/{argument name="city" default="São Paulo"}/{argument name="first" | raw}"#,
        None,
    );
    assert!(matches!(
        r.manifests()[0].commands[0].icon,
        Icon::Symbol("link-plus")
    ));
    for (q, value) in [("Portal", "one"), ("go a+b", "a+b")] {
        let hit = hits(&r, q).remove(0);
        assert!(matches!(&hit.data.icon,Icon::Favicon(s) if s=="https://x.test"));
        let Outcome::Push(mut view) = run(&r, &hit, "Open") else {
            panic!()
        };
        let f = fields(&*view);
        assert_eq!(
            f.iter()
                .map(|f| (f.label.as_str(), f.value.as_str()))
                .collect::<Vec<_>>(),
            [("first", value), ("city", "São Paulo")]
        );
        view.set_field(f[0].id, "a+b".into());
        assert!(
            matches!(view.submit(&r.host(ID)),Outcome::Done(e) if matches!(&e[..],[Effect::OpenUrl(s)] if s=="https://x.test/a%2Bb/S%C3%A3o%20Paulo/a+b"))
        );
    }
    let (r, _) = custom(&dir, r#"https://x.test/{argument name="city"}"#, None);
    let hit = hits(&r, "go a b").remove(0);
    assert!(
        matches!(&hit.data.actions.primary().run,Run::Effect(Effect::OpenUrl(s)) if s=="https://x.test/a%20b")
    );
}

#[test]
fn clipboard_on_open_and_submit() {
    let dir = tempfile::tempdir().unwrap();
    let (r, c) = custom(&dir, "https://x.test/{clipboard}", None);
    let hit = hits(&r, "Portal").remove(0);
    for (text, expected) in [
        (None, "https://x.test/"),
        (Some("a #"), "https://x.test/a%20%23"),
    ] {
        *c.clipboard.lock().unwrap() = text.map(String::from);
        assert!(matches!(run(&r,&hit,"Open"),Outcome::Done(e) if e.is_empty()));
        assert!(matches!(&c.take()[..],[Effect::OpenUrl(url)] if url==expected));
    }
    let (r, c) = custom(&dir, "https://x.test/{query}/{clipboard | raw}", None);
    let Outcome::Push(mut view) = run(&r, &hits(&r, "Portal")[0], "Open") else {
        panic!()
    };
    view.set_field("query", "a+b".into());
    *c.clipboard.lock().unwrap() = Some("x/y".into());
    assert!(matches!(view.submit(&r.host(ID)),Outcome::Done(e) if e.is_empty()));
    assert!(matches!(&c.take()[..],[Effect::OpenUrl(url)] if url=="https://x.test/a%2Bb/x/y"));
}

#[test]
fn placeholder_errors_in_config_and_editor() {
    let dir = tempfile::tempdir().unwrap();
    for bad in [
        "{unknown}",
        "{query",
        "{argument}",
        r#"{argument name="x" default="{}""#,
        r#"{argument name="unterminated}"#,
        "{query | wrong}",
        "{date format=\"%\"}",
        "}",
    ] {
        let url = format!("https://x.test/{bad}");
        let (r, _) = custom(&dir, &url, None);
        let hit = hits(&r, "Portal").remove(0);
        assert!(matches!(hit.data.icon, Icon::Symbol("warning")));
        assert!(hit.data.subtitle.as_ref().unwrap().contains(bad));
        let mut editor = create(&r);
        editor.set_field("name", "New".into());
        editor.set_field("url", url);
        assert!(matches!(editor.submit(&r.host(ID)),Outcome::Done(e) if e.is_empty()));
        assert!(fields(&*editor)[1].error.as_ref().unwrap().contains(bad));
    }
}

#[test]
fn favicon_requires_literal_scheme_and_authority() {
    let dir = tempfile::tempdir().unwrap();
    for url in [
        r#"https://my{argument name="tenant"}.com/"#,
        "https:///example{query}.com",
        r#"https://{argument name="h"}/"#,
        "ftp://github.com/{query}",
        "{query}://github.com/",
        "https://github.com:{query}/",
    ] {
        let (r, _) = custom(&dir, url, None);
        for query in ["Portal", "go tenant"] {
            assert!(
                matches!(hits(&r, query)[0].data.icon, Icon::Symbol("link")),
                "{url}"
            );
        }
    }
    let (r, _) = custom(&dir, "https://github.com/search?q={query}", None);
    for query in ["Portal", "go rust"] {
        assert!(matches!(&hits(&r,query)[0].data.icon,Icon::Favicon(s) if s=="https://github.com"));
    }
}

#[test]
fn whitespace_after_keyword_keeps_quoted_default() {
    let dir = tempfile::tempdir().unwrap();
    let (r, _) = custom(
        &dir,
        r#"https://x.test/{argument name="term" default="a } \"{b}\""}"#,
        None,
    );
    for query in ["go ", "go \t  "] {
        let hit = hits(&r, query).remove(0);
        let Outcome::Push(view) = run(&r, &hit, "Open") else {
            panic!()
        };
        assert_eq!(fields(&*view)[0].value, r#"a } "{b}""#);
    }
}

#[test]
fn settings_schema_leaves_links_to_the_editor() {
    assert!(settings_schema().fields.is_empty());
    let defaults: Settings = serde_json::from_str("{}").unwrap();
    assert!(defaults.links.is_empty());
}
