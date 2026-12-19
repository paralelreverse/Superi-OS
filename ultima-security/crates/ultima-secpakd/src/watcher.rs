//! Automatic Flatpak installation sweep & `notify` watcher auditing newly installed
//! Flatpak apps via `flatpak info --show-metadata` and applying strict per-app overrides.

use crate::auditor::generate_per_app_override;
use crate::overrides::{is_managed_override, write_managed_override, OverrideWrite, PreexistingApps};
use crate::store::PolicyStore;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_security_core::policy::{AppPermissionPolicy, AppRuntimeKind};
use ultima_security_core::validate::is_valid_flatpak_app_id;

/// Which installed apps a sweep may harden.
#[derive(Debug, Clone, Copy)]
pub enum SweepMode<'a> {
    /// Startup and file-watch sweeps: newly installed apps plus apps whose override
    /// `ultima-secpakd` already manages. Apps installed before secpakd first ran and
    /// overrides the user wrote are left alone.
    Automatic(&'a PreexistingApps),
    /// The user asked for it ("Audit all installed" in Settings): harden every app,
    /// backing up user-written overrides first.
    UserRequested,
}

pub fn flatpak_app_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("/var/lib/flatpak/app")];
    if let Some(data_dir) = dirs::data_local_dir() {
        roots.push(data_dir.join("flatpak/app"));
    }
    roots
}

/// Discover installed Flatpak app IDs across system and user installations.
pub fn discover_installed_flatpaks(roots: &[PathBuf]) -> Vec<String> {
    let mut ids = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if is_valid_flatpak_app_id(name) && !ids.iter().any(|x| x == name) {
                        ids.push(name.to_string());
                    }
                }
            }
        }
    }
    ids.sort();
    ids
}

/// Query `flatpak info --show-metadata <app_id>` and write a hardened per-app override.
/// Returns true when an override was written.
pub fn audit_single_flatpak(
    app_id: &str,
    overrides_dir: &Path,
    backup_dir: &Path,
    store: &mut PolicyStore,
    replace_user_owned: bool,
) -> bool {
    if !is_valid_flatpak_app_id(app_id) {
        tracing::warn!(%app_id, "Refusing to audit invalid Flatpak app ID");
        return false;
    }
    let metadata_ini = Command::new("flatpak")
        .args(["info", "--show-metadata", app_id])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    if metadata_ini.trim().is_empty() {
        tracing::warn!(%app_id, "No Flatpak metadata available; leaving app untouched");
        return false;
    }

    let policy = store
        .get(app_id)
        .cloned()
        .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));

    let override_text = generate_per_app_override(&metadata_ini, &policy);
    match write_managed_override(overrides_dir, backup_dir, app_id, &override_text, replace_user_owned) {
        Ok(OverrideWrite::Written) => {
            let _ = store.upsert(policy);
            true
        }
        Ok(OverrideWrite::SkippedUserOwned) => {
            tracing::info!(%app_id, "Kept the user's own Flatpak override; not hardening automatically");
            false
        }
        Err(err) => {
            tracing::warn!(%app_id, %err, "Could not write Flatpak override");
            false
        }
    }
}

/// Audit installed Flatpak applications (see [`SweepMode`] for which ones).
pub fn sweep_installed_flatpaks(
    overrides_dir: &Path,
    backup_dir: &Path,
    store: &mut PolicyStore,
    mode: SweepMode<'_>,
) -> usize {
    let apps = discover_installed_flatpaks(&flatpak_app_roots());
    let mut hardened = 0;
    for app_id in apps {
        let replace_user_owned = match mode {
            SweepMode::UserRequested => true,
            SweepMode::Automatic(preexisting) => {
                if preexisting.contains(&app_id) && !is_managed_override(&overrides_dir.join(&app_id)) {
                    continue;
                }
                false
            }
        };
        if audit_single_flatpak(&app_id, overrides_dir, backup_dir, store, replace_user_owned) {
            hardened += 1;
        }
    }
    hardened
}
