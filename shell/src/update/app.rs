#[cfg(not(target_os = "macos"))]
use super::linux as platform;
#[cfg(target_os = "macos")]
use super::macos as platform;
use super::{
    UpdateError, download,
    download::FeedResponse,
    feed::{self, Channel},
    receipt, running_version, stage,
};
use crate::{Shell, config::UpdateSettings, effects::Hide, services::Workers};
use rune::Tx;
use semver::Version;
use sigil_core::{Action, Attention, Effect, Item, Payload, Services};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

pub const CHECK: &str = "\0sigil/update/check";
pub const RESTART: &str = "\0sigil/update/restart";

enum Phase {
    Idle,
    Checking,
    Downloading(Version),
    Failed,
    Restarting,
}
enum Offer {
    Staged {
        version: Version,
        staged: PathBuf,
    },
    Available {
        version: Version,
        notes_url: String,
        published_at: String,
    },
}
enum Outcome {
    Current(Option<String>),
    Unchanged,
    New(Offer),
}
enum Event {
    Due(u64),
    Downloading(u64, Version),
    Done(u64, Result<Outcome, UpdateError>),
    Restarted(io::Result<()>),
}
#[derive(Clone, Copy)]
struct Fetch {
    feed: fn(Channel, Option<&str>) -> Result<FeedResponse, UpdateError>,
    artifact: fn(&feed::Target) -> Result<Vec<u8>, UpdateError>,
}

pub struct Updates {
    pub settings: UpdateSettings,
    enabled: bool,
    phase: Phase,
    offer: Option<Offer>,
    manual: bool,
    fetch: Fetch,
    // Only cache an up-to-date response. Offers must recheck install eligibility.
    etag: Option<String>,
    send: Sender<Event>,
    recv: Receiver<Event>,
    generation: u64,
    // Automatic timers can change independently of a running check.
    timer_id: u64,
    scheduled_delay: Option<u64>,
    // Restart and channel changes invalidate results without stopping the worker.
    in_flight: Option<u64>,
    deferred_check: Option<bool>,
    retry: u64,
}

fn eligible(debug: bool, disabled: bool, fixture: bool, supported: bool) -> bool {
    !debug && !disabled && !fixture && supported
}
fn root(workers: &Workers) -> Option<PathBuf> {
    platform::self_update_root(
        &receipt::read(&workers.data_dir())?,
        &std::env::current_exe().ok()?,
    )
}
impl Fetch {
    fn check(
        self,
        channel: Channel,
        workers: &Workers,
        progress: impl Fn(Version),
        pending: Option<&Version>,
        etag: Option<&str>,
    ) -> Result<Outcome, UpdateError> {
        let (bytes, tag) = match (self.feed)(channel, etag)? {
            FeedResponse::Missing => return Ok(Outcome::Current(None)),
            FeedResponse::NotModified => return Ok(Outcome::Unchanged),
            FeedResponse::Body(bytes, tag) => (bytes, tag),
        };
        let key = feed::current_target().ok_or("This platform does not support updates")?;
        let feed = feed::parse(&bytes, channel)?;
        let feed::Offer::Newer {
            version,
            target,
            notes_url,
        } = feed::select(&feed, &running_version(), key)
        else {
            return Ok(Outcome::Current(tag));
        };
        if root(workers).is_none() {
            return Ok(Outcome::New(Offer::Available {
                version,
                notes_url,
                published_at: feed.release.published_at,
            }));
        }
        if pending.is_some_and(|v| !version.cmp_precedence(v).is_gt()) {
            return Ok(Outcome::Unchanged);
        }
        progress(version.clone());
        let bytes = (self.artifact)(&target)?;
        let staged = stage::stage(bytes, &version, key, &target, &workers.cache_dir())?;
        Ok(Outcome::New(Offer::Staged { version, staged }))
    }
}
impl Updates {
    pub fn new(fixture: bool) -> Self {
        let (send, recv) = mpsc::channel();
        Self {
            settings: Default::default(),
            enabled: eligible(
                cfg!(debug_assertions),
                super::disabled(),
                fixture,
                feed::current_target().is_some(),
            ),
            phase: Phase::Idle,
            offer: None,
            manual: false,
            fetch: Fetch {
                feed: download::fetch_feed,
                artifact: download::fetch_artifact,
            },
            etag: None,
            send,
            recv,
            generation: 0,
            timer_id: 0,
            scheduled_delay: None,
            in_flight: None,
            deferred_check: None,
            retry: 60,
        }
    }
    /// Stage a synthetic update for launcher fixtures without scheduling checks.
    pub(crate) fn stage_fixture(&mut self, version: Version) {
        self.enabled = true;
        self.settings.check = false;
        self.fetch = Fetch {
            feed: |_, _| Ok(FeedResponse::NotModified),
            artifact: |_| Err("fixture downloads are disabled".into()),
        };
        self.offer = Some(Offer::Staged {
            version,
            staged: PathBuf::new(),
        });
    }
    pub(crate) fn ready_item(&self) -> Option<Item> {
        let Offer::Staged { version, .. } = self.offer.as_ref()? else {
            return None;
        };
        self.enabled.then(|| {
            let title = format!("Restart to Update Sigil (v{version})");
            Item::new(
                "update/restart",
                title.clone(),
                Action::new(title, Payload(RESTART.into())),
            )
            .attention(Attention::Important)
        })
    }
    pub fn append_items(&self, items: &mut Vec<Item>) {
        if !self.enabled {
            return;
        }
        let title = "Check for Updates";
        items.push(Item::new(
            "update/check",
            title,
            Action::new(title, Payload(CHECK.into())),
        ));
        match &self.offer {
            Some(Offer::Staged { .. }) => items.extend(self.ready_item()),
            Some(Offer::Available {
                version,
                notes_url,
                published_at,
            }) => {
                let title = format!("Download Sigil v{version}");
                items.push(
                    Item::new(
                        "update/download",
                        title.clone(),
                        Action::new(title, Effect::OpenUrl(notes_url.clone())),
                    )
                    .subtitle(published_at),
                );
            }
            _ => {}
        }
    }
    fn schedule(&mut self, workers: &Arc<Workers>, seconds: u64) {
        if !self.enabled || !self.settings.check {
            return;
        }
        self.timer_id += 1;
        self.scheduled_delay = Some(seconds);
        let id = self.timer_id;
        let send = self.send.clone();
        let weak = Arc::downgrade(workers);
        workers.spawn_after(
            Duration::from_secs(seconds),
            Box::new(move || {
                if let Some(w) = weak.upgrade() {
                    let _ = send.send(Event::Due(id));
                    w.wake();
                }
            }),
        );
    }
    fn finished(&mut self, result: Result<Outcome, UpdateError>) -> (u64, Option<String>) {
        match result {
            Err(e) => {
                self.phase = Phase::Failed;
                let delay = self.retry;
                self.retry = (delay * 2).min(3600);
                (delay, self.manual.then(|| format!("Update failed: {e}")))
            }
            Ok(outcome) => {
                self.retry = 60;
                self.phase = Phase::Idle;
                let fresh = matches!(outcome, Outcome::New(Offer::Staged { .. }));
                match outcome {
                    Outcome::Current(tag) => {
                        self.offer = None;
                        self.etag = tag;
                    }
                    Outcome::New(offer) => {
                        self.offer = Some(offer);
                        self.etag = None;
                    }
                    Outcome::Unchanged => {}
                }
                let message = match &self.offer {
                    None if self.manual => {
                        Some(format!("Sigil v{} is up to date", running_version()))
                    }
                    Some(Offer::Available { version, .. }) if self.manual => {
                        Some(format!("Download Sigil v{version}"))
                    }
                    Some(Offer::Staged { version, .. }) if self.manual || fresh => {
                        Some(format!("Sigil v{version} is ready — restart to update"))
                    }
                    _ => None,
                };
                (
                    match self.settings.channel {
                        Channel::Stable => 3600,
                        Channel::Dev => 600,
                    },
                    message,
                )
            }
        }
    }
}
impl Shell {
    pub fn start_updates(&mut self) {
        self.updates.schedule(&self.workers, 10)
    }
    /// Applies `[updates]` saved from Settings while Sigil runs.
    pub fn apply_update_settings(&mut self, settings: UpdateSettings) {
        let u = &mut self.updates;
        let old = std::mem::replace(&mut u.settings, settings);
        if old == settings || !u.enabled || matches!(u.phase, Phase::Restarting) {
            return;
        }
        if old.channel != settings.channel {
            u.generation += 1;
            u.phase = Phase::Idle;
            u.offer = None;
            u.etag = None;
            u.retry = 60;
            u.deferred_check = None;
            self.publish_sigil();
        } else if !settings.check && u.deferred_check == Some(false) {
            u.deferred_check = None;
        }
        self.updates.scheduled_delay = None;
        self.start_updates();
    }
    pub fn check_updates(&mut self, manual: bool, tx: &mut Tx) {
        let u = &mut self.updates;
        if !u.enabled || (!manual && !u.settings.check) {
            return;
        }
        match &u.phase {
            Phase::Restarting => return,
            Phase::Checking => {
                u.manual |= manual;
                return;
            }
            Phase::Downloading(v) => {
                if manual {
                    u.manual = true;
                    let msg = format!("Downloading Sigil v{v}…");
                    self.feedback(msg, Hide::Never, tx)
                }
                return;
            }
            _ => {}
        }
        if u.in_flight.is_some() {
            // The retry timer fired before a superseded check returned.
            *u.deferred_check.get_or_insert(false) |= manual;
            return;
        }
        u.manual = manual;
        u.scheduled_delay = None;
        u.generation += 1;
        let id = u.generation;
        u.in_flight = Some(id);
        u.phase = Phase::Checking;
        let workers = self.workers.clone();
        let channel = u.settings.channel;
        let fetch = u.fetch;
        let etag = u.etag.clone();
        let send = u.send.clone();
        let staged = match &u.offer {
            Some(Offer::Staged { version, .. }) => Some(version.clone()),
            _ => None,
        };
        self.workers.spawn(Box::new(move || {
            let progress = |version| {
                let _ = send.send(Event::Downloading(id, version));
                workers.wake();
            };
            let result = fetch.check(
                channel,
                &workers,
                progress,
                staged.as_ref(),
                etag.as_deref(),
            );
            let _ = send.send(Event::Done(id, result));
            workers.wake();
        }));
    }
    pub fn collect_updates(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        // Snapshot the queue: fixture timers run synchronously.
        for event in self.updates.recv.try_iter().collect::<Vec<_>>() {
            changed = true;
            let u = &mut self.updates;
            match event {
                Event::Due(id) => {
                    if id == u.timer_id && u.scheduled_delay.take().is_some() {
                        self.check_updates(false, tx)
                    }
                }
                Event::Downloading(id, version) if id == u.generation => {
                    let message = format!("Downloading Sigil v{version}…");
                    u.phase = Phase::Downloading(version);
                    if u.manual {
                        self.feedback(message, Hide::Never, tx)
                    }
                }
                Event::Done(id, result) => {
                    if u.in_flight == Some(id) {
                        u.in_flight = None;
                    }
                    if id != u.generation {
                        if let Some(manual) = u.deferred_check.take() {
                            self.check_updates(manual, tx);
                        }
                        continue;
                    }
                    let (delay, message) = u.finished(result);
                    // Enabling automatic checks mid-fetch already set a ten-second timer.
                    if u.scheduled_delay.is_none() {
                        u.schedule(&self.workers, delay);
                    }
                    self.publish_sigil();
                    if let Some(message) = message {
                        self.feedback(message, Hide::Never, tx)
                    }
                }
                Event::Restarted(Ok(())) => tx.quit(),
                Event::Restarted(Err(error)) => {
                    u.phase = Phase::Idle;
                    u.schedule(&self.workers, 10);
                    self.feedback(format!("Update failed: {error}"), Hide::Never, tx);
                }
                _ => {} // A restart or channel change superseded this check.
            }
        }
        changed
    }
    pub fn install_on_quit(&mut self, _: &mut Tx) {
        if let Some(Offer::Staged { version, staged }) = self.updates.offer.take()
            && let Err(error) = install(&self.workers, version, staged)
        {
            eprintln!("Update failed: {error}")
        }
    }
    pub fn restart_to_update(&mut self) {
        let u = &mut self.updates;
        if !matches!(u.offer, Some(Offer::Staged { .. })) {
            return;
        }
        // Transfer ownership so quit cannot install twice. A failed attempt
        // must fetch a fresh stage, even if the version has not changed.
        let Some(Offer::Staged { version, staged }) = u.offer.take() else {
            return;
        };
        u.generation += 1;
        u.scheduled_delay = None;
        u.phase = Phase::Restarting;
        let send = u.send.clone();
        let workers = self.workers.clone();
        self.publish_sigil();
        self.workers.spawn(Box::new(move || {
            let result = install(&workers, version, staged)
                .and_then(|root| platform::relaunch_after_exit(&root));
            let _ = send.send(Event::Restarted(result));
            workers.wake();
        }));
    }
}
fn install(workers: &Workers, version: Version, staged: PathBuf) -> io::Result<PathBuf> {
    let root = root(workers)
        .ok_or_else(|| io::Error::other("The installation receipt no longer matches Sigil"))?;
    #[cfg(target_os = "macos")]
    {
        let _ = version;
        platform::install(&staged, &root)?;
    }
    #[cfg(not(target_os = "macos"))]
    platform::install(&staged, &root, &version)?;
    Ok(root)
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "app_props.rs"]
mod app_props;
