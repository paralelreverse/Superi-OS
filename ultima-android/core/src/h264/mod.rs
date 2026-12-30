//! H.264 video, Baseline to High: progressive frames, 4:2:0, 8 bits, everything a
//! phone's camera or a video service sends. It keeps little memory (pictures have no
//! borders, macroblock data exists once) and can be interrupted: `work` decodes some
//! macroblocks and returns, so that the one thread there is can also move the screen.
//!
pub(crate) mod entropy;
mod mb;
mod pixels;
pub(crate) mod tables;
use entropy::*;
pub use crate::video::*;
use std::rc::Rc;
use tables::*;
/// avcC, the setup record of MP4 files: bytes of a length, and the parameter sets with start codes
pub fn config(d: &[u8]) -> (usize, Vec<u8>) {
    let mut o = vec![];
    if d.len() < 7 { return (4, o); }
    let mut i = 5;
    // sizes of two bytes before each parameter set
    for k in 0..2 {
        if i >= d.len() { break; }
        let m = if k == 0 { d[i] & 31 } else { d[i] };
        i += 1;
        for _ in 0..m { if i + 2 > d.len() { break; } let l = (d[i] as usize) << 8 | d[i + 1] as usize; i += 2; if i + l > d.len() { break; } o.extend([0, 0, 0, 1]); o.extend(&d[i..i + l]); i += l; }
    }
    ((d[4] & 3) as usize + 1, o)
}
/// Vectors, and the pictures they point into: place in `ids`, and FIRST if it was number 0 in the list. 255: none
#[derive(Default)]
struct Motion { mv: Vec<[i16; 2]>, r: Vec<u8>, ids: Vec<u32>, /* of each 4x4 block, not of each quarter */ fine: bool }
const FIRST: u8 = 128;
/// Scaling lists of 8x8 blocks, plain and multiplied with the quantiser steps.
#[derive(Clone)]
struct L8([[u8; 64]; 2]);
impl Default for L8 { fn default() -> L8 { L8([[16; 64]; 2]) } }
#[derive(Clone)]
struct S8([[[u16; 64]; 6]; 2]);
impl Default for S8 { fn default() -> S8 { S8([[[0; 64]; 6]; 2]) } }
#[derive(Default, Clone)]
struct Sps { mw: usize, mh: usize, crop: [usize; 4], fnum_bits: u32, poc_type: u32, poc_bits: u32, delta_zero: bool, off_non_ref: i32, off_tb: i32, cycle: Vec<i32>, refs: usize, gaps: bool, infer8: bool, reorder: Option<usize>, dpb: usize, full: bool, bt709: bool, l4: [[u8; 16]; 6], l8: L8, lists: bool, profile: u32 }
#[derive(Default, Clone)]
struct Pps { sps: usize, cabac: bool, bottom: bool, nref: [usize; 2], weighted: bool, bipred: u32, qp: i32, cqp: [i32; 2], deblock: bool, constrained: bool, redundant: bool, t8: bool, ls4: Box<[[[u16; 16]; 6]; 6]>, ls8: Box<S8> }

#[derive(Clone, Copy, Default)]
struct Weight { on: bool, w: [i32; 3], o: [i32; 3] }
/// A slice while it is being decoded.
#[derive(Default)]
struct Slice {
    b: Bits, c: Cabac, sps: Rc<Sps>, pps: Rc<Pps>, kind: u8, // 0 P, 1 B, 2 I
    mb: usize, qp: i32, dqp: bool, run: i32, idr: bool, refd: bool,
    nref: [usize; 2], refs: [Vec<Rc<Frame>>; 2], rid: [Vec<u8>; 2], long: [Vec<bool>; 2],
    spatial: bool, log: [u32; 2], wt: [Vec<Weight>; 2], imp: Vec<[i32; 32]>, dsf: Vec<i32>,
    num: u16, fnum: i32, poc: i32, /* coefficients of a macroblock */ co: Vec<i32>,
}
struct Entry { f: Rc<Frame>, num: i32, long: i32, short: bool }
/// What the slice headers said about keeping the current picture.
#[derive(Default)]
struct Mark { refd: bool, idr: bool, long_idr: bool, b: bool, ops: Vec<(u32, i32, i32)>, fnum: i32, fnum_bits: u32, refs: usize, reorder: usize, ids: Vec<u32> }
const INTRA4: u8 = 1;
const INTRA8: u8 = 2;
const INTRA16: u8 = 4;
const PCM: u8 = 8;
const INTRA: u8 = 15;
const SKIP: u8 = 16;
const DIRECT: u8 = 32;
const T8: u8 = 64;
/// What a macroblock leaves for its neighbours and for the smoothing of its edges. `sl`: number of its slice, LOST if it did not come.
#[derive(Clone, Copy)]
struct Info {
    ty: u8, qp: u8, cbp: u16, sl: u16, cpm: u8, dir: u8, nz: [u8; 24], ipm: [i8; 8], mvd: [[[u8; 2]; 8]; 2],
    /// how the motion is divided: 0 not at all, 1 quarters at most, 2 finer
    grain: u8,
    /// vectors of the 4x4 blocks, references of the 8x8 blocks: index in the list, and which picture that is
    mv: [[[i16; 2]; 16]; 2], rf: [[i8; 4]; 2], rid: [[u8; 4]; 2],
}
const LOST: u16 = u16::MAX;
const NOTHING: Info = Info { ty: 0, qp: 0, cbp: 0, sl: LOST, cpm: 0, dir: 0, nz: [0; 24], ipm: [2; 8], mvd: [[[0; 2]; 8]; 2], grain: 0, mv: [[[0; 2]; 16]; 2], rf: [[-1; 4]; 2], rid: [[255; 4]; 2] };
/// The picture being decoded. A row of macroblocks looks at the one above it and at nothing else, so
/// there are only two rows of `info`, which take turns. When a row is complete, its edges are smoothed
/// at once; the row after it still needs the last line as it was before, and that is in `top`.
#[derive(Default)]
struct Pic {
    f: Frame, /* the promise that it fulfils */ to: Rc<Frame>, mw: usize, mh: usize,
    /// macroblocks that are done
    at: usize,
    info: Vec<Info>, top: [Vec<u8>; 3],
    /// for later pictures, if they will want that
    motion: Option<Motion>,
    /// per slice: deblocking mode, its two offsets, chroma quantiser offsets
    par: Vec<(u32, i32, i32, [i32; 2])>,
}
impl Pic {
    /// A row is complete.
    fn row(&mut self) {
        let y = self.at / self.mw - 1;
        if let Some(k) = &mut self.motion {
            for i in &self.info[(y & 1) * self.mw..][..self.mw] {
                let l = |b: usize| (i.rf[0][b] < 0) as usize;
                for b in 0..4 { let r = i.rf[l(b)][b]; k.r.push(if r < 0 { 255 } else { i.rid[l(b)][b] & 63 | if r == 0 { FIRST } else { 0 } }); }
                // only the outer corner of each quarter is asked for, unless vectors are kept one by one
                if k.fine { for b in 0..16 { k.mv.push(i.mv[l((b >> 3) * 2 + (b >> 1 & 1))][b]); } } else { for (b, c) in [0, 3, 12, 15].into_iter().enumerate() { k.mv.push(i.mv[l(b)][c]); } }
            }
        }
        if y + 1 < self.mh { for c in 0..3 { let (o, st) = self.f.plane(c); let n = if c == 0 { 16 } else { 8 }; let e = o + (y + 1) * n * st; self.top[c].copy_from_slice(&self.f.px[e - st..e]); } }
        pixels::deblock_row(self, y);
    }
    /// Macroblocks up to `to` did not come: they look like the picture before.
    fn conceal(&mut self, to: usize, like: Option<&Frame>) {
        while self.at < to {
            let (x, y) = (self.at % self.mw, self.at / self.mw);
            let n = (to - self.at).min(self.mw - x);
            for c in 0..3 {
                let (o, st) = self.f.plane(c);
                let u = if c == 0 { 16 } else { 8 };
                for r in 0..u { let a = o + (y * u + r) * st + x * u; let d = &mut self.f.px[a..a + n * u]; match like { Some(f) if f.px.len() == self.to.px.len() => d.copy_from_slice(&f.px[a..a + n * u]), _ => d.fill(128) } }
            }
            self.info[(y & 1) * self.mw + x..][..n].fill(NOTHING);
            self.at += n;
            if self.at % self.mw == 0 { self.row(); }
        }
    }
}
/// What a decoder remembers from one picture to the next
#[derive(Default)]
struct State {
    t: Told,
    sps: Vec<Option<Rc<Sps>>>, pps: Vec<Option<Rc<Pps>>>,
    sl: Option<Box<Slice>>, pic: Option<Box<Pic>>, spare: Option<Box<Pic>>, dpb: Vec<Entry>,
    prev: (i32, i32), prev_num: (i32, i32), mmco5: bool, last_first: (i32, i32, bool), mark: Mark,
}
pub fn reader() -> Box<dyn Reader> { Box::new(State { sps: vec![None; 32], pps: vec![None; 256], ..Default::default() }) }
impl Reader for State {
    fn told(&mut self) -> &mut Told { &mut self.t }
    fn heard(&self) -> &Told { &self.t }
    fn fresh(&self, same: bool) -> Box<dyn Reader> { Box::new(if same { State { sps: self.sps.clone(), pps: self.pps.clone(), ..Default::default() } } else { State::default() }) }
    fn first(&self, d: &[u8]) -> bool { matches!(d[0] & 31, 1 | 5) && d.get(1).map_or(false, |b| b & 128 != 0) }
    fn now(&self) -> Option<&Rc<Frame>> { self.pic.as_ref().map(|p| &p.to) }
    fn size(&self) -> Option<(usize, usize, [usize; 4])> { self.sps.iter().flatten().next().map(|s| (s.mw * 16, s.mh * 16, s.crop)) }
    fn step(&mut self, n: &mut usize) -> bool {
        let (mut s, p) = match (self.sl.take(), &mut self.pic) { (Some(s), Some(p)) => (s, p), _ => return true };
        let t = p.mw * p.mh;
        while *n > 0 && s.mb < t {
            *n -= 1;
            match mb::decode(p, &mut s) {
                Some(more) => { p.at = s.mb; if p.at % p.mw == 0 { p.row(); *n = n.saturating_sub(p.mw / 4); } if !more { s.mb = t; } }
                None => { if std::env::var("AVC_DEBUG").is_ok() { eprintln!("broken: id {} mb {} ({}, {}) kind {} qp {}", p.f.id, p.at, p.at % p.mw, p.at / p.mw, s.kind, s.qp); } self.t.bad += 1; s.mb = t; }
            }
        }
        if s.mb < t { self.sl = Some(s); return false; }
        true
    }
    fn nal(&mut self, d: &[u8], pts: i64) -> Option<()> {
        let (idc, ty) = (d[0] >> 5 & 3, d[0] & 31);
        match ty {
            7 => { let (i, s) = sps(&mut Bits::new(&d[1..]))?; let old = &self.sps[i]; if old.as_ref().map_or(false, |o| (o.mw, o.mh) != (s.mw, s.mh)) { self.t.show(0); self.dpb.clear(); self.spare = None; } self.sps[i] = Some(Rc::new(s)); }
            8 => { let (i, p) = pps(&mut Bits::new(&d[1..]), &self.sps)?; self.pps[i] = Some(Rc::new(p)); }
            1 | 5 => { let s = self.slice(d, idc, ty == 5, pts)?; if self.t.job == Job::Decode { self.sl = Some(Box::new(s)); } }
            _ => {}
        }
        Some(())
    }
    /// The picture is decoded, or its headers are read: file it as a reference and for display.
    fn finish(&mut self) {
        let mut p = match self.pic.take() { Some(p) => p, None => return };
        self.sl = None;
        if self.t.job == Job::Decode { p.conceal(p.mw * p.mh, self.dpb.last().map(|e| &*e.f)); }
        let m = std::mem::take(&mut self.mark);
        let mut f = std::mem::take(&mut p.f);
        let to = std::mem::take(&mut p.to);
        match self.t.job {
            Job::Pass => { self.t.job = Job::Decode; self.spare = Some(p); return; }
            Job::Decode => { if let Some(mut k) = p.motion.take() { k.ids = m.ids; let _ = to.motion.set(Box::new(k)); } self.spare = Some(p); self.t.kept(&to); }
            Job::Plan => {}
        }
        if m.refd {
            let max = 1 << m.fnum_bits;
            let (mut short, mut long) = (true, -1);
            if m.idr { if m.long_idr { short = false; long = 0; } }
            else if m.ops.is_empty() { self.window(m.refs, m.fnum, max); }
            else {
                for (op, x, y) in &m.ops {
                    let num = m.fnum - (x + 1);
                    let wrap = |e: &Entry| if e.num > m.fnum { e.num - max } else { e.num };
                    match op {
                        1 => if let Some(e) = self.dpb.iter_mut().find(|e| e.short && wrap(e) == num) { e.short = false; },
                        2 => if let Some(e) = self.dpb.iter_mut().find(|e| e.long == *x) { e.long = -1; },
                        3 => { if let Some(e) = self.dpb.iter_mut().find(|e| e.long == *y) { e.long = -1; } if let Some(e) = self.dpb.iter_mut().find(|e| e.short && wrap(e) == num) { e.short = false; e.long = *y; } }
                        4 => for e in &mut self.dpb { if e.long >= *x { e.long = -1; } },
                        5 => { for e in &mut self.dpb { e.short = false; e.long = -1; } self.mmco5 = true; }
                        6 => { if let Some(e) = self.dpb.iter_mut().find(|e| e.long == *x) { e.long = -1; } short = false; long = *x; }
                        _ => {}
                    }
                }
                self.sweep();
                let n = self.dpb.len();
                if n >= m.refs.max(1) && n >= 16 { self.window(m.refs, m.fnum, max); }
            }
            if self.mmco5 { self.t.show(0); f.poc = 0; self.prev = (0, 0); }
            let num = if self.mmco5 { 0 } else { m.fnum };
            let f = self.file(f, to);
            self.dpb.push(Entry { f, num, long, short });
        } else { self.file(f, to); }
        self.t.show(m.reorder);
    }
}
impl State {
    /// Read a slice header, and start a new picture if it belongs to one.
    fn slice(&mut self, d: &[u8], idc: u8, idr: bool, pts: i64) -> Option<Slice> {
        let mut b = Bits::new(&d[1..]);
        let mut s = Slice { idr, refd: idc != 0, run: -1, ..Default::default() };
        s.mb = b.ue() as usize;
        s.kind = match b.ue() % 5 { 0 | 3 => 0, 1 => 1, _ => 2 };
        let pid = b.ue() as usize;
        s.pps = self.pps.get(pid)?.clone()?;
        s.sps = self.sps.get(s.pps.sps)?.clone()?;
        let sp = s.sps.clone();
        s.fnum = b.u(sp.fnum_bits) as i32;
        let idr_id = if idr { b.ue() as i32 } else { -1 };
        let mut lsb = 0;
        let mut del = [0; 2];
        if sp.poc_type == 0 { lsb = b.u(sp.poc_bits) as i32; if s.pps.bottom { del[1] = b.se(); } }
        else if sp.poc_type == 1 && !sp.delta_zero { del[0] = b.se(); if s.pps.bottom { del[1] = b.se(); } }
        if s.pps.redundant && b.ue() > 0 { return None; }
        let same = self.pic.is_some() && self.last_first == (s.fnum, if sp.poc_type == 0 { lsb } else { del[0] }, idr) && s.mb != 0;
        if !same {
            self.finish();
            self.last_first = (s.fnum, if sp.poc_type == 0 { lsb } else { del[0] }, idr);
            let _ = idr_id;
            self.start(&s, lsb, del, pts)?;
        }
        let p = self.pic.as_mut()?;
        if s.mb >= p.mw * p.mh { return None; }
        // slices come in order; what is missing between them is lost, and what came already cannot come again
        if self.t.job == Job::Decode { if s.mb < p.at { return None; } p.conceal(s.mb, self.dpb.last().map(|e| &*e.f)); }
        s.poc = p.f.poc;
        if s.kind == 1 { s.spatial = b.u(1) != 0; }
        s.nref = s.pps.nref;
        if s.kind != 2 { if b.u(1) != 0 { s.nref[0] = b.ue() as usize + 1; if s.kind == 1 { s.nref[1] = b.ue() as usize + 1; } } if s.kind == 0 { s.nref[1] = 0; } } else { s.nref = [0, 0]; }
        if s.nref[0] > 32 || s.nref[1] > 32 { return None; }
        self.lists(&mut s, &mut b)?;
        if s.kind == 0 && s.pps.weighted || s.kind == 1 && s.pps.bipred == 1 {
            s.log = [b.ue().min(7), b.ue().min(7)];
            for l in 0..if s.kind == 1 { 2 } else { 1 } {
                for _ in 0..s.nref[l] {
                    let mut w = Weight { on: false, w: [1 << s.log[0], 1 << s.log[1], 1 << s.log[1]], o: [0; 3] };
                    if b.u(1) != 0 { w.on = true; w.w[0] = b.se(); w.o[0] = b.se(); }
                    if b.u(1) != 0 { w.on = true; for c in 1..3 { w.w[c] = b.se(); w.o[c] = b.se(); } }
                    s.wt[l].push(w);
                }
            }
        }
        let mut m = Mark { refd: s.refd, idr, b: !matches!(sp.profile, 66), fnum: s.fnum, fnum_bits: sp.fnum_bits, refs: sp.refs.max(1), reorder: sp.reorder.unwrap_or(sp.dpb.min(2)), ids: self.dpb.iter().map(|e| e.f.id).collect(), ..Default::default() };
        if s.refd {
            if idr { b.u(1); m.long_idr = b.u(1) != 0; }
            else if b.u(1) != 0 { loop { let op = b.ue(); if op == 0 || op > 6 || m.ops.len() > 64 { break; } let x = if op != 5 { b.ue() as i32 } else { 0 }; let y = if op == 3 { b.ue() as i32 } else { 0 }; m.ops.push((op, x, y)); } if m.ops.is_empty() { m.ops.push((0, 0, 0)); } }
        }
        self.mark = m;
        if self.t.job != Job::Decode { return Some(s); }
        let init = if s.pps.cabac && s.kind != 2 { b.ue().min(2) as usize + 1 } else { 0 };
        s.qp = (s.pps.qp + b.se()).clamp(0, 51);
        let mut par = (0, 0, 0, s.pps.cqp);
        if s.pps.deblock { par.0 = b.ue(); if par.0 != 1 { par.1 = b.se() * 2; par.2 = b.se() * 2; } }
        let p = self.pic.as_mut()?;
        s.num = p.par.len() as u16;
        p.par.push(par);
        // how far apart the references are, for direct prediction and implicit weights
        if s.kind == 1 {
            let dist = |r0: &Frame, r1: &Frame| -> Option<i32> { let (tb, td) = ((s.poc - r0.poc).clamp(-128, 127), (r1.poc - r0.poc).clamp(-128, 127)); if td == 0 { return None; } let tx = (16384 + (td / 2).abs()) / td; Some(((tb * tx + 32) >> 6).clamp(-1024, 1023)) };
            s.dsf = (0..s.nref[0]).map(|i| if s.long[0][i] { 256 } else { dist(&s.refs[0][i], &s.refs[1][0]).unwrap_or(256) }).collect();
            if s.pps.bipred == 2 { s.imp = (0..s.nref[0]).map(|i| { let mut r = [32; 32]; for j in 0..s.nref[1] { if !s.long[0][i] && !s.long[1][j] { if let Some(d) = dist(&s.refs[0][i], &s.refs[1][j]) { let w = d >> 2; if (-64..=128).contains(&w) { r[j] = w; } } } } r }).collect(); }
        }
        if s.pps.cabac { b.align(); s.c.start(&mut b, init, s.qp); }
        s.b = b;
        s.co = vec![0; 384];
        Some(s)
    }
    /// Begin a picture: its number, its place in time, its memory.
    fn start(&mut self, s: &Slice, lsb: i32, del: [i32; 2], pts: i64) -> Option<()> {
        let sp = &s.sps;
        if s.idr { self.t.show(0); self.dpb.clear(); self.prev = (0, 0); self.prev_num = (0, 0); }
        else if self.mmco5 { self.prev_num = (0, 0); }
        // numbers left out on purpose or lost: references stay as they are, the window moves on
        let max = 1 << sp.fnum_bits;
        if !s.idr && sp.gaps && s.fnum != self.prev_num.0 { let mut n = (self.prev_num.0 + 1) % max; let mut k = 0; while n != s.fnum && k < 16 { self.window(sp.refs, n, max); if let Some(f) = self.dpb.last().map(|e| e.f.clone()) { self.dpb.push(Entry { f, num: n, long: -1, short: true }); } n = (n + 1) % max; k += 1; } }
        let poc = match sp.poc_type {
            0 => {
                let m = 1 << sp.poc_bits;
                let (pm, pl) = self.prev;
                let msb = if lsb < pl && pl - lsb >= m / 2 { pm + m } else if lsb > pl && lsb - pl > m / 2 { pm - m } else { pm };
                if s.refd { self.prev = (msb, lsb); }
                msb + lsb + del[1].min(0)
            }
            t => {
                let off = if s.idr { 0 } else if self.prev_num.0 > s.fnum { self.prev_num.1 + max } else { self.prev_num.1 };
                self.prev_num.1 = off;
                if t == 2 { if s.idr { 0 } else { 2 * (off + s.fnum) - !s.refd as i32 } } else {
                    let n = sp.cycle.len() as i32;
                    let mut a = if n != 0 { off + s.fnum } else { 0 };
                    if !s.refd && a > 0 { a -= 1; }
                    let mut e = 0;
                    if a > 0 { let (c, r) = ((a - 1) / n, (a - 1) % n); e = c * sp.cycle.iter().sum::<i32>() + sp.cycle[..=r as usize].iter().sum::<i32>(); }
                    if !s.refd { e += sp.off_non_ref; }
                    let _ = sp.off_tb;
                    e + del[0].min(del[0] + sp.off_tb + del[1])
                }
            }
        };
        self.mmco5 = false;
        self.prev_num.0 = s.fnum;
        let (mw, mh) = (sp.mw, sp.mh);
        let n = mw * mh;
        self.t.ids += 1;
        let mut p = match self.spare.take() { Some(p) if p.mw == mw && p.mh == mh => p, _ => {
            let mut p = Box::new(Pic { mw, mh, ..Default::default() });
            if self.t.job == Job::Plan {
                p.f = Frame { w: mw * 16, h: mh * 16, crop: sp.crop, px: Px::new(n * 384), pts, full: sp.full, bt709: sp.bt709, key: s.idr, poc, id: self.t.ids, refd: s.refd, ..Default::default() };
                self.pic = Some(p);
                return Some(());
            }
            p.info = vec![NOTHING; mw * 2];
            p.top = [16, 8, 8].map(|k| vec![0; mw * k]);
            p
        } };
        p.par.clear();
        p.at = 0;
        // the promise that belongs to it
        let id = self.t.ids;
        p.to = self.t.promised(|| Frame { w: mw * 16, h: mh * 16, crop: sp.crop, px: Px::new(n * 384), id, refd: s.refd, poc, ..Default::default() });
        if self.t.job != Job::Pass { p.to.px.open(&*p.to); }
        // B slices derive motion from that of a reference, and only the Baseline profile rules them out
        p.motion = if s.refd && sp.profile != 66 && self.t.job == Job::Decode { Some(Motion { mv: Vec::with_capacity(n * if sp.infer8 { 4 } else { 16 }), r: Vec::with_capacity(n * 4), ids: vec![], fine: !sp.infer8 }) } else { None };
        p.f = Frame { w: mw * 16, h: mh * 16, px: p.to.px.lend(), poc, id, ..Default::default() };
        self.pic = Some(p);
        Some(())
    }
    /// Reference lists: the usual order, then the changes the slice asks for.
    fn lists(&mut self, s: &mut Slice, b: &mut Bits) -> Option<()> {
        if s.kind == 2 { return Some(()); }
        let max = 1 << s.sps.fnum_bits;
        let num = |e: &Entry| if e.num > s.fnum { e.num - max } else { e.num };
        let mut long: Vec<usize> = (0..self.dpb.len()).filter(|i| self.dpb[*i].long >= 0).collect();
        long.sort_by_key(|i| self.dpb[*i].long);
        let mut short: Vec<usize> = (0..self.dpb.len()).filter(|i| self.dpb[*i].short).collect();
        for l in 0..if s.kind == 1 { 2 } else { 1 } {
            let mut v: Vec<usize>;
            if s.kind == 0 { short.sort_by_key(|i| -num(&self.dpb[*i])); v = short.clone(); }
            else {
                let poc = |i: &usize| self.dpb[*i].f.poc;
                let mut a: Vec<usize> = short.iter().copied().filter(|i| poc(i) <= s.poc).collect();
                let mut z: Vec<usize> = short.iter().copied().filter(|i| poc(i) > s.poc).collect();
                a.sort_by_key(|i| -poc(i));
                z.sort_by_key(|i| poc(i));
                v = if l == 0 { a.extend(z); a } else { z.extend(a); z };
            }
            v.extend(&long);
            if l == 1 && v.len() > 1 && self.first_list(s, &short, &long) == v { v.swap(0, 1); }
            v.truncate(s.nref[l]);
            // a hole is filled with something rather than nothing
            let any = v.first().copied().or(if self.dpb.is_empty() { None } else { Some(self.dpb.len() - 1) });
            while v.len() < s.nref[l] { v.push(any?); }
            if b.u(1) != 0 {
                let mut pred = s.fnum;
                let mut at = 0;
                loop {
                    let op = b.ue();
                    if op == 3 { break; }
                    if op > 3 || at >= s.nref[l] { return None; }
                    let x = b.ue() as i32;
                    let pick = if op == 2 { self.dpb.iter().position(|e| e.long == x) } else {
                        pred = if op == 0 { pred - (x + 1) } else { pred + x + 1 };
                        if pred < 0 { pred += max; } else if pred >= max { pred -= max; }
                        let n = if pred > s.fnum { pred - max } else { pred };
                        self.dpb.iter().position(|e| e.short && num(e) == n)
                    };
                    let k = match pick { Some(k) => k, None => { at += 1; continue; } };
                    v.insert(at, k);
                    at += 1;
                    let mut w = at;
                    for r in at..v.len() { if v[r] != k { v[w] = v[r]; w += 1; } }
                    v.truncate(s.nref[l]);
                }
            }
            s.refs[l] = v.iter().map(|i| self.dpb[*i].f.clone()).collect();
            s.long[l] = v.iter().map(|i| self.dpb[*i].long >= 0).collect();
            s.rid[l] = v.iter().map(|i| *i as u8).collect();
        }
        Some(())
    }
    /// List 0 of a B slice before it was shortened or changed.
    fn first_list(&self, s: &Slice, short: &[usize], long: &[usize]) -> Vec<usize> {
        let poc = |i: &usize| self.dpb[*i].f.poc;
        let mut a: Vec<usize> = short.iter().copied().filter(|i| poc(i) <= s.poc).collect();
        let mut z: Vec<usize> = short.iter().copied().filter(|i| poc(i) > s.poc).collect();
        a.sort_by_key(|i| -poc(i));
        z.sort_by_key(|i| poc(i));
        a.extend(z);
        a.extend(long);
        a
    }
    /// The sliding window: make room for one more short-term reference.
    fn window(&mut self, refs: usize, num: i32, max: i32) {
        let n = self.dpb.iter().filter(|e| e.short || e.long >= 0).count();
        if n >= refs.max(1) { let k = (0..self.dpb.len()).filter(|i| self.dpb[*i].short).min_by_key(|i| { let e = self.dpb[*i].num; if e > num { e - max } else { e } }); if let Some(k) = k { self.dpb[k].short = false; } }
        self.sweep();
    }
    fn sweep(&mut self) { let mut i = 0; while i < self.dpb.len() { if self.dpb[i].short || self.dpb[i].long >= 0 { i += 1; } else { self.dpb.remove(i); } } }
    /// The headers make a promise of a picture; afterwards that is the picture.
    fn file(&mut self, f: Frame, to: Rc<Frame>) -> Rc<Frame> { if self.t.job != Job::Plan { return to; } let f = self.t.promise(f); self.t.wait.push(f.clone()); f }
}

fn scaling(b: &mut Bits, n: usize, out: &mut [u8], scan: &[u8]) -> Option<bool> {
    // Some(true): use the default list
    let (mut last, mut next) = (8i32, 8i32);
    for i in 0..n {
        if next != 0 { next = (last + b.se() + 256) % 256; if i == 0 && next == 0 { return Some(true); } }
        if next != 0 { last = next; }
        out[scan[i] as usize] = last as u8;
    }
    Some(false)
}
fn lists(b: &mut Bits, l4: &mut [[u8; 16]; 6], l8: &mut [[u8; 64]; 2], t8: bool, base: Option<(&[[u8; 16]; 6], &[[u8; 64]; 2])>) -> Option<()> {
    for i in 0..if t8 { 8 } else { 6 } {
        if b.u(1) != 0 {
            if i < 6 { if scaling(b, 16, &mut l4[i], &ZZ4)? { l4[i] = if i < 3 { DI4 } else { DP4 }; } }
            else if scaling(b, 64, &mut l8[i - 6], &ZZ8)? { l8[i - 6] = if i == 6 { DI8 } else { DP8 }; }
        } else {
            // fall back to the list before, or to the default or the sequence's list
            if i == 0 || i == 3 { l4[i] = match base { Some(x) => x.0[i], None => if i == 0 { DI4 } else { DP4 } }; }
            else if i < 6 { l4[i] = l4[i - 1]; }
            else { l8[i - 6] = match base { Some(x) => x.1[i - 6], None => if i == 6 { DI8 } else { DP8 } }; }
        }
    }
    Some(())
}
fn sps(b: &mut Bits) -> Option<(usize, Sps)> {
    let mut s = Sps { l4: [[16; 16]; 6], ..Default::default() };
    s.profile = b.u(8);
    let flags = b.u(8);
    let level = b.u(8);
    let id = b.ue() as usize;
    if id > 31 { return None; }
    if matches!(s.profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128) {
        if b.ue() != 1 { return None; } // 4:2:0
        if b.ue() != 0 || b.ue() != 0 { return None; } // 8 bits
        b.u(1);
        if b.u(1) != 0 { s.lists = true; let (mut a, mut c) = (s.l4, s.l8.0); lists(b, &mut a, &mut c, true, None)?; s.l4 = a; s.l8.0 = c; }
    }
    s.fnum_bits = b.ue() + 4;
    s.poc_type = b.ue();
    if s.fnum_bits > 16 { return None; }
    match s.poc_type {
        0 => { s.poc_bits = b.ue() + 4; if s.poc_bits > 16 { return None; } }
        1 => { s.delta_zero = b.u(1) != 0; s.off_non_ref = b.se(); s.off_tb = b.se(); let n = b.ue(); if n > 255 { return None; } s.cycle = (0..n).map(|_| b.se()).collect(); }
        2 => {}
        _ => return None,
    }
    s.refs = b.ue() as usize;
    if s.refs > 16 { return None; }
    s.gaps = b.u(1) != 0;
    s.mw = b.ue() as usize + 1;
    s.mh = b.ue() as usize + 1;
    if s.mw > 256 || s.mh > 256 { return None; }
    if b.u(1) == 0 { return None; } // fields
    s.infer8 = b.u(1) != 0;
    let mut c = [0; 4];
    if b.u(1) != 0 { for v in &mut c { *v = b.ue() as usize * 2; } }
    let (w, h) = (s.mw * 16, s.mh * 16);
    if c[0] + c[1] >= w || c[2] + c[3] >= h { return None; }
    s.crop = [c[0], c[2], w - c[0] - c[1], h - c[2] - c[3]];
    // how many pictures the level lets a decoder hold
    let most = match level { 9 | 10 => 396, 11 => if flags & 0x10 != 0 && s.profile < 100 { 396 } else { 900 }, 12 | 13 | 20 => 2376, 21 => 4752, 22 | 30 => 8100, 31 => 18000, 32 => 20480, 40 | 41 => 32768, 42 => 34816, 50 => 110400, _ => 184320 };
    s.dpb = (most / (s.mw * s.mh)).clamp(1, 16);
    if matches!(s.profile, 44 | 86 | 100 | 110 | 122 | 244) && flags & 0x10 != 0 { s.reorder = Some(0); }
    if s.poc_type == 2 || s.profile == 66 { s.reorder = Some(0); }
    s.bt709 = wide(w, h);
    if b.u(1) != 0 {
        if b.u(1) != 0 && b.u(8) == 255 { b.u(32); }
        if b.u(1) != 0 { b.u(1); }
        if b.u(1) != 0 { b.u(3); s.full = b.u(1) != 0; if b.u(1) != 0 { b.u(16); match b.u(8) { 1 => s.bt709 = true, 2 => {} _ => s.bt709 = false } } }
        if b.u(1) != 0 { b.ue(); b.ue(); }
        if b.u(1) != 0 { b.u(32); b.u(32); b.u(1); }
        let hrd = |b: &mut Bits| { let n = b.ue().min(31) + 1; b.u(8); for _ in 0..n { b.ue(); b.ue(); b.u(1); } b.u(20); };
        let n = b.u(1) != 0;
        if n { hrd(b); }
        let v = b.u(1) != 0;
        if v { hrd(b); }
        if n || v { b.u(1); }
        b.u(1);
        if b.u(1) != 0 && b.more() { b.u(1); b.ue(); b.ue(); b.ue(); b.ue(); let r = b.ue() as usize; let d = b.ue() as usize; if r <= 16 { s.reorder = Some(r); } if d <= 16 { s.dpb = d.max(s.refs).max(1); } }
    }
    Some((id, s))
}
fn pps(b: &mut Bits, all: &[Option<Rc<Sps>>]) -> Option<(usize, Pps)> {
    let id = b.ue() as usize;
    let mut p = Pps::default();
    p.sps = b.ue() as usize;
    if id > 255 { return None; }
    let s = all.get(p.sps)?.clone()?;
    p.cabac = b.u(1) != 0;
    p.bottom = b.u(1) != 0;
    if b.ue() != 0 { return None; } // slice groups
    p.nref = [b.ue() as usize + 1, b.ue() as usize + 1];
    p.weighted = b.u(1) != 0;
    p.bipred = b.u(2);
    p.qp = 26 + b.se();
    b.se();
    p.cqp = [b.se(); 2];
    p.deblock = b.u(1) != 0;
    p.constrained = b.u(1) != 0;
    p.redundant = b.u(1) != 0;
    let (mut l4, mut l8) = (s.l4, s.l8.0);
    if b.more() {
        p.t8 = b.u(1) != 0;
        if b.u(1) != 0 { let (x, y) = (s.l4, s.l8.0); lists(b, &mut l4, &mut l8, p.t8, if s.lists { Some((&x, &y)) } else { None })?; }
        p.cqp[1] = b.se();
    }
    const V4: [[u16; 3]; 6] = [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];
    const V8: [[u16; 6]; 6] = [[20, 18, 32, 19, 25, 24], [22, 19, 35, 21, 28, 26], [26, 23, 42, 24, 33, 31], [28, 25, 45, 26, 35, 33], [32, 28, 51, 30, 40, 38], [36, 32, 58, 34, 46, 43]];
    for m in 0..6 { for q in 0..6 { for k in 0..16 { let (y, x) = (k / 4, k % 4); p.ls4[m][q][k] = l4[m][k] as u16 * V4[q][if x % 2 == 0 && y % 2 == 0 { 0 } else if x % 2 == 1 && y % 2 == 1 { 1 } else { 2 }]; } } }
    for m in 0..2 { for q in 0..6 { for k in 0..64 { let (y, x) = (k / 8, k % 8); p.ls8.0[m][q][k] = l8[m][k] as u16 * V8[q][match (y % 4, x % 4) { (0, 0) => 0, (1 | 3, 1 | 3) => 1, (2, 2) => 2, (0, 1 | 3) | (1 | 3, 0) => 3, (0, 2) | (2, 0) => 4, _ => 5 }]; } } }
    Some((id, p))
}