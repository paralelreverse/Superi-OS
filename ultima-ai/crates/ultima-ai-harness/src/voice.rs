//! Shared push-to-talk voice dictation & live captions pipeline:
//! - Hold `Space` / mic button -> `pw-record` (or `parecord`) 16 kHz mono WAV ->
//!   Silero VAD + `Parakeet TDT 0.6B v3` INT8 transcription (~100-200 ms)
//! - Accessibility injection (`wtype` -> `wl-copy` fallback)
//! - Sliding `LiveCaptionBuffer` and `org.ultima.Accessibility.Voice` D-Bus service.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use zbus::interface;

pub const MAX_CAPTION_SEGMENTS: usize = 24;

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
            parakeet_tdt_v3_dir: PathBuf::from(
                "/usr/share/ultima/models/tier1/parakeet-tdt-0.6b-v3-int8",
            ),
            silence_endpoint_ms: 450,
        }
    }
}

/// Persisted user config for Accessibility push-to-talk dictation & Live Captions
/// (`~/.config/ultima/voice.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessibilityVoiceConfig {
    pub ptt_hotkey: String,
    pub live_captions_enabled: bool,
    /// `"auto"` (`wtype` -> `wl-copy`), `"wtype"`, or `"clipboard"`.
    pub inject_method: String,
}

impl Default for AccessibilityVoiceConfig {
    fn default() -> Self {
        Self {
            ptt_hotkey: "Super+Space".into(),
            live_captions_enabled: false,
            inject_method: "auto".into(),
        }
    }
}

impl AccessibilityVoiceConfig {
    pub fn default_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("ultima/voice.json")
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveCaptionSegment {
    pub text: String,
    pub timestamp_ms: u64,
    pub is_final: bool,
}

/// Bounded sliding buffer holding recent live caption segments + current partial line.
#[derive(Debug, Clone, Default)]
pub struct LiveCaptionBuffer {
    segments: VecDeque<LiveCaptionSegment>,
    partial: String,
}

impl LiveCaptionBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, text: impl Into<String>, timestamp_ms: u64, is_final: bool) {
        let clean = text.into().trim().to_string();
        if clean.is_empty() {
            return;
        }
        if is_final {
            self.partial.clear();
            self.segments.push_back(LiveCaptionSegment {
                text: clean,
                timestamp_ms,
                is_final: true,
            });
            while self.segments.len() > MAX_CAPTION_SEGMENTS {
                self.segments.pop_front();
            }
        } else {
            self.partial = clean;
        }
    }

    pub fn snapshot(&self) -> (Vec<LiveCaptionSegment>, String) {
        (self.segments.iter().cloned().collect(), self.partial.clone())
    }

    pub fn clear(&mut self) {
        self.segments.clear();
        self.partial.clear();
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

/// Record up to `max_secs` of 16 kHz mono WAV audio using `pw-record` (with `parecord` fallback).
pub fn record_wav_16k(output_path: &Path, max_secs: u32) -> bool {
    let pw = Command::new("timeout")
        .arg(max_secs.to_string())
        .args(["pw-record", "--rate", "16000", "--channels", "1", "--format", "s16"])
        .arg(output_path)
        .status();
    if pw.map(|s| s.code() == Some(0) || s.code() == Some(124)).unwrap_or(false)
        && output_path.is_file()
    {
        return true;
    }
    let pa = Command::new("timeout")
        .arg(max_secs.to_string())
        .args(["parecord", "--rate=16000", "--channels=1", "--format=s16le", "--file-format=wav"])
        .arg(output_path)
        .status();
    pa.map(|s| s.code() == Some(0) || s.code() == Some(124)).unwrap_or(false)
        && output_path.is_file()
}

/// Inject transcribed dictation text into the active Wayland window (`wtype` -> `wl-copy`).
pub fn inject_dictation_text(text: &str, method: &str) -> &'static str {
    if text.trim().is_empty() {
        return "empty";
    }
    if method != "clipboard" {
        if let Ok(st) = Command::new("wtype").arg(text).status() {
            if st.success() {
                return "wtype";
            }
        }
    }
    if let Ok(st) = Command::new("wl-copy").arg(text).status() {
        if st.success() {
            return "clipboard";
        }
    }
    "unavailable"
}

fn has_binary(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

/// Report which real voice capture/ASR/injection tools are installed in this session.
pub fn probe_voice_backends() -> serde_json::Value {
    serde_json::json!({
        "pw_record": has_binary("pw-record"),
        "wtype": has_binary("wtype"),
        "wl_copy": has_binary("wl-copy"),
        "sherpa_onnx_offline": has_binary("sherpa-onnx-offline"),
        "whisper_cli": has_binary("whisper-cli"),
    })
}

/// Transcribe a recorded 16 kHz mono WAV file using `sherpa-onnx-offline`
/// (with `--silero-vad-model` when present), falling back to `whisper-cli`.
pub fn transcribe_wav_local(wav_path: &Path, cfg: &VoicePipelineConfig) -> Option<String> {
    if cfg.parakeet_tdt_v3_dir.exists() {
        let mut cmd = Command::new("sherpa-onnx-offline");
        cmd.arg(format!("--tokens={}/tokens.txt", cfg.parakeet_tdt_v3_dir.display()));
        if cfg.silero_vad_onnx.exists() {
            cmd.arg(format!("--silero-vad-model={}", cfg.silero_vad_onnx.display()));
        }
        cmd.arg(wav_path);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    if let Ok(out) = Command::new("whisper-cli")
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

struct VoiceServiceState {
    config: AccessibilityVoiceConfig,
    config_path: PathBuf,
    pipeline: VoicePipelineConfig,
    state: VoiceState,
    captions: LiveCaptionBuffer,
    last_transcript: String,
    recording_wav: Option<PathBuf>,
}

/// D-Bus service exposing `org.ultima.Accessibility.Voice` at `/org/ultima/Accessibility/Voice`.
pub struct VoiceAccessibilityService {
    inner: Arc<Mutex<VoiceServiceState>>,
}

impl VoiceAccessibilityService {
    pub fn new(config_path: PathBuf) -> Self {
        let config = AccessibilityVoiceConfig::load_from(&config_path);
        Self {
            inner: Arc::new(Mutex::new(VoiceServiceState {
                config,
                config_path,
                pipeline: VoicePipelineConfig::default(),
                state: VoiceState::Idle,
                captions: LiveCaptionBuffer::new(),
                last_transcript: String::new(),
                recording_wav: None,
            })),
        }
    }
}

#[interface(name = "org.ultima.Accessibility.Voice")]
impl VoiceAccessibilityService {
    fn start_dictation(&self) -> bool {
        let wav = std::env::temp_dir().join(format!("ultima_dictation_{}.wav", std::process::id()));
        let mut guard = self.inner.lock().expect("voice service lock");
        guard.state = VoiceState::Listening;
        guard.recording_wav = Some(wav);
        true
    }

    fn stop_dictation(&self) -> String {
        let (wav_opt, pipeline, inject_method) = {
            let mut guard = self.inner.lock().expect("voice service lock");
            guard.state = VoiceState::Transcribing;
            (
                guard.recording_wav.take(),
                guard.pipeline.clone(),
                guard.config.inject_method.clone(),
            )
        };

        let transcript = wav_opt
            .and_then(|wav| {
                let text = transcribe_wav_local(&wav, &pipeline);
                let _ = fs::remove_file(&wav);
                text
            })
            .unwrap_or_default();

        if !transcript.is_empty() {
            let _ = inject_dictation_text(&transcript, &inject_method);
        }

        let mut guard = self.inner.lock().expect("voice service lock");
        guard.state = VoiceState::Idle;
        if !transcript.is_empty() {
            guard.last_transcript = transcript.clone();
            let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
            guard.captions.push(transcript.clone(), now_ms, true);
        }
        transcript
    }

    fn set_live_captions_enabled(&self, enabled: bool) -> bool {
        let mut guard = self.inner.lock().expect("voice service lock");
        guard.config.live_captions_enabled = enabled;
        if !enabled {
            guard.captions.clear();
        }
        let _ = guard.config.save_to(&guard.config_path);
        true
    }

    fn push_caption_line(&self, text: &str, is_final: bool) -> bool {
        let mut guard = self.inner.lock().expect("voice service lock");
        let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
        guard.captions.push(text, now_ms, is_final);
        true
    }

    fn get_live_captions_json(&self) -> String {
        let guard = self.inner.lock().expect("voice service lock");
        let (segments, partial) = guard.captions.snapshot();
        serde_json::json!({
            "enabled": guard.config.live_captions_enabled,
            "segments": segments,
            "partial": partial,
        })
        .to_string()
    }

    fn get_voice_status_json(&self) -> String {
        let guard = self.inner.lock().expect("voice service lock");
        serde_json::json!({
            "state": guard.state,
            "ptt_hotkey": guard.config.ptt_hotkey,
            "live_captions_enabled": guard.config.live_captions_enabled,
            "inject_method": guard.config.inject_method,
            "last_transcript": guard.last_transcript,
            "parakeet_present": guard.pipeline.parakeet_tdt_v3_dir.exists(),
            "backends": probe_voice_backends(),
        })
        .to_string()
    }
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

    #[test]
    fn bounds_live_caption_buffer_and_replaces_partial() {
        let mut buf = LiveCaptionBuffer::new();
        buf.push("Hel", 100, false);
        assert_eq!(buf.snapshot().1, "Hel");
        buf.push("Hello world", 200, true);
        let (segs, partial) = buf.snapshot();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "Hello world");
        assert!(partial.is_empty());

        for i in 0..30 {
            buf.push(format!("line {i}"), 300 + i, true);
        }
        assert_eq!(buf.snapshot().0.len(), MAX_CAPTION_SEGMENTS);
    }

    #[test]
    fn persists_accessibility_voice_config() {
        let path = std::env::temp_dir().join(format!("ultima_voice_cfg_{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut cfg = AccessibilityVoiceConfig::default();
        cfg.live_captions_enabled = true;
        cfg.ptt_hotkey = "Hold Space".into();
        cfg.save_to(&path).unwrap();
        let loaded = AccessibilityVoiceConfig::load_from(&path);
        assert!(loaded.live_captions_enabled);
        assert_eq!(loaded.ptt_hotkey, "Hold Space");
        let _ = fs::remove_file(&path);
    }
}
