// Parts follow libopus (BSD-3-Clause), see NOTICE
//! Opus (RFC 6716, 7845): what the web, web radio and chats play. Always 48000 samples a second.
mod celt;
mod ec;
mod silk;
mod tab;
use super::ogg::Ogg;
use super::*;
use celt::Celt;
use ec::Ec;
use silk::Silk;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Silk, Both, Celt }
/// One stream of one or two channels
struct Stream { ch: usize, silk: Silk, celt: Celt, mode: Option<Mode>, extra: bool, win: Vec<f32>, size: usize }
/// What the first byte says: which halves are in it, how wide (0 to 4), samples of a frame, two channels
fn toc(b: u8) -> (Mode, usize, usize, bool) {
    let c = (b >> 3) as usize;
    let (m, w, n) = match c { 0..=11 => (Mode::Silk, c >> 2, [480, 960, 1920, 2880][c & 3]), 12..=15 => (Mode::Both, 3 + (c >> 1 & 1), [480, 960][c & 1]), _ => (Mode::Celt, [0, 2, 3, 4][c >> 2 & 3], 120 << (c & 3)) };
    (m, w, n, b & 4 != 0)
}
/// How many samples a packet has
pub fn length(p: &[u8]) -> usize { if p.is_empty() { return 0; } toc(p[0]).2 * match p[0] & 3 { 0 => 1, 1 | 2 => 2, _ => p.get(1).map_or(0, |b| *b as usize & 63) } }
/// The frames of a packet. `own`: it says itself how long it is, as others follow; then also what is left
fn frames(p: &[u8], own: bool) -> Option<(Vec<&[u8]>, &[u8])> {
    fn size(p: &mut &[u8]) -> Option<usize> { let a = *p.first()? as usize; if a < 252 { *p = &p[1..]; return Some(a); } let b = *p.get(1)? as usize; *p = &p[2..]; Some(b * 4 + a) }
    let t = *p.first()?;
    let mut r = &p[1..];
    let mut pad = 0;
    let mut l = vec![];
    match t & 3 {
        0 => l.push(if own { size(&mut r)? } else { r.len() }),
        1 => { let n = if own { size(&mut r)? } else { if r.len() & 1 != 0 { return None; } r.len() / 2 }; l = vec![n; 2]; }
        2 => { let a = size(&mut r)?; l.push(a); l.push(if own { size(&mut r)? } else { r.len().checked_sub(a)? }); }
        _ => {
            let c = *r.first()?;
            r = &r[1..];
            let n = c as usize & 63;
            if n == 0 || toc(t).2 * n > 5760 { return None; }
            if c & 64 != 0 { loop { let b = *r.first()? as usize; r = &r[1..]; pad += b.min(254); if b < 255 { break; } } }
            if c & 128 != 0 { for _ in 0..n - 1 { l.push(size(&mut r)?); } let used: usize = l.iter().sum(); l.push(if own { size(&mut r)? } else { r.len().checked_sub(pad + used)? }); }
            else { let k = if own { size(&mut r)? } else { let k = r.len().checked_sub(pad)?; if k % n != 0 { return None; } k / n }; l = vec![k; n]; }
        }
    }
    let mut o = vec![];
    for n in l { if n > 1275 { return None; } o.push(r.get(..n)?); r = &r[n..]; }
    Some((o, r.get(pad..)?))
}
impl Stream {
    fn new(ch: usize) -> Stream { Stream { ch, silk: Silk::new(ch), celt: Celt::new(ch), mode: None, extra: false, win: (0..120).map(|i| { let s = (std::f32::consts::FRAC_PI_2 * (i as f32 + 0.5) / 120.).sin(); (std::f32::consts::FRAC_PI_2 * s * s).sin().powi(2) }).collect(), size: 960 } }
    fn packet<'a>(&mut self, p: &'a [u8], own: bool, out: &mut Vec<f32>) -> Option<&'a [u8]> {
        let (mode, wide, n, two) = toc(*p.first()?);
        let (l, rest) = frames(p, own)?;
        self.size = n;
        for f in l { let at = out.len(); out.resize(at + n * self.ch, 0.); if f.len() > 1 { self.frame(Some((f, mode, wide, two)), &mut out[at..]); } else { self.gap(&mut out[at..]); } }
        Some(rest)
    }
    /// 120 samples from one sound to another: a, then b
    fn blend(&self, a: &[f32], b: &mut [f32]) { for i in 0..120 { for k in 0..self.ch { let j = i * self.ch + k; b[j] = self.win[i] * b[j] + (1. - self.win[i]) * a[j]; } } }
    fn gap(&mut self, out: &mut [f32]) { let mut o = out; while !o.is_empty() { let n = [960, 480, 240, 120].into_iter().find(|n| n * self.ch <= o.len()).unwrap_or(o.len() / self.ch); let (a, b) = o.split_at_mut(n * self.ch); self.frame(None, a); o = b; } }
    fn frame(&mut self, f: Option<(&[u8], Mode, usize, bool)>, out: &mut [f32]) {
        let ch = self.ch;
        let n = out.len() / ch;
        let (lm, five) = (|n: usize| (n / 120).trailing_zeros() as usize, 240 * ch);
        let mut ec = f.map(|f| Ec::new(f.0));
        let Some(mode) = f.map_or(self.mode, |f| Some(f.1)) else { out.fill(0.); return };
        let (wide, two) = f.map_or((4, ch == 2), |f| (f.2, f.3));
        let c = if two { 2 } else { 1 };
        // another kind than before: the old one is heard a little longer
        let was = self.mode;
        let mut old = vec![];
        let turn = f.is_some() && was.is_some_and(|w| mode == Mode::Celt && w != Mode::Celt && !self.extra || mode != Mode::Celt && w == Mode::Celt);
        if turn && mode == Mode::Celt { old = vec![0.; five.min(out.len())]; self.frame(None, &mut old); }
        let mut voice = vec![];
        if mode != Mode::Celt {
            if was == Some(Mode::Celt) { self.silk = Silk::new(ch); }
            let khz = if mode == Mode::Silk { [8, 12, 16, 16, 16][wide] } else { 16 };
            let khz = if f.is_none() { 0 } else { khz };
            let ms = (n / 48).max(10);
            let mut first = true;
            while voice.len() < out.len() { self.voice(ec.as_mut(), first, ms, c, khz, &mut voice); first = false; }
        }
        // a frame of music at the seam between the two kinds
        let (mut extra, mut before, mut more) = (false, false, &[][..]);
        if let (Some(e), Some((d, ..)), true) = (&mut ec, f, mode != Mode::Celt) {
            if e.tell() + 17 + 20 * (mode == Mode::Both) as i32 <= 8 * d.len() as i32 {
                extra = mode == Mode::Silk || e.logp(12);
                if extra {
                    before = e.logp(1);
                    let k = if mode == Mode::Both { e.uint(256) as usize + 2 } else { d.len() - ((e.tell() + 7) >> 3) as usize };
                    if k > d.len() || ((d.len() - k) * 8) < e.tell() as usize { extra = false; } else { e.shrink(k); more = &d[d.len() - k..]; }
                }
            }
        }
        let turn = turn && !extra;
        if turn && mode != Mode::Celt { old = vec![0.; five.min(out.len())]; let m = self.mode; self.celt_gap(&mut old); self.mode = m; }
        let end = [13, 17, 17, 19, 21][wide];
        let mut seam = vec![0f32; five];
        if extra && before { self.celt.decode(Some(&mut Ec::new(more)), c, 1, 0, end, &mut seam); }
        let start = if mode == Mode::Celt { 0 } else { 17 };
        if mode != Mode::Silk {
            if was.is_some_and(|w| w != mode) && !self.extra { self.celt.reset(); }
            self.celt.decode(ec.as_mut(), c, lm(n.min(960)), start, end, &mut out[..n.min(960) * ch]);
        } else {
            out.fill(0.);
            // the music part fades out
            if was == Some(Mode::Both) && !(extra && before && self.extra) { self.celt.decode(Some(&mut Ec::new(&[255, 255])), c, 0, 0, end, &mut out[..120 * ch]); }
        }
        for (o, v) in out.iter_mut().zip(&voice) { *o += *v as f32 / 32768.; }
        if extra && !before {
            self.celt.reset();
            self.celt.decode(Some(&mut Ec::new(more)), c, 1, 0, end, &mut seam);
            let at = out.len() - 120 * ch;
            let mut b = seam[120 * ch..].to_vec();
            self.blend(&out[at..], &mut b);
            out[at..].copy_from_slice(&b);
        }
        if extra && before { out[..120 * ch].copy_from_slice(&seam[..120 * ch]); self.blend(&seam[120 * ch..], &mut out[120 * ch..]); }
        if turn { if out.len() >= five { out[..120 * ch].copy_from_slice(&old[..120 * ch]); self.blend(&old[120 * ch..], &mut out[120 * ch..]); } else { self.blend(&old, out); } }
        self.mode = Some(mode);
        self.extra = extra && !before;
    }
    fn celt_gap(&mut self, out: &mut [f32]) { let n = out.len() / self.ch; self.celt.decode(None, self.ch, (n / 120).trailing_zeros() as usize, 0, 21, out); }
    fn voice(&mut self, ec: Option<&mut Ec>, first: bool, ms: usize, c: usize, khz: usize, out: &mut Vec<i16>) { self.silk.decode(ec, first, ms, c, khz, out); }
}
/// The decoder for a whole file or a line of packets: one or more streams, their order, how much louder
pub struct Opus { i: Info, l: Vec<Stream>, map: Vec<u8>, pairs: usize, gain: f32, skip: u64, head: Vec<u8>, room: Vec<f32>, o: Ogg, first: u64, pos: u64, drop: u64, buf: Vec<u8>, /* for whoever has only packets: so much at the front is left out */ pub ahead: u64 }
impl Opus {
    /// From "OpusHead"
    pub fn new(h: &[u8]) -> Option<Opus> {
        if h.len() < 19 || !h.starts_with(b"OpusHead") || h[8] >> 4 != 0 { return None; }
        let ch = h[9] as usize;
        let (many, pairs, map) = if h[18] == 0 { if !(1..=2).contains(&ch) { return None; } (1, ch - 1, vec![0u8, 1][..ch].to_vec()) } else { (*h.get(19)? as usize, *h.get(20)? as usize, h.get(21..21 + ch)?.to_vec()) };
        // the file has them as Vorbis does, Android from the front to the back
        let order: &[usize] = match (h[18], ch) { (1, 3) => &[0, 2, 1], (1, 5) => &[0, 2, 1, 3, 4], (1, 6) => &[0, 2, 1, 5, 3, 4], (1, 7) => &[0, 2, 1, 6, 5, 3, 4], (1, 8) => &[0, 2, 1, 7, 5, 6, 3, 4], _ => &[] };
        let map = if order.is_empty() { map } else { order.iter().map(|i| map[*i]).collect() };
        if ch == 0 || ch > 8 || many == 0 || pairs > many || many + pairs > 255 || map.iter().any(|m| *m != 255 && *m as usize >= many + pairs) { return None; }
        let skip = le16(h, 10) as u64;
        Some(Opus { i: Info { rate: 48000, ch: ch as u32, frames: 0, bits: 16, mime: "audio/opus" }, l: (0..many).map(|i| Stream::new(1 + (i < pairs) as usize)).collect(), map, pairs, gain: 10f32.powf(le16(h, 16) as i16 as f32 / 5120.), skip, head: h.to_vec(), room: vec![], o: Ogg::default(), first: 0, pos: 0, drop: skip, buf: vec![], ahead: skip })
    }
    /// Without a head: what comes is one stream
    pub fn plain(ch: usize) -> Opus { let mut h = b"OpusHead\x01\x02\0\0\x80\xbb\0\0\0\0\0".to_vec(); h[9] = ch.clamp(1, 2) as u8; Opus::new(&h).unwrap() }
    pub fn open(s: &mut dyn Src, len: u64) -> Option<Opus> {
        let mut o = Ogg::new(len);
        let mut p = vec![];
        o.serial = super::vorbis::streams(s, len, b"OpusHead");
        o.serial?;
        o.packet(s, &mut p)?;
        let mut v = Opus::new(&p)?;
        o.packet(s, &mut p)?;
        if !p.starts_with(b"OpusTags") { return None; }
        v.first = o.at;
        v.i.frames = (o.last(s).max(0) as u64).saturating_sub(v.skip);
        v.o = o;
        Some(v)
    }
    pub fn reset(&mut self) { self.ahead = 0; for s in &mut self.l { let ch = s.ch; *s = Stream::new(ch); } }
    /// One packet, all of it, added to `out`
    pub fn block(&mut self, p: &[u8], out: &mut Vec<i16>) {
        let ch = self.i.ch as usize;
        let n = length(p);
        if n == 0 || n > 5760 { return; }
        let (many, mut p, mut sides) = (self.l.len(), Some(p), vec![]);
        for (i, s) in self.l.iter_mut().enumerate() {
            let mut o = std::mem::take(&mut self.room);
            o.clear();
            p = p.and_then(|p| s.packet(p, i + 1 < many, &mut o));
            o.resize(n * s.ch, 0.);
            if many == 1 && self.gain == 1. && ch == s.ch && self.map[0] == 0 && (ch == 1 || self.map[1] == 1) { out.extend(o.iter().map(|v| pcm(*v))); self.room = o; return; }
            sides.push(o);
        }
        for i in 0..n { for c in 0..ch {
            let m = self.map[c] as usize;
            let v = if m == 255 { 0. } else if m < 2 * self.pairs { sides[m / 2][i * 2 + (m & 1)] } else { sides[m - self.pairs][i] };
            out.push(pcm(v * self.gain));
        } }
    }
}
impl Decoder for Opus {
    fn info(&self) -> Info { self.i }
    fn place(&self) -> u64 { self.o.at }
    fn next(&mut self, s: &mut dyn Src, out: &mut Vec<i16>) -> bool {
        let ch = self.i.ch as usize;
        let mut p = std::mem::take(&mut self.buf);
        let last = self.o.packet(s, &mut p);
        let Some(last) = last else { self.buf = p; return false };
        let n0 = out.len();
        self.block(&p, out);
        self.buf = p;
        let mut n = ((out.len() - n0) / ch) as u64;
        self.pos += n;
        // the last page says where the sound really ends
        if last && self.o.flags & 4 != 0 && self.o.granule >= 0 { let g = self.o.granule as u64; if self.pos > g { let cut = (self.pos - g).min(n); out.truncate(out.len() - cut as usize * ch); n -= cut; self.pos = g; } }
        else if last && self.o.granule >= 0 { self.pos = self.o.granule as u64; }
        let k = self.drop.min(n);
        out.drain(n0..n0 + k as usize * ch);
        self.drop -= k;
        true
    }
    /// As Android has it: the head, then how much to leave out at the start and how much to decode before a place, in nanoseconds
    fn setup(&self, _: &mut dyn Src) -> Option<Vec<Vec<u8>>> { let ns = |v: u64| (v * 1_000_000_000 / 48000).to_le_bytes().to_vec(); Some(vec![self.head.clone(), ns(self.skip), ns(3840)]) }
    fn packet(&mut self, s: &mut dyn Src, out: &mut Vec<u8>) -> Option<u64> {
        let last = self.o.packet(s, out)?;
        let t = self.pos.saturating_sub(self.skip);
        self.pos += length(out) as u64;
        if last && self.o.granule >= 0 && self.o.flags & 4 == 0 { self.pos = self.o.granule as u64; }
        Some(t)
    }
    fn seek(&mut self, s: &mut dyn Src, frame: u64) -> u64 {
        let t = frame.min(self.i.frames);
        self.reset();
        // 80 ms before it, so that all has settled
        let want = t + self.skip;
        let from = match self.o.before(s, self.first, want.saturating_sub(3840) as i64) {
            Some((at, g)) if at > self.first || g == 0 => { self.o.go(at); let mut p = vec![]; while let Some(last) = self.o.packet(s, &mut p) { if last { break; } } g.max(0) as u64 }
            _ => { self.o.go(self.first); 0 }
        };
        self.pos = from;
        self.drop = want - from.min(want);
        t
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    /// TINYDROID_SOUNDS=<folder> with a.opus and a.raw, what the reference decoder makes of it with 16 bits: how close it is, in dB below what is heard
    #[test]
    fn close_to_the_reference() {
        let Ok(d) = std::env::var("TINYDROID_SOUNDS") else { return };
        let mut l: Vec<_> = std::fs::read_dir(d).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "opus")).collect();
        l.sort();
        let mut bad = 0;
        for f in l {
            let (b, want) = (std::fs::read(&f).unwrap(), std::fs::read(f.with_extension("raw")).unwrap());
            let want: Vec<i16> = want.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let mut s: &[u8] = &b;
            let mut d = Opus::open(&mut s, b.len() as u64).unwrap();
            let mut o = vec![];
            let t = std::time::Instant::now();
            while d.next(&mut s, &mut o) {}
            let t = t.elapsed();
            let (mut e, mut p, mut at) = (1f64, 1f64, None);
            for (i, (a, b)) in o.iter().zip(&want).enumerate() { let x = *a as f64 - *b as f64; if x.abs() > 40. && at.is_none() { at = Some(i / d.i.ch as usize); } e += x * x; p += (*b as f64).powi(2); }
            let db = 10. * (p / e).log10();
            println!("{:30} {} of {} samples, {db:.1} dB, first apart at {at:?}, {:.0} times as fast as it is heard", f.file_name().unwrap().to_string_lossy(), o.len(), want.len(), o.len() as f64 / d.i.ch as f64 / 48000. / t.as_secs_f64());
            bad += (db < 40.) as u32;
        }
        assert_eq!(bad, 0);
    }
    /// Whatever comes, it goes on, and what comes after it can be heard.
    #[test]
    fn broken_packets() {
        let mut r = 5u32;
        let mut any = move || { r ^= r << 13; r ^= r >> 17; r ^= r << 5; r };
        for ch in 1..3 {
            let mut d = Opus::plain(ch);
            for k in 0..3000 {
                let n = (any() % if k % 3 == 0 { 8 } else { 300 }) as usize;
                let mut p: Vec<u8> = (0..n).map(|_| any() as u8).collect();
                if let Some(b) = p.first_mut() { if k % 2 == 0 { *b &= !3; } }
                let mut o = vec![];
                d.block(&p, &mut o);
                assert_eq!(o.len(), if length(&p) <= 5760 { length(&p) * ch } else { 0 });
            }
        }
    }
}
