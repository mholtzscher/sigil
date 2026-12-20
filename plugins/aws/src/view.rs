use crate::{
    SyncPhase, SyncSnapshot,
    sync::{Sync, environment_item},
};
use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use sigil_core::{
    Action, Clip, CommandId, CommandRef, Effect, Host, Icon, Item, Outcome, Payload, PluginId,
    Screen, Section, View,
};
use std::{cmp::Reverse, sync::Arc};

pub(crate) struct Environments {
    sync: Arc<Sync>,
    snapshot: Arc<SyncSnapshot>,
    query: String,
    sections: Vec<Section>,
}
impl Environments {
    pub fn new(sync: Arc<Sync>, query: String) -> Self {
        let mut view = Self {
            snapshot: sync.snapshot(),
            sync,
            query,
            sections: vec![],
        };
        view.rebuild();
        view
    }
    fn rebuild(&mut self) {
        self.sections.clear();
        if let Some(item) = status(&self.snapshot) {
            self.sections.push(Section {
                title: None,
                items: vec![item],
            });
        }
        let (Some(cat), Some(portal)) = (&self.snapshot.catalog, &self.sync.portal) else {
            return;
        };
        let query = self.query.trim();
        let items: Vec<_> = if query.is_empty() {
            cat.environments
                .iter()
                .map(|e| environment_item(e, portal))
                .collect()
        } else {
            let pattern = Pattern::new(
                query,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
            );
            let multi_word = query.split_whitespace().nth(1).is_some();
            let mut matcher = Matcher::default();
            let mut buf = Vec::new();
            let mut matches: Vec<_> = cat
                .environments
                .iter()
                .filter_map(|e| {
                    let combined = multi_word
                        .then(|| format!("{} {} {}", e.account_name, e.role_name, e.account_id));
                    let score = [&e.title(), &e.account_name, &e.role_name, &e.account_id]
                        .into_iter()
                        .chain(combined.as_ref())
                        .filter_map(|s| pattern.score(Utf32Str::new(s, &mut buf), &mut matcher))
                        .max()?;
                    Some((Reverse(score), e))
                })
                .collect();
            matches.sort_by_key(|m| m.0);
            matches
                .into_iter()
                .map(|(_, e)| environment_item(e, portal))
                .collect()
        };
        if !items.is_empty() {
            self.sections.push(Section {
                title: Some("Environments".into()),
                items,
            });
            if query.is_empty() && self.snapshot.phase == SyncPhase::Idle {
                self.sections.push(Section {
                    title: Some("Actions".into()),
                    items: vec![sync_item()],
                });
            }
        }
    }
}

impl View for Environments {
    fn title(&self) -> &str {
        "AWS Environments"
    }
    fn placeholder(&self) -> &str {
        "Search AWS environments"
    }
    fn initial_query(&self) -> String {
        self.query.clone()
    }
    fn set_query(&mut self, q: &str) {
        if q != self.query {
            self.query = q.into();
            self.rebuild()
        }
    }
    fn poll(&mut self) -> bool {
        let snapshot = self.sync.snapshot();
        if Arc::ptr_eq(&snapshot, &self.snapshot) {
            return false;
        }
        self.snapshot = snapshot;
        self.rebuild();
        true
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: &self.sections,
        }
    }
    fn perform(&mut self, p: Payload, host: &Host) -> Outcome {
        match p.0.as_ref() {
            "sync" => self.sync.start_sync(host.clone()),
            "cancel" => self.sync.cancel_sync(host),
            _ => {}
        }
        Outcome::Done(vec![])
    }
}
fn settings_action() -> Action {
    Action::new(
        "Open Settings",
        Effect::OpenCommand(CommandRef {
            plugin: PluginId("sigil"),
            command: CommandId("settings"),
        }),
    )
}
fn sync_item() -> Item {
    Item::new(
        "sync",
        "Sync AWS Environments",
        Action::new("Sync", Payload("sync".into())),
    )
    .icon(Icon::Symbol("cloud"))
    .action(settings_action())
}
fn warning(title: String) -> Item {
    Item::new(
        "error",
        title,
        Action::new("Retry Sync", Payload("sync".into())),
    )
    .icon(Icon::Symbol("warning"))
    .action(settings_action())
}
fn status(snapshot: &SyncSnapshot) -> Option<Item> {
    let cancel = Action::new("Cancel Sync", Payload("cancel".into()));
    Some(match &snapshot.phase {
        SyncPhase::Unconfigured => {
            Item::new("configure", "Configure AWS start page", settings_action())
                .subtitle("Set start URL and IAM Identity Center region in Settings")
                .icon(Icon::Symbol("key"))
        }
        SyncPhase::Starting | SyncPhase::Fetching => {
            let title = if snapshot.phase == SyncPhase::Starting {
                "Starting AWS sign-in…"
            } else {
                "Syncing AWS environments…"
            };
            Item::new("progress", title, cancel).icon(Icon::Symbol("cloud"))
        }
        SyncPhase::WaitingForBrowser(p) => Item::new(
            "waiting",
            format!("Waiting for AWS browser sign-in — code {}", p.user_code),
            Action::new(
                "Open Browser Again",
                Effect::OpenUrl(p.verification_uri_complete.clone()),
            ),
        )
        .subtitle("Approve in your browser to finish syncing")
        .icon(Icon::Symbol("cloud"))
        .action(Action::new(
            "Copy Verification Code",
            Effect::Copy(Clip::text(p.user_code.clone())),
        ))
        .action(cancel),
        SyncPhase::Failed(err) if snapshot.catalog.is_some() => {
            warning(format!("Couldn't sync: {}", err.message()))
        }
        SyncPhase::Failed(err) => warning(err.message()),
        SyncPhase::Idle => match &snapshot.catalog {
            None => sync_item().subtitle("Sign in with your browser to load accounts and roles"),
            Some(cat) if cat.environments.is_empty() => Item::new(
                "empty",
                "No AWS environments found",
                Action::new("Sync Again", Payload("sync".into())),
            )
            .icon(Icon::Symbol("cloud"))
            .action(settings_action()),
            _ => return None,
        },
    })
}
