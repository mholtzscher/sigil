use super::*;
mod tray;
use rune::{Shortcut, ShortcutId, WindowSpec};
use sigil_core::{CommandId, CommandRef, Plugin, PluginId, Registry};
use std::{collections::HashMap, ops::ControlFlow, sync::mpsc};

pub(crate) fn desktop_plugins(config: &mut Config) -> Vec<Arc<dyn Plugin>> {
    let mut plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(crate::streamer::Sigil)];
    let keys: Arc<dyn sigil_message::KeySource> = Arc::new(Store {
        path: config.path.clone(),
        vault: Arc::new(store::Keychain),
    });
    for (id, _, _) in PLUGINS {
        plugins.push(store::plugin_with_keys(config, id, None, keys.clone()));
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
pub(super) struct Reload {
    pub config: Config,
    pub raw: toml::Table,
    pub bindings: Result<(), String>,
}

pub(super) fn read_and_reconcile(
    store: &Store,
    active: &mut Active,
    host: &dyn Registrar,
    manifests: &[Manifest],
) -> Result<Reload, String> {
    let (config, raw) = store.read()?;
    let bindings = reconcile(active, host, &config, manifests);
    Ok(Reload {
        config,
        raw,
        bindings,
    })
}

// Only the settings worker handles lifecycle calls. The UI receives a snapshot,
// never a plugin that still needs to stop or start.
pub(super) struct Installed {
    calendar_changed: bool,
    calendar_prompt: bool,
    repaired: Option<toml::Table>,
    config: Config,
    manifests: Vec<Manifest>,
    lookup_error: Option<String>,
    bindings: Result<(), String>,
}
impl store::Saved {
    pub(super) fn install(
        mut self,
        registry: &Registry,
        active: &mut Active,
        host: &dyn Registrar,
    ) -> Result<Installed, String> {
        let replaced = self.replacement.is_some();
        if let Some(plugin) = self.replacement {
            registry.replace(plugin)?;
        }
        let manifests = registry.manifests();
        let bindings = if replaced {
            reconcile(active, host, &self.config, &manifests)
        } else {
            Ok(())
        };
        self.config.validate_plugins(&manifests);
        Ok(Installed {
            calendar_changed: self.calendar_changed,
            calendar_prompt: self.calendar_prompt,
            repaired: self.repaired,
            config: self.config,
            manifests,
            lookup_error: self.lookup_error,
            bindings,
        })
    }
}
pub(super) struct Edit {
    pub page: &'static str,
    pub schema: SettingsSchema,
    pub key: String,
    pub change: Change,
}
impl Edit {
    pub fn save(
        &self,
        store: &Store,
        manifests: &[Manifest],
        active: &mut Active,
        host: &dyn Registrar,
    ) -> Result<store::Saved, SaveError> {
        let persist = || store.save(self.page, &self.schema, &self.key, &self.change, manifests);
        if !matches!(self.page, "general" | "hotkeys") {
            return persist();
        }
        let Change::Field(V::String(spec)) = &self.change else {
            return Err(SaveError::Edit("Invalid shortcut".into()));
        };
        let (config, _) = store.read().map_err(SaveError::Edit)?;
        store::check_shortcut(&config, manifests, &self.key, spec).map_err(SaveError::Edit)?;
        let cmd = if self.page == "general" {
            None
        } else {
            Some(
                config
                    .effective(manifests)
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
    github: Option<sigil_github::Settings>,
    initial: Vec<(Option<CommandRef>, Shortcut)>,
    tray: Option<tray::Handle>,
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

pub(super) fn github_startup(
    settings: Option<sigil_github::Settings>,
    vault: &dyn store::Vault,
) -> Option<sigil_github::Settings> {
    let settings = settings?;
    let token = store::secret(vault, "github").ok()??;
    if settings.token.as_deref() == Some(token.as_str()) {
        return None;
    }
    Some(store::github_settings(settings, Some(token.as_str())))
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
            tray: None,
            initial,
            gif,
            github: config.github.clone().filter(|_| config.enabled("github")),
            window: None,
            state: Some(state),
            store: Store {
                path: config.path.clone(),
                vault: Arc::new(store::Keychain),
            },
        }
    }
    pub(crate) fn start(&mut self, panel: AppHandle<Shell>, registry: Arc<Registry>) {
        let keys = std::mem::take(&mut self.initial);
        if self.tray.is_none() {
            self.tray = tray::install(panel.clone());
        }
        let tray = self.tray.clone();
        let vault = self.store.vault.clone();
        let gif = self.gif.take();
        let github = self.github.take();
        let _ = self.jobs.send(Box::new(move |active| {
            for (cmd, key) in keys {
                if let Err(e) = switch(active, &panel, cmd, Some(key)) {
                    eprintln!("{e}")
                }
            }
            tray::refresh(&tray, active);
            if let Some(mut settings) = gif
                && let Ok(Some(key)) = store::secret(vault.as_ref(), "gif")
            {
                let fallback = settings.api_key.as_deref().filter(|s| !s.trim().is_empty());
                let env = std::env::var("KLIPY_API_KEY").ok().map(Secret::new);
                if fallback.or_else(|| env.as_ref().map(|s| s.as_str())) != Some(key.as_str()) {
                    settings.api_key = Some(key.to_string());
                    let plugin = Arc::new(sigil_gif::Gif::new(settings));
                    if let Err(e) = registry.replace(plugin) {
                        eprintln!("{e}")
                    }
                }
            }
            if let Some(settings) = github_startup(github, vault.as_ref())
                && let Err(e) = registry.replace(Arc::new(sigil_github::GitHub::new(settings)))
            {
                eprintln!("{e}")
            }
        }));
    }
    pub(crate) fn login(&self, result: &Result<LoginItemStatus, String>) {
        if let Some(window) = &self.window {
            let result = result.clone();
            window.update(move |s, _| match result {
                Ok(status) => s.login = status,
                Err(message) => {
                    s.login = LoginItemStatus::Unsupported;
                    s.notice = Some(message);
                }
            });
        }
    }
    pub(crate) fn streamer(&self, on: bool) {
        if let Some(window) = &self.window {
            window.update(move |s, _| s.set_streamer(on));
        }
    }
    fn open(&mut self, panel: AppHandle<Shell>, registry: Arc<Registry>, on: bool, tx: &mut Tx) {
        if let Some(mut state) = self.state.take() {
            let app = app().keep_running();
            let window = app.handle();
            state.set_streamer(on);
            state.native = Some(Native {
                panel,
                registry,
                window: window.clone(),
                jobs: self.jobs.clone(),
                store: self.store.clone(),
                tray: self.tray.clone(),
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
                desktop.open(handle, self.registry.clone(), self.streamer, tx);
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
    pub(super) fn apply_settings(&mut self, installed: &mut Installed) {
        if installed.calendar_changed {
            self.calendar = installed.config.calendar.take();
            self.calendar_version = 0;
            if self.stack.is_empty() && self.is_search_current() {
                self.project_root();
            }
        }
        self.apply_update_settings(installed.config.updates);
        self.capture_enabled = installed.config.capture_enabled(&installed.manifests);
        self.set_errors(std::mem::take(&mut installed.config.errors));
        if self.visible && self.stack.is_empty() {
            self.request();
        }
    }
}

pub(super) struct Native {
    registry: Arc<Registry>,
    panel: AppHandle<Shell>,
    window: AppHandle<Preferences>,
    jobs: Jobs,
    store: Store,
    tray: Option<tray::Handle>,
}
impl Native {
    #[cfg(test)]
    pub(super) fn for_test(
        panel: AppHandle<Shell>,
        window: AppHandle<Preferences>,
        registry: Arc<Registry>,
        store: Store,
    ) -> Self {
        Self {
            panel,
            window,
            registry,
            store,
            jobs: mpsc::channel().0,
            tray: None,
        }
    }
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
        let registry = self.registry.clone();
        let panel = self.panel.clone();
        let window = self.window.clone();
        let tray = self.tray.clone();
        if self
            .jobs
            .send(Box::new(move |active| {
                // A queued toggle may have removed the command since submission.
                let result = edit
                    .save(&store, &registry.manifests(), active, &panel)
                    .and_then(|saved| {
                        saved
                            .install(&registry, active, &panel)
                            .map_err(SaveError::Edit)
                    });
                tray::refresh(&tray, active);
                let value = edit.change.completion();
                match result {
                    Err(e) => window.update(move |s, _| {
                        if matches!(e, SaveError::Changed) {
                            if s.finish_save(index, revision).is_some() {
                                s.reload(Some(e.to_string()));
                            }
                        } else {
                            s.saved(index, revision, value, Err(e.to_string()));
                        }
                    }),
                    Ok(mut installed) => {
                        if installed.calendar_prompt
                            && let Some(calendar) = &installed.config.calendar
                        {
                            let settings = window.clone();
                            calendar.request_access(move || settings.update(|_, _| {}));
                        }
                        // Appearance follows Updates on full installs (the staged
                        // parse may reflect an external hand edit). Post it
                        // independently from this worker, in the same order
                        // as appearance saves and reloads, rather than from
                        // the nested window callback below: that callback is
                        // only posted once the panel runs it, so a delayed
                        // panel could let it overwrite a later snapshot.
                        let appearance = installed.config.appearance;
                        let warning = store::broken(&installed.config, "appearance");
                        let panel_warning = warning.clone();
                        let appearance_window = window.clone();
                        panel.update(move |shell, _| {
                            shell.apply_settings(&mut installed);
                            shell.apply_appearance(appearance);
                            shell.set_appearance_warning(panel_warning);
                            let Installed {
                                config,
                                manifests,
                                repaired,
                                lookup_error,
                                bindings,
                                ..
                            } = installed;
                            window.update(move |s, _| {
                                s.refresh_commands(manifests, &config);
                                s.apply_save(index, revision, value, &config, repaired.as_ref());
                                if let Err(error) = bindings {
                                    s.report_binding_error(error);
                                }
                                if let Some(error) = lookup_error
                                    && s.pages[index.0].generation == revision.page
                                    && let Some(i) = s.pages[index.0]
                                        .schema
                                        .fields
                                        .iter()
                                        .position(|f| matches!(f.kind, K::Secret { .. }))
                                    && !s.row((index.0, i)).busy()
                                {
                                    s.row((index.0, i)).error = Some(error);
                                }
                            });
                        });
                        appearance_window
                            .update(move |s, _| s.sync_appearance(appearance, warning));
                    }
                }
            }))
            .is_err()
        {
            self.window.update(move |s, _| {
                if let Some(index) = s.finish_save(index, revision) {
                    let row = s.row(index);
                    row.dirty = true;
                    row.error = Some("Settings worker unavailable".into());
                }
            });
        }
    }
    pub(super) fn save_appearance(
        &self,
        edit: store::AppearanceEdit,
        index: Index,
        revision: Revision,
    ) {
        let store = self.store.clone();
        let panel = self.panel.clone();
        let window = self.window.clone();
        if self
            .jobs
            .send(Box::new(move |_active| {
                // Appearance writes run on the same serial worker as reloads
                // and never touch the registry, shortcuts or search state.
                match store.save_appearance(edit) {
                    Err(e) if matches!(e, SaveError::Changed) => {
                        let message = e.to_string();
                        window.update(move |s, _| {
                            if s.finish_save(index, revision).is_some() {
                                s.reload(Some(message));
                            }
                        });
                    }
                    Err(e) => {
                        let warning = store.read().ok().and_then(|(config, _)| {
                            config.section_errors.get("appearance").cloned()
                        });
                        let message = e.to_string();
                        window.update(move |s, _| {
                            s.appearance_saved(index, revision, Err(message), warning)
                        });
                    }
                    Ok(config) => {
                        let value = config.appearance;
                        let warning = config.section_errors.get("appearance").cloned();
                        let panel_warning = warning.clone();
                        panel.update(move |shell, _| {
                            shell.apply_appearance(value);
                            shell.set_appearance_warning(panel_warning);
                        });
                        window.update(move |s, _| {
                            s.appearance_saved(index, revision, Ok(value), warning)
                        });
                    }
                }
            }))
            .is_err()
        {
            self.window.update(move |s, _| {
                s.appearance_saved(
                    index,
                    revision,
                    Err("Settings worker unavailable".into()),
                    None,
                )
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
pub(super) enum StatusRefresh {
    Reload,
    PageSelected,
}

impl Preferences {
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
        let registry = n.registry.clone();
        let tray = n.tray.clone();
        // Read and apply one snapshot in order with edits on the settings worker.
        if n.jobs
            .send(Box::new(move |active| {
                let outcome = read_and_reconcile(&store, active, &panel, &registry.manifests());
                tray::refresh(&tray, active);
                match outcome {
                    Ok(Reload {
                        config,
                        raw,
                        bindings,
                    }) => {
                        let updates = config.updates;
                        let appearance = config.appearance;
                        let warning = config.section_errors.get("appearance").cloned();
                        panel.update(move |shell, _| {
                            shell.apply_appearance(appearance);
                            shell.set_appearance_warning(warning);
                            shell.apply_update_settings(updates);
                        });
                        window.update(move |s, _| {
                            s.merge_reload(snapshot, &config, &raw);
                            s.notice = notice;
                            if let Err(e) = bindings {
                                s.report_binding_error(e);
                            }
                            s.refresh_status(StatusRefresh::Reload);
                        });
                    }
                    Err(e) => window.update(move |s, _| s.notice = Some(e)),
                }
            }))
            .is_err()
        {
            self.notice = Some("Settings worker unavailable".into());
        }
    }
    fn probe_secret_status(&self, n: &Native, p: usize, i: usize, account: &str) {
        let revision = self.revision((p, i));
        let account = account.to_owned();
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
                    Err(e) => {
                        row.error = Some(e);
                    }
                }
            });
        });
    }
    pub(super) fn refresh_status(&self, reason: StatusRefresh) {
        let Some(n) = &self.native else { return };
        let reload = matches!(reason, StatusRefresh::Reload);
        if reload {
            n.panel.update(|s, _| s.request_login(None));
        }
        for (p, page) in self.pages.iter().enumerate() {
            for (i, f) in page.schema.fields.iter().enumerate() {
                let K::Secret { account } = &f.kind else {
                    continue;
                };
                // Only probe SSH while its page is open; other accounts refresh on reload.
                let probe = if store::is_ssh_account(account) {
                    p == self.page
                } else {
                    reload
                };
                if probe {
                    self.probe_secret_status(n, p, i, account);
                }
            }
        }
    }
    pub(super) fn toggle_login(&mut self) {
        let enabled = !self.login.is_enabled();
        if let Some(n) = &self.native {
            n.panel.update(move |s, _| s.request_login(Some(enabled)));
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
                        command: CommandId("manage"),
                    },
                    tx,
                )
            });
        }
    }
}

#[test]
fn reload_applies_external_updates_to_running_shell() {
    use crate::{config::UpdateSettings, update::feed::Channel};
    let (_dir, store) = super::tests::temporary("");
    let shell = Shell::new(None, vec![], vec![]);
    let registry = shell.registry.clone();
    let panel = App::new(crate::spec()).with_state(shell);
    let window = app();
    let (jobs, rx) = mpsc::channel();
    let mut prefs = Preferences::new(vec![], &Config::default(), &toml::Table::new());
    prefs.native = Some(Native {
        panel: panel.handle(),
        window: window.handle(),
        registry,
        jobs,
        store: store.clone(),
        tray: None,
    });
    let mut rt = panel.headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
    assert_eq!(rt.state.updates.settings, UpdateSettings::default());
    std::fs::write(
        store.path.unwrap(),
        "[updates]\nchannel = 'dev'\ncheck = false\n",
    )
    .unwrap();
    prefs.reload(None);
    // Run the queued job synchronously with the existing shortcut already registered.
    let mut active = Active::new();
    active.insert(None, ("alt+space".parse().unwrap(), ShortcutId(1)));
    rx.try_recv().unwrap()(&mut active);
    rt.frame(0.);
    assert_eq!(
        rt.state.updates.settings,
        UpdateSettings {
            channel: Channel::Dev,
            check: false
        }
    );
}
