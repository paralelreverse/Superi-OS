// SPDX-License-Identifier: GPL-3.0-only
//! Hardware decoding preference (VA-API) and the title-bar media description
//! `1080p · 24fps · Hardware Accelerated VA-API`.

use iced_video_player::gst::prelude::*;
use iced_video_player::{Video, gst};

use crate::fl;

/// GStreamer `va` plugin video decoders (AMD/Intel Mesa through VA-API).
const VA_DECODERS: &[&str] = &[
    "vah264dec",
    "vah265dec",
    "vaav1dec",
    "vavp9dec",
    "vavp8dec",
    "vampeg2dec",
    "vavc1dec",
];
/// Above `PRIMARY` (256), so playbin picks these before software decoders.
const VA_RANK: u32 = 300;

/// Make playbin prefer the VA-API decoders. Must run before GStreamer initialises
/// (and before other threads start). `ULTIMA_PLAYER_SOFTWARE_DECODE=1` opts out.
pub fn prefer_vaapi() {
    if std::env::var_os("ULTIMA_PLAYER_SOFTWARE_DECODE").is_some_and(|v| v != "0") {
        return;
    }
    let existing = std::env::var("GST_PLUGIN_FEATURE_RANK").unwrap_or_default();
    let value = feature_rank_value(&existing);
    // SAFETY: called from `main` before the async runtime or any other thread starts.
    unsafe { std::env::set_var("GST_PLUGIN_FEATURE_RANK", value) };
}

/// Append the VA ranks to a user's `GST_PLUGIN_FEATURE_RANK`, keeping their own
/// settings for any decoder they already listed.
fn feature_rank_value(existing: &str) -> String {
    let mut entries: Vec<String> = existing
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    for name in VA_DECODERS {
        let listed = entries
            .iter()
            .any(|entry| entry.split(':').next() == Some(*name));
        if !listed {
            entries.push(format!("{name}:{VA_RANK}"));
        }
    }
    entries.join(",")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Decoder {
    VaApi,
    Nvdec,
    V4l2,
    OtherHardware,
    Software,
    #[default]
    Unknown,
}

impl Decoder {
    /// Classify a decoder element by its factory name and klass.
    pub fn classify(factory_name: &str, klass: &str) -> Self {
        if factory_name.starts_with("va") {
            // `va*` (current plugin) and `vaapi*` (legacy plugin).
            Self::VaApi
        } else if factory_name.starts_with("nv") {
            Self::Nvdec
        } else if factory_name.starts_with("v4l2") {
            Self::V4l2
        } else if klass.contains("Hardware") {
            Self::OtherHardware
        } else {
            Self::Software
        }
    }

    fn label(self) -> Option<String> {
        match self {
            Self::VaApi => Some(fl!("hw-vaapi")),
            Self::Nvdec => Some(fl!("hw-nvdec")),
            Self::V4l2 => Some(fl!("hw-v4l2")),
            Self::OtherHardware => Some(fl!("hw-other")),
            Self::Software => Some(fl!("sw-decode")),
            Self::Unknown => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaInfo {
    pub width: i32,
    pub height: i32,
    pub fps: Option<f64>,
    pub decoder: Decoder,
}

impl MediaInfo {
    pub fn probe(video: &Video) -> Self {
        let pipeline = video.pipeline();
        let mut info = MediaInfo::default();

        // Caps of the decoded video stream, before scaling for the window.
        let pad: Option<gst::Pad> = pipeline.emit_by_name("get-video-pad", &[&0i32]);
        if let Some(structure) = pad
            .and_then(|pad| pad.current_caps())
            .and_then(|caps| caps.structure(0).map(|s| s.to_owned()))
        {
            info.width = structure.get::<i32>("width").unwrap_or(0);
            info.height = structure.get::<i32>("height").unwrap_or(0);
            info.fps = structure
                .get::<gst::Fraction>("framerate")
                .ok()
                .and_then(crate::positive_framerate);
        }
        if info.fps.is_none() {
            info.fps = crate::get_framerate(video);
        }

        info.decoder = find_video_decoder(pipeline.upcast_ref::<gst::Bin>());
        info
    }

    /// `1080p · 24fps · Hardware Accelerated VA-API`; empty for audio.
    pub fn describe(&self) -> String {
        let mut parts = Vec::with_capacity(3);
        if let Some(resolution) = resolution_label(self.width, self.height) {
            parts.push(resolution);
        }
        if let Some(fps) = self.fps {
            parts.push(fps_label(fps));
        }
        if !parts.is_empty()
            && let Some(decoder) = self.decoder.label()
        {
            parts.push(decoder);
        }
        parts.join(" · ")
    }
}

fn find_video_decoder(bin: &gst::Bin) -> Decoder {
    let mut found = Decoder::Unknown;
    let mut iter = bin.iterate_recurse();
    loop {
        match iter.next() {
            Ok(Some(element)) => {
                let Some(factory) = element.factory() else {
                    continue;
                };
                let klass = factory.klass().to_string();
                if klass.contains("Decoder") && klass.contains("Video") {
                    found = Decoder::classify(&factory.name().to_string(), &klass);
                    if found != Decoder::Software {
                        return found;
                    }
                }
            }
            Ok(None) => return found,
            Err(gst::IteratorError::Resync) => {
                found = Decoder::Unknown;
                iter.resync();
            }
            Err(_) => return found,
        }
    }
}

/// `1080p` from the frame size, treating wide formats by their width
/// (1920×800 is 1080p, not 800p).
pub fn resolution_label(width: i32, height: i32) -> Option<String> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let lines = height.max(width * 9 / 16);
    let label = match lines {
        2100.. => 2160,
        1400..2100 => 1440,
        1000..1400 => 1080,
        700..1000 => 720,
        560..700 => 576,
        460..560 => 480,
        other => other,
    };
    Some(format!("{label}p"))
}

/// `24fps` for 23.976, `30fps` for 29.97, `12.5fps` otherwise.
pub fn fps_label(fps: f64) -> String {
    let rounded = fps.round();
    if (fps - rounded).abs() < 0.1 {
        format!("{rounded}fps")
    } else {
        format!("{:.1}fps", fps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_resolution() {
        assert_eq!(resolution_label(1920, 1080).as_deref(), Some("1080p"));
        assert_eq!(resolution_label(1920, 800).as_deref(), Some("1080p"));
        assert_eq!(resolution_label(3840, 2160).as_deref(), Some("2160p"));
        assert_eq!(resolution_label(1280, 720).as_deref(), Some("720p"));
        assert_eq!(resolution_label(320, 240).as_deref(), Some("240p"));
        assert_eq!(resolution_label(0, 0), None);
    }

    #[test]
    fn labels_frame_rate() {
        assert_eq!(fps_label(23.976), "24fps");
        assert_eq!(fps_label(29.97), "30fps");
        assert_eq!(fps_label(60.0), "60fps");
        assert_eq!(fps_label(12.5), "12.5fps");
    }

    #[test]
    fn classifies_decoders() {
        let hw = "Codec/Decoder/Video/Hardware";
        assert_eq!(Decoder::classify("vah264dec", hw), Decoder::VaApi);
        assert_eq!(Decoder::classify("vaapih264dec", hw), Decoder::VaApi);
        assert_eq!(Decoder::classify("nvh264dec", hw), Decoder::Nvdec);
        assert_eq!(Decoder::classify("v4l2h264dec", hw), Decoder::V4l2);
        assert_eq!(Decoder::classify("qsvh264dec", hw), Decoder::OtherHardware);
        assert_eq!(Decoder::classify("avdec_h264", "Codec/Decoder/Video"), Decoder::Software);
    }

    #[test]
    fn keeps_user_feature_ranks() {
        let value = feature_rank_value("vah264dec:NONE, avdec_h264:MAX");
        assert!(value.starts_with("vah264dec:NONE,avdec_h264:MAX,"));
        assert!(value.contains("vah265dec:300"));
        assert!(!value.contains("vah264dec:300"));
        assert_eq!(feature_rank_value("").split(',').count(), VA_DECODERS.len());
    }
}
