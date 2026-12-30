//! What is known about an app, its folder and its entry in the start menu.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_security_core::validate::is_valid_android_package;

/// `<data home>/ultima/android/<package>/`: `data` is the phone that the app sees, beside it lies what is ours.
pub fn root(data_home: &Path) -> PathBuf {
    data_home.join("ultima/android")
}

/// The name of the menu entry, of the icon and of the window.
pub fn desktop_id(package: &str) -> String {
    format!("ultima-android-{package}")
}

/// What `ultima-android` has found in an APK (`Box.learn` in its Java part writes it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub file: String,
    pub package: String,
    pub name: String,
    pub version: String,
    pub code: i64,
    pub start: String,
    pub signed: Vec<String>,
    pub wants: Vec<String>,
    pub opens: Vec<String>,
}

const FILE_PERMISSIONS: [&str; 6] = [
    "READ_EXTERNAL_STORAGE",
    "WRITE_EXTERNAL_STORAGE",
    "MANAGE_EXTERNAL_STORAGE",
    "READ_MEDIA_IMAGES",
    "READ_MEDIA_VIDEO",
    "READ_MEDIA_AUDIO",
];

impl Info {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut i = Info::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value: String = value.chars().filter(|c| !c.is_control()).collect();
            match key {
                "error" => return Err(value),
                "file" => i.file = value,
                "package" => i.package = value,
                "name" => i.name = value.chars().take(80).collect(),
                "version" => i.version = value.chars().take(40).collect(),
                "code" => i.code = value.parse().unwrap_or(0),
                "start" => i.start = value,
                "signed" => i.signed.push(value),
                "wants" => i.wants.push(value),
                "opens" => i.opens.push(value),
                _ => {}
            }
        }
        if !is_valid_android_package(&i.package) {
            return Err("This is no Android app, or it is damaged.".into());
        }
        if !i.file.starts_with("/data/app/") || i.file.contains("..") {
            return Err("This app could not be read.".into());
        }
        if i.name.trim().is_empty() {
            i.name = i.package.clone();
        }
        Ok(i)
    }

    pub fn load(app_root: &Path) -> Result<Self, String> {
        Self::parse(&fs::read_to_string(app_root.join("data/data/system/box/info")).map_err(|_| "This app is not installed any more.".to_string())?)
    }

    pub fn wants_internet(&self) -> bool {
        self.wants.iter().any(|w| w == "INTERNET")
    }

    pub fn wants_files(&self) -> bool {
        self.wants.iter().any(|w| FILE_PERMISSIONS.contains(&w.as_str()))
    }

    /// The same maker as `old`? Android itself only lets the maker change an app.
    pub fn same_maker(&self, old: &Info) -> bool {
        old.signed.is_empty() || self.signed.iter().any(|s| old.signed.contains(s))
    }
}

/// The file types for the menu entry. "image/*" says nothing to a desktop, so the usual ones stand for it.
fn mime_types(opens: &[String]) -> Vec<String> {
    let mut all: Vec<&str> = Vec::new();
    for t in opens {
        match t.as_str() {
            "image" | "image/*" => all.extend(["image/png", "image/jpeg", "image/gif", "image/webp"]),
            "audio" | "audio/*" => all.extend(["audio/mpeg", "audio/flac", "audio/ogg", "audio/mp4", "audio/x-wav"]),
            "video" | "video/*" => all.extend(["video/mp4", "video/x-matroska", "video/webm"]),
            "text" | "text/*" => all.extend(["text/plain", "text/markdown"]),
            t if t.contains('/') && !t.contains('*') && !t.starts_with("vnd.") && t != "application/octet-stream" && t != "application/vnd.android.package-archive" => all.push(t),
            _ => {}
        }
    }
    all.sort_unstable();
    all.dedup();
    all.into_iter().map(String::from).collect()
}

pub fn menu_entry(i: &Info) -> String {
    let id = desktop_id(&i.package);
    let types = mime_types(&i.opens);
    let types = if types.is_empty() { String::new() } else { format!("MimeType={};\n", types.join(";")) };
    // (a backslash begins an escape in these files)
    let name = i.name.replace('\\', "\\\\");
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName={name}\nComment=Android app\nExec=ultima-androidbox run {} %F\nIcon={id}\nTerminal=false\nCategories=X-Android;Utility;\nStartupWMClass={id}\nStartupNotify=true\n{types}X-Ultima-AppId=android:{}\nX-Ultima-Runtime=android\n",
        i.package, i.package
    )
}

/// The entry in the start menu and its picture.
pub fn publish(data_home: &Path, i: &Info) -> io::Result<()> {
    let id = desktop_id(&i.package);
    let pictures = data_home.join("icons/hicolor/256x256/apps");
    fs::create_dir_all(&pictures)?;
    fs::copy(root(data_home).join(&i.package).join("data/data/system/box/icon.png"), pictures.join(format!("{id}.png")))?;
    let menu = data_home.join("applications");
    fs::create_dir_all(&menu)?;
    let file = menu.join(format!("{id}.desktop"));
    let new = menu.join(format!(".{id}.new"));
    fs::write(&new, menu_entry(i))?;
    fs::rename(new, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "file=/data/app/a.apk\npackage=org.videolan.vlc\nname=VLC\nversion=3.6\ncode=13060\nstart=org.videolan.vlc.Start\nsigned=ab\nwants=INTERNET\nwants=READ_EXTERNAL_STORAGE\nopens=audio/*\nopens=application/ogg\nopens=vnd.android.cursor.dir/x\n";

    #[test]
    fn reads_what_is_known() {
        let i = Info::parse(INFO).unwrap();
        assert_eq!((i.package.as_str(), i.code, i.wants_internet(), i.wants_files()), ("org.videolan.vlc", 13060, true, true));
        assert_eq!(Info::parse("error=No.\n"), Err("No.".into()));
        assert!(Info::parse("file=/data/app/a.apk\npackage=../../x\n").is_err());
        assert!(Info::parse("file=/data/../a\npackage=a.b\n").is_err());
        assert!(i.same_maker(&Info { signed: vec!["ab".into()], ..Info::default() }));
        assert!(!i.same_maker(&Info { signed: vec!["cd".into()], ..Info::default() }));
    }

    #[test]
    fn writes_the_menu_entry() {
        let text = menu_entry(&Info::parse(INFO).unwrap());
        assert!(text.contains("Name=VLC\n") && text.contains("Exec=ultima-androidbox run org.videolan.vlc %F\n"));
        assert!(text.contains("MimeType=application/ogg;audio/flac;audio/mp4;audio/mpeg;audio/ogg;audio/x-wav;\n"), "{text}");
        assert!(text.contains("X-Ultima-AppId=android:org.videolan.vlc\n"));
        let odd = menu_entry(&Info::parse("file=/data/app/a.apk\npackage=a.b\nname=x\u{0}y\\n\n").unwrap());
        assert!(odd.contains("Name=xy\\\\n\n"), "{odd}");
    }
}
