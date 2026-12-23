//! Waits until a file was not written to for 30 seconds before looking at it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const DEFAULT_SAVE_DEBOUNCE: Duration = Duration::from_secs(30);

pub struct SaveDebouncer {
    debounce: Duration,
    pending: HashMap<PathBuf, Instant>,
}

impl SaveDebouncer {
    pub fn new(debounce: Duration) -> Self {
        Self {
            debounce,
            pending: HashMap::new(),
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

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounces_rapid_saves_for_30_seconds() {
        let mut d = SaveDebouncer::new(DEFAULT_SAVE_DEBOUNCE);
        let t0 = Instant::now();
        let p = PathBuf::from("/tmp/draft.md");
        d.record_event(p.clone(), t0);
        assert!(d.drain_ready(t0 + Duration::from_secs(10)).is_empty());
        let ready = d.drain_ready(t0 + Duration::from_secs(31));
        assert_eq!(ready, vec![p]);
    }
}
