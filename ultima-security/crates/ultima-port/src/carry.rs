//! Makes a box for a program that is installed in Windows, so that it runs in ProtOS. Its folder stays on
//! the Windows partition and is only read. Its settings and its part of the registry are copied.

use crate::files::Person;
use crate::hive::{Hive, Key, Value, TEXT};
use crate::programs::{plain, Program};
use crate::windows::{is_in, special, tidy, Windows};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_winbox::programs::{prefix_dir, prepare_prefix, FromWindows, FROM_WINDOWS};

/// Settings larger than this are data of another kind, and copying them would take the person by surprise.
const LARGEST_SETTINGS: u64 = 3 << 30;
const DEEPEST: usize = 40;

/// Names of companies without the words all of them have.
fn maker(publisher: &str) -> String {
    let usual = ["inc", "inc.", "llc", "ltd", "ltd.", "gmbh", "corporation", "corp", "corp.", "co.", "company", "team", "software", "the", "ag", "s.r.o.", "a.s.", "limited", "foundation"];
    let words: Vec<&str> = publisher.split([' ', ',']).filter(|w| !w.is_empty() && !usual.contains(&w.to_lowercase().as_str())).collect();
    plain(&words.join(" "))
}

/// Does this name of a folder or key belong to the program?
struct Names {
    program: String,
    maker: String,
}

#[derive(PartialEq)]
enum Belongs {
    No,
    ToTheProgram,
    ToTheMaker,
}

impl Names {
    fn of(p: &Program) -> Self {
        Self { program: plain(&p.name), maker: maker(&p.publisher) }
    }

    fn check(&self, name: &str) -> Belongs {
        const TOO_COMMON: [&str; 6] = ["microsoft", "windows", "google", "common", "packages", "programs"];
        let name = plain(name);
        if name.len() < 3 || TOO_COMMON.contains(&name.as_str()) {
            Belongs::No
        } else if name == self.program || (name.len() > 4 && self.program.starts_with(&name)) {
            Belongs::ToTheProgram
        } else if name == self.maker {
            Belongs::ToTheMaker
        } else {
            Belongs::No
        }
    }
}

// --------------------------------------------------------------------------- the registry

/// A path in the registry, and what to take from there.
type Parts<'a> = BTreeMap<String, Key<'a>>;

fn names_folder(key: &Key<'_>, folder: &str) -> bool {
    key.values().iter().filter_map(Value::text).any(|t| {
        let t = tidy(t.trim_start_matches('"'));
        is_in(&t, folder) || t.get(..folder.len()).is_some_and(|s| s.eq_ignore_ascii_case(folder)) && t[folder.len()..].starts_with(['"', ' '])
    })
}

/// The keys below `Software` that belong to the program. `base` is their path for people.
fn own_keys<'a>(software: Key<'a>, base: &str, names: &Names, folder: &str, found: &mut Parts<'a>) {
    for key in software.keys() {
        let name = key.name();
        let path = format!("{base}\\{name}");
        match names.check(&name) {
            Belongs::ToTheProgram => {
                found.insert(path, key);
            }
            Belongs::ToTheMaker => {
                // A maker of many programs: only this one, if it has a key of its own.
                let own: Vec<_> = key.keys().into_iter().filter(|k| names.check(&k.name()) == Belongs::ToTheProgram).collect();
                if own.is_empty() {
                    found.insert(path, key);
                } else {
                    found.extend(own.into_iter().map(|k| (format!("{path}\\{}", k.name()), k)));
                }
            }
            Belongs::No => {}
        }
    }
    if let Some(list) = software.key(r"Microsoft\Windows\CurrentVersion\App Paths") {
        for key in list.keys().into_iter().filter(|k| names_folder(k, folder)) {
            found.insert(format!(r"{base}\Microsoft\Windows\CurrentVersion\App Paths\{}", key.name()), key);
        }
    }
    // Parts the program has registered for itself: without them many do not start.
    let Some(classes) = software.key("Classes") else { return };
    let base = format!(r"{base}\Classes");
    let mut kinds: Vec<String> = Vec::new();
    for bits in ["", r"WOW6432Node\"] {
        for key in classes.key(&format!("{bits}CLSID")).map(|k| k.keys()).unwrap_or_default() {
            let server = |n: &str| key.key(n).is_some_and(|k| names_folder(&k, folder));
            if server("InprocServer32") || server("LocalServer32") {
                kinds.extend(["ProgID", "VersionIndependentProgID"].iter().filter_map(|n| key.key(n)?.text("")));
                found.insert(format!(r"{base}\{bits}CLSID\{}", key.name()), key);
            }
        }
    }
    for key in classes.key("TypeLib").map(|k| k.keys()).unwrap_or_default() {
        if mentions(&key, folder, 0) {
            found.insert(format!(r"{base}\TypeLib\{}", key.name()), key);
        }
    }
    for kind in kinds {
        if let Some(key) = classes.key(&kind) {
            found.insert(format!(r"{base}\{kind}"), key);
        }
    }
}

fn mentions(key: &Key<'_>, folder: &str, deep: usize) -> bool {
    names_folder(key, folder) || deep < 5 && key.keys().iter().any(|k| mentions(k, folder, deep + 1))
}

fn quoted(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn write_key(path: &str, key: &Key<'_>, deep: usize, out: &mut String) {
    let _ = writeln!(out, "\r\n[{path}]\r");
    for value in key.values() {
        let name = if value.name.is_empty() { "@".into() } else { format!("\"{}\"", quoted(&value.name)) };
        if value.name.contains(['\r', '\n']) {
            continue;
        }
        let line = match (value.kind, value.text(), value.number()) {
            (TEXT, Some(t), _) if !t.contains(|c: char| c.is_control()) => format!("\"{}\"", quoted(&t)),
            (_, _, Some(n)) => format!("dword:{n:08x}"),
            (kind, ..) => {
                let bytes: Vec<String> = value.data.iter().map(|b| format!("{b:02x}")).collect();
                let kind = if kind == 3 { "hex".into() } else { format!("hex({kind:x})") };
                format!("{kind}:{}", bytes.join(","))
            }
        };
        let _ = writeln!(out, "{name}={line}\r");
    }
    if deep < DEEPEST {
        for k in key.keys() {
            write_key(&format!("{path}\\{}", k.name()), &k, deep + 1, out);
        }
    }
}

/// The program's part of the registry as the text Windows itself uses for this (`.reg`).
pub fn registry(win: &Windows, own: Option<&Hive>, p: &Program) -> Option<String> {
    let names = Names::of(p);
    let mut parts = Parts::new();
    let machine = r"HKEY_LOCAL_MACHINE\Software";
    own_keys(win.software.root(), machine, &names, &p.folder, &mut parts);
    if let Some(old) = win.software.key("WOW6432Node") {
        own_keys(old, &format!(r"{machine}\WOW6432Node"), &names, &p.folder, &mut parts);
    }
    if let Some(software) = own.and_then(|h| h.key("Software")) {
        own_keys(software, r"HKEY_CURRENT_USER\Software", &names, &p.folder, &mut parts);
    }
    if parts.is_empty() {
        return None;
    }
    let mut out = String::from("Windows Registry Editor Version 5.00\r\n");
    parts.iter().for_each(|(path, key)| write_key(path, key, 0, &mut out));
    Some(out)
}

// ------------------------------------------------------------------------------ the files

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub files: u64,
    pub bytes: u64,
    /// Could not be read, are only online, or encrypted by Windows.
    pub left_out: Vec<PathBuf>,
}

/// Made anew by every program, and often larger than everything else.
fn is_cache(name: &str) -> bool {
    let n = name.to_lowercase();
    ["cache", "caches", "code cache", "gpucache", "dawncache", "shadercache", "crashpad", "crash reports", "temp", "tmp"].contains(&n.as_str())
}

fn copy_tree(from: &Path, to: &Path, deep: usize, done: &mut Copied) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let Ok(entries) = fs::read_dir(from) else {
        done.left_out.push(from.into());
        return Ok(());
    };
    for e in entries.flatten() {
        let (path, target) = (e.path(), to.join(e.file_name()));
        let Ok(meta) = path.symlink_metadata() else {
            done.left_out.push(path);
            continue;
        };
        if meta.is_dir() {
            if deep < DEEPEST && !is_cache(&e.file_name().to_string_lossy()) {
                copy_tree(&path, &target, deep + 1, done)?;
            }
        } else if meta.is_file() {
            if special(&path, &meta).is_some() {
                done.left_out.push(path);
                continue;
            }
            // Opened first: a file that cannot be read is left out, a full disk stops everything.
            let Ok(mut source) = fs::File::open(&path) else {
                done.left_out.push(path);
                continue;
            };
            let mut file = fs::File::create(&target)?;
            done.bytes += io::copy(&mut source, &mut file)?;
            done.files += 1;
            if let Ok(when) = meta.modified() {
                let _ = file.set_modified(when);
            }
        }
    }
    Ok(())
}

/// Where a path of Windows is inside the box. The person's folder is called as they are in ProtOS.
fn in_box(app_root: &Path, windows_path: &str, home: Option<&str>, user: &str) -> Option<PathBuf> {
    let path = tidy(windows_path);
    let prefix = prefix_dir(app_root);
    let join = |start: PathBuf, rest: &str| rest.split('\\').filter(|p| !p.is_empty()).fold(start, |all, p| all.join(p));
    if let Some(home) = home.filter(|h| is_in(&path, h)) {
        return Some(join(prefix.join("drive_c/users").join(user), &path[home.len()..]));
    }
    let (drive, rest) = path.split_once(':')?;
    let letter = drive.to_lowercase();
    (letter.len() == 1 && letter.chars().all(|c| c.is_ascii_lowercase())).then(|| join(prefix.join(format!("drive_{letter}")), rest))
}

/// The folders with the settings of the program.
fn settings(win: &Windows, person: Option<&Person>, p: &Program) -> Vec<String> {
    let names = Names::of(p);
    let mut bases = vec![r"C:\ProgramData".to_string()];
    if let Some(person) = person {
        bases.extend(["Roaming", "Local", "LocalLow"].iter().map(|n| format!(r"{}\AppData\{n}", person.home)));
    }
    let folders = |path: &str| {
        let mut all: Vec<String> = win
            .real(path)
            .and_then(|r| fs::read_dir(r).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        all.sort();
        all
    };
    let mut found = Vec::new();
    for base in bases {
        for name in folders(&base) {
            let path = format!("{base}\\{name}");
            match names.check(&name) {
                Belongs::ToTheProgram => found.push(path),
                Belongs::ToTheMaker => {
                    let own: Vec<_> = folders(&path).into_iter().filter(|n| names.check(n) == Belongs::ToTheProgram).collect();
                    if own.is_empty() {
                        found.push(path);
                    } else {
                        found.extend(own.into_iter().map(|n| format!("{path}\\{n}")));
                    }
                }
                Belongs::No => {}
            }
        }
    }
    found.retain(|f| !is_in(f, &p.folder) && !is_in(&p.folder, f));
    found
}

/// Programs that update themselves are opened by their updater. The program is in the newest `app-…` folder.
fn without_updater(win: &Windows, file: &str, arguments: &str) -> String {
    let Some(name) = arguments.split("--processStart").nth(1).map(|a| a.trim_start_matches([' ', '=']).trim_start_matches('"')) else {
        return file.into();
    };
    let name = name.split(['"', ',']).next().unwrap_or_default().trim();
    let Some((folder, _)) = file.rsplit_once('\\') else { return file.into() };
    let number = |n: &str| n.trim_start_matches("app-").split('.').map(|p| p.parse().unwrap_or(0)).collect::<Vec<u32>>();
    let newest = win
        .real(folder)
        .and_then(|r| fs::read_dir(r).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(name).is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("app-"))
        .max_by_key(|n| number(n));
    newest.map_or_else(|| file.into(), |n| format!("{folder}\\{n}\\{name}"))
}

/// Prepares the box. The first start of the box (`ultima-winbox adopt`) does the rest.
pub fn prepare(win: &Windows, people: &[Person], p: &Program, app_root: &Path, user: &str) -> Result<Copied, String> {
    if p.opens.is_empty() || p.folder.is_empty() {
        return Err(format!("It is not clear how {} is opened.", p.name));
    }
    let person = match &p.only_for {
        Some(name) => people.iter().find(|q| q.name == *name),
        // For everybody: with the settings of whoever has used it.
        None => people.iter().find(|q| settings(win, Some(q), p).iter().any(|f| is_in(f, &q.home))).or(people.first()),
    };
    let home = person.map(|q| q.home.as_str());
    let failed = |e: io::Error| format!("The PC could not make room for {}: {e}", p.name);
    let source = win.real(&p.folder).ok_or_else(|| format!("The folder of {} is not there any more.", p.name))?;
    let target = in_box(app_root, &p.folder, home, user).ok_or("The program is in a place that cannot be used.")?;

    prepare_prefix(app_root).map_err(failed)?;
    let own_folder = prefix_dir(app_root).join("drive_c/users").join(user);
    fs::create_dir_all(&own_folder).map_err(failed)?;
    #[cfg(unix)]
    {
        // Settings are full of paths like C:\Users\Anna.
        if let Some(name) = home.and_then(|h| h.rsplit('\\').next()).filter(|n| !n.eq_ignore_ascii_case(user)) {
            let at = own_folder.with_file_name(name);
            if at.symlink_metadata().is_err() {
                std::os::unix::fs::symlink(user, at).map_err(failed)?;
            }
        }
        if let Some(letter) = p.folder.chars().next().map(|c| c.to_ascii_lowercase()).filter(|c| *c != 'c') {
            let at = prefix_dir(app_root).join(format!("dosdevices/{letter}:"));
            if at.symlink_metadata().is_err() {
                std::os::unix::fs::symlink(format!("../drive_{letter}"), at).map_err(failed)?;
            }
        }
    }

    let mut done = Copied::default();
    let writes_there = home.is_some_and(|h| is_in(&p.folder, h)) || !is_in(&p.folder, r"C:\Program Files") && !is_in(&p.folder, r"C:\Program Files (x86)");
    let mut folders = Vec::new();
    if source.is_file() {
        fs::create_dir_all(target.parent().unwrap_or(app_root)).map_err(failed)?;
        done.bytes += fs::copy(&source, &target).map_err(failed)?;
        done.files += 1;
    } else if writes_there {
        copy_tree(&source, &target, 0, &mut done).map_err(failed)?;
    } else {
        fs::create_dir_all(&target).map_err(failed)?;
        folders.push(FromWindows { from: source, to: target });
    }
    fs::write(app_root.join(FROM_WINDOWS), serde_json::to_string_pretty(&folders).unwrap_or_default()).map_err(failed)?;

    for folder in settings(win, person, p) {
        if let (Some(from), Some(to)) = (win.real(&folder), in_box(app_root, &folder, home, user)) {
            if crate::files::amount(&from).bytes <= LARGEST_SETTINGS {
                copy_tree(&from, &to, 0, &mut done).map_err(failed)?;
            } else {
                done.left_out.push(from);
            }
        }
    }
    let own = person.and_then(Person::registry);
    if let Some(text) = registry(win, own.as_ref(), p) {
        // Windows' own form: two bytes per letter, with a mark at the beginning.
        let bytes: Vec<u8> = std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        fs::write(prefix_dir(app_root).join("drive_c/from-windows.reg"), bytes).map_err(failed)?;
    }

    // Entries with their own arguments open the same program in another way. The plain one is enough.
    let mut opens: Vec<ultima_winbox::programs::Program> = Vec::new();
    let mut entries: Vec<_> = p.opens.iter().collect();
    entries.sort_by_key(|o| !o.arguments.is_empty());
    for o in entries {
        let file = without_updater(win, &o.file, &o.arguments);
        if !opens.iter().any(|q| q.windows_path.eq_ignore_ascii_case(&file)) {
            let class = file.rsplit('\\').next().map(str::to_lowercase);
            opens.push(ultima_winbox::programs::Program { name: o.name.clone(), windows_path: file, icon: None, window_class: class });
        }
    }
    ultima_winbox::programs::save(app_root, &opens).map_err(failed)?;
    Ok(done)
}
