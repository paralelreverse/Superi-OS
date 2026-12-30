//! FLAC: sound that comes out exactly as it went in.
use super::*;

/// Bits from the front, the highest first
struct Bits<'a> { d: &'a [u8], at: usize, v: u64, n: u32, over: bool }
impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Bits<'a> { Bits { d, at: 0, v: 0, n: 0, over: false } }
    #[inline]
    fn fill(&mut self) { while self.n <= 56 { let b = match self.d.get(self.at) { Some(b) => *b, None => 0 }; self.at += 1; self.v |= (b as u64) << (56 - self.n); self.n += 8; } if self.at > self.d.len() + 8 { self.over = true; } }
    #[inline]
    fn get(&mut self, k: u32) -> u32 { if k == 0 { return 0; } if self.n < k { self.fill(); } let r = (self.v >> (64 - k)) as u32; self.v <<= k; self.n -= k; r }
    fn signed(&mut self, k: u32) -> i32 { if k == 0 { return 0; } let v = self.get(k); ((v << (32 - k)) as i32) >> (32 - k) }
    /// How many zeros before the next one
    #[inline]
    fn zeros(&mut self) -> u32 {
        let mut r = 0;
        loop {
            if self.n == 0 { self.fill(); if self.over { return 0; } }
            let z = self.v.leading_zeros().min(self.n);
            r += z;
            if z < self.n { self.v <<= z; self.v <<= 1; self.n -= z + 1; return r; }
            (self.v, self.n) = (0, 0);
        }
    }
    /// Where the next whole byte begins
    fn byte(&mut self) -> usize { let k = self.n & 7; self.v <<= k; self.n -= k; self.at - self.n as usize / 8 }
}
fn crc8(d: &[u8]) -> u8 { d.iter().fold(0, |c, b| (0..8).fold(c ^ b, |c, _| if c & 128 != 0 { c << 1 ^ 7 } else { c << 1 })) }
/// The head of a frame: how many samples, how many channels and how they belong together, bits of each, the sample it begins with, its length in bytes
#[derive(Debug, Clone, Copy)]
struct Head { n: usize, ch: u32, mode: u32, bits: u32, rate: u32, first: u64, len: usize }
/// `block`: how many samples a frame has if all have as many
fn head(d: &[u8], i: &Info, bits: u32, block: u64) -> Option<Head> {
    if d.len() < 6 || d[0] != 0xff || d[1] & 0xfe != 0xf8 || d[3] & 1 != 0 { return None; }
    let (bs, sr, c, sz) = (d[2] >> 4, d[2] & 15, (d[3] >> 4) as u32, d[3] >> 1 & 7);
    if bs == 0 || sr == 15 || c > 10 || sz == 3 { return None; }
    // the number is written as UTF-8 writes a letter, with up to 36 bits
    let ones = (!d[4]).leading_zeros() as usize;
    if ones == 1 || ones == 8 { return None; }
    let mut num = if ones == 0 { d[4] as u64 } else { (d[4] as u64) & (0x7f >> ones) };
    let mut at = 5;
    for _ in 1..ones { let b = *d.get(at)?; if b & 0xc0 != 0x80 { return None; } num = num << 6 | (b & 63) as u64; at += 1; }
    let n = match bs { 1 => 192, 2..=5 => 576 << (bs - 2), 6 => { at += 1; *d.get(at - 1)? as usize + 1 } 7 => { at += 2; ((*d.get(at - 2)? as usize) << 8 | *d.get(at - 1)? as usize) + 1 } _ => 256 << (bs - 8) };
    let rate = match sr { 0 => i.rate, 1..=11 => [88200, 176400, 192000, 8000, 16000, 22050, 24000, 32000, 44100, 48000, 96000][sr as usize - 1], 12 => { at += 1; *d.get(at - 1)? as u32 * 1000 } _ => { at += 2; ((*d.get(at - 2)? as u32) << 8 | *d.get(at - 1)? as u32) * if sr == 14 { 10 } else { 1 } } };
    if *d.get(at)? != crc8(&d[..at]) { return None; }
    let b = match sz { 0 => bits, _ => [0, 8, 12, 0, 16, 20, 24, 32][sz as usize] };
    if i.ch != 0 && (if c < 8 { c + 1 } else { 2 }) != i.ch { return None; }
    Some(Head { n, ch: if c < 8 { c + 1 } else { 2 }, mode: c, bits: b, rate, first: if d[1] & 1 != 0 { num } else { num * if block > 0 { block } else { n as u64 } }, len: at + 1 })
}
fn channel(b: &mut Bits, bits: u32, o: &mut Vec<i64>, n: usize) -> Option<()> {
    o.clear();
    if b.get(1) != 0 { return None; }
    let kind = b.get(6);
    let mut waste = 0;
    if b.get(1) != 0 { waste = b.zeros() + 1; }
    let bits = bits.checked_sub(waste)?;
    // the side of a pair may have 33 bits
    let whole = |b: &mut Bits| -> i64 { if bits > 32 { let h = b.signed(bits - 32) as i64; h << 32 | b.get(32) as i64 } else { b.signed(bits) as i64 } };
    let order = match kind { 0 => { let v = whole(b); o.resize(n, v << waste); return Some(()); } 1 => { for _ in 0..n { let v = whole(b); o.push(v << waste); } return (!b.over).then_some(()); } 8..=12 => kind as usize - 8, 32.. => kind as usize - 31, _ => return None };
    if order > n { return None; }
    for _ in 0..order { let v = whole(b); o.push(v); }
    let (mut co, mut shift) = ([0i64; 32], 0);
    if kind >= 32 {
        let p = b.get(4) + 1;
        if p == 16 { return None; }
        shift = b.signed(5);
        if shift < 0 { return None; }
        for c in co.iter_mut().take(order) { *c = b.signed(p) as i64; }
    } else { co[..4].copy_from_slice(&[[0, 0, 0, 0], [1, 0, 0, 0], [2, -1, 0, 0], [3, -3, 1, 0], [4, -6, 4, -1]][order]); }
    // what the guess left over: in parts, each with its own idea of how large it is
    let wide = match b.get(2) { 0 => 4, 1 => 5, _ => return None };
    let parts = 1usize << b.get(4);
    if n % parts != 0 || n / parts < order { return None; }
    for p in 0..parts {
        let k = b.get(wide);
        let many = n / parts - if p == 0 { order } else { 0 };
        if k == (1 << wide) - 1 { let w = b.get(5); for _ in 0..many { let v = b.signed(w) as i64; o.push(v); } }
        else { for _ in 0..many { let v = (b.zeros() as u64) << k | b.get(k) as u64; o.push((v >> 1) as i64 ^ -((v & 1) as i64)); } }
        if b.over { return None; }
    }
    let co = &co[..order];
    for i in order..n { let s: i64 = co.iter().zip(o[i - order..i].iter().rev()).map(|(a, b)| a.wrapping_mul(*b)).fold(0, i64::wrapping_add); o[i] = o[i].wrapping_add(s >> shift); }
    if waste > 0 { for v in o.iter_mut() { *v <<= waste; } }
    Some(())
}
pub struct Flac { i: Info, bits: u32, block: u64, first: u64, end: u64, at: u64, head: Vec<u8>, c: Vec<Vec<i64>>, room: Vec<u8>, /* how many bytes the longest frame so far had */ most: usize }
impl Flac {
    pub fn open(s: &mut dyn Src, len: u64) -> Option<Flac> {
        let mut at = 4;
        let mut f: Option<Flac> = None;
        loop {
            let mut h = [0u8; 4];
            if s.read(at, &mut h) < 4 { return None; }
            let n = (be32(&h, 0) & 0xff_ffff) as u64;
            if h[0] & 127 == 0 && f.is_none() { let mut d = vec![0u8; 42]; if s.read(0, &mut d) < 42 { return None; } f = Flac::new(&d); }
            at += 4 + n;
            if h[0] & 128 != 0 { break; }
        }
        let mut f = f?;
        (f.first, f.at, f.end) = (at, at, len);
        Some(f)
    }
    /// `d`: "fLaC" and the first block, or only what is in that block
    pub fn new(d: &[u8]) -> Option<Flac> {
        let b = if d.starts_with(b"fLaC") { d.get(8..)? } else { d };
        if b.len() < 34 { return None; }
        let (min, max, v) = ((b[0] as u64) << 8 | b[1] as u64, (b[2] as u64) << 8 | b[3] as u64, u64::from_be_bytes(b[10..18].try_into().unwrap()));
        let (rate, ch, bits) = ((v >> 44) as u32, (v >> 41 & 7) as u32 + 1, (v >> 36 & 31) as u32 + 1);
        if rate == 0 { return None; }
        let mut head = b"fLaC\x80\0\0\x22".to_vec();
        head.extend(&b[..34]);
        Some(Flac { i: Info { rate, ch, frames: v & 0xf_ffff_ffff, bits: 16, mime: "audio/flac" }, bits, block: if min == max { min } else { 0 }, first: 0, end: 0, at: 0, head, c: vec![], room: vec![], most: 16 << 10 })
    }
    /// One frame at the front of `d`: how long it is
    pub fn frame(&mut self, d: &[u8], out: &mut Vec<i16>) -> Option<usize> {
        let h = head(d, &self.i, self.bits, self.block)?;
        let mut b = Bits::new(&d[h.len..]);
        self.c.resize(h.ch as usize, vec![]);
        for k in 0..h.ch { let side = matches!((h.mode, k), (8, 1) | (9, 0) | (10, 1)); channel(&mut b, h.bits + side as u32, &mut self.c[k as usize], h.n)?; }
        let len = h.len + b.byte() + 2;
        if b.over || len > d.len() { return None; }
        if h.mode >= 8 {
            let (l, r) = self.c.split_at_mut(1);
            for (a, b) in l[0].iter_mut().zip(r[0].iter_mut()) { match h.mode { 8 => *b = *a - *b, 9 => *a += *b, _ => { let m = *a << 1 | *b & 1; (*a, *b) = ((m + *b) >> 1, (m - *b) >> 1); } } }
        }
        let (up, down) = (16u32.saturating_sub(h.bits), h.bits.saturating_sub(16));
        out.reserve(h.n * h.ch as usize);
        for i in 0..h.n { for c in &self.c { out.push((c[i] << up >> down) as i16); } }
        Some(len)
    }
    /// The next frame of the file, decoded; what does not look like one is passed over.
    fn step(&mut self, s: &mut dyn Src, out: &mut Vec<i16>) -> Option<usize> {
        let mut room = std::mem::take(&mut self.room);
        let mut lost = 0;
        let r = loop {
            if self.at >= self.end { break None; }
            let want = (self.most.max(64) * 2).min(1 << 22);
            room.resize(want, 0);
            let k = s.read(self.at, &mut room);
            if k < 8 { break None; }
            let n = out.len();
            if let Some(l) = self.frame(&room[..k], out) { self.most = self.most.max(l); break Some(l); }
            out.truncate(n);
            // longer than thought, or broken
            if head(&room[..k], &self.i, self.bits, self.block).is_some() && k == want && want < 1 << 20 { self.most *= 4; continue; }
            let next = (1..k - 1).find(|i| room[*i] == 0xff && room[*i + 1] & 0xfe == 0xf8 && head(&room[*i..k], &self.i, self.bits, self.block).is_some());
            self.at += next.unwrap_or(k - 1) as u64;
            lost += 1;
            if lost > 1000 { break None; }
        };
        self.room = room;
        r
    }
    /// The first head of a frame from here on: where, and with which sample it begins
    fn look(&self, s: &mut dyn Src, from: u64, to: u64) -> Option<(u64, u64)> {
        let (mut at, mut b) = (from, vec![0u8; 16 << 10]);
        while at < to {
            let k = s.read(at, &mut b);
            if k < 16 { return None; }
            for i in 0..k - 15 { if b[i] == 0xff { if let Some(h) = head(&b[i..k], &self.i, self.bits, self.block) { if h.rate == self.i.rate && (self.i.frames == 0 || h.first < self.i.frames) { return (at + (i as u64) < to).then_some((at + i as u64, h.first)); } } } }
            at += k as u64 - 15;
        }
        None
    }
}
impl Decoder for Flac {
    fn info(&self) -> Info { self.i }
    fn place(&self) -> u64 { self.at }
    fn next(&mut self, s: &mut dyn Src, out: &mut Vec<i16>) -> bool { match self.step(s, out) { Some(n) => { self.at += n as u64; true } None => false } }
    fn setup(&self, _: &mut dyn Src) -> Option<Vec<Vec<u8>>> { Some(vec![self.head.clone()]) }
    fn packet(&mut self, s: &mut dyn Src, out: &mut Vec<u8>) -> Option<u64> {
        out.clear();
        let n = self.step(s, &mut vec![])?;
        let first = head(&self.room[..n], &self.i, self.bits, self.block)?.first;
        out.extend(&self.room[..n]);
        self.at += n as u64;
        Some(first)
    }
    fn seek(&mut self, s: &mut dyn Src, frame: u64) -> u64 {
        // halves until the frame before is found
        let (mut lo, mut hi, mut best) = (self.first, self.end, (self.first, 0));
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.look(s, mid, hi) { Some((at, first)) if first <= frame => { best = (at, first); lo = at + 1; } _ => hi = mid }
        }
        self.at = best.0;
        best.1
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    /// TINYDROID_SOUNDS=<folder> with a.flac and a.raw, what another decoder has made of it with 16 bits: they have to be the same
    #[test]
    fn the_same_as_others() {
        let Ok(d) = std::env::var("TINYDROID_SOUNDS") else { return };
        for f in std::fs::read_dir(d).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "flac")) {
            let (b, want) = (std::fs::read(&f).unwrap(), std::fs::read(f.with_extension("raw")).unwrap());
            let want: Vec<i16> = want.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let mut s: &[u8] = &b;
            let mut d = Flac::open(&mut s, b.len() as u64).unwrap();
            let mut o = vec![];
            while d.next(&mut s, &mut o) {}
            // 24 bits become 16 there by rounding
            let near = if d.bits > 16 { 1 } else { 0 };
            assert_eq!((o.len(), o.iter().zip(&want).position(|(a, b)| (*a as i32 - *b as i32).abs() > near)), (want.len(), None), "{f:?}");
            let ch = d.i.ch as u64;
            for at in [0, 5000, 77777, d.i.frames - 1] { let to = d.seek(&mut s, at); assert!(to <= at && at - to < 20000); let mut o = vec![]; d.next(&mut s, &mut o); assert!(o.iter().zip(&want[(to * ch) as usize..]).all(|(a, b)| (*a as i32 - *b as i32).abs() <= near), "{f:?} from {to}"); }
            let mut n = vec![]; d.seek(&mut s, 0); let mut p = Flac::new(&d.setup(&mut s).unwrap()[0]).unwrap(); let mut o = vec![]; while d.packet(&mut s, &mut n).is_some() { assert_eq!(p.frame(&n, &mut o), Some(n.len())); } assert_eq!(o.len(), want.len());
        }
        // whatever is broken in it, it comes to an end
        let mut r = 7u32;
        for _ in 0..200 { let b: Vec<u8> = (0..600).map(|i| { r ^= r << 13; r ^= r >> 17; r ^= r << 5; if i < 4 { b"\xff\xf8\xc9\x18"[i] } else { r as u8 } }).collect(); let mut f = Flac::new(&[0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x0b, 0xb8, 1, 0xf0, 0, 0, 0, 0].iter().chain(&[0u8; 16]).copied().collect::<Vec<u8>>()).unwrap(); f.frame(&b, &mut vec![]); }
    }
}
