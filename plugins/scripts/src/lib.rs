#[cfg(test)]
mod catalog_props;
#[cfg(test)]
mod exec_props;
mod header;
#[cfg(test)]
mod props;
#[cfg(test)]
mod reload_props;
mod runner;
#[cfg(test)]
mod schema_props;
#[cfg(test)]
mod tests;
mod view;

use header::{Header, Mode};
use runner::{Process, Runner};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sigil_core::settings::{FieldKind, SettingField, SettingValue, SettingsSchema};
use sigil_core::{
    Action, Clip, Effect, Event, Host, Icon, ImageSrc, Item, Manifest, Outcome, Payload, Plugin,
    Shortcut, Topic,
};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak, mpsc},
    time::{Duration, Instant},
};

// A concurrent fork can inherit a writable script descriptor until exec.
#[cfg(test)]
static PROCESS_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Settings for `[plugins.scripts]` in Sigil configuration.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Additional trusted script directories. A leading `~` component denotes home.
    pub extra_dirs: Vec<PathBuf>,
}

fn expand_home(path: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let rest = path.strip_prefix("~").ok()?;
    Some(home?.join(rest))
}

#[cfg(test)]
#[tear_pbt::test]
fn configured_home_folders_publish_scripts() {
    use catalog_props::{Service, executable};
    use sigil_core::Registry;
    use tear_pbt::prelude::*;

    property(
        gens::constant_from([
            ("~", ""),
            ("~/tools", "tools"),
            ("~/my tools/bin", "my tools/bin"),
        ]),
        |_, (configured, suffix)| {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            let folder = home.join(suffix);
            fs::create_dir_all(&folder).unwrap();
            let script = folder.join("hello");
            executable(&script, "# @sigil.title Hello\n");
            let settings = Settings {
                extra_dirs: vec![
                    configured.into(),
                    "~other/bin".into(),
                    "local/~/bin".into(),
                    home.join("absolute"),
                ],
            };
            let mut scripts = Scripts::with_home(settings, Some(home));
            assert_eq!(
                &scripts.dirs[1..],
                [
                    folder,
                    "~other/bin".into(),
                    "local/~/bin".into(),
                    home.join("absolute")
                ]
            );
            scripts.dirs.retain(|dir| dir.starts_with(home));
            let plugin = Arc::new(scripts);
            let registry =
                Registry::new(vec![plugin.clone()], Arc::new(Service::default())).unwrap();
            registry.start();
            assert!(
                plugin
                    .state
                    .lock()
                    .unwrap()
                    .entries
                    .contains_key(script.to_str().unwrap())
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

/// Controls for the Scripts settings page.
pub fn settings_schema() -> SettingsSchema {
    SettingsSchema {
        fields: vec![SettingField {
            key: "extra_dirs".into(),
            label: "Additional script folders".into(),
            help: "Only add trusted folders. Inline scripts can run automatically.".into(),
            kind: FieldKind::List,
            default: SettingValue::List(Vec::new()),
        }],
    }
}

#[derive(PartialEq, Default)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(PartialEq)]
struct Script {
    fingerprint: [u8; 32],
    stamp: Stamp,
    path: PathBuf,
    header: Header,
}

fn icon(dir: &Path, value: Option<&str>) -> Icon {
    match value {
        None => Icon::Symbol("terminal"),
        Some(s) if !s.is_ascii() && !s.contains(['/', '.']) => Icon::Emoji(s.into()),
        Some(s) => Icon::Image(ImageSrc::File(dir.join(s))),
    }
}

impl Script {
    fn dir(&self) -> &Path {
        self.path.parent().unwrap()
    }
    fn item(&self, revision: u64) -> Item {
        use header::Kind;
        use sigil_core::{Argument, FieldKind};
        let arguments = self
            .header
            .args
            .iter()
            .enumerate()
            .map(|(i, arg)| Argument {
                placeholder: if arg.placeholder.is_empty() {
                    format!("Argument {}", i + 1)
                } else {
                    arg.placeholder.clone()
                },
                optional: arg.optional,
                kind: match arg.kind {
                    Kind::Text => FieldKind::Text,
                    Kind::Password => FieldKind::Password,
                    Kind::Dropdown => FieldKind::Dropdown(
                        arg.data
                            .iter()
                            .map(|row| (row.value.clone(), row.title.clone()))
                            .collect(),
                    ),
                },
            })
            .collect();
        let path = self.path.to_str().unwrap();
        let mut item = Item::new(
            path,
            &self.header.title,
            Action::new("Run", Payload(format!("{revision}:{path}").into())),
        )
        .arguments(arguments)
        .icon(icon(self.dir(), self.header.icon.as_deref()))
        .action(
            Action::new("Show Script in Finder", Effect::Reveal(self.path.clone()))
                .shortcut(Shortcut("cmd+enter")),
        )
        .action(
            Action::new("Copy Path", Effect::Copy(Clip::text(path)))
                .shortcut(Shortcut("cmd+shift+c")),
        );
        item.subtitle = self
            .header
            .package
            .clone()
            .or_else(|| self.header.description.clone());
        item
    }
}

struct Preview {
    header: Header,
    stamp: Stamp,
    bytes: Vec<u8>,
    reader: BufReader<std::io::Take<fs::File>>,
}

// Bounded metadata check for activation and form submission.
fn preview(path: &Path) -> Option<Preview> {
    use std::os::unix::fs::OpenOptionsExt;
    // Inspect the same target we read, without blocking if a link now leads to a FIFO.
    if !path.is_file() {
        return None;
    }
    let file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    let mut reader = BufReader::new(file.take(256 * 1024));
    let mut bytes = vec![];
    for _ in 0..64 {
        if reader.read_until(b'\n', &mut bytes).ok()? == 0 {
            break;
        }
    }
    // Never execute with a partial header: it may omit a confirmation flag.
    if bytes.len() == 256 * 1024
        && meta.len() > bytes.len() as u64
        && bytes.iter().filter(|&&b| b == b'\n').count() < 64
    {
        eprintln!("Skipping {}: oversized header", path.display());
        return None;
    }
    let header = header::parse(&String::from_utf8_lossy(&bytes))
        .map_err(|e| eprintln!("Skipping {}: {e}", path.display()))
        .ok()?;
    use std::os::unix::fs::MetadataExt;
    let stamp = Stamp {
        dev: meta.dev(),
        ino: meta.ino(),
        len: meta.len(),
        modified: meta.modified().ok(),
    };
    Some(Preview {
        header,
        stamp,
        bytes,
        reader,
    })
}

// Workers only: include the entire body, including any prefetched bytes.
fn read_script(path: PathBuf) -> Option<Script> {
    let Preview {
        header,
        stamp,
        bytes,
        mut reader,
    } = preview(&path)?;
    let mut hash = Sha256::new();
    hash.update(&bytes);
    reader.get_mut().set_limit(u64::MAX);
    std::io::copy(&mut reader, &mut hash).ok()?;
    Some(Script {
        path,
        header,
        stamp,
        fingerprint: hash.finalize().into(),
    })
}

type TimerJob = Box<dyn FnOnce(mpsc::Receiver<()>) + Send>;
type Schedule = Arc<dyn Fn(Duration, mpsc::Receiver<()>, TimerJob) + Send + Sync>;

fn schedule(delay: Duration, rx: mpsc::Receiver<()>, job: TimerJob) {
    std::thread::spawn(move || {
        if rx.recv_timeout(delay) == Err(mpsc::RecvTimeoutError::Timeout) {
            job(rx)
        }
    });
}

struct Entry {
    revision: u64,
    script: Arc<Script>,
    item: Item,
    // Dropping the sender interrupts the timer on removal or shutdown.
    timer: Option<mpsc::Sender<()>>,
}
impl Entry {
    fn new(script: Script) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let revision = NEXT.fetch_add(1, Ordering::Relaxed);
        Self {
            revision,
            item: script.item(revision),
            script: Arc::new(script),
            timer: None,
        }
    }
}

#[derive(Default)]
struct State {
    entries: BTreeMap<String, Entry>,
    stopped: bool,
    scanning: bool,
    last: Option<Instant>,
}
impl State {
    fn replace(&mut self, key: &str, fresh: Option<Script>) {
        self.entries.remove(key);
        if let Some(new) = fresh {
            // A replacement may only start a new timer on a fresh scan.
            self.entries.insert(key.to_owned(), Entry::new(new));
        }
    }
    fn publish(&self, host: &Host) {
        host.publish(self.entries.values().map(|e| e.item.clone()).collect())
    }
}

/// Discovers executable script commands and manages automatic inline refreshes.
/// Only configure trusted directories: eligible inline scripts run on discovery.
pub struct Scripts {
    schedule: Schedule,
    dirs: Vec<PathBuf>,
    state: Arc<Mutex<State>>,
    runner: Arc<dyn Runner>,
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
}

impl Scripts {
    /// Scan Sigil's platform config directory's `scripts` folder plus
    /// [Settings::extra_dirs]. Missing directories are never created.
    pub fn new(settings: Settings) -> Self {
        Self::with_home(settings, env::home_dir().as_deref())
    }

    fn with_home(settings: Settings, home: Option<&Path>) -> Self {
        let config = if cfg!(target_os = "macos") {
            None
        } else {
            env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        }
        .or_else(|| home.map(|p| p.join(".config")));
        let extra_dirs = settings
            .extra_dirs
            .into_iter()
            .map(|dir| expand_home(&dir, home).unwrap_or(dir));
        Self::from_dirs(
            config
                .into_iter()
                .map(|p| p.join("sigil/scripts"))
                .chain(extra_dirs)
                .collect(),
        )
    }
    /// Scan only these directories, without adding the platform default.
    pub fn from_dirs(dirs: Vec<PathBuf>) -> Self {
        Self {
            dirs,
            schedule: Arc::new(schedule),
            state: Arc::default(),
            runner: Arc::new(Process(Duration::from_secs(60))),
            now: Arc::new(Instant::now),
        }
    }
    fn refresh(&self, host: &Host) {
        {
            let mut state = self.state.lock().unwrap();
            if state.stopped
                || state.scanning
                || state.last.is_some_and(|t| {
                    (self.now)().saturating_duration_since(t) <= Duration::from_secs(30)
                })
            {
                return;
            }
            state.scanning = true;
        }
        let dirs = self.dirs.clone();
        let weak = Arc::downgrade(&self.state);
        let runner = self.runner.clone();
        let now = self.now.clone();
        let schedule = self.schedule.clone();
        let publisher = host.clone();
        host.spawn(move || {
            let Some(shared) = weak.upgrade() else { return };
            let mut entries = BTreeMap::new();
            for dir in dirs {
                let Ok(dir) = std::path::absolute(dir) else {
                    continue;
                };
                let Ok(files) = fs::read_dir(dir) else {
                    continue;
                };
                for file in files.flatten() {
                    if shared.lock().unwrap().stopped {
                        return;
                    }
                    let path = file.path();
                    let Some(key) = path.to_str().map(str::to_owned) else {
                        continue;
                    };
                    if let Some(script) = read_script(path) {
                        entries.insert(key, Entry::new(script));
                    }
                }
            }
            let mut state = shared.lock().unwrap();
            if state.stopped {
                return;
            }
            let mut changed = entries.len() != state.entries.len();
            let mut start = vec![];
            for (key, entry) in &mut entries {
                // Retain the action revision only for an identical file stamp and header.
                if let Some(old) = state
                    .entries
                    .remove(key)
                    .filter(|old| old.script == entry.script)
                {
                    *entry = old;
                } else {
                    changed = true;
                }
                let h = &entry.script.header;
                if h.mode == Mode::Inline
                    && h.args.is_empty()
                    && !h.confirm
                    && entry.timer.is_none()
                {
                    let (tx, rx) = mpsc::channel();
                    entry.timer = Some(tx);
                    start.push((entry.script.clone(), rx));
                }
            }
            state.entries = entries;
            state.last = Some(now());
            state.scanning = false;
            if changed {
                state.publish(&publisher);
            }
            drop(state);
            for (script, rx) in start {
                inline(
                    script,
                    rx,
                    weak.clone(),
                    runner.clone(),
                    publisher.clone(),
                    schedule.clone(),
                );
            }
        });
    }
}

fn inline(
    script: Arc<Script>,
    rx: mpsc::Receiver<()>,
    state: Weak<Mutex<State>>,
    runner: Arc<dyn Runner>,
    host: Host,
    schedule: Schedule,
) {
    let publisher = host.clone();
    host.spawn(move || {
        if rx
            .try_recv()
            .is_err_and(|e| e == mpsc::TryRecvError::Disconnected)
        {
            return;
        }
        let fresh = read_script(script.path.clone());
        {
            let Some(shared) = state.upgrade() else {
                return;
            };
            let mut state = shared.lock().unwrap();
            let key = script.path.to_str().unwrap();
            if !state
                .entries
                .get(key)
                .is_some_and(|entry| Arc::ptr_eq(&entry.script, &script))
            {
                return;
            }
            if fresh.as_ref() != Some(script.as_ref()) {
                state.replace(key, fresh);
                state.publish(&publisher);
                return;
            }
        }
        let mut line = Vec::new();
        let cancelled = || matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        let status = runner.run_inline(&script, &cancelled, &mut |stderr, bytes| {
            if !stderr && !line.ends_with(b"\n") && line.len() < 8192 {
                let end = bytes
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(bytes.len(), |i| i + 1);
                line.extend_from_slice(&bytes[..end]);
            }
        });
        {
            let Some(shared) = state.upgrade() else {
                return;
            };
            let mut state = shared.lock().unwrap();
            let Some(entry) = state.entries.get_mut(script.path.to_str().unwrap()) else {
                return;
            };
            if !Arc::ptr_eq(&entry.script, &script) {
                return;
            }
            entry.item.subtitle = Some(
                failure(&status)
                    .unwrap_or_else(|| String::from_utf8_lossy(&line).trim_end().to_owned()),
            );
            state.publish(&publisher);
        }
        let next = schedule.clone();
        schedule(
            script.header.refresh,
            rx,
            Box::new(move |rx| inline(script, rx, state, runner, publisher, next)),
        );
    });
}

const CHANGED: &str = "Script changed — run it again";

#[derive(Clone)]
struct Manual {
    state: Arc<Mutex<State>>,
    runner: Arc<dyn Runner>,
}

impl Manual {
    fn header_current(&self, script: &Script, host: &Host) -> bool {
        if preview(&script.path)
            .is_some_and(|p| p.stamp == script.stamp && p.header == script.header)
        {
            return true;
        }
        // A replacement needs its own complete fingerprint before publication.
        let manual = self.clone();
        let path = script.path.clone();
        let publisher = host.clone();
        host.spawn(move || {
            let fresh = read_script(path.clone());
            manual.republish(&path, fresh, &publisher);
        });
        false
    }

    fn republish(&self, path: &Path, fresh: Option<Script>, host: &Host) {
        let mut state = self.state.lock().unwrap();
        if state.stopped {
            return;
        }
        let key = path.to_str().unwrap();
        // A scan may already have published the replacement while a form was open.
        if state.entries.get(key).map(|e| e.script.as_ref()) != fresh.as_ref() {
            state.replace(key, fresh);
        }
        state.publish(host);
    }

    // A job may have waited in the host queue since activation or form submission.
    fn run(
        &self,
        host: &Host,
        script: &Script,
        args: &[String],
        output: &mut dyn FnMut(bool, &[u8]),
    ) -> Result<i32, String> {
        let fresh = read_script(script.path.clone());
        if fresh.as_ref() != Some(script) {
            self.republish(&script.path, fresh, host);
            return Err(CHANGED.into());
        }
        self.runner.run(script, args, output)
    }
}

fn failure(status: &Result<i32, String>) -> Option<String> {
    match status {
        Ok(0) => None,
        Ok(code) => Some(format!("Script failed: {code}")),
        Err(e) if e == CHANGED || e.starts_with("Working directory not found: ") => Some(e.clone()),
        Err(e) => Some(format!("Script failed: {e}")),
    }
}

impl Plugin for Scripts {
    fn manifest(&self) -> Manifest {
        Manifest::new("scripts", "Scripts").subscribe(Topic::PanelShown)
    }
    fn start(&self, host: Host) {
        self.refresh(&host)
    }
    fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        // Disconnect every timer, including any currently running inline job.
        state.entries.clear();
    }
    fn on_event(&self, event: &Event, host: &Host) {
        if matches!(event, Event::PanelShown) {
            self.refresh(host)
        }
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        self.perform_with_args(p, Vec::new(), host)
    }
    fn perform_with_args(&self, p: Payload, args: Vec<String>, host: &Host) -> Outcome {
        let Some((revision, path)) = p.0.split_once(':') else {
            return Outcome::Done(vec![Effect::Hud(CHANGED.into())]);
        };
        let script = self
            .state
            .lock()
            .unwrap()
            .entries
            .get(path)
            .filter(|entry| Some(entry.revision) == revision.parse().ok())
            .map(|e| e.script.clone());
        match script {
            Some(script) => view::run_with_args(
                script,
                Manual {
                    state: self.state.clone(),
                    runner: self.runner.clone(),
                },
                args,
                host,
            ),
            None => {
                self.state.lock().unwrap().publish(host);
                Outcome::Done(vec![Effect::Hud(CHANGED.into())])
            }
        }
    }
}
