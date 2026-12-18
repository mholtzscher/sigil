//! Generate UUIDs on demand from the launcher.

use launcher_core::{
    Action, Clip, Effect, Host, Icon, Item, Manifest, Outcome, Payload, Plugin, Shortcut,
};
use uuid::Uuid;

/// Launcher plugin for random and time-ordered UUIDs.
#[derive(Default)]
pub struct Uuids;

impl Uuids {
    /// Creates a UUID generator with no configuration.
    pub fn new() -> Self {
        Self
    }
}

fn item(version: &str, subtitle: &str) -> Item {
    Item::new(
        version,
        format!("Generate UUID {version}"),
        Action::new("Paste UUID", Payload(format!("paste:{version}").into())),
    )
    .subtitle(subtitle)
    .keyword("uuid")
    .keyword("guid")
    .keyword(version)
    .icon(Icon::Symbol("uuid"))
    .action(
        Action::new("Copy UUID", Payload(format!("copy:{version}").into()))
            .shortcut(Shortcut("cmd+enter")),
    )
}

impl Plugin for Uuids {
    fn manifest(&self) -> Manifest {
        Manifest::new("uuid", "UUID Generator")
    }

    fn start(&self, host: Host) {
        host.publish(vec![
            item("v4", "Random").keyword("random"),
            item("v7", "Time-ordered")
                .keyword("time")
                .keyword("sortable"),
        ]);
    }

    fn perform(&self, payload: Payload, _host: &Host) -> Outcome {
        let effect = match payload.0.as_ref() {
            "paste:v4" => Effect::Paste(Clip::text(Uuid::new_v4().to_string())),
            "paste:v7" => Effect::Paste(Clip::text(Uuid::now_v7().to_string())),
            "copy:v4" => Effect::Copy(Clip::text(Uuid::new_v4().to_string())),
            "copy:v7" => Effect::Copy(Clip::text(Uuid::now_v7().to_string())),
            _ => Effect::Hud("Unknown UUID action".into()),
        };
        Outcome::Done(vec![effect])
    }
}

#[cfg(test)]
mod props;
#[cfg(test)]
mod tests;
