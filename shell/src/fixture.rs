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
        Manifest::new("fixture", "Applications").command(Command::view("notes", "Notebook"))
    }
    fn open(&self, cmd: &CommandId, _: Host) -> Option<Box<dyn View>> {
        (cmd.0 == "notes").then(|| Box::new(Notebook::new()) as Box<dyn View>)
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

struct Notebook(Vec<Section>);
impl Notebook {
    fn new() -> Self {
        let mut notes = Self(vec![]);
        notes.set_query("");
        notes
    }
}
impl View for Notebook {
    fn title(&self) -> &str {
        "Notebook"
    }
    fn placeholder(&self) -> &str {
        "Search notes…"
    }
    fn set_query(&mut self, q: &str) {
        self.0 = [
            ("Pinned", ["All notes", "Design review", "Reading list"]),
            (
                "This week",
                ["Weekend plans", "Studio checklist", "Train times"],
            ),
        ]
        .into_iter()
        .map(|(title, names)| Section {
            title: Some(title.into()),
            items: names
                .into_iter()
                .filter(|name| name.to_lowercase().contains(&q.to_lowercase()))
                .map(|name| {
                    Item::new(name, name, Action::new("Open note", Payload(name.into()))).action(
                        Action::new("New notebook", Payload("push".into()))
                            .shortcut(Shortcut("cmd+o")),
                    )
                })
                .collect(),
        })
        .collect();
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List { sections: &self.0 }
    }
    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        if key.as_str() == "All notes" {
            return None;
        }
        let body = "Review the first draft together on Thursday. Bring the updated sketches and a short list of questions.";
        Some(Detail {
            markdown: format!(
                "{}\n\n{body}\n\nNext step: share the revised notes with the team.",
                key.as_str()
            ),
            metadata: vec![
                ("Notebook".into(), "Studio".into()),
                ("Edited".into(), "Thursday, 10:30".into()),
            ],
            image: None,
        })
    }
    fn perform(&mut self, p: Payload, _: &Host) -> Outcome {
        if &*p.0 == "push" {
            Outcome::Push(Box::new(Self::new()))
        } else {
            Outcome::Done(vec![Effect::Hud(format!("Opened {}", p.0))])
        }
    }
}

/// Seed the real history plugin through the same event path as desktop capture.
pub(crate) fn seed_clipboard(s: &crate::Shell) {
    for (source, text) in [
        ("org.example.Terminal", "cargo test --workspace"),
        ("org.example.Browser", "https://example.org/notes"),
        (
            "org.example.Notes",
            "Project handoff\n\nThe updated sketches are ready for review. Please send comments before Thursday’s meeting.",
        ),
    ] {
        let mut clip = Clip::text(text);
        clip.source_app = Some(source.into());
        if text.starts_with("https://") {
            clip.url = Some(text.into());
        }
        s.registry.dispatch(&Event::ClipboardChanged(clip));
    }
}
