use sigil_core::{Action, Clip, Effect, Icon, Item, Payload, Shortcut};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

fn copy_path(path: &str) -> Action {
    Action::new("Copy Path", Effect::Copy(Clip::text(path))).shortcut(Shortcut("cmd+shift+c"))
}

fn entries(dir: &Path) -> impl Iterator<Item = fs::DirEntry> + use<> {
    fs::read_dir(dir).into_iter().flatten().flatten()
}

fn push_bundle(path: &Path, seen: &mut HashSet<PathBuf>, items: &mut Vec<Item>) {
    if !path.is_dir() || !seen.insert(path.to_path_buf()) {
        return;
    }
    let (Some(key), Some(title)) = (path.to_str(), path.file_stem().and_then(|s| s.to_str()))
    else {
        return;
    };
    items.push(
        Item::new(
            key,
            title,
            Action::new("Open", Effect::Open(path.to_path_buf())),
        )
        .icon(Icon::App(path.to_path_buf()))
        .action(
            Action::new("Show in Finder", Effect::Reveal(path.to_path_buf()))
                .shortcut(Shortcut("cmd+enter")),
        )
        .action(copy_path(key)),
    );
}

pub(crate) fn bundles(roots: &[PathBuf]) -> Vec<Item> {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut pending: Vec<_> = roots.iter().rev().cloned().collect();
    while let Some(dir) = pending.pop() {
        if dir.extension().is_some_and(|ext| ext == "app") {
            push_bundle(&dir, &mut seen, &mut items);
            continue;
        }
        for entry in entries(&dir) {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "app") {
                push_bundle(&path, &mut seen, &mut items);
            } else if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(path);
            }
        }
    }
    items
}

pub(crate) fn desktop_id(root: &Path, path: &Path) -> Option<String> {
    Some(
        path.strip_prefix(root)
            .ok()?
            .to_str()?
            .replace(std::path::MAIN_SEPARATOR, "-"),
    )
}

pub(crate) fn desktops(roots: &[PathBuf]) -> Vec<Item> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        let mut pending = vec![root.clone()];
        while let Some(dir) = pending.pop() {
            for entry in entries(&dir) {
                let path = entry.path();
                // Never recurse through symlinks; linked desktop files are common.
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    pending.push(path);
                } else if path.extension().is_some_and(|ext| ext == "desktop")
                    && path.is_file()
                    && let Some(id) = desktop_id(root, &path)
                    // Hidden overrides must also mask lower-priority entries.
                    && seen.insert(id.clone())
                    && let Ok(text) = fs::read_to_string(&path)
                    && let Some(item) = desktop(id, &path, &text)
                {
                    items.push(item);
                }
            }
        }
    }
    items
}

pub(crate) fn desktop(id: String, path: &Path, text: &str) -> Option<Item> {
    if text.contains('\0') {
        return None;
    }
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'));
    if lines.next()? != "[Desktop Entry]" {
        return None;
    }
    let mut fields = HashMap::new();
    for line in lines.take_while(|line| !line.starts_with('[')) {
        let (key, value) = line.split_once('=')?;
        if key.trim().is_empty() || fields.insert(key.trim(), value.trim()).is_some() {
            return None;
        }
    }
    let get = |key: &str| fields.get(key).copied().filter(|s| !s.is_empty());
    if get("Type")? != "Application"
        || ["Hidden", "NoDisplay"]
            .iter()
            .any(|k| get(k).is_some_and(|v| v.eq_ignore_ascii_case("true")))
    {
        return None;
    }
    let path = path.to_str()?;
    let mut item = Item::new(id, get("Name")?, Action::new("Open", Payload(path.into())))
        .action(copy_path(path));
    item.subtitle = get("GenericName").map(String::from);
    if let Some(words) = get("Keywords") {
        item.keywords.extend(
            words
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from),
        );
    }
    if let Some(exec) = get("Exec") {
        let program = match exec.strip_prefix('"') {
            Some(rest) => rest.split_once('"')?.0,
            None => exec.split_whitespace().next()?,
        };
        item = item.keyword(Path::new(program).file_name()?.to_str()?);
    }
    item.icon = match get("Icon") {
        Some(icon) if Path::new(icon).is_absolute() => Icon::File(icon.into()),
        Some(icon) => Icon::Themed(icon.into()),
        None => Icon::Symbol("app"),
    };
    Some(item)
}
