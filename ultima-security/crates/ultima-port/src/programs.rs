//! Which programs are installed, where, and how the person opens them.

use crate::files::Person;
use crate::hive::Key;
use crate::lnk;
use crate::verdict::{self, Verdict};
use crate::windows::{inside, is_in, tidy, Windows};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use ultima_security_core::windows_sandbox::sanitize_winapp_slug;

/// One way to open it: an entry of the Start menu or the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opens {
    pub name: String,
    /// `C:\Program Files\X\x.exe`
    pub file: String,
    #[serde(default)]
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// `C:\Program Files\X`. Empty if Windows does not know and nothing gives it away.
    pub folder: String,
    pub bytes: u64,
    /// The person it is installed for. Nobody: it is there for all.
    pub only_for: Option<String>,
    pub opens: Vec<Opens>,
    pub verdict: Verdict,
    /// Its short name here, which no other program has.
    #[serde(default)]
    pub slug: String,
}

/// Folders that hold many programs. None of them is the folder of one.
fn is_shared(folder: &str) -> bool {
    let f = folder.to_lowercase();
    let parts = f.split('\\').count();
    parts < 2
        || is_in(&f, r"c:\windows")
        || is_in(&f, r"c:\programdata\package cache")
        || is_in(&f, r"c:\program files (x86)\common files")
        || is_in(&f, r"c:\program files\common files")
        || is_in(&f, r"c:\program files (x86)\installshield installation information")
        || ["c:\\program files", "c:\\program files (x86)", "c:\\programdata", "c:\\users"].contains(&f.as_str())
        || f.starts_with(r"c:\users\") && (parts < 4 || f.ends_with(r"\appdata\local") || f.ends_with(r"\appdata\roaming") || f.ends_with(r"\programs"))
        || f.starts_with(r"c:\users\") && parts == 4 && ["desktop", "downloads", "documents"].iter().any(|n| f.ends_with(n))
}

/// `"C:\X\y.exe" /S` or `C:\X\y.exe,0`: the file in it.
fn file_in(command: &str) -> Option<String> {
    let command = command.trim();
    let file = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => {
            let lower = command.to_ascii_lowercase();
            let end = [".exe", ".ico", ".dll"].iter().filter_map(|e| lower.find(e)).min()? + 4;
            command.get(..end)?
        }
    };
    let file = tidy(file.split(',').next()?);
    file.contains(":\\").then_some(file)
}

fn parent(file: &str) -> &str {
    file.rsplit_once('\\').map_or("", |(folder, _)| folder)
}

/// Folders inside a program. The program is what lies above them.
const INNER: [&str; 12] = ["bin", "bin64", "app", "program", "root", "client", "x64", "x86", "win64", "win32", "application", "release"];

/// The folder right below `Program Files` that a file is in, or its own folder elsewhere. Makers of many
/// programs have a folder with nothing but folders in it: `Program Files\Maker\Program`.
fn home_of(win: Option<&Windows>, file: &str) -> String {
    let lower = file.to_lowercase();
    for base in [r"c:\program files (x86)\", r"c:\program files\"] {
        if lower.starts_with(base) {
            let parts: Vec<&str> = file[base.len()..].split('\\').collect();
            let mut folder = file[..base.len() - 1].to_string();
            for (n, part) in parts[..parts.len() - 1].iter().enumerate() {
                folder = format!("{folder}\\{part}");
                let next = parts[n + 1].to_lowercase();
                let only_folders = win.and_then(|w| w.real(&folder)).and_then(|r| fs::read_dir(r).ok()).is_some_and(|mut d| {
                    d.all(|e| e.is_ok_and(|e| e.file_type().is_ok_and(|t| t.is_dir()) || e.file_name().eq_ignore_ascii_case("desktop.ini")))
                });
                if n + 2 == parts.len() || INNER.contains(&next.as_str()) || !only_folders {
                    return folder;
                }
            }
            return String::new();
        }
    }
    let folder = parent(file);
    // The program itself is often one level deeper.
    match folder.rsplit_once('\\') {
        Some((above, "bin" | "Bin" | "app" | "App")) => above.into(),
        _ => folder.into(),
    }
}

fn read_entry(win: &Windows, key: &Key<'_>, person: Option<&Person>) -> Option<Program> {
    let name = key.text("DisplayName")?.trim().to_string();
    let is_part = key.number("SystemComponent") == Some(1) || key.text("ParentKeyName").is_some();
    let is_update = key.text("ReleaseType").is_some_and(|t| t.to_lowercase().contains("update") || t.eq_ignore_ascii_case("hotfix"));
    if is_part || is_update {
        return None;
    }
    let home = person.map(|p| p.home.as_str());
    let text = |value: &str| key.text(value).map(|t| win.fill_in(&t, home));
    let folder = text("InstallLocation")
        .map(|t| tidy(&t))
        .into_iter()
        .chain(["DisplayIcon", "UninstallString"].into_iter().filter_map(|v| file_in(&text(v)?)).map(|f| home_of(Some(win), &f)))
        .find(|f| !is_shared(f) && win.real(f).is_some())
        .unwrap_or_default();
    Some(Program {
        version: key.text("DisplayVersion").unwrap_or_default(),
        publisher: key.text("Publisher").unwrap_or_default(),
        folder,
        bytes: 0,
        only_for: person.map(|p| p.name.clone()),
        opens: Vec::new(),
        verdict: Verdict::CanBeTried,
        slug: String::new(),
        name,
    })
}

fn lnk_files(dir: &Path, deep: usize, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() && deep > 0 => lnk_files(&path, deep - 1, found),
            Ok(t) if t.is_file() && path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) => found.push(path),
            _ => {}
        }
    }
}

/// Programs that belong to Windows itself.
const OF_WINDOWS: [&str; 7] = [
    r"C:\Windows",
    r"C:\Program Files\Windows Media Player",
    r"C:\Program Files (x86)\Windows Media Player",
    r"C:\Program Files\Windows NT",
    r"C:\Program Files\Internet Explorer",
    r"C:\Program Files (x86)\Internet Explorer",
    r"C:\Program Files\WSL",
];

struct Entry {
    opens: Opens,
    only_for: Option<String>,
}

/// Everything in the Start menus and on the desktops that opens a program.
fn menu(win: &Windows, people: &[Person]) -> Vec<Entry> {
    const START: &str = r"Microsoft\Windows\Start Menu";
    let mut places: Vec<(PathBuf, usize, Option<&Person>)> = Vec::new();
    places.extend(win.real(&format!(r"C:\ProgramData\{START}")).map(|p| (p, 6, None)));
    places.extend(win.real(r"C:\Users\Public\Desktop").map(|p| (p, 0, None)));
    for person in people {
        places.extend(inside(&person.path, &format!(r"AppData\Roaming\{START}")).map(|p| (p, 6, Some(person))));
        let desktops = person.places.iter().filter(|p| p.kind == crate::files::Kind::Desktop);
        places.extend(desktops.map(|d| (d.path.clone(), 0, Some(person))));
    }
    let mut found: Vec<Entry> = Vec::new();
    for (dir, deep, person) in places {
        let mut files = Vec::new();
        lnk_files(&dir, deep, &mut files);
        for file in files {
            let name = file.file_stem().unwrap_or_default().to_string_lossy().trim().to_string();
            let at_start = file.components().any(|c| c.as_os_str().eq_ignore_ascii_case("startup"));
            let Some(link) = fs::read(&file).ok().and_then(|b| lnk::read(&b)).filter(|_| !at_start && !ultima_winbox::programs::is_side_thing(&name)) else {
                continue;
            };
            let target = tidy(&win.fill_in(&link.target, person.map(|p| p.home.as_str())));
            let is_program = target.to_lowercase().ends_with(".exe") && !OF_WINDOWS.iter().any(|f| is_in(&target, f));
            let known = |e: &Entry| e.opens.file.eq_ignore_ascii_case(&target) && e.opens.arguments == link.arguments;
            if is_program && win.real(&target).is_some() && !found.iter().any(known) {
                let opens = Opens { name, file: target, arguments: link.arguments };
                found.push(Entry { opens, only_for: person.map(|p| p.name.clone()) });
            }
        }
    }
    found
}

/// Letters and digits only, without the version and the like.
pub fn plain(name: &str) -> String {
    let words = name.split(|c: char| c.is_whitespace() || "()_-,".contains(c));
    let is_name = |w: &&str| {
        let w = w.to_lowercase();
        let number = w.trim_start_matches('v').chars().all(|c| c.is_ascii_digit() || c == '.');
        !(w.is_empty() || number || ["x64", "x86", "64", "32", "bit", "64bit", "32bit", "version", "edition", "for", "windows", "user"].contains(&w.as_str()))
    };
    words.filter(is_name).flat_map(|w| w.chars()).filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Files of the program that Windows loads into its core: it cannot run anywhere else.
fn drivers(win: &Windows, folder: &str) -> Vec<String> {
    const IN_THE_CORE: [u32; 2] = [1, 2];
    let Some(system) = win.system.as_ref() else { return Vec::new() };
    let set = system.key("Select").and_then(|k| k.number("Current")).unwrap_or(1);
    let services = system.key(&format!(r"ControlSet{set:03}\Services")).map(|k| k.keys()).unwrap_or_default();
    let mut found = Vec::new();
    for service in services {
        if !service.number("Type").is_some_and(|t| IN_THE_CORE.contains(&t)) {
            continue;
        }
        let Some(file) = service.text("ImagePath") else { continue };
        let file = win.fill_in(file.trim_start_matches(r"\??\"), None);
        if is_in(&tidy(&file), folder) {
            found.push(file.rsplit('\\').next().unwrap_or_default().to_string());
        }
    }
    found
}

/// Apps from the Microsoft Store that people have chosen: they only run in Windows.
fn store_apps(win: &Windows) -> Vec<Program> {
    let list = win.software.key(r"Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\Applications");
    let mut found: Vec<Program> = Vec::new();
    for key in list.map(|l| l.keys()).unwrap_or_default() {
        // Maker.App_1.2.3.0_x64__8wekyb3d8bbwe
        let full = key.name();
        let parts: Vec<&str> = full.split('_').collect();
        let (Some(id), Some(version)) = (parts.first(), parts.get(1)) else { continue };
        let of_windows = ["Microsoft.", "MicrosoftWindows.", "windows.", "Windows.", "MicrosoftCorporationII.", "1527c705", "c5e2524a", "E2A4F912", "F46D4000"];
        let (maker, name) = id.split_once('.').unwrap_or(("", id));
        if of_windows.iter().any(|w| id.starts_with(w)) || maker.is_empty() || found.iter().any(|p| p.name == name) {
            continue;
        }
        let answer = match verdict::of(&spaced(name), "", &[]) {
            Verdict::CanBeTried => Verdict::WillNotWork { why: "Apps from the Microsoft Store only run in Windows.".into() },
            other => other,
        };
        found.push(Program {
            name: spaced(name),
            version: version.to_string(),
            publisher: String::new(),
            folder: String::new(),
            bytes: 0,
            only_for: None,
            opens: Vec::new(),
            verdict: answer,
            slug: String::new(),
        });
    }
    found
}

/// `SpotifyMusic` as `Spotify Music`.
fn spaced(name: &str) -> String {
    let mut out = String::new();
    let mut before = ' ';
    for c in name.chars() {
        if c.is_uppercase() && before.is_lowercase() {
            out.push(' ');
        }
        out.push(if c == '.' { ' ' } else { c });
        before = c;
    }
    out
}

pub fn find(win: &Windows, people: &[Person]) -> Vec<Program> {
    const LIST: &str = r"Microsoft\Windows\CurrentVersion\Uninstall";
    let mut found: Vec<Program> = Vec::new();
    let mut add = |p: Program| {
        let same = |q: &Program| q.name.eq_ignore_ascii_case(&p.name) && (q.folder.eq_ignore_ascii_case(&p.folder) || q.folder.is_empty() || p.folder.is_empty());
        match found.iter_mut().find(|q| same(q)) {
            Some(q) if q.folder.is_empty() => q.folder = p.folder,
            Some(_) => {}
            None => found.push(p),
        }
    };
    for path in [LIST.to_string(), format!(r"WOW6432Node\{LIST}")] {
        let keys = win.software.key(&path).map(|k| k.keys()).unwrap_or_default();
        keys.iter().filter_map(|k| read_entry(win, k, None)).for_each(&mut add);
    }
    for person in people {
        let Some(own) = person.registry() else { continue };
        for path in [format!(r"Software\{LIST}"), format!(r"Software\WOW6432Node\{LIST}")] {
            let keys = own.key(&path).map(|k| k.keys()).unwrap_or_default();
            keys.iter().filter_map(|k| read_entry(win, k, Some(person))).for_each(&mut add);
        }
    }

    // Each menu entry goes to the program whose folder it opens, the innermost one.
    let mut left = Vec::new();
    for entry in menu(win, people) {
        match found.iter_mut().filter(|p| is_in(&entry.opens.file, &p.folder)).max_by_key(|p| p.folder.len()) {
            Some(p) => p.opens.push(entry.opens),
            None => left.push(entry),
        }
    }
    // The one that is called like its folder comes first: of PuTTY's four programs that is PuTTY.
    let last = |folder: &str| plain(folder.rsplit('\\').next().unwrap_or_default());
    left.sort_by_key(|e| plain(&e.opens.name) != last(&home_of(Some(win), &e.opens.file)));
    for entry in left {
        let file = &entry.opens.file;
        if let Some(p) = found.iter_mut().filter(|p| is_in(file, &p.folder)).max_by_key(|p| p.folder.len()) {
            p.opens.push(entry.opens);
            continue;
        }
        // Many installers do not tell Windows where they put it. The name does.
        let called = plain(&entry.opens.name);
        let alike = |p: &&mut Program| p.folder.is_empty() && !called.is_empty() && plain(&p.name).starts_with(&called);
        let folder = home_of(Some(win), file);
        let folder = if is_shared(&folder) { String::new() } else { folder };
        if let Some(p) = found.iter_mut().find(alike) {
            p.folder = folder;
            p.opens.push(entry.opens);
        } else {
            // Unpacked by hand: Windows does not know it at all.
            let folder = if folder.is_empty() { file.clone() } else { folder };
            found.push(Program {
                name: entry.opens.name.clone(),
                version: String::new(),
                publisher: String::new(),
                folder,
                bytes: 0,
                only_for: entry.only_for,
                opens: vec![entry.opens],
                verdict: Verdict::CanBeTried,
                slug: String::new(),
            });
        }
    }

    for p in &mut found {
        if !p.folder.is_empty() {
            p.bytes = win.real(&p.folder).map(|f| crate::files::amount(&f).bytes).unwrap_or(0);
        }
        let own_drivers = if p.folder.is_empty() { Vec::new() } else { drivers(win, &p.folder) };
        p.verdict = verdict::of(&p.name, &p.publisher, &own_drivers);
        if p.verdict == Verdict::CanBeTried && p.opens.is_empty() {
            p.opens.extend(main_file(win, p));
        }
        if p.verdict == Verdict::CanBeTried && p.opens.is_empty() {
            p.verdict = Verdict::NotNeeded { why: "It has no window of its own. Other programs used it.".into() };
        }
    }
    for app in store_apps(win) {
        if !found.iter().any(|p| plain(&p.name) == plain(&app.name)) {
            found.push(app);
        }
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    for n in 0..found.len() {
        let slug = sanitize_winapp_slug(&plain(&found[n].name));
        let names = std::iter::once(slug.clone()).chain((2..).map(|k| format!("{slug}-{k}")));
        found[n].slug = names.into_iter().find(|s| !found[..n].iter().any(|p| p.slug == *s)).unwrap_or_default();
    }
    found
}

/// For programs without any menu entry: the one file named like the program, or the only one there is.
fn main_file(win: &Windows, p: &Program) -> Option<Opens> {
    let folder = win.real(&p.folder).filter(|f| f.is_dir())?;
    let files: Vec<String> = fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_lowercase().ends_with(".exe") && !ultima_winbox::programs::is_side_thing(n))
        .collect();
    let name = plain(&p.name);
    let stem = |f: &String| plain(&f[..f.len() - 4]);
    let file = match files.as_slice() {
        [only] => only,
        many => many.iter().find(|f| !stem(f).is_empty() && (name.starts_with(&stem(f)) || stem(f).starts_with(&name)))?,
    };
    Some(Opens { name: p.name.clone(), file: format!("{}\\{file}", p.folder), arguments: String::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_folder_in_commands() {
        assert_eq!(file_in("\"C:\\Program Files\\X\\un.exe\" /S").as_deref(), Some(r"C:\Program Files\X\un.exe"));
        assert_eq!(file_in(r"C:\Program Files\X\x.exe,0").as_deref(), Some(r"C:\Program Files\X\x.exe"));
        assert_eq!(file_in(r"MsiExec.exe /X{123}"), None);
        assert_eq!(home_of(None, r"C:\Program Files\X\bin\deep\x.exe"), r"C:\Program Files\X");
        assert_eq!(home_of(None, r"C:\Program Files\x.exe"), "");
        assert_eq!(home_of(None, r"D:\Tools\X\bin\x.exe"), r"D:\Tools\X");
        assert!(is_shared(r"C:\Program Files") && is_shared("C:") && is_shared(r"C:\Windows\System32"));
        assert!(!is_shared(r"C:\Program Files\X") && !is_shared(r"C:\Users\Anna\AppData\Local\Programs\X"));
        assert!(is_shared(r"C:\Users\Anna\Desktop") && is_shared(r"C:\Users\Anna\AppData\Local\Programs"));
    }

    #[test]
    fn names_without_versions() {
        assert_eq!(plain("Notepad++ (64-bit x64)"), "notepad");
        assert_eq!(plain("Paint Shop 12.3"), "paintshop");
        assert_eq!(spaced("SpotifyMusic"), "Spotify Music");
    }
}
