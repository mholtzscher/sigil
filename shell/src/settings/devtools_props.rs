use super::*;
use sigil_core::{Query, Registry};
use std::collections::BTreeSet;
use std::fs;
use tear_pbt::prelude::*;

const ID: &str = "devtools";
const GROUPS: [(&str, &[&str]); 8] = [
    ("uuid", &[]),
    ("jwt", &["jwt"]),
    ("timestamp", &["timestamp"]),
    ("url", &["url"]),
    ("json", &["json"]),
    ("base64", &["base64"]),
    ("case", &["case"]),
    ("message", &["message"]),
];

#[tear_pbt::test]
fn saved_switches_control_replacements() {
    let edits = gens::vec(
        gens::tuple((
            gens::constant_from([
                "enabled",
                "enabled",
                "uuid",
                "jwt",
                "timestamp",
                "url",
                "json",
                "base64",
                "case",
                "message",
            ]),
            gens::constant_from([false, true]),
        )),
        1..=8,
    );
    property(edits, |_, steps| {
        let (_dir, store) = tests::temporary("[hotkeys]\n'devtools.jwt' = 'alt+j'\n");
        let schema = store::schema(ID);
        let mut disabled = BTreeSet::new();
        let registry = Registry::new(
            vec![store::plugin(&mut Config::default(), ID, None)],
            Arc::new(crate::services::Workers::default()),
        )
        .unwrap();
        registry.start();
        for (key, value) in steps {
            if value {
                disabled.remove(key);
            } else {
                disabled.insert(key);
            }
            let saved = store
                .save(
                    ID,
                    &schema,
                    key,
                    &Change::Field(V::Bool(value)),
                    &registry.manifests(),
                )
                .unwrap();
            registry.replace(saved.replacement.unwrap()).unwrap();
            let (fresh, _) = store.read().unwrap();
            let master = !disabled.contains("enabled");
            assert_eq!(fresh.enabled(ID), master);
            let settings = serde_json::to_value(fresh.devtools.as_ref().unwrap()).unwrap();
            let mut expected = BTreeSet::new();
            for (group, commands) in GROUPS {
                let on = !disabled.contains(group);
                assert_eq!(settings[group], on);
                if master && on {
                    expected.extend(commands.iter().copied());
                }
            }
            let manifests = registry.manifests();
            let actual = manifests[0]
                .commands
                .iter()
                .map(|cmd| cmd.id.0)
                .collect::<BTreeSet<_>>();
            assert_eq!(actual, expected);
            assert!(store::check_shortcut(&fresh, &manifests, "hotkey", "alt+j").is_err());
            let hits = registry.search_job(Query::new("dev"), Default::default(), 20)();
            let uuids = hits
                .iter()
                .filter(|h| h.data.title.starts_with("Generate UUID"))
                .count();
            assert_eq!(
                uuids,
                if master && !disabled.contains("uuid") {
                    2
                } else {
                    0
                }
            );
            assert_eq!(hits.len(), expected.len() + uuids);
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn save_ssh(store: &Store, key: &str, value: V) -> store::Saved {
    store
        .save(ID, &store::schema(ID), key, &Change::Field(value), &[])
        .unwrap()
}
fn toml_text(store: &Store) -> String {
    fs::read_to_string(store.path.as_ref().unwrap()).unwrap()
}

#[tear_pbt::test]
fn ssh_key_path_live_persists_and_resets_even_disabled() {
    const PATHS: [&str; 3] = ["/fixture/keys/a", "~/fixture/keys/b", "/fixture/keys/a"];
    let generator = gens::tuple((
        gens::constant_from([false, true]),
        gens::vec(
            gens::tuple((gens::u8_range(0..=2), gens::u8_range(0..=2))),
            1..=6,
        ),
    ));
    property(generator, |_, steps| {
        let (enabled0, steps) = steps;
        let (_dir, store) = tests::temporary(&format!("[plugins.devtools]\nenabled={enabled0}\n"));
        let (mut enabled, mut expected) = (enabled0, None);
        for (ix, action) in steps {
            let saved = match action {
                0 => {
                    expected = Some(PATHS[ix as usize].to_string());
                    save_ssh(&store, "ssh_key_path", V::String(expected.clone().unwrap()))
                }
                1 => {
                    expected = None;
                    save_ssh(&store, "ssh_key_path", V::String(String::new()))
                }
                _ => {
                    enabled = !enabled;
                    save_ssh(&store, "enabled", V::Bool(enabled))
                }
            };
            let want = expected
                .clone()
                .unwrap_or_else(|| sigil_message::DEFAULT_KEY_PATH.to_string());
            // Live Store reads the persisted file on every call, switch off or not.
            assert_eq!(sigil_message::KeySource::key_path(&store), want);
            let (fresh, raw) = store.read().unwrap();
            assert_eq!(fresh.devtools.as_ref().unwrap().ssh_key_path, want);
            assert_eq!(fresh.enabled(ID), enabled);
            let present = raw
                .get("plugins")
                .and_then(|p| p.get("devtools"))
                .and_then(|d| d.get("ssh_key_path"))
                .is_some();
            assert_eq!(present, expected.is_some());
            let manifest = saved.replacement.unwrap().manifest();
            assert_eq!(
                manifest.commands.iter().any(|c| c.id.0 == "message"),
                enabled
            );
        }
    })
    .example((true, vec![(0, 0), (1, 1)]))
    .example((false, vec![(2, 0), (0, 2), (1, 1)]))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[cfg(target_os = "macos")]
mod ssh {
    use super::*;
    use std::{path::Path, process::Command, sync::Mutex};
    #[derive(Default)]
    pub struct Mem {
        value: Option<String>,
        deny_put: bool,
    }
    #[derive(Default)]
    pub struct Vault(pub Mutex<Mem>);
    impl Vault {
        pub fn value(&self) -> Option<String> {
            self.0.lock().unwrap().value.clone()
        }
        pub fn deny_put(&self, on: bool) {
            self.0.lock().unwrap().deny_put = on;
        }
    }
    impl store::Vault for Vault {
        fn get(&self, a: &str) -> Result<Option<Secret>, String> {
            assert_eq!(a, sigil_devtools::SSH_ACCOUNT);
            // Exact bytes: SSH records are never trimmed like credentials.
            Ok(self.0.lock().unwrap().value.clone().map(Secret::new))
        }
        fn put(&self, a: &str, v: Option<&str>) -> Result<(), String> {
            assert_eq!(a, sigil_devtools::SSH_ACCOUNT);
            let mut m = self.0.lock().unwrap();
            if m.deny_put {
                return Err("denied".into());
            }
            m.value = v.map(str::to_owned);
            Ok(())
        }
    }
    pub fn store(text: &str) -> (tempfile::TempDir, Store, Arc<Vault>) {
        let dir = tests::scratch();
        let path = dir.path().join("config.toml");
        fs::write(&path, text).unwrap();
        let vault = Arc::new(Vault::default());
        (
            dir,
            Store {
                path: Some(path),
                vault: vault.clone(),
            },
            vault,
        )
    }
    /// Disposable key in the scratch dir only (same pattern as message tests).
    pub fn gen_key(dir: &Path, passphrase: &str) -> String {
        let key = dir.join("id_fixture");
        let out = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", passphrase, "-C", ""])
            .arg("-f")
            .arg(&key)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        key.to_str().unwrap().to_string()
    }
}

#[cfg(target_os = "macos")]
#[test]
fn ssh_passphrase_verified_exact_denied_removed_and_reused() {
    use ssh::*;
    const PASS: &str = "  fixture horse  ";
    let (dir, store, vault) = store("[plugins.devtools]\nenabled=true\n");
    let key_path = gen_key(dir.path(), PASS);
    save_ssh(&store, "ssh_key_path", V::String(key_path.clone()));
    let schema = store::schema(ID);
    let set = |raw: &str| {
        store.save(
            ID,
            &schema,
            "ssh_passphrase",
            &Change::Set(Secret::new(raw.into())),
            &[],
        )
    };
    let clean = |s: &Store, before: &str| {
        let text = toml_text(s);
        assert_eq!(text, before);
        assert!(!text.contains("ssh_passphrase") && !text.contains("fixture horse"));
    };
    let before = toml_text(&store);
    for wrong in [" wrong ", "   "] {
        assert!(
            set(wrong)
                .err()
                .unwrap()
                .to_string()
                .contains("doesn't unlock")
        );
        assert_eq!(vault.value(), None);
        clean(&store, &before);
    }
    let saved = set(PASS).unwrap();
    assert!(
        saved
            .replacement
            .unwrap()
            .manifest()
            .commands
            .iter()
            .any(|c| c.id.0 == "message")
    );
    let record = vault.value().unwrap();
    let (digest, exact) = record.split_once('\n').unwrap();
    assert_eq!(exact, PASS);
    assert_eq!(digest.len(), 64);
    clean(&store, &before);
    // Positive use: a cloned Store as KeySource hands back the bound record,
    // and its exact passphrase re-verifies against the same key file.
    let keys: Arc<dyn sigil_message::KeySource> = Arc::new(store.clone());
    let stored = keys.stored_passphrase().unwrap();
    assert_eq!(stored.as_str(), record);
    assert_eq!(keys.key_path(), key_path);
    assert_eq!(
        sigil_message::passphrase_record(&key_path, exact)
            .unwrap()
            .as_str(),
        record
    );
    // Rejections keep the record: empty, wrong, then denied vault writes.
    assert_eq!(set("").err().unwrap().to_string(), EMPTY_PASSPHRASE);
    assert!(
        set("still wrong")
            .err()
            .unwrap()
            .to_string()
            .contains("doesn't unlock")
    );
    // Denied put keeps the record for both Set and Remove.
    vault.deny_put(true);
    assert!(set(PASS).err().unwrap().to_string().contains("denied"));
    assert!(
        store
            .save(ID, &schema, "ssh_passphrase", &Change::Remove, &[])
            .err()
            .unwrap()
            .to_string()
            .contains("denied")
    );
    assert_eq!(vault.value().as_deref(), Some(record.as_str()));
    vault.deny_put(false);
    store
        .save(ID, &schema, "ssh_passphrase", &Change::Remove, &[])
        .unwrap();
    assert_eq!(vault.value(), None);
    assert!(sigil_message::KeySource::stored_passphrase(&store).is_none());
    assert_eq!(sigil_message::KeySource::key_path(&store), key_path);
    clean(&store, &before);
}

#[cfg(target_os = "macos")]
#[test]
fn ssh_passphrase_is_never_revealed() {
    let mut prefs = fixture();
    let page = prefs.page_index(ID);
    let i = prefs.pages[page]
        .schema
        .fields
        .iter()
        .position(|f| f.key == "ssh_passphrase")
        .expect("macOS Dev Tools schema has an ssh_passphrase field");
    assert!(
        matches!(prefs.pages[page].schema.fields[i].kind, K::Secret { .. }),
        "ssh_passphrase is the Secret field"
    );
    prefs.row((page, i)).stored = true;
    prefs.reveal((page, i));
    assert!(prefs.revealed.is_none());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn ssh_passphrase_is_never_revealed() {
    let prefs = fixture();
    let page = prefs.page_index(ID);
    assert!(
        prefs.pages[page]
            .schema
            .fields
            .iter()
            .all(|f| f.key != "ssh_passphrase"),
        "no ssh_passphrase field off macOS"
    );
}

#[test]
fn browse_answers_apply_only_to_the_open_draft() {
    fn typed(prefs: &mut Preferences, index: Index, text: &str) {
        let row = prefs.row(index);
        row.edit.replace_text(text);
        row.changed();
    }
    // Selected applies; cancel keeps the draft.
    for (answer, want_edit, want_value) in [
        (
            Ok(Some(std::path::PathBuf::from("/fixture/keys/chosen"))),
            "/fixture/keys/chosen",
            Some("/fixture/keys/chosen"),
        ),
        (Ok(None), "~/typed", None),
    ] {
        let mut prefs = fixture();
        let index = prefs.index(ID, "ssh_key_path");
        typed(&mut prefs, index, "~/typed");
        let token = prefs.begin_browse(index);
        prefs.file_dialog_answer(index, token, answer);
        let row = prefs.row(index);
        assert!(row.browse.is_none() && row.error.is_none() && row.pending.is_none());
        assert_eq!(row.edit.text, want_edit);
        if let Some(v) = want_value {
            assert_eq!(row.value, V::String(v.into()));
        }
    }
    // A newer draft wins over the picker answer.
    let mut prefs = fixture();
    let index = prefs.index(ID, "ssh_key_path");
    typed(&mut prefs, index, "~/first");
    let token = prefs.begin_browse(index);
    typed(&mut prefs, index, "~/newer");
    prefs.file_dialog_answer(
        index,
        token,
        Ok(Some(std::path::PathBuf::from("/fixture/keys/stale"))),
    );
    assert_eq!(prefs.row(index).edit.text, "~/newer");
    assert!(prefs.row(index).browse.is_none());
    // A stale token does not consume a later dialog; failure keeps the draft.
    let mut prefs = fixture();
    let index = prefs.index(ID, "ssh_key_path");
    typed(&mut prefs, index, "~/typed");
    let token = prefs.begin_browse(index);
    prefs.file_dialog_answer(
        index,
        Revision {
            input: token.input + 1,
            ..token
        },
        Ok(Some(std::path::PathBuf::from("/fixture/keys/other"))),
    );
    assert_eq!(prefs.row(index).edit.text, "~/typed");
    assert!(prefs.row(index).browse == Some(token));
    prefs.file_dialog_answer(
        index,
        token,
        Err(rune::FileDialogError("unavailable".into())),
    );
    assert_eq!(prefs.row(index).edit.text, "~/typed");
    assert_eq!(
        prefs.row(index).error.as_deref(),
        Some("The file picker is unavailable. Type the path instead.")
    );
    // Cancel + reopen mints a new token; the stale callback cannot consume the
    // current dialog, which still applies under its own token.
    let mut prefs = fixture();
    let index = prefs.index(ID, "ssh_key_path");
    typed(&mut prefs, index, "~/typed");
    let first = prefs.begin_browse(index);
    prefs.file_dialog_answer(index, first, Ok(None));
    assert!(prefs.row(index).browse.is_none());
    let second = prefs.begin_browse(index);
    assert!(second != first);
    assert!(prefs.row(index).browse == Some(second));
    prefs.file_dialog_answer(
        index,
        first,
        Ok(Some(std::path::PathBuf::from("/fixture/keys/stale"))),
    );
    assert_eq!(prefs.row(index).edit.text, "~/typed");
    assert!(prefs.row(index).browse == Some(second));
    prefs.file_dialog_answer(
        index,
        second,
        Ok(Some(std::path::PathBuf::from("/fixture/keys/chosen"))),
    );
    let row = prefs.row(index);
    assert_eq!(row.edit.text, "/fixture/keys/chosen");
    assert_eq!(row.value, V::String("/fixture/keys/chosen".into()));
    assert!(row.browse.is_none());
}
