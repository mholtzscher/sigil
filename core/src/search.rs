use crate::*;
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{collections::HashSet, sync::Arc};
/// Trimmed search input.
#[derive(Clone, Debug)]
pub struct Query(String);
impl Query {
    pub fn new(s: &str) -> Self {
        Self(s.trim().into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Require both a leading keyword and an argument.
    pub fn split_keyword(&self) -> Option<(&str, &str)> {
        self.0
            .split_once(char::is_whitespace)
            .map(|(k, s)| (k, s.trim_start()))
    }
}
/// Scored result retaining the item from its source snapshot.
#[derive(Clone, Debug)]
pub struct Hit {
    pub item: ItemRef,
    pub data: Arc<Item>,
    pub score: i64,
}
/// Rank unique items. Suggestions override catalog entries with the same identity.
pub fn search(
    snapshot: &CatalogSnapshot,
    suggestions: Vec<(PluginId, Vec<Item>)>,
    q: &Query,
    frecency: &FrecencySnapshot,
    limit: usize,
) -> Vec<Hit> {
    rank(snapshot.items(|_| true), suggestions, q, frecency, limit)
}

pub(crate) fn rank(
    items: impl Iterator<Item = (PluginId, Arc<Item>)>,
    suggestions: Vec<(PluginId, Vec<Item>)>,
    q: &Query,
    frecency: &FrecencySnapshot,
    limit: usize,
) -> Vec<Hit> {
    if limit == 0 {
        return vec![];
    }
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut buf = vec![];
    let pattern = Pattern::new(
        q.as_str(),
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut score = |s: &str| {
        pattern
            .score(Utf32Str::new(s, &mut buf), &mut matcher)
            .map(i64::from)
    };
    let candidates = suggestions
        .into_iter()
        .flat_map(|(id, items)| items.into_iter().map(move |i| (id, Arc::new(i), true)))
        .chain(items.map(|(id, i)| (id, i, false)));
    let mut seen = HashSet::new();
    let mut hits = vec![];
    for (plugin, data, suggested) in candidates {
        let item = ItemRef {
            plugin,
            key: data.key.clone(),
        };
        let usage = frecency.get(&item).copied().unwrap_or_default();
        let points = if q.is_empty() {
            if usage <= 0. && !item.key.as_str().starts_with(COMMAND_PREFIX) {
                continue;
            }
            (usage * 1000.).round() as i64
        } else {
            let title = score(&data.title);
            let keyword = data
                .keywords
                .iter()
                .filter_map(|s| score(s))
                .max()
                .map(|n| n / 2);
            let matched = title.max(keyword);
            if matched.is_none() && !suggested {
                continue;
            }
            matched
                .unwrap_or_default()
                .saturating_add((usage * 10.).round() as i64)
        };
        if !seen.insert(item.clone()) {
            continue;
        }
        hits.push((
            Hit {
                item,
                data,
                score: points,
            },
            suggested,
            usage,
        ));
    }
    hits.sort_by(|(a, sa, ua), (b, sb, ub)| {
        let order = if q.is_empty() {
            ub.total_cmp(ua)
        } else {
            b.score
                .cmp(&a.score)
                .then_with(|| sb.cmp(sa))
                .then_with(|| {
                    a.data
                        .title
                        .chars()
                        .count()
                        .cmp(&b.data.title.chars().count())
                })
        };
        order
            .then_with(|| a.data.title.cmp(&b.data.title))
            .then_with(|| a.item.plugin.0.cmp(b.item.plugin.0))
            .then_with(|| a.item.key.as_str().cmp(b.item.key.as_str()))
    });
    hits.into_iter().take(limit).map(|(h, _, _)| h).collect()
}
