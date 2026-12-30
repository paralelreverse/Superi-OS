//! The claim of the device (crate::one) on Linux. In ProtOS each app is a device of its own with a folder of its own, and there may be many at a time: what must not happen is that two
//! processes work in the same folder. So the claim is a lock on a file in that folder. The kernel lets go of it when the process ends, however it ends, and a process that replaces itself
//! with the next app (`again`) keeps it. (Changed for ProtOS: the original Tinydroid allows one device per computer.)
use crate::one::Claim;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::*;

const VAR: &str = "TINYDROID_CLAIM";
static HELD: AtomicI32 = AtomicI32::new(-1);
static AT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// The folder that it is about
pub fn at(data: &str) { let _ = AT.set(format!("{data}/device.lock")); }
fn node(p: &str) -> Option<(u64, u64)> { let m = std::fs::metadata(p).ok()?; Some((m.dev(), m.ino())) }
pub fn claim() -> Claim {
    let Some(p) = AT.get() else { return Claim::Unknown("no folder".into()) };
    // the process before this one has left it here
    if let Some(s) = std::env::var(VAR).ok().and_then(|v| v.parse::<i32>().ok()) {
        std::env::remove_var(VAR);
        let here = node(&format!("/proc/self/fd/{s}"));
        if here.is_some() && here == node(p) && unsafe { libc::flock(s, libc::LOCK_EX | libc::LOCK_NB) } == 0 { super::sock::alone(s); HELD.store(s, Ordering::Relaxed); return Claim::Heir; }
    }
    if let Some((d, _)) = p.rsplit_once('/') { let _ = std::fs::create_dir_all(d); }
    let f = match std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(p) { Ok(f) => f, Err(e) => return Claim::Unknown(format!("{p}: {e}")) };
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        return if e.raw_os_error() == Some(libc::EWOULDBLOCK) { Claim::Taken } else { Claim::Unknown(format!("{p}: {e}")) };
    }
    HELD.store(f.as_raw_fd(), Ordering::Relaxed);
    std::mem::forget(f);
    Claim::New
}
/// This process is about to replace itself, and keeps it.
pub fn keep() { let s = HELD.load(Ordering::Relaxed); if s >= 0 { super::inherit(s); std::env::set_var(VAR, s.to_string()); } }
/// Is it still there? A lock does not go away by itself.
pub fn look() -> bool { true }
/// Has the device started this process, with this same program? Or has a program of an app that it has started: those may start others, too.
pub fn child() -> bool { node("/proc/self/exe").is_some_and(|me| node(&format!("/proc/{}/exe", std::os::unix::process::parent_id())) == Some(me)) }
