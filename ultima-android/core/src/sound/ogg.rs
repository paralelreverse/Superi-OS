//! Pages of an Ogg file and the packets in them. A page is read when it is needed.
use super::*;

#[derive(Default)]
pub struct Ogg {
    /// the next page, and where the file ends
    pub at: u64, pub end: u64,
    /// which of the streams in the file; anybody's until the first packet that is wanted
    pub serial: Option<u32>,
    lens: Vec<u8>, si: usize, body: Vec<u8>, bi: usize,
    pub granule: i64, pub flags: u8,
    /// a packet that began on an earlier page
    part: Vec<u8>, open: bool,
}
/// What a page says about itself: size, granule, flags, serial
struct Page { size: usize, granule: i64, flags: u8, serial: u32, head: usize }
fn page(b: &[u8]) -> Option<Page> {
    if b.len() < 27 || &b[..4] != b"OggS" || b[4] != 0 { return None; }
    let n = b[26] as usize;
    let l = b.get(27..27 + n)?;
    Some(Page { size: 27 + n + l.iter().map(|x| *x as usize).sum::<usize>(), granule: i64::from_le_bytes(b[6..14].try_into().unwrap()), flags: b[5], serial: le32(b, 14), head: 27 + n })
}
impl Ogg {
    pub fn new(end: u64) -> Ogg { Ogg { end, ..Default::default() } }
    /// Read the next page of our stream. False: there is none.
    fn turn(&mut self, s: &mut dyn Src) -> bool {
        let mut h = [0u8; 282];
        while self.at + 27 <= self.end {
            let k = s.read(self.at, &mut h);
            let Some(p) = page(&h[..k]) else { match self.look(s, self.at + 1, self.end) { Some((a, _)) => { self.at = a; self.open = false; continue; } None => return false } };
            let at = self.at;
            self.at += p.size as u64;
            if self.serial.map_or(p.flags & 2 == 0, |x| x != p.serial) { continue; }
            self.lens.clear();
            self.lens.extend_from_slice(&h[27..p.head]);
            self.body.resize(p.size - p.head, 0);
            let k = s.read(at + p.head as u64, &mut self.body);
            self.body.truncate(k);
            (self.si, self.bi, self.granule, self.flags) = (0, 0, p.granule, p.flags);
            if self.serial.is_none() { self.serial = Some(p.serial); }
            if p.flags & 1 == 0 { self.part.clear(); self.open = false; }
            else if !self.open { while self.si < self.lens.len() { let l = self.lens[self.si]; self.si += 1; self.bi += l as usize; if l < 255 { break; } } }
            return true;
        }
        false
    }
    /// The next packet into `out`; tells whether it is the last one that ends on its page.
    pub fn packet(&mut self, s: &mut dyn Src, out: &mut Vec<u8>) -> Option<bool> {
        out.clear();
        loop {
            if self.si >= self.lens.len() && !self.turn(s) { return None; }
            if self.si >= self.lens.len() { continue; }
            out.append(&mut self.part);
            let mut whole = false;
            while self.si < self.lens.len() {
                let l = self.lens[self.si] as usize;
                self.si += 1;
                out.extend_from_slice(self.body.get(self.bi..(self.bi + l).min(self.body.len())).unwrap_or(&[]));
                self.bi += l;
                if l < 255 { whole = true; break; }
            }
            self.open = !whole;
            if whole { return Some(!self.lens[self.si..].iter().any(|l| *l < 255)); }
            self.part.append(out);
        }
    }
    /// Go to a page
    pub fn go(&mut self, at: u64) { self.at = at; self.si = 0; self.lens.clear(); self.part.clear(); self.open = false; }
    /// The first page of our stream that begins in a part of the file, on which a packet ends: its place and granule
    pub fn look(&self, s: &mut dyn Src, from: u64, to: u64) -> Option<(u64, i64)> {
        let mut b = vec![0u8; 8192];
        let mut at = from;
        while at < to {
            let k = s.read(at, &mut b);
            if k < 27 { return None; }
            for i in 0..=k - 27 {
                if b[i] != b'O' || &b[i..i + 5] != b"OggS\0" { continue; }
                let g = i64::from_le_bytes(b[i + 6..i + 14].try_into().unwrap());
                if at + i as u64 >= to { return None; }
                if self.serial.map_or(true, |x| x == le32(&b, i + 14)) && g != -1 { return Some((at + i as u64, g)); }
            }
            at += k as u64 - 26;
        }
        None
    }
    /// The granule at which the file ends
    pub fn last(&self, s: &mut dyn Src) -> i64 {
        let mut size = 16384u64;
        loop {
            let mut from = self.end.saturating_sub(size);
            let mut g = -1;
            while let Some((a, x)) = self.look(s, from, self.end) { g = x; from = a + 27; }
            if g >= 0 || size >= self.end || size > 1 << 20 { return g; }
            size *= 4;
        }
    }
    /// The last page that ends before `granule`, between the first page with sound and the end
    pub fn before(&self, s: &mut dyn Src, first: u64, granule: i64) -> Option<(u64, i64)> {
        let (mut lo, mut hi, mut best) = (first, self.end, None);
        while hi > lo + 16384 { let mid = lo + (hi - lo) / 2; match self.look(s, mid, hi) { Some((a, g)) if g <= granule => { best = Some((a, g)); lo = a + 27; } _ => hi = mid } }
        while let Some((a, g)) = self.look(s, lo, self.end) { if g > granule { break; } best = Some((a, g)); lo = a + 27; }
        best
    }
}
