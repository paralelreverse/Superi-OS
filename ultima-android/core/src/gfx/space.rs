//! What the numbers of a picture mean: the profile in its file. Everything here is drawn in sRGB, so a photo with other colours (Display P3 of a newer phone)
//! is turned into sRGB when it is decoded. A bitmap has a label (`Bmp::space`) that says which colours Java thinks it has: its numbers are turned into those
//! when an app asks for them (Bitmap.getColor), but what lies there is always sRGB; in RGBA_F16 also what sRGB cannot show.
use super::paint::{premul, unpremul, Bmp, Fmt};

/// To XYZ (D50), line by line; and from a value to light: g, a, b, c, d, e, f as in ColorSpace.Rgb.TransferParameters
#[derive(Clone, Debug, PartialEq)]
pub struct Space { pub m: [f32; 9], pub t: [f32; 7] }
/// The numbers of ColorSpace.Named
pub const SRGB: u8 = 0; pub const LINEAR: u8 = 1; pub const EXTENDED: u8 = 2; pub const LINEAR_EXTENDED: u8 = 3;
const TS: [f32; 7] = [2.4, 1. / 1.055, 0.055 / 1.055, 1. / 12.92, 0.04045, 0., 0.];
const MS: [f32; 9] = [0.436066, 0.385147, 0.143066, 0.222488, 0.716873, 0.060608, 0.013916, 0.097076, 0.714096];
const ONE: [f32; 7] = [1., 1., 0., 0., 0., 0., 0.];
const TV: [f32; 7] = [1. / 0.45, 1. / 1.099, 0.099 / 1.099, 1. / 4.5, 0.081, 0., 0.];
const P3: [f32; 9] = [0.515121, 0.291977, 0.157104, 0.241196, 0.692245, 0.0665741, -0.00105, 0.0418782, 0.784073];
const fn gamma(g: f32) -> [f32; 7] { [g, 1., 0., 0., 0., 0., 0.] }
/// Those that have a name and are met in pictures
const NAMED: [(u8, [f32; 9], [f32; 7]); 7] = [
    (SRGB, MS, TS), (LINEAR, MS, ONE), (4, MS, TV),
    (5, [0.673459, 0.165661, 0.1251, 0.279033, 0.675338, 0.0456288, -0.00193139, 0.0299794, 0.797162], [1. / 0.45, 1. / 1.0993, 0.0993 / 1.0993, 1. / 4.5, 0.08145, 0., 0.]),
    (7, P3, TS),
    (10, [0.60974, 0.20528, 0.14919, 0.31111, 0.62567, 0.06322, 0.01947, 0.06087, 0.74457], gamma(2.2)),
    (11, [0.7976749, 0.1351917, 0.0313534, 0.2880402, 0.7118741, 0.0000857, 0., 0., 0.82521], [1.8, 1., 0., 1. / 16., 0.031248, 0., 0.]),
];
impl Space {
    pub fn light(&self, v: f32) -> f32 { let [g, a, b, c, d, e, f] = self.t; if v < 0. { return -self.light(-v); } if v >= d { (a * v + b).max(0.).powf(g) + e } else { c * v + f } }
    /// From light to a value
    fn dark(&self, l: f32) -> f32 { let [g, a, b, c, d, e, f] = self.t; if l < 0. { return -self.dark(-l); } if c != 0. && l < c * d + f { (l - f) / c } else { ((l - e).max(0.).powf(1. / g) - b) / a } }
    pub fn of(id: u8) -> Space {
        let id = match id { EXTENDED => SRGB, LINEAR_EXTENDED => LINEAR, i => i };
        if let Some(n) = NAMED.iter().find(|n| n.0 == id) { return Space { m: n.1, t: n.2 }; }
        rare().find(|n| n.0 == id).map_or(Space { m: MS, t: TS }, |n| n.1)
    }
    /// Which of the named ones is it?
    pub fn name(&self) -> Option<u8> {
        let same = |o: &Space| self.m.iter().zip(&o.m).all(|(a, b)| (a - b).abs() < 0.006) && (0..=32).all(|k| { let v = k as f32 / 32.; (self.light(v) - o.light(v)).abs() < 0.004 });
        NAMED.iter().find(|n| same(&Space { m: n.1, t: n.2 })).map(|n| n.0).or_else(|| rare().find(|n| same(&n.1)).map(|n| n.0))
    }
}
/// The other named ones, by white point and primaries
fn rare() -> impl Iterator<Item = (u8, Space)> {
    [(6, [0.314, 0.351, 0.68, 0.32, 0.265, 0.69, 0.15, 0.06], gamma(2.6)), (8, [0.31006, 0.31616, 0.67, 0.33, 0.21, 0.71, 0.14, 0.08], TV), (9, [0.3127, 0.329, 0.63, 0.34, 0.31, 0.595, 0.155, 0.07], TV),
     (12, [0.32168, 0.33767, 0.7347, 0.2653, 0., 1., 0.0001, -0.077], ONE), (13, [0.32168, 0.33767, 0.713, 0.293, 0.165, 0.83, 0.128, 0.044], ONE)].into_iter().filter_map(|(k, c, t)| Some((k, Space { m: chroma(c)?, t })))
}
fn inverse(m: &[f32; 9]) -> [f32; 9] {
    let c = |a: usize, b: usize, c: usize, d: usize| m[a] * m[d] - m[b] * m[c];
    let det = m[0] * c(4, 5, 7, 8) - m[1] * c(3, 5, 6, 8) + m[2] * c(3, 4, 6, 7);
    [c(4, 5, 7, 8), -c(1, 2, 7, 8), c(1, 2, 4, 5), -c(3, 5, 6, 8), c(0, 2, 6, 8), -c(0, 2, 3, 5), c(3, 4, 6, 7), -c(0, 1, 6, 7), c(0, 1, 3, 4)].map(|v| v / det)
}
/// From the numbers of one to those of another; they may be less than 0 or more than 1
pub struct Turn { from: Space, to: Space, w: [f32; 9] }
impl Turn {
    pub fn new(from: Space, to: Space) -> Turn { let i = inverse(&to.m); let w = std::array::from_fn(|k| (0..3).map(|j| i[k / 3 * 3 + j] * from.m[j * 3 + k % 3]).sum()); Turn { from, to, w } }
    pub fn of(&self, v: [f32; 3]) -> [f32; 3] { let (l, w) = (v.map(|v| self.from.light(v)), &self.w); std::array::from_fn(|k| self.to.dark(w[k * 3] * l[0] + w[k * 3 + 1] * l[1] + w[k * 3 + 2] * l[2])) }
}
/// A colour as Java packs it into a long -> straight, in sRGB
pub fn long(c: i64) -> [f32; 4] {
    if c & 0x3f == 0 { let v = (c >> 32) as u32; return [16, 8, 0, 24].map(|s| (v >> s & 255) as f32 / 255.); }
    let v = [48, 32, 16].map(|s| from_half((c >> s) as u16));
    let id = (c & 0x3f) as u8;
    let [r, g, b] = if id == EXTENDED { v } else { Turn::new(Space::of(id), Space::of(SRGB)).of(v) };
    [r, g, b, (c >> 6 & 0x3ff) as f32 / 1023.]
}
/// A profile (ICC): None if it is none for RGB or grey, or nothing that we understand
fn icc(d: &[u8]) -> Option<Space> {
    let u = |o: usize| Some(u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let s15 = |o: usize| Some(u(o)? as i32 as f32 / 65536.);
    let kind = d.get(16..20)?;
    if d.get(36..40)? != b"acsp" || d.get(20..24)? != b"XYZ " { return None; }
    let tag = |k: &[u8; 4]| -> Option<usize> { let n = u(128)?.min(200) as usize; (0..n).find_map(|i| { let o = 132 + i * 12; if d.get(o..o + 4)? == k { Some(u(o + 4)? as usize) } else { None } }) };
    let curve = |o: usize| -> Option<[f32; 7]> {
        match d.get(o..o + 4)? {
            b"para" => {
                let p = |k: usize| s15(o + 12 + k * 4);
                Some(match u(o + 8)? >> 16 {
                    0 => gamma(p(0)?),
                    1 => [p(0)?, p(1)?, p(2)?, 0., -p(2)? / p(1)?, 0., 0.],
                    2 => [p(0)?, p(1)?, p(2)?, 0., -p(2)? / p(1)?, p(3)?, p(3)?],
                    3 => [p(0)?, p(1)?, p(2)?, p(3)?, p(4)?, 0., 0.],
                    4 => [p(0)?, p(1)?, p(2)?, p(3)?, p(4)?, p(5)?, p(6)?],
                    _ => return None,
                })
            }
            b"curv" => {
                let n = u(o + 8)? as usize;
                if n == 0 { return Some(ONE); }
                let at = |k: usize| Some(u16::from_be_bytes(d.get(o + 12 + k * 2..o + 14 + k * 2)?.try_into().ok()?) as f32);
                if n == 1 { return Some(gamma(at(0)? / 256.)); }
                // a table: that of sRGB in most files, else the exponent that comes nearest
                let v: Vec<(f32, f32)> = (1..16).filter_map(|k| { let i = k * (n - 1) / 16; Some((i as f32 / (n - 1) as f32, at(i)? / 65535.)) }).collect();
                let s = Space { m: MS, t: TS };
                if v.iter().all(|(x, y)| (s.light(*x) - y).abs() < 0.004) { return Some(TS); }
                let g: Vec<f32> = v.iter().filter(|(x, y)| *x > 0. && *x < 1. && *y > 0. && *y < 1.).map(|(x, y)| y.ln() / x.ln()).collect();
                if g.is_empty() { None } else { Some(gamma(g.iter().sum::<f32>() / g.len() as f32)) }
            }
            _ => None,
        }
    };
    let sane = |t: [f32; 7]| if t.iter().all(|v| v.is_finite()) && t[0] > 0. && t[0] < 10. { Some(t) } else { None };
    match kind {
        b"RGB " => {
            let c = |k| { let o = tag(k)?; if d.get(o..o + 4)? != b"XYZ " { return None; } Some([s15(o + 8)?, s15(o + 12)?, s15(o + 16)?]) };
            let (r, g, b) = (c(b"rXYZ")?, c(b"gXYZ")?, c(b"bXYZ")?);
            Some(Space { m: [r[0], g[0], b[0], r[1], g[1], b[1], r[2], g[2], b[2]], t: sane(curve(tag(b"rTRC")?)?)? })
        }
        b"GRAY" => Some(Space { m: MS, t: sane(curve(tag(b"kTRC")?)?)? }),
        _ => None,
    }
}
/// White point and primaries -> to XYZ (D50)
fn chroma(v: [f32; 8]) -> Option<[f32; 9]> {
    let xyz = |x: f32, y: f32| [x / y, 1., (1. - x - y) / y];
    if v[1] <= 0. || v[3] == 0. || v[5] == 0. || v[7] == 0. || v.iter().any(|v| !(-0.2..=1.).contains(v)) { return None; }
    let (w, c) = (xyz(v[0], v[1]), [xyz(v[2], v[3]), xyz(v[4], v[5]), xyz(v[6], v[7])]);
    let det = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1]) + c[0] * (a[1] * b[2] - a[2] * b[1]);
    let n = det(c[0], c[1], c[2]);
    if n.abs() < 1e-6 { return None; }
    let s = [det(w, c[1], c[2]) / n, det(c[0], w, c[2]) / n, det(c[0], c[1], w) / n];
    // Bradford
    const A: [f32; 9] = [0.8951, 0.2664, -0.1614, -0.7502, 1.7135, 0.0367, 0.0389, -0.0685, 1.0296];
    const I: [f32; 9] = [0.9869929, -0.1470543, 0.1599627, 0.4323053, 0.5183603, 0.0492912, -0.0085287, 0.0400428, 0.9684867];
    let on = |m: &[f32; 9], v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| (0..3).map(|j| m[k * 3 + j] * v[j]).sum()) };
    let (from, to) = (on(&A, w), on(&A, [0.96422, 1., 0.82521]));
    let q: [[f32; 3]; 3] = std::array::from_fn(|k| { let p = on(&A, c[k].map(|v| v * s[k])); on(&I, std::array::from_fn(|j| p[j] * to[j] / from[j])) });
    Some(std::array::from_fn(|k| q[k % 3][k / 3]))
}
/// What a picture says about its colours. None: nothing, or that they are the usual ones
pub fn of(d: &[u8]) -> Option<Space> {
    let s = if d.starts_with(b"\x89PNG") {
        let (mut o, mut g, mut c) = (8, None, None);
        loop {
            let n = u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?) as usize;
            let b = d.get(o + 8..(o + 8).checked_add(n)?)?;
            let be = |k: usize| b.get(k..k + 4).map_or(0., |v| u32::from_be_bytes(v.try_into().unwrap()) as f32 / 100_000.);
            match &d[o + 4..o + 8] {
                b"sRGB" => return None,
                b"iCCP" => { let z = b.iter().position(|v| *v == 0)?; break icc(&miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(b.get(z + 2..)?, 4 << 20).ok()?)?; }
                b"gAMA" => g = Some(be(0)).filter(|g| *g > 0.01),
                b"cHRM" => c = chroma(std::array::from_fn(|k| be(k * 4))),
                b"IDAT" | b"IEND" => { let g = g?; let g = 1. / g; break Space { m: c.unwrap_or(MS), t: if (g - 2.2).abs() < 0.01 && c.is_none() { TS } else { gamma(g) } }; }
                _ => {}
            }
            o += 12 + n;
        }
    } else if d.starts_with(&[0xff, 0xd8]) {
        // in pieces, each with its number
        let (mut o, mut all) = (2, vec![]);
        while let Some(h) = d.get(o..o + 4) {
            if h[0] != 0xff { break; }
            if h[1] == 0xff { o += 1; continue; }
            if matches!(h[1], 0xda | 0xd9) { break; }
            let n = (h[2] as usize) << 8 | h[3] as usize;
            if let Some(b) = d.get(o + 4..o + 2 + n) { if h[1] == 0xe2 && b.len() > 14 && b.starts_with(b"ICC_PROFILE\0") { all.push((b[12], &b[14..])); } }
            o += 2 + n;
        }
        if all.is_empty() { return None; }
        all.sort_by_key(|p| p.0);
        icc(&all.iter().flat_map(|p| p.1.iter().copied()).collect::<Vec<u8>>())?
    } else if d.starts_with(b"RIFF") {
        if d.get(8..16)? != b"WEBPVP8X" || d.get(20)? & 0x20 == 0 { return None; }
        let mut o = 30;
        loop { let n = u32::from_le_bytes(d.get(o + 4..o + 8)?.try_into().ok()?) as usize; if &d[o..o + 4] == b"ICCP" { break icc(d.get(o + 8..(o + 8).checked_add(n)?)?)?; } o = (o + 8).checked_add(n)? + n % 2; }
    } else if super::heif::is(d) { icc(super::heif::profile(d)?)? } else { return None };
    if s.name() == Some(SRGB) { None } else { Some(s) }
}
/// Turn the colours of a decoded picture into sRGB
pub fn usual(b: &Bmp, s: &Space) { turn(b, &Turn::new(s.clone(), Space::of(SRGB))) }
pub fn turn(b: &Bmp, t: &Turn) {
    if b.fmt == Fmt::F16 {
        for p in b.px.borrow_mut().chunks_exact_mut(8) {
            let [r, g, l, a] = floats(p);
            let q = if a > 0. && b.premul.get() { a } else { 1. };
            let o = t.of([r / q, g / q, l / q]).map(|v| v * q);
            put(p, [o[0], o[1], o[2], a]);
        }
        return;
    }
    if b.fmt != Fmt::Rgba { return; }
    // 8 bits: with tables, and what comes twice in a row is known
    let light: [f32; 256] = std::array::from_fn(|k| t.from.light(k as f32 / 255.));
    let back: Vec<u8> = (0..4096).map(|k| (t.to.dark(k as f32 / 4095.) * 255. + 0.5) as u8).collect();
    let mut d = b.px.borrow_mut();
    let from = quick(&mut d, &light, &back, &t.w);
    slow(&mut d[from..], &light, &back, &t.w, b.premul.get());
}
fn slow(d: &mut [u8], light: &[f32; 256], back: &[u8], w: &[f32; 9], pre: bool) {
    let mut last = (0u32, 0u32);
    for p in d.chunks_exact_mut(4) {
        let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        if v != last.0 {
            let c = if pre { unpremul(v) } else { v & 0xff00_ff00 | v >> 16 & 255 | (v & 255) << 16 };
            let l = [16, 8, 0].map(|k| light[(c >> k & 255) as usize]);
            let o: [u32; 3] = std::array::from_fn(|k| back[((w[k * 3] * l[0] + w[k * 3 + 1] * l[1] + w[k * 3 + 2] * l[2]).clamp(0., 1.) * 4095. + 0.5) as usize] as u32);
            last = (v, if pre { premul(c & 0xff00_0000 | o[0] << 16 | o[1] << 8 | o[2]) } else { c & 0xff00_0000 | o[2] << 16 | o[1] << 8 | o[0] });
        }
        p.copy_from_slice(&last.1.to_le_bytes());
    }
}
/// The same for a picture that nothing shines through, as photos are: three numbers at a time, with what each value of a colour adds to them worked out before. Returns how many bytes
/// are done: up to the first pixel that is not like that
#[cfg(target_arch = "x86_64")]
fn quick(d: &mut [u8], light: &[f32; 256], back: &[u8], w: &[f32; 9]) -> usize {
    use std::arch::x86_64::*;
    assert!(back.len() == 4096);
    if d.len() < 4096 { return 0; }
    // SSE2 is always there; `add` has 256 places for each colour, and what is looked up in `back` is between 0 and 4095
    unsafe {
        let add: Vec<[__m128; 3]> = light.iter().map(|l| std::array::from_fn(|j| _mm_setr_ps(w[j] * l, w[3 + j] * l, w[6 + j] * l, 0.))).collect();
        let (zero, one, most, half) = (_mm_setzero_ps(), _mm_set1_ps(1.), _mm_set1_ps(4095.), _mm_set1_ps(0.5));
        let mut last = (0u32, 0u32);
        for (i, p) in d.chunks_exact_mut(4).enumerate() {
            let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            if v < 0xff00_0000 { return i * 4; }
            if v != last.0 {
                let s = _mm_add_ps(_mm_add_ps(add[(v & 255) as usize][0], add[(v >> 8 & 255) as usize][1]), add[(v >> 16 & 255) as usize][2]);
                // (what is no number becomes 0, as it does above)
                let o = _mm_cvttps_epi32(_mm_add_ps(_mm_mul_ps(_mm_min_ps(_mm_max_ps(s, zero), one), most), half));
                let at = |x: i32| *back.get_unchecked(x as usize & 4095) as u32;
                last = (v, 0xff00_0000 | at(_mm_extract_epi16::<4>(o)) << 16 | at(_mm_extract_epi16::<2>(o)) << 8 | at(_mm_extract_epi16::<0>(o)));
            }
            p.copy_from_slice(&last.1.to_le_bytes());
        }
    }
    d.len() / 4 * 4
}
#[cfg(not(target_arch = "x86_64"))]
fn quick(_: &mut [u8], _: &[f32; 256], _: &[u8], _: &[f32; 9]) -> usize { 0 }

// ---- numbers of 16 bits ----
pub fn from_half(v: u16) -> f32 {
    let (s, e, m) = ((v as u32 & 0x8000) << 16, v as u32 >> 10 & 31, v as u32 & 0x3ff);
    f32::from_bits(s | match e { 0 => return if s != 0 { -1. } else { 1. } * m as f32 / 16_777_216., 31 => 0x7f80_0000 | m << 13, _ => (e + 112) << 23 | m << 13 })
}
pub fn half(v: f32) -> u16 {
    let b = v.to_bits();
    let (s, e, m) = ((b >> 16 & 0x8000) as u16, (b >> 23 & 255) as i32 - 112, b & 0x7f_ffff);
    if e >= 31 { return s | 0x7c00 | if e == 143 && m != 0 { 0x200 } else { 0 }; }
    if e <= 0 { return s | (v.abs() * 16_777_216. + 0.5) as u16; }
    // to the nearest, an even one if it is in the middle
    let r = (e as u32) << 10 | m >> 13;
    s | (r + (m & 0x1fff > 0x1000 || m & 0x1fff == 0x1000 && r & 1 == 1) as u32) as u16
}
/// One pixel of F16, premultiplied
#[inline] pub fn floats(p: &[u8]) -> [f32; 4] { std::array::from_fn(|k| from_half(u16::from_le_bytes([p[k * 2], p[k * 2 + 1]]))) }
#[inline] pub fn put(p: &mut [u8], v: [f32; 4]) { for (p, v) in p.chunks_exact_mut(2).zip(v) { p.copy_from_slice(&half(v).to_le_bytes()); } }
/// As one of 8 bits, and back
#[inline] pub fn coarse(p: &[u8]) -> u32 { let [r, g, b, a] = floats(p); /* (it may be no number at all) */ let a = if a > 0. { a.min(1.) } else { 0. }; let q = |v: f32| (v.clamp(0., a) * 255. + 0.5) as u32; q(r) | q(g) << 8 | q(b) << 16 | q(a) << 24 }
#[inline] pub fn fine(v: u32) -> [f32; 4] { v.to_le_bytes().map(|v| v as f32 / 255.) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn halves() {
        for v in 0..=0xffffu16 { let f = from_half(v); if f.is_nan() { continue; } assert_eq!(half(f), v, "{v:x} {f}"); }
        for k in 0..=255u32 { let v = k | k << 8 | k << 16 | 0xff00_0000; let mut p = [0; 8]; put(&mut p, fine(v)); assert_eq!(coarse(&p), v); }
        assert_eq!((half(1.), half(65504.), half(1e9), half(-2.)), (0x3c00, 0x7bff, 0x7c00, 0xc000));
    }
    /// Numbers that are none are as good as nothing, and no reason to stop.
    #[test]
    fn no_numbers() {
        for a in [0x7e00u16, 0xfe00, 0x7c00, 0xfc00, 0] { for v in [0x7e00u16, 0x7c00, 0xfc00, 0x3c00] { let p: Vec<u8> = [v, v, v, a].iter().flat_map(|v| v.to_le_bytes()).collect(); let c = coarse(&p); assert!(c >> 24 == 255 || c == 0, "{a:x} {v:x}: {c:x}"); } }
    }
    /// The quick way gives the same numbers, whatever is in the picture. `-- --ignored --nocapture` says how long both take.
    #[test]
    fn photos_with_profiles() {
        let mut x = 7u32;
        let mut any = || { x = x.wrapping_mul(1664525).wrapping_add(1013904223); x >> 8 };
        for s in [Space::of(7), Space::of(10), Space::of(5), Space { m: MS, t: gamma(1.) }] {
            let t = Turn::new(s, Space::of(SRGB));
            for clear in [false, true] {
                let v: Vec<u8> = (0..70_000).flat_map(|i| (any() & 0xff_ffff | if clear && i > 50_000 { any() << 24 } else { 0xff00_0000 }).to_le_bytes()).collect();
                let light: [f32; 256] = std::array::from_fn(|k| t.from.light(k as f32 / 255.));
                let back: Vec<u8> = (0..4096).map(|k| (t.to.dark(k as f32 / 4095.) * 255. + 0.5) as u8).collect();
                for pre in [false, true] {
                    let (mut a, b) = (v.clone(), Bmp::with(70_000, 1, Fmt::Rgba, v.clone()));
                    b.premul.set(pre);
                    slow(&mut a, &light, &back, &t.w, pre);
                    turn(&b, &t);
                    assert!(a[..] == b.px.borrow()[..], "{pre} {clear}");
                }
            }
        }
    }
    #[test]
    #[ignore]
    fn how_long() {
        let mut x = 7u32;
        let v: Vec<u8> = (0..1080 * 1350).flat_map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 8 | 0xff00_0000).to_le_bytes() }).collect();
        let t = Turn::new(Space::of(7), Space::of(SRGB));
        let light: [f32; 256] = std::array::from_fn(|k| t.from.light(k as f32 / 255.));
        let back: Vec<u8> = (0..4096).map(|k| (t.to.dark(k as f32 / 4095.) * 255. + 0.5) as u8).collect();
        for _ in 0..3 {
            let (mut a, mut b) = (v.clone(), v.clone());
            let t0 = std::time::Instant::now();
            slow(&mut a, &light, &back, &t.w, true);
            let t1 = std::time::Instant::now();
            quick(&mut b, &light, &back, &t.w);
            println!("{:.1} ms, quick {:.1}", (t1 - t0).as_secs_f64() * 1e3, t1.elapsed().as_secs_f64() * 1e3);
            assert!(a == b);
        }
    }
    #[test]
    fn spaces() {
        for n in &NAMED { assert_eq!(Space { m: n.1, t: n.2 }.name(), Some(n.0)); }
        for (k, s) in rare() { assert_eq!(s.name(), Some(k)); let (a, b) = (Turn::new(Space::of(0), s.clone()), Turn::new(s, Space::of(0))); let c = b.of(a.of([0.2, 0.5, 0.9])); assert!((c[0] - 0.2).abs() < 0.002 && (c[1] - 0.5).abs() < 0.002 && (c[2] - 0.9).abs() < 0.002, "{k} {c:?}"); }
        assert_eq!(rare().count(), 5);
        // the primaries of sRGB, as a PNG gives them, are the matrix of sRGB
        let m = chroma([0.3127, 0.329, 0.64, 0.33, 0.3, 0.6, 0.15, 0.06]).unwrap();
        assert!(m.iter().zip(&MS).all(|(a, b)| (a - b).abs() < 0.001), "{m:?}");
        // white stays white, and the green of P3 is more than sRGB can show
        let b = Bmp::with(3, 1, Fmt::Rgba, vec![255, 255, 255, 255, 0, 200, 0, 255, 200, 100, 50, 255]);
        usual(&b, &Space::of(7));
        let d = b.px.borrow();
        assert_eq!(&d[..4], [255; 4]);
        assert_eq!((d[4], d[5] > 200, d[6]), (0, true, 0));
        assert!(d[8] > 205 && d[9] < 100, "{:?}", &d[8..12]);
    }
}
