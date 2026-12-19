//! The shell projects sensitive items into safe presentation data before
//! Rune sees them. Action payloads remain intact for Copy and Paste.
use crate::Shell;
use sigil_core::*;
use std::{fs, io, path::Path};

pub(crate) const ID: PluginId = PluginId("sigil");
const FLAG: &str = "streamer";

/// The shell's own catalog slot holds searchable commands.
pub(crate) struct Sigil;
impl Plugin for Sigil {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Sigil")
            .command(Command::view("settings", "Settings").icon(Icon::Symbol("settings")))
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
    .icon(sigil_core::Icon::Symbol("streamer"))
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
    write_atomic(&dir.join(FLAG), if on { b"on" } else { b"off" })
}

/// Reserved shell payload intercepted before plugin dispatch.
pub(crate) const REVEAL: &str = "\0sigil/reveal";
pub(crate) const QUIT: &str = "\0sigil/quit";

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
    /// Publish streamer, update, login and quit items together because publishing replaces the whole slot.
    pub(super) fn publish_sigil(&self) {
        let mut items = vec![toggle_item(self.streamer)];
        self.updates.append_items(&mut items);
        items.extend(self.login.item());
        items.push(
            Item::new(
                "quit",
                "Quit Sigil",
                Action::new("Quit", Payload(QUIT.into())),
            )
            .keyword("exit"),
        );
        self.registry.host(ID).publish(items);
    }
    /// Republish immediately; a stale catalog must never display sensitive root hits.
    pub fn toggle_streamer(&mut self) -> Option<String> {
        let next = !self.streamer;
        self.streamer = next;
        if let Some(desktop) = &self.desktop {
            desktop.streamer(next)
        }
        let failure = persist(&self.workers.data_dir(), next).err().map(|err| {
            eprintln!("Cannot save streamer preference: {err}");
            format!(
                "Streamer mode {} (not saved)",
                if next { "on" } else { "off" }
            )
        });
        self.publish_sigil();
        if self.stack.is_empty() {
            self.project_root();
            self.request();
        } else {
            self.refresh_view();
        }
        failure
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
