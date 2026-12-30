//! BMP and ICO: pictures of Windows, which a phone shows like any other. Decoded line by line, so a smaller one never is there at full size.
use super::image::{fits, Down};
use super::paint::{premul, Bmp};

fn u16l(d: &[u8], o: usize) -> Option<u32> { Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as u32) }
fn u32l(d: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) }

/// What the header says. `mask`: a line of bits after the picture tells what can be seen through (ICO)
struct Head { w: usize, h: usize, down: bool, bits: usize, pack: u32, pal: Vec<u32>, at: usize, masks: [u32; 4], mask: bool }
fn head(d: &[u8], o: usize, at: Option<usize>, icon: bool) -> Option<Head> {
    let n = u32l(d, o)? as usize;
    let old = n == 12;
    if !old && !(16..=256).contains(&n) { return None; }
    let (w, h) = if old { (u16l(d, o + 4)? as i32, u16l(d, o + 6)? as i32) } else { (u32l(d, o + 4)? as i32, u32l(d, o + 8)? as i32) };
    let (bits, pack) = if old { (u16l(d, o + 10)?, 0) } else { (u16l(d, o + 14)?, if n >= 20 { u32l(d, o + 16)? } else { 0 }) };
    let h = if icon { h / 2 } else { h };
    if w <= 0 || h == 0 || w > 65535 || h.unsigned_abs() > 65535 || !matches!((pack, bits), (0, 1 | 2 | 4 | 8 | 16 | 24 | 32) | (1, 8) | (2, 4) | (3 | 6, 16 | 32)) { return None; }
    let mut masks = match bits { 16 => [0x7c00, 0x3e0, 0x1f, 0], _ => [0xff_0000, 0xff00, 0xff, if icon { 0xff00_0000 } else { 0 }] };
    let mut end = o + n;
    if matches!(pack, 3 | 6) {
        // in the header, or behind the short one
        for (k, m) in masks.iter_mut().enumerate() { *m = if k < 3 || n >= 56 || pack == 6 { u32l(d, o + 40 + k * 4)? } else { 0 }; }
        if n == 40 { end += if pack == 6 { 16 } else { 12 }; }
    }
    let each = if old { 3 } else { 4 };
    let used = if n >= 36 { u32l(d, o + 32)? as usize } else { 0 };
    let mut count = if bits <= 8 { if used == 0 || used > 1 << bits { 1 << bits } else { used } } else { 0 };
    // the pixels may begin before the colours are over
    if let Some(at) = at { count = count.min(at.saturating_sub(end) / each); }
    let mut pal = vec![0xff00_0000u32; if bits <= 8 { 1 << bits } else { 0 }];
    for (k, p) in pal.iter_mut().take(count).enumerate() { let c = d.get(end + k * each..end + k * each + 3)?; *p = c[2] as u32 | (c[1] as u32) << 8 | (c[0] as u32) << 16 | 0xff00_0000; }
    let at = at.unwrap_or(end + count * each);
    Some(Head { w: w as usize, h: h.unsigned_abs() as usize, down: h < 0, bits: bits as usize, pack, pal, at, masks, mask: icon })
}
fn file(d: &[u8]) -> Option<Head> { if !d.starts_with(b"BM") { return None; } head(d, 14, Some(u32l(d, 10)? as usize), false) }
/// A value of up to 32 bits in a mask -> 0..255
fn field(v: u32, m: u32) -> u32 { if m == 0 { return 0; } let (s, n) = (m.trailing_zeros(), m.count_ones()); let v = (v & m) >> s; if n >= 8 { v >> (n - 8) } else { v * 255 / ((1 << n) - 1) } }

impl Head {
    fn line(&self) -> usize { (self.w * self.bits).div_ceil(32) * 4 }
    /// Pictures of 4 and 8 bits, packed: a byte for each pixel, 256 for none
    fn unpack(&self, d: &[u8]) -> Vec<u16> {
        let mut o = vec![256u16; self.w * self.h];
        let (mut x, mut y) = (0, 0);
        let mut it = d.get(self.at..).unwrap_or(&[]).iter().copied();
        let mut put = |x: &mut usize, y: usize, v: u8| { if *x < self.w && y < self.h { o[y * self.w + *x] = v as u16; } *x += 1; };
        while let (Some(n), Some(v)) = (it.next(), it.next()) {
            let of = |k: usize, v: u8| if self.bits == 8 { v } else if k % 2 == 0 { v >> 4 } else { v & 15 };
            match (n, v) {
                (0, 0) => { x = 0; y += 1; }
                (0, 1) => break,
                (0, 2) => { let (Some(a), Some(b)) = (it.next(), it.next()) else { break }; x += a as usize; y += b as usize; }
                (0, n) => {
                    let n = n as usize;
                    let bytes = if self.bits == 8 { n } else { n.div_ceil(2) };
                    let mut c = 0;
                    for k in 0..n { if self.bits == 8 || k % 2 == 0 { let Some(b) = it.next() else { break }; c = b; } put(&mut x, y, of(k, c)); }
                    if bytes % 2 == 1 { it.next(); }
                }
                (n, v) => for k in 0..n as usize { put(&mut x, y, of(k, v)); },
            }
            if y >= self.h { break; }
        }
        o
    }
    fn alpha(&self) -> bool { self.mask || self.masks[3] != 0 && self.bits > 8 }
    fn paint(&self, d: &[u8], s: usize) -> Option<Bmp> {
        if !fits((self.w / s).max(1) as i32, (self.h / s).max(1) as i32) || d.len() <= self.at { return None; }
        let (n, bits) = (self.line(), self.bits);
        let px = if matches!(self.pack, 1 | 2) { if !fits(self.w as i32, self.h as i32) { return None; } self.unpack(d) } else { vec![] };
        let row = |y: usize| -> &[u8] { let o = self.at + y * n; let e = (o + n).min(d.len()); d.get(o..e).unwrap_or(&[]) };
        // many programs write a fourth channel that is empty: then there is none
        let m = self.masks;
        let deep = bits == 32 && m[3] != 0 && (0..self.h).any(|y| row(y).chunks_exact(4).any(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]) & m[3] != 0)) || bits == 16 && m[3] != 0;
        let cut = if self.mask && !deep { Some((self.at + n * self.h, self.w.div_ceil(32) * 4)) } else { None };
        let mut dn = Down::new(self.w, self.h, s);
        let mut o = vec![0u32; self.w];
        for k in 0..self.h {
            let y = if self.down { k } else { self.h - 1 - k };
            let r = row(y);
            if !px.is_empty() { for (o, v) in o.iter_mut().zip(&px[y * self.w..]) { *o = self.pal.get(*v as usize).copied().unwrap_or(0); } } else {
                o.fill(0);
                match bits {
                    1 | 2 | 4 | 8 => for (x, o) in o.iter_mut().enumerate() { let b = x * bits; if let Some(v) = r.get(b / 8) { *o = self.pal[(*v as usize >> (8 - bits - b % 8)) & ((1 << bits) - 1)]; } },
                    24 => for (o, p) in o.iter_mut().zip(r.chunks_exact(3)) { *o = p[2] as u32 | (p[1] as u32) << 8 | (p[0] as u32) << 16 | 0xff00_0000; },
                    _ => for (o, p) in o.iter_mut().zip(r.chunks_exact(bits / 8)) {
                        let v = if bits == 16 { u16::from_le_bytes([p[0], p[1]]) as u32 } else { u32::from_le_bytes([p[0], p[1], p[2], p[3]]) };
                        let a = if deep { field(v, m[3]) } else { 255 };
                        // (premul takes blue at the bottom)
                        *o = premul(a << 24 | field(v, m[0]) << 16 | field(v, m[1]) << 8 | field(v, m[2]));
                    },
                }
            }
            if let Some((at, n)) = cut { if let Some(r) = d.get(at + y * n..) { for (x, o) in o.iter_mut().enumerate() { if r.get(x / 8).is_some_and(|b| b >> (7 - x % 8) & 1 != 0) { *o = 0; } } } }
            dn.row(&o);
        }
        let b = dn.done();
        b.opaque.set(!self.alpha() || !deep && cut.is_none());
        Some(b)
    }
}

/// The largest picture in an ICO: where it is, and how long
fn best(d: &[u8]) -> Option<&[u8]> {
    let n = u16l(d, 4)? as usize;
    let e = |k: usize| -> Option<(u32, u32, &[u8])> {
        let o = 6 + k * 16;
        let of = |v: u8| if v == 0 { 256 } else { v as u32 };
        let (len, at) = (u32l(d, o + 8)? as usize, u32l(d, o + 12)? as usize);
        Some((of(*d.get(o)?) * of(*d.get(o + 1)?), u16l(d, o + 6)?, d.get(at..at.checked_add(len)?.min(d.len()))?))
    };
    (0..n.min(256)).filter_map(e).filter(|e| size_in(e.2).is_some()).max_by_key(|e| (e.0, e.1)).map(|e| e.2)
}
fn size_in(p: &[u8]) -> Option<(i32, i32)> { if p.starts_with(b"\x89PNG") { return super::image::info(p).map(|i| (i.w, i.h)); } head(p, 0, None, true).map(|h| (h.w as i32, h.h as i32)) }
fn is_ico(d: &[u8]) -> bool { d.starts_with(&[0, 0, 1, 0]) || d.starts_with(&[0, 0, 2, 0]) }
/// Width, height, kind, and whether it can be seen through
pub fn info(d: &[u8]) -> Option<(i32, i32, &'static str, bool)> {
    if let Some(h) = file(d) { return Some((h.w as i32, h.h as i32, "image/bmp", h.alpha())); }
    if is_ico(d) { let (w, h) = size_in(best(d)?)?; return Some((w, h, "image/x-ico", true)); }
    None
}
/// Are all the lines there?
pub fn whole(d: &[u8]) -> bool { file(d).is_some_and(|h| if h.pack == 1 || h.pack == 2 { d.ends_with(&[0, 1]) || d.len() >= 6 && u32l(d, 2).is_some_and(|n| d.len() >= n as usize) } else { d.len() >= h.at + h.line() * h.h }) }
pub fn maybe(d: &[u8]) -> bool { d.starts_with(b"BM") || is_ico(d) }
pub fn decode(d: &[u8], s: usize) -> Option<Bmp> {
    if let Some(h) = file(d) { return h.paint(d, s); }
    let p = best(d)?;
    if p.starts_with(b"\x89PNG") { return super::image::decode(p, s as i32); }
    head(p, 0, None, true)?.paint(p, s)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn px(b: &Bmp) -> Vec<u32> { let d = b.px.borrow(); (0..b.h).flat_map(|y| (0..b.w).map(move |x| (x, y))).map(|(x, y)| b.get(&d, x, y)).collect() }
    fn dib(w: i32, h: i32, bits: u16, pack: u32, more: &[u8], px: &[u8]) -> Vec<u8> {
        let mut v = vec![];
        for x in [40, w as u32, h as u32, 1 | (bits as u32) << 16, pack, 0, 0, 0, 0, 0] { v.extend(x.to_le_bytes()); }
        v.extend(more);
        let mut f = b"BM".to_vec();
        for x in [0, 0, 14 + v.len() as u32] { f.extend(x.to_le_bytes()); }
        f.extend(v);
        f.extend(px);
        f
    }
    const R: u32 = 0xff00_00ff; const G: u32 = 0xff00_ff00; const B: u32 = 0xffff_0000;
    #[test]
    fn bmps_of_every_kind() {
        // 24 bits from below, and from above
        let l = [[0u8, 0, 255, 0, 255, 0, 0, 0], [255, 0, 0, 0, 0, 255, 0, 0]].concat();
        assert_eq!(px(&decode(&dib(2, 2, 24, 0, &[], &l), 1).unwrap()), [B, R, R, G]);
        assert_eq!(px(&decode(&dib(2, -2, 24, 0, &[], &l), 1).unwrap()), [R, G, B, R]);
        let mut pal = vec![0u8; 256 * 4];
        pal[4..8].copy_from_slice(&[0, 0, 255, 0]); pal[8..12].copy_from_slice(&[0, 255, 0, 0]);
        // packed: two of 1, then 2 as it is (one byte and a filler), the end of the line; the next one is left out after a pixel
        let b = decode(&dib(4, 2, 8, 1, &pal, &[2, 1, 0, 3, 2, 1, 2, 0, 0, 0, 1, 2, 0, 1]), 1).unwrap();
        assert_eq!(px(&b), [G, 0, 0, 0, R, R, G, R]);
        // 5, 6 and 5 bits
        let m = [0xf800u32, 0x7e0, 0x1f].map(|m| m.to_le_bytes()).concat();
        assert_eq!(px(&decode(&dib(2, 1, 16, 3, &m, &[0, 0xf8, 0x1f, 0]), 1).unwrap()), [R, B]);
        // the fourth byte of 32 bits means nothing
        let b = decode(&dib(1, 1, 32, 0, &[], &[0, 0, 255, 0]), 1).unwrap();
        assert!(px(&b) == [R] && b.opaque.get());
        // broken ones: no panic
        let f = dib(4, 2, 8, 1, &pal, &[2, 1, 0, 3, 2, 1, 2, 0, 0, 0, 1, 2, 0, 1]);
        for n in 0..f.len() { let _ = (info(&f[..n]), decode(&f[..n], 2)); }
        for k in 0..64 { for v in [0, 0x7f, 0xff] { let mut g = f.clone(); g[k] = v; let _ = super::super::image::decode(&g, 1); } }
    }
    #[test]
    fn icons() {
        // 2 x 2 with one bit for each, and a mask that hides the first pixel of the upper line
        let mut p = vec![];
        for x in [40u32, 2, 4, 1 | 1 << 16, 0, 0, 0, 0, 0, 0] { p.extend(x.to_le_bytes()); }
        p.extend([0, 0, 255, 0, 0, 255, 0, 0]);
        p.extend([0x40, 0, 0, 0, 0x80, 0, 0, 0]);
        p.extend([0, 0, 0, 0, 0x80, 0, 0, 0]);
        let mut f = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 1, 0];
        f.extend((p.len() as u32).to_le_bytes()); f.extend(22u32.to_le_bytes()); f.extend(&p);
        assert_eq!(info(&f), Some((2, 2, "image/x-ico", true)));
        assert_eq!(px(&decode(&f, 1).unwrap()), [0, R, R, G]);
        for n in 0..f.len() { let _ = (info(&f[..n]), decode(&f[..n], 1)); }
    }
}
