//! `ultima-computer-use` daemon & CLI serving `org.ultima.AI.ComputerUse`.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use ultima_computer_use::grounding::request_vlm_plan;
use ultima_computer_use::guard::{
    append_audit_log, check_surface_allowed, default_audit_log_path, make_audit_entry,
    read_recent_audit_entries, validate_step_for_execution, PlannedStep,
};
use ultima_computer_use::readiness::{load_settings, probe_readiness};
use zbus::{interface, ConnectionBuilder};

pub const BUS_NAME: &str = "org.ultima.AI.ComputerUse";
pub const OBJECT_PATH: &str = "/org/ultima/AI/ComputerUse";

struct ComputerUseService {
    aborted: Arc<AtomicBool>,
}

#[interface(name = "org.ultima.AI.ComputerUse")]
impl ComputerUseService {
    async fn get_readiness_json(&self) -> String {
        let settings = load_settings();
        let report = probe_readiness(&settings).await;
        serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
    }

    async fn plan_action_json(
        &self,
        goal: &str,
        screenshot_path: &str,
        active_app: &str,
        active_title: &str,
    ) -> String {
        self.aborted.store(false, Ordering::SeqCst);
        let settings = load_settings();
        if !settings.ai_master_enabled || !settings.computer_use_enabled {
            return serde_json::json!({ "error": "Visual Computer Use is disabled in Settings" })
                .to_string();
        }
        if let Err(e) = check_surface_allowed(active_app, active_title) {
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
                    &make_audit_entry(&step, active_app, active_title, "planned"),
                );
                serde_json::to_string_pretty(&step).unwrap_or_else(|_| "{}".into())
            }
            Err(e) => serde_json::json!({ "error": e.to_string() }).to_string(),
        }
    }

    async fn execute_approved_step_json(
        &self,
        step_json: &str,
        active_app: &str,
        active_title: &str,
        user_confirmed: bool,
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
        if let Err(e) = validate_step_for_execution(
            &step,
            active_app,
            active_title,
            settings.max_steps,
            settings.min_confidence,
            settings.require_step_confirmation,
            user_confirmed,
        ) {
            let _ = append_audit_log(
                &default_audit_log_path(),
                &make_audit_entry(&step, active_app, active_title, &format!("blocked:{e}")),
            );
            return serde_json::json!({ "error": e.to_string() }).to_string();
        }
        let _ = append_audit_log(
            &default_audit_log_path(),
            &make_audit_entry(&step, active_app, active_title, "validated_ready_for_portal"),
        );
        serde_json::json!({
            "status": "approved",
            "step_index": step.step_index,
            "note": "Validated against all safety gates; dispatch via active RemoteDesktop/EIS portal session."
        })
        .to_string()
    }

    fn abort_session(&self) -> bool {
        self.aborted.store(true, Ordering::SeqCst);
        tracing::info!("Computer Use session aborted by caller");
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
            },
        )?
        .build()
        .await?;

    tracing::info!("ultima-computer-use serving org.ultima.AI.ComputerUse over D-Bus");
    std::future::pending::<()>().await;
    Ok(())
}
