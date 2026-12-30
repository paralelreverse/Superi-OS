//! OpenGL ES 1.1, 2.0 and 3.0 without a graphics processor.
//!
//! Draw calls are not carried out but written down: vertices go through their shader at once, because the application may
//! change its buffers afterwards, and triangles are sorted into tiles of 64 by 64 pixels. Pixels come into being when
//! somebody looks: for the screen a band of lines at a time (`show.rs`), so that a frame needs no memory of its own; in memory
//! when the application reads them or uses them as a texture.
//!
//! `host.rs` is the other way: the graphics card of the computer draws.
//!
//! Nothing in here knows the virtual machine; `a64/gl.rs` and `fw/gl.rs` connect it with native code and Java.
pub mod api;
pub mod astc;
pub mod code;
pub mod draw;
pub mod etc;
pub mod exec;
pub mod ir;
#[cfg(target_arch = "x86_64")]
pub mod fast;
pub mod host;
#[cfg(target_arch = "x86_64")]
pub mod jit;
pub mod lex;
pub mod lower;
pub mod math;
pub mod one;
pub mod parse;
pub mod pool;
pub mod prog;
pub mod raster;
pub mod rec;
#[cfg(any(test, feature = "scenes"))]
pub mod scenes;
pub mod show;
pub mod tex;
use parse::Dim;
use prog::*;
use raster::*;
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::rc::Rc;
use tex::*;

pub const UNITS: usize = 32;
pub const ATTRS: usize = 16;
pub const DRAWS: usize = 4;
pub const INVALID_ENUM: u32 = 0x500;
pub const INVALID_VALUE: u32 = 0x501;
pub const INVALID_OPERATION: u32 = 0x502;
pub const OUT_OF_MEMORY: u32 = 0x505;
pub const INVALID_FRAMEBUFFER: u32 = 0x506;
/// Largest picture
pub const MAX: usize = 4096;

#[derive(Default)]
pub struct Buffer { pub d: Rc<Vec<u8>>, pub usage: u32, /* from, how many, how */ pub map: Option<(usize, usize, u32)> }
pub struct Texture { pub dim: Dim, /* levels, faces of each */ pub lv: Vec<Option<Rc<Level>>>, pub smp: Samp, pub base: usize, pub max: usize, pub swz: [u8; 4], /* number of levels if it cannot be changed any more */ pub fixed: usize, pub snap: Option<Rc<Snap>>, pub yuv: Option<(Planes, i32, i32, Rc<dyn std::any::Any>)>, pub bias: f32, pub auto: bool, pub used: bool }
impl Texture {
    pub fn new(dim: Dim) -> Texture { let ext = dim == Dim::Ext; Texture { dim, lv: vec![], smp: Samp { mip: if ext { 0 } else { 1 }, wrap: if ext { [Wrap::Clamp; 3] } else { [Wrap::Repeat; 3] }, min: ext, ..Default::default() }, base: 0, max: 1000, swz: [0, 1, 2, 3], fixed: 0, snap: None, yuv: None, bias: 0., auto: false, used: false } }
    pub fn faces(&self) -> usize { if self.dim == Dim::Cube { 6 } else { 1 } }
    pub fn level(&self, l: usize, face: usize) -> Option<&Rc<Level>> { self.lv.get(l * self.faces() + face).and_then(|l| l.as_ref()) }
    pub fn set(&mut self, l: usize, face: usize, v: Option<Level>) { let i = l * self.faces() + face; if self.lv.len() <= i { self.lv.resize_with(i + 1, || None); } self.lv[i] = v.map(Rc::new); self.snap = None; self.used = true; }
    /// A level that may be written: its own if a draw call that is still waiting looks at it, too. `keep`: with what is in it
    pub fn edit(&mut self, l: usize, face: usize, keep: bool) -> Option<&mut Level> { let l = self.part(l, face, keep)?; l.used = !0; Some(l) }
    /// The same for somebody who says himself where he writes (`Level::uses`)
    pub fn part(&mut self, l: usize, face: usize, keep: bool) -> Option<&mut Level> {
        self.snap = None;
        let i = l * self.faces() + face;
        let r = self.lv.get_mut(i)?.as_mut()?;
        if Rc::strong_count(r) > 1 { #[cfg(feature = "trace")] { use std::sync::atomic::Ordering::Relaxed; let k = !keep as usize; COPIED[k].fetch_add(1, Relaxed); COPIED[k + 2].fetch_add(r.px.len(), Relaxed); } *r = Rc::new(if keep { r.copy() } else { Level::new(r.f, r.w, r.h, r.d).blank() }); }
        Rc::get_mut(r)
    }
    /// How it looks to a draw call with these settings
    pub fn look(&mut self, other: Option<&Samp>) -> Rc<Snap> {
        if let (Some(s), None) = (&self.snap, other) { return s.clone(); }
        let mut smp = other.copied().unwrap_or(self.smp);
        smp.bias = self.bias;
        let f = self.faces();
        let mut s = Snap::black();
        s.dim = self.dim;
        if let Some((p, w, h, keep)) = &self.yuv { s.yuv = Some(*p); s.lv.push(Lv { p: p.p[0], w: *w, h: *h, d: 1, row: p.st[0] as i32, slice: 0 }); s.n = 1; s.other = Some(keep.clone()); smp.mip = 0; }
        else if let Some(b) = self.level(self.base, 0).cloned() {
            // levels that fit together
            let mut n = 0;
            let last = if smp.mip == 0 { self.base } else { self.max.min(self.base + 31) };
            for l in self.base..=last {
                let k = l - self.base;
                let want = ((b.w >> k).max(1), (b.h >> k).max(1), if self.dim == Dim::D3 { (b.d >> k).max(1) } else { b.d });
                let ok = (0..f).all(|i| self.level(l, i).map_or(false, |v| (v.w, v.h, v.d) == want && v.f == b.f));
                if !ok || b.w == 0 || b.h == 0 { break; }
                n += 1;
                if want == (1, 1, want.2) && (self.dim != Dim::D3 || want.2 == 1) { break; }
            }
            // without all its levels it counts as black, unless they are not asked for
            let full = { let m = b.w.max(b.h).max(if self.dim == Dim::D3 { b.d } else { 1 }); (usize::BITS - m.leading_zeros()) as usize };
            let need = if smp.mip == 0 { 1 } else { full.min(self.max.saturating_sub(self.base) + 1) };
            let need = if self.fixed > 0 { need.min(self.fixed.saturating_sub(self.base)) } else { need };
            if n >= need.max(1) {
                for l in self.base..self.base + n { for i in 0..f { let v = self.level(l, i).unwrap().clone(); s.lv.push(Lv { p: v.px.as_ptr(), w: v.w as i32, h: v.h as i32, d: v.d as i32, row: v.row as i32, slice: v.slice }); s.hold.push(v); } }
                s.n = n;
                s.f = b.f;
                s.opaque = !b.f.alpha() || b.solid.get();
            }
        }
        if s.f.class() != Class::Depth { smp.cmp = None; }
        if s.f.class() == Class::Ints { smp.min = false; smp.mag = false; }
        s.smp = smp;
        if self.swz != [0, 1, 2, 3] { s.swz = Some(self.swz); s.opaque = false; }
        #[cfg(target_arch = "x86_64")]
        { s.fast = fast::fits(&s); }
        let s = Rc::new(s);
        if other.is_none() { self.snap = Some(s.clone()); }
        s
    }
}
/// How often a level had to be written that somebody still looks at: with its contents and without, and how many bytes that were
#[cfg(feature = "trace")]
pub static COPIED: [std::sync::atomic::AtomicUsize; 4] = [const { std::sync::atomic::AtomicUsize::new(0) }; 4];
/// A place to draw that is no texture. Memory comes when something is stored for the first time.
pub struct Render { pub f: F, pub code: u32, pub w: usize, pub h: usize, pub samples: u32, pub lv: Option<Level> }
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Att { #[default] None, Render(u32), /* name, level, face or slice */ Tex(u32, u32, u32) }
#[derive(Clone)]
pub struct Fbo { pub col: [Att; 8], pub z: Att, pub st: Att, /* which place output i goes to; none: nowhere */ pub to: Vec<Option<u8>>, pub from: Option<u8>, /* so many samples the texture at place 0 is said to have while somebody draws into it */ pub samples: u32 }
impl Default for Fbo { fn default() -> Fbo { Fbo { col: [Att::None; 8], z: Att::None, st: Att::None, to: vec![Some(0)], from: Some(0), samples: 0 } } }
#[derive(Clone, Copy)]
pub struct Attrib { pub on: bool, pub n: u8, pub ty: u32, pub norm: bool, pub int: bool, pub stride: u32, pub ptr: u64, pub buf: u32, pub div: u32 }
impl Default for Attrib { fn default() -> Attrib { Attrib { on: false, n: 4, ty: 0x1406, norm: false, int: false, stride: 0, ptr: 0, buf: 0, div: 0 } } }
#[derive(Clone, Default)]
pub struct Vao { pub at: [Attrib; ATTRS], pub elem: u32 }
#[derive(Clone, Copy)]
pub struct Store { pub align: usize, pub row: usize, pub rows: usize, pub skip: [usize; 3] }
impl Default for Store { fn default() -> Store { Store { align: 4, row: 0, rows: 0, skip: [0; 3] } } }
/// What contexts can have in common
#[derive(Default)]
pub struct Shared { pub last: u32, pub buf: HashMap<u32, Buffer>, pub tex: HashMap<u32, Texture>, pub ren: HashMap<u32, Render>, pub sh: HashMap<u32, Shader>, pub pr: HashMap<u32, Program>, pub samp: HashMap<u32, Samp> }
impl Shared { pub fn name(&mut self) -> u32 { self.last += 1; self.last } }

/// Where a context draws when no framebuffer object is bound
pub struct Surface { pub w: i32, pub h: i32, pub f: F, pub z: bool, pub st: bool, pub pass: Option<Pass>, /* pixels that exist, line 0 on top */ pub px: Option<Level>, pub deep: Option<Level>, pub keep: bool, pub frames: u64, /* the same on the graphics card */ pub card: Option<host::Back> }
pub type SurfaceRc = Rc<UnsafeCell<Surface>>;
pub fn surf(s: &SurfaceRc) -> &'static mut Surface { unsafe { &mut *s.get() } }
/// What is there when a frame is finished
pub enum Shown { Frame(show::Frame), Pixels(Level), Nothing }
impl Surface {
    pub fn new(w: i32, h: i32, f: F, z: bool, st: bool) -> Surface { Surface { w: w.clamp(1, MAX as i32), h: h.clamp(1, MAX as i32), f, z, st, pass: None, px: None, deep: None, keep: false, frames: 0, card: None } }
    /// Has nothing been drawn since the last frame went away?
    pub fn fresh(&self) -> bool { self.pass.is_none() && (self.px.is_none() || self.keep) && self.card.is_none() }
    fn begin(&mut self) -> &mut Pass {
        if self.pass.is_none() {
            let mut b = Buf::new(self.f);
            b.start = if self.px.is_some() { Start::Keep } else { Start::Any };
            let old = self.deep.is_some();
            let s = |there: bool| if !there { None } else if old { Some(Start::Keep) } else { Some(Start::Any) };
            self.pass = Some(Pass::new(self.w, self.h, true, vec![b], s(self.z), s(self.st)));
        }
        self.pass.as_mut().unwrap()
    }
    /// Turn what was recorded into pixels. `more`: this frame goes on, so depth is needed, too
    pub fn real(&mut self, more: bool) {
        let p = match self.pass.take() { Some(p) => p, None => { if self.px.is_none() { let mut l = Level::new(F::Rgba8, self.w as usize, self.h as usize, 1); if !self.f.alpha() { for c in l.px.chunks_exact_mut(4) { c[3] = 255; } } self.px = Some(l); } return; } };
        let (w, h) = (self.w as usize, self.h as usize);
        let px = self.px.get_or_insert_with(|| Level::new(F::Rgba8, w, h, 1));
        let r = [0, 0, self.w, self.h];
        let col = [Some(Out { p: px.px.as_mut_ptr(), stride: px.row as isize, f: F::Rgba8, r })];
        let z = if p.deep && more { let d = self.deep.get_or_insert_with(|| Level::new(F::D24s8, w, h, 1)); Some(Out { p: d.px.as_mut_ptr(), stride: d.row as isize, f: F::D24s8, r }) } else { None };
        show::all(&p, &col, z, z);
    }
    /// The frame is finished.
    pub fn swap(&mut self) -> Shown {
        self.frames += 1;
        self.deep = None;
        if self.px.is_none() && !self.keep { return match self.pass.take() { Some(p) => Shown::Frame(show::Frame::new(p)), None => Shown::Nothing }; }
        self.real(false);
        let px = if self.keep { self.px.as_ref().map(|p| p.copy()) } else { self.px.take() };
        match px { Some(p) => Shown::Pixels(p), None => Shown::Nothing }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Range { pub buf: u32, pub off: usize, pub len: usize }
#[derive(Default)]
pub struct Xfb { pub on: bool, pub stop: bool, pub mode: u32, pub bind: [Range; 4], /* vertices written so far */ pub n: usize }
pub struct Context {
    pub ver: u8, /* the version that was asked for */ pub asked: u8, pub sh: Rc<UnsafeCell<Shared>>, pub err: u32, pub draw: Option<SurfaceRc>, pub read: Option<SurfaceRc>,
    pub unit: usize, /* 2D, cube, 3D, array, external */ pub units: [[u32; 5]; UNITS], pub usamp: [u32; UNITS],
    pub arr: u32, pub ubo: u32, pub cpr: u32, pub cpw: u32, pub packb: u32, pub unpackb: u32, pub xbuf: u32, pub ubind: [Range; 36],
    pub vaos: HashMap<u32, Vao>, pub vao: u32, pub cur: [[u32; 4]; ATTRS],
    pub prog: u32, pub fbos: HashMap<u32, Fbo>, pub fd: u32, pub fr: u32, pub rb: u32,
    pub view: [i32; 4], pub near: f32, pub far: f32, pub sci: bool, pub scis: [i32; 4],
    pub ztest: bool, pub zfunc: u8, pub zmask: bool, pub zclear: f32, pub sttest: bool, pub sten: [Side; 2], pub sclear: u8,
    pub mix: [Mix; DRAWS], pub clear: [f32; 4], pub cull: bool, pub cullf: u32, pub ccw: bool, pub poff: bool, pub poly: (f32, f32), pub line: f32, pub restart: bool, pub nodraw: bool, pub dither: bool,
    pub pack: Store, pub unpack: Store, pub queries: HashMap<u32, (u32, bool)>, pub query: [u32; 2], pub xfbs: HashMap<u32, Xfb>, pub xfb: u32,
    /// what is being drawn into the framebuffer object `fd`
    pub pass: Option<Pass>, pub dirty: bool, pub last: Option<draw::Last>, pub tmp: draw::Tmp, pub fixed: Option<Box<one::Fixed>>, pub strs: Vec<(u32, std::ffi::CString)>, pub vsh: Option<(u32, u32, Vec<W>)>, pub calls: u64, pub draws: u64, pub prims: u64, pub dns: u64, /* draw calls since somebody looked how much is written down */ pub since: u32, pub tris: u64, pub labels: Vec<String>,
    /// The graphics card draws, and most of the above is not used.
    pub gpu: Option<Box<host::Gpu>>,
}
impl Context {
    pub fn new(ver: u8, share: Option<&Context>) -> Context {
        let sh = share.map_or_else(|| Rc::new(UnsafeCell::new(Shared::default())), |c| c.sh.clone());
        let mut c = Context {
            ver, asked: ver, sh, err: 0, draw: None, read: None, unit: 0, units: [[0; 5]; UNITS], usamp: [0; UNITS], arr: 0, ubo: 0, cpr: 0, cpw: 0, packb: 0, unpackb: 0, xbuf: 0, ubind: [Range::default(); 36], vaos: HashMap::new(), vao: 0, cur: [[0, 0, 0, 0x3f80_0000]; ATTRS], prog: 0, fbos: HashMap::new(), fd: 0, fr: 0, rb: 0,
            view: [0; 4], near: 0., far: 1., sci: false, scis: [0; 4], ztest: false, zfunc: 1, zmask: true, zclear: 1., sttest: false, sten: [Side::default(); 2], sclear: 0, mix: [Mix::default(); DRAWS], clear: [0.; 4], cull: false, cullf: 0x405, ccw: true, poff: false, poly: (0., 0.), line: 1., restart: false, nodraw: false, dither: true,
            pack: Store::default(), unpack: Store::default(), queries: HashMap::new(), query: [0; 2], xfbs: HashMap::new(), xfb: 0, pass: None, dirty: true, last: None, tmp: Default::default(), fixed: if ver == 1 { Some(Box::new(one::Fixed::new())) } else { None }, strs: vec![], vsh: None, calls: 0, draws: 0, prims: 0, dns: 0, since: 0, tris: 0, labels: vec![], gpu: None,
        };
        c.vaos.insert(0, Vao::default());
        c.xfbs.insert(0, Xfb::default());
        c
    }
    pub fn s(&self) -> &'static mut Shared { unsafe { &mut *self.sh.get() } }
    pub fn fail(&mut self, e: u32) -> u64 { if self.err == 0 { self.err = e; } 0 }
    /// The context gets a place to draw; the first one sets the viewport.
    pub fn attach(&mut self, d: Option<SurfaceRc>, r: Option<SurfaceRc>) { if let Some(s) = &d { if self.view[2] == 0 && self.view[3] == 0 { let s = surf(s); self.view = [0, 0, s.w, s.h]; self.scis = self.view; } } self.draw = d; self.read = r; self.dirty = true; self.last = None; if self.gpu.is_some() { host::attach(self); } }
    pub fn v(&mut self) -> &mut Vao { self.vaos.get_mut(&self.vao).unwrap() }
    /// Name of the texture that is bound; each kind has one that nobody named
    pub fn bound(&mut self, kind: usize) -> u32 { let n = self.units[self.unit][kind]; self.known(n, kind) }
    pub fn known(&mut self, n: u32, kind: usize) -> u32 { let n = if n == 0 { u32::MAX - kind as u32 } else { n }; let d = [Dim::D2, Dim::Cube, Dim::D3, Dim::Array, Dim::Ext][kind]; self.s().tex.entry(n).or_insert_with(|| Texture::new(d)); n }

    // ---- places to draw ----
    pub fn att_size(&self, a: &Att) -> Option<(usize, usize, F)> { match a { Att::None => None, Att::Render(n) => self.s().ren.get(n).map(|r| (r.w, r.h, r.f)), Att::Tex(n, l, z) => { let t = self.s().tex.get(n)?; let cube = t.dim == Dim::Cube; let v = t.level(*l as usize, if cube { *z as usize } else { 0 })?; if !cube && *z as usize >= v.d { return None; } Some((v.w, v.h, v.f)) } } }
    /// Size of a framebuffer object, or what is wrong with it
    pub fn complete(&self, n: u32) -> Result<(i32, i32), u32> {
        if n == 0 { return match &self.draw { Some(s) => { let s = surf(s); Ok((s.w, s.h)) } None => Err(0x8219) }; }
        let f = match self.fbos.get(&n) { Some(f) => f, None => return Err(0x8219) };
        let mut size: Option<(usize, usize)> = None;
        for (i, a) in f.col.iter().chain([&f.z, &f.st]).enumerate() {
            if *a == Att::None { continue; }
            let (w, h, q) = match self.att_size(a) { Some(s) => s, None => return Err(0x8cd6) };
            if w == 0 || h == 0 || q.blocks() || (i < 8) == (q.class() == Class::Depth) { return Err(0x8cd6); }
            size = Some(match size { Some((x, y)) => { if (x, y) != (w, h) && self.ver < 3 { return Err(0x8cd9); } (x.min(w), y.min(h)) } None => (w, h) });
        }
        match size { Some((w, h)) => Ok((w as i32, h as i32)), None => Err(0x8cd7) }
    }
    /// The recording that belongs to where the next draw call goes
    pub fn target(&mut self) -> Option<&'static mut Pass> {
        if self.fd == 0 { let s = self.draw.as_ref()?; return Some(surf(s).begin()); }
        if self.pass.is_none() {
            let (w, h) = match self.complete(self.fd) { Ok(s) => s, Err(_) => { self.fail(INVALID_FRAMEBUFFER); return None; } };
            let f = self.fbos[&self.fd].clone();
            let mut bufs = vec![];
            let n = f.col.iter().rposition(|a| *a != Att::None).map_or(0, |k| k + 1);
            for a in &f.col[..n] { let q = self.att_size(a).map_or(F::Rgba8, |s| s.2); let mut b = Buf::new(q); b.start = if self.written(a) { Start::Keep } else { Start::Any }; bufs.push(b); }
            let z = if f.z != Att::None { Some(if self.written(&f.z) { Start::Keep } else { Start::Any }) } else { None };
            let st = if f.st != Att::None { Some(if self.written(&f.st) { Start::Keep } else { Start::Any }) } else { None };
            self.pass = Some(Pass::new(w, h, false, bufs, z, st));
        }
        // whoever draws into it again wants to have it
        self.pass.as_mut().map(|p| { p.lost = 0; unsafe { &mut *(p as *mut Pass) } })
    }
    fn written(&self, a: &Att) -> bool { match a { Att::Render(n) => self.s().ren.get(n).map_or(false, |r| r.lv.is_some()), Att::Tex(..) => true, Att::None => false } }
    /// Where the pixels of an attachment are; None as well if another context has made it smaller since the pass began
    fn out(&mut self, a: &Att, w: i32, h: i32, keep: bool) -> Option<Out> {
        let r = [0, 0, w, h];
        match a {
            Att::None => None,
            Att::Render(n) => { let q = self.s().ren.get_mut(n)?; let (f, w, h) = (q.f, q.w, q.h); if (w as i32) < r[2] || (h as i32) < r[3] { return None; } let l = q.lv.get_or_insert_with(|| Level::new(f, w, h, 1)); Some(Out { p: l.px.as_mut_ptr(), stride: l.row as isize, f, r }) }
            Att::Tex(n, lv, z) => { let t = self.s().tex.get_mut(n)?; let cube = t.dim == Dim::Cube; let l = t.edit(*lv as usize, if cube { *z as usize } else { 0 }, keep || !cube && *z > 0)?; if (l.w as i32) < w || (l.h as i32) < h || !cube && *z as usize >= l.d { return None; } l.solid.set(false); let off = if cube { 0 } else { *z as usize * l.slice }; Some(Out { p: unsafe { l.px.as_mut_ptr().add(off) }, stride: l.row as isize, f: l.f, r }) }
        }
    }
    /// Carry out what was recorded for the framebuffer object that is bound.
    pub fn flush(&mut self) {
        let p = match self.pass.take() { Some(p) => p, None => return };
        self.last = None;
        self.dirty = true;
        // nothing happened: what is there stays
        let touched = !p.empty() || p.bufs.iter().any(|b| matches!(b.start, Start::Value(_))) || matches!(p.z, Some(Start::Value(_))) || matches!(p.st, Some(Start::Value(_)));
        let f = match self.fbos.get(&self.fd) { Some(f) if touched => f.clone(), _ => return };
        let col: Vec<Option<Out>> = p.bufs.iter().enumerate().map(|(i, b)| { let a = f.col[i]; if p.lost >> i & 1 != 0 && b.start != Start::Keep { return None; } self.out(&a, p.w, p.h, b.start == Start::Keep || self.wide_att(&a, p.w, p.h)) }).collect();
        // (what starts with its old contents needs them although it is lost afterwards)
        let (z, st) = if p.deep { [(DEPTH, f.z, p.z), (STENCIL, f.st, p.st)].map(|(b, a, s)| if p.lost & b != 0 && s != Some(Start::Keep) { None } else { self.out(&a, p.w, p.h, true) }).into() } else { (None, None) };
        show::all(&p, &col, z, st);
        if p.lost != 0 { self.forget(&f, p.lost); }
        // smaller levels of a texture that asked for it
        if self.fixed.is_some() { for a in f.col { if let Att::Tex(n, 0, _) = a { if self.s().tex.get(&n).map_or(false, |t| t.auto) { api::mipmaps(self, n); } } } }
    }
    /// What is in these attachments nobody needs any more (`which`: see `Pass::lost`): renderbuffers give their memory back until somebody draws into them again.
    pub fn forget(&mut self, f: &Fbo, which: u32) {
        let s = self.s();
        for (i, a) in f.col.iter().enumerate() { if let (true, Att::Render(n)) = (which >> i & 1 != 0, a) { if let Some(r) = s.ren.get_mut(n) { r.lv = None; } } }
        for (b, a) in [(DEPTH, f.z), (STENCIL, f.st)] { if let (true, Att::Render(n)) = (which & b != 0, a) { if let Some(r) = s.ren.get_mut(&n) {
            // depth and stencil in one: only if neither is needed
            if !matches!(r.f, F::D24s8 | F::D32s8) || which & (DEPTH | STENCIL) == DEPTH | STENCIL { r.lv = None; }
        } } }
    }
    /// glInvalidateFramebuffer for a framebuffer object
    pub fn invalidate(&mut self, n: u32, which: u32) {
        let Some(f) = self.fbos.get(&n).cloned() else { return };
        // what is written down may still need the old contents; and textures stay as they are
        if let (true, Some(p)) = (n == self.fd, self.pass.as_mut()) { let ren = |a: &Att| matches!(a, Att::Render(_)); p.lost |= which & (f.col.iter().enumerate().map(|(i, a)| (ren(a) as u32) << i).sum::<u32>() | if ren(&f.z) { DEPTH } else { 0 } | if ren(&f.st) { STENCIL } else { 0 }); return; }
        self.forget(&f, which);
    }
    fn wide_att(&self, a: &Att, w: i32, h: i32) -> bool { self.att_size(a).map_or(false, |s| (s.0 as i32, s.1 as i32) != (w, h)) }
    /// Everything that was recorded for textures is in them afterwards.
    pub fn settle(&mut self) { self.flush(); }
    /// Is this texture being drawn into at the moment?
    pub fn being(&self, n: u32) -> bool { self.pass.is_some() && self.fd != 0 && self.fbos.get(&self.fd).map_or(false, |f| f.col.iter().chain([&f.z, &f.st]).any(|a| matches!(a, Att::Tex(m, ..) if *m == n))) }
}
impl Drop for Context { fn drop(&mut self) { self.pass = None; } }
