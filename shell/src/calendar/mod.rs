//! Private launcher results, outside the searchable catalog.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos;

use sigil_calendar::{Access, Event, Failure, Meeting, MeetingIdentity, Provider};
use sigil_core::{Hit, Host, ItemKey, Manifest, Plugin, Query, Topic};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

struct Inert(Access);
impl Provider for Inert {
    fn access(&self) -> Access {
        self.0
    }
    fn request(&self, done: Box<dyn FnOnce(Result<Access, Failure>) + Send>) {
        done(Ok(self.0));
    }
    fn events(&self, _: i64, _: i64) -> Result<Vec<Event>, Failure> {
        Ok(Vec::new())
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn access() -> Access {
    macos::access()
}
#[cfg(target_os = "macos")]
pub(crate) fn provider() -> Arc<dyn Provider> {
    macos::provider()
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn access() -> Access {
    Access::Unsupported
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn provider() -> Arc<dyn Provider> {
    Arc::new(Inert(access()))
}

pub(crate) struct Snapshot {
    generation: u64,
    access: Access,
    meetings: Vec<Meeting>,
    host: Option<Host>,
    pending: bool,
    requested: bool,
    version: u64,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            generation: 0,
            access: Access::Unknown,
            meetings: Vec::new(),
            host: None,
            pending: false,
            requested: false,
            version: 0,
        }
    }
}

impl Snapshot {
    fn clear(&mut self, access: Access) {
        self.generation += 1;
        self.pending = false;
        self.access = access;
        self.meetings.clear();
        self.version += 1;
    }
    fn current(&self, generation: u64) -> bool {
        self.generation == generation && self.host.as_ref().is_some_and(Host::is_active)
    }
}

/// One meeting from the readable snapshot, without any URL.
/// `identity` (event id + start) stays stable across failed reads that
/// clear the snapshot and reissue opaque keys; `key`/`links` keys do not.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Reminder {
    pub(crate) title: String,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) key: ItemKey,
    pub(crate) links: Vec<(ItemKey, String)>,
    pub(crate) identity: MeetingIdentity,
}

/// `select` only builds a Meeting around a validated destination, so
/// every Meeting is joinable and this projection cannot fail.
impl From<&Meeting> for Reminder {
    fn from(meeting: &Meeting) -> Self {
        Self {
            title: meeting.title.clone(),
            start: meeting.start,
            end: meeting.end,
            key: meeting.key.clone(),
            links: meeting.labeled_destinations(),
            identity: meeting.identity(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Calendar {
    pub(crate) reminder_seconds: Option<u64>,
    provider: Arc<dyn Provider>,
    state: Arc<Mutex<Snapshot>>,
}

// A worker queue can discard a job without ever calling it.
struct ReadJob {
    calendar: Calendar,
    generation: u64,
}

impl Drop for ReadJob {
    fn drop(&mut self) {
        let Ok(mut state) = self.calendar.state.lock() else {
            return;
        };
        if state.pending && state.current(self.generation) {
            state.clear(Access::Unknown);
            let host = state.host.clone().unwrap();
            drop(state);
            host.wake();
        }
    }
}

impl Calendar {
    #[cfg(test)]
    pub(crate) fn expire_meetings(&self) {
        for meeting in &mut self.state.lock().unwrap().meetings {
            meeting.end = now();
        }
    }

    pub(crate) fn new(provider: Arc<dyn Provider>, state: Arc<Mutex<Snapshot>>) -> Self {
        Self {
            reminder_seconds: Some(60),
            provider,
            state,
        }
    }
    pub(crate) fn fixture(events: Vec<Event>) -> Arc<Self> {
        let snapshot = Snapshot {
            meetings: sigil_calendar::select(events, now(), &[]),
            access: Access::Readable,
            version: 1,
            ..Default::default()
        };
        Arc::new(Self::new(
            Arc::new(Inert(Access::Readable)),
            Arc::new(Mutex::new(snapshot)),
        ))
    }
    pub(crate) fn version(&self) -> u64 {
        self.state.lock().unwrap().version
    }

    /// Whether reminder access is still valid. Rechecks current access
    /// (never prompts) and the active instance; called while the popup is
    /// displayed and may clear a stale readable snapshot if permission was
    /// lost. An already-denied snapshot is left alone so pending reads
    /// keep running.
    pub(crate) fn recheck_reminder_access(&self) -> bool {
        let access = self.provider.access();
        let mut state = self.state.lock().unwrap();
        if access != Access::Readable {
            if state.access == Access::Readable {
                state.clear(access);
            }
            return false;
        }
        state.access == Access::Readable
            && !state.host.as_ref().is_some_and(|host| !host.is_active())
    }

    /// Run `f` over the active snapshot's meetings (sorted by start)
    /// under a short lock. Unreadable or inactive snapshots read as empty.
    /// `f` must not call back into Calendar or the provider: no URLs are
    /// read and no clones are made unless `f` asks for them.
    pub(crate) fn with_meetings<R>(&self, f: impl FnOnce(&[Meeting]) -> R) -> R {
        let state = self.state.lock().unwrap();
        if state.access != Access::Readable
            || state.host.as_ref().is_some_and(|host| !host.is_active())
        {
            return f(&[]);
        }
        f(&state.meetings)
    }

    /// Fixture/test snapshot of every meeting. Production reminder
    /// scheduling uses `with_meetings` and projects only the chosen meeting.
    pub(crate) fn reminders(&self) -> Vec<Reminder> {
        self.with_meetings(|meetings| meetings.iter().map(Reminder::from).collect())
    }

    pub(crate) fn rows(&self, query: &Query) -> Vec<Hit> {
        self.with_meetings(|meetings| sigil_calendar::rows(meetings, query, now()))
    }

    pub(crate) fn destination(&self, key: &ItemKey) -> Option<String> {
        let access = self.provider.access();
        let mut state = self.state.lock().unwrap();
        if access != Access::Readable {
            state.clear(access);
            return None;
        }
        if state.host.as_ref().is_some_and(|host| !host.is_active()) {
            return None;
        }
        let now = now();
        for meeting in &state.meetings {
            if let Some(url) = sigil_calendar::destination(meeting, key, now) {
                return Some(url.to_owned());
            }
        }
        None
    }

    // Only the settings worker calls this after an explicit enable.
    pub(crate) fn request_access(&self, done: impl FnOnce() + Send + 'static) {
        if !matches!(self.provider.access(), Access::Unknown | Access::WriteOnly) {
            return;
        }
        {
            let mut state = self.state.lock().unwrap();
            if state.requested || !state.host.as_ref().is_some_and(Host::is_active) {
                return;
            }
            state.requested = true;
        }
        let calendar = self.clone();
        self.provider.request(Box::new(move |result| {
            let mut state = calendar.state.lock().unwrap();
            if !state.host.as_ref().is_some_and(Host::is_active) {
                return;
            }
            let access = match result {
                Ok(access) | Err(Failure::Access(access)) => access,
                Err(Failure::Unavailable) => Access::Unknown,
            };
            state.clear(access);
            drop(state);
            if access == Access::Readable {
                calendar.refresh();
            }
            done();
        }));
    }

    fn schedule(&self, host: Host) {
        let calendar = self.clone();
        let worker = host.clone();
        host.spawn_after(Duration::from_secs(60), move || {
            if !worker.is_active() {
                return;
            }
            calendar.refresh();
            calendar.schedule(worker);
        });
    }

    fn refresh(&self) {
        let mut state = self.state.lock().unwrap();
        let Some(host) = state.host.clone() else {
            return;
        };
        if !host.is_active() || state.pending {
            return;
        }
        state.pending = true;
        state.generation += 1;
        let generation = state.generation;
        drop(state);
        let job = ReadJob {
            calendar: self.clone(),
            generation,
        };
        host.spawn(move || job.calendar.read(job.generation));
    }

    fn read(&self, generation: u64) {
        let previous = {
            let state = self.state.lock().unwrap();
            if !state.current(generation) {
                return;
            }
            state.meetings.clone()
        };
        let from = now();
        let result = match self.provider.access() {
            Access::Readable => self.provider.events(from, from + 1801),
            access => Err(Failure::Access(access)),
        };
        let meetings = result.map(|events| sigil_calendar::select(events, now(), &previous));
        let access = self.provider.access();
        let mut state = self.state.lock().unwrap();
        if !state.current(generation) {
            return;
        }
        match (access, meetings) {
            (Access::Readable, Ok(meetings)) => {
                state.access = access;
                state.meetings = meetings;
                state.pending = false;
                state.version += 1;
            }
            (_, Err(Failure::Access(blocked))) => state.clear(blocked),
            _ => state.clear(access),
        }
        let host = state.host.clone().unwrap();
        drop(state);
        host.wake();
    }
}

impl Plugin for Calendar {
    fn manifest(&self) -> Manifest {
        Manifest::new("calendar", "Calendar").subscribe(Topic::PanelShown)
    }
    fn start(&self, host: Host) {
        self.state.lock().unwrap().host = Some(host.clone());
        self.refresh();
        self.schedule(host);
    }
    fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.host = None;
        state.clear(Access::Unknown);
    }
    fn on_event(&self, event: &sigil_core::Event, _: &Host) {
        if matches!(event, sigil_core::Event::PanelShown) {
            // Don't present the previous snapshot while a revoked read is queued.
            let access = self.provider.access();
            if access != Access::Readable {
                self.state.lock().unwrap().clear(access);
                return;
            }
            self.refresh();
        }
    }
}
