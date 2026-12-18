//! Configured and locally managed quicklinks.
use launcher_core::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    sync::{Arc, Mutex},
};
use url::Url;

/// Read-only links from `[plugins.quicklinks]`, in configuration order.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub links: Vec<LinkSpec>,
}

/// A named URL or `{query}` template with an optional keyword and emoji icon.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LinkSpec {
    pub name: String,
    pub url: String,
    pub keyword: Option<String>,
    pub icon: Option<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Saved {
    last_id: u64,
    links: BTreeMap<u64, LinkSpec>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LinkId {
    Config(usize),
    App(u64),
}

struct Catalog {
    config: Vec<LinkSpec>,
    saved: Saved,
    read_error: bool,
}

impl Catalog {
    fn links(&self) -> impl Iterator<Item = (LinkId, &LinkSpec)> {
        self.config
            .iter()
            .enumerate()
            .map(|(i, l)| (LinkId::Config(i), l))
            .chain(self.saved.links.iter().map(|(&id, l)| (LinkId::App(id), l)))
    }

    fn publish(&self, host: &Host) {
        host.publish(
            self.links()
                .map(|(id, l)| l.item(id, l.url.clone()))
                .collect(),
        );
    }

    // This small local file is written synchronously on explicit save/delete so
    // a failed commit leaves both the catalog and the editor intact.
    fn commit(&mut self, host: &Host, next: Saved) -> io::Result<()> {
        if self.read_error {
            return Err(io::Error::other(
                "Could not load links.json; refusing to overwrite it",
            ));
        }
        write_atomic(
            &host.data_dir().join("links.json"),
            &serde_json::to_vec_pretty(&next)?,
        )?;
        self.saved = next;
        self.publish(host);
        Ok(())
    }
}

fn substitute(template: &str, text: &str) -> String {
    const ENCODE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    template.replace("{query}", &utf8_percent_encode(text, ENCODE).to_string())
}

impl LinkSpec {
    fn item(&self, id: LinkId, url: String) -> Item {
        let key = match id {
            LinkId::Config(i) => format!("config:{i}"),
            LinkId::App(i) => format!("app:{i}"),
        };
        let open = if url.contains("{query}") {
            Action::new("Open", Payload(format!("query:{key}").into()))
        } else {
            Action::new("Open", Effect::OpenUrl(url.clone()))
        };
        let mut item = Item::new(key, &self.name, open)
            .icon(
                self.icon
                    .as_deref()
                    .map_or(Icon::Symbol("link"), |s| Icon::Emoji(s.into())),
            )
            .subtitle(&url)
            .action(
                Action::new("Copy URL", Effect::Copy(Clip::text(url)))
                    .shortcut(Shortcut("cmd+shift+c")),
            );
        if let Some(k) = &self.keyword {
            item = item.keyword(k);
        }
        match id {
            LinkId::Config(_) => item.accessory(Accessory::Tag("Config".into())),
            LinkId::App(i) => item
                .action(
                    Action::new("Edit", Payload(format!("edit:{i}").into()))
                        .shortcut(Shortcut("cmd+e")),
                )
                .action(
                    Action::new("Delete", Payload(format!("delete:{i}").into()))
                        .shortcut(Shortcut("ctrl+x")),
                ),
        }
    }
}

/// Launcher plugin combining configured links with editable local links.
pub struct Quicklinks {
    catalog: Arc<Mutex<Catalog>>,
}

impl Quicklinks {
    /// Prepare configured links. The plugin loads local links when it starts.
    pub fn new(settings: Settings) -> Self {
        Self {
            catalog: Arc::new(Mutex::new(Catalog {
                config: settings.links,
                saved: Saved::default(),
                read_error: false,
            })),
        }
    }

    fn editor(&self, id: Option<u64>, link: Option<&LinkSpec>) -> Box<dyn View> {
        Box::new(Editor {
            catalog: self.catalog.clone(),
            id,
            fields: [
                Field::text("name", "Name").value(link.map_or("", |l| &l.name)),
                Field::text("url", "URL")
                    .placeholder("https://example.com/search?q={query}")
                    .value(link.map_or("", |l| &l.url)),
                Field::text("keyword", "Keyword (optional)")
                    .value(link.and_then(|l| l.keyword.as_deref()).unwrap_or_default()),
            ],
        })
    }
}

fn hud(message: impl Into<String>) -> Outcome {
    Outcome::Done(vec![Effect::Hud(message.into())])
}

impl Plugin for Quicklinks {
    fn manifest(&self) -> Manifest {
        Manifest::new("quicklinks", "Quicklinks")
            .command(Command::view("create", "Create Quicklink"))
    }
    fn start(&self, host: Host) {
        let mut catalog = self.catalog.lock().unwrap();
        let result = fs::read(host.data_dir().join("links.json"))
            .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?));
        match result {
            Ok(saved) => catalog.saved = saved,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                catalog.read_error = true;
                host.emit(vec![Effect::Hud(format!("Cannot load quicklinks: {e}"))]);
            }
        }
        catalog.publish(&host);
    }
    fn open(&self, cmd: &CommandId, _host: Host) -> Option<Box<dyn View>> {
        (cmd.0 == "create").then(|| self.editor(None, None))
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        if q.split_keyword().is_none() {
            return vec![];
        }
        self.catalog
            .lock()
            .unwrap()
            .links()
            .filter_map(|(id, l)| {
                if !l.url.contains("{query}") {
                    return None;
                }
                let prefix = l.keyword.as_deref().unwrap_or(&l.name);
                let (head, tail) = q.as_str().split_at_checked(prefix.len())?;
                if !head.eq_ignore_ascii_case(prefix) || !tail.starts_with(char::is_whitespace) {
                    return None;
                }
                Some(l.item(id, substitute(&l.url, tail.trim_start())))
            })
            .collect()
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        let mut catalog = self.catalog.lock().unwrap();
        if let Some(key) = p.0.strip_prefix("query:") {
            let link = if let Some(index) = key.strip_prefix("config:") {
                index
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| catalog.config.get(i))
            } else {
                key.strip_prefix("app:")
                    .and_then(|s| s.parse().ok())
                    .and_then(|id: u64| catalog.saved.links.get(&id))
            };
            if let Some(l) = link {
                return Outcome::Push(Box::new(Argument {
                    link: l.clone(),
                    field: Field::text("query", "Query"),
                }));
            }
        }
        if let Some((action, s)) = p.0.split_once(':')
            && let Ok(id) = s.parse::<u64>()
            && let Some(link) = catalog.saved.links.get(&id)
        {
            match action {
                "edit" => return Outcome::Push(self.editor(Some(id), Some(link))),
                "delete" => {
                    let mut next = catalog.saved.clone();
                    next.links.remove(&id);
                    return match catalog.commit(host, next) {
                        Ok(()) => hud("Quicklink deleted"),
                        Err(e) => hud(format!("Cannot delete quicklink: {e}")),
                    };
                }
                _ => {}
            }
        }
        hud("Quicklink unavailable")
    }
}

struct Argument {
    link: LinkSpec,
    field: Field,
}

impl View for Argument {
    fn title(&self) -> &str {
        &self.link.name
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Form(Form {
            fields: vec![self.field.clone()],
            submit_title: "Open".into(),
        })
    }
    fn set_field(&mut self, id: &str, value: String) {
        if id == self.field.id {
            self.field.value = value;
            self.field.error = None;
        }
    }
    fn submit(&mut self, _: &Host) -> Outcome {
        if self.field.value.trim().is_empty() {
            self.field.error = Some("Enter a query".into());
            return Outcome::Done(vec![]);
        }
        Outcome::Done(vec![Effect::OpenUrl(substitute(
            &self.link.url,
            &self.field.value,
        ))])
    }
}

struct Editor {
    catalog: Arc<Mutex<Catalog>>,
    id: Option<u64>,
    fields: [Field; 3],
}

impl View for Editor {
    fn title(&self) -> &str {
        if self.id.is_some() {
            "Edit Quicklink"
        } else {
            "Create Quicklink"
        }
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Form(Form {
            fields: self.fields.to_vec(),
            submit_title: "Save".into(),
        })
    }
    fn set_field(&mut self, id: &str, value: String) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.id == id) {
            f.value = value;
            f.error = None;
        }
    }
    fn submit(&mut self, host: &Host) -> Outcome {
        let mut catalog = self.catalog.lock().unwrap();
        let [name, url, keyword] = &mut self.fields;
        let title = name.value.trim();
        let template = url.value.trim();
        let word = &keyword.value;
        name.error = title.is_empty().then(|| "Enter a name".into());
        let sample = substitute(template, "example");
        url.error = (!Url::parse(&sample).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                || sample
                    .split_once("://")
                    .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(u.scheme()))
        }))
        .then(|| "Enter a valid URL with a scheme".into());
        keyword.error = if word.contains(char::is_whitespace) {
            Some("Use a single word".into())
        } else if !word.is_empty()
            && catalog.links().any(|(id, l)| {
                Some(id) != self.id.map(LinkId::App)
                    && l.keyword
                        .as_ref()
                        .is_some_and(|k| k.eq_ignore_ascii_case(word))
            })
        {
            Some("Keyword already in use".into())
        } else {
            None
        };
        if name.error.is_some() || url.error.is_some() || keyword.error.is_some() {
            return Outcome::Done(vec![]);
        }
        let mut next = catalog.saved.clone();
        let id = match self.id {
            Some(id) if next.links.contains_key(&id) => id,
            Some(_) => return hud("Quicklink unavailable"),
            None => {
                let last = next
                    .links
                    .last_key_value()
                    .map_or(next.last_id, |(&id, _)| id.max(next.last_id));
                let Some(id) = last.checked_add(1) else {
                    return hud("No quicklink IDs available");
                };
                next.last_id = id;
                id
            }
        };
        let icon = next.links.get(&id).and_then(|l| l.icon.clone());
        next.links.insert(
            id,
            LinkSpec {
                name: title.into(),
                url: template.into(),
                keyword: (!word.is_empty()).then(|| word.clone()),
                icon,
            },
        );
        match catalog.commit(host, next) {
            Ok(()) => Outcome::Done(vec![Effect::Hud("Quicklink saved".into()), Effect::Close]),
            Err(e) => hud(format!("Cannot save quicklink: {e}")),
        }
    }
}

#[cfg(test)]
mod props;
#[cfg(test)]
mod tests;
