// Parts follow libopus (BSD-3-Clause), see NOTICE
//! The part of Opus for voices: a filter for the throat, a pitch, and what neither of them foresaw. After the reference decoder of RFC 6716, exact in every bit.
use super::ec::Ec;
use super::tab::*;

fn wb(a: i32, b: i32) -> i32 { ((a as i64 * b as i16 as i64) >> 16) as i32 }
fn awb(a: i32, b: i32, c: i32) -> i32 { a.wrapping_add(wb(b, c)) }
fn ww(a: i32, b: i32) -> i32 { ((a as i64 * b as i64) >> 16) as i32 }
fn mm(a: i32, b: i32) -> i32 { ((a as i64 * b as i64) >> 32) as i32 }
fn round(a: i32, s: u32) -> i32 { if s == 1 { (a >> 1) + (a & 1) } else { ((a >> (s - 1)) + 1) >> 1 } }
fn round64(a: i64, s: u32) -> i64 { if s == 1 { (a >> 1) + (a & 1) } else { ((a >> (s - 1)) + 1) >> 1 } }
fn sat16(a: i32) -> i16 { a.clamp(-32768, 32767) as i16 }
fn shl_sat(a: i32, s: i32) -> i32 { ((a as i64) << s.min(31)).clamp(i32::MIN as i64, i32::MAX as i64) as i32 }
fn head(a: i32) -> i32 { a.unsigned_abs().leading_zeros() as i32 - 1 }
fn div_q(a: i32, b: i32, q: i32) -> i32 {
    let (ah, bh) = (head(a), head(b));
    let (mut an, bn) = (a.wrapping_shl(ah as u32), b.wrapping_shl(bh as u32));
    let inv = (i32::MAX >> 2) / (bn >> 16);
    let mut r = wb(an, inv);
    an = an.wrapping_sub(mm(bn, r).wrapping_shl(3));
    r = awb(r, an, inv);
    let s = 29 + ah - bh - q;
    if s < 0 { shl_sat(r, -s) } else if s < 32 { r >> s } else { 0 }
}
fn inv_q(b: i32, q: i32) -> i32 {
    let bh = head(b);
    let bn = b.wrapping_shl(bh as u32);
    let inv = (i32::MAX >> 2) / (bn >> 16);
    let mut r = inv.wrapping_shl(16);
    let e = ((1i32 << 29).wrapping_sub(wb(bn, inv))).wrapping_shl(3);
    r = r.wrapping_add(ww(e, inv));
    let s = 61 - bh - q;
    if s <= 0 { shl_sat(r, -s) } else if s < 32 { r >> s } else { 0 }
}
fn log2lin(l: i32) -> i32 {
    if l < 0 { return 0; }
    if l >= 3967 { return i32::MAX; }
    let (o, f) = (1i32 << (l >> 7), l & 127);
    let g = awb(f, f * (128 - f), -174);
    if l < 2048 { o + ((o * g) >> 7) } else { o + (o >> 7) * g }
}

/// From the 16 or 12 or 8 thousand samples a second of the voice to 48 thousand
#[derive(Clone)]
struct Up { iir: [i32; 6], fir: [i16; 8], delay: Vec<i16>, late: usize, khz: usize, step: i32 }
impl Up {
    fn new(khz: usize) -> Up {
        let (from, late) = (khz as i32 * 1000, match khz { 8 => 0, 12 => 4, _ => 7 });
        let mut step = ((from << 15) / 48000) << 2;
        while ww(step, 48000) < from << 1 { step += 1; }
        Up { iir: [0; 6], fir: [0; 8], delay: vec![0; khz], late, khz, step }
    }
    fn part(&mut self, x: &[i16], out: &mut Vec<i16>) {
        const A: [[i32; 3]; 2] = [[1746, 14986, 39083 - 65536], [6854, 25769, 55542 - 65536]];
        let mut b = [0i16; 8 + 320];
        for x in x.chunks(self.khz * 10) {
            b[..8].copy_from_slice(&self.fir);
            for (k, v) in x.iter().enumerate() {
                let v = (*v as i32) << 10;
                for (j, a) in A.iter().enumerate() {
                    let s = &mut self.iir[j * 3..j * 3 + 3];
                    let t = wb(v.wrapping_sub(s[0]), a[0]);
                    let o1 = s[0].wrapping_add(t);
                    s[0] = v.wrapping_add(t);
                    let t = wb(o1.wrapping_sub(s[1]), a[1]);
                    let o2 = s[1].wrapping_add(t);
                    s[1] = o1.wrapping_add(t);
                    let y = o2.wrapping_sub(s[2]);
                    let t = awb(y, y, a[2]);
                    let o1 = s[2].wrapping_add(t);
                    s[2] = o2.wrapping_add(t);
                    b[8 + 2 * k + j] = sat16(round(o1, 10));
                }
            }
            let (mut i, end) = (0i32, (x.len() as i32) << 17);
            while i < end {
                let t = (((i & 0xffff) as i64 * 12) >> 16) as usize;
                let p = &b[(i >> 16) as usize..][..8];
                let (f, g) = (&FRAC12[t * 4..], &FRAC12[(11 - t) * 4..]);
                let s: i32 = (0..4).map(|k| p[k] as i32 * f[k] + p[7 - k] as i32 * g[k]).fold(0, i32::wrapping_add);
                out.push(sat16(round(s, 15)));
                i += self.step;
            }
            self.fir.copy_from_slice(&b[2 * x.len()..2 * x.len() + 8]);
        }
    }
    fn run(&mut self, x: &[i16], out: &mut Vec<i16>) {
        let n = self.khz - self.late;
        let mut d = std::mem::take(&mut self.delay);
        d[self.late..].copy_from_slice(&x[..n]);
        self.part(&d, out);
        self.part(&x[n..x.len() - self.late], out);
        d[..self.late].copy_from_slice(&x[x.len() - self.late..]);
        self.delay = d;
    }
}
struct Book { cb: &'static [u8], w: &'static [i32], icdf: &'static [u8], pred: &'static [u8], sel: &'static [u8], ec: &'static [u8], min: &'static [i32], step: i32 }
static NB: Book = Book { cb: &CB1_NB, w: &WGHT_NB, icdf: &CB1I_NB, pred: &PRED_NB, sel: &SEL_NB, ec: &ECI_NB, min: &MIN_NB, step: 11796 };
static WB: Book = Book { cb: &CB1_WB, w: &WGHT_WB, icdf: &CB1I_WB, pred: &PRED_WB, sel: &SEL_WB, ec: &ECI_WB, min: &MIN_WB, step: 9830 };
#[derive(Clone, Copy, PartialEq)]
enum Cond { Alone, NoScale, After }
#[derive(Default, Clone, Copy)]
struct Ix { kind: usize, off: usize, gains: [i32; 4], nlsf: [i32; 17], interp: i32, lag: i32, contour: usize, per: usize, ltp: [usize; 4], scale: usize, seed: i32 }
/// One of the two voices, middle and side
struct Voice {
    khz: usize, sub: usize, subs: usize, order: usize, frames: usize, done: usize, first: bool, up: Up,
    vad: [bool; 3], lbrr: bool, lb: [bool; 3], ix: Ix, was_kind: usize, was_lag: i32,
    out: Vec<i16>, lpc: [i32; 16], gain: i32, gix: i32, lag: i32, kind: usize, nlsf: [i32; 16], lost: u32,
}
fn unpack(b: &Book, order: usize, i: usize) -> ([usize; 16], [i32; 16]) {
    let (mut ec, mut p) = ([0; 16], [0; 16]);
    for k in (0..order).step_by(2) {
        let e = b.sel[(i * order + k) / 2] as usize;
        ec[k] = (e >> 1 & 7) * 9; p[k] = b.pred[k + (e & 1) * (order - 1)] as i32;
        ec[k + 1] = (e >> 5 & 7) * 9; p[k + 1] = b.pred[k + (e >> 4 & 1) * (order - 1) + 1] as i32;
    }
    (ec, p)
}
fn stabilize(n: &mut [i32], min: &[i32]) {
    let l = n.len();
    for _ in 0..20 {
        let (mut d, mut at) = (n[0] - min[0], 0);
        for i in 1..l { let v = n[i] - (n[i - 1] + min[i]); if v < d { d = v; at = i; } }
        let v = 32768 - (n[l - 1] + min[l]);
        if v < d { d = v; at = l; }
        if d >= 0 { return; }
        if at == 0 { n[0] = min[0]; } else if at == l { n[l - 1] = 32768 - min[l]; } else {
            let lo = min[..at].iter().sum::<i32>() + (min[at] >> 1);
            let hi = 32768 - min[at + 1..=l].iter().sum::<i32>() - (min[at] >> 1);
            let c = round(n[at - 1] + n[at], 1);
            let c = if lo > hi { c.clamp(hi, lo) } else { c.clamp(lo, hi) };
            n[at - 1] = c - (min[at] >> 1);
            n[at] = n[at - 1] + min[at];
        }
    }
    n.sort();
    n[0] = n[0].max(min[0]);
    for i in 1..l { n[i] = n[i].max((n[i - 1] + min[i]).min(32767)); }
    n[l - 1] = n[l - 1].min(32768 - min[l]);
    for i in (0..l - 1).rev() { n[i] = n[i].min(n[i + 1] - min[i + 1]); }
}
fn widen(a: &mut [i32], c: i32) { let (m, mut c) = (c - 65536, c); let l = a.len(); for (i, v) in a.iter_mut().enumerate() { *v = ww(c, *v); if i < l - 1 { c += round(c.wrapping_mul(m), 16); } } }
/// Would this filter ring for ever?
fn rings(a: &[i32]) -> bool {
    if a.iter().sum::<i32>() >= 4096 { return true; }
    let mut q = [0i32; 16];
    for (q, a) in q.iter_mut().zip(a) { *q = a << 12; }
    let mut g = 1i32 << 30;
    for k in (0..a.len()).rev() {
        if q[k] > 16773022 || q[k] < -16773022 { return true; }
        let rc = -(q[k] << 7);
        let m1 = (1 << 30) - mm(rc, rc);
        g = mm(g, m1) << 2;
        if g < 107374 { return true; }
        if k == 0 { break; }
        let mq = 32 - m1.unsigned_abs().leading_zeros();
        let m2 = inv_q(m1, mq as i32 + 30) as i64;
        for n in 0..(k + 1) >> 1 {
            let (a, b) = (q[n], q[k - n - 1]);
            let f = |x: i32, y: i32| round64(x.saturating_sub(round64(y as i64 * rc as i64, 31) as i32) as i64 * m2, mq);
            let (x, y) = (f(a, b), f(b, a));
            if x != x as i32 as i64 || y != y as i32 as i64 { return true; }
            (q[n], q[k - n - 1]) = (x as i32, y as i32);
        }
    }
    false
}
/// From frequencies to the filter
fn filter(n: &[i32]) -> [i32; 16] {
    const O16: [usize; 16] = [0, 15, 8, 7, 4, 11, 12, 3, 2, 13, 10, 5, 6, 9, 14, 1];
    const O10: [usize; 10] = [0, 9, 6, 3, 4, 5, 8, 1, 2, 7];
    let d = n.len();
    let mut c = [0i32; 16];
    for (k, v) in n.iter().enumerate() { let (i, f) = ((v >> 8) as usize, v & 255); c[if d == 16 { O16[k] } else { O10[k] }] = round((COS[i] << 8) + (COS[i + 1] - COS[i]) * f, 4); }
    let poly = |c: &[i32]| {
        let mut o = [0i32; 9];
        o[0] = 1 << 16;
        o[1] = -c[0];
        for k in 1..d / 2 {
            let f = c[2 * k] as i64;
            o[k + 1] = (o[k - 1] << 1).wrapping_sub(round64(f * o[k] as i64, 16) as i32);
            for n in (2..=k).rev() { o[n] = o[n].wrapping_add(o[n - 2].wrapping_sub(round64(f * o[n - 1] as i64, 16) as i32)); }
            o[1] -= f as i32;
        }
        o
    };
    let (p, q) = (poly(&c), poly(&c[1..]));
    let mut a = [0i32; 16];
    for k in 0..d / 2 { let (x, y) = (p[k + 1] + p[k], q[k + 1] - q[k]); a[k] = -y - x; a[d - k - 1] = y - x; }
    let a = &mut a[..d];
    let mut o = [0i32; 16];
    let mut fits = false;
    for _ in 0..10 {
        let (i, m) = a.iter().enumerate().fold((0, 0), |b, (i, v)| if v.abs() > b.1 { (i, v.abs()) } else { b });
        let m = round(m, 5);
        if m <= 32767 { fits = true; break; }
        let m = m.min(163838);
        widen(a, 65470 - ((m - 32767) << 14) / ((m * (i as i32 + 1)) >> 2));
    }
    for (o, a) in o.iter_mut().zip(a.iter_mut()) { *o = round(*a, 5); if !fits { *o = sat16(*o) as i32; *a = *o << 5; } }
    for i in 0..16 { if !rings(&o[..d]) { break; } widen(a, 65536 - (2 << i)); for (o, a) in o.iter_mut().zip(a.iter()) { *o = round(*a, 5); } }
    o
}
impl Voice {
    fn new() -> Voice { Voice { khz: 0, sub: 0, subs: 0, order: 10, frames: 1, done: 0, first: true, up: Up::new(16), vad: [false; 3], lbrr: false, lb: [false; 3], ix: Ix::default(), was_kind: 0, was_lag: 0, out: vec![], lpc: [0; 16], gain: 65536, gix: 10, lag: 100, kind: 0, nlsf: [0; 16], lost: 0 } }
    fn len(&self) -> usize { self.sub * self.subs }
    fn book(&self) -> &'static Book { if self.khz == 16 { &WB } else { &NB } }
    fn rate(&mut self, khz: usize) {
        self.sub = 5 * khz;
        if self.khz == khz { return; }
        self.khz = khz;
        self.up = Up::new(khz);
        self.order = if khz == 16 { 16 } else { 10 };
        self.forget();
        self.kind = 0;
    }
    fn forget(&mut self) { self.first = true; self.lag = 100; self.gix = 10; self.kind = 0; self.lpc = [0; 16]; self.out = vec![0; 20 * self.khz]; }
    fn indices(&mut self, ec: &mut Ec, frame: usize, lbrr: bool, cond: Cond) {
        let b = self.book();
        let mut x = Ix { ..self.ix };
        let k = if lbrr || self.vad[frame] { ec.icdf(&VAD, 8) + 2 } else { ec.icdf(&NO_VAD, 8) };
        (x.kind, x.off) = (k >> 1, k & 1);
        x.gains[0] = if cond == Cond::After { ec.icdf(&DELTA_GAIN, 8) as i32 } else { let h = ec.icdf(&GAIN[x.kind * 8..], 8) as i32; (h << 3) + ec.icdf(&[224, 192, 160, 128, 96, 64, 32, 0], 8) as i32 };
        for i in 1..self.subs { x.gains[i] = ec.icdf(&DELTA_GAIN, 8) as i32; }
        let n = ec.icdf(&b.icdf[(x.kind >> 1) * 32..], 8);
        x.nlsf[0] = n as i32;
        let (at, _) = unpack(b, self.order, n);
        for i in 0..self.order { let mut v = ec.icdf(&b.ec[at[i]..], 8) as i32; if v == 0 { v -= ec.icdf(&NLSF_EXT, 8) as i32; } else if v == 8 { v += ec.icdf(&NLSF_EXT, 8) as i32; } x.nlsf[i + 1] = v - 4; }
        x.interp = if self.subs == 4 { ec.icdf(&NLSF_INTERP, 8) as i32 } else { 4 };
        if x.kind == 2 {
            let mut whole = true;
            if cond == Cond::After && self.was_kind == 2 { let d = ec.icdf(&PITCH_DELTA, 8) as i32; if d > 0 { x.lag = self.was_lag + d - 9; whole = false; } }
            if whole {
                x.lag = ec.icdf(&PITCH_LAG, 8) as i32 * (self.khz as i32 >> 1);
                x.lag += ec.icdf(match self.khz { 16 => &[224, 192, 160, 128, 96, 64, 32, 0], 12 => &[213, 171, 128, 85, 43, 0], _ => &[192, 128, 64, 0] }, 8) as i32;
            }
            self.was_lag = x.lag;
            x.contour = ec.icdf(match (self.khz, self.subs) { (8, 4) => &CONTOUR_NB, (8, _) => &CONTOUR_10_NB, (_, 4) => &CONTOUR, _ => &CONTOUR_10 }, 8);
            x.per = ec.icdf(&LTP_PER, 8);
            let t: &[u8] = [&LTP_ICDF0[..], &LTP_ICDF1, &LTP_ICDF2][x.per];
            for i in 0..self.subs { x.ltp[i] = ec.icdf(t, 8); }
            x.scale = if cond == Cond::Alone { ec.icdf(&LTP_SCALE_ICDF, 8) } else { 0 };
        }
        self.was_kind = x.kind;
        x.seed = ec.icdf(&[192, 128, 64, 0], 8) as i32;
        self.ix = x;
    }
    fn pulses(&self, ec: &mut Ec) -> [i32; 320] {
        let mut p = [0i32; 320];
        let (n, x) = (self.len(), &self.ix);
        let rate = ec.icdf(&RATES[(x.kind >> 1) * 9..], 8);
        let many = n.div_ceil(16);
        let (mut sum, mut low) = ([0usize; 20], [0u32; 20]);
        for i in 0..many { sum[i] = ec.icdf(&PULSES[rate * 18..], 8); while sum[i] == 17 { low[i] += 1; sum[i] = ec.icdf(&PULSES[9 * 18 + (low[i] == 10) as usize..], 8); } }
        fn split(ec: &mut Ec, p: usize, t: &[u8]) -> (usize, usize) { if p == 0 { return (0, 0); } let a = ec.icdf(&t[SHELL_AT[p] as usize..], 8); (a, p - a) }
        // halves of halves
        fn shell(ec: &mut Ec, s: usize, o: &mut [i32]) {
            if o.len() == 1 { o[0] = s as i32; return; }
            let t: &[u8] = match o.len() { 16 => &SHELL3, 8 => &SHELL2, 4 => &SHELL1, _ => &SHELL0 };
            let (a, b) = split(ec, s, t);
            let (x, y) = o.split_at_mut(o.len() / 2);
            shell(ec, a, x);
            shell(ec, b, y);
        }
        for i in 0..many { if sum[i] > 0 { shell(ec, sum[i], &mut p[i * 16..i * 16 + 16]); } }
        for i in 0..many { if low[i] > 0 { for v in &mut p[i * 16..i * 16 + 16] { for _ in 0..low[i] { *v = *v << 1 | ec.icdf(&[120, 0], 8) as i32; } } } }
        let t = &SIGN[7 * (x.off + (x.kind << 1))..];
        for i in 0..(n + 8) >> 4 { let s = sum[i] | (low[i] as usize) << 5; if s > 0 { let c = [t[(s & 31).min(6)], 0]; for v in &mut p[i * 16..i * 16 + 16] { if *v > 0 && ec.icdf(&c, 8) == 0 { *v = -*v; } } } }
        p
    }
    /// One frame of this voice into out[..len]
    fn frame(&mut self, ec: &mut Ec, cond: Cond, out: &mut [i16]) {
        self.indices(ec, self.done, false, cond);
        let pulses = self.pulses(ec);
        let (n, sub, subs, order, b) = (self.len(), self.sub, self.subs, self.order, self.book());
        // how loud
        let mut gains = [0i32; 4];
        for k in 0..subs {
            let g = self.ix.gains[k];
            self.gix = if k == 0 && cond != Cond::After { g.max(self.gix - 16) } else { let d = g - 4; let t = 8 + self.gix; if d > t { self.gix + (d << 1) - t } else { self.gix + d } }.clamp(0, 63);
            gains[k] = log2lin((((1907825i64 * self.gix as i64) >> 16) as i32 + 2090).min(3967));
        }
        // the filter, now and halfway from the last one
        let (_, pred) = unpack(b, order, self.ix.nlsf[0] as usize);
        let (mut res, mut o) = ([0i32; 16], 0i32);
        for i in (0..order).rev() {
            let p = (o as i16 as i32 * pred[i]) >> 8;
            o = self.ix.nlsf[i + 1] << 10;
            if o > 0 { o -= 102; } else if o < 0 { o += 102; }
            o = p + ((o as i64 * b.step as i64) >> 16) as i32;
            res[i] = o as i16 as i32;
        }
        let mut nlsf = [0i32; 16];
        for i in 0..order { let e = self.ix.nlsf[0] as usize * order + i; nlsf[i] = ((res[i] << 14) / b.w[e] + ((b.cb[e] as i32) << 7)).clamp(0, 32767); }
        stabilize(&mut nlsf[..order], b.min);
        let a1 = filter(&nlsf[..order]);
        if self.first { self.ix.interp = 4; }
        let interp = self.ix.interp;
        let a0 = if interp < 4 { let mut m = [0i32; 16]; for i in 0..order { m[i] = self.nlsf[i] + (interp * (nlsf[i] - self.nlsf[i]) >> 2); } filter(&m[..order]) } else { a1 };
        self.nlsf = nlsf;
        let mut a = [a0, a1];
        if self.lost > 0 { for a in &mut a { let (m, mut c) = (63570 - 65536, 63570i32); for v in a[..order].iter_mut() { *v = round(c * *v, 16); c += round(c * m, 16); } } }
        // the pitch
        let (mut lags, mut ltp, mut scale) = ([0i32; 4], [[0i32; 5]; 4], 0);
        if self.ix.kind == 2 {
            let (t, w): (&[i8], usize) = match (self.khz, subs) { (8, 4) => (&LAGS2, 11), (8, _) => (&LAGS2_10, 3), (_, 4) => (&LAGS3, 34), _ => (&LAGS3_10, 12) };
            let (lo, hi) = (2 * self.khz as i32, 18 * self.khz as i32);
            let vq: &[i8] = [&LTP_VQ0[..], &LTP_VQ1, &LTP_VQ2][self.ix.per];
            for k in 0..subs { lags[k] = (lo + self.ix.lag + t[k * w + self.ix.contour] as i32).clamp(lo, hi); for i in 0..5 { ltp[k][i] = (vq[self.ix.ltp[k] * 5 + i] as i32) << 7; } }
            scale = LTP_SCALE[self.ix.scale];
        }
        // what neither foresaw
        let off = [[100, 240], [32, 100]][self.ix.kind >> 1][self.ix.off];
        let (mut exc, mut seed) = ([0i32; 320], self.ix.seed);
        for i in 0..n {
            seed = 907633515i32.wrapping_add(seed.wrapping_mul(196314165));
            let mut e = pulses[i] << 14;
            if e > 0 { e -= 80 << 4; } else if e < 0 { e += 80 << 4; }
            e += off << 4;
            exc[i] = if seed < 0 { -e } else { e };
            seed = seed.wrapping_add(pulses[i]);
        }
        let mem = 20 * self.khz;
        let (mut white, mut tail) = (vec![0i32; mem + n], mem);
        let mut lpc = [0i32; 16 + 80];
        lpc[..16].copy_from_slice(&self.lpc);
        for k in 0..subs {
            let a = &a[k >> 1];
            let mut kind = self.ix.kind;
            let mut inv = inv_q(gains[k], 47);
            let mut adj = 1 << 16;
            if gains[k] != self.gain { adj = div_q(self.gain, gains[k], 16); for v in &mut lpc[..16] { *v = ww(adj, *v); } }
            self.gain = gains[k];
            if self.lost > 0 && self.kind == 2 && self.ix.kind != 2 && k < 2 { ltp[k] = [0, 0, 4096, 0, 0]; kind = 2; lags[k] = self.lag; }
            let mut r = [0i32; 80];
            if kind == 2 {
                let lag = lags[k] as usize;
                if k == 0 || k == 2 && interp < 4 {
                    // what was heard, through the filter of now backwards
                    let start = mem - lag - order - 2;
                    if k == 2 { self.out.truncate(mem); self.out.extend_from_slice(&out[..2 * sub]); }
                    let x = &self.out[start + k * sub..][..mem - start];
                    if k == 0 { inv = wb(inv, scale) << 2; }
                    for i in 0..lag + 2 {
                        let at = x.len() - 1 - i;
                        let mut s = (x[at] as i32) << 12;
                        for j in 0..order { s = s.wrapping_sub(x[at - 1 - j] as i32 * a[j]); }
                        white[tail - i - 1] = wb(inv, sat16(round(s, 12)) as i32);
                    }
                } else if adj != 1 << 16 { for i in 0..lag + 2 { white[tail - i - 1] = ww(adj, white[tail - i - 1]); } }
                for i in 0..sub {
                    let at = tail - lag + 2;
                    let mut p = 2;
                    for j in 0..5 { p = awb(p, white[at - j], ltp[k][j]); }
                    r[i] = exc[k * sub + i].wrapping_add(p << 1);
                    white[tail] = r[i] << 1;
                    tail += 1;
                }
            } else { r[..sub].copy_from_slice(&exc[k * sub..(k + 1) * sub]); }
            let g = gains[k] >> 6;
            for i in 0..sub {
                let mut p = order as i32 >> 1;
                for j in 0..order { p = awb(p, lpc[16 + i - 1 - j], a[j]); }
                lpc[16 + i] = r[i].saturating_add(shl_sat(p, 4));
                out[k * sub + i] = sat16(round(ww(lpc[16 + i], g), 8));
            }
            lpc.copy_within(sub..sub + 16, 0);
        }
        self.lpc.copy_from_slice(&lpc[..16]);
        self.lost = 0;
        self.kind = self.ix.kind;
        self.first = false;
        self.lag = lags[subs - 1];
        self.keep(out);
    }
    fn keep(&mut self, out: &[i16]) { let (n, mem) = (self.len(), 20 * self.khz); self.out.truncate(mem); self.out.drain(..n); self.out.extend_from_slice(&out[..n]); }
    /// Nothing came: what was heard last once more, quieter each time
    fn hole(&mut self, out: &mut [i16]) {
        let (n, mem) = (self.len(), 20 * self.khz);
        let lag = if self.kind == 2 { self.lag as usize } else { n };
        self.out.truncate(mem);
        for i in 0..n { let v = self.out[mem - lag + i % lag] as i32; out[i] = (v * 7 >> 3) as i16; }
        if self.lost > 4 { out[..n].fill(0); }
        self.lost += 1;
        self.gix = 10;
        self.keep(out);
    }
}
pub struct Silk { v: [Voice; 2], ch: usize, inside: usize, pred: [i32; 2], mid: [i16; 2], side: [i16; 2], mid_only: bool }
impl Silk {
    pub fn new(ch: usize) -> Silk { Silk { v: [Voice::new(), Voice::new()], ch, inside: 0, pred: [0; 2], mid: [0; 2], side: [0; 2], mid_only: false } }
    /// One frame of 10 or 20 ms. `first`: of the packet, which has `ms`; `c`: voices in it. 48000 a second, all channels for each moment, into `out`.
    pub fn decode(&mut self, ec: Option<&mut Ec>, first: bool, ms: usize, c: usize, khz: usize, out: &mut Vec<i16>) {
        // nobody says how it is when nothing came: as before
        let khz = if khz == 0 { if self.v[0].khz == 0 { 16 } else { self.v[0].khz } } else { khz };
        if first { for v in &mut self.v[..c] { v.done = 0; } }
        if c > self.inside { self.v[1] = Voice::new(); }
        let to_mono = c == 1 && self.inside == 2 && khz == self.v[0].khz;
        if self.v[0].done == 0 { for v in &mut self.v[..c] { (v.frames, v.subs) = match ms { 10 => (1, 2), 20 => (1, 4), 40 => (2, 4), _ => (3, 4) }; v.rate(khz); } }
        if self.ch == 2 && c == 2 && self.inside == 1 { self.pred = [0; 2]; self.side = [0; 2]; self.v[1].up = self.v[0].up.clone(); }
        self.inside = c;
        let n = self.v[0].len();
        let mut x = [vec![0i16; n + 2], vec![0i16; n + 2]];
        let mut pred = self.pred;
        let Some(ec) = ec else {
            self.v[0].hole(&mut x[0][2..]);
            if c == 2 && !self.mid_only { self.v[1].hole(&mut x[1][2..]); }
            for v in &mut self.v[..c] { v.done += 1; }
            return self.mix(x, pred, c, n, to_mono, out);
        };
        let mut only = false;
        let guess = |ec: &mut Ec| {
            let k = ec.icdf(&STEREO_JOINT, 8);
            let hi = [k / 5, k % 5];
            let q: [(usize, usize); 2] = std::array::from_fn(|_| (ec.icdf(&[171, 85, 0], 8), ec.icdf(&[205, 154, 102, 51, 0], 8)));
            let p: [i32; 2] = std::array::from_fn(|i| { let a = q[i].0 + 3 * hi[i]; let l = STEREO_QUANT[a]; l + wb(STEREO_QUANT[a + 1] - l, 6554) * (2 * q[i].1 as i32 + 1) });
            [p[0] - p[1], p[1]]
        };
        if self.v[0].done == 0 {
            for v in &mut self.v[..c] { for i in 0..v.frames { v.vad[i] = ec.logp(1); } v.lbrr = ec.logp(1); }
            for v in &mut self.v[..c] { v.lb = [false; 3]; if v.lbrr { if v.frames == 1 { v.lb[0] = true; } else { let s = ec.icdf(if v.frames == 2 { &LBRR2[..] } else { &LBRR3 }, 8) + 1; for i in 0..v.frames { v.lb[i] = s >> i & 1 != 0; } } } }
            // an older frame once more, for whoever has lost it: only read here
            for i in 0..self.v[0].frames { for k in 0..c { if self.v[k].lb[i] {
                if c == 2 && k == 0 { guess(ec); if !self.v[1].lb[i] { ec.icdf(&MID_ONLY, 8); } }
                let cond = if i > 0 && self.v[k].lb[i - 1] { Cond::After } else { Cond::Alone };
                self.v[k].indices(ec, i, true, cond);
                self.v[k].pulses(ec);
            } } }
        }
        let at = self.v[0].done;
        if c == 2 { pred = guess(ec); if !self.v[1].vad[at] { only = ec.icdf(&MID_ONLY, 8) != 0; } if !only && self.mid_only { self.v[1].forget(); } }
        for k in 0..c {
            if k == 0 || !only {
                let cond = if at == 0 { Cond::Alone } else if k > 0 && self.mid_only { Cond::NoScale } else { Cond::After };
                self.v[k].frame(ec, cond, &mut x[k][2..]);
            }
            self.v[k].done += 1;
        }
        self.mid_only = only;
        self.mix(x, pred, c, n, to_mono, out);
    }
    fn mix(&mut self, mut x: [Vec<i16>; 2], pred: [i32; 2], c: usize, n: usize, to_mono: bool, out: &mut Vec<i16>) {
        let khz = self.v[0].khz;
        x[0][..2].copy_from_slice(&self.mid);
        self.mid.copy_from_slice(&x[0][n..]);
        if self.ch == 2 && c == 2 {
            x[1][..2].copy_from_slice(&self.side);
            self.side.copy_from_slice(&x[1][n..]);
            let den = (1 << 16) / (8 * khz as i32);
            let d: [i32; 2] = std::array::from_fn(|i| round((pred[i] - self.pred[i]) as i16 as i32 * den, 16));
            let mut p = self.pred;
            let [m, s] = &mut x;
            for i in 0..n {
                if i < 8 * khz { p[0] += d[0]; p[1] += d[1]; } else { p = pred; }
                let t = (m[i] as i32 + m[i + 2] as i32 + ((m[i + 1] as i32) << 1)) << 9;
                let t = awb((s[i + 1] as i32) << 8, t, p[0]);
                let t = awb(t, (m[i + 1] as i32) << 11, p[1]);
                s[i + 1] = sat16(round(t, 8));
            }
            self.pred = pred;
            for i in 1..=n { let (a, b) = (m[i] as i32, s[i] as i32); m[i] = sat16(a + b); s[i] = sat16(a - b); }
        }
        let mut a = Vec::with_capacity(960);
        self.v[0].up.run(&x[0][1..=n], &mut a);
        if self.ch == 1 { out.extend(a); return; }
        let mut b = Vec::with_capacity(960);
        if c == 2 { self.v[1].up.run(&x[1][1..=n], &mut b); } else if to_mono { self.v[1].up.run(&x[0][1..=n], &mut b); } else { b.extend_from_slice(&a); }
        for (l, r) in a.into_iter().zip(b) { out.push(l); out.push(r); }
    }
}
