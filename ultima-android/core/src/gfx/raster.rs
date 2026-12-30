// Parts follow font-rs (Apache-2.0), see NOTICE
//! Exact-area scanline coverage. Working memory is one row, however large
//! the shape is.
use super::geom::*;

/// Nobody has a screen that is wider than this. (A bitmap may be)
const FAR: f32 = 8192.;
/// `k`: how far to the right with each line
struct Edge { x0: f32, y0: f32, x1: f32, y1: f32, dir: f32, k: f32 }
/// What `fill` works with. It stays from shape to shape, until the picture is done
#[derive(Default)]
struct Work { es: Vec<Edge>, order: Vec<u64>, acc: Vec<f32>, cov: Vec<u8>, act: Vec<usize>, at: Vec<(usize, usize)> }
thread_local! { static WORK: std::cell::RefCell<Work> = Default::default(); }
/// The picture is done.
pub fn still() { WORK.with(|w| *w.borrow_mut() = Work::default()); }

/// A number that is larger when `y` is, as `total_cmp` has it
fn height(y: f32) -> u32 { let v = y.to_bits(); if v >> 31 != 0 { !v } else { v | 1 << 31 } }
/// Call `f(y, x, coverage)` for each non-empty row of the filled polygons.
pub fn fill(polys: &[(Vec<(f32, f32)>, bool)], even_odd: bool, clip: &IRect, f: &mut dyn FnMut(i32, i32, &[u8])) {
    if clip.empty() { return; }
    let mut w = WORK.with(|w| std::mem::take(&mut *w.borrow_mut()));
    fill_(polys, even_odd, clip, f, &mut w);
    WORK.with(|k| *k.borrow_mut() = w);
}
fn fill_(polys: &[(Vec<(f32, f32)>, bool)], even_odd: bool, clip: &IRect, f: &mut dyn FnMut(i32, i32, &[u8]), work: &mut Work) {
    let Work { es, order, acc, cov, act, at } = work;
    let (cl, ct, cr, cb) = (clip.l as f32, clip.t as f32, clip.r as f32, clip.b as f32);
    es.clear();
    let (mut minx, mut maxx, mut miny, mut maxy) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for (p, _) in polys {
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            if a.1 == b.1 || !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) { continue; }
            let (a, b, dir) = if a.1 < b.1 { (a, b, 1.) } else { (b, a, -1.) };
            minx = minx.min(a.0.min(b.0)); maxx = maxx.max(a.0.max(b.0));
            if b.1 <= ct || a.1 >= cb { continue; }
            // so flat that nobody sees it: its slope may be more than a number can hold
            if b.1 - a.1 < 1e-18 { continue; }
            miny = miny.min(a.1); maxy = maxy.max(b.1);
            es.push(Edge { x0: a.0, y0: a.1, x1: b.0, y1: b.1, dir, k: (b.0 - a.0) / (b.1 - a.1) });
        }
    }
    if es.is_empty() || minx >= cr || maxx <= cl { return; }
    // from the top down, and those that begin at the same height as they came: numbers that sort like these floats, each with its place
    order.clear();
    order.extend(es.iter().enumerate().map(|(i, e)| { (height(e.y0) as u64) << 32 | i as u64 }));
    order.sort_unstable();
    let edge = |k: usize| order[k] as u32 as usize;
    let left = minx.max(-FAR).floor() as i32;
    let right = (maxx.min(FAR.max(cr)).ceil() as i32).max(left + 1);
    if right <= clip.l || left >= clip.r { return; }
    let w = (right - left) as usize;
    // every line leaves `acc` as it was: all zero
    acc.clear();
    acc.resize(w + 3, 0.);
    cov.clear();
    cov.resize(w, 0);
    act.clear();
    // `at`: the parts of a line where an edge is; between them nothing changes
    let mut next = 0;
    // the last line was one that all its edges went through from top to bottom, straight down: as long as they are the same ones, so is the line. (first and last place)
    let mut again: Option<(usize, usize)> = None;
    let lf = left as f32;
    let wf = w as f32;
    let of = |s: f32| -> u8 { let c = if even_odd { let t = s.abs() % 2.; if t > 1. { 2. - t } else { t } } else { s.abs().min(1.) }; (c * 255. + 0.5) as u8 };
    for y in miny.max(ct).floor() as i32..maxy.min(cb).ceil() as i32 {
        let (yt, yb) = (y as f32, y as f32 + 1.);
        let (was, from) = (act.len(), next);
        while next < es.len() && es[edge(next)].y0 < yb { act.push(edge(next)); next += 1; }
        act.retain(|&i| es[i].y1 > yt);
        if act.is_empty() { again = None; continue; }
        let mut straight = true;
        for &i in act.iter() { let e = &es[i]; straight &= e.x0 == e.x1 && e.y0 <= yt && e.y1 >= yb; }
        if let (Some((first, last)), true) = (again, straight && next == from && act.len() == was) { if first <= last { f(y, left + first as i32, &cov[first..=last]); } continue; }
        again = None;
        at.clear();
        for &i in act.iter() {
            let e = &es[i];
            let k = e.k;
            let (a, b) = (e.y0.max(yt), e.y1.min(yb));
            let xa = e.x0 + (a - e.y0) * k - lf;
            let xb = e.x0 + (b - e.y0) * k - lf;
            let (mut lo, mut hi) = (w, 0usize);
            seg(acc, xa, xb, (b - a) * e.dir, wf, &mut lo, &mut hi);
            if lo < w || hi > 0 { at.push((lo, hi.max(lo) + 1)); }
        }
        // where there are many of them close together, looking at everything is quicker than sorting
        if at.len() > 1 {
            let all = at.iter().fold((w, 0), |a, b| (a.0.min(b.0), a.1.max(b.1)));
            if at.len() > 24 || at.len() > 3 && all.1 - all.0 < 12 * at.len() { at.clear(); at.push(all); } else { for k in 1..at.len() { let mut j = k; while j > 0 && at[j - 1] > at[j] { at.swap(j - 1, j); j -= 1; } } }
        }
        let mut s = 0f32;
        let (mut first, mut last) = (usize::MAX, 0);
        let (mut x, mut k) = (0, 0);
        while k < at.len() {
            let (a, mut b) = at[k];
            k += 1;
            while k < at.len() && at[k].0 <= b { b = b.max(at[k].1); k += 1; }
            let (a, b) = (a.min(w), b.min(w));
            if a > x { let c = of(s); cov[x..a].fill(c); if c != 0 { first = first.min(x); last = a - 1; } }
            if a < b {
                for (o, v) in cov[a..b].iter_mut().zip(&mut acc[a..b]) { s += std::mem::take(v); *o = of(s); }
                if first == usize::MAX { if let Some(k) = cov[a..b].iter().position(|c| *c != 0) { first = a + k; } }
                if let Some(k) = cov[a..b].iter().rposition(|c| *c != 0) { last = a + k; }
            }
            x = x.max(b);
        }
        if x < w { let c = of(s); if c != 0 { cov[x..].fill(c); first = first.min(x); last = w - 1; } }
        for v in &mut acc[w..w + 3] { *v = 0.; }
        if first == usize::MAX { if straight { again = Some((1, 0)); } } else {
            let l = (clip.l - left).max(0) as usize;
            let first = first.max(l);
            let last = last.min((clip.r - left) as usize - 1);
            if straight { again = Some((first, last)); }
            if first <= last { f(y, left + first as i32, &cov[first..=last]); }
        }
    }
}
/// The same without soft edges: a place belongs to a shape when its middle does. Neighbours that share an edge
/// leave nothing free between them, and nothing is drawn twice.
pub fn fill_hard(polys: &[(Vec<(f32, f32)>, bool)], even_odd: bool, clip: &IRect, f: &mut dyn FnMut(i32, i32, &[u8])) {
    if clip.empty() { return; }
    let mut es: Vec<Edge> = Vec::new();
    for (p, _) in polys {
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            if a.1 == b.1 || !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) { continue; }
            let (a, b, dir) = if a.1 < b.1 { (a, b, 1.) } else { (b, a, -1.) };
            if b.1 > clip.t as f32 && a.1 < clip.b as f32 { es.push(Edge { x0: a.0, y0: a.1, x1: b.0, y1: b.1, dir, k: (b.0 - a.0) / (b.1 - a.1) }); }
        }
    }
    if es.is_empty() { return; }
    es.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let full = vec![255u8; clip.w() as usize];
    let mut act: Vec<usize> = Vec::new();
    let mut at: Vec<(f32, i32)> = Vec::new();
    let mut next = 0;
    for y in clip.t.max(es[0].y0.floor() as i32)..clip.b {
        let m = y as f32 + 0.5;
        while next < es.len() && es[next].y0 <= m { act.push(next); next += 1; }
        act.retain(|&i| es[i].y1 > m);
        if act.is_empty() { if next == es.len() { break; } continue; }
        at.clear();
        for &i in &act { let e = &es[i]; at.push((e.x0 + (m - e.y0) * e.k, e.dir as i32)); }
        at.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let (mut s, mut from) = (0, 0.);
        for &(x, d) in &at {
            let was = if even_odd { s & 1 != 0 } else { s != 0 };
            s += d;
            let is = if even_odd { s & 1 != 0 } else { s != 0 };
            if is && !was { from = x; }
            if was && !is {
                let (l, r) = (((from - 0.5).ceil() as i32).max(clip.l), ((x - 0.5).ceil() as i32).min(clip.r));
                if l < r { f(y, l, &full[..(r - l) as usize]); }
            }
        }
    }
}
#[inline]
fn seg(a: &mut [f32], xa: f32, xb: f32, d: f32, w: f32, lo: &mut usize, hi: &mut usize) {
    let (x0, x1) = if xa < xb { (xa, xb) } else { (xb, xa) };
    if x1 <= 0. { a[0] += d; *lo = 0; return; }
    if x0 >= w { return; }
    if x0 < 0. || x1 > w {
        // split at the borders of the row
        let l = x1 - x0;
        let (c0, c1) = (x0.max(0.), x1.min(w));
        if x0 < 0. { a[0] += d * (-x0 / l); *lo = 0; }
        if c1 > c0 { seg(a, c0, c1, d * (c1 - c0) / l, w, lo, hi); }
        return;
    }
    let xf = x0.floor();
    let i = xf as usize;
    let xc = x1.ceil();
    let j = xc as usize;
    *lo = (*lo).min(i);
    *hi = (*hi).max(j + 1);
    if j <= i + 1 {
        let m = 0.5 * (x0 + x1) - xf;
        a[i] += d - d * m;
        a[i + 1] += d * m;
    } else {
        let s = 1. / (x1 - x0);
        let f0 = x0 - xf;
        let a0 = 0.5 * s * (1. - f0) * (1. - f0);
        let f1 = x1 - xc + 1.;
        let am = 0.5 * s * f1 * f1;
        a[i] += d * a0;
        if j == i + 2 { a[i + 1] += d * (1. - a0 - am); }
        else {
            let a1 = s * (1.5 - f0);
            a[i + 1] += d * (a1 - a0);
            for k in i + 2..j - 1 { a[k] += d * s; }
            let a2 = a1 + (j - i - 3) as f32 * s;
            a[j - 1] += d * (1. - a2 - am);
        }
        a[j] += d * am;
    }
}
/// 8-bit coverage image.
#[derive(Clone, Default)]
pub struct Mask { pub r: IRect, pub d: Vec<u8> }
impl Mask {
    pub fn of(polys: &[(Vec<(f32, f32)>, bool)], even_odd: bool, clip: &IRect) -> Mask {
        let mut b = IRect::default();
        for (p, _) in polys { for q in p { let i = IRect::new(q.0.clamp(-1e7, 1e7).floor() as i32, q.1.clamp(-1e7, 1e7).floor() as i32, q.0.clamp(-1e7, 1e7).ceil() as i32 + 1, q.1.clamp(-1e7, 1e7).ceil() as i32 + 1); b = b.union(&i); } }
        let r = b.sect(clip);
        if r.empty() { return Mask::default(); }
        let w = r.w() as usize;
        let mut d = vec![0u8; w * r.h() as usize];
        fill(polys, even_odd, &r, &mut |y, x, c| { let o = (y - r.t) as usize * w + (x - r.l) as usize; d[o..o + c.len()].copy_from_slice(c); });
        Mask { r, d }
    }
    /// What it leaves uncovered of `c`
    pub fn rest(&self, c: &IRect) -> Mask {
        let w = c.w() as usize;
        let mut d = vec![255u8; w * c.h() as usize];
        for y in self.r.t..self.r.b { for x in self.r.l..self.r.r { d[(y - c.t) as usize * w + (x - c.l) as usize] = 255 - self.at(x, y); } }
        Mask { r: *c, d }
    }
    #[inline]
    pub fn at(&self, x: i32, y: i32) -> u8 { if x < self.r.l || x >= self.r.r || y < self.r.t || y >= self.r.b { 0 } else { self.d[(y - self.r.t) as usize * self.r.w() as usize + (x - self.r.l) as usize] } }
}
/// Three box blurs, a close match for a gaussian.
pub fn blur(d: &mut [u8], w: usize, h: usize, sigma: f32) {
    #[cfg(target_arch = "x86_64")]
    if super::wide::have() {
        #[target_feature(enable = "avx2")]
        unsafe fn with(d: &mut [u8], w: usize, h: usize, sigma: f32) { blur_(d, w, h, sigma) }
        return unsafe { with(d, w, h, sigma) };
    }
    blur_(d, w, h, sigma)
}
#[inline(always)]
fn blur_(d: &mut [u8], w: usize, h: usize, sigma: f32) {
    if sigma < 0.3 || w == 0 || h == 0 { return; }
    let r = ((sigma * 1.88 + 0.5) as usize / 2).max(1);
    // divided by the width of the box
    let q = (1u32 << 22) / (2 * r as u32 + 1) + 1;
    let of = |s: u32| (s.wrapping_mul(q) >> 22).min(255) as u8;
    let mut line = vec![0u8; w];
    // lines as they were, for as long as somebody needs them
    let mut old = vec![0u8; w * (r + 1)];
    let mut sum = vec![0u32; w];
    for _ in 0..3 {
        for y in 0..h {
            let o = &mut d[y * w..][..w];
            line.copy_from_slice(o);
            let mut s: u32 = line[..r.min(w)].iter().map(|v| *v as u32).sum();
            for i in 0..w {
                if i + r < w { s += line[i + r] as u32; }
                o[i] = of(s);
                if i >= r { s -= line[i - r] as u32; }
            }
        }
        // all columns at once
        sum.fill(0);
        for y in 0..r.min(h) { for (s, v) in sum.iter_mut().zip(&d[y * w..][..w]) { *s += *v as u32; } }
        for y in 0..h {
            if y + r < h { for (s, v) in sum.iter_mut().zip(&d[(y + r) * w..][..w]) { *s += *v as u32; } }
            old[y % (r + 1) * w..][..w].copy_from_slice(&d[y * w..][..w]);
            for (o, s) in d[y * w..][..w].iter_mut().zip(&sum) { *o = of(*s); }
            if y >= r { for (s, v) in sum.iter_mut().zip(&old[(y - r) % (r + 1) * w..][..w]) { *s -= *v as u32; } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A square cut into triangles: every place is drawn once
    #[test]
    fn neighbours() {
        let mut r = 0x2345_6789_abcd_ef01u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 20) as f32 % 640. / 10. };
        let clip = IRect::new(3, 2, 60, 61);
        for _ in 0..200 {
            let (c, k) = ([(0., 0.), (64., 0.), (64., 64.), (0., 64.)], (next(), next()));
            let mut n = vec![0u8; 64 * 64];
            for i in 0..4 { fill_hard(&[(vec![c[i], c[(i + 1) % 4], k], true)], i % 2 == 0, &clip, &mut |y, x, v| for p in 0..v.len() { assert_eq!(v[p], 255); n[y as usize * 64 + x as usize + p] += 1; }); }
            for y in 0..64 { for x in 0..64 { assert_eq!(n[y * 64 + x], (x >= 3 && x < 60 && y >= 2 && y < 61) as u8, "{x},{y} with {k:?}"); } }
        }
    }
    /// How long a shape takes: cargo test --profile quick -p tinydroid-core speed_of_shapes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn speed_of_shapes() {
        let shape = |f: &dyn Fn(&mut Path)| { let mut p = Path::default(); f(&mut p); p };
        let star = |p: &mut Path| { for i in 0..24 { let (s, c) = (i as f32 * 0.2618).sin_cos(); let r = if i % 2 == 0 { 22. } else { 13. }; if i == 0 { p.move_to(25. + r * c, 25. + r * s); } else { p.line_to(25. + r * c, 25. + r * s); } } p.close(); };
        let l = [("round rectangle 460x300", shape(&|p| p.rrect(&Rect::new(10., 10., 470., 310.), &[(12., 12.); 4], true))), ("round line 300x20", shape(&|p| p.rrect(&Rect::new(10.5, 10.5, 310., 30.), &[(4., 4.); 4], true))), ("circle of 40", shape(&|p| p.oval(&Rect::new(3.3, 3.3, 43.3, 43.3), true))), ("ring of 300", shape(&|p| { p.oval(&Rect::new(3.3, 3.3, 303.3, 303.3), true); p.oval(&Rect::new(6.3, 6.3, 300.3, 300.3), false); })), ("star of 24 points", shape(&star)), ("star, stroked", { let q = shape(&star); q.stroke(2., 1, 1, 4., 0.2) }), ("curves", { let mut q = Path::default(); for i in 0..12 { let x = i as f32 * 5.; q.move_to(x, 3.); q.cubic_to(x + 9., 14., x - 7., 25., x + 3.3, 41.); q.line_to(x + 1., 41.); q.close(); } q })];
        for (what, p) in l {
            let f = p.flatten(&Matrix::ID, 0.2);
            let clip = IRect::new(0, 0, 480, 400);
            let (mut best, mut sum) = (f64::MAX, 0usize);
            for _ in 0..30 { let t = std::time::Instant::now(); for _ in 0..60 { fill(&f, false, &clip, &mut |_, _, c| sum += c.len()); } best = best.min(t.elapsed().as_nanos() as f64 / 60e3); }
            println!("{what}, {} edges: {best:.2} us ({})", f.iter().map(|l| l.0.len()).sum::<usize>(), sum / 1800);
        }
    }
    /// A bitmap may be wider than any screen.
    #[test]
    fn far_to_the_right() {
        let m = Mask::of(&[(vec![(8990., 1.), (9010.5, 1.), (9010.5, 5.), (8990., 5.)], true)], false, &IRect::new(0, 0, 10000, 8));
        assert_eq!([m.at(8989, 2), m.at(8990, 2), m.at(9009, 2), m.at(9010, 2)], [0, 255, 255, 128]);
        let m = Mask::of(&[(vec![(10., 1.), (9010., 1.), (9010., 5.), (10., 5.)], true)], false, &IRect::new(0, 0, 10000, 8));
        assert_eq!([m.at(9, 2), m.at(8191, 2), m.at(8192, 2), m.at(9009, 2), m.at(9010, 2)], [0, 255, 255, 255, 0]);
    }
    /// Edges are looked at in the same order as if they were sorted as they are.
    #[test]
    fn heights() {
        let l = [0f32, -0., 1.5, -1.5, 1e-40, -1e-40, 700., -700., f32::MAX, f32::MIN];
        for a in l { for b in l { assert_eq!(height(a).cmp(&height(b)), a.total_cmp(&b), "{a} {b}"); } }
    }
    /// Straight down nothing changes from line to line: that has to be the same as when each line is on its own.
    #[test]
    fn lines_alone() {
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move |n: u64| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r % n };
        for k in 0..300 {
            // steps, some of them between two pixels, a few slanted, some of a second shape
            let mut shape = || { let mut p = vec![]; let (mut x, mut y) = (next(400) as f32 / 10., next(200) as f32 / 10.); for i in 0..4 + next(9) { p.push((x, y)); if next(8) == 0 { x = next(560) as f32 / 8.; } if i % 2 == 0 { x = next(560) as f32 / 8.; } else { y = if next(2) == 0 { next(60) as f32 } else { next(480) as f32 / 8. }; } } (p, true) };
            let l = [shape(), shape()];
            let clip = IRect::new(3, 2, 56, 57);
            for eo in [false, true] {
                let (mut a, mut b) = (vec![], vec![]);
                fill(&l, eo, &clip, &mut |y, x, c| a.push((y, x, c.to_vec())));
                for y in clip.t..clip.b { fill(&l, eo, &IRect::new(clip.l, y, clip.r, y + 1), &mut |y, x, c| b.push((y, x, c.to_vec()))); }
                assert_eq!(a, b, "shape {k}: {l:?}");
            }
        }
    }
    /// Lines with few edges take a short way: it has to end at the same place as the long one.
    #[test]
    fn few_edges() {
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 20) as f32 % 640. / 10. - 4. };
        let clip = IRect::new(0, 0, 56, 56);
        for n in [3usize, 4, 7, 11] { for eo in [false, true] { for _ in 0..30 {
            let p: Vec<(f32, f32)> = (0..n).map(|_| (next(), next())).collect();
            // the same with many edges that enclose nothing
            let mut many = vec![(p.clone(), true)];
            for k in 0..14 { let x = k as f32 * 4. + 0.5; many.push((vec![(x, 0.), (x, 60.), (x, 0.)], true)); }
            let (a, b) = (Mask::of(&[(p, true)], eo, &clip), Mask::of(&many, eo, &clip));
            for y in 0..56 { for x in 0..56 { assert!(a.at(x, y).abs_diff(b.at(x, y)) <= 1, "{x},{y}: {} and {}", a.at(x, y), b.at(x, y)); } }
        } } }
    }
    /// An edge that is hardly higher than nothing has a slope that no number can hold. What it encloses is nothing, and that is what is filled.
    #[test]
    fn no_height() {
        for h in [1e-30f32, 1e-37, 1e-40, 1e-45] { for y in [0f32, 3.] { for (a, b) in [(5f32, 95f32), (95., 5.)] {
            // (only near zero is there a number so close to the next one)
            let p = vec![(a, y), (b, y + h), (b, y + h * 2.), (a, y + h)];
            fill(&[(p, true)], false, &IRect::new(0, 0, 200, 10), &mut |y, x, c| assert!(c.iter().all(|c| *c == 0), "{h} at {y}, {x}: {:?}", c.iter().position(|c| *c != 0)));
            // a triangle with such a corner is still a triangle
            let mut n = [0u32; 10];
            fill(&[(vec![(10., 0.), (110., h), (110., 8.), (10., 8.)], true)], false, &IRect::new(0, 0, 200, 10), &mut |y, x, c| n[y as usize] += c.iter().enumerate().map(|(i, c)| { assert!(*c == 0 || (10..110).contains(&(x + i as i32)), "{h}: line {y}, {}", x + i as i32); *c as u32 }).sum::<u32>());
            assert_eq!(n, std::array::from_fn(|y| if y < 8 { 25500 } else { 0 }), "{h}");
        } } }
    }
}
