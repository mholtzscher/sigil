use crate::{ItemRef, Query, atomic::write_atomic_private};
use std::{
    cmp::Ordering,
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
    sync::{Arc, Mutex},
};

pub const GLOBAL_HALF_LIFE_SECS: f64 = 864_000.0;
pub const AFFINITY_HALF_LIFE_SECS: f64 = 2_592_000.0;
pub const AFFINITY_SCORE_CAP: f64 = 8.0;
pub const AFFINITY_LATCH_THRESHOLD: f64 = 1.85;
pub const AFFINITY_MIN_CHARS: usize = 2;
pub const AFFINITY_MAX_CHARS: usize = 32;
pub const PREFIX_CREDIT_MIN_CHARS: usize = 3;
pub const MAX_USAGE_ENTRIES: usize = 1_024;
pub const MAX_AFFINITY_ENTRIES: usize = 2_048;

#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Decayed {
    score: f64,
    at_unix_secs: u64,
}

impl Decayed {
    fn valid(&self) -> bool {
        self.score.is_finite() && self.score > 0.0
    }

    fn value_at(&self, now_unix_secs: u64, half_life_secs: f64) -> f64 {
        let age = now_unix_secs.saturating_sub(self.at_unix_secs) as f64;
        self.score * (-age / half_life_secs).exp2()
    }

    fn bump(&mut self, now_unix_secs: u64, half_life_secs: f64, cap: f64) {
        let current = self.value_at(now_unix_secs, half_life_secs);
        self.score = (current + 1.0).min(cap);
        self.at_unix_secs = now_unix_secs;
    }
}

fn cmp_decayed(a: &Decayed, b: &Decayed, half_life_secs: f64) -> Ordering {
    let delta = (a.at_unix_secs as i128 - b.at_unix_secs as i128) as f64 / half_life_secs
        + a.score.log2()
        - b.score.log2();
    delta
        .total_cmp(&0.0)
        .then_with(|| a.at_unix_secs.cmp(&b.at_unix_secs))
        .then_with(|| a.score.total_cmp(&b.score))
}

fn normalize_affinity_query(raw: &str) -> Option<String> {
    let normalized = raw.trim().to_lowercase();
    let chars = normalized.chars().count();
    (AFFINITY_MIN_CHARS..=AFFINITY_MAX_CHARS)
        .contains(&chars)
        .then_some(normalized)
}

type Entries = HashMap<ItemRef, Decayed>;

/// The bounded live history is also the v2 file format.
#[derive(serde::Serialize, serde::Deserialize)]
struct History {
    version: u32,
    usage: Entries,
    affinity: HashMap<String, Entries>,
}

#[derive(serde::Deserialize)]
struct LegacyEntry {
    count: u64,
    last_used_unix_secs: u64,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum OnDisk {
    V2(History),
    V1(HashMap<ItemRef, LegacyEntry>),
}

impl History {
    fn load(bytes: &[u8]) -> Self {
        let mut history = Self {
            version: 2,
            usage: HashMap::new(),
            affinity: HashMap::new(),
        };
        match serde_json::from_slice(bytes) {
            Ok(OnDisk::V2(saved)) if saved.version == 2 => {
                history.usage = saved.usage;
                for (raw, items) in saved.affinity {
                    let Some(query) = normalize_affinity_query(&raw) else {
                        continue;
                    };
                    let scores = history.affinity.entry(query).or_default();
                    for (item, mut score) in items {
                        if !score.valid() {
                            continue;
                        }
                        score.score = score.score.min(AFFINITY_SCORE_CAP);
                        // Case variants may collapse onto the same (query, item).
                        let best = scores.entry(item).or_insert(score);
                        if cmp_decayed(&score, best, AFFINITY_HALF_LIFE_SECS).is_gt() {
                            *best = score;
                        }
                    }
                }
                history.affinity.retain(|_, items| !items.is_empty());
            }
            Ok(OnDisk::V1(legacy)) => {
                for (item, entry) in legacy {
                    history.usage.insert(
                        item,
                        Decayed {
                            score: entry.count as f64,
                            at_unix_secs: entry.last_used_unix_secs,
                        },
                    );
                }
            }
            _ => return history,
        }
        history.usage.retain(|_, score| score.valid());
        history.trim();
        history
    }

    fn trim(&mut self) {
        if self.usage.len() > MAX_USAGE_ENTRIES {
            let rows = self.usage.iter().map(|(item, score)| ("", item, score));
            for (_, item) in excess(rows, MAX_USAGE_ENTRIES, GLOBAL_HALF_LIFE_SECS) {
                self.usage.remove(&item);
            }
        }
        if self.affinity.values().map(Entries::len).sum::<usize>() > MAX_AFFINITY_ENTRIES {
            let rows = self.affinity.iter().flat_map(|(q, items)| {
                items
                    .iter()
                    .map(move |(item, score)| (q.as_str(), item, score))
            });
            for (q, item) in excess(rows, MAX_AFFINITY_ENTRIES, AFFINITY_HALF_LIFE_SECS) {
                if let Some(items) = self.affinity.get_mut(&q) {
                    items.remove(&item);
                }
            }
            self.affinity.retain(|_, items| !items.is_empty());
        }
    }
}

// Called only over capacity. A normal activation evicts just one entry.
fn excess<'a>(
    rows: impl Iterator<Item = (&'a str, &'a ItemRef, &'a Decayed)>,
    limit: usize,
    half_life: f64,
) -> Vec<(String, ItemRef)> {
    let mut ranked: Vec<_> = rows.collect();
    ranked.select_nth_unstable_by(limit, |&(qa, a, x), &(qb, b, y)| {
        cmp_decayed(y, x, half_life)
            .then_with(|| (qa, a.plugin.0, a.key.as_str()).cmp(&(qb, b.plugin.0, b.key.as_str())))
    });
    ranked[limit..]
        .iter()
        .map(|&(q, item, _)| (q.to_owned(), item.clone()))
        .collect()
}

/// Persistent usage history owned by the shell.
pub struct Frecency {
    path: PathBuf,
    history: History,
    cached: Option<(u64, Arc<FrecencySnapshot>)>,
    next: AtomicU64,
    committed: Arc<Mutex<u64>>,
}

/// Decayed global usage and query affinity scores evaluated at a fixed instant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrecencySnapshot {
    usage: HashMap<ItemRef, f64>,
    affinity: HashMap<String, HashMap<ItemRef, f64>>,
}

impl FrecencySnapshot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_usage(entries: impl IntoIterator<Item = (ItemRef, f64)>) -> Self {
        Self {
            usage: entries
                .into_iter()
                .filter(|(_, score)| score.is_finite() && *score > 0.0)
                .collect(),
            affinity: HashMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.usage.is_empty() && self.affinity.is_empty()
    }

    pub fn usage_len(&self) -> usize {
        self.usage.len()
    }

    pub fn usage(&self, item: &ItemRef) -> f64 {
        self.usage.get(item).copied().unwrap_or_default()
    }

    pub fn contains_usage(&self, item: &ItemRef) -> bool {
        self.usage.contains_key(item)
    }

    pub fn query_affinities(&self, query: &Query) -> HashMap<ItemRef, f64> {
        let Some(normalized) = normalize_affinity_query(query.as_str()) else {
            return HashMap::new();
        };
        let mut affinities = self.affinity.get(&normalized).cloned().unwrap_or_default();
        if normalized.chars().count() < PREFIX_CREDIT_MIN_CHARS {
            return affinities;
        }
        for (stored, scores) in &self.affinity {
            let Some(extra) = stored.strip_prefix(&normalized) else {
                continue;
            };
            if extra.is_empty() {
                continue;
            }
            let factor = (-(extra.chars().count() as f64)).exp2() * 0.5;
            for (item, score) in scores {
                let best = affinities.entry(item.clone()).or_default();
                *best = best.max(score * factor);
            }
        }
        affinities
    }

    pub fn affinity(&self, query: &Query, item: &ItemRef) -> f64 {
        self.query_affinities(query)
            .get(item)
            .copied()
            .unwrap_or_default()
    }

    pub fn is_latched(&self, query: &Query, item: &ItemRef) -> bool {
        self.affinity(query, item) >= AFFINITY_LATCH_THRESHOLD
    }
}

impl FromIterator<(ItemRef, f64)> for FrecencySnapshot {
    fn from_iter<T: IntoIterator<Item = (ItemRef, f64)>>(entries: T) -> Self {
        Self::from_usage(entries)
    }
}

impl<const N: usize> From<[(ItemRef, f64); N]> for FrecencySnapshot {
    fn from(entries: [(ItemRef, f64); N]) -> Self {
        Self::from_usage(entries)
    }
}

impl Frecency {
    /// Treat inaccessible or malformed history as a fresh start.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let history = History::load(&fs::read(&path).unwrap_or_default());
        Self {
            path,
            history,
            cached: None,
            next: AtomicU64::new(1),
            committed: Default::default(),
        }
    }

    /// Update usage in memory without touching the filesystem.
    pub fn record(&mut self, item: &ItemRef, query: Option<&Query>, now_unix_secs: u64) {
        self.cached = None;
        self.history.usage.entry(item.clone()).or_default().bump(
            now_unix_secs,
            GLOBAL_HALF_LIFE_SECS,
            f64::INFINITY,
        );

        if let Some(query) = query.and_then(|q| normalize_affinity_query(q.as_str())) {
            let affinity = &mut self.history.affinity;
            affinity.retain(|stored, items| {
                if stored.starts_with(&query) {
                    items.retain(|other, score| {
                        if other == item {
                            return true;
                        }
                        score.score = score.value_at(now_unix_secs, AFFINITY_HALF_LIFE_SECS)
                            * (-1.5_f64).exp2();
                        score.at_unix_secs = now_unix_secs;
                        score.valid()
                    });
                }
                !items.is_empty()
            });
            affinity
                .entry(query)
                .or_default()
                .entry(item.clone())
                .or_default()
                .bump(now_unix_secs, AFFINITY_HALF_LIFE_SECS, AFFINITY_SCORE_CAP);
        }
        self.history.trim();
    }

    /// Serialize on the caller's thread. Move the resulting save to a worker for disk I/O.
    pub fn pending_save(&self) -> io::Result<PendingSave> {
        Ok(PendingSave {
            path: self.path.clone(),
            bytes: serde_json::to_vec(&self.history)?,
            sequence: self.next.fetch_add(1, AtomicOrdering::Relaxed),
            committed: self.committed.clone(),
        })
    }

    /// Share scores evaluated on first request until the next record or minute change.
    pub fn snapshot_shared(&mut self, now_unix_secs: u64) -> Arc<FrecencySnapshot> {
        let bucket = now_unix_secs / 60;
        if let Some((minute, scores)) = &self.cached
            && *minute == bucket
        {
            return Arc::clone(scores);
        }
        let scores = Arc::new(self.snapshot(now_unix_secs));
        self.cached = Some((bucket, Arc::clone(&scores)));
        scores
    }

    /// Evaluate decayed usage and affinity at an instant, omitting non-positive scores.
    pub fn snapshot(&self, now_unix_secs: u64) -> FrecencySnapshot {
        let scores = |items: &Entries, half_life| -> HashMap<_, _> {
            items
                .iter()
                .filter_map(|(item, score)| {
                    let value = score.value_at(now_unix_secs, half_life);
                    (value > 0.0).then(|| (item.clone(), value))
                })
                .collect()
        };
        let usage = scores(&self.history.usage, GLOBAL_HALF_LIFE_SECS);
        let affinity = self
            .history
            .affinity
            .iter()
            .filter_map(|(query, items)| {
                let values = scores(items, AFFINITY_HALF_LIFE_SECS);
                (!values.is_empty()).then(|| (query.clone(), values))
            })
            .collect();
        FrecencySnapshot { usage, affinity }
    }
}

/// Owned history snapshot. Later saves from the same owner take precedence regardless of worker completion order.
#[derive(Clone)]
pub struct PendingSave {
    path: PathBuf,
    bytes: Vec<u8>,
    sequence: u64,
    committed: Arc<Mutex<u64>>,
}
impl PendingSave {
    /// Replace history only after syncing a sibling temporary file.
    pub fn write(self) -> io::Result<()> {
        let mut committed = self.committed.lock().unwrap_or_else(|e| e.into_inner());
        if self.sequence <= *committed {
            return Ok(());
        }
        write_atomic_private(&self.path, &self.bytes)?;
        *committed = self.sequence;
        Ok(())
    }
}
