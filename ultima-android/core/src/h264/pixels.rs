// Parts follow OpenH264 (BSD-2-Clause), see NOTICE
//! Everything that touches samples: prediction, transforms, interpolation, deblocking.
use super::tables::*;
use super::*;

#[inline(always)] fn clip(v: i32) -> u8 { v.clamp(0, 255) as u8 }

// ---- intra prediction ----
/// The 4x4 and 8x8 directional modes, from the edge samples laid out in one line:
/// left column upwards, corner, top row, each end repeated once.
pub fn directional<const N: usize>(d: &mut [u8], o: usize, st: usize, mode: i8, e: &[i32], avail: (bool, bool)) {
    let c = N + 1;
    let avg = |i: usize| ((e[i] + e[i + 1] + 1) >> 1) as u8;
    let flt = |i: usize| ((e[i - 1] + 2 * e[i] + e[i + 1] + 2) >> 2) as u8;
    match mode {
        0 => for y in 0..N { for x in 0..N { d[o + y * st + x] = e[c + 1 + x] as u8; } },
        1 => for y in 0..N { let v = e[c - 1 - y] as u8; d[o + y * st..][..N].fill(v); },
        2 => {
            let (l, t): (i32, i32) = (e[c - N..c].iter().sum(), e[c + 1..c + 1 + N].iter().sum());
            let n = N as i32;
            let v = match avail { (true, true) => (l + t + n) / (2 * n), (true, false) => (l + n / 2) / n, (false, true) => (t + n / 2) / n, _ => 128 };
            for y in 0..N { d[o + y * st..][..N].fill(v as u8); }
        }
        3 => for y in 0..N { for x in 0..N { d[o + y * st + x] = flt(c + 2 + x + y); } },
        4 => for y in 0..N { for x in 0..N { d[o + y * st + x] = flt(c + x - y); } },
        5 => for y in 0..N { for x in 0..N { d[o + y * st + x] = if 2 * x >= y { let k = c + x - (y >> 1); if y & 1 == 0 { avg(k) } else { flt(k) } } else { flt(c + 1 + 2 * x - y) }; } },
        6 => for y in 0..N { for x in 0..N { d[o + y * st + x] = if 2 * y >= x { let k = y - (x >> 1); if x & 1 == 0 { avg(c - 1 - k) } else { flt(c - k) } } else { flt(c - 1 + x - 2 * y) }; } },
        7 => for y in 0..N { for x in 0..N { let k = x + (y >> 1); d[o + y * st + x] = if y & 1 == 0 { avg(c + 1 + k) } else { flt(c + 2 + k) }; } },
        _ => for y in 0..N { for x in 0..N { let k = y + (x >> 1); d[o + y * st + x] = if x + 2 * y > 2 * N - 3 { e[c - N] as u8 } else if x & 1 == 0 { avg(c - 2 - k) } else { flt(c - 2 - k) }; } },
    }
}
/// Collect edge samples. (left, top, corner, top right) say what exists.
pub fn edges<const N: usize>(d: &[u8], o: usize, st: usize, av: (bool, bool, bool, bool)) -> [i32; 28] {
    let c = N + 1;
    let mut e = [128i32; 28];
    if av.0 { for y in 0..N { e[c - 1 - y] = d[o + y * st - 1] as i32; } }
    if av.1 {
        for x in 0..N { e[c + 1 + x] = d[o - st + x] as i32; }
        for x in N..2 * N { e[c + 1 + x] = if av.3 { d[o - st + x] as i32 } else { e[c + N] }; }
    }
    if av.2 { e[c] = d[o - st - 1] as i32; }
    e[0] = e[1];
    e[c + 1 + 2 * N] = e[c + 2 * N];
    e
}
/// The low pass over the edges of an 8x8 block.
pub fn soften(e: &[i32; 28], av: (bool, bool, bool, bool)) -> [i32; 28] {
    const C: usize = 9;
    let mut f = *e;
    let t = |a: i32, b: i32, c: i32| (a + 2 * b + c + 2) >> 2;
    if av.1 { f[C + 1] = t(if av.2 { e[C] } else { e[C + 1] }, e[C + 1], e[C + 2]); for i in C + 2..C + 17 { f[i] = t(e[i - 1], e[i], e[i + 1]); } }
    if av.0 { f[C - 1] = t(if av.2 { e[C] } else { e[C - 1] }, e[C - 1], e[C - 2]); for i in 1..C - 1 { f[i] = t(e[i - 1], e[i], e[i + 1]); } }
    if av.2 { f[C] = match (av.0, av.1) { (true, true) => t(e[C - 1], e[C], e[C + 1]), (false, true) => (3 * e[C] + e[C + 1] + 2) >> 2, (true, false) => (3 * e[C] + e[C - 1] + 2) >> 2, _ => e[C] }; }
    f[0] = f[1];
    f[C + 17] = f[C + 16];
    f
}
fn plane(d: &mut [u8], o: usize, st: usize, n: usize) {
    let h = n / 2;
    let (t, l) = (|x: isize| d[(o as isize - st as isize + x) as usize] as i32, |y: isize| d[(o as isize + y * st as isize - 1) as usize] as i32);
    let (mut a, mut b) = (0, 0);
    for k in 0..h as isize { a += (k as i32 + 1) * (t(h as isize + k) - t(h as isize - 2 - k)); b += (k as i32 + 1) * (l(h as isize + k) - l(h as isize - 2 - k)); }
    let (b, c) = if n == 16 { ((5 * a + 32) >> 6, (5 * b + 32) >> 6) } else { ((34 * a + 32) >> 6, (34 * b + 32) >> 6) };
    let a = 16 * (t(n as isize - 1) + l(n as isize - 1));
    let m = h as i32 - 1;
    for y in 0..n { for x in 0..n { d[o + y * st + x] = clip((a + b * (x as i32 - m) + c * (y as i32 - m) + 16) >> 5); } }
}
pub fn intra16(d: &mut [u8], o: usize, st: usize, mode: i8, l: bool, t: bool) {
    match mode {
        0 => for y in 0..16 { d.copy_within(o - st..o - st + 16, o + y * st); },
        1 => for y in 0..16 { let v = d[o + y * st - 1]; d[o + y * st..][..16].fill(v); },
        2 => {
            let a: i32 = if l { (0..16).map(|y| d[o + y * st - 1] as i32).sum() } else { 0 };
            let b: i32 = if t { d[o - st..o - st + 16].iter().map(|v| *v as i32).sum() } else { 0 };
            let v = match (l, t) { (true, true) => (a + b + 16) >> 5, (false, false) => 128, _ => (a + b + 8) >> 4 };
            for y in 0..16 { d[o + y * st..][..16].fill(v as u8); }
        }
        _ => plane(d, o, st, 16),
    }
}
pub fn intra_chroma(d: &mut [u8], o: usize, st: usize, mode: u8, l: bool, t: bool) {
    match mode {
        0 => for (bx, by) in [(0, 0), (4, 0), (0, 4), (4, 4)] {
            let p = o + by * st + bx;
            let a = |d: &[u8]| (0..4).map(|y| d[o + (by + y) * st - 1] as i32).sum::<i32>();
            let b = |d: &[u8]| (0..4).map(|x| d[o - st + bx + x] as i32).sum::<i32>();
            let v = if bx == by { match (l, t) { (true, true) => (a(d) + b(d) + 4) >> 3, (true, false) => (a(d) + 2) >> 2, (false, true) => (b(d) + 2) >> 2, _ => 128 } }
                else if bx > by { if t { (b(d) + 2) >> 2 } else if l { (a(d) + 2) >> 2 } else { 128 } }
                else if l { (a(d) + 2) >> 2 } else if t { (b(d) + 2) >> 2 } else { 128 };
            for y in 0..4 { d[p + y * st..][..4].fill(v as u8); }
        },
        1 => for y in 0..8 { let v = d[o + y * st - 1]; d[o + y * st..][..8].fill(v); },
        2 => for y in 0..8 { d.copy_within(o - st..o - st + 8, o + y * st); },
        _ => plane(d, o, st, 8),
    }
}

// ---- transforms; the coefficients are cleared on the way ----
pub fn add4(d: &mut [u8], o: usize, st: usize, c: &mut [i32]) {
    let c: &mut [i32; 16] = (&mut c[..16]).try_into().unwrap();
    if c[1..].iter().all(|v| *v == 0) { let v = (c[0] + 32) >> 6; c[0] = 0; for y in 0..4 { for p in &mut d[o + y * st..][..4] { *p = clip(*p as i32 + v); } } return; }
    let mut t = [0i32; 16];
    for i in 0..4 {
        let r = &c[i * 4..i * 4 + 4];
        let (a, b, e, f) = (r[0] + r[2], r[0] - r[2], (r[1] >> 1) - r[3], r[1] + (r[3] >> 1));
        t[i * 4] = a + f; t[i * 4 + 1] = b + e; t[i * 4 + 2] = b - e; t[i * 4 + 3] = a - f;
    }
    let mut z = [0i32; 16];
    for i in 0..4 {
        let (a, b, e, f) = (t[i] + t[i + 8], t[i] - t[i + 8], (t[i + 4] >> 1) - t[i + 12], t[i + 4] + (t[i + 12] >> 1));
        z[i] = a + f; z[i + 4] = b + e; z[i + 8] = b - e; z[i + 12] = a - f;
    }
    for y in 0..4 { let r = &mut d[o + y * st..][..4]; for x in 0..4 { r[x] = clip(r[x] as i32 + ((z[y * 4 + x] + 32) >> 6)); } }
    *c = [0; 16];
}
#[inline(always)]
fn t8(v: [i32; 8]) -> [i32; 8] {
    let (a0, a2, a4, a6) = (v[0] + v[4], v[0] - v[4], (v[2] >> 1) - v[6], v[2] + (v[6] >> 1));
    let (b0, b2, b4, b6) = (a0 + a6, a2 + a4, a2 - a4, a0 - a6);
    let a1 = v[5] - v[3] - v[7] - (v[7] >> 1);
    let a3 = v[1] + v[7] - v[3] - (v[3] >> 1);
    let a5 = v[7] - v[1] + v[5] + (v[5] >> 1);
    let a7 = v[3] + v[5] + v[1] + (v[1] >> 1);
    let (b1, b7) = (a1 + (a7 >> 2), a7 - (a1 >> 2));
    let (b3, b5) = (a3 + (a5 >> 2), (a3 >> 2) - a5);
    [b0 + b7, b2 + b5, b4 + b3, b6 + b1, b6 - b1, b4 - b3, b2 - b5, b0 - b7]
}
pub fn add8(d: &mut [u8], o: usize, st: usize, c: &mut [i32]) {
    let c: &mut [i32; 64] = (&mut c[..64]).try_into().unwrap();
    if c[1..].iter().all(|v| *v == 0) { let v = (c[0] + 32) >> 6; c[0] = 0; for y in 0..8 { for p in &mut d[o + y * st..][..8] { *p = clip(*p as i32 + v); } } return; }
    let mut t = [0i32; 64];
    for i in 0..8 { let r = t8(c[i * 8..i * 8 + 8].try_into().unwrap()); t[i * 8..i * 8 + 8].copy_from_slice(&r); }
    for x in 0..8 { let r = t8([t[x], t[x + 8], t[x + 16], t[x + 24], t[x + 32], t[x + 40], t[x + 48], t[x + 56]]); for y in 0..8 { let p = &mut d[o + y * st + x]; *p = clip(*p as i32 + ((r[y] + 32) >> 6)); } }
    *c = [0; 64];
}

// ---- eight numbers at once ----
/// Eight numbers of 16 bits. Compilers do not find out by themselves that interpolation is the same
/// work on many neighbours, so x86-64 is told; for all others these are plain loops.
#[derive(Clone, Copy)]
struct V(Eight);
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;
#[cfg(target_arch = "x86_64")]
type Eight = __m128i;
// SSE2 is there on every x86-64
#[cfg(target_arch = "x86_64")]
impl V {
    #[inline(always)] fn all(v: i16) -> V { unsafe { V(_mm_set1_epi16(v)) } }
    #[inline(always)] fn from(b: [u8; 8]) -> V { unsafe { V(_mm_unpacklo_epi8(_mm_cvtsi64_si128(i64::from_le_bytes(b)), _mm_setzero_si128())) } }
    /// As samples: what is too small or too big becomes 0 or 255.
    #[inline(always)] fn bytes(self) -> [u8; 8] { unsafe { _mm_cvtsi128_si64(_mm_packus_epi16(self.0, self.0)).to_le_bytes() } }
    #[inline(always)] fn shr<const N: i32>(self) -> V { unsafe { V(_mm_srai_epi16::<N>(self.0)) } }
    /// Too big sums stay at the greatest number.
    #[inline(always)] fn plus(self, o: V) -> V { unsafe { V(_mm_adds_epi16(self.0, o.0)) } }
}
#[cfg(target_arch = "x86_64")]
impl std::ops::Add for V { type Output = V; #[inline(always)] fn add(self, o: V) -> V { unsafe { V(_mm_add_epi16(self.0, o.0)) } } }
#[cfg(target_arch = "x86_64")]
impl std::ops::Sub for V { type Output = V; #[inline(always)] fn sub(self, o: V) -> V { unsafe { V(_mm_sub_epi16(self.0, o.0)) } } }
#[cfg(target_arch = "x86_64")]
impl std::ops::Mul for V { type Output = V; #[inline(always)] fn mul(self, o: V) -> V { unsafe { V(_mm_mullo_epi16(self.0, o.0)) } } }
#[cfg(not(target_arch = "x86_64"))]
type Eight = [i16; 8];
#[cfg(not(target_arch = "x86_64"))]
impl V {
    #[inline(always)] fn all(v: i16) -> V { V([v; 8]) }
    #[inline(always)] fn from(b: [u8; 8]) -> V { V(b.map(|b| b as i16)) }
    #[inline(always)] fn bytes(self) -> [u8; 8] { self.0.map(|v| v.clamp(0, 255) as u8) }
    #[inline(always)] fn shr<const N: i32>(self) -> V { V(self.0.map(|v| v >> N)) }
    #[inline(always)] fn plus(self, o: V) -> V { V(std::array::from_fn(|i| self.0[i].saturating_add(o.0[i]))) }
}
#[cfg(not(target_arch = "x86_64"))]
impl std::ops::Add for V { type Output = V; #[inline(always)] fn add(self, o: V) -> V { V(std::array::from_fn(|i| self.0[i].wrapping_add(o.0[i]))) } }
#[cfg(not(target_arch = "x86_64"))]
impl std::ops::Sub for V { type Output = V; #[inline(always)] fn sub(self, o: V) -> V { V(std::array::from_fn(|i| self.0[i].wrapping_sub(o.0[i]))) } }
#[cfg(not(target_arch = "x86_64"))]
impl std::ops::Mul for V { type Output = V; #[inline(always)] fn mul(self, o: V) -> V { V(std::array::from_fn(|i| self.0[i].wrapping_mul(o.0[i]))) } }
impl V {
    /// Samples; of a block that is less than 8 wide only those that it has
    #[inline(always)] fn load<const W: usize>(s: &[u8], o: usize) -> V { let mut t = [0; 8]; let n = W.min(8); t[..n].copy_from_slice(&s[o..o + n]); V::from(t) }
    #[inline(always)] fn store<const W: usize>(self, d: &mut Out, x: usize, y: usize) { let n = W.min(8); let o = d.o + y * d.st + x; d.d[o..o + n].copy_from_slice(&self.bytes()[..n]); }
}

// ---- interpolation ----
/// Samples on their way: 16 wide
pub type Block = [u8; 256];
/// Where samples go: a part of the picture, or a `Block`
pub struct Out<'a> { pub d: &'a mut [u8], pub o: usize, pub st: usize }
#[inline(always)] fn row<const W: usize>(s: &[u8], o: usize) -> &[u8; W] { (&s[o..o + W]).try_into().unwrap() }
/// a - 5b + 20c + 20d - 5e + f, 32 times what lies half way between c and d
#[inline(always)] fn six(a: V, b: V, c: V, d: V, e: V, f: V) -> V { let m = c + d; let m = m + m; a + f + (m + m - (b + e)) * V::all(5) }
/// The same along a line
#[inline(always)] fn line<const W: usize>(s: &[u8], o: usize) -> V { let s = &s[o - 2..o + 3 + W.min(8)]; let t = |k: usize| V::load::<W>(s, k); six(t(0), t(1), t(2), t(3), t(4), t(5)) }
fn full<const W: usize>(d: &mut Out, s: &[u8], o: usize, st: usize, h: usize) { for y in 0..h { let q = d.o + y * d.st; d.d[q..q + W].copy_from_slice(row::<W>(s, o + y * st)); } }
fn half_h<const W: usize>(d: &mut Out, s: &[u8], o: usize, st: usize, h: usize) {
    for y in 0..h { for x in (0..W).step_by(8) { (line::<W>(s, o + y * st + x) + V::all(16)).shr::<5>().store::<W>(d, x, y); } }
}
fn half_v<const W: usize>(d: &mut Out, s: &[u8], o: usize, st: usize, h: usize) {
    for x in (0..W).step_by(8) {
        let r = |y: usize| V::load::<W>(s, o + x + y * st - 2 * st);
        let mut t = [r(0), r(1), r(2), r(3), r(4)];
        for y in 0..h { let n = r(y + 5); (six(t[0], t[1], t[2], t[3], t[4], n) + V::all(16)).shr::<5>().store::<W>(d, x, y); t = [t[1], t[2], t[3], t[4], n]; }
    }
}
fn half_hv<const W: usize>(d: &mut Out, s: &[u8], o: usize, st: usize, h: usize) {
    for x in (0..W).step_by(8) {
        let r = |y: usize| line::<W>(s, o + x + y * st - 2 * st);
        let mut t = [r(0), r(1), r(2), r(3), r(4)];
        for y in 0..h {
            let n = r(y + 5);
            let (a, b, c) = (t[0] + n, t[1] + t[4], t[2] + t[3]);
            // (a - 5b + 20c + 512) / 1024 within 16 bits: what is rounded away on the way changes nothing
            let v = ((a - b).shr::<2>() - b).plus(c).shr::<2>() + c;
            (v + V::all(32)).shr::<6>().store::<W>(d, x, y);
            t = [t[1], t[2], t[3], t[4], n];
        }
    }
}
/// The mean of what is there and `b`
pub fn mean<const W: usize>(d: &mut Out, b: &Block, h: usize) {
    for y in 0..h { for x in (0..W).step_by(8) { let q = V::load::<W>(d.d, d.o + y * d.st + x); (q + V::load::<W>(b, y * 16 + x) + V::all(1)).shr::<1>().store::<W>(d, x, y); } }
}
fn luma<const W: usize>(d: &mut Out, s: &[u8], o: usize, st: usize, h: usize, dx: i32, dy: i32) {
    if (dx, dy) == (0, 0) { return full::<W>(d, s, o, st, h); }
    // a second kind of samples, for quarter positions
    let mut t = std::mem::MaybeUninit::<Block>::uninit();
    let mut second = |f: fn(&mut Out, &[u8], usize, usize, usize), d: &mut Out, o: usize| { let t = unsafe { &mut *t.as_mut_ptr() }; f(&mut Out { d: t, o: 0, st: 16 }, s, o, st, h); mean::<W>(d, t, h); };
    let (right, below) = (o + (dx == 3) as usize, o + (dy == 3) as usize * st);
    match (dx, dy) {
        (_, 0) => { half_h::<W>(d, s, o, st, h); if dx != 2 { second(full::<W>, d, right); } }
        (0, _) => { half_v::<W>(d, s, o, st, h); if dy != 2 { second(full::<W>, d, below); } }
        (2, 2) => half_hv::<W>(d, s, o, st, h),
        (2, _) => { half_hv::<W>(d, s, o, st, h); second(half_h::<W>, d, below); }
        (_, 2) => { half_hv::<W>(d, s, o, st, h); second(half_v::<W>, d, right); }
        _ => { half_h::<W>(d, s, below, st, h); second(half_v::<W>, d, right); }
    }
}
fn bilinear<const W: usize>(d: &mut Out, s: &[u8], o: usize, st: usize, h: usize, dx: i16, dy: i16) {
    if (dx, dy) == (0, 0) { return full::<W>(d, s, o, st, h); }
    let (a, b, c, e) = (V::all(8 - dx), V::all(dx), V::all(8 - dy), V::all(dy));
    let r = |y: usize| V::load::<W>(s, o + y * st) * a + V::load::<W>(s, o + y * st + 1) * b;
    let mut t = r(0);
    for y in 0..h { let n = r(y + 1); (t * c + n * e + V::all(32)).shr::<6>().store::<W>(d, 0, y); t = n; }
}
/// Copy an area that sticks out of the picture, repeating its border.
fn patch<'a>(t: &'a mut [u8; 24 * 24], s: &[u8], st: usize, w: i32, h: i32, x: i32, y: i32, bw: i32, bh: i32) -> &'a [u8] {
    // so much of a line is to the left of the picture, and so much in it
    let l = (-x).clamp(0, bw) as usize;
    let n = ((w - x).clamp(0, bw) as usize).saturating_sub(l);
    for j in 0..bh as usize {
        let r = &s[(y + j as i32).clamp(0, h - 1) as usize * st..][..w as usize];
        let q = &mut t[j * 24..][..bw as usize];
        q[..l].fill(r[0]);
        if n > 0 { q[l..l + n].copy_from_slice(&r[x.max(0) as usize..][..n]); }
        q[l + n..].fill(r[w as usize - 1]);
    }
    &t[..]
}
/// Fetch a block of luma (`p` = 0) or chroma from a reference; the vector is in
/// quarter samples of luma, eighths of chroma.
pub fn fetch(d: &mut Out, f: &Frame, p: usize, x: i32, y: i32, mv: [i16; 2], bw: usize, bh: usize) {
    let (o, st) = f.plane(p);
    let s = &f.px[o..];
    let mut t = std::mem::MaybeUninit::<[u8; 24 * 24]>::uninit();
    // bytes have no invalid values, and what is read of this was written before
    let t = unsafe { &mut *t.as_mut_ptr() };
    if p == 0 {
        let (px, py) = (x + (mv[0] >> 2) as i32, y + (mv[1] >> 2) as i32);
        let (dx, dy) = ((mv[0] & 3) as i32, (mv[1] & 3) as i32);
        let (w, h) = (f.w as i32, f.h as i32);
        let (s, o, st) = if px < 2 || py < 2 || px + bw as i32 + 3 > w || py + bh as i32 + 3 > h { (patch(t, s, st, w, h, px - 2, py - 2, bw as i32 + 5, bh as i32 + 5), 2 * 24 + 2, 24) } else { (s, py as usize * st + px as usize, st) };
        match bw { 16 => luma::<16>(d, s, o, st, bh, dx, dy), 8 => luma::<8>(d, s, o, st, bh, dx, dy), _ => luma::<4>(d, s, o, st, bh, dx, dy) }
    } else {
        let (px, py) = (x + (mv[0] >> 3) as i32, y + (mv[1] >> 3) as i32);
        let (dx, dy) = (mv[0] & 7, mv[1] & 7);
        let (w, h) = (f.w as i32 / 2, f.h as i32 / 2);
        let (s, o, st) = if px < 0 || py < 0 || px + bw as i32 + 1 > w || py + bh as i32 + 1 > h { (patch(t, s, st, w, h, px, py, bw as i32 + 1, bh as i32 + 1), 0, 24) } else { (s, py as usize * st + px as usize, st) };
        match bw { 8 => bilinear::<8>(d, s, o, st, bh, dx, dy), 4 => bilinear::<4>(d, s, o, st, bh, dx, dy), _ => bilinear::<2>(d, s, o, st, bh, dx, dy) }
    }
}
/// Weigh what is there.
pub fn scale(d: &mut Out, w: usize, h: usize, log: u32, k: i32, off: i32) {
    let r = if log > 0 { 1 << (log - 1) } else { 0 };
    for y in 0..h { for q in &mut d.d[d.o + y * d.st..][..w] { *q = clip(((*q as i32 * k + r) >> log) + off); } }
}
/// Weigh what is there and `b`, and add them.
pub fn scale2(d: &mut Out, b: &Block, w: usize, h: usize, log: u32, k: [i32; 2], off: i32) {
    for y in 0..h { let q = &mut d.d[d.o + y * d.st..][..w]; let b = &b[y * 16..][..w]; for x in 0..w { q[x] = clip(((q[x] as i32 * k[0] + b[x] as i32 * k[1] + (1 << log)) >> (log + 1)) + off); } }
}

// ---- deblocking ----
/// What lies on both sides of an edge, for 16 places along it: four samples before it, four after it
type Edge = [[u8; 16]; 8];
/// Smooth an edge. `tc`: how much may change, less than nothing where the edge stays. False if nothing changes.
/// There are no branches in the loops, so that compilers make them work on many places at once
/// (where one place is all that a processor can do, those that stay are left out).
fn smooth<const STRONG: bool, const CHROMA: bool>(s: &mut Edge, a: &[i16; 16], b: &[i16; 16], tc: &[i16; 16]) -> bool {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = s;
    let mut on = [0i16; 16];
    let mut any = 0;
    for i in 0..16 {
        let (p1, p0, q0, q1) = (p1[i] as i16, p0[i] as i16, q0[i] as i16, q1[i] as i16);
        on[i] = -(((p0 - q0).abs() < a[i]) as i16 & ((p1 - p0).abs() < b[i]) as i16 & ((q1 - q0).abs() < b[i]) as i16 & (tc[i] >= 0) as i16);
        any |= on[i];
    }
    if any == 0 { return false; }
    for i in 0..16 {
        let w = |v: &[u8; 16]| v[i] as i16;
        let (y3, y2, y1, y0, z0, z1, z2, z3) = (w(p3), w(p2), w(p1), w(p0), w(q0), w(q1), w(q2), w(q3));
        let on = on[i];
        if cfg!(all(target_family = "wasm", not(target_feature = "simd128"))) && on == 0 { continue; }
        let pick = |m: i16, a: i16, b: i16| (a & m | b & !m) as u8;
        if STRONG {
            let (y, z) = ((2 * y1 + y0 + z1 + 2) >> 2, (2 * z1 + z0 + y1 + 2) >> 2);
            if CHROMA { p0[i] = pick(on, y, y0); q0[i] = pick(on, z, z0); continue; }
            let near = -(((y0 - z0).abs() < (a[i] >> 2) + 2) as i16) & on;
            let (m, n) = (-(((y2 - y0).abs() < b[i]) as i16) & near, -(((z2 - z0).abs() < b[i]) as i16) & near);
            p0[i] = pick(m, (y2 + 2 * y1 + 2 * y0 + 2 * z0 + z1 + 4) >> 3, y & on | y0 & !on);
            p1[i] = pick(m, (y2 + y1 + y0 + z0 + 2) >> 2, y1);
            p2[i] = pick(m, (2 * y3 + 3 * y2 + y1 + y0 + z0 + 4) >> 3, y2);
            q0[i] = pick(n, (y1 + 2 * y0 + 2 * z0 + 2 * z1 + z2 + 4) >> 3, z & on | z0 & !on);
            q1[i] = pick(n, (y0 + z0 + z1 + z2 + 2) >> 2, z1);
            q2[i] = pick(n, (2 * z3 + 3 * z2 + z1 + z0 + y0 + 4) >> 3, z2);
        } else {
            let (m, n) = (-(((y2 - y0).abs() < b[i]) as i16) & on, -(((z2 - z0).abs() < b[i]) as i16) & on);
            let t = if CHROMA { tc[i] + 1 } else { tc[i] - m - n } & on;
            let v = ((((z0 - y0) << 2) + (y1 - z1) + 4) >> 3).min(t).max(-t);
            p0[i] = (y0 + v).clamp(0, 255) as u8;
            q0[i] = (z0 - v).clamp(0, 255) as u8;
            if CHROMA { continue; }
            let h = (y0 + z0 + 1) >> 1;
            p1[i] = (y1 + (((y2 + h - (y1 << 1)) >> 1).min(tc[i]).max(-tc[i]) & m)) as u8;
            q1[i] = (z1 + (((z2 + h - (z1 << 1)) >> 1).min(tc[i]).max(-tc[i]) & n)) as u8;
        }
    }
    true
}
/// Rows of 8 become columns, and back. It is most of the work at vertical edges, and compilers do not see through it.
#[cfg(target_arch = "x86_64")]
fn columns(r: &[[u8; 8]; 16]) -> Edge {
    unsafe {
        let v: [__m128i; 16] = std::array::from_fn(|i| _mm_loadl_epi64(r[i].as_ptr() as *const __m128i));
        let a: [__m128i; 8] = std::array::from_fn(|i| _mm_unpacklo_epi8(v[i], v[i + 8]));
        let b: [__m128i; 8] = std::array::from_fn(|i| if i & 1 == 0 { _mm_unpacklo_epi8(a[i / 2], a[i / 2 + 4]) } else { _mm_unpackhi_epi8(a[i / 2], a[i / 2 + 4]) });
        // b: rows of (row 0, 4, 8, 12, then 2, 6, 10, 14 ...) two columns wide
        let c: [__m128i; 8] = [_mm_unpacklo_epi8(b[0], b[4]), _mm_unpackhi_epi8(b[0], b[4]), _mm_unpacklo_epi8(b[1], b[5]), _mm_unpackhi_epi8(b[1], b[5]), _mm_unpacklo_epi8(b[2], b[6]), _mm_unpackhi_epi8(b[2], b[6]), _mm_unpacklo_epi8(b[3], b[7]), _mm_unpackhi_epi8(b[3], b[7])];
        let e: [__m128i; 8] = std::array::from_fn(|i| if i & 1 == 0 { _mm_unpacklo_epi8(c[i / 2], c[i / 2 + 4]) } else { _mm_unpackhi_epi8(c[i / 2], c[i / 2 + 4]) });
        std::mem::transmute(e)
    }
}
#[cfg(not(target_arch = "x86_64"))]
fn columns(r: &[[u8; 8]; 16]) -> Edge { let mut e = [[0; 16]; 8]; for y in 0..16 { for x in 0..8 { e[x][y] = r[y][x]; } } e }
#[cfg(target_arch = "x86_64")]
fn lines(e: &Edge) -> [[u8; 8]; 16] {
    unsafe {
        let v: [__m128i; 8] = std::mem::transmute(*e);
        // columns 0 and 4, 1 and 5 ..., then 0 2 4 6 and 1 3 5 7, then all; first the upper eight rows, then the lower ones
        let half = |u: fn(__m128i, __m128i) -> __m128i| -> [__m128i; 4] {
            let a: [__m128i; 4] = std::array::from_fn(|i| u(v[i], v[i + 4]));
            let (b, c, d, e) = (_mm_unpacklo_epi8(a[0], a[2]), _mm_unpackhi_epi8(a[0], a[2]), _mm_unpacklo_epi8(a[1], a[3]), _mm_unpackhi_epi8(a[1], a[3]));
            [_mm_unpacklo_epi8(b, d), _mm_unpackhi_epi8(b, d), _mm_unpacklo_epi8(c, e), _mm_unpackhi_epi8(c, e)]
        };
        std::mem::transmute([half(|a, b| _mm_unpacklo_epi8(a, b)), half(|a, b| _mm_unpackhi_epi8(a, b))])
    }
}
#[cfg(not(target_arch = "x86_64"))]
fn lines(e: &Edge) -> [[u8; 8]; 16] { let mut r = [[0; 8]; 16]; for y in 0..16 { for x in 0..8 { r[y][x] = e[x][y]; } } r }
/// Which 4x4 blocks have coefficients, a bit for each; those of the 8x8 transform fill a quarter.
fn coded(p: &Info) -> u16 {
    if p.cbp & 15 == 0 { return 0; }
    let mut b = 0;
    for i in 0..16 { b |= ((p.nz[i] != 0) as u16) << i; }
    if p.ty & T8 != 0 { b |= b >> 1 & 0x5555; b |= b << 1 & 0xaaaa; b |= b >> 4 & 0x0f0f; b |= b << 4 & 0xf0f0; }
    b
}
/// Do block `a` of one macroblock and block `b` of another come from different places?
fn moved(p: &Info, a: usize, o: &Info, b: usize) -> bool {
    let far = |x: [i16; 2], y: [i16; 2]| (x[0] as i32 - y[0] as i32).unsigned_abs() >= 4 || (x[1] as i32 - y[1] as i32).unsigned_abs() >= 4;
    let q = |i: usize| (i >> 3) * 2 + (i >> 1 & 1);
    let (a0, a1, b0, b1) = (p.rid[0][q(a)], p.rid[1][q(a)], o.rid[0][q(b)], o.rid[1][q(b)]);
    let (m0, m1, n0, n1) = (p.mv[0][a], p.mv[1][a], o.mv[0][b], o.mv[1][b]);
    // an unused list has no vector to compare: both are zero there
    !(a0 == b0 && a1 == b1 && !far(m0, n0) && !far(m1, n1) || a0 == b1 && a1 == b0 && !far(m0, n1) && !far(m1, n0))
}
/// Smooth the block edges of one macroblock row, and the edge to the row above.
pub fn deblock_row(p: &mut Pic, my: usize) {
    let mw = p.mw;
    let planes = [p.f.plane(0), p.f.plane(1), p.f.plane(2)];
    let d: &mut [u8] = &mut p.f.px;
    for mx in 0..mw {
        let m = (my & 1) * mw + mx;
        let t = &p.info[m];
        if t.sl == LOST { continue; }
        let (idc, oa, ob, cq) = p.par[t.sl as usize];
        if idc == 1 { continue; }
        let bits = coded(t);
        for dir in 0..2 {
            // dir 0: vertical edges
            let n = if dir == 0 { if mx == 0 { None } else { Some(&p.info[m - 1]) } } else if my == 0 { None } else { Some(&p.info[(my & 1 ^ 1) * mw + mx]) };
            for e in (0..4).step_by(if t.ty & T8 != 0 { 2 } else { 1 }) {
                let o = if e != 0 { t } else { match n { Some(n) if n.sl != LOST && (idc != 2 || n.sl == t.sl) => n, _ => continue } };
                // how strongly each of the four pieces is filtered
                let mut bs = [if e == 0 { 4 } else { 3 }; 4];
                if (t.ty | o.ty) & INTRA == 0 {
                    let z = (e + 3) & 3;
                    let at = if e == 0 { coded(o) } else { bits };
                    let column = |b: u16, x: usize| { let v = b >> x & 0x1111; (v | v >> 3 | v >> 6 | v >> 9) & 15 };
                    let two = if dir == 0 { column(bits, e) | column(at, z) } else { (bits >> (e * 4) | at >> (z * 4)) & 15 };
                    // motion changes where its areas end, and nowhere else
                    let g = if e == 0 { t.grain.max(o.grain) } else { t.grain };
                    let mut one = 0;
                    if e == 0 || g == 2 || g == 1 && e == 2 { let n = 4 >> g; for k in (0..4).step_by(n) { let (a, b) = if dir == 0 { (k * 4 + e, k * 4 + z) } else { (e * 4 + k, z * 4 + k) }; if moved(t, a, o, b) { one |= ((1 << n) - 1) << k; } } }
                    if one | two == 0 { continue; }
                    for k in 0..4 { bs[k] = if two >> k & 1 != 0 { 2 } else { one >> k & 1 }; }
                }
                let strong = bs[0] == 4;
                let q = |v: i32| -> (usize, i16, i16) { let i = (v + oa).clamp(0, 51) as usize; (i, ALPHA[i] as i16, BETA[(v + ob).clamp(0, 51) as usize] as i16) };
                let tc = |i: usize| bs.map(|b| match b { 0 => -1, 4 => 0, _ => TC0[i][b as usize - 1] as i16 });
                let (i, a, b) = q((t.qp as i32 + o.qp as i32 + 1) >> 1);
                if a != 0 && b != 0 {
                    let (po, st) = planes[0];
                    let at = po + (my * 16 + if dir == 0 { 0 } else { e * 4 }) * st + mx * 16 + if dir == 0 { e * 4 } else { 0 };
                    let [k, l, m, n] = tc(i);
                    let tc = [k, k, k, k, l, l, l, l, m, m, m, m, n, n, n, n];
                    let go = if strong { smooth::<true, false> } else { smooth::<false, false> };
                    if dir == 0 {
                        let mut v = columns(&std::array::from_fn(|y| *row::<8>(d, at + y * st - 4)));
                        if go(&mut v, &[a; 16], &[b; 16], &tc) { let r = lines(&v); for y in 0..16 { d[at + y * st - 4..][..8].copy_from_slice(&r[y]); } }
                    } else {
                        let mut v: Edge = std::array::from_fn(|y| *row::<16>(d, at + y * st - 4 * st));
                        if go(&mut v, &[a; 16], &[b; 16], &tc) { for y in 1..7 { d[at + y * st - 4 * st..][..16].copy_from_slice(&v[y]); } }
                    }
                }
                if e & 1 == 0 {
                    // both chroma planes at once, eight places in each
                    let c = [0, 1].map(|c| { let q2 = |v: u8| QPC[(v as i32 + cq[c]).clamp(0, 51) as usize] as i32; q((q2(t.qp) + q2(o.qp) + 1) >> 1) });
                    if c.iter().all(|c| c.1 == 0 || c.2 == 0) { continue; }
                    let both = |a: i16, b: i16| [a, a, a, a, a, a, a, a, b, b, b, b, b, b, b, b];
                    let ([k, l, m, n], [q, r, s, u]) = (tc(c[0].0), tc(c[1].0));
                    let (a, b, tc) = (both(c[0].1, c[1].1), both(c[0].2, c[1].2), [k, k, l, l, m, m, n, n, q, q, r, r, s, s, u, u]);
                    let st = planes[1].1;
                    let at = [1, 2].map(|c| planes[c].0 + (my * 8 + if dir == 0 { 0 } else { e * 2 }) * st + mx * 8 + if dir == 0 { e * 2 } else { 0 });
                    let go = if strong { smooth::<true, true> } else { smooth::<false, true> };
                    if dir == 0 {
                        let mut v = columns(&std::array::from_fn(|y| *row::<8>(d, at[y / 8] + y % 8 * st - 4)));
                        if go(&mut v, &a, &b, &tc) { for y in 0..16 { let i = at[y / 8] + y % 8 * st; d[i - 1] = v[3][y]; d[i] = v[4][y]; } }
                    } else {
                        let mut v: Edge = [[0; 16]; 8];
                        for y in 2..6 { for c in 0..2 { v[y][c * 8..][..8].copy_from_slice(&d[at[c] + y * st - 4 * st..][..8]); } }
                        if go(&mut v, &a, &b, &tc) { for y in 3..5 { for c in 0..2 { d[at[c] + y * st - 4 * st..][..8].copy_from_slice(&v[y][c * 8..][..8]); } } }
                    }
                }
            }
        }
    }
}
