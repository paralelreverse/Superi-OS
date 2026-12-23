//! What the models on this PC say about a file, over the loopback address:
//! - EmbeddingGemma 2 turns photos and texts into 256 numbers; close numbers mean the same thing
//! - LFM3-VL writes two sentences about a document

use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

pub const EMBEDDING_DIM: usize = 256;

/// Loading a model from a hard disk can take minutes, see `ultima-ai-search.service`.
const PATIENCE: Duration = Duration::from_secs(400);

#[derive(Debug)]
pub enum Trouble {
    /// The model does not answer; the file can be tried again later.
    NotThere(String),
    /// The model does not want this file.
    Refused(String),
}

/// Truncate an embedding vector to 256d Matryoshka dimensions and L2-normalize it.
pub fn normalize_and_truncate_256d(mut vec: Vec<f32>) -> Vec<f32> {
    vec.truncate(EMBEDDING_DIM);
    let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut vec {
            *x /= norm;
        }
    }
    vec
}

async fn ask(url: String, body: Option<Value>) -> Result<Value, Trouble> {
    let not_there = |e: reqwest::Error| Trouble::NotThere(e.to_string());
    let client = reqwest::Client::builder().timeout(PATIENCE).build().map_err(not_there)?;
    let request = match body {
        Some(b) => client.post(url).json(&b),
        None => client.get(url),
    };
    let answer = request.send().await.map_err(not_there)?;
    let status = answer.status();
    let text = answer.text().await.map_err(not_there)?;
    if !status.is_success() {
        return Err(Trouble::Refused(format!("{status}: {}", text.chars().take(200).collect::<String>())));
    }
    serde_json::from_str(&text).map_err(|e| Trouble::Refused(e.to_string()))
}

/// The numbers out of either form of answer: `{"data": [{"embedding": [..]}]}` or `[{"embedding": [[..]]}]`.
fn numbers(answer: &Value) -> Result<Vec<f32>, Trouble> {
    let first = answer.get("data").unwrap_or(answer).get(0).and_then(|d| d.get("embedding"));
    let list = first.map(|e| e.get(0).filter(|x| x.is_array()).unwrap_or(e));
    let v: Vec<f32> = list
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_f64().map(|x| x as f32)).collect())
        .unwrap_or_default();
    if v.len() < EMBEDDING_DIM {
        return Err(Trouble::Refused("no numbers in the answer".into()));
    }
    Ok(normalize_and_truncate_256d(v))
}

pub async fn meaning_of_text(endpoint: &str, name: &str, text: &str) -> Result<Vec<f32>, Trouble> {
    let model = std::env::var("ULTIMA_EMBED_MODEL").unwrap_or_else(|_| "embeddinggemma-2".into());
    // The words in front are how this model was taught to tell documents from questions.
    let input = format!("title: {name} | text: {}", text.chars().take(2000).collect::<String>());
    numbers(&ask(format!("{endpoint}/v1/embeddings"), Some(json!({"model": model, "input": input}))).await?)
}

/// `jpeg` is a small copy of the photo.
pub async fn meaning_of_photo(endpoint: &str, jpeg: &[u8]) -> Result<Vec<f32>, Trouble> {
    // The word that stands for a picture is a different one each time the server starts.
    let about = ask(format!("{endpoint}/props"), None).await?;
    let mark = about.get("media_marker").and_then(Value::as_str).unwrap_or("<__media__>");
    let input = json!({"prompt_string": mark, "multimodal_data": [base64(jpeg)]});
    numbers(&ask(format!("{endpoint}/embeddings"), Some(json!({"input": input}))).await?)
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let n = (part[0] as u32) << 16 | (*part.get(1).unwrap_or(&0) as u32) << 8 | *part.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= part.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Two sentences about a document, in its own language.
pub async fn summary_of(endpoint: &str, path: &Path, text: &str) -> Result<String, Trouble> {
    let model = std::env::var("ULTIMA_SUMMARY_MODEL").unwrap_or_else(|_| "lfm3-vl".into());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let answer = ask(format!("{endpoint}/v1/chat/completions"), Some(json!({
        "model": model,
        "max_tokens": 120,
        "temperature": 0.1,
        "messages": [
            {"role": "system", "content": "Say in one or two short sentences what this document is about, in the language of the document. Plain text only."},
            {"role": "user", "content": format!("File: {name}\n\n{}", text.chars().take(3500).collect::<String>())},
        ],
    }))).await?;
    let said = answer["choices"][0]["message"]["content"].as_str().unwrap_or_default().trim().to_string();
    if said.is_empty() { Err(Trouble::Refused("empty answer".into())) } else { Ok(said) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_to_256d_and_l2_normalizes() {
        let norm = normalize_and_truncate_256d(vec![3.0f32, 4.0, 0.0]);
        assert!((norm[0] - 0.6).abs() < 1e-5 && (norm[1] - 0.8).abs() < 1e-5);
        let trunc = normalize_and_truncate_256d(vec![1.0f32; 512]);
        assert_eq!(trunc.len(), EMBEDDING_DIM);
        assert!((trunc.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn reads_both_forms_of_answers() {
        let v = vec![1.0; 768];
        assert_eq!(numbers(&json!({"data": [{"embedding": v}]})).unwrap().len(), 256);
        assert_eq!(numbers(&json!([{"index": 0, "embedding": [v]}])).unwrap().len(), 256);
        assert!(numbers(&json!({"error": "no"})).is_err());
    }

    #[test]
    fn writes_base64() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b""), "");
    }
}
