//! A view and all views it pushes belong to one particular plugin instance.
use super::{Instance, applying};
use crate::*;
use std::sync::{Arc, RwLockReadGuard};

pub(super) struct BoundView {
    entry: Arc<Instance>,
    host: Host,
    inner: Box<dyn View>,
}

impl BoundView {
    pub(super) fn bind(outcome: Outcome, entry: &Arc<Instance>, host: &Host) -> Outcome {
        match outcome {
            Outcome::Done(_) => outcome,
            Outcome::Push(inner) => Outcome::Push(Box::new(Self {
                entry: entry.clone(),
                host: host.clone(),
                inner,
            })),
        }
    }
}

// Never wait on the UI thread for a retiring plugin. The guard keeps stop()
// out of a callback that has already been admitted.
fn live(entry: &Instance) -> Option<RwLockReadGuard<'_, bool>> {
    let guard = entry.retired.try_read().ok()?;
    if *guard || !entry.state.live() {
        return None;
    }
    Some(guard)
}

impl View for BoundView {
    fn title(&self) -> &str {
        let Some(_guard) = live(&self.entry) else {
            return "";
        };
        self.inner.title()
    }
    fn placeholder(&self) -> &str {
        let Some(_guard) = live(&self.entry) else {
            return "";
        };
        self.inner.placeholder()
    }
    fn initial_query(&self) -> String {
        let Some(_guard) = live(&self.entry) else {
            return String::new();
        };
        self.inner.initial_query()
    }
    fn multiline_query(&self) -> bool {
        live(&self.entry).is_some_and(|_guard| self.inner.multiline_query())
    }
    fn take_query(&mut self) -> Option<String> {
        let _guard = live(&self.entry)?;
        self.inner.take_query()
    }
    fn set_query(&mut self, q: &str) {
        if let Some(_guard) = live(&self.entry) {
            self.inner.set_query(q)
        }
    }
    fn set_field(&mut self, id: &str, value: String) {
        if let Some(_guard) = live(&self.entry) {
            self.inner.set_field(id, value)
        }
    }
    fn submit(&mut self, _: &Host) -> Outcome {
        let Some(_guard) = live(&self.entry) else {
            return applying();
        };
        Self::bind(self.inner.submit(&self.host), &self.entry, &self.host)
    }
    fn poll(&mut self) -> bool {
        let Some(_guard) = live(&self.entry) else {
            return false;
        };
        self.inner.poll()
    }
    fn screen(&self) -> Screen<'_> {
        let Some(_guard) = live(&self.entry) else {
            return Screen::List { sections: &[] };
        };
        self.inner.screen()
    }
    fn selected(&mut self, key: Option<&ItemKey>) {
        if let Some(_guard) = live(&self.entry) {
            self.inner.selected(key)
        }
    }
    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        let _guard = live(&self.entry)?;
        self.inner.detail(key)
    }
    fn private_metadata(&self, key: &ItemKey) -> Vec<(String, String)> {
        let Some(_guard) = live(&self.entry) else {
            return Vec::new();
        };
        self.inner.private_metadata(key)
    }
    fn detail_language(&self, key: &ItemKey) -> Option<&'static str> {
        let _guard = live(&self.entry)?;
        self.inner.detail_language(key)
    }
    fn perform(&mut self, p: Payload, _: &Host) -> Outcome {
        let Some(_guard) = live(&self.entry) else {
            return applying();
        };
        Self::bind(self.inner.perform(p, &self.host), &self.entry, &self.host)
    }
}
