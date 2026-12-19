use super::*;
use rune::{Env, runtime::ElementInfo};
use sigil_core::{Action, Effect, FieldKind, Item, PluginId, Screen, Section, View};
use tear_pbt::prelude::*;

pub(crate) fn check_bounds(elements: &[ElementInfo], width: f32, context: &str) {
    for e in elements.iter().filter(|e| !e.exiting && e.rect[2] > 0.) {
        let label = e.text.as_deref().unwrap_or_default();
        let clickable_text = e.role == "text"
            && (matches!(label, "Esc" | "‹" | "›" | "Deploy    ⌘ ↵")
                || label.starts_with("‹  ")
                || label.starts_with("Actions "));
        if e.focusable || matches!(e.role, "button" | "switch" | "textbox") || clickable_text {
            let [x, _, w, _] = e.rect;
            assert!(
                x >= -0.5 && x + w <= width + 0.5,
                "{context}: {} {:?} {:?} {:?} outside {width}",
                e.role,
                e.accessible_name,
                e.key,
                e.rect
            );
        }
    }
}

fn textbox(elements: &[ElementInfo], key: &str, min: f32) {
    let e = elements
        .iter()
        .find(|e| !e.exiting && e.role == "textbox" && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing textbox {key}"));
    assert!(
        e.rect[2] >= min,
        "textbox {key} {:?} narrower than {min}",
        e.rect
    );
}

fn expect_text(elements: &[ElementInfo], label: &str) {
    assert!(
        elements
            .iter()
            .any(|e| !e.exiting && e.rect[2] > 0. && e.text.as_deref() == Some(label)),
        "missing visible {label}"
    );
}

struct Search {
    title: String,
    sections: [Section; 1],
}
impl View for Search {
    fn title(&self) -> &str {
        &self.title
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: &self.sections,
        }
    }
}

// The macOS panel is fixed at SIZE. Other platforms use Rune's 420 px minimum.
pub(crate) fn cases(widths: [f32; 2]) -> Gen<(&'static str, usize, f32)> {
    gens::tuple((
        gens::constant_from(["W", "two words ", "界", "😀"]),
        gens::usize_range(50..=400),
        gens::constant_from(widths),
    ))
}

fn shell(width: f32) -> rune::Runtime<Shell> {
    App::new(spec())
        .with_state(Shell::new(None, vec![], vec![]))
        .headless_runtime((width, SIZE.1), Env::new(true, 1.))
}

#[tear_pbt::test]
fn launcher_overflow() {
    property(
        (cases([SIZE.0, 420.]), gens::usize_range(1..=400)),
        |_, ((word, len, width), title_len)| {
            let title: String = word.chars().cycle().take(title_len).collect();
            let value: String = word.chars().cycle().take(len).collect();
            for pushed in [false, true] {
                let mut rt = shell(width);
                rt.update(|s, tx| {
                    if pushed {
                        s.push(
                            PluginId("fixture"),
                            Box::new(Search {
                                title: title.clone(),
                                sections: [Section {
                                    title: None,
                                    items: vec![Item::new(
                                        "result",
                                        "Result",
                                        Action::new("Close", Effect::Close),
                                    )],
                                }],
                            }),
                            tx,
                        );
                    }
                    s.input.replace_text(value.clone());
                });
                rt.frame(0.02);
                let elements = rt.elements();
                check_bounds(&elements, width, if pushed { "pushed" } else { "launcher" });
                textbox(&elements, "query", 120.);
                expect_text(&elements, "Esc");
                if pushed {
                    expect_text(&elements, &format!("‹  {title}"));
                    expect_text(&elements, "Actions   Cmd+K");
                }
            }
        },
    )
    .example((("W", 50, SIZE.0), 12))
    .example((("W", 400, 420.), 150))
    .example((("W", 50, SIZE.0), 42))
    .runs(16)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}

#[tear_pbt::test]
fn form_overflow() {
    property(cases([SIZE.0, 420.]), |_, (word, len, width)| {
        let mut view = fixture::Deploy::new();
        for field in &mut view.0.fields[..2] {
            field.value = word.chars().cycle().take(len).collect();
        }
        let FieldKind::Dropdown(options) = &mut view.0.fields[2].kind else {
            unreachable!()
        };
        options[0].1 = word.chars().cycle().take(len).collect();
        let mut rt = shell(width);
        rt.update(move |s, tx| s.push(PluginId("fixture"), Box::new(view), tx));
        rt.frame(0.02);
        let elements = rt.elements();
        check_bounds(&elements, width, "form");
        for key in ["field-0", "field-1", "field-2"] {
            textbox(&elements, key, 1.);
        }
        for label in ["‹", "›", "Deploy    ⌘ ↵"] {
            expect_text(&elements, label);
        }
    })
    .example(("W", 400, 420.))
    .runs(16)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}
