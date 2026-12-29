use crate::theme::{Appearance, ThemeId};
use sigil_core::*;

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
            .command(Command::view("notes", "Notebook").icon(Icon::Symbol("clipboard")))
            .command(Command::view("deploy", "Deploy release").icon(Icon::Symbol("terminal")))
            .command(Command::view("build", "Build log").icon(Icon::Symbol("terminal")))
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
                    .icon(if title == "Calendar" {
                        Icon::File(
                            concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fixtures/calendar.png")
                                .into(),
                        )
                    } else {
                        Icon::Symbol("app")
                    })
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
                    Item::new(name, name, Action::new("Open note", Payload(name.into())))
                        .icon(Icon::Symbol("clipboard"))
                        .action(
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
                Metadata::new("Notebook", "Studio"),
                Metadata::new("Edited", "Thursday, 10:30"),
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

pub(crate) fn event(title: &str, start: i64, links: &str) -> sigil_calendar::Event {
    sigil_calendar::Event {
        id: title.into(),
        title: title.into(),
        start,
        end: start + 1800,
        all_day: false,
        cancelled: false,
        declined: false,
        url: None,
        location: None,
        notes: Some(links.into()),
    }
}

pub(crate) fn calendar(s: &mut crate::Shell, streamer: bool) {
    seed_calendar(s, -300);
    s.streamer = streamer;
    if streamer {
        s.seed = Some(seed_clipboard);
    }
    s.shown();
}

fn seed_calendar(s: &mut crate::Shell, offset: i64) {
    let now = crate::calendar::now();
    s.calendar = Some(crate::calendar::Calendar::fixture(vec![
        event(
            "Design review",
            now + offset,
            "https://meet.google.com/abc-defg-hij",
        ),
        event(
            "Project kickoff",
            now + 240,
            "https://zoom.us/j/123456789 https://zoom.us/j/987654321",
        ),
    ]));
}

pub(crate) fn reminder(s: &mut crate::Shell, multiple: bool, busy: bool, failed: bool) {
    seed_calendar(s, 60);
    let meetings = s.calendar.as_ref().unwrap().reminders();
    set_reminder(s, meetings[multiple as usize].clone(), busy, failed);
}

fn set_reminder(
    s: &mut crate::Shell,
    meeting: crate::calendar::Reminder,
    busy: bool,
    failed: bool,
) {
    s.reminder_page = 0;
    s.reminder_fixture = Some((meeting, busy, failed));
    s.shown();
}

/// The reminder card pinned to one theme, for overlay evidence.
pub(crate) fn theme_reminder(s: &mut crate::Shell, id: ThemeId) {
    seed_calendar(s, 60);
    let meeting = s.calendar.as_ref().unwrap().reminders()[0].clone();
    s.apply_appearance(Appearance {
        theme: id,
        icon_set: None,
    });
    set_reminder(s, meeting, false, false);
}

/// The toast body pinned to one theme, rendered in the panel by the view.
pub(crate) fn toast(s: &mut crate::Shell, id: ThemeId) {
    s.toast_fixture = Some("Quicklink saved".into());
    s.apply_appearance(Appearance {
        theme: id,
        icon_set: None,
    });
    s.shown();
}

/// Synthetic launcher rows matching the approved theme studies: the eight
/// reference subjects in study order, Clipboard History selected. Keys reuse
/// APPS entries so fixture scores keep this order for the empty query.
const THEME_ROWS: [(&str, &str, Option<&str>, Option<&str>); 8] = [
    (
        "Design review",
        "calendar",
        Some("Google Meet"),
        Some("In 10 min"),
    ),
    (
        "Clipboard History",
        "clipboard",
        None,
        Some("\u{2325}\u{2318}V"),
    ),
    ("Manage Quicklinks", "link", None, Some("Quicklinks")),
    ("JSON", "devtools", None, Some("Dev Tools")),
    ("Build log", "terminal", Some("Release"), Some("Scripts")),
    ("Hotkeys", "hotkeys", None, Some("Settings")),
    ("Access tokens", "key", None, Some("GitHub")),
    ("Kill Process", "process", None, Some("Processes")),
];

pub(crate) enum PreviewRows {
    Theme,
    Symbols(usize),
}

impl Plugin for PreviewRows {
    fn manifest(&self) -> Manifest {
        Manifest::new("fixture", "Applications")
    }

    fn start(&self, host: Host) {
        let row = |key: &str, title: &str, symbol: &'static str| {
            Item::new(
                key,
                title,
                Action::new("Open", Effect::Hud(format!("Opening {title}"))),
            )
            .icon(Icon::Symbol(symbol))
        };
        host.publish(match self {
            Self::Theme => THEME_ROWS
                .iter()
                .enumerate()
                .map(|(i, &(title, symbol, subtitle, accessory))| {
                    let mut item = row(APPS[i].0, title, symbol);
                    if let Some(subtitle) = subtitle {
                        item = item.subtitle(subtitle);
                    }
                    if let Some(accessory) = accessory {
                        item = item.accessory(Accessory::Text(accessory.into()));
                    }
                    item
                })
                .collect(),
            Self::Symbols(chunk) => crate::symbols::NAMES
                .iter()
                .skip(chunk * 12)
                .take(12)
                .map(|name| row(name, name, name))
                .collect(),
        });
    }
}

fn preview_scene(shell: &mut crate::Shell, rows: PreviewRows, appearance: Appearance) {
    *shell = crate::Shell::with_workers(
        None,
        vec![std::sync::Arc::new(rows)],
        vec![],
        shell.workers.clone(),
    );
    shell.fixture_rows_only = true;
    shell.apply_appearance(appearance);
    shell.registry.start();
    shell.shown();
    shell.request();
    shell.poll(0., &mut rune::Tx::default());
}

fn theme_scene(shell: &mut crate::Shell, appearance: Appearance) {
    preview_scene(shell, PreviewRows::Theme, appearance);
    shell.list.index = 1;
}

/// One approved study as the live launcher: reference rows, Clipboard History selected.
pub(crate) fn theme(shell: &mut crate::Shell, id: crate::theme::ThemeId) {
    theme_scene(
        shell,
        Appearance {
            theme: id,
            icon_set: None,
        },
    );
}

/// A pinned icon override: Swiss chrome drawn with Graphite symbols.
pub(crate) fn theme_mixed(shell: &mut crate::Shell) {
    theme_scene(
        shell,
        Appearance {
            theme: ThemeId::Swiss,
            icon_set: Some(ThemeId::Graphite),
        },
    );
}

/// All 24 built-in symbols in Arcane, twelve rows per scene (chunk 0 or 1).
pub(crate) fn symbols(shell: &mut crate::Shell, chunk: usize) {
    preview_scene(shell, PreviewRows::Symbols(chunk), Appearance::default());
}

fn reminder_custom(s: &mut crate::Shell, title: &str, links: &str, failed: bool) {
    let now = crate::calendar::now();
    s.calendar = Some(crate::calendar::Calendar::fixture(vec![event(
        title,
        now + 60,
        links,
    )]));
    let meetings = s.calendar.as_ref().unwrap().reminders();
    set_reminder(s, meetings[0].clone(), false, failed);
}

pub(crate) fn reminder_three(s: &mut crate::Shell) {
    reminder_custom(
        s,
        "Design review",
        "https://meet.google.com/abc-defg-hij https://app.slack.com/huddle/T1/C2 https://teams.microsoft.com/meet/42",
        false,
    );
}

fn reminder_six_with(s: &mut crate::Shell, failed: bool) {
    reminder_custom(
        s,
        "Design review",
        "https://meet.google.com/abc-defg-hij https://meet.google.com/xyz-abcd-wxy https://app.slack.com/huddle/T1/C2 https://teams.microsoft.com/meet/42 https://zoom.us/j/123456789 https://zoom.us/j/987654321",
        failed,
    );
}

pub(crate) fn reminder_six(s: &mut crate::Shell) {
    reminder_six_with(s, false);
}

pub(crate) fn reminder_six_failed(s: &mut crate::Shell) {
    reminder_six_with(s, true);
}

pub(crate) fn reminder_long(s: &mut crate::Shell) {
    reminder_custom(
        s,
        "Quarterly planning review with design partners, engineering leads, and stakeholders",
        "https://meet.google.com/abc-defg-hij https://app.slack.com/huddle/T1/C2 https://teams.microsoft.com/meet/42",
        false,
    );
}

pub(crate) fn history(shell: &mut crate::Shell, streamer: bool, seed: fn(&crate::Shell)) {
    shell.registry.start();
    shell.shown();
    shell.streamer = streamer;
    seed(shell);
    assert!(shell.open_command(
        CommandRef {
            plugin: PluginId("clipboard"),
            command: CommandId("history"),
        },
        &mut rune::Tx::default(),
    ));
}

/// Push a deterministic message fixture as the devtools plugin. Only the
/// masked scene runs in streamer mode; the rest show the fixture's
/// unmasked values and result text.
pub(crate) fn message(shell: &mut crate::Shell, scene: &str) {
    shell.registry.start();
    shell.shown();
    shell.streamer = scene.ends_with("masked");
    let mut tx = rune::Tx::default();
    shell.push(
        PluginId("devtools"),
        sigil_devtools::message_fixture(scene),
        &mut tx,
    );
}

/// Deterministic age armor used only to select the decrypt entry in
/// clipboard history. The body is placeholder text, not a real ciphertext.
pub(crate) const AGE_ARMOR: &str = concat!(
    "-----BEGIN AGE ENCRYPTED FILE-----\n",
    "aGVsbG8gd29ybGQgdGhpcyBpcyBmaXh0dXJlIHRleHQK\n",
    "Zm9yIHNjcmVlbnNob3RzIG9ubHkK\n",
    "-----END AGE ENCRYPTED FILE-----",
);

/// Seed the armor last so it is the selected history entry.
fn seed_armor(s: &crate::Shell) {
    seed_clipboard(s);
    let mut clip = Clip::text(AGE_ARMOR);
    clip.source_app = Some("org.example.Notes".into());
    s.registry.dispatch(&Event::ClipboardChanged(clip));
}

/// Open real history with the text (or armor) entry selected and its
/// actions menu open on the message action (Paste, Copy, message, ...).
pub(crate) fn clipboard_crypto(shell: &mut crate::Shell, armored: bool) {
    history(
        shell,
        false,
        if armored { seed_armor } else { seed_clipboard },
    );
    shell.list.action = Some(2);
}

/// Open masked image history and hold Alt through the real preview-key path.
pub(crate) fn reveal_image(shell: &mut crate::Shell) {
    history(shell, true, seed_images);
    let mut tx = rune::Tx::default();
    assert!(shell.preview_key(
        &rune::KeyEvent {
            key: rune::Key::Modifier {
                modifier: rune::Modifier::AltLeft,
                pressed: true,
            },
            mods: rune::Mods::ALT,
        },
        &mut tx,
    ));
    assert!(shell.preview_hold.is_some());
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

pub(crate) fn seed_long_clipboard(s: &crate::Shell) {
    let lines = (1..=25)
        .map(|i| format!("Project handoff: item {i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    s.registry
        .dispatch(&Event::ClipboardChanged(Clip::text(lines)));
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
            metadata:vec![Metadata::new("Exit code","0"),Metadata::new("Duration","12.4 seconds"),Metadata::new("Target","Staging")],image:None
        })
    }
}

/// Exercise both storage paths in an isolated fixture database.
pub(crate) fn seed_images(shell: &crate::Shell) {
    seed_image_set(shell, true);
}

/// Seed only the saved image, so it is the default (first) selection.
pub(crate) fn seed_saved_image(shell: &crate::Shell) {
    seed_image_set(shell, false);
}

fn seed_image_set(shell: &crate::Shell, include_private: bool) {
    seed_clipboard(shell);
    for private in [false, true] {
        if private && !include_private {
            continue;
        }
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
        // Synthetic only: a file path also carried as the clip's text, as Finder copies do.
        let path = if private {
            "/fixtures/screenshots/Evening study extended.png"
        } else {
            "/fixtures/screenshots/Quarterly review final.png"
        };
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
                text: Some(format!("{path}\n")),
                image_png: Some(image.png().into()),
                files: vec![std::path::PathBuf::from(path)],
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

pub(crate) fn icon_scores() -> FrecencySnapshot {
    [
        ("fixture", "Calendar"),
        ("clipboard", "command/history"),
        ("emoji", "command/pick"),
        ("quicklinks", "config:0"),
        ("quicklinks", "command/create"),
        ("gif", "command/search"),
        ("sigil", "streamer"),
        ("fixture", "command/build"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (plugin, key))| {
        (
            ItemRef {
                plugin: PluginId(plugin),
                key: key.into(),
            },
            (10 - i) as f64,
        )
    })
    .collect()
}

pub(crate) fn update_ready(shell: &mut crate::Shell) {
    shell.shown();
    shell.updates.stage_fixture(semver::Version::new(0, 3, 0));
}

/// Synthetic rows for the `attention` scene, one per urgency plus a plain baseline.
/// Keys reuse `APPS` entries so the unchanged fixture scores order an empty query.
struct AttentionFixture;

fn attention_row(
    index: usize,
    title: &str,
    primary: Action,
    icon: Icon,
    subtitle: Option<&str>,
    attention: Option<Attention>,
) -> Item {
    let mut item = Item::new(APPS[index].0, title, primary).icon(icon);
    if let Some(subtitle) = subtitle {
        item = item.subtitle(subtitle);
    }
    if let Some(attention) = attention {
        item = item.attention(attention);
    }
    item
}

impl Plugin for AttentionFixture {
    fn manifest(&self) -> Manifest {
        Manifest::new("fixture", "Applications")
    }

    fn start(&self, host: Host) {
        let hud = |text: &str| Effect::Hud(text.into());
        host.publish(vec![
            attention_row(
                0,
                "Restart to Update Sigil",
                Action::new("Restart to Update Sigil", hud("Restarting to update Sigil")),
                Icon::Symbol("update"),
                None,
                Some(Attention::Important),
            ),
            attention_row(
                1,
                "Project kickoff",
                Action::new("Join meeting", hud("Opening Project kickoff")),
                Icon::Symbol("link"),
                Some("In 4 min \u{00b7} 2 join options"),
                Some(Attention::TimeSensitive),
            ),
            attention_row(
                2,
                "Renew sign-in",
                Action::new("Renew sign-in", hud("Renewing sign-in")),
                Icon::Symbol("key"),
                Some("Session expires soon"),
                Some(Attention::Critical),
            ),
            attention_row(
                3,
                "Notes",
                Action::new("Open", hud("Opening Notes")),
                Icon::Symbol("app"),
                Some("Personal workspace"),
                None,
            )
            .accessory(Accessory::Text("Application".into())),
        ]);
    }
}

/// Show the synthetic attention rows with the kickoff (index 1) selected and the panel visible.
pub(crate) fn attention(shell: &mut crate::Shell) {
    *shell = crate::Shell::with_workers(
        None,
        vec![std::sync::Arc::new(AttentionFixture)],
        vec![],
        shell.workers.clone(),
    );
    shell.registry.start();
    shell.shown();
    let mut tx = rune::Tx::default();
    shell.request();
    shell.poll(0., &mut tx);
    shell.list.index = 1;
}

pub(crate) fn emoji(shell: &mut crate::Shell) {
    shell.registry.start();
    shell.shown();
    assert!(shell.open_command(
        CommandRef {
            plugin: PluginId("emoji"),
            command: CommandId("pick"),
        },
        &mut rune::Tx::default(),
    ));
}

pub(crate) fn scene(shell: &mut crate::Shell, name: &str) {
    use std::sync::Arc;
    if matches!(
        name,
        "scripts-args" | "scripts-args-error" | "scripts-args-dropdown" | "scripts-args-password"
    ) {
        return script_scene(shell, name);
    }
    let mut plugins = crate::plugins(Fixture, Default::default());
    let settings = sigil_gif::Settings {
        api_key: (name != "gif-nokey").then(|| "fixture".into()),
        ..Default::default()
    };
    plugins.push(Arc::new(sigil_gif::Gif::with_provider(
        settings,
        Arc::new(Pets {
            error: name == "gif-error",
        }),
        shell.workers.cache_dir().join("gifs"),
    )));
    if name.starts_with("aws-") {
        plugins.push(Arc::new(aws_scene(name)));
    }
    if name.starts_with("github-") {
        if name == "github-repos" {
            let dir = shell.registry.host(PluginId("github")).data_dir();
            std::fs::write(
                dir.join("recent.json"),
                r#"["acme/launchpad","octo-labs/rune-kit-demo"]"#,
            )
            .unwrap();
        }
        let settings = sigil_github::Settings {
            token: (name != "github-nokey").then(|| "fixture".into()),
            orgs: if name == "github-org-error" {
                vec!["acme-typo".into()]
            } else {
                vec![]
            },
            ..Default::default()
        };
        let startup = Registry::new(vec![], Arc::new(FrozenClock(shell.workers.clone()))).unwrap();
        let github = sigil_github::GitHub::with_provider(settings, Arc::new(DemoGitHub));
        github.start(startup.host(PluginId("github")));
        plugins.push(Arc::new(StartedGitHub(github)));
    }
    if name == "icons" {
        plugins.push(Arc::new(sigil_emoji::Emoji::new(Default::default())));
        plugins.push(Arc::new(sigil_quicklinks::Quicklinks::new(
            sigil_quicklinks::Settings {
                links: vec![sigil_quicklinks::LinkSpec {
                    name: "Team docs".into(),
                    url: "https://docs.example/".into(),
                    keyword: None,
                    icon: None,
                }],
            },
            None,
        )));
    }
    if name == "quicklinks" {
        let dir = shell.registry.host(PluginId("quicklinks")).data_dir();
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            r#"[[plugins.quicklinks.links]]
name = "Team docs"
url = "https://docs.example/"

[[plugins.quicklinks.links]]
name = "Issue tracker"
url = "https://issues.example/"
keyword = "issues"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("links.json"),
            r#"{"last_id":2,"links":{
                "1":{"name":"Reading list","url":"https://read.example/","icon":"♥"},
                "2":{"name":"Rust docs","url":"https://docs.rs/","keyword":"rs"}
            }}"#,
        )
        .unwrap();
        plugins.push(Arc::new(sigil_quicklinks::Quicklinks::new(
            Default::default(),
            Some(path),
        )));
    }
    *shell = crate::Shell::with_workers(None, plugins, vec![], shell.workers.clone());
    shell.icon_scene = name == "icons";
    shell.shown();
    if name.starts_with("aws-") {
        shell.registry.start();
        assert!(shell.open_command(
            CommandRef {
                plugin: PluginId("aws"),
                command: CommandId("environments"),
            },
            &mut rune::Tx::default(),
        ));
    }
}

fn aws_scene(name: &str) -> sigil_aws::Aws {
    use sigil_aws::{
        Account, AuthProgress, Aws, Catalog, Error, Settings, SyncPhase, SyncSnapshot,
    };
    let phase = match name {
        "aws-unconfigured" => SyncPhase::Unconfigured,
        "aws-waiting" => SyncPhase::WaitingForBrowser(AuthProgress {
            user_code: "ABCD-EFGH".into(),
            verification_uri_complete: "https://signin.example/device?user_code=ABCD-EFGH".into(),
            expires_at_unix: 2_000_000_000,
        }),
        "aws-error" => SyncPhase::Failed(Error::ExpiredToken),
        "aws-environments" => SyncPhase::Idle,
        _ => unreachable!(),
    };
    let mut settings = Settings::default();
    if phase != SyncPhase::Unconfigured {
        settings.start_url = Some("https://acme.awsapps.com/start".into());
        settings.region = Some("us-east-1".into());
    }
    let catalog = matches!(phase, SyncPhase::Idle | SyncPhase::Failed(_)).then(|| {
        let portal = settings.portal().unwrap();
        let account = |id: &str, name: &str| Account {
            account_id: id.into(),
            account_name: name.into(),
            email_address: format!("{name}@example.com"),
        };
        Catalog {
            version: sigil_aws::CATALOG_VERSION,
            start_url: portal.start_url,
            region: portal.region,
            synced_at_unix: 1_798_000_000,
            environments: sigil_aws::build_environments(vec![
                (
                    account("111122223333", "staging"),
                    vec!["PowerUserAccess".into()],
                ),
                (
                    account("222233334444", "production"),
                    vec!["ReadOnlyAccess".into(), "AdministratorAccess".into()],
                ),
            ]),
        }
    });
    Aws::with_snapshot(settings, SyncSnapshot { phase, catalog })
}

struct DemoScripts;

impl Plugin for DemoScripts {
    fn manifest(&self) -> Manifest {
        Manifest::new("scripts", "Scripts")
    }

    fn start(&self, host: Host) {
        let script = |title: &'static str, subtitle: &'static str| {
            Item::new(title, title, Action::new("Run", Effect::Hud("Demo".into())))
                .icon(Icon::Symbol("terminal"))
                .subtitle(subtitle)
                .accessory(Accessory::Text("Script".into()))
        };
        let service = Argument {
            placeholder: "Service".into(),
            kind: FieldKind::Text,
            optional: false,
        };
        host.publish(vec![
            script("Deploy Service", "Release a service").arguments(vec![
                service.clone(),
                Argument {
                    placeholder: "Token".into(),
                    kind: FieldKind::Password,
                    optional: false,
                },
                Argument {
                    placeholder: "Region".into(),
                    kind: FieldKind::Dropdown(vec![
                        ("east".into(), "US East".into()),
                        ("west".into(), "EU West".into()),
                        ("south".into(), "AP South".into()),
                    ]),
                    optional: true,
                },
            ]),
            script("Deployment Status", "Check rollout progress").arguments(vec![service]),
            script("Deployment History", "List recent releases"),
        ]);
    }
}

fn script_scene(shell: &mut crate::Shell, name: &str) {
    use rune::{Key, Tx};

    *shell = crate::Shell::with_workers(
        None,
        vec![std::sync::Arc::new(DemoScripts)],
        vec![],
        shell.workers.clone(),
    );
    shell.registry.start();
    search(shell, "deploy");
    // Complete the initial search before editing so setup preserves the selected item and its values.
    let mut tx = Tx::default();
    shell.request();
    shell.poll(0., &mut tx);
    if name == "scripts-args" {
        return;
    }
    if name == "scripts-args-error" {
        assert!(shell.try_take_inline_args(&mut tx).is_none());
        return;
    }
    let fields = &mut shell.inline_args.as_mut().unwrap().fields;
    fields[0].edit.insert("billing");
    fields[1].edit.insert("api-key-demo");
    shell.focus_inline_arg(2, &mut tx);
    shell.inline_arg_key(2, &Key::Down.into(), &mut tx);
    shell.inline_arg_key(2, &Key::Down.into(), &mut tx);
    if name == "scripts-args-password" {
        shell.inline_arg_key(2, &Key::Enter.into(), &mut tx);
        shell.focus_inline_arg(1, &mut tx);
    }
}
struct Pets {
    error: bool,
}
impl sigil_gif::Provider for Pets {
    fn search(&self, _: &str, page: u32, id: &str) -> Result<sigil_gif::Page, String> {
        self.trending(page, id)
    }
    fn trending(&self, _: u32, _: &str) -> Result<sigil_gif::Page, String> {
        if self.error {
            return Err("Klipy request failed (429)".into());
        }
        let names = [
            "Happy cat",
            "Hello bear",
            "Peach kitten",
            "Sleepy bear",
            "Midnight cat",
            "Dancing bear",
            "Garden kitten",
            "Purple bear",
        ];
        let items = (0..16)
            .map(|i| sigil_gif::GifItem {
                slug: format!("pet-{i}"),
                title: names[i % 8].into(),
                preview: format!("small/{}", i % 8),
                gif: format!("large/{}", i % 8),
            })
            .collect();
        Ok(sigil_gif::Page {
            items,
            has_next: false,
        })
    }
    fn fetch(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        let index = url
            .split_once('/')
            .and_then(|(_, i)| i.parse::<usize>().ok())
            .filter(|i| *i < 8)
            .ok_or("Missing fixture")?;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("assets/fixtures/pet{index}.gif"));
        std::fs::read(path)
            .ok()
            .filter(|bytes| bytes.len() <= limit)
            .ok_or_else(|| "Invalid fixture".into())
    }
}

struct DemoGitHub;

impl sigil_github::Provider for DemoGitHub {
    fn viewer(&self) -> Result<String, sigil_github::Error> {
        Ok("octo-demo".into())
    }

    fn viewer_repos(&self, _: Option<&str>) -> Result<sigil_github::RepoPage, sigil_github::Error> {
        let repos = [
            ("acme/launchpad", "Release dashboard", true, false),
            ("octo-labs/rune-kit-demo", "Component gallery", false, true),
            (
                "acme/billing-api",
                "Invoices and subscriptions",
                true,
                false,
            ),
            ("acme/billing-docs", "Integration guides", false, false),
            (
                "octo-labs/billing-sandbox",
                "Sample checkout flows",
                false,
                true,
            ),
            ("acme/star-map", "Interactive sky atlas", false, false),
        ]
        .into_iter()
        .map(|(name, description, private, fork)| sigil_github::Repo {
            name_with_owner: name.into(),
            description: Some(description.into()),
            url: format!("https://github.com/{name}"),
            private,
            fork,
            pushed_at: None,
        })
        .collect();
        Ok(sigil_github::RepoPage { repos, next: None })
    }

    fn org_repos(
        &self,
        org: &str,
        _: Option<&str>,
    ) -> Result<sigil_github::RepoPage, sigil_github::Error> {
        Err(sigil_github::Error::OrgUnavailable(org.into()))
    }

    fn pull_requests(&self) -> Result<sigil_github::PrGroups, sigil_github::Error> {
        use sigil_github::{Checks, Pr, PrGroups, Review};
        let pr = |repo: &str, number, title: &str, branch: &str, checks, review, draft| Pr {
            repo: repo.into(),
            number,
            title: title.into(),
            branch: branch.into(),
            url: format!("https://github.com/{repo}/pull/{number}"),
            checks,
            review,
            draft,
            updated_at: "2026-01-15T12:00:00Z".into(),
        };
        Ok(PrGroups {
            review_requested: vec![pr(
                "acme/launchpad",
                82,
                "Add release filters",
                "feat/filters",
                Checks::Pending,
                Review::Required,
                false,
            )],
            mine: vec![
                pr(
                    "acme/billing-api",
                    41,
                    "Retry failed invoices",
                    "fix/retries",
                    Checks::Passing,
                    Review::Approved,
                    false,
                ),
                pr(
                    "acme/star-map",
                    17,
                    "Preview constellations",
                    "feat/stars",
                    Checks::Pending,
                    Review::None,
                    true,
                ),
            ],
            assigned: vec![pr(
                "acme/launchpad",
                76,
                "Fix date sorting",
                "fix/sort",
                Checks::Failing,
                Review::ChangesRequested,
                false,
            )],
        })
    }
}

// Fixture workers join even delayed jobs immediately. Freeze the periodic
// refresh timer while still running the real startup fetch in the sandbox.
struct FrozenClock(std::sync::Arc<crate::services::Workers>);

impl Services for FrozenClock {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        self.0.spawn(job);
    }
    fn spawn_after(&self, _: std::time::Duration, _: Box<dyn FnOnce() + Send>) {}
    fn wake(&self) {
        self.0.wake();
    }
    fn data_dir(&self) -> std::path::PathBuf {
        self.0.data_dir()
    }
    fn cache_dir(&self) -> std::path::PathBuf {
        self.0.cache_dir()
    }
}

struct StartedGitHub(sigil_github::GitHub);

impl Plugin for StartedGitHub {
    fn perform(&self, payload: Payload, host: &Host) -> Outcome {
        self.0.perform(payload, host)
    }
    fn manifest(&self) -> Manifest {
        self.0.manifest()
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        self.0.open(cmd, host)
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        self.0.suggest(q)
    }
    fn stop(&self) {
        self.0.stop();
    }
}

pub(crate) fn search(shell: &mut crate::Shell, query: &str) {
    shell.shown();
    shell.input = rune::TextEdit::new(query);
    shell.input.focused = true;
}

pub(crate) fn tool(shell: &mut crate::Shell, command: &'static str) {
    let query = match command {
        "jwt" => "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjMiLCJuYW1lIjoiQWRhIn0.ZGVtbw",
        "timestamp" => "1735689600",
        "url" => "https://docs.example.org/guides/search?q=rust+apps&lang=en#results",
        "json" => {
            r#"{
  "name": "Sigil",
  "tools": ["JSON", "URL"]
}"#
        }
        "json-clipboard" | "json-edit" => {
            r#"{
  "name": "Sigil",
  "version": "1.0.0",
  "enabled": true,
  "tools": ["JSON", "URL", "Base64"],
  "settings": { "indent": 2 }
}"#
        }
        "json-string" => r#""{\"name\":\"Sigil\"}""#,
        "clipboard" => r#"{"name":"Sigil","enabled":true}"#,
        "base64" => "SGVsbG8sIFNpZ2lsIQ==",
        "case" => "Search developer tools",
        _ => unreachable!(),
    };
    let from_clipboard = matches!(command, "clipboard" | "json-clipboard");
    if from_clipboard {
        shell.workers.fixture_clipboard.as_ref().unwrap().set_offer(
            rune::clipboard::ClipboardOffer::new()
                .mime("text/plain;charset=utf-8", query.as_bytes().to_vec()),
        );
    }
    shell.registry.start();
    shell.shown();
    let mut tx = rune::Tx::default();
    assert!(shell.open_command(
        CommandRef {
            plugin: PluginId("devtools"),
            command: CommandId(match command {
                "json-string" | "clipboard" | "json-clipboard" | "json-edit" => "json",
                _ => command,
            }),
        },
        &mut tx
    ));
    if from_clipboard {
        shell.poll(0.02, &mut tx);
        assert_eq!(shell.input.text, query);
        return;
    }
    shell.input = rune::TextEdit::new(query);
    shell.input.focused = true;
    shell.changed(&mut tx);
    if command == "json-edit" {
        shell.open_input_editor(&mut tx);
    }
}
