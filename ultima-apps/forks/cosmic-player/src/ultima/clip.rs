// SPDX-License-Identifier: GPL-3.0-only
//! Export Clip: re-encode one chapter to WebM (VP8 + Opus, which stock Fedora
//! GStreamer ships) next to the source file, or in `~/Videos` if that folder is
//! not writable.

use iced_video_player::gst;
use iced_video_player::gst::prelude::*;
use std::path::{Path, PathBuf};

use super::timeline::format_timestamp;

/// `birthday.mp4`, 12 s – 28 s → `birthday clip 0m12s-0m28s.webm`.
pub fn clip_file_name(source: &Path, start: f64, end: f64) -> String {
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "clip".into());
    let stamp = |secs: f64| format_timestamp(secs).replace(':', "m") + "s";
    format!("{stem} clip {}-{}.webm", stamp(start), stamp(end))
}

fn output_path(source: &Path, start: f64, end: f64) -> PathBuf {
    let name = clip_file_name(source, start, end);
    let beside = source.parent().map(|dir| dir.join(&name));
    if let Some(path) = beside.filter(|path| {
        path.parent().is_some_and(|dir| {
            std::fs::metadata(dir).is_ok_and(|meta| !meta.permissions().readonly())
        })
    }) {
        return path;
    }
    let videos = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Videos"))
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&videos);
    videos.join(name)
}

fn launch_line(uri: &str, out: &Path, with_audio: bool) -> String {
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut line = format!(
        "uridecodebin uri=\"{}\" name=d \
         webmmux name=m ! filesink location=\"{}\" \
         d. ! queue ! videoconvert ! vp8enc deadline=1 cpu-used=4 target-bitrate=6000000 ! queue ! m.",
        quote(uri),
        quote(&out.to_string_lossy()),
    );
    if with_audio {
        line.push_str(" d. ! queue ! audioconvert ! audioresample ! opusenc ! queue ! m.");
    }
    line
}

/// Blocking: encode `[start, end)` of `uri` and return the written file.
pub fn export(
    uri: &url::Url,
    source: &Path,
    start: f64,
    end: f64,
    with_audio: bool,
) -> Result<PathBuf, String> {
    gst::init().map_err(|err| err.to_string())?;
    let out = output_path(source, start, end);
    let pipeline = gst::parse::launch(&launch_line(uri.as_str(), &out, with_audio))
        .map_err(|err| err.to_string())?;
    let result = run(&pipeline, start, end);
    let _ = pipeline.set_state(gst::State::Null);
    match result {
        Ok(()) => Ok(out),
        Err(err) => {
            let _ = std::fs::remove_file(&out);
            Err(err)
        }
    }
}

fn run(pipeline: &gst::Element, start: f64, end: f64) -> Result<(), String> {
    let bus = pipeline.bus().ok_or("pipeline has no bus")?;
    let wait = |types: &[gst::MessageType], secs: u64| -> Result<(), String> {
        let mut want: Vec<gst::MessageType> = types.to_vec();
        want.push(gst::MessageType::Error);
        match bus.timed_pop_filtered(gst::ClockTime::from_seconds(secs), &want) {
            Some(msg) => match msg.view() {
                gst::MessageView::Error(err) => Err(err.error().to_string()),
                _ => Ok(()),
            },
            None => Err("timed out".into()),
        }
    };

    pipeline
        .set_state(gst::State::Paused)
        .map_err(|err| err.to_string())?;
    wait(&[gst::MessageType::AsyncDone], 20)?;

    pipeline
        .seek(
            1.0,
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            gst::ClockTime::from_mseconds((start * 1000.0) as u64),
            gst::SeekType::Set,
            gst::ClockTime::from_mseconds((end * 1000.0) as u64),
        )
        .map_err(|err| err.to_string())?;
    pipeline
        .set_state(gst::State::Playing)
        .map_err(|err| err.to_string())?;
    // Encoding runs faster than real time on any recent machine; allow 4× plus slack.
    let budget = ((end - start).max(1.0) * 4.0) as u64 + 30;
    wait(&[gst::MessageType::Eos], budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_clips_after_the_source_and_range() {
        assert_eq!(
            clip_file_name(Path::new("/home/alex/Videos/birthday.mp4"), 12.0, 28.0),
            "birthday clip 0m12s-0m28s.webm"
        );
    }

    #[test]
    fn audio_branch_is_optional() {
        let out = Path::new("/tmp/out.webm");
        assert!(!launch_line("file:///a.mp4", out, false).contains("opusenc"));
        assert!(launch_line("file:///a.mp4", out, true).contains("opusenc"));
    }
}
