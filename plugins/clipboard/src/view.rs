use super::store::message_source;
use super::{Entry, Inner, Job, Snapshot};
use sigil_core::*;
use std::{collections::HashMap, sync::Arc};

pub(crate) const VIEW_LIMIT: usize = 200;

struct History {
    inner: Arc<Inner>,
    entries: Snapshot,
    load: Latest<(String, Option<String>)>,
    selected: Option<String>,
    cached: Option<(String, String)>,
    query: String,
    sections: Vec<Section>,
    visible_images: HashMap<ItemKey, usize>,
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
        visible_images: HashMap::new(),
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
            let path = if thumbnail {
                self.thumbnail_path.as_ref().unwrap_or(path)
            } else {
                path
            };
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
    fn message_title(&self) -> Option<&'static str> {
        if !matches!(self.kind, "text" | "url") {
            return None;
        }
        message_source(&self.clip)?;
        Some(if self.armored {
            "Decrypt Message"
        } else {
            "Encrypt for GitHub User\u{2026}"
        })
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
        .action(Action::new("Copy", payload("copy")).shortcut(Shortcut("cmd+enter")));
        if let Some(title) = self.message_title() {
            item = item.action(Action::new(title, payload("message")).shortcut(Shortcut("cmd+e")));
        }
        let mut item = item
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
    fn detail_markdown(&self, loaded: Option<&str>) -> String {
        let c = &self.clip;
        // For images, file paths corroborated by c.files are not preview
        // content: the basename(s) appear as sensitive metadata below.
        // A path-like text with no matching c.files entry is left alone.
        let joined_files = (self.kind == "image" && !c.files.is_empty()).then(|| {
            c.files
                .iter()
                .map(|p| p.to_string_lossy())
                .collect::<Vec<_>>()
                .join("\n")
        });
        let matches_joined = |text: &str| {
            joined_files
                .as_deref()
                .is_some_and(|joined| text.trim_end_matches(&['\r', '\n'][..]) == joined)
        };
        // Truncated compact text may be a file-path prefix or genuine
        // prose sharing it; until the full text loads, show only the
        // URL-or-empty fallback rather than the uncertain prefix.
        let pending_truncated_text =
            loaded.is_none() && self.text_truncated && joined_files.is_some();
        let duplicate_text = pending_truncated_text
            || match loaded {
                Some(text) => matches_joined(text),
                None if !self.text_truncated => c.text.as_deref().is_some_and(matches_joined),
                None => false,
            };
        if duplicate_text {
            match c.url.as_deref() {
                Some(url) if !matches_joined(url) => preview(&Clip {
                    url: Some(url.to_owned()),
                    ..Default::default()
                }),
                _ => String::new(),
            }
        } else if loaded.is_none()
            && joined_files.is_some()
            && c.text.is_none()
            && c.url.as_deref().is_none_or(matches_joined)
        {
            // Files-only fallback would list full paths; suppress it for
            // images before preview() can cap it and leave an ellipsis.
            String::new()
        } else {
            match loaded {
                Some(text) => preview(&Clip {
                    text: Some(text.to_owned()),
                    ..Default::default()
                }),
                None if self.text_truncated => format!("{}…", preview(c)),
                None => preview(c),
            }
        }
    }
    fn detail(&self, loaded: Option<&str>) -> Detail {
        let c = &self.clip;
        let markdown = self.detail_markdown(loaded);
        let size = match self.kind {
            "image" => format!("{} bytes", self.image_size),
            "files" => format!("{} files", c.files.len()),
            _ => format!(
                "{} bytes",
                if c.text.is_some() {
                    self.text_len
                } else {
                    c.url.as_ref().map_or(0, String::len)
                }
            ),
        };
        let mut metadata = vec![
            Metadata::new(
                "Source",
                c.source_app.clone().unwrap_or_else(|| "Unknown".into()),
            ),
            Metadata::new("Type", self.kind),
            Metadata::new("Size", size),
        ];
        if self.kind == "image" {
            let names = c
                .files
                .iter()
                .filter_map(|p| p.file_name())
                .map(|name| name.to_string_lossy())
                .collect::<Vec<_>>();
            if !names.is_empty() {
                metadata.push(Metadata::new("Filename", names.join(", ")).sensitive());
            }
        }
        Detail {
            markdown,
            image: self.image(false),
            metadata,
        }
    }
}
pub(super) fn load_message_text(inner: &Inner, entry: &Entry) -> Option<String> {
    if inner.stopped.load(std::sync::atomic::Ordering::Acquire) {
        return None;
    }
    entry.message_title()?;
    if !inner.snapshot().iter().any(|e| e.id == entry.id) {
        return None;
    }
    let clip = if entry.private() {
        (*entry.clip).clone()
    } else {
        inner.full_clip(entry).ok()?
    };
    message_source(&clip).map(|text| text.to_owned())
}
impl History {
    fn rebuild(&mut self) {
        let now = (self.inner.now)();
        self.sections.clear();
        self.visible_images.clear();
        // Store snapshots already put incognito entries first.
        let mut private = Vec::new();
        let mut saved = Vec::new();
        for (index, entry) in self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.matches(&self.query))
            .take(VIEW_LIMIT)
        {
            let item = entry.item(now);
            if entry.private() {
                private.push(item);
            } else {
                if entry.path.is_some() {
                    self.visible_images.insert(item.key.clone(), index);
                }
                saved.push(item);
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
        let found = key.and_then(|key| {
            self.entries
                .iter()
                .find(|e| e.id == key.as_str() && e.text_truncated)
        });
        let id = found.map(|e| &e.id);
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
        // The worker compares the full text against this compact entry
        // (files/url provenance) and caches only the capped preview.
        let entry = found.unwrap().clone();
        let inner = self.inner.clone();
        self.load.request(move || {
            let text = inner
                .store
                .lock()
                .ok()
                .and_then(|store| store.as_ref()?.detail_text(&id))
                .map(|text| entry.detail_markdown(Some(&text)));
            (id, text)
        });
    }
    fn original_image(&self, key: &ItemKey) -> Option<&std::path::Path> {
        self.entries[*self.visible_images.get(key)?].path.as_deref()
    }
    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        let entry = self.entries.iter().find(|e| e.id == key.as_str())?;
        let loaded = self
            .cached
            .as_ref()
            .filter(|(id, _)| *id == entry.id)
            .map(|(_, text)| text.as_str());
        Some(entry.detail(loaded))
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
            "message" => {
                if entry.message_title().is_none() {
                    return invalid();
                }
                let entry = entry.clone();
                let inner = self.inner.clone();
                Outcome::Push(sigil_message::from_history(
                    host.clone(),
                    inner.message_key_source(),
                    move || load_message_text(&inner, &entry),
                ))
            }
            "delete" => {
                self.inner.submit(host, Job::Delete(id.into()));
                Outcome::Done(vec![])
            }
            _ => invalid(),
        }
    }
}
