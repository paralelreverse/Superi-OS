//! Packs pages of memory. Made for what lies in a running program's memory: pointers, small numbers, tables with rows of the same
//! size. Copies of two bytes and more are found; the two last distances are remembered, which is what neighbouring rows look like,
//! and distances that are multiples of a word are short. What is not a copy is stored as it is: pointers and hashes hardly get
//! smaller (7.6 bits a byte). What does is how long the copies are and where they come from: copies end at the borders of words. So
//! the codes for that depend on the place in the word and on what was before. They are fixed (codes.rs, made by tools/dev/kemas.rs
//! from the memory of real apps): a page is too small to bring its own, and nothing has to be built before a page can be read.
//!
//! `press` looks for the cheapest way through up to four pages, each of which may copy from those before it. That takes a tenth of a
//! millisecond for a page. `pack` is quick and takes one page; its format is another one (bytes.rs), which opens in a quarter of the
//! time.
//!
//! Pages of photos and of frames of a video go another way (pixels.rs), and so do those of a big Java heap (heap.rs).
//!
//! Layout: where the literals begin (u16), for each page but the first where its bits begin (u16), bits, literals. A sequence is a
//! number of literals, a distance, a length.
pub mod bytes;
mod codes;
pub mod heap;
mod heap_codes;
#[cfg(target_arch = "x86_64")]
mod pixels;
mod sets;
pub use codes::MODEL;
pub use sets::SETS;

pub const PAGE: usize = 4096;
/// Room that the output of `pack` and `unpack` needs behind the page.
pub const SLACK: usize = 64;
/// So many pages may be pressed together.
pub const MANY: usize = 4;
pub const SYMS: usize = 40;
/// Bits of the longest code
pub const TOP: usize = 9;
pub const NL: usize = 4;
pub const NO: usize = 4;
pub const NM: usize = 6;
/// Which code is used where, and how long the codes of its symbols are.
#[derive(Clone)]
pub struct Model { pub ml: [u8; 16], pub mo: [u8; 160], pub mm: [u8; 80], pub ll: [[u8; SYMS]; NL], pub lo: [[u8; SYMS]; NO], pub lm: [[u8; SYMS]; NM] }
/// Decoding: length of the code (4 bits), extra bits (4), base (upper 16), and between them what the next symbol wants to know: the number of literals up to 3;
/// the code for the number of literals after this copy; the kind of the distance, how far it is to be shifted, and what is to be taken off then
pub struct Read { pub l: [[u32; 1 << TOP]; NL], pub o: [[u32; 1 << TOP]; NO], pub m: [[u32; 1 << TOP]; NM] }
/// Encoding: code, and its length above 16 bits
pub struct Write { pub l: [[u32; SYMS]; NL], pub o: [[u32; SYMS]; NO], pub m: [[u32; SYMS]; NM] }

/// Symbol for a number: itself below 16, then two for each power of two. And how many bits follow, and what they are added to.
#[inline(always)]
pub const fn sym(v: usize) -> usize { if v < 16 { v } else { let k = v.ilog2() as usize; 8 + k * 2 + (v >> (k - 1) & 1) } }
const fn span(s: usize) -> (u32, u32) { if s < 16 { (0, s as u32) } else { let k = (s - 8) / 2; (k as u32 - 1, (2 + (s as u32 & 1)) << (k - 1)) } }
/// The same for a distance that is new: multiples of eight, those of four, all others.
#[inline(always)]
pub const fn far(d: usize) -> (usize, u32, u32, usize) {
    let (b, v, c) = if d & 7 == 0 { (2, d / 8, 2) } else if d & 3 == 0 { (13, d / 8 + 1, 3) } else { (25, d, 4) };
    let k = v.ilog2();
    (b + k as usize, k, v as u32 - (1 << k), c)
}
const fn codes(l: &[u8; SYMS]) -> [u32; SYMS] {
    let mut o = [0; SYMS];
    let (mut c, mut n) = (0u32, 1);
    while n <= TOP { let mut s = 0; while s < SYMS { if l[s] as usize == n { o[s] = (c.reverse_bits() >> (32 - n)) | (n as u32) << 16; c += 1; } s += 1; } c <<= 1; n += 1; }
    o
}
const fn table(l: &[u8; SYMS], dist: bool, lit: bool, ml: &[u8; 16]) -> [u32; 1 << TOP] {
    let mut o = [0; 1 << TOP];
    let c = codes(l);
    let mut s = 0;
    while s < SYMS {
        let n = c[s] >> 16;
        if n > 0 {
            let e = if !dist { let (x, b) = span(s); n | x << 4 | (if !lit { ml[if s < 15 { s } else { 15 }] as u32 } else if s < 3 { s as u32 } else { 3 }) << 8 | b << 16 }
                else if s < 2 { n | (s as u32) << 8 }
                else { let (k, c) = if s < 13 { (s - 2, 2) } else if s < 25 { (s - 13, 3) } else { (s - 25, 4) }; n | (k as u32) << 4 | c << 8 | (if c == 4 { 0 } else { 3 << 11 }) | (if c == 3 { 4 << 13 } else { 0 }) | 1 << (16 + k) };
            let mut i = (c[s] & 0xffff) as usize;
            while i < 1 << TOP { o[i] = e; i += 1 << n; }
        }
        s += 1;
    }
    o
}
impl Model {
    pub const fn read(&self) -> Read {
        let mut r = Read { l: [[0; 1 << TOP]; NL], o: [[0; 1 << TOP]; NO], m: [[0; 1 << TOP]; NM] };
        let mut i = 0; while i < NL { r.l[i] = table(&self.ll[i], false, true, &self.ml); i += 1; }
        i = 0; while i < NO { r.o[i] = table(&self.lo[i], true, false, &self.ml); i += 1; }
        i = 0; while i < NM { r.m[i] = table(&self.lm[i], false, false, &self.ml); i += 1; }
        r
    }
    pub const fn write(&self) -> Write {
        let mut r = Write { l: [[0; SYMS]; NL], o: [[0; SYMS]; NO], m: [[0; SYMS]; NM] };
        let mut i = 0; while i < NL { r.l[i] = codes(&self.ll[i]); i += 1; }
        i = 0; while i < NO { r.o[i] = codes(&self.lo[i]); i += 1; }
        i = 0; while i < NM { r.m[i] = codes(&self.lm[i]); i += 1; }
        r
    }
}
/// All of that together. Tools that look for better codes bring their own
#[derive(Clone, Copy)]
pub struct Codec<'a> { pub m: &'a Model, pub r: &'a Read, pub w: &'a Write }
static READ: Read = MODEL.read();
static WRITE: Write = MODEL.write();
static CODEC: Codec = Codec { m: &MODEL, r: &READ, w: &WRITE };

#[inline(always)]
unsafe fn r32(p: *const u8, i: usize) -> u32 { (p.add(i) as *const u32).read_unaligned() }
#[inline(always)]
unsafe fn r64(p: *const u8, i: usize) -> u64 { (p.add(i) as *const u64).read_unaligned() }
struct Bits { p: *mut u8, acc: u64, n: u32 }
impl Bits {
    /// Up to 56 bits at a time
    #[inline(always)]
    unsafe fn put(&mut self, v: u64, n: u32) {
        self.acc |= v << self.n;
        self.n += n;
        (self.p as *mut u64).write_unaligned(self.acc);
        self.p = self.p.add((self.n >> 3) as usize);
        self.acc >>= self.n & !7;
        self.n &= 7;
    }
}
#[inline(always)]
unsafe fn same(s: *const u8, a: usize, b: usize, end: usize) -> usize {
    let mut m = 0;
    while b + m + 8 <= end { let x = r64(s, a + m) ^ r64(s, b + m); if x != 0 { return m + x.trailing_zeros() as usize / 8; } m += 8; }
    while b + m < end && *s.add(a + m) == *s.add(b + m) { m += 1; }
    m
}
/// Writes sequences: literals, then a copy. What was before decides which codes are used.
pub struct Out<'a> { c: &'a Codec<'a>, b: Bits, o: *mut u8, lit: *mut u8, nl: usize, s: *const u8, pm: usize, po: usize, r: [usize; 2] }
impl<'a> Out<'a> {
    /// Literals from `from` to `i`, and there a copy, unless this is the end (len 0). `tap` hears which symbol was used where
    #[inline(always)]
    unsafe fn seq(&mut self, from: usize, i: usize, len: usize, dist: usize, tap: &mut impl FnMut(usize, usize, usize)) {
        let (m, w) = (self.c.m, self.c.w);
        let l = i - from;
        let q = sym(l);
        let x = self.pm;
        tap(0, x, q);
        let e = w.l[(m.ml[x] as usize) & 3][q];
        let (mut v, mut n) = ((e & 0xffff) as u64, e >> 16);
        if q >= 16 { let (k, b) = span(q); v |= ((l as u32 - b) as u64) << n; n += k; }
        let (d, lit) = (self.s.add(from), self.lit.add(self.nl));
        (lit as *mut u128).write_unaligned((d as *const u128).read_unaligned());
        if l > 16 { std::ptr::copy_nonoverlapping(d.add(16), lit.add(16), l - 16); }
        self.nl += l;
        if len == 0 { self.b.put(v, n); return; }
        let x = i & 7 | q.min(3) << 3 | self.po << 5;
        let (s, k, y, c) = if dist == self.r[0] { (0, 0, 0, 0) } else if dist == self.r[1] { (1, 0, 0, 1) } else { far(dist) };
        tap(1, x, s);
        if c != 0 { self.r = [dist, self.r[0]]; }
        let e = w.o[(m.mo[x] as usize) & 3][s];
        v |= ((e & 0xffff | y << (e >> 16)) as u64) << n; n += (e >> 16) + k;
        self.b.put(v, n);
        let x = (i & 7 | c << 3) + ((l > 0) as usize) * 40;
        let q = sym(len - 2);
        tap(2, x, q);
        let e = w.m[m.mm[x] as usize][q];
        let (mut v, mut n) = ((e & 0xffff) as u64, e >> 16);
        if q >= 16 { let (k, b) = span(q); v |= ((len as u32 - 2 - b) as u64) << n; n += k; }
        self.b.put(v, n);
        (self.pm, self.po) = (q.min(15), c);
    }
    unsafe fn size(&self) -> usize { self.b.p as usize - self.o as usize + self.nl }
    unsafe fn end(mut self, most: usize) -> Option<usize> {
        self.b.put(0, 8);
        let n = self.b.p as usize - self.o as usize;
        if n + self.nl > most { return None; }
        (self.o as *mut u16).write_unaligned(n as u16);
        std::ptr::copy_nonoverlapping(self.lit, self.o.add(n), self.nl);
        Some(n + self.nl)
    }
}

/// Pack the page at `s` into `o`, which has room for a page and SLACK. None if that takes more
/// than `most` bytes. With `unpack` it is back.
///
/// # Safety
/// Both must point to as much memory as said, `s` to 16 bytes more, and not overlap.
pub unsafe fn pack(s: *const u8, o: *mut u8, most: usize) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    if let Some(n) = as_picture(s, o, most) {
        // Tables of small numbers look like a picture as well, and there copies leave a third of what this leaves. In a photo there are none, and that is known after a quarter
        // of the page. (A page with copies takes a little longer to open, so they have to be worth it)
        let mut b = std::mem::MaybeUninit::<[u8; PAGE + SLACK]>::uninit();
        let b = b.as_mut_ptr() as *mut u8;
        let Some(l) = n.checked_sub(64).and_then(|most| bytes::pack(None, s, b, most)) else { return Some(n) };
        std::ptr::copy_nonoverlapping(b, o, l);
        return Some(l);
    }
    bytes::pack(None, s, o, most)
}
/// The ways that only suit photos and frames of a video, if the page looks like one
///
/// # Safety
/// As for `pack`
#[cfg(target_arch = "x86_64")]
unsafe fn as_picture(s: *const u8, o: *mut u8, most: usize) -> Option<usize> {
    if pixels::like(s) { return pixels::pack(s, o, most); }
    if let Some(two) = pixels::like_plane(s) {
        let n = pixels::pack_plane(s, o, most, two);
        // photos of 16 bits can look like this where they are dark
        if two || !pixels::like_565(s) { return n; }
        return pixels::pack_565(s, o, n.map_or(most, |n| n - 1)).or_else(|| n.and_then(|_| pixels::pack_plane(s, o, most, two)));
    }
    if pixels::like_565(s) { pixels::pack_565(s, o, most) } else { None }
}
/// Does this page belong to a picture, of a video or of pixels with four bytes? None: it has only one colour, and could be anything.
///
/// # Safety
/// `s` points to a page.
pub unsafe fn picture(s: *const u8) -> Option<bool> {
    let w = r64(s, 0);
    if w == w.rotate_left(32) && (0..PAGE).step_by(64).all(|i| r64(s, i) == w) { return None; }
    #[cfg(target_arch = "x86_64")]
    return Some(pixels::like_plane(s).is_some() || pixels::like(s));
    #[cfg(not(target_arch = "x86_64"))]
    Some(false)
}
/// Is there nothing that `press` could do for this one from `pack`?
///
/// # Safety
/// `s` comes from `pack`.
pub unsafe fn done(s: *const u8) -> bool { (s as *const u16).read_unaligned() >> 14 == 2 }

// ---- the slow way ----
#[derive(Clone, Copy)]
struct Node { cost: u32, r: [u16; 2], from: u16, len: u16, dist: u16, lit: u16, pm: u8, po: u8 }
/// Memory that `press` works with
pub struct Work { node: [Node; PAGE + 1], head: [u16; 1 << 12], h3: [u16; 1 << 11], prev: [u16; PAGE * MANY], lit: [u8; PAGE * MANY + 32], seq: [[u16; 3]; PAGE / 2 + 2] }
#[inline(always)]
fn h4(v: u32) -> usize { (v.wrapping_mul(2654435761) >> 20) as usize }
#[inline(always)]
fn h3(v: u32) -> usize { ((v << 8).wrapping_mul(2654435761) >> 21) as usize }
/// Pack n pages as well as this format allows. Each has its own stream of bits, but may copy from those before.
///
/// # Safety
/// As for `pack`, with n pages, and `o` has room for a quarter more than them. `k` may contain anything.
pub unsafe fn press(s: *const u8, n: usize, o: *mut u8, most: usize, k: *mut Work) -> Option<usize> { press_with(&CODEC, s, n, o, most, k, 8, &mut |_, _, _| {}) }
/// # Safety
/// As for `press`. `depth`: so many places with the same four bytes are tried
#[allow(clippy::too_many_arguments)]
pub unsafe fn press_with(c: &Codec, s: *const u8, n: usize, o: *mut u8, most: usize, k: *mut Work, depth: usize, tap: &mut impl FnMut(usize, usize, usize)) -> Option<usize> {
    let k = &mut *k;
    let (m, w) = (c.m, c.w);
    k.head.fill(u16::MAX); k.h3.fill(u16::MAX);
    let mut out = Out { c, b: Bits { p: o.add(2 * n), acc: 0, n: 0 }, o, lit: k.lit.as_mut_ptr(), nl: 0, s, pm: 0, po: 0, r: [8, 4] };
    let cl = |x: usize, q: usize| -> u32 { (w.l[m.ml[x] as usize][q] >> 16) + span(q).0 };
    for page in 0..n {
        let (start, end) = (page * PAGE, (page + 1) * PAGE);
        if page > 0 { out.b.put(0, 8); out.b.n = 0; out.b.acc = 0; (o as *mut u16).add(page).write_unaligned((out.b.p as usize - o as usize) as u16); out.pm = 0; out.po = 0; }
        for x in k.node.iter_mut() { x.cost = u32::MAX; }
        k.node[0] = Node { cost: 0, r: [out.r[0] as u16, out.r[1] as u16], from: 0, len: 0, dist: 0, lit: 0, pm: 0, po: 0 };
        // what follows from a node: one more literal, or a copy. The price of the literals before is in the node, but not that of their number
        let mut skip = 0;
        for i in start..end {
            let z = i - start;
            let a = k.node[z];
            let lx = a.pm as usize;
            if i + 4 <= end {
                let v = r32(s, i);
                let (x, y) = (h4(v), h3(v));
                k.prev[i] = k.head[x];
                k.head[x] = i as u16;
                let near = k.h3[y] as usize;
                k.h3[y] = i as u16;
                if a.cost == u32::MAX || i < skip { continue; }
                let q = sym(a.lit as usize);
                let base = a.cost + cl(lx, q);
                let ot = &w.o[m.mo[i & 7 | q.min(3) << 3 | (a.po as usize) << 5] as usize];
                let node = &mut k.node;
                let mut go = |d: usize, len: usize, least: usize| {
                    let (sy, x, _, c) = if d == a.r[0] as usize { (0, 0, 0, 0) } else if d == a.r[1] as usize { (1, 0, 0, 1) } else { far(d) };
                    let base = base + (ot[sy] >> 16) + x;
                    let mt = &w.m[m.mm[(i & 7 | c << 3) + ((a.lit > 0) as usize) * 40] as usize];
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
                for r in a.r { let r = r as usize; if i >= r { let l = same(s, i - r, i, end); if l >= 2 { go(r, l, 2); best = best.max(l); } } }
                let mut far = 2;
                if near != 0xffff { let l = same(s, near, i, end); if l > far { go(i - near, l, 3); far = l; } }
                let mut near = k.prev[i] as usize;
                let mut t = 0;
                while near != 0xffff && t < depth { if far < 4 || i + far < end && *s.add(near + far) == *s.add(i + far) { let l = same(s, near, i, end); if l > far { go(i - near, l, 3); far = l; } } near = k.prev[near] as usize; t += 1; }
                best = best.max(far);
                if best > 128 { skip = i + best; continue; }
            } else if a.cost == u32::MAX { continue; }
            // one more literal; a copy that ends there has to pay for the number of literals after it, too, which are none
            let cost = a.cost + 8;
            let t = k.node[z + 1];
            if t.cost == u32::MAX || cost + cl(lx, sym(a.lit as usize + 1)) < t.cost + cl(t.pm as usize, 0) { k.node[z + 1] = Node { cost, lit: a.lit + 1, ..a }; }
        }
        // back from the end
        let (mut n, mut i, mut e) = (0, PAGE, k.node[PAGE]);
        if e.lit > 0 { k.seq[0] = [PAGE as u16, 0, 0]; n = 1; i -= e.lit as usize; }
        while i > 0 { let p = k.node[e.from as usize]; k.seq[n] = [e.from, e.len, e.dist]; n += 1; i = (e.from - p.lit) as usize; e = p; }
        let mut at = start;
        for j in (0..n).rev() {
            let [f, l, d] = k.seq[j];
            out.seq(at, start + f as usize, l as usize, d as usize, tap);
            at = start + f as usize + l as usize;
        }
        if out.size() > most { return None; }
    }
    out.end(most)
}
/// Reads the bits of one page
#[derive(Clone, Copy)]
struct Flow { p: *const u8, pos: usize, i: usize, l: usize, o: usize }
impl Flow {
    #[inline(always)]
    fn new(c: &Codec, p: *const u8, at: usize) -> Flow { Flow { p, pos: at * 8, i: 0, l: c.m.ml[0] as usize, o: 0 } }
    /// The next sequence: literals, length of the copy (0: that was the end of the page), distance, and what that is
    #[inline(always)]
    unsafe fn next(&mut self, c: &Codec) -> (usize, usize, usize, usize) {
        const MASK: usize = (1 << TOP) - 1;
        let mut w = r64(self.p, self.pos >> 3) >> (self.pos & 7);
        let e = *c.r.l.get_unchecked(self.l).get_unchecked(w as usize & MASK);
        w >>= e & 15;
        let mut used = e & 15;
        let mut l = (e >> 16) as usize;
        if e & 0xf0 != 0 { let x = e >> 4 & 15; l += w as usize & ((1 << x) - 1); w >>= x; used += x; }
        self.i += l;
        if self.i >= PAGE { return (l, 0, 0, 0); }
        let f = *c.r.o.get_unchecked(*c.m.mo.get_unchecked(self.i & 7 | (e >> 8 & 3) as usize * 8 | self.o << 5) as usize).get_unchecked(w as usize & MASK);
        w >>= f & 15;
        let x = f >> 4 & 15;
        self.o = (f >> 8 & 7) as usize;
        let v = (((f >> 16) as usize + (w as usize & ((1 << x) - 1))) << (f >> 11 & 3)) - (f >> 13 & 7) as usize;
        w >>= x;
        used += (f & 15) + x;
        // there were 57 at least, and the length takes a code and up to 12
        if used > 57 - 12 - TOP as u32 { self.pos += used as usize; used = 0; w = r64(self.p, self.pos >> 3) >> (self.pos & 7); }
        let e = *c.r.m.get_unchecked(*c.m.mm.get_unchecked((self.i & 7 | self.o << 3) + ((l > 0) as usize) * 40) as usize).get_unchecked(w as usize & MASK);
        let mut len = 2 + (e >> 16) as usize;
        used += e & 15;
        if e & 0xf0 != 0 { let x = e >> 4 & 15; len += (w >> (e & 15)) as usize & ((1 << x) - 1); used += x; }
        self.pos += used as usize;
        self.l = (e >> 8 & 3) as usize;
        self.i += len;
        (l, len, v, self.o)
    }
}
/// Does what the sequences say
struct Copies { d: *mut u8, lit: *const u8, r0: usize, r1: usize }
impl Copies {
    #[inline(always)]
    unsafe fn run(&mut self, (l, len, v, kind): (usize, usize, usize, usize)) {
        (self.d as *mut u128).write_unaligned((self.lit as *const u128).read_unaligned());
        if l > 16 { let mut k = 16; while k < l { ((self.d.add(k)) as *mut u128).write_unaligned((self.lit.add(k) as *const u128).read_unaligned()); k += 16; } }
        self.lit = self.lit.add(l);
        self.d = self.d.add(l);
        if len == 0 { return; }
        let old = self.r0;
        let r = if kind == 1 { self.r1 } else { v };
        self.r0 = if kind == 0 { old } else { r };
        self.r1 = if kind == 0 { self.r1 } else { old };
        let (d, f) = (self.d, self.d.sub(self.r0));
        if self.r0 >= 8 {
            let mut k = 0;
            loop { (d.add(k) as *mut u64).write_unaligned((f.add(k) as *const u64).read_unaligned()); (d.add(k + 8) as *mut u64).write_unaligned((f.add(k + 8) as *const u64).read_unaligned()); k += 16; if k >= len { break; } }
        } else { let mut k = 0; while k < len { *d.add(k) = *f.add(k); k += 1; } }
        self.d = d.add(len);
    }
}
/// The other way round. Up to SLACK bytes behind the page and behind `s` may be touched.
///
/// # Safety
/// `s` must come from `pack`.
pub unsafe fn unpack(s: *const u8, o: *mut u8) {
    #[cfg(target_arch = "x86_64")]
    if done(s) { return pixels::unpack(s, o); }
    if bytes::ours(s) { return bytes::unpack(s, o); }
    unpack_with(&CODEC, s, o)
}
/// # Safety
/// As for `unpack`
#[inline(always)]
pub unsafe fn unpack_with(c: &Codec, s: *const u8, o: *mut u8) {
    let mut f = Flow::new(c, s, 2);
    let mut to = Copies { d: o, lit: s.add((s as *const u16).read_unaligned() as usize), r0: 8, r1: 4 };
    while f.i < PAGE { to.run(f.next(c)); }
}
/// Room for the sequences of each page
pub struct Seqs([[u64; PAGE / 2 + 2]; MANY]);
/// The first `want` of the n pages that `press` packed at `s`.
///
/// # Safety
/// `s` must come from `press`; `o` has room for as many pages and SLACK. `k` may contain anything.
pub unsafe fn unpack_many(s: *const u8, o: *mut u8, n: usize, want: usize, k: *mut Seqs) { unpack_many_with(&CODEC, s, o, n, want, k) }
/// # Safety
/// As for `unpack_many`
#[inline(always)]
pub unsafe fn unpack_many_with(c: &Codec, s: *const u8, o: *mut u8, n: usize, want: usize, k: *mut Seqs) {
    let head = s as *const u16;
    let flow = |j: usize| Flow::new(c, s, if j == 0 { 2 * n } else { head.add(j).read_unaligned() as usize });
    let place = |j: usize| (&raw mut (*k).0[j]) as *mut u64;
    let keep = |(l, len, v, kind): (usize, usize, usize, usize)| l as u64 | (len as u64) << 16 | (v as u64) << 32 | (kind as u64) << 48;
    // two at a time: the processor waits for one while it works on the other
    let mut j = 0;
    while j < want {
        let (mut a, mut p) = (flow(j), place(j));
        if j + 1 < want {
            let (mut b, mut q) = (flow(j + 1), place(j + 1));
            while a.i < PAGE && b.i < PAGE { p.write(keep(a.next(c))); p = p.add(1); q.write(keep(b.next(c))); q = q.add(1); }
            while b.i < PAGE { q.write(keep(b.next(c))); q = q.add(1); }
        }
        while a.i < PAGE { p.write(keep(a.next(c))); p = p.add(1); }
        j += 2;
    }
    let mut to = Copies { d: o, lit: s.add(head.read_unaligned() as usize), r0: 8, r1: 4 };
    for j in 0..want { let (mut q, e) = (place(j), o.add((j + 1) * PAGE)); while to.d < e { let e = q.read(); to.run((e as u16 as usize, (e >> 16) as u16 as usize, (e >> 32) as u16 as usize, (e >> 48) as usize)); q = q.add(1); } }
}

/// A number for the contents of a page. Two pages with the same one are not always equal.
///
/// # Safety
/// `s` must point to a page.
pub unsafe fn sum(s: *const u8) -> u32 {
    let mut h = [1u64, 2, 3, 4];
    for i in (0..PAGE).step_by(32) { for (k, h) in h.iter_mut().enumerate() { *h = (h.rotate_left(23) ^ r64(s, i + k * 8)).wrapping_mul(0x9e37_79b9_7f4a_7c15); } }
    let h = h.iter().fold(0u64, |a, b| (a.rotate_left(17) ^ b).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    (h >> 32) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    fn there_and_back(p: &[u8]) -> Option<usize> {
        let mut o = vec![0u8; PAGE + SLACK * 2];
        let mut p = p.to_vec();
        p.resize(PAGE + SLACK, 0x77);
        let n = unsafe { pack(p.as_ptr(), o.as_mut_ptr(), PAGE)? };
        o[n..].fill(0xa5);
        let mut b = vec![0x5au8; PAGE + SLACK];
        unsafe { unpack(o.as_ptr(), b.as_mut_ptr()); }
        assert!(b[..PAGE] == p[..PAGE], "differs at {:?}", (0..PAGE).find(|i| b[*i] != p[*i]));
        Some(n)
    }
    fn together(p: &[u8]) {
        let mut k: Box<(Work, Seqs)> = unsafe { Box::new_zeroed().assume_init() };
        let n = p.len() / PAGE;
        let mut p = p.to_vec();
        p.resize(n * PAGE + SLACK, 0x77);
        let mut o = vec![0u8; n * PAGE * 5 / 4 + SLACK * 2];
        let Some(l) = (unsafe { press(p.as_ptr(), n, o.as_mut_ptr(), n * PAGE, &mut k.0) }) else { return };
        o[l..].fill(0xa5);
        for want in 1..=n {
            let mut b = vec![0x5au8; want * PAGE + SLACK];
            unsafe { unpack_many(o.as_ptr(), b.as_mut_ptr(), n, want, &mut k.1); }
            assert!(b[..want * PAGE] == p[..want * PAGE], "{want} of {n}: differs at {:?}", (0..want * PAGE).find(|i| b[*i] != p[*i]));
        }
    }
    /// Files with pixels, four bytes each, in the folder TINYDROID_PHOTOS: how small, and how long that takes
    #[test]
    #[ignore]
    fn photos() {
        let mut all = [0f64; 6];
        let mut files: Vec<_> = std::fs::read_dir(std::env::var("TINYDROID_PHOTOS").unwrap()).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        for f in files {
            let mut d = std::fs::read(&f).unwrap();
            let n = d.len() / PAGE;
            d.resize(n * PAGE + SLACK, 0);
            let mut o = vec![0u8; n * (PAGE + SLACK)];
            let mut to = vec![0u8; PAGE + SLACK];
            let mut l = vec![None; n];
            let t = std::time::Instant::now();
            for i in 0..n { l[i] = unsafe { pack(d.as_ptr().add(i * PAGE), o.as_mut_ptr().add(i * (PAGE + SLACK)), 2944) }; }
            let there = t.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            for i in 0..n { if l[i].is_some() { unsafe { unpack(o.as_ptr().add(i * (PAGE + SLACK)), to.as_mut_ptr()); } assert!(to[..PAGE] == d[i * PAGE..(i + 1) * PAGE]); } }
            let back = t.elapsed().as_secs_f64();
            let (mut small, mut hard, mut ways) = (0, 0, 0);
            for i in 0..n { match l[i] { Some(k) => { small += k; ways += unsafe { done(o.as_ptr().add(i * (PAGE + SLACK))) } as usize; } None => { small += PAGE; hard += 1; } } }
            let old: usize = (0..n).map(|i| unsafe { bytes::pack(None, d.as_ptr().add(i * PAGE), o.as_mut_ptr().add(i * (PAGE + SLACK)), 2944) }.unwrap_or(PAGE)).sum();
            println!("{:40} {n:6} pages: {:.2} times smaller, before {:.2}; {hard} not at all, {ways} as pixels; {:.1} us there, {:.1} back", f.file_name().unwrap().to_string_lossy(), (n * PAGE) as f64 / small as f64, (n * PAGE) as f64 / old as f64, there * 1e6 / n as f64, back * 1e6 / n as f64);
            for (a, v) in all.iter_mut().zip([n as f64, small as f64, old as f64, hard as f64, there * 1e6, back * 1e6]) { *a += v; }
        }
        println!("all {} pages: {:.2} times smaller, before {:.2}; {} not at all; {:.1} us there, {:.1} back", all[0], all[0] * 4096. / all[1], all[0] * 4096. / all[2], all[3], all[4] / all[0], all[5] / all[0]);
    }
    #[test]
    fn pages() {
        let mut x = 88172645463325252u64;
        let mut rnd = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 11) as usize % n };
        assert!(there_and_back(&[0; PAGE]).unwrap() < 16);
        assert!(there_and_back(&(0..PAGE).map(|i| i as u8).collect::<Vec<_>>()).unwrap() < 400);
        let mut last = vec![0u8; PAGE * 4];
        for n in 1..=4 { together(&vec![0; PAGE * n]); together(&(0..PAGE * n).map(|i| (i * i >> 9) as u8).collect::<Vec<_>>()); }
        for round in 0..3000 {
            // rows of a random width with some random fields, holes, text and noise
            let (w, k, noise) = (1 + rnd(90), 1 + rnd(40), if round % 3 == 0 { 0 } else { rnd(60) });
            let row: Vec<u8> = (0..w).map(|_| rnd(256) as u8).collect();
            let mut p: Vec<u8> = (0..PAGE).map(|i| row[i % w]).collect();
            for _ in 0..k * 8 { let (a, n) = (rnd(PAGE), rnd(24)); let v = rnd(4); for q in a..(a + n).min(PAGE) { p[q] = match v { 0 => 0, 1 => p[q].wrapping_add(1), 2 => p[rnd(q + 1)], _ => rnd(256) as u8 }; } }
            for q in p.iter_mut() { if rnd(100) < noise { *q = rnd(256) as u8; } }
            there_and_back(&p);
            // pages that have something in common with those before them
            if round % 5 == 0 { let q = rnd(4) * PAGE; for k in 0..PAGE { if rnd(4) == 0 { p[k] = last[q + k]; } } }
            last.copy_within(PAGE.., 0);
            last[3 * PAGE..].copy_from_slice(&p);
            together(&last[..PAGE * (1 + rnd(4))]);
        }
        // photos: colours that change little from one to the next, some with alpha, some with noise
        for round in 0..2000 {
            let (soft, clear) = (1 + rnd(40), round % 3 == 0);
            let mut c = [rnd(256) as i32, rnd(256) as i32, rnd(256) as i32, 255];
            let mut p = vec![];
            for _ in 0..PAGE / 4 { for (k, v) in c.iter_mut().enumerate() { if k < 3 || clear && round % 6 == 0 { *v = (*v + rnd(soft) as i32 - soft as i32 / 2).clamp(0, 255); } p.push(*v as u8); } }
            if round % 7 == 0 { for _ in 0..rnd(200) { p[rnd(PAGE)] = rnd(256) as u8; } }
            let n = there_and_back(&p);
            #[cfg(target_arch = "x86_64")]
            {
                let mut o = vec![0u8; PAGE + PAGE / 2];
                let Some(l) = (unsafe { pixels::pack(p.as_ptr(), o.as_mut_ptr(), PAGE + 300) }) else { panic!("{soft}") };
                o[l..].fill(0xa5);
                let mut b = vec![0x5au8; PAGE];
                unsafe { pixels::unpack(o.as_ptr(), b.as_mut_ptr()); }
                assert!(b == p, "differs at {:?}", (0..PAGE).find(|i| b[*i] != p[*i]));
                if soft < 8 && !clear && round % 7 != 0 { assert!(n.unwrap() < 1900, "{soft}: {n:?}"); }
            }
        }
        // photos whose colours are the same for two pixels each, wherever the pairs begin, with a few that are cut off at white
        #[cfg(target_arch = "x86_64")]
        for round in 0..1200 {
            let (at, w, clear) = (round & 1, 500 + rnd(700), round % 5 == 0);
            let (mut y, mut c) = (128i32, [0i32; 2]);
            let mut p = vec![];
            for i in 0..PAGE / 4 {
                if (i + at) % 2 == 0 { for v in c.iter_mut() { *v = (*v + rnd(9) as i32 - 4).clamp(-60, 60); } }
                if i % w == w - 1 { c = [rnd(80) as i32 - 40, rnd(80) as i32 - 40]; }
                y = (y + rnd(13) as i32 - 6).clamp(0, 255);
                p.extend([(y + c[0]).clamp(0, 255) as u8, y as u8, (y + c[1]).clamp(0, 255) as u8, if clear { rnd(3) as u8 } else { 255 }]);
            }
            let (mut o, mut b) = (vec![0u8; PAGE * 2], vec![0x5au8; PAGE]);
            let l = unsafe { pixels::pack(p.as_ptr(), o.as_mut_ptr(), PAGE + 300) }.unwrap();
            o[l..].fill(0xa5);
            unsafe { pixels::unpack(o.as_ptr(), b.as_mut_ptr()); }
            assert!(b == p, "round {round} differs at {:?}", (0..PAGE).find(|i| b[*i] != p[*i]));
            if !clear { assert!(l < 1700 && o[0] >> 1 & 3 == 1 + at as u8, "{l}, {}", o[0] >> 1); }
        }
        // the same with 16 bits for a pixel, and anything at all
        #[cfg(target_arch = "x86_64")]
        for round in 0..1500 {
            let (soft, mut c) = (1 + rnd(12), [rnd(32) as i32, rnd(64) as i32, rnd(32) as i32]);
            let mut p = vec![];
            for _ in 0..PAGE / 2 {
                let d = rnd(soft) as i32 - soft as i32 / 2;
                c = if round % 9 == 8 { [rnd(32) as i32, rnd(64) as i32, rnd(32) as i32] } else { [(c[0] + d / 2 + rnd(2) as i32 - rnd(2) as i32).clamp(0, 31), (c[1] + d).clamp(0, 63), (c[2] + d / 2).clamp(0, 31)] };
                p.extend(((c[0] << 11 | c[1] << 5 | c[2]) as u16).to_le_bytes());
            }
            let (mut o, mut b) = (vec![0u8; PAGE * 3], vec![0x5au8; PAGE]);
            let l = unsafe { pixels::pack_565(p.as_ptr(), o.as_mut_ptr(), PAGE + 2000) }.unwrap();
            o[l..].fill(0xa5);
            unsafe { pixels::unpack(o.as_ptr(), b.as_mut_ptr()); }
            assert!(b == p, "565, round {round}: differs at {:?}", (0..PAGE).find(|i| b[*i] != p[*i]));
            if round % 9 != 8 { let n = there_and_back(&p); if soft < 6 { assert!(l < 2300 && n.unwrap() <= l, "{soft}: {l} {n:?}"); } }
        }
        // planes of a video: lines of any length, what is above is near, one or two bytes for a sample; and anything at all
        #[cfg(target_arch = "x86_64")]
        for round in 0..3000 {
            let (two, line, soft) = (round % 3 == 0, 16 * (4 + rnd(140)), 1 + rnd(9));
            let (z, top) = if two { (2, 1023) } else { (1, 255) };
            let mut v: Vec<i32> = vec![];
            let mut c = rnd(top as usize) as i32;
            for i in 0..PAGE / z {
                let up = if i >= line / z { v[i - line / z] } else { c };
                c = if round % 9 == 8 { rnd(1 << 16) as i32 & if two { 0xffff } else { 255 } } else { ((c + up) / 2 + rnd(soft) as i32 - soft as i32 / 2).clamp(0, top) };
                v.push(c);
            }
            let p: Vec<u8> = v.iter().flat_map(|v| (*v as u16).to_le_bytes()[..z].to_vec()).collect();
            for two in [two, !two] {
                let (mut o, mut b) = (vec![0u8; PAGE * 3], vec![0x5au8; PAGE]);
                let l = unsafe { pixels::pack_plane(p.as_ptr(), o.as_mut_ptr(), PAGE + 2000, two) }.unwrap();
                o[l..].fill(0xa5);
                unsafe { pixels::unpack(o.as_ptr(), b.as_mut_ptr()); }
                assert!(b == p, "plane, round {round}, {two}: differs at {:?}", (0..PAGE).find(|i| b[*i] != p[*i]));
            }
            if round % 9 != 8 { let n = there_and_back(&p); if soft < 6 { assert!(n.is_some_and(|n| n < 2700), "{two} {soft}: {n:?}"); } }
        }
        // noise does not get smaller
        let p: Vec<u8> = (0..PAGE).map(|_| rnd(256) as u8).collect();
        assert!(unsafe { let mut o = vec![0u8; PAGE + SLACK]; pack(p.as_ptr(), o.as_mut_ptr(), 3000) }.is_none());
    }
}
