//! Appearance saves against a real config.toml. Assertions observe the
//! document outside the edited key, the edited key itself, and hand-known
//! outcomes for bad fields; decode/edit logic is never reimplemented here.
use super::*;
use crate::theme::{Appearance, ThemeId};
use std::fs;
use tear_pbt::prelude::*;

fn store_at(path: std::path::PathBuf) -> Store {
    Store {
        path: Some(path),
        vault: Arc::new(tests::Memory::default()),
    }
}

fn fixture(section: &str) -> String {
    let mut text = String::from("# keep-me\noutside = 123\n");
    text.push_str(section);
    text.push_str("[updates]\nchannel = 'dev' # track\n[plugins.clipboard]\nmax_entries = 7\n");
    text
}

const BOTH: &str = "[appearance]\ntheme = 'graphite' # t\nicon_set = 'origami'\n";
const BAD_T: &str = "[appearance]\ntheme = 'bogus' # t\nicon_set = 'origami'\n";
const BAD_I: &str = "[appearance]\ntheme = 'graphite'\nicon_set = 42 # i\n";
const SCALAR: &str = "appearance = 'graphite' # scalar\n";
const UNK: &str = "[appearance]\ntheme = 'classic'\ncustom = 'keep'\n";
const INLINE: &str = "appearance = { theme = 'mon', icon_set = 'swiss', custom = 1 }\n";
const SECTIONS: [(&str, &str); 6] = [
    ("both-valid", BOTH),
    ("bad-theme", BAD_T),
    ("bad-icon", BAD_I),
    ("scalar", SCALAR),
    ("unknown-key", UNK),
    ("inline", INLINE),
];

fn parsed(text: &str) -> toml::Table {
    toml::from_str(text).expect("fixture and results stay valid TOML")
}

/// Document minus the edited key (scalar sections have no sibling to observe).
fn outside(text: &str, edit: store::AppearanceEdit) -> toml::Table {
    let mut doc = parsed(text);
    let keys: &[&str] = match edit {
        store::AppearanceEdit::Theme(_) => &["theme"],
        store::AppearanceEdit::Icons(_) => &["icon_set"],
        store::AppearanceEdit::Reset => &["theme", "icon_set"],
    };
    let gone = match doc.get_mut("appearance") {
        Some(toml::Value::Table(section)) => {
            keys.iter().for_each(|k| drop(section.remove(*k)));
            section.is_empty()
        }
        Some(_) => true,
        None => false,
    };
    if gone {
        doc.remove("appearance");
    }
    doc
}

fn check_edit(after: &str, edit: store::AppearanceEdit) {
    let doc = parsed(after);
    let section = doc.get("appearance").and_then(toml::Value::as_table);
    let get = |key: &str| section.and_then(|t| t.get(key));
    let absent = |key: &str| section.is_none_or(|t| !t.contains_key(key));
    match edit {
        store::AppearanceEdit::Theme(id) => assert_eq!(get("theme"), Some(&id.slug().into())),
        store::AppearanceEdit::Icons(Some(id)) => {
            assert_eq!(get("icon_set"), Some(&id.slug().into()))
        }
        store::AppearanceEdit::Icons(None) => assert!(absent("icon_set")),
        store::AppearanceEdit::Reset => assert!(absent("theme") && absent("icon_set")),
    }
}

/// Returned config is the fresh parse; outside the edited key is intact.
fn check_saved(store: &Store, before: &str, edit: store::AppearanceEdit, returned: &Config) {
    let after = fs::read_to_string(store.path.as_ref().unwrap()).unwrap();
    let (fresh, _) = store.read().unwrap();
    assert_eq!(returned.appearance, fresh.appearance);
    assert_eq!(Config::parse(&after).appearance, fresh.appearance);
    assert_eq!(outside(before, edit), outside(&after, edit));
    check_edit(&after, edit);
    if before.contains("# keep-me") {
        assert!(after.contains("# keep-me") && after.contains("channel = 'dev' # track"));
    }
}

fn edit_from(kind: &str, theme: ThemeId, icon: ThemeId) -> store::AppearanceEdit {
    match kind {
        "theme" => store::AppearanceEdit::Theme(theme),
        "icons-match" => store::AppearanceEdit::Icons(None),
        "icons-set" => store::AppearanceEdit::Icons(Some(icon)),
        _ => store::AppearanceEdit::Reset,
    }
}

#[tear_pbt::test]
fn appearance_sequences_preserve_the_latest_document() {
    let steps = gens::vec(
        gens::tuple((
            gens::constant_from(["save", "save", "save", "external", "break"]),
            gens::constant_from(["theme", "icons-set", "icons-match", "reset"]),
            gens::constant_from(ThemeId::ALL),
            gens::constant_from(ThemeId::ALL),
            gens::constant_from(SECTIONS),
        )),
        1..=8,
    );
    property(
        (gens::constant_from(SECTIONS), steps),
        |cx, ((name, initial), steps)| {
            let dir = tests::scratch();
            let store = store_at(dir.path().join("config.toml"));
            fs::write(store.path.as_ref().unwrap(), fixture(initial)).unwrap();
            cx.collect(name);
            let mut broken = false;
            for (writer, kind, theme, icon, (variant_name, variant)) in steps {
                match writer {
                    "external" => {
                        cx.collect(format!("external:{variant_name}"));
                        broken = false;
                        fs::write(store.path.as_ref().unwrap(), fixture(variant)).unwrap();
                        continue;
                    }
                    "break" => {
                        broken = true;
                        fs::write(store.path.as_ref().unwrap(), "# keep-me\n[appearance\n")
                            .unwrap();
                        continue;
                    }
                    _ => {}
                }
                let edit = edit_from(kind, theme, icon);
                cx.collect(kind);
                let before = fs::read_to_string(store.path.as_ref().unwrap()).unwrap();
                let result = store.save_appearance(edit);
                let after = fs::read_to_string(store.path.as_ref().unwrap()).unwrap();
                if broken {
                    assert!(matches!(result, Err(SaveError::Parse)));
                    assert_eq!(before, after);
                    cx.collect("save-on-broken-toml");
                    continue;
                }
                check_saved(&store, &before, edit, &result.unwrap());
            }
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

/// Hand-known outcomes: bad fields resolve independently, siblings survive.
fn bad_case(n: u8) -> (&'static str, store::AppearanceEdit, Appearance, bool) {
    use ThemeId::*;
    use store::AppearanceEdit::*;
    let app = |theme, icon_set| Appearance { theme, icon_set };
    match n {
        0 => (BAD_T, Icons(None), app(Arcane, None), true),
        1 => (BAD_T, Theme(Graphite), app(Graphite, Some(Origami)), false),
        2 => (BAD_I, Theme(Mon), app(Mon, None), true),
        3 => (BAD_I, Icons(Some(Swiss)), app(Graphite, Some(Swiss)), false),
        _ => (UNK, Theme(Mon), app(Mon, None), false),
    }
}

#[test]
fn bad_appearance_fields_keep_the_valid_sibling() {
    for n in 0..5 {
        let (section, edit, expected, warns) = bad_case(n);
        let dir = tests::scratch();
        let store = store_at(dir.path().join("config.toml"));
        fs::write(store.path.as_ref().unwrap(), fixture(section)).unwrap();
        let before = fs::read_to_string(store.path.as_ref().unwrap()).unwrap();
        let saved = store.save_appearance(edit).unwrap();
        assert_eq!(saved.appearance, expected, "case {n}");
        assert_eq!(saved.section_errors.contains_key("appearance"), warns);
        assert!(saved.errors.iter().all(|e| !e.contains("bogus")));
        check_saved(&store, &before, edit, &saved);
    }
}

#[tear_pbt::test]
fn appearance_ids_round_trip_pin_and_reset() {
    property(
        (
            gens::constant_from(ThemeId::ALL),
            gens::constant_from(ThemeId::ALL),
            gens::bool(),
            gens::bool(),
        ),
        |cx, (theme, icon, pinned, existing)| {
            use store::AppearanceEdit::*;
            let dir = tests::scratch();
            let name = ["nested/config.toml", "config.toml"][existing as usize];
            let store = store_at(dir.path().join(name));
            if existing {
                fs::write(store.path.as_ref().unwrap(), fixture("")).unwrap();
            }
            let choice = pinned.then_some(icon);
            let app = |theme, icon_set| Appearance { theme, icon_set };
            for step in 0..4 {
                let (edit, expected) = match step {
                    0 => (Theme(theme), app(theme, None)),
                    1 => (Icons(choice), app(theme, choice)),
                    2 => (Theme(icon), app(icon, choice)),
                    _ => (Reset, Appearance::default()),
                };
                let before = fs::read_to_string(store.path.as_ref().unwrap()).unwrap_or_default();
                let saved = store.save_appearance(edit).unwrap();
                assert_eq!(saved.appearance, expected);
                assert!(!saved.section_errors.contains_key("appearance"));
                check_saved(&store, &before, edit, &saved);
            }
            cx.collect(if pinned { "pinned" } else { "match" });
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn failed_appearance_writes_leave_the_file_untouched() {
    for kind in ["theme", "icons-set", "icons-match", "reset"] {
        let edit = edit_from(kind, ThemeId::Mon, ThemeId::Swiss);
        let mut no_path = tests::temporary("").1;
        no_path.path = None;
        assert!(matches!(
            no_path.save_appearance(edit),
            Err(SaveError::Edit(_))
        ));
        let dir = tests::scratch();
        let path = dir.path().join("config.toml");
        let text = "# keep-me\n[appearance]\ntheme = 'mon'\n[broken\n";
        fs::write(&path, text).unwrap();
        assert!(matches!(
            store_at(path.clone()).save_appearance(edit),
            Err(SaveError::Parse)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        let sub = dir.path().join("config-dir");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("keep.txt"), "keep").unwrap();
        assert!(matches!(
            store_at(sub.clone()).save_appearance(edit),
            Err(SaveError::Io(_))
        ));
        assert_eq!(fs::read_to_string(sub.join("keep.txt")).unwrap(), "keep");
        assert!(!sub.join("config.toml").exists());
    }
}
