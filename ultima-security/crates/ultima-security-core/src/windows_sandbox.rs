//! Isolated Windows Compatibility layer helpers (§3.4, W1, W8):
//! 1. Desktop Windows Software -> Bottles (v67+ Eagle Analyzer) wrapped in Ultima's own `bwrap`
//!    sandbox (`ultima-winbox`), with per-app isolated prefix under
//!    `<xdg_data_home>/ultima/winapps/<slug>`, zero default `~/` or `Z:` mapping, explicit
//!    `D:`/`E:` drive bindings at `/mnt/ultima-drives/<LETTER>`, and a dedicated systemd
//!    `cgroup v2` scope for live `nftables` network kill switch & freezing.
//! 2. Windows Games -> Proton / `umu-launcher` via `bottles-cli umu` inside `bwrap` strictly
//!    sandboxed to `~/Games` ONLY (blocking `~/Documents`, `~/.ssh`, browsers).

use crate::policy::{AppPermissionPolicy, MicCamState, StoragePreset};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Mount root inside the `bwrap` sandbox for explicitly granted Windows drives (`D:`, `E:`, ...).
pub const DRIVES_MOUNT_ROOT: &str = "/mnt/ultima-drives";

/// Read-only mount root inside the `bwrap` sandbox for an installer passed to `ultima-winbox`.
pub const INSTALLER_MOUNT_ROOT: &str = "/mnt/ultima-installer";

/// Fixed `XDG_RUNTIME_DIR` inside the `bwrap` sandbox.
pub const SANDBOX_RUNTIME_DIR: &str = "/run/user/ultima";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BottleIsolationSpec {
    pub bottle_name: String,
    pub systemd_scope_unit: String,
    pub expose_home_dir: bool,
    pub expose_z_root: bool,
    pub eagle_analyzer: bool,
    pub scoped_binds: Vec<String>,
    pub network_enabled: bool,
    #[serde(default)]
    pub network_never: bool,
    #[serde(default)]
    pub usb_devices_enabled: bool,
    #[serde(default)]
    pub camera_enabled: bool,
    #[serde(default)]
    pub prefer_wayland_driver: bool,
}

/// Host paths and environment values needed to construct a deterministic `bwrap` command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinboxPaths {
    pub xdg_data_home: PathBuf,
    pub home_dir: PathBuf,
    pub runtime_dir: Option<PathBuf>,
    pub wayland_display: Option<String>,
    pub x11_display: Option<String>,
    pub runners_dir: PathBuf,
    /// The one folder of the person that every Windows program sees, as its "Documents" and "Downloads".
    pub shared_dir: PathBuf,
    pub video_devices: Vec<PathBuf>,
    pub hidraw_devices: Vec<PathBuf>,
}

impl WinboxPaths {
    /// Collect host paths from the current user session environment.
    pub fn from_env() -> Self {
        let home_dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let xdg_data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home_dir.join(".local/share"));
        let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let wayland_display = std::env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty());
        let x11_display = std::env::var("DISPLAY").ok().filter(|s| !s.is_empty());
        let runners_dir = xdg_data_home.join("ultima/runners");
        let shared_dir = home_dir.join("Documents/Windows apps");
        Self {
            xdg_data_home,
            home_dir,
            runtime_dir,
            wayland_display,
            x11_display,
            runners_dir,
            shared_dir,
            video_devices: enumerate_dev_prefix("/dev", "video"),
            hidraw_devices: enumerate_dev_prefix("/dev", "hidraw"),
        }
    }
}

fn enumerate_dev_prefix(dev_dir: &str, prefix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dev_dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if let Some(rest) = name_str.strip_prefix(prefix) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                found.push(entry.path());
            }
        }
    }
    found.sort();
    found
}

/// An explicit host directory mapped to a Windows drive letter (`D:`, `E:`, ...) inside `bwrap`.
/// `Z:` (host root) is never emitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveMapping {
    pub letter: char,
    pub host_path: PathBuf,
    pub mount_path: PathBuf,
    pub readonly: bool,
}

/// Convert a bottle or app name into a safe lowercase slug usable in systemd unit names and paths.
pub fn sanitize_winapp_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "winapp".to_string()
    } else {
        trimmed
    }
}

/// Per-app writable data root for a sandboxed Windows app (`<xdg_data_home>/ultima/winapps/<slug>`).
pub fn winapp_data_root(xdg_data_home: &Path, slug: &str) -> PathBuf {
    let safe_slug = sanitize_winapp_slug(slug);
    xdg_data_home.join("ultima/winapps").join(safe_slug)
}

/// Generate an isolated per-app Bottle spec inheriting Ultima's permission matrix.
pub fn generate_bottle_isolation_spec(
    bottle_name: &str,
    policy: &AppPermissionPolicy,
) -> BottleIsolationSpec {
    let slug = sanitize_winapp_slug(bottle_name);

    let (expose_home_dir, scoped_binds) = match &policy.storage_preset {
        StoragePreset::NoFiles => (false, Vec::new()),
        StoragePreset::MusicRo => (false, vec!["xdg-music:ro".into()]),
        StoragePreset::MusicRw => (false, vec!["xdg-music:rw".into()]),
        StoragePreset::MediaRo => (false, vec!["xdg-pictures:ro".into(), "xdg-videos:ro".into()]),
        StoragePreset::CustomFolder(dir) => (false, vec![dir.clone()]),
        StoragePreset::FullHome => (true, vec!["home".into()]),
    };

    BottleIsolationSpec {
        bottle_name: bottle_name.to_string(),
        systemd_scope_unit: format!("app-ultima-bottle-{slug}.scope"),
        expose_home_dir,
        expose_z_root: false,
        eagle_analyzer: true,
        scoped_binds,
        network_enabled: policy.network_enabled && !policy.network_never,
        network_never: policy.network_never,
        usb_devices_enabled: policy.usb_devices_enabled,
        camera_enabled: policy.camera_policy != MicCamState::Deny,
        prefer_wayland_driver: policy.prefer_wayland_driver,
    }
}

/// Resolve a `StoragePreset` into explicit `D:`/`E:`/... Windows drive mappings (never `Z:`).
pub fn resolve_drive_mappings(preset: &StoragePreset, home_dir: &Path) -> Vec<DriveMapping> {
    let mut specs: Vec<(PathBuf, bool)> = Vec::new();
    match preset {
        StoragePreset::NoFiles => {}
        StoragePreset::MusicRo => specs.push((home_dir.join("Music"), true)),
        StoragePreset::MusicRw => specs.push((home_dir.join("Music"), false)),
        StoragePreset::MediaRo => {
            specs.push((home_dir.join("Pictures"), true));
            specs.push((home_dir.join("Videos"), true));
        }
        StoragePreset::CustomFolder(entry) => {
            let (raw_path, readonly) = match entry.rsplit_once(':') {
                Some((p, "ro")) => (p, true),
                Some((p, "rw")) | Some((p, "create")) => (p, false),
                _ => (entry.as_str(), false),
            };
            let host_path = expand_storage_entry_path(raw_path, home_dir);
            if !raw_path.is_empty() && !raw_path.split('/').any(|s| s == "..") {
                specs.push((host_path, readonly));
            }
        }
        StoragePreset::FullHome => {
            specs.push((home_dir.to_path_buf(), false));
        }
    }

    specs
        .into_iter()
        .enumerate()
        .filter_map(|(idx, (host_path, readonly))| {
            let letter = (b'D' + idx as u8) as char;
            if !('D'..='Y').contains(&letter) {
                return None;
            }
            let mount_path = PathBuf::from(DRIVES_MOUNT_ROOT).join(letter.to_string());
            Some(DriveMapping {
                letter,
                host_path,
                mount_path,
                readonly,
            })
        })
        .collect()
}

fn expand_storage_entry_path(raw: &str, home_dir: &Path) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        home_dir.join(rest)
    } else if raw == "~" {
        home_dir.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("xdg-music") {
        append_rel(home_dir.join("Music"), rest)
    } else if let Some(rest) = raw.strip_prefix("xdg-pictures") {
        append_rel(home_dir.join("Pictures"), rest)
    } else if let Some(rest) = raw.strip_prefix("xdg-videos") {
        append_rel(home_dir.join("Videos"), rest)
    } else if let Some(rest) = raw.strip_prefix("xdg-documents") {
        append_rel(home_dir.join("Documents"), rest)
    } else if let Some(rest) = raw.strip_prefix("xdg-download") {
        append_rel(home_dir.join("Downloads"), rest)
    } else {
        PathBuf::from(raw)
    }
}

fn append_rel(base: PathBuf, rest: &str) -> PathBuf {
    let trimmed = rest.trim_start_matches('/');
    if trimmed.is_empty() {
        base
    } else {
        base.join(trimmed)
    }
}

/// Build the deny-by-default `bwrap` command-line arguments (without the leading `"bwrap"`
/// executable) and the matching `D:`/`E:` drive mappings for a Bottles/Wine Windows app.
pub fn build_winbox_bwrap_args(
    slug: &str,
    policy: &AppPermissionPolicy,
    paths: &WinboxPaths,
    installer_path: Option<&Path>,
    inner_cmd: &[String],
) -> (Vec<String>, Vec<DriveMapping>) {
    let app_root = winapp_data_root(&paths.xdg_data_home, slug);
    let drives = resolve_drive_mappings(&policy.storage_preset, &paths.home_dir);

    let mut args = vec![
        "--unshare-pid".into(),
        "--unshare-ipc".into(),
        "--unshare-uts".into(),
        "--new-session".into(),
        "--die-with-parent".into(),
        "--cap-drop".into(),
        "ALL".into(),
        "--unsetenv".into(),
        "DBUS_SESSION_BUS_ADDRESS".into(),
    ];

    if policy.network_never || !policy.network_enabled {
        args.push("--unshare-net".into());
    }

    // Minimal read-only system view
    args.extend([
        "--ro-bind".into(),
        "/usr".into(),
        "/usr".into(),
        "--ro-bind".into(),
        "/etc".into(),
        "/etc".into(),
        "--symlink".into(),
        "usr/lib".into(),
        "/lib".into(),
        "--symlink".into(),
        "usr/lib64".into(),
        "/lib64".into(),
        "--symlink".into(),
        "usr/bin".into(),
        "/bin".into(),
        "--symlink".into(),
        "usr/sbin".into(),
        "/sbin".into(),
        "--proc".into(),
        "/proc".into(),
        "--dev".into(),
        "/dev".into(),
        "--tmpfs".into(),
        "/tmp".into(),
        "--tmpfs".into(),
        "/run".into(),
    ]);

    // Empty tmpfs over $HOME so dotfiles (~/.ssh, ~/.gnupg, browser profiles) are invisible
    args.extend([
        "--tmpfs".into(),
        paths.home_dir.to_string_lossy().to_string(),
        "--setenv".into(),
        "HOME".into(),
        paths.home_dir.to_string_lossy().to_string(),
    ]);

    // Per-app writable data root acting as XDG_DATA_HOME inside the sandbox
    let app_root_s = app_root.to_string_lossy().to_string();
    args.extend([
        "--bind".into(),
        app_root_s.clone(),
        app_root_s.clone(),
        "--setenv".into(),
        "XDG_DATA_HOME".into(),
        app_root_s.clone(),
        "--setenv".into(),
        "WINEPREFIX".into(),
        format!("{app_root_s}/prefix"),
    ]);

    // What the program saves lands where the person finds it. Wine takes these for the Windows folders.
    // Games see nothing but their own folder.
    let is_game = policy.runtime == crate::policy::AppRuntimeKind::UmuGame;
    for name in ["Documents", "Downloads"].into_iter().filter(|_| !is_game) {
        args.extend([
            "--bind-try".into(),
            paths.shared_dir.to_string_lossy().to_string(),
            paths.home_dir.join(name).to_string_lossy().to_string(),
        ]);
    }

    // With internet: where names are looked up (/etc/resolv.conf points there).
    if policy.network_enabled && !policy.network_never {
        args.extend(["--ro-bind-try".into(), "/run/systemd/resolve".into(), "/run/systemd/resolve".into()]);
    }

    // Shared read-only Wine/Proton runners
    let runners_s = paths.runners_dir.to_string_lossy().to_string();
    args.extend(["--ro-bind-try".into(), runners_s.clone(), runners_s]);

    // Explicit drive mappings (D:, E:, ...) — never Z:
    for drive in &drives {
        args.push(if drive.readonly {
            "--ro-bind".into()
        } else {
            "--bind".into()
        });
        args.push(drive.host_path.to_string_lossy().to_string());
        args.push(drive.mount_path.to_string_lossy().to_string());
    }

    // Optional read-only installer file (W5)
    if let Some(installer) = installer_path {
        let filename = installer
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("installer.exe");
        let dest = format!("{INSTALLER_MOUNT_ROOT}/{filename}");
        args.extend([
            "--ro-bind".into(),
            installer.to_string_lossy().to_string(),
            dest,
        ]);
    }

    // GPU acceleration
    args.extend(["--dev-bind-try".into(), "/dev/dri".into(), "/dev/dri".into()]);

    // Session runtime dir (Wayland + audio sockets)
    args.extend([
        "--dir".into(),
        SANDBOX_RUNTIME_DIR.into(),
        "--setenv".into(),
        "XDG_RUNTIME_DIR".into(),
        SANDBOX_RUNTIME_DIR.into(),
    ]);

    if let Some(ref rt) = paths.runtime_dir {
        if let Some(ref wl) = paths.wayland_display {
            let src = rt.join(wl);
            let dst = format!("{SANDBOX_RUNTIME_DIR}/{wl}");
            args.extend([
                "--ro-bind-try".into(),
                src.to_string_lossy().to_string(),
                dst,
                "--setenv".into(),
                "WAYLAND_DISPLAY".into(),
                wl.clone(),
            ]);
        }

        // PipeWire + PulseAudio sockets
        let pw = rt.join("pipewire-0");
        args.extend([
            "--ro-bind-try".into(),
            pw.to_string_lossy().to_string(),
            format!("{SANDBOX_RUNTIME_DIR}/pipewire-0"),
        ]);
        let pulse = rt.join("pulse");
        args.extend([
            "--ro-bind-try".into(),
            pulse.to_string_lossy().to_string(),
            format!("{SANDBOX_RUNTIME_DIR}/pulse"),
            "--setenv".into(),
            "PULSE_SERVER".into(),
            format!("unix:{SANDBOX_RUNTIME_DIR}/pulse/native"),
        ]);
    }

    // X11 socket is only exposed when Wayland driver is not preferred
    if !policy.prefer_wayland_driver {
        if let Some(ref x11) = paths.x11_display {
            args.extend([
                "--ro-bind-try".into(),
                "/tmp/.X11-unix".into(),
                "/tmp/.X11-unix".into(),
                "--setenv".into(),
                "DISPLAY".into(),
                x11.clone(),
            ]);
        }
    }

    // Camera devices only when camera_policy != Deny
    if policy.camera_policy != MicCamState::Deny {
        for dev in &paths.video_devices {
            let s = dev.to_string_lossy().to_string();
            args.extend(["--dev-bind-try".into(), s.clone(), s]);
        }
    }

    // USB & controllers only when explicitly enabled
    if policy.usb_devices_enabled {
        args.extend([
            "--dev-bind-try".into(),
            "/dev/input".into(),
            "/dev/input".into(),
            "--dev-bind-try".into(),
            "/dev/bus/usb".into(),
            "/dev/bus/usb".into(),
        ]);
        for dev in &paths.hidraw_devices {
            let s = dev.to_string_lossy().to_string();
            args.extend(["--dev-bind-try".into(), s.clone(), s]);
        }
    }

    if !inner_cmd.is_empty() {
        args.push("--".into());
        args.extend(inner_cmd.iter().cloned());
    }

    (args, drives)
}

/// Wrap `bwrap` args inside a dedicated systemd user `cgroup v2` scope so `ultima-perm-guard`
/// can live-toggle network via `nftables` and `ultima-freezer` can freeze background apps.
pub fn build_systemd_scoped_winbox_args(scope_unit: &str, bwrap_args: &[String]) -> Vec<String> {
    let mut out = vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        format!("--unit={scope_unit}"),
        "bwrap".into(),
    ];
    out.extend(bwrap_args.iter().cloned());
    out
}

/// Build the `systemd-run --user --scope` wrapper args launching a Bottles Windows app
/// through `ultima-winbox` (which enforces the `bwrap` sandbox and strips `Z:`).
pub fn build_bottle_scoped_launch_args(spec: &BottleIsolationSpec, exe_name: &str) -> Vec<String> {
    let slug = sanitize_winapp_slug(&spec.bottle_name);
    vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        format!("--unit={}", spec.systemd_scope_unit),
        "ultima-winbox".into(),
        "run".into(),
        slug,
        "--bottle".into(),
        spec.bottle_name.clone(),
        "--exe".into(),
        exe_name.to_string(),
    ]
}

/// Build the hardened anti-DRM-snooping `bwrap` command for Proton / `umu-launcher` games (W8):
/// executes `bottles-cli umu` inside `bwrap` strictly restricting filesystem access to `games_dir`
/// ONLY (blocking `~/Documents`, `~/.ssh`, browsers). Does not depend on any `org.ultima.UmuRunner`.
pub fn build_umu_bwrap_args(
    game_id: &str,
    exe_path: &str,
    games_dir: &str,
    paths: &WinboxPaths,
) -> Vec<String> {
    let slug = sanitize_winapp_slug(game_id);
    let mut policy = AppPermissionPolicy::default_hardened(
        format!("umu:{slug}"),
        crate::policy::AppRuntimeKind::UmuGame,
    );
    policy.storage_preset = StoragePreset::CustomFolder(games_dir.to_string());
    policy.usb_devices_enabled = true; // Game controllers
    policy.prefer_wayland_driver = false; // Games commonly require XWayland

    let inner = vec![
        "env".into(),
        "PROTON_VERB=waitforexitandrun".into(),
        format!("GAMEID={game_id}"),
        "bottles-cli".into(),
        "umu".into(),
        "--exe".into(),
        exe_path.to_string(),
    ];

    let (args, _) = build_winbox_bwrap_args(&format!("umu-{slug}"), &policy, paths, None, &inner);
    args
}

/// Build the hardened anti-DRM-snooping launcher command for Proton / `umu-launcher` games (W8),
/// running `ultima-winbox umu` inside its own `app-ultima-umu-<slug>.scope`.
pub fn build_umu_game_sandbox_args(
    game_id: &str,
    exe_path: &str,
    games_dir: &str,
) -> Vec<String> {
    let slug = sanitize_winapp_slug(game_id);
    vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        format!("--unit=app-ultima-umu-{slug}.scope"),
        "ultima-winbox".into(),
        "umu".into(),
        "--game-id".into(),
        game_id.to_string(),
        "--games-dir".into(),
        games_dir.to_string(),
        "--exe".into(),
        exe_path.to_string(),
    ]
}

fn strip_control(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Render a Start Menu `.desktop` entry for a sandboxed Windows app (`ultima-winbox`).
pub fn render_winapp_desktop_entry(slug: &str, display_name: &str, icon_name: &str) -> String {
    let safe_slug = sanitize_winapp_slug(slug);
    let safe_name = strip_control(display_name);
    let safe_icon = strip_control(icon_name);
    let name = if safe_name.trim().is_empty() {
        safe_slug.as_str()
    } else {
        safe_name.trim()
    };
    let icon = if safe_icon.trim().is_empty() {
        "application-x-ms-dos-executable"
    } else {
        safe_icon.trim()
    };
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name={name}\n\
Exec=ultima-winbox run {safe_slug}\n\
Icon={icon}\n\
Terminal=false\n\
Categories=Wine;Application;\n\
X-Ultima-AppId=bottle:{safe_slug}\n\
X-Ultima-Runtime=Windows\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::AppRuntimeKind;

    fn test_paths() -> WinboxPaths {
        WinboxPaths {
            xdg_data_home: PathBuf::from("/home/alex/.local/share"),
            home_dir: PathBuf::from("/home/alex"),
            runtime_dir: Some(PathBuf::from("/run/user/1000")),
            wayland_display: Some("wayland-0".into()),
            x11_display: Some(":0".into()),
            runners_dir: PathBuf::from("/home/alex/.local/share/ultima/runners"),
            shared_dir: PathBuf::from("/home/alex/Documents/Windows apps"),
            video_devices: vec![PathBuf::from("/dev/video0")],
            hidraw_devices: vec![PathBuf::from("/dev/hidraw0")],
        }
    }

    #[test]
    fn bottle_isolation_disables_home_and_z_drive_and_assigns_cgroup_scope() {
        let pol = AppPermissionPolicy::default_hardened("bottle:photoshop", AppRuntimeKind::BottlesWine);
        let spec = generate_bottle_isolation_spec("Photo Editor", &pol);
        assert!(!spec.expose_home_dir);
        assert!(!spec.expose_z_root);
        assert!(spec.eagle_analyzer);
        assert_eq!(spec.systemd_scope_unit, "app-ultima-bottle-photo-editor.scope");
        let args = build_bottle_scoped_launch_args(&spec, "editor.exe");
        assert!(args.iter().any(|a| a == "--unit=app-ultima-bottle-photo-editor.scope"));
        assert!(args.iter().any(|a| a == "ultima-winbox"));
    }

    #[test]
    fn winbox_bwrap_unknown_installer_is_deny_by_default_and_offline() {
        let pol = AppPermissionPolicy::default_unknown_windows_installer("bottle:mystery-setup");
        let cmd = vec!["bottles-cli".into(), "run".into()];
        let (args, drives) = build_winbox_bwrap_args(
            "mystery-setup",
            &pol,
            &test_paths(),
            Some(Path::new("/home/alex/Downloads/setup.exe")),
            &cmd,
        );
        assert!(drives.is_empty());
        assert!(args.contains(&"--unshare-net".to_string()));
        assert!(args.contains(&"--unshare-pid".to_string()));
        assert!(args.contains(&"--unshare-ipc".to_string()));
        assert!(args.contains(&"--unshare-uts".to_string()));
        assert!(args.contains(&"--new-session".to_string()));
        assert!(args.contains(&"--die-with-parent".to_string()));
        assert!(args.contains(&"--cap-drop".to_string()));
        assert!(args.contains(&"DBUS_SESSION_BUS_ADDRESS".to_string()));
        assert!(args.contains(&"/home/alex/.local/share/ultima/winapps/mystery-setup/prefix".to_string()));
        assert!(args.windows(2).any(|w| w[0] == "/home/alex/Documents/Windows apps" && w[1] == "/home/alex/Documents"));
        assert!(args.contains(&"/mnt/ultima-installer/setup.exe".to_string()));
        // X11 withheld when prefer_wayland_driver = true
        assert!(!args.contains(&"/tmp/.X11-unix".to_string()));
        // Camera & USB withheld
        assert!(!args.contains(&"/dev/video0".to_string()));
        assert!(!args.contains(&"/dev/bus/usb".to_string()));
        assert!(!args.contains(&"/dev/hidraw0".to_string()));
        // Empty tmpfs over $HOME
        let home_tmpfs = args
            .windows(2)
            .any(|w| w[0] == "--tmpfs" && w[1] == "/home/alex");
        assert!(home_tmpfs);
        // Never exposes Z:
        assert!(!args.iter().any(|a| a.contains("/mnt/ultima-drives/Z")));
    }

    #[test]
    fn winbox_bwrap_enables_drives_camera_usb_and_x11_when_granted() {
        let mut pol = AppPermissionPolicy::default_hardened("bottle:cad", AppRuntimeKind::BottlesWine);
        pol.storage_preset = StoragePreset::MediaRo;
        pol.camera_policy = MicCamState::WhileOpen;
        pol.usb_devices_enabled = true;
        pol.prefer_wayland_driver = false;
        let (args, drives) = build_winbox_bwrap_args("cad", &pol, &test_paths(), None, &[]);
        assert_eq!(drives.len(), 2);
        assert_eq!(drives[0].letter, 'D');
        assert!(drives[0].readonly);
        assert_eq!(drives[0].mount_path, PathBuf::from("/mnt/ultima-drives/D"));
        assert_eq!(drives[1].letter, 'E');
        assert!(drives[1].readonly);
        assert!(!args.contains(&"--unshare-net".to_string()));
        assert!(args.contains(&"/dev/video0".to_string()));
        assert!(args.contains(&"/dev/input".to_string()));
        assert!(args.contains(&"/dev/bus/usb".to_string()));
        assert!(args.contains(&"/dev/hidraw0".to_string()));
        assert!(args.contains(&"/tmp/.X11-unix".to_string()));
    }

    #[test]
    fn umu_game_sandbox_uses_winbox_and_bwrap_with_games_dir_only() {
        let launcher = build_umu_game_sandbox_args("umu-1234", "/home/alex/Games/demo/game.exe", "~/Games");
        assert!(launcher.contains(&"--unit=app-ultima-umu-umu-1234.scope".to_string()));
        assert!(launcher.contains(&"ultima-winbox".to_string()));
        assert!(!launcher.iter().any(|a| a.contains("UmuRunner")));

        let bwrap = build_umu_bwrap_args("umu-1234", "/home/alex/Games/demo/game.exe", "~/Games", &test_paths());
        assert!(bwrap.contains(&"/home/alex/Games".to_string()));
        assert!(bwrap.contains(&"--new-session".to_string()));
        assert!(bwrap.contains(&"bottles-cli".to_string()));
        assert!(bwrap.contains(&"umu".to_string()));
        assert!(!bwrap.iter().any(|a| a.contains("UmuRunner") || a.contains(".ssh") || a.contains("Documents")));
    }

    #[test]
    fn renders_sanitized_winapp_desktop_entry() {
        let entry = render_winapp_desktop_entry("CAD Tool", "FreeCAD\nEvil=1", "freecad");
        assert!(entry.contains("Name=FreeCADEvil=1\n"));
        assert!(entry.contains("Exec=ultima-winbox run cad-tool\n"));
        assert!(entry.contains("X-Ultima-AppId=bottle:cad-tool\n"));
        assert!(entry.contains("X-Ultima-Runtime=Windows\n"));
    }
}
