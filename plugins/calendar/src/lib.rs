use linkify::{LinkFinder, LinkKind};
use sigil_core::{Action, Hit, Icon, Item, ItemKey, ItemRef, Payload, PluginId, Query, Run};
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
#[derive(Clone)]
pub struct Meeting {
    pub key: ItemKey,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub service: Service,
    pub ordinal: Option<usize>,
    id: String,
    url: url::Url,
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
    let keys: HashMap<_, _> = previous
        .iter()
        .map(|m| ((m.id.as_str(), m.start, &m.url), &m.key))
        .collect();
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]);
    let mut groups: HashMap<_, Vec<Meeting>> = HashMap::new();
    for e in events {
        if e.id.trim().is_empty()
            || e.cancelled
            || e.declined
            || e.all_day
            || !eligible(e.start, e.end, now)
        {
            continue;
        }
        let group = groups.entry((e.id.clone(), e.start)).or_default();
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
                if group.iter().any(|m| m.url == url) {
                    continue;
                }
                let (title, end) = match group.first() {
                    Some(first) => (first.title.clone(), first.end),
                    None => (safe_title(&e.title).into(), e.end),
                };
                let key = keys
                    .get(&(e.id.as_str(), e.start, &url))
                    .map_or_else(fresh_key, |k| (*k).clone());
                group.push(Meeting {
                    key,
                    title,
                    start: e.start,
                    end,
                    service,
                    ordinal: None,
                    id: e.id.clone(),
                    url,
                });
            }
        }
    }
    let mut meetings = Vec::new();
    for mut group in groups.into_values() {
        let mut positions = HashMap::<Service, (usize, usize)>::new();
        for i in 0..group.len() {
            let (first, count) = positions.entry(group[i].service).or_insert((i, 0));
            *count += 1;
            if *count > 1 {
                group[*first].ordinal = Some(1);
                group[i].ordinal = Some(*count);
            }
        }
        meetings.extend(group);
    }
    meetings.sort_by(|a, b| (a.start, &a.title, &a.id).cmp(&(b.start, &b.title, &b.id)));
    meetings
}

pub fn destination(meeting: &Meeting, now: i64) -> Option<&str> {
    eligible(meeting.start, meeting.end, now).then_some(meeting.url.as_str())
}

pub fn rows(meetings: &[Meeting], query: &Query, now: i64) -> Vec<Hit> {
    let query = query.as_str().to_lowercase();
    meetings
        .iter()
        .filter_map(|m| {
            destination(m, now)?;
            let label = m.service.label();
            if !query.is_empty()
                && !label.to_lowercase().contains(&query)
                && !m.title.to_lowercase().contains(&query)
            {
                return None;
            }
            let when = if m.start <= now {
                "Now".into()
            } else {
                format!("In {} min", m.start.abs_diff(now).div_ceil(60))
            };
            let provider = match m.ordinal {
                Some(n) => format!("{label} {n}"),
                None => label.into(),
            };
            let action = Action::new("Join", Run::Plugin(Payload(m.key.as_str().into())));
            let data = Item::new(m.key.clone(), m.title.clone(), action)
                .subtitle(format!("{when} · {provider}"))
                .icon(Icon::Symbol("link"))
                .sensitive("Meeting");
            Some(Hit {
                item: ItemRef {
                    plugin: ID,
                    key: m.key.clone(),
                },
                data: data.into(),
                score: 0,
            })
        })
        .collect()
}

#[cfg(test)]
mod props;
