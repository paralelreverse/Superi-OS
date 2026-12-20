//! `org.ultima.AppAutomation` for Ultima Photos.
//!
//! Same convention as Ultima Files: session bus, well-known name = the app ID
//! (`org.ultima.Photos`), object path `/org/ultima/AppAutomation`. The serde structs mirror
//! `ultima-apps/crates/ultima-app-automation` field for field; that crate pins zbus 4 while
//! libcosmic uses zbus 6, so it is not linked here.
//!
//! The D-Bus object forwards each call to the app as a [`Message::Automation`] and waits for
//! the app's JSON answer, so actions run against the live window state.

use crate::app::Message;
use cosmic::iced::futures::channel::{mpsc, oneshot};
use cosmic::iced::futures::{SinkExt, Stream};
use cosmic::iced::Subscription;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

pub const OBJECT_PATH: &str = "/org/ultima/AppAutomation";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCapability {
    pub action_id: String,
    pub description: String,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationResult {
    pub ok: bool,
    pub message: String,
    pub data_json: Option<String>,
}

impl AutomationResult {
    pub fn ok(message: impl Into<String>, data: Option<serde_json::Value>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            data_json: data.map(|d| d.to_string()),
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            data_json: None,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| r#"{"ok":false,"message":"serialization failed","data_json":null}"#.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveAppContext {
    pub app_id: String,
    pub active_uri: Option<String>,
    pub selection: Vec<String>,
}

pub fn capabilities() -> Vec<AppCapability> {
    let cap = |id: &str, description: &str| AppCapability {
        action_id: id.into(),
        description: description.into(),
        requires_confirmation: false,
    };
    vec![
        cap("show_view", r#"Show a sidebar view. params: {"view":"timeline|favorites|people|person|places|place|albums|album|object","value":"<name, for person/place/album/object>"}"#),
        cap("search", r#"Search people, places, tags, objects and file names; returns matching paths. params: {"query":"dog venice"}"#),
        cap("set_grouping", r#"Group the grid by years, months or days. params: {"granularity":"months"}"#),
        cap("list_tags", "Return the sidebar counts: object tags, people, places and albums"),
        cap("select_photo", r#"Select a photo. params: {"path":"/home/me/Pictures/a.jpg"}"#),
        cap("open_photo", r#"Open a photo in the default image viewer. params: {"path":"..."} (default: the selection)"#),
        cap("set_favorite", r#"Mark or unmark a favourite. params: {"path":"...","favorite":true} (default path: the selection)"#),
        cap("rescan", "Rescan the photo folders"),
    ]
}

/// One forwarded D-Bus call.
#[derive(Debug, Clone)]
pub enum Request {
    Execute { action_id: String, params_json: String },
    ActiveContext,
}

/// The reply slot for a forwarded call. `Message` must be `Clone`, so the one-shot sender
/// sits behind a shared `Option` and is taken by whoever answers first.
#[derive(Clone)]
pub struct Reply(Arc<Mutex<Option<oneshot::Sender<String>>>>);

impl Reply {
    pub fn send(&self, answer: String) {
        if let Some(tx) = self.0.lock().ok().and_then(|mut slot| slot.take()) {
            let _ = tx.send(answer);
        }
    }
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply")
    }
}

struct AutomationService {
    tx: mpsc::Sender<Message>,
}

impl AutomationService {
    async fn forward(&self, request: Request) -> Option<String> {
        let (tx, rx) = oneshot::channel();
        let reply = Reply(Arc::new(Mutex::new(Some(tx))));
        let mut sender = self.tx.clone();
        sender.send(Message::Automation(request, reply)).await.ok()?;
        rx.await.ok()
    }
}

#[zbus::interface(name = "org.ultima.AppAutomation")]
impl AutomationService {
    async fn get_capabilities(&self) -> String {
        serde_json::to_string(&capabilities()).unwrap_or_else(|_| "[]".into())
    }

    async fn execute_action(&self, action_id: String, params_json: String) -> String {
        self.forward(Request::Execute {
            action_id,
            params_json,
        })
        .await
        .unwrap_or_else(|| AutomationResult::err("Ultima Photos is shutting down").to_json())
    }

    async fn get_active_context(&self) -> String {
        self.forward(Request::ActiveContext).await.unwrap_or_else(|| {
            serde_json::to_string(&ActiveAppContext {
                app_id: crate::app::APP_ID.into(),
                active_uri: None,
                selection: Vec::new(),
            })
            .unwrap_or_default()
        })
    }
}

pub fn subscription() -> Subscription<Message> {
    Subscription::run(service_stream)
}

fn service_stream() -> impl Stream<Item = Message> {
    cosmic::iced::stream::channel(32, async move |output: mpsc::Sender<Message>| {
        let service = AutomationService { tx: output };
        let result = zbus::connection::Builder::session()
            .name(crate::app::APP_ID)
            .serve_at(OBJECT_PATH, service)
            .build()
            .await;
        match result {
            Ok(connection) => {
                tracing::info!("serving org.ultima.AppAutomation at {OBJECT_PATH}");
                std::future::pending::<()>().await;
                drop(connection);
            }
            Err(e) => {
                // Usually a second instance owns the name. The app still works without it.
                tracing::warn!(error = %e, "org.ultima.AppAutomation not available");
                std::future::pending::<()>().await;
            }
        }
    })
}

/// Parameters of `execute_action`, all optional.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Params {
    pub query: Option<String>,
    pub granularity: Option<String>,
    pub path: Option<String>,
    pub favorite: Option<bool>,
}

pub fn parse_params(json: &str) -> Params {
    if json.trim().is_empty() {
        return Params::default();
    }
    serde_json::from_str(json).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_serialize_like_the_shared_contract() {
        let json = serde_json::to_string(&capabilities()).unwrap();
        let back: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        assert!(back.iter().all(|c| c.get("action_id").is_some()
            && c.get("description").is_some()
            && c.get("requires_confirmation").is_some()));
        let ids: Vec<&str> = back.iter().map(|c| c["action_id"].as_str().unwrap()).collect();
        assert!(ids.contains(&"search"));
        assert!(ids.contains(&"show_view"));
    }

    #[test]
    fn params_tolerate_empty_and_bad_json() {
        assert!(parse_params("").query.is_none());
        assert!(parse_params("not json").path.is_none());
        let p = parse_params(r#"{"query":"dog","favorite":true}"#);
        assert_eq!(p.query.as_deref(), Some("dog"));
        assert_eq!(p.favorite, Some(true));
    }

    #[test]
    fn result_json_has_contract_fields() {
        let r = AutomationResult::ok("done", Some(serde_json::json!({"n": 1})));
        let v: serde_json::Value = serde_json::from_str(&r.to_json()).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["data_json"], r#"{"n":1}"#);
    }

    #[test]
    fn reply_answers_once() {
        let (tx, mut rx) = oneshot::channel();
        let reply = Reply(Arc::new(Mutex::new(Some(tx))));
        reply.clone().send("first".into());
        reply.send("second".into());
        assert_eq!(rx.try_recv().unwrap().as_deref(), Some("first"));
    }
}
