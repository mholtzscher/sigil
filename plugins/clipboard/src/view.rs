use super::{Entry, Inner, Job, Snapshot};
use launcher_core::*;
use std::sync::Arc;

struct History {
    inner: Arc<Inner>,
    entries: Snapshot,
    query: String,
    sections: Vec<Section>,
}
pub(super) fn history(inner: Arc<Inner>) -> Box<dyn View> {
    let mut view = History {
        inner,
        entries: Arc::default(),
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
fn preview(c: &Clip) -> String {
    const LIMIT: usize = 8 * 1024;
    let mut out = String::new();
    let mut append = |field: &str| {
        let remaining = LIMIT - out.len();
        if field.len() > remaining {
            out.push_str(&field[..field.floor_char_boundary(remaining)]);
            out.push('…');
            return false;
        }
        out.push_str(field);
        true
    };
    if let Some(text) = c.text.as_deref().or(c.url.as_deref()) {
        append(text);
    } else {
        for (i, path) in c.files.iter().enumerate() {
            if (i > 0 && !append("\n")) || !append(&path.to_string_lossy()) {
                break;
            }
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
        let title = if let Some((w, h)) = self.dimensions {
            format!("Image ({w}x{h})")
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
        .sensitive(match self.kind {
            "image" => "Image",
            "files" => "Files",
            "url" => "Link",
            _ => "Text",
        })
        .subtitle(age(now.saturating_sub(self.used)))
        .icon(
            self.image(true)
                .map(Icon::Image)
                .unwrap_or(Icon::Symbol(match self.kind {
                    "url" => "link",
                    _ => "clipboard",
                })),
        );
        if self.private() {
            item = item.accessory(Accessory::Tag("Incognito".into()))
        }
        if let Some(source) = &c.source_app {
            item = item.accessory(Accessory::Text(source.clone()))
        }
        item
    }
    fn detail(&self, now: i64) -> Detail {
        let c = &self.clip;
        let markdown = preview(c);
        let size = match self.kind {
            "image" => format!("{} bytes", self.image_size),
            "files" => format!("{} files", c.files.len()),
            _ => format!(
                "{} bytes",
                c.text.as_ref().or(c.url.as_ref()).map_or(0, String::len)
            ),
        };
        Detail {
            markdown,
            image: self.image(false),
            metadata: vec![
                (
                    "Source".into(),
                    c.source_app.clone().unwrap_or_else(|| "Unknown".into()),
                ),
                ("Copied".into(), age(now.saturating_sub(self.created))),
                ("Last used".into(), age(now.saturating_sub(self.used))),
                ("Type".into(), self.kind.into()),
                ("Size".into(), size),
            ],
        }
    }
}
impl History {
    fn rebuild(&mut self) {
        let now = (self.inner.now)();
        self.sections.clear();
        for (private, title) in [(true, "Incognito"), (false, "History")] {
            let items: Vec<_> = self
                .entries
                .iter()
                .filter(|e| e.private() == private && e.matches(&self.query))
                .map(|e| e.item(now))
                .collect();
            if !private || !items.is_empty() {
                self.sections.push(Section {
                    title: Some(title.into()),
                    items,
                })
            }
        }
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
        let snapshot = self.inner.snapshot().clone();
        if Arc::ptr_eq(&snapshot, &self.entries) {
            return false;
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
    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        self.entries
            .iter()
            .find(|e| e.id == key.as_str())
            .map(|e| e.detail((self.inner.now)()))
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
                if let Some(path) = entry.path.clone() {
                    let clip = entry.clip.clone();
                    let inner = self.inner.clone();
                    let worker = host.clone();
                    host.spawn(move || {
                        if inner.stopped.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        let result = std::fs::read(path);
                        if inner.stopped.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        let Ok(bytes) = result else {
                            worker.emit(vec![Effect::Hud("Clipboard image unavailable".into())]);
                            return;
                        };
                        let mut clip = (*clip).clone();
                        clip.image_png = Some(bytes.into());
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
