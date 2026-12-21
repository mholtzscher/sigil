//! Check the tree after each transition, plus the image sources Rune's tree omits.
//! Subtitles and metadata are public by contract (design.md, Streamer mode).
use super::*;
use rune::{Env, Key, KeyEvent, Mods};
use sigil_core::{
    Action, Detail, Effect, Field, Form, Icon, ImageSrc, Item, ItemKey, Outcome, PluginId, Screen,
    Section, View,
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
            metadata: vec![("Time".into(), "Yesterday".into())],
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

fn reveal(rt: &mut rune::Runtime<Shell>) {
    rt.key(KeyEvent {
        key: Key::Command('r'),
        mods: Mods {
            shift: true,
            ..Mods::CMD
        },
    });
    rt.frame(0.02);
}

fn effects(rt: &mut rune::Runtime<Shell>, batch: Vec<Effect>) {
    rt.update(|s, tx| s.finish(ID, Outcome::Done(batch), tx));
    rt.frame(0.02);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Next,
    Reveal,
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
        gens::constant_from([Next, Reveal, Toggle, Edit, Erase, Menu]),
        0..=6,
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
            let mut rt = App::new(spec())
                .with_state(Shell::new(None, vec![], vec![]))
                .headless_runtime(SIZE, Env::new(true, 1.));
            rt.frame(0.);
            rt.update(|s, tx| s.push(ID, Box::new(rows), tx));
            rt.frame(0.02);
            let mut on = false;
            let mut exposed = std::collections::HashSet::new();
            for step in [Edit, Toggle, Reveal, Next].into_iter().chain(steps) {
                cx.collect(format!("{step:?}"));
                match step {
                    Toggle => {
                        on = !on;
                        effects(&mut rt, vec![Effect::ToggleStreamerMode]);
                    }
                    Reveal
                        if on
                            && rt.state.list.action.is_none()
                            && items[rt.state.list.index].sensitive.is_some() =>
                    {
                        exposed.insert(rt.state.list.index);
                        reveal(&mut rt);
                    }
                    Reveal => continue,
                    // Backspace on empty navigates out of the view.
                    Erase if rt.state.input.text.is_empty() => continue,
                    _ => {
                        let key = match step {
                            Next if columns > 1 => Key::Right,
                            Next => Key::Down,
                            Edit => Key::Text(q.into()),
                            Erase => Key::Backspace,
                            Menu => Key::Command('k'),
                            _ => unreachable!(),
                        };
                        rt.key(KeyEvent {
                            key,
                            mods: if matches!(step, Menu) {
                                Mods::CMD
                            } else {
                                Mods::default()
                            },
                        });
                        rt.frame(0.02);
                    }
                }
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
                    let hidden = private && !exposed.contains(&i);
                    assert_eq!(
                        hit.data.actions.iter().last().unwrap().title == "Reveal",
                        private
                    );
                    assert_eq!(hit.data.subtitle, item.subtitle);
                    if hidden {
                        assert!(!tree.contains(&item.title) && !tree.contains(&format!("Body{i}")));
                        assert_eq!(hit.data.title, format!("{label} ••••••"));
                        assert!(matches!(hit.data.icon, Icon::Symbol("private")));
                    } else {
                        assert_eq!(hit.data.title, item.title);
                        assert!(matches!(hit.data.icon, Icon::Image(_)));
                    }
                    if i == rt.state.list.index {
                        let preview = rt.state.stack.last().unwrap().preview.as_ref().unwrap();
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
                    }
                }
            }
        },
    )
    .example((0, "Text", vec![], "私密", vec![Erase, Erase]))
    .runs(12)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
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
            let mut rt = App::new(spec())
                .with_state(Shell::new(None, vec![], vec![]))
                .headless_runtime(SIZE, Env::new(true, 1.));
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
                assert_eq!(tree.contains("Vault"), phase == 1);
                assert_eq!(
                    hits.iter()
                        .filter(|h| h.data.title.contains("Vault"))
                        .count(),
                    usize::from(phase == 1)
                );
                if phase == 0 {
                    reveal(&mut rt);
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
    .runs(12)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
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
