//! What is written to the disk of this computer, and what stays in its memory instead.
//!
//! An app that shows a feed puts hundreds of megabytes of pictures and videos an hour into its cache, looks at them once
//! and deletes them again. All of that goes to memory that the system keeps for files, which does not count as ours:
//! on Linux to a folder in /dev/shm, on Windows to files that are written by way of views (win/keep.rs). The journals of
//! SQLite live for milliseconds. Linux forgets what is cut off before it gets to writing it; for Windows they are marked, and
//! one that is still needed when the device rests is written after all.
//! Everything else is handed to the system at once, as ever, so nothing gets lost when this process ends in whatever way.
use std::sync::atomic::*;

/// `--safe-writes`: all of it goes to the disk, and whoever wants to be sure of that waits for the disk.
pub static SAFE: AtomicBool = AtomicBool::new(false);
pub fn safe() -> bool { SAFE.load(Ordering::Relaxed) }
/// Bytes written to files on the disk, and to files that are only in memory
static DISK: AtomicU64 = AtomicU64::new(0);
static RAM: AtomicU64 = AtomicU64::new(0);
/// Which files, for whoever wants to know (TINYDROID_IO)
static WHERE: std::sync::Mutex<std::collections::BTreeMap<String, (u64, u32)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
fn curious() -> bool { static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *C.get_or_init(|| std::env::var_os("TINYDROID_IO").is_some()) }
pub fn wrote(p: &str, n: usize, ram: bool) {
    (if ram { &RAM } else { &DISK }).fetch_add(n as u64, Ordering::Relaxed);
    if curious() { let mut m = WHERE.lock().unwrap(); let e = m.entry(format!("{} {p}", if ram { "ram " } else { "disk" })).or_default(); e.0 += n as u64; e.1 += 1; }
}
/// A whole small file. Windows does not put anything into memory that the packer has locked (cold.rs), but says that the file cannot be read; and what comes from
/// the heap may be just that. So it comes by way of the stack. And somebody else may have the file for a moment there, a virus scanner most of all.
pub fn read(p: impl AsRef<std::path::Path>) -> std::io::Result<Vec<u8>> {
    if cfg!(unix) { return std::fs::read(p); }
    use std::io::Read;
    let mut n = 0;
    let mut f = loop {
        match std::fs::File::open(p.as_ref()) {
            Err(e) if n < 20 && matches!(e.raw_os_error(), Some(32 | 33)) => { n += 1; std::thread::sleep(std::time::Duration::from_millis(25)); }
            r => break r?,
        }
    };
    let (mut v, mut b) = (vec![], [0u8; 16384]);
    loop { let k = f.read(&mut b)?; if k == 0 { return Ok(v); } v.extend_from_slice(&b[..k]); }
}
/// The same as text
pub fn text(p: impl AsRef<std::path::Path>) -> std::io::Result<String> { read(p).map(|b| String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())) }
pub fn ram() -> u64 { RAM.load(Ordering::Relaxed) }
pub fn disk() -> u64 { DISK.load(Ordering::Relaxed) }
/// The counters go on in the process that runs the next app.
pub fn keep() -> String { format!("{} {}", disk(), ram()) }
pub fn resume(s: &str) { if let Some((a, b)) = s.split_once(' ') { DISK.store(a.parse().unwrap_or(0), Ordering::Relaxed); RAM.store(b.parse().unwrap_or(0), Ordering::Relaxed); } }
pub fn report(n: usize) -> String {
    let mut v: Vec<(String, (u64, u32))> = WHERE.lock().unwrap().iter().map(|(k, v)| (k.clone(), *v)).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
    v.iter().take(n).map(|(p, (b, c))| format!("\n{:>9} KiB in {c:>5} writes  {p}", b >> 10)).collect()
}

/// A file in a cache that is longer than this is a download and nothing that is looked at once: it goes to the disk. A store puts apps of
/// hundreds of megabytes there and wants to find them again when all of their parts have come.
pub const BIG: u64 = 32 << 20;
/// What was used so short a time ago, in seconds, is not thrown away for want of room; it goes to the disk, too.
pub const YOUNG: u64 = 120;
/// How many bytes of caches may be in memory if `free` are: an eighth, at most 64 MiB, which is some hundred photos. For tests TINYDROID_RAM says it, in MiB.
pub fn most(free: u64) -> u64 { std::env::var("TINYDROID_RAM").ok().and_then(|v| v.parse::<u64>().ok()).map_or((free / 8).min(64 << 20), |m| m << 20) }
/// Is this a photo, a piece of a video or an answer of a server that a library keeps for the app? Those look whether a file is still there and fetch it
/// again if not, because phones empty caches whenever they like: when there is no more room it goes, however young it is. What the app itself puts into its
/// cache for a moment (a photo that was just taken, a part of a download) is something else.
pub fn fleeting(p: &str) -> bool {
    let Some((dirs, name)) = cache(p).and_then(|n| p[n..].rsplit_once('/')) else { return false };
    name.ends_with(".cnt") || name.ends_with(".exo") || dirs.split('/').any(|d| { let d = d.to_ascii_lowercase(); ["cache", "picasso", "volley", "http", "exoplayer", "uil-images"].iter().any(|k| d.contains(k)) })
}

/// How much of a path is the folder of a cache? None if it does not lie in one. `code_cache` is none: a phone empties it
/// only with an update, so apps count on what they have unpacked there.
pub fn cache(p: &str) -> Option<usize> {
    let mut v = p.split('/').skip(1);
    let n = match (v.next()?, v.next()?) {
        ("data", "user" | "user_de") => { v.next()?; v.next()?; if v.next()? != "cache" { return None; } 5 }
        ("data", "data") => { v.next()?; if v.next()? != "cache" { return None; } 4 }
        ("storage", "emulated") if v.next()? == "0" && v.next()? == "Android" && v.next()? == "data" => { v.next()?; if v.next()? != "cache" { return None; } 7 }
        _ => return None,
    };
    Some(p.match_indices('/').nth(n).map_or(p.len(), |x| x.0))
}
/// Shared memory of apps, which is a file without a name here. If one lives for long, a system would write it again and again.
pub fn shared(p: &str) -> bool { p.strip_prefix("/data/local/tmp/.memfd").map_or(false, |n| !n.contains('/')) }
/// The undo journal of a database, the index of another kind of journal that is made anew when it is missing, or a file
/// that SQLite needs for a moment
#[cfg_attr(unix, allow(dead_code))]
pub fn journal(p: &str) -> bool { p.starts_with("/data/") && (p.ends_with("-journal") || p.ends_with("-shm") || p.starts_with("/data/cache/sqlite-")) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn which() {
        let c = |p: &'static str| cache(p).map(|n| &p[..n]);
        assert_eq!(c("/data/user/0/a.b/cache/x/y"), Some("/data/user/0/a.b/cache"));
        assert_eq!(c("/data/user/0/a.b/cache"), Some("/data/user/0/a.b/cache"));
        assert_eq!(c("/data/user/0/a.b/code_cache/x"), None);
        assert_eq!(c("/data/user/0/a.b/files/cache"), None);
        assert_eq!(c("/data/user/0/a.b"), None);
        assert_eq!(c("/data/user/0/cache/databases/x"), None);
        assert_eq!(c("/data/local/tmp/x"), None);
        assert!(shared("/data/local/tmp/.memfd-a-1") && shared("/data/local/tmp/.memfd7") && !shared("/data/local/tmp/a"));
        assert_eq!(c("/data/cache/x"), None);
        assert_eq!(c("/storage/emulated/0/Android/data/a.b/cache/v"), Some("/storage/emulated/0/Android/data/a.b/cache"));
        assert_eq!(c("/storage/emulated/0/Android/data/a.b/files"), None);
        assert!(journal("/data/user/0/a.b/databases/x-journal") && !journal("/data/user/0/a.b/databases/x-wal"));
        assert!(fleeting("/data/user/0/a.b/cache/image_manager_disk_cache/12ab.0") && fleeting("/data/user/0/a.b/cache/x/v2.ols100.1/7/1.cnt") && fleeting("/data/user/0/a.b/cache/picasso-cache/1"));
        assert!(!fleeting("/data/user/0/a.b/cache/images/foto.jpg") && !fleeting("/data/user/0/a.b/cache/x.apk") && !fleeting("/data/user/0/a.b/files/image_cache/1") && !fleeting("/data/user/0/a.b/cache"));
    }
}
