//! File descriptors and an in-memory file system. The real storage sits
//! behind the `Fs` trait: a directory tree natively, `MemFs` in the browser.
use crate::links::{Links, ELOOP, O_NOFOLLOW};
use crate::watch::{self, Ear, Watch};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

pub const EPERM: i32 = 1;
pub const ENOENT: i32 = 2;
pub const EBADF: i32 = 9;
pub const EAGAIN: i32 = 11;
pub const EACCES: i32 = 13;
pub const EEXIST: i32 = 17;
pub const ENOTDIR: i32 = 20;
pub const EISDIR: i32 = 21;
pub const EINVAL: i32 = 22;
pub const ESPIPE: i32 = 29;
pub const EROFS: i32 = 30;
pub const ENXIO: i32 = 6;
pub const EPIPE: i32 = 32;
pub const ENOSYS: i32 = 38;
pub const ENOTEMPTY: i32 = 39;
pub const ENETUNREACH: i32 = 101;

pub const O_CREAT: i32 = 0o100;
pub const O_EXCL: i32 = 0o200;
pub const O_TRUNC: i32 = 0o1000;
pub const O_APPEND: i32 = 0o2000;
pub const O_NONBLOCK: i32 = 0o4000;

pub const S_DIR: u32 = 0o040000;
pub const S_REG: u32 = 0o100000;
pub const S_LNK: u32 = 0o120000;
const S_PIPE: u32 = 0o010000;
const S_SOCK: u32 = 0o140000;

#[derive(Clone, Copy, Default, Debug)]
pub struct Stat { pub mode: u32, pub size: u64, pub mtime: i64, pub ino: u64, pub nlink: u32 }

/// Somebody else has a file in his hands for a moment. Only who has said `patience` before gets this one: the thread comes back, and
/// the others go on meanwhile.
pub const SOON: i32 = 1 << 20;
pub trait Fs {
    /// Names that lead somewhere else, as far as there are any: name, place, name, place
    fn names(&self) -> Vec<String> { vec![] }
    /// Whoever asks next can come back if a file is not free yet (see `SOON`); others wait.
    /// `who`: his thread, which is the only one that gets what is done for it meanwhile
    fn patience(&mut self, _who: u32) {}
    /// That question was never asked.
    fn hasty(&mut self) {}
    /// What has to be done, by anybody, before the question can be answered that `SOON` was just said to. None: it only takes time.
    fn errand(&mut self) -> Option<Box<dyn FnOnce() + Send>> { None }
    /// This thread is no more, and another one will have its number.
    fn gone(&mut self, _who: u32) {}
    fn open(&mut self, path: &str, flags: i32, mode: u32) -> Result<u32, i32>;
    fn close(&mut self, h: u32);
    fn read(&mut self, h: u32, off: u64, b: &mut [u8]) -> Result<usize, i32>;
    fn write(&mut self, h: u32, off: u64, b: &[u8]) -> Result<usize, i32>;
    fn fstat(&mut self, h: u32) -> Result<Stat, i32>;
    fn stat(&mut self, path: &str, follow: bool) -> Result<Stat, i32>;
    fn truncate(&mut self, h: u32, len: u64) -> Result<(), i32>;
    fn list(&mut self, path: &str) -> Result<Vec<String>, i32>;
    fn mkdir(&mut self, path: &str) -> Result<(), i32>;
    fn remove(&mut self, path: &str, dir: Option<bool>) -> Result<(), i32>;
    fn rename(&mut self, a: &str, b: &str) -> Result<(), i32>;
    fn set_mtime(&mut self, _p: &str, _ms: i64) -> Result<(), i32> { Ok(()) }
    /// Who may do what with a file or a folder, as far as this storage knows
    fn set_mode(&mut self, _p: &str, _mode: u32) -> Result<(), i32> { Ok(()) }
    fn readlink(&mut self, _p: &str) -> Result<String, i32> { Err(EINVAL) }
    fn symlink(&mut self, _to: &str, _p: &str) -> Result<(), i32> { Err(EPERM) }
    /// This path without links in it (see links.rs); `last`: also if it is one itself. None: it has none.
    fn way(&self, _p: &str, _last: bool) -> Result<Option<String>, i32> { Ok(None) }
    /// Another process may have made links.
    fn links(&mut self) {}
    fn map(&mut self, h: u32, off: u64, len: usize, write: bool, shared: bool) -> Result<*mut u8, i32>;
    fn unmap(&mut self, p: *mut u8, len: usize);
    // the memory calls of native code; addresses are real
    fn mmap(&mut self, _a: u64, _n: usize, _prot: i32, _flags: i32, _h: Option<u32>, _off: u64) -> Result<u64, i32> { Err(ENOSYS) }
    fn munmap(&mut self, _a: u64, _n: usize) {}
    fn mprotect(&mut self, _a: u64, _n: usize, _p: i32) {}
    fn mremap(&mut self, _a: u64, _o: usize, _n: usize, _f: i32) -> Result<u64, i32> { Err(12) }
    /// The same, to a certain place. ENOSYS: the caller has to copy.
    fn move_to(&mut self, _a: u64, _o: usize, _n: usize, _to: u64) -> Result<u64, i32> { Err(ENOSYS) }
    fn madvise(&mut self, _a: u64, _n: usize, _k: i32) {}
    /// Write shared mappings in this range back to their files.
    fn msync(&mut self, _a: u64, _n: usize) {}
    fn mapped(&mut self, _a: u64, _n: usize) -> bool { true }
    /// Make whole pages read as zero by dropping them; false if that is not possible.
    fn zero(&mut self, _a: u64, _n: usize) -> bool { false }
    /// This part of a mapped file has been read and is not needed again soon.
    fn forget(&mut self, _d: &'static [u8]) {}
    /// Unmap file pages, for about `most` ns, and, once none are left, release pages full of zeros. False at the end: the next call goes on with it.
    fn reclaim(&mut self, _deep: bool, _most: u64) -> (usize, usize, bool) { (0, 0, true) }
    /// Pack memory that has not been used for half of `round` nanoseconds; `java` bytes of the Java heap are in use.
    /// `rest`: hardly anything runs, so what was needed often counts for less. `round` 0: nothing is going to be packed for a while.
    /// `most`: it may take so many nanoseconds, u64::MAX: as usual.
    /// A rest is over: what will be needed can come back.
    fn wake(&mut self, _now: u64) {}
    /// Between two turns of the device: `wake` does not bring all of it back at once.
    fn go_on(&mut self, _now: u64) {}
    fn cool(&mut self, _now: u64, _round: u64, _java: usize, _rest: bool, _most: u64) {}
    /// What has been packed for a long time can become smaller still, in `most` nanoseconds. Says after how many there is more of it to do.
    fn squeeze(&mut self, _most: u64) -> u64 { u64::MAX }
    /// The collector starts or stops looking at everything: that does not count as use.
    fn scan(&mut self, _on: bool) {}
    /// The same for one step of many: what it opened may stay a while, the next one may need it.
    fn look(&mut self, _on: bool) {}
    /// All that these steps have opened goes back, for at most `most` ns. True: that is done.
    fn back(&mut self, _most: u64) -> bool { true }
    /// Make what was written so far survive this process.
    fn sync(&mut self) {}
    /// Somebody wants to be sure that the disk has this file. It gets there in a while, together with what follows.
    fn fsync(&mut self, _h: u32) {}
    /// The device rests for a moment.
    fn turn(&mut self, _now: u64) {}
    /// So many ns later there is something to do in `turn`, also if nothing else happens until then.
    fn soon(&self) -> u64 { u64::MAX }
    /// free bytes, total bytes
    fn space(&self) -> (u64, u64) { (8 << 30, 16 << 30) }
    /// From now on `name` is another name of what lies at `at` (see `Named`).
    fn name(&mut self, _name: &str, _at: &str) {}
    /// From now on this open file is only `len` bytes of itself from `off` on, and says that it is number `ino`. False: that is not possible.
    fn part(&mut self, _h: u32, _off: u64, _len: u64, _ino: u64) -> bool { false }
}

/// An app finds its own files where every phone has them, /data/app/<package>-1/base.apk, wherever they lie here.
/// Folders above such a name are there because it is.
/// Everything that happens to files comes by here, so this is also the place that tells of it (see `watch.rs`).
pub struct Named { fs: Box<dyn Fs>, links: Links, of: Vec<(String, String)>, /* open files that are a part of another one: handle, from, bytes, number */ parts: Vec<(u32, u64, u64, u64)>, pub watch: Rc<Watch> }
impl Named {
    pub fn new(mut fs: Box<dyn Fs>) -> Named { let mut links = Links::default(); links.read(&mut *fs); Named { fs, links, of: vec![], parts: vec![], watch: Default::default() } }
    /// Where it leads, and whether it is a link itself; `last`: then that counts, too. Whoever goes through a link has to be let in on both sides (`Watch::barred`).
    fn go<'a>(&self, p: &'a str, last: bool, list: bool, write: bool) -> Result<(std::borrow::Cow<'a, str>, bool), i32> {
        let Some(q) = self.way(p, last)? else { return if self.watch.barred(p, list, write) { Err(EACCES) } else { Ok((p.into(), false)) } };
        if self.watch.barred(&q, list, write) { return Err(EACCES); }
        let is = self.links.get(&q).is_some();
        Ok((q.into(), is))
    }
    #[cfg(test)]
    pub fn again(&mut self) -> Vec<String> { let mut l = Links::default(); l.read(&mut *self.fs); l.all() }
    /// Where in the file under it is this place, and how much is there from it on?
    #[inline(always)]
    fn real(&self, h: u32, off: u64) -> (u64, u64) { if self.parts.is_empty() { return (off, u64::MAX); } self.parts.iter().find(|p| p.0 == h).map_or((off, u64::MAX), |p| (p.1.saturating_add(off), p.2.saturating_sub(off))) }
    fn at<'a>(&self, p: &'a str) -> std::borrow::Cow<'a, str> {
        // the storage of apps has two names, and some apps have the old one written into them
        if p.contains("/data/data") { let q = norm(p); if let Some(r) = q.strip_prefix("/data/data") { if r.is_empty() || r.starts_with('/') { return format!("/data/user/0{r}").into(); } } }
        if self.of.is_empty() || !p.contains("/data/app/") { return p.into(); }
        let q = norm(p);
        for (n, t) in &self.of { if let Some(r) = q.strip_prefix(&n[..]) { if r.is_empty() || r.starts_with('/') { return format!("{t}{r}").into(); } } }
        p.into()
    }
    /// What lies in a folder that is only there for the names below it
    fn below(&self, p: &str) -> Vec<String> {
        if self.of.is_empty() || !p.contains("/data/app/") { return vec![]; }
        let q = norm(p);
        let mut v: Vec<String> = self.of.iter().filter_map(|(n, _)| Some(n.strip_prefix(&q[..])?.strip_prefix('/')?.split('/').next()?.to_string())).collect();
        v.sort();
        v.dedup();
        v
    }
    fn dir(&mut self, p: &str) -> bool { self.fs.stat(p, false).is_ok_and(|s| s.mode & 0o170000 == S_DIR) }
    /// Write down who has put what into the shared storage, for the next process.
    fn note(&mut self) {
        let t = match self.watch.save() { Some(t) => t, None => return };
        let h = match self.fs.open(watch::LOG, O_CREAT | 1, 0o600) { Ok(h) => h, Err(_) => return };
        let mut n = self.fs.fstat(h).map_or(0, |s| s.size);
        if n > 1 << 20 { let _ = self.fs.truncate(h, 0); n = 0; }
        let _ = self.fs.write(h, n, t.as_bytes());
        self.fs.close(h);
    }
}
impl Named {
    fn open_(&mut self, p: &str, flags: i32, mode: u32) -> Result<u32, i32> {
        let (whole, new) = (flags & O_NOFOLLOW == 0, flags & (O_CREAT | O_EXCL) == O_CREAT | O_EXCL);
        let (p, link) = self.go(p, whole && !new, false, flags & (3 | O_CREAT | O_TRUNC) != 0)?;
        if link { return Err(if new { EEXIST } else { ELOOP }); }
        let p = &*p;
        if !self.below(p).is_empty() { return Err(EISDIR); }
        let q = self.at(p);
        let c = if flags & (3 | O_CREAT | O_TRUNC) != 0 || self.watch.on() { self.watch.of(&q) } else { None };
        let new = c.is_some() && flags & O_CREAT != 0 && self.fs.stat(&q, true).is_err();
        // whoever comes back later would not know that any more
        if new { self.fs.hasty(); }
        let h = self.fs.open(&q, flags, mode)?;
        self.watch.opened(h, c, &q, flags & 3 != 0, new, flags & O_TRUNC != 0);
        Ok(h)
    }
    /// Which folders there are at the very top is decided when the device is made.
    fn mkdir_(&mut self, p: &str) -> Result<(), i32> { if norm(p).rfind('/') == Some(0) { return Err(if self.dir(p) { EEXIST } else { EROFS }); } let (p, link) = self.go(p, false, false, true)?; let p = &*p; if link { return Err(EEXIST); } if !self.below(p).is_empty() { return Err(EEXIST); } let q = self.at(p); self.fs.mkdir(&q)?; if let Some(c) = self.watch.of(&q) { self.watch.folder(&c); } Ok(()) }
    fn remove_(&mut self, p: &str, dir: Option<bool>) -> Result<(), i32> {
        let (p, link) = self.go(p, false, false, true)?;
        let p = &*p;
        if link { return if dir == Some(true) { Err(ENOTDIR) } else { self.links.remove(&mut *self.fs, p) }; }
        if !self.links.none() && dir != Some(false) && self.links.any_in(p) { return Err(ENOTEMPTY); }
        let q = self.at(p);
        let c = self.watch.of(&q);
        let d = dir.unwrap_or_else(|| c.is_some() && self.dir(&q));
        self.fs.remove(&q, dir)?;
        if let Some(c) = c { self.watch.removed(&c, d); }
        Ok(())
    }
    fn rename_(&mut self, a: &str, b: &str) -> Result<(), i32> {
        let ((a, link), (b, over)) = (self.go(a, false, false, true)?, self.go(b, false, false, true)?);
        if self.links.none() { return self.shift(&a, &b); }
        if a == b { return Ok(()); }
        if link { if !over { if self.dir(&self.at(&b).into_owned()) { return Err(EISDIR); } match self.remove_(&b, Some(false)) { Ok(()) | Err(ENOENT) => {} e => return e } } } else {
            if self.links.any_in(&b) { return Err(ENOTEMPTY); }
            if over && self.dir(&self.at(&a).into_owned()) { return Err(ENOTDIR); }
            self.shift(&a, &b)?;
        }
        self.links.moved(&mut *self.fs, &a, &b)
    }
    fn shift(&mut self, a: &str, b: &str) -> Result<(), i32> {
        let (a, b) = (self.at(a), self.at(b));
        if self.watch.of(&a).is_none() && self.watch.of(&b).is_none() { return self.fs.rename(&a, &b); }
        let (d, over) = (self.dir(&a), self.fs.stat(&b, false).is_ok());
        self.fs.rename(&a, &b)?;
        self.watch.moved(&watch::canon(&a), &watch::canon(&b), d, over);
        Ok(())
    }
}
impl Fs for Named {
    // who could have come back later was told so, or it is over
    fn open(&mut self, p: &str, flags: i32, mode: u32) -> Result<u32, i32> { let r = self.open_(p, flags, mode); self.fs.hasty(); r }
    fn stat(&mut self, p: &str, follow: bool) -> Result<Stat, i32> {
        let (p, link) = self.go(p, follow, false, false)?;
        let p = &*p;
        if link { return self.links.stat(p).ok_or(ENOENT); }
        if !self.below(p).is_empty() { return Ok(Stat { mode: S_DIR | 0o771, size: 4096, mtime: 0, ino: p.bytes().fold(1 << 49, |h: u64, c| h.wrapping_mul(31).wrapping_add(c as u64) & 0xffff_ffff | 1 << 49), nlink: 2 }); }
        let q = self.at(p); self.fs.stat(&q, follow)
    }
    fn list(&mut self, p: &str) -> Result<Vec<String>, i32> { let p = self.go(p, true, true, false)?.0; let p = &*p; let mut v = self.below(p); let q = self.at(p); match self.fs.list(&q) { Ok(l) => { v.retain(|x| !l.contains(x)); v.extend(l); if !self.links.none() { v.extend(self.links.list(p)); } Ok(v) } Err(e) if v.is_empty() => Err(e), Err(_) => Ok(v) } }
    fn mkdir(&mut self, p: &str) -> Result<(), i32> { let r = self.mkdir_(p); self.fs.hasty(); r }
    fn remove(&mut self, p: &str, dir: Option<bool>) -> Result<(), i32> { let r = self.remove_(p, dir); self.fs.hasty(); r }
    fn rename(&mut self, a: &str, b: &str) -> Result<(), i32> { let r = self.rename_(a, b); self.fs.hasty(); r }
    fn set_mtime(&mut self, p: &str, ms: i64) -> Result<(), i32> { let p = self.go(p, true, false, true)?.0; let q = self.at(&p); self.fs.set_mtime(&q, ms)?; if let Some(c) = self.watch.of(&q) { self.watch.dated(&c); } Ok(()) }
    fn set_mode(&mut self, p: &str, mode: u32) -> Result<(), i32> {
        let p = self.go(p, true, false, true)?.0;
        let q = self.at(&p);
        let n = norm(&q);
        // (shared storage does not know such a thing on a phone either)
        if n.starts_with("/sdcard") || n.starts_with("/storage") { return Ok(()); }
        self.fs.set_mode(&q, mode)?;
        if let Some(c) = self.watch.of(&q) { self.watch.dated(&c); }
        Ok(())
    }
    fn readlink(&mut self, p: &str) -> Result<String, i32> { let p = self.go(p, false, false, false)?.0; if let Some(t) = self.links.get(&p) { return Ok(t.into()); } let q = self.at(&p); self.fs.readlink(&q) }
    fn symlink(&mut self, to: &str, p: &str) -> Result<(), i32> {
        if to.is_empty() { return Err(ENOENT); }
        // (not `go`: without any link it does not make one name out of all that a place has)
        if self.watch.barred(p, false, true) { return Err(EACCES); }
        let p = self.links.way(p, false)?;
        // (shared storage has none on a phone either)
        if !p.starts_with("/data/") { return Err(EPERM); }
        if self.stat(&p, false).is_ok() { return Err(EEXIST); }
        let d = p.rsplit_once('/').map_or("", |x| x.0);
        if self.stat(d, true)?.mode & 0o170000 != S_DIR { return Err(ENOTDIR); }
        self.links.add(&mut *self.fs, &p, to)
    }
    fn way(&self, p: &str, last: bool) -> Result<Option<String>, i32> { if self.links.none() { return Ok(None); } if self.watch.barred(p, false, false) { return Err(EACCES); } self.links.way(p, last).map(Some) }
    fn links(&mut self) { self.links.read(&mut *self.fs); }
    fn names(&self) -> Vec<String> { self.of.iter().flat_map(|x| [x.0.clone(), x.1.clone()]).collect() }
    fn name(&mut self, name: &str, at: &str) { self.of.retain(|x| x.0 != name); self.of.push((name.into(), at.into())); self.of.sort_by_key(|x| std::cmp::Reverse(x.0.len())); }
    // the rest knows no paths
    fn patience(&mut self, who: u32) { self.fs.patience(who) }
    fn gone(&mut self, who: u32) { self.fs.gone(who) }
    fn hasty(&mut self) { self.fs.hasty() }
    fn errand(&mut self) -> Option<Box<dyn FnOnce() + Send>> { self.fs.errand() }
    fn part(&mut self, h: u32, off: u64, len: u64, ino: u64) -> bool { self.parts.push((h, off, len, ino)); true }
    fn close(&mut self, h: u32) { self.parts.retain(|p| p.0 != h); self.fs.close(h); self.watch.closed(h); }
    fn read(&mut self, h: u32, off: u64, b: &mut [u8]) -> Result<usize, i32> { let (off, most) = self.real(h, off); let n = b.len().min(most.min(usize::MAX as u64) as usize); let n = self.fs.read(h, off, &mut b[..n])?; if self.watch.on() { self.watch.read(h); } Ok(n) }
    fn write(&mut self, h: u32, off: u64, b: &[u8]) -> Result<usize, i32> { let n = self.fs.write(h, off, b)?; self.watch.wrote(h); Ok(n) }
    fn fstat(&mut self, h: u32) -> Result<Stat, i32> { let s = self.fs.fstat(h)?; Ok(match self.parts.iter().find(|p| p.0 == h) { Some(p) => Stat { mode: S_REG | 0o755, size: p.2, mtime: 0, ino: p.3, nlink: 1 }, None => s }) }
    fn truncate(&mut self, h: u32, len: u64) -> Result<(), i32> { self.fs.truncate(h, len)?; self.watch.wrote(h); Ok(()) }
    fn map(&mut self, h: u32, off: u64, len: usize, write: bool, shared: bool) -> Result<*mut u8, i32> { if write && shared { self.watch.mapped(h); } let off = self.real(h, off).0; self.fs.map(h, off, len, write, shared) }
    fn unmap(&mut self, p: *mut u8, len: usize) { self.fs.unmap(p, len) }
    fn mmap(&mut self, a: u64, n: usize, prot: i32, flags: i32, h: Option<u32>, off: u64) -> Result<u64, i32> { if let (Some(h), 3) = (h, prot & 2 | flags & 1) { self.watch.mapped(h); } let off = h.map_or(off, |h| self.real(h, off).0); self.fs.mmap(a, n, prot, flags, h, off) }
    fn munmap(&mut self, a: u64, n: usize) { self.fs.munmap(a, n) }
    fn mprotect(&mut self, a: u64, n: usize, p: i32) { self.fs.mprotect(a, n, p) }
    fn mremap(&mut self, a: u64, o: usize, n: usize, f: i32) -> Result<u64, i32> { self.fs.mremap(a, o, n, f) }
    fn move_to(&mut self, a: u64, o: usize, n: usize, to: u64) -> Result<u64, i32> { self.fs.move_to(a, o, n, to) }
    fn madvise(&mut self, a: u64, n: usize, k: i32) { self.fs.madvise(a, n, k) }
    fn msync(&mut self, a: u64, n: usize) { self.fs.msync(a, n) }
    fn mapped(&mut self, a: u64, n: usize) -> bool { self.fs.mapped(a, n) }
    fn zero(&mut self, a: u64, n: usize) -> bool { self.fs.zero(a, n) }
    fn forget(&mut self, d: &'static [u8]) { self.fs.forget(d) }
    fn reclaim(&mut self, deep: bool, most: u64) -> (usize, usize, bool) { self.fs.reclaim(deep, most) }
    fn wake(&mut self, now: u64) { self.fs.wake(now) }
    fn go_on(&mut self, now: u64) { self.fs.go_on(now) }
    fn cool(&mut self, now: u64, round: u64, java: usize, rest: bool, most: u64) { self.fs.cool(now, round, java, rest, most) }
    fn squeeze(&mut self, most: u64) -> u64 { self.fs.squeeze(most) }
    fn scan(&mut self, on: bool) { self.fs.scan(on) }
    fn look(&mut self, on: bool) { self.fs.look(on) }
    fn back(&mut self, most: u64) -> bool { self.fs.back(most) }
    fn sync(&mut self) { self.note(); self.fs.sync() }
    fn fsync(&mut self, h: u32) { self.fs.fsync(h) }
    fn turn(&mut self, now: u64) { if self.watch.due(now) { self.note(); } self.fs.turn(now) }
    fn soon(&self) -> u64 { self.fs.soon() }
    fn space(&self) -> (u64, u64) { self.fs.space() }
}

/// Somewhere outside of this process' memory where big files can live.
pub trait Store {
    fn create(&mut self) -> Option<u32>;
    fn read(&mut self, id: u32, off: u64, b: &mut [u8]) -> usize;
    fn write(&mut self, id: u32, off: u64, b: &[u8]) -> bool;
    fn free(&mut self, id: u32);
    /// Read-only view of a file of `len` bytes that will not change any more.
    fn map(&mut self, id: u32, len: usize) -> Option<*mut u8>;
}
/// `Far` is a file of its own in the store, `Part` a piece (offset, length) of a snapshot.
enum Data { Static(&'static [u8]), Own(Vec<u8>), Far(u32, u64), Part(u32, u64, u64) }
/// `pin`: somebody has a pointer into the data. `gone`: unlinked while open.
struct MNode { data: Data, mtime: i64, ino: u64, pin: bool, gone: bool }
enum Ent { Dir(u64), File(Rc<RefCell<MNode>>) }
#[derive(Default)]
pub struct MemFs {
    tree: BTreeMap<String, Ent>,
    open: Vec<Option<Rc<RefCell<MNode>>>>,
    next: u64,
    pub clock: i64,
    pub store: Option<Box<dyn Store>>,
    /// snapshots in the store and their sizes
    segs: BTreeMap<u32, u64>,
    dirty: bool,
}
impl MemFs {
    pub fn new() -> MemFs { let mut m = MemFs::default(); m.next = 2; m.tree.insert("/".into(), Ent::Dir(1)); m }
    fn ino(&mut self) -> u64 { self.next += 1; self.next }
    fn norm(p: &str) -> String {
        let mut v: Vec<&str> = Vec::new();
        for c in p.split('/') { match c { "" | "." => {} ".." => { v.pop(); } c => v.push(c) } }
        format!("/{}", v.join("/"))
    }
    fn parent(p: &str) -> &str { match p.rfind('/') { Some(0) | None => "/", Some(i) => &p[..i] } }
    /// Another handle on the same open file.
    pub fn dup(&mut self, h: u32) -> Result<u32, i32> { let n = self.h(h)?; let i = self.open.iter().position(|x| x.is_none()).unwrap_or_else(|| { self.open.push(None); self.open.len() - 1 }); self.open[i] = Some(n); Ok(i as u32) }
    pub fn mkdirs(&mut self, p: &str) {
        let p = Self::norm(p);
        if self.tree.contains_key(&p) { return; }
        let q = Self::parent(&p).to_string();
        self.mkdirs(&q);
        let i = self.ino();
        self.tree.insert(p, Ent::Dir(i));
    }
    pub fn put(&mut self, p: &str, d: &'static [u8]) {
        let p = Self::norm(p);
        let q = Self::parent(&p).to_string();
        self.mkdirs(&q);
        let i = self.ino();
        self.tree.insert(p, Ent::File(Rc::new(RefCell::new(MNode { data: Data::Static(d), mtime: self.clock, ino: i, pin: false, gone: false }))));
    }
    fn st(e: &Ent) -> Stat {
        match e {
            Ent::Dir(i) => Stat { mode: S_DIR | 0o771, size: 4096, mtime: 0, ino: *i, nlink: 2 },
            Ent::File(f) => { let f = f.borrow(); Stat { mode: S_REG | 0o660, size: f.len(), mtime: f.mtime, ino: f.ino, nlink: 1 } }
        }
    }
    fn h(&self, h: u32) -> Result<Rc<RefCell<MNode>>, i32> { self.open.get(h as usize).and_then(|x| x.clone()).ok_or(EBADF) }
}
/// Files from this size on live in the store, if there is one.
const SPILL: u64 = 128 << 10;
impl MemFs {
    /// Bring a file back into memory.
    fn near(&mut self, n: &Rc<RefCell<MNode>>) {
        let mut n = n.borrow_mut();
        match n.data {
            Data::Far(id, len) => { let mut v = vec![0u8; len as usize]; let s = self.store.as_mut().unwrap(); s.read(id, 0, &mut v); if !n.pin { s.free(id); } n.data = Data::Own(v); }
            Data::Part(id, off, len) => { let mut v = vec![0u8; len as usize]; self.store.as_mut().unwrap().read(id, off, &mut v); n.data = Data::Own(v); }
            _ => {}
        }
    }
    /// A file lost its last name. What somebody has mapped stays until this process ends.
    fn unlink(&mut self, f: Rc<RefCell<MNode>>) {
        if Rc::strong_count(&f) > 1 { f.borrow_mut().gone = true; return; }
        let mut n = f.borrow_mut();
        if n.pin { std::mem::forget(std::mem::replace(&mut n.data, Data::Static(&[]))); return; }
        if let (Data::Far(id, _), Some(s)) = (&n.data, &mut self.store) { s.free(*id); }
    }
    /// Move everything that exists only in memory to the store. Returns the
    /// directory, with which `restore` brings all of it back; None if nothing changed.
    pub fn checkpoint(&mut self) -> Option<Vec<u8>> {
        if !self.dirty || self.store.is_none() { return None; }
        let files: Vec<Rc<RefCell<MNode>>> = self.tree.values().filter_map(|e| if let Ent::File(f) = e { Some(f.clone()) } else { None }).collect();
        // snapshots that are mostly obsolete are emptied and written again
        let mut live: BTreeMap<u32, u64> = BTreeMap::new();
        for f in &files { if let Data::Part(id, _, n) = f.borrow().data { *live.entry(id).or_default() += n; } }
        let old: Vec<u32> = self.segs.iter().filter(|(id, n)| live.get(id).copied().unwrap_or(0) * 2 < **n).map(|x| *x.0).collect();
        for f in &files { let hit = matches!(f.borrow().data, Data::Part(id, ..) if old.contains(&id)); if hit { self.near(f); } }
        let s = self.store.as_mut().unwrap();
        let seg = s.create()?;
        let mut at = 0u64;
        let mut z: Vec<u8> = vec![];
        let mut pack = |b: &[u8]| z.extend_from_slice(b);
        pack(&self.next.to_le_bytes());
        pack(&(self.tree.len() as u32).to_le_bytes());
        for (p, e) in &self.tree {
            pack(&(p.len() as u16).to_le_bytes());
            pack(p.as_bytes());
            match e {
                Ent::Dir(i) => { pack(&[0]); pack(&i.to_le_bytes()); }
                Ent::File(f) => {
                    let mut n = f.borrow_mut();
                    let w = match n.data {
                        Data::Far(id, len) => (2u8, id, 0, len),
                        Data::Part(id, off, len) => (1, id, off, len),
                        _ => { let len = n.len(); if len > 0 && !s.write(seg, at, n.bytes()) { return None; } let r = (1, seg, at, len); at += len; if !n.pin { n.data = Data::Part(seg, r.2, len); } r }
                    };
                    pack(&[w.0]);
                    for v in [n.ino, n.mtime as u64, w.1 as u64, w.2, w.3] { pack(&v.to_le_bytes()); }
                }
            }
        }
        if at == 0 { s.free(seg); } else { self.segs.insert(seg, at); }
        for id in old { s.free(id); self.segs.remove(&id); }
        pack(&(self.segs.len() as u32).to_le_bytes());
        for (id, n) in &self.segs { pack(&id.to_le_bytes()); pack(&n.to_le_bytes()); }
        self.dirty = false;
        Some(miniz_oxide::deflate::compress_to_vec(&z, 4))
    }
    /// Returns the store files that are in use.
    pub fn restore(&mut self, z: &[u8]) -> Option<Vec<u32>> {
        let d = miniz_oxide::inflate::decompress_to_vec(z).ok()?;
        let mut o = 0;
        let mut take = |n: usize| { o += n; d.get(o - n..o) };
        let u8_ = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
        let next = u8_(take(8)?);
        let n = u32::from_le_bytes(take(4)?.try_into().unwrap());
        let (mut tree, mut ids) = (BTreeMap::new(), vec![]);
        for _ in 0..n {
            let l = u16::from_le_bytes(take(2)?.try_into().unwrap()) as usize;
            let p = String::from_utf8(take(l)?.to_vec()).ok()?;
            let k = take(1)?[0];
            if k == 0 { tree.insert(p, Ent::Dir(u8_(take(8)?))); continue; }
            let mut v = [0u64; 5];
            for x in &mut v { *x = u8_(take(8)?); }
            if k == 2 { ids.push(v[2] as u32); }
            let data = if k == 2 { Data::Far(v[2] as u32, v[4]) } else if v[4] == 0 { Data::Own(vec![]) } else { Data::Part(v[2] as u32, v[3], v[4]) };
            tree.insert(p, Ent::File(Rc::new(RefCell::new(MNode { data, mtime: v[1] as i64, ino: v[0], pin: false, gone: false }))));
        }
        let mut segs = BTreeMap::new();
        for _ in 0..u32::from_le_bytes(take(4)?.try_into().unwrap()) { let i = u32::from_le_bytes(take(4)?.try_into().unwrap()); segs.insert(i, u8_(take(8)?)); ids.push(i); }
        self.tree = tree; self.next = next; self.segs = segs;
        Some(ids)
    }
}
impl MNode {
    fn len(&self) -> u64 { match &self.data { Data::Far(_, n) | Data::Part(_, _, n) => *n, _ => self.bytes().len() as u64 } }
    fn bytes(&self) -> &[u8] { match &self.data { Data::Static(s) => s, Data::Own(v) => v, _ => &[] } }
    /// So many bytes from now on. Whoever has a pointer into them keeps what it points to: that stays where it is until this process ends.
    fn resize(&mut self, n: usize) {
        let pin = self.pin;
        let v = self.own();
        if !pin || n <= v.capacity() { v.resize(n, 0); return; }
        let mut w = Vec::with_capacity(n);
        w.extend_from_slice(v);
        w.resize(n, 0);
        std::mem::forget(std::mem::replace(v, w));
    }
    fn own(&mut self) -> &mut Vec<u8> {
        if let Data::Static(s) = self.data { self.data = Data::Own(s.to_vec()); }
        match &mut self.data { Data::Own(v) => v, _ => unreachable!() }
    }
}
impl Fs for MemFs {
    fn open(&mut self, path: &str, flags: i32, _m: u32) -> Result<u32, i32> {
        let p = Self::norm(path);
        let n = match self.tree.get(&p) {
            Some(Ent::Dir(_)) => return if flags & 3 != 0 { Err(EISDIR) } else { Err(EISDIR) },
            Some(Ent::File(f)) => { if flags & (O_CREAT | O_EXCL) == O_CREAT | O_EXCL { return Err(EEXIST); } f.clone() }
            None => {
                if flags & O_CREAT == 0 { return Err(ENOENT); }
                if !matches!(self.tree.get(Self::parent(&p)), Some(Ent::Dir(_))) { return Err(ENOENT); }
                let i = self.ino();
                self.dirty = true;
                let f = Rc::new(RefCell::new(MNode { data: Data::Own(vec![]), mtime: self.clock, ino: i, pin: false, gone: false }));
                self.tree.insert(p, Ent::File(f.clone()));
                f
            }
        };
        if flags & O_TRUNC != 0 { self.dirty = true; let mut b = n.borrow_mut(); if b.pin { std::mem::forget(std::mem::replace(&mut b.data, Data::Static(&[]))); b.pin = false; } if let (Data::Far(id, _), Some(s)) = (&b.data, &mut self.store) { s.free(*id); } b.data = Data::Own(vec![]); b.mtime = self.clock; }
        let i = self.open.iter().position(|x| x.is_none()).unwrap_or_else(|| { self.open.push(None); self.open.len() - 1 });
        self.open[i] = Some(n);
        Ok(i as u32)
    }
    fn close(&mut self, h: u32) { if let Some(f) = self.open.get_mut(h as usize).and_then(|x| x.take()) { if f.borrow().gone { self.unlink(f); } } }
    fn read(&mut self, h: u32, off: u64, b: &mut [u8]) -> Result<usize, i32> {
        let n = self.h(h)?;
        let n = n.borrow();
        if let Data::Far(id, len) = n.data { if off >= len { return Ok(0); } let k = b.len().min((len - off) as usize); return Ok(self.store.as_mut().unwrap().read(id, off, &mut b[..k])); }
        if let Data::Part(id, at, len) = n.data { if off >= len { return Ok(0); } let k = b.len().min((len - off) as usize); return Ok(self.store.as_mut().unwrap().read(id, at + off, &mut b[..k])); }
        let d = n.bytes();
        if off >= d.len() as u64 { return Ok(0); }
        let k = b.len().min(d.len() - off as usize);
        b[..k].copy_from_slice(&d[off as usize..off as usize + k]);
        Ok(k)
    }
    fn write(&mut self, h: u32, off: u64, b: &[u8]) -> Result<usize, i32> {
        let n = self.h(h)?;
        self.dirty = true;
        if matches!(n.borrow().data, Data::Part(..)) { self.near(&n); }
        let mut n = n.borrow_mut();
        n.mtime = self.clock;
        // a file that gets big moves out of memory
        if n.len() < SPILL && off + b.len() as u64 >= SPILL { if let Some(s) = &mut self.store { if let Some(id) = s.create() { if s.write(id, 0, n.bytes()) { let l = n.len(); n.data = Data::Far(id, l); } } } }
        if let Data::Far(id, len) = n.data { if !self.store.as_mut().unwrap().write(id, off, b) { return Err(28); } n.data = Data::Far(id, len.max(off + b.len() as u64)); return Ok(b.len()); }
        let e = off as usize + b.len();
        if n.own().len() < e { n.resize(e); }
        n.own()[off as usize..e].copy_from_slice(b);
        Ok(b.len())
    }
    fn fstat(&mut self, h: u32) -> Result<Stat, i32> { Ok(Self::st(&Ent::File(self.h(h)?))) }
    fn stat(&mut self, path: &str, _f: bool) -> Result<Stat, i32> { self.tree.get(&Self::norm(path)).map(Self::st).ok_or(ENOENT) }
    fn truncate(&mut self, h: u32, len: u64) -> Result<(), i32> { self.dirty = true; let n = self.h(h)?; self.near(&n); n.borrow_mut().resize(len as usize); Ok(()) }
    fn list(&mut self, path: &str) -> Result<Vec<String>, i32> {
        let p = Self::norm(path);
        match self.tree.get(&p) { Some(Ent::Dir(_)) => {} Some(_) => return Err(ENOTDIR), None => return Err(ENOENT) }
        let pre = if p == "/" { "/".to_string() } else { p + "/" };
        Ok(self.tree.range(pre.clone()..).take_while(|(k, _)| k.starts_with(&pre)).filter(|(k, _)| k.len() > pre.len() && !k[pre.len()..].contains('/')).map(|(k, _)| k[pre.len()..].to_string()).collect())
    }
    fn mkdir(&mut self, path: &str) -> Result<(), i32> {
        let p = Self::norm(path);
        if self.tree.contains_key(&p) { return Err(EEXIST); }
        if !matches!(self.tree.get(Self::parent(&p)), Some(Ent::Dir(_))) { return Err(ENOENT); }
        let i = self.ino();
        self.dirty = true;
        self.tree.insert(p, Ent::Dir(i));
        Ok(())
    }
    fn remove(&mut self, path: &str, dir: Option<bool>) -> Result<(), i32> {
        let p = Self::norm(path);
        match self.tree.get(&p) {
            None => return Err(ENOENT),
            Some(Ent::Dir(_)) => { if dir == Some(false) { return Err(EISDIR); } if !self.list(&p)?.is_empty() { return Err(ENOTEMPTY); } }
            Some(_) => if dir == Some(true) { return Err(ENOTDIR); },
        }
        self.dirty = true;
        if let Some(Ent::File(f)) = self.tree.remove(&p) { self.unlink(f); }
        Ok(())
    }
    fn rename(&mut self, a: &str, b: &str) -> Result<(), i32> {
        let (a, b) = (Self::norm(a), Self::norm(b));
        let e = self.tree.remove(&a).ok_or(ENOENT)?;
        self.dirty = true;
        if let Ent::Dir(_) = e {
            let pre = format!("{a}/");
            let ks: Vec<String> = self.tree.range(pre.clone()..).take_while(|(k, _)| k.starts_with(&pre)).map(|(k, _)| k.clone()).collect();
            for k in ks { let v = self.tree.remove(&k).unwrap(); self.tree.insert(format!("{b}/{}", &k[pre.len()..]), v); }
        }
        if let Some(Ent::File(f)) = self.tree.insert(b, e) { self.unlink(f); }
        Ok(())
    }
    fn map(&mut self, h: u32, off: u64, len: usize, write: bool, shared: bool) -> Result<*mut u8, i32> {
        let n = self.h(h)?;
        let far = if let Data::Far(id, all) = n.borrow().data { Some((id, all)) } else { None };
        if let Some((id, all)) = far { if !write && off == 0 && len as u64 == all { if let Some(p) = self.store.as_mut().unwrap().map(id, len) { n.borrow_mut().pin = true; return Ok(p); } } }
        self.near(&n);
        let mut n = n.borrow_mut();
        n.pin |= !(write && !shared);
        if write && !shared {
            // private copy
            let mut v = vec![0u8; len];
            let d = n.bytes();
            let s = (off as usize).min(d.len());
            let k = len.min(d.len() - s);
            v[..k].copy_from_slice(&d[s..s + k]);
            return Ok(Box::leak(v.into_boxed_slice()).as_mut_ptr());
        }
        if write { let need = off as usize + len; if n.own().len() < need { n.resize(need); } }
        Ok(unsafe { (n.bytes().as_ptr() as *mut u8).add(off as usize) })
    }
    fn unmap(&mut self, _p: *mut u8, _l: usize) {}
    fn set_mtime(&mut self, p: &str, ms: i64) -> Result<(), i32> { match self.tree.get(&Self::norm(p)) { Some(Ent::File(f)) => { f.borrow_mut().mtime = ms; self.dirty = true; Ok(()) } Some(_) => Ok(()), None => Err(ENOENT) } }
}

/// Connections to a local socket that have not been accepted yet, each with the names of its ends (`Ends`).
#[derive(Default)]
pub struct Door { wait: RefCell<VecDeque<(FKind, String)>>, name: RefCell<Vec<u8>> }
/// An address of the internet and a port
pub type At = ([u8; 4], u16);
/// The address of the device in its network
pub const WLAN: [u8; 4] = [10, 0, 2, 16];
/// The old address that a new one stands for: itself, the device, or any
pub fn v4(ip: &[u8]) -> Option<[u8; 4]> { match ip.len() { 4 => ip.try_into().ok(), 16 if ip[..15].iter().all(|b| *b == 0) => Some(if ip[15] == 1 { [127, 0, 0, 1] } else { [0, 0, 0, ip[15]] }), 16 if ip[..10].iter().all(|b| *b == 0) && ip[10..12] == [255, 255] => ip[12..].try_into().ok(), _ => None } }
/// What a connection within the device says about its ends: ours and that of the other side. It is the `path` of its descriptor.
fn ends(a: &At, b: &At) -> String { format!("tcp {}.{}.{}.{} {} {}.{}.{}.{} {}", a.0[0], a.0[1], a.0[2], a.0[3], a.1, b.0[0], b.0[1], b.0[2], b.0[3], b.1) }
impl Door { pub fn waiting(&self) -> bool { !self.wait.borrow().is_empty() } }
type Queue = Rc<RefCell<VecDeque<u8>>>;
/// A pipe with a name, while somebody has it open. `owed` stands for the other end that open(2) would have waited for: whoever opens it takes that place.
struct Pipe { q: std::rc::Weak<RefCell<VecDeque<u8>>>, reads: bool, owed: Option<Queue> }
/// What lies on the disk for a pipe with a name: not every host has pipes, and the next process has to find it, too.
const PIPE: &[u8] = b"\0tinydroid:fifo:7c1e9a54d2b80f36\0";
/// The same for a local socket with a path
const SOCK: &[u8] = b"\0tinydroid:socket:5e0b7c2914ad37\0";
// (`mark` reads as many bytes for one as for the other)
const _: () = assert!(SOCK.len() == PIPE.len());
/// What an epoll descriptor watches. An edge is a change of what is ready, or readiness after the descriptor was used.
pub struct Polled { pub fd: i32, pub of: std::rc::Weak<RefCell<OpenFile>>, pub ev: u32, pub data: u64, pub seen: u32, pub used: u64 }
pub enum FKind {
    File(u32),
    Dir,
    Null,
    Zero,
    Random,
    Log(i32),
    /// (incoming, outgoing); a pipe end has only one of them
    Chan(Option<Rc<RefCell<VecDeque<u8>>>>, Option<Rc<RefCell<VecDeque<u8>>>>),
    Event(u64),
    Epoll(Vec<Polled>),
    Bytes(Rc<Vec<u8>>),
    Net(i32),
    /// An app makes what is in it while somebody reads: `fw::proxy`, to which `MADE` leads
    Made(Rc<crate::fw::proxy::Made>),
    /// A local socket without a peer: one that may get a name and let others in.
    Unix(Rc<Door>),
    /// when it fires next, and how often after that
    Timer(u64, u64),
    /// One of inotify
    Ear(Rc<RefCell<Ear>>),
    /// The network that an app for VPN makes. Only one app runs at a time, so nobody sends a packet through it, and nobody waits for one.
    Tun,
    /// An end of a terminal
    Pty(crate::pty::End),
}
/// Which libraries does this ELF file name?
fn needed(d: &[u8]) -> Vec<String> {
    fn at<const N: usize>(d: &[u8], o: usize) -> [u8; N] { o.checked_add(N).and_then(|e| d.get(o..e)).map_or([0; N], |b| b.try_into().unwrap()) }
    let g = |o: usize| u64::from_le_bytes(at(d, o)) as usize;
    let seg: Vec<(u32, usize, usize, usize)> = (0..u16::from_le_bytes(at(d, 56)) as usize).map(|i| { let p = g(32).saturating_add(i * 56); (u32::from_le_bytes(at(d, p)), g(p + 8), g(p + 16), g(p + 32)) }).collect();
    let Some(y) = seg.iter().find(|s| s.0 == 2) else { return vec![] };
    let l: Vec<(usize, usize)> = (0..(y.3 / 16).min(4096)).map(|i| (g(y.1 + i * 16), g(y.1 + i * 16 + 8))).take_while(|x| x.0 != 0).collect();
    let Some(s) = l.iter().find(|x| x.0 == 5).and_then(|x| seg.iter().find(|s| s.0 == 1 && x.1 >= s.2 && x.1 < s.2 + s.3).map(|s| x.1 - s.2 + s.1)) else { return vec![] };
    l.iter().filter(|x| x.0 == 1).filter_map(|x| { let b = d.get(s.checked_add(x.1)?..)?; Some(String::from_utf8_lossy(&b[..b.iter().position(|c| *c == 0)?]).into_owned()) }).collect()
}
/// A pipe or a local socket that holds this much takes no more until somebody reads. Android stops much earlier (64 and 212 KiB).
/// The error that says so
pub const MADE: i32 = 4000;
pub const FULL: usize = 1 << 20;
/// So much of an archive is read before its pages go.
const PIECE: usize = 1 << 20;
/// An archive member that becomes a file when somebody opens it.
pub struct Lazy { pub data: &'static [u8], pub deflated: bool, pub size: u64, /* the archive, and where in it */ pub from: (String, u64) }
/// `pos` of what has no position counts how often it was read (low half) and written (high half).
pub struct OpenFile { pub kind: FKind, pub pos: u64, pub flags: i32, pub path: String }
pub type Fd = Rc<RefCell<OpenFile>>;
impl OpenFile {
    pub fn room(&self) -> bool { match &self.kind { FKind::Chan(_, Some(q)) => Rc::strong_count(q) == 1 || q.borrow().len() < FULL, FKind::Pty(e) => e.room(), _ => true } }
    pub fn tty(&self) -> Option<&crate::pty::End> { if let FKind::Pty(e) = &self.kind { Some(e) } else { None } }
    pub fn patient(&self) -> bool { self.flags & O_NONBLOCK == 0 }
    /// shutdown(2) of a local connection: 0 ends reading, 1 writing, 2 both.
    pub fn shut(&mut self, how: i32) -> i64 {
        match &mut self.kind { FKind::Chan(i, o) => { if how != 1 { *i = Some(Default::default()); } if how != 0 { *o = None; } 0 } FKind::Unix(_) => 0, _ => -88 }
    }
}

pub fn pty_of(f: &Files, fd: i32) -> Option<Fd> { f.get(fd).ok().filter(|f| f.borrow().tty().is_some()) }
/// What the app did with files and the network lately. When it falls that goes into the log: often it says why.
#[derive(Default)]
pub struct Trail(std::collections::VecDeque<String>);
impl Trail {
    pub fn add(&mut self, s: String) { if self.0.back() != Some(&s) { if self.0.len() == 60 { self.0.pop_front(); } self.0.push_back(s); } }
    pub fn take(&mut self) -> Vec<String> { std::mem::take(&mut self.0).into() }
}
fn told(p: &str) -> bool { !["/system/", "/apex/", "/proc/", "/sys/", "/dev/"].iter().any(|x| p.starts_with(x)) }
/// Open files that travel with a message through a local connection: which queue, how many bytes are before the message, how long it is
pub struct Gift { of: std::rc::Weak<RefCell<VecDeque<u8>>>, ahead: usize, len: usize, fds: Vec<Fd> }
pub struct Files { flocks: Vec<(u64, std::rc::Weak<RefCell<OpenFile>>, bool)>, ptys: Vec<std::rc::Weak<crate::pty::Pty>>, pub gifts: Vec<Gift>, /* connections of the machine that nobody has any more: `wake_io` ends them */ pub lost: Vec<i32>, given: Option<Vec<Fd>>, pub options: Vec<(std::rc::Weak<RefCell<OpenFile>>, i32, i32, u64)>, /* the thread that opens next, if it can come back (`Fs::patience`) */ pub patient: Option<u32>, pub trail: Trail, pub fs: Box<dyn Fs>, pub fds: Vec<Option<Fd>>, pub synth: BTreeMap<String, Rc<Vec<u8>>>, pub lazy: BTreeMap<String, Lazy>, pub now: u64, /* something was written to one of ours: who waits for it has to look */ pub stirred: bool, /* what happens to files */ pub watch: Rc<Watch>, pipes: BTreeMap<u64, Pipe>, unix: BTreeMap<Vec<u8>, std::rc::Weak<Door>>, /* who listens to which port, and where to look for the next free one */ ports: BTreeMap<u16, std::rc::Weak<Door>>, port: u16 }
impl Default for Files { fn default() -> Files { Files::new(Box::new(MemFs::new())) } }
impl Files {
    pub fn new(fs: Box<dyn Fs>) -> Files {
        let mk = |k| Some(Rc::new(RefCell::new(OpenFile { kind: k, pos: 0, flags: 2, path: String::new() })));
        Files { flocks: vec![], ptys: vec![], gifts: vec![], lost: vec![], given: None, options: vec![], patient: None, trail: Trail::default(), fs, fds: vec![mk(FKind::Null), mk(FKind::Log(4)), mk(FKind::Log(5))], synth: BTreeMap::new(), lazy: BTreeMap::new(), now: 0, stirred: false, watch: Default::default(), pipes: BTreeMap::new(), unix: BTreeMap::new(), ports: BTreeMap::new(), port: 0 }
    }
    // ---- inotify ----
    pub fn ear(&mut self, flags: i32) -> i32 { let e = self.watch.ear(); self.add(OpenFile { kind: FKind::Ear(e), pos: 0, flags, path: String::new() }) }
    pub fn ear_of(&self, fd: i32) -> Result<Rc<RefCell<Ear>>, i32> { match &self.get(fd)?.borrow().kind { FKind::Ear(e) => Ok(e.clone()), _ => Err(EINVAL) } }
    pub fn hear(&mut self, fd: i32, path: &str, mask: u32) -> Result<i32, i32> {
        let e = self.ear_of(fd)?;
        let s = self.stat(path, true)?;
        if mask & watch::ONLYDIR != 0 && s.mode & 0o170000 != S_DIR { return Err(ENOTDIR); }
        let r = e.borrow_mut().add(watch::canon(path), mask);
        r
    }
    pub fn unhear(&mut self, fd: i32, wd: i32) -> Result<(), i32> { self.ear_of(fd)?.borrow_mut().remove(wd)?; self.watch.rang.set(true); Ok(()) }
    // ---- local sockets: there is one process, so they are two queues and a name ----
    pub fn unix(&mut self, flags: i32) -> i32 { self.add(OpenFile { kind: FKind::Unix(Default::default()), pos: 0, flags, path: String::new() }) }
    fn door(&self, fd: i32) -> Result<Rc<Door>, i32> { match &self.get(fd)?.borrow().kind { FKind::Unix(d) => Ok(d.clone()), _ => Err(EINVAL) } }
    /// Names that do not begin with a zero are paths. Those of services lie in a folder that apps do not see.
    fn unix_path(&self, name: &[u8]) -> Option<String> { if name.first().is_none_or(|c| *c == 0) || name.starts_with(b"/dev/") { None } else { Some(String::from_utf8_lossy(name).into_owned()) } }
    pub fn unix_bind(&mut self, fd: i32, name: &[u8]) -> Result<(), i32> {
        let d = self.door(fd)?;
        if !d.name.borrow().is_empty() { return Err(EINVAL); }
        let mut key = name.to_vec();
        // one with a path is a file as long as nobody removes it, also when the socket is long gone
        if let Some(p) = self.unix_path(name) {
            let h = match self.fs.open(&p, O_CREAT | O_EXCL | 1, 0o600) { Err(EEXIST | EISDIR) => return Err(98), r => r? };
            let r = self.fs.write(h, 0, SOCK);
            self.fs.close(h);
            r?;
            key = self.real(&p).into_bytes();
        } else if self.unix.get(name).and_then(|w| w.upgrade()).is_some() { return Err(98); }
        self.unix.insert(key, Rc::downgrade(&d));
        *d.name.borrow_mut() = name.to_vec();
        Ok(())
    }
    pub fn unix_connect(&mut self, fd: i32, name: &[u8]) -> Result<(), i32> {
        self.door(fd)?;
        let key = match self.unix_path(name) { Some(p) => { self.stat(&p, true)?; self.real(&p).into_bytes() } None => name.to_vec() };
        let d = self.unix.get(&key).and_then(|w| w.upgrade()).ok_or(111)?;
        let (x, y): (Rc<RefCell<VecDeque<u8>>>, Rc<RefCell<VecDeque<u8>>>) = Default::default();
        let name = String::from_utf8_lossy(&d.name.borrow()).into_owned();
        d.wait.borrow_mut().push_back((FKind::Chan(Some(x.clone()), Some(y.clone())), format!("unix 0{name}")));
        let f = self.get(fd)?;
        let mut f = f.borrow_mut();
        f.kind = FKind::Chan(Some(y), Some(x));
        f.path = format!("unix 1{name}");
        Ok(())
    }
    /// The name of a local socket or of its other side, empty if it has none. None: it is something else.
    pub fn unix_end(&self, fd: i32, peer: bool) -> Option<Vec<u8>> {
        let f = self.get(fd).ok()?;
        let f = f.borrow();
        if f.path.starts_with("tcp ") { return None; }
        match &f.kind {
            FKind::Unix(d) => Some(d.name.borrow().clone()),
            FKind::Chan(..) => Some(f.path.strip_prefix(if peer { "unix 1" } else { "unix 0" }).unwrap_or("").into()),
            _ => None,
        }
    }
    /// Ok(None): nobody is there yet
    pub fn unix_accept(&mut self, fd: i32, flags: i32) -> Result<Option<i32>, i32> {
        let k = self.door(fd)?.wait.borrow_mut().pop_front();
        // whoever comes next is news for those who only hear of changes, even if nobody has looked since (EPOLLET)
        self.get(fd)?.borrow_mut().pos += 1;
        Ok(k.map(|(kind, path)| self.add(OpenFile { kind, pos: 0, flags: 2 | flags, path })))
    }
    // ---- servers of the internet: apps have them for themselves (players do, to keep what they play), and nobody outside of the device can reach them ----
    /// The addresses that a socket has as far as they are known here: its own one or that of the other side
    pub fn tcp_end(&self, fd: i32, peer: bool) -> Option<At> {
        let f = self.get(fd).ok()?;
        let f = f.borrow();
        let mut w = f.path.strip_prefix("tcp ")?.split(' ').skip(if peer { 2 } else { 0 });
        Some((w.next()?.parse::<std::net::Ipv4Addr>().ok()?.octets(), w.next()?.parse().ok()?))
    }
    /// Give it a name. With port 0 some free one is taken.
    pub fn tcp_bind(&mut self, fd: i32, at: At) -> Result<(), i32> {
        let f = self.get(fd)?;
        let taken = |s: &Files, p: u16| s.ports.get(&p).is_some_and(|w| w.strong_count() > 0) || s.fds.iter().flatten().any(|o| !Rc::ptr_eq(o, &f) && o.borrow().path.strip_prefix("tcp ").is_some_and(|x| x.split(' ').count() == 2 && x.ends_with(&format!(" {p}"))));
        let port = match at.1 {
            0 => { let n = 28_000; (0..n).map(|i| 32_768 + (self.port as u32 + i) % n).find(|p| !taken(self, *p as u16)).ok_or(98)? as u16 }
            p if taken(self, p) => return Err(98),
            p => p,
        };
        if at.1 == 0 { self.port = port - 32_768 + 1; }
        f.borrow_mut().path = ends(&(at.0, port), &(at.0, port)).splitn(4, ' ').take(3).collect::<Vec<_>>().join(" ");
        Ok(())
    }
    /// Let others in. Returns the connection of the machine that is not needed for this.
    pub fn tcp_listen(&mut self, fd: i32) -> Result<Option<i32>, i32> {
        if self.tcp_end(fd, false).is_none() { self.tcp_bind(fd, ([0; 4], 0))?; }
        let port = self.tcp_end(fd, false).ok_or(EINVAL)?.1;
        let f = self.get(fd)?;
        let h = match f.borrow().kind { FKind::Net(h) => h, FKind::Unix(_) => return Ok(None), _ => return Err(EINVAL) };
        let d: Rc<Door> = Default::default();
        self.ports.insert(port, Rc::downgrade(&d));
        f.borrow_mut().kind = FKind::Unix(d);
        Ok(Some(h))
    }
    /// Somebody who is not an app listens at this port of the device (`adb reverse`), or at a free one (0): the descriptor and the port
    pub fn tcp_serve(&mut self, port: u16) -> Result<(i32, u16), i32> {
        let fd = self.unix(2);
        if let Err(e) = self.tcp_bind(fd, ([127, 0, 0, 1], port)) { let _ = self.close(fd); return Err(e); }
        let port = self.tcp_end(fd, false).ok_or(EINVAL)?.1;
        let d = self.door(fd)?;
        self.ports.insert(port, Rc::downgrade(&d));
        Ok((fd, port))
    }
    /// Is there somebody within the device who listens there? Then that is a connection now, and the one of the machine is not needed.
    pub fn tcp_connect(&mut self, fd: i32, ip: &[u8], port: u16) -> Option<i32> {
        let f = self.get(fd).ok()?;
        let h = if let FKind::Net(h) = f.borrow().kind { h } else { return None };
        let at = (v4(ip)?, port);
        if self.ports.get(&port)?.strong_count() == 0 || at.0[0] != 127 && at.0 != [0; 4] && at.0 != WLAN { return None; }
        if self.tcp_end(fd, false).is_none() { self.tcp_bind(fd, (at.0, 0)).ok()?; }
        let from = (at.0, self.tcp_end(fd, false)?.1);
        let k = self.dial(&from, &at)?;
        let mut f = f.borrow_mut();
        (f.kind, f.path) = (k, ends(&from, &at));
        Some(h)
    }
    /// Our end of a new connection to who listens to this port
    pub fn dial(&mut self, from: &At, to: &At) -> Option<FKind> {
        let d = self.ports.get(&to.1)?.upgrade()?;
        let (x, y): (Rc<RefCell<VecDeque<u8>>>, Rc<RefCell<VecDeque<u8>>>) = Default::default();
        d.wait.borrow_mut().push_back((FKind::Chan(Some(x.clone()), Some(y.clone())), ends(to, from)));
        self.stirred = true;
        Some(FKind::Chan(Some(y), Some(x)))
    }
    /// What takes the place of a connection that is about to be closed: it has ended. Who waits for it sees that, and nobody else gets its number meanwhile.
    pub fn over() -> Fd { Rc::new(RefCell::new(OpenFile { kind: FKind::Chan(Some(Default::default()), None), pos: 0, flags: 2, path: String::new() })) }
    pub fn add(&mut self, f: OpenFile) -> i32 { self.add_fd(Rc::new(RefCell::new(f))) }
    pub fn add_fd(&mut self, f: Fd) -> i32 {
        let i = self.fds.iter().position(|x| x.is_none()).unwrap_or_else(|| { self.fds.push(None); self.fds.len() - 1 });
        self.fds[i] = Some(f);
        i as i32
    }
    /// What a program said about a socket (level, name, value): nothing is done with most of it, but it is asked for again.
    pub fn set_option(&mut self, fd: i32, level: i32, name: i32, v: u64) {
        let Ok(f) = self.get(fd) else { return };
        self.options.retain(|o| o.0.strong_count() > 0 && !(o.0.as_ptr() == Rc::as_ptr(&f) && (o.1, o.2) == (level, name)));
        self.options.push((Rc::downgrade(&f), level, name, v));
    }
    pub fn option(&self, fd: i32, level: i32, name: i32) -> Option<u64> { if self.options.is_empty() { return None; } let f = self.get(fd).ok()?; self.options.iter().find(|o| o.0.as_ptr() == Rc::as_ptr(&f) && (o.1, o.2) == (level, name)).map(|o| o.3) }
    /// Room for what will be written: the file gets that long, if the disk has so much left
    pub fn reserve(&mut self, fd: i32, at: i64, len: i64) -> Result<(), i32> {
        let f = self.get(fd)?;
        let h = if let FKind::File(h) = f.borrow().kind { h } else { return Err(19) };
        let Some(end) = at.checked_add(len).filter(|_| at >= 0 && len > 0) else { return Err(22) };
        let n = self.fs.fstat(h)?.size;
        if end as u64 <= n { return Ok(()); }
        if end as u64 - n > self.fs.space().0 { return Err(28); }
        self.fs.truncate(h, end as u64)
    }
    pub fn get(&self, fd: i32) -> Result<Fd, i32> { if fd < 0 { return Err(EBADF); } self.fds.get(fd as usize).and_then(|x| x.clone()).ok_or(EBADF) }
    /// A library that lies in its archive as it is, at the beginning of a page, is read from there, as on a phone. None: it has to be written out, or is already.
    fn within(&mut self, path: &str) -> Option<u32> {
        // (in a browser the archive is not there as a whole)
        if cfg!(any(target_arch = "wasm32", feature = "lazy")) || self.lazy.is_empty() { return None; }
        let l = self.lazy.get(path).filter(|l| !l.deflated && l.from.1 % 4096 == 0 && l.data.len() as u64 == l.size)?;
        if self.fs.stat(path, true).is_ok_and(|s| s.size == l.size) { return None; }
        let h = self.fs.open(&l.from.0, 0, 0).ok()?;
        if self.fs.part(h, l.from.1, l.size, l.data.as_ptr() as u64) { return Some(h); }
        self.fs.close(h);
        None
    }
    /// What lies in a folder, with the libraries that are still only in their archive: they are there for whoever asks for one of them by its name, too
    pub fn list(&mut self, p: &str) -> Result<Vec<String>, i32> {
        let way = self.fs.way(p, true)?;
        let p = way.as_deref().unwrap_or(p);
        let r = self.fs.list(p);
        if self.lazy.is_empty() { return r; }
        let d = norm(p) + "/";
        let mut more: Vec<String> = self.lazy.range(d.clone()..).take_while(|l| l.0.starts_with(&d)).map(|l| l.0[d.len()..].to_string()).filter(|n| !n.contains('/')).collect();
        if more.is_empty() { return r; }
        let mut v = r.unwrap_or_default();
        more.retain(|n| !v.contains(n));
        v.extend(more);
        Ok(v)
    }
    /// Write a lazy file out, a piece at a time.
    fn extract(&mut self, path: &str) {
        let l = match self.lazy.remove(path) { Some(l) => l, None => return };
        if self.fs.stat(path, true).map_or(false, |s| s.size == l.size) { return; }
        let mut at = 0;
        while let Some(i) = path[at + 1..].find('/') { at += i + 1; let _ = self.fs.mkdir(&path[..at]); }
        let h = match self.fs.open(path, 0o1101, 0o755) { Ok(h) => h, Err(_) => return };
        // what was read is not needed again: twenty megabytes of libraries in an archive would be in memory once more
        if !l.deflated {
            let mut o = 0;
            for d in l.data.chunks(PIECE) { match self.fs.write(h, o, d) { Ok(n) if n == d.len() => {} _ => break } self.fs.forget(d); o += d.len() as u64; }
            self.fs.close(h);
            return;
        }
        let mut inf = crate::natives::io::Inf::new(true);
        let mut buf = vec![0u8; 256 << 10];
        let (mut i, mut o, mut gone) = (0, 0u64, 0);
        loop { match inf.run(&l.data[i..], &mut buf) { Ok((c, n, done)) => { i += c; let _ = self.fs.write(h, o, &buf[..n]); o += n as u64; if i > gone + PIECE || done { self.fs.forget(&l.data[gone..i]); gone = i; } if done || (c == 0 && n == 0) { break; } } Err(_) => break } }
        self.fs.close(h);
    }
    /// The archives whose libraries are seen somewhere, and where: two each
    pub fn archives(&self) -> Vec<String> {
        let mut v: Vec<(&str, &str)> = self.lazy.iter().filter_map(|(p, l)| Some((&l.from.0[..], p.rsplit_once('/')?.0))).collect();
        v.sort();
        v.dedup();
        v.into_iter().flat_map(|(z, d)| [z.to_string(), d.to_string()]).collect()
    }
    /// The libraries that a program names, and those that they name, are written out: another process does not see what is only in an archive
    pub fn unpack_for(&mut self, prog: &str, dirs: &[String]) {
        let (mut todo, mut seen) = (vec![prog.to_string()], std::collections::HashSet::new());
        while let Some(p) = todo.pop() {
            if !seen.insert(p.clone()) || seen.len() > 200 { continue; }
            let real = self.fs.way(&p, true).ok().flatten().unwrap_or_else(|| norm(&p));
            self.extract(&real);
            if let Ok(h) = self.open(&p, 0, 0) { let _ = self.close(h); }
            for n in self.map_file(&p).map(needed).unwrap_or_default() {
                for d in dirs { let q = norm(&format!("{d}/{n}")); if self.stat(&q, true).is_ok() { todo.push(q); break; } }
            }
        }
    }
    /// The file that /proc/self/fd/N means: how somebody who was handed an open file finds its path
    pub fn behind(&self, p: &str) -> Option<String> {
        let f = self.get(p.strip_prefix("/proc/self/fd/").or_else(|| p.strip_prefix("/dev/fd/"))?.parse().ok()?).ok()?;
        let s = f.borrow().path.clone();
        if s.is_empty() { None } else { Some(s) }
    }
    // ---- pipes with a name ----
    /// Is this file a pipe or a local socket? Then what `stat` says of it, else 0.
    fn mark(&mut self, path: &str, s: &Stat) -> u32 {
        if s.size != PIPE.len() as u64 || s.mode & 0o170000 != S_REG { return 0; }
        let mut b = [0; PIPE.len()];
        let h = match self.fs.open(path, 0, 0) { Ok(h) => h, Err(_) => return 0 };
        let r = self.fs.read(h, 0, &mut b);
        self.fs.close(h);
        if r != Ok(PIPE.len()) { 0 } else if b == PIPE { S_PIPE } else if b == SOCK { S_SOCK } else { 0 }
    }
    pub fn mkfifo(&mut self, path: &str, mode: u32) -> Result<(), i32> {
        let h = match self.fs.open(path, O_CREAT | O_EXCL | 1, mode) { Err(EISDIR) => return Err(EEXIST), r => r? };
        let r = self.fs.write(h, 0, PIPE);
        self.fs.close(h);
        r.map(|_| ())
    }
    fn open_pipe(&mut self, ino: u64, flags: i32) -> Result<FKind, i32> {
        self.pipes.retain(|_, p| p.q.strong_count() > p.owed.is_some() as usize);
        let (r, w) = (flags & 3 != 1, flags & 3 != 0);
        let old = self.pipes.get_mut(&ino).and_then(|p| {
            if p.owed.is_some() && (p.reads && r || !p.reads && w) { p.owed = None; }
            p.q.upgrade()
        });
        let fresh = old.is_none();
        if fresh && w && !r && flags & O_NONBLOCK != 0 { return Err(ENXIO); }
        let q = old.unwrap_or_default();
        if fresh { self.pipes.insert(ino, Pipe { q: Rc::downgrade(&q), reads: w, owed: if r && w || flags & O_NONBLOCK != 0 { None } else { Some(q.clone()) } }); }
        self.stirred = true;
        Ok(FKind::Chan(r.then(|| q.clone()), w.then_some(q)))
    }
    pub fn open(&mut self, path: &str, flags: i32, mode: u32) -> Result<i32, i32> {
        if let Some(p) = self.behind(path) { return self.open(&p, flags & !0o300, mode); }
        // (one that has to be new, or no link, is left for the storage to refuse)
        let way = self.fs.way(path, flags & O_NOFOLLOW == 0 && flags & (O_CREAT | O_EXCL) != O_CREAT | O_EXCL)?;
        let path = way.as_deref().unwrap_or(path);
        if !self.lazy.is_empty() {
            let p = norm(path);
            if flags & (3 | O_CREAT | O_TRUNC) == 0 { if let Some(h) = self.within(&p) { return Ok(self.add(OpenFile { kind: FKind::File(h), pos: 0, flags, path: path.to_string() })); } }
            if self.lazy.contains_key(&p) { self.extract(&p); }
        }
        let kind = match path {
            "/dev/null" => FKind::Null,
            "/dev/zero" => FKind::Zero,
            "/dev/urandom" | "/dev/random" => FKind::Random,
            "/dev/ptmx" => { let n = self.ptys.iter().position(|p| p.strong_count() == 0).unwrap_or(self.ptys.len()); let p = crate::pty::Pty::new(n as u32); if n == self.ptys.len() { self.ptys.push(Rc::downgrade(&p)); } else { self.ptys[n] = Rc::downgrade(&p); } FKind::Pty(crate::pty::End::new(&p, true)) }
            _ if path.starts_with("/dev/pts/") => match path[9..].parse::<usize>().ok().and_then(|n| self.ptys.get(n)?.upgrade()) { Some(p) => FKind::Pty(crate::pty::End::new(&p, false)), None => return Err(ENOENT) },
            p => {
                if let Some(b) = self.synth.get(p) { FKind::Bytes(b.clone()) }
                else {
                    let flags = if flags & O_TRUNC != 0 && self.fs.stat(path, true).is_ok_and(|s| self.mark(path, &s) != 0) { flags & !O_TRUNC } else { flags };
                    // only for this one: what was opened on the way here did not know how to come back
                    if let Some(t) = self.patient.take() { self.fs.patience(t); }
                    match self.fs.open(path, flags, mode) {
                        Ok(h) => match self.fs.fstat(h) {
                            Ok(s) if s.size == PIPE.len() as u64 && self.mark(path, &s) != 0 => { self.fs.close(h); if self.mark(path, &s) == S_SOCK { return Err(ENXIO); } self.open_pipe(s.ino, flags)? }
                            _ => FKind::File(h),
                        },
                        // a folder is something that is there already, too
                        Err(EISDIR) if flags & (O_CREAT | O_EXCL) == O_CREAT | O_EXCL => return Err(EEXIST),
                        Err(EISDIR) if flags & 3 == 0 => FKind::Dir,
                        Err(e) => { if told(path) && e != SOON { self.trail.add(format!("open {path}: error {e}")); } return Err(e); }
                    }
                }
            }
        };
        if flags & 3 != 0 && told(path) { self.trail.add(format!("open {path} to write")); }
        Ok(self.add(OpenFile { kind, pos: 0, flags, path: path.to_string() }))
    }
    pub fn close(&mut self, fd: i32) -> Result<(), i32> {
        let f = self.get(fd)?;
        self.fds[fd as usize] = None;
        if !self.flocks.is_empty() || !matches!(f.borrow().kind, FKind::File(_) | FKind::Dir | FKind::Bytes(_)) { self.stirred = true; }
        self.end(f, false);
        if !self.gifts.is_empty() { self.stale(); }
        Ok(())
    }
    /// One name less for something that is open. With the last one it ends, and so do open files that were sent to it and that nobody has taken. `gift`: it was on its way
    /// itself (else who closes a connection of the machine has seen to that).
    pub fn end(&mut self, f: Fd, gift: bool) {
        if Rc::strong_count(&f) != 1 { return; }
        let to = match &f.borrow().kind {
            FKind::File(h) => { self.fs.close(*h); return; }
            FKind::Net(h) => { if gift { self.lost.push(*h); } return; }
            FKind::Chan(Some(q), _) if !self.gifts.is_empty() => Some(Rc::downgrade(q)),
            _ => None,
        };
        self.stirred = true;
        drop(f);
        if let Some(q) = to { self.untaken(|g| g.of.ptr_eq(&q)); }
    }
    fn untaken(&mut self, f: impl Fn(&Gift) -> bool) { let mut i = 0; while i < self.gifts.len() { if f(&self.gifts[i]) { for x in self.gifts.remove(i).fds { self.end(x, true); } i = 0; } else { i += 1; } } }
    /// Messages in a connection that is no more
    fn stale(&mut self) { self.untaken(|g| g.of.strong_count() == 0); }
    /// Writes to a local connection, and open files with it.
    pub fn send(&mut self, fd: i32, b: &[u8], fds: Vec<Fd>) -> Result<usize, i32> {
        let q = match &self.get(fd)?.borrow().kind { FKind::Chan(_, Some(q)) => q.clone(), _ => return Err(EINVAL) };
        let ahead = q.borrow().len();
        let n = self.put(fd, b, None, false)?;
        if n > 0 && !fds.is_empty() { self.stale(); self.gifts.push(Gift { of: Rc::downgrade(&q), ahead, len: n, fds }); }
        Ok(n)
    }
    /// Reads from one, and what comes with it. It ends with the message that has files.
    pub fn recv(&mut self, fd: i32, b: &mut [u8]) -> Result<Option<(usize, Vec<Fd>)>, i32> {
        let q = match &self.get(fd)?.borrow().kind { FKind::Chan(Some(q), _) => Rc::downgrade(q), _ => std::rc::Weak::new() };
        let n = self.gifts.iter().find(|g| g.of.ptr_eq(&q) && q.strong_count() > 0).map_or(usize::MAX, |g| g.ahead + g.len);
        let m = b.len().min(n);
        self.given = Some(vec![]);
        let r = self.read(fd, &mut b[..m], None, &mut |_| {});
        let l = self.given.take().unwrap_or_default();
        Ok(r?.map(|n| (n, l)))
    }
    /// So many bytes have left the queue: files with a message that has begun are for `recv`, and closed if somebody just reads.
    fn passed(&mut self, q: &std::rc::Weak<RefCell<VecDeque<u8>>>, n: usize) {
        let mut i = 0;
        while i < self.gifts.len() {
            let g = &mut self.gifts[i];
            if !g.of.ptr_eq(q) { i += 1; continue; }
            if g.ahead >= n { g.ahead -= n; i += 1; continue; }
            let g = self.gifts.remove(i);
            if let Some(l) = &mut self.given { l.extend(g.fds); } else { for f in g.fds { self.end(f, true); } }
        }
    }
    /// Ok(None): would block
    pub fn read(&mut self, fd: i32, b: &mut [u8], at: Option<u64>, rnd: &mut dyn FnMut(&mut [u8])) -> Result<Option<usize>, i32> {
        let f = self.get(fd)?;
        let f = &mut *f.borrow_mut();
        let pos = at.unwrap_or(f.pos);
        if matches!(f.kind, FKind::Chan(..) | FKind::Event(_) | FKind::Timer(..) | FKind::Ear(_)) { f.pos += 1; }
        let n = match &mut f.kind {
            FKind::File(h) => {
                let r = self.fs.read(*h, pos, b);
                if pos == 0 && told(&f.path) || r.is_err() { self.trail.add(format!("read {} at {pos}: {} of {}{}", f.path, r.map_or_else(|e| format!("error {e}"), |n| n.to_string()), b.len(), r.map_or(String::new(), |n| b[..n.min(16)].iter().map(|c| format!(" {c:02x}")).collect()))); }
                r?
            }
            FKind::Null | FKind::Log(_) => 0,
            FKind::Made(_) => return Err(MADE),
            FKind::Zero => { b.fill(0); b.len() }
            FKind::Random => { rnd(b); b.len() }
            FKind::Bytes(d) => { let s = (pos as usize).min(d.len()); let k = b.len().min(d.len() - s); b[..k].copy_from_slice(&d[s..s + k]); k }
            FKind::Chan(Some(q), _) => {
                let eof = Rc::strong_count(q) == 1;
                let mut q = q.borrow_mut();
                if q.is_empty() { return if eof { Ok(Some(0)) } else { Ok(None) }; }
                let k = b.len().min(q.len());
                let full = q.len() >= FULL;
                for x in b[..k].iter_mut() { *x = q.pop_front().unwrap(); }
                // who waits for room has to look
                if full && q.len() < FULL { self.stirred = true; }
                drop(q);
                if let (false, FKind::Chan(Some(q), _)) = (self.gifts.is_empty(), &f.kind) { let q = Rc::downgrade(q); self.passed(&q, k); }
                return Ok(Some(k));
            }
            FKind::Event(v) => {
                if b.len() < 8 { return Err(EINVAL); }
                if *v == 0 { return Ok(None); }
                b[..8].copy_from_slice(&v.to_le_bytes());
                *v = 0;
                return Ok(Some(8));
            }
            FKind::Timer(at, iv) => {
                if *at == 0 || self.now < *at { return Ok(None); }
                let n = if *iv == 0 { *at = 0; 1 } else { let n = (self.now - *at) / *iv + 1; *at += n * *iv; n };
                if b.len() < 8 { return Err(EINVAL); }
                b[..8].copy_from_slice(&n.to_le_bytes());
                return Ok(Some(8));
            }
            FKind::Ear(e) => {
                let mut e = e.borrow_mut();
                let mut n = 0;
                while let Some(x) = e.news.front() { if n + x.size() > b.len() { break; } n += x.put(&mut b[n..]); e.news.pop_front(); }
                return if n > 0 { Ok(Some(n)) } else if e.news.is_empty() { Ok(None) } else { Err(EINVAL) };
            }
            FKind::Dir => return Err(EISDIR),
            FKind::Tun => return Ok(None),
            FKind::Pty(e) => { f.pos += 1; let r = e.read(b); if let Ok(Some(_)) = r { self.stirred = true; } return r; }
            _ => return Err(EINVAL),
        };
        if at.is_none() { f.pos += n as u64; }
        Ok(Some(n))
    }
    /// Would somebody who writes to it now get rid of something? (Not for sockets of the machine.)
    pub fn room(&self, fd: i32) -> bool { self.get(fd).map_or(true, |f| f.borrow().room()) }
    /// Err(EAGAIN): a pipe is full. Who is not told to come back later (O_NONBLOCK) waits.
    pub fn write(&mut self, fd: i32, b: &[u8], at: Option<u64>) -> Result<usize, i32> { self.put(fd, b, at, false) }
    /// For who has it from somewhere else and cannot give back what is left: never in part. Whether there is room at all, `room` says before.
    pub fn write_whole(&mut self, fd: i32, b: &[u8]) -> Result<usize, i32> { self.put(fd, b, None, true) }
    fn put(&mut self, fd: i32, b: &[u8], at: Option<u64>, whole: bool) -> Result<usize, i32> {
        let f = self.get(fd)?;
        let f = &mut *f.borrow_mut();
        let mut pos = at.unwrap_or(f.pos);
        let app = f.flags & O_APPEND != 0;
        let n = match &mut f.kind {
            FKind::File(h) => { if app && at.is_none() { pos = self.fs.fstat(*h)?.size; } self.fs.write(*h, pos, b)? }
            FKind::Null | FKind::Zero | FKind::Random | FKind::Log(_) | FKind::Tun => b.len(),
            FKind::Made(_) => return Err(MADE),
            FKind::Chan(_, Some(q)) if Rc::strong_count(q) == 1 => return Err(EPIPE),
            FKind::Chan(Some(_), None) if f.flags & 3 == 2 => return Err(EPIPE),
            FKind::Chan(_, Some(q)) => {
                // for an epoll that looks for edges a refusal is news, too
                f.pos += 1 << 32;
                let mut q = q.borrow_mut();
                if q.len() >= FULL { return Err(EAGAIN); }
                // who is ready to wait gets rid of all at once, others of what there is room for; a little is never cut in two
                let k = if f.flags & O_NONBLOCK != 0 && !whole { b.len().min((FULL - q.len()).max(4096)) } else { b.len() };
                q.extend(&b[..k]);
                self.stirred = true;
                return Ok(k);
            }
            FKind::Event(v) => { if b.len() >= 8 { *v += u64::from_le_bytes(b[..8].try_into().unwrap()); } f.pos += 1 << 32; self.stirred = true; return Ok(8); }
            FKind::Pty(e) => { f.pos += 1 << 32; self.stirred = true; return e.write(b); }
            _ => return Err(EBADF),
        };
        if at.is_none() { f.pos = pos + n as u64; }
        Ok(n)
    }
    /// flock(2): a lock belongs to the open file, whoever has it, and ends with it. 1: shared, 2: for one, 8: no more. Err(EAGAIN): somebody else has it
    pub fn flock(&mut self, fd: i32, how: i32) -> Result<(), i32> {
        let me = self.get(fd)?;
        let ino = self.fstat(fd)?.ino;
        self.flocks.retain(|l| l.1.strong_count() > 0);
        let mine = |l: &(u64, std::rc::Weak<RefCell<OpenFile>>, bool)| std::ptr::eq(l.1.as_ptr(), Rc::as_ptr(&me));
        match how & 3 {
            0 if how & 8 != 0 => { self.flocks.retain(|l| !mine(l)); self.stirred = true; }
            k @ (1 | 2) => { if self.flocks.iter().any(|l| l.0 == ino && !mine(l) && (k == 2 || l.2)) { return Err(EAGAIN); } self.flocks.retain(|l| !mine(l)); self.flocks.push((ino, Rc::downgrade(&me), k == 2)); self.stirred = true; }
            _ => return Err(EINVAL),
        }
        Ok(())
    }
    pub fn fsync(&mut self, fd: i32) { if let Ok(f) = self.get(fd) { if let FKind::File(h) = f.borrow().kind { self.fs.fsync(h); } } }
    /// The path of a file without links in it
    pub fn real(&self, p: &str) -> String { self.fs.way(p, true).ok().flatten().unwrap_or_else(|| norm(p)) }
    pub fn stat(&mut self, p: &str, follow: bool) -> Result<Stat, i32> {
        if let Some(p) = self.behind(p) { return if follow { self.stat(&p, true) } else { Ok(Stat { mode: 0o120777, size: 64, mtime: 0, ino: 6, nlink: 1 }) }; }
        let way = self.fs.way(p, follow)?;
        let p = way.as_deref().unwrap_or(p);
        if p.starts_with("/dev/") { return Ok(Stat { mode: 0o020666, size: 0, mtime: 0, ino: 5, nlink: 1 }); }
        if let Some(b) = self.synth.get(p) { return Ok(Stat { mode: S_REG | 0o444, size: b.len() as u64, mtime: 0, ino: Rc::as_ptr(b) as *const u8 as u64 >> 3, nlink: 1 }); }
        // (with detours in its name, too, as `open` finds it)
        let q = if self.lazy.is_empty() || !p.contains("/.") && !p.contains("//") { std::borrow::Cow::Borrowed(p) } else { norm(p).into() };
        if let Some(l) = self.lazy.get(&*q) { return Ok(Stat { mode: S_REG | 0o755, size: l.size, mtime: 0, ino: l.data.as_ptr() as u64, nlink: 1 }); }
        let mut s = self.fs.stat(p, follow)?;
        let k = self.mark(p, &s);
        if k != 0 { s.mode = s.mode & 0o7777 | k; s.size = 0; }
        Ok(s)
    }
    pub fn fstat(&mut self, fd: i32) -> Result<Stat, i32> {
        let f = self.get(fd)?;
        let f = f.borrow();
        Ok(match &f.kind {
            FKind::File(h) => self.fs.fstat(*h)?,
            FKind::Dir => self.fs.stat(&f.path, true)?,
            FKind::Bytes(b) => Stat { mode: S_REG | 0o444, size: b.len() as u64, mtime: 0, ino: Rc::as_ptr(b) as *const u8 as u64 >> 3, nlink: 1 },
            FKind::Chan(..) => Stat { mode: 0o010600, size: 0, mtime: 0, ino: 9, nlink: 1 },
            FKind::Made(m) => Stat { mode: S_REG | 0o600, size: m.size.get(), mtime: 0, ino: Rc::as_ptr(m) as *const u8 as u64 >> 3, nlink: 1 },
            FKind::Net(_) => Stat { mode: 0o140777, size: 0, mtime: 0, ino: 9, nlink: 1 },
            _ => Stat { mode: 0o020666, size: 0, mtime: 0, ino: 5, nlink: 1 },
        })
    }
    pub fn seek(&mut self, fd: i32, off: i64, wh: i32) -> Result<u64, i32> {
        let f = self.get(fd)?;
        // apps ask FFmpeg's private questions with numbers of its own here and rely on the refusal
        if !(0..=4).contains(&wh) { return Err(EINVAL); }
        let size = if wh >= 2 { self.fstat(fd)?.size as i64 } else { 0 };
        let mut f = f.borrow_mut();
        if matches!(f.kind, FKind::Chan(..) | FKind::Net(_) | FKind::Pty(_)) { return Err(ESPIPE); }
        // 3 and 4 look for data and for holes: there are none but the one at the end
        if wh >= 3 && (off < 0 || off >= size) { return Err(ENXIO); }
        let n = match wh { 0 | 3 => off, 1 => f.pos as i64 + off, 4 => size, _ => size + off };
        if n < 0 { return Err(EINVAL); }
        f.pos = n as u64;
        Ok(f.pos)
    }
    /// Readable whole file (configuration, small things).
    pub fn slurp(&mut self, p: &str) -> Option<Vec<u8>> {
        let way = self.fs.way(p, true).ok()?;
        let p = way.as_deref().unwrap_or(p);
        if let Some(b) = self.synth.get(p) { return Some(b.to_vec()); }
        let h = match self.within(p) { Some(h) => h, None => self.fs.open(p, 0, 0).ok()? };
        let n = self.fs.fstat(h).map(|s| s.size).unwrap_or(0);
        let mut v = vec![0; n as usize];
        let k = self.fs.read(h, 0, &mut v).unwrap_or(0);
        v.truncate(k);
        self.fs.close(h);
        Some(v)
    }
    /// Map a whole file read-only for the lifetime of the process.
    pub fn map_file(&mut self, p: &str) -> Option<&'static [u8]> {
        let way = self.fs.way(p, true).ok()?;
        let p = way.as_deref().unwrap_or(p);
        // one of ours: it stays
        if let Some(b) = self.synth.get(p) { let b: &'static Rc<Vec<u8>> = Box::leak(Box::new(b.clone())); return Some(b); }
        let h = match self.within(p) { Some(h) => h, None => self.fs.open(p, 0, 0).ok()? };
        let Ok(n) = self.fs.fstat(h).map(|s| s.size as usize) else { self.fs.close(h); return None };
        if n == 0 { self.fs.close(h); return Some(&[]); }
        let r = self.fs.map(h, 0, n, false, true).ok();
        self.fs.close(h);
        r.map(|p| unsafe { std::slice::from_raw_parts(p, n) })
    }
    /// When a timer goes off, for somebody who waits for it without asking again
    pub fn rings(&self, fd: i32) -> u64 { self.get(fd).map_or(u64::MAX, |f| if let FKind::Timer(at, _) = &f.borrow().kind { if *at != 0 { *at } else { u64::MAX } } else { u64::MAX }) }
    pub fn readable(&self, fd: i32) -> bool {
        match self.get(fd) {
            Err(_) => true,
            Ok(f) => match &f.borrow().kind { FKind::Chan(Some(q), _) => !q.borrow().is_empty() || Rc::strong_count(q) == 1, FKind::Event(v) => *v > 0, FKind::Timer(at, _) => *at != 0 && self.now >= *at, FKind::Unix(d) => d.waiting(), FKind::Ear(e) => !e.borrow().news.is_empty(), FKind::Pty(e) => e.readable(), FKind::Net(_) | FKind::Epoll(_) | FKind::Tun => false, _ => true },
        }
    }
}
pub fn norm(p: &str) -> String { MemFs::norm(p) }

#[cfg(test)]
mod tests {
    /// A library in an archive is read from there, and looks like a file of its own; whoever wants to write gets one.
    #[test]
    fn libraries_in_archives() {
        let mut m = super::MemFs::new();
        // (nobody can make a folder at the very top)
        m.mkdirs("/l");
        let mut f = super::Files::new(Box::new(super::Named::new(Box::new(m))));
        let all: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        let h = f.open("/a.apk", O_CREAT | 1, 0o600).unwrap();
        assert_eq!(f.write(h, &all, None), Ok(all.len()));
        f.close(h).unwrap();
        let data: &'static [u8] = Box::leak(all[4096..4096 + 9000].to_vec().into_boxed_slice());
        for (n, off) in [("/l/x.so", 4096), ("/l/odd.so", 4100)] { f.lazy.insert(n.into(), Lazy { data, deflated: false, size: 9000, from: ("/a.apk".into(), off) }); }
        let h = f.open("/l/../l/x.so", 0, 0).unwrap();
        let (a, b) = (f.fstat(h).unwrap(), f.stat("/l/x.so", true).unwrap());
        assert_eq!((a.size, a.ino, a.mode), (9000, b.ino, b.mode));
        for p in ["/l/../l/x.so", "/l//x.so", "/l/./x.so"] { assert_eq!(f.stat(p, true).map(|s| s.ino), Ok(b.ino), "{p}"); }
        let mut b = vec![0; 20_000];
        let mut none = |_: &mut [u8]| {};
        assert_eq!(f.read(h, &mut b, Some(8000), &mut none), Ok(Some(1000)));
        assert!(b[..1000] == data[8000..]);
        assert_eq!(f.read(h, &mut b, Some(9000), &mut none), Ok(Some(0)));
        assert_eq!(f.read(h, &mut b, Some(70_000), &mut none), Ok(Some(0)));
        assert!(f.slurp("/l/x.so").unwrap() == data);
        assert!(f.fs.stat("/l/x.so", true).is_err(), "nothing was written");
        assert_eq!(f.list("/l/").unwrap(), ["odd.so", "x.so"]);
        f.close(h).unwrap();
        // the number of the handle may be that of another file now
        let h = f.open("/a.apk", 0, 0).unwrap();
        assert_eq!(f.fstat(h).unwrap().size, 20_000);
        f.close(h).unwrap();
        // not at the beginning of a page
        let h = f.open("/l/odd.so", 0, 0).unwrap();
        f.close(h).unwrap();
        assert_eq!(f.fs.stat("/l/odd.so", true).unwrap().size, 9000);
        f.unpack_for("/l/x.so", &[]);
        assert_eq!(f.fs.stat("/l/x.so", true).unwrap().size, 9000);
        let mut l = f.list("/l").unwrap();
        l.sort();
        assert_eq!(l, ["odd.so", "x.so"]);
        assert!(f.list("/nothing").is_err());
    }
    use super::*;
    /// How many files are open below
    fn open(f: &mut Files) -> usize { (0..64).filter(|h| f.fs.fstat(*h).is_ok()).count() }
    /// Files that were sent with a message are closed when nobody takes them: because somebody just reads, or because the other side has gone.
    #[test]
    fn gifts_that_nobody_takes() {
        let mut f = Files::default();
        for way in 0..6 {
            let (x, y): (Queue, Queue) = Default::default();
            let mut end = |i: &Queue, o: &Queue| f.add(OpenFile { kind: FKind::Chan(Some(i.clone()), Some(o.clone())), pos: 0, flags: 2, path: String::new() });
            let (a, b) = (end(&x, &y), end(&y, &x));
            drop((x, y));
            let h = f.open("/f", 2 | O_CREAT, 0o600).unwrap();
            let of = f.get(h).unwrap();
            assert_eq!(f.send(a, b"text", vec![of.clone(), of]), Ok(4));
            f.close(h).unwrap();
            let mut t = [0; 9];
            assert_eq!(open(&mut f), 1, "it is on its way");
            match way {
                0 => { assert_eq!(f.read(b, &mut t, None, &mut |_| {}), Ok(Some(4))); }
                1 => f.close(b).unwrap(),
                2 => { f.close(a).unwrap(); assert_eq!(open(&mut f), 1); f.close(b).unwrap(); }
                3 => { let (n, l) = f.recv(b, &mut t).unwrap().unwrap(); assert_eq!((n, l.len()), (4, 2)); for x in l { f.end(x, true); } }
                // one that is on its way itself, with something on its way in it
                4 => {
                    let (u, v): (Queue, Queue) = Default::default();
                    let c = f.add(OpenFile { kind: FKind::Chan(Some(u.clone()), Some(v.clone())), pos: 0, flags: 2, path: String::new() });
                    let d = f.add(OpenFile { kind: FKind::Chan(Some(v), Some(u)), pos: 0, flags: 2, path: String::new() });
                    let of = f.get(b).unwrap();
                    assert_eq!(f.send(c, b"x", vec![of]), Ok(1));
                    f.close(b).unwrap();
                    assert_eq!(open(&mut f), 1);
                    f.close(d).unwrap();
                    f.close(c).unwrap();
                }
                // a connection of the machine
                _ => {
                    let n = f.add(OpenFile { kind: FKind::Net(77), pos: 0, flags: 2, path: String::new() });
                    let of = f.get(n).unwrap();
                    assert_eq!(f.send(a, b"y", vec![of]), Ok(1));
                    f.fds[n as usize] = None;
                    f.close(b).unwrap();
                    assert_eq!(std::mem::take(&mut f.lost), [77]);
                }
            }
            assert_eq!((open(&mut f), f.gifts.len()), (0, 0), "{way}");
            for h in 3..f.fds.len() { let _ = f.close(h as i32); }
        }
        // an empty file that is mapped does not stay open
        f.open("/none", 1 | O_CREAT, 0o600).and_then(|h| f.close(h)).unwrap();
        assert_eq!((f.map_file("/none").map(|m| m.len()), open(&mut f)), (Some(0), 0));
    }
    /// Who has a file in his memory keeps it when the file grows.
    #[test]
    fn mapped_and_longer() {
        let mut f = MemFs::new();
        put(&mut f, "/m", b"what is there");
        let h = f.open("/m", 2, 0).unwrap();
        let p = f.map(h, 0, 13, true, true).unwrap();
        for i in 1..20 { f.write(h, 13 << i, &[7; 100]).unwrap(); }
        f.truncate(h, 30 << 20).unwrap();
        assert_eq!(unsafe { std::slice::from_raw_parts(p, 13) }, b"what is there");
        assert_eq!((get(&mut f, "/m").len(), &get(&mut f, "/m")[..13]), (30 << 20, &b"what is there"[..]));
    }
    #[derive(Default)]
    struct Ram(Rc<RefCell<BTreeMap<u32, Vec<u8>>>>, u32);
    impl Store for Ram {
        fn create(&mut self) -> Option<u32> { self.1 += 1; self.0.borrow_mut().insert(self.1, vec![]); Some(self.1) }
        fn read(&mut self, id: u32, off: u64, b: &mut [u8]) -> usize { let m = self.0.borrow(); let v = &m[&id]; let k = b.len().min(v.len().saturating_sub(off as usize)); b[..k].copy_from_slice(&v[off as usize..off as usize + k]); k }
        fn write(&mut self, id: u32, off: u64, b: &[u8]) -> bool { let mut m = self.0.borrow_mut(); let v = m.get_mut(&id).unwrap(); let e = off as usize + b.len(); if v.len() < e { v.resize(e, 0); } v[off as usize..e].copy_from_slice(b); true }
        fn free(&mut self, id: u32) { self.0.borrow_mut().remove(&id).expect("freed twice"); }
        fn map(&mut self, _: u32, _: usize) -> Option<*mut u8> { None }
    }
    fn put(f: &mut MemFs, p: &str, b: &[u8]) { let h = f.open(p, 2 | O_CREAT | O_TRUNC, 0).unwrap(); f.write(h, 0, b).unwrap(); f.close(h); }
    fn get(f: &mut MemFs, p: &str) -> Vec<u8> { let h = f.open(p, 0, 0).unwrap(); let n = f.fstat(h).unwrap().size as usize; let mut v = vec![0; n]; assert_eq!(f.read(h, 0, &mut v).unwrap(), n); f.close(h); v }
    #[test]
    fn servers() {
        let mut f = Files::default();
        let net = |f: &mut Files, h| f.add(OpenFile { kind: FKind::Net(h), pos: 0, flags: 2, path: String::new() });
        let (s, t, c) = (net(&mut f, 7), net(&mut f, 8), net(&mut f, 9));
        assert_eq!((f.tcp_bind(s, ([127, 0, 0, 1], 0)), f.tcp_end(s, true)), (Ok(()), None));
        let (ip, port) = f.tcp_end(s, false).unwrap();
        // the name is taken before anybody listens, and nobody can be reached until then
        assert_eq!((ip, port >= 32768, f.tcp_bind(t, (ip, port)), f.tcp_connect(c, &ip, port)), ([127, 0, 0, 1], true, Err(98), None));
        assert_eq!((f.tcp_listen(s), f.tcp_listen(s), f.unix_accept(s, 0)), (Ok(Some(7)), Ok(None), Ok(None)));
        assert_eq!((f.unix_end(s, false), f.tcp_end(s, false).is_some()), (None, true));
        assert_eq!((f.tcp_bind(t, (ip, port)), f.tcp_connect(c, &[8, 8, 8, 8], port), f.tcp_connect(c, &ip, port + 1), f.tcp_connect(c, &ip, port)), (Err(98), None, None, Some(9)));
        let a = f.unix_accept(s, 0).unwrap().unwrap();
        assert_eq!((f.tcp_end(a, false), f.tcp_end(c, true), f.tcp_end(a, true)), (Some((ip, port)), Some((ip, port)), f.tcp_end(c, false)));
        let mut b = [0; 9];
        assert_eq!((f.write(c, b"halo", None), f.read(a, &mut b, None, &mut |_| {}), f.write(a, b"ya", None), f.read(c, &mut b, None, &mut |_| {})), (Ok(4), Ok(Some(4)), Ok(2), Ok(Some(2))));
        f.close(a).unwrap();
        assert_eq!((f.read(c, &mut b, None, &mut |_| {}), f.write(c, b"x", None)), (Ok(Some(0)), Err(EPIPE)));
        f.close(s).unwrap();
        let d = net(&mut f, 10);
        assert_eq!((f.tcp_connect(d, &ip, port), f.tcp_bind(t, (ip, port)), f.tcp_listen(t)), (None, Ok(()), Ok(Some(8))));
        // the address of the new kind means the same
        let mut six = [0; 16]; six[15] = 1;
        assert_eq!(f.tcp_connect(d, &six, port), Some(10));
    }
    #[test]
    fn full_pipes() {
        let mut f = Files::default();
        let q: Rc<RefCell<VecDeque<u8>>> = Default::default();
        let r = f.add(OpenFile { kind: FKind::Chan(Some(q.clone()), None), pos: 0, flags: 0, path: String::new() });
        let w = f.add(OpenFile { kind: FKind::Chan(None, Some(q)), pos: 0, flags: 1 | O_NONBLOCK, path: String::new() });
        let mut b = vec![7; 3 << 20];
        assert_eq!((f.room(w), f.write(w, &b, None), f.room(w), f.write(w, &b[..1], None)), (true, Ok(FULL), false, Err(EAGAIN)));
        f.stirred = false;
        assert_eq!((f.read(r, &mut b[..100], None, &mut |_| {}), f.stirred, f.room(w)), (Ok(Some(100)), true, true));
        assert_eq!((f.write(w, &b[..200], None), f.write(w, &b[..1], None)), (Ok(200), Err(EAGAIN)));
        assert_eq!(f.read(r, &mut b, None, &mut |_| {}), Ok(Some(FULL + 100)));
        // one that waits
        f.get(w).unwrap().borrow_mut().flags = 1;
        assert_eq!((f.write(w, &b, None), f.write(w, &b, None)), (Ok(3 << 20), Err(EAGAIN)));
        f.close(r).unwrap();
        assert_eq!((f.room(w), f.write(w, &b, None)), (true, Err(EPIPE)));
    }
    #[test]
    fn pipes_with_names() {
        let mut f = Files::default();
        assert_eq!((f.mkfifo("/p", 0o600), f.mkfifo("/p", 0o600)), (Ok(()), Err(EEXIST)));
        let s = f.stat("/p", true).unwrap();
        assert_eq!((s.mode & 0o170000, s.size), (0o010000, 0));
        let mut b = [0; 8];
        assert_eq!(f.open("/p", 1 | O_NONBLOCK, 0), Err(ENXIO));
        // the one who waits for a writer does not see an end before there was one
        let r = f.open("/p", 0, 0).unwrap();
        assert_eq!((f.readable(r), f.read(r, &mut b, None, &mut |_| {})), (false, Ok(None)));
        let w = f.open("/p", 1 | O_TRUNC, 0).unwrap();
        assert_eq!((f.write(w, b"hello", None), f.read(r, &mut b, None, &mut |_| {}), &b[..5]), (Ok(5), Ok(Some(5)), &b"hello"[..]));
        f.close(w).unwrap();
        assert_eq!(f.read(r, &mut b, None, &mut |_| {}), Ok(Some(0)));
        f.close(r).unwrap();
        // both ends in one hand, as Realm has it; nothing stays when it is closed
        let a = f.open("/p", 2, 0).unwrap();
        assert_eq!((f.write(a, b"x", None), f.readable(a)), (Ok(1), true));
        f.close(a).unwrap();
        let a = f.open("/p", 2 | O_NONBLOCK, 0).unwrap();
        assert_eq!((f.read(a, &mut b, None, &mut |_| {}), f.stat("/p", true).unwrap().mode & 0o170000), (Ok(None), 0o010000));
    }
    #[test]
    fn names() {
        let mut f = MemFs::new();
        f.mkdirs("/data/app");
        f.mkdirs("/data/app-lib/a.b");
        put(&mut f, "/data/app/x.apk", b"zip");
        let mut f = Named::new(Box::new(f));
        assert_eq!(f.stat("/data/app/a.b-1", true).unwrap_err(), ENOENT);
        f.name("/data/app/a.b-1/base.apk", "/data/app/x.apk");
        f.name("/data/app/a.b-1/lib/arm64", "/data/app-lib/a.b");
        for d in ["/data/app/a.b-1", "/data/app/a.b-1/", "/data/app/a.b-1/lib", "/data/app/a.b-1/lib/arm64"] { assert_eq!(f.stat(d, true).unwrap().mode & S_DIR, S_DIR, "{d}"); }
        assert_eq!(f.list("/data/app/a.b-1").unwrap(), ["base.apk", "lib"]);
        assert_eq!(f.stat("/data/app/a.b-1/lib/../base.apk", true).unwrap().size, 3);
        assert_eq!((f.mkdir("/data/app/a.b-1/lib"), f.open("/data/app/a.b-1", 0, 0)), (Err(EEXIST), Err(EISDIR)));
        assert_eq!((f.mkdir("/data"), f.mkdir("/new"), f.mkdir("//new/"), f.mkdir("/new/x")), (Err(EEXIST), Err(EROFS), Err(EROFS), Err(ENOENT)));
        let h = f.open("/data/app/a.b-1/lib/arm64/libx.so", 2 | O_CREAT, 0).unwrap();
        f.close(h);
        assert_eq!(f.list("/data/app-lib/a.b").unwrap(), ["libx.so"]);
        // others are not touched
        assert_eq!(f.stat("/data/app/a.b-10/base.apk", true).unwrap_err(), ENOENT);
        assert_eq!(f.list("/data/app").unwrap(), ["x.apk"]);
    }
    #[test]
    fn survives() {
        let disk = Rc::new(RefCell::new(BTreeMap::new()));
        let mut f = MemFs::new();
        f.store = Some(Box::new(Ram(disk.clone(), 16)));
        f.mkdir("/d").unwrap();
        for i in 0..50 { put(&mut f, &format!("/d/{i}"), &vec![i as u8; 1000 + i]); }
        put(&mut f, "/big", &vec![7; 300_000]);
        put(&mut f, "/empty", b"");
        let a = f.checkpoint().unwrap();
        assert!(f.checkpoint().is_none());
        // go on after a snapshot: change, delete, rename
        put(&mut f, "/d/3", b"three");
        f.remove("/d/4", Some(false)).unwrap();
        f.rename("/d/5", "/d/6").unwrap();
        let h = f.open("/d/7", 2, 0).unwrap();
        f.write(h, 1007, b"tail").unwrap();
        f.close(h);
        let b = f.checkpoint().unwrap();
        for (meta, late) in [(b, true), (a, false)] {
            let mut g = MemFs::new();
            g.store = Some(Box::new(Ram(disk.clone(), 100)));
            let ids = g.restore(&meta).unwrap();
            assert!(ids.iter().all(|i| disk.borrow().contains_key(i)));
            assert_eq!(g.list("/d").unwrap().len(), if late { 48 } else { 50 });
            assert_eq!(get(&mut g, "/big"), vec![7; 300_000]);
            assert_eq!(get(&mut g, "/empty"), b"");
            assert_eq!(get(&mut g, "/d/49"), vec![49; 1049]);
            if late { assert_eq!(get(&mut g, "/d/3"), b"three"); assert_eq!(get(&mut g, "/d/6"), vec![5; 1005]); let v = get(&mut g, "/d/7"); assert_eq!((v.len(), &v[1007..]), (1011, &b"tail"[..])); }
        }
        // mostly dead snapshots are rewritten and freed
        for i in 0..45 { let _ = f.remove(&format!("/d/{i}"), Some(false)); }
        f.checkpoint().unwrap();
        assert_eq!(f.segs.len(), 1);
        assert_eq!(get(&mut f, "/d/46"), vec![46; 1046]);
        assert_eq!(disk.borrow().len(), 2);
    }
}
