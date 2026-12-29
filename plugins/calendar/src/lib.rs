use linkify::{LinkFinder, LinkKind};
use sigil_core::{
    Action, Attention, Hit, Icon, Item, ItemKey, ItemRef, Payload, PluginId, Query, Run,
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};
use url::Url;

pub const ID: PluginId = PluginId("calendar");

#[derive(Clone)]
pub struct Event {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub title: String,
    pub all_day: bool,
    pub cancelled: bool,
    pub declined: bool,
    pub url: Option<String>,
    pub location: Option<String>,
    pub notes: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    Unknown,
    Readable,
    Denied,
    Restricted,
    WriteOnly,
    Unsupported,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Failure {
    Access(Access),
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    SlackHuddle,
    GoogleMeet,
    Teams,
    Zoom,
}
/// URL-free projection of one destination: opaque key, provider service,
/// and its 1-based ordinal when the same service appears more than once
/// in the occurrence (None for a sole link of that service).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingLink {
    pub key: ItemKey,
    pub service: Service,
    pub ordinal: Option<usize>,
}

impl MeetingLink {
    /// Provider label, numbered (e.g. "Zoom 2") when ordinal is set.
    pub fn label(&self) -> String {
        labeled(self.service, self.ordinal)
    }
}

#[derive(Clone)]
struct Destination {
    key: ItemKey,
    service: Service,
    ordinal: Option<usize>,
    url: url::Url,
}

#[derive(Clone)]
pub struct Meeting {
    pub key: ItemKey,
    pub title: String,
    pub start: i64,
    pub end: i64,
    destinations: Vec<Destination>,
    id: String,
}

/// Per-occurrence identity from event id and start only; opaque and not `Debug`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct MeetingIdentity(String, i64);

impl Meeting {
    pub fn identity(&self) -> MeetingIdentity {
        MeetingIdentity(self.id.clone(), self.start)
    }

    /// URL-free links for this occurrence, in destination order.
    pub fn links(&self) -> Vec<MeetingLink> {
        self.destinations
            .iter()
            .map(|d| MeetingLink {
                key: d.key.clone(),
                service: d.service,
                ordinal: d.ordinal,
            })
            .collect()
    }
}

pub trait Provider: Send + Sync + 'static {
    fn access(&self) -> Access;
    fn request(&self, done: Box<dyn FnOnce(Result<Access, Failure>) + Send>);
    fn events(&self, from: i64, until: i64) -> Result<Vec<Event>, Failure>;
}

impl Service {
    fn label(self) -> &'static str {
        match self {
            Self::SlackHuddle => "Slack Huddle",
            Self::GoogleMeet => "Google Meet",
            Self::Teams => "Microsoft Teams",
            Self::Zoom => "Zoom",
        }
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
fn label(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn call(raw: &str) -> Option<(Service, Url)> {
    let (scheme, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if !scheme.eq_ignore_ascii_case("https")
        || authority.is_empty()
        || authority.contains('@')
        || raw.contains('\\')
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.collect();
    let service = match (url.host_str()?, parts.as_slice()) {
        ("app.slack.com", ["huddle", team, channel]) if !team.is_empty() && !channel.is_empty() => {
            Service::SlackHuddle
        }
        (host, ["huddle", channel])
            if !channel.is_empty()
                && host != "app.slack.com"
                && host.strip_suffix(".slack.com").is_some_and(label) =>
        {
            Service::SlackHuddle
        }
        ("meet.google.com", [code])
            if code.len() == 12
                && code.bytes().enumerate().all(|(i, b)| {
                    if i == 3 || i == 8 {
                        b == b'-'
                    } else {
                        b.is_ascii_alphabetic()
                    }
                }) =>
        {
            Service::GoogleMeet
        }
        ("teams.microsoft.com" | "teams.live.com", ["meet", id]) if digits(id) => Service::Teams,
        ("teams.microsoft.com" | "teams.live.com", ["l", "meetup-join", first, ..])
            if !first.is_empty() =>
        {
            Service::Teams
        }
        (host, path)
            if host == "zoom.us"
                || host
                    .strip_suffix(".zoom.us")
                    .is_some_and(|s| s.split('.').all(label)) =>
        {
            match path {
                ["j" | "s", id] | ["wc", "join", id] if digits(id) => Service::Zoom,
                ["my", name] if !name.is_empty() => Service::Zoom,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((service, url))
}

fn eligible(start: i64, end: i64, now: i64) -> bool {
    start <= now.saturating_add(1800) && end > now && end > start
}

fn fresh_key() -> ItemKey {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed).to_string().into()
}

fn safe_title(title: &str) -> &str {
    let title = title.trim();
    let mut links = LinkFinder::new();
    links.kinds(&[LinkKind::Url]).url_must_have_scheme(false);
    if title.is_empty() || links.links(title).next().is_some() {
        return "Untitled meeting";
    }
    let lower = title.to_ascii_lowercase();
    for label in ["password", "passcode", "pwd"] {
        for (i, _) in lower.match_indices(label) {
            if lower[..i].ends_with(char::is_alphanumeric) {
                continue;
            }
            let rest = &lower[i + label.len()..];
            let value = rest.trim_start();
            if value.starts_with([':', '=', '：']) || (rest != value && !value.is_empty()) {
                return "Untitled meeting";
            }
        }
    }
    title
}

pub fn select(events: Vec<Event>, now: i64, previous: &[Meeting]) -> Vec<Meeting> {
    let occurrence_keys: HashMap<_, _> = previous
        .iter()
        .map(|m| ((m.id.as_str(), m.start), &m.key))
        .collect();
    let destination_keys: HashMap<_, _> = previous
        .iter()
        .flat_map(|m| {
            m.destinations
                .iter()
                .map(move |d| ((m.id.as_str(), m.start, &d.url), &d.key))
        })
        .collect();
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]);
    let mut groups: HashMap<(String, i64), Meeting> = HashMap::new();
    for e in events {
        if e.id.trim().is_empty()
            || e.cancelled
            || e.declined
            || e.all_day
            || !eligible(e.start, e.end, now)
        {
            continue;
        }
        for source in [e.url, e.location, e.notes] {
            let Some(text) = source.as_deref().map(str::trim) else {
                continue;
            };
            for link in finder.links(text) {
                // Explicit boundaries take precedence over prose punctuation heuristics.
                let tail = &text[link.start()..];
                let bounded = match text[..link.start()].chars().next_back() {
                    None => Some(tail),
                    Some('<') => tail.split_once('>').map(|(url, _)| url),
                    Some(quote @ ('"' | '\'')) => tail.split_once(quote).map(|(url, _)| url),
                    _ => None,
                };
                let raw = bounded
                    .filter(|url| !url.contains(char::is_whitespace))
                    .unwrap_or_else(|| link.as_str());
                let Some((service, url)) = call(raw) else {
                    continue;
                };
                let group = groups
                    .entry((e.id.clone(), e.start))
                    .or_insert_with(|| Meeting {
                        key: occurrence_keys
                            .get(&(e.id.as_str(), e.start))
                            .map_or_else(fresh_key, |k| (*k).clone()),
                        title: safe_title(&e.title).into(),
                        start: e.start,
                        end: e.end,
                        destinations: Vec::new(),
                        id: e.id.clone(),
                    });
                if group.destinations.iter().any(|d| d.url == url) {
                    continue;
                }
                let key = destination_keys
                    .get(&(e.id.as_str(), e.start, &url))
                    .map_or_else(fresh_key, |k| (*k).clone());
                group.destinations.push(Destination {
                    key,
                    service,
                    ordinal: None,
                    url,
                });
            }
        }
    }
    let mut meetings: Vec<Meeting> = groups.into_values().collect();
    for meeting in &mut meetings {
        let mut positions = HashMap::<Service, (usize, usize)>::new();
        for i in 0..meeting.destinations.len() {
            let (first, count) = positions
                .entry(meeting.destinations[i].service)
                .or_insert((i, 0));
            *count += 1;
            if *count > 1 {
                meeting.destinations[*first].ordinal = Some(1);
                meeting.destinations[i].ordinal = Some(*count);
            }
        }
    }
    meetings.sort_by(|a, b| (a.start, &a.title, &a.id).cmp(&(b.start, &b.title, &b.id)));
    meetings
}

pub fn destination<'a>(meeting: &'a Meeting, key: &ItemKey, now: i64) -> Option<&'a str> {
    if !eligible(meeting.start, meeting.end, now) {
        return None;
    }
    meeting
        .destinations
        .iter()
        .find(|d| &d.key == key)
        .map(|d| d.url.as_str())
}

fn labeled(service: Service, ordinal: Option<usize>) -> String {
    let label = service.label();
    match ordinal {
        Some(n) => format!("{label} {n}"),
        None => label.into(),
    }
}

fn provider(destination: &Destination) -> String {
    labeled(destination.service, destination.ordinal)
}

pub fn rows(meetings: &[Meeting], query: &Query, now: i64) -> Vec<Hit> {
    let query = query.as_str().to_lowercase();
    meetings
        .iter()
        .filter_map(|m| {
            if m.destinations.is_empty() || !eligible(m.start, m.end, now) {
                return None;
            }
            if !query.is_empty()
                && !m.title.to_lowercase().contains(&query)
                && !m
                    .destinations
                    .iter()
                    .any(|d| d.service.label().to_lowercase().contains(&query))
            {
                return None;
            }
            let when = if m.start <= now {
                "Now".into()
            } else {
                format!("In {} min", m.start.abs_diff(now).div_ceil(60))
            };
            let subtitle = if m.destinations.len() == 1 {
                format!("{when} · {}", provider(&m.destinations[0]))
            } else {
                format!("{when} · {} join options", m.destinations.len())
            };
            let multi = m.destinations.len() > 1;
            let mut actions = m.destinations.iter().map(|d| {
                let title: std::borrow::Cow<'static, str> = if multi {
                    provider(d).into()
                } else {
                    "Join".into()
                };
                Action::new(title, Run::Plugin(Payload(d.key.as_str().into())))
            });
            let mut data = Item::new(m.key.clone(), m.title.clone(), actions.next().unwrap())
                .subtitle(subtitle)
                .icon(Icon::Symbol("calendar"))
                .sensitive("Meeting");
            if m.start
                .checked_sub(now)
                .is_some_and(|delta| (1..=300).contains(&delta))
            {
                data = data.attention(Attention::TimeSensitive);
            }
            for action in actions {
                data = data.action(action);
            }
            Some(Hit {
                item: ItemRef {
                    plugin: ID,
                    key: m.key.clone(),
                },
                data: data.into(),
                stratum: sigil_core::Stratum::Normal,
                score: 0,
            })
        })
        .collect()
}

#[cfg(test)]
mod props;
