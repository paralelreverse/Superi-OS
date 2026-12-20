//! The play queue: track order, shuffle and repeat.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Queue {
    /// Library track indices in their natural order.
    tracks: Vec<usize>,
    /// Play order: indices into `tracks`.
    order: Vec<usize>,
    /// Position in `order`.
    pos: Option<usize>,
    shuffle: bool,
    rng: u64,
}

impl Default for Queue {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Self::with_seed(seed)
    }
}

impl Queue {
    pub fn with_seed(seed: u64) -> Self {
        Self { tracks: Vec::new(), order: Vec::new(), pos: None, shuffle: false, rng: seed | 1 }
    }

    fn next_rand(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// Rebuild the play order with `first` (an index into `tracks`) at the front.
    fn rebuild(&mut self, first: Option<usize>) {
        let mut order: Vec<usize> = (0..self.tracks.len()).collect();
        if self.shuffle {
            for i in (1..order.len()).rev() {
                let j = (self.next_rand() % (i as u64 + 1)) as usize;
                order.swap(i, j);
            }
            if let Some(f) = first {
                if let Some(p) = order.iter().position(|&o| o == f) {
                    order.remove(p);
                    order.insert(0, f);
                }
            }
            self.pos = first.map(|_| 0);
        } else {
            self.pos = first;
        }
        self.order = order;
    }

    /// Replace the queue and start at `start` (an index into `tracks`).
    pub fn set(&mut self, tracks: Vec<usize>, start: usize) {
        self.tracks = tracks;
        let first = (start < self.tracks.len()).then_some(start);
        self.rebuild(first);
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
        self.order.clear();
        self.pos = None;
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Turn shuffle on or off; the current track keeps playing.
    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        let current = self.pos.map(|p| self.order[p]);
        self.rebuild(current);
    }

    pub fn current(&self) -> Option<usize> {
        self.pos.map(|p| self.tracks[self.order[p]])
    }

    /// Advance. `auto` is true when the track ended by itself: then `One` repeats it and
    /// `Off` stops at the end. A manual skip always moves on, wrapping unless repeat is off.
    pub fn next(&mut self, repeat: RepeatMode, auto: bool) -> Option<usize> {
        let pos = self.pos?;
        if auto && repeat == RepeatMode::One {
            return self.current();
        }
        let next = pos + 1;
        if next < self.order.len() {
            self.pos = Some(next);
        } else if repeat == RepeatMode::Off {
            return None;
        } else {
            self.pos = Some(0);
        }
        self.current()
    }

    /// Go back one track; at the start, wrap only when repeating.
    pub fn previous(&mut self, repeat: RepeatMode) -> Option<usize> {
        let pos = self.pos?;
        if pos > 0 {
            self.pos = Some(pos - 1);
        } else if repeat != RepeatMode::Off {
            self.pos = Some(self.order.len() - 1);
        }
        self.current()
    }

    /// Library indices in play order, from the current track on.
    pub fn upcoming(&self, n: usize) -> Vec<usize> {
        let start = self.pos.unwrap_or(0);
        self.order
            .iter()
            .skip(start)
            .take(n)
            .map(|&o| self.tracks[o])
            .collect()
    }

    /// Library indices in play order.
    pub fn in_order(&self) -> Vec<usize> {
        self.order.iter().map(|&o| self.tracks[o]).collect()
    }

    /// Library indices in their natural order.
    pub fn tracks(&self) -> &[usize] {
        &self.tracks
    }

    /// Renumber tracks after the library was rebuilt; order and position are kept.
    pub fn remap(&mut self, map: impl Fn(usize) -> usize) {
        for t in &mut self.tracks {
            *t = map(*t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_in_order_and_stops_at_the_end() {
        let mut q = Queue::with_seed(7);
        q.set(vec![10, 11, 12], 1);
        assert_eq!(q.current(), Some(11));
        assert_eq!(q.next(RepeatMode::Off, true), Some(12));
        assert_eq!(q.next(RepeatMode::Off, true), None);
        assert_eq!(q.current(), Some(12), "stays on the last track");
        assert_eq!(q.previous(RepeatMode::Off), Some(11));
        assert_eq!(q.previous(RepeatMode::Off), Some(10));
        assert_eq!(q.previous(RepeatMode::Off), Some(10), "no wrap without repeat");
    }

    #[test]
    fn repeat_modes() {
        let mut q = Queue::with_seed(7);
        q.set(vec![1, 2], 1);
        assert_eq!(q.next(RepeatMode::All, true), Some(1), "wraps");
        assert_eq!(q.previous(RepeatMode::All), Some(2), "wraps backwards");
        assert_eq!(q.next(RepeatMode::One, true), Some(2), "track ended: repeat it");
        assert_eq!(q.next(RepeatMode::One, false), Some(1), "manual skip moves on");
        assert_eq!(RepeatMode::Off.cycle(), RepeatMode::All);
        assert_eq!(RepeatMode::One.cycle(), RepeatMode::Off);
    }

    #[test]
    fn shuffle_keeps_current_first_and_visits_every_track() {
        let mut q = Queue::with_seed(42);
        q.set((0..20).collect(), 5);
        q.set_shuffle(true);
        assert_eq!(q.current(), Some(5));
        let mut seen = q.in_order();
        assert_eq!(seen[0], 5);
        seen.sort();
        assert_eq!(seen, (0..20).collect::<Vec<_>>());
        q.set_shuffle(false);
        assert_eq!(q.current(), Some(5));
        assert_eq!(q.next(RepeatMode::Off, false), Some(6), "back to natural order");
    }

    #[test]
    fn shuffled_set_starts_with_the_chosen_track() {
        let mut q = Queue::with_seed(3);
        q.set_shuffle(true);
        q.set(vec![4, 5, 6, 7], 2);
        assert_eq!(q.current(), Some(6));
        assert_eq!(q.upcoming(10).len(), 4);
    }

    #[test]
    fn empty_queue_is_inert() {
        let mut q = Queue::with_seed(1);
        assert_eq!(q.current(), None);
        assert_eq!(q.next(RepeatMode::All, false), None);
        assert_eq!(q.previous(RepeatMode::All), None);
        q.set(vec![], 0);
        assert!(q.is_empty());
        assert_eq!(q.current(), None);
    }
}
