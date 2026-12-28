//! Application discovery and launch actions for the root catalog.
#[cfg(test)]
mod props;
mod scan;
#[cfg(test)]
mod tests;

use sigil_core::{Effect, Event, Host, Manifest, Outcome, Payload, Plugin, Topic};
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Application directories in descending precedence.
#[derive(Clone)]
pub struct AppRoots(Vec<PathBuf>);

impl AppRoots {
    /// Use application directories directly, without appending XDG suffixes.
    pub fn from_dirs(dirs: Vec<PathBuf>) -> Self {
        Self(dirs)
    }

    /// Search application directories and the Finder bundle on macOS.
    #[cfg(target_os = "macos")]
    pub fn platform_default() -> Self {
        let mut dirs = vec![
            PathBuf::from("/Applications"),
            PathBuf::from("/Applications/Utilities"),
            PathBuf::from("/System/Applications"),
            PathBuf::from("/System/Applications/Utilities"),
            PathBuf::from("/System/Library/CoreServices/Applications"),
            PathBuf::from("/System/Library/CoreServices/Finder.app"),
        ];
        dirs.extend(env::home_dir().map(|home| home.join("Applications")));
        Self(dirs)
    }

    /// Resolve XDG application directories, with user entries taking precedence.
    #[cfg(not(target_os = "macos"))]
    pub fn platform_default() -> Self {
        let user = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".local/share")));
        let system = env::var_os("XDG_DATA_DIRS")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        Self(
            user.into_iter()
                .chain(env::split_paths(&system).filter(|p| p.is_absolute()))
                .map(|dir| dir.join("applications"))
                .collect(),
        )
    }
}

#[derive(Default)]
enum Scan {
    #[default]
    New,
    Running,
    Finished(Instant),
}

// Capture the guard before submitting the job so even a discarded closure releases it.
struct ScanGuard {
    state: Arc<Mutex<Scan>>,
    next: Scan,
}

impl ScanGuard {
    fn finish(mut self, at: Instant) {
        self.next = Scan::Finished(at);
    }
}

impl Drop for ScanGuard {
    fn drop(&mut self) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = std::mem::take(&mut self.next);
    }
}

type Helper = dyn Fn(Command) -> std::io::Result<bool> + Send + Sync;

/// Publishes a replacement catalog after each scan, with at most one scan in flight.
pub struct Apps {
    roots: AppRoots,
    run: Arc<Helper>,
    scan: Arc<Mutex<Scan>>,
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
}

impl Apps {
    /// Construct an idle plugin; discovery begins when the registry starts.
    pub fn new(roots: AppRoots) -> Self {
        Self {
            roots,
            run: Arc::new(run_helper),
            scan: Arc::default(),
            now: Arc::new(Instant::now),
        }
    }

    fn refresh(&self, host: &Host) {
        {
            let mut state = self.scan.lock().unwrap_or_else(|e| e.into_inner());
            match *state {
                Scan::Running => return,
                Scan::Finished(at)
                    if (self.now)().saturating_duration_since(at) <= Duration::from_secs(60) =>
                {
                    return;
                }
                _ => *state = Scan::Running,
            }
        }
        let roots = self.roots.clone();
        let guard = ScanGuard {
            state: self.scan.clone(),
            next: Scan::New,
        };
        let now = self.now.clone();
        let publisher = host.clone();
        host.spawn(move || {
            let items = if cfg!(target_os = "macos") {
                scan::bundles(&roots.0)
            } else {
                scan::desktops(&roots.0)
            };
            publisher.publish(items);
            guard.finish(now());
        });
    }
}

impl Plugin for Apps {
    fn manifest(&self) -> Manifest {
        Manifest::new("apps", "Applications").subscribe(Topic::PanelShown)
    }

    fn start(&self, host: Host) {
        self.refresh(&host);
    }

    fn on_event(&self, ev: &Event, host: &Host) {
        if matches!(ev, Event::PanelShown) {
            self.refresh(host);
        }
    }

    fn perform(&self, payload: Payload, host: &Host) -> Outcome {
        let path = Path::new(payload.0.as_ref());
        let Some(commands) = launch_commands(&self.roots, path) else {
            return Outcome::Done(vec![Effect::Hud("Invalid application path".into())]);
        };
        let run = self.run.clone();
        let worker = host.clone();
        host.spawn(move || {
            if !commands.into_iter().any(|cmd| matches!(run(cmd), Ok(true))) {
                let name = display_name(Path::new(payload.0.as_ref()));
                worker.emit(vec![Effect::Hud(format!("Could not launch {name}"))]);
            }
        });
        Outcome::Done(vec![Effect::Close])
    }
}

fn run_helper(mut command: Command) -> std::io::Result<bool> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    poll_helper(
        child,
        |child| child.try_wait().map(|status| status.map(|s| s.success())),
        || start.elapsed(),
        std::thread::sleep,
        |mut child| {
            let _ = child.wait();
        },
    )
}

fn poll_helper<C>(
    mut child: C,
    mut poll: impl FnMut(&mut C) -> std::io::Result<Option<bool>>,
    elapsed: impl Fn() -> Duration,
    mut sleep: impl FnMut(Duration),
    reap: impl FnOnce(C),
) -> std::io::Result<bool> {
    const LIMIT: Duration = Duration::from_secs(1);
    const INTERVAL: Duration = Duration::from_millis(10);
    loop {
        // Check the deadline before polling: a failure observed only after an overshot sleep
        // must not trigger the fallback, because the slow helper may already have launched the app.
        let remaining = LIMIT.saturating_sub(elapsed());
        if remaining.is_zero() {
            reap(child);
            return Ok(true);
        }
        match poll(&mut child) {
            Ok(Some(success)) => return Ok(success),
            Err(error) => {
                reap(child);
                return Err(error);
            }
            Ok(None) => {}
        }
        sleep(INTERVAL.min(remaining));
    }
}

fn display_name(path: &Path) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| scan::desktop(String::new(), path, &text))
        .map(|item| item.title)
        .unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
}

fn launch_commands(roots: &AppRoots, path: &Path) -> Option<[Command; 2]> {
    let id = roots
        .0
        .iter()
        .find_map(|root| scan::desktop_id(root, path))?;
    let mut gio = Command::new("gio");
    gio.arg("launch").arg(path);
    let mut gtk = Command::new("gtk-launch");
    gtk.arg(id);
    Some([gio, gtk])
}
