//! `org.ultima.Search` session D-Bus service implementation.

use crate::pipeline::{execute_search_with_options, SEMANTIC_TIMEOUT};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use ultima_search_core::db::SearchDb;
use ultima_search_core::dbus_types::IndexStats;
use ultima_search_core::xattr_store::{MetadataFallbackDb, UltimaXattrs};
use zbus::interface;

pub struct SearchService {
    db: Arc<Mutex<SearchDb>>,
    fallback_db: Arc<Mutex<MetadataFallbackDb>>,
    ai_endpoint: String,
}

impl SearchService {
    pub fn new(db: Arc<Mutex<SearchDb>>, fallback_db: Arc<Mutex<MetadataFallbackDb>>) -> Self {
        let ai_endpoint = std::env::var("ULTIMA_AI_ENDPOINT")
            .unwrap_or_else(|_| "http://127.0.0.1:11435".to_string());
        Self {
            db,
            fallback_db,
            ai_endpoint,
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
        .unwrap_or(false);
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

async fn fetch_query_embedding_256d(endpoint: &str, query: &str) -> Option<Vec<f32>> {
    if query.trim().is_empty() {
        return None;
    }
    let model = std::env::var("ULTIMA_EMBED_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "embeddinggemma-2".into());
    let client = reqwest::Client::builder()
        .timeout(SEMANTIC_TIMEOUT)
        .build()
        .ok()?;
    let resp = client
        .post(format!("{endpoint}/v1/embeddings"))
        .json(&QueryEmbedRequest {
            model: &model,
            input: query,
        })
        .send()
        .await
        .ok()?;
    let parsed: QueryEmbedResponse = resp.json().await.ok()?;
    let mut vec = parsed.data.into_iter().next()?.embedding;
    vec.truncate(256);
    let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut vec {
            *x /= norm;
        }
    }
    Some(vec)
}

#[interface(name = "org.ultima.Search")]
impl SearchService {
    async fn search(&self, query: &str, category: &str, limit: u32) -> String {
        let (known_contacts, has_embeddings) = {
            let guard = self.db.lock().expect("search db lock");
            (load_known_contacts(&guard), guard.has_any_embeddings())
        };

        let (tier2_enabled, ai_master) = read_search_ai_flags();
        let query_vec = if tier2_enabled && ai_master && has_embeddings {
            tokio::time::timeout(
                SEMANTIC_TIMEOUT,
                fetch_query_embedding_256d(&self.ai_endpoint, query),
            )
            .await
            .ok()
            .flatten()
        } else {
            None
        };

        let guard = self.db.lock().expect("search db lock");
        let resp = execute_search_with_options(
            &guard,
            query,
            category,
            limit.clamp(1, 50),
            &known_contacts,
            query_vec.as_deref(),
            chrono::Utc::now().timestamp(),
        );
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
