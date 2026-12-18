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
            .command(Command::view("notes", "Notebook"))
            .command(Command::view("deploy", "Deploy release"))
            .command(Command::view("build", "Build log"))
    }
    fn open(&self, cmd: &CommandId, _: Host) -> Option<Box<dyn View>> {
        match cmd.0 {
            "notes" => Some(Box::new(Notebook::new())),
            "deploy" => Some(Box::new(Deploy::new())),
            "build" => Some(Box::new(BuildLog)),
            _ => None,
        }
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

/// A form with a predictable validation failure and a successful push.
pub(crate) struct Deploy(pub Form);
impl Deploy {
    pub fn new() -> Self {
        Self(Form {
            fields: vec![
                Field::text("version", "Release version").placeholder("e.g. 1.8.0"),
                Field::password("token", "Access token").value("demo-token"),
                Field::dropdown(
                    "region",
                    "Deployment region",
                    vec![
                        ("eu".into(), "Europe · Frankfurt".into()),
                        ("us".into(), "US · Oregon".into()),
                    ],
                )
                .value("eu"),
            ],
            submit_title: "Deploy".into(),
        })
    }
}
impl View for Deploy {
    fn title(&self) -> &str {
        "Deploy release"
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Form(self.0.clone())
    }
    fn set_field(&mut self, id: &str, value: String) {
        if let Some(field) = self.0.fields.iter_mut().find(|f| f.id == id) {
            field.value = value;
            field.error = None;
        }
    }
    fn submit(&mut self, _: &Host) -> Outcome {
        if let Some(field) = self.0.fields.iter_mut().find(|f| f.value.is_empty()) {
            field.error = Some("Enter a release version before deploying.".into());
            return Outcome::Done(vec![]);
        }
        Outcome::Push(Box::new(BuildLog))
    }
}
pub(crate) struct BuildLog;
impl View for BuildLog {
    fn title(&self) -> &str {
        "Build log"
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Detail(Detail{
            markdown:"Release 1.8.0 is ready\n\nCompiled 24 packages and ran 186 tests. All tests passed.\n\nThe release archive was signed and uploaded to the staging environment. The previous release will remain available for rollback for seven days.".into(),
            metadata:vec![("Exit code".into(),"0".into()),("Duration".into(),"12.4 seconds".into()),("Target".into(),"Staging".into())],image:None
        })
    }
}

/// Exercise both storage paths in an isolated fixture database.
pub(crate) fn seed_images(shell: &crate::Shell) {
    seed_clipboard(shell);
    for private in [false, true] {
        if private {
            let toggle = ItemRef {
                plugin: PluginId("clipboard"),
                key: "incognito".into(),
            };
            shell
                .registry
                .perform(&toggle, Payload("toggle-incognito".into()));
        }
        let (width, height) = if private { (768, 384) } else { (480, 320) };
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let u = x as f32 / width as f32;
                let v = y as f32 / height as f32;
                let [r, g, b] = landscape(u, v, private);
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        if let Some(image) = rune::ClipboardImage::from_rgba(width as u32, height as u32, &rgba) {
            shell.registry.dispatch(&Event::ClipboardChanged(Clip {
                image_png: Some(image.png().into()),
                source_app: Some(if private { "Studio" } else { "Photos" }.into()),
                ..Default::default()
            }));
        }
    }
}

/// Two distinct palettes make it easy to spot a stale cached preview.
fn landscape(x: f32, y: f32, sunset: bool) -> [u8; 3] {
    let (sky, horizon, ridges) = if sunset {
        (
            [96, 79, 146],
            [255, 154, 111],
            [[182, 81, 104], [108, 56, 98], [47, 41, 80], [25, 29, 59]],
        )
    } else {
        (
            [41, 127, 176],
            [181, 230, 212],
            [[80, 166, 168], [45, 127, 149], [21, 80, 113], [18, 47, 78]],
        )
    };
    for (i, color) in ridges.into_iter().enumerate().rev() {
        let k = i as f32;
        let line = 0.54
            + 0.125 * k
            + 0.10 * (x * 7. + k * 2.).sin()
            + 0.045 * (x * 16. + k).sin()
            + 0.012 * (x * 45. + k).cos();
        if y > line {
            return color;
        }
    }
    if ((x - 0.69) * 2.).powi(2) + (y - 0.4).powi(2) < 0.157_f32.powi(2) {
        return [255, 231, 169];
    }
    let t = (y / 0.56).min(1.);
    std::array::from_fn(|i| (sky[i] as f32 * (1. - t) + horizon[i] as f32 * t) as u8)
}
