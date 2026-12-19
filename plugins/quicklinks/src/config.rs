use super::{Catalog, LinkSpec, hud};
use sigil_core::{Effect, Host, Outcome, config_file};
use std::sync::{Arc, Mutex};
use toml_edit::{DocumentMut, Item, TableLike, Value};

const STALE: &str = "config.toml changed — reopen Sigil";

#[derive(serde::Deserialize)]
struct FileSettings {
    #[serde(default)]
    plugins: Plugins,
}

#[derive(Default, serde::Deserialize)]
struct Plugins {
    #[serde(default)]
    quicklinks: super::Settings,
}

pub(super) fn read(path: &std::path::Path) -> Option<Vec<LinkSpec>> {
    let text = std::fs::read_to_string(path).ok()?;
    let settings: FileSettings = toml_edit::de::from_str(&text).ok()?;
    Some(settings.plugins.quicklinks.links)
}

pub(super) enum Change {
    Append(LinkSpec),
    Existing(usize, Option<LinkSpec>),
}
enum PendingChange {
    Append {
        count: usize,
        link: LinkSpec,
    },
    Existing {
        index: usize,
        old: LinkSpec,
        next: Option<LinkSpec>,
    },
}

// Replacement can run before the executor starts the queued job. Both paths
// can commit, but only the first runs the edit; the other waits for its result.
pub(super) struct Pending {
    path: std::path::PathBuf,
    change: PendingChange,
    #[cfg(test)]
    pub(super) gate: std::sync::OnceLock<super::reload_props::EditGate>,
    result: std::sync::OnceLock<Result<(), config_file::ConfigEditError>>,
}

impl Pending {
    pub(super) fn commit(&self) -> &Result<(), config_file::ConfigEditError> {
        #[cfg(test)]
        if let Some(gate) = self.gate.get() {
            gate.signal(super::reload_props::Event::Attempt);
        }
        self.result.get_or_init(|| {
            config_file::edit(&self.path, |doc| {
                #[cfg(test)]
                if let Some(gate) = self.gate.get() {
                    gate.pause();
                }
                match &self.change {
                    PendingChange::Append { count, link } => append(doc, *count, link),
                    PendingChange::Existing { index, old, next } => {
                        update_link(doc, *index, old, next.as_ref())
                    }
                }
            })
        })
    }
}

pub(super) fn change(
    shared: &Arc<Mutex<Catalog>>,
    revision: u64,
    change: Change,
    origin: super::Origin,
    host: &Host,
) -> Outcome {
    let mut state = shared.lock().unwrap();
    if state.stopped {
        return hud("Quicklinks reloaded");
    }
    if state.pending.is_some() {
        return hud("Saving quicklink");
    }
    let Some(path) = state.path.clone() else {
        return hud("Read-only quicklink");
    };
    if revision != state.revision {
        return hud(STALE);
    }
    let change = match change {
        Change::Append(link) => PendingChange::Append {
            count: state.config.len(),
            link,
        },
        Change::Existing(index, next) => {
            let Some(old) = state.config.get(index) else {
                return hud(STALE);
            };
            PendingChange::Existing {
                index,
                old: old.clone(),
                next,
            }
        }
    };
    let edit = Arc::new(Pending {
        path,
        change,
        #[cfg(test)]
        gate: Default::default(),
        result: Default::default(),
    });
    state.pending = Some(edit.clone());
    drop(state);
    let shared = shared.clone();
    let worker = host.clone();
    host.spawn(move || {
        let result = edit.commit();
        let mut state = shared.lock().unwrap();
        if state.stopped {
            return;
        }
        state.pending = None;
        let effects = match result {
            Ok(()) => {
                let effects = match &edit.change {
                    PendingChange::Append { link, .. } => {
                        state.config.push(link.clone());
                        origin.saved()
                    }
                    PendingChange::Existing {
                        index: i,
                        next: Some(link),
                        ..
                    } => {
                        state.config[*i] = link.clone();
                        origin.saved()
                    }
                    PendingChange::Existing {
                        index: i,
                        next: None,
                        ..
                    } => {
                        state.config.remove(*i);
                        super::deleted()
                    }
                };
                state.revision += 1;
                state.publish(&worker);
                effects
            }
            Err(error) => vec![Effect::Hud(error.to_string())],
        };
        drop(state);
        worker.emit(effects);
    });
    Outcome::Done(vec![])
}

fn set(entry: &mut dyn TableLike, key: &str, value: &str) {
    if let Some(existing) = entry.get_mut(key).and_then(Item::as_value_mut) {
        if existing.as_str() != Some(value) {
            let decor = existing.decor().clone();
            *existing = Value::from(value);
            *existing.decor_mut() = decor;
        }
    } else {
        entry.insert(key, toml_edit::value(value));
    }
}

fn update_link(
    doc: &mut DocumentMut,
    i: usize,
    old: &LinkSpec,
    next: Option<&LinkSpec>,
) -> Result<(), String> {
    let links = doc
        .get_mut("plugins")
        .and_then(|v| v.get_mut("quicklinks"))
        .and_then(|v| v.get_mut("links"))
        .ok_or(STALE)?;
    let entry = links
        .get_mut(i)
        .and_then(Item::as_table_like_mut)
        .ok_or(STALE)?;
    if entry.get("name").and_then(Item::as_str) != Some(&old.name)
        || entry.get("url").and_then(Item::as_str) != Some(&old.url)
    {
        return Err(STALE.into());
    }
    if let Some(link) = next {
        write_link(entry, link);
    } else if let Some(array) = links.as_array_mut() {
        let removed = array.remove(i);
        if let Some(prefix) = removed
            .decor()
            .prefix()
            .and_then(|p| p.as_str())
            .filter(|p| p.contains('#'))
        {
            if let Some(value) = array.get_mut(i) {
                let rest = value
                    .decor()
                    .prefix()
                    .and_then(|p| p.as_str())
                    .unwrap_or("");
                let combined = format!("{prefix}{rest}");
                value.decor_mut().set_prefix(combined);
            } else {
                array.set_trailing(format!(
                    "{prefix}{}",
                    array.trailing().as_str().unwrap_or("")
                ));
            }
        }
    } else {
        let tables = links.as_array_of_tables_mut().ok_or(STALE)?;
        let prefix = tables
            .get(i)
            .and_then(|t| t.decor().prefix())
            .and_then(|p| p.as_str())
            .unwrap_or("")
            .to_owned();
        tables.remove(i);
        if prefix.contains('#') {
            if let Some(table) = tables.get_mut(i) {
                let rest = table
                    .decor()
                    .prefix()
                    .and_then(|p| p.as_str())
                    .unwrap_or("");
                let combined = format!("{prefix}{rest}");
                table.decor_mut().set_prefix(combined);
            } else {
                doc.set_trailing(format!("{prefix}{}", doc.trailing().as_str().unwrap_or("")));
            }
        }
    }
    Ok(())
}

fn write_link(entry: &mut dyn TableLike, link: &LinkSpec) {
    set(entry, "name", &link.name);
    set(entry, "url", &link.url);
    for (key, value) in [("keyword", &link.keyword), ("icon", &link.icon)] {
        if let Some(value) = value {
            set(entry, key, value);
        } else {
            entry.remove(key);
        }
    }
}
fn append(doc: &mut DocumentMut, count: usize, link: &LinkSpec) -> Result<(), String> {
    let mut parent = doc.as_table_mut() as &mut dyn TableLike;
    for key in ["plugins", "quicklinks"] {
        if !parent.contains_key(key) {
            let mut table = toml_edit::Table::new();
            table.set_implicit(true);
            parent.insert(key, Item::Table(table));
        }
        parent = parent
            .get_mut(key)
            .and_then(Item::as_table_like_mut)
            .ok_or(STALE)?;
    }
    if !parent.contains_key("links") {
        parent.insert("links", Item::ArrayOfTables(Default::default()));
    }
    let links = parent.get_mut("links").ok_or(STALE)?;

    if let Some(array) = links.as_array_mut() {
        if array.len() != count {
            return Err(STALE.into());
        }
        let mut entry = toml_edit::InlineTable::new();
        write_link(&mut entry, link);
        entry.fmt();
        // Repeat the indentation without duplicating comments attached to the last link.
        if let Some(prefix) = count
            .checked_sub(1)
            .and_then(|i| array.get(i))
            .and_then(|v| v.decor().prefix())
            .and_then(|p| p.as_str())
            && let Some((_, indent)) = prefix.rsplit_once('\n')
        {
            entry.decor_mut().set_prefix(format!("\n{indent}"));
            array.push_formatted(Value::InlineTable(entry));
        } else {
            array.push(entry);
        }
    } else {
        let tables = links.as_array_of_tables_mut().ok_or(STALE)?;
        if tables.len() != count {
            return Err(STALE.into());
        }
        let mut entry = toml_edit::Table::new();
        write_link(&mut entry, link);
        tables.push(entry);
    }
    Ok(())
}
