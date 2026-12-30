// Parts follow HM, the reference software of H.265 (BSD-3-Clause), see NOTICE
//! The arithmetic decoder, and the coefficients of a block, where most of its time goes.
use super::tables::*;
use crate::h264::tables::{LPS, NEXT_LPS};

/// The arithmetic decoder with its contexts: state * 2 + most probable symbol. `v` holds what was read and not used up yet; its last `n` bits are not needed so far.
pub struct Cabac { d: Vec<u8>, p: usize, range: u32, v: u64, n: i32, pub cx: [u8; CONTEXTS] }
impl Default for Cabac { fn default() -> Cabac { Cabac { d: vec![], p: 0, range: 510, v: 0, n: 0, cx: [0; CONTEXTS] } } }
/// [state * 2 + mps, and 128 more if the less probable symbol came]
static NEXT: [u8; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 128 {
        let (s, m) = (i as u8 >> 1, i as u8 & 1);
        t[i] = (if s < 62 { s + 1 } else { s }) << 1 | m;
        t[i + 128] = NEXT_LPS[s as usize] << 1 | if s == 0 { 1 - m } else { m };
        i += 1;
    }
    t
};
/// The less probable part of the range, with the state first
static LESS: [[u8; 4]; 64] = { let mut t = [[0; 4]; 64]; let mut i = 0; while i < 64 { let mut k = 0; while k < 4 { t[i][k] = LPS[i][k] as u8; k += 1; } i += 1; } t };
pub fn contexts(kind: usize, qp: i32) -> [u8; CONTEXTS] {
    std::array::from_fn(|i| {
        let v = INIT[kind][i] as i32;
        let p = ((((v >> 4) * 5 - 45) * qp.clamp(0, 51) >> 4) + ((v & 15) << 3) - 16).clamp(1, 126);
        if p <= 63 { (63 - p as u8) << 1 } else { (p as u8 - 64) << 1 | 1 }
    })
}
impl Cabac {
    /// Decode what starts at byte `p`.
    pub fn start(&mut self, d: Vec<u8>, p: usize) { self.d = d; self.p = p; self.begin(); }
    fn begin(&mut self) { self.range = 510; self.v = 0; self.n = -9; self.more(); }
    /// Read on, six bytes at a time; after the end come zeros.
    #[cold]
    #[inline(never)]
    fn more(&mut self) {
        let mut b = [0; 8];
        if let Some(s) = self.d.get(self.p..self.p + 8) { b.copy_from_slice(s); } else if let Some(s) = self.d.get(self.p..) { b[..s.len()].copy_from_slice(s); }
        self.v = self.v << 48 | u64::from_be_bytes(b) >> 16;
        self.p += 6;
        self.n += 48;
    }
    /// Far behind the end: that was no slice.
    pub fn over(&self) -> bool { self.p > self.d.len() + 16 }
    #[inline(always)] pub fn bit(&mut self, c: usize) -> u32 {
        let cx = &mut self.cx[c];
        let s = *cx & 127;
        let lps = LESS[(s >> 1) as usize][(self.range >> 6 & 3) as usize] as u32;
        let r = self.range - lps;
        let sc = (r as u64) << self.n;
        // which symbol comes is what nobody can guess, so there is no branch
        let less = (self.v >= sc) as u32;
        let m = less.wrapping_neg();
        self.v -= sc & m as i32 as i64 as u64;
        let r = r ^ (r ^ lps) & m;
        *cx = NEXT[(s as u32 + (less << 7)) as usize & 255];
        let k = r.leading_zeros() as i32 - 23;
        self.range = r << k;
        self.n -= k;
        if self.n < 0 { self.more(); }
        s as u32 & 1 ^ less
    }
    #[inline(always)] pub fn raw(&mut self) -> u32 {
        self.n -= 1;
        if self.n < 0 { self.more(); }
        let sc = (self.range as u64) << self.n;
        let b = (self.v >= sc) as u64;
        self.v -= sc & b.wrapping_neg();
        b as u32
    }
    /// Several bits that are as likely as not
    #[inline(always)] pub fn raws(&mut self, n: u32) -> u32 { let mut v = 0; for _ in 0..n { v = v << 1 | self.raw(); } v }
    pub fn last(&mut self) -> bool {
        self.range -= 2;
        let sc = (self.range as u64) << self.n;
        if self.v >= sc { return true; }
        if self.range < 256 { self.range <<= 1; self.n -= 1; if self.n < 0 { self.more(); } }
        false
    }
    /// After `last` said yes: the code ends with the bits that were read ahead, and something else starts at the next byte.
    fn rest(&self) -> usize { (self.p * 8 - self.n as usize).div_ceil(8) }
    /// Another piece of code follows.
    pub fn again(&mut self) { self.p = self.rest(); self.begin(); }
    /// Raw samples follow, and then the code goes on.
    pub fn bytes(&mut self, n: usize) -> Option<Vec<u8>> { let i = self.rest(); let v = self.d.get(i..i + n)?.to_vec(); self.p = i + n; self.begin(); Some(v) }
    /// Exp-Golomb code of order k
    pub fn golomb(&mut self, mut k: u32) -> u32 { let mut v = 0u32; while k < 31 && self.raw() == 1 { v += 1 << k; k += 1; } v + self.raws(k) }
    /// Ones until a zero comes, at most `max`
    pub fn ones(&mut self, max: u32) -> u32 { let mut v = 0; while v < max && self.raw() == 1 { v += 1; } v }
    fn remaining(&mut self, rice: u32) -> i32 {
        let n = self.ones(24);
        if n <= 3 { (n << rice | self.raws(rice)) as i32 } else { ((((1u32 << (n - 3)) + 2) << rice).wrapping_add(self.raws(n - 3 + rice))) as i32 & 0xffffff }
    }
}

/// What has to be known about a block besides its bits
pub struct Block<'a> {
    pub log: u32, pub chroma: bool, /* order of the coefficients */ pub scan: usize, /* the sign of one coefficient can hide in their sum */ pub hide: bool,
    /// factor and shift of the quantiser, or no quantiser at all; lists of factors: a square of 8x8 or less, and the first one
    pub scale: i32, pub raw: bool, pub list: Option<(&'a [u8; 64], u8)>,
}
/// Read the coefficients of a block into `co`, which is all zeros before that, and is as wide as the block. The answer: how many columns and rows may have something.
pub fn residual(c: &mut Cabac, b: &Block, co: &mut [i16; 1024]) -> Option<(usize, usize)> {
    let (log, ch) = (b.log, b.chroma as usize);
    let (off, shift) = if ch == 1 { (15, log - 2) } else { (3 * (log - 2) + ((log - 1) >> 2), (log + 1) >> 2) };
    let most = 2 * log - 1;
    let prefix = |c: &mut Cabac, at: usize| { let mut n = 0; while n < most && c.bit(at + (off + (n >> shift)) as usize) == 1 { n += 1; } n };
    let (px, py) = (prefix(c, LAST_X), prefix(c, LAST_Y));
    let whole = |c: &mut Cabac, p: u32| if p > 3 { let n = (p >> 1) - 1; ((2 + (p & 1)) << n) + c.raws(n) } else { p };
    let (mut lx, mut ly) = (whole(c, px) as usize, whole(c, py) as usize);
    if b.scan == 2 { std::mem::swap(&mut lx, &mut ly); }
    let inner = &INNER[b.scan];
    // squares of 4x4 in their order, and the place of the last coefficient in it
    let outer: &[(u8, u8)] = match log { 2 => &DIAG2[..1], 3 => &OUTER2[b.scan], 4 => &DIAG4, _ => &DIAG8 };
    let last = (lx as u8 >> 2, ly as u8 >> 2);
    let end = outer.iter().position(|s| *s == last)?;
    let place = inner.iter().position(|s| *s == (lx as u8 & 3, ly as u8 & 3))?;
    let add = if b.raw { 0 } else { 1i64 << (log + 2) };
    let sig = SIG + if ch == 1 { 27 } else { 0 };
    // a bit for each square that has coefficients, with an empty border
    let mut has = [0u16; 9];
    let (mut wide, mut high) = (0, 0);
    let mut heat = 1;
    for i in (0..=end).rev() {
        let (sx, sy) = (outer[i].0 as usize, outer[i].1 as usize);
        let near = (has[sy] >> (sx + 1) & 1) as usize | ((has[sy + 1] >> sx & 1) as usize) << 1;
        let mut found = [0u8; 16];
        let mut n = 0;
        // the last coefficient is known, and so is that of a square of which it was said that it has some and none came
        let (mut k, mut infer) = (16, false);
        if i == end { found[0] = place as u8; n = 1; k = place; }
        else if i > 0 { if c.bit(CSBF + ch * 2 + (near != 0) as usize) == 0 { continue; } infer = true; }
        has[sy] |= 1 << sx;
        let at = if log == 2 { &SIG_4X4 } else { &SIG_AT[near] };
        let base = sig + if log == 2 { 0 } else if ch == 1 { if log == 3 { 9 } else { 12 } } else { (if i > 0 { 3 } else { 0 }) + if log == 3 { if b.scan == 0 { 9 } else { 15 } } else { 21 } };
        while k > 1 {
            k -= 1;
            let (x, y) = inner[k];
            let s = c.bit(base + at[(y * 4 + x) as usize & 15] as usize);
            found[n & 15] = k as u8;
            n += s as usize;
        }
        if k == 1 {
            let s = if infer && n == 0 { 1 } else if i == 0 { c.bit(sig) } else { c.bit(base + at[0] as usize) };
            if s == 1 { found[n & 15] = 0; n += 1; }
        }
        if n == 0 { continue; }
        // bigger than one, for eight of them; bigger than two, for one
        let set = if i == 0 || ch == 1 { 0 } else { 2 } + (i != end && heat == 0) as usize;
        heat = 1;
        let mut lev = [1i32; 16];
        let mut two = 16;
        for m in 0..n.min(8) {
            if c.bit(G1 + ch * 16 + set * 4 + heat) == 1 { lev[m] = 2; heat = 0; if two == 16 { two = m; } } else if heat > 0 && heat < 3 { heat += 1; }
        }
        if two < 16 && c.bit(G2 + ch * 4 + set) == 1 { lev[two] = 3; }
        let hidden = b.hide && found[0] as i32 - found[n - 1] as i32 > 3;
        let k = n - hidden as usize;
        let mut signs = c.raws(k as u32) << (32 - k as u32);
        let (mut rice, mut sum) = (0, 0);
        for m in 0..n {
            let mut v = lev[m];
            // could it be bigger than what was said so far?
            if v == if m == two { 3 } else if m < 8 { 2 } else { 1 } { v += c.remaining(rice); if v > 3 << rice { rice = (rice + 1).min(4); } }
            sum += v;
            if signs >> 31 != 0 { v = -v; }
            signs <<= 1;
            if m == n - 1 && hidden && sum & 1 == 1 { v = -v; }
            let (x, y) = inner[found[m] as usize & 15];
            let (x, y) = (sx * 4 + x as usize, sy * 4 + y as usize);
            let v = v.clamp(-32768, 32767);
            let v = if b.raw { v } else {
                let f = match b.list { None => 16, Some((l, dc)) => if x + y == 0 && log > 3 { dc as i64 } else { let s = log.saturating_sub(3); l[if log == 2 { y * 4 + x } else { (y >> s) * 8 + (x >> s) } & 63] as i64 } };
                ((v as i64 * f * b.scale as i64 + add) >> (log + 3)).clamp(-32768, 32767) as i32
            };
            co[(y << log) + x & 1023] = v as i16;
        }
        wide = wide.max(sx);
        high = high.max(sy);
    }
    Some((wide * 4 + 4, high * 4 + 4))
}
