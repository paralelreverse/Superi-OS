//! Glyphs in several colours that are made of outlines, as in the emoji font of Windows: the tables COLR (versions 0
//! and 1) and CPAL. A glyph is painted once for its size and then is a picture.
use super::canvas::{Op, Ren, Target};
use super::font::{f2, fixed, i16b, u16b, u32b, u8b, Font};
use super::geom::*;
use super::paint::{ramp, Bmp, Fmt, Kind, Paint, Shader, F_AA};
use std::rc::Rc;

enum Fill { Flat(u32), Shade(Kind, Matrix, Vec<u32>, u8) }
/// The outlines that cut something out, one within the other, and what it is filled with
struct Part { cut: Vec<(u16, Matrix)>, fill: Fill }
struct Walk<'a> { f: &'a Font, text: u32, cut: Vec<(u16, Matrix)>, out: Vec<Part>, left: u32 }

fn u24(d: &[u8], o: usize) -> usize { (u8b(d, o) as usize) << 16 | u16b(d, o + 1) as usize }

impl Walk<'_> {
    fn colour(&self, i: u16, a: f32) -> u32 {
        let (d, c) = (self.f.d, self.f.colr.1);
        let e = c + u32b(d, c + 8) as usize + (u16b(d, c + 12) as usize + i as usize) * 4;
        let v = if i == 0xffff || c == 0 || e + 4 > d.len() { self.text | 0xff00_0000 } else { (u8b(d, e + 3) as u32) << 24 | (u8b(d, e + 2) as u32) << 16 | (u8b(d, e + 1) as u32) << 8 | u8b(d, e) as u32 };
        (((v >> 24) as f32 * a.clamp(0., 1.) + 0.5) as u32) << 24 | v & 0xff_ffff
    }
    fn put(&mut self, fill: Fill) { if !self.cut.is_empty() { self.out.push(Part { cut: self.cut.clone(), fill }); } }
    /// Where the painting of a glyph begins
    fn base(&self, g: u16) -> Option<usize> {
        let (d, c) = (self.f.d, self.f.colr.0);
        let l = c + u32b(d, c + 14) as usize;
        let (mut a, mut b) = (0, u32b(d, l) as usize);
        while a < b { let m = (a + b) / 2; let e = l + 4 + m * 6; let v = u16b(d, e); if v == g { return Some(l + u32b(d, e + 2) as usize); } if v < g { a = m + 1 } else { b = m } }
        None
    }
    fn paint(&mut self, o: usize, m: &Matrix) {
        let f = self.f;
        let (d, base, s) = (f.d, f.colr.0, 1. / f.upem);
        if self.left == 0 || o + 4 > d.len() { return; }
        self.left -= 1;
        let k = u8b(d, o);
        let at = |i: usize| o + u24(d, o + i);
        // the font counts upwards, the screen downwards
        let p = |i: usize| (i16b(d, o + i) as f32 * s, -(i16b(d, o + i + 2) as f32) * s);
        let n = |i: usize| f2(d, o + i);
        let turn = |a: f32| Matrix::rotate(-a * 180.);
        let lean = |a: f32, b: f32| Matrix::skew((a * std::f32::consts::PI).tan(), -(b * std::f32::consts::PI).tan());
        let by = match k {
            1 => { let l = base + u32b(d, base + 18) as usize; let a = u32b(d, o + 2) as usize; for i in a..a + u8b(d, o + 1) as usize { self.paint(l + u32b(d, l + 4 + i * 4) as usize, m); } return; }
            2 | 3 => { let c = self.colour(u16b(d, o + 1), n(3)); return self.put(Fill::Flat(c)); }
            4..=9 => return self.shade(o, k, m),
            10 => { self.cut.push((u16b(d, o + 4), *m)); self.paint(at(1), m); self.cut.pop(); return; }
            11 => { if let Some(q) = self.base(u16b(d, o + 1)) { self.paint(q, m); } return; }
            12 | 13 => { let t = at(4); let x = |i: usize| fixed(d, t + i * 4); Matrix([x(0), -x(2), x(4) * s, -x(1), x(3), -x(5) * s, 0., 0., 1.]) }
            14 | 15 => Matrix::translate(p(4).0, p(4).1),
            16 | 17 => Matrix::scale(n(4), n(6)),
            18 | 19 => Matrix::scale(n(4), n(6)).about(p(8).0, p(8).1),
            20 | 21 => Matrix::scale(n(4), n(4)),
            22 | 23 => Matrix::scale(n(4), n(4)).about(p(6).0, p(6).1),
            24 | 25 => turn(n(4)),
            26 | 27 => turn(n(4)).about(p(6).0, p(6).1),
            28 | 29 => lean(n(4), n(6)),
            30 | 31 => lean(n(4), n(6)).about(p(8).0, p(8).1),
            32 => {
                let (src, back) = (at(1), at(5));
                match u8b(d, o + 4) {
                    0 => {}
                    1 => self.paint(src, m),
                    2 => self.paint(back, m),
                    4 => { self.paint(src, m); self.paint(back, m); }
                    // what of the one lies within the other, as far as that is an outline
                    x @ (5 | 6) => { let (what, within) = if x == 5 { (src, back) } else { (back, src) }; let cut = u8b(d, within) == 10; if cut { self.cut.push((u16b(d, within + 4), *m)); } self.paint(what, m); if cut { self.cut.pop(); } }
                    _ => { self.paint(back, m); self.paint(src, m); }
                }
                return;
            }
            _ => return,
        };
        self.paint(at(1), &m.mul(&by));
    }
    fn shade(&mut self, o: usize, k: u8, m: &Matrix) {
        let (d, s) = (self.f.d, 1. / self.f.upem);
        let p = |i: usize| (i16b(d, o + i) as f32 * s, -(i16b(d, o + i + 2) as f32) * s);
        let r = |i: usize| u16b(d, o + i) as f32 * s;
        let l = o + u24(d, o + 1);
        let each = if k & 1 != 0 { 10 } else { 6 };
        let mut v: Vec<(f32, u32)> = (0..u16b(d, l + 1) as usize).map(|i| { let e = l + 3 + i * each; (f2(d, e), self.colour(u16b(d, e + 2), f2(d, e + 4))) }).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(&(b, last)) = v.last() else { return };
        let a = v[0].0;
        if a == b { return self.put(Fill::Flat(last)); }
        let kind = match k {
            4 | 5 => {
                // the colours run along the first line as far as that is across the second one
                let (p0, p1, p2) = (p(4), p(8), p(12));
                let (qx, qy) = (p2.1 - p0.1, p0.0 - p2.0);
                let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
                let q = qx * qx + qy * qy;
                let t = (dx * qx + dy * qy) / q;
                let (ex, ey) = if q > 0. { (qx * t, qy * t) } else { (dx, dy) };
                if ex == 0. && ey == 0. { return self.put(Fill::Flat(last)); }
                for x in &mut v { x.0 = (x.0 - a) / (b - a); }
                Kind::Linear((p0.0 + ex * a, p0.1 + ey * a), (p0.0 + ex * b, p0.1 + ey * b))
            }
            6 | 7 => {
                // circles around one point: that of the larger one
                let (r0, r1) = (r(8), r(14));
                for x in &mut v { x.0 = (r0 + (r1 - r0) * x.0).max(0.); }
                let most = v.iter().fold(0f32, |a, x| a.max(x.0));
                if most <= 0. { return self.put(Fill::Flat(last)); }
                for x in &mut v { x.0 /= most; }
                Kind::Radial(if r1 >= r0 { p(10) } else { p(4) }, most)
            }
            _ => { let (f, t) = (f2(d, o + 8), f2(d, o + 10)); for x in &mut v { x.0 = 1. - (f + (t - f) * x.0) / 2.; } Kind::Sweep(p(4)) }
        };
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (at, c): (Vec<f32>, Vec<u32>) = v.into_iter().unzip();
        self.put(Fill::Shade(kind, *m, ramp(&c, Some(&at)), u8b(d, l)));
    }
}

/// A picture of a glyph and where its corner is, seen from the point where the glyph begins; `px`: how many pixels its size has,
/// `text`: the colour of the text, which some parts take
pub fn picture(f: &Font, g: u16, px: f32, text: u32) -> Option<(Bmp, i32, i32)> {
    let (d, c) = (f.d, f.colr.0);
    if c == 0 { return None; }
    let mut w = Walk { f, text, cut: vec![], out: vec![], left: 4000 };
    match if u16b(d, c) > 0 && u32b(d, c + 14) != 0 { w.base(g) } else { None } {
        Some(o) => w.paint(o, &Matrix::ID),
        None => {
            let (r, l) = (c + u32b(d, c + 4) as usize, c + u32b(d, c + 8) as usize);
            let (mut a, mut b) = (0, u16b(d, c + 2) as usize);
            while a < b { let m = (a + b) / 2; if u16b(d, r + m * 6) < g { a = m + 1 } else { b = m } }
            if a >= u16b(d, c + 2) as usize || u16b(d, r + a * 6) != g { return None; }
            let k = u16b(d, r + a * 6 + 2) as usize;
            for e in (k..k + u16b(d, r + a * 6 + 4) as usize).map(|i| l + i * 4) { w.cut = vec![(u16b(d, e), Matrix::ID)]; let v = w.colour(u16b(d, e + 2), 1.); w.put(Fill::Flat(v)); }
        }
    }
    let big = Matrix::scale(px, px);
    let mut b = Rect::new(0., 0., 0., 0.);
    let v: Vec<(Vec<Path>, Fill)> = w.out.into_iter().map(|p| (p.cut.iter().map(|(g, m)| { let mut o = f.outline(*g); o.transform(&big.mul(m)); o }).collect::<Vec<_>>(), p.fill)).collect();
    for p in &v { b = b.union(&p.0.iter().skip(1).fold(p.0[0].bounds(), |a, q| a.sect(&q.bounds()))); }
    let i = IRect::of(&b.sect(&Rect::new(-px * 2., -px * 3., px * 6., px * 3.)));
    if i.empty() { return None; }
    let o = Bmp::new(i.w(), i.h(), Fmt::Rgba);
    let t = Target { p: o.px.borrow_mut().as_mut_ptr(), w: o.w, h: o.h, stride: o.stride(), fmt: o.fmt };
    let mut r = Ren::new(t, IRect::new(0, 0, o.w, o.h));
    r.op(&Op::Translate(-i.l as f32, -i.t as f32));
    for (p, fill) in v {
        let mut q = Paint { flags: F_AA, ..Default::default() };
        match fill { Fill::Flat(c) => q.color = c, Fill::Shade(kind, m, lut, tile) => q.shader = Some(Rc::new(Shader { kind, local: big.mul(&m), lut, tile })) }
        if p.len() > 1 { r.save(); for c in &p[..p.len() - 1] { r.clip_path(c, 1); } }
        r.path(&p[p.len() - 1], &q);
        if p.len() > 1 { r.restore(); }
    }
    drop(r);
    Some((o, i.l, i.t))
}
