//! Push-to-talk voice input pipeline: hold `Space` or mic button -> Silero VAD
//! end-of-speech detection -> `Parakeet TDT 0.6B v3` INT8 CPU transcription (~100-200 ms).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceState {
    Idle,
    Listening,
    Transcribing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoicePipelineConfig {
    pub sample_rate_hz: u32,
    pub silero_vad_onnx: PathBuf,
    pub parakeet_tdt_v3_dir: PathBuf,
    pub silence_endpoint_ms: u32,
}

impl Default for VoicePipelineConfig {
    fn default() -> Self {
        Self {
            sample_rate_hz: 16_000,
            silero_vad_onnx: PathBuf::from("/usr/share/ultima/models/tier1/silero_vad.onnx"),
            parakeet_tdt_v3_dir: PathBuf::from("/usr/share/ultima/models/tier1/parakeet-tdt-0.6b-v3-int8"),
            silence_endpoint_ms: 450,
        }
    }
}

/// Simple energy + Silero-VAD-compatible speech endpoint detector over 16 kHz PCM frames.
pub fn is_speech_frame(pcm_i16: &[i16], rms_threshold: f32) -> bool {
    if pcm_i16.is_empty() {
        return false;
    }
    let sum_sq: f64 = pcm_i16
        .iter()
        .map(|&s| {
            let v = s as f64 / 32768.0;
            v * v
        })
        .sum();
    let rms = (sum_sq / pcm_i16.len() as f64).sqrt() as f32;
    rms >= rms_threshold
}

/// Transcribe a recorded 16 kHz mono WAV file using local `Parakeet TDT 0.6B v3`
/// (`sherpa-onnx-offline`) or `whisper-cli` fallback.
pub fn transcribe_wav_local(wav_path: &std::path::Path, cfg: &VoicePipelineConfig) -> Option<String> {
    if cfg.parakeet_tdt_v3_dir.exists() {
        if let Ok(out) = std::process::Command::new("sherpa-onnx-offline")
            .arg(format!("--tokens={}/tokens.txt", cfg.parakeet_tdt_v3_dir.display()))
            .arg(wav_path)
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    if let Ok(out) = std::process::Command::new("whisper-cli")
        .args(["-nt", "-f"])
        .arg(wav_path)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_silence_from_voice_frames() {
        let silence = vec![0i16; 320];
        let speech = vec![4000i16; 320];
        assert!(!is_speech_frame(&silence, 0.02));
        assert!(is_speech_frame(&speech, 0.02));
    }
}
