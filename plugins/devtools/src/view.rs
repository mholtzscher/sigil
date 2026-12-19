use super::Operation;
use sigil_core::{
    Action, Clip, Detail, Effect, Host, Icon, Item, ItemKey, Outcome, Payload, Run, Screen,
    Section, Shortcut, View,
};
use std::sync::mpsc::{self, Receiver};

#[cfg(test)]
mod props;

const INPUT_LIMIT: usize = 64 * 1024;
const PREVIEW_LIMIT: usize = 4096;
const READ: &str = "clipboard";

pub(super) fn open(op: Operation) -> Box<dyn View> {
    let mut view = Tool {
        op,
        pending: None,
        section: Section {
            title: None,
            items: vec![],
        },
        previews: vec![],
    };
    view.set_query("");
    Box::new(view)
}

struct Tool {
    op: Operation,
    pending: Option<Receiver<Option<String>>>,
    section: Section,
    previews: Vec<Preview>,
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
    fn preview(&self, key: &ItemKey) -> Option<&Preview> {
        let index = self
            .section
            .items
            .iter()
            .position(|item| item.key == *key)?;
        self.previews.get(index)
    }

    fn show(&mut self, input: Option<&str>, clipboard: bool) {
        self.section.items.clear();
        self.previews.clear();
        self.section.title = (clipboard && input != Some("")).then(|| "Clipboard".into());
        let output = match input {
            None => Err("Copy plain text, then choose Use Clipboard again.".into()),
            Some("") => Ok(vec![]),
            Some(text) if text.len() > INPUT_LIMIT => {
                Err("Shorten the input to 64 KiB or less.".into())
            }
            Some(text) => self.op.run(text),
        };
        match output {
            Ok(rows) => {
                for row in rows {
                    let preview = row.preview.as_deref().unwrap_or(&row.value);
                    self.previews.push(Preview {
                        text: bounded(preview, PREVIEW_LIMIT),
                        language: row.language,
                    });
                    let clip = Clip::text(row.value);
                    self.section.items.push(
                        Item::new(
                            fresh_key(),
                            bounded(&row.label, 128),
                            Action::new("Copy", Effect::Copy(clip.clone())),
                        )
                        .icon(Icon::Symbol("terminal"))
                        .sensitive("Result")
                        .action(
                            Action::new("Paste", Effect::Paste(clip))
                                .shortcut(Shortcut("cmd+enter")),
                        ),
                    );
                }
            }
            Err(message) => {
                self.previews.push(Preview {
                    text: bounded(&message, PREVIEW_LIMIT),
                    language: None,
                });
                self.section.items.push(
                    Item::new(
                        fresh_key(),
                        bounded(&message, 128),
                        Action::new("Go Back", Effect::Pop),
                    )
                    .icon(Icon::Symbol("warning"))
                    .sensitive("Input error"),
                );
            }
        }
        if clipboard {
            self.section.items.push(
                Item::new(
                    fresh_key(),
                    "Use Clipboard",
                    Action::new("Use Clipboard", Payload(READ.into())),
                )
                .icon(Icon::Symbol("clipboard"))
                .subtitle("Read text, including multiple lines"),
            );
        }
    }
}

impl View for Tool {
    fn title(&self) -> &str {
        self.op.title()
    }
    fn placeholder(&self) -> &str {
        "Type input or use the clipboard…"
    }

    fn set_query(&mut self, query: &str) {
        // Dropping the receiver invalidates replies even after typing then clearing.
        self.pending = None;
        self.show(Some(query), query.is_empty());
    }

    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: std::slice::from_ref(&self.section),
        }
    }

    fn detail_language(&self, key: &ItemKey) -> Option<&'static str> {
        self.preview(key)?.language
    }

    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        Some(Detail {
            markdown: self.preview(key)?.text.clone(),
            image: None,
            metadata: vec![],
        })
    }

    fn perform(&mut self, payload: Payload, host: &Host) -> Outcome {
        if &*payload.0 == READ
            && self.section.items.last().is_some_and(
                |i| matches!(&i.actions.primary().run, Run::Plugin(p) if p == &payload),
            )
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            let wake = host.clone();
            host.read_clipboard_text(move |text| {
                if tx.send(text).is_ok() {
                    wake.wake();
                }
            });
        }
        Outcome::Done(vec![])
    }

    fn poll(&mut self) -> bool {
        let Some(reply) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return false;
        };
        self.pending = None;
        self.show(reply.as_deref().filter(|text| !text.is_empty()), true);
        true
    }
}
