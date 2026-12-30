//! HEIC, the photos of newer phones: pictures of H.265 in boxes like those of MP4, a large one cut into tiles.
use super::image::{fits, Down};
use super::paint::Bmp;
use crate::video::{start_codes, Decoder};

fn be(d: &[u8], o: usize, n: usize) -> Option<u64> { Some(d.get(o..o.checked_add(n)?)?.iter().fold(0, |v, b| v << 8 | *b as u64)) }
/// The boxes that lie one after the other: what each is, and what is in it
struct Boxes<'a> { d: &'a [u8] }
impl<'a> Iterator for Boxes<'a> {
    type Item = (&'a [u8], &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        let k = self.d.get(4..8)?;
        let (n, h) = match be(self.d, 0, 4)? { 0 => (self.d.len(), 8), 1 => (be(self.d, 8, 8)? as usize, 16), n => (n as usize, 8) };
        if n < h { return None; }
        let b = self.d.get(h..n.min(self.d.len()))?;
        self.d = &self.d[n.min(self.d.len())..];
        Some((k, b))
    }
}
fn boxes(d: &[u8]) -> Boxes<'_> { Boxes { d } }
fn find<'a>(d: &'a [u8], k: &[u8]) -> Option<&'a [u8]> { boxes(d).find(|b| b.0 == k).map(|b| b.1) }

/// The picture that a file is about
struct Photo<'a> { d: &'a [u8], meta: &'a [u8], /* its parts in rows, one if it is whole */ tiles: Vec<u32>, cols: usize, w: usize, h: usize, /* left, top, width and height of the part that is meant */ clip: [usize; 4], /* quarters against the clock, then 0: up and down, 1: left and right change places */ turn: u8, flip: Option<u8> }
pub fn is(d: &[u8]) -> bool { d.len() >= 16 && &d[4..8] == b"ftyp" && d[8..(be(d, 0, 4).unwrap_or(0) as usize).clamp(12, d.len().min(256))].chunks_exact(4).any(|b| matches!(b, b"heic" | b"heix" | b"heim" | b"heis")) }
fn meta(d: &[u8]) -> Option<&[u8]> { find(d, b"meta")?.get(4..) }
/// What kind of thing is it?
fn kind(meta: &[u8], id: u32) -> Option<&[u8]> {
    let b = find(meta, b"iinf")?;
    boxes(b.get(if b.first()? == &0 { 6 } else { 8 }..)?).find_map(|(_, i)| { let wide = *i.first()? > 2; let n = if wide { 4 } else { 2 }; if be(i, 4, n)? as u32 == id { i.get(6 + n..10 + n) } else { None } })
}
/// What is said about it, in order
fn about(meta: &[u8], id: u32) -> Vec<(&[u8], &[u8])> {
    let f = || -> Option<Vec<(&[u8], &[u8])>> {
        let p = find(meta, b"iprp")?;
        let all: Vec<_> = boxes(find(p, b"ipco")?).collect();
        let mut v = vec![];
        for (_, a) in boxes(p).filter(|b| b.0 == b"ipma") {
            let (long, each) = (*a.first()? > 0, 1 + (*a.get(3)? & 1) as usize);
            let mut o = 8;
            for _ in 0..be(a, 4, 4)? {
                let n = if long { 4 } else { 2 };
                let (me, k) = (be(a, o, n)? as u32 == id, *a.get(o + n)? as usize);
                o += n + 1;
                for i in 0..k { let x = be(a, o + i * each, each)? as usize & if each == 2 { 0x7fff } else { 0x7f }; if me && x > 0 { if let Some(b) = all.get(x - 1) { v.push(*b); } } }
                o += k * each;
            }
        }
        Some(v)
    };
    f().unwrap_or_default()
}
/// Its bytes
fn bytes(d: &[u8], meta: &[u8], id: u32) -> Option<Vec<u8>> {
    let b = find(meta, b"iloc")?;
    let v = *b.first()?;
    let (so, sl, sb, si) = ((b.get(4)? >> 4) as usize, (b[4] & 15) as usize, (b.get(5)? >> 4) as usize, if v > 0 { (b[5] & 15) as usize } else { 0 });
    let ni = if v < 2 { 2 } else { 4 };
    let mut o = 6 + ni;
    for _ in 0..be(b, 6, ni)? {
        let me = be(b, o, ni)? as u32 == id;
        o += ni;
        let mut how = 0;
        if v > 0 { how = be(b, o, 2)? & 15; o += 2; }
        o += 2;
        let base = be(b, o, sb)?;
        o += sb;
        let n = be(b, o, 2)?;
        o += 2;
        let mut out = vec![];
        for _ in 0..n {
            o += si;
            let (at, len) = (base.checked_add(be(b, o, so)?)? as usize, be(b, o + so, sl)? as usize);
            o += so + sl;
            if !me { continue; }
            let from = match how { 0 => d, 1 => find(meta, b"idat")?, _ => return None };
            let e = if len == 0 { from.len() } else { at.checked_add(len)?.min(from.len()) };
            let part = from.get(at..e)?;
            // all pieces are parts of this file: a small one could say that each of 65,535 is all of it
            if out.len() + part.len() > d.len() { return None; }
            out.extend_from_slice(part);
        }
        if me { return Some(out); }
    }
    None
}
fn photo(d: &[u8]) -> Option<Photo<'_>> {
    if !is(d) { return None; }
    let meta = meta(d)?;
    let p = find(meta, b"pitm")?;
    let id = be(p, 4, if p.first()? == &0 { 2 } else { 4 })? as u32;
    let say = about(meta, id);
    let get = |k: &[u8]| say.iter().find(|b| b.0 == k).map(|b| b.1);
    let size = get(b"ispe").and_then(|s| Some((be(s, 4, 4)? as usize, be(s, 8, 4)? as usize)));
    let (tiles, cols, (w, h)) = match kind(meta, id)? {
        b"hvc1" => (vec![id], 1, size?),
        b"grid" => {
            let g = bytes(d, meta, id)?;
            let n = if g.get(1)? & 1 != 0 { 4 } else { 2 };
            let (rows, cols) = (*g.get(2)? as usize + 1, *g.get(3)? as usize + 1);
            let r = find(meta, b"iref")?;
            let k = if r.first()? == &0 { 2 } else { 4 };
            let l = boxes(r.get(4..)?).find(|b| b.0 == b"dimg" && be(b.1, 0, k) == Some(id as u64))?.1;
            let t: Vec<u32> = (0..be(l, k, 2)? as usize).map_while(|i| be(l, k + 2 + i * k, k).map(|v| v as u32)).collect();
            if t.len() < rows * cols { return None; }
            (t[..rows * cols].to_vec(), cols, (be(&g, 4, n)? as usize, be(&g, 4 + n, n)? as usize))
        }
        _ => return None,
    };
    if w == 0 || h == 0 || w > 65535 || h > 65535 { return None; }
    // the pictures of H.265 are whole blocks: a box says what of them counts, as fractions, from the middle
    let clip = || -> Option<[usize; 4]> {
        let c = get(b"clap")?;
        let q = |o: usize| Some(be(c, o, 4)? as u32 as i32 as f64 / be(c, o + 4, 4).filter(|v| *v > 0)? as f64);
        let (cw, ch, x, y) = (q(0)?, q(8)?, q(16)?, q(24)?);
        let (l, t) = ((w as f64 - cw) / 2. + x, (h as f64 - ch) / 2. + y);
        if cw < 1. || ch < 1. || l < -0.5 || t < -0.5 || l + cw > w as f64 + 0.5 || t + ch > h as f64 + 0.5 { return None; }
        let (l, t) = (l.round() as usize, t.round() as usize);
        Some([l, t, (cw.round() as usize).min(w - l), (ch.round() as usize).min(h - t)])
    }().filter(|c| c[2] > 0 && c[3] > 0).unwrap_or([0, 0, w, h]);
    Some(Photo { d, meta, tiles, cols, w, h, clip, turn: get(b"irot").and_then(|r| r.first()).map_or(0, |v| v & 3), flip: get(b"imir").and_then(|r| r.first()).map(|v| v & 1) })
}
/// Width and height as it is seen
pub fn info(d: &[u8]) -> Option<(i32, i32)> { let p = photo(d)?; let (w, h) = (p.clip[2] as i32, p.clip[3] as i32); Some(if p.turn & 1 != 0 { (h, w) } else { (w, h) }) }
/// The profile of its colours, if it has one of its own
pub fn profile(d: &[u8]) -> Option<&[u8]> {
    let m = meta(d)?;
    find(find(m, b"iprp")?, b"ipco").and_then(|c| boxes(c).filter(|b| b.0 == b"colr").find_map(|b| if matches!(b.1.get(..4)?, b"prof" | b"rICC") { b.1.get(4..) } else { None }))
}
impl Photo<'_> {
    fn tile(&self, id: u32) -> Option<Bmp> {
        let (n, mut v) = crate::h265::config(about(self.meta, id).iter().find(|b| b.0 == b"hvcC")?.1);
        v.extend(start_codes(&bytes(self.d, self.meta, id)?, n));
        let mut x = Decoder::hevc();
        x.push(&v, 0);
        x.drain();
        let f = x.frame()?;
        f.look();
        if x.bad() > 0 && !f.done.get() { return None; }
        Some(Bmp::video(f))
    }
}
/// So many pixels may a row of tiles have: the widest picture, with tiles as high as phones make them. They are all in memory at once.
const ROW: usize = 65536 * 512;
/// `s`: so many pixels in each direction become one
pub fn decode(d: &[u8], s: usize) -> Option<Bmp> {
    let p = photo(d)?;
    let [cl, ct, cw, ch] = p.clip;
    if !fits((cw / s).max(1) as i32, (ch / s).max(1) as i32) { return None; }
    // the frames live and end here, on whatever thread this is
    let _here = crate::video::Aside::new();
    let mut dn = Down::new(cw, ch, s);
    let mut left = p.h;
    let mut line = vec![0xff00_0000u32; p.w];
    for row in p.tiles.chunks(p.cols) {
        if left == 0 { break; }
        // those that lie beside the picture are not decoded: all of a row are in memory at once
        let (mut t, mut tw, mut th): (Vec<Option<Bmp>>, _, _) = (vec![], 0, 0);
        for id in row { if tw > 0 && t.len() * tw >= p.w { break; } let b = p.tile(*id); if let (0, Some(b)) = (tw, &b) { (tw, th) = (b.w as usize, b.h as usize); if p.cols > 1 && p.w.div_ceil(tw) * tw * th > ROW { return None; } } t.push(b); }
        if tw == 0 || th == 0 { return None; }
        let mut one = vec![0u32; tw];
        for y in 0..th.min(left) {
            for (k, t) in t.iter().enumerate() {
                let o = k * tw;
                if o >= p.w { break; }
                let n = tw.min(p.w - o);
                match t { Some(b) if b.w as usize == tw && y < b.h as usize => { b.line(y as i32, &mut one); line[o..o + n].copy_from_slice(&one[..n]); } _ => line[o..o + n].fill(0xff80_8080) }
            }
            if (ct..ct + ch).contains(&(p.h - left + y)) { dn.row(&line[cl..cl + cw]); }
        }
        left -= th.min(left);
    }
    let b = dn.done();
    b.opaque.set(true);
    // against the clock 90 degrees is what a photo needs that was held like 8
    let b = match p.turn { 1 => super::image::upright(b, 8), 2 => super::image::upright(b, 3), 3 => super::image::upright(b, 6), _ => b };
    Some(match p.flip { Some(0) => super::image::upright(b, 4), Some(_) => super::image::upright(b, 2), None => b })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bx(k: &[u8], b: &[u8]) -> Vec<u8> { let mut v = (b.len() as u32 + 8).to_be_bytes().to_vec(); v.extend(k); v.extend(b); v }
    /// A thing may lie in pieces, but all of them together are no longer than the file: a small one could say that each of 65,535 pieces is all of it.
    #[test]
    fn many_pieces() {
        let at = |pieces: u16, size: u8| { let mut b = vec![0, 0, 0, 0, size << 4 | size, 0, 0, 1, 0, 7, 0, 0]; b.extend(pieces.to_be_bytes()); b.extend((0..pieces).flat_map(|k| [[0, 0, 0, k as u8], [0, 0, 0, 2]].concat()[..size as usize * 2].to_vec())); bx(b"iloc", &b) };
        let d: Vec<u8> = (0..100_000u32).map(|v| v as u8).collect();
        assert_eq!(bytes(&d, &at(3, 4), 7), Some(vec![0, 1, 1, 2, 2, 3]));
        assert_eq!(bytes(&d, &at(1, 0), 7), Some(d.clone()));
        assert_eq!(bytes(&d, &at(60000, 0), 7).map(|v| v.len()), None);
    }
    /// All tiles of a row are there at once. In real photos they are 512 high; a file of a few KB can have some that take hundreds of MB.
    #[test]
    fn a_row_of_enormous_tiles() {
        // 15 times the same one, 4096 x 2048: 208 MB from 2 KB
        let d = include_bytes!("row.heic");
        assert_eq!(info(d), Some((61440, 2048)));
        assert!(decode(d, 64).is_none());
    }
}
