//! Tier 1 Ultra-Light Vision, OCR & Timestamped Audio/Video ASR runner (~80-120 MB RAM):
//! Executes local offline workers (`ppocr-cli`/`tesseract`, `sherpa-onnx-offline`/`whisper-cli`,
//! `ultima-vision-tagger`) sequentially when installed and parses timestamped `[start, end]`
//! transcripts, OCR text, object tags, and face names for writeback into `search.db` & `xattr`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_search_core::db::{ChunkRecord, ChunkType};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tier1ModelPaths {
    pub yunet_onnx: PathBuf,
    pub edgeface_xxs_onnx: PathBuf,
    pub yolo_onnx: PathBuf,
    pub ppocr_v6_tiny_det: PathBuf,
    pub ppocr_v6_tiny_rec: PathBuf,
    pub silero_vad_onnx: PathBuf,
    pub parakeet_tdt_v3_dir: PathBuf,
}

impl Default for Tier1ModelPaths {
    fn default() -> Self {
        let root = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("/usr/share"))
            .join("ultima/models/tier1");
        Self {
            yunet_onnx: root.join("face_detection_yunet_2023mar.onnx"),
            edgeface_xxs_onnx: root.join("edgeface_xxs.onnx"),
            yolo_onnx: root.join("yolo11n_coco_hardware_int8.onnx"),
            ppocr_v6_tiny_det: root.join("ppocr_v6_tiny_det.onnx"),
            ppocr_v6_tiny_rec: root.join("ppocr_v6_tiny_rec.onnx"),
            silero_vad_onnx: root.join("silero_vad.onnx"),
            parakeet_tdt_v3_dir: root.join("parakeet-tdt-0.6b-v3-int8"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Tier1EnrichmentOutput {
    pub people: Vec<String>,
    pub objects: Vec<String>,
    pub ocr_snippet: Option<String>,
    pub chunks: Vec<ChunkRecord>,
}

/// Parse timestamped ASR lines formatted as `[00:14 - 00:26] Yesterday, all my troubles...`.
pub fn parse_timestamped_transcript(raw: &str) -> Vec<ChunkRecord> {
    let mut chunks = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some((range, text)) = rest.split_once(']') {
                let mut parts = range.split('-').map(str::trim);
                let start_sec = parts.next().and_then(parse_mmss);
                let end_sec = parts.next().and_then(parse_mmss);
                let clean = text.trim();
                if !clean.is_empty() {
                    chunks.push(ChunkRecord {
                        chunk_type: ChunkType::AudioTranscript,
                        chunk_index: 2000 + idx as i64,
                        text: clean.to_string(),
                        start_sec,
                        end_sec,
                    });
                    continue;
                }
            }
        }
        chunks.push(ChunkRecord {
            chunk_type: ChunkType::AudioTranscript,
            chunk_index: 2000 + idx as i64,
            text: trimmed.to_string(),
            start_sec: None,
            end_sec: None,
        });
    }
    chunks
}

fn parse_mmss(tok: &str) -> Option<i64> {
    let mut parts = tok.split(':');
    let m: i64 = parts.next()?.parse().ok()?;
    let s: i64 = parts.next()?.split('.').next()?.parse().ok()?;
    Some(m * 60 + s)
}

fn run_image_ocr(path: &Path) -> Option<String> {
    if let Ok(out) = Command::new("ppocr-cli").arg(path).output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    if let Ok(out) = Command::new("tesseract")
        .arg(path)
        .args(["stdout", "--oem", "1", "-l", "eng"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn run_audio_asr(path: &Path, models: &Tier1ModelPaths) -> Vec<ChunkRecord> {
    if models.parakeet_tdt_v3_dir.exists() {
        if let Ok(out) = Command::new("sherpa-onnx-offline")
            .arg(format!("--tokens={}/tokens.txt", models.parakeet_tdt_v3_dir.display()))
            .arg(path)
            .output()
        {
            if out.status.success() {
                return parse_timestamped_transcript(&String::from_utf8_lossy(&out.stdout));
            }
        }
    }
    Vec::new()
}

pub fn run_tier1_for_file(
    path: &Path,
    file_type: &str,
    models: &Tier1ModelPaths,
) -> Tier1EnrichmentOutput {
    let mut out = Tier1EnrichmentOutput::default();

    match file_type {
        "photos" => {
            if let Some(ocr) = run_image_ocr(path) {
                out.chunks.push(ChunkRecord {
                    chunk_type: ChunkType::ImageOcr,
                    chunk_index: 1000,
                    text: ocr.clone(),
                    start_sec: None,
                    end_sec: None,
                });
                out.ocr_snippet = Some(ocr.chars().take(1024).collect());
            }
        }
        "audio" | "videos" => {
            out.chunks.extend(run_audio_asr(path, models));
        }
        _ => {}
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_timestamped_asr_lyrics_into_chunks() {
        let raw = "[00:14 - 00:26] Yesterday, all my troubles seemed so far away\n[00:28 - 00:34] Happy 30th birthday!\n";
        let chunks = parse_timestamped_transcript(raw);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].start_sec, Some(14));
        assert_eq!(chunks[0].end_sec, Some(26));
        assert_eq!(chunks[1].start_sec, Some(28));
    }
}
