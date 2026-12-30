//! Zero-copy DEX reader. Nothing is unpacked: every accessor reads straight
//! from the mapped file, so an idle class costs no RAM at all.
use std::cell::Cell;

pub const NO_INDEX: u32 = 0xffff_ffff;

/// Sparse index -> u32 table. The ids go in groups of 64, and most groups of a big file have no value at all, so there is only half a word for each, which
/// says where the group is. That has a word with a bit for each id that has a value, and a list of just those values. Only what a program really uses of a
/// dex file's ids takes memory, and hardly more than the values themselves.
pub struct Cache32 { top: Cell<*mut u16>, groups: Cell<*mut Some64>, n: u32, len: Cell<u16>, room: Cell<u16> }
#[derive(Clone, Copy)]
struct Some64 { bits: u64, v: *mut u32 }
/// Lists of so many words, cut from blocks without anything in between
const SIZES: [u8; 13] = [2, 4, 6, 8, 12, 16, 20, 24, 32, 40, 48, 56, 64];
struct Lists { free: [*mut u32; SIZES.len()], at: *mut u32, left: usize }
static mut LISTS: Lists = Lists { free: [std::ptr::null_mut(); SIZES.len()], at: std::ptr::null_mut(), left: 0 };
impl Lists {
    unsafe fn take(&mut self, k: usize) -> *mut u32 {
        let p = self.free[k];
        if !p.is_null() { self.free[k] = (p as *mut *mut u32).read_unaligned(); return p; }
        let n = SIZES[k] as usize;
        if self.left < n {
            // what is left becomes smaller lists
            while self.left >= 2 { let j = SIZES.iter().rposition(|s| *s as usize <= self.left).unwrap(); let n = SIZES[j] as usize; self.give(self.at, j); self.at = self.at.add(n); self.left -= n; }
            self.at = Box::leak(vec![0u32; 4096 - 4].into_boxed_slice()).as_mut_ptr();
            self.left = 4096 - 4;
        }
        let p = self.at;
        self.at = p.add(n);
        self.left -= n;
        p
    }
    unsafe fn give(&mut self, p: *mut u32, k: usize) { (p as *mut *mut u32).write_unaligned(self.free[k]); self.free[k] = p; }
}
/// Which of the sizes has a list for n values?
#[inline]
fn class_of(n: u32) -> usize { const OF: [u8; 65] = { let (mut t, mut n) = ([0; 65], 0); while n <= 64 { let mut k = 0; while (SIZES[k] as usize) < n { k += 1; } t[n] = k as u8; n += 1; } t }; OF[n as usize] as usize }
/// How many groups more there is room for when there is none left: it is not much that is not used of it.
const MORE: u16 = 8;
impl Cache32 {
    pub fn new(n: u32) -> Self { let n = (n + 63) / 64; assert!(n < 1 << 16); Cache32 { top: Cell::new(std::ptr::null_mut()), groups: Cell::new(std::ptr::null_mut()), n, len: Cell::new(0), room: Cell::new(0) } }
    /// The two tables on top, and the lists that they lead to
    #[cfg(feature = "trace")]
    pub fn places(&self) -> Vec<(usize, usize)> {
        if self.top.get().is_null() { return vec![]; }
        let mut l = vec![(self.top.get() as usize, self.n as usize * 2), (self.groups.get() as usize, self.room.get() as usize * std::mem::size_of::<Some64>())];
        l.extend(self.groups().iter().map(|s| (s.v as usize, 4 * SIZES[class_of(s.bits.count_ones())] as usize)));
        l
    }
    fn groups(&self) -> &mut [Some64] { let p = self.groups.get(); if p.is_null() { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(p, self.len.get() as usize) } } }
    #[inline(always)]
    pub fn get(&self, i: u32) -> u32 {
        unsafe {
            let t = self.top.get();
            if t.is_null() { return 0; }
            let g = *t.add((i >> 6) as usize);
            if g == 0 { return 0; }
            let t = &*self.groups.get().add(g as usize - 1);
            let bit = 1u64 << (i & 63);
            if t.bits & bit == 0 { 0 } else { *t.v.add((t.bits & (bit - 1)).count_ones() as usize) }
        }
    }
    /// The group of this id, which may be a new one
    fn group(&self, i: u32) -> &mut Some64 {
        if self.top.get().is_null() { self.top.set(Box::leak(vec![0u16; self.n as usize].into_boxed_slice()).as_mut_ptr()); }
        unsafe {
            let g = &mut *self.top.get().add((i >> 6) as usize);
            if *g == 0 {
                let n = self.len.get();
                if n == self.room.get() {
                    let room = n + MORE.max(n / 4).min(self.n as u16 - n);
                    let mut v = vec![Some64 { bits: 0, v: std::ptr::null_mut() }; room as usize].into_boxed_slice();
                    v[..n as usize].copy_from_slice(self.groups());
                    let old = self.groups.replace(Box::leak(v).as_mut_ptr());
                    if n != 0 { drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(old, n as usize))); }
                    self.room.set(room);
                }
                self.len.set(n + 1);
                *g = n + 1;
            }
            &mut *self.groups.get().add(*g as usize - 1)
        }
    }
    pub fn set(&self, i: u32, v: u32) {
        assert!(i >> 6 < self.n);
        let t = self.group(i);
        let bit = 1u64 << (i & 63);
        let (at, n) = ((t.bits & (bit - 1)).count_ones() as usize, t.bits.count_ones());
        unsafe {
            if t.bits & bit == 0 {
                #[allow(static_mut_refs)]
                let l = &mut LISTS;
                let (old, new) = (class_of(n), class_of(n + 1));
                if n == 0 { t.v = l.take(new); } else if new != old { let p = l.take(new); std::ptr::copy_nonoverlapping(t.v, p, n as usize); l.give(t.v, old); t.v = p; }
                std::ptr::copy(t.v.add(at), t.v.add(at + 1), n as usize - at);
                t.bits |= bit;
            }
            *t.v.add(at) = v;
        }
    }
    pub fn for_each(&self, mut f: impl FnMut(&mut u32)) { self.part(0, u32::MAX, &mut f); }
    /// Which group has the value of this id? For `part`
    pub fn place(&self, i: u32) -> Option<u32> { let t = self.top.get(); if t.is_null() { None } else { unsafe { (*t.add((i >> 6) as usize) as u32).checked_sub(1) } } }
    /// The same for the values of n groups, from the one on that came as number i. Returns where the next ones begin, 0 behind the last
    pub fn part(&self, i: u32, n: u32, f: &mut dyn FnMut(&mut u32)) -> u32 {
        let l = self.groups();
        let (a, e) = ((i as usize).min(l.len()), i.saturating_add(n).min(l.len() as u32));
        for t in &l[a..e as usize] { for k in 0..t.bits.count_ones() as usize { unsafe { f(&mut *t.v.add(k)) } } }
        if e as usize == l.len() { 0 } else { e }
    }
    pub fn bytes(&self) -> usize { if self.top.get().is_null() { 0 } else { self.n as usize * 2 + self.room.get() as usize * 16 + self.groups().iter().map(|t| 4 * SIZES[class_of(t.bits.count_ones())] as usize).sum::<usize>() } }
}

/// Where the classes of a group of dex files are: one open addressing table for
/// all of them, 10 bits of hash, 6 of dex number and 16 of class_def per entry.
/// It lives in a file, so opening an app costs neither time nor private memory.
pub struct Index { tab: std::borrow::Cow<'static, [u32]>, pub dexes: Vec<u32> }
impl Index {
    /// `dexes` are ids of at most 63 files, in search order. `done` hears of each file whose names were all read: big apps have
    /// fifty of them, and nobody needs those pages again soon.
    pub fn build(all: &[Box<Dex>], dexes: &[u32], mut done: impl FnMut(&'static [u8])) -> Index {
        assert!(dexes.len() < 64);
        let n = Index::classes(all, dexes);
        let cap = Index::places(n);
        let mut tab = vec![0u32; cap];
        for (k, d) in dexes.iter().enumerate() {
            let d = &all[*d as usize];
            for i in 0..d.n_classes {
                let h = hash_bytes(d.type_desc(rd32(d.data, d.o_classes as usize + i as usize * 32)));
                let mut at = (h as u64 * cap as u64 >> 32) as usize;
                while tab[at] != 0 { at += 1; if at == cap { at = 0; } }
                tab[at] = (h & 0x3ff) << 22 | (k as u32 + 1) << 16 | i;
            }
            done(d.data);
        }
        Index { tab: tab.into(), dexes: dexes.to_vec() }
    }
    fn classes(all: &[Box<Dex>], dexes: &[u32]) -> usize { dexes.iter().map(|d| all[*d as usize].n_classes as usize).sum() }
    fn places(classes: usize) -> usize { (classes * 3 / 2 + 8) | 1 }
    /// What stands behind the table in our own files, written last: without it somebody was stopped in the middle, or the power went.
    pub const END: [u8; 8] = *b"classes1";
    /// The table in a file, if that has as much as these files need; `ours`: and an end
    pub fn sound(d: &'static [u8], all: &[Box<Dex>], dexes: &[u32], ours: bool) -> Option<&'static [u8]> {
        let n = Index::places(Index::classes(all, dexes)) * 4;
        if d.len() != n + if ours { 8 } else { 0 } || ours && d[n..] != Index::END { return None; }
        Some(&d[..n])
    }
    pub fn mapped(d: &'static [u8], dexes: &[u32]) -> Index { crate::mem::all(d); Index { tab: unsafe { std::slice::from_raw_parts(d.as_ptr() as *const u32, d.len() / 4) }.into(), dexes: dexes.to_vec() } }
    pub fn bytes(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.tab.as_ptr() as *const u8, self.tab.len() * 4) } }
    /// A name for the cache file that changes whenever any of the files does, or what stands behind the table: older versions of this program, to which
    /// somebody may go back, take all of a file for the table.
    pub fn key(all: &[Box<Dex>], dexes: &[u32]) -> u64 { dexes.iter().fold(0xcbf2_9ce4_8422_2325 ^ u64::from_le_bytes(Index::END), |h, d| { let x = all[*d as usize].data; (h ^ (rd32(x, 8) as u64) << 32 ^ rd32(x, 12) as u64 ^ x.len() as u64).wrapping_mul(0x100_0000_01b3) }) }
    /// Can there be a class with this hash? If it says no there is none: names are only looked at if it says yes.
    pub fn maybe(&self, h: u32) -> bool {
        let cap = self.tab.len();
        if cap == 0 { return false; }
        let mut at = (h as u64 * cap as u64 >> 32) as usize;
        loop { let e = self.tab[at]; if e == 0 { return false; } if e >> 22 == h & 0x3ff { return true; } at += 1; if at == cap { at = 0; } }
    }
    pub fn find(&self, all: &[Box<Dex>], desc: &[u8], h: u32) -> Option<(u32, u32)> {
        let cap = self.tab.len();
        if cap == 0 { return None; }
        let mut at = (h as u64 * cap as u64 >> 32) as usize;
        loop {
            let e = self.tab[at];
            if e == 0 { return None; }
            if e >> 22 == h & 0x3ff {
                let d = self.dexes[(e >> 16 & 63) as usize - 1];
                let x = &all[d as usize];
                if x.type_desc(x.class_def(e & 0xffff).type_idx) == desc { return Some((d, e & 0xffff)); }
            }
            at += 1;
            if at == cap { at = 0; }
        }
    }
}

pub struct Dex {
    pub data: &'static [u8],
    pub name: String,
    pub id: u32,
    pub loader: u32, // loader id, 0 = boot
    pub n_strings: u32,
    o_strings: u32,
    pub n_types: u32,
    o_types: u32,
    pub n_protos: u32,
    o_protos: u32,
    pub n_fields: u32,
    o_fields: u32,
    pub n_methods: u32,
    o_methods: u32,
    pub n_classes: u32,
    o_classes: u32,
    /// where its classes, methods, instance fields and static fields begin in the row of all numbers (answers.rs)
    pub first: [u32; 4],
    pub r_strings: Cache32, // Ref
    /// index group this file belongs to
    pub set: u32,
    /// a bit for each class, and one for each method: was it used often in earlier starts (near.rs)? Nothing if nobody knows
    pub near: [Box<[u64]>; 2],
    /// what was worked out about its methods and fields before, if it was (facts.rs)
    pub facts: Option<crate::facts::Facts>,
}

#[inline(always)]
pub fn rd16(d: &[u8], o: usize) -> u16 {
    crate::mem::at(d, o, 2);
    unsafe { (d.as_ptr().add(o) as *const u16).read_unaligned() }
}
#[inline(always)]
pub fn rd8(d: &[u8], o: usize) -> u8 { crate::mem::at(d, o, 1); d[o] }
#[inline(always)]
pub fn rd32(d: &[u8], o: usize) -> u32 {
    crate::mem::at(d, o, 4);
    unsafe { (d.as_ptr().add(o) as *const u32).read_unaligned() }
}
#[inline]
pub fn uleb(d: &[u8], o: &mut usize) -> u32 {
    // eight bytes at once, unless they are the last ones of the file: the first one below 128 is the last one of the number
    if *o + 8 <= d.len() {
        crate::mem::at(d, *o, 8);
        let w = unsafe { (d.as_ptr().add(*o) as *const u64).read_unaligned() };
        if w & 0x80 == 0 { *o += 1; return w as u32 & 0x7f; }
        let e = !w & 0x80_8080_8080;
        if e != 0 {
            let w = w & (e ^ (e - 1));
            *o += (e.trailing_zeros() as usize + 1) / 8;
            return (w & 0x7f | w >> 1 & 0x3f80 | w >> 2 & 0x1f_c000 | w >> 3 & 0xfe0_0000 | w >> 4 & 0xf000_0000) as u32;
        }
    }
    crate::mem::at(d, *o, 5);
    let mut r = 0u32;
    let mut s = 0;
    loop {
        let b = d[*o];
        *o += 1;
        r |= ((b & 0x7f) as u32) << s;
        if b < 0x80 { return r; }
        s += 7;
        if s > 28 && b >= 0x80 { return r; }
    }
}
/// Past n such numbers, eight bytes at a time: the last byte of each is the one below 128
pub fn ulebs(d: &[u8], o: &mut usize, mut n: u32) {
    while n >= 8 && *o + 8 <= d.len() {
        crate::mem::at(d, *o, 8);
        n -= (!unsafe { (d.as_ptr().add(*o) as *const u64).read_unaligned() } & 0x8080_8080_8080_8080).count_ones();
        *o += 8;
    }
    // (the eight bytes may end within a number)
    for _ in 0..n { uleb(d, o); }
}
#[inline]
pub fn sleb(d: &[u8], o: &mut usize) -> i32 {
    crate::mem::at(d, *o, 5);
    let mut r = 0i32;
    let mut s = 0;
    loop {
        let b = d[*o];
        *o += 1;
        if s < 32 { r |= ((b & 0x7f) as i32) << s; }
        s += 7;
        if b < 0x80 {
            if s < 32 && (b & 0x40) != 0 { r |= -(1 << s); }
            return r;
        }
    }
}

/// Hash of a name and a descriptor, however they come in pieces: eight letters at a time, every class that is loaded has it for all of its methods
#[derive(Default)]
pub struct Sig { h: u64, w: u64, n: u32 }
impl Sig {
    #[inline]
    pub fn add(&mut self, b: &[u8]) { for &c in b { self.w |= (c as u64) << self.n; self.n += 8; if self.n == 64 { self.mix(); } } }
    #[inline]
    fn mix(&mut self) { self.h = (self.h.rotate_left(23) ^ self.w).wrapping_mul(0x9e37_79b9_7f4a_7c15); (self.w, self.n) = (0, 0); }
    pub fn done(mut self) -> u32 { self.mix(); ((self.h ^ self.h >> 29).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 32) as u32 }
}
pub fn hash_bytes(b: &[u8]) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for &c in b { h = (h ^ c as u32).wrapping_mul(0x0100_0193); }
    h
}

#[derive(Clone, Copy)]
pub struct ClassDef {
    pub type_idx: u32,
    pub access: u32,
    pub super_idx: u32,
    pub interfaces_off: u32,
    pub source_idx: u32,
    pub annotations_off: u32,
    pub data_off: u32,
    pub static_values_off: u32,
}

#[derive(Clone, Copy)]
pub struct CodeItem {
    pub regs: u16,
    pub ins: u16,
    pub outs: u16,
    pub tries: u16,
    pub debug_off: u32,
    pub insns_size: u32,
    pub insns_off: u32,
}

/// Which strings and which code somebody has looked at, for tools/arrange.py (TINYDROID_USED=1, and the script command `used <file>`)
#[cfg(feature = "trace")]
pub mod used {
    use std::sync::{atomic::*, Mutex};
    pub static ON: AtomicBool = AtomicBool::new(false);
    static AT: Mutex<std::collections::BTreeSet<(u32, bool, u32)>> = Mutex::new(std::collections::BTreeSet::new());
    #[cold]
    pub fn note(dex: u32, at: usize, code: bool) { AT.lock().unwrap().insert((dex, code, at as u32)); }
    /// The number of the DEX file, whether it is code, and the place of each of them
    pub fn all() -> Vec<(u32, bool, u32)> { ON.store(false, Ordering::Relaxed); AT.lock().unwrap().iter().copied().collect() }
}
impl Dex {
    pub fn is_dex(d: &[u8]) -> bool {
        crate::mem::at(d, 0, 0x70.min(d.len()));
        d.len() > 0x70 && &d[0..4] == b"dex\n"
    }
    /// Is all of it there? Apps try to load what a server or their own decryption has given them, and that is not always a dex.
    pub fn whole(d: &[u8]) -> bool {
        Dex::is_dex(d) && rd32(d, 0x20) as usize <= d.len() && [(0x38, 4), (0x40, 4), (0x48, 12), (0x50, 8), (0x58, 8), (0x60, 32)].iter().all(|(o, n)| { let k = rd32(d, *o) as usize; k == 0 || rd32(d, o + 4) as usize + k * n <= d.len() })
    }
    /// Is what stands at its very end there, too? What was written last tells whether everything was.
    pub fn ended(d: &[u8]) -> bool { let m = rd32(d, 0x34) as usize; Dex::whole(d) && m <= d.len() - 4 && (1..1000).contains(&rd32(d, m)) }
    pub fn open(data: &'static [u8], name: String, id: u32, loader: u32) -> Dex {
        let g = |o: usize| rd32(data, o);
        Dex {
            data, name, id, loader,
            n_strings: g(0x38), o_strings: g(0x3c),
            n_types: g(0x40), o_types: g(0x44),
            n_protos: g(0x48), o_protos: g(0x4c),
            n_fields: g(0x50), o_fields: g(0x54),
            n_methods: g(0x58), o_methods: g(0x5c),
            n_classes: g(0x60), o_classes: g(0x64),
            first: [0; 4],
            r_strings: Cache32::new(g(0x38)),
            set: u32::MAX, near: Default::default(), facts: None,
        }
    }
    /// Class (0) or method (1) number i
    pub fn near(&self, kind: usize, i: u32) -> bool { self.near[kind].get(i as usize >> 6).map_or(false, |w| w >> (i & 63) & 1 != 0) }
    #[inline]
    pub fn cstr(&self, mut o: usize) -> (&'static [u8], u32) {
        #[cfg(feature = "trace")]
        if used::ON.load(std::sync::atomic::Ordering::Relaxed) { used::note(self.id, o, false); }
        let len = uleb(self.data, &mut o);
        // MUTF-8, nul terminated
        crate::mem::at(self.data, o, len as usize * 3 + 1);
        let s = &self.data[o..];
        let mut e = len as usize; // at least one byte per utf16 unit
        while s[e] != 0 { e += 1; }
        (&s[..e], len)
    }
    /// (mutf8 bytes, utf16 length)
    #[inline]
    pub fn string(&self, i: u32) -> (&'static [u8], u32) {
        self.cstr(rd32(self.data, self.o_strings as usize + i as usize * 4) as usize)
    }
    #[inline]
    pub fn str(&self, i: u32) -> &'static [u8] { self.string(i).0 }
    #[inline]
    pub fn type_desc(&self, t: u32) -> &'static [u8] {
        self.str(rd32(self.data, self.o_types as usize + t as usize * 4))
    }
    /// (class type idx, type idx, name idx)
    #[inline]
    pub fn field_id(&self, i: u32) -> (u32, u32, u32) {
        let o = self.o_fields as usize + i as usize * 8;
        (rd16(self.data, o) as u32, rd16(self.data, o + 2) as u32, rd32(self.data, o + 4))
    }
    /// (class type idx, proto idx, name idx)
    #[inline]
    pub fn method_id(&self, i: u32) -> (u32, u32, u32) {
        let o = self.o_methods as usize + i as usize * 8;
        (rd16(self.data, o) as u32, rd16(self.data, o + 2) as u32, rd32(self.data, o + 4))
    }
    /// (shorty idx, return type idx, params offset)
    #[inline]
    pub fn proto(&self, i: u32) -> (u32, u32, u32) {
        let o = self.o_protos as usize + i as usize * 12;
        (rd32(self.data, o), rd32(self.data, o + 4), rd32(self.data, o + 8))
    }
    pub fn params(&self, off: u32) -> impl Iterator<Item = u32> + '_ {
        let n = if off == 0 { 0 } else { rd32(self.data, off as usize) };
        (0..n).map(move |i| rd16(self.data, off as usize + 4 + i as usize * 2) as u32)
    }
    pub fn shorty(&self, proto: u32) -> &'static [u8] { self.str(self.proto(proto).0) }
    pub fn proto_desc(&self, proto: u32) -> Vec<u8> {
        let (_, r, p) = self.proto(proto);
        let mut v = vec![b'('];
        for t in self.params(p) { v.extend_from_slice(self.type_desc(t)); }
        v.push(b')');
        v.extend_from_slice(self.type_desc(r));
        v
    }
    /// hash of name + full descriptor, stable across dex files
    pub fn sig_hash(&self, name: u32, proto: u32) -> u32 {
        let mut h = Sig::default();
        h.add(self.str(name));
        let (_, r, p) = self.proto(proto);
        h.add(b"(");
        for t in self.params(p) { h.add(self.type_desc(t)); }
        h.add(b")");
        h.add(self.type_desc(r));
        h.done()
    }
    pub fn class_def(&self, i: u32) -> ClassDef {
        let o = self.o_classes as usize + i as usize * 32;
        let g = |k: usize| rd32(self.data, o + k * 4);
        ClassDef {
            type_idx: g(0), access: g(1), super_idx: g(2), interfaces_off: g(3),
            source_idx: g(4), annotations_off: g(5), data_off: g(6), static_values_off: g(7),
        }
    }
    /// Bring in a whole code item: header, instructions, try blocks.
    pub fn need_code(&self, off: u32) { let c = self.code(off); crate::mem::at(self.data, off as usize, 16 + c.insns_size as usize * 2 + 2 + c.tries as usize * 8); }
    pub fn code(&self, off: u32) -> CodeItem {
        #[cfg(feature = "trace")]
        if used::ON.load(std::sync::atomic::Ordering::Relaxed) { used::note(self.id, off as usize, true); }
        let o = off as usize;
        let d = self.data;
        CodeItem {
            regs: rd16(d, o), ins: rd16(d, o + 2), outs: rd16(d, o + 4), tries: rd16(d, o + 6),
            debug_off: rd32(d, o + 8), insns_size: rd32(d, o + 12), insns_off: off + 16,
        }
    }
    /// Find the handler for `pc`. `is_match(type_idx)` decides on typed handlers.
    pub fn find_handler(&self, code_off: u32, pc: u32, mut is_match: impl FnMut(u32) -> bool) -> Option<u32> {
        let c = self.code(code_off);
        if c.tries == 0 { return None; }
        let mut t = c.insns_off as usize + c.insns_size as usize * 2;
        if c.insns_size & 1 != 0 { t += 2; }
        let hb = t + c.tries as usize * 8;
        for i in 0..c.tries as usize {
            let start = rd32(self.data, t + i * 8);
            let cnt = rd16(self.data, t + i * 8 + 4) as u32;
            if pc >= start && pc < start + cnt {
                let mut o = hb + rd16(self.data, t + i * 8 + 6) as usize;
                let n = sleb(self.data, &mut o);
                for _ in 0..n.abs() {
                    let ty = uleb(self.data, &mut o);
                    let addr = uleb(self.data, &mut o);
                    if is_match(ty) { return Some(addr); }
                }
                if n <= 0 { return Some(uleb(self.data, &mut o)); }
                return None;
            }
        }
        None
    }
    /// Every handler address that covers `pc` (for the GC's register maps).
    pub fn handlers_for(&self, code_off: u32, pc: u32, out: &mut Vec<u32>) {
        out.clear();
        let c = self.code(code_off);
        if c.tries == 0 { return; }
        let mut t = c.insns_off as usize + c.insns_size as usize * 2;
        if c.insns_size & 1 != 0 { t += 2; }
        let hb = t + c.tries as usize * 8;
        for i in 0..c.tries as usize {
            let start = rd32(self.data, t + i * 8);
            let cnt = rd16(self.data, t + i * 8 + 4) as u32;
            if pc >= start && pc < start + cnt {
                let mut o = hb + rd16(self.data, t + i * 8 + 6) as usize;
                let n = sleb(self.data, &mut o);
                for _ in 0..n.abs() {
                    uleb(self.data, &mut o);
                    out.push(uleb(self.data, &mut o));
                }
                if n <= 0 { out.push(uleb(self.data, &mut o)); }
            }
        }
    }
    pub fn line_for(&self, code_off: u32, pc: u32) -> i32 {
        let c = self.code(code_off);
        if c.debug_off == 0 || c.debug_off as usize >= self.data.len() { return -1; }
        let mut o = c.debug_off as usize;
        let d = self.data;
        let mut line = uleb(d, &mut o) as i32;
        let np = uleb(d, &mut o);
        for _ in 0..np { uleb(d, &mut o); }
        let mut addr = 0u32;
        let mut best = -1;
        loop {
            let op = rd8(d, o);
            o += 1;
            match op {
                0 => return best,
                1 => addr += uleb(d, &mut o),
                2 => line += sleb(d, &mut o),
                3 => { uleb(d, &mut o); uleb(d, &mut o); uleb(d, &mut o); }
                4 => { uleb(d, &mut o); uleb(d, &mut o); uleb(d, &mut o); uleb(d, &mut o); }
                5 | 6 => { uleb(d, &mut o); }
                7 | 8 => {}
                9 => { uleb(d, &mut o); }
                _ => {
                    let a = op as u32 - 10;
                    addr += a / 15;
                    line += (a % 15) as i32 - 4;
                    if addr > pc { return if best < 0 { line } else { best }; }
                    best = line;
                }
            }
        }
    }
}

/// Iterates the encoded fields and methods of a class_data_item.
pub struct ClassData {
    pub sf: u32,
    pub inf: u32,
    pub dm: u32,
    pub vm: u32,
    pub off: usize,
}
impl ClassData {
    pub fn new(d: &Dex, off: u32) -> ClassData {
        if off == 0 { return ClassData { sf: 0, inf: 0, dm: 0, vm: 0, off: 0 }; }
        let mut o = off as usize;
        let sf = uleb(d.data, &mut o);
        let inf = uleb(d.data, &mut o);
        let dm = uleb(d.data, &mut o);
        let vm = uleb(d.data, &mut o);
        ClassData { sf, inf, dm, vm, off: o }
    }
}

/// An encoded_value from annotations or static initialisers.
#[derive(Clone, Debug)]
pub enum Val {
    Byte(i8), Short(i16), Char(u16), Int(i32), Long(i64), Float(f32), Double(f64),
    MethodType(u32), MethodHandle(u32), Str(u32), Type(u32), Field(u32), Method(u32), Enum(u32),
    Array(Vec<Val>), Annotation(Annot), Null, Bool(bool),
}
#[derive(Clone, Debug)]
pub struct Annot {
    pub type_idx: u32,
    pub elems: Vec<(u32, Val)>,
}
pub fn enc_annotation(d: &[u8], o: &mut usize) -> Annot {
    let type_idx = uleb(d, o);
    let n = uleb(d, o);
    let mut elems = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let name = uleb(d, o);
        elems.push((name, enc_value(d, o)));
    }
    Annot { type_idx, elems }
}
pub fn enc_value(d: &[u8], o: &mut usize) -> Val {
    crate::mem::at(d, *o, 9);
    let h = d[*o];
    *o += 1;
    let arg = (h >> 5) as usize;
    let ty = h & 0x1f;
    let mut u = |n: usize| -> u64 {
        let mut r = 0u64;
        for i in 0..n { r |= (d[*o + i] as u64) << (8 * i); }
        *o += n;
        r
    };
    let sx = |v: u64, n: usize| -> i64 { ((v << (64 - 8 * n)) as i64) >> (64 - 8 * n) };
    match ty {
        0x00 => Val::Byte(u(1) as i8),
        0x02 => { let n = arg + 1; Val::Short(sx(u(n), n) as i16) }
        0x03 => Val::Char(u(arg + 1) as u16),
        0x04 => { let n = arg + 1; Val::Int(sx(u(n), n) as i32) }
        0x06 => { let n = arg + 1; Val::Long(sx(u(n), n)) }
        0x10 => { let n = arg + 1; Val::Float(f32::from_bits((u(n) << (32 - 8 * n)) as u32)) }
        0x11 => { let n = arg + 1; Val::Double(f64::from_bits(u(n) << (64 - 8 * n))) }
        0x15 => Val::MethodType(u(arg + 1) as u32),
        0x16 => Val::MethodHandle(u(arg + 1) as u32),
        0x17 => Val::Str(u(arg + 1) as u32),
        0x18 => Val::Type(u(arg + 1) as u32),
        0x19 => Val::Field(u(arg + 1) as u32),
        0x1a => Val::Method(u(arg + 1) as u32),
        0x1b => Val::Enum(u(arg + 1) as u32),
        0x1c => {
            let n = uleb(d, o);
            Val::Array((0..n).map(|_| enc_value(d, o)).collect())
        }
        0x1d => Val::Annotation(enc_annotation(d, o)),
        0x1e => Val::Null,
        0x1f => Val::Bool(arg != 0),
        _ => Val::Null,
    }
}

/// Decode MUTF-8 into UTF-16 units.
pub fn mutf8_to_utf16(b: &[u8], out: &mut Vec<u16>) {
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c < 0x80 { out.push(c as u16); i += 1; }
        else if c & 0xe0 == 0xc0 && i + 1 < b.len() {
            out.push(((c as u16 & 0x1f) << 6) | (b[i + 1] as u16 & 0x3f));
            i += 2;
        } else if c & 0xf0 == 0xe0 && i + 2 < b.len() {
            out.push(((c as u16 & 0x0f) << 12) | ((b[i + 1] as u16 & 0x3f) << 6) | (b[i + 2] as u16 & 0x3f));
            i += 3;
        } else if c & 0xf8 == 0xf0 && i + 3 < b.len() {
            let cp = ((c as u32 & 7) << 18) | ((b[i + 1] as u32 & 0x3f) << 12) | ((b[i + 2] as u32 & 0x3f) << 6) | (b[i + 3] as u32 & 0x3f);
            let v = cp - 0x10000;
            out.push(0xd800 | (v >> 10) as u16);
            out.push(0xdc00 | (v & 0x3ff) as u16);
            i += 4;
        } else { out.push(0xfffd); i += 1; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_was_kept_comes_back() {
        let (c, mut m) = (Cache32::new(70001), std::collections::BTreeMap::new());
        let mut x = 1u32;
        for k in 0..30000u32 {
            x = x.wrapping_mul(0x9e37_79b1).rotate_left(7) ^ k;
            let i = if k % 3 == 0 { x % 70001 } else { x % 900 };
            assert_eq!(c.get(i), m.get(&i).copied().unwrap_or(0));
            c.set(i, k + 1); m.insert(i, k + 1);
        }
        for i in 0..70001 { assert_eq!(c.get(i), m.get(&i).copied().unwrap_or(0)); }
        // each one once, in parts and by its place
        let want = { let mut v: Vec<u32> = m.values().copied().collect(); v.sort(); v };
        let (mut at, mut v) = (0, vec![]);
        loop { at = c.part(at, 7, &mut |r| v.push(*r)); if at == 0 { break; } }
        v.sort();
        assert_eq!(v, want);
        for i in [0, 330, 899, 64001, 70000] { let (i, mut v) = (i / 64, vec![]); c.part(c.place(i * 64).unwrap(), 1, &mut |r| v.push(*r)); assert_eq!(v, m.range(i * 64..i * 64 + 64).map(|x| *x.1).collect::<Vec<_>>()); }
        assert_eq!((Cache32::new(500).get(499), Cache32::new(500).place(3)), (0, None));
    }
    #[test]
    fn numbers_of_any_length() {
        let l = [0u32, 1, 127, 128, 300, 16383, 16384, 0x10001, 0x1f_ffff, 0x20_0000, 0xfff_ffff, 0x1000_0000, u32::MAX, 5, 200];
        let mut b = vec![];
        for x in l { let mut x = x; while x >= 128 { b.push(x as u8 | 128); x >>= 7; } b.push(x as u8); }
        // one after the other, up to the last byte of the file, and past some of them
        for n in 0..=l.len() {
            let mut o = 0;
            ulebs(&b, &mut o, n as u32);
            for x in &l[n..] { assert_eq!(uleb(&b, &mut o), *x); }
            assert_eq!(o, b.len());
        }
    }
}
