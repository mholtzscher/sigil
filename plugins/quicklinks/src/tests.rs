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
        vec![Arc::new(Quicklinks::new(settings))],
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
