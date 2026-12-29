use crate::shell::{Shell, now};
use rune::{ClipboardContent, ClipboardImage, Tx};
use sigil_core::*;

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
        let sensitive = hit.data.sensitive.is_some();
        let config_error =
            item.plugin == PluginId("shell") && item.key.as_str().starts_with("config/");
        let suggested = hit.stratum == sigil_core::Stratum::Suggested;
        let root_query = self
            .stack
            .is_empty()
            .then(|| sigil_core::Query::new(&self.input.text));
        let run = action.run.clone();
        let action_count = hit.data.actions.len();
        let args = if self.stack.is_empty() && index == 0 && !hit.data.arguments.is_empty() {
            self.list.action = None;
            let Some(args) = self.try_take_inline_args(tx) else {
                return;
            };
            args
        } else {
            Vec::new()
        };
        self.begin_action();
        if item.plugin == sigil_calendar::ID {
            // A primary activation with no menu open only expands a
            // multi-link invite; launching waits for the chosen destination.
            // Non-plugin actions fail closed in open_meeting.
            let (destination_key, choose) = match &run {
                Run::Plugin(payload) => (
                    Some(ItemKey::from(&*payload.0)),
                    action_count > 1 && index == 0 && self.list.action.is_none(),
                ),
                Run::Effect(_) => (None, false),
            };
            return self.open_meeting(destination_key.as_ref(), choose, tx);
        }
        if item.plugin == crate::streamer::ID
            && let Run::Plugin(payload) = &run
        {
            self.list.action = None;
            match payload.0.as_ref() {
                crate::update::app::CHECK => return self.check_updates(true, tx),
                crate::update::app::RESTART => return self.restart_to_update(),
                crate::login::LOGIN => return self.login_job(true),
                _ => {}
            }
        }
        // Only the selected root command itself receives the captured query.
        let root_command =
            self.stack.is_empty() && matches!(run, Run::Effect(Effect::OpenCommand(_)));
        let mut root_generation = None;
        let outcome = match run {
            Run::Effect(e) => Outcome::Done(vec![e]),
            Run::Plugin(payload)
                if self.stack.is_empty()
                    && item.plugin == crate::streamer::ID
                    && payload.0.as_ref() == crate::streamer::QUIT =>
            {
                self.list.action = None;
                if let Some(handle) = &self.handle {
                    handle.request_quit();
                }
                return;
            }
            Run::Plugin(payload) => {
                if let Some(frame) = self.stack.last_mut() {
                    let outcome = frame.view.perform(payload, &frame.host);
                    self.refresh_active_view(tx);
                    outcome
                } else {
                    root_generation = self.registry.replacement_generation(item.plugin);
                    self.registry.perform_with_args(&item, payload, args)
                }
            }
        };
        if self.stack.is_empty()
            && !sensitive
            && !config_error
            && let Some(history) = &mut self.history
        {
            let query = (!suggested && !self.streamer)
                .then_some(root_query.as_ref())
                .flatten();
            history.record(&item, query, now());
            match history.pending_save() {
                Ok(save) => self.workers.spawn(Box::new(move || {
                    if let Err(e) = save.write() {
                        eprintln!("Cannot save Sigil history: {e}")
                    }
                })),
                Err(e) => eprintln!("Cannot serialize Sigil history: {e}"),
            }
        }
        self.list.action = None;
        match outcome {
            Outcome::Push(view) if self.stack.is_empty() => {
                self.push_frame(item.plugin, root_generation, view, tx)
            }
            other => {
                let query = root_command.then_some(root_query.as_ref()).flatten();
                self.finish_with_query(item.plugin, other, tx, query)
            }
        }
    }
    fn open_meeting(&mut self, key: Option<&ItemKey>, choose: bool, tx: &mut Tx) {
        const FAILURE: &str = "Couldn't open meeting";
        let generation = self.generation;
        self.list.action = None;
        if self.visible
            && self.stack.is_empty()
            && self.is_search_current()
            && !self.streamer
            && let Some(key) = key
            && let Some(calendar) = &self.calendar
            && let Some(url) = calendar.destination(key)
        {
            if choose {
                self.list.action = Some(0);
                return;
            }
            let Some(token) = self.begin_launcher_join(key) else {
                return;
            };
            let queued = tx.open_url_redacted_then(&url, move |s: &mut Shell, result, tx| {
                let opened = result.is_ok();
                #[cfg(test)]
                let opened = opened && !s.calendar_open_failure;
                s.complete_join(token, opened, tx);
                if !s.visible || s.generation != generation {
                    return;
                }
                if opened {
                    s.dismiss(tx);
                } else {
                    s.feedback(FAILURE.into(), Hide::Never, tx);
                }
            });
            if queued.is_ok() {
                return;
            }
            self.complete_join(token, false, tx);
        }
        self.feedback(FAILURE.into(), Hide::Never, tx);
    }

    /// Form submissions, actions and worker completions share dismissal and dispatch.
    pub fn finish(&mut self, plugin: PluginId, outcome: Outcome, tx: &mut Tx) {
        self.finish_with_query(plugin, outcome, tx, None)
    }

    fn finish_with_query(
        &mut self,
        plugin: PluginId,
        outcome: Outcome,
        tx: &mut Tx,
        root_query: Option<&Query>,
    ) {
        let effects = match outcome {
            Outcome::Done(effects) => effects,
            Outcome::Push(view) => return self.push(plugin, view, tx),
        };
        let mut pending = None;
        let mut hide = Hide::Never;
        let mut message = None;
        for effect in effects {
            if matches!(effect, Effect::Pop)
                && !self
                    .stack
                    .last()
                    .is_some_and(|frame| Some(frame.id) == self.action_frame)
            {
                continue;
            }
            pending.get_or_insert_with(|| self.hud.take().map_or(Hide::Never, |hud| hud.hide));
            let (dismiss, feedback) = apply(self, effect, tx, root_query);
            hide = hide.max(dismiss);
            message = feedback.or(message);
        }
        if hide == Hide::Now {
            self.dismiss(tx);
        }
        if let Some(message) = message {
            self.feedback(
                message.display(self.streamer),
                hide.max(pending.unwrap_or(Hide::Never)),
                tx,
            );
        }
    }
    /// Start the HUD lifetime when feedback becomes available.
    pub(super) fn feedback(&mut self, message: String, hide: Hide, tx: &mut Tx) {
        match destination(self.visible, self.toast.as_ref().map(|t| t.availability())) {
            Destination::Drop => return,
            Destination::Overlay => {
                if let Some(handle) = &self.toast {
                    crate::toast::Toast::show(handle, message);
                }
                return;
            }
            Destination::Panel => {}
        }
        let hide = self.hud.as_ref().map_or(hide, |hud| hide.max(hud.hide));
        let until = tx.clock() + 1.3;
        tx.wake_at(until);
        self.hud = Some(Hud {
            message,
            until,
            hide,
        });
    }
}

#[derive(PartialEq, Debug)]
enum Destination {
    Panel,
    Overlay,
    Drop,
}
fn destination(visible: bool, availability: Option<rune::Availability>) -> Destination {
    if visible {
        Destination::Panel
    } else if matches!(
        availability,
        Some(rune::Availability::Available | rune::Availability::Unknown)
    ) {
        Destination::Overlay
    } else {
        Destination::Drop
    }
}

// Resolve the message after all effects: the same batch can change streamer mode.
enum Message {
    Plain(String),
    Sensitive { text: String, masked: String },
}
impl Message {
    fn display(self, streamer: bool) -> String {
        match self {
            Self::Plain(text) => text,
            Self::Sensitive { text, masked } => {
                if streamer {
                    masked
                } else {
                    text
                }
            }
        }
    }
}
fn apply(
    shell: &mut Shell,
    effect: Effect,
    tx: &mut Tx,
    root_query: Option<&Query>,
) -> (Hide, Option<Message>) {
    match effect {
        Effect::EditInput => {
            shell.open_input_editor(tx);
            (Hide::Never, None)
        }
        Effect::ToggleStreamerMode => (Hide::Never, shell.toggle_streamer().map(Message::Plain)),
        Effect::SensitiveHud { text, masked } => {
            (Hide::Never, Some(Message::Sensitive { text, masked }))
        }
        Effect::Pop => {
            shell.pop(tx);
            (Hide::Never, None)
        }
        Effect::Close => (Hide::Now, None),
        Effect::Open(path) => (
            Hide::Now,
            tx.open_path(path)
                .err()
                .map(|e| Message::Plain(e.to_string())),
        ),
        Effect::OpenUrl(url) => (
            Hide::Now,
            tx.open_url(&url)
                .err()
                .map(|e| Message::Plain(e.to_string())),
        ),
        Effect::Reveal(path) => (
            Hide::Now,
            tx.reveal_path(path)
                .err()
                .map(|e| Message::Plain(e.to_string())),
        ),
        Effect::Copy(clip) => copy(shell, clip, tx, false),
        Effect::Paste(clip) => copy(shell, clip, tx, true),
        Effect::OpenCommand(cmd) => (
            Hide::Never,
            (!shell.open_command_with_query(cmd, root_query, tx))
                .then(|| Message::Plain("Command unavailable".into())),
        ),
        Effect::Hud(message) => (Hide::Never, Some(Message::Plain(message))),
    }
}
fn copy(shell: &mut Shell, clip: Clip, tx: &mut Tx, paste: bool) -> (Hide, Option<Message>) {
    let Some(content) = clipboard(clip) else {
        return (Hide::Never, Some(Message::Plain("Nothing to copy".into())));
    };
    let fallback = if paste && !shell.workers.fixture {
        crate::os::paste_fallback()
    } else {
        Some("Copied")
    };
    shell.write_clipboard(content, fallback, Hide::AfterHud, None, tx);
    match fallback {
        None => (Hide::Now, None),
        Some(_) => (Hide::Never, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hud_destination() {
        use rune::Availability::*;
        assert_eq!(destination(true, None), Destination::Panel);
        assert_eq!(destination(false, None), Destination::Drop);
        assert_eq!(destination(false, Some(Unavailable)), Destination::Drop);
        assert_eq!(destination(false, Some(Available)), Destination::Overlay);
    }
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
