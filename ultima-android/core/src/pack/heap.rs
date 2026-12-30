//! Packs pages of the Java heap, when there are many of them. Two things make them smaller than the general way does:
//!
//! - A dictionary: 32 KB of what comes on many pages of this heap (`gather`), made once and never changed after that. A page is too small to learn from
//!   itself what a node of a map or the name of a class looks like, and what lies in the dictionary is there for each page without another one being unpacked.
//! - References to places nearby are written as how far that is (`turn`): then nodes of a list look the same.
//!
//! What is not a copy goes through a fixed code as well, chosen by the place in the word and the byte before. All codes are made by tools/dev/kemas-java.rs from
//! the heaps of real apps. The rest is like in mod.rs: literals, a distance, a length, with codes that depend on what was before. Distances
//! that are longer than what is there of the page lead into the dictionary, whose end is where the page begins.
//!
//! Layout: where the literals begin (u16, and HEAP), bits, bits of the literals.
use super::{bytes, r32, r64, same, span, sym, Bits, PAGE, SLACK, TOP};
pub use super::heap_codes::CODES;
/// Bytes of the dictionary
pub const DICT: usize = 32 << 10;
pub const SYMS: usize = 44;
/// Bits of the longest code of a literal
pub const LT: usize = 10;
pub const NB: usize = 16;
/// In the first word of a page: it was packed here. (`pack` and `press` never get that far, and a photo has the bit above it)
const HEAP: u16 = 1 << 14;
pub(super) const H4: u32 = 13;
pub(super) const H3: u32 = 11;
#[derive(Clone)]
pub struct Codes { pub ml: [u8; 16], pub mo: [u8; 160], pub mm: [u8; 80], pub ll: [[u8; SYMS]; 4], pub lo: [[u8; SYMS]; 4], pub lm: [[u8; SYMS]; 6], pub mb: [[u8; 256]; 4], pub lb: [[u8; 256]; NB] }
pub struct Tables { pub l: [[u32; 512]; 4], pub o: [[u32; 512]; 4], pub m: [[u32; 512]; 6], pub b: [[u16; 1 << LT]; NB], pub wl: [[u32; SYMS]; 4], pub wo: [[u32; SYMS]; 4], pub wm: [[u32; SYMS]; 6], pub wb: [[u32; 256]; NB] }
/// Distances: multiples of eight, of four, all others
#[inline(always)]
pub const fn far(d: usize) -> (usize, u32, u32, usize) {
    let (b, v, c) = if d & 7 == 0 { (2, d / 8, 2) } else if d & 3 == 0 { (15, d / 8 + 1, 3) } else { (28, d, 4) };
    let k = v.ilog2();
    (b + k as usize, k, v as u32 - (1 << k), c)
}
fn codes<const N: usize>(l: &[u8; N], top: usize) -> [u32; N] {
    let mut o = [0; N];
    let mut c = 0u32;
    for n in 1..=top { for s in 0..N { if l[s] as usize == n { o[s] = (c.reverse_bits() >> (32 - n)) | (n as u32) << 16; c += 1; } } c <<= 1; }
    o
}
fn table(l: &[u8; SYMS], dist: bool, lit: bool, ml: &[u8; 16]) -> [u32; 512] {
    let mut o = [0; 512];
    let c = codes(l, TOP);
    for s in 0..SYMS {
        let n = c[s] >> 16;
        if n == 0 { continue; }
        let e = if !dist { let (x, b) = span(s); n | x << 4 | (if !lit { ml[s.min(15)] as u32 } else { s.min(3) as u32 }) << 8 | b << 16 }
            else if s < 2 { n | (s as u32) << 8 }
            else { let (k, c) = if s < 15 { (s - 2, 2) } else if s < 28 { (s - 15, 3) } else { (s - 28, 4) }; n | (k as u32) << 4 | c << 8 | (if c == 4 { 0 } else { 3 << 11 }) | (if c == 3 { 4 << 13 } else { 0 }) | 1 << (16 + k) };
        let mut i = (c[s] & 0xffff) as usize;
        while i < 512 { o[i] = e; i += 1 << n; }
    }
    o
}
impl Codes {
    /// Into `t`, which is all zero
    pub fn tables(&self, t: &mut Tables) {
        for i in 0..4 { t.l[i] = table(&self.ll[i], false, true, &self.ml); t.o[i] = table(&self.lo[i], true, false, &self.ml); t.wl[i] = codes(&self.ll[i], TOP); t.wo[i] = codes(&self.lo[i], TOP); }
        for i in 0..6 { t.m[i] = table(&self.lm[i], false, false, &self.ml); t.wm[i] = codes(&self.lm[i], TOP); }
        for i in 0..NB { t.wb[i] = codes(&self.lb[i], LT); for v in 0..256 { let n = t.wb[i][v] >> 16; if n == 0 { continue; } let e = v as u16 | (n as u16) << 8 | (self.mb[(i / 4 + 1) & 3][v] as u16) << 12; let mut k = (t.wb[i][v] & 0xffff) as usize; while k < 1 << LT { t.b[i][k] = e; k += 1 << n; } } }
    }
}
#[derive(Clone, Copy)]
pub struct Codec<'a> { pub m: &'a Codes, pub t: &'a Tables }
/// Where which words are in the dictionary
pub struct Index { t4: [u16; 1 << H4], t3: [u16; 1 << H3] }
/// The dictionary, everything that is needed to use it, and right behind it room for the page that is unpacked
#[repr(C)]
pub struct Own { t: Tables, x: Index, d: [u8; DICT], /* whoever packs another page meanwhile does not look at it */ room: std::cell::UnsafeCell<[u8; PAGE + SLACK]> }
impl Own {
    #[inline(always)]
    pub(super) fn dict(&self) -> *const u8 { self.d.as_ptr() }
    /// Where which four bytes are in it, and which three
    #[inline(always)]
    pub(super) fn places(&self) -> (*const u16, *const u16) { (self.x.t4.as_ptr(), self.x.t3.as_ptr()) }
}
#[inline(always)]
fn d4(v: u32) -> usize { (v.wrapping_mul(2654435761) >> (32 - H4)) as usize }
#[inline(always)]
fn d3(v: u32) -> usize { ((v << 8).wrapping_mul(2654435761) >> (32 - H3)) as usize }
/// A reference to a place less than NEAR bytes away becomes that distance, counted from FAR, where no heap gets to; and the other way round, so
/// that the same undoes it. `base`: where the page is in the heap
///
/// # Safety
/// Both point to a page; they may be the same.
pub unsafe fn turn(from: *const u8, to: *mut u8, base: u32) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") { return turn_fast(from, to, base); }
    turn_any(from, to, base)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn turn_fast(from: *const u8, to: *mut u8, base: u32) { turn_any(from, to, base) }
#[inline(always)]
unsafe fn turn_any(from: *const u8, to: *mut u8, base: u32) {
    const FAR: u32 = 0x8000_0000;
    const NEAR: u32 = 1024;
    // eight words at a time, so that the compiler sees that they do not depend on each other
    for i in (0..PAGE).step_by(32) {
        let mut l = (from.add(i) as *const [u32; 8]).read_unaligned();
        for (j, x) in l.iter_mut().enumerate() {
            let (w, a) = (*x, base.wrapping_add((i + j * 4) as u32));
            let (near, back) = (w.wrapping_sub(a).wrapping_add(NEAR) < 2 * NEAR, w.wrapping_sub(FAR).wrapping_add(NEAR) < 2 * NEAR);
            let d = if near { FAR.wrapping_sub(a) } else if back { a.wrapping_sub(FAR) } else { 0 };
            *x = w.wrapping_add(if w & 3 == 0 { d } else { 0 });
        }
        (to.add(i) as *mut [u32; 8]).write_unaligned(l);
    }
}
/// Writes sequences, like the one in mod.rs
struct Out<'a> { c: Codec<'a>, b: Bits, o: *mut u8, lb: Bits, l0: *mut u8, s: *const u8, pm: usize, po: usize, r: [usize; 2] }
impl<'a> Out<'a> {
    unsafe fn new(c: Codec<'a>, s: *const u8, o: *mut u8, l0: *mut u8) -> Out<'a> { Out { c, b: Bits { p: o.add(2), acc: 0, n: 0 }, o, lb: Bits { p: l0, acc: 0, n: 0 }, l0, s, pm: 0, po: 0, r: [8, 4] } }
    #[inline(always)]
    unsafe fn seq(&mut self, from: usize, i: usize, len: usize, dist: usize, tap: &mut impl FnMut(usize, usize, usize)) {
        let (m, t) = (self.c.m, self.c.t);
        let l = i - from;
        let q = sym(l);
        tap(0, self.pm, q);
        let e = t.wl[(m.ml[self.pm] & 3) as usize][q];
        let (mut v, mut n) = ((e & 0xffff) as u64, e >> 16);
        if q >= 16 { let (k, b) = span(q); v |= ((l as u32 - b) as u64) << n; n += k; }
        let mut before = if from == 0 { 0 } else { *self.s.add(from - 1) as usize };
        for k in from..i {
            let x = *self.s.add(k) as usize;
            tap(3, (k & 3) << 8 | before, x);
            let e = t.wb[(m.mb[k & 3][before] & 15) as usize][x];
            self.lb.put((e & 0xffff) as u64, e >> 16);
            before = x;
        }
        if len == 0 { self.b.put(v, n); return; }
        let x = i & 7 | q.min(3) << 3 | self.po << 5;
        let (s, k, y, c) = if dist == self.r[0] { (0, 0, 0, 0) } else if dist == self.r[1] { (1, 0, 0, 1) } else { far(dist) };
        tap(1, x, s);
        if c != 0 { self.r = [dist, self.r[0]]; }
        let e = t.wo[(m.mo[x] & 3) as usize][s];
        v |= ((e & 0xffff) as u64 | (y as u64) << (e >> 16)) << n;
        n += (e >> 16) + k;
        self.b.put(v, n);
        let x = (i & 7 | c << 3) + ((l > 0) as usize) * 40;
        let q = sym(len - 2);
        tap(2, x, q);
        let e = t.wm[m.mm[x] as usize][q];
        let (mut v, mut n) = ((e & 0xffff) as u64, e >> 16);
        if q >= 16 { let (k, b) = span(q); v |= ((len as u32 - 2 - b) as u64) << n; n += k; }
        self.b.put(v, n);
        (self.pm, self.po) = (q.min(15), c);
    }
    unsafe fn size(&self) -> usize { self.b.p as usize - self.o as usize + (self.lb.p as usize - self.l0 as usize) }
    unsafe fn end(mut self, most: usize) -> Option<usize> {
        self.b.put(0, 8);
        self.lb.put(0, 8);
        let (n, k) = (self.b.p as usize - self.o as usize, self.lb.p as usize - self.l0 as usize);
        if n + k > most { return None; }
        (self.o as *mut u16).write_unaligned(n as u16 | HEAP);
        std::ptr::copy_nonoverlapping(self.l0, self.o.add(n), k);
        Some(n + k)
    }
}
/// The most that the bits of a page and those of its literals take
const LITS: usize = PAGE * LT / 8 + SLACK;
#[derive(Clone, Copy)]
struct Node { cost: u32, r: [u16; 2], from: u16, len: u16, dist: u16, lit: u16, pm: u8, po: u8 }
/// Memory that `best` works with: the dictionary and behind it the page, and where which words are in there
pub struct Work { node: [Node; PAGE + 1], head: [u16; 1 << H4], h3: [u16; 1 << H3], first: ([u16; 1 << H4], [u16; 1 << H3]), prev: [u16; DICT + PAGE], lit: [u8; LITS], seq: [[u16; 3]; PAGE / 2 + 2], s: [u8; DICT + PAGE + SLACK] }
/// Has to come once before `best`
pub fn ready(own: &Own, k: &mut Work) {
    k.s[..DICT].copy_from_slice(&own.d);
    (k.first.0, k.first.1) = ([u16::MAX; 1 << H4], [u16::MAX; 1 << H3]);
    for i in 0..DICT - 3 { let v = u32::from_le_bytes(own.d[i..i + 4].try_into().unwrap()); k.prev[i] = k.first.0[d4(v)]; k.first.0[d4(v)] = i as u16; k.first.1[d3(v)] = i as u16; }
}
/// As small as this format allows.
///
/// # Safety
/// `p` is a page after `turn`, with 16 bytes behind it; `o` has room for two.
pub unsafe fn best_with(c: Codec, p: *const u8, o: *mut u8, most: usize, k: &mut Work, depth: usize, tap: &mut impl FnMut(usize, usize, usize)) -> Option<usize> {
    let (m, w) = (c.m, c.t);
    std::ptr::copy_nonoverlapping(p, k.s.as_mut_ptr().add(DICT), PAGE);
    (k.head, k.h3) = k.first;
    let s = k.s.as_ptr();
    let cl = |x: usize, q: usize| -> u32 { (w.wl[m.ml[x] as usize][q] >> 16) + span(q).0 };
    for x in k.node.iter_mut() { x.cost = u32::MAX; }
    k.node[0] = Node { cost: 0, r: [8, 4], from: 0, len: 0, dist: 0, lit: 0, pm: 0, po: 0 };
    const END: usize = DICT + PAGE;
    let mut skip = 0;
    for i in DICT..END {
        let z = i - DICT;
        let a = k.node[z];
        let lx = a.pm as usize;
        if i + 4 <= END {
            let v = r32(s, i);
            let (x, y) = (d4(v), d3(v));
            k.prev[i] = k.head[x];
            k.head[x] = i as u16;
            let near = k.h3[y] as usize;
            k.h3[y] = i as u16;
            if a.cost == u32::MAX || i < skip { continue; }
            let q = sym(a.lit as usize);
            let base = a.cost + cl(lx, q);
            let ot = &w.wo[m.mo[i & 7 | q.min(3) << 3 | (a.po as usize) << 5] as usize];
            let node = &mut k.node;
            let mut go = |d: usize, len: usize, least: usize| {
                let (sy, x, _, c) = if d == a.r[0] as usize { (0, 0, 0, 0) } else if d == a.r[1] as usize { (1, 0, 0, 1) } else { far(d) };
                let base = base + (ot[sy] >> 16) + x;
                let mt = &w.wm[m.mm[(i & 7 | c << 3) + ((a.lit > 0) as usize) * 40] as usize];
                let r = if c == 0 { a.r } else { [d as u16, a.r[0]] };
                let mut l = len;
                while l >= least {
                    let y = sym(l - 2);
                    let cost = base + (mt[y] >> 16) + span(y).0;
                    let t = &mut node[z + l];
                    if cost < t.cost { *t = Node { cost, r, from: z as u16, len: l as u16, dist: d as u16, lit: 0, pm: y.min(15) as u8, po: c as u8 }; }
                    if l > 40 { l -= 1 + (l - 40) / 4; } else { l -= 1; }
                }
            };
            let mut best = 0;
            for r in a.r { let l = same(s, i - r as usize, i, END); if l >= 2 { go(r as usize, l, 2); best = best.max(l); } }
            let mut far = 2;
            if near != 0xffff { let l = same(s, near, i, END); if l > far { go(i - near, l, 3); far = l; } }
            let (mut near, mut t) = (k.prev[i] as usize, 0);
            while near != 0xffff && t < depth {
                if far < 4 || i + far < END && *s.add(near + far) == *s.add(i + far) { let l = same(s, near, i, END); if l > far { go(i - near, l, 3); far = l; } }
                near = k.prev[near] as usize;
                t += 1;
            }
            best = best.max(far);
            if best > 128 { skip = i + best; continue; }
        } else if a.cost == u32::MAX { continue; }
        let before = if z == 0 { 0 } else { *s.add(i - 1) as usize };
        let cost = a.cost + (w.wb[m.mb[i & 3][before] as usize][*s.add(i) as usize] >> 16);
        let t = k.node[z + 1];
        if t.cost == u32::MAX || cost + cl(lx, sym(a.lit as usize + 1)) < t.cost + cl(t.pm as usize, 0) { k.node[z + 1] = Node { cost, lit: a.lit + 1, ..a }; }
    }
    // back from the end
    let (mut n, mut i, mut e) = (0, PAGE, k.node[PAGE]);
    if e.lit > 0 { k.seq[0] = [PAGE as u16, 0, 0]; n = 1; i -= e.lit as usize; }
    while i > 0 { let p = k.node[e.from as usize]; k.seq[n] = [e.from, e.len, e.dist]; n += 1; i = (e.from - p.lit) as usize; e = p; }
    let mut out = Out::new(c, s.add(DICT), o, k.lit.as_mut_ptr());
    let mut at = 0;
    for j in (0..n).rev() { let [f, l, d] = k.seq[j]; out.seq(at, f as usize, l as usize, d as usize, tap); at = (f + l) as usize; }
    out.end(most)
}
/// The page, still turned, is in `room` then.
///
/// # Safety
/// `s` comes from one of the two above, with the same codes and the same dictionary.
#[inline(always)]
pub unsafe fn unpack_with(c: Codec, own: *mut Own, s: *const u8) {
    const MASK: usize = (1 << TOP) - 1;
    let (t, m) = (c.t, c.m);
    // the dictionary is right before it
    let o = (own as *mut u8).add(std::mem::offset_of!(Own, room));
    let mut lp = s.add(((s as *const u16).read_unaligned() & !HEAP) as usize);
    let (mut ln, mut pos, mut i, mut pl, mut po, mut r0, mut r1) = (0u32, 16usize, 0usize, m.ml[0] as usize, 0usize, 8usize, 4usize);
    while i < PAGE {
        let mut w = r64(s, pos >> 3) >> (pos & 7);
        let e = *t.l.get_unchecked(pl).get_unchecked(w as usize & MASK);
        w >>= e & 15;
        let mut used = e & 15;
        let mut l = (e >> 16) as usize;
        if e & 0xf0 != 0 { let x = e >> 4 & 15; l += w as usize & ((1 << x) - 1); w >>= x; used += x; }
        if l > 0 {
            // each says which code the next one has
            let mut b = *m.mb.get_unchecked(i & 3).get_unchecked(if i == 0 { 0 } else { *o.add(i - 1) as usize }) as usize;
            let f = i + l;
            while i < f {
                let mut v = r64(lp, 0) >> ln;
                // five are not more than 50 bits
                let g = (i + 5).min(f);
                while i < g { let e = *t.b.get_unchecked(b).get_unchecked(v as usize & ((1 << LT) - 1)); *o.add(i) = e as u8; let k = (e >> 8 & 15) as u32; v >>= k; ln += k; b = (e >> 12) as usize; i += 1; }
                lp = lp.add(ln as usize >> 3);
                ln &= 7;
            }
            if i >= PAGE { break; }
        }
        let f = *t.o.get_unchecked(*m.mo.get_unchecked(i & 7 | (e >> 8 & 3) as usize * 8 | po << 5) as usize).get_unchecked(w as usize & MASK);
        w >>= f & 15;
        let x = f >> 4 & 15;
        po = (f >> 8 & 7) as usize;
        let v = (((f >> 16) as usize + (w as usize & ((1 << x) - 1))) << (f >> 11 & 3)).wrapping_sub((f >> 13 & 7) as usize);
        w >>= x;
        used += (f & 15) + x;
        // there were 57 at least, and the length takes a code and up to 12
        if used > 57 - 12 - TOP as u32 { pos += used as usize; used = 0; w = r64(s, pos >> 3) >> (pos & 7); }
        let e = *t.m.get_unchecked(*m.mm.get_unchecked((i & 7 | po << 3) + ((l > 0) as usize) * 40) as usize).get_unchecked(w as usize & MASK);
        let mut len = 2 + (e >> 16) as usize;
        used += e & 15;
        if e & 0xf0 != 0 { let x = e >> 4 & 15; len += (w >> (e & 15)) as usize & ((1 << x) - 1); used += x; }
        pos += used as usize;
        pl = (e >> 8 & 3) as usize;
        let old = r0;
        let r = if po == 1 { r1 } else { v };
        r0 = if po == 0 { old } else { r };
        r1 = if po == 0 { r1 } else { old };
        let (d, f) = (o.add(i), o.add(i).sub(r0));
        if r0 >= 8 {
            let mut k = 0;
            loop { (d.add(k) as *mut u64).write_unaligned(r64(f, k)); (d.add(k + 8) as *mut u64).write_unaligned(r64(f, k + 8)); k += 16; if k >= len { break; } }
        } else { let mut k = 0; while k < len { *d.add(k) = *f.add(k); k += 1; } }
        i += len;
    }
}

/// For tools
///
/// # Safety
/// `own` points to one.
pub unsafe fn tables(own: *const Own) -> *const Tables { &raw const (*own).t }
/// Where `unpack_with` leaves the page
///
/// # Safety
/// `own` points to one.
pub unsafe fn page(own: *const Own) -> *const u8 { (&raw const (*own).room) as *const u8 }

// ---- with the codes that belong to this program ----
/// Was it packed here?
///
/// # Safety
/// `s` comes from `quick`, `best`, or one of those in mod.rs.
pub unsafe fn ours(s: *const u8) -> bool { (s as *const u16).read_unaligned() >> 14 == 1 || bytes::ours(s) && bytes::owns(s) }
/// The page at `s`, whose place in the heap is `base`. `s` changes meanwhile, and is as before afterwards. Photos and what does not get small enough here go
/// the general way (`pack`).
///
/// # Safety
/// As for `pack`
pub unsafe fn quick(own: &Own, s: *mut u8, base: u32, o: *mut u8, most: usize) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    if super::pixels::like(s) { return super::pack(s, o, most); }
    turn(s, s, base);
    let r = bytes::pack(Some(own), s, o, most);
    turn(s, s, base);
    r.or_else(|| super::pack(s, o, most))
}
/// The same, slowly; None if it takes more than `most`. `k` was made `ready`; `s` stays turned.
///
/// # Safety
/// As for `pack`; `o` has room for two pages.
pub unsafe fn best(own: &Own, s: *mut u8, base: u32, o: *mut u8, most: usize, k: &mut Work) -> Option<usize> {
    turn(s, s, base);
    best_with(Codec { m: &CODES, t: &own.t }, s, o, most, k, 8, &mut |_, _, _| {})
}
/// # Safety
/// `ours(s)`, and `base` as when it was packed. Up to SLACK bytes behind it are read.
pub unsafe fn unpack(own: *mut Own, s: *const u8, base: u32, to: *mut u8) {
    if bytes::ours(s) { bytes::unpack(s, page(own) as *mut u8); } else { unpack_with(Codec { m: &CODES, t: &*tables(own) }, own, s); }
    turn(page(own), to, base);
}

// ---- the dictionary ----
/// So many pages it is made from
pub const SOME: usize = 256;
/// Pieces of so many bytes go into it.
const PIECE: usize = 256;
const SLOTS: usize = 1 << 18;
/// Memory that `gather` works with: the pages after `turn`, and in how many of them two words come one after the other: a part of its hash, the last page
/// that had it, how many did. Pieces of pages, and what they are worth. All zero at first
pub struct Gather { pub pages: [[u8; PAGE]; SOME], seen: [(u16, u8, u8); SLOTS], worth: [u32; SOME * PAGE / PIECE] }
impl Gather {
    /// Where it is, or could be
    #[inline(always)]
    fn slot(&self, v: u64) -> Option<(usize, u16)> {
        let h = v.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let tag = (h >> 24) as u16 | 1;
        let k = (h >> 46) as usize;
        (0..8).map(|j| (k + j) % SLOTS).find(|k| matches!(self.seen[*k].0, t if t == tag || t == 0)).map(|k| (k, tag))
    }
    /// The words of piece q
    #[inline(always)]
    fn words(&self, q: usize) -> impl Iterator<Item = u64> + '_ {
        let (p, at) = (&self.pages[q * PIECE / PAGE], q * PIECE % PAGE);
        (at..(at + PIECE).min(PAGE - 4)).step_by(4).map(|i| u64::from_le_bytes(p[i..i + 8].try_into().unwrap())).filter(|v| *v != 0)
    }
    fn value(&self, q: usize) -> u32 {
        let (mut had, mut n, mut sum) = ([0u64; PIECE / 4], 0, 0);
        for v in self.words(q) {
            let c = self.slot(v).map_or(0, |(k, _)| self.seen[k].2.saturating_sub(1)) as u32;
            if c > 0 && !had[..n].contains(&v) { had[n] = v; n += 1; sum += c; }
        }
        sum
    }
}
/// Makes the dictionary from the first n of `g.pages`: the pieces with what comes on most of the other pages. What is in one already does not count for the
/// next. The best ones come last, where distances are short.
pub fn gather(g: &mut Gather, n: usize, own: &mut Own) {
    CODES.tables(&mut own.t);
    let all = n * PAGE / PIECE;
    for q in 0..all {
        let page = (q * PIECE / PAGE) as u8;
        for i in 0..PIECE / 4 {
            let at = q * PIECE % PAGE + i * 4;
            if at + 8 > PAGE { break; }
            let v = u64::from_le_bytes(g.pages[page as usize][at..at + 8].try_into().unwrap());
            if v == 0 { continue; }
            let Some((k, tag)) = g.slot(v) else { continue };
            let s = &mut g.seen[k];
            if s.0 == 0 { *s = (tag, page, 1); } else if s.1 != page { *s = (tag, page, s.2.saturating_add(1)); }
        }
    }
    for q in 0..all { g.worth[q] = g.value(q); }
    let mut at = DICT;
    while at > 0 {
        // values only get smaller: the first one that is still worth what was written down is the best
        let Some(q) = (0..all).max_by_key(|q| g.worth[*q]) else { break };
        if g.worth[q] == 0 { break; }
        let v = g.value(q);
        if v < g.worth[q] { g.worth[q] = v; continue; }
        at -= PIECE;
        own.d[at..at + PIECE].copy_from_slice(&g.pages[q * PIECE / PAGE][q * PIECE % PAGE..][..PIECE]);
        for i in 0..PIECE / 4 {
            let a = q * PIECE % PAGE + i * 4;
            if a + 8 > PAGE { break; }
            let v = u64::from_le_bytes(g.pages[q * PIECE / PAGE][a..a + 8].try_into().unwrap());
            if let Some((k, _)) = g.slot(v) { g.seen[k].2 = 0; }
        }
        g.worth[q] = 0;
    }
    // (0 is a place like any other: whoever looks there sees what there is)
    (own.x.t4, own.x.t3) = ([0; 1 << H4], [0; 1 << H3]);
    for i in at..DICT - 3 {
        let v = u32::from_le_bytes(own.d[i..i + 4].try_into().unwrap());
        // whole words are found first; what begins inside of one is a byte of text more often than not
        if i % 4 == 0 { own.x.t4[d4(v)] = i as u16; } else if v & 0xff != 0 { let t = &mut own.x.t4[d4(v)]; if *t == 0 { *t = i as u16; } } else { continue; }
        own.x.t3[d3(v)] = i as u16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn room<T>() -> Box<T> { unsafe { Box::<T>::new_zeroed().assume_init() } }
    /// A heap of nodes with references to each other and to a few objects, names, numbers and noise, and pages that are nothing like that
    fn heap(seed: u64, pages: usize) -> Vec<[u32; PAGE / 4]> {
        let mut x = seed;
        let mut rnd = move |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 16) % n };
        (0..pages).map(|j| {
            let (at, kind) = ((j * PAGE) as u32, rnd(12));
            let mut p = [0u32; PAGE / 4];
            let mut i = 0;
            while i < p.len() {
                let a = at + i as u32 * 4;
                let node: Vec<u32> = match kind {
                    0 => vec![rnd(1 << 32) as u32],
                    // as far as `turn` goes, and one more; and what it makes of them
                    1 => { let d = [1020, 1024, 1028, 1021, 0][rnd(5) as usize]; let to = if rnd(2) == 0 { a } else { 0x8000_0000 }; vec![if rnd(2) == 0 { to.wrapping_add(d) } else { to.wrapping_sub(d) }] }
                    2 => vec![0; 1 + rnd(400) as usize],
                    3 => vec![0x0101_0101 * (rnd(3) as u32); 1 + rnd(9) as usize],
                    _ => { let k = rnd(6) as u32; let mut v = vec![(300 + k) << 12, a.wrapping_sub(36), a + 36, 0x10_0000 + rnd(40) as u32 * 24, rnd(4) as u32, 0, a & !0xffff]; v.extend((0..k).map(|_| u32::from_le_bytes([97 + rnd(20) as u8, 95, 97 + rnd(3) as u8, 0x65]))); v }
                };
                for v in node { if i < p.len() { p[i] = v; i += 1; } }
            }
            p
        }).collect()
    }
    /// Everything that can come has a code, in both formats: something without one would be written as nothing at all, and all that follows would be read wrong.
    #[test]
    fn a_code_for_everything() {
        let far_: Vec<usize> = (1..=DICT + PAGE).map(|d| far(d).0).chain([0, 1]).collect();
        let (lits, lens): (Vec<usize>, Vec<usize>) = ((0..=PAGE).map(sym).collect(), (2..=PAGE).map(|l| sym(l - 2)).collect());
        let all = |l: &[[u8; SYMS]], s: &[usize]| l.iter().all(|l| s.iter().all(|s| (1..=TOP as u8).contains(&l[*s])));
        assert!(all(&CODES.ll, &lits) && all(&CODES.lo, &far_) && all(&CODES.lm, &lens));
        assert!(CODES.lb.iter().all(|l| l.iter().all(|n| (1..=LT as u8).contains(n))));
        let m = &crate::pack::MODEL;
        let all = |l: &[[u8; crate::pack::SYMS]], s: &[usize]| l.iter().all(|l| s.iter().all(|s| (1..=TOP as u8).contains(&l[*s])));
        assert!(all(&m.ll, &lits) && all(&m.lm, &lens) && all(&m.lo, &(1..crate::pack::MANY * PAGE).map(|d| crate::pack::far(d).0).chain([0, 1]).collect::<Vec<_>>()));
        // and no more than there is room for
        let full = |l: &[u8]| l.iter().filter(|n| **n != 0).map(|n| 1.0 / (1u64 << n) as f64).sum::<f64>() <= 1.0;
        assert!(CODES.ll.iter().chain(&CODES.lo).chain(&CODES.lm).all(|l| full(l)) && CODES.lb.iter().all(|l| full(l)) && m.ll.iter().chain(&m.lo).chain(&m.lm).all(|l| full(l)));
    }
    #[test]
    fn heap_there_and_back() {
        for (seed, pages) in [(1u64, 1usize), (77, 3), (5, 40), (99, 300)] {
            let all = heap(seed * 0x1234_5677, pages);
            let (mut g, mut own, mut k): (Box<Gather>, Box<Own>, Box<Work>) = (room(), room(), room());
            let n = pages.min(SOME);
            // (what lies in the heap at the very end of its address space, too)
            let base = |j: usize| (j * PAGE) as u32 + if seed == 5 { (1 << 30) - (pages * PAGE) as u32 } else { 0 };
            for j in 0..n { unsafe { turn(all[j].as_ptr() as *const u8, g.pages[j].as_mut_ptr(), base(j)); } }
            gather(&mut g, n, &mut own);
            ready(&own, &mut k);
            let (mut quickly, mut slowly) = (0, 0);
            for (j, p) in all.iter().enumerate() { unsafe {
                let mut s = vec![0x77u8; PAGE + SLACK];
                std::ptr::copy_nonoverlapping(p.as_ptr() as *const u8, s.as_mut_ptr(), PAGE);
                let was = s.clone();
                for slow in [false, true] {
                    let (mut o, mut b) = (vec![0u8; PAGE * 2 + SLACK], vec![0x5au8; PAGE]);
                    let l = if slow { best(&own, s.as_mut_ptr(), base(j), o.as_mut_ptr(), PAGE * 3 / 2, &mut k) } else { quick(&own, s.as_mut_ptr(), base(j), o.as_mut_ptr(), PAGE * 3 / 2) }.unwrap();
                    if slow { slowly += l; } else { quickly += l; assert!(s == was, "quick changed the page"); }
                    o[l..].fill(0xa5);
                    if ours(o.as_ptr()) { unpack(&mut *own, o.as_ptr(), base(j), b.as_mut_ptr()); } else { crate::pack::unpack(o.as_ptr(), { b.resize(PAGE + SLACK, 0); b.as_mut_ptr() }); }
                    assert!(b[..PAGE] == was[..PAGE], "seed {seed} page {j} slow {slow}: differs at {:?}", (0..PAGE).find(|i| b[*i] != was[*i]));
                }
            } }
            assert!(slowly <= quickly, "{slowly} {quickly}");
        }
        // what does not fit is not written
        let (own, mut k): (Box<Own>, Box<Work>) = ({ let (mut g, mut o): (Box<Gather>, Box<Own>) = (room(), room()); gather(&mut g, 0, &mut o); o }, room());
        ready(&own, &mut k);
        let mut x = 88172645463325252u64;
        let mut p: Vec<u8> = (0..PAGE + SLACK).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 32) as u8 }).collect();
        let mut o = vec![0u8; PAGE * 2];
        unsafe { assert!(quick(&own, p.as_mut_ptr(), 0, o.as_mut_ptr(), 3000).is_none() && best(&own, p.as_mut_ptr(), 0, o.as_mut_ptr(), 3000, &mut k).is_none()); }
    }
}
