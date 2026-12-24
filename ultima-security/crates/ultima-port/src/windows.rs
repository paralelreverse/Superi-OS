//! A Windows that is not running: its disks, its registry, and where `C:\...` really is.

use crate::hive::Hive;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Windows {
    /// Drive letter (capital) to the folder where that partition is mounted.
    pub drives: BTreeMap<char, PathBuf>,
    pub software: Hive,
    pub system: Option<Hive>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub name: String,
    pub build: String,
    /// It was only paused (fast startup), so what the scan sees can be out of date.
    pub not_shut_down: bool,
}

/// Same name, any mix of capitals. Windows does not care about them, Linux does.
fn child(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.symlink_metadata().is_ok() {
        return Some(exact);
    }
    let wanted = name.to_lowercase();
    fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == wanted).map(|e| e.path())
}

pub fn inside(dir: &Path, windows_path: &str) -> Option<PathBuf> {
    let mut here = dir.to_path_buf();
    for part in windows_path.split(['\\', '/']).filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            return None;
        }
        here = child(&here, part)?;
    }
    Some(here)
}

/// `"C:\Program Files\X\"` and `c:/program files/x` are the same folder.
pub fn tidy(path: &str) -> String {
    let path = path.trim().trim_matches('"').replace('/', "\\");
    let path = path.trim_end_matches('\\');
    let mut parts = path.split('\\').filter(|p| !p.is_empty());
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |all, p| all + "\\" + p)
}

/// Is `path` that folder, or something in it?
pub fn is_in(path: &str, folder: &str) -> bool {
    let (path, folder) = (path.to_lowercase(), folder.to_lowercase());
    !folder.is_empty() && path.strip_prefix(&folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

impl Windows {
    /// `c` is where the partition with Windows is mounted. `others` are further partitions with their letters.
    pub fn open(c: &Path, others: &[(char, PathBuf)]) -> Result<Self, String> {
        let config = inside(c, r"Windows\System32\config").ok_or("There is no Windows on this partition.")?;
        let file = |name: &str| inside(&config, name).ok_or_else(|| format!("The Windows on this partition is incomplete ({name} is missing)."));
        let software = Hive::open(&file("SOFTWARE")?).map_err(|e| format!("The list of programs in Windows cannot be read: {e}"))?;
        let system = file("SYSTEM").ok().and_then(|f| Hive::open(&f).ok());
        let mut drives: BTreeMap<char, PathBuf> = others.iter().map(|(l, p)| (l.to_ascii_uppercase(), p.clone())).collect();
        drives.insert('C', c.to_path_buf());
        Ok(Self { drives, software, system })
    }

    pub fn c(&self) -> &Path {
        &self.drives[&'C']
    }

    /// Where `D:\Photos` is on this computer, if it exists.
    pub fn real(&self, windows_path: &str) -> Option<PathBuf> {
        let path = tidy(windows_path);
        let (drive, rest) = path.split_once(':')?;
        let letter = drive.chars().next().filter(|_| drive.len() == 1)?.to_ascii_uppercase();
        inside(self.drives.get(&letter)?, rest)
    }

    /// `%ProgramFiles%\X` with the names filled in. `home` is the person's folder, for those that depend on them.
    pub fn fill_in(&self, text: &str, home: Option<&str>) -> String {
        let home = home.unwrap_or(r"C:\Users\Default");
        let names = [
            ("%programfiles%", r"C:\Program Files".to_string()),
            ("%programw6432%", r"C:\Program Files".into()),
            ("%programfiles(x86)%", r"C:\Program Files (x86)".into()),
            ("%commonprogramfiles%", r"C:\Program Files\Common Files".into()),
            ("%commonprogramfiles(x86)%", r"C:\Program Files (x86)\Common Files".into()),
            ("%programdata%", r"C:\ProgramData".into()),
            ("%allusersprofile%", r"C:\ProgramData".into()),
            ("%public%", r"C:\Users\Public".into()),
            ("%systemroot%", r"C:\Windows".into()),
            ("%windir%", r"C:\Windows".into()),
            ("%systemdrive%", "C:".into()),
            ("%homedrive%", "C:".into()),
            ("%userprofile%", home.into()),
            ("%localappdata%", format!(r"{home}\AppData\Local")),
            ("%appdata%", format!(r"{home}\AppData\Roaming")),
        ];
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('%') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let known = names.iter().find(|(n, _)| rest.get(..n.len()).is_some_and(|r| r.eq_ignore_ascii_case(n)));
            let (skip, with) = known.map_or((1, "%"), |(n, v)| (n.len(), v.as_str()));
            out.push_str(with);
            rest = &rest[skip..];
        }
        out + rest
    }

    pub fn about(&self) -> About {
        let version = self.software.key(r"Microsoft\Windows NT\CurrentVersion");
        let text = |name: &str| version.and_then(|k| k.text(name)).unwrap_or_default();
        let build = text("CurrentBuildNumber");
        let mut name = text("ProductName");
        // Windows 11 still calls itself 10 there.
        if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
            name = name.replace("Windows 10", "Windows 11");
        }
        let unfinished = self.software.unfinished || self.system.as_ref().is_some_and(|s| s.unfinished);
        About { name, build, not_shut_down: unfinished || paused(self.c()) }
    }
}

/// The file of a paused Windows begins with "HIBR"; after a full shutdown its first bytes are empty or say "wake".
fn paused(c: &Path) -> bool {
    use std::io::Read;
    let mut start = [0u8; 4];
    inside(c, "hiberfil.sys")
        .and_then(|f| fs::File::open(f).ok())
        .is_some_and(|mut f| f.read_exact(&mut start).is_ok() && start.eq_ignore_ascii_case(b"HIBR"))
}

/// What Windows notes about a file besides its content.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Special {
    /// Only its name is on this disk, the content is in OneDrive or another cloud.
    OnlyOnline,
    /// Windows has encrypted it with the person's password.
    Encrypted,
}

pub fn special(path: &Path, meta: &fs::Metadata) -> Option<Special> {
    const OFFLINE: u32 = 0x1000;
    const ENCRYPTED: u32 = 0x4000;
    const LOADED_WHEN_OPENED: u32 = 0x4_0000;
    const LOADED_WHEN_READ: u32 = 0x40_0000;
    let marks = marks(path, meta)?;
    if marks & (OFFLINE | LOADED_WHEN_OPENED | LOADED_WHEN_READ) != 0 {
        Some(Special::OnlyOnline)
    } else {
        (marks & ENCRYPTED != 0).then_some(Special::Encrypted)
    }
}

#[cfg(windows)]
fn marks(_: &Path, meta: &fs::Metadata) -> Option<u32> {
    Some(std::os::windows::fs::MetadataExt::file_attributes(meta))
}

#[cfg(target_os = "linux")]
fn marks(path: &Path, _: &fs::Metadata) -> Option<u32> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut value = [0u8; 4];
    // SAFETY: both names end with a zero, and it writes at most the four bytes there are.
    let n = unsafe { libc::lgetxattr(path.as_ptr(), c"system.ntfs_attrib".as_ptr(), value.as_mut_ptr().cast(), value.len()) };
    (n == 4).then(|| u32::from_le_bytes(value))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn marks(_: &Path, _: &fs::Metadata) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(tidy("\"C:\\Program Files\\X\\\\\""), r"C:\Program Files\X");
        assert_eq!(tidy("D:/Games//Old/"), r"D:\Games\Old");
        assert!(is_in(r"c:\program files\x\x.exe", r"C:\Program Files\X"));
        assert!(!is_in(r"C:\Program Files\X2\x.exe", r"C:\Program Files\X"));
        assert!(!is_in(r"C:\a", ""));
    }
}
