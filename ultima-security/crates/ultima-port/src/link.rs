//! Shortcuts to the files on the Windows partition. The files stay where they are and cannot be changed
//! from here. What was made is written down, so that it can be taken away again.

use crate::files::{Kind, Place};
use crate::Found;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub at: PathBuf,
    pub to: PathBuf,
}

/// The person's own folders in ProtOS. They have other names in other languages.
pub struct Home {
    pub desktop: PathBuf,
    pub documents: PathBuf,
    pub downloads: PathBuf,
    pub music: PathBuf,
    pub pictures: PathBuf,
    pub videos: PathBuf,
    pub home: PathBuf,
}

impl Home {
    pub fn of_this_person() -> Option<Self> {
        let home = dirs::home_dir()?;
        let or = |found: Option<PathBuf>, usual: &str| found.unwrap_or_else(|| home.join(usual));
        Some(Self {
            desktop: or(dirs::desktop_dir(), "Desktop"),
            documents: or(dirs::document_dir(), "Documents"),
            downloads: or(dirs::download_dir(), "Downloads"),
            music: or(dirs::audio_dir(), "Music"),
            pictures: or(dirs::picture_dir(), "Pictures"),
            videos: or(dirs::video_dir(), "Videos"),
            home,
        })
    }

    fn folder(&self, kind: Kind) -> PathBuf {
        match kind {
            Kind::Desktop => self.desktop.clone(),
            Kind::Documents => self.documents.clone(),
            Kind::Downloads => self.downloads.clone(),
            Kind::Music => self.music.clone(),
            Kind::Pictures => self.pictures.clone(),
            Kind::Videos => self.videos.clone(),
            Kind::Other | Kind::Hidden => self.home.join("From Windows"),
        }
    }
}

/// Which shortcuts there will be. Nothing is made yet.
pub fn plan(found: &Found, home: &Home) -> Vec<Link> {
    let mut all: Vec<Link> = Vec::new();
    let mut add = |place: &Place, person: Option<&str>| {
        let name = match place.kind {
            Kind::Hidden => return,
            Kind::Other => place.name.clone(),
            _ => "From Windows".into(),
        };
        let folder = home.folder(place.kind);
        let person = person.filter(|_| found.people.len() > 1).map(|p| format!(" ({p})")).unwrap_or_default();
        let names = std::iter::once(format!("{name}{person}")).chain((2..100).map(|n| format!("{name}{person} {n}")));
        // Never in the place of something the person has.
        let free = names.map(|n| folder.join(n)).find(|at| !all.iter().any(|l| l.at == *at) && at.symlink_metadata().is_err());
        if let Some(at) = free {
            all.push(Link { at, to: place.path.clone() });
        }
    };
    for person in &found.people {
        person.places.iter().for_each(|p| add(p, Some(&person.name)));
    }
    found.elsewhere.iter().for_each(|p| add(p, None));
    all
}

/// Makes them and notes them in `list`.
#[cfg(unix)]
pub fn make(links: &[Link], list: &Path) -> io::Result<Vec<Link>> {
    let mut made = read_list(list);
    for link in links {
        if made.iter().any(|m| m.to == link.to && m.at.symlink_metadata().is_ok()) {
            continue;
        }
        if let Some(folder) = link.at.parent() {
            fs::create_dir_all(folder)?;
        }
        std::os::unix::fs::symlink(&link.to, &link.at)?;
        made.push(link.clone());
        // After each one: if something stops it halfway, all that exist can still be taken away.
        write_list(&made, list)?;
    }
    Ok(made)
}

/// Takes away what `make` has made, and nothing else.
pub fn remove(list: &Path) -> io::Result<usize> {
    let mut gone = 0;
    for link in read_list(list) {
        if fs::read_link(&link.at).is_ok_and(|to| to == link.to) {
            fs::remove_file(&link.at)?;
            gone += 1;
            // Only if it is empty.
            if let Some(folder) = link.at.parent().filter(|f| f.ends_with("From Windows")) {
                let _ = fs::remove_dir(folder);
            }
        }
    }
    write_list(&[], list)?;
    Ok(gone)
}

pub fn read_list(list: &Path) -> Vec<Link> {
    fs::read_to_string(list).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write_list(links: &[Link], list: &Path) -> io::Result<()> {
    if let Some(folder) = list.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = list.with_extension("new");
    fs::write(&new, serde_json::to_string_pretty(links)?)?;
    fs::rename(new, list)
}
