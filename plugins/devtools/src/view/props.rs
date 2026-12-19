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

fn items(view: &dyn View) -> &[Item] {
    let Screen::List { sections } = view.screen() else {
        panic!("expected list")
    };
    &sections[0].items
}

fn snapshot(view: &dyn View, seen: &mut HashSet<ItemKey>) -> Vec<ItemKey> {
    items(view)
        .iter()
        .map(|item| {
            assert!(seen.insert(item.key.clone()), "reused item key");
            let symbol = match item.actions.primary().run {
                Run::Plugin(_) => "clipboard",
                Run::Effect(Effect::Pop) => "warning",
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
                    let item = items(&*view).last().unwrap();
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
                    assert!(matches!(
                        row.actions.primary().run,
                        Run::Effect(Effect::Pop)
                    ));
                }
                Some(value) => {
                    assert_eq!(detail.unwrap().markdown, value);
                    let mut actions = row.actions.iter();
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
