use crate::shell::{Shell, now};
use launcher_core::*;
use rune::{ClipboardContent, ClipboardImage, Tx};

/// Declaration order defines precedence when one action returns several effects.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Hide {
    Never,
    AfterHud,
    Now,
}

/// Transient feedback measured against Rune’s monotonic frame clock.
pub(crate) struct Hud {
    pub message: String,
    pub until: f64,
    pub hide: Hide,
}

fn clipboard(clip: Clip) -> Option<ClipboardContent> {
    let plain = clip.text.is_some();
    let mut content = clip
        .text
        .map(ClipboardContent::new)
        .unwrap_or_default()
        .with_files(clip.files);
    if let Some(html) = clip.html {
        content = content.with_html(html)
    }
    if let Some(url) = clip.url {
        content = content.with_url(url)
    }
    if let Some(image) = clip.image_png.and_then(ClipboardImage::from_png) {
        content = content.with_image(image)
    }
    for (mime, data) in clip.custom {
        content = content.with_type(mime, data.to_vec())
    }
    // Rune suppresses empty plain text beside rich forms. Skip absent data entirely.
    (plain || content.is_rich()).then_some(content)
}

impl Shell {
    /// Record usage once per action regardless of the number of effects.
    pub fn execute(&mut self, index: usize, tx: &mut Tx) {
        let Some(hit) = self.list.selected() else {
            return;
        };
        let Some(action) = hit.data.actions.iter().nth(index) else {
            return;
        };
        let item = hit.item.clone();
        if self.streamer
            && hit.data.sensitive.is_some()
            && matches!(&action.run,Run::Plugin(payload) if payload.0.as_ref()==crate::streamer::REVEAL)
        {
            self.list.action = None;
            if let Some(frame) = self.stack.last_mut() {
                frame.revealed.insert(item.key);
                self.refresh_view();
            } else {
                self.revealed_root.insert(item);
                self.project_root();
            }
            return;
        }
        let outcome = match action.run.clone() {
            Run::Effect(e) => Outcome::Done(vec![e]),
            Run::Plugin(payload) => {
                if let Some(frame) = self.stack.last_mut() {
                    let outcome = frame.view.perform(payload, &frame.host);
                    self.refresh_view();
                    outcome
                } else {
                    self.registry.perform(&item, payload)
                }
            }
        };
        if self.stack.is_empty()
            && let Some(history) = &mut self.history
        {
            history.record(&item, now());
            match history.pending_save() {
                Ok(save) => self.workers.spawn(Box::new(move || {
                    if let Err(e) = save.write() {
                        eprintln!("Cannot save launcher history: {e}")
                    }
                })),
                Err(e) => eprintln!("Cannot serialize launcher history: {e}"),
            }
        }
        self.list.action = None;
        let effects = match outcome {
            Outcome::Done(effects) => effects,
            Outcome::Push(view) => return self.push(item.plugin, view, tx),
        };
        self.hud = None;
        let mut hide = Hide::Never;
        let mut message = None;
        for effect in effects {
            let (dismiss, feedback) = apply(self, effect, tx);
            hide = hide.max(dismiss);
            message = feedback.or(message);
        }
        if hide == Hide::Now {
            self.hide(tx)
        } else if let Some(message) = message {
            self.feedback(message, hide, tx);
        }
    }
    /// Start the HUD lifetime when feedback becomes available.
    pub(super) fn feedback(&mut self, message: String, hide: Hide, tx: &mut Tx) {
        let until = tx.clock() + 1.3;
        tx.wake_at(until);
        self.hud = Some(Hud {
            message,
            until,
            hide,
        });
    }
}

fn apply(shell: &mut Shell, effect: Effect, tx: &mut Tx) -> (Hide, Option<String>) {
    match effect {
        Effect::ToggleStreamerMode => (Hide::Never, Some(shell.toggle_streamer())),
        Effect::Close => (Hide::Now, None),
        Effect::Open(path) => (Hide::Now, tx.open_path(path).err().map(|e| e.to_string())),
        Effect::OpenUrl(url) => (Hide::Now, tx.open_url(&url).err().map(|e| e.to_string())),
        Effect::Reveal(path) => (Hide::Now, tx.reveal_path(path).err().map(|e| e.to_string())),
        Effect::Copy(clip) => copy(shell, clip, tx, false),
        Effect::Paste(clip) => copy(shell, clip, tx, true),
        Effect::OpenCommand(cmd) => (
            Hide::Never,
            (!shell.open_command(cmd, tx)).then(|| "Command unavailable".into()),
        ),
        Effect::Hud(message) => (Hide::Never, Some(message)),
    }
}
fn copy(shell: &mut Shell, clip: Clip, tx: &mut Tx, paste: bool) -> (Hide, Option<String>) {
    let Some(content) = clipboard(clip) else {
        return (Hide::Never, Some("Nothing to copy".into()));
    };
    let fallback = if paste && !shell.workers.fixture {
        crate::os::paste_fallback()
    } else {
        Some("Copied")
    };
    shell.write_clipboard(content, fallback, tx);
    match fallback {
        None => (Hide::Now, None),
        Some(_) => (Hide::Never, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rich_only_clip_does_not_offer_text() {
        let content = clipboard(Clip {
            files: vec!["/some/file".into()],
            ..Default::default()
        })
        .unwrap();
        assert!(!content.has_plain());
        assert!(clipboard(Clip::default()).is_none());
        assert!(clipboard(Clip::text("")).unwrap().has_plain());
    }
}
