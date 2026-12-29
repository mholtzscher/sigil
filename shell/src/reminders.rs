//! Meeting reminder scheduling: one popup at a time, shown at start minus the
//! configured lead and expired at min(end, start + 300s). Shell::poll drives
//! it with fractional wall time and a keyed wake, so reminders fire while the
//! launcher panel is hidden. An occurrence is settled only when dismissed,
//! joined, suppressed or expired; transient snapshot loss (failed read,
//! streamer mode, lead change) hides it without settling, so it can show
//! again while still due.
use crate::calendar::{Calendar, Reminder};
use crate::shell::Shell;
use rune::Tx;
use sigil_calendar::MeetingIdentity;
use sigil_core::ItemKey;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::{SystemTime, UNIX_EPOCH},
};

const WAKE: rune::WakeKey = rune::WakeKey::new(7);

/// Keep fractional seconds when translating wall time into a Rune wake.
fn now_frac() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.)
}

fn due_at(meeting: &Reminder, lead: u64) -> f64 {
    meeting.start as f64 - lead as f64
}

fn expiry(meeting: &Reminder) -> f64 {
    meeting.end.min(meeting.start.saturating_add(300)) as f64
}

#[derive(Clone, PartialEq)]
struct Showing {
    meeting: Reminder,
    busy: bool,
    failed: bool,
}

/// Reminder state. `snapshot` keeps Calendar order (by start).
#[derive(Default)]
pub(crate) struct Reminders {
    snapshot: Vec<Reminder>,
    settled: HashMap<MeetingIdentity, f64>,
    displayed: Option<Showing>,
    attempt: Option<(MeetingIdentity, f64)>,
    next_attempt: u64,
    wake: Option<f64>,
    observed: Option<(Weak<Calendar>, u64)>,
}

impl Reminders {
    fn sync(&mut self, calendar: Option<&Arc<Calendar>>) {
        // Read the version first. A concurrent publication must invalidate this
        // snapshot on the next poll, not stamp stale data with the new version.
        let observed = calendar.map(|c| (Arc::downgrade(c), c.version()));
        match (&self.observed, &observed) {
            (None, None) => return,
            (Some((old, v)), Some((new, nv))) if old.ptr_eq(new) && v == nv => return,
            _ => {}
        }
        self.snapshot = calendar.map_or_else(Vec::new, |c| c.reminders());
        self.observed = observed;
    }

    fn is_settled(&self, identity: &MeetingIdentity) -> bool {
        self.settled.contains_key(identity)
    }

    fn settle(&mut self, identity: &MeetingIdentity) {
        if let Some(meeting) = self.snapshot.iter().find(|m| &m.identity == identity) {
            self.settled
                .insert(identity.clone(), meeting.start as f64 + 300.);
        }
    }

    /// Suppress an occurrence (joined via the launcher).
    fn suppress(&mut self, identity: &MeetingIdentity) {
        self.settle(identity);
        if self
            .displayed
            .as_ref()
            .is_some_and(|s| &s.meeting.identity == identity)
        {
            self.displayed = None;
        }
    }

    /// Dismiss the displayed occurrence by its current opaque key.
    fn dismiss(&mut self, key: &ItemKey) -> bool {
        let Some(showing) = &self.displayed else {
            return false;
        };
        if showing.busy || &showing.meeting.key != key {
            return false;
        }
        let identity = showing.meeting.identity.clone();
        self.suppress(&identity);
        true
    }

    /// Begin a join attempt; None for stale, unknown or running attempts.
    fn begin_join(&mut self, key: &ItemKey, choice: &ItemKey) -> Option<u64> {
        if self.attempt.is_some() {
            return None;
        }
        let showing = self.displayed.as_mut()?;
        if &showing.meeting.key != key
            || showing.busy
            || !showing.meeting.links.iter().any(|(k, _)| k == choice)
        {
            return None;
        }
        showing.busy = true;
        showing.failed = false;
        let identity = showing.meeting.identity.clone();
        let start = showing.meeting.start;
        Some(self.track_join(identity, start))
    }

    fn track_join(&mut self, identity: MeetingIdentity, start: i64) -> u64 {
        self.next_attempt = self.next_attempt.wrapping_add(1);
        self.attempt = Some((identity, start as f64 + 300.));
        self.next_attempt
    }

    // An opener can finish after a refresh, permission change, or panel switch.
    // Remember success even if the originating card is no longer visible.
    fn finish_join(&mut self, token: u64, opened: bool) -> bool {
        if token != self.next_attempt {
            return false;
        }
        let Some((identity, until)) = self.attempt.take() else {
            return false;
        };
        let same = self
            .displayed
            .as_mut()
            .filter(|s| s.meeting.identity == identity);
        if opened {
            self.settled.insert(identity, until);
            if same.is_some() {
                self.displayed = None;
            }
        } else if let Some(showing) = same {
            showing.busy = false;
            showing.failed = true;
        }
        true
    }

    /// Derive the next displayed state for `now` (fractional unix seconds).
    /// Returns whether the displayed state changed. The wake deadline is the
    /// displayed occurrence's expiry, else the earliest unsettled due time.
    fn evaluate(&mut self, now: f64, enabled: bool, lead: Option<u64>) -> bool {
        self.settled.retain(|_, until| *until >= now);
        let Some(lead) = lead.filter(|_| enabled) else {
            self.wake = None;
            return self.displayed.take().is_some();
        };
        let was_visible = self.displayed.is_some();
        if let Some(mut showing) = self.displayed.take() {
            let identity = &showing.meeting.identity;
            match self.snapshot.iter().find(|m| &m.identity == identity) {
                Some(fresh) if now >= expiry(fresh) => self.settle(identity),
                Some(fresh) if due_at(fresh, lead) <= now => {
                    self.wake = Some(expiry(fresh));
                    let changed = showing.meeting != *fresh;
                    if changed {
                        showing.meeting = fresh.clone();
                    }
                    self.displayed = Some(showing);
                    return changed;
                }
                _ => {}
            }
        }
        if let Some(meeting) = self
            .snapshot
            .iter()
            .find(|m| !self.is_settled(&m.identity) && due_at(m, lead) <= now && now < expiry(m))
        {
            self.displayed = Some(Showing {
                meeting: meeting.clone(),
                busy: self
                    .attempt
                    .as_ref()
                    .is_some_and(|(id, _)| *id == meeting.identity),
                failed: false,
            });
        }
        self.wake = match &self.displayed {
            Some(showing) => Some(expiry(&showing.meeting)),
            None => self
                .snapshot
                .iter()
                .find(|m| !self.is_settled(&m.identity) && now < expiry(m))
                .map(|m| due_at(m, lead)),
        };
        was_visible || self.displayed.is_some()
    }
}

impl Shell {
    pub(crate) fn poll_reminders(&mut self, tx: &mut Tx) -> bool {
        self.refresh_reminders(tx, false)
    }

    // Actions can change the displayed card before evaluate runs (e.g. dismiss
    // the last meeting). Publish those changes even if no new meeting is due.
    fn refresh_reminders(&mut self, tx: &mut Tx, action_changed: bool) -> bool {
        let calendar = self
            .calendar
            .as_ref()
            .filter(|c| !self.visible && !self.streamer && c.reminder_seconds.is_some());
        self.reminders.sync(calendar);
        let lead = calendar.and_then(|c| c.reminder_seconds);
        let mut changed =
            self.reminders.evaluate(now_frac(), !self.streamer, lead) || action_changed;
        if self.reminders.displayed.is_some()
            && !calendar.is_some_and(|c| c.recheck_reminder_access())
        {
            self.reminders.sync(None);
            changed = self.reminders.evaluate(now_frac(), false, None);
        }
        if changed && let Some(handle) = &self.popup {
            match &self.reminders.displayed {
                Some(s) => crate::popup::Popup::show(handle, s.meeting.clone(), s.busy, s.failed),
                None => crate::popup::Popup::hide(handle),
            }
        }
        if let Some(due) = self.reminders.wake {
            tx.wake_at_key(WAKE, tx.clock() + (due - now_frac()).max(0.));
        } else {
            tx.cancel_wake(WAKE);
        }
        changed
    }

    pub(crate) fn hide_reminder(&mut self) {
        self.reminders.displayed = None;
        if let Some(handle) = &self.popup {
            crate::popup::Popup::hide(handle);
        }
    }

    pub(crate) fn begin_launcher_join(&mut self, destination: &ItemKey) -> Option<u64> {
        if self.reminders.attempt.is_some() {
            return None;
        }
        self.reminders.sync(self.calendar.as_ref());
        let meeting = self
            .reminders
            .snapshot
            .iter()
            .find(|m| m.links.iter().any(|(key, _)| key == destination))?;
        Some(
            self.reminders
                .track_join(meeting.identity.clone(), meeting.start),
        )
    }

    pub(crate) fn complete_join(&mut self, token: u64, opened: bool, tx: &mut Tx) {
        if self.reminders.finish_join(token, opened) {
            self.refresh_reminders(tx, true);
        }
    }

    pub(crate) fn reminder_action(&mut self, key: ItemKey, choice: Option<ItemKey>, tx: &mut Tx) {
        // Recheck the window, instance and selection before accepting a queued click.
        self.poll_reminders(tx);
        let Some(choice) = choice else {
            if self.reminders.dismiss(&key) {
                self.refresh_reminders(tx, true);
            }
            return;
        };
        let Some(token) = self.reminders.begin_join(&key, &choice) else {
            return;
        };
        if let Some(url) = self.calendar.as_ref().and_then(|c| c.destination(&choice)) {
            self.refresh_reminders(tx, true);
            let queued = tx.open_url_redacted_then(&url, move |s: &mut Shell, result, tx| {
                let opened = result.is_ok();
                #[cfg(test)]
                let opened = opened && !s.calendar_open_failure;
                s.complete_join(token, opened, tx);
            });
            if queued.is_ok() {
                return;
            }
        }
        self.complete_join(token, false, tx);
    }
}

#[cfg(test)]
mod tests;
