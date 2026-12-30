//! WAVE files: samples as they are, and the two kinds of ADPCM.
use super::*;

const STEPS: [i32; 89] = [7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767];
const MOVES: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
const ADAPT: [i32; 16] = [230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230];

/// `kind`: 1 whole numbers, 3 fractions, 6 and 7 the logarithms of telephones, 2 and 17 ADPCM. `block` bytes hold `per` moments.
pub struct Wav { i: Info, kind: u32, block: usize, per: usize, from: u64, end: u64, at: u64, skip: usize, coef: Vec<(i32, i32)> }
impl Wav {
    pub fn open(s: &mut dyn Src, len: u64) -> Option<Wav> {
        let (mut at, mut f, mut fact) = (12u64, vec![], 0u64);
        loop {
            let mut h = [0u8; 8];
            if s.read(at, &mut h) < 8 { return None; }
            let n = le32(&h, 4) as u64;
            match &h[..4] {
                b"fmt " => { f = vec![0; n.min(1024) as usize]; let k = s.read(at + 8, &mut f); f.truncate(k); }
                b"fact" => { let mut b = [0; 4]; s.read(at + 8, &mut b); fact = le32(&b, 0) as u64; }
                b"data" => {
                    let from = at + 8;
                    // whoever writes to a pipe does not know the size
                    let end = if n == 0 || n >= 0xffff_fff0 { len } else { (from + n).min(len) };
                    return Wav::new(&f, from, end, fact);
                }
                _ => {}
            }
            at += 8 + n + (n & 1);
            if at >= len { return None; }
        }
    }
    fn new(f: &[u8], from: u64, end: u64, fact: u64) -> Option<Wav> {
        if f.len() < 16 { return None; }
        let (mut kind, ch, rate, mut block, bits) = (le16(f, 0), le16(f, 2), le32(f, 4), le16(f, 12) as usize, le16(f, 14));
        if kind == 0xfffe { kind = le16(f, 24); }
        if !(1..=8).contains(&ch) || !(1000..=384_000).contains(&rate) { return None; }
        let n = ch as usize;
        let mut coef = vec![];
        let per = match kind {
            1 if matches!(bits, 8 | 16 | 24 | 32) => { block = bits as usize / 8 * n; 1 }
            3 if matches!(bits, 32 | 64) => { block = bits as usize / 8 * n; 1 }
            6 | 7 if bits == 8 => { block = n; 1 }
            17 if bits == 4 && block > 4 * n => (block - 4 * n) * 2 / n + 1,
            2 if bits == 4 && block > 7 * n => {
                for i in 0..le16(f, 20) as usize { coef.push((le16(f, 22 + i * 4) as i16 as i32, le16(f, 24 + i * 4) as i16 as i32)); }
                if coef.is_empty() { coef = vec![(256, 0), (512, -256), (0, 0), (192, 64), (240, 0), (460, -208), (392, -232)]; }
                (block - 7 * n) * 2 / n + 2
            }
            _ => return None,
        };
        let size = end.saturating_sub(from);
        let mut frames = size / block as u64 * per as u64;
        if per > 1 { let rest = (size % block as u64) as usize; let head = if kind == 2 { 7 } else { 4 } * n; if rest > head { frames += ((rest - head) * 2 / n + if kind == 2 { 2 } else { 1 }) as u64; } if fact > 0 { frames = frames.min(fact); } }
        Some(Wav { i: Info { rate, ch, frames, bits: if per > 1 { 16 } else { bits }, mime: "audio/raw" }, kind, block, per, from, end, at: from, skip: 0, coef })
    }
    fn blocks(&self, d: &[u8], out: &mut Vec<i16>) {
        let n = self.i.ch as usize;
        match (self.kind, self.i.bits) {
            (1, 8) => out.extend(d.iter().map(|b| (*b as i16 - 128) << 8)),
            (1, 16) => out.extend(d.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]))),
            (1, 24) => out.extend(d.chunks_exact(3).map(|b| i16::from_le_bytes([b[1], b[2]]))),
            (1, _) => out.extend(d.chunks_exact(4).map(|b| i16::from_le_bytes([b[2], b[3]]))),
            (3, 32) => out.extend(d.chunks_exact(4).map(|b| pcm(f32::from_le_bytes(b.try_into().unwrap())))),
            (3, _) => out.extend(d.chunks_exact(8).map(|b| pcm(f64::from_le_bytes(b.try_into().unwrap()) as f32))),
            (7, _) => out.extend(d.iter().map(|b| { let b = !*b; let v = (((b & 15) as i32) << 3 | 0x84) << (b >> 4 & 7); (if b & 128 != 0 { 0x84 - v } else { v - 0x84 }) as i16 })),
            (6, _) => out.extend(d.iter().map(|b| { let b = *b ^ 0x55; let e = b >> 4 & 7; let m = ((b & 15) as i32) << 4 | 8; let v = if e > 0 { (m | 0x100) << (e - 1) } else { m }; (if b & 128 != 0 { v } else { -v }) as i16 })),
            (17, _) => {
                let mut st = [(0i32, 0i32); 8];
                if d.len() < 4 * n { return; }
                for c in 0..n { st[c] = (le16(d, c * 4) as i16 as i32, d[c * 4 + 2].min(88) as i32); out.push(st[c].0 as i16); }
                // eight moments of one channel after the other
                for g in d[4 * n..].chunks(4 * n) {
                    let at = out.len();
                    let k = g.len() / (4 * n).max(1) * 8 + if g.len() < 4 * n { g.len() / n * 2 } else { 0 };
                    out.resize(at + k * n, 0);
                    for i in 0..k { for c in 0..n {
                        let b = g.get(c * 4 + i / 2).copied().unwrap_or(0);
                        let v = (if i & 1 == 0 { b & 15 } else { b >> 4 }) as i32;
                        let (p, x) = &mut st[c];
                        let s = STEPS[*x as usize];
                        let mut e = s >> 3;
                        if v & 4 != 0 { e += s; }
                        if v & 2 != 0 { e += s >> 1; }
                        if v & 1 != 0 { e += s >> 2; }
                        *p = (if v & 8 != 0 { *p - e } else { *p + e }).clamp(-32768, 32767);
                        *x = (*x + MOVES[v as usize & 7]).clamp(0, 88);
                        out[at + i * n + c] = *p as i16;
                    } }
                }
            }
            _ => {
                if d.len() < 7 * n { return; }
                let mut st = [(0i32, 0i32, 0i32, (0i32, 0i32)); 8]; // newest, the one before, step, prediction
                for c in 0..n { st[c] = (le16(d, n * 3 + c * 2) as i16 as i32, le16(d, n * 5 + c * 2) as i16 as i32, le16(d, n + c * 2) as i16 as i32, self.coef.get(d[c] as usize).copied().unwrap_or((256, 0))); }
                for c in 0..n { out.push(st[c].1 as i16); }
                for c in 0..n { out.push(st[c].0 as i16); }
                let mut c = 0;
                for b in &d[7 * n..] {
                    for v in [b >> 4, b & 15] {
                        let t = &mut st[c];
                        let e = ((v as i32) << 28) >> 28;
                        let p = ((t.0 * t.3.0 + t.1 * t.3.1) >> 8) + e * t.2;
                        let p = p.clamp(-32768, 32767);
                        *t = (p, t.0, (ADAPT[v as usize] * t.2 >> 8).max(16), t.3);
                        out.push(p as i16);
                        c = (c + 1) % n;
                    }
                }
            }
        }
    }
}
impl Decoder for Wav {
    fn info(&self) -> Info { self.i }
    fn place(&self) -> u64 { self.at }
    fn next(&mut self, s: &mut dyn Src, out: &mut Vec<i16>) -> bool {
        let want = if self.per > 1 { self.block } else { (4096 / self.block).max(1) * self.block };
        let mut b = vec![0; want.min(self.end.saturating_sub(self.at) as usize)];
        let k = s.read(self.at, &mut b);
        b.truncate(if self.per > 1 { k } else { k / self.block * self.block });
        if b.is_empty() { return false; }
        let n0 = out.len();
        let done = (self.at - self.from) / self.block as u64 * self.per as u64;
        self.blocks(&b, out);
        // the last block of ADPCM is filled up with silence
        if self.per > 1 { let left = self.i.frames.saturating_sub(done) as usize * self.i.ch as usize; out.truncate(n0 + left.min(out.len() - n0)); }
        self.at += b.len() as u64;
        let k = (std::mem::take(&mut self.skip) * self.i.ch as usize).min(out.len() - n0);
        out.drain(n0..n0 + k);
        true
    }
    fn seek(&mut self, _: &mut dyn Src, frame: u64) -> u64 {
        let f = frame.min(self.i.frames);
        self.at = self.from + f / self.per as u64 * self.block as u64;
        self.skip = (f % self.per as u64) as usize;
        f
    }
}
