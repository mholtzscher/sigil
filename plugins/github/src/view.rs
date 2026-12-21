use crate::{
    Checks, Error, Pr, Repo, Review, Snapshot,
    sync::{State, Sync},
};
use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use sigil_core::{
    Accessory, Action, Clip, CommandId, CommandRef, Effect, Host, Icon, Item, Outcome, Payload,
    PluginId, Screen, Section, Shortcut, View,
};
use std::{cmp::Reverse, collections::HashMap, sync::Arc, time::Duration};

const VIEW_LIMIT: usize = 200;

fn remaining(sections: &[Section]) -> usize {
    VIEW_LIMIT - sections.iter().map(|s| s.items.len()).sum::<usize>()
}

pub(crate) fn repos(sync: Arc<Sync>, host: Host, query: &str) -> Box<dyn View> {
    let recent = sync.recent();
    Picker::open(sync, host, query, Kind::Repos(recent))
}
pub(crate) fn prs(sync: Arc<Sync>, host: Host, query: &str) -> Box<dyn View> {
    Picker::open(sync, host, query, Kind::Prs)
}

enum Kind {
    Repos(Arc<Vec<String>>),
    Prs,
}
struct Picker {
    sync: Arc<Sync>,
    kind: Kind,
    query: String,
    state: Arc<State>,
    sections: Vec<Section>,
}
impl Picker {
    fn open(sync: Arc<Sync>, host: Host, query: &str, kind: Kind) -> Box<dyn View> {
        sync.refresh(&host, Duration::from_secs(60));
        let mut picker = Self {
            state: sync.state(),
            sync,
            kind,
            query: query.into(),
            sections: vec![],
        };
        picker.rebuild();
        Box::new(picker)
    }

    fn rebuild(&mut self) {
        self.sections.clear();
        let status = match self.state.as_ref() {
            State::NoToken => Some(
                Item::new("token", "Add a GitHub token", settings_action())
                    .icon(Icon::Symbol("key")),
            ),
            // Core requires a primary action. An empty payload has no effect.
            State::Loading => Some(Item::new(
                "loading",
                "Loading from GitHub…",
                Action::new("", Payload("".into())),
            )),
            State::Failed(e) => Some(warning(e, e.to_string())),
            State::Ready { error, .. } => error
                .as_ref()
                .map(|e| warning(e, format!("Couldn't refresh: {e}"))),
        };
        if let Some(item) = status {
            self.sections.push(Section {
                title: None,
                items: vec![item],
            })
        }
        if let State::Ready { snapshot, .. } = self.state.as_ref() {
            let query = self.query.trim();
            match &self.kind {
                Kind::Repos(recent) => repositories(snapshot, recent, query, &mut self.sections),
                Kind::Prs => pull_requests(snapshot, query, &mut self.sections),
            }
        }
    }
}

impl View for Picker {
    fn title(&self) -> &str {
        match self.kind {
            Kind::Repos(_) => "Search Repositories",
            Kind::Prs => "Pull Requests",
        }
    }
    fn initial_query(&self) -> String {
        self.query.clone()
    }
    fn set_query(&mut self, q: &str) {
        if self.query == q {
            return;
        }
        self.query = q.into();
        self.rebuild()
    }
    fn poll(&mut self) -> bool {
        let state = self.sync.state();
        let mut changed = !Arc::ptr_eq(&state, &self.state);
        if let Kind::Repos(recent) = &mut self.kind {
            let latest = self.sync.recent();
            if !Arc::ptr_eq(recent, &latest) {
                *recent = latest;
                changed = true;
            }
        }
        if changed {
            self.state = state;
            self.rebuild();
        }
        changed
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: &self.sections,
        }
    }
    fn perform(&mut self, p: Payload, host: &Host) -> Outcome {
        if p.0.as_ref() == "retry" {
            self.sync.refresh(host, Duration::ZERO);
        } else if let Some(name) = p.0.strip_prefix("open:")
            && let State::Ready { snapshot, .. } = self.state.as_ref()
            && let Some(repo) = snapshot.repos.iter().find(|r| r.name_with_owner == name)
        {
            self.sync.record_open(host, name);
            return Outcome::Done(vec![Effect::OpenUrl(repo.url.clone())]);
        }
        Outcome::Done(vec![])
    }
}

fn settings_action() -> Action {
    Action::new(
        "Open Settings",
        Effect::OpenCommand(CommandRef {
            plugin: PluginId("sigil"),
            command: CommandId("settings"),
        }),
    )
}

fn warning(error: &Error, title: String) -> Item {
    let item = Item::new(
        "error",
        title,
        Action::new("Retry", Payload("retry".into())),
    )
    .icon(Icon::Symbol("warning"));
    if matches!(error, Error::OrgUnavailable(_)) {
        item.action(settings_action())
    } else {
        item
    }
}

fn scorer(query: &str) -> impl FnMut(&str) -> Option<u32> {
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut matcher = Matcher::default();
    let mut buf = Vec::new();
    move |text| pattern.score(Utf32Str::new(text, &mut buf), &mut matcher)
}

fn section(sections: &mut Vec<Section>, title: &str, items: Vec<Item>) {
    if !items.is_empty() {
        sections.push(Section {
            title: Some(title.into()),
            items,
        })
    }
}

fn repositories(snapshot: &Snapshot, recent: &[String], query: &str, sections: &mut Vec<Section>) {
    let limit = remaining(sections);
    let ranks: HashMap<_, _> = recent
        .iter()
        .enumerate()
        .map(|(i, name)| (name, i))
        .collect();
    let rank = |repo: &Repo| {
        ranks
            .get(&repo.name_with_owner)
            .copied()
            .unwrap_or(usize::MAX)
    };
    if query.is_empty() {
        let mut opened: Vec<_> = snapshot
            .repos
            .iter()
            .filter(|r| rank(r) != usize::MAX)
            .collect();
        opened.sort_by_key(|r| rank(r));
        section(
            sections,
            "Recent",
            opened.into_iter().take(limit).map(repo_item).collect(),
        );
        let left = remaining(sections);
        section(
            sections,
            "Repositories",
            snapshot
                .repos
                .iter()
                .filter(|r| rank(r) == usize::MAX)
                .take(left)
                .map(repo_item)
                .collect(),
        );
    } else {
        let mut score = scorer(query);
        let mut hits: Vec<_> = snapshot
            .repos
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some(((Reverse(score(&r.name_with_owner)?), rank(r), i), r)))
            .collect();
        if hits.len() > limit {
            hits.select_nth_unstable_by_key(limit, |&(key, _)| key);
            hits.truncate(limit);
        }
        hits.sort_unstable_by_key(|&(key, _)| key);
        section(
            sections,
            "Results",
            hits.into_iter().map(|(_, r)| repo_item(r)).collect(),
        );
    }
}

fn pull_requests(snapshot: &Snapshot, query: &str, sections: &mut Vec<Section>) {
    let mut score = scorer(query);
    let prs = &snapshot.prs;
    for (title, group) in [
        ("Review Requested", &prs.review_requested),
        ("Created by Me", &prs.mine),
        ("Assigned to Me", &prs.assigned),
    ] {
        let left = remaining(sections);
        if left == 0 {
            break;
        }
        let items = if query.is_empty() {
            group.iter().take(left).map(pr_item).collect()
        } else {
            let mut hits: Vec<_> = group
                .iter()
                .filter_map(|pr| {
                    let best = score(&format!("#{}", pr.number))
                        .max(score(&pr.title))
                        .max(score(&pr.repo))
                        .max(score(&pr.branch))?;
                    Some((Reverse(best), pr))
                })
                .collect();
            hits.sort_by_key(|&(rank, _)| rank);
            hits.into_iter()
                .take(left)
                .map(|(_, pr)| pr_item(pr))
                .collect()
        };
        section(sections, title, items);
    }
}

fn copy_url(url: &str) -> Action {
    Action::new("Copy URL", Effect::Copy(Clip::text(url))).shortcut(Shortcut("cmd+shift+c"))
}

fn repo_item(r: &Repo) -> Item {
    let name = &r.name_with_owner;
    let url = &r.url;
    let mut item = Item::new(
        name.as_str(),
        name,
        Action::new("Open in Browser", Payload(format!("open:{name}").into())),
    )
    .icon(Icon::Symbol("repo"))
    .action(copy_url(url))
    .action(Action::new(
        "Copy Clone Command",
        Effect::Copy(Clip::text(format!(
            "git clone https://github.com/{name}.git"
        ))),
    ));
    for (title, path) in [
        ("Open Pull Requests", "pulls"),
        ("Open Issues", "issues"),
        ("Open Actions", "actions"),
    ] {
        item = item.action(Action::new(title, Effect::OpenUrl(format!("{url}/{path}"))));
    }
    item.subtitle = r.description.clone();
    if r.private {
        item = item.accessory(Accessory::Tag("Private".into()))
    }
    if r.fork {
        item = item.accessory(Accessory::Tag("Fork".into()))
    }
    item
}

fn pr_item(p: &Pr) -> Item {
    let mut item = Item::new(
        format!("{}#{}", p.repo, p.number),
        format!("#{} {}", p.number, p.title),
        Action::new("Open in Browser", Effect::OpenUrl(p.url.clone())),
    )
    .icon(Icon::Symbol("pull-request"))
    .subtitle(format!("{} · {}", p.repo, p.branch))
    .action(copy_url(&p.url))
    .action(Action::new(
        "Copy Branch",
        Effect::Copy(Clip::text(&p.branch)),
    ))
    .action(Action::new(
        "Copy Checkout Command",
        Effect::Copy(Clip::text(format!(
            "gh pr checkout {} -R {}",
            p.number, p.repo
        ))),
    ));
    let checks = match p.checks {
        Checks::Passing => "✓",
        Checks::Failing => "✗",
        Checks::Pending => "●",
        Checks::None => "",
    };
    let review = match p.review {
        Review::Approved => "Approved",
        Review::ChangesRequested => "Changes requested",
        Review::Required => "Review required",
        Review::None => "",
    };
    for tag in [checks, review, if p.draft { "Draft" } else { "" }] {
        if !tag.is_empty() {
            item = item.accessory(Accessory::Tag(tag.into()))
        }
    }
    item
}

#[cfg(test)]
#[path = "view_props.rs"]
mod props;
