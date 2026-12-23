//! Shared push-to-talk voice dictation & live captions pipeline:
//! - Hold `Space` / mic button -> `pw-record` -> `ultima-transcribe` (Whisper, any language)
//! - Accessibility injection (`wtype` -> `wl-copy` fallback)
//! - Sliding `LiveCaptionBuffer` and `org.ultima.Accessibility.Voice` D-Bus service.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use zbus::interface;

pub const MAX_CAPTION_SEGMENTS: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceState {
    Idle,
    Listening,
    Transcribing,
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
        "transcribe": has_binary("ultima-transcribe") && has_binary("whisper-cli"),
    })
}

/// Text of a recorded 16 kHz mono WAV file, in whatever language was spoken.
pub fn transcribe_wav_local(wav_path: &Path) -> Option<String> {
    let out = Command::new("ultima-transcribe").arg(wav_path).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// Records from the microphone until it is stopped, at most two minutes.
fn start_recording(wav: &Path) -> Option<Child> {
    let _ = fs::remove_file(wav);
    Command::new("timeout")
        .args(["--signal=INT", "120", "pw-record", "--rate", "16000", "--channels", "1", "--format", "s16"])
        .arg(wav)
        .stdin(Stdio::null())
        .spawn()
        .ok()
}

/// Ends it the way Ctrl+C would, so that the file is complete.
fn stop_recording(mut child: Child) {
    let _ = Command::new("kill").args(["-INT", &child.id().to_string()]).status();
    let _ = child.wait();
}

struct VoiceServiceState {
    config: AccessibilityVoiceConfig,
    config_path: PathBuf,
    state: VoiceState,
    captions: LiveCaptionBuffer,
    last_transcript: String,
    recording: Option<(Child, PathBuf)>,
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
                state: VoiceState::Idle,
                captions: LiveCaptionBuffer::new(),
                last_transcript: String::new(),
                recording: None,
            })),
        }
    }

    /// Ends the recording and gives back what was said. `type_it` also types it into the active window.
    fn finish_dictation(&self, type_it: bool) -> String {
        let (recording, inject_method) = {
            let mut guard = self.inner.lock().expect("voice service lock");
            guard.state = VoiceState::Transcribing;
            (guard.recording.take(), guard.config.inject_method.clone())
        };

        let transcript = recording
            .and_then(|(child, wav)| {
                stop_recording(child);
                let text = transcribe_wav_local(&wav);
                let _ = fs::remove_file(&wav);
                text
            })
            .unwrap_or_default();

        if type_it && !transcript.is_empty() {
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
}

#[interface(name = "org.ultima.Accessibility.Voice")]
impl VoiceAccessibilityService {
    /// False when AI is off on this PC, or there is no microphone.
    fn start_dictation(&self) -> bool {
        if !Command::new("ultima-ai-allowed").status().is_ok_and(|s| s.success()) {
            return false;
        }
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let wav = dir.join(format!("ultima_dictation_{}.wav", std::process::id()));
        let mut guard = self.inner.lock().expect("voice service lock");
        if let Some((child, _)) = guard.recording.take() {
            stop_recording(child);
        }
        guard.recording = start_recording(&wav).map(|child| (child, wav));
        let started = guard.recording.is_some();
        guard.state = if started { VoiceState::Listening } else { VoiceState::Idle };
        started
    }

    /// Types what was said into the active window, and returns it.
    fn stop_dictation(&self) -> String {
        self.finish_dictation(true)
    }

    /// Only returns what was said, for apps that put it into their own field.
    fn stop_and_return(&self) -> String {
        self.finish_dictation(false)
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
