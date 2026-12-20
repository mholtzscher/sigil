use super::Operation;
use sigil_core::{
    Action, Clip, Detail, Effect, Host, Icon, Item, ItemKey, Payload, Screen, Section, Shortcut,
    View,
};
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};

#[cfg(test)]
mod props;

const INPUT_LIMIT: usize = 64 * 1024;
const PREVIEW_LIMIT: usize = 4096;
pub(super) fn open(op: Operation, host: Host) -> Box<dyn View> {
    let (tx, rx) = mpsc::channel();
    let wake = host.clone();
    host.read_clipboard_text(move |text| {
        if tx.send(text).is_ok() {
            wake.wake();
        }
    });
    Box::new(Tool {
        op,
        pending: Some(rx),
        query: None,
        sections: vec![],
        previews: HashMap::new(),
    })
}

struct Tool {
    op: Operation,
    pending: Option<Receiver<Option<String>>>,
    query: Option<String>,
    sections: Vec<Section>,
    previews: HashMap<ItemKey, Preview>,
}

struct Preview {
    text: String,
    language: Option<&'static str>,
}

// Selection and streamer reveals are keyed by item, even across reopenings.
fn fresh_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn bounded(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.into();
    }
    format!("{}…", &text[..text.floor_char_boundary(limit)])
}

impl Tool {
    fn group(&mut self, title: Option<&str>) -> &mut Section {
        if self
            .sections
            .last()
            .is_none_or(|s| s.title.as_deref() != title)
        {
            self.sections.push(Section {
                title: title.map(str::to_owned),
                items: vec![],
            });
        }
        self.sections.last_mut().unwrap()
    }

    fn show(&mut self, input: &str) {
        self.sections.clear();
        self.previews.clear();
        let output = match input {
            "" => Ok(vec![]),
            text if text.len() > INPUT_LIMIT => Err("Shorten the input to 64 KiB or less.".into()),
            text => self.op.run(text),
        };
        match output {
            Ok(rows) => {
                for row in rows {
                    let preview = row.preview.as_deref().unwrap_or(&row.value);
                    let inline = row.language.is_none()
                        && !preview.is_empty()
                        && !preview.contains(['\r', '\n']);
                    // Keys come from input, so a decoded key can contain line breaks.
                    let key = row.key.as_deref().map(|key| key.replace(['\r', '\n'], " "));
                    let title = match (key, inline) {
                        (Some(key), true) => bounded(&format!("{key}: {preview}"), 128),
                        (Some(key), false) => bounded(&key, 128),
                        (None, true) => bounded(preview, 128),
                        (None, false) => row.label.to_owned(),
                    };
                    let detail = Preview {
                        text: bounded(preview, PREVIEW_LIMIT),
                        language: row.language,
                    };
                    let clip = Clip::text(row.value);
                    let mut item = Item::new(
                        fresh_key(),
                        title,
                        Action::new("Copy", Effect::Copy(clip.clone())),
                    )
                    .icon(Icon::Symbol("terminal"))
                    .action(
                        Action::new("Paste", Effect::Paste(clip)).shortcut(Shortcut("cmd+enter")),
                    );
                    if inline && row.key.is_none() {
                        item = item.subtitle(row.label);
                    }
                    self.previews.insert(item.key.clone(), detail);
                    self.group(row.section)
                        .items
                        .push(item.sensitive(row.label));
                }
            }
            Err(message) => {
                let action = Action::new("Edit Input", Payload("edit".into()));
                let item = Item::new(fresh_key(), bounded(&message, 128), action)
                    .icon(Icon::Symbol("warning"))
                    .sensitive("Input error");
                self.previews.insert(
                    item.key.clone(),
                    Preview {
                        text: bounded(&message, PREVIEW_LIMIT),
                        language: None,
                    },
                );
                self.group(None).items.push(item);
            }
        }
    }
}

impl View for Tool {
    fn title(&self) -> &str {
        self.op.title()
    }
    fn placeholder(&self) -> &str {
        "Type or paste input…"
    }
    fn multiline_query(&self) -> bool {
        true
    }
    fn take_query(&mut self) -> Option<String> {
        self.query.take()
    }
    fn set_query(&mut self, query: &str) {
        // Dropping the receiver invalidates replies even after typing then clearing.
        if !query.is_empty() {
            self.pending = None;
            self.query = None;
        }
        self.show(query);
    }

    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: &self.sections,
        }
    }

    fn detail_language(&self, key: &ItemKey) -> Option<&'static str> {
        self.previews.get(key)?.language
    }

    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        Some(Detail {
            markdown: self.previews.get(key)?.text.clone(),
            image: None,
            metadata: vec![],
        })
    }

    fn poll(&mut self) -> bool {
        let Some(reply) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return false;
        };
        self.pending = None;
        self.query = reply.filter(|text| {
            !text.is_empty() && text.len() <= INPUT_LIMIT && self.op.accepts_clipboard(text)
        });
        self.query.is_some()
    }
}
