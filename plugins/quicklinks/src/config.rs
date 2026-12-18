use super::{Catalog, LinkSpec, hud};
use launcher_core::{Effect, Host, Outcome, write_atomic};
use std::{
    fs, io,
    path::Path,
    sync::{Arc, Mutex},
};
use toml_edit::{DocumentMut, Item, TableLike, Value};
use uuid::Uuid;

const STALE: &str = "config.toml changed — reopen the launcher";

pub(super) fn change(
    shared: &Arc<Mutex<Catalog>>,
    revision: u64,
    i: usize,
    next: Option<LinkSpec>,
    host: &Host,
) -> Outcome {
    let mut state = shared.lock().unwrap();
    if state.pending {
        return hud("Saving quicklink");
    }
    let Some(path) = state.path.clone() else {
        return hud("Read-only quicklink");
    };
    if revision != state.revision || i >= state.config.len() {
        return hud(STALE);
    }
    let old = state.config[i].clone();
    state.pending = true;
    drop(state);
    let shared = shared.clone();
    let worker = host.clone();
    host.spawn(move || {
        let result = rewrite(&path, i, &old, next.as_ref());
        let mut state = shared.lock().unwrap();
        state.pending = false;
        let effects = match result {
            Ok(()) => {
                let effects = if let Some(link) = next {
                    state.config[i] = link;
                    vec![Effect::Hud("Quicklink saved".into()), Effect::Close]
                } else {
                    state.config.remove(i);
                    vec![Effect::Hud("Quicklink deleted".into())]
                };
                state.revision += 1;
                state.publish(&worker);
                effects
            }
            Err(message) => vec![Effect::Hud(message)],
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

fn rewrite(path: &Path, i: usize, old: &LinkSpec, next: Option<&LinkSpec>) -> Result<(), String> {
    let error = |e: io::Error| format!("Cannot update config.toml: {e}");
    let path = path.canonicalize().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            STALE.to_owned()
        } else {
            error(e)
        }
    })?;
    let original = fs::read_to_string(&path).map_err(error)?;
    let mut doc = original.parse::<DocumentMut>().map_err(|_| STALE)?;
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
    // write_atomic creates a new inode. Stage it privately so restrictive modes
    // apply before the new file becomes visible at the config path.
    let permissions = fs::metadata(&path).map_err(error)?.permissions();
    let stage = path.with_file_name(format!(".quicklinks-{}", Uuid::new_v4()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&stage).map_err(error)?;
    let file = stage.join("config.toml");
    let result = (|| {
        // toml_edit emits LF between entries but may retain CRLF inside strings.
        let newline = if original
            .split_once('\n')
            .is_some_and(|(line, _)| line.ends_with('\r'))
        {
            "\r\n"
        } else {
            "\n"
        };
        let mut output = doc.to_string().lines().collect::<Vec<_>>().join(newline);
        if original.ends_with('\n') {
            output.push_str(newline);
        } else {
            output.truncate(output.trim_end_matches(['\r', '\n']).len());
        }
        write_atomic(&file, output.as_bytes()).map_err(error)?;
        fs::read_to_string(&file)
            .map_err(error)?
            .parse::<DocumentMut>()
            .map_err(|_| "Cannot update config.toml: invalid TOML after editing".to_owned())?;
        fs::set_permissions(&file, permissions).map_err(error)?;
        if fs::read_to_string(&path).map_err(error)? != original {
            return Err(STALE.to_owned());
        }
        fs::rename(&file, &path).map_err(error)
    })();
    let _ = fs::remove_file(file);
    let _ = fs::remove_dir(stage);
    result
}
