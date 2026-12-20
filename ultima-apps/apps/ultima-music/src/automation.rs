//! `org.ultima.AppAutomation` on bus name `org.ultima.Music`, path `/org/ultima/Music`,
//! so Ultima Assistant and the Start Menu can drive the app without pixel-clicking.

use crate::app::{Message, Section};
use crate::queue::RepeatMode;
use cosmic::iced::futures::{self, SinkExt, Stream};
use cosmic::iced::{stream, Subscription};
use serde::Serialize;
use serde_json::Value;
use std::any::TypeId;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use ultima_app_automation::{ActiveAppContext, AppCapability, AutomationResult};

pub const BUS_NAME: &str = "org.ultima.Music";
pub const OBJECT_PATH: &str = "/org/ultima/Music";

#[derive(Debug, Clone, PartialEq)]
pub enum AutomationCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    Seek { position_ms: u64 },
    SetVolume(f64),
    OpenFile { path: PathBuf, start_sec: u32 },
    PlayAlbum(String),
    PlayArtist(String),
    PlayPlaylist(String),
    Search(String),
    ShowSection(Section),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    Rescan,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct NowPlaying {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub playing: bool,
    pub active_lyric: Option<String>,
    pub lyrics_source: String,
}

/// State the app publishes for `GetActiveContext` and `get_now_playing`.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct AutomationSnapshot {
    pub section: String,
    pub library_tracks: usize,
    pub now_playing: Option<NowPlaying>,
}

pub type SharedSnapshot = Arc<Mutex<AutomationSnapshot>>;

fn cap(action_id: &str, description: &str) -> AppCapability {
    AppCapability {
        action_id: action_id.into(),
        description: description.into(),
        requires_confirmation: false,
    }
}

pub fn capabilities() -> Vec<AppCapability> {
    vec![
        cap("play", "Resume playback"),
        cap("pause", "Pause playback"),
        cap("play_pause", "Toggle play/pause"),
        cap("stop", "Stop playback"),
        cap("next", "Skip to the next track"),
        cap("previous", "Go to the previous track"),
        cap("seek", "Jump to a position: {\"position_sec\": 74}"),
        cap("set_volume", "Set volume in percent: {\"volume\": 80}"),
        cap("open_file", "Play a local file, optionally from a time: {\"path\": \"/home/u/Music/a.flac\", \"start_sec\": 28}"),
        cap("play_album", "Play an album by title: {\"album\": \"Blue Hour\"}"),
        cap("play_artist", "Play everything by an artist: {\"artist\": \"Nina\"}"),
        cap("play_playlist", "Play a playlist by name: {\"playlist\": \"Road Trip\"}"),
        cap("search", "Search the library: {\"query\": \"dawn\"}"),
        cap("show_section", "Show now_playing, albums, artists, playlists or local_audio: {\"section\": \"albums\"}"),
        cap("set_shuffle", "Shuffle on or off: {\"shuffle\": true}"),
        cap("set_repeat", "Repeat mode off, all or one: {\"repeat\": \"all\"}"),
        cap("rescan_library", "Rescan the music folders"),
        cap("get_now_playing", "Current track, position and the active lyric or transcript line"),
    ]
}

fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing string parameter `{key}`"))
}

fn num_param(params: &Value, key: &str) -> Result<f64, String> {
    params
        .get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(|| format!("missing non-negative number parameter `{key}`"))
}

pub fn parse_action(action_id: &str, params_json: &str) -> Result<AutomationCommand, String> {
    let params: Value = if params_json.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(params_json).map_err(|e| format!("params_json is not JSON: {e}"))?
    };
    use AutomationCommand as C;
    Ok(match action_id {
        "play" => C::Play,
        "pause" => C::Pause,
        "play_pause" => C::PlayPause,
        "stop" => C::Stop,
        "next" => C::Next,
        "previous" => C::Previous,
        "seek" => C::Seek { position_ms: (num_param(&params, "position_sec")? * 1000.0) as u64 },
        "set_volume" => C::SetVolume((num_param(&params, "volume")? / 100.0).clamp(0.0, 1.0)),
        "open_file" => C::OpenFile {
            path: crate::cli::path_from_arg(str_param(&params, "path")?)
                .ok_or("`path` is not a local file path or file:// URI")?,
            start_sec: params.get("start_sec").and_then(Value::as_u64).unwrap_or(0) as u32,
        },
        "play_album" => C::PlayAlbum(str_param(&params, "album")?.to_string()),
        "play_artist" => C::PlayArtist(str_param(&params, "artist")?.to_string()),
        "play_playlist" => C::PlayPlaylist(str_param(&params, "playlist")?.to_string()),
        "search" => C::Search(str_param(&params, "query")?.to_string()),
        "show_section" => {
            let name = str_param(&params, "section")?;
            C::ShowSection(Section::from_id(name).ok_or_else(|| format!("unknown section `{name}`"))?)
        }
        "set_shuffle" => C::SetShuffle(
            params
                .get("shuffle")
                .and_then(Value::as_bool)
                .ok_or("missing boolean parameter `shuffle`")?,
        ),
        "set_repeat" => C::SetRepeat(match str_param(&params, "repeat")? {
            "off" | "none" => RepeatMode::Off,
            "all" | "playlist" => RepeatMode::All,
            "one" | "track" => RepeatMode::One,
            other => return Err(format!("unknown repeat mode `{other}`")),
        }),
        "rescan_library" => C::Rescan,
        other => return Err(format!("unknown action `{other}`")),
    })
}

fn result(ok: bool, message: impl Into<String>, data_json: Option<String>) -> String {
    serde_json::to_string(&AutomationResult { ok, message: message.into(), data_json })
        .unwrap_or_else(|_| "{\"ok\":false}".into())
}

pub struct AutomationServer {
    tx: tokio::sync::Mutex<futures::channel::mpsc::Sender<Message>>,
    snapshot: SharedSnapshot,
}

#[zbus::interface(name = "org.ultima.AppAutomation")]
impl AutomationServer {
    async fn get_capabilities(&self) -> String {
        serde_json::to_string(&capabilities()).unwrap_or_else(|_| "[]".into())
    }

    async fn execute_action(&self, action_id: &str, params_json: &str) -> String {
        if action_id == "get_now_playing" {
            let snap = self.snapshot.lock().map(|s| s.clone()).unwrap_or_default();
            let data = serde_json::to_string(&snap.now_playing).ok();
            let msg = if snap.now_playing.is_some() { "playing" } else { "nothing playing" };
            return result(true, msg, data);
        }
        match parse_action(action_id, params_json) {
            Ok(cmd) => match self.tx.lock().await.send(Message::Automation(cmd)).await {
                Ok(()) => result(true, format!("{action_id} accepted"), None),
                Err(e) => result(false, format!("app is shutting down: {e}"), None),
            },
            Err(e) => result(false, e, None),
        }
    }

    async fn get_active_context(&self) -> String {
        let snap = self.snapshot.lock().map(|s| s.clone()).unwrap_or_default();
        let active_uri = snap.now_playing.as_ref().map(|n| {
            gstreamer::glib::filename_to_uri(&n.path, None)
                .map(|u| u.to_string())
                .unwrap_or_else(|_| n.path.clone())
        });
        let ctx = ActiveAppContext {
            app_id: crate::app::APP_ID.into(),
            active_uri,
            selection: snap.now_playing.iter().map(|n| n.path.clone()).collect(),
        };
        serde_json::to_string(&ctx).unwrap_or_else(|_| "{}".into())
    }
}

fn automation_stream() -> impl Stream<Item = Message> {
    stream::channel(16, |mut msg_tx: futures::channel::mpsc::Sender<Message>| async move {
        let snapshot: SharedSnapshot = Arc::default();
        if msg_tx.send(Message::AutomationReady(snapshot.clone())).await.is_err() {
            return;
        }
        let server = AutomationServer { tx: tokio::sync::Mutex::new(msg_tx), snapshot };
        let conn = async {
            zbus::connection::Builder::session()?
                .name(BUS_NAME)?
                .serve_at(OBJECT_PATH, server)?
                .build()
                .await
        }
        .await;
        match conn {
            Ok(conn) => {
                tracing::info!("{BUS_NAME} serving org.ultima.AppAutomation");
                let _keep = conn;
                std::future::pending::<()>().await;
            }
            Err(err) => {
                tracing::warn!("org.ultima.AppAutomation unavailable: {err}");
                std::future::pending::<()>().await;
            }
        }
    })
}

pub fn subscription() -> Subscription<Message> {
    struct AutomationSubscription;
    Subscription::run_with(TypeId::of::<AutomationSubscription>(), |_| automation_stream())
}

/// Hand `open_file` to an instance that is already running. Returns true if one took it.
pub fn forward_to_running_instance(path: Option<&std::path::Path>, start_sec: u32) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return false;
    };
    rt.block_on(async {
        let Ok(conn) = zbus::Connection::session().await else {
            return false;
        };
        let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await else {
            return false;
        };
        let Ok(name) = zbus::names::BusName::try_from(BUS_NAME) else {
            return false;
        };
        if !dbus.name_has_owner(name).await.unwrap_or(false) {
            return false;
        }
        let Some(path) = path else {
            tracing::info!("Ultima Music is already running");
            return true;
        };
        let Ok(proxy) = ultima_app_automation::AppAutomationProxy::builder(&conn)
            .destination(BUS_NAME)
            .and_then(|b| b.path(OBJECT_PATH))
        else {
            return false;
        };
        let Ok(proxy) = proxy.build().await else {
            return false;
        };
        let params = serde_json::json!({ "path": path.to_string_lossy(), "start_sec": start_sec });
        proxy
            .execute_action("open_file", &params.to_string())
            .await
            .is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_actions() {
        assert_eq!(parse_action("play_pause", ""), Ok(AutomationCommand::PlayPause));
        assert_eq!(
            parse_action("seek", r#"{"position_sec": 74.5}"#),
            Ok(AutomationCommand::Seek { position_ms: 74_500 })
        );
        assert_eq!(parse_action("set_volume", r#"{"volume": 150}"#), Ok(AutomationCommand::SetVolume(1.0)));
        assert_eq!(
            parse_action("open_file", r#"{"path": "file:///m/My%20Song.flac", "start_sec": 28}"#),
            Ok(AutomationCommand::OpenFile { path: PathBuf::from("/m/My Song.flac"), start_sec: 28 })
        );
        assert_eq!(
            parse_action("show_section", r#"{"section": "local_audio"}"#),
            Ok(AutomationCommand::ShowSection(Section::LocalAudio))
        );
        assert_eq!(parse_action("set_repeat", r#"{"repeat": "one"}"#), Ok(AutomationCommand::SetRepeat(RepeatMode::One)));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse_action("explode", "{}").unwrap_err().contains("unknown action"));
        assert!(parse_action("seek", "{}").is_err());
        assert!(parse_action("seek", r#"{"position_sec": -3}"#).is_err());
        assert!(parse_action("search", r#"{"query": "  "}"#).is_err());
        assert!(parse_action("play", "not json").is_err());
        assert!(parse_action("open_file", r#"{"path": "https://x/y.mp3"}"#).is_err());
    }

    #[test]
    fn every_capability_is_understood() {
        for c in capabilities() {
            if c.action_id == "get_now_playing" {
                continue;
            }
            let err = parse_action(&c.action_id, "{}").err().unwrap_or_default();
            assert!(!err.contains("unknown action"), "{} not handled", c.action_id);
        }
    }
}
