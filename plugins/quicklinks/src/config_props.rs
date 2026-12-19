use super::*;
use tear_pbt::prelude::*;
use toml_edit::DocumentMut;

pub(super) const ID: PluginId = PluginId("quicklinks");

#[derive(Default)]
pub(super) struct Inline {
    dir: PathBuf,
    effects: Mutex<Vec<Effect>>,
    pub clipboard: Mutex<Option<String>>,
}
impl Services for Inline {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job()
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {
        assert_eq!(plugin, ID);
        self.effects.lock().unwrap().extend(effects);
    }
    fn read_clipboard_text(&self, reply: Box<dyn FnOnce(Option<String>) + Send>) {
        reply(self.clipboard.lock().unwrap().take());
    }
}
impl Inline {
    pub fn at(dir: PathBuf) -> Self {
        Self {
            dir,
            ..Default::default()
        }
    }
    pub fn take(&self) -> Vec<Effect> {
        std::mem::take(&mut *self.effects.lock().unwrap())
    }
    pub fn start(self: &Arc<Self>, links: Vec<LinkSpec>, path: Option<PathBuf>) -> Registry {
        let plugin = Quicklinks::new(Settings { links }, path);
        let r = Registry::new(vec![Arc::new(plugin)], self.clone()).unwrap();
        r.start();
        r
    }
}
pub(super) fn hits(r: &Registry, q: &str) -> Vec<Hit> {
    r.search_job(Query::new(q), Default::default(), 64)()
}
pub(super) fn run(r: &Registry, hit: &Hit, title: &str) -> Outcome {
    let action = hit.data.actions.iter().find(|a| a.title == title).unwrap();
    match &action.run {
        Run::Plugin(p) => r.perform(&hit.item, p.clone()),
        Run::Effect(e) => Outcome::Done(vec![e.clone()]),
    }
}

const HEADER: &str = "# keep me\n[plugins.scripts]\npaths  = [ 'a', 'b' ]  # untouched\n";
const FOOTER: &str = "\n[other]\nanswer =  42 # trailing\n";
fn fixture(inline: bool, count: usize, eq: &str) -> String {
    let mut text = HEADER.to_owned();
    if inline {
        text.push_str("[plugins.quicklinks]\nlinks = [\n");
    }
    for i in 0..count {
        text.push_str(&format!("# note {i}\n"));
        let (start, sep, end) = if inline {
            ("  { ", ", ", " },\n")
        } else {
            ("[[plugins.quicklinks.links]]\n", "\n", "\n")
        };
        text.push_str(&format!(
            "{start}name{eq}'Link'{sep}url{eq}'https://x.test/{i}'{sep}icon{eq}'🐝'{end}"
        ));
    }
    if inline {
        text.push_str("]\n");
    }
    text + FOOTER
}

fn parse(text: &str) -> Vec<LinkSpec> {
    let doc = text.parse::<DocumentMut>().unwrap();
    let Some(entries) = doc["plugins"]
        .get("quicklinks")
        .and_then(|q| q.get("links"))
    else {
        return vec![];
    };
    let count = entries
        .as_array()
        .map_or_else(|| entries.as_array_of_tables().unwrap().len(), |a| a.len());
    (0..count)
        .map(|i| {
            let row = &entries[i];
            let field = |k: &str| row.get(k).map(|v| v.as_str().unwrap().to_owned());
            LinkSpec {
                name: field("name").unwrap(),
                url: field("url").unwrap(),
                keyword: field("keyword"),
                icon: field("icon"),
            }
        })
        .collect()
}

fn catalog(r: &Registry) -> BTreeMap<String, Hit> {
    hits(r, "Link")
        .into_iter()
        .filter(|h| {
            !matches!(
                h.data.title.as_str(),
                "Create Quicklink" | "Manage Quicklinks"
            )
        })
        .map(|h| (h.item.key.as_str().to_owned(), h))
        .collect()
}

fn check(r: &Registry, config: &[LinkSpec], apps: &BTreeMap<usize, LinkSpec>) {
    let actual = catalog(r);
    assert_eq!(actual.len(), config.len() + apps.len(), "publication count");
    for (key, link) in config
        .iter()
        .enumerate()
        .map(|(i, l)| (format!("config:{i}"), l))
        .chain(apps.iter().map(|(i, l)| (format!("app:{i}"), l)))
    {
        let item = &actual[&key].data;
        assert_eq!(item.title, link.name);
        assert_eq!(item.subtitle.as_ref(), Some(&link.url));
        assert_eq!(item.keywords, link.keyword.as_slice());
        if let Some(icon) = &link.icon {
            assert!(matches!(&item.icon,Icon::Emoji(s) if s.as_ref()==icon));
        }
        assert_eq!(
            item.accessories
                .iter()
                .any(|a| matches!(a,Accessory::Tag(t) if t=="Config")),
            key.starts_with("config:")
        );
    }
}

fn reject_invalid(r: &Registry, pick: usize, duplicate: Option<&str>) {
    let mut editor = r
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("create"),
        })
        .outcome
        .unwrap();
    let keyword = duplicate
        .map(str::to_uppercase)
        .unwrap_or_else(|| "two words".into());
    let (field, fields) = match pick {
        0 => (0, ["  ", "https://x.test/", ""]),
        1 => (1, ["Link", "missing scheme", ""]),
        2 => (1, ["Link", "https://x.test/{bad}", ""]),
        3 => (1, ["Link", "https://x.test/{query", ""]),
        _ => (2, ["Link", "https://x.test/", keyword.as_str()]),
    };
    for (id, value) in ["name", "url", "keyword"].into_iter().zip(fields) {
        editor.set_field(id, value.into());
    }
    assert!(matches!(editor.submit(&r.host(ID)),Outcome::Done(e) if e.is_empty()));
    let Screen::Form(f) = editor.screen() else {
        panic!("expected editor")
    };
    assert!(f.fields[field].error.is_some());
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Create,
    EditApp,
    DeleteApp,
    Edit,
    Delete,
    StaleName,
    StaleUrl,
    External,
    Replace,
    Reload,
    Invalid,
}

#[tear_pbt::test]
fn link_history() {
    use Step::*;
    let steps = gens::tuple((
        gens::constant_from([
            Create, EditApp, DeleteApp, Edit, Delete, StaleName, StaleUrl, External, Replace,
            Reload, Invalid,
        ]),
        gens::usize_range(0..=5),
    ));
    let report = property(
        (
            gens::constant_from([true, false]),
            gens::usize_range(1..=3),
            gens::constant_from(["=", "  =  ", "\t=\t"]),
            gens::vec(steps, 1..=14),
        ),
        |cx, (inline, count, eq, steps)| {
            cx.collect(if inline { "inline" } else { "tables" });
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let initial = fixture(inline, count, eq);
            fs::write(&path, &initial).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
            }
            let service = Arc::new(Inline::at(dir.path().into()));
            let restart = || {
                service.start(
                    parse(&fs::read_to_string(&path).unwrap()),
                    Some(path.clone()),
                )
            };
            let mut config = parse(&initial);
            let mut apps = BTreeMap::new();
            let mut last = 0;
            let mut r = restart();
            let mut extra = String::new();
            let mut notes = count;
            check(&r, &config, &apps);
            for (n, (mut step, pick)) in steps.into_iter().enumerate() {
                if matches!(step, EditApp | DeleteApp) && apps.is_empty() {
                    step = Create;
                }
                if matches!(step, Edit | Delete | StaleName | StaleUrl) && config.is_empty() {
                    step = Replace;
                }
                cx.collect(format!("{step:?}"));
                let before = fs::read_to_string(&path).unwrap();
                match step {
                    Reload => r = restart(),
                    Invalid => {
                        let duplicate = config
                            .iter()
                            .chain(apps.values())
                            .find_map(|l| l.keyword.as_deref());
                        if pick >= 4 && duplicate.is_some() {
                            cx.collect("duplicate keyword");
                        }
                        reject_invalid(&r, pick, duplicate);
                        assert_eq!(fs::read_to_string(&path).unwrap(), before);
                    }
                    Replace => {
                        // Config links are created externally, never by the Create command.
                        notes = 1 + pick % 3;
                        let replacement = fixture(pick % 2 == 0, notes, eq) + &extra;
                        fs::write(&path, &replacement).unwrap();
                        config = parse(&replacement);
                        r = restart();
                    }
                    External => {
                        extra.push_str(&format!("# outside {n}\n"));
                        fs::write(&path, format!("{before}# outside {n}\n")).unwrap();
                    }
                    _ => {
                        let app = matches!(step, Create | EditApp | DeleteApp);
                        let index = if matches!(step, Create) {
                            last += 1;
                            last
                        } else if app {
                            *apps.keys().nth(pick % apps.len()).unwrap()
                        } else {
                            pick % config.len()
                        };
                        let stale = matches!(step, StaleName | StaleUrl);
                        let delete = matches!(step, Delete | DeleteApp | StaleUrl);
                        let link = LinkSpec {
                            name: format!("Link \"{n}\""),
                            url: format!("https://new.test/{n}"),
                            keyword: (pick % 2 == 0).then(|| format!("k{n}")),
                            icon: (!app).then(|| "🐝".into()),
                        };
                        let previous = (!app && !stale)
                            .then(|| catalog(&r).remove(&format!("config:{index}")).unwrap());
                        let outcome = if delete {
                            let hit = &catalog(&r)
                                [&format!("{}:{index}", if app { "app" } else { "config" })];
                            if stale {
                                let old = &config[index].url;
                                fs::write(
                                    &path,
                                    before.replace(old, &format!("https://outside.test/{n}")),
                                )
                                .unwrap();
                            }
                            run(&r, hit, "Delete").unwrap().submit(&r.host(ID))
                        } else {
                            let mut view = if matches!(step, Create) {
                                r.open(&CommandRef {
                                    plugin: ID,
                                    command: CommandId("create"),
                                })
                                .outcome
                                .unwrap()
                            } else {
                                let key = format!("{}:{index}", if app { "app" } else { "config" });
                                let Outcome::Push(v) = run(&r, &catalog(&r)[&key], "Edit") else {
                                    panic!("missing editor")
                                };
                                v
                            };
                            if stale {
                                let old = &config[index].name;
                                fs::write(
                                    &path,
                                    before.replace(old, &format!("Link external {n}")),
                                )
                                .unwrap();
                            }
                            view.set_field("name", link.name.clone());
                            view.set_field("url", link.url.clone());
                            view.set_field("keyword", link.keyword.clone().unwrap_or_default());
                            view.submit(&r.host(ID))
                        };
                        let Outcome::Done(mut effects) = outcome else {
                            panic!("unexpected screen")
                        };
                        effects.extend(service.take());
                        let [Effect::Hud(message), ..] = effects.as_slice() else {
                            panic!("no feedback")
                        };
                        if let Some(hit) = previous {
                            let Outcome::Done(e) = run(&r, &hit, "Delete") else {
                                panic!("stale action")
                            };
                            assert!(
                                matches!(&e[..], [Effect::Hud(s)] if s=="Quicklink changed"),
                                "old revision"
                            );
                        }
                        if stale {
                            assert_eq!(message, "config.toml changed — reopen Sigil");
                            let old = if delete {
                                &config[index].url
                            } else {
                                &config[index].name
                            };
                            let replacement = if delete {
                                format!("https://outside.test/{n}")
                            } else {
                                format!("Link external {n}")
                            };
                            assert_eq!(
                                fs::read_to_string(&path).unwrap(),
                                before.replace(old, &replacement)
                            );
                            check(&r, &config, &apps);
                            config = parse(&fs::read_to_string(&path).unwrap());
                            r = restart();
                        } else {
                            assert_eq!(
                                message,
                                if delete {
                                    "Quicklink deleted"
                                } else {
                                    "Quicklink saved"
                                }
                            );
                            if app {
                                assert_eq!(fs::read_to_string(&path).unwrap(), before);
                                if delete {
                                    apps.remove(&index);
                                } else {
                                    apps.insert(index, link);
                                }
                            } else if delete {
                                config.remove(index);
                            } else {
                                config[index] = link;
                            }
                        }
                    }
                }
                if last > 0 {
                    let bytes = fs::read(r.host(ID).data_dir().join("links.json")).unwrap();
                    let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(
                        saved["links"],
                        serde_json::to_value(&apps).unwrap(),
                        "app disk state"
                    );
                    assert_eq!(saved["last_id"], last);
                }
                let text = fs::read_to_string(&path).unwrap();
                assert!(
                    text.starts_with(HEADER) && text.contains(FOOTER) && text.ends_with(&extra),
                    "unrelated bytes: {text}"
                );
                for i in 0..notes {
                    assert_eq!(
                        text.matches(&format!("# note {i}\n")).count(),
                        1,
                        "comments: {text}"
                    );
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    assert_eq!(
                        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                        0o640
                    );
                }
                assert_eq!(
                    serde_json::to_value(parse(&text)).unwrap(),
                    serde_json::to_value(&config).unwrap(),
                    "disk state"
                );
                check(&r, &config, &apps);
            }
            check(&restart(), &config, &apps);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
#[tear_pbt::test]
fn preserve_crlf() {
    property(
        (
            gens::constant_from([true, false]),
            gens::constant_from(["", "\r\n"]),
        ),
        |cx, (inline, ending)| {
            cx.collect(if inline { "inline" } else { "tables" });
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let strings = "literal = '''one\r\ntwo'''\r\nbasic = \"\"\"three\r\nfour\"\"\"";
            let original = fixture(inline, 1, "=").replace('\n', "\r\n") + strings + ending;
            fs::write(&path, &original).unwrap();
            let service = Arc::new(Inline::at(dir.path().into()));
            let r = service.start(parse(&original), Some(path.clone()));
            run(&r, &catalog(&r)["config:0"], "Delete")
                .unwrap()
                .submit(&r.host(ID));
            let updated = fs::read_to_string(path).unwrap();
            assert!(parse(&updated).is_empty(), "delete persisted");
            assert!(
                updated.starts_with(&HEADER.replace('\n', "\r\n")),
                "unrelated header"
            );
            assert!(updated.contains(strings), "multiline strings preserved");
            assert_eq!(
                updated.ends_with('\n'),
                original.ends_with('\n'),
                "terminal newline"
            );
            assert!(
                !updated.replace("\r\n", "").contains(['\r', '\n']),
                "only CRLF"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
}
