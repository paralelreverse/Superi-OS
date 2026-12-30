//! Real directories behind the guest's paths. /system and /apex are read-only.
use crate::ahead;
use crate::disk;
use tinydroid_core::vfs::*;
use std::sync::atomic::Ordering::Relaxed;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::CString;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

/// What is mapped where, so that memory can be given back without losing data.
#[derive(Clone, Copy)]
struct M { end: usize, anon: bool, clean: bool, prot: i32, private: bool }
static MAPS: std::sync::Mutex<BTreeMap<usize, M>> = std::sync::Mutex::new(BTreeMap::new());
/// Those of them that `reclaim` drops: where, up to where, and does it have to ask for each page whether somebody wrote to it? The table above has thousands
/// of entries all over the heap, most of them stacks, and nobody is to go through it several times a second. Made anew when a mapping of a file came, went or changed.
static FILES: std::sync::Mutex<Vec<(usize, usize, bool)>> = std::sync::Mutex::new(Vec::new());
static STALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn stale() { STALE.store(true, std::sync::atomic::Ordering::Relaxed); }
/// Cut [a, e) out of the table; the pieces that were inside are returned.
fn carve(t: &mut BTreeMap<usize, M>, a: usize, e: usize) -> Vec<(usize, M)> {
    let mut o = vec![];
    let ks: Vec<usize> = t.range(..a).next_back().map(|x| *x.0).into_iter().chain(t.range(a..e).map(|x| *x.0)).collect();
    for k in ks {
        let m = t[&k];
        if m.end <= a { continue; }
        if !m.anon { stale(); }
        t.remove(&k);
        if k < a { t.insert(k, M { end: a, ..m }); }
        if m.end > e { t.insert(e, m); }
        o.push((k.max(a), M { end: m.end.min(e), ..m }));
    }
    o
}
fn up(n: usize) -> usize { (n + 4095) & !4095 }

// ---- one place for all mappings of the guest, so that cold.rs can keep a table of their pages ----
const ARENA: usize = 1 << 30;
struct Arena { lo: usize, top: usize, free: BTreeMap<usize, usize> }
static PLACE: std::sync::Mutex<Arena> = std::sync::Mutex::new(Arena { lo: 0, top: 0, free: BTreeMap::new() });
static LO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TOP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Its address, and how many of its pages have been used
pub fn arena() -> (usize, usize) {
    use std::sync::atomic::Ordering::Relaxed;
    if LO.load(Relaxed) == 0 { let p = unsafe { libc::mmap(std::ptr::null_mut(), ARENA, 0, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0) }; if p != libc::MAP_FAILED { LO.store(p as usize, Relaxed); TOP.store(p as usize, Relaxed); let mut t = PLACE.lock().unwrap(); t.lo = p as usize; t.top = t.lo; } }
    (LO.load(Relaxed), (TOP.load(Relaxed) - LO.load(Relaxed)) / 4096)
}
fn inside(a: usize) -> bool { let l = LO.load(std::sync::atomic::Ordering::Relaxed); l != 0 && a >= l && a - l < ARENA }
/// Whoever wants to write its pointers with 32 bits (Dart, and so everything made with Flutter, and V8) reserves some gigabytes at once, more than there is
/// room for in the arena, and maps its heap piece by piece in there, from the start on. Where the first such place is, and how far it has been used:
/// cold.rs looks after that, too. Its first gigabyte, but no phone has more for one app.
static CAGE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static CAGED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn cage() -> (usize, usize) { use std::sync::atomic::Ordering::Relaxed; let l = CAGE.load(Relaxed); (l, CAGED.load(Relaxed).saturating_sub(l) / 4096) }
/// [a, e) is about to be used. Is it the first piece of such a place?
fn enter(a: usize, e: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    if inside(a) { return; }
    if CAGE.load(Relaxed) == 0 {
        let t = MAPS.lock().unwrap();
        match t.range(..=a).next_back() { Some((k, m)) if m.end >= e && m.end - k >= ARENA && m.anon && m.private && m.prot == 0 => { CAGED.store(*k, Relaxed); CAGE.store(*k, Relaxed); } _ => return }
    }
    if caged(a) { CAGED.fetch_max(e.min(CAGE.load(Relaxed) + ARENA), Relaxed); }
}
fn caged(a: usize) -> bool { let l = CAGE.load(std::sync::atomic::Ordering::Relaxed); l != 0 && a >= l && a - l < ARENA }
/// Does cold.rs look after this address?
fn kept(a: usize) -> bool { inside(a) || caged(a) }
/// Address space for n bytes; None if there is no room for them, then the kernel chooses.
fn find(n: usize) -> Option<usize> {
    arena();
    let mut t = PLACE.lock().unwrap();
    if t.lo == 0 { return None; }
    if let Some((a, l)) = t.free.iter().find(|x| *x.1 >= n).map(|x| (*x.0, *x.1)) { t.free.remove(&a); if l > n { t.free.insert(a + n, l - n); } return Some(a); }
    if t.top + n > t.lo + ARENA { return None; }
    t.top += n;
    TOP.store(t.top, std::sync::atomic::Ordering::Relaxed);
    Some(t.top - n)
}
/// Nothing is mapped at [a, a + n) any more; the place stays ours.
fn leave(a: usize, n: usize) {
    unsafe { libc::mmap(a as *mut _, n, 0, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED, -1, 0); }
    let mut t = PLACE.lock().unwrap();
    let (mut a, mut n) = (a, n);
    if let Some(l) = t.free.remove(&(a + n)) { n += l; }
    if let Some((b, l)) = t.free.range(..a).next_back().map(|x| (*x.0, *x.1)) { if b + l == a { t.free.remove(&b); a = b; n += l; } }
    t.free.insert(a, n);
}
fn put(a: usize, n: usize, m: Option<M>) { let mut t = MAPS.lock().unwrap(); let e = a + up(n); carve(&mut t, a, e); if let Some(m) = m { if !m.anon { stale(); } t.insert(a, M { end: e, ..m }); } }
/// Remember a read-only file mapping.
pub fn note(a: usize, n: usize) { put(a, n, Some(M { end: 0, anon: false, clean: true, prot: 1, private: true })); }
pub fn is_file(d: &[u8]) -> bool { let a = d.as_ptr() as usize; let t = MAPS.lock().unwrap(); let r = t.range(..=a).next_back().map_or(false, |x| x.1.clean && a + d.len() <= x.1.end); r }
#[cfg(feature = "lazy")]
pub static WATCH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Hide a mapping until somebody announces what he reads.
#[cfg(feature = "lazy")]
pub fn hide(a: usize, n: usize) {
    if a & 0xfff != 0 { return; }
    unsafe { libc::mprotect(a as *mut _, up(n), 0); }
    tinydroid_core::mem::add(a, n, a as u32, |_, o, p, n| { if WATCH.load(std::sync::atomic::Ordering::Relaxed) == p as usize - o as usize { eprintln!("FILL {o:x}\n{}", std::backtrace::Backtrace::force_capture()); } unsafe { libc::mprotect(p as *mut _, up(n), 1); } });
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        extern "C" fn bad(_: i32, i: *mut libc::siginfo_t, _: *mut libc::c_void) { eprintln!("SIGSEGV at {:p}\n{}", unsafe { (*i).si_addr() }, std::backtrace::Backtrace::force_capture()); std::process::exit(139); }
        let mut s: libc::sigaction = std::mem::zeroed();
        s.sa_sigaction = bad as *const () as usize;
        s.sa_flags = libc::SA_SIGINFO;
        libc::sigaction(libc::SIGSEGV, &s, std::ptr::null_mut());
    });
}
/// Drop what can be read again from a file and, if `deep`, pages that hold only zeros and what is free in the program's heap.
/// The first is done in parts of about `most` ns: a hundred megabytes of them take longer than a picture may. The second goes through lists that lie all over the heap.
/// Returns (file bytes unmapped, zero bytes released), and whether that was all of it: if not the next call goes on.
pub fn reclaim(deep: bool, most: u64) -> (usize, usize, bool) {
    // Where the last call stopped
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let from = NEXT.swap(0, std::sync::atomic::Ordering::Relaxed);
    let began = std::time::Instant::now();
    let late = |p: usize| { let l = most != u64::MAX && began.elapsed().as_nanos() as u64 >= most; if l { NEXT.store(p, std::sync::atomic::Ordering::Relaxed); } l };
    // what somebody could write to between a look and the end of a page is only for quiet moments (hands.rs)
    let alone = tinydroid_core::hands::alone();
    let t = MAPS.lock().unwrap();
    let (mut f, mut z) = (0, 0);
    let mut inc = vec![0u8; 4096];
    let mut l = FILES.lock().unwrap();
    if STALE.swap(false, std::sync::atomic::Ordering::Relaxed) {
        l.clear();
        for (&a, m) in t.iter().filter(|x| !x.1.anon) {
            // what the app shares with its file is still there when our pages go
            let ask = !m.clean && m.private;
            match l.last_mut() { Some(x) if x.1 == a && x.2 == ask => x.1 = m.end, _ => l.push((a, m.end, ask)) }
        }
        l.shrink_to_fit();
    }
    for &(a, e, ask) in l.iter() {
        if e <= from { continue; }
        let mut p = a.max(from);
        if !ask {
            while p < e { let n = (e - p).min(2 << 20); unsafe { libc::madvise(p as *mut _, n, libc::MADV_DONTNEED); } f += n; p += n; if late(p) { return (f, 0, false); } }
            continue;
        }
        if !alone { continue; }
        // An app may map a file so that it could write to it, and only read it, fifteen megabytes of packed libraries for example.
        // What nobody has written to is still in the file.
        while p < e {
            let n = ((e - p) / 4096).min(512);
            if !super::page::whole(p, n, inc.as_mut_ptr()) { break; }
            let mut run = 0;
            for i in 0..=n { if i < n && inc[i] != 0 { run += 1; } else if run > 0 { unsafe { libc::madvise((p + (i - run) * 4096) as *mut _, run * 4096, libc::MADV_DONTNEED); } f += run * 4096; run = 0; } }
            p += n * 4096;
            if late(p) { return (f, 0, false); }
        }
    }
    drop(l);
    if deep { for (&a, m) in t.iter() {
        if !m.anon || m.prot & 3 != 3 || crate::cold::on() && kept(a) { continue; }
        let mut p = a;
        while p < m.end {
            let n = ((m.end - p) / 4096).min(4096);
            if unsafe { libc::mincore(p as *mut _, n * 4096, inc.as_mut_ptr()) } != 0 { break; }
            let mut run = 0;
            for i in 0..=n {
                let zero = i < n && inc[i] & 1 != 0 && unsafe { std::slice::from_raw_parts((p + i * 4096) as *const u128, 256) }.iter().all(|v| *v == 0);
                if zero { run += 1; } else if run > 0 { unsafe { libc::madvise((p + (i - run) * 4096) as *mut _, run * 4096, libc::MADV_DONTNEED); } z += run * 4096; run = 0; }
            }
            p += n * 4096;
        }
    } }
    drop(t);
    if deep { unsafe { libc::malloc_trim(0); } crate::cold::settle(None); }
    (f, z, true)
}

/// Is all of [a, e) memory that the guest has mapped itself? Nothing else may be changed by it.
fn ours(a: usize, e: usize) -> bool { let t = MAPS.lock().unwrap(); let mut at = a; for (k, m) in t.range(..=a).next_back().into_iter().chain(t.range(a + 1..e.max(a + 1))) { if *k > at || m.end <= at { break; } at = m.end; if at >= e { break; } } at >= e }

/// A path in the shared folder of the computer. What leads out of it by a link does not exist.
fn within(pc: &str, r: &str) -> (String, bool) {
    let p = format!("{pc}{r}");
    let mut q = std::path::Path::new(&p);
    let real = loop { match std::fs::canonicalize(q) { Ok(x) => break x, Err(_) if std::fs::symlink_metadata(q).map_or(false, |m| m.file_type().is_symlink()) => break "/".into(), Err(_) => match q.parent() { Some(x) => q = x, None => break "/".into() } } };
    // the folder itself stays where it is, whatever the guest does
    if real.starts_with(pc) { (p, !r.is_empty()) } else { (format!("{pc}/.outside/."), false) }
}
/// Where the guest sees that folder
const PC: &str = "/storage/emulated/0/Computer";
/// An open file: its name for the guest, whether it is only in memory, and whether somebody writes to it without calling
struct F { fd: i32, name: String, ram: bool, mapped: bool }
/// How long the disk may be without what somebody asked to be written, in ns
const LATER: u64 = 10_000_000_000;
pub struct HostFs { pub sys: String, pub data: String, extra: HashMap<String, String>, lent: bool, pc: Option<String>, fds: Vec<Option<F>>,
    /// the folder in memory (empty: there is none), how much may be in it, what was written to it since somebody looked
    ram: String, most: u64, grown: u64, seen: RefCell<HashSet<String>>,
    /// files that are to be written soon, and when: a second handle on each, by number of the file
    later: BTreeMap<u64, (i32, u64)> }
impl HostFs {
    /// Let the guest see a folder of this computer.
    pub fn share(&mut self, host: &str) -> Result<(), String> { let p = std::fs::canonicalize(host).map_err(|e| format!("{host}: {e}"))?; if !p.is_dir() { return Err(format!("{host} is not a folder")); } self.pc = Some(p.to_string_lossy().trim_end_matches('/').to_string()); Ok(()) }
    pub fn new(sys: &str, data: &str) -> HostFs {
        for d in ["data/data", "data/app", "data/local/tmp", "data/misc", "data/user/0", "data/user_de/0", "data/system", "sdcard", "storage/emulated/0/Android/obb", "storage/emulated/0/Android/data", "mnt"] { let _ = std::fs::create_dir_all(format!("{data}/{d}")); }
        crate::folders(data);
        let (ram, most) = memory(data).unwrap_or_default();
        // look at what is there from before as soon as there is more
        HostFs { sys: sys.into(), data: data.into(), extra: HashMap::new(), lent: false, pc: None, fds: vec![], ram, most, grown: most, seen: Default::default(), later: BTreeMap::new() }
    }
    fn there(&self, p: &str) -> bool { std::fs::metadata(self.real(p).0).is_ok() }
    /// Somebody looks for a font that the image does not have, or at all of them.
    fn letters(&mut self, path: &str, all: bool) {
        if self.lent || !path.starts_with("/system/fonts") || !all && self.there(path) { return; }
        self.lent = true;
        for (n, h) in crate::fonts::lent() { if !self.there(&n) { self.bind(&n, &h); } }
    }
    pub fn bind(&mut self, guest: &str, host: &str) { self.extra.insert(guest.into(), host.into()); }
    fn real(&self, p: &str) -> (String, bool) {
        let p = norm(p);
        if crate::vault::ours(&p) { return (format!("{}/.none/.", self.data), false); }
        if let Some(h) = lent(&self.extra, &p) { return (h, false); }
        if p == "/system" || p.starts_with("/system/") || p == "/apex" || p.starts_with("/apex/") || p.starts_with("/vendor") || p.starts_with("/product") {
            // links inside the image point at guest paths
            let mut p = p;
            for _ in 0..4 { match std::fs::read_link(format!("{}{}", self.sys, p)) { Ok(t) if t.is_absolute() => p = t.to_string_lossy().into_owned(), Ok(t) => { let d = p.rsplit_once('/').map_or("", |x| x.0).to_string(); p = norm(&format!("{d}/{}", t.to_string_lossy())); } Err(_) => break } }
            return (format!("{}{}", self.sys, p), false);
        }
        let p = if let Some(r) = p.strip_prefix("/sdcard") { format!("/storage/emulated/0{r}") } else { p };
        if let (Some(pc), Some(r)) = (&self.pc, p.strip_prefix(PC)) { if r.is_empty() || r.starts_with('/') { return within(pc, r); } }
        if !self.ram.is_empty() {
            if disk::cache(&p).map_or(false, |n| self.mount(&p[..n])) { return (format!("{}{p}", self.ram), true); }
            if disk::shared(&p) { return (format!("{}{}", self.ram, &p["/data/local/tmp".len()..]), true); }
        }
        (format!("{}{}", self.data, p), true)
    }
    /// The folder of a cache on the disk is empty, and says that there is one: what is in it is in memory. False: there is none.
    fn mount(&self, m: &str) -> bool {
        if self.seen.borrow().contains(m) { return true; }
        let (r, d) = (format!("{}{m}", self.ram), format!("{}{m}", self.data));
        let Ok(old) = names(&d) else { return false };
        if std::fs::create_dir_all(&r).is_err() { return false; }
        if !old.is_empty() { if names(&r).map_or(true, |v| v.is_empty()) { self.adopt(&d, &r); } else { let _ = std::fs::remove_dir_all(&d); } let _ = std::fs::create_dir_all(&d); }
        self.seen.borrow_mut().insert(m.into())
    }
    /// A cache that is on the disk already, because nothing was kept in memory then: all of its folders and what was written last come along, the rest goes.
    fn adopt(&self, d: &str, r: &str) {
        let (mut v, mut room, mut dirs) = (vec![], self.most / 2, vec![d.to_string()]);
        while let Some(x) = dirs.pop() {
            let _ = std::fs::create_dir_all(format!("{r}{}", &x[d.len()..]));
            for n in names(&x).unwrap_or_default() { let p = format!("{x}/{n}"); match std::fs::symlink_metadata(&p) { Ok(m) if m.is_dir() => dirs.push(p), Ok(m) if m.is_file() => v.push((m.modified().ok(), m.len(), p)), _ => {} } }
        }
        v.sort();
        for (t, n, p) in v.into_iter().rev() {
            if n > room { break; }
            room -= n;
            let to = format!("{r}{}", &p[d.len()..]);
            if std::fs::copy(&p, &to).is_ok() { if let (Ok(f), Some(t)) = (std::fs::File::open(&to), t) { let _ = f.set_modified(t); } }
        }
        let _ = std::fs::remove_dir_all(d);
    }
    fn inside(&self, p: &str) -> bool { !self.ram.is_empty() && p.starts_with(&self.ram) }
    /// Where a file lies that had to move from memory to the disk
    fn link(&self, p: &str) -> Option<std::path::PathBuf> { if self.inside(p) { std::fs::read_link(p).ok() } else { None } }
    /// All handles on this file are handles on another one from now on.
    fn swap(&mut self, ino: (u64, u64), to: &str, ram: bool) {
        // whoever writes a program often lets nobody write to it before the first byte
        let shut = std::fs::metadata(to).ok().map(|m| m.permissions()).filter(|p| p.readonly());
        if shut.is_some() { let _ = std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o600)); }
        for f in self.fds.iter_mut().flatten() {
            let mut s: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstat(f.fd, &mut s) } != 0 || (s.st_dev as u64, s.st_ino as u64) != ino { continue; }
            unsafe {
                let n = libc::open(CString::new(to).unwrap_or_default().as_ptr(), libc::fcntl(f.fd, libc::F_GETFL) & 3 | libc::O_CLOEXEC);
                if n >= 0 { libc::dup3(n, f.fd, libc::O_CLOEXEC); libc::close(n); f.ram = ram; }
            }
        }
        if let Some(p) = shut { let _ = std::fs::set_permissions(to, p); }
    }
    /// A file in memory goes to the disk after all; a link in its place says where it is.
    fn spill(&mut self, h: u32) -> Result<(), i32> {
        let g = match self.fds.get(h as usize) { Some(Some(f)) if f.ram => f.name.clone(), _ => return Ok(()) };
        self.lay(&g)
    }
    fn lay(&mut self, g: &str) -> Result<(), i32> {
        let (from, to) = (format!("{}{g}", self.ram), format!("{}{g}", self.data));
        let m = std::fs::symlink_metadata(&from).map_err(e)?;
        if !m.is_file() { return Ok(()); }
        if let Some((d, _)) = to.rsplit_once('/') { let _ = std::fs::create_dir_all(d); }
        let n = std::fs::copy(&from, &to).map_err(e)?;
        disk::wrote(g, n as usize, false);
        self.swap((m.dev(), m.ino()), &to, false);
        std::fs::remove_file(&from).map_err(e)?;
        std::os::unix::fs::symlink(std::fs::canonicalize(&to).map_err(e)?, &from).map_err(e)
    }
    /// Too much in memory: the oldest go. What is open and does not fit goes to the disk.
    fn tidy(&mut self) {
        self.grown = 0;
        let mut v = vec![];
        let mut all = 0;
        walk(&self.ram, &mut |p, m| { all += m.len(); v.push((m.modified().ok().max(m.accessed().ok()), m.len(), m.ino(), p)); });
        if all <= self.most { return; }
        let open: Vec<(u32, u64, u64)> = self.fds.iter().enumerate().filter_map(|(i, f)| { let f = f.as_ref().filter(|f| f.ram)?; let mut s: libc::stat = unsafe { std::mem::zeroed() }; if unsafe { libc::fstat(f.fd, &mut s) } != 0 { return None; } Some((i as u32, s.st_ino as u64, if f.mapped { 0 } else { s.st_size as u64 })) }).collect();
        v.sort();
        for (t, n, ino, p) in v {
            if all <= self.most / 4 * 3 { return; }
            if open.iter().any(|o| o.1 == ino) { continue; }
            // somebody will come back for it
            if !disk::fleeting(&p[self.ram.len()..]) && t.and_then(|t| t.elapsed().ok()).map_or(true, |t| t.as_secs() < disk::YOUNG) { let g = p[self.ram.len()..].to_string(); if self.lay(&g).is_ok() { all -= n; } continue; }
            if std::fs::remove_file(&p).is_ok() { all -= n; }
        }
        let mut open = open;
        open.sort_by_key(|o| std::cmp::Reverse(o.2));
        for (h, _, n) in open { if all <= self.most || n == 0 { return; } if self.spill(h).is_ok() { all -= n.min(all); } }
    }
    /// Between memory and the disk there is no renaming: copy, and whoever has the file open goes on with the copy.
    fn carry(&mut self, a: &str, b: &str) -> Result<(), i32> {
        let m = std::fs::symlink_metadata(a).map_err(e)?;
        if m.is_dir() {
            std::fs::create_dir(b).or_else(|x| if std::path::Path::new(b).is_dir() { Ok(()) } else { Err(x) }).map_err(e)?;
            for n in names(a)? { self.shift(&format!("{a}/{n}"), &format!("{b}/{n}"))?; }
            return std::fs::remove_dir(a).map_err(e);
        }
        if let Some(t) = self.link(a) { if !self.inside(b) { std::fs::rename(t, b).map_err(e)?; return std::fs::remove_file(a).map_err(e); } }
        let t = format!("{b}.moving");
        let n = std::fs::copy(a, &t).map_err(|x| { let _ = std::fs::remove_file(&t); e(x) })?;
        let ram = self.inside(b);
        disk::wrote(b.strip_prefix(if ram { &self.ram } else { &self.data }).unwrap_or(b), n as usize, ram);
        if let (Ok(f), Ok(t)) = (std::fs::File::open(&t), m.modified()) { let _ = f.set_modified(t); }
        std::fs::rename(&t, b).map_err(|x| { let _ = std::fs::remove_file(&t); e(x) })?;
        self.swap((m.dev(), m.ino()), b, ram);
        std::fs::remove_file(a).map_err(e)
    }
    fn shift(&mut self, a: &str, b: &str) -> Result<(), i32> {
        if a == b { return std::fs::symlink_metadata(a).map(|_| ()).map_err(e); }
        if std::path::Path::new(a).is_dir() { ahead::forget(); } else { for p in [a, b] { ahead::note(ahead::key(p.as_bytes()), true); } }
        // what had the new name may lie elsewhere
        let gone = self.link(b);
        match std::fs::rename(a, b) { Err(x) if x.raw_os_error() == Some(18) => self.carry(a, b)?, r => r.map_err(e)? }
        if let Some(g) = gone { let _ = std::fs::remove_file(g); }
        for f in self.fds.iter_mut().flatten() { if let Some(r) = f.name.strip_prefix(a.strip_prefix(if f.ram { &self.ram } else { &self.data }).unwrap_or("/.")) { if r.is_empty() || r.starts_with('/') { f.name = format!("{}{r}", b.strip_prefix(&self.ram).filter(|_| !self.ram.is_empty()).or_else(|| b.strip_prefix(&self.data)).unwrap_or(b)); } } }
        Ok(())
    }
    fn st(m: &std::fs::Metadata) -> Stat { Stat { mode: m.permissions().mode(), size: m.len(), mtime: m.mtime() * 1000 + m.mtime_nsec() / 1_000_000, ino: number(m.dev(), m.ino()), nlink: m.nlink() as u32 } }
    fn fd(&self, h: u32) -> Result<i32, i32> { self.fds.get(h as usize).and_then(|f| f.as_ref()).map(|f| f.fd).ok_or(EBADF) }
}
/// What an app makes in its own folder is for itself only, as on a phone: ssh and tmux refuse to work with anything else.
fn most(p: &str) -> u32 { if p.starts_with("/data/user") { 0o700 } else { 0o777 } }
/// What was bound to this path, or to a folder above it
fn lent(m: &HashMap<String, String>, p: &str) -> Option<String> {
    if m.is_empty() { return None; }
    let q = p.strip_prefix("/sdcard").map(|r| format!("/storage/emulated/0{r}"));
    let p = q.as_deref().unwrap_or(p);
    m.get(p).cloned().or_else(|| m.iter().find_map(|(k, h)| p.strip_prefix(k.as_str()).filter(|r| r.starts_with('/')).map(|r| format!("{h}{r}"))))
}
/// The number of a file. For the guest there is one disk only, so those in memory get numbers that the others do not have.
fn number(dev: u64, ino: u64) -> u64 { if dev == RAM.load(std::sync::atomic::Ordering::Relaxed) { ino | 1 << 52 } else { ino } }
static RAM: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
/// A folder that is only in memory, for the caches of the device in `data`, and how many bytes may be in it.
/// None if there is hardly any memory, or nothing but disks.
fn memory(data: &str) -> Option<(String, u64)> {
    let me = unsafe { libc::getuid() };
    let data = std::fs::canonicalize(data).ok()?;
    // a storage folder that was deleted and made again, or copied, is another device: a number in it tells them apart
    let t = data.join(".ram");
    if !t.exists() { let mut b = [0u8; 8]; super::random(&mut b); let _ = std::fs::write(&t, format!("{:016x}", u64::from_le_bytes(b))); }
    let name = |d: &std::path::Path| format!("tinydroid-{me}-{:016x}", d.to_string_lossy().bytes().chain(std::fs::read(d.join(".ram")).unwrap_or_default()).fold(0xcbf2_9ce4_8422_2325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100_0000_01b3)));
    let mine = name(&data);
    let free = std::fs::read_to_string("/proc/meminfo").ok()?.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.trim().split(' ').next()?.parse::<u64>().ok())? << 10;
    for base in ["/dev/shm".to_string(), std::env::var("XDG_RUNTIME_DIR").unwrap_or_default()] {
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        if base.is_empty() || unsafe { libc::statfs(CString::new(base.as_str()).ok()?.as_ptr(), &mut s) } != 0 || s.f_type as u64 != 0x0102_1994 { continue; }
        let d = format!("{base}/{mine}");
        let had = std::fs::symlink_metadata(&d).is_ok();
        let most = disk::most(free.min(s.f_bavail as u64 * s.f_bsize as u64));
        if disk::safe() || most < if had { 8 << 20 } else { 32 << 20 } && std::env::var_os("TINYDROID_RAM").is_none() || most == 0 {
            if had { let _ = std::fs::remove_dir_all(&d); }
            continue;
        }
        // everybody can write there: only a folder that is ours alone will do
        let _ = std::fs::DirBuilder::new().mode(0o700).create(&d);
        if !std::fs::symlink_metadata(&d).map_or(false, |m| m.is_dir() && m.uid() == me && m.mode() & 0o77 == 0) { continue; }
        // what belongs to a device that somebody has deleted goes
        let _ = std::os::unix::fs::symlink(&data, format!("{d}/.data"));
        for n in names(&base).unwrap_or_default() { let o = format!("{base}/{n}"); if n.starts_with(&format!("tinydroid-{me}-")) && std::fs::symlink_metadata(&o).map_or(false, |m| m.uid() == me) && std::fs::read_link(format!("{o}/.data")).map_or(false, |t| !t.exists() || name(&t) != n) { let _ = std::fs::remove_dir_all(o); } }
        RAM.store(std::fs::metadata(&d).map_or(u64::MAX, |m| m.dev()), std::sync::atomic::Ordering::Relaxed);
        return Some((d, most));
    }
    None
}
fn walk(d: &str, f: &mut dyn FnMut(String, std::fs::Metadata)) { for n in names(d).unwrap_or_default() { let p = format!("{d}/{n}"); match std::fs::symlink_metadata(&p) { Ok(m) if m.is_dir() => walk(&p, f), Ok(m) if m.is_file() => f(p, m), _ => {} } } }
/// For ahead.rs: flags and mode
fn plain(p: *const u8, w: [u32; 3]) -> ahead::Got { let fd = unsafe { libc::open(p as *const libc::c_char, w[0] as i32, w[1] as libc::c_uint) }; if fd < 0 { Err(last() as u32) } else { Ok(fd as isize) } }
pub fn shut(h: isize) { unsafe { libc::close(h as i32); } }
fn e(x: std::io::Error) -> i32 { x.raw_os_error().unwrap_or(5) }
fn last() -> i32 { std::io::Error::last_os_error().raw_os_error().unwrap_or(5) }
/// What is in a directory. The C library would let the kernel write into its heap, which may be locked (see cold.rs).
pub fn names(p: &str) -> Result<Vec<String>, i32> {
    let fd = unsafe { libc::open(CString::new(p).map_err(|_| EINVAL)?.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 { return Err(last()); }
    let mut v = vec![];
    let mut b = [0u64; 512];
    loop {
        let n = unsafe { libc::syscall(libc::SYS_getdents64, fd, b.as_mut_ptr(), 4096) };
        if n <= 0 { break; }
        let d = unsafe { std::slice::from_raw_parts(b.as_ptr() as *const u8, n as usize) };
        let mut i = 0;
        while i + 19 < d.len() {
            let l = u16::from_le_bytes([d[i + 16], d[i + 17]]) as usize;
            let name = d[i + 19..i + l].split(|c| *c == 0).next().unwrap_or(&[]);
            if name != b"." && name != b".." { v.push(String::from_utf8_lossy(name).into_owned()); }
            i += l;
        }
    }
    unsafe { libc::close(fd); }
    Ok(v)
}
impl Fs for HostFs {
    fn open(&mut self, path: &str, flags: i32, mode: u32) -> Result<u32, i32> {
        self.letters(path, false);
        let (p, w) = self.real(path);
        if !w && flags & 3 != 0 { return Err(30); }
        let there = std::fs::metadata(&p);
        if there.as_ref().is_ok_and(|m| m.is_dir()) { return Err(EISDIR); }
        // root could write to it all the same, but no app is root
        if flags & 3 != 0 && there.as_ref().is_ok_and(|m| m.permissions().readonly()) { return Err(EACCES); }
        // creation flags are the same on every Linux, the rest is ours
        let f = (flags & (3 | O_CREAT | O_EXCL | O_TRUNC)) | libc::O_CLOEXEC;
        let (q, k) = (CString::new(p.clone()).map_err(|_| EINVAL)?, ahead::key(p.as_bytes()));
        let fd = match ahead::open(k, q.as_bytes_with_nul(), [f as u32, (mode | 0o600) & most(path), 0], there.is_err() && flags & O_CREAT == 0, plain) { Ok(fd) => fd as i32, Err(ahead::LATER) => return Err(SOON), Err(e) => { unsafe { *libc::__errno_location() = e as i32; } -1 } };
        if fd >= 0 { ahead::note(k, flags & (3 | O_CREAT) != 0); }
        if std::env::var("TINYDROID_FILES").is_ok() { println!("file {} {path} {}", if fd < 0 { "none" } else { "open" }, std::fs::metadata(&p).map_or(0, |m| m.len())); }
        if fd < 0 { return Err(last()); }
        let i = self.fds.iter().position(|x| x.is_none()).unwrap_or_else(|| { self.fds.push(None); self.fds.len() - 1 });
        let ram = self.inside(&p) && std::fs::symlink_metadata(&p).map_or(false, |m| m.is_file());
        let name = norm(path);
        let name = if let Some(r) = name.strip_prefix("/sdcard") { format!("/storage/emulated/0{r}") } else { name };
        self.fds[i] = Some(F { fd, name, ram, mapped: false });
        Ok(i as u32)
    }
    fn close(&mut self, h: u32) { if let Ok(fd) = self.fd(h) { unsafe { libc::close(fd); } self.fds[h as usize] = None; } }
    fn read(&mut self, h: u32, off: u64, b: &mut [u8]) -> Result<usize, i32> { let n = unsafe { libc::pread(self.fd(h)?, b.as_mut_ptr() as _, b.len(), off as i64) }; if n < 0 { Err(last()) } else { Ok(n as usize) } }
    fn write(&mut self, h: u32, off: u64, b: &[u8]) -> Result<usize, i32> {
        let mut n = unsafe { libc::pwrite(self.fd(h)?, b.as_ptr() as _, b.len(), off as i64) };
        // no room in memory, but maybe on the disk
        if n < 0 && last() == 28 && self.fds[h as usize].as_ref().map_or(false, |f| f.ram) { self.spill(h)?; n = unsafe { libc::pwrite(self.fd(h)?, b.as_ptr() as _, b.len(), off as i64) }; }
        if n < 0 { return Err(last()); }
        let f = self.fds[h as usize].as_ref().unwrap();
        disk::wrote(&f.name, n as usize, f.ram);
        if f.ram { self.grown += n as u64; if off + n as u64 > disk::BIG { let _ = self.spill(h); } else if self.grown > self.most / 4 { self.tidy(); } }
        Ok(n as usize)
    }
    fn fsync(&mut self, h: u32) {
        let Some(Some(f)) = self.fds.get(h as usize) else { return };
        if f.ram { return; }
        if disk::safe() { unsafe { libc::fdatasync(f.fd); } return; }
        // what follows in the next seconds goes along
        let mut s: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(f.fd, &mut s) } != 0 { return; }
        if let std::collections::btree_map::Entry::Vacant(v) = self.later.entry(s.st_ino as u64) { let d = unsafe { libc::fcntl(f.fd, libc::F_DUPFD_CLOEXEC, 0) }; if d >= 0 { v.insert((d, 0)); } }
        if self.later.len() > 64 { self.sync(); }
    }
    fn patience(&mut self, who: u32) { ahead::WHO.store(who, Relaxed); }
    fn gone(&mut self, who: u32) { ahead::gone(who); }
    fn hasty(&mut self) { ahead::WHO.store(ahead::NOBODY, Relaxed); }
    fn errand(&mut self) -> Option<Box<dyn FnOnce() + Send>> { ahead::errand() }
    fn soon(&self) -> u64 { if ahead::waits() { ahead::LOOK } else { u64::MAX } }
    fn turn(&mut self, now: u64) {
        ahead::sweep();
        if self.later.is_empty() { return; }
        self.later.retain(|_, x| {
            if x.1 == 0 { x.1 = now + LATER; }
            if now < x.1 { return true; }
            // the disk is told to begin; nobody waits for it
            unsafe { libc::sync_file_range(x.0, 0, 0, 2); libc::close(x.0); }
            false
        });
    }
    fn fstat(&mut self, h: u32) -> Result<Stat, i32> {
        let mut s: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(self.fd(h)?, &mut s) } < 0 { return Err(last()); }
        Ok(Stat { mode: s.st_mode, size: s.st_size as u64, mtime: s.st_mtime * 1000 + s.st_mtime_nsec / 1_000_000, ino: number(s.st_dev as u64, s.st_ino as u64), nlink: s.st_nlink as u32 })
    }
    fn stat(&mut self, path: &str, follow: bool) -> Result<Stat, i32> { self.letters(path, false); let p = self.real(path).0; (if follow || self.inside(&p) { std::fs::metadata(p) } else { std::fs::symlink_metadata(p) }).map(|m| Self::st(&m)).map_err(e) }
    fn truncate(&mut self, h: u32, len: u64) -> Result<(), i32> {
        if unsafe { libc::ftruncate(self.fd(h)?, len as i64) } < 0 { Err(last()) } else { Ok(()) }
    }
    fn sync(&mut self) { for (_, (d, _)) in std::mem::take(&mut self.later) { unsafe { libc::sync_file_range(d, 0, 0, 2); libc::close(d); } } }
    fn list(&mut self, path: &str) -> Result<Vec<String>, i32> { self.letters(path, true); let mut v = names(&self.real(path).0)?; if crate::vault::above(path) { v.retain(|n| !crate::vault::ours(&format!("{}/{n}", norm(path)))); } let pre = format!("{}/", norm(path)); v.extend(self.extra.keys().filter_map(|k| k.strip_prefix(&pre)).filter(|k| !k.contains('/')).map(|k| k.to_string())); if self.pc.is_some() && matches!(pre.as_str(), "/sdcard/" | "/storage/emulated/0/") { v.push("Computer".into()); } v.sort(); v.dedup(); Ok(v) }
    fn mkdir(&mut self, path: &str) -> Result<(), i32> { let (p, w) = self.real(path); if !w { return Err(30); } std::fs::DirBuilder::new().mode(most(path)).create(p).map_err(e) }
    fn remove(&mut self, path: &str, dir: Option<bool>) -> Result<(), i32> {
        let (p, w) = self.real(path);
        if !w { return Err(30); }
        let m = std::fs::symlink_metadata(&p).map_err(e)?;
        let is = m.is_dir();
        ahead::note(ahead::key(p.as_bytes()), true);
        // nobody will miss it on the disk: a database that is busy makes a journal and deletes it a hundred times a second
        if !is && m.nlink() == 1 { if let Some((d, _)) = self.later.remove(&m.ino()) { unsafe { libc::close(d); } } }
        if let Some(t) = self.link(&p) { if dir != Some(true) { let _ = std::fs::remove_file(t); } }
        // the folder of a cache has a place on the disk as well
        if is && self.inside(&p) && dir != Some(false) { let r = std::fs::remove_dir(&p).map_err(e); if r.is_ok() { let g = &p[self.ram.len()..]; if self.seen.borrow_mut().remove(g) { let _ = std::fs::remove_dir(format!("{}{g}", self.data)); } } return r; }
        if is { if dir == Some(false) { return Err(EISDIR); } std::fs::remove_dir(p).map_err(e) } else { if dir == Some(true) { return Err(ENOTDIR); } std::fs::remove_file(p).map_err(e) }
    }
    fn rename(&mut self, a: &str, b: &str) -> Result<(), i32> { if crate::vault::above(a) { return Err(16); } let (a, w) = self.real(a); let (b, x) = self.real(b); if !w || !x { return Err(30); } self.shift(&a, &b) }
    fn set_mtime(&mut self, p: &str, ms: i64) -> Result<(), i32> { let f = std::fs::File::open(self.real(p).0).map_err(e)?; f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms.max(0) as u64)).map_err(e) }
    fn set_mode(&mut self, p: &str, mode: u32) -> Result<(), i32> {
        let (p, w) = self.real(p);
        if !w { return Err(30); }
        let m = std::fs::metadata(&p).map_err(e)?;
        // nobody else on this computer may write there because an app says so, and what is in a folder has to go when the app goes
        let mode = mode & 0o755 | if m.is_dir() { 0o700 } else { 0 };
        if m.mode() & 0o777 == mode { Ok(()) } else { std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).map_err(e) }
    }
    fn readlink(&mut self, p: &str) -> Result<String, i32> { let p = self.real(p).0; if self.inside(&p) { return Err(EINVAL); } std::fs::read_link(p).map(|p| p.to_string_lossy().into_owned()).map_err(e) }
    fn map(&mut self, h: u32, off: u64, len: usize, write: bool, shared: bool) -> Result<*mut u8, i32> {
        let pg = off & 4095;
        if write && shared { if let Some(Some(f)) = self.fds.get_mut(h as usize) { f.mapped = true; } }
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len + pg as usize, libc::PROT_READ | if write { libc::PROT_WRITE } else { 0 }, /* only reading looks the same either way, and `exact` wants it private */ if shared && write { libc::MAP_SHARED } else { libc::MAP_PRIVATE }, self.fd(h)?, (off - pg) as i64) };
        if p == libc::MAP_FAILED { return Err(last()); }
        // Random access: no read-ahead, so untouched pages never become resident
        if !write { note(p as usize, len + pg as usize); }
        unsafe { libc::madvise(p, len, libc::MADV_RANDOM); }
        if !write { super::exact(p as usize, len + pg as usize); }
        #[cfg(feature = "lazy")]
        if !write && len > 65536 { hide(p as usize, len); }
        unsafe { Ok((p as *mut u8).add(pg as usize)) }
    }
    fn unmap(&mut self, p: *mut u8, len: usize) { let a = p as usize & !4095; put(a, len + (p as usize - a), None); unsafe { libc::munmap(a as *mut _, len + (p as usize - a)); } }
    fn mmap(&mut self, a: u64, n: usize, prot: i32, flags: i32, h: Option<u32>, off: u64) -> Result<u64, i32> {
        let fd = match h { Some(h) => self.fd(h)?, None => -1 };
        // code of the guest is only read, and a file in memory may lie where nothing can be run
        let prot = prot & 3;
        if let (3, 1, Some(h)) = (prot, flags & 3, h) { if let Some(Some(f)) = self.fds.get_mut(h as usize) { f.mapped = true; } }
        // a fixed address must lie in what the guest has, or in empty space
        // sharing what nobody can write to is the same as having it private
        let flags = if h.is_some() && flags & 3 == 1 && prot & 2 == 0 && unsafe { libc::fcntl(fd, libc::F_GETFL) } & 3 == 0 { flags & !1 | 2 } else { flags };
        let fixed = flags & 0x10_0010 != 0;
        let flags = flags & !0x10_0000 | if flags & 0x10 != 0 && !ours(a as usize, a as usize + up(n)) { 0x10_0000 } else { 0 };
        let place = if fixed || n == 0 { None } else { find(up(n)) };
        if fixed { if prot != 0 && h.is_none() { enter(a as usize, a as usize + up(n)); } if kept(a as usize) { crate::cold::gone(a as usize, up(n)); } }
        let (a, flags) = match place { Some(p) => (p as u64, flags | 0x10), None => (a, flags) };
        let p = unsafe { libc::mmap(a as *mut _, n, prot, flags & 0x10_007f | if h.is_none() { libc::MAP_ANONYMOUS } else { 0 } | libc::MAP_NORESERVE, fd, off as i64) };
        if p == libc::MAP_FAILED { let e = last(); if let Some(p) = place { leave(p, up(n)); } return Err(e); }
        // private pages that somebody writes to, now or later (see mprotect)
        if kept(p as usize) { crate::cold::guest(p as usize, up(n), prot, h.is_some(), flags & 1 == 0 && (h.is_none() || prot & 2 != 0)); }
        put(p as usize, n, Some(M { end: 0, anon: h.is_none() && flags & 2 != 0, clean: h.is_some() && prot & 2 == 0, prot, private: flags & 1 == 0 }));
        if h.is_some() && prot & 2 == 0 { unsafe { libc::madvise(p, n, libc::MADV_RANDOM); } super::exact(p as usize, n); }
        Ok(p as u64)
    }
    fn munmap(&mut self, a: u64, n: usize) {
        let l = carve(&mut MAPS.lock().unwrap(), a as usize, a as usize + up(n));
        for (k, m) in l { if inside(k) { crate::cold::gone(k, m.end - k); leave(k, m.end - k); } else { if caged(k) { crate::cold::gone(k, m.end - k); } unsafe { libc::munmap(k as *mut _, m.end - k); } } }
    }
    fn mprotect(&mut self, a: u64, n: usize, p: i32) {
        let p = p & 3;
        if !ours(a as usize, a as usize + up(n)) { eprintln!("mprotect of memory that is not the guest's: {a:x} {n:x}"); return; }
        if p != 0 { enter(a as usize, a as usize + up(n)); }
        crate::cold::whole(a as usize, up(n));
        let l = { let mut t = MAPS.lock().unwrap(); let l = carve(&mut t, a as usize, a as usize + up(n)); for (k, m) in &l { t.insert(*k, M { clean: m.clean && p & 2 == 0, prot: p, ..*m }); } l };
        unsafe { libc::mprotect(a as *mut _, n, p); }
        for (k, m) in l { if kept(k) { crate::cold::guest(k, m.end - k, p, !m.anon, m.anon || m.private && !(m.clean && p & 2 == 0)); } }
    }
    fn mremap(&mut self, a: u64, o: usize, n: usize, f: i32) -> Result<u64, i32> {
        let (x, o, n) = (a as usize, up(o), up(n));
        let mine = inside(x);
        crate::cold::whole(x, o);
        // in our own place there is never room behind a mapping: it moves to where there is
        let to = if mine && n > o && f & 1 != 0 { find(n) } else { None };
        let p = match to { Some(t) => unsafe { libc::mremap(a as *mut _, o, n, 3, t) }, None => unsafe { libc::mremap(a as *mut _, o, n, f & 1) } };
        if p == libc::MAP_FAILED { let e = last(); if let Some(t) = to { leave(t, n); } return Err(e); }
        let old = { let mut t = MAPS.lock().unwrap(); carve(&mut t, x, x + o) };
        let m = old.first().map(|x| x.1);
        put(p as usize, n, m);
        if mine { if p as usize != x { crate::cold::gone(x, o); leave(x, o); } else if n < o { crate::cold::gone(x + n, o - n); leave(x + n, o - n); } }
        else if caged(x) { if p as usize != x { crate::cold::gone(x, o); } else if n < o { crate::cold::gone(x + n, o - n); } }
        if let (true, Some(m)) = (kept(p as usize), m) { crate::cold::guest(p as usize, n, m.prot, !m.anon, m.anon || m.private && !m.clean); }
        Ok(p as u64)
    }
    fn move_to(&mut self, a: u64, o: usize, n: usize, to: u64) -> Result<u64, i32> {
        let (x, o, n, t) = (a as usize, up(o), up(n), to as usize);
        crate::cold::whole(x, o);
        // what the packer has in its hands of the place where it goes would be dropped there after the move
        crate::cold::whole(t, n);
        if unsafe { libc::mremap(x as *mut _, o, n, 3, t) } == libc::MAP_FAILED { return Err(last()); }
        crate::cold::gone(t, n);
        let m = { let mut k = MAPS.lock().unwrap(); carve(&mut k, x, x + o) }.first().map(|x| x.1);
        put(t, n, m);
        if kept(x) { crate::cold::gone(x, o); if inside(x) { leave(x, o); } }
        if let (true, Some(m)) = (kept(t), m) { crate::cold::guest(t, n, m.prot, !m.anon, m.anon || m.private && !m.clean); }
        Ok(to)
    }
    fn madvise(&mut self, a: u64, n: usize, k: i32) {
        // "free whenever you need it" is now: until then the pages would count as ours
        let k = if k == 8 { 4 } else { k };
        if matches!(k, 0..=4 | 8 | 9) && ours(a as usize, a as usize + up(n)) { unsafe { libc::madvise(a as *mut _, n, k); } }
    }
    fn zero(&mut self, a: u64, n: usize) -> bool {
        let (a, e) = (a as usize, a as usize + n);
        let ok = { let t = MAPS.lock().unwrap(); let mut at = a; for (_, m) in t.range(..=a).next_back().into_iter().chain(t.range(a + 1..e)) { if m.end <= at || !m.anon { break; } at = m.end; if at >= e { break; } } at >= e };
        ok && unsafe { libc::madvise(a as *mut _, n, libc::MADV_DONTNEED) == 0 }
    }
    fn forget(&mut self, d: &'static [u8]) { super::forget(d) }
    fn reclaim(&mut self, deep: bool, most: u64) -> (usize, usize, bool) { reclaim(deep, most) }
    fn scan(&mut self, on: bool) { crate::cold::scan(on) }
    fn look(&mut self, on: bool) { crate::cold::peek(on) }
    fn back(&mut self, most: u64) -> bool { crate::cold::back(most) }
    fn wake(&mut self, now: u64) { crate::cold::wake(now) }
    fn go_on(&mut self, now: u64) { crate::cold::go_on(now) }
    fn squeeze(&mut self, most: u64) -> u64 { crate::cold::squeeze(most) }
    fn cool(&mut self, now: u64, round: u64, java: usize, rest: bool, most: u64) { if round == 0 { crate::cold::relax() } else if round == u64::MAX { crate::cold::frames() } else { crate::cold::step(now, round, java, rest, most) } }
    fn mapped(&mut self, a: u64, n: usize) -> bool { let s = a & !4095; let e = (a + n as u64 + 4095) & !4095; let mut v = vec![0u8; ((e - s) / 4096) as usize]; unsafe { libc::mincore(s as *mut _, (e - s) as usize, v.as_mut_ptr()) == 0 } }
    fn space(&self) -> (u64, u64) {
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        if CString::new(self.data.as_str()).map_or(true, |p| unsafe { libc::statvfs(p.as_ptr(), &mut s) } != 0) { return (6 << 30, 16 << 30); }
        ((s.f_bavail as u64 * s.f_frsize as u64).min(64 << 30), (s.f_blocks as u64 * s.f_frsize as u64).min(128 << 30))
    }
}
