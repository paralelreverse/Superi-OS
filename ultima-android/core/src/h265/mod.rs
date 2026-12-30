//! H.265 video, the Main profile: 8 bits, 4:2:0, progressive pictures, all its tools. When which
//! picture is decoded is in video.rs; here is what a stream says. `params` are the headers, `unit` the
//! coding tree units with their motion, `pixels` what touches samples, `edges` the filters after that.
//!
//! What a picture leaves for its neighbours is kept for two rows of units only, in a ring. When a row is
//! complete its edges are smoothed at once; the row after it needs the last line as it was before, and
//! that is in `top`. The second filter (SAO) runs eight lines behind the first one.
mod edges;
mod entropy;
mod params;
mod pixels;
mod tables;
mod unit;
pub use crate::video::*;
use entropy::Cabac;
use params::*;
use std::rc::Rc;
use tables::CONTEXTS;

/// hvcC, the setup record of MP4 files: bytes of a length, and the parameter sets with start codes
pub fn config(d: &[u8]) -> (usize, Vec<u8>) {
    let mut o = vec![];
    if d.len() < 23 { return (4, o); }
    let mut i = 23;
    for _ in 0..d[22] {
        if i + 3 > d.len() { break; }
        let n = u16::from_be_bytes([d[i + 1], d[i + 2]]);
        i += 3;
        for _ in 0..n { if i + 2 > d.len() { break; } let l = u16::from_be_bytes([d[i], d[i + 1]]) as usize; i += 2; if i + l > d.len() { break; } o.extend([0, 0, 0, 1]); o.extend(&d[i..i + l]); i += l; }
    }
    ((d[21] & 3) as usize + 1, o)
}

/// Vectors into two lists of pictures; `rf` is the place in the list, less than nothing if that one is not used, `id` the picture behind it (place in `Pic::ids`)
#[derive(Clone, Copy, Default, PartialEq)]
struct Mv { mv: [[i16; 2]; 2], rf: [i8; 2], id: [u8; 2] }
const STILL: Mv = Mv { mv: [[0; 2]; 2], rf: [-1; 2], id: [255; 2] };
/// Motion of a finished picture, one for each 16x16, and which pictures it refers to: number in time, and if it was a long-term reference
struct Moves { w: usize, mv: Vec<Mv>, ids: Vec<(i32, bool)> }

// what is known of each 4x4
const INTRA: u8 = 1;
const SKIP: u8 = 2;
const CODED: u8 = 4;
/// the filters leave it alone
const RAW: u8 = 8;
/// a block of the transform or of the motion begins here: at the left, at the top
const LEFT_T: u8 = 16;
const LEFT_P: u8 = 32;
const TOP_T: u8 = 64;
const TOP_P: u8 = 128;
/// number of the slice of a unit that did not come
const LOST: u16 = u16::MAX;

#[derive(Clone, Copy, Default)]
struct Sao { kind: [u8; 3], class: [u8; 3], off: [[i8; 4]; 3] }
/// What the filters want to know of a slice
#[derive(Clone, Copy, Default)]
struct Par { off: bool, beta: i32, tc: i32, across: bool, cqp: [i32; 2] }
#[derive(Clone, Copy, Default)]
struct Weight { w: [i32; 3], o: [i32; 3] }
struct Ref { f: Rc<Frame>, poc: i32, long: bool, id: u8 }
impl Clone for Ref { fn clone(&self) -> Ref { Ref { f: self.f.clone(), poc: self.poc, long: self.long, id: self.id } } }

/// A slice while it is being decoded.
#[derive(Default)]
struct Slice {
    c: Cabac, h: Rc<Head>, sps: Rc<Sps>, pps: Rc<Pps>, lay: Rc<Layout>, refs: [Vec<Ref>; 2], wt: [Vec<Weight>; 2],
    /// unit that is next, in the order of the stream; number of the slice; its first unit, in the order of the lines
    at: usize, num: u16, poc: i32,
    /// quantiser: of the last block, of this one, what was guessed for the present group, and if something was said about it
    prev: i32, qp: i32, base: i32, told: bool,
    /// contexts as they were after the second unit of the row above
    row: Option<Box<[u8; CONTEXTS]>>,
    /// Motion of references is guessed from this picture; no reference comes later than the picture itself
    col: Option<Ref>, past: bool,
    /// which units around this one belong to its slice: left, above, above right, above left; and where the filters may cross the edge
    near: [bool; 4], cross: [bool; 2],
    co: Box<Room>,
}
/// Coefficients, and samples on their way
struct Room { co: [i16; 1024], a: [i16; 4096], b: [i16; 4096] }
impl Default for Room { fn default() -> Room { Room { co: [0; 1024], a: [0; 4096], b: [0; 4096] } } }

#[derive(Default)]
struct Pic {
    f: Frame, /* the promise that it fulfils */ to: Rc<Frame>, sps: Rc<Sps>, lay: Rc<Layout>,
    /// units that are done, in the order of the stream; rows that went through the first filter
    at: usize, rows: usize,
    /// units in a line, 4x4 blocks in a line, and in how many lines minus one before the ring starts anew
    cw: usize, ch: usize, w4: usize, ring: usize,
    fl: Vec<u8>, /* mode of intra prediction, and the depth of the block * 64 */ md: Vec<u8>, qp: Vec<i8>, mv: Vec<Mv>,
    /// for all units: slice, and the second filter
    sl: Vec<u16>, sao: Vec<Sao>, par: Vec<Par>, saos: bool, /* some blocks are kept from the filters; edges of tiles are smoothed like others */ bypass: bool, across_tiles: bool,
    /// Last lines of the row above before the filters; for the second filter: the line above as it was before it, and the present one
    top: [Vec<u8>; 3], above: [Vec<u8>; 3], line: Vec<u8>,
    ids: Vec<(i32, bool)>, keep: bool, moves: Vec<Mv>,
}
impl Pic {
    #[inline(always)] fn i(&self, x4: usize, y4: usize) -> usize { (y4 & self.ring) * self.w4 + x4 }
    /// Units up to here are done: filter the rows that are complete.
    fn done(&mut self, at: usize) {
        self.at = at;
        let all = self.cw * self.ch;
        let y = if at >= all { self.ch } else if self.lay.cols == 1 || self.lay.tile[at] != self.lay.tile[at - 1] { self.lay.rs[at] as usize / self.cw } else { return };
        while self.rows < y { self.row(self.rows); self.rows += 1; }
    }
    fn row(&mut self, y: usize) {
        let log = self.sps.ctb;
        if self.keep {
            for y16 in y << (log - 4)..((y + 1) << (log - 4)).min(self.sps.h.div_ceil(16)) { for x16 in 0..self.sps.w.div_ceil(16) { let i = self.i(x16 * 4, y16 * 4); self.moves.push(self.mv[i]); } }
        }
        if y + 1 < self.ch { for c in 0..3 { let (o, st) = self.f.plane(c); let e = o + ((y + 1) << log >> (c > 0) as usize) * st; self.top[c][..st].copy_from_slice(&self.f.px[e - st..e]); } }
        edges::smooth_row(self, y);
        if self.saos { edges::sao_row(self, y); }
    }
    /// Units up to `to` did not come: they look like the picture before.
    fn conceal(&mut self, to: usize, like: Option<&Frame>) {
        let log = self.sps.ctb;
        for at in self.at..to.min(self.cw * self.ch) {
            let rs = self.lay.rs[at] as usize;
            let (x, y) = (rs % self.cw, rs / self.cw);
            for c in 0..3 {
                let (o, st) = self.f.plane(c);
                let k = log - (c > 0) as u32;
                let (h, w) = (self.sps.h >> (c > 0) as usize, st.min((x + 1) << k) - (x << k));
                for r in y << k..((y + 1) << k).min(h) { let a = o + r * st + (x << k); let d = &mut self.f.px[a..a + w]; match like { Some(f) if f.px.len() == self.to.px.len() && f.w == self.f.w => d.copy_from_slice(&f.px[a..a + w]), _ => d.fill(128) } }
            }
            let n = 1 << (log - 2);
            for r in 0..n { let i = self.i(x * n, y * n + r); self.fl[i..i + n].fill(0); self.md[i..i + n].fill(1); self.qp[i..i + n].fill(0); self.mv[i..i + n].fill(STILL); }
            self.sl[rs] = LOST;
            self.sao[rs] = Sao::default();
            self.done(at + 1);
        }
    }
}

struct Entry { f: Rc<Frame>, long: bool }
/// What is known from one picture to the next. `sets`: references of the present one: earlier, later, long-term
#[derive(Default)]
struct State {
    t: Told,
    sps: Vec<Option<Rc<Sps>>>, pps: Vec<Option<Rc<Pps>>>, lay: Option<(Rc<Sps>, Rc<Pps>, Rc<Layout>)>,
    sl: Option<Box<Slice>>, old: Option<Box<Slice>>, pic: Option<Box<Pic>>, spare: Option<Box<Pic>>, dpb: Vec<Entry>, sets: [Vec<Ref>; 3],
    /// the header that dependent pieces go on with, and the contexts after the last piece
    head: Rc<Head>, tail: Option<Box<[u8; CONTEXTS]>>,
    /// number in time of the last picture that others count from; a new sequence begins with the next one; what follows this key picture but comes before it in time cannot be decoded
    prev: i32, going: bool, orphans: bool, keep: usize,
}
pub fn reader() -> Box<dyn Reader> { Box::new(State { sps: vec![None; 16], pps: vec![None; 64], ..Default::default() }) }
impl Reader for State {
    fn told(&mut self) -> &mut Told { &mut self.t }
    fn heard(&self) -> &Told { &self.t }
    fn fresh(&self, same: bool) -> Box<dyn Reader> { Box::new(if same { State { sps: self.sps.clone(), pps: self.pps.clone(), ..Default::default() } } else { State::default() }) }
    fn head(&self, d: &[u8]) -> usize { if d[0] >> 1 & 63 < 32 { 2048 } else { d.len() } }
    fn first(&self, d: &[u8]) -> bool { d[0] >> 1 & 63 < 32 && d.get(2).map_or(false, |b| b & 128 != 0) }
    fn now(&self) -> Option<&Rc<Frame>> { self.pic.as_ref().map(|p| &p.to) }
    fn size(&self) -> Option<(usize, usize, [usize; 4])> { self.sps.iter().flatten().next().map(|s| (s.w.next_multiple_of(16), s.h, s.crop)) }
    fn nal(&mut self, d: &[u8], pts: i64) -> Option<()> {
        if d.len() < 3 || d[0] >> 7 != 0 { return None; }
        let (ty, layer, tid) = (d[0] >> 1 & 63, (d[0] & 1) << 5 | d[1] >> 3, (d[1] & 7).checked_sub(1)?);
        // other layers are for other decoders
        if layer != 0 { return Some(()); }
        match ty {
            0..=9 | 16..=21 => { let s = self.slice(d, ty, tid, pts)?; self.sl = s.map(Box::new); }
            33 => { let (i, s) = sps(&mut Bits::new(&d[2..]))?; self.sps[i] = Some(Rc::new(s)); }
            34 => { let (i, p) = pps(&mut Bits::new(&d[2..]))?; self.pps[i] = Some(Rc::new(p)); }
            // the end of the sequence or of the stream
            36 | 37 => { self.finish(); self.going = false; }
            _ => {}
        }
        Some(())
    }
    fn step(&mut self, n: &mut usize) -> bool {
        let (mut s, p) = match (self.sl.take(), &mut self.pic) { (Some(s), Some(p)) => (s, p), _ => return true };
        let all = p.cw * p.ch;
        let cost = 1 << (2 * (p.sps.ctb - 4));
        while *n > 0 {
            *n = n.saturating_sub(cost);
            match unit::decode(p, &mut s) {
                Some(more) => { p.done(s.at); if !more || s.at >= all { if s.pps.dependent { self.tail = Some(Box::new(s.c.cx)); } self.old = Some(s); return true; } }
                None => { self.t.bad += 1; self.tail = None; self.old = Some(s); return true; }
            }
        }
        self.sl = Some(s);
        false
    }
    fn finish(&mut self) {
        let mut p = match self.pic.take() { Some(p) => p, None => return };
        self.sl = None;
        let to = std::mem::take(&mut p.to);
        match self.t.job {
            // nobody needs it, so nobody will miss it
            Job::Pass => { self.t.job = Job::Decode; self.spare = Some(p); return; }
            Job::Decode => {
                p.to = to.clone();
                p.conceal(p.cw * p.ch, self.dpb.last().map(|e| &*e.f));
                p.to = Default::default();
                if p.keep { let _ = to.motion.set(Box::new(Moves { w: p.sps.w.div_ceil(16), mv: std::mem::take(&mut p.moves), ids: std::mem::take(&mut p.ids) })); }
                self.spare = Some(p);
                self.t.kept(&to);
            }
            Job::Plan => {}
        }
        self.dpb.push(Entry { f: to, long: false });
        if self.t.job == Job::Plan { self.t.show(self.keep); }
    }
}
impl State {
    fn lent(to: &Rc<Frame>) -> Frame { Frame { w: to.w, h: to.h, px: to.px.lend(), poc: to.poc, id: to.id, ..Default::default() } }
    /// Read the header of a piece of a slice, and start a new picture if it belongs to one. Some(None): there is nothing to decode in it.
    fn slice(&mut self, d: &[u8], ty: u8, tid: u8, pts: i64) -> Option<Option<Slice>> {
        let mut b = Bits::new(&d[2..]);
        let first = b.flag();
        if first { self.finish(); }
        let key = (16..=23).contains(&ty);
        if key { b.flag(); }
        let pps = self.pps.get(b.ue() as usize)?.clone()?;
        let sps = self.sps.get(pps.sps)?.clone()?;
        let lay = match &self.lay { Some((s, p, l)) if Rc::ptr_eq(s, &sps) && Rc::ptr_eq(p, &pps) => l.clone(), _ => { let l = Rc::new(Layout::new(&sps, &pps)?); self.lay = Some((sps.clone(), pps.clone(), l.clone())); l } };
        let all = lay.rs.len();
        let (mut dependent, mut addr) = (false, 0);
        if !first { if pps.dependent { dependent = b.flag(); } addr = b.u(bits_for(all)) as usize; }
        if addr >= all { return None; }
        // a key picture in the middle of the stream: what was before it is not needed any more, and may not even be there
        let anew = key && (ty < 21 || !self.going);
        if dependent { if self.pic.is_none() { return if self.orphans && matches!(ty, 8 | 9) { Some(None) } else { None }; } }
        else {
            let h = head(&mut b, &sps, &pps, ty, self.t.job == Job::Decode)?;
            // the first slice of this picture was lost, and with it the end of the one before
            if !first && self.pic.as_ref().is_some_and(|p| (p.to.poc - h.lsb) & ((1 << sps.poc_bits) - 1) != 0) { self.finish(); }
            if self.pic.is_none() {
                let lsb = 1 << sps.poc_bits;
                let msb = if anew { 0 } else { let p = self.prev & (lsb - 1); let m = self.prev - p; if h.lsb < p && p - h.lsb >= lsb / 2 { m + lsb } else if h.lsb > p && h.lsb - p > lsb / 2 { m - lsb } else { m } };
                let poc = msb + h.lsb;
                if key { self.orphans = anew; }
                self.going = true;
                // pictures that nothing else depends on do not count
                let leading = (6..=9).contains(&ty);
                if tid == 0 && !leading && !(ty < 16 && ty & 1 == 0) { self.prev = poc; }
                if matches!(ty, 8 | 9) && self.orphans { return Some(None); }
                let refd = !(ty < 16 && ty & 1 == 0 && tid as usize + 1 >= sps.layers);
                self.start(&h, &sps, &lay, poc, anew, key, refd, pts)?;
            }
            self.head = Rc::new(h);
        }
        if self.t.job != Job::Decode { return Some(None); }
        let h = self.head.clone();
        let p = self.pic.as_mut()?;
        // parameter sets that change within a picture
        if !Rc::ptr_eq(&p.sps, &sps) || p.lay.rs.len() != all { return None; }
        let at = lay.ts[addr] as usize;
        // pieces come in order; what is missing between them is lost, and what came already cannot come again
        if at < p.at { return None; }
        let gap = at > p.at;
        p.conceal(at, self.dpb.last().map(|e| &*e.f));
        // what the slice says after its header ends, on a whole byte
        if pps.tiles || pps.sync { let n = b.ue(); if n > 0 { let l = b.ue() + 1; if l > 32 || n > 10000 { return None; } for _ in 0..n { b.u(l); } } }
        if pps.extra { let n = b.ue(); b.skip(n.min(256) * 8); }
        b.u(1);
        let (data, from) = b.rest()?;
        let old = self.old.take();
        let mut s = match (dependent, old) {
            (true, Some(o)) if !gap && self.tail.is_some() => *o,
            (true, _) => return None,
            (_, o) => {
                let mut s = Slice { sps: sps.clone(), pps: pps.clone(), h: h.clone(), ..Default::default() };
                if let Some(o) = o { s.co = o.co; }
                if h.kind != 2 { self.lists(&mut s)?; }
                let p = self.pic.as_mut()?;
                s.num = p.par.len() as u16;
                if s.num == LOST { return None; }
                p.par.push(Par { off: h.off, beta: h.beta, tc: h.tc, across: h.across, cqp: pps.cqp });
                p.bypass |= pps.bypass;
                p.across_tiles &= pps.across_tiles;
                s.poc = p.to.poc;
                s.prev = h.qp;
                s.qp = h.qp;
                s
            }
        };
        s.lay = lay;
        s.at = at;
        s.c.start(data, from);
        let p = self.pic.as_mut()?;
        let own = at == 0 || p.lay.tile[at] != p.lay.tile[at - 1];
        match (dependent, &self.tail) { (true, Some(t)) if !own => s.c.cx = **t, _ => s.c.cx = entropy::contexts(h.table, h.qp) }
        // a row that begins with this piece takes the contexts of the row above
        if !dependent { s.row = None; }
        Some(Some(s))
    }
    /// Begin a picture: what stays of the others, its memory.
    fn start(&mut self, h: &Head, sps: &Rc<Sps>, lay: &Rc<Layout>, poc: i32, anew: bool, key: bool, refd: bool, pts: i64) -> Option<()> {
        if anew { self.t.show(0); self.dpb.clear(); }
        self.keep = sps.reorder;
        self.references(h, sps, poc);
        self.t.ids += 1;
        let id = self.t.ids;
        let (w, h16) = (sps.w.next_multiple_of(16), sps.h);
        let make = || Frame { w, h: h16, crop: sps.crop, px: Px::new(w * h16 * 3 / 2), pts, full: sps.full, bt709: sps.bt709, key: key && anew, poc, id, refd, ..Default::default() };
        if self.t.job == Job::Plan {
            let f = self.t.promise(make());
            if h.shown { self.t.wait.push(f.clone()); }
            self.pic = Some(Box::new(Pic { to: f, ..Default::default() }));
            return Some(());
        }
        let n = 1usize << (sps.ctb - 2);
        // rows of tiles that lie side by side are filtered when the last of them is there
        let tall = if lay.cols == 1 { 2 } else { lay.tall + 1 };
        let ring = (tall * n).next_power_of_two() - 1;
        let mut p = match self.spare.take() { Some(p) if Rc::ptr_eq(&p.sps, sps) && p.ring == ring => p, _ => {
            let (cw, ch) = (sps.w.div_ceil(1 << sps.ctb), sps.h.div_ceil(1 << sps.ctb));
            let (w4, k) = (cw * n, cw * n * (ring + 1));
            let row = || [w.max(w4 * 4) + 64; 3].map(|l| vec![0u8; l]);
            Box::new(Pic { sps: sps.clone(), cw, ch, w4, ring, fl: vec![0; k], md: vec![1; k], qp: vec![0; k], mv: vec![STILL; k], top: row(), above: row(), line: vec![0; w4 * 4 + 64], ..Default::default() })
        } };
        p.lay = lay.clone();
        (p.at, p.rows) = (0, 0);
        p.par.clear();
        p.sl.clear();
        p.sl.resize(p.cw * p.ch, LOST);
        p.sao.clear();
        p.sao.resize(p.cw * p.ch, Sao::default());
        (p.saos, p.bypass, p.across_tiles) = (sps.sao, false, true);
        p.ids.clear();
        p.to = self.t.promised(make);
        if (p.to.w, p.to.h) != (w, h16) { return None; }
        if self.t.job != Job::Pass { p.to.px.open(&*p.to); }
        p.f = Self::lent(&p.to);
        p.keep = refd && sps.tmvp && self.t.job == Job::Decode;
        p.moves = if p.keep { Vec::with_capacity(sps.w.div_ceil(16) * sps.h.div_ceil(16)) } else { vec![] };
        self.pic = Some(p);
        Some(())
    }
    /// The header says which pictures this one and later ones need; all others go.
    fn references(&mut self, h: &Head, sps: &Sps, poc: i32) {
        let mut sets: [Vec<Ref>; 3] = Default::default();
        let mut keep = vec![];
        let mut find = |st: &mut State, want: i32, mask: i32, long: bool, set: Option<usize>| {
            let k = st.dpb.iter().position(|e| e.f.poc & mask == want && (long || !e.long));
            if let Some(k) = k { keep.push((k, long)); }
            let set = match set { Some(s) => s, None => return };
            let f = match k { Some(k) => st.dpb[k].f.clone(), None => {
                // it is not there. Something like it is better than nothing.
                let near = st.dpb.iter().min_by_key(|e| (e.f.poc as i64 - want as i64).abs()).map(|e| e.f.clone());
                match near { Some(f) => f, None => {
                    let w = sps.w.next_multiple_of(16);
                    let f = Rc::new(Frame { w, h: sps.h, px: Px::new(w * sps.h * 3 / 2), poc: want, ..Default::default() });
                    if st.t.job == Job::Decode { f.px.open(&*f); unsafe { std::ptr::write_bytes(f.px.as_ptr() as *mut u8, 128, f.px.len()); } }
                    f
                } }
            } };
            sets[set].push(Ref { f, poc: if mask == -1 { want } else { k.map_or(want, |k| st.dpb[k].f.poc) }, long, id: 255 });
        };
        for (l, set) in h.rps.d.iter().enumerate() { for (d, used) in set { find(self, poc.wrapping_add(*d), -1, false, if *used { Some(l) } else { None }); } }
        for (lsb, msb, used) in &h.long {
            let (want, mask) = match msb { Some(m) => (poc.wrapping_sub(m.wrapping_shl(sps.poc_bits)).wrapping_sub((poc & ((1 << sps.poc_bits) - 1)) - lsb), -1), None => (*lsb, (1 << sps.poc_bits) - 1) };
            find(self, want, mask, true, if *used { Some(2) } else { None });
        }
        let mut k = 0;
        self.dpb.retain_mut(|e| { let r = keep.iter().find(|x| x.0 == k); k += 1; if let Some(r) = r { e.long |= r.1; } r.is_some() });
        self.sets = sets;
    }
    /// The two lists of references of a slice
    fn lists(&mut self, s: &mut Slice) -> Option<()> {
        let (p, h) = (self.pic.as_mut()?, s.h.clone());
        let [a, b, l] = &self.sets;
        for x in 0..if h.kind == 0 { 2 } else { 1 } {
            let all: Vec<&Ref> = if x == 0 { a.iter().chain(b).chain(l).collect() } else { b.iter().chain(a).chain(l).collect() };
            if all.is_empty() { return None; }
            for i in 0..h.nref[x] {
                let mut r = all[match &h.order[x] { Some(o) => *o.get(i)? as usize, None => i } % all.len()].clone();
                // a picture of another size cannot be used at all
                if r.f.w != p.f.w || r.f.h != p.f.h || r.f.px.len() != p.f.px.len() { return None; }
                let k = p.ids.iter().position(|k| *k == (r.poc, r.long)).unwrap_or_else(|| { p.ids.push((r.poc, r.long)); p.ids.len() - 1 });
                r.id = k.min(254) as u8;
                s.refs[x].push(r);
            }
        }
        s.wt = h.wt.clone();
        let poc = p.to.poc;
        s.past = s.refs.iter().flatten().all(|r| r.poc <= poc);
        s.col = if h.tmvp { Some(s.refs[!h.col.0 as usize].get(h.col.1)?.clone()) } else { None };
        Some(())
    }
}
