use launcher_core::*;

/// Stable catalog with no external launch operations.
pub(crate) struct Fixture;
const APPS: [(&str, &str); 10] = [
    ("Calendar", "Schedule and events"),
    ("Calculator", "Quick calculations"),
    ("Camera", "Photos and video"),
    ("Maps", "Directions and places"),
    ("Mail", "Email client"),
    ("Notes", "Personal workspace"),
    ("Music", "Audio player"),
    ("Terminal", "Command line"),
    ("Preview", "Images and PDFs"),
    ("Weather", "Local forecast"),
];
impl Plugin for Fixture {
    fn manifest(&self) -> Manifest {
        Manifest::new("fixture", "Applications")
    }
    fn start(&self, host: Host) {
        host.publish(
            APPS.iter()
                .map(|&(title, subtitle)| {
                    Item::new(
                        title,
                        title,
                        Action::new("Open", Effect::Hud(format!("Opening {title}"))),
                    )
                    .subtitle(subtitle)
                    .accessory(Accessory::Text("Application".into()))
                    .action(
                        Action::new("Show in Finder", Effect::Hud("Revealed".into()))
                            .shortcut(Shortcut("cmd+enter")),
                    )
                    .action(
                        Action::new(
                            "Copy Path",
                            Effect::Copy(Clip::text(format!("/Applications/{title}.app"))),
                        )
                        .shortcut(Shortcut("cmd+shift+c")),
                    )
                })
                .collect(),
        );
    }
}
/// Fixed usage scores keep empty searches independent of machine history.
pub(crate) fn scores() -> FrecencySnapshot {
    APPS.iter()
        .enumerate()
        .map(|(i, &(name, _))| {
            (
                ItemRef {
                    plugin: PluginId("fixture"),
                    key: name.into(),
                },
                (APPS.len() - i) as f64,
            )
        })
        .collect()
}
