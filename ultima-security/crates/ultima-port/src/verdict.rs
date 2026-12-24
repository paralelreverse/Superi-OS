//! What becomes of a Windows program in ProtOS. Only what is known for sure is said for sure: whether an
//! unknown program runs shows when it is started, so those "can be tried".

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Verdict {
    /// The Store has it for ProtOS.
    InStore { store_id: String },
    /// Its games or files move over with the version from the Store.
    Through { store_id: String, why: String },
    CanBeTried,
    NotNeeded { why: String },
    WillNotWork { why: String },
}

/// The beginning of the name in Windows, small letters. The names in the Store were checked against Flathub.
pub const IN_STORE: &[(&str, &str)] = &[
    ("android studio", "com.google.AndroidStudio"),
    ("anki", "net.ankiweb.Anki"),
    ("anydesk", "com.anydesk.Anydesk"),
    ("arduino ide", "cc.arduino.IDE2"),
    ("audacity", "org.audacityteam.Audacity"),
    ("bitwarden", "com.bitwarden.desktop"),
    ("blender", "org.blender.Blender"),
    ("brave", "com.brave.Browser"),
    ("calibre", "com.calibre_ebook.calibre"),
    ("darktable", "org.darktable.Darktable"),
    ("dbeaver", "io.dbeaver.DBeaverCommunity"),
    ("discord", "com.discordapp.Discord"),
    ("dropbox", "com.dropbox.Client"),
    ("element", "im.riot.Riot"),
    ("filezilla", "org.filezillaproject.Filezilla"),
    ("freecad", "org.freecad.FreeCAD"),
    ("gimp", "org.gimp.GIMP"),
    ("google chrome", "com.google.Chrome"),
    ("handbrake", "fr.handbrake.ghb"),
    ("inkscape", "org.inkscape.Inkscape"),
    ("microsoft edge", "com.microsoft.Edge"),
    ("joplin", "net.cozic.joplin_desktop"),
    ("kdenlive", "org.kde.kdenlive"),
    ("keepassxc", "org.keepassxc.KeePassXC"),
    ("kicad", "org.kicad.KiCad"),
    ("krita", "org.kde.krita"),
    ("libreoffice", "org.libreoffice.LibreOffice"),
    ("microsoft visual studio code", "com.visualstudio.code"),
    ("musescore", "org.musescore.MuseScore"),
    ("nextcloud", "com.nextcloud.desktopclient.nextcloud"),
    ("obs studio", "com.obsproject.Studio"),
    ("obsidian", "md.obsidian.Obsidian"),
    ("onlyoffice", "org.onlyoffice.desktopeditors"),
    ("opera", "com.opera.Opera"),
    ("postman", "com.getpostman.Postman"),
    ("prusaslicer", "com.prusa3d.PrusaSlicer"),
    ("qbittorrent", "org.qbittorrent.qBittorrent"),
    ("retroarch", "org.libretro.RetroArch"),
    ("signal", "org.signal.Signal"),
    ("slack", "com.slack.Slack"),
    ("spotify", "com.spotify.Client"),
    ("telegram", "org.telegram.desktop"),
    ("ultimaker cura", "com.ultimaker.cura"),
    ("vivaldi", "com.vivaldi.Vivaldi"),
    ("vlc media player", "org.videolan.VLC"),
    ("zoom", "us.zoom.Zoom"),
    ("zotero", "org.zotero.Zotero"),
];

/// These do not run here, but the Store has something for the files they made.
const OFFICE: [&str; 5] = ["microsoft 365", "microsoft office", "office 16 click-to-run", "microsoft visio", "microsoft project"];

/// Shops for games: the games run with the version from the Store.
const GAME_SHOPS: [(&str, &str, &str); 4] = [
    ("steam", "com.valvesoftware.Steam", "Steam has its own way to run Windows games."),
    ("epic games launcher", "com.heroicgameslauncher.hgl", "Heroic opens the games of your Epic account."),
    ("gog galaxy", "com.heroicgameslauncher.hgl", "Heroic opens the games of your GOG account."),
    ("amazon games", "com.heroicgameslauncher.hgl", "Heroic opens the games of your Amazon account."),
];

/// Parts of other programs, drivers and things that only look after Windows.
const NOT_NEEDED: [(&str, &str); 25] = [
    ("microsoft visual c++", "A part of other programs. ProtOS has it."),
    ("microsoft .net", "A part of other programs. ProtOS has it."),
    ("microsoft windows desktop runtime", "A part of other programs. ProtOS has it."),
    ("microsoft asp.net", "A part of other programs."),
    ("microsoft edge webview2", "A part of other programs."),
    ("microsoft edge update", "It only updates Edge."),
    ("microsoft update health", "It only looks after Windows."),
    ("microsoft onedrive", "Your OneDrive opens in Files: Settings, Connections."),
    ("windows sdk", "A part of other programs."),
    ("windows software development kit", "A part of other programs."),
    ("vulkan run time", "ProtOS has it."),
    ("directx", "ProtOS has it."),
    ("python launcher", "ProtOS has Python."),
    ("mozilla maintenance", "It only updates Firefox."),
    ("mozilla firefox", "Firefox is already in ProtOS. Your bookmarks can be taken along."),
    ("intel(r)", "A driver for Windows. ProtOS has its own."),
    ("intel®", "A driver for Windows. ProtOS has its own."),
    ("realtek", "A driver for Windows. ProtOS has its own."),
    ("nvidia", "A driver for Windows. ProtOS has its own."),
    ("amd software", "A driver for Windows. ProtOS has its own."),
    ("amd chipset", "A driver for Windows. ProtOS has its own."),
    ("synaptics", "A driver for Windows. ProtOS has its own."),
    ("hp support", "It only looks after Windows."),
    ("dell supportassist", "It only looks after Windows."),
    ("lenovo vantage", "It only looks after Windows."),
];

const VIRUS_SCANNERS: [&str; 16] = [
    "avast", "avg ", "avira", "bitdefender", "eset", "kaspersky", "malwarebytes", "mcafee", "norton", "panda dome", "sophos", "trend micro",
    "f-secure", "g data", "webroot", "totalav",
];

/// Games whose protection against cheating needs a driver inside Windows. Their makers do not allow them here.
const PROTECTED_GAMES: [&str; 8] = ["valorant", "riot vanguard", "league of legends", "fortnite", "ea sports fc", "ea anticheat", "call of duty", "battlefield 6"];

/// Is `word` at the beginning of the name, and not only a part of a longer word?
fn begins(name: &str, word: &str) -> bool {
    name.strip_prefix(word).is_some_and(|rest| word.ends_with(' ') || !rest.starts_with(|c: char| c.is_alphanumeric()))
}

/// The same program, whatever version: "Signal 7.2" is Signal, "Signal Generator" is not.
fn is_called(name: &str, word: &str) -> bool {
    const ADDED: [&str; 14] = ["desktop", "workplace", "machine", "msi", "current", "stable", "browser", "client", "community", "messenger", "studio", "music", "app", "en-us"];
    let words = |rest: &str| rest.split([' ', '(', ')', '-']).all(|w| crate::programs::plain(w).is_empty() || ADDED.contains(&w));
    begins(name, word) && name.strip_prefix(word).is_some_and(words)
}

fn in_store(id: &str) -> Verdict {
    Verdict::InStore { store_id: id.into() }
}

/// `drivers`: files of its own that Windows loads into its core.
pub fn of(name: &str, publisher: &str, drivers: &[String]) -> Verdict {
    let n = name.to_lowercase();
    let because = |why: &str| why.to_string();
    if n == "steam" || n.starts_with("steam ") && publisher.to_lowercase().contains("valve") {
        let (_, id, why) = GAME_SHOPS[0];
        return Verdict::Through { store_id: id.into(), why: why.into() };
    }
    if let Some((_, id, why)) = GAME_SHOPS[1..].iter().find(|(w, ..)| begins(&n, w)) {
        return Verdict::Through { store_id: (*id).into(), why: (*why).into() };
    }
    if OFFICE.iter().any(|w| n.starts_with(w)) {
        let why = "Microsoft checks the licence in a way that only works in Windows. ONLYOFFICE opens and saves the same files.";
        return Verdict::Through { store_id: "org.onlyoffice.desktopeditors".into(), why: why.into() };
    }
    if n.starts_with("adobe creative cloud") {
        return Verdict::WillNotWork { why: because("Adobe checks the licence in a way that only works in Windows.") };
    }
    if n.starts_with("adobe acrobat reader") || n.starts_with("adobe reader") {
        return Verdict::NotNeeded { why: because("ProtOS opens PDF files by itself.") };
    }
    if begins(&n, "7-zip") || begins(&n, "winrar") {
        return Verdict::NotNeeded { why: because("Files opens and makes archives by itself.") };
    }
    if let Some((_, why)) = NOT_NEEDED.iter().find(|(w, _)| n.starts_with(w)) {
        return Verdict::NotNeeded { why: because(why) };
    }
    if let Some((_, id)) = IN_STORE.iter().find(|(w, _)| is_called(&n, w)) {
        return in_store(id);
    }
    if VIRUS_SCANNERS.iter().any(|w| n.starts_with(w)) {
        return Verdict::NotNeeded { why: because("It protects Windows. ProtOS keeps every program closed off instead.") };
    }
    if PROTECTED_GAMES.iter().any(|w| n.contains(w)) {
        return Verdict::WillNotWork { why: because("Its protection against cheating only runs in Windows.") };
    }
    if !drivers.is_empty() {
        return Verdict::WillNotWork { why: format!("It needs its own driver in Windows ({}).", drivers.join(", ")) };
    }
    Verdict::CanBeTried
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers() {
        assert_eq!(of("VLC media player", "VideoLAN", &[]), in_store("org.videolan.VLC"));
        assert_eq!(of("GIMP 3.0.4", "", &[]), in_store("org.gimp.GIMP"));
        assert_eq!(of("Operational Planner", "", &[]), Verdict::CanBeTried);
        assert_eq!(of("Zoomify", "", &[]), Verdict::CanBeTried);
        assert_eq!(of("Signal Generator 2", "", &[]), Verdict::CanBeTried);
        assert_eq!(of("Zoom Workplace (64-bit)", "", &[]), in_store("us.zoom.Zoom"));
        assert_eq!(of("DBeaver 24.1.0 (current user)", "", &[]), in_store("io.dbeaver.DBeaverCommunity"));
        assert!(matches!(of("Steam", "Valve Corporation", &[]), Verdict::Through { .. }));
        assert!(matches!(of("Microsoft Visual C++ 2015-2022 Redistributable (x64)", "", &[]), Verdict::NotNeeded { .. }));
        assert!(matches!(of("Microsoft 365 Apps for business - en-us", "", &[]), Verdict::Through { .. }));
        assert_eq!(of("Microsoft Edge", "", &[]), in_store("com.microsoft.Edge"));
        assert!(matches!(of("Microsoft Edge WebView2 Runtime", "", &[]), Verdict::NotNeeded { .. }));
        assert!(matches!(of("Virtual Drive", "", &["vdrive.sys".into()]), Verdict::WillNotWork { .. }));
        assert_eq!(of("Notepad++ (64-bit x64)", "Notepad++ Team", &[]), Verdict::CanBeTried);
    }
}
