// SPDX-License-Identifier: GPL-3.0-only
//! `org.ultima.AppAutomation` for Ultima Player, so Ultima Assistant can drive it
//! without AT-SPI2 or pixel clicking.
//!
//! Bus name `org.ultima.Player` (falls back to `org.ultima.Player.pid<PID>` when
//! another instance holds it), object path `/org/ultima/AppAutomation`. Types and
//! the interface name come from `ultima-app-automation`.

use cosmic::iced::futures::{self, SinkExt, Stream};
use cosmic::iced::{Subscription, stream};
use serde::Deserialize;
use std::any::TypeId;
use std::sync::{LazyLock, Mutex};
use std::{future, process};
use ultima_app_automation::{ActiveAppContext, AppCapability, AutomationResult};

use super::UltimaMessage;
use super::timeline::{Timeline, format_timestamp};
use crate::Message;

pub const BUS_NAME: &str = "org.ultima.Player";
pub const OBJECT_PATH: &str = "/org/ultima/AppAutomation";

/// What the player shows right now. The app updates it; D-Bus readers copy from it.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub uri: Option<String>,
    pub title: String,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub captions: bool,
    pub caption: Option<String>,
    pub timeline: Timeline,
}

pub static SNAPSHOT: LazyLock<Mutex<Snapshot>> = LazyLock::new(Default::default);

pub fn with_snapshot<R>(f: impl FnOnce(&mut Snapshot) -> R) -> R {
    let mut guard = SNAPSHOT.lock().unwrap_or_else(|poison| poison.into_inner());
    f(&mut guard)
}

/// Commands the app carries out (sent as `Message::Ultima`).
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open { uri: url::Url, start_sec: Option<f64> },
    Play,
    Pause,
    PlayPause,
    Seek(f64),
    SeekRelative(f64),
    NextChapter,
    PreviousChapter,
    JumpToEvent(usize),
    SetCaptions(Option<bool>),
    Fullscreen,
    SetVolume(f64),
    ExportClip,
    TagVideo(String),
}

/// `(action_id, description, requires_confirmation)`
const ACTIONS: &[(&str, &str, bool)] = &[
    ("open", "Open a video or audio file. Params: {\"path\" or \"uri\", \"start_sec\"?}", false),
    ("play", "Resume playback", false),
    ("pause", "Pause playback", false),
    ("play_pause", "Toggle play/pause", false),
    ("seek", "Jump to a position. Params: {\"seconds\"} or {\"timestamp\": \"0:28\"}", false),
    ("seek_relative", "Move by an offset. Params: {\"seconds\"} (negative goes back)", false),
    ("next_chapter", "Jump to the next timeline event", false),
    ("previous_chapter", "Jump to the start of this or the previous timeline event", false),
    ("jump_to_event", "Jump to a timeline event. Params: {\"index\"} or {\"label\"}", false),
    ("set_captions", "Show or hide ASR captions. Params: {\"enabled\"?} (omit to toggle)", false),
    ("toggle_fullscreen", "Enter or leave fullscreen", false),
    ("set_volume", "Set the volume. Params: {\"volume\": 0.0-1.0}", false),
    ("list_events", "List timeline events and chapters (data_json)", false),
    ("get_transcript", "Get the timed ASR transcript (data_json)", false),
    ("get_playback", "Get position, duration, state and the current caption (data_json)", false),
    ("export_clip", "Export the current chapter as a WebM clip beside the video", false),
    ("tag_video", "Add a tag to user.ultima.tags. Params: {\"tag\"}", true),
];

pub fn capabilities() -> Vec<AppCapability> {
    ACTIONS
        .iter()
        .map(|(id, description, confirm)| AppCapability {
            action_id: (*id).to_string(),
            description: (*description).to_string(),
            requires_confirmation: *confirm,
        })
        .collect()
}

#[derive(Default, Deserialize)]
struct Params {
    path: Option<String>,
    uri: Option<String>,
    start_sec: Option<f64>,
    seconds: Option<f64>,
    timestamp: Option<String>,
    index: Option<usize>,
    label: Option<String>,
    enabled: Option<bool>,
    volume: Option<f64>,
    tag: Option<String>,
}

fn parse_params(params_json: &str) -> Result<Params, String> {
    if params_json.trim().is_empty() {
        return Ok(Params::default());
    }
    serde_json::from_str(params_json).map_err(|err| format!("invalid params_json: {err}"))
}

/// Turn an `ExecuteAction` call into a command. `timeline` resolves event labels.
pub fn parse_command(action_id: &str, params_json: &str, timeline: &Timeline) -> Result<Command, String> {
    let p = parse_params(params_json)?;
    let seconds = || {
        p.seconds
            .or_else(|| p.timestamp.as_deref().and_then(super::timeline::parse_timestamp))
            .filter(|s| s.is_finite())
            .ok_or_else(|| "needs \"seconds\" or \"timestamp\"".to_string())
    };
    Ok(match action_id {
        "open" => {
            let uri = match (&p.uri, &p.path) {
                (Some(uri), _) => url::Url::parse(uri).map_err(|err| err.to_string())?,
                (None, Some(path)) => url::Url::from_file_path(path)
                    .map_err(|()| format!("not an absolute path: {path}"))?,
                (None, None) => return Err("needs \"path\" or \"uri\"".into()),
            };
            Command::Open {
                uri,
                start_sec: p.start_sec,
            }
        }
        "play" => Command::Play,
        "pause" => Command::Pause,
        "play_pause" => Command::PlayPause,
        "seek" => Command::Seek(seconds()?.max(0.0)),
        "seek_relative" => Command::SeekRelative(seconds()?),
        "next_chapter" => Command::NextChapter,
        "previous_chapter" => Command::PreviousChapter,
        "jump_to_event" => {
            let index = match (p.index, &p.label) {
                (Some(index), _) => index,
                (None, Some(label)) => timeline
                    .events
                    .iter()
                    .position(|event| event.label.eq_ignore_ascii_case(label.trim()))
                    .ok_or_else(|| format!("no event labelled {label:?}"))?,
                (None, None) => return Err("needs \"index\" or \"label\"".into()),
            };
            if index >= timeline.events.len() {
                return Err(format!("no event #{index}"));
            }
            Command::JumpToEvent(index)
        }
        "set_captions" => Command::SetCaptions(p.enabled),
        "toggle_fullscreen" => Command::Fullscreen,
        "set_volume" => {
            let volume = p.volume.ok_or("needs \"volume\"")?;
            if !(0.0..=1.0).contains(&volume) {
                return Err("volume must be between 0.0 and 1.0".into());
            }
            Command::SetVolume(volume)
        }
        "export_clip" => Command::ExportClip,
        "tag_video" => Command::TagVideo(
            p.tag
                .filter(|tag| !tag.trim().is_empty())
                .ok_or("needs \"tag\"")?
                .trim()
                .to_string(),
        ),
        other => return Err(format!("unknown action {other:?}")),
    })
}

/// Answer the read-only actions straight from the snapshot.
fn query(action_id: &str, snapshot: &Snapshot) -> Option<serde_json::Value> {
    use serde_json::json;
    Some(match action_id {
        "list_events" => json!(snapshot
            .timeline
            .events
            .iter()
            .enumerate()
            .map(|(index, event)| json!({
                "index": index,
                "start_sec": event.start,
                "timestamp": format_timestamp(event.start),
                "label": event.label,
            }))
            .collect::<Vec<_>>()),
        "get_transcript" => json!(snapshot
            .timeline
            .cues
            .iter()
            .map(|cue| json!({"start_sec": cue.start, "end_sec": cue.end, "text": cue.text}))
            .collect::<Vec<_>>()),
        "get_playback" => json!({
            "uri": snapshot.uri,
            "title": snapshot.title,
            "position_sec": snapshot.position,
            "duration_sec": snapshot.duration,
            "paused": snapshot.paused,
            "captions": snapshot.captions,
            "caption": snapshot.caption,
        }),
        _ => return None,
    })
}

fn result(ok: bool, message: impl Into<String>, data: Option<serde_json::Value>) -> String {
    serde_json::to_string(&AutomationResult {
        ok,
        message: message.into(),
        data_json: data.map(|data| data.to_string()),
    })
    .unwrap_or_default()
}

pub fn active_context(snapshot: &Snapshot) -> ActiveAppContext {
    let selection = snapshot
        .timeline
        .event_index_at(snapshot.position)
        .map(|i| {
            let event = &snapshot.timeline.events[i];
            vec![format!("{} {}", format_timestamp(event.start), event.label)]
        })
        .unwrap_or_default();
    ActiveAppContext {
        app_id: <crate::App as cosmic::Application>::APP_ID.to_string(),
        active_uri: snapshot.uri.clone(),
        selection,
    }
}

struct Automation {
    msg_tx: tokio::sync::Mutex<futures::channel::mpsc::Sender<Message>>,
}

#[zbus::interface(name = "org.ultima.AppAutomation")]
impl Automation {
    async fn get_capabilities(&self) -> String {
        serde_json::to_string(&capabilities()).unwrap_or_default()
    }

    async fn execute_action(&self, action_id: &str, params_json: &str) -> String {
        let snapshot = with_snapshot(|s| s.clone());
        if let Some(data) = query(action_id, &snapshot) {
            return result(true, action_id, Some(data));
        }
        match parse_command(action_id, params_json, &snapshot.timeline) {
            Ok(command) => {
                let sent = self
                    .msg_tx
                    .lock()
                    .await
                    .send(Message::Ultima(UltimaMessage::Automation(command)))
                    .await;
                match sent {
                    Ok(()) => result(true, format!("{action_id} queued"), None),
                    Err(err) => result(false, err.to_string(), None),
                }
            }
            Err(err) => result(false, err, None),
        }
    }

    async fn get_active_context(&self) -> String {
        let context = with_snapshot(|s| active_context(s));
        serde_json::to_string(&context).unwrap_or_default()
    }
}

async fn serve(
    name: &str,
    msg_tx: futures::channel::mpsc::Sender<Message>,
) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::session()?
        .name(name.to_string())?
        .serve_at(
            OBJECT_PATH,
            Automation {
                msg_tx: tokio::sync::Mutex::new(msg_tx),
            },
        )?
        .build()
        .await
}

fn server_stream() -> impl Stream<Item = Message> {
    stream::channel(
        5,
        move |msg_tx: futures::channel::mpsc::Sender<Message>| async move {
            let conn = match serve(BUS_NAME, msg_tx.clone()).await {
                Ok(conn) => Some(conn),
                Err(err) => {
                    log::info!("{BUS_NAME} unavailable ({err}); using a per-process name");
                    let fallback = format!("{BUS_NAME}.pid{}", process::id());
                    match serve(&fallback, msg_tx).await {
                        Ok(conn) => Some(conn),
                        Err(err) => {
                            log::warn!("failed to serve org.ultima.AppAutomation: {err}");
                            None
                        }
                    }
                }
            };
            // Keep the connection alive for the life of the app.
            let _conn = conn;
            future::pending::<()>().await;
        },
    )
}

pub fn subscription() -> Subscription<Message> {
    struct AutomationSubscription;
    Subscription::run_with(TypeId::of::<AutomationSubscription>(), |_| server_stream())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ultima::timeline::{Event, Timeline};

    fn timeline() -> Timeline {
        Timeline {
            cues: Vec::new(),
            events: vec![
                Event { start: 12.0, label: "Singing".into() },
                Event { start: 28.0, label: "Cake Blowout".into() },
            ],
        }
    }

    #[test]
    fn interface_name_matches_the_shared_contract() {
        // `#[zbus::interface]` needs a literal; keep it equal to the crate constant.
        assert_eq!("org.ultima.AppAutomation", ultima_app_automation::APP_AUTOMATION_INTERFACE);
    }

    #[test]
    fn capabilities_are_unique_and_tagging_needs_confirmation() {
        let caps = capabilities();
        let mut ids: Vec<_> = caps.iter().map(|c| c.action_id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), caps.len());
        assert!(caps.iter().any(|c| c.action_id == "tag_video" && c.requires_confirmation));
    }

    #[test]
    fn parses_commands() {
        let tl = timeline();
        assert_eq!(parse_command("play", "", &tl), Ok(Command::Play));
        assert_eq!(parse_command("seek", r#"{"timestamp":"0:28"}"#, &tl), Ok(Command::Seek(28.0)));
        assert_eq!(parse_command("seek_relative", r#"{"seconds":-10}"#, &tl), Ok(Command::SeekRelative(-10.0)));
        assert_eq!(
            parse_command("jump_to_event", r#"{"label":"cake blowout"}"#, &tl),
            Ok(Command::JumpToEvent(1))
        );
        assert!(parse_command("jump_to_event", r#"{"index":5}"#, &tl).is_err());
        assert!(parse_command("set_volume", r#"{"volume":2}"#, &tl).is_err());
        assert!(parse_command("tag_video", r#"{"tag":"  "}"#, &tl).is_err());
        assert!(parse_command("nope", "", &tl).is_err());
        match parse_command("open", r#"{"path":"/home/alex/Videos/birthday.mp4","start_sec":28}"#, &tl) {
            Ok(Command::Open { uri, start_sec }) => {
                assert_eq!(uri.scheme(), "file");
                assert_eq!(start_sec, Some(28.0));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn answers_queries_from_the_snapshot() {
        let snapshot = Snapshot {
            position: 30.0,
            timeline: timeline(),
            ..Default::default()
        };
        let events = query("list_events", &snapshot).unwrap();
        assert_eq!(events[1]["timestamp"], "0:28");
        assert_eq!(events[1]["label"], "Cake Blowout");
        assert!(query("play", &snapshot).is_none());
        let context = active_context(&snapshot);
        assert_eq!(context.app_id, "org.ultima.Player");
        assert_eq!(context.selection, vec!["0:28 Cake Blowout".to_string()]);

        let json = result(true, "ok", Some(serde_json::json!([1])));
        let parsed: AutomationResult = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.data_json.as_deref(), Some("[1]"));
    }
}
