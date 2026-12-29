//! A retained, independently focused settings window. Only plain data crosses windows.
mod appearance;
#[cfg(test)]
mod appearance_props;
#[cfg(test)]
mod aws_props;
mod desktop;
#[cfg(test)]
mod devtools_props;
#[cfg(test)]
mod gallery_props;
#[cfg(test)]
mod github_props;
#[cfg(test)]
mod hotkey_props;
#[cfg(test)]
mod overflow_props;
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
#[cfg(test)]
mod version_props;
#[cfg(test)]
mod version_sequence_props;

use crate::{Shell, config::Config, symbols::Symbols};
use rune::{
    App, AppHandle, AppSpec, FileDialogOptions, FileDialogResult, ImageCache, LoginItemStatus,
    TextEdit, Tx,
};
use sigil_core::{
    Manifest,
    settings::{FieldKind as K, SettingField, SettingValue as V, SettingsSchema},
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use store::{Change, SaveError, Store};
type Secret = zeroize::Zeroizing<String>;
const EMPTY_SECRET: &str = "Enter a non-empty key or choose Remove.";
const EMPTY_PASSPHRASE: &str = "Enter a passphrase or choose Remove.";
pub(crate) const COMMAND: sigil_core::CommandRef = sigil_core::CommandRef {
    plugin: crate::streamer::ID,
    command: sigil_core::CommandId("settings"),
};
use desktop::Native;
pub(crate) use desktop::{Desktop, desktop_plugins};

pub(crate) const PLUGINS: [(&str, &str, &str); 11] = [
    ("apps", "Apps", "app"),
    ("aws", "AWS", "cloud"),
    ("calendar", "Calendar", "calendar"),
    ("clipboard", "Clipboard", "clipboard"),
    ("devtools", "Dev Tools", "devtools"),
    ("emoji", "Emoji", "emoji"),
    ("gif", "GIFs", "gif"),
    ("github", "GitHub", "repo"),
    ("processes", "Processes", "process"),
    ("quicklinks", "Quicklinks", "link"),
    ("scripts", "Scripts", "terminal"),
];
pub(crate) const SWITCH_ONLY: [&str; 2] = ["apps", "processes"];
const SIZE: (f32, f32) = (850., 680.);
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
    browse: Option<Revision>,
}
/// The SSH passphrase is write-only here: never revealed, never shown raw.
fn is_ssh_passphrase(field: &SettingField) -> bool {
    matches!(&field.kind, K::Secret { account } if store::is_ssh_account(account))
}
/// Expand ~/... or absolute path text; anything else is not a picker start (no I/O).
fn expanded_path(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("~/") {
        dirs::home_dir().map(|home| home.join(rest))
    } else if Path::new(text).is_absolute() {
        Some(PathBuf::from(text))
    } else {
        None
    }
}
/// Start directory: parent of the expanded current path, else of the schema default.
fn browse_start_directory(field: &SettingField, current: &str) -> Option<PathBuf> {
    let parent_of =
        |text: &str| expanded_path(text).and_then(|p| p.parent().map(Path::to_path_buf));
    parent_of(current).or_else(|| match &field.default {
        V::String(default) => parent_of(default),
        _ => None,
    })
}
fn file_dialog_options(field: &SettingField, current: &str) -> FileDialogOptions {
    FileDialogOptions {
        title: format!("Choose {}", field.label),
        directory: browse_start_directory(field, current),
        confirm_label: Some("Choose".into()),
        allow_directories: false,
        ..FileDialogOptions::default()
    }
}
impl Row {
    fn changed(&mut self) {
        self.revision += 1;
        self.dirty = true;
        self.error = None;
    }
    fn busy(&self) -> bool {
        self.dirty || self.editing || self.pending.is_some() || self.browse.is_some()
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
        K::List | K::Secret { .. } => Err("Use the dedicated setting editor.".into()),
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
        let section = match id {
            "updates" | "appearance" => raw.get(id),
            _ => raw.get("plugins").and_then(|t| t.get(id)),
        };
        let rows = schema
            .fields
            .iter()
            .map(|f| {
                let secret = matches!(f.kind, K::Secret { .. });
                let v = if f.key == "enabled" {
                    Some(V::Bool(config.enabled(id)))
                } else if secret || broken.is_some() || id == "appearance" {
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
                    browse: None,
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

type InlineSubmit = Box<dyn FnMut(&desktop::Edit) -> Result<(), String>>;

struct Preferences {
    version: semver::Version,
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
    appearance: crate::theme::Appearance,
    appearance_pending: Option<crate::theme::Appearance>,
    gallery_focus: Option<appearance::GalleryFocus>,
    native: Option<Native>,
    manifests: Vec<Manifest>,
    overrides: std::collections::HashMap<String, String>,
    shortcut_revision: u64,
    submit: Option<InlineSubmit>,
}

fn shortcut_fields(config: &Config, manifests: &[Manifest]) -> impl Iterator<Item = SettingField> {
    store::bindings(config, manifests)
        .into_iter()
        .map(|(key, label, accel)| SettingField {
            key,
            label,
            kind: K::Hotkey,
            help: String::new(),
            default: V::String(accel),
        })
}

impl Preferences {
    fn new(manifests: Vec<Manifest>, config: &Config, raw: &toml::Table) -> Self {
        let mut shortcuts = shortcut_fields(config, &manifests);
        let main = SettingsSchema {
            fields: shortcuts.by_ref().take(1).collect(),
        };
        let commands = SettingsSchema {
            fields: shortcuts.collect(),
        };
        let mut pages = vec![
            Page::new("general", "General", "settings", main, config, raw),
            Page::new("hotkeys", "Hotkeys", "hotkeys", commands, config, raw),
            Page::new(
                "updates",
                "Updates",
                "update",
                store::schema("updates"),
                config,
                raw,
            ),
            Page::new(
                "appearance",
                "Appearance",
                "appearance",
                appearance::schema(config.appearance),
                config,
                raw,
            ),
        ];
        for (id, title, icon) in PLUGINS {
            pages.push(Page::new(id, title, icon, store::schema(id), config, raw))
        }
        Self {
            version: crate::update::running_version(),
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
            appearance: config.appearance,
            appearance_pending: None,
            gallery_focus: None,
            native: None,
            submit: None,
            overrides: config.hotkeys.clone(),
            shortcut_revision: 0,
            manifests,
        }
    }
    fn refresh_commands(&mut self, manifests: Vec<Manifest>, config: &Config) {
        self.manifests = manifests;
        self.overrides.clone_from(&config.hotkeys);
        let p = self.page_index("hotkeys");
        let page = &mut self.pages[p];
        let fields = shortcut_fields(config, &self.manifests)
            .skip(1)
            .collect::<Vec<_>>();
        if fields
            .iter()
            .map(|f| &f.key)
            .eq(page.schema.fields.iter().map(|f| &f.key))
        {
            return;
        }
        if let Some((owner, i)) = self.recording
            && owner == p
        {
            self.recording = fields
                .iter()
                .position(|f| f.key == page.schema.fields[i].key)
                .map(|i| (p, i));
        }
        let mut new = Page::new(
            page.id,
            page.title,
            page.icon,
            SettingsSchema { fields },
            config,
            &toml::Table::new(),
        );
        for (field, row) in page.schema.fields.iter().zip(page.rows.drain(..)) {
            if let Some(i) = new.schema.fields.iter().position(|f| f.key == field.key) {
                new.rows[i] = row;
            }
        }
        new.generation = page.generation;
        *page = new;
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
        self.overrides.clone_from(&config.hotkeys);
        let fresh = Self::new(self.manifests.clone(), config, raw);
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
        self.sync_appearance(config.appearance, store::broken(config, "appearance"));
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
        self.gallery_focus = None;
        for row in &mut self.pages[self.page].rows {
            row.browse = None;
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
        self.refresh_status(desktop::StatusRefresh::PageSelected);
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
            if is_ssh_passphrase(&self.pages[p].schema.fields[i]) {
                // Passphrases may start or end with spaces: pass the exact text.
                if r.edit.text.is_empty() {
                    self.row(index).error = Some(EMPTY_PASSPHRASE.into());
                    return;
                }
                let key = Secret::new(r.edit.text.clone());
                self.submit_change(index, Change::Set(key));
                return;
            }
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
            current.hotkeys.clone_from(&self.overrides);
            current.hotkey = display(&self.pages[0].rows[0].value);
            let commands = &self.pages[self.page_index("hotkeys")];
            for (field, row) in commands.schema.fields.iter().zip(&commands.rows) {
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
        // Command rows can move while the worker is saving. Give each pending
        // shortcut a distinct revision so the reply can follow its row.
        let next = if self.pages[index.0].id == "hotkeys" {
            self.shortcut_revision += 1;
            self.shortcut_revision
        } else {
            self.row(index).revision + 1
        };
        let r = self.row(index);
        r.revision = next;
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
        };
        if let Some(native) = &self.native {
            native.save(edit, index, revision);
            return;
        }
        let result = self.submit.as_mut().map_or(Ok(()), |submit| submit(&edit));
        self.saved(index, revision, edit.change.completion(), result)
    }
    // Release only this operation's pending marker. A new draft can outlive its save.
    fn finish_save(&mut self, (p, i): Index, revision: Revision) -> Option<Index> {
        let page = &mut self.pages[p];
        if page.generation != revision.page {
            return None;
        }
        let i = if page.id == "hotkeys" {
            page.rows
                .iter()
                .position(|row| row.pending == Some(revision.input))?
        } else {
            i
        };
        let row = &mut page.rows[i];
        if row.pending != Some(revision.input) {
            return None;
        }
        row.pending = None;
        (row.revision == revision.input).then_some((p, i))
    }
    fn apply_save(
        &mut self,
        index: Index,
        revision: Revision,
        value: V,
        config: &Config,
        repaired: Option<&toml::Table>,
    ) {
        if self.revision_for_switch(index, revision) {
            let page = &mut self.pages[index.0];
            page.broken = store::broken(config, page.id);
            if let Some(raw) = repaired {
                let fresh = Page::new(
                    page.id,
                    page.title,
                    page.icon,
                    page.schema.clone(),
                    config,
                    raw,
                );
                for ((row, next), field) in page
                    .rows
                    .iter_mut()
                    .zip(fresh.rows)
                    .zip(&page.schema.fields)
                {
                    if !row.busy() && !matches!(field.kind, K::Secret { .. }) {
                        *row = next;
                    }
                }
            }
        }
        self.saved(index, revision, value, Ok(()));
    }
    fn revision_for_switch(&self, (p, i): Index, revision: Revision) -> bool {
        let page = &self.pages[p];
        page.schema
            .fields
            .get(i)
            .is_some_and(|f| f.key == "enabled")
            && self.revision((p, i)) == revision
            && page.rows[i].pending == Some(revision.input)
    }
    fn saved(&mut self, index: Index, revision: Revision, v: V, result: Result<(), String>) {
        let Some((p, i)) = self.finish_save(index, revision) else {
            return;
        };
        let page = &mut self.pages[p];
        let row = &mut page.rows[i];
        if let Err(e) = result {
            row.error = Some(e);
            row.dirty = true;
            return;
        }
        if page.schema.fields[i].key != "enabled" {
            page.broken = None;
        }
        row.error = None;
        let f = &page.schema.fields[i];
        if matches!(f.kind, K::Secret { .. }) {
            row.stored = v == V::Bool(true);
            row.editing = false;
            row.edit.replace_text("");
        } else {
            row.value = match (&f.kind, &v) {
                (K::Text | K::Validated { .. } | K::File, V::String(s)) if s.is_empty() => {
                    f.default.clone()
                }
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
    /// Fence a picker dialog to the current draft: bump the row revision so each
    /// opening mints a fresh token, and remember that token on the row.
    fn begin_browse(&mut self, index: Index) -> Revision {
        let (p, i) = index;
        self.pages[p].rows[i].revision = self.pages[p].rows[i].revision.wrapping_add(1);
        let token = self.revision(index);
        self.pages[p].rows[i].browse = Some(token);
        token
    }
    /// Open the native file picker for a File row (files only, no filter).
    fn browse_file(&mut self, index: Index, tx: &mut Tx) {
        let (p, i) = index;
        let field = &self.pages[p].schema.fields[i];
        if !matches!(field.kind, K::File) || self.pages[p].rows[i].browse.is_some() {
            return;
        }
        let options = file_dialog_options(field, &self.pages[p].rows[i].edit.text);
        let token = self.begin_browse(index);
        tx.open_file(options, move |s: &mut Preferences, result, _| {
            s.file_dialog_answer(index, token, result);
        });
    }
    /// Apply a picker answer. Headless tests call this directly with a fabricated result.
    /// A stale callback must not consume a later dialog, and a late answer (the draft
    /// changed, the page reloaded, or the row was left) must not overwrite newer edits.
    fn file_dialog_answer(&mut self, index: Index, token: Revision, result: FileDialogResult) {
        let (p, i) = index;
        if self.pages[p].rows[i].browse != Some(token) {
            return;
        }
        self.pages[p].rows[i].browse = None;
        if self.revision(index) != token {
            return;
        }
        match result {
            Err(_) => {
                self.row(index).error =
                    Some("The file picker is unavailable. Type the path instead.".into());
            }
            Ok(None) => {}
            Ok(Some(path)) => match path.to_str() {
                Some(text) if !text.is_empty() => {
                    let row = self.row(index);
                    row.edit.replace_text(text);
                    row.changed();
                    self.commit(index);
                }
                _ => {
                    self.row(index).error =
                        Some("Chosen path is not valid text. Type the path instead.".into());
                }
            },
        }
    }
    fn reveal(&mut self, index: Index) {
        let open = self.revealed.is_some();
        self.conceal();
        if open || self.streamer || is_ssh_passphrase(&self.pages[index.0].schema.fields[index.1]) {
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
        crate::Processes::new().manifest(),
        crate::DevTools::default().manifest(),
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
            ("updates", |s| {
                s.page = s.page_index("updates");
                s.version = semver::Version::new(0, 2, 1);
            }),
            ("updates-long-version", |s| {
                s.page = s.page_index("updates");
                s.version =
                    semver::Version::parse("0.2.1-dev.18446744073709551615+linux.x86-64.20261219")
                        .unwrap();
            }),
            ("devtools", |s| s.page = s.page_index("devtools")),
            ("appearance", |s| s.page = s.page_index("appearance")),
            ("appearance-mixed", |s| {
                use crate::theme::{Appearance, ThemeId};
                s.sync_appearance(
                    Appearance {
                        theme: ThemeId::Swiss,
                        icon_set: Some(ThemeId::Graphite),
                    },
                    None,
                );
                s.gallery_focus = Some(appearance::GalleryFocus::Theme(ThemeId::Arcane));
                s.page = s.page_index("appearance");
            }),
            ("appearance-pinned", |s| {
                use crate::theme::{Appearance, ThemeId};
                s.sync_appearance(
                    Appearance {
                        theme: ThemeId::Arcane,
                        icon_set: Some(ThemeId::Arcane),
                    },
                    None,
                );
                s.page = s.page_index("appearance");
            }),
            ("appearance-pending", |s| {
                use crate::theme::{Appearance, ThemeId};
                s.page = s.page_index("appearance");
                s.gallery_focus = Some(appearance::GalleryFocus::Theme(ThemeId::Graphite));
                s.appearance_pending = Some(Appearance {
                    theme: ThemeId::Graphite,
                    icon_set: None,
                });
                s.begin_save(s.index("appearance", "theme"));
            }),
            ("appearance-error", |s| {
                use crate::theme::ThemeId;
                let config = Config::parse("[appearance]\ntheme='bogus'\nicon_set='swiss'");
                s.sync_appearance(config.appearance, store::broken(&config, "appearance"));
                s.gallery_focus = Some(appearance::GalleryFocus::Theme(ThemeId::Swiss));
                let index = s.index("appearance", "theme");
                let revision = s.begin_save(index);
                s.appearance_saved(
                    index,
                    revision,
                    Err("Settings worker unavailable".into()),
                    None,
                );
                s.page = s.page_index("appearance");
            }),
            ("devtools-key", |s| {
                s.page = s.page_index("devtools");
                let index = s.index("devtools", "ssh_key_path");
                let row = s.row(index);
                row.value = V::String("~/.ssh/fixture_key".into());
                row.edit.replace_text("~/.ssh/fixture_key");
                #[cfg(target_os = "macos")]
                {
                    s.row(s.index("devtools", "ssh_passphrase")).stored = true;
                }
            }),
            #[cfg(target_os = "macos")]
            ("devtools-passphrase", |s| {
                s.page = s.page_index("devtools");
                let index = s.index("devtools", "ssh_passphrase");
                let row = s.row(index);
                row.stored = true;
                row.editing = true;
                row.edit.replace_text("fixture passphrase");
            }),
            ("calendar", |s| {
                s.page = s.page_index("calendar");
                s.save(s.index("calendar", "enabled"), V::Bool(true));
            }),
            ("apps", |s| s.page = s.page_index("apps")),
            ("processes", |s| s.page = s.page_index("processes")),
            ("gif-disabled", |s| {
                s.page = s.page_index("gif");
                s.save(s.index("gif", "enabled"), V::Bool(false));
            }),
            ("hotkeys-no-gif", |s| {
                s.page = s.page_index("hotkeys");
                let mut manifests = s.manifests.clone();
                manifests.retain(|m| m.id.0 != "gif");
                s.refresh_commands(manifests, &Config::default());
            }),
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
            ("aws", |s| {
                s.page = s.page_index("aws");
                for (key, value) in [
                    ("start_url", "https://acme.awsapps.com/start"),
                    ("region", "us-east-1"),
                    ("default_console_region", "us-west-2"),
                ] {
                    s.row(s.index("aws", key)).edit = TextEdit::new(value);
                }
            }),
            ("github", |s| {
                s.page = s.page_index("github");
                s.row(s.index("github", "orgs")).entries =
                    vec![TextEdit::new("acme"), TextEdit::new("octo-labs")];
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
        .on_key_capture(|s, ev, tx| ui::record(s, ev, tx) || appearance::gallery_key(s, ev, tx))
        .on_focus(|s, focused, _| {
            if !focused {
                s.conceal();
                s.recording = None;
            }
        })
        .on_close(|s, tx| {
            // Blur before closing so refocusing the same tile fires its callback.
            if s.gallery_focus.is_some() {
                tx.blur();
            }
            s.leave()
        })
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
