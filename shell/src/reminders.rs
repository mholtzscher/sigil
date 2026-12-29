//! One popup at a time, from `start - lead` until `min(end, start + 300s)`.
//! Polls derive display/wake from Calendar's sorted snapshot (short lock via
//! `Calendar::with_meetings`); dismiss/join/expiry settle, transient loss hides.
use crate::calendar::Reminder;
use crate::shell::Shell;
use rune::Tx;
use sigil_calendar::{Meeting, MeetingIdentity};
use sigil_core::ItemKey;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

const WAKE: rune::WakeKey = rune::WakeKey::new(7);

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

    fn live(&mut self, key: &ItemKey) -> Option<&mut Showing> {
        self.displayed
            .as_mut()
            .filter(|s| s.phase != Phase::Busy && &s.meeting.key == key)
    }

    fn dismiss(&mut self, key: &ItemKey) -> bool {
        let Some(s) = self.live(key) else {
            return false;
        };
        let (identity, start) = (s.meeting.identity.clone(), s.meeting.start);
        self.settle(&identity, start);
        self.displayed = None;
        true
    }

    fn begin_join(&mut self, key: &ItemKey, choice: &ItemKey) -> Option<u64> {
        if self.attempt.is_some() {
            return None;
        }
        let s = self.live(key)?;
        if !s.meeting.links.iter().any(|(k, _)| k == choice) {
            return None;
        }
        s.phase = Phase::Busy;
        let (identity, start) = (s.meeting.identity.clone(), s.meeting.start);
        Some(self.track_join(identity, start))
    }

    fn track_join(&mut self, identity: MeetingIdentity, start: i64) -> u64 {
        self.next_attempt = self.next_attempt.wrapping_add(1);
        self.attempt = Some((identity, start as f64 + 300.));
        self.next_attempt
    }

    // A success counts even if the originating card is no longer visible.
    fn finish_join(&mut self, token: u64, opened: bool) -> bool {
        let Some((identity, until)) = self.attempt.take_if(|_| token == self.next_attempt) else {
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
        } else if let Some(s) = same {
            s.phase = Phase::Failed;
        }
        true
    }

    /// Next showing/wake from the sorted snapshot; expired displayed settles.
    fn evaluate(&mut self, now: f64, lead: Option<u64>, list: &[Meeting]) -> (bool, Option<f64>) {
        let expiry = |m: &Meeting| m.end.min(m.start.saturating_add(300)) as f64;
        self.settled.retain(|_, until| *until >= now);
        let Some(lead) = lead else {
            return (self.displayed.take().is_some(), None);
        };
        let due = |m: &Meeting| m.start as f64 - lead as f64;
        let old = self.displayed.take();
        // A refresh can add an earlier meeting. Don't change the card under the pointer.
        let current = old.as_ref().and_then(|s| {
            list.iter()
                .find(|m| m.start == s.meeting.start && m.identity() == s.meeting.identity)
        });
        if let Some(m) = current.filter(|m| now >= expiry(m)) {
            self.settle(&m.identity(), m.start);
        }
        let next = current
            .filter(|m| due(m) <= now && now < expiry(m))
            .or_else(|| {
                list.iter()
                    .find(|m| now < expiry(m) && !self.is_settled(&m.identity()))
            });
        let Some(m) = next.filter(|m| due(m) <= now) else {
            return (old.is_some(), next.map(due));
        };
        let meeting = Reminder::from(m);
        let phase = match &old {
            Some(s) if s.meeting.identity == meeting.identity => s.phase,
            _ if self.attempt.as_ref().map(|a| &a.0) == Some(&meeting.identity) => Phase::Busy,
            _ => Phase::Ready,
        };
        self.displayed = Some(Showing { meeting, phase });
        (self.displayed != old, Some(expiry(m)))
    }
}

impl Shell {
    pub(crate) fn poll_reminders(&mut self, tx: &mut Tx) -> bool {
        self.refresh_reminders(tx, false)
    }

    // Actions can change the card before evaluate runs (e.g. dismissing the
    // last meeting); publish those changes even if none is newly due.
    fn refresh_reminders(&mut self, tx: &mut Tx, action_changed: bool) -> bool {
        let cal = self
            .calendar
            .as_ref()
            .filter(|c| !self.visible && !self.streamer && c.reminder_seconds.is_some());
        let lead = cal.and_then(|c| c.reminder_seconds);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.);
        let previous = self
            .reminders
            .displayed
            .as_ref()
            .map(|s| s.meeting.identity.clone());
        let (mut changed, mut wake) = match cal {
            Some(c) => c.with_meetings(|ms| self.reminders.evaluate(now, lead, ms)),
            None => self.reminders.evaluate(now, None, &[]),
        };
        changed |= action_changed;
        if self.reminders.displayed.is_some() && !cal.is_some_and(|c| c.recheck_reminder_access()) {
            let (lost, _) = self.reminders.evaluate(now, None, &[]);
            changed |= lost;
            wake = None;
        }
        if changed && let Some(h) = &self.popup {
            match &self.reminders.displayed {
                Some(s) => crate::popup::Popup::show(
                    h,
                    s.meeting.clone(),
                    s.phase == Phase::Busy,
                    s.phase == Phase::Failed,
                    previous.as_ref() != Some(&s.meeting.identity),
                ),
                None => crate::popup::Popup::hide(h),
            }
        }
        match wake {
            Some(due) => tx.wake_at_key(WAKE, tx.clock() + (due - now).max(0.)),
            None => tx.cancel_wake(WAKE),
        }
        changed
    }

    pub(crate) fn hide_reminder(&mut self) {
        self.reminders.displayed = None;
        if let Some(h) = &self.popup {
            crate::popup::Popup::hide(h);
        }
    }

    pub(crate) fn begin_launcher_join(&mut self, destination: &ItemKey) -> Option<u64> {
        if self.reminders.attempt.is_some() {
            return None;
        }
        let (identity, start) = self.calendar.as_ref()?.with_meetings(|ms| {
            ms.iter()
                .find(|m| {
                    m.labeled_destinations()
                        .iter()
                        .any(|(k, _)| k == destination)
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
        // Recheck the window, instance and selection before a queued click.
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
