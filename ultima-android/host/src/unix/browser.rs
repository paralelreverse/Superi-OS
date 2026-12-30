//! The browser for web pages (web.rs) on Linux and macOS: where it is, how it starts, and the pipes to it.
use std::os::fd::RawFd;
use std::process::{Child, Command, Stdio};

/// Google Chrome first, as on Windows. Newer systems let only programs that they know make a sandbox, and a Chromium that did not come from the system's own packages is not one of them: it ends at once.
const NAMES: &[&str] = &["google-chrome-stable", "google-chrome", "chrome", "chromium", "chromium-browser", "microsoft-edge-stable", "microsoft-edge", "brave-browser", "brave", "vivaldi-stable", "ungoogled-chromium"];
const PLACES: &[&str] = &["/opt/google/chrome/chrome", "/opt/microsoft/msedge/msedge", "/opt/brave.com/brave/brave", "/usr/lib/chromium/chromium", "/usr/lib64/chromium-browser/chromium-browser", /* the one without a window, which ProtOS has */ "/usr/lib64/chromium-browser/headless_shell", "/snap/bin/chromium", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium", "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"];
/// What this system wants besides: more features that are switched off, and more switches
pub const OFF: &str = "";
pub fn more(_: &mut Vec<String>) {}
fn there(p: &str) -> bool { std::fs::metadata(p).is_ok_and(|m| { use std::os::unix::fs::PermissionsExt; m.is_file() && m.permissions().mode() & 0o111 != 0 }) }
/// Packages put a link to a script into the path. Chrome finds its own libraries by the name it was called with, so it ends at once when that is the link; and the script leaves two
/// programs running that nobody needs. The browser itself lies next to the script.
fn itself(p: String) -> String {
    let d = std::fs::canonicalize(&p).ok().and_then(|q| Some(q.parent()?.to_str()?.to_string())).filter(|d| !d.ends_with("/bin"));
    d.and_then(|d| ["chrome", "msedge", "brave", "vivaldi-bin"].iter().map(|n| format!("{d}/{n}")).find(|q| there(q))).unwrap_or(p)
}
/// The browser of this computer; whoever knows better says so in TINYDROID_BROWSER, and an empty one there means none.
pub fn find() -> Option<String> {
    if let Ok(b) = std::env::var("TINYDROID_BROWSER") { return Some(b).filter(|b| !b.is_empty()).map(itself); }
    let path = std::env::var("PATH").unwrap_or_default();
    for n in NAMES { for d in path.split(':').filter(|d| !d.is_empty()) { let p = format!("{d}/{n}"); if there(&p) { return Some(itself(p)); } } }
    PLACES.iter().find(|p| there(p)).map(|p| p.to_string())
}
pub struct Proc { child: Child, r: RawFd, w: RawFd }
impl Proc {
    pub fn start(exe: &str, args: &[String]) -> Result<Proc, String> {
        use std::os::unix::process::CommandExt;
        let (mut a, mut b) = ([0; 2], [0; 2]);
        unsafe { if libc::pipe2(a.as_mut_ptr(), libc::O_CLOEXEC) != 0 || libc::pipe2(b.as_mut_ptr(), libc::O_CLOEXEC) != 0 { return Err(std::io::Error::last_os_error().to_string()); } }
        let mut c = Command::new(exe);
        c.args(args).stdin(Stdio::null()).stdout(Stdio::null());
        if std::env::var("TINYDROID_WEB_LOG").is_err() { c.stderr(Stdio::null()); }
        let (r, w, me) = (a[0], b[1], unsafe { libc::getpid() });
        unsafe {
            c.pre_exec(move || {
                // out of the way first: they may be 3 and 4 the other way round
                let (r, w) = (libc::fcntl(r, libc::F_DUPFD, 10), libc::fcntl(w, libc::F_DUPFD, 10));
                if r < 0 || w < 0 || libc::dup2(r, 3) < 0 || libc::dup2(w, 4) < 0 { return Err(std::io::Error::last_os_error()); }
                libc::close(r);
                libc::close(w);
                #[cfg(target_os = "linux")]
                { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL); if libc::getppid() != me { libc::_exit(1); } }
                let _ = me;
                Ok(())
            });
        }
        let child = c.spawn();
        unsafe { libc::close(a[0]); libc::close(b[1]); }
        let child = match child { Ok(c) => c, Err(e) => { unsafe { libc::close(a[1]); libc::close(b[0]); } return Err(format!("{exe}: {e}")); } };
        unsafe {
            for f in [a[1], b[0]] { libc::fcntl(f, libc::F_SETFL, libc::O_NONBLOCK); }
            // a picture comes in one go
            #[cfg(target_os = "linux")]
            libc::fcntl(b[0], libc::F_SETPIPE_SZ, 1 << 20);
        }
        super::sock::watch(a[1]);
        super::sock::watch(b[0]);
        Ok(Proc { child, r: b[0], w: a[1] })
    }
    pub fn id(&self) -> u32 { self.child.id() }
    /// As many bytes as go out now
    pub fn write(&mut self, b: &[u8]) -> usize { if self.w < 0 { return 0; } unsafe { libc::write(self.w, b.as_ptr() as *const _, b.len()) }.max(0) as usize }
    /// What has come, until there are more than `most` bytes; false: the other end is gone.
    pub fn read(&mut self, to: &mut Vec<u8>, most: usize) -> bool {
        if self.r < 0 { return false; }
        let mut b = [0u8; 65536];
        loop {
            let n = unsafe { libc::read(self.r, b.as_mut_ptr() as *mut _, b.len()) };
            if n <= 0 { return n != 0; }
            to.extend_from_slice(&b[..n as usize]);
            if to.len() > most { return true; }
        }
    }
    /// Nothing more to say
    pub fn hang_up(&mut self) { for f in [&mut self.r, &mut self.w] { if *f >= 0 { unsafe { libc::close(*f); } *f = -1; } } }
    /// Wait for the end of it, but not for ever.
    pub fn finish(&mut self, ms: u32) {
        for _ in 0..ms / 5 { if !matches!(self.child.try_wait(), Ok(None)) { return; } std::thread::sleep(std::time::Duration::from_millis(5)); }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Drop for Proc { fn drop(&mut self) { self.hang_up(); } }
/// Memory of this process and its children that nobody else uses, in KiB
pub fn kb(pid: u32) -> u64 {
    let mut all: Vec<(u32, u32)> = vec![];
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(p) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if let Some(q) = std::fs::read_to_string(format!("/proc/{p}/stat")).ok().and_then(|x| x.rsplit(") ").next()?.split(' ').nth(1)?.parse().ok()) { all.push((p, q)); }
    }
    let mut mine = vec![pid];
    let mut i = 0;
    while i < mine.len() { let p = mine[i]; mine.extend(all.iter().filter(|x| x.1 == p).map(|x| x.0)); i += 1; }
    mine.iter().filter_map(|p| {
        // what is in memory for this process alone; where that file is closed to us, what does not come from files or is shared by name
        if let Ok(m) = std::fs::read_to_string(format!("/proc/{p}/smaps_rollup")) { let n: u64 = m.lines().filter(|l| l.starts_with("Private_")).filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).sum(); if !m.is_empty() { return Some(n); } }
        let m = std::fs::read_to_string(format!("/proc/{p}/statm")).ok()?;
        let mut v = m.split(' ').skip(1).map(|x| x.parse::<u64>().unwrap_or(0));
        let (r, s) = (v.next()?, v.next()?);
        Some((r - s.min(r)) * 4)
    }).sum()
}
