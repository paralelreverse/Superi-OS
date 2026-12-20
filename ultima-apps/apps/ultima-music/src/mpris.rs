//! MPRIS2 player (`org.mpris.MediaPlayer2.ultima_music`), so the Control Dashboard,
//! `playerctl` and media keys can control Ultima Music.

use crate::app::Message;
use crate::queue::RepeatMode;
use cosmic::iced::futures::{self, SinkExt, Stream};
use cosmic::iced::{stream, Subscription};
use mpris_server::zbus::{fdo, Result};
use mpris_server::{
    LoopStatus, Metadata, PlaybackRate, PlaybackStatus, PlayerInterface, Property, RootInterface,
    Server, Signal, Time, TrackId, Volume,
};
use std::any::TypeId;
use tokio::sync::{mpsc, Mutex};

pub const BUS_NAME_SUFFIX: &str = "ultima_music";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

/// What the app shows; pushed to the server on every change and tick.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MprisSnapshot {
    /// Library index of the current track, if any.
    pub track: Option<usize>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub url: Option<String>,
    pub art_url: Option<String>,
    pub length_ms: u64,
    pub position_ms: u64,
    pub playing: bool,
    pub volume: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub can_next: bool,
    pub can_previous: bool,
}

#[derive(Debug, Clone)]
pub enum MprisEvent {
    Snapshot(Box<MprisSnapshot>),
    /// Position jumped (seek or new track): emit `Seeked`.
    Seeked(u64),
}

/// Commands from MPRIS clients.
#[derive(Debug, Clone, PartialEq)]
pub enum MprisCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    /// Relative seek in microseconds.
    SeekBy(i64),
    SetPosition(u64),
    SetVolume(f64),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    OpenUri(String),
}

fn track_id(track: Option<usize>) -> TrackId {
    let path = match track {
        Some(i) => format!("/org/ultima/Music/Track/{i}"),
        None => NO_TRACK.to_string(),
    };
    TrackId::try_from(path).unwrap_or_else(|_| TrackId::try_from(NO_TRACK).unwrap())
}

fn us(ms: u64) -> Time {
    Time::from_micros((ms as i64).saturating_mul(1000))
}

impl MprisSnapshot {
    fn metadata(&self) -> Metadata {
        let mut meta = Metadata::builder().trackid(track_id(self.track));
        if self.track.is_none() {
            return meta.build();
        }
        meta = meta.length(us(self.length_ms));
        if !self.title.is_empty() {
            meta = meta.title(&self.title);
        }
        if !self.artist.is_empty() {
            meta = meta.artist(vec![self.artist.clone()]);
        }
        if !self.album.is_empty() {
            meta = meta.album(&self.album);
        }
        if let Some(url) = &self.url {
            meta = meta.url(url.clone());
        }
        if let Some(art) = &self.art_url {
            meta = meta.art_url(art.clone());
        }
        meta.build()
    }

    fn playback_status(&self) -> PlaybackStatus {
        match (self.track, self.playing) {
            (None, _) => PlaybackStatus::Stopped,
            (Some(_), true) => PlaybackStatus::Playing,
            (Some(_), false) => PlaybackStatus::Paused,
        }
    }

    fn loop_status(&self) -> LoopStatus {
        match self.repeat {
            RepeatMode::Off => LoopStatus::None,
            RepeatMode::All => LoopStatus::Playlist,
            RepeatMode::One => LoopStatus::Track,
        }
    }
}

pub struct MprisPlayer {
    msg_tx: Mutex<futures::channel::mpsc::Sender<Message>>,
    state: Mutex<MprisSnapshot>,
}

impl MprisPlayer {
    async fn send(&self, cmd: MprisCommand) -> fdo::Result<()> {
        self.msg_tx
            .lock()
            .await
            .send(Message::Mpris(cmd))
            .await
            .map_err(|e| fdo::Error::Failed(e.to_string()))
    }
}

impl RootInterface for MprisPlayer {
    async fn raise(&self) -> fdo::Result<()> {
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn set_fullscreen(&self, _fullscreen: bool) -> Result<()> {
        Ok(())
    }

    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn identity(&self) -> fdo::Result<String> {
        Ok("Ultima Music".to_string())
    }

    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok(crate::app::APP_ID.to_string())
    }

    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(vec!["file".to_string()])
    }

    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok([
            "audio/mpeg",
            "audio/flac",
            "audio/ogg",
            "audio/opus",
            "audio/mp4",
            "audio/aac",
            "audio/x-wav",
        ]
        .map(String::from)
        .to_vec())
    }
}

impl PlayerInterface for MprisPlayer {
    async fn next(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Next).await
    }

    async fn previous(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Previous).await
    }

    async fn pause(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Pause).await
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        self.send(MprisCommand::PlayPause).await
    }

    async fn stop(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Stop).await
    }

    async fn play(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Play).await
    }

    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        self.send(MprisCommand::SeekBy(offset.as_micros())).await
    }

    async fn set_position(&self, track: TrackId, position: Time) -> fdo::Result<()> {
        let current = track_id(self.state.lock().await.track);
        // The spec says to ignore a SetPosition for a track that is no longer current.
        if track != current || position.as_micros() < 0 {
            return Ok(());
        }
        self.send(MprisCommand::SetPosition((position.as_micros() / 1000) as u64))
            .await
    }

    async fn open_uri(&self, uri: String) -> fdo::Result<()> {
        self.send(MprisCommand::OpenUri(uri)).await
    }

    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        Ok(self.state.lock().await.playback_status())
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        Ok(self.state.lock().await.loop_status())
    }

    async fn set_loop_status(&self, loop_status: LoopStatus) -> Result<()> {
        let mode = match loop_status {
            LoopStatus::None => RepeatMode::Off,
            LoopStatus::Playlist => RepeatMode::All,
            LoopStatus::Track => RepeatMode::One,
        };
        self.send(MprisCommand::SetRepeat(mode)).await?;
        Ok(())
    }

    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn set_rate(&self, _rate: PlaybackRate) -> Result<()> {
        Ok(())
    }

    async fn shuffle(&self) -> fdo::Result<bool> {
        Ok(self.state.lock().await.shuffle)
    }

    async fn set_shuffle(&self, shuffle: bool) -> Result<()> {
        self.send(MprisCommand::SetShuffle(shuffle)).await?;
        Ok(())
    }

    async fn metadata(&self) -> fdo::Result<Metadata> {
        Ok(self.state.lock().await.metadata())
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        Ok(self.state.lock().await.volume)
    }

    async fn set_volume(&self, volume: Volume) -> Result<()> {
        self.send(MprisCommand::SetVolume(volume)).await?;
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        Ok(us(self.state.lock().await.position_ms))
    }

    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn can_go_next(&self) -> fdo::Result<bool> {
        Ok(self.state.lock().await.can_next)
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        Ok(self.state.lock().await.can_previous)
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        Ok(self.state.lock().await.track.is_some())
    }

    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

/// `PropertiesChanged` entries for what differs between two snapshots. Position is not
/// signalled (clients read it; jumps go out as `Seeked`).
fn changed_properties(old: &MprisSnapshot, new: &MprisSnapshot) -> Vec<Property> {
    let mut props = Vec::new();
    let meta = new.metadata();
    if meta != old.metadata() {
        props.push(Property::Metadata(meta));
    }
    if new.playback_status() != old.playback_status() {
        props.push(Property::PlaybackStatus(new.playback_status()));
    }
    if new.loop_status() != old.loop_status() {
        props.push(Property::LoopStatus(new.loop_status()));
    }
    if new.shuffle != old.shuffle {
        props.push(Property::Shuffle(new.shuffle));
    }
    if new.volume != old.volume {
        props.push(Property::Volume(new.volume));
    }
    if new.can_next != old.can_next {
        props.push(Property::CanGoNext(new.can_next));
    }
    if new.can_previous != old.can_previous {
        props.push(Property::CanGoPrevious(new.can_previous));
    }
    if new.track.is_some() != old.track.is_some() {
        props.push(Property::CanSeek(new.track.is_some()));
    }
    props
}

fn mpris_stream() -> impl Stream<Item = Message> {
    stream::channel(16, |mut msg_tx: futures::channel::mpsc::Sender<Message>| async move {
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();
        if msg_tx.send(Message::MprisReady(event_tx)).await.is_err() {
            return;
        }
        let make = |tx: futures::channel::mpsc::Sender<Message>| MprisPlayer {
            msg_tx: Mutex::new(tx),
            state: Mutex::new(MprisSnapshot::default()),
        };
        let server = match Server::new(BUS_NAME_SUFFIX, make(msg_tx.clone())).await {
            Ok(s) => Ok(s),
            // Another process holds the name: use an instance-specific one.
            Err(_) => {
                let name = format!("{BUS_NAME_SUFFIX}.instance{}", std::process::id());
                Server::new(&name, make(msg_tx.clone())).await
            }
        };
        let server = match server {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("MPRIS2 server unavailable: {err}");
                return std::future::pending().await;
            }
        };
        tracing::info!("MPRIS2 player published");
        while let Some(event) = event_rx.recv().await {
            match event {
                MprisEvent::Snapshot(new) => {
                    let props = {
                        let mut old = server.imp().state.lock().await;
                        let props = changed_properties(&old, &new);
                        *old = *new;
                        props
                    };
                    if !props.is_empty() {
                        let _ = server.properties_changed(props).await;
                    }
                }
                MprisEvent::Seeked(ms) => {
                    let _ = server.emit(Signal::Seeked { position: us(ms) }).await;
                }
            }
        }
        std::future::pending().await
    })
}

pub fn subscription() -> Subscription<Message> {
    struct MprisSubscription;
    Subscription::run_with(TypeId::of::<MprisSubscription>(), |_| mpris_stream())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_only_real_changes() {
        let old = MprisSnapshot { track: Some(1), title: "A".into(), playing: true, volume: 0.5, ..Default::default() };
        let mut new = old.clone();
        new.position_ms = 90_000;
        assert!(changed_properties(&old, &new).is_empty(), "position alone is not signalled");
        new.playing = false;
        new.repeat = RepeatMode::One;
        let props = changed_properties(&old, &new);
        assert!(props
            .iter()
            .any(|p| matches!(p, Property::PlaybackStatus(PlaybackStatus::Paused))));
        assert!(props
            .iter()
            .any(|p| matches!(p, Property::LoopStatus(LoopStatus::Track))));
        assert_eq!(props.len(), 2);
    }

    #[test]
    fn status_without_track_is_stopped() {
        let s = MprisSnapshot { playing: true, ..Default::default() };
        assert_eq!(s.playback_status(), PlaybackStatus::Stopped);
        assert_eq!(track_id(None), TrackId::try_from(NO_TRACK).unwrap());
        assert_eq!(s.loop_status(), LoopStatus::None);
    }
}
