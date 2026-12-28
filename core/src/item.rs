use crate::FieldKind;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    borrow::Cow,
    collections::HashSet,
    fmt,
    path::PathBuf,
    sync::{Arc, Mutex},
};
/// Stable plugin namespace; use a slash-free identifier.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PluginId(pub &'static str);
/// Stable key within a plugin.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemKey(Arc<str>);
/// Persistent identity of a launcher item.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemRef {
    pub plugin: PluginId,
    pub key: ItemKey,
}
/// Local command identifier.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommandId(pub &'static str);
/// Command and its owning plugin.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommandRef {
    pub plugin: PluginId,
    pub command: CommandId,
}
/// Opaque plugin action argument.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Payload(pub Arc<str>);

/// Inline input collected in root search before running an item's primary action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Argument {
    pub placeholder: String,
    pub optional: bool,
    pub kind: FieldKind,
}

/// Searchable entry with at least one action.
#[derive(Clone, Debug)]
pub struct Item {
    pub key: ItemKey,
    pub title: String,
    pub subtitle: Option<String>,
    /// Safe stand-in title when masked, or None for ordinary items.
    pub sensitive: Option<String>,
    pub keywords: Vec<String>,
    pub icon: Icon,
    pub accessories: Vec<Accessory>,
    pub attention: Option<Attention>,
    /// Ordered inputs displayed in the root search bar when selected.
    pub arguments: Vec<Argument>,
    pub actions: Actions,
}

/// The primary action always comes first.
#[derive(Clone, Debug)]
pub struct Actions {
    primary: Action,
    rest: Vec<Action>,
}
/// An operation offered by an item.
#[derive(Clone, Debug)]
pub struct Action {
    pub title: Cow<'static, str>,
    pub shortcut: Option<Shortcut>,
    pub run: Run,
}

/// Shell accelerator string.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut(pub &'static str);
/// Shell operation or plugin callback.
#[derive(Clone, Debug)]
pub enum Run {
    Effect(Effect),
    Plugin(Payload),
}
/// Operation executed by the shell.
#[derive(Clone, Debug)]
pub enum Effect {
    /// Open the shell's multiline input editor for the active view.
    EditInput,
    Open(PathBuf),
    OpenUrl(String),
    Reveal(PathBuf),
    Copy(Clip),
    Paste(Clip),
    OpenCommand(CommandRef),
    Hud(String),
    /// Show `text` normally and `masked` while streamer mode is on.
    SensitiveHud {
        text: String,
        masked: String,
    },
    /// Hide the panel without performing another operation.
    Close,
    /// Return to the previous view and keep the panel open. The shell ignores a
    /// Pop that arrives after the user has left the view that requested it.
    Pop,
    /// Ask the shell to toggle Sigil-wide streamer mode.
    ToggleStreamerMode,
}
/// Icon source interpreted by the shell.
#[derive(Clone, Debug)]
pub enum Icon {
    None,
    App(PathBuf),
    File(PathBuf),
    Themed(String),
    Emoji(Arc<str>),
    Image(ImageSrc),
    Favicon(String),
    Symbol(&'static str),
}
/// A remote, file-backed, or in-memory image.
#[derive(Clone)]
pub enum ImageSrc {
    Url(String),
    File(PathBuf),
    /// In-memory encoded image (for example, PNG). The shell uses `id`,
    /// a stable hash of the image content, as its image-cache key.
    Bytes {
        id: u64,
        data: Arc<[u8]>,
    },
}

impl fmt::Debug for ImageSrc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(url) => f.debug_tuple("Url").field(url).finish(),
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
            Self::Bytes { id, data } => f
                .debug_struct("Bytes")
                .field("id", id)
                .field("len", &data.len())
                .finish(),
        }
    }
}
/// How urgently an item needs attention.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Attention {
    Important,
    TimeSensitive,
    Critical,
}
/// Secondary item annotation.
#[derive(Clone, Debug)]
pub enum Accessory {
    Text(String),
    Tag(String),
}
/// Clipboard representations of a single selection.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub text: Option<String>,
    pub html: Option<String>,
    pub image_png: Option<Arc<[u8]>>,
    pub files: Vec<PathBuf>,
    pub url: Option<String>,
    pub custom: Vec<(String, Arc<[u8]>)>,
    pub source_app: Option<String>,
    pub concealed: bool,
}
impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl From<&str> for ItemKey {
    fn from(s: &str) -> Self {
        Self(s.into())
    }
}
impl From<String> for ItemKey {
    fn from(s: String) -> Self {
        Self(s.into())
    }
}
impl ItemKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl Serialize for ItemRef {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{}/{}", self.plugin, self.key.as_str()))
    }
}
impl<'de> Deserialize<'de> for ItemRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        let (id, key) = text
            .split_once('/')
            .ok_or_else(|| serde::de::Error::custom("expected plugin/key"))?;
        // PluginId requires static storage. Intern each namespace once, never the item keys.
        static IDS: std::sync::LazyLock<Mutex<HashSet<&'static str>>> =
            std::sync::LazyLock::new(Default::default);
        let mut ids = IDS.lock().unwrap_or_else(|e| e.into_inner());
        let name = ids.get(id).copied().unwrap_or_else(|| {
            let name: &'static str = Box::leak(id.into());
            ids.insert(name);
            name
        });
        Ok(Self {
            plugin: PluginId(name),
            key: key.into(),
        })
    }
}
impl Item {
    pub fn new(key: impl Into<ItemKey>, title: impl Into<String>, primary: Action) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            sensitive: None,
            keywords: vec![],
            icon: Icon::None,
            accessories: vec![],
            attention: None,
            arguments: Vec::new(),
            actions: Actions {
                primary,
                rest: vec![],
            },
        }
    }
    /// Mark this item sensitive with a safe stand-in title for masked display.
    /// The subtitle and accessories stay visible and must contain no sensitive content.
    pub fn sensitive(mut self, label: impl Into<String>) -> Self {
        self.sensitive = Some(label.into());
        self
    }
    pub fn subtitle(mut self, s: impl Into<String>) -> Self {
        self.subtitle = Some(s.into());
        self
    }
    pub fn keyword(mut self, s: impl Into<String>) -> Self {
        self.keywords.push(s.into());
        self
    }
    pub fn accessory(mut self, a: Accessory) -> Self {
        self.accessories.push(a);
        self
    }
    pub fn attention(mut self, attention: Attention) -> Self {
        self.attention = Some(attention);
        self
    }
    pub fn arguments(mut self, args: Vec<Argument>) -> Self {
        self.arguments = args;
        self
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = i;
        self
    }
    pub fn action(mut self, a: Action) -> Self {
        self.actions.rest.push(a);
        self
    }
}
impl Actions {
    pub fn primary(&self) -> &Action {
        &self.primary
    }
    pub fn iter(&self) -> impl Iterator<Item = &Action> {
        std::iter::once(&self.primary).chain(&self.rest)
    }
    #[allow(clippy::len_without_is_empty)] // Empty action lists are unrepresentable.
    pub fn len(&self) -> usize {
        1 + self.rest.len()
    }
}
impl Action {
    pub fn new(title: impl Into<Cow<'static, str>>, run: impl Into<Run>) -> Self {
        Self {
            title: title.into(),
            shortcut: None,
            run: run.into(),
        }
    }
    pub fn shortcut(mut self, s: Shortcut) -> Self {
        self.shortcut = Some(s);
        self
    }
}
impl From<Effect> for Run {
    fn from(e: Effect) -> Self {
        Self::Effect(e)
    }
}
impl From<Payload> for Run {
    fn from(p: Payload) -> Self {
        Self::Plugin(p)
    }
}
impl Clip {
    pub fn text(s: impl Into<String>) -> Self {
        Self {
            text: Some(s.into()),
            ..Self::default()
        }
    }
}
