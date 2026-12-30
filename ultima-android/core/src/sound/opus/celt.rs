// Parts follow libopus (BSD-3-Clause), see NOTICE
//! The part of Opus for music: bands of a cosine transform, each a direction on a sphere and how loud it is. After the reference decoder of RFC 6716.
use super::ec::Ec;
use super::tab::*;

const NB: usize = 21;
const OVER: usize = 120;
/// So much of what was heard is kept, for the filter that brings out the pitch
const PAST: usize = 1088;
const MEANS: [f32; 25] = [6.4375, 6.25, 5.75, 5.3125, 5.0625, 4.8125, 4.5, 4.375, 4.875, 4.6875, 4.5625, 4.4375, 4.875, 4.625, 4.3125, 4.5, 4.375, 4.625, 4.75, 4.4375, 3.75, 3.75, 3.75, 3.75, 3.75];
const TF: [[i32; 8]; 4] = [[0, -1, 0, -1, 0, -1, 0, -1], [0, -1, 0, -2, 1, 0, 1, -1], [0, -2, 0, -3, 2, 0, 1, -1], [0, -2, 0, -3, 3, 0, 1, -1]];
const TRIM: [u8; 11] = [126, 124, 119, 109, 87, 41, 19, 9, 4, 2, 0];
const SPREAD: [u8; 4] = [25, 23, 2, 0];
const ORDER: [usize; 30] = [1, 0, 3, 0, 2, 1, 7, 0, 4, 3, 6, 1, 5, 2, 15, 0, 8, 7, 12, 3, 11, 4, 14, 1, 9, 6, 13, 2, 10, 5];
fn band(i: usize) -> usize { BANDS[i] as usize }
fn lcg(s: u32) -> u32 { s.wrapping_mul(1664525).wrapping_add(1013904223) }
fn mul16(a: i32, b: i32) -> i32 { (16384 + a as i16 as i32 * b as i16 as i32) >> 15 }
/// Exact in every bit, as what follows is counted with it
fn cosine(x: i32) -> i32 { let x2 = (4096 + x * x) >> 13; 1 + (32767 - x2) + mul16(x2, -7651 + mul16(x2, 8277 + mul16(-626, x2))) }
fn log2tan(s: i32, c: i32) -> i32 { let l = |v: i32| 32 - (v as u32).leading_zeros() as i32; let (lc, ls) = (l(c), l(s)); let (c, s) = (c << (15 - lc), s << (15 - ls)); (ls - lc) * 2048 + mul16(s, mul16(s, -2597) + 7932) - mul16(c, mul16(c, -2597) + 7932) }

// ---- how many ways there are to put k pulses into n places ----
struct Ways(Vec<[u32; 178]>);
impl Ways {
    fn new() -> Ways { let mut u = vec![[0u32; 178]; 15]; u[0][0] = 1; for n in 1..15 { for k in 1..178 { u[n][k] = u[n - 1][k].wrapping_add(u[n][k - 1]).wrapping_add(u[n - 1][k - 1]); } } Ways(u) }
    #[inline] fn u(&self, n: usize, k: usize) -> u32 { if n < k { self.0[n.min(14)][k.min(177)] } else { self.0[k.min(14)][n.min(177)] } }
    /// Which of them it is; answers the sum of the squares
    fn pulses(&self, y: &mut [i32], k: usize, ec: &mut Ec) -> f32 {
        let (mut n, mut k) = (y.len(), k);
        let mut i = ec.uint(self.u(n, k).wrapping_add(self.u(n, k + 1)));
        let mut yy = 0i64;
        let mut at = 0;
        let mut put = |v: i32, neg: bool| { y[at] = if neg { -v } else { v }; at += 1; yy += (v * v) as i64; };
        while n > 2 {
            let p = self.u(n, k + 1);
            let neg = i >= p;
            if neg { i -= p; }
            let k0 = k;
            while self.u(n, k) > i { k -= 1; }
            i -= self.u(n, k);
            put((k0 - k) as i32, neg);
            n -= 1;
        }
        let p = 2 * k as u32 + 1;
        let neg = i >= p;
        if neg { i -= p; }
        let k0 = k;
        k = ((i + 1) >> 1) as usize;
        if k > 0 { i -= 2 * k as u32 - 1; }
        put((k0 - k) as i32, neg);
        put(k as i32, i != 0);
        yy as f32
    }
}

// ---- the transform ----
struct Fft { n: usize, tw: Vec<(f32, f32)>, fac: Vec<usize> }
impl Fft {
    fn new(n: usize) -> Fft { let (mut m, mut fac) = (n, vec![]); for p in [4, 2, 3, 5] { while m % p == 0 { fac.push(p); m /= p; } } Fft { n, tw: (0..n).map(|i| { let a = -std::f64::consts::TAU * i as f64 / n as f64; (a.cos() as f32, a.sin() as f32) }).collect(), fac } }
    fn run(&self, x: &[(f32, f32)], o: &mut [(f32, f32)]) { self.part(x, 1, o, 0); }
    fn part(&self, x: &[(f32, f32)], step: usize, o: &mut [(f32, f32)], f: usize) {
        let n = o.len();
        if n == 1 { o[0] = x[0]; return; }
        let p = self.fac[f];
        let m = n / p;
        for k in 0..p { self.part(&x[k * step..], step * p, &mut o[k * m..(k + 1) * m], f + 1); }
        let mul = |a: (f32, f32), b: (f32, f32)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
        for i in 0..m {
            let mut t = [(0f32, 0f32); 5];
            t[0] = o[i];
            for k in 1..p { t[k] = mul(o[i + k * m], self.tw[i * k * step]); }
            match p {
                2 => { o[i] = (t[0].0 + t[1].0, t[0].1 + t[1].1); o[i + m] = (t[0].0 - t[1].0, t[0].1 - t[1].1); }
                4 => {
                    let (a, b) = ((t[0].0 + t[2].0, t[0].1 + t[2].1), (t[0].0 - t[2].0, t[0].1 - t[2].1));
                    let (c, d) = ((t[1].0 + t[3].0, t[1].1 + t[3].1), (t[1].0 - t[3].0, t[1].1 - t[3].1));
                    o[i] = (a.0 + c.0, a.1 + c.1); o[i + m] = (b.0 + d.1, b.1 - d.0); o[i + 2 * m] = (a.0 - c.0, a.1 - c.1); o[i + 3 * m] = (b.0 - d.1, b.1 + d.0);
                }
                _ => for j in 0..p { let mut s = t[0]; for k in 1..p { let v = mul(t[k], self.tw[j * k % p * (self.n / p)]); s = (s.0 + v.0, s.1 + v.1); } o[i + j * m] = s; },
            }
        }
    }
}
struct Mdct { fft: Fft, trig: Vec<f32>, a: Vec<(f32, f32)>, b: Vec<(f32, f32)> }
impl Mdct {
    /// For `n2` numbers
    fn new(n2: usize) -> Mdct { Mdct { fft: Fft::new(n2 / 2), trig: (0..n2).map(|i| (std::f64::consts::PI * (i as f64 + 0.125) / n2 as f64).cos() as f32).collect(), a: vec![(0., 0.); n2 / 2], b: vec![(0., 0.); n2 / 2] } }
    /// Every `step`th number of `x`; out[..OVER] holds the end of what came before.
    fn back(&mut self, x: &[f32], step: usize, out: &mut [f32], win: &[f32]) {
        let (n4, n2) = (self.fft.n, self.fft.n * 2);
        let t = &self.trig;
        for i in 0..n4 { let (p, q) = (x[2 * i * step], x[(n2 - 1 - 2 * i) * step]); self.a[i] = (p * t[i] - q * t[n4 + i], q * t[i] + p * t[n4 + i]); }
        self.fft.run(&self.a, &mut self.b);
        let y = &mut out[OVER / 2..OVER / 2 + n2];
        // (im, re) of each, turned, from both ends
        for i in 0..n4 { let (im, re) = self.b[i]; y[2 * i] = re * t[i] + im * t[n4 + i]; y[n2 - 1 - 2 * i] = re * t[n4 + i] - im * t[i]; }
        for i in 0..OVER / 2 { let (a, b) = (out[OVER - 1 - i], out[i]); let (w1, w2) = (win[i], win[OVER - 1 - i]); out[i] = w2 * b - w1 * a; out[OVER - 1 - i] = w1 * b + w2 * a; }
    }
}

// ---- the bands ----
struct Ctx<'a, 'b> { ec: &'a mut Ec<'b>, ways: &'a Ways, i: usize, intensity: usize, spread: usize, tf: i32, left: i32, seed: u32 }
struct Theta { inv: bool, mid: i32, side: i32, delta: i32, theta: i32, used: i32 }
fn haar(x: &mut [f32], n0: usize, stride: usize) { for i in 0..stride { for j in 0..n0 >> 1 { let (p, q) = (stride * 2 * j + i, stride * (2 * j + 1) + i); let (a, b) = (0.70710678 * x[p], 0.70710678 * x[q]); x[p] = a + b; x[q] = a - b; } } }
fn weave(x: &mut [f32], n0: usize, stride: usize, hadamard: bool, back: bool) {
    let n = n0 * stride;
    let mut t = [0f32; 176];
    for i in 0..stride { let o = if hadamard { ORDER[stride - 2 + i] } else { i }; for j in 0..n0 { if back { t[j * stride + i] = x[o * n0 + j]; } else { t[o * n0 + j] = x[j * stride + i]; } } }
    x[..n].copy_from_slice(&t[..n]);
}
fn renorm(x: &mut [f32], gain: f32) { let e = 1e-15 + x.iter().map(|v| v * v).sum::<f32>(); let g = gain / e.sqrt(); for v in x { *v *= g; } }
fn turn1(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    let mut at = |i: usize| { let (a, b) = (x[i], x[i + stride]); x[i + stride] = c * b + s * a; x[i] = c * a - s * b; };
    for i in 0..len.saturating_sub(stride) { at(i); }
    for i in (0..(len as i32 - 2 * stride as i32).max(0) as usize).rev() { at(i); }
}
fn unturn(x: &mut [f32], stride: usize, k: usize, spread: usize) {
    let len = x.len();
    if 2 * k >= len || spread == 0 { return; }
    let g = len as f32 / (len + [15, 10, 5][spread - 1] * k) as f32;
    let th = 0.5 * g * g;
    let (c, s) = ((0.5 * std::f32::consts::PI * th).cos(), (0.5 * std::f32::consts::PI * (1. - th)).cos());
    let mut s2 = 0;
    if len >= 8 * stride { s2 = 1; while (s2 * s2 + s2) * stride + (stride >> 2) < len { s2 += 1; } }
    let n = len / stride;
    for p in x.chunks_exact_mut(n).take(stride) { if s2 > 0 { turn1(p, s2, s, c); } turn1(p, 1, c, s); }
}
fn cache(lm: i32, i: usize) -> &'static [u8] { &CACHE_BITS[CACHE_INDEX[(lm + 1) as usize * NB + i] as usize..] }
impl Ctx<'_, '_> {
    /// How the loudness is shared between two halves, or two sides
    fn theta(&mut self, n: usize, b: &mut i32, bb: usize, b0: usize, lm: i32, stereo: bool, fill: &mut u32) -> Theta {
        let cap = LOGN[self.i] + lm * 8;
        let off = (cap >> 1) - if stereo && n == 2 { 16 } else { 4 };
        let mut qn = {
            const E: [i32; 8] = [16384, 17866, 19483, 21247, 23170, 25267, 27554, 30048];
            let n2 = 2 * n as i32 - 1 - (stereo && n == 2) as i32;
            let qb = ((*b + n2 * off) / n2).min(*b - cap - 32).min(64);
            if qb < 4 { 1 } else { ((E[qb as usize & 7] >> (14 - (qb >> 3))) + 1) >> 1 << 1 }
        };
        if stereo && self.i >= self.intensity { qn = 1; }
        let tell = self.ec.frac();
        let (mut theta, mut inv) = (0i32, false);
        if qn != 1 {
            if stereo && n > 2 {
                let x0 = qn / 2;
                let ft = 3 * (x0 + 1) + x0;
                let (fs, e) = self.ec.decode(ft as u32);
                let fs = fs as i32;
                let x = if fs < (x0 + 1) * 3 { fs / 3 } else { x0 + 1 + fs - (x0 + 1) * 3 };
                let (a, z) = if x <= x0 { (3 * x, 3 * (x + 1)) } else { (x - 1 - x0 + (x0 + 1) * 3, x - x0 + (x0 + 1) * 3) };
                self.ec.update(e, a as u32, z as u32, ft as u32);
                theta = x;
            } else if b0 > 1 || stereo { theta = self.ec.uint(qn as u32 + 1) as i32; } else {
                let h = qn >> 1;
                let ft = (h + 1) * (h + 1);
                let (fm, e) = self.ec.decode(ft as u32);
                let fm = fm as i32;
                let root = |v: i32| { let mut r = (v as f64).sqrt() as i32; while r * r > v { r -= 1; } while (r + 1) * (r + 1) <= v { r += 1; } r };
                let (fs, fl);
                if fm < h * (h + 1) >> 1 { theta = (root(8 * fm + 1) - 1) >> 1; fs = theta + 1; fl = theta * (theta + 1) >> 1; }
                else { theta = (2 * (qn + 1) - root(8 * (ft - fm - 1) + 1)) >> 1; fs = qn + 1 - theta; fl = ft - ((qn + 1 - theta) * (qn + 2 - theta) >> 1); }
                self.ec.update(e, fl as u32, (fl + fs) as u32, ft as u32);
            }
            theta = theta * 16384 / qn;
        } else if stereo { if *b > 16 && self.left > 16 { inv = self.ec.logp(2); } }
        let used = self.ec.frac() - tell;
        *b -= used;
        let all = (1u32 << bb) - 1;
        let (mid, side, delta) = match theta {
            0 => { *fill &= all; (32767, 0, -16384) }
            16384 => { *fill &= all << bb; (0, 32767, 16384) }
            t => { let (m, s) = (cosine(t), cosine(16384 - t)); (m, s, mul16((n as i32 - 1) << 7, log2tan(s, m))) }
        };
        Theta { inv, mid, side, delta, theta, used }
    }
    /// One place: only a sign
    fn one(&mut self) -> f32 { let mut s = false; if self.left >= 8 { s = self.ec.bits(1) != 0; self.left -= 8; } if s { -1. } else { 1. } }
    fn partition(&mut self, x: &mut [f32], b: i32, bb: usize, low: Option<&[f32]>, lm: i32, gain: f32, fill: u32) -> u32 {
        let (mut n, mut b, mut bb, mut lm, mut fill, b0) = (x.len(), b, bb, lm, fill, bb);
        let c = cache(lm, self.i);
        if lm != -1 && b > c[c[0] as usize] as i32 + 12 && n > 2 {
            n >>= 1;
            lm -= 1;
            if bb == 1 { fill = fill & 1 | fill << 1; }
            bb = (bb + 1) >> 1;
            let t = self.theta(n, &mut b, bb, b0, lm, false, &mut fill);
            let (mid, side) = (t.mid as f32 / 32768., t.side as f32 / 32768.);
            let mut delta = t.delta;
            if b0 > 1 && t.theta & 0x3fff != 0 { if t.theta > 8192 { delta -= delta >> (4 - lm); } else { delta = 0.min(delta + ((n as i32) << 3 >> (5 - lm))); } }
            let mut mb = 0.max(b.min((b - delta) / 2));
            let mut sb = b - mb;
            self.left -= t.used;
            let (l1, l2) = match low { Some(l) => (Some(&l[..n]), Some(&l[n..])), None => (None, None) };
            let (p, q) = x.split_at_mut(n);
            let was = self.left;
            let cm;
            if mb >= sb {
                let a = self.partition(p, mb, bb, l1, lm, gain * mid, fill);
                let r = mb - (was - self.left);
                if r > 24 && t.theta != 0 { sb += r - 24; }
                cm = a | self.partition(q, sb, bb, l2, lm, gain * side, fill >> bb) << (b0 >> 1);
            } else {
                let a = self.partition(q, sb, bb, l2, lm, gain * side, fill >> bb) << (b0 >> 1);
                let r = sb - (was - self.left);
                if r > 24 && t.theta != 16384 { mb += r - 24; }
                cm = a | self.partition(p, mb, bb, l1, lm, gain * mid, fill);
            }
            return cm;
        }
        // as many pulses as the bits are good for
        let bits = |q: usize| if q == 0 { 0 } else { c[q] as i32 + 1 };
        let (mut lo, mut hi, w) = (0usize, c[0] as usize, b - 1);
        for _ in 0..6 { let m = (lo + hi + 1) >> 1; if c[m] as i32 >= w { hi = m; } else { lo = m; } }
        let mut q = if w - if lo == 0 { -1 } else { c[lo] as i32 } <= c[hi] as i32 - w { lo } else { hi };
        self.left -= bits(q);
        while self.left < 0 && q > 0 { self.left += bits(q); q -= 1; self.left -= bits(q); }
        if q != 0 {
            let k = if q < 8 { q } else { (8 + (q & 7)) << ((q >> 3) - 1) };
            let mut y = [0i32; 176];
            let yy = self.ways.pulses(&mut y[..n], k, self.ec);
            let g = gain / yy.sqrt();
            for (x, y) in x.iter_mut().zip(&y) { *x = *y as f32 * g; }
            unturn(x, bb, k, self.spread);
            if bb <= 1 { return 1; }
            return y[..n].chunks_exact(n / bb).enumerate().fold(0, |m, (i, p)| m | (p.iter().any(|v| *v != 0) as u32) << i);
        }
        let all = (1u32 << bb) - 1;
        fill &= all;
        if fill == 0 { x.fill(0.); return 0; }
        let cm = match low {
            None => { for v in x.iter_mut() { self.seed = lcg(self.seed); *v = (self.seed as i32 >> 20) as f32; } all }
            // what lies below, with a little noise
            Some(l) => { for (v, l) in x.iter_mut().zip(l) { self.seed = lcg(self.seed); *v = l + if self.seed & 0x8000 != 0 { 1. / 256. } else { -1. / 256. }; } fill }
        };
        renorm(x, gain);
        cm
    }
    fn band(&mut self, x: &mut [f32], b: i32, bb: usize, low: Option<&[f32]>, lm: i32, out: Option<&mut [f32]>, gain: f32, fill: u32) -> u32 {
        let (n0, mut bb, mut fill, mut tf) = (x.len(), bb, fill, self.tf);
        let long = bb == 1;
        if n0 == 1 { x[0] = self.one(); if let Some(o) = out { o[0] = x[0]; } return 1; }
        let mut nb = n0 / bb;
        let again = tf.max(0) as usize;
        let mut room = [0f32; 176];
        let has = low.is_some();
        let l = &mut room[..n0];
        if let Some(p) = low { l.copy_from_slice(&p[..n0]); }
        for k in 0..again {
            const T: [u32; 16] = [0, 1, 1, 1, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3];
            if has { haar(l, n0 >> k, 1 << k); }
            fill = T[fill as usize & 15] | T[fill as usize >> 4 & 15] << 2;
        }
        bb >>= again;
        nb <<= again;
        let mut split = 0;
        while nb & 1 == 0 && tf < 0 { if has { haar(l, nb, bb); } fill |= fill << bb; bb <<= 1; nb >>= 1; split += 1; tf += 1; }
        let (b1, nb1) = (bb, nb);
        if b1 > 1 && has { weave(l, nb >> again, b1 << again, long, false); }
        let mut cm = self.partition(x, b, bb, if has { Some(&room[..n0]) } else { None }, lm, gain, fill);
        if b1 > 1 { weave(x, nb >> again, b1 << again, long, true); }
        (nb, bb) = (nb1, b1);
        for _ in 0..split { bb >>= 1; nb <<= 1; cm |= cm >> bb; haar(x, nb, bb); }
        for k in 0..again { const T: [u32; 16] = [0, 3, 12, 15, 0x30, 0x33, 0x3c, 0x3f, 0xc0, 0xc3, 0xcc, 0xcf, 0xf0, 0xf3, 0xfc, 0xff]; cm = T[cm as usize & 15]; haar(x, n0 >> k, 1 << k); }
        bb <<= again;
        if let Some(o) = out { let n = (n0 as f32).sqrt(); for (o, x) in o.iter_mut().zip(x.iter()) { *o = n * x; } }
        cm & ((1 << bb) - 1)
    }
    fn stereo(&mut self, x: &mut [f32], y: &mut [f32], b: i32, bb: usize, low: Option<&[f32]>, lm: i32, out: Option<&mut [f32]>, fill: u32) -> u32 {
        let n = x.len();
        if n == 1 { x[0] = self.one(); y[0] = self.one(); if let Some(o) = out { o[0] = x[0]; } return 1; }
        let (first, mut fill, mut b) = (fill, fill, b);
        let t = self.theta(n, &mut b, bb, bb, lm, true, &mut fill);
        let (mid, side) = (t.mid as f32 / 32768., t.side as f32 / 32768.);
        let cm;
        if n == 2 {
            let sb = if t.theta != 0 && t.theta != 16384 { 8 } else { 0 };
            self.left -= t.used + sb;
            let c = t.theta > 8192;
            let s = if sb > 0 && self.ec.bits(1) != 0 { -1. } else { 1. };
            { let (p, q) = if c { (&mut *y, &mut *x) } else { (&mut *x, &mut *y) }; cm = self.band(p, b - sb, bb, low, lm, out, 1., first); q[0] = -s * p[1]; q[1] = s * p[0]; }
            for k in 0..2 { let (l, r) = (mid * x[k], side * y[k]); x[k] = l - r; y[k] = l + r; }
        } else {
            let mut mb = 0.max(b.min((b - t.delta) / 2));
            let mut sb = b - mb;
            self.left -= t.used;
            let was = self.left;
            if mb >= sb {
                let a = self.band(x, mb, bb, low, lm, out, 1., fill);
                let r = mb - (was - self.left);
                if r > 24 && t.theta != 0 { sb += r - 24; }
                cm = a | self.band(y, sb, bb, None, lm, None, side, fill >> bb);
            } else {
                let a = self.band(y, sb, bb, None, lm, None, side, fill >> bb);
                let r = sb - (was - self.left);
                if r > 24 && t.theta != 16384 { mb += r - 24; }
                cm = a | self.band(x, mb, bb, low, lm, out, 1., fill);
            }
            // from middle and side to left and right
            let (mut xp, mut e) = (0f32, 0f32);
            for (x, y) in x.iter().zip(y.iter()) { xp += x * y; e += y * y; }
            let (el, er) = (mid * mid + e - 2. * mid * xp, mid * mid + e + 2. * mid * xp);
            if er < 6e-4 || el < 6e-4 { y.copy_from_slice(x); } else { let (l, r) = (1. / el.sqrt(), 1. / er.sqrt()); for (x, y) in x.iter_mut().zip(y.iter_mut()) { let (a, b) = (mid * *x, *y); *x = l * (a - b); *y = r * (a + b); } }
        }
        if t.inv { for v in y { *v = -*v; } }
        cm
    }
}
/// How many bits each band gets
struct Share { pulses: [i32; NB], fine: [i32; NB], prio: [bool; NB], coded: usize, balance: i32, intensity: usize, dual: bool }
fn share(ec: &mut Ec, start: usize, end: usize, offs: &[i32; NB], cap: &[i32; NB], trim: i32, total: i32, c: usize, lm: usize) -> Share {
    let (ci, li) = (c as i32, lm as i32);
    let w = |j: usize| band(j + 1) as i32 - band(j) as i32;
    let mut total = total.max(0);
    let skip_rsv = if total >= 8 { 8 } else { 0 };
    total -= skip_rsv;
    let (mut int_rsv, mut dual_rsv, mut skip) = (0, 0, start);
    if c == 2 { int_rsv = LOG2_FRAC[end - start]; if int_rsv > total { int_rsv = 0; } else { total -= int_rsv; dual_rsv = if total >= 8 { 8 } else { 0 }; total -= dual_rsv; } }
    let (mut thresh, mut tilt) = ([0i32; NB], [0i32; NB]);
    for j in start..end { thresh[j] = (ci << 3).max((3 * w(j) << lm << 3) >> 4); tilt[j] = ci * w(j) * (trim - 5 - li) * (end - j - 1) as i32 * (1 << (lm + 3)) >> 6; if w(j) << lm == 1 { tilt[j] -= ci << 3; } }
    let vec = |v: usize, j: usize| { let b = ci * w(j) * ALLOC[v * NB + j] as i32 * (1 << lm) >> 2; if b > 0 { 0.max(b + tilt[j]) } else { b } };
    let (mut lo, mut hi) = (1i32, 10i32);
    while lo <= hi {
        let mid = (lo + hi) >> 1;
        let (mut done, mut sum) = (false, 0);
        for j in (start..end).rev() { let b = vec(mid as usize, j) + offs[j]; if b >= thresh[j] || done { done = true; sum += b.min(cap[j]); } else if b >= ci << 3 { sum += ci << 3; } }
        if sum > total { hi = mid - 1; } else { lo = mid + 1; }
    }
    let (hi, lo) = (lo as usize, lo as usize - 1);
    let (mut b1, mut b2) = ([0i32; NB], [0i32; NB]);
    for j in start..end {
        let mut a = vec(lo, j);
        // beyond the last line lies as much as a band can take, tilted, too
        let mut z = if hi >= 11 { if cap[j] > 0 { 0.max(cap[j] + tilt[j]) } else { cap[j] } } else { vec(hi, j) };
        if lo > 0 { a += offs[j]; }
        z += offs[j];
        if offs[j] > 0 { skip = j; }
        b1[j] = a;
        b2[j] = 0.max(z - a);
    }
    // between the two lines
    let floor = ci << 3;
    let (mut lo, mut hi) = (0, 64);
    for _ in 0..6 {
        let mid = (lo + hi) >> 1;
        let (mut done, mut sum) = (false, 0);
        for j in (start..end).rev() { let t = b1[j] + (mid * b2[j] >> 6); if t >= thresh[j] || done { done = true; sum += t.min(cap[j]); } else if t >= floor { sum += floor; } }
        if sum > total { hi = mid; } else { lo = mid; }
    }
    let (mut bits, mut sum, mut done) = ([0i32; NB], 0, false);
    for j in (start..end).rev() { let mut t = b1[j] + (lo * b2[j] >> 6); if t < thresh[j] && !done { t = if t >= floor { floor } else { 0 }; } else { done = true; } bits[j] = t.min(cap[j]); sum += bits[j]; }
    let e = |j: usize| band(j) as i32;
    let mut coded = end;
    loop {
        let j = coded - 1;
        if j <= skip { total += skip_rsv; break; }
        let left = total - sum;
        let span = e(coded) - e(start);
        let per = (left as u32 / span as u32) as i32;
        let rem = 0.max(left - span * per - (e(j) - e(start)));
        let mut b = bits[j] + per * w(j) + rem;
        if b >= thresh[j].max(floor + 8) { if ec.logp(1) { break; } sum += 8; b -= 8; }
        sum -= bits[j] + int_rsv;
        if int_rsv > 0 { int_rsv = LOG2_FRAC[j - start]; }
        sum += int_rsv;
        if b >= floor { sum += floor; bits[j] = floor; } else { bits[j] = 0; }
        coded -= 1;
    }
    let intensity = if int_rsv > 0 { start + ec.uint((coded + 1 - start) as u32) as usize } else { 0 };
    if intensity <= start { total += dual_rsv; dual_rsv = 0; }
    let dual = dual_rsv > 0 && ec.logp(1);
    let mut left = total - sum;
    let span = e(coded) - e(start);
    let per = (left as u32 / span as u32) as i32;
    left -= span * per;
    for j in start..coded { bits[j] += per * w(j); }
    for j in start..coded { let t = left.min(w(j)); bits[j] += t; left -= t; }
    let (mut fine, mut prio, mut balance, st) = ([0i32; NB], [false; NB], 0, (c > 1) as i32);
    for j in start..coded {
        let n = w(j) << lm;
        let bit = bits[j] + balance;
        let mut over;
        if n > 1 {
            over = 0.max(bit - cap[j]);
            bits[j] = bit - over;
            let den = ci * n + (c == 2 && n > 2 && !dual && j < intensity) as i32;
            let nl = den * (LOGN[j] + (li << 3));
            let mut off = (nl >> 1) - den * 21;
            if n == 2 { off += den << 3 >> 2; }
            if bits[j] + off < den * 2 << 3 { off += nl >> 2; } else if bits[j] + off < den * 3 << 3 { off += nl >> 3; }
            fine[j] = 0.max(bits[j] + off + (den << 2)) / den >> 3;
            if ci * fine[j] > bits[j] >> 3 { fine[j] = bits[j] >> st >> 3; }
            fine[j] = fine[j].min(8);
            prio[j] = fine[j] * (den << 3) >= bits[j] + off;
            bits[j] -= ci * fine[j] << 3;
        } else { over = 0.max(bit - (ci << 3)); bits[j] = bit - over; prio[j] = true; }
        if over > 0 { let x = (over >> (st + 3)).min(8 - fine[j]); fine[j] += x; let xb = x * ci << 3; prio[j] = xb >= over - balance; over -= xb; }
        balance = over;
    }
    for j in coded..end { fine[j] = bits[j] >> st >> 3; bits[j] = 0; prio[j] = fine[j] < 1; }
    Share { pulses: bits, fine, prio, coded, balance, intensity, dual }
}
/// Brings out what comes back after `t` samples; from one setting to another over the first `over`
fn comb(y: &mut [f32], at: usize, n: usize, (t0, t1): (usize, usize), (g0, g1): (f32, f32), (s0, s1): (usize, usize), win: &[f32], over: usize) {
    if g0 == 0. && g1 == 0. { return; }
    const G: [[f32; 3]; 3] = [[0.306640625, 0.2170410156, 0.1296386719], [0.4638671875, 0.2680664062, 0.], [0.7998046875, 0.1000976562, 0.]];
    let (t0, t1) = (t0.max(15), t1.max(15));
    let (a, b) = (G[s0].map(|v| v * g0), G[s1].map(|v| v * g1));
    let over = if g0 == g1 && t0 == t1 && s0 == s1 { 0 } else { over };
    let tap = |y: &[f32], i: usize, t: usize, g: &[f32; 3]| g[0] * y[i - t] + g[1] * (y[i - t + 1] + y[i - t - 1]) + g[2] * (y[i - t + 2] + y[i - t - 2]);
    for i in 0..over { let f = win[i] * win[i]; let p = at + i; y[p] += (1. - f) * tap(y, p, t0, &a) + f * tap(y, p, t1, &b); }
    if g1 != 0. { for p in at + over..at + n { y[p] += tap(y, p, t1, &b); } }
}
pub struct Celt {
    pub ch: usize, mem: Vec<Vec<f32>>, e: [f32; 2 * NB], log1: [f32; 2 * NB], log2: [f32; 2 * NB], floor: [f32; 2 * NB], seed: u32, lost: u32,
    /// the filter for the pitch: how far back, how strong, which form; now and before
    post: [(usize, f32, usize); 2], de: [f32; 2], win: Vec<f32>, md: [Mdct; 4], ways: Ways, x: Vec<f32>, freq: Vec<f32>,
}
impl Celt {
    pub fn new(ch: usize) -> Celt {
        let win = (0..OVER).map(|i| { let s = (std::f64::consts::FRAC_PI_2 * (i as f64 + 0.5) / OVER as f64).sin(); (std::f64::consts::FRAC_PI_2 * s * s).sin() as f32 }).collect();
        let mut c = Celt { ch, mem: vec![vec![0.; PAST + 960 + OVER]; ch], e: [0.; 2 * NB], log1: [0.; 2 * NB], log2: [0.; 2 * NB], floor: [0.; 2 * NB], seed: 0, lost: 0, post: [(15, 0., 0); 2], de: [0.; 2], win, md: [120, 240, 480, 960].map(Mdct::new), ways: Ways::new(), x: vec![0.; 1920], freq: vec![0.; 960] };
        c.reset();
        c
    }
    pub fn reset(&mut self) {
        for m in &mut self.mem { m.fill(0.); }
        (self.e, self.floor) = ([0.; 2 * NB], [0.; 2 * NB]);
        (self.log1, self.log2) = ([-28.; 2 * NB], [-28.; 2 * NB]);
        (self.seed, self.lost, self.post, self.de) = (0, 0, [(15, 0., 0); 2], [0.; 2]);
    }
    /// `c`: channels in the packet; `lm`: 120 << lm samples; `start`, `end`: which bands. Into `out`, for each moment all channels, 1 is full.
    pub fn decode(&mut self, ec: Option<&mut Ec>, c: usize, lm: usize, start: usize, end: usize, out: &mut [f32]) {
        let (m, n) = (1usize << lm, 120usize << lm);
        let Some(ec) = ec.filter(|e| e.size() > 1) else { return self.fade(lm, start, end, out) };
        if c == 1 { for i in 0..NB { self.e[i] = self.e[i].max(self.e[NB + i]); } }
        let mut total = ec.size() as i32 * 8;
        let mut tell = ec.tell();
        let silence = if tell >= total { true } else { tell == 1 && ec.logp(15) };
        if silence { tell = total; ec.total += tell - ec.tell(); }
        let mut post = (0, 0., 0);
        if start == 0 && tell + 16 <= total {
            if ec.logp(1) { let o = ec.uint(6); let p = (16usize << o) + ec.bits(4 + o) as usize - 1; let g = ec.bits(3); let t = if ec.tell() + 2 <= total { ec.icdf(&[2, 1, 0], 2) } else { 0 }; post = (p, 0.09375 * (g + 1) as f32, t); }
            tell = ec.tell();
        }
        let short = lm > 0 && tell + 3 <= total && ec.logp(3);
        tell = ec.tell();
        let intra = tell + 3 <= total && ec.logp(3);
        // how loud: roughly
        let (coef, beta) = if intra { (0., 4915. / 32768.) } else { ([29440., 26112., 21248., 16384.][lm] / 32768., [30147., 22282., 12124., 6554.][lm] / 32768.) };
        let prob = &E_PROB[(lm * 2 + intra as usize) * 42..];
        let mut prev = [0f32; 2];
        for i in start..end { for k in 0..c {
            let left = total - ec.tell();
            let q = if left >= 15 { let p = 2 * i.min(20); ec.laplace((prob[p] as u32) << 7, (prob[p + 1] as i32) << 6) } else if left >= 2 { let q = ec.icdf(&[2, 1, 0], 2) as i32; q >> 1 ^ -(q & 1) } else if left >= 1 { -(ec.logp(1) as i32) } else { -1 } as f32;
            let e = &mut self.e[k * NB + i];
            *e = coef * e.max(-9.) + prev[k] + q;
            prev[k] += q - beta * q;
        } }
        // time or pitch, for each band
        let mut tf = [0i32; NB];
        {
            let (mut tell, mut logp) = (ec.tell(), if short { 2 } else { 4 });
            let rsv = lm > 0 && tell + logp + 1 <= total;
            let budget = total - rsv as i32;
            let (mut cur, mut any) = (false, false);
            for t in tf.iter_mut().take(end).skip(start) { if tell + logp <= budget { cur ^= ec.logp(logp as u32); tell = ec.tell(); any |= cur; } *t = cur as i32; logp = if short { 4 } else { 5 }; }
            let s = 4 * short as usize;
            let sel = rsv && TF[lm][s + any as usize] != TF[lm][s + 2 + any as usize] && ec.logp(1);
            for t in tf.iter_mut().take(end).skip(start) { *t = TF[lm][s + 2 * sel as usize + *t as usize]; }
        }
        let spread = if ec.tell() + 4 <= total { ec.icdf(&SPREAD, 5) } else { 2 };
        let mut cap = [0i32; NB];
        for (i, v) in cap.iter_mut().enumerate() { *v = (CACHE_CAPS[NB * (2 * lm + c - 1) + i] as i32 + 64) * c as i32 * (((band(i + 1) - band(i)) << lm) as i32) >> 2; }
        // some get more than the others
        let mut offs = [0i32; NB];
        total <<= 3;
        let (mut tell, mut logp) = (ec.frac(), 6);
        for i in start..end {
            let w = (c * (band(i + 1) - band(i)) << lm) as i32;
            let q = (w << 3).min(48.max(w));
            let (mut l, mut boost) = (logp, 0);
            while tell + (l << 3) < total && boost < cap[i] { let f = ec.logp(l as u32); tell = ec.frac(); if !f { break; } boost += q; total -= q; l = 1; }
            offs[i] = boost;
            if boost > 0 { logp = 2.max(logp - 1); }
        }
        let trim = if tell + 48 <= total { ec.icdf(&TRIM, 7) as i32 } else { 5 };
        let size = ec.size() as i32;
        let mut bits = (size * 8 << 3) - ec.frac() - 1;
        let anti = if short && lm >= 2 && bits >= (lm as i32 + 2) << 3 { 8 } else { 0 };
        bits -= anti;
        let sh = share(ec, start, end, &offs, &cap, trim, bits, c, lm);
        // finer
        for i in start..end { if sh.fine[i] > 0 { for k in 0..c { let q = ec.bits(sh.fine[i] as u32) as f32; self.e[k * NB + i] += (q + 0.5) / (1 << sh.fine[i]) as f32 - 0.5; } } }
        let mut masks = [0u32; 2 * NB];
        self.x[..2 * n].fill(0.);
        self.shape(ec, start, end, c, lm, short, spread, &sh, &tf, size * 64 - anti, &mut masks);
        let on = anti > 0 && ec.bits(1) != 0;
        let mut left = size * 8 - ec.tell();
        for p in [true, false] { for i in start..end { if left < c as i32 { break; } if sh.fine[i] >= 8 || sh.prio[i] == p { continue; } for k in 0..c { let q = ec.bits(1) as f32; self.e[k * NB + i] += (q - 0.5) / (2 << sh.fine[i]) as f32; left -= 1; } } }
        if on { self.fill_holes(&masks, lm, c, n, start, end, &sh.pulses); }
        if silence { self.e = [-28.; 2 * NB]; }
        self.synth(lm, start, end, c, short, silence);
        for mem in &mut self.mem {
            let [new, old] = self.post;
            comb(mem, PAST, 120, (old.0, new.0), (old.1, new.1), (old.2, new.2), &self.win, OVER);
            if lm > 0 { comb(mem, PAST + 120, n - 120, (new.0, post.0), (new.1, post.1), (new.2, post.2), &self.win, OVER); }
        }
        self.post = if lm > 0 { [post, post] } else { [post, self.post[0]] };
        if c == 1 { let (a, b) = self.e.split_at_mut(NB); b.copy_from_slice(a); }
        if !short { self.log2 = self.log1; self.log1 = self.e; let up = if self.lost < 10 { m as f32 * 0.001 } else { 1. }; for (f, e) in self.floor.iter_mut().zip(&self.e) { *f = (*f + up).min(*e); } }
        else { for (l, e) in self.log1.iter_mut().zip(&self.e) { *l = l.min(*e); } }
        for k in 0..2 { for i in (0..start).chain(end..NB) { let i = k * NB + i; self.e[i] = 0.; (self.log1[i], self.log2[i]) = (-28., -28.); } }
        self.seed = ec.rng;
        self.lost = 0;
        self.speak(n, out);
    }
    fn shape(&mut self, ec: &mut Ec, start: usize, end: usize, ch: usize, lm: usize, short: bool, spread: usize, sh: &Share, tf: &[i32; NB], total: i32, masks: &mut [u32]) {
        let (m, n) = (1usize << lm, 120usize << lm);
        let bb = if short { m } else { 1 };
        let off = m * band(start);
        let len = m * band(NB - 1) - off;
        let (mut norm, mut norm2) = (vec![0f32; len], vec![0f32; if ch == 2 { len } else { 0 }]);
        let (mut balance, mut dual, mut lowband, mut fresh) = (sh.balance, sh.dual, 0usize, true);
        let (xs, ys) = self.x.split_at_mut(n);
        let mut c = Ctx { ec, ways: &self.ways, i: 0, intensity: sh.intensity, spread, tf: 0, left: 0, seed: self.seed };
        for i in start..end {
            c.i = i;
            let (a, z) = (m * band(i), m * band(i + 1));
            let w = z - a;
            let last = i == end - 1;
            let tell = c.ec.frac();
            if i != start { balance -= tell; }
            c.left = total - tell - 1;
            let b = if i < sh.coded { let cur = balance / 3.min(sh.coded - i) as i32; 0.max(16383.min((c.left + 1).min(sh.pulses[i] + cur))) } else { 0 };
            if (a as i32 - w as i32 >= (m * band(start)) as i32 || i == start + 1) && (fresh || lowband == 0) { lowband = i; }
            if i == start + 1 {
                // in a hybrid the first band is narrower than the second
                let (n1, n2) = (m * (band(start + 1) - band(start)), m * (band(start + 2) - band(start + 1)));
                if n2 > n1 { norm.copy_within(2 * n1 - n2..n1, n1); if dual { norm2.copy_within(2 * n1 - n2..n1, n1); } }
            }
            c.tf = tf[i];
            let all = (1u32 << bb) - 1;
            let (mut low, mut cx, mut cy) = (None, all, all);
            if lowband != 0 && (spread != 3 || bb > 1 || c.tf < 0) {
                let e = (m * band(lowband)).saturating_sub(off + w);
                low = Some(e);
                let mut fs = lowband;
                loop { fs -= 1; if m * band(fs) <= e + off { break; } }
                let mut fe = lowband - 1;
                loop { fe += 1; if !(fe < i && m * band(fe) < e + off + w) { break; } }
                (cx, cy) = (0, 0);
                let mut f = fs;
                loop { cx |= masks[f * ch]; cy |= masks[f * ch + ch - 1]; f += 1; if f >= fe { break; } }
            }
            if dual && i == sh.intensity { dual = false; for j in 0..a - off { norm[j] = 0.5 * (norm[j] + norm2[j]); } }
            // what lies below is read, and what comes next is written behind it
            let cut = |v: &'_ mut Vec<f32>| -> Option<Vec<f32>> { low.map(|l| v[l..l + w].to_vec()) };
            let (lx, ly) = (cut(&mut norm), if dual { cut(&mut norm2) } else { None });
            let place = if last { None } else { Some(a - off..z - off) };
            if dual {
                cx = c.band(&mut xs[a..z], b / 2, bb, lx.as_deref(), lm as i32, place.clone().map(|p| &mut norm[p]), 1., cx);
                cy = c.band(&mut ys[a..z], b / 2, bb, ly.as_deref(), lm as i32, place.map(|p| &mut norm2[p]), 1., cy);
            } else {
                let o = place.map(|p| &mut norm[p]);
                cx = if ch == 2 { c.stereo(&mut xs[a..z], &mut ys[a..z], b, bb, lx.as_deref(), lm as i32, o, cx | cy) } else { c.band(&mut xs[a..z], b, bb, lx.as_deref(), lm as i32, o, 1., cx | cy) };
                cy = cx;
            }
            masks[i * ch] = cx & 255;
            masks[i * ch + ch - 1] = cy & 255;
            balance += sh.pulses[i] + tell;
            fresh = b > (w as i32) << 3;
        }
        self.seed = c.seed;
    }
    /// Short blocks that got nothing at all get a little noise: a hole can be heard.
    fn fill_holes(&mut self, masks: &[u32], lm: usize, c: usize, n: usize, start: usize, end: usize, pulses: &[i32; NB]) {
        let mut seed = self.seed;
        for i in start..end {
            let n0 = band(i + 1) - band(i);
            let depth = ((1 + pulses[i]) / n0 as i32) >> lm;
            let (thresh, root) = (0.5 * (-0.125 * depth as f32).exp2(), 1. / ((n0 << lm) as f32).sqrt());
            for k in 0..c {
                let (mut p1, mut p2) = (self.log1[k * NB + i], self.log2[k * NB + i]);
                if c == 1 { p1 = p1.max(self.log1[NB + i]); p2 = p2.max(self.log2[NB + i]); }
                let d = (self.e[k * NB + i] - p1.min(p2)).max(0.);
                let r = (2. * (-d).exp2() * if lm == 3 { std::f32::consts::SQRT_2 } else { 1. }).min(thresh) * root;
                let x = &mut self.x[k * n + (band(i) << lm)..][..n0 << lm];
                let mut any = false;
                for b in 0..1 << lm { if masks[i * c + k] & 1 << b == 0 { for j in 0..n0 { seed = lcg(seed); x[(j << lm) + b] = if seed & 0x8000 != 0 { r } else { -r }; } any = true; } }
                if any { renorm(x, 1.); }
            }
        }
    }
    /// From the bands to sound, behind what is there already
    fn synth(&mut self, lm: usize, start: usize, end: usize, c: usize, short: bool, silence: bool) {
        let (m, n) = (1usize << lm, 120usize << lm);
        let (blocks, step, md) = if short { (m, 120, 0) } else { (1, n, lm) };
        let loud = |x: &[f32], e: &[f32], f: &mut [f32]| { f.fill(0.); if silence { return; } for i in start..end { let g = (e[i] + MEANS[i]).min(32.).exp2(); for j in m * band(i)..m * band(i + 1) { f[j] = x[j] * g; } } };
        let mut freq = std::mem::take(&mut self.freq);
        for k in 0..self.ch {
            if c == 2 && self.ch == 1 {
                let mut two = vec![0f32; n];
                loud(&self.x[..n], &self.e[..NB], &mut freq[..n]);
                loud(&self.x[n..2 * n], &self.e[NB..], &mut two);
                for (a, b) in freq.iter_mut().zip(&two) { *a = 0.5 * (*a + b); }
            } else if c == 2 || k == 0 { loud(&self.x[k * n..(k + 1) * n], &self.e[k * NB..], &mut freq[..n]); }
            for b in 0..blocks { self.md[md].back(&freq[b..], blocks, &mut self.mem[k][PAST + b * step..], &self.win); }
        }
        self.freq = freq;
    }
    fn speak(&mut self, n: usize, out: &mut [f32]) {
        for k in 0..self.ch { let mut m = self.de[k]; for i in 0..n { let t = self.mem[k][PAST + i] + 1e-30 + m; m = 0.85000610 * t; out[i * self.ch + k] = t / 32768.; } self.de[k] = m; }
        // the next one goes on here
        for m in &mut self.mem { m.copy_within(n.., 0); }
    }
    /// Nothing came: noise as loud as the quietest there was, less each time
    fn fade(&mut self, lm: usize, start: usize, end: usize, out: &mut [f32]) {
        let (m, n) = (1usize << lm, 120usize << lm);
        let down = if self.lost == 0 { 1.5 } else { 0.5 };
        for k in 0..self.ch { for i in start..end { self.e[k * NB + i] = self.floor[k * NB + i].max(self.e[k * NB + i] - down); } }
        for k in 0..self.ch { for i in start..end { let x = &mut self.x[k * n + m * band(i)..k * n + m * band(i + 1)]; for v in x.iter_mut() { self.seed = lcg(self.seed); *v = (self.seed as i32 >> 20) as f32; } renorm(x, 1.); } }
        self.synth(lm, start, end, self.ch, false, false);
        self.lost += 1;
        self.speak(n, out);
    }
}
