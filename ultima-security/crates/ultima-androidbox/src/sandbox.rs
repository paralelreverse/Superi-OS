//! The box around an app: it sees the system's programs, its own folder, the screen, and nothing else
//! that was not allowed.

use std::path::{Path, PathBuf};
use ultima_security_core::policy::{AppPermissionPolicy, StoragePreset};

/// Where things lie inside. The app does not learn the name of the person from them.
pub const DATA: &str = "/app";
pub const FILES: &str = "/files";
const RUNTIME: &str = "/run/user/1000";
pub const SYSTEM: &str = "/usr/lib/ultima-android";

/// Folders of the person that an app may be shown: (name inside, folder, only for reading)
pub type Shares = Vec<(String, PathBuf, bool)>;

/// What "Files" in Settings means for a phone app.
pub fn shares(preset: &StoragePreset, home: &Path, folder: impl Fn(&str) -> Option<PathBuf>) -> Shares {
    let named = |names: &[&str], ro: bool| -> Shares {
        names.iter().filter_map(|n| folder(n).filter(|f| f != home && f.is_dir()).map(|f| ((*n).to_string(), f, ro))).collect()
    };
    match preset {
        StoragePreset::NoFiles => Vec::new(),
        StoragePreset::MusicRo => named(&["Music"], true),
        StoragePreset::MusicRw => named(&["Music"], false),
        StoragePreset::MediaRo => named(&["Music", "Pictures", "Videos"], true),
        StoragePreset::FullHome => named(&["Documents", "Downloads", "Music", "Pictures", "Videos"], false),
        StoragePreset::CustomFolder(f) => {
            let f = f.strip_prefix("~/").map_or_else(|| PathBuf::from(f), |rest| home.join(rest));
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned());
            match name {
                Some(name) if f.is_dir() && f != home && f.is_absolute() => vec![(name, f, false)],
                _ => Vec::new(),
            }
        }
    }
}

pub struct Host {
    pub runtime_dir: Option<PathBuf>,
    pub wayland: Option<String>,
    pub zone: Option<PathBuf>,
}

impl Host {
    pub fn from_env() -> Self {
        Self {
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()),
            wayland: std::env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty()),
            zone: std::fs::read_link("/etc/localtime").ok(),
        }
    }
}

/// The arguments for `bwrap`. `screen`: with a window; without one an APK is only looked into.
pub fn bwrap(data: &Path, policy: &AppPermissionPolicy, shares: &Shares, host: &Host, screen: bool, more_env: &[(String, String)], inner: &[String]) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut add = |all: &[&str]| a.extend(all.iter().map(|s| (*s).to_string()));
    add(&["--unshare-user", "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-cgroup-try", "--hostname", "android", "--new-session", "--die-with-parent", "--cap-drop", "ALL", "--clearenv"]);
    let online = screen && policy.network_enabled && !policy.network_never;
    if !online {
        add(&["--unshare-net"]);
    }
    add(&["--ro-bind", "/usr", "/usr", "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64", "--symlink", "usr/bin", "/bin", "--symlink", "usr/sbin", "/sbin"]);
    add(&["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/run", "--dir", "/tmp/home"]);
    for f in ["ld.so.cache", "alternatives", "fonts"] {
        let f = format!("/etc/{f}");
        add(&["--ro-bind-try", &f, &f]);
    }
    if let Some(zone) = &host.zone {
        add(&["--symlink", &zone.to_string_lossy(), "/etc/localtime"]);
    }
    if online {
        for f in ["resolv.conf", "hosts", "nsswitch.conf", "host.conf", "gai.conf", "ssl", "pki", "crypto-policies"] {
            let f = format!("/etc/{f}");
            add(&["--ro-bind-try", &f, &f]);
        }
        add(&["--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve"]);
    }
    add(&["--bind", &data.to_string_lossy(), DATA, "--dir", FILES]);
    for (name, folder, ro) in shares {
        add(&[if *ro { "--ro-bind-try" } else { "--bind-try" }, &folder.to_string_lossy(), &format!("{FILES}/{name}")]);
    }
    add(&["--setenv", "HOME", "/tmp/home", "--setenv", "PATH", "/usr/bin", "--setenv", "XDG_RUNTIME_DIR", RUNTIME, "--dir", RUNTIME, "--chdir", "/"]);
    if screen {
        if let (Some(dir), Some(name)) = (&host.runtime_dir, &host.wayland) {
            let from = dir.join(name);
            add(&["--ro-bind-try", &from.to_string_lossy(), &format!("{RUNTIME}/wayland-0"), "--setenv", "WAYLAND_DISPLAY", "wayland-0"]);
        }
    }
    for (k, v) in more_env {
        add(&["--setenv", k, v]);
    }
    add(&["--"]);
    a.extend(inner.iter().cloned());
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultima_security_core::policy::AppRuntimeKind;

    fn pair(args: &[String], a: &str, b: &str) -> bool {
        args.windows(2).any(|w| w[0] == a && w[1] == b)
    }

    #[test]
    fn the_box_shows_only_what_is_allowed() {
        let host = Host { runtime_dir: Some("/run/user/1001".into()), wayland: Some("wayland-1".into()), zone: Some("../usr/share/zoneinfo/Europe/Ljubljana".into()) };
        let mut p = AppPermissionPolicy::default_hardened("android:a.b", AppRuntimeKind::Android);
        p.network_enabled = false;
        let inner = ["x".to_string()];
        let a = bwrap(Path::new("/home/alex/.local/share/ultima/android/a.b/data"), &p, &Vec::new(), &host, true, &[], &inner);
        let all = a.join(" ");
        assert!(a.contains(&"--unshare-net".to_string()) && a.contains(&"--clearenv".to_string()) && pair(&a, "--cap-drop", "ALL"));
        assert!(!all.contains("pulse") && !all.contains("pipewire") && !all.contains("bus") && !all.contains("resolv") && !all.contains("/dev/dri"));
        assert_eq!(all.matches("/home/alex").count(), 1, "{all}");
        assert!(all.contains("--ro-bind-try /run/user/1001/wayland-1 /run/user/1000/wayland-0"));
        assert!(all.ends_with("-- x"));

        p.network_enabled = true;
        assert!(!bwrap(Path::new("/d"), &p, &Vec::new(), &host, true, &[], &inner).contains(&"--unshare-net".to_string()));
        // Looking into a file from somewhere needs no internet and no screen.
        let look = bwrap(Path::new("/d"), &p, &Vec::new(), &host, false, &[], &inner).join(" ");
        assert!(look.contains("--unshare-net") && !look.contains("wayland"));
        let shown = vec![("Music".to_string(), PathBuf::from("/home/alex/Musik"), true)];
        assert!(bwrap(Path::new("/d"), &p, &shown, &host, true, &[], &inner).join(" ").contains("--ro-bind-try /home/alex/Musik /files/Music"));
    }

    #[test]
    fn folders_for_each_choice() {
        let home = std::env::temp_dir().join(format!("ultima_androidbox_{}", std::process::id()));
        for f in ["Musik", "Bilder", "Projects"] {
            std::fs::create_dir_all(home.join(f)).unwrap();
        }
        let folder = |n: &str| match n {
            "Music" => Some(home.join("Musik")),
            "Pictures" => Some(home.join("Bilder")),
            "Videos" => Some(home.join("not there")),
            // A folder that is not set up points to the whole home folder.
            _ => Some(home.clone()),
        };
        assert!(shares(&StoragePreset::NoFiles, &home, folder).is_empty());
        assert_eq!(shares(&StoragePreset::MusicRo, &home, folder), vec![("Music".to_string(), home.join("Musik"), true)]);
        assert_eq!(shares(&StoragePreset::FullHome, &home, folder).len(), 2);
        assert_eq!(shares(&StoragePreset::CustomFolder("~/Projects".into()), &home, folder)[0].1, home.join("Projects"));
        assert!(shares(&StoragePreset::CustomFolder("~/".into()), &home, folder).is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }
}
