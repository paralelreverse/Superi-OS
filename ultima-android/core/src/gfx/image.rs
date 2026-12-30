// Parts follow libpng (PNG Reference Library License), see NOTICE
//! Image decoding. PNG is decoded row by row, so a downsampled image never
//! exists at full size in memory. JPEG and WebP without loss use pure-Rust crates.
use super::paint::*;

#[derive(Default)]
pub struct Info { pub w: i32, pub h: i32, pub mime: &'static str, pub npatch: Option<Vec<u8>>, /* of a stretched picture: how much lies outside of what one sees, and its shadow (npLb, npOl) */ pub edges: Option<Vec<u8>>, pub alpha: bool, /* one channel */ pub gray: bool, /* 16 bits for each */ pub deep: bool }

fn be(d: &[u8], o: usize) -> u32 { u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]) }

pub fn info(d: &[u8]) -> Option<Info> {
    crate::mem::all(d);
    if d.len() > 33 && &d[..8] == b"\x89PNG\r\n\x1a\n" {
        let mut o = 8;
        let (mut np, mut edges) = (None, None);
        let mut alpha = d[25] & 4 != 0;
        while o + 12 <= d.len() {
            let n = be(d, o) as usize;
            if o + 12 + n > d.len() { break; }
            match &d[o + 4..o + 8] { b"npTc" => np = Some(d[o + 8..o + 8 + n].to_vec()).filter(|n| crate::fw::graphics::np_ok(n)), b"npLb" if n == 16 => { edges.get_or_insert_with(|| vec![0u8; 40])[..16].copy_from_slice(&d[o + 8..o + 24]); } b"npOl" if n == 24 => { edges.get_or_insert_with(|| vec![0u8; 40])[16..].copy_from_slice(&d[o + 8..o + 32]); } b"tRNS" => alpha = true, b"IDAT" => break, _ => {} }
            o += 12 + n;
        }
        return Some(Info { w: be(d, 16) as i32, h: be(d, 20) as i32, mime: "image/png", npatch: np, edges, alpha, gray: d[25] == 0 && !alpha, deep: d[24] == 16 && (d[25] != 0 || alpha) });
    }
    if d.len() > 4 && d[0] == 0xff && d[1] == 0xd8 {
        let mut o = 2;
        while o + 9 < d.len() {
            if d[o] != 0xff { o += 1; continue; }
            let m = d[o + 1];
            if m == 0xff { o += 1; continue; }
            if matches!(m, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) { return Some(Info { w: (d[o + 7] as i32) << 8 | d[o + 8] as i32, h: (d[o + 5] as i32) << 8 | d[o + 6] as i32, mime: "image/jpeg", gray: d[o + 9] == 1, ..Default::default() }); }
            if matches!(m, 0xd0..=0xd9 | 1) { o += 2; continue; }
            o += 2 + ((d[o + 2] as usize) << 8 | d[o + 3] as usize);
        }
        return None;
    }
    if d.len() > 30 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP" {
        let x = image_webp::WebPDecoder::new(std::io::Cursor::new(d)).ok()?;
        let (w, h) = x.dimensions();
        return Some(Info { w: w as i32, h: h as i32, mime: "image/webp", alpha: x.has_alpha(), ..Default::default() });
    }
    if d.len() > 13 && &d[..3] == b"GIF" { return Some(Info { w: d[6] as i32 | (d[7] as i32) << 8, h: d[8] as i32 | (d[9] as i32) << 8, mime: "image/gif", alpha: true, ..Default::default() }); }
    if let Some((w, h)) = super::heif::info(d) { return Some(Info { w, h, mime: "image/heif", ..Default::default() }); }
    super::dib::info(d).map(|(w, h, mime, alpha)| Info { w, h, mime, alpha, ..Default::default() })
}
/// R, G, B, A with straight alpha -> pixels
#[cfg(target_arch = "x86_64")]
fn whole_line(s: &[u8], o: &mut [u32]) {
    use std::arch::x86_64::*;
    let n = o.len() / 4 * 4;
    assert!(s.len() >= o.len() * 4);
    unsafe {
        let (z, solid, half) = (_mm_setzero_si128(), _mm_set1_epi32(0xff00_0000u32 as i32), _mm_set1_epi16(128));
        // (x * a + 128) * 257 / 65536 for each, and alpha is 255 times itself
        let times = |v: __m128i, a: __m128i| { let a = _mm_shufflehi_epi16(_mm_shufflelo_epi16(a, 0xff), 0xff); let t = _mm_add_epi16(_mm_mullo_epi16(v, a), half); _mm_srli_epi16(_mm_add_epi16(t, _mm_srli_epi16(t, 8)), 8) };
        for k in (0..n).step_by(4) {
            let p = _mm_loadu_si128(s.as_ptr().add(k * 4) as *const _);
            let q = _mm_or_si128(p, solid);
            let v = if _mm_movemask_epi8(_mm_cmpeq_epi32(p, q)) == 0xffff { p } else { _mm_packus_epi16(times(_mm_unpacklo_epi8(q, z), _mm_unpacklo_epi8(p, z)), times(_mm_unpackhi_epi8(q, z), _mm_unpackhi_epi8(p, z))) };
            _mm_storeu_si128(o.as_mut_ptr().add(k) as *mut _, v);
        }
    }
    plain_line(&s[n * 4..], &mut o[n..]);
}
#[cfg(not(target_arch = "x86_64"))]
use plain_line as whole_line;
fn plain_line(s: &[u8], o: &mut [u32]) { for (o, p) in o.iter_mut().zip(s.chunks_exact(4)) { *o = scale(u32::from_le_bytes([p[0], p[1], p[2], 255]), p[3] as u32); } }
fn solid_line(s: &[u8], o: &mut [u32]) { for (o, p) in o.iter_mut().zip(s.chunks_exact(3)) { *o = u32::from_le_bytes([p[0], p[1], p[2], 255]); } }
/// Pixels -> 565
pub fn thin(s: &[u8]) -> Vec<u8> {
    let mut v = vec![0u8; s.len() / 4 * 2];
    #[allow(unused_mut)]
    let mut n = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        n = s.len() / 32 * 8;
        let (r, g, b) = (_mm_set1_epi32(0xf8), _mm_set1_epi32(0xfc00), _mm_set1_epi32(0xf8_0000));
        // the pack knows only numbers with a sign
        let four = |p: *const u8| { let p = _mm_loadu_si128(p as *const _); let v = _mm_or_si128(_mm_or_si128(_mm_slli_epi32(_mm_and_si128(p, r), 8), _mm_srli_epi32(_mm_and_si128(p, g), 5)), _mm_srli_epi32(_mm_and_si128(p, b), 19)); _mm_srai_epi32(_mm_slli_epi32(v, 16), 16) };
        for k in (0..n).step_by(8) { let p = s.as_ptr().add(k * 4); _mm_storeu_si128(v.as_mut_ptr().add(k * 2) as *mut _, _mm_packs_epi32(four(p), four(p.add(16)))); }
    }
    for (o, p) in v[n * 2..].chunks_exact_mut(2).zip(s[n * 4..].chunks_exact(4)) { o.copy_from_slice(&(to565(u32::from_le_bytes([p[0], p[1], p[2], p[3]])) as u16).to_le_bytes()); }
    v
}
/// Undo the filter of a line of a PNG: what is told is only how it differs from the bytes to the left, above, or both
fn unfilter(f: u8, bpp: usize, cur: &mut [u8], prev: &[u8]) {
    match (f, bpp) {
        (2, _) => for (c, p) in cur.iter_mut().zip(prev) { *c = c.wrapping_add(*p); },
        (1, 3) => near::<3>(cur, prev, |a, _, _| a), (1, 4) => near::<4>(cur, prev, |a, _, _| a),
        (3, 3) => near::<3>(cur, prev, mean), (3, 4) => near::<4>(cur, prev, mean),
        #[cfg(target_arch = "x86_64")]
        (4, 3) => paeth::<3>(cur, prev),
        #[cfg(target_arch = "x86_64")]
        (4, 4) => paeth::<4>(cur, prev),
        (1 | 3 | 4, _) => for k in 0..cur.len() {
            let (a, c) = if k >= bpp { (cur[k - bpp], prev[k - bpp]) } else { (0, 0) };
            cur[k] = cur[k].wrapping_add(match f { 1 => a, 3 => mean(a, prev[k], c), _ => guess(a, prev[k], c) });
        },
        _ => {}
    }
}
fn mean(a: u8, b: u8, _: u8) -> u8 { ((a as u32 + b as u32) / 2) as u8 }
fn guess(a: u8, b: u8, c: u8) -> u8 { let p = a as i32 + b as i32 - c as i32; let (pa, pb, pc) = ((p - a as i32).abs(), (p - b as i32).abs(), (p - c as i32).abs()); if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c } }
#[inline(always)]
fn near<const N: usize>(cur: &mut [u8], prev: &[u8], f: impl Fn(u8, u8, u8) -> u8) {
    let (mut a, mut c) = ([0u8; N], [0u8; N]);
    for (x, b) in cur.chunks_exact_mut(N).zip(prev.chunks_exact(N)) { for k in 0..N { a[k] = x[k].wrapping_add(f(a[k], b[k], c[k])); c[k] = b[k]; } x.copy_from_slice(&a); }
}
/// All bytes of a pixel together
#[cfg(target_arch = "x86_64")]
fn paeth<const N: usize>(cur: &mut [u8], prev: &[u8]) {
    use std::arch::x86_64::*;
    unsafe {
        let z = _mm_setzero_si128();
        let get = |s: &[u8]| { let mut v = [0u8; 4]; v[..N].copy_from_slice(s); _mm_cvtsi32_si128(i32::from_le_bytes(v)) };
        let abs = |v: __m128i| _mm_max_epi16(v, _mm_sub_epi16(z, v));
        let pick = |m: __m128i, x: __m128i, y: __m128i| _mm_or_si128(_mm_and_si128(m, x), _mm_andnot_si128(m, y));
        let (mut a, mut c) = (z, z);
        for (x, b) in cur.chunks_exact_mut(N).zip(prev.chunks_exact(N)) {
            let b = _mm_unpacklo_epi8(get(b), z);
            let (p, q) = (_mm_sub_epi16(b, c), _mm_sub_epi16(a, c));
            let (pa, pb, pc) = (abs(p), abs(q), abs(_mm_add_epi16(p, q)));
            let least = _mm_min_epi16(pc, _mm_min_epi16(pa, pb));
            let g = pick(_mm_cmpeq_epi16(least, pa), a, pick(_mm_cmpeq_epi16(least, pb), b, c));
            let v = _mm_add_epi8(get(x), _mm_packus_epi16(g, z));
            x.copy_from_slice(&_mm_cvtsi128_si32(v).to_le_bytes()[..N]);
            a = _mm_unpacklo_epi8(v, z);
            c = b;
        }
    }
}
/// Can this become a picture, by its first bytes? There may be few of them yet. Files that are none can be very long: nobody has to read them.
pub fn maybe(d: &[u8]) -> bool {
    if d.len() < 16 { return true; }
    d.starts_with(b"\x89PNG\r\n\x1a\n") || d.starts_with(&[0xff, 0xd8]) || d.starts_with(b"GIF") || d.starts_with(b"RIFF") && &d[8..12] == b"WEBP" || super::dib::maybe(d) || &d[4..8] == b"ftyp" && matches!(&d[8..12], b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"msf1")
}
/// 255 times so many squared still fits into 32 bits.
const FEW: usize = 4096;
/// Box filter that turns `s` x `s` source pixels into one.
pub struct Down { s: usize, w: usize, ow: usize, acc: Vec<[u32; 4]>, n: usize, out: Vec<u8>, oh: usize }
impl Down {
    pub fn new(w: usize, h: usize, s: usize) -> Down { Down::to(w, (w / s).max(1), (h / s).max(1), s) }
    /// Rows of w pixels become ow x oh
    fn to(w: usize, ow: usize, oh: usize, s: usize) -> Down { Down { s, w, ow, oh, acc: if s > 1 { vec![[0; 4]; ow] } else { vec![] }, n: 0, out: Vec::with_capacity(ow * oh * 4) } }
    pub fn row(&mut self, r: &[u32]) {
        if self.out.len() >= self.ow * self.oh * 4 { return; }
        if self.s == 1 { self.out.extend(r[..self.ow].iter().flat_map(|p| p.to_le_bytes())); return; }
        // so many that their sum does not fit into 32 bits, or that the line does not have so many: the mean of each line, and then the mean of those
        if self.s > FEW || self.s > self.w {
            let s = self.s as u64;
            for (x, a) in self.acc.iter_mut().enumerate() {
                let l = &r[(x * self.s).min(self.w - 1)..((x + 1) * self.s).min(self.w)];
                // the last one goes on behind the edge
                let (rest, last) = (s - l.len() as u64, l[l.len() - 1]);
                for (c, a) in a.iter_mut().enumerate() { let v = |p: u32| (p >> (c * 8) & 255) as u64; *a += ((l.iter().map(|p| v(*p)).sum::<u64>() + v(last) * rest + s / 2) / s) as u32; }
            }
            self.n += 1;
            if self.n == self.s { self.give(self.n as u32); }
            return;
        }
        let even = if self.ow * self.s <= self.w { self.ow } else { 0 };
        for (a, r) in self.acc[..even].iter_mut().zip(r.chunks_exact(self.s)) { for p in r { for (a, p) in a.iter_mut().zip(p.to_le_bytes()) { *a += p as u32; } } }
        for x in even..self.ow { for k in 0..self.s { let p = r[(x * self.s + k).min(self.w - 1)]; for c in 0..4 { self.acc[x][c] += p >> (c * 8) & 255; } } }
        self.n += 1;
        if self.n == self.s { self.give((self.s * self.s) as u32); }
    }
    /// A line is done: the sums of `d` pixels
    fn give(&mut self, d: u32) { for a in self.acc.iter_mut() { for c in 0..4 { self.out.push(((a[c] + d / 2) / d) as u8); } *a = [0; 4]; } self.n = 0; }
    pub fn done(mut self) -> Bmp {
        // the whole picture has fewer lines than should become one
        if self.n > 0 && self.out.is_empty() { let n = self.n as u32; self.give(if self.s > FEW || self.s > self.w { n } else { n * self.s as u32 }); }
        self.out.resize(self.ow * self.oh * 4, 0); self.out.shrink_to_fit(); Bmp::with(self.ow as i32, self.oh as i32, Fmt::Rgba, self.out) }
}
/// A picture that somebody else made and nobody else has: pixels, without the parts that are shared.
pub struct Sole(Bmp);
unsafe impl Send for Sole {}
impl Sole {
    pub fn new(b: Bmp) -> Sole { assert!(b.yuv.is_none() && b.gl.is_none()); Sole(b) }
    /// What it shows now, whatever it is made of
    pub fn copy(b: &Bmp) -> Sole {
        let o = if b.yuv.is_none() && b.gl.is_none() { Bmp::with(b.w, b.h, b.fmt, b.px.borrow().to_vec()) } else { crate::fw::graphics::convert(b, Fmt::Rgba) };
        o.opaque.set(b.opaque.get());
        Sole(o)
    }
    pub fn own(self) -> Bmp { self.0 }
}
impl std::ops::Deref for Sole { type Target = Bmp; fn deref(&self) -> &Bmp { &self.0 } }
/// From so many pixels on a helper decodes a picture (hands.rs): it takes longer than the way there and back.
pub const LONG: i64 = 48 << 10;
/// Decode with a power-of-two (or any) downsampling factor.
pub fn decode(d: &[u8], sample: i32) -> Option<Bmp> { decode_as(d, sample, false) }
/// `deep`: RGBA_F16 instead of 8 bits for each colour. Whatever the file means by its numbers, they are sRGB now
pub fn decode_as(d: &[u8], sample: i32, deep: bool) -> Option<Bmp> {
    let mut b = plain(d, sample, deep)?;
    if deep && b.fmt != Fmt::F16 { b = crate::fw::graphics::convert(&b, Fmt::F16); }
    if let Some(s) = super::space::of(d) { super::space::usual(&b, &s); }
    Some(b)
}
fn plain(d: &[u8], sample: i32, deep: bool) -> Option<Bmp> {
    let i = info(d)?;
    let s = sample.max(1) as usize;
    // all of it has to have a size, and what is not decoded line by line has to have room as a whole
    if !(1..=1_000_000).contains(&i.w) || !(1..=1_000_000).contains(&i.h) || !fits((i.w / s as i32).max(1), (i.h / s as i32).max(1)) { return None; }
    if i.w as i64 * i.h as i64 * 4 > (if i.mime == "image/png" && d[28] == 0 { 4 << 30 } else { 1 << 30 }) { return None; }
    let b = match i.mime {
        "image/png" => return png(d, s as i32, deep),
        "image/jpeg" => jpeg(d, i.w as usize, i.h as usize, s)?,
        "image/webp" => {
            if let Some(b) = photo(d, i.w as usize, i.h as usize, s) { return Some(b); }
            let mut x = image_webp::WebPDecoder::new(std::io::Cursor::new(d)).ok()?;
            let n = if x.has_alpha() { 4 } else { 3 };
            let (w, h) = (i.w as usize, i.h as usize);
            // As large as it is: its colours come into the end of where its pixels go, and are read there before something else is written
            if s == 1 {
                let mut px = vec![0u8; w * h * 4];
                let from = w * h * (4 - n);
                x.read_image(&mut px[from..]).ok()?;
                let mut row = vec![0u32; w];
                for y in 0..h {
                    let r = &px[from + y * w * n..][..w * n];
                    if n == 4 { whole_line(r, &mut row) } else { solid_line(r, &mut row) }
                    for (o, p) in px[y * w * 4..][..w * 4].chunks_exact_mut(4).zip(&row) { o.copy_from_slice(&p.to_le_bytes()); }
                }
                let b = Bmp::with(i.w, i.h, Fmt::Rgba, px);
                b.opaque.set(n == 3);
                return Some(b);
            }
            let mut px = vec![0u8; w * h * n];
            x.read_image(&mut px).ok()?;
            let mut dn = Down::new(w, h, s);
            let mut row = vec![0u32; w];
            for r in px.chunks_exact(w * n) { if n == 4 { whole_line(r, &mut row) } else { solid_line(r, &mut row) } dn.row(&row); }
            let b = dn.done();
            b.opaque.set(n == 3);
            b
        }
        "image/gif" => gif(d, s)?,
        "image/heif" => super::heif::decode(d, s)?,
        _ => super::dib::decode(d, s)?,
    };
    Some(b)
}
/// A lossy WebP that one cannot see through (vp8.rs). It is made smaller as it comes, and never is there at full size.
fn photo(d: &[u8], w: usize, h: usize, s: usize) -> Option<Bmp> {
    let f = super::vp8::find(d)?;
    if [6, 8].map(|k| (f.get(k).copied().unwrap_or(0) as usize | (f.get(k + 1).copied().unwrap_or(0) as usize) << 8) & 0x3fff) != [w, h] { return None; }
    let mut dn = Down::new(w, h, s);
    super::vp8::decode(f, false, &mut |l| dn.row(l))?;
    let b = dn.done();
    b.opaque.set(true);
    Some(b)
}
/// Does it take a few ms to make its pixels once more? Then a photo need not keep them while nobody looks at it (`Pixels::from`).
pub fn quick(d: &[u8], mime: &str) -> bool { mime == "image/jpeg" || mime == "image/webp" && super::vp8::find(d).is_some() }
/// Eighths, quarters and halves come out of the decoder like that: a photo of twelve megapixels that is shown small never is there at full size.
fn jpeg(d: &[u8], w: usize, h: usize, s: usize) -> Option<Bmp> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let open = |c| zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(d), DecoderOptions::default().jpeg_set_out_colorspace(c));
    let small = |k: usize| {
        let (mut x, k) = (open(ColorSpace::RGBA), match k { 2 => zune_jpeg::JpegScale::Half, 4 => zune_jpeg::JpegScale::Quarter, _ => zune_jpeg::JpegScale::Eighth });
        x.decode_headers().ok()?;
        let mut v = vec![0; x.scaled_output_buffer_size(k)?];
        x.decode_scaled_into(k, &mut v).ok()?;
        Some(v)
    };
    let (k, n, px) = match [8, 4, 2].into_iter().find(|k| s % k == 0).and_then(|k| Some((k, 4, small(k)?))) {
        Some(x) => x,
        // some kinds cannot do that. What is made smaller here does not need room for what is always 255
        None => { let n = if s == 1 { 4 } else { 3 }; (1, n, open(if n == 4 { ColorSpace::RGBA } else { ColorSpace::RGB }).decode().ok()?) }
    };
    // what is left over at the edges does not count, as it never did
    let (pw, ow, oh) = (w.div_ceil(k), (w / s).max(1), (h / s).max(1));
    let b = if s == k && pw == ow { let mut px = px; if px.len() < ow * oh * 4 { return None; } px.truncate(ow * oh * 4); px.shrink_to_fit(); Bmp::with(ow as i32, oh as i32, Fmt::Rgba, px) } else {
        let mut dn = Down::to(pw, ow, oh, s / k);
        let mut row = vec![0u32; pw];
        for r in px.chunks_exact(pw * n) { for (o, p) in row.iter_mut().zip(r.chunks_exact(n)) { *o = p[0] as u32 | (p[1] as u32) << 8 | (p[2] as u32) << 16 | 0xff00_0000; } dn.row(&row); }
        dn.done()
    };
    b.opaque.set(true);
    Some(b)
}
pub fn png(d: &[u8], sample: i32, deep: bool) -> Option<Bmp> {
    let i = info(d)?;
    let (w, h) = (i.w as usize, i.h as usize);
    let (depth, ct, il) = (d[24] as usize, d[25], d[28]);
    let ch = match ct { 0 | 3 => 1, 2 => 3, 4 => 2, 6 => 4, _ => return None };
    if !matches!((ct, depth), (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) | (2 | 4 | 6, 8 | 16)) { return None; }
    let mut pal = [0u32; 256];
    let mut trns: &[u8] = &[];
    let mut parts: Vec<&[u8]> = vec![];
    let mut o = 8;
    while o + 12 <= d.len() {
        let n = be(d, o) as usize;
        if o + 12 + n > d.len() { break; }
        let b = &d[o + 8..o + 8 + n];
        match &d[o + 4..o + 8] {
            b"PLTE" => for (k, c) in b.chunks_exact(3).enumerate() { if k < 256 { pal[k] = 0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32; } },
            b"tRNS" => trns = b,
            b"IDAT" => parts.push(b),
            b"IEND" => break,
            _ => {}
        }
        o += 12 + n;
    }
    if ct == 3 { for (k, a) in trns.iter().enumerate() { if k < 256 { pal[k] = pal[k] & 0xff_ffff | (*a as u32) << 24; } } }
    let pal = pal.map(premul);
    let key = if ct == 0 && trns.len() >= 2 { Some([(trns[0] as u32) << 8 | trns[1] as u32, 0, 0]) } else if ct == 2 && trns.len() >= 6 { Some([0, 2, 4].map(|k| (trns[k] as u32) << 8 | trns[k + 1] as u32)) } else { None };
    let bpp = (ch * depth + 7) / 8;
    let conv = |r: &[u8], n: usize, out: &mut Vec<u32>| {
        // the usual kinds, a line at once
        if depth == 8 && (ct == 6 || ct == 2 && key.is_none()) { out.resize(n, 0); return if ct == 6 { whole_line(r, out) } else { solid_line(r, out) }; }
        out.clear();
        if depth == 8 && ct == 3 { out.extend(r[..n].iter().map(|k| pal[*k as usize])); return; }
        let get = |k: usize| -> u32 { match depth { 8 => r[k] as u32, 16 => (r[k * 2] as u32) << 8 | r[k * 2 + 1] as u32, b => { let bit = k * b; (r[bit / 8] >> (8 - b - bit % 8)) as u32 & ((1 << b) - 1) } } };
        let to8 = |v: u32| match depth { 8 => v, 16 => v >> 8, 4 => v * 17, 2 => v * 85, _ => v * 255 };
        for x in 0..n {
            out.push(match ct {
                3 => pal[get(x) as usize],
                0 => { let v = get(x); let g = to8(v); if key.map_or(false, |k| k[0] == v) { 0 } else { g | g << 8 | g << 16 | 0xff00_0000 } }
                2 => { let (a, b, c) = (get(x * 3), get(x * 3 + 1), get(x * 3 + 2)); if key == Some([a, b, c]) { 0 } else { to8(a) | to8(b) << 8 | to8(c) << 16 | 0xff00_0000 } }
                4 => { let (g, a) = (to8(get(x * 2)), to8(get(x * 2 + 1))); premul(a << 24 | g << 16 | g << 8 | g) }
                _ => premul(to8(get(x * 4 + 3)) << 24 | to8(get(x * 4)) << 16 | to8(get(x * 4 + 1)) << 8 | to8(get(x * 4 + 2))),
            });
        }
    };
    // streaming inflate over the IDAT chunks
    let mut inf = crate::natives::io::Inf::new(false);
    let (mut pi, mut at) = (0, 0);
    let mut pull = |b: &mut [u8]| -> bool {
        let mut got = 0;
        while got < b.len() {
            // all input may be consumed while the inflater still holds output
            if pi >= parts.len() { match inf.run(&[], &mut b[got..]) { Ok((_, p, _)) if p > 0 => { got += p; continue; } _ => return false } }
            match inf.run(&parts[pi][at..], &mut b[got..]) { Ok((c, p, done)) => { at += c; got += p; if done && got < b.len() { return false; } if at >= parts[pi].len() { pi += 1; at = 0; } else if c == 0 && p == 0 { return false; } } Err(_) => return false }
        }
        true
    };
    let mut row = vec![];
    let s = sample.max(1) as usize;
    let mut dn = Down::new(w, h, s);
    if deep && il == 0 && depth == 16 {
        // all 16 bits, and the mean of them where it gets smaller
        let (ow, oh) = ((w / s).max(1), (h / s).max(1));
        if !fits(ow as i32 * 2, oh as i32) { return None; }
        let rb = w * ch * 2;
        let (mut prev, mut cur, mut f) = (vec![0u8; rb], vec![0u8; rb], [0u8]);
        let (mut acc, mut out, mut n) = (vec![[0f32; 4]; ow], Vec::with_capacity(ow * oh * 8), 0);
        for _ in 0..h {
            if out.len() >= ow * oh * 8 || !pull(&mut f) || !pull(&mut cur) { break; }
            unfilter(f[0], bpp, &mut cur, &prev);
            let get = |k: usize| (cur[k * 2] as u32) << 8 | cur[k * 2 + 1] as u32;
            for x in 0..(ow * s).min(w) {
                let v: [u32; 4] = std::array::from_fn(|c| match (ct, c) { (0, 3) => if key.is_some_and(|k| k[0] == get(x)) { 0 } else { 65535 }, (2, 3) => if key == Some([get(x * 3), get(x * 3 + 1), get(x * 3 + 2)]) { 0 } else { 65535 }, (0, _) => get(x), (4, 3) => get(x * 2 + 1), (4, _) => get(x * 2), _ => get(x * ch + c) });
                let a = v[3] as f32 / 65535.;
                for c in 0..4 { acc[x / s][c] += v[c] as f32 / 65535. * if c < 3 { a } else { 1. }; }
            }
            std::mem::swap(&mut prev, &mut cur);
            n += 1;
            if n == s.min(h) { let k = 1. / (n * s.min(w)) as f32; for a in acc.iter_mut() { let mut p = [0; 8]; super::space::put(&mut p, a.map(|v| v * k)); out.extend(p); *a = [0.; 4]; } n = 0; }
        }
        out.resize(ow * oh * 8, 0);
        let b = Bmp::with(ow as i32, oh as i32, Fmt::F16, out);
        b.opaque.set(!i.alpha);
        return Some(b);
    }
    if il == 0 {
        let rb = (w * ch * depth + 7) / 8;
        let (mut prev, mut cur) = (vec![0u8; rb], vec![0u8; rb]);
        let mut f = [0u8];
        for _ in 0..h { if !pull(&mut f) || !pull(&mut cur) { break; } unfilter(f[0], bpp, &mut cur, &prev); conv(&cur, w, &mut row); dn.row(&row); std::mem::swap(&mut prev, &mut cur); }
    } else {
        let mut all = vec![0u32; w * h];
        for (x0, y0, dx, dy) in [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)] {
            if x0 >= w || y0 >= h { continue; }
            let pw = (w - x0 + dx - 1) / dx;
            let rb = (pw * ch * depth + 7) / 8;
            let (mut prev, mut cur) = (vec![0u8; rb], vec![0u8; rb]);
            let mut f = [0u8];
            for y in (y0..h).step_by(dy) { if !pull(&mut f) || !pull(&mut cur) { break; } unfilter(f[0], bpp, &mut cur, &prev); conv(&cur, pw, &mut row); for (k, p) in row.iter().enumerate() { all[y * w + x0 + k * dx] = *p; } std::mem::swap(&mut prev, &mut cur); }
        }
        for r in all.chunks_exact(w) { dn.row(r); }
    }
    let b = dn.done();
    b.opaque.set(!i.alpha);
    Some(b)
}
/// How a file ends: whole, too early, or with something wrong in it. (The decoders make of it what they can, and somebody may want to know.)
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End { Whole, Short, Bad, /* it stops before there is anything to be seen */ Nothing }
pub fn end(d: &[u8]) -> End {
    let short = |there: bool| if there { End::Whole } else { End::Short };
    if d.starts_with(b"\x89PNG") {
        let (mut o, mut some) = (8, End::Nothing);
        loop {
            let Some(n) = d.get(o..o + 8).map(|_| be(d, o) as usize) else { return some };
            if &d[o + 4..o + 8] == b"IDAT" { some = End::Short; }
            let Some(b) = d.get(o + 4..o.saturating_add(8).saturating_add(n)) else { return some };
            if d.len() < o + 12 + n { return some; }
            if &b[..4] == b"IDAT" && crate::natives::io::crc32(0, b) != be(d, o + 8 + n) { return End::Bad; }
            if &b[..4] == b"IEND" { return End::Whole; }
            o += 12 + n;
        }
    }
    if d.starts_with(&[0xff, 0xd8]) {
        // most end as they should, some with something else behind the picture (a camera puts a short video there). Some just stop, and still all of the picture is there
        if finished(d) { return End::Whole; }
        use zune_jpeg::zune_core::{bytestream::ZCursor, options::DecoderOptions};
        let open = || zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(d), DecoderOptions::default().set_strict_mode(true));
        // an eighth of it says as much, and at full size a file of a few bytes could ask for a gigabyte
        let small = || { let mut x = open(); x.decode_headers().ok()?; let mut v = vec![0; x.scaled_output_buffer_size(zune_jpeg::JpegScale::Eighth)?]; Some(x.decode_scaled_into(zune_jpeg::JpegScale::Eighth, &mut v).is_ok()) };
        // (some kinds cannot do that)
        return short(small() == Some(true) || info(d).is_some_and(|i| fits(i.w, i.h)) && open().decode().is_ok());
    }
    if d.starts_with(b"RIFF") && d.len() > 8 { return short(d.len() >= 8 + u32::from_le_bytes(d[4..8].try_into().unwrap()) as usize); }
    if d.starts_with(b"GIF") { return short(super::film::first(d).is_some()); }
    if d.starts_with(b"BM") { return short(super::dib::whole(d)); }
    End::Whole
}
/// Does the end of the picture come in this JPEG? From one part to the next: what the small picture in its notes ends with is none
fn finished(d: &[u8]) -> bool {
    let mut o = 2;
    while o + 1 < d.len() {
        if d[o] != 0xff { o += 1; continue; }
        match d[o + 1] {
            0xd9 => return true,
            // bytes of the picture itself, places to begin again, and fillers
            0 | 1 | 0xd0..=0xd8 => o += 2,
            0xff => o += 1,
            _ => { let Some(n) = d.get(o + 2..o + 4) else { return false }; o += 2 + ((n[0] as usize) << 8 | n[1] as usize).max(2); }
        }
    }
    false
}
/// Is there room for so many pixels? Nobody shows a picture that is larger.
pub fn fits(w: i32, h: i32) -> bool { w > 0 && h > 0 && w as i64 * h as i64 * 4 <= 200 << 20 }
/// The first frame of a GIF
fn gif(d: &[u8], s: usize) -> Option<Bmp> {
    let b = super::film::Film::new(d.into())?.shown()?;
    let mut dn = Down::new(b.w as usize, b.h as usize, s);
    let mut row = vec![0u32; b.w as usize];
    for r in b.px.borrow().chunks_exact(b.w as usize * 4) { for (o, p) in row.iter_mut().zip(r.chunks_exact(4)) { *o = u32::from_le_bytes(p.try_into().unwrap()); } dn.row(&row); }
    Some(dn.done())
}
/// How a photo was held (the orientation in its EXIF notes): 1 is upright, from 5 on width and height change places.
pub fn held(d: &[u8]) -> u8 {
    fn notes(d: &[u8]) -> Option<&[u8]> {
        if d.starts_with(&[0xff, 0xd8]) {
            let mut o = 2;
            loop {
                let (a, m) = (*d.get(o)?, *d.get(o + 1)?);
                if a != 0xff || matches!(m, 0xda | 0xd9) { return None; }
                if m == 0xff { o += 1; continue; }
                let n = (*d.get(o + 2)? as usize) << 8 | *d.get(o + 3)? as usize;
                if m == 0xe1 && d.get(o + 4..o + 10) == Some(b"Exif\0\0") { return d.get(o + 10..o + 2 + n); }
                o += 2 + n;
            }
        }
        if d.len() < 30 || &d[..4] != b"RIFF" || &d[8..16] != b"WEBPVP8X" || d[20] & 8 == 0 { return None; }
        let mut o = 12;
        loop {
            let n = u32::from_le_bytes(d.get(o + 4..o + 8)?.try_into().unwrap()) as usize;
            if &d[o..o + 4] == b"EXIF" { let x = d.get(o + 8..o + 8 + n)?; return Some(x.strip_prefix(b"Exif\0\0").unwrap_or(x)); }
            o += 8 + n + (n & 1);
        }
    }
    fn look(d: &[u8]) -> Option<u8> {
        let x = notes(d)?;
        let big = x.starts_with(b"MM");
        let g16 = |o: usize| x.get(o..o + 2).map(|b| { let b = [b[0], b[1]]; if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) } });
        let g32 = |o: usize| x.get(o..o + 4).map(|b| { let b = b.try_into().unwrap(); if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) } });
        let o = g32(4)? as usize;
        (0..g16(o)? as usize).find_map(|k| { let e = o + 2 + k * 12; if g16(e)? == 0x112 { g16(e + 8) } else { None } }).filter(|v| (1..=8).contains(v)).map(|v| v as u8)
    }
    look(d).unwrap_or(1)
}
/// Turned and mirrored so that it can be looked at
pub fn upright(b: Bmp, held: u8) -> Bmp {
    if held <= 1 { return b; }
    let (w, h) = (b.w, b.h);
    let o = if held >= 5 { Bmp::new(h, w, b.fmt) } else { Bmp::new(w, h, b.fmt) };
    o.opaque.set(b.opaque.get());
    {
        let (s, mut d, n) = (b.px.borrow(), o.px.borrow_mut(), b.fmt.bpp());
        for y in 0..o.h { for x in 0..o.w {
            let (a, c) = match held { 2 => (w - 1 - x, y), 3 => (w - 1 - x, h - 1 - y), 4 => (x, h - 1 - y), 5 => (y, x), 6 => (y, h - 1 - x), 7 => (w - 1 - y, h - 1 - x), _ => (w - 1 - y, x) };
            let (f, t) = ((c * w + a) as usize * n, (y * o.w + x) as usize * n);
            d[t..t + n].copy_from_slice(&s[f..f + n]);
        } }
    }
    o
}
/// Without loss; of the kinds of WebP the only one that is written here
pub fn encode_webp(w: usize, h: usize, solid: bool, get: &dyn Fn(usize, usize) -> u32) -> Option<Vec<u8>> {
    let mut raw = Vec::with_capacity(w * h * if solid { 3 } else { 4 });
    for y in 0..h { for x in 0..w { let c = unpremul(get(x, y)); raw.extend([(c >> 16) as u8, (c >> 8) as u8, c as u8]); if !solid { raw.push((c >> 24) as u8); } } }
    let mut o = vec![];
    image_webp::WebPEncoder::new(&mut o).encode(&raw, w as u32, h as u32, if solid { image_webp::ColorType::Rgb8 } else { image_webp::ColorType::Rgba8 }).ok()?;
    Some(o)
}
pub fn encode_png(w: usize, h: usize, solid: bool, get: &dyn Fn(usize, usize) -> u32) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w * if solid { 3 } else { 4 } + 1) * h);
    for y in 0..h { raw.push(0); for x in 0..w { let c = unpremul(get(x, y)); raw.extend([(c >> 16) as u8, (c >> 8) as u8, c as u8]); if !solid { raw.push((c >> 24) as u8); } } }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let mut o = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |t: &[u8; 4], d: &[u8]| { o.extend((d.len() as u32).to_be_bytes()); let mut b = t.to_vec(); b.extend_from_slice(d); let c = crate::natives::io::crc32(0, &b); o.extend(b); o.extend(c.to_be_bytes()); };
    let mut hd = (w as u32).to_be_bytes().to_vec();
    hd.extend((h as u32).to_be_bytes());
    hd.extend([8, if solid { 2 } else { 6 }, 0, 0, 0]);
    chunk(b"IHDR", &hd);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A photo of three by two pixels, taken in each of the eight ways, looks the same afterwards.
    #[test]
    fn photos_held_in_every_way() {
        let want = [1u32, 2, 3, 4, 5, 6];
        for held in 1..=8u8 {
            // what the camera stores: the pixel that `upright` looks for has to be the one that is wanted there
            let (w, h) = if held >= 5 { (2, 3) } else { (3, 2) };
            let b = Bmp::new(w, h, Fmt::Rgba);
            for (k, v) in want.iter().enumerate() {
                let (x, y) = (k as i32 % 3, k as i32 / 3);
                // the row of the file is this edge of the picture, its column that one (EXIF 4.6.4, orientation)
                let (col, row) = match held { 1 => (x, y), 2 => (2 - x, y), 3 => (2 - x, 1 - y), 4 => (x, 1 - y), 5 => (y, x), 6 => (y, 2 - x), 7 => (1 - y, 2 - x), _ => (1 - y, x) };
                b.set(&mut b.px.borrow_mut(), col, row, *v);
            }
            let o = upright(b, held);
            assert_eq!((o.w, o.h), (3, 2));
            let d = o.px.borrow();
            assert_eq!((0..6).map(|k| o.get(&d, k % 3, k / 3)).collect::<Vec<_>>(), want, "{held}");
        }
    }
    #[test]
    fn how_a_photo_was_held() {
        let j = super::super::jpeg::encode(8, 8, 50, &|_, _| 0);
        assert_eq!(held(&j), 1);
        for big in [false, true] { for v in 1..=8u16 {
            let a = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
            let b = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
            let mut x = b"Exif\0\0".to_vec();
            x.extend(if big { b"MM\0*" } else { b"II*\0" }); x.extend(b(8)); x.extend(a(2));
            for (tag, val) in [(0x100u16, 77), (0x112, v)] { x.extend(a(tag)); x.extend(a(3)); x.extend(b(1)); x.extend(a(val)); x.extend([0, 0]); }
            let mut p = j[..20].to_vec();
            p.extend([0xff, 0xe1]); p.extend((x.len() as u16 + 2).to_be_bytes()); p.extend(&x); p.extend(&j[20..]);
            assert_eq!(held(&p), v as u8);
            assert!(decode(&p, 1).is_some());
            for n in 0..p.len() { held(&p[..n]); }
        } }
    }
    #[test]
    fn webp_there_and_back() {
        for solid in [false, true] {
            let px = |x: usize, y: usize| if solid { 0xff00_0000 | (x * 9) as u32 | (y * 31) as u32 & 255 << 8 } else { premul(((x * 40) as u32 & 255) << 24 | 0x00ff_8000) };
            let d = encode_webp(7, 5, solid, &px).unwrap();
            let b = decode(&d, 1).unwrap();
            assert_eq!((b.w, b.h, b.opaque.get()), (7, 5, solid));
            let p = b.px.borrow();
            for y in 0..5 { for x in 0..7 { assert_eq!(b.get(&p, x, y), px(x as usize, y as usize)); } }
        }
    }
    /// Whole lines at once are what they are pixel by pixel, for every colour with every alpha, and filters of PNG byte by byte.
    #[test]
    fn lines_at_once() {
        let s: Vec<u8> = (0..65536u32).flat_map(|k| [k as u8, (k >> 3) as u8, (k * 7) as u8, (k >> 8) as u8]).collect();
        for n in [65536, 65533, 3, 0] {
            let (mut o, want): (Vec<u32>, Vec<u32>) = (vec![0; n], s.chunks_exact(4).take(n).map(|p| premul((p[3] as u32) << 24 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)).collect());
            whole_line(&s, &mut o);
            assert!(o == want);
            plain_line(&s, &mut o);
            assert!(o == want);
        }
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut noise = |n: usize| -> Vec<u8> { (0..n).map(|_| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 20) as u8 }).collect() };
        for bpp in [1, 2, 3, 4, 6, 8] { for f in 0..=4 {
            let (a, prev) = (noise(bpp * 999), noise(bpp * 999));
            let (mut got, mut want) = (a.clone(), a);
            unfilter(f, bpp, &mut got, &prev);
            for k in 0..want.len() { let (l, c) = if k >= bpp { (want[k - bpp], prev[k - bpp]) } else { (0, 0) }; want[k] = want[k].wrapping_add(match f { 1 => l, 2 => prev[k], 3 => mean(l, prev[k], c), 4 => guess(l, prev[k], c), _ => 0 }); }
            assert!(got == want, "{f} {bpp}");
        } }
        let b = Bmp::with(255, 257, Fmt::Rgba, s[..255 * 257 * 4].to_vec());
        let (o, d) = (crate::fw::graphics::convert(&b, Fmt::Rgb565), b.px.borrow());
        assert!(o.px.borrow().chunks_exact(2).zip(d.chunks_exact(4)).all(|(o, p)| u16::from_le_bytes([o[0], o[1]]) == to565(u32::from_le_bytes([p[0], p[1], p[2], p[3]])) as u16));
    }
    /// Many times smaller: the sums stay what they are, however many pixels become one.
    #[test]
    fn a_great_deal_smaller() {
        for (w, h, s) in [(3usize, 70_000usize, 65_536usize), (4400, 4400, 4200), (5, 9000, 5000), (3, 3, 100_000)] {
            let mut d = Down::new(w, h, s);
            let r = vec![0xff20_4060u32; w];
            for _ in 0..h { d.row(&r); }
            let b = d.done();
            assert_eq!((b.w, b.h), (1, 1));
            assert_eq!(b.get(&b.px.borrow(), 0, 0), 0xff20_4060, "{w}x{h} by {s}");
        }
    }
    /// Whether a JPEG ends too early is known without a second one at full size.
    #[test]
    fn how_a_jpeg_ends() {
        let j = super::super::jpeg::encode(200, 150, 90, &|x, y| 0xff00_0000 | (x * y * 7) as u32 & 0xff_ffff);
        assert_eq!(end(&j), End::Whole);
        // the notes have a small picture with an end of its own
        let small = super::super::jpeg::encode(16, 16, 50, &|_, _| !0);
        let mut n = j[..2].to_vec();
        n.extend([0xff, 0xe1]); n.extend((small.len() as u16 + 2).to_be_bytes()); n.extend(&small); n.extend(&j[2..]);
        assert_eq!(end(&n), End::Whole);
        for d in [&j, &n] {
            // a video behind it
            let mut m = d.clone(); m.extend((0..20_000u32).map(|k| (k % 250) as u8));
            assert_eq!(end(&m), End::Whole);
            for k in [2, 3, 4, 5, 6, 8, 10] { assert_eq!(end(&d[..d.len() - (j.len() - 700) * k / 11]), End::Short, "{k}"); }
        }
        // it says that it is very large, and stops
        let k = j.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let mut g = j[..j.len() - 2].to_vec(); g[k + 5..k + 9].copy_from_slice(&[0x40, 0, 0x40, 0]);
        assert_eq!(end(&g), End::Short);
        // what it says is what decoding all of it says
        let whole = |d: &[u8]| { use zune_jpeg::zune_core::{bytestream::ZCursor, options::DecoderOptions}; zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(d), DecoderOptions::default().set_strict_mode(true)).decode().is_ok() };
        for k in (2..80).chain([200, 700, 2000]) { let d = &j[..j.len() - k]; assert_eq!(end(d) == End::Whole, whole(d), "without the last {k}"); }
    }
    /// Broken files are no pictures, or bad ones, but nothing stops at them.
    #[test]
    fn broken_files() {
        let px = |x: usize, y: usize| 0xff00_0000 | (x * 5) as u32 & 255 | ((y * 3) as u32 & 255) << 8 | ((x * y) as u32 & 255) << 16;
        let mut r = 0x9876_5432_1234_def1u64;
        let mut next = |n: usize| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 11) as usize % n };
        for d in [super::super::jpeg::encode(90, 70, 80, &px), encode_png(90, 70, false, &px), encode_webp(90, 70, true, &px).unwrap()] {
            for k in 0..400 {
                let mut b = d.clone();
                if k % 4 == 0 { b.truncate(next(d.len())); } else { for _ in 0..1 + k % 4 { let i = next(b.len()); b[i] = next(256) as u8; } }
                // a size that nobody has room for is another matter
                if info(&b).is_some_and(|i| i.w as i64 * i.h as i64 <= 1 << 20) { for s in [1, 2, 3, 8] { if let Some(p) = decode(&b, s) { assert_eq!(p.px.borrow().len(), p.w as usize * p.h as usize * 4); } } }
            }
        }
    }
    /// The same pictures as with plain code and at full size, as far as that can be: the JPEGs come from TINYDROID_PICTURES
    #[test]
    #[ignore]
    fn jpegs_as_before() {
        use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let mut l: Vec<_> = std::fs::read_dir(std::env::var("TINYDROID_PICTURES").unwrap()).unwrap().map(|e| e.unwrap().path()).collect();
        l.sort();
        for p in l {
            let d = std::fs::read(&p).unwrap();
            let i = info(&d).unwrap();
            let (w, h) = (i.w as usize, i.h as usize);
            let o = DecoderOptions::default().set_use_unsafe(false).jpeg_set_out_colorspace(ColorSpace::RGB);
            let px = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&d), o).decode().unwrap();
            print!("{}:", p.file_name().unwrap().to_string_lossy());
            for s in [1, 2, 3, 4, 6, 8, 16] {
                let mut dn = Down::new(w, h, s);
                for r in px.chunks_exact(w * 3) { dn.row(&r.chunks_exact(3).map(|p| p[0] as u32 | (p[1] as u32) << 8 | (p[2] as u32) << 16 | 0xff00_0000).collect::<Vec<_>>()); }
                let (a, b) = (dn.done(), decode(&d, s as i32).unwrap());
                assert_eq!((a.w, a.h, true), (b.w, b.h, b.opaque.get()));
                let (x, y) = (a.px.borrow(), b.px.borrow());
                assert_eq!(x.len(), y.len());
                let (mut most, mut sum) = (0, 0f64);
                for (p, q) in x.iter().zip(y.iter()) { let e = p.abs_diff(*q); most = most.max(e); sum += (e as f64).powi(2); }
                print!(" 1/{s}: most {most}, rms {:.2};", (sum / (a.w * a.h * 3) as f64).sqrt());
            }
            println!();
        }
    }
    /// How long each kind of work takes; pictures come from the folder TINYDROID_PICTURES. `cargo test --profile quick -p tinydroid-core speeds -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn speeds() {
        let time = |what: &str, n: f64, unit: &str, f: &mut dyn FnMut()| { let mut best = f64::MAX; for _ in 0..4 { let t = std::time::Instant::now(); f(); best = best.min(t.elapsed().as_nanos() as f64); } println!("{what}: {:.2} ms, {:.2} ns for each {unit}", best / 1e6, best / n); };
        if let Ok(d) = std::env::var("TINYDROID_PICTURES") {
            let mut l: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).collect();
            l.sort();
            for p in l.into_iter().filter(|p| p.to_string_lossy().ends_with('0')) { let d = std::fs::read(&p).unwrap(); let Some(i) = info(&d) else { continue }; for s in [1, 2, 4, 8] { time(&format!("{} / {s}", p.file_name().unwrap().to_string_lossy()), i.w as f64 * i.h as f64, "pixel", &mut || { decode(&d, s).unwrap(); }); } }
        }
        let b: Vec<u8> = (0..1 << 18).map(|k: u32| (k.wrapping_mul(k ^ 40503) >> 27) as u8).collect();
        let n = b.len() as f64;
        time("deflate 6", n, "byte", &mut || { miniz_oxide::deflate::compress_to_vec_zlib(&b, 6); });
        for (k, v) in [("md5", crate::crypto::MD5), ("sha1", crate::crypto::SHA1), ("sha256", crate::crypto::SHA256), ("sha512", crate::crypto::SHA512)] { time(k, n, "byte", &mut || { let mut h = crate::crypto::Hash::new(v); h.update(&b); h.finish(); }); }
        let a = crate::crypto::Aes::new(&[7; 16]);
        time("aes-ctr", n, "byte", &mut || { a.ctr(&mut [0; 16], &mut b.clone(), false); });
        time("aes-dec", n, "byte", &mut || { for c in b.chunks_exact(16) { a.dec(&mut c.try_into().unwrap()); } });
        time("aes-gcm", n, "byte", &mut || { a.gcm(&[0; 12], &[], &mut b.clone(), true); });
        let (w, h) = (1000usize, 1000usize);
        let px = Bmp::with(1000, 1000, Fmt::Rgba, (0..4_000_000u32).map(|k| if k % 4 == 3 { 255 } else { (k / 97 % 200) as u8 }).collect());
        let q = px.px.borrow();
        let get = |x: usize, y: usize| px.get(&q, x as i32, y as i32);
        time("jpeg written", 1e6, "pixel", &mut || { super::super::jpeg::encode(w, h, 85, &get); });
        time("png written", 1e6, "pixel", &mut || { encode_png(w, h, true, &get); });
        time("webp written", 1e6, "pixel", &mut || { encode_webp(w, h, true, &get); });
        for f in [Fmt::Rgba, Fmt::Rgb565, Fmt::A8] { time(&format!("to {f:?}"), 1e6, "pixel", &mut || { crate::fw::graphics::convert(&px, f); }); }
    }
}
