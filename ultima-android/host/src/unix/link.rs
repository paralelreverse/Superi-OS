//! Who takes addresses with a name of their own, for the desktops of Linux: a .desktop file of this user, there as long as an answer may come.
use std::io::{Read, Write};
use std::os::unix::net::*;
use std::sync::Mutex;

const NAME: &str = "tinydroid-links.desktop";
fn folder() -> Option<String> { std::env::var("XDG_DATA_HOME").ok().filter(|x| x.starts_with('/')).or_else(|| std::env::var("HOME").ok().map(|h| format!("{h}/.local/share"))).map(|d| format!("{d}/applications")) }
fn ask(p: &str, a: &[&str]) -> Option<String> { let o = std::process::Command::new(p).args(a).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?; Some(String::from_utf8_lossy(&o.stdout).trim().to_string()) }
fn known() { if let Some(d) = folder() { ask("update-desktop-database", &[&d]); } }
/// Be the one for these names, all but those that somebody has already. Returns which.
pub fn claim(names: &[String], start: &[String]) -> Vec<String> {
    let Some(d) = folder() else { return vec![] };
    let l: Vec<String> = names.iter().filter(|n| ask("xdg-mime", &["query", "default", &format!("x-scheme-handler/{n}")]).map_or(true, |x| x.is_empty() || x == NAME)).cloned().collect();
    if l.is_empty() { return l; }
    let quote = |x: &String| format!("\"{}\"", x.chars().flat_map(|c| match c { '"' | '`' | '$' => vec!['\\', '\\', c], '\\' => vec!['\\'; 4], '%' => vec!['%', '%'], c => vec![c] }).collect::<String>());
    let t = format!("[Desktop Entry]\nType=Application\nName=Tinydroid\nNoDisplay=true\nExec={} --link %u\nMimeType={}\n", start.iter().map(quote).collect::<Vec<_>>().join(" "), l.iter().map(|n| format!("x-scheme-handler/{n};")).collect::<String>());
    if std::fs::create_dir_all(&d).and_then(|_| std::fs::write(format!("{d}/{NAME}"), t)).is_err() { return vec![]; }
    known();
    l
}
pub fn release(_names: &[String]) {
    // (the second one is what an older version has left)
    if let Some(d) = folder() { if [NAME, "tinydroid-tautan.desktop"].iter().filter(|n| std::fs::remove_file(format!("{d}/{n}")).is_ok()).count() > 0 { known(); } }
    if let Some((_, p)) = DOOR.lock().unwrap().take() { let _ = std::fs::remove_file(p); }
}
/// Where the next one knocks
static DOOR: Mutex<Option<(UnixListener, String)>> = Mutex::new(None);
fn place(data: &str) -> String { format!("{data}/data/system/schemes.s") }
/// Names of sockets are short, those of folders need not be: go through the open folder.
fn short<T>(data: &str, f: impl FnOnce(&str) -> std::io::Result<T>) -> Option<T> { use std::os::fd::AsRawFd; let d = std::fs::File::open(format!("{data}/data/system")).ok()?; f(&format!("/proc/self/fd/{}/schemes.s", d.as_raw_fd())).ok() }
pub fn listen(data: &str) {
    let mut d = DOOR.lock().unwrap();
    if d.is_some() { return; }
    let _ = std::fs::remove_file(place(data));
    // nobody but this user may knock
    let old = unsafe { libc::umask(0o177) };
    let l = short(data, |p| UnixListener::bind(p));
    unsafe { libc::umask(old); }
    if let Some(l) = l { let _ = l.set_nonblocking(true); *d = Some((l, place(data))); }
}
/// Has somebody brought an address?
pub fn come() -> Option<String> {
    let d = DOOR.lock().unwrap();
    let (mut s, _) = d.as_ref()?.0.accept().ok()?;
    let _ = (s.set_nonblocking(false), s.set_read_timeout(Some(std::time::Duration::from_millis(300))));
    let mut b = vec![];
    let _ = (&mut s).take(9000).read_to_end(&mut b);
    let _ = s.write_all(b"ok");
    String::from_utf8(b).ok()
}
/// Bring one to the Tinydroid that has this folder. False: there is none.
pub fn send(data: &str, u: &str) -> bool {
    let Some(mut s) = short(data, |p| UnixStream::connect(p)) else { return false };
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let mut b = [0u8; 2];
    s.write_all(u.as_bytes()).and_then(|_| s.shutdown(std::net::Shutdown::Write)).and_then(|_| s.read_exact(&mut b)).is_ok()
}
