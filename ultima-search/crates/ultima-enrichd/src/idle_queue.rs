//! What to do next, one thing at a time, so that never two AI models are in the memory at once.
//!
//! Order: names and texts of all files, then photos and scans, then what they mean, then summaries of
//! documents, and last recordings and videos, because writing down speech takes minutes per file.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use ultima_search_core::db::{LOOKED_INSIDE, LOOKED_MEANING, LOOKED_SUMMARY};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Name, date, place and text of the file. Quick, on every PC.
    Classic,
    /// Faces and text in photos, spoken words.
    Inside,
    /// EmbeddingGemma 2: photos and texts by what they mean.
    Meaning,
    /// LFM3-VL: two sentences about a document.
    Summary,
}

#[derive(Debug, Clone, Copy)]
pub struct PowerState {
    pub on_ac_power: bool,
    /// Whether somebody else needs the processor.
    pub busy: bool,
    /// Whether this PC may use AI for the file search.
    pub deep: bool,
}

#[derive(Default)]
pub struct IdleQueue {
    lists: [VecDeque<PathBuf>; 5],
    waiting: [HashSet<PathBuf>; 5],
}

const NAMES: usize = 0;
const PHOTOS: usize = 1;
const MEANING: usize = 2;
const SUMMARIES: usize = 3;
const RECORDINGS: usize = 4;

impl IdleQueue {
    pub fn add_file(&mut self, path: PathBuf) {
        self.push(NAMES, path);
    }

    fn push(&mut self, list: usize, path: PathBuf) {
        if self.waiting[list].insert(path.clone()) {
            self.lists[list].push_back(path);
        }
    }

    fn pop(&mut self, list: usize) -> Option<PathBuf> {
        let path = self.lists[list].pop_front()?;
        self.waiting[list].remove(&path);
        Some(path)
    }

    /// Queues whatever was not done yet with this file.
    pub fn add_rest(&mut self, path: &Path, file_type: &str, looked: i64) {
        let recording = matches!(file_type, "audio" | "videos");
        let list = if file_type == "other" {
            return;
        } else if looked & LOOKED_INSIDE == 0 {
            if recording { RECORDINGS } else { PHOTOS }
        } else if looked & LOOKED_MEANING == 0 {
            MEANING
        } else if looked & LOOKED_SUMMARY == 0 && file_type == "docs" {
            SUMMARIES
        } else {
            return;
        };
        self.push(list, path.to_path_buf());
    }

    pub fn next(&mut self, power: PowerState) -> Option<(PathBuf, Stage)> {
        if let Some(path) = self.pop(NAMES) {
            return Some((path, Stage::Classic));
        }
        if !power.deep || power.busy {
            return None;
        }
        if let Some(path) = self.pop(PHOTOS) {
            return Some((path, Stage::Inside));
        }
        // The models need more power than a battery should give for this.
        if !power.on_ac_power {
            return None;
        }
        [(MEANING, Stage::Meaning), (SUMMARIES, Stage::Summary), (RECORDINGS, Stage::Inside)]
            .into_iter()
            .find_map(|(list, stage)| Some((self.pop(list)?, stage)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: PowerState = PowerState { on_ac_power: true, busy: false, deep: true };

    #[test]
    fn names_are_read_on_every_pc_and_the_rest_only_where_it_may() {
        let mut q = IdleQueue::default();
        q.add_file("/a.jpg".into());
        q.add_file("/a.jpg".into());
        let weak = PowerState { deep: false, ..IDLE };
        assert_eq!(q.next(weak), Some(("/a.jpg".into(), Stage::Classic)));
        q.add_rest(Path::new("/a.jpg"), "photos", 0);
        assert_eq!(q.next(weak), None);
        assert_eq!(q.next(PowerState { busy: true, ..IDLE }), None);
        assert_eq!(q.next(IDLE), Some(("/a.jpg".into(), Stage::Inside)));
        q.add_rest(Path::new("/a.jpg"), "photos", LOOKED_INSIDE);
        assert_eq!(q.next(PowerState { on_ac_power: false, ..IDLE }), None);
        assert_eq!(q.next(IDLE), Some(("/a.jpg".into(), Stage::Meaning)));
        q.add_rest(Path::new("/a.jpg"), "photos", LOOKED_INSIDE | LOOKED_MEANING);
        assert_eq!(q.next(IDLE), None);
    }

    #[test]
    fn recordings_come_last() {
        let mut q = IdleQueue::default();
        q.add_rest(Path::new("/song.mp3"), "audio", 0);
        q.add_rest(Path::new("/letter.pdf"), "docs", LOOKED_INSIDE | LOOKED_MEANING);
        q.add_rest(Path::new("/b.jpg"), "photos", LOOKED_INSIDE);
        q.add_rest(Path::new("/thing.bin"), "other", 0);
        let order: Vec<_> = std::iter::from_fn(|| q.next(IDLE)).map(|j| j.1).collect();
        assert_eq!(order, [Stage::Meaning, Stage::Summary, Stage::Inside]);
    }
}
