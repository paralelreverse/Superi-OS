//! Whose files are where. Windows lets people move Documents to another disk or into OneDrive, so the
//! registry is asked first and the usual names come second.

use crate::hive::Hive;
use crate::windows::{inside, special, tidy, Special, Windows};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    /// A folder the person has made somewhere else.
    Other,
    /// Mail, bookmarks and the like, which programs keep in hidden places.
    Hidden,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Amount {
    pub files: u64,
    pub bytes: u64,
    /// Only the name is on the disk. Deleting Windows does not delete them, but they cannot be copied from here.
    pub only_online: u64,
    /// Windows has encrypted them. Only Windows can open them.
    pub encrypted: u64,
    pub unreadable: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub kind: Kind,
    pub name: String,
    /// `D:\Photos`
    pub windows_path: String,
    /// The same, as this computer sees it.
    pub path: PathBuf,
    pub amount: Amount,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    /// `C:\Users\Anna`
    pub home: String,
    pub path: PathBuf,
    pub places: Vec<Place>,
}

impl Person {
    pub fn registry(&self) -> Option<Hive> {
        Hive::open(&inside(&self.path, "NTUSER.DAT")?).ok()
    }
}

/// Files Windows makes for itself in every folder.
pub fn is_clutter(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "desktop.ini" || n == "thumbs.db" || n.starts_with("ntuser.") || n.starts_with("~$")
}

const DEEPEST: usize = 200;

/// Counts without following links: `My Music` in Documents is only a link to Music.
fn count(dir: &Path, deep: usize, all: &mut Amount) {
    let Ok(entries) = fs::read_dir(dir) else {
        all.unreadable += 1;
        return;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            all.unreadable += 1;
            continue;
        };
        if is_clutter(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = path.symlink_metadata() else {
            all.unreadable += 1;
            continue;
        };
        match special(&path, &meta) {
            Some(Special::OnlyOnline) if !meta.is_dir() => all.only_online += 1,
            Some(Special::Encrypted) if !meta.is_dir() => all.encrypted += 1,
            _ if meta.is_dir() && deep < DEEPEST => count(&path, deep + 1, all),
            _ if meta.is_dir() => all.unreadable += 1,
            _ if meta.is_file() => {
                all.files += 1;
                all.bytes += meta.len();
            }
            _ => {}
        }
    }
}

pub fn amount(path: &Path) -> Amount {
    let mut all = Amount::default();
    match path.metadata() {
        Ok(m) if m.is_file() => (all.files, all.bytes) = (1, m.len()),
        _ => count(path, 0, &mut all),
    }
    all
}

fn place(kind: Kind, name: &str, windows_path: &str, path: PathBuf) -> Option<Place> {
    let amount = amount(&path);
    let empty = amount == Amount::default();
    (!empty).then(|| Place { kind, name: name.into(), windows_path: windows_path.into(), path, amount })
}

const FOLDERS: [(Kind, &str, &str); 6] = [
    (Kind::Desktop, "Desktop", "Desktop"),
    (Kind::Documents, "Personal", "Documents"),
    (Kind::Downloads, "{374DE290-123F-4565-9164-39C4925E467B}", "Downloads"),
    (Kind::Music, "My Music", "Music"),
    (Kind::Pictures, "My Pictures", "Pictures"),
    (Kind::Videos, "My Video", "Videos"),
];

/// Where programs keep what people would miss.
const HIDDEN: [(&str, &str); 8] = [
    ("Mail of Outlook", r"AppData\Local\Microsoft\Outlook"),
    ("Mail of Thunderbird", r"AppData\Roaming\Thunderbird\Profiles"),
    ("Firefox: bookmarks and settings", r"AppData\Roaming\Mozilla\Firefox\Profiles"),
    ("Chrome: bookmarks", r"AppData\Local\Google\Chrome\User Data\Default\Bookmarks"),
    ("Edge: bookmarks", r"AppData\Local\Microsoft\Edge\User Data\Default\Bookmarks"),
    ("Brave: bookmarks", r"AppData\Local\BraveSoftware\Brave-Browser\User Data\Default\Bookmarks"),
    ("Sticky Notes", r"AppData\Local\Packages\Microsoft.MicrosoftStickyNotes_8wekyb3d8bbwe\LocalState\plum.sqlite"),
    ("Keys for other computers (SSH)", ".ssh"),
];

/// In a person's folder, but not theirs to look after.
const NOT_THEIRS: [&str; 5] = ["appdata", "searches", "contacts", "links", "favorites"];

fn places_of(win: &Windows, home: &str, path: &Path) -> Vec<Place> {
    let registry = inside(path, "NTUSER.DAT").and_then(|f| Hive::open(&f).ok());
    let moved = registry.as_ref().and_then(|r| r.key(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders"));
    let mut found: Vec<Place> = Vec::new();
    for (kind, value, usual) in FOLDERS {
        let named = moved.and_then(|k| k.text(value)).map(|t| tidy(&win.fill_in(&t, Some(home))));
        let usual_path = format!("{home}\\{usual}");
        // After moving, old files often stay behind in the first folder. Both count.
        for windows_path in named.into_iter().chain([usual_path]) {
            if found.iter().any(|p| p.windows_path.eq_ignore_ascii_case(&windows_path)) {
                continue;
            }
            if let Some(real) = win.real(&windows_path) {
                found.extend(place(kind, usual, &windows_path, real));
            }
        }
    }
    for (name, rel) in HIDDEN {
        if let Some(real) = inside(path, rel) {
            found.extend(place(Kind::Hidden, name, &format!("{home}\\{rel}"), real));
        }
    }
    // Folders and files they have put next to the usual ones.
    let mut entries: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let windows_path = format!("{home}\\{name}");
        let known = found.iter().any(|p| p.windows_path.eq_ignore_ascii_case(&windows_path))
            || FOLDERS.iter().any(|(_, _, usual)| usual.eq_ignore_ascii_case(&name));
        let theirs = !name.starts_with('.') && !is_clutter(&name) && !NOT_THEIRS.contains(&name.to_lowercase().as_str());
        if known || !theirs || e.file_type().is_ok_and(|t| t.is_symlink()) {
            continue;
        }
        if let Some(mut p) = place(Kind::Other, &name, &windows_path, e.path()) {
            // OneDrive holds Documents when it backs that folder up. Not twice.
            for inner in found.iter().filter(|q| crate::windows::is_in(&q.windows_path, &windows_path)) {
                let (a, b) = (&mut p.amount, &inner.amount);
                a.files = a.files.saturating_sub(b.files);
                a.bytes = a.bytes.saturating_sub(b.bytes);
                a.only_online = a.only_online.saturating_sub(b.only_online);
                a.encrypted = a.encrypted.saturating_sub(b.encrypted);
                a.unreadable = a.unreadable.saturating_sub(b.unreadable);
            }
            if p.amount != Amount::default() {
                found.push(p);
            }
        }
    }
    found
}

/// Folders in `C:\Users` that are nobody's. What is in Public is found elsewhere.
const NOBODY: [&str; 5] = ["public", "default", "default user", "all users", "defaultuser0"];

pub fn people(win: &Windows) -> Vec<Person> {
    let mut found: Vec<Person> = Vec::new();
    let list = win.software.key(r"Microsoft\Windows NT\CurrentVersion\ProfileList");
    for key in list.map(|l| l.keys()).unwrap_or_default() {
        // Accounts on this PC and of a company. The others belong to Windows itself.
        if !key.name().starts_with("S-1-5-21-") && !key.name().starts_with("S-1-12-1-") {
            continue;
        }
        let Some(home) = key.text("ProfileImagePath").map(|t| tidy(&win.fill_in(&t, None))) else { continue };
        if found.iter().any(|p| p.home.eq_ignore_ascii_case(&home)) {
            continue;
        }
        if let Some(path) = win.real(&home) {
            let name = home.rsplit('\\').next().unwrap_or_default().to_string();
            found.push(Person { places: places_of(win, &home, &path), name, home, path });
        }
    }
    // Folders of accounts that are gone, or that Windows has lost track of. Their files count too.
    for e in inside(win.c(), "Users").and_then(|u| fs::read_dir(u).ok()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let home = format!(r"C:\Users\{name}");
        if NOBODY.contains(&name.to_lowercase().as_str()) || !e.file_type().is_ok_and(|t| t.is_dir()) || found.iter().any(|p| p.home.eq_ignore_ascii_case(&home)) {
            continue;
        }
        let places = places_of(win, &home, &e.path());
        if !places.is_empty() {
            found.push(Person { places, name, home, path: e.path() });
        }
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

/// What Windows and drivers put directly on a disk.
const OF_WINDOWS: [&str; 27] = [
    "windows", "windows.old", "program files", "program files (x86)", "programdata", "users", "perflogs", "recovery", "boot", "efi",
    "$recycle.bin", "$winreagent", "$windows.~bt", "$windows.~ws", "$sysreset", "system volume information", "documents and settings",
    "msocache", "config.msi", "onedrivetemp", "intel", "amd", "nvidia", "drivers", "swsetup", "system.sav", "hp",
];
const FILES_OF_WINDOWS: [&str; 8] = ["hiberfil.sys", "pagefile.sys", "swapfile.sys", "dumpstack.log", "dumpstack.log.tmp", "bootmgr", "bootnxt", "bootsect.bak"];

/// Folders outside of the people's own, like `C:\Projects` or everything on `D:`.
pub fn elsewhere(win: &Windows) -> Vec<Place> {
    let mut found = Vec::new();
    for (letter, root) in &win.drives {
        let mut entries: Vec<_> = fs::read_dir(root).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            if is_clutter(&name) || OF_WINDOWS.contains(&lower.as_str()) || FILES_OF_WINDOWS.contains(&lower.as_str()) {
                continue;
            }
            if e.file_type().is_ok_and(|t| !t.is_symlink()) {
                found.extend(place(Kind::Other, &name, &format!("{letter}:\\{name}"), e.path()));
            }
        }
    }
    // Files for everybody. Their desktop only holds shortcuts of installers.
    let mut shared: Vec<_> = win.real(r"C:\Users\Public").and_then(|p| fs::read_dir(p).ok()).into_iter().flatten().flatten().collect();
    shared.sort_by_key(|e| e.file_name());
    for e in shared {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_clutter(&name) || ["desktop", "libraries", "accountpictures"].contains(&name.to_lowercase().as_str()) || e.file_type().is_ok_and(|t| t.is_symlink()) {
            continue;
        }
        // "Public Documents" is what older ones are called on the disk.
        let shown = name.strip_prefix("Public ").unwrap_or(&name);
        found.extend(place(Kind::Other, &format!("{shown} for everybody"), &format!(r"C:\Users\Public\{name}"), e.path()));
    }
    found
}
