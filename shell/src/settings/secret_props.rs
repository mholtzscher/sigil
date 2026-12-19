use super::*;
use sigil_core::{CommandId, Plugin, PluginId, Registry, Services};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tear_pbt::prelude::*;

#[derive(Default)]
struct Memory {
    key: Option<String>,
    reads: usize,
    writes: usize,
    locked: bool,
    deny: bool,
}
#[derive(Default)]
struct Vault(Mutex<Memory>);
impl store::Vault for Vault {
    fn get(&self, a: &str) -> Result<Option<Secret>, String> {
        assert_eq!(a, "gif.api_key");
        let mut m = self.0.lock().unwrap();
        m.reads += 1;
        if m.locked {
            return Err("locked".into());
        }
        Ok(m.key.clone().map(Secret::new))
    }
    fn put(&self, a: &str, v: Option<&str>) -> Result<(), String> {
        assert_eq!(a, "gif.api_key");
        let mut m = self.0.lock().unwrap();
        m.writes += 1;
        if m.deny {
            return Err("denied".into());
        }
        m.key = v.map(str::to_owned);
        m.locked = true; // The next read would fail, even during this save.
        Ok(())
    }
}

// Only an enabled GIF view schedules a request. Drop the job before any I/O.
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
fn enabled(p: &Arc<dyn Plugin>) -> bool {
    let probe = Arc::new(Probe::default());
    let host = Registry::new(vec![], probe.clone())
        .unwrap()
        .host(PluginId("gif"));
    let _view = p.open(&CommandId("search"), host).unwrap();
    probe.0.load(Ordering::Relaxed)
}
fn safe(s: &str) {
    for marker in ["canary-", "fixture-only", "env-sentinel"] {
        assert!(!s.contains(marker), "leaked {marker}");
    }
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Set(&'static str),
    Remove,
    Rebuild,
}
#[derive(Clone, Copy, Debug)]
enum Fault {
    Ok,
    Read,
    Write,
}

#[test]
fn vault_transactions() {
    // Gif::new reads process environment. Never change it in a parallel test process.
    if std::env::var_os("SIGIL_VAULT_TRIAL").is_none() {
        // libtest omits the crate prefix from its exact test identifiers.
        let (_, test) = concat!(module_path!(), "::vault_transactions")
            .split_once("::")
            .unwrap();
        for key in ["", "env-sentinel"] {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--nocapture"])
                .env("SIGIL_VAULT_TRIAL", "1")
                .env("KLIPY_API_KEY", key)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&child.stdout);
            eprintln!("{stdout}{}", String::from_utf8_lossy(&child.stderr));
            assert!(stdout.contains("running 1 test"));
            assert!(child.status.success(), "env present: {}", !key.is_empty());
        }
        return;
    }
    let env = !std::env::var("KLIPY_API_KEY").unwrap().is_empty();
    use Op::*;
    let op = gens::constant_from([
        Set("canary-A"),
        Set(" \tcanary-B\u{3000}"),
        Set(""),
        Set("\u{2003}\t"),
        Remove,
        Remove,
        Rebuild,
        Rebuild,
    ]);
    let fault = gens::constant_from([Fault::Ok, Fault::Ok, Fault::Read, Fault::Write]);
    let report = property(
        (
            gens::constant_from([false, true]),
            gens::vec(gens::tuple((op, fault)), 1..=12),
        ),
        |cx, (legacy, steps)| {
            let dir = tests::scratch();
            let path = dir.path().join("config.toml");
            fs::write(
                &path,
                if legacy {
                    "[plugins.gif]\napi_key='legacy'\n"
                } else {
                    ""
                },
            )
            .unwrap();
            let vault = Arc::new(Vault::default());
            let store = Store {
                path: Some(path.clone()),
                vault: vault.clone(),
            };
            let schema = store::schema("gif");
            let live = store::plugin(&mut store.read().unwrap().0, "gif", None);
            assert_eq!(enabled(&live), legacy || env);
            for (op, fault) in steps {
                cx.collect(format!("{op:?}/{fault:?}"));
                let before = fs::read_to_string(&path).unwrap();
                let old = {
                    let mut m = vault.0.lock().unwrap();
                    m.locked = matches!(fault, Fault::Read);
                    m.deny = matches!(fault, Fault::Write);
                    m.reads = 0;
                    m.writes = 0;
                    m.key.clone()
                };
                let (field, change) = match op {
                    Set(raw) => ("api_key", Change::Set(Secret::new(raw.into()))),
                    Remove => ("api_key", Change::Remove),
                    Rebuild => ("locale", Change::Field(V::String("US".into()))),
                };
                if let Set(raw) = op {
                    let mut prefs = fixture();
                    let index = prefs.index("gif", "api_key");
                    let row = prefs.row(index);
                    row.editing = true;
                    row.edit.replace_text(raw);
                    row.changed();
                    prefs.submit = Some(Box::new(move |edit| {
                        let Change::Set(key) = &edit.change else {
                            panic!("wrong change")
                        };
                        assert!(!raw.trim().is_empty());
                        assert_eq!(key.as_str(), raw.trim());
                        Ok(())
                    }));
                    prefs.commit(index);
                    let row = prefs.row(index);
                    assert_eq!(
                        row.error.as_deref(),
                        raw.trim().is_empty().then_some(EMPTY_SECRET)
                    );
                    assert_eq!(row.editing, raw.trim().is_empty());
                }
                let result = store.save("gif", &schema, field, &change, &[]);
                let after = fs::read_to_string(&path).unwrap();
                safe(&after);
                let m = vault.0.lock().unwrap();
                let blank = matches!(op, Set(raw) if raw.trim().is_empty());
                assert_eq!(m.reads, usize::from(!blank));
                assert_eq!(
                    m.writes,
                    usize::from(!blank && !matches!(op, Rebuild) && !matches!(fault, Fault::Read))
                );
                if blank || (!matches!(op, Rebuild) && !matches!(fault, Fault::Ok)) {
                    let err = result.err().expect("invalid save accepted").to_string();
                    safe(&err);
                    assert!(err.contains(if blank {
                        EMPTY_SECRET
                    } else if matches!(fault, Fault::Read) {
                        "locked"
                    } else {
                        "denied"
                    }));
                    assert_eq!(m.key, old);
                    assert_eq!(before, after);
                    continue;
                }
                let saved = result.unwrap();
                safe(&format!(
                    "{:?} {:?}",
                    saved.config.errors, saved.lookup_error
                ));
                let live = saved.replacement.unwrap();
                match op {
                    Set(raw) => {
                        assert_eq!(m.key.as_deref(), Some(raw.trim()));
                        assert!(saved.lookup_error.is_none());
                        assert!(enabled(&live));
                    }
                    Remove => {
                        assert!(m.key.is_none());
                        assert!(!after.contains("api_key"));
                        assert_eq!(enabled(&live), env);
                    }
                    Rebuild => {
                        assert_eq!(m.key, old);
                        assert_eq!(saved.lookup_error.is_some(), matches!(fault, Fault::Read));
                        assert_eq!(
                            enabled(&live),
                            env || after.contains("legacy")
                                || (old.is_some() && saved.lookup_error.is_none())
                        );
                    }
                }
                drop(m);
                vault.0.lock().unwrap().locked = false;
                let read = store::secret(vault.as_ref(), "gif").unwrap();
                assert_eq!(
                    read.as_ref().map(|v| v.as_str()),
                    vault.0.lock().unwrap().key.as_deref()
                );
            }
        },
    )
    .runs(24)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Type(&'static str),
    Submit,
    Remove,
    First,
    Last,
    Fail,
    Reveal,
    Toggle,
    Reload,
    Leave,
}

#[tear_pbt::test(runs = 8)]
fn secret_drafts_and_visibility() {
    use Step::*;
    let steps = gens::vec(
        gens::constant_from([
            Type("canary-A"),
            Type(" canary-B "),
            Type("\u{2003}"),
            Submit,
            Submit,
            Remove,
            First,
            Last,
            Fail,
            Reveal,
            Reveal,
            Toggle,
            Reload,
            Leave,
        ]),
        1..=14,
    );
    let report = property(steps, |cx, steps| {
        let mut rt = app().headless_runtime(SIZE, rune::Env::new(true, 1.));
        let index = rt.state.index("gif", "api_key");
        rt.state.page = index.0;
        let mut queue = std::collections::VecDeque::new();
        let mut visible = false;
        for step in steps {
            cx.collect(format!("{step:?}"));
            let s = &mut rt.state;
            match step {
                Type(text) => {
                    visible = false;
                    s.conceal();
                    let row = s.row(index);
                    row.editing = true;
                    row.edit.replace_text(text);
                    row.changed();
                }
                Submit if s.row(index).editing && s.row(index).edit.text.trim().is_empty() => {
                    let pending = s.row(index).pending;
                    s.commit(index);
                    assert_eq!(s.row(index).pending, pending);
                    assert_eq!(s.row(index).error.as_deref(), Some(EMPTY_SECRET));
                }
                Submit | Remove if matches!(step, Submit) == s.row(index).editing => {
                    visible = false;
                    s.conceal();
                    queue.push_back((s.begin_save(index), matches!(step, Submit)));
                }
                First | Last | Fail => {
                    let newest = matches!(step, Last);
                    if newest && queue.len() > 1 {
                        cx.collect("reordered");
                    }
                    let pair = if newest {
                        queue.pop_back()
                    } else {
                        queue.pop_front()
                    };
                    if let Some((revision, set)) = pair {
                        let row = s.row(index);
                        let draft = row.edit.text.clone();
                        let pending = row.pending;
                        let current = s.revision(index) == revision;
                        let failed = matches!(step, Fail);
                        s.saved(
                            index,
                            revision,
                            V::Bool(set),
                            if failed { Err("locked".into()) } else { Ok(()) },
                        );
                        let row = s.row(index);
                        if !current || failed {
                            if !current && !draft.is_empty() {
                                cx.collect("newer draft");
                            }
                            assert_eq!(row.edit.text, draft);
                            if current {
                                assert_eq!(row.error.as_deref(), Some("locked"));
                            }
                            if pending != Some(revision.input) {
                                assert_eq!(row.pending, pending);
                            }
                        } else {
                            assert_eq!(row.stored, set);
                            assert!(row.edit.text.is_empty() && !row.editing);
                        }
                    }
                }
                Reveal if s.row(index).stored && !s.row(index).editing => {
                    visible = !visible && !s.streamer;
                    s.reveal(index);
                }
                Toggle => {
                    s.set_streamer(!s.streamer);
                    if s.streamer {
                        visible = false;
                    }
                }
                Reload => {
                    visible = false;
                    let draft = s.row(index).edit.text.clone();
                    s.merge_reload(s.reload_snapshot(), &Config::default(), &toml::Table::new());
                    assert_eq!(s.row(index).edit.text, draft);
                }
                Leave => {
                    s.leave();
                    visible = false;
                }
                _ => {}
            }
            let row = s.row(index);
            visible &= row.stored && !row.editing;
            safe(&format!("{:?}", row.error));
            safe(&format!("{:?}", s.notice));
            if s.streamer {
                assert!(s.revealed.is_none());
            }
            // Invalidate Rune’s retained tree after direct state transitions.
            rt.update(|_, _| {});
            rt.frame(0.02);
            let tree = format!("{:?}", rt.accessibility_json());
            assert_eq!(tree.contains("fixture-only"), visible);
            safe(&tree.replace("fixture-only", ""));
        }
    })
    .example(vec![Reveal, Toggle, Toggle, Reveal, Type("canary-A")])
    .example(vec![Type("canary-A"), Submit, Type(" canary-B "), First])
    .example(vec![
        Type("canary-A"),
        Submit,
        Submit,
        Last,
        Type(" canary-B "),
        First,
    ])
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
