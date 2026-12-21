use super::{Entry, Inner, Job, Snapshot, mask::Facts};
use sigil_core::*;
use std::{path::Path, sync::Arc};

pub(crate) const VIEW_LIMIT: usize = 200;

struct History {
    inner: Arc<Inner>,
    entries: Snapshot,
    load: Latest<(String, Option<String>)>,
    selected: Option<String>,
    cached: Option<(String, String)>,
    query: String,
    sections: Vec<Section>,
}
pub(super) fn history(inner: Arc<Inner>, host: Host) -> Box<dyn View> {
    let mut view = History {
        inner,
        entries: Arc::default(),
        load: host.latest(),
        selected: None,
        cached: None,
        query: String::new(),
        sections: vec![],
    };
    view.poll();
    Box::new(view)
}
fn age(seconds: i64) -> String {
    match seconds {
        ..=59 => "Just now".into(),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}
pub(super) fn bytes(n: u64) -> String {
    match n {
        1 => "1 byte".into(),
        0..=999 => format!("{n} bytes"),
        1_000..=999_999 => format!("{:.1} KB", n as f64 / 1_000.0),
        _ => format!("{:.1} MB", n as f64 / 1_000_000.0),
    }
}
fn file_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "mobileprovision" | "provisionprofile" => "Provisioning profile",
            "png" => "PNG",
            "jpg" | "jpeg" => "JPEG",
            "gif" => "GIF",
            "pdf" => "PDF",
            "txt" => "Plain text",
            "md" => "Markdown",
            "json" => "JSON",
            "zip" => "ZIP",
            _ => return None,
        },
    )
}
pub(super) const PREVIEW_LIMIT: usize = 8 * 1024;

fn text_preview(text: &str) -> String {
    if text.len() > PREVIEW_LIMIT {
        format!("{}…", &text[..text.floor_char_boundary(PREVIEW_LIMIT)])
    } else {
        text.to_owned()
    }
}

fn file_preview(c: &Clip) -> String {
    let mut out = String::new();
    let mut append = |field: &str| {
        let remaining = PREVIEW_LIMIT - out.len();
        if field.len() > remaining {
            out.push_str(&field[..field.floor_char_boundary(remaining)]);
            out.push('…');
            return false;
        }
        out.push_str(field);
        true
    };
    for (i, path) in c.files.iter().enumerate() {
        if (i > 0 && !append("\n")) || !append(&path.to_string_lossy()) {
            break;
        }
    }
    out
}

impl Entry {
    fn private(&self) -> bool {
        self.id.starts_with('i')
    }
    fn image(&self, thumbnail: bool) -> Option<ImageSrc> {
        if let Some(path) = &self.path {
            return Some(ImageSrc::File(path.clone()));
        }
        // First eight bytes of the decoded-pixel SHA-256, in big-endian order.
        let id = u64::from_str_radix(self.hash.get(..16)?, 16).ok()?;
        if thumbnail {
            // A distinct cache key even for images already smaller than 96 px.
            Some(ImageSrc::Bytes {
                id: !id,
                data: self.thumbnail.clone()?,
            })
        } else {
            Some(ImageSrc::Bytes {
                id,
                data: self.clip.image_png.clone()?,
            })
        }
    }
    fn matches(&self, q: &str) -> bool {
        q.is_empty() || (self.kind == "image" && "image".contains(q)) || self.search.contains(q)
    }
    fn item(&self, now: i64) -> Item {
        let c = &self.clip;
        let title = if self.dimensions.is_some() {
            "Image".into()
        } else if let Some(path) = self.mask.path(c) {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        } else if self.kind == "files" {
            c.files
                .iter()
                .map(|p| p.file_name().unwrap_or(p.as_os_str()).to_string_lossy())
                .collect::<Vec<_>>()
                .join(", ")
        } else if self.kind == "url" {
            c.url.clone().unwrap_or_default()
        } else {
            c.text
                .as_deref()
                .unwrap_or_default()
                .trim_start()
                .chars()
                .take_while(|c| *c != '\n')
                .take(80)
                .collect::<String>()
                .trim_end()
                .to_owned()
        };
        let payload = |verb: &str| Payload(format!("{verb}:{}", self.id).into());
        let age = age(now.saturating_sub(self.used));
        let mut item = Item::new(
            self.id.clone(),
            title,
            Action::new("Paste", payload("paste")),
        )
        .action(Action::new("Copy", payload("copy")).shortcut(Shortcut("cmd+enter")))
        .action(Action::new("Delete", payload("delete")).shortcut(Shortcut("ctrl+x")))
        .action(
            Action::new("Delete All History", Payload("delete-all".into()))
                .shortcut(Shortcut("ctrl+shift+x")),
        )
        .sensitive(self.mask.label)
        .subtitle(&age)
        .icon(
            self.image(true)
                .map(Icon::Image)
                .unwrap_or(Icon::Symbol(self.mask.symbol)),
        );
        item.masked_row = Some(MaskedRow {
            source: c.source_app.clone(),
            summary: self.mask.measure.to_string(),
            symbol: self.mask.symbol,
        });
        if self.private() {
            item = item.accessory(Accessory::Tag("Incognito".into()))
        }
        item
    }
    fn detail(&self, now: i64, loaded: Option<&str>) -> Detail {
        let c = &self.clip;
        let markdown = match self.kind {
            "files" => file_preview(c),
            "url" => text_preview(c.url.as_deref().unwrap_or_default()),
            "text" => match loaded {
                Some(text) => text.to_owned(),
                None if self.needs_detail() => {
                    format!("{}…", c.text.as_deref().unwrap_or_default())
                }
                None => text_preview(c.text.as_deref().unwrap_or_default()),
            },
            _ => String::new(),
        };
        let copied = age(now.saturating_sub(self.created));
        let used = age(now.saturating_sub(self.used));
        let show_used = self.used > self.created && used != copied;
        let mut metadata = vec![
            (
                "Source".into(),
                c.source_app.clone().unwrap_or_else(|| "Unknown".into()),
            ),
            ("Copied".into(), copied),
        ];
        if show_used {
            metadata.push(("Last used".into(), used));
        }
        match self.mask.facts {
            Facts::Image => {
                metadata.push(("Dimensions".into(), self.mask.measure.to_string()));
                metadata.push(("Format".into(), "PNG".into()));
                metadata.push(("Size".into(), bytes(self.image_size)));
            }
            Facts::Files | Facts::Path(_) => {
                if let Some(kind) = self.mask.path(c).and_then(file_type) {
                    metadata.push(("File type".into(), kind.into()));
                }
            }
            Facts::Text { characters, lines } => {
                metadata.push(("Characters".into(), characters.to_string()));
                if lines > 1 {
                    metadata.push(("Lines".into(), lines.to_string()));
                }
            }
            Facts::Code { language, lines } => {
                if let Some(language) = language {
                    metadata.push(("Language".into(), language.into()));
                }
                metadata.push(("Lines".into(), lines.to_string()));
            }
        }
        Detail {
            markdown,
            image: self.image(false),
            metadata,
        }
    }
}
impl History {
    fn rebuild(&mut self) {
        let now = (self.inner.now)();
        self.sections.clear();
        // Store snapshots already put incognito entries first.
        let mut private = Vec::new();
        let mut saved = Vec::new();
        for entry in self
            .entries
            .iter()
            .filter(|e| e.matches(&self.query))
            .take(VIEW_LIMIT)
        {
            if entry.private() {
                private.push(entry.item(now));
            } else {
                saved.push(entry.item(now));
            }
        }
        if !private.is_empty() {
            self.sections.push(Section {
                title: Some("Incognito".into()),
                items: private,
            });
        }
        self.sections.push(Section {
            title: Some("History".into()),
            items: saved,
        });
    }
}
impl View for History {
    fn title(&self) -> &str {
        "Clipboard History"
    }
    fn placeholder(&self) -> &str {
        "Search clipboard…"
    }
    fn set_query(&mut self, q: &str) {
        self.query = q.to_lowercase();
        self.rebuild()
    }
    fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some((id, Some(text))) = self.load.take() {
            self.cached = Some((id, text));
            changed = true;
        }
        let snapshot = self.inner.snapshot().clone();
        if Arc::ptr_eq(&snapshot, &self.entries) {
            return changed;
        }
        self.entries = snapshot;
        self.rebuild();
        true
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: &self.sections,
        }
    }
    fn selected(&mut self, key: Option<&ItemKey>) {
        let id = key
            .and_then(|key| {
                self.entries
                    .iter()
                    .find(|e| e.id == key.as_str() && e.needs_detail())
            })
            .map(|e| &e.id);
        if id == self.selected.as_ref() {
            return;
        }
        self.selected = id.cloned();
        self.load.cancel();
        let Some(id) = id else { return };
        if self.cached.as_ref().is_some_and(|(cached, _)| cached == id) {
            return;
        }
        let id = id.clone();
        let inner = self.inner.clone();
        self.load.request(move || {
            let text = inner
                .store
                .lock()
                .ok()
                .and_then(|store| store.as_ref()?.detail_text(&id))
                .map(|text| text_preview(&text));
            (id, text)
        });
    }
    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        let entry = self.entries.iter().find(|e| e.id == key.as_str())?;
        let loaded = self
            .cached
            .as_ref()
            .filter(|(id, _)| *id == entry.id)
            .map(|(_, text)| text.as_str());
        Some(entry.detail((self.inner.now)(), loaded))
    }
    fn private_metadata(&self, key: &ItemKey) -> Vec<(String, String)> {
        self.entries
            .iter()
            .find(|e| e.id == key.as_str())
            .and_then(|e| e.mask.path(&e.clip))
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| {
                (
                    "Parent folder".into(),
                    p.file_name()
                        .unwrap_or(p.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                )
            })
            .into_iter()
            .collect()
    }
    fn perform(&mut self, p: Payload, host: &Host) -> Outcome {
        if p.0.as_ref() == "delete-all" {
            self.inner.submit(host, Job::Clear);
            return Outcome::Done(vec![]);
        }
        let invalid = || Outcome::Done(vec![Effect::Hud("Clipboard entry unavailable".into())]);
        let Some((verb, id)) = p.0.split_once(':') else {
            return invalid();
        };
        let snapshot = self.inner.snapshot().clone();
        let Some(entry) = snapshot.iter().find(|e| e.id == id) else {
            return invalid();
        };
        match verb {
            "paste" | "copy" => {
                let effect = if verb == "paste" {
                    Effect::Paste
                } else {
                    Effect::Copy
                };
                let bump = Job::Bump(id.into(), (self.inner.now)());
                if entry.path.is_some() || entry.deferred {
                    let entry = entry.clone();
                    let inner = self.inner.clone();
                    let worker = host.clone();
                    host.spawn(move || {
                        if inner.stopped.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        let result = inner.full_clip(&entry).and_then(|mut clip| {
                            if let Some(path) = &entry.path {
                                clip.image_png = Some(std::fs::read(path)?.into());
                            }
                            Ok(clip)
                        });
                        if inner.stopped.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        let Ok(clip) = result else {
                            worker.emit(vec![Effect::Hud("Clipboard entry unavailable".into())]);
                            return;
                        };
                        inner.submit(&worker, bump);
                        worker.emit(vec![effect(clip)]);
                    });
                    return Outcome::Done(vec![]);
                }
                self.inner.submit(host, bump);
                Outcome::Done(vec![effect((*entry.clip).clone())])
            }
            "delete" => {
                self.inner.submit(host, Job::Delete(id.into()));
                Outcome::Done(vec![])
            }
            _ => invalid(),
        }
    }
}
