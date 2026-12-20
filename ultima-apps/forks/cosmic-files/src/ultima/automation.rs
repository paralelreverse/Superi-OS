// SPDX-License-Identifier: GPL-3.0-only
//! `org.ultima.AppAutomation` for Ultima Files, on the session bus as `org.ultima.Files`
//! at `/org/ultima/AppAutomation`.
//!
//! The contract (method names and JSON shapes) matches
//! `ultima-apps/crates/ultima-app-automation`. That crate pins zbus 4 while libcosmic
//! uses zbus 6, so the serde types are mirrored here instead of depending on it.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

use super::xattrs;

pub const BUS_NAME: &str = "org.ultima.Files";
pub const OBJECT_PATH: &str = "/org/ultima/AppAutomation";
pub const INTERFACE: &str = "org.ultima.AppAutomation";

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
    pub fn ok(message: impl Into<String>, data_json: Option<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            data_json,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            data_json: None,
        }
    }

    fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| r#"{"ok":false,"message":"serialization failed","data_json":null}"#.into())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveAppContext {
    pub app_id: String,
    pub active_uri: Option<String>,
    pub selection: Vec<String>,
}

/// A reply channel that can travel inside a `Clone + Debug` app message.
pub struct ReplySlot<T>(Arc<Mutex<Option<oneshot::Sender<T>>>>);

impl<T> Clone for ReplySlot<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> fmt::Debug for ReplySlot<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReplySlot")
    }
}

impl<T> ReplySlot<T> {
    fn new() -> (Self, oneshot::Receiver<T>) {
        let (tx, rx) = oneshot::channel();
        (Self(Arc::new(Mutex::new(Some(tx)))), rx)
    }

    /// Send the reply; later calls do nothing.
    pub fn reply(&self, value: T) {
        if let Some(tx) = self.0.lock().ok().and_then(|mut slot| slot.take()) {
            let _ = tx.send(value);
        }
    }
}

/// Requests that need the running window. Everything else is answered on the bus thread.
#[derive(Clone, Debug)]
pub enum AutomationRequest {
    /// Open a folder in a new tab, or a file's folder with the file selected.
    OpenPath(PathBuf),
    /// Search the active tab's folder (or `path`) for `query`; `tag:<name>` searches tags.
    Search { query: String, path: Option<PathBuf> },
    /// Tags changed from outside the window: refresh the sidebar and inspector.
    TagsChanged(PathBuf, Vec<String>),
    Context(ReplySlot<ActiveAppContext>),
}

pub fn capabilities() -> Vec<AppCapability> {
    let cap = |id: &str, description: &str, requires_confirmation: bool| AppCapability {
        action_id: id.to_string(),
        description: description.to_string(),
        requires_confirmation,
    };
    vec![
        cap(
            "open_path",
            "Open a folder in a new tab, or reveal a file in its folder. Params: {\"path\": string}",
            false,
        ),
        cap(
            "search",
            "Search file names under the current folder or `path`; use \"tag:<name>\" to find tagged files. Params: {\"query\": string, \"path\"?: string}",
            false,
        ),
        cap(
            "show_tag",
            "Show files in the home folder that carry a tag. Params: {\"tag\": string}",
            false,
        ),
        cap(
            "get_metadata",
            "Read the user.ultima.* xattrs and tags of a file. Params: {\"path\": string, \"hash\"?: bool}",
            false,
        ),
        cap(
            "set_tags",
            "Replace the user.ultima.tags of a file. Params: {\"path\": string, \"tags\": [string]}",
            true,
        ),
        cap(
            "add_tags",
            "Add tags to a file's user.ultima.tags. Params: {\"path\": string, \"tags\": [string]}",
            false,
        ),
    ]
}

#[derive(Debug, Default, Deserialize)]
struct Params {
    path: Option<String>,
    query: Option<String>,
    tag: Option<String>,
    tags: Option<Vec<String>>,
    hash: Option<bool>,
}

fn path_param(params: &Params) -> Result<PathBuf, AutomationResult> {
    let raw = params
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| AutomationResult::err("missing \"path\""))?;
    let raw = raw.strip_prefix("file://").unwrap_or(raw);
    let path = if let Some(rest) = raw.strip_prefix("~/") {
        crate::home_dir().join(rest)
    } else {
        PathBuf::from(raw)
    };
    if !path.is_absolute() {
        return Err(AutomationResult::err("\"path\" must be absolute"));
    }
    if !path.exists() {
        return Err(AutomationResult::err(format!(
            "{} does not exist",
            path.display()
        )));
    }
    Ok(path)
}

/// Run one action. Window-bound actions are forwarded through `tx`.
pub fn execute(
    action_id: &str,
    params_json: &str,
    tx: &mpsc::UnboundedSender<AutomationRequest>,
) -> AutomationResult {
    let params: Params = if params_json.trim().is_empty() {
        Params::default()
    } else {
        match serde_json::from_str(params_json) {
            Ok(p) => p,
            Err(err) => return AutomationResult::err(format!("invalid params_json: {err}")),
        }
    };
    let send = |req: AutomationRequest, done: &str| {
        if tx.send(req).is_ok() {
            AutomationResult::ok(done, None)
        } else {
            AutomationResult::err("Ultima Files window is not running")
        }
    };

    match action_id {
        "open_path" => match path_param(&params) {
            Ok(path) => send(
                AutomationRequest::OpenPath(path.clone()),
                &format!("opened {}", path.display()),
            ),
            Err(e) => e,
        },
        "search" => {
            let Some(query) = params.query.clone().filter(|q| !q.trim().is_empty()) else {
                return AutomationResult::err("missing \"query\"");
            };
            let path = match params.path.is_some() {
                true => match path_param(&params) {
                    Ok(p) => Some(p),
                    Err(e) => return e,
                },
                false => None,
            };
            send(
                AutomationRequest::Search { query, path },
                "search started",
            )
        }
        "show_tag" => {
            let Some(tag) = params.tag.as_deref().and_then(xattrs::tags::normalize_tag) else {
                return AutomationResult::err("missing \"tag\"");
            };
            send(
                AutomationRequest::Search {
                    query: super::tag_query(&tag),
                    path: Some(crate::home_dir()),
                },
                &format!("showing files tagged {tag}"),
            )
        }
        "get_metadata" => {
            let path = match path_param(&params) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let pane = match xattrs::inspect_ultima_xattrs(&path) {
                Ok(pane) => pane,
                Err(err) => return AutomationResult::err(format!("cannot read xattrs: {err}")),
            };
            let mut data = serde_json::json!({
                "path": pane.path,
                "attributes": pane.attributes,
                "tags": pane.tags(),
            });
            if params.hash.unwrap_or(false) && path.is_file() {
                match xattrs::blake3_file(&path) {
                    Ok(hash) => data["blake3"] = serde_json::Value::String(hash),
                    Err(err) => return AutomationResult::err(format!("cannot hash: {err}")),
                }
            }
            AutomationResult::ok("ok", Some(data.to_string()))
        }
        "set_tags" | "add_tags" => {
            let path = match path_param(&params) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let Some(new_tags) = params.tags.clone() else {
                return AutomationResult::err("missing \"tags\"");
            };
            let tags = if action_id == "add_tags" {
                let mut tags = xattrs::read_tags(&path).unwrap_or_default();
                tags.extend(new_tags);
                tags
            } else {
                new_tags
            };
            let tags = xattrs::parse_tags(&tags.join(","));
            if let Err(err) = xattrs::write_tags(&path, &tags) {
                return AutomationResult::err(format!("cannot write tags: {err}"));
            }
            let _ = tx.send(AutomationRequest::TagsChanged(path, tags.clone()));
            AutomationResult::ok(
                "tags saved",
                serde_json::to_string(&tags).ok(),
            )
        }
        other => AutomationResult::err(format!("unknown action_id {other:?}")),
    }
}

struct Service {
    tx: mpsc::UnboundedSender<AutomationRequest>,
}

#[zbus::interface(name = "org.ultima.AppAutomation")]
impl Service {
    fn get_capabilities(&self) -> String {
        serde_json::to_string(&capabilities()).unwrap_or_else(|_| "[]".into())
    }

    fn execute_action(&self, action_id: String, params_json: String) -> String {
        execute(&action_id, &params_json, &self.tx).to_json()
    }

    async fn get_active_context(&self) -> String {
        let (slot, rx) = ReplySlot::new();
        let context = if self.tx.send(AutomationRequest::Context(slot)).is_ok() {
            rx.await.unwrap_or_default()
        } else {
            ActiveAppContext::default()
        };
        serde_json::to_string(&context).unwrap_or_else(|_| "{}".into())
    }
}

/// Serve the interface and yield the requests that need the window. If the bus
/// name is taken (another window owns it) the service is skipped.
pub fn subscription() -> cosmic::iced::Subscription<AutomationRequest> {
    use cosmic::iced::futures::SinkExt;
    use cosmic::iced::{Subscription, stream};

    struct AutomationSubscription;

    Subscription::run_with(std::any::TypeId::of::<AutomationSubscription>(), |_| {
        stream::channel(
            16,
            |mut output: cosmic::iced::futures::channel::mpsc::Sender<AutomationRequest>| async move {
                let (tx, mut rx) = mpsc::unbounded_channel();
                let conn = zbus::connection::Builder::session()
                    .name(BUS_NAME)
                    .serve_at(OBJECT_PATH, Service { tx })
                    .build()
                    .await;
                match conn {
                    Ok(conn) => {
                        log::info!("serving {INTERFACE} as {BUS_NAME} at {OBJECT_PATH}");
                        while let Some(request) = rx.recv().await {
                            if output.send(request).await.is_err() {
                                break;
                            }
                        }
                        drop(conn);
                    }
                    Err(err) => {
                        log::warn!("not serving {INTERFACE}: {err}");
                    }
                }
                std::future::pending::<()>().await;
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_serialize_with_contract_field_names() {
        let json = serde_json::to_string(&capabilities()).unwrap();
        assert!(json.contains("\"action_id\":\"open_path\""));
        assert!(json.contains("\"requires_confirmation\""));
    }

    #[test]
    fn rejects_bad_input() {
        let (tx, _rx) = mpsc::unbounded_channel();
        assert!(!execute("nope", "{}", &tx).ok);
        assert!(!execute("open_path", "not json", &tx).ok);
        assert!(!execute("open_path", "{}", &tx).ok);
        assert!(!execute("open_path", r#"{"path":"relative/path"}"#, &tx).ok);
        assert!(!execute("search", "{}", &tx).ok);
    }

    #[test]
    fn forwards_open_path() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let dir = std::env::temp_dir();
        let params = serde_json::json!({ "path": dir }).to_string();
        let result = execute("open_path", &params, &tx);
        assert!(result.ok, "{result:?}");
        assert!(matches!(rx.try_recv(), Ok(AutomationRequest::OpenPath(p)) if p == dir));
    }
}
