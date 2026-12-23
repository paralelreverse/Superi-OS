//! Local persistent memory for Ultima Assistant (`memory_save`, `memory_search`, `memory_delete`).
//!
//! Stored atomically in `~/.local/share/ultima/assistant/memory.json` (inspectable,
//! editable, and deletable in Settings → Local AI & Search → "What Assistant remembers").
//! Opportunistically stores 256d EmbeddingGemma vectors when local embeddings are online.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub fact: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub embedding: Vec<f32>,
}

pub fn default_memory_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::data_local_dir)
        .ok_or_else(|| {
            "Could not determine user data directory (XDG_DATA_HOME/HOME unset); refusing to use /tmp"
                .to_string()
        })?;
    Ok(base.join("ultima/assistant/memory.json"))
}

pub fn load_memories(path: &Path) -> Vec<MemoryEntry> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_memories(path: &Path, entries: &[MemoryEntry]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(entries).unwrap_or_else(|_| "[]".into());
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    file.write_all(json.as_bytes())?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Detect sensitive personal data (credentials, financial, medical, contact/address, IDs)
/// so the Assistant asks for explicit confirmation before saving it to persistent memory.
pub fn looks_sensitive_fact(fact: &str) -> bool {
    let low = fact.to_ascii_lowercase();
    const SENSITIVE_KEYWORDS: &[&str] = &[
        "password",
        "passcode",
        "pin ",
        "secret",
        "api key",
        "token",
        "ssn",
        "social security",
        "passport",
        "credit card",
        "iban",
        "bank account",
        "salary",
        "income",
        "medical",
        "diagnosis",
        "prescription",
        "allergy",
        "health",
        "home address",
        "street address",
        "phone number",
        "date of birth",
        "birthday",
        "license plate",
    ];
    if SENSITIVE_KEYWORDS.iter().any(|kw| low.contains(kw)) {
        return true;
    }
    // Email-like token
    if fact
        .split_whitespace()
        .any(|tok| tok.contains('@') && tok.contains('.') && tok.len() >= 6)
    {
        return true;
    }
    // Long digit sequence (phone, card, SSN, account number: >= 9 digits in one token/run)
    let mut digit_run = 0usize;
    for ch in fact.chars() {
        if ch.is_ascii_digit() {
            digit_run += 1;
            if digit_run >= 9 {
                return true;
            }
        } else if !matches!(ch, '-' | ' ') {
            digit_run = 0;
        }
    }
    false
}

#[derive(Serialize)]
struct EmbedReq<'a> {
    model: &'a str,
    input: &'a str,
}

#[derive(Deserialize)]
struct EmbedResp {
    data: Vec<EmbedItem>,
}

#[derive(Deserialize)]
struct EmbedItem {
    embedding: Vec<f32>,
}

/// Opportunistically compute a normalized 256d EmbeddingGemma vector from local loopback
/// `llama-server` (400ms timeout). Returns `None` gracefully when embeddings are offline.
pub async fn try_embed_256d(endpoint: &str, text: &str) -> Option<Vec<f32>> {
    if text.trim().is_empty() {
        return None;
    }
    let model = std::env::var("ULTIMA_EMBED_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "embeddinggemma-2".into());
    // The search model has its own door. Tests and other set-ups name one address for everything.
    let endpoint = if endpoint.ends_with(":11435") { "http://127.0.0.1:11437" } else { endpoint };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(400))
        .build()
        .ok()?;
    let resp = client
        .post(format!("{endpoint}/v1/embeddings"))
        .json(&EmbedReq { model: &model, input: text })
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: EmbedResp = resp.json().await.ok()?;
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

fn cosine_sim(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

pub fn next_memory_id(entries: &[MemoryEntry]) -> String {
    let max_n = entries
        .iter()
        .filter_map(|e| e.id.strip_prefix("mem-")?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("mem-{}", max_n + 1)
}

pub fn add_memory(
    path: &Path,
    fact: &str,
    embedding: Vec<f32>,
) -> Result<MemoryEntry, String> {
    let clean = fact.trim();
    if clean.is_empty() {
        return Err("memory_save requires a non-empty `fact`".into());
    }
    let mut entries = load_memories(path);
    let entry = MemoryEntry {
        id: next_memory_id(&entries),
        fact: clean.to_string(),
        created_at: chrono::Utc::now().to_rfc3339(),
        embedding,
    };
    entries.push(entry.clone());
    save_memories(path, &entries).map_err(|e| format!("Failed saving memory.json: {e}"))?;
    Ok(entry)
}

pub fn delete_memory(path: &Path, id: &str) -> Result<bool, String> {
    let mut entries = load_memories(path);
    let before = entries.len();
    entries.retain(|e| e.id != id.trim());
    let removed = entries.len() < before;
    if removed {
        save_memories(path, &entries).map_err(|e| format!("Failed saving memory.json: {e}"))?;
    }
    Ok(removed)
}

pub fn search_memories(
    entries: &[MemoryEntry],
    query: &str,
    query_embedding: Option<&[f32]>,
    limit: usize,
) -> Vec<MemoryEntry> {
    let q_trim = query.trim().to_lowercase();
    if q_trim.is_empty() {
        return entries.iter().rev().take(limit).cloned().collect();
    }
    let q_terms: HashSet<String> = q_trim
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2)
        .map(str::to_string)
        .collect();

    let mut scored: Vec<(f32, &MemoryEntry)> = entries
        .iter()
        .filter_map(|entry| {
            let low = entry.fact.to_lowercase();
            let kw_hits = q_terms
                .iter()
                .filter(|t| low.contains(t.as_str()))
                .count() as f32;
            let kw_score = if q_terms.is_empty() {
                0.0
            } else {
                kw_hits / (q_terms.len() as f32)
            };
            let vec_score = query_embedding
                .map(|qv| cosine_sim(qv, &entry.embedding).max(0.0))
                .unwrap_or(0.0);
            let total = kw_score * 0.7 + vec_score * 0.6;
            if total > 0.05 {
                Some((total, entry))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, e)| {
            let mut copy = e.clone();
            copy.embedding.clear(); // Don't waste 2B model tokens on raw floats
            copy
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_searches_and_deletes_memories_and_flags_sensitive_facts() {
        let path = std::env::temp_dir().join(format!("ultima_mem_test_{}.json", std::process::id()));
        let _ = fs::remove_file(&path);

        let e1 = add_memory(&path, "User prefers metric units and Celsius", vec![1.0, 0.0]).unwrap();
        let e2 = add_memory(&path, "Main CAD software is FreeCAD", vec![0.0, 1.0]).unwrap();
        assert_eq!(e1.id, "mem-1");
        assert_eq!(e2.id, "mem-2");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "memory.json must be mode 0600, got {:o}", mode);
        }

        let all = load_memories(&path);
        let hits = search_memories(&all, "metric celsius", None, 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "mem-1");

        // Vector search finds semantic match even without keyword overlap
        let vec_hits = search_memories(&all, "3d modeling", Some(&[0.0, 1.0]), 5);
        assert_eq!(vec_hits[0].id, "mem-2");

        assert!(delete_memory(&path, "mem-1").unwrap());
        assert!(!delete_memory(&path, "mem-999").unwrap());
        assert_eq!(load_memories(&path).len(), 1);

        assert!(looks_sensitive_fact("My router password is hunter2"));
        assert!(looks_sensitive_fact("Email me at alex@example.com"));
        assert!(looks_sensitive_fact("Card 4111-1111-1111-1111"));
        assert!(!looks_sensitive_fact("User prefers dark frosted glass"));

        let _ = fs::remove_file(&path);
    }
}
