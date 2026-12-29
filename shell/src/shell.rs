use crate::{
    effects::{Hide, Hud},
    fixture,
    navigation::{InputSource, Layout, QueryMode},
    services::Workers,
    state::Selection,
};
use rune::{
    Align, AppHandle, Chord, DisplayTarget, ImageCache, KeyEvent, KeyModifierState, KeyPlatform,
    OverlayPlacement, PhysicalKeyCode, ScreenEdge, TextEdit, Tx, Waker,
};
use sigil_core::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

/// A catalog refresh leaves the displayed query current. Only edits defer keyboard actions.
enum SearchState {
    Current,
    Edited,
    Submit,
    FocusArgs,
    Shortcut(ShortcutKey),
}

/// Preserve the same layout and modifier context that Rune's Chord::matches_tx uses.
/// A later poll transaction no longer carries the original keyboard event.
pub(crate) struct ShortcutKey {
    event: KeyEvent,
    base: Option<char>,
    physical: Option<PhysicalKeyCode>,
    modifiers: KeyModifierState,
    platform: KeyPlatform,
}

impl ShortcutKey {
    pub(crate) fn capture(event: &KeyEvent, tx: &Tx) -> Self {
        Self {
            event: event.clone(),
            base: tx.key_base(),
            physical: tx.physical_key(),
            modifiers: tx.key_modifier_state(),
            platform: tx.key_platform(),
        }
    }

    pub(crate) fn matches(&self, spec: &str) -> bool {
        let chord = |s: &str| {
            Chord::parse(s).is_ok_and(|c| {
                c.matches_with(
                    &self.event,
                    self.base,
                    self.physical,
                    Some(self.modifiers),
                    self.platform,
                )
            })
        };
        chord(spec)
            || spec
                .strip_prefix("cmd+")
                .is_some_and(|suffix| chord(&format!("mod+{suffix}")))
    }
}

/// UI-thread owner of the panel, plugin registry and current search generation.
pub(crate) struct Shell {
    pub generation: u64,
    pub(super) next_frame_id: u64,
    pub(super) action_frame: Option<u64>,
    pub streamer: bool,
    pub(crate) calendar: Option<Arc<crate::calendar::Calendar>>,
    pub(crate) calendar_version: u64,
    pub(crate) calendar_interacted: bool,
    pub(crate) reminders: crate::reminders::Reminders,
    pub(crate) reminder_fixture: Option<(crate::calendar::Reminder, bool, bool)>,
    pub(crate) reminder_page: usize,
    /// Fixture-only toast body rendered by the panel; real toasts use the overlay.
    pub(crate) toast_fixture: Option<String>,
    /// Fixture scenes only: root results keep just the fixture plugin's own
    /// rows, dropping the shell's Quit/Streamer items added by setup.
    pub(crate) fixture_rows_only: bool,
    pub(crate) popup: Option<rune::OverlayHandle<crate::popup::Popup>>,
    #[cfg(test)]
    pub(crate) calendar_open_failure: bool,
    pub updates: crate::update::app::Updates,
    pub login: crate::login::Login,
    pub root_hits: Vec<Hit>,
    pub preview_hold: Option<ItemRef>,
    pub seed: Option<fn(&Self)>,
    pub capture: crate::capture::Capture,
    pub desktop: Option<crate::settings::Desktop>,
    pub capture_enabled: bool,
    pub stack: Vec<crate::navigation::Frame>,
    pub input: TextEdit,
    pub inline_args: Option<crate::inline_args::InlineArgs>,
    pub query_mode: QueryMode,
    pub chip_input: TextEdit,
    pub list: Selection,
    pub symbols: crate::symbols::Symbols,
    pub appearance: crate::theme::Appearance,
    pub favicons: crate::favicon::Favicons,
    pub icon_scene: bool,
    pub icons: Option<ImageCache>,
    images_changed: Arc<AtomicBool>,
    pub visible: bool,
    pub toast: Option<rune::OverlayHandle<crate::toast::Toast>>,
    pub celebration: Option<rune::OverlayHandle<crate::celebration::Celebration>>,
    pub hud: Option<Hud>,
    pub registry: Arc<Registry>,
    pub history: Option<Frecency>,
    pub(crate) handle: Option<AppHandle<Self>>,
    pub workers: Arc<Workers>,
    pending: SearchState,
    search: Latest<(bool, Vec<Hit>)>,
    version: u64,
    errors: Vec<Hit>,
    appearance_warning: Option<String>,
}

/// Unix seconds shared by usage recording and ranking.
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Shell {
    /// A handle-less fixture never reads or saves desktop history.
    pub fn new(
        handle: Option<AppHandle<Self>>,
        plugins: Vec<Arc<dyn Plugin>>,
        errors: Vec<String>,
    ) -> Self {
        let fixture = handle.is_none();
        let workers = Arc::new(Workers {
            fixture,
            fixture_clipboard: fixture.then(rune::clipboard::memory),
            sandbox: fixture.then(|| {
                tempfile::tempdir().unwrap_or_else(|err| {
                    eprintln!("Cannot isolate headless fixture data: {err}");
                    std::process::exit(1)
                })
            }),
            ..Default::default()
        });
        Self::with_workers(handle, plugins, errors, workers)
    }
    pub(crate) fn with_workers(
        handle: Option<AppHandle<Self>>,
        plugins: Vec<Arc<dyn Plugin>>,
        errors: Vec<String>,
        workers: Arc<Workers>,
    ) -> Self {
        let fixture = workers.fixture;
        let registry =
            Registry::new(plugins, workers.clone()).expect("built-in plugin IDs must be unique");
        let search = registry.host(PluginId("shell")).latest();
        let history = (!fixture).then(|| Frecency::load(workers.data_dir().join("frecency.json")));
        let mut input = empty_bar();
        input.focused = true;
        let errors = Self::error_hits(errors);
        Self {
            generation: 0,
            next_frame_id: 0,
            action_frame: None,
            root_hits: vec![],
            calendar: None,
            calendar_version: 0,
            calendar_interacted: false,
            reminders: Default::default(),
            reminder_fixture: None,
            reminder_page: 0,
            toast_fixture: None,
            fixture_rows_only: false,
            popup: None,
            #[cfg(test)]
            calendar_open_failure: false,
            preview_hold: Default::default(),
            updates: crate::update::app::Updates::new(fixture),
            login: Default::default(),
            streamer: crate::streamer::load(&workers.data_dir()),
            seed: None,
            capture: Default::default(),
            desktop: None,
            capture_enabled: true,
            stack: vec![],
            input,
            inline_args: None,
            query_mode: QueryMode::Bar,
            chip_input: empty_bar(),
            list: Selection::default(),
            symbols: Default::default(),
            appearance: Default::default(),
            favicons: Default::default(),
            icon_scene: false,
            icons: None,
            images_changed: Default::default(),
            visible: fixture,
            toast: None,
            celebration: None,
            hud: None,
            registry: Arc::new(registry),
            history,
            handle,
            workers,
            search,
            pending: SearchState::Current,
            version: 0,
            errors,
            appearance_warning: None,
        }
    }
    fn diagnostic_hit(key: String, message: String) -> Hit {
        let data = Item::new(
            key,
            message.clone(),
            Action::new("Show Error", Effect::Hud(message)),
        )
        .icon(sigil_core::Icon::Symbol("warning"))
        .subtitle("config.toml");
        Hit {
            item: ItemRef {
                plugin: PluginId("shell"),
                key: data.key.clone(),
            },
            data: Arc::new(data),
            stratum: Stratum::Normal,
            score: i64::MAX,
        }
    }
    fn error_hits(errors: Vec<String>) -> Vec<Hit> {
        errors
            .into_iter()
            .enumerate()
            .map(|(i, message)| Self::diagnostic_hit(format!("config/{i}"), message))
            .collect()
    }
    fn warning_hit(message: String) -> Hit {
        Self::diagnostic_hit("config/appearance".into(), message)
    }
    /// Replace the config diagnostics, keeping any appearance warning alive
    /// exactly once even when the new list already carries its text.
    pub(crate) fn set_errors(&mut self, errors: Vec<String>) {
        let warning = self.appearance_warning().map(str::to_owned);
        let errors: Vec<String> = errors
            .into_iter()
            .filter(|e| warning.as_deref() != Some(e.as_str()))
            .collect();
        self.errors = Self::error_hits(errors);
        if let Some(message) = warning {
            self.errors.push(Self::warning_hit(message));
        }
    }
    /// Diagnostic titles currently held, in display order (tests).
    #[cfg(test)]
    pub(crate) fn diagnostics(&self) -> Vec<String> {
        self.errors.iter().map(|h| h.data.title.clone()).collect()
    }
    pub(crate) fn appearance_warning(&self) -> Option<&str> {
        self.appearance_warning.as_deref()
    }
    /// Apply a saved or reloaded appearance without touching the query,
    /// selection, scroll, menus, privacy state or in-flight search. Installed
    /// overlays are restyled in place (never re-shown), keeping their
    /// messages, deadlines and callbacks; hidden ones use it next time.
    pub fn apply_appearance(&mut self, value: crate::theme::Appearance) {
        self.appearance = value;
        if let Some(popup) = &self.popup {
            crate::popup::Popup::set_theme(popup, value.theme);
        }
        if let Some(toast) = &self.toast {
            crate::toast::Toast::set_theme(toast, value.theme);
        }
    }
    /// Show or clear the [appearance] config warning without disturbing
    /// other diagnostics. An unchanged warning is a no-op (no re-search);
    /// a change syncs the root projection directly, with no registry work.
    pub(crate) fn set_appearance_warning(&mut self, warning: Option<String>) {
        if warning == self.appearance_warning {
            return;
        }
        let old = self.appearance_warning.take();
        // Only actual shell diagnostics are warning hits: an ordinary item
        // from any plugin (or a non-config shell item) that happens to share
        // the warning's title or key is never removed.
        let is_warning = |hit: &Hit| {
            hit.item.plugin == PluginId("shell")
                && hit.item.key.as_str().starts_with("config/")
                && (hit.item.key.as_str() == "config/appearance"
                    || old.as_deref() == Some(hit.data.title.as_str())
                    || warning.as_deref() == Some(hit.data.title.as_str()))
        };
        self.errors.retain(|hit| !is_warning(hit));
        self.root_hits.retain(|hit| !is_warning(hit));
        if let Some(message) = &warning {
            let hit = Self::warning_hit(message.clone());
            self.errors.push(hit.clone());
            self.root_hits.push(hit);
        }
        self.appearance_warning = warning;
        if self.stack.is_empty() {
            self.project_root();
        }
    }
    pub(crate) fn setup_images(&mut self, redraw: Waker) {
        // Decodes can change preview aspect ratios without a plugin snapshot change.
        let dirty = self.images_changed.clone();

        self.icons = Some(ImageCache::new(Arc::new(move || {
            dirty.store(true, Ordering::Relaxed);
            redraw();
        })));
    }
    /// Connect the waker before any plugin can publish.
    pub fn setup(&mut self, wake: Waker) {
        self.setup_images(wake.clone());
        let _ = self.workers.wake.set(wake);
        self.registry.start();
        self.publish_sigil();
        self.start_updates();
        self.login_job(false);
        if let Some(seed) = self.seed.take() {
            seed(self);
        }
        if let Some(handle) = self.handle.clone() {
            handle.update(|s, _| {
                if let (Some(desktop), Some(handle)) = (&mut s.desktop, s.handle.clone()) {
                    desktop.start(handle, s.registry.clone())
                }
            });
        }
        self.request();
        let _ = self.collect(None);
    }
    /// Record a real activation before dispatch so spawned work inherits its generation.
    pub fn begin_action(&mut self) {
        self.calendar_interacted = true;
        self.cancel_preview_reveal();
        self.action_frame = self.stack.last().map(|frame| frame.id);
        self.generation = self.generation.wrapping_add(1);
        self.workers
            .last_action
            .store(self.generation, Ordering::Relaxed);
    }
    /// Notify subscribers for every presentation of the panel.
    pub fn shown(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(toast) = &self.toast {
            crate::toast::Toast::dismiss(toast);
        }
        self.hide_reminder();
        self.visible = true;
        self.inline_args = None;
        self.chip_input.focused = matches!(self.query_mode, QueryMode::Chip { .. });
        self.input.focused = !self.chip_input.focused;
        self.registry.dispatch(&Event::PanelShown);
        self.calendar_interacted = self.calendar.is_none() || self.streamer;
        if self.stack.is_empty() && self.calendar.is_some() {
            self.project_root();
        }
    }
    /// Place the panel before requesting native activation.
    pub fn toggle(&mut self, tx: &mut Tx) {
        if self.visible {
            return self.hide(tx);
        }
        self.open_launcher(tx);
    }
    /// Open the launcher for a manual open or tray activation. When hidden
    /// this is exactly a toggle-on; when already visible it only
    /// focuses/activates, leaving any search, input and generation intact.
    pub(crate) fn open_launcher(&mut self, tx: &mut Tx) {
        if self.visible {
            self.focus_and_activate(tx);
            return;
        }
        self.show(tx);
        self.request();
    }
    /// A command shortcut always opens a fresh view above a clean root.
    pub fn show_command(&mut self, cmd: CommandRef, tx: &mut Tx) {
        if cmd == crate::settings::COMMAND {
            self.open_settings(tx);
            return;
        }
        // A celebration hotkey fires the effect directly, bypassing the panel.
        if self.celebrate_command(&cmd, tx) {
            return;
        }
        self.reset();
        self.show(tx);
        self.begin_action();
        self.open_command(cmd, tx);
        if self.stack.is_empty() {
            self.request();
        }
    }
    fn show(&mut self, tx: &mut Tx) {
        if !self.visible {
            self.shown();
        } else {
            // A command hotkey can replace an already visible panel.
            self.generation = self.generation.wrapping_add(1);
        }
        self.focus_and_activate(tx);
    }
    fn focus_and_activate(&mut self, tx: &mut Tx) {
        tx.focus_when_shown("query", false);
        if let Some(handle) = &self.handle {
            handle.place(
                DisplayTarget::UnderPointer,
                OverlayPlacement::Edge {
                    edge: ScreenEdge::Top,
                    margin: 140.,
                    align: Align::Center,
                    inset: 0.,
                },
            );
            if let Some(token) = tx.activation_token() {
                handle.activate(token)
            } else {
                handle.open()
            }
        }
    }
    /// Escape, blur and hotkey dismissals invalidate delayed side effects.
    pub fn hide(&mut self, tx: &mut Tx) {
        self.generation = self.generation.wrapping_add(1);
        self.dismiss(tx);
    }
    /// An action's own dismissal leaves its outstanding work valid.
    pub fn dismiss(&mut self, tx: &mut Tx) {
        self.visible = false;
        self.reset();
        self.poll_reminders(tx);
        tx.close_window();
    }
    fn reset(&mut self) {
        self.hud = None;
        self.stack.clear();
        self.root_hits.clear();
        self.inline_args = None;
        self.cancel_preview_reveal();
        self.input = TextEdit::new("");
        self.set_query_mode(QueryMode::Bar);
        self.list = Selection::default();
        self.cancel_search();
    }
    pub(super) fn cancel_search(&mut self) {
        self.pending = SearchState::Current;
        self.search.cancel();
    }
    pub(super) fn request(&mut self) {
        self.version = self.registry.catalog_version();
        let usage = self
            .history
            .as_mut()
            .map(|h| h.snapshot_shared(now()))
            .unwrap_or_else(|| {
                Arc::new(if self.icon_scene {
                    fixture::icon_scores()
                } else {
                    fixture::scores()
                })
            });
        let query = Query::new(&self.input.text);
        let empty = query.is_empty();
        let job = self.registry.search_job_shared(query, usage, 100);
        self.search.request(move || (empty, job()));
    }
    fn collect(&mut self, tx: Option<&mut Tx>) -> Option<SearchState> {
        let (empty, mut hits) = self.search.take()?;
        if empty && let Some(data) = self.updates.ready_item() {
            let item = ItemRef {
                plugin: crate::streamer::ID,
                key: data.key.clone(),
            };
            hits.retain(|hit| hit.item != item);
            hits.insert(
                0,
                Hit {
                    item,
                    data: Arc::new(data),
                    stratum: Stratum::Normal,
                    score: i64::MAX,
                },
            );
        }
        hits.extend(self.errors.iter().cloned());
        if self.fixture_rows_only {
            hits.retain(|hit| hit.item.plugin == PluginId("fixture"));
        }
        if !self.is_search_current() {
            // Filtering out every meeting must not change selection rules mid-edit.
            let has_calls = !self.streamer
                && self
                    .calendar
                    .as_ref()
                    .is_some_and(|calendar| !calendar.rows(&Query::new("")).is_empty());
            if !has_calls {
                self.list = Selection::default();
            }
        }
        self.root_hits = hits;
        self.project_root();
        self.sync_inline_args(tx);
        Some(std::mem::replace(&mut self.pending, SearchState::Current))
    }
    pub fn is_search_current(&self) -> bool {
        matches!(self.pending, SearchState::Current)
    }

    pub fn tab_to_args(&mut self, tx: &mut Tx) {
        self.calendar_interacted = true;
        if self.is_search_current() {
            self.focus_inline_arg(0, tx);
        } else {
            self.pending = SearchState::FocusArgs;
        }
    }

    /// Never run a stale row when the editor submits ahead of the worker.
    pub fn submit(&mut self, tx: &mut Tx) {
        if self.is_search_current() {
            self.execute(self.list.action.unwrap_or_default(), tx)
        } else {
            self.pending = SearchState::Submit;
        }
    }
    /// Defer modified keys during edits without consulting the stale selection.
    pub fn shortcut(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        self.calendar_interacted = true;
        let modified = event.mods.cmd || event.mods.ctrl || event.mods.alt;
        if !self.is_search_current() && !modified {
            return false;
        }
        let key = ShortcutKey::capture(event, tx);
        if key.matches("cmd+k") {
            self.toggle_actions(tx);
        } else if key.matches("cmd+e") && self.supports_multiline_query() {
            self.toggle_input_editor(tx);
        } else if !self.is_search_current() {
            self.pending = SearchState::Shortcut(key);
        } else {
            return self.run_shortcut(&key, tx);
        }
        true
    }

    fn run_shortcut(&mut self, key: &ShortcutKey, tx: &mut Tx) -> bool {
        let Some(index) = self.list.selected().and_then(|hit| {
            hit.data.actions.iter().position(|action| {
                action
                    .shortcut
                    .is_some_and(|shortcut| key.matches(shortcut.0))
            })
        }) else {
            return false;
        };
        self.execute(index, tx);
        true
    }

    /// Keep old rows painted until Latest delivers this edit's result.
    pub fn changed(&mut self, tx: &mut Tx) {
        self.calendar_interacted = true;
        self.cancel_preview_reveal();
        if self.query_mode == QueryMode::Bar
            && self.supports_multiline_query()
            && is_multiline_text(&self.input.text)
        {
            self.set_query_mode(QueryMode::Chip {
                source: InputSource::Edited,
            });
        }
        if let Some(frame) = self.stack.last_mut() {
            frame.view.set_query(&self.input.text);
            self.list.action = None;
            self.hud = None;
            self.refresh_active_view(tx);
            self.scroll(tx);
            return;
        }
        self.query_focused();
        self.pending = SearchState::Edited;
        self.list.action = None;
        self.hud = None;
        self.request();
    }
    /// Consume completed work before a newer catalog can invalidate it.
    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        let popped = self.pop_replaced(tx);
        let emitted = self.workers.drain(self.generation);
        let changed = self.collect_updates(tx) | self.collect_login(tx) | !emitted.is_empty();
        for (_, plugin, effects) in emitted {
            self.finish(plugin, Outcome::Done(effects), tx);
        }
        let view_updated = self
            .stack
            .last_mut()
            .is_some_and(|frame| frame.host.is_active() && frame.view.poll());
        let replaced = self.take_view_query(tx);
        if replaced {
            self.focus_active(tx);
        } else if view_updated {
            self.refresh_active_view(tx);
            self.scroll(tx);
        }
        let completed = self.collect(Some(tx));
        let mut calendar_updated = false;
        if self.visible
            && let Some(calendar) = &self.calendar
            && self.stack.is_empty()
            && self.is_search_current()
            && self.calendar_version != calendar.version()
        {
            self.project_root();
            self.sync_inline_args(Some(tx));
            self.scroll(tx);
            calendar_updated = true;
        }
        let reminder_changed = self.poll_reminders(tx);
        let updated = reminder_changed
            || self.favicons.collect()
            || calendar_updated
            || self.images_changed.swap(false, Ordering::Relaxed)
            || changed
            || completed.is_some()
            || replaced
            || view_updated
            || popped;
        if let Some(pending) = completed {
            self.scroll(tx);
            match pending {
                SearchState::FocusArgs => self.focus_inline_arg(0, tx),
                SearchState::Submit => self.execute(0, tx),
                SearchState::Shortcut(key) => {
                    self.run_shortcut(&key, tx);
                }
                SearchState::Current | SearchState::Edited => {}
            }
        }
        if self.visible && self.stack.is_empty() && self.version != self.registry.catalog_version()
        {
            self.request()
        }
        if self.hud.as_ref().is_some_and(|h| tx.clock() >= h.until) {
            if self.hud.take().is_some_and(|h| h.hide == Hide::AfterHud) {
                self.dismiss(tx)
            }
            return true;
        }
        updated
    }
    /// Keep keyboard navigation visible in the active list.
    pub fn scroll(&self, tx: &mut Tx) {
        if self
            .stack
            .last()
            .is_some_and(|frame| frame.preview.is_some())
        {
            tx.scroll_to_y("detail", 0.);
        }
        if let Some(action) = self.list.action {
            tx.scroll_into_view(format!("action-{action}"))
        } else if let crate::navigation::Layout::Grid(grid) = self.layout() {
            tx.scroll_into_view(format!("grid-{}", grid.row(self.list.index)))
        } else if self.list.selected().is_some() {
            tx.scroll_into_view(format!("hit-{}", self.list.index))
        }
    }
}

fn empty_bar() -> TextEdit {
    let mut edit = TextEdit::new("");
    edit.set_single_line(true);
    edit
}

pub(crate) fn is_multiline_text(text: &str) -> bool {
    text.contains(['\n', '\r'])
}

pub(crate) fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

impl Shell {
    pub fn supports_multiline_query(&self) -> bool {
        !matches!(self.layout(), Layout::Form(_) | Layout::Detail(_))
            && self.stack.last().is_some_and(|f| f.view.multiline_query())
    }

    pub(super) fn set_query_mode(&mut self, mode: QueryMode) {
        self.cancel_preview_reveal();
        let chip = matches!(mode, QueryMode::Chip { .. });
        let secure = self.input.is_secure();
        if chip && self.input.text.contains('\r') {
            self.input = TextEdit::new(normalize_newlines(&self.input.text));
            self.input.set_secure(secure);
        }
        self.query_mode = mode;
        self.input.set_single_line(mode == QueryMode::Bar);
        self.input
            .set_return_inserts_newline(mode == QueryMode::Editor);
        self.input.focused = !chip;
        self.chip_input = empty_bar();
        self.chip_input.set_secure(secure);
        self.chip_input.focused = chip;
    }

    pub(super) fn replace_query(&mut self, text: String, mode: QueryMode) {
        let secure = self.input.is_secure();
        self.input = TextEdit::new(text);
        self.input.set_secure(secure);
        self.set_query_mode(mode);
    }

    pub fn open_input_editor(&mut self, tx: &mut Tx) {
        if !self.supports_multiline_query() {
            return;
        }
        self.list.action = None;
        self.set_query_mode(QueryMode::Editor);
        tx.focus_when_shown("query-editor", false);
    }

    pub fn close_input_editor(&mut self, tx: &mut Tx) {
        if self.query_mode != QueryMode::Editor {
            return;
        }
        let normalized = is_multiline_text(&self.input.text) && self.input.text.contains('\r');
        self.set_query_mode(if is_multiline_text(&self.input.text) {
            QueryMode::Chip {
                source: InputSource::Edited,
            }
        } else {
            QueryMode::Bar
        });
        if normalized {
            self.changed(tx);
        }
        tx.focus_when_shown("query", false);
    }

    pub fn toggle_input_editor(&mut self, tx: &mut Tx) {
        if self.query_mode == QueryMode::Editor {
            self.close_input_editor(tx);
        } else {
            self.open_input_editor(tx);
        }
    }

    pub fn clear_multiline_chip(&mut self, tx: &mut Tx) {
        self.replace_query(String::new(), QueryMode::Bar);
        self.changed(tx);
        tx.focus_when_shown("query", false);
    }

    pub fn handle_bar_paste(&mut self, content: &rune::ClipboardContent, tx: &mut Tx) -> bool {
        const LINE_BREAKS: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];
        if !content.has_plain() {
            return false;
        }
        let raw = content.text();
        if self.supports_multiline_query() && is_multiline_text(raw) {
            self.replace_query(
                raw.to_owned(),
                QueryMode::Chip {
                    source: InputSource::Pasted,
                },
            );
        } else if matches!(self.query_mode, QueryMode::Chip { .. }) {
            self.replace_query(raw.replace(LINE_BREAKS, ""), QueryMode::Bar);
        } else if matches!(self.query_mode, QueryMode::Bar) && raw.contains(LINE_BREAKS) {
            self.input.paste(&raw.replace(LINE_BREAKS, ""));
            return true;
        } else {
            return false;
        }
        self.changed(tx);
        tx.focus_when_shown("query", false);
        true
    }

    pub fn handle_chip_input_change(&mut self, tx: &mut Tx) {
        if matches!(self.query_mode, QueryMode::Chip { .. }) && !self.chip_input.text.is_empty() {
            self.chip_input.set_secure(self.input.is_secure());
            std::mem::swap(&mut self.input, &mut self.chip_input);
            self.set_query_mode(QueryMode::Bar);
            self.changed(tx);
        }
    }

    pub fn insert_newline_and_edit(&mut self, tx: &mut Tx) {
        if !self.supports_multiline_query() {
            return;
        }
        self.input.set_single_line(false);
        self.input.insert("\n");
        self.open_input_editor(tx);
        self.changed(tx);
    }

    pub fn copy_chip_input(&mut self, cut: bool, tx: &mut Tx) {
        if !matches!(self.query_mode, QueryMode::Chip { .. }) || self.input.is_secure() {
            return;
        }
        self.write_clipboard(
            rune::ClipboardContent::new(self.input.text.clone()),
            Some(if cut { "Cut" } else { "Copied" }),
            Hide::Never,
            cut.then(|| (self.stack.last().map(|f| f.id), self.input.text.clone())),
            tx,
        );
    }

    pub fn input_line_count(&self) -> usize {
        self.input.text.lines().count()
    }

    pub fn chip_summary(&self) -> String {
        if self.input.is_secure() {
            return "Masked input".into();
        }
        let prefix = match self.query_mode {
            QueryMode::Chip {
                source: InputSource::Clipboard,
            } => "Clipboard · ",
            QueryMode::Chip {
                source: InputSource::Pasted,
            } => "Pasted · ",
            _ => "",
        };
        let lines = self.input_line_count();
        let unit = if lines == 1 { "line" } else { "lines" };
        let bytes = self.input.text.len();
        let size = if bytes < 1024 {
            format!("{bytes} B")
        } else {
            format!("{:.1} KB", bytes as f64 / 1024.)
        };
        format!("{prefix}{lines} {unit} · {size}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tear_pbt::prelude::*;
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Show,
        Hide,
        Toggle,
        ShowCommand,
        BeginAction,
        EmitOldest,
        EmitNewest,
        Poll,
    }
    #[tear_pbt::test]
    fn show_command_worker_effect_generations() {
        use Step::*;
        struct SignIn(bool);
        impl Plugin for SignIn {
            fn manifest(&self) -> Manifest {
                Manifest::new("test", "Test").command(Command::view("sync", "Sync"))
            }
            fn open(&self, _: &CommandId, host: Host) -> Option<Box<dyn View>> {
                let effect = if self.0 {
                    Effect::Hud("sync".into())
                } else {
                    Effect::OpenUrl("https://example.invalid/".into())
                };
                host.clone().spawn(move || host.emit(vec![effect]));
                Some(Box::<crate::tests::PopView>::default())
            }
        }

        let step = gens::constant_from([
            Show,
            Hide,
            Toggle,
            ShowCommand,
            BeginAction,
            EmitOldest,
            EmitNewest,
            Poll,
        ]);
        property((gens::bool(), gens::vec(step, 0..=9)), |_, (hud, steps)| {
            let mut rt = rune::App::new(crate::spec())
                .with_state(Shell::new(None, vec![Arc::new(SignIn(hud))], vec![]))
                .headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
            let (send, jobs) = std::sync::mpsc::channel();
            rt.state.workers.deferred.set(send).unwrap();
            rt.update(|shell, tx| {
                let mut pending = std::collections::VecDeque::new();
                let mut current = None;
                let mut emitted = None;
                for (id, step) in [ShowCommand]
                    .into_iter()
                    .chain(steps)
                    .chain([Poll])
                    .enumerate()
                {
                    if !matches!(step, EmitOldest | EmitNewest | Poll) {
                        current = None;
                    }
                    match step {
                        Show => shell.show(tx),
                        Hide => shell.hide(tx),
                        Toggle => shell.toggle(tx),
                        BeginAction => shell.begin_action(),
                        ShowCommand => {
                            shell.show_command(
                                CommandRef {
                                    plugin: PluginId("test"),
                                    command: CommandId("sync"),
                                },
                                tx,
                            );
                            assert!(shell.visible && !shell.stack.is_empty());
                            current = Some(id);
                            pending.push_back((id, jobs.try_recv().unwrap()));
                        }
                        EmitOldest | EmitNewest | Poll => {
                            if emitted.is_none()
                                && let Some((origin, job)) = if matches!(step, EmitNewest) {
                                    pending.pop_back()
                                } else {
                                    pending.pop_front()
                                }
                            {
                                job();
                                emitted = Some(origin);
                            }
                            if matches!(step, Poll) {
                                let visible = shell.visible;
                                let fresh = emitted.is_some() && emitted == current;
                                shell.poll(0., tx);
                                assert_eq!(shell.visible, visible && (hud || !fresh));
                                if hud && visible && emitted.is_some() {
                                    assert_eq!(shell.hud.take().unwrap().message, "sync");
                                }
                                emitted = None;
                            }
                        }
                    }
                    // Toggle can schedule a root search on the same worker queue.
                    for search in jobs.try_iter() {
                        search();
                    }
                }
            });
        })
        .example((true, vec![EmitOldest, BeginAction]))
        .example((
            false,
            vec![ShowCommand, EmitNewest, Poll, Show, EmitOldest, Poll],
        ))
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }
}
