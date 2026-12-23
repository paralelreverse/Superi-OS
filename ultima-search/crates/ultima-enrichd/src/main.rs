//! `ultima-enrichd` looks into the files of a person, so that the search finds them.
//!
//! Names and texts on every PC, right away. What is in photos and recordings and what texts mean only where
//! `ultima-search-deep` allows it, only while the PC has nothing else to do, and only once per file: what was
//! done is noted in `search.db` (`files.looked`). Results also go to the file itself (`user.ultima.*`).

mod classic;
mod debounce;
mod idle_queue;
mod tier1;
mod tier2;

use classic::{classify_file_type, extract_classic_record, extract_document_text};
use debounce::{SaveDebouncer, DEFAULT_SAVE_DEBOUNCE};
use idle_queue::{IdleQueue, PowerState, Stage};
use notify::event::{EventKind, ModifyKind};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tier1::{run_tier1_for_file, thumbnails_dir};
use tier2::{meaning_of_photo, meaning_of_text, summary_of, Trouble};
use ultima_search_core::db::{ChunkType, SearchDb, LOOKED_INSIDE, LOOKED_MEANING, LOOKED_SUMMARY};
use ultima_search_core::xattr_store::{compute_head_tail_fingerprint, MetadataFallbackDb, UltimaXattrs};

const MOST_FILES: usize = 20_000;

fn watched_user_dirs() -> Vec<PathBuf> {
    [
        dirs::document_dir(),
        dirs::download_dir(),
        dirs::picture_dir(),
        dirs::audio_dir(),
        dirs::video_dir(),
        dirs::desktop_dir(),
    ]
    .into_iter()
    .flatten()
    // Without its own folder one of these can be the home folder itself.
    .filter(|d| d.is_dir() && Some(d) != dirs::home_dir().as_ref())
    .collect()
}

fn walk_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MOST_FILES {
            return;
        }
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        // Links are left out: they can lead in circles.
        match entry.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => walk_files(&entry.path(), depth - 1, out),
            Ok(t) if t.is_file() => out.push(entry.path()),
            _ => {}
        }
    }
}

fn on_ac_power() -> bool {
    let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default().trim().to_ascii_lowercase();
    !fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| read(e.path().join("type")) == "battery" && read(e.path().join("status")) == "discharging")
}

/// How much of the processor others use. Programs with low priority, as this one and the search model are,
/// do not count.
struct Others {
    before: (u64, u64),
}

impl Others {
    fn times() -> (u64, u64) {
        let stat = fs::read_to_string("/proc/stat").unwrap_or_default();
        let t: Vec<u64> = stat.lines().next().unwrap_or_default().split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
        let at = |i: usize| t.get(i).copied().unwrap_or(0);
        (at(0) + at(2) + at(5) + at(6), t.iter().sum())
    }

    fn restart(&mut self) {
        self.before = Self::times();
    }

    fn busy(&self) -> bool {
        let now = Self::times();
        let all = now.1.saturating_sub(self.before.1).max(1);
        now.0.saturating_sub(self.before.0) * 100 / all > 40
    }
}

/// Whether this PC may also look inside, asked again every half minute.
struct Allowed {
    asked: Option<Instant>,
    yes: bool,
}

impl Allowed {
    fn now(&mut self) -> bool {
        if self.asked.map_or(true, |t| t.elapsed() > Duration::from_secs(30)) {
            self.asked = Some(Instant::now());
            self.yes = Command::new("/usr/libexec/ultima/ultima-search-deep")
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        }
        self.yes
    }
}

struct Enricher {
    db: SearchDb,
    labels: MetadataFallbackDb,
    assistant: String,
    search: String,
}

impl Enricher {
    /// Name, date, place and text. Returns the kind of file and what was already done with it.
    fn classic(&mut self, path: &Path) -> Option<(&'static str, i64)> {
        let name = path.to_string_lossy().to_string();
        let (kind, _) = classify_file_type(path);
        let meta = fs::metadata(path).ok()?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        if let Some((hash, then, size, looked)) = self.db.known_state(&name) {
            let same_time = then == modified && size == meta.len() as i64;
            if same_time || compute_head_tail_fingerprint(path).is_ok_and(|h| h == hash) {
                if !same_time {
                    self.db.set_modified(&name, modified);
                }
                self.refresh_labels(path, &name);
                return Some((kind, looked));
            }
        }

        let (mut record, chunks) = extract_classic_record(path, None).ok()?;
        let patch = UltimaXattrs {
            tags: record.tags_csv.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            season: record.season.clone(),
            location: record.location_city.clone(),
            hash: Some(record.blake3_hash.clone()),
            ..Default::default()
        };
        if let Ok(merged) = self.labels.merge_and_save_for_file(path, &patch) {
            if !merged.tags.is_empty() {
                record.tags_csv = merged.tags.join(", ");
            }
            if !merged.people.is_empty() {
                record.people_csv = merged.people.join(", ");
            }
            if record.summary.is_none() {
                record.summary = merged.summary;
            }
        }
        if let Err(e) = self.db.upsert_file_atomic(&record, &chunks) {
            tracing::warn!(%name, "not kept: {e}");
            return None;
        }
        Some((kind, 0))
    }

    /// Names given in Photos and labels given in Files are written to the file, not to the database.
    fn refresh_labels(&mut self, path: &Path, name: &str) {
        let (Some(labels), Some(known)) = (self.labels.load_for_file(path), self.db.get_file_by_path(name)) else {
            return;
        };
        if !labels.people.is_empty() && labels.people.join(", ") != known.people_csv {
            let _ = self.db.update_tier1_metadata(name, &labels.people, &[], &[]);
        }
        if !labels.tags.is_empty() && labels.tags.join(", ") != known.tags_csv {
            let _ = self.db.update_tags(name, &labels.tags);
        }
    }

    /// Faces and text in photos, spoken words.
    fn inside(&mut self, path: &Path) {
        let name = path.to_string_lossy().to_string();
        let (kind, _) = classify_file_type(path);
        let hash = self.db.known_state(&name).map(|k| k.0).unwrap_or_default();
        let res = run_tier1_for_file(path, kind, &hash);
        let _ = self.db.update_tier1_metadata(&name, &res.people, &[], &res.chunks);
        if !res.faces.is_empty() {
            let _ = self.db.upsert_faces(&name, &res.faces);
        }
        if let Some(small) = &res.thumbnail_path {
            let _ = self.db.update_thumbnail(&name, small);
        }
        let clock = |s: i64| format!("{:02}:{:02}", s / 60, s % 60);
        let spoken: Vec<String> = res
            .chunks
            .iter()
            .filter(|c| c.chunk_type == ChunkType::AudioTranscript)
            .map(|c| {
                let start = c.start_sec.unwrap_or(0).max(0);
                format!("[{} - {}] {}", clock(start), clock(c.end_sec.unwrap_or(start).max(start)), c.text.trim())
            })
            .collect();
        if !res.people.is_empty() || res.ocr_snippet.is_some() || !spoken.is_empty() {
            let patch = UltimaXattrs {
                people: res.people,
                ocr: res.ocr_snippet,
                transcript: (!spoken.is_empty()).then(|| spoken.join("\n")),
                ..Default::default()
            };
            let _ = self.labels.merge_and_save_for_file(path, &patch);
        }
        self.db.mark_looked(&name, LOOKED_INSIDE);
    }

    /// The photo itself and the texts, by what they mean.
    async fn meaning(&mut self, path: &Path) -> Result<(), Trouble> {
        let name = path.to_string_lossy().to_string();
        let (Some(file), Some((id, passages))) = (self.db.get_file_by_path(&name), self.db.passages(&name)) else {
            return Ok(());
        };
        let mut found = Vec::new();
        let small = file.thumbnail_path.map(PathBuf::from).filter(|p| p.starts_with(thumbnails_dir()));
        if let Some(jpeg) = small.and_then(|p| fs::read(p).ok()) {
            found.push((-id, meaning_of_photo(&self.search, &jpeg).await));
        }
        for (chunk, text) in passages {
            if text.chars().filter(|c| c.is_alphabetic()).count() >= 12 {
                let title = if file.file_type == "photos" { "none" } else { file.filename.as_str() };
                found.push((chunk, meaning_of_text(&self.search, title, &text).await));
            }
            if matches!(found.last(), Some((_, Err(Trouble::NotThere(_))))) {
                break;
            }
        }
        for (chunk, meaning) in found {
            match meaning {
                Ok(v) => {
                    let _ = self.db.upsert_embedding(id, chunk, &v);
                }
                Err(Trouble::Refused(why)) => tracing::warn!(%name, "the search model refused it: {why}"),
                Err(later) => return Err(later),
            }
        }
        self.db.mark_looked(&name, LOOKED_MEANING);
        Ok(())
    }

    /// Two sentences about longer documents. Short ones are read as quickly as a summary.
    async fn summary(&mut self, path: &Path) -> Result<(), Trouble> {
        let name = path.to_string_lossy().to_string();
        let ending = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        if matches!(ending.as_str(), "pdf" | "docx" | "odt" | "odp" | "txt" | "md" | "html" | "htm") {
            let text = extract_document_text(path).unwrap_or_default();
            if text.trim().chars().count() >= 600 {
                match summary_of(&self.assistant, path, text.trim()).await {
                    Ok(said) => {
                        let _ = self.db.update_summary(&name, &said);
                        let patch = UltimaXattrs { summary: Some(said), ..Default::default() };
                        let _ = self.labels.merge_and_save_for_file(path, &patch);
                    }
                    Err(Trouble::Refused(why)) => tracing::warn!(%name, "no summary: {why}"),
                    Err(later) => return Err(later),
                }
            }
        }
        self.db.mark_looked(&name, LOOKED_SUMMARY);
        Ok(())
    }
}

/// Small pictures of files that are gone.
fn clear_thumbnails(db: &SearchDb) {
    let used = db.thumbnails();
    for entry in fs::read_dir(thumbnails_dir()).into_iter().flatten().flatten() {
        if !used.contains(entry.path().to_string_lossy().as_ref()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_enrichd=info")
        .init();

    let data_dir = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/search");
    fs::create_dir_all(&data_dir)?;
    let env = |name: &str, other: &str| std::env::var(name).unwrap_or_else(|_| other.to_string());
    let mut enricher = Enricher {
        db: SearchDb::open(&data_dir.join("search.db"))?,
        labels: MetadataFallbackDb::open(&data_dir.join("metadata_store.db"))?,
        assistant: env("ULTIMA_AI_ENDPOINT", "http://127.0.0.1:11435"),
        search: env("ULTIMA_AI_SEARCH_ENDPOINT", "http://127.0.0.1:11437"),
    };
    let pruned = enricher.db.prune_missing_files().unwrap_or(0);
    clear_thumbnails(&enricher.db);

    // Told about every change from now on; what is already there comes from walking through the folders.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
    let mut watcher: Option<RecommendedWatcher> = notify::recommended_watcher(move |res: Result<notify::Event, _>| {
        let Ok(ev) = res else { return };
        // Reading a file is no change. A folder only matters when it appears with files in it.
        let appeared = matches!(ev.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)));
        if ev.kind.is_access() {
            return;
        }
        for p in ev.paths {
            if appeared || !p.is_dir() {
                let _ = tx.send(p);
            }
        }
    })
    .ok();
    let roots = watched_user_dirs();
    let mut queue = IdleQueue::default();
    let mut files = Vec::new();
    for root in &roots {
        if let Some(w) = watcher.as_mut() {
            let _ = w.watch(root, RecursiveMode::Recursive);
        }
        walk_files(root, 8, &mut files);
    }
    tracing::info!(files = files.len(), pruned, roots = roots.len(), "looking after the files");
    files.into_iter().for_each(|f| queue.add_file(f));

    // After the login the PC belongs to the person first.
    let started = Instant::now();
    let settle = Duration::from_secs(env("ULTIMA_SETTLE_SECONDS", "480").parse().unwrap_or(480));
    let mut debouncer = SaveDebouncer::new(DEFAULT_SAVE_DEBOUNCE);
    let mut others = Others { before: Others::times() };
    let mut allowed = Allowed { asked: None, yes: false };
    // When a model does not answer, it is left alone for a while, longer each time.
    let (mut wait_until, mut wait) = (started, Duration::from_secs(60));
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tick.tick().await;
        let now = Instant::now();
        while let Ok(changed) = rx.try_recv() {
            if changed.is_dir() {
                let mut inside = Vec::new();
                walk_files(&changed, 8, &mut inside);
                inside.into_iter().for_each(|p| debouncer.record_event(p, now));
            } else if changed.is_file() {
                if !changed.file_name().unwrap_or_default().to_string_lossy().starts_with('.') {
                    debouncer.record_event(changed, now);
                }
            } else {
                let _ = enricher.db.delete_file_by_path(&changed.to_string_lossy());
            }
        }
        debouncer.drain_ready(now).into_iter().for_each(|p| queue.add_file(p));

        let power = PowerState {
            on_ac_power: on_ac_power(),
            busy: others.busy(),
            deep: started.elapsed() >= settle && now >= wait_until && allowed.now(),
        };
        // Names and texts of many files at a time, everything else one by one.
        for _ in 0..50 {
            let Some((path, stage)) = queue.next(power) else { break };
            if !path.is_file() {
                let _ = enricher.db.delete_file_by_path(&path.to_string_lossy());
                continue;
            }
            let done = match stage {
                Stage::Classic => {
                    if let Some((kind, looked)) = enricher.classic(&path) {
                        queue.add_rest(&path, kind, looked);
                    }
                    continue;
                }
                Stage::Inside => {
                    enricher.inside(&path);
                    Ok(())
                }
                Stage::Meaning => enricher.meaning(&path).await,
                Stage::Summary => enricher.summary(&path).await,
            };
            match done {
                Ok(()) => wait = Duration::from_secs(60),
                Err(e) => {
                    tracing::warn!(?stage, "trying again in {} s: {e:?}", wait.as_secs());
                    wait_until = Instant::now() + wait;
                    wait = (wait * 2).min(Duration::from_secs(3600));
                }
            }
            if let Some((_, _, _, looked)) = enricher.db.known_state(&path.to_string_lossy()) {
                queue.add_rest(&path, classify_file_type(&path).0, looked);
            }
            break;
        }
        others.restart();
    }
}
