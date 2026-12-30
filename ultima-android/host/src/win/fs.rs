//! Folders of Windows behind the guest's paths. /system and /apex are read-only.
use super::api::*;
use super::keep::{Kept, LOOK};
use crate::ahead::{self, LATER as SOON};
use crate::disk;
use tinydroid_core::vfs::*;
use std::collections::HashMap;

/// The Linux error number that fits best.
pub fn errno(e: u32) -> i32 {
    match e {
        0 => 0,
        2 | 3 | 15 | 53 | 67 | 123 | 161 | 303 => ENOENT,
        5 | 19 | 32 | 33 | 1224 => 13, // access denied, write protected, somebody has it open, mapped
        6 => EBADF,
        17 => 18, // another disk
        8 | 14 | 1450 | 1455 => 12,
        39 | 112 | 1295 => 28, // (a quota is full, too)
        80 | 183 => 17,
        87 | 1006 | 131 => EINVAL,
        145 => 39,
        206 => 36,
        267 => ENOTDIR,
        998 => 14,
        SOON => tinydroid_core::vfs::SOON,
        _ => 5,
    }
}
pub fn last() -> i32 { errno(unsafe { GetLastError() }) }
/// Names that Windows does not take, the way Cygwin and WSL write them: one of its private characters for each.
fn tame(s: &str, o: &mut Vec<u16>) {
    let n = s.chars().count();
    for (i, c) in s.chars().enumerate() {
        match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\' | '\x01'..='\x1f' => o.push(0xf000 + c as u16),
            '.' | ' ' if i + 1 == n && s != "." && s != ".." => o.push(0xf000 + c as u16),
            c => { let mut b = [0; 2]; o.extend_from_slice(c.encode_utf16(&mut b)); }
        }
    }
}
fn wild(d: &[u16]) -> String { let v: Vec<u16> = d.iter().map(|c| if (0xf001..0xf080).contains(c) { c - 0xf000 } else { *c }).collect(); String::from_utf16_lossy(&v) }
/// An absolute path that the system takes as it is: no limit of 260 characters, no names of devices.
fn root(p: &str) -> Vec<u16> {
    let a = std::path::absolute(p).unwrap_or_else(|_| p.into());
    let a = a.to_string_lossy().replace('/', "\\");
    let a = if a.starts_with("\\\\?\\") { a } else if let Some(r) = a.strip_prefix("\\\\") { format!("\\\\?\\UNC\\{r}") } else { format!("\\\\?\\{a}") };
    a.trim_end_matches('\\').encode_utf16().collect()
}
fn z(p: &[u16]) -> Vec<u16> { let mut v = p.to_vec(); v.push(0); v }
/// A path for the calls that take one with a zero at the end, however long it is
pub fn long(p: &str) -> Vec<u16> { z(&root(p)) }
fn ms(t: Time) -> i64 { (((t.hi as u64) << 32 | t.lo as u64) as i64 - 116_444_736_000_000_000) / 10_000 }
fn time(ms: i64) -> Time { let t = (ms * 10_000 + 116_444_736_000_000_000) as u64; Time { lo: t as u32, hi: (t >> 32) as u32 } }
pub fn info(h: H) -> Option<Info> { let mut i = Info::default(); if unsafe { GetFileInformationByHandle(h, &mut i) } != 0 { Some(i) } else { None } }
pub fn size(h: H) -> u64 { info(h).map_or(0, |i| (i.hi as u64) << 32 | i.lo as u64) }
/// Everybody may do everything with a file that we have open, as on Linux.
fn raw(p: &[u16], access: u32, how: u32, flags: u32) -> Result<H, u32> { let h = unsafe { CreateFileW(z(p).as_ptr(), access, 7, 0, how, flags, 0) }; if h == BAD { Err(unsafe { GetLastError() }) } else { Ok(h) } }
/// The same for somebody who has nothing but the stack (ahead.rs): access, how, flags
fn plain(p: *const u16, w: [u32; 3]) -> ahead::Got { let h = unsafe { CreateFileW(p, w[0], 7, 0, w[1], w[2], 0) }; if h == BAD { Err(unsafe { GetLastError() }) } else { Ok(h as isize) } }
pub fn shut(h: isize) { unsafe { CloseHandle(h as H); } }
fn create(p: &[u16], access: u32, how: u32, flags: u32) -> Result<H, i32> { raw(p, access, how, flags).map_err(errno) }
fn done(ok: i32) -> Result<(), u32> { if ok != 0 { Ok(()) } else { Err(unsafe { GetLastError() }) } }
fn attr(p: &[u16]) -> u32 { unsafe { GetFileAttributesW(z(p).as_ptr()) } }

// ---- names. Windows keeps some things from happening that Linux does not mind ----
/// For tests under Wine, which is as easy as Linux: with TINYDROID_STRICT files behave as on Windows with a virus
/// scanner. The first attempts fail, what is mapped can be neither deleted nor cut off, and folders keep their names.
fn strict() -> bool { static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *S.get_or_init(|| super::wine() && std::env::var_os("TINYDROID_STRICT").is_some()) }
/// Virus scanners and the indexer open a file that is new for a moment, and until they are done it cannot be
/// renamed, deleted or replaced: ask again. `most`: when to give up, in ms; "access denied" may pass where nothing is forbidden.
/// Whoever can come back does (see `tinydroid_core::vfs::SOON`): to sleep here would stop all threads of the device.
fn patient<T>(ours: bool, most: u32, what: &[u16], mut f: impl FnMut() -> Result<T, u32>) -> Result<T, u32> {
    let mut ms = 1;
    let k = ahead::key(what);
    loop {
        let who = ahead::WHO.load(Relaxed);
        let back = who != ahead::NOBODY;
        #[allow(static_mut_refs)]
        let busy = unsafe { &mut BUSY };
        let i = if back { busy.iter().position(|x| x.0 == k) } else { None };
        let r = if strict() && if back { i.is_none() } else { ms < 4 } { Err(32) } else { f() };
        match r {
            // somebody opens it on the side
            Err(SOON) => return r,
            Err(e) if matches!(e, 32 | 33) || e == 5 && ours => match i {
                None if back => { if busy.len() > 63 { busy.remove(0); } busy.push((k, std::time::Instant::now())); return Err(SOON); }
                Some(i) if busy[i].1.elapsed().as_millis() < 2 * most as u128 => return Err(SOON),
                // that was long enough: what is tried now instead of it waits here
                Some(i) => { busy.remove(i); ahead::WHO.store(ahead::NOBODY, Relaxed); return Err(e); }
                None => { if ms > most { return Err(e); } unsafe { Sleep(ms); } ms *= 2; }
            },
            r => { if let Some(i) = i { busy.remove(i); } return r; }
        }
    }
}
use std::sync::atomic::Ordering::Relaxed;
/// What such threads wait for: a number for the name, and since when
static mut BUSY: Vec<(u64, std::time::Instant)> = Vec::new();
fn wait(ours: bool) -> u32 { if ours { 256 } else { 32 } }
/// Set something about a file. The last flag of deleting and renaming is unknown to Windows before 10 1809, all of it to FAT.
fn set(h: H, class: i32, flags: [u32; 2], v: &mut [u64]) -> Result<(), u32> {
    let n = if class == 21 { 4 } else { v.len() * 8 };
    let mut r = Err(0);
    for f in flags { unsafe { *(v.as_mut_ptr() as *mut u32) = f; r = done(SetFileInformationByHandle(h, class, v.as_ptr() as *const _, n as u32)); } if !matches!(r, Err(50 | 87)) { break; } }
    r
}
/// Delete a file or an empty folder: at once and with the meaning that has on Linux, also if it is marked as read-only.
pub fn erase(p: &[u16]) -> Result<(), u32> {
    let h = raw(p, 0x1_0000, 3, 0x0220_0000)?;
    let r = if strict() && super::mem::viewed(h) { Err(5) } else { set(h, 21, [0x13, 3], &mut [0]) };
    unsafe { CloseHandle(h); }
    r
}
/// The same for an empty folder, also where nobody knows that way: an old Windows, or a disk with FAT.
fn raze(p: &[u16]) -> Result<(), u32> { match erase(p) { Err(1 | 50 | 87 | 120) => done(unsafe { RemoveDirectoryW(z(p).as_ptr()) }), r => r } }
/// Give it another name, also over a file that is open.
pub fn shift(a: &[u16], b: &[u16]) -> Result<(), u32> {
    let h = raw(a, 0x1_0000, 3, 0x0220_0000)?;
    // flags, a folder that is not needed, the length of the name, the name
    let mut v = vec![0u64; (20 + b.len() * 2 + 2 + 7) / 8 + 1];
    unsafe { let p = v.as_mut_ptr() as *mut u8; *(p.add(16) as *mut u32) = (b.len() * 2) as u32; std::ptr::copy_nonoverlapping(b.as_ptr(), p.add(20) as *mut u16, b.len()); }
    let r = if strict() && attr(a) & DIR != 0 || strict() && raw(b, 0x80, 3, 0x0200_0000).map_or(false, |h| { let y = super::mem::viewed(h); unsafe { CloseHandle(h); } y }) { Err(5) } else { set(h, 22, [0x43, 3], &mut v) };
    unsafe { CloseHandle(h); }
    if matches!(r, Err(1 | 50 | 87 | 120)) { done(unsafe { MoveFileExW(z(a).as_ptr(), z(b).as_ptr(), 1) }) } else { r }
}
/// Make a file shorter or longer.
pub fn cut(h: H, len: u64) -> Result<(), u32> { if strict() && len < size(h) && super::mem::viewed(h) { Err(1224) } else { done(unsafe { SetFileInformationByHandle(h, 6, &len as *const _ as *const _, 8) }) } }
pub fn exists(p: &[u16]) -> bool { attr(p) != u32::MAX }
/// What has the new name goes: an empty folder for a folder, or our own views of a file. True if it is worth another try.
fn make_way(a: &[u16], b: &[u16]) -> bool {
    let (x, y) = (attr(a), attr(b));
    if x == u32::MAX || y == u32::MAX || String::from_utf16_lossy(a).to_lowercase() == String::from_utf16_lossy(b).to_lowercase() { return false; }
    if y & DIR != 0 { x & DIR != 0 && raze(b).is_ok() } else { release(b) }
}
/// Nobody may delete, replace or cut off a file that is mapped. If that is us, what we have of it is read from now on.
fn release(p: &[u16]) -> bool { raw(p, 0x80, 3, 0x0200_0000).map_or(false, |h| { let r = super::mem::let_go(h, true); unsafe { CloseHandle(h); } r }) }
/// A folder keeps its name as long as a file in it is open, no matter by whom. What is in it can move one by one.
fn carry(a: &[u16], b: &[u16]) -> Result<(), u32> {
    done(unsafe { CreateDirectoryW(z(b).as_ptr(), 0) })?;
    for n in names(a)? {
        if n == [46] || n == [46, 46] { continue; }
        let on = |p: &[u16]| { let mut v = p.to_vec(); v.push('\\' as u16); v.extend_from_slice(&n); v };
        let (x, y) = (on(a), on(b));
        match patient(true, 32, &x, || shift(&x, &y)) { Err(5 | 32) if attr(&x) & DIR != 0 => carry(&x, &y)?, r => r? }
    }
    patient(true, 256, a, || raze(a))
}
/// Copy a file that a browser or a virus scanner may still have in its hands. On the same disk it gets a second name
/// instead: a game of some gigabytes is not written again, and deleting either of the names leaves the other one.
pub fn copy(a: &str, b: &str) -> bool { !disk::safe() && unsafe { CreateHardLinkW(long(b).as_ptr(), long(a).as_ptr(), 0) } != 0 || patient(true, 512, &long(b), || done(unsafe { CopyFileW(long(a).as_ptr(), long(b).as_ptr(), 0) })).is_ok() }
/// What is in a folder, as Windows says it
fn names(p: &[u16]) -> Result<Vec<Vec<u16>>, u32> {
    let mut p = p.to_vec();
    p.extend("\\*".encode_utf16());
    let mut v = vec![];
    unsafe {
        let mut d: Find = std::mem::zeroed();
        let h = FindFirstFileExW(z(&p).as_ptr(), 1, &mut d, 0, 0, 2);
        if h == BAD { return Err(GetLastError()); }
        loop { v.push(d.name[..d.name.iter().position(|c| *c == 0).unwrap_or(260)].to_vec()); if FindNextFileW(h, &mut d) == 0 { break; } }
        FindClose(h);
    }
    Ok(v)
}
/// The kernel does not wait for our fault handler: every page of a buffer has to be there before it writes to it.
pub fn touch(p: *const u8, n: usize) { look(p, n); crate::cold::touch(p as usize, n); }
/// The same for what it only reads, at most cold::PART bytes: what is packed is only lent.
fn look(p: *const u8, n: usize) { if n == 0 { return; } let mut a = p as usize & !4095; let e = p as usize + n; while a < e { unsafe { ((a.max(p as usize)) as *const u8).read_volatile(); } a += 4096; } }
pub fn read_at(h: H, off: u64, b: &mut [u8]) -> Result<usize, i32> {
    touch(b.as_ptr(), b.len());
    let mut at = 0;
    while at < b.len() {
        let o = off + at as u64;
        let mut ov = Overlapped { lo: o as u32, hi: (o >> 32) as u32, ..Default::default() };
        let mut k = 0;
        if unsafe { ReadFile(h, b.as_mut_ptr().add(at), (b.len() - at).min(1 << 26) as u32, &mut k, &mut ov) } == 0 { match unsafe { GetLastError() } { 38 => break, e => return if at > 0 { Ok(at) } else { Err(errno(e)) } } }
        if k == 0 { break; }
        at += k as usize;
    }
    Ok(at)
}
pub fn write_at(h: H, off: u64, b: &[u8]) -> Result<usize, i32> {
    let mut at = 0;
    while at < b.len() {
        let part = (b.len() - at).min(crate::cold::PART);
        look(b[at..].as_ptr(), part);
        let o = off + at as u64;
        let mut ov = Overlapped { lo: o as u32, hi: (o >> 32) as u32, ..Default::default() };
        let mut k = 0;
        if unsafe { WriteFile(h, b.as_ptr().add(at), part as u32, &mut k, &mut ov) } == 0 { return if at > 0 { Ok(at) } else { Err(last()) }; }
        at += k as usize;
    }
    Ok(at)
}
const DIR: u32 = 0x10;
fn stat_of(i: &Info) -> Stat {
    let dir = i.attr & DIR != 0;
    Stat { mode: if dir { S_DIR | 0o771 } else { S_REG | if i.attr & 1 != 0 { 0o500 } else { 0o700 } }, size: if dir { 4096 } else { (i.hi as u64) << 32 | i.lo as u64 }, mtime: ms(i.written), ino: (i.ihi as u64) << 32 | i.ilo as u64, nlink: i.links.max(1) }
}
/// Address space of a file for everybody who only reads it, page by page as it is read.
pub fn map(p: &str) -> Result<&'static [u8], String> {
    let h = create(&root(p), 0x8000_0000, 3, 0).map_err(|e| format!("{p}: error {e}"))?;
    let n = size(h) as usize;
    let a = super::mem::whole(h, n).map_err(|e| format!("{p}: cannot map it, error {e}"));
    unsafe { CloseHandle(h); Ok(std::slice::from_raw_parts(a? as *const u8, n)) }
}

/// A path in the shared folder of the computer. What leads out of it by a link does not exist.
fn inside(pc: &[u16], r: &str) -> (Vec<u16>, bool) {
    use std::os::windows::ffi::OsStringExt;
    let path = |v: &[u16]| std::path::PathBuf::from(std::ffi::OsString::from_wide(v));
    let mut o = pc.to_vec();
    for c in r.split('/').filter(|c| !c.is_empty()) { o.push('\\' as u16); tame(c, &mut o); }
    let p = path(&o);
    let mut q = p.as_path();
    let real = loop { match std::fs::canonicalize(q) { Ok(x) => break x, Err(_) if std::fs::symlink_metadata(q).map_or(false, |m| m.file_type().is_symlink()) => break "\\".into(), Err(_) => match q.parent() { Some(x) => q = x, None => break "\\".into() } } };
    // the folder itself stays where it is, whatever the guest does
    if real.starts_with(path(pc)) { (o, !r.is_empty()) } else { let mut o = pc.to_vec(); o.extend("\\.outside\\x".encode_utf16()); (o, false) }
}
/// Where the guest sees that folder
const PC: &str = "/storage/emulated/0/Computer";
/// The number that Windows has for a file. Some disks have none for theirs (a "Dev Drive" says -1), and with FAT it changes when the file moves.
type Id = (u32, u32);
fn id(h: H) -> Option<Id> { info(h).and_then(|i| number(&i)) }
fn number(i: &Info) -> Option<Id> { Some((i.ihi, i.ilo)).filter(|i| *i != (0, 0) && *i != (u32::MAX, u32::MAX)) }
/// An open file: its name for the guest, whether Windows is asked to keep it in memory, and the number of one that lies where such files are
struct F { h: H, name: String, ram: bool, id: Option<Id> }
/// A file of a cache that is only in memory (keep.rs), and a handle of our own on it. `used`: which use of such files was the last of this one; `gone`: it has no name any
/// more, but somebody has it open.
struct Held { h: H, path: Vec<u16>, used: u64, at: std::time::Instant, kept: Kept, gone: bool }
/// Marked as temporary
const TEMP: u32 = 0x100;
pub struct HostFs { sys: Vec<u16>, data: Vec<u16>, extra: HashMap<String, Vec<u16>>, lent: bool, pc: Option<Vec<u16>>, links: HashMap<String, String>, fds: Vec<Option<F>>, trash: u32,
    /// by the number that Windows has for the file; how many bytes they may have, what was written to them since somebody looked, uses so far
    held: HashMap<Id, Held>, most: u64, grown: u64, uses: u64,
    /// those where something waits to be put into the file, and since when; when all of them were looked at
    late: Vec<Id>, since: u64, looked: u64, now: u64,
    /// the journals of databases that are open, by the name of the database
    journals: HashMap<String, Journal> }
/// `h`: one of its handles; `due`: the database was changed since; `there`: it is on the disk
struct Journal { h: u32, due: bool, there: bool }
impl HostFs {
    pub fn new(sys: &str, data: &str) -> HostFs {
        for d in ["data/data", "data/app", "data/local/tmp", "data/misc", "data/user/0", "data/user_de/0", "data/system", "sdcard", "storage/emulated/0/Android/obb", "storage/emulated/0/Android/data", "mnt"] { let _ = std::fs::create_dir_all(format!("{data}/{d}")); }
        // Windows gives links only to administrators, so the image has a list of them
        let links = crate::disk::text(format!("{sys}/links.txt")).unwrap_or_default().lines().filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string()))).collect();
        let _ = std::fs::remove_dir_all(format!("{data}/.gone"));
        crate::folders(data);
        let mut m = [0u64; 8];
        m[0] = 64;
        let free = if unsafe { GlobalMemoryStatusEx(m.as_mut_ptr()) } != 0 { m[2] } else { 1 << 30 };
        HostFs { sys: root(sys), data: root(data), extra: HashMap::new(), lent: false, pc: None, links, fds: vec![], trash: 0, held: HashMap::new(), most: disk::most(free).max(1 << 20), grown: 0, uses: 0, late: vec![], since: 0, looked: 0, now: 0, journals: HashMap::new() }
    }
    /// Does it have to be on the disk? What is in a cache can be fetched again, a journal is gone in a moment.
    fn brief(p: &str) -> bool { !disk::safe() && (disk::cache(p).is_some() || disk::shared(p) || disk::journal(p)) }
    fn hold(&mut self, h: H, p: &[u16]) {
        let (Some(i), Some(k)) = (info(h), id(h)) else { return };
        self.uses += 1;
        if let Some(x) = self.held.get_mut(&k) { x.used = self.uses; x.at = std::time::Instant::now(); return; }
        if i.attr & TEMP == 0 { mark(h, i.attr & 0x27 | TEMP); }
        // so many small files that the handles cost more than they are worth: Windows writes the oldest, and they stay
        if self.held.len() >= 4096 { let mut v: Vec<(u64, Id)> = self.held.iter().map(|(k, x)| (x.used, *k)).collect(); v.sort(); for (_, k) in &v[..1024] { disk::wrote("(files of caches)", self.held[k].kept.len() as usize, false); self.drop_held(Some(*k)); } }
        let (me, mut d) = (unsafe { GetCurrentProcess() }, 0);
        if unsafe { DuplicateHandle(me, h, me, &mut d, 0, 0, 2) } != 0 { self.held.insert(k, Held { h: d, path: p.to_vec(), used: self.uses, at: std::time::Instant::now(), kept: Kept::new(d), gone: false }); }
    }
    /// Which of the files that are held is this?
    fn held(&self, p: &[u16]) -> Option<Id> { if self.held.is_empty() { return None; } let h = raw(p, 0x80, 3, 0x0200_0000).ok()?; let i = id(h); unsafe { CloseHandle(h); } i.filter(|k| self.held.contains_key(k)) }
    /// From now on Windows does with it what it wants.
    fn drop_held(&mut self, k: Option<Id>) { if let Some(mut x) = k.and_then(|k| self.held.remove(&k)) { let _ = x.kept.flush(x.h); drop(x.kept); unsafe { CloseHandle(x.h); } } }
    fn in_use(&self, k: Id) -> bool { self.fds.iter().flatten().any(|f| f.id == Some(k)) }
    /// Somebody is about to look at this file in a way of his own: what waits goes into it.
    fn put(&mut self, k: Id) { if let Some(i) = self.late.iter().position(|x| *x == k) { self.late.swap_remove(i); if let Some(x) = self.held.get_mut(&k) { let _ = x.kept.flush(x.h); } } }
    fn put_all(&mut self) { while let Some(k) = self.late.last().copied() { self.put(k); } }
    fn due(&mut self, h: u32) { if !self.late.is_empty() { if let Some(k) = self.fds.get(h as usize).and_then(|f| f.as_ref()).and_then(|f| f.id) { self.put(k); } } }
    /// The file may be longer than the system knows.
    /// What the guest calls it, without detours
    fn called(&self, path: &str) -> String { let n = norm(path); if let Some(r) = n.strip_prefix("/sdcard") { format!("/storage/emulated/0{r}") } else { n } }
    /// If this is the journal of a database, its transaction is over. Did the disk have it?
    fn over(&mut self, h: u32) -> bool {
        let Some(Some(f)) = self.fds.get(h as usize) else { return false };
        let Some(j) = f.name.strip_suffix("-journal").and_then(|d| self.journals.get_mut(d)) else { return false };
        j.due = false;
        std::mem::take(&mut j.there)
    }
    /// `name`: for the guest. A disk that has no numbers for its files says the same for all of them, and to SQLite all databases would be one.
    fn stat_of(&self, i: &Info, name: &str) -> Stat {
        let mut s = stat_of(i);
        if !self.late.is_empty() { if let Some(x) = self.held.get(&(i.ihi, i.ilo)) { s.size = s.size.max(x.kept.len()); } }
        if number(i).is_none() { s.ino = norm(name).bytes().fold(0xcbf2_9ce4_8422_2325, |h, c| (h ^ c as u64).wrapping_mul(0x100_0000_01b3)) | 1; }
        s
    }
    /// A file of a cache that has become a file like any other: a download. Windows may write it.
    fn settle(&mut self, h: u32) {
        let Some(k) = self.fd(h).ok().and_then(id) else { return };
        self.put(k);
        for f in self.fds.iter_mut().flatten() { if f.ram && f.id == Some(k) { f.ram = false; mark(f.h, 0x80); } }
        self.drop_held(Some(k));
    }
    /// The files of caches, the last one that was used first; those behind `keep` go. `end`: of this process, so none of them is ever written.
    fn thin(&mut self, end: bool, mut keep: impl FnMut(u64) -> bool) {
        self.put_all();
        let mut v: Vec<(Id, u64, u64)> = self.held.iter().map(|(k, x)| (*k, x.used, x.kept.len())).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (k, _, n) in v {
            if keep(n) || self.in_use(k) { continue; }
            let (p, x) = (self.held[&k].path.clone(), &self.held[&k]);
            // somebody will come back for it: Windows may write it
            if !end && x.at.elapsed().as_secs() < disk::YOUNG && !self.fleeting(&p) { mark(x.h, 0x80); disk::wrote("(files of caches)", n as usize, false); } else if self.held(&p) == Some(k) { self.held.get_mut(&k).unwrap().kept.forget(); let _ = erase(&p); }
            self.drop_held(Some(k));
        }
    }
    /// (disk.rs says what that is) A path of this computer
    fn fleeting(&self, p: &[u16]) -> bool { p.strip_prefix(self.data.as_slice()).is_some_and(|r| disk::fleeting(&wild(r).replace('\\', "/"))) }
    fn there(&self, p: &str) -> bool { attr(&self.real(p).0) != u32::MAX }
    /// Somebody looks for a font that the image does not have, or at all of them.
    fn letters(&mut self, path: &str, all: bool) {
        if self.lent || !path.starts_with("/system/fonts") || !all && self.there(path) { return; }
        self.lent = true;
        for (n, h) in crate::fonts::lent() { if !self.there(&n) { self.bind(&n, &h); } }
    }
    pub fn bind(&mut self, guest: &str, host: &str) { self.extra.insert(guest.into(), root(host)); }
    /// Let the guest see a folder of this computer.
    pub fn share(&mut self, host: &str) -> Result<(), String> { use std::os::windows::ffi::OsStrExt; let p = std::fs::canonicalize(host).map_err(|e| format!("{host}: {e}"))?; if !p.is_dir() { return Err(format!("{host} is not a folder")); } let mut v: Vec<u16> = p.as_os_str().encode_wide().collect(); while v.last() == Some(&('\\' as u16)) { v.pop(); } self.pc = Some(v); Ok(()) }
    fn real(&self, p: &str) -> (Vec<u16>, bool) {
        let mut p = norm(p);
        if crate::vault::ours(&p) { let mut o = self.data.clone(); o.extend("\\.none\\x".encode_utf16()); return (o, false); }
        if !self.extra.is_empty() {
            // bound to this path, or to a folder above it
            let q = p.strip_prefix("/sdcard").map(|r| format!("/storage/emulated/0{r}")).unwrap_or_else(|| p.clone());
            if let Some(h) = self.extra.get(&q) { return (h.clone(), false); }
            if let Some((h, r)) = self.extra.iter().find_map(|(k, h)| q.strip_prefix(k.as_str()).filter(|r| r.starts_with('/')).map(|r| (h, r))) { let mut o = h.clone(); for c in r.split('/').filter(|c| !c.is_empty()) { o.push('\\' as u16); tame(c, &mut o); } return (o, false); }
        }
        let ro = p == "/system" || p.starts_with("/system/") || p == "/apex" || p.starts_with("/apex/") || p.starts_with("/vendor") || p.starts_with("/product");
        if ro { for _ in 0..4 { match self.links.get(&p) { Some(t) if t.starts_with('/') => p = t.clone(), Some(t) => p = norm(&format!("{}/{t}", p.rsplit_once('/').map_or("", |x| x.0))), None => break } } }
        else if let Some(r) = p.strip_prefix("/sdcard") { p = format!("/storage/emulated/0{r}"); }
        if let (Some(pc), Some(r)) = (&self.pc, p.strip_prefix(PC)) { if r.is_empty() || r.starts_with('/') { return inside(pc, r); } }
        let mut o = if ro { self.sys.clone() } else { self.data.clone() };
        for c in p.split('/').filter(|c| !c.is_empty()) { o.push('\\' as u16); tame(c, &mut o); }
        (o, !ro)
    }
    /// Where a file of the guest lies here, for looking at it from outside
    pub fn host(&self, p: &str) -> Vec<u16> { self.real(p).0 }
    pub fn fd(&self, h: u32) -> Result<H, i32> { self.fds.get(h as usize).and_then(|x| x.as_ref()).map(|x| x.h).ok_or(EBADF) }
    /// Is this in our own storage and not in a folder of the user?
    fn ours(&self, p: &[u16]) -> bool { p.starts_with(&self.data) }
    /// Take a file away whose data somebody still uses.
    fn unlink(&mut self, p: &[u16]) -> Result<(), i32> {
        let ours = self.ours(p);
        let e = match patient(ours, wait(ours), p, || match erase(p) { Err(5 | 1224) if release(p) => erase(p), r => r }) { Ok(()) => return Ok(()), Err(e @ (2 | 3 | SOON)) => return Err(errno(e)), Err(e) => e };
        // an old Windows, or a disk with FAT: the name stays until everybody has closed the file, so it moves out of the way first
        let mut t = self.data.clone();
        t.extend("\\.gone".encode_utf16());
        unsafe {
            let a = attr(p);
            if a != u32::MAX && a & 1 != 0 { SetFileAttributesW(z(p).as_ptr(), a & !1); }
            CreateDirectoryW(z(&t).as_ptr(), 0);
            self.trash += 1;
            t.extend(format!("\\{}-{}", std::process::id(), self.trash).encode_utf16());
            if MoveFileExW(z(p).as_ptr(), z(&t).as_ptr(), 1) != 0 { DeleteFileW(z(&t).as_ptr()); return Ok(()); }
            if DeleteFileW(z(p).as_ptr()) != 0 { Ok(()) } else { Err(errno(e)) }
        }
    }
}
impl HostFs {
    fn remove_(&mut self, path: &str, dir: Option<bool>) -> Result<(), i32> {
        let (p, w) = self.real(path);
        if !w { return Err(30); }
        let a = unsafe { GetFileAttributesW(z(&p).as_ptr()) };
        if a == u32::MAX { return Err(last()); }
        if a & DIR == 0 { return if dir == Some(true) { Err(ENOTDIR) } else {
            ahead::note(ahead::key(&p), true);
            let k = self.held(&p);
            let open = k.is_some_and(|k| self.in_use(k));
            // whoever has it open goes on with it, as long as it takes
            if let (Some(k), false) = (k, open) { self.held.get_mut(&k).unwrap().kept.forget(); }
            let r = self.unlink(&p);
            if r.is_ok() { if open { let x = self.held.get_mut(&k.unwrap()).unwrap(); x.gone = true; x.path.clear(); } else { self.drop_held(k); } }
            r
        }; }
        if dir == Some(false) { return Err(EISDIR); }
        let o = self.ours(&p);
        patient(o, wait(o), &p, || raze(&p)).map_err(errno)
    }
    fn rename_(&mut self, a: &str, b: &str) -> Result<(), i32> {
        if crate::vault::above(a) { return Err(16); }
        let (old, new) = (self.held(&self.real(a).0), self.held(&self.real(b).0));
        let (from, stays) = (self.real(a).0, disk::cache(&norm(b)).is_some());
        // what it replaces is not needed any more, and some systems replace nothing that is open
        if new != old { self.drop_held(new); }
        self.move_(a, b)?;
        if self.held.is_empty() { return Ok(()); }
        // what leaves a cache is a file like any other from now on
        let to = self.real(b).0;
        let v: Vec<Id> = self.held.iter().filter(|(_, x)| x.path.starts_with(&from) && matches!(x.path.get(from.len()), None | Some(92))).map(|x| *x.0).collect();
        for k in v { if stays {
            let mut x = self.held.remove(&k).unwrap();
            let n = id(x.h).unwrap_or(k);
            let mut p = to.clone();
            p.extend_from_slice(&x.path[from.len()..]);
            x.path = p;
            if n != k { for f in self.fds.iter_mut().flatten() { if f.id == Some(k) { f.id = Some(n); } } for l in &mut self.late { if *l == k { *l = n; } } }
            self.held.insert(n, x);
        } else { let x = &self.held[&k]; mark(x.h, 0x80); disk::wrote(&norm(b), x.kept.len() as usize, false); self.drop_held(Some(k)); for f in self.fds.iter_mut().flatten() { if f.id == Some(k) { f.ram = false; } } } }
        Ok(())
    }
    fn open_(&mut self, path: &str, flags: i32, _mode: u32) -> Result<u32, i32> {
        let (p, w) = self.real(path);
        let write = flags & 3 != 0;
        if !w && write { return Err(30); }
        let a = unsafe { GetFileAttributesW(z(&p).as_ptr()) };
        if a != u32::MAX && a & DIR != 0 { return Err(EISDIR); }
        let make = w && flags & O_CREAT != 0;
        let how = if make && flags & O_EXCL != 0 { 1 } else if make { 4 } else { 3 };
        // marked as read-only: that does not pass
        if write && a != u32::MAX && a & 1 != 0 { return Err(13); }
        let ours = self.ours(&p);
        let name = self.called(path);
        let ram = write && ours && Self::brief(&name);
        let (k, q) = (ahead::key(&p), z(&p));
        let h = patient(ours, wait(ours), &p, || ahead::open(k, &q, [0x8000_0000 | if write { 0x4000_0000 } else { 0 }, how, if ram { TEMP } else { 0x80 }], a == u32::MAX && !make, plain).map(|h| h as H)).map_err(errno)?;
        ahead::note(k, write || make);
        if std::env::var_os("TINYDROID_FILES").is_some() { println!("file open {path} {}", size(h)); }
        let place = if ours && (disk::cache(&name).is_some() || disk::shared(&name)) { id(h) } else { None };
        if let Some(k) = place {
            self.put(k);
            self.uses += 1;
            // the number that another one had
            if self.held.get(&k).is_some_and(|x| id(x.h) != Some(k)) { self.drop_held(Some(k)); }
            if let Some(x) = self.held.get_mut(&k) { x.used = self.uses; x.at = std::time::Instant::now(); }
        }
        let i = self.fds.iter().position(|x| x.is_none()).unwrap_or_else(|| { self.fds.push(None); self.fds.len() - 1 });
        if ram { if let Some(d) = name.strip_suffix("-journal") {
            // one that was deleted since may still be open under this name
            let me = id(h);
            if me.is_none() || !self.journals.get(d).is_some_and(|j| self.fd(j.h).ok().and_then(id) == me) { self.journals.insert(d.into(), Journal { h: i as u32, due: false, there: false }); }
        } else if !disk::journal(&name) { self.hold(h, &p); } }
        self.fds[i] = Some(F { h, name, ram, id: place });
        if write && flags & O_TRUNC != 0 { let _ = self.truncate(i as u32, 0); }
        Ok(i as u32)
    }
    fn move_(&mut self, a: &str, b: &str) -> Result<(), i32> {
        let (a, w) = self.real(a);
        let (b, x) = self.real(b);
        if !w || !x { return Err(30); }
        let ours = self.ours(&a) && self.ours(&b);
        let folder = { let k = attr(&a); k != u32::MAX && k & DIR != 0 };
        if folder { ahead::forget(); } else { for p in [&a, &b] { ahead::note(ahead::key(p), true); } }
        match patient(ours, if folder { 32 } else { wait(ours) }, &a, || match shift(&a, &b) { Err(5 | 80 | 183 | 1224) if make_way(&a, &b) => shift(&a, &b), r => r }) {
            Ok(()) => Ok(()),
            Err(5 | 32) if folder && ours && attr(&b) == u32::MAX => carry(&a, &b).map_err(errno),
            Err(5 | 80 | 183) if folder && attr(&b) != u32::MAX => Err(if attr(&b) & DIR != 0 { 39 } else { ENOTDIR }),
            Err(5 | 32 | 33 | 80 | 183 | 1224) if !folder && self.unlink(&b).is_ok() && shift(&a, &b).is_ok() => Ok(()),
            Err(e) => Err(errno(e)),
        }
    }
}
/// Set the attributes of an open file.
fn mark(h: H, attr: u32) { let mut v = [0u64; 5]; v[4] = attr as u64; unsafe { SetFileInformationByHandle(h, 0, v.as_ptr() as *const _, 40); } }
impl Fs for HostFs {
    fn patience(&mut self, who: u32) { ahead::WHO.store(who, Relaxed); }
    fn gone(&mut self, who: u32) { ahead::gone(who); }
    fn hasty(&mut self) { ahead::WHO.store(ahead::NOBODY, Relaxed); }
    fn errand(&mut self) -> Option<Box<dyn FnOnce() + Send>> { ahead::errand() }
    fn open(&mut self, path: &str, flags: i32, mode: u32) -> Result<u32, i32> { self.letters(path, false); let r = self.open_(path, flags, mode); ahead::WHO.store(ahead::NOBODY, Relaxed); r }
    fn close(&mut self, h: u32) {
        let Some(f) = self.fds.get_mut(h as usize).and_then(|x| x.take()) else { return };
        if let (true, Some(k)) = (f.ram, f.id) {
            self.put(k);
            if let Some(x) = self.held.get_mut(&k) {
                // the system does not know when something was changed by way of a view
                if std::mem::take(&mut x.kept.written) { let mut t = Time { lo: 0, hi: 0 }; unsafe { GetSystemTimeAsFileTime(&mut t); SetFileTime(x.h, std::ptr::null(), std::ptr::null(), &t); } }
            }
        }
        // it has no name any more, and this was the last one who had it open, be it only to read
        if let Some(k) = f.id.filter(|k| !self.in_use(*k) && self.held.get(k).is_some_and(|x| x.gone)) { self.held.get_mut(&k).unwrap().kept.forget(); self.drop_held(Some(k)); }
        unsafe { CloseHandle(f.h); }
        // other connections may have the same one open
        if let Some(d) = f.name.strip_suffix("-journal").filter(|d| self.journals.get(*d).is_some_and(|j| j.h == h)) {
            match self.fds.iter().position(|x| x.as_ref().is_some_and(|x| x.name == f.name)) { Some(i) => self.journals.get_mut(d).unwrap().h = i as u32, None => { self.journals.remove(d); } }
        }
    }
    fn read(&mut self, h: u32, off: u64, b: &mut [u8]) -> Result<usize, i32> { self.due(h); read_at(self.fd(h)?, off, b) }
    fn write(&mut self, h: u32, off: u64, b: &[u8]) -> Result<usize, i32> {
        let f = self.fds.get(h as usize).and_then(|x| x.as_ref()).ok_or(EBADF)?;
        let n = match f.id.filter(|_| f.ram).and_then(|k| Some((k, self.held.get_mut(&k)?))) {
            Some((k, x)) => {
                x.kept.write(x.h, off, b, disk::shared(&f.name))?;
                if x.kept.waits() && !self.late.contains(&k) { if self.late.is_empty() { self.since = self.now; } self.late.push(k); }
                b.len()
            }
            None => write_at(f.h, off, b)?,
        };
        // in the mode PERSIST a journal is over when zeros stand where it begins, and another one begins there, too
        if off == 0 && !self.journals.is_empty() && self.over(h) && b.first() == Some(&0) { unsafe { FlushFileBuffers(self.fd(h)?); } }
        let f = self.fds[h as usize].as_ref().unwrap();
        disk::wrote(&f.name, n, f.ram);
        if f.ram && off + n as u64 > disk::BIG { self.settle(h); } else if f.ram { self.grown += n as u64; if self.grown > self.most / 4 { self.grown = 0; let (mut all, most) = (0, self.most / 4 * 3); self.thin(false, |n| { all += n; all <= most }); } } else if !self.journals.is_empty() { if let Some(j) = self.journals.get_mut(&f.name) { j.due = true; } }
        Ok(n)
    }
    /// Windows writes what is not marked as temporary within seconds on its own.
    fn fsync(&mut self, h: u32) { self.due(h); if disk::safe() { if let Ok(h) = self.fd(h) { unsafe { FlushFileBuffers(h); } } } }
    fn turn(&mut self, now: u64) {
        self.now = now;
        ahead::sweep();
        if !self.late.is_empty() && now > self.since + 2_000_000_000 { self.put_all(); }
        if !self.held.is_empty() && now > self.looked + LOOK { self.looked = now; for x in self.held.values() { x.kept.look(); } }
        if self.journals.is_empty() { return; }
        // a journal that outlives the call it was made for undoes what the disk may have already
        let mut v = vec![];
        for j in self.journals.values_mut() { if std::mem::take(&mut j.due) && !j.there { v.push(j.h); } }
        for h in v { if let Ok(f) = self.fd(h) { if size(f) > 0 { mark(f, 0x80); unsafe { FlushFileBuffers(f); } if let Some(Some(x)) = self.fds.get_mut(h as usize) { disk::wrote(&x.name, size(f) as usize, false); if let Some(j) = x.name.strip_suffix("-journal").and_then(|d| self.journals.get_mut(d)) { j.there = true; } } } } }
    }
    fn soon(&self) -> u64 { if !self.late.is_empty() { 2_100_000_000 } else if ahead::waits() { ahead::LOOK } else if !self.held.is_empty() { LOOK } else { u64::MAX } }
    /// The end of this process. Windows would write all of the caches now: small files that were used last may stay, the rest goes.
    fn sync(&mut self) { let mut all = 0; let mut n = 0; self.thin(true, |x| { if x > 512 << 10 || all + x > 8 << 20 { return false; } all += x; n += 1; true }); if all > 0 { disk::wrote(&format!("({n} files of caches)"), all as usize, false); } }
    fn fstat(&mut self, h: u32) -> Result<Stat, i32> { info(self.fd(h)?).map(|i| self.stat_of(&i, self.fds[h as usize].as_ref().map_or("", |f| &f.name))).ok_or_else(last) }
    fn stat(&mut self, path: &str, _follow: bool) -> Result<Stat, i32> {
        self.letters(path, false);
        let p = self.real(path).0;
        // opening is slow, and most of these questions are about files that do not exist
        // a name that nobody may look at is one that is about to go
        if attr(&p) == u32::MAX { return Err(match unsafe { GetLastError() } { 5 if self.ours(&p) => ENOENT, e => errno(e) }); }
        let h = create(&p, 0x80, 3, 0x0200_0000)?;
        let r = info(h).map(|i| self.stat_of(&i, &self.called(path))).ok_or_else(last);
        unsafe { CloseHandle(h); }
        r
    }
    fn truncate(&mut self, h: u32, len: u64) -> Result<(), i32> {
        let f = self.fd(h)?;
        let doit = || match cut(f, len) { Err(1224) if super::mem::let_go(f, false) => cut(f, len), r => r }.map_err(errno);
        // a journal without contents: the transaction is over, and what the next one writes into it is gone in a moment again
        if len == 0 && !self.journals.is_empty() && self.over(h) {
            mark(f, TEMP);
            doit()?;
            // The disk has this one. If the power failed now, it would undo what comes after it, or half of that.
            unsafe { FlushFileBuffers(f); }
            return Ok(());
        }
        match self.fds[h as usize].as_ref().and_then(|f| f.id).and_then(|k| self.held.get_mut(&k)) { Some(x) => x.kept.cut(x.h, len, doit), None => doit() }
    }
    fn list(&mut self, path: &str) -> Result<Vec<String>, i32> {
        self.letters(path, true);
        let p = self.real(path).0;
        let a = attr(&p);
        if a == u32::MAX { return Err(last()); }
        if a & DIR == 0 { return Err(ENOTDIR); }
        let mut v: Vec<String> = names(&p).map_err(errno)?.iter().map(|n| wild(n)).filter(|s| s != "." && s != "..").collect();
        let pre = format!("{}/", norm(path));
        v.extend(self.extra.keys().chain(self.links.keys()).filter_map(|k| k.strip_prefix(&pre)).filter(|k| !k.contains('/')).map(|k| k.to_string()));
        if self.pc.is_some() && matches!(pre.as_str(), "/sdcard/" | "/storage/emulated/0/") { v.push("Computer".into()); }
        if crate::vault::above(path) { v.retain(|n| !crate::vault::ours(&format!("{pre}{n}"))); }
        v.sort();
        v.dedup();
        Ok(v)
    }
    fn mkdir(&mut self, path: &str) -> Result<(), i32> { let (p, w) = self.real(path); if !w { return Err(30); } let o = self.ours(&p); let r = patient(o, wait(o), &p, || done(unsafe { CreateDirectoryW(z(&p).as_ptr(), 0) })).map_err(errno); ahead::WHO.store(ahead::NOBODY, Relaxed); r }
    fn remove(&mut self, path: &str, dir: Option<bool>) -> Result<(), i32> { let r = self.remove_(path, dir); ahead::WHO.store(ahead::NOBODY, Relaxed); r }
    fn rename(&mut self, a: &str, b: &str) -> Result<(), i32> { let r = self.rename_(a, b); ahead::WHO.store(ahead::NOBODY, Relaxed); r }
    fn set_mtime(&mut self, p: &str, t: i64) -> Result<(), i32> { let h = create(&self.real(p).0, 0x100, 3, 0x0200_0000)?; let t = time(t); let ok = unsafe { SetFileTime(h, std::ptr::null(), std::ptr::null(), &t) != 0 }; unsafe { CloseHandle(h); } if ok { Ok(()) } else { Err(5) } }
    fn readlink(&mut self, p: &str) -> Result<String, i32> { self.links.get(&norm(p)).cloned().ok_or(EINVAL) }
    fn map(&mut self, h: u32, off: u64, len: usize, write: bool, shared: bool) -> Result<*mut u8, i32> {
        self.due(h);
        let f = self.fd(h)?;
        let pg = off & 4095;
        super::mem::mmap(0, len + pg as usize, if write { 3 } else { 1 }, if shared { 1 } else { 2 }, Some((f, size(f))), off - pg).map(|a| (a + pg) as *mut u8)
    }
    fn unmap(&mut self, p: *mut u8, len: usize) { let a = p as usize & !4095; super::mem::munmap(a as u64, len + (p as usize - a)); }
    fn mmap(&mut self, a: u64, n: usize, prot: i32, flags: i32, h: Option<u32>, off: u64) -> Result<u64, i32> { let f = match h { Some(h) => { self.due(h); let f = self.fd(h)?; Some((f, size(f))) } None => None }; super::mem::mmap(a, n, prot, flags, f, off) }
    fn munmap(&mut self, a: u64, n: usize) { super::mem::munmap(a, n) }
    fn mprotect(&mut self, a: u64, n: usize, p: i32) { super::mem::mprotect(a, n, p) }
    fn mremap(&mut self, a: u64, o: usize, n: usize, f: i32) -> Result<u64, i32> { super::mem::mremap(a, o, n, f) }
    fn madvise(&mut self, a: u64, n: usize, k: i32) { if matches!(k, 4 | 8) { super::mem::discard(a as usize, super::mem::up(n)); } }
    fn zero(&mut self, a: u64, n: usize) -> bool { super::mem::zero(a as usize, n) }
    fn forget(&mut self, d: &'static [u8]) { super::forget(d) }
    fn reclaim(&mut self, deep: bool, most: u64) -> (usize, usize, bool) { super::mem::reclaim(deep, most) }
    fn scan(&mut self, on: bool) { crate::cold::scan(on) }
    fn look(&mut self, on: bool) { crate::cold::peek(on) }
    fn back(&mut self, most: u64) -> bool { crate::cold::back(most) }
    fn wake(&mut self, now: u64) { crate::cold::wake(now) }
    fn go_on(&mut self, now: u64) { crate::cold::go_on(now) }
    fn squeeze(&mut self, most: u64) -> u64 { crate::cold::squeeze(most) }
    fn cool(&mut self, now: u64, round: u64, java: usize, rest: bool, most: u64) { if round == 0 { crate::cold::relax() } else if round == u64::MAX { crate::cold::frames() } else { crate::cold::step(now, round, java, rest, most) } }
    fn mapped(&mut self, a: u64, n: usize) -> bool { super::mem::mapped(a as usize, n) }
    fn space(&self) -> (u64, u64) { let (mut f, mut t) = (0, 0); if unsafe { GetDiskFreeSpaceExW(z(&self.data).as_ptr(), &mut f, &mut t, std::ptr::null_mut()) } != 0 { (f.min(64 << 30), t.min(128 << 30)) } else { (6 << 30, 16 << 30) } }
}
pub fn reclaim(deep: bool, most: u64) -> (usize, usize, bool) { super::mem::reclaim(deep, most) }
