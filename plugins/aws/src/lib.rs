//! Browse AWS IAM Identity Center accounts and roles.
mod sync;
mod view;
pub use sync::{AuthProgress, SyncPhase, SyncSnapshot};
mod model;
mod provider;
#[cfg(test)]
mod provider_tests;
#[cfg(test)]
mod schema_props;
mod settings;
#[cfg(test)]
mod sync_props;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod url_props;
#[cfg(test)]
mod view_props;

pub use model::*;
pub use provider::*;
pub use settings::*;

use sigil_core::{
    Action, Command, CommandId, Host, Icon, Item, Manifest, Outcome, Payload, Plugin, Query, View,
};
use std::{sync::Arc, time::Duration};

pub struct Aws(Arc<sync::Sync>);
impl Aws {
    pub fn new(settings: Settings) -> Self {
        let mut sync = sync::Sync::new(settings, Arc::new(AwsSso::new()));
        sync.retry_backoff = Duration::from_secs(1);
        Self(Arc::new(sync))
    }
    #[cfg(test)]
    pub(crate) fn with_provider_and_clock(
        settings: Settings,
        provider: Arc<dyn Provider>,
        now: sync::Clock,
    ) -> Self {
        let mut sync = sync::Sync::new(settings, provider);
        sync.now = now;
        Self(Arc::new(sync))
    }
    /// Fixed, offline state for launcher fixture scenes.
    pub fn with_snapshot(settings: Settings, snapshot: SyncSnapshot) -> Self {
        let mut sync = sync::Sync::new(settings, Arc::new(AwsSso::new()));
        sync.fixture(snapshot);
        Self(Arc::new(sync))
    }
}
impl Plugin for Aws {
    fn manifest(&self) -> Manifest {
        Manifest::new("aws", "AWS")
            .command(
                Command::view("environments", "AWS Environments")
                    .keyword("aws")
                    .keyword("sso")
                    .keyword("console")
                    .keyword("cloud")
                    .icon(Icon::Symbol("cloud")),
            )
            .command(
                Command::view("sync", "Sync AWS Environments")
                    .keyword("aws")
                    .keyword("sso")
                    .keyword("sync")
                    .keyword("login")
                    .keyword("refresh")
                    .icon(Icon::Symbol("cloud")),
            )
    }

    fn start(&self, host: Host) {
        self.0.start(host)
    }
    fn stop(&self) {
        self.0.stop()
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        match cmd.0 {
            "sync" => self.0.start_sync(host),
            "environments" => {}
            _ => return None,
        }
        Some(Box::new(view::Environments::new(
            self.0.clone(),
            String::new(),
        )))
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        let Some((prefix, terms)) = q.as_str().split_once(' ') else {
            return vec![];
        };
        let terms = terms.trim();
        if !prefix.eq_ignore_ascii_case("aws") || terms.is_empty() {
            return vec![];
        }
        vec![
            Item::new(
                "suggest/aws",
                format!("Search AWS environments for {terms}"),
                Action::new(
                    "Search AWS Environments",
                    Payload(format!("open:{terms}").into()),
                ),
            )
            .icon(Icon::Symbol("cloud")),
        ]
    }
    fn perform(&self, p: Payload, _host: &Host) -> Outcome {
        match p.0.strip_prefix("open:") {
            Some(terms) => Outcome::Push(Box::new(view::Environments::new(
                self.0.clone(),
                terms.into(),
            ))),
            None => Outcome::Done(vec![]),
        }
    }
}
