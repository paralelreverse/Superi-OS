//! Safe uninstall planner & executor for Flatpak and sandboxed Windows (`bottle:<slug>`) apps.
//!
//! Never deletes user-granted folders (such as `~/Documents`, `~/Music`, `~/Games`, or custom
//! Storage Scope targets). Only removes the app itself, its managed override/launcher, and—when
//! `keep_data` is `false`—the app's own private sandbox directory.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_security_core::validate::{is_valid_flatpak_app_id, is_valid_policy_app_id};
use ultima_security_core::windows_sandbox::{sanitize_winapp_slug, winapp_data_root};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UninstallKind {
    Flatpak,
    WindowsBottle,
    Android,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallPlan {
    pub app_id: String,
    pub kind: UninstallKind,
    pub keep_data: bool,
    pub systemd_scope_to_stop: Option<String>,
    pub command: Vec<String>,
    pub files_to_remove: Vec<PathBuf>,
    pub dirs_to_remove: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallReport {
    pub ok: bool,
    pub app_id: String,
    pub keep_data: bool,
    pub message: String,
    pub removed_paths: Vec<String>,
}

/// Build an explicit, auditable uninstall plan without executing side effects.
pub fn plan_uninstall(
    app_id: &str,
    keep_data: bool,
    xdg_data_home: &Path,
    overrides_dir: &Path,
) -> Result<UninstallPlan, String> {
    if !is_valid_policy_app_id(app_id) {
        return Err(format!("invalid app ID: {app_id:?}"));
    }

    if let Some(raw_slug) = app_id.strip_prefix("bottle:") {
        let slug = sanitize_winapp_slug(raw_slug);
        let menu = xdg_data_home.join("applications");
        let mut entries = vec![menu.join(format!("ultima-winapp-{slug}.desktop"))];
        // A program can have more entries: ultima-winapp-<slug>--1.desktop and so on.
        let more = format!("ultima-winapp-{slug}--");
        entries.extend(fs::read_dir(&menu).into_iter().flatten().flatten().filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.starts_with(&more) && name.ends_with(".desktop")).then(|| e.path())
        }));
        let mut dirs_to_remove = Vec::new();
        if !keep_data {
            dirs_to_remove.push(winapp_data_root(xdg_data_home, &slug));
        }
        return Ok(UninstallPlan {
            app_id: format!("bottle:{slug}"),
            kind: UninstallKind::WindowsBottle,
            keep_data,
            systemd_scope_to_stop: Some(format!("app-ultima-bottle-{slug}.scope")),
            command: Vec::new(),
            files_to_remove: entries,
            dirs_to_remove,
        });
    }

    // (the ID was checked above: the package is a plain name)
    if let Some(package) = app_id.strip_prefix("android:") {
        let root = xdg_data_home.join("ultima/android").join(package);
        let name = format!("ultima-android-{package}");
        let mut files_to_remove = vec![
            xdg_data_home.join(format!("applications/{name}.desktop")),
            xdg_data_home.join(format!("icons/hicolor/256x256/apps/{name}.png")),
        ];
        let dirs_to_remove = if keep_data {
            files_to_remove.push(root.join("data/data/system/box/info"));
            vec![root.join("data/data/app"), root.join("data/data/app-lib"), root.join("data/data/cache")]
        } else {
            vec![root]
        };
        return Ok(UninstallPlan {
            app_id: app_id.to_string(),
            kind: UninstallKind::Android,
            keep_data,
            systemd_scope_to_stop: Some(format!("app-ultima-android-{package}.scope")),
            command: Vec::new(),
            files_to_remove,
            dirs_to_remove,
        });
    }

    if app_id.starts_with("umu:") {
        return Err("UMU game uninstall is not managed by ultima-secpakd".into());
    }

    if !is_valid_flatpak_app_id(app_id) {
        return Err(format!("unsupported app ID for uninstall: {app_id:?}"));
    }

    let mut command = vec![
        "flatpak".into(),
        "uninstall".into(),
        "-y".into(),
        "--noninteractive".into(),
    ];
    if !keep_data {
        command.push("--delete-data".into());
    }
    command.push(app_id.to_string());

    let files_to_remove = vec![overrides_dir.join(app_id)];

    Ok(UninstallPlan {
        app_id: app_id.to_string(),
        kind: UninstallKind::Flatpak,
        keep_data,
        systemd_scope_to_stop: None,
        command,
        files_to_remove,
        dirs_to_remove: Vec::new(),
    })
}

/// Execute a previously constructed [`UninstallPlan`].
pub fn execute_uninstall(plan: &UninstallPlan) -> UninstallReport {
    let mut removed_paths = Vec::new();

    if let Some(scope) = &plan.systemd_scope_to_stop {
        let _ = Command::new("systemctl")
            .args(["--user", "stop", scope])
            .status();
    }

    let mut command_ok = true;
    let mut err_msg = String::new();
    if let Some((prog, args)) = plan.command.split_first() {
        match Command::new(prog).args(args).output() {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                command_ok = false;
                err_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            }
            Err(err) => {
                command_ok = false;
                err_msg = err.to_string();
            }
        }
    }

    for file in &plan.files_to_remove {
        if file.exists() || file.symlink_metadata().is_ok() {
            if fs::remove_file(file).is_ok() {
                removed_paths.push(file.to_string_lossy().to_string());
            }
        }
    }

    for dir in &plan.dirs_to_remove {
        if dir.exists() {
            if fs::remove_dir_all(dir).is_ok() {
                removed_paths.push(dir.to_string_lossy().to_string());
            }
        }
    }

    let message = if command_ok {
        if plan.keep_data {
            format!("Uninstalled {} (app data kept).", plan.app_id)
        } else {
            format!("Uninstalled {} and removed private app data.", plan.app_id)
        }
    } else if err_msg.is_empty() {
        format!("Failed to uninstall {}.", plan.app_id)
    } else {
        format!("Failed to uninstall {}: {err_msg}", plan.app_id)
    };

    UninstallReport {
        ok: command_ok,
        app_id: plan.app_id.clone(),
        keep_data: plan.keep_data,
        message,
        removed_paths,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_plan_stays_in_the_folder_of_the_app() {
        let data = Path::new("/home/alex/.local/share");
        let all = plan_uninstall("android:org.videolan.vlc", false, data, Path::new("/x")).unwrap();
        assert_eq!(all.dirs_to_remove, vec![data.join("ultima/android/org.videolan.vlc")]);
        assert_eq!(all.systemd_scope_to_stop.as_deref(), Some("app-ultima-android-org.videolan.vlc.scope"));
        let keep = plan_uninstall("android:org.videolan.vlc", true, data, Path::new("/x")).unwrap();
        assert!(keep.dirs_to_remove.iter().all(|d| d.starts_with(data.join("ultima/android/org.videolan.vlc/data/data"))));
        for bad in ["android:", "android:x", "android:../..", "android:a.b/..", "android:a..b", "android:a.-b"] {
            assert!(plan_uninstall(bad, false, data, Path::new("/x")).is_err(), "{bad}");
        }
    }

    #[test]
    fn flatpak_plan_respects_keep_data_and_never_removes_home_folders() {
        let data = Path::new("/home/alex/.local/share");
        let ov = Path::new("/home/alex/.local/share/flatpak/overrides");

        let keep = plan_uninstall("org.example.App", true, data, ov).unwrap();
        assert_eq!(keep.kind, UninstallKind::Flatpak);
        assert!(!keep.command.contains(&"--delete-data".to_string()));
        assert!(keep.dirs_to_remove.is_empty());

        let purge = plan_uninstall("org.example.App", false, data, ov).unwrap();
        assert!(purge.command.contains(&"--delete-data".to_string()));
        assert!(purge.dirs_to_remove.is_empty());
    }

    #[test]
    fn bottle_plan_keeps_or_removes_only_private_winapp_dir() {
        let data = Path::new("/home/alex/.local/share");
        let ov = Path::new("/home/alex/.local/share/flatpak/overrides");

        let keep = plan_uninstall("bottle:cad-tool", true, data, ov).unwrap();
        assert_eq!(keep.kind, UninstallKind::WindowsBottle);
        assert_eq!(
            keep.systemd_scope_to_stop.as_deref(),
            Some("app-ultima-bottle-cad-tool.scope")
        );
        assert!(keep.dirs_to_remove.is_empty());
        assert_eq!(keep.files_to_remove.len(), 1);
        assert!(keep.files_to_remove[0].ends_with("ultima-winapp-cad-tool.desktop"));

        let purge = plan_uninstall("bottle:cad-tool", false, data, ov).unwrap();
        assert_eq!(
            purge.dirs_to_remove,
            vec![PathBuf::from("/home/alex/.local/share/ultima/winapps/cad-tool")]
        );
    }

    #[test]
    fn rejects_invalid_or_system_ids() {
        let data = Path::new("/tmp/data");
        let ov = Path::new("/tmp/ov");
        assert!(plan_uninstall("../../etc", false, data, ov).is_err());
        assert!(plan_uninstall("umu:game", false, data, ov).is_err());
        assert!(plan_uninstall("firefox", false, data, ov).is_err());
    }
}
