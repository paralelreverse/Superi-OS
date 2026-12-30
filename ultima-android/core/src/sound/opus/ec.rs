// Parts follow libopus (BSD-3-Clause), see NOTICE
//! The numbers in a packet of Opus: a range coder from the front, plain bits from the back.
pub struct Ec<'a> { d: &'a [u8], back: usize, win: u32, have: u32, pub total: i32, at: usize, pub rng: u32, rem: u32, val: u32, pub bad: bool }
fn ilog(v: u32) -> i32 { 32 - v.leading_zeros() as i32 }
impl<'a> Ec<'a> {
    pub fn new(d: &'a [u8]) -> Ec<'a> {
        let mut e = Ec { d, back: 0, win: 0, have: 0, total: 9, at: 0, rng: 128, rem: 0, val: 0, bad: false };
        e.rem = e.byte();
        e.val = 127 - (e.rem >> 1);
        e.norm();
        e
    }
    pub fn size(&self) -> usize { self.d.len() }
    /// The last `n` bytes belong to somebody else.
    pub fn shrink(&mut self, n: usize) { self.d = &self.d[..self.d.len() - n]; }
    fn byte(&mut self) -> u32 { let b = self.d.get(self.at).copied().unwrap_or(0); if self.at < self.d.len() { self.at += 1; } b as u32 }
    fn norm(&mut self) {
        while self.rng <= 1 << 23 {
            self.total += 8;
            self.rng <<= 8;
            let s = self.rem;
            self.rem = self.byte();
            let s = (s << 8 | self.rem) >> 1;
            self.val = (self.val << 8).wrapping_add(255 & !s) & 0x7fff_ffff;
        }
    }
    pub fn tell(&self) -> i32 { self.total - ilog(self.rng) }
    /// In eighths of a bit
    pub fn frac(&self) -> i32 {
        const C: [u32; 8] = [35733, 38967, 42495, 46340, 50535, 55109, 60097, 65535];
        let l = ilog(self.rng);
        let r = self.rng >> (l - 16);
        let mut b = (r >> 12) - 8;
        b += (r > C[b as usize]) as u32;
        (self.total << 3) - ((l << 3) + b as i32)
    }
    /// Where in 0..ft it is; `update` has to follow
    pub fn decode(&mut self, ft: u32) -> (u32, u32) { let e = self.rng / ft; (ft - (self.val / e + 1).min(ft), e) }
    pub fn update(&mut self, e: u32, fl: u32, fh: u32, ft: u32) { let s = e.wrapping_mul(ft - fh); self.val = self.val.wrapping_sub(s); self.rng = if fl > 0 { e * (fh - fl) } else { self.rng - s }; self.norm(); }
    pub fn logp(&mut self, p: u32) -> bool { let s = self.rng >> p; let r = self.val < s; if r { self.rng = s; } else { self.val -= s; self.rng -= s; } self.norm(); r }
    pub fn icdf(&mut self, t: &[u8], bits: u32) -> usize {
        let r = self.rng >> bits;
        let (mut s, mut k) = (self.rng, 0);
        loop { let was = s; s = r * t[k] as u32; if self.val >= s { self.val -= s; self.rng = was - s; self.norm(); return k; } k += 1; }
    }
    pub fn uint(&mut self, ft: u32) -> u32 {
        let n = ft - 1;
        let b = ilog(n);
        if b > 8 {
            let b = (b - 8) as u32;
            let f = (n >> b) + 1;
            let (s, e) = self.decode(f);
            self.update(e, s, s + 1, f);
            let t = s << b | self.bits(b);
            if t <= n { t } else { self.bad = true; n }
        } else { let (s, e) = self.decode(ft); self.update(e, s, s + 1, ft); s }
    }
    pub fn bits(&mut self, n: u32) -> u32 {
        while self.have < n { let b = if self.back < self.d.len() { self.back += 1; self.d[self.d.len() - self.back] } else { 0 }; self.win |= (b as u32) << self.have; self.have += 8; }
        let r = self.win & ((1u32 << n) - 1);
        self.win >>= n;
        self.have -= n;
        self.total += n as i32;
        r
    }
    pub fn laplace(&mut self, fs: u32, decay: i32) -> i32 {
        let (mut fs, mut v, mut fl) = (fs, 0i32, 0u32);
        let e = self.rng >> 15;
        let fm = (1 << 15) - (self.val / e + 1).min(1 << 15);
        if fm >= fs {
            v = 1;
            fl = fs;
            fs = (((32768 - 32 - fs) as i64 * (16384 - decay) as i64) >> 15) as u32 + 1;
            while fs > 1 && fm >= fl + 2 * fs { fs *= 2; fl += fs; fs = (((fs - 2) as i64 * decay as i64) >> 15) as u32 + 1; v += 1; }
            if fs <= 1 { let di = (fm - fl) >> 1; v += di as i32; fl += 2 * di; }
            if fm < fl + fs { v = -v; } else { fl += fs; }
        }
        self.update(e, fl, (fl + fs).min(32768), 32768);
        v
    }
}
