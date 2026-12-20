use crate::{
    effects::{Hide, Hud},
    fixture,
    services::Workers,
    state::Selection,
};
use rune::{
    Align, AppHandle, Chord, DisplayTarget, ImageCache, KeyEvent, KeyModifierState, KeyPlatform,
    OverlayPlacement, PhysicalKeyCode, ScreenEdge, TextEdit, Tx, Waker,
};
use sigil_core::*;
use std::{
    collections::{HashMap, HashSet},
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
struct ShortcutKey {
    event: KeyEvent,
    base: Option<char>,
    physical: Option<PhysicalKeyCode>,
    modifiers: KeyModifierState,
    platform: KeyPlatform,
}

impl ShortcutKey {
    fn capture(event: &KeyEvent, tx: &Tx) -> Self {
        Self {
            event: event.clone(),
            base: tx.key_base(),
            physical: tx.physical_key(),
            modifiers: tx.key_modifier_state(),
            platform: tx.key_platform(),
        }
    }

    fn matches(&self, spec: &str) -> bool {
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
    pub updates: crate::update::app::Updates,
    pub login: crate::login::Login,
    pub root_hits: Vec<Hit>,
    pub revealed_root: HashSet<ItemRef>,
    pub revealed_commands: HashMap<CommandRef, HashSet<ItemKey>>,
    pub seed: Option<fn(&Self)>,
    pub capture: crate::capture::Capture,
    pub desktop: Option<crate::settings::Desktop>,
    pub capture_enabled: bool,
    pub stack: Vec<crate::navigation::Frame>,
    pub input: TextEdit,
    pub inline_args: Option<crate::inline_args::InlineArgs>,
    pub list: Selection,
    pub symbols: crate::symbols::Symbols,
    pub favicons: crate::favicon::Favicons,
    pub icon_scene: bool,
    pub icons: Option<ImageCache>,
    images_changed: Arc<AtomicBool>,
    pub visible: bool,
    pub toast: Option<rune::OverlayHandle<crate::toast::Toast>>,
    pub hud: Option<Hud>,
    pub registry: Arc<Registry>,
    pub history: Option<Frecency>,
    pub(crate) handle: Option<AppHandle<Self>>,
    pub workers: Arc<Workers>,
    pending: SearchState,
    search: Latest<(bool, Vec<Hit>)>,
    version: u64,
    errors: Vec<Hit>,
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
        let mut input = TextEdit::new("");
        input.focused = true;
        let errors = Self::error_hits(errors);
        Self {
            generation: 0,
            next_frame_id: 0,
            action_frame: None,
            root_hits: vec![],
            revealed_root: HashSet::new(),
            revealed_commands: HashMap::new(),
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
            list: Selection::default(),
            symbols: Default::default(),
            favicons: Default::default(),
            icon_scene: false,
            icons: None,
            images_changed: Default::default(),
            visible: fixture,
            toast: None,
            hud: None,
            registry: Arc::new(registry),
            history,
            handle,
            workers,
            search,
            pending: SearchState::Current,
            version: 0,
            errors,
        }
    }
    fn error_hits(errors: Vec<String>) -> Vec<Hit> {
        errors
            .into_iter()
            .enumerate()
            .map(|(i, message)| {
                let data = Item::new(
                    format!("config/{i}"),
                    message.clone(),
                    Action::new("Show Error", Effect::Hud(message.clone())),
                )
                .icon(sigil_core::Icon::Symbol("warning"))
                .subtitle("config.toml");
                Hit {
                    item: ItemRef {
                        plugin: PluginId("shell"),
                        key: data.key.clone(),
                    },
                    data: Arc::new(data),
                    score: i64::MAX,
                }
            })
            .collect()
    }
    pub(crate) fn set_errors(&mut self, errors: Vec<String>) {
        self.errors = Self::error_hits(errors);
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
        self.visible = true;
        self.inline_args = None;
        self.input.focused = true;
        self.registry.dispatch(&Event::PanelShown);
    }
    /// Place the panel before requesting native activation.
    pub fn toggle(&mut self, tx: &mut Tx) {
        if self.visible {
            return self.hide(tx);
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
        self.reset();
        self.show(tx);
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
        tx.close_window();
    }
    fn reset(&mut self) {
        self.hud = None;
        self.stack.clear();
        self.root_hits.clear();
        self.inline_args = None;
        self.revealed_root.clear();
        self.revealed_commands.clear();
        self.input = TextEdit::new("");
        self.input.focused = true;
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
            .as_ref()
            .map(|h| h.snapshot(now()))
            .unwrap_or_else(|| {
                if self.icon_scene {
                    fixture::icon_scores()
                } else {
                    fixture::scores()
                }
            });
        let query = Query::new(&self.input.text);
        let empty = query.is_empty();
        let job = self.registry.search_job(query, usage, 100);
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
                    score: i64::MAX,
                },
            );
        }
        hits.extend(self.errors.iter().cloned());
        if !self.is_search_current() {
            self.list = Selection::default();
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
        let modified = event.mods.cmd || event.mods.ctrl || event.mods.alt;
        if !self.is_search_current() && !modified {
            return false;
        }
        let key = ShortcutKey::capture(event, tx);
        if key.matches("cmd+k") {
            self.toggle_actions(tx);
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
        if let Some(frame) = self.stack.last_mut() {
            frame.view.set_query(&self.input.text);
            self.list.action = None;
            self.hud = None;
            self.refresh_view();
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
        if view_updated && !replaced {
            self.refresh_view();
            self.scroll(tx);
        }
        let completed = self.collect(Some(tx));
        let updated = self.favicons.collect()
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
