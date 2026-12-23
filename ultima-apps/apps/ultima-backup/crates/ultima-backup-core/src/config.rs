//! The user's backup settings, stored at `~/.config/ultima/backup.json`.

use crate::borg::Retention;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DEFAULT_REPO_DIR: &str = "ProtOS-Backup";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Interval {
    Hourly,
    #[default]
    Daily,
    Weekly,
}

impl Interval {
    pub const ALL: [Interval; 3] = [Interval::Hourly, Interval::Daily, Interval::Weekly];

    pub fn secs(self) -> u64 {
        match self {
            Interval::Hourly => 3600,
            Interval::Daily => 86_400,
            Interval::Weekly => 7 * 86_400,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Interval::Hourly => "Every hour",
            Interval::Daily => "Every day",
            Interval::Weekly => "Every week",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupConfig {
    /// Filesystem UUID of the backup drive.
    pub drive_uuid: Option<String>,
    /// Its label when it was chosen, for showing while it is unplugged.
    pub drive_label: Option<String>,
    /// Folder on the drive that holds the borg repository.
    pub repo_dir: String,
    /// Back up on its own when the drive is plugged in and a backup is due.
    pub automatic: bool,
    pub interval: Interval,
    /// Folders to back up; empty means the home folder.
    pub sources: Vec<String>,
    /// Extra fnmatch patterns to skip, on top of the defaults.
    pub extra_excludes: Vec<String>,
    pub retention: Retention,
    /// Unix time of the last backup that finished.
    pub last_success_unix: Option<u64>,
    /// Short description of the last backup, e.g. `1.2 GB new · 42 files`.
    pub last_summary: Option<String>,
    /// The last error, cleared by the next success.
    pub last_error: Option<String>,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            drive_uuid: None,
            drive_label: None,
            repo_dir: DEFAULT_REPO_DIR.to_string(),
            automatic: true,
            interval: Interval::Daily,
            sources: Vec::new(),
            extra_excludes: Vec::new(),
            retention: Retention::default(),
            last_success_unix: None,
            last_summary: None,
            last_error: None,
        }
    }
}

impl BackupConfig {
    /// The repository folder name, falling back to the default if the stored one is unsafe.
    pub fn repo_dir(&self) -> &str {
        if crate::is_safe_token(&self.repo_dir) {
            &self.repo_dir
        } else {
            DEFAULT_REPO_DIR
        }
    }

    /// The drive UUID, if it is set and safe to use.
    pub fn drive_uuid(&self) -> Option<&str> {
        self.drive_uuid.as_deref().filter(|u| crate::is_safe_token(u))
    }

    pub fn is_due(&self, now: u64) -> bool {
        self.automatic
            && self.drive_uuid().is_some()
            && match self.last_success_unix {
                None => true,
                Some(last) => now >= last.saturating_add(self.interval.secs()),
            }
    }

    /// When the next automatic backup is due (Unix seconds), if automatic backups are on.
    pub fn next_due(&self) -> Option<u64> {
        if !self.automatic || self.drive_uuid().is_none() {
            return None;
        }
        Some(
            self.last_success_unix
                .map(|last| last.saturating_add(self.interval.secs()))
                .unwrap_or(0),
        )
    }

    /// Folders to back up.
    pub fn sources(&self, home: &str) -> Vec<String> {
        if self.sources.is_empty() {
            vec![home.to_string()]
        } else {
            self.sources.clone()
        }
    }

    /// Patterns to skip: caches, Trash, Flatpak app caches, plus the user's own.
    pub fn excludes(&self, home: &str) -> Vec<String> {
        let mut out: Vec<String> = [
            ".cache",
            ".local/share/Trash",
            ".var/app/*/cache",
            ".local/share/containers",
            ".local/share/Steam/steamapps",
        ]
        .iter()
        .map(|rel| format!("{home}/{rel}"))
        .collect();
        out.extend(self.extra_excludes.iter().cloned());
        out
    }
}

/// `$XDG_CONFIG_HOME/ultima/backup.json`, or `~/.config/ultima/backup.json`.
pub fn config_path(xdg_config_home: Option<&str>, home: &str) -> PathBuf {
    let base = match xdg_config_home {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(home).join(".config"),
    };
    base.join("ultima").join("backup.json")
}

/// Reads settings; anything unreadable gives the defaults.
pub fn parse_config(raw: &str) -> BackupConfig {
    serde_json::from_str(raw).unwrap_or_default()
}

pub fn serialize_config(config: &BackupConfig) -> String {
    serde_json::to_string_pretty(config).unwrap_or_else(|_| "{}".to_string())
}

/// Where the borg repository is on a mounted drive.
pub fn repo_location(mountpoint: &str, repo_dir: &str) -> String {
    format!("{}/{}", mountpoint.trim_end_matches('/'), repo_dir)
}

/// A problem with a new backup password, or `None` if it is fine.
pub fn passphrase_problem(passphrase: &str, confirmation: &str) -> Option<&'static str> {
    if passphrase.chars().count() < 8 {
        Some("Use at least 8 characters.")
    } else if passphrase != confirmation {
        Some("The two passwords don't match.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_round_trip() {
        let cfg = BackupConfig::default();
        assert!(cfg.automatic);
        assert_eq!(cfg.interval, Interval::Daily);
        assert_eq!(parse_config(&serialize_config(&cfg)), cfg);
        assert_eq!(parse_config("garbage"), cfg);
        // Missing fields fall back to defaults.
        let partial = parse_config(r#"{"drive_uuid": "1A2B-3C4D", "interval": "weekly"}"#);
        assert_eq!(partial.drive_uuid(), Some("1A2B-3C4D"));
        assert_eq!(partial.interval, Interval::Weekly);
        assert_eq!(partial.repo_dir(), "ProtOS-Backup");
    }

    #[test]
    fn unsafe_values_are_ignored() {
        let cfg = parse_config(r#"{"drive_uuid": "x y", "repo_dir": "../../etc"}"#);
        assert_eq!(cfg.drive_uuid(), None);
        assert_eq!(cfg.repo_dir(), "ProtOS-Backup");
        assert!(!cfg.is_due(1_000_000));
    }

    #[test]
    fn due_logic() {
        let mut cfg = BackupConfig {
            drive_uuid: Some("1A2B-3C4D".into()),
            ..Default::default()
        };
        assert!(cfg.is_due(10));
        assert_eq!(cfg.next_due(), Some(0));
        cfg.last_success_unix = Some(1_000);
        assert!(!cfg.is_due(1_000 + 86_399));
        assert!(cfg.is_due(1_000 + 86_400));
        assert_eq!(cfg.next_due(), Some(87_400));
        cfg.interval = Interval::Hourly;
        assert!(cfg.is_due(4_600));
        cfg.automatic = false;
        assert!(!cfg.is_due(u64::MAX));
        assert_eq!(cfg.next_due(), None);
    }

    #[test]
    fn sources_and_excludes() {
        let cfg = BackupConfig::default();
        assert_eq!(cfg.sources("/var/home/me"), ["/var/home/me"]);
        let ex = cfg.excludes("/var/home/me");
        assert!(ex.contains(&"/var/home/me/.cache".to_string()));
        assert!(ex.contains(&"/var/home/me/.var/app/*/cache".to_string()));
        let custom = BackupConfig {
            sources: vec!["/var/home/me/Documents".into()],
            extra_excludes: vec!["*.iso".into()],
            ..Default::default()
        };
        assert_eq!(custom.sources("/var/home/me"), ["/var/home/me/Documents"]);
        assert_eq!(custom.excludes("/h").last().map(String::as_str), Some("*.iso"));
    }

    #[test]
    fn paths() {
        assert_eq!(
            config_path(None, "/var/home/me"),
            PathBuf::from("/var/home/me/.config/ultima/backup.json")
        );
        assert_eq!(
            config_path(Some("/x"), "/var/home/me"),
            PathBuf::from("/x/ultima/backup.json")
        );
        assert_eq!(config_path(Some(""), "/h"), PathBuf::from("/h/.config/ultima/backup.json"));
        assert_eq!(
            repo_location("/run/media/me/Backup_SSD/", "ProtOS-Backup"),
            "/run/media/me/Backup_SSD/ProtOS-Backup"
        );
    }

    #[test]
    fn passphrases() {
        assert_eq!(passphrase_problem("short", "short"), Some("Use at least 8 characters."));
        assert_eq!(
            passphrase_problem("long enough", "long enougH"),
            Some("The two passwords don't match.")
        );
        assert_eq!(passphrase_problem("long enough", "long enough"), None);
    }
}
