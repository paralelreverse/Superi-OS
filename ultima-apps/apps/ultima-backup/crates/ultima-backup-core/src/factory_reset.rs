//! "Reset This PC": `systemd-factory-reset` (systemd 258+).
//!
//! `request` sets the `FactoryResetRequest` EFI variable; the reset itself runs on the
//! next boot (systemd-repart erases partitions marked `FactoryReset=yes`). Requesting
//! and cancelling need root and go through the polkit helper; reading the status does not.

use crate::command::{CommandOutput, CommandSpec};
use serde::Serialize;

pub const FACTORY_RESET_BIN: &str = "/usr/lib/systemd/systemd-factory-reset";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FactoryResetState {
    /// The firmware or system cannot do it (`unsupported`).
    Unsupported,
    /// Nothing requested (`unspecified`).
    Unspecified,
    /// Turned off on the kernel command line (`off`).
    Off,
    /// A reset is running right now (`on`).
    InProgress,
    /// A reset ran on this boot and finished (`complete`).
    Complete,
    /// A reset will run on the next boot (`pending`).
    Pending,
    /// The tool is missing (systemd older than 258) or could not be run.
    Unavailable,
}

impl FactoryResetState {
    /// Whether a new reset may be requested.
    pub fn can_request(self) -> bool {
        matches!(self, FactoryResetState::Unspecified | FactoryResetState::Complete)
    }

    pub fn description(self) -> &'static str {
        match self {
            FactoryResetState::Unsupported => {
                "This PC can't be reset with one click. To start from zero, install ProtOS again from the USB stick."
            }
            FactoryResetState::Unspecified => "Ready. No reset is scheduled.",
            FactoryResetState::Off => "Factory reset is turned off on this PC.",
            FactoryResetState::InProgress => "A factory reset is running.",
            FactoryResetState::Complete => "This PC was reset to its factory state on this start-up.",
            FactoryResetState::Pending => "A factory reset will run the next time this PC starts.",
            FactoryResetState::Unavailable => {
                "This PC can't be reset with one click. To start from zero, install ProtOS again from the USB stick."
            }
        }
    }
}

pub fn status_command() -> CommandSpec {
    CommandSpec::new(FACTORY_RESET_BIN).arg("status")
}

/// Reads `systemd-factory-reset status`: a word on stdout, and exit status 0 (not in
/// effect), 10 (running) or 11 (pending).
pub fn parse_status(output: &CommandOutput) -> FactoryResetState {
    let word = output
        .stdout
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match word.as_str() {
        "unsupported" => FactoryResetState::Unsupported,
        "unspecified" => FactoryResetState::Unspecified,
        "off" => FactoryResetState::Off,
        "on" => FactoryResetState::InProgress,
        "complete" => FactoryResetState::Complete,
        "pending" => FactoryResetState::Pending,
        _ => match output.code {
            Some(10) => FactoryResetState::InProgress,
            Some(11) => FactoryResetState::Pending,
            _ => FactoryResetState::Unavailable,
        },
    }
}

/// Restarts the PC through logind; allowed for the active local user.
pub fn reboot_command() -> CommandSpec {
    CommandSpec::new("systemctl").arg("reboot")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(code: Option<i32>, stdout: &str) -> CommandOutput {
        CommandOutput {
            code,
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    #[test]
    fn parses_words() {
        assert_eq!(parse_status(&out(Some(0), "unspecified\n")), FactoryResetState::Unspecified);
        assert_eq!(parse_status(&out(Some(0), "unsupported")), FactoryResetState::Unsupported);
        assert_eq!(parse_status(&out(Some(0), "off")), FactoryResetState::Off);
        assert_eq!(parse_status(&out(Some(10), "on")), FactoryResetState::InProgress);
        assert_eq!(parse_status(&out(Some(0), "complete")), FactoryResetState::Complete);
        assert_eq!(parse_status(&out(Some(11), "pending\n")), FactoryResetState::Pending);
    }

    #[test]
    fn falls_back_to_exit_codes() {
        assert_eq!(parse_status(&out(Some(11), "")), FactoryResetState::Pending);
        assert_eq!(parse_status(&out(Some(10), "")), FactoryResetState::InProgress);
        assert_eq!(parse_status(&out(Some(1), "")), FactoryResetState::Unavailable);
        assert_eq!(
            parse_status(&CommandOutput::failed_to_start("No such file or directory")),
            FactoryResetState::Unavailable
        );
    }

    #[test]
    fn only_idle_states_allow_a_request() {
        assert!(FactoryResetState::Unspecified.can_request());
        assert!(FactoryResetState::Complete.can_request());
        for s in [
            FactoryResetState::Unsupported,
            FactoryResetState::Off,
            FactoryResetState::InProgress,
            FactoryResetState::Pending,
            FactoryResetState::Unavailable,
        ] {
            assert!(!s.can_request(), "{s:?}");
        }
    }

    #[test]
    fn commands() {
        assert_eq!(status_command().display(), "/usr/lib/systemd/systemd-factory-reset status");
        assert_eq!(reboot_command().display(), "systemctl reboot");
    }
}
