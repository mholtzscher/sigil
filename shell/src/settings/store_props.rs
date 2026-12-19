//! Interleaved settings saves and independent writers on a real config.toml.
use super::*;
use sigil_core::config_file;
use std::{fs, sync::Mutex};
use tear_pbt::prelude::*;

#[derive(Default)]
struct Memory(Mutex<Option<Secret>>);
impl store::Vault for Memory {
    fn get(&self, account: &str) -> Result<Option<Secret>, String> {
        assert_eq!(account, "gif.api_key");
        Ok(self.0.lock().unwrap().clone())
    }
    fn put(&self, account: &str, value: Option<&str>) -> Result<(), String> {
        assert_eq!(account, "gif.api_key");
        *self.0.lock().unwrap() = value.map(|s| Secret::new(s.into()));
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Edit {
    Limit(i64),
    Apps,
    Channel(&'static str),
    Check(bool),
    Locale(&'static str),
    Main(&'static str),
    Command(&'static str),
    Set,
    Remove,
    Bypass,
}
use Edit::*;
const TOKEN: &str = "vault-only-私";
impl Edit {
    fn request(self, apps: &[String]) -> (&'static str, &'static str, Change, bool) {
        let text = |s: &str| Change::Field(V::String(s.into()));
        match self {
            Channel(s) => ("updates", "channel", text(s), matches!(s, "stable" | "dev")),
            Check(b) => ("updates", "check", Change::Field(V::Bool(b)), true),
            Limit(n) => (
                "clipboard",
                "max_entries",
                Change::Field(V::Integer(n)),
                u32::try_from(n).is_ok(),
            ),
            Apps => (
                "clipboard",
                "ignore_apps",
                Change::Field(V::List(apps.to_vec())),
                true,
            ),
            Locale(s) => ("gif", "locale", text(s), s != "USA"),
            Main(s) => ("general", "hotkey", text(s), !s.is_empty()),
            Command(s) => ("hotkeys", "test.run", text(s), s != "bad shortcut"),
            Set => (
                "gif",
                "api_key",
                Change::Set(Secret::new(format!(" {TOKEN} "))),
                true,
            ),
            Remove => ("gif", "api_key", Change::Remove, true),
            Bypass => ("gif", "api_key", text(TOKEN), false),
        }
    }
    fn check(self, c: &Config, raw: &toml::Table, apps: &[String]) {
        match self {
            Channel(s) => assert_eq!(raw["updates"]["channel"].as_str(), Some(s)),
            Check(b) => assert_eq!(c.updates.check, b),
            Limit(n) => {
                assert_eq!(
                    raw["plugins"]["clipboard"]["max_entries"].as_integer(),
                    Some(n)
                );
                assert_eq!(
                    c.clipboard.max_entries.map(i64::from).unwrap_or_default(),
                    n
                );
            }
            Apps => {
                assert_eq!(c.clipboard.ignore_apps, apps);
                assert_eq!(
                    raw["plugins"]["clipboard"].get("ignore_apps").is_none(),
                    apps.is_empty()
                );
            }
            Locale(s) => {
                assert_eq!(
                    c.gif.as_ref().unwrap().locale.as_deref(),
                    (!s.is_empty()).then_some(s)
                );
                assert_eq!(raw["plugins"]["gif"].get("locale").is_none(), s.is_empty());
            }
            Main(s) => assert_eq!(c.hotkey, s),
            Command(s) => assert_eq!(c.hotkeys["test.run"], s),
            Set | Remove => assert!(c.gif.as_ref().unwrap().api_key.is_none()),
            Bypass => unreachable!(),
        }
    }
}

fn schema(page: &str, key: &str) -> SettingsSchema {
    if matches!(page, "general" | "hotkeys") {
        SettingsSchema {
            fields: vec![SettingField {
                key: key.into(),
                label: key.into(),
                help: String::new(),
                kind: K::Hotkey,
                default: V::String(String::new()),
            }],
        }
    } else {
        store::schema(page)
    }
}

// Compare all values outside the edit, including earlier saves.
fn unrelated(mut raw: toml::Table, page: &str, key: &str, broken: bool) -> toml::Table {
    match page {
        "general" => {
            raw.remove(key);
        }
        "hotkeys" | "updates" if broken => {
            raw.remove(page);
        }
        "hotkeys" | "updates" => {
            raw[page].as_table_mut().unwrap().remove(key);
        }
        _ if broken => {
            raw["plugins"].as_table_mut().unwrap().remove(page);
        }
        _ => {
            raw["plugins"][page].as_table_mut().unwrap().remove(key);
        }
    }
    raw
}

const SECTIONS: [(&str, &str, &str); 5] = [
    ("general", "hotkey = 'alt+space'", "hotkey = false"),
    ("hotkeys", "hotkeys = { keep = 'alt+k' }", "hotkeys = 123"),
    (
        "updates",
        "[updates]\nchannel = 'stable' # track\ncheck = true",
        "[updates]\nchannel = 1",
    ),
    (
        "clipboard",
        "[plugins.clipboard]\nmax_age_days  = 7 # days\nignore_apps=['old']",
        "[plugins.clipboard]\nmax_entries='bad'",
    ),
    (
        "gif",
        "[plugins.gif]\ncache_max_mb = 8 # cache\nlocale='US'",
        "[plugins.gif]\nlocale=123",
    ),
];

fn fixture(bits: u8, nl: &str, terminal: bool) -> String {
    let mut lines = vec![
        "# keep",
        "\"[plugins.clipboard]\" = true # unknown",
        "\"[plugins.gif]\" = true",
    ];
    for (i, (_, healthy, invalid)) in SECTIONS.iter().enumerate() {
        lines.push(if bits & (1 << i) == 0 {
            healthy
        } else {
            invalid
        });
    }
    lines.push("[plugins.x] # opaque\nx  = '鍵' # keep");
    if terminal {
        lines.push("");
    }
    lines.join("\n").replace('\n', nl)
}

fn check_format(before: &str, after: &str, page: &str, key: &str, broken: bool) {
    assert_eq!(before.ends_with('\n'), after.ends_with('\n'));
    for line in after.split_inclusive('\n').filter(|l| l.ends_with('\n')) {
        assert_eq!(line.ends_with("\r\n"), before.contains("\r\n"));
    }
    // Fixture assignments occupy one line. A damaged plugin section can
    // be replaced in full. Other assignments must survive byte for byte.
    let mut section = "general";
    for line in before.lines() {
        if line == "[updates]" {
            section = "updates";
        } else if let Some(id) = line
            .strip_prefix("[plugins.")
            .and_then(|s| s.split(']').next())
        {
            section = id;
        }
        let name = line.split('=').next().unwrap().trim();
        if (page == "hotkeys" && matches!(name, "hotkeys" | "\"test.run\""))
            || (section == page
                && (name == key || (broken && matches!(page, "clipboard" | "gif" | "updates"))))
        {
            continue;
        }
        assert!(
            after.lines().any(|l| l == line),
            "lost {line:?} editing {page}.{key}: {after}"
        );
    }
}

#[tear_pbt::test]
fn edits_preserve_the_latest_document() {
    let steps = gens::vec(
        gens::tuple((
            gens::constant_from(["save", "save", "external", "changed"]),
            gens::constant_from([
                Channel("dev"),
                Channel("stable"),
                Channel("beta"),
                Check(false),
                Check(true),
                Limit(-1),
                Limit(0),
                Limit(2),
                Limit(i64::from(u32::MAX) + 1),
                Apps,
                Apps,
                Apps,
                Locale(""),
                Locale("fr"),
                Locale("USA"),
                Main(""),
                Main("ctrl+space"),
                Command(""),
                Command("alt+g"),
                Command("bad shortcut"),
                Set,
                Remove,
                Bypass,
            ]),
            gens::vec(
                gens::constant_from(["a,b", "\"", "鍵", " spaced ", "a,b"]),
                0..=4,
            ),
        )),
        1..=10,
    );
    let report = property(
        (
            gens::u8_range(0..=31),
            gens::constant_from(["\n", "\r\n"]),
            gens::constant_from([true, false]),
            steps,
        ),
        |cx, (bits, nl, terminal, steps)| {
            let dir = tests::scratch();
            let path = dir.path().join("config.toml");
            let store = Store {
                path: Some(path.clone()),
                vault: Arc::new(Memory::default()),
            };
            fs::write(&path, fixture(bits, nl, terminal)).unwrap();
            cx.collect(if nl == "\n" { "LF" } else { "CRLF" });
            let (initial, _) = store.read().unwrap();
            for (i, (page, _, _)) in SECTIONS.iter().enumerate() {
                let broken = bits & (1 << i) != 0;
                cx.collect(format!(
                    "{page}:{}",
                    if broken { "broken" } else { "healthy" }
                ));
                assert_eq!(store::broken(&initial, page).is_some(), broken, "{page}");
            }
            for (step, (writer, edit, values)) in steps.into_iter().enumerate() {
                cx.collect(writer);
                let mut before = fs::read_to_string(&path).unwrap();
                if writer != "save" {
                    let next = format!("outside{step}  = {step} # external{nl}{before}");
                    if writer == "changed" {
                        // Store has no mid-edit hook. Force a collision in its shared
                        // editor, then reload and save through Store.
                        let result = config_file::edit(&path, |doc| {
                            doc["discard"] = toml_edit::value(true);
                            fs::write(&path, &next).unwrap();
                            Ok(())
                        });
                        assert!(matches!(result, Err(SaveError::Changed)));
                        assert_eq!(fs::read_to_string(&path).unwrap(), next);
                    } else {
                        fs::write(&path, &next).unwrap();
                    }
                    before = next;
                }
                let apps = values.into_iter().map(str::to_owned).collect::<Vec<_>>();
                let (page, key, change, valid) = edit.request(&apps);
                cx.collect(key);
                cx.collect(if valid { "valid" } else { "reject" });
                if matches!(edit, Apps) && apps.is_empty() || matches!(edit, Locale("") | Remove) {
                    cx.collect("unset");
                }
                let (old, raw) = store.read().unwrap();
                let broken = store::broken(&old, page).is_some();
                let secret = store.vault.get("gif.api_key").unwrap();
                let result = store.save(page, &schema(page, key), key, &change, &[]);
                let after = fs::read_to_string(&path).unwrap();
                assert!(!after.contains(TOKEN));
                let stored = store.vault.get("gif.api_key").unwrap();
                if !valid {
                    assert!(matches!(result, Err(SaveError::Edit(_))), "{edit:?}");
                    assert_eq!(before, after);
                    assert_eq!(stored, secret);
                    continue;
                }
                if broken {
                    cx.collect("repair");
                }
                let saved = result.unwrap();
                assert_eq!(
                    saved.replacement.is_some(),
                    matches!(page, "gif" | "clipboard")
                );
                match edit {
                    Set => assert_eq!(stored.unwrap().as_str(), TOKEN),
                    Remove => assert!(stored.is_none()),
                    _ => assert_eq!(stored, secret),
                }
                let (fresh, parsed) = store.read().unwrap();
                assert!(store::broken(&fresh, page).is_none());
                edit.check(&fresh, &parsed, &apps);
                assert_eq!(
                    unrelated(raw, page, key, broken),
                    unrelated(parsed, page, key, broken)
                );
                check_format(&before, &after, page, key, broken);
            }
        },
    )
    .runs(32)
    .slow_case_ms(Some(3_000))
    .total_generation_timeout_ms(Some(30_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
