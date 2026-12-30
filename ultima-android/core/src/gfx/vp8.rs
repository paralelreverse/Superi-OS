// Parts follow libwebp (BSD-3-Clause) and image-webp (Apache-2.0), see NOTICE
//! Lossy WebP: a single key frame of VP8 (RFC 6386), line by line. Never more than a band of 24 lines is there, apart from what the caller keeps. The pixels are those
//! of libwebp, which Android has: its way to make the colours as fine as the brightness, and its rounding.
//! Pictures with transparency, without loss, or that move are left to `image-webp`.
use super::vp8tab::*;

/// Where the frame is in a WebP that has nothing but such a picture: neither transparency nor movement
pub fn find(d: &[u8]) -> Option<&[u8]> {
    if d.len() < 30 || &d[..4] != b"RIFF" || &d[8..12] != b"WEBP" { return None; }
    let mut o = 12;
    while let Some(h) = d.get(o..o + 8) {
        let n = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        match &h[..4] {
            b"VP8 " => return d.get(o + 8..(o + 8).checked_add(n)?),
            b"VP8X" if d.get(o + 8)? & 0x12 != 0 => return None,
            b"VP8L" | b"ALPH" | b"ANMF" | b"ANIM" => return None,
            _ => {}
        }
        o = (o + 8).checked_add(n)?.checked_add(n & 1)?;
    }
    None
}

// ---- bits ----
/// The arithmetic decoder. `v` has 8 + `n` bits that count, and with `n` below 0 some are missing
#[derive(Clone, Copy)]
struct Bits<'a> { d: &'a [u8], at: usize, v: u64, r: u32, n: i32, /* somebody has read behind the end */ over: bool }
impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Bits<'a> { Bits { d, at: 0, v: 0, r: 255, n: -8, over: false } }
    /// (By value: then what is read from it may stay in registers)
    #[cold]
    #[inline(never)]
    fn more(mut self) -> Bits<'a> {
        if let Some(b) = self.d.get(self.at..self.at + 8) {
            self.v = self.v << 48 | u64::from_be_bytes(b.try_into().unwrap()) >> 16;
            self.at += 6;
            self.n += 48;
            return self;
        }
        // one byte too many is nothing unusual (libwebp lets that pass, too)
        self.over |= self.at > self.d.len();
        self.v = self.v << 8 | *self.d.get(self.at).unwrap_or(&0) as u64;
        self.at += 1;
        self.n += 8;
        self
    }
    #[inline(always)]
    fn bit(&mut self, p: u8) -> bool {
        if self.n < 0 { *self = self.more(); }
        let s = 1 + ((self.r - 1) * p as u32 >> 8);
        let big = (s as u64) << self.n;
        let one = self.v >= big;
        let r = if one { self.v -= big; self.r - s } else { s };
        let k = r.leading_zeros() - 24;
        self.r = r << k;
        self.n -= k as i32;
        one
    }
    /// The same for a bit that is a number and that nobody can guess: without a jump
    #[inline(always)]
    fn digit(&mut self, p: u8) -> i32 {
        if self.n < 0 { *self = self.more(); }
        let s = 1 + ((self.r - 1) * p as u32 >> 8);
        let big = (s as u64) << self.n;
        let one = (self.v >= big) as u32;
        self.v -= big & (one as u64).wrapping_neg();
        let r = s ^ (s ^ (self.r - s)) & one.wrapping_neg();
        let k = r.leading_zeros() - 24;
        self.r = r << k;
        self.n -= k as i32;
        one as i32
    }
    fn flag(&mut self) -> bool { self.bit(128) }
    fn num(&mut self, n: u32) -> i32 { (0..n).fold(0, |v, _| v << 1 | self.flag() as i32) }
    fn signed(&mut self, n: u32) -> i32 { let v = self.num(n); if self.flag() { -v } else { v } }
    fn maybe(&mut self, n: u32) -> i32 { if self.flag() { self.signed(n) } else { 0 } }
}
type Probs = [[[u8; 11]; 3]; 8];
const BAND: [u8; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];
const ZIG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const CAT: [&[u8]; 4] = [&[173, 148, 140], &[176, 155, 140, 135], &[180, 157, 141, 134, 130], &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]];
/// The coefficients of a block from number `n` on; behind the last one that was told
#[inline(always)]
fn block(at: &mut Bits, pr: &Probs, near: u8, n: usize, q: [i16; 2], o: &mut [i16; 16]) -> usize { let mut b = *at; let r = block_(&mut b, pr, near, n, q, o); *at = b; r }
#[inline(always)]
fn block_(b: &mut Bits, pr: &Probs, near: u8, mut n: usize, q: [i16; 2], o: &mut [i16; 16]) -> usize {
    let mut p = &pr[BAND[n] as usize][near as usize];
    while n < 16 {
        if !b.bit(p[0]) { return n; }
        while !b.bit(p[1]) { n += 1; if n == 16 { return 16; } p = &pr[BAND[n] as usize][0]; }
        let (v, next) = if !b.bit(p[2]) { (1, 1) } else { (large(b, p), 2) };
        let less = -b.digit(128);
        let v = (v ^ less) - less;
        o[ZIG[n] as usize] = (v * q[(n > 0) as usize] as i32) as i16;
        n += 1;
        p = &pr[BAND[n] as usize][next];
    }
    16
}
#[inline(always)]
fn large(b: &mut Bits, p: &[u8; 11]) -> i32 {
    if !b.bit(p[3]) { return if !b.bit(p[4]) { 2 } else { 3 + b.digit(p[5]) }; }
    if !b.bit(p[6]) { return if !b.bit(p[7]) { 5 + b.digit(159) } else { let k = b.digit(165); 7 + 2 * k + b.digit(145) }; }
    let k = b.bit(p[8]) as usize;
    let k = 2 * k + b.bit(p[9 + k]) as usize;
    CAT[k].iter().fold(0, |v, t| 2 * v + b.digit(*t)) + 3 + (8 << k)
}

// ---- samples ----
#[inline(always)] fn clip(v: i32) -> u8 { v.clamp(0, 255) as u8 }
/// The differences that these coefficients stand for, added to what is there
fn add(d: &mut [u8], o: usize, st: usize, c: &[i16; 16], plain: bool) {
    #[cfg(target_arch = "x86_64")]
    if !plain { return unsafe { x86::add(&mut d[o..o + 3 * st + 4], st, c) }; }
    let _ = plain;
    let (one, two) = (|v: i32| v + (v * 20091 >> 16), |v: i32| v * 35468 >> 16);
    let turn = |v: [i32; 4], r: i32| { let (a, b) = (v[0] + v[2] + r, v[0] - v[2] + r); let (c, d) = (two(v[1]) - one(v[3]), one(v[1]) + two(v[3])); [a + d, b + c, b - c, a - d] };
    let t: [[i32; 4]; 4] = std::array::from_fn(|x| turn(std::array::from_fn(|y| c[y * 4 + x] as i32), 0));
    for y in 0..4 { let r = turn(std::array::from_fn(|x| t[x][y]), 4); for (p, r) in d[o + y * st..][..4].iter_mut().zip(r) { *p = clip(*p as i32 + (r >> 3)); } }
}
/// The same if there is only the first one
fn add_one(d: &mut [u8], o: usize, st: usize, c: i16) { let v = (c as i32 + 4) >> 3; for y in 0..4 { for p in &mut d[o + y * st..][..4] { *p = clip(*p as i32 + v); } } }
/// The first ones of 16 blocks, which have been told together
fn firsts(c: &[i16; 16]) -> [i16; 16] {
    let t: [[i32; 4]; 4] = std::array::from_fn(|x| { let v = |y: usize| c[y * 4 + x] as i32; let (a, b, c, d) = (v(0) + v(3), v(1) + v(2), v(1) - v(2), v(0) - v(3)); [a + b, c + d, a - b, d - c] });
    let mut o = [0; 16];
    for y in 0..4 { let (a, b, c, d) = (t[0][y] + t[3][y] + 3, t[1][y] + t[2][y], t[1][y] - t[2][y], t[0][y] - t[3][y] + 3); for (o, v) in o[y * 4..][..4].iter_mut().zip([a + b, c + d, a - b, d - c]) { *o = (v >> 3) as i16; } }
    o
}
/// All of a macroblock (N = 16), or one colour of it (8)
fn guess<const N: usize>(d: &mut [u8], o: usize, st: usize, mode: u8, up: bool, left: bool) {
    let line: [u8; N] = d[o - st..][..N].try_into().unwrap();
    match mode {
        V => for y in 0..N { d[o + y * st..][..N].copy_from_slice(&line); },
        H => for y in 0..N { let v = d[o + y * st - 1]; d[o + y * st..][..N].fill(v); },
        TM => { let c = d[o - st - 1] as i16; for y in 0..N { let k = d[o + y * st - 1] as i16 - c; for (p, a) in d[o + y * st..][..N].iter_mut().zip(line) { *p = (a as i16 + k).clamp(0, 255) as u8; } } }
        _ => {
            let (a, l): (u32, u32) = (line.iter().map(|v| *v as u32).sum(), (0..N).map(|y| d[o + y * st - 1] as u32).sum());
            let n = N as u32;
            let v = match (up, left) { (true, true) => (a + l + n) / (2 * n), (true, false) => (a + n / 2) / n, (false, true) => (l + n / 2) / n, _ => 128 };
            for y in 0..N { d[o + y * st..][..N].fill(v as u8); }
        }
    }
}
const DC_: u8 = 0; const TM: u8 = 1; const V: u8 = 2; const H: u8 = 3;
/// One block of 4 x 4. `e`: the edge from the lowest one at the left up to the corner (4), and from there to the right
fn small(d: &mut [u8], o: usize, st: usize, mode: u8, e: &[u8; 13]) {
    let two = |i: usize| ((e[i] as u32 + e[i + 1] as u32 + 1) >> 1) as u8;
    // around i, and each end once more
    let three = |i: usize| ((e[i.saturating_sub(1)] as u32 + 2 * e[i] as u32 + e[(i + 1).min(12)] as u32 + 2) >> 2) as u8;
    let mut put = |f: &dyn Fn(usize, usize) -> u8| for y in 0..4 { let r: [u8; 4] = std::array::from_fn(|x| f(x, y)); d[o + y * st..][..4].copy_from_slice(&r); };
    match mode {
        DC_ => { let v = (e[..4].iter().chain(&e[5..9]).map(|v| *v as u32).sum::<u32>() + 4 >> 3) as u8; put(&|_, _| v) }
        TM => put(&|x, y| clip(e[5 + x] as i32 + e[3 - y] as i32 - e[4] as i32)),
        V => { let r: [u8; 4] = std::array::from_fn(|x| three(5 + x)); put(&|x, _| r[x]) }
        H => { let r: [u8; 4] = std::array::from_fn(|y| three(3 - y)); put(&|_, y| r[y]) }
        // down to the left, down to the right
        4 => { let r: [u8; 7] = std::array::from_fn(|k| three(6 + k)); put(&|x, y| r[x + y]) }
        5 => { let r: [u8; 7] = std::array::from_fn(|k| three(1 + k)); put(&|x, y| r[3 + x - y]) }
        // steeper ones to the right and to the left
        6 => put(&|x, y| match (x, y) { (0, 3) => three(2), (0, 2) => three(3), _ => { let k = x + 4 - y / 2; if y & 1 == 0 { two(k) } else { three(k) } } }),
        7 => put(&|x, y| match (x, y) { (3, 2) => three(10), (3, 3) => three(11), _ => { let k = 5 + x + y / 2; if y & 1 == 0 { two(k) } else { three(k + 1) } } }),
        // flatter ones down and up
        8 => put(&|x, y| match (x, y) { (2, 0) => three(5), (3, 0) => three(6), _ => { let k = 3 + x / 2 - y; if x & 1 == 0 { two(k) } else { three(k + 1) } } }),
        _ => put(&|x, y| { let k = x + 2 * y; if k > 5 { e[0] } else if k == 5 { three(0) } else if x & 1 == 0 { two(2 - k / 2) } else { three(2 - k / 2) } }),
    }
}

// ---- the filter over the edges ----
/// How strong it is: at the edge of a macroblock, at one inside of it, between neighbours, and from which step on it is one of the picture
#[derive(Clone, Copy, Default)]
struct Force { whole: u8, part: u8, near: u8, step: u8 }
/// One place where two blocks meet: four samples on each side, `s` apart. What `x86` does with sixteen at once
fn meet(d: &mut [u8], o: usize, s: usize, e: u8, f: Force, whole: bool, simple: bool) {
    let p: [i32; 8] = std::array::from_fn(|k| if simple && !(2..6).contains(&k) { 0 } else { d[o + k * s - 4 * s] as i32 });
    let far = |a: usize, b: usize| (p[a] - p[b]).abs();
    if far(3, 4) * 2 + far(2, 5) / 2 > e as i32 { return; }
    let c = |v: i32| v.clamp(-128, 127);
    let mut put = |k: usize, v: i32| d[o + k * s - 4 * s] = clip(p[k] + v);
    let step = simple || far(2, 3) > f.step as i32 || far(5, 4) > f.step as i32;
    if !simple && [(0, 1), (1, 2), (2, 3), (4, 5), (5, 6), (6, 7)].iter().any(|(a, b)| far(*a, *b) > f.near as i32) { return; }
    let w = c(if whole || step { c(p[2] - p[5]) } else { 0 } + 3 * (p[4] - p[3]));
    if whole && !step { for (k, m) in [27, 18, 9].into_iter().enumerate() { let a = m * w + 63 >> 7; put(4 + k, -a); put(3 - k, a); } return; }
    let a = c(w + 4) >> 3;
    put(4, -a);
    put(3, c(w + 3) >> 3);
    if !step { let a = a + 1 >> 1; put(5, -a); put(2, a); }
}

// ---- the frame ----
#[derive(Clone, Copy, Default)]
struct Segment { /* steps of the quantizer: brightness, its firsts, colours */ q: [[i16; 2]; 3], /* without and with blocks that are guessed one by one */ f: [Force; 2] }
/// A plane: 8 lines that are not done yet, and those of the macroblocks that are at work; 16 samples more at each side. `up`: the lowest line above them as it was before the filter
struct Plane { d: Vec<u8>, st: usize, n: usize, up: Vec<u8> }
impl Plane {
    fn new(across: usize, n: usize) -> Plane { let st = across * n + 32; Plane { d: vec![0; st * (n + 8)], st, n, up: vec![127; st] } }
    fn at(&self, x: usize) -> usize { 8 * self.st + 16 + x * self.n }
    fn line(&self, y: usize) -> &[u8] { &self.d[y * self.st + 16..][..self.st - 16] }
    fn swap(&mut self) { let l = 7 * self.st; self.d[l..l + self.st].swap_with_slice(&mut self.up); }
    /// A row begins: what is outside of the picture has its own numbers
    fn begin(&mut self, first: bool) {
        let (st, e) = (self.st, self.st - 16);
        if !first { self.up[15] = 129; let v = self.up[e - 1]; self.up[e..e + 4].fill(v); }
        self.swap();
        for y in 8..8 + self.n { self.d[y * st + 15] = 129; }
    }
    /// All of it is guessed, nothing is filtered.
    fn end(&mut self) { self.swap(); let l = (7 + self.n) * self.st; self.up.copy_from_slice(&self.d[l..l + self.st]); }
    fn on(&mut self) { let l = self.n * self.st; self.d.copy_within(l.., 0); }
}
/// Each line of the picture goes to `line`, from the top on. None: it is broken, or not all there. `plain`: without instructions of this processor
pub fn decode(d: &[u8], plain: bool, line: &mut dyn FnMut(&[u32])) -> Option<()> {
    let h = d.get(..10)?;
    let first = (h[0] as usize | (h[1] as usize) << 8 | (h[2] as usize) << 16) >> 5;
    if h[0] & 1 != 0 || h[3..6] != [0x9d, 1, 0x2a] { return None; }
    let (w, h) = ((h[6] as usize | (h[7] as usize) << 8) & 0x3fff, (h[8] as usize | (h[9] as usize) << 8) & 0x3fff);
    if w == 0 || h == 0 { return None; }
    let (across, down) = (w.div_ceil(16), h.div_ceil(16));
    let mut b = Bits::new(d.get(10..10 + first)?);
    if b.flag() { return None; }
    b.flag();
    // parts of the picture with other steps
    let (parts, mut map, mut delta, mut sq, mut sf, mut ps) = (b.flag(), false, false, [0; 4], [0; 4], [255; 3]);
    if parts {
        map = b.flag();
        if b.flag() { delta = !b.flag(); for v in &mut sq { *v = b.maybe(7); } for v in &mut sf { *v = b.maybe(6); } }
        if map { for p in &mut ps { if b.flag() { *p = b.num(8) as u8; } } }
    }
    let (simple, level, sharp) = (b.flag(), b.num(6), b.num(3));
    let mut change = [0; 2];
    if b.flag() && b.flag() { let v: [i32; 8] = std::array::from_fn(|_| b.maybe(6)); change = [v[0], v[4]]; }
    // where the coefficients of each row are
    let n = 1usize << b.num(2);
    let mut at = 10 + first + 3 * (n - 1);
    let mut rows = Vec::with_capacity(n);
    for k in 0..n {
        let l = if k + 1 < n { let s = d.get(10 + first + 3 * k..)?.get(..3)?; s[0] as usize | (s[1] as usize) << 8 | (s[2] as usize) << 16 } else { d.len().checked_sub(at)? };
        rows.push(Bits::new(d.get(at..at + l)?));
        at += l;
    }
    let base = b.num(7);
    let more: [i32; 5] = std::array::from_fn(|_| b.maybe(4));
    let seg: [Segment; 4] = std::array::from_fn(|k| {
        let of = |own: i32, all: i32| if !parts { all } else if delta { all + own } else { own };
        let q = of(sq[k], base);
        let (dc, ac) = (|k: usize| DC[(q + more[k]).clamp(0, 127) as usize], |v: i32| AC[(q + v).clamp(0, 127) as usize]);
        let f = [false, true].map(|small| {
            let l = of(sf[k], level).clamp(0, 63) + change[0] + if small { change[1] } else { 0 };
            let l = l.clamp(0, 63);
            if level == 0 || l == 0 { return Force::default(); }
            let near = if sharp > 0 { (l >> if sharp > 4 { 2 } else { 1 }).min(9 - sharp) } else { l }.max(1);
            Force { whole: (2 * (l + 2) + near) as u8, part: (2 * l + near) as u8, near: near as u8, step: if l >= 40 { 2 } else { (l >= 15) as u8 } }
        });
        Segment { q: [[dc(0), ac(0)], [dc(1) * 2, (ac(more[2]) as i32 * 155 / 100).max(8) as i16], [dc(3).min(132), ac(more[4])]], f }
    });
    b.flag();
    let mut pr = COEFFS;
    for (p, c) in pr.as_flattened_mut().as_flattened_mut().as_flattened_mut().iter_mut().zip(CHANGE.as_flattened().as_flattened().as_flattened()) { if b.bit(*c) { *p = b.num(8) as u8; } }
    let skip = if b.flag() { Some(b.num(8) as u8) } else { None };
    if b.over { return None; }

    let mut pl = [Plane::new(across, 16), Plane::new(across, 8), Plane::new(across, 8)];
    // what the ones above had: how their blocks were guessed, and which of them had coefficients (the firsts, 4 of brightness, 2 and 2 of colour)
    let mut above = vec![([DC_; 4], [0u8; 9]); across];
    let mut force = vec![(Force::default(), false); across];
    let mut c = [[0i16; 16]; 24];
    let mut ink = Ink::new(w, plain);
    for my in 0..down {
        let r = &mut rows[my % n];
        let (mut lm, mut ln) = ([DC_; 4], [0u8; 9]);
        for p in &mut pl { p.begin(my == 0); }
        for mx in 0..across {
            let (um, un) = &mut above[mx];
            let s = if !map { 0 } else if !b.bit(ps[0]) { b.bit(ps[1]) as usize } else { 2 + b.bit(ps[2]) as usize };
            let none = skip.is_some_and(|p| b.bit(p));
            // how it is guessed
            let small_ones = !b.bit(145);
            let (mut mode, mut modes) = (0, [0u8; 16]);
            if small_ones {
                for y in 0..4 { for x in 0..4 { let m = way(&mut b, &MODES[um[x] as usize][lm[y] as usize]); (um[x], lm[y], modes[y * 4 + x]) = (m, m, m); } }
            } else {
                mode = if b.bit(156) { if b.bit(128) { TM } else { H } } else if b.bit(163) { V } else { DC_ };
                (*um, lm) = ([mode; 4], [mode; 4]);
            }
            let tint = if !b.bit(142) { DC_ } else if !b.bit(114) { V } else if b.bit(183) { TM } else { H };
            // what is different from that: for each block nothing (0), the first one only (1), or more
            let mut has = [0u8; 24];
            let q = &seg[s].q;
            if none {
                let (u, l) = (un[0], ln[0]);
                (*un, ln) = ([0; 9], [0; 9]);
                if small_ones { (un[0], ln[0]) = (u, l); }
            } else {
                let (mut from, mut kind) = (0, 3);
                if !small_ones {
                    let mut f = [0; 16];
                    let k = (block(r, &pr[1], un[0] + ln[0], 0, q[1], &mut f) > 0) as u8;
                    (un[0], ln[0]) = (k, k);
                    if k != 0 { for (k, v) in firsts(&f).into_iter().enumerate() { if v != 0 { c[k][0] = v; has[k] = 1; } } }
                    (from, kind) = (1, 0);
                }
                let mut one = |k: usize, u: &mut u8, l: &mut u8, from: usize, kind: usize, q| { let e = block(r, &pr[kind], *u + *l, from, q, &mut c[k]); let k = (e > from) as u8; (*u, *l) = (k, k); e };
                for k in 0..16 { if one(k, &mut un[1 + k % 4], &mut ln[1 + k / 4], from, kind, q[0]) > from { has[k] = 2; } }
                for k in 16..24 { let (x, y) = (5 + (k - 16) / 4 * 2 + k % 2, 5 + (k - 16) / 4 * 2 + k % 4 / 2); match one(k, &mut un[x], &mut ln[y], 0, 2, q[2]) { 0 => {} 1 => has[k] = 1, _ => has[k] = 2 } }
            }
            let mut differ = |p: &mut Plane, o: usize, k: usize| match has[k] { 0 => {} 1 => { add_one(&mut p.d, o, p.st, c[k][0]); c[k][0] = 0; } _ => { add(&mut p.d, o, p.st, &c[k], plain); c[k] = [0; 16]; } };
            let p = &mut pl[0];
            let (o, st) = (p.at(mx), p.st);
            if small_ones {
                // the four to the right above are those of the macroblock above in all rows
                let right: [u8; 4] = p.d[o - st + 16..][..4].try_into().unwrap();
                for k in 0..16 {
                    let o = o + k / 4 * 4 * st + k % 4 * 4;
                    let mut e = [0; 13];
                    for y in 0..4 { e[3 - y] = p.d[o + y * st - 1]; }
                    e[4..].copy_from_slice(&p.d[o - st - 1..][..9]);
                    if k % 4 == 3 { e[9..].copy_from_slice(&right); }
                    small(&mut p.d, o, st, modes[k], &e);
                    differ(p, o, k);
                }
            } else {
                guess::<16>(&mut p.d, o, st, mode, my > 0, mx > 0);
                for k in 0..16 { differ(p, o + k / 4 * 4 * st + k % 4 * 4, k); }
            }
            for i in 0..2 {
                let p = &mut pl[1 + i];
                let (o, st) = (p.at(mx), p.st);
                guess::<8>(&mut p.d, o, st, tint, my > 0, mx > 0);
                for k in 0..4 { differ(p, o + k / 2 * 4 * st + k % 2 * 4, 16 + i * 4 + k); }
            }
            force[mx] = (seg[s].f[small_ones as usize], small_ones || has != [0; 24]);
        }
        if b.over || r.over { return None; }
        for p in &mut pl { p.end(); }
        if level > 0 { for (mx, (f, inside)) in force.iter().enumerate() { if f.whole > 0 { edges(&mut pl, mx, my, *f, *inside, simple, plain); } } }
        // lines that nothing changes any more, and the colours of the line below are there, too
        let (from, to) = (if my == 0 { 0 } else { my * 16 - 7 }, if my + 1 == down { h } else { my * 16 + 9 });
        for y in from..to {
            let near = y / 2;
            let far = if y == 0 || y + 1 == h && y & 1 == 1 { near } else if y & 1 == 1 { near + 1 } else { near - 1 };
            let c = |p: usize, y: usize| pl[p].line(y + 8 - my * 8);
            line(ink.line(pl[0].line(y + 8 - my * 16), [c(1, near), c(1, far)], [c(2, near), c(2, far)]));
        }
        for p in &mut pl { p.on(); }
    }
    Some(())
}
/// The way in which a block of 4 x 4 is guessed (11.2)
fn way(b: &mut Bits, p: &[u8; 9]) -> u8 {
    if !b.bit(p[0]) { return DC_; }
    if !b.bit(p[1]) { return TM; }
    if !b.bit(p[2]) { return V; }
    if !b.bit(p[3]) { return if !b.bit(p[4]) { H } else if !b.bit(p[5]) { 5 } else { 6 }; }
    if !b.bit(p[6]) { 4 } else if !b.bit(p[7]) { 7 } else if !b.bit(p[8]) { 8 } else { 9 }
}
/// All edges of a macroblock: at its left and inside, then above and inside
fn edges(pl: &mut [Plane; 3], mx: usize, my: usize, f: Force, inside: bool, simple: bool, plain: bool) {
    #[cfg(target_arch = "x86_64")]
    if !plain {
        let at = |p: &mut Plane| { let o = p.at(mx); assert!(o + (p.n - 1) * p.st + 16 <= p.d.len()); (unsafe { p.d.as_mut_ptr().add(o) }, p.st) };
        let [y, u, v] = pl;
        return unsafe { x86::edges(at(y), at(u), at(v), mx > 0, my > 0, f, inside, simple) };
    }
    let _ = plain;
    for (i, p) in pl.iter_mut().enumerate() {
        if simple && i > 0 { break; }
        let (o, st, n) = (p.at(mx), p.st, p.n);
        for (there, along, across) in [(mx > 0, st, 1), (my > 0, 1, st)] {
            if there { for k in 0..n { meet(&mut p.d, o + k * along, across, f.whole, f, true, simple); } }
            if inside { for e in (4..n).step_by(4) { for k in 0..n { meet(&mut p.d, o + e * across + k * along, across, f.part, f, false, simple); } } }
        }
    }
}

// ---- colours ----
struct Ink { w: usize, plain: bool, sum: Vec<u16>, c: [Vec<u8>; 2], out: Vec<u32> }
impl Ink {
    fn new(w: usize, plain: bool) -> Ink { Ink { w, plain, sum: vec![0; w / 2 + 3], c: [vec![0; w + 2], vec![0; w + 2]], out: vec![0; w] } }
    /// A line of the picture from its brightness and the two lines of each colour that are nearest to it
    fn line(&mut self, y: &[u8], u: [&[u8]; 2], v: [&[u8]; 2]) -> &[u32] {
        let n = self.w.div_ceil(2);
        for ([near, far], o) in [u, v].into_iter().zip(&mut self.c) {
            // nine parts of the nearest one, three of the two beside it, one of the last: first across the lines, then along
            let s = &mut self.sum[..n + 2];
            for ((s, a), b) in s[1..=n].iter_mut().zip(&near[..n]).zip(&far[..n]) { *s = 3 * *a as u16 + *b as u16; }
            (s[0], s[n + 1]) = (s[1], s[n]);
            for ((o, a), b) in o.chunks_exact_mut(2).zip(&s[..n + 1]).zip(&s[1..]) { *o.first_chunk_mut().unwrap() = [(3 * a + b + 8 >> 4) as u8, (a + 3 * b + 8 >> 4) as u8]; }
        }
        // (the first of each pair belongs to the pixel before)
        let (y, u, v) = (&y[..self.w], &self.c[0][1..=self.w], &self.c[1][1..=self.w]);
        #[allow(unused_mut)]
        let mut k = 0;
        #[cfg(target_arch = "x86_64")]
        if !self.plain { k = unsafe { x86::colours(y, u, v, &mut self.out) }; }
        let _ = self.plain;
        for (((o, y), u), v) in self.out[k..].iter_mut().zip(&y[k..]).zip(&u[k..]).zip(&v[k..]) {
            let (y, u, v) = (*y as i32 * 19077 >> 8, *u as i32, *v as i32);
            let c = |v: i32| clip(v >> 6) as u32;
            *o = c(y + (v * 26149 >> 8) - 14234) | c(y - (u * 6419 >> 8) - (v * 13320 >> 8) + 8708) << 8 | c(y + (u * 33050 >> 8) - 17685) << 16 | 0xff00_0000;
        }
        &self.out
    }
}

/// The same with sixteen at once: SSE2, which every processor of this kind has
#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::Force;
    use std::arch::x86_64::*;
    type W = __m128i;
    /// `d` has the four lines of the block.
    pub unsafe fn add(d: &mut [u8], st: usize, c: &[i16; 16]) {
        assert!(d.len() >= 3 * st + 4);
        let (k1, k2) = (_mm_set1_epi16(20091), _mm_set1_epi16(-30068));
        let one = |v: W| _mm_add_epi16(v, _mm_mulhi_epi16(v, k1));
        let two = |v: W| _mm_add_epi16(v, _mm_mulhi_epi16(v, k2));
        let turn = |v: [W; 4]| {
            let (a, b) = (_mm_add_epi16(v[0], v[2]), _mm_sub_epi16(v[0], v[2]));
            let (c, d) = (_mm_sub_epi16(two(v[1]), one(v[3])), _mm_add_epi16(one(v[1]), two(v[3])));
            // lines become columns
            let (p, q) = (_mm_unpacklo_epi16(_mm_add_epi16(a, d), _mm_add_epi16(b, c)), _mm_unpacklo_epi16(_mm_sub_epi16(b, c), _mm_sub_epi16(a, d)));
            let (l, h) = (_mm_unpacklo_epi32(p, q), _mm_unpackhi_epi32(p, q));
            [l, _mm_srli_si128(l, 8), h, _mm_srli_si128(h, 8)]
        };
        let at = |k: usize| _mm_loadl_epi64(c.as_ptr().add(k * 4) as *const _);
        let mut t = turn([at(0), at(1), at(2), at(3)]);
        t[0] = _mm_add_epi16(t[0], _mm_set1_epi16(4));
        let z = _mm_setzero_si128();
        for (y, r) in turn(t).into_iter().enumerate() {
            let p = d.as_mut_ptr().add(y * st) as *mut i32;
            let v = _mm_add_epi16(_mm_unpacklo_epi8(_mm_cvtsi32_si128(p.read_unaligned()), z), _mm_srai_epi16(r, 3));
            p.write_unaligned(_mm_cvtsi128_si32(_mm_packus_epi16(v, v)));
        }
    }
    #[inline(always)] unsafe fn far(a: W, b: W) -> W { _mm_or_si128(_mm_subs_epu8(a, b), _mm_subs_epu8(b, a)) }
    #[inline(always)] unsafe fn most(a: W, m: u8) -> W { _mm_cmpeq_epi8(_mm_subs_epu8(a, _mm_set1_epi8(m as i8)), _mm_setzero_si128()) }
    /// Bytes with a sign, an eighth of them
    #[inline(always)] unsafe fn eighth(v: W) -> W { let s = _mm_set1_epi8(16); _mm_sub_epi8(_mm_xor_si128(_mm_and_si128(_mm_srli_epi16(v, 3), _mm_set1_epi8(31)), s), s) }
    /// Sixteen places of `meet`. False: nothing has changed
    #[inline(always)]
    unsafe fn meet(v: &mut [W; 8], e: u8, f: Force, whole: bool, simple: bool) -> bool {
        let close = far(v[3], v[4]);
        let mut m = most(_mm_adds_epu8(_mm_adds_epu8(close, close), _mm_and_si128(_mm_srli_epi16(far(v[2], v[5]), 1), _mm_set1_epi8(127))), e);
        let mut step = _mm_set1_epi8(-1);
        if !simple {
            let s = _mm_max_epu8(far(v[2], v[3]), far(v[5], v[4]));
            let all = _mm_max_epu8(_mm_max_epu8(s, _mm_max_epu8(far(v[0], v[1]), far(v[1], v[2]))), _mm_max_epu8(far(v[5], v[6]), far(v[6], v[7])));
            m = _mm_and_si128(m, most(all, f.near));
            step = _mm_xor_si128(step, most(s, f.step));
        }
        if _mm_movemask_epi8(m) == 0 { return false; }
        let sign = _mm_set1_epi8(-128);
        for v in &mut v[1..7] { *v = _mm_xor_si128(*v, sign); }
        let d = _mm_subs_epi8(v[4], v[3]);
        let mut w = _mm_subs_epi8(v[2], v[5]);
        if !whole { w = _mm_and_si128(w, step); }
        w = _mm_and_si128(_mm_adds_epi8(_mm_adds_epi8(_mm_adds_epi8(w, d), d), d), m);
        let hard = if whole { _mm_and_si128(w, step) } else { w };
        let a = eighth(_mm_adds_epi8(hard, _mm_set1_epi8(4)));
        v[4] = _mm_subs_epi8(v[4], a);
        v[3] = _mm_adds_epi8(v[3], eighth(_mm_adds_epi8(hard, _mm_set1_epi8(3))));
        if whole && !simple {
            let w = _mm_andnot_si128(step, w);
            let z = _mm_setzero_si128();
            let (l, h) = (_mm_srai_epi16(_mm_unpacklo_epi8(z, w), 8), _mm_srai_epi16(_mm_unpackhi_epi8(z, w), 8));
            for (k, m) in [27, 18, 9].into_iter().enumerate() {
                let part = |v: W| _mm_srai_epi16(_mm_add_epi16(_mm_mullo_epi16(v, _mm_set1_epi16(m)), _mm_set1_epi16(63)), 7);
                let a = _mm_packs_epi16(part(l), part(h));
                v[4 + k] = _mm_subs_epi8(v[4 + k], a);
                v[3 - k] = _mm_adds_epi8(v[3 - k], a);
            }
        } else if !simple {
            // half of it, rounded up: `a` is from -16 to 15
            let k = _mm_set1_epi8(64);
            let a = _mm_andnot_si128(step, _mm_sub_epi8(_mm_avg_epu8(_mm_add_epi8(a, sign), _mm_setzero_si128()), k));
            v[5] = _mm_subs_epi8(v[5], a);
            v[2] = _mm_adds_epi8(v[2], a);
        }
        for v in &mut v[1..7] { *v = _mm_xor_si128(*v, sign); }
        true
    }
    /// Eight lines of eight bytes: two columns in each
    #[inline(always)]
    unsafe fn turn(r: [W; 8]) -> [W; 4] {
        let (a, b, c, d) = (_mm_unpacklo_epi8(r[0], r[1]), _mm_unpacklo_epi8(r[2], r[3]), _mm_unpacklo_epi8(r[4], r[5]), _mm_unpacklo_epi8(r[6], r[7]));
        let (p, q, s, t) = (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b), _mm_unpacklo_epi16(c, d), _mm_unpackhi_epi16(c, d));
        [_mm_unpacklo_epi32(p, s), _mm_unpackhi_epi32(p, s), _mm_unpacklo_epi32(q, t), _mm_unpackhi_epi32(q, t)]
    }
    type At = (*mut u8, usize);
    /// An edge between lines: sixteen samples from `a` on, or eight of each
    #[inline(always)]
    unsafe fn lying(a: At, b: Option<At>, e: u8, f: Force, whole: bool, simple: bool) {
        let at = |(p, st): At, k: usize| p.offset((k as isize - 4) * st as isize);
        let mut v = [_mm_setzero_si128(); 8];
        for (k, v) in v.iter_mut().enumerate() { *v = match b { None => _mm_loadu_si128(at(a, k) as *const _), Some(b) => _mm_unpacklo_epi64(_mm_loadl_epi64(at(a, k) as *const _), _mm_loadl_epi64(at(b, k) as *const _)) }; }
        if !meet(&mut v, e, f, whole, simple) { return; }
        for k in 1..7 { match b { None => _mm_storeu_si128(at(a, k) as *mut _, v[k]), Some(b) => { _mm_storel_epi64(at(a, k) as *mut _, v[k]); _mm_storel_epi64(at(b, k) as *mut _, _mm_srli_si128(v[k], 8)); } } }
    }
    /// An edge between columns
    #[inline(always)]
    unsafe fn standing(a: At, b: Option<At>, e: u8, f: Force, whole: bool, simple: bool) {
        let b = b.unwrap_or((a.0.add(8 * a.1), a.1));
        let get = |(p, st): At| turn(std::array::from_fn(|y| _mm_loadl_epi64(p.add(y * st).sub(4) as *const _)));
        let (l, h) = (get(a), get(b));
        let mut v: [W; 8] = std::array::from_fn(|k| if k & 1 == 0 { _mm_unpacklo_epi64(l[k / 2], h[k / 2]) } else { _mm_unpackhi_epi64(l[k / 2], h[k / 2]) });
        if !meet(&mut v, e, f, whole, simple) { return; }
        let put = |(p, st): At, r: [W; 4]| for (k, r) in r.into_iter().enumerate() { _mm_storel_epi64(p.add(2 * k * st).sub(4) as *mut _, r); _mm_storel_epi64(p.add((2 * k + 1) * st).sub(4) as *mut _, _mm_srli_si128(r, 8)); };
        put(a, turn(v));
        put(b, turn(v.map(|v| _mm_srli_si128(v, 8))));
    }
    pub unsafe fn edges(y: At, u: At, v: At, left: bool, up: bool, f: Force, inside: bool, simple: bool) {
        let to = |(p, st): At, n: usize| (p.add(n), st);
        if left { standing(y, None, f.whole, f, true, simple); if !simple { standing(u, Some(v), f.whole, f, true, false); } }
        if inside { for k in [4, 8, 12] { standing(to(y, k), None, f.part, f, false, simple); } if !simple { standing(to(u, 4), Some(to(v, 4)), f.part, f, false, false); } }
        if up { lying(y, None, f.whole, f, true, simple); if !simple { lying(u, Some(v), f.whole, f, true, false); } }
        if inside { for k in [4, 8, 12] { lying(to(y, k * y.1), None, f.part, f, false, simple); } if !simple { lying(to(u, 4 * u.1), Some(to(v, 4 * v.1)), f.part, f, false, false); } }
    }
    /// So many pixels are done.
    pub unsafe fn colours(y: &[u8], u: &[u8], v: &[u8], o: &mut [u32]) -> usize {
        let n = o.len() & !7;
        assert!(y.len() >= n && u.len() >= n && v.len() >= n);
        let k = |v: i32| _mm_set1_epi16(v as i16);
        let solid = k(255);
        for i in (0..n).step_by(8) {
            // (times 256, and the upper half of the product: that is what is wanted)
            let get = |p: &[u8]| _mm_unpacklo_epi8(_mm_setzero_si128(), _mm_loadl_epi64(p.as_ptr().add(i) as *const _));
            let (y, u, v) = (_mm_mulhi_epu16(get(y), k(19077)), get(u), get(v));
            let r = _mm_srai_epi16(_mm_sub_epi16(_mm_add_epi16(y, _mm_mulhi_epu16(v, k(26149))), k(14234)), 6);
            let g = _mm_srai_epi16(_mm_sub_epi16(_mm_add_epi16(y, k(8708)), _mm_add_epi16(_mm_mulhi_epu16(u, k(6419)), _mm_mulhi_epu16(v, k(13320)))), 6);
            let b = _mm_srli_epi16(_mm_subs_epu16(_mm_adds_epu16(y, _mm_mulhi_epu16(u, k(33050))), k(17685)), 6);
            let (rb, ga) = (_mm_packus_epi16(r, b), _mm_packus_epi16(g, solid));
            let (rg, ba) = (_mm_unpacklo_epi8(rb, ga), _mm_unpackhi_epi8(rb, ga));
            _mm_storeu_si128(o.as_mut_ptr().add(i) as *mut _, _mm_unpacklo_epi16(rg, ba));
            _mm_storeu_si128(o.as_mut_ptr().add(i + 4) as *mut _, _mm_unpackhi_epi16(rg, ba));
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The frame, and what `image-webp` makes of the file
    fn both(d: &[u8], plain: bool) -> (Option<Vec<u32>>, Option<Vec<u32>>) {
        let mut v = vec![];
        let ours = find(d).and_then(|f| decode(f, plain, &mut |l| v.extend_from_slice(l))).map(|_| v);
        let theirs = image_webp::WebPDecoder::new(std::io::Cursor::new(d)).ok().and_then(|mut x| { let mut o = vec![0; x.output_buffer_size()?]; x.read_image(&mut o).ok()?; Some(o.chunks_exact(3).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect()) });
        (ours, theirs)
    }
    /// Pictures of all kinds (tools/dev/webp.py draws them, libwebp packs them): sizes that are no whole blocks, both filters, all sharpnesses, 1 to 8 parts, 1 to 4 segments. The same pixels as `image-webp`, with
    /// and without instructions of the processor, and whatever is broken in the file, nothing stops.
    #[test]
    fn same_as_the_other_one() {
        let all = include_bytes!("vp8.test");
        let (mut o, mut n) = (0, 0);
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move |n: usize| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 11) as usize % n };
        while o < all.len() {
            let l = u32::from_le_bytes(all[o + 4..o + 8].try_into().unwrap()) as usize + 8;
            let d = &all[o..o + l];
            for plain in [false, true] { let (a, b) = both(d, plain); assert!(b.is_some() && a == b, "picture {n}, plain {plain}"); }
            for _ in 0..60 {
                let mut d = d.to_vec();
                for _ in 0..1 + next(3) { let k = 20 + next(d.len() - 20); d[k] = next(256) as u8; }
                // a size that nobody has room for is another matter
                if find(&d).is_some_and(|f| (f[7] | f[9]) & 0x3f > 3) { continue; }
                let mut v = [vec![], vec![]];
                for (v, plain) in v.iter_mut().zip([false, true]) { if let Some(f) = find(&d) { decode(f, plain, &mut |l| v.extend_from_slice(l)); } }
                assert_eq!(v[0].len(), v[1].len());
            }
            for k in [d.len() - 1, d.len() / 2, 40, 21] { assert_eq!(find(&d[..k]), None); }
            (o, n) = (o + l, n + 1);
        }
        assert_eq!(n, 34);
    }
}
