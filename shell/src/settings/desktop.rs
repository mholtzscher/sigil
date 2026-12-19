use super::*;
use rune::{Shortcut, ShortcutId, WindowSpec};
use sigil_core::{CommandId, CommandRef, Plugin, PluginId};
use std::{collections::HashMap, ops::ControlFlow, sync::mpsc};

pub(crate) fn desktop_plugins(config: &mut Config) -> Vec<Arc<dyn Plugin>> {
    let mut plugins: Vec<Arc<dyn Plugin>> = vec![
        Arc::new(crate::Apps::new(crate::AppRoots::platform_default())),
        Arc::new(crate::streamer::Sigil),
        Arc::new(crate::Uuids::new()),
    ];
    for (id, _, _) in PLUGINS {
        plugins.push(store::plugin(config, id, None));
    }
    plugins
}

pub(super) type Active = HashMap<Option<CommandRef>, (Shortcut, ShortcutId)>;
pub(super) trait Registrar {
    fn bind(&self, cmd: Option<CommandRef>, key: Shortcut) -> Result<ShortcutId, String>;
    fn unbind(&self, id: ShortcutId) -> Result<(), String>;
}
impl Registrar for AppHandle<Shell> {
    fn bind(&self, cmd: Option<CommandRef>, key: Shortcut) -> Result<ShortcutId, String> {
        self.register_shortcut(key.clone(), move |s, tx| match cmd {
            Some(cmd) => s.show_command(cmd, tx),
            None => s.toggle(tx),
        })
        .map_err(|e| format!("Could not register {key}: {e}"))
    }
    fn unbind(&self, id: ShortcutId) -> Result<(), String> {
        self.unregister_shortcut(id)
            .map_err(|e| format!("Could not unregister shortcut: {e}"))
    }
}

// Runs only on the serial settings worker. Keep the old grab until the new one succeeds.
fn switch(
    active: &mut Active,
    host: &dyn Registrar,
    cmd: Option<CommandRef>,
    next: Option<Shortcut>,
) -> Result<(), String> {
    let old = active.get(&cmd);
    if old.map(|(key, _)| key) == next.as_ref() {
        return Ok(());
    }
    let staged = next
        .map(|key| host.bind(cmd, key.clone()).map(|id| (key, id)))
        .transpose()?;
    if let Some((_, id)) = old
        && let Err(e) = host.unbind(*id)
    {
        if let Some((_, id)) = staged {
            host.unbind(id)?;
        }
        return Err(e);
    }
    if let Some(binding) = staged {
        active.insert(cmd, binding);
    } else {
        active.remove(&cmd);
    }
    Ok(())
}

// Defer transfers until the previous owner releases the shortcut. Never drop a
// working registration to break a cycle.
fn reconcile(
    active: &mut Active,
    host: &dyn Registrar,
    config: &Config,
    manifests: &[Manifest],
) -> Result<(), String> {
    let mut pending = desired(config, manifests);
    let mut errors = Vec::new();
    let disabled = active
        .keys()
        .copied()
        .filter(|cmd| !pending.iter().any(|(owner, _)| owner == cmd))
        .collect::<Vec<_>>();
    for cmd in disabled {
        if let Err(e) = switch(active, host, cmd, None) {
            errors.push(e);
        }
    }
    while !pending.is_empty() {
        let count = pending.len();
        pending.retain(|(cmd, key)| {
            if active
                .iter()
                .any(|(owner, (held, _))| owner != cmd && held == key)
            {
                return true;
            }
            if let Err(e) = switch(active, host, *cmd, Some(key.clone())) {
                errors.push(format!("{key}: {e}"));
            }
            false
        });
        if pending.len() == count {
            errors.extend(
                pending
                    .iter()
                    .map(|(_, key)| format!("{key} is still in use by another command.")),
            );
            break;
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}
pub(super) struct Edit {
    pub page: &'static str,
    pub schema: SettingsSchema,
    pub key: String,
    pub change: Change,
    pub manifests: Vec<Manifest>,
}
impl Edit {
    pub fn save(
        &self,
        store: &Store,
        active: &mut Active,
        host: &dyn Registrar,
    ) -> Result<store::Saved, SaveError> {
        #[cfg(test)]
        if matches!(self.change, Change::ReloadBindings) {
            let (config, _) = store.read().map_err(SaveError::Edit)?;
            reconcile(active, host, &config, &self.manifests).map_err(SaveError::Edit)?;
            return Ok(store::Saved {
                config,
                replacement: None,
                lookup_error: None,
            });
        }
        let persist = || {
            store.save(
                self.page,
                &self.schema,
                &self.key,
                &self.change,
                &self.manifests,
            )
        };
        if !matches!(self.page, "general" | "hotkeys") {
            return persist();
        }
        let Change::Field(V::String(spec)) = &self.change else {
            return Err(SaveError::Edit("Invalid shortcut".into()));
        };
        let (config, _) = store.read().map_err(SaveError::Edit)?;
        store::check_shortcut(&config, &self.manifests, &self.key, spec)
            .map_err(SaveError::Edit)?;
        let cmd = if self.page == "general" {
            None
        } else {
            Some(
                config
                    .effective(&self.manifests)
                    .find(|(_, key, _, _)| key == &self.key)
                    .ok_or_else(|| SaveError::Edit("Unknown command".into()))?
                    .0,
            )
        };
        let previous = active.get(&cmd).map(|(key, _)| key.clone());
        switch(active, host, cmd, spec.parse().ok()).map_err(SaveError::Edit)?;
        let result = persist();
        if result.is_err() {
            switch(active, host, cmd, previous).map_err(SaveError::Edit)?;
        }
        result
    }
}
type Work = Box<dyn FnOnce(&mut Active) + Send>;
type Jobs = mpsc::Sender<Work>;

/// Native handles exist only in the desktop host. Serialize edits in submission order.
pub(crate) struct Desktop {
    state: Option<Preferences>,
    window: Option<AppHandle<Preferences>>,
    jobs: Jobs,
    store: Store,
    gif: Option<sigil_gif::Settings>,
    initial: Vec<(Option<CommandRef>, Shortcut)>,
}

fn desired(config: &Config, manifests: &[Manifest]) -> Vec<(Option<CommandRef>, Shortcut)> {
    let mut keys = Vec::new();
    if let Ok(main) = config.hotkey.parse() {
        keys.push((None, main))
    }
    keys.extend(
        config
            .bindings(manifests)
            .into_iter()
            .map(|(cmd, key)| (Some(cmd), key)),
    );
    keys
}

impl Desktop {
    pub(crate) fn new(
        config: &Config,
        manifests: Vec<Manifest>,
        gif: Option<sigil_gif::Settings>,
    ) -> Self {
        let (jobs, rx) = mpsc::channel::<Work>();
        let mut active = Active::new();
        if let Err(e) = rune::task::serve("sigil settings", rx, move |job| {
            job(&mut active);
            ControlFlow::Continue(())
        }) {
            eprintln!("Could not start settings worker: {e}")
        }
        let initial = desired(config, &manifests);
        let state = Preferences::new(manifests, config, &toml::Table::new());
        Self {
            jobs,
            initial,
            gif,
            window: None,
            state: Some(state),
            store: Store {
                path: config.path.clone(),
                vault: Arc::new(store::Keychain),
            },
        }
    }
    pub(crate) fn start(&mut self, panel: AppHandle<Shell>) {
        let keys = std::mem::take(&mut self.initial);
        let vault = self.store.vault.clone();
        let gif = self.gif.take();
        let _ = self.jobs.send(Box::new(move |active| {
            for (cmd, key) in keys {
                if let Err(e) = switch(active, &panel, cmd, Some(key)) {
                    eprintln!("{e}")
                }
            }
            if let Some(mut settings) = gif
                && let Ok(Some(key)) = store::gif_key(vault.as_ref())
            {
                let fallback = settings.api_key.as_deref().filter(|s| !s.trim().is_empty());
                let env = std::env::var("KLIPY_API_KEY").ok().map(Secret::new);
                if fallback.or_else(|| env.as_ref().map(|s| s.as_str())) != Some(key.as_str()) {
                    settings.api_key = Some(key.to_string());
                    let plugin = Arc::new(sigil_gif::Gif::new(settings));
                    panel.update(move |s, _| {
                        if let Err(e) = s.registry.replace(plugin) {
                            eprintln!("{e}")
                        }
                    });
                }
            }
        }));
    }
    pub(crate) fn streamer(&self, on: bool) {
        if let Some(window) = &self.window {
            window.update(move |s, _| s.set_streamer(on));
        }
    }
    fn open(&mut self, panel: AppHandle<Shell>, on: bool, tx: &mut Tx) {
        if let Some(mut state) = self.state.take() {
            let app = app().keep_running();
            let window = app.handle();
            state.set_streamer(on);
            state.native = Some(Native {
                panel,
                window: window.clone(),
                jobs: self.jobs.clone(),
                store: self.store.clone(),
            });
            self.window = Some(window);
            rune::open_window(
                WindowSpec::from_app("settings", app.with_state(state))
                    .options(rune::WindowOptions::default().min_size((760., 510.))),
            );
        }
        if let Some(window) = &self.window {
            window.update(move |s, _| {
                s.set_streamer(on);
                s.reload(None);
            });
            if let Some(token) = tx.activation_token() {
                window.activate(token)
            } else {
                window.open()
            }
        }
    }
}

impl Shell {
    pub(crate) fn open_settings(&mut self, tx: &mut Tx) {
        if let Some(handle) = self.handle.clone()
            && self.desktop.is_some()
        {
            if self.visible {
                self.hide(tx)
            }
            if let Some(desktop) = &mut self.desktop {
                desktop.open(handle, self.streamer, tx);
            }
        }
    }
    pub(crate) fn settings_key(&mut self, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
        if ev.is_command(',') || rune::Chord::parse("mod+comma").is_ok_and(|c| c.matches_tx(ev, tx))
        {
            self.open_settings(tx);
            return true;
        }
        false
    }
    pub(super) fn apply_settings(&mut self, mut saved: store::Saved) -> Result<(), String> {
        let before = self
            .registry
            .manifests()
            .into_iter()
            .filter(|m| !m.commands.is_empty())
            .map(|m| m.id)
            .collect::<Vec<_>>();
        if let Some(plugin) = saved.replacement {
            self.registry.replace(plugin)?;
        }
        let manifests = self.registry.manifests();
        saved.config.validate_plugins(&manifests);
        self.capture_enabled = saved.config.capture_enabled(&manifests);
        // Only newly enabled commands need registration here. A later save may already
        // have staged newer bindings on the worker.
        if let (Some(desktop), Some(panel)) = (&self.desktop, self.handle.clone()) {
            let keys = saved
                .config
                .bindings(&manifests)
                .into_iter()
                .filter(|(cmd, _)| !before.contains(&cmd.plugin))
                .collect::<Vec<_>>();
            if !keys.is_empty() {
                let _ = desktop.jobs.send(Box::new(move |active| {
                    for (cmd, key) in keys {
                        if !active.contains_key(&Some(cmd))
                            && let Err(e) = switch(active, &panel, Some(cmd), Some(key))
                        {
                            eprintln!("{e}")
                        }
                    }
                }));
            }
        }
        self.set_errors(saved.config.errors);
        if self.visible && self.stack.is_empty() {
            self.request();
        }
        Ok(())
    }
}

pub(super) struct Native {
    panel: AppHandle<Shell>,
    window: AppHandle<Preferences>,
    jobs: Jobs,
    store: Store,
}
impl Native {
    pub(super) fn path(&self) -> Option<&std::path::Path> {
        self.store.path.as_deref()
    }
    fn dispatch(&self, job: impl FnOnce(AppHandle<Preferences>) + Send + 'static) {
        let window = self.window.clone();
        if self.jobs.send(Box::new(move |_| job(window))).is_err() {
            self.window
                .update(|s, _| s.notice = Some("Settings worker unavailable".into()));
        }
    }
    pub(super) fn save(&self, edit: Edit, index: Index, revision: Revision) {
        let store = self.store.clone();
        let panel = self.panel.clone();
        let window = self.window.clone();
        if self
            .jobs
            .send(Box::new(move |active| {
                let result = edit.save(&store, active, &panel);
                let value = edit.change.completion();
                match result {
                    Err(e) => window.update(move |s, _| {
                        if matches!(e, SaveError::Changed) {
                            if s.finish_save(index, revision) {
                                s.reload(Some(e.to_string()));
                            }
                        } else {
                            s.saved(index, revision, value, Err(e.to_string()));
                        }
                    }),
                    Ok(mut saved) => panel.update(move |shell, _| {
                        let lookup_error = saved.lookup_error.take();
                        let hotkeys = saved.config.hotkeys.clone();
                        let result = shell.apply_settings(saved);
                        let manifests = shell.registry.manifests();
                        window.update(move |s, _| {
                            s.refresh_commands(manifests, hotkeys);
                            if let Some(error) = lookup_error
                                && s.pages[index.0].generation == revision.page
                            {
                                let key = s.index("gif", "api_key");
                                if !s.row(key).busy() {
                                    s.row(key).error = Some(error);
                                }
                            }
                            s.saved(index, revision, value, result);
                        });
                    }),
                }
            }))
            .is_err()
        {
            self.window.update(move |s, _| {
                if s.finish_save(index, revision) {
                    let row = s.row(index);
                    row.dirty = true;
                    row.error = Some("Settings worker unavailable".into());
                }
            });
        }
    }
    pub(super) fn reveal(&self, index: Index, account: String, epoch: u64) {
        let vault = self.store.vault.clone();
        self.dispatch(move |window| {
            let key = vault.get(&account);
            window.update(move |s, _| {
                if s.streamer || s.reveal_epoch != epoch {
                    return;
                }
                match key {
                    Ok(Some(secret)) => s.revealed = Some((index, secret)),
                    Ok(None) => s.row(index).stored = false,
                    Err(e) => s.row(index).error = Some(e),
                }
            })
        });
    }
}
impl Preferences {
    // The synchronous headless host exposes its registrar through the edit callback.
    #[cfg(test)]
    pub(super) fn reload_bindings(&mut self) {
        if let Some(submit) = &mut self.submit
            && let Err(e) = submit(&Edit {
                page: "hotkeys",
                key: String::new(),
                schema: SettingsSchema::default(),
                change: Change::ReloadBindings,
                manifests: self.manifests.clone(),
            })
        {
            self.report_binding_error(e);
        }
    }
    fn report_binding_error(&mut self, error: String) {
        let prefix = self
            .notice
            .take()
            .map(|s| format!("{s}\n"))
            .unwrap_or_default();
        self.notice = Some(format!("{prefix}Could not apply shortcuts: {error}"));
    }
    fn reload(&mut self, notice: Option<String>) {
        self.conceal();
        let snapshot = self.reload_snapshot();
        let Some(n) = &self.native else { return };
        let store = n.store.clone();
        let panel = n.panel.clone();
        let window = n.window.clone();
        let manifests = self.manifests.clone();
        // Read and apply one snapshot in order with edits on the settings worker.
        if n.jobs
            .send(Box::new(move |active| match store.read() {
                Ok((config, raw)) => {
                    let bindings = reconcile(active, &panel, &config, &manifests);
                    window.update(move |s, _| {
                        s.merge_reload(snapshot, &config, &raw);
                        s.notice = notice;
                        if let Err(e) = bindings {
                            s.report_binding_error(e);
                        }
                        s.refresh_status();
                    });
                }
                Err(e) => window.update(move |s, _| s.notice = Some(e)),
            }))
            .is_err()
        {
            self.notice = Some("Settings worker unavailable".into());
        }
    }
    fn refresh_status(&self) {
        let Some(n) = &self.native else { return };
        n.dispatch(|window| {
            let status = rune::login_item_status();
            window.update(move |s, _| s.login = status);
        });
        for (p, page) in self.pages.iter().enumerate() {
            for (i, f) in page.schema.fields.iter().enumerate() {
                if let K::Secret { account } = &f.kind {
                    let revision = self.revision((p, i));
                    let account = account.clone();
                    let vault = n.store.vault.clone();
                    n.dispatch(move |window| {
                        let status = vault.get(&account).map(|key| key.is_some());
                        window.update(move |s, _| {
                            if s.revision((p, i)) != revision || s.row((p, i)).busy() {
                                return;
                            }
                            let row = s.row((p, i));
                            match status {
                                Ok(stored) => {
                                    row.stored = stored;
                                    row.error = None;
                                }
                                Err(e) => row.error = Some(e),
                            }
                        });
                    });
                }
            }
        }
    }
    pub(super) fn toggle_login(&mut self) {
        let enabled = !self.login.is_enabled();
        if let Some(n) = &self.native {
            n.dispatch(move |window| {
                let result = rune::set_login_item(enabled);
                window.update(move |s, _| match result {
                    Ok(status) => s.login = status,
                    Err(_) => {
                        s.notice = Some(
                            "Could not change launch at login. Check system permissions.".into(),
                        )
                    }
                });
            });
        } else {
            self.login = if enabled {
                LoginItemStatus::Enabled
            } else {
                LoginItemStatus::Disabled
            };
        }
    }
    pub(super) fn toggle_streamer(&mut self) {
        self.conceal();
        if let Some(n) = &self.native {
            let window = n.window.clone();
            n.panel.update(move |s, _| {
                let warning = s.toggle_streamer();
                window.update(move |s, _| s.notice = warning);
            });
        } else {
            self.set_streamer(!self.streamer)
        }
    }
    pub(super) fn manage(&mut self) {
        if let Some(n) = &self.native {
            n.window.hide();
            n.panel.update(|shell, tx| {
                shell.show_command(
                    CommandRef {
                        plugin: PluginId("quicklinks"),
                        command: CommandId("create"),
                    },
                    tx,
                )
            });
        }
    }
}
