//! `org.ultima.Search` session D-Bus service implementation.

use crate::pipeline::execute_search;
use std::sync::{Arc, Mutex};
use ultima_search_core::db::SearchDb;
use ultima_search_core::dbus_types::IndexStats;
use zbus::interface;

pub struct SearchService {
    db: Arc<Mutex<SearchDb>>,
}

impl SearchService {
    pub fn new(db: Arc<Mutex<SearchDb>>) -> Self {
        Self { db }
    }
}

#[interface(name = "org.ultima.Search")]
impl SearchService {
    fn search(&self, query: &str, category: &str, limit: u32) -> String {
        let guard = self.db.lock().expect("search db lock");
        let resp = execute_search(&guard, query, category, limit.clamp(1, 50), &[]);
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into())
    }

    fn set_tags(&self, path: &str, tags: Vec<String>) -> bool {
        let guard = self.db.lock().expect("search db lock");
        guard.update_tags(path, &tags).unwrap_or(false)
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
