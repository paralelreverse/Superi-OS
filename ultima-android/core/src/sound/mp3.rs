// Parts follow minimp3 (CC0), see NOTICE
//! MPEG audio layer III: MPEG 1, 2 and 2.5, one or two channels, constant or variable rate.
//!
//! A frame's data may begin in the frames before it, so their last 511 bytes are kept, and the transforms overlap:
//! that is all the state there is, about 6 KB.
use super::mp3tab::*;
use super::*;
use std::sync::OnceLock;

struct Bits<'a> { d: &'a [u8], pos: usize, end: usize }
impl Bits<'_> {
    /// The next 32 bits; behind the end there are zeros
    fn peek(&self) -> u32 {
        let i = self.pos >> 3;
        let v = match self.d.get(i..i + 8) { Some(b) => u64::from_be_bytes(b.try_into().unwrap()), None => { let mut b = [0u8; 8]; for k in 0..8 { b[k] = self.d.get(i + k).copied().unwrap_or(0); } u64::from_be_bytes(b) } };
        (v << (self.pos & 7) >> 32) as u32
    }
    fn get(&mut self, n: u32) -> u32 { if n == 0 { return 0; } let v = self.peek() >> (32 - n); self.pos += n as usize; v }
}

/// What the four bytes at the start of a frame say
#[derive(Clone, Copy, Default)]
struct Head { h: [u8; 4] }
impl Head {
    fn new(b: &[u8]) -> Option<Head> {
        let h: [u8; 4] = b.get(..4)?.try_into().unwrap();
        let ok = h[0] == 0xff && (h[1] & 0xf0 == 0xf0 || h[1] & 0xfe == 0xe2) && h[1] >> 1 & 3 == 1 && !matches!(h[2] >> 4, 0 | 15) && h[2] >> 2 & 3 != 3;
        ok.then_some(Head { h })
    }
    fn one(&self) -> bool { self.h[1] & 8 != 0 } // MPEG 1
    fn rate(&self) -> u32 { [44100, 48000, 32000][(self.h[2] >> 2 & 3) as usize] >> !self.one() as u32 >> (self.h[1] & 16 == 0) as u32 }
    fn kbit(&self) -> u32 { const A: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320]; const B: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]; (if self.one() { A } else { B })[(self.h[2] >> 4) as usize] }
    fn per(&self) -> u32 { if self.one() { 1152 } else { 576 } }
    fn size(&self) -> usize { (self.per() * self.kbit() * 125 / self.rate() + (self.h[2] >> 1 & 1) as u32) as usize }
    fn ch(&self) -> usize { if self.h[3] >> 6 == 3 { 1 } else { 2 } }
    fn middle(&self) -> bool { self.h[3] & 0xe0 == 0x60 } // middle and side
    fn placed(&self) -> bool { self.h[3] & 0xd0 == 0x50 } // the right channel holds positions
    fn side(&self) -> usize { match (self.one(), self.ch()) { (true, 2) => 32, (false, 1) => 9, _ => 17 } }
    /// Which row of the tables of bands
    fn row(&self) -> usize { let v = (self.h[2] >> 2 & 3) as usize + ((self.h[1] >> 3 & 1) + (self.h[1] >> 4 & 1)) as usize * 3; v - (v != 0) as usize }
    /// The same kind of frame: what follows a real one
    fn like(&self, o: &Head) -> bool { (self.h[1] ^ o.h[1]) & 0xfe == 0 && (self.h[2] ^ o.h[2]) & 0xc == 0 }
}
#[derive(Default, Clone, Copy)]
struct Gr { len: usize, big: usize, gain: i32, sfc: u32, kind: u32, mixed: bool, longs: usize, shorts: usize, tables: [usize; 3], regions: [i32; 3], sub: [i32; 3], pre: bool, scale: i32, count1: bool, scfsi: u32, tab: &'static [u8] }

struct Work { gr: [[f32; 576]; 2], ist: [[u8; 40]; 2], lin: [[f32; 64]; 33], main: Vec<u8> }
pub struct Mp3 {
    i: Info,
    /// the first frame, the end of the last one, the next one
    start: u64, end: u64, at: u64,
    head: Head,
    kept: Vec<u8>, lap: [[f32; 288]; 2], syn: [[f32; 64]; 15],
    /// samples that the coder has put before the sound; samples that still are to be dropped; those that have come out
    delay: u64, drop: u64, pos: u64, all: u64,
    near: Near, w: Box<Work>,
}
/// Powers of 4/3
fn pow43() -> &'static [f32; 256] { static T: OnceLock<[f32; 256]> = OnceLock::new(); T.get_or_init(|| std::array::from_fn(|i| (i as f64).powf(4. / 3.) as f32)) }
fn p43(x: u32) -> f32 { if x < 256 { pow43()[x as usize] } else { (x as f64).powf(4. / 3.) as f32 } }
/// y * 2^(-e/4)
fn quarter(y: f32, e: i32) -> f32 { const Q: [f32; 4] = [1., 0.840_896_4, 0.707_106_77, 0.594_603_54]; y * Q[(e & 3) as usize] * f32::from_bits(((127 - (e >> 2)).clamp(1, 254) as u32) << 23) }

impl Mp3 {
    pub fn open(s: &mut dyn Src, len: u64) -> Option<Mp3> {
        let mut near = Near::default();
        let mut at0 = 0u64;
        // tags in front, maybe more than one
        while let Some(h) = near.get(s, at0, 10).get(..10) { if &h[..3] != b"ID3" { break; } at0 += 10 + ((h[6] as u64 & 127) << 21 | (h[7] as u64 & 127) << 14 | (h[8] as u64 & 127) << 7 | h[9] as u64 & 127) + if h[5] & 16 != 0 { 10 } else { 0 }; }
        let mut end = len;
        if len > at0 + 128 { let mut t = [0u8; 3]; s.read(len - 128, &mut t); if &t == b"TAG" { end -= 128; } }
        let (mut at, mut head);
        let mut from = at0;
        loop {
            (at, head) = find(s, &mut near, from, end, None, 65536)?;
            // three in a row are no accident
            let (mut a, mut k) = (at, 0);
            while k < 3 && a + 4 <= end { match Head::new(near.get(s, a, 4)) { Some(h) if h.like(&head) => { a += h.size() as u64; k += 1; } _ => break } }
            if k == 3 || a + 4 > end { break; }
            from = at + 1;
            if from > at0 + 65536 { return None; }
        }
        let mut m = Mp3 { i: Info { rate: head.rate(), ch: head.ch() as u32, frames: 0, bits: 16, mime: "audio/mpeg" }, start: at, end, at, head, kept: vec![], lap: [[0.; 288]; 2], syn: [[0.; 64]; 15], delay: 0, drop: 0, pos: 0, all: 0, near, w: Box::new(Work { gr: [[0.; 576]; 2], ist: [[0; 40]; 2], lin: [[0.; 64]; 33], main: vec![] }) };
        // the first frame may be a note about the others
        let per = head.per() as u64;
        let f = m.near.get(s, at, head.size()).to_vec();
        let x = 4 + head.side() + if head.h[1] & 1 == 0 { 2 } else { 0 };
        let mut n = 0u64;
        if matches!(f.get(x..x + 4), Some(b"Xing" | b"Info")) {
            let fl = be32(&f, x + 4);
            let mut o = x + 8;
            if fl & 1 != 0 { n = be32(&f, o) as u64; o += 4; }
            if fl & 2 != 0 { o += 4; }
            if fl & 4 != 0 { o += 100; }
            if fl & 8 != 0 { o += 4; }
            // LAME: how much silence is before and behind
            if let Some(b) = f.get(o + 21..o + 24) { if matches!(&f[o..o + 4], b"LAME" | b"Lavf" | b"Lavc") {
                let (a, z) = ((b[0] as u64) << 4 | b[1] as u64 >> 4, (b[1] as u64 & 15) << 8 | b[2] as u64);
                m.delay = a + 529;
                if n > 0 { m.i.frames = (n * per).saturating_sub(a + z); }
            } }
            m.start += head.size() as u64;
        } else if f.get(36..40) == Some(b"VBRI") { n = be32(&f, 50) as u64; m.start += head.size() as u64; }
        if m.i.frames == 0 {
            // without a note: count what is there, or believe that all frames are as long as the first
            let size = end.saturating_sub(m.start);
            m.i.frames = per * if n > 0 { n } else {
                let (a, k) = if size < 24 << 20 { m.walk(s, m.start, u64::MAX) } else { (0, 0) };
                if k > 0 && (a + 4 > end || m.near.get(s, a, 4).len() == 4) { k } else if len < 1 << 40 { size * 8 * m.i.rate as u64 / (head.kbit() as u64 * 1000 * per) } else { 0 }
            };
        }
        m.at = m.start;
        m.drop = m.delay;
        m.all = m.i.frames;
        Some(m)
    }
    /// For frames that somebody else has found; the first one tells what they are like
    pub fn loose(b: &[u8]) -> Option<Mp3> {
        let head = Head::new(b)?;
        Some(Mp3 { i: Info { rate: head.rate(), ch: head.ch() as u32, frames: 0, bits: 16, mime: "audio/mpeg" }, start: 0, end: 0, at: 0, head, kept: vec![], lap: [[0.; 288]; 2], syn: [[0.; 64]; 15], delay: 0, drop: 0, pos: 0, all: 0, near: Near::default(), w: Box::new(Work { gr: [[0.; 576]; 2], ist: [[0; 40]; 2], lin: [[0.; 64]; 33], main: vec![] }) })
    }
    /// One or more whole frames
    pub fn packet(&mut self, mut b: &[u8], out: &mut Vec<i16>) {
        while let Some(h) = Head::new(b) {
            let n = h.size().min(b.len());
            self.head = h;
            (self.i.rate, self.i.ch) = (h.rate(), h.ch() as u32);
            self.frame(&b[..n], out);
            b = &b[n..];
        }
    }
    /// Go from frame to frame, at most `n`: where that ends and how many there were
    fn walk(&mut self, s: &mut dyn Src, mut at: u64, n: u64) -> (u64, u64) {
        let mut k = 0;
        while k < n && at + 4 <= self.end {
            match Head::new(self.near.get(s, at, 4)) {
                Some(h) if h.like(&self.head) => { at += h.size() as u64; k += 1; }
                _ => match find(s, &mut self.near, at, self.end, Some(self.head), 1 << 20) { Some((a, _)) => at = a, None => break },
            }
        }
        (at, k)
    }
    pub fn reset(&mut self) { self.kept.clear(); self.lap = [[0.; 288]; 2]; self.syn = [[0.; 64]; 15]; }
}
/// The next place where a frame begins and another one follows
fn find(s: &mut dyn Src, near: &mut Near, mut at: u64, end: u64, like: Option<Head>, far: u64) -> Option<(u64, Head)> {
    let stop = end.min(at + far);
    while at + 4 <= stop {
        let b = near.get(s, at, 2048).to_vec();
        if b.len() < 4 { return None; }
        for i in 0..b.len() - 3 {
            if b[i] != 0xff { continue; }
            let Some(h) = Head::new(&b[i..]) else { continue };
            if like.map_or(false, |l| !l.like(&h)) { continue; }
            let (a, n) = (at + i as u64, h.size() as u64);
            if a + n + 4 > end { if a + n <= end { return Some((a, h)); } continue; }
            match Head::new(near.get(s, a + n, 4)) { Some(g) if g.like(&h) => return Some((a, h)), _ => {} }
        }
        at += b.len() as u64 - 3;
    }
    None
}
impl Decoder for Mp3 {
    fn info(&self) -> Info { self.i }
    fn place(&self) -> u64 { self.at }
    fn next(&mut self, s: &mut dyn Src, out: &mut Vec<i16>) -> bool {
        if self.all > 0 && self.pos >= self.all { return false; }
        let h = match Head::new(self.near.get(s, self.at, 4)) { Some(h) if h.like(&self.head) => h, _ => match find(s, &mut self.near, self.at, self.end, Some(self.head), 1 << 20) { Some((a, h)) => { self.at = a; h } None => return false } };
        let f = self.near.get(s, self.at, h.size()).to_vec();
        if f.len() < h.size() || self.at + f.len() as u64 > self.end { return false; }
        self.at += f.len() as u64;
        let n0 = out.len();
        self.head = h;
        self.frame(&f, out);
        // a file whose frames change between one and two channels keeps the number that it began with
        let ch = self.i.ch as usize;
        if h.ch() != ch { let v = out.split_off(n0); if ch == 2 { out.extend(v.iter().flat_map(|x| [*x, *x])); } else { out.extend(v.chunks(2).map(|x| ((x[0] as i32 + x[1] as i32) / 2) as i16)); } }
        let k = (self.drop as usize).min((out.len() - n0) / ch);
        out.drain(n0..n0 + k * ch);
        self.drop -= k as u64;
        let n = (out.len() - n0) / ch;
        if self.all > 0 && self.pos + n as u64 > self.all && self.delay > 0 { out.truncate(n0 + (self.all - self.pos) as usize * ch); }
        self.pos += ((out.len() - n0) / ch) as u64;
        true
    }
    fn setup(&self, _: &mut dyn Src) -> Option<Vec<Vec<u8>>> { Some(vec![]) }
    fn packet(&mut self, s: &mut dyn Src, out: &mut Vec<u8>) -> Option<u64> {
        let (a, h) = match Head::new(self.near.get(s, self.at, 4)) { Some(h) if h.like(&self.head) => (self.at, h), _ => find(s, &mut self.near, self.at, self.end, Some(self.head), 1 << 20)? };
        out.clear();
        out.extend_from_slice(self.near.get(s, a, h.size()));
        if out.len() < h.size() || a + out.len() as u64 > self.end { return None; }
        self.at = a + out.len() as u64;
        // behind a jump come a few frames that prepare the place
        self.pos -= std::mem::take(&mut self.drop).min(self.pos);
        let t = self.pos;
        self.pos += h.per() as u64;
        Some(t)
    }
    fn seek(&mut self, s: &mut dyn Src, frame: u64) -> u64 {
        let per = self.head.per() as u64;
        let t = frame.min(self.i.frames) + self.delay;
        // a few frames earlier, as what they hold back is needed
        let first = (t / per).saturating_sub(if self.head.one() { 3 } else { 6 });
        let (at, k) = self.walk(s, self.start, first);
        self.reset();
        self.at = at;
        self.drop = t.saturating_sub(k * per);
        self.pos = t - self.delay;
        self.pos
    }
}

impl Mp3 {
    /// One frame: 1152 or 576 moments
    fn frame(&mut self, f: &[u8], out: &mut Vec<i16>) {
        let h = self.head;
        let (ch, grs) = (h.ch(), if h.one() { 2 } else { 1 });
        let from = 4 + if h.h[1] & 1 == 0 { 2 } else { 0 };
        let n0 = out.len();
        let silent = |out: &mut Vec<i16>| out.resize(n0 + h.per() as usize * ch, 0);
        let mut b = Bits { d: f, pos: from * 8, end: f.len() * 8 };
        let mut gr = [Gr::default(); 4];
        let Some(back) = side(&mut b, &h, &mut gr[..grs * ch]) else { self.kept.clear(); return silent(out) };
        let body = &f[(from + h.side()).min(f.len())..];
        let have = self.kept.len() >= back;
        let mut main = std::mem::take(&mut self.w.main);
        main.clear();
        main.extend_from_slice(&self.kept[self.kept.len() - back.min(self.kept.len())..]);
        main.extend_from_slice(body);
        let mut b = Bits { d: &main, pos: 0, end: main.len() * 8 };
        if have {
            for g in 0..grs {
                for r in &mut self.w.gr { r.fill(0.); }
                for c in 0..ch {
                    let x = &gr[g * ch + c];
                    let end = b.pos + x.len;
                    let mut scf = [0f32; 40];
                    scales(&mut b, &h, x, c, &mut self.w.ist[c], &mut scf);
                    pairs(&mut b, x, &scf, &mut self.w.gr[c], end);
                    b.pos = end;
                }
                self.transform(&h, &gr[g * ch..][..ch]);
                self.synth(ch, out);
            }
        } else { silent(out); }
        // what is left belongs to the frames that follow
        let p = (b.pos + 7) / 8;
        let p = if have { p.min(main.len()) } else { 0 };
        let p = p.max(main.len().saturating_sub(511));
        self.kept.clear();
        self.kept.extend_from_slice(&main[p..]);
        self.w.main = main;
    }
    fn transform(&mut self, h: &Head, gr: &[Gr]) {
        let w = &mut *self.w;
        let ch = gr.len();
        let [l, r] = &mut w.gr;
        if h.placed() { intensity(l, r, &mut w.ist[1], h, gr); } else if h.middle() { for (a, b) in l.iter_mut().zip(r.iter_mut()) { (*a, *b) = (*a + *b, *a - *b); } }
        for c in 0..ch {
            let (g, x) = (&gr[c], &mut w.gr[c]);
            let mut long = if g.mixed { 2 } else { 0 };
            if h.h[2] >> 2 & 3 == 2 && h.h[1] & 0x18 == 0 { long *= 2; } // 8 kHz
            let mut bands = 31;
            if g.shorts > 0 {
                bands = (long as i32 - 1).max(0) as usize;
                // three short blocks lie band by band, they are wanted moment by moment
                let mut t = [0f32; 576];
                let (mut at, mut o) = (long * 18, 0);
                for n in g.tab[g.longs..].chunks(3) { let n = n[0] as usize; if n == 0 || at + 3 * n > 576 { break; } for i in 0..n { t[o] = x[at + i]; t[o + 1] = x[at + n + i]; t[o + 2] = x[at + 2 * n + i]; o += 3; } at += 3 * n; }
                x[long * 18..long * 18 + o].copy_from_slice(&t[..o]);
            }
            for k in 0..bands { for i in 0..8 { let (u, d) = (x[k * 18 + 18 + i], x[k * 18 + 17 - i]); x[k * 18 + 18 + i] = u * CS[i] - d * CA[i]; x[k * 18 + 17 - i] = u * CA[i] + d * CS[i]; } }
            let lap = &mut self.lap[c];
            let mut k = 0;
            if g.kind == 2 { while k < long { long_block(&mut x[k * 18..][..18], &mut lap[k * 9..][..9], &WINDOWS[0]); k += 1; } while k < 32 { short_blocks(&mut x[k * 18..][..18], &mut lap[k * 9..][..9]); k += 1; } }
            else { while k < 32 { long_block(&mut x[k * 18..][..18], &mut lap[k * 9..][..9], &WINDOWS[(g.kind == 3 && k >= long) as usize]); k += 1; } }
            for k in (1..32).step_by(2) { for i in (1..18).step_by(2) { x[k * 18 + i] = -x[k * 18 + i]; } }
        }
    }
    /// The filter bank: 18 times 32 bands become 32 moments
    fn synth(&mut self, ch: usize, out: &mut Vec<i16>) {
        let w = &mut *self.w;
        for c in 0..ch { for i in 0..18 { dct32(&mut w.gr[c], i); } }
        w.lin[..15].copy_from_slice(&self.syn);
        let at = out.len();
        out.resize(at + 576 * ch, 0);
        let (l, r) = w.gr.split_at(1);
        let (l, r) = (&l[0], if ch == 2 { &r[0] } else { &l[0] });
        for i in (0..18).step_by(2) { window(l, r, i, &mut w.lin.as_flattened_mut()[i * 64..], ch, &mut out[at + 32 * ch * i..][..64 * ch]); }
        self.syn.copy_from_slice(&w.lin[18..33]);
    }
}
const CS: [f32; 8] = [0.857_492_93, 0.881_742, 0.949_628_65, 0.983_314_6, 0.995_517_8, 0.999_160_56, 0.999_899_2, 0.999_993_16];
const CA: [f32; 8] = [0.514_495_76, 0.471_731_97, 0.313_377_45, 0.181_913_2, 0.094_574_19, 0.040_965_58, 0.014_198_56, 0.003_699_97];

/// Side information: where the data begins, in bytes before this frame
fn side(b: &mut Bits, h: &Head, gr: &mut [Gr]) -> Option<usize> {
    let (one, mono, row) = (h.one(), h.ch() == 1, h.row());
    let ch = h.ch() as u32;
    let mut scfsi = 0;
    let back = if one { let v = b.get(9); scfsi = b.get(if mono { 9 } else { 11 }); v } else { b.get(8 + ch) >> ch } as usize;
    // five private bits and four of the only channel, or three and eight
    for g in gr {
        if mono { scfsi <<= 4; }
        *g = Gr { len: b.get(12) as usize, big: b.get(9) as usize, gain: b.get(8) as i32, sfc: b.get(if one { 4 } else { 9 }), longs: 22, tab: &LONG[row], ..Gr::default() };
        if g.big > 288 { return None; }
        let t;
        if b.get(1) != 0 {
            g.kind = b.get(2);
            if g.kind == 0 { return None; }
            g.mixed = b.get(1) != 0;
            g.regions = [7, 255, 255];
            if g.kind == 2 {
                scfsi &= 0x0f0f;
                if g.mixed { g.tab = &MIXED[row]; g.longs = if one { 8 } else { 6 }; g.shorts = 30; } else { g.regions[0] = 8; g.tab = &SHORT[row]; g.longs = 0; g.shorts = 39; }
            }
            t = b.get(10) << 5;
            for s in &mut g.sub { *s = b.get(3) as i32; }
        } else { t = b.get(15); g.regions = [b.get(4) as i32, b.get(3) as i32, 255]; }
        g.tables = [t >> 10, t >> 5 & 31, t & 31].map(|x| x as usize);
        g.pre = if one { b.get(1) != 0 } else { g.sfc >= 500 };
        g.scale = b.get(1) as i32;
        g.count1 = b.get(1) != 0;
        g.scfsi = scfsi >> 12 & 15;
        scfsi <<= 4;
    }
    (b.pos <= b.end).then_some(back)
}
/// Scale factors, as what each band is multiplied with
fn scales(b: &mut Bits, h: &Head, g: &Gr, ch: usize, ist: &mut [u8; 40], out: &mut [f32; 40]) {
    let mut parts = &PARTS[(g.shorts != 0) as usize + (g.longs == 0) as usize][..];
    let (mut size, mut scfsi) = ([0u32; 4], g.scfsi as i32);
    if h.one() { let p = SIZES[g.sfc as usize] as u32; size = [p >> 2, p >> 2, p & 3, p & 3]; } else {
        let is = (h.placed() && ch == 1) as usize;
        let mut v = g.sfc as i32 >> is;
        let mut k = is * 12;
        loop {
            let mut m = 1;
            for i in (0..4).rev() { size[i] = (v / m % MODS[k + i] as i32) as u32; m *= MODS[k + i] as i32; }
            v -= m;
            k += 4;
            if v < 0 { break; }
        }
        parts = &parts[k..];
        // here no position is a mark of its own
        scfsi = -16;
    }
    let mut f = [0i32; 44];
    let mut at = 0;
    for i in 0..4 {
        let n = parts[i] as usize;
        if n == 0 { break; }
        if scfsi & 8 != 0 && scfsi >= 0 { for k in 0..n { f[at + k] = ist[at + k] as i32; } }
        else {
            let bits = size[i];
            let top = if scfsi < 0 { (1i32 << bits) - 1 } else { -1 };
            for k in 0..n { let s = b.get(bits) as i32; f[at + k] = s; ist[at + k] = if bits > 0 && s == top { 255 } else { s as u8 }; }
        }
        at += n;
        scfsi *= 2;
    }
    for k in at..at + 3 { f[k] = 0; }
    let shift = g.scale + 1;
    if g.shorts > 0 { for i in (0..g.shorts).step_by(3) { for k in 0..3 { f[g.longs + i + k] += g.sub[k] << (3 - shift); } } }
    else if g.pre { for (i, p) in [1, 1, 1, 1, 2, 2, 3, 3, 3, 2].iter().enumerate() { f[11 + i] += p; } }
    // the window of the synthesis brings the rest of what makes 16-bit samples
    let e = 214 - g.gain + if h.middle() { 2 } else { 0 };
    for i in 0..(g.longs + g.shorts).min(40) { out[i] = quarter(1., e + (f[i] << shift)); }
}
/// Huffman codes: pairs with big values, then fours of ones
fn pairs(b: &mut Bits, g: &Gr, scf: &[f32; 40], x: &mut [f32; 576], end: usize) {
    let p = pow43();
    let (mut at, mut left, mut band, mut region) = (0usize, g.big, 0usize, 0usize);
    let mut one = 0.;
    while left > 0 && region < 3 {
        let t = g.tables[region];
        let mut n = g.regions[region];
        region += 1;
        let (book, lin) = (&CODES[CODES_AT[t] as usize..], LINBITS[t] as u32);
        loop {
            let w = g.tab.get(band).copied().unwrap_or(0) as usize / 2;
            one = scf.get(band).copied().unwrap_or(0.);
            band += 1;
            for _ in 0..w.min(left) {
                let v = b.peek();
                let (mut used, mut k) = (0u32, 5u32);
                let mut leaf = book[(v >> 27) as usize] as i32;
                while leaf < 0 { used += k; k = (leaf & 7) as u32; leaf = book[(((v << used) as u64 >> (32 - k)) as i64 - (leaf >> 3) as i64) as usize] as i32; }
                b.pos += (used + (leaf >> 8) as u32) as usize;
                for _ in 0..2 {
                    let mut q = (leaf & 15) as u32;
                    leaf >>= 4;
                    if q == 15 && lin > 0 { q += b.get(lin); }
                    if q > 0 { let m = if q < 256 { p[q as usize] } else { p43(q) } * one; x[at] = if b.get(1) != 0 { -m } else { m }; }
                    at += 1;
                }
            }
            left = left.saturating_sub(w);
            n -= 1;
            if left == 0 || n < 0 || w == 0 { break; }
        }
    }
    // where the last band goes on
    let mut room = { let mut e = 0usize; for k in 0..band { e += g.tab[k] as usize; } e.saturating_sub(at) };
    let quads: &[u8] = if g.count1 { &QUADS_B } else { &QUADS_A };
    while at + 4 <= 576 {
        let v = b.peek();
        let mut leaf = quads[(v >> 28) as usize] as u32;
        if leaf & 8 == 0 { leaf = quads[((leaf >> 3) + (v << 4 >> (32 - (leaf & 3)))) as usize] as u32; }
        b.pos += (leaf & 7) as usize;
        if b.pos > end { break; }
        for s in 0..4 {
            if room == 0 { let n = g.tab.get(band).copied().unwrap_or(0) as usize; if n == 0 { return; } one = scf[band]; band += 1; room = n; }
            if leaf & 128 >> s != 0 { x[at] = if b.get(1) != 0 { -one } else { one }; }
            at += 1;
            room -= 1;
        }
    }
}
/// The upper bands of the right channel only say where the sound comes from
fn intensity(l: &mut [f32; 576], r: &mut [f32; 576], ist: &mut [u8; 40], h: &Head, gr: &[Gr]) {
    let g = &gr[0];
    let n = g.longs + g.shorts;
    let step = if g.shorts > 0 { 3 } else { 1 };
    let mut top = [-1i32; 3];
    let mut at = 0;
    for i in 0..n { let w = g.tab[i] as usize; if r[at..at + w].iter().any(|v| *v != 0.) { top[i % 3] = i as i32; } at += w; }
    if g.longs > 0 { top = [top[0].max(top[1]).max(top[2]); 3]; }
    for i in 0..step { let k = n - step + i; let prev = k - step; ist[k] = if top[i] >= prev as i32 { if h.one() { 3 } else { 0 } } else { ist[prev] }; }
    const PAN: [f32; 7] = [0., 0.211_324_87, 0.366_025_4, 0.5, 0.633_974_6, 0.788_675_13, 1.];
    let (ms, max) = (h.h[3] & 0x20 != 0, if h.one() { 7 } else { 64 });
    let mut at = 0;
    for i in 0..n {
        let w = g.tab[i] as usize;
        let p = ist[i] as i32;
        let (a, b) = (&mut l[at..at + w], &mut r[at..at + w]);
        if i as i32 > top[i % 3] && p < max {
            let s = if ms { std::f32::consts::SQRT_2 } else { 1. };
            let (kl, kr) = if h.one() { (PAN[p as usize], 1. - PAN[p as usize]) } else { let k = quarter(1., (p + 1) >> 1 << (gr[1].sfc & 1)); if p & 1 != 0 { (k, 1.) } else { (1., k) } };
            for (x, y) in a.iter_mut().zip(b.iter_mut()) { *y = *x * kr * s; *x *= kl * s; }
        } else if ms { for (x, y) in a.iter_mut().zip(b.iter_mut()) { (*x, *y) = (*x + *y, *x - *y); } }
        at += w;
    }
}

const TW: [f32; 18] = [0.737_277_34, 0.793_353_34, 0.843_391_45, 0.887_010_83, 0.923_879_53, 0.953_716_95, 0.976_296, 0.991_444_86, 0.999_048_2, 0.675_590_2, 0.608_761_43, 0.537_299_6, 0.461_748_6, 0.382_683_43, 0.300_705_8, 0.216_439_61, 0.130_526_19, 0.043_619_38];
/// For normal blocks, and for those behind short ones
const WINDOWS: [[f32; 18]; 2] = [
    [0.999_048_2, 0.991_444_86, 0.976_296, 0.953_716_95, 0.923_879_53, 0.887_010_83, 0.843_391_45, 0.793_353_34, 0.737_277_34, 0.043_619_38, 0.130_526_19, 0.216_439_61, 0.300_705_8, 0.382_683_43, 0.461_748_6, 0.537_299_6, 0.608_761_43, 0.675_590_2],
    [1., 1., 1., 1., 1., 1., 0.991_444_86, 0.923_879_53, 0.793_353_34, 0., 0., 0., 0., 0., 0., 0.130_526_19, 0.382_683_43, 0.608_761_43]];
fn dct9(y: &mut [f32; 9]) {
    let [s0, s1, s2, s3, s4, s5, s6, s7, s8] = *y;
    let (t0, u0) = (s0 + s6 * 0.5, s0 - s6);
    let (t4, t2, u6, u4) = ((s4 + s2) * 0.939_692_6, (s8 + s2) * 0.766_044_44, (s4 - s8) * 0.173_648_18, s4 + s8 - s2);
    let a = u0 - u4 * 0.5;
    y[4] = u4 + u0;
    let (b8, b0, b4) = (t0 - t2 + u6, t0 - t4 + t2, t0 + t4 - u6);
    let v3 = s3 * 0.866_025_4;
    let (t0, t4, t2, v1) = ((s5 + s1) * 0.984_807_75, (s5 - s7) * 0.342_020_14, (s1 + s7) * 0.642_787_6, (s1 - s5 - s7) * 0.866_025_4);
    let (c5, c7, c3) = (t0 - v3 - t2, t4 - v3 - t0, t4 + v3 - t2);
    y[0] = b4 - c7; y[1] = a + v1; y[2] = b0 - c3; y[3] = b8 + c5; y[5] = b8 - c5; y[6] = b0 + c3; y[7] = a - v1; y[8] = b4 + c7;
}
fn long_block(x: &mut [f32], lap: &mut [f32], win: &[f32; 18]) {
    let (mut co, mut si) = ([0f32; 9], [0f32; 9]);
    co[0] = -x[0];
    si[0] = x[17];
    for i in 0..4 { si[8 - 2 * i] = x[4 * i + 1] - x[4 * i + 2]; co[1 + 2 * i] = x[4 * i + 1] + x[4 * i + 2]; si[7 - 2 * i] = x[4 * i + 4] - x[4 * i + 3]; co[2 + 2 * i] = -(x[4 * i + 3] + x[4 * i + 4]); }
    dct9(&mut co);
    dct9(&mut si);
    for i in [1, 3, 5, 7] { si[i] = -si[i]; }
    for i in 0..9 {
        let (o, sum) = (lap[i], co[i] * TW[9 + i] + si[i] * TW[i]);
        lap[i] = co[i] * TW[i] - si[i] * TW[9 + i];
        x[i] = o * win[i] - sum * win[9 + i];
        x[17 - i] = o * win[9 + i] + sum * win[i];
    }
}
fn short_blocks(x: &mut [f32], lap: &mut [f32]) {
    const T: [f32; 6] = [0.793_353_34, 0.923_879_53, 0.991_444_86, 0.608_761_43, 0.382_683_43, 0.130_526_19];
    let t: [f32; 18] = x[..].try_into().unwrap();
    let dct3 = |a: f32, b: f32, c: f32| { let (m, n) = (b * 0.866_025_4, a - c * 0.5); [n + m, a + c, n - m] };
    let mut two = |k: usize, over: &mut [f32]| -> [f32; 6] {
        let x = &t[k..];
        let co = dct3(-x[0], x[6] + x[3], x[12] + x[9]);
        let mut si = dct3(x[15], x[12] - x[9], x[6] - x[3]);
        si[1] = -si[1];
        let mut d = [0f32; 6];
        for i in 0..3 { let (o, s) = (over[i], co[i] * T[3 + i] + si[i] * T[i]); over[i] = co[i] * T[i] - si[i] * T[3 + i]; d[i] = o * T[2 - i] - s * T[5 - i]; d[5 - i] = o * T[5 - i] + s * T[2 - i]; }
        d
    };
    x[..6].copy_from_slice(&lap[..6]);
    let (a, b) = lap.split_at_mut(6);
    x[6..12].copy_from_slice(&two(0, b));
    x[12..18].copy_from_slice(&two(1, b));
    a.copy_from_slice(&two(2, b));
}
fn dct32(g: &mut [f32; 576], k: usize) {
    let mut t = [[0f32; 8]; 4];
    for i in 0..8 {
        let (a, b, c, d) = (g[k + i * 18], g[k + (15 - i) * 18], g[k + (16 + i) * 18], g[k + (31 - i) * 18]);
        let (t0, t1, t2, t3) = (a + d, b + c, (b - c) * SEC[3 * i], (a - d) * SEC[3 * i + 1]);
        t[0][i] = t0 + t1; t[1][i] = (t0 - t1) * SEC[3 * i + 2]; t[2][i] = t3 + t2; t[3][i] = (t3 - t2) * SEC[3 * i + 2];
    }
    for x in &mut t {
        let [mut x0, mut x1, mut x2, mut x3, mut x4, mut x5, mut x6, mut x7] = *x;
        let mut y = x0 - x7; x0 += x7;
        x7 = x1 - x6; x1 += x6;
        x6 = x2 - x5; x2 += x5;
        x5 = x3 - x4; x3 += x4;
        x4 = x0 - x3; x0 += x3;
        x3 = x1 - x2; x1 += x2;
        x[0] = x0 + x1;
        x[4] = (x0 - x1) * 0.707_106_77;
        x5 += x6;
        x6 = (x6 + x7) * 0.707_106_77;
        x7 += y;
        x3 = (x3 + x4) * 0.707_106_77;
        x5 -= x7 * 0.198_912_37;
        x7 += x5 * 0.382_683_43;
        x5 -= x7 * 0.198_912_37;
        x0 = y - x6; y += x6;
        x[1] = (y + x7) * 0.509_795_6; x[2] = (x4 + x3) * 0.541_196_1; x[3] = (x0 - x5) * 0.601_344_9; x[5] = (x0 + x5) * 0.899_976_2; x[6] = (x4 - x3) * 1.306_563; x[7] = (y - x7) * 2.562_915_6;
    }
    for i in 0..7 {
        let o = k + i * 72;
        g[o] = t[0][i]; g[o + 18] = t[2][i] + t[3][i] + t[3][i + 1]; g[o + 36] = t[1][i] + t[1][i + 1]; g[o + 54] = t[2][i + 1] + t[3][i] + t[3][i + 1];
    }
    let o = k + 7 * 72;
    g[o] = t[0][7]; g[o + 18] = t[2][7] + t[3][7]; g[o + 36] = t[1][7]; g[o + 54] = t[3][7];
}
/// Two times 32 moments of both channels. `v`: what the filter remembers, 15 rows of 64 before the new ones
fn window(l: &[f32; 576], r: &[f32; 576], k: usize, v: &mut [f32], ch: usize, out: &mut [i16]) {
    let sc = |x: f32| (x.round_ties_even()).clamp(-32768., 32767.) as i16;
    const Z: usize = 15 * 64;
    v[Z + 60] = l[k + 18 * 16]; v[Z + 61] = r[k + 18 * 16]; v[Z + 62] = l[k]; v[Z + 63] = r[k];
    v[Z + 124] = l[k + 1 + 18 * 16]; v[Z + 125] = r[k + 1 + 18 * 16]; v[Z + 126] = l[k + 1]; v[Z + 127] = r[k + 1];
    let pair = |v: &[f32], o: usize| -> (f32, f32) {
        let z = |i: usize| v[o + i * 64];
        let a = (z(14) - z(0)) * 29. + (z(1) + z(13)) * 213. + (z(12) - z(2)) * 459. + (z(3) + z(11)) * 2037. + (z(10) - z(4)) * 5153. + (z(5) + z(9)) * 6574. + (z(8) - z(6)) * 37489. + z(7) * 75038.;
        let y = |i: usize| v[o + 2 + i * 64];
        let b = y(14) * 104. + y(12) * 1567. + y(10) * 9727. + y(8) * 64019. - y(6) * 9975. - y(4) * 45. + y(2) * 146. - y(0) * 5.;
        (a, b)
    };
    for c in 0..ch {
        let (a, b) = pair(v, 4 * 15 + c);
        out[c] = sc(a); out[16 * ch + c] = sc(b);
        let (a, b) = pair(v, 4 * 15 + 64 + c);
        out[32 * ch + c] = sc(a); out[48 * ch + c] = sc(b);
    }
    for i in (0..15).rev() {
        let w = &WIN[14 - i];
        let p = Z + 4 * i;
        v[p] = l[k + 18 * (31 - i)]; v[p + 1] = r[k + 18 * (31 - i)]; v[p + 2] = l[k + 1 + 18 * (31 - i)]; v[p + 3] = r[k + 1 + 18 * (31 - i)];
        v[p + 64] = l[k + 1 + 18 * (1 + i)]; v[p + 65] = r[k + 1 + 18 * (1 + i)]; v[p - 62] = l[k + 18 * (1 + i)]; v[p - 61] = r[k + 18 * (1 + i)];
        let (mut a, mut b) = ([0f32; 4], [0f32; 4]);
        for m in 0..8 {
            let (w0, w1) = (w[2 * m], w[2 * m + 1]);
            let (vz, vy) = (p - m * 64, p - (15 - m) * 64);
            for j in 0..4 {
                b[j] += v[vz + j] * w1 + v[vy + j] * w0;
                let d = v[vz + j] * w0 - v[vy + j] * w1;
                // the first and every second of the later ones the one way, the rest the other
                if m == 0 || m % 2 == 0 { a[j] += d; } else { a[j] -= d; }
            }
        }
        for c in 0..ch {
            out[(15 - i) * ch + c] = sc(a[c]); out[(17 + i) * ch + c] = sc(b[c]);
            out[(47 - i) * ch + c] = sc(a[2 + c]); out[(49 + i) * ch + c] = sc(b[2 + c]);
        }
    }
}
