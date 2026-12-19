//! Real recorder, desktop edits and disk. Only the OS grabs are simulated.
use super::*;
use desktop::Registrar;
use rune::{Env, Key, KeyEvent, Mods, Shortcut, ShortcutId};
use sigil_core::{Command, CommandRef};
use std::{collections::HashMap, fs, sync::Mutex};
use tear_pbt::prelude::*;

type Owner = Option<CommandRef>;
#[derive(Default)]
struct Grabs {
    live: HashMap<u32, (Owner, Shortcut)>,
    calls: Vec<&'static str>,
}
#[derive(Default)]
struct Host(Mutex<Grabs>);
impl Registrar for Host {
    fn bind(&self, cmd: Owner, key: Shortcut) -> Result<ShortcutId, String> {
        let mut g = self.0.lock().unwrap();
        assert!(
            !g.live.values().any(|(_, k)| *k == key),
            "double grab {key}"
        );
        g.calls.push("bind");
        if key == "ctrl+x".parse().unwrap() {
            return Err("Reserved".into());
        }
        let id = g.calls.len() as u32;
        g.live.insert(id, (cmd, key));
        Ok(ShortcutId(id))
    }
    fn unbind(&self, id: ShortcutId) -> Result<(), String> {
        let mut g = self.0.lock().unwrap();
        g.calls.push("unbind");
        g.live.remove(&id.0).expect("unknown grab");
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Record(usize, &'static str),
    Reload,
    DiskOnly(&'static str),
    External(&'static str),
}
use Action::*;

fn exercise(cx: &mut PropCx, steps: Vec<Action>) {
    let dir = tests::scratch();
    let path = dir.path().join("config.toml");
    fs::write(&path, "hotkey='CONTROL+A'\n[hotkeys]\n'p.two'=''\n").unwrap();
    let store = Store {
        path: Some(path.clone()),
        vault: Arc::new(tests::Memory::default()),
    };
    let manifests = vec![
        Manifest::new("p", "Test")
            .command(Command::view("one", "First").hotkey("ctrl+b"))
            .command(Command::view("two", "Second").hotkey("ctrl+d")),
    ];
    let (config, raw) = store.read().unwrap();
    assert!(config.errors.is_empty(), "{:?}", config.errors);
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    rt.state = Preferences::new(manifests.clone(), &config, &raw);
    let host = Arc::new(Host::default());
    let mut active = desktop::Active::new();
    for (cmd, key) in std::iter::once((None, config.hotkey.parse().unwrap())).chain(
        config
            .bindings(&manifests)
            .into_iter()
            .map(|(c, k)| (Some(c), k)),
    ) {
        let id = host.bind(cmd, key.clone()).unwrap();
        active.insert(cmd, (key, id));
    }
    let active = std::rc::Rc::new(std::cell::RefCell::new(active));
    let worker_active = active.clone();
    let worker = host.clone();
    let io = store.clone();
    let commands = manifests.clone();
    rt.state.submit = Some(Box::new(move |edit| {
        edit.save(
            &io,
            &commands,
            &mut worker_active.borrow_mut(),
            worker.as_ref(),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }));
    rt.frame(0.);
    for step in steps {
        let Record(target, spec) = step else {
            if let External(value) | DiskOnly(value) = step {
                cx.collect("external");
                let (_, mut raw) = store.read().unwrap();
                raw["hotkeys"]
                    .as_table_mut()
                    .unwrap()
                    .insert("p.two".into(), value.into());
                fs::write(&path, toml::to_string(&raw).unwrap()).unwrap();
            }
            if matches!(step, DiskOnly(_)) {
                continue;
            }
            cx.collect("reload");
            let desktop::Reload {
                config: disk,
                raw,
                bindings,
            } = desktop::read_and_reconcile(
                &store,
                &mut active.borrow_mut(),
                host.as_ref(),
                &manifests,
            )
            .unwrap();
            bindings.unwrap();
            let live = host
                .0
                .lock()
                .unwrap()
                .live
                .values()
                .cloned()
                .collect::<HashMap<_, _>>();
            let expected = std::iter::once((None, disk.hotkey.parse().unwrap()))
                .chain(
                    disk.bindings(&manifests)
                        .into_iter()
                        .map(|(cmd, key)| (Some(cmd), key)),
                )
                .collect::<HashMap<_, _>>();
            assert_eq!(
                live, expected,
                "reload must reconcile before any further edits"
            );
            let s = &mut rt.state;
            let clean =
                !s.pages[1].rows.iter().any(Row::busy) && !matches!(s.recording, Some((1, _)));
            s.merge_reload(s.reload_snapshot(), &disk, &raw);
            if clean {
                for (_, key, _, value) in disk.effective(&manifests) {
                    assert_eq!(display(&s.row(s.index("hotkeys", &key)).value), value)
                }
            }
            continue;
        };
        let name = ["hotkey", "p.one", "p.two"][target];
        let page = if target == 0 { "general" } else { "hotkeys" };
        cx.collect(page);
        let idx = rt.state.index(page, name);
        rt.update(move |s, _| s.page = idx.0);
        rt.frame(0.02);
        let before = fs::read_to_string(&path).unwrap();
        let disk = Config::parse(&before);
        let previous = host.0.lock().unwrap().live.clone();
        let start = host.0.lock().unwrap().calls.len();
        let old = display(&rt.state.row(idx).value);
        let label = if rt.state.recording == Some(idx) {
            "Press keys…".into()
        } else if old.is_empty() {
            "Not set".into()
        } else {
            old.parse::<Shortcut>()
                .unwrap()
                .keycaps()
                .join(if cfg!(target_os = "macos") { "" } else { " + " })
        };
        if cfg!(target_os = "macos") && old == "ctrl+alt+shift+cmd+g" {
            for glyph in "⌘⌥⌃⇧".chars() {
                assert!(label.contains(glyph));
            }
        }
        assert!(
            format!("{:?}", rt.accessibility_json()).contains(&label),
            "{label}"
        );
        rt.click(&format!("record-{name}"));
        assert_eq!(rt.state.recording, Some(idx));
        rt.key(match spec {
            "escape" => Key::Escape.into(),
            "" => Key::Backspace.into(),
            _ => KeyEvent {
                key: Key::Text(spec.strip_prefix("ctrl+").unwrap_or(spec).into()),
                mods: if spec.starts_with("ctrl+") {
                    Mods::CTRL
                } else {
                    Mods::default()
                },
            },
        });
        rt.frame(0.02);
        let g = host.0.lock().unwrap();
        let calls = &g.calls[start..];
        let after = fs::read_to_string(&path).unwrap();
        let ignored = target == 0 && spec.is_empty();
        assert_eq!(rt.state.recording, ignored.then_some(idx));
        let row = rt.state.row(idx);
        let conflict = store::bindings(&disk, &manifests)
            .into_iter()
            .find(|(other, _, v)| {
                other != name
                    && !spec.is_empty()
                    && v.parse::<Shortcut>()
                        .is_ok_and(|k| Some(k) == spec.parse().ok())
            });
        if ignored || matches!(spec, "escape" | "z" | "ctrl+x") || conflict.is_some() {
            if let Some((_, title, _)) = conflict {
                cx.collect("conflict");
                assert!(row.error.as_ref().unwrap().contains(&title));
            } else if spec == "ctrl+x" {
                cx.collect("refused");
                assert_eq!(row.error.as_deref(), Some("Reserved"));
            } else if spec == "z" {
                cx.collect("bare");
                assert!(row.error.is_some());
            } else {
                cx.collect(if ignored { "main backspace" } else { "cancel" });
                assert!(row.error.is_none());
            }
            assert_eq!(calls, if spec == "ctrl+x" { &["bind"][..] } else { &[] });
            assert_eq!(g.live, previous);
            assert_eq!(before, after);
            assert_eq!(display(&row.value), old);
            continue;
        }
        cx.collect(if spec.is_empty() { "disable" } else { "save" });
        assert!(row.error.is_none(), "{:?}", row.error);
        assert_eq!(display(&row.value), spec);
        if calls.len() > 1 {
            assert_eq!(calls, ["bind", "unbind"]);
        }
        let parsed = Config::parse(&after);
        assert!(parsed.errors.is_empty());
        assert_eq!(
            if target == 0 {
                &parsed.hotkey
            } else {
                &parsed.hotkeys[name]
            },
            spec
        );
        let mut expected = HashMap::from([(None, parsed.hotkey.parse::<Shortcut>().unwrap())]);
        for (cmd, _, _, value) in parsed.effective(&manifests) {
            if !value.is_empty() {
                expected.insert(Some(cmd), value.parse().unwrap());
            }
        }
        assert_eq!(g.live.len(), expected.len());
        assert_eq!(
            g.live.values().cloned().collect::<HashMap<_, _>>(),
            expected
        );
    }
}

#[test]
fn recorder_transactions() {
    let action = gens::constant_from([
        Reload,
        Record(0, ""),
        Record(0, "escape"),
        Record(0, "ctrl+b"),
        Record(0, "ctrl+c"),
        Record(0, "ctrl+x"),
        Record(1, "ctrl+a"),
        Record(1, ""),
        Record(1, "ctrl+c"),
        Record(1, "ctrl+x"),
        Record(2, "ctrl+b"),
        Record(2, "ctrl+d"),
        Record(2, "ctrl+c"),
        Record(2, ""),
        Record(2, "escape"),
        Record(2, "z"),
    ]);
    let report = property(gens::vec(action, 1..=8), exercise)
        .example(vec![External("ctrl+alt+shift+cmd+g"), Record(2, "escape")])
        .example(vec![
            External("Control+C"),
            Record(0, "ctrl+c"),
            Record(2, "ctrl+c"),
        ])
        .example(vec![
            Record(1, ""),
            Record(2, "ctrl+b"),
            Record(0, ""),
            Record(0, "escape"),
        ])
        .example(vec![DiskOnly("CoNtRoL+C"), Record(0, "ctrl+c")])
        .runs(10)
        .slow_case_ms(Some(8_000))
        .total_generation_timeout_ms(Some(60_000))
        .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[test]
fn external_binding_survives_other_saves() {
    let values = ["ctrl+c", "CONTROL+D"];
    let edits = [Record(0, "ctrl+b"), Record(1, ""), Record(0, "ctrl+g")];
    let mut cases = property(
        (gens::constant_from(values), gens::constant_from(edits)),
        |cx, (value, edit)| exercise(cx, vec![External(value), edit]),
    );
    for value in values {
        for edit in edits {
            cases = cases.example((value, edit));
        }
    }
    // All six cases run as pinned examples before the random exploration phase.
    cases
        .runs(0)
        .slow_case_ms(Some(8_000))
        .total_generation_timeout_ms(Some(60_000))
        .check();
}
