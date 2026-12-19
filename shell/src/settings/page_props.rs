//! Real Rune events through submit; worker replies permuted separately.
use super::*;
use rune::{Env, Key, Runtime};
use std::{cell::RefCell, fs, rc::Rc};
use tear_pbt::prelude::*;

fn frame(rt: &mut Runtime<Preferences>) {
    rt.frame(0.02);
}

#[tear_pbt::test(runs = 10)]
fn schema_events() {
    let report = property(
        (
            gens::constant_from([
                "text", "folder", "integer", "decimal", "list", "secret", "choice", "toggle",
                "hotkey", "channel", "check",
            ]),
            gens::bool(),
            gens::bool(),
            gens::constant_from(["x", "é", "a,b", " "]),
        ),
        |cx, (kind, alt, blur, word)| {
            cx.collect(kind);
            let empty = V::String(String::new());
            let (control, default) = match kind {
                "text" => (K::Text, empty),
                "folder" => (K::Folder, empty),
                "integer" | "decimal" => (
                    K::Number {
                        min: 0.,
                        max: 2.,
                        integer: kind == "integer",
                    },
                    V::Integer(0),
                ),
                "list" => (K::List, V::List(vec![])),
                "secret" => (
                    K::Secret {
                        account: "test.sample".into(),
                    },
                    empty,
                ),
                "choice" => (
                    K::Choice(vec![
                        ("a".into(), "First".into()),
                        ("b".into(), "Second".into()),
                    ]),
                    V::String("a".into()),
                ),
                "toggle" => (K::Toggle, V::Bool(alt)),
                _ => (K::Hotkey, V::String("ctrl+k".into())),
            };
            let mut fields = vec![SettingField {
                kind: control,
                key: "sample".into(),
                label: "Sample".into(),
                help: String::new(),
                default: default.clone(),
            }];
            if alt {
                fields.insert(
                    0,
                    SettingField {
                        kind: K::Text,
                        key: "other".into(),
                        label: "Other".into(),
                        help: String::new(),
                        default: V::String("stable".into()),
                    },
                );
            }
            let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
            let (page, key) = match kind {
                "channel" | "check" => ("updates", kind),
                _ => ("test", "sample"),
            };
            if page == "test" {
                rt.state.pages.push(Page::new(
                    "test",
                    "Test",
                    "settings",
                    SettingsSchema { fields },
                    &Config::default(),
                    &toml::Table::new(),
                ));
            }
            let idx = rt.state.index(page, key);
            let p = idx.0;
            let log = Rc::new(RefCell::new(Vec::new()));
            let writes = log.clone();
            rt.state.submit = Some(Box::new(move |edit| {
                assert_eq!((edit.page, edit.key.as_str()), (page, key));
                writes.borrow_mut().push(match &edit.change {
                    Change::Field(v) => v.clone(),
                    Change::Set(_) => V::Bool(true),
                    _ => panic!(),
                });
                Ok(())
            }));
            frame(&mut rt);
            rt.click(&format!("page-{page}"));
            frame(&mut rt);
            assert_eq!(rt.state.page, p);
            let expected = match kind {
                "channel" => {
                    rt.click_by_role("button", "Dev");
                    Some(V::String("dev".into()))
                }
                "check" => {
                    rt.click_by_role("switch", "Check automatically");
                    Some(V::Bool(false))
                }
                "toggle" => {
                    rt.click_by_role("switch", "Sample");
                    Some(V::Bool(!alt))
                }
                "choice" => {
                    rt.click_by_role("button", "Second");
                    Some(V::String("b".into()))
                }
                "hotkey" => {
                    rt.click("record-sample");
                    frame(&mut rt);
                    assert_eq!(rt.state.recording, Some(idx));
                    rt.key(Key::Backspace.into());
                    Some(V::String(String::new()))
                }
                _ => {
                    let (typed, want) = match kind {
                        "integer" if alt => ("2", Some(V::Integer(2))),
                        "integer" => ("1.5", None),
                        "decimal" if alt => ("1.5", Some(V::Float(1.5))),
                        "decimal" => ("3", None),
                        "secret" => (word, (!word.trim().is_empty()).then_some(V::Bool(true))),
                        "list" => (word, Some(V::List(vec![word.into()]))),
                        _ => (word, Some(V::String(word.into()))),
                    };
                    match kind {
                        "list" => rt.click_by_role("button", "Add entry"),
                        "secret" => rt.click_by_role("button", "Set key"),
                        _ => rt.click(&format!("edit-{p}-{}", idx.1)),
                    }
                    frame(&mut rt);
                    if matches!(kind, "integer" | "decimal") {
                        rt.key(Key::End.into());
                        rt.key(Key::Backspace.into());
                    }
                    rt.key(Key::Text(typed.into()).into());
                    frame(&mut rt);
                    assert!(rt.state.row(idx).dirty);
                    assert!(log.borrow().is_empty(), "submitted while typing");
                    assert_eq!(rt.state.row(idx).value, default);
                    if blur && kind != "secret" {
                        cx.collect("blur");
                        rt.click("page-general");
                        frame(&mut rt);
                        rt.click("page-test");
                    } else {
                        cx.collect("enter");
                        rt.key(Key::Enter.into());
                    }
                    want
                }
            };
            frame(&mut rt);
            assert_eq!(log.borrow().as_slice(), expected.as_slice());
            if let Some(v) = expected {
                assert!(rt.state.row(idx).error.is_none());
                if kind == "secret" {
                    assert!(rt.state.row(idx).stored);
                } else {
                    assert_eq!(rt.state.row(idx).value, v);
                }
                if kind == "list" {
                    rt.click_by_role("button", "Remove");
                    frame(&mut rt);
                    assert!(rt.state.row(idx).entries.is_empty());
                    assert_eq!(log.borrow()[1], V::List(vec![]));
                }
            } else {
                cx.collect("invalid");
                assert_eq!(rt.state.row(idx).value, default);
                let error = rt.state.row(idx).error.clone().unwrap();
                assert!(format!("{:?}", rt.accessibility_json()).contains(&error));
            }
        },
    )
    .example(("channel", false, false, "x"))
    .example(("check", false, false, "x"))
    .example(("list", true, true, "a,b"))
    .example(("integer", false, false, "x"))
    .example(("toggle", false, false, "x"))
    .example(("choice", true, true, "x"))
    .example(("decimal", true, true, "x"))
    .example(("folder", false, false, "é"))
    .example(("text", true, true, "é"))
    .example(("secret", false, false, " "))
    .example(("hotkey", false, false, "x"))
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
#[derive(Clone, Copy, Debug)]
enum Action {
    Type,
    Submit,
    Reload,
    Oldest,
    Newest,
    Fail,
    Late,
}
#[tear_pbt::test]
fn worker_interleavings() {
    use Action::*;
    let report = property(
        gens::vec(
            gens::constant_from([Type, Submit, Submit, Reload, Oldest, Newest, Fail, Late]),
            1..=20,
        ),
        |cx, steps| {
            let mut s = Preferences::new(vec![], &Config::default(), &toml::Table::new());
            let idx = s.index("clipboard", "max_entries");
            let mut pending = Vec::new();
            let mut retired = Vec::new();
            for (n, step) in steps.into_iter().enumerate() {
                let before = s.revision(idx);
                let row = s.row(idx);
                let snapshot = (
                    row.value.clone(),
                    row.edit.text.clone(),
                    row.error.clone(),
                    row.dirty,
                );
                let marker = row.pending;
                let count = n as i64 + 1;
                match step {
                    Type => {
                        let r = s.row(idx);
                        r.edit.replace_text(count.to_string());
                        r.changed();
                    }
                    Submit => {
                        if marker.is_some() {
                            cx.collect("overlap");
                        }
                        let r = s.row(idx);
                        r.edit.replace_text(count.to_string());
                        r.changed();
                        let rev = s.begin_save(idx);
                        assert_eq!(s.row(idx).pending, Some(rev.input));
                        pending.push((rev, V::Integer(count)));
                    }
                    Reload => {
                        let text = format!("[plugins.clipboard]\nmax_entries={}", 100 + count);
                        s.merge_reload(
                            s.reload_snapshot(),
                            &Config::parse(&text),
                            &toml::from_str(&text).unwrap(),
                        );
                        let now = s.revision(idx);
                        let r = s.row(idx);
                        if snapshot.3 || marker.is_some() {
                            cx.collect(if snapshot.3 { "draft" } else { "pending" });
                            assert!(now == before);
                            assert_eq!(r.pending, marker);
                            assert_eq!(
                                (&r.value, &r.edit.text, &r.error, r.dirty),
                                (&snapshot.0, &snapshot.1, &snapshot.2, snapshot.3)
                            );
                        } else {
                            cx.collect("refresh");
                            assert_ne!(now.page, before.page);
                            assert_eq!(r.value, V::Integer(100 + count));
                            assert_eq!(r.edit.text, (100 + count).to_string());
                        }
                    }
                    _ => {
                        let (rev, v) = if matches!(step, Late) {
                            let Some(pair) = retired.last().cloned() else {
                                continue;
                            };
                            pair
                        } else {
                            if pending.is_empty() {
                                continue;
                            }
                            let pair = pending.remove(if matches!(step, Oldest) {
                                0
                            } else {
                                pending.len() - 1
                            });
                            retired.push(pair.clone());
                            pair
                        };
                        let failed = matches!(step, Fail | Late);
                        s.saved(
                            idx,
                            rev,
                            v.clone(),
                            if failed { Err("failed".into()) } else { Ok(()) },
                        );
                        let r = s.row(idx);
                        if rev != before || marker.is_none() {
                            cx.collect(if rev.page != before.page {
                                "old generation"
                            } else {
                                "obsolete"
                            });
                            assert_eq!(
                                (&r.value, &r.edit.text, &r.error, r.dirty),
                                (&snapshot.0, &snapshot.1, &snapshot.2, snapshot.3)
                            );
                            if rev.page != before.page || marker != Some(rev.input) {
                                assert_eq!(r.pending, marker);
                            } else {
                                assert!(r.pending.is_none());
                            }
                        } else {
                            assert!(r.pending.is_none());
                            if failed {
                                cx.collect("failed");
                                assert!(r.dirty);
                                assert_eq!(r.error.as_deref(), Some("failed"));
                                assert_eq!(r.value, snapshot.0);
                            } else {
                                cx.collect("success");
                                assert_eq!(r.value, v);
                                assert_eq!(r.edit.text, snapshot.1);
                                assert!(!r.dirty);
                            }
                        }
                    }
                }
            }
        },
    )
    .example(vec![Submit, Submit, Newest, Reload, Submit, Oldest])
    .example(vec![Submit, Newest, Reload, Submit, Late, Newest])
    .example(vec![Submit, Submit, Newest, Oldest, Reload])
    .example(vec![Submit, Type, Reload, Fail])
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

fn reopen(rt: &mut Runtime<Preferences>, path: &std::path::Path) {
    rt.request_close();
    let text = fs::read_to_string(path).unwrap();
    let config = Config::parse(&text);
    let raw = toml::from_str(&text).unwrap();
    rt.update(move |s, _| s.merge_reload(s.reload_snapshot(), &config, &raw));
    frame(rt);
}

#[tear_pbt::test(runs = 6)]
fn repair_and_reopen() {
    let report = property(
        (
            gens::constant_from(["false", "'many'", "[]"]),
            gens::constant_from([1, 2, 42]),
            gens::bool(),
        ),
        |cx, (bad, n, available)| {
            let dir = tests::scratch();
            let path = dir.path().join("config.toml");
            fs::write(
                &path,
                format!("[plugins.clipboard]\nmax_entries={bad}\n[plugins.quicklinks]\nlinks={n}"),
            )
            .unwrap();
            let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
            if !available {
                rt.state.manifests.retain(|m| m.id.0 != "quicklinks");
            }
            cx.collect(if available { "manifest" } else { "disabled" });
            frame(&mut rt);
            reopen(&mut rt, &path);
            rt.click("page-quicklinks");
            frame(&mut rt);
            let tree = format!("{:?}", rt.accessibility_json());
            assert!(
                tree.contains("Repair [plugins.quicklinks]") && tree.contains("Reveal config.toml")
            );
            let disabled = |rt: &Runtime<Preferences>| {
                rt.accessibility_tree()
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some("Manage in Sigil"))
                    .unwrap()
                    .1
                    .is_disabled()
            };
            assert!(disabled(&rt));
            rt.click("page-clipboard");
            frame(&mut rt);
            let idx = rt.state.index("clipboard", "max_entries");
            let page = &rt.state.pages[idx.0];
            assert!(page.broken.is_some());
            assert!(format!("{:?}", rt.accessibility_json()).contains("Showing defaults"));
            for (r, f) in page.rows.iter().zip(&page.schema.fields) {
                assert_eq!(r.value, f.default);
            }
            let store = Store {
                path: Some(path.clone()),
                vault: Arc::new(tests::Memory::default()),
            };
            rt.state.submit = Some(Box::new(move |edit| {
                store
                    .save(edit.page, &edit.schema, &edit.key, &edit.change, &[])
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }));
            let r = rt.state.row(idx);
            r.edit.replace_text(n.to_string());
            r.changed();
            rt.state.commit(idx);
            assert!(rt.state.pages[idx.0].broken.is_none());
            reopen(&mut rt, &path);
            assert_eq!(rt.state.row(idx).value, V::Integer(n));
            assert!(!format!("{:?}", rt.accessibility_json()).contains("Showing defaults"));
            fs::write(&path, format!("[plugins.clipboard]\nmax_entries={}", n + 1)).unwrap();
            reopen(&mut rt, &path);
            assert_eq!(rt.state.row(idx).edit.text, (n + 1).to_string());
            rt.click("page-quicklinks");
            frame(&mut rt);
            assert!(!format!("{:?}", rt.accessibility_json()).contains("Reveal config.toml"));
            assert_eq!(disabled(&rt), !available);
        },
    )
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn list_reset() {
    let report = property(
        gens::vec(gens::constant_from(["x", "a,b", "é"]), 0..=3),
        |cx, items| {
            cx.collect(if items.is_empty() {
                "empty"
            } else {
                "fallback"
            });
            let mut s = fixture();
            let mut schema = store::schema("scripts");
            let expected = V::List(items.into_iter().map(str::to_owned).collect());
            let idx = s.index("scripts", "extra_dirs");
            schema.fields[idx.1].default = expected.clone();
            let raw = toml::from_str("[plugins.scripts]\nextra_dirs=['custom']").unwrap();
            s.pages[idx.0] = Page::new(
                "scripts",
                "Scripts",
                "terminal",
                schema,
                &Config::default(),
                &raw,
            );
            let r = s.row(idx);
            assert_eq!(r.entries.remove(0).text, "custom");
            r.changed();
            s.commit(idx);
            let r = s.row(idx);
            let visible = V::List(r.entries.iter().map(|e| e.text.clone()).collect());
            assert_eq!(r.value, expected, "reset must commit the schema default");
            assert_eq!(visible, expected, "reset must render the schema default");
        },
    )
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test(runs = 12)]
fn shortcut_replies_follow_surviving_commands() {
    let report = property(
        (gens::bool(), gens::bool(), gens::bool()),
        |cx, (off_first, restore, reverse)| {
            let mut s = fixture();
            let all = s.manifests.clone();
            let mut disabled = all.clone();
            disabled.retain(|m| m.id.0 != "clipboard");
            let config = Config::default();
            let first = s.index("hotkeys", "emoji.pick");
            let second = s.index("hotkeys", "gif.search");
            let a = s.begin_save(first);
            let b = s.begin_save(second);
            let old = s.row(second).value.clone();
            let mut replies = [(first, a, Ok(())), (second, b, Err("reserved".to_string()))];
            if reverse {
                replies.reverse();
            }
            if off_first {
                cx.collect("toggle before replies");
                s.refresh_commands(disabled.clone(), &config);
            }
            for (n, (index, rev, result)) in replies.into_iter().enumerate() {
                s.saved(index, rev, V::String("ctrl+j".into()), result);
                if n == 0 && !off_first {
                    cx.collect("toggle between replies");
                    s.refresh_commands(disabled.clone(), &config);
                }
                if n == 0 && restore {
                    s.refresh_commands(all.clone(), &config);
                }
            }
            s.refresh_commands(all, &config);
            let emoji = s.row(s.index("hotkeys", "emoji.pick"));
            assert_eq!(emoji.value, V::String("ctrl+j".into()));
            assert!(!emoji.busy() && emoji.error.is_none());
            let gif = s.row(s.index("hotkeys", "gif.search"));
            assert_eq!(gif.value, old);
            assert_eq!(gif.error.as_deref(), Some("reserved"));
            assert!(gif.dirty && gif.pending.is_none());
        },
    )
    .example((true, false, true))
    .example((false, true, false))
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
