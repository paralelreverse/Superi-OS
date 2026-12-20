//! APK install, policy persistence, `.desktop` registration, listing, and uninstall.

use crate::axml::validate_package_id;
use crate::permissions::{inspect_apk, ApkInspectionReport, AtlAppPolicy};
use crate::AtlError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AtlPaths {
    pub root_dir: PathBuf,
    pub apks_dir: PathBuf,
    pub apps_dir: PathBuf,
    pub policies_dir: PathBuf,
    pub desktop_dir: PathBuf,
}

impl AtlPaths {
    pub fn from_env() -> Self {
        let data_home = std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                    .join(".local/share")
            });
        let config_home = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                    .join(".config")
            });
        Self {
            root_dir: data_home.join("ultima/atl"),
            apks_dir: data_home.join("ultima/atl/apks"),
            apps_dir: data_home.join("ultima/atl/apps"),
            policies_dir: config_home.join("ultima/atl/policies"),
            desktop_dir: data_home.join("applications"),
        }
    }

    pub fn under_root(root: PathBuf) -> Self {
        Self {
            apks_dir: root.join("apks"),
            apps_dir: root.join("apps"),
            policies_dir: root.join("policies"),
            desktop_dir: root.join("applications"),
            root_dir: root,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAndroidApp {
    pub package_id: String,
    pub label: String,
    pub version_name: Option<String>,
    pub apk_path: PathBuf,
    pub data_dir: PathBuf,
    pub policy_path: PathBuf,
    pub desktop_path: PathBuf,
    pub report: ApkInspectionReport,
}

pub fn install_apk(paths: &AtlPaths, source_apk: &Path) -> Result<InstalledAndroidApp, AtlError> {
    let report = inspect_apk(source_apk)?;
    let pkg = report.manifest.package_name.clone();
    validate_package_id(&pkg)?;

    fs::create_dir_all(&paths.apks_dir)?;
    fs::create_dir_all(&paths.apps_dir)?;
    fs::create_dir_all(&paths.policies_dir)?;
    fs::create_dir_all(&paths.desktop_dir)?;

    let apk_path = paths.apks_dir.join(format!("{pkg}.apk"));
    let data_dir = paths.apps_dir.join(&pkg);
    let policy_path = paths.policies_dir.join(format!("{pkg}.json"));
    let desktop_path = paths.desktop_dir.join(format!("org.ultima.Atl.{pkg}.desktop"));

    fs::copy(source_apk, &apk_path)?;
    fs::create_dir_all(&data_dir)?;
    fs::write(
        &policy_path,
        serde_json::to_string_pretty(&report.default_policy)?,
    )?;

    let label = report
        .manifest
        .application_label
        .clone()
        .unwrap_or_else(|| pkg.clone());
    let desktop_entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={label}\n\
         Comment=Container-free Android app (ATL)\n\
         Exec=ultima-atl launch {pkg}\n\
         Icon=android-app-symbolic\n\
         Terminal=false\n\
         Categories=Utility;X-Ultima-Android;\n\
         X-Ultima-AppId=atl:{pkg}\n\
         X-Ultima-Runtime=atl\n"
    );
    fs::write(&desktop_path, desktop_entry)?;

    Ok(InstalledAndroidApp {
        package_id: pkg,
        label,
        version_name: report.manifest.version_name.clone(),
        apk_path,
        data_dir,
        policy_path,
        desktop_path,
        report,
    })
}

pub fn load_policy(paths: &AtlPaths, package_id: &str) -> Result<AtlAppPolicy, AtlError> {
    validate_package_id(package_id)?;
    let p = paths.policies_dir.join(format!("{package_id}.json"));
    let raw = fs::read_to_string(&p).map_err(|_| AtlError::AppNotInstalled(package_id.into()))?;
    Ok(serde_json::from_str(&raw)?)
}

pub fn list_installed(paths: &AtlPaths) -> Result<Vec<InstalledAndroidApp>, AtlError> {
    let mut apps = Vec::new();
    let Ok(entries) = fs::read_dir(&paths.apks_dir) else {
        return Ok(apps);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("apk") {
            continue;
        }
        if let Ok(report) = inspect_apk(&path) {
            let pkg = report.manifest.package_name.clone();
            let label = report
                .manifest
                .application_label
                .clone()
                .unwrap_or_else(|| pkg.clone());
            apps.push(InstalledAndroidApp {
                package_id: pkg.clone(),
                label,
                version_name: report.manifest.version_name.clone(),
                data_dir: paths.apps_dir.join(&pkg),
                policy_path: paths.policies_dir.join(format!("{pkg}.json")),
                desktop_path: paths.desktop_dir.join(format!("org.ultima.Atl.{pkg}.desktop")),
                apk_path: path,
                report,
            });
        }
    }
    apps.sort_by(|a, b| a.package_id.cmp(&b.package_id));
    Ok(apps)
}

pub fn uninstall_app(paths: &AtlPaths, package_id: &str) -> Result<(), AtlError> {
    validate_package_id(package_id)?;
    let apk_path = paths.apks_dir.join(format!("{package_id}.apk"));
    let data_dir = paths.apps_dir.join(package_id);
    let policy_path = paths.policies_dir.join(format!("{package_id}.json"));
    let desktop_path = paths
        .desktop_dir
        .join(format!("org.ultima.Atl.{package_id}.desktop"));

    let mut existed = false;
    for f in [&apk_path, &policy_path, &desktop_path] {
        if f.exists() {
            fs::remove_file(f)?;
            existed = true;
        }
    }
    if data_dir.exists() {
        fs::remove_dir_all(&data_dir)?;
        existed = true;
    }
    if !existed {
        return Err(AtlError::AppNotInstalled(package_id.into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axml::test_axml_builder::build_sample_manifest;
    use crate::launcher::{build_sandboxed_atl_command, AtlRuntimeProbe};
    use crate::permissions::AtlCompatibilityTier;
    use crate::zip_reader::build_stored_zip;

    #[test]
    fn install_sandbox_launch_command_and_uninstall_lifecycle() {
        let root = std::env::temp_dir().join(format!(
            "ultima_atl_lifecycle_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let manifest = build_sample_manifest(true);
        let apk_bytes = build_stored_zip(&[
            ("AndroidManifest.xml", &manifest),
            ("classes.dex", b"dex\n035\0"),
            ("lib/x86_64/libnotes.so", b"\x7fELF"),
        ]);
        let src_apk = root.join("pocket-notes.apk");
        fs::write(&src_apk, apk_bytes).unwrap();

        let paths = AtlPaths::under_root(root.join("store"));
        let installed = install_apk(&paths, &src_apk).unwrap();
        assert_eq!(installed.package_id, "org.example.notes");
        assert_eq!(installed.label, "Pocket Notes");
        assert_eq!(installed.report.compatibility_tier, AtlCompatibilityTier::ReadyNative);
        assert!(installed.desktop_path.exists());
        assert!(!installed.report.default_policy.allow_network);

        let desktop = fs::read_to_string(&installed.desktop_path).unwrap();
        assert!(desktop.contains("X-Ultima-Runtime=atl"));
        assert!(desktop.contains("X-Ultima-AppId=atl:org.example.notes"));

        let fake_runtime = AtlRuntimeProbe {
            atl_binary: Some(PathBuf::from("/usr/bin/android-translation-layer")),
            bwrap_binary: Some(PathBuf::from("/usr/bin/bwrap")),
            lib_atl_present: true,
            lib_bionic_present: true,
            container_free: true,
            ready: true,
            guidance: "ok".into(),
        };
        let cmd = build_sandboxed_atl_command(
            &installed.apk_path,
            &installed.data_dir,
            &installed.report.default_policy,
            &fake_runtime,
            Some("wayland-0"),
            Some("/run/user/1000"),
        )
        .unwrap();
        assert!(cmd.iter().any(|a| a.starts_with("--unit=app-ultima-atl-")));
        assert!(cmd.contains(&"--tmpfs".to_string()));
        assert!(cmd.contains(&"/home".to_string()));
        assert!(cmd.contains(&"--unshare-net".to_string()));
        assert!(!cmd.iter().any(|a| a.contains(".ssh")));

        assert_eq!(list_installed(&paths).unwrap().len(), 1);
        uninstall_app(&paths, "org.example.notes").unwrap();
        assert!(list_installed(&paths).unwrap().is_empty());

        let missing_runtime = AtlRuntimeProbe {
            atl_binary: None,
            bwrap_binary: Some(PathBuf::from("/usr/bin/bwrap")),
            lib_atl_present: false,
            lib_bionic_present: false,
            container_free: true,
            ready: false,
            guidance: "Install android-translation-layer".into(),
        };
        assert!(matches!(
            build_sandboxed_atl_command(
                &installed.apk_path,
                &installed.data_dir,
                &installed.report.default_policy,
                &missing_runtime,
                None,
                None,
            ),
            Err(AtlError::RuntimeUnavailable(_))
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
