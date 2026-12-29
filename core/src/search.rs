use crate::{
    typo::{MAX_TYPO_RESULTS, TYPO_OSA1_MIN_CHARS, is_typo_osa1, is_typo_swap},
    *,
};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{collections::HashMap, collections::HashSet, sync::Arc};

const TYPO_SWAP_BASE_PER_CHAR: i64 = 12;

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

/// Non-compensable ranking tier for root search results, ordered lowest to highest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stratum {
    Typo,
    Normal,
    Latched,
    Suggested,
}

/// Scored result retaining the item from its source snapshot.
#[derive(Clone, Debug)]
pub struct Hit {
    pub item: ItemRef,
    pub data: Arc<Item>,
    pub stratum: Stratum,
    pub score: i64,
}

fn frecency_boost(usage: f64) -> i64 {
    if usage <= 0.001 {
        0
    } else {
        (12.0 * (1.0 + usage).log2()).round().clamp(0.0, 48.0) as i64
    }
}

fn affinity_boost(effective: f64) -> i64 {
    if effective <= 0.01 {
        0
    } else {
        (36.0 * (1.0 + effective).log2()).round().clamp(0.0, 60.0) as i64
    }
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
    let empty = q.is_empty();
    let affinities = if empty {
        HashMap::new()
    } else {
        frecency.query_affinities(q)
    };
    // Lowercase the query once for the typo helpers, which lowercase titles per candidate.
    let q_chars: Vec<char> = q.as_str().to_lowercase().chars().collect();
    let single_term = !q_chars.is_empty() && !q_chars.iter().any(|ch| ch.is_whitespace());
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
    let mut hits: Vec<(Hit, f64)> = vec![];
    let mut osa_candidates: Vec<(ItemRef, Arc<Item>, f64)> = vec![];
    for (plugin, data, suggested) in candidates {
        let item = ItemRef {
            plugin,
            key: data.key.clone(),
        };
        if !seen.insert(item.clone()) {
            continue;
        }
        let sensitive = data.sensitive.is_some();
        let (usage, affinity) = if sensitive {
            (0.0, 0.0)
        } else {
            (
                frecency.usage(&item),
                affinities.get(&item).copied().unwrap_or_default(),
            )
        };
        if empty {
            hits.push((
                Hit {
                    item,
                    data,
                    stratum: Stratum::Normal,
                    score: (usage * 1000.0).round() as i64,
                },
                usage,
            ));
            continue;
        }
        let title = score(&data.title);
        let keyword = data
            .keywords
            .iter()
            .filter_map(|s| score(s))
            .max()
            .map(|n| n / 2);
        let matched = title.max(keyword);
        if suggested {
            hits.push((
                Hit {
                    item,
                    data,
                    stratum: Stratum::Suggested,
                    score: matched
                        .unwrap_or_default()
                        .saturating_add(frecency_boost(usage)),
                },
                usage,
            ));
        } else if let Some(lexical) = matched {
            let stratum = if affinity >= AFFINITY_LATCH_THRESHOLD {
                Stratum::Latched
            } else {
                Stratum::Normal
            };
            hits.push((
                Hit {
                    item,
                    data,
                    stratum,
                    score: lexical
                        .saturating_add(frecency_boost(usage))
                        .saturating_add(affinity_boost(affinity)),
                },
                usage,
            ));
        } else if single_term && is_typo_swap(&q_chars, &data.title) {
            hits.push((
                Hit {
                    item,
                    data,
                    stratum: Stratum::Normal,
                    score: (TYPO_SWAP_BASE_PER_CHAR * q_chars.len() as i64)
                        .saturating_add(frecency_boost(usage))
                        .saturating_add(affinity_boost(affinity)),
                },
                usage,
            ));
        } else if single_term && q_chars.len() >= TYPO_OSA1_MIN_CHARS {
            osa_candidates.push((item, data, usage));
        }
    }

    if empty {
        hits.sort_by(|(a, usage_a), (b, usage_b)| {
            usage_b
                .total_cmp(usage_a)
                .then_with(|| a.data.title.cmp(&b.data.title))
                .then_with(|| a.item.plugin.0.cmp(b.item.plugin.0))
                .then_with(|| a.item.key.as_str().cmp(b.item.key.as_str()))
        });
        return hits.into_iter().take(limit).map(|(hit, _)| hit).collect();
    }

    // Typo hits share the non-empty ordering: their stratum is constant, so
    // stratum-first sorting reduces to score/title ordering for them.
    let typo_only = hits.is_empty();
    if typo_only {
        hits.extend(
            osa_candidates
                .into_iter()
                .filter(|(_, data, _)| is_typo_osa1(&q_chars, &data.title))
                .map(|(item, data, usage)| {
                    (
                        Hit {
                            item,
                            data,
                            stratum: Stratum::Typo,
                            score: frecency_boost(usage),
                        },
                        usage,
                    )
                }),
        );
    }
    hits.sort_by(|(a, _), (b, _)| {
        b.stratum
            .cmp(&a.stratum)
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| {
                a.data
                    .title
                    .chars()
                    .count()
                    .cmp(&b.data.title.chars().count())
            })
            .then_with(|| a.data.title.cmp(&b.data.title))
            .then_with(|| a.item.plugin.0.cmp(b.item.plugin.0))
            .then_with(|| a.item.key.as_str().cmp(b.item.key.as_str()))
    });
    let cap = if typo_only {
        limit.min(MAX_TYPO_RESULTS)
    } else {
        limit
    };
    hits.into_iter().take(cap).map(|(hit, _)| hit).collect()
}
