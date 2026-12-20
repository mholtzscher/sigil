use super::*;
use inline_args::Focus;
use rune::{Env, Key, KeyEvent, Mods};
use sigil_core::{
    Action, Argument, FieldKind, Host, Item, Manifest, Outcome, Payload, PluginId, Shortcut,
};
use std::sync::{Mutex, mpsc};
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("fixture");
#[derive(Default)]
struct Commands(Mutex<Vec<(String, Vec<String>)>>);

fn catalog(revised: bool) -> Vec<Item> {
    use FieldKind::*;
    let choices = Dropdown(vec![
        ("a".into(), "Alpha".into()),
        ("b".into(), "Beta".into()),
    ]);
    [
        (
            "Calendar",
            vec![(Text, false), (Password, false), (choices.clone(), true)],
        ),
        ("Calculator", vec![(choices, false), (Password, true)]),
        ("Camera", vec![(Text, true)]),
        ("Maps", vec![]),
    ]
    .into_iter()
    .map(|(name, fields)| {
        Item::new(name, name, Action::new("Run", Payload(name.into())))
            .action(
                Action::new("Reveal", Payload("secondary".into())).shortcut(Shortcut("cmd+enter")),
            )
            .arguments(
                fields
                    .into_iter()
                    .enumerate()
                    .map(|(i, (kind, optional))| Argument {
                        placeholder: format!("Field {i} v{}", u8::from(revised)),
                        kind,
                        optional,
                    })
                    .collect(),
            )
    })
    .collect()
}

impl Plugin for Commands {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Commands")
    }
    fn start(&self, host: Host) {
        host.publish(catalog(false));
    }
    fn perform_with_args(&self, p: Payload, args: Vec<String>, _: &Host) -> Outcome {
        self.0.lock().unwrap().push((p.0.to_string(), args));
        Outcome::Done(vec![])
    }
}

fn setup() -> (rune::Runtime<Shell>, Arc<Commands>) {
    let plugin = Arc::new(Commands::default());
    let mut rt = App::new(spec())
        .with_state(Shell::new(None, vec![plugin.clone()], vec![]))
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    assert_eq!(rt.state.list.selected().unwrap().data.title, "Calendar");
    (rt, plugin)
}

pub(super) fn runtime() -> rune::Runtime<Shell> {
    setup().0
}

fn focus(s: &Shell) -> Focus {
    s.inline_args.as_ref().map_or(Focus::Query, |a| a.focus)
}

// Fixture rows in display order, with the exact values expected at dispatch.
fn rows(optional: bool) -> &'static [(&'static str, &'static str)] {
    if optional {
        &[("", ""), ("Alpha", "a"), ("Beta", "b")]
    } else {
        &[("Alpha", "a"), ("Beta", "b")]
    }
}

fn values(s: &Shell) -> Vec<String> {
    s.inline_args
        .iter()
        .flat_map(|a| &a.fields)
        .map(|f| {
            if !matches!(f.spec.kind, FieldKind::Dropdown(_)) {
                return f.edit.text.clone();
            }
            let (label, value) = match f.selected {
                None if f.spec.optional => ("", ""),
                Some(0) => ("Alpha", "a"),
                Some(1) => ("Beta", "b"),
                _ => panic!("unexpected selection"),
            };
            assert_eq!(f.edit.text, label);
            value.to_owned()
        })
        .collect()
}

fn check_dropdown(s: &Shell, step: Step, i: usize, before: &str, highlight: Option<usize>) {
    use Step::*;
    let a = s.inline_args.as_ref().unwrap();
    let f = &a.fields[i];
    let choices = rows(f.spec.optional);
    let current = choices.iter().position(|(_, v)| *v == before).unwrap();
    let next = |row: usize| match (choices.len(), step) {
        (2, _) => [1, 0][row],
        (3, Left | Up) => [2, 0, 1][row],
        (3, _) => [1, 2, 0][row],
        _ => unreachable!(),
    };
    let expected = match (highlight, step) {
        (Some(row), Up | Down) => {
            assert_eq!(a.popup.unwrap().highlight, next(row));
            current
        }
        (Some(row), Enter | Tab | ShiftTab) => {
            assert!(a.popup.is_none());
            row
        }
        (Some(_), Escape | Space) => {
            assert!(a.popup.is_none());
            current
        }
        (None, Left | Right) => {
            assert!(a.popup.is_none());
            next(current)
        }
        (None, Space) => {
            assert_eq!(a.popup.unwrap().highlight, current);
            current
        }
        (_, Backspace) => {
            assert!(a.popup.is_none());
            if f.spec.optional && !before.is_empty() {
                assert_eq!(a.focus, Focus::Arg(i));
                0
            } else {
                assert_eq!(a.focus, i.checked_sub(1).map_or(Focus::Query, Focus::Arg));
                current
            }
        }
        _ => return,
    };
    assert_eq!(f.edit.text, choices[expected].0);
    assert_eq!(values(s)[i], choices[expected].1);
}

fn check(rt: &mut rune::Runtime<Shell>) {
    let s = &rt.state;
    assert_eq!(s.input.focused, focus(s) == Focus::Query, "query focus");
    let hit = s.list.selected().filter(|h| !h.data.arguments.is_empty());
    assert_eq!(
        s.inline_args.as_ref().map(|a| &a.item),
        hit.map(|h| &h.item)
    );
    if let Some(a) = &s.inline_args {
        assert!(
            a.fields
                .iter()
                .map(|f| &f.spec)
                .eq(&hit.unwrap().data.arguments)
        );
        if let Focus::Arg(i) = a.focus {
            assert!(i < a.fields.len());
        }
        if let Some(p) = a.popup {
            assert_eq!(a.focus, Focus::Arg(p.arg));
            assert!(s.list.action.is_none());
            let field = &a.fields[p.arg];
            let FieldKind::Dropdown(options) = &field.spec.kind else {
                panic!("popup on text")
            };
            assert!(p.highlight < options.len() + usize::from(field.spec.optional));
        }
        for (i, f) in a.fields.iter().enumerate() {
            assert_eq!(
                f.edit.is_secure(),
                matches!(f.spec.kind, FieldKind::Password),
                "secure password"
            );
            assert_eq!(f.edit.focused, a.focus == Focus::Arg(i), "pill {i}");
        }
    }
    // Only password inputs receive these characters, so even one leaked glyph is detectable.
    assert!(
        !format!("{:?}", rt.accessibility_json()).contains(['λ', 'ξ']),
        "password exposed"
    );
}

fn reset(s: &Shell) {
    assert_eq!(focus(s), Focus::Query);
    if let Some(a) = &s.inline_args {
        assert!(a.popup.is_none());
        for f in &a.fields {
            assert!(!f.error);
            if matches!(f.spec.kind, FieldKind::Dropdown(_)) && !f.spec.optional {
                assert_eq!(f.selected, Some(0));
                assert_eq!(f.edit.text, "Alpha");
            } else {
                assert!(f.selected.is_none() && f.edit.text.is_empty());
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Tab,
    ShiftTab,
    Type(char),
    Backspace,
    Left,
    Right,
    Space,
    Enter,
    Escape,
    Up,
    Down,
    CmdK,
    SecondaryAction,
    CatalogRefreshSame,
    CatalogRefreshChanged,
    HideAndShow,
}

fn drive(rt: &mut rune::Runtime<Shell>, step: Step, revised: &mut bool) {
    use Step::*;
    let s = &rt.state;
    let event: Option<KeyEvent> = match step {
        CatalogRefreshSame | CatalogRefreshChanged => {
            *revised ^= step == CatalogRefreshChanged;
            s.registry.host(ID).publish(catalog(*revised));
            rt.frame(0.02);
            None
        }
        HideAndShow => {
            rt.update(|s, tx| {
                s.hide(tx);
                assert!(s.inline_args.is_none());
                s.toggle(tx);
            });
            None
        }
        ShiftTab => Some(KeyEvent {
            key: Key::Tab,
            mods: Mods {
                shift: true,
                ..Default::default()
            },
        }),
        CmdK => Some(KeyEvent {
            key: Key::Command('k'),
            mods: Mods::CMD,
        }),
        SecondaryAction => Some(KeyEvent {
            key: Key::Enter,
            mods: Mods::CMD,
        }),
        Type(c) => {
            let secret = matches!(focus(s),Focus::Arg(i) if matches!(s.inline_args.as_ref().unwrap().fields[i].spec.kind,FieldKind::Password));
            let ch = match (secret, c) {
                (true, 'a') => 'λ',
                (true, _) => 'ξ',
                _ => c,
            };
            Some(Key::Text(ch.to_string()).into())
        }
        Tab => Some(Key::Tab.into()),
        Backspace => Some(Key::Backspace.into()),
        Left => Some(Key::Left.into()),
        Right => Some(Key::Right.into()),
        Space => Some(Key::Text(" ".into()).into()),
        Enter => Some(Key::Enter.into()),
        Escape => Some(Key::Escape.into()),
        Up => Some(Key::Up.into()),
        Down => Some(Key::Down.into()),
    };
    if let Some(event) = event {
        rt.key(event);
    }
    rt.frame(0.02);
    if !rt.state.visible {
        assert!(rt.state.inline_args.is_none());
        rt.update(|s, tx| s.toggle(tx));
        rt.frame(0.02);
        reset(&rt.state);
    }
    check(rt);
}

#[tear_pbt::test]
fn inline_sequences() {
    use Step::*;
    let step = gens::constant_from([
        Tab,
        Tab,
        Tab,
        ShiftTab,
        Type('a'),
        Type('b'),
        Backspace,
        Left,
        Right,
        Space,
        Enter,
        Enter,
        Escape,
        Up,
        Down,
        CmdK,
        SecondaryAction,
        CatalogRefreshSame,
        CatalogRefreshChanged,
        HideAndShow,
    ]);
    property(gens::vec(step, 1..=18), |cx, steps| {
        let (mut rt, plugin) = setup();
        let mut revised = false;
        for step in steps {
            let s = &rt.state;
            let old = focus(s);
            let popup = s.inline_args.as_ref().and_then(|a| a.popup);
            let menu = s.list.action;
            let before = values(s);
            let hit = s.list.selected();
            let item = hit.map(|h| h.item.clone());
            let mut calls = vec![];
            let mut clear = matches!(step, CatalogRefreshChanged | HideAndShow);
            let mut expected_focus = None;
            let mut errors = None;
            // The shell also publishes built-ins. They must leave the recorder untouched.
            if let Some(h) = hit.filter(|h| h.item.plugin == ID) {
                if step == SecondaryAction || (step == Enter && menu == Some(1)) {
                    cx.collect("secondary");
                    calls.push(("secondary".into(), vec![]));
                } else if step == Enter && popup.is_none() {
                    let missing: Vec<_> = h
                        .data
                        .arguments
                        .iter()
                        .zip(&before)
                        .map(|(a, v)| !a.optional && v.is_empty())
                        .collect();
                    if let Some(i) = missing.iter().position(|&m| m) {
                        cx.collect("validation");
                        expected_focus = Some(Focus::Arg(i));
                        errors = Some(missing);
                    } else {
                        cx.collect("submit");
                        calls.push((h.data.title.clone(), before.clone()));
                        clear = true;
                    }
                }
            }
            if menu.is_none() {
                let n = before.len();
                match (step, old) {
                    (Tab, Focus::Query) if n > 0 => expected_focus = Some(Focus::Arg(0)),
                    (Tab, Focus::Arg(i)) => {
                        expected_focus = Some(if i + 1 < n {
                            Focus::Arg(i + 1)
                        } else {
                            Focus::Query
                        })
                    }
                    (ShiftTab, Focus::Arg(i)) => {
                        expected_focus = Some(i.checked_sub(1).map_or(Focus::Query, Focus::Arg))
                    }
                    (Backspace, Focus::Arg(i)) if popup.is_none() && before[i].is_empty() => {
                        expected_focus = Some(i.checked_sub(1).map_or(Focus::Query, Focus::Arg))
                    }
                    (Escape, Focus::Arg(_)) if popup.is_none() => clear = true,
                    _ => {}
                }
            }
            let dropdown = match old {
                Focus::Arg(i)
                    if matches!(
                        s.inline_args.as_ref().unwrap().fields[i].spec.kind,
                        FieldKind::Dropdown(_)
                    ) =>
                {
                    Some(i)
                }
                _ => None,
            };
            drive(&mut rt, step, &mut revised);
            let s = &rt.state;
            assert_eq!(
                std::mem::take(&mut *plugin.0.lock().unwrap()),
                calls,
                "dispatch {step:?}"
            );
            if clear || item.as_ref() != s.list.selected().map(|h| &h.item) {
                reset(s);
            }
            if let Some(expected) = expected_focus {
                assert_eq!(focus(s), expected, "{step:?}");
            }
            if let Some(errors) = errors {
                assert!(
                    s.inline_args
                        .as_ref()
                        .unwrap()
                        .fields
                        .iter()
                        .map(|f| f.error)
                        .eq(errors)
                );
                assert_eq!(values(s), before);
            }
            if step == CatalogRefreshSame {
                assert_eq!(focus(s), old);
                assert_eq!(values(s), before);
                assert_eq!(s.inline_args.as_ref().and_then(|a| a.popup), popup);
            }
            if s.list.action.is_some() {
                assert_eq!(focus(s), Focus::Query);
            }
            if let Some(i) = dropdown
                && !clear
                && item.as_ref() == s.list.selected().map(|h| &h.item)
            {
                cx.collect("dropdown");
                check_dropdown(s, step, i, &before[i], popup.map(|p| p.highlight));
            }
        }
    })
    .example(vec![
        Tab,
        Type('a'),
        Tab,
        Type('b'),
        Tab,
        Up,
        Enter,
        Right,
        Right,
        Right,
        Left,
        Left,
        Left,
        Space,
        Down,
        Down,
        Tab,
        Enter,
    ])
    .example(vec![
        Down, Tab, Down, Enter, Left, Left, Right, Right, Space, Backspace, Enter,
    ])
    .example(vec![
        Tab, Tab, Tab, Down, Enter, Space, Backspace, Space, Backspace,
    ])
    .example(vec![Tab, Tab, CmdK, Tab])
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Clone, Copy, Debug)]
enum SearchStep {
    Edit(&'static str),
    Tab,
    ShiftTab,
    Cancel,
    Oldest,
    Newest,
}

#[tear_pbt::test]
fn tab_waits_for_fresh_search() {
    use SearchStep::*;
    let step = gens::constant_from([
        Edit("Camera"),
        Edit("Maps"),
        Edit("Calculator"),
        Tab,
        Tab,
        ShiftTab,
        Cancel,
        Oldest,
        Newest,
    ]);
    property(gens::vec(step, 1..=12), |cx, steps| {
        let (mut rt, _) = setup();
        let (send, jobs) = mpsc::channel();
        rt.state.workers.deferred.set(send).unwrap();
        let mut queued = std::collections::VecDeque::new();
        let mut pending = None;
        let mut want_args = false;
        let mut selected = "Calendar";
        let mut expected = Focus::Query;
        // Start with a stale row, and drain any remaining requests newest first.
        for (id, step) in std::iter::once(Edit("Camera"))
            .chain(steps)
            .chain(std::iter::repeat_n(Newest, 13))
            .enumerate()
        {
            match step {
                Edit(query) => {
                    rt.update(|s, tx| {
                        s.focus_root_query(false, tx);
                        s.input = rune::TextEdit::new(query);
                        s.changed(tx);
                    });
                    queued.push_back((id, query, jobs.try_recv().unwrap()));
                    pending = Some(id);
                    want_args = false;
                    expected = Focus::Query;
                }
                Tab | ShiftTab if pending.is_some() => {
                    let shift = matches!(step, ShiftTab);
                    rt.key(KeyEvent {
                        key: Key::Tab,
                        mods: Mods {
                            shift,
                            ..Default::default()
                        },
                    });
                    want_args |= !shift;
                    cx.collect(if shift {
                        "pending shift-tab"
                    } else {
                        "deferred tab"
                    });
                }
                Tab | ShiftTab => continue,
                Cancel => {
                    rt.update(|s, tx| {
                        s.hide(tx);
                        s.toggle(tx);
                    });
                    // Complete the reopened panel's empty query before delivering old jobs.
                    jobs.try_recv().unwrap()();
                    pending = None;
                    selected = "Calendar";
                    expected = Focus::Query;
                    want_args = false;
                }
                Oldest | Newest => {
                    let job = if matches!(step, Oldest) {
                        queued.pop_front()
                    } else {
                        queued.pop_back()
                    };
                    let Some((job_id, query, run)) = job else {
                        continue;
                    };
                    run();
                    if pending == Some(job_id) {
                        selected = query;
                        pending = None;
                        if want_args && query != "Maps" {
                            expected = Focus::Arg(0);
                        }
                    } else {
                        cx.collect("stale completion");
                    }
                }
            }
            rt.frame(0.02);
            assert_eq!(
                rt.state.list.selected().unwrap().data.title,
                selected,
                "selection after {step:?}"
            );
            assert_eq!(rt.state.is_search_current(), pending.is_none());
            assert_eq!(focus(&rt.state), expected, "focus after {step:?}");
            check(&mut rt);
        }
    })
    .example(vec![Tab, Edit("Maps"), ShiftTab, Oldest, Newest])
    .example(vec![ShiftTab, Edit("Calculator"), Tab, Newest, Oldest])
    .example(vec![Tab, Cancel, Oldest])
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
