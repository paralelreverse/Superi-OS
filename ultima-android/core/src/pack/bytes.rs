//! Packs pages so that they open quickly. A page that was packed a second ago is needed again more often than any other, and whoever needs it waits: this takes a third
//! of the time that the codes of mod.rs and heap.rs take, for about as many bytes.
//!
//! A sequence is a number of literals, a distance and a length, as there. But a page has a byte for each sequence: 256 combinations of the three have a number. They were chosen
//! by tools/dev/kemas-bytes.rs from the memory of real apps (sets.rs). Where the next byte is does not depend on what this one says, so the processor works on some of them at the
//! same time, and all that it needs to know about them are 1 KB. What a combination leaves open, the lower bits of a distance or how many times eight bytes more, is in a stream of
//! bits. Literals are as they are.
//!
//! Layout: MARK and where the literals begin (u16), DICT and where the bits begin (u16), bytes, bits, literals.
use super::heap::{Own, DICT, H3, H4};
use super::{r32, r64, Bits, PAGE, SLACK};
use super::sets::SETS;
/// In the first word: it was packed here. (`press` and `best` never get that far, and photos have only the upper one)
const MARK: u16 = 3 << 14;
/// In the second word: distances may lead into the dictionary before the page, and near references are turned (heap.rs)
const OWN: u16 = 1 << 15;
/// A combination: number of literals (0 to 16), kind of the distance, how many bits of it follow, class of the length
pub const fn token(lits: usize, kind: usize, bits: usize, len: usize) -> u32 { (lits | kind << 5 | bits << 8 | len << 13) as u32 }
const fn parts(t: u32) -> (usize, usize, usize, usize) { ((t & 31) as usize, (t >> 5 & 7) as usize, (t >> 8 & 31) as usize, (t >> 13) as usize) }
/// Kinds of distances: times eight; four less than that; any; the last one; the one before; there is no copy
pub const EIGHT: usize = 0;
pub const FOUR: usize = 1;
pub const ANY: usize = 2;
pub const LAST: usize = 3;
pub const BEFORE: usize = 4;
pub const NONE: usize = 5;
/// The most literals of one combination
pub const LITS: usize = 16;
/// Classes of lengths: 2 to 15; then, for each rest by eight, that one of the next eight, or three or nine bits say how many times eight more
pub const LENS: usize = 38;
/// Where a class begins, and how many bits follow
pub const fn span(c: usize) -> (usize, usize) { if c < 14 { (c + 2, 0) } else { (16 + (c - 14) / 3, [0, 3, 9][(c - 14) % 3]) } }
/// The narrowest class of a length
#[inline(always)]
pub const fn class(n: usize) -> usize { if n < 16 { n - 2 } else { let x = (n - 16) >> 3; 14 + (n & 7) * 3 + if x < 1 { 0 } else if x < 8 { 1 } else { 2 } } }
/// Kind of a distance that is new, what follows for it, and how many bits that takes at least
#[inline(always)]
pub const fn far(d: usize) -> (usize, usize, usize) {
    let v = (d >> ((d & 3 == 0) as usize * 3)) - (d & 7 != 4) as usize;
    ((0x2221_2220u32 >> ((d & 7) * 4) & 3) as usize, v, (usize::BITS - v.leading_zeros()) as usize)
}
/// Reading: bits that follow altogether (5), those of the distance (5), literals (5), length (5), is the distance times eight, four less, the last one, the one before
const fn reading(set: &[u32; 256]) -> [u32; 256] {
    let mut o = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (l, k, b, c) = parts(set[i]);
        let (n, x) = if k == NONE { (0, 0) } else { span(c) };
        o[i] = (b + x | b << 5 | l << 10 | n << 15 | ((k == EIGHT || k == FOUR) as usize) << 20 | ((k == FOUR) as usize) << 21 | ((k == LAST || k == NONE) as usize) << 22 | ((k == BEFORE) as usize) << 23) as u32;
        i += 1;
    }
    o
}
/// Writing: the rows of a table are the kinds of distances, and how many bits it has to have room for
const ROWS: usize = 47;
#[inline(always)]
const fn row(kind: usize, bits: usize) -> usize { if kind < LAST { kind * 14 + bits } else { kind + 42 } }
const fn kind(row: usize) -> (usize, usize) { if row >= 45 { (row - 42, 0) } else if row >= 28 { (ANY, row - 28) } else { (row / 14, row % 14) } }
/// By row and number of literals: a bit for each class of lengths that there is a combination for, and where in `byte` those begin; what follows for a byte: bits of the
/// distance and of the length, and whether it is one for any distance; and the longest run of literals up to this one that has a byte
pub struct Find { says: [[u64; LITS + 1]; ROWS], at: [[u16; LITS + 1]; ROWS], byte: [u8; 4096], more: [(u8, u8, bool); 256], run: [(u8, u8); LITS + 1] }
const fn finding(set: &[u32; 256]) -> Find {
    // the one with the fewest bits
    let mut best = [[[0u16; LENS]; LITS + 1]; ROWS];
    let mut f = Find { says: [[0; LITS + 1]; ROWS], at: [[0; LITS + 1]; ROWS], byte: [0; 4096], more: [(0, 0, false); 256], run: [(0, 0); LITS + 1] };
    let mut i = 0;
    while i < 256 {
        let (l, k, b, c) = parts(set[i]);
        if k == NONE { let mut n = l; while n <= LITS { if f.run[n].1 as usize <= l { f.run[n] = (i as u8, l as u8); } n += 1; } } else {
            let x = span(c).1;
            f.more[i] = (b as u8, x as u8, k == ANY);
            let cost = ((b + x + 1) << 8 | i) as u16;
            let mut r = 0;
            while r < ROWS {
                let (kind, bits) = kind(r);
                if (k == kind && b >= bits || k == ANY && kind < ANY && b >= bits + 3) && (best[r][l][c] == 0 || cost < best[r][l][c]) { best[r][l][c] = cost; }
                r += 1;
            }
        }
        i += 1;
    }
    let (mut r, mut n) = (0, 0);
    while r < ROWS {
        let mut l = 0;
        while l <= LITS {
            f.at[r][l] = n as u16;
            let mut c = 0;
            while c < LENS { if best[r][l][c] != 0 { f.says[r][l] |= 1 << c; f.byte[n] = best[r][l][c] as u8; n += 1; } c += 1; }
            l += 1;
        }
        r += 1;
    }
    f
}
/// For pages without a dictionary, and with one
static READ: [[u32; 256]; 2] = [reading(&SETS[0]), reading(&SETS[1])];
static FIND: [Find; 2] = [finding(&SETS[0]), finding(&SETS[1])];
impl Find {
    /// For tools that look for better ones
    pub fn new(set: &[u32; 256]) -> Find { finding(set) }
    /// The longest copy of up to n bytes that has a combination in this row with so many literals, and its class; 0: there is none
    #[inline(always)]
    fn longest(&self, row: usize, lits: usize, n: usize) -> (usize, usize) {
        let says = self.says[row][lits];
        let (mut k, mut short) = (n, says & 0x3fff);
        if n < 16 { short &= (1 << (n - 1)) - 1; }
        while k >= 16 && k + 8 > n {
            let c = class(k);
            let first = 14 + (k & 7) * 3;
            let more = says >> c & ((8 << first >> c) - 1);
            if more != 0 { return (k, c + more.trailing_zeros() as usize); }
            k -= 1;
        }
        let c = 63 - (short | 1).leading_zeros() as usize;
        if short == 0 { (0, 0) } else { (c + 2, c) }
    }
    #[inline(always)]
    fn byte(&self, row: usize, lits: usize, class: usize) -> u8 { self.byte[self.at[row][lits] as usize + (self.says[row][lits] & ((1 << class) - 1)).count_ones() as usize] }
}
/// The most that literals take, and the bits
const ROOM: usize = PAGE + SLACK;
struct Out<'a> { f: &'a Find, s: *const u8, o: *mut u8, t: *mut u8, b: Bits, b0: *mut u8, l: *mut u8, l0: *mut u8, r: [usize; 2] }
impl Out<'_> {
    /// Literals up to there
    #[inline(always)]
    unsafe fn run(&mut self, from: &mut usize, to: usize) {
        while *from < to {
            let (t, n) = self.f.run[(to - *from).min(LITS)];
            *self.t = t;
            self.t = self.t.add(1);
            self.lits(*from);
            self.l = self.l.add(n as usize);
            *from += n as usize;
        }
    }
    #[inline(always)]
    unsafe fn lits(&mut self, from: usize) { (self.l as *mut u128).write_unaligned((self.s.add(from) as *const u128).read_unaligned()); }
    /// Literals up to i, then a copy. How long that became: shorter, if there is nothing that says this one. `tap` hears what was wanted
    #[inline(always)]
    unsafe fn seq(&mut self, mut from: usize, i: usize, len: usize, dist: usize, tap: &mut impl FnMut(usize, usize, usize, usize)) -> usize {
        while i - from > LITS { let to = from + LITS; tap(LITS, NONE, 0, 0); self.run(&mut from, to); }
        let (kind, v, bits) = far(dist);
        let (kind, bits) = if dist == self.r[1] { (BEFORE, 0) } else { (kind, bits) };
        let (kind, bits) = if dist == self.r[0] { (LAST, 0) } else { (kind, bits) };
        tap(i - from, kind, bits, class(len));
        let r = row(kind, bits);
        let (mut n, mut c) = self.f.longest(r, i - from, len);
        // with the literals a byte of its own it may be longer
        if n < len && from < i { let (m, d) = self.f.longest(r, 0, len); if m > n + 1 { self.run(&mut from, i); (n, c) = (m, d); } }
        if n == 0 { self.run(&mut from, i); return 0; }
        self.lits(from);
        self.l = self.l.add(i - from);
        let t = self.f.byte(r, i - from, c);
        *self.t = t;
        self.t = self.t.add(1);
        let (x, y, any) = self.f.more[t as usize];
        let v = if any { dist - 1 } else { v };
        // (what follows for the last distances is nothing)
        self.b.put((v as u64 & ((1 << x) - 1)) | ((n >> 3).wrapping_sub(2) as u64 & ((1 << y) - 1)) << x, (x + y) as u32);
        self.r = [dist, if dist == self.r[0] { self.r[1] } else { self.r[0] }];
        n
    }
    unsafe fn size(&self) -> usize { self.t as usize - self.o as usize + (self.b.p as usize - self.b0 as usize) + (self.l as usize - self.l0 as usize) }
    unsafe fn end(mut self, most: usize, own: bool) -> Option<usize> {
        self.b.put(0, 8);
        let (t, b, l) = (self.t as usize - self.o as usize, self.b.p as usize - self.b0 as usize, self.l as usize - self.l0 as usize);
        if t + b + l > most { return None; }
        std::ptr::copy_nonoverlapping(self.b0, self.t, b);
        std::ptr::copy_nonoverlapping(self.l0, self.t.add(b), l);
        (self.o as *mut u16).write_unaligned(MARK | (t + b) as u16);
        (self.o as *mut u16).add(1).write_unaligned(t as u16 | if own { OWN } else { 0 });
        Some(t + b + l)
    }
}
/// Packs a page. With `own` it is one after `turn`. None if that takes more than `most` bytes.
///
/// # Safety
/// `s` is a page with 16 bytes behind it, `o` has room for `most` and a page.
pub unsafe fn pack(own: Option<&Own>, s: *const u8, o: *mut u8, most: usize) -> Option<usize> { pack_with(&FIND[own.is_some() as usize], own, s, o, most, &mut |_, _, _, _| {}) }
/// # Safety
/// As for `pack`
pub unsafe fn pack_with(f: &Find, own: Option<&Own>, s: *const u8, o: *mut u8, most: usize, tap: &mut impl FnMut(usize, usize, usize, usize)) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("bmi1") && is_x86_feature_detected!("bmi2") && is_x86_feature_detected!("lzcnt") && is_x86_feature_detected!("popcnt") { return pack_fast(f, own, s, o, most, tap); }
    match own { Some(own) => pack_any::<true>(f, own, s, o, most, tap), None => pack_any::<false>(f, std::ptr::null(), s, o, most, tap) }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
unsafe fn pack_fast(f: &Find, own: Option<&Own>, s: *const u8, o: *mut u8, most: usize, tap: &mut impl FnMut(usize, usize, usize, usize)) -> Option<usize> {
    match own { Some(own) => pack_any::<true>(f, own, s, o, most, tap), None => pack_any::<false>(f, std::ptr::null(), s, o, most, tap) }
}
/// Places are counted from the beginning of the dictionary, if there is one
#[inline(always)]
unsafe fn pack_any<const OWN: bool>(f: &Find, own: *const Own, s: *const u8, o: *mut u8, most: usize, tap: &mut impl FnMut(usize, usize, usize, usize)) -> Option<usize> {
    // where the same four bytes were last, and the same three: 0 is a place like any other, whoever looks there sees what there is
    let mut last = std::mem::MaybeUninit::<[u16; 1 << H4]>::uninit();
    let mut last3 = std::mem::MaybeUninit::<[u16; 1 << H3]>::uninit();
    let (t, t3) = (last.as_mut_ptr() as *mut u16, last3.as_mut_ptr() as *mut u16);
    let bits = if OWN { H4 } else { 12 };
    if OWN { let (a, b) = (*own).places(); std::ptr::copy_nonoverlapping(a, t, 1 << H4); std::ptr::copy_nonoverlapping(b, t3, 1 << H3); } else { std::ptr::write_bytes(t, 0, 1 << 12); std::ptr::write_bytes(t3, 0, 1 << H3); }
    let zero = if OWN { DICT } else { 0 };
    let dict = if OWN { (*own).dict() } else { s };
    let (mut packed, mut lits) = (std::mem::MaybeUninit::<[u8; ROOM * 2]>::uninit(), std::mem::MaybeUninit::<[u8; ROOM]>::uninit());
    let (b0, l0) = (packed.as_mut_ptr() as *mut u8, lits.as_mut_ptr() as *mut u8);
    // (without a dictionary there is nothing before the page: no distance has been used yet)
    let mut w = Out { f, s, o, t: o.add(4), b: Bits { p: b0, acc: 0, n: 0 }, b0, l: l0, l0, r: if OWN { [8, 4] } else { [usize::MAX; 2] } };
    let hash = |v: u32| (v.wrapping_mul(2654435761) >> (32 - bits)) as usize;
    let hash3 = |v: u32| ((v << 8).wrapping_mul(2654435761) >> (32 - H3)) as usize;
    // what is at a place, and how many bytes there are from there on
    let at = |q: usize| -> *const u8 { let (a, b) = (dict.wrapping_add(q), s.wrapping_add(q.wrapping_sub(zero))); if q >= zero { b } else { a } };
    let room = |q: usize, i: usize| -> usize { let n = PAGE - i; if OWN && q < zero { n.min(zero - q) } else { n } };
    let (mut i, mut from, mut stop) = (0usize, 0usize, PAGE / 4);
    // where these bytes were last, and now they are here
    macro_rules! seen { ($v:expr, $i:expr) => {{ let (a, b) = (t.add(hash($v)), t3.add(hash3($v))); let q = (*a as usize, *b as usize); (*a, *b) = ((zero + $i) as u16, (zero + $i) as u16); q }} }
    // the best copy that starts at i, and about how many bits it saves; only of the first 16 bytes at first
    macro_rules! best { ($at:expr, $seen:expr) => {{
        let (i, q) = ($at, $seen);
        let here = (s.add(i) as *const u128).read_unaligned();
        let (mut len, mut place, mut g) = (0usize, 0usize, 0i32);
        macro_rules! take { ($place:expr, $ok:expr, $least:expr, $cost:expr) => {{
            let q = $place;
            let q = if OWN || $ok { q } else { 0 };
            let m = ((((at(q) as *const u128).read_unaligned() ^ here).trailing_zeros() / 8) as usize).min(room(q, i));
            let k = if (OWN || $ok) && m >= $least { m as i32 * 8 - $cost } else { -1 };
            if k > g { len = m; place = q; g = k; }
        }} }
        macro_rules! cost { ($from:expr) => {{ let d = (zero + i).wrapping_sub($from); 8 + (64 - (d >> ((d & 3 == 0) as usize * 3)).leading_zeros() as i32) }} }
        take!((zero + i).wrapping_sub(w.r[0]), i >= w.r[0], 2, 8);
        take!((zero + i).wrapping_sub(w.r[1]), i >= w.r[1], 2, 9);
        take!(q.0, q.0 < i, 3, cost!(q.0));
        take!(q.1, q.1 < i, 3, cost!(q.1));
        if len == 16 { let (p, most) = (at(place), room(place, i)); while len < most { let m = (((p.add(len) as *const u128).read_unaligned() ^ (s.add(i + len) as *const u128).read_unaligned()).trailing_zeros() / 8) as usize; len += m; if m < 16 { break; } } len = len.min(most); g += (len as i32 - 16) * 8; }
        (len, zero + i - place, g)
    }}; }
    'page: loop {
        // nothing begins at most places
        let q = loop {
            if i >= stop {
                if i + 4 > PAGE { break 'page; }
                // what is hardly smaller after a quarter does not get much better
                let n = w.size() + i - from;
                if n > most || !OWN && n * PAGE > (most + PAGE / 14) * i { return None; }
                stop = (stop + PAGE / 4).min(PAGE - 3);
                continue;
            }
            let v = r32(s, i);
            let q = seen!(v, i);
            let (a, b) = ((zero + i).wrapping_sub(w.r[0]), (zero + i).wrapping_sub(w.r[1]));
            let (a, b) = if OWN { (a, b) } else { (if i >= w.r[0] { a } else { i }, if i >= w.r[1] { b } else { i }) };
            let two = |q: usize, v: u32| r32(at(q), 0) as u16 == v as u16 && (OWN || q < i);
            if two(a, v) | two(b, v) | (r32(at(q.0), 0) == v && (OWN || q.0 < i)) | (r32(at(q.1), 0) << 8 == v << 8 && (OWN || q.1 < i)) { break q; }
            i += 1;
        };
        let (mut len, mut dist, g) = best!(i, q);
        if g <= 0 { i += 1; continue; }
        // a better one may begin right after this
        if len < 16 && i + 5 <= PAGE { let q = seen!(r32(s, i + 1), i + 1); let (l, d, h) = best!(i + 1, q); if h > g { i += 1; (len, dist) = (l, d); } }
        let n = w.seq(from, i, len, dist, tap);
        let e = i + n;
        if n > 0 {
            // words inside of the copy and its last places may start copies as well (of a long one the first and the last)
            let mut k = (i | 3) + 1;
            if k + 16 < e { seen!(r32(s, k), k); k = (e - 9) & !3; }
            while k + 4 <= e { seen!(r32(s, k), k); k += 4; }
            k = e.saturating_sub(3).max(i + 1);
            while k < e && k + 4 <= PAGE { seen!(r32(s, k), k); k += 1; }
        }
        from = e;
        // (the next place may be in the table already)
        i = if n > 0 { e } else { i + 2 };
    }
    while from < PAGE { let to = PAGE.min(from + LITS); tap(to - from, NONE, 0, 0); w.run(&mut from, to); }
    w.end(most, OWN)
}
/// Was it packed here?
///
/// # Safety
/// `s` comes from one of the ways to pack a page alone.
#[inline(always)]
pub unsafe fn ours(s: *const u8) -> bool { (s as *const u16).read_unaligned() >> 14 == 3 }
/// Does it need the dictionary?
///
/// # Safety
/// `ours(s)`
#[inline(always)]
pub unsafe fn owns(s: *const u8) -> bool { (s as *const u16).add(1).read_unaligned() & OWN != 0 }
/// The page at `s`. If it needs the dictionary that has to be right before `o`. Up to SLACK bytes behind both may be touched.
///
/// # Safety
/// `ours(s)`
pub unsafe fn unpack(s: *const u8, o: *mut u8) { open(&READ[owns(s) as usize], s, o) }
/// # Safety
/// As for `unpack`
pub unsafe fn open(t: &[u32; 256], s: *const u8, o: *mut u8) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("bmi2") && is_x86_feature_detected!("ssse3") { return quick(t, s, o); }
    copies::<false>(t, s, o)
}
/// For tools that look for better ones
pub fn read(set: &[u32; 256]) -> [u32; 256] { reading(set) }
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi2,ssse3")]
unsafe fn quick(t: &[u32; 256], s: *const u8, o: *mut u8) { copies::<true>(t, s, o) }
/// For a distance below 16: where each of the next 16 bytes is in those from there on; and how many of them are a whole number of times that distance
#[repr(align(64))]
struct Again([[u8; 16]; 17], [u8; 17]);
static AGAIN: Again = { let mut s = Again([[0; 16]; 17], [16; 17]); let mut d = 1; while d < 17 { let mut i = 0; while i < 16 { s.0[d][i] = (i % d) as u8; i += 1; } s.1[d] = (16 / d * d) as u8; d += 1; } s };
#[inline(always)]
unsafe fn copies<const FAST: bool>(t: &[u32; 256], s: *const u8, o: *mut u8) {
    let copy = |from: *const u8, to: *mut u8| (to as *mut u128).write_unaligned((from as *const u128).read_unaligned());
    let mut lit = s.add(((s as *const u16).read_unaligned() & !MARK) as usize);
    let head = (s as *const u16).add(1).read_unaligned();
    let mut p = s.add((head & !OWN) as usize);
    let mut b = s.add(4);
    let (mut w, mut have) = (0u64, 0u32);
    let (mut d, e) = (o, o.add(PAGE));
    // The last distance and the one before: 8 and 4 at first. Literals without a copy read from the last one, too, and without a dictionary there may be no memory before the
    // page: 0 and 0 then
    let own = (head & OWN) as usize;
    let (mut r, mut before) = (own >> 12, own >> 13);
    while d < e {
        // now there are at least 56, and a sequence takes up to 25
        w |= r64(p, 0) << have;
        p = p.add((63 - have as usize) >> 3);
        have |= 56;
        let x = t[*b as usize];
        b = b.add(1);
        let (all, far) = (x & 31, x >> 5 & 31);
        copy(lit, d);
        let l = (x >> 10 & 31) as usize;
        lit = lit.add(l);
        d = d.add(l);
        let v = w & ((1 << all) - 1);
        let n = (x >> 15 & 31) as usize + ((v >> far) as usize) * 8;
        let new = ((((v & ((1 << far) - 1)) as usize + 1) << ((x >> 20 & 1) * 3)) as usize).wrapping_sub((x >> 19 & 4) as usize);
        w >>= all;
        have -= all;
        let (last, second) = (x & 1 << 22 != 0, x & 1 << 23 != 0);
        let old = r;
        r = if last { old } else if second { before } else { new };
        before = if last { before } else { old };
        let from = d.sub(r) as *const u8;
        #[cfg(test)]
        assert!(from as usize >= o as usize - if own != 0 { DICT } else { 0 }, "reads {} bytes before the page", o as usize - from as usize);
        #[cfg(target_arch = "x86_64")]
        if FAST {
            use std::arch::x86_64::*;
            _mm_storeu_si128(d as *mut __m128i, _mm_shuffle_epi8(_mm_loadu_si128(from as *const __m128i), _mm_loadu_si128(AGAIN.0.as_ptr().add(r.min(16)) as *const __m128i)));
        }
        if !FAST { if r >= 16 { copy(from, d); } else { let mut k = 0; while k < 16 { *d.add(k) = *from.add(k); k += 1; } } }
        if n > 16 {
            // 16 bytes are right by now. What repeats after r does so after that many, too
            let step = *AGAIN.1.as_ptr().add(r.min(16)) as usize;
            let back = if r >= 16 { r } else { step };
            let mut k = step;
            while k < n { copy(d.add(k).sub(back), d.add(k)); k += step; }
        }
        d = d.add(n);
    }
}

#[cfg(test)]
mod tests {
    use super::super::heap;
    use super::*;
    /// Rows, text, zeros and noise, with a dictionary that has some of it and without: back the same, with and without the instructions of newer processors
    #[test]
    fn there_and_back() {
        let mut x = 88172645463325252u64;
        let mut rnd = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 11) as usize % n };
        let mut own: Box<Own> = unsafe { Box::new_zeroed().assume_init() };
        let mut o = vec![0u8; PAGE * 3];
        for round in 0..6000 {
            if round % 500 == 0 {
                let mut g: Box<heap::Gather> = unsafe { Box::new_zeroed().assume_init() };
                for p in 0..40 { let row: Vec<u8> = (0..1 + rnd(90)).map(|_| rnd(256) as u8).collect(); for i in 0..PAGE { g.pages[p][i] = if rnd(40) == 0 { rnd(4) as u8 } else { row[i % row.len()] }; } }
                heap::gather(&mut g, 40, &mut own);
            }
            let mut p = vec![0u8; PAGE];
            let mut i = 0;
            while i < PAGE {
                let n = 1 + if rnd(9) == 0 { rnd(PAGE) } else { rnd(60) };
                let (what, from) = (rnd(5), rnd(DICT));
                for k in i..(i + n).min(PAGE) { p[k] = match what { 0 => 0, 1 if k > 0 => p[k - 1 - rnd(k.min(2))], 2 if i > 0 => p[k - i.min(8)], 3 => unsafe { *own.dict().add((from + k) % DICT) }, _ => rnd(256) as u8 }; }
                i += n;
            }
            p.resize(PAGE + SLACK, 0x77);
            for with in [false, true] { unsafe {
                let l = pack(with.then_some(&*own), p.as_ptr(), o.as_mut_ptr(), PAGE * 3 / 2).unwrap();
                assert!(ours(o.as_ptr()) && owns(o.as_ptr()) == with);
                o[l..].fill(0xa5);
                for plain in [false, true] {
                    let mut b = vec![0x5au8; PAGE + SLACK];
                    let to = if with { heap::page(&*own) as *mut u8 } else { b.as_mut_ptr() };
                    if plain { copies::<false>(&READ[with as usize], o.as_ptr(), to); } else { unpack(o.as_ptr(), to); }
                    let back = std::slice::from_raw_parts(to, PAGE);
                    assert!(back == &p[..PAGE], "round {round}, dictionary {with}, plain {plain}: differs at {:?}", (0..PAGE).find(|i| back[*i] != p[*i]));
                }
            } }
        }
    }
    /// What the tables say is what the bytes mean
    #[test]
    fn every_byte_means_what_it_says() {
        for (f, set) in FIND.iter().zip(&SETS) {
            assert!((1..=LITS).all(|n| f.run[n].1 > 0 && f.run[n].1 as usize <= n));
            for l in 0..=LITS { for r in 0..ROWS { for n in (2..=PAGE).filter(|n| *n < 90 || n % 97 == 0) {
                let (m, c) = f.longest(r, l, n);
                // (not one that is much shorter)
                if m == 0 { assert!(f.says[r][l] & 0x3fff & ((1 << (n.min(15) - 1)) - 1) == 0); continue; }
                let ((kind, bits), (lits, k, b, len)) = (kind(r), parts(set[f.byte(r, l, c) as usize]));
                let (at, x) = span(len);
                assert!(m <= n && lits == l && len == c && (k == kind && b >= bits || k == ANY && kind < ANY && b >= bits + 3) && m >= at && (m - at) % 8 == 0 && (m - at) / 8 < 1 << x, "{l} {kind} {bits} {n} {m}");
            } } }
        }
        for d in 1..=DICT + PAGE { let (k, v, b) = far(d); assert!(v < 1 << b && kind(row(k, b)) == (k, b) && match k { EIGHT => (v + 1) * 8, FOUR => v * 8 + 4, _ => v + 1 } == d, "{d}"); }
    }
}
