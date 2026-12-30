// Parts follow libjpeg (IJG), see NOTICE
//! Writes JPEG (baseline, colours at half size), as Bitmap.compress and YuvImage want it.

// quantization (K.1, K.2) and the order in which the numbers of a block are written
const LUMA: [u8; 64] = [16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99];
const CHROMA: [u8; 64] = [17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99];
const ZIG: [u8; 64] = [0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63];
// codes (K.3 to K.6): how many there are of each length, and what they mean
const DC: [([u8; 16], [u8; 12]); 2] = [([0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]), ([0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11])];
const AC: [([u8; 16], [u8; 162]); 2] = [
    ([0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d], [
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
        0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
        0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
        0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
        0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa]),
    ([0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77], [
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
        0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
        0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
        0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
        0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa]),
];

/// For each meaning its code and how long that is
fn codes(n: &[u8; 16], v: &[u8]) -> [(u16, u8); 256] {
    let mut t = [(0, 0); 256];
    let (mut c, mut k) = (0u16, 0);
    for (l, n) in n.iter().enumerate() { for _ in 0..*n { t[v[k] as usize] = (c, l as u8 + 1); c += 1; k += 1; } c <<= 1; }
    t
}
struct Bits { o: Vec<u8>, acc: u64, n: u32 }
impl Bits {
    fn put(&mut self, c: u32, n: u8) {
        self.acc = self.acc << n | c as u64;
        self.n += n as u32;
        while self.n >= 8 { self.n -= 8; let b = (self.acc >> self.n) as u8; self.o.push(b); if b == 0xff { self.o.push(0); } }
    }
}
/// Eight numbers to eight waves (Arai, Agui, Nakajima); what is missing in each comes with the quantization.
#[inline(always)]
fn waves(d: &mut [f32; 64], o: usize, s: usize) {
    let g = |k: usize| d[o + k * s];
    let (t0, t7, t1, t6) = (g(0) + g(7), g(0) - g(7), g(1) + g(6), g(1) - g(6));
    let (t2, t5, t3, t4) = (g(2) + g(5), g(2) - g(5), g(3) + g(4), g(3) - g(4));
    let (a, b, c, e) = (t0 + t3, t0 - t3, t1 + t2, t1 - t2);
    let z = (e + b) * 0.707106781;
    let (p, q, r) = (t4 + t5, t5 + t6, t6 + t7);
    let z5 = (p - r) * 0.382683433;
    let (z2, z4, z3) = (0.541196100 * p + z5, 1.306562965 * r + z5, q * 0.707106781);
    let (x, y) = (t7 + z3, t7 - z3);
    for (k, v) in [(0, a + c), (4, a - c), (2, b + z), (6, b - z), (5, y + z2), (3, y - z2), (1, x + z4), (7, x - z4)] { d[o + k * s] = v; }
}
/// `get`: a pixel as 0xAABBGGRR, multiplied with its alpha: what can be seen through is on black, as on Android.
pub fn encode(w: usize, h: usize, quality: i32, get: &dyn Fn(usize, usize) -> u32) -> Vec<u8> {
    let q = quality.clamp(1, 100);
    let scale = if q < 50 { 5000 / q } else { 200 - q * 2 };
    let table = |t: &[u8; 64]| t.map(|v| ((v as i32 * scale + 50) / 100).clamp(1, 255) as u8);
    let (ql, qc) = (table(&LUMA), table(&CHROMA));
    let aan = [1., 1.387039845, 1.306562965, 1.175875602, 1., 0.785694958, 0.541196100, 0.275899379f32];
    let inv = |t: &[u8; 64]| -> [f32; 64] { std::array::from_fn(|k| 1. / (t[k] as f32 * aan[k / 8] * aan[k % 8] * 8.)) };
    let (il, ic) = (inv(&ql), inv(&qc));
    let mut b = Bits { o: Vec::with_capacity(w * h / 6 + 1024), acc: 0, n: 0 };
    b.o.extend(b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    for (k, t) in [&ql, &qc].iter().enumerate() { b.o.extend([0xff, 0xdb, 0, 67, k as u8]); b.o.extend(ZIG.map(|z| t[z as usize])); }
    b.o.extend([0xff, 0xc0, 0, 17, 8, (h >> 8) as u8, h as u8, (w >> 8) as u8, w as u8, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    for k in 0..2 {
        b.o.extend([0xff, 0xc4, 0, 31, k as u8]); b.o.extend(DC[k].0); b.o.extend(DC[k].1);
        b.o.extend([0xff, 0xc4, 0, 181, 0x10 | k as u8]); b.o.extend(AC[k].0); b.o.extend(AC[k].1);
    }
    b.o.extend([0xff, 0xda, 0, 12, 3, 1, 0, 2, 0x11, 3, 0x11, 0, 63, 0]);
    let t: [([(u16, u8); 256], [(u16, u8); 256]); 2] = std::array::from_fn(|k| (codes(&DC[k].0, &DC[k].1), codes(&AC[k].0, &AC[k].1)));
    let mut last = [0i32; 3];
    let mut block = |b: &mut Bits, d: &mut [f32; 64], c: usize| {
        for k in 0..8 { waves(d, k * 8, 1); }
        for k in 0..8 { waves(d, k, 8); }
        let (i, (dc, ac)) = if c == 0 { (&il, &t[0]) } else { (&ic, &t[1]) };
        let v: [i32; 64] = std::array::from_fn(|k| (d[k] * i[k] + 16384.5) as i32 - 16384);
        let size = |v: i32| 32 - v.unsigned_abs().leading_zeros();
        let low = |v: i32, n: u32| (if v < 0 { v - 1 } else { v }) as u32 & ((1 << n) - 1);
        let e = v[0] - last[c];
        last[c] = v[0];
        let n = size(e);
        b.put(dc[n as usize].0 as u32, dc[n as usize].1);
        if n > 0 { b.put(low(e, n), n as u8); }
        let mut run = 0;
        for z in &ZIG[1..] {
            let x = v[*z as usize];
            if x == 0 { run += 1; continue; }
            while run > 15 { b.put(ac[0xf0].0 as u32, ac[0xf0].1); run -= 16; }
            let n = size(x);
            let c = ac[run << 4 | n as usize];
            b.put(c.0 as u32, c.1); b.put(low(x, n), n as u8);
            run = 0;
        }
        if run > 0 { b.put(ac[0].0 as u32, ac[0].1); }
    };
    // sixteen lines at a time; behind the edge the last pixel goes on
    let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
    let mut rows = vec![[0f32; 3]; mw * 16 * 16];
    for my in 0..mh {
        for y in 0..16 {
            let sy = (my * 16 + y).min(h - 1);
            let r = &mut rows[y * mw * 16..(y + 1) * mw * 16];
            for x in 0..w { let p = get(x, sy); let (r0, g, bl) = ((p & 255) as f32, (p >> 8 & 255) as f32, (p >> 16 & 255) as f32); r[x] = [0.299 * r0 + 0.587 * g + 0.114 * bl - 128., -0.168735892 * r0 - 0.331264108 * g + 0.5 * bl, 0.5 * r0 - 0.418687589 * g - 0.081312411 * bl]; }
            let l = r[w - 1];
            r[w..].fill(l);
        }
        for mx in 0..mw {
            let at = |x: usize, y: usize| rows[y * mw * 16 + mx * 16 + x];
            for (ox, oy) in [(0, 0), (8, 0), (0, 8), (8, 8)] { let mut d = std::array::from_fn(|k| at(ox + k % 8, oy + k / 8)[0]); block(&mut b, &mut d, 0); }
            for c in 1..3 { let mut d = std::array::from_fn(|k| { let (x, y) = (k % 8 * 2, k / 8 * 2); (at(x, y)[c] + at(x + 1, y)[c] + at(x, y + 1)[c] + at(x + 1, y + 1)[c]) * 0.25 }); block(&mut b, &mut d, c); }
        }
    }
    if b.n > 0 { let n = 8 - b.n as u8; b.put((1 << n) - 1, n); }
    b.o.extend([0xff, 0xd9]);
    b.o
}

#[cfg(test)]
mod tests {
    use super::*;
    /// What was written is read again: of every size, and closer to the original the better the quality is.
    #[test]
    fn there_and_back() {
        for (w, h) in [(1usize, 1usize), (7, 3), (16, 16), (17, 33), (64, 48), (201, 100)] {
            // soft colours: half-size ones would blur hard edges
            let px = |x: usize, y: usize| { let f = |a: f32, b: f32| ((x as f32 * a + y as f32 * b).sin() * 100. + 128.) as u32; f(0.05, 0.02) | f(0.01, 0.06) << 8 | f(0.03, 0.03) << 16 | 0xff00_0000 };
            let mut before = f64::MAX;
            for q in [5, 40, 75, 95, 100] {
                let j = encode(w, h, q, &px);
                let b = super::super::image::decode(&j, 1).unwrap();
                assert_eq!((b.w, b.h), (w as i32, h as i32));
                let d = b.px.borrow();
                let mut e = 0.;
                for y in 0..h { for x in 0..w { let (p, o) = (b.get(&d, x as i32, y as i32), px(x, y)); for s in [0, 8, 16] { e += ((p >> s & 255) as f64 - (o >> s & 255) as f64).powi(2); } } }
                let e = (e / (w * h * 3) as f64).sqrt();
                assert!(e < before + 0.7, "{w}x{h} with {q}: {e}, before {before}");
                if q == 95 { assert!(e < 3.5, "{w}x{h}: {e}"); }
                before = e;
            }
        }
        // hard edges and noise at every quality: whatever comes out can be read
        let mut r = 0x1234_5678_9abc_def1u64;
        let n: Vec<u32> = (0..64 * 64).map(|_| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r as u32 }).collect();
        for q in 0..=101 { let j = encode(61, 64, q, &|x, y| n[y * 64 + x]); assert!(super::super::image::decode(&j, 1).is_some(), "{q}"); }
    }
}
