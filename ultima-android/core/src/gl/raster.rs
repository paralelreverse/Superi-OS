//! From triangles to pixels, a tile of 64 by 64 at a time. A `Pass` is everything that is drawn into one place before
//! somebody looks at it. Colour, depth and stencil exist for the tiles that are being worked on only, unless they have to be kept.
use super::code::*;
use super::exec::*;
use super::math::*;
use super::tex::*;
use std::rc::Rc;

pub const T: usize = 64;
/// Places on the screen are counted in parts of a pixel.
pub const SUB: f32 = 256.;
/// Words of a vertex before its values: x, y, depth, 1/w
pub const HEAD: usize = 4;
const ROW: usize = T + 8;

/// Bits of `Pass::lost` besides those of the colours
pub const DEPTH: u32 = 1 << 8;
pub const STENCIL: u32 = 1 << 9;

/// What goes into a register of a fragment shader before it runs
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Inp { Var(u16), X, Y, Z, W, Front }
/// The second half of a program
#[derive(Default)]
pub struct Frag { pub code: Code, /* values that come from the vertices; from which on they are not interpolated */ pub nv: usize, pub flat: usize, pub inp: Vec<(Inp, u16)>, /* place, four values */ pub col: Vec<(u8, [u16; 4])>, pub depth: u16, pub quick: Option<Quick>, pub picks: Option<Box<Picked>>, /* reads three pictures and nothing else: which ones, and where (values from vertices) */ pub three: Option<[(u16, u16, u16); 3]> }
/// See `ir::Form`. Values from vertices by number, shared ones by place
#[derive(Clone, Copy, Debug)]
pub struct Quick { pub samp: u16, pub u: u16, pub v: u16, pub t: [u8; 4], pub vy: [u16; 4], pub vz: [u16; 4], pub sh: [u16; 4], pub ad: [u16; 4], pub bias: u16 }
/// See `ir::Picks`
pub struct Picked { pub by: u16, pub int: bool, pub quick: Vec<Option<Quick>> }
impl Picked {
    /// What the shader is for this triangle, if all of its corners mean the same picture
    #[inline(always)]
    unsafe fn of(&self, v: &[*const u32; 3]) -> Option<&Quick> {
        let [a, b, c] = v.map(|v| *v.add(HEAD + self.by as usize));
        if a != b || a != c { return None; }
        let k = if self.int { a as usize } else { let x = f(a); if !(x >= 0. && x < 32.) || x.fract() != 0. { return None; } x as usize };
        self.quick.get(k)?.as_ref()
    }
}

/// How new colours and old ones are put together. Factors: 0, 1, source, 1 - source, its alpha, 1 - that, alpha of the target, 1 - that,
/// target, 1 - target, least of alpha and 1 - alpha of the target, constant, 1 - constant, its alpha, 1 - that
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mix { pub on: bool, pub c: [u8; 2], pub a: [u8; 2], /* add, subtract, the other way round, least, most */ pub eq: [u8; 2], pub mask: u8, pub k: [f32; 4] }
impl Default for Mix { fn default() -> Mix { Mix { on: false, c: [1, 0], a: [1, 0], eq: [0, 0], mask: 15, k: [0.; 4] } } }
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Side { pub func: u8, pub refv: u8, pub rmask: u8, pub wmask: u8, /* keep, zero, replace, up, down, invert, up around, down around: when it fails, when depth fails, when both pass */ pub op: [u8; 3] }
impl Default for Side { fn default() -> Side { Side { func: 7, refv: 0, rmask: 255, wmask: 255, op: [0; 3] } } }
#[derive(Default)]
pub struct Draw {
    pub frag: Rc<Frag>, pub shared: usize, pub tex: Vec<Rc<Snap>>, pub uni: Option<Rc<Vec<u32>>>, pub blk: Vec<(Rc<Vec<u8>>, usize, usize)>,
    pub clip: [i32; 4], /* how depth is compared, if it is */ pub ztest: Option<u8>, pub zwrite: bool, pub offset: Option<(f32, f32)>, pub stencil: Option<[Side; 2]>, pub mix: Vec<Mix>, /* counts what passes */ pub query: Option<usize>, pub wipe: Option<Wipe>,
}
/// glClear in the middle of a picture
#[derive(Clone, Default)]
pub struct Wipe { pub col: Vec<(u8, [u32; 4])>, pub z: Option<f32>, pub st: Option<(u8, u8)> }
#[derive(Clone, Copy)]
pub struct Prim { pub v: [u32; 3], /* number of the draw call and FRONT, HIDES */ pub d: u32 }
impl Prim { pub fn draw(&self) -> usize { (self.d & !(FRONT | HIDES)) as usize } }
const FRONT: u32 = 1 << 31;
/// Bit 30: nothing is left of what was there before
const HIDES: u32 = 1 << 30;
/// In a bin: this triangle covers the whole tile
const FULL: u32 = 1 << 31;

/// Kinds of places for colours
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Bytes, Floats, Ints }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Start { Keep, Any, Value([u32; 4]) }
#[derive(Clone, Copy, Debug)]
pub struct Buf { pub f: F, pub kind: Kind, pub start: Start }
impl Buf { pub fn new(f: F) -> Buf { Buf { f, kind: match f.class() { Class::Bytes => Kind::Bytes, Class::Ints => Kind::Ints, _ => Kind::Floats }, start: Start::Keep } } }
#[derive(Default)]
pub struct Pass {
    pub w: i32, pub h: i32, /* line 0 is the top, as on a screen; in textures it is the bottom */ pub flip: bool, pub tw: usize, pub th: usize,
    pub bins: Vec<Vec<u32>>, pub prims: Vec<Prim>, pub vtx: Vec<u32>, pub draws: Vec<Draw>, pub shared: Vec<u32>,
    pub bufs: Vec<Buf>, /* what depth and stencil are at the beginning; none: there is none */ pub z: Option<Start>, pub st: Option<Start>, /* somebody has used them */ pub deep: bool, pub counts: usize, /* what is not needed any more: bit i for colour i, DEPTH, STENCIL */ pub lost: u32,
}
impl Default for Start { fn default() -> Start { Start::Any } }
impl Pass {
    pub fn new(w: i32, h: i32, flip: bool, bufs: Vec<Buf>, z: Option<Start>, st: Option<Start>) -> Pass { let (tw, th) = ((w.max(1) as usize).div_ceil(T), (h.max(1) as usize).div_ceil(T)); Pass { w, h, flip, tw, th, bins: vec![vec![]; tw * th], bufs, z, st, ..Default::default() } }
    pub fn empty(&self) -> bool { self.prims.is_empty() }
    /// Bytes that this recording holds
    pub fn bytes(&self) -> usize { self.prims.capacity() * 16 + self.vtx.capacity() * 4 + self.shared.capacity() * 4 + self.draws.capacity() * std::mem::size_of::<Draw>() + self.bins.iter().map(|b| b.capacity() * 4 + 24).sum::<usize>() }
    fn xy(&self, v: u32) -> (i64, i64) { (self.vtx[v as usize] as i32 as i64, self.vtx[v as usize + 1] as i32 as i64) }
    /// Everything in a rectangle: clears. `hides`: nothing is left of what was there.
    pub fn wipe(&mut self, d: u32, hides: bool) {
        let c = self.draws[d as usize].clip;
        if c[0] >= c[2] || c[1] >= c[3] { return; }
        let p = self.prims.len() as u32;
        self.prims.push(Prim { v: [0; 3], d: d | if hides { HIDES } else { 0 } });
        for ty in c[1] as usize / T..(c[3] as usize).div_ceil(T) { for tx in c[0] as usize / T..(c[2] as usize).div_ceil(T) {
            let full = c[0] as usize <= tx * T && c[1] as usize <= ty * T && c[2] as usize >= ((tx + 1) * T).min(self.w as usize) && c[3] as usize >= ((ty + 1) * T).min(self.h as usize);
            let bin = &mut self.bins[ty * self.tw + tx];
            if full && hides { bin.clear(); }
            bin.push(p | if full { FULL } else { 0 });
        } }
    }
    /// One triangle with places in parts of a pixel. `hides`: nothing below it can be seen where it is.
    pub fn tri(&mut self, v: [u32; 3], d: u32, front: bool, hides: bool) {
        let (a, b, c) = (self.xy(v[0]), self.xy(v[1]), self.xy(v[2]));
        let clip = self.draws[d as usize].clip;
        // pixels whose middle can be inside
        let (x0, x1) = (a.0.min(b.0).min(c.0) + 127 >> 8, a.0.max(b.0).max(c.0) + 128 >> 8);
        let (y0, y1) = (a.1.min(b.1).min(c.1) + 127 >> 8, a.1.max(b.1).max(c.1) + 128 >> 8);
        let (x0, x1, y0, y1) = (x0.max(clip[0] as i64) as usize, x1.min(clip[2] as i64), y0.max(clip[1] as i64) as usize, y1.min(clip[3] as i64));
        if x0 as i64 >= x1 || y0 as i64 >= y1 { return; }
        let (tx0, tx1, ty0, ty1) = (x0 / T, (x1 as usize - 1) / T, y0 / T, (y1 as usize - 1) / T);
        let p = self.prims.len() as u32;
        self.prims.push(Prim { v, d: d | if front { FRONT } else { 0 } | if hides { HIDES } else { 0 } });
        if tx1 - tx0 < 2 && ty1 - ty0 < 2 { for ty in ty0..=ty1 { for tx in tx0..=tx1 { self.bins[ty * self.tw + tx].push(p); } } return; }
        // a bigger one: which tiles does it really touch, and which does it fill?
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        let (b, c) = if area < 0 { (c, b) } else { (b, c) };
        let e = [(a, b), (b, c), (c, a)].map(|(p, q)| (q.0 - p.0, q.1 - p.1, p));
        let side = T as i64 * 256;
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                let (x, y) = (tx as i64 * side + 128, ty as i64 * side + 128);
                let s = side - 256;
                let (mut out, mut full) = (false, true);
                for (dx, dy, p) in &e {
                    let k = dx * (y - p.1) - dy * (x - p.0);
                    let (lo, hi) = ((dx * s).min(0) + (-dy * s).min(0), (dx * s).max(0) + (-dy * s).max(0));
                    if k + hi < 0 { out = true; }
                    if k + lo <= 0 { full = false; }
                }
                if out { continue; }
                let (l, t) = ((tx * T) as i32, (ty * T) as i32);
                full &= clip[0] <= l && clip[1] <= t && clip[2] >= (l + T as i32).min(self.w) && clip[3] >= (t + T as i32).min(self.h);
                let bin = &mut self.bins[ty * self.tw + tx];
                if full && hides { bin.clear(); }
                bin.push(p | if full { FULL } else { 0 });
            }
        }
    }
}

/// Where the pixels of a pass end up: address of line 0, bytes from line to line. Only lines and columns in `r` are there.
#[derive(Clone, Copy)]
pub struct Out { pub p: *mut u8, pub stride: isize, pub f: F, pub r: [i32; 4] }
unsafe impl Sync for Out {}
unsafe impl Send for Out {}
#[repr(C, align(32))]
struct Al<const N: usize>([u32; N]);
const AREA: usize = T * T + 8;
/// Pieces of eight pixels that wait for their shader. They come from one triangle or from many of the same draw call; what goes
/// into the shader is in its registers already.
struct Wait { n: usize, x: [u8; STRIDE], y: [u8; STRIDE], front: [bool; STRIDE], /* depth, if it is asked after the shader */ z: [[u32; 8]; STRIDE], /* of the draw call */ set: bool, quads: bool, tex: [*const Snap; 32], blk: [(*const u8, usize); 24] }
impl Wait { fn new() -> Wait { Wait { n: 0, x: [0; STRIDE], y: [0; STRIDE], front: [false; STRIDE], z: [[0; 8]; STRIDE], set: false, quads: false, tex: [std::ptr::null(); 32], blk: [(std::ptr::null(), 0); 24] } } }
/// What a thread needs to draw a tile
pub struct Scratch { col: Vec<Box<Al<AREA>>>, wide: Vec<Box<[Al<AREA>; 4]>>, z: Box<Al<AREA>>, st: Box<[u8; T * T]>, regs: Vec<W>, sh: Vec<W>, sh_of: usize, live: [W; STRIDE], w: Wait, l: [i32; T], r: [i32; T], row: Al<{ ROW }>, mk: Al<{ ROW }>, zr: Al<{ ROW }>, grad: Vec<[f32; 3]>, bl: Box<Blocks>, pub count: Vec<u64>, pub ns: u64 }
impl Scratch {
    pub fn new() -> Scratch { Scratch { col: vec![], wide: vec![], z: Box::new(Al([0; AREA])), st: Box::new([0; T * T]), regs: vec![], sh: vec![], sh_of: usize::MAX, live: [ZERO; STRIDE], w: Wait::new(), l: [0; T], r: [0; T], row: Al([0; ROW]), mk: Al([0; ROW]), zr: Al([0; ROW]), grad: vec![], bl: Box::new(Blocks::new()), count: vec![], ns: 0 } }
    /// Make room for everything in this pass, so that threads never have to ask for memory.
    pub fn fit(&mut self, p: &Pass) {
        while self.col.len() < p.bufs.len() { self.col.push(Box::new(Al([0; AREA]))); }
        for (i, b) in p.bufs.iter().enumerate() { if b.kind != Kind::Bytes { while self.wide.len() <= i { self.wide.push(Box::new(std::array::from_fn(|_| Al([0; AREA])))); } } }
        for d in &p.draws { let c = &d.frag.code; if self.regs.len() < c.nreg * STRIDE { self.regs.resize(c.nreg * STRIDE, ZERO); } if self.sh.len() < c.nsh { self.sh.resize(c.nsh, ZERO); } if self.grad.len() < d.frag.nv + 2 { self.grad.resize(d.frag.nv + 2, [0.; 3]); } }
        self.sh_of = usize::MAX;
        self.count.clear();
        self.count.resize(p.counts, 0);
        self.bl.clear();
    }
}
/// Draw tile number `ix`.
pub unsafe fn tile(p: &Pass, ix: usize, s: &mut Scratch, col: &[Option<Out>], z: Option<&Out>, st: Option<&Out>) {
    #[cfg(target_arch = "x86_64")]
    if avx() { return tile_avx(p, ix, s, col, z, st); }
    tile_any(p, ix, s, col, z, st)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn tile_avx(p: &Pass, ix: usize, s: &mut Scratch, col: &[Option<Out>], z: Option<&Out>, st: Option<&Out>) { tile_go(p, ix, s, col, z, st) }
unsafe fn tile_any(p: &Pass, ix: usize, s: &mut Scratch, col: &[Option<Out>], z: Option<&Out>, st: Option<&Out>) { tile_go(p, ix, s, col, z, st) }

const ZMAX: f32 = 16_777_215.;
#[inline(always)]
unsafe fn tile_go(p: &Pass, ix: usize, s: &mut Scratch, col: &[Option<Out>], z: Option<&Out>, sten: Option<&Out>) {
    let (ox, oy) = ((ix % p.tw * T) as i32, (ix / p.tw * T) as i32);
    let (w, h) = ((p.w - ox).min(T as i32), (p.h - oy).min(T as i32));
    let bin = p.bins.get_unchecked(ix);
    // ---- begin: old contents, or a value ----
    let hidden = bin.first().map_or(false, |k| k & FULL != 0 && p.prims.get_unchecked((k & !FULL) as usize).d & HIDES != 0);
    for (i, b) in p.bufs.iter().enumerate() {
        match b.start {
            // all of it is painted over
            _ if hidden => {}
            Start::Any => fill(b, s, i, [0; 4]),
            Start::Value(v) => fill(b, s, i, v),
            Start::Keep => if let Some(Some(o)) = col.get(i) { load(b, s, i, o, ox, oy, w, h); } else { fill(b, s, i, [0; 4]) },
        }
    }
    if let Some(st) = p.z { if p.deep { match (st, z) { (Start::Value(v), _) => s.z.0.fill((clamp(f(v[0]), 0., 1.) * ZMAX + 0.5) as u32), (Start::Keep, Some(o)) => { for y in 0..h { let q = o.p.offset((oy + y) as isize * o.stride + (ox as usize * o.f.size()) as isize); for x in 0..w as usize { *s.z.0.get_unchecked_mut(y as usize * T + x) = zread(o.f, q.add(x * o.f.size())); } } } _ => s.z.0.fill(ZMAX as u32) } } }
    if let Some(st) = p.st { if p.deep { match (st, sten) { (Start::Value(v), _) => s.st.fill(v[0] as u8), (Start::Keep, Some(o)) => { for y in 0..h { let q = o.p.offset((oy + y) as isize * o.stride + (ox as usize * o.f.size()) as isize); for x in 0..w as usize { s.st[y as usize * T + x] = match o.f { F::D32s8 => *q.add(x * 8 + 4), F::D24s8 => *q.add(x * 4), F::S8 => *q.add(x), _ => 0 }; } } } _ => s.st.fill(0) } } }
    // ---- the triangles ----
    for k in bin {
        let pr = p.prims.get_unchecked((k & !FULL) as usize);
        let di = pr.draw();
        let d = p.draws.get_unchecked(di);
        let c = [(d.clip[0] - ox).max(0), (d.clip[1] - oy).max(0), (d.clip[2] - ox).min(w), (d.clip[3] - oy).min(h)];
        if s.w.n > 0 && (s.sh_of != di || d.wipe.is_some()) { flush(p, s); }
        if let Some(w) = &d.wipe { wipe(p, d, w, c, s); continue; }
        if s.sh_of != di { s.sh_of = di; s.w.set = false; let n = d.frag.code.nsh; for k in 0..n { *s.sh.get_unchecked_mut(k) = W([*p.shared.get_unchecked(d.shared + k); 8]); } }
        tri(p, pr, d, k & FULL != 0, ox, oy, c, s);
    }
    if s.w.n > 0 { flush(p, s); }
    // ---- end: keep what has to be kept ----
    for (i, b) in p.bufs.iter().enumerate() { if let Some(Some(o)) = col.get(i) { store(b, s, i, o, ox, oy, w, h); } }
    if let (Some(o), true) = (z, p.deep && p.z.is_some()) { for y in 0..h { let q = o.p.offset((oy + y) as isize * o.stride + (ox as usize * o.f.size()) as isize); for x in 0..w as usize {
        let v = *s.z.0.get_unchecked(y as usize * T + x);
        match o.f { F::D16 => (q.add(x * 2) as *mut u16).write_unaligned(((v as u64 * 65535 + 8_388_607) / 16_777_215) as u16), F::D24 | F::D24s8 => { let q = q.add(x * 4) as *mut u32; q.write_unaligned(v << 8 | q.read_unaligned() & 255); } F::D32f | F::D32s8 => (q.add(x * o.f.size()) as *mut f32).write_unaligned(v as f32 / ZMAX), _ => {} }
    } } }
    if let (Some(o), true) = (sten, p.deep && p.st.is_some()) { for y in 0..h { let q = o.p.offset((oy + y) as isize * o.stride + (ox as usize * o.f.size()) as isize); for x in 0..w as usize { let t = s.st[y as usize * T + x]; match o.f { F::D24s8 => *q.add(x * 4) = t, F::D32s8 => (q.add(x * 8 + 4) as *mut u32).write_unaligned(t as u32), F::S8 => *q.add(x) = t, _ => {} } } } }
}
const fn math_one() -> u32 { 0x3f80_0000 }
#[inline(always)] fn zread(q: F, p: *const u8) -> u32 { if matches!(q, F::D24 | F::D24s8) { return unsafe { (p as *const u32).read_unaligned() } >> 8; } (clamp(get(q, p)[0], 0., 1.) * ZMAX + 0.5) as u32 }
fn pack(c: [f32; 4]) -> u32 { let q = |v: f32| (clamp(v, 0., 1.) * 255. + 0.5) as u32; q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16 | q(c[3]) << 24 }
unsafe fn fill(b: &Buf, s: &mut Scratch, i: usize, v: [u32; 4]) {
    if b.kind == Kind::Bytes { let c = pack(v.map(|x| f(x))); s.col[i].0.fill(if b.f.alpha() { c } else { c | 0xff00_0000 }); } else { for k in 0..4 { s.wide[i][k].0.fill(if k == 3 && !b.f.alpha() { if b.kind == Kind::Ints { 1 } else { math_one() } } else { v[k] }); } }
}
unsafe fn load(b: &Buf, s: &mut Scratch, i: usize, o: &Out, ox: i32, oy: i32, w: i32, h: i32) {
    let z = o.f.size();
    for y in 0..h {
        let q = o.p.offset((oy + y) as isize * o.stride + (ox as usize * z) as isize);
        #[allow(unused_mut)]
        let mut done = 0;
        #[cfg(target_arch = "x86_64")]
        if b.kind == Kind::Bytes && quickly() { done = super::fast::unpack(o.f, z as i32, q, s.col[i].0.as_mut_ptr().add(y as usize * T), w as usize); }
        for x in done..w as usize {
            let k = y as usize * T + x;
            if b.kind == Kind::Bytes { let v = match z { 1 => *q.add(x) as u32, 2 => (q.add(x * 2) as *const u16).read_unaligned() as u32, 3 => { let e = q.add(x * 3); *e as u32 | (*e.add(1) as u32) << 8 | (*e.add(2) as u32) << 16 } _ => (q.add(x * 4) as *const u32).read_unaligned() }; *s.col[i].0.get_unchecked_mut(k) = wide(o.f, v); }
            else { let c = get(o.f, q.add(x * z)); for j in 0..4 { s.wide[i][j].0[k] = super::math::b(c[j]); } }
        }
    }
}
#[inline(always)]
unsafe fn store(b: &Buf, s: &mut Scratch, i: usize, o: &Out, ox: i32, oy: i32, w: i32, h: i32) {
    let z = o.f.size();
    let (x0, x1) = (o.r[0].max(ox), o.r[2].min(ox + w));
    if x0 >= x1 { return; }
    let n = (x1 - x0) as usize;
    for y in o.r[1].max(oy)..o.r[3].min(oy + h) {
        let q = o.p.offset(y as isize * o.stride + (x0 as usize * z) as isize);
        let at = (y - oy) as usize * T + (x0 - ox) as usize;
        if b.kind != Kind::Bytes { for x in 0..n { put(o.f, q.add(x * z), [0, 1, 2, 3].map(|j| f(s.wide[i][j].0[at + x]))); } continue; }
        let c = s.col.get_unchecked(i).0.as_ptr().add(at);
        match o.f {
            F::Rgba8 => std::ptr::copy_nonoverlapping(c as *const u8, q, n * 4),
            F::Rgb565 => { let q = q as *mut u16; for x in 0..n { let p = *c.add(x); let g = |s: u32, m: u32| ((p >> s & 255) * m + 127) / 255; let _ = g; q.add(x).write_unaligned(((p & 0xf8) << 8 | (p >> 13 & 7) << 8 | (p >> 10 & 7) << 5 | (p >> 19 & 31)) as u16); } }
            F::Rgb8 => {
                #[allow(unused_mut)]
                let mut done = 0;
                #[cfg(target_arch = "x86_64")]
                if quickly() { done = super::fast::three(c, q, n); }
                for x in done..n { let p = *c.add(x); let e = q.add(x * 3); *e = p as u8; *e.add(1) = (p >> 8) as u8; *e.add(2) = (p >> 16) as u8; }
            }
            _ => for x in 0..n { put(o.f, q.add(x * z), unpack4(*c.add(x))); },
        }
    }
}
fn bytes_of(m: u8) -> u32 { (0..4).filter(|k| m >> k & 1 != 0).map(|k| 255u32 << (k * 8)).sum() }
unsafe fn wipe(p: &Pass, d: &Draw, w: &Wipe, c: [i32; 4], s: &mut Scratch) {
    for y in c[1]..c[3] {
        let (a, n) = (y as usize * T + c[0] as usize, (c[2] - c[0]).max(0) as usize);
        for (i, v) in &w.col {
            let (i, b) = (*i as usize, &p.bufs[*i as usize]);
            let mut m = d.mix.get(i).map_or(15, |m| m.mask);
            if !b.f.alpha() { m &= 7; }
            if b.kind == Kind::Bytes { let (c, m) = (pack(v.map(|x| f(x))), bytes_of(m)); let r = &mut s.col[i].0[a..a + n]; if m == !0 { r.fill(c); } else { for x in r { *x = sel(m, c, *x); } } }
            else { for k in 0..4 { if m >> k & 1 != 0 { s.wide[i][k].0[a..a + n].fill(v[k]); } } }
        }
        if let Some(z) = w.z { s.z.0[a..a + n].fill((clamp(z, 0., 1.) * ZMAX + 0.5) as u32); }
        if let Some((v, m)) = w.st { for x in &mut s.st[a..a + n] { *x = v & m | *x & !m; } }
    }
}

// ---- a triangle in a tile ----
#[inline(always)]
unsafe fn tri(p: &Pass, pr: &Prim, d: &Draw, full: bool, ox: i32, oy: i32, c: [i32; 4], s: &mut Scratch) {
    let v = pr.v.map(|v| p.vtx.as_ptr().add(v as usize));
    let at = |k: usize| (*v[k] as i32 as i64 - (ox as i64 * 256 + 128), *v[k].add(1) as i32 as i64 - (oy as i64 * 256 + 128));
    let (a, b, e) = (at(0), at(1), at(2));
    let area = (b.0 - a.0) * (e.1 - a.1) - (b.1 - a.1) * (e.0 - a.0);
    if area == 0 || c[0] >= c[2] { return; }
    let (mut y0, mut y1) = (c[1], c[3]);
    if full { for y in y0..y1 { s.l[y as usize] = c[0]; s.r[y as usize] = c[2]; } } else {
        // from where to where on each line: the edges are followed exactly
        y0 = y0.max((a.1.min(b.1).min(e.1) + 255 >> 8) as i32);
        y1 = y1.min((a.1.max(b.1).max(e.1) >> 8) as i32 + 1);
        if y0 >= y1 { return; }
        for y in y0..y1 { s.l[y as usize] = c[0]; s.r[y as usize] = c[2]; }
        let (q, t) = if area < 0 { (e, b) } else { (b, e) };
        for (m, n) in [(a, q), (q, t), (t, a)] {
            let (dx, dy) = (n.0 - m.0, n.1 - m.1);
            // a line that two triangles share belongs to one of them
            let own = if p.flip { dy < 0 || dy == 0 && dx < 0 } else { dy < 0 || dy == 0 && dx > 0 };
            let bias = !own as i64;
            let k = (dx * (y0 as i64 * 256 - m.1) + dy * m.0 - bias) as f64;
            let step = (dx * 256) as f64;
            if dy == 0 { for y in y0..y1 { if k + step * (y - y0) as f64 > -1. {} else { s.r[y as usize] = 0; } } }
            else if dy > 0 { let g = 1. / (dy * 256) as f64; let g2 = (dy * 256) as f64; let _ = g; for y in y0..y1 { let x = ((k + step * (y - y0) as f64) / g2).floor(); let r = s.r.get_unchecked_mut(y as usize); *r = (*r).min(x as i32 + 1); } }
            else { let g2 = (-dy * 256) as f64; for y in y0..y1 { let x = -((k + step * (y - y0) as f64) / g2).floor(); let l = s.l.get_unchecked_mut(y as usize); *l = (*l).max(x as i32); } }
        }
    }
    // ---- how values change from pixel to pixel ----
    let ia = 1. / area as f64;
    let (x1, y1f, x2, y2) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64, (e.0 - a.0) as f64, (e.1 - a.1) as f64);
    let plane = |q0: f64, q1: f64, q2: f64| -> [f32; 3] {
        let (d1, d2) = (q1 - q0, q2 - q0);
        let gx = (d1 * y2 - d2 * y1f) * ia;
        let gy = (d2 * x1 - d1 * x2) * ia;
        [(q0 - gx * a.0 as f64 - gy * a.1 as f64) as f32, (gx * 256.) as f32, (gy * 256.) as f32]
    };
    let val = |k: usize, i: usize| f(*v[k].add(i));
    let rw = [val(0, 3), val(1, 3), val(2, 3)];
    let flat = rw[0] == rw[1] && rw[0] == rw[2];
    let g = Geo { v, rw, flat, front: pr.d & FRONT != 0, ox, oy, y0, y1 };
    let mut z = if p.z.is_some() || d.frag.inp.iter().any(|i| i.0 == Inp::Z) { plane(val(0, 2) as f64, val(1, 2) as f64, val(2, 2) as f64) } else { [0.; 3] };
    if let Some((fac, un)) = d.offset { z[0] += fac * z[1].abs().max(z[2].abs()) + un * (1. / 8_388_608.); }
    let wp = if flat { [rw[0], 0., 0.] } else { plane(rw[0] as f64, rw[1] as f64, rw[2] as f64) };
    if let Some(q) = d.frag.quick.as_ref().or_else(|| d.frag.picks.as_ref().and_then(|p| p.of(&v))) { if d.stencil.is_none() && d.query.is_none() && p.bufs.len() == 1 && p.bufs[0].kind == Kind::Bytes { if s.w.n > 0 { flush(p, s); } if quick(p, d, q, &g, &plane, z, wp, s) { return; } } }
    shade(p, d, &g, &plane, z, wp, s)
}
struct Geo { v: [*const u32; 3], rw: [f32; 3], flat: bool, front: bool, ox: i32, oy: i32, y0: i32, y1: i32 }
impl Geo {
    /// Value i of the vertices as a plane, divided by w if there is perspective
    #[inline(always)]
    unsafe fn var(&self, i: usize, plane: &impl Fn(f64, f64, f64) -> [f32; 3]) -> [f32; 3] {
        let q = [0, 1, 2].map(|k| f(*self.v[k].add(HEAD + i)));
        if q[0] == q[1] && q[0] == q[2] && self.flat { return [q[0], 0., 0.]; }
        if self.flat { plane(q[0] as f64, q[1] as f64, q[2] as f64) } else { plane(q[0] as f64 * self.rw[0] as f64, q[1] as f64 * self.rw[1] as f64, q[2] as f64 * self.rw[2] as f64) }
    }
}
/// May fast.rs be used?
#[inline(always)] fn quickly() -> bool { avx() && !slow() }
const STEPS: Fl = [0., 1., 2., 3., 4., 5., 6., 7.];

/// Depth of a line from x on: which pixels pass? The new depth is written.
#[inline(always)]
unsafe fn deep(d: &Draw, s: &mut Scratch, z: &[f32; 3], y: i32, x0: i32, x1: i32) -> bool {
    let row = s.z.0.as_mut_ptr().add(y as usize * T);
    let (func, write) = (d.ztest.unwrap_or(7), d.zwrite && d.ztest.is_some());
    let base = z[0] + z[2] * y as f32;
    let mut any = 0;
    let mut x = x0 & !7;
    while x < x1 {
        let q: Fl = each!(k, clamp(base + z[1] * (x as f32 + STEPS[k]), 0., 1.) * ZMAX + 0.5);
        let n: In = each!(k, int(q[k]));
        let o = row.add(x as usize);
        let old: In = each!(k, *o.add(k) as i32);
        macro_rules! cmp { ($e:expr) => { { let r: [u32; 8] = $e; r } } }
        let ok = match func { 1 => cmp!(each!(k, mask(n[k] < old[k]))), 3 => cmp!(each!(k, mask(n[k] <= old[k]))), 7 => [!0; 8], 0 => [0; 8], 2 => cmp!(each!(k, mask(n[k] == old[k]))), 4 => cmp!(each!(k, mask(n[k] > old[k]))), 5 => cmp!(each!(k, mask(n[k] != old[k]))), _ => cmp!(each!(k, mask(n[k] >= old[k]))) };
        let m: [u32; 8] = each!(k, ok[k] & mask(x + k as i32 >= x0 && x + (k as i32) < x1));
        if write { for k in 0..8 { *o.add(k) = sel(m[k], n[k] as u32, old[k] as u32); } }
        let t = s.mk.0.as_mut_ptr().add(x as usize);
        for k in 0..8 { *t.add(k) = m[k]; any |= m[k]; }
        x += 8;
    }
    any != 0
}
/// Triangles whose shader is known to multiply only. False: this one is too special.
#[inline(always)]
unsafe fn quick(p: &Pass, d: &Draw, q: &Quick, g: &Geo, plane: &impl Fn(f64, f64, f64) -> [f32; 3], z: [f32; 3], wp: [f32; 3], s: &mut Scratch) -> bool {
    let m = &d.mix[0];
    // ---- the factor of every channel: the same everywhere, or a plane ----
    let mut c = [[0f32; 3]; 4];
    let mut fixed = [true; 4];
    let mut even = true;
    // a second plane that the first one is multiplied with
    let mut two = [None; 4];
    let ad: [f32; 4] = std::array::from_fn(|i| f(s.sh.get_unchecked(q.ad[i] as usize).0[0]));
    let adds = ad != [0.; 4];
    for i in 0..4 {
        let mut k = f(s.sh.get_unchecked(q.sh[i] as usize).0[0]);
        if q.vy[i] == NOWHERE { c[i] = [k, 0., 0.]; continue; }
        let mut i0 = q.vy[i] as usize;
        let at = |i: usize| [0, 1, 2].map(|k| f(*g.v[k].add(HEAD + i)));
        let mut vs = at(i0);
        if q.vz[i] != NOWHERE {
            let i1 = q.vz[i] as usize;
            let ws = at(i1);
            let alike = |i: usize, v: &[f32; 3]| i >= d.frag.flat || v[0] == v[1] && v[0] == v[2];
            if alike(i1, &ws) { k *= ws[2]; } else if alike(i0, &vs) { k *= vs[2]; (i0, vs) = (i1, ws); } else { two[i] = Some(g.var(i1, plane)); }
        }
        if i0 >= d.frag.flat { c[i] = [vs[2] * k, 0., 0.]; continue; }
        if vs[0] == vs[1] && vs[0] == vs[2] { c[i] = [vs[0] * k, 0., 0.]; continue; }
        c[i] = g.var(i0, plane).map(|v| v * k);
        fixed[i] = false;
        even = false;
    }
    // factors between 0 and 1 are quicker; numbers that are no numbers go the long way
    let tame = even && !adds && c.iter().all(|c| c[0] >= 0. && c[0] <= 1.);
    if even && !tame && c.iter().zip(&ad).any(|(c, a)| !(c[0].abs() < 100. && a.abs() < 100.)) { return false; }
    let snap = if q.samp == NOWHERE { None } else { let t = d.tex.get_unchecked(q.samp as usize); if t.n == 0 || t.f.class() != Class::Bytes && t.yuv.is_none() || t.swz.is_some() { return false; } Some(&**t) };
    let deepz = p.z.is_some() && d.ztest.is_some();
    let write = Writer::new(m, p.bufs[0].f.alpha());
    let colour = s.col[0].0.as_mut_ptr();
    let solid = if even { pack([c[0][0] + ad[0], c[1][0] + ad[1], c[2][0] + ad[2], c[3][0] + ad[3]]) } else { 0 };
    let Some(t) = snap else {
        for y in g.y0..g.y1 {
            let (l, r) = (s.l[y as usize].max(0), s.r[y as usize]);
            if l >= r { continue; }
            if deepz && !deep(d, s, &z, y, l, r) { continue; }
            let mk = if deepz { Some(s.mk.0.as_ptr()) } else { None };
            if even { if mk.is_none() && write.plain { std::slice::from_raw_parts_mut(colour.add(y as usize * T + l as usize), (r - l) as usize).fill(solid); continue; } s.row.0[(l & !7) as usize..(r + 7 & !7) as usize].fill(solid); }
            else { let mut x = l & !7;
                #[cfg(target_arch = "x86_64")]
                if quickly() { x = r + 7 & !7; super::fast::tint(s.row.0.as_mut_ptr(), (l & !7) as usize, x as usize, y, &c, &two, &fixed, &wp, g.flat, &ad, true); }
                while x < r { let e = colours(&c, &two, &fixed, &wp, g.flat, x, y); let e: [Fl; 4] = std::array::from_fn(|i| each!(k, e[i][k] + ad[i])); std::ptr::copy_nonoverlapping(pack8(&e).as_ptr(), s.row.0.as_mut_ptr().add(x as usize), 8); x += 8; } }
            write.line(s.row.0.as_ptr(), colour.add(y as usize * T), l, r, mk);
        }
        return true;
    };
    let (u, v) = (g.var(q.u as usize, plane), g.var(q.v as usize, plane));
    let known = tame && c.iter().all(|c| c[0] == 1.);
    let by: [u32; 4] = std::array::from_fn(|i| (c[i][0] * 256. + 0.5) as u32);
    let (far, to): ([i32; 4], [i32; 4]) = (std::array::from_fn(|i| (c[i][0] * 65536.).round() as i32), std::array::from_fn(|i| (ad[i] * 255. * 65536.) as i32 + 0x8000));
    let same = q.t == [0, 1, 2, 3];
    // level and filter are the same for all of a triangle that is seen straight on
    let quads = t.quads();
    let mut way = Way::Any;
    let mut lod = 0f32;
    let bias = t.smp.bias + if q.bias == NOWHERE { 0. } else { f(s.sh.get_unchecked(q.bias as usize).0[0]) };
    let base = &t.lv[0];
    if g.flat {
        if quads { let (w, h) = (base.w as f32, base.h as f32); let e = |i: usize| { let (a, b) = (u[i] * w, v[i] * h); a * a + b * b }; let sm = &t.smp; lod = clamp(0.5 * log2(max(max(e(1), e(2)), 1e-20)) + bias, sm.lo, sm.hi); }
        let lv = if !quads || lod <= 0. { Some((0, t.smp.mag)) } else { match t.smp.mip { 0 => Some((0, t.smp.min)), 1 => Some((((lod + 0.5).ceil() - 1.).max(0.) as usize, t.smp.min)), _ => if lod >= t.n as f32 - 1. { Some((t.n - 1, t.smp.min)) } else { None } } };
        if let Some((k, lin)) = lv { way = Way::One(k.min(t.n - 1), lin); } else if lod < t.n as f32 { let w = (fract(lod) * 256.) as u32; way = if w == 0 { Way::One(lod as usize, t.smp.min) } else { Way::Two(lod as usize, t.smp.min, w) }; }
    }
    for y in g.y0..g.y1 {
        let (l, r) = (s.l[y as usize].max(0), s.r[y as usize]);
        if l >= r { continue; }
        if deepz && !deep(d, s, &z, y, l, r) { continue; }
        let row = s.row.0.as_mut_ptr();
        let read = |k: usize, lin: bool, o: *mut u32| if v[1] == 0. && u[2] == 0. { line(t, &t.lv[k], lin, u[0] + u[1] * l as f32, u[1], v[0] + v[2] * y as f32, o, (r - l) as usize) }
            else { turn(t, &t.lv[k], lin, [u[0] + u[1] * l as f32 + u[2] * y as f32, v[0] + v[1] * l as f32 + v[2] * y as f32], [u[1], v[1]], o, (r - l) as usize) };
        let done = match way {
            Way::One(k, lin) => read(k, lin, row.add(l as usize)),
            // between two levels: a line of each
            Way::Two(k, lin, w) => { let mut b = [0u32; ROW]; let o = row.add(l as usize); read(k, lin, o) && read(k + 1, lin, b.as_mut_ptr()) && { for i in 0..(r - l) as usize { *o.add(i) = lerp1(*o.add(i), b[i], w); } true } }
            _ => false };
        if !done {
            let mut x = l & !7;
            while x < r {
                let e = |c: &[f32; 3]| -> Fl { let b = c[0] + c[2] * y as f32; each!(k, b + c[1] * (x as f32 + STEPS[k])) };
                let (mut uu, mut vv) = (e(&u), e(&v));
                let mut lo: Option<Fl> = None;
                if !g.flat {
                    let w = e(&wp);
                    let w: Fl = each!(k, 1. / w[k]);
                    uu = each!(k, uu[k] * w[k]);
                    vv = each!(k, vv[k] * w[k]);
                    if quads {
                        let (tw, th) = (base.w as f32, base.h as f32);
                        let sm = &t.smp;
                        lo = Some(each!(k, { let (ax, bx) = ((u[1] - uu[k] * wp[1]) * w[k] * tw, (v[1] - vv[k] * wp[1]) * w[k] * th); let (ay, by) = ((u[2] - uu[k] * wp[2]) * w[k] * tw, (v[2] - vv[k] * wp[2]) * w[k] * th); clamp(0.5 * log2(max(max(ax * ax + bx * bx, ay * ay + by * by), 1e-20)) + bias, sm.lo, sm.hi) }));
                    }
                } else if quads { lo = Some([lod; 8]); }
                if let Col::Bytes(b) = eight(t, uu, vv, &[0.; 8], lo.as_ref(), None, [0.; 3], &mut s.bl) { std::ptr::copy_nonoverlapping(b.as_ptr(), row.add(x as usize), 8); }
                x += 8;
            }
        }
        let (a, e) = ((l & !7) as usize, (r + 7 & !7) as usize);
        if !same { let t = q.t; let mut x = a; while x < e { let o = row.add(x); for k in 0..8 { let p = *o.add(k); let g = |c: usize| if t[c] == 4 { 255 } else { p >> (t[c] as u32 * 8) & 255 }; *o.add(k) = g(0) | g(1) << 8 | g(2) << 16 | g(3) << 24; } x += 8; } }
        if !known {
            let mut x = a;
            #[cfg(target_arch = "x86_64")]
            if quickly() && (tame || !even) { if even { super::fast::times(row, a, e, &by); } else { super::fast::tint(row, a, e, y, &c, &two, &fixed, &wp, g.flat, &ad, false); } x = e; }
            while x < e {
                let o = row.add(x);
                if even && !tame {
                    let ch = |c: usize| -> In { let (f, t) = (far[c], to[c]); each!(k, ((*o.add(k) >> (c as u32 * 8) & 255) as i32 * f + t >> 16).max(0).min(255)) };
                    let (r, g, b, a) = (ch(0), ch(1), ch(2), ch(3));
                    for k in 0..8 { *o.add(k) = (r[k] | g[k] << 8 | b[k] << 16 | a[k] << 24) as u32; }
                } else if even {
                    for k in 0..8 { let p = *o.add(k); let g = |c: u32| ((p >> (c * 8) & 255) * by[c as usize] + 128) >> 8; *o.add(k) = g(0) | g(1) << 8 | g(2) << 16 | g(3) << 24; }
                } else {
                    let e = colours(&c, &two, &fixed, &wp, g.flat, x as i32, y);
                    let p: [u32; 8] = each!(k, *o.add(k));
                    let m: [Fl; 4] = std::array::from_fn(|c| each!(k, (p[k] >> (c * 8) & 255) as f32 * (1. / 255.) * e[c][k] + ad[c]));
                    std::ptr::copy_nonoverlapping(pack8(&m).as_ptr(), o, 8);
                }
                x += 8;
            }
        }
        write.line(row, colour.add(y as usize * T), l, r, if deepz { Some(s.mk.0.as_ptr()) } else { None });
    }
    true
}
#[derive(Clone, Copy)]
enum Way { Any, One(usize, bool), Two(usize, bool, u32) }
#[inline(always)]
fn colours(c: &[[f32; 3]; 4], two: &[Option<[f32; 3]>; 4], fixed: &[bool; 4], wp: &[f32; 3], flat: bool, x: i32, y: i32) -> [Fl; 4] {
    let e = |c: &[f32; 3]| -> Fl { let b = c[0] + c[2] * y as f32; each!(k, b + c[1] * (x as f32 + STEPS[k])) };
    let more = |i: usize, q: Fl, w: Option<&Fl>| -> Fl { match &two[i] { Some(c) => { let z = e(c); match w { Some(w) => each!(k, q[k] * (z[k] * w[k])), None => each!(k, q[k] * z[k]) } } None => q } };
    if flat { return std::array::from_fn(|i| more(i, e(&c[i]), None)); }
    let w = e(wp);
    let w: Fl = each!(k, 1. / w[k]);
    // what is the same everywhere was not divided
    std::array::from_fn(|i| if fixed[i] { [c[i][0]; 8] } else { let q = e(&c[i]); more(i, each!(k, q[k] * w[k]), Some(&w)) })
}
#[inline(always)]
fn pack8(c: &[Fl; 4]) -> [u32; 8] { let q: [[i32; 8]; 4] = std::array::from_fn(|i| each!(k, int(clamp(c[i][k], 0., 1.) * 255. + 0.5))); each!(k, (q[0][k] | q[1][k] << 8 | q[2][k] << 16 | q[3][k] << 24) as u32) }

/// A line of a picture that lies straight: from `u` on, `du` further each pixel. False: not one of the simple cases.
#[inline(always)]
unsafe fn line(t: &Snap, l: &Lv, linear: bool, u: f32, du: f32, v: f32, o: *mut u32, n: usize) -> bool {
    if t.f != F::Rgba8 && t.f != F::Rgb565 && t.f != F::Rgba4 && t.f != F::Rgb8 && t.f != F::A8 || t.yuv.is_some() { return false; }
    let (w, h) = (l.w as f32, l.h as f32);
    // all in one go through the picture, or not at all
    let (mut a, da) = (u * w, du * w);
    // coordinates that are no numbers, or absurd ones, go the long way
    if !(da.abs() < 1e6 && a.abs() < 1e9 && v.abs() < 1e9) { return false; }
    let e = a + da * (n - 1) as f32;
    if t.smp.wrap[0] == Wrap::Repeat && a >= w { let k = (a / w).floor() * w; a -= k; return a + da * (n - 1) as f32 <= w && line(t, l, linear, a / w, du, v, o, n); }
    let edge = t.smp.wrap[0] == Wrap::Clamp;
    if !edge && (a < 0.5 || e < 0.5 || a > w - 0.5 || e > w - 0.5) { return false; }
    let y = match t.smp.wrap[1] { Wrap::Repeat => fract(v) * h, Wrap::Clamp => clamp(v, 0., 1.) * h, _ => return false };
    let row = |y: i32| l.p.offset(y as isize * l.row as isize);
    macro_rules! read { ($p:expr, $x:expr) => { match t.f { F::Rgba8 => (($p as *const u32).add($x)).read_unaligned(), F::Rgb565 => wide(F::Rgb565, ($p as *const u16).add($x).read_unaligned() as u32), F::Rgba4 => wide(F::Rgba4, ($p as *const u16).add($x).read_unaligned() as u32), F::Rgb8 => ($p.add($x * 3) as *const u32).read_unaligned() | 0xff00_0000, _ => (*$p.add($x) as u32) << 24 } } }
    let last = l.w as i64 - 1;
    let one = (da - 1.).abs() * (n as f32) < 0.004;
    if !linear {
        let a = a + super::tex::TIE;
        let y = int(y + super::tex::TIE);
        let p = row(if y >= l.h && t.smp.wrap[1] == Wrap::Repeat { 0 } else { y.min(l.h - 1) });
        if one && a.floor() as i64 >= 0 && a.floor() as i64 + n as i64 <= l.w as i64 { let x = a.floor() as usize; if t.f == F::Rgba8 { std::ptr::copy_nonoverlapping((p as *const u32).add(x) as *const u8, o as *mut u8, n * 4); } else { for k in 0..n { *o.add(k) = read!(p, x + k); } } return true; }
        // steps of 1/65536 are good enough for a line in a tile
        let (mut x, dx) = ((a as f64 * 65536.) as i64, (da as f64 * 65536.) as i64);
        let end = x + dx * (n as i64 - 1);
        #[allow(unused_mut)]
        let mut done = 0;
        #[cfg(target_arch = "x86_64")]
        if t.f == F::Rgba8 && x >= 0 && (0..=65536).contains(&dx) && end < 1 << 30 && quickly() { done = super::fast::steps(p as *const u32, x as i32, dx as i32, l.w, o, n); x += dx * done as i64; }
        if x >> 16 >= 0 && end >> 16 >= 0 && x >> 16 <= last && end >> 16 <= last { for k in done..n { *o.add(k) = read!(p, (x >> 16) as usize); x += dx; } } else { for k in done..n { *o.add(k) = read!(p, (x >> 16).clamp(0, last) as usize); x += dx; } }
        return true;
    }
    let y = y - 0.5;
    let (iy, fy) = (y.floor(), ((y - y.floor()) * 256.) as u32);
    let (y0, y1) = if t.smp.wrap[1] == Wrap::Repeat { (if iy < 0. { l.h - 1 } else { iy as i32 }, if iy as i32 + 1 >= l.h { 0 } else { iy as i32 + 1 }) } else { ((iy as i32).clamp(0, l.h - 1), (iy as i32 + 1).clamp(0, l.h - 1)) };
    let (p, q) = (row(y0), row(y1));
    // two lines become one, then its pixels are mixed; `fx` between 0 and 256
    let mut buf = [0u32; T + 16];
    let x = a - 0.5;
    if one && fy == 0 && (x - x.round()).abs() < 0.004 && x.round() >= 0. && x.round() as i64 + n as i64 <= l.w as i64 { let x = x.round() as usize; if t.f == F::Rgba8 { std::ptr::copy_nonoverlapping((p as *const u32).add(x) as *const u8, o as *mut u8, n * 4); } else { for k in 0..n { *o.add(k) = read!(p, x + k); } } return true; }
    let (x0, dx) = ((x as f64 * 65536.).floor() as i64, (da as f64 * 65536.) as i64);
    let end = x0 + dx * (n as i64 - 1);
    let (lo, hi) = ((x0.min(end) >> 16).clamp(0, last), ((x0.max(end) >> 16) + 1).clamp(0, last));
    let m = (hi - lo + 1) as usize;
    if m > T + 8 {
        // much smaller than the picture: pixels are far apart
        for k in 0..n { let xx = x0 + dx * k as i64; let (i, j, fx) = ((xx >> 16).clamp(0, last) as usize, ((xx >> 16) + 1).clamp(0, last) as usize, (xx >> 8 & 255) as u32); let a = lerp1(read!(p, i), read!(q, i), fy); let b = lerp1(read!(p, j), read!(q, j), fy); *o.add(k) = lerp1(a, b, fx); }
        return true;
    }
    if t.f == F::Rgba8 && m >= 8 {
        let (p, q) = ((p as *const u32).add(lo as usize) as *const u8, (q as *const u32).add(lo as usize) as *const u8);
        #[cfg(target_arch = "x86_64")]
        let done = fy != 0 && quickly() && { super::fast::rows(p as *const u32, q as *const u32, fy, m, buf.as_mut_ptr()); true };
        #[cfg(not(target_arch = "x86_64"))]
        let done = false;
        if fy == 0 { std::ptr::copy_nonoverlapping(p, buf.as_mut_ptr() as *mut u8, m * 4); } else if !done {
            let (g, h) = (fy as u16, 256 - fy as u16);
            let b = buf.as_mut_ptr() as *mut u8;
            let mut i = 0;
            while i < m * 4 { let k = i.min(m * 4 - 32); let (x, y) = ((p.add(k) as *const [u8; 32]).read_unaligned(), (q.add(k) as *const [u8; 32]).read_unaligned()); let mut r = [0u8; 32]; for j in 0..32 { r[j] = ((x[j] as u16 * h + y[j] as u16 * g + 128) >> 8) as u8; } (b.add(k) as *mut [u8; 32]).write_unaligned(r); i += 32; }
        }
    } else { for i in 0..m { let k = lo as usize + i; buf[i] = if fy == 0 { read!(p, k) } else { lerp1(read!(p, k), read!(q, k), fy) }; } }
    buf[m] = buf[m - 1];
    let inside = x0 >= 0 && end >= 0 && (x0.max(end) >> 16) <= last;
    #[cfg(target_arch = "x86_64")]
    if quickly() && x0.abs().max(end.abs()) < 1 << 30 { super::fast::along(buf.as_ptr(), x0 as i32, dx as i32, lo as i32, last as i32, inside, o, n); return true; }
    let mut k = 0;
    while k < n {
        let c = (n - k).min(8);
        let mut a8 = [0u32; 8];
        let mut b8 = [0u32; 8];
        let mut f8 = [0i32; 8];
        for j in 0..c {
            let xx = x0 + dx * (k + j) as i64;
            if inside { let i = ((xx >> 16) - lo) as usize; a8[j] = *buf.get_unchecked(i); b8[j] = *buf.get_unchecked(i + 1); } else { a8[j] = buf[((xx >> 16).clamp(0, last) - lo) as usize]; b8[j] = buf[(((xx >> 16) + 1).clamp(0, last) - lo) as usize]; }
            f8[j] = (xx >> 8 & 255) as i32;
        }
        let r = mix8(&a8, &b8, &f8);
        std::ptr::copy_nonoverlapping(r.as_ptr(), o.add(k), c);
        k += c;
    }
    true
}
/// The same for a picture that is turned: straight through it, but not along its lines.
#[inline(always)]
unsafe fn turn(t: &Snap, l: &Lv, linear: bool, at: [f32; 2], d: [f32; 2], o: *mut u32, n: usize) -> bool {
    if t.f != F::Rgba8 || t.yuv.is_some() || l.w > 8192 || l.h > 8192 { return false; }
    let size = [l.w, l.h];
    let (mut x, mut dx) = ([0i32; 2], [0i32; 2]);
    // is all of it inside, so that nothing has to be held back at the edges?
    let mut inside = true;
    for i in 0..2 {
        let s = size[i] as f32;
        let shift = if linear { -0.5 } else { super::tex::TIE };
        let mut a = at[i] * s;
        let e = d[i] * s;
        if !(a.abs() < 16000. && e.abs() < 100.) { return false; }
        if t.smp.wrap[i] == Wrap::Repeat { a -= (a / s).floor() * s; } else if t.smp.wrap[i] != Wrap::Clamp { return false; }
        let (a, b) = (a + shift, a + shift + e * (n - 1) as f32);
        inside &= a >= 0.002 && b >= 0.002 && a < s - 1.01 && b < s - 1.01;
        // the steps are a little off, but not by much in one line of a tile
        (x[i], dx[i]) = ((a * 65536.).floor() as i32, (e * 65536.).round() as i32);
        if !inside && (a.min(b) < -16000. || a.max(b) > 16000.) { return false; }
    }
    let row = (l.row / 4) as i32;
    let p = l.p as *const u32;
    let rep = [t.smp.wrap[0] == Wrap::Repeat, t.smp.wrap[1] == Wrap::Repeat];
    #[cfg(target_arch = "x86_64")]
    if (inside || rep == [false; 2]) && quickly() { super::fast::across(p, row, size, x, dx, linear, inside, o, n); return true; }
    // a place in 0..size, whatever lies outside
    let back = |v: i32, i: usize| -> i32 { if rep[i] { v.rem_euclid(size[i]) } else { v.max(0).min(size[i] - 1) } };
    let mut k = 0;
    while k < n {
        let c = (n - k).min(8);
        let xs: In = each!(j, x[0] + dx[0] * (k + j) as i32);
        let ys: In = each!(j, x[1] + dx[1] * (k + j) as i32);
        let r: [u32; 8] = if !linear {
            if inside { let i: In = each!(j, (ys[j] >> 16) * row + (xs[j] >> 16)); let mut r = [0u32; 8]; for j in 0..c { r[j] = p.offset(i[j] as isize).read_unaligned(); } r }
            else { let mut r = [0u32; 8]; for j in 0..c { r[j] = p.offset((back(ys[j] >> 16, 1) * row + back(xs[j] >> 16, 0)) as isize).read_unaligned(); } r }
        } else {
            let (fx, fy): (In, In) = (each!(j, xs[j] >> 8 & 255), each!(j, ys[j] >> 8 & 255));
            let mut q = [[0u32; 8]; 4];
            if inside {
                let i: In = each!(j, (ys[j] >> 16) * row + (xs[j] >> 16));
                for j in 0..c { let a = p.offset(i[j] as isize); q[0][j] = a.read_unaligned(); q[1][j] = a.add(1).read_unaligned(); q[2][j] = a.offset(row as isize).read_unaligned(); q[3][j] = a.offset(row as isize + 1).read_unaligned(); }
            } else {
                for j in 0..c {
                    let (x0, x1, y0, y1) = (back(xs[j] >> 16, 0), back((xs[j] >> 16) + 1, 0), back(ys[j] >> 16, 1) * row, back((ys[j] >> 16) + 1, 1) * row);
                    q[0][j] = p.offset((y0 + x0) as isize).read_unaligned(); q[1][j] = p.offset((y0 + x1) as isize).read_unaligned(); q[2][j] = p.offset((y1 + x0) as isize).read_unaligned(); q[3][j] = p.offset((y1 + x1) as isize).read_unaligned();
                }
            }
            mix8(&mix8(&q[0], &q[1], &fx), &mix8(&q[2], &q[3], &fx), &fy)
        };
        std::ptr::copy_nonoverlapping(r.as_ptr(), o.add(k), c);
        k += c;
    }
    true
}
#[inline(always)]
fn lerp1(a: u32, b: u32, w: u32) -> u32 { let h = 256 - w; let rb = ((a & 0xff00ff) * h + (b & 0xff00ff) * w + 0x800080) >> 8 & 0xff00ff; let ga = ((a >> 8 & 0xff00ff) * h + (b >> 8 & 0xff00ff) * w + 0x800080) & 0xff00ff00; rb | ga }

// ---- into the picture ----
#[derive(Clone, Copy, PartialEq)]
pub enum How { Copy, Over, OverA, Pre, Add, Slow }
pub struct Writer<'a> { m: &'a Mix, pub how: How, pub mask: u32, plain: bool, k: [u16; 4], pub alpha: bool, /* alpha becomes 0, whatever the colours do */ pub gone: bool, /* use fast.rs */ quick: bool }
impl Writer<'_> {
    #[inline(always)]
    fn new(m: &Mix, alpha: bool) -> Writer<'_> {
        let mask = bytes_of(if alpha { m.mask } else { m.mask & 7 });
        let gone = m.on && alpha && m.a == [0, 0] && m.eq == [0, 0];
        let ma = if gone { m.c } else { m.a };
        let how = if !m.on { How::Copy } else if m.eq != [0, 0] { How::Slow } else { match (m.c, ma) { ([1, 0], [1, 0]) => How::Copy, ([4, 5], [4, 5]) => How::Over, ([4, 5], [1, 5]) => How::OverA, ([4, 5], _) if !alpha => How::Over, ([1, 5], [1, 5]) => How::Pre, ([1, 5], _) if !alpha => How::Pre, ([4, 1], [4, 1]) => How::Add, ([4, 1], _) if !alpha => How::Add, _ => How::Slow } };
        // where there is no alpha, it stays one
        Writer { m, how, mask, plain: how == How::Copy && !gone && (mask == !0 || !alpha && mask == 0xff_ffff), k: m.k.map(|v| (clamp(v, 0., 1.) * 255. + 0.5) as u16), alpha, gone: gone && how != How::Slow, quick: how != How::Slow && quickly() }
    }
    /// Pixels l..r of a line; `s`, `d` and the mask begin at the left of the tile.
    #[inline(always)]
    unsafe fn line(&self, s: *const u32, d: *mut u32, l: i32, r: i32, mk: Option<*const u32>) {
        let mask32 = if self.plain { !0 } else { self.mask };
        let force = if self.alpha { 0 } else { 0xff00_0000u32 };
        if self.plain && mk.is_none() && self.alpha { std::ptr::copy_nonoverlapping(s.add(l as usize), d.add(l as usize), (r - l) as usize); return; }
        #[cfg(target_arch = "x86_64")]
        if self.quick { return super::fast::line(self, s, d, l, r, mk); }
        let pre = self.how == How::Pre;
        let sees = mask32 == !0 && !self.gone && matches!(self.how, How::Over | How::OverA | How::Pre);
        let mut x = l & !7;
        while x < r {
            let (sp, dp) = (s.add(x as usize) as *const [u8; 32], d.add(x as usize) as *mut [u8; 32]);
            let a = sp.read_unaligned();
            if sees {
                // clear parts of a picture need nothing, solid ones only a copy
                let w: [u32; 8] = std::mem::transmute(a);
                let (mut any, mut all) = (0u32, !0u32);
                for v in w { any |= if pre { v } else { v & 0xff00_0000 }; all &= v; }
                if any == 0 { x += 8; continue; }
                if all >= 0xff00_0000 && mk.is_none() && x >= l && x + 8 <= r { let v: [u32; 8] = each!(k, w[k] | force); (dp as *mut [u32; 8]).write_unaligned(v); x += 8; continue; }
            }
            let b = dp.read_unaligned();
            #[inline(always)] fn div(v: u16) -> u16 { let t = v.wrapping_add(128); t.wrapping_add(t >> 8) >> 8 }
            let mut o = [0u8; 32];
            macro_rules! per { ($i:ident, $al:ident => $e:expr) => { { let mut al = [0u16; 32]; for $i in 0..32 { al[$i] = a[$i | 3] as u16; } for $i in 0..32 { let $al = al[$i]; o[$i] = $e as u8; } } } }
            match self.how {
                How::Copy => o = a,
                How::Over => per!(i, al => div(a[i] as u16 * al + b[i] as u16 * (255 - al))),
                How::OverA => { per!(i, al => div(a[i] as u16 * al + b[i] as u16 * (255 - al))); for k in 0..8 { let i = k * 4 + 3; o[i] = (a[i] as u16 + div(b[i] as u16 * (255 - a[i] as u16))).min(255) as u8; } }
                How::Pre => per!(i, al => (a[i] as u16 + div(b[i] as u16 * (255 - al))).min(255)),
                How::Add => per!(i, al => (div(a[i] as u16 * al) + b[i] as u16).min(255)),
                How::Slow => o = std::mem::transmute(mixed8(self.m, &self.k, &std::mem::transmute(a), &std::mem::transmute(b))),
            }
            if self.gone { for k in 0..8 { o[k * 4 + 3] = 0; } }
            let (n, old): ([u32; 8], [u32; 8]) = (std::mem::transmute(o), std::mem::transmute(b));
            let whole = x >= l && x + 8 <= r;
            let mut m = [mask32; 8];
            if let Some(k) = mk { let q = k.add(x as usize); for k in 0..8 { m[k] &= *q.add(k); } } else if !whole { for k in 0..8 { m[k] &= super::math::mask(x + k as i32 >= l && x + (k as i32) < r); } }
            let res: [u32; 8] = each!(k, sel(m[k], n[k], old[k]) | force);
            (dp as *mut [u32; 8]).write_unaligned(res);
            x += 8;
        }
    }
}
/// The rare ways to mix, for eight pixels: what the factors are is the same for all of them.
#[inline(always)]
fn mixed8(m: &Mix, k: &[u16; 4], s: &[u32; 8], d: &[u32; 8]) -> [u32; 8] {
    type U8 = [u32; 8];
    #[inline(always)] fn ch(v: &U8, i: usize) -> U8 { each!(k, v[k] >> (i as u32 * 8) & 255) }
    let (sa, da) = (ch(s, 3), ch(d, 3));
    let mut o = [0u32; 8];
    for i in 0..4 {
        let (f, e) = if i == 3 { (m.a, m.eq[1]) } else { (m.c, m.eq[0]) };
        let (x, y) = (ch(s, i), ch(d, i));
        let fac = |c: u8| -> U8 { match c { 0 => [0; 8], 1 => [255; 8], 2 => x, 3 => each!(k, 255 - x[k]), 4 => sa, 5 => each!(k, 255 - sa[k]), 6 => da, 7 => each!(k, 255 - da[k]), 8 => y, 9 => each!(k, 255 - y[k]), 10 => if i == 3 { [255; 8] } else { each!(k, sa[k].min(255 - da[k])) }, 11 => [k[i] as u32; 8], 12 => [255 - k[i] as u32; 8], 13 => [k[3] as u32; 8], _ => [255 - k[3] as u32; 8] } };
        #[inline(always)] fn div(v: u32) -> u32 { let t = v + 128; ((t + (t >> 8)) >> 8).min(255) }
        let r: U8 = if e > 2 { if e == 3 { each!(k, x[k].min(y[k])) } else { each!(k, x[k].max(y[k])) } } else {
            let (p, q) = (fac(f[0]), fac(f[1]));
            let (p, q): (U8, U8) = (each!(k, x[k] * p[k]), each!(k, y[k] * q[k]));
            match e { 0 => each!(k, div(p[k] + q[k])), 1 => each!(k, div(p[k].saturating_sub(q[k]))), _ => each!(k, div(q[k].saturating_sub(p[k]))) }
        };
        for k in 0..8 { o[k] |= r[k] << (i * 8); }
    }
    o
}
/// The same for one pixel, to compare with
#[cfg(test)]
fn mix1(m: &Mix, k: &[u16; 4], s: [u16; 4], d: [u16; 4]) -> [u16; 4] {
    let div = |v: u32| { let t = v + 128; (t + (t >> 8)) >> 8 };
    let fac = |c: u8, i: usize| -> u32 { (match c { 0 => 0, 1 => 255, 2 => s[i], 3 => 255 - s[i], 4 => s[3], 5 => 255 - s[3], 6 => d[3], 7 => 255 - d[3], 8 => d[i], 9 => 255 - d[i], 10 => if i == 3 { 255 } else { s[3].min(255 - d[3]) }, 11 => k[i], 12 => 255 - k[i], 13 => k[3], _ => 255 - k[3] }) as u32 };
    std::array::from_fn(|i| {
        let (f, e) = if i == 3 { (m.a, m.eq[1]) } else { (m.c, m.eq[0]) };
        let (x, y) = (s[i] as u32 * fac(f[0], i), d[i] as u32 * fac(f[1], i));
        (match e { 0 => div(x + y).min(255), 1 => div(x.saturating_sub(y)).min(255), 2 => div(y.saturating_sub(x)).min(255), 3 => s[i].min(d[i]) as u32, _ => s[i].max(d[i]) as u32 }) as u16
    })
}
fn mix_wide(m: &Mix, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    let fac = |c: u8, i: usize| match c { 0 => 0., 1 => 1., 2 => s[i], 3 => 1. - s[i], 4 => s[3], 5 => 1. - s[3], 6 => d[3], 7 => 1. - d[3], 8 => d[i], 9 => 1. - d[i], 10 => if i == 3 { 1. } else { min(s[3], 1. - d[3]) }, 11 => m.k[i], 12 => 1. - m.k[i], 13 => m.k[3], _ => 1. - m.k[3] };
    std::array::from_fn(|i| { let (f, e) = if i == 3 { (m.a, m.eq[1]) } else { (m.c, m.eq[0]) }; let (x, y) = (s[i] * fac(f[0], i), d[i] * fac(f[1], i)); match e { 0 => x + y, 1 => x - y, 2 => y - x, 3 => min(s[i], d[i]), _ => max(s[i], d[i]) } })
}
fn step(op: u8, v: u8, r: u8) -> u8 { match op { 0 => v, 1 => 0, 2 => r, 3 => v.saturating_add(1), 4 => v.saturating_sub(1), 5 => !v, 6 => v.wrapping_add(1), _ => v.wrapping_sub(1) } }

/// Any shader: which pixels need it, and with which values from the vertices. In pairs of lines if neighbours matter.
#[inline(always)]
unsafe fn shade(p: &Pass, d: &Draw, g: &Geo, plane: &impl Fn(f64, f64, f64) -> [f32; 3], z: [f32; 3], wp: [f32; 3], s: &mut Scratch) {
    let fr = &*d.frag;
    let code = &fr.code;
    if !s.w.set {
        let w = &mut s.w;
        w.set = true;
        w.quads = code.quads || code.tx.iter().any(|t| t.mode < 2 && d.tex.get_unchecked(t.samp as usize).quads());
        w.tex = std::array::from_fn(|i| d.tex.get(i).map_or(std::ptr::null(), |t| &**t as *const Snap));
        for (i, b) in d.blk.iter().enumerate().take(24) { w.blk[i] = (b.0.as_ptr().add(b.1.min(b.0.len())), b.2.min(b.0.len().saturating_sub(b.1))); }
    }
    let mut ready = false;
    let rows = if s.w.quads { 2 } else { 1 };
    let zuse = p.z.is_some() && d.ztest.is_some();
    let deep = zuse || d.stencil.is_some();
    let zlate = fr.depth != NOWHERE;
    // a shader that may leave out pixels: depth is written after it, and what is hidden now has to stay hidden until then
    let first = deep && !zlate && !(code.kills && (d.stencil.is_some() || d.ztest == Some(5)));
    #[cfg(target_arch = "x86_64")]
    if quickly() {
        // a stencil that nobody writes to may be asked before, too
        let keeps = d.stencil.map_or(true, |s| s.iter().all(|s| s.wmask == 0 || s.op == [0; 3]));
        return shade8(p, d, g, plane, &z, &wp, s, deep && !zlate && !(code.kills && (!keeps || d.ztest == Some(5))));
    }
    let mut y = if rows == 2 { g.y0 & !1 } else { g.y0 };
    while y < g.y1 {
        let (mut l, mut r) = (i32::MAX, 0);
        for e in y.max(g.y0)..(y + rows).min(g.y1) { let (a, b) = (s.l[e as usize].max(0), s.r[e as usize]); if a < b { l = l.min(a); r = r.max(b); } }
        let mut x = if l < r { l & !7 } else { r };
        while x < r {
            // ---- which pixels ----
            let j = s.w.n;
            let mut any = 0;
            for i in 0..rows {
                let e = y + i;
                let mut m = [0u32; 8];
                if e >= g.y0 && e < g.y1 {
                    let (a, b) = (s.l[e as usize], s.r[e as usize]);
                    m = each!(k, mask(x + k as i32 >= a && x + (k as i32) < b));
                    if first { early(p, d, g.front, s, &z, e, x, &mut m, !code.kills); }
                    for k in 0..8 { any |= m[k]; }
                }
                *s.live.get_unchecked_mut(j + i as usize) = W(m);
            }
            if any == 0 { x += 8; continue; }
            // ---- values from the vertices ----
            if !ready { ready = true; for (i, _) in &fr.inp { if let Inp::Var(k) = i { let k = *k as usize; s.grad[k] = if k >= fr.flat { [f(*g.v[2].add(HEAD + k)), 0., 0.] } else { g.var(k, plane) }; } } }
            let regs = s.regs.as_mut_ptr();
            for i in 0..rows as usize {
                let j = j + i;
                let (xf, e) = (x as f32, (y + i as i32) as f32);
                let pl = |c: &[f32; 3]| -> Fl { let b = c[0] + c[2] * e; each!(k, b + c[1] * (xf + STEPS[k])) };
                let w = if g.flat { [1.; 8] } else { let w = pl(&wp); each!(k, 1. / w[k]) };
                for (i, reg) in &fr.inp {
                    *regs.add(*reg as usize * STRIDE + j) = match i {
                        Inp::Var(k) => { let v = pl(s.grad.get_unchecked(*k as usize)); if g.flat || *k as usize >= fr.flat { wf(&v) } else { wf(&each!(k, v[k] * w[k])) } }
                        Inp::X => wf(&each!(k, xf + STEPS[k] + g.ox as f32 + 0.5)), Inp::Y => { let v = e + g.oy as f32 + 0.5; wf(&[if p.flip { p.h as f32 - v } else { v }; 8]) }
                        Inp::Z => { let v = pl(&z); wf(&each!(k, clamp(v[k], 0., 1.))) } Inp::W => wf(&pl(&wp)), Inp::Front => W([mask(g.front); 8]),
                    };
                }
                (s.w.x[j], s.w.y[j], s.w.front[j]) = (x as u8, (y + i as i32) as u8, g.front);
                if code.kills && zuse && !zlate { zline(s, &z, y + i as i32, x); s.w.z[j] = each!(k, s.zr.0[k]); }
            }
            s.w.n = j + rows as usize;
            if s.w.n + rows as usize > STRIDE { flush(p, s); }
            x += 8;
        }
        y += rows;
    }
}
/// The same with AVX2
#[cfg(target_arch = "x86_64")]
#[inline] #[target_feature(enable = "avx2")]
unsafe fn shade8(p: &Pass, d: &Draw, g: &Geo, plane: &impl Fn(f64, f64, f64) -> [f32; 3], z: &[f32; 3], wp: &[f32; 3], s: &mut Scratch, first: bool) {
    use std::arch::x86_64::*;
    let fr = &*d.frag;
    let kills = fr.code.kills && fr.depth == NOWHERE && p.z.is_some() && d.ztest.is_some();
    let rows = if s.w.quads { 2 } else { 1 };
    let ztest = if p.z.is_some() { d.ztest } else { None };
    let side = if p.st.is_some() { d.stencil.as_ref().map(|s| &s[!g.front as usize]) } else { None };
    let write = !fr.code.kills;
    // nobody will see a colour of this
    let blind = first && write && d.query.is_none() && d.mix.iter().all(|m| m.mask == 0);
    let (steps, ones) = (_mm256_loadu_ps(STEPS.as_ptr()), _mm256_set1_ps(1.));
    let lanes = _mm256_cvttps_epi32(steps);
    let mut ready = false;
    let mut y = if rows == 2 { g.y0 & !1 } else { g.y0 };
    while y < g.y1 {
        let ends = |s: &Scratch, e: i32| if e >= g.y0 && e < g.y1 { let (a, b) = (s.l[e as usize].max(0), s.r[e as usize]); if a < b { (a, b) } else { (T as i32, 0) } } else { (T as i32, 0) };
        let ends = [ends(s, y), if rows == 2 { ends(s, y + 1) } else { (T as i32, 0) }];
        let (mut x, r) = (ends[0].0.min(ends[1].0) & !7, ends[0].1.max(ends[1].1));
        while x < r {
            let j = s.w.n;
            let xs = _mm256_add_ps(_mm256_set1_ps(x as f32), steps);
            let pl = |c: &[f32; 3], e: i32| _mm256_add_ps(_mm256_set1_ps(c[0] + c[2] * e as f32), _mm256_mul_ps(_mm256_set1_ps(c[1]), xs));
            let depth = |e: i32| _mm256_cvttps_epi32(_mm256_add_ps(_mm256_mul_ps(_mm256_min_ps(_mm256_max_ps(pl(z, e), _mm256_setzero_ps()), ones), _mm256_set1_ps(ZMAX)), _mm256_set1_ps(0.5)));
            // ---- which pixels ----
            let mut any = 0;
            for i in 0..rows {
                let (a, b) = ends[i as usize];
                let at = _mm256_add_epi32(_mm256_set1_epi32(x), lanes);
                let mut m = _mm256_and_si256(_mm256_cmpgt_epi32(at, _mm256_set1_epi32(a - 1)), _mm256_cmpgt_epi32(_mm256_set1_epi32(b), at));
                if first && b > 0 {
                    let o = (y + i) as usize * T + x as usize;
                    m = super::fast::tests(side, ztest, d.zwrite, s.st.as_mut_ptr().add(o), s.z.0.as_mut_ptr().add(o), if ztest.is_some() { depth(y + i) } else { lanes }, m, write);
                }
                any |= _mm256_movemask_epi8(m);
                _mm256_store_si256(s.live.as_mut_ptr().add(j + i as usize) as *mut __m256i, m);
            }
            if any == 0 || blind { x += 8; continue; }
            // ---- values from the vertices ----
            if !ready { ready = true; for (i, _) in &fr.inp { if let Inp::Var(k) = i { let k = *k as usize; s.grad[k] = if k >= fr.flat { [f(*g.v[2].add(HEAD + k)), 0., 0.] } else { g.var(k, plane) }; } } }
            let regs = s.regs.as_mut_ptr();
            for i in 0..rows {
                let (j, e) = (j + i as usize, y + i);
                let w = if g.flat { ones } else { _mm256_div_ps(ones, pl(wp, e)) };
                for (i, reg) in &fr.inp {
                    let v = match i {
                        Inp::Var(k) => { let v = pl(s.grad.get_unchecked(*k as usize), e); if g.flat || *k as usize >= fr.flat { v } else { _mm256_mul_ps(v, w) } }
                        Inp::X => _mm256_add_ps(_mm256_add_ps(xs, _mm256_set1_ps(g.ox as f32)), _mm256_set1_ps(0.5)), Inp::Y => { let v = e as f32 + g.oy as f32 + 0.5; _mm256_set1_ps(if p.flip { p.h as f32 - v } else { v }) }
                        Inp::Z => _mm256_min_ps(_mm256_max_ps(pl(z, e), _mm256_setzero_ps()), ones), Inp::W => pl(wp, e), Inp::Front => _mm256_castsi256_ps(_mm256_set1_epi32(mask(g.front) as i32)),
                    };
                    _mm256_store_ps(regs.add(*reg as usize * STRIDE + j) as *mut f32, v);
                }
                (s.w.x[j], s.w.y[j], s.w.front[j]) = (x as u8, e as u8, g.front);
                if kills { _mm256_storeu_si256(s.w.z[j].as_mut_ptr() as *mut __m256i, depth(e)); }
            }
            s.w.n = j + rows as usize;
            if s.w.n + rows as usize > STRIDE { flush(p, s); }
            x += 8;
        }
        y += rows;
    }
}
/// Stencil and depth after the shader, for those that wait at place j; their depth is in `zr`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn late(p: &Pass, d: &Draw, s: &mut Scratch, j: usize) {
    use std::arch::x86_64::*;
    let o = s.w.y[j] as usize * T + s.w.x[j] as usize;
    let (n, m) = (_mm256_loadu_si256(s.zr.0.as_ptr() as *const __m256i), s.live.as_mut_ptr().add(j) as *mut __m256i);
    let side = if p.st.is_some() { d.stencil.as_ref().map(|t| &t[!s.w.front[j] as usize]) } else { None };
    *m = super::fast::tests(side, if p.z.is_some() { d.ztest } else { None }, d.zwrite, s.st.as_mut_ptr().add(o), s.z.0.as_mut_ptr().add(o), n, *m, true);
}
/// Run the shader for those that wait, and put what comes out into the picture.
#[inline(never)]
unsafe fn flush(p: &Pass, s: &mut Scratch) {
    let d = p.draws.get_unchecked(s.sh_of);
    let fr = &*d.frag;
    let code = &fr.code;
    let n = std::mem::take(&mut s.w.n);
    let regs = s.regs.as_mut_ptr();
    let sh = s.sh.as_ptr();
    // in pictures that are drawn from the top, the line above is the next one
    let env = Env { uni: d.uni.as_ref().map_or(&[], |u| &u[..]), blk: &s.w.blk, tex: &s.w.tex, up: if p.flip { -1. } else { 1. } };
    if !run(&code.run, &code.tx, regs, sh, n, STRIDE, s.w.quads as usize, s.live.as_mut_ptr(), &env, &mut s.bl) { return; }
    let zuse = p.z.is_some() && d.ztest.is_some();
    let zlate = fr.depth != NOWHERE;
    // ---- depth after the shader, if it decided about it or about being there at all ----
    if (zlate || code.kills) && (zuse || d.stencil.is_some()) {
        for j in 0..n {
            let mut m = s.live[j].0;
            if m == [0; 8] { continue; }
            if zlate { let v = fl(&value(fr.depth, regs, sh, j)); let zc: [u32; 8] = each!(k, (clamp(v[k], 0., 1.) * ZMAX + 0.5) as u32); for k in 0..8 { s.zr.0[k] = zc[k]; } } else { for k in 0..8 { s.zr.0[k] = s.w.z[j][k]; } }
            #[cfg(target_arch = "x86_64")]
            if quickly() { late(p, d, s, j); continue; }
            tests(p, d, s.w.front[j], s, s.w.y[j] as i32, s.w.x[j] as i32, &mut m, zuse, true);
            s.live[j] = W(m);
        }
    }
    if let Some(c) = d.query { for j in 0..n { for k in 0..8 { s.count[c] += (s.live[j].0[k] & 1) as u64; } } }
    // ---- colours ----
    for (at, c) in &fr.col {
        let at = *at as usize;
        if at >= p.bufs.len() { continue; }
        let b = &p.bufs[at];
        let m = d.mix.get(at).unwrap_or(&d.mix[0]);
        if m.mask == 0 { continue; }
        if b.kind == Kind::Bytes {
            let wr = Writer::new(m, b.f.alpha());
            let to = s.col.get_unchecked_mut(at).0.as_mut_ptr();
            #[cfg(target_arch = "x86_64")]
            if wr.quick {
                let from = std::array::from_fn(|k| if c[k] == NOWHERE { Src(&ZERO, 0) } else if c[k] & SHARED != 0 { Src(sh.add((c[k] & !SHARED) as usize), 0) } else { Src(regs.add(c[k] as usize * STRIDE), 1) });
                super::fast::colours(&wr, &from, s.live.as_ptr(), n, &s.w.x, &s.w.y, to);
                continue;
            }
            for j in 0..n {
                if s.live[j].0 == [0; 8] { continue; }
                let v: [Fl; 4] = std::array::from_fn(|k| if c[k] == NOWHERE { [0.; 8] } else { fl(&value(c[k], regs, sh, j)) });
                let px = pack8(&v);
                wr.line(px.as_ptr(), to.add(s.w.y[j] as usize * T + s.w.x[j] as usize), 0, 8, Some(s.live[j].0.as_ptr()));
            }
            continue;
        }
        let ints = b.kind == Kind::Ints;
        for j in 0..n {
            let v: [W; 4] = std::array::from_fn(|k| if c[k] == NOWHERE { ZERO } else { value(c[k], regs, sh, j) });
            for k in 0..8 {
                if s.live[j].0[k] == 0 { continue; }
                let o = s.w.y[j] as usize * T + s.w.x[j] as usize + k;
                let mut new = v.map(|v| v.0[k]);
                if m.on && !ints { let old = [0, 1, 2, 3].map(|c| f(s.wide[at][c].0[o])); new = mix_wide(m, new.map(f), old).map(super::math::b); }
                for c in 0..4 { if m.mask >> c & 1 != 0 && (c < 3 || b.f.alpha()) { s.wide[at][c].0[o] = new[c]; } }
            }
        }
    }
}
#[inline(always)] unsafe fn value(o: u16, regs: *const W, sh: *const W, j: usize) -> W { if o & SHARED != 0 { *sh.add((o & !SHARED) as usize) } else { *regs.add(o as usize * STRIDE + j) } }
#[inline(always)] unsafe fn zline(s: &mut Scratch, z: &[f32; 3], y: i32, x: i32) { let b = z[0] + z[2] * y as f32; let n: In = each!(k, int(clamp(b + z[1] * (x as f32 + STEPS[k]), 0., 1.) * ZMAX + 0.5)); for k in 0..8 { s.zr.0[k] = n[k] as u32; } }
#[inline(always)]
unsafe fn early(p: &Pass, d: &Draw, front: bool, s: &mut Scratch, z: &[f32; 3], y: i32, x: i32, m: &mut [u32; 8], write: bool) {
    let zuse = p.z.is_some() && d.ztest.is_some();
    if zuse { zline(s, z, y, x); }
    tests(p, d, front, s, y, x, m, zuse, write)
}
/// Stencil and depth for eight pixels whose depth is in `zr`. Without `write` this only finds out who is not going to be seen.
#[inline(always)]
unsafe fn tests(p: &Pass, d: &Draw, front: bool, s: &mut Scratch, y: i32, x: i32, m: &mut [u32; 8], zuse: bool, write: bool) {
    let at = y as usize * T + x as usize;
    let zo = s.z.0.as_mut_ptr().add(at);
    let n: In = each!(k, s.zr.0[k] as i32);
    let old: In = each!(k, *zo.add(k) as i32);
    let zok: [u32; 8] = if !zuse { [!0; 8] } else { match d.ztest.unwrap() { 1 => each!(k, mask(n[k] < old[k])), 3 => each!(k, mask(n[k] <= old[k])), 7 => [!0; 8], 0 => [0; 8], 2 => each!(k, mask(n[k] == old[k])), 4 => each!(k, mask(n[k] > old[k])), 5 => each!(k, mask(n[k] != old[k])), _ => each!(k, mask(n[k] >= old[k])) } };
    if let (Some(st), true) = (&d.stencil, p.st.is_some()) {
        let sd = &st[!front as usize];
        for k in 0..8 {
            if m[k] == 0 || x as usize + k >= T { continue; }
            let v = s.st[at + k];
            let r = sd.refv & sd.rmask;
            let c = v & sd.rmask;
            let pass = match sd.func { 0 => false, 1 => r < c, 2 => r == c, 3 => r <= c, 4 => r > c, 5 => r != c, 6 => r >= c, _ => true };
            let op = if !pass { sd.op[0] } else if zok[k] == 0 { sd.op[1] } else { sd.op[2] };
            if write { s.st[at + k] = step(op, v, sd.refv) & sd.wmask | v & !sd.wmask; }
            if !pass || zok[k] == 0 { m[k] = 0; }
        }
    } else { for k in 0..8 { m[k] &= zok[k]; } }
    if write && zuse && d.zwrite { for k in 0..8 { *zo.add(k) = sel(m[k], n[k] as u32, old[k] as u32); } }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eight_pixels_mix_like_one() {
        let mut x = 0x1234_5678u32;
        let mut any = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; match x >> 29 { 0 => x & 0xff00_ff00, 1 => x | 0xff00_00ff, _ => x } };
        for c0 in 0..15u8 { for c1 in 0..15u8 { for e in 0..5u8 {
            let m = Mix { on: true, c: [c0, c1], a: [c1, c0], eq: [e, (e + c0) % 5], mask: 15, k: [0.; 4] };
            let k = [any() as u8 as u16, 255, 0, any() as u8 as u16];
            let (s, d): ([u32; 8], [u32; 8]) = (std::array::from_fn(|_| any()), std::array::from_fn(|_| any()));
            let r = mixed8(&m, &k, &s, &d);
            for i in 0..8 { let b = |v: u32| v.to_le_bytes().map(|b| b as u16); assert_eq!(r[i].to_le_bytes().map(|b| b as u16), mix1(&m, &k, b(s[i]), b(d[i])), "{m:?} {k:?} {:#x} {:#x}", s[i], d[i]); }
        } } }
    }
    /// Whole lines, the quick ways too, are what pixel by pixel gives.
    #[test]
    fn lines_mix_like_pixels() {
        let mut x = 0x9e37_79b9u32;
        let mut any = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; match x >> 29 { 0 => x & 0x00ff_ffff, 1 => x | 0xff00_0000, 2 => 0, _ => x } };
        for c in [[1, 0], [4, 5], [1, 5], [4, 1], [2, 0]] { for a in [[0, 0], [1, 0], [4, 5], [1, 5], [4, 1], [0, 1]] { for mask in [15, 7, 8] { for alpha in [true, false] { for _ in 0..20 {
            let m = Mix { on: true, c, a, eq: [0, 0], mask, k: [0.; 4] };
            let (s, d): ([u32; 64], [u32; 64]) = (std::array::from_fn(|_| any()), std::array::from_fn(|_| any() | if alpha { 0 } else { 0xff00_0000 }));
            let mut o = d;
            unsafe { Writer::new(&m, alpha).line(s.as_ptr(), o.as_mut_ptr(), 3, 50, None); }
            for i in 0..64 {
                let b = |v: u32| v.to_le_bytes().map(|b| b as u16);
                let r = mix1(&m, &[0; 4], b(s[i]), b(d[i])).map(|v| v as u8);
                let mut want = d[i].to_le_bytes();
                if (3..50).contains(&i) { for k in 0..4 { if mask >> k & 1 != 0 && (k < 3 || alpha) { want[k] = r[k]; } } }
                for k in 0..4 { assert!(o[i].to_le_bytes()[k].abs_diff(want[k]) <= 1, "{m:?} alpha {alpha} at {i}.{k}: {:#x} on {:#x} gives {:#x}, not {want:x?}", s[i], d[i], o[i]); }
            }
        } } } } }
    }
}
