//! Local dislikes and negative recommendation signal.
//!
//! Disliked tracks are stored locally (`dislikes.json` in app data). For every
//! disliked track we remember SoundCloud's related-tracks list; candidates that
//! appear in those lists are down-ranked in radio/recommendations (more so for
//! closer matches and for candidates matching several disliked tracks).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::model::Track;

/// Weight multiplier for a candidate with penalty 1.0 (top related track of a
/// disliked seed). Higher penalties stack multiplicatively.
pub const PENALTY_BASE: f64 = 0.22;
const MAX_PENALTY: f64 = 4.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DislikeStore {
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Disliked track id -> related track ids, most similar first.
    #[serde(default)]
    pub related: BTreeMap<u64, Vec<u64>>,
}

impl DislikeStore {
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        let mut store: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        let mut seen = HashSet::new();
        store.ids.retain(|id| *id != 0 && seen.insert(*id));
        let disliked: HashSet<u64> = store.ids.iter().copied().collect();
        store.related.retain(|id, _| disliked.contains(id));
        store
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        crate::paths::atomic_write(path, &bytes)
    }

    pub fn contains(&self, id: u64) -> bool {
        self.ids.contains(&id)
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn add(&mut self, id: u64) {
        if id != 0 && !self.contains(id) {
            self.ids.push(id);
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.ids.retain(|x| *x != id);
        self.related.remove(&id);
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.related.clear();
    }

    pub fn set_related(&mut self, id: u64, related: Vec<u64>) {
        if !self.contains(id) {
            return;
        }
        let mut seen = HashSet::new();
        let clean: Vec<u64> = related
            .into_iter()
            .filter(|x| *x != id && *x != 0 && seen.insert(*x))
            .collect();
        self.related.insert(id, clean);
    }

    /// Disliked ids that do not have a related-tracks snapshot yet.
    pub fn missing_related(&self) -> Vec<u64> {
        self.ids
            .iter()
            .copied()
            .filter(|id| !self.related.contains_key(id))
            .collect()
    }

    /// Accumulated similarity penalty per candidate track id.
    pub fn penalty_map(&self) -> HashMap<u64, f64> {
        let disliked: HashSet<u64> = self.ids.iter().copied().collect();
        let mut map: HashMap<u64, f64> = HashMap::new();
        for seed in &self.ids {
            let Some(list) = self.related.get(seed) else {
                continue;
            };
            for (pos, id) in list.iter().enumerate() {
                if *id == *seed || disliked.contains(id) {
                    continue;
                }
                let weight = 1.0 / (1.0 + 0.08 * pos as f64);
                *map.entry(*id).or_insert(0.0) += weight;
            }
        }
        map
    }
}

pub fn factor_for_penalty(penalty: f64) -> f64 {
    PENALTY_BASE.powf(penalty.clamp(0.0, MAX_PENALTY))
}

/// Hard-filter disliked (and `exclude`) tracks and order the rest by a weighted
/// random key: earlier related matches are slightly favored, candidates similar
/// to disliked tracks are strongly down-weighted.
pub fn rank_related(
    tracks: Vec<Track>,
    dislikes: &DislikeStore,
    exclude: Option<u64>,
) -> Vec<Track> {
    let penalties = dislikes.penalty_map();
    let mut seed_bytes = [0u8; 8];
    let _ = getrandom::fill(&mut seed_bytes);
    let mut state = u64::from_le_bytes(seed_bytes) | 1;
    let mut rand = || next_unit(&mut state);
    rank_related_with(tracks, dislikes, exclude, &penalties, &mut rand)
}

fn rank_related_with(
    tracks: Vec<Track>,
    dislikes: &DislikeStore,
    exclude: Option<u64>,
    penalties: &HashMap<u64, f64>,
    rand: &mut dyn FnMut() -> f64,
) -> Vec<Track> {
    let mut scored: Vec<(Track, f64)> = Vec::new();
    for (pos, track) in tracks.into_iter().enumerate() {
        if Some(track.id) == exclude || dislikes.contains(track.id) {
            continue;
        }
        let base = 1.0 / (1.0 + 0.05 * pos as f64);
        let penalty = penalties.get(&track.id).copied().unwrap_or(0.0);
        let weight = (base * factor_for_penalty(penalty)).max(1e-6);
        // Efraimidis-Spirakis weighted sampling: key = ln(u) / w, larger first.
        let u = rand().clamp(1e-12, 1.0 - 1e-12);
        let key = u.ln() / weight;
        scored.push((track, key));
    }
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().map(|(t, _)| t).collect()
}

fn next_unit(state: &mut u64) -> f64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    let v = x.wrapping_mul(0x2545F4914F6CDD1D);
    ((v >> 11) as f64) / ((1u64 << 53) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u64) -> Track {
        Track {
            id,
            title: format!("track {id}"),
            ..Default::default()
        }
    }

    #[test]
    fn store_roundtrip_and_pruning() {
        let dir = std::env::temp_dir().join(format!("sc-dislikes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dislikes.json");

        let mut store = DislikeStore::default();
        store.add(7);
        store.add(8);
        store.add(7);
        store.set_related(7, vec![10, 11, 10, 7]);
        store.set_related(9, vec![1]); // not disliked -> ignored
        store.save(&path).unwrap();

        let loaded = DislikeStore::load(&path);
        assert_eq!(loaded.ids, vec![7, 8]);
        assert_eq!(loaded.related.get(&7), Some(&vec![10, 11]));

        let raw = std::fs::read_to_string(&path).unwrap();
        let mut edited = raw.replace("\"ids\": [\n    7,\n    8\n  ]", "\"ids\": [\n    8\n  ]");
        if edited == raw {
            // Pretty JSON formatting may differ; build the pruned file explicitly.
            edited = "{\"ids\":[8],\"related\":{\"7\":[10],\"8\":[]}}".to_string();
        }
        std::fs::write(&path, edited).unwrap();
        let pruned = DislikeStore::load(&path);
        assert!(!pruned.related.contains_key(&7));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remove_and_clear() {
        let mut store = DislikeStore::default();
        store.add(1);
        store.add(2);
        store.set_related(1, vec![5]);
        store.remove(1);
        assert!(!store.contains(1));
        assert!(!store.related.contains_key(&1));
        assert_eq!(store.ids, vec![2]);
        store.clear();
        assert!(store.ids.is_empty());
    }

    #[test]
    fn penalty_map_accumulates_and_skips_disliked() {
        let mut store = DislikeStore::default();
        store.add(1);
        store.add(2);
        store.set_related(1, vec![10, 20, 2]);
        store.set_related(2, vec![20, 30]);
        let penalties = store.penalty_map();
        assert!((penalties[&10] - 1.0).abs() < 1e-9);
        assert!((penalties[&20] - (1.0 / 1.08 + 1.0)).abs() < 1e-9);
        assert!((penalties[&30] - 1.0 / 1.08).abs() < 1e-9);
        assert!(!penalties.contains_key(&1));
        assert!(!penalties.contains_key(&2));
    }

    #[test]
    fn factor_decays_with_penalty() {
        assert_eq!(factor_for_penalty(0.0), 1.0);
        assert!(factor_for_penalty(1.0) < 0.3);
        assert!(factor_for_penalty(2.0) < factor_for_penalty(1.0));
        assert!(factor_for_penalty(100.0) == PENALTY_BASE.powf(MAX_PENALTY));
    }

    #[test]
    fn ranking_filters_disliked_and_downweights_similar() {
        let mut store = DislikeStore::default();
        store.add(99);
        store.set_related(99, vec![2]);
        let penalties = store.penalty_map();
        let tracks = vec![track(1), track(2), track(99), track(3), track(4)];
        // Same random key from u=0.5 for every candidate: ordering is decided by
        // weight alone (unpenalized first, penalized similar track last).
        let mut fixed = || 0.5_f64;
        let ranked = rank_related_with(tracks, &store, Some(4), &penalties, &mut fixed);
        let ids: Vec<u64> = ranked.iter().map(|t| t.id).collect();
        assert!(!ids.contains(&99));
        assert!(!ids.contains(&4));
        assert_eq!(ids.len(), 3);
        assert_eq!(*ids.last().unwrap(), 2);
    }
}
