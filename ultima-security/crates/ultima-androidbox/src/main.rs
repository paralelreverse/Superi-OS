//! `ultima-androidbox`: installs and opens Android apps.
//!
//! - `look <file.apk>`: what is this? Prints JSON, and keeps what it unpacked in the folder `at`.
//! - `install <at> <file.apk> [--network] [--files]`: puts it into the start menu. Prints JSON.
//! - `forget <at>`: it will not be installed.
//! - `run <package> [files...]`
//! - `refresh`: gets the list of free apps for the Store. Prints JSON.
//! - `get <package>`: installs or updates an app from that list. Prints JSON lines, first how far it is.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use ultima_androidbox::apps::{self, Info};
use ultima_androidbox::catalog::{self, Desk};
use ultima_androidbox::sandbox::{self, Host, Shares, DATA, FILES, SYSTEM};
use ultima_security_core::android::Catalog;
use ultima_security_core::policy::{AppPermissionPolicy, AppRuntimeKind, StoragePreset};
use ultima_security_core::validate::is_valid_android_package;

/// Files that somebody opens with an app are copied to here, as the app sees it.
const OPENED: &str = "Opened";
const ENDINGS: [&str; 5] = ["apk", "xapk", "apks", "apkm", "aab"];

fn data_home() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn folder(name: &str) -> Option<PathBuf> {
    match name {
        "Documents" => dirs::document_dir(),
        "Downloads" => dirs::download_dir(),
        "Music" => dirs::audio_dir(),
        "Pictures" => dirs::picture_dir(),
        "Videos" => dirs::video_dir(),
        _ => None,
    }
}

fn unit(package: &str) -> String {
    format!("app-ultima-android-{package}.scope")
}

fn is_open(package: &str) -> bool {
    Command::new("systemctl").args(["--user", "is-active", "--quiet", &unit(package)]).status().is_ok_and(|s| s.success())
}

// --------------------------------------------------------------------------- installing

/// Let `ultima-android` look into the APK that lies in this phone, and read what it says.
fn learn(data: &Path, guest: &str) -> Result<Info, String> {
    let known = data.join("data/system/box/info");
    let _ = fs::remove_file(&known);
    let policy = AppPermissionPolicy::default_hardened("android:look", AppRuntimeKind::Android);
    let inner: Vec<String> = [&format!("{SYSTEM}/ultima-android"), "--sys", &format!("{SYSTEM}/image"), "--data", DATA, "--no-adb", "--size", "1080x1920", "--dpi", "480", "--script", &format!("learn {guest}")]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let args = sandbox::bwrap(data, &policy, &Vec::new(), &Host::from_env(), false, &language(), &inner);
    let out = Command::new("timeout").arg("150").arg("bwrap").args(&args).stdin(Stdio::null()).output().map_err(|e| format!("Android apps cannot be started: {e}"))?;
    match fs::read_to_string(&known) {
        Ok(text) => Info::parse(&text),
        Err(_) => {
            let _ = std::io::stderr().write_all(&out.stderr);
            Err("This file could not be read. It may be damaged.".into())
        }
    }
}

fn ending(file: &Path) -> Result<String, String> {
    let e = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match e.as_str() {
        "aab" => Err("This is a file for makers of apps, not the app itself. Look for its APK.".into()),
        e if ENDINGS.contains(&e) => Ok(e.to_string()),
        _ => Err("This is no Android app.".into()),
    }
}

/// Copies the file into the phone and gives its name there. On btrfs that takes no room and no time.
fn put(file: &Path, data: &Path) -> Result<String, String> {
    let e = ending(file)?;
    let to = data.join("data/app");
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let name = format!("app{now}.{e}");
    let done = Command::new("cp").args(["--reflink=auto", "--"]).arg(file).arg(to.join(&name)).env("LC_ALL", "C").output().map_err(|e| e.to_string())?;
    if done.status.success() {
        return Ok(format!("/data/app/{name}"));
    }
    let why = String::from_utf8_lossy(&done.stderr);
    eprint!("{why}");
    Err(if why.contains("No space left") || why.contains("quota") { "There is not enough room on this PC." } else { "The file cannot be read." }.into())
}

/// A folder that `look` has made, and nothing else.
fn looked(at: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(at);
    let ours = p.parent() == Some(&apps::root(&data_home())) && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(".new-")) && p.components().all(|c| c != Component::ParentDir);
    if ours { Ok(p) } else { Err("Look at the file first.".into()) }
}

fn look(file: &str) -> Result<serde_json::Value, String> {
    let file = fs::canonicalize(file).map_err(|_| "The file cannot be read.".to_string())?;
    ending(&file)?;
    let root = apps::root(&data_home());
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    // What nobody has decided about since yesterday
    for old in fs::read_dir(&root).into_iter().flatten().flatten() {
        let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if old.file_name().to_string_lossy().starts_with(".new-") && age.is_some_and(|a| a > Duration::from_secs(86400)) {
            let _ = fs::remove_dir_all(old.path());
        }
    }
    let at = root.join(format!(".new-{}", std::process::id()));
    let result = put(&file, &at.join("data")).and_then(|guest| learn(&at.join("data"), &guest));
    let info = match result {
        Ok(i) => i,
        Err(e) => {
            let _ = fs::remove_dir_all(&at);
            return Err(e);
        }
    };
    let old = Info::load(&root.join(&info.package)).ok();
    if let Some(old) = &old {
        let why = if !info.same_maker(old) {
            Some(format!("This {} was made by somebody else than the one that is installed. To use it, remove the installed one first.", info.name))
        } else if info.code < old.code {
            Some(format!("A newer version of {} is installed already.", info.name))
        } else {
            None
        };
        if let Some(why) = why {
            let _ = fs::remove_dir_all(&at);
            return Err(why);
        }
    }
    Ok(serde_json::json!({
        "ok": true, "at": at, "package": info.package, "name": info.name, "version": info.version,
        "installed": old.map(|o| o.version), "icon": at.join("data/data/system/box/icon.png"),
        "wants_internet": info.wants_internet(), "wants_files": info.wants_files(),
        "can_open": !info.start.is_empty(),
    }))
}

fn install(args: &[String]) -> Result<Info, String> {
    let (Some(at), Some(file)) = (args.first(), args.get(1)) else {
        return Err("Usage: ultima-androidbox install <at> <file> [--network] [--files]".into());
    };
    let at = looked(at)?;
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let new = Info::load(&at)?;
    let root = apps::root(&data_home()).join(&new.package);
    let is_new = !root.exists();
    let done = if is_new {
        fs::rename(&at, &root).map_err(|e| e.to_string()).map(|()| new)
    } else {
        if is_open(&new.package) {
            return Err(format!("{} is open. Close it first.", new.name));
        }
        let data = root.join("data");
        let file = fs::canonicalize(file).map_err(|_| "The file cannot be read.".to_string())?;
        let kept = fs::read(data.join("data/system/box/info")).ok();
        let guest = put(&file, &data)?;
        let r = learn(&data, &guest);
        if let (Err(_), Some(kept)) = (&r, kept) {
            let _ = fs::remove_file(data.join(guest.trim_start_matches('/')));
            let _ = fs::write(data.join("data/system/box/info"), kept);
        }
        let _ = fs::remove_dir_all(&at);
        r
    }?;
    // The rules of an app that was there before stay as they are.
    if policy_of(&done.package).is_none() {
        let mut p = AppPermissionPolicy::default_hardened(format!("android:{}", done.package), AppRuntimeKind::Android);
        p.network_enabled = has("--network");
        p.storage_preset = if has("--files") { StoragePreset::FullHome } else { StoragePreset::NoFiles };
        p.display_name = Some(done.name.clone());
        let rules = serde_json::to_string(&p).unwrap_or_default();
        let _ = Command::new("busctl")
            .args(["--user", "--quiet", "call", "org.ultima.Secpak", "/org/ultima/Secpak", "org.ultima.Secpak", "ApplyPolicyJson", "ss", "", &rules])
            .status();
    }
    apps::publish(&data_home(), &done).map_err(|e| format!("The menu entry could not be made: {e}"))?;
    Ok(done)
}

// ---------------------------------------------------------------------- from the Store

fn cache_home() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// Downloads an app from the list and installs it, or puts its newer version over the old one.
fn get(package: &str) -> Result<Info, String> {
    let list = Catalog::load(&data_home()).ok_or("The list of Android apps is not there yet.")?;
    let app = list.apps.into_iter().find(|a| a.package == package).ok_or("This app is not in the list.")?;
    if is_open(package) {
        return Err(format!("{} is open. Close it first.", app.name));
    }
    let say = |part: f64| {
        println!("{}", serde_json::json!({"progress": (part.clamp(0.0, 1.0) * 1000.0).round() / 1000.0}));
        let _ = std::io::stdout().flush();
    };
    let desk = Desk::new(&cache_home())?;
    // Most of the time goes into the download; what comes then is about the same for every app.
    let file = catalog::download(&app, &desk, |part| say(part * 0.8))?;
    say(0.8);
    let found = look(&file.to_string_lossy())?;
    let at = found["at"].as_str().unwrap_or_default().to_string();
    let is_it = Info::load(Path::new(&at)).is_ok_and(|i| i.package == app.package && i.signed.iter().any(|s| app.signed.contains(s)));
    if !is_it {
        let _ = looked(&at).map(fs::remove_dir_all);
        return Err("This is not the app that the list promised. It was not installed.".into());
    }
    say(0.9);
    let mut args = vec![at.clone(), file.to_string_lossy().into_owned()];
    if app.internet {
        args.push("--network".into());
    }
    let done = install(&args);
    if done.is_err() {
        let _ = looked(&at).map(fs::remove_dir_all);
    }
    done
}

// ------------------------------------------------------------------------------ opening

fn policy_of(package: &str) -> Option<AppPermissionPolicy> {
    let file = dirs::data_local_dir()?.join("ultima/security/policies.json");
    let all: BTreeMap<String, AppPermissionPolicy> = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    all.get(&format!("android:{package}")).cloned()
}

fn language() -> Vec<(String, String)> {
    std::env::vars().filter(|(k, _)| k == "LANG" || k == "LANGUAGE" || k.starts_with("LC_")).collect()
}

/// A file of the person that the app has got a copy of.
struct Lent {
    mine: PathBuf,
    copy: PathBuf,
    then: Option<SystemTime>,
}

fn changed(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl Lent {
    /// Has the app saved it? Then it is saved for the person, too.
    fn back(&mut self) {
        let now = changed(&self.copy);
        // Something that is still being written is looked at once more later.
        let settled = now.and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_millis(1500));
        if now != self.then && settled {
            if fs::copy(&self.copy, &self.mine).is_err() {
                eprintln!("ultima-androidbox: {} could not be saved", self.mine.display());
            }
            self.then = now;
        }
    }
}

/// A short name for a folder of the person, always the same one
fn drawer(folder: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let sum = folder.as_os_str().as_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    format!("{sum:016x}")
}

/// What the app calls this file. It either sees the folder, or gets a copy.
fn show(file: &str, data: &Path, shares: &Shares) -> Result<(String, Option<Lent>), String> {
    let file = fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
    for (name, folder, _) in shares {
        if let Ok(rest) = fs::canonicalize(folder).and_then(|f| file.strip_prefix(f).map(Path::to_path_buf).map_err(std::io::Error::other)) {
            return Ok((format!("/sdcard/Computer/{name}/{}", rest.to_string_lossy()), None));
        }
    }
    let name = file.file_name().ok_or("no file")?.to_string_lossy().into_owned();
    if !file.is_file() {
        return Err(format!("{name} is no file."));
    }
    // Two files may have the same name, so each folder of the person has one of its own there.
    let from = drawer(file.parent().unwrap_or(Path::new("/")));
    let to = data.join("storage/emulated/0").join(OPENED).join(&from);
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let copy = to.join(&name);
    let guest = format!("/sdcard/{OPENED}/{from}/{name}");
    // Opened once more: what the app has just saved must not be lost, and what is the same is left alone.
    if changed(&copy).is_some_and(|t| Some(t) > changed(&file)) {
        return Ok((guest, Some(Lent { mine: file, copy, then: None })));
    }
    if Command::new("cmp").arg("-s").arg("--").arg(&file).arg(&copy).status().is_ok_and(|s| s.success()) {
        let then = changed(&copy);
        return Ok((guest, Some(Lent { mine: file, copy, then })));
    }
    let ok = Command::new("cp").args(["--reflink=auto", "--"]).arg(&file).arg(&copy).status().is_ok_and(|s| s.success());
    if !ok {
        return Err(format!("{name} could not be handed to the app."));
    }
    // (now, not the time of the original: whatever the app does comes later)
    let then = changed(&copy);
    Ok((guest, Some(Lent { mine: file, copy, then })))
}

/// The app is open already: bring its window to the front.
fn raise(data: &Path, package: &str, files: &[String]) -> bool {
    let Ok(mut s) = UnixStream::connect(data.join("window.sock")) else { return false };
    let _ = Command::new("systemctl").args(["--user", "thaw", &unit(package)]).stderr(Stdio::null()).status();
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    let view: String = files.iter().map(|f| format!("view {f}\n")).collect();
    s.write_all(format!("raise {token}\n{view}").as_bytes()).is_ok()
}

fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut two: [RawFd; 2] = [-1; 2];
    if unsafe { libc::pipe2(two.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(two[0]), OwnedFd::from_raw_fd(two[1])) })
}

/// Not more than `most` times in `span`: an app that has gone mad, or wants to annoy, does not get far.
struct Few {
    most: usize,
    span: Duration,
    at: VecDeque<Instant>,
}

impl Few {
    fn new(most: usize, secs: u64) -> Self {
        Self { most, span: Duration::from_secs(secs), at: VecDeque::new() }
    }
    fn may(&mut self) -> bool {
        let now = Instant::now();
        while self.at.front().is_some_and(|t| now.duration_since(*t) > self.span) {
            self.at.pop_front();
        }
        let ok = self.at.len() < self.most;
        if ok {
            self.at.push_back(now);
        }
        ok
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Everything the app asks for from outside of its box comes as lines through a pipe.
struct Outside {
    info: Info,
    data: PathBuf,
    sound: OwnedFd,
    player: Option<Child>,
    notes: Few,
    pages: Few,
}

impl Outside {
    fn line(&mut self, line: &str) {
        let (what, more) = line.split_once(' ').unwrap_or((line, ""));
        match what {
            "sound" => self.play(more == "1"),
            "url" if (more.starts_with("https://") || more.starts_with("http://")) && self.pages.may() => {
                // Not a part of this app: the browser has to live on when the app is closed.
                let _ = Command::new("systemd-run").args(["--user", "--quiet", "--collect", "xdg-open", more]).status();
            }
            "note" if self.notes.may() => self.note(more),
            _ => {}
        }
    }

    fn note(&self, text: &str) {
        let (title, body) = text.split_once('\t').unwrap_or((text, ""));
        let id = apps::desktop_id(&self.info.package);
        let title = if title.trim().is_empty() { self.info.name.clone() } else { title.to_string() };
        let args = [format!("--app-name={}", self.info.name), format!("--icon={id}"), format!("--hint=string:desktop-entry:{id}"), "--action=default=Open".into(), "--".into(), title, escape(body)];
        let (data, package) = (self.data.clone(), self.info.package.clone());
        std::thread::spawn(move || {
            // It ends when the notification does, and says whether somebody has clicked on it.
            if let Ok(out) = Command::new("notify-send").args(&args).output() {
                if String::from_utf8_lossy(&out.stdout).trim() == "default" {
                    raise(&data, &package, &[]);
                }
            }
        });
    }

    fn play(&mut self, on: bool) {
        if let Some(mut old) = self.player.take() {
            if on && matches!(old.try_wait(), Ok(None)) {
                self.player = Some(old);
                return;
            }
            let _ = old.kill();
            let _ = old.wait();
        }
        if !on {
            return;
        }
        let Ok(from) = self.sound.try_clone() else { return };
        let id = apps::desktop_id(&self.info.package);
        self.player = Command::new("pacat")
            .args(["--playback", "--raw", "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=60"])
            .args([
                format!("--client-name={}", self.info.name),
                format!("--stream-name={}", self.info.name),
                format!("--property=application.id=android:{}", self.info.package),
                format!("--property=application.icon_name={id}"),
            ])
            .stdin(Stdio::from(from))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
    }
}

impl Drop for Outside {
    fn drop(&mut self) {
        self.play(false);
    }
}

fn run(package: &str, files: &[String]) -> Result<(), String> {
    if !is_valid_android_package(package) {
        return Err("There is no such app.".into());
    }
    let root = apps::root(&data_home()).join(package);
    let data = root.join("data");
    let info = Info::load(&root)?;
    let policy = policy_of(package).unwrap_or_else(|| {
        let mut p = AppPermissionPolicy::default_hardened(format!("android:{package}"), AppRuntimeKind::Android);
        p.network_enabled = false;
        p
    });
    let shares = sandbox::shares(&policy.storage_preset, &home(), folder);
    let mut seen = Vec::new();
    let mut lent = Vec::new();
    for f in files {
        let (guest, copy) = show(f, &data, &shares)?;
        seen.push(guest);
        lent.extend(copy);
    }
    if raise(&data, package, &seen) {
        // The one that has opened it does not know about these files, so this one waits for them.
        while !lent.is_empty() && is_open(package) {
            std::thread::sleep(Duration::from_secs(2));
            lent.iter_mut().for_each(Lent::back);
        }
        // Many apps save at the moment they are closed.
        if !lent.is_empty() {
            std::thread::sleep(Duration::from_millis(1600));
            lent.iter_mut().for_each(Lent::back);
        }
        return Ok(());
    }

    let id = apps::desktop_id(package);
    let program = format!("{SYSTEM}/ultima-android");
    let mut inner: Vec<String> = [&program, "--window", "--name", &info.name, "--id", &id, "--sys", &format!("{SYSTEM}/image"), "--data", DATA, "--no-adb"].iter().map(|s| (*s).to_string()).collect();
    if policy.network_enabled && !policy.network_never {
        inner.push("--net".into());
    }
    if !shares.is_empty() {
        inner.extend(["--share".into(), FILES.into()]);
    }
    if let Some(first) = seen.first() {
        inner.extend(["--view".into(), first.clone()]);
    }
    inner.extend(["--open".into(), info.file.clone()]);

    let (hear, tell) = pipe().map_err(|e| e.to_string())?;
    let (listen, sound) = pipe().map_err(|e| e.to_string())?;
    let mut env = language();
    env.extend(std::env::vars().filter(|(k, _)| k == "XDG_ACTIVATION_TOKEN" || k.starts_with("XCURSOR_") || k.starts_with("XKB_")));
    env.push(("ULTIMA_ANDROID_TELL".into(), tell.as_raw_fd().to_string()));
    env.push(("ULTIMA_ANDROID_SOUND".into(), sound.as_raw_fd().to_string()));
    let mut c = Command::new("systemd-run");
    c.args(["--user", "--scope", "--quiet", "--collect", &format!("--unit={}", unit(package)), "bwrap"]);
    c.args(sandbox::bwrap(&data, &policy, &shares, &Host::from_env(), true, &env, &inner));
    let (a, b) = (tell.as_raw_fd(), sound.as_raw_fd());
    {
        use std::os::unix::process::CommandExt;
        // Only these two stay open in the box.
        unsafe {
            c.pre_exec(move || {
                for f in [a, b] {
                    if libc::fcntl(f, libc::F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }
    let begun = Instant::now();
    let mut child = c.stdin(Stdio::null()).spawn().map_err(|e| format!("Android apps cannot be started: {e}"))?;
    drop((tell, sound));

    let mut outside = Outside { info: info.clone(), data: data.clone(), sound: listen, player: None, notes: Few::new(20, 60), pages: Few::new(5, 30) };
    let lent = Arc::new(Mutex::new(lent));
    let watch = lent.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        watch.lock().map(|mut l| l.iter_mut().for_each(Lent::back)).ok();
    });
    // This ends when nobody is left in the box who could say something.
    for line in BufReader::new(fs::File::from(hear)).split(b'\n').map_while(Result::ok) {
        outside.line(&String::from_utf8_lossy(&line));
    }
    drop(outside);
    let status = child.wait().map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_millis(1600));
    lent.lock().map(|mut l| l.iter_mut().for_each(Lent::back)).ok();
    if !status.success() && begun.elapsed() < Duration::from_secs(90) {
        return Err("It has stopped. Not every Android app works on a PC.".into());
    }
    Ok(())
}

fn print(result: Result<serde_json::Value, String>) -> ExitCode {
    let (line, code) = match result {
        Ok(v) => (v, ExitCode::SUCCESS),
        Err(message) => (serde_json::json!({"ok": false, "message": message}), ExitCode::FAILURE),
    };
    println!("{line}");
    code
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("look") if args.len() == 2 => print(look(&args[1])),
        Some("install") => print(install(&args[1..]).map(|i| serde_json::json!({"ok": true, "package": i.package, "name": i.name}))),
        Some("forget") if args.len() == 2 => {
            if let Ok(at) = looked(&args[1]) {
                let _ = fs::remove_dir_all(at);
            }
            ExitCode::SUCCESS
        }
        Some("refresh") => print(catalog::refresh(&data_home(), &cache_home()).map(|(apps, new)| serde_json::json!({"ok": true, "apps": apps, "new": new}))),
        Some("get") if args.len() == 2 => print(get(&args[1]).map(|i| serde_json::json!({"ok": true, "package": i.package, "name": i.name, "version": i.version}))),
        Some("run") if args.len() > 1 => match run(&args[1], &args[2..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("ultima-androidbox: {e}");
                // From the start menu nobody sees the line above.
                let name = Info::load(&apps::root(&data_home()).join(&args[1])).map_or_else(|_| "The app".to_string(), |i| i.name);
                let _ = Command::new("notify-send").args(["--app-name=Android apps", "--", &format!("{name} could not go on"), &e]).status();
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("Usage: ultima-androidbox look <file> | install <at> <file> [--network] [--files] | forget <at> | run <package> [files...] | refresh | get <package>");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_back_when_the_app_has_saved_them() {
        let dir = std::env::temp_dir().join(format!("ultima_lent_{}", std::process::id()));
        fs::create_dir_all(dir.join("Notes")).unwrap();
        fs::write(dir.join("a.txt"), "one").unwrap();
        let (guest, lent) = show(&dir.join("a.txt").to_string_lossy(), &dir.join("phone"), &Vec::new()).unwrap();
        assert!(guest.starts_with("/sdcard/Opened/") && guest.ends_with("/a.txt"), "{guest}");
        let mut lent = lent.unwrap();
        lent.back();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&lent.copy, "two").unwrap();
        lent.back();
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one");
        std::thread::sleep(Duration::from_millis(1600));
        lent.back();
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "two");
        // Another one of the same name is another file, and what the app has just saved survives a second opening.
        fs::create_dir_all(dir.join("Other")).unwrap();
        fs::write(dir.join("Other/a.txt"), "three").unwrap();
        let (_, other) = show(&dir.join("Other/a.txt").to_string_lossy(), &dir.join("phone"), &Vec::new()).unwrap();
        assert_ne!(other.unwrap().copy, lent.copy);
        fs::write(&lent.copy, "four").unwrap();
        let (_, again) = show(&dir.join("a.txt").to_string_lossy(), &dir.join("phone"), &Vec::new()).unwrap();
        assert_eq!(fs::read_to_string(&lent.copy).unwrap(), "four");
        std::thread::sleep(Duration::from_millis(1600));
        again.unwrap().back();
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "four");
        assert_eq!(fs::read_to_string(dir.join("Other/a.txt")).unwrap(), "three");
        // In a folder that the app may see there is no copy.
        fs::write(dir.join("Notes/b.txt"), "").unwrap();
        let (guest, lent) = show(&dir.join("Notes/b.txt").to_string_lossy(), &dir, &vec![("Documents".into(), dir.join("Notes"), false)]).unwrap();
        assert!(lent.is_none() && guest == "/sdcard/Computer/Documents/b.txt");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_few_and_only_ours() {
        let mut few = Few::new(2, 60);
        assert!(few.may() && few.may() && !few.may());
        assert!(looked("/home/x/Documents").is_err());
        assert!(looked(&apps::root(&data_home()).join(".new-1/..").to_string_lossy()).is_err());
        assert!(looked(&apps::root(&data_home()).join(".new-1").to_string_lossy()).is_ok());
        assert!(ending(Path::new("/x/A.APK")).is_ok() && ending(Path::new("/x/a.zip")).is_err());
    }
}
