//! Meeting reminder scheduling: one popup at a time, shown at start minus the
//! configured lead and expired at min(end, start + 300s). Shell::poll drives
//! it with fractional wall time and a keyed wake, so reminders fire while the
//! launcher panel is hidden. An occurrence is settled only when dismissed,
//! joined, suppressed or expired; transient loss of the readable snapshot
//! (failed read, streamer mode, lead change) hides it without settling, so
//! it can show again while still due.
//!
//! Display and wake deadline are derived on every evaluate from Calendar's
//! sorted snapshot (read under a short lock via `Calendar::with_meetings`);
//! only the chosen meeting is projected into a `Reminder`.
use crate::calendar::Reminder;
use crate::shell::Shell;
use rune::Tx;
use sigil_calendar::{Meeting, MeetingIdentity};
use sigil_core::ItemKey;
use std::{
    collections::HashMap,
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

fn due_at(start: i64, lead: u64) -> f64 {
    start as f64 - lead as f64
}

fn expiry(start: i64, end: i64) -> f64 {
    end.min(start.saturating_add(300)) as f64
}

/// Join state of the displayed card; busy and failed are mutually exclusive.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Ready,
    Busy,
    Failed,
}

#[derive(Clone, PartialEq)]
struct Showing {
    meeting: Reminder,
    phase: Phase,
}

#[derive(Default)]
pub(crate) struct Reminders {
    settled: HashMap<MeetingIdentity, f64>,
    displayed: Option<Showing>,
    attempt: Option<(MeetingIdentity, f64)>,
    next_attempt: u64,
}

impl Reminders {
    fn is_settled(&self, identity: &MeetingIdentity) -> bool {
        self.settled.contains_key(identity)
    }

    fn settle(&mut self, identity: &MeetingIdentity, start: i64) {
        self.settled.insert(identity.clone(), start as f64 + 300.);
    }

    /// Dismiss the displayed occurrence by its current opaque key.
    fn dismiss(&mut self, key: &ItemKey) -> bool {
        let Some(showing) = &self.displayed else {
            return false;
        };
        if showing.phase == Phase::Busy || &showing.meeting.key != key {
            return false;
        }
        let (identity, start) = (showing.meeting.identity.clone(), showing.meeting.start);
        self.settle(&identity, start);
        self.displayed = None;
        true
    }

    /// Begin a join attempt; None for stale, unknown or running attempts.
    fn begin_join(&mut self, key: &ItemKey, choice: &ItemKey) -> Option<u64> {
        if self.attempt.is_some() {
            return None;
        }
        let showing = self.displayed.as_mut()?;
        if &showing.meeting.key != key
            || showing.phase == Phase::Busy
            || !showing.meeting.links.iter().any(|(k, _)| k == choice)
        {
            return None;
        }
        showing.phase = Phase::Busy;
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
            showing.phase = Phase::Failed;
        }
        true
    }

    /// Derive the displayed state and wake deadline for `now` (fractional
    /// unix seconds) from Calendar's sorted `meetings`. Returns whether the
    /// displayed state changed, plus the wake: the displayed occurrence's
    /// expiry, else the earliest unsettled due time, else None. The current
    /// meeting is kept until it expires, leaves the snapshot, or is no
    /// longer due; a settled or unsuitable one never displaces it.
    fn evaluate(
        &mut self,
        now: f64,
        lead: Option<u64>,
        meetings: &[Meeting],
    ) -> (bool, Option<f64>) {
        self.settled.retain(|_, until| *until >= now);
        let Some(lead) = lead else {
            return (self.displayed.take().is_some(), None);
        };
        let was_visible = self.displayed.is_some();
        if let Some(mut showing) = self.displayed.take() {
            // Identity includes start, so the cheap start check comes first.
            let fresh = meetings.iter().find(|m| {
                m.start == showing.meeting.start && m.identity() == showing.meeting.identity
            });
            match fresh {
                Some(fresh) if now >= expiry(fresh.start, fresh.end) => {
                    let identity = fresh.identity();
                    self.settle(&identity, fresh.start);
                }
                Some(fresh) if due_at(fresh.start, lead) <= now => {
                    let projected = Reminder::from(fresh);
                    let changed = showing.meeting != projected;
                    showing.meeting = projected;
                    let wake = expiry(fresh.start, fresh.end);
                    self.displayed = Some(showing);
                    return (changed, Some(wake));
                }
                _ => {}
            }
        }
        // Meetings are sorted by start and due time grows with start, so
        // the first unexpired unsettled meeting is due now or is the next wake.
        let wake = match meetings
            .iter()
            .find(|m| now < expiry(m.start, m.end) && !self.is_settled(&m.identity()))
        {
            Some(m) if due_at(m.start, lead) <= now => {
                let meeting = Reminder::from(m);
                let phase = if self
                    .attempt
                    .as_ref()
                    .is_some_and(|(id, _)| *id == meeting.identity)
                {
                    Phase::Busy
                } else {
                    Phase::Ready
                };
                self.displayed = Some(Showing { meeting, phase });
                Some(expiry(m.start, m.end))
            }
            Some(m) => Some(due_at(m.start, lead)),
            None => None,
        };
        (was_visible || self.displayed.is_some(), wake)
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
        let lead = calendar.and_then(|c| c.reminder_seconds);
        let now = now_frac();
        let (mut changed, mut wake) = match calendar {
            Some(c) => c.with_meetings(|meetings| self.reminders.evaluate(now, lead, meetings)),
            None => self.reminders.evaluate(now, None, &[]),
        };
        changed |= action_changed;
        if self.reminders.displayed.is_some()
            && !calendar.is_some_and(|c| c.recheck_reminder_access())
        {
            let (lost, _) = self.reminders.evaluate(now, None, &[]);
            changed |= lost;
            wake = None;
        }
        if changed && let Some(handle) = &self.popup {
            match &self.reminders.displayed {
                Some(s) => crate::popup::Popup::show(
                    handle,
                    s.meeting.clone(),
                    s.phase == Phase::Busy,
                    s.phase == Phase::Failed,
                ),
                None => crate::popup::Popup::hide(handle),
            }
        }
        if let Some(due) = wake {
            tx.wake_at_key(WAKE, tx.clock() + (due - now).max(0.));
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
        let (identity, start) = self.calendar.as_ref()?.with_meetings(|meetings| {
            meetings
                .iter()
                .find(|m| {
                    m.labeled_destinations()
                        .iter()
                        .any(|(key, _)| key == destination)
                })
                .map(|m| (m.identity(), m.start))
        })?;
        Some(self.reminders.track_join(identity, start))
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
