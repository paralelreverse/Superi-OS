//! Entry point for `ultima-secpakd` (`org.ultima.Secpak` session D-Bus service).
//! Automatically sweeps & watches Flatpak install directories, persists unified
//! Flatpak + Bottles/Wine policies, and generates `~/Games`-only `ultima-umu-run`.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ultima_secpakd::auditor::generate_per_app_override;
use ultima_secpakd::overrides::{
    default_override_backup_dir, default_preexisting_apps_path, write_managed_override,
    OverrideWrite, PreexistingApps,
};
use ultima_secpakd::store::{
    default_policy_store_path, write_bottle_hardening, write_umu_games_wrapper, PolicyStore,
};
use ultima_secpakd::uninstall::{execute_uninstall, plan_uninstall};
use ultima_secpakd::watcher::{
    discover_installed_flatpaks, flatpak_app_roots, sweep_installed_flatpaks, SweepMode,
};
use ultima_security_core::policy::{
    AppPermissionPolicy, AppRuntimeKind, MicCamState, StoragePreset,
};
use ultima_security_core::validate::{
    is_safe_flatpak_fs_entry, is_valid_flatpak_app_id, is_valid_policy_app_id,
};
use zbus::{interface, ConnectionBuilder};

struct SecpakService {
    xdg_data_home: PathBuf,
    overrides_dir: PathBuf,
    backup_dir: PathBuf,
    bottles_meta_dir: PathBuf,
    store: Arc<Mutex<PolicyStore>>,
}

fn mic_cam_str(state: MicCamState) -> &'static str {
    match state {
        MicCamState::Deny => "deny",
        MicCamState::WhileOpen => "while_open",
        MicCamState::FocusedOnly => "focused_only",
    }
}

fn fetch_flatpak_metadata(app_id: &str) -> String {
    if !is_valid_flatpak_app_id(app_id) {
        return String::new();
    }
    Command::new("flatpak")
        .args(["info", "--show-metadata", app_id])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

/// Best-effort live forwarding of policy changes to `org.ultima.PermGuard` and `org.ultima.Freezer`.
async fn forward_policy_to_daemons(pol: &AppPermissionPolicy) {
    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };
    let _ = conn
        .call_method(
            Some("org.ultima.PermGuard"),
            "/org/ultima/PermGuard",
            Some("org.ultima.PermGuard"),
            "SetMicPolicy",
            &(pol.app_id.as_str(), mic_cam_str(pol.mic_policy)),
        )
        .await;
    let _ = conn
        .call_method(
            Some("org.ultima.PermGuard"),
            "/org/ultima/PermGuard",
            Some("org.ultima.PermGuard"),
            "SetCameraPolicy",
            &(pol.app_id.as_str(), mic_cam_str(pol.camera_policy)),
        )
        .await;
    if let Some(ref cgroup_rel) = pol.cgroup_scope_hint {
        let _ = conn
            .call_method(
                Some("org.ultima.PermGuard"),
                "/org/ultima/PermGuard",
                Some("org.ultima.PermGuard"),
                "SetNetworkEnabled",
                &(
                    pol.app_id.as_str(),
                    cgroup_rel.as_str(),
                    pol.network_enabled && !pol.network_never,
                ),
            )
            .await;
    }
    let _ = conn
        .call_method(
            Some("org.ultima.Freezer"),
            "/org/ultima/Freezer",
            Some("org.ultima.Freezer"),
            "SetBackgroundAccess",
            &(pol.app_id.as_str(), pol.background_access),
        )
        .await;
}

async fn clear_app_from_daemons(app_id: &str) {
    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };
    let _ = conn
        .call_method(
            Some("org.ultima.PermGuard"),
            "/org/ultima/PermGuard",
            Some("org.ultima.PermGuard"),
            "ClearAppRules",
            &(app_id,),
        )
        .await;
    let _ = conn
        .call_method(
            Some("org.ultima.Freezer"),
            "/org/ultima/Freezer",
            Some("org.ultima.Freezer"),
            "ForgetApp",
            &(app_id,),
        )
        .await;
}

/// Reject policies whose app ID or custom folder could escape a file path or inject
/// extra keys into an override file.
fn policy_is_acceptable(pol: &AppPermissionPolicy, must_be_flatpak: bool) -> bool {
    let id_ok = if must_be_flatpak {
        is_valid_flatpak_app_id(&pol.app_id)
    } else {
        is_valid_policy_app_id(&pol.app_id)
    };
    let folder_ok = match &pol.storage_preset {
        StoragePreset::CustomFolder(path) => is_safe_flatpak_fs_entry(path),
        _ => true,
    };
    if !(id_ok && folder_ok) {
        tracing::warn!(app_id = ?pol.app_id, "Rejected policy with unsafe app ID or folder");
    }
    id_ok && folder_ok
}

impl SecpakService {
    /// Explicit requests from Settings may replace a user-written override, after backing it up.
    fn write_override(&self, app_id: &str, text: &str) -> bool {
        match write_managed_override(&self.overrides_dir, &self.backup_dir, app_id, text, true) {
            Ok(OverrideWrite::Written) => true,
            Ok(OverrideWrite::SkippedUserOwned) => false,
            Err(err) => {
                tracing::warn!(%app_id, %err, "Could not write Flatpak override");
                false
            }
        }
    }
}

#[interface(name = "org.ultima.Secpak")]
impl SecpakService {
    fn audit_all_installed(&self) -> u32 {
        let mut guard = self.store.lock().expect("secpak store lock");
        sweep_installed_flatpaks(
            &self.overrides_dir,
            &self.backup_dir,
            &mut guard,
            SweepMode::UserRequested,
        ) as u32
    }

    fn audit_and_harden(&self, app_id: &str, metadata_ini: &str) -> bool {
        if !is_valid_flatpak_app_id(app_id) {
            tracing::warn!(?app_id, "Rejected invalid Flatpak app ID");
            return false;
        }
        let mut guard = self.store.lock().expect("secpak store lock");
        let pol = guard
            .get(app_id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));
        let override_text = generate_per_app_override(metadata_ini, &pol);
        let ok = self.write_override(app_id, &override_text);
        if ok {
            let _ = guard.upsert(pol);
        }
        ok
    }

    async fn apply_policy_json(&self, metadata_ini: &str, policy_json: &str) -> bool {
        let Ok(pol) = serde_json::from_str::<AppPermissionPolicy>(policy_json) else {
            return false;
        };
        if !policy_is_acceptable(&pol, false) {
            return false;
        }
        let ok = match pol.runtime {
            AppRuntimeKind::Flatpak => {
                if !is_valid_flatpak_app_id(&pol.app_id) {
                    return false;
                }
                let effective_meta = if metadata_ini.trim().is_empty() {
                    fetch_flatpak_metadata(&pol.app_id)
                } else {
                    metadata_ini.to_string()
                };
                let override_text = generate_per_app_override(&effective_meta, &pol);
                self.write_override(&pol.app_id, &override_text)
            }
            AppRuntimeKind::BottlesWine | AppRuntimeKind::UmuGame => {
                let bottle = pol
                    .bottle_name
                    .as_deref()
                    .or_else(|| pol.app_id.strip_prefix("bottle:"))
                    .or_else(|| pol.app_id.strip_prefix("umu:"))
                    .unwrap_or(&pol.app_id);
                let exe = pol.executable.as_deref().unwrap_or("app.exe");
                write_bottle_hardening(&self.bottles_meta_dir, bottle, exe, &pol).is_ok()
            }
        };
        if ok {
            {
                let mut guard = self.store.lock().expect("secpak store lock");
                let _ = guard.upsert(pol.clone());
            }
            forward_policy_to_daemons(&pol).await;
        }
        ok
    }

    fn get_policy(&self, app_id: &str) -> String {
        if !is_valid_policy_app_id(app_id) {
            return String::new();
        }
        let guard = self.store.lock().expect("secpak store lock");
        guard
            .get(app_id)
            .and_then(|p| serde_json::to_string(p).ok())
            .unwrap_or_default()
    }

    fn set_storage_preset(&self, app_id: &str, preset_json: &str) -> bool {
        if !is_valid_policy_app_id(app_id) {
            return false;
        }
        let Ok(preset) = serde_json::from_str::<StoragePreset>(preset_json) else {
            return false;
        };
        if let StoragePreset::CustomFolder(ref path) = preset {
            if !is_safe_flatpak_fs_entry(path) {
                return false;
            }
        }
        let pol = {
            let mut guard = self.store.lock().expect("secpak store lock");
            let runtime = if app_id.starts_with("bottle:") {
                AppRuntimeKind::BottlesWine
            } else if app_id.starts_with("umu:") {
                AppRuntimeKind::UmuGame
            } else {
                AppRuntimeKind::Flatpak
            };
            let mut pol = guard
                .get(app_id)
                .cloned()
                .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, runtime));
            pol.storage_preset = preset;
            if guard.upsert(pol.clone()).is_err() {
                return false;
            }
            pol
        };

        match pol.runtime {
            AppRuntimeKind::Flatpak => {
                let meta = fetch_flatpak_metadata(&pol.app_id);
                let ov = generate_per_app_override(&meta, &pol);
                self.write_override(&pol.app_id, &ov)
            }
            AppRuntimeKind::BottlesWine | AppRuntimeKind::UmuGame => {
                let bottle = pol
                    .bottle_name
                    .as_deref()
                    .or_else(|| pol.app_id.strip_prefix("bottle:"))
                    .or_else(|| pol.app_id.strip_prefix("umu:"))
                    .unwrap_or(&pol.app_id);
                let exe = pol.executable.as_deref().unwrap_or("app.exe");
                write_bottle_hardening(&self.bottles_meta_dir, bottle, exe, &pol).is_ok()
            }
        }
    }

    async fn uninstall(&self, app_id: &str, keep_data: bool) -> String {
        let plan = match plan_uninstall(app_id, keep_data, &self.xdg_data_home, &self.overrides_dir)
        {
            Ok(p) => p,
            Err(err) => {
                return serde_json::json!({
                    "ok": false,
                    "app_id": app_id,
                    "keep_data": keep_data,
                    "message": err,
                    "removed_paths": [],
                })
                .to_string();
            }
        };
        let report = execute_uninstall(&plan);
        if report.ok {
            {
                let mut guard = self.store.lock().expect("secpak store lock");
                let _ = guard.remove(&plan.app_id);
            }
            clear_app_from_daemons(&plan.app_id).await;
        }
        serde_json::to_string(&report).unwrap_or_else(|_| "{\"ok\":false}".into())
    }

    fn apply_bottle_policy_json(
        &self,
        bottle_name: &str,
        exe_name: &str,
        policy_json: &str,
    ) -> String {
        let Ok(pol) = serde_json::from_str::<AppPermissionPolicy>(policy_json) else {
            return String::new();
        };
        if !policy_is_acceptable(&pol, false) {
            return String::new();
        }
        let mut guard = self.store.lock().expect("secpak store lock");
        let _ = guard.upsert(pol.clone());
        write_bottle_hardening(&self.bottles_meta_dir, bottle_name, exe_name, &pol)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn toggle_compat_persist(&self, app_id: &str, metadata_ini: &str, enabled: bool) -> bool {
        if !is_valid_flatpak_app_id(app_id) {
            tracing::warn!(?app_id, "Rejected invalid Flatpak app ID");
            return false;
        }
        let mut guard = self.store.lock().expect("secpak store lock");
        let mut pol = guard
            .get(app_id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));
        pol.persist_compat_reset = enabled;
        let override_text = generate_per_app_override(metadata_ini, &pol);
        let ok = self.write_override(app_id, &override_text);
        if ok {
            let _ = guard.upsert(pol);
        }
        ok
    }

    fn list_policies(&self) -> String {
        let guard = self.store.lock().expect("secpak store lock");
        serde_json::to_string(&guard.all()).unwrap_or_else(|_| "[]".into())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_secpakd=info")
        .init();

    let data_local = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
    let overrides_dir = data_local.join("flatpak/overrides");
    let backup_dir = default_override_backup_dir();
    let bottles_meta_dir = data_local.join("ultima/security/bottles");
    let bin_dir = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".local/bin");

    // Ensure hardened ~/Games-only UMU launcher wrapper is present.
    let _ = write_umu_games_wrapper(&bin_dir);

    let store = Arc::new(Mutex::new(PolicyStore::load_or_empty(
        default_policy_store_path(),
    )));

    // Apps already installed the first time secpakd runs are recorded and left alone by
    // automatic sweeps; only apps installed afterwards are hardened without asking.
    let preexisting = PreexistingApps::load_or_record(
        &default_preexisting_apps_path(),
        &discover_installed_flatpaks(&flatpak_app_roots()),
    );

    // Startup sweep of existing Flatpaks
    {
        let mut guard = store.lock().expect("secpak store lock");
        let count = sweep_installed_flatpaks(
            &overrides_dir,
            &backup_dir,
            &mut guard,
            SweepMode::Automatic(&preexisting),
        );
        tracing::info!(count, "Startup Flatpak Secpak audit complete");
    }

    // Watch Flatpak install roots for newly installed apps
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let mut watcher: Option<RecommendedWatcher> = notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
        if res.is_ok() {
            let _ = tx.send(());
        }
    })
    .ok();
    if let Some(ref mut w) = watcher {
        for root in flatpak_app_roots() {
            if root.exists() {
                let _ = w.watch(&root, RecursiveMode::NonRecursive);
            }
        }
    }

    let svc = SecpakService {
        xdg_data_home: data_local.clone(),
        overrides_dir: overrides_dir.clone(),
        backup_dir: backup_dir.clone(),
        bottles_meta_dir,
        store: store.clone(),
    };

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.Secpak")?
        .serve_at("/org/ultima/Secpak", svc)?
        .build()
        .await?;

    tracing::info!("ultima-secpakd listening on org.ultima.Secpak");

    // Debounced re-sweep whenever a Flatpak install directory changes
    while rx.recv().await.is_some() {
        tokio::time::sleep(Duration::from_secs(2)).await;
        while rx.try_recv().is_ok() {}
        let mut guard = store.lock().expect("secpak store lock");
        let count = sweep_installed_flatpaks(
            &overrides_dir,
            &backup_dir,
            &mut guard,
            SweepMode::Automatic(&preexisting),
        );
        tracing::info!(count, "Re-audited Flatpak installs after filesystem event");
    }

    Ok(())
}
