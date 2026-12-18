use crate::{
    effects::{Hide, Hud},
    fixture,
    services::Workers,
    state::Selection,
};
use launcher_core::*;
use rune::{
    Align, AppHandle, Chord, DisplayTarget, ImageCache, KeyEvent, KeyModifierState, KeyPlatform,
    OverlayPlacement, PhysicalKeyCode, ScreenEdge, TextEdit, Tx, Waker,
};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

/// A catalog refresh leaves the displayed query current. Only edits defer keyboard actions.
enum SearchState {
    Current,
    Edited,
    Submit,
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
    pub input: TextEdit,
    pub list: Selection,
    pub icons: Option<ImageCache>,
    pub visible: bool,
    pub hud: Option<Hud>,
    pub registry: Registry,
    pub history: Option<Frecency>,
    handle: Option<AppHandle<Self>>,
    pub workers: Arc<Workers>,
    pending: SearchState,
    search: Latest<Vec<Hit>>,
    version: u64,
    error: Option<Hit>,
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
        error: Option<String>,
    ) -> Self {
        let fixture = handle.is_none();
        let workers = Arc::new(Workers {
            fixture,
            ..Default::default()
        });
        let registry =
            Registry::new(plugins, workers.clone()).expect("built-in plugin IDs must be unique");
        let search = registry.host(PluginId("shell")).latest();
        let history = (!fixture).then(|| Frecency::load(workers.data_dir().join("frecency.json")));
        let mut input = TextEdit::new("");
        input.focused = true;
        let error = error.map(|message| {
            let data = Item::new(
                "config",
                "Invalid config.toml",
                Action::new("Show Error", Effect::Hud(message.clone())),
            )
            .subtitle(message.lines().next().unwrap_or_default());
            Hit {
                item: ItemRef {
                    plugin: PluginId("shell"),
                    key: data.key.clone(),
                },
                data: Arc::new(data),
                score: i64::MAX,
            }
        });
        Self {
            input,
            list: Selection::default(),
            icons: None,
            visible: fixture,
            hud: None,
            registry,
            history,
            handle,
            workers,
            search,
            pending: SearchState::Current,
            version: 0,
            error,
        }
    }
    /// Connect the waker before any plugin can publish.
    pub fn setup(&mut self, wake: Waker) {
        self.icons = Some(ImageCache::new(wake.clone()));
        let _ = self.workers.wake.set(wake);
        self.registry.start();
        self.request();
        let _ = self.collect();
    }
    /// Notify subscribers for every presentation of the panel.
    pub fn shown(&mut self) {
        self.visible = true;
        self.input.focused = true;
        self.registry.dispatch(&Event::PanelShown);
    }
    /// Place the panel before requesting native activation.
    pub fn toggle(&mut self, tx: &mut Tx) {
        if self.visible {
            return self.hide(tx);
        }
        self.shown();
        self.request();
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
    /// Discard transient state and invalidate any pending search.
    pub fn hide(&mut self, tx: &mut Tx) {
        self.visible = false;
        self.hud = None;
        self.input.clear();
        self.list = Selection::default();
        self.pending = SearchState::Current;
        self.search.cancel();
        tx.close_window();
    }
    fn request(&mut self) {
        self.version = self.registry.catalog_version();
        let usage = self
            .history
            .as_ref()
            .map(|h| h.snapshot(now()))
            .unwrap_or_else(fixture::scores);
        self.search.request(
            self.registry
                .search_job(Query::new(&self.input.text), usage, 100),
        );
    }
    fn collect(&mut self) -> Option<SearchState> {
        let mut hits = self.search.take()?;
        if let Some(error) = &self.error {
            hits.push(error.clone())
        }
        if !matches!(self.pending, SearchState::Current) {
            self.list = Selection::default();
        }
        self.list.replace(hits);
        Some(std::mem::replace(&mut self.pending, SearchState::Current))
    }
    /// Never run a stale row when the editor submits ahead of the worker.
    pub fn submit(&mut self, tx: &mut Tx) {
        if matches!(self.pending, SearchState::Current) {
            self.execute(self.list.action.unwrap_or_default(), tx)
        } else {
            self.pending = SearchState::Submit;
        }
    }
    /// Defer modified keys during edits without consulting the stale selection.
    pub fn shortcut(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let modified = event.mods.cmd || event.mods.ctrl || event.mods.alt;
        if !matches!(self.pending, SearchState::Current) && !modified {
            return false;
        }
        let key = ShortcutKey::capture(event, tx);
        if key.matches("cmd+k") {
            self.list.toggle();
        } else if !matches!(self.pending, SearchState::Current) {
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
    pub fn changed(&mut self, _: &mut Tx) {
        self.pending = SearchState::Edited;
        self.list.action = None;
        self.hud = None;
        self.request();
    }
    /// Consume completed work before a newer catalog can invalidate it.
    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        let completed = self.collect();
        let updated = completed.is_some();
        if let Some(pending) = completed {
            self.scroll(tx);
            match pending {
                SearchState::Submit => self.execute(0, tx),
                SearchState::Shortcut(key) => {
                    self.run_shortcut(&key, tx);
                }
                SearchState::Current | SearchState::Edited => {}
            }
        }
        if self.visible && self.version != self.registry.catalog_version() {
            self.request()
        }
        if self.hud.as_ref().is_some_and(|h| tx.clock() >= h.until) {
            if self.hud.take().is_some_and(|h| h.hide == Hide::AfterHud) {
                self.hide(tx)
            }
            return true;
        }
        updated
    }
    /// Keep keyboard navigation visible in the active list.
    pub fn scroll(&self, tx: &mut Tx) {
        if let Some(action) = self.list.action {
            tx.scroll_into_view(format!("action-{action}"))
        } else if self.list.selected().is_some() {
            tx.scroll_into_view(format!("hit-{}", self.list.index))
        }
    }
}
