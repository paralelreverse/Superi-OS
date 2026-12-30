//! What only somebody outside of the box may do for the app: open a page in the browser, show a notification, play sound. In ProtOS the program that has made the box (ultima-androidbox)
//! listens at a pipe; without it, in a test, the tools of the desktop are called from here. (ProtOS)
use std::io::Write;
use std::os::fd::FromRawFd;
use std::sync::OnceLock;

fn pipe(var: &str) -> Option<std::fs::File> { let n: i32 = std::env::var(var).ok()?.parse().ok()?; (n > 2 && unsafe { libc::fcntl(n, libc::F_GETFD) } >= 0).then(|| unsafe { std::fs::File::from_raw_fd(n) }) }
fn out() -> Option<&'static std::fs::File> { static F: OnceLock<Option<std::fs::File>> = OnceLock::new(); F.get_or_init(|| pipe("ULTIMA_ANDROID_TELL")).as_ref() }
/// Where sound goes, 48 kHz, left and right in turn
pub fn sound() -> Option<&'static std::fs::File> { static F: OnceLock<Option<std::fs::File>> = OnceLock::new(); F.get_or_init(|| pipe("ULTIMA_ANDROID_SOUND")).as_ref() }
/// One line. False: nobody is there.
pub fn say(what: &str, more: &str) -> bool { let Some(mut f) = out() else { return false }; let l = format!("{what} {}\n", more.replace(['\n', '\r'], " ")); f.write_all(l.as_bytes()).is_ok() }
fn start(c: &str, a: &[&str]) { if let Ok(mut c) = std::process::Command::new(c).args(a).stdout(std::process::Stdio::null()).spawn() { std::thread::spawn(move || { let _ = c.wait(); }); } }
pub fn page(url: &str) { if (url.starts_with("http://") || url.starts_with("https://")) && !say("url", url) { start("xdg-open", &[url]); } }
pub fn note(text: &str, name: &str, icon: &str) { if !say("note", text) { let (a, b) = text.split_once('\t').unwrap_or((text, "")); start("notify-send", &["-a", name, "-i", icon, "--", a, b]); } }
