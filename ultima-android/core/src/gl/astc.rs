//! ASTC, the small textures of newer phones, for graphics cards that do not know them (most of those in PCs): blocks of 16
//! bytes for 4x4 to 12x12 pixels become plain pixels. Only what is in colours of eight bits; anything else is magenta, as in
//! the specification.

/// Width and height of the blocks of a format, and whether its colours are sRGB
pub fn shape(f: u32) -> Option<(usize, usize, bool)> {
    const S: [(usize, usize); 14] = [(4, 4), (5, 4), (5, 5), (6, 5), (6, 6), (8, 5), (8, 6), (8, 8), (10, 5), (10, 6), (10, 8), (10, 10), (12, 10), (12, 12)];
    let k = f.checked_sub(0x93b0)?;
    S.get(k as usize & 31).filter(|_| k < 64).map(|s| (s.0, s.1, k >= 32))
}
/// Bytes of a picture
pub fn size(f: u32, w: usize, h: usize) -> usize { shape(f).map_or(0, |(bw, bh, _)| w.div_ceil(bw) * h.div_ceil(bh) * 16) }

/// Numbers of these ranges: how many there are, bits, whether a third or a fifth comes with them
const RANGE: [(u32, u32, u8); 21] = [(2, 1, 0), (3, 0, 3), (4, 2, 0), (5, 0, 5), (6, 1, 3), (8, 3, 0), (10, 1, 5), (12, 2, 3), (16, 4, 0), (20, 2, 5), (24, 3, 3), (32, 5, 0), (40, 3, 5), (48, 4, 3), (64, 6, 0), (80, 4, 5), (96, 5, 3), (128, 7, 0), (160, 5, 5), (192, 6, 3), (256, 8, 0)];
/// Bits that `n` numbers of a range take
fn bits(r: usize, n: u32) -> u32 { let (_, b, k) = RANGE[r]; b * n + match k { 3 => (8 * n).div_ceil(5), 5 => (7 * n).div_ceil(3), _ => 0 } }
/// The numbers themselves: the bits of each, and its third or fifth
fn numbers(src: u128, r: usize, n: usize, out: &mut [(u8, u8)]) {
    let (_, b, k) = RANGE[r];
    // what lies behind the last one counts as zero
    let len = bits(r, n as u32);
    let src = if len >= 128 { src } else { src & ((1u128 << len) - 1) };
    let mut at = 0;
    let mut take = |n: u32| -> u32 { if n == 0 || at >= 128 { return 0; } let v = (src >> at) as u32 & ((1 << n) - 1); at += n; v };
    let mut i = 0;
    while i < n {
        match k {
            3 => {
                let mut m = [0; 5];
                let mut t = 0;
                for (j, (s, w)) in [(0, 2), (2, 2), (4, 1), (5, 2), (7, 1)].into_iter().enumerate() { m[j] = take(b); t |= take(w) << s; }
                let (c, t4, t3) = if t >> 2 & 7 == 7 { ((t >> 5 & 7) << 2 | t & 3, 2, 2) } else if t >> 5 & 3 == 3 { (t & 31, 2, t >> 7 & 1) } else { (t & 31, t >> 7 & 1, t >> 5 & 3) };
                let (t2, t1, t0) = if c & 3 == 3 { (2, c >> 4 & 1, (c >> 3 & 1) << 1 | (c >> 2 & 1) & !(c >> 3 & 1)) } else if c >> 2 & 3 == 3 { (2, 2, c & 3) } else { (c >> 4 & 1, c >> 2 & 3, (c >> 1 & 1) << 1 | (c & 1) & !(c >> 1 & 1)) };
                for (j, t) in [t0, t1, t2, t3, t4].into_iter().enumerate() { if i + j < n { out[i + j] = (m[j] as u8, t as u8); } }
                i += 5;
            }
            5 => {
                let mut m = [0; 3];
                let mut q = 0;
                for (j, (s, w)) in [(0, 3), (3, 2), (5, 2)].into_iter().enumerate() { m[j] = take(b); q |= take(w) << s; }
                let (q2, q1, q0) = if q >> 1 & 3 == 3 && q >> 5 & 3 == 0 { let z = q & 1; (z << 2 | ((q >> 4 & 1) & !z) << 1 | (q >> 3 & 1) & !z, 4, 4) } else {
                    let (q2, c) = if q >> 1 & 3 == 3 { (4, (q >> 3 & 3) << 3 | (!(q >> 5) & 3) << 1 | q & 1) } else { (q >> 5 & 3, q & 31) };
                    if c & 7 == 5 { (q2, 4, c >> 3 & 3) } else { (q2, c >> 3 & 3, c & 7) }
                };
                for (j, q) in [q0, q1, q2].into_iter().enumerate() { if i + j < n { out[i + j] = (m[j] as u8, q as u8); } }
                i += 3;
            }
            _ => { out[i] = (take(b) as u8, 0); i += 1; }
        }
    }
}
/// A number of a range as a weight, 0 to 64
fn weight(r: usize, (m, d): (u8, u8)) -> u32 {
    let (_, b, k) = RANGE[r];
    let (m, d) = (m as u32, d as u32);
    let g = |i: u32| m >> i & 1;
    let v = match (k, b) {
        (0, 1) => m * 63, (0, 2) => m * 21, (0, 3) => m << 3 | m, (0, 4) => m << 2 | m >> 2, (0, _) => m << 1 | m >> 4,
        (3, 0) => [0, 32, 63][d as usize % 3], (5, 0) => [0, 16, 32, 47, 63][d as usize % 5],
        _ => {
            let a = if m & 1 != 0 { 0x7f } else { 0 };
            let (c, b) = match (k, b) { (3, 1) => (50, 0), (5, 1) => (28, 0), (3, 2) => (23, g(1) * 0x45), (5, 2) => (13, g(1) * 0x42), _ => (11, g(2) * 0x42 | g(1) * 0x21) };
            let t = (d * c + b) ^ a;
            a & 0x20 | t >> 2
        }
    };
    if v > 32 { v + 1 } else { v }
}
/// A number of a range as a part of a colour, 0 to 255
fn part(r: usize, (m, d): (u8, u8)) -> i32 {
    let (_, b, k) = RANGE[r];
    let (m, d) = (m as u32, d as u32);
    if k == 0 { let mut v = m << (8 - b); let mut n = b; while n < 8 { v |= v >> n; n *= 2; } return (v & 255) as i32; }
    let a = if m & 1 != 0 { 0x1ff } else { 0 };
    // the bits above the lowest one, spread over nine
    let h = m >> 1;
    let (c, b) = match (k, b) {
        (3, 1) => (204, 0), (5, 1) => (113, 0), (3, 2) => (93, h * 0x116), (5, 2) => (54, h * 0x10c),
        (3, 3) => (44, h << 7 | h << 2 | h), (5, 3) => (26, h << 7 | h << 1 | h >> 1), (3, 4) => (22, h << 6 | h), (5, 4) => (13, h << 6 | h >> 1),
        (3, 5) => (11, h << 5 | h >> 2), (5, 5) => (6, h << 5 | h >> 3), _ => (5, h << 4 | h >> 4),
    };
    let t = (d * c + b) ^ a;
    (a & 0x80 | t >> 2) as i32
}
/// Which part of the block a pixel belongs to
fn region(seed: u32, x: u32, y: u32, n: u32, small: bool) -> usize {
    let (x, y) = if small { (x << 1, y << 1) } else { (x, y) };
    let seed = seed + (n - 1) * 1024;
    let mut p = seed;
    p ^= p >> 15; p = p.wrapping_sub(p << 17); p = p.wrapping_add(p << 7); p = p.wrapping_add(p << 4); p ^= p >> 5; p = p.wrapping_add(p << 16); p ^= p >> 7; p ^= p >> 3; p ^= p << 6; p ^= p >> 17;
    let sq = |s: u32| { let v = p >> s & 15; v * v };
    let (e, t) = (if seed & 2 != 0 { 4 } else { 5 }, if n == 3 { 6 } else { 5 });
    let (s1, s2) = if seed & 1 != 0 { (e, t) } else { (t, e) };
    let v = |a: u32, b: u32, add: u32| ((sq(a) >> s1) * x + (sq(b) >> s2) * y + (p >> add)) & 63;
    let (a, b, c, d) = (v(0, 4, 14), v(8, 12, 10), if n < 3 { 0 } else { v(16, 20, 6) }, if n < 4 { 0 } else { v(24, 28, 2) });
    if a >= b && a >= c && a >= d { 0 } else if b >= c && b >= d { 1 } else if c >= d { 2 } else { 3 }
}
/// Two colours out of the numbers of a mode; None: more than eight bits
fn ends(mode: u32, v: &mut [i32]) -> Option<([i32; 4], [i32; 4])> {
    let blue = |c: [i32; 4]| [(c[0] + c[2]) >> 1, (c[1] + c[2]) >> 1, c[2], c[3]];
    // a base and what is to be added to it: one bit goes from there to here
    let mut shift = |v: &mut [i32], n: usize| for i in 0..n { let (b, a) = (v[i * 2], v[i * 2 + 1]); v[i * 2] = b >> 1 | a & 0x80; let a = a >> 1 & 0x3f; v[i * 2 + 1] = if a & 0x20 != 0 { a - 0x40 } else { a }; };
    let (a, b) = match mode {
        0 => ([v[0], v[0], v[0], 255], [v[1], v[1], v[1], 255]),
        1 => { let l = v[0] >> 2 | v[1] & 0xc0; let m = l + (v[1] & 0x3f); ([l, l, l, 255], [m, m, m, 255]) }
        4 => ([v[0], v[0], v[0], v[2]], [v[1], v[1], v[1], v[3]]),
        5 => { shift(v, 2); let m = v[0] + v[1]; ([v[0], v[0], v[0], v[2]], [m, m, m, v[2] + v[3]]) }
        6 | 10 => { let (a, b) = if mode == 6 { (255, 255) } else { (v[4], v[5]) }; ([v[0] * v[3] >> 8, v[1] * v[3] >> 8, v[2] * v[3] >> 8, a], [v[0], v[1], v[2], b]) }
        8 | 12 => { let (p, q) = if mode == 8 { (255, 255) } else { (v[6], v[7]) }; let (a, b) = ([v[0], v[2], v[4], p], [v[1], v[3], v[5], q]); if v[1] + v[3] + v[5] >= v[0] + v[2] + v[4] { (a, b) } else { (blue(b), blue(a)) } }
        9 | 13 => {
            shift(v, if mode == 9 { 3 } else { 4 });
            let (p, q) = if mode == 9 { (255, 0) } else { (v[6], v[7]) };
            let (a, b) = ([v[0], v[2], v[4], p], [v[0] + v[1], v[2] + v[3], v[4] + v[5], p + q]);
            if v[1] + v[3] + v[5] >= 0 { (a, b) } else { (blue(b), blue(a)) }
        }
        _ => return None,
    };
    Some((a.map(|x| x.clamp(0, 255)), b.map(|x| x.clamp(0, 255))))
}
const BAD: [u8; 4] = [255, 0, 255, 255];
/// One block: `bw` x `bh` pixels, line after line
pub fn block(d: &[u8; 16], bw: usize, bh: usize, srgb: bool, out: &mut [[u8; 4]]) { if plain(u128::from_le_bytes(*d), bw, bh, srgb, out).is_none() { out[..bw * bh].fill(BAD); } }
fn plain(d: u128, bw: usize, bh: usize, srgb: bool, out: &mut [[u8; 4]]) -> Option<()> {
    let g = |at: u32, n: u32| (d >> at) as u32 & ((1 << n) - 1);
    let m = g(0, 11);
    if m & 0x1ff == 0x1fc {
        // one colour for all of it
        let e = [g(12, 13), g(25, 13), g(38, 13), g(51, 13)];
        if m & 0x200 != 0 || e != [0x1fff; 4] && (e[0] >= e[1] || e[2] >= e[3]) { return None; }
        out[..bw * bh].fill(std::array::from_fn(|k| (d >> (72 + k * 16)) as u8));
        return Some(());
    }
    // the grid of weights: its size, its range
    let (a, b) = (m >> 5 & 3, m >> 7 & 3);
    let (mut two, mut high) = (m >> 10 & 1, m >> 9 & 1);
    let (w, h, r) = if m & 3 != 0 {
        let r = m >> 4 & 1 | (m & 3) << 1;
        match m >> 2 & 3 { 0 => (b + 4, a + 2, r), 1 => (b + 8, a + 2, r), 2 => (a + 2, b + 8, r), _ if b & 2 == 0 => (a + 2, (b & 1) + 6, r), _ => ((b & 1) + 2, a + 2, r) }
    } else {
        if m >> 2 & 3 == 0 { return None; }
        let r = m >> 4 & 1 | (m >> 2 & 3) << 1;
        match b { 0 => (12, a + 2, r), 1 => (a + 2, 12, r), 2 => { two = 0; high = 0; (a + 6, (m >> 9 & 3) + 6, r) } _ => match a { 0 => (6, 10, r), 1 => (10, 6, r), _ => return None } }
    };
    if r < 2 { return None; }
    let r = (r as usize - 2) + if high != 0 { 6 } else { 0 };
    let (w, h, two) = (w as usize, h as usize, two as usize);
    let n = w * h * (two + 1);
    let used = bits(r, n as u32);
    if w > bw || h > bh || n > 64 || !(24..=96).contains(&used) { return None; }
    let np = g(11, 2) + 1;
    if np == 4 && two == 1 { return None; }
    // how colours are written down in each part
    let mut top = 128 - used;
    let (mut modes, from) = ([g(13, 4); 4], if np == 1 { 17 } else { 29 });
    if np > 1 {
        let c = g(23, 6);
        if c & 3 == 0 { modes = [c >> 2; 4]; } else {
            let more = 3 * np - 4;
            top -= more;
            let c = c | g(top, more) << 6;
            for i in 0..np { modes[i as usize] = ((c & 3) - 1 + (c >> (2 + i) & 1)) << 2 | c >> (2 + np + 2 * i) & 3; }
        }
    }
    let mut pick = 4;
    if two == 1 { top -= 2; pick = g(top, 2) as usize; }
    let nv: u32 = modes[..np as usize].iter().map(|m| ((m >> 2) + 1) * 2).sum();
    if nv > 18 || top < from { return None; }
    let room = top - from;
    // as fine as there is room for
    let cr = (4..21).rev().find(|r| bits(*r, nv) <= room)?;
    let mut raw = [(0u8, 0u8); 64];
    numbers(d >> from, cr, nv as usize, &mut raw);
    let mut v: [i32; 24] = [0; 24];
    for (o, r) in v.iter_mut().zip(&raw[..nv as usize]) { *o = part(cr, *r); }
    // a part whose colours are not for us does not spoil the others
    let mut e = [None; 4];
    let mut at = 0;
    for i in 0..np as usize { let n = ((modes[i] >> 2) as usize + 1) * 2; e[i] = ends(modes[i], &mut v[at..at + n]); at += n; }
    // weights come from the other end, back to front
    numbers(d.reverse_bits(), r, n, &mut raw);
    let mut ws = [0u32; 64 + 26];
    for (o, r_) in ws.iter_mut().zip(&raw[..n]) { *o = weight(r, *r_); }
    let (ds, dt) = ((1024 + bw / 2) / (bw - 1), (1024 + bh / 2) / (bh - 1));
    let seed = g(13, 10);
    for y in 0..bh { for x in 0..bw {
        let (gs, gt) = ((ds * x * (w - 1) + 32) >> 6, (dt * y * (h - 1) + 32) >> 6);
        let (js, fs, jt, ft) = (gs >> 4, gs & 15, gt >> 4, gt & 15);
        let w11 = (fs * ft + 8) >> 4;
        let k = [16 + w11 - fs - ft, fs - w11, ft - w11, w11].map(|v| v as u32);
        let v0 = js + jt * w;
        let blend = |p: usize| { let g = |i: usize| ws[(i * (two + 1) + p).min(ws.len() - 1)]; (g(v0) * k[0] + g(v0 + 1) * k[1] + g(v0 + w) * k[2] + g(v0 + w + 1) * k[3] + 8) >> 4 };
        let one = blend(0);
        let other = if two == 1 { blend(1) } else { one };
        let Some((a, b)) = &e[if np == 1 { 0 } else { region(seed, x as u32, y as u32, np, bw * bh < 31) }] else { out[y * bw + x] = BAD; continue };
        let c = |v: i32| if srgb { (v as u32) << 8 | 0x80 } else { v as u32 * 257 };
        out[y * bw + x] = std::array::from_fn(|i| { let t = if i == pick { other } else { one }; ((c(a[i]) * (64 - t) + c(b[i]) * t + 32) >> 14) as u8 });
    } }
    Some(())
}
/// A whole picture
pub fn picture(f: u32, w: usize, h: usize, d: &[u8]) -> Option<Vec<u8>> {
    let (bw, bh, srgb) = shape(f)?;
    if d.len() < size(f, w, h) { return None; }
    let mut o = vec![0u8; w * h * 4];
    let line = w.div_ceil(bw) * 16;
    // rows of blocks for as many threads as there are processors, if it is worth the while
    let n = if w * h < 1 << 16 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) };
    let rows = h.div_ceil(bh);
    let some = rows.div_ceil(n).max(1);
    let job = |o: &mut [u8], d: &[u8]| {
        let mut px = [[0u8; 4]; 144];
        for (o, d) in o.chunks_mut(w * 4 * bh).zip(d.chunks(line)) {
            for (bx, b) in d.chunks_exact(16).enumerate() {
                block(b.try_into().unwrap(), bw, bh, srgb, &mut px);
                let n = bw.min(w - bx * bw);
                for (y, l) in o.chunks_mut(w * 4).enumerate() { for x in 0..n { l[(bx * bw + x) * 4..][..4].copy_from_slice(&px[y * bw + x]); } }
            }
        }
    };
    // these threads are gone again in a moment, and the host does not know them: a page that has to be brought first comes here (see hands.rs, `hello`)
    if n > 1 { for p in d.chunks(4096) { std::hint::black_box(p[0]); } std::hint::black_box(d[d.len() - 1]); }
    if n == 1 { job(&mut o, d); } else { std::thread::scope(|s| for (o, d) in o.chunks_mut(w * 4 * bh * some).zip(d.chunks(line * some)) { s.spawn(move || job(o, d)); }); }
    Some(o)
}
