//! Everything that makes samples: intra prediction, transforms, interpolation. What takes long is written twice,
//! with vector instructions for x86-64 (`wide`) and as plain loops for all others (`plain`); a test compares them.
use super::tables::*;
use super::Frame;
#[cfg(any(test, not(target_arch = "x86_64")))]
#[path = "plain.rs"]
mod plain;
#[cfg(target_arch = "x86_64")]
#[path = "wide.rs"]
mod wide;
#[cfg(not(target_arch = "x86_64"))]
use plain as fast;
#[cfg(target_arch = "x86_64")]
use wide as fast;
pub use fast::{band, edge};

#[inline(always)] pub fn clip(v: i32) -> u8 { v.clamp(0, 255) as u8 }

// ---- intra prediction ----
/// Predict n x n samples from those around them: `e` has them in one line, from below left over the corner (at 2n) to above right.
pub fn intra(d: &mut [u8], at: usize, st: usize, log: u32, mode: u8, e: &mut [u8; 129], luma: bool, strong: bool) {
    let n = 1usize << log;
    let c = 2 * n;
    // the edge is smoothed, the more the bigger the block and the less it goes straight ahead
    if luma && n > 4 && mode != 1 && (mode as i32 - 26).abs().min((mode as i32 - 10).abs()) > [7, 1, 0][log as usize - 3] {
        let v = |i: usize| e[i] as i32;
        if strong && n == 32 && (v(c) + v(4 * n) - 2 * v(3 * n)).abs() < 8 && (v(c) + v(0) - 2 * v(n)).abs() < 8 {
            let (a, b, m) = (v(0), v(4 * n), v(c));
            for i in 1..64 { e[i] = (((64 - i as i32) * a + i as i32 * m + 32) >> 6) as u8; }
            for i in 1..64 { e[64 + i] = (((64 - i as i32) * m + i as i32 * b + 32) >> 6) as u8; }
        } else {
            let mut o = e[0] as u32;
            for i in 1..4 * n { let m = e[i] as u32; e[i] = ((o + 2 * m + e[i + 1] as u32 + 2) >> 2) as u8; o = m; }
        }
    }
    let e = &*e;
    let thin = luma && n < 32;
    let d = &mut d[at..];
    match mode {
        0 => {
            let (t, l) = (&e[c + 1..c + 2 + n], |y: usize| e[c - 1 - y] as i32);
            let (tr, bl) = (t[n] as i32, l(n));
            for y in 0..n {
                let (l, a, b) = (l(y), n as i32 - 1 - y as i32, y as i32 + 1);
                let r = &mut d[y * st..][..n];
                for x in 0..n { r[x] = (((n - 1 - x) as i32 * l + (x as i32 + 1) * tr + a * t[x] as i32 + b * bl + n as i32) >> (log + 1)) as u8; }
            }
        }
        1 => {
            let s: u32 = e[c - n..c].iter().chain(&e[c + 1..c + 1 + n]).map(|v| *v as u32).sum();
            let v = (s + n as u32) >> (log + 1);
            for y in 0..n { d[y * st..][..n].fill(v as u8); }
            if thin {
                let m = |i: usize| ((e[i] as u32 + 3 * v + 2) >> 2) as u8;
                for i in 1..n { d[i] = m(c + 1 + i); d[i * st] = m(c - 1 - i); }
                d[0] = ((e[c - 1] as u32 + 2 * v + e[c + 1] as u32 + 2) >> 2) as u8;
            }
        }
        _ => {
            // the main edge in one line, and what lies before it taken from the other one. For 2 to 17 that is the left one, and the block is turned.
            let up = mode >= 18;
            let a = ANGLE[mode as usize];
            let mut r = [0u8; 97];
            let m = 32;
            let far = if a < 0 { n } else { 2 * n };
            if up { r[m..m + far + 1].copy_from_slice(&e[c..c + far + 1]); } else { for i in 0..far + 1 { r[m + i] = e[c - i]; } }
            if a < 0 { let inv = INVERSE[mode as usize - 11]; for x in 1..=(n as i32 * -a) >> 5 { let k = ((-x * inv + 128) >> 8) as usize; r[m - x as usize] = if up { e[c - k] } else { e[c + k] }; } }
            let line = |y: usize, o: &mut [u8]| {
                let (i, f) = ((y as i32 + 1) * a >> 5, ((y as i32 + 1) * a & 31) as u32);
                let s = &r[(m as i32 + 1 + i) as usize..][..n + 1 - (f == 0) as usize];
                if f == 0 { o[..n].copy_from_slice(s); } else { fast::blend(o, s, f, n); }
            };
            if up {
                for y in 0..n { line(y, &mut d[y * st..]); }
                if a == 0 && thin { for y in 0..n { d[y * st] = clip(e[c + 1] as i32 + ((e[c - 1 - y] as i32 - e[c] as i32) >> 1)); } }
            } else {
                let mut t = [0u8; 1024];
                for y in 0..n { line(y, &mut t[y * n..]); }
                fast::turn(d, st, &t, n);
                if a == 0 && thin { for x in 0..n { d[x] = clip(e[c - 1] as i32 + ((e[c + 1 + x] as i32 - e[c] as i32) >> 1)); } }
            }
        }
    }
}

// ---- transforms ----
/// How coefficients become samples
#[derive(Clone, Copy, PartialEq)]
pub enum Way { Cosine, Sine, /* they are samples, a little finer */ Skip, /* they are the samples */ Raw }
/// Add a block to the picture; only its first w columns and h rows are not zero. Afterwards it is all zeros.
pub fn add(d: &mut [u8], at: usize, st: usize, log: u32, co: &mut [i16; 1024], w: usize, h: usize, way: Way) {
    let n = 1usize << log;
    let d = &mut d[at..];
    match way {
        Way::Cosine if w == 4 && h == 4 && only(co, n) => {
            let v = ((co[0] as i32 * 64 + 64 >> 7) * 64 + 2048 >> 12) as i16;
            co[0] = 0;
            return fast::level(d, st, n, v);
        }
        Way::Cosine | Way::Sine => {
            let mut t = [0i16; 1024];
            if n == 4 { let m = if way == Way::Sine { &SINE } else { &COSINE }; let mut r = [0i16; 16]; fast::four(co[..16].try_into().unwrap(), &mut r, m, 7); let mut q = [0i16; 16]; fast::four(&r, &mut q, m, 12); t[..16].copy_from_slice(&q); }
            else { let mut r = [0i16; 1024]; fast::pass(co, &mut r, n, w, h, 7); fast::pass(&r, &mut t, n, n, w, 12); }
            fast::plus(d, st, &t, n);
        }
        Way::Skip => { let mut t = [0i16; 1024]; for i in 0..n * n { t[i] = ((co[i] as i32 * 128 + 2048) >> 12) as i16; } fast::plus(d, st, &t, n); }
        Way::Raw => fast::plus(d, st, co, n),
    }
    for y in 0..h { co[y * n..][..w].fill(0); }
}
fn only(co: &[i16; 1024], n: usize) -> bool { co[1] | co[2] | co[3] == 0 && (1..4).all(|y| co[y * n] | co[y * n + 1] | co[y * n + 2] | co[y * n + 3] == 0) }
/// [row][column]
type M4 = [[i16; 4]; 4];
static COSINE: M4 = [[64, 64, 64, 64], [83, 36, -36, -83], [64, -64, -64, 64], [36, -83, 83, -36]];
static SINE: M4 = [[29, 55, 74, 84], [74, 74, 0, -74], [84, -29, -74, 55], [55, -84, 74, -29]];

// ---- interpolation ----
/// Lines of samples on their way are 64 apart; they have six bits more than samples.
pub type Way14 = [i16; 4096];
const WIDE: usize = 96;
/// Copy an area that sticks out of the picture, repeating its border.
fn patch(t: &mut [u8; WIDE * 72], s: &[u8], st: usize, w: i32, h: i32, x: i32, y: i32, bw: usize, bh: usize) {
    let l = (-x).clamp(0, bw as i32) as usize;
    let n = ((w - x).clamp(0, bw as i32) as usize).saturating_sub(l);
    for j in 0..bh {
        let r = &s[(y + j as i32).clamp(0, h - 1) as usize * st..][..w as usize];
        let q = &mut t[j * WIDE..][..bw];
        q[..l].fill(r[0]);
        if n > 0 { q[l..l + n].copy_from_slice(&r[x.max(0) as usize..][..n]); }
        q[l + n..].fill(r[w as usize - 1]);
    }
}
/// Fetch a block of a plane from a reference. `size`: of the picture. The vector is in quarters of a sample of luma, eighths of chroma.
pub fn fetch(d: &mut Way14, f: &Frame, c: usize, size: (i32, i32), x: i32, y: i32, mv: [i16; 2], w: usize, h: usize) {
    let (o, st) = f.plane(c);
    let k = (c > 0) as i32;
    let (sh, side) = (2 + k, if c == 0 { 3 } else { 1 });
    let (px, py) = (x + (mv[0] as i32 >> sh), y + (mv[1] as i32 >> sh));
    let m = (1 << sh) - 1;
    let (fx, fy) = ((mv[0] as i32 & m) as usize, (mv[1] as i32 & m) as usize);
    let (pw, ph) = (size.0 >> k, size.1 >> k);
    let s = &f.px[o..];
    let mut t = std::mem::MaybeUninit::<[u8; WIDE * 72]>::uninit();
    // bytes have no invalid values; the loops below read 16 samples at a time, and what they read too much means nothing
    let t = unsafe { &mut *t.as_mut_ptr() };
    let far = w as i32 + 16;
    let (s, o, st) = if px < side || py < side || px - side + far > pw || py + h as i32 + side + 1 > ph {
        patch(t, s, st, pw, ph, px - side, py - side, w + 2 * side as usize + 1, h + 2 * side as usize + 1);
        (&t[..], side as usize * WIDE + side as usize, WIDE)
    } else { (s, py as usize * st + px as usize, st) };
    if c == 0 { filter::<8>(d, s, o, st, w, h, fx, fy, &LUMA) } else { filter::<4>(d, s, o, st, w, h, fx, fy, &CHROMA) }
}
fn filter<const N: usize>(d: &mut Way14, s: &[u8], o: usize, st: usize, w: usize, h: usize, fx: usize, fy: usize, k: &[[i16; N]]) {
    let b = N / 2 - 1;
    match (fx, fy) {
        (0, 0) => fast::full(d, s, o, st, w, h),
        (_, 0) => fast::across::<N>(d, s, o, st, w, h, &k[fx]),
        (0, _) => fast::down::<N>(d, s, o, st, w, h, &k[fy]),
        _ => {
            let mut t = std::mem::MaybeUninit::<[i16; 64 * 72]>::uninit();
            let t = unsafe { &mut *t.as_mut_ptr() };
            fast::across::<N>(t, s, o - b * st, st, w, h + N - 1, &k[fx]);
            fast::down16::<N>(d, t, w, h, &k[fy]);
        }
    }
}
/// Whole samples from inside of the picture need no detour. False: this is something else.
pub fn copy(d: &mut [u8], at: usize, f: &Frame, c: usize, size: (i32, i32), x: i32, y: i32, mv: [i16; 2], w: usize, h: usize) -> bool {
    let k = (c > 0) as i32;
    let m = (4 << k) - 1;
    if (mv[0] as i32 | mv[1] as i32) & m != 0 { return false; }
    let (px, py) = (x + (mv[0] as i32 >> (2 + k)), y + (mv[1] as i32 >> (2 + k)));
    if px < 0 || py < 0 || px + w as i32 > size.0 >> k || py + h as i32 > size.1 >> k { return false; }
    let (o, st) = f.plane(c);
    let o = o + py as usize * st + px as usize;
    for r in 0..h { d[at + r * st..][..w].copy_from_slice(&f.px[o + r * st..][..w]); }
    true
}
pub fn put(d: &mut [u8], st: usize, a: &Way14, w: usize, h: usize) { fast::put(d, st, a, w, h) }
pub fn mean(d: &mut [u8], st: usize, a: &Way14, b: &Way14, w: usize, h: usize) { fast::mean(d, st, a, b, w, h) }
/// `log` is at least 6
pub fn weigh(d: &mut [u8], st: usize, a: &Way14, w: usize, h: usize, log: u32, k: i32, off: i32) {
    for y in 0..h { let (d, a) = (&mut d[y * st..][..w], &a[y * 64..][..w]); for x in 0..w { d[x] = clip(((a[x] as i32 * k + (1 << (log - 1))) >> log) + off); } }
}
pub fn weigh2(d: &mut [u8], st: usize, a: &Way14, b: &Way14, w: usize, h: usize, log: u32, k: [i32; 2], off: i32) {
    for y in 0..h { let (d, a, b) = (&mut d[y * st..][..w], &a[y * 64..][..w], &b[y * 64..][..w]); for x in 0..w { d[x] = clip((a[x] as i32 * k[0] + b[x] as i32 * k[1] + ((off + 1) << log)) >> (log + 1)); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Dice(u64);
    impl Dice { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 } fn below(&mut self, n: usize) -> usize { (self.next() >> 8) as usize % n } }
    /// Both ways to do the same thing have to agree on everything, the greatest numbers included.
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn h265_plain_and_wide() {
        let mut r = Dice(88172645463325252);
        for round in 0..3000 {
            let far = round % 3 == 0;
            let s: Vec<u8> = (0..96 * 90).map(|_| if far { if r.next() & 1024 != 0 { 255 } else { 0 } } else { r.next() as u8 }).collect();
            let (w, h) = ([2, 4, 6, 8, 12, 16, 24, 32, 48, 64][r.below(10)], [4, 8, 16, 64][r.below(4)]);
            let (mut a, mut b) = ([0i16; 4608], [0i16; 4608]);
            let same = |a: &[i16], b: &[i16], what: &str| for y in 0..h { assert_eq!(a[y * 64..][..w], b[y * 64..][..w], "{what} {w}x{h} line {y}"); };
            let (l, c) = (&LUMA[r.below(4)], &CHROMA[r.below(8)]);
            let o = 5 * 96 + 5;
            plain::full(&mut a, &s, o, 96, w, h); wide::full(&mut b, &s, o, 96, w, h); same(&a, &b, "full");
            plain::across(&mut a, &s, o, 96, w, h, l); wide::across(&mut b, &s, o, 96, w, h, l); same(&a, &b, "across");
            plain::across(&mut a, &s, o, 96, w, h, c); wide::across(&mut b, &s, o, 96, w, h, c); same(&a, &b, "across, chroma");
            plain::down(&mut a, &s, o, 96, w, h, l); wide::down(&mut b, &s, o, 96, w, h, l); same(&a, &b, "down");
            plain::down(&mut a, &s, o, 96, w, h, c); wide::down(&mut b, &s, o, 96, w, h, c); same(&a, &b, "down, chroma");
            let t: Vec<i16> = (0..64 * 72).map(|_| (r.next() as i16).clamp(-6000, 22440)).collect();
            plain::down16(&mut a, t[..].try_into().unwrap(), w, h, l); wide::down16(&mut b, t[..].try_into().unwrap(), w, h, l); same(&a, &b, "down, second");
            plain::down16(&mut a, t[..].try_into().unwrap(), w, h, c); wide::down16(&mut b, t[..].try_into().unwrap(), w, h, c); same(&a, &b, "down, second, chroma");
            let (mut d, mut e) = (s.clone(), s.clone());
            let (t0, t1): (&Way14, &Way14) = (t[..4096].try_into().unwrap(), t[512..].try_into().unwrap());
            plain::put(&mut d, 96, t0, w, h); wide::put(&mut e, 96, t0, w, h); assert!(d == e, "put {w}");
            plain::mean(&mut d, 96, t0, t1, w, h); wide::mean(&mut e, 96, t0, t1, w, h); assert!(d == e, "mean {w}");
            let n = [4, 8, 16, 32][r.below(4)];
            let (cw, ch) = (4 + 4 * r.below(n / 4), 4 + 4 * r.below(n / 4));
            let mut co = [0i16; 1024];
            for y in 0..ch { for x in 0..cw { co[y * n + x] = if far { if r.next() & 64 != 0 { 32767 } else { -32768 } } else { r.next() as i16 >> r.below(12) }; } }
            let (mut a, mut b) = ([0i16; 1024], [0i16; 1024]);
            if n > 4 { for (cols, rows, sh) in [(cw, ch, 7), (n, ch, 12)] { a.fill(0); b.fill(0); plain::pass(&co, &mut a, n, cols, rows, sh); wide::pass(&co, &mut b, n, cols, rows, sh); assert!(a == b, "transform {n}, {cols} x {rows}"); } }
            else { for m in [&COSINE, &SINE] { let q: &[i16; 16] = co[..16].try_into().unwrap(); let (mut a, mut b) = ([0; 16], [0; 16]); plain::four(q, &mut a, m, 7); wide::four(q, &mut b, m, 7); assert_eq!(a, b); } }
            plain::plus(&mut d, 96, &co, n); wide::plus(&mut e, 96, &co, n); assert!(d == e, "plus {n}");
            plain::level(&mut d, 96, n, co[0]); wide::level(&mut e, 96, n, co[0]); assert!(d == e, "level {n}");
            let q: [u8; 1024] = s[..1024].try_into().unwrap();
            plain::turn(&mut d, 96, &q, n); wide::turn(&mut e, 96, &q, n); assert!(d == e, "turn {n}");
            let f = 1 + r.below(31) as u32;
            plain::blend(&mut d, &s[100..], f, n); wide::blend(&mut e, &s[100..], f, n); assert!(d == e, "blend {n}");
            let off = std::array::from_fn(|_| r.below(15) as i8 - 7);
            let l = 1 + r.below(64);
            plain::edge(&mut d[..l], &s[1..], &s[100..], &s[200..], &off); wide::edge(&mut e[..l], &s[1..], &s[100..], &s[200..], &off); assert!(d == e, "edge {l}");
            let k = r.below(32) as u8;
            plain::band(&mut d[..l], &s[1..], k, &off); wide::band(&mut e[..l], &s[1..], k, &off); assert!(d == e, "band {l}");
        }
    }
}
