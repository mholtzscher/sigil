use super::*;
use sigil_core::{PluginId, Registry, Services};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tear_pbt::prelude::*;

type Reply = Box<dyn FnOnce(Option<String>) + Send>;

#[derive(Default)]
struct Clipboard(Mutex<Vec<Reply>>);

impl Services for Clipboard {
    fn spawn(&self, _: Box<dyn FnOnce() + Send>) {
        panic!("unexpected job")
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        panic!("unexpected storage")
    }
    fn cache_dir(&self) -> PathBuf {
        panic!("unexpected storage")
    }
    fn read_clipboard_text(&self, reply: Reply) {
        self.0.lock().unwrap().push(reply);
    }
}

fn sections(view: &dyn View) -> &[Section] {
    let Screen::List { sections } = view.screen() else {
        panic!("expected list")
    };
    sections
}

fn items(view: &dyn View) -> Vec<&Item> {
    sections(view).iter().flat_map(|s| &s.items).collect()
}

fn assert_copy_paste(item: &Item, value: &str) {
    assert_eq!(item.actions.len(), 2);
    let mut actions = item.actions.iter();
    let Run::Effect(Effect::Copy(copy)) = &actions.next().unwrap().run else {
        panic!("expected copy")
    };
    let paste = actions.next().unwrap();
    assert_eq!(paste.shortcut, Some(Shortcut("cmd+enter")));
    let Run::Effect(Effect::Paste(clip)) = &paste.run else {
        panic!("expected paste")
    };
    assert_eq!(copy.text.as_deref(), Some(value));
    assert_eq!(clip.text, copy.text);
}

fn snapshot(view: &dyn View, seen: &mut HashSet<ItemKey>) -> Vec<ItemKey> {
    items(view)
        .iter()
        .map(|item| {
            assert!(seen.insert(item.key.clone()), "reused item key");
            let symbol = match &item.actions.primary().run {
                Run::Plugin(_) if item.title == "Use Clipboard" => "clipboard",
                Run::Plugin(_) => "warning",
                Run::Effect(Effect::Copy(_)) => "terminal",
                _ => panic!("unexpected action"),
            };
            assert!(matches!(item.icon, Icon::Symbol(name) if name == symbol));
            item.key.clone()
        })
        .collect()
}

#[tear_pbt::test]
fn only_requested_clipboard_results_survive_edits() {
    property(gens::vec(gens::usize_range(0..=9), 1..=18), |_, steps| {
        let service = Arc::new(Clipboard::default());
        let registry = Registry::new(vec![], service.clone()).unwrap();
        let host = registry.host(PluginId("devtools"));
        let fresh = || open(Operation::MinifyJson);
        let mut view = fresh();
        let mut seen = HashSet::new();
        let mut keys = snapshot(&*view, &mut seen);
        let mut requests = vec![];
        let mut current = None;
        let mut empty = true;
        let mut expected = Some("");
        for (id, step) in steps.into_iter().enumerate() {
            let mut changed = false;
            match step {
                0..=2 if empty => {
                    let item = *items(&*view).last().unwrap();
                    let Run::Plugin(payload) = item.actions.primary().run.clone() else {
                        panic!("expected read")
                    };
                    view.perform(payload, &host);
                    requests.push(id);
                    current = Some(id);
                }
                3..=5 if !requests.is_empty() => {
                    let index = if step == 3 { 0 } else { requests.len() - 1 };
                    let request = requests.remove(index);
                    let reply = service.0.lock().unwrap().remove(index);
                    reply((step != 5).then(|| "[1,\n2]".into()));
                    let accepted = current == Some(request);
                    assert_eq!(view.poll(), accepted);
                    if accepted {
                        changed = true;
                        current = None;
                        expected = (step != 5).then_some("[1,2]");
                    }
                }
                6..=9 => {
                    changed = true;
                    current = None;
                    empty = step >= 8;
                    expected = match step {
                        6 => {
                            view.set_query(" [3] ");
                            Some("[3]")
                        }
                        7 => {
                            view.set_query("{");
                            None
                        }
                        8 => {
                            view.set_query("");
                            Some("")
                        }
                        _ => {
                            view = fresh();
                            Some("")
                        }
                    };
                }
                _ => {}
            }
            assert!(!view.poll());
            assert_eq!(service.0.lock().unwrap().len(), requests.len());
            if changed {
                keys = snapshot(&*view, &mut seen);
            }
            let rows = items(&*view);
            assert!(rows.iter().map(|row| &row.key).eq(&keys));
            assert_eq!(
                rows.len(),
                usize::from(empty)
                    + match expected {
                        Some("") => 0,
                        None => 1,
                        Some(text) => Operation::MinifyJson.run(text).unwrap().len(),
                    }
            );
            if empty {
                assert_eq!(rows.last().unwrap().title, "Use Clipboard");
            }
            let row = &rows[0];
            let detail = view.detail(&row.key);
            match expected {
                Some("") => assert!(detail.is_none()),
                None => {
                    assert!(!detail.unwrap().markdown.is_empty());
                    assert_eq!(row.actions.len(), 1);
                    let Run::Plugin(payload) = row.actions.primary().run.clone() else {
                        panic!("expected edit")
                    };
                    if empty {
                        assert_eq!(&*payload.0, READ);
                    } else {
                        assert!(matches!(view.perform(payload, &host), Outcome::Done(effects) if effects.is_empty()));
                        assert_eq!(service.0.lock().unwrap().len(), requests.len());
                    }
                }
                Some(value) => {
                    assert_eq!(detail.unwrap().markdown, value);
                    assert_copy_paste(row, value);
                }
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn long_unicode_preview_preserves_the_full_copy() {
    let mut view = open(Operation::MinifyJson);
    let input = format!("\"{}\"", "🦀".repeat(PREVIEW_LIMIT));
    view.set_query(&input);
    let row = &items(&*view)[0];
    assert_eq!(view.detail_language(&row.key), Some("json"));
    let preview = view.detail(&row.key).unwrap().markdown;
    assert!(preview.len() <= PREVIEW_LIMIT + '…'.len_utf8());
    assert!(preview.ends_with('…'));
    let Run::Effect(Effect::Copy(clip)) = &row.actions.primary().run else {
        panic!("expected copy")
    };
    assert_eq!(clip.text.as_ref(), Some(&input));
    view.set_query(&" ".repeat(INPUT_LIMIT + 1));
    assert!(items(&*view)[0].title.contains("64 KiB"));
}

#[tear_pbt::test]
fn detail_language_tracks_json_outputs() {
    use Operation::*;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

    let documents = gens::constant_from([
        ("{}", true),
        ("[]", true),
        (r#"[null,{"x":[]},true]"#, true),
        (r#"{"x":[{}],"y":"\u0061"}"#, true),
        (r#""{\"x\":[]}" "#, false),
        (r#""\u005b\u005d""#, false),
        ("-1.25e3", false),
        ("true", false),
        ("false", false),
        ("null", false),
    ]);
    property(documents, |_, (doc, container)| {
        let json = Some("json");
        let languages = |op, input: &str| {
            let mut view = open(op);
            view.set_query(input);
            items(&*view)
                .iter()
                .map(|item| view.detail_language(&item.key))
                .collect::<Vec<_>>()
        };
        for op in [FormatJson, MinifyJson, ValidateJson, StringifyJson] {
            let rows = languages(op, doc);
            assert!(!rows.is_empty() && rows.iter().all(|lang| *lang == json));
        }
        assert_eq!(languages(FormatJson, ""), [None]);
        assert_eq!(languages(FormatJson, "{"), [None]);
        for (text, expected) in [(doc, json), (&format!("{doc}!"), None)] {
            assert_eq!(
                languages(UnstringifyJson, &serde_json::to_string(text).unwrap()),
                [expected]
            );
        }
        let field = container.then_some("json");
        let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"x":{doc}}}"#));
        let claims = URL_SAFE_NO_PAD.encode(format!(r#"{{"a":{doc},"b":"[]","exp":0}}"#));
        assert_eq!(
            languages(InspectJwt, &format!("{header}.{claims}.")),
            [json, field, json, field, None, None]
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn result_rows_preserve_values_and_actions() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let claims = URL_SAFE_NO_PAD.encode(r#"{"exp":0,"sub":"","x":"a\nb","nested":[]}"#);
    let inputs = gens::constant_from([
        "0".to_owned(),
        "{".into(),
        "aGVsbG8=".into(),
        r#""a\nb""#.into(),
        "https://example.org/path?k=&k=y".into(),
        "🦀".repeat(35),
        format!("{claims}.{claims}."),
    ]);
    property((inputs, gens::bool()), |_, (input, clipboard)| {
        let service = Arc::new(Clipboard::default());
        let registry = Registry::new(vec![], service.clone()).unwrap();
        let host = registry.host(PluginId("devtools"));
        for op in crate::DevTools::new(crate::Config::default()).operations() {
            let mut view = open(op);
            if clipboard {
                view.perform(Payload(READ.into()), &host);
                service.0.lock().unwrap().pop().unwrap()(Some(input.clone()));
                assert!(view.poll());
            } else {
                view.set_query(&input);
            }
            snapshot(&*view, &mut HashSet::new());
            let mut results = items(&*view);
            if clipboard {
                let footer = sections(&*view).last().unwrap();
                assert!(footer.title.is_none());
                assert_eq!(footer.items.len(), 1);
                let last = results.pop().unwrap();
                assert_eq!(last.title, "Use Clipboard");
                assert!(view.detail(&last.key).is_none());
            }
            let rows = match op.run(&input) {
                Ok(rows) => rows,
                Err(message) => {
                    assert_eq!(results.len(), 1);
                    let item = results[0];
                    assert_eq!(item.sensitive.as_deref(), Some("Input error"));
                    assert_eq!(view.detail(&item.key).unwrap().markdown, message);
                    assert_eq!(item.actions.len(), 1);
                    let action = item.actions.primary();
                    assert_eq!(action.title, if clipboard { "Use Clipboard Again" } else { "Edit Input" });
                    let Run::Plugin(payload) = action.run.clone() else { panic!("expected edit") };
                    assert_eq!(&*payload.0 == READ, clipboard);
                    assert!(matches!(view.perform(payload, &host), Outcome::Done(effects) if effects.is_empty()));
                    if clipboard {
                        service.0.lock().unwrap().pop().unwrap()(Some("0".into()));
                        assert!(view.poll());
                    } else {
                        view.perform(Payload(READ.into()), &host);
                    }
                    assert!(service.0.lock().unwrap().is_empty());
                    continue;
                }
            };
            assert_eq!(results.len(), rows.len());
            if op != Operation::InspectJwt && !rows.is_empty() {
                assert_eq!(sections(&*view).len(), 1 + usize::from(clipboard));
                assert_eq!(sections(&*view)[0].title.as_deref(), clipboard.then_some("Clipboard"));
            }
            for (item, row) in results.into_iter().zip(rows) {
                let shown = row.preview.as_deref().unwrap_or(&row.value);
                assert_eq!(item.sensitive.as_deref(), Some(row.label));
                assert_eq!(view.detail_language(&item.key), row.language);
                assert_eq!(view.detail(&item.key).unwrap().markdown, shown);
                // Exact titles are pinned by the example properties below.
                assert!(!item.title.is_empty() && !item.title.contains(['\r', '\n']));
                assert!(item.title.len() <= 128 + '…'.len_utf8());
                if row.language.is_some() {
                    assert_eq!(item.title, row.key.as_deref().unwrap_or(row.label));
                }
                if let Some(subtitle) = &item.subtitle {
                    assert_eq!(subtitle, row.label);
                    assert!(row.key.is_none() && row.language.is_none());
                    assert!(shown.starts_with(item.title.trim_end_matches('…')));
                }
                assert_copy_paste(item, &row.value);
            }
        }
    }).slow_case_ms(Some(10_000)).total_generation_timeout_ms(Some(120_000)).check();
}

#[tear_pbt::test]
fn input_keys_stay_in_masked_titles() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    property(
        (gens::usize_range(0..=9), gens::bool()),
        |_, (n, clipboard)| {
            let key = format!("private-key-{n}");
            let object = URL_SAFE_NO_PAD.encode(format!(r#"{{"{key}":"value"}}"#));
            let token = format!("{object}.{object}.");
            let url = format!("https://example.org/?{key}=value");
            for (op, input) in [(Operation::InspectJwt, token), (Operation::InspectUrl, url)] {
                let mut view = open(op);
                if clipboard {
                    let service = Arc::new(Clipboard::default());
                    let registry = Registry::new(vec![], service.clone()).unwrap();
                    view.perform(Payload(READ.into()), &registry.host(PluginId("devtools")));
                    service.0.lock().unwrap().pop().unwrap()(Some(input));
                    assert!(view.poll());
                } else {
                    view.set_query(&input);
                }
                for item in items(&*view) {
                    assert!(!item.sensitive.as_deref().unwrap_or_default().contains(&key));
                    assert!(!item.subtitle.as_deref().unwrap_or_default().contains(&key));
                }
                let groups = sections(&*view);
                let title = format!("{key}: value");
                if op == Operation::InspectJwt {
                    assert_eq!(groups.len(), 2 + usize::from(clipboard));
                    let prefix = if clipboard { "Clipboard · " } else { "" };
                    for (group, name, first, category) in [
                        (&groups[0], "Header", "Decoded header", "Header field"),
                        (
                            &groups[1],
                            "Claims · signature not verified",
                            "Decoded claims",
                            "Claim",
                        ),
                    ] {
                        assert_eq!(group.title.as_ref().unwrap(), &format!("{prefix}{name}"));
                        assert_eq!(group.items.len(), 2);
                        assert_eq!(group.items[0].title, first);
                        assert_eq!(group.items[1].title, title);
                        assert_eq!(group.items[1].sensitive.as_deref(), Some(category));
                        assert!(group.items[1].subtitle.is_none());
                    }
                } else {
                    let field = groups[0].items.iter().find(|i| i.title == title).unwrap();
                    assert_eq!(field.sensitive.as_deref(), Some("Query parameter"));
                    assert!(field.subtitle.is_none());
                }
            }
            // Decoded keys with line breaks still render as one line.
            let mut view = open(Operation::InspectUrl);
            view.set_query(&format!("https://example.org/?a%0D{n}%0Ab=value"));
            let titles: Vec<_> = items(&*view).iter().map(|i| i.title.as_str()).collect();
            assert!(
                titles.contains(&format!("a {n} b: value").as_str()),
                "{titles:?}"
            );
            assert!(titles.iter().all(|t| !t.contains(['\r', '\n'])));
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn unstringified_titles_respect_line_and_byte_limits() {
    let label = "Unstringified text";
    let cases = gens::constant_from([
        (String::new(), label.to_owned(), None),
        ("a\nb".into(), label.into(), None),
        ("a\rb".into(), label.into(), None),
        ("{}".into(), label.into(), None),
        ("hello".into(), "hello".into(), Some(label)),
        (
            "🦀".repeat(33),
            format!("{}…", "🦀".repeat(32)),
            Some(label),
        ),
    ]);
    property(cases, |_, (text, title, subtitle)| {
        let mut view = open(Operation::UnstringifyJson);
        view.set_query(&serde_json::to_string(&text).unwrap());
        let item = items(&*view)[0];
        assert_eq!(item.title, title);
        assert_eq!(item.subtitle.as_deref(), subtitle);
        assert_copy_paste(item, &text);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
