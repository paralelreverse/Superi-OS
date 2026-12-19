//! 30-second save debounce + `blake3` content-hash deduplication so repeated
//! editor saves never thrash the CPU on 8 GB RAM laptops.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const DEFAULT_SAVE_DEBOUNCE: Duration = Duration::from_secs(30);

pub struct SaveDebouncer {
    debounce: Duration,
    pending: HashMap<PathBuf, Instant>,
    last_hashes: HashMap<PathBuf, String>,
}

impl SaveDebouncer {
    pub fn new(debounce: Duration) -> Self {
        Self {
            debounce,
            pending: HashMap::new(),
            last_hashes: HashMap::new(),
        }
    }

    pub fn record_event(&mut self, path: PathBuf, now: Instant) {
        self.pending.insert(path, now);
    }

    /// Drain all paths whose last write event occurred at least `debounce` ago.
    pub fn drain_ready(&mut self, now: Instant) -> Vec<PathBuf> {
        let ready: Vec<PathBuf> = self
            .pending
            .iter()
            .filter(|(_, ts)| now.duration_since(**ts) >= self.debounce)
            .map(|(p, _)| p.clone())
            .collect();
        for p in &ready {
            self.pending.remove(p);
        }
        ready
    }

    /// Returns true if the file's `blake3` fingerprint changed since its last enrichment pass.
    pub fn has_content_changed(&mut self, path: &Path, new_hash: &str) -> bool {
        if let Some(prev) = self.last_hashes.get(path) {
            if prev == new_hash {
                return false;
            }
        }
        self.last_hashes.insert(path.to_path_buf(), new_hash.to_string());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounces_rapid_saves_for_30_seconds_and_dedupes_hashes() {
        let mut d = SaveDebouncer::new(DEFAULT_SAVE_DEBOUNCE);
        let t0 = Instant::now();
        let p = PathBuf::from("/tmp/draft.md");
        d.record_event(p.clone(), t0);
        assert!(d.drain_ready(t0 + Duration::from_secs(10)).is_empty());
        let ready = d.drain_ready(t0 + Duration::from_secs(31));
        assert_eq!(ready, vec![p.clone()]);
        assert!(d.has_content_changed(&p, "hash_v1"));
        assert!(!d.has_content_changed(&p, "hash_v1"));
        assert!(d.has_content_changed(&p, "hash_v2"));
    }
}
