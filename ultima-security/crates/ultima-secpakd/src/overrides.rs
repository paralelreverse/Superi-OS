//! Safe handling of per-app Flatpak override files (`~/.local/share/flatpak/overrides/<app_id>`).
//!
//! Rules:
//! - Never write outside the overrides directory: the app ID must be a valid Flatpak ID.
//! - Never silently replace an override that `ultima-secpakd` did not write (for example one
//!   made with Flatseal or `flatpak override`). It is either left alone or, when the user
//!   explicitly asked for hardening, backed up first.
//! - Apps that were installed before `ultima-secpakd` first ran are not hardened
//!   automatically, so enabling Ultima on an existing system doesn't change how they behave.

use crate::auditor::MANAGED_HEADER;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_security_core::validate::is_valid_flatpak_app_id;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideWrite {
    Written,
    /// An override the user (or another tool) wrote already exists and was left untouched.
    SkippedUserOwned,
}

pub fn default_override_backup_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/security/flatpak-override-backups")
}

pub fn default_preexisting_apps_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/security/preexisting-flatpaks.json")
}

/// True when the override file exists and was written by `ultima-secpakd`.
pub fn is_managed_override(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|text| text.starts_with(MANAGED_HEADER))
        .unwrap_or(false)
}

/// Write `text` as the override for `app_id`.
///
/// An existing override that `ultima-secpakd` did not write is left alone unless
/// `replace_user_owned` is set; then it is copied to `backup_dir` first. Only the first
/// backup is kept, so the backup is always the user's original file.
pub fn write_managed_override(
    overrides_dir: &Path,
    backup_dir: &Path,
    app_id: &str,
    text: &str,
    replace_user_owned: bool,
) -> io::Result<OverrideWrite> {
    if !is_valid_flatpak_app_id(app_id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid Flatpak app ID: {app_id:?}"),
        ));
    }
    let target = overrides_dir.join(app_id);
    if target.exists() && !is_managed_override(&target) {
        if !replace_user_owned {
            return Ok(OverrideWrite::SkippedUserOwned);
        }
        fs::create_dir_all(backup_dir)?;
        let backup = backup_dir.join(app_id);
        if !backup.exists() {
            fs::copy(&target, &backup)?;
        }
    }
    fs::create_dir_all(overrides_dir)?;
    let tmp = overrides_dir.join(format!(".{app_id}.ultima-tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &target)?;
    Ok(OverrideWrite::Written)
}

/// Flatpak apps that were already installed the first time `ultima-secpakd` ran.
#[derive(Debug, Clone, Default)]
pub struct PreexistingApps {
    ids: BTreeSet<String>,
}

impl PreexistingApps {
    /// Load the recorded list, or record `installed_now` as the list on first run.
    pub fn load_or_record(path: &Path, installed_now: &[String]) -> Self {
        if let Some(ids) = fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<BTreeSet<String>>(&text).ok())
        {
            return Self { ids };
        }
        let ids: BTreeSet<String> = installed_now.iter().cloned().collect();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let json = serde_json::to_string_pretty(&ids).unwrap_or_else(|_| "[]".into());
        if let Err(err) = fs::write(path, json) {
            tracing::warn!(%err, path = %path.display(), "Could not record pre-existing Flatpak apps");
        }
        Self { ids }
    }

    pub fn contains(&self, app_id: &str) -> bool {
        self.ids.contains(app_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ultima_secpak_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn never_replaces_user_owned_override_silently_and_backs_it_up_on_request() {
        let root = scratch_dir("overrides");
        let overrides = root.join("overrides");
        let backups = root.join("backups");
        fs::create_dir_all(&overrides).unwrap();
        let user_file = "[Context]\nfilesystems=home;\n";
        fs::write(overrides.join("org.example.App"), user_file).unwrap();
        let managed = format!("{MANAGED_HEADER} (test)\n[Context]\nfilesystems=!home;\n");

        let res = write_managed_override(&overrides, &backups, "org.example.App", &managed, false).unwrap();
        assert_eq!(res, OverrideWrite::SkippedUserOwned);
        assert_eq!(fs::read_to_string(overrides.join("org.example.App")).unwrap(), user_file);

        let res = write_managed_override(&overrides, &backups, "org.example.App", &managed, true).unwrap();
        assert_eq!(res, OverrideWrite::Written);
        assert_eq!(fs::read_to_string(backups.join("org.example.App")).unwrap(), user_file);
        assert!(is_managed_override(&overrides.join("org.example.App")));

        // Managed files are rewritten freely, and the original backup is kept.
        let res = write_managed_override(&overrides, &backups, "org.example.App", &managed, false).unwrap();
        assert_eq!(res, OverrideWrite::Written);
        assert_eq!(fs::read_to_string(backups.join("org.example.App")).unwrap(), user_file);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_app_ids_that_escape_the_overrides_dir() {
        let root = scratch_dir("escape");
        let overrides = root.join("overrides");
        let backups = root.join("backups");
        for bad in ["../../.bashrc", "/tmp/evil", "org.example.App/../../x", ""] {
            let err = write_managed_override(&overrides, &backups, bad, "x", true).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn records_preexisting_apps_once() {
        let root = scratch_dir("preexisting");
        let path = root.join("preexisting.json");
        let first = PreexistingApps::load_or_record(&path, &["org.example.Old".to_string()]);
        assert!(first.contains("org.example.Old"));

        let later = PreexistingApps::load_or_record(
            &path,
            &["org.example.Old".to_string(), "org.example.New".to_string()],
        );
        assert!(later.contains("org.example.Old"));
        assert!(!later.contains("org.example.New"));
        let _ = fs::remove_dir_all(&root);
    }
}
