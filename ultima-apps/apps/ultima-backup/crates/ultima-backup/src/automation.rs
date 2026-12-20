//! `org.ultima.AppAutomation` on the session bus: name `org.ultima.Backup`, object
//! `/org/ultima/AppAutomation` (the same layout Ultima Files uses).
//!
//! The assistant can read status, open pages, start a backup, and *prepare* a rollback
//! (opens the confirmation in the window). It can never roll back or reset by itself:
//! those still need the person's click and the polkit password prompt, and a factory
//! reset also needs the typed confirmation.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use ultima_app_automation::{ActiveAppContext, AppCapability, AutomationResult};
use ultima_backup_core::APP_ID;

pub const OBJECT_PATH: &str = "/org/ultima/AppAutomation";

/// What the D-Bus side asks the window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    OpenPage(String),
    BackUpNow,
    PrepareRollback,
    Refresh,
}

/// State shared between the window and the D-Bus service.
#[derive(Debug, Default)]
pub struct Shared {
    /// JSON status kept current by the window.
    pub status_json: String,
    pub active_page: String,
    pub inbox: VecDeque<UiCommand>,
}

pub type SharedState = Arc<Mutex<Shared>>;

pub const PAGE_IDS: [&str; 5] = ["dashboard", "backups", "rollbacks", "reset", "destinations"];

fn capabilities() -> Vec<AppCapability> {
    let cap = |id: &str, description: &str, requires_confirmation: bool| AppCapability {
        action_id: id.to_string(),
        description: description.to_string(),
        requires_confirmation,
    };
    vec![
        cap("get_status", "Backup drive, last and next backup, rollback points, greenboot and factory-reset state as JSON", false),
        cap("open_page", "Open a page: params {\"page\": \"dashboard|backups|rollbacks|reset|destinations\"}", false),
        cap("back_up_now", "Start an encrypted backup to the USB backup drive now", false),
        cap("refresh", "Re-read drives, backups and rollback points", false),
        cap("prepare_rollback", "Open the confirmation to roll back to the previous system version; the person confirms and authenticates", true),
    ]
}

fn result(ok: bool, message: impl Into<String>, data_json: Option<String>) -> String {
    serde_json::to_string(&AutomationResult {
        ok,
        message: message.into(),
        data_json,
    })
    .unwrap_or_default()
}

pub struct AutomationService {
    shared: SharedState,
}

impl AutomationService {
    fn push(&self, cmd: UiCommand) {
        if let Ok(mut s) = self.shared.lock() {
            s.inbox.push_back(cmd);
        }
    }
}

#[zbus::interface(name = "org.ultima.AppAutomation")]
impl AutomationService {
    fn get_capabilities(&self) -> String {
        serde_json::to_string(&capabilities()).unwrap_or_default()
    }

    fn execute_action(&self, action_id: &str, params_json: &str) -> String {
        match action_id {
            "get_status" => {
                let json = self.shared.lock().map(|s| s.status_json.clone()).unwrap_or_default();
                result(true, "status", Some(json))
            }
            "open_page" => {
                let page = serde_json::from_str::<serde_json::Value>(params_json)
                    .ok()
                    .and_then(|v| v.get("page").and_then(|p| p.as_str()).map(str::to_string))
                    .unwrap_or_default();
                if PAGE_IDS.contains(&page.as_str()) {
                    self.push(UiCommand::OpenPage(page.clone()));
                    result(true, format!("Opened {page}"), None)
                } else {
                    result(false, format!("Unknown page '{page}'. Pages: {}", PAGE_IDS.join(", ")), None)
                }
            }
            "back_up_now" => {
                self.push(UiCommand::BackUpNow);
                result(true, "Backup requested", None)
            }
            "refresh" => {
                self.push(UiCommand::Refresh);
                result(true, "Refreshing", None)
            }
            "prepare_rollback" => {
                self.push(UiCommand::PrepareRollback);
                result(true, "The rollback confirmation is open; the person must confirm it", None)
            }
            other => result(false, format!("Unknown action '{other}'"), None),
        }
    }

    fn get_active_context(&self) -> String {
        let page = self.shared.lock().map(|s| s.active_page.clone()).unwrap_or_default();
        serde_json::to_string(&ActiveAppContext {
            app_id: APP_ID.to_string(),
            active_uri: Some(format!("ultima-backup://{page}")),
            selection: Vec::new(),
        })
        .unwrap_or_default()
    }
}

async fn serve(shared: SharedState) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::session()?
        .name(APP_ID)?
        .serve_at(OBJECT_PATH, AutomationService { shared })?
        .build()
        .await
}

/// Serves the interface on its own thread for the life of the process. If the name is
/// taken (another instance runs) it logs and gives up; the window still works.
pub fn spawn_service(shared: SharedState) {
    let spawned = std::thread::Builder::new()
        .name("ultima-backup-dbus".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::warn!("no runtime for D-Bus: {e}");
                    return;
                }
            };
            rt.block_on(async move {
                match serve(shared).await {
                    Ok(_conn) => std::future::pending::<()>().await,
                    Err(e) => tracing::warn!("org.ultima.AppAutomation not served: {e}"),
                }
            });
        });
    if let Err(e) = spawned {
        tracing::warn!("could not start the D-Bus thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> AutomationService {
        AutomationService {
            shared: Arc::new(Mutex::new(Shared::default())),
        }
    }

    #[test]
    fn capabilities_never_include_reset_or_direct_rollback() {
        let caps = capabilities();
        assert!(caps.iter().all(|c| !c.action_id.contains("reset")));
        assert!(caps.iter().all(|c| c.action_id != "roll_back" && c.action_id != "rollback"));
        assert!(caps.iter().find(|c| c.action_id == "prepare_rollback").unwrap().requires_confirmation);
    }

    #[test]
    fn actions_queue_ui_commands() {
        let s = service();
        let r: AutomationResult = serde_json::from_str(&s.execute_action("open_page", r#"{"page":"rollbacks"}"#)).unwrap();
        assert!(r.ok);
        let r: AutomationResult = serde_json::from_str(&s.execute_action("open_page", r#"{"page":"nope"}"#)).unwrap();
        assert!(!r.ok);
        let r: AutomationResult = serde_json::from_str(&s.execute_action("factory_reset", "{}")).unwrap();
        assert!(!r.ok);
        s.execute_action("back_up_now", "{}");
        let inbox: Vec<UiCommand> = s.shared.lock().unwrap().inbox.drain(..).collect();
        assert_eq!(inbox, [UiCommand::OpenPage("rollbacks".into()), UiCommand::BackUpNow]);
    }

    #[test]
    fn context_names_the_app() {
        let s = service();
        s.shared.lock().unwrap().active_page = "reset".into();
        let ctx: ActiveAppContext = serde_json::from_str(&s.get_active_context()).unwrap();
        assert_eq!(ctx.app_id, "org.ultima.Backup");
        assert_eq!(ctx.active_uri.as_deref(), Some("ultima-backup://reset"));
    }
}
