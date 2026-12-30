//! Display lists and the renderer that replays them.
use super::font::*;
use super::geom::*;
use super::paint::*;
use super::raster::*;
use std::cell::RefCell;
use std::rc::Rc;

pub enum Op {
    Save, Restore, Layer(Option<Rect>, u8, Option<Rc<Paint>>),
    Concat(Box<Matrix>), SetMatrix(Box<Matrix>), Translate(f32, f32), Scale(f32, f32),
    ClipRect(Rect, u8), ClipPath(Rc<Path>, u8),
    Color(u32, u8), Paint(Rc<Paint>), Rect(Rect, Rc<Paint>), RRect(Rect, f32, f32, Rc<Paint>), Oval(Rect, Rc<Paint>), Path(Rc<Path>, Rc<Paint>),
    Line([f32; 4], Rc<Paint>), Lines(Rc<[f32]>, Rc<Paint>), Points(Rc<[f32]>, Rc<Paint>),
    Image(Rc<Bmp>, Rect, Rect, Option<Rc<Paint>>), ImageM(Rc<Bmp>, Box<Matrix>, Option<Rc<Paint>>),
    Text(Rc<Run>, f32, f32, Rc<Paint>), Node(Rc<RefCell<Node>>), Barrier(bool), Tex(Rc<RefCell<Tex>>), Custom(Rc<dyn Draw>),
}
/// Does something in here depend on what lies below it? In a layer that may only be what the layer itself holds.
pub fn mixes(ops: &[Op]) -> bool {
    ops.iter().any(|o| SRC_OVER != match o {
        Op::Paint(p) | Op::Rect(_, p) | Op::RRect(.., p) | Op::Oval(_, p) | Op::Path(_, p) | Op::Line(_, p) | Op::Lines(_, p) | Op::Points(_, p) | Op::Text(.., p) => p.mode,
        Op::Layer(.., Some(p)) | Op::Image(.., Some(p)) | Op::ImageM(.., Some(p)) => p.mode,
        Op::Color(_, m) => *m,
        Op::Tex(t) => t.borrow().mode,
        Op::Node(n) => { let n = n.borrow(); if n.layer == 0 && mixes(&n.ops) { u8::MAX } else { n.lpaint.as_ref().map_or(SRC_OVER, |p| p.mode) } }
        _ => SRC_OVER,
    })
}
/// Content that can change without being recorded again.
pub trait Draw {
    /// Changes whenever it looks different
    fn ver(&self) -> u32;
    /// The same for two that look the same when they are of the same version: one that was only recorded again is not new
    fn key(&self) -> u64 { self as *const Self as *const u8 as u64 }
    /// It paints nothing outside of this; None: nobody knows
    fn reach(&self) -> Option<Rect> { None }
    fn draw(&self, r: &mut Ren);
}
/// Content produced elsewhere (video frames) shown by a TextureView.
#[derive(Default)]
pub struct Tex { pub bmp: Option<Rc<Bmp>>, pub m: Matrix, pub alpha: u8, pub mode: u8, pub ver: u32, pub src: Option<Rc<RefCell<crate::fw::view::Surf>>>, pub w: i32, pub h: i32 }

pub struct Node {
    pub ops: Rc<Vec<Op>>, pub id: u64, pub name: String, pub l: i32, pub t: i32, pub r: i32, pub b: i32, pub tx: f32, pub ty: f32, pub tz: f32, pub elev: f32, pub rot: f32, pub rx: f32, pub ry: f32, pub sx: f32, pub sy: f32, pub pv: Option<(f32, f32)>,
    pub alpha: f32, pub clip: bool, pub clipr: Option<IRect>, pub overlap: bool, pub anim: Option<Matrix>, pub stat: Option<Matrix>, pub layer: u8, pub lpaint: Option<Rc<Paint>>, pub outline: Outline, pub clip_outline: bool, pub reveal: Option<(f32, f32, f32)>, pub cam: f32, pub dark: bool, pub shc: (u32, u32), pub valid: bool, pub ver: u32, /* where it is on the screen and what it looked like, and in which round that was found out */ pub seen: std::cell::Cell<(IRect, u64, u64)>, pub round: std::cell::Cell<u32>, /* the same for whoever looks for changes; and the list that it had then, if there is another one by now */ pub last: RefCell<Option<Box<super::damage::Last>>>, pub old: RefCell<Option<Rc<Vec<Op>>>>,
}
#[derive(Clone, Default)]
pub enum Outline { #[default] None, Empty, Round(IRect, f32, f32), Path(Rc<Path>, f32) }
impl Node {
    pub fn new(name: &str) -> Node {
        thread_local! { static N: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }
        let id = N.with(|n| { n.set(n.get() + 1); n.get() });
        Node { ops: Rc::new(vec![]), id, name: name.into(), l: 0, t: 0, r: 0, b: 0, tx: 0., ty: 0., tz: 0., elev: 0., rot: 0., rx: 0., ry: 0., sx: 1., sy: 1., pv: None, alpha: 1., clip: true, clipr: None, overlap: true, anim: None, stat: None, layer: 0, lpaint: None, outline: Outline::None, clip_outline: false, reveal: None, cam: -8., dark: true, shc: (0xff00_0000, 0xff00_0000), valid: false, ver: 0, seen: Default::default(), round: Default::default(), last: Default::default(), old: Default::default() }
    }
    pub fn w(&self) -> f32 { (self.r - self.l) as f32 }
    pub fn h(&self) -> f32 { (self.b - self.t) as f32 }
    pub fn z(&self) -> f32 { self.elev + self.tz }
    pub fn matrix(&self) -> Matrix {
        let (px, py) = self.pv.unwrap_or((self.w() / 2., self.h() / 2.));
        let mut m = Matrix::translate(self.tx, self.ty);
        if self.rot != 0. || self.sx != 1. || self.sy != 1. || self.rx != 0. || self.ry != 0. {
            let mut q = Matrix::rotate(self.rot);
            if self.rx != 0. || self.ry != 0. {
                // perspective of a camera `cam` inches away at 72 dpi
                let d = self.cam.abs() * 72.;
                let (sx, cx) = (-self.rx.to_radians()).sin_cos();
                let (sy, cy) = (-self.ry.to_radians()).sin_cos();
                q = q.mul(&Matrix([cy, sx * sy, 0., 0., cx, 0., -sy / d, sx * cy / d, 1.]));
            }
            m = m.mul(&q.mul(&Matrix::scale(self.sx, self.sy)).about(px, py));
        }
        m
    }
}

/// Where pixels go. RGBA8888 or RGB565, no copy.
pub struct Target { pub p: *mut u8, pub w: i32, pub h: i32, pub stride: usize, pub fmt: Fmt }

/// Where something stands. The whole pixels are apart from the rest: so what is drawn looks the same bit by bit wherever it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place { pub m: Matrix, pub o: (i32, i32) }
impl Place {
    pub const ZERO: Place = Place { m: Matrix::ID, o: (0, 0) };
    pub fn concat(&mut self, m: &Matrix) {
        let mut m = *m;
        if self.m.is_translate() && m.0[6] == 0. && m.0[7] == 0. {
            self.whole(&mut m);
            self.m = self.m.mul(&m);
            // two halves are a whole one
            let mut t = self.m;
            self.whole(&mut t);
            self.m = t;
        } else { self.m = self.m.mul(&m); }
    }
    fn whole(&mut self, m: &mut Matrix) {
        let (x, y) = (m.0[2].floor(), m.0[5].floor());
        if x.abs() < 1e7 && y.abs() < 1e7 { self.o.0 += x as i32; self.o.1 += y as i32; m.0[2] -= x; m.0[5] -= y; }
    }
    /// The pixels of a clip, on the screen. An edge can be as far away as there are numbers (Float.MAX_VALUE: no edge), and stays on its side when `o` is added
    pub fn snap(&self, r: &Rect) -> IRect { let f = |v: f32| v.clamp(-1e30, 1e30); let d = self.m.map_rect(&Rect::new(f(r.l), f(r.t), f(r.r), f(r.b))); let i = |v: f32| (v + 0.5).clamp(-1e8, 1e8).floor() as i32; IRect::new(i(d.l), i(d.t), i(d.r), i(d.b)).by(self.o.0, self.o.1) }
}
#[derive(Clone)]
/// `clip`, `masks` and layers are where they are on the screen.
struct St { p: Place, clip: IRect, masks: Masks, layer: bool }
/// Masks of a clip: somebody's own, or those that a tape holds. Painters of a tape never touch a counter.
enum Masks { Own(Vec<Rc<Cut>>), Lent(*const [Rc<Cut>]) }
impl Masks { #[inline] fn list(&self) -> &[Rc<Cut>] { match self { Masks::Own(v) => v, Masks::Lent(p) => unsafe { &**p } } } fn is_empty(&self) -> bool { self.list().is_empty() } }
impl Clone for Masks { fn clone(&self) -> Masks { Masks::Own(self.list().to_vec()) } }
/// Colours of something: one, or a shader with what the paint adds to it
enum Ink { Solid(u32), Shade(Rc<Shader>, Matrix, Rc<Paint>, u32) }
enum What {
    Flat(u32, u8),
    Fill(Vec<(Vec<(f32, f32)>, bool)>, bool, bool, Ink, u8),
    Stamp(Rc<Mask>, i32, i32, Ink, Rc<Paint>),
    Cover(Rc<Bmp>, i32, i32, u32, u8),
    Shade(Ink, bool),
    Cast(Box<Cast>),
    /// Up to the command with this number everything goes into a layer
    Push(u8, Option<Rc<Paint>>, usize), Pop,
}
/// `r`: where it can be seen, on the screen. `o`: from there its own numbers count. `masks`: which list of the tape
struct Cmd { r: IRect, o: (i32, i32), masks: u32, what: What }
#[derive(Default)]
pub struct Tape { cmds: Vec<Cmd>, masks: Vec<Vec<Rc<Cut>>>, open: Vec<usize> }
/// All that is counted stays where it is while others read, and none of them counts.
unsafe impl Sync for Tape {}
struct Cast { color: u32, b: IRect, all: IRect, c: i32, two: [([Rc<Shade>; 4], IRect, u32); 2], edge: Option<Rc<Shade>>, cut: Option<Cut> }
/// What is left of a clip that is no rectangle. `full`: for each line the part where nothing is missing
#[derive(Clone)]
struct Cut { m: Mask, full: Vec<(i32, i32)> }
impl Cut {
    fn new(m: Mask) -> Cut { let w = m.r.w() as usize; let full = m.d.chunks_exact(w.max(1)).map(|c| { let (a, b) = inside(c); (m.r.l + a as i32, m.r.l + b as i32) }).collect(); Cut { m, full } }
    fn open(&self, y: i32, a: i32, b: i32) -> bool { y >= self.m.r.t && y < self.m.r.b && { let f = self.full[(y - self.m.r.t) as usize]; f.0 <= a && f.1 >= b } }
}
/// `span`: for each line the part of it that holds something, from the left edge of the layer on. The rest of its memory means nothing.
enum Hold { Own(Option<Rc<Paint>>), Lent(*const Paint) }
impl Hold { fn get(&self) -> Option<&Paint> { match self { Hold::Own(p) => p.as_deref(), Hold::Lent(p) => unsafe { p.as_ref() } } } }
struct Lay { px: Vec<u32>, r: IRect, alpha: u8, paint: Hold, span: Vec<(i32, i32)> }
impl Lay {
    /// Pixels a..b of line y are about to be changed: what was not there yet is empty from now on.
    #[inline]
    fn open(&mut self, y: i32, a: i32, b: i32) {
        let (w, k) = (self.r.w() as usize, (y - self.r.t) as usize);
        let (a, b, s) = (a - self.r.l, b - self.r.l, &mut self.span[k]);
        let row = &mut self.px[k * w..][..w];
        if s.0 >= s.1 { row[a as usize..b as usize].fill(0); *s = (a, b); return; }
        if a < s.0 { row[a as usize..s.0 as usize].fill(0); s.0 = a; }
        if b > s.1 { row[s.1 as usize..b as usize].fill(0); s.1 = b; }
    }
}
/// Pictures below a window that show through its holes, and where they are on the screen
pub enum Under { Own(Vec<(IRect, Shader)>), Lent(*const [(IRect, Shader)]) }
impl Under { fn list(&self) -> &[(IRect, Shader)] { match self { Under::Own(v) => v, Under::Lent(p) => unsafe { &**p } } } }
/// Where nothing is, these leave nothing, whatever they draw.
fn needs(mode: u8) -> bool { matches!(mode, CLEAR | 2 | 5 | DST_IN | 8 | 9) }
pub struct Ren { pub under: Option<Under>, t: Target, st: Vec<St>, lays: Vec<Lay>, cov: Vec<u8>, src: Vec<u32>, pub ops: u32, pub nodes: u32, alpha: u32, /* a part of the screen: what one filled it with and nothing has covered yet, if it is not written there so far */ band: IRect, wait: Option<u32>, screen: bool, /* nothing is painted, it is only written down */ tape: Option<Tape> }

impl Ren {
    pub fn new(t: Target, clip: IRect) -> Ren {
        let c = clip.sect(&IRect::new(0, 0, t.w, t.h));
        Ren { under: None, t, st: vec![St { p: Place::ZERO, clip: c, masks: Masks::Own(vec![]), layer: false }], lays: vec![], cov: vec![], src: vec![], ops: 0, nodes: 0, alpha: 255, band: c, wait: None, screen: false, tape: None }
    }
    /// This is `band` of the screen. Its memory holds anything; `wait` is what should be there. The nodes know where they are (gfx/damage.rs).
    pub fn part(mut self, band: IRect, wait: Option<u32>) -> Ren { self.band = band; self.wait = wait; self.screen = true; self }
    /// What the next one to draw here has to begin with
    pub fn left(&mut self) -> Option<u32> { self.wait.take() }
    /// Fill the part now, if nobody has hidden it.
    #[inline]
    pub fn settle(&mut self) { if let Some(c) = self.wait.take() { self.wash(c); } }
    fn wash(&mut self, c: u32) {
        let (b, n) = (self.band, self.band.w().max(0) as usize);
        for y in b.t..b.b {
            let p = self.t.p.wrapping_add(y as usize * self.t.stride + b.l as usize * self.t.fmt.bpp());
            unsafe { match self.t.fmt {
                Fmt::Rgba => if c == 0 { std::ptr::write_bytes(p, 0, n * 4) } else { dye(p as *mut u32, n, c) },
                Fmt::Rgb565 => { let v = to565(c) as u16; for i in 0..n { (p as *mut u16).add(i).write_unaligned(v) } }
                _ => {}
            } }
        }
    }
    /// The place of a pixel whose line has 32 bits for each, in a layer or in the target
    #[inline]
    fn place(&mut self, x: i32, y: i32, n: i32) -> Option<*mut u32> {
        if let Some(l) = self.lays.last_mut() { l.open(y, x, x + n); return Some(unsafe { l.px.as_mut_ptr().add((y - l.r.t) as usize * l.r.w() as usize + (x - l.r.l) as usize) }); }
        self.settle();
        if self.t.fmt != Fmt::Rgba { return None; }
        Some((self.t.p.wrapping_add(y as usize * self.t.stride) as *mut u32).wrapping_add(x as usize))
    }
    /// A hole of the window (`i`) with nothing behind it but a frame of OpenGL that nothing shines through: its tiles are drawn right where they are seen, and no
    /// lines of it are kept. Only if these are whole rows of tiles; what is cut would have to be drawn once more for the lines below. False: not possible.
    fn through(&mut self, i: &IRect) -> bool {
        const T: i32 = crate::gl::raster::T as i32;
        let (Some(u), true) = (&self.under, self.lays.is_empty()) else { return false };
        let [(r, Shader { kind: Kind::Image(b, ..), .. })] = u.list() else { return false };
        let Some(f) = b.gl.clone().filter(|f| b.opaque.get() && f.distant(true).is_none()) else { return false };
        let (r, st) = (*r, self.st.last().unwrap());
        let whole = |y: i32| (y - r.t) % T == 0 || y == r.b;
        if (b.w, b.h) != (r.w(), r.h()) || i.sect(&r) != *i || i.sect(&st.clip) != *i || !whole(i.t) || !whole(i.b) || !matches!(self.t.fmt, Fmt::Rgba | Fmt::Rgb565) { return false; }
        if !st.masks.list().iter().all(|m| (i.t..i.b).all(|y| m.open(y, i.l, i.r))) { return false; }
        // (what the part should have been filled with is not seen if this is all of it)
        if self.screen && *i == self.band { self.wait = None; } else { self.settle(); }
        let (p, stride, bpp) = (self.t.p, self.t.stride as isize, self.t.fmt.bpp() as isize);
        f.paint([i.l - r.l, i.t - r.t, i.r - r.l, i.b - r.t], p.wrapping_offset(r.t as isize * stride + r.l as isize * bpp), stride, if self.t.fmt == Fmt::Rgba { crate::gl::tex::F::Rgba8 } else { crate::gl::tex::F::Rgb565 });
        true
    }
    /// A rectangle of one colour that lies inside of the clip
    fn flat(&mut self, i: &IRect, c: u32, mode: u8) {
        if i.empty() || c == 0 && mode == SRC_OVER { return; }
        let i = &i.by(self.at().0, self.at().1);
        if self.tape.is_some() { return self.note(*i, What::Flat(c, mode)); }
        let n = i.w() as usize;
        let solid = c >> 24 == 255;
        let direct = mode == SRC_OVER || mode == SRC && solid;
        if direct && solid && self.screen && *i == self.band && self.lays.is_empty() && self.st.last().unwrap().masks.is_empty() { self.wait = Some(c); return; }
        if c == 0 && matches!(mode, CLEAR | SRC) && self.through(i) { return; }
        let mut full = vec![];
        for y in i.t..i.b {
            if direct && self.st.last().unwrap().masks.list().iter().all(|m| m.open(y, i.l, i.r)) {
                if let Some(p) = self.place(i.l, y, i.w()) { unsafe { if solid { dye(p, n, c) } else { wide(p, n, c) } } continue; }
                if solid && self.t.fmt == Fmt::Rgb565 { let (p, v) = ((self.t.p.wrapping_add(y as usize * self.t.stride) as *mut u16).wrapping_add(i.l as usize), to565(c) as u16); for k in 0..n { unsafe { p.add(k).write_unaligned(v); } } continue; }
            }
            if full.is_empty() { full = vec![255u8; n]; }
            self.blit(y, i.l, &full, Src::Solid(c), mode);
        }
    }
    fn s(&mut self) -> &mut St { self.st.last_mut().unwrap() }
    pub fn matrix(&self) -> Matrix { self.st.last().unwrap().p.m }
    /// The clip in the same numbers as what `matrix` gives
    pub fn clip(&self) -> IRect { let s = self.st.last().unwrap(); s.clip.by(-s.p.o.0, -s.p.o.1) }
    fn at(&self) -> (i32, i32) { self.st.last().unwrap().p.o }
    pub fn concat(&mut self, m: &Matrix) { self.s().p.concat(m) }
    pub fn depth(&self) -> usize { self.st.len() }
    pub fn set_target(&mut self, t: Target) { let c = IRect::new(0, 0, t.w, t.h); self.t = t; self.wait = None; self.screen = false; self.st = vec![St { p: Place::ZERO, clip: c, masks: Masks::Own(vec![]), layer: false }]; self.lays.clear(); }
    pub fn save(&mut self) { let mut s = self.st.last().unwrap().clone(); s.layer = false; self.st.push(s); }
    pub fn save_layer(&mut self, b: Option<Rect>, alpha: u8, paint: Option<Rc<Paint>>) {
        self.save();
        let m = self.matrix();
        let mut r = self.clip();
        if let Some(b) = b { r = r.sect(&IRect::of(&m.map_rect(&b))); }
        if r.empty() { r = IRect::new(r.l, r.t, r.l, r.t); }
        self.s().layer = true;
        let r = r.by(self.at().0, self.at().1);
        self.s().clip = r;
        if self.tape.is_some() {
            self.note(r, What::Push(alpha, paint, 0));
            let t = self.tape.as_mut().unwrap();
            t.open.push(t.cmds.len() - 1);
            self.lays.push(Lay { px: vec![], r, alpha, paint: Hold::Own(None), span: vec![] });
            return;
        }
        self.lay(r, alpha, Hold::Own(paint));
    }
    fn lay(&mut self, r: IRect, alpha: u8, paint: Hold) { self.lays.push(Lay { px: take((r.w().max(0) * r.h().max(0)) as usize), r, alpha, paint, span: vec![(0, 0); r.h().max(0) as usize] }); }
    /// Write down what is to be painted, instead of painting it.
    pub fn taped(mut self) -> Ren { self.tape = Some(Tape::default()); self }
    pub fn tape(self) -> Tape { self.tape.unwrap() }
    fn note(&mut self, r: IRect, what: What) {
        let s = self.st.last().unwrap();
        let t = self.tape.as_mut().unwrap();
        let own = s.masks.list();
        let masks = if own.is_empty() { 0 } else {
            if !t.masks.last().is_some_and(|l| l.len() == own.len() && l.iter().zip(own).all(|(a, b)| Rc::ptr_eq(a, b))) { t.masks.push(own.to_vec()); }
            t.masks.len() as u32
        };
        let r = r.sect(&s.clip);
        if r.empty() && !matches!(what, What::Push(..) | What::Pop) { return; }
        t.cmds.push(Cmd { r, o: s.p.o, masks, what });
    }
    /// Paint what a tape says, as far as it lies in the band.
    pub fn follow(&mut self, t: &Tape) {
        // what the last one hides that covers everything needs no work
        let (mut from, mut k) = (0, 0);
        while k < t.cmds.len() {
            let c = &t.cmds[k];
            match &c.what { What::Push(_, _, end) => { k = *end + 1; continue } What::Flat(v, m) if v >> 24 == 255 && (*m == SRC_OVER || *m == SRC) && c.masks == 0 && c.r.sect(&self.band) == self.band => from = k, _ => {} }
            k += 1;
        }
        let mut k = from;
        while k < t.cmds.len() {
            let c = &t.cmds[k];
            k += 1;
            let r = c.r.sect(&self.band);
            if r.empty() { if let What::Push(_, _, end) = c.what { k = end + 1; } continue; }
            let s = self.st.last_mut().unwrap();
            s.p.o = c.o;
            s.clip = r;
            s.masks = Masks::Lent(if c.masks == 0 { &[] } else { &t.masks[c.masks as usize - 1][..] });
            match &c.what {
                What::Flat(v, m) => { s.p.o = (0, 0); self.flat(&r, *v, *m); }
                What::Fill(l, eo, hard, ink, mode) => {
                    let clip = self.clip();
                    let me = self as *mut Ren;
                    let f = if *hard { fill_hard } else { fill };
                    match ink { Ink::Solid(c) => f(l, *eo, &clip, &mut |y, x, cov| unsafe { (*me).put(y, x, cov, Src::Solid(*c), *mode) }), Ink::Shade(sh, inv, p, a) => { let _look = sh.need(inv, &clip, p.flags & F_FILTER != 0); f(l, *eo, &clip, &mut |y, x, cov| unsafe { (*me).shade(y, x, cov, sh, inv, p, *a) }) } }
                }
                What::Stamp(m, dx, dy, ink, p) => { let r = self.clip(); self.stamp(m, *dx, *dy, &r, m.r.w() as usize, ink, p); }
                What::Cover(b, dx, dy, c, mode) => { let r = self.clip(); self.cover(b, *dx, *dy, &r, *c, *mode); }
                What::Shade(ink, solid) => { let r = self.clip(); if let Ink::Shade(sh, inv, p, a) = ink { self.sheet(&r, sh, inv, p, *a, *solid); } }
                What::Cast(q) => self.cast_(q),
                What::Push(a, p, _) => self.lay(r, *a, Hold::Lent(p.as_ref().map_or(std::ptr::null(), |p| Rc::as_ptr(p)))),
                // masks and clip are those from before the layer
                What::Pop => { let l = self.lays.pop().unwrap(); self.merge(l) }
            }
        }
    }
    pub fn restore(&mut self) -> bool {
        if self.st.len() <= 1 { return false; }
        let s = self.st.pop().unwrap();
        if s.layer && self.tape.is_some() {
            self.lays.pop();
            let t = self.tape.as_mut().unwrap();
            let (n, k) = (t.open.pop().unwrap(), t.cmds.len());
            if let What::Push(_, _, end) = &mut t.cmds[n].what { *end = k; }
            let (r, masks) = (t.cmds[n].r, t.cmds[n].masks);
            t.cmds.push(Cmd { r, o: (0, 0), masks, what: What::Pop });
            return true;
        }
        if s.layer { let l = self.lays.pop().unwrap(); self.merge(l); }
        true
    }
    fn merge(&mut self, mut l: Lay) {
        let hold = std::mem::replace(&mut l.paint, Hold::Own(None));
        let p = hold.get();
        let a = p.map_or(l.alpha as u32, |p| p.color >> 24);
        let mode = p.map_or(SRC_OVER, |p| p.mode);
        let filt = p.and_then(|p| p.filter.as_deref());
        let w = l.r.w() as usize;
        // most layers only go on top, thinner than they are: that is coverage. Others also change what lies below their empty parts
        let light = mode == SRC_OVER && filt.is_none();
        let thin = light && self.st.last().unwrap().masks.is_empty();
        let full = vec![if thin { a as u8 } else { 255 }; w];
        for y in l.r.t..l.r.b {
            if !light && w > 0 { l.open(y, l.r.l, l.r.r); }
            let o = (y - l.r.t) as usize * w;
            let (from, to) = l.span[(y - l.r.t) as usize];
            if from >= to { continue; }
            let row = &mut l.px[o + from as usize..o + to as usize];
            if a != 255 && !thin { for v in row.iter_mut() { *v = scale(*v, a); } }
            if let Some(f) = filt { f.line(row); }
            self.blit(y, l.r.l + from, &full[..(to - from) as usize], Src::Row(row), mode);
        }
        give(l.px);
    }
    /// The same as `blit`, in the numbers that `matrix` gives
    #[inline]
    fn put(&mut self, y: i32, x: i32, cov: &[u8], src: Src, mode: u8) { let o = self.at(); self.blit(y + o.1, x + o.0, cov, src, mode) }
    fn blit(&mut self, y: i32, x: i32, cov: &[u8], src: Src, mode: u8) {
        if self.lays.is_empty() && (mode == CLEAR || (mode == SRC && matches!(src, Src::Solid(0)))) {
            if let Some(u) = &self.under {
                // (nothing below changes this list)
                let u = unsafe { &*(u.list() as *const [(IRect, Shader)]) };
                let to = |r: &IRect, b: &Bmp| Matrix::scale(b.w as f32 / r.w() as f32, b.h as f32 / r.h() as f32).mul(&Matrix::translate(-r.l as f32, -r.t as f32));
                let n = cov.len();
                // one video fills all of the hole: straight to its place
                let st = self.st.last().unwrap();
                let (a, e) = (x.max(st.clip.l), (x + n as i32).min(st.clip.r));
                if let [(r, sh @ Shader { kind: Kind::Image(b, ..), .. })] = u { if b.fmt == Fmt::Yuv && b.w > 0 && b.h > 0 && a < e && r.l <= a && r.r >= e && y >= r.t.max(st.clip.t) && y < r.b.min(st.clip.b) && st.masks.list().iter().all(|m| m.open(y, a, e)) && cov[(a - x) as usize..(e - x) as usize].iter().fold(255, |a, v| a & v) == 255 {
                    if let Some(p) = self.place(a, y, e - a).filter(|p| *p as usize & 3 == 0) { return sh.row(&to(r, b), a, y, true, unsafe { std::slice::from_raw_parts_mut(p, (e - a) as usize) }); }
                } }
                // the line, and behind it room for a part of it
                let mut row = std::mem::take(&mut self.src);
                if row.len() < 2 * n { row.resize(2 * n, 0); }
                let (line, more) = row.split_at_mut(n);
                line.fill(0xff00_0000);
                for (r, sh) in u {
                    let Kind::Image(b, ..) = &sh.kind else { continue };
                    let (l, e) = (x.max(r.l), (x + n as i32).min(r.r));
                    if y < r.t || y >= r.b || l >= e || b.w == 0 || b.h == 0 { continue; }
                    let line = &mut line[(l - x) as usize..(e - x) as usize];
                    // nothing shines through a video
                    if b.fmt == Fmt::Yuv { sh.row(&to(r, b), l, y, true, line); continue; }
                    let part = &mut more[..line.len()];
                    sh.row(&to(r, b), l, y, true, part);
                    for (p, q) in line.iter_mut().zip(part) { *p = over(*p, *q); }
                }
                self.blit(y, x, cov, Src::Row(line), SRC_OVER);
                self.src = row;
                return;
            }
        }
        let st = self.st.last().unwrap();
        if y < st.clip.t || y >= st.clip.b { return; }
        let (mut a, mut b) = (x.max(st.clip.l), (x + cov.len() as i32).min(st.clip.r));
        if needs(mode) { if let Some(l) = self.lays.last() { let s = l.span[(y - l.r.t) as usize]; a = a.max(l.r.l + s.0); b = b.min(l.r.l + s.1); } }
        if a >= b { return; }
        let off = (a - x) as usize;
        let n = (b - a) as usize;
        let mut tmp = vec![];
        let mut cov = &cov[off..off + n];
        if st.masks.list().iter().any(|m| !m.open(y, a, b)) {
            tmp = std::mem::take(&mut self.cov);
            tmp.clear();
            tmp.extend_from_slice(cov);
            for m in st.masks.list() {
                if m.open(y, a, b) { continue; }
                let m = &m.m;
                let (l, e) = ((m.r.l - a).clamp(0, n as i32) as usize, (m.r.r - a).clamp(0, n as i32) as usize);
                if y < m.r.t || y >= m.r.b || l >= e { self.cov = tmp; return; }
                let row = &m.d[(y - m.r.t) as usize * m.r.w() as usize + (a + l as i32 - m.r.l) as usize..][..e - l];
                tmp[..l].fill(0);
                tmp[e..].fill(0);
                for (c, k) in tmp[l..e].iter_mut().zip(row) { let t = *c as u16 * *k as u16 + 128; *c = ((t + (t >> 8)) >> 8) as u8; }
            }
            cov = &tmp;
        }
        // most of what is drawn just goes on top
        if mode == SRC_OVER {
            if let Some(p) = self.place(a, y, b - a) {
                unsafe { match src { Src::Solid(c) => tint(p, cov, c), Src::Row(px) => pour(p, &px[off..off + n], cov) } }
                if tmp.capacity() > 0 { self.cov = tmp; }
                return;
            }
        }
        self.settle();
        #[cfg(target_arch = "x86_64")]
        if quick::can(mode) {
            if let Some(p) = self.place(a, y, b - a) {
                unsafe { match src { Src::Solid(c) => quick::mix(p, &[c], 0, cov, mode), Src::Row(px) => quick::mix(p, &px[off..off + n], 1, cov, mode) } }
                if tmp.capacity() > 0 { self.cov = tmp; }
                return;
            }
        }
        macro_rules! go { ($get:expr, $set:expr) => {
            match src {
                Src::Solid(c) => {
                    if mode == SRC_OVER {
                        if c >> 24 == 255 { for i in 0..n { let k = cov[i] as u32; if k == 255 { $set(i, c); } else if k != 0 { let s = scale(c, k); $set(i, s + scale($get(i), 255 - (s >> 24))); } } }
                        else { for i in 0..n { let k = cov[i] as u32; if k != 0 { let s = if k == 255 { c } else { scale(c, k) }; $set(i, s + scale($get(i), 255 - (s >> 24))); } } }
                    } else { for i in 0..n { let k = cov[i] as u32; if k != 0 { let d = $get(i); let r = blend(mode, c, d); $set(i, if k == 255 { r } else { lerp(d, r, k + (k >> 7)) }); } } }
                }
                Src::Row(px) => {
                    let px = &px[off..off + n];
                    if mode == SRC_OVER { for i in 0..n { let k = cov[i] as u32; let p = px[i]; if k == 0 || p == 0 { continue; } let s = if k == 255 { p } else { scale(p, k) }; $set(i, if s >> 24 == 255 { s } else { s + scale($get(i), 255 - (s >> 24)) }); } }
                    else { for i in 0..n { let k = cov[i] as u32; if k != 0 { let d = $get(i); let r = blend(mode, px[i], d); $set(i, if k == 255 { r } else { lerp(d, r, k + (k >> 7)) }); } } }
                }
            }
        } }
        if let Some(l) = self.lays.last_mut() {
            l.open(y, a, b);
            let w = l.r.w() as usize;
            let row = &mut l.px[(y - l.r.t) as usize * w + (a - l.r.l) as usize..][..n];
            let p = row.as_mut_ptr(); unsafe { go!(|i: usize| *p.add(i), |i: usize, v: u32| *p.add(i) = v) };
        } else {
            unsafe {
                // `p` may be the place of a corner that is not in memory
                let base = self.t.p.wrapping_add(y as usize * self.t.stride);
                match self.t.fmt {
                    Fmt::Rgba => {
                        let p = (base as *mut u32).wrapping_add(a as usize);
                        go!(|i: usize| p.add(i).read_unaligned(), |i: usize, v: u32| p.add(i).write_unaligned(v));
                    }
                    Fmt::Rgb565 => { let p = (base as *mut u16).wrapping_add(a as usize); go!(|i: usize| from565(p.add(i).read_unaligned() as u32), |i: usize, v: u32| p.add(i).write_unaligned(to565(v) as u16)); }
                    Fmt::A8 => { let p = base.wrapping_add(a as usize); go!(|i: usize| (*p.add(i) as u32) << 24, |i: usize, v: u32| *p.add(i) = (v >> 24) as u8); }
                    // (what is painted has 8 bits)
                    Fmt::F16 => { use super::space::{coarse, fine, put}; let at = |i: usize| std::slice::from_raw_parts_mut(base.wrapping_add((a as usize + i) * 8), 8); go!(|i: usize| coarse(at(i)), |i: usize, v: u32| put(at(i), fine(v))); }
                    Fmt::Argb4444 | Fmt::Yuv => {}
                }
            }
        }
        if tmp.capacity() > 0 { self.cov = tmp; }
    }
    /// Fill polygons already in device space.
    fn polys(&mut self, polys: &[(Vec<(f32, f32)>, bool)], eo: bool, p: &Paint) {
        let clip = self.clip();
        if clip.empty() { return; }
        if p.blur > 0. {
            let s = p.blur;
            let e = ((s * 3.).ceil() as i32).max(3);
            let g = IRect::new(clip.l - e, clip.t - e, clip.r + e, clip.b + e);
            if let Some(m) = Soft::of(polys, eo, e, s) { return self.mask(m, 0, 0, p); }
            let m = pad(&Mask::of(polys, eo, &g), e, s);
            return self.mask(Rc::new(m), 0, 0, p);
        }
        let me = self as *mut Ren;
        let alpha = self.alpha;
        if self.tape.is_some() {
            let ink = match self.source(p) { Sh::Solid(c) => { if c == 0 && p.mode == SRC_OVER { return; } Ink::Solid(c) } Sh::Shade(sh, inv) => Ink::Shade(sh, inv, Rc::new(p.clone()), alpha), Sh::None => return };
            let mut b = IRect::default();
            for (l, _) in polys { for q in l { let c = |v: f32| v.clamp(-1e7, 1e7); b = b.union(&IRect::new(c(q.0).floor() as i32, c(q.1).floor() as i32, c(q.0).ceil() as i32 + 1, c(q.1).ceil() as i32 + 1)); } }
            let o = self.at();
            return self.note(b.by(o.0, o.1), What::Fill(polys.to_vec(), eo, p.flags & F_AA == 0, ink, p.mode));
        }
        let fill = if p.flags & F_AA != 0 { fill } else { fill_hard };
        match self.source(p) {
            Sh::Solid(c) => { if c == 0 && p.mode == SRC_OVER { return; } fill(polys, eo, &clip, &mut |y, x, cov| unsafe { (*me).put(y, x, cov, Src::Solid(c), p.mode) }); }
            Sh::Shade(sh, inv) => { let _look = sh.need(&inv, &clip, p.flags & F_FILTER != 0); fill(polys, eo, &clip, &mut |y, x, cov| unsafe { (*me).shade(y, x, cov, &sh, &inv, p, alpha) }) }
            Sh::None => {}
        }
    }
    fn shade(&mut self, y: i32, x: i32, cov: &[u8], sh: &Shader, inv: &Matrix, p: &Paint, alpha: u32) {
        let (mut a, mut e) = (0, cov.len());
        if needs(p.mode) { if let Some(l) = self.lays.last() { let o = self.at(); let (y, x) = (y + o.1, x + o.0); let s = l.span[(y - l.r.t) as usize]; a = (l.r.l + s.0 - x).clamp(0, e as i32) as usize; e = (l.r.l + s.1 - x).clamp(0, e as i32) as usize; } }
        if matches!(sh.kind, Kind::Image(..)) { return if a < e { self.shade_(y, x + a as i32, &cov[a..e], sh, inv, p, alpha) }; }
        // the inside of a ring takes no colour
        if a < e && every(&cov[a..e]) { return self.shade_(y, x + a as i32, &cov[a..e], sh, inv, p, alpha); }
        while a < e {
            while a < e && cov[a] == 0 { a += 1; }
            if a >= e { return; }
            let mut b = a + 1;
            let mut gap = 0;
            while b < e && gap < 16 { gap = if cov[b] == 0 { gap + 1 } else { 0 }; b += 1; }
            self.shade_(y, x + a as i32, &cov[a..b - gap], sh, inv, p, alpha);
            a = b;
        }
    }
    fn shade_(&mut self, y: i32, x: i32, cov: &[u8], sh: &Shader, inv: &Matrix, p: &Paint, alpha: u32) {
        let mut row = std::mem::take(&mut self.src);
        if row.len() < cov.len() { row.resize(cov.len(), 0); }
        let line = &mut row[..cov.len()];
        sh.row(inv, x, y, p.flags & F_FILTER != 0, line);
        if let Kind::Image(b, ..) = &sh.kind { if b.fmt == Fmt::A8 { let c = premul(p.color | 0xff00_0000); for v in line.iter_mut() { *v = scale(c, *v >> 24); } } }
        let a = mul(p.color >> 24, alpha);
        if a != 255 { for v in line.iter_mut() { *v = scale(*v, a); } }
        if let Some(f) = &p.filter { f.line(line); }
        // An app has said that nothing shines through a bitmap that has such pixels: they take the place of what was there, as they do when they go straight there (`sheet`)
        let lies = p.mode == SRC_OVER && a == 255 && p.filter.is_none() && matches!(&sh.kind, Kind::Image(b, ..) if b.fmt == Fmt::Rgba && b.opaque.get()) && line.iter().fold(!0, |a, v| a & v) >> 24 != 255;
        self.put(y, x, cov, Src::Row(line), if lies { SRC } else { p.mode });
        // a bitmap with 16 bits, and colours that 8 bits do not have
        if sh.lut.len() > 256 && self.t.fmt == Fmt::F16 && self.lays.is_empty() && a == 255 && p.filter.is_none() && p.mode == SRC_OVER { self.wide(y, x, cov, sh, inv, line); }
        self.src = row;
    }
    /// The shader once more: which of its 256 colours it is for each pixel, and those as they were given (behind the others in `lut`). Only where nothing shines through
    #[cold]
    fn wide(&mut self, y: i32, x: i32, cov: &[u8], sh: &Shader, inv: &Matrix, line: &mut [u32]) {
        Shader { kind: sh.kind.clone(), local: sh.local, lut: (0..256).map(|k| k | 0xff00_0000).collect(), tile: sh.tile }.row(inv, x, y, false, line);
        let (clip, (ox, oy)) = (self.clip(), self.at());
        if y < clip.t || y >= clip.b { return; }
        for (k, (i, c)) in line.iter().zip(cov).enumerate() {
            let x = x + k as i32;
            if *c != 255 || *i == 0 || x < clip.l || x >= clip.r { continue; }
            let v: [f32; 4] = std::array::from_fn(|j| f32::from_bits(sh.lut[256 + (*i & 255) as usize * 4 + j]));
            if v[3] < 1. { continue; }
            let (x, y) = (x + ox, y + oy);
            if self.st.last().unwrap().masks.list().iter().any(|m| m.m.at(x, y) != 255) { continue; }
            super::space::put(unsafe { std::slice::from_raw_parts_mut(self.t.p.add(y as usize * self.t.stride + x as usize * 8), 8) }, v);
        }
    }
    fn source(&self, p: &Paint) -> Sh {
        match &p.shader {
            Some(s) => match self.matrix().mul(&s.local).invert() { Some(i) => Sh::Shade(s.clone(), i), None => Sh::None },
            None => { let mut c = premul(p.color); if self.alpha != 255 { c = scale(c, self.alpha); } if let Some(f) = &p.filter { c = f.apply(c); } Sh::Solid(c) }
        }
    }
    /// Draw a coverage image at an integer offset.
    fn mask(&mut self, m: Rc<Mask>, dx: i32, dy: i32, p: &Paint) {
        let r = m.r.by(dx, dy).sect(&self.clip());
        if r.empty() { return; }
        let ink = match self.source(p) { Sh::Solid(c) => Ink::Solid(c), Sh::Shade(sh, inv) => Ink::Shade(sh, inv, Rc::new(p.clone()), self.alpha), Sh::None => return };
        self.print(m, dx, dy, &r, &ink, &Rc::new(p.clone()));
    }
    /// Now or later
    fn print(&mut self, m: Rc<Mask>, dx: i32, dy: i32, r: &IRect, ink: &Ink, p: &Rc<Paint>) {
        if self.tape.is_some() { let o = self.at(); let ink = match ink { Ink::Solid(c) => Ink::Solid(*c), Ink::Shade(a, b, c, d) => Ink::Shade(a.clone(), *b, c.clone(), *d) }; return self.note(r.by(o.0, o.1), What::Stamp(m, dx, dy, ink, p.clone())); }
        let w = m.r.w() as usize;
        self.stamp(&m, dx, dy, r, w, ink, p);
    }
    /// A picture of nothing but coverage, on whole pixels, in one colour
    fn cover(&mut self, b: &Bmp, dx: i32, dy: i32, r: &IRect, c: u32, mode: u8) {
        let px: &[u8] = unsafe { &*b.px.as_ptr() };
        for y in r.t..r.b { let o = (y - dy) as usize * b.w as usize; self.put(y, r.l, &px[o + (r.l - dx) as usize..o + (r.r - dx) as usize], Src::Solid(c), mode); }
    }
    /// A rectangle of whole pixels full of a shader
    fn sheet(&mut self, i: &IRect, sh: &Shader, inv: &Matrix, pt: &Paint, alpha: u32, solid: bool) {
        let n = i.w() as usize;
        let (ox, oy) = self.at();
        let mut full = vec![];
        let _look = sh.need(inv, i, pt.flags & F_FILTER != 0);
        for y in i.t..i.b {
            if solid && self.st.last().unwrap().masks.list().iter().all(|m| m.open(y + oy, i.l + ox, i.r + ox)) { if let Some(p) = self.place(i.l + ox, y + oy, i.w()).filter(|p| *p as usize & 3 == 0) { sh.row(inv, i.l, y, pt.flags & F_FILTER != 0, unsafe { std::slice::from_raw_parts_mut(p, n) }); continue; } }
            if full.is_empty() { full = vec![255u8; n]; }
            self.shade(y, i.l, &full, sh, inv, pt, alpha);
        }
    }
    fn stamp(&mut self, m: &Mask, dx: i32, dy: i32, r: &IRect, w: usize, s: &Ink, p: &Paint) {
        if let (Ink::Solid(c), SRC_OVER) = (s, p.mode) {
            if *c == 0 { return; }
            // letters: small, many, and nearly always in one piece
            let o = (r.t - dy - m.r.t) as usize * w + (r.l - dx - m.r.l) as usize;
            let step = match self.lays.last() { Some(l) => l.r.w() as usize * 4, None => self.t.stride };
            if self.st.last().unwrap().masks.is_empty() { let (ox, oy) = self.at(); if let Some(l) = self.lays.last_mut() { for y in r.t..r.b { l.open(y + oy, r.l + ox, r.r + ox); } } if let Some(q) = self.place(r.l + ox, r.t + oy, r.w()) {
                for k in 0..r.h() as usize { unsafe { tint((q as *mut u8).add(k * step) as *mut u32, &m.d[o + k * w..][..r.w() as usize], *c); } }
                return;
            } }
        }
        for y in r.t..r.b {
            let o = (y - dy - m.r.t) as usize * w + (r.l - dx - m.r.l) as usize;
            let cov = &m.d[o..o + r.w() as usize];
            match s { Ink::Solid(c) => self.put(y, r.l, cov, Src::Solid(*c), p.mode), Ink::Shade(sh, inv, _, alpha) => self.shade(y, r.l, cov, sh, inv, p, *alpha) }
        }
    }
    pub fn clip_rect(&mut self, r: &Rect, op: u8) {
        let m = self.matrix();
        if m.rect_to_rect() && op != 0 {
            let s = self.s();
            s.clip = s.clip.sect(&s.p.snap(r));
            return;
        }
        let mut p = Path::default();
        p.rect(r, true);
        self.clip_path(&p, op);
    }
    pub fn clip_path(&mut self, p: &Path, op: u8) {
        if op != 0 && !p.inverse { if let Some(r) = p.as_rect() { if self.matrix().rect_to_rect() { return self.clip_rect(&r, op); } } }
        let m = self.matrix();
        let c = self.clip();
        if c.empty() { return; }
        let mut k = Mask::of(&p.flatten(&m, 0.2), p.even_odd, &c);
        if op == 0 || p.inverse {
            // difference: invert inside the current clip
            k = k.rest(&c);
        }
        let s = self.s();
        k.r = k.r.by(s.p.o.0, s.p.o.1);
        s.clip = s.clip.sect(&k.r);
        if k.r.empty() { s.clip = IRect::default(); return; }
        if k.d.iter().fold(255, |a, v| a & v) != 255 { let mut l = s.masks.list().to_vec(); l.push(Rc::new(Cut::new(k))); s.masks = Masks::Own(l); }
    }
    pub fn path(&mut self, p: &Path, pt: &Paint) {
        // filled, and a line around it that has no width: there is none
        if pt.style == 2 && pt.width == 0. { return self.path(p, &Paint { style: 0, ..pt.clone() }); }
        if let Some((r, dx, dy, c)) = pt.shadow { let q = Paint { blur: r * 0.57735 + 0.5, color: if c >> 24 == 255 { c & 0xff_ffff | pt.color & 0xff00_0000 } else { c }, shadow: None, shader: None, ..pt.clone() }; self.save(); let m = self.matrix(); self.s().p.m = Matrix::translate(dx, dy).mul(&m); self.path(p, &q); self.restore(); }
        let m = self.matrix();
        let b = m.map_rect(&p.bounds()).grow(pt.width * m.mean_scale() * 2. + pt.blur * 3. + 2.);
        let c = self.clip();
        if c.empty() || !p.inverse && IRect::of(&b).sect(&c).empty() { return; }
        let sc = m.mean_scale().max(1e-6);
        let mut q;
        let mut src = p;
        let mut full = false;
        if let Some(e) = &pt.effect { (q, full) = e.of(p, pt.style == 1, 0.25 / sc); src = &q; }
        if p.inverse {
            // all that lies outside of the shape, up to the edges of the clip
            let mut f = if pt.style != 1 || full { src.flatten(&m, 0.2) } else { vec![] };
            if pt.style != 0 && !full { f.extend(src.stroke(if pt.width * sc < 1. { 1. / sc } else { pt.width }, pt.cap, pt.join, pt.miter, 0.2 / sc).flatten(&m, 0.2)); }
            return self.mask(Rc::new(Mask::of(&f, p.even_odd && pt.style == 0, &c).rest(&c)), 0, 0, pt);
        }
        if pt.style != 1 || full { let f = src.flatten(&m, 0.2); self.polys(&f, p.even_odd, pt); }
        if pt.style != 0 && !full {
            let w = if pt.width * sc < 1. { 1. / sc } else { pt.width };
            q = src.stroke(w, pt.cap, pt.join, pt.miter, 0.2 / sc);
            let mut f = q.flatten(&m, 0.2);
            // the thinnest line there is, and hard edges: it takes the pixels that it runs through, the one at 0 the first row
            if pt.width == 0. && pt.flags & F_AA == 0 && pt.effect.as_ref().is_none_or(|e| !matches!(**e, Effect::Rough(..))) { for p in f.iter_mut().flat_map(|p| &mut p.0) { p.0 += 0.499; p.1 += 0.499; } }
            self.polys(&f, false, pt);
        }
    }
    pub fn rect(&mut self, r: &Rect, pt: &Paint) {
        if pt.style == 2 && pt.width == 0. { return self.rect(r, &Paint { style: 0, ..pt.clone() }); }
        let m = self.matrix();
        if pt.style == 0 && pt.shadow.is_none() && pt.blur == 0. && m.axis() {
            let d = m.map_rect(r);
            let d = d.sect(&self.clip().f().grow(1.));
            if d.empty() { return; }
            if pt.flags & F_AA == 0 || (d.l.fract() == 0. && d.t.fract() == 0. && d.r.fract() == 0. && d.b.fract() == 0.) {
                let i = IRect::new((d.l + 0.5).floor() as i32, (d.t + 0.5).floor() as i32, (d.r + 0.5).floor() as i32, (d.b + 0.5).floor() as i32).sect(&self.clip());
                if i.empty() { return; }
                let alpha = self.alpha;
                match self.source(pt) {
                    Sh::Solid(c) => self.flat(&i, c, pt.mode),
                    Sh::Shade(sh, inv) => {
                        // a picture without holes goes straight to its place
                        let solid = pt.mode == SRC_OVER && pt.filter.is_none() && mul(pt.color >> 24, alpha) == 255 && matches!(&sh.kind, Kind::Image(b, ..) if matches!(b.fmt, Fmt::Yuv | Fmt::Rgb565) || b.fmt == Fmt::Rgba && b.gl.is_none() && b.opaque.get());
                        if self.tape.is_some() { let o = self.at(); return self.note(i.by(o.0, o.1), What::Shade(Ink::Shade(sh, inv, Rc::new(pt.clone()), alpha), solid)); }
                        self.sheet(&i, &sh, &inv, pt, alpha, solid);
                    }
                    Sh::None => {}
                }
                return;
            }
            let p = [(d.l, d.t), (d.r, d.t), (d.r, d.b), (d.l, d.b)].to_vec();
            return self.polys(&[(p, true)], false, pt);
        }
        let mut p = Path::default();
        p.rect(r, true);
        self.path(&p, pt);
    }
    pub fn image(&mut self, b: &Rc<Bmp>, src: &Rect, dst: &Rect, pt: Option<&Rc<Paint>>) {
        if src.empty() || dst.empty() { return; }
        let m = Matrix::translate(dst.l, dst.t).mul(&Matrix::scale(dst.w() / src.w(), dst.h() / src.h())).mul(&Matrix::translate(-src.l, -src.t));
        self.image_in(b, m, dst, pt);
    }
    fn image_in(&mut self, b: &Rc<Bmp>, local: Matrix, dst: &Rect, pt: Option<&Rc<Paint>>) {
        if let (Fmt::A8, None, Some(p)) = (b.fmt, &b.gl, pt.filter(|p| matches!(p.mode, SRC_OVER | 9))) {
            let m = self.matrix().mul(&local);
            let tint = match p.filter.as_deref() { None => Some(p.color), Some(Filter::Blend(c, 5)) if *c >> 24 == 255 => Some(p.color & 0xff00_0000 | *c & 0xff_ffff), _ => None };
            let d = self.matrix().map_rect(dst);
            if let (Some(c), true, true, true) = (tint, m.is_translate() && m.0[2].fract() == 0. && m.0[5].fract() == 0., p.shader.is_none() && p.shadow.is_none() && p.blur == 0. && mul(p.color >> 24, self.alpha) == 255, [d.l, d.t, d.r, d.b].iter().all(|v| v.fract() == 0.)) {
                let (dx, dy) = (m.0[2] as i32, m.0[5] as i32);
                let r = IRect::new(dx, dy, dx + b.w, dy + b.h).sect(&IRect::of(&d)).sect(&self.clip());
                if r.empty() || b.px.borrow().len() < b.w as usize * b.h as usize { return; }
                if self.tape.is_some() { let o = self.at(); return self.note(r.by(o.0, o.1), What::Cover(b.clone(), dx, dy, premul(c), p.mode)); }
                return self.cover(b, dx, dy, &r, premul(c), p.mode);
            }
        }
        let mut p = match pt { Some(p) => (**p).clone(), None => Paint { flags: F_FILTER, ..Default::default() } };
        p.style = 0;
        p.effect = None;
        p.shader = Some(Rc::new(Shader { kind: Kind::Image(b.clone(), 0, 0), local, lut: vec![], tile: 0 }));
        if !self.matrix().rect_to_rect() { p.flags |= F_AA; }
        self.rect(dst, &p);
    }
    pub fn image_m(&mut self, b: &Rc<Bmp>, m: &Matrix, pt: Option<&Rc<Paint>>) {
        self.save();
        self.concat(m);
        self.image_in(b, Matrix::ID, &Rect::new(0., 0., b.w as f32, b.h as f32), pt);
        self.restore();
    }
    pub fn text(&mut self, r: &Run, x: f32, y: f32, pt: &Paint) {
        if r.fonts.is_empty() || r.size <= 0. { return; }
        if let Some((rad, dx, dy, c)) = pt.shadow { let q = Paint { blur: rad * 0.57735 + 0.5, color: if c >> 24 == 255 { c & 0xff_ffff | pt.color & 0xff00_0000 } else { c }, shadow: None, shader: None, ..pt.clone() }; self.text(r, x + dx, y + dy, &q); }
        let m = self.matrix();
        let clip = self.clip();
        let plain = m.axis() && m.0[0] == m.0[4] && m.0[0] > 0. && pt.style == 0 && pt.blur == 0. && r.size * m.0[0] < 160.;
        let ink = match self.source(pt) { Sh::Solid(c) => Ink::Solid(c), Sh::Shade(sh, inv) => Ink::Shade(sh, inv, Rc::new(pt.clone()), self.alpha), Sh::None => return };
        let whole = Rc::new(pt.clone());
        for g in &r.gs {
            let (f, bold, slant) = &r.fonts[g.f()];
            let gx = x + g.x;
            if f.is_color() { if let Some(c) = f.color(g.g) { self.emoji(f, g.g, c, gx, y, r.size, pt); continue; } if self.painted(f, g.g, gx, y, r.size, pt) { continue; } }
            let skew = r.skew + if *slant { -0.25 } else { 0. };
            let gm = Matrix([r.size * r.sx, -skew.abs() * r.size * if skew > 0. { -1. } else { 1. }, 0., 0., r.size, 0., 0., 0., 1.]);
            let gy = y + g.y() * r.size;
            let (dx, dy) = m.map(gx, gy);
            if dy + r.size * m.0[4] * 0.6 < clip.t as f32 && plain { continue; }
            if plain {
                if dx > clip.r as f32 + r.size || dy - r.size * m.0[4] * 1.3 > clip.b as f32 { continue; }
                // letters stand on whole pixels unless somebody wants them in between
                let (dx, sub) = if pt.flags & F_SUBPIXEL != 0 { (dx, ((dx - dx.floor()) * 4.) as u8 & 3) } else { (dx + 0.5, 0) };
                let k = CACHE.with(|c| c.borrow_mut().get(f, g.g, &Matrix::scale(m.0[0], m.0[4]).mul(&gm), *bold, sub));
                let (dx, dy) = (dx.floor() as i32, (dy + 0.5).floor() as i32);
                let at = IRect::new(k.r.l + dx, k.r.t + dy, k.r.r + dx, k.r.b + dy).sect(&clip);
                if !at.empty() { self.print(k, dx, dy, &at, &ink, &whole); }
            } else {
                let mut o = f.outline(g.g);
                o.transform(&Matrix::translate(gx, gy).mul(&gm));
                let q = if *bold && pt.style == 0 { Paint { style: 2, width: r.size / 24., ..pt.clone() } } else { pt.clone() };
                self.path(&o, &Paint { shadow: None, flags: q.flags | F_AA, ..q });
            }
        }
        if pt.flags & (F_UNDER | F_STRIKE) != 0 {
            let (o, t) = r.fonts[0].0.underline();
            let q = Paint { style: 0, shadow: None, ..pt.clone() };
            if pt.flags & F_UNDER != 0 { self.rect(&Rect::new(x, y + o * r.size, x + r.width, y + (o + t.max(0.05)) * r.size), &q); }
            if pt.flags & F_STRIKE != 0 { self.rect(&Rect::new(x, y - 0.28 * r.size, x + r.width, y - 0.23 * r.size), &q); }
        }
    }
    fn emoji(&mut self, f: &Rc<Font>, g: u16, c: (&'static [u8], f32, f32, f32), x: f32, y: f32, size: f32, pt: &Paint) {
        thread_local! { static E: RefCell<Vec<((u32, u16), Rc<Bmp>)>> = const { RefCell::new(vec![]) }; }
        let b = E.with(|e| { let mut e = e.borrow_mut(); if let Some(i) = e.iter().position(|k| k.0 == (f.id, g)) { return Some(e[i].1.clone()); } let b = Rc::new(super::image::png(c.0, 1, false)?); if e.len() > 24 { e.remove(0); } e.push(((f.id, g), b.clone())); Some(b) });
        if let Some(b) = b {
            let k = size / c.3 * 0.98;
            let p = Rc::new(Paint { color: pt.color & 0xff00_0000 | 0xff_ffff, flags: F_FILTER, ..Default::default() });
            let (l, t) = (x + c.1 * k, y - c.2 * k);
            self.image(&b, &Rect::new(0., 0., b.w as f32, b.h as f32), &Rect::new(l, t, l + b.w as f32 * k, t + b.h as f32 * k), Some(&p));
        }
    }
    /// A glyph in colours that is made of outlines: a picture of it is kept for each size
    fn painted(&mut self, f: &Rc<Font>, g: u16, x: f32, y: f32, size: f32, pt: &Paint) -> bool {
        type Kept = Vec<((u32, u16, u32, u32), Rc<Bmp>, i32, i32)>;
        thread_local! { static E: RefCell<Kept> = const { RefCell::new(vec![]) }; }
        let m = self.matrix();
        let sc = m.mean_scale();
        let px = (size * sc).clamp(1., 512.);
        let key = (f.id, g, px.to_bits(), pt.color & 0xff_ffff);
        let Some((b, l, t)) = E.with(|e| {
            let mut e = e.borrow_mut();
            if let Some(i) = e.iter().position(|k| k.0 == key) { return Some((e[i].1.clone(), e[i].2, e[i].3)); }
            let (b, l, t) = super::colour::picture(f, g, px, pt.color)?;
            let b = Rc::new(b);
            e.push((key, b.clone(), l, t));
            let mut all: usize = e.iter().map(|k| k.1.stride() * k.1.h as usize).sum();
            while all > 1 << 20 && e.len() > 1 { let k = e.remove(0); all -= k.1.stride() * k.1.h as usize; }
            Some((b, l, t))
        }) else { return false };
        let k = size / px;
        // whole pixels, if nothing is turned
        let (dx, dy) = m.map(x, y);
        let (x, y) = if m.axis() { (x + (dx.round() - dx) / m.0[0], y + (dy.round() - dy) / m.0[4]) } else { (x, y) };
        let p = Rc::new(Paint { color: pt.color & 0xff00_0000 | 0xff_ffff, flags: F_FILTER, ..Default::default() });
        let (l, t) = (x + l as f32 * k, y + t as f32 * k);
        self.image(&b, &Rect::new(0., 0., b.w as f32, b.h as f32), &Rect::new(l, t, l + b.w as f32 * k, t + b.h as f32 * k), Some(&p));
        true
    }
    pub fn color(&mut self, c: u32, mode: u8) {
        let i = self.clip();
        if i.empty() { return; }
        let mut p = premul(c);
        if self.alpha != 255 { p = scale(p, self.alpha); }
        self.flat(&i, p, mode);
    }
    pub fn op(&mut self, o: &Op) {
        self.ops += 1;
        match o {
            Op::Save => self.save(),
            Op::Restore => { self.restore(); }
            Op::Layer(b, a, p) => self.save_layer(*b, *a, p.clone()),
            Op::Concat(m) => self.concat(m),
            Op::SetMatrix(m) => { self.s().p = Place::ZERO; self.concat(m) }
            Op::Translate(x, y) => self.concat(&Matrix::translate(*x, *y)),
            Op::Scale(x, y) => self.concat(&Matrix::scale(*x, *y)),
            Op::ClipRect(r, k) => self.clip_rect(r, *k),
            Op::ClipPath(p, k) => self.clip_path(p, *k),
            Op::Color(c, m) => self.color(*c, *m),
            Op::Paint(p) => { let c = self.clip(); self.save(); let m = self.matrix(); if let Some(i) = m.invert() { let r = i.map_rect(&c.f().grow(1.)); self.rect(&r, &Paint { style: 0, flags: p.flags & !F_AA, ..(**p).clone() }); } self.restore(); }
            Op::Rect(r, p) => self.rect(r, p),
            Op::RRect(r, x, y, p) => { let mut q = Path::default(); q.rrect(r, &[(*x, *y); 4], true); self.path(&q, p) }
            Op::Oval(r, p) => { let mut q = Path::default(); q.oval(r, true); self.path(&q, p) }
            Op::Path(q, p) => self.path(q, p),
            Op::Line(l, p) => self.lines(l, p),
            Op::Lines(l, p) => self.lines(l, p),
            Op::Points(l, p) => { let w = p.width.max(1.) / 2.; let k = if p.width == 0. && p.flags & F_AA == 0 { 0.499 } else { 0. }; for c in l.chunks_exact(2) { let c = [c[0] + k, c[1] + k]; let r = Rect::new(c[0] - w, c[1] - w, c[0] + w, c[1] + w); let q = Paint { style: 0, ..(**p).clone() }; if p.cap == 1 { let mut o = Path::default(); o.oval(&r, true); self.path(&o, &q) } else { self.rect(&r, &q) } } }
            Op::Image(b, s, d, p) => self.image(b, s, d, p.as_ref()),
            Op::ImageM(b, m, p) => self.image_m(b, m, p.as_ref()),
            Op::Text(r, x, y, p) => self.text(r, *x, *y, p),
            Op::Node(n) => self.node(n),
            Op::Tex(t) => { let t = t.borrow(); if let Some(b) = &t.bmp { let p = Rc::new(Paint { color: (t.alpha as u32) << 24, mode: t.mode, flags: F_FILTER, ..Default::default() }); let r = Rect::new(0., 0., b.w as f32, b.h as f32); let d = if t.w > 0 && t.h > 0 { Rect::new(0., 0., t.w as f32, t.h as f32) } else { r }; self.save(); self.concat(&t.m); self.image(b, &r, &d, Some(&p)); self.restore(); } }
            Op::Custom(d) => d.draw(self),
            Op::Barrier(_) => {}
        }
    }
    fn lines(&mut self, l: &[f32], p: &Paint) { for c in l.chunks_exact(4) { let mut q = Path::default(); q.move_to(c[0], c[1]); q.line_to(c[2], c[3]); self.path(&q, &Paint { style: 1, ..p.clone() }); } }
    /// Replay a list; between barriers, children are drawn in z order.
    pub fn play(&mut self, ops: &[Op]) {
        let mut i = 0;
        while i < ops.len() {
            if let Op::Barrier(true) = ops[i] {
                let e = ops[i + 1..].iter().position(|o| matches!(o, Op::Barrier(_))).map_or(ops.len(), |k| i + 1 + k);
                let zs: Vec<(f32, usize)> = (i + 1..e).filter_map(|k| if let Op::Node(n) = &ops[k] { let z = n.borrow().z(); if z != 0. { Some((z, k)) } else { None } } else { None }).collect();
                if zs.is_empty() { for o in &ops[i + 1..e] { self.op(o); } }
                else {
                    let mut zs = zs;
                    zs.sort_by(|a, b| a.0.total_cmp(&b.0));
                    for (z, k) in &zs { if *z < 0. { self.op(&ops[*k]); } }
                    for k in i + 1..e { if !zs.iter().any(|x| x.1 == k) { self.op(&ops[k]); } }
                    for (z, k) in &zs { if *z > 0. { if let Op::Node(n) = &ops[*k] { self.shadow(&n.borrow()); } self.op(&ops[*k]); } }
                }
                i = e;
                continue;
            }
            self.op(&ops[i]);
            i += 1;
        }
    }
    fn shadow(&mut self, n: &Node) {
        let (r, rad, a) = match &n.outline { Outline::Round(r, rad, a) => (r.f(), *rad, *a), Outline::Path(p, a) => (p.bounds(), 0., *a), _ => return };
        if n.alpha * a <= 0. || r.empty() { return; }
        if self.screen && self.lays.is_empty() && n.seen.get().0.sect(&self.st.last().unwrap().clip).empty() { return; }
        let z = n.z().min(48.);
        self.save();
        self.concat(&Matrix::translate(n.l as f32, n.t as f32));
        self.concat(&n.matrix());
        let m = self.matrix();
        if m.axis() && m.0[0] > 0. && m.0[0] == m.0[4] { self.cast(n, &r, rad, (n.z() * m.0[0]).min(48. * m.0[0].min(1.)), n.alpha * a * self.alpha as f32 / 255., &m); self.restore(); return; }
        // never darken what the node itself covers
        let mut hole = Path::default();
        hole.rrect(&r, &[(rad, rad); 4], true);
        if let Outline::Path(p, _) = &n.outline { hole = (**p).clone(); }
        self.clip_path(&hole, 0);
        let k = n.alpha * a;
        for (blur, dy, al, c) in [(z * 0.9 + 1., z * 0.55, 0.19, n.shc.1), (z * 0.5 + 0.8, 0., 0.09, n.shc.0)] {
            let mut p = hole.clone();
            p.transform(&Matrix::translate(0., dy));
            self.path(&p, &Paint { color: ((al * k * (c >> 24) as f32) as u32) << 24 | c & 0xff_ffff, blur, flags: F_AA, ..Default::default() });
        }
        self.restore();
    }
    /// The shadow of something that stands upright. A small picture of its corner is kept, all the rest looks the same everywhere.
    fn cast(&mut self, n: &Node, r: &Rect, rad: f32, z: f32, k: f32, m: &Matrix) {
        let d = m.map_rect(r);
        let i = |v: f32| (v + 0.5).floor() as i32;
        let b = IRect::new(i(d.l), i(d.t), i(d.r), i(d.b));
        let clip = self.clip();
        if b.empty() || clip.empty() { return; }
        let most = d.w().min(d.h()) / 2.;
        let rad = (rad * m.0[0]).min(most).max(0.);
        // tl, tr, br, bl: the corners of a sheet that comes from below are not the same at the top and at the bottom
        let mut rads = Some([rad; 4]);
        if let Outline::Path(p, _) = &n.outline { rads = p.corners().map(|q| q.map(|r| r * m.0[0])).filter(|q| q.iter().all(|r| *r <= most.min(800.) + 0.1)); }
        let Some(rads) = rads else {
            // any other shape, which moves as a whole
            let Outline::Path(p, _) = &n.outline else { return };
            self.clip_path(p, 0);
            for (s, dy, a, c) in [(z * 0.9 + 1., (z * 0.55 + 0.5).floor(), 0.19, n.shc.1), (z * 0.5 + 0.8, 0., 0.09, n.shc.0)] {
                let q = p.flatten(&Matrix::translate(0., dy).mul(m), 0.2);
                self.mask(Rc::new(vague(&q, p.even_odd, &clip, s)), 0, 0, &Paint { color: ((a * k * (c >> 24) as f32) as u32) << 24 | c & 0xff_ffff, ..Default::default() });
            }
            return;
        };
        // a round button on its way to fill the screen: its corner is larger than all that can be seen of it
        if rad > 800. {
            let shape = |dy: f32| { let mut p = Path::default(); p.rrect(&Rect::new(d.l, d.t + dy, d.r, d.b + dy), &[(rad, rad); 4], true); p };
            if let Some(back) = m.invert() { self.concat(&back); } else { return; }
            self.clip_path(&shape(0.), 0);
            for (s, dy, a) in [(z * 0.9 + 1., (z * 0.55 + 0.5).floor(), 0.19), (z * 0.5 + 0.8, 0., 0.09)] { self.path(&shape(dy), &Paint { color: ((a * k * 255.) as u32) << 24, blur: s, flags: F_AA, ..Default::default() }); }
            return;
        }
        let two = [(z * 0.9 + 1., i(z * 0.55), 0.19), (z * 0.5 + 0.8, 0, 0.09)].map(|(s, dy, a)| { let q = rads.map(|r| Shade::of(b.w(), b.h(), r, (s * 4.).round() / 4.)); let g = q[0].g; (q, IRect::new(b.l - g, b.t - g + dy, b.r + g, b.b + g + dy), (a * k * 255.) as u32) });
        let two = [n.shc.1, n.shc.0].iter().zip(two).map(|(c, (q, r, a))| (q, r, mul(a, c >> 24))).collect::<Vec<_>>().try_into().ok().unwrap();
        let two: [([Rc<Shade>; 4], IRect, u32); 2] = two;
        let all = two[0].1.union(&two[1].1).sect(&clip);
        if all.empty() { return; }
        // never darken what the thing itself covers
        let whole = [d.l, d.t, d.r, d.b].iter().all(|v| v.fract() == 0.);
        let c = rad.ceil() as i32;
        let (mut edge, mut cut) = (None, None);
        match &n.outline {
            Outline::Path(p, _) => cut = Some(Cut::new(Mask::of(&p.flatten(m, 0.2), p.even_odd, &all))),
            _ if whole => edge = Some(Shade::of(b.w(), b.h(), rad, 0.)),
            _ => { let mut p = Path::default(); p.rrect(&d, &[(rad, rad); 4], true); cut = Some(Cut::new(Mask::of(&p.flatten(&Matrix::ID, 0.2), false, &all))); }
        }
        let mut go = |q: Cast| { if self.tape.is_some() { let o = self.at(); self.note(all.by(o.0, o.1), What::Cast(Box::new(q))); } else { self.cast_(&q); } };
        let (spot, around) = (n.shc.1 & 0xff_ffff, n.shc.0 & 0xff_ffff);
        if spot == around { return go(Cast { color: spot, b, all, c, two, edge, cut }); }
        // two colours are two shadows, one above the other
        let one = |k: usize| { let mut t = two.clone(); t[1 - k].2 = 0; t };
        go(Cast { color: around, b, all, c, two: one(1), edge: edge.clone(), cut: cut.clone() });
        go(Cast { color: spot, b, all, c, two: one(0), edge, cut });
    }
    fn cast_(&mut self, q: &Cast) {
        let Cast { color, b, all, c, two, edge, cut } = q;
        let all = &all.sect(&self.clip());
        if all.empty() { return; }
        let (mut u, mut v) = (vec![0u8; all.w() as usize], vec![0u8; all.w() as usize]);
        for y in all.t..all.b {
            let full = match &cut { Some(k) => if y >= k.m.r.t && y < k.m.r.b { k.full[(y - k.m.r.t) as usize] } else { (0, 0) }, None => if y < b.t || y >= b.b { (0, 0) } else if y < b.t + c || y >= b.b - c { (b.l + c, b.r - c) } else { (b.l, b.r) } };
            let parts = if full.0 < full.1 { [(all.l, full.0.min(all.r)), (full.1.max(all.l), all.r)] } else { [(all.l, all.r), (0, 0)] };
            for (l, r) in parts {
                if l >= r { continue; }
                let (u, v) = (&mut u[..(r - l) as usize], &mut v[..(r - l) as usize]);
                let [(q, a, k), (q2, a2, k2)] = two;
                Shade::four(q, a, l, y, u);
                Shade::four(q2, a2, l, y, v);
                for (u, v) in u.iter_mut().zip(v.iter()) { let (x, y) = (mul(*u as u32, *k), mul(*v as u32, *k2)); *u = (x + y - mul(x, y)) as u8; }
                if let Some(k) = &cut { for (i, u) in u.iter_mut().enumerate() { *u = mul(*u as u32, 255 - k.m.at(l + i as i32, y) as u32) as u8; } }
                if let Some(e) = &edge { if y >= b.t && y < b.b { e.line(b.w(), b.h(), l - b.l, y - b.t, v); for (u, v) in u.iter_mut().zip(v.iter()) { *u = mul(*u as u32, 255 - *v as u32) as u8; } } }
                self.put(y, l, u, Src::Solid(0xff00_0000 | color & 0xff00 | color >> 16 & 255 | (color & 255) << 16), SRC_OVER);
            }
        }
    }
    pub fn node(&mut self, rc: &Rc<RefCell<Node>>) {
        let n = rc.borrow();
        if n.alpha <= 0. || !n.valid { return; }
        // where it is was found out just before (gfx/damage.rs)
        if self.screen && n.clip && self.lays.is_empty() && n.seen.get().0.sect(&self.st.last().unwrap().clip).empty() { return; }
        self.nodes += 1;
        let d = self.depth();
        self.save();
        self.concat(&Matrix::translate(n.l as f32, n.t as f32));
        if let Some(s) = &n.stat { self.concat(s); } else if let Some(a) = &n.anim { self.concat(a); }
        self.concat(&n.matrix());
        let b = Rect::new(0., 0., n.w(), n.h());
        if n.clip { self.clip_rect(&b, 1); }
        if let Some(c) = &n.clipr { self.clip_rect(&c.f(), 1); }
        if n.clip_outline { match &n.outline { Outline::Round(r, rad, _) => { if *rad > 0. { let mut p = Path::default(); p.rrect(&r.f(), &[(*rad, *rad); 4], true); self.clip_path(&p, 1); } else { self.clip_rect(&r.f(), 1); } } /* on Android nothing else cuts: no path, and not one that is empty */ _ => {} } }
        if let Some((x, y, r)) = n.reveal { let mut p = Path::default(); p.oval(&Rect::new(x - r, y - r, x + r, y + r), true); self.clip_path(&p, 1); }
        if !self.clip().empty() {
            let sa = self.alpha;
            let a = (n.alpha.min(1.) * 255. + 0.5) as u32;
            let lp = if n.layer != 0 { n.lpaint.clone().filter(|p| p.filter.is_some() || p.mode != SRC_OVER || p.color >> 24 != 255) } else { None };
            if lp.is_some() || (a < 255 && n.overlap && n.ops.len() > 1) || n.layer != 0 && mixes(&n.ops) {
                let p = lp.map(|p| Rc::new(Paint { color: mul(p.color >> 24, a) << 24, ..(*p).clone() }));
                self.save_layer(Some(b), a as u8, p);
                let sa2 = std::mem::replace(&mut self.alpha, 255);
                self.play(&n.ops);
                self.alpha = sa2;
            } else {
                self.alpha = mul(self.alpha, a);
                self.play(&n.ops);
            }
            self.alpha = sa;
        }
        while self.depth() > d { self.restore(); }
    }
}
enum Src<'a> { Solid(u32), Row(&'a [u32]) }
/// Is there something everywhere? Sixteen at a time, and it ends where it finds a hole
fn every(cov: &[u8]) -> bool { cov.chunks(16).all(|c| c.iter().fold(true, |a, v| a & (*v != 0))) }
/// The longest stretch of full coverage from the first one on; (n, n) when it is not worth it.
fn inside(cov: &[u8]) -> (usize, usize) {
    let n = cov.len();
    let a = cov.iter().position(|c| *c == 255).unwrap_or(n);
    // sixteen at a time as long as nothing is missing
    let mut b = a;
    while b + 16 <= n && cov[b..b + 16].iter().fold(255, |x, y| x & y) == 255 { b += 16; }
    while b < n && cov[b] == 255 { b += 1; }
    if b - a < 8 { (n, n) } else { (a, b) }
}
/// A quarter of a rectangle with round corners and a blurred edge, `g` wider on each side: from its corner to the middle
struct Shade { key: (i32, i32, u32, u32), w: i32, h: i32, g: i32, d: Vec<u8> }
thread_local! { static SHADES: RefCell<Vec<Rc<Shade>>> = const { RefCell::new(vec![]) }; }
impl Shade {
    fn of(w: i32, h: i32, rad: f32, sigma: f32) -> Rc<Shade> {
        let g = (sigma * 3.).ceil() as i32;
        // far from the corners nothing depends on the size any more
        let most = 2 * (rad.ceil() as i32 + g) + 1;
        let (w, h) = (w.min(most), h.min(most));
        let key = (w, h, rad.to_bits(), sigma.to_bits());
        SHADES.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(k) = s.iter().position(|k| k.key == key) { let q = s.remove(k); s.push(q.clone()); return q; }
            let mut p = Path::default();
            p.rrect(&Rect::new(0., 0., w as f32, h as f32), &[(rad, rad); 4], true);
            let m = Mask::of(&p.flatten(&Matrix::ID, 0.2), false, &IRect::new(0, 0, w, h));
            let m = if g > 0 { pad(&Mask { r: IRect::new(0, 0, w, h), d: { let mut d = vec![0; (w * h) as usize]; for y in m.r.t..m.r.b { for x in m.r.l..m.r.r { d[(y * w + x) as usize] = m.at(x, y); } } d } }, g, sigma) } else { m };
            let (qw, qh) = ((w + 2 * g + 1) / 2, (h + 2 * g + 1) / 2);
            let d = (0..qh).flat_map(|y| (0..qw).map(move |x| (x, y))).map(|(x, y)| m.at(x - g, y - g)).collect();
            let q = Rc::new(Shade { key, w: qw, h: qh, g, d });
            s.push(q.clone());
            while s.len() > 1 && s.iter().map(|k| k.d.len()).sum::<usize>() > 96 << 10 { s.remove(0); }
            q
        })
    }
    /// The same line of something with four corners (tl, tr, br, bl) that lies at `r` with its edge
    fn four(q: &[Rc<Shade>; 4], r: &IRect, x: i32, y: i32, out: &mut [u8]) {
        let (a, b) = if y - r.t < r.h() / 2 { (&q[0], &q[1]) } else { (&q[3], &q[2]) };
        let n = if Rc::ptr_eq(a, b) { out.len() } else { (r.l + r.w() / 2 - x).clamp(0, out.len() as i32) as usize };
        let (l, m) = out.split_at_mut(n);
        a.line(r.w(), r.h(), x - r.l, y - r.t, l);
        if !m.is_empty() { b.line(r.w(), r.h(), x + n as i32 - r.l, y - r.t, m); }
    }
    /// Line `y` from `x` on, for something that is `w` by `h` with its edge
    fn line(&self, w: i32, h: i32, x: i32, y: i32, out: &mut [u8]) {
        if y < 0 || y >= h { return out.fill(0); }
        let row = &self.d[(y.min(h - 1 - y).min(self.h - 1) * self.w) as usize..][..self.w as usize];
        // the middle is all the same
        let (a, b) = ((self.w - x).clamp(0, out.len() as i32) as usize, (w - self.w - x).clamp(0, out.len() as i32) as usize);
        if a < b { out[a..b].fill(row[row.len() - 1]); }
        // its left part as it is kept, its right part the other way round, and nothing beside it
        if 2 * self.w <= w + 1 {
            let (c, n) = ((-x).clamp(0, a as i32) as usize, a.max(b));
            out[..c].fill(0);
            if c < a { let k = (x + c as i32) as usize; out[c..a].copy_from_slice(&row[k..k + a - c]); }
            // (from here on `last - i` is the place in the row)
            let last = w - 1 - x;
            let e = (last + 1).clamp(n as i32, out.len() as i32) as usize;
            if n < e { let k = last as usize + 1; for (o, v) in out[n..e].iter_mut().zip(row[k - e..k - n].iter().rev()) { *o = *v; } }
            return out[e..].fill(0);
        }
        for i in (0..a).chain(a.max(b)..out.len()) { let x = x + i as i32; out[i] = if x < 0 || x >= w { 0 } else { row[x.min(w - 1 - x).min(self.w - 1) as usize] }; }
    }
}
/// Small shapes with a blurred edge, such as the shadows of letters above a video. While a list is scrolled they stay the same, only their place on the screen
/// is another one, and that is not in their numbers.
struct Soft { key: (u64, u64), m: Rc<Mask> }
thread_local! { static SOFT: RefCell<Vec<Soft>> = const { RefCell::new(vec![]) }; }
impl Soft {
    /// All of them together, and one of them, in bytes
    const ALL: usize = 96 << 10;
    const ONE: i32 = 12 << 10;
    fn of(polys: &[(Vec<(f32, f32)>, bool)], eo: bool, e: i32, sigma: f32) -> Option<Rc<Mask>> {
        let mut b = Rect::new(f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        // two sums that have nothing to do with each other
        let mut key = (sigma.to_bits() as u64 | (eo as u64) << 32, 0x9E37_79B9_7F4A_7C15u64);
        for (l, _) in polys {
            for q in l {
                b = Rect::new(b.l.min(q.0), b.t.min(q.1), b.r.max(q.0), b.b.max(q.1));
                let v = (q.0.to_bits() as u64) << 32 | q.1.to_bits() as u64;
                key.0 = (key.0 ^ v).wrapping_mul(0xff51_afd7_ed55_8ccd).rotate_left(29);
                key.1 = (key.1 ^ v).wrapping_mul(0xc4ce_b9fe_1a85_ec53).rotate_left(31);
            }
            key.0 = (key.0 ^ l.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        let ok = |v: f32| v.abs() < 1e6;
        if !(ok(b.l) && ok(b.t) && ok(b.r) && ok(b.b)) || (b.w() as i32 + 2 * e + 2).saturating_mul(b.h() as i32 + 2 * e + 2) > Soft::ONE { return None; }
        SOFT.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(k) = s.iter().rposition(|k| k.key == key) { return Some(s[k].m.clone()); }
            let r = IRect::of(&b);
            let m = Rc::new(pad(&Mask::of(polys, eo, &IRect::new(r.l - 1, r.t - 1, r.r + 2, r.b + 2)), e, sigma));
            s.push(Soft { key, m: m.clone() });
            // the oldest ones go first
            let mut all: usize = s.iter().map(|k| k.m.d.len()).sum();
            let n = s.iter().take_while(|k| { let much = all > Soft::ALL; if much { all -= k.m.d.len(); } much }).count();
            s.drain(..n);
            Some(m)
        })
    }
}
thread_local! { static SPARE: RefCell<Vec<u32>> = const { RefCell::new(vec![]) }; }
/// Memory for a layer, all zero. That of the last one is used again, as long as the same picture is drawn.
fn take(n: usize) -> Vec<u32> { let mut v = SPARE.with(|s| std::mem::take(&mut *s.borrow_mut())); if v.capacity() < n { return vec![0; n]; } v.clear(); v.resize(n, 0); v }
fn give(v: Vec<u32>) { SPARE.with(|s| { let mut s = s.borrow_mut(); if s.capacity() < v.capacity() { *s = v; } }) }
/// Another thread's turn to paint: the memory for its layers comes from somebody who keeps it, and goes back there.
pub fn lend(v: &mut Vec<u32>) { SPARE.with(|s| std::mem::swap(&mut *s.borrow_mut(), v)) }
/// The picture is done.
pub fn done() { SPARE.with(|s| *s.borrow_mut() = vec![]); super::paint::still(); super::raster::still(); }
/// `n` pixels of one colour
#[inline]
unsafe fn dye(p: *mut u32, n: usize, c: u32) {
    #[cfg(target_arch = "x86_64")]
    if n >= 16 && super::wide::have() { return super::wide::dye(p, n, c); }
    if p as usize & 3 == 0 { std::slice::from_raw_parts_mut(p, n).fill(c) } else { for i in 0..n { p.add(i).write_unaligned(c) } }
}
/// One colour that lets something through, on top of `n` pixels
unsafe fn wide(p: *mut u32, n: usize, c: u32) {
    #[cfg(target_arch = "x86_64")]
    if super::wide::have() && n >= 8 { let k = super::wide::veil(p, n, c); return wide_(p.add(k), n - k, c); }
    wide_(p, n, c)
}
unsafe fn wide_(p: *mut u32, n: usize, c: u32) {
    let a = 255 - (c >> 24) as u16;
    let y: [u8; 16] = std::array::from_fn(|k| c.to_ne_bytes()[k & 3]);
    let four = n & !3;
    for i in (0..four).step_by(4) {
        let mut d = (p.add(i) as *const [u8; 16]).read_unaligned();
        for k in 0..16 { let t = d[k] as u16 * a + 128; d[k] = y[k].wrapping_add(((t + (t >> 8)) >> 8) as u8); }
        (p.add(i) as *mut [u8; 16]).write_unaligned(d);
    }
    for i in four..n { let d = p.add(i).read_unaligned(); p.add(i).write_unaligned(c.wrapping_add(scale(d, 255 - (c >> 24)))); }
}
#[inline(always)]
unsafe fn one(p: *mut u32, s: u32, k: u32) { let s = if k == 255 { s } else { scale(s, k) }; if s >> 24 == 255 { p.write_unaligned(s) } else { p.write_unaligned(s.wrapping_add(scale(p.read_unaligned(), 255 - (s >> 24)))) } }
#[cfg(target_arch = "x86_64")]
mod quick {
    use std::arch::x86_64::*;
    /// `mul` for eight numbers
    #[inline(always)]
    unsafe fn times(a: __m128i, b: __m128i) -> __m128i { let t = _mm_add_epi16(_mm_mullo_epi16(a, b), _mm_set1_epi16(128)); _mm_srli_epi16(_mm_add_epi16(t, _mm_srli_epi16(t, 8)), 8) }
    /// Four of a colour, each times its coverage
    #[inline(always)]
    pub unsafe fn thin(lo: __m128i, hi: __m128i, k: u32) -> (__m128i, __m128i) {
        let z = _mm_setzero_si128();
        let v = _mm_cvtsi32_si128(k as i32);
        let v = _mm_unpacklo_epi8(v, v);
        let v = _mm_unpacklo_epi16(v, v);
        (times(lo, _mm_unpacklo_epi8(v, z)), times(hi, _mm_unpackhi_epi8(v, z)))
    }
    /// Four pixels with 16 bits for each part on top of four others
    #[inline(always)]
    pub unsafe fn over(p: *mut u32, lo: __m128i, hi: __m128i) {
        let (z, all) = (_mm_setzero_si128(), _mm_set1_epi16(255));
        let rest = |v: __m128i| _mm_sub_epi16(all, _mm_shufflehi_epi16(_mm_shufflelo_epi16(v, 0xff), 0xff));
        let d = _mm_loadu_si128(p as *const __m128i);
        let d = _mm_packus_epi16(times(_mm_unpacklo_epi8(d, z), rest(lo)), times(_mm_unpackhi_epi8(d, z), rest(hi)));
        _mm_storeu_si128(p as *mut __m128i, _mm_add_epi8(d, _mm_packus_epi16(lo, hi)));
    }
    #[inline(always)]
    pub unsafe fn split(v: __m128i) -> (__m128i, __m128i) { let z = _mm_setzero_si128(); (_mm_unpacklo_epi8(v, z), _mm_unpackhi_epi8(v, z)) }
    /// Porter and Duff's modes: how much of the new and of the old one remains. 0 nothing, 1 all, 2 as much as the other has alpha, 3 the rest of that
    fn parts(mode: u8) -> Option<(u8, u8)> { Some(match mode { 0 => (0, 0), 1 => (1, 0), 4 => (3, 1), 5 => (2, 0), 6 => (0, 2), 7 => (3, 0), 8 => (0, 3), 9 => (2, 3), 10 => (3, 2), 11 => (3, 3), 12 => (1, 1), _ => return None }) }
    pub fn can(mode: u8) -> bool { parts(mode).is_some() || mode == 13 }
    /// A line of pixels (or one colour, if `step` is 0) meets another one, as much as `cov` says: the same numbers as `blend` and `lerp` give.
    pub unsafe fn mix(p: *mut u32, s: &[u32], step: usize, cov: &[u8], mode: u8) {
        let n = cov.len();
        let (fs, fd) = parts(mode).unwrap_or((0, 0));
        let (z, all) = (_mm_setzero_si128(), _mm_set1_epi16(255));
        let alpha = |v: __m128i| _mm_shufflehi_epi16(_mm_shufflelo_epi16(v, 0xff), 0xff);
        let part = |v: __m128i, k: u8, o: __m128i| match k { 0 => z, 1 => v, 2 => times(v, alpha(o)), _ => times(v, _mm_sub_epi16(all, alpha(o))) };
        let four = |s: __m128i, d: __m128i| -> __m128i {
            let ((sl, sh), (dl, dh)) = (split(s), split(d));
            if mode == 13 { return _mm_packus_epi16(times(sl, dl), times(sh, dh)); }
            // sums that are too big end at 255
            _mm_packus_epi16(_mm_add_epi16(part(sl, fs, dl), part(dl, fd, sl)), _mm_add_epi16(part(sh, fs, dh), part(dh, fd, sh)))
        };
        let mut i = if super::super::wide::have() && n >= 8 { super::super::wide::meet(p, s, step, cov, mode, (fs, fd)) } else { 0 };
        while i < n {
            // the last ones go through a small copy
            let m = (n - i).min(4);
            let mut k = 0u32;
            let (mut a, mut b) = ([0u32; 4], [0u32; 4]);
            let (s4, d4) = if m == 4 { k = super::cov4(cov, i); if k == 0 { i += 4; continue; } (if step == 0 { _mm_set1_epi32(s[0] as i32) } else { _mm_loadu_si128(s.as_ptr().add(i) as *const __m128i) }, _mm_loadu_si128(p.add(i) as *const __m128i)) }
                else { for j in 0..m { k |= (cov[i + j] as u32) << (8 * j); a[j] = s[(i + j) * step]; b[j] = p.add(i + j).read_unaligned(); } (_mm_loadu_si128(a.as_ptr() as *const __m128i), _mm_loadu_si128(b.as_ptr() as *const __m128i)) };
            let mut r = four(s4, d4);
            if k != !0 {
                // as `lerp` does it: 256 parts, and where nothing covers it stays as it was
                let v = _mm_unpacklo_epi8(_mm_cvtsi32_si128(k as i32), z);
                let v = _mm_add_epi16(v, _mm_srli_epi16(v, 7));
                let v = _mm_unpacklo_epi16(v, v);
                let (fl, fh) = (_mm_unpacklo_epi32(v, v), _mm_unpackhi_epi32(v, v));
                let ((rl, rh), (dl, dh)) = (split(r), split(d4));
                let one = _mm_set1_epi16(256);
                let l = _mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(dl, _mm_sub_epi16(one, fl)), _mm_mullo_epi16(rl, fl)), 8);
                let h = _mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(dh, _mm_sub_epi16(one, fh)), _mm_mullo_epi16(rh, fh)), 8);
                r = _mm_packus_epi16(l, h);
            }
            if m == 4 { _mm_storeu_si128(p.add(i) as *mut __m128i, r); } else { _mm_storeu_si128(b.as_mut_ptr() as *mut __m128i, r); for j in 0..m { p.add(i + j).write_unaligned(b[j]); } }
            i += m;
        }
    }
    /// Are all four opaque, or all nothing?
    #[inline(always)]
    pub unsafe fn kind(v: __m128i) -> (bool, bool) { (_mm_movemask_epi8(_mm_cmpeq_epi8(v, _mm_set1_epi8(-1))) & 0x8888 == 0x8888, _mm_movemask_epi8(_mm_cmpeq_epi8(v, _mm_setzero_si128())) == 0xffff) }
}
#[inline(always)]
unsafe fn cov4(cov: &[u8], i: usize) -> u32 { (cov.as_ptr().add(i) as *const u32).read_unaligned() }
/// A colour goes on top of a line, as much as `cov` says.
unsafe fn tint(p: *mut u32, cov: &[u8], c: u32) {
    let n = cov.len();
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        if super::wide::have() { i = super::wide::tint(p, cov, c); }
        let v = _mm_set1_epi32(c as i32);
        let (lo, hi) = quick::split(v);
        let solid = c >> 24 == 255;
        while i + 4 <= n {
            let k = cov4(cov, i);
            if k == !0 {
                if solid { _mm_storeu_si128(p.add(i) as *mut __m128i, v); } else { quick::over(p.add(i), lo, hi); }
            } else if k != 0 { let (l, h) = quick::thin(lo, hi, k); quick::over(p.add(i), l, h); }
            i += 4;
        }
    }
    while i < n { let k = cov[i] as u32; if k != 0 { one(p.add(i), c, k); } i += 1; }
}
/// The same with a line of pixels
unsafe fn pour(p: *mut u32, s: &[u32], cov: &[u8]) {
    let n = cov.len().min(s.len());
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        if super::wide::have() { i = super::wide::pour(p, s, cov); }
        while i + 4 <= n {
            let k = cov4(cov, i);
            if k != 0 {
                let v = _mm_loadu_si128(s.as_ptr().add(i) as *const __m128i);
                let (solid, none) = quick::kind(v);
                if solid && k == !0 { _mm_storeu_si128(p.add(i) as *mut __m128i, v); } else if !none {
                    let (lo, hi) = quick::split(v);
                    let (lo, hi) = if k == !0 { (lo, hi) } else { quick::thin(lo, hi, k) };
                    quick::over(p.add(i), lo, hi);
                }
            }
            i += 4;
        }
    }
    while i < n { let k = cov[i] as u32; if k != 0 && s[i] != 0 { one(p.add(i), s[i], k); } i += 1; }
}
enum Sh { Solid(u32), Shade(Rc<Shader>, Matrix), None }
/// A shape with a blurred edge, as far as `clip` shows it. The softer it is the fewer points it is worked out for, and what lies between them follows from these. They are
/// counted from the shape on, so it looks the same wherever it moves to.
fn vague(polys: &[(Vec<(f32, f32)>, bool)], eo: bool, clip: &IRect, sigma: f32) -> Mask {
    // `blur` takes means over so many points; a coarser grid is as good if so many of its points are as wide, or nearly
    let (e, wide) = (((sigma * 3.).ceil() as i32).max(3), (sigma * 1.88 + 0.5) as i32 / 2 * 2 + 1);
    let odd = |k: i32| wide / (2 * k) * 2 + 1;
    let k = (2..=5).rev().find(|k| odd(*k) >= 5 && (odd(*k) * k - wide).abs() * 12 <= wide).unwrap_or(1);
    let grow = |r: &IRect, d: i32| IRect::new(r.l - d, r.t - d, r.r + d, r.b + d);
    let b = polys.iter().flat_map(|l| &l.0).fold(Rect::new(f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, q| Rect::new(b.l.min(q.0), b.t.min(q.1), b.r.max(q.0), b.b.max(q.1)));
    let b = IRect::of(&b);
    let r = grow(&b, e).sect(clip);
    if r.empty() { return Mask::default(); }
    if k == 1 { return pad(&Mask::of(polys, eo, &grow(&r, e)), e, sigma); }
    let small: Vec<(Vec<(f32, f32)>, bool)> = polys.iter().map(|(l, c)| (l.iter().map(|q| ((q.0 - b.l as f32) / k as f32, (q.1 - b.t as f32) / k as f32)).collect(), *c)).collect();
    let near = IRect::new((r.l - b.l).div_euclid(k) - 1, (r.t - b.t).div_euclid(k) - 1, (r.r - b.l).div_euclid(k) + 2, (r.b - b.t).div_euclid(k) + 2);
    let g = e / k + 2;
    let m = pad(&Mask::of(&small, eo, &grow(&near, g)), g, (odd(k) as f32 + 0.2) / 1.88);
    // which of its points is before this one, and how far behind that it lies, in 256ths
    let at = |v: i32| { let t = (2 * v + 1) * 128 / k - 128; (t >> 8, (t & 255) as u32) };
    let xs: Vec<(usize, u32)> = (r.l..r.r).map(|x| { let (i, f) = at(x - b.l); ((i - near.l) as usize, f) }).collect();
    let (mut d, mut row) = (Vec::with_capacity(r.w() as usize * r.h() as usize), vec![0u32; near.w() as usize + 2]);
    for y in r.t..r.b {
        let (i, f) = at(y - b.t);
        for (x, v) in row.iter_mut().enumerate() { let x = near.l + x as i32; *v = m.at(x, i) as u32 * (256 - f) + m.at(x, i + 1) as u32 * f; }
        d.extend(xs.iter().map(|&(i, f)| ((row[i] * (256 - f) + row[i + 1] * f + (1 << 15)) >> 16) as u8));
    }
    Mask { r, d }
}
fn pad(m: &Mask, g: i32, sigma: f32) -> Mask {
    if m.r.empty() { return Mask::default(); }
    let r = IRect::new(m.r.l - g, m.r.t - g, m.r.r + g, m.r.b + g);
    let (w, h, mw) = (r.w() as usize, r.h() as usize, m.r.w() as usize);
    let mut d = vec![0u8; w * h];
    for y in 0..m.r.h() as usize { let o = (y + g as usize) * w + g as usize; d[o..o + mw].copy_from_slice(&m.d[y * mw..(y + 1) * mw]); }
    blur(&mut d, w, h, sigma);
    Mask { r, d }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dice() -> impl FnMut() -> u64 { let mut r = 0x1234_5678_9abc_def1u64; move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r } }
    /// A clip that ends nowhere (Compose clips its refresh indicator only at the top, the other edges are Float.MAX_VALUE) hides nothing, also far from the corner
    #[test]
    fn clips_without_an_end() {
        const M: f32 = f32::MAX;
        for far in [M, f32::INFINITY, 3e9] {
            let mut px = vec![0u32; 40 * 40];
            let mut r = Ren::new(Target { p: px.as_mut_ptr() as *mut u8, w: 40, h: 40, stride: 160, fmt: Fmt::Rgba }, IRect::new(0, 0, 40, 40));
            r.concat(&Matrix::translate(12., 8.));
            r.clip_rect(&Rect::new(-far, 5., far, far), 1);
            r.rect(&Rect::new(-50., -50., 50., 50.), &Paint { color: 0xff00_ff00, ..Default::default() });
            for y in 0..40 { for x in 0..40 { assert_eq!(px[y * 40 + x] != 0, y >= 13, "{x},{y}, {far}"); } }
        }
    }
    /// The outside of a shape: all of the clip but what the shape covers, and with a line around it a little less
    #[test]
    fn shapes_turned_inside_out() {
        for style in 0..3u8 {
            let mut px = vec![0u32; 40 * 40];
            let mut r = Ren::new(Target { p: px.as_mut_ptr() as *mut u8, w: 40, h: 40, stride: 160, fmt: Fmt::Rgba }, IRect::new(0, 0, 40, 40));
            r.concat(&Matrix::translate(4., 0.));
            r.clip_rect(&Rect::new(0., 0., 30., 40.), 1);
            let mut o = Path::default(); o.inverse = true;
            o.rect(&Rect::new(6., 10., 16., 20.), true);
            r.path(&o, &Paint { color: 0xff00_ff00, style, width: 4., ..Default::default() });
            let inside = |x: i32, y: i32, by: i32| x >= 10 - by && x < 20 + by && y >= 10 - by && y < 20 + by;
            for y in 0..40 { for x in 0..40 { assert_eq!(px[(y * 40 + x) as usize] != 0, (4..34).contains(&x) && !match style { 0 => inside(x, y, 0), 1 => inside(x, y, 2) && !inside(x, y, -2), _ => inside(x, y, 2) }, "{x},{y}, {style}"); } }
        }
    }
    /// Four pixels at a time give the same as one after the other.
    #[test]
    fn lines_on_top() {
        on_top();
        #[cfg(target_arch = "x86_64")]
        { super::super::wide::without(on_top); }
    }
    fn on_top() {
        let mut next = dice();
        for n in [1usize, 3, 4, 7, 8, 9, 16, 31, 61] { for round in 0..40 {
            let cov: Vec<u8> = (0..n).map(|_| match next() % 4 { 0 => 0, 1 => 255, _ => next() as u8 }).collect();
            let below: Vec<u32> = (0..n).map(|_| premul(next() as u32)).collect();
            let px: Vec<u32> = (0..n).map(|_| premul(match next() % 3 { 0 => 0, 1 => next() as u32 | 0xff00_0000, _ => next() as u32 })).collect();
            let c = premul(if round % 2 == 0 { next() as u32 | 0xff00_0000 } else { next() as u32 });
            let (mut a, mut b) = (below.clone(), below.clone());
            unsafe { tint(a.as_mut_ptr(), &cov, c); for i in 0..n { if cov[i] != 0 { one(b.as_mut_ptr().add(i), c, cov[i] as u32); } } }
            assert_eq!(a, b);
            let (mut a, mut b) = (below.clone(), below.clone());
            unsafe { pour(a.as_mut_ptr(), &px, &cov); for i in 0..n { if cov[i] != 0 { one(b.as_mut_ptr().add(i), px[i], cov[i] as u32); } } }
            assert_eq!(a, b);
            let (mut a, mut b) = (below.clone(), below.clone());
            unsafe { wide(a.as_mut_ptr(), n, c); for i in 0..n { one(b.as_mut_ptr().add(i), c, 255); } }
            assert_eq!(a, b);
            // and nothing beside it
            unsafe { dye(a.as_mut_ptr().add(1), n - 1, c); }
            assert!(a[0] == b[0] && a[1..].iter().all(|v| *v == c));
            #[cfg(target_arch = "x86_64")]
            for mode in (0..29u8).filter(|m| quick::can(*m)) { for step in [0, 1] {
                let (mut a, mut b) = (below.clone(), below.clone());
                unsafe { quick::mix(a.as_mut_ptr(), if step == 0 { &px[..1] } else { &px }, step, &cov, mode); }
                for i in 0..n { let k = cov[i] as u32; if k != 0 { let r = blend(mode, px[i * step], b[i]); b[i] = if k == 255 { r } else { lerp(b[i], r, k + (k >> 7)) }; } }
                assert_eq!(a, b, "mode {mode}, {n} pixels, step {step}");
            } }
        } }
    }
    /// Lines of a shadow from anywhere to anywhere
    #[test]
    fn lines_of_shadows() {
        let mut next = dice();
        for (w, h) in [(90, 70), (56, 56), (31, 200), (33, 9)] {
            let q = Shade::of(w, h, 7., 2.);
            let (w, h) = (w + 2 * q.g, h + 2 * q.g);
            for _ in 0..600 {
                let (x, y, n) = ((next() % (w as u64 + 40)) as i32 - 20, (next() % h as u64) as i32, (next() % (w as u64 + 30)) as usize);
                let mut out = vec![1u8; n];
                q.line(w, h, x, y, &mut out);
                for (i, o) in out.iter().enumerate() { let x = x + i as i32; let v = if x < 0 || x >= w { 0 } else { q.d[(y.min(h - 1 - y).min(q.h - 1) * q.w + x.min(w - 1 - x).min(q.w - 1)) as usize] }; assert_eq!(*o, v, "{w}x{h}: {x},{y}"); }
            }
        }
    }
    /// Colours of 16 bits that sRGB does not have: where the matrix puts them, and only as far as the clip lets them
    #[test]
    fn wide_colours_in_their_place() {
        let mut px = vec![0u8; 16 * 16 * 8];
        let all = IRect::new(0, 0, 16, 16);
        let mut lut = vec![0xff00_00ff; 256];
        for _ in 0..256 { lut.extend([1.5f32, 0., 0., 1.].map(f32::to_bits)); }
        let p = Paint { shader: Some(Rc::new(Shader { kind: Kind::Linear((0., 0.), (8., 0.)), local: Matrix::ID, lut, tile: 0 })), flags: F_AA, ..Default::default() };
        let mut r = Ren::new(Target { p: px.as_mut_ptr(), w: 16, h: 16, stride: 128, fmt: Fmt::F16 }, all);
        r.concat(&Matrix::translate(4., 5.));
        let mut o = Path::default();
        o.oval(&Rect::new(0., 0., 10., 10.), true);
        r.clip_path(&o, 1);
        r.rect(&Rect::new(0., 0., 10., 10.), &p);
        for y in 0..16usize { for x in 0..16usize {
            let v = super::super::space::floats(&px[(y * 16 + x) * 8..]);
            let (dx, dy) = (x as f32 + 0.5 - 9., y as f32 + 0.5 - 10.);
            let d = (dx * dx + dy * dy).sqrt();
            if d > 6. { assert_eq!(v, [0.; 4], "{x},{y}"); } else if d < 4. { assert_eq!(v, [1.5, 0., 0., 1.], "{x},{y}"); } else { assert!(v[3] == 1. || v[0] <= v[3] + 0.01, "{x},{y}: {v:?}"); }
        } }
    }
    /// A blurred shape that is kept looks like one that is worked out for what the clip leaves of it.
    #[test]
    fn kept_shadows() {
        let mut next = dice();
        for k in 0..200 {
            let mut f = |n: u64| (next() % (n * 16)) as f32 / 16.;
            let p: Vec<(f32, f32)> = (0..7).map(|_| (f(50) + 3., f(40) + 5.)).collect();
            let l = [(p, true)];
            let s = 0.4 + f(5);
            let e = ((s * 3.).ceil() as i32).max(3);
            let c = IRect::new(f(30) as i32, f(30) as i32, 30 + f(40) as i32, 30 + f(30) as i32);
            let part = pad(&Mask::of(&l, k % 2 == 0, &IRect::new(c.l - e, c.t - e, c.r + e, c.b + e)), e, s);
            for _ in 0..2 {
                let Some(m) = Soft::of(&l, k % 2 == 0, e, s) else { panic!("too big") };
                for y in c.t..c.b { for x in c.l..c.r { assert_eq!(m.at(x, y), part.at(x, y), "{k}: {x},{y} of {c:?}, {s}"); } }
            }
        }
        assert!(SOFT.with(|s| s.borrow().iter().map(|k| k.m.d.len()).sum::<usize>()) <= Soft::ALL);
    }
    /// How long a small shadow takes, new and again
    #[test]
    #[ignore]
    fn speed_of_shadows() {
        let mut p = Path::default();
        p.oval(&Rect::new(3.3, 3.3, 25.3, 31.3), true);
        let f = p.flatten(&Matrix::ID, 0.2);
        let time = |what: &str, g: &dyn Fn()| { let mut best = f64::MAX; for _ in 0..30 { let t = std::time::Instant::now(); for _ in 0..100 { g(); } best = best.min(t.elapsed().as_nanos() as f64 / 1e5); } println!("{what}: {best:.2} us"); };
        for s in [1.5, 4.] { let e = (s * 3f32).ceil() as i32; time("new", &|| { std::hint::black_box(pad(&Mask::of(&f, false, &IRect::new(-20, -20, 60, 60)), e, s)); }); time("kept", &|| { std::hint::black_box(Soft::of(&f, false, e, s)); }); }
    }
    /// A quarter of a small shadow is enough for a big one.
    #[test]
    fn shadows() {
        for (w, h, rad, sigma) in [(90, 70, 8., 3.), (300, 200, 0., 6.5), (56, 56, 28., 4.), (31, 200, 12.5, 2.)] {
            let q = Shade::of(w, h, rad, sigma);
            let g = q.g;
            let mut p = Path::default();
            p.rrect(&Rect::new(0., 0., w as f32, h as f32), &[(rad, rad); 4], true);
            let all = Mask::of(&p.flatten(&Matrix::ID, 0.2), false, &IRect::new(0, 0, w, h));
            let mut d = vec![0; (w * h) as usize];
            for y in 0..h { for x in 0..w { d[(y * w + x) as usize] = all.at(x, y); } }
            let want = pad(&Mask { r: IRect::new(0, 0, w, h), d }, g, sigma);
            let mut line = vec![0; (w + 2 * g) as usize + 8];
            for y in -2..h + 2 * g + 2 {
                q.line(w + 2 * g, h + 2 * g, -4, y, &mut line);
                for (i, v) in line.iter().enumerate() { let e = want.at(i as i32 - 4 - g, y - g); assert!((*v as i32 - e as i32).abs() <= 2, "{w}x{h} at {i},{y}: {v} for {e}"); }
            }
        }
    }
    /// The shadow of a round button that grows until it fills the screen: it looks the same, and does not take a picture of a corner as large as the button would be.
    #[test]
    fn shadow_of_something_large() {
        let (w, h) = (400, 600);
        let draw = |s: f32, t: f32| {
            let mut n = Node::new("round");
            (n.l, n.t, n.r, n.b, n.elev, n.sx, n.sy, n.valid) = (150, 200, 250, 300, 6., s, t, true);
            n.outline = Outline::Round(IRect::new(0, 0, 100, 100), 50., 1.);
            let mut px = vec![!0u32; (w * h) as usize];
            let all = IRect::new(0, 0, w, h);
            let mut r = Ren::new(Target { p: px.as_mut_ptr() as *mut u8, w, h, stride: w as usize * 4, fmt: Fmt::Rgba }, all);
            r.concat(&Matrix::translate(0., 50. * (1. - s)));
            r.shadow(&n);
            px
        };
        for s in [1., 3., 15.9, 16.1, 40.] {
            SHADES.with(|s| s.borrow_mut().clear());
            let a = draw(s, s);
            let kept = SHADES.with(|s| s.borrow().iter().map(|k| k.d.len()).sum::<usize>());
            // from just inside of it to where nothing is left, straight down
            let l: Vec<u32> = (290..h as usize).map(|y| a[y * w as usize + 200] & 255).collect();
            assert!(l[..9].iter().all(|v| *v == 255) && l[11] < 235 && l[11..].windows(2).all(|v| v[0] <= v[1] + 1) && l[l.len() - 1] == 255 && kept < 1 << 20, "{s}: {kept} bytes, {l:?}");
        }
    }
    /// The shadow of a path follows it: with corners that are not the same, and with none at all.
    #[test]
    fn shadow_of_a_path() {
        let (w, h) = (300, 300);
        let draw = |o: Outline, turn: f32| {
            let mut n = Node::new("path");
            (n.l, n.t, n.r, n.b, n.elev, n.rot, n.valid, n.outline) = (100, 100, 200, 200, 8., turn, true, o);
            let mut px = vec![!0u32; (w * h) as usize];
            let mut r = Ren::new(Target { p: px.as_mut_ptr() as *mut u8, w, h, stride: w as usize * 4, fmt: Fmt::Rgba }, IRect::new(0, 0, w, h));
            r.shadow(&n);
            px.iter().map(|p| p & 255).collect::<Vec<u32>>()
        };
        let path = |rad: [f32; 4], cw: bool| { let mut p = Path::default(); p.rrect(&Rect::new(0., 0., 100., 100.), &rad.map(|r| (r, r)), cw); p };
        let of = |p: Path| Outline::Path(Rc::new(p), 1.);
        let at = |v: &[u32], x: i32, y: i32| v[(y * w + x) as usize];
        // a circle is a circle however it is said
        assert_eq!(path([50.; 4], true).corners(), Some([50.; 4]));
        let (a, b) = (draw(Outline::Round(IRect::new(0, 0, 100, 100), 50., 1.), 0.), draw(of(path([50.; 4], false)), 0.));
        assert!(a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) < 6) && at(&b, 101, 101) > 250);
        // round at the top only: like the round one there, and like the square one at the bottom
        assert_eq!(path([30., 30., 0., 0.], true).corners(), Some([30., 30., 0., 0.]));
        let (v, s, q) = (draw(of(path([30., 30., 0., 0.], true)), 0.), draw(Outline::Round(IRect::new(0, 0, 100, 100), 30., 1.), 0.), draw(Outline::Round(IRect::new(0, 0, 100, 100), 0., 1.), 0.));
        for x in 60..240 { for y in 60..240 { let e = if y < 150 { &s } else { &q }; assert!(at(&v, x, y).abs_diff(at(e, x, y)) < 6, "{x},{y}: {} for {}", at(&v, x, y), at(e, x, y)); } }
        // a corner cut off, also when it is turned by a right angle: nothing lies where the box would have been
        let mut p = Path::default();
        p.move_to(60., 0.); p.line_to(100., 0.); p.line_to(100., 100.); p.line_to(0., 100.); p.line_to(0., 60.); p.close();
        assert_eq!(p.corners(), None);
        let (u, t) = (draw(of(p.clone()), 0.), draw(of(p), -90.));
        assert!(at(&u, 104, 104) > 250 && at(&u, 203, 150) < 240 && at(&t, 104, 196) > 250 && at(&t, 203, 150) < 240, "{} {} {} {}", at(&u, 104, 104), at(&u, 203, 150), at(&t, 104, 196), at(&t, 203, 150));
    }
    /// Something that says how it looks with a path (Android 11 has no other way for corners of its own): a path that is a round rectangle after all casts the same shadow
    /// as one, and none of the others casts that of a box.
    #[test]
    fn shadow_of_a_round_path() {
        let draw = |o: Outline| {
            let mut n = Node::new("path");
            (n.l, n.t, n.r, n.b, n.elev, n.valid) = (20, 20, 120, 80, 8., true);
            n.outline = o;
            let mut px = vec![!0u32; 140 * 110];
            let all = IRect::new(0, 0, 140, 110);
            Ren::new(Target { p: px.as_mut_ptr() as *mut u8, w: 140, h: 110, stride: 140 * 4, fmt: Fmt::Rgba }, all).shadow(&n);
            px
        };
        let r = Rect::new(0., 0., 100., 60.);
        let path = |rad: [(f32, f32); 4], cw: bool| { let mut p = Path::default(); p.rrect(&r, &rad, cw); Outline::Path(Rc::new(p), 1.) };
        // (but for the points on its edge, where one of them is cut out with a mask)
        for (k, cw) in [(0., true), (16., true), (16., false), (30., true)] { let (a, b) = (draw(path([(k, k); 4], cw)), draw(Outline::Round(IRect::new(0, 0, 100, 60), k, 1.))); let far = a.iter().zip(&b).map(|(a, b)| ((a & 255) as i32 - (b & 255) as i32).abs()).max().unwrap(); assert!(far < 16, "{k}: {far}"); }
        let (a, b) = (draw(path([(30., 30.); 4], true)), draw(path([(30., 30.), (30., 30.), (30., 30.), (28., 28.)], true)));
        let at = |p: &Vec<u32>, x: usize, y: usize| (p[y * 140 + x] & 255) as i32;
        for (x, y) in [(22, 22), (117, 22), (117, 77), (70, 84), (15, 50)] { assert!((at(&a, x, y) - at(&b, x, y)).abs() < 14, "{x} {y}: {} {}", at(&a, x, y), at(&b, x, y)); }
    }
    /// Worked out for fewer points a soft shape looks as if it had been worked out for all, also in parts and somewhere else.
    #[test]
    fn soft_shapes() {
        let shape = |dx: f32| vec![(vec![(60.3 + dx, 20.), (160. + dx, 20.), (160. + dx, 110.5), (20. + dx, 110.5), (20. + dx, 60.)], true)];
        for s in [1., 4.3, 6.4, 11.8, 44.] {
            let (e, all) = ((s * 3f32).ceil() as i32, IRect::new(-200, -200, 400, 400));
            let (want, m, moved) = (pad(&Mask::of(&shape(0.), false, &all), e.max(3), s), vague(&shape(0.), false, &all, s), vague(&shape(7.), false, &all, s));
            let part = vague(&shape(0.), false, &IRect::new(33, 41, 91, 99), s);
            for y in -150..300 { for x in -150..330 {
                assert!(m.at(x, y).abs_diff(want.at(x, y)) <= 10, "{s}: {x},{y}: {} for {}", m.at(x, y), want.at(x, y));
                assert_eq!(m.at(x, y), moved.at(x + 7, y));
                if (33..91).contains(&x) && (41..99).contains(&y) { assert_eq!(m.at(x, y), part.at(x, y), "{s}: {x},{y}"); }
            } }
        }
    }
    /// A background that is hidden by another one and a hole beside it.
    #[test]
    fn hidden_backgrounds() {
        let (w, h) = (20, 6);
        let mut px = vec![7u32; (w * h) as usize];
        let all = IRect::new(0, 0, w, h);
        let mut r = Ren::new(Target { p: px.as_mut_ptr() as *mut u8, w, h, stride: w as usize * 4, fmt: Fmt::Rgba }, all).part(all, Some(0));
        r.color(0xffff_0000, SRC_OVER);
        r.color(0xff00_ff00, SRC_OVER);
        r.rect(&Rect::new(2., 1., 5., 3.), &Paint { color: 0xff00_00ff, ..Default::default() });
        r.settle();
        for y in 0..h { for x in 0..w { assert_eq!(px[(y * w + x) as usize], if (2..5).contains(&x) && (1..3).contains(&y) { 0xffff_0000 } else { 0xff00_ff00 }); } }
    }
}

impl IRect { pub fn by(&self, x: i32, y: i32) -> IRect { IRect::new(self.l + x, self.t + y, self.r + x, self.b + y) } }

impl Tape {
    /// It is about to be painted, by several at once: photos that are packed come back now, and videos are decoded. False: something in it can only be read by the thread that made it.
    pub fn ready(&self) -> bool {
        for m in self.masks.iter().flatten() { touch(&m.m.d); touch(&m.full); }
        let ink = |i: &Ink| if let Ink::Shade(s, ..) = i { touch(&s.lut); };
        self.cmds.iter().all(|c| match &c.what {
            What::Stamp(m, ..) if { touch(&m.d); false } => true,
            What::Fill(_, _, _, i, _) | What::Stamp(_, _, _, i, _) | What::Shade(i, _) if { ink(i); false } => true,
            What::Cover(b, ..) => { b.need(0, b.h); true }
            What::Cast(q) => { for t in &q.two { for k in &t.0 { touch(&k.d); } } if let Some(e) = &q.edge { touch(&e.d); } if let Some(k) = &q.cut { touch(&k.m.d); touch(&k.full); } true }
            // (a photo that can be drawn from what is packed stays so: each of them looks for the lines of its own strip)
            What::Fill(_, _, _, Ink::Shade(s, inv, p, _), _) | What::Shade(Ink::Shade(s, inv, p, _), _) => s.shared() && { s.ahead(inv, &c.r.by(-c.o.0, -c.o.1), p.flags & F_FILTER != 0); true },
            What::Stamp(_, _, _, Ink::Shade(s, inv, ..), _) => s.shared() && { s.back(inv, &c.r.by(-c.o.0, -c.o.1)); true },
            _ => true,
        })
    }
    /// Commands, and bytes that they take
    pub fn count(&self) -> (usize, usize) { (self.cmds.len(), self.cmds.len() * std::mem::size_of::<Cmd>() + self.cmds.iter().map(|c| match &c.what { What::Fill(l, ..) => l.iter().map(|l| 32 + l.0.len() * 8).sum(), What::Cast(_) => std::mem::size_of::<Cast>(), _ => 0 }).sum::<usize>()) }
}
