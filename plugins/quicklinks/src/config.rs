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

// Replacement can run before the executor starts the queued job. Both paths
// can commit, but only the first runs the edit; the other waits for its result.
pub(super) struct Pending {
    path: std::path::PathBuf,
    index: usize,
    old: LinkSpec,
    next: Option<LinkSpec>,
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
                update_link(doc, self.index, &self.old, self.next.as_ref())
            })
        })
    }
}

pub(super) fn change(
    shared: &Arc<Mutex<Catalog>>,
    revision: u64,
    i: usize,
    next: Option<LinkSpec>,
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
    if revision != state.revision || i >= state.config.len() {
        return hud(STALE);
    }
    let edit = Arc::new(Pending {
        path,
        index: i,
        old: state.config[i].clone(),
        next,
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
                let effects = if let Some(link) = &edit.next {
                    state.config[i] = link.clone();
                    vec![Effect::Hud("Quicklink saved".into()), Effect::Close]
                } else {
                    state.config.remove(i);
                    vec![Effect::Hud("Quicklink deleted".into())]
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
        set(entry, "name", &link.name);
        set(entry, "url", &link.url);
        if link.keyword != old.keyword {
            if let Some(word) = &link.keyword {
                set(entry, "keyword", word);
            } else {
                entry.remove("keyword");
            }
        }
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
