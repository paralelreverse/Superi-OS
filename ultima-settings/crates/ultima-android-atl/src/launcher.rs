//! Runtime probing and deny-by-default `bubblewrap` + `systemd-run` launcher
//! for container-free Android Translation Layer (`ATL`) execution.

use crate::axml::validate_package_id;
use crate::permissions::AtlAppPolicy;
use crate::AtlError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlRuntimeProbe {
    pub atl_binary: Option<PathBuf>,
    pub bwrap_binary: Option<PathBuf>,
    pub lib_atl_present: bool,
    pub lib_bionic_present: bool,
    pub container_free: bool,
    pub ready: bool,
    pub guidance: String,
}

fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn probe_atl_runtime() -> AtlRuntimeProbe {
    let atl_binary = find_in_path("android-translation-layer")
        .or_else(|| find_in_path("atl"));
    let bwrap_binary = find_in_path("bwrap");
    let lib_atl_present = Path::new("/usr/lib64/libtranslation_layer_main.so").exists()
        || Path::new("/usr/lib/libtranslation_layer_main.so").exists()
        || Path::new("/usr/local/lib64/libtranslation_layer_main.so").exists();
    let lib_bionic_present = Path::new("/usr/lib64/bionic_translation").exists()
        || Path::new("/usr/lib/bionic_translation").exists();
    let ready = atl_binary.is_some() && bwrap_binary.is_some();
    let guidance = if ready {
        "Container-free Android Translation Layer runtime detected and ready.".into()
    } else {
        "Install `android-translation-layer` and `bubblewrap` in the OS image to run APKs directly without Waydroid/LXC containers.".into()
    };

    AtlRuntimeProbe {
        atl_binary,
        bwrap_binary,
        lib_atl_present,
        lib_bionic_present,
        container_free: true,
        ready,
        guidance,
    }
}

fn sanitize_scope_segment(pkg: &str) -> String {
    pkg.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Builds a strictly sandboxed `systemd-run --user --scope -- bwrap ... android-translation-layer <apk>`
/// command. Host `~/` and `~/.ssh` are never bind-mounted.
pub fn build_sandboxed_atl_command(
    apk_path: &Path,
    data_dir: &Path,
    policy: &AtlAppPolicy,
    runtime: &AtlRuntimeProbe,
    env_wayland: Option<&str>,
    env_xdg_runtime: Option<&str>,
) -> Result<Vec<String>, AtlError> {
    validate_package_id(&policy.package_id)?;
    let atl_bin = runtime.atl_binary.as_ref().ok_or_else(|| {
        AtlError::RuntimeUnavailable("android-translation-layer binary missing".into())
    })?;
    let bwrap_bin = runtime
        .bwrap_binary
        .as_ref()
        .ok_or_else(|| AtlError::RuntimeUnavailable("bwrap binary missing".into()))?;

    let scope_name = format!(
        "app-ultima-atl-{}-{}.scope",
        sanitize_scope_segment(&policy.package_id),
        std::process::id()
    );

    let mut cmd = vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        format!("--unit={scope_name}"),
        "--".into(),
        bwrap_bin.display().to_string(),
        "--ro-bind".into(),
        "/usr".into(),
        "/usr".into(),
        "--ro-bind".into(),
        "/lib".into(),
        "/lib".into(),
        "--ro-bind-try".into(),
        "/lib64".into(),
        "/lib64".into(),
        "--ro-bind".into(),
        "/etc".into(),
        "/etc".into(),
        "--proc".into(),
        "/proc".into(),
        "--dev".into(),
        "/dev".into(),
        "--tmpfs".into(),
        "/tmp".into(),
        "--tmpfs".into(),
        "/home".into(),
        "--bind".into(),
        data_dir.display().to_string(),
        "/home/android".into(),
        "--setenv".into(),
        "HOME".into(),
        "/home/android".into(),
        "--setenv".into(),
        "ANDROID_APP_DATA_DIR".into(),
        "/home/android".into(),
        "--ro-bind".into(),
        apk_path.display().to_string(),
        "/app/app.apk".into(),
        "--unshare-pid".into(),
        "--new-session".into(),
        "--die-with-parent".into(),
    ];

    if !policy.allow_network {
        cmd.push("--unshare-net".into());
    }

    if policy.gpu_accel {
        cmd.push("--dev-bind-try".into());
        cmd.push("/dev/dri".into());
        cmd.push("/dev/dri".into());
    }

    // Bind only the active Wayland compositor socket if available.
    if let (Some(xdg), Some(wl)) = (env_xdg_runtime, env_wayland) {
        let socket_path = Path::new(xdg).join(wl);
        cmd.push("--ro-bind-try".into());
        cmd.push(socket_path.display().to_string());
        cmd.push(format!("/run/user/android/{wl}"));
        cmd.push("--setenv".into());
        cmd.push("XDG_RUNTIME_DIR".into());
        cmd.push("/run/user/android".into());
        cmd.push("--setenv".into());
        cmd.push("WAYLAND_DISPLAY".into());
        cmd.push(wl.to_string());
    }

    // Explicit opt-in storage scopes only; never exposes host ~/ or ~/.ssh.
    let host_home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    match policy.storage_scope.as_str() {
        "music" => {
            cmd.push("--ro-bind-try".into());
            cmd.push(format!("{host_home}/Music"));
            cmd.push("/home/android/Music".into());
        }
        "media" => {
            cmd.push("--ro-bind-try".into());
            cmd.push(format!("{host_home}/Pictures"));
            cmd.push("/home/android/Pictures".into());
            cmd.push("--ro-bind-try".into());
            cmd.push(format!("{host_home}/Videos"));
            cmd.push("/home/android/Videos".into());
        }
        _ => {}
    }

    cmd.push(atl_bin.display().to_string());
    cmd.push("/app/app.apk".into());
    Ok(cmd)
}
