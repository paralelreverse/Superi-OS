//! The inner loops as anybody would write them, for processors without the instructions of `wide`.
use super::*;

pub fn full(d: &mut [i16], s: &[u8], o: usize, st: usize, w: usize, h: usize) { for y in 0..h { for x in 0..w { d[y * 64 + x] = (s[o + y * st + x] as i16) << 6; } } }
pub fn across<const N: usize>(d: &mut [i16], s: &[u8], o: usize, st: usize, w: usize, h: usize, k: &[i16; N]) {
    for y in 0..h { let s = &s[o + y * st + 1 - N / 2..][..w + N - 1]; let d = &mut d[y * 64..][..w]; for x in 0..w { let mut v = 0; for i in 0..N { v += s[x + i] as i16 * k[i]; } d[x] = v; } }
}
pub fn down<const N: usize>(d: &mut [i16], s: &[u8], o: usize, st: usize, w: usize, h: usize, k: &[i16; N]) {
    for y in 0..h { let d = &mut d[y * 64..][..w]; d.fill(0); for i in 0..N { let s = &s[o + (y + i) * st - (N / 2 - 1) * st..][..w]; for x in 0..w { d[x] += s[x] as i16 * k[i]; } } }
}
pub fn down16<const N: usize>(d: &mut [i16], t: &[i16; 64 * 72], w: usize, h: usize, k: &[i16; N]) {
    for y in 0..h { for x in 0..w { let mut v = 0; for i in 0..N { v += t[(y + i) * 64 + x] as i32 * k[i] as i32; } d[y * 64 + x] = (v >> 6) as i16; } }
}
pub fn put(d: &mut [u8], st: usize, a: &Way14, w: usize, h: usize) { for y in 0..h { let (d, a) = (&mut d[y * st..][..w], &a[y * 64..][..w]); for x in 0..w { d[x] = clip((a[x] as i32 + 32) >> 6); } } }
pub fn mean(d: &mut [u8], st: usize, a: &Way14, b: &Way14, w: usize, h: usize) { for y in 0..h { let (d, a, b) = (&mut d[y * st..][..w], &a[y * 64..][..w], &b[y * 64..][..w]); for x in 0..w { d[x] = clip((a[x] as i32 + b[x] as i32 + 64) >> 7); } } }

/// Transform `cols` columns, of which `rows` lines are not zero. The result is turned: a line for each column.
pub fn pass(s: &[i16; 1024], d: &mut [i16; 1024], n: usize, cols: usize, rows: usize, shift: u32) {
    let step = 32 / n;
    for x in 0..cols {
        let mut v = [0i32; 32];
        for y in 0..rows {
            let c = s[y * n + x] as i32;
            if c == 0 { continue; }
            let m = &DCT[y * step];
            // the second half mirrors the first one
            for i in 0..n / 2 { let t = c * m[i] as i32; v[i] += t; v[n - 1 - i] += if y & 1 == 0 { t } else { -t }; }
        }
        for i in 0..n { d[x * n + i] = ((v[i] + (1 << (shift - 1))) >> shift).clamp(-32768, 32767) as i16; }
    }
}
pub fn four(s: &[i16; 16], d: &mut [i16; 16], m: &M4, shift: i32) {
    for x in 0..4 { for i in 0..4 { let v: i32 = (0..4).map(|y| s[y * 4 + x] as i32 * m[y][i] as i32).sum(); d[x * 4 + i] = ((v + (1 << (shift - 1))) >> shift).clamp(-32768, 32767) as i16; } }
}
pub fn plus(d: &mut [u8], st: usize, r: &[i16; 1024], n: usize) { for y in 0..n { let (d, r) = (&mut d[y * st..][..n], &r[y * n..][..n]); for x in 0..n { d[x] = clip(d[x] as i32 + r[x] as i32); } } }
pub fn level(d: &mut [u8], st: usize, n: usize, v: i16) { for y in 0..n { for p in &mut d[y * st..][..n] { *p = clip(*p as i32 + v as i32); } } }
pub fn turn(d: &mut [u8], st: usize, t: &[u8; 1024], n: usize) { for y in 0..n { for x in 0..n { d[y * st + x] = t[x * n + y]; } } }
pub fn blend(d: &mut [u8], s: &[u8], f: u32, n: usize) { for x in 0..n { d[x] = (((32 - f) * s[x] as u32 + f * s[x + 1] as u32 + 16) >> 5) as u8; } }

/// The second filter, by shape: how a sample stands to its two neighbours `a` and `b` says which number is added to it.
pub fn edge(d: &mut [u8], s: &[u8], a: &[u8], b: &[u8], off: &[i8; 4]) {
    let t = [off[0], off[1], 0, off[2], off[3]];
    let n = d.len();
    let (s, a, b) = (&s[..n], &a[..n], &b[..n]);
    for i in 0..n { let k = 2 + (s[i] as i32 - a[i] as i32).signum() + (s[i] as i32 - b[i] as i32).signum(); d[i] = clip(s[i] as i32 + t[k as usize] as i32); }
}
/// The same, by brightness: four of 32 steps from `from` on
pub fn band(d: &mut [u8], s: &[u8], from: u8, off: &[i8; 4]) {
    let n = d.len();
    for (d, s) in d.iter_mut().zip(&s[..n]) { let k = (s >> 3).wrapping_sub(from) & 31; *d = clip(*s as i32 + if k < 4 { off[k as usize] as i32 } else { 0 }); }
}
