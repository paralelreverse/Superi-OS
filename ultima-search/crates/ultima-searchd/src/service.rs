//! `org.ultima.Search` session D-Bus service implementation.

use crate::pipeline::execute_search_with_options;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ultima_search_core::db::SearchDb;
use ultima_search_core::slot_parser::what_it_shows;
use ultima_search_core::dbus_types::IndexStats;
use ultima_search_core::xattr_store::{MetadataFallbackDb, UltimaXattrs};
use zbus::interface;

/// How long a search waits for the search model. It answers in 30 ms on an ordinary PC, but has to be loaded
/// first when it was not used for ten minutes.
const PATIENCE: Duration = Duration::from_millis(700);

/// What questions mean, as numbers. Loading the model never holds up a search: until it is there, files are
/// found by their words only, and the answer says that more is coming.
#[derive(Clone)]
struct Meaning {
    endpoint: String,
    loading: Arc<AtomicBool>,
    last: Arc<Mutex<Option<(String, Vec<f32>)>>>,
}

impl Meaning {
    /// The numbers, or whether they are on their way.
    async fn of(&self, question: &str) -> Result<Vec<f32>, bool> {
        if let Some((q, v)) = self.last.lock().expect("meaning lock").as_ref() {
            if q == question {
                return Ok(v.clone());
            }
        }
        if self.loading.load(Ordering::SeqCst) {
            return Err(true);
        }
        match fetch_query_embedding_256d(&self.endpoint, question, PATIENCE).await {
            Ok(v) => {
                self.keep(question, &v);
                Ok(v)
            }
            Err(e) if e.is_timeout() => {
                if !self.loading.swap(true, Ordering::SeqCst) {
                    let (this, question) = (self.clone(), question.to_string());
                    tokio::spawn(async move {
                        // From a hard disk this can take minutes.
                        if let Ok(v) = fetch_query_embedding_256d(&this.endpoint, &question, Duration::from_secs(330)).await {
                            this.keep(&question, &v);
                        }
                        this.loading.store(false, Ordering::SeqCst);
                    });
                }
                Err(true)
            }
            Err(_) => Err(false),
        }
    }

    fn keep(&self, question: &str, v: &[f32]) {
        *self.last.lock().expect("meaning lock") = Some((question.to_string(), v.to_vec()));
    }
}

pub struct SearchService {
    db: Arc<Mutex<SearchDb>>,
    fallback_db: Arc<Mutex<MetadataFallbackDb>>,
    meaning: Meaning,
}

impl SearchService {
    pub fn new(db: Arc<Mutex<SearchDb>>, fallback_db: Arc<Mutex<MetadataFallbackDb>>) -> Self {
        let meaning = Meaning {
            endpoint: std::env::var("ULTIMA_AI_SEARCH_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:11437".to_string()),
            loading: Arc::default(),
            last: Arc::default(),
        };
        Self {
            db,
            fallback_db,
            meaning,
        }
    }
}

fn read_search_ai_flags() -> (bool, bool) {
    let json = dirs::config_dir()
        .map(|c| c.join("ultima/settings.json"))
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let tier2 = json
        .as_ref()
        .and_then(|v| v.get("tier2_multimodal_search")?.as_bool())
        .unwrap_or(true);
    let ai_master = json
        .as_ref()
        .and_then(|v| v.get("ai_master_enabled")?.as_bool())
        .unwrap_or(true);
    (tier2, ai_master)
}

fn load_known_contacts(db: &SearchDb) -> Vec<String> {
    let mut names = BTreeSet::new();
    for p in db.distinct_known_people() {
        names.insert(p);
    }
    if let Some(base) = dirs::data_local_dir() {
        for rel in [
            "ultima/contacts/contacts.json",
            "ultima/contacts/face_embeddings.json",
        ] {
            let path = base.join(rel);
            if let Ok(raw) = fs::read_to_string(path) {
                if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&raw) {
                    for item in arr {
                        if let Some(n) = item
                            .get("name")
                            .or_else(|| item.get("contact_name"))
                            .and_then(|v| v.as_str())
                        {
                            let t = n.trim();
                            if !t.is_empty() {
                                names.insert(t.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    names.into_iter().collect()
}

#[derive(Serialize)]
struct QueryEmbedRequest<'a> {
    model: &'a str,
    input: &'a str,
}

#[derive(Deserialize)]
struct QueryEmbedResponse {
    data: Vec<QueryEmbedItem>,
}

#[derive(Deserialize)]
struct QueryEmbedItem {
    embedding: Vec<f32>,
}

async fn fetch_query_embedding_256d(endpoint: &str, query: &str, patience: Duration) -> reqwest::Result<Vec<f32>> {
    let model = std::env::var("ULTIMA_EMBED_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "embeddinggemma-2".into());
    let parsed: QueryEmbedResponse = reqwest::Client::builder()
        .timeout(patience)
        .build()?
        .post(format!("{endpoint}/v1/embeddings"))
        .json(&QueryEmbedRequest {
            model: &model,
            input: &format!("task: search result | query: {query}"),
        })
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut vec = parsed.data.into_iter().next().map(|d| d.embedding).unwrap_or_default();
    vec.truncate(256);
    let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut vec {
            *x /= norm;
        }
    }
    Ok(vec)
}

#[interface(name = "org.ultima.Search")]
impl SearchService {
    async fn search(&self, query: &str, category: &str, limit: u32) -> String {
        let (known_contacts, has_embeddings) = {
            let guard = self.db.lock().expect("search db lock");
            (load_known_contacts(&guard), guard.has_any_embeddings())
        };

        let (tier2_enabled, ai_master) = read_search_ai_flags();
        let question = what_it_shows(query);
        // One or two letters mean nothing yet.
        let meaning = if tier2_enabled && ai_master && has_embeddings && question.chars().count() > 2 {
            self.meaning.of(&question).await
        } else {
            Err(false)
        };

        let guard = self.db.lock().expect("search db lock");
        let mut resp = execute_search_with_options(
            &guard,
            query,
            category,
            limit.clamp(1, 50),
            &known_contacts,
            meaning.as_deref().ok(),
            chrono::Utc::now().timestamp(),
        );
        // A folder may have been deleted with everything in it.
        resp.hits.retain(|h| Path::new(&h.path).exists());
        resp.more_coming = meaning == Err(true);
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into())
    }

    fn set_tags(&self, path: &str, tags: Vec<String>) -> bool {
        let ok = {
            let mut guard = self.db.lock().expect("search db lock");
            guard.update_tags(path, &tags).unwrap_or(false)
        };
        if Path::new(path).is_file() {
            let fb = self.fallback_db.lock().expect("fallback db lock");
            let patch = UltimaXattrs {
                tags,
                ..Default::default()
            };
            let _ = fb.merge_and_save_for_file(Path::new(path), &patch);
        }
        ok
    }

    fn get_file_metadata(&self, path: &str) -> String {
        let record = {
            let guard = self.db.lock().expect("search db lock");
            guard.get_file_by_path(path)
        };
        if let Some(rec) = record {
            return serde_json::to_string(&rec).unwrap_or_else(|_| "{}".into());
        }
        let fb = self.fallback_db.lock().expect("fallback db lock");
        if let Some(attrs) = fb.load_for_file(Path::new(path)) {
            return serde_json::to_string(&attrs).unwrap_or_else(|_| "{}".into());
        }
        "{}".into()
    }

    /// The beginning of what is written or said in a file.
    fn get_file_text(&self, path: &str, limit: u32) -> String {
        let guard = self.db.lock().expect("search db lock");
        let text = guard.passages(path).map(|(_, p)| p).unwrap_or_default();
        text.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n").chars().take(limit as usize).collect()
    }

    fn get_file_transcript(&self, path: &str) -> String {
        read_transcript_for_path(&self.db, &self.fallback_db, path)
    }

    fn remove_file(&self, path: &str) -> bool {
        let mut guard = self.db.lock().expect("search db lock");
        guard.delete_file_by_path(path).unwrap_or(false)
    }

    fn get_index_stats(&self) -> String {
        let guard = self.db.lock().expect("search db lock");
        let total_files: u64 = guard
            .connection()
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))
            .unwrap_or(0);
        let total_chunks: u64 = guard
            .connection()
            .query_row("SELECT COUNT(*) FROM chunks", [], |r| r.get(0))
            .unwrap_or(0);
        let stats = IndexStats {
            total_files,
            total_chunks,
            vec_enabled: guard.vec_enabled(),
        };
        serde_json::to_string(&stats).unwrap_or_else(|_| "{}".into())
    }
}

/// Read a full timestamped transcript from `search.db` (`audio_transcript` chunks, no 2 KB cap),
/// falling back to `metadata_store.db` overflow when needed.
pub fn read_transcript_for_path(
    db: &Arc<Mutex<SearchDb>>,
    fallback_db: &Arc<Mutex<MetadataFallbackDb>>,
    path: &str,
) -> String {
    let lines: Vec<String> = {
        let guard = db.lock().expect("search db lock");
        let mut stmt = match guard.connection().prepare(
            "SELECT c.start_sec, c.end_sec, c.text
             FROM chunks c
             INNER JOIN files f ON f.id = c.file_id
             WHERE f.path = ?1 AND c.chunk_type = 'audio_transcript'
             ORDER BY COALESCE(c.start_sec, 0), c.chunk_index",
        ) {
            Ok(s) => s,
            Err(_) => return String::new(),
        };
        stmt.query_map([path], |row| {
            let start_sec: i64 = row.get::<_, Option<i64>>(0)?.unwrap_or(0).max(0);
            let end_sec: i64 = row.get::<_, Option<i64>>(1)?.unwrap_or(start_sec).max(start_sec);
            let text: String = row.get(2)?;
            Ok(format!(
                "[{:02}:{:02} - {:02}:{:02}] {}",
                start_sec / 60,
                start_sec % 60,
                end_sec / 60,
                end_sec % 60,
                text.trim()
            ))
        })
        .ok()
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    };

    if !lines.is_empty() {
        return lines.join("\n");
    }

    let fb = fallback_db.lock().expect("fallback db lock");
    fb.load_for_file(Path::new(path))
        .and_then(|a| a.transcript)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultima_search_core::db::{ChunkRecord, ChunkType, FileRecord};

    #[test]
    fn returns_full_transcript_larger_than_2kb_from_search_db() {
        let db = Arc::new(Mutex::new(SearchDb::open_in_memory().unwrap()));
        let fb = Arc::new(Mutex::new(MetadataFallbackDb::open_in_memory().unwrap()));
        let long_text = "word ".repeat(600);
        assert!(long_text.len() > 2048);

        {
            let mut guard = db.lock().unwrap();
            let rec = FileRecord {
                path: "/music/podcast.flac".into(),
                filename: "podcast.flac".into(),
                device_id: 1,
                inode: 42,
                blake3_hash: "abc".into(),
                mime_type: "audio/flac".into(),
                file_type: "audio".into(),
                size_bytes: 4096,
                created_at: 1,
                modified_at: 1,
                season: None,
                location_city: None,
                location_country: None,
                summary: None,
                tags_csv: String::new(),
                objects_csv: String::new(),
                people_csv: String::new(),
                thumbnail_path: None,
            };
            guard
                .upsert_file_atomic(
                    &rec,
                    &[ChunkRecord {
                        chunk_type: ChunkType::AudioTranscript,
                        chunk_index: 0,
                        text: long_text.clone(),
                        start_sec: Some(14),
                        end_sec: Some(95),
                    }],
                )
                .unwrap();
        }

        let got = read_transcript_for_path(&db, &fb, "/music/podcast.flac");
        assert!(got.starts_with("[00:14 - 01:35] "));
        assert!(got.len() > 2048);
    }
}
