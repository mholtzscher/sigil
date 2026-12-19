use super::*;
use navigation::Layout;
use rune::{Env, Key, KeyEvent, Mods};
use sigil_core::{Action, Effect, FieldKind, Item, ItemKey, PluginId, Screen, Section, View};
use std::sync::Mutex;
use tear_pbt::prelude::*;

fn push(view: impl View + 'static) -> rune::Runtime<Shell> {
    let mut rt = App::new(spec())
        .with_state(Shell::new(None, vec![], vec![]))
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(move |s, tx| s.push(PluginId("fixture"), Box::new(view), tx));
    rt.frame(0.02);
    rt
}
fn press(rt: &mut rune::Runtime<Shell>, event: impl Into<KeyEvent>) {
    rt.key(event.into());
    rt.frame(0.02);
}
fn fields(rt: &rune::Runtime<Shell>) -> &form::Fields {
    let Layout::Form(f) = rt.state.layout() else {
        panic!("expected form")
    };
    f
}

#[derive(Clone, Copy, Debug)]
enum Edit {
    Next,
    Prev,
    Type,
    Enter,
    Submit,
    Left,
    Right,
}
#[tear_pbt::test]
fn deploy_sequences() {
    use Edit::*;
    let steps = gens::vec(
        gens::constant_from([Next, Prev, Type, Type, Enter, Submit, Left, Right]),
        1..=12,
    );
    let report = property(steps, |cx, steps| {
        let mut view = fixture::Deploy::new();
        let FieldKind::Dropdown(opts) = &mut view.0.fields[2].kind else {
            unreachable!()
        };
        opts.push(("jp".into(), "Japan".into()));
        let mut rt = push(view);
        assert_eq!(fields(&rt).active, 0);
        assert!(fields(&rt).edits[0].focused);
        for step in steps {
            let f = fields(&rt);
            let i = f.active;
            let mut focus = i;
            let mut error = f.form.fields[0].error.is_some();
            let mut values = f
                .form
                .fields
                .iter()
                .map(|f| f.value.clone())
                .collect::<Vec<_>>();
            match step {
                Next | Prev => {
                    let shift = matches!(step, Prev);
                    focus = if shift { [2, 0, 1] } else { [1, 2, 0] }[i];
                    if i.abs_diff(focus) == 2 {
                        cx.collect("focus wrap");
                    }
                    press(
                        &mut rt,
                        KeyEvent {
                            key: Key::Tab,
                            mods: Mods {
                                shift,
                                ..Default::default()
                            },
                        },
                    );
                }
                Type => {
                    let text = ["é", "private", "ignore"][i];
                    if i < 2 {
                        values[i].push_str(text);
                    }
                    if i == 0 {
                        error = false;
                    }
                    if i == 1 {
                        cx.collect("secret");
                    }
                    press(&mut rt, Key::Text(text.into()));
                }
                Enter if i < 2 => {
                    focus += 1;
                    press(&mut rt, Key::Enter);
                }
                Enter | Submit => {
                    press(
                        &mut rt,
                        KeyEvent {
                            key: Key::Enter,
                            mods: if matches!(step, Submit) {
                                Mods::CMD
                            } else {
                                Mods::default()
                            },
                        },
                    );
                    if values[0].is_empty() {
                        cx.collect("validation");
                        error = true;
                        focus = 0;
                    } else {
                        cx.collect("push and return");
                        assert!(matches!(rt.state.layout(), Layout::Detail(_)));
                        press(&mut rt, Key::Escape);
                    }
                }
                Left | Right => {
                    if i != 2 {
                        continue;
                    }
                    cx.collect("cycle");
                    let right = matches!(step, Right);
                    values[i] = match (values[i].as_str(), right) {
                        ("eu", true) | ("jp", false) => "us",
                        ("us", true) | ("eu", false) => "jp",
                        ("jp", true) | ("us", false) => "eu",
                        _ => panic!("unknown region"),
                    }
                    .into();
                    press(&mut rt, if right { Key::Right } else { Key::Left });
                }
            }
            let f = fields(&rt);
            assert_eq!(f.active, focus, "focus after {step:?}");
            for (j, e) in f.edits.iter().enumerate() {
                assert_eq!(e.focused, j == focus, "exclusive focus");
                assert_eq!(e.is_secure(), j == 1);
                assert_eq!(f.form.fields[j].value, values[j], "plugin value");
                if j != 2 {
                    assert_eq!(e.text, values[j]);
                }
            }
            assert_eq!(
                f.edits[2].text,
                match values[2].as_str() {
                    "eu" => "Europe · Frankfurt",
                    "us" => "US · Oregon",
                    _ => "Japan",
                }
            );
            assert_eq!(f.form.fields[0].error.is_some(), error);
            let tree = format!("{:?}", rt.accessibility_json());
            assert!(!tree.contains("private") && !tree.contains("demo-token"));
            assert_eq!(tree.contains("Enter a release version"), error);
        }
    })
    .example(vec![
        Prev, Left, Right, Enter, Type, Next, Type, Next, Enter,
    ])
    .runs(16)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[derive(Default)]
struct Events {
    query: String,
    selected: Vec<Option<String>>,
}
struct Tiles {
    events: Arc<Mutex<Events>>,
    columns: u8,
    sections: Vec<Section>,
}
impl View for Tiles {
    fn title(&self) -> &str {
        "Tiles"
    }
    fn initial_query(&self) -> String {
        "猫".into()
    }
    fn set_query(&mut self, q: &str) {
        self.events.lock().unwrap().query = q.into();
        let n = usize::from(self.columns);
        let mut keys: Vec<_> = (0..2 * n + 1).collect();
        match q.chars().last() {
            Some('r') => keys.reverse(),
            Some('x') => keys.clear(),
            Some('s') => keys.truncate(1),
            _ => {}
        }
        // A full row and singleton, then another section starting a full row.
        self.sections = keys
            .chunks(n + 1)
            .map(|group| Section {
                title: None,
                items: group
                    .iter()
                    .map(|k| {
                        Item::new(
                            k.to_string(),
                            format!("Tile {k}"),
                            Action::new("Close", Effect::Close),
                        )
                    })
                    .collect(),
            })
            .collect();
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Grid {
            columns: self.columns,
            sections: &self.sections,
        }
    }
    fn selected(&mut self, key: Option<&ItemKey>) {
        self.events
            .lock()
            .unwrap()
            .selected
            .push(key.map(|k| k.as_str().to_owned()));
    }
}

#[tear_pbt::test]
fn grid_sequences() {
    let steps = gens::vec(
        gens::constant_from(['←', '→', '↑', '↓', 'r', 'x', 's', 'a', '←', '↓', '↑', '→']),
        1..=14,
    );
    let report = property(
        gens::tuple((gens::constant_from([1u8, 2, 3, 4, 5]), steps)),
        |cx, (columns, steps)| {
            let events = Arc::new(Mutex::new(Events::default()));
            let mut rt = push(Tiles {
                events: events.clone(),
                columns,
                sections: vec![],
            });
            let mut query = String::from("猫");
            assert_eq!(rt.state.input.text, query);
            assert_eq!(events.lock().unwrap().query, query);
            assert_eq!(
                events.lock().unwrap().selected.last(),
                Some(&Some("0".into()))
            );
            let n = usize::from(columns);
            for step in steps {
                let list = &rt.state.list;
                let old = list.selected().map(|h| h.item.key.as_str().to_owned());
                let index = list.index;
                let len = list.hits.len();
                events.lock().unwrap().selected.clear();
                let key = match step {
                    '←' => Key::Left,
                    '→' => Key::Right,
                    '↑' => Key::Up,
                    '↓' => Key::Down,
                    c => {
                        query.push(c);
                        Key::Text(c.to_string())
                    }
                };
                let refresh = matches!(key, Key::Text(_));
                press(&mut rt, key);
                assert_eq!(rt.state.input.text, query, "editable prefill");
                assert_eq!(events.lock().unwrap().query, query);
                let list = &rt.state.list;
                let selected = list.selected().map(|h| h.item.key.as_str().to_owned());
                if refresh {
                    let retained = old
                        .clone()
                        .filter(|k| list.hits.iter().any(|h| h.item.key.as_str() == k));
                    if retained.is_some() && index != list.index {
                        cx.collect("reorder");
                    }
                    if list.hits.is_empty() {
                        cx.collect("empty");
                    }
                    assert_eq!(
                        selected,
                        retained.or_else(|| list.hits.first().map(|h| h
                            .item
                            .key
                            .as_str()
                            .to_owned())),
                        "retain or reset"
                    );
                } else if len <= 1 {
                    assert_eq!(selected, old);
                } else {
                    let Layout::Grid(grid) = rt.state.layout() else {
                        panic!("grid")
                    };
                    assert_eq!(grid.rows, [0..n, n..n + 1, n + 1..2 * n + 1]);
                    let pos = |i: usize| -> (usize, usize) {
                        if i < n {
                            (0, i)
                        } else if i == n {
                            (1, 0)
                        } else {
                            (2, i - n - 1)
                        }
                    };
                    let (y, x) = pos(index);
                    let (row, col) = pos(list.index);
                    if matches!(step, '←' | '→') {
                        assert_eq!(row, y);
                        let (a, b) = if step == '→' { (x, col) } else { (col, x) };
                        if b == 0 {
                            cx.collect("horizontal wrap");
                            assert_eq!(a + 1, if y == 1 { 1 } else { n });
                        } else {
                            assert_eq!(a + 1, b);
                        }
                    } else {
                        if y.abs_diff(row) == 2 {
                            cx.collect("vertical wrap");
                        }
                        assert_eq!(row, if step == '↑' { [2, 0, 1] } else { [1, 2, 0] }[y]);
                        if row == 1 && x != 0 {
                            cx.collect("clamp");
                        }
                        assert_eq!(col, if row == 1 { 0 } else { x });
                    }
                    assert!(selected.is_some());
                }
                if old != selected {
                    assert_eq!(
                        events.lock().unwrap().selected.last(),
                        Some(&selected),
                        "notification"
                    );
                }
            }
        },
    )
    .example((4, vec!['←', '↓', '↑', '↑', '→', '↓', 'r', 's', 'x', 'a']))
    .runs(16)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
