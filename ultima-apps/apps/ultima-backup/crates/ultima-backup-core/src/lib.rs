//! Pure logic for Ultima Backup & Recovery (`org.ultima.Backup`).
//!
//! Nothing in this crate starts a process. Every external tool (`borg`, `bootc`,
//! `rpm-ostree`, `lsblk`, `systemctl`, `systemd-factory-reset`, `pkexec`, `secret-tool`)
//! is described by a [`command::CommandSpec`] built by a pure function, and its output is
//! read back by a pure parser. The app and the root helper run the specs. That keeps
//! every unit test here free of side effects, including the destructive ones (rollback
//! and factory reset), which are only ever *built*, never run, by tests.

pub mod bootc;
pub mod borg;
pub mod command;
pub mod config;
pub mod confirm;
pub mod drives;
pub mod factory_reset;
pub mod format;
pub mod greenboot;
pub mod privileged;

/// Application ID, D-Bus well-known name and icon name.
pub const APP_ID: &str = "org.ultima.Backup";
/// Display name.
pub const APP_NAME: &str = "Ultima Backup & Recovery";

/// True if `token` only holds characters that are safe inside a command-line word that
/// another program will split on whitespace (borg splits `BORG_PASSCOMMAND` with shlex).
pub fn is_safe_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 128
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && token != "."
        && token != ".."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_tokens() {
        assert!(is_safe_token("1A2B-3C4D"));
        assert!(is_safe_token("0b6f3c1e-9d2a-4f7e-8a51-2c3d4e5f6a7b"));
        assert!(is_safe_token("UltimaBackup"));
        assert!(!is_safe_token(""));
        assert!(!is_safe_token(".."));
        assert!(!is_safe_token("a b"));
        assert!(!is_safe_token("a;rm"));
        assert!(!is_safe_token("../etc"));
        assert!(!is_safe_token("$(x)"));
    }
}
