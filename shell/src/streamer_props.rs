//! Check the tree after each transition, plus the image sources Rune's tree omits.
//! Subtitles and metadata are public by contract (design.md, Streamer mode).
use super::*;
use rune::{Env, Key, Mods, PhysicalInput, PhysicalKeyCode as Code};
use sigil_core::{
    Action, Detail, Effect, Field, Form, Frecency, Hit, Icon, ImageSrc, Item, ItemKey, ItemRef,
    Metadata, Outcome, PluginId, Query, Screen, Section, Stratum, View,
};
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("privacy");
struct Rows {
    columns: u8,
    sections: Vec<Section>,
    query: std::rc::Rc<std::cell::RefCell<String>>,
}
impl View for Rows {
    fn title(&self) -> &str {
        "History"
    }
    fn screen(&self) -> Screen<'_> {
        let sections = &self.sections;
        match self.columns {
            0 => Screen::List { sections },
            columns => Screen::Grid { columns, sections },
        }
    }
    fn set_query(&mut self, q: &str) {
        self.query.replace(q.into());
    }
    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        Some(Detail {
            markdown: format!("Body{}", key.as_str()),
            image: Some(image()),
            metadata: vec![
                Metadata::new("Time", "Yesterday"),
                Metadata::new("Filename", "private-name.png").sensitive(),
            ],
        })
    }
}

fn image() -> ImageSrc {
    ImageSrc::Bytes {
        id: 351,
        data: include_bytes!("../assets/fixtures/docs.png")
            .as_slice()
            .into(),
    }
}

fn runtime() -> rune::Runtime<Shell> {
    crate::launcher()
        .with_state(Shell::new(None, vec![], vec![]))
        .headless_runtime(SIZE, Env::new(true, 1.))
}

fn alt(rt: &mut rune::Runtime<Shell>, key: Code, pressed: bool) {
    rt.physical_with_fallback(
        PhysicalInput::Key {
            key,
            pressed,
            mods: if pressed { Mods::default() } else { Mods::ALT },
            repeat: false,
            text: None,
            consumed_mods: Default::default(),
        },
        None,
    );
    flags(rt, if pressed { Mods::ALT } else { Mods::default() });
}

fn flags(rt: &mut rune::Runtime<Shell>, mods: Mods) {
    rt.physical_with_fallback(PhysicalInput::Modifiers(mods), None);
}

fn effects(rt: &mut rune::Runtime<Shell>, batch: Vec<Effect>) {
    rt.update(|s, tx| s.finish(ID, Outcome::Done(batch), tx));
    rt.frame(0.02);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Next,
    Press,
    Release,
    Snapshot(Mods),
    Blur,
    Navigate,
    Cancel,
    Toggle,
    Edit,
    Erase,
    Menu,
}

#[tear_pbt::test]
fn view_privacy() {
    use Step::*;
    let label = gens::constant_from(["Text", "Image", "鍵"]);
    let steps = gens::vec(
        gens::constant_from([
            Next, Press, Release, Blur, Navigate, Cancel, Toggle, Edit, Erase, Menu,
        ]),
        1..=6,
    );
    let report = property(
        (
            gens::constant_from([0u8, 0, 1, 2]),
            label,
            gens::vec(gens::constant_from([false, true]), 0..=2),
            // Even a one-character prefix must be distinct from tree labels and keys.
            gens::constant_from(["§xyz", "私密", "🦆🔏"]),
            steps,
        ),
        |cx, (columns, label, extra, q, steps)| {
            cx.collect(if columns == 0 { "list" } else { "grid" });
            let items: Vec<_> = [true, true, false]
                .into_iter()
                .chain(extra)
                .enumerate()
                .map(|(i, private)| {
                    let item = Item::new(
                        i.to_string(),
                        format!("Title{i}"),
                        Action::new("Open", Effect::Close),
                    )
                    .subtitle(format!("Time{i}"))
                    .icon(Icon::Image(image()));
                    if private { item.sensitive(label) } else { item }
                })
                .collect();
            let query = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
            let rows = Rows {
                columns,
                sections: vec![Section {
                    title: None,
                    items: items.clone(),
                }],
                query: query.clone(),
            };
            let mut rt = runtime();
            rt.frame(0.);
            rt.update(|s, tx| s.push(ID, Box::new(rows), tx));
            rt.frame(0.02);
            let mut on = false;
            let key = if columns == 0 {
                Code::AltLeft
            } else {
                Code::AltRight
            };
            let mut held = false;
            let mut down = false;
            // The opening hotkey may leave either modifier down when the view appears.
            let chord = Mods {
                alt: true,
                ..Mods::CMD
            };
            let remaining = if columns == 0 { Mods::CMD } else { Mods::ALT };
            for step in [
                Edit,
                Toggle,
                Snapshot(chord),
                Snapshot(remaining),
                Snapshot(Mods::default()),
            ]
            .into_iter()
            .chain([Press, Next, Release, Press])
            .chain(steps)
            {
                cx.collect(format!("{step:?}"));
                match step {
                    Snapshot(mods) => flags(&mut rt, mods),
                    Press if down => {}
                    Press => {
                        down = true;
                        held = on
                            && rt.state.list.action.is_none()
                            && items[rt.state.list.index].sensitive.is_some();
                        alt(&mut rt, key, true);
                    }
                    Release | Blur => {
                        held = false;
                        down = false;
                        if matches!(step, Blur) {
                            rt.physical_input(PhysicalInput::FocusLost);
                        } else {
                            alt(&mut rt, key, false);
                        }
                    }
                    Next => {
                        held = false;
                        rt.update(|s, _| {
                            s.list.step(true);
                            s.refresh_preview();
                        });
                    }
                    Navigate => {
                        held = false;
                        rt.update(|s, tx| {
                            s.push(ID, Box::new(Page(false)), tx);
                            assert!(s.preview_hold.is_none());
                            assert!(s.pop(tx));
                        });
                    }
                    Toggle => {
                        held = false;
                        on = !on;
                        effects(&mut rt, vec![Effect::ToggleStreamerMode]);
                    }
                    Erase if rt.state.input.text.is_empty() => continue,
                    Menu => {
                        held = false;
                        rt.update(Shell::toggle_actions);
                    }
                    Edit | Erase | Cancel => {
                        held = false;
                        let key = match step {
                            Cancel => Key::Left,
                            Edit => Key::Text(q.into()),
                            Erase => Key::Backspace,
                            _ => unreachable!(),
                        };
                        rt.key(key.into());
                    }
                }
                if down {
                    flags(&mut rt, Mods::ALT);
                }
                rt.frame(0.02);
                assert_eq!(
                    rt.state.preview_hold.as_ref(),
                    held.then(|| &rt.state.list.selected().unwrap().item)
                );
                let tree = format!("{:?}", rt.accessibility_json());
                assert_eq!(rt.state.streamer, on);
                assert_eq!(rt.state.input.is_secure(), on);
                let current = query.borrow();
                assert_eq!(rt.state.input.text, *current);
                if on && !current.is_empty() {
                    assert!(!tree.contains(current.as_str()), "query leaked");
                }
                assert_eq!(rt.state.list.hits.len(), items.len());
                for (i, (hit, item)) in rt.state.list.hits.iter().zip(&items).enumerate() {
                    let private = on && item.sensitive.is_some();
                    let selected = i == rt.state.list.index;
                    let hidden = private && !(held && selected);
                    assert_eq!(hit.data.actions.len(), 1);
                    assert_eq!(hit.data.actions.iter().next().unwrap().title, "Open");
                    assert_eq!(hit.data.subtitle, item.subtitle);
                    assert_eq!(tree.contains(&format!("Body{i}")), selected && !hidden);
                    if private {
                        assert!(!tree.contains(&item.title));
                        assert_eq!(hit.data.title, format!("{label} ••••••"));
                        assert!(matches!(hit.data.icon, Icon::Symbol("private")));
                    } else {
                        assert_eq!(hit.data.title, item.title);
                        assert!(matches!(hit.data.icon, Icon::Image(_)));
                    }
                    if selected {
                        let preview = rt.state.stack.last().unwrap().preview.as_ref().unwrap();
                        assert_eq!(preview.hidden, hidden);
                        assert_eq!(preview.image.is_none(), hidden);
                        assert!(
                            tree.contains(
                                if hidden {
                                    "Hidden in streamer mode".into()
                                } else {
                                    format!("Body{i}")
                                }
                                .as_str()
                            )
                        );
                        assert!(tree.contains("Yesterday"));
                        assert!(tree.contains(&hit.data.title));
                        // The Filename row is retained while hidden, but its
                        // sensitive basename appears in the tree only when the
                        // preview is revealed (or was never masked). Every
                        // step above (press/release, navigation, blur,
                        // toggle, cancel/edit/menu) re-checks this.
                        assert!(tree.contains("Filename"), "filename row retained");
                        assert_eq!(
                            tree.contains("private-name.png"),
                            !hidden,
                            "sensitive basename visible only when revealed"
                        );
                        assert!(preview.metadata.iter().any(|(key, value, sensitive)| {
                            key.as_ref() == "Time" && value.as_ref() == "Yesterday" && !sensitive
                        }));
                        assert!(preview.metadata.iter().any(|(key, value, sensitive)| {
                            key.as_ref() == "Filename"
                                && *sensitive
                                && value.as_ref()
                                    == if hidden {
                                        "••••••"
                                    } else {
                                        "private-name.png"
                                    }
                        }));
                    }
                }
            }
            rt.update(Shell::hide);
            assert!(rt.state.preview_hold.is_none());
            assert!(rt.state.stack.is_empty());
        },
    )
    .example((2, "Image", vec![], "§xyz", vec![Menu, Menu, Release, Press]))
    .example((
        0,
        "Text",
        vec![],
        "私密",
        vec![Erase, Erase, Release, Press, Blur],
    ))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn pointer_privacy() {
    use rune::WheelEvent;
    let report = property(
        (
            gens::constant_from(["query", "history-preview", "Source", "footer-actions"]),
            gens::bool(),
            gens::bool(),
        ),
        |cx, (target, press, same_frame)| {
            let mut rt = crate::launcher().headless_runtime(SIZE, Env::new(true, 1.));
            rt.update(|s, _| fixture::history(s, true, fixture::seed_long_clipboard));
            rt.frame(0.);
            rt.key(Key::Text("PROJECT".into()).into());
            rt.frame(0.02);
            let check = |rt: &mut rune::Runtime<Shell>, visible| {
                rt.frame(0.02);
                let tree = format!("{:?}", rt.accessibility_json());
                assert!(tree.contains("Text ••••••") && !tree.contains("PROJECT"));
                assert_eq!(rt.state.list.selected().unwrap().data.title, "Text ••••••");
                assert_eq!(tree.contains("Project handoff"), visible);
                assert_eq!(rt.state.preview_hold.is_some(), visible);
            };
            let (x, y) = if target == "Source" {
                let [x, y, w, h] = rt
                    .elements()
                    .iter()
                    .find(|e| e.text.as_deref() == Some(target))
                    .unwrap()
                    .rect;
                (x + w / 2., y + h / 2.)
            } else {
                rt.find(target).unwrap()
            };
            cx.collect(format!("{target} press={press} same_frame={same_frame}"));
            alt(&mut rt, Code::AltLeft, true);
            if !same_frame {
                rt.pointer_move(x, y);
                check(&mut rt, true);
            }
            if press {
                rt.pointer_down(x, y);
                check(&mut rt, false);
                rt.pointer_up(x, y);
            } else {
                rt.wheel_event(WheelEvent::new(0., -48.).at(x, y).mods(Mods::ALT));
            }
            flags(&mut rt, Mods::ALT);
            check(&mut rt, !press && target == "history-preview");
            if press && target == "footer-actions" {
                assert!(rt.find("actions").is_some());
                rt.key(Key::Escape.into());
                check(&mut rt, false);
            }
            alt(&mut rt, Code::AltLeft, false);
            check(&mut rt, false);
            alt(&mut rt, Code::AltLeft, true);
            check(&mut rt, true);
            let line_y = |rt: &rune::Runtime<Shell>| {
                rt.elements()
                    .iter()
                    .find(|e| {
                        e.text
                            .as_deref()
                            .is_some_and(|t| t.contains("Project handoff"))
                    })
                    .unwrap()
                    .rect[1]
            };
            let before = line_y(&rt);
            let (x, y) = rt.find("history-preview").unwrap();
            rt.wheel_event(WheelEvent::new(0., -48.).at(x, y).mods(Mods::ALT));
            check(&mut rt, true);
            assert!(line_y(&rt) < before, "long clip must scroll");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn empty_history_query_privacy() {
    let report = property(
        gens::vec(gens::constant_from(["§xyz", "私密", "🦆🔏"]), 1..=3),
        |_, edits| {
            let mut rt = App::new(spec())
                .with_state(Shell::new(None, vec![], vec![]))
                .headless_runtime(SIZE, Env::new(true, 1.));
            rt.frame(0.);
            effects(&mut rt, vec![Effect::ToggleStreamerMode]);
            assert!(!rt.state.input.is_secure());
            let rows = Rows {
                columns: 0,
                sections: vec![],
                query: Default::default(),
            };
            let query = rows.query.clone();
            rt.update(|s, tx| s.push(PluginId("clipboard"), Box::new(rows), tx));
            rt.frame(0.02);
            assert!(rt.state.input.is_secure());
            let mut typed = String::new();
            for edit in edits {
                typed.push_str(edit);
                rt.key(Key::Text(edit.into()).into());
                rt.frame(0.02);
                assert!(rt.state.list.hits.is_empty());
                assert_eq!(*query.borrow(), typed);
                assert!(rt.state.input.is_secure());
                assert!(!format!("{:?}", rt.accessibility_json()).contains(&typed));
            }
            for on in [false, true] {
                effects(&mut rt, vec![Effect::ToggleStreamerMode]);
                assert_eq!(rt.state.input.is_secure(), on);
                assert_eq!(rt.state.input.text, typed);
            }
            rt.key(Key::Escape.into());
            rt.frame(0.02);
            assert!(rt.state.stack.is_empty());
            assert!(!rt.state.input.is_secure());
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs", report.runs);
}

#[tear_pbt::test]
fn root_privacy() {
    let report = property(
        (
            gens::constant_from(["qzx", "vwx", "zzq"]),
            gens::u8_range(2..=4),
        ),
        |cx, (needle, n)| {
            let mut rt = runtime();
            rt.frame(0.);
            let items = (0..n)
                .map(|i| {
                    Item::new(
                        i.to_string(),
                        format!("{needle} Vault{i}"),
                        Action::new("Open", Effect::Close),
                    )
                    .sensitive("Key")
                })
                .collect();
            rt.state.registry.host(ID).publish(items);
            rt.frame(0.02);
            effects(&mut rt, vec![Effect::ToggleStreamerMode]);
            rt.key(Key::Text(needle.into()).into());
            rt.frame(0.02);
            assert!(!rt.state.input.is_secure());
            cx.collect(format!("{n} matches"));
            for phase in 0..3 {
                let tree = format!("{:?}", rt.accessibility_json());
                let hits: Vec<_> = rt
                    .state
                    .list
                    .hits
                    .iter()
                    .filter(|h| h.item.plugin == ID)
                    .collect();
                assert_eq!(hits.len(), usize::from(n));
                assert!(tree.contains("Key ••••••"));
                assert!(!tree.contains("Vault"));
                assert!(hits.iter().all(|h| h.data.title == "Key ••••••"));
                assert!(rt.state.preview_hold.is_none());
                if phase == 0 {
                    alt(&mut rt, Code::AltLeft, true);
                    rt.frame(0.02);
                }
                if phase == 1 {
                    rt.update(Shell::hide);
                    rt.update(Shell::toggle);
                    rt.frame(0.02);
                    rt.key(Key::Text(needle.into()).into());
                    rt.frame(0.02);
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

struct Page(bool);
impl View for Page {
    fn title(&self) -> &str {
        "Settings"
    }
    fn screen(&self) -> Screen<'_> {
        if self.0 {
            Screen::Form(Form {
                fields: vec![Field::password("token", "Token").value("SecretValue")],
                submit_title: "Save".into(),
            })
        } else {
            Screen::Detail(Detail {
                markdown: "Public info".into(),
                image: None,
                metadata: vec![],
            })
        }
    }
}

#[tear_pbt::test]
fn feedback_privacy() {
    let report = property(
        (
            gens::constant_from([true, false]),
            gens::vec(gens::constant_from([0, 1, 2]), 1..=5),
        ),
        |cx, (form, steps)| {
            cx.collect(if form { "form" } else { "detail" });
            let mut rt = App::new(spec())
                .with_state(Shell::new(None, vec![], vec![]))
                .headless_runtime(SIZE, Env::new(true, 1.));
            rt.frame(0.);
            rt.update(|s, tx| s.push(ID, Box::new(Page(form)), tx));
            rt.frame(0.02);
            let mut on = false;
            for step in steps {
                let hud = Effect::SensitiveHud {
                    text: "PrivateResult".into(),
                    masked: "MaskedResult".into(),
                };
                on ^= step != 0;
                cx.collect(if on { "masked" } else { "clear" });
                effects(
                    &mut rt,
                    match step {
                        0 => vec![hud],
                        1 => vec![hud, Effect::ToggleStreamerMode],
                        _ => vec![Effect::ToggleStreamerMode, hud],
                    },
                );
                let tree = format!("{:?}", rt.accessibility_json());
                assert!(!tree.contains("SecretValue"));
                assert_eq!(tree.contains("PrivateResult"), !on);
                assert_eq!(tree.contains("MaskedResult"), on);
            }
            // The main runtime skips independent windows. Drain and frame the
            // real overlay host separately, without a desktop or a GPU.
            let mut app = App::new(spec());
            rt.state.toast = Some(toast::Toast::install(&mut app));
            let mut overlay = app.overlays.pop().unwrap().into_overlay_host();
            rt.update(Shell::hide);
            effects(
                &mut rt,
                vec![Effect::SensitiveHud {
                    text: "HiddenResult".into(),
                    masked: "SafeToast".into(),
                }],
            );
            assert!(rt.state.hud.is_none());
            overlay.app.drain_updates();
            overlay.app.frame_split(0., 0.02);
            let tree = format!("{:?}", overlay.app.rt().accessibility_json());
            assert_eq!(tree.contains("HiddenResult"), !on, "{tree}");
            assert_eq!(tree.contains("SafeToast"), on, "{tree}");
            rt.update(Shell::toggle);
            rt.frame(0.02);
            assert!(!format!("{:?}", rt.accessibility_json()).contains("HiddenResult"));
        },
    )
    .runs(12)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn root_execution_privacy_and_affinity_gates() {
    let query = "zqx7";
    let report = property(
        (gens::bool(), gens::bool(), gens::bool()),
        |cx, (sensitive, suggested, streamer)| {
            cx.collect(format!(
                "sensitive={sensitive} suggested={suggested} streamer={streamer}"
            ));
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("frecency.json");
            let item_ref = ItemRef {
                plugin: ID,
                key: "gate-item".into(),
            };
            let mut item = Item::new(
                "gate-item",
                "Gate Item",
                Action::new("Open", Effect::Hud("ran".into())),
            );
            if sensitive {
                item = item.sensitive("Key");
            }
            let hit = Hit {
                item: item_ref.clone(),
                data: std::sync::Arc::new(item),
                stratum: if suggested {
                    Stratum::Suggested
                } else {
                    Stratum::Normal
                },
                score: 0,
            };
            let mut rt = runtime();
            rt.state.history = Some(Frecency::load(&path));
            rt.frame(0.);
            rt.key(Key::Text(query.into()).into());
            for _ in 0..3 {
                rt.frame(0.02);
            }
            rt.state.streamer = streamer;
            rt.update(|s, _| s.list.replace(vec![hit]));
            rt.key(Key::Enter.into());
            for _ in 0..3 {
                rt.frame(0.02);
            }
            let expect_affinity = !sensitive && !suggested && !streamer;
            let expect_usage = if sensitive { 0. } else { 1. };
            let snapshot = rt.state.history.as_ref().unwrap().snapshot(0);
            assert_eq!(
                snapshot.usage(&item_ref),
                expect_usage,
                "global usage for sensitive={sensitive} suggested={suggested} streamer={streamer}"
            );
            let affinity = snapshot.affinity(&Query::new(query), &item_ref);
            if expect_affinity {
                assert!(
                    affinity > 0.,
                    "normal execution records affinity for query {query:?}"
                );
            } else {
                assert_eq!(
                    affinity, 0.,
                    "no affinity for sensitive={sensitive} suggested={suggested} streamer={streamer} query={query:?}"
                );
            }
            if sensitive {
                assert!(
                    !path.exists(),
                    "sensitive execution records neither usage nor affinity"
                );
                return;
            }
            let raw = std::fs::read_to_string(&path).expect("non-sensitive execution saves");
            let loaded = Frecency::load(&path).snapshot(0);
            assert_eq!(
                loaded.usage(&item_ref),
                expect_usage,
                "persisted global usage"
            );
            let loaded_affinity = loaded.affinity(&Query::new(query), &item_ref);
            if expect_affinity {
                assert!(loaded_affinity > 0., "persisted affinity for {query:?}");
                assert!(raw.contains(query), "raw history stores affinity query");
            } else {
                assert_eq!(loaded_affinity, 0., "persisted affinity absent for {query:?}");
                assert!(
                    !raw.contains(query),
                    "raw history must not leak query {query:?} (suggested={suggested} streamer={streamer})"
                );
            }
        },
    )
    .example((false, false, false))
    .example((true, false, false))
    .example((false, true, false))
    .example((false, false, true))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
