//! The list of free Android apps, as `ultima-androidbox` writes it and the Store shows it, and which
//! Android apps are installed.

use crate::validate::is_valid_android_package;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Where the apps, their pictures and their list come from.
pub const SOURCE: &str = "https://f-droid.org/repo";
/// Which apps were tried on ProtOS, and how that went.
pub const TESTED: &str = "/usr/share/ultima/android/tested.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    pub package: String,
    pub name: String,
    pub summary: String,
    pub about: String,
    pub maker: String,
    pub license: String,
    /// F-Droid's own names of the groups it is in
    pub kinds: Vec<String>,
    /// Paths below [`SOURCE`]
    pub icon: String,
    pub pictures: Vec<String>,
    pub site: String,
    pub issues: String,
    pub donate: String,
    /// Seconds since 1970
    pub updated: i64,
    pub version: String,
    pub code: i64,
    pub news: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// SHA-256 of the certificates of whoever made it
    pub signed: Vec<String>,
    pub internet: bool,
    pub files: bool,
    /// What F-Droid warns about, e.g. "Ads"
    pub warns: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    /// Milliseconds since 1970, from F-Droid
    pub made: i64,
    /// The languages that the texts were picked for
    pub language: String,
    pub apps: Vec<App>,
}

pub fn catalog_file(data_home: &Path) -> PathBuf {
    data_home.join("ultima/android-list.json")
}

impl Catalog {
    pub fn load(data_home: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(catalog_file(data_home)).ok()?).ok()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tested {
    /// Shown first, in this order
    pub first: Vec<String>,
    pub good: Vec<String>,
    pub bad: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    First(usize),
    Good,
    Unknown,
    Bad,
}

impl Tested {
    pub fn load(file: &Path) -> Self {
        fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn verdicts(&self) -> HashMap<&str, Verdict> {
        let mut all: HashMap<&str, Verdict> = HashMap::new();
        all.extend(self.good.iter().map(|p| (p.as_str(), Verdict::Good)));
        all.extend(self.bad.iter().map(|p| (p.as_str(), Verdict::Bad)));
        all.extend(self.first.iter().enumerate().map(|(i, p)| (p.as_str(), Verdict::First(i))));
        all
    }
}

/// The buttons above the list in the Store, and F-Droid's groups behind each one. A word that ends the
/// name of a group stands for all of them ("Game": "Puzzle Game", "Card Game" ...).
pub const GROUPS: [(&str, &[&str]); 9] = [
    ("Games", &["Game", "Dice", "Emulator", "Game Helper", "Visual Novel"]),
    ("Music and video", &["Multimedia", "Media Player", "Podcast", "Radio", "Audiobook", "Ambient Sound", "Lyrics", "Music Practice Tool"]),
    ("Internet", &["Internet", "Browser", "Email", "Messaging", "Forum", "Social Network", "Download", "Cloud Storage & File Sync", "File Transfer", "AI Chat"]),
    ("Pictures", &["Graphics", "Gallery", "Draw"]),
    ("Reading and news", &["Reading", "News", "Ebook Reader", "Bookmark"]),
    ("Writing and planning", &["Writing", "Note", "Task", "Text Editor", "Calendar & Agenda", "Schedule", "Shopping List", "Habit Tracker", "Time Tracker"]),
    ("Learning", &["Science & Education", "Translation & Dictionary", "Religion"]),
    ("Health and travel", &["Sports & Health", "Navigation", "Public Transport", "Weather", "Workout", "Diet", "Medication", "Meditation", "Recipe Manager"]),
    ("Tools", &["System", "Security", "Password & 2FA", "File Manager", "Calculator", "Unit Convertor", "Clock", "Alarm Clock", "Timer", "Stopwatch", "Finance Manager", "Inventory", "Development", "Connectivity"]),
];

/// Is an app of these kinds in the group with this number?
pub fn in_group(group: usize, kinds: &[String]) -> bool {
    let Some((_, all)) = GROUPS.get(group) else { return false };
    kinds.iter().any(|k| all.iter().any(|a| k == a || k.strip_suffix(a).is_some_and(|rest| rest.ends_with(' '))))
}

/// An Android app that is on this PC.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub package: String,
    pub name: String,
    pub version: String,
    pub code: i64,
    pub signed: Vec<String>,
}

impl Installed {
    fn read(root: &Path) -> Option<Self> {
        let mut i = Self { package: root.file_name()?.to_str()?.to_string(), ..Self::default() };
        for line in fs::read_to_string(root.join("data/data/system/box/info")).ok()?.lines() {
            match line.split_once('=') {
                Some(("name", v)) => i.name = v.to_string(),
                Some(("version", v)) => i.version = v.to_string(),
                Some(("code", v)) => i.code = v.parse().unwrap_or(0),
                Some(("signed", v)) => i.signed.push(v.to_string()),
                _ => {}
            }
        }
        if i.name.trim().is_empty() {
            i.name.clone_from(&i.package);
        }
        Some(i)
    }

    /// Is this one from the list newer, and by the same maker? Any other one could not be installed over it.
    pub fn can_become(&self, app: &App) -> bool {
        app.package == self.package && app.code > self.code && (self.signed.is_empty() || app.signed.iter().any(|s| self.signed.contains(s)))
    }
}

/// Everything that has an entry in the start menu.
pub fn installed(data_home: &Path) -> Vec<Installed> {
    let mut all: Vec<Installed> = fs::read_dir(data_home.join("ultima/android"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            is_valid_android_package(&name) && data_home.join(format!("applications/ultima-android-{name}.desktop")).is_file()
        })
        .filter_map(|e| Installed::read(&e.path()))
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_take_every_kind_of_game() {
        let k = |s: &str| vec![s.to_string()];
        assert!(in_group(0, &k("Puzzle Game")) && in_group(0, &k("Dice")) && !in_group(0, &k("Endgame")));
        assert!(in_group(1, &k("Local Media Player")) && !in_group(3, &k("Puzzle Game")) && !in_group(99, &k("Dice")));
    }

    #[test]
    fn finds_what_is_installed_and_what_is_newer() {
        let home = std::env::temp_dir().join(format!("ultima_android_list_{}", std::process::id()));
        for (package, menu) in [("a.b", true), ("a.c", false)] {
            let at = home.join(format!("ultima/android/{package}/data/data/system/box"));
            fs::create_dir_all(&at).unwrap();
            fs::write(at.join("info"), format!("package={package}\nname=An app\nversion=1.0\ncode=7\nsigned=aa\n")).unwrap();
            fs::create_dir_all(home.join("applications")).unwrap();
            if menu {
                fs::write(home.join(format!("applications/ultima-android-{package}.desktop")), "").unwrap();
            }
        }
        let all = installed(&home);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].name.as_str(), all[0].version.as_str(), all[0].code), ("An app", "1.0", 7));
        let app = |code, by: &str| App { package: "a.b".into(), code, signed: vec![by.into()], ..App::default() };
        assert!(all[0].can_become(&app(8, "aa")) && !all[0].can_become(&app(7, "aa")) && !all[0].can_become(&app(8, "bb")));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn what_was_tried() {
        let t: Tested = serde_json::from_str(r#"{"first":["a.b"],"good":["a.b","a.c"],"bad":["a.d"]}"#).unwrap();
        let v = t.verdicts();
        assert_eq!((v["a.b"], v["a.c"], v["a.d"], v.get("x.y")), (Verdict::First(0), Verdict::Good, Verdict::Bad, None));
    }
}
