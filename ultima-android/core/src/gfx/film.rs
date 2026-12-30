//! Pictures that move: GIF and animated WebP. Only the frame that is shown and the one before it are in memory, never all of them.
use super::image::{fits, info};
use super::paint::*;
use std::io::Cursor;
use std::rc::Rc;

pub struct Film { pub w: i32, pub h: i32, /* how often it comes again after the first time, -1: always */ pub again: i32, /* how long all of it takes, in ms */ pub long: u32, pub count: u32, k: Kind, cur: Option<Rc<Bmp>>, spare: Option<Rc<Bmp>> }
enum Kind { Gif(Gif), Webp(Box<image_webp::WebPDecoder<Cursor<Rc<[u8]>>>>, Vec<u8>) }

/// Does it have more than one frame?
pub fn moves(d: &[u8]) -> bool {
    if d.starts_with(b"GIF") { return walk(d).is_some_and(|w| w.0 > 1); }
    // the header of a WebP says so (VP8X, bit 1)
    d.len() > 30 && &d[..4] == b"RIFF" && &d[8..16] == b"WEBPVP8X" && d[20] & 2 != 0 && image_webp::WebPDecoder::new(Cursor::new(d)).is_ok_and(|x| x.num_frames() > 1)
}
impl Film {
    pub fn new(d: Rc<[u8]>) -> Option<Film> {
        let i = info(&d)?;
        if !fits(i.w, i.h) { return None; }
        let film = |again, long, count, k| Film { w: i.w, h: i.h, again, long, count, k, cur: None, spare: None };
        Some(match i.mime {
            "image/gif" => { let (count, long, again) = walk(&d)?; let first = start(&d)?; film(again, long, count, Kind::Gif(Gif { at: first, px: vec![0; i.w as usize * i.h as usize], after: After::Keep, d })) }
            "image/webp" => {
                let x = image_webp::WebPDecoder::new(Cursor::new(d)).ok()?;
                if !x.is_animated() { return None; }
                let again = match x.loop_count() { image_webp::LoopCount::Forever => -1, image_webp::LoopCount::Times(n) => n.get() as i32 - 1 };
                let n = x.output_buffer_size()?;
                film(again, x.loop_duration() as u32, x.num_frames(), Kind::Webp(Box::new(x), vec![0; n]))
            }
            _ => return None,
        })
    }
    /// The next frame can be seen in `shown`: how long it stays there, in ms. None after the last one.
    pub fn next(&mut self) -> Option<u32> {
        let ms = match &mut self.k { Kind::Gif(g) => g.next(self.w as usize, self.h as usize)?, Kind::Webp(x, b) => x.read_frame(b).ok()? };
        // whoever has the last picture keeps it; the one before is free most of the time
        let b = self.spare.take().filter(|b| Rc::strong_count(b) == 1).unwrap_or_else(|| Rc::new(Bmp::new(self.w, self.h, Fmt::Rgba)));
        {
            let mut p = b.px.borrow_mut();
            match &self.k {
                Kind::Gif(g) => for (o, c) in p.chunks_exact_mut(4).zip(&g.px) { o.copy_from_slice(&c.to_le_bytes()); },
                Kind::Webp(x, v) => { let n = if x.has_alpha() { 4 } else { 3 }; b.opaque.set(n == 3); for (o, c) in p.chunks_exact_mut(4).zip(v.chunks_exact(n)) { o.copy_from_slice(&premul((if n == 4 { c[3] as u32 } else { 255 }) << 24 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).to_le_bytes()); } }
            }
        }
        b.dirty();
        self.spare = self.cur.replace(b);
        Some(if ms <= 10 { 100 } else { ms })
    }
    /// The frame that was read last; the first one if there was none yet
    pub fn shown(&mut self) -> Option<Rc<Bmp>> { if self.cur.is_none() { self.next(); } self.cur.clone() }
    pub fn rewind(&mut self) { match &mut self.k { Kind::Gif(g) => { g.at = start(&g.d).unwrap_or(usize::MAX); g.px.fill(0); g.after = After::Keep; } Kind::Webp(x, _) => x.reset_animation() } }
    pub fn bytes(&self) -> usize { (self.w as usize * self.h as usize * 4) * 3 + match &self.k { Kind::Gif(g) => g.d.len(), Kind::Webp(..) => 0 } }
}

/// What happens to a frame of a GIF before the next one comes
enum After { Keep, Clear([usize; 4]), Back(Vec<u32>) }
struct Gif { d: Rc<[u8]>, at: usize, px: Vec<u32>, after: After }
fn w16(d: &[u8], o: usize) -> Option<usize> { Some(*d.get(o)? as usize | (*d.get(o + 1)? as usize) << 8) }
fn colours(d: &[u8], o: usize, n: usize) -> Option<Vec<u32>> { Some(d.get(o..o + n * 3)?.chunks_exact(3).map(|c| c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16 | 0xff00_0000).collect()) }
/// Behind the blocks that begin here
fn skip(d: &[u8], mut o: usize) -> Option<usize> { loop { let n = *d.get(o)? as usize; o += n + 1; if n == 0 { return Some(o); } } }
/// Where the first block is: behind the colours for all frames
fn start(d: &[u8]) -> Option<usize> { let f = *d.get(10)?; Some(13 + if f & 0x80 != 0 { (2 << (f & 7)) * 3 } else { 0 }) }
/// Behind the first frame, if all of it is there
pub fn first(d: &[u8]) -> Option<usize> {
    let mut o = start(d)?;
    loop { match d.get(o)? { 0x21 => o = skip(d, o + 2)?, 0x2c => { let f = *d.get(o + 9)?; return skip(d, o + 11 + if f & 0x80 != 0 { (2 << (f & 7)) * 3 } else { 0 }).filter(|o| *o <= d.len()); } _ => return None } }
}
/// How many frames, how many ms, and how often again
fn walk(d: &[u8]) -> Option<(u32, u32, i32)> {
    let (mut o, mut n, mut ms, mut t, mut again) = (start(d)?, 0, 0u32, 0, 0);
    while let Some(b) = d.get(o) {
        let next = match b {
            0x21 => {
                if d.get(o + 1) == Some(&0xf9) { t = w16(d, o + 4).unwrap_or(0) as u32 * 10; }
                if d.get(o + 1) == Some(&0xff) && d.get(o + 3..o + 14).is_some_and(|x| x == b"NETSCAPE2.0" || x == b"ANIMEXTS1.0") && d.get(o + 15) == Some(&1) { again = match w16(d, o + 16).unwrap_or(0) { 0 => -1, k => k as i32 }; }
                skip(d, o + 2)
            }
            0x2c => { n += 1; ms = ms.saturating_add(if t <= 10 { 100 } else { t }); t = 0; d.get(o + 9).and_then(|f| skip(d, o + 11 + if f & 0x80 != 0 { (2 << (f & 7)) * 3 } else { 0 })) }
            _ => None,
        };
        match next { Some(x) => o = x, None => break }
    }
    if n == 0 { None } else { Some((n, ms, again)) }
}
impl Gif {
    fn next(&mut self, w: usize, h: usize) -> Option<u32> {
        let d = self.d.clone();
        let (mut o, mut hole, mut ms, mut how) = (self.at, usize::MAX, 0, 0);
        loop {
            match d.get(o)? {
                0x21 => { if d.get(o + 1) == Some(&0xf9) { let f = *d.get(o + 3)?; hole = if f & 1 != 0 { *d.get(o + 6)? as usize } else { usize::MAX }; how = f >> 2 & 7; ms = w16(&d, o + 4)? as u32 * 10; } o = skip(&d, o + 2)?; }
                0x2c => break,
                _ => return None,
            }
        }
        let (x0, y0, iw, ih, f) = (w16(&d, o + 1)?, w16(&d, o + 3)?, w16(&d, o + 5)?, w16(&d, o + 7)?, *d.get(o + 9)?);
        o += 10;
        let pal = if f & 0x80 != 0 { let n = 2 << (f & 7); let p = colours(&d, o, n)?; o += n * 3; p } else if d[10] & 0x80 != 0 { colours(&d, 13, 2 << (d[10] & 7))? } else { vec![] };
        match std::mem::replace(&mut self.after, After::Keep) {
            After::Keep => {}
            After::Clear([l, t, r, b]) => for y in t..b { self.px[y * w + l..y * w + r].fill(0); },
            After::Back(v) => self.px = v,
        }
        let (r, b) = ((x0 + iw).min(w), (y0 + ih).min(h));
        match how { 2 if x0 < r && y0 < b => self.after = After::Clear([x0, y0, r, b]), 3 => self.after = After::Back(self.px.clone()), _ => {} }
        if !super::image::fits(iw as i32, ih as i32) { return None; }
        let min = *d.get(o)? as u32;
        let (out, end) = lzw(&d, o + 1, min, iw * ih);
        self.at = end;
        // interlaced: every eighth line, those between, and so on
        let four = [(0, 8), (4, 8), (2, 4), (1, 2)];
        let line = |k: usize| -> usize { if f & 0x40 == 0 { return k; } let mut k = k; for (s, st) in four { let n = (ih + st - 1).saturating_sub(s) / st; if k < n { return s + k * st; } k -= n; } ih };
        for (k, r) in out.chunks(iw.max(1)).enumerate() {
            let y = y0 + line(k);
            if y >= h || x0 >= w { continue; }
            for (p, c) in self.px[y * w + x0..(y + 1) * w].iter_mut().zip(r) { let c = *c as usize; if c != hole { if let Some(v) = pal.get(c) { *p = *v; } } }
        }
        Some(ms)
    }
}
/// Unpack `n` numbers of colours; and where the blocks end
fn lzw(d: &[u8], mut o: usize, min: u32, n: usize) -> (Vec<u8>, usize) {
    let mut out: Vec<u8> = Vec::with_capacity(n.min(1 << 24));
    let (mut left, mut end) = (0usize, false);
    if (1..=11).contains(&min) {
        let clear = 1usize << min;
        // for each code: the one it goes on from, its last colour, how long it is
        let mut tab: Vec<(u16, u8, u16)> = Vec::with_capacity(4096);
        tab.extend((0..clear + 2).map(|i| (0, i as u8, 1)));
        let (mut size, mut bits, mut have, mut last) = (min + 1, 0u32, 0, usize::MAX);
        'all: while out.len() < n {
            while have < size {
                while left == 0 { match d.get(o) { Some(0) | None => { end = true; o += 1; break 'all; } Some(k) => { left = *k as usize; o += 1; } } }
                let Some(b) = d.get(o) else { end = true; break 'all };
                bits |= (*b as u32) << have; have += 8; o += 1; left -= 1;
            }
            let c = (bits & ((1 << size) - 1)) as usize;
            bits >>= size; have -= size;
            if c == clear { tab.truncate(clear + 2); size = min + 1; last = usize::MAX; continue; }
            if c == clear + 1 { break; }
            // a code that is just being made: the last one and its first colour again
            let new = c >= tab.len();
            if new && (last == usize::MAX || c > tab.len()) { break; }
            let from = if new { last } else { c };
            let (s, k) = (out.len(), tab[from].2 as usize);
            out.resize(s + k, 0);
            let mut at = from;
            for i in (0..k).rev() { out[s + i] = tab[at].1; at = tab[at].0 as usize; }
            let first = out[s];
            if new { out.push(first); }
            if last != usize::MAX && tab.len() < 4096 { let l = tab[last].2 + 1; tab.push((last as u16, first, l)); if tab.len() == 1 << size && size < 12 { size += 1; } }
            last = c;
        }
    }
    out.truncate(n);
    if !end { o = skip(d, o + left).unwrap_or(d.len()); }
    (out, o)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Frames as they are written most simply: every code is a colour, and before the codes would get longer the table is cleared.
    fn pack(px: &[u8]) -> Vec<u8> {
        let (mut bits, mut have, mut b) = (0u32, 0, vec![]);
        let mut put = |c: u32, b: &mut Vec<u8>| { bits |= c << have; have += 9; while have >= 8 { b.push(bits as u8); bits >>= 8; have -= 8; } };
        for r in px.chunks(200) { put(256, &mut b); for c in r { put(*c as u32, &mut b); } }
        put(257, &mut b); put(0, &mut b);
        let mut o = vec![8];
        for r in b.chunks(255) { o.push(r.len() as u8); o.extend(r); }
        o.push(0);
        o
    }
    fn frame(at: [u16; 4], how: u8, hole: Option<u8>, time: u16, px: &[u8]) -> Vec<u8> {
        let mut o = vec![0x21, 0xf9, 4, how << 2 | hole.is_some() as u8, time as u8, (time >> 8) as u8, hole.unwrap_or(0), 0, 0x2c];
        for v in at { o.extend(v.to_le_bytes()); }
        o.push(0);
        o.extend(pack(px));
        o
    }
    fn gif(loops: Option<u16>, f: &[Vec<u8>]) -> Rc<[u8]> {
        let mut o = b"GIF89a\x04\0\x04\0\xf7\0\0".to_vec();
        for k in 0..256u32 { o.extend([k as u8, 255 - k as u8, 7]); }
        if let Some(n) = loops { o.extend(b"\x21\xff\x0bNETSCAPE2.0\x03\x01"); o.extend(n.to_le_bytes()); o.push(0); }
        for x in f { o.extend(x); }
        o.push(0x3b);
        o.into()
    }
    fn look(f: &mut Film) -> Vec<u32> { let b = f.shown().unwrap(); let d = b.px.borrow(); (0..16).map(|k| { let p = b.get(&d, k % 4, k / 4); if p == 0 { 999 } else { p & 255 } }).collect() }
    #[test]
    fn a_gif_with_every_kind_of_leaving() {
        // all of it; a part that goes back to what was before; a part that leaves a hole; a part with a hole in itself
        let d = gif(Some(0), &[frame([0, 0, 4, 4], 1, None, 5, &[1; 16]), frame([1, 1, 2, 2], 3, None, 0, &[2; 4]), frame([0, 0, 2, 2], 2, None, 30, &[3; 4]), frame([2, 2, 2, 2], 0, Some(9), 7, &[4, 9, 9, 4])]);
        assert!(moves(&d));
        let mut f = Film::new(d.clone()).unwrap();
        assert_eq!((f.w, f.h, f.count, f.again, f.long), (4, 4, 4, -1, 50 + 100 + 300 + 70));
        for _ in 0..2 {
            assert_eq!(f.next(), Some(50)); assert_eq!(look(&mut f), [1; 16]);
            assert_eq!(f.next(), Some(100)); assert_eq!(look(&mut f), [1, 1, 1, 1, 1, 2, 2, 1, 1, 2, 2, 1, 1, 1, 1, 1]);
            assert_eq!(f.next(), Some(300)); assert_eq!(look(&mut f), [3, 3, 1, 1, 3, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
            let kept = f.shown().unwrap();
            assert_eq!(f.next(), Some(70)); assert_eq!(look(&mut f), [999, 999, 1, 1, 999, 999, 1, 1, 1, 1, 4, 1, 1, 1, 1, 4]);
            assert_eq!(kept.px.borrow()[0], 3, "who holds a frame keeps it");
            assert_eq!(f.next(), None);
            f.rewind();
        }
        assert!(!moves(&gif(None, &[frame([0, 0, 4, 4], 0, None, 0, &[1; 16])])));
        assert_eq!(walk(&gif(Some(3), &[frame([0, 0, 1, 1], 0, None, 0, &[1])])), Some((1, 100, 3)));
        // however much is missing at its end, and whatever is wrong in it: no more frames, but nothing worse
        for n in 0..d.len() { if let Some(mut f) = Film::new(d[..n].into()) { while f.next().is_some() {} } moves(&d[..n]); }
        let mut r = 0x1234_5678_9abc_def1u64;
        for _ in 0..3000 { let mut b = d.to_vec(); for _ in 0..3 { r ^= r << 13; r ^= r >> 7; r ^= r << 17; let k = 13 + r as usize % (b.len() - 13); b[k] = (r >> 32) as u8; } if let Some(mut f) = Film::new(b.into()) { for _ in 0..9 { f.next(); } } }
    }
    #[test]
    fn lines_out_of_order() {
        let mut x = frame([0, 0, 4, 4], 0, None, 0, &[0, 0, 0, 0, 2, 2, 2, 2, 1, 1, 1, 1, 3, 3, 3, 3]);
        x[17] = 0x40;
        let mut f = Film::new(gif(None, &[x])).unwrap();
        f.next();
        assert_eq!(look(&mut f), [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3]);
    }
}
