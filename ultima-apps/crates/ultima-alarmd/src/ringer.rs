//! Plays the alarm sound in a loop while something rings.
//!
//! The built-in sound is generated at start-up (a short four-beep pattern), so the daemon
//! needs no sound theme. An alarm's `ringtone` path, when it exists, plays instead.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const SAMPLE_RATE: u32 = 22_050;
const PLAYERS: [&str; 3] = ["pw-play", "paplay", "aplay"];

#[derive(Default)]
pub struct Ringer {
    child: Option<Child>,
    playing: Option<PathBuf>,
    builtin: Option<PathBuf>,
    unavailable: bool,
}

impl Ringer {
    /// Keeps `ringtone` (or the built-in sound) playing; call it again regularly to loop.
    pub fn ring(&mut self, ringtone: &str) {
        if self.unavailable {
            return;
        }
        let wanted = match self.sound_for(ringtone) {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!(%error, "cannot prepare the alarm sound");
                self.unavailable = true;
                return;
            }
        };
        if self.playing.as_ref() != Some(&wanted) {
            self.stop();
        }
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => return,
                Ok(Some(_)) | Err(_) => self.child = None,
            }
        }
        for program in PLAYERS {
            match Command::new(program)
                .arg(&wanted)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => {
                    self.child = Some(child);
                    self.playing = Some(wanted);
                    return;
                }
                Err(error) => tracing::debug!(%error, program, "audio player unavailable"),
            }
        }
        tracing::warn!("no audio player (pw-play, paplay, aplay) found: alarms ring silently");
        self.unavailable = true;
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.playing = None;
    }

    fn sound_for(&mut self, ringtone: &str) -> std::io::Result<PathBuf> {
        if !ringtone.is_empty() && Path::new(ringtone).is_file() {
            return Ok(PathBuf::from(ringtone));
        }
        if let Some(path) = &self.builtin {
            if path.is_file() {
                return Ok(path.clone());
            }
        }
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join("ultima-alarmd");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("alarm.wav");
        std::fs::write(&path, builtin_alarm_wav())?;
        self.builtin = Some(path.clone());
        Ok(path)
    }
}

impl Drop for Ringer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A 16-bit mono WAV: four 880 Hz beeps, then a pause (about 1.4 s; it loops).
#[must_use]
pub fn builtin_alarm_wav() -> Vec<u8> {
    let rate = SAMPLE_RATE as usize;
    let beep = rate * 12 / 100;
    let gap = rate * 8 / 100;
    let pause = rate * 60 / 100;
    let fade = rate / 200;
    let mut samples: Vec<i16> = Vec::with_capacity(4 * (beep + gap) + pause);
    for _ in 0..4 {
        for n in 0..beep {
            let envelope = (n.min(beep - 1 - n) as f32 / fade as f32).min(1.0);
            let phase = 2.0 * std::f32::consts::PI * 880.0 * n as f32 / SAMPLE_RATE as f32;
            samples.push((phase.sin() * envelope * 0.6 * f32::from(i16::MAX)) as i16);
        }
        samples.extend(std::iter::repeat(0).take(gap));
    }
    samples.extend(std::iter::repeat(0).take(pause));

    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_sound_is_a_valid_pcm_wav() {
        let wav = builtin_alarm_wav();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + data_len);
        let seconds = data_len as f32 / (SAMPLE_RATE as f32 * 2.0);
        assert!((1.0..2.0).contains(&seconds));
    }
}
