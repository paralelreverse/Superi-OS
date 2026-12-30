//! Pictures: how they lie in memory, and how colours are read from them. They stay as they were given; what is packed
//! (ETC) gets unpacked a block at a time when somebody looks at it.
use super::etc;
use super::math::*;
use super::parse::Dim;
use crate::h264::Shot;
use std::rc::Rc;

/// Eight lanes. Whether they hold numbers with a point, integers or masks depends on who looks.
#[derive(Clone, Copy)]
#[repr(C, align(32))]
pub struct W(pub [u32; 8]);
pub const ZERO: W = W([0; 8]);
pub type Fl = [f32; 8];
pub type In = [i32; 8];
macro_rules! each { ($k:ident, $x:expr) => { { let mut o = [Default::default(); 8]; let mut $k = 0; while $k < 8 { o[$k] = $x; $k += 1; } o } } }
pub(crate) use each;
#[inline(always)] pub fn fl(w: &W) -> Fl { each!(k, f(w.0[k])) }
#[inline(always)] pub fn wf(x: &Fl) -> W { W(each!(k, b(x[k]))) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum F {
    // read as four times eight bits
    R8, Rg8, Rgb8, Rgba8, L8, A8, La8, Rgb565, Rgba4, Rgb5a1, Etc1, Etc2, Etc2a1, Etc2a8,
    // read as floats
    Srgb8, Srgba8, Setc2, Setc2a1, Setc2a8, R8s, Rg8s, Rgb8s, Rgba8s, Rgb10a2, R16f, Rg16f, Rgb16f, Rgba16f, R32f, Rg32f, Rgb32f, Rgba32f, B10f, E5, R11, R11s, Rg11, Rg11s,
    // read as integers: how many, how many bits, with a sign
    I(u8, u8, bool), Rgb10a2ui,
    // depth and stencil; D24 has its bits at the top
    D16, D24, D24s8, D32f, D32s8, S8,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Class { Bytes, Floats, Ints, Depth }
impl F {
    pub fn class(self) -> Class { use F::*; match self { R8 | Rg8 | Rgb8 | Rgba8 | L8 | A8 | La8 | Rgb565 | Rgba4 | Rgb5a1 | Etc1 | Etc2 | Etc2a1 | Etc2a8 => Class::Bytes, I(..) | Rgb10a2ui => Class::Ints, D16 | D24 | D24s8 | D32f | D32s8 | S8 => Class::Depth, _ => Class::Floats } }
    /// Bytes of a pixel, or of a block of four by four
    pub fn size(self) -> usize { use F::*; match self { R8 | L8 | A8 | R8s | S8 => 1, Rg8 | La8 | Rgb565 | Rgba4 | Rgb5a1 | Rg8s | R16f | D16 => 2, Rgb8 | Srgb8 | Rgb8s => 3, Rgb16f => 6, Rgba16f | Rg32f | D32s8 | Etc1 | Etc2 | Etc2a1 | Setc2 | Setc2a1 | R11 | R11s => 8, Rgb32f => 12, Rgba32f | Etc2a8 | Setc2a8 | Rg11 | Rg11s => 16, I(n, b, _) => n as usize * b as usize / 8, _ => 4 } }
    pub fn blocks(self) -> bool { use F::*; matches!(self, Etc1 | Etc2 | Etc2a1 | Etc2a8 | Setc2 | Setc2a1 | Setc2a8 | R11 | R11s | Rg11 | Rg11s) }
    pub fn alpha(self) -> bool { use F::*; match self { Rgba8 | A8 | La8 | Rgba4 | Rgb5a1 | Etc2a1 | Etc2a8 | Srgba8 | Setc2a1 | Setc2a8 | Rgba8s | Rgb10a2 | Rgba16f | Rgba32f | Rgb10a2ui => true, I(n, ..) => n == 4, _ => false } }
    /// Bytes of a row of pixels or blocks, number of such rows
    pub fn rows(self, w: usize, h: usize) -> (usize, usize) { if self.blocks() { (w.div_ceil(4) * self.size(), h.div_ceil(4)) } else { (w * self.size(), h) } }
}
/// The bytes of a picture: its own ones, or a plane of a video's picture, which nobody changes any more
#[derive(Clone)]
pub enum Bytes { Own(Vec<u8>), /* from where on, how many */ Lent(Rc<Shot>, usize, usize) }
impl std::ops::Deref for Bytes { type Target = [u8]; fn deref(&self) -> &[u8] { match self { Bytes::Own(v) => v, Bytes::Lent(f, a, n) => &f.px[*a..*a + *n] } } }
impl std::ops::DerefMut for Bytes { fn deref_mut(&mut self) -> &mut [u8] { if let Bytes::Lent(..) = self { *self = Bytes::Own(self.to_vec()); } match self { Bytes::Own(v) => v, _ => unreachable!() } } }
impl Bytes { pub fn take(self) -> Vec<u8> { match self { Bytes::Own(v) => v, b => b.to_vec() } } }
/// One picture of a texture. A few more bytes at the end, because what has three bytes is read as four.
pub struct Level { pub f: F, pub w: usize, pub h: usize, pub d: usize, pub row: usize, pub slice: usize, pub px: Bytes, /* known to have no pixel that lets something through */ pub solid: std::cell::Cell<bool>, /* which parts may be anything but zeros: bit i for the 64th part i of the bytes */ pub used: u64 }
impl Level {
    pub fn new(f: F, w: usize, h: usize, d: usize) -> Level { let (row, n) = f.rows(w, h); let slice = row * n; Level { f, w, h, d, row, slice, px: Bytes::Own(vec![0; slice * d + 4]), solid: Default::default(), used: !0 } }
    /// Samples of a video that lie in memory as this level would have them
    pub fn lent(f: F, w: usize, h: usize, row: usize, s: Rc<Shot>, at: usize) -> Level { Level { f, w, h, d: 1, row, slice: row * h, px: Bytes::Lent(s, at, row * (h - 1) + w), solid: Default::default(), used: !0 } }
    /// The same without a look at parts that are known to be empty: they do not need memory in the copy, either.
    pub fn copy(&self) -> Level {
        if self.used == !0 { return Level { px: self.px.clone(), solid: self.solid.clone(), ..*self }; }
        let (n, part) = (self.px.len(), self.part());
        let mut px = vec![0; n];
        for i in (0..64).filter(|i| self.used >> i & 1 != 0) { let (a, e) = ((i * part).min(n), ((i + 1) * part).min(n)); px[a..e].copy_from_slice(&self.px[a..e]); }
        Level { px: Bytes::Own(px), solid: self.solid.clone(), ..*self }
    }
    fn part(&self) -> usize { self.px.len().div_ceil(64) }
    /// Somebody writes `n` bytes from `a` on.
    pub fn uses(&mut self, a: usize, n: usize) { if n > 0 && self.used != !0 { let p = self.part(); let (i, j) = ((a / p).min(63), ((a + n - 1) / p).min(63)); self.used |= !0 >> (63 - (j - i)) << i; } }
    /// Nothing was written so far.
    pub fn blank(mut self) -> Level { self.used = 0; self }
    pub fn at(&self, x: usize, y: usize, z: usize) -> usize { z * self.slice + y * self.row + x * self.f.size() }
}

// ---- single pixels ----
#[inline(always)] fn r16(p: *const u8) -> u32 { unsafe { (p as *const u16).read_unaligned() as u32 } }
#[inline(always)] fn r32(p: *const u8) -> u32 { unsafe { (p as *const u32).read_unaligned() } }
#[inline(always)] fn x5(v: u32) -> u32 { v << 3 | v >> 2 }
#[inline(always)] fn x6(v: u32) -> u32 { v << 2 | v >> 4 }
/// What two bytes or less hold, as four times eight bits
#[inline(always)]
pub fn wide(f: F, v: u32) -> u32 {
    match f {
        F::R8 => v & 255 | 0xff00_0000, F::L8 => (v & 255) * 0x10101 | 0xff00_0000, F::A8 => v << 24, F::Rg8 => v & 0xffff | 0xff00_0000, F::La8 => (v & 255) * 0x10101 | (v & 0xff00) << 16,
        F::Rgb565 => x5(v >> 11 & 31) | x6(v >> 5 & 63) << 8 | x5(v & 31) << 16 | 0xff00_0000,
        F::Rgba4 => { let n = (v >> 12 & 15) | (v >> 8 & 15) << 8 | (v >> 4 & 15) << 16 | (v & 15) << 24; n | n << 4 }
        F::Rgb5a1 => x5(v >> 11 & 31) | x5(v >> 6 & 31) << 8 | x5(v >> 1 & 31) << 16 | (v & 1) * 0xff00_0000,
        F::Rgb8 => v | 0xff00_0000,
        _ => v,
    }
}
fn lut() -> &'static [f32; 256] { static L: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new(); L.get_or_init(|| std::array::from_fn(|i| srgb(i as f32 / 255.))) }
pub fn unpack4(c: u32) -> [f32; 4] { [0, 8, 16, 24].map(|s| (c >> s & 255) as f32 / 255.) }
fn sized(f: F, p: *const u8) -> u32 { match f.size() { 1 => unsafe { *p as u32 }, 2 => r16(p), _ => r32(p) } }
/// A pixel that is not in a block. Integers come as they are, in the bits of the floats.
pub fn get(q: F, p: *const u8) -> [f32; 4] {
    let s8 = |k: usize| unsafe { (*p.add(k) as i8 as f32 / 127.).max(-1.) };
    let h = |k: usize| half(r16(p.wrapping_add(k * 2)));
    let g = |k: usize| f(r32(p.wrapping_add(k * 4)));
    let e = f(1);
    match q {
        F::Srgb8 | F::Srgba8 => { let c = r32(p); let l = lut(); [l[(c & 255) as usize], l[(c >> 8 & 255) as usize], l[(c >> 16 & 255) as usize], if q == F::Srgb8 { 1. } else { (c >> 24) as f32 / 255. }] }
        F::R8s => [s8(0), 0., 0., 1.], F::Rg8s => [s8(0), s8(1), 0., 1.], F::Rgb8s => [s8(0), s8(1), s8(2), 1.], F::Rgba8s => [s8(0), s8(1), s8(2), s8(3)],
        F::Rgb10a2 => { let v = r32(p); [(v & 1023) as f32 / 1023., (v >> 10 & 1023) as f32 / 1023., (v >> 20 & 1023) as f32 / 1023., (v >> 30) as f32 / 3.] }
        F::R16f => [h(0), 0., 0., 1.], F::Rg16f => [h(0), h(1), 0., 1.], F::Rgb16f => [h(0), h(1), h(2), 1.], F::Rgba16f => [h(0), h(1), h(2), h(3)],
        F::R32f => [g(0), 0., 0., 1.], F::Rg32f => [g(0), g(1), 0., 1.], F::Rgb32f => [g(0), g(1), g(2), 1.], F::Rgba32f => [g(0), g(1), g(2), g(3)],
        F::B10f => { let v = r32(p); [small(v & 2047, 6), small(v >> 11 & 2047, 6), small(v >> 22, 5), 1.] }
        F::E5 => { let v = r32(p); let s = f(((v >> 27) + 127 - 24) << 23); [(v & 511) as f32 * s, (v >> 9 & 511) as f32 * s, (v >> 18 & 511) as f32 * s, 1.] }
        F::I(n, bits, sign) => { let mut o = [f(0), f(0), f(0), e]; for k in 0..n as usize { let v = match bits { 8 => unsafe { *p.add(k) as u32 }, 16 => r16(p.wrapping_add(k * 2)), _ => r32(p.wrapping_add(k * 4)) }; let u = 32 - bits as u32; o[k] = f(if sign { ((v << u) as i32 >> u) as u32 } else { v }); } o }
        F::Rgb10a2ui => { let v = r32(p); [f(v & 1023), f(v >> 10 & 1023), f(v >> 20 & 1023), f(v >> 30)] }
        F::D16 => [r16(p) as f32 / 65535., 0., 0., 1.], F::D24 | F::D24s8 => [(r32(p) >> 8) as f32 / 16_777_215., 0., 0., 1.], F::D32f | F::D32s8 => [g(0), 0., 0., 1.], F::S8 => [0., 0., 0., 1.],
        _ => unpack4(wide(q, sized(q, p))),
    }
}
/// Write a pixel. Integers as with `get`.
pub fn put(q: F, p: *mut u8, c: [f32; 4]) {
    let u = |v: f32, m: f32| (clamp(v, 0., 1.) * m + 0.5) as u32;
    let w = |k: usize, v: u32| unsafe { *p.add(k) = v as u8 };
    let w16 = |k: usize, v: u32| unsafe { (p.add(k * 2) as *mut u16).write_unaligned(v as u16) };
    let w32 = |k: usize, v: u32| unsafe { (p.add(k * 4) as *mut u32).write_unaligned(v) };
    let s = |v: f32| (clamp(v, -1., 1.) * 127.).round() as i32 as u32;
    match q {
        F::R8 | F::L8 => w(0, u(c[0], 255.)), F::A8 => w(0, u(c[3], 255.)), F::Rg8 => { w(0, u(c[0], 255.)); w(1, u(c[1], 255.)); } F::La8 => { w(0, u(c[0], 255.)); w(1, u(c[3], 255.)); }
        F::Rgb8 => for k in 0..3 { w(k, u(c[k], 255.)); }, F::Rgba8 => for k in 0..4 { w(k, u(c[k], 255.)); },
        F::Srgb8 | F::Srgba8 => { for k in 0..3 { w(k, u(to_srgb(clamp(c[k], 0., 1.)), 255.)); } if q == F::Srgba8 { w(3, u(c[3], 255.)); } }
        F::Rgb565 => w16(0, u(c[0], 31.) << 11 | u(c[1], 63.) << 5 | u(c[2], 31.)), F::Rgba4 => w16(0, u(c[0], 15.) << 12 | u(c[1], 15.) << 8 | u(c[2], 15.) << 4 | u(c[3], 15.)), F::Rgb5a1 => w16(0, u(c[0], 31.) << 11 | u(c[1], 31.) << 6 | u(c[2], 31.) << 1 | u(c[3], 1.)),
        F::R8s | F::Rg8s | F::Rgb8s | F::Rgba8s => for k in 0..q.size() { w(k, s(c[k])); },
        F::Rgb10a2 => w32(0, u(c[0], 1023.) | u(c[1], 1023.) << 10 | u(c[2], 1023.) << 20 | u(c[3], 3.) << 30),
        F::R16f | F::Rg16f | F::Rgb16f | F::Rgba16f => for k in 0..q.size() / 2 { w16(k, to_half(c[k])); },
        F::R32f | F::Rg32f | F::Rgb32f | F::Rgba32f => for k in 0..q.size() / 4 { w32(k, b(c[k])); },
        F::B10f => w32(0, to_small(c[0], 6) | to_small(c[1], 6) << 11 | to_small(c[2], 5) << 22),
        F::E5 => {
            let c = [0, 1, 2].map(|k| clamp(c[k], 0., 65408.));
            let m = max(c[0], max(c[1], c[2]));
            let mut e = ((b(m) >> 23) as i32 - 127).max(-16) + 16;
            let mut d = 2f32.powi(e - 24);
            if (m / d + 0.5).floor() >= 512. { d *= 2.; e += 1; }
            let q = |v: f32| (v / d + 0.5) as u32;
            w32(0, q(c[0]) | q(c[1]) << 9 | q(c[2]) << 18 | (e as u32) << 27)
        }
        F::I(n, bits, _) => for k in 0..n as usize { let v = b(c[k]); match bits { 8 => w(k, v), 16 => w16(k, v), _ => w32(k, v) } },
        F::Rgb10a2ui => w32(0, b(c[0]) & 1023 | (b(c[1]) & 1023) << 10 | (b(c[2]) & 1023) << 20 | b(c[3]) << 30),
        F::D16 => w16(0, u(c[0], 65535.)), F::D24 | F::D24s8 => { let old = r32(p) & 255; w32(0, ((clamp(c[0], 0., 1.) as f64 * 16_777_215. + 0.5) as u32) << 8 | old) } F::D32f | F::D32s8 => w32(0, b(c[0])),
        _ => {}
    }
}
/// Any pixel of a picture, slowly
pub fn pixel(l: &Level, x: usize, y: usize, z: usize) -> [f32; 4] {
    if !l.f.blocks() { return get(l.f, unsafe { l.px.as_ptr().add(l.at(x, y, z)) }); }
    let mut c = [[0f32; 4]; 16];
    block(l.f, &l.px[z * l.slice + (y >> 2) * l.row + (x >> 2) * l.f.size()..], &mut c);
    c[(y & 3) * 4 + (x & 3)]
}
fn block8(q: F, b: &[u8], out: &mut [u32; 16]) { match q { F::Etc2a8 | F::Setc2a8 => { etc::colour(&b[8..], false, out); etc::alpha(b, out); } F::Etc2a1 | F::Setc2a1 => etc::colour(b, true, out), _ => etc::colour(b, false, out) } }
fn block(q: F, b: &[u8], out: &mut [[f32; 4]; 16]) {
    let mut r = [0f32; 16];
    match q {
        F::R11 | F::R11s => { etc::eleven(b, q == F::R11s, &mut r); for k in 0..16 { out[k] = [r[k], 0., 0., 1.]; } }
        F::Rg11 | F::Rg11s => { let mut g = [0f32; 16]; etc::eleven(b, q == F::Rg11s, &mut r); etc::eleven(&b[8..], q == F::Rg11s, &mut g); for k in 0..16 { out[k] = [r[k], g[k], 0., 1.]; } }
        _ => { let mut c = [0u32; 16]; block8(q, b, &mut c); let s = matches!(q, F::Setc2 | F::Setc2a1 | F::Setc2a8); let l = lut(); for k in 0..16 { out[k] = if s { [l[(c[k] & 255) as usize], l[(c[k] >> 8 & 255) as usize], l[(c[k] >> 16 & 255) as usize], (c[k] >> 24) as f32 / 255.] } else { unpack4(c[k]) }; } }
    }
}

// ---- samplers ----
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wrap { Repeat, Clamp, Mirror }
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Samp { pub min: bool, pub mag: bool, /* between levels: 0 no levels, 1 the nearest, 2 linear */ pub mip: u8, pub wrap: [Wrap; 3], pub cmp: Option<u8>, /* how to compare once it does */ pub fun: u8, pub lo: f32, pub hi: f32, pub bias: f32 }
impl Default for Samp { fn default() -> Samp { Samp { min: false, mag: true, mip: 2, wrap: [Wrap::Repeat; 3], cmp: None, fun: 3, lo: -1000., hi: 1000., bias: 0. } } }
/// 0 never, less, equal, less or equal, greater, not equal, greater or equal, 7 always
#[inline(always)] pub fn compare(c: u8, x: f32, y: f32) -> bool { match c { 0 => false, 1 => x < y, 2 => x == y, 3 => x <= y, 4 => x > y, 5 => x != y, 6 => x >= y, _ => true } }
/// A picture that is not ours: planes of brightness and colour, as a decoder of video leaves them
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Planes { pub p: [*const u8; 3], pub st: [usize; 3], pub k: [f32; 6] }
#[derive(Clone, Copy)]
pub struct Lv { pub p: *const u8, pub w: i32, pub h: i32, pub d: i32, pub row: i32, pub slice: usize }
/// A texture with everything it takes to read from it, as it was at a draw call
pub struct Snap { pub dim: Dim, pub f: F, pub lv: Vec<Lv>, /* levels, faces of each */ pub n: usize, pub smp: Samp, pub swz: Option<[u8; 4]>, pub yuv: Option<Planes>, pub hold: Vec<Rc<Level>>, pub other: Option<Rc<dyn std::any::Any>>, /* none of its pixels lets through what is below */ pub opaque: bool, /* the loops in fast.rs can read it */ pub fast: bool }
impl Snap {
    pub fn black() -> Snap { Snap { dim: Dim::D2, f: F::Rgba8, lv: vec![], n: 0, smp: Samp { mip: 0, ..Default::default() }, swz: None, yuv: None, hold: vec![], other: None, opaque: true, fast: false } }
    /// Do neighbours decide which level or filter is used?
    pub fn quads(&self) -> bool { self.smp.mip != 0 && self.n > 1 || self.smp.min != self.smp.mag }
}
/// Unpacked blocks that were looked at last
pub struct Blocks { tag: [usize; 128], px: [[u32; 16]; 128] }
impl Blocks { pub fn new() -> Blocks { Blocks { tag: [0; 128], px: [[0; 16]; 128] } } pub fn clear(&mut self) { self.tag = [0; 128]; } }

/// Where a value comes from: eight lanes at a time, `1` further each time, or always the same
#[derive(Clone, Copy)]
pub struct Src(pub *const W, pub usize);
impl Src { #[inline(always)] pub unsafe fn at(&self, i: usize) -> Fl { fl(&*self.0.add(i * self.1)) } #[inline(always)] pub unsafe fn int(&self, i: usize) -> In { let w = &*self.0.add(i * self.1); each!(k, w.0[k] as i32) } }
#[derive(Clone, Copy)]
pub enum Which { Auto(Option<Src>), Level(Src), Grad([Src; 6]) }
pub struct Ask { pub c: [Src; 4], pub which: Which, pub off: [i8; 3], pub texel: bool, /* rounds, and how far away the lanes of the next row are */ pub n: usize, pub q: usize, pub out: [*mut W; 4] }

/// Positions of pixels next to each other, and how much of the second one: 0..256
/// Pixels often lie exactly between two texels. The later one is meant, whatever rounding has made of the place.
pub const TIE: f32 = 1. / 1024.;
#[inline(always)]
fn place(u: &Fl, m: Wrap, size: &Fl, linear: bool, off: f32) -> (In, In, In) {
    let u: Fl = if off != 0. { each!(k, u[k] + off / size[k]) } else { *u };
    let t: Fl = match m { Wrap::Repeat => each!(k, fract(clamp(u[k], -1e9, 1e9)) * size[k]), Wrap::Clamp => each!(k, clamp(u[k], 0., 1.) * size[k]), Wrap::Mirror => each!(k, (1. - (fract(clamp(u[k], -1e9, 1e9) * 0.5) * 2. - 1.).abs()) * size[k]) };
    let last: In = each!(k, int(size[k]) - 1);
    if !linear { let i: In = each!(k, int(t[k] + TIE)); let i: In = if m == Wrap::Repeat { each!(k, if i[k] > last[k] { 0 } else { i[k] }) } else { each!(k, i[k].min(last[k])) }; return (i, i, [0; 8]); }
    let x: Fl = each!(k, t[k] - 0.5);
    let fx: Fl = each!(k, x[k].floor());
    let w: In = each!(k, int((x[k] - fx[k]) * 256.));
    let i: In = each!(k, int(fx[k]));
    if m == Wrap::Repeat { (each!(k, if i[k] < 0 { last[k] } else { i[k].min(last[k]) }), each!(k, if i[k] >= last[k] { 0 } else { i[k] + 1 }), w) } else { (each!(k, i[k].max(0).min(last[k])), each!(k, (i[k] + 1).min(last[k])), w) }
}
#[inline(always)]
unsafe fn fetch8(q: F, p: *const u8, row: &In, x: &In, y: &In, bl: &mut Blocks) -> [u32; 8] {
    macro_rules! go { ($n:expr, $r:expr) => { { let a: In = each!(k, y[k] * row[k] + x[k] * $n); let v: [u32; 8] = each!(k, $r(p.offset(a[k] as isize))); each!(k, wide(q, v[k])) } } }
    let r1 = |p: *const u8| *p as u32;
    match q {
        F::Rgba8 => go!(4, r32), F::Rgb8 => go!(3, r32),
        // one arm each, so that the format is known in every one
        F::Rgb565 => { let q = F::Rgb565; let a: In = each!(k, y[k] * row[k] + x[k] * 2); let v: [u32; 8] = each!(k, r16(p.offset(a[k] as isize))); each!(k, wide(q, v[k])) }
        F::Rgba4 => { let q = F::Rgba4; let a: In = each!(k, y[k] * row[k] + x[k] * 2); let v: [u32; 8] = each!(k, r16(p.offset(a[k] as isize))); each!(k, wide(q, v[k])) }
        F::Rgb5a1 | F::La8 | F::Rg8 => go!(2, r16),
        F::A8 => { let q = F::A8; let a: In = each!(k, y[k] * row[k] + x[k]); let v: [u32; 8] = each!(k, r1(p.offset(a[k] as isize))); each!(k, wide(q, v[k])) }
        F::R8 | F::L8 => go!(1, r1),
        _ => {
            let z = q.size() as i32;
            each!(k, {
                let at = p.offset(((y[k] >> 2) * row[k] + (x[k] >> 2) * z) as isize);
                let i = (at as usize >> 3 ^ at as usize >> 11) & 127;
                if bl.tag[i] != at as usize { bl.tag[i] = at as usize; block8(q, std::slice::from_raw_parts(at, z as usize), &mut bl.px[i]); }
                bl.px[i][((y[k] & 3) * 4 + (x[k] & 3)) as usize]
            })
        }
    }
}
#[inline(always)]
unsafe fn fetch4(q: F, p: *const u8, row: &In, x: &In, y: &In) -> [Fl; 4] {
    let mut o = [[0f32; 8]; 4];
    for k in 0..8 {
        let c = if q.blocks() { let mut c = [[0f32; 4]; 16]; let z = q.size(); block(q, std::slice::from_raw_parts(p.offset(((y[k] >> 2) * row[k]) as isize).add((x[k] >> 2) as usize * z), z), &mut c); c[((y[k] & 3) * 4 + (x[k] & 3)) as usize] } else { get(q, p.offset((y[k] * row[k]) as isize).add(x[k] as usize * q.size())) };
        for i in 0..4 { o[i][k] = c[i]; }
    }
    o
}
/// Between two colours of four times eight bits, by `w` of 256
#[inline(always)]
pub fn mix8(p: &[u32; 8], q: &[u32; 8], w: &In) -> [u32; 8] {
    each!(k, { let (g, h) = (w[k] as u32, 256 - w[k] as u32);
        let rb = ((p[k] & 0xff00ff) * h + (q[k] & 0xff00ff) * g + 0x800080) >> 8 & 0xff00ff;
        let ga = ((p[k] >> 8 & 0xff00ff) * h + (q[k] >> 8 & 0xff00ff) * g + 0x800080) & 0xff00ff00;
        rb | ga })
}
#[derive(Clone, Copy)]
pub enum Col { Bytes([u32; 8]), Floats([Fl; 4]) }
/// Eight lanes that look at one level (and one face or slice each)
#[inline(always)]
unsafe fn level(t: &Snap, l: &Lv, u: &Fl, v: &Fl, extra: &In, linear: bool, off: [f32; 2], refer: Option<&Fl>, bl: &mut Blocks) -> Col {
    #[cfg(target_arch = "x86_64")]
    if t.fast && off == [0.; 2] { return Col::Bytes(super::fast::texels8(t, l, u, v, linear)); }
    let (w, h): (Fl, Fl) = ([l.w as f32; 8], [l.h as f32; 8]);
    let (x0, x1, fx) = place(u, t.smp.wrap[0], &w, linear, off[0]);
    let (y0, y1, fy) = place(v, t.smp.wrap[1], &h, linear, off[1]);
    let row: In = [l.row; 8];
    // the slice comes in as rows, so that 32 bits are enough for its place
    let rows = if l.row > 0 { (l.slice / l.row as usize) as i32 } else { 0 };
    let blk = t.f.blocks();
    let s = if blk { 4 } else { 1 };
    let y0: In = each!(k, y0[k] + extra[k] * rows * s);
    let y1: In = each!(k, y1[k] + extra[k] * rows * s);
    if let Some(y) = &t.yuv { return Col::Bytes(planes(y, l, &x0, &x1, &fx, &y0, &y1, &fy, linear)); }
    if t.f.class() == Class::Bytes {
        let a = fetch8(t.f, l.p, &row, &x0, &y0, bl);
        if !linear { return Col::Bytes(a); }
        let b = fetch8(t.f, l.p, &row, &x1, &y0, bl);
        let c = fetch8(t.f, l.p, &row, &x0, &y1, bl);
        let d = fetch8(t.f, l.p, &row, &x1, &y1, bl);
        return Col::Bytes(mix8(&mix8(&a, &b, &fx), &mix8(&c, &d, &fx), &fy));
    }
    let mut c = [fetch4(t.f, l.p, &row, &x0, &y0), [[0.; 8]; 4], [[0.; 8]; 4], [[0.; 8]; 4]];
    let four = linear && t.f.class() != Class::Ints;
    if four { c[1] = fetch4(t.f, l.p, &row, &x1, &y0); c[2] = fetch4(t.f, l.p, &row, &x0, &y1); c[3] = fetch4(t.f, l.p, &row, &x1, &y1); }
    if let (Some(r), Some(cmp)) = (refer, t.smp.cmp) { for c in c.iter_mut() { for k in 0..8 { c[0][k] = compare(cmp, clamp(r[k], 0., 1.), c[0][k]) as u32 as f32; } } }
    if !four { return Col::Floats(c[0]); }
    let mut o = [[0f32; 8]; 4];
    for i in 0..4 { o[i] = each!(k, { let (fx, fy) = (fx[k] as f32 / 256., fy[k] as f32 / 256.); let p = c[0][i][k] + (c[1][i][k] - c[0][i][k]) * fx; let q = c[2][i][k] + (c[3][i][k] - c[2][i][k]) * fx; p + (q - p) * fy }); }
    Col::Floats(o)
}
/// Colours of video: each plane is read by itself, chroma at half the size.
#[inline(always)]
unsafe fn planes(y: &Planes, l: &Lv, x0: &In, x1: &In, fx: &In, y0: &In, y1: &In, fy: &In, linear: bool) -> [u32; 8] {
    let bi = |p: *const u8, st: usize, x0: &In, x1: &In, fx: &In, y0: &In, y1: &In, fy: &In| -> Fl {
        let g = |x: &In, y: &In| -> In { each!(k, *p.add(y[k] as usize * st + x[k] as usize) as i32) };
        if !linear { let a = g(x0, y0); return each!(k, a[k] as f32); }
        let (a, b, c, d) = (g(x0, y0), g(x1, y0), g(x0, y1), g(x1, y1));
        each!(k, { let p = a[k] * (256 - fx[k]) + b[k] * fx[k]; let q = c[k] * (256 - fx[k]) + d[k] * fx[k]; (p * (256 - fy[k]) + q * fy[k]) as f32 * (1. / 65536.) })
    };
    let lum = bi(y.p[0], y.st[0], x0, x1, fx, y0, y1, fy);
    // the same place in planes of half the size
    let half = |i0: &In, w: &In, n: i32| -> (In, In, In) { let last = (n + 1) / 2 - 1; let t: In = each!(k, i0[k] * 256 + w[k] + 128 - 256 >> 1); (each!(k, (t[k] >> 8).max(0).min(last)), each!(k, ((t[k] >> 8) + 1).max(0).min(last)), each!(k, if t[k] < 0 { 0 } else { t[k] & 255 })) };
    let ((a, b, fa), (c, d, fc)) = (half(x0, fx, l.w), half(y0, fy, l.h));
    let (u, v) = (bi(y.p[1], y.st[1], &a, &b, &fa, &c, &d, &fc), bi(y.p[2], y.st[2], &a, &b, &fa, &c, &d, &fc));
    let k6 = y.k;
    each!(k, { let l = (lum[k] - k6[0]) * k6[1]; let (u, v) = (u[k] - 128., v[k] - 128.); let q = |x: f32| int(clamp(x + 0.5, 0., 255.)) as u32; q(l + k6[2] * v) | q(l - k6[3] * u - k6[4] * v) << 8 | q(l + k6[5] * u) << 16 | 0xff00_0000 })
}
#[inline(always)] fn pick(m: &[bool; 8], a: &Col, b: &Col) -> Col { match (a, b) { (Col::Bytes(a), Col::Bytes(b)) => Col::Bytes(each!(k, if m[k] { a[k] } else { b[k] })), (Col::Floats(a), Col::Floats(b)) => { let mut o = *b; for i in 0..4 { o[i] = each!(k, if m[k] { a[i][k] } else { b[i][k] }); } Col::Floats(o) } _ => *b } }
#[inline(always)] fn blend(a: &Col, b: &Col, w: &Fl) -> Col { match (a, b) { (Col::Bytes(a), Col::Bytes(b)) => { let w: In = each!(k, int(w[k] * 256.)); Col::Bytes(mix8(a, b, &w)) } (Col::Floats(a), Col::Floats(b)) => { let mut o = *a; for i in 0..4 { o[i] = each!(k, a[i][k] + (b[i][k] - a[i][k]) * w[k]); } Col::Floats(o) } _ => *a } }

/// Read colours for `n` times eight lanes.
#[inline(always)]
pub unsafe fn sample(t: &Snap, a: &Ask, bl: &mut Blocks) {
    let give = |i: usize, c: &Col| {
        let mut o = [ZERO; 4];
        match c { Col::Bytes(p) => for (j, s) in [0, 8, 16, 24].into_iter().enumerate() { o[j] = W(each!(k, b((p[k] >> s & 255) as f32 * (1. / 255.)))); }, Col::Floats(c) => for j in 0..4 { o[j] = wf(&c[j]); } }
        if let Some(s) = t.swz { let one = if t.f.class() == Class::Ints { 1 } else { b(1.) }; let p = o; for j in 0..4 { o[j] = match s[j] { 4 => ZERO, 5 => W([one; 8]), k => p[k as usize] }; } }
        for j in 0..4 { if !a.out[j].is_null() { *a.out[j].add(i) = o[j]; } }
    };
    if t.n == 0 { for i in 0..a.n { let one = if t.f.class() == Class::Ints { f(1) } else { 1. }; give(i, &Col::Floats([[0.; 8], [0.; 8], [0.; 8], [one; 8]])); } return; }
    let base = &t.lv[0];
    let shadow = t.smp.cmp.is_some() && t.f.class() == Class::Depth;
    for i in 0..a.n {
        let (u, v, w) = (a.c[0].at(i), a.c[1].at(i), a.c[2].at(i));
        let r = a.c[3].at(i);
        let refer = if shadow { Some(&r) } else { None };
        if a.texel {
            // whole numbers; outside there is nothing
            let (x, y, z, l) = (a.c[0].int(i), a.c[1].int(i), a.c[2].int(i), match a.which { Which::Level(s) => s.int(i), _ => [0; 8] });
            let mut o = [[0f32; 8]; 4];
            for k in 0..8 {
                let (x, y, z) = (x[k] + a.off[0] as i32, y[k] + a.off[1] as i32, if matches!(t.dim, Dim::D3 | Dim::Array) { z[k] + if t.dim == Dim::D3 { a.off[2] as i32 } else { 0 } } else { 0 });
                if l[k] < 0 || l[k] as usize >= t.n { continue; }
                let l = &t.lv[l[k] as usize];
                if x < 0 || y < 0 || z < 0 || x >= l.w || y >= l.h || z >= l.d { continue; }
                let p = l.p.add(z as usize * l.slice);
                let c = if t.f.class() == Class::Bytes { unpack4(fetch8(t.f, p, &[l.row; 8], &[x; 8], &[y; 8], bl)[0]) } else { let c = fetch4(t.f, p, &[l.row; 8], &[x; 8], &[y; 8]); [c[0][0], c[1][0], c[2][0], c[3][0]] };
                for j in 0..4 { o[j][k] = c[j]; }
            }
            give(i, &Col::Floats(o));
            continue;
        }
        // how much smaller than on the screen?
        let need = t.smp.mip != 0 && t.n > 1 || t.smp.min != t.smp.mag;
        let mut lod = [0f32; 8];
        if need {
            let j = if a.q > 0 { i % (2 * a.q) } else { 0 };
            let (near, far) = if a.q == 0 { (i, i) } else if j < a.q { (i, i + a.q) } else { (i - a.q, i) };
            let d = |s: &Src| -> (Fl, Fl) { let (p, q) = (s.at(near), s.at(far)); let me = if near == i { &p } else { &q }; (each!(k, me[k | 1] - me[k & !1]), each!(k, q[k & !1] - p[k & !1])) };
            let grads = match &a.which { Which::Grad(g) => Some([(g[0].at(i), g[3].at(i)), (g[1].at(i), g[4].at(i)), (g[2].at(i), g[5].at(i))]), Which::Auto(_) if a.q > 0 => Some([d(&a.c[0]), d(&a.c[1]), if matches!(t.dim, Dim::D3 | Dim::Cube) { d(&a.c[2]) } else { ([0.; 8], [0.; 8]) }]), _ => None };
            if let Some(g) = grads {
                let rho2: Fl = if t.dim == Dim::Cube {
                    each!(k, {
                        let c = [u[k], v[k], w[k]];
                        let m = if c[0].abs() >= c[1].abs() && c[0].abs() >= c[2].abs() { 0 } else if c[1].abs() >= c[2].abs() { 1 } else { 2 };
                        let (s, r) = ((m + 1) % 3, (m + 2) % 3);
                        let q = 0.5 * base.w as f32 / (c[m] * c[m]).max(1e-20);
                        let e = |x: bool| { let d = |j: usize| if x { g[j].0[k] } else { g[j].1[k] }; let p = (d(s) * c[m] - c[s] * d(m)) * q; let t = (d(r) * c[m] - c[r] * d(m)) * q; p * p + t * t };
                        max(e(true), e(false))
                    })
                } else {
                    let (sw, sh, sd) = (base.w as f32, base.h as f32, if t.dim == Dim::D3 { base.d as f32 } else { 0. });
                    each!(k, { let e = |x: &Fl, y: &Fl, z: &Fl| { let (p, q, r) = (x[k] * sw, y[k] * sh, z[k] * sd); p * p + q * q + r * r }; max(e(&g[0].0, &g[1].0, &g[2].0), e(&g[0].1, &g[1].1, &g[2].1)) })
                };
                lod = each!(k, 0.5 * log2(max(rho2[k], 1e-20)));
            }
            match &a.which { Which::Level(s) => lod = s.at(i), Which::Auto(Some(s)) => { let e = s.at(i); lod = each!(k, lod[k] + e[k]); } _ => {} }
            let sm = &t.smp;
            lod = each!(k, clamp(lod[k] + sm.bias, sm.lo, sm.hi));
        }
        give(i, &eight(t, u, v, &w, if need { Some(&lod) } else { None }, refer, [a.off[0] as f32, a.off[1] as f32, a.off[2] as f32], bl));
    }
}
/// Eight lanes with known places. `lod`: how much smaller than on the screen each of them is; none: nobody asks
#[inline(always)]
pub unsafe fn eight(t: &Snap, mut u: Fl, mut v: Fl, w: &Fl, lod: Option<&Fl>, refer: Option<&Fl>, off: [f32; 3], bl: &mut Blocks) -> Col {
    let faces = if t.dim == Dim::Cube { 6 } else { 1 };
    let mut face = [0i32; 8];
    let mut layer = [0i32; 8];
    match t.dim {
        Dim::Cube => {
            let (x, y, z) = (u, v, w);
            for k in 0..8 {
                let (ax, ay, az) = (x[k].abs(), y[k].abs(), z[k].abs());
                let (f, s, t, m) = if ax >= ay && ax >= az { if x[k] >= 0. { (0, -z[k], -y[k], ax) } else { (1, z[k], -y[k], ax) } } else if ay >= az { if y[k] >= 0. { (2, x[k], z[k], ay) } else { (3, x[k], -z[k], ay) } } else if z[k] >= 0. { (4, x[k], -y[k], az) } else { (5, -x[k], -y[k], az) };
                face[k] = f;
                let m = 0.5 / m.max(1e-30);
                u[k] = s * m + 0.5;
                v[k] = t * m + 0.5;
            }
        }
        Dim::Array => { let d = t.lv[0].d; layer = each!(k, int(clamp(w[k], 0., 65535.) + 0.5).min(d - 1)) }
        _ => {}
    }
    // at a level that all have in common
    let mut one = |lv: usize, linear: bool| -> Col {
        let mut res: Option<Col> = None;
        let mut todo = [true; 8];
        loop {
            let fc = if faces == 1 { 0 } else { face[todo.iter().position(|t| *t).unwrap()] };
            let l = t.lv.get_unchecked(lv * faces + fc as usize);
            let c = if t.dim == Dim::D3 {
                let (z0, z1, fz) = place(w, t.smp.wrap[2], &[l.d as f32; 8], linear, off[2]);
                let p = level(t, l, &u, &v, &z0, linear, [off[0], off[1]], refer, bl);
                if linear { let q = level(t, l, &u, &v, &z1, linear, [off[0], off[1]], refer, bl); blend(&p, &q, &each!(k, fz[k] as f32 / 256.)) } else { p }
            } else { level(t, l, &u, &v, &layer, linear, [off[0], off[1]], refer, bl) };
            if faces == 1 { return c; }
            let m: [bool; 8] = std::array::from_fn(|k| face[k] == fc);
            res = Some(match res { Some(r) => pick(&m, &c, &r), None => c });
            for k in 0..8 { if m[k] { todo[k] = false; } }
            if !todo.iter().any(|t| *t) { return res.unwrap(); }
        }
    };
    let lod = match lod { Some(l) => l, None => return one(0, t.smp.mag) };
    let small: [bool; 8] = each!(k, lod[k] > 0.);
    let (any, all) = (small.iter().any(|s| *s), small.iter().all(|s| *s));
    let mut c = Col::Bytes([0; 8]);
    if !all { c = one(0, t.smp.mag); }
    if any {
        let last = t.n as i32 - 1;
        let (d, w): (In, Fl) = match t.smp.mip { 0 => ([0; 8], [0.; 8]), 1 => (each!(k, int(clamp((lod[k] + 0.5).ceil() - 1., 0., 30.)).min(last)), [0.; 8]), _ => { let x: Fl = each!(k, clamp(lod[k], 0., last as f32)); (each!(k, int(x[k])), each!(k, x[k] - x[k].floor())) } };
        let mut res: Option<Col> = None;
        let mut todo = small;
        while let Some(k) = todo.iter().position(|t| *t) {
            let l = d[k];
            let m: [bool; 8] = each!(k, d[k] == l);
            let mut p = one(l as usize, t.smp.min);
            if t.smp.mip == 2 && l < last && (0..8).any(|k| m[k] && small[k] && w[k] > 0.) { let q = one(l as usize + 1, t.smp.min); p = blend(&p, &q, &w); }
            res = Some(match res { Some(r) => pick(&m, &p, &r), None => p });
            for k in 0..8 { if m[k] { todo[k] = false; } }
        }
        c = if all { res.unwrap() } else { pick(&small, &res.unwrap(), &c) };
    }
    c
}

/// The next smaller level of a picture
pub fn smaller(l: &Level, dim: Dim) -> Level {
    let (w, h, d) = ((l.w / 2).max(1), (l.h / 2).max(1), if dim == Dim::D3 { (l.d / 2).max(1) } else { l.d });
    let mut o = Level::new(l.f, w, h, d);
    let ints = l.f.class() == Class::Ints;
    for z in 0..d { for y in 0..h {
        let (y0, y1) = (y * l.h / h, ((y + 1) * l.h / h).max(y * l.h / h + 1) - 1);
        if l.f == F::Rgba8 && l.d == d && l.w == w * 2 && l.h == h * 2 {
            let (p, q) = (l.at(0, y0, z), l.at(0, y1, z));
            let at = o.at(0, y, z);
            let (a, c) = (&l.px[p..p + l.w * 4], &l.px[q..q + l.w * 4]);
            // nothing there: then it does not need memory in the small one, either
            let none = |s: &[u8]| s.chunks(32).all(|c| c.iter().fold(0, |a, b| a | b) == 0);
            if none(a) && none(c) { continue; }
            for ((a, c), o) in a.chunks_exact(8).zip(c.chunks_exact(8)).zip(o.px[at..at + w * 4].chunks_exact_mut(4)) { for k in 0..4 { o[k] = ((a[k] as u16 + a[k + 4] as u16 + c[k] as u16 + c[k + 4] as u16 + 2) >> 2) as u8; } }
            continue;
        }
        for x in 0..w {
            let (x0, x1) = (x * l.w / w, ((x + 1) * l.w / w).max(x * l.w / w + 1) - 1);
            let (z0, z1) = if l.d == d { (z, z) } else { (z * 2, (z * 2 + 1).min(l.d - 1)) };
            let mut s = [0f32; 4];
            if ints { s = pixel(l, x0, y0, z0); } else { for (x, y, z) in [(x0, y0, z0), (x1, y0, z0), (x0, y1, z0), (x1, y1, z0), (x0, y0, z1), (x1, y0, z1), (x0, y1, z1), (x1, y1, z1)] { let c = pixel(l, x, y, z); for k in 0..4 { s[k] += c[k] * 0.125; } } }
            let at = o.at(x, y, z);
            put(l.f, unsafe { o.px.as_mut_ptr().add(at) }, s);
        }
    } }
    o
}
