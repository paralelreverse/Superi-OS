//! Entry point for `ultima-perm-guard` (`org.ultima.PermGuard` D-Bus service).
//! Runs a live 500 ms reconciliation loop cross-checking `app.slice` systemd scope
//! liveness (`cosmic-comp#2856` defense) + 1.5s Alt-Tab debounce, enforcing
//! WirePlumber & `PermissionStore`, and applying atomic `nftables` cgroup v2 rules.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ultima_perm_guard::enforcer::{
    apply_nft_ruleset_atomic, build_flatpak_network_override_args, enforce_wireplumber_capture,
    probe_live_app_scopes, set_portal_device_permission, user_app_slice_dir,
};
use ultima_perm_guard::mic_cam::{
    evaluate_with_focus_availability, reconcile_toplevel_with_systemd_scopes, CaptureEnforcement,
    ToplevelAppState,
};
use ultima_perm_guard::network_kill::{render_nft_kill_script, BlockedCgroupScope};
use ultima_security_core::policy::{AppPermissionPolicy, MicCamState};
use ultima_security_core::sys::current_uid;
use ultima_security_core::validate::{
    is_safe_cgroup_rel_path, is_valid_flatpak_app_id, is_valid_policy_app_id,
};
use zbus::{interface, ConnectionBuilder};

fn default_policy_store_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        if xdg.is_absolute() {
            return xdg.join("ultima/security/policies.json");
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".local/share/ultima/security/policies.json")
}

fn load_persisted_policies(path: &Path) -> (HashMap<String, MicCamState>, HashMap<String, MicCamState>) {
    let mut mic = HashMap::new();
    let mut cam = HashMap::new();
    let Some(map) = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeMap<String, AppPermissionPolicy>>(&s).ok())
    else {
        return (mic, cam);
    };
    for (app_id, pol) in map {
        if is_valid_policy_app_id(&app_id) {
            mic.insert(app_id.clone(), pol.mic_policy);
            cam.insert(app_id, pol.camera_policy);
        }
    }
    (mic, cam)
}

struct PermGuardState {
    /// Set once a compositor bridge has called `NotifyFocusChanged`. Until then only
    /// `deny` mic policies are enforced (see `evaluate_with_focus_availability`).
    focus_tracking_online: bool,
    mic_policies: HashMap<String, MicCamState>,
    cam_policies: HashMap<String, MicCamState>,
    toplevels: Vec<ToplevelAppState>,
    last_enforcement: HashMap<String, CaptureEnforcement>,
    blocked_network_scopes: HashMap<String, BlockedCgroupScope>,
    runtime_dir: PathBuf,
}

struct PermGuardService {
    state: Arc<Mutex<PermGuardState>>,
}

#[interface(name = "org.ultima.PermGuard")]
impl PermGuardService {
    fn notify_focus_changed(&self, app_id: &str, systemd_scope: &str, activated: bool) -> bool {
        if !is_valid_policy_app_id(app_id) {
            return false;
        }
        let mut guard = self.state.lock().expect("perm guard lock");
        guard.focus_tracking_online = true;
        let now = Instant::now();
        if let Some(tl) = guard.toplevels.iter_mut().find(|t| t.app_id == app_id) {
            tl.systemd_scope = systemd_scope.to_string();
            tl.activated = activated;
            if activated {
                tl.last_focused_at = now;
            }
        } else {
            guard.toplevels.push(ToplevelAppState {
                app_id: app_id.to_string(),
                systemd_scope: systemd_scope.to_string(),
                activated,
                last_focused_at: now,
            });
        }
        true
    }

    async fn set_mic_policy(&self, app_id: &str, mode: &str) -> bool {
        // An empty or malformed ID would match every capture stream's scope.
        if !is_valid_policy_app_id(app_id) {
            tracing::warn!(?app_id, "Rejected invalid app ID");
            return false;
        }
        let parsed = match mode {
            "deny" => MicCamState::Deny,
            "while_open" => MicCamState::WhileOpen,
            "focused_only" => MicCamState::FocusedOnly,
            _ => return false,
        };
        {
            let mut guard = self.state.lock().expect("perm guard lock");
            guard.mic_policies.insert(app_id.to_string(), parsed);
        }
        let allow_portal = parsed != MicCamState::Deny;
        let _ = set_portal_device_permission("microphone", app_id, allow_portal).await;
        if parsed == MicCamState::Deny {
            enforce_wireplumber_capture(app_id, false);
        }
        tracing::info!(%app_id, ?parsed, "Updated microphone policy");
        true
    }

    async fn set_camera_policy(&self, app_id: &str, mode: &str) -> bool {
        // An empty or malformed ID would match every capture stream's scope.
        if !is_valid_policy_app_id(app_id) {
            tracing::warn!(?app_id, "Rejected invalid app ID");
            return false;
        }
        let parsed = match mode {
            "deny" => MicCamState::Deny,
            "while_open" => MicCamState::WhileOpen,
            "focused_only" => MicCamState::FocusedOnly,
            _ => return false,
        };
        {
            let mut guard = self.state.lock().expect("perm guard lock");
            guard.cam_policies.insert(app_id.to_string(), parsed);
        }
        let allow_portal = parsed != MicCamState::Deny;
        let _ = set_portal_device_permission("camera", app_id, allow_portal).await;
        tracing::info!(%app_id, ?parsed, "Updated camera policy");
        true
    }

    fn set_network_enabled(
        &self,
        app_id: &str,
        cgroup_rel_path: &str,
        enabled: bool,
    ) -> zbus::fdo::Result<String> {
        // Both values are written into an nft script that may be applied as root via pkexec.
        if !is_valid_policy_app_id(app_id) {
            return Err(zbus::fdo::Error::InvalidArgs(format!("invalid app ID: {app_id:?}")));
        }
        if !enabled && !is_safe_cgroup_rel_path(cgroup_rel_path) {
            return Err(zbus::fdo::Error::InvalidArgs(format!(
                "invalid cgroup path: {cgroup_rel_path:?}"
            )));
        }
        let (nft_script, runtime_dir) = {
            let mut guard = self.state.lock().expect("perm guard lock");
            if enabled {
                guard.blocked_network_scopes.remove(app_id);
            } else {
                guard.blocked_network_scopes.insert(
                    app_id.to_string(),
                    BlockedCgroupScope {
                        app_id: app_id.to_string(),
                        cgroup_rel_path: cgroup_rel_path.to_string(),
                    },
                );
            }
            let scopes: Vec<BlockedCgroupScope> =
                guard.blocked_network_scopes.values().cloned().collect();
            (render_nft_kill_script(&scopes), guard.runtime_dir.clone())
        };

        // Apply live nftables socket cgroupv2 kill switch + Flatpak override if app_id is a Flatpak
        let _ = apply_nft_ruleset_atomic(&runtime_dir, &nft_script);
        if is_valid_flatpak_app_id(app_id) {
            let args = build_flatpak_network_override_args(app_id, enabled);
            let _ = Command::new("flatpak").args(args).status();
        }
        Ok(nft_script)
    }

    fn clear_app_rules(&self, app_id: &str) -> bool {
        if !is_valid_policy_app_id(app_id) {
            return false;
        }
        let maybe_nft = {
            let mut guard = self.state.lock().expect("perm guard lock");
            guard.mic_policies.remove(app_id);
            guard.cam_policies.remove(app_id);
            guard.last_enforcement.remove(app_id);
            guard.toplevels.retain(|t| t.app_id != app_id);
            let removed_net = guard.blocked_network_scopes.remove(app_id).is_some();
            if removed_net {
                let scopes: Vec<BlockedCgroupScope> =
                    guard.blocked_network_scopes.values().cloned().collect();
                Some((render_nft_kill_script(&scopes), guard.runtime_dir.clone()))
            } else {
                None
            }
        };
        if let Some((script, rt)) = maybe_nft {
            let _ = apply_nft_ruleset_atomic(&rt, &script);
        }
        true
    }

    fn get_status_json(&self) -> String {
        let guard = self.state.lock().expect("perm guard lock");
        let blocked: Vec<&str> = guard
            .blocked_network_scopes
            .keys()
            .map(String::as_str)
            .collect();
        serde_json::json!({
            "focus_tracking_online": guard.focus_tracking_online,
            "mic_policies": guard.mic_policies,
            "cam_policies": guard.cam_policies,
            "blocked_network_scopes": blocked,
        })
        .to_string()
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_perm_guard=info")
        .init();

    let uid = current_uid().unwrap_or_else(|| {
        tracing::warn!("Could not read UID from /proc/self/status; assuming 1000");
        1000
    });
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(format!("/run/user/{uid}")));
    let app_slice = user_app_slice_dir(uid);

    let (mic_policies, cam_policies) = load_persisted_policies(&default_policy_store_path());
    tracing::info!(
        mic_count = mic_policies.len(),
        cam_count = cam_policies.len(),
        "Loaded persisted permission policies"
    );

    let state = Arc::new(Mutex::new(PermGuardState {
        focus_tracking_online: false,
        mic_policies,
        cam_policies,
        toplevels: Vec::new(),
        last_enforcement: HashMap::new(),
        blocked_network_scopes: HashMap::new(),
        runtime_dir,
    }));

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.PermGuard")?
        .serve_at("/org/ultima/PermGuard", PermGuardService { state: state.clone() })?
        .build()
        .await?;

    tracing::info!("ultima-perm-guard listening on org.ultima.PermGuard (500ms cosmic-comp#2856 loop)");
    tracing::info!(
        "Focus tracking is offline until NotifyFocusChanged is called; only `deny` mic policies are enforced until then"
    );

    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tick.tick().await;
        let live_scopes = probe_live_app_scopes(&app_slice);
        let now = Instant::now();
        let mut guard = state.lock().expect("perm guard lock");
        let reconciled = reconcile_toplevel_with_systemd_scopes(&guard.toplevels, &live_scopes);
        let focus_online = guard.focus_tracking_online;
        let policies: Vec<(String, MicCamState)> = guard
            .mic_policies
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();

        for (app_id, policy) in policies {
            let tl = reconciled.iter().find(|t| t.app_id == app_id);
            let desired = evaluate_with_focus_availability(policy, focus_online, tl, now);
            let prev = guard.last_enforcement.get(&app_id).copied();
            if prev != Some(desired) {
                enforce_wireplumber_capture(&app_id, desired == CaptureEnforcement::AllowCapture);
                guard.last_enforcement.insert(app_id, desired);
            }
        }
    }
}
