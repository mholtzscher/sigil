use super::*;
use sigil_core::{CommandRef, PluginId, Registry, Run, Services};
use std::path::PathBuf;
use tempfile::TempDir;

const ID: PluginId = PluginId("emoji");

#[test]
fn schema_matches_toml_settings() {
    use sigil_core::settings::{set_value, validate};

    let schema = settings_schema();
    let [field] = schema.fields.as_slice() else {
        panic!("expected one setting")
    };
    assert_eq!(field.key, "skin_tone");
    let FieldKind::Choice(choices) = &field.kind else {
        panic!("expected a choice")
    };
    assert_eq!(choices.len(), 6);
    assert!(choices.iter().all(|(_, label)| !label.trim().is_empty()));

    let parse = |value: &SettingValue| {
        validate(&schema, &field.key, value).unwrap();
        let mut section = toml_edit::Table::new();
        set_value(&mut section, &field.key, value);
        toml_edit::de::from_str::<Settings>(&section.to_string()).unwrap()
    };
    let glyph = emojis::get("👍").unwrap();
    assert_eq!(
        parse(&field.default).skin_tone.apply(glyph).as_str(),
        Settings::default().skin_tone.apply(glyph).as_str()
    );
    for (value, expected) in [
        ("default", "👍"),
        ("light", "👍🏻"),
        ("medium-light", "👍🏼"),
        ("medium", "👍🏽"),
        ("medium-dark", "👍🏾"),
        ("dark", "👍🏿"),
    ] {
        let settings = parse(&SettingValue::String(value.into()));
        assert_eq!(settings.skin_tone.apply(glyph).as_str(), expected);
    }
}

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

fn setup(dir: &TempDir) -> (Registry, Box<dyn View>) {
    open(Settings::default(), Arc::new(Inline(dir.path().into())))
}
fn open(settings: Settings, services: Arc<dyn Services>) -> (Registry, Box<dyn View>) {
    let registry = Registry::new(vec![Arc::new(Emoji::new(settings))], services).unwrap();
    registry.start();
    let view = registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("pick"),
        })
        .outcome
        .unwrap();
    (registry, view)
}

fn grid(view: &dyn View) -> &[Section] {
    let Screen::Grid {
        columns: 12,
        sections,
    } = view.screen()
    else {
        panic!("expected twelve columns")
    };
    sections
}
fn keys(section: &Section) -> Vec<&str> {
    section.items.iter().map(|i| i.key.as_str()).collect()
}

#[test]
fn ranking_and_filtering() {
    let dir = tempfile::tempdir().unwrap();
    let (_registry, mut view) = setup(&dir);
    for q in ["fire", ":FiRe:"] {
        view.set_query(q);
        let [results] = grid(&*view) else { panic!() };
        assert_eq!(results.title.as_deref(), Some("Results"));
        let hits = keys(results);
        assert_eq!(hits[0], "🔥");
        let pos = |s| hits.iter().position(|k| *k == s).unwrap();
        assert!(pos("🚒") < pos("❤️‍🔥"));
    }
    for (q, key) in [(":+1:", "👍"), ("flame fire", "🔥"), ("ENGINE Fire", "🚒")] {
        view.set_query(q);
        assert_eq!(keys(&grid(&*view)[0]), [key]);
    }
    view.set_query("engine banana");
    assert!(grid(&*view)[0].items.is_empty());
}

#[test]
fn suggestions_and_tones() {
    let settings = serde_json::from_str(r#"{"skin_tone":"medium-dark"}"#).unwrap();
    let plugin = Emoji::new(settings);
    let suggest = |q| plugin.suggest(&Query::new(q));
    for q in ["", "fire", "emoji", "x:fire", "fire emoji x"] {
        assert!(suggest(q).is_empty());
    }
    for q in [":fire", ":fire:", "fire emoji"] {
        assert_eq!(suggest(q)[0].key.as_str(), "🔥");
    }
    assert_eq!(suggest(":face").len(), 8);
    let item = &suggest(":thumbsup")[0];
    assert_eq!(item.key.as_str(), "👍🏾");
    assert!(matches!(&item.icon,Icon::Emoji(s) if &**s=="👍🏾"));
    assert!(serde_json::from_str::<Settings>(r#"{"tone":"dark"}"#).is_err());
}

fn run(view: &mut dyn View, host: &Host, run: Run) -> Effect {
    match run {
        Run::Effect(effect) => effect,
        Run::Plugin(payload) => {
            let Outcome::Done(effects) = view.perform(payload, host) else {
                panic!()
            };
            let [effect] = effects.try_into().unwrap();
            effect
        }
    }
}

#[test]
fn visible_actions_and_recent() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, mut view) = setup(&dir);
    let host = registry.host(ID);
    view.set_query("fire");
    let actions: Vec<_> = grid(&*view)[0].items[0].actions.iter().cloned().collect();
    let [paste, copy, name] = actions.try_into().unwrap();
    assert_eq!(paste.title, "Paste");
    assert_eq!(copy.title, "Copy");
    assert_eq!(copy.shortcut, Some(Shortcut("cmd+enter")));
    assert_eq!(name.title, "Copy Name");
    assert_eq!(name.shortcut, Some(Shortcut("cmd+shift+c")));
    assert!(
        matches!(run(&mut *view,&host,name.run),Effect::Copy(c) if c.text.as_deref()==Some("fire"))
    );
    view.set_query("");
    assert_eq!(grid(&*view).len(), 9);
    assert!(
        matches!(run(&mut *view,&host,paste.run),Effect::Paste(c) if c.text.as_deref()==Some("🔥"))
    );
    assert!(view.poll());
    assert_eq!(keys(&grid(&*view)[0]), ["🔥"]);
    let hits = registry.search_job(Query::new(":banana"), Default::default(), 8)();
    let hit = hits.iter().find(|h| h.data.key.as_str() == "🍌").unwrap();
    let Run::Plugin(payload) = &hit.data.actions.primary().run else {
        panic!()
    };
    registry.perform(&hit.item, payload.clone());
    assert!(view.poll());
    assert_eq!(keys(&grid(&*view)[0]), ["🍌", "🔥"]);
    assert!(
        matches!(run(&mut *view,&host,copy.run),Effect::Copy(c) if c.text.as_deref()==Some("🔥"))
    );
    assert!(view.poll());
    assert_eq!(keys(&grid(&*view)[0]), ["🔥", "🍌"]);
}

#[test]
fn persisted_grid_order_and_cap() {
    let dir = tempfile::tempdir().unwrap();
    let (registry, mut view) = setup(&dir);
    let picks: Vec<_> = grid(&*view)[0]
        .items
        .iter()
        .take(26)
        .map(|i| (i.key.clone(), i.actions.primary().run.clone()))
        .collect();
    for (_, action) in &picks {
        run(&mut *view, &registry.host(ID), action.clone());
    }
    let (_registry, reopened) = setup(&dir);
    let sections = grid(&*reopened);
    assert_eq!(sections[0].title.as_deref(), Some("Recent"));
    assert_eq!(
        keys(&sections[0]),
        picks
            .iter()
            .rev()
            .take(24)
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        sections[1..]
            .iter()
            .map(|s| s.title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        [
            "Smileys & Emotion",
            "People & Body",
            "Animals & Nature",
            "Food & Drink",
            "Travel & Places",
            "Activities",
            "Objects",
            "Symbols",
            "Flags"
        ]
    );
    let mut seen = std::collections::HashSet::new();
    for key in sections.iter().flat_map(keys) {
        assert!(seen.insert(key));
    }
    assert_eq!(seen.len(), emojis::iter().count());
}

#[test]
fn picker_command() {
    let manifest = Emoji::new(Settings::default()).manifest();
    let [command] = manifest.commands.as_slice() else {
        panic!("expected one command")
    };
    assert_eq!(command.id, CommandId("pick"));
    assert_eq!(command.title, "Search Emoji");
    assert!(matches!(command.icon, Icon::Symbol("emoji")));
    assert_eq!(command.default_hotkey, Some("ctrl+cmd+space"));
}

#[test]
fn configured_tones_apply_to_both_actions() {
    for (tone, expected) in [
        ("default", "👍"),
        ("light", "👍🏻"),
        ("medium-light", "👍🏼"),
        ("medium", "👍🏽"),
        ("medium-dark", "👍🏾"),
        ("dark", "👍🏿"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let settings = serde_json::from_value(serde_json::json!({"skin_tone":tone})).unwrap();
        let (registry, mut view) = open(settings, Arc::new(Inline(dir.path().into())));
        for (query, key) in [(":thumbsup:", expected), ("fire", "🔥")] {
            view.set_query(query);
            let item = &grid(&*view)[0].items[0];
            assert_eq!(item.key.as_str(), key);
            assert!(matches!(&item.icon,Icon::Emoji(icon) if icon.as_ref()==key));
            let actions: Vec<_> = item.actions.iter().map(|a| a.run.clone()).collect();
            let [paste, copy, _] = actions.try_into().unwrap();
            let host = registry.host(ID);
            assert!(
                matches!(run(&mut *view,&host,paste),Effect::Paste(c) if c.text.as_deref()==Some(key))
            );
            assert!(
                matches!(run(&mut *view,&host,copy),Effect::Copy(c) if c.text.as_deref()==Some(key))
            );
        }
    }
}

struct Queued {
    root: PathBuf,
    jobs: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}
impl Services for Queued {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        self.jobs.lock().unwrap().push(job);
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.root.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

#[test]
fn picks_before_startup_merge_and_persist_in_usage_order() {
    for reverse in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let worker = Arc::new(Queued {
            root: dir.path().into(),
            jobs: Mutex::default(),
        });
        let (registry, mut view) = open(Settings::default(), worker.clone());
        let host = registry.host(ID);
        let path = host.data_dir().join("recent.json");
        fs::write(&path, r#"["🍎","🔥","🍐"]"#).unwrap();
        for query in ["fire", "banana"] {
            view.set_query(query);
            let action = grid(&*view)[0].items[0].actions.primary().run.clone();
            run(&mut *view, &host, action);
        }
        view.set_query("");
        assert_eq!(keys(&grid(&*view)[0]), ["🍌", "🔥"]);
        let mut jobs = std::mem::take(&mut *worker.jobs.lock().unwrap());
        assert_eq!(jobs.len(), 3);
        if reverse {
            jobs.reverse();
        }
        for job in jobs {
            job();
        }
        assert!(view.poll());
        let expected = ["🍌", "🔥", "🍎", "🍐"];
        assert_eq!(keys(&grid(&*view)[0]), expected);
        assert_eq!(
            serde_json::from_slice::<Vec<String>>(&fs::read(path).unwrap()).unwrap(),
            expected
        );
        let (_registry, reopened) = setup(&dir);
        assert_eq!(keys(&grid(&*reopened)[0]), expected);
    }
}

#[test]
fn replacement_flushes_picks_and_retires_old_workers() {
    let dir = tempfile::tempdir().unwrap();
    let worker = Arc::new(Queued {
        root: dir.path().into(),
        jobs: Mutex::default(),
    });
    let (registry, mut old) = open(Settings::default(), worker.clone());
    let host = registry.host(ID);
    let path = host.data_dir().join("recent.json");
    fs::write(&path, r#"["🍎"]"#).unwrap();
    let disk = || serde_json::from_slice::<Vec<String>>(&fs::read(&path).unwrap()).unwrap();
    let pick = |view: &mut dyn View, host: &Host, query: &str| {
        view.set_query(query);
        let action = grid(view)[0].items[0].actions.primary().run.clone();
        run(view, host, action);
    };
    pick(&mut *old, &host, ":thumbsup:");
    let delayed = std::mem::take(&mut *worker.jobs.lock().unwrap());
    assert_eq!(delayed.len(), 2);

    old.set_query("banana");
    let Run::Plugin(payload) = &grid(&*old)[0].items[0].actions.primary().run else {
        panic!("expected a paste action")
    };
    let payload = payload.clone();

    registry
        .replace(Arc::new(Emoji::new(Settings {
            skin_tone: SkinTone::Dark,
        })))
        .unwrap();
    assert_eq!(disk(), ["👍", "🍎"]);
    let drain = || {
        let jobs = std::mem::take(&mut *worker.jobs.lock().unwrap());
        for job in jobs {
            job();
        }
    };
    drain();
    let mut current = registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("pick"),
        })
        .outcome
        .unwrap();
    assert_eq!(keys(&grid(&*current)[0]), ["👍🏿", "🍎"]);
    pick(&mut *current, &registry.host(ID), "fire");
    drain();
    let expected = ["🔥", "👍🏿", "🍎"];
    assert_eq!(disk(), expected);
    for job in delayed {
        job();
        assert_eq!(disk(), expected);
    }
    old.set_query("banana");
    assert!(matches!(old.screen(), Screen::List { sections: [] }));
    assert!(matches!(
        old.perform(payload, &host),
        Outcome::Done(effects)
            if matches!(effects.as_slice(), [Effect::Hud(text)] if text == "Applying settings — try again")
    ));
    drain();
    assert_eq!(disk(), expected);
}
