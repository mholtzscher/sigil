use crate::{ItemRef, Query, atomic::write_atomic_private};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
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

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Decayed {
    score: f64,
    at_unix_secs: u64,
}

impl Decayed {
    fn value_at(&self, now_unix_secs: u64, half_life_secs: f64) -> f64 {
        if !self.score.is_finite() || self.score <= 0.0 {
            return 0.0;
        }
        let age = now_unix_secs.saturating_sub(self.at_unix_secs) as f64;
        let value = self.score * (-age / half_life_secs).exp2();
        if value.is_finite() { value } else { 0.0 }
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

#[derive(serde::Deserialize)]
struct PersistedV2 {
    version: u32,
    usage: HashMap<ItemRef, Decayed>,
    affinity: HashMap<String, HashMap<ItemRef, Decayed>>,
}

#[derive(serde::Serialize)]
struct PersistedV2Ref<'a> {
    version: u32,
    usage: &'a HashMap<ItemRef, Decayed>,
    affinity: &'a HashMap<String, HashMap<ItemRef, Decayed>>,
}

#[derive(serde::Deserialize)]
struct LegacyEntry {
    count: u64,
    last_used_unix_secs: u64,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum OnDisk {
    V2(PersistedV2),
    V1(HashMap<ItemRef, LegacyEntry>),
}

fn sanitize_v2(
    persisted: PersistedV2,
) -> (
    HashMap<ItemRef, Decayed>,
    HashMap<String, HashMap<ItemRef, Decayed>>,
) {
    let usage = persisted
        .usage
        .into_iter()
        .filter(|(_, decayed)| decayed.score.is_finite() && decayed.score > 0.0)
        .collect();
    let mut affinity: HashMap<String, HashMap<ItemRef, Decayed>> = HashMap::new();
    for (raw_query, inner) in persisted.affinity {
        let Some(query) = normalize_affinity_query(&raw_query) else {
            continue;
        };
        let map = affinity.entry(query).or_default();
        for (item, mut decayed) in inner {
            if !decayed.score.is_finite() || decayed.score <= 0.0 {
                continue;
            }
            decayed.score = decayed.score.min(AFFINITY_SCORE_CAP);
            let keep_existing = map.get(&item).is_some_and(|existing| {
                cmp_decayed(&decayed, existing, AFFINITY_HALF_LIFE_SECS) != Ordering::Greater
            });
            if !keep_existing {
                map.insert(item, decayed);
            }
        }
    }
    affinity.retain(|_, inner| !inner.is_empty());
    (usage, affinity)
}

fn evict_usage(entries: &mut HashMap<ItemRef, Decayed>) {
    if entries.len() <= MAX_USAGE_ENTRIES {
        return;
    }
    let mut ranked: Vec<(&ItemRef, &Decayed)> = entries.iter().collect();
    ranked.select_nth_unstable_by(MAX_USAGE_ENTRIES - 1, |a, b| {
        cmp_decayed(b.1, a.1, GLOBAL_HALF_LIFE_SECS)
            .then_with(|| a.0.plugin.0.cmp(b.0.plugin.0))
            .then_with(|| a.0.key.as_str().cmp(b.0.key.as_str()))
    });
    ranked.truncate(MAX_USAGE_ENTRIES);
    let keep: HashSet<ItemRef> = ranked.into_iter().map(|(item, _)| item.clone()).collect();
    entries.retain(|item, _| keep.contains(item));
}

/// Keep only the top MAX_AFFINITY_ENTRIES (query, item) pairs by decayed
/// value (key tie-break), pruning empty inner maps. No-op without sorting
/// when already within the cap.
fn evict_affinity(affinity: &mut HashMap<String, HashMap<ItemRef, Decayed>>) {
    if affinity.values().map(HashMap::len).sum::<usize>() <= MAX_AFFINITY_ENTRIES {
        return;
    }
    let mut ranked: Vec<(&String, &ItemRef, &Decayed)> = affinity
        .iter()
        .flat_map(|(query, inner)| {
            inner
                .iter()
                .map(move |(item, decayed)| (query, item, decayed))
        })
        .collect();
    ranked.select_nth_unstable_by(MAX_AFFINITY_ENTRIES - 1, |a, b| {
        cmp_decayed(b.2, a.2, AFFINITY_HALF_LIFE_SECS)
            .then_with(|| a.0.cmp(b.0))
            .then_with(|| a.1.plugin.0.cmp(b.1.plugin.0))
            .then_with(|| a.1.key.as_str().cmp(b.1.key.as_str()))
    });
    ranked.truncate(MAX_AFFINITY_ENTRIES);
    let mut keep: HashMap<String, HashSet<ItemRef>> = HashMap::new();
    for (query, item, _) in ranked {
        keep.entry(query.clone()).or_default().insert(item.clone());
    }
    affinity.retain(|query, inner| {
        inner.retain(|item, _| keep.get(query).is_some_and(|items| items.contains(item)));
        !inner.is_empty()
    });
}

/// Persistent usage history owned by the shell.
pub struct Frecency {
    path: PathBuf,
    entries: HashMap<ItemRef, Decayed>,
    affinity: HashMap<String, HashMap<ItemRef, Decayed>>,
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
        self.usage.is_empty()
            && self
                .affinity
                .values()
                .all(std::collections::HashMap::is_empty)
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
        let mut affinities: HashMap<ItemRef, f64> = self
            .affinity
            .get(&normalized)
            .map(|inner| {
                inner
                    .iter()
                    .map(|(item, score)| (item.clone(), *score))
                    .collect()
            })
            .unwrap_or_default();
        let query_chars = normalized.chars().count();
        if query_chars >= PREFIX_CREDIT_MIN_CHARS {
            for (stored_query, inner) in &self.affinity {
                if stored_query.len() > normalized.len() && stored_query.starts_with(&normalized) {
                    let diff = stored_query.chars().count() - query_chars;
                    let factor = (-(diff as f64)).exp2() * 0.5;
                    for (item, score) in inner {
                        let credited = score * factor;
                        let entry = affinities.entry(item.clone()).or_insert(credited);
                        if credited > *entry {
                            *entry = credited;
                        }
                    }
                }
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
        let (mut entries, mut affinity) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<OnDisk>(&bytes).ok())
            .map(|disk| match disk {
                OnDisk::V2(persisted) if persisted.version == 2 => sanitize_v2(persisted),
                OnDisk::V2(_) => (HashMap::new(), HashMap::new()),
                OnDisk::V1(legacy) => (
                    legacy
                        .into_iter()
                        .filter_map(|(item, entry)| {
                            (entry.count > 0).then_some((
                                item,
                                Decayed {
                                    score: entry.count as f64,
                                    at_unix_secs: entry.last_used_unix_secs,
                                },
                            ))
                        })
                        .collect(),
                    HashMap::new(),
                ),
            })
            .unwrap_or_default();
        evict_usage(&mut entries);
        evict_affinity(&mut affinity);
        Self {
            path,
            entries,
            affinity,
            cached: None,
            next: AtomicU64::new(1),
            committed: Default::default(),
        }
    }

    /// Update usage in memory without touching the filesystem.
    pub fn record(&mut self, item: &ItemRef, query: Option<&Query>, now_unix_secs: u64) {
        self.cached = None;
        let entry = self.entries.entry(item.clone()).or_insert(Decayed {
            score: 0.0,
            at_unix_secs: now_unix_secs,
        });
        entry.bump(now_unix_secs, GLOBAL_HALF_LIFE_SECS, f64::INFINITY);

        if let Some(normalized) = query.and_then(|query| normalize_affinity_query(query.as_str())) {
            let inhibition = (-1.5_f64).exp2();
            self.affinity.retain(|stored_query, inner| {
                if stored_query == &normalized || stored_query.starts_with(&normalized) {
                    inner.retain(|other, decayed| {
                        if other == item {
                            return true;
                        }
                        let inhibited =
                            decayed.value_at(now_unix_secs, AFFINITY_HALF_LIFE_SECS) * inhibition;
                        if inhibited <= 0.0 || !inhibited.is_finite() {
                            return false;
                        }
                        decayed.score = inhibited;
                        decayed.at_unix_secs = now_unix_secs;
                        true
                    });
                }
                !inner.is_empty()
            });
            let entry = self
                .affinity
                .entry(normalized)
                .or_default()
                .entry(item.clone())
                .or_insert(Decayed {
                    score: 0.0,
                    at_unix_secs: now_unix_secs,
                });
            entry.bump(now_unix_secs, AFFINITY_HALF_LIFE_SECS, AFFINITY_SCORE_CAP);
        }
        evict_usage(&mut self.entries);
        evict_affinity(&mut self.affinity);
    }

    /// Serialize on the caller's thread. Move the resulting save to a worker for disk I/O.
    pub fn pending_save(&self) -> io::Result<PendingSave> {
        // Load and record keep the live maps within caps, so serialize them
        // in place below: no sorting or cloning on the save path.
        Ok(PendingSave {
            path: self.path.clone(),
            bytes: serde_json::to_vec(&PersistedV2Ref {
                version: 2,
                usage: &self.entries,
                affinity: &self.affinity,
            })?,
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
        let usage = self
            .entries
            .iter()
            .filter_map(|(item, decayed)| {
                let value = decayed.value_at(now_unix_secs, GLOBAL_HALF_LIFE_SECS);
                (value > 0.0).then_some((item.clone(), value))
            })
            .collect();
        let affinity = self
            .affinity
            .iter()
            .filter_map(|(query, inner)| {
                let scores: HashMap<ItemRef, f64> = inner
                    .iter()
                    .filter_map(|(item, decayed)| {
                        let value = decayed.value_at(now_unix_secs, AFFINITY_HALF_LIFE_SECS);
                        (value > 0.0).then_some((item.clone(), value))
                    })
                    .collect();
                (!scores.is_empty()).then_some((query.clone(), scores))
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
