//! Check the tree after each transition, plus the image sources Rune's tree omits.
//! Subtitles and metadata are public by contract (design.md, Streamer mode).
use super::*;
use rune::{Env, Key, KeyEvent, Mods};
use sigil_core::{
    Accessory, Action, Detail, Effect, Field, Form, Icon, ImageSrc, Item, ItemKey, MaskedRow,
    Outcome, PluginId, Screen, Section, View,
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

fn hold(rt: &mut rune::Runtime<Shell>, alt: bool) {
    rt.update(|s, _| s.preview_modifiers(if alt { Mods::ALT } else { Mods::NONE }));
    rt.frame(0.02);
}

fn effects(rt: &mut rune::Runtime<Shell>, batch: Vec<Effect>) {
    rt.update(|s, tx| s.finish(ID, Outcome::Done(batch), tx));
    rt.frame(0.02);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Next,
    Hold,
    Chord,
    Release,
    Blur,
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
        gens::constant_from([Next, Hold, Chord, Release, Blur, Toggle, Edit, Erase, Menu]),
        0..=6,
    );
    let report = property(
        (
            gens::constant_from([0u8, 0, 1, 2, 3]),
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
                    let mut item = Item::new(
                        i.to_string(),
                        format!("Title{i}"),
                        Action::new("Open", Effect::Close),
                    )
                    .subtitle(format!("Time{i}"))
                    .icon(Icon::Image(image()));
                    if i == 1 {
                        let source = (columns > 0).then(|| "Notes".to_string());
                        if let Some(app) = &source {
                            item.accessories.push(Accessory::Text(app.clone()));
                        }
                        item.accessories.push(Accessory::Tag("Pinned".into()));
                        item.masked_row = Some(MaskedRow {
                            source,
                            summary: "3 lines".into(),
                            symbol: "text",
                        });
                    }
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
            let mut down = false;
            let mut exposed = false;
            for step in [Edit, Toggle, Hold, Next, Hold, Release, Hold].into_iter().chain(steps) {
                cx.collect(format!("{step:?}"));
                let before = (rt.state.list.index, rt.state.input.text.clone());
                match step {
                    Toggle => {
                        exposed = false;
                        on = !on;
                        effects(&mut rt, vec![Effect::ToggleStreamerMode]);
                    }
                    Hold | Release => {
                        if !down || matches!(step, Release) {
                            exposed = matches!(step, Hold) && on && items[before.0].sensitive.is_some();
                        }
                        down = matches!(step, Hold);
                        hold(&mut rt, down);
                    }
                    Chord => {
                        exposed = false;
                        down = true;
                        let other = [Mods::CMD, Mods::SHIFT, Mods::CTRL, Mods::LOGO][columns as usize];
                        rt.update(|s, _| s.preview_modifiers(other | Mods::ALT));
                        rt.frame(0.02);
                    }
                    Blur => {
                        exposed = false;
                        rt.update(|s, _| s.cancel_preview_reveal());
                        rt.frame(0.02);
                    }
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
                if before.0 != rt.state.list.index || before.1 != rt.state.input.text {
                    exposed = false;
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
                    let hidden = private && !(exposed && i == rt.state.list.index);
                    assert_eq!(hit.data.actions.iter().count(), 1);
                    if private {
                        assert!(!tree.contains(&item.title));
                    }
                    if hidden {
                        assert!(!tree.contains(&format!("Body{i}")));
                    }
                    if private && i == 1 {
                        assert_eq!(hit.data.title, label);
                        assert_eq!(hit.data.subtitle.as_deref(), Some("Time1"));
                        assert!(matches!(hit.data.accessories.as_slice(), [Accessory::Tag(tag)] if tag == "Pinned"));
                        assert!(hit.data.masked_row.is_some());
                        assert!(matches!(hit.data.icon, Icon::Symbol("text")));
                    } else if private {
                        assert_eq!(hit.data.subtitle, item.subtitle);
                        assert_eq!(hit.data.title, format!("{label} ••••••"));
                        assert!(matches!(hit.data.icon, Icon::Symbol("private")));
                    } else {
                        assert_eq!(hit.data.subtitle, item.subtitle);
                        assert_eq!(hit.data.title, item.title);
                        assert!(matches!(hit.data.icon, Icon::Image(_)));
                    }
                    if i == rt.state.list.index {
                        let preview = rt.state.stack.last().unwrap().preview.as_ref().unwrap();
                        assert_eq!(preview.hidden, hidden);
                        assert_eq!(preview.markdown.is_empty(), hidden);
                        assert_eq!(preview.image.is_none(), hidden);
                        assert!(
                            tree.contains(
                                if hidden {
                                    "Preview hidden".into()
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
    .example((0, "Text", vec![], "私密", vec![Release, Chord, Hold, Release, Hold]))
    .example((1, "Text", vec![], "私密", vec![Chord, Hold, Release, Hold]))
    .example((1, "Image", vec![], "私密", vec![Blur, Hold, Release, Hold, Edit, Hold]))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn history_privacy() {
    use sigil_core::{Clip, CommandId, CommandRef, Event};

    let report = property(
        (
            gens::constant_from(["Cobalt Finch", "紫色 Raven"]),
            gens::constant_from(["/", "~/"]),
            gens::constant_from([0usize, 2, 11, 13]),
            gens::u8_range(2..=4),
            gens::constant_from([420., 720.]),
        ),
        |cx, (query, root, index, toggles, width)| {
            cx.collect(format!("{width}px"));
            let mut rt = App::new(spec())
                .with_state(Shell::new(
                    None,
                    vec![Arc::new(Clipboard::new(Settings::default()))],
                    vec![],
                ))
                .headless_runtime((width, SIZE.1), Env::new(true, 1.));
            rt.frame(0.);
            let paths: Vec<_> = (0..14)
                .map(|i| {
                    format!(
                        "{root}HiddenParent/PrivateLeaf{i}-{}.txt",
                        query.to_lowercase()
                    )
                })
                .collect();
            for text in paths.iter().rev() {
                rt.state
                    .registry
                    .dispatch(&Event::ClipboardChanged(Clip::text(text)));
            }
            rt.state
                .registry
                .dispatch(&Event::ClipboardChanged(Clip::text("UnrelatedNote")));
            rt.update(|s, tx| {
                s.show_command(
                    CommandRef {
                        plugin: PluginId("clipboard"),
                        command: CommandId("history"),
                    },
                    tx,
                )
            });
            rt.frame(0.02);
            let press = |rt: &mut rune::Runtime<Shell>, key: Key| {
                rt.key(key.into());
                rt.frame(0.02);
            };
            press(&mut rt, Key::Text(format!("{query}!")));
            assert!(rt.state.list.hits.is_empty());
            effects(&mut rt, vec![Effect::ToggleStreamerMode]);
            assert!(rt.state.input.is_secure());
            assert!(rt.state.list.hits.is_empty());
            assert!(!format!("{:?}", rt.accessibility_json()).contains(query));
            press(&mut rt, Key::Backspace);
            assert_eq!(rt.state.list.hits.len(), paths.len());
            let from_end = paths.len() - index;
            for _ in 0..index.min(from_end) {
                rt.key(if index < from_end { Key::Down } else { Key::Up }.into());
            }
            press(&mut rt, Key::Left);
            let caret = (rt.state.input.anchor, rt.state.input.focus);
            let selected = rt.state.list.selected().unwrap().item.key.clone();
            let offset = rt.scroll_offset_f64("viewport").unwrap();
            assert_eq!(offset.1 > 0., index >= 11);
            cx.collect(if offset.1 > 0. { "scrolled" } else { "top" });
            let mut initial = None;
            for step in 0..=toggles {
                if step > 0 {
                    effects(&mut rt, vec![Effect::ToggleStreamerMode]);
                }
                let masked = step % 2 == 0;
                let input = &rt.state.input;
                assert!(input.focused);
                assert_eq!(input.text, query);
                assert_eq!((input.anchor, input.focus), caret);
                assert_eq!(input.is_secure(), masked);
                assert_eq!(rt.state.list.hits.len(), paths.len());
                assert_eq!(rt.state.list.index, index);
                assert_eq!(rt.state.list.selected().unwrap().item.key, selected);
                assert_eq!(rt.scroll_offset_f64("viewport"), Some(offset));
                let elements = rt.elements();
                let rects = ["query", "history-preview", "footer-primary"].map(|key| {
                    let rect = elements
                        .iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                        .unwrap_or_else(|| panic!("missing {key}"))
                        .rect;
                    assert!(rect[2] > 0. && rect[3] > 0., "empty {key}: {rect:?}");
                    rect
                });
                assert_eq!(
                    rects,
                    *initial.get_or_insert(rects),
                    "{width}px step {step}"
                );
                let tree = format!("{:?}", rt.accessibility_json());
                assert_eq!(tree.contains("Preview hidden"), masked);
                for label in ["Parent folder", "HiddenParent"] {
                    assert_eq!(tree.contains(label), !masked);
                    assert_eq!(
                        elements.iter().any(|e| e.opacity * e.layer_opacity > 0.
                            && e.text.as_deref() == Some(label)),
                        !masked,
                        "metadata: {label}"
                    );
                }
                if masked {
                    for private in [query, &query.to_lowercase(), "HiddenParent", "PrivateLeaf"] {
                        assert!(!tree.contains(private), "leaked {private}");
                        // Exiting elements can still paint after leaving the accessibility tree.
                        assert!(
                            !elements.iter().any(|e| e.opacity * e.layer_opacity > 0.
                                && e.text.as_deref().is_some_and(|t| t.contains(private))),
                            "painted {private} on masked frame"
                        );
                    }
                } else {
                    assert!(tree.contains(&paths[index]));
                }
            }
            press(&mut rt, Key::Enter);
            assert_eq!(
                rt.take_copy_request().as_deref(),
                Some(paths[index].as_str())
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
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
                assert!(!tree.contains("Vault"));
                assert!(hits.iter().all(
                        |h| h.data.title == "Key ••••••" && h.data.actions.iter().count() == 1
                    ));
                if phase == 0 {
                    hold(&mut rt, true);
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

#[test]
fn editor_requires_a_fresh_hold_after_closing() {
    let mut rt = App::new(spec()).headless_runtime(SIZE, Env::new(true, 1.));
    let shell = &mut rt.state;
    let mut tx = rune::Tx::default();
    shell.registry.start();
    shell.streamer = true;
    shell.shown();
    assert!(shell.open_command(
        sigil_core::CommandRef {
            plugin: PluginId("devtools"),
            command: sigil_core::CommandId("json"),
        },
        &mut tx,
    ));
    shell.input.text = "[1]".into();
    shell.changed(&mut tx);
    let hidden = |s: &Shell| s.stack.last().unwrap().preview.as_ref().unwrap().hidden;
    shell.preview_modifiers(Mods::ALT);
    assert!(!hidden(shell));
    shell.open_input_editor(&mut tx);
    assert_eq!(shell.query_mode, navigation::QueryMode::Editor);
    assert!(hidden(shell));
    shell.preview_modifiers(Mods::NONE);
    shell.preview_modifiers(Mods::ALT);
    assert!(hidden(shell));
    shell.close_input_editor(&mut tx);
    shell.preview_modifiers(Mods::ALT);
    assert!(hidden(shell));
    shell.preview_modifiers(Mods::NONE);
    shell.preview_modifiers(Mods::ALT);
    assert!(!hidden(shell));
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
                if !on {
                    rt.update(|s, _| assert!(s.toggle_streamer().is_none()));
                    rt.frame(0.02);
                    assert!(rt.state.hud.is_none());
                    assert!(!format!("{:?}", rt.accessibility_json()).contains("PrivateResult"));
                    rt.update(|s, _| assert!(s.toggle_streamer().is_none()));
                }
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
            if !on {
                rt.update(|s, _| assert!(s.toggle_streamer().is_none()));
                overlay.app.drain_updates();
                overlay.app.frame_split(0., 0.02);
                let tree = format!("{:?}", overlay.app.rt().accessibility_json());
                assert!(!tree.contains("HiddenResult"), "{tree}");
            }
            rt.update(Shell::toggle);
            rt.frame(0.02);
            assert!(!format!("{:?}", rt.accessibility_json()).contains("HiddenResult"));
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
