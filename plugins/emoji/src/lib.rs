use emojis::{Emoji as Glyph, Group};
use serde::Deserialize;
use sigil_core::settings::{FieldKind, SettingField, SettingValue, SettingsSchema};
use sigil_core::{
    Action, Clip, Command, CommandId, Effect, Host, Icon, Item, Manifest, Outcome, Payload, Plugin,
    Query, Screen, Section, Shortcut, View,
};
use std::{
    fs,
    sync::{Arc, Mutex},
};

#[cfg(test)]
mod props;
#[cfg(test)]
mod reload_props;
#[cfg(test)]
mod schema_props;
#[cfg(test)]
mod tests;

/// Configuration for `[plugins.emoji]`. Missing fields use their defaults.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Preferred variant for emoji that support skin tones. Defaults to `default`.
    pub skin_tone: SkinTone,
}

/// Settings controls for the Emoji page.
pub fn settings_schema() -> SettingsSchema {
    let tones = [
        ("default", "Default"),
        ("light", "Light"),
        ("medium-light", "Medium light"),
        ("medium", "Medium"),
        ("medium-dark", "Medium dark"),
        ("dark", "Dark"),
    ];
    SettingsSchema {
        fields: vec![SettingField {
            key: "skin_tone".into(),
            label: "Skin tone".into(),
            help: "Choose the skin tone for emoji that support it.".into(),
            kind: FieldKind::Choice(
                tones
                    .into_iter()
                    .map(|(value, label)| (value.into(), label.into()))
                    .collect(),
            ),
            default: SettingValue::String("default".into()),
        }],
    }
}

/// Skin tone for the picker and root suggestions. Accepted values are `default`
/// (unmodified, the default), `light`, `medium-light`, `medium`, `medium-dark`, and `dark`.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkinTone {
    #[default]
    Default,
    Light,
    MediumLight,
    Medium,
    MediumDark,
    Dark,
}

impl SkinTone {
    fn apply(self, g: &'static Glyph) -> &'static Glyph {
        use emojis::SkinTone as Tone;
        g.with_skin_tone(match self {
            Self::Default => Tone::Default,
            Self::Light => Tone::Light,
            Self::MediumLight => Tone::MediumLight,
            Self::Medium => Tone::Medium,
            Self::MediumDark => Tone::MediumDark,
            Self::Dark => Tone::Dark,
        })
        .unwrap_or(g)
    }
}

fn group_name(group: Group) -> &'static str {
    match group {
        Group::SmileysAndEmotion => "Smileys & Emotion",
        Group::PeopleAndBody => "People & Body",
        Group::AnimalsAndNature => "Animals & Nature",
        Group::FoodAndDrink => "Food & Drink",
        Group::TravelAndPlaces => "Travel & Places",
        Group::Activities => "Activities",
        Group::Objects => "Objects",
        Group::Symbols => "Symbols",
        Group::Flags => "Flags",
    }
}

struct Entry {
    glyph: &'static Glyph,
    names: Vec<String>,
    keywords: String,
}

impl Entry {
    fn new(base: &'static Glyph, tone: SkinTone) -> Self {
        let glyph = tone.apply(base);
        let mut names = vec![base.name().to_lowercase()];
        if glyph.as_str() != base.as_str() {
            names.push(glyph.name().to_lowercase());
        }
        names.extend(base.shortcodes().map(str::to_lowercase));
        let synonyms = match base.as_str() {
            "🔥" => "hot flame lit",
            "😂" => "laugh crying lol",
            "👍" => "yes approve like",
            "👎" => "no disapprove dislike",
            "🙏" => "please thanks thank you",
            "🎉" => "celebrate congratulations",
            "❤️" => "love",
            _ => "",
        };
        Self {
            glyph,
            names,
            keywords: format!("{} {synonyms}", group_name(base.group()).to_lowercase()),
        }
    }
    fn rank(&self, q: &str, words: &[&str]) -> Option<u8> {
        if self.names.iter().any(|n| n == q) {
            Some(0)
        } else if self.names.iter().any(|n| n.starts_with(q)) {
            Some(1)
        } else if words
            .iter()
            .all(|w| self.names.iter().any(|n| n.contains(w)) || self.keywords.contains(w))
        {
            Some(2)
        } else {
            None
        }
    }
}

fn item(g: &'static Glyph) -> Item {
    let key = g.as_str();
    let payload = |verb| Payload(format!("{verb}:{key}").into());
    Item::new(key, g.name(), Action::new("Paste", payload("paste")))
        .icon(Icon::Emoji(key.into()))
        .action(Action::new("Copy", payload("copy")).shortcut(Shortcut("cmd+enter")))
        .action(
            Action::new("Copy Name", Effect::Copy(Clip::text(g.name())))
                .shortcut(Shortcut("cmd+shift+c")),
        )
}

const COLUMNS: u8 = 12;
const LIMIT: usize = 2 * COLUMNS as usize;
type Recent = Vec<&'static str>;

#[derive(Default)]
struct History {
    state: Mutex<HistoryState>,
    // Serialize disk access without blocking ordinary picks or polling on I/O.
    loaded: Mutex<bool>,
}

#[derive(Default)]
struct HistoryState {
    recent: Recent,
    pending: Option<Host>,
    stopped: bool,
}

impl History {
    // A missing worker means stop: wait for active I/O, then take over any queued save.
    fn sync(&self, tone: SkinTone, worker: Option<&Host>) {
        let mut loaded = self.loaded.lock().unwrap();
        let pending = {
            let mut state = self.state.lock().unwrap();
            if state.stopped {
                return;
            }
            state.stopped = worker.is_none();
            state.pending.take()
        };
        let Some(host) = pending.as_ref().or(worker) else {
            return;
        };
        let path = host.data_dir().join("recent.json");
        if !*loaded {
            // A pick may have happened before the startup job ran.
            if let Some(saved) = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
            {
                let mut state = self.state.lock().unwrap();
                let recent = &mut state.recent;
                for key in saved {
                    if recent.len() == LIMIT {
                        break;
                    }
                    if let Some(g) = emojis::get(&key) {
                        let key = tone.apply(g).as_str();
                        if !recent.contains(&key) {
                            recent.push(key);
                        }
                    }
                }
            }
            *loaded = true;
        }

        if pending.is_some() {
            let snapshot = self.state.lock().unwrap().recent.clone();
            let bytes = serde_json::to_vec(&snapshot).unwrap();
            if let Err(err) = sigil_core::write_atomic(&path, &bytes) {
                eprintln!("emoji: could not save recent picks: {err}");
                // Allow a later worker or stop to retry a failed write.
                self.state.lock().unwrap().pending = pending;
            }
        }
    }
}

/// Searchable emoji picker with root suggestions and a shared history of recent picks.
#[derive(Clone)]
pub struct Emoji {
    entries: Arc<[Entry]>,
    history: Arc<History>,
    tone: SkinTone,
}

impl Emoji {
    /// Builds the search index using the configured tone. Startup loads recent picks asynchronously.
    pub fn new(settings: Settings) -> Self {
        Self {
            entries: emojis::iter()
                .map(|g| Entry::new(g, settings.skin_tone))
                .collect(),
            history: Arc::default(),
            tone: settings.skin_tone,
        }
    }
    fn results(&self, q: &str, limit: usize) -> Vec<Item> {
        let q = q.trim().trim_matches(':').trim().to_lowercase();
        let words: Vec<_> = q.split_whitespace().collect();
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .filter_map(|e| e.rank(&q, &words).map(|rank| (rank, e.glyph)))
            .collect();
        hits.sort_by_key(|hit| hit.0);
        hits.into_iter().take(limit).map(|(_, g)| item(g)).collect()
    }

    fn sync_history(&self, host: &Host) {
        let history = self.history.clone();
        let tone = self.tone;
        let worker = host.clone();
        host.spawn(move || {
            history.sync(tone, Some(&worker));
            worker.wake();
        });
    }
}

impl Plugin for Emoji {
    fn manifest(&self) -> Manifest {
        Manifest::new("emoji", "Emoji").command(
            Command::view("pick", "Search Emoji")
                .hotkey("ctrl+cmd+space")
                .icon(Icon::Symbol("emoji")),
        )
    }
    fn start(&self, host: Host) {
        self.sync_history(&host);
    }
    fn stop(&self) {
        self.history.sync(self.tone, None);
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        let query = q.as_str().to_lowercase();
        let term = query.strip_suffix(" emoji").unwrap_or(&query);
        if query.starts_with(':') || term != query {
            self.results(term, 8)
        } else {
            vec![]
        }
    }
    fn open(&self, cmd: &CommandId, _host: Host) -> Option<Box<dyn View>> {
        if *cmd != CommandId("pick") {
            return None;
        }
        let mut picker = Picker {
            plugin: self.clone(),
            sections: vec![],
            recent: vec![],
            browsing: true,
        };
        picker.set_query("");
        Some(Box::new(picker))
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        let Some((verb, g)) =
            p.0.split_once(':')
                .and_then(|(verb, key)| emojis::get(key).map(|g| (verb, g)))
        else {
            return Outcome::Done(vec![]);
        };
        let key = g.as_str();
        let effect = match verb {
            "paste" => Effect::Paste(Clip::text(key)),
            "copy" => Effect::Copy(Clip::text(key)),
            _ => return Outcome::Done(vec![]),
        };
        {
            let mut state = self.history.state.lock().unwrap();
            if state.stopped {
                return Outcome::Done(vec![]);
            }
            state.pending = Some(host.clone());
            let recent = &mut state.recent;
            recent.retain(|s| *s != key);
            recent.insert(0, key);
            recent.truncate(LIMIT);
        }
        self.sync_history(host);
        Outcome::Done(vec![effect])
    }
}

struct Picker {
    plugin: Emoji,
    sections: Vec<Section>,
    recent: Recent,
    browsing: bool,
}

impl View for Picker {
    fn title(&self) -> &str {
        "Search Emoji"
    }
    fn placeholder(&self) -> &str {
        "Search emoji…"
    }
    fn set_query(&mut self, q: &str) {
        self.browsing = q.trim().is_empty();
        if !self.browsing {
            self.sections = vec![Section {
                title: Some("Results".into()),
                items: self.plugin.results(q, usize::MAX),
            }];
            return;
        }
        self.recent = self.plugin.history.state.lock().unwrap().recent.clone();
        self.sections.clear();
        if !self.recent.is_empty() {
            self.sections.push(Section {
                title: Some("Recent".into()),
                items: self
                    .recent
                    .iter()
                    .filter_map(|s| emojis::get(s))
                    .map(item)
                    .collect(),
            });
        }
        // Keep selection by key unambiguous when a glyph appears in Recent.
        for group in Group::iter() {
            let items = group
                .emojis()
                .map(|g| self.plugin.tone.apply(g))
                .filter(|g| !self.recent.contains(&g.as_str()))
                .map(item)
                .collect();
            self.sections.push(Section {
                title: Some(group_name(group).into()),
                items,
            });
        }
    }
    fn poll(&mut self) -> bool {
        if self.browsing && self.recent != self.plugin.history.state.lock().unwrap().recent {
            self.set_query("");
            return true;
        }
        false
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Grid {
            columns: COLUMNS,
            sections: &self.sections,
        }
    }
    fn perform(&mut self, p: Payload, host: &Host) -> Outcome {
        self.plugin.perform(p, host)
    }
}
