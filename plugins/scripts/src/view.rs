use super::{header::Kind, *};
use launcher_core::{Detail, Field, FieldKind, Form, Screen, Section, View};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

struct Inputs {
    script: Arc<Script>,
    manual: Manual,
    form: Form,
}

pub fn open(script: Arc<Script>, manual: Manual, host: &Host) -> Outcome {
    if !manual.header_current(&script, host) {
        return Outcome::Done(vec![Effect::Hud(CHANGED.into())]);
    }
    let h = &script.header;
    if h.args.is_empty() && !h.confirm {
        return launch(script, manual, vec![], host);
    }
    let fields = h
        .args
        .iter()
        .enumerate()
        .map(|(i, arg)| {
            let id = ["argument1", "argument2", "argument3"][i];
            let mut value = String::new();
            let kind = match arg.kind {
                Kind::Text => FieldKind::Text,
                Kind::Password => FieldKind::Password,
                Kind::Dropdown => {
                    let mut choices = vec![];
                    if arg.optional {
                        choices.push((String::new(), "None".into()))
                    } else {
                        value = arg.data[0].value.clone()
                    }
                    choices.extend(
                        arg.data
                            .iter()
                            .map(|row| (row.value.clone(), row.title.clone())),
                    );
                    FieldKind::Dropdown(choices)
                }
            };
            let mut label = if arg.placeholder.is_empty() {
                format!("Argument {}", i + 1)
            } else {
                arg.placeholder.clone()
            };
            if arg.optional {
                label.push_str(" (optional)")
            }
            Field {
                id,
                label,
                value,
                placeholder: arg.placeholder.clone(),
                kind,
                error: None,
            }
        })
        .collect();
    Outcome::Push(Box::new(Inputs {
        script,
        manual,
        form: Form {
            fields,
            submit_title: "Run".into(),
        },
    }))
}

fn encode(s: &str) -> String {
    const COMPONENT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(s, COMPONENT).to_string()
}

impl View for Inputs {
    fn title(&self) -> &str {
        &self.script.header.title
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Form(self.form.clone())
    }
    fn set_field(&mut self, id: &str, value: String) {
        if let Some(f) = self.form.fields.iter_mut().find(|f| f.id == id) {
            f.value = value;
            f.error = None
        }
    }
    fn submit(&mut self, host: &Host) -> Outcome {
        if !self.manual.header_current(&self.script, host) {
            return Outcome::Done(vec![Effect::Hud(CHANGED.into())]);
        }
        let mut args = vec![];
        for (f, a) in self.form.fields.iter_mut().zip(&self.script.header.args) {
            f.error = if !a.optional && f.value.is_empty() {
                Some("Required".into())
            } else if let FieldKind::Dropdown(options) = &f.kind
                && !options.iter().any(|(v, _)| v == &f.value)
            {
                Some("Choose an option".into())
            } else {
                None
            };
            args.push(if a.percent_encoded {
                encode(&f.value)
            } else {
                f.value.clone()
            });
        }
        if self.form.fields.iter().any(|f| f.error.is_some()) {
            return Outcome::Done(vec![]);
        }
        launch(self.script.clone(), self.manual.clone(), args, host)
    }
}

enum Update {
    Finished(Vec<(String, String)>),
    List(Vec<Item>),
    Error(String),
}

fn launch(script: Arc<Script>, manual: Manual, args: Vec<String>, host: &Host) -> Outcome {
    let mode = script.header.mode;
    let notify = host.clone();
    if !matches!(mode, Mode::Full | Mode::List) {
        host.spawn(move || {
            let mut stdout = vec![];
            let status = manual.run(&notify, &script, &args, &mut |stderr, bytes| {
                if !stderr {
                    stdout.extend_from_slice(bytes)
                }
            });
            let text = failure(&status).unwrap_or_else(|| {
                String::from_utf8_lossy(&stdout)
                    .lines()
                    .rev()
                    .map(str::trim)
                    .find(|s| !s.is_empty())
                    .unwrap_or("")
                    .to_owned()
            });
            let effect = match status {
                Ok(0) if text.is_empty() => return,
                Ok(0) => Effect::SensitiveHud {
                    text,
                    masked: "Script finished".into(),
                },
                Ok(code) => Effect::SensitiveHud {
                    text,
                    masked: format!("Script failed ({code})"),
                },
                Err(_) => Effect::Hud(text),
            };
            notify.emit(vec![effect]);
        });
        return Outcome::Done(vec![Effect::Close]);
    }
    let title = script.header.title.clone();
    let (tx, rx) = mpsc::channel();
    let stream = Arc::<Mutex<Tail>>::default();
    let writer = stream.clone();
    host.spawn(move || {
        let start = Instant::now();
        let mut last_wake: Option<Instant> = None;
        let mut stdout = vec![];
        let mut errors = vec![];
        let status = manual.run(&notify, &script, &args, &mut |stderr, bytes| {
            if mode == Mode::Full {
                writer.lock().unwrap().append(bytes);
                if last_wake.is_none_or(|at| at.elapsed() >= WAKE_INTERVAL) {
                    notify.wake();
                    last_wake = Some(Instant::now());
                }
            } else if stderr {
                errors.extend_from_slice(bytes)
            } else {
                stdout.extend_from_slice(bytes)
            }
        });
        let duration = start.elapsed();
        if let Err(e) = &status
            && (e == CHANGED || e.starts_with("Working directory not found: "))
        {
            notify.emit(vec![Effect::Hud(e.clone())]);
        }
        if mode == Mode::List {
            let stdout = String::from_utf8_lossy(&stdout);
            let result = match failure(&status) {
                Some(e) => Err(e),
                None => list(script.dir(), &stdout),
            };
            let update = match result {
                Ok(items) => Update::List(items),
                Err(e) => Update::Error(format!(
                    "{e}\n\n{stdout}\n{}",
                    String::from_utf8_lossy(&errors)
                )),
            };
            let _ = tx.send(update);
        } else if status.is_err()
            && let Some(error) = failure(&status)
        {
            writer
                .lock()
                .unwrap()
                .append(format!("\n{error}").as_bytes());
        }
        let _ = tx.send(Update::Finished(vec![
            (
                "Exit code".into(),
                status.map(|c| c.to_string()).unwrap_or_else(|e| e),
            ),
            ("Duration".into(), format!("{} ms", duration.as_millis())),
        ]));
        // Ensure a final redraw even if the last burst was too short to trigger one.
        if let Some(last_wake) = last_wake {
            std::thread::sleep(WAKE_INTERVAL.saturating_sub(last_wake.elapsed()));
        }
        notify.wake();
    });
    Outcome::Push(Box::new(Output {
        title,
        rx,
        stream,
        markdown: String::new(),
        metadata: vec![("Status".into(), "Running…".into())],
        items: None,
        sections: vec![],
        query: String::new(),
    }))
}

const WAKE_INTERVAL: Duration = Duration::from_millis(50);
const MAX_BYTES: usize = 256 * 1024;

// One bounded buffer shared with the producer, including while the view is hidden.
#[derive(Default)]
struct Tail {
    bytes: std::collections::VecDeque<u8>,
    truncated: bool,
    dirty: bool,
}
impl Tail {
    fn append(&mut self, bytes: &[u8]) {
        let excess = (self.bytes.len() + bytes.len()).saturating_sub(MAX_BYTES);
        self.truncated |= excess > 0;
        self.bytes.drain(..excess.min(self.bytes.len()));
        self.bytes
            .extend(&bytes[bytes.len().saturating_sub(MAX_BYTES)..]);
        self.dirty = true;
    }
    fn snapshot(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.dirty) {
            return None;
        }
        let mut text = String::new();
        if self.truncated {
            text.push_str("…truncated\n")
        }
        text.push_str(&String::from_utf8_lossy(self.bytes.make_contiguous()));
        Some(text)
    }
}
struct Output {
    title: String,
    rx: mpsc::Receiver<Update>,
    stream: Arc<Mutex<Tail>>,
    markdown: String,
    metadata: Vec<(String, String)>,
    items: Option<Vec<Item>>,
    sections: Vec<Section>,
    query: String,
}
impl Output {
    fn filter(&mut self) {
        if let Some(items) = &self.items {
            let items = items
                .iter()
                .filter(|item| {
                    item.title.to_lowercase().contains(&self.query)
                        || item
                            .subtitle
                            .as_ref()
                            .is_some_and(|s| s.to_lowercase().contains(&self.query))
                })
                .cloned()
                .collect();
            self.sections = vec![Section { title: None, items }];
        }
    }
}
impl View for Output {
    fn title(&self) -> &str {
        &self.title
    }
    fn set_query(&mut self, q: &str) {
        self.query = q.to_lowercase();
        self.filter()
    }
    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(update) = self.rx.try_recv() {
            changed = true;
            match update {
                Update::Finished(meta) => self.metadata = meta,
                Update::Error(e) => self.markdown = e,
                Update::List(items) => {
                    self.items = Some(items);
                    self.filter()
                }
            }
        }
        if let Some(text) = self.stream.lock().unwrap().snapshot() {
            self.markdown = text;
            changed = true;
        }
        changed
    }
    fn screen(&self) -> Screen<'_> {
        if self.items.is_some() {
            Screen::List {
                sections: &self.sections,
            }
        } else {
            Screen::Detail(Detail {
                markdown: self.markdown.clone(),
                image: None,
                metadata: self.metadata.clone(),
            })
        }
    }
}

#[derive(Deserialize)]
struct Rows {
    items: Vec<Row>,
}
#[derive(Deserialize)]
struct Row {
    title: String,
    subtitle: Option<String>,
    icon: Option<String>,
    actions: Vec<RowAction>,
}
#[derive(Deserialize)]
struct RowAction {
    title: String,
    #[serde(flatten)]
    effect: RowEffect,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RowEffect {
    OpenUrl(String),
    OpenPath(PathBuf),
    Copy(String),
    Paste(String),
}
impl RowAction {
    fn action(self) -> Action {
        let effect = match self.effect {
            RowEffect::OpenUrl(url) => Effect::OpenUrl(url),
            RowEffect::OpenPath(path) => Effect::Open(path),
            RowEffect::Copy(s) => Effect::Copy(Clip::text(s)),
            RowEffect::Paste(s) => Effect::Paste(Clip::text(s)),
        };
        Action::new(self.title, effect)
    }
}
fn list(dir: &Path, text: &str) -> Result<Vec<Item>, String> {
    let rows: Rows = serde_json::from_str(text).map_err(|e| format!("Invalid list JSON: {e}"))?;
    rows.items
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let mut actions = row.actions.into_iter().map(RowAction::action);
            let primary = actions
                .next()
                .ok_or_else(|| format!("Missing action for {}", row.title))?;
            let mut item = Item::new(format!("row/{i}"), row.title, primary)
                .icon(icon(dir, row.icon.as_deref()));
            item.subtitle = row.subtitle;
            Ok(actions.fold(item, Item::action))
        })
        .collect()
}
