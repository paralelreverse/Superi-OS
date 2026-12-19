//! Tier 2 Optional Plugged-In / Parallel Mode:
//! - `EmbeddingGemma 2` (270M text + 170M vision + 300M audio → 256d Matryoshka vectors)
//! - Rare Document Summaries via local `LFM3-VL` (`--reasoning off`) ONLY for edited text docs
//!   after 30s save debounce + blake3 hash change.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const EMBEDDING_DIM: usize = 256;

#[derive(Debug, Serialize)]
struct SummaryRequest {
    model: String,
    messages: Vec<ChatMessage>,
    max_tokens: u32,
    temperature: f32,
    reasoning: bool,
}

#[derive(Debug, Serialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct SummaryResponse {
    choices: Vec<SummaryChoice>,
}

#[derive(Debug, Deserialize)]
struct SummaryChoice {
    message: SummaryContent,
}

#[derive(Debug, Deserialize)]
struct SummaryContent {
    content: String,
}

/// Request a concise 2-3 sentence `user.ultima.summary` from local `LFM3-VL`
/// (`--reasoning off`) over the loopback OpenAI-compatible endpoint.
pub async fn generate_doc_summary(
    endpoint_url: &str,
    path: &Path,
    excerpt: &str,
) -> Option<String> {
    if excerpt.trim().is_empty() {
        return None;
    }
    let clipped: String = excerpt.chars().take(3500).collect();
    let req = SummaryRequest {
        model: "lfm3-vl".into(),
        messages: vec![
            ChatMessage {
                role: "system".into(),
                content: "Summarize this document in 2 concise sentences for local desktop search metadata. Output plain text only.".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: format!("File: {}\n\n{}", path.display(), clipped),
            },
        ],
        max_tokens: 96,
        temperature: 0.1,
        reasoning: false,
    };

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .ok()?;
    let resp = client
        .post(format!("{endpoint_url}/v1/chat/completions"))
        .json(&req)
        .send()
        .await
        .ok()?;
    let parsed: SummaryResponse = resp.json().await.ok()?;
    parsed
        .choices
        .first()
        .map(|c| c.message.content.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[derive(Debug, Serialize)]
struct EmbeddingRequest<'a> {
    model: &'a str,
    input: &'a str,
}

#[derive(Debug, Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingItem {
    embedding: Vec<f32>,
}

/// Request a 256d Matryoshka L2-normalized vector from local `EmbeddingGemma 2` endpoint.
pub async fn generate_embedding_256d(endpoint_url: &str, text: &str) -> Option<Vec<f32>> {
    if text.trim().is_empty() {
        return None;
    }
    let clipped: String = text.chars().take(2000).collect();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .ok()?;
    let resp = client
        .post(format!("{endpoint_url}/v1/embeddings"))
        .json(&EmbeddingRequest {
            model: "embeddinggemma-2",
            input: &clipped,
        })
        .send()
        .await
        .ok()?;
    let parsed: EmbeddingResponse = resp.json().await.ok()?;
    let mut vec = parsed.data.into_iter().next()?.embedding;
    vec.truncate(EMBEDDING_DIM);
    let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut vec {
            *x /= norm;
        }
    }
    Some(vec)
}
