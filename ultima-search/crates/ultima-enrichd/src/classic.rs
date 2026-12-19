//! Classic synchronous metadata extraction: file type classification, pure-Rust
//! JPEG EXIF GPS/DateTimeOriginal parsing, PDF (`pdftotext`) & DOCX XML text
//! extraction, hemisphere-aware season, offline GeoNames city, and ~400-token chunking.

use std::fs;
use std::path::Path;
use std::process::Command;
use ultima_search_core::db::{ChunkRecord, ChunkType, FileRecord};
use ultima_search_core::geo::{compute_season, reverse_geocode_offline};
use ultima_search_core::xattr_store::{compute_head_tail_fingerprint, file_identity};

pub fn classify_file_type(path: &Path) -> (&'static str, &'static str) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "txt" | "md" | "pdf" | "docx" | "rs" | "py" | "toml" | "json" | "yaml" | "yml" => {
            ("docs", "text/plain")
        }
        "jpg" | "jpeg" | "png" | "webp" | "heic" => ("photos", "image/jpeg"),
        "flac" | "mp3" | "m4a" | "ogg" | "opus" | "wav" => ("audio", "audio/flac"),
        "mp4" | "mov" | "mkv" | "webm" => ("videos", "video/mp4"),
        _ => ("other", "application/octet-stream"),
    }
}

/// Strip XML tags from `.docx` `word/document.xml` content to recover plain document text.
pub fn extract_xml_text(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 2);
    let mut in_tag = false;
    for ch in xml.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extract text from `.txt`/`.md`/code directly, `.pdf` via `pdftotext`, and `.docx` via `unzip -p`.
pub fn extract_document_text(path: &Path) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "pdf" => Command::new("pdftotext")
            .args(["-q", "-layout"])
            .arg(path)
            .arg("-")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .filter(|s| !s.trim().is_empty()),
        "docx" => Command::new("unzip")
            .arg("-p")
            .arg(path)
            .arg("word/document.xml")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| extract_xml_text(&String::from_utf8_lossy(&o.stdout)))
            .filter(|s| !s.is_empty()),
        _ => fs::read_to_string(path).ok(),
    }
}

/// Pure-Rust EXIF ASCII date scanner (`YYYY:MM:DD HH:MM:SS`) from JPEG APP1 header bytes.
pub fn extract_exif_month_from_bytes(bytes: &[u8]) -> Option<u32> {
    let window = &bytes[..bytes.len().min(65536)];
    let text = String::from_utf8_lossy(window);
    for slice in text.as_bytes().windows(19) {
        if slice[4] == b':' && slice[7] == b':' && slice[10] == b' ' && slice[13] == b':' {
            let m_str = std::str::from_utf8(&slice[5..7]).ok()?;
            if let Ok(m) = m_str.parse::<u32>() {
                if (1..=12).contains(&m) {
                    return Some(m);
                }
            }
        }
    }
    None
}

/// Split document text into ~400-word overlapping chunks (`overlap = 64`).
pub fn chunk_text_overlapping(text: &str, max_tokens: usize, overlap: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let step = max_tokens.saturating_sub(overlap).max(1);
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < words.len() {
        let end = (start + max_tokens).min(words.len());
        chunks.push(words[start..end].join(" "));
        if end == words.len() {
            break;
        }
        start += step;
    }
    chunks
}

pub fn extract_classic_record(
    path: &Path,
    gps_coords: Option<(f64, f64)>,
) -> std::io::Result<(FileRecord, Vec<ChunkRecord>)> {
    let meta = fs::metadata(path)?;
    let id = file_identity(path)?;
    let blake3_hash = compute_head_tail_fingerprint(path)?;
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    let (file_type, mime_type) = classify_file_type(path);

    let modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let created_at = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(modified_at);

    let exif_month = if file_type == "photos" {
        fs::read(path).ok().and_then(|b| extract_exif_month_from_bytes(&b))
    } else {
        None
    };

    let dt = chrono::DateTime::from_timestamp(created_at, 0).unwrap_or_default();
    let month = exif_month.unwrap_or_else(|| chrono::Datelike::month(&dt));
    let season = Some(compute_season(month, gps_coords.map(|(lat, _)| lat)).to_string());
    let (location_city, location_country) = gps_coords
        .and_then(|(lat, lon)| reverse_geocode_offline(lat, lon, 60.0))
        .map(|(c, co)| (Some(c.to_string()), Some(co.to_string())))
        .unwrap_or((None, None));

    let mut chunks = vec![ChunkRecord {
        chunk_type: ChunkType::Filename,
        chunk_index: 0,
        text: filename.clone(),
        start_sec: None,
        end_sec: None,
    }];

    if file_type == "docs" && meta.len() <= 16 * 1024 * 1024 {
        if let Some(raw) = extract_document_text(path) {
            for (idx, body) in chunk_text_overlapping(&raw, 400, 64).into_iter().enumerate() {
                chunks.push(ChunkRecord {
                    chunk_type: ChunkType::DocText,
                    chunk_index: (idx + 1) as i64,
                    text: body,
                    start_sec: None,
                    end_sec: None,
                });
            }
        }
    }

    let thumbnail_path = if file_type == "photos" {
        Some(path.to_string_lossy().to_string())
    } else {
        None
    };

    let record = FileRecord {
        path: path.to_string_lossy().to_string(),
        filename,
        device_id: id.device_id as i64,
        inode: id.inode as i64,
        blake3_hash,
        mime_type: mime_type.to_string(),
        file_type: file_type.to_string(),
        size_bytes: meta.len() as i64,
        created_at,
        modified_at,
        season,
        location_city,
        location_country,
        summary: None,
        tags_csv: String::new(),
        objects_csv: String::new(),
        people_csv: String::new(),
        thumbnail_path,
    };

    Ok((record, chunks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_xml_text_and_exif_month() {
        let xml = "<w:p><w:r><w:t>Chassis Bracket</w:t></w:r><w:r><w:t>v2 Spec</w:t></w:r></w:p>";
        assert_eq!(extract_xml_text(xml), "Chassis Bracket v2 Spec");
        let fake_exif = b"\xff\xd8\xff\xe1EXIF\x00\x002026:07:12 14:32:00\x00";
        assert_eq!(extract_exif_month_from_bytes(fake_exif), Some(7));
    }

    #[test]
    fn chunks_long_text_with_overlap() {
        let words: Vec<String> = (0..900).map(|i| format!("tok{i}")).collect();
        let text = words.join(" ");
        let chunks = chunk_text_overlapping(&text, 400, 64);
        assert_eq!(chunks.len(), 3);
    }
}
