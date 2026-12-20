//! Safety guardrails, DPI-aware coordinate conversion, protected surface
//! blocklist, step confirmation enforcement, and JSONL audit log.

use crate::ComputerUseError;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const BTN_LEFT: i32 = 0x110;
pub const BTN_RIGHT: i32 = 0x111;
pub const BTN_MIDDLE: i32 = 0x112;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MonitorGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedPoint {
    pub x: u32,
    pub y: u32,
}

impl NormalizedPoint {
    /// Converts normalized `[0..=1000]` coordinates into absolute compositor coordinates.
    pub fn to_monitor_coords(&self, mon: &MonitorGeometry) -> Result<(f64, f64), ComputerUseError> {
        if self.x > 1000 || self.y > 1000 {
            return Err(ComputerUseError::InvalidCoordinate(self.x, self.y));
        }
        let scale = if mon.scale > 0.0 { mon.scale } else { 1.0 };
        let logical_w = mon.width as f64 / scale;
        let logical_h = mon.height as f64 / scale;
        let abs_x = mon.x as f64 + (self.x as f64 / 1000.0) * logical_w;
        let abs_y = mon.y as f64 + (self.y as f64 / 1000.0) * logical_h;
        Ok((abs_x, abs_y))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl MouseButton {
    pub fn linux_code(self) -> i32 {
        match self {
            MouseButton::Left => BTN_LEFT,
            MouseButton::Right => BTN_RIGHT,
            MouseButton::Middle => BTN_MIDDLE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GuiAction {
    MovePointer { point: NormalizedPoint },
    Click { point: NormalizedPoint, button: MouseButton },
    DoubleClick { point: NormalizedPoint },
    RightClick { point: NormalizedPoint },
    Scroll { point: NormalizedPoint, delta_x: i32, delta_y: i32 },
    TypeText { text: String },
    PressKey { key: String },
    Wait { duration_ms: u32 },
    Screenshot,
    Done { summary: String },
    Abort { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedStep {
    pub step_index: u32,
    pub thought: String,
    pub action: GuiAction,
    pub confidence: f32,
    pub requires_confirmation: bool,
}

const BLOCKED_APP_TOKENS: &[&str] = &[
    "keepass",
    "bitwarden",
    "1password",
    "gnome-keyring",
    "seahorse",
    "polkit",
    "pkexec",
    "sudo",
    "greeter",
    "lockscreen",
    "cosmic-greeter",
    "ultima-security",
];

const BLOCKED_TITLE_TOKENS: &[&str] = &[
    "authenticate",
    "authentication required",
    "enter password",
    "master password",
    "unlock keyring",
    "lock screen",
    "sudo password",
    "security & privacy",
    "bitlocker recovery",
];

/// Blocks password managers, Polkit auth prompts, lock screens, and sensitive settings.
pub fn check_surface_allowed(app_id: &str, window_title: &str) -> Result<(), ComputerUseError> {
    let app_l = app_id.to_ascii_lowercase();
    let title_l = window_title.to_ascii_lowercase();
    for tok in BLOCKED_APP_TOKENS {
        if app_l.contains(tok) {
            return Err(ComputerUseError::ProtectedSurface(app_id.to_string()));
        }
    }
    for tok in BLOCKED_TITLE_TOKENS {
        if title_l.contains(tok) {
            return Err(ComputerUseError::ProtectedSurface(window_title.to_string()));
        }
    }
    Ok(())
}

/// Strips dangerous ASCII control characters from synthesized text input.
pub fn sanitize_type_text(input: &str) -> String {
    input
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .take(512)
        .collect()
}

pub fn validate_step_for_execution(
    step: &PlannedStep,
    app_id: &str,
    window_title: &str,
    max_steps: u32,
    min_confidence: f32,
    require_confirmation: bool,
    user_confirmed: bool,
) -> Result<(), ComputerUseError> {
    if step.step_index > max_steps {
        return Err(ComputerUseError::StepBudgetExceeded(
            step.step_index,
            max_steps,
        ));
    }
    check_surface_allowed(app_id, window_title)?;

    match &step.action {
        GuiAction::Abort { .. } | GuiAction::Done { .. } | GuiAction::Screenshot | GuiAction::Wait { .. } => {
            return Ok(());
        }
        _ => {}
    }

    if step.confidence < min_confidence {
        return Err(ComputerUseError::LowConfidence(
            step.confidence,
            min_confidence,
        ));
    }
    if (require_confirmation || step.requires_confirmation) && !user_confirmed {
        return Err(ComputerUseError::ConfirmationRequired(step.step_index));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub timestamp_rfc3339: String,
    pub step_index: u32,
    pub app_id: String,
    pub window_title: String,
    pub action: GuiAction,
    pub confidence: f32,
    pub outcome: String,
}

pub fn default_audit_log_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/computer-use-audit.jsonl")
}

pub fn append_audit_log(path: &Path, entry: &AuditEntry) -> Result<(), ComputerUseError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let line = serde_json::to_string(entry)?;
    writeln!(file, "{line}")?;
    Ok(())
}

pub fn read_recent_audit_entries(path: &Path, limit: usize) -> Vec<AuditEntry> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries: Vec<AuditEntry> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<AuditEntry>(l).ok())
        .collect();
    if entries.len() > limit {
        entries.drain(0..entries.len() - limit);
    }
    entries
}

pub fn make_audit_entry(step: &PlannedStep, app_id: &str, window_title: &str, outcome: &str) -> AuditEntry {
    AuditEntry {
        timestamp_rfc3339: Utc::now().to_rfc3339(),
        step_index: step.step_index,
        app_id: app_id.to_string(),
        window_title: window_title.to_string(),
        action: step.action.clone(),
        confidence: step.confidence,
        outcome: outcome.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_normalized_coords_across_hidpi_secondary_monitor() {
        let mon = MonitorGeometry {
            x: 1920,
            y: 0,
            width: 3840,
            height: 2160,
            scale: 2.0,
        };
        let (x, y) = NormalizedPoint { x: 500, y: 250 }.to_monitor_coords(&mon).unwrap();
        assert!((x - 2880.0).abs() < 0.01);
        assert!((y - 270.0).abs() < 0.01);
        assert!(NormalizedPoint { x: 1001, y: 0 }.to_monitor_coords(&mon).is_err());
    }

    #[test]
    fn blocks_protected_surfaces_and_unconfirmed_clicks() {
        assert!(check_surface_allowed("org.keepassxc.KeePassXC", "Vault").is_err());
        assert!(check_surface_allowed("org.gnome.Shell", "Authentication Required").is_err());
        assert!(check_surface_allowed("org.ultima.Settings", "Security & Privacy").is_err());
        assert!(check_surface_allowed("org.ultima.Files", "Downloads").is_ok());

        let step = PlannedStep {
            step_index: 1,
            thought: "Click Open".into(),
            action: GuiAction::Click {
                point: NormalizedPoint { x: 200, y: 300 },
                button: MouseButton::Left,
            },
            confidence: 0.9,
            requires_confirmation: true,
        };
        assert!(matches!(
            validate_step_for_execution(&step, "org.ultima.Files", "Downloads", 12, 0.65, true, false),
            Err(ComputerUseError::ConfirmationRequired(1))
        ));
        assert!(
            validate_step_for_execution(&step, "org.ultima.Files", "Downloads", 12, 0.65, true, true)
                .is_ok()
        );
    }

    #[test]
    fn appends_and_reads_audit_log() {
        let path = std::env::temp_dir().join(format!(
            "ultima_cu_audit_{}.jsonl",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        let step = PlannedStep {
            step_index: 1,
            thought: "test".into(),
            action: GuiAction::Wait { duration_ms: 100 },
            confidence: 1.0,
            requires_confirmation: false,
        };
        append_audit_log(&path, &make_audit_entry(&step, "app", "title", "ok")).unwrap();
        let rows = read_recent_audit_entries(&path, 5);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, "ok");
        let _ = fs::remove_file(&path);
    }
}
