//! The memory calls of Linux on Windows. Address space is reserved, and pages come when they are
//! touched: the fault brings zeros or 4 KiB of the file. What Linux does in its kernel happens
//! here in the process, so pages can be mapped, protected and given back one by one, although
//! Windows would only hand out 64 KiB at a time.
use super::api::*;
use std::collections::BTreeMap;
use std::sync::atomic::*;
use std::sync::{Mutex, MutexGuard};
const PAGE: usize = 4096;
const GRAIN: usize = 65536;
const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Src { Zero, File(u32, u64) }
/// `clean`: nobody could write to it, so the file still has it. `view`: the system maps the file.
#[derive(Clone, Copy, Debug)]
struct M { end: usize, prot: i32, clean: bool, src: Src, view: bool, shared: bool }
/// A stretch of address space from the system; it goes back when nothing in it is used.
struct R { end: usize, live: usize, view: bool }
#[derive(Default)]
struct Maps {
    m: BTreeMap<usize, M>, r: BTreeMap<usize, R>, files: Vec<(H, u32)>,
    /// For `reclaim`, which is not to go through a thousand mappings several times a second: the views (made anew when they are `stale`), and which 64 KiB
    /// got pages of a file since it last came, as many as there is room for. And where it goes on: up to where the views are done, and all of the table if
    /// there was no room for more
    views: Vec<(usize, usize, bool)>, stale: bool, got: Vec<usize>, next: usize, all: Option<usize>,
}
static MAPS: Mutex<Maps> = Mutex::new(Maps { m: BTreeMap::new(), r: BTreeMap::new(), files: Vec::new(), views: Vec::new(), stale: false, got: Vec::new(), next: 0, all: None });
/// Which thread has the table; 0: none. A fault in the middle of that is a mistake of ours, and no reason to wait for oneself.
static WHO: AtomicU32 = AtomicU32::new(0);
struct Held(MutexGuard<'static, Maps>);
impl std::ops::Deref for Held { type Target = Maps; fn deref(&self) -> &Maps { &self.0 } }
impl std::ops::DerefMut for Held { fn deref_mut(&mut self) -> &mut Maps { &mut self.0 } }
impl Drop for Held { fn drop(&mut self) { WHO.store(0, Ordering::Relaxed); } }
fn maps() -> Held { let g = MAPS.lock().unwrap_or_else(|e| e.into_inner()); WHO.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed); Held(g) }
pub fn mine() -> bool { WHO.load(Ordering::Relaxed) == unsafe { GetCurrentThreadId() } }
/// Pages of files that we have read ourselves and could read again
static FILLED: AtomicUsize = AtomicUsize::new(0);
pub fn filled() -> usize { FILLED.load(Ordering::Relaxed) }

pub fn up(n: usize) -> usize { (n + PAGE - 1) & !(PAGE - 1) }
fn prot(p: i32) -> u32 { if p & 2 != 0 { 4 } else if p & 5 != 0 { 2 } else { 1 } }
fn look(a: usize) -> Mbi { let mut m = Mbi::default(); unsafe { VirtualQuery(a, &mut m, std::mem::size_of::<Mbi>()); } m }
/// Every stretch of [a, e) that has pages
fn each(a: usize, e: usize, mut f: impl FnMut(usize, usize)) { let mut p = a; while p < e { let m = look(p); let n = (m.base + m.size).min(e); if n <= p { break; } if m.state == COMMIT { f(p, n - p); } p = n; } }

// ---- one place for all private mappings of the guest, so that cold.rs can keep a table of their pages ----
const ARENA: usize = 1 << 30;
struct Arena { top: usize, free: BTreeMap<usize, usize> }
static PLACE: Mutex<Arena> = Mutex::new(Arena { top: 0, free: BTreeMap::new() });
static LO: AtomicUsize = AtomicUsize::new(0);
static TOP: AtomicUsize = AtomicUsize::new(0);
/// Its address, and how many of its pages have been used
pub fn arena() -> (usize, usize) {
    if LO.load(Ordering::Relaxed) == 0 { let p = unsafe { VirtualAlloc(0, ARENA, RESERVE, 1) }; if p != 0 { PLACE.lock().unwrap().top = p; LO.store(p, Ordering::Relaxed); TOP.store(p, Ordering::Relaxed); } }
    let l = LO.load(Ordering::Relaxed);
    (l, (TOP.load(Ordering::Relaxed) - l) / PAGE)
}
fn inside(a: usize) -> bool { let l = LO.load(Ordering::Relaxed); l != 0 && a >= l && a - l < ARENA }
/// A heap with pointers of 32 bits in a place of some gigabytes that the guest has reserved itself (see unix/fs.rs): where it is, and how far it has been used
static CAGE: AtomicUsize = AtomicUsize::new(0);
static CAGED: AtomicUsize = AtomicUsize::new(0);
pub fn cage() -> (usize, usize) { let l = CAGE.load(Ordering::Relaxed); (l, CAGED.load(Ordering::Relaxed).saturating_sub(l) / PAGE) }
fn enter(t: &Maps, a: usize, e: usize) {
    if inside(a) { return; }
    if CAGE.load(Ordering::Relaxed) == 0 { match t.m.range(..=a).next_back() { Some((k, m)) if m.end >= e && m.end - k >= ARENA && m.src == Src::Zero && !m.shared && m.prot == 0 => { CAGED.store(*k, Ordering::Relaxed); CAGE.store(*k, Ordering::Relaxed); } _ => return } }
    if kept(a) { CAGED.fetch_max(e.min(CAGE.load(Ordering::Relaxed) + ARENA), Ordering::Relaxed); }
}
/// Does cold.rs look after this address?
fn kept(a: usize) -> bool { let l = CAGE.load(Ordering::Relaxed); inside(a) || l != 0 && a >= l && a - l < ARENA }
fn find(n: usize) -> Option<usize> {
    let lo = arena().0;
    if lo == 0 { return None; }
    let mut t = PLACE.lock().unwrap();
    if let Some((a, l)) = t.free.iter().find(|x| *x.1 >= n).map(|x| (*x.0, *x.1)) { t.free.remove(&a); if l > n { t.free.insert(a + n, l - n); } return Some(a); }
    if t.top + n > lo + ARENA { return None; }
    t.top += n;
    TOP.store(t.top, Ordering::Relaxed);
    Some(t.top - n)
}
/// Nothing is mapped at [a, a + n) any more; the place stays ours.
fn leave(a: usize, n: usize) {
    let mut t = PLACE.lock().unwrap();
    let (mut a, mut n) = (a, n);
    if let Some(l) = t.free.remove(&(a + n)) { n += l; }
    if let Some((b, l)) = t.free.range(..a).next_back().map(|x| (*x.0, *x.1)) { if b + l == a { t.free.remove(&b); a = b; n += l; } }
    t.free.insert(a, n);
}
/// The place from `a` on is wanted again: false if it is not free, or not ours.
fn claim(a: usize, n: usize) -> bool {
    let end = LO.load(Ordering::Relaxed) + ARENA;
    let mut t = PLACE.lock().unwrap();
    if a >= t.top {
        if a + n > end { return false; }
        if a > t.top { let b = t.top; t.free.insert(b, a - b); }
        t.top = a + n;
        TOP.store(t.top, Ordering::Relaxed);
        return true;
    }
    let Some((b, l)) = t.free.range(..=a).next_back().map(|x| (*x.0, *x.1)) else { return false };
    if a + n > b + l { return false; }
    t.free.remove(&b);
    if a > b { t.free.insert(b, a - b); }
    if b + l > a + n { t.free.insert(a + n, b + l - a - n); }
    true
}
/// Tell the packer what it may do with the pages of a mapping: only what nobody else has can be packed.
fn tell(k: usize, m: &M) { if kept(k) { crate::cold::guest(k, m.end - k, m.prot, m.src != Src::Zero, m.src == Src::Zero || !m.clean); } }

impl Maps {
    fn hold(&mut self, s: Src, by: i32) { if let Src::File(f, _) = s { let x = &mut self.files[f as usize]; x.1 = (x.1 as i32 + by) as u32; if x.1 == 0 { unsafe { CloseHandle(x.0); } x.0 = 0; } } }
    /// Cut [a, e) out of the table; the pieces that were inside are returned and hold their files until they are put back or `gone`.
    fn carve(&mut self, a: usize, e: usize) -> Vec<(usize, M)> {
        let ks: Vec<usize> = self.m.range(..a).next_back().map(|x| *x.0).into_iter().chain(self.m.range(a..e).map(|x| *x.0)).collect();
        let mut o = vec![];
        for k in ks {
            let m = self.m[&k];
            if m.end <= a { continue; }
            self.stale |= m.view;
            self.m.remove(&k);
            let at = |p: usize, end: usize| M { end, src: match m.src { Src::File(f, o) => Src::File(f, o + (p - k) as u64), s => s }, ..m };
            if k < a { self.m.insert(k, at(k, a)); self.hold(m.src, 1); }
            if m.end > e { self.m.insert(e, at(e, m.end)); self.hold(m.src, 1); }
            o.push((k.max(a), at(k.max(a), m.end.min(e))));
        }
        o
    }
    fn covers(&self, a: usize, e: usize) -> bool { let mut at = a; for (k, m) in self.m.range(..=a).next_back().into_iter().chain(self.m.range(a + 1..e.max(a + 1))) { if *k > at || m.end <= at { break; } at = m.end; if at >= e { break; } } at >= e }
    /// Something is to be mapped at [a, e), where the guest has given back a part, or all: it gets the address space again if that is still ours.
    fn refill(&mut self, a: usize, e: usize) -> bool {
        let (mut holes, mut at) = (vec![], a);
        for (k, m) in self.m.range(..=a).next_back().into_iter().chain(self.m.range(a + 1..e)) {
            if m.end <= at { continue; }
            if *k > at { holes.push((at, *k)); }
            at = m.end;
        }
        if at < e { holes.push((at, e)); }
        if !holes.iter().all(|&(x, y)| inside(x) || self.r.range(..=x).next_back().map_or(false, |(_, r)| !r.view && y <= r.end)) { return false; }
        for (i, &(x, y)) in holes.iter().enumerate() {
            if !inside(x) { self.live(x, (y - x) as isize); } else if !claim(x, y - x) {
                for &(x, y) in &holes[..i] { if inside(x) { leave(x, y - x); } else { self.live(x, -((y - x) as isize)); } }
                return false;
            }
        }
        true
    }
    /// The pages of a piece are not needed any more.
    fn drop_pages(&self, k: usize, m: &M) {
        if m.view { return; }
        if m.clean && m.src != Src::Zero { let mut n = 0; each(k, m.end, |_, l| n += l / PAGE); let _ = FILLED.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some(v.saturating_sub(n))); }
        // the packer hears about it first: another hand may be getting one of these pages back from it at this moment
        if kept(k) { crate::cold::gone(k, m.end - k); }
        unsafe { VirtualFree(k, m.end - k, 0x4000); }
    }
    /// A piece is not in use any more: its pages go, and its address space once that is all free.
    fn gone(&mut self, k: usize, m: M) {
        self.drop_pages(k, &m);
        self.hold(m.src, -1);
        if inside(k) { leave(k, m.end - k); } else { self.live(k, -((m.end - k) as isize)); }
    }
    fn live(&mut self, k: usize, by: isize) {
        let (b, r) = match self.r.range_mut(..=k).next_back() { Some(x) => x, None => return };
        r.live = (r.live as isize + by) as usize;
        if r.live == 0 { let b = *b; unsafe { if r.view { UnmapViewOfFile(b); } else { VirtualFree(b, 0, 0x8000); } } self.r.remove(&b); }
    }
    /// A file view becomes memory that is filled page by page, at the same place.
    fn devolve(&mut self, a: usize) -> bool {
        let (b, end) = match self.r.range(..=a).next_back() { Some((b, r)) if r.view && a < r.end => (*b, r.end), _ => return true };
        // (between the two somebody else may take the place, and then nothing that was in it can come back)
        unsafe { UnmapViewOfFile(b); if VirtualAlloc(b, end - b, RESERVE, 1) != b { super::page::die("somebody took the place of a file in memory\n"); } }
        self.r.get_mut(&b).unwrap().view = false;
        for (_, m) in self.m.range_mut(b..end) { m.view = false; }
        self.stale = true;
        true
    }
    fn keep(&mut self, h: H) -> Option<u32> {
        let mut d = 0;
        unsafe { let p = GetCurrentProcess(); if DuplicateHandle(p, h, p, &mut d, 0, 0, 2) == 0 { return None; } }
        let i = self.files.iter().position(|f| f.1 == 0).unwrap_or_else(|| { self.files.push((0, 0)); self.files.len() - 1 });
        self.files[i] = (d, 0);
        Some(i as u32)
    }
    fn put(&mut self, a: usize, m: M) { self.hold(m.src, 1); self.stale |= m.view; self.m.insert(a, m); }
}
/// A view of a file from the system; `off` in steps of 64 KiB.
pub fn view(h: H, off: u64, n: usize, write: bool) -> Result<usize, i32> {
    unsafe {
        let s = CreateFileMappingW(h, 0, if write { 4 } else { 2 }, 0, 0, 0);
        if s == 0 { return Err(super::fs::last()); }
        let p = MapViewOfFile(s, if write { 2 } else { 4 }, (off >> 32) as u32, off as u32, n);
        let e = super::fs::last();
        CloseHandle(s);
        if p == 0 { Err(e) } else { Ok(p) }
    }
}
/// A read-only view of a whole file that stays.
pub fn whole(h: H, n: usize) -> Result<usize, i32> {
    let p = view(h, 0, n, false)?;
    let mut t = maps();
    let f = t.keep(h).ok_or(24)?;
    t.r.insert(p, R { end: p + up(n), live: up(n), view: true });
    t.put(p, M { end: p + up(n), prot: 1, clean: true, src: Src::File(f, 0), view: true, shared: true });
    Ok(p)
}
pub fn is_file(d: &[u8]) -> bool { let a = d.as_ptr() as usize; let t = maps(); let r = t.m.range(..=a).next_back().map_or(false, |x| x.1.clean && a + d.len() <= x.1.end); r }

/// Memory for the core itself, in a place of its own
pub fn own(n: usize) -> Result<u64, i32> { map(0, n, 3, 0x22, None, 0, false) }
/// A file comes with its size.
pub fn mmap(a: u64, n: usize, p: i32, flags: i32, file: Option<(H, u64)>, off: u64) -> Result<u64, i32> { map(a, n, p, flags, file, off, true) }
fn map(a: u64, n: usize, p: i32, flags: i32, file: Option<(H, u64)>, off: u64, place: bool) -> Result<u64, i32> {
    let n = up(n);
    let (a, fixed, shared) = (a as usize, flags & 0x10_0010 != 0, flags & 1 != 0);
    if n == 0 || off as usize & (PAGE - 1) != 0 || fixed && a & (PAGE - 1) != 0 { return Err(22); }
    let mut t = maps();
    if let Some((h, size)) = file {
        // shared and writable, or big and only read: that is the system's job
        let w = shared && p & 2 != 0;
        let skip = off as usize & (GRAIN - 1);
        let len = (n + skip).min(size.saturating_sub(off - skip as u64) as usize);
        // Who may write to the file, but only reads here, sees at once what is written through another mapping. Only the system can do that,
        // too, and it lets nobody have this kind who may not write.
        let both = if shared && !w && !fixed && off < size { view(h, off - skip as u64, len, true).ok() } else { None };
        if w || both.is_some() || !fixed && p & 2 == 0 && n >= 4 * GRAIN && off < size {
            if fixed { return Err(19); }
            if off >= size { return Err(22); }
            let b = match both { Some(b) => { let mut o = 0; unsafe { VirtualProtect(b, len, prot(p), &mut o); } b } None => view(h, off - skip as u64, len, w)? };
            let f = t.keep(h).ok_or(24)?;
            t.r.insert(b, R { end: b + up(len), live: up(len) - skip, view: true });
            t.put(b + skip, M { end: b + up(len), prot: p, clean: !w && both.is_none(), src: Src::File(f, off), view: true, shared });
            return Ok((b + skip) as u64);
        }
    }
    // MAP_FIXED_NOREPLACE: only where nothing is
    if flags & 0x10_0010 == 0x10_0000 && t.m.range(..a + n).next_back().map_or(false, |(_, m)| m.end > a) { return Err(17); }
    let a = if fixed && (t.covers(a, a + n) || t.refill(a, a + n)) {
        // new contents for a part of what the guest has
        if p & 3 != 0 && file.is_none() { enter(&t, a, a + n); }
        while let Some(k) = t.m.range(..a + n).rev().find(|(_, m)| m.view && m.end > a).map(|x| *x.0) { if !t.devolve(k) { return Err(12); } }
        for (k, m) in t.carve(a, a + n) { t.drop_pages(k, &m); t.hold(m.src, -1); }
        a
    } else if let Some(b) = if place && !fixed { find(n) } else { None } { b } else {
        let want = if fixed { a & !(GRAIN - 1) } else { 0 };
        let len = if fixed { a + n - want } else { n };
        let b = unsafe { VirtualAlloc(want, len, RESERVE, 1) };
        if b == 0 { return Err(if fixed { 17 } else { 12 }); }
        t.r.insert(b, R { end: b + len, live: n, view: false });
        if fixed { a } else { b }
    };
    let src = match file { Some((h, _)) => { let f = t.keep(h).ok_or(24)?; Src::File(f, off) } None => Src::Zero };
    let m = M { end: a + n, prot: p, clean: file.is_some() && p & 2 == 0, src, view: false, shared };
    t.put(a, m);
    tell(a, &m);
    Ok(a as u64)
}
pub fn munmap(a: u64, n: usize) { let mut t = maps(); for (k, m) in t.carve(a as usize, a as usize + up(n)) { t.gone(k, m); } }
/// Is all of this memory that the guest has mapped itself?
pub fn ours(a: usize, e: usize) -> bool { maps().covers(a, e) }
pub fn mprotect(a: u64, n: usize, p: i32) {
    let (a, e) = (a as usize, a as usize + up(n));
    let mut t = maps();
    if !t.covers(a, e) { drop(t); eprintln!("mprotect of memory that is not the guest's: {a:x} {n:x}"); return; }
    if p & 2 != 0 { while let Some(k) = t.m.range(..e).rev().find(|(_, m)| m.view && !m.shared && m.end > a).map(|x| *x.0) { if !t.devolve(k) { return; } } }
    if p & 3 != 0 { enter(&t, a, e); }
    crate::cold::whole(a, e - a);
    for (k, m) in t.carve(a, e) {
        let mut o = 0;
        each(k, m.end, |q, l| unsafe { VirtualProtect(q, l, prot(p), &mut o); });
        // now somebody may write to it: the file does not have it any more
        if m.clean && p & 2 != 0 && m.src != Src::Zero && !m.view { let mut n = 0; each(k, m.end, |_, l| n += l / PAGE); let _ = FILLED.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some(v.saturating_sub(n))); }
        let m = M { clean: m.clean && p & 2 == 0, prot: p, ..m };
        t.m.insert(k, m);
        tell(k, &m);
    }
}
pub fn mremap(a: u64, o: usize, n: usize, f: i32) -> Result<u64, i32> {
    let (a, o, n) = (a as usize, up(o), up(n));
    if n == 0 { return Err(22); }
    if n <= o { if n < o { munmap((a + n) as u64, o - n); } return Ok(a as u64); }
    if f & 1 == 0 { return Err(12); }
    let (m, file) = { let t = maps(); let (k, m) = match t.m.range(..=a).next_back() { Some((k, m)) if m.end > a => (*k, *m), _ => return Err(14) }; let m = M { src: match m.src { Src::File(f, x) => Src::File(f, x + (a - k) as u64), s => s }, ..m }; (m, if let Src::File(f, x) = m.src { Some((t.files[f as usize].0, x)) } else { None }) };
    let flags = if m.shared { 1 } else { 2 };
    let b = match file {
        Some((h, x)) => mmap(0, n, m.prot, flags, Some((h, super::fs::size(h))), x)?,
        None => mmap(0, n, m.prot | 3, flags, None, 0)?,
    } as usize;
    if !m.view {
        // what was written moves along
        crate::cold::whole(a, o);
        let mut l = vec![];
        each(a, a + o, |p, k| l.push((p, k)));
        if m.prot & 2 == 0 && m.clean { l.clear(); }
        for (p, k) in l { unsafe { std::ptr::copy_nonoverlapping(p as *const u8, (b + p - a) as *mut u8, k); } }
    }
    munmap(a as u64, o);
    Ok(b as u64)
}
/// Dropping pages: zeros, or the file again.
pub fn discard(a: usize, n: usize) {
    let (a, e) = (up(a), (a + n) & !(PAGE - 1));
    if a >= e { return; }
    let t = maps();
    let l: Vec<(usize, M)> = t.m.range(..a).next_back().into_iter().chain(t.m.range(a..e)).filter(|(_, m)| m.end > a).map(|(k, m)| (*k.max(&a), M { end: m.end.min(e), ..*m })).collect();
    for (k, m) in l { if m.view { if m.clean { forget(k, m.end - k); } } else { t.drop_pages(k, &m); tell(k, &m); } }
}
/// Whole pages as zeros by dropping them; false if something else lives there.
pub fn zero(a: usize, n: usize) -> bool {
    let e = a + n;
    { let t = maps(); if !t.covers(a, e) || t.m.range(..a).next_back().into_iter().chain(t.m.range(a..e)).any(|(_, m)| m.end > a && m.src != Src::Zero) { return false; } }
    discard(a, n);
    true
}
/// Pages of a view leave our memory; the system keeps them as long as it has room.
pub fn forget(a: usize, n: usize) {
    // a page that is not locked cannot be unlocked, but the attempt takes it out of the working set
    unsafe { if super::wine() { VirtualAlloc(a, n, 0x80000, 4); } else { VirtualUnlock(a, n); } }
}
/// The views that we have of the file behind a handle
fn views(t: &Maps, h: H) -> Vec<usize> {
    let id = |h| super::fs::info(h).map(|i| (i.vol, i.ihi, i.ilo));
    let me = id(h);
    t.m.iter().filter(|(_, m)| m.view && matches!(m.src, Src::File(f, _) if me.is_some() && id(t.files[f as usize].0) == me)).map(|x| *x.0).collect()
}
pub fn viewed(h: H) -> bool { !views(&maps(), h).is_empty() }
/// Windows does not delete, replace or cut off a file that somebody has mapped. Our own views of this one become
/// memory that is read page by page; with `all` also those that are written to, because the file has no name any more
/// and nobody else will see what is in them. True if there were any.
pub fn let_go(h: H, all: bool) -> bool {
    let mut t = maps();
    let mut any = false;
    for k in views(&t, h) { if all || t.m[&k].clean || t.m[&k].prot & 2 == 0 { any |= t.devolve(k); } }
    any
}
/// Somebody touched a page that is not there. True if it is now.
pub fn fault(a: usize, write: bool) -> bool {
    if mine() { return false; }
    // Whoever has the lock of the packer may not come here: this table lies in the program's heap, and a page of that can be locked. It goes well most of the
    // time, so tests do not let it happen at all.
    #[cfg(feature = "trace")]
    if crate::cold::mine() { super::page::die("a page of a mapping was needed with the lock of the packer\n"); }
    let mut t = maps();
    let (s, m) = match t.m.range(..=a).next_back() { Some((s, m)) if a < m.end => (*s, *m), _ => return false };
    if m.view || if write { m.prot & 2 == 0 } else { m.prot & 7 == 0 } { return false; }
    let p = a & !(PAGE - 1);
    let old = look(p);
    // another thread was faster
    if old.state == COMMIT { return old.prot == prot(m.prot) && old.prot > 1; }
    match m.src {
        Src::Zero => {
            // asking for more than the one page saves time; a page takes memory when it is written
            let e = (p + GRAIN - p % GRAIN).min(m.end).min(old.base + old.size);
            // to Windows a page that is packed looks like one that was never used
            let e = if kept(p) { crate::cold::unpacked(p, e) } else { e };
            // others have used it since, and it was packed: ask again
            if e == p { return true; }
            unsafe { VirtualAlloc(p, e - p, COMMIT, prot(m.prot)) != 0 }
        }
        Src::File(f, o) => {
            let (h, at) = (t.files[f as usize].0, o + (p - s) as u64);
            // What it holds is read before the others have to stop for it: the disk may take its time. (Whoever has the table has this, too, and it is no
            // place that cold.rs knows about, which `read_at` would ask.)
            static mut ROOM: [u8; PAGE] = [0; PAGE];
            let b = std::ptr::addr_of_mut!(ROOM) as *mut u8;
            let mut n = 0;
            super::calm(|| unsafe {
                while n < PAGE {
                    let x = at + n as u64;
                    let (mut k, mut ov) = (0, Overlapped { lo: x as u32, hi: (x >> 32) as u32, ..Default::default() });
                    if ReadFile(h, b.add(n), (PAGE - n) as u32, &mut k, &mut ov) == 0 || k == 0 { break; }
                    n += k as usize;
                }
            });
            let there = super::quiet(|| unsafe {
                if VirtualAlloc(p, PAGE, COMMIT, 4) == 0 { return false; }
                std::ptr::copy_nonoverlapping(b, p as *mut u8, n);
                let mut x = 0;
                if m.prot & 2 == 0 { VirtualProtect(p, PAGE, prot(m.prot), &mut x); }
                true
            });
            if there && m.clean { FILLED.fetch_add(1, Ordering::Relaxed); let r = p & !(GRAIN - 1); if t.got.last() != Some(&r) && t.got.len() < t.got.capacity() { t.got.push(r); } }
            there
        }
    }
}
/// Drop what can be read again from a file, in parts of about `most` ns, and, if `deep`, pages that hold only zeros.
/// Returns (file bytes, zero bytes) that were given back, and whether that was all of it: if not the next call goes on.
pub fn reclaim(deep: bool, most: u64) -> (usize, usize, bool) {
    const PART: usize = 1 << 20;
    let began = std::time::Instant::now();
    let late = || most != u64::MAX && began.elapsed().as_nanos() as u64 >= most;
    super::count::want(deep);
    let mut t = maps();
    let (mut f, mut z) = (0, 0);
    let mut inc = [0u8; 256];
    if std::mem::take(&mut t.stale) { t.views = t.m.iter().filter(|x| x.1.view).map(|(k, m)| (*k, m.end, m.clean)).collect(); }
    // what the app shares with its file is still there when our pages go
    for i in 0..t.views.len() {
        let (k, e, clean) = t.views[i];
        if !clean && super::wine() { continue; }
        let mut p = k.max(t.next);
        while p < e { let n = (e - p).min(PART); forget(p, n); f += n; p += n; if late() { t.next = p; return (f, 0, false); } }
    }
    t.next = usize::MAX;
    if t.got.len() == t.got.capacity() {
        // the first time, or there was no room for more
        t.got = Vec::with_capacity(4096);
        t.all = Some(0);
    }
    if let Some(from) = t.all {
        let mut stop = None;
        'all: for (&k, m) in t.m.iter() {
            let mut p = k.max(from);
            if !m.clean || m.view || m.src == Src::Zero { continue; }
            while p < m.end { let e = m.end.min(p + PART); t.drop_pages(p, &M { end: e, ..*m }); f += e - p; p = e; if late() { stop = Some(p); break 'all; } }
        }
        t.all = stop;
        if stop.is_some() { return (f, 0, false); }
    }
    let mut got = std::mem::take(&mut t.got);
    got.sort_unstable();
    got.dedup();
    let mut more = false;
    while let Some(r) = got.pop() {
        for (&k, m) in t.m.range(..=r).next_back().into_iter().chain(t.m.range(r + 1..r + GRAIN)) {
            let (a, e) = (k.max(r), m.end.min(r + GRAIN));
            if a < e && m.clean && !m.view && m.src != Src::Zero { t.drop_pages(a, &M { end: e, ..*m }); f += e - a; }
        }
        if late() { more = !got.is_empty(); break; }
    }
    t.got = got;
    if more { return (f, 0, false); }
    t.next = 0;
    if deep { for (&k, m) in t.m.iter() {
        if m.src != Src::Zero || m.prot & 3 != 3 || m.view { continue; }
        // the Java heap and what is looked after by cold.rs have their own ways
        if k == crate::os::java() || crate::cold::on() && kept(k) { continue; }
        let mut l: Vec<(usize, usize)> = vec![];
        each(k, m.end, |p, n| l.push((p, n)));
        for (p, n) in l {
            let mut i = 0;
            while i < n / PAGE {
                let c = (n / PAGE - i).min(256);
                if !super::page::there(p + i * PAGE, c, inc.as_mut_ptr()) { break; }
                let mut run = 0;
                for j in 0..=c {
                    let zero = j < c && inc[j] & 1 != 0 && unsafe { std::slice::from_raw_parts((p + (i + j) * PAGE) as *const u128, 256) }.iter().all(|v| *v == 0);
                    if zero { run += 1; } else if run > 0 { unsafe { VirtualFree(p + (i + j - run) * PAGE, run * PAGE, 0x4000); } z += run * PAGE; run = 0; }
                }
                i += c;
            }
        }
    } }
    drop(t);
    if deep { z += super::heap::trim(); }
    crate::cold::settle(None);
    (f, z, true)
}
/// Is there memory of any kind?
pub fn mapped(a: usize, n: usize) -> bool { if inside(a) { return ours(a, a + n); } let e = a + n.max(1); let mut p = a; while p < e { let m = look(p); if m.size == 0 || m.state == 0x10000 { return false; } p = m.base + m.size; } true }
/// Everything goes, also the program's heap. Afterwards only what is on the stack and static may be used.
pub fn give_all() {
    crate::cold::halt();
    unsafe {
        let t = maps();
        crate::cold::alone(super::stop);
        for (b, r) in &t.r { if r.view { UnmapViewOfFile(*b); } else { VirtualFree(*b, 0, 0x8000); } }
        std::mem::forget(t);
        if arena().0 != 0 { VirtualFree(arena().0, 0, 0x8000); }
        crate::cold::end();
        VirtualFree(super::heap::lo(), super::heap::end() - super::heap::lo(), 0x4000);
    }
}
/// The table, for debugging
#[allow(dead_code)]
pub fn dump() { let t = maps(); for (k, m) in &t.m { println!("{k:x}-{:x} {m:?}", m.end); } }
