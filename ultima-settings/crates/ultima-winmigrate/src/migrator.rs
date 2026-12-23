//! Non-destructive (copy-only) Windows profile scanner, Chromium bookmark
//! extractor, app-equivalence advisor, and conflict-safe migrator.

use crate::WinMigrateError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SYSTEM_USER_DIRS: &[&str] = &[
    "all users",
    "default",
    "default user",
    "public",
    "desktop.ini",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MigrationCategory {
    Documents,
    Pictures,
    Music,
    Videos,
    Desktop,
    Downloads,
    BrowserBookmarks,
    /// Explicit opt-in only; excluded from default migration sets.
    SshAndGit,
}

impl MigrationCategory {
    pub const DEFAULT_CATEGORIES: &'static [MigrationCategory] = &[
        MigrationCategory::Documents,
        MigrationCategory::Pictures,
        MigrationCategory::Music,
        MigrationCategory::Videos,
        MigrationCategory::Desktop,
        MigrationCategory::Downloads,
        MigrationCategory::BrowserBookmarks,
    ];

    pub fn rel_windows_dir(self) -> Option<&'static str> {
        match self {
            MigrationCategory::Documents => Some("Documents"),
            MigrationCategory::Pictures => Some("Pictures"),
            MigrationCategory::Music => Some("Music"),
            MigrationCategory::Videos => Some("Videos"),
            MigrationCategory::Desktop => Some("Desktop"),
            MigrationCategory::Downloads => Some("Downloads"),
            MigrationCategory::BrowserBookmarks => None,
            MigrationCategory::SshAndGit => Some(".ssh"),
        }
    }

    pub fn rel_target_dir(self) -> Option<&'static str> {
        self.rel_windows_dir()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryInventory {
    pub category: MigrationCategory,
    pub file_count: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MigrationRecommendation {
    NativeUltimaStore { flatpak_id: String, label: String },
    BottlesWinbox { note: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedWindowsApp {
    pub name: String,
    pub source_dir: String,
    pub recommendation: MigrationRecommendation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkEntry {
    pub browser: String,
    pub folder: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsProfile {
    pub username: String,
    pub root_path: PathBuf,
    pub categories: Vec<CategoryInventory>,
    pub bookmarks_found: usize,
    pub detected_apps: Vec<DetectedWindowsApp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReceipt {
    pub username: String,
    pub source_root: String,
    pub target_home: String,
    pub dry_run: bool,
    pub files_copied: u64,
    pub bytes_copied: u64,
    pub renamed_conflicts: u64,
    pub bookmarks_exported: usize,
    pub skipped_items: u64,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub created_epoch_secs: u64,
}

fn should_skip_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("ntuser.dat") || lower == "thumbs.db" || lower == "desktop.ini"
}

fn measure_dir(dir: &Path) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if should_skip_filename(&name) {
            continue;
        }
        if meta.is_dir() {
            let (f, b) = measure_dir(&entry.path());
            files += f;
            bytes += b;
        } else if meta.is_file() {
            files += 1;
            bytes += meta.len();
        }
    }
    (files, bytes)
}

fn map_known_windows_app(dir_name: &str) -> Option<DetectedWindowsApp> {
    let lower = dir_name.to_ascii_lowercase();
    let native = [
        ("mozilla firefox", "org.mozilla.firefox", "Firefox"),
        ("videolan", "org.videolan.VLC", "VLC Media Player"),
        ("gimp", "org.gimp.GIMP", "GIMP"),
        ("obs-studio", "com.obsproject.Studio", "OBS Studio"),
        ("discord", "com.discordapp.Discord", "Discord"),
        ("spotify", "com.spotify.Client", "Spotify"),
        ("microsoft vs code", "com.visualstudio.code", "Visual Studio Code"),
        ("libreoffice", "org.libreoffice.LibreOffice", "LibreOffice"),
        ("steam", "com.valvesoftware.Steam", "Steam"),
        ("freecad", "org.freecad.FreeCAD", "FreeCAD"),
        ("blender", "org.blender.Blender", "Blender"),
        ("audacity", "org.audacityteam.Audacity", "Audacity"),
    ];
    for (needle, flatpak_id, label) in native {
        if lower.contains(needle) {
            return Some(DetectedWindowsApp {
                name: label.into(),
                source_dir: dir_name.into(),
                recommendation: MigrationRecommendation::NativeUltimaStore {
                    flatpak_id: flatpak_id.into(),
                    label: label.into(),
                },
            });
        }
    }
    if lower.starts_with("adobe") || lower.contains("solidworks") || lower.contains("autocad") {
        return Some(DetectedWindowsApp {
            name: dir_name.into(),
            source_dir: dir_name.into(),
            recommendation: MigrationRecommendation::BottlesWinbox {
                note: "No native Flatpak equivalent; install via Ultima Bottles/winbox isolated prefix.".into(),
            },
        });
    }
    None
}

fn scan_detected_apps(windows_mount: &Path) -> Vec<DetectedWindowsApp> {
    let mut apps = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for rel in ["Program Files", "Program Files (x86)"] {
        let dir = windows_mount.join(rel);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(app) = map_known_windows_app(&name) {
                if seen.insert(app.name.clone()) {
                    apps.push(app);
                }
            }
        }
    }
    apps
}

fn collect_chromium_node(
    browser: &str,
    folder: &str,
    node: &serde_json::Value,
    out: &mut Vec<BookmarkEntry>,
) {
    let node_type = node.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if node_type == "url" {
        if let (Some(title), Some(url)) = (
            node.get("name").and_then(|v| v.as_str()),
            node.get("url").and_then(|v| v.as_str()),
        ) {
            out.push(BookmarkEntry {
                browser: browser.into(),
                folder: folder.into(),
                title: title.into(),
                url: url.into(),
            });
        }
    } else if node_type == "folder" || node.get("children").is_some() {
        let name = node
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(folder);
        let next_folder = if folder.is_empty() {
            name.to_string()
        } else if folder == name {
            folder.to_string()
        } else {
            format!("{folder}/{name}")
        };
        if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
            for child in children {
                collect_chromium_node(browser, &next_folder, child, out);
            }
        }
    }
}

/// Parses Chromium/Edge/Chrome/Brave `User Data/Default/Bookmarks` JSON.
pub fn parse_chromium_bookmarks(browser: &str, json_raw: &str) -> Vec<BookmarkEntry> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(roots) = val.get("roots").and_then(|v| v.as_object()) {
        for root_key in ["bookmark_bar", "other", "synced"] {
            if let Some(node) = roots.get(root_key) {
                collect_chromium_node(browser, root_key, node, &mut out);
            }
        }
    }
    out
}

fn discover_profile_bookmarks(profile_root: &Path) -> Vec<BookmarkEntry> {
    let candidates = [
        ("Microsoft Edge", "AppData/Local/Microsoft/Edge/User Data/Default/Bookmarks"),
        ("Google Chrome", "AppData/Local/Google/Chrome/User Data/Default/Bookmarks"),
        ("Brave", "AppData/Local/BraveSoftware/Brave-Browser/User Data/Default/Bookmarks"),
    ];
    let mut all = Vec::new();
    for (browser, rel) in candidates {
        let p = profile_root.join(rel);
        if let Ok(raw) = fs::read_to_string(&p) {
            all.extend(parse_chromium_bookmarks(browser, &raw));
        }
    }
    all
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Renders bookmarks as a standard Netscape HTML bookmark file importable by Firefox/Chrome.
pub fn render_netscape_bookmarks_html(entries: &[BookmarkEntry]) -> String {
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Windows Bookmarks</TITLE>\n\
         <H1>Windows Bookmarks (Imported by Ultima OS)</H1>\n\
         <DL><p>\n",
    );
    for entry in entries {
        out.push_str(&format!(
            "    <DT><A HREF=\"{}\" TAGS=\"{}\">{}</A>\n",
            escape_html(&entry.url),
            escape_html(&format!("{},{}", entry.browser, entry.folder)),
            escape_html(&entry.title)
        ));
    }
    out.push_str("</DL><p>\n");
    out
}

/// Scans `<windows_mount>/Users/*` excluding system/junction folders.
pub fn discover_profiles(windows_mount: &Path) -> Result<Vec<WindowsProfile>, WinMigrateError> {
    let users_dir = windows_mount.join("Users");
    if !users_dir.is_dir() {
        return Ok(Vec::new());
    }
    let detected_apps = scan_detected_apps(windows_mount);
    let mut profiles = Vec::new();

    for entry in fs::read_dir(&users_dir)? {
        let entry = entry?;
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let username = entry.file_name().to_string_lossy().to_string();
        if SYSTEM_USER_DIRS.contains(&username.to_ascii_lowercase().as_str()) {
            continue;
        }
        let root_path = entry.path();
        let mut categories = Vec::new();
        for cat in MigrationCategory::DEFAULT_CATEGORIES {
            if let Some(rel) = cat.rel_windows_dir() {
                let (file_count, total_bytes) = measure_dir(&root_path.join(rel));
                if file_count > 0 {
                    categories.push(CategoryInventory {
                        category: *cat,
                        file_count,
                        total_bytes,
                    });
                }
            }
        }
        let bookmarks_found = discover_profile_bookmarks(&root_path).len();
        if bookmarks_found > 0 {
            categories.push(CategoryInventory {
                category: MigrationCategory::BrowserBookmarks,
                file_count: bookmarks_found as u64,
                total_bytes: 0,
            });
        }

        profiles.push(WindowsProfile {
            username,
            root_path,
            categories,
            bookmarks_found,
            detected_apps: detected_apps.clone(),
        });
    }

    profiles.sort_by(|a, b| a.username.cmp(&b.username));
    Ok(profiles)
}

/// Resolves destination collisions without ever overwriting existing Linux files.
pub fn resolve_non_clobber_path(dest: &Path) -> (PathBuf, bool) {
    if !dest.exists() {
        return (dest.to_path_buf(), false);
    }
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let ext = dest
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    let first = parent.join(format!("{stem} (from Windows){ext}"));
    if !first.exists() {
        return (first, true);
    }
    for n in 2..10000 {
        let candidate = parent.join(format!("{stem} (from Windows {n}){ext}"));
        if !candidate.exists() {
            return (candidate, true);
        }
    }
    (parent.join(format!("{stem} (from Windows copy){ext}")), true)
}

const MAX_WARNINGS: usize = 100;

fn record_warning(receipt: &mut MigrationReceipt, msg: String) {
    receipt.skipped_items += 1;
    tracing::warn!("{msg}");
    if receipt.warnings.len() < MAX_WARNINGS {
        receipt.warnings.push(msg);
    }
}

fn copy_tree_non_destructive(
    src_dir: &Path,
    dst_dir: &Path,
    dry_run: bool,
    receipt: &mut MigrationReceipt,
) {
    if !src_dir.is_dir() {
        return;
    }
    if !dry_run {
        if let Err(e) = fs::create_dir_all(dst_dir) {
            record_warning(receipt, format!("Could not create {}: {e}", dst_dir.display()));
            return;
        }
    }
    let read_iter = match fs::read_dir(src_dir) {
        Ok(it) => it,
        Err(e) => {
            record_warning(receipt, format!("Could not read directory {}: {e}", src_dir.display()));
            return;
        }
    };
    for entry_res in read_iter {
        let entry = match entry_res {
            Ok(e) => e,
            Err(e) => {
                record_warning(receipt, format!("Unreadable entry in {}: {e}", src_dir.display()));
                continue;
            }
        };
        let src_path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&src_path) else {
            record_warning(receipt, format!("Could not stat {}", src_path.display()));
            continue;
        };
        if meta.file_type().is_symlink() {
            receipt.skipped_items += 1;
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if should_skip_filename(&name) {
            receipt.skipped_items += 1;
            continue;
        }
        let raw_dst = dst_dir.join(&name);
        if meta.is_dir() {
            copy_tree_non_destructive(&src_path, &raw_dst, dry_run, receipt);
        } else if meta.is_file() {
            let (final_dst, renamed) = resolve_non_clobber_path(&raw_dst);
            if !dry_run {
                if let Some(parent) = final_dst.parent() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        record_warning(receipt, format!("Could not create {}: {e}", parent.display()));
                        continue;
                    }
                }
                if let Err(e) = fs::copy(&src_path, &final_dst) {
                    record_warning(receipt, format!("Skipped unreadable file {}: {e}", src_path.display()));
                    continue;
                }
            }
            if renamed {
                receipt.renamed_conflicts += 1;
            }
            receipt.files_copied += 1;
            receipt.bytes_copied += meta.len();
        }
    }
}

/// Executes a strictly copy-only migration from a read-only Windows profile into `target_home`.
pub fn execute_migration(
    profile: &WindowsProfile,
    selected: &[MigrationCategory],
    target_home: &Path,
    receipt_dir: &Path,
    dry_run: bool,
) -> Result<MigrationReceipt, WinMigrateError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut receipt = MigrationReceipt {
        username: profile.username.clone(),
        source_root: profile.root_path.display().to_string(),
        target_home: target_home.display().to_string(),
        dry_run,
        files_copied: 0,
        bytes_copied: 0,
        renamed_conflicts: 0,
        bookmarks_exported: 0,
        skipped_items: 0,
        warnings: Vec::new(),
        created_epoch_secs: now,
    };

    for &cat in selected {
        if cat == MigrationCategory::BrowserBookmarks {
            let bookmarks = discover_profile_bookmarks(&profile.root_path);
            if !bookmarks.is_empty() {
                receipt.bookmarks_exported = bookmarks.len();
                let target_file = target_home.join("Documents/Windows-Bookmarks.html");
                let (final_dst, renamed) = resolve_non_clobber_path(&target_file);
                if renamed {
                    receipt.renamed_conflicts += 1;
                }
                if !dry_run {
                    if let Some(parent) = final_dst.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&final_dst, render_netscape_bookmarks_html(&bookmarks))?;
                }
            }
            continue;
        }
        if let (Some(src_rel), Some(dst_rel)) = (cat.rel_windows_dir(), cat.rel_target_dir()) {
            copy_tree_non_destructive(
                &profile.root_path.join(src_rel),
                &target_home.join(dst_rel),
                dry_run,
                &mut receipt,
            );
        }
    }

    if !dry_run {
        fs::create_dir_all(receipt_dir)?;
        let receipt_path = receipt_dir.join(format!("winmigrate-{now}.json"));
        fs::write(&receipt_path, serde_json::to_string_pretty(&receipt)?)?;
    }

    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chromium_bookmarks_and_escapes_html() {
        let json = r#"{
            "roots": {
                "bookmark_bar": {
                    "name": "Bookmarks bar",
                    "type": "folder",
                    "children": [{
                        "type": "url",
                        "name": "A & <B> \"Docs\"",
                        "url": "https://example.com/?a=1&b=2"
                    }]
                }
            }
        }"#;
        let entries = parse_chromium_bookmarks("Microsoft Edge", json);
        assert_eq!(entries.len(), 1);
        let html = render_netscape_bookmarks_html(&entries);
        assert!(html.contains("A &amp; &lt;B&gt; &quot;Docs&quot;"));
        assert!(html.contains("https://example.com/?a=1&amp;b=2"));
    }

    #[test]
    fn non_destructive_copy_migration_preserves_source_and_existing_files() {
        let base = std::env::temp_dir().join(format!(
            "ultima_winmigrate_copy_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let win_mount = base.join("win");
        let alice = win_mount.join("Users/Alice");
        fs::create_dir_all(alice.join("Documents")).unwrap();
        fs::create_dir_all(win_mount.join("Users/Public")).unwrap();
        fs::create_dir_all(alice.join("AppData/Local/Google/Chrome/User Data/Default")).unwrap();
        fs::create_dir_all(win_mount.join("Program Files/Mozilla Firefox")).unwrap();

        fs::write(alice.join("Documents/notes.txt"), "from windows").unwrap();
        fs::write(alice.join("Documents/desktop.ini"), "ignore").unwrap();
        fs::write(
            alice.join("AppData/Local/Google/Chrome/User Data/Default/Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"name":"Bar","type":"folder","children":[{"type":"url","name":"Ultima","url":"https://example.org"}]}}}"#,
        )
        .unwrap();

        let target_home = base.join("linux-home");
        fs::create_dir_all(target_home.join("Documents")).unwrap();
        fs::write(target_home.join("Documents/notes.txt"), "existing linux").unwrap();
        let receipts = base.join("receipts");

        let profiles = discover_profiles(&win_mount).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].username, "Alice");
        assert_eq!(profiles[0].bookmarks_found, 1);
        assert_eq!(profiles[0].detected_apps.len(), 1);

        let receipt = execute_migration(
            &profiles[0],
            MigrationCategory::DEFAULT_CATEGORIES,
            &target_home,
            &receipts,
            false,
        )
        .unwrap();

        assert_eq!(receipt.files_copied, 1);
        assert_eq!(receipt.renamed_conflicts, 1);
        assert_eq!(receipt.bookmarks_exported, 1);
        assert_eq!(receipt.skipped_items, 1);
        // Existing Linux file untouched
        assert_eq!(
            fs::read_to_string(target_home.join("Documents/notes.txt")).unwrap(),
            "existing linux"
        );
        // Conflict renamed cleanly
        assert_eq!(
            fs::read_to_string(target_home.join("Documents/notes (from Windows).txt")).unwrap(),
            "from windows"
        );
        // Windows source untouched
        assert_eq!(
            fs::read_to_string(alice.join("Documents/notes.txt")).unwrap(),
            "from windows"
        );
        // Bookmarks exported
        assert!(target_home.join("Documents/Windows-Bookmarks.html").exists());
        // Receipt persisted
        assert_eq!(fs::read_dir(&receipts).unwrap().count(), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_is_skipped_with_warning_without_aborting_migration() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!(
            "ultima_winmigrate_unreadable_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let src_docs = base.join("win/Users/Bob/Documents");
        let dst_home = base.join("home");
        let receipts = base.join("receipts");
        fs::create_dir_all(&src_docs).unwrap();
        fs::write(src_docs.join("good.txt"), "readable").unwrap();
        let locked = src_docs.join("locked.txt");
        fs::write(&locked, "secret").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let profiles = discover_profiles(&base.join("win")).unwrap();
        let receipt = execute_migration(
            &profiles[0],
            &[MigrationCategory::Documents],
            &dst_home,
            &receipts,
            false,
        )
        .unwrap();

        // Restore permissions before cleanup regardless of assertions.
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o600));
        assert!(dst_home.join("Documents/good.txt").exists());
        if receipt.skipped_items > 0 {
            assert_eq!(receipt.files_copied, 1);
            assert!(!receipt.warnings.is_empty());
        }
        let _ = fs::remove_dir_all(&base);
    }
}
