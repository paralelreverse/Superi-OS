//! greenboot boot health checks, read from systemd without privileges.

use crate::command::CommandSpec;
use serde::Serialize;

pub const HEALTHCHECK_UNIT: &str = "greenboot-healthcheck.service";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GreenbootStatus {
    /// Enabled, and this boot's checks passed.
    Healthy,
    /// Checks are running now.
    Running,
    /// This boot's checks failed: greenboot will fall back to the previous system.
    Failed,
    /// Installed but switched off.
    Disabled,
    /// Not installed, or systemd could not be asked.
    Unknown,
}

impl GreenbootStatus {
    pub fn label(self) -> &'static str {
        match self {
            GreenbootStatus::Healthy => "✓ Starts are checked",
            GreenbootStatus::Running => "Checking this start…",
            GreenbootStatus::Failed => "⚠ This start had a problem",
            GreenbootStatus::Disabled => "Starts are not checked",
            GreenbootStatus::Unknown => "Starts: not known",
        }
    }

    pub fn is_ok(self) -> bool {
        matches!(self, GreenbootStatus::Healthy | GreenbootStatus::Running)
    }
}

pub fn status_command() -> CommandSpec {
    CommandSpec::new("systemctl").args([
        "show",
        "--property=LoadState",
        "--property=ActiveState",
        "--property=Result",
        "--property=UnitFileState",
        HEALTHCHECK_UNIT,
    ])
}

/// Reads `systemctl show` `Key=Value` lines.
pub fn parse_show(stdout: &str) -> GreenbootStatus {
    let get = |key: &str| {
        stdout
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default()
    };
    let load = get("LoadState");
    let active = get("ActiveState");
    let result = get("Result");
    let file_state = get("UnitFileState");

    if load.is_empty() || load == "not-found" {
        return GreenbootStatus::Unknown;
    }
    // "exec-condition": there was nothing to check, because no update came before this start.
    if active == "failed" || !matches!(result.as_str(), "" | "success" | "exec-condition") {
        return GreenbootStatus::Failed;
    }
    if matches!(file_state.as_str(), "disabled" | "masked" | "masked-runtime") || load == "masked" {
        return GreenbootStatus::Disabled;
    }
    if matches!(active.as_str(), "activating" | "reloading") {
        return GreenbootStatus::Running;
    }
    GreenbootStatus::Healthy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy() {
        let out = "LoadState=loaded\nActiveState=active\nResult=success\nUnitFileState=enabled\n";
        assert_eq!(parse_show(out), GreenbootStatus::Healthy);
        let out = "LoadState=loaded\nActiveState=inactive\nResult=exec-condition\nUnitFileState=enabled\n";
        assert_eq!(parse_show(out), GreenbootStatus::Healthy);
        // oneshot without RemainAfterExit
        let out = "LoadState=loaded\nActiveState=inactive\nResult=success\nUnitFileState=enabled\n";
        assert_eq!(parse_show(out), GreenbootStatus::Healthy);
    }

    #[test]
    fn failed_running_disabled_unknown() {
        assert_eq!(
            parse_show("LoadState=loaded\nActiveState=failed\nResult=exit-code\nUnitFileState=enabled"),
            GreenbootStatus::Failed
        );
        assert_eq!(
            parse_show("LoadState=loaded\nActiveState=activating\nResult=success\nUnitFileState=enabled"),
            GreenbootStatus::Running
        );
        assert_eq!(
            parse_show("LoadState=loaded\nActiveState=inactive\nResult=success\nUnitFileState=disabled"),
            GreenbootStatus::Disabled
        );
        assert_eq!(
            parse_show("LoadState=not-found\nActiveState=inactive\nResult=success\nUnitFileState="),
            GreenbootStatus::Unknown
        );
        assert_eq!(parse_show(""), GreenbootStatus::Unknown);
        assert!(GreenbootStatus::Healthy.is_ok());
        assert!(!GreenbootStatus::Failed.is_ok());
    }

    #[test]
    fn command() {
        let spec = status_command();
        assert_eq!(spec.program, "systemctl");
        assert_eq!(spec.args.first().map(String::as_str), Some("show"));
        assert_eq!(spec.args.last().map(String::as_str), Some(HEALTHCHECK_UNIT));
    }
}
