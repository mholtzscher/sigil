//! A retained, independently focused settings window. Only plain data crosses windows.
mod desktop;
#[cfg(test)]
mod hotkey_props;
#[cfg(test)]
mod page_props;
#[cfg(test)]
mod secret_props;
mod store;
#[cfg(test)]
mod store_props;
#[cfg(test)]
mod tests;
mod ui;

use crate::{Shell, config::Config, symbols::Symbols};
use rune::{App, AppHandle, AppSpec, ImageCache, LoginItemStatus, TextEdit, Tx};
use sigil_core::{
    Manifest,
    settings::{FieldKind as K, SettingField, SettingValue as V, SettingsSchema},
};
use std::sync::Arc;
use store::{Change, SaveError, Store};
type Secret = zeroize::Zeroizing<String>;
const EMPTY_SECRET: &str = "Enter a non-empty key or choose Remove.";
pub(crate) const COMMAND: sigil_core::CommandRef = sigil_core::CommandRef {
    plugin: crate::streamer::ID,
    command: sigil_core::CommandId("settings"),
};
use desktop::Native;
pub(crate) use desktop::{Desktop, desktop_plugins};

const PLUGINS: [(&str, &str, &str); 5] = [
    ("clipboard", "Clipboard", "clipboard"),
    ("emoji", "Emoji", "emoji"),
    ("gif", "GIFs", "gif"),
    ("quicklinks", "Quicklinks", "link"),
    ("scripts", "Scripts", "terminal"),
];
const SIZE: (f32, f32) = (850., 600.);
type Index = (usize, usize);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Revision {
    page: u64,
    input: u64,
}
struct Page {
    generation: u64,
    id: &'static str,
    title: &'static str,
    icon: &'static str,
    schema: SettingsSchema,
    rows: Vec<Row>,
    broken: Option<String>,
}
struct Row {
    value: V,
    edit: TextEdit,
    entries: Vec<TextEdit>,
    error: Option<String>,
    stored: bool,
    editing: bool,
    dirty: bool,
    revision: u64,
    pending: Option<u64>,
}
impl Row {
    fn changed(&mut self) {
        self.revision += 1;
        self.dirty = true;
        self.error = None;
    }
    fn busy(&self) -> bool {
        self.dirty || self.editing || self.pending.is_some()
    }
}
fn display(v: &V) -> String {
    match v {
        V::String(s) => s.clone(),
        V::Integer(n) => n.to_string(),
        V::Float(n) => n.to_string(),
        V::Bool(b) => b.to_string(),
        V::List(_) => String::new(),
    }
}
fn input(kind: &K, text: &str) -> Result<V, String> {
    match kind {
        K::Number { integer: true, .. } => text
            .trim()
            .parse()
            .map(V::Integer)
            .map_err(|_| "Enter a whole number.".into()),
        K::Number { .. } => text
            .trim()
            .parse()
            .map(V::Float)
            .map_err(|_| "Enter a number.".into()),
        K::List | K::Secret { .. } => unreachable!("dedicated editors"),
        _ => Ok(V::String(text.into())),
    }
}
fn value(v: &toml::Value) -> Option<V> {
    Some(match v {
        toml::Value::String(s) => V::String(s.clone()),
        toml::Value::Boolean(b) => V::Bool(*b),
        toml::Value::Integer(n) => V::Integer(*n),
        toml::Value::Float(n) => V::Float(*n),
        toml::Value::Array(a) => V::List(
            a.iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}
impl Page {
    fn new(
        id: &'static str,
        title: &'static str,
        icon: &'static str,
        schema: SettingsSchema,
        config: &Config,
        raw: &toml::Table,
    ) -> Self {
        let broken = store::broken(config, id);
        let section = raw.get("plugins").and_then(|t| t.get(id));
        let rows = schema
            .fields
            .iter()
            .map(|f| {
                let secret = matches!(f.kind, K::Secret { .. });
                let v = if secret || broken.is_some() {
                    None
                } else {
                    section.and_then(|t| t.get(&f.key)).and_then(value)
                };
                let value = v.unwrap_or_else(|| f.default.clone());
                let mut edit = TextEdit::new(display(&value));
                edit.set_secure(secret);
                let entries = match &value {
                    V::List(items) => items.iter().map(TextEdit::new).collect(),
                    _ => vec![],
                };
                Row {
                    entries,
                    value,
                    edit,
                    error: None,
                    stored: false,
                    editing: false,
                    dirty: false,
                    revision: 0,
                    pending: None,
                }
            })
            .collect();
        Self {
            generation: 0,
            id,
            title,
            icon,
            schema,
            rows,
            broken,
        }
    }
}

#[cfg(test)]
type TestSubmit = Box<dyn FnMut(&desktop::Edit) -> Result<(), String>>;

struct Preferences {
    pages: Vec<Page>,
    page: usize,
    recording: Option<Index>,
    streamer: bool,
    login: LoginItemStatus,
    notice: Option<String>,
    revealed: Option<(Index, Secret)>,
    reveal_epoch: u64,
    icons: ImageCache,
    symbols: Symbols,
    native: Option<Native>,
    manifests: Vec<Manifest>,
    #[cfg(test)]
    submit: Option<TestSubmit>,
}

impl Preferences {
    fn new(manifests: Vec<Manifest>, config: &Config, raw: &toml::Table) -> Self {
        let mut shortcuts =
            store::bindings(config, &manifests)
                .into_iter()
                .map(|(key, label, accel)| SettingField {
                    key,
                    label,
                    kind: K::Hotkey,
                    help: String::new(),
                    default: V::String(accel),
                });
        let main = SettingsSchema {
            fields: shortcuts.by_ref().take(1).collect(),
        };
        let commands = SettingsSchema {
            fields: shortcuts.collect(),
        };
        let mut pages = vec![
            Page::new("general", "General", "settings", main, config, raw),
            Page::new("hotkeys", "Hotkeys", "key", commands, config, raw),
        ];
        for (id, title, icon) in PLUGINS {
            pages.push(Page::new(id, title, icon, store::schema(id), config, raw))
        }
        Self {
            pages,
            page: 0,
            recording: None,
            streamer: false,
            login: LoginItemStatus::Disabled,
            notice: None,
            revealed: None,
            reveal_epoch: 0,
            icons: ImageCache::new(Arc::new(|| {})),
            symbols: Default::default(),
            native: None,
            #[cfg(test)]
            submit: None,
            manifests,
        }
    }
    // Repaired plugins may add commands. Append to keep pending row indices stable.
    fn refresh_commands(
        &mut self,
        manifests: Vec<Manifest>,
        hotkeys: std::collections::HashMap<String, String>,
    ) {
        self.manifests = manifests;
        let mut config = Config::default();
        config.hotkeys = hotkeys;
        let page = &mut self.pages[1];
        let fields = store::bindings(&config, &self.manifests)
            .into_iter()
            .skip(1)
            .filter(|(key, _, _)| !page.schema.fields.iter().any(|f| &f.key == key))
            .map(|(key, label, accel)| SettingField {
                key,
                label,
                kind: K::Hotkey,
                help: String::new(),
                default: V::String(accel),
            })
            .collect::<Vec<_>>();
        if !fields.is_empty() {
            let new = Page::new(
                page.id,
                page.title,
                page.icon,
                SettingsSchema { fields },
                &config,
                &toml::Table::new(),
            );
            page.schema.fields.extend(new.schema.fields);
            page.rows.extend(new.rows);
        }
    }
    fn reload_snapshot(&self) -> Vec<(u64, Vec<u64>)> {
        self.pages
            .iter()
            .map(|page| {
                (
                    page.generation,
                    page.rows.iter().map(|r| r.revision).collect(),
                )
            })
            .collect()
    }
    fn merge_reload(&mut self, snapshot: Vec<(u64, Vec<u64>)>, config: &Config, raw: &toml::Table) {
        let fresh = Self::new(self.manifests.clone(), config, raw);
        #[cfg(test)]
        if self
            .pages
            .iter()
            .zip(&fresh.pages)
            .take(2)
            .any(|(old, new)| {
                old.rows
                    .iter()
                    .map(|r| &r.value)
                    .ne(new.rows.iter().map(|r| &r.value))
            })
        {
            self.reload_bindings();
        }
        self.conceal();
        for (p, ((old, mut new), (generation, revisions))) in self
            .pages
            .iter_mut()
            .zip(fresh.pages)
            .zip(snapshot)
            .enumerate()
        {
            // Keep each section and its banner together, including stable command indices.
            if old.generation != generation
                || self.recording.is_some_and(|(page, _)| page == p)
                || old.rows.iter().any(Row::busy)
                || !old.rows.iter().map(|r| r.revision).eq(revisions)
            {
                continue;
            }
            new.generation = generation + 1;
            *old = new;
        }
    }
    fn conceal(&mut self) {
        self.reveal_epoch = self.reveal_epoch.wrapping_add(1);
        self.revealed = None;
    }
    fn set_streamer(&mut self, on: bool) {
        self.streamer = on;
        if on {
            self.conceal();
        }
    }
    fn leave(&mut self) {
        self.conceal();
        self.recording = None;
        for row in &mut self.pages[self.page].rows {
            if row.editing {
                row.edit.replace_text("");
                row.editing = false;
                row.dirty = false;
            }
        }
    }
    fn select(&mut self, i: usize, tx: &mut Tx) {
        self.leave();
        self.page = i;
        self.notice = None;
        tx.scroll_to_y("settings-body", 0.);
    }
    fn page_index(&self, id: &str) -> usize {
        self.pages
            .iter()
            .position(|p| p.id == id)
            .expect("known page")
    }
    fn index(&self, id: &str, key: &str) -> Index {
        let p = self.page_index(id);
        (
            p,
            self.pages[p]
                .schema
                .fields
                .iter()
                .position(|f| f.key == key)
                .expect("known field"),
        )
    }
    fn row(&mut self, (p, i): Index) -> &mut Row {
        &mut self.pages[p].rows[i]
    }
    fn commit(&mut self, index: Index) {
        let (p, i) = index;
        let r = &self.pages[p].rows[i];
        if !r.dirty && !r.editing {
            return;
        }
        let kind = &self.pages[p].schema.fields[i].kind;
        if matches!(kind, K::List) {
            let entries = r
                .entries
                .iter()
                .map(|e| e.text.clone())
                .filter(|s| !s.is_empty())
                .collect();
            self.save(index, V::List(entries));
            return;
        }
        if matches!(kind, K::Secret { .. }) {
            let Some(key) = store::credential(Secret::new(r.edit.text.clone())) else {
                self.row(index).error = Some(EMPTY_SECRET.into());
                return;
            };
            self.submit_change(index, Change::Set(key));
            return;
        }
        match input(kind, &r.edit.text) {
            Ok(v) => self.save(index, v),
            Err(e) => self.row(index).error = Some(e),
        }
    }
    fn save(&mut self, index: Index, v: V) {
        let (p, i) = index;
        let page = &self.pages[p];
        let f = &page.schema.fields[i];
        if let Err(e) = sigil_core::settings::validate(&page.schema, &f.key, &v) {
            self.row(index).error = Some(e);
            return;
        }
        if matches!(f.kind, K::Hotkey)
            && let V::String(spec) = &v
        {
            let mut current = Config::default();
            current.hotkey = display(&self.pages[0].rows[0].value);
            for (field, row) in self.pages[1].schema.fields.iter().zip(&self.pages[1].rows) {
                current
                    .hotkeys
                    .insert(field.key.clone(), display(&row.value));
            }
            if let Err(e) = store::check_shortcut(&current, &self.manifests, &f.key, spec) {
                self.row(index).error = Some(e);
                return;
            }
        }
        self.submit_change(index, Change::Field(v));
    }
    fn revision(&self, (p, i): Index) -> Revision {
        Revision {
            page: self.pages[p].generation,
            input: self.pages[p].rows[i].revision,
        }
    }
    fn begin_save(&mut self, index: Index) -> Revision {
        let r = self.row(index);
        r.revision += 1;
        r.pending = Some(r.revision);
        r.dirty = false;
        r.error = None;
        self.revision(index)
    }
    fn submit_change(&mut self, index: Index, change: Change) {
        self.conceal();
        let revision = self.begin_save(index);
        let page = &self.pages[index.0];
        let edit = desktop::Edit {
            page: page.id,
            schema: page.schema.clone(),
            key: page.schema.fields[index.1].key.clone(),
            change,
            manifests: self.manifests.clone(),
        };
        if let Some(native) = &self.native {
            native.save(edit, index, revision);
            return;
        }
        #[cfg(test)]
        if let Some(submit) = &mut self.submit {
            let result = submit(&edit);
            self.saved(index, revision, edit.change.completion(), result);
            return;
        }
        self.saved(index, revision, edit.change.completion(), Ok(()))
    }
    // Release only this operation's pending marker. A new draft can outlive its save.
    fn finish_save(&mut self, (p, i): Index, revision: Revision) -> bool {
        let page = &mut self.pages[p];
        if page.generation != revision.page {
            return false;
        }
        let row = &mut page.rows[i];
        if row.pending != Some(revision.input) {
            return false;
        }
        row.pending = None;
        row.revision == revision.input
    }
    fn saved(&mut self, (p, i): Index, revision: Revision, v: V, result: Result<(), String>) {
        if !self.finish_save((p, i), revision) {
            return;
        }
        let page = &mut self.pages[p];
        let row = &mut page.rows[i];
        if let Err(e) = result {
            row.error = Some(e);
            row.dirty = true;
            return;
        }
        page.broken = None;
        row.error = None;
        let f = &page.schema.fields[i];
        if matches!(f.kind, K::Secret { .. }) {
            row.stored = v == V::Bool(true);
            row.editing = false;
            row.edit.replace_text("");
        } else {
            row.value = match (&f.kind, &v) {
                (K::Text | K::Validated { .. }, V::String(s)) if s.is_empty() => f.default.clone(),
                (K::List, V::List(a)) if a.is_empty() => {
                    if let V::List(defaults) = &f.default {
                        row.entries = defaults.iter().map(TextEdit::new).collect();
                    }
                    f.default.clone()
                }
                _ => v,
            };
            if !row.dirty {
                row.edit.replace_text(display(&row.value));
            }
        }
    }
    fn reveal(&mut self, index: Index) {
        let open = self.revealed.is_some();
        self.conceal();
        if open || self.streamer {
            return;
        }
        let K::Secret { account } = &self.pages[index.0].schema.fields[index.1].kind else {
            return;
        };
        if let Some(native) = &self.native {
            native.reveal(index, account.clone(), self.reveal_epoch);
        } else {
            self.revealed = Some((index, Secret::new("fixture-only".into())));
        }
    }
}

fn fixture() -> Preferences {
    use sigil_core::Plugin;
    let manifests = vec![
        crate::streamer::Sigil.manifest(),
        sigil_clipboard::Clipboard::new(Default::default()).manifest(),
        sigil_emoji::Emoji::new(Default::default()).manifest(),
        Manifest::new("gif", "GIFs").command(sigil_core::Command::view("search", "Search GIFs")),
        sigil_quicklinks::Quicklinks::new(Default::default(), None).manifest(),
    ];
    let mut s = Preferences::new(manifests, &Config::default(), &toml::Table::new());
    s.row(s.index("gif", "api_key")).stored = true;
    s
}
fn spec() -> AppSpec<Preferences> {
    AppSpec {
        scenes: &[
            ("general", |_| {}),
            ("hotkeys-conflict", |s| {
                s.page = s.page_index("hotkeys");
                s.save(
                    s.index("hotkeys", "clipboard.history"),
                    V::String("alt+space".into()),
                );
            }),
            ("clipboard", |s| {
                s.page = s.page_index("clipboard");
                s.row(s.index("clipboard", "ignore_apps")).entries = vec![
                    TextEdit::new("com.example.vault"),
                    TextEdit::new("com.example.bank"),
                ];
            }),
            ("gif-secret", |s| {
                s.page = s.page_index("gif");
                s.set_streamer(true);
            }),
            ("broken", |s| {
                s.page = s.page_index("clipboard");
                s.pages[s.page].broken = store::broken(
                    &Config::parse("[plugins.clipboard]\nmax_entries='many'"),
                    "clipboard",
                );
            }),
        ],
        setup: Some(|s, wake| s.icons = ImageCache::new(wake)),
        ..AppSpec::new("Sigil Settings", SIZE, fixture, ui::view)
    }
}
fn app() -> App<Preferences> {
    App::new(spec())
        .on_key_capture(ui::record)
        .on_focus(|s, focused, _| {
            if !focused {
                s.conceal();
                s.recording = None;
            }
        })
        .on_close(|s, _| s.leave())
}
pub(crate) fn headless() {
    app()
        .args(
            std::env::args()
                .skip(1)
                .filter(|s| s != "--settings-fixture"),
        )
        .run();
}
