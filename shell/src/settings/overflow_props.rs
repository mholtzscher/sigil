use super::*;
use crate::overflow_props::{cases, check_bounds};
use rune::{Env, runtime::ElementInfo};
use tear_pbt::prelude::*;

fn controls() -> Page {
    let empty = V::String(String::new());
    let fields = [
        (
            "Secret",
            K::Secret {
                account: "test.secret".into(),
            },
            empty.clone(),
        ),
        ("Text", K::Text, empty.clone()),
        (
            "Number",
            K::Number {
                min: 0.,
                max: 10.,
                integer: false,
            },
            V::Float(1.5),
        ),
        (
            "Validated",
            K::Validated { check: |_| Ok(()) },
            empty.clone(),
        ),
        ("Folder", K::Folder, empty.clone()),
        ("File", K::File, V::String("~/.ssh/id_ed25519".into())),
        ("List", K::List, V::List(vec![])),
        ("Toggle", K::Toggle, V::Bool(true)),
    ]
    .into_iter()
    .map(|(label, kind, default)| SettingField {
        key: label.into(),
        label: label.into(),
        kind,
        default,
        help: String::new(),
    })
    .collect();
    Page::new(
        "test",
        "Test",
        "settings",
        SettingsSchema { fields },
        &Config::default(),
        &toml::Table::new(),
    )
}

fn check(elements: &[ElementInfo], width: f32, p: usize, page: &Page) {
    let live = || elements.iter().filter(|e| !e.exiting && e.rect[2] > 0.);
    check_bounds(elements, width, page.id);
    let buttons = |label: &str| {
        live()
            .filter(|e| e.role == "button" && e.accessible_name.as_deref() == Some(label))
            .count()
    };
    assert!(buttons(page.title) > 0);
    let editor = |key: String| {
        assert!(
            live().any(|e| e.role == "textbox" && e.key.as_deref() == Some(&key)),
            "{}: missing {key}",
            page.id
        )
    };
    let mut removes = 0;
    for (i, field) in page.schema.fields.iter().enumerate() {
        match field.kind {
            K::List => {
                for n in 0..3 {
                    editor(format!("edit-{p}-{i}-{n}"));
                    removes += 1;
                }
            }
            K::Text
            | K::Number { .. }
            | K::Validated { .. }
            | K::Folder
            | K::File
            | K::Secret { .. } => editor(format!("edit-{p}-{i}")),
            _ => {}
        }
        let key = format!("setting-{}", field.key);
        assert!(
            live().any(|e| e.key.as_deref() == Some(&key)),
            "{}: missing {key}",
            page.id
        );
    }
    assert_eq!(buttons("Remove"), removes, "{}", page.id);
    if matches!(page.id, "test" | "gif") {
        for action in ["Cancel", "Save"] {
            assert!(buttons(action) > 0, "{}: missing {action}", page.id);
        }
    }
    if page.id == "test" {
        assert_eq!(live().filter(|e| e.role == "textbox").count(), 9);
        assert_eq!(buttons("Browse…"), 1);

        assert!(live().any(|e| e.role == "switch"));
    }
}

#[tear_pbt::test]
fn settings_overflow() {
    property(cases([SIZE.0, 760.]), |_, (word, len, width)| {
        let value: String = word.chars().cycle().take(len).collect();
        let mut rt = app().headless_runtime((width, SIZE.1), Env::new(true, 1.));
        rt.state.pages.push(controls());
        for p in 0..rt.state.pages.len() {
            rt.update(|s, _| {
                s.page = p;
                let page = &mut s.pages[p];
                for (field, row) in page.schema.fields.iter().zip(&mut page.rows) {
                    match field.kind {
                        K::List => row.entries = (0..3).map(|_| TextEdit::new(&value)).collect(),
                        K::Text
                        | K::Number { .. }
                        | K::Validated { .. }
                        | K::Folder
                        | K::File
                        | K::Secret { .. } => {
                            row.editing = matches!(field.kind, K::Secret { .. });
                            row.edit.replace_text(value.clone());
                        }
                        _ => continue,
                    }
                    row.changed();
                }
            });
            rt.frame(0.02);
            check(&rt.elements(), width, p, &rt.state.pages[p]);
        }
    })
    .example(("W", 400, 760.))
    .runs(10)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}
