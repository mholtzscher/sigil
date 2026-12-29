//! GitHub settings at the shell boundary.
use super::tests::requests;
use super::*;
use std::{fs, sync::Mutex};
use tear_pbt::prelude::*;

#[test]
fn independent_sections() {
    let switch = gens::constant_from(["", "enabled=true", "enabled=false", "enabled=1"]);
    let fields = gens::constant_from([
        "",
        "orgs=['  Acme ', 'acme']",
        "refresh_minutes=5",
        "refresh_minutes=1440",
        "orgs='x'",
        "orgs=[1]",
        "refresh_minutes=4",
        "refresh_minutes=1441",
        "unknown='private'",
    ]);
    let token = gens::constant_from(["", "token='private'", "token=1"]);
    let gif = gens::constant_from(["locale='GB'", "locale='bad'", "enabled=false"]);
    let links = gens::constant_from([
        "links=[{name='A',url='https://a.test'}]",
        "links=1",
        "enabled=false",
    ]);
    let clip = gens::constant_from(["max_entries=2", "max_entries=-1", "enabled=false"]);
    property(
        (switch, fields, token, gif, links, clip),
        |cx, (switch, fields, token, gif, links, clip)| {
            let gh = format!("[plugins.github]\n{switch}\n{fields}\n{token}\n");
            let rest = format!(
                "[plugins.gif]\n{gif}\n[plugins.quicklinks]\n{links}\n[plugins.clipboard]\n{clip}"
            );
            let alone = Config::parse(&gh);
            let others = Config::parse(&rest);
            let mixed = Config::parse(&format!("{gh}{rest}"));
            let decoded = toml::from_str::<sigil_github::Settings>(&format!("{fields}\n{token}"));
            let invalid = switch == "enabled=1" || decoded.is_err();
            cx.collect(if invalid { "broken" } else { "valid" });
            if !others.section_errors.is_empty() {
                cx.collect("broken neighbor");
            }
            assert_eq!(
                mixed.enabled("github"),
                matches!(switch, "" | "enabled=true")
            );
            assert_eq!(mixed.section_errors.contains_key("github"), invalid);
            assert!(mixed.github == alone.github);
            if switch != "enabled=1" {
                assert!(mixed.github == decoded.ok());
            }
            let mut errors = others.section_errors.clone();
            errors.extend(alone.section_errors);
            assert_eq!(mixed.section_errors, errors);
            assert_eq!(mixed.errors.len(), errors.len());
            assert!(!mixed.errors.join("").contains("private"));
            for id in ["gif", "quicklinks", "clipboard"] {
                assert_eq!(mixed.enabled(id), others.enabled(id));
            }
            assert!(mixed.gif == others.gif);
            let links = |c: &Config| {
                c.quicklinks
                    .as_ref()
                    .map(|q| serde_json::to_value(&q.links).unwrap())
            };
            assert_eq!(links(&mixed), links(&others));
            let clip = |c: Config| {
                (
                    c.clipboard.max_age_days,
                    c.clipboard.max_entries,
                    c.clipboard.ignore_apps,
                )
            };
            assert_eq!(clip(mixed), clip(others));
        },
    )
    .cover("valid", 5.)
    .cover("broken", 20.)
    .cover("broken neighbor", 10.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

type Entry = Result<Option<&'static str>, &'static str>;
struct Vault {
    github: Mutex<Result<Option<String>, String>>,
    gif: Entry,
    reads: Mutex<Vec<String>>,
}
impl Vault {
    fn new(github: Entry, gif: Entry) -> Self {
        Self {
            github: Mutex::new(github.map(|v| v.map(String::from)).map_err(String::from)),
            gif,
            reads: Mutex::default(),
        }
    }
}
impl store::Vault for Vault {
    fn get(&self, account: &str) -> Result<Option<Secret>, String> {
        self.reads.lock().unwrap().push(account.into());
        match account {
            "github.token" => self.github.lock().unwrap().clone(),
            "gif.api_key" => self.gif.map(|v| v.map(String::from)).map_err(String::from),
            _ => panic!("unexpected account {account}"),
        }
        .map(|v| v.map(Secret::new))
    }
    fn put(&self, account: &str, value: Option<&str>) -> Result<(), String> {
        assert_eq!(account, "github.token");
        *self.github.lock().unwrap() = Ok(value.map(String::from));
        Ok(())
    }
}

#[test]
fn secret_accounts() {
    let gh = gens::constant_from([Ok(None), Ok(Some("vault-A")), Err("github locked")]);
    let gif = gens::constant_from([Ok(None), Ok(Some("gif-key")), Err("gif locked")]);
    property((gh, gif), |cx, (gh, gif)| {
        let vault = Vault::new(gh, gif);
        cx.collect(if gh.is_err() || gif.is_err() {
            "locked"
        } else {
            "available"
        });
        for (id, _, _) in PLUGINS {
            // macOS Dev Tools SSH passphrase is schema-only: generic secret() never reads it.
            let (account, expected) = match id {
                "github" => (Some("github.token"), gh),
                "gif" => (Some("gif.api_key"), gif),
                _ => (None, Ok(None)),
            };
            let accounts: Vec<_> = store::schema(id)
                .fields
                .into_iter()
                .filter_map(|f| match f.kind {
                    K::Secret { account } => Some(account),
                    _ => None,
                })
                .collect();
            let schema_accounts: Vec<_> = if id == "devtools" && cfg!(target_os = "macos") {
                vec!["devtools.ssh_passphrase"]
            } else {
                account.into_iter().collect()
            };
            assert_eq!(accounts, schema_accounts);
            let result = store::secret(&vault, id);
            assert_eq!(
                result
                    .as_ref()
                    .map(|v| v.as_ref().map(|s| s.as_str()))
                    .map_err(String::as_str),
                expected
            );
            assert_eq!(
                std::mem::take(&mut *vault.reads.lock().unwrap()),
                account.into_iter().collect::<Vec<_>>()
            );
        }
    })
    .cover("locked", 10.)
    .cover("available", 10.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn startup_override() {
    let key = gens::constant_from([Ok(None), Ok(Some("A")), Ok(Some("B")), Err("locked")]);
    property(
        (
            gens::constant_from([true, true, false]),
            gens::constant_from([None, Some("A"), Some("B")]),
            key,
        ),
        |cx, (enabled, fallback, key)| {
            let vault = Vault::new(key, Ok(Some("gif-key")));
            let settings = sigil_github::Settings {
                token: fallback.map(String::from),
                orgs: vec!["example".into()],
                refresh_minutes: 5,
            };
            let result = desktop::github_startup(enabled.then(|| settings.clone()), &vault);
            assert_eq!(vault.reads.lock().unwrap().len(), usize::from(enabled));
            match (enabled, key) {
                (true, Ok(Some(s))) if Some(s) != fallback => {
                    cx.collect("override");
                    assert!(
                        result
                            == Some(sigil_github::Settings {
                                token: Some(s.into()),
                                ..settings
                            })
                    );
                }
                _ => {
                    if enabled && fallback.is_some() && key == Ok(fallback) {
                        cx.collect("same");
                    }
                    assert!(result.is_none());
                }
            }
        },
    )
    .cover("override", 3.)
    .cover("same", 1.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Debug, Clone, Copy)]
enum Edit {
    Set(&'static str),
    Remove,
    Orgs(&'static [&'static str]),
    Refresh(i64),
    Toggle,
}

#[test]
fn save_and_replace() {
    // Isolate the GIF fallback from the test process's real environment.
    if std::env::var_os("SIGIL_GITHUB_TRIAL").is_none() {
        let (_, name) = concat!(module_path!(), "::save_and_replace")
            .split_once("::")
            .unwrap();
        for key in ["", "env-sentinel"] {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--nocapture"])
                .env("SIGIL_GITHUB_TRIAL", "1")
                .env("KLIPY_API_KEY", key)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&child.stdout);
            eprintln!("{stdout}{}", String::from_utf8_lossy(&child.stderr));
            assert!(stdout.contains("running 1 test") && child.status.success());
        }
        return;
    }
    let env = !std::env::var("KLIPY_API_KEY").unwrap().is_empty();
    use Edit::*;
    let edit = gens::constant_from([
        Set("vault-A"),
        Set(" vault-B\t"),
        Remove,
        Orgs(&[]),
        Orgs(&["a", "b"]),
        Refresh(5),
        Refresh(1440),
        Toggle,
        Toggle,
    ]);
    let initial = gens::constant_from([None, Some("vault-A")]);
    let gif = gens::constant_from([None, Some("gif-key")]);
    property(
        (
            gens::constant_from([false, true]),
            initial,
            gif,
            gens::vec(edit, 1..=10),
        ),
        |cx, (legacy, mut token, gif, steps)| {
            let dir = tests::scratch();
            let path = dir.path().join("config.toml");
            let mut fallback = legacy.then_some("legacy");
            fs::write(
                &path,
                if legacy {
                    "[plugins.github]\ntoken='legacy'\n"
                } else {
                    ""
                },
            )
            .unwrap();
            let vault = Arc::new(Vault::new(Ok(token), Ok(gif)));
            let store = Store {
                path: Some(path.clone()),
                vault: vault.clone(),
            };
            let schema = store::schema("github");
            let mut enabled = true;
            let mut orgs = vec![];
            let mut minutes = 15;
            for edit in steps {
                let (field, change) = match edit {
                    Set(raw) => {
                        token = Some(raw.trim());
                        ("token", Change::Set(Secret::new(raw.into())))
                    }
                    Remove => {
                        token = None;
                        fallback = None;
                        ("token", Change::Remove)
                    }
                    Orgs(names) => {
                        orgs = names.iter().map(|s| s.to_string()).collect();
                        ("orgs", Change::Field(V::List(orgs.clone())))
                    }
                    Refresh(n) => {
                        minutes = n;
                        ("refresh_minutes", Change::Field(V::Integer(n)))
                    }
                    Toggle => {
                        enabled = !enabled;
                        ("enabled", Change::Field(V::Bool(enabled)))
                    }
                };
                cx.collect(field);
                let saved = store.save("github", &schema, field, &change, &[]).unwrap();
                assert!(saved.lookup_error.is_none());
                let text = fs::read_to_string(&path).unwrap();
                for secret in ["vault-", "gif-key", "env-sentinel"] {
                    assert!(!text.contains(secret));
                }
                let mut config = Config::parse(&text);
                assert!(config.errors.is_empty());
                assert_eq!(config.enabled("github"), enabled);
                assert!(saved.config.github == config.github);
                let settings = config.github.clone().unwrap();
                assert_eq!(settings.token.as_deref(), fallback);
                assert_eq!(settings.orgs, orgs);
                assert_eq!(settings.refresh_minutes, minutes as u64);
                assert_eq!(
                    vault.github.lock().unwrap().as_ref().unwrap().as_deref(),
                    token
                );
                let effective = store::github_settings(settings, token);
                assert_eq!(effective.token.as_deref(), token.or(fallback));
                let plugin = saved.replacement.unwrap();
                assert_eq!(!plugin.manifest().commands.is_empty(), enabled);
                assert_eq!(
                    requests(plugin.as_ref()),
                    enabled && effective.token.is_some()
                );
                let key = store::secret(vault.as_ref(), "gif").unwrap();
                let key = key.as_ref().map(|k| k.as_str());
                assert_eq!(key, gif);
                assert_eq!(
                    requests(store::plugin(&mut config, "gif", key).as_ref()),
                    gif.is_some() || env
                );
            }
        },
    )
    .cover("token", 10.)
    .cover("enabled", 10.)
    .cover("orgs", 5.)
    .cover("refresh_minutes", 5.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
