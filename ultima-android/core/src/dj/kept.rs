//! Translated code that stays: made once for each version of an app, while nobody waits, and mapped from its file at the next starts.
//!
//! Its pages are those of a file that nobody writes: the system can take them back and read them again, and they do not count as memory of our own. So many
//! more methods can have code than there is room for otherwise, and they have it from the first picture on.
//!
//! The code is made by the same translator (gen.rs), for the place where it will lie: at a fixed distance behind the tables, the functions that all code shares
//! (`Stubs`) and the code of this process. What another process has somewhere else or under another number (classes, methods, records, static fields, native
//! functions, strings) it does not name but looks up in `links`, a table in front of all code. A file says what belongs there by the DEX file and the number in it
//! (`Name`). A place is filled when a method that needs it is called, if its class has come by then. Until then it says so, and the interpreter does the
//! instruction, which brings the class; then somebody looks again (`refill`).
//!
//! `code-<app>.<n>` in data/system, where no app sees it: pieces of code, each with what a `Unit` needs to know; tables; the end (`Tail`). It is valid for just this
//! program, processor, platform and app (`key`); the tables have a checksum, and so has each piece, which is looked at before it is used for the first time. So a
//! file that was cut off or damaged is not used, or not that part of it. A file is never written again. Those of another version of the app are removed.
//!
//! Methods of the platform are in a file of their own for all apps, `code-android.0` (see `COMMON`), in which nothing of an app has a name.
//!
//! The first start fills most of the room with what it happened to need. When there is no room left and the translator still has a lot to do at each start, all files are
//! made once more as one (`code-<app>.7`), with what is used first. The next start puts it in the place of the others before it looks at any of them.
//!
//! Layouts of classes, and what a class has for a method, are the same in each process with the same DEX files, as long as no other file gives a class of the
//! same name to the same loader, or to one above it. If one does, nothing from here is used any more (`defined`), and nothing is written. The same is true for a class of ours that goes on
//! from one of another file, a module that the app loads later: that one may be another one each time. No code that knows more about such a class is written, and if a
//! file has some, from a start in which the class above it was ours, too, nothing is used any more (`above`).
use super::*;
use crate::class::Method as Meth;

/// What a place in `links` holds
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum Kind {
    /// the number of a class or a method, or NONE
    Class, Method,
    /// the first word of a new object of this class, if one can be made; otherwise 0
    Head,
    Str,
    /// where the record of a method is, or one that lets the interpreter make the call; the same, or 0
    Rec, Sure,
    /// addresses, or 0: of the word with its java.lang.Class object, of a static field, the same and then of the byte that wants to hear of references, and the place of the field, of a function
    Mirror, Static, Holder, Native,
    /// nothing: the code knows where the fields are in objects of this class
    Layout,
}
use Kind::*;
const KINDS: [Kind; 11] = [Class, Method, Head, Str, Rec, Sure, Mirror, Static, Holder, Native, Layout];
impl Kind { fn words(self) -> u32 { match self { Layout => 0, Class | Method | Head | Str => 1, Holder => 6, _ => 2 } } }
/// What it is of: file (a number in `sums`) and number in there; of an array the class of the elements, and how deep. Which word of `links` it is
#[derive(Clone, Copy)]
#[repr(C)]
struct Name { kind: u8, dims: u8, dex: u8, pad: u8, idx: u32, word: u32 }
const PRIM: u8 = 255;
/// A piece: where in the file, how much of it is code, how much altogether, its checksum, whose it is, is it the better kind?
#[derive(Clone, Copy)]
#[repr(C)]
struct Piece { at: u32, code: u32, all: u32, sum: u32, dex: u8, hot: u8, didx: u16 }
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Tail { magic: u64, key: u64, /* where the file has to lie, from the first of all tables on */ base: u32, n: u32, names: u32, sums: u32, word: u32, words: u32, cell: u32, cells: u32, /* the tables; how long the file is */ tables: u32, len: u32, /* how often all of it was made once more */ turn: u32, zero: u32, sum: u64 }
const MAGIC: u64 = u64::from_le_bytes(*b"mgkode02");
const TAIL: usize = std::mem::size_of::<Tail>();
/// What a unit needs to know, behind its code: these, then the ways in, the sites, methods inside (two words each), and by twos the names of methods that nobody may override and of all places in `links`
const HEAD: usize = 4;

/// So many words has `links`, and so many cells are for files, the last ones of all
pub const LINKS: usize = 1 << 17;
pub const CELLS: usize = 28_000;
/// A file has less than so many names, and pieces: they are numbers of two bytes
const NAMES: usize = 1 << 16;
/// At most so much for an app, in so many files
const MOST_BYTES: usize = 7 << 20;
/// and of these so much for the first one, which has what the first start needed
const MOST_FIRST: usize = 2 << 20;
const FILES: usize = 3;
/// What belongs to the platform is the same for all apps: nine tenths of what one needs of it the last one needed, too. So it has a file of its own, `code-android.0`,
/// which the first app on a device writes that is open long enough, and all apps use. Its place is in front of those of the app and always as large, so that they
/// do not have to know whether it is there: so many bytes, words of `links` and cells (`MOST_COMMON`, `WORDS_COMMON`, `CELLS_COMMON`)
const COMMON: &str = "code-android.0";
const MOST_COMMON: usize = 3 << 20;
/// An app that needs less of the platform than so many methods keeps them with its own: the others would find too little
const NEWS_COMMON: usize = 3000;
const WORDS_COMMON: u32 = 26_000;
const CELLS_COMMON: u32 = 5000;
/// So many methods that were worth a translation and have none in a file are worth a file, too, or that all is made once more if there is no room: at most so much and
/// so often for one version of an app, and it has this number until the next start
const LACK: usize = 200;
const MOST_ANEW: usize = 6 << 20;
const TURNS: u32 = 8;
pub const ANEW: usize = 7;
/// So many methods have to be new, and one of so many, before anything is written; and so long an app is open before that, and nobody has touched it. A pause has to
/// be so long, too. Between the pictures of something that moves, as a video, they are shorter than `REST`: then only what takes a small part of one is done
const NEWS: usize = 300;
const PART: usize = 4;
const OPEN: u64 = 20_000_000_000;
const STILL: u64 = 2_000_000_000;
/// So long after the first picture, or after the last touch, what came to work goes to sleep again
const NAP: u64 = 2_500_000_000;
/// If it is so many units at least
const CROWD: usize = 256;
const PAUSE: u64 = 8_000_000;
const REST: u64 = 40_000_000;
/// Only an app with a lot of Java gets a file: one that has interpreted so much until it was open (`NAP`), or that later did in some second what `busy` calls a lot. Those
/// between 9 and 14 million show their first picture an eighth to a fifth sooner with it at each later start. For smaller ones that is a hundredth of a second, and while it is
/// used it takes 0.6 MB of memory of our own and four of the file, which the system can take back
const WORTH: u64 = 9_000_000;
/// So much has to be interpreted before somebody looks again whether there is something new
const NEW: u64 = 16_000_000;
/// Longer ones are not worth their place
const LONG: u32 = 3000;
/// Between two pieces of a file that is being written
const BLOCK: usize = 1 << 16;

struct File {
    /// the one of the platform
    common: bool,
    /// where it lies, and from the first of all tables on; the first word and the first cell
    at: usize, base: usize, len: usize, word: u32, cell: u32,
    pieces: &'static [Piece], names: &'static [Name],
    /// the numbers of the methods in their files, in order, one file after the other (`from`: where each begins), and which piece it is
    keys: &'static [u16], by: &'static [u16], from: Vec<u32>,
    /// here: its files; the slots of our files; the unit of each piece (NONE: none, SLEPT: none now, but it was at work, GONE: not to be used); how far each name is (0: nobody asked, 1: not there yet, 2: there)
    here: Vec<u32>, slot: Vec<u8>, live: Vec<u32>, state: Vec<u8>,
}
const GONE: u32 = u32::MAX - 1;
const SLEPT: u32 = u32::MAX - 2;
#[derive(Default)]
pub struct Kept {
    files: Vec<File>, name: String, key: u64, /* of the file of the platform */ common: u64,
    /// what this process has written into the file of the platform; is that done, for this start?
    put: std::collections::HashSet<MethodId>, shared: bool, opened: bool,
    /// which DEX files were there when the app came: only they count, and the loader of the app
    base: Vec<u32>, /* one of the others has a class of theirs */ off: bool, /* since when the app is open, what was interpreted then */ since: u64,
    /// strings in `links`: file, number, word
    strs: Vec<(u32, u32, u32)>,
    /// those whose classes were not all there: once more in the next pause
    later: Vec<MethodId>, tries: u32,
    pub stats: Stats,
    asked: u64, /* one start writes one file */ done: bool, /* when the pages of the files went last, and the units */ rested: u64, /* the first pause after the first picture; is it an app with a lot of Java? When somebody last looked, and what had been interpreted by then */ shown: u64, heavy: bool, seen: (u64, u64),
}
#[derive(Default, Clone, Copy)]
pub struct Stats { /* times that all of them went to sleep */ pub naps: u32, pub woken: u32, pub not: u32, pub filled: u32, pub refills: u32, pub bad: u32, pub written: usize, pub made: u32, pub refused: u32, pub ns: u64 }
impl Kept {
    pub fn report(&self) -> String {
        if self.name.is_empty() { return String::new(); }
        let (s, own) = (&self.stats, || self.files.iter().filter(|f| !f.common));
        format!("\n  kept: {} files with {} methods and {} KiB{}; {} of them came to work (all went to sleep {} times), {} times not yet, {} damaged; {} places filled, {} in a second look; {} methods ({} not) written, {} KiB in {} ms{}", own().count(), own().map(|f| f.pieces.len()).sum::<usize>(), own().map(|f| f.len).sum::<usize>() >> 10, if self.off { ", not used any more" } else { "" }, s.woken, s.naps, s.not, s.bad, s.filled, s.refills, s.made, s.refused, s.written >> 10, s.ns / 1_000_000, if self.files.first().is_some_and(|f| f.common) { format!("; {} methods of the platform are there for all apps", self.files[0].pieces.len()) } else { String::new() })
    }
    /// Bytes of address space behind the code of this process that files take
    pub fn there(&self) -> bool { !self.files.is_empty() }
    /// What was at work and sleeps now: file, number, is it the better kind?
    pub fn slept(&self) -> impl Iterator<Item = (u32, u16, bool)> + '_ { self.files.iter().flat_map(|f| f.pieces.iter().zip(&f.live).filter(|(_, l)| **l == SLEPT).map(|(p, _)| (f.here[p.dex as usize], p.didx, p.hot != 0))) }
}

/// Eight bytes at a time; the rest as if zeros came behind it
fn sum(b: &[u8], mut h: u64) -> u64 {
    let mut one = |x: u64| { h = (h ^ x).wrapping_mul(0x9e37_79b9_7f4a_7c15); h ^= h >> 29; };
    let mut c = b.chunks_exact(8);
    for x in &mut c { one(u64::from_le_bytes(x.try_into().unwrap())); }
    let mut l = [0; 8];
    l[..c.remainder().len()].copy_from_slice(c.remainder());
    one(u64::from_le_bytes(l) ^ (b.len() as u64) << 56);
    h
}
fn sum32(b: &[u8]) -> u32 { let h = sum(b, 1); (h ^ h >> 32) as u32 }
fn raw<T>(l: &[T]) -> &[u8] { unsafe { std::slice::from_raw_parts(l.as_ptr() as *const u8, std::mem::size_of_val(l)) } }

// ---- the start ----
/// The files of an app have come, `from` on; those of the platform are there already.
pub fn came(vm: &mut Vm, files: &[u32]) { come(vm, files, false); }
/// For tests: programs without an app and without pauses. What is kept for the last DEX file is used from now on; and at the end all of it is written.
pub fn alone(vm: &mut Vm) { let last = vm.dexes.len() as u32 - 1; come(vm, &[last], true); }
pub fn whole(vm: &mut Vm) { while !vm.dj.kept.done && plan(vm) { while next(vm) {} } }
fn come(vm: &mut Vm, files: &[u32], raw: bool) {
    if !vm.dj.kept.name.is_empty() || !cfg!(target_endian = "little") { return; }
    let Some(p) = files.first().map(|d| vm.dexes[*d as usize].name.split('!').next().unwrap().to_string()) else { return };
    // what belongs to the device is small, and there first
    if !p.starts_with("/data/") && !raw || std::env::var("TINYDROID_KEPT").is_ok_and(|v| v == "0") || std::env::var("TINYDROID_DEX").is_ok_and(|v| v == "0") { return; }
    let Some(program) = vm.host.build() else { return };
    let mut h = sum(&program.to_le_bytes(), 7);
    // code for tests is other code
    let test = |k: &str| std::env::var(k).unwrap_or_default();
    h = sum(format!("{} {} {}", vm.heap.check, test("TINYDROID_DEX_LEAVE"), test("TINYDROID_DEX_NOT")).as_bytes(), h);
    let mut c = sum(b"android", h);
    for d in vm.dexes.iter().filter(|d| d.loader == 0) { c = sum(&(rd(d) as u64 | (d.id as u64) << 32).to_le_bytes(), c); c = sum(&(d.data.len() as u64).to_le_bytes(), c); }
    h = sum(&(vm.dexes.len() as u64).to_le_bytes(), h);
    for d in vm.dexes.iter() { h = sum(&(rd(d) as u64 | (d.loader as u64) << 32).to_le_bytes(), h); h = sum(&(d.data.len() as u64).to_le_bytes(), h); }
    let k = &mut vm.dj.kept;
    (k.name, k.key, k.common, k.base) = (format!("code-{:08x}", crate::dex::hash_bytes(p.as_bytes())), h, c, (0..vm.dexes.len() as u32).collect());
    k.since = vm.host.now();
    // (both are asked: what is left of half ones goes, and the one of the platform stays among those that were used last)
    let own = vm.host.shelf(&format!("{}.0", vm.dj.kept.name), Shelf::Is);
    vm.host.shelf(COMMON, Shelf::Is);
    // Without code of its own an app may be a small one, or needs most things only once, and to bring a method to work takes longer than to interpret it once. So
    // the code of the platform waits until there is a lot to do (`first`). If the translator is at work already, there is.
    if own.is_none() && vm.dj.state != 2 { return; }
    if vm.dj.state != 2 { vm.dj.state = 3; first(vm); } else { begun(vm); }
}
/// The translator is there, and the app may be, too: now files can be used.
pub fn begun(vm: &mut Vm) { if !vm.dj.kept.name.is_empty() && !std::mem::replace(&mut vm.dj.kept.opened, true) { open(vm); } }
fn rd(d: &crate::dex::Dex) -> u32 { crate::dex::rd32(d.data, 8) }
/// This program's translator on this processor: where the common functions are says a lot about both.
fn key(vm: &Vm, common: bool) -> u64 { let j = vm.dj.j.as_ref().unwrap(); sum(raw(&j.st.places(j.s.rx as u64)), if common { vm.dj.kept.common } else { vm.dj.kept.key }) }
/// Where the next file of the app has to lie, with its first word and its first cell
fn behind(vm: &Vm) -> (usize, u32, u32) {
    let len = vm.dj.j.as_ref().unwrap().s.len;
    vm.dj.kept.files.last().filter(|f| !f.common).map_or((len + MOST_COMMON, WORDS_COMMON, CELLS_COMMON), |f| (f.base + f.len + 0xffff & !0xffff, f.word + f.words(), f.cell + f.cells()))
}
fn open(vm: &mut Vm) {
    let len = vm.dj.j.as_ref().unwrap().s.len;
    if !map(vm, COMMON, (len, 0, 0), MOST_COMMON, true) { vm.host.shelf(COMMON, Shelf::Remove); }
    for i in 0..FILES {
        let (at, name) = (behind(vm), format!("{}.{i}", vm.dj.kept.name));
        let more = vm.dj.j.as_ref().unwrap().s.more;
        // of another version, or damaged: none of them is of use to those behind it
        if !map(vm, &name, at, len + more - at.0, false) { for k in i..FILES { vm.host.shelf(&format!("{}.{k}", vm.dj.kept.name), Shelf::Remove); } break; }
    }
    let Some(w) = vm.dj.kept.files.last().map(|f| f.word + f.words()) else { return };
    let n = vm.dj.kept.files.iter().map(|f| f.pieces.len()).sum::<usize>();
    let j = vm.dj.j.as_mut().unwrap();
    j.linked = (w as usize * 4 + 4095) & !4095;
    // in one piece from the beginning: a list that grows leaves holes behind, and what nobody has written yet takes no memory
    j.units.reserve_exact(n + n / 4 + 512);
    every(vm);
}
/// This file comes to this place, if there is one and it is right.
fn map(vm: &mut Vm, name: &str, (base, word, cell): (usize, u32, u32), room: usize, common: bool) -> bool {
    let (key, rx) = (key(vm, common), vm.dj.j.as_ref().unwrap().s.rx);
    let Some(len) = vm.host.shelf(name, Shelf::Map(rx + base, room)) else { return false };
    let Some((mut f, sums)) = File::read(rx + base, len, base, word, cell, key) else { vm.host.shelf(name, Shelf::Unmap(rx + base, len)); return false };
    if common && (f.words() > WORDS_COMMON || f.cells() > CELLS_COMMON) { vm.host.shelf(name, Shelf::Unmap(rx + base, len)); return false; }
    f.common = common;
    f.here = sums.iter().map(|s| vm.dj.kept.base.iter().copied().find(|d| rd(&vm.dexes[*d as usize]) == *s && (!common || vm.dexes[*d as usize].loader == 0)).unwrap_or(NONE)).collect();
    f.slot = vec![PRIM; vm.dexes.len()];
    for (k, d) in f.here.iter().enumerate() { if *d != NONE { f.slot[*d as usize] = k as u8; } }
    vm.dj.kept.files.push(f);
    true
}
impl File {
    fn words(&self) -> u32 { self.names.iter().map(|n| n.word + KINDS[n.kind as usize].words()).max().map_or(0, |w| w - self.word) }
    fn cells(&self) -> u32 { self.tail().cells }
    fn tail(&self) -> &'static Tail { unsafe { &*((self.at + self.len - TAIL) as *const Tail) } }
    /// What lies at `at` is a file, if this is not None. Nothing is believed before the checksum of the tables is right.
    fn read(at: usize, len: usize, base: usize, word: u32, cell: u32, key: u64) -> Option<(File, &'static [u32])> {
        if len < TAIL || len % 8 != 0 { return None; }
        let t = unsafe { *((at + len - TAIL) as *const Tail) };
        if t.magic != MAGIC || t.key != key || t.len as usize != len || t.base as usize != base || t.word != word || t.cell != cell || t.tables as usize > len - TAIL || t.tables % 8 != 0 { return None; }
        let tables: &'static [u8] = unsafe { std::slice::from_raw_parts((at + t.tables as usize) as *const u8, len - TAIL - t.tables as usize) };
        if sum(raw(&[Tail { sum: 0, ..t }]), sum(tables, 3)) != t.sum { return None; }
        let (n, names, sums) = (t.n as usize, t.names as usize, t.sums as usize);
        let (a, b) = (n * std::mem::size_of::<Piece>(), names * std::mem::size_of::<Name>());
        if a + b + sums * 4 + n * 4 > tables.len() || sums > 250 || n > NAMES { return None; }
        let p = tables.as_ptr() as usize;
        let (pieces, names, sums, keys, by): (&'static [Piece], &'static [Name], &'static [u32], &'static [u16], &'static [u16]) = unsafe { (std::slice::from_raw_parts(p as *const _, n), std::slice::from_raw_parts((p + a) as *const _, names), std::slice::from_raw_parts((p + a + b) as *const _, sums), std::slice::from_raw_parts((p + a + b + sums * 4) as *const _, n), std::slice::from_raw_parts((p + a + b + sums * 4 + n * 2) as *const _, n)) };
        let mut from = vec![0; sums.len() + 1];
        for p in pieces { if p.dex as usize >= sums.len() { return None; } from[p.dex as usize + 1] += 1; }
        for k in 0..sums.len() { from[k + 1] += from[k]; }
        if by.iter().any(|i| *i as usize >= n) { return None; }
        Some((File { common: false, at, base, len, word, cell, pieces, keys, by, from, names, here: vec![], slot: vec![], live: vec![NONE; n], state: vec![0; names.len()] }, sums))
    }
    fn find(&self, dex: u16, didx: u16) -> Option<usize> {
        let s = *self.slot.get(dex as usize)?;
        if s == PRIM { return None; }
        let (a, e) = (self.from[s as usize] as usize, self.from[s as usize + 1] as usize);
        self.keys[a..e].binary_search(&didx).ok().map(|k| self.by[a + k] as usize)
    }
}
impl Kept {
    /// The piece of a method, of the file that came last: that one is the better one
    fn find(&self, x: &Meth) -> Option<(usize, usize)> { if self.off { return None; } self.files.iter().enumerate().rev().find_map(|(k, f)| f.find(x.dex, x.didx).map(|i| (k, i))) }
    /// The unit whose code lies at this place, from the first of all tables on
    pub fn unit(&self, at: u64) -> Option<usize> {
        let f = self.files.iter().find(|f| (at as usize).wrapping_sub(f.base) < f.len)?;
        let k = f.pieces.partition_point(|p| p.at as usize <= at as usize - f.base).checked_sub(1)?;
        (f.live[k] < SLEPT).then_some(f.live[k] as usize)
    }
}

// ---- methods come to work ----
/// A class is ready: its methods that have code in a file say so to whoever calls them.
#[inline(always)]
pub fn ready(vm: &mut Vm, c: ClassId) { if vm.dj.kept.there() { mark(vm, c); } }
fn mark(vm: &mut Vm, c: ClassId) {
    let k = vm.cls(c);
    if k.dex() == NONE || vm.dj.kept.off { return; }
    // the numbers of its methods lie together, and mostly no file has one of them
    let (lo, hi) = k.numbers();
    k.kept = vm.dj.kept.files.iter().any(|f| {
        let s = match f.slot.get(k.dex() as usize) { Some(s) if *s != PRIM => *s as usize, _ => return false };
        let l = &f.keys[f.from[s] as usize..f.from[s + 1] as usize];
        l.get(l.partition_point(|n| (*n as u32) < lo)).map_or(false, |n| (*n as u32) < hi)
    });
    if k.kept { for m in vm.known_methods(k) { say(vm, vm.mth(m)); } }
}
/// Has somebody a use for this record? It says so if there is code for the method in a file.
fn say(vm: &Vm, x: &mut Meth) { if x.code != 0 && x.flags & (MF_CODE | MF_NATIVE | MF_OVERRIDE | MF_ABSTRACT) == 0 && vm.dj.kept.find(x).is_some() { x.flags |= MF_CODE; } }
/// The record of a method is made, of a class that is ready already and has some code in a file.
pub fn born(vm: &Vm, x: &mut Meth) { if vm.dj.kept.there() { say(vm, x); } }
/// All classes that are ready
fn every(vm: &mut Vm) { for c in 1..vm.classes.len() { if vm.cls(c).status == Status::Initialized { mark(vm, c); } } }
/// Is its code still in the file only?
#[inline(always)]
pub fn asleep(vm: &Vm, x: &Meth) -> bool { x.flags & MF_CODE != 0 && (x.flags & MF_REC == 0 || vm.dj.j.as_ref().unwrap().recs[x.nat as usize].unit == NONE) }
/// Has this method code that can be used now? If it only says that a file has some, that comes to work, or it says so no longer.
#[inline(always)]
pub fn coded(vm: &mut Vm, m: MethodId) -> bool { let x = vm.mth(m); x.flags & MF_CODE != 0 && (!asleep(vm, x) || wake(vm, m, true)) }
/// Take the code of a method from a file. It has none now.
pub fn wake(vm: &mut Vm, m: MethodId, later: bool) -> bool {
    let x = vm.mth(m);
    x.flags &= !MF_CODE;
    let Some((f, i)) = vm.dj.kept.find(x) else { return false };
    if vm.dj.j.as_ref().map_or(true, |j| full(j)) { return false; }
    if vm.dj.kept.files[f].live[i] == GONE { return false; }
    let ok = begin(vm, m, f, i);
    let k = &mut vm.dj.kept;
    if ok { k.stats.woken += 1; } else { k.stats.not += 1; if later && k.files[f].live[i] != GONE && k.later.len() < 4096 { k.later.push(m); } }
    ok
}
fn begin(vm: &mut Vm, m: MethodId, f: usize, i: usize) -> bool {
    let fl = &mut vm.dj.kept.files[f];
    let (at, base, p) = (fl.at, fl.base, fl.pieces[i]);
    let bad = |vm: &mut Vm| { vm.dj.kept.files[f].live[i] = GONE; vm.dj.kept.stats.bad += 1; false };
    if p.at as u64 + p.all as u64 > fl.tail().tables as u64 || p.code > p.all || p.all % 4 != 0 || p.at % 16 != 0 || (p.all - p.code) < HEAD as u32 * 4 { return bad(vm); }
    let b: &'static [u8] = unsafe { std::slice::from_raw_parts((at + p.at as usize) as *const u8, p.all as usize) };
    if sum32(b) != p.sum { return bad(vm); }
    let w: &'static [u32] = unsafe { std::slice::from_raw_parts((at + (p.at + (p.code + 3 & !3)) as usize) as *const u32, (p.all - (p.code + 3 & !3)) as usize / 4) };
    let two = |k: usize| ((w[k] & 0xffff) as usize, (w[k] >> 16) as usize);
    let ((ways, sites), (inner, sure), (links, cold), (cell, cells)) = (two(0), two(1), two(2), two(3));
    let ins = HEAD + ways + sites;
    if ins + inner * 2 + (sure + links + 1) / 2 > w.len() || (cell + cells) as u32 > vm.dj.kept.files[f].cells() { return bad(vm); }
    let half = |k: usize| (w[ins + inner * 2 + k / 2] >> (k % 2 * 16)) as u16;
    // methods whose code lies in here, and those that nobody may override: they have to be there
    let mut more = More::default();
    for k in 0..inner { let (a, b) = (w[ins + k * 2], w[ins + k * 2 + 1]); let Some(m) = method(vm, f, a as u16) else { return false }; more.inner.push(Inner { m, base: a >> 16, up: b as u16, pc: (b >> 16) as u16 }); }
    for k in 0..sure { let Some(m) = method(vm, f, half(k)) else { return false }; if vm.mth(m).bits & M_OVER != 0 { return false; } more.sure.push(m); }
    let r = rec_of(vm, m);
    let x = vm.mth(m);
    if x.flags & MF_REC == 0 { return false; }
    for k in 0..cells { let c = MOST - 1 - (vm.dj.kept.files[f].cell as usize + cell + k); let j = vm.dj.j.as_mut().unwrap(); j.cells[c] = Cell { class: NONE, rec: 0 }; j.poly[c] = 0; }
    for k in 0..links { fill(vm, f, half(sure + k) as usize, true); }
    for s in &more.sure { vm.methods.get(*s).bits |= M_SURE; }
    let open = x.flags & MF_SYNC == 0 && HDR + x.ins().max(crate::dex::rd16(vm.dexes[x.dex as usize].data, x.code as usize) as u32) <= SLACK - 8;
    let j = vm.dj.j.as_mut().unwrap();
    let k = j.spare.pop().unwrap_or(j.units.len() as u32);
    let list = List { p: std::ptr::NonNull::from(&w[HEAD.min(w.len() - 1)]), n: (ways + sites) as u32 };
    let more = if more.inner.is_empty() && more.sure.is_empty() { None } else { Some(Box::new(more)) };
    let u = Unit { m, id: (x.dex, x.didx), at: (base + p.at as usize) as u32, len: p.code, list, ways: ways as u32, more, cold: cold as u16, again: 0, hot: p.hot != 0, hits: 0, fails: 0, used: false, ever: false, idle: 0, open, dead: false, cells: List::default(), ncells: 0, kept: (f as u32) << 16 | i as u32 };
    if k as usize == j.units.len() { j.units.push(u); } else { j.units[k as usize] = u; }
    j.shut();
    let c = j.st.call;
    let rec = &mut j.recs[r as usize];
    (rec.unit, rec.x, rec.code) = (k, 0, c);
    vm.dj.kept.files[f].live[i] = k;
    x.flags |= MF_CODE;
    true
}
/// A unit from a file goes, with its code in it: that may come back.
pub fn left(kept: &mut Kept, unit: u32, piece: u32) { let l = &mut kept.files[piece as usize >> 16].live[piece as usize & 0xffff]; if *l == unit { *l = NONE; } }
/// Code of unit k had to be left. Are there places now that nobody could fill before? True if there are, and it is worth to go on with this code.
pub fn refill(vm: &mut Vm, k: usize) -> bool {
    let u = &vm.dj.j.as_ref().unwrap().units[k];
    if u.kept == NONE || u.dead { return false; }
    let (f, i) = (u.kept as usize >> 16, u.kept as usize & 0xffff);
    let (at, p) = (vm.dj.kept.files[f].at, vm.dj.kept.files[f].pieces[i]);
    let w: &'static [u32] = unsafe { std::slice::from_raw_parts((at + (p.at + (p.code + 3 & !3)) as usize) as *const u32, (p.all - (p.code + 3 & !3)) as usize / 4) };
    let (inner, sure, links) = ((w[1] & 0xffff) as usize, (w[1] >> 16) as usize, (w[2] & 0xffff) as usize);
    let from = HEAD + ((w[0] & 0xffff) + (w[0] >> 16)) as usize + inner * 2;
    let mut any = false;
    for k in sure..sure + links { let n = (w[from + k / 2] >> (k % 2 * 16)) as u16 as usize; if vm.dj.kept.files[f].state[n] != 2 { any |= fill(vm, f, n, false); } }
    vm.dj.kept.stats.refills += any as u32;
    any
}
/// A pause: methods that could not come to work before may do so the next time they are called.
pub fn again_(vm: &mut Vm) {
    let l = std::mem::take(&mut vm.dj.kept.later);
    vm.dj.kept.tries += 1;
    if vm.dj.kept.tries > 200 { return; }
    for m in l { let x = vm.mth(m); if x.flags & MF_CODE == 0 { x.flags |= MF_CODE; } }
}
/// All code of this process is forgotten, with all records: what is in the files may come back.
pub fn flushed(vm: &mut Vm) {
    let k = &mut vm.dj.kept;
    for f in k.files.iter_mut() { f.live.iter_mut().for_each(|l| if *l < SLEPT { *l = NONE }); f.state.fill(0); }
    k.strs.clear();
    k.later.clear();
    if k.there() { every(vm); }
}
/// Objects were moved.
pub fn moved(vm: &mut Vm) { for i in 0..vm.dj.kept.strs.len() { let (d, s, w) = vm.dj.kept.strs[i]; let r = vm.dexes[d as usize].r_strings.get(s); vm.dj.j.as_mut().unwrap().links[w as usize] = r; } }
/// File `dex` gives a class to a loader. If one of ours has a class of that name for the same loader, or for one below it, theirs would have been taken otherwise: nothing here is right any more.
#[inline(always)]
pub fn defined(vm: &mut Vm, dex: u32, loader: u32, desc: &[u8]) { if !vm.dj.kept.name.is_empty() && dex as usize >= vm.dj.kept.base.len() && !vm.dj.kept.off { other(vm, loader, desc); } }
#[cold]
fn other(vm: &mut Vm, loader: u32, desc: &[u8]) {
    let h = crate::dex::hash_bytes(desc);
    let mut last = NONE;
    let l: Vec<u32> = vm.dj.kept.base.iter().map(|d| vm.dexes[*d as usize].set).filter(|s| { let n = *s != last; last = *s; n }).collect();
    let twice = l.iter().any(|s| (*s as usize) < vm.indexes.len() && vm.indexes[*s as usize].find(&vm.dexes, desc, h).is_some_and(|(d, _)| { let of = vm.dexes[d as usize].loader; of == loader || of == u32::MAX || over(vm, loader, of) }));
    if twice { leave(vm); }
}
/// Is a loader asked before another one, because it is above it? (Those beside it, for plugins and parts of advertisements, have what they like.)
fn over(vm: &Vm, a: u32, of: u32) -> bool {
    let obj = |l: u32| vm.loaders.get(l as usize).map_or(0, |l| l.obj);
    let (a, mut l) = (obj(a), obj(of));
    for _ in 0..20 { if l == 0 || a == 0 { return false; } l = vm.get_field(l, "parent") as Ref; if l == a { return true; } }
    false
}
/// Does this class or one above it come from a file that was not there when the app came?
fn foreign(vm: &Vm, mut c: ClassId) -> bool { while c != NONE { let k = vm.cls(c); if k.dex() != NONE && k.dex() as usize >= vm.dj.kept.base.len() { return true; } c = k.sup; } false }
/// Class c, of file `dex`, goes on from `sup` from now on. If that is not ours, and code from a file knows what c was like with another one, that code is wrong now.
#[inline(always)]
pub fn above(vm: &mut Vm, dex: u32, def: u32, sup: ClassId) { if vm.dj.kept.there() && !vm.dj.kept.off && sup != NONE && vm.dexes.len() > vm.dj.kept.base.len() && (dex as usize) < vm.dj.kept.base.len() && foreign(vm, sup) { knows(vm, dex, def); } }
#[cold]
fn knows(vm: &mut Vm, dex: u32, def: u32) {
    let x = vm.dex(dex);
    let t = x.class_def(def).type_idx;
    let of = |m: u32| m < x.n_methods && x.method_id(m).0 == t;
    let any = vm.dj.kept.files.iter().any(|f| f.pieces.iter().any(|p| f.here[p.dex as usize] == dex && of(p.didx as u32))
        || f.names.iter().any(|n| n.dex != PRIM && f.here.get(n.dex as usize) == Some(&dex) && match KINDS[n.kind as usize % KINDS.len()] {
            Class | Head | Mirror | Layout => n.idx == t,
            Method | Rec | Sure | Native => of(n.idx),
            Static | Holder => n.idx < x.n_fields && x.field_id(n.idx).0 == t,
            Str => false,
        }));
    if any { leave(vm); }
}
/// Nothing from files is used from now on.
fn leave(vm: &mut Vm) {
    vm.dj.kept.off = true;
    vm.dj.book = None;
    // whoever is in such code leaves it; those who only say that there is some find out that there is none
    let d = &mut vm.dj;
    let Some(j) = d.j.as_mut() else { return };
    for k in 0..j.units.len() {
        let u = &j.units[k];
        if u.dead || u.kept == NONE { continue; }
        d.born = d.born.wrapping_add(1);
        let x = vm.methods.get(u.m);
        if x.flags & MF_CODE == 0 || j.recs[x.nat as usize].unit != k as u32 { continue; }
        x.flags &= !MF_CODE;
        let r = &mut j.recs[x.nat as usize];
        (r.code, r.x) = (j.st.call, u32::MAX / 2);
    }
}

// ---- names ----
/// The class that a name says, if it is there
fn class(vm: &mut Vm, f: usize, n: &Name) -> Option<ClassId> {
    let mut c = if n.dex == PRIM { *vm.k.prims.get(n.idx as usize)? } else {
        let d = *vm.dj.kept.files[f].here.get(n.dex as usize)?;
        if d == NONE { return None; }
        by_type(vm, d, n.idx)?
    };
    for _ in 0..n.dims { c = *vm.arrays.get(&c)?; }
    Some(c)
}
/// The class of this type that file d itself defines, if it is there
fn by_type(vm: &mut Vm, d: u32, t: u32) -> Option<ClassId> {
    let x = vm.dex(d);
    if t >= x.n_types || x.loader == u32::MAX { return None; }
    let r = vm.heard(x, TYPE, t);
    let c = if r != 0 { r - 1 } else { let s = x.type_desc(t); vm.find_loaded(s, crate::dex::hash_bytes(s), x.loader)? };
    (vm.cls(c).dex() == d).then_some(c)
}
fn by_method(vm: &mut Vm, d: u32, i: u32) -> Option<MethodId> {
    let x = vm.dex(d);
    if i >= x.n_methods { return None; }
    let r = vm.heard(x, METHOD, i);
    let m = if r != 0 { r - 1 } else { let c = by_type(vm, d, x.method_id(i).0)?; vm.find_method_sig(c, x.msig(i))? };
    let y = vm.mth(m);
    (y.dex as u32 == d && y.didx as u32 == i && vm.cls(y.class).dex() == d).then_some(m)
}
/// The static field with this number that a class of file d itself has, if that class is there
fn by_field(vm: &mut Vm, d: u32, i: u32) -> Option<Field> {
    let x = vm.dex(d);
    if i >= x.n_fields { return None; }
    by_type(vm, d, x.field_id(i).0)?;
    let f = vm.resolve_field(x, i).ok()?;
    (f.is_static() && f.didx() == i && vm.cls(f.class()).dex() == d).then_some(f)
}
fn method(vm: &mut Vm, f: usize, n: u16) -> Option<MethodId> { let fl = &vm.dj.kept.files[f]; let n = *fl.names.get(n as usize)?; let d = *fl.here.get(n.dex as usize)?; if d == NONE { None } else { by_method(vm, d, n.idx) } }
/// Put into `links` what name n of file f means here. True if it can be used now.
/// `new`: the code has not run yet. Whom it calls that has never run either may wait until it calls.
fn fill(vm: &mut Vm, f: usize, n: usize, new: bool) -> bool {
    let fl = &vm.dj.kept.files[f];
    let Some(state) = fl.state.get(n).copied() else { return false };
    if state == 2 { return true; }
    let e = fl.names[n];
    let d = if e.dex == PRIM { NONE } else { fl.here.get(e.dex as usize).copied().unwrap_or(NONE) };
    let (kind, w) = (KINDS[e.kind as usize % KINDS.len()], e.word as usize);
    let v = if d == NONE && e.dex != PRIM { None } else { match kind {
        Class | Head | Mirror => class(vm, f, &e).and_then(|c| value(vm, kind, c)),
        Method | Rec | Sure | Native => by_method(vm, d, e.idx).filter(|m| !(new && kind == Rec && vm.mth(*m).flags & MF_CHECKED == 0)).and_then(|m| value(vm, kind, m)),
        Static | Holder => by_field(vm, d, e.idx).and_then(|f| place(vm, f)).map(|at| vm.slots.at(at) as u64),
        Layout => None,
        Str => { let s = if e.idx < vm.dexes[d as usize].n_strings { vm.dexes[d as usize].r_strings.get(e.idx) } else { 0 }; if s != 0 { vm.dj.kept.strs.push((d, e.idx, w as u32)); Some(s as u64) } else { None } }
    } };
    let j = vm.dj.j.as_mut().unwrap();
    let there = v.is_some();
    if there || state == 0 {
        let v = v.unwrap_or(match kind { Class | Method => NONE as u64, Rec => j.recs.at(LAZY), _ => 0 });
        j.links[w] = v as u32;
        if kind.words() > 1 { j.links[w + 1] = (v >> 32) as u32; }
        if let (true, Holder) = (there, kind) {
            let at = by_field(vm, d, e.idx).and_then(|f| place(vm, f)).unwrap();
            let a = vm.slots.flag(at) as u64;
            for (k, v) in [a as u32, (a >> 32) as u32, at].into_iter().enumerate() { vm.dj.j.as_mut().unwrap().links[w + 2 + k] = v; }
        }
    }
    vm.dj.kept.files[f].state[n] = 1 + there as u8;
    vm.dj.kept.stats.filled += there as u32;
    there
}
/// Where a static field is, once its class is ready
fn place(vm: &Vm, f: Field) -> Option<u32> { let k = vm.cls(f.class()); (k.status == Status::Initialized).then(|| k.statics() + f.off()) }
/// What stands in `links` for a class or a method, if it can be used now
fn value(vm: &mut Vm, kind: Kind, id: u32) -> Option<u64> {
    let ready = |c: ClassId| vm.cls(c).status == Status::Initialized;
    Some(match kind {
        Class | Method => id as u64,
        Head => { if !ready(id) { return None; } (id << H_CLASS_SHIFT) as u64 }
        Mirror => { let p = vm.mirrors.at(id); if unsafe { *p } == 0 { return None; } p as u64 }
        Native => { let x = vm.mth(id); if x.flags & (MF_NATIVE | MF_OVERRIDE) == 0 || x.nat == 0 { return None; } let (l, q) = vm.nats.kind(x.nat); if !l && !q { return None; } vm.nats.fns[x.nat as usize - 1] as usize as u64 }
        Rec | Sure => {
            let x = vm.mth(id);
            if x.access() & ACC_STATIC != 0 && !ready(x.class) { return None; }
            let r = rec_of(vm, id);
            let j = vm.dj.j.as_ref().unwrap();
            // a call of a method that wants its arguments in memory is made in another way
            let (c, st) = (j.recs[r as usize].code, &j.st);
            if kind == Rec && [st.nativev, st.native4, st.leafv].contains(&c) || c == st.redo { return None; }
            j.recs.at(r)
        }
        Static | Holder | Str | Layout => return None,
    })
}
/// The first record is for calls of what is not known yet.
pub const LAZY: u32 = 0;
/// Which method does the instruction at pc of m call, as far as its arguments go? Is there an object, and their types
pub fn called(vm: &Vm, m: MethodId, pc: u32) -> (bool, &'static [u8]) {
    let x = vm.mth(m);
    let d = vm.dex(x.dex as u32);
    let at = |k: u32| crate::dex::rd16(d.data, x.code as usize + 16 + (pc + k) as usize * 2);
    (!matches!(at(0) as u8, 0x71 | 0x77), d.shorty(d.method_id(at(1) as u32).1))
}

// ---- a file is made ----
/// What the host does with a file: is there one (that is asked first; what is left of half ones goes, and one with the number ANEW takes the place of all others); put it at this address, where so much room is; forget that; its pages need not be in memory; begin one, more of it, that is all; away with it
pub enum Shelf<'a> { Is, Map(usize, usize), Unmap(usize, usize), Rest(usize, usize), Begin, Add(&'a [u8]), End, Remove }
pub struct Book {
    /// for the platform: nothing of the app may have a name in it
    common: bool,
    base: usize, key: u64, word0: u32, cell0: u32, word: u32, cell: u32,
    todo: Vec<(MethodId, bool)>, next: usize, buf: Vec<u8>, at: usize, before: usize,
    pieces: Vec<Piece>, names: Vec<Name>, map: Map<(Kind, u32, u32), u16>, dexes: Vec<u32>,
    /// of the unit at hand: the names that it needs, the class that each of its cells has seen, does it need something that has no name?
    used: Vec<u16>, seen: Vec<(u32, ClassId)>, first: u32, bad: bool,
    /// so many methods in a row would have taken too long
    late: usize,
    name: String, most: usize, turn: u32,
}
/// The translator begins with this unit once more.
pub fn again(vm: &mut Vm) { if let (true, Some(b)) = (vm.dj.far, vm.dj.book.as_mut()) { b.used.clear(); b.bad = false; } }
/// The place in `links` for this. Its address in this process: code finds it by the distance.
pub fn link(vm: &mut Vm, kind: Kind, id: u32) -> u64 { name(vm, kind, id, 0) }
pub fn field(vm: &mut Vm, kind: Kind, f: Field) -> u64 { let d = vm.cls(f.class()).dex(); name(vm, kind, f.didx(), d) }
/// The code relies on what objects of class c look like.
pub fn layout(vm: &mut Vm, c: ClassId) {
    let b = vm.dj.book.as_ref().unwrap();
    // (`used` is for what has to be filled)
    if !b.map.contains_key(&(Layout, c, 0)) && new(vm, Layout, c, 0).is_none() { vm.dj.book.as_mut().unwrap().bad = true; }
}
pub fn string(vm: &mut Vm, dex: u32, ix: u32) -> u64 { name(vm, Str, ix, dex) }
fn name(vm: &mut Vm, kind: Kind, id: u32, dex: u32) -> u64 {
    let k = match vm.dj.book.as_ref().unwrap().map.get(&(kind, id, dex)) { Some(k) => Some(*k), None => new(vm, kind, id, dex) };
    let b = vm.dj.book.as_mut().unwrap();
    let w = match k { Some(k) => { if !b.used.contains(&k) { b.used.push(k); } b.names[k as usize].word } None => { b.bad = true; 0 } };
    vm.dj.j.as_ref().unwrap().links.at(w)
}
fn new(vm: &mut Vm, kind: Kind, id: u32, dex: u32) -> Option<u16> {
    let (mut dims, mut c) = (0u8, id);
    // whose number is it, and which? What cannot be found again by that has no name
    let (d, idx) = match kind {
        Class | Head | Mirror | Layout => {
            while vm.cls(c).is_array() { c = vm.cls(c).elem(); dims = dims.checked_add(1)?; }
            match vm.k.prims.iter().position(|p| *p == c) {
                Some(p) => (NONE, p as u32),
                None => { let k = vm.cls(c); if k.dex() == NONE || foreign(vm, c) { return None; } let t = vm.dex(k.dex()).class_def(k.def()).type_idx; if by_type(vm, k.dex(), t) != Some(c) { return None; } (k.dex(), t) }
            }
        }
        Method | Rec | Sure | Native => { let x = vm.mth(id); let (d, i, c) = (x.dex as u32, x.didx as u32, x.class); if foreign(vm, c) || by_method(vm, d, i) != Some(id) { return None; } (d, i) }
        Static | Holder => { let f = by_field(vm, dex, id)?; if foreign(vm, f.class()) { return None; } (dex, id) }
        Str => (dex, id),
    };
    if d != NONE && (d as usize >= vm.dj.kept.base.len() || vm.dj.book.as_ref().unwrap().common && vm.dexes[d as usize].loader != 0) { return None; }
    let b = vm.dj.book.as_mut().unwrap();
    let slot = if d == NONE { PRIM } else { match b.dexes.iter().position(|x| *x == d) { Some(k) => k as u8, None => { if b.dexes.len() == 250 { return None; } b.dexes.push(d); b.dexes.len() as u8 - 1 } } };
    let n = kind.words();
    let w = if n > 1 { b.word.next_multiple_of(2) } else { b.word };
    if (w + n) as usize > LINKS || b.names.len() + 1 >= NAMES { return None; }
    b.word = w + n;
    b.names.push(Name { kind: kind as u8, dims, dex: slot, pad: 0, idx, word: w });
    let k = b.names.len() as u16 - 1;
    b.map.insert((kind, id, dex), k);
    Some(k)
}
/// A cell for the call at pc of m, in the file. Which class has it seen in this process?
pub fn cell(vm: &mut Vm, m: MethodId, pc: u32) -> u32 {
    let was = site(vm, m, pc).and_then(|s| { let j = vm.dj.j.as_ref().unwrap(); let c = j.cells[s as usize].class; (j.poly[s as usize] == 0 && c != NONE).then_some(c) });
    let seen = was.filter(|c| { let mut c = *c; while vm.cls(c).is_array() { c = vm.cls(c).elem(); } let d = vm.cls(c).dex(); d != NONE && (d as usize) < vm.dj.kept.base.len() && (!vm.dj.book.as_ref().unwrap().common || vm.dexes[d as usize].loader == 0) }).unwrap_or(NONE);
    let b = vm.dj.book.as_mut().unwrap();
    let k = b.cell;
    if k as usize >= CELLS { b.bad = true; return MOST as u32 - 1; }
    b.cell += 1;
    b.seen.push((k, seen));
    MOST as u32 - 1 - k
}
pub fn seen(vm: &Vm, site: u32) -> ClassId { let k = MOST as u32 - 1 - site; vm.dj.book.as_ref().unwrap().seen.iter().find(|s| s.0 == k).map_or(NONE, |s| s.1) }

/// For tests: TINYDROID_KEPT=<so many ms an app has to be open before its code is written>
fn wait() -> (u64, u64) { static W: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new(); *W.get_or_init(|| std::env::var("TINYDROID_KEPT").ok().and_then(|v| v.parse::<u64>().ok()).filter(|v| *v > 0).map_or((OPEN, STILL), |v| (v * 1_000_000, STILL.min(v * 200_000)))) }
/// Nobody waits for anything for `pause`, of which `ns` are for a part of the file. When to come back, in ns: 0 if there is more to do now, u64::MAX if there is nothing
pub fn idle(vm: &mut Vm, ns: u64, pause: u64) -> u64 {
    if vm.dj.kept.name.is_empty() || vm.dj.kept.off || vm.dj.state == 1 || pause < PAUSE { return u64::MAX; }
    let (open, still) = wait();
    let now = vm.host.now();
    if vm.dj.kept.shown == 0 { vm.dj.kept.shown = now; }
    let k = &mut vm.dj.kept;
    if k.seen.0 == 0 { if now >= k.shown + NAP { k.heavy = vm.insns >= WORTH; k.seen = (now, vm.insns); } }
    else if now > k.seen.0 + 1_000_000_000 { k.heavy |= vm.insns - k.seen.1 > (now - k.seen.0) / (1_000_000_000 / BUSY); k.seen = (now, vm.insns); }
    let from = vm.ext.fw.pulse.hand.max(k.shown);
    // (tests let them sleep again and again)
    let (from, nap) = if open == OPEN { (from, NAP) } else { (from.max(vm.dj.kept.rested), NAP.min(open.max(50_000_000))) };
    let due = if vm.dj.kept.rested > from { u64::MAX } else { from + nap };
    if now >= due { vm.dj.kept.rested = now; rest(vm); }
    let last = vm.ext.fw.pulse.hand.saturating_add(still).max(vm.dj.kept.since + open);
    if now < last { return if now < due { last.min(due) } else { last } - now; }
    if vm.dj.book.is_none() {
        // has anything happened since somebody last wanted to know?
        let k = &mut vm.dj.kept;
        if !k.heavy && wait().0 == OPEN { return u64::MAX; }
        if k.asked != 0 && vm.insns < k.asked + NEW { return u64::MAX; }
        k.asked = vm.insns.max(1);
        if !plan(vm) { return u64::MAX; }
        return 0;
    }
    let t0 = std::time::Instant::now();
    let more = loop {
        if pause < REST && !small(vm, pause / 4) { break true; }
        if !next(vm) { break false; } if t0.elapsed().as_nanos() as u64 > ns { break true; } };
    vm.dj.kept.stats.ns += t0.elapsed().as_nanos() as u64;
    // (behind the file of the platform comes that of the app)
    if more && pause < REST || !more && vm.dj.kept.done { u64::MAX } else { 0 }
}
/// Is the next method done within so many ns? If not another one comes first; and if nothing else is left, that is all.
fn small(vm: &mut Vm, ns: u64) -> bool {
    let b = vm.dj.book.as_ref().unwrap();
    let Some(&(m, hot)) = b.todo.get(b.next) else { return true };
    if price(vm, m, hot) < ns { return true; }
    let b = vm.dj.book.as_mut().unwrap();
    b.late += 1;
    if b.late > b.todo.len() - b.next { b.todo.truncate(b.next); return true; }
    let x = b.todo.remove(b.next);
    b.todo.push(x);
    false
}
/// For tests: TINYDROID_KEPT_ANEW makes all files once more as soon as there is one
fn hurry() -> bool { static W: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *W.get_or_init(|| std::env::var_os("TINYDROID_KEPT_ANEW").is_some()) }
/// The app is open, or a list has come to rest, and nobody does anything: most of the code was for that. Its pages stay with the system, which has them as long as nobody
/// else needs the memory, and the units, eighty bytes each and more for lists, are made again for those that are called again. That takes a microsecond or two for each.
fn rest(vm: &mut Vm) {
    if vm.dj.state == 2 && vm.dj.book.is_none() { sleep(vm); }
    for i in 0..vm.dj.kept.files.len() { let f = &vm.dj.kept.files[i]; let (at, len) = (f.at, f.len); vm.host.shelf("", Shelf::Rest(at, len)); }
}
/// The units from files go, except for those that were at work when a slice ended, and the others close ranks. Nobody is in code.
fn sleep(vm: &mut Vm) {
    let d = &mut vm.dj;
    let j = d.j.as_mut().unwrap();
    let naps = |u: &Unit| u.kept != NONE && u.hits == 0;
    if j.units.iter().filter(|u| !u.dead && naps(u)).count() < if wait().0 == OPEN { CROWD } else { 1 } { return; }
    let old = std::mem::take(&mut j.units);
    let mut to = vec![NONE; old.len()];
    let mut l = Vec::with_capacity(old.iter().filter(|u| !u.dead && !naps(u)).count() + 256);
    for (k, u) in old.into_iter().enumerate() {
        if u.dead { continue; }
        let live = if u.kept != NONE { Some(&mut d.kept.files[u.kept as usize >> 16].live[u.kept as usize & 0xffff]).filter(|l| **l == k as u32) } else { None };
        if naps(&u) { if let Some(l) = live { *l = if u.ever { SLEPT } else { NONE }; } continue; }
        to[k] = l.len() as u32;
        if let Some(l) = live { *l = to[k]; }
        l.push(u);
    }
    // the records say whose unit each of them is: the methods themselves are cold, and stay so
    for r in 0..j.recs.len() {
        let r = &mut j.recs[r];
        // (that of a native method has half an address there)
        if r.unit as usize >= to.len() || [j.st.nativev, j.st.native4, j.st.leafv].contains(&r.code) { continue; }
        if to[r.unit as usize] != NONE { r.unit = to[r.unit as usize]; continue; }
        (r.code, r.unit) = (j.st.call, NONE);
        if r.x < u32::MAX / 2 { r.x = 0; }
    }
    j.units = l;
    j.spare = vec![];
    // nobody comes in by a door that somebody remembers: there is no unit behind it any more
    j.shut();
    // the places of those that are dead are free already (`gaps`)
    for o in j.order.iter_mut() { o.1 = to[o.1 as usize]; }
    j.order.retain(|o| o.1 != NONE);
    d.unit = NONE;
    d.kept.stats.naps += 1;
}
/// Which methods are worth to be in the next file? Those that have code now and those that had, the most used first; then all that ever ran.
fn plan(vm: &mut Vm) -> bool {
    if vm.dj.kept.done { return false; }
    if vm.dj.state != 2 { vm.dj.state = 3; if !first(vm) { return false; } }
    let j = vm.dj.j.as_ref().unwrap();
    // first what is for all apps, if that is not there yet
    let common = !vm.dj.kept.shared && !vm.dj.kept.files.first().is_some_and(|f| f.common);
    let own = || vm.dj.kept.files.iter().filter(|f| !f.common);
    let before: usize = own().map(|f| f.len).sum();
    let anew = !common && (own().count() >= FILES || before + (MOST_BYTES >> 3) > MOST_BYTES || hurry() && before > 0);
    // (if nearly all that is there was used, too, the next start would only miss something else)
    let rests: usize = own().flat_map(|f| f.pieces.iter().zip(&f.live)).filter(|(_, u)| **u != SLEPT && !j.units.get(**u as usize).is_some_and(|u| u.ever)).map(|(p, _)| p.all as usize).sum();
    if anew && rests < before / 5 && !hurry() { return false; }
    let turn = own().next().map_or(0, |f| f.tail().turn);
    if anew && turn >= TURNS { return false; }
    let is: usize = own().map(|f| f.pieces.len()).sum();
    let mut l: Vec<(bool, u8, u32, MethodId)> = j.units.iter().filter(|u| !u.dead && u.kept == NONE && u.ever).map(|u| (u.hot, u.hits, u.at, u.m)).collect();
    l.sort_unstable_by_key(|x| (std::cmp::Reverse((x.0, x.1)), x.2));
    let mut l: Vec<(MethodId, bool)> = l.into_iter().map(|x| (x.3, x.0)).collect();
    let first = l.len();
    l.extend(warm::known(vm));
    // then what came from files and was used, the most used first
    if anew {
        let j = vm.dj.j.as_ref().unwrap();
        let mut k: Vec<(bool, u8, MethodId)> = j.units.iter().filter(|u| !u.dead && u.kept != NONE && u.ever).map(|u| (u.hot, u.hits, u.m)).collect();
        for (d, i, hot) in vm.dj.kept.slept().collect::<Vec<_>>() { if let Some(m) = by_method(vm, d, i as u32) { k.push((hot, 0, m)); } }
        k.sort_unstable_by(|a, b| b.cmp(a));
        l.extend(k.into_iter().map(|x| (x.2, x.0)));
    }
    for m in 0..vm.methods.len() { if vm.mth(m).flags & MF_CHECKED != 0 { l.push((m, false)); } }
    let mut have = std::collections::HashSet::new();
    let (mut at, mut lack) = (0, 0);
    l.retain(|(m, hot)| {
        at += 1;
        let x = vm.mth(*m);
        x.code != 0 && x.flags & (MF_NATIVE | MF_OVERRIDE | MF_ABSTRACT | MF_GETTER | MF_SETTER | MF_NOP | MF_HOOK) == 0 && (x.dex as usize) < vm.dj.kept.base.len() && vm.cls(x.class).dex() == x.dex as u32 && vm.cls(x.class).status == Status::Initialized && !foreign(vm, x.class)
            && crate::dex::rd32(vm.dexes[x.dex as usize].data, x.code as usize + 12) <= LONG && (!common || vm.dexes[x.dex as usize].loader == 0) && !vm.dj.kept.put.contains(m) && {
                let there = vm.dj.kept.find(x);
                let new = there.map_or(true, |(f, i)| *hot && vm.dj.kept.files[f].pieces[i].hot == 0);
                (new || anew && there.is_some_and(|(f, _)| !vm.dj.kept.files[f].common)) && have.insert(*m) && { lack += (new && at <= first) as usize; true }
            }
    });
    let test = wait().0 != OPEN && is == 0 && !l.is_empty() || anew && hurry();
    let few = if common { l.len() < NEWS_COMMON } else { lack < LACK && (anew || l.len() < NEWS.max(is / PART)) };
    if few && !test { if common { vm.dj.kept.shared = true; return plan(vm); } return false; }
    let (key, len) = (key(vm, common), vm.dj.j.as_ref().unwrap().s.len);
    // (what takes the place of all others lies where the first one does)
    let (base, word, cell) = if common { (len, 0, 0) } else if anew { (len + MOST_COMMON, WORDS_COMMON, CELLS_COMMON) } else { behind(vm) };
    let k = &vm.dj.kept;
    let name = if common { COMMON.to_string() } else { format!("{}.{}", k.name, if anew { ANEW } else { k.files.iter().filter(|f| !f.common).count() }) };
    let (before, most) = if common { (0, MOST_COMMON) } else if anew { (0, MOST_ANEW) } else { (before, if before == 0 { MOST_FIRST } else { MOST_BYTES }) };
    if vm.host.shelf(&name, Shelf::Begin).is_none() { return false; }
    vm.dj.book = Some(Box::new(Book { common, base, key, word0: word, cell0: cell, word, cell, todo: l, next: 0, buf: vec![], at: 0, before, pieces: vec![], names: vec![], map: Map::default(), dexes: vec![], used: vec![], seen: vec![], first: 0, bad: false, late: 0, name, most, turn: turn + anew as u32 }));
    true
}
/// One more method, or the end. False when all is done.
fn next(vm: &mut Vm) -> bool {
    let b = vm.dj.book.as_mut().unwrap();
    let (words, cells) = if b.common { (WORDS_COMMON as usize, CELLS_COMMON as usize) } else { (LINKS, CELLS) };
    let whole = b.before + b.at + (b.pieces.len() * 24 + b.names.len() * std::mem::size_of::<Name>()) + (64 << 10) > b.most || b.word as usize + 512 > words || b.names.len() + 512 > NAMES || b.cell as usize + 256 > cells || b.pieces.len() + 1 >= NAMES;
    let j = vm.dj.j.as_ref().unwrap();
    if whole || b.next >= b.todo.len() || full(j) { end(vm); return false; }
    let (m, hot) = b.todo[b.next];
    b.next += 1;
    b.late = 0;
    (b.first, b.bad) = (b.cell, false);
    b.seen.clear();
    b.used.clear();
    let (st, top) = (j.st, b.base + b.at);
    let x = vm.mth(m);
    // whose code is it?
    let own = name_of(vm, m);
    vm.dj.far = true;
    let u = if own { gen::unit(vm, m, &st, top, hot) } else { None };
    vm.dj.far = false;
    let Some(u) = u.filter(|_| !vm.dj.book.as_ref().unwrap().bad) else { vm.dj.kept.stats.refused += 1; return true };
    // the methods inside have names already, those that nobody may override get theirs now
    let links = vm.dj.book.as_ref().unwrap().used.clone();
    let mut of = |vm: &mut Vm, m: MethodId| { name(vm, Method, m, 0); vm.dj.book.as_ref().unwrap().map.get(&(Method, m, 0)).copied() };
    let inner: Option<Vec<u16>> = u.more.inner.iter().map(|i| of(vm, i.m)).collect();
    let sure: Option<Vec<u16>> = u.more.sure.iter().map(|m| of(vm, *m)).collect();
    let b = vm.dj.book.as_mut().unwrap();
    let (Some(inner), Some(sure)) = (inner, sure) else { vm.dj.kept.stats.refused += 1; return true };
    let cells = b.cell - b.first;
    if u.ways.len().max(u.sites.len()).max(cells as usize) > 0xffff { return true; }
    let mut w = vec![u.ways.len() as u32 | (u.sites.len() as u32) << 16, inner.len() as u32 | (sure.len() as u32) << 16, links.len() as u32 | u.cold.min(9999) << 16, (b.first - b.cell0) | cells << 16];
    w.extend(&u.ways);
    w.extend(&u.sites);
    for (i, n) in u.more.inner.iter().zip(inner) { w.extend([n as u32 | i.base << 16, i.up as u32 | (i.pc as u32) << 16]); }
    let l: Vec<u16> = sure.into_iter().chain(links).collect();
    w.extend(l.chunks(2).map(|c| c[0] as u32 | (*c.get(1).unwrap_or(&0) as u32) << 16));
    let from = b.buf.len();
    b.buf.extend(&u.code);
    b.buf.resize(b.buf.len().next_multiple_of(4), 0xcc);
    b.buf.extend(raw(&w));
    let all = b.buf.len() - from;
    let slot = b.dexes.iter().position(|d| *d == x.dex as u32).unwrap() as u8;
    b.pieces.push(Piece { at: b.at as u32, code: u.code.len() as u32, all: all as u32, sum: sum32(&b.buf[from..]), dex: slot, hot: hot as u8, didx: x.didx });
    b.buf.resize(b.buf.len().next_multiple_of(16), 0xcc);
    b.at += b.buf.len() - from;
    if b.common { vm.dj.kept.put.insert(m); }
    vm.dj.kept.stats.made += 1;
    if b.buf.len() >= BLOCK { return pour(vm); }
    true
}
/// Has this method a name? Its own number is always there, so that its file has a slot.
fn name_of(vm: &mut Vm, m: MethodId) -> bool { name(vm, Method, m, 0); let b = vm.dj.book.as_mut().unwrap(); b.used.clear(); !std::mem::take(&mut b.bad) }
/// What is there goes to the file. False if that fails: there will be none.
fn pour(vm: &mut Vm) -> bool {
    let mut b = vm.dj.book.take().unwrap();
    let name = b.name.clone();
    if vm.host.shelf(&name, Shelf::Add(&b.buf)).is_none() { vm.host.shelf(&name, Shelf::Remove); vm.dj.kept.done = true; vm.log(5, "vm", &format!("{name}: the file cannot be written")); return false; }
    vm.dj.kept.stats.written += b.buf.len();
    b.buf.clear();
    vm.dj.book = Some(b);
    true
}
fn end(vm: &mut Vm) {
    let mut b = vm.dj.book.take().unwrap();
    // (the file of the app may come in the same start)
    if b.common { (vm.dj.kept.shared, vm.dj.kept.asked) = (true, 0); } else { vm.dj.kept.done = true; }
    if b.pieces.is_empty() { vm.host.shelf(&b.name, Shelf::Remove); return; }
    let mut by: Vec<u16> = (0..b.pieces.len() as u16).collect();
    by.sort_by_key(|i| { let p = &b.pieces[*i as usize]; (p.dex, p.didx) });
    let sums: Vec<u32> = b.dexes.iter().map(|d| rd(&vm.dexes[*d as usize])).collect();
    let from = b.buf.len();
    let tables = b.at;
    let keys: Vec<u16> = by.iter().map(|i| b.pieces[*i as usize].didx).collect();
    for l in [raw(&b.pieces), raw(&b.names), raw(&sums), raw(&keys), raw(&by)] { b.buf.extend(l); }
    b.buf.resize(from + (b.buf.len() - from).next_multiple_of(8), 0);
    let len = tables + b.buf.len() - from + TAIL;
    let mut t = Tail { magic: MAGIC, key: b.key, base: b.base as u32, n: b.pieces.len() as u32, names: b.names.len() as u32, sums: sums.len() as u32, word: b.word0, words: b.word - b.word0, cell: b.cell0, cells: b.cell - b.cell0, tables: tables as u32, len: len as u32, turn: b.turn, zero: 0, sum: 0 };
    t.sum = sum(raw(&[t]), sum(&b.buf[from..], 3));
    b.buf.extend(raw(&[t]));
    let name = b.name.clone();
    vm.dj.book = Some(b);
    if pour(vm) { vm.host.shelf(&name, Shelf::End); }
    vm.dj.book = None;
}
