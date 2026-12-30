// Parts follow Android (Apache-2.0), see NOTICE
//! TrueType: outlines, metrics and a small glyph cache.
use super::geom::*;
use super::raster::Mask;
use super::{forms, script};
pub use super::bidi::Base;
use crate::uchar::{Script, COMMON, INHERITED};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// a font can come from an app and be broken: beyond its end there are zeros
pub(super) fn u8b(d: &[u8], o: usize) -> u8 { if o >= d.len() { 0 } else { crate::mem::at(d, o, 1); d[o] } }
fn part(d: &[u8], a: usize, e: usize) -> &[u8] { if e > d.len() || a > e { &[] } else { crate::mem::at(d, a, e - a); &d[a..e] } }
pub(super) fn u16b(d: &[u8], o: usize) -> u16 { if o + 2 > d.len() { 0 } else { crate::mem::at(d, o, 2); (d[o] as u16) << 8 | d[o + 1] as u16 } }
pub(super) fn i16b(d: &[u8], o: usize) -> i16 { u16b(d, o) as i16 }
pub(super) fn u32b(d: &[u8], o: usize) -> u32 { (u16b(d, o) as u32) << 16 | u16b(d, o + 2) as u32 }

pub struct Font {
    pub d: &'static [u8], pub id: u32, glyf: usize, loca: usize, long: bool, hmtx: usize, nh: u16, cmap: usize, cfmt: u16, pub upem: f32, pub ng: u16,
    pub asc: f32, pub desc: f32, pub gap: f32, pub weight: u16, pub italic: bool, pub(super) kern: usize, cff: Option<Cff>, cbdt: (usize, usize), pub(super) colr: (usize, usize), pub path: String,
    ascii: [u16; 128], under: (f32, f32), pub top: f32, pub bottom: f32, ttc: usize, var: Option<Var>,
    // substitutions of glyphs and their positions, and where those of a feature are, once somebody has asked
    pub(super) subst: usize, pub(super) place: usize, asked: RefCell<Vec<([u8; 4], [u8; 4], Rc<Vec<usize>>)>>,
    /// Pairs that were looked up: both glyphs, how much closer they stand; letters below 128 with which a ligature begins, and how long the longest one is
    pairs: RefCell<Vec<(u32, f32)>>, joins: Cell<Option<([u128; 2], u16)>>,
    /// The last language that somebody has asked for, and whether the font has something for it
    lang: Cell<(u8, bool)>,
    /// How texts of other scripts are shaped with it (forms.rs), once there were some
    pub(super) plans: RefCell<Vec<Rc<super::forms::Plan>>>,
}
/// Where a variable font stands in its design space: normalised coordinates,
/// the tables with outline and width changes, and how much each region of the
/// width table counts at this point.
struct Var { at: Vec<f32>, gvar: usize, hvar: usize, regions: Vec<f32> }
pub(super) fn f2(d: &[u8], o: usize) -> f32 { i16b(d, o) as f32 / 16384. }
pub(super) fn fixed(d: &[u8], o: usize) -> f32 { u32b(d, o) as i32 as f32 / 65536. }
fn table(d: &[u8], ttc: usize, n: &[u8; 4]) -> usize {
    let base = if part(d, 0, 4) == b"ttcf" { u32b(d, 12 + ttc * 4) as usize } else { 0 };
    (0..u16b(d, base + 4) as usize).map(|i| base + 12 + i * 16).find(|&o| part(d, o, o + 4) == n).map_or(0, |o| u32b(d, o + 8) as usize)
}
/// How much a region counts at `v` along one axis.
fn along(v: f32, a: f32, p: f32, b: f32) -> f32 {
    if p == 0. || a > p || p > b || a < 0. && b > 0. { 1. } else if v == p { 1. } else if v <= a || v >= b { 0. } else if v < p { (v - a) / (p - a) } else { (b - v) / (b - p) }
}
/// Packed point numbers: None stands for all of them.
fn points(d: &[u8], o: &mut usize) -> Option<Vec<usize>> {
    let mut n = u8b(d, *o) as usize;
    *o += 1;
    if n == 0 { return None; }
    if n & 0x80 != 0 { n = (n & 0x7f) << 8 | u8b(d, *o) as usize; *o += 1; }
    let (mut v, mut at) = (Vec::with_capacity(n), 0);
    while v.len() < n {
        let c = u8b(d, *o);
        *o += 1;
        for _ in 0..=c & 0x7f { at += if c & 0x80 != 0 { *o += 2; u16b(d, *o - 2) as usize } else { *o += 1; u8b(d, *o - 1) as usize }; v.push(at); }
    }
    Some(v)
}
fn changes(d: &[u8], o: &mut usize, n: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(n);
    while v.len() < n {
        let c = u8b(d, *o);
        *o += 1;
        for _ in 0..=c & 0x3f { v.push(if c & 0x80 != 0 { 0. } else if c & 0x40 != 0 { *o += 2; i16b(d, *o - 2) as f32 } else { *o += 1; u8b(d, *o - 1) as i8 as f32 }); }
    }
    v
}
impl Var {
    /// Movement of `n` points of a glyph. `shape` (x, y, last point of each
    /// contour) lets points that are not mentioned follow their neighbours.
    fn deltas(&self, d: &[u8], g: u16, n: usize, shape: Option<(&[f32], &[f32], &[usize])>) -> Vec<(f32, f32)> {
        let mut out = vec![(0f32, 0f32); n];
        let (t, na) = (self.gvar, self.at.len());
        if g >= u16b(d, t + 12) { return out; }
        let g = g as usize;
        let (a, b) = if u16b(d, t + 14) & 1 != 0 { (u32b(d, t + 20 + g * 4) as usize, u32b(d, t + 24 + g * 4) as usize) } else { (u16b(d, t + 20 + g * 2) as usize * 2, u16b(d, t + 22 + g * 2) as usize * 2) };
        if a == b { return out; }
        let o = t + u32b(d, t + 16) as usize + a;
        let (count, mut h, mut p) = (u16b(d, o), o + 4, o + u16b(d, o + 2) as usize);
        let common = if count & 0x8000 != 0 { points(d, &mut p) } else { None };
        for _ in 0..count & 0xfff {
            let (size, ix) = (u16b(d, h) as usize, u16b(d, h + 2));
            h += 4;
            let peak = if ix & 0x8000 != 0 { h += na * 2; h - na * 2 } else { t + u32b(d, t + 8) as usize + (ix & 0xfff) as usize * na * 2 };
            let mid = if ix & 0x4000 != 0 { h += na * 4; Some(h - na * 4) } else { None };
            let k: f32 = (0..na).map(|i| { let q = f2(d, peak + i * 2); let (a, b) = match mid { Some(m) => (f2(d, m + i * 2), f2(d, m + (na + i) * 2)), None => (q.min(0.), q.max(0.)) }; if q != 0. && self.at[i] == 0. { 0. } else { along(self.at[i], a, q, b) } }).product();
            let mut q = p;
            p += size;
            if k == 0. { continue; }
            let own = if ix & 0x2000 != 0 { points(d, &mut q) } else { common.clone() };
            let m = own.as_ref().map_or(n, |v| v.len());
            let (dx, dy) = (changes(d, &mut q, m), changes(d, &mut q, m));
            let v = match own { None => { for i in 0..n { out[i].0 += dx[i] * k; out[i].1 += dy[i] * k; } continue; } Some(v) => v };
            let mut now: Vec<Option<(f32, f32)>> = vec![None; n];
            for (i, &j) in v.iter().enumerate() { if j < n { now[j] = Some((dx[i], dy[i])); } }
            if let Some((xs, ys, ends)) = shape {
                let mut s = 0;
                for &e in ends {
                    let set: Vec<usize> = (s..=e).filter(|i| now[*i].is_some()).collect();
                    for w in 0..set.len() {
                        // everything between two moved points, around the contour
                        let (a, b) = (set[w], set[(w + 1) % set.len()]);
                        let (da, db) = (now[a].unwrap(), now[b].unwrap());
                        let one = |c: &[f32], i: usize, x: f32, y: f32| { let (p, q) = (c[a], c[b]); if p == q { return if x == y { x } else { 0. }; } let (lo, dl, hi, dh) = if p < q { (p, x, q, y) } else { (q, y, p, x) }; if c[i] <= lo { dl } else if c[i] >= hi { dh } else { dl + (dh - dl) * (c[i] - lo) / (hi - lo) } };
                        let mut i = if a == e { s } else { a + 1 };
                        while i != b { if now[i].is_none() { out[i].0 += one(xs, i, da.0, db.0) * k; out[i].1 += one(ys, i, da.1, db.1) * k; } i = if i == e { s } else { i + 1 }; if set.len() == 1 && i == a { break; } }
                    }
                    s = e + 1;
                }
            }
            for (i, x) in now.iter().enumerate() { if let Some(x) = x { out[i].0 += x.0 * k; out[i].1 += x.1 * k; } }
        }
        out
    }
    /// Change of an advance width in font units.
    fn width(&self, d: &[u8], g: u16) -> f32 {
        let t = self.hvar;
        if t == 0 { return 0.; }
        let m = u32b(d, t + 8) as usize;
        let (outer, inner) = if m == 0 { (0, g as usize) } else {
            let m = t + m;
            let (f, n, e) = (u8b(d, m + 1), if u8b(d, m) == 0 { u16b(d, m + 2) as usize } else { u32b(d, m + 2) as usize }, m + if u8b(d, m) == 0 { 4 } else { 6 });
            if n == 0 { return 0.; }
            let (z, bits) = ((f >> 4 & 3) as usize + 1, (f & 15) as u32 + 1);
            let e = e + (g as usize).min(n - 1) * z;
            let v = (0..z).fold(0u32, |a, i| a << 8 | u8b(d, e + i) as u32);
            ((v >> bits) as usize, (v & ((1u64 << bits) - 1) as u32) as usize)
        };
        let s = t + u32b(d, t + 4) as usize;
        if outer >= u16b(d, s + 6) as usize { return 0.; }
        let v = s + u32b(d, s + 8 + outer * 4) as usize;
        let (items, words, n) = (u16b(d, v) as usize, u16b(d, v + 2), u16b(d, v + 4) as usize);
        if inner >= items { return 0.; }
        let (long, words) = (words & 0x8000 != 0, (words & 0x7fff) as usize);
        let (big, small) = if long { (4, 2) } else { (2, 1) };
        let mut o = v + 6 + n * 2 + inner * (words * big + (n - words) * small);
        let mut r = 0.;
        for i in 0..n {
            let x = if i < words { if long { u32b(d, o) as i32 as f32 } else { i16b(d, o) as f32 } } else if long { i16b(d, o) as f32 } else { u8b(d, o) as i8 as f32 };
            o += if i < words { big } else { small };
            r += x * self.regions.get(u16b(d, v + 6 + i * 2) as usize).copied().unwrap_or(0.);
        }
        r
    }
}
/// Compact Font Format: just enough to draw the glyphs of the Noto OTFs.
struct Cff { chars: (usize, usize), gsub: (usize, usize), lsub: Vec<(usize, usize)>, fdsel: usize }

fn index(d: &[u8], o: usize) -> (usize, usize) { // (count, end)
    let n = u16b(d, o) as usize;
    if n == 0 { return (0, o + 2); }
    let s = u8b(d, o + 2) as usize;
    (n, idx(d, o, n, s, n).1)
}
fn idx(d: &[u8], o: usize, n: usize, s: usize, i: usize) -> (usize, usize) {
    let g = |k: usize| (0..s).fold(0usize, |a, b| a << 8 | u8b(d, o + 3 + k * s + b) as usize);
    let base = o + 2 + (n + 1) * s;
    (if i < n { base + g(i) } else { 0 }, if i < n { base + g(i + 1) } else { base + g(n) })
}
fn item(d: &[u8], o: usize, i: usize) -> &[u8] { let n = u16b(d, o) as usize; if i >= n { return &[]; } let (a, b) = idx(d, o, n, u8b(d, o + 2) as usize, i); part(d, a, b) }
fn dict(d: &[u8], key: u16) -> Vec<f64> {
    let mut v = vec![];
    let mut i = 0;
    while i < d.len() {
        let b = u8b(d, i) as i32;
        i += 1;
        match b {
            0..=21 => { let k = if b == 12 { i += 1; 0xc00 | u8b(d, i - 1) as u16 } else { b as u16 }; if k == key { return v; } v.clear(); }
            28 => { v.push(i16b(d, i) as f64); i += 2; }
            29 => { v.push(u32b(d, i) as i32 as f64); i += 4; }
            30 => { let mut s = String::new(); 'o: while i < d.len() { let x = u8b(d, i); i += 1; for n in [x >> 4, x & 15] { match n { 0..=9 => s.push((b'0' + n) as char), 10 => s.push('.'), 11 => s.push('E'), 12 => s.push_str("E-"), 14 => s.push('-'), _ => break 'o } } } v.push(s.parse().unwrap_or(0.)); }
            32..=246 => v.push((b - 139) as f64),
            247..=250 => { v.push(((b - 247) * 256 + u8b(d, i) as i32 + 108) as f64); i += 1; }
            251..=254 => { v.push((-(b - 251) * 256 - u8b(d, i) as i32 - 108) as f64); i += 1; }
            _ => {}
        }
    }
    vec![]
}

impl Font {
    pub fn open(d: &'static [u8], ttc: usize, path: &str, id: u32) -> Option<Font> {
        if d.len() < 12 { return None; }
        let base = if part(d, 0, 4) == b"ttcf" { if ttc as u32 >= u32b(d, 8) { return None; } u32b(d, 12 + ttc * 4) as usize } else { 0 };
        if !matches!(u32b(d, base), 0x10000 | 0x4f54544f | 0x74727565 | 0x74797031) { return None; }
        let nt = u16b(d, base + 4) as usize;
        let t = |n: &[u8; 4]| (0..nt).map(|i| base + 12 + i * 16).find(|&o| part(d, o, o + 4) == n).map(|o| u32b(d, o + 8) as usize).unwrap_or(0);
        let (head, hhea, cmap, os2, post) = (t(b"head"), t(b"hhea"), t(b"cmap"), t(b"OS/2"), t(b"post"));
        if head == 0 || hhea == 0 || cmap == 0 { return None; }
        let mut best = (0, 0, 0u16);
        for i in 0..u16b(d, cmap + 2) as usize {
            let e = cmap + 4 + i * 8;
            let (p, s, o) = (u16b(d, e), u16b(d, e + 2), cmap + u32b(d, e + 4) as usize);
            let f = u16b(d, o);
            let sc = match (p, s, f) { (3, 10, 12) | (0, _, 12) => 3, (3, 1 | 10, 4) => 2, (0, _, 4) => 1, _ => 0 };
            if sc > best.0 { best = (sc, o, f); }
        }
        let cffo = t(b"CFF ");
        let cff = if cffo != 0 { Self::cff(d, cffo) } else { None };
        let upem = u16b(d, head + 18).max(1) as f32;
        let mut f = Font {
            d, id, glyf: t(b"glyf"), loca: t(b"loca"), long: i16b(d, head + 50) != 0, hmtx: t(b"hmtx"), nh: u16b(d, hhea + 34).max(1), cmap: best.1, cfmt: best.2, upem,
            ng: u16b(d, t(b"maxp") + 4), asc: -(i16b(d, hhea + 4) as f32) / upem, desc: -(i16b(d, hhea + 6) as f32) / upem, gap: i16b(d, hhea + 8) as f32 / upem,
            weight: if os2 != 0 { u16b(d, os2 + 4) } else { 400 }, italic: os2 != 0 && u16b(d, os2 + 62) & 1 != 0, kern: t(b"kern"), cff, cbdt: (t(b"CBLC"), t(b"CBDT")), colr: (t(b"COLR"), t(b"CPAL")), path: path.into(), ascii: [0; 128],
            under: if post != 0 { (-(i16b(d, post + 8) as f32) / upem, i16b(d, post + 10) as f32 / upem) } else { (0.1, 0.05) },
            top: -(i16b(d, head + 42) as f32) / upem, bottom: -(i16b(d, head + 38) as f32) / upem, ttc, var: None, subst: t(b"GSUB"), place: t(b"GPOS"), asked: Default::default(), pairs: Default::default(), joins: Cell::new(None), lang: Cell::new((0, false)), plans: Default::default(),
        };
        for c in 32..127 { f.ascii[c as usize] = f.lookup(c); }
        Some(f)
    }
    pub(super) fn table(&self, n: &[u8; 4]) -> usize { table(self.d, self.ttc, n) }
    /// The axes that a variable font has
    pub fn axes(&self) -> Vec<u32> {
        let (d, o) = (self.d, table(self.d, self.ttc, b"fvar"));
        if o == 0 { return vec![]; }
        (0..u16b(d, o + 8) as usize).map(|i| u32b(d, o + u16b(d, o + 4) as usize + i * u16b(d, o + 10) as usize)).collect()
    }
    /// The same font at another point of its design space; None if it has none.
    pub fn vary(&self, want: &[(u32, f32)], id: u32) -> Option<Font> {
        let d = self.d;
        let t = |n| table(d, self.ttc, n);
        let (fvar, gvar, avar, hvar) = (t(b"fvar"), t(b"gvar"), t(b"avar"), t(b"HVAR"));
        if fvar == 0 || gvar == 0 { return None; }
        let (a, n, z) = (fvar + u16b(d, fvar + 4) as usize, u16b(d, fvar + 8) as usize, u16b(d, fvar + 10) as usize);
        let mut f = Font::open(d, self.ttc, &self.path, id)?;
        let mut m = avar + 8;
        let mut at = vec![];
        for i in 0..n {
            let o = a + i * z;
            let (tag, lo, def, hi) = (u32b(d, o), fixed(d, o + 4), fixed(d, o + 8), fixed(d, o + 12));
            let v = want.iter().rev().find(|w| w.0 == tag).map_or(def, |w| w.1).max(lo).min(hi);
            if tag == u32::from_be_bytes(*b"wght") { f.weight = v as u16; }
            let mut x = if v < def { (v - def) / (def - lo) } else if v > def { (v - def) / (hi - def) } else { 0. };
            if avar != 0 {
                // piecewise linear correction of the axis
                let k = u16b(d, m) as usize;
                let p = |i: usize| (f2(d, m + 2 + i * 4), f2(d, m + 4 + i * 4));
                if let Some(i) = (1..k).find(|i| x <= p(*i).0) { let (a, b) = (p(i - 1), p(i)); x = if b.0 == a.0 { b.1 } else { a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0) }; }
                m += 2 + k * 4;
            }
            at.push(x);
        }
        let mut regions = vec![];
        if hvar != 0 { let s = hvar + u32b(d, hvar + 4) as usize; let r = s + u32b(d, s + 2) as usize; let na = u16b(d, r) as usize; for i in 0..u16b(d, r + 2) as usize { regions.push((0..na.min(at.len())).map(|k| { let o = r + 4 + (i * na + k) * 6; along(at[k], f2(d, o), f2(d, o + 2), f2(d, o + 4)) }).product()); } }
        f.var = Some(Var { at, gvar, hvar, regions });
        Some(f)
    }
    fn cff(d: &'static [u8], o: usize) -> Option<Cff> {
        let n = o + u8b(d, o + 2) as usize;
        let (_, top) = index(d, n);
        let td = item(d, top, 0);
        let (_, se) = index(d, top);
        let (_, gs) = index(d, se);
        let ch = o + *dict(td, 17).first()? as usize;
        let priv_ = |t: &[u8]| -> (usize, usize) { let p = dict(t, 18); if p.len() < 2 { return (0, 0); } let po = o + p[1] as usize; let s = dict(part(d, po, po + p[0] as usize), 19); if s.is_empty() { (0, 0) } else { let so = po + s[0] as usize; (so, index(d, so).0) } };
        let fda = dict(td, 0xc24);
        let mut l = vec![];
        let mut sel = 0;
        if let Some(a) = fda.first() { let a = o + *a as usize; for i in 0..index(d, a).0 { l.push(priv_(item(d, a, i))); } sel = o + *dict(td, 0xc25).first()? as usize; } else { l.push(priv_(td)); }
        Some(Cff { chars: (ch, index(d, ch).0), gsub: (gs, index(d, gs).0), lsub: l, fdsel: sel })
    }
    fn lookup(&self, c: u32) -> u16 {
        let (d, o) = (self.d, self.cmap);
        if self.cfmt == 12 {
            let n = u32b(d, o + 12) as usize;
            let (mut lo, mut hi) = (0, n);
            while lo < hi { let m = (lo + hi) / 2; let g = o + 16 + m * 12; if c < u32b(d, g) { hi = m } else if c > u32b(d, g + 4) { lo = m + 1 } else { return (u32b(d, g + 8) + c - u32b(d, g)) as u16; } }
            return 0;
        }
        if self.cfmt != 4 || c > 0xffff { return 0; }
        let n = u16b(d, o + 6) as usize / 2;
        let c = c as u16;
        let (mut lo, mut hi) = (0, n);
        while lo < hi { let m = (lo + hi) / 2; if u16b(d, o + 14 + m * 2) < c { lo = m + 1 } else { hi = m } }
        if lo >= n { return 0; }
        let s = u16b(d, o + 16 + n * 2 + lo * 2);
        if s > c { return 0; }
        let delta = u16b(d, o + 16 + n * 4 + lo * 2);
        let rp = o + 16 + n * 6 + lo * 2;
        let r = u16b(d, rp);
        if r == 0 { return c.wrapping_add(delta); }
        let g = u16b(d, rp + r as usize + (c - s) as usize * 2);
        if g == 0 { 0 } else { g.wrapping_add(delta) }
    }
    #[inline]
    pub fn glyph(&self, c: u32) -> u16 { if c < 128 { self.ascii[c as usize] } else { self.lookup(c) } }
    /// Advance in ems.
    pub fn advance(&self, g: u16) -> f32 { (u16b(self.d, self.hmtx + g.min(self.nh - 1) as usize * 4) as f32 + self.var.as_ref().map_or(0., |v| v.width(self.d, g))) / self.upem }
    pub fn underline(&self) -> (f32, f32) { self.under }
    pub fn is_color(&self) -> bool { self.cbdt.0 != 0 || self.colr.0 != 0 }

    fn at(&self, g: u16) -> Option<usize> {
        if g >= self.ng || self.glyf == 0 { return None; }
        let (a, b) = if self.long { (u32b(self.d, self.loca + g as usize * 4) as usize, u32b(self.d, self.loca + g as usize * 4 + 4) as usize) } else { (u16b(self.d, self.loca + g as usize * 2) as usize * 2, u16b(self.d, self.loca + g as usize * 2 + 2) as usize * 2) };
        if a == b { None } else { Some(self.glyf + a) }
    }
    /// Outline in ems, y down.
    pub fn outline(&self, g: u16) -> Path {
        let mut p = Path::default();
        let s = 1. / self.upem;
        if self.cff.is_some() { self.cff_outline(g, &mut p); p.transform(&Matrix::scale(s, -s)); return p; }
        self.glyf_outline(g, &Matrix::scale(s, -s), &mut p, 0);
        p
    }
    fn glyf_outline(&self, g: u16, m: &Matrix, out: &mut Path, depth: u32) {
        let d = self.d;
        let o = match self.at(g) { Some(o) if depth < 6 => o, _ => return };
        let nc = i16b(d, o);
        let mut p = o + 10;
        if nc < 0 {
            // components move as a whole
            let moved = self.var.as_ref().map(|v| { let (mut q, mut n) = (p, 0); loop { let fl = u16b(d, q); q += 4 + if fl & 1 != 0 { 4 } else { 2 } + if fl & 8 != 0 { 2 } else if fl & 0x40 != 0 { 4 } else if fl & 0x80 != 0 { 8 } else { 0 }; n += 1; if fl & 0x20 == 0 { break; } } v.deltas(d, g, n + 4, None) });
            let mut ci = 0;
            loop {
                let (fl, gi) = (u16b(d, p), u16b(d, p + 2));
                p += 4;
                let (dx, dy) = if fl & 1 != 0 { p += 4; (i16b(d, p - 4) as f32, i16b(d, p - 2) as f32) } else { p += 2; (u8b(d, p - 2) as i8 as f32, u8b(d, p - 1) as i8 as f32) };
                let f = |o: usize| i16b(d, o) as f32 / 16384.;
                let mut q = [1., 0., 0., 1.];
                if fl & 8 != 0 { q[0] = f(p); q[3] = q[0]; p += 2; } else if fl & 0x40 != 0 { q[0] = f(p); q[3] = f(p + 2); p += 4; } else if fl & 0x80 != 0 { q = [f(p), f(p + 2), f(p + 4), f(p + 6)]; p += 8; }
                let (dx, dy) = if fl & 2 != 0 { (dx, dy) } else { (0., 0.) };
                let (dx, dy) = moved.as_ref().map_or((dx, dy), |v| (dx + v[ci].0, dy + v[ci].1));
                ci += 1;
                self.glyf_outline(gi, &m.mul(&Matrix([q[0], q[2], dx, q[1], q[3], dy, 0., 0., 1.])), out, depth + 1);
                if fl & 0x20 == 0 { break; }
            }
            return;
        }
        let nc = nc as usize;
        if nc == 0 { return; }
        let ends: Vec<usize> = (0..nc).map(|i| u16b(d, p + i * 2) as usize).collect();
        if ends.windows(2).any(|e| e[1] < e[0]) { return; }
        p += nc * 2;
        p += 2 + u16b(d, p) as usize;
        let n = ends[nc - 1] + 1;
        let mut fl = Vec::with_capacity(n);
        while fl.len() < n { let f = u8b(d, p); p += 1; fl.push(f); if f & 8 != 0 { let r = u8b(d, p); p += 1; for _ in 0..r { fl.push(f); } } }
        let mut co = |a: u8, b: u8| -> Vec<f32> { let mut v = 0i32; fl[..n].iter().map(|f| { if f & a != 0 { let x = u8b(d, p) as i32; p += 1; v += if f & b != 0 { x } else { -x }; } else if f & b == 0 { v += i16b(d, p) as i32; p += 2; } v as f32 }).collect() };
        let mut xs = co(2, 16);
        let mut ys = co(4, 32);
        if let Some(v) = &self.var { for (i, x) in v.deltas(d, g, n + 4, Some((&xs, &ys, &ends))).into_iter().take(n).enumerate() { xs[i] += x.0; ys[i] += x.1; } }
        let mut s = 0;
        for &e in &ends {
            if e < s || e >= n { break; }
            let k = e - s + 1;
            let pt = |i: usize| { let j = s + i % k; let q = m.map(xs[j], ys[j]); (q.0, q.1, fl[j] & 1 != 0) };
            let mid = |a: (f32, f32, bool), b: (f32, f32, bool)| ((a.0 + b.0) / 2., (a.1 + b.1) / 2.);
            let st = (0..k).find(|&i| pt(i).2);
            let (start, first) = match st { Some(i) => ((pt(i).0, pt(i).1), i), None => (mid(pt(k - 1), pt(0)), k - 1) };
            out.move_to(start.0, start.1);
            let mut i = 1;
            while i <= k {
                let a = pt(first + i);
                if a.2 { out.line_to(a.0, a.1); i += 1; continue; }
                let b = pt(first + i + 1);
                let e = if i == k { start } else if b.2 { (b.0, b.1) } else { mid(a, b) };
                if i == k && st.is_some() { break; }
                out.quad_to(a.0, a.1, e.0, e.1);
                i += if b.2 { 2 } else { 1 };
            }
            out.close();
            s = e + 1;
        }
    }
    fn cff_outline(&self, g: u16, out: &mut Path) {
        let c = self.cff.as_ref().unwrap();
        let d = self.d;
        let fd = if c.fdsel != 0 {
            let o = c.fdsel;
            if u8b(d, o) == 0 { u8b(d, o + 1 + g as usize) as usize } else { let n = u16b(d, o + 1) as usize; (0..n).rev().find(|&i| u16b(d, o + 3 + i * 3) <= g).map_or(0, |i| u8b(d, o + 5 + i * 3) as usize) }
        } else { 0 };
        let ls = c.lsub.get(fd).copied().unwrap_or((0, 0));
        let mut s = Cs { st: vec![], x: 0., y: 0., hints: 0, wid: false, open: false };
        self.run(item(d, c.chars.0, g as usize), &mut s, ls, c.gsub, out, 0);
        if s.open { out.close(); }
    }
    fn run(&self, b: &[u8], s: &mut Cs, ls: (usize, usize), gs: (usize, usize), out: &mut Path, depth: u32) -> bool {
        if depth > 10 { return true; }
        let bias = |n: usize| if n < 1240 { 107 } else if n < 33900 { 1131 } else { 32768 };
        let mut i = 0;
        while i < b.len() {
            let v = b[i];
            i += 1;
            // as much as the order takes from the stack at least
            if s.st.len() < match v { 21 | 24 => 2, 4 | 22 => 1, 25 => 6, 12 => match b.get(i) { Some(34) => 7, Some(35) => 12, Some(36) => 9, Some(37) => 11, _ => 0 }, _ => 0 } { return false; }
            macro_rules! width { ($odd:expr) => { if !s.wid { s.wid = true; if $odd { s.st.remove(0); } } } }
            macro_rules! mv { ($dx:expr, $dy:expr) => {{ if s.open { out.close(); } s.open = true; s.x += $dx; s.y += $dy; out.move_to(s.x, s.y); s.st.clear(); }} }
            match v {
                1 | 3 | 18 | 23 => { width!(s.st.len() % 2 != 0); s.hints += s.st.len() / 2; s.st.clear(); }
                19 | 20 => { width!(s.st.len() % 2 != 0); s.hints += s.st.len() / 2; s.st.clear(); i += (s.hints + 7) / 8; }
                21 => { width!(s.st.len() > 2); let (a, c) = (s.st[0], s.st[1]); mv!(a, c) }
                22 => { width!(s.st.len() > 1); let a = s.st[0]; mv!(a, 0.) }
                4 => { width!(s.st.len() > 1); let a = s.st[0]; mv!(0., a) }
                5 => { let t = std::mem::take(&mut s.st); for c in t.chunks_exact(2) { s.line(c[0], c[1], out); } }
                6 | 7 => { let t = std::mem::take(&mut s.st); let mut h = v == 6; for a in t { if h { s.line(a, 0., out) } else { s.line(0., a, out) } h = !h; } }
                8 => { let t = std::mem::take(&mut s.st); for c in t.chunks_exact(6) { s.curve(c[0], c[1], c[2], c[3], c[4], c[5], out); } }
                24 => { let t = std::mem::take(&mut s.st); let n = t.len() - 2; for c in t[..n].chunks_exact(6) { s.curve(c[0], c[1], c[2], c[3], c[4], c[5], out); } s.line(t[n], t[n + 1], out); }
                25 => { let t = std::mem::take(&mut s.st); let n = t.len() - 6; for c in t[..n].chunks_exact(2) { s.line(c[0], c[1], out); } let c = &t[n..]; s.curve(c[0], c[1], c[2], c[3], c[4], c[5], out); }
                26 => { let t = std::mem::take(&mut s.st); let mut k = 0; let mut dx = 0.; if t.len() % 4 != 0 { dx = t[0]; k = 1; } for c in t[k..].chunks_exact(4) { s.curve(dx, c[0], c[1], c[2], 0., c[3], out); dx = 0.; } }
                27 => { let t = std::mem::take(&mut s.st); let mut k = 0; let mut dy = 0.; if t.len() % 4 != 0 { dy = t[0]; k = 1; } for c in t[k..].chunks_exact(4) { s.curve(c[0], dy, c[1], c[2], c[3], 0., out); dy = 0.; } }
                30 | 31 => { let t = std::mem::take(&mut s.st); let mut h = v == 31; let mut k = 0; while k + 4 <= t.len() { let last = t.len() - k == 5; let e = if last { t[k + 4] } else { 0. }; let c = &t[k..]; if h { s.curve(c[0], 0., c[1], c[2], e, c[3], out) } else { s.curve(0., c[0], c[1], c[2], c[3], e, out) } h = !h; k += 4; } }
                10 | 29 => { let (o, n) = if v == 10 { ls } else { gs }; if let Some(x) = s.st.pop() { let k = x as i32 + bias(n); if k >= 0 && (k as usize) < n && !self.run(item(self.d, o, k as usize), s, ls, gs, out, depth + 1) { return false; } } }
                11 => return true,
                14 => { width!(s.st.len() % 2 != 0); return false; }
                12 => {
                    let w = u8b(b, i); i += 1;
                    let t = std::mem::take(&mut s.st);
                    match w {
                        34 => { s.curve(t[0], 0., t[1], t[2], t[3], 0., out); s.curve(t[4], 0., t[5], -t[2], t[6], 0., out); }
                        35 => { s.curve(t[0], t[1], t[2], t[3], t[4], t[5], out); s.curve(t[6], t[7], t[8], t[9], t[10], t[11], out); }
                        36 => { s.curve(t[0], t[1], t[2], t[3], t[4], 0., out); s.curve(t[5], 0., t[6], t[7], t[8], -(t[1] + t[3] + t[7]), out); }
                        37 => { let (dx, dy) = (t[0] + t[2] + t[4] + t[6] + t[8], t[1] + t[3] + t[5] + t[7] + t[9]); s.curve(t[0], t[1], t[2], t[3], t[4], t[5], out); if dx.abs() > dy.abs() { s.curve(t[6], t[7], t[8], t[9], t[10], -dy, out) } else { s.curve(t[6], t[7], t[8], t[9], -dx, t[10], out) } }
                        _ => {}
                    }
                }
                28 => { s.st.push(i16b(b, i) as f32); i += 2; }
                32..=246 => s.st.push(v as f32 - 139.),
                247..=250 => { s.st.push((v as f32 - 247.) * 256. + u8b(b, i) as f32 + 108.); i += 1; }
                251..=254 => { s.st.push(-(v as f32 - 251.) * 256. - u8b(b, i) as f32 - 108.); i += 1; }
                255 => { s.st.push(u32b(b, i) as i32 as f32 / 65536.); i += 4; }
                _ => s.st.clear(),
            }
        }
        true
    }
    /// Where the lookups of a feature are for a script, in the order in which they are applied
    fn lookups(&self, script: &[u8; 4], feature: &[u8; 4]) -> Rc<Vec<usize>> {
        if let Some(x) = self.asked.borrow().iter().find(|x| x.0 == *script && x.1 == *feature) { return x.2.clone(); }
        let (d, g, mut v) = (self.d, if feature == b"kern" { self.place } else { self.subst }, vec![]);
        if g != 0 {
            let (sl, fl, ll) = (g + u16b(d, g + 4) as usize, g + u16b(d, g + 6) as usize, g + u16b(d, g + 8) as usize);
            let of = |t: &[u8; 4]| (0..u16b(d, sl) as usize).map(|i| sl + 2 + i * 6).find(|o| part(d, *o, *o + 4) == t).map(|o| sl + u16b(d, o + 4) as usize);
            if let Some(s) = of(script).or_else(|| of(b"DFLT")).or_else(|| of(b"latn")) {
                let l = match u16b(d, s) { 0 if u16b(d, s + 2) > 0 => s + u16b(d, s + 8) as usize, 0 => 0, o => s + o as usize };
                if l != 0 { for i in 0..u16b(d, l + 4) as usize {
                    let f = fl + 2 + u16b(d, l + 6 + i * 2) as usize * 6;
                    if part(d, f, f + 4) != feature { continue; }
                    let f = fl + u16b(d, f + 4) as usize;
                    for k in 0..u16b(d, f + 2) as usize { let n = u16b(d, f + 4 + k * 2); v.push((n, ll + u16b(d, ll + 2 + n as usize * 2) as usize)); }
                } }
            }
        }
        v.sort_unstable();
        v.dedup();
        let v: Rc<Vec<usize>> = Rc::new(v.into_iter().map(|x| x.1).collect());
        self.asked.borrow_mut().push((*script, *feature, v.clone()));
        v
    }
    /// The parts of a lookup that are of one kind. `far`: the kind that only says where a part really is
    fn parts(&self, l: usize, kind: u16, far: u16) -> impl Iterator<Item = usize> + '_ {
        let d = self.d;
        let k = u16b(d, l);
        (0..u16b(d, l + 4) as usize).filter_map(move |i| { let o = l + u16b(d, l + 6 + i * 2) as usize; if k == kind { Some(o) } else if k == far && u16b(d, o + 2) == kind { Some(o + u32b(d, o + 4) as usize) } else { None } })
    }
    pub(super) fn covered(&self, o: usize, g: u16) -> Option<usize> {
        let d = self.d;
        let n = u16b(d, o + 2) as usize;
        let (mut lo, mut hi) = (0, n);
        if u16b(d, o) == 1 { while lo < hi { let m = (lo + hi) / 2; let v = u16b(d, o + 4 + m * 2); if v == g { return Some(m); } if v < g { lo = m + 1 } else { hi = m } } return None; }
        while lo < hi { let m = (lo + hi) / 2; let r = o + 4 + m * 6; if g < u16b(d, r) { hi = m } else if g > u16b(d, r + 2) { lo = m + 1 } else { return Some((u16b(d, r + 4) + g - u16b(d, r)) as usize); } }
        None
    }
    /// The glyph that takes the place of another one
    pub fn single(&self, script: &[u8; 4], feature: &[u8; 4], g: u16) -> Option<u16> {
        let d = self.d;
        let mut now = None;
        for l in self.lookups(script, feature).iter() { for o in self.parts(*l, 1, 7) {
            let x = now.unwrap_or(g);
            if let Some(i) = self.covered(o + u16b(d, o + 2) as usize, x) { now = Some(if u16b(d, o) == 1 { x.wrapping_add(u16b(d, o + 4)) } else { u16b(d, o + 6 + i * 2) }); break; }
        } }
        now
    }
    /// One glyph for the first ones of several, and for how many
    pub fn ligature(&self, script: &[u8; 4], feature: &[u8; 4], g: &[u16]) -> Option<(u16, usize)> {
        let d = self.d;
        for l in self.lookups(script, feature).iter() { for o in self.parts(*l, 4, 7) {
            let Some(i) = self.covered(o + u16b(d, o + 2) as usize, *g.first()?) else { continue };
            let s = o + u16b(d, o + 6 + i * 2) as usize;
            for k in 0..u16b(d, s) as usize {
                let e = s + u16b(d, s + 2 + k * 2) as usize;
                let n = u16b(d, e + 2) as usize;
                if n >= 1 && n <= g.len() && (1..n).all(|j| u16b(d, e + 2 + j * 2) == g[j]) { return Some((u16b(d, e), n)); }
            }
        } }
        None
    }
    /// The class of a glyph in a table of classes
    pub(super) fn class(&self, o: usize, g: u16) -> usize {
        let d = self.d;
        if u16b(d, o) == 1 { let s = u16b(d, o + 2); return if g >= s && g - s < u16b(d, o + 4) { u16b(d, o + 6 + (g - s) as usize * 2) as usize } else { 0 }; }
        let (mut lo, mut hi) = (0, u16b(d, o + 2) as usize);
        while lo < hi { let m = (lo + hi) / 2; let r = o + 4 + m * 6; if g < u16b(d, r) { hi = m } else if g > u16b(d, r + 2) { lo = m + 1 } else { return u16b(d, r + 4) as usize; } }
        0
    }
    /// How much farther from each other two glyphs stand than their widths say, in ems; mostly it is less than nothing
    pub fn pair(&self, script: &[u8; 4], a: u16, b: u16) -> f32 {
        if self.place == 0 && self.kern == 0 { return 0.; }
        let key = (a as u32) << 16 | b as u32;
        let at = (a as usize * 31 + b as usize) & 255;
        if let Some(x) = self.pairs.borrow().get(at).filter(|x| x.0 == key) { return x.1; }
        let v = self.find_pair(script, a, b);
        let mut p = self.pairs.borrow_mut();
        if p.is_empty() { p.resize(256, (0, 0.)); }
        p[at] = (key, v);
        v
    }
    fn find_pair(&self, script: &[u8; 4], a: u16, b: u16) -> f32 {
        let d = self.d;
        let ls = self.lookups(script, b"kern");
        if ls.is_empty() && self.kern != 0 {
            // old fonts have a plain table: both glyphs and the distance, in order
            let mut o = self.kern + 4;
            for _ in 0..u16b(d, self.kern + 2) {
                if u16b(d, o + 4) & 0xff07 == 1 {
                    let (mut lo, mut hi) = (0, u16b(d, o + 6) as usize);
                    let key = (a as u32) << 16 | b as u32;
                    while lo < hi { let m = (lo + hi) / 2; let r = o + 14 + m * 6; let k = u32b(d, r); if k == key { return i16b(d, r + 4) as f32 / self.upem; } if k < key { lo = m + 1 } else { hi = m } }
                }
                o += (u16b(d, o + 2) as usize).max(6);
            }
            return 0.;
        }
        let mut sum = 0.;
        'one: for l in ls.iter() { for o in self.parts(*l, 2, 9) {
            let Some(i) = self.covered(o + u16b(d, o + 2) as usize, a) else { continue };
            let (f, g) = (u16b(d, o + 4), u16b(d, o + 6));
            let (z, x) = ((f.count_ones() + g.count_ones()) as usize * 2, (f & 3).count_ones() as usize * 2);
            let v = |p: usize| if f & 4 != 0 { i16b(d, p + x) as f32 / self.upem } else { 0. };
            if u16b(d, o) == 1 {
                let t = o + u16b(d, o + 10 + i * 2) as usize;
                let (mut lo, mut hi) = (0, u16b(d, t) as usize);
                while lo < hi { let m = (lo + hi) / 2; let r = t + 2 + m * (2 + z); let q = u16b(d, r); if q == b { sum += v(r + 2); continue 'one; } if q < b { lo = m + 1 } else { hi = m } }
            } else {
                let (p, q) = (self.class(o + u16b(d, o + 8) as usize, a), self.class(o + u16b(d, o + 10) as usize, b));
                let (n, m) = (u16b(d, o + 12) as usize, u16b(d, o + 14) as usize);
                if p < n && q < m { sum += v(o + 16 + (p * m + q) * z); continue 'one; }
            }
        } }
        sum
    }
    /// Has the font forms of its own for a language that is written with Latin, Greek or Cyrillic letters?
    pub fn speaks(&self, lang: u8) -> bool {
        let (l, had) = self.lang.get();
        if l == lang { return had; }
        let (d, g) = (self.d, self.subst);
        let u = |o| u16b(d, o) as usize;
        let l = g + u(g + 4);
        let has = g != 0 && (0..u(l)).map(|i| l + 2 + i * 6).filter(|o| matches!(part(d, *o, *o + 4), b"latn" | b"cyrl" | b"grek")).map(|o| l + u(o + 4)).any(|s| (0..u(s + 2)).any(|i| part(d, s + 4 + i * 6, s + 8 + i * 6) == forms::LANGUAGES[lang as usize].1));
        self.lang.set((lang, has));
        has
    }
    /// The ligatures that a font always wants, and those that are left out where somebody has put space between the letters
    const JOINS: [&'static [&'static [u8; 4]]; 2] = [&[b"rlig"], &[b"liga", b"clig"]];
    /// Of how many letters a ligature that begins with this one can be; 0: none begins with it. Fonts of icons have one for the whole name of an icon. `free`: letters stand as close as the font wants
    fn joins(&self, c: u32, free: bool) -> usize {
        if c >= 128 || self.subst == 0 { return 0; }
        let (m, long) = self.joins.get().unwrap_or_else(|| {
            let (d, mut m, mut long) = (self.d, [0u128; 2], 0);
            for (k, names) in Self::JOINS.iter().enumerate() { for q in names.iter() { for l in self.lookups(b"latn", q).iter() { for o in self.parts(*l, 4, 7) {
                let v = o + u16b(d, o + 2) as usize;
                for c in 33..127 {
                    let Some(i) = self.covered(v, self.ascii[c]) else { continue };
                    m[k] |= 1 << c;
                    let s = o + u16b(d, o + 6 + i * 2) as usize;
                    for j in 0..u16b(d, s) as usize { long = long.max(u16b(d, s + u16b(d, s + 2 + j * 2) as usize + 2)); }
                }
            } } } }
            self.joins.set(Some((m, long)));
            (m, long)
        });
        if (m[0] | if free { m[1] } else { 0 }) >> c & 1 != 0 { long as usize } else { 0 }
    }
    /// PNG strike of a colour glyph: (png, bearing x, bearing y, ppem)
    pub fn color(&self, g: u16) -> Option<(&'static [u8], f32, f32, f32)> {
        let (l, t) = self.cbdt;
        if l == 0 { return None; }
        let d = self.d;
        let s = l + 8;
        let (ia, ni, ppem) = (l + u32b(d, s) as usize, u32b(d, s + 8) as usize, u8b(d, s + 45) as f32);
        for i in 0..ni {
            let e = ia + i * 8;
            let (f, z) = (u16b(d, e), u16b(d, e + 2));
            if g < f || g > z { continue; }
            let h = ia + u32b(d, e + 4) as usize;
            let (ifm, imf, off) = (u16b(d, h), u16b(d, h + 2), u32b(d, h + 4) as usize);
            let k = (g - f) as usize;
            let (a, b) = match ifm { 1 => (u32b(d, h + 8 + k * 4), u32b(d, h + 12 + k * 4)), 3 => (u16b(d, h + 8 + k * 2) as u32, u16b(d, h + 10 + k * 2) as u32), _ => return None };
            if a == b { return None; }
            let p = t + off + a as usize;
            let (bx, by, hs) = match imf { 17 => (u8b(d, p + 2) as i8 as f32, u8b(d, p + 3) as i8 as f32, 5), 18 => (u8b(d, p + 2) as i8 as f32, u8b(d, p + 3) as i8 as f32, 8), _ => return None };
            let n = u32b(d, p + hs) as usize;
            return Some((part(d, p + hs + 4, p + hs + 4 + n), bx, by, ppem));
        }
        None
    }
}
struct Cs { st: Vec<f32>, x: f32, y: f32, hints: usize, wid: bool, open: bool }
impl Cs {
    fn line(&mut self, a: f32, b: f32, o: &mut Path) { self.x += a; self.y += b; o.line_to(self.x, self.y); }
    fn curve(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, o: &mut Path) { let (x1, y1) = (self.x + a, self.y + b); let (x2, y2) = (x1 + c, y1 + d); self.x = x2 + e; self.y = y2 + f; o.cubic_to(x1, y1, x2, y2, self.x, self.y); }
}

pub struct Family { pub fonts: Vec<Rc<Font>> }
impl Family {
    pub fn pick(&self, weight: u16, italic: bool) -> (Rc<Font>, bool, bool) {
        let sc = |f: &Rc<Font>| (f.weight as i32 - weight as i32).abs() + if f.italic != italic { 1000 } else { 0 };
        let f = self.fonts.iter().min_by_key(|f| sc(f)).unwrap().clone();
        let (b, i) = (weight >= 600 && (weight as i32 - f.weight as i32) >= 200, italic && !f.italic);
        (f, b, i)
    }
}
/// What a Typeface points to: families in fallback order plus a style.
pub struct Face { pub fams: Vec<Rc<Family>>, pub weight: u16, pub italic: bool }

/// A positioned glyph. `at`: the number of its font in the run (the lowest four bits), and how far below the line it stands, in thousandths of an em
#[derive(Clone, Copy, Debug)]
pub struct G { pub g: u16, at: u16, pub x: f32 }
impl G {
    pub fn new(g: u16, f: usize, x: f32, y: f32) -> G { G { g, at: f as u16 & 15 | (((y * 1000.).round() as i32).clamp(-2048, 2047) << 4) as u16, x } }
    pub fn f(&self) -> usize { (self.at & 15) as usize }
    pub fn y(&self) -> f32 { (self.at as i16 >> 4) as f32 / 1000. }
    pub fn key(&self) -> u64 { (self.g as u64) << 48 | (self.at as u64) << 32 | self.x.to_bits() as u64 }
}
pub struct Run { pub gs: Vec<G>, pub fonts: Vec<(Rc<Font>, bool, bool)>, pub width: f32, pub size: f32, pub sx: f32, pub skew: f32 }

/// How a text runs: all of it one way (somebody has cut it already), or as its letters say
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way { One(bool), Look(Base) }

/// Chinese characters, and what looks different beside them in each language
const HAN: &[(u32, u32)] = &[(0x2e80, 0x9fff), (0xf900, 0xfaff), (0xfe10, 0xfe1f), (0xfe30, 0xfe4f), (0xff00, 0xffef), (0x20000, 0x3ffff)];
type Slot = Option<Option<Rc<Font>>>;
/// Fonts for what the font of a text does not have: ranges of characters, a font of the image, and otherwise one of the computer for a script
pub struct Shaper { pub fallback: Vec<(&'static [(u32, u32)], &'static str, &'static str, Slot)>, /* the same for all other scripts, by their names */ more: Vec<(Script, Option<Rc<Font>>)>, pub load: Option<Box<dyn Fn(&str, &str) -> Option<Rc<Font>>>>,
    /* units of the last text whose glyphs are not from its first font: from, to, number of the font in the run */ pub other: Vec<(u32, u32, u16)> }
impl Default for Shaper {
    fn default() -> Shaper {
        fn f(r: &'static [(u32, u32)], p: &'static str, s: &'static str) -> (&'static [(u32, u32)], &'static str, &'static str, Slot) { (r, p, s, None) }
        Shaper { load: None, other: vec![], more: vec![], fallback: vec![
            f(&[(0x1f000, 0x1faff), (0x2600, 0x27bf), (0x2300, 0x23ff), (0x2b00, 0x2bff), (0xfe0f, 0xfe0f), (0x1f1e6, 0x1f1ff), (0x200d, 0x200d), (0x20e3, 0x20e3)], "/system/fonts/NotoColorEmoji.ttf", "emoji"),
            f(&[(0x3040, 0x30ff), (0x31f0, 0x31ff), (0xff65, 0xff9f), (0x1b000, 0x1b16f)], "/system/fonts/NotoSansCJK-Regular.ttc", "kana"),
            f(&[(0x1100, 0x11ff), (0x3130, 0x318f), (0xa960, 0xa97f), (0xac00, 0xd7ff), (0xffa0, 0xffdc)], "", "hangul"),
            f(HAN, "", "han"), f(HAN, "", "hant"), f(HAN, "", "kana"), f(HAN, "", "hangul"), f(HAN, "", "rare"),
            f(&[(0x600, 0x6ff), (0x750, 0x77f), (0x8a0, 0x8ff), (0xfb50, 0xfdff), (0xfe70, 0xfeff)], "/system/fonts/NotoNaskhArabicUI-Regular.ttf", "arabic"),
            f(&[(0x590, 0x5ff), (0xfb1d, 0xfb4f)], "/system/fonts/NotoSansHebrew-Regular.ttf", "hebrew"),
            f(&[(0xe00, 0xe7f)], "/system/fonts/NotoSansThaiUI-Regular.ttf", "thai"),
            f(&[(0x900, 0x97f), (0x1cd0, 0x1cff), (0xa8e0, 0xa8ff)], "/system/fonts/NotoSansDevanagariUI-Regular.otf", "devanagari"),
            f(&[(0x980, 0x9ff)], "", "bengali"), f(&[(0xa00, 0xa7f)], "", "gurmukhi"), f(&[(0xa80, 0xaff)], "", "gujarati"), f(&[(0xb00, 0xb7f)], "", "oriya"), f(&[(0xb80, 0xbff)], "", "tamil"),
            f(&[(0xc00, 0xc7f)], "", "telugu"), f(&[(0xc80, 0xcff)], "", "kannada"), f(&[(0xd00, 0xd7f)], "", "malayalam"), f(&[(0xd80, 0xdff)], "", "sinhala"), f(&[(0xe80, 0xeff)], "", "lao"),
            f(&[(0x1000, 0x109f), (0xa9e0, 0xa9ff), (0xaa60, 0xaa7f)], "", "myanmar"), f(&[(0x1200, 0x139f), (0x2d80, 0x2ddf), (0xab00, 0xab2f)], "", "ethiopic"), f(&[(0x1780, 0x17ff), (0x19e0, 0x19ff)], "", "khmer"),
            f(&[(0x2000, 0x2bff), (0x1d400, 0x1d7ff)], "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf", ""),
        ] }
    }
}
impl Shaper {
    /// A font that has a character which the font of the text does not have. `lang`: Chinese characters look different in each language.
    fn fall(&mut self, c: u32, lang: u8) -> Option<Rc<Font>> {
        fn slot(load: &Option<Box<dyn Fn(&str, &str) -> Option<Rc<Font>>>>, f: &mut (&'static [(u32, u32)], &'static str, &'static str, Slot), c: u32) -> Option<Rc<Font>> {
            if f.3.is_none() { f.3 = Some(load.as_ref().and_then(|l| l(f.1, f.2))); }
            f.3.clone().flatten().filter(|f| f.glyph(c) != 0)
        }
        let within = |r: &[(u32, u32)]| r.iter().any(|x| c >= x.0 && c <= x.1);
        if lang != 0 && within(HAN) {
            let own = match forms::LANGUAGES[lang as usize].0 { "ja" => "kana", "ko" => "hangul", "zh-Hant" | "zh-HK" => "hant", _ => "" };
            if let Some(f) = self.fallback.iter_mut().find(|f| f.2 == own && f.0 == HAN).and_then(|f| slot(&self.load, f, c)) { return Some(f); }
        }
        for f in self.fallback.iter_mut() { if within(f.0) { if let Some(f) = slot(&self.load, f, c) { return Some(f); } } }
        if c < 0x370 { return None; }
        for s in [crate::uchar::script(c), *b"any "] {
            let i = self.more.iter().position(|m| m.0 == s).unwrap_or_else(|| { let f = self.load.as_ref().and_then(|l| l("", std::str::from_utf8(&s).unwrap())); self.more.push((s, f)); self.more.len() - 1 });
            if let Some(f) = self.more[i].1.as_ref().filter(|f| f.glyph(c) != 0) { return Some(f.clone()); }
        }
        None
    }
    /// The font and the glyph for a character: number of the font in `r`
    fn find(&mut self, r: &mut Run, face: &Face, want: u16, lang: u8, c: u32) -> Option<(usize, u16)> {
        let c = if matches!(c, 0xd800..=0xdfff) { 0xfffd } else { c };
        if let Some(f) = r.fonts.first() { let g = f.0.glyph(c); if g != 0 { return Some((0, g)); } }
        for fam in &face.fams { let (f, b, it) = fam.pick(want, face.italic); let g = f.glyph(c); if g != 0 { return put(r, f, b, it).map_or(Some((0, 0)), |i| Some((i, g))); } }
        if let Some(f) = self.fall(c, lang) { let g = f.glyph(c); let b = want >= 600 && !f.is_color(); return put(r, f, b, false).map_or(Some((0, 0)), |i| Some((i, g))); }
        // nobody has it: the box of the first font
        (!r.fonts.is_empty()).then_some((0, 0))
    }
    fn note(&mut self, from: usize, to: usize, font: usize) { match self.other.last_mut() { Some(l) if l.1 as usize == from && l.2 as usize == font => l.1 = to as u32, _ => self.other.push((from as u32, to as u32, font as u16)) } }
    /// The picture of a character that letters have too, such as a digit on a key
    fn emoji(&mut self, r: &mut Run, c: u32) -> Option<(usize, u16)> {
        let f = self.fall(0x1f600, 0).filter(|f| f.is_color())?;
        let g = f.glyph(c);
        if g == 0 { return None; }
        Some((put(r, f, false, false)?, g))
    }
    /// Flags, families and colours of skin are several characters that make one picture: its glyph and how many units it takes. `g`: the glyph of the first character, which takes `n` units
    fn picture(f: &Font, t: &[u16], i: usize, n: usize, g: u16) -> Option<(u16, usize)> {
        // the glyphs and where their characters end; a second time with the characters that ask for a picture
        let c = unit(t, i).0;
        let (mut gs, mut all, mut j) = (vec![(g, i + n)], vec![(g, i + n)], i + n);
        while j < t.len() && gs.len() < 12 {
            let (d, m) = unit(t, j);
            let last = unit(t, if j > 1 && t[j - 1] & 0xfc00 == 0xdc00 { j - 2 } else { j - 1 }).0;
            if d == 0xfe0f { j += m; gs.last_mut().unwrap().1 = j; all.push((f.glyph(d), j)); continue; }
            let ok = d == 0x200d || last == 0x200d || d == 0x20e3 || matches!(d, 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f) || matches!(d, 0x1f1e6..=0x1f1ff) && matches!(c, 0x1f1e6..=0x1f1ff) && gs.len() == 1;
            if !ok { break; }
            j += m;
            gs.push((f.glyph(d), j));
            all.push((f.glyph(d), j));
        }
        let one = |v: &[(u16, usize)]| if v.len() > 1 { f.ligature(b"DFLT", b"ccmp", &v.iter().map(|x| x.0).collect::<Vec<_>>()).map(|(q, u)| (q, v[u - 1].1 - i)) } else { None };
        one(&gs).or_else(|| one(&all))
    }
    /// Lay out a part of a UTF-16 text; what is around it matters where letters join. `adv`, if given, gets one advance per unit.
    pub fn shape(&mut self, all: &[u16], part: std::ops::Range<usize>, p: &super::paint::Paint, face: &Face, mut adv: Option<&mut Vec<f32>>, way: Way) -> Run {
        self.other.clear();
        let t = &all[part.clone()];
        // some languages have forms of their own of letters that others have, too
        let own = p.lang != 0 && face.fams.first().is_some_and(|f| f.pick(face.weight, face.italic).0.speaks(p.lang));
        if own || matches!(way, Way::One(true) | Way::Look(Base::Right | Base::Ask(true))) || script::special(t) { return self.mixed(all, part, p, face, adv, way); }
        let mut x = 0f32;
        let mut i = 0;
        let (k, whole) = scale(p);
        let want = face.weight.max(if p.flags & super::paint::F_BOLD != 0 { 700 } else { 0 });
        // the first font is always the one of the text, or letters behind a picture would come from the font of the picture
        let mut r = Run { gs: Vec::with_capacity(t.len()), fonts: face.fams.first().map(|f| f.pick(want, face.italic)).into_iter().collect(), width: 0., size: p.size, sx: p.sx, skew: p.skew };
        let ls = p.letter * k;
        let on = |f: &[u8; 4]| p.features.as_ref().and_then(|v| v.iter().rev().find(|x| x.0 == *f)).map_or(true, |x| x.1 != 0);
        let (joined, paired) = (p.letter.abs() <= 0.03 && on(b"liga"), on(b"kern"));
        // the letter before this one in the same word: its font, its glyph and its place
        let mut last: Option<(usize, u16, usize)> = None;
        while i < t.len() {
            let (c, mut n) = unit(t, i);
            let mut a = 0.;
            let mut now = None;
            if !hidden(c) {
                let key = i + n < t.len() && (t[i + n] == 0xfe0f || t[i + n] == 0x20e3);
                if let Some((mut fi, mut g)) = if key { self.emoji(&mut r, c) } else { None }.or_else(|| self.find(&mut r, face, want, p.lang, c)) {
                    let mut f = r.fonts[fi].0.clone();
                    if f.is_color() && i + n < t.len() {
                        if let Some(x) = Self::picture(&f, t, i, n, g) { (g, n) = x; }
                        // a digit alone stays a letter
                        else if c < 0x80 { if let Some(x) = self.find(&mut r, face, want, p.lang, c) { (fi, g) = x; f = r.fonts[fi].0.clone(); } }
                    } else if !f.is_color() {
                        if let Some(v) = &p.features { for (q, on) in v.iter() { if *on != 0 { if let Some(q) = f.single(script_of(c), q, g) { g = q; } } } }
                        // an f and an i are one glyph in many fonts
                        let long = f.joins(c, joined);
                        if long > 0 {
                            let v: Vec<u16> = t[i..t.len().min(i + long)].iter().take_while(|c| (33..127).contains(*c)).map(|c| f.glyph(*c as u32)).collect();
                            if let Some(x) = Font::JOINS[..1 + joined as usize].iter().flat_map(|q| q.iter()).find_map(|q| f.ligature(b"latn", q, &v)) { (g, n) = x; }
                        }
                    }
                    a = f.advance(g) * k;
                    if whole && !r.fonts[fi].2 && !f.is_color() { a = (a + 0.5).floor(); }
                    if fi != 0 { self.note(i, i + n, fi); }
                    if c == 32 || c == 0xa0 { a += p.word; } else {
                        if !f.is_color() && !matches!(c, 0x2000..=0x200a | 0x3000 | 0x3400..=0x9fff) {
                            if let Some((_, lg, at)) = last.filter(|l| l.0 == fi && paired) {
                                let s = f.pair(script_of(c), lg, g) * k;
                                if s != 0. { x += s; if let Some(v) = adv.as_deref_mut() { v[at] += s; } }
                            }
                            now = Some((fi, g, i));
                        }
                        r.gs.push(G::new(g, fi, x + ls / 2., 0.));
                    }
                    a += ls;
                }
            }
            last = now;
            if let Some(v) = adv.as_deref_mut() { v.push(a); for _ in 1..n { v.push(0.); } }
            x += a;
            i += n;
        }
        r.width = x;
        r
    }
    /// Text of scripts that have rules, and of both directions: it is cut into parts of one direction, one font and one script, and each is shaped
    fn mixed(&mut self, all: &[u16], part: std::ops::Range<usize>, p: &super::paint::Paint, face: &Face, adv: Option<&mut Vec<f32>>, way: Way) -> Run {
        let t = &all[part.clone()];
        let (k, whole) = scale(p);
        let want = face.weight.max(if p.flags & super::paint::F_BOLD != 0 { 700 } else { 0 });
        // the first font is always the one of the text, or letters behind a picture would come from the font of the picture
        let mut r = Run { gs: Vec::with_capacity(t.len()), fonts: face.fams.first().map(|f| f.pick(want, face.italic)).into_iter().collect(), width: 0., size: p.size, sx: p.sx, skew: p.skew };
        let mut cs: Vec<(u32, u32)> = Vec::with_capacity(t.len());
        let mut i = 0;
        while i < t.len() { let (c, n) = unit(t, i); cs.push((match c { 0xd800..=0xdfff => 0xfffd, 0..=31 | 0x2028 | 0x2029 => 0x200b, c => c }, i as u32)); i += n; }
        let runs = match way { Way::One(b) => vec![(0, cs.len(), b)], Way::Look(b) => super::bidi::parts(&cs.iter().map(|c| c.0).collect::<Vec<_>>(), b) };
        // what each character is drawn with: the number of its font (or a picture, which is one glyph), and its script
        const PICTURE: usize = 1 << 8;
        let mut with: Vec<(usize, Script)> = Vec::with_capacity(cs.len());
        let mut pictures: Vec<(usize, u16)> = vec![];
        let mut i = 0;
        while i < cs.len() {
            let (c, at) = (cs[i].0, cs[i].1 as usize);
            let before = with.last().copied().filter(|w| w.0 < PICTURE);
            let s = crate::uchar::script(c);
            let next = cs.get(i + 1).map_or(0, |c| c.0);
            let has = |f: usize| r.fonts[f].0.glyph(c) != 0;
            let mark = matches!(crate::uchar::kind(c), 6..=8);
            // what one does not see, marks and signs between words stay with what is before them
            if let Some(w) = before { if hidden(c) || (mark || matches!(c, 0x21 | 0x2c..=0x2e | 0x3a | 0x3b | 0x3f | 0xa0 | 0x2010 | 0x2011 | 0x202f)) && has(w.0) { with.push((w.0, if s == INHERITED { COMMON } else { s })); i += 1; continue; } }
            let key = next == 0xfe0f || next == 0x20e3;
            let Some((f, g)) = if key { self.emoji(&mut r, c) } else { None }.or_else(|| self.find(&mut r, face, want, p.lang, c)) else { with.push((0, s)); i += 1; continue };
            if r.fonts[f].0.is_color() {
                let n = unit(t, at).1;
                let (mut g, mut n, mut f) = (g, n, f);
                if let Some(x) = Self::picture(&r.fonts[f].0, t, at, n, g) { (g, n) = x; } else if c < 0x80 { if let Some(x) = self.find(&mut r, face, want, p.lang, c) { (f, g) = x; } }
                if r.fonts[f].0.is_color() { pictures.push((i, g)); while i < cs.len() && (cs[i].1 as usize) < at + n { with.push((f | PICTURE, COMMON)); i += 1; } continue; }
            }
            // a mark goes with its letter, if there is a font for both
            if mark && before.is_some_and(|w| w.0 != f && r.fonts[f].0.glyph(cs[i - 1].0) != 0) { with[i - 1].0 = f; }
            with.push((f, if s == INHERITED { COMMON } else { s }));
            i += 1;
        }
        // what belongs to no script goes with the one before it, or else with the one behind it
        let mut last = COMMON;
        for w in &mut with { if w.1 == COMMON { w.1 = last; } else { last = w.1; } }
        if let Some(f) = with.iter().map(|w| w.1).find(|s| *s != COMMON) { for w in &mut with { if w.1 != COMMON { break; } w.1 = f; } }
        // letters beside a part that may join its own
        let see = |c: &u32| crate::uchar::joins(*c) != 3;
        let around = |a: usize, e: usize| -> (u32, u32) {
            let whole = |t: &[u16]| -> Vec<u32> { char::decode_utf16(t.iter().copied()).map(|c| c.map_or(0, |c| c as u32)).collect() };
            (cs[..a].iter().rev().map(|c| c.0).take(5).find(see).or_else(|| if a > 5 { None } else { whole(&all[part.start.saturating_sub(6)..part.start]).into_iter().rev().find(see) }).unwrap_or(0),
                cs[e..].iter().map(|c| c.0).take(5).find(see).or_else(|| if e + 5 < cs.len() { None } else { whole(&all[part.end..all.len().min(part.end + 6)]).into_iter().find(see) }).unwrap_or(0))
        };
        // letters that stand apart are not written as one
        let user = if p.letter.abs() > 0.03 { let mut v = vec![(*b"liga", 0), (*b"clig", 0)]; if let Some(f) = &p.features { v.extend(f.iter()); } Some(Rc::new(v)) } else { p.features.clone() };
        let ls = p.letter * k;
        let mut w = vec![0f32; t.len()];
        let mut x = 0f32;
        for (from, to, back) in runs {
            let mut parts: Vec<(usize, usize)> = vec![];
            for i in from..to { match parts.last_mut() { Some(q) if with[q.0] == with[i] && (with[i].0 < PICTURE || !pictures.iter().any(|q| q.0 == i)) => q.1 = i + 1, _ => parts.push((i, i + 1)) } }
            if back { parts.reverse(); }
            for (a, e) in parts {
                let fi = with[a].0 & PICTURE - 1;
                let f = r.fonts[fi].0.clone();
                if fi != 0 { self.note(cs[a].1 as usize, cs.get(e).map_or(t.len(), |c| c.1 as usize), fi); }
                if with[a].0 >= PICTURE {
                    let Some(q) = pictures.iter().find(|q| q.0 == a) else { continue };
                    r.gs.push(G::new(q.1, fi, x + ls / 2., 0.));
                    let n = f.advance(q.1) * k + ls;
                    w[cs[a].1 as usize] = n;
                    x += n;
                    continue;
                }
                let plain = whole && !r.fonts[fi].2;
                let u = k / f.upem;
                let v = forms::shape(&f, &cs[a..e], &with[a].1, p.lang, back, &user, around(a, e));
                let mut i = 0;
                while i < v.len() {
                    // all glyphs that come from the same letters
                    let e = (i..v.len()).find(|j| v[*j].cl != v[i].cl).unwrap_or(v.len());
                    let at = v[i].cl as usize;
                    let c = unit(t, at).0;
                    let from = x;
                    let seen = v[i..e].iter().any(|g| g.g != u16::MAX);
                    if seen { x += ls / 2.; }
                    for g in &v[i..e] {
                        if g.g != u16::MAX && c != 32 && c != 0xa0 { r.gs.push(G::new(g.g, fi, x + g.x as f32 * u, -g.y as f32 / f.upem)); }
                        let b = g.base as f32 * u;
                        x += if plain { (b + 0.5).floor() } else { b } + (g.adv - g.base) as f32 * u;
                    }
                    if seen { x += ls / 2.; }
                    if c == 32 || c == 0xa0 { x += p.word; }
                    w[at] += x - from;
                    i = e;
                }
            }
        }
        if let Some(v) = adv { v.extend(w); }
        r.width = x;
        r
    }
}
/// The number of a font in a run, which has room for sixteen
fn put(r: &mut Run, f: Rc<Font>, b: bool, i: bool) -> Option<usize> { match r.fonts.iter().position(|q| q.0.id == f.id) { None if r.fonts.len() > 15 => None, None => { r.fonts.push((f, b, i)); Some(r.fonts.len() - 1) } q => q } }
/// How large letters are laid out, and whether each takes whole pixels, as Android has it unless somebody asks for more
fn scale(p: &super::paint::Paint) -> (f32, bool) {
    if p.flags & super::paint::F_LINEAR != 0 { return (p.size * p.sx, false); }
    (p.size.trunc() * p.sx, !p.loose && p.skew == 0.)
}
/// The script of a letter, as fonts call it
fn script_of(c: u32) -> &'static [u8; 4] { match c { 0x370..=0x3ff | 0x1f00..=0x1fff => b"grek", 0x400..=0x52f => b"cyrl", _ => b"latn" } }
/// A character and how many units it takes
pub fn unit(t: &[u16], i: usize) -> (u32, usize) { let c = t[i] as u32; if c & 0xfc00 == 0xd800 && i + 1 < t.len() && t[i + 1] & 0xfc00 == 0xdc00 { (0x10000 + ((c - 0xd800) << 10) + (t[i + 1] as u32 - 0xdc00), 2) } else { (c, 1) } }
fn hidden(c: u32) -> bool { matches!(c, 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0xfe00..=0xfe0f | 0xfeff | 0xad | 0x34f | 0x61c | 0x180b..=0x180e | 0xe0100..=0xe01ef) || c < 32 }

/// Rasterised glyphs, newest first out when the budget is spent.
#[derive(Default)]
pub struct Cache { map: crate::vm::Map<(u32, u16, u32, u8, u16), Rc<Mask>>, bytes: usize }
impl Cache {
    pub fn get(&mut self, f: &Rc<Font>, g: u16, m: &Matrix, bold: bool, sub: u8) -> Rc<Mask> {
        // only uniform upright text is cached; everything else is drawn as a path
        let sz = (m.0[0] * 64.) as u32;
        let key = (f.id, g, sz, sub | (bold as u8) << 4, (m.0[1] * 64.) as i16 as u16);
        if let Some(x) = self.map.get(&key) { return x.clone(); }
        let mut mm = *m;
        mm.0[2] = sub as f32 / 4.;
        mm.0[5] = 0.;
        let o = f.outline(g);
        let mut polys = o.flatten(&mm, 0.15);
        if bold {
            // thicken: the stroke must wind the same way as the outline
            let area: f32 = polys.iter().map(|(p, _)| (0..p.len()).map(|i| { let (a, b) = (p[i], p[(i + 1) % p.len()]); a.0 * b.1 - b.0 * a.1 }).sum::<f32>()).sum();
            for (mut p, c) in o.stroke(1. / 24., 0, 1, 4., 0.01).flatten(&mm, 0.15) { if area < 0. { p.reverse(); } polys.push((p, c)); }
        }
        let k = Rc::new(Mask::of(&polys, false, &IRect::new(-4096, -4096, 4096, 4096)));
        if self.bytes > 384 << 10 { self.map.clear(); self.bytes = 0; }
        self.bytes += k.d.len() + 96;
        self.map.insert(key, k.clone());
        k
    }
    pub fn clear(&mut self) { self.map = Default::default(); self.bytes = 0; }
}
thread_local! { pub static CACHE: RefCell<Cache> = RefCell::new(Cache::default()); }

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::paint::*;
    /// Needs a system image: TINYDROID_SYS=<image>
    fn font(n: &str) -> Option<Rc<Font>> {
        let p = std::env::var("TINYDROID_SYS").ok()?;
        let d: &'static [u8] = Box::leak(std::fs::read(format!("{p}/system/fonts/{n}")).unwrap().into_boxed_slice());
        Some(Rc::new(Font::open(d, 0, n, 1).unwrap()))
    }
    /// A font of icons, made for this: "home" and "home_work" are pictures that it always wants, "work" is one only if nobody has put space between the letters
    #[test]
    fn names_of_icons() {
        let f = Rc::new(Font::open(include_bytes!("icons.ttf"), 0, "icons", 1).unwrap());
        let face = Face { fams: vec![Rc::new(Family { fonts: vec![f.clone()] })], weight: 400, italic: false };
        let look = |s: &str, letter: f32, way: Way| { let t: Vec<u16> = s.encode_utf16().collect(); let mut v = vec![]; let r = Shaper::default().shape(&t, 0..t.len(), &Paint { size: 20., letter, ..Default::default() }, &face, Some(&mut v), way); (r.gs.iter().map(|g| g.g).collect::<Vec<_>>(), v.iter().filter(|a| **a > 0.).count()) };
        let run = |s: &str, letter: f32| look(s, letter, Way::One(false));
        let (work, home) = (f.ng - 1, f.ng - 2);
        assert_eq!(run("home", 0.), (vec![home], 1));
        assert_eq!(run("home_work", 0.), (vec![work], 1));
        assert_eq!(run("home_work", 0.1).0, [work]);
        assert_eq!(run("home_wor", 0.).0.len(), 5);
        assert_eq!(run("work", 0.).0, [home]);
        assert_eq!(run("work", 0.1).0.len(), 4);
        assert_eq!(run("homehome", 0.).0, [home, home]);
        // a view that runs from right to left asks the rules for all scripts, and they know these pictures, too
        for (s, g) in [("home", home), ("home_work", work)] { assert_eq!(look(s, 0., Way::Look(Base::Right)), (vec![g], 1)); }
    }
    #[test]
    fn letters_next_to_letters() {
        let Some(f) = font("Roboto-Regular.ttf") else { return };
        let face = Face { fams: vec![Rc::new(Family { fonts: vec![f.clone()] })], weight: 400, italic: false };
        let run = |s: &str, p: &Paint| { let t: Vec<u16> = s.encode_utf16().collect(); let mut v = vec![]; let r = Shaper::default().shape(&t, 0..t.len(), p, &face, Some(&mut v), Way::One(false)); assert_eq!(v.len(), t.len()); assert!((v.iter().sum::<f32>() - r.width).abs() < 0.01); (r, v) };
        let p = Paint { size: 28., ..Default::default() };
        let g = |c: char| f.glyph(c as u32);
        // whole pixels each, unless somebody wants the truth
        let (r, v) = run("no", &p);
        assert_eq!(v, [(f.advance(g('n')) * 28.).round(), (f.advance(g('o')) * 28.).round()]);
        assert_eq!(r.gs[1].x, v[0]);
        assert_eq!(run("no", &Paint { size: 28.7, ..p.clone() }).1, v);
        assert_eq!(run("n", &Paint { size: 28.7, flags: F_LINEAR, ..p.clone() }).1, [f.advance(g('n')) * 28.7]);
        // an A stands nearer to a V, but not across a space
        assert!(f.pair(b"latn", g('A'), g('V')) < -0.01 && f.pair(b"latn", g('n'), g('n')) == 0.);
        assert_eq!(run("AV", &p).1[0], (f.advance(g('A')) * 28.).round() + f.pair(b"latn", g('A'), g('V')) * 28.);
        assert_eq!(run("AV", &Paint { features: Some(Rc::new(vec![(*b"kern", 0)])), ..p.clone() }).1[0], (f.advance(g('A')) * 28.).round());
        assert_eq!(run("T o", &p).1[0], (f.advance(g('T')) * 28.).round());
        // f and i are one glyph, unless the letters stand apart
        let (r, v) = run("affib", &p);
        assert_eq!((r.gs.len(), r.gs[1].g, &v[2..4]), (3, f.glyph(0xfb03), &[0f32, 0.][..]));
        assert_eq!(run("affib", &Paint { letter: 0.1, ..p.clone() }).0.gs.len(), 5);
        // a sign makes one glyph with its letter if the font has it, and sits on it if not
        let (r, v) = run("e\u{301}x\u{301}\u{323}", &p);
        assert_eq!((r.gs[0].g, v[1], v[3], v[4]), (f.glyph(0xe9), 0., 0., 0.));
        assert_eq!(r.gs.iter().map(|g| g.g).collect::<Vec<_>>(), [f.glyph(0xe9), g('x'), f.glyph(0x323), f.glyph(0x301)]);
        assert!(r.gs[2].x > v[0] && r.gs[2].x < v[0] + v[2] + 14.);
        // small capitals are other glyphs
        assert_ne!(run("a", &Paint { features: Some(Rc::new(vec![(*b"smcp", 1)])), ..p.clone() }).0.gs[0].g, g('a'));
        // half a character
        let mut v = vec![];
        let r = Shaper::default().shape(&[0xdc00, 65], 0..2, &p, &face, Some(&mut v), Way::One(false));
        assert_eq!((r.gs[0].g, r.gs.len()), (f.glyph(0xfffd), 2));
    }
}
