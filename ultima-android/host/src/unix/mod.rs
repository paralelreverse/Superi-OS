//! What the host needs from Linux.
#[cfg(target_arch = "x86_64")]
pub mod browser;
pub mod code;
pub mod fs;
pub mod gl;
pub mod link;
pub mod one;
pub mod page;
pub mod sock;
pub mod sound;
pub mod tell;
pub mod window;
use std::os::fd::AsRawFd;

/// The program's own code and that of the C library: what starting up has mapped goes, what is used comes back.
pub fn init() {
    // apps have hundreds of files open, and many systems let a program have a thousand unless it asks for more
    unsafe { let mut l: libc::rlimit = std::mem::zeroed(); if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 && l.rlim_cur < 32768 { l.rlim_cur = l.rlim_max.min(32768); libc::setrlimit(libc::RLIMIT_NOFILE, &l); } }
    for l in std::fs::read_to_string("/proc/self/maps").unwrap_or_default().lines() { let w: Vec<&str> = l.split_whitespace().collect(); if w.len() > 5 && w[5].starts_with('/') && !w[1].contains('w') { if let Some((a, e)) = w[0].split_once('-') { if let (Ok(a), Ok(e)) = (usize::from_str_radix(a, 16), usize::from_str_radix(e, 16)) { exact(a, e - a); if w[1].contains('x') { fs::note(a, e - a); unsafe { libc::madvise(a as *mut _, e - a, libc::MADV_DONTNEED); } } } } } }
}
/// Linux maps sixteen pages of a file for every one that is touched, if it has them at hand. Most of
/// them are never looked at, but they count as ours, and dropping them does not help for long. What
/// userfaultfd watches is mapped page by page. So this asks for a kind of watching that does nothing
/// else (Linux 6.7; before that everything stays as it is).
pub fn exact(a: usize, n: usize) {
    use std::sync::atomic::*;
    static FD: AtomicI32 = AtomicI32::new(-1);
    if FD.load(Ordering::Relaxed) == -1 {
        // only for faults of this program itself: that needs no privileges
        let f = unsafe { libc::syscall(libc::SYS_userfaultfd, libc::O_CLOEXEC | 1) } as i32;
        let mut api = [0xaau64, 1 << 15, 0];
        FD.store(if f >= 0 && unsafe { libc::ioctl(f, 0xc018_aa3f, api.as_mut_ptr()) } == 0 { f } else { -2 }, Ordering::Relaxed);
    }
    let f = FD.load(Ordering::Relaxed);
    if f >= 0 { let mut r = [a as u64, ((n + 4095) & !4095) as u64, 2, 0]; unsafe { libc::ioctl(f, 0xc020_aa00, r.as_mut_ptr()); } }
}
pub fn random(b: &mut [u8]) { use std::io::Read; std::fs::File::open("/dev/urandom").unwrap().read_exact(b).unwrap(); }
/// There is nothing here that seals something for a user: his files are his.
pub fn seal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
pub fn unseal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
/// A file that nobody else can read
pub fn private(p: &str, b: &[u8]) -> std::io::Result<()> { use std::io::Write; use std::os::unix::fs::OpenOptionsExt; let _ = std::fs::remove_file(p); std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?.write_all(b) }
/// Give the pages of mapped files back.
pub fn forget(d: &[u8]) { if !fs::is_file(d) { return; } let a = (d.as_ptr() as usize + 4095) & !4095; let e = (d.as_ptr() as usize + d.len()) & !4095; if e > a { unsafe { libc::madvise(a as *mut _, e - a, libc::MADV_DONTNEED); } } }
/// Memory for translated code, for the whole program: 8 MiB are enough for everything that apps run often, only games get all of it.
#[cfg(target_arch = "x86_64")]
pub fn translate() -> Result<(), &'static str> { page::catch(); code::provide(64 << 20, std::env::var("TINYDROID_JIT").map_or(false, |v| v == "less"), page::guest().0) }
/// The same for code made from Java. Address space: how much of it may be used is up to the core.
#[cfg(target_arch = "x86_64")]
pub fn java_code() -> Result<tinydroid_core::dj::Space, &'static str> { page::catch(); code::java(64 << 20, 16 << 20) }
/// What the system says about the memory, for the log: nothing that is not known here
pub fn parts() -> String { String::new() }
/// KiB in memory, and what of it is pages of files
pub fn resident() -> (u64, u64) { let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default(); let mut w = s.split(' ').skip(1).map(|v| v.parse::<u64>().unwrap_or(0) * 4); let (r, f) = (w.next().unwrap_or(0), w.next().unwrap_or(0)); (r, f.saturating_sub((tinydroid_core::a64::jit::held() + tinydroid_core::dj::held()) as u64 >> 10)) }
/// What the process has for itself, and pages of files; in KiB
pub fn shown() -> (u64, u64) { let (r, f) = resident(); (r.saturating_sub(f), f) }
/// The most that was resident at any time, in KiB
pub fn most() -> u64 { std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().split(' ').next()?.parse().ok())).unwrap_or(0) }
/// Resident, proportional, private and written, of files; in KiB
pub fn usage() -> (u64, u64, u64, u64) {
    let s = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let g = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0);
    (g("Rss:"), g("Pss:"), g("Private_Dirty:"), g("Pss_File:"))
}
/// Bytes that this process has made the kernel write to a disk, now or soon. It goes on counting over `again`.
pub fn written() -> u64 { let s = std::fs::read_to_string("/proc/self/io").unwrap_or_default(); let g = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0); g("write_bytes:").saturating_sub(g("cancelled_write_bytes:")) }
/// The mappings that hold most resident memory.
pub fn maps() {
    let s = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let mut v: std::collections::HashMap<String, [u64; 3]> = Default::default();
    let mut cur = String::new();
    for l in s.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        if w.len() >= 5 && w[0].contains('-') && w[1].len() == 4 { cur = w.get(5).map_or("(anonymous)".into(), |x| x.rsplit('/').next().unwrap().to_string()); }
        else if w.len() >= 2 { let n = w[1].parse().unwrap_or(0); let e = v.entry(cur.clone()).or_default(); match w[0] { "Rss:" => e[0] += n, "Size:" => e[1] += n, "Private_Dirty:" => e[2] += n, _ => {} } }
    }
    let mut v: Vec<_> = v.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1[0]));
    for (n, r) in v.iter().take(18) { println!("    {:>7} KiB resident ({:>6} dirty) of {:>7}  {n}", r[0], r[2], r[1]); }
}
/// What this computer calls its time zone, a line for each name, and minutes east of Greenwich in the last one (core/src/zone.rs)
pub fn zone() -> String {
    let link = std::fs::read_link("/etc/localtime").ok().and_then(|p| Some(p.to_str()?.split_once("zoneinfo/")?.1.to_string()));
    let v = [std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').rsplit("zoneinfo/").next().unwrap_or("").to_string()), link, std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_string()), east().map(|m| format!("{m:+}"))];
    v.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}
fn east() -> Option<i32> { unsafe { let t = libc::time(std::ptr::null_mut()); let mut m: libc::tm = std::mem::zeroed(); if libc::localtime_r(&t, &mut m).is_null() { None } else { Some((m.tm_gmtoff / 60) as i32) } } }
/// The languages of this computer, the best one first
pub fn languages() -> String {
    let of = |v: &[&str]| v.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default().split('.').next().unwrap().replace('_', "-");
    let main = of(&["LC_ALL", "LC_MESSAGES", "LANG"]);
    let mut v = vec![main.clone()];
    if main != "C" && !main.is_empty() { v.splice(0..0, std::env::var("LANGUAGE").unwrap_or_default().split(':').map(|l| l.replace('_', "-"))); }
    tinydroid_core::machine::languages(&v, &of(&["LC_ALL", "LC_TIME", "LANG"]))
}
/// Has its clock 24 hours? None: as the language has it
pub fn hours() -> Option<bool> { None }
/// Seconds of work so far
pub fn cpu() -> f64 { unsafe { let mut u: libc::rusage = std::mem::zeroed(); libc::getrusage(libc::RUSAGE_SELF, &mut u); (u.ru_utime.tv_sec + u.ru_stime.tv_sec) as f64 + (u.ru_utime.tv_usec + u.ru_stime.tv_usec) as f64 / 1e6 } }
/// The same in ns, as exact as there is
pub fn spent() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// The same for this thread alone
pub fn alone() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// A whole file in memory, page by page as it is read.
pub fn map(p: &str) -> Result<&'static [u8], String> {
    let f = std::fs::File::open(p).map_err(|e| format!("{p}: {e}"))?;
    let n = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    unsafe {
        let a = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        if a == libc::MAP_FAILED { return Err(format!("{p}: mmap")); }
        libc::madvise(a, n, libc::MADV_RANDOM);
        exact(a as usize, n);
        fs::note(a as usize, n);
        #[cfg(feature = "lazy")]
        fs::hide(a as usize, n);
        Ok(std::slice::from_raw_parts(a as *const u8, n))
    }
}
/// Start this program again in the same process, with other arguments.
pub fn again(args: &[String]) -> ! { use std::os::unix::process::CommandExt; one::keep(); let e = std::process::Command::new("/proc/self/exe").args(args).exec(); panic!("exec: {e}") }
/// A game runs: this process may take more of the computer than others. Not without asking somebody here.
pub fn game(_on: bool) {}
pub fn crowd() { sock::crowd(); }
/// Keep a socket open over `again`.
pub fn inherit(s: sock::Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, 0); } }
