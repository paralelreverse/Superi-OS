//! Audio playback with a GStreamer `playbin`. The app polls the bus on its UI tick, so no
//! GLib main loop is needed.

use gstreamer as gst;
use gst::prelude::*;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    EndOfStream,
    Error(String),
}

pub struct Player {
    playbin: gst::Element,
    bus: gst::Bus,
    /// A seek asked for before the pipeline could take it (just after loading).
    pending_seek_ms: Option<u64>,
    playing: bool,
    loaded: bool,
}

impl Player {
    pub fn new() -> Result<Self, String> {
        gst::init().map_err(|e| format!("GStreamer init failed: {e}"))?;
        let playbin = gst::ElementFactory::make("playbin")
            .name("ultima-music")
            .build()
            .map_err(|e| format!("GStreamer playbin unavailable: {e}"))?;
        // Audio only: never build a video branch for files with an attached cover stream.
        playbin.set_property_from_str("flags", "audio+soft-volume");
        let bus = playbin.bus().ok_or("playbin has no bus")?;
        Ok(Self { playbin, bus, pending_seek_ms: None, playing: false, loaded: false })
    }

    /// Load a file and start playing it, optionally from `start_ms`.
    pub fn load(&mut self, path: &Path, start_ms: u64) -> Result<(), String> {
        let uri = gst::glib::filename_to_uri(path, None).map_err(|e| e.to_string())?;
        let _ = self.playbin.set_state(gst::State::Null);
        self.playbin.set_property("uri", uri.as_str());
        self.pending_seek_ms = (start_ms > 0).then_some(start_ms);
        self.loaded = true;
        self.playing = true;
        self.playbin
            .set_state(gst::State::Playing)
            .map(|_| ())
            .map_err(|e| format!("cannot play {}: {e}", path.display()))
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn is_playing(&self) -> bool {
        self.loaded && self.playing
    }

    pub fn play(&mut self) {
        if self.loaded {
            self.playing = true;
            let _ = self.playbin.set_state(gst::State::Playing);
        }
    }

    pub fn pause(&mut self) {
        if self.loaded {
            self.playing = false;
            let _ = self.playbin.set_state(gst::State::Paused);
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.loaded = false;
        self.pending_seek_ms = None;
        let _ = self.playbin.set_state(gst::State::Null);
    }

    pub fn seek(&mut self, ms: u64) {
        if !self.loaded {
            return;
        }
        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT;
        if self
            .playbin
            .seek_simple(flags, gst::ClockTime::from_mseconds(ms))
            .is_err()
        {
            self.pending_seek_ms = Some(ms);
        }
    }

    pub fn position_ms(&self) -> Option<u64> {
        self.playbin
            .query_position::<gst::ClockTime>()
            .map(|t| t.mseconds())
    }

    pub fn duration_ms(&self) -> Option<u64> {
        self.playbin
            .query_duration::<gst::ClockTime>()
            .map(|t| t.mseconds())
            .filter(|d| *d > 0)
    }

    /// Linear volume, 0.0–1.0.
    pub fn set_volume(&self, volume: f64) {
        self.playbin.set_property("volume", volume.clamp(0.0, 1.0));
    }

    /// Drain the bus.
    pub fn poll(&mut self) -> Vec<PlayerEvent> {
        let mut events = Vec::new();
        while let Some(msg) = self.bus.pop() {
            match msg.view() {
                gst::MessageView::Eos(_) => {
                    self.playing = false;
                    events.push(PlayerEvent::EndOfStream);
                }
                gst::MessageView::Error(err) => {
                    self.playing = false;
                    events.push(PlayerEvent::Error(err.error().to_string()));
                }
                gst::MessageView::AsyncDone(_) => {
                    if let Some(ms) = self.pending_seek_ms.take() {
                        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT;
                        let _ = self
                            .playbin
                            .seek_simple(flags, gst::ClockTime::from_mseconds(ms));
                    }
                }
                _ => {}
            }
        }
        events
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.playbin.set_state(gst::State::Null);
    }
}
