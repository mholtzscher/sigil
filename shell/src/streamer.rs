//! The shell projects sensitive items into safe presentation data before
//! Rune sees them. Action payloads remain intact for Copy and Paste.
use crate::Shell;
use launcher_core::*;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub(crate) const ID: PluginId = PluginId("launcher");
const FLAG: &str = "streamer";

/// The shell's own catalog slot holds preferences that can be searched.
pub(crate) struct Launcher;
impl Plugin for Launcher {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Launcher")
    }
}

fn toggle_item(on: bool) -> Item {
    let title = if on {
        "Turn Streamer Mode Off"
    } else {
        "Turn Streamer Mode On"
    };
    Item::new(
        "streamer",
        title,
        Action::new(title, Effect::ToggleStreamerMode),
    )
    .keyword("streamer")
    .keyword("privacy")
    .keyword("mask")
    .keyword("screen share")
}

/// Fail closed on unreadable settings; only a missing flag means first launch.
pub(crate) fn load(dir: &Path) -> bool {
    match fs::read(dir.join(FLAG)) {
        Ok(bytes) => bytes != b"off",
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}
fn persist(dir: &Path, on: bool) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(if on { b"on" } else { b"off" })?;
    file.persist(dir.join(FLAG))?;
    Ok(())
}

/// Reserved shell payload intercepted before plugin dispatch.
pub(crate) const REVEAL: &str = "\0launcher/reveal";

pub(crate) fn masked(on: bool, item: &Item, revealed: bool) -> bool {
    on && item.sensitive.is_some() && !revealed
}

/// Reveal is the final action on the shell's copy, never on the plugin's original item.
pub(crate) fn project(on: bool, mut item: Item, revealed: bool) -> Item {
    if masked(on, &item, revealed) {
        item.title = format!("{} ••••••", item.sensitive.as_deref().unwrap_or_default());
        item.icon = Icon::Symbol("private");
    }
    if on && item.sensitive.is_some() {
        item = item.action(
            Action::new("Reveal", Payload(REVEAL.into())).shortcut(Shortcut("cmd+shift+r")),
        );
    }
    item
}

impl Shell {
    /// Replace only the launcher-owned slot when restoring a preference or toggling it.
    pub(super) fn publish_streamer(&self) {
        self.registry
            .host(ID)
            .publish(vec![toggle_item(self.streamer)]);
    }
    /// Republish immediately; a stale catalog must never display sensitive root hits.
    pub fn toggle_streamer(&mut self) -> String {
        let next = !self.streamer;
        if let Err(err) = persist(&self.workers.data_dir(), next) {
            eprintln!("Cannot save streamer preference: {err}");
            return "Could not save streamer mode".into();
        }
        self.streamer = next;
        self.publish_streamer();
        if self.stack.is_empty() {
            self.project_root();
            self.request();
        } else {
            self.refresh_view();
        }
        format!("Streamer mode {}", if next { "on" } else { "off" })
    }

    /// Always project from the original search snapshot, including on toggle and pop.
    pub(super) fn project_root(&mut self) {
        let mut hits = self.root_hits.clone();
        if self.streamer {
            for hit in &mut hits {
                if hit.data.sensitive.is_some() {
                    hit.data = project(
                        true,
                        (*hit.data).clone(),
                        self.revealed_root.contains(&hit.item),
                    )
                    .into();
                }
            }
        }
        self.list.replace(hits);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privacy_projection() {
        let item = toggle_item(false)
            .sensitive("Text")
            .icon(Icon::File("secret.png".into()));
        assert!(masked(true, &item, false));
        assert!(!masked(false, &item, false));
        assert!(!masked(true, &item, true));
        assert!(!masked(true, &toggle_item(true), false));
        let safe = project(true, item.clone(), false);
        assert_eq!(safe.title, "Text ••••••");
        assert!(matches!(safe.icon, Icon::Symbol("private")));
        assert_eq!(safe.actions.iter().last().unwrap().title, "Reveal");
    }
    #[test]
    fn persistent_preference_and_title() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!load(dir.path()));
        for (on, title) in [
            (true, "Turn Streamer Mode Off"),
            (false, "Turn Streamer Mode On"),
        ] {
            persist(dir.path(), on).unwrap();
            assert_eq!(load(dir.path()), on);
            assert_eq!(toggle_item(on).title, title);
        }
    }
}
