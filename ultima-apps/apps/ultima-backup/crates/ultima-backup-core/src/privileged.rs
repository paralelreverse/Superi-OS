//! Root-only actions, run by `ultima-backup-helper` started through `pkexec`.
//!
//! The helper accepts exactly one fixed verb and runs one fixed command for it. The
//! polkit policy (`packaging/polkit-1/actions/org.ultima.backup.policy`) maps each verb
//! to its own action through the `exec.path` + `exec.argv1` annotations, so a rollback
//! and a factory reset show different prompts and keep different authorizations.

use crate::command::{CommandOutput, CommandSpec};

pub const PKEXEC: &str = "/usr/bin/pkexec";
pub const HELPER_PATH: &str = "/usr/libexec/ultima/ultima-backup-helper";
pub const BOOTC_BIN: &str = "/usr/bin/bootc";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperVerb {
    /// `bootc rollback`: boot the previous deployment next (or undo a queued rollback).
    Rollback,
    /// `systemd-factory-reset request`: erase and reset on the next boot.
    FactoryResetRequest,
    /// `systemd-factory-reset cancel`.
    FactoryResetCancel,
}

impl HelperVerb {
    pub const ALL: [HelperVerb; 3] = [
        HelperVerb::Rollback,
        HelperVerb::FactoryResetRequest,
        HelperVerb::FactoryResetCancel,
    ];

    pub fn as_arg(self) -> &'static str {
        match self {
            HelperVerb::Rollback => "rollback",
            HelperVerb::FactoryResetRequest => "factory-reset",
            HelperVerb::FactoryResetCancel => "cancel-factory-reset",
        }
    }

    pub fn from_arg(arg: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_arg() == arg)
    }

    /// The polkit action that authorizes it.
    pub fn polkit_action(self) -> &'static str {
        match self {
            HelperVerb::Rollback => "org.ultima.backup.rollback",
            HelperVerb::FactoryResetRequest => "org.ultima.backup.factory-reset",
            HelperVerb::FactoryResetCancel => "org.ultima.backup.cancel-factory-reset",
        }
    }

    /// Destructive verbs need the typed confirmation in the UI first.
    pub fn is_destructive(self) -> bool {
        matches!(self, HelperVerb::FactoryResetRequest)
    }
}

/// What the app runs (as the user) to ask for the action.
pub fn pkexec_command(verb: HelperVerb) -> CommandSpec {
    CommandSpec::new(PKEXEC).arg(HELPER_PATH).arg(verb.as_arg())
}

/// What the helper runs as root for a verb. Fixed programs, fixed arguments.
pub fn root_command(verb: HelperVerb) -> CommandSpec {
    match verb {
        HelperVerb::Rollback => CommandSpec::new(BOOTC_BIN).arg("rollback"),
        HelperVerb::FactoryResetRequest => {
            CommandSpec::new(crate::factory_reset::FACTORY_RESET_BIN).arg("request")
        }
        HelperVerb::FactoryResetCancel => {
            CommandSpec::new(crate::factory_reset::FACTORY_RESET_BIN).arg("cancel")
        }
    }
}

/// The helper's argument check: exactly one known verb, nothing else.
pub fn parse_helper_args(args: &[String]) -> Result<HelperVerb, String> {
    match args {
        [one] => HelperVerb::from_arg(one).ok_or_else(|| format!("unknown action: {one}")),
        [] => Err("no action given".to_string()),
        _ => Err("exactly one action is accepted".to_string()),
    }
}

/// Plain-language reason a `pkexec` run did not succeed.
pub fn describe_failure(output: &CommandOutput) -> String {
    match output.code {
        // pkexec: the prompt was dismissed, or the user is not allowed.
        Some(126) => "The password prompt was cancelled, or this account isn't allowed to do that.".to_string(),
        // pkexec: not authorized / the helper is missing.
        Some(127) => "Not authorized, or the ProtOS helper is not installed.".to_string(),
        None => format!("Could not ask for permission: {}", output.error_summary(1)),
        Some(_) => output.error_summary(3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbs_round_trip() {
        for v in HelperVerb::ALL {
            assert_eq!(HelperVerb::from_arg(v.as_arg()), Some(v));
            assert!(v.polkit_action().starts_with("org.ultima.backup."));
        }
        assert_eq!(HelperVerb::from_arg("Rollback"), None);
        assert!(HelperVerb::FactoryResetRequest.is_destructive());
        assert!(!HelperVerb::Rollback.is_destructive());
        assert!(!HelperVerb::FactoryResetCancel.is_destructive());
    }

    #[test]
    fn pkexec_runs_only_the_helper() {
        let spec = pkexec_command(HelperVerb::Rollback);
        assert_eq!(spec.program, "/usr/bin/pkexec");
        assert_eq!(spec.args, ["/usr/libexec/ultima/ultima-backup-helper", "rollback"]);
        assert_eq!(
            pkexec_command(HelperVerb::FactoryResetRequest).args,
            ["/usr/libexec/ultima/ultima-backup-helper", "factory-reset"]
        );
    }

    #[test]
    fn root_commands_are_fixed() {
        assert_eq!(root_command(HelperVerb::Rollback).display(), "/usr/bin/bootc rollback");
        assert_eq!(
            root_command(HelperVerb::FactoryResetRequest).display(),
            "/usr/lib/systemd/systemd-factory-reset request"
        );
        assert_eq!(
            root_command(HelperVerb::FactoryResetCancel).display(),
            "/usr/lib/systemd/systemd-factory-reset cancel"
        );
        // Rollback never reboots by itself: the UI offers "Restart Now" separately.
        assert!(!root_command(HelperVerb::Rollback).args.iter().any(|a| a == "--apply"));
    }

    #[test]
    fn helper_args_are_strict() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_helper_args(&a(&["rollback"])), Ok(HelperVerb::Rollback));
        assert_eq!(parse_helper_args(&a(&["factory-reset"])), Ok(HelperVerb::FactoryResetRequest));
        assert!(parse_helper_args(&a(&[])).is_err());
        assert!(parse_helper_args(&a(&["rollback", "--apply"])).is_err());
        assert!(parse_helper_args(&a(&["sh"])).is_err());
        assert!(parse_helper_args(&a(&["rollback;reboot"])).is_err());
    }

    #[test]
    fn failure_messages() {
        let out = |code| CommandOutput {
            code,
            stdout: String::new(),
            stderr: "error: boom".into(),
        };
        assert!(describe_failure(&out(Some(126))).contains("cancelled"));
        assert!(describe_failure(&out(Some(127))).contains("Not authorized"));
        assert_eq!(describe_failure(&out(Some(1))), "error: boom");
        assert!(describe_failure(&out(None)).starts_with("Could not ask"));
    }
}
