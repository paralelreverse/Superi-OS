//! `ultima-computer-use` daemon & CLI serving `org.ultima.AI.ComputerUse`.
//!
//! Security model:
//! - Never accepts caller-supplied `active_app`, `active_title`, or `user_confirmed`.
//! - Queries the real focused window directly from `cosmic-comp` (`zcosmic_toplevel_info_v1`).
//! - Launches its own `libcosmic` confirmation dialog subprocess (`--confirm-dialog`) when
//!   confirmation is required.
//! - Actually opens and dispatches through an XDG Desktop Portal RemoteDesktop session.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use ultima_computer_use::compositor::query_focused_window;
use ultima_computer_use::confirm_ui::{run_confirm_dialog, ConfirmFlags};
use ultima_computer_use::grounding::request_vlm_plan;
use ultima_computer_use::guard::{
    append_audit_log, check_surface_allowed, default_audit_log_path, make_audit_entry,
    read_recent_audit_entries, validate_step_for_execution, PlannedStep,
};
use ultima_computer_use::portal::{
    dispatch_portal_action, open_remote_desktop_session, ActivePortalSession,
    RemoteDesktopPortalProxy,
};
use ultima_computer_use::readiness::{load_settings, probe_readiness};
use zbus::{interface, ConnectionBuilder};

pub const BUS_NAME: &str = "org.ultima.AI.ComputerUse";
pub const OBJECT_PATH: &str = "/org/ultima/AI/ComputerUse";

struct ComputerUseService {
    aborted: Arc<AtomicBool>,
    session: Arc<AsyncMutex<Option<ActivePortalSession>>>,
}

fn prompt_user_via_daemon_ui(step_json: &str, app_id: &str, title: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    Command::new(exe)
        .args(["--confirm-dialog", step_json, app_id, title])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[interface(name = "org.ultima.AI.ComputerUse")]
impl ComputerUseService {
    async fn get_readiness_json(&self) -> String {
        let settings = load_settings();
        let report = probe_readiness(&settings).await;
        serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
    }

    async fn plan_action_json(&self, goal: &str, screenshot_path: &str) -> String {
        self.aborted.store(false, Ordering::SeqCst);
        let settings = load_settings();
        if !settings.ai_master_enabled || !settings.computer_use_enabled {
            return serde_json::json!({ "error": "Visual Computer Use is disabled in Settings" })
                .to_string();
        }
        // Always read focused window directly from cosmic-comp (never trust caller).
        let focused = match query_focused_window() {
            Ok(w) => w,
            Err(e) => return serde_json::json!({ "error": e.to_string() }).to_string(),
        };
        if let Err(e) = check_surface_allowed(&focused.app_id, &focused.title) {
            return serde_json::json!({ "error": e.to_string() }).to_string();
        }
        let Ok(bytes) = fs::read(Path::new(screenshot_path)) else {
            return serde_json::json!({ "error": format!("Cannot read screenshot: {screenshot_path}") })
                .to_string();
        };
        match request_vlm_plan(&settings, goal, &bytes, 1).await {
            Ok(step) => {
                let _ = append_audit_log(
                    &default_audit_log_path(),
                    &make_audit_entry(&step, &focused.app_id, &focused.title, "planned"),
                );
                serde_json::to_string_pretty(&step).unwrap_or_else(|_| "{}".into())
            }
            Err(e) => serde_json::json!({ "error": e.to_string() }).to_string(),
        }
    }

    async fn execute_approved_step_json(
        &self,
        step_json: &str,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> String {
        if self.aborted.load(Ordering::SeqCst) {
            return serde_json::json!({ "status": "aborted" }).to_string();
        }
        let settings = load_settings();
        if !settings.ai_master_enabled || !settings.computer_use_enabled {
            return serde_json::json!({ "error": "Visual Computer Use is disabled in Settings" })
                .to_string();
        }
        let step: PlannedStep = match serde_json::from_str(step_json) {
            Ok(s) => s,
            Err(e) => return serde_json::json!({ "error": e.to_string() }).to_string(),
        };

        // 1. Verify active surface from cosmic-comp (fail closed).
        let focused = match query_focused_window() {
            Ok(w) => w,
            Err(e) => {
                let _ = append_audit_log(
                    &default_audit_log_path(),
                    &make_audit_entry(&step, "<unverified>", "<unverified>", &format!("blocked:{e}")),
                );
                return serde_json::json!({ "error": e.to_string() }).to_string();
            }
        };

        // 2. Obtain real user confirmation through the daemon's own UI dialog when needed.
        let needs_confirm = settings.require_step_confirmation || step.requires_confirmation;
        let user_confirmed = if needs_confirm {
            let sj = step_json.to_string();
            let app = focused.app_id.clone();
            let title = focused.title.clone();
            tokio::task::spawn_blocking(move || prompt_user_via_daemon_ui(&sj, &app, &title))
                .await
                .unwrap_or(false)
        } else {
            true
        };

        if let Err(e) = validate_step_for_execution(
            &step,
            &focused.app_id,
            &focused.title,
            settings.max_steps,
            settings.min_confidence,
            settings.require_step_confirmation,
            user_confirmed,
        ) {
            let _ = append_audit_log(
                &default_audit_log_path(),
                &make_audit_entry(&step, &focused.app_id, &focused.title, &format!("blocked:{e}")),
            );
            return serde_json::json!({ "error": e.to_string() }).to_string();
        }

        // 3. Ensure an active XDG Desktop Portal RemoteDesktop/ScreenCast session exists.
        let mut sess_guard = self.session.lock().await;
        if sess_guard.is_none() {
            match open_remote_desktop_session(conn).await {
                Ok(s) => *sess_guard = Some(s),
                Err(e) => {
                    let _ = append_audit_log(
                        &default_audit_log_path(),
                        &make_audit_entry(
                            &step,
                            &focused.app_id,
                            &focused.title,
                            &format!("portal_error:{e}"),
                        ),
                    );
                    return serde_json::json!({ "error": e.to_string() }).to_string();
                }
            }
        }

        // 4. Actually dispatch the approved input action through the portal session.
        let active = sess_guard.as_ref().unwrap();
        let proxy = match RemoteDesktopPortalProxy::new(&active.connection).await {
            Ok(p) => p,
            Err(e) => return serde_json::json!({ "error": e.to_string() }).to_string(),
        };
        match dispatch_portal_action(
            &proxy,
            &active.session_handle,
            active.stream_node_id,
            &active.monitor,
            &step.action,
        )
        .await
        {
            Ok(()) => {
                let _ = append_audit_log(
                    &default_audit_log_path(),
                    &make_audit_entry(&step, &focused.app_id, &focused.title, "executed"),
                );
                serde_json::json!({
                    "status": "executed",
                    "step_index": step.step_index,
                    "verified_app": focused.app_id,
                })
                .to_string()
            }
            Err(e) => {
                *sess_guard = None;
                let _ = append_audit_log(
                    &default_audit_log_path(),
                    &make_audit_entry(
                        &step,
                        &focused.app_id,
                        &focused.title,
                        &format!("dispatch_error:{e}"),
                    ),
                );
                serde_json::json!({ "error": e.to_string() }).to_string()
            }
        }
    }

    async fn abort_session(&self) -> bool {
        self.aborted.store(true, Ordering::SeqCst);
        let mut sess_guard = self.session.lock().await;
        *sess_guard = None;
        tracing::info!("Computer Use session aborted and portal handle cleared");
        true
    }

    fn get_audit_log_json(&self, limit: u32) -> String {
        let entries = read_recent_audit_entries(&default_audit_log_path(), limit.min(200) as usize);
        serde_json::to_string_pretty(&entries).unwrap_or_else(|_| "[]".into())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_computer_use=info")
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--confirm-dialog") => {
            let flags = ConfirmFlags {
                step_json: args.get(1).cloned().unwrap_or_default(),
                app_id: args.get(2).cloned().unwrap_or_else(|| "<unknown>".into()),
                title: args.get(3).cloned().unwrap_or_else(|| "<unknown>".into()),
            };
            let _ = run_confirm_dialog(flags);
            std::process::exit(1);
        }
        Some("--check") => {
            let settings = load_settings();
            let report = probe_readiness(&settings).await;
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        Some("--audit") => {
            let limit = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(20);
            let entries = read_recent_audit_entries(&default_audit_log_path(), limit);
            println!("{}", serde_json::to_string_pretty(&entries)?);
            return Ok(());
        }
        _ => {}
    }

    let _conn = ConnectionBuilder::session()?
        .name(BUS_NAME)?
        .serve_at(
            OBJECT_PATH,
            ComputerUseService {
                aborted: Arc::new(AtomicBool::new(false)),
                session: Arc::new(AsyncMutex::new(None)),
            },
        )?
        .build()
        .await?;

    tracing::info!("ultima-computer-use serving org.ultima.AI.ComputerUse over D-Bus");
    std::future::pending::<()>().await;
    Ok(())
}
