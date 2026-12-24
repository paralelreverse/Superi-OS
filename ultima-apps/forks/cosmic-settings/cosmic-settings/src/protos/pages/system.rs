use super::desktop::ask_service;
use crate::protos::tools::*;
use crate::protos::{Control, Group, Item, Value, group, item};
use serde_json::Value as Json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

// ----------------------------------------------------------------------------- storage

/// Sizes that were already counted. Counting takes long on a hard disk, so it runs once for each time
/// the page is opened and the rows fill in one after the other.
static SIZES: Mutex<Option<HashMap<&'static str, u64>>> = Mutex::new(None);
static COUNTING: AtomicBool = AtomicBool::new(false);

fn places() -> Vec<(&'static str, &'static str, &'static str, PathBuf)> {
    let dir = |d: Option<PathBuf>, name: &str| d.unwrap_or_else(|| home().join(name));
    vec![
        ("apps", "Apps", "view-app-grid-symbolic", PathBuf::from("/var/lib/flatpak")),
        ("app-data", "Data of apps", "folder-symbolic", home().join(".var/app")),
        ("windows", "Windows apps", "folder-symbolic", home().join(".local/share/bottles")),
        ("downloads", "Downloads", "folder-download-symbolic", dir(dirs::download_dir(), "Downloads")),
        ("documents", "Documents", "folder-documents-symbolic", dir(dirs::document_dir(), "Documents")),
        ("pictures", "Pictures", "folder-pictures-symbolic", dir(dirs::picture_dir(), "Pictures")),
        ("music", "Music", "folder-music-symbolic", dir(dirs::audio_dir(), "Music")),
        ("videos", "Videos", "folder-videos-symbolic", dir(dirs::video_dir(), "Videos")),
        ("trash", "Trash", "user-trash-symbolic", home().join(".local/share/Trash")),
    ]
}

fn count_in_background() {
    if COUNTING.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async {
        for (id, _, _, path) in places() {
            let path = path.to_string_lossy().to_string();
            let t = out_within("du", &["-sxB1", &path], Duration::from_secs(300)).await.unwrap_or_default();
            let bytes = t.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
            if let Ok(mut s) = SIZES.lock() {
                s.get_or_insert_default().insert(id, bytes);
            }
        }
        // Counted again when the page is opened later than this.
        tokio::time::sleep(Duration::from_secs(60)).await;
        COUNTING.store(false, Ordering::SeqCst);
    });
}

/// "size used avail target" lines of real disks.
fn disks(df: &str) -> Vec<(String, u64, u64)> {
    let mut found: Vec<(String, u64, u64)> = Vec::new();
    for l in df.lines().skip(1) {
        let w: Vec<&str> = l.split_whitespace().collect();
        let (Some(source), Some(size), Some(free)) = (w.first(), w.get(1).and_then(|n| n.parse().ok()), w.get(2).and_then(|n| n.parse().ok())) else {
            continue;
        };
        let target = w[3..].join(" ");
        if !source.starts_with("/dev/") || target.starts_with("/boot") || (target.starts_with("/run/") && !target.starts_with("/run/media/")) || found.iter().any(|(_, s, f)| (*s, *f) == (size, free)) {
            continue;
        }
        let name = match target.as_str() {
            "/" | "/sysroot" | "/var" | "/etc" | "/usr" => "This PC".to_string(),
            t => t.rsplit('/').next().unwrap_or(t).to_string(),
        };
        found.push((name, size, free));
    }
    found
}

pub async fn storage(_: String) -> Vec<Group> {
    count_in_background();
    let df = out("df", &["-B1", "--output=source,size,avail,target"]).await.unwrap_or_default();
    let mut groups = vec![group(
        "",
        disks(&df)
            .into_iter()
            .map(|(name, all, free)| {
                let part = 1.0 - free as f32 / all.max(1) as f32;
                item("", name, "", Control::Progress { part, text: format!("{} free of {}", size(free), size(all)) }).icon("drive-harddisk-system-symbolic")
            })
            .collect(),
    )];
    let known = SIZES.lock().ok().and_then(|s| s.clone()).unwrap_or_default();
    let rows: Vec<Item> = places()
        .into_iter()
        .filter(|(id, _, _, path)| known.get(id).map_or(path.exists(), |b| *b > 1_000_000))
        .map(|(id, name, icon, _)| {
            let value = known.get(id).map_or("Counting…".to_string(), |b| size(*b));
            item("", name, "", Control::Info(value)).icon(icon)
        })
        .collect();
    groups.push(group("What takes up space", rows));
    groups.push(group("Make space", vec![
        item("trash", "Empty the trash", "", Control::Danger { button: "Empty".into(), question: "Delete everything in the trash? This cannot be undone.".into() }),
        item("unused", "Leftovers of apps", "Shared parts that no app uses any more", Control::Button("Remove".into())),
    ]));
    groups
}

pub async fn storage_act(_: String, id: String, _: Value) -> Result<String, String> {
    let done = if id == "trash" {
        run("gio", &["trash", "--empty"]).await.map(|_| "The trash is empty.".to_string())
    } else {
        run("flatpak", &["uninstall", "--unused", "--noninteractive"]).await.map(|_| "Done.".to_string())
    };
    COUNTING.store(false, Ordering::SeqCst);
    done
}

// ------------------------------------------------------------------- versions of ProtOS

struct Versions {
    now: String,
    waiting: Option<String>,
    earlier: Option<String>,
}

fn versions(json: &str) -> Option<Versions> {
    let v: Json = serde_json::from_str(json).ok()?;
    let all = v["deployments"].as_array()?;
    let name = |d: &Json| {
        let version = d["version"].as_str().unwrap_or("").to_string();
        let time = d["timestamp"].as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0));
        match time {
            Some(t) => format!("{} of {}", if version.is_empty() { "Version".into() } else { version }, t.format("%-d %B %Y")),
            None => version,
        }
    };
    let at = all.iter().position(|d| d["booted"] == true)?;
    Some(Versions {
        now: name(&all[at]),
        waiting: all.iter().find(|d| d["staged"] == true).map(name),
        earlier: all[at + 1..].first().map(name),
    })
}

async fn read_versions() -> Option<Versions> {
    versions(&out("rpm-ostree", &["status", "--json"]).await?)
}

pub async fn update(_: String) -> Vec<Group> {
    let v = read_versions().await;
    let mut items = vec![item("", "This version", "", Control::Info(v.as_ref().map_or("Live USB".into(), |v| v.now.clone())))];
    if let Some(new) = v.as_ref().and_then(|v| v.waiting.clone()) {
        items.push(item("restart", "Ready to use", format!("{new}. Restart to switch to it."), Control::Danger { button: "Restart".into(), question: "Restart the PC now?".into() }));
    } else if v.is_some() {
        items.push(item("check", "New version", "Loads in the background. The old version stays, in case something goes wrong.", Control::Button("Look and install".into())));
    }
    items.push(item("store", "Updates of apps", "", Control::Button("Open the Store".into())));
    vec![group("", items)]
}

pub async fn update_act(_: String, id: String, _: Value) -> Result<String, String> {
    match id.as_str() {
        "restart" => run("systemctl", &["reboot"]).await,
        "store" => {
            start("cosmic-store", &["updates"]);
            Ok(String::new())
        }
        _ => {
            let before = read_versions().await.is_some_and(|v| v.waiting.is_some());
            helper(&["update"]).await.map_err(|e| {
                if e.starts_with("Nothing was changed") { e } else { "No update could be loaded. Either there is none yet, or the internet connection is missing.".into() }
            })?;
            let after = read_versions().await.is_some_and(|v| v.waiting.is_some());
            Ok(if after && !before { "A new version is ready. Restart to use it.".into() } else { "You have the newest version.".into() })
        }
    }
}

pub async fn earlier(_: String) -> Vec<Group> {
    let Some(v) = read_versions().await else {
        return vec![group("", vec![note("Not possible here", "This works on an installed ProtOS, not on the live USB.")])];
    };
    match v.earlier {
        Some(old) => vec![group("", vec![item("back", "Earlier version", format!("{old}. Your files and apps stay as they are."), Control::Danger {
            button: "Go back".into(),
            question: "Use the earlier version from the next start on?".into(),
        })])],
        None => vec![group("", vec![note("No earlier version", "After the first update, the version before it is kept here.")])],
    }
}

pub async fn earlier_act(_: String, _: String, _: Value) -> Result<String, String> {
    helper(&["rollback"]).await.map(|_| "Restart the PC to use the earlier version.".into())
}

// ------------------------------------------------------------------------ backup, reset

pub async fn backup(_: String) -> Vec<Group> {
    vec![group("", vec![
        item("open", "Backup & Recovery", "Copies to another disk or to the network, and getting files back", Control::Button("Open".into())),
        item("phone", "Phone", "Backed up by Proto-link", Control::Go("phone")),
    ])]
}

pub async fn backup_act(_: String, _: String, _: Value) -> Result<String, String> {
    start("ultima-backup", &[]);
    Ok(String::new())
}

pub async fn reset(_: String) -> Vec<Group> {
    vec![group("", vec![
        item("look", "Look, panel and shortcuts", "Your files and apps stay. You are logged out.", Control::Danger {
            button: "Reset".into(),
            question: "Put the look, the panel and the shortcuts back to the standard, and log out?".into(),
        }),
        note("The whole PC", "To start from zero, install ProtOS again from the USB stick. Make a backup first."),
    ])]
}

pub async fn reset_act(_: String, _: String, _: Value) -> Result<String, String> {
    let config = dirs::config_dir().ok_or("Your settings were not found.")?;
    let kept = config.join("cosmic-before-reset");
    // The settings are moved aside, not deleted.
    let _ = std::fs::remove_dir_all(&kept);
    std::fs::rename(config.join("cosmic"), &kept).map_err(|_| "There is nothing to reset.".to_string())?;
    run("loginctl", &["terminate-session", &std::env::var("XDG_SESSION_ID").unwrap_or_default()]).await
}

// ------------------------------------------------------------------- Windows on this PC

const WINDOWS: (&str, &str) = ("org.ultima.SettingsExtension.Phase6", "/org/ultima/SettingsExtension/WindowsDualBoot");

pub async fn windows(_: String) -> Vec<Group> {
    vec![group("", vec![
        item("restart", "Restart into Windows", "Once. After that the PC starts ProtOS again.", Control::Danger { button: "Restart".into(), question: "Restart into Windows now?".into() }),
        item("files", "Files from Windows", "Opens the Windows disk in Files. ProtOS only reads it and never changes it.", Control::Button("Show".into())),
    ])]
}

pub async fn windows_act(_: String, id: String, _: Value) -> Result<String, String> {
    if id == "files" {
        let said = ask_service(WINDOWS.0, WINDOWS.1, "TriggerAction", Some("mount_win_ro")).await?;
        let Some((_, place)) = said.split_once(" at ") else {
            return Err("The Windows disk could not be opened. If it is locked with BitLocker, or Windows was only paused, start Windows and shut it down fully first.".into());
        };
        start("cosmic-files", &[place.trim().trim_end_matches('.')]);
        return Ok(String::new());
    }
    let list = run("efibootmgr", &[]).await?;
    let entry = windows_entry(&list).ok_or("Windows was not found in the start list of this PC.")?;
    helper(&["windows-next", &entry]).await?;
    run("systemctl", &["reboot"]).await
}

/// "Boot0003* Windows Boot Manager ..." -> "0003"
fn windows_entry(list: &str) -> Option<String> {
    let l = list.lines().find(|l| l.contains("Windows Boot Manager"))?;
    let n = l.strip_prefix("Boot")?.get(..4)?;
    n.chars().all(|c| c.is_ascii_hexdigit()).then(|| n.to_string())
}

// ------------------------------------------------------------------------- remote help

const HELP: (&str, &str) = ("org.ultima.SettingsExtension.TierA", "/org/ultima/SettingsExtension/RemoteHelp");

pub async fn remote_help(_: String) -> Vec<Group> {
    let running = out("pgrep", &["-x", "wayvnc"]).await.is_some_and(|p| !p.trim().is_empty());
    vec![group("", vec![
        if running {
            item("stop", "Somebody can see and control this PC", "It ends by itself after 15 minutes", Control::Button("Stop".into()))
        } else {
            item("start", "Let somebody help you", "Shows an address and a password that work for 15 minutes. Only tell them to somebody you trust.", Control::Button("Start".into()))
        },
        note("Only in your own network", "The other person needs the program TigerVNC (1.13 or newer) or RealVNC Viewer. ProtOS never opens this to the whole internet."),
    ])]
}

pub async fn remote_help_act(_: String, id: String, _: Value) -> Result<String, String> {
    if id == "start" && out("firewall-cmd", &["--get-default-zone"]).await.is_some() {
        // The firewall lets the helper in, and closes the door again by itself.
        run("firewall-cmd", &["--add-service=vnc-server", "--timeout=15m"]).await?;
    }
    ask_service(HELP.0, HELP.1, "TriggerAction", Some(if id == "start" { "remote_help_start" } else { "remote_help_revoke" })).await
}

// ------------------------------------------------------------------------------- cloud

const CLOUDS: [(&str, &str, &str); 3] = [("google-drive", "Google Drive", "drive"), ("onedrive", "OneDrive", "onedrive"), ("dropbox", "Dropbox", "dropbox")];

pub async fn cloud(_: String) -> Vec<Group> {
    let there = out("rclone", &["listremotes"]).await.unwrap_or_default();
    let mut items = Vec::new();
    for (id, name, _) in CLOUDS {
        if there.lines().any(|l| l.trim_end_matches(':') == id) {
            let shown = out("systemctl", &["--user", "is-enabled", &format!("ultima-cloud@{id}.service")]).await.is_some();
            items.push(item(format!("show {id}"), name, format!("As the folder Cloud/{id} in Files. Files are loaded when you open them."), Control::Toggle(shown)));
            items.push(item(format!("forget {id}"), format!("Disconnect {name}"), "The files stay in the cloud", Control::Danger { button: "Disconnect".into(), question: format!("Disconnect {name} from this PC?") }));
        } else {
            items.push(item(format!("connect {id}"), name, "", Control::Button("Connect".into())));
        }
    }
    vec![group("", items), group("", vec![note("Connecting", "The browser opens and asks you to log in and allow it. ProtOS never sees your password.")])]
}

pub async fn cloud_act(_: String, id: String, value: Value) -> Result<String, String> {
    let (what, id) = id.split_once(' ').unwrap_or(("", ""));
    let (_, name, kind) = CLOUDS.into_iter().find(|c| c.0 == id).ok_or("Unknown storage.")?;
    let unit = format!("ultima-cloud@{id}.service");
    match what {
        "connect" => {
            let args = ["config", "create", id, kind];
            match tokio::time::timeout(Duration::from_secs(300), run("rclone", &args)).await {
                Ok(Ok(_)) => {}
                _ => {
                    let _ = run("rclone", &["config", "delete", id]).await;
                    return Err(format!("{name} was not connected."));
                }
            }
            run("systemctl", &["--user", "enable", "--now", &unit]).await?;
            Ok(format!("{name} is connected. Look in Files, in the folder Cloud."))
        }
        "show" => run("systemctl", &["--user", if on(&value) { "enable" } else { "disable" }, "--now", &unit]).await.map(|_| String::new()),
        _ => {
            let _ = run("systemctl", &["--user", "disable", "--now", &unit]).await;
            run("rclone", &["config", "delete", id]).await.map(|_| format!("{name} was disconnected."))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_is_listed_once() {
        let df = "Filesystem 1B-blocks Avail Mounted on\n/dev/sda3 250000000000 200000000000 /sysroot\n/dev/sda3 250000000000 200000000000 /var\ntmpfs 2000 2000 /tmp\n/dev/sda1 1000 500 /boot\n/dev/sdb1 64000000000 10000000000 /run/media/ana/My Stick\n";
        assert_eq!(disks(df), [("This PC".to_string(), 250_000_000_000, 200_000_000_000), ("My Stick".to_string(), 64_000_000_000, 10_000_000_000)]);
    }

    #[test]
    fn versions_and_windows() {
        let v = versions(r#"{"deployments":[{"booted":false,"staged":true,"version":"0.2","timestamp":1800000000},{"booted":true,"staged":false,"version":"0.1","timestamp":1790000000},{"booted":false,"staged":false,"version":"0.0"}]}"#).unwrap();
        assert!(v.now.starts_with("0.1 of "));
        assert!(v.waiting.unwrap().starts_with("0.2"));
        assert_eq!(v.earlier.unwrap(), "0.0");
        let list = "BootCurrent: 0001\nBoot0001* ProtOS\tHD(1)\nBoot000A* Windows Boot Manager\tHD(1)\n";
        assert_eq!(windows_entry(list).as_deref(), Some("000A"));
        assert_eq!(windows_entry("Boot0001* ProtOS"), None);
    }

    #[test]
    fn sizes_in_words() {
        assert_eq!(size(1_302_659_680), "1.3 GB");
        assert_eq!(size(563_036_064), "563 MB");
        assert_eq!(size(250_000_000_000), "250 GB");
    }
}
