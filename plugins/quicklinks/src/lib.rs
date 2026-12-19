//! Configured and locally managed quicklinks.
use sigil_core::settings::SettingsSchema;
use sigil_core::*;
mod config;
mod manage;
use unicode_segmentation::UnicodeSegmentation;
mod template;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::{
    collections::BTreeMap,
    fs, io,
    sync::{Arc, Mutex},
};
use template::Template;
use url::Url;

/// Quicklinks manages links through its own forms, leaving no generic settings fields.
pub fn settings_schema() -> SettingsSchema {
    SettingsSchema::default()
}

/// Links from `[plugins.quicklinks]`, in configuration order.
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

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum LinkId {
    Config(usize),
    App(u64),
}

struct Catalog {
    path: Option<PathBuf>,
    version: u64,
    revision: u64,
    pending: Option<Arc<config::Pending>>,
    stopped: bool,
    config: Vec<LinkSpec>,
    saved: Saved,
    read_error: bool,
}

impl Catalog {
    fn get(&self, id: LinkId) -> Option<&LinkSpec> {
        match id {
            LinkId::Config(i) => self.config.get(i),
            LinkId::App(i) => self.saved.links.get(&i),
        }
    }
    fn links(&self) -> impl Iterator<Item = (LinkId, &LinkSpec)> {
        self.config
            .iter()
            .enumerate()
            .map(|(i, l)| (LinkId::Config(i), l))
            .chain(self.saved.links.iter().map(|(&id, l)| (LinkId::App(id), l)))
    }

    fn publish(&mut self, host: &Host) {
        self.version += 1;
        host.publish(
            self.links()
                .filter_map(|(id, l)| l.item(id, self, None))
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

#[derive(Serialize, Deserialize)]
enum Operation {
    Open(Option<String>),
    Edit,
    Delete,
    Duplicate,
}
fn payload(revision: u64, id: LinkId, op: Operation) -> Payload {
    Payload(serde_json::to_string(&(revision, id, op)).unwrap().into())
}
#[derive(Clone, Copy)]
enum Origin {
    Root,
    Manage,
}
impl Origin {
    fn saved(self) -> Vec<Effect> {
        vec![
            Effect::Hud("Quicklink saved".into()),
            match self {
                Self::Root => Effect::Close,
                Self::Manage => Effect::Pop,
            },
        ]
    }
}
fn deleted() -> Vec<Effect> {
    vec![Effect::Hud("Quicklink deleted".into()), Effect::Pop]
}

impl LinkSpec {
    fn item(&self, id: LinkId, catalog: &Catalog, supplied: Option<&str>) -> Option<Item> {
        let key = match id {
            LinkId::Config(i) => format!("config:{i}"),
            LinkId::App(i) => format!("app:{i}"),
        };
        let payload = |op| payload(catalog.revision, id, op);
        let mut url = self.url.clone();
        let mut title = self.name.clone();
        let parsed = Template::parse(&self.url);
        let valid = parsed.is_ok();
        let icon;
        let open = match parsed {
            Err(error) => {
                if supplied.is_some() {
                    return None;
                }
                icon = Icon::Symbol("warning");
                title = format!("Quicklink error: {}", self.name);
                url = error.clone();
                Action::new("Show Error", Effect::Hud(error))
            }
            Ok(t) => {
                if supplied.is_some() && t.arguments.is_empty() {
                    return None;
                }
                icon = self.icon.as_deref().filter(|s| !s.is_empty()).map_or_else(
                    || {
                        t.favicon_origin()
                            .map_or(Icon::Symbol("link"), Icon::Favicon)
                    },
                    |s| Icon::Emoji(s.into()),
                );
                if !t.dynamic && t.arguments.len() == usize::from(supplied.is_some()) {
                    if let Some(value) = supplied {
                        url = t.expand(&[value.into()], "");
                    }
                    Action::new("Open", Effect::OpenUrl(url.clone()))
                } else {
                    Action::new("Open", payload(Operation::Open(supplied.map(String::from))))
                }
            }
        };
        let mut item = Item::new(key, title, open).icon(icon).subtitle(&url);
        if valid {
            item = item.action(
                Action::new("Copy URL", Effect::Copy(Clip::text(url)))
                    .shortcut(Shortcut("cmd+shift+c")),
            );
        }
        if let Some(k) = &self.keyword {
            item = item.keyword(k);
        }
        if matches!(id, LinkId::Config(_)) {
            item = item.accessory(Accessory::Tag("Config".into()));
            if catalog.path.is_none() {
                return Some(item);
            }
        }
        Some(
            item.action(Action::new("Edit", payload(Operation::Edit)).shortcut(Shortcut("cmd+e")))
                .action(
                    Action::new("Delete", payload(Operation::Delete)).shortcut(Shortcut("ctrl+x")),
                ),
        )
    }
}

/// Sigil plugin combining configured links with editable local links.
#[derive(Clone)]
pub struct Quicklinks {
    catalog: Arc<Mutex<Catalog>>,
}

impl Quicklinks {
    /// Prepare configured links. The plugin loads local links when it starts.
    /// Pass `None` to keep configuration entries read-only.
    pub fn new(settings: Settings, config_path: Option<PathBuf>) -> Self {
        Self {
            catalog: Arc::new(Mutex::new(Catalog {
                config: settings.links,
                path: config_path,
                version: 0,
                revision: 0,
                pending: None,
                stopped: false,
                saved: Saved::default(),
                read_error: false,
            })),
        }
    }

    fn create(&self, origin: Origin) -> Box<dyn View> {
        self.editor(None, None, &self.catalog.lock().unwrap(), origin)
    }
    fn editor(
        &self,
        id: Option<LinkId>,
        link: Option<&LinkSpec>,
        catalog: &Catalog,
        origin: Origin,
    ) -> Box<dyn View> {
        Box::new(Editor {
            catalog: self.catalog.clone(),
            revision: catalog.revision,
            origin,
            target: (id.is_none() && catalog.path.is_some()).then(|| {
                Field::dropdown(
                    "target",
                    "Save to",
                    vec![
                        ("sigil".into(), "Sigil".into()),
                        ("config".into(), "config.toml".into()),
                    ],
                )
                .value("sigil")
            }),
            id,
            fields: [
                Field::text("name", "Name").value(link.map_or("", |l| &l.name)),
                Field::text("url", "URL")
                    .placeholder("https://example.com/search?q={query}")
                    .value(link.map_or("", |l| &l.url)),
                Field::text("keyword", "Keyword (optional)")
                    .value(link.and_then(|l| l.keyword.as_deref()).unwrap_or_default()),
                Field::text("icon", "Icon (optional)")
                    .value(link.and_then(|l| l.icon.as_deref()).unwrap_or_default()),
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
            .command(Command::view("create", "Create Quicklink").icon(Icon::Symbol("link-plus")))
            .command(Command::view("manage", "Manage Quicklinks").icon(Icon::Symbol("link")))
    }
    fn start(&self, host: Host) {
        let mut catalog = self.catalog.lock().unwrap();
        // The replacement may have been constructed before the old instance drained its edits.
        if let Some(links) = catalog.path.as_deref().and_then(config::read) {
            catalog.config = links;
        }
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
    fn stop(&self) {
        let pending = {
            let mut catalog = self.catalog.lock().unwrap();
            catalog.stopped = true;
            catalog.pending.take()
        };
        if let Some(edit) = pending {
            let _ = edit.commit();
        }
    }
    fn open(&self, cmd: &CommandId, _host: Host) -> Option<Box<dyn View>> {
        match cmd.0 {
            "create" => Some(self.create(Origin::Root)),
            "manage" => Some(Box::new(manage::Manage::new(self.clone()))),
            _ => None,
        }
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        if q.split_keyword().is_none() {
            return vec![];
        }
        let catalog = self.catalog.lock().unwrap();
        catalog
            .links()
            .filter_map(|(id, l)| {
                let prefix = l.keyword.as_deref().unwrap_or(&l.name);
                let (head, tail) = q.as_str().split_at_checked(prefix.len())?;
                if !head.eq_ignore_ascii_case(prefix) || !tail.starts_with(char::is_whitespace) {
                    return None;
                }
                let argument = tail.trim();
                l.item(id, &catalog, (!argument.is_empty()).then_some(argument))
            })
            .collect()
    }

    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        self.dispatch(p, host, Origin::Root)
    }
}
impl Quicklinks {
    fn dispatch(&self, p: Payload, host: &Host, origin: Origin) -> Outcome {
        let Ok((revision, id, op)) = serde_json::from_str::<(u64, LinkId, Operation)>(&p.0) else {
            return hud("Quicklink unavailable");
        };
        let catalog = self.catalog.lock().unwrap();
        if revision != catalog.revision {
            return hud("Quicklink changed");
        }
        let Some(link) = catalog.get(id) else {
            return hud("Quicklink unavailable");
        };
        match op {
            Operation::Open(text) => {
                let link = link.clone();
                drop(catalog);
                Arguments::open(link, text, host)
            }
            Operation::Duplicate => {
                let mut copy = link.clone();
                copy.name.push_str(" copy");
                copy.keyword = None;
                Outcome::Push(self.editor(None, Some(&copy), &catalog, origin))
            }
            Operation::Edit | Operation::Delete
                if matches!(id, LinkId::Config(_)) && catalog.path.is_none() =>
            {
                hud("Read-only quicklink")
            }
            Operation::Edit => Outcome::Push(self.editor(Some(id), Some(link), &catalog, origin)),
            Operation::Delete => Outcome::Push(Box::new(manage::Confirm {
                catalog: self.catalog.clone(),
                revision,
                id,
                name: link.name.clone(),
            })),
        }
    }
}

struct Arguments {
    name: String,
    template: Template,
    fields: Vec<Field>,
}

// Core field IDs are static. Intern only positional IDs, never user text.
fn argument_id(index: usize) -> &'static str {
    static IDS: Mutex<Vec<&'static str>> = Mutex::new(vec![]);
    let mut ids = IDS.lock().unwrap();
    while ids.len() <= index {
        let id = format!("argument{}", ids.len());
        ids.push(id.leak());
    }
    ids[index]
}

impl Arguments {
    fn open(link: LinkSpec, text: Option<String>, host: &Host) -> Outcome {
        let template = match Template::parse(&link.url) {
            Ok(t) => t,
            Err(e) => return hud(e),
        };
        if template.arguments.is_empty() {
            return expand(template, vec![], host);
        }
        if template.arguments.len() == 1
            && let Some(text) = &text
        {
            return expand(template, vec![text.clone()], host);
        }
        let mut fields: Vec<_> = template
            .arguments
            .iter()
            .enumerate()
            .map(|(i, (name, default))| {
                if name == "query" {
                    Field::text("query", "Query")
                } else {
                    Field::text(argument_id(i), name)
                }
                .value(default)
            })
            .collect();
        if let Some(text) = text {
            fields[0].value = text;
        }
        Outcome::Push(Box::new(Self {
            name: link.name,
            template,
            fields,
        }))
    }
}

fn expand(template: Template, args: Vec<String>, host: &Host) -> Outcome {
    if template.clipboard {
        let reply = host.clone();
        host.read_clipboard_text(move |text| {
            reply.emit(vec![Effect::OpenUrl(
                template.expand(&args, &text.unwrap_or_default()),
            )]);
        });
        Outcome::Done(vec![])
    } else {
        Outcome::Done(vec![Effect::OpenUrl(template.expand(&args, ""))])
    }
}

impl View for Arguments {
    fn title(&self) -> &str {
        &self.name
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Form(Form {
            fields: self.fields.clone(),
            submit_title: "Open".into(),
        })
    }
    fn set_field(&mut self, id: &str, value: String) {
        if let Some(field) = self.fields.iter_mut().find(|f| f.id == id) {
            field.value = value;
            field.error = None;
        }
    }
    fn submit(&mut self, host: &Host) -> Outcome {
        let mut values = vec![];
        for field in &mut self.fields {
            if field.value.trim().is_empty() {
                field.error = Some(format!("Enter {}", field.label));
            }
            values.push(field.value.clone());
        }
        if self.fields.iter().any(|f| f.error.is_some()) {
            return Outcome::Done(vec![]);
        }
        expand(self.template.clone(), values, host)
    }
}

struct Editor {
    catalog: Arc<Mutex<Catalog>>,
    id: Option<LinkId>,
    revision: u64,
    fields: [Field; 4],
    target: Option<Field>,
    origin: Origin,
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
            fields: self.fields.iter().chain(&self.target).cloned().collect(),
            submit_title: "Save".into(),
        })
    }
    fn set_field(&mut self, id: &str, value: String) {
        if let Some(f) = self
            .fields
            .iter_mut()
            .chain(&mut self.target)
            .find(|f| f.id == id)
        {
            f.value = value;
            f.error = None;
        }
    }
    fn submit(&mut self, host: &Host) -> Outcome {
        let mut catalog = self.catalog.lock().unwrap();
        let [name, url, keyword, icon] = &mut self.fields;
        let emoji = icon.value.trim();
        icon.error = emoji
            .graphemes(true)
            .nth(1)
            .map(|_| "Enter one emoji".into());
        let title = name.value.trim();
        let template = url.value.trim();
        let word = &keyword.value;
        name.error = title.is_empty().then(|| "Enter a name".into());
        url.error = Template::parse(template)
            .and_then(|t| {
                let sample = t.expand(&vec!["example".into(); t.arguments.len()], "example");
                if Url::parse(&sample).is_ok_and(|u| {
                    matches!(u.scheme(), "http" | "https")
                        || sample
                            .split_once("://")
                            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(u.scheme()))
                }) {
                    Ok(())
                } else {
                    Err("Enter a valid URL with a scheme".into())
                }
            })
            .err();
        keyword.error = if word.contains(char::is_whitespace) {
            Some("Use a single word".into())
        } else if !word.is_empty()
            && catalog.links().any(|(id, l)| {
                Some(id) != self.id
                    && l.keyword
                        .as_ref()
                        .is_some_and(|k| k.eq_ignore_ascii_case(word))
            })
        {
            Some("Keyword already in use".into())
        } else {
            None
        };
        if icon.error.is_some()
            || name.error.is_some()
            || url.error.is_some()
            || keyword.error.is_some()
        {
            return Outcome::Done(vec![]);
        }
        if catalog.pending.is_some() {
            return hud("Saving quicklink");
        }
        let link = LinkSpec {
            name: title.into(),
            url: template.into(),
            keyword: (!word.is_empty()).then(|| word.clone()),
            icon: (!emoji.is_empty()).then(|| emoji.into()),
        };
        let change = match self.id {
            Some(LinkId::Config(i)) => Some(config::Change::Existing(i, Some(link.clone()))),
            None if self.target.as_ref().is_some_and(|f| f.value == "config") => {
                Some(config::Change::Append(link.clone()))
            }
            _ => None,
        };
        if let Some(change) = change {
            drop(catalog);
            return config::change(&self.catalog, self.revision, change, self.origin, host);
        }
        let mut next = catalog.saved.clone();
        let id = match self.id {
            Some(LinkId::App(id)) if next.links.contains_key(&id) => id,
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
        next.links.insert(id, link);
        match catalog.commit(host, next) {
            Ok(()) => Outcome::Done(self.origin.saved()),
            Err(e) => hud(format!("Cannot save quicklink: {e}")),
        }
    }
}

#[cfg(test)]
mod actions_props;
#[cfg(test)]
mod config_props;
#[cfg(test)]
mod props;
#[cfg(test)]
mod reload_props;
#[cfg(test)]
mod schema_props;
#[cfg(test)]
mod tests;
