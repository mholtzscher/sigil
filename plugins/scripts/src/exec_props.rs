use super::{
    catalog_props::{Service, executable},
    *,
};
use sigil_core::{Metadata, PluginId, Registry, Run, Screen};
use tear_pbt::prelude::*;

const LIST_JSON: &str = r#"{
    "items": [{
        "title": "🌍",
        "actions": [
            {"title": "Open", "open_url": "https://example.com"},
            {"title": "Copy", "copy": "text"}
        ]
    }]
}"#;

struct Output {
    stdout: String,
    chunk: usize,
    code: i32,
}
impl Runner for Output {
    fn run(
        &self,
        _: &Script,
        _: &[String],
        out: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        for chunk in self.stdout.as_bytes().chunks(self.chunk) {
            out(false, chunk)
        }
        out(true, b"stderr");
        Ok(self.code)
    }
}

#[tear_pbt::test]
fn output_effects() {
    let cases = (
        gens::constant_from(["silent", "compact", "inline", "list", "fullOutput"]),
        gens::bool(),
        gens::bool(),
        gens::constant_from([1, 257, 8192, 300000]),
        gens::constant_from([0usize, 1, 262137, 262138, 262144, 270000]),
    );
    property(cases, |cx, (mode, bad, empty, chunk, size)| {
        cx.collect(mode);
        cx.collect(if bad { "failed" } else { "success" });
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test");
        executable(&path, &format!("# @sigil.title Test\n# @sigil.mode {mode}"));
        let service = Arc::new(Service::default());
        let registry = Registry::new(vec![], service.clone()).unwrap();
        let host = registry.host(PluginId("scripts"));
        let stdout = match mode {
            "fullOutput" => "a🌍z".repeat(size / 6) + &"x".repeat(size % 6),
            "list" if !empty => LIST_JSON.into(),
            "list" => "{oops".into(),
            _ if empty => " \n\t".into(),
            _ => "first\n  last🌍  \n  \n".into(),
        };
        let code = if bad { 9 } else { 0 };
        let runner = Arc::new(Output {
            stdout,
            code,
            chunk,
        });
        let manual = Manual {
            state: Arc::default(),
            runner: runner.clone(),
        };
        let result =
            view::run_with_args(Arc::new(read_script(path).unwrap()), manual, vec![], &host);
        let effects = service.effects.lock().unwrap();
        if matches!(mode, "compact" | "silent" | "inline") {
            let Outcome::Done(immediate) = result else {
                panic!("HUD mode pushed a view")
            };
            assert!(
                matches!(immediate.as_slice(), [Effect::Close]),
                "HUD mode must close immediately"
            );
            if empty && !bad {
                assert!(
                    effects.is_empty(),
                    "blank stdout must not produce a success HUD"
                );
                return;
            }
            let [Effect::SensitiveHud { text, masked }] = effects.as_slice() else {
                panic!("expected one sensitive script HUD, got {effects:?}")
            };
            if bad {
                assert_eq!(text, "Script failed: 9", "failure HUD exit code");
                assert_eq!(masked, "Script failed (9)", "masked failure HUD");
            } else {
                assert_eq!(text, "last🌍", "last non-empty stdout line");
                assert_eq!(masked, "Script finished", "masked success HUD");
            }
            return;
        }
        assert!(effects.is_empty());
        let Outcome::Push(mut view) = result else {
            panic!("output view")
        };
        assert!(view.poll());
        assert!(!view.poll());
        match view.screen() {
            Screen::Detail(detail) if mode == "fullOutput" => {
                let combined = format!("{}stderr", runner.stdout);
                let cap = 256 * 1024;
                let expected = if combined.len() > cap {
                    cx.collect("truncated");
                    format!(
                        "…truncated\n{}",
                        String::from_utf8_lossy(&combined.as_bytes()[combined.len() - cap..])
                    )
                } else {
                    combined
                };
                assert_eq!(detail.markdown.len(), expected.len(), "tail length");
                assert_eq!(detail.markdown, expected);
                assert_eq!(
                    detail.metadata[0],
                    Metadata::new("Exit code", code.to_string())
                );
                assert_eq!(detail.metadata[1].key, "Duration");
            }
            Screen::Detail(detail) if bad || empty => {
                cx.collect("list error");
                assert!(detail.markdown.contains(if bad {
                    "Script failed: 9"
                } else {
                    "Invalid list JSON"
                }));
                assert!(
                    detail.markdown.contains(&runner.stdout),
                    "list error must include raw stdout"
                );
                assert!(
                    detail.markdown.contains("stderr"),
                    "list error must include stderr"
                );
            }
            Screen::List { sections } if mode == "list" && !bad && !empty => {
                cx.collect("list actions");
                let row = &sections[0].items[0];
                assert_eq!(row.title, "🌍");
                let mut actions = row.actions.iter();
                let open = actions.next().expect("missing primary action");
                assert_eq!(open.title, "Open", "primary action title");
                let Run::Effect(Effect::OpenUrl(url)) = &open.run else {
                    panic!("primary action must open a URL")
                };
                assert_eq!(url, "https://example.com", "primary action URL");
                let copy = actions.next().expect("missing secondary action");
                assert_eq!(copy.title, "Copy", "secondary action title");
                let Run::Effect(Effect::Copy(clip)) = &copy.run else {
                    panic!("secondary action must copy text")
                };
                assert_eq!(clip.text.as_deref(), Some("text"), "copied text");
                assert!(actions.next().is_none(), "unexpected extra list action");
            }
            _ => panic!("unexpected output screen"),
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn process_argv() {
    let arg = gens::tuple((
        gens::string_of(gens::char(), 0..=24),
        gens::constant_from([
            "",
            "",
            "'",
            "\"",
            "\n",
            "; :",
            "$(printf injected)",
            "*",
            " a b ",
            "\\",
            "--",
        ]),
    ));
    let cases = (gens::vec(arg, 0..=5), gens::bool());
    property(cases, |cx, (values, subdir)| {
        let args: Vec<_> = values
            .into_iter()
            .map(|(s, suffix)| s.replace('\0', "") + suffix)
            .collect();
        if args.iter().any(|s| !s.is_ascii()) {
            cx.collect("unicode")
        }
        if args.iter().any(|s| s.contains(['\'', '"'])) {
            cx.collect("quotes")
        }
        if args.iter().any(|s| s.contains(char::is_whitespace)) {
            cx.collect("whitespace")
        }
        if args.is_empty() {
            cx.collect("no args")
        }
        if args.iter().any(String::is_empty) {
            cx.collect("empty arg")
        }
        if args.iter().any(|s| s.contains(['$', '*', ';'])) {
            cx.collect("metacharacters")
        }
        let tmp = tempfile::tempdir().unwrap();
        let _guard=PROCESS_TEST_LOCK.lock().unwrap();
        let path = tmp.path().join("script with spaces");
        let cwd = if subdir {
            cx.collect("relative cwd");
            fs::create_dir(tmp.path().join("work")).unwrap();
            "work"
        } else {
            "."
        };
        fs::write(tmp.path().join(cwd).join("marker"), "").unwrap();
        executable(
            &path,
            &format!(
                "#!/bin/sh\n# @sigil.title Echo\n# @sigil.currentDirectoryPath {cwd}\n[ -f marker ] || exit 7\nif read -r value; then exit 8; fi\nfor arg do printf '%s\\000' \"$arg\"; done\n"
            ),
        );
        let mut actual = vec![];
        let status =
            Process(Duration::from_secs(5)).run(&read_script(path).unwrap(), &args, &mut |err, b| {
                assert!(!err);
                actual.extend_from_slice(b)
            });
        assert_eq!(status, Ok(0));
        let expected: Vec<_> = args.iter().flat_map(|s| s.bytes().chain([0])).collect();
        assert_eq!(actual, expected, "argv bytes and boundaries");
    }).check();
}
