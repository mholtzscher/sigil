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
        let mut manifest = Manifest::new(ID.0, "Sigil")
            .command(Command::view("settings", "Settings").icon(Icon::Symbol("settings")));
        for kind in crate::celebration::Kind::ALL {
            manifest = manifest.command(kind.spec());
        }
        manifest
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
pub(crate) const QUIT: &str = "\0sigil/quit";

pub(crate) fn project(on: bool, mut item: Item) -> Item {
    if on && let Some(label) = &item.sensitive {
        item.title = format!("{label} ••••••");
        item.icon = Icon::Symbol("private");
    }
    item
}

impl Shell {
    pub(crate) fn preview_key(&mut self, event: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
        use rune::{Key, Modifier, Mods};
        let Key::Modifier { modifier, pressed } = event.key else {
            return false;
        };
        // Rune suppresses repeated presses and infers releases on focus loss.
        if self.preview_hold.is_some() {
            self.cancel_preview_reveal();
            return true;
        }
        if pressed
            && matches!(modifier, Modifier::AltLeft | Modifier::AltRight)
            && !tx.key_inferred()
            && event.mods == Mods::ALT
            && self.visible
            && self.streamer
            && self.list.action.is_none()
            && self.query_mode != crate::navigation::QueryMode::Editor
            && let Some(frame) = self.stack.last()
            && frame.host.is_active()
            && frame.preview.as_ref().is_some_and(|p| p.hidden)
            && let Some(hit) = self.list.selected()
            && hit.data.sensitive.is_some()
        {
            self.preview_hold = Some(hit.item.clone());
            self.refresh_preview();
            return true;
        }
        false
    }

    pub(crate) fn cancel_preview_reveal(&mut self) {
        if self.preview_hold.take().is_some()
            && let Some(detail) = self.stack.last_mut().and_then(|f| f.preview.as_mut())
        {
            detail.mask();
        }
    }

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
        self.cancel_preview_reveal();
        let next = !self.streamer;
        if next {
            self.hide_reminder();
        }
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

    fn calendar_rows(&self) -> Vec<Hit> {
        self.calendar.as_ref().map_or_else(Vec::new, |calendar| {
            calendar.rows(&Query::new(&self.input.text))
        })
    }

    /// Always project from the original search snapshot, including on toggle and pop.
    pub(super) fn project_root(&mut self) {
        let mut hits = self.root_hits.clone();
        self.calendar_version = self.calendar.as_ref().map_or(0, |c| c.version());
        if !self.streamer {
            let meetings = self.calendar_rows();
            // An empty completed read also ends the cold-start window.
            if !self.calendar_interacted && (self.calendar_version > 0 || !meetings.is_empty()) {
                if !meetings.is_empty() {
                    self.list = Default::default();
                }
                self.calendar_interacted = true;
            }
            hits.splice(..0, meetings);
        }
        if self.streamer {
            for hit in &mut hits {
                if hit.data.sensitive.is_some() {
                    hit.data = project(true, (*hit.data).clone()).into();
                }
            }
        }
        // A calendar menu highlights a destination by its opaque payload,
        // so a refresh or reorder keeps the same choice, never the same index.
        let highlighted = self.list.action.and_then(|action| {
            let hit = self.list.selected()?;
            if hit.item.plugin != sigil_calendar::ID {
                return None;
            }
            match &hit.data.actions.iter().nth(action)?.run {
                Run::Plugin(payload) => Some((hit.item.clone(), payload.clone())),
                Run::Effect(_) => None,
            }
        });
        self.list.replace(hits);
        if let Some((item, payload)) = highlighted {
            self.list.action = match self.list.selected() {
                Some(hit) if hit.item == item => hit
                    .data
                    .actions
                    .iter()
                    .position(|action| matches!(&action.run, Run::Plugin(p) if *p == payload)),
                _ => None,
            };
        }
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
        assert_eq!(project(false, item.clone()).title, item.title);
        let safe = project(true, item);
        assert_eq!(safe.title, "Text ••••••");
        assert!(matches!(safe.icon, Icon::Symbol("private")));
        assert_eq!(safe.actions.iter().count(), 1);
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
