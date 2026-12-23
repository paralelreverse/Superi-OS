//! Phase 5 Continuity & Accessibility Settings Extensions served over D-Bus:
//! - Cloud Sync (`rclone` bisync backend + Welcome `cloud_providers` integration)
//! - Phone Link & Devices (`kdeconnect-cli` + optional wireless `scrcpy`)
//! - Family & Parental Controls (local `malcontent` + store/installer guardrails)
//! - Remote Help (`wayvnc`: per-session RSA-AES key and random password, local network or VPN address only, 15-minute expiry)
//! - Accessibility & Voice (shared Parakeet PTT hotkey, Live Captions, Master AI Off-Switch)

use crate::state::{
    config_root, home_root, read_cloud_providers_from_settings, read_settings_bool,
    write_settings_bool,
};
use std::fs;
use std::io::Read;
use std::process::Command;
use ultima_settings_ext_protocol::{
    DeclarativeWidget, ExtensionMetadata, ExtensionPageSchema, ExtensionSection,
};

pub fn cloud_sync_schema() -> ExtensionPageSchema {
    let providers = read_cloud_providers_from_settings();
    let summary = if providers.is_empty() {
        "No cloud providers selected yet — pick one in Ultima Welcome or configure an rclone remote.".to_string()
    } else {
        format!("Selected providers: {}", providers.join(", "))
    };
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "cloud-sync".into(),
            title: "Cloud Sync".into(),
            icon_name: "folder-remote-symbolic".into(),
            subtitle: "Offline-first two-way folder sync (rclone bisync)".into(),
        },
        sections: vec![ExtensionSection {
            title: "Providers & Conflict Policy".into(),
            widgets: vec![
                DeclarativeWidget::StatusBanner {
                    title: "Zero-Telemetry Local Sync".into(),
                    detail: summary,
                },
                DeclarativeWidget::Toggle {
                    id: "cloud_sync_enabled".into(),
                    label: "Enable Two-Way Offline Sync".into(),
                    description: Some("Mirrors selected folders locally using rclone bisync.".into()),
                    value: !providers.is_empty(),
                },
                DeclarativeWidget::Dropdown {
                    id: "cloud_conflict_policy".into(),
                    label: "Conflict Resolution".into(),
                    options: vec!["newer".into(), "keep-both".into(), "remote".into(), "local".into()],
                    selected: "newer".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "rclone_list_remotes".into(),
                    label: "List Configured Cloud Remotes".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "cloud_sync_now".into(),
                    label: "Sync Now".into(),
                },
            ],
        }],
    }
}

pub fn phone_link_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "phone-link".into(),
            title: "Phone Link & Devices".into(),
            icon_name: "phone-symbolic".into(),
            subtitle: "KDE Connect · Shared Clipboard · Optional Wireless scrcpy".into(),
        },
        sections: vec![ExtensionSection {
            title: "Connected Mobile Devices".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "kdeconnect_clipboard".into(),
                    label: "Sync Clipboard with Phone".into(),
                    description: None,
                    value: true,
                },
                DeclarativeWidget::Toggle {
                    id: "kdeconnect_notifications".into(),
                    label: "Mirror Phone Notifications into The Hub".into(),
                    description: None,
                    value: true,
                },
                DeclarativeWidget::ActionButton {
                    id: "kdeconnect_list".into(),
                    label: "List Paired Devices".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "kdeconnect_refresh".into(),
                    label: "Refresh LAN Discovery".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "scrcpy_wireless".into(),
                    label: "Launch Wireless Phone Screen (scrcpy)".into(),
                },
            ],
        }],
    }
}

pub fn parental_controls_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "parental-controls".into(),
            title: "Family & Parental Controls".into(),
            icon_name: "system-users-symbolic".into(),
            subtitle: "Local malcontent app limits & safe-install guardrails".into(),
        },
        sections: vec![ExtensionSection {
            title: "Safety Guardrails".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "restrict_unverified_flatpaks".into(),
                    label: "Restrict Unverified Flatpaks".into(),
                    description: Some("Limits installs to Verified Official Store entries.".into()),
                    value: false,
                },
                DeclarativeWidget::Toggle {
                    id: "restrict_windows_installers".into(),
                    label: "Block Unknown Windows Installers".into(),
                    description: Some("Prevents running uncatalogued .exe/.msi files.".into()),
                    value: false,
                },
                DeclarativeWidget::Toggle {
                    id: "safe_search_enforced".into(),
                    label: "Enforce Safe Search Defaults".into(),
                    description: None,
                    value: false,
                },
                DeclarativeWidget::ActionButton {
                    id: "malcontent_open".into(),
                    label: "Open Parental Controls (malcontent)".into(),
                },
            ],
        }],
    }
}

pub fn probe_tool_in_path(binary: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(binary).is_file())
}

/// Run an external CLI checking both `NotFound` ("not installed") and non-zero exit status.
pub fn run_tool_checked(binary: &str, args: &[&str], friendly_name: &str) -> Result<String, String> {
    match Command::new(binary).args(args).output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok(stdout)
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let detail = if stderr.is_empty() {
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            } else {
                stderr
            };
            if detail.is_empty() {
                Err(format!("{friendly_name} (`{binary}`) failed with exit status {}.", out.status))
            } else {
                Err(format!("{friendly_name} (`{binary}`) failed ({}): {detail}", out.status))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("{friendly_name} (`{binary}`) is not installed on this system."))
        }
        Err(e) => Err(format!("Could not run {friendly_name} (`{binary}`): {e}")),
    }
}

/// Spawn a GUI tool checking that the binary actually exists and launches cleanly.
pub fn spawn_gui_checked(binary: &str, args: &[String], friendly_name: &str) -> Result<(), String> {
    match Command::new(binary).args(args).spawn() {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("{friendly_name} (`{binary}`) is not installed on this system."))
        }
        Err(e) => Err(format!("Could not launch {friendly_name} (`{binary}`): {e}")),
    }
}

/// Port Remote Help listens on (the standard VNC port).
pub const REMOTE_HELP_PORT: u16 = 5900;
/// How long a Remote Help session stays open before `timeout` ends it.
pub const REMOTE_HELP_TTL_SECS: u32 = 900;
/// Length of the per-session password. 16 characters from a 32-symbol alphabet is 80 bits.
pub const REMOTE_HELP_PASSWORD_LEN: usize = 16;
/// Unambiguous symbols (no 0/O, 1/l/I) so the password can be read out over the phone.
const PASSWORD_ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// wayvnc config for one Remote Help session.
///
/// `rsa_private_key_file` turns on wayvnc's RSA-AES security type, which encrypts the
/// whole session and protects the password in transit. wayvnc never falls back to
/// unencrypted VNC authentication unless `relax_encryption` is set, and this config does
/// not set it, so a client without RSA-AES (or TLS) support cannot connect at all.
pub fn render_wayvnc_ephemeral_config(password: &str, rsa_key_path: &std::path::Path) -> String {
    format!(
        "enable_auth=true\nusername=ultima-help\npassword={password}\nrsa_private_key_file={}\n",
        rsa_key_path.display()
    )
}

/// `timeout <ttl> wayvnc --config <file> <address> <port>`. The address is one local
/// network address, never `0.0.0.0`.
pub fn build_wayvnc_timeout_args(
    config_path: &std::path::Path,
    address: std::net::Ipv4Addr,
    ttl_secs: u32,
) -> Vec<String> {
    vec![
        ttl_secs.to_string(),
        "wayvnc".into(),
        "--config".into(),
        config_path.display().to_string(),
        address.to_string(),
        REMOTE_HELP_PORT.to_string(),
    ]
}

/// Addresses Remote Help may listen on: private LAN ranges (RFC 1918) and the shared
/// 100.64.0.0/10 range that Tailscale and similar VPNs use. Public, loopback,
/// link-local and unspecified addresses are refused, so the desktop is never offered
/// straight to the internet.
pub fn is_remote_help_address_allowed(addr: std::net::Ipv4Addr) -> bool {
    let o = addr.octets();
    let cgnat = o[0] == 100 && (64..=127).contains(&o[1]);
    addr.is_private() || cgnat
}

/// Parse the `src` address out of `ip -4 route get <dest>` output.
pub fn parse_route_src(output: &str) -> Option<std::net::Ipv4Addr> {
    let mut words = output.split_whitespace();
    while let Some(w) = words.next() {
        if w == "src" {
            return words.next()?.parse().ok();
        }
    }
    None
}

/// The address of the interface the default route uses, if it is a local network one.
fn pick_remote_help_address() -> Result<std::net::Ipv4Addr, String> {
    let out = run_tool_checked("ip", &["-4", "route", "get", "192.0.2.1"], "Network lookup")?;
    let addr = parse_route_src(&out)
        .ok_or_else(|| "Remote Help could not find this PC's local network address.".to_string())?;
    if is_remote_help_address_allowed(addr) {
        Ok(addr)
    } else {
        Err(format!(
            "Remote Help only listens on a local network or VPN address, and this PC's address ({addr}) is not one. Connect to your home or office network, or a VPN such as Tailscale, and try again."
        ))
    }
}

/// Fill `buf` from the kernel CSPRNG. There is deliberately no fallback.
fn fill_random(buf: &mut [u8]) -> Result<(), String> {
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(buf))
        .map_err(|e| format!("Remote Help could not read secure random bytes: {e}"))
}

/// Map random bytes onto the password alphabet. 256 is a multiple of 32, so there is no
/// modulo bias.
pub fn password_from_random_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| PASSWORD_ALPHABET[(*b as usize) % PASSWORD_ALPHABET.len()] as char)
        .collect()
}

/// A new random password for one Remote Help session.
pub fn generate_session_password() -> Result<String, String> {
    let mut bytes = [0u8; REMOTE_HELP_PASSWORD_LEN];
    fill_random(&mut bytes)?;
    Ok(password_from_random_bytes(&bytes))
}

/// Private per-user directory for the session's config, key and log. It must live in
/// `$XDG_RUNTIME_DIR` (a per-user tmpfs, wiped at logout); `/tmp` is not acceptable.
fn remote_help_runtime_dir() -> Result<std::path::PathBuf, String> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "Remote Help needs XDG_RUNTIME_DIR, which is not set.".to_string())?;
    let dir = std::path::PathBuf::from(base).join("ultima-remote-help");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create Remote Help runtime dir: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("Failed to protect Remote Help runtime dir: {e}"))?;
    }
    Ok(dir)
}

/// Create (or replace) a file readable by its owner only, from the start.
fn write_private_file(path: &std::path::Path, contents: &str) -> Result<(), String> {
    use std::io::Write;
    let _ = fs::remove_file(path);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .and_then(|mut f| f.write_all(contents.as_bytes()))
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

/// Remove everything a session left behind (config with the password, RSA key, log).
fn remove_remote_help_files(dir: &std::path::Path) {
    for name in ["wayvnc.conf", "rsa_key.pem", "rsa_key.pem.pub", "wayvnc.log", "pid"] {
        let _ = fs::remove_file(dir.join(name));
    }
}

/// Stop a running session, if any. Returns whether one was stopped.
fn stop_remote_help(dir: &std::path::Path) -> bool {
    let mut stopped = false;
    if let Ok(pid_raw) = fs::read_to_string(dir.join("pid")) {
        let pid = pid_raw.trim();
        if !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) {
            // `timeout` passes SIGTERM on to wayvnc.
            stopped = Command::new("kill")
                .arg(pid)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        }
    }
    remove_remote_help_files(dir);
    stopped
}

fn start_remote_help() -> String {
    if !probe_tool_in_path("wayvnc") {
        return "Remote Help is not installed (`wayvnc` not found).".into();
    }
    let dir = match remote_help_runtime_dir() {
        Ok(d) => d,
        Err(e) => return e,
    };
    // One session at a time: end any previous one and its files first.
    stop_remote_help(&dir);

    let address = match pick_remote_help_address() {
        Ok(a) => a,
        Err(e) => return e,
    };
    let password = match generate_session_password() {
        Ok(p) => p,
        Err(e) => return e,
    };

    // Fresh RSA key for this session only (enables wayvnc's RSA-AES encryption).
    let key_path = dir.join("rsa_key.pem");
    let key_s = key_path.display().to_string();
    if let Err(e) = run_tool_checked(
        "ssh-keygen",
        &["-q", "-m", "pem", "-t", "rsa", "-b", "3072", "-N", "", "-f", &key_s],
        "Session key generation",
    ) {
        remove_remote_help_files(&dir);
        return format!("Remote Help could not create its encryption key, so it did not start. {e}");
    }

    let conf_path = dir.join("wayvnc.conf");
    if let Err(e) = write_private_file(&conf_path, &render_wayvnc_ephemeral_config(&password, &key_path)) {
        remove_remote_help_files(&dir);
        return e;
    }

    let log_path = dir.join("wayvnc.log");
    let log = match fs::File::create(&log_path) {
        Ok(f) => f,
        Err(e) => {
            remove_remote_help_files(&dir);
            return format!("Failed to create Remote Help log: {e}");
        }
    };
    let args = build_wayvnc_timeout_args(&conf_path, address, REMOTE_HELP_TTL_SECS);
    let mut child = match Command::new("timeout")
        .args(&args)
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            remove_remote_help_files(&dir);
            return format!("Failed to launch `wayvnc`: {e}");
        }
    };

    // wayvnc exits within a moment when it cannot run here, for example when the
    // compositor lacks the screen-capture or virtual-input protocols it needs.
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        match child.try_wait() {
            Ok(Some(status)) => {
                let detail = fs::read_to_string(&log_path).unwrap_or_default();
                let detail = detail.trim();
                remove_remote_help_files(&dir);
                return if detail.is_empty() {
                    format!("Remote Help is not available on this desktop (`wayvnc` exited with {status}).")
                } else {
                    format!("Remote Help is not available on this desktop (`wayvnc` exited with {status}): {detail}")
                };
            }
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                remove_remote_help_files(&dir);
                return format!("Could not check that `wayvnc` started: {e}");
            }
        }
    }
    if let Err(e) = write_private_file(&dir.join("pid"), &child.id().to_string()) {
        let _ = child.kill();
        remove_remote_help_files(&dir);
        return e;
    }
    format!(
        "Remote Help is on for 15 minutes at {address}:{port}. Give your helper the user name `ultima-help` and the password `{password}`. Their VNC viewer must support RSA-AES encryption (TigerVNC 1.13 or later, or RealVNC Viewer); older viewers cannot connect. Choose Revoke when you're done.",
        port = REMOTE_HELP_PORT
    )
}

pub fn remote_help_schema() -> ExtensionPageSchema {
    let wayvnc_installed = probe_tool_in_path("wayvnc");
    let (banner_title, banner_detail) = if wayvnc_installed {
        (
            "Off by Default · Auto-Expires in 15 min".into(),
            "Each session gets a new random password and encryption key, and listens only on your local network or VPN address.".into(),
        )
    } else {
        (
            "Not Installed (`wayvnc` missing)".into(),
            "Install `wayvnc` to enable Remote Help.".into(),
        )
    };
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "remote-help".into(),
            title: "Remote Help".into(),
            icon_name: "preferences-desktop-remote-desktop-symbolic".into(),
            subtitle: "Let someone you trust see and control this PC for 15 minutes".into(),
        },
        sections: vec![ExtensionSection {
            title: "Assisted Support Session".into(),
            widgets: vec![
                DeclarativeWidget::StatusBanner {
                    title: banner_title,
                    detail: banner_detail,
                },
                DeclarativeWidget::Toggle {
                    id: "remote_help_enabled".into(),
                    label: "Enable Remote Help Portal".into(),
                    description: Some("Requires `wayvnc`. Automatically expires after 15 minutes.".into()),
                    value: false,
                },
                DeclarativeWidget::ActionButton {
                    id: "remote_help_start".into(),
                    label: "Start Session & Show Password".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "remote_help_revoke".into(),
                    label: "Revoke All Sessions".into(),
                },
            ],
        }],
    }
}

pub fn accessibility_voice_schema() -> ExtensionPageSchema {
    let ai_enabled = read_settings_bool("ai_master_enabled", true);
    let assistant_internet = read_settings_bool("assistant_internet_enabled", false);
    let confirm_state_changes = read_settings_bool("assistant_confirm_state_changes", true);
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "accessibility-voice".into(),
            title: "Accessibility & Voice".into(),
            icon_name: "preferences-desktop-accessibility-symbolic".into(),
            subtitle: "Parakeet push-to-talk dictation · Live Captions · Master AI Off-Switch".into(),
        },
        sections: vec![ExtensionSection {
            title: "Dictation, Captions & Privacy".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "ai_master_enabled".into(),
                    label: "Master Local AI Switch".into(),
                    description: Some("Off disables llama-server, Tier 1/2 enrichment, voice ASR, and Assistant internet.".into()),
                    value: ai_enabled,
                },
                DeclarativeWidget::Toggle {
                    id: "assistant_internet_enabled".into(),
                    label: "Let Assistant use the internet".into(),
                    description: Some("Off by default. Enables web search, Open-Meteo weather, and ECB currency conversion; overrides app-ultima-assistant.scope firewall.".into()),
                    value: assistant_internet,
                },
                DeclarativeWidget::Toggle {
                    id: "assistant_confirm_state_changes".into(),
                    label: "Confirm Assistant State Changes".into(),
                    description: Some("Ask before Ultima Assistant trashes files, flips system toggles, edits calendar events, or runs app/MCP mutations.".into()),
                    value: confirm_state_changes,
                },
                DeclarativeWidget::Toggle {
                    id: "live_captions_enabled".into(),
                    label: "System Live Captions".into(),
                    description: Some("Streams local Parakeet captions via org.ultima.Accessibility.Voice.".into()),
                    value: false,
                },
                DeclarativeWidget::Dropdown {
                    id: "ptt_hotkey".into(),
                    label: "Push-to-Talk Hotkey".into(),
                    options: vec!["Super+Space".into(), "Hold Space".into(), "Right Alt".into()],
                    selected: "Super+Space".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "voice_test_status".into(),
                    label: "Check Voice Daemon Status".into(),
                },
            ],
        }],
    }
}

/// Build safe `rclone bisync` CLI arguments without shell expansion.
pub fn build_rclone_bisync_args(
    local_dir: &str,
    remote_name: &str,
    conflict_policy: &str,
) -> Vec<String> {
    let conflict = match conflict_policy {
        "newer" | "remote" | "local" | "keep-both" => conflict_policy,
        _ => "newer",
    };
    let conflict_flag = match conflict {
        "remote" => "--conflict-resolve=newer",
        "local" => "--conflict-resolve=path1",
        "keep-both" => "--conflict-resolve=none",
        _ => "--conflict-resolve=newer",
    };
    vec![
        "bisync".into(),
        local_dir.to_string(),
        format!("{remote_name}:"),
        conflict_flag.into(),
        "--resilient".into(),
        "--recover".into(),
    ]
}

/// Build wireless `scrcpy --tcpip` CLI args for an Android device on LAN.
pub fn build_scrcpy_wireless_args(endpoint: &str) -> Vec<String> {
    let clean = endpoint.trim();
    if clean.is_empty() {
        vec!["--tcpip".into(), "--stay-awake".into()]
    } else {
        vec![format!("--tcpip={clean}"), "--stay-awake".into()]
    }
}

fn sync_assistant_network_rule(online: bool) {
    let uid: u32 = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|raw| {
            raw.lines()
                .find_map(|l| l.strip_prefix("Uid:"))
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|n| n.parse::<u32>().ok())
        })
        .unwrap_or(1000);
    let scope = format!(
        "user.slice/user-{uid}.slice/user@{uid}.service/app.slice/app-ultima-assistant.scope"
    );
    let _ = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.ultima.PermGuard",
            "/org/ultima/PermGuard",
            "org.ultima.PermGuard",
            "SetNetworkEnabled",
            "ssb",
            "org.ultima.Assistant",
            &scope,
            if online { "true" } else { "false" },
        ])
        .status();
}

pub fn handle_continuity_widget(ext_id: &str, widget_id: &str, val: &str) {
    let trimmed = val.trim().trim_matches('"');
    match (ext_id, widget_id) {
        ("accessibility-voice", "ai_master_enabled") => {
            if let Ok(b) = trimmed.parse::<bool>() {
                let _ = write_settings_bool("ai_master_enabled", b);
                let effective = b && read_settings_bool("assistant_internet_enabled", false);
                sync_assistant_network_rule(effective);
            }
        }
        ("accessibility-voice", "assistant_internet_enabled") => {
            if let Ok(b) = trimmed.parse::<bool>() {
                let _ = write_settings_bool("assistant_internet_enabled", b);
                let effective = b && read_settings_bool("ai_master_enabled", true);
                sync_assistant_network_rule(effective);
            }
        }
        ("accessibility-voice", "assistant_confirm_state_changes") => {
            if let Ok(b) = trimmed.parse::<bool>() {
                let _ = write_settings_bool("assistant_confirm_state_changes", b);
            }
        }
        ("accessibility-voice", "live_captions_enabled") => {
            if let Ok(b) = trimmed.parse::<bool>() {
                let flag = if b { "true" } else { "false" };
                let _ = Command::new("busctl")
                    .args([
                        "--user",
                        "call",
                        "org.ultima.Accessibility.Voice",
                        "/org/ultima/Accessibility/Voice",
                        "org.ultima.Accessibility.Voice",
                        "SetLiveCaptionsEnabled",
                        "b",
                        flag,
                    ])
                    .status();
            }
        }
        ("cloud-sync", "cloud_sync_enabled") | ("cloud-sync", "cloud_conflict_policy") => {
            let path = config_root().join("ultima/cloud-sync.json");
            let mut root = fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(obj) = root.as_object_mut() {
                obj.insert(widget_id.to_string(), serde_json::json!(trimmed));
            }
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(path, serde_json::to_string_pretty(&root).unwrap_or_default());
        }
        _ => {}
    }
}

pub fn handle_continuity_action(action_id: &str) -> Option<String> {
    let out = match action_id {
        "rclone_list_remotes" => match run_tool_checked("rclone", &["listremotes"], "Cloud Sync") {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => "No rclone remotes configured yet.".into(),
            Err(e) => e,
        },
        "cloud_sync_now" => {
            let remotes = match run_tool_checked("rclone", &["listremotes"], "Cloud Sync") {
                Ok(s) => s,
                Err(e) => return Some(e),
            };
            let Some(first) = remotes.lines().next().map(|l| l.trim().trim_end_matches(':')) else {
                return Some("Configure an rclone remote before syncing.".into());
            };
            if first.is_empty() {
                return Some("Configure an rclone remote before syncing.".into());
            }
            let local_dir = home_root().join("Cloud").to_string_lossy().to_string();
            let args = build_rclone_bisync_args(&local_dir, first, "newer");
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            match run_tool_checked("rclone", &arg_refs, "Cloud Sync") {
                Ok(_) => format!("Synced {local_dir} with {first}:"),
                Err(e) => e,
            }
        }
        "kdeconnect_list" => {
            match run_tool_checked("kdeconnect-cli", &["--list-devices"], "KDE Connect") {
                Ok(s) if !s.is_empty() => s,
                Ok(_) => "No paired KDE Connect devices found.".into(),
                Err(e) => e,
            }
        }
        "kdeconnect_refresh" => {
            match run_tool_checked("kdeconnect-cli", &["--refresh"], "KDE Connect") {
                Ok(_) => "Refreshed KDE Connect LAN discovery.".into(),
                Err(e) => e,
            }
        }
        "scrcpy_wireless" => {
            let args = build_scrcpy_wireless_args("");
            match spawn_gui_checked("scrcpy", &args, "Wireless Phone Screen") {
                Ok(()) => "Launched wireless scrcpy session.".into(),
                Err(e) => e,
            }
        }
        "malcontent_open" => match spawn_gui_checked("malcontent-control", &[], "Parental Controls") {
            Ok(()) => "Opened malcontent-control.".into(),
            Err(e) => e,
        },
        "remote_help_start" => start_remote_help(),
        "remote_help_revoke" => match remote_help_runtime_dir() {
            Ok(dir) => {
                if stop_remote_help(&dir) {
                    "Remote Help session ended. Its password and encryption key are deleted.".into()
                } else {
                    "No Remote Help session was running.".into()
                }
            }
            Err(e) => e,
        },
        "voice_test_status" => match run_tool_checked(
            "busctl",
            &[
                "--user",
                "call",
                "org.ultima.Accessibility.Voice",
                "/org/ultima/Accessibility/Voice",
                "org.ultima.Accessibility.Voice",
                "GetVoiceStatusJson",
            ],
            "Voice Daemon",
        ) {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => "ultima-voice-daemon returned empty status.".into(),
            Err(e) => e,
        },
        _ => return None,
    };
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_safe_rclone_and_scrcpy_args() {
        let rc = build_rclone_bisync_args("/home/alex/Cloud", "gdrive", "local");
        assert_eq!(rc[0], "bisync");
        assert_eq!(rc[1], "/home/alex/Cloud");
        assert_eq!(rc[2], "gdrive:");
        assert!(rc.contains(&"--resilient".to_string()));

        let sc = build_scrcpy_wireless_args("192.168.1.25:5555");
        assert_eq!(sc, vec!["--tcpip=192.168.1.25:5555", "--stay-awake"]);

        let missing = run_tool_checked("definitely-missing-ultima-tool-xyz", &[], "Missing Tool");
        assert!(missing.unwrap_err().contains("not installed"));
    }

    #[test]
    fn remote_help_config_is_encrypted_and_never_relaxed() {
        let key = std::path::Path::new("/run/user/1000/ultima-remote-help/rsa_key.pem");
        let conf = render_wayvnc_ephemeral_config("abcdefghijkmnpqr", key);
        assert!(conf.contains("enable_auth=true"));
        assert!(conf.contains("password=abcdefghijkmnpqr"));
        assert!(conf.contains("rsa_private_key_file=/run/user/1000/ultima-remote-help/rsa_key.pem"));
        assert!(!conf.contains("relax_encryption"));
    }

    #[test]
    fn remote_help_listens_on_one_local_address_only() {
        let lan: std::net::Ipv4Addr = "192.168.1.20".parse().unwrap();
        let args = build_wayvnc_timeout_args(std::path::Path::new("/run/user/1000/w.conf"), lan, 900);
        assert_eq!(args, vec!["900", "wayvnc", "--config", "/run/user/1000/w.conf", "192.168.1.20", "5900"]);
        assert!(!args.iter().any(|a| a == "0.0.0.0"));

        for ok in ["10.0.0.5", "172.16.4.2", "192.168.0.10", "100.101.1.2"] {
            assert!(is_remote_help_address_allowed(ok.parse().unwrap()), "{ok}");
        }
        for bad in ["0.0.0.0", "127.0.0.1", "169.254.3.4", "8.8.8.8", "100.128.0.1", "172.32.0.1"] {
            assert!(!is_remote_help_address_allowed(bad.parse().unwrap()), "{bad}");
        }
    }

    #[test]
    fn parses_route_source_address() {
        let out = "192.0.2.1 via 192.168.1.1 dev wlp2s0 src 192.168.1.20 uid 1000 \n    cache";
        assert_eq!(parse_route_src(out), Some("192.168.1.20".parse().unwrap()));
        assert_eq!(parse_route_src("unreachable"), None);
    }

    #[test]
    fn session_password_is_long_and_unambiguous() {
        let pw = password_from_random_bytes(&[0, 31, 32, 255, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]);
        assert_eq!(pw.len(), REMOTE_HELP_PASSWORD_LEN);
        assert!(pw.chars().all(|c| PASSWORD_ALPHABET.contains(&(c as u8))));
        assert!(!pw.contains(['0', 'o', '1', 'l', 'I', 'O']));
        assert_eq!(&pw[..4], "a9a9");
    }
}
