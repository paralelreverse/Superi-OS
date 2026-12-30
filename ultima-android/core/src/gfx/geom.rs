// Parts follow Skia (BSD-3-Clause), see NOTICE
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub l: f32, pub t: f32, pub r: f32, pub b: f32 }
impl Rect {
    pub const fn new(l: f32, t: f32, r: f32, b: f32) -> Rect { Rect { l, t, r, b } }
    pub fn w(&self) -> f32 { self.r - self.l }
    pub fn h(&self) -> f32 { self.b - self.t }
    pub fn empty(&self) -> bool { !(self.l < self.r && self.t < self.b) }
    pub fn sect(&self, o: &Rect) -> Rect { Rect::new(self.l.max(o.l), self.t.max(o.t), self.r.min(o.r), self.b.min(o.b)) }
    pub fn union(&self, o: &Rect) -> Rect { if self.empty() { *o } else if o.empty() { *self } else { Rect::new(self.l.min(o.l), self.t.min(o.t), self.r.max(o.r), self.b.max(o.b)) } }
    pub fn grow(&self, d: f32) -> Rect { Rect::new(self.l - d, self.t - d, self.r + d, self.b + d) }
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct IRect { pub l: i32, pub t: i32, pub r: i32, pub b: i32 }
impl IRect {
    pub const fn new(l: i32, t: i32, r: i32, b: i32) -> IRect { IRect { l, t, r, b } }
    pub fn empty(&self) -> bool { self.l >= self.r || self.t >= self.b }
    pub fn w(&self) -> i32 { self.r - self.l }
    pub fn h(&self) -> i32 { self.b - self.t }
    pub fn sect(&self, o: &IRect) -> IRect { IRect::new(self.l.max(o.l), self.t.max(o.t), self.r.min(o.r), self.b.min(o.b)) }
    pub fn union(&self, o: &IRect) -> IRect { if self.empty() { *o } else if o.empty() { *self } else { IRect::new(self.l.min(o.l), self.t.min(o.t), self.r.max(o.r), self.b.max(o.b)) } }
    pub fn of(r: &Rect) -> IRect { let c = |v: f32| v.clamp(-1e8, 1e8); IRect::new(c(r.l).floor() as i32, c(r.t).floor() as i32, c(r.r).ceil() as i32, c(r.b).ceil() as i32) }
    pub fn f(&self) -> Rect { Rect::new(self.l as f32, self.t as f32, self.r as f32, self.b as f32) }
}

/// Row major: scaleX skewX transX / skewY scaleY transY / persp0 persp1 persp2
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 9]);
impl Default for Matrix { fn default() -> Self { Matrix::ID } }
impl Matrix {
    pub const ID: Matrix = Matrix([1., 0., 0., 0., 1., 0., 0., 0., 1.]);
    pub fn translate(x: f32, y: f32) -> Matrix { Matrix([1., 0., x, 0., 1., y, 0., 0., 1.]) }
    pub fn scale(x: f32, y: f32) -> Matrix { Matrix([x, 0., 0., 0., y, 0., 0., 0., 1.]) }
    pub fn skew(x: f32, y: f32) -> Matrix { Matrix([1., x, 0., y, 1., 0., 0., 0., 1.]) }
    pub fn rotate(d: f32) -> Matrix {
        let (s, c) = match d.rem_euclid(360.) { 0. => (0., 1.), 90. => (1., 0.), 180. => (0., -1.), 270. => (-1., 0.), d => (d * PI / 180.).sin_cos() };
        Matrix([c, -s, 0., s, c, 0., 0., 0., 1.])
    }
    pub fn about(self, x: f32, y: f32) -> Matrix { Matrix::translate(x, y).mul(&self).mul(&Matrix::translate(-x, -y)) }
    /// self * o: `o` is applied first.
    pub fn mul(&self, o: &Matrix) -> Matrix {
        let (a, b) = (&self.0, &o.0);
        let mut r = [0.; 9];
        for i in 0..3 { for j in 0..3 { r[i * 3 + j] = a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j]; } }
        Matrix(r)
    }
    #[inline]
    pub fn map(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.0;
        let (u, v) = (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
        if m[6] == 0. && m[7] == 0. && m[8] == 1. { return (u, v); }
        let w = m[6] * x + m[7] * y + m[8];
        if w == 0. { (0., 0.) } else { (u / w, v / w) }
    }
    pub fn map_rect(&self, r: &Rect) -> Rect {
        let p = [self.map(r.l, r.t), self.map(r.r, r.t), self.map(r.r, r.b), self.map(r.l, r.b)];
        p.iter().fold(Rect::new(f32::MAX, f32::MAX, f32::MIN, f32::MIN), |a, p| Rect::new(a.l.min(p.0), a.t.min(p.1), a.r.max(p.0), a.b.max(p.1)))
    }
    pub fn invert(&self) -> Option<Matrix> {
        let m = self.0.map(|v| v as f64);
        let c = |a: usize, b: usize, c: usize, d: usize| m[a] * m[d] - m[b] * m[c];
        let det = m[0] * c(4, 5, 7, 8) - m[1] * c(3, 5, 6, 8) + m[2] * c(3, 4, 6, 7);
        if det == 0. || !det.is_finite() { return None; }
        let i = 1. / det;
        Some(Matrix([c(4, 5, 7, 8), -c(1, 2, 7, 8), c(1, 2, 4, 5), -c(3, 5, 6, 8), c(0, 2, 6, 8), -c(0, 2, 3, 5), c(3, 4, 6, 7), -c(0, 1, 6, 7), c(0, 1, 3, 4)].map(|v| (v * i) as f32)))
    }
    pub fn rect_to_rect(&self) -> bool { self.0[6] == 0. && self.0[7] == 0. && ((self.0[1] == 0. && self.0[3] == 0.) || (self.0[0] == 0. && self.0[4] == 0.)) }
    pub fn axis(&self) -> bool { self.0[1] == 0. && self.0[3] == 0. && self.0[6] == 0. && self.0[7] == 0. }
    pub fn is_translate(&self) -> bool { self.axis() && self.0[0] == 1. && self.0[4] == 1. }
    pub fn mean_scale(&self) -> f32 { (self.0[0] * self.0[4] - self.0[1] * self.0[3]).abs().sqrt() }
}

pub const MOVE: u8 = 0;
pub const LINE: u8 = 1;
pub const QUAD: u8 = 2;
// (3 is what Skia calls a conic; there are none here)
pub const CUBIC: u8 = 4;
pub const CLOSE: u8 = 5;

/// How Skia keeps a path in Android 11 (SkPathRef): androidx.graphics.path, which all of Compose walks along paths with, reads it out of the memory behind Path.mNativePath.
#[repr(C)]
#[derive(Debug)]
struct Ref { count: i32, bounds: [f32; 4], points: u64, room_p: i32, points_n: i32, verbs: u64, room_v: i32, verbs_n: i32, weights: u64, room_w: i32, weights_n: i32, rest: [u64; 4] }
/// Belongs to one path only and is made when native code asks for it
#[derive(Default, Debug)]
struct Face(Option<Box<Ref>>);
impl Clone for Face { fn clone(&self) -> Face { Face(None) } }
/// `face` comes first, as the pointer to the SkPathRef does in an SkPath.
#[repr(C)]
#[derive(Clone, Default, Debug)]
pub struct Path { face: Face, pub v: Vec<u8>, pub p: Vec<(f32, f32)>, pub even_odd: bool, pub inverse: bool, start: (f32, f32) }
impl Path {
    /// Native code is about to look: from now on it finds the points and what they are for, until the path changes.
    pub fn show(&mut self) {
        let b = if self.p.is_empty() { Rect::new(0., 0., 0., 0.) } else { self.bounds() };
        self.face.0 = Some(Box::new(Ref { count: 1, bounds: [b.l, b.t, b.r, b.b], points: self.p.as_ptr() as usize as u64, room_p: self.p.len() as i32, points_n: self.p.len() as i32, verbs: self.v.as_ptr() as usize as u64, room_v: self.v.len() as i32, verbs_n: self.v.len() as i32, weights: 0, room_w: 0, weights_n: 0, rest: [0; 4] }));
    }
    pub fn is_empty(&self) -> bool { self.v.is_empty() }
    pub fn last(&self) -> (f32, f32) { self.p.last().copied().unwrap_or((0., 0.)) }
    pub fn move_to(&mut self, x: f32, y: f32) { if self.v.last() == Some(&MOVE) { *self.p.last_mut().unwrap() = (x, y); } else { self.v.push(MOVE); self.p.push((x, y)); } self.start = (x, y); }
    fn need(&mut self) { match self.v.last() { None => self.move_to(0., 0.), Some(&CLOSE) => { let s = self.start; self.v.push(MOVE); self.p.push(s); } _ => {} } }
    pub fn line_to(&mut self, x: f32, y: f32) { self.need(); self.v.push(LINE); self.p.push((x, y)); }
    pub fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) { self.need(); self.v.push(QUAD); self.p.extend([(a, b), (x, y)]); }
    pub fn cubic_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) { self.need(); self.v.push(CUBIC); self.p.extend([(a, b), (c, d), (x, y)]); }
    pub fn close(&mut self) { if !matches!(self.v.last(), None | Some(&CLOSE)) { self.v.push(CLOSE); } }
    pub fn rect(&mut self, r: &Rect, cw: bool) {
        self.move_to(r.l, r.t);
        if cw { self.line_to(r.r, r.t); self.line_to(r.r, r.b); self.line_to(r.l, r.b); } else { self.line_to(r.l, r.b); self.line_to(r.r, r.b); self.line_to(r.r, r.t); }
        self.close();
    }
    /// Corner radii: tl, tr, br, bl as (x, y).
    pub fn rrect(&mut self, r: &Rect, rad: &[(f32, f32); 4], cw: bool) {
        let mut q = *rad;
        let (w, h) = (r.w(), r.h());
        let mut s: f32 = 1.;
        for (a, b, l) in [(q[0].0, q[1].0, w), (q[3].0, q[2].0, w), (q[0].1, q[3].1, h), (q[1].1, q[2].1, h)] { if a + b > l && a + b > 0. { s = s.min(l / (a + b)); } }
        for c in q.iter_mut() { *c = (c.0.max(0.) * s, c.1.max(0.) * s); }
        const K: f32 = 0.552_284_8;
        let k = 1. - K;
        let mut p = Path { v: Vec::with_capacity(12), p: Vec::with_capacity(20), ..Default::default() };
        p.move_to(r.l + q[0].0, r.t);
        p.line_to(r.r - q[1].0, r.t);
        if q[1].0 > 0. { p.cubic_to(r.r - q[1].0 * k, r.t, r.r, r.t + q[1].1 * k, r.r, r.t + q[1].1); }
        p.line_to(r.r, r.b - q[2].1);
        if q[2].0 > 0. { p.cubic_to(r.r, r.b - q[2].1 * k, r.r - q[2].0 * k, r.b, r.r - q[2].0, r.b); }
        p.line_to(r.l + q[3].0, r.b);
        if q[3].0 > 0. { p.cubic_to(r.l + q[3].0 * k, r.b, r.l, r.b - q[3].1 * k, r.l, r.b - q[3].1); }
        p.line_to(r.l, r.t + q[0].1);
        if q[0].0 > 0. { p.cubic_to(r.l, r.t + q[0].1 * k, r.l + q[0].0 * k, r.t, r.l + q[0].0, r.t); }
        p.close();
        if !cw { p = p.reversed(); }
        self.add(&p, &Matrix::ID);
    }
    /// Is this one rectangle with round corners, as `rrect` makes it, whichever way around? Their radii then: tl, tr, br, bl.
    pub fn corners(&self) -> Option<[f32; 4]> {
        if self.inverse || self.v.len() > 10 || self.v.first() != Some(&MOVE) || self.v.last() != Some(&CLOSE) { return None; }
        let b = self.bounds();
        let (mut q, mut i) = ([b.w(), b.w(), b.w(), b.w()], 0);
        for v in &self.v {
            let n = match *v { MOVE | LINE => 1, CUBIC => 3, CLOSE => 0, _ => return None };
            if n == 0 { continue; }
            i += n;
            let (x, y) = self.p[i - 1];
            if y == b.t { q[0] = q[0].min(x - b.l); q[1] = q[1].min(b.r - x); }
            if y == b.b { q[2] = q[2].min(b.r - x); q[3] = q[3].min(x - b.l); }
        }
        let mut p = Path::default();
        p.rrect(&b, &q.map(|r| (r, r)), true);
        let same = |p: &Path| p.v == self.v && p.p.iter().zip(&self.p).all(|(a, b)| (a.0 - b.0).abs() < 0.03 && (a.1 - b.1).abs() < 0.03);
        (same(&p) || same(&p.reversed())).then_some(q)
    }
    pub fn oval(&mut self, r: &Rect, cw: bool) { let (x, y) = (r.w() / 2., r.h() / 2.); self.rrect(r, &[(x, y); 4], cw); }
    /// Degrees, clockwise from 3 o'clock.
    pub fn arc(&mut self, r: &Rect, start: f32, sweep: f32, force_move: bool) {
        let (cx, cy, rx, ry) = ((r.l + r.r) / 2., (r.t + r.b) / 2., r.w() / 2., r.h() / 2.);
        let sweep = sweep.clamp(-360., 360.);
        let n = (sweep.abs() / 90.).ceil().max(1.) as i32;
        let d = sweep * PI / 180. / n as f32;
        let mut a = start * PI / 180.;
        let k = 4. / 3. * (d / 4.).tan();
        let p = |a: f32| (cx + rx * a.cos(), cy + ry * a.sin());
        let s = p(a);
        if force_move || self.v.is_empty() { self.move_to(s.0, s.1); } else if self.last() != s { self.line_to(s.0, s.1); }
        for _ in 0..n {
            let (s0, c0) = a.sin_cos();
            let (s1, c1) = (a + d).sin_cos();
            self.cubic_to(cx + rx * (c0 - k * s0), cy + ry * (s0 + k * c0), cx + rx * (c1 + k * s1), cy + ry * (s1 - k * c1), cx + rx * c1, cy + ry * s1);
            a += d;
        }
    }
    pub fn add(&mut self, o: &Path, m: &Matrix) {
        if self.v.last() == Some(&MOVE) && o.v.first() == Some(&MOVE) { self.v.pop(); self.p.pop(); }
        self.v.extend_from_slice(&o.v);
        self.p.extend(o.p.iter().map(|p| m.map(p.0, p.1)));
        let s = m.map(o.start.0, o.start.1);
        self.start = s;
    }
    pub fn transform(&mut self, m: &Matrix) { for p in self.p.iter_mut() { *p = m.map(p.0, p.1); } self.start = m.map(self.start.0, self.start.1); }
    pub fn bounds(&self) -> Rect {
        if self.p.is_empty() { return Rect::new(0., 0., 0., 0.); }
        self.p.iter().fold(Rect::new(f32::MAX, f32::MAX, f32::MIN, f32::MIN), |a, p| Rect::new(a.l.min(p.0), a.t.min(p.1), a.r.max(p.0), a.b.max(p.1)))
    }
    pub fn as_rect(&self) -> Option<Rect> {
        let n = self.p.len();
        if self.inverse || !(n == 4 || (n == 5 && self.p[4] == self.p[0])) || self.v[0] != MOVE || self.v[1..].iter().any(|v| *v != LINE && *v != CLOSE) { return None; }
        let p = &self.p;
        let ok = (p[0].1 == p[1].1 && p[1].0 == p[2].0 && p[2].1 == p[3].1 && p[3].0 == p[0].0) || (p[0].0 == p[1].0 && p[1].1 == p[2].1 && p[2].0 == p[3].0 && p[3].1 == p[0].1);
        if ok { Some(self.bounds()) } else { None }
    }
    /// Does this point lie inside?
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let mut w = 0;
        for (p, _) in self.flatten(&Matrix::ID, 0.1) { for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            if (a.1 <= y) != (b.1 <= y) && a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) > x { w += if b.1 > a.1 { 1 } else { -1 }; }
        } }
        (if self.even_odd { w & 1 != 0 } else { w != 0 }) != self.inverse
    }
    pub fn reversed(&self) -> Path {
        let mut r = Path { even_odd: self.even_odd, inverse: self.inverse, ..Default::default() };
        for c in self.polylines_raw() {
            let (v, p, closed) = c;
            let mut i = p.len();
            if i == 0 { continue; }
            i -= 1;
            r.move_to(p[i].0, p[i].1);
            for k in v.iter().rev() {
                match *k {
                    LINE => { i -= 1; r.line_to(p[i].0, p[i].1); }
                    QUAD => { i -= 2; r.quad_to(p[i + 1].0, p[i + 1].1, p[i].0, p[i].1); }
                    CUBIC => { i -= 3; r.cubic_to(p[i + 2].0, p[i + 2].1, p[i + 1].0, p[i + 1].1, p[i].0, p[i].1); }
                    _ => {}
                }
            }
            if closed { r.close(); }
        }
        r
    }
    fn polylines_raw(&self) -> Vec<(Vec<u8>, Vec<(f32, f32)>, bool)> {
        let mut out: Vec<(Vec<u8>, Vec<(f32, f32)>, bool)> = vec![];
        let mut i = 0;
        for &v in &self.v {
            let n = [1, 1, 2, 0, 3, 0][v as usize];
            if v == MOVE { out.push((vec![], vec![self.p[i]], false)); }
            else if v == CLOSE { if let Some(l) = out.last_mut() { l.2 = true; } }
            else if let Some(l) = out.last_mut() { l.0.push(v); l.1.extend_from_slice(&self.p[i..i + n]); }
            i += n;
        }
        out
    }
    /// Contours as polylines in the space of `m`, with a closed flag.
    pub fn flatten(&self, m: &Matrix, tol: f32) -> Vec<(Vec<(f32, f32)>, bool)> {
        let mut out: Vec<(Vec<(f32, f32)>, bool)> = vec![];
        let mut i = 0;
        let mut start = (0., 0.);
        let mut cur = (0., 0.);
        // a guess, so that a line does not move each time it gets longer: a curve becomes a few pieces
        let (parts, bent) = self.v.iter().fold((0, 0), |(a, b), v| (a + (*v == MOVE) as usize, b + (*v == QUAD || *v == CUBIC) as usize));
        let room = (self.v.len() + bent * 5) / parts.max(1) + 1;
        for &v in &self.v {
            let g = |k: usize| m.map(self.p[k].0, self.p[k].1);
            match v {
                MOVE => { start = g(i); cur = start; let mut l = Vec::with_capacity(room); l.push(start); out.push((l, false)); i += 1; }
                LINE => { cur = g(i); if let Some(l) = out.last_mut() { l.0.push(cur); } i += 1; }
                QUAD => {
                    let (a, b) = (g(i), g(i + 1));
                    let d = ((cur.0 - 2. * a.0 + b.0).abs() + (cur.1 - 2. * a.1 + b.1).abs()) * 0.25;
                    let n = ((d / tol).sqrt().ceil() as i32).clamp(1, 64);
                    let l = &mut out.last_mut().unwrap().0;
                    for k in 1..=n { let t = k as f32 / n as f32; let u = 1. - t; l.push((u * u * cur.0 + 2. * u * t * a.0 + t * t * b.0, u * u * cur.1 + 2. * u * t * a.1 + t * t * b.1)); }
                    cur = b; i += 2;
                }
                CUBIC => {
                    let (a, b, c) = (g(i), g(i + 1), g(i + 2));
                    let d = ((cur.0 - 2. * a.0 + b.0).abs() + (cur.1 - 2. * a.1 + b.1).abs()).max((a.0 - 2. * b.0 + c.0).abs() + (a.1 - 2. * b.1 + c.1).abs()) * 0.75;
                    let n = ((d / tol).sqrt().ceil() as i32).clamp(1, 96);
                    let l = &mut out.last_mut().unwrap().0;
                    for k in 1..=n { let t = k as f32 / n as f32; let u = 1. - t; let (x, y, z, w) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t); l.push((x * cur.0 + y * a.0 + z * b.0 + w * c.0, x * cur.1 + y * a.1 + z * b.1 + w * c.1)); }
                    cur = c; i += 3;
                }
                _ => { if let Some(l) = out.last_mut() { l.1 = true; } cur = start; }
            }
        }
        out
    }
    /// Outline of the stroked path, in the same space.
    pub fn stroke(&self, w: f32, cap: u8, join: u8, miter: f32, tol: f32) -> Path {
        let mut out = Path::default();
        let h = w / 2.;
        for (mut pts, mut closed) in self.flatten(&Matrix::ID, tol) {
            pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
            if closed && pts.len() > 1 && pts[0] == *pts.last().unwrap() { pts.pop(); }
            if pts.len() == 1 {
                let (x, y) = pts[0];
                if cap == 1 { out.oval(&Rect::new(x - h, y - h, x + h, y + h), true); } else if cap == 2 { out.rect(&Rect::new(x - h, y - h, x + h, y + h), true); }
                continue;
            }
            if pts.len() == 2 { closed = false; }
            let n = pts.len();
            let nrm = |a: (f32, f32), b: (f32, f32)| { let (dx, dy) = (b.0 - a.0, b.1 - a.1); let l = (dx * dx + dy * dy).sqrt(); (dy / l * h, -dx / l * h) };
            let segs = if closed { n } else { n - 1 };
            // every segment becomes a quad, every joint a wedge; winding keeps it solid
            for i in 0..segs {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                let k = nrm(a, b);
                out.move_to(a.0 + k.0, a.1 + k.1); out.line_to(b.0 + k.0, b.1 + k.1); out.line_to(b.0 - k.0, b.1 - k.1); out.line_to(a.0 - k.0, a.1 - k.1); out.close();
                if i + 1 < segs || closed {
                    let c = pts[(i + 2) % n];
                    let q = nrm(b, c);
                    let cr = k.0 * q.1 - k.1 * q.0;
                    let dot = (k.0 * q.0 + k.1 * q.1) / (h * h);
                    if cr.abs() < 1e-6 * h * h && dot > 0. { continue; }
                    if join == 1 { out.oval(&Rect::new(b.0 - h, b.1 - h, b.0 + h, b.1 + h), true); continue; }
                    let s = if cr > 0. { 1. } else { -1. };
                    let (p, r) = ((b.0 + k.0 * s, b.1 + k.1 * s), (b.0 + q.0 * s, b.1 + q.1 * s));
                    let mut tri = vec![b, p];
                    let cosh = ((1. + dot) / 2.).max(0.).sqrt();
                    if join == 0 && cosh > 1e-4 && 1. / cosh <= miter { let (mx, my) = (k.0 + q.0, k.1 + q.1); let l = (mx * mx + my * my).sqrt(); let d = h / cosh / l * s; tri.push((b.0 + mx * d, b.1 + my * d)); }
                    tri.push(r);
                    if s < 0. { tri.reverse(); }
                    out.move_to(tri[0].0, tri[0].1);
                    for t in &tri[1..] { out.line_to(t.0, t.1); }
                    out.close();
                }
            }
            if !closed && cap != 0 {
                for (a, b) in [(pts[1], pts[0]), (pts[n - 2], pts[n - 1])] {
                    if cap == 1 { out.oval(&Rect::new(b.0 - h, b.1 - h, b.0 + h, b.1 + h), true); }
                    else { let k = nrm(a, b); let d = (-k.1, k.0); out.move_to(b.0 + k.0, b.1 + k.1); out.line_to(b.0 + k.0 + d.0, b.1 + k.1 + d.1); out.line_to(b.0 - k.0 + d.0, b.1 - k.1 + d.1); out.line_to(b.0 - k.0, b.1 - k.1); out.close(); }
                }
            }
        }
        out
    }
    pub fn dash(&self, iv: &[f32], phase: f32, tol: f32) -> Path {
        let total: f32 = iv.iter().sum();
        if total <= 0. { return self.clone(); }
        let mut out = Path::default();
        for (mut pts, closed) in self.flatten(&Matrix::ID, tol) {
            if closed { let f = pts[0]; pts.push(f); }
            let mut ph = phase.rem_euclid(total);
            let mut i = 0;
            while ph >= iv[i] { ph -= iv[i]; i = (i + 1) % iv.len(); }
            let mut left = iv[i] - ph;
            let mut on = i % 2 == 0;
            if on { out.move_to(pts[0].0, pts[0].1); }
            for s in pts.windows(2) {
                let (dx, dy) = (s[1].0 - s[0].0, s[1].1 - s[0].1);
                let len = (dx * dx + dy * dy).sqrt();
                let mut at = 0.;
                while len - at > left {
                    at += left;
                    let p = (s[0].0 + dx * at / len, s[0].1 + dy * at / len);
                    if on { out.line_to(p.0, p.1); } else { out.move_to(p.0, p.1); }
                    on = !on;
                    i = (i + 1) % iv.len();
                    left = iv[i].max(1e-3);
                }
                left -= len - at;
                if on { out.line_to(s[1].0, s[1].1); }
            }
        }
        out
    }
    /// Where two straight lines meet there is a bend that begins `r` before the corner.
    pub fn rounded(&self, r: f32) -> Path {
        if r <= 0. { return self.clone(); }
        let mut o = Path { even_odd: self.even_odd, inverse: self.inverse, ..Default::default() };
        let step = |a: (f32, f32), b: (f32, f32)| { let (x, y) = (b.0 - a.0, b.1 - a.1); let l = (x * x + y * y).sqrt(); if l <= r * 2. { ((x / 2., y / 2.), false) } else { ((x * r / l, y * r / l), true) } };
        let (mut i, mut k) = (0, 0);
        while i < self.v.len() {
            // one contour: from its beginning to the next one
            let (from, e) = (self.p.get(k).copied().unwrap_or_default(), self.v[i + 1..].iter().position(|v| *v == MOVE).map_or(self.v.len(), |n| i + 1 + n));
            if self.v[i] == MOVE { i += 1; k += 1; }
            let closed = self.v[i..e].contains(&CLOSE);
            let mut lines: Vec<(u8, Vec<(f32, f32)>)> = vec![];
            for v in &self.v[i..e] { let n = match *v { LINE => 1, QUAD => 2, CUBIC => 3, _ => 0 }; if n > 0 { lines.push((*v, self.p[k..k + n].to_vec())); k += n; } }
            i = e;
            if closed && lines.last().is_some_and(|l| *l.1.last().unwrap() != from) { lines.push((LINE, vec![from])); }
            let (mut at, mut first) = (from, None);
            // of a closed one the first corner is made last
            if !closed { o.move_to(from.0, from.1); }
            for (n, (v, q)) in lines.iter().enumerate() {
                if *v == LINE {
                    let (s, long) = step(at, q[0]);
                    let b = (at.0 + s.0, at.1 + s.1);
                    if n == 0 { first = Some(b); }
                    if n == 0 && closed { o.move_to(b.0, b.1); } else { o.quad_to(at.0, at.1, b.0, b.1); }
                    if long { o.line_to(q[0].0 - s.0, q[0].1 - s.1); }
                } else {
                    if n == 0 && closed { o.move_to(at.0, at.1); } else if o.last() != at { o.line_to(at.0, at.1); }
                    if *v == QUAD { o.quad_to(q[0].0, q[0].1, q[1].0, q[1].1); } else { o.cubic_to(q[0].0, q[0].1, q[1].0, q[1].1, q[2].0, q[2].1); }
                }
                at = *q.last().unwrap();
            }
            if closed && !lines.is_empty() { match first { Some(f) => o.quad_to(at.0, at.1, f.0, f.1), None => if o.last() != at { o.line_to(at.0, at.1) } } o.close(); } else if !lines.is_empty() && o.last() != at { o.line_to(at.0, at.1); }
        }
        o
    }
    /// `s` again and again along the path, every `step`; `how`: 0 shifted, 1 turned the way the path goes, 2 bent with it
    pub fn stamped(&self, s: &Path, step: f32, phase: f32, how: u8) -> Path {
        let mut o = Path::default();
        if !(step > 0.) || s.is_empty() { return o; }
        let first = if phase < 0. { (-phase).rem_euclid(step) } else { (step - phase.rem_euclid(step)).rem_euclid(step) };
        for c in self.measure(false) {
            let (mut at, all) = (first, c.total());
            let mut n = 0;
            while at < all && n < 100_000 {
                let ((x, y), (dx, dy)) = c.at(at);
                match how {
                    0 => o.add(s, &Matrix::translate(x, y)),
                    1 => o.add(s, &Matrix([dx, -dy, x, dy, dx, y, 0., 0., 1.])),
                    _ => { let mut q = s.clone(); for p in q.p.iter_mut() { let ((x, y), (dx, dy)) = c.at(at + p.0); *p = (x - dy * p.1, y + dx * p.1); } o.add(&q, &Matrix::ID); }
                }
                at += step;
                n += 1;
            }
        }
        o
    }
    /// Cut into pieces of about `len`, whose ends are thrown up to `off` to either side: the same way every time
    pub fn rough(&self, len: f32, off: f32, filled: bool) -> Path {
        if !(len > 0.) { return self.clone(); }
        let mut o = Path { even_odd: self.even_odd, inverse: self.inverse, ..Default::default() };
        for c in self.measure(false) {
            let all = c.total();
            if len * (2 + filled as i32) as f32 > all { c.segment(0., all, &mut o, true); if c.closed { o.close(); } continue; }
            let seed = (all + 0.5) as u32;
            let mut r = seed ^ (seed << 16 | seed >> 16);
            let mut n = ((all / len).round() as i32).clamp(1, 100_000);
            let step = all / n as f32;
            let mut at = 0.;
            if c.closed { n -= 1; at = step / 2.; }
            for k in 0..=n {
                r = r.wrapping_mul(1664525).wrapping_add(1013904223);
                let ((x, y), (dx, dy)) = c.at(at);
                let e = ((r as i32) >> 15) as f32 / 65536. * off;
                let p = (x - dy * e, y + dx * e);
                if k == 0 { o.move_to(p.0, p.1); } else { o.line_to(p.0, p.1); }
                at += step;
            }
            if c.closed { o.close(); }
        }
        o
    }
    /// SVG path data, as used by VectorDrawable.
    pub fn parse(s: &str) -> Path { Path::of_commands(&Path::commands(s)) }
    /// One entry per drawing command, arguments still relative or absolute as written.
    pub fn commands(s: &str) -> Vec<(u8, Vec<f32>)> {
        let mut out = vec![];
        let b = s.as_bytes();
        let mut i = 0;
        let mut cmd = 0u8;
        fn num(b: &[u8], i: &mut usize) -> Option<f32> {
            while *i < b.len() && (b[*i].is_ascii_whitespace() || b[*i] == b',') { *i += 1; }
            let s = *i;
            if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') { *i += 1; }
            let mut dot = false;
            while *i < b.len() {
                match b[*i] { b'0'..=b'9' => {} b'.' if !dot => dot = true, b'e' | b'E' if *i > s => { *i += 1; if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') { *i += 1; } dot = true; continue; } _ => break }
                *i += 1;
            }
            std::str::from_utf8(&b[s..*i]).ok()?.parse().ok()
        }
        loop {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') { i += 1; }
            if i >= b.len() { break; }
            if b[i].is_ascii_alphabetic() { cmd = b[i]; i += 1; if cmd == b'z' || cmd == b'Z' { out.push((b'z', vec![])); continue; } }
            let n = match cmd.to_ascii_uppercase() { b'M' | b'L' | b'T' => 2, b'H' | b'V' => 1, b'C' => 6, b'S' | b'Q' => 4, b'A' => 7, _ => break };
            let mut a = Vec::with_capacity(n);
            for k in 0..n {
                // arc flags may be written without separators
                if n == 7 && (k == 3 || k == 4) { while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') { i += 1; } if i < b.len() && (b[i] == b'0' || b[i] == b'1') { a.push((b[i] - b'0') as f32); i += 1; continue; } }
                match num(b, &mut i) { Some(v) => a.push(v), None => return out }
            }
            out.push((cmd, a));
            if cmd == b'm' { cmd = b'l'; } else if cmd == b'M' { cmd = b'L'; }
        }
        out
    }
    pub fn of_commands(c: &[(u8, Vec<f32>)]) -> Path {
        let mut p = Path::default();
        let (mut cx, mut cy, mut qx, mut qy) = (0f32, 0f32, 0f32, 0f32);
        let mut last = 0u8;
        for (cmd, a) in c {
            let cmd = *cmd;
            let (ox, oy) = if cmd.is_ascii_lowercase() { (cx, cy) } else { (0., 0.) };
            let cont = |set: &[u8]| set.contains(&last.to_ascii_uppercase());
            match cmd.to_ascii_uppercase() {
                b'Z' => { p.close(); cx = p.start.0; cy = p.start.1; }
                b'M' => { cx = a[0] + ox; cy = a[1] + oy; p.move_to(cx, cy); }
                b'L' => { cx = a[0] + ox; cy = a[1] + oy; p.line_to(cx, cy); }
                b'H' => { cx = a[0] + ox; p.line_to(cx, cy); }
                b'V' => { cy = a[0] + oy; p.line_to(cx, cy); }
                b'C' => { p.cubic_to(a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy, a[4] + ox, a[5] + oy); qx = a[2] + ox; qy = a[3] + oy; cx = a[4] + ox; cy = a[5] + oy; }
                b'S' => { let (x, y) = if cont(b"CS") { (2. * cx - qx, 2. * cy - qy) } else { (cx, cy) }; p.cubic_to(x, y, a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy); qx = a[0] + ox; qy = a[1] + oy; cx = a[2] + ox; cy = a[3] + oy; }
                b'Q' => { p.quad_to(a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy); qx = a[0] + ox; qy = a[1] + oy; cx = a[2] + ox; cy = a[3] + oy; }
                b'T' => { let (x, y) = if cont(b"QT") { (2. * cx - qx, 2. * cy - qy) } else { (cx, cy) }; p.quad_to(x, y, a[0] + ox, a[1] + oy); qx = x; qy = y; cx = a[0] + ox; cy = a[1] + oy; }
                b'A' => { let (x, y) = (a[5] + ox, a[6] + oy); p.svg_arc(cx, cy, a[0], a[1], a[2], a[3] != 0., a[4] != 0., x, y); cx = x; cy = y; }
                _ => {}
            }
            last = cmd;
        }
        p
    }
    fn svg_arc(&mut self, x0: f32, y0: f32, rx: f32, ry: f32, rot: f32, large: bool, sweep: bool, x: f32, y: f32) {
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if rx == 0. || ry == 0. || (x0 == x && y0 == y) { self.line_to(x, y); return; }
        let (s, c) = (rot * PI / 180.).sin_cos();
        let (dx, dy) = ((x0 - x) / 2., (y0 - y) / 2.);
        let (u, v) = (c * dx + s * dy, -s * dx + c * dy);
        let l = u * u / (rx * rx) + v * v / (ry * ry);
        if l > 1. { rx *= l.sqrt(); ry *= l.sqrt(); }
        let k = ((rx * rx * ry * ry - rx * rx * v * v - ry * ry * u * u) / (rx * rx * v * v + ry * ry * u * u)).max(0.).sqrt() * if large == sweep { -1. } else { 1. };
        let (cu, cv) = (k * rx * v / ry, -k * ry * u / rx);
        let (cx, cy) = (c * cu - s * cv + (x0 + x) / 2., s * cu + c * cv + (y0 + y) / 2.);
        let a0 = ((v - cv) / ry).atan2((u - cu) / rx);
        let a1 = ((-v - cv) / ry).atan2((-u - cu) / rx);
        let mut d = a1 - a0;
        if sweep && d < 0. { d += 2. * PI } else if !sweep && d > 0. { d -= 2. * PI }
        let mut q = Path::default();
        q.arc(&Rect::new(-1., -1., 1., 1.), a0 * 180. / PI, d * 180. / PI, true);
        let m = Matrix([c * rx, -s * ry, cx, s * rx, c * ry, cy, 0., 0., 1.]);
        let mut i = 1;
        for v in &q.v[1..] { if *v == CUBIC { let g = |k: usize| m.map(q.p[k].0, q.p[k].1); let (a, b, e) = (g(i), g(i + 1), g(i + 2)); self.cubic_to(a.0, a.1, b.0, b.1, e.0, e.1); i += 3; } }
    }
    /// Length-parametrised contours for PathMeasure.
    pub fn measure(&self, force_closed: bool) -> Vec<Contour> {
        self.flatten(&Matrix::ID, 0.25).into_iter().filter_map(|(mut p, c)| {
            if (c || force_closed) && p.len() > 1 { let f = p[0]; p.push(f); }
            let mut l = vec![0f32];
            for s in p.windows(2) { l.push(l.last().unwrap() + ((s[1].0 - s[0].0).powi(2) + (s[1].1 - s[0].1).powi(2)).sqrt()); }
            if *l.last().unwrap() > 0. { Some(Contour { pts: p, len: l, closed: c || force_closed }) } else { None }
        }).collect()
    }
}
pub struct Contour { pub pts: Vec<(f32, f32)>, pub len: Vec<f32>, pub closed: bool }
impl Contour {
    pub fn total(&self) -> f32 { *self.len.last().unwrap() }
    /// position and unit tangent
    pub fn at(&self, d: f32) -> ((f32, f32), (f32, f32)) {
        let d = d.clamp(0., self.total());
        let i = self.len.partition_point(|l| *l < d).clamp(1, self.len.len() - 1);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let s = (self.len[i] - self.len[i - 1]).max(1e-9);
        let t = (d - self.len[i - 1]) / s;
        ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), ((b.0 - a.0) / s, (b.1 - a.1) / s))
    }
    pub fn segment(&self, a: f32, b: f32, out: &mut Path, mv: bool) {
        let p = self.at(a).0;
        if mv || out.is_empty() { out.move_to(p.0, p.1); } else { out.line_to(p.0, p.1); }
        for i in 1..self.pts.len() { if self.len[i] > a && self.len[i] < b { out.line_to(self.pts[i].0, self.pts[i].1); } }
        let q = self.at(b).0;
        out.line_to(q.0, q.1);
    }
}
