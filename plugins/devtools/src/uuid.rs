//! Generate UUIDs on demand from Sigil.

use ::uuid::Uuid;
use sigil_core::{Action, Clip, Effect, Icon, Item, Outcome, Payload, Shortcut};

fn item(version: &str, subtitle: &str) -> Item {
    Item::new(
        version,
        format!("Generate UUID {version}"),
        Action::new("Paste UUID", Payload(format!("paste:{version}").into())),
    )
    .subtitle(subtitle)
    .keyword("uuid")
    .keyword("dev")
    .keyword("guid")
    .keyword(version)
    .icon(Icon::Symbol("uuid"))
    .action(
        Action::new("Copy UUID", Payload(format!("copy:{version}").into()))
            .shortcut(Shortcut("cmd+enter")),
    )
}

pub(super) fn items() -> Vec<Item> {
    vec![
        item("v4", "Random").keyword("random"),
        item("v7", "Time-ordered")
            .keyword("time")
            .keyword("sortable"),
    ]
}

pub(super) fn perform(payload: Payload) -> Outcome {
    let effect = match payload.0.as_ref() {
        "paste:v4" => Effect::Paste(Clip::text(Uuid::new_v4().to_string())),
        "paste:v7" => Effect::Paste(Clip::text(Uuid::now_v7().to_string())),
        "copy:v4" => Effect::Copy(Clip::text(Uuid::new_v4().to_string())),
        "copy:v7" => Effect::Copy(Clip::text(Uuid::now_v7().to_string())),
        _ => Effect::Hud("Unknown UUID action".into()),
    };
    Outcome::Done(vec![effect])
}

#[cfg(test)]
mod props;
#[cfg(test)]
mod tests;
