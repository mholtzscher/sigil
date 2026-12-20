use super::*;
use sigil_core::{Outcome, PluginId, Registry, Run, Services};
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
                Run::Plugin(_) => "warning",
                Run::Effect(Effect::Copy(_)) => "terminal",
                _ => panic!("unexpected action"),
            };
            assert!(matches!(item.icon, Icon::Symbol(name) if name == symbol));
            item.key.clone()
        })
        .collect()
}

fn typed(op: Operation) -> Box<dyn View> {
    let registry = Registry::new(vec![], Arc::new(crate::props::Inline)).unwrap();
    open(op, registry.host(PluginId("devtools")))
}

#[tear_pbt::test]
fn clipboard_auto_load() {
    property(gens::vec(gens::usize_range(0..=10), 1..=24), |_, steps| {
        let service = Arc::new(Clipboard::default());
        let registry = Registry::new(vec![], service.clone()).unwrap();
        let host = registry.host(PluginId("devtools"));
        let fresh = || open(Operation::Json, host.clone());
        let mut view = fresh();
        let mut seen = HashSet::new();
        let mut keys = vec![];
        let mut requests = vec![0];
        let mut generation = 0;
        let mut edited = false;
        let mut ready = None;
        let mut compact = "";
        for step in steps.into_iter().chain([10]) {
            let mut changed = false;
            match step {
                0 => {
                    view = fresh();
                    generation += 1;
                    requests.push(generation);
                    edited = false;
                    ready = None;
                    compact = "";
                    changed = true;
                }
                1..=6 if !requests.is_empty() => {
                    let index = if step == 1 { 0 } else { requests.len() - 1 };
                    let request = requests.remove(index);
                    let reply = service.0.lock().unwrap().remove(index);
                    let text = match step {
                        1 | 2 => Some("[1,\n2]".to_owned()),
                        3 => Some("{".into()),
                        4 => None,
                        5 => Some(String::new()),
                        _ => Some(format!("{}0", " ".repeat(INPUT_LIMIT))),
                    };
                    if request == generation && step <= 2 && !edited {
                        ready = text.clone();
                    }
                    reply(text);
                }
                7 | 8 => {
                    if step == 7 {
                        edited = true;
                        ready = None;
                        compact = "[3]";
                    } else {
                        compact = "";
                    }
                    view.set_query(compact);
                    changed = true;
                }
                9 | 10 => {
                    assert_eq!(view.poll(), ready.is_some());
                    let query = view.take_query();
                    assert_eq!(query, ready.take());
                    if let Some(text) = query {
                        view.set_query(&text);
                        compact = "[1,2]";
                        changed = true;
                    }
                }
                _ => {}
            }
            assert_eq!(view.take_query(), None);
            assert_eq!(service.0.lock().unwrap().len(), requests.len());
            if changed {
                keys = snapshot(&*view, &mut seen);
            }
            let rows = items(&*view);
            assert!(rows.iter().map(|row| &row.key).eq(&keys));
            assert!(rows.iter().all(|row| row.title != "Use Clipboard"));
            if compact.is_empty() {
                assert!(rows.is_empty());
            } else {
                assert_eq!(rows.len(), 5);
                assert_copy_paste(rows[1], compact);
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn check_clipboard(op: Operation, input: &str, accepted: bool) {
    let service = Arc::new(Clipboard::default());
    let registry = Registry::new(vec![], service.clone()).unwrap();
    let mut view = open(op, registry.host(PluginId("devtools")));
    service.0.lock().unwrap().pop().unwrap()(Some(input.to_owned()));
    assert_eq!(view.poll(), accepted, "{op:?}, {} bytes", input.len());
    let query = view.take_query();
    assert_eq!(query.as_deref(), accepted.then_some(input));
    assert!(items(&*view).is_empty());
    if let Some(text) = query {
        view.set_query(&text);
        assert!(!items(&*view).is_empty());
        assert!(
            items(&*view)
                .iter()
                .all(|item| matches!(item.actions.primary().run, Run::Effect(Effect::Copy(_))))
        );
    }
    assert!(!view.poll());
    assert_eq!(view.take_query(), None);
}

#[tear_pbt::test]
fn jwt_signature_encoding() {
    let signatures = gens::constant_from([
        ("", true),
        ("abc", true),
        ("-_8", true),
        ("A", false),
        ("AAAAA", false),
        ("AB", false),
        ("YQ==", false),
        ("a!", false),
    ]);
    property(signatures, |_, (signature, accepted)| {
        let token = format!("e30.e30.{signature}");
        assert_eq!(Operation::InspectJwt.run(&token).is_ok(), accepted);
        check_clipboard(Operation::InspectJwt, &token, accepted);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn clipboard_candidates() {
    use Operation::*;
    let cases = gens::constant_from([
        (InspectJwt, "abc.def.ghi", false),
        (ConvertTimestamp, " 123456789 ", true),
        (ConvertTimestamp, "12345678901", true),
        (ConvertTimestamp, "123456789012", true),
        (ConvertTimestamp, "12345678901234", true),
        (ConvertTimestamp, "42ms", true),
        (ConvertTimestamp, "2026-12-20T12:00:00Z", true),
        (ConvertTimestamp, "42", false),
        (ConvertTimestamp, "-123456789", false),
        (ConvertTimestamp, "123456789012345", false),
        (ConvertTimestamp, "123456789s", false),
        (InspectUrl, "https://example.org", true),
        (InspectUrl, "bare", false),
        (InspectUrl, "mailto:user@example.org", false),
        (Json, " \n{}", true),
        (Json, "[]", true),
        (Json, r#""word""#, true),
        (Json, "true", false),
        (Json, "42", false),
        (Json, "{", false),
        (Base64, " YQ== ", true),
        (Base64, "YQ", false),
        (Base64, "AA==", false),
        (Base64, "/w==", false),
        (Base64, "word", false),
        (Base64, "    ", false),
        (ConvertCase, "café", true),
        (ConvertCase, "42", false),
        (ConvertCase, "  ", false),
        (ConvertCase, "first\nsecond", false),
        (ConvertCase, "a\rb", false),
    ]);
    property(
        (cases, gens::usize_range(49..=51)),
        |_, ((op, input, accepted), n)| {
            check_clipboard(op, input, accepted);
            check_clipboard(ConvertCase, &"é".repeat(n), n <= 50);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn clipboard_byte_limit() {
    property(gens::usize_range(65_535..=65_537), |_, bytes| {
        let input = format!("[\"🦀\"]{}", " ".repeat(bytes - 8));
        assert_eq!(input.len(), bytes);
        check_clipboard(Operation::Json, &input, bytes <= 65_536);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn long_unicode_preview_preserves_the_full_copy() {
    let mut view = typed(Operation::Json);
    let input = format!("\"{}\"", "🦀".repeat(PREVIEW_LIMIT));
    view.set_query(&input);
    let row = &items(&*view)[1];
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
            let mut view = typed(op);
            view.set_query(input);
            items(&*view)
                .iter()
                .map(|item| view.detail_language(&item.key))
                .collect::<Vec<_>>()
        };
        let rows = languages(Json, doc);
        assert!(!rows.is_empty() && rows.iter().all(|lang| *lang == json));
        assert!(languages(Json, "").is_empty());
        assert_eq!(languages(Json, "{"), [None]);
        for (text, expected) in [(doc, json), (&format!("{doc}!"), None)] {
            assert_eq!(
                languages(Json, &serde_json::to_string(text).unwrap())[0],
                expected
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
    property(inputs, |_, input| {
        let service = Arc::new(Clipboard::default());
        let registry = Registry::new(vec![], service.clone()).unwrap();
        let host = registry.host(PluginId("devtools"));
        for op in crate::DevTools::new(crate::Config::default()).operations() {
            let mut view = open(op, host.clone());
            assert!(view.multiline_query());
            assert_eq!(view.placeholder(), "Type or paste input…");
            service.0.lock().unwrap().pop().unwrap()(None);
            view.set_query(&input);
            snapshot(&*view, &mut HashSet::new());
            let results = items(&*view);
            let rows = match op.run(&input) {
                Ok(rows) => rows,
                Err(message) => {
                    assert_eq!(results.len(), 1);
                    let item = results[0];
                    assert_eq!(item.sensitive.as_deref(), Some("Input error"));
                    assert_eq!(view.detail(&item.key).unwrap().markdown, message);
                    assert_eq!(item.actions.len(), 1);
                    let action = item.actions.primary();
                    assert_eq!(action.title, "Edit Input");
                    let Run::Plugin(payload) = action.run.clone() else { panic!("expected edit") };
                    assert!(matches!(view.perform(payload, &host), Outcome::Done(effects) if effects.is_empty()));
                    assert!(service.0.lock().unwrap().is_empty());
                    continue;
                }
            };
            assert_eq!(results.len(), rows.len());
            if op != Operation::InspectJwt && !rows.is_empty() {
                assert_eq!(sections(&*view).len(), 1);
                assert_eq!(sections(&*view)[0].title.as_deref(), None);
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
    property(gens::usize_range(0..=9), |_, n| {
        let key = format!("private-key-{n}");
        let object = URL_SAFE_NO_PAD.encode(format!(r#"{{"{key}":"value"}}"#));
        let token = format!("{object}.{object}.");
        let url = format!("https://example.org/?{key}=value");
        for (op, input) in [(Operation::InspectJwt, token), (Operation::InspectUrl, url)] {
            let mut view = typed(op);
            view.set_query(&input);
            for item in items(&*view) {
                assert!(!item.sensitive.as_deref().unwrap_or_default().contains(&key));
                assert!(!item.subtitle.as_deref().unwrap_or_default().contains(&key));
            }
            let groups = sections(&*view);
            let title = format!("{key}: value");
            if op == Operation::InspectJwt {
                assert_eq!(groups.len(), 2);
                for (group, name, first, category) in [
                    (&groups[0], "Header", "Decoded header", "Header field"),
                    (
                        &groups[1],
                        "Claims · signature not verified",
                        "Decoded claims",
                        "Claim",
                    ),
                ] {
                    assert_eq!(group.title.as_ref().unwrap(), name);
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
        let mut view = typed(Operation::InspectUrl);
        view.set_query(&format!("https://example.org/?a%0D{n}%0Ab=value"));
        let titles: Vec<_> = items(&*view).iter().map(|i| i.title.as_str()).collect();
        assert!(
            titles.contains(&format!("a {n} b: value").as_str()),
            "{titles:?}"
        );
        assert!(titles.iter().all(|t| !t.contains(['\r', '\n'])));
    })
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
        let mut view = typed(Operation::Json);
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
