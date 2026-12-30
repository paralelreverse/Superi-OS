//! Entry point for `ultima-perm-guard` (`org.ultima.PermGuard` D-Bus service).
//! Mutes recordings of apps that may not listen (`mic_cam.rs`), tells `PermissionStore`, and applies
//! atomic `nftables` cgroup v2 rules.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use ultima_perm_guard::enforcer::{
    apply_network_blocks, build_flatpak_network_override_args, set_portal_device_permission,
};
use ultima_perm_guard::mic_cam::{listen, set_muted, Microphone};
use ultima_perm_guard::network_kill::{render_nft_kill_script, BlockedCgroupScope};
use ultima_security_core::policy::{AppPermissionPolicy, MicCamState};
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
    microphone: Microphone,
    /// Asks to look at all recordings.
    look_again: mpsc::Sender<()>,
    mic_policies: HashMap<String, MicCamState>,
    cam_policies: HashMap<String, MicCamState>,
    blocked_network_scopes: HashMap<String, BlockedCgroupScope>,
}

struct PermGuardService {
    state: Arc<Mutex<PermGuardState>>,
}

#[interface(name = "org.ultima.PermGuard")]
impl PermGuardService {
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
            let _ = guard.look_again.send(());
        }
        let allow_portal = parsed != MicCamState::Deny;
        let _ = set_portal_device_permission("microphone", app_id, allow_portal).await;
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
        // Both values end up in firewall rules.
        if !is_valid_policy_app_id(app_id) {
            return Err(zbus::fdo::Error::InvalidArgs(format!("invalid app ID: {app_id:?}")));
        }
        if !enabled && !is_safe_cgroup_rel_path(cgroup_rel_path) {
            return Err(zbus::fdo::Error::InvalidArgs(format!(
                "invalid cgroup path: {cgroup_rel_path:?}"
            )));
        }
        let (nft_script, scopes) = {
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
            (render_nft_kill_script(&scopes), scopes)
        };

        // Apply live nftables socket cgroupv2 kill switch + Flatpak override if app_id is a Flatpak
        let _ = apply_network_blocks(scopes);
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
        let still_blocked = {
            let mut guard = self.state.lock().expect("perm guard lock");
            guard.mic_policies.remove(app_id);
            guard.cam_policies.remove(app_id);
            let removed_net = guard.blocked_network_scopes.remove(app_id).is_some();
            if removed_net {
                Some(guard.blocked_network_scopes.values().cloned().collect::<Vec<_>>())
            } else {
                None
            }
        };
        if let Some(scopes) = still_blocked {
            let _ = apply_network_blocks(scopes);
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
            "recordings": guard.microphone.running,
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

    let (mic_policies, cam_policies) = load_persisted_policies(&default_policy_store_path());
    tracing::info!(
        mic_count = mic_policies.len(),
        cam_count = cam_policies.len(),
        "Loaded persisted permission policies"
    );

    let (look_again, asked) = mpsc::channel();
    let state = Arc::new(Mutex::new(PermGuardState {
        microphone: Microphone::new(&default_policy_store_path().with_file_name("muted-microphones")),
        look_again: look_again.clone(),
        mic_policies,
        cam_policies,
        blocked_network_scopes: HashMap::new(),
    }));

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.PermGuard")?
        .serve_at("/org/ultima/PermGuard", PermGuardService { state: state.clone() })?
        .build()
        .await?;
    tracing::info!("ultima-perm-guard listening on org.ultima.PermGuard");

    // Which windows are there?
    let windows = state.clone();
    std::thread::spawn(move || loop {
        let why = ultima_freezer::focus::watch(|now| {
            let mut guard = windows.lock().expect("perm guard lock");
            guard.microphone.windows(&now, Instant::now());
            if !guard.microphone.running.is_empty() {
                let _ = guard.look_again.send(());
            }
        });
        windows.lock().expect("perm guard lock").microphone.blind();
        tracing::warn!("Nobody says which windows there are: {why:?}");
        std::thread::sleep(Duration::from_secs(20));
    });

    // Does somebody start to listen?
    std::thread::spawn(move || loop {
        if let Err(e) = listen(&look_again) {
            tracing::warn!("The sound server does not answer: {e}");
        }
        std::thread::sleep(Duration::from_secs(5));
    });

    tokio::task::spawn_blocking(move || {
        while asked.recv().is_ok() {
            while asked.try_recv().is_ok() {}
            let streams = ultima_freezer::sound::now();
            let guard = &mut *state.lock().expect("perm guard lock");
            for (stream, muted) in guard.microphone.check(&streams, &guard.mic_policies, Instant::now()) {
                set_muted(stream, muted);
                let app = streams.iter().find(|s| s.number == stream).and_then(|s| s.app.as_deref());
                tracing::info!(app, muted, "Microphone of an app");
            }
        }
    })
    .await?;
    Ok(())
}
