// Parts follow Android (Apache-2.0), see NOTICE
//! Animations that run without Java: RenderNodeAnimator, vector drawables and
//! the interpolators both use.
use super::graphics::*;
use super::os::Cb;
use crate::gfx::canvas::*;
use crate::gfx::geom::*;
use crate::gfx::paint::*;
use crate::heap::*;
use crate::vm::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Reference counted native object behind a VirtualRefBasePtr.
struct Vrb { magic: u32, n: u32, o: Box<dyn std::any::Any> }
const VRB: u32 = 0x5662_4250;
pub fn vh<T: 'static>(v: T) -> u64 { crate::handle(Vrb { magic: VRB, n: 0, o: Box::new(v) }) }
pub fn vr<T: 'static>(h: i64) -> Option<&'static mut T> { if h == 0 { return None; } unsafe { &mut *(h as usize as *mut Vrb) }.o.downcast_mut() }

pub enum Interp { Linear, AccelDecel, Accel(f32), Anticipate(f32), AnticipateOvershoot(f32), Bounce, Cycle(f32), Decel(f32), Overshoot(f32), Path(Vec<f32>, Vec<f32>), Lut(Vec<f32>) }
impl Interp {
    pub fn at(&self, t: f32) -> f32 {
        use std::f32::consts::PI;
        match self {
            Interp::Linear => t,
            Interp::AccelDecel => ((t + 1.) * PI).cos() / 2. + 0.5,
            Interp::Accel(f) => if *f == 1. { t * t } else { t.powf(2. * f) },
            Interp::Anticipate(k) => t * t * ((k + 1.) * t - k),
            Interp::AnticipateOvershoot(k) => { let a = |t: f32| t * t * ((k + 1.) * t - k); let o = |t: f32| t * t * ((k + 1.) * t + k); if t < 0.5 { 0.5 * a(t * 2.) } else { 0.5 * (o(t * 2. - 2.) + 2.) } }
            Interp::Bounce => { let b = |t: f32| t * t * 8.; let t = t * 1.1226; if t < 0.3535 { b(t) } else if t < 0.7408 { b(t - 0.54719) + 0.7 } else if t < 0.9644 { b(t - 0.8526) + 0.9 } else { b(t - 1.0435) + 0.95 } }
            Interp::Cycle(c) => (2. * c * PI * t).sin(),
            Interp::Decel(f) => if *f == 1. { 1. - (1. - t) * (1. - t) } else { 1. - (1. - t).powf(2. * f) },
            Interp::Overshoot(k) => { let t = t - 1.; t * t * ((k + 1.) * t + k) + 1. }
            Interp::Path(x, y) => { if t <= 0. { return 0.; } if t >= 1. { return 1.; } let i = x.partition_point(|v| *v <= t).clamp(1, x.len() - 1); let d = x[i] - x[i - 1]; if d == 0. { y[i - 1] } else { y[i - 1] + (t - x[i - 1]) / d * (y[i] - y[i - 1]) } }
            Interp::Lut(v) => { if v.is_empty() { return t; } if t >= 1. { return v[v.len() - 1]; } let p = t.max(0.) * (v.len() - 1) as f32; let i = p as usize; v[i] + (v[(i + 1).min(v.len() - 1)] - v[i]) * (p - i as f32) }
        }
    }
}

// ---- RenderNodeAnimator ----
enum Tgt { None, Node(Option<Rc<RefCell<Node>>>, i32), Float(Rc<Cell<f32>>), Paint(Rc<RefCell<Paint>>, i32), Reveal(Option<Rc<RefCell<Node>>>, f32, f32) }
struct Ra { t: Tgt, from: Option<f32>, to: f32, dur: u64, delay: u64, it: Interp, start: Option<u64>, lis: u32, done: bool, running: bool, jump: bool }
type RaRc = Rc<RefCell<Ra>>;
impl Ra {
    fn new(t: Tgt, to: f32) -> u64 { vh::<RaRc>(Rc::new(RefCell::new(Ra { t, from: None, to, dur: 300, delay: 0, it: Interp::AccelDecel, start: None, lis: 0, done: false, running: false, jump: false }))) }
    fn get(&self) -> f32 {
        match &self.t {
            Tgt::Node(Some(n), p) => { let n = n.borrow(); match p { 0 => n.tx, 1 => n.ty, 2 => n.tz, 3 => n.sx, 4 => n.sy, 5 => n.rot, 6 => n.rx, 7 => n.ry, 8 => n.l as f32 + n.tx, 9 => n.t as f32 + n.ty, 10 => n.elev + n.tz, _ => n.alpha } }
            Tgt::Float(f) => f.get(),
            Tgt::Paint(p, k) => { let p = p.borrow(); if *k == 0 { p.width } else { (p.color >> 24) as f32 } }
            _ => 0.,
        }
    }
    fn set(&self, v: f32) {
        match &self.t {
            Tgt::Node(Some(n), p) => { let mut n = n.borrow_mut(); match p { 0 => n.tx = v, 1 => n.ty = v, 2 => n.tz = v, 3 => n.sx = v, 4 => n.sy = v, 5 => n.rot = v, 6 => n.rx = v, 7 => n.ry = v, 8 => n.tx = v - n.l as f32, 9 => n.ty = v - n.t as f32, 10 => n.tz = v - n.elev, _ => n.alpha = v } }
            Tgt::Float(f) => f.set(v),
            Tgt::Paint(p, k) => { let mut p = p.borrow_mut(); if *k == 0 { p.width = v } else { p.color = p.color & 0xff_ffff | (v.clamp(0., 255.) as u32) << 24 } }
            Tgt::Reveal(Some(n), x, y) => n.borrow_mut().reveal = Some((*x, *y, v)),
            _ => {}
        }
    }
    fn finish(&self) { if let Tgt::Reveal(Some(n), ..) = &self.t { n.borrow_mut().reveal = None; } }
}

// ---- vector drawables ----
pub struct PathData { cmds: Vec<(u8, Vec<f32>)>, path: Path }
impl PathData {
    pub fn parse(s: &str) -> PathData { let c = Path::commands(s); let path = Path::of_commands(&c); PathData { cmds: c, path } }
    fn same(&self, o: &PathData) -> bool { self.cmds.len() == o.cmds.len() && self.cmds.iter().zip(&o.cmds).all(|(a, b)| a.0 == b.0 && a.1.len() == b.1.len()) }
    fn mix(a: &PathData, b: &PathData, t: f32) -> PathData {
        if !a.same(b) { return if t < 0.5 { a.copy() } else { b.copy() }; }
        let c: Vec<(u8, Vec<f32>)> = a.cmds.iter().zip(&b.cmds).map(|(x, y)| (x.0, x.1.iter().zip(&y.1).map(|(p, q)| p + (q - p) * t).collect())).collect();
        let path = Path::of_commands(&c);
        PathData { cmds: c, path }
    }
    fn copy(&self) -> PathData { PathData { cmds: self.cmds.clone(), path: self.path.clone() } }
}
enum VKind { Group([f32; 7], Vec<*mut VNode>), Clip, Full(Box<Full>) }
#[derive(Clone)]
struct Full { sw: f32, sc: u32, sa: f32, fc: u32, fa: f32, t0: f32, t1: f32, to: f32, cap: i32, join: i32, miter: f32, eo: i32, fg: Option<Rc<Shader>>, sg: Option<Rc<Shader>> }
pub struct VNode { k: VKind, path: Rc<Path>, pd: Option<PathData> }
impl Drop for VNode { fn drop(&mut self) { if let VKind::Group(_, c) = &self.k { for p in c { unsafe { drop(Box::from_raw(*p)) } } } } }
pub struct VTree { root: *mut VNode, vw: f32, vh: f32, alpha: f32, aa: bool, ver: u32, /* the compositor has come by since `Anims::moving` asked */ seen: std::cell::Cell<bool> }
impl Drop for VTree { fn drop(&mut self) { unsafe { drop(Box::from_raw(self.root)) } } }
fn vn(h: i64) -> &'static mut VNode { unsafe { &mut *(h as usize as *mut VNode) } }
fn gp(h: i64) -> &'static mut [f32; 7] { match &mut vn(h).k { VKind::Group(p, _) => p, _ => panic!("not a group") } }
fn fp(h: i64) -> &'static mut Full { match &mut vn(h).k { VKind::Full(f) => f, _ => panic!("not a path") } }
fn node_of(k: VKind) -> u64 { crate::handle(VNode { k, path: Rc::new(Path::default()), pd: None }) }
fn setf(f: &mut Full, p: i32, v: f32) { match p { 0 => f.sw = v, 2 => f.sa = v, 4 => f.fa = v, 5 => f.t0 = v, 6 => f.t1 = v, 7 => f.to = v, _ => {} } }

struct VdOp { t: Rc<RefCell<VTree>>, b: IRect, f: Option<Rc<Filter>>, mir: bool }
impl Draw for VdOp {
    // (whoever puts a picture together asks this of everything that is in a window)
    fn ver(&self) -> u32 { let t = self.t.borrow(); t.seen.set(true); t.ver }
    fn key(&self) -> u64 { let b = &self.b; crate::gfx::damage::key(&[Rc::as_ptr(&self.t) as *const u8 as u64, (b.l as u32 as u64) << 32 | b.t as u32 as u64, (b.r as u32 as u64) << 32 | b.b as u32 as u64, self.mir as u64], self.f.as_deref()) }
    fn reach(&self) -> Option<Rect> { Some(self.b.f()) }
    fn draw(&self, r: &mut Ren) {
        let t = self.t.borrow();
        if t.vw <= 0. || t.vh <= 0. || t.alpha <= 0. { return; }
        let (w, h) = (self.b.w() as f32, self.b.h() as f32);
        r.op(&Op::Save);
        r.op(&Op::Translate(self.b.l as f32, self.b.t as f32));
        if self.mir { r.op(&Op::Translate(w, 0.)); r.op(&Op::Scale(-1., 1.)); }
        r.op(&Op::ClipRect(Rect::new(0., 0., w, h), 1));
        let many = { fn n(v: *mut VNode) -> usize { match unsafe { &(*v).k } { VKind::Group(_, c) => c.iter().map(|x| n(*x)).sum(), VKind::Full(f) => (f.sc >> 24 != 0) as usize + (f.fc >> 24 != 0) as usize, _ => 0 } } n(t.root) > 1 };
        let layer = t.alpha < 1. && many;
        if layer { r.op(&Op::Layer(Some(Rect::new(0., 0., w, h)), (t.alpha * 255. + 0.5) as u8, None)); }
        r.op(&Op::Scale(w / t.vw, h / t.vh));
        draw_node(t.root, r, if layer { 1. } else { t.alpha }, t.aa, &self.f);
        if layer { r.op(&Op::Restore); }
        r.op(&Op::Restore);
    }
}
fn draw_node(n: *mut VNode, r: &mut Ren, alpha: f32, aa: bool, filter: &Option<Rc<Filter>>) {
    let n = unsafe { &*n };
    match &n.k {
        VKind::Group(p, ch) => {
            let id = *p == [0., 0., 0., 1., 1., 0., 0.];
            let clips = ch.iter().any(|c| matches!(unsafe { &(**c).k }, VKind::Clip));
            if !id || clips { r.op(&Op::Save); }
            if !id { r.op(&Op::Concat(Box::new(Matrix::translate(p[5] + p[1], p[6] + p[2]).mul(&Matrix::rotate(p[0])).mul(&Matrix::scale(p[3], p[4])).mul(&Matrix::translate(-p[1], -p[2]))))); }
            for c in ch { draw_node(*c, r, alpha, aa, filter); }
            if !id || clips { r.op(&Op::Restore); }
        }
        VKind::Clip => r.op(&Op::ClipPath(n.path.clone(), 1)),
        VKind::Full(f) => {
            let mut trimmed;
            let mut path: &Path = &n.path;
            if f.t0 != 0. || f.t1 != 1. {
                if f.t0 == f.t1 { return; }
                trimmed = Path::default();
                if let Some(c) = n.path.measure(false).first() {
                    let len = c.total();
                    let (s, e) = (len * (f.t0 + f.to).rem_euclid(1.), len * { let v = f.t1 + f.to; if v == 1. { 1. } else { v.rem_euclid(1.) } });
                    if s > e { c.segment(s, len, &mut trimmed, true); if e > 0. { c.segment(0., e, &mut trimmed, true); } } else { c.segment(s, e, &mut trimmed, true); }
                }
                path = &trimmed;
            }
            let al = |c: u32, a: f32| (c & 0xff_ffff) | (((c >> 24) as f32 * a * alpha + 0.5) as u32) << 24;
            let base = Paint { flags: aa as u32, filter: filter.clone(), ..Default::default() };
            if f.fc >> 24 != 0 || f.fg.is_some() {
                let mut q;
                let p2 = if path.even_odd != (f.eo == 1) { q = path.clone(); q.even_odd = f.eo == 1; &q } else { path };
                let c = if f.fg.is_some() { al(0xff00_0000, f.fa) } else { al(f.fc, f.fa) };
                r.path(p2, &Paint { color: c, shader: f.fg.clone(), ..base.clone() });
            }
            if (f.sc >> 24 != 0 || f.sg.is_some()) && f.sw > 0. {
                let c = if f.sg.is_some() { al(0xff00_0000, f.sa) } else { al(f.sc, f.sa) };
                r.path(path, &Paint { color: c, shader: f.sg.clone(), style: 1, width: f.sw, cap: f.cap as u8, join: f.join as u8, miter: f.miter, ..base });
            }
        }
    }
}

enum Hold { Group(i64, i32, f32, f32), Path(i64, i32, f32, f32), Color(i64, i32, u32, u32), Data(i64, PathData, PathData), Alpha(Rc<RefCell<VTree>>, f32, f32) }
struct Pvh { h: Hold, fd: Vec<f32>, id: Vec<u32> }
struct Va { p: Pvh, it: Interp, delay: u64, dur: u64, rep: i32, mode: i32 }
pub struct VSet { a: Vec<Va>, tree: Option<Rc<RefCell<VTree>>>, start: Option<u64>, rev: bool, lis: u32, id: i32, running: bool, total: u64, /* somebody has ended it */ jump: bool }
type VsRc = Rc<RefCell<VSet>>;
fn mixc(a: u32, b: u32, t: f32) -> u32 {
    // same colour maths as ArgbEvaluator
    let g = |c: u32, s: u32| (c >> s & 255) as f32 / 255.;
    let l = |s: u32| { let (x, y) = (g(a, s).powf(2.2), g(b, s).powf(2.2)); ((x + (y - x) * t).max(0.).powf(1. / 2.2) * 255. + 0.5) as u32 };
    let al = ((g(a, 24) + (g(b, 24) - g(a, 24)) * t) * 255. + 0.5) as u32;
    al.min(255) << 24 | l(16).min(255) << 16 | l(8).min(255) << 8 | l(0).min(255)
}
impl Va {
    fn apply(&mut self, t: f32) {
        let f = self.it.at(t);
        let lut = |v: &Vec<f32>, a: f32, b: f32| if v.is_empty() { a + (b - a) * f } else { let p = (f.clamp(0., 1.)) * (v.len() - 1) as f32; let i = p as usize; v[i] + (v[(i + 1).min(v.len() - 1)] - v[i]) * (p - i as f32) };
        match &self.p.h {
            Hold::Group(n, p, a, b) => gp(*n)[*p as usize] = lut(&self.p.fd, *a, *b),
            Hold::Path(n, p, a, b) => setf(fp(*n), *p, lut(&self.p.fd, *a, *b)),
            Hold::Color(n, p, a, b) => { let c = if self.p.id.is_empty() { mixc(*a, *b, f) } else { let v = &self.p.id; let q = f.clamp(0., 1.) * (v.len() - 1) as f32; let i = q as usize; mixc(v[i], v[(i + 1).min(v.len() - 1)], q - i as f32) }; let q = fp(*n); if *p == 1 { q.sc = c } else { q.fc = c } }
            Hold::Data(n, a, b) => { let d = PathData::mix(a, b, f); let v = vn(*n); v.path = Rc::new(d.path.clone()); v.pd = Some(d); }
            Hold::Alpha(t, a, b) => t.borrow_mut().alpha = lut(&self.p.fd, *a, *b),
        }
    }
}
impl VSet {
    /// Returns true when everything has finished.
    fn step(&mut self, t: u64) -> bool {
        let mut done = true;
        let jump = self.jump;
        let t = if self.rev { if t >= self.total { 0 } else { done = false; self.total - t } } else { t };
        for a in self.a.iter_mut() {
            if t < a.delay { if !self.rev { done = false; } else { a.apply(0.); } continue; }
            let l = t - a.delay;
            let d = a.dur.max(1);
            let mut k = l / d;
            let mut f = (l % d) as f32 / d as f32;
            // (what would go on for ever ends where it ends the first time)
            let rep = if jump { a.rep.max(0) } else { a.rep };
            if rep >= 0 && k > rep as u64 { k = rep as u64; f = 1.; } else if !self.rev { done = false; }
            if a.mode == 2 && k % 2 == 1 { f = 1. - f; }
            a.apply(f);
        }
        if let Some(t) = &self.tree { let mut t = t.borrow_mut(); t.ver = t.ver.wrapping_add(1); }
        done
    }
}

#[derive(Default)]
pub struct Anims { ra: Vec<RaRc>, vs: Vec<VsRc> }
impl Anims {
    pub fn active(&self) -> bool { !self.ra.is_empty() || !self.vs.is_empty() }
    /// Is there something that the next picture has to go on with? A sign that turns for ever and was in no window of the last picture (an app starts it, and then takes
    /// its view away) hears no beat until it is in one, as on a phone. It loses nothing by that: where it is depends on the time.
    pub fn moving(&self) -> bool {
        let mut m = !self.ra.is_empty();
        for v in &self.vs { let v = v.borrow(); let seen = v.tree.as_ref().map_or(true, |t| t.borrow().seen.take()); m |= seen || v.rev || !v.a.iter().any(|a| a.rep < 0); }
        m
    }
}

/// Advance everything to `now`. Returns true if something moved.
pub fn tick(vm: &mut Vm, now: u64) -> bool {
    if !vm.ext.fw.anims.active() { return false; }
    let main = vm.ext.fw.main_looper;
    let mut calls = vec![];
    let ra = std::mem::take(&mut vm.ext.fw.anims.ra);
    let mut keep = vec![];
    for a in ra {
        let mut b = a.borrow_mut();
        if b.start.is_none() { b.start = Some(now); if b.from.is_none() { b.from = Some(b.get()); } }
        let el = now.saturating_sub(b.start.unwrap());
        let fin = b.jump || el >= b.delay + b.dur;
        if fin { let v = b.to; b.set(v); b.finish(); b.done = true; b.running = false; if b.lis != 0 { calls.push(Cb::Call(b.lis, "Landroid/graphics/animation/RenderNodeAnimator;", "callOnFinished(Landroid/graphics/animation/RenderNodeAnimator;)V", vec![])); b.lis = 0; } }
        else { if el >= b.delay { let f = b.it.at((el - b.delay) as f32 / b.dur.max(1) as f32); let s = b.from.unwrap(); b.set(s + (b.to - s) * f); } drop(b); keep.push(a); }
    }
    vm.ext.fw.anims.ra.extend(keep);
    let vs = std::mem::take(&mut vm.ext.fw.anims.vs);
    let mut keep = vec![];
    for a in vs {
        let mut b = a.borrow_mut();
        if !b.running { continue; }
        if b.start.is_none() { b.start = Some(now); }
        let el = if b.jump { b.total + 1 } else { now - b.start.unwrap().min(now) };
        if b.step(el) { b.running = false; if b.lis != 0 { calls.push(Cb::Call(b.lis, "Landroid/graphics/drawable/AnimatedVectorDrawable$VectorDrawableAnimatorRT;", "callOnFinished(Landroid/graphics/drawable/AnimatedVectorDrawable$VectorDrawableAnimatorRT;I)V", vec![b.id as u32])); b.lis = 0; } }
        else { drop(b); keep.push(a); }
    }
    vm.ext.fw.anims.vs.extend(keep);
    if !calls.is_empty() { vm.ext.fw.loopers[main as usize].cbs.extend(calls); super::os::wake_looper(vm, main); }
    true
}

pub fn register(n: &mut Nats) {
    n.class("Lcom/android/internal/util/VirtualRefBasePtr;");
    n.n("nIncStrong", |vm, a| { if a.j(0) != 0 { unsafe { if !vm.ext.files.fs.mapped(a.j(0) as u64, 32) || (*(a.j(0) as usize as *const Vrb)).magic != VRB { let s = vm.stack(); vm.log(6, "fw", &format!("nIncStrong of something else, {:x}{s}", a.j(0))); return Ok(0); } (*(a.j(0) as usize as *mut Vrb)).n += 1; } } Ok(0) });
    n.n("nDecStrong", |vm, a| { if a.j(0) != 0 { let p = a.j(0) as usize as *mut Vrb; unsafe { if !vm.ext.files.fs.mapped(a.j(0) as u64, 32) || (*p).magic != VRB { return Ok(0); } if (*p).n <= 1 { drop(Box::from_raw(p)); } else { (*p).n -= 1; } } } Ok(0) });

    n.class("Landroid/graphics/animation/NativeInterpolatorFactory;");
    n.n("createLinearInterpolator", |_, _| Ok(crate::handle(Interp::Linear)));
    n.n("createAccelerateDecelerateInterpolator", |_, _| Ok(crate::handle(Interp::AccelDecel)));
    n.n("createAccelerateInterpolator", |_, a| Ok(crate::handle(Interp::Accel(a.f(0)))));
    n.n("createAnticipateInterpolator", |_, a| Ok(crate::handle(Interp::Anticipate(a.f(0)))));
    n.n("createAnticipateOvershootInterpolator", |_, a| Ok(crate::handle(Interp::AnticipateOvershoot(a.f(0)))));
    n.n("createBounceInterpolator", |_, _| Ok(crate::handle(Interp::Bounce)));
    n.n("createCycleInterpolator", |_, a| Ok(crate::handle(Interp::Cycle(a.f(0)))));
    n.n("createDecelerateInterpolator", |_, a| Ok(crate::handle(Interp::Decel(a.f(0)))));
    n.n("createOvershootInterpolator", |_, a| Ok(crate::handle(Interp::Overshoot(a.f(0)))));
    fn fa(vm: &Vm, r: Ref) -> Vec<f32> { (0..vm.heap.len(r)).map(|i| f32::from_bits(vm.heap.r32(r, 8 + i * 4))).collect() }
    n.n("createPathInterpolator", |vm, a| Ok(crate::handle(Interp::Path(fa(vm, a.r(0)), fa(vm, a.r(1))))));
    n.n("createLutInterpolator", |vm, a| Ok(crate::handle(Interp::Lut(fa(vm, a.r(0))))));

    n.class("Landroid/graphics/animation/RenderNodeAnimator;");
    fn ra(h: i64) -> std::cell::RefMut<'static, Ra> { vr::<RaRc>(h).unwrap().borrow_mut() }
    n.n("nCreateAnimator", |_, a| Ok(Ra::new(Tgt::Node(None, a.i(0)), a.f(1))));
    n.n("nCreateCanvasPropertyFloatAnimator", |_, a| Ok(Ra::new(Tgt::Float(vr::<Rc<Cell<f32>>>(a.j(0)).unwrap().clone()), a.f(2))));
    n.n("nCreateCanvasPropertyPaintAnimator", |_, a| Ok(Ra::new(Tgt::Paint(vr::<Rc<RefCell<Paint>>>(a.j(0)).unwrap().clone(), a.i(2)), a.f(3))));
    n.n("nCreateRevealAnimator", |_, a| { let h = Ra::new(Tgt::Reveal(None, a.i(0) as f32, a.i(1) as f32), a.f(3)); ra(h as i64).from = Some(a.f(2)); Ok(h) });
    n.n("nSetStartValue", |_, a| { ra(a.j(0)).from = Some(a.f(2)); Ok(0) });
    n.n("nSetDuration", |_, a| { ra(a.j(0)).dur = a.j(2) as u64 * 1_000_000; Ok(0) });
    n.n("nGetDuration", |_, a| Ok(ra(a.j(0)).dur / 1_000_000));
    n.n("nSetStartDelay", |_, a| { ra(a.j(0)).delay = a.j(2) as u64 * 1_000_000; Ok(0) });
    n.n("nSetInterpolator", |_, a| { if a.j(2) != 0 { ra(a.j(0)).it = *unsafe { Box::from_raw(a.j(2) as usize as *mut Interp) }; } Ok(0) });
    n.n("nSetAllowRunningAsync", |_, _| Ok(0));
    n.n("nSetListener", |vm, a| { let g = vm.global(a.r(2)); ra(a.j(0)).lis = g; Ok(0) });
    n.n("nStart", |vm, a| { let r = vr::<RaRc>(a.j(0)).unwrap().clone(); if !r.borrow().running { r.borrow_mut().running = true; vm.ext.fw.anims.ra.push(r); super::view::rt_schedule(vm); } Ok(0) });
    n.n("nEnd", |vm, a| { let r = vr::<RaRc>(a.j(0)).unwrap().clone(); let run = r.borrow().running; if r.borrow().done { return Ok(0); } r.borrow_mut().jump = true; if !run { r.borrow_mut().running = true; vm.ext.fw.anims.ra.push(r); } super::view::rt_schedule(vm); Ok(0) });
    n.class("Landroid/graphics/RenderNode;");
    n.n("nAddAnimator", |_, a| { let nd = node(a.j(0)).clone(); if let Some(r) = vr::<RaRc>(a.j(2)) { match &mut r.borrow_mut().t { Tgt::Node(n, _) | Tgt::Reveal(n, ..) => *n = Some(nd), _ => {} } } Ok(0) });
    n.n("nEndAllAnimators", |vm, a| { let nd = node(a.j(0)); let mut any = false; for r in &vm.ext.fw.anims.ra { let mut b = r.borrow_mut(); let hit = match &b.t { Tgt::Node(Some(n), _) | Tgt::Reveal(Some(n), ..) => Rc::ptr_eq(n, nd), _ => false }; if hit { b.jump = true; any = true; } } if any { super::view::rt_schedule(vm); } Ok(0) });
    n.class("Landroid/graphics/CanvasProperty;");
    n.n("nCreateFloat", |_, a| Ok(vh(Rc::new(Cell::new(a.f(0))))));
    n.n("nCreatePaint", |_, a| Ok(vh(Rc::new(RefCell::new(pt(a.j(0)).p.clone())))));
    n.class("Landroid/graphics/RecordingCanvas;");
    struct Live { f: Vec<Rc<Cell<f32>>>, p: Rc<RefCell<Paint>> }
    impl Draw for Live {
        fn ver(&self) -> u32 { let mut h = 17u32; for f in &self.f { h = h.wrapping_mul(31).wrapping_add(f.get().to_bits()); } let p = self.p.borrow(); h.wrapping_mul(31).wrapping_add(p.color).wrapping_mul(31).wrapping_add(p.width.to_bits()) }
        fn key(&self) -> u64 { let v: Vec<u64> = self.f.iter().map(|f| Rc::as_ptr(f) as *const u8 as u64).chain([Rc::as_ptr(&self.p) as *const u8 as u64]).collect(); crate::gfx::damage::key(&v, None) }
        fn draw(&self, r: &mut Ren) {
            let p = self.p.borrow();
            let f = |i: usize| self.f[i].get();
            let mut q = Path::default();
            if self.f.len() == 3 { if f(2) <= 0. { return; } q.oval(&Rect::new(f(0) - f(2), f(1) - f(2), f(0) + f(2), f(1) + f(2)), true); } else { q.rrect(&Rect::new(f(0), f(1), f(2), f(3)), &[(f(4), f(5)); 4], true); }
            r.path(&q, &p);
        }
    }
    n.n("nDrawCircle(JJJJJ)V", |_, a| { let f = (1..4).map(|i| vr::<Rc<Cell<f32>>>(a.j(i * 2)).unwrap().clone()).collect(); let p = vr::<Rc<RefCell<Paint>>>(a.j(8)).unwrap().clone(); cv(a.j(0)).emit(Op::Custom(Rc::new(Live { f, p }))); Ok(0) });
    n.n("nDrawRoundRect(JJJJJJJJ)V", |_, a| { let f = (1..7).map(|i| vr::<Rc<Cell<f32>>>(a.j(i * 2)).unwrap().clone()).collect(); let p = vr::<Rc<RefCell<Paint>>>(a.j(14)).unwrap().clone(); cv(a.j(0)).emit(Op::Custom(Rc::new(Live { f, p }))); Ok(0) });

    // ---- PathParser ----
    n.class("Landroid/util/PathParser;");
    fn pd(h: i64) -> &'static mut PathData { unsafe { &mut *(h as usize as *mut PathData) } }
    n.n("nParseStringForPath", |vm, a| { let s = vm.str_get(a.r(2)); *path(a.j(0)) = Path::parse(&s); Ok(0) });
    n.n("nCreatePathDataFromString", |vm, a| { let s = vm.str_get(a.r(0)); Ok(crate::handle(PathData::parse(&s))) });
    n.n("nCreateEmptyPathData", |_, _| Ok(crate::handle(PathData::parse(""))));
    n.n("nCreatePathData", |_, a| Ok(crate::handle(pd(a.j(0)).copy())));
    n.n("nFinalize", |_, a| { unsafe { drop(Box::from_raw(pd(a.j(0)))) } Ok(0) });
    n.n("nCanMorph", |_, a| Ok(pd(a.j(0)).same(pd(a.j(2))) as u64));
    n.n("nInterpolatePathData", |_, a| { let (x, y) = (pd(a.j(2)), pd(a.j(4))); if !x.same(y) { return Ok(0); } *pd(a.j(0)) = PathData::mix(x, y, a.f(6)); Ok(1) });
    n.n("nSetPathData", |_, a| { *pd(a.j(0)) = pd(a.j(2)).copy(); Ok(0) });
    n.n("nCreatePathFromPathData", |_, a| { *path(a.j(0)) = pd(a.j(2)).path.clone(); Ok(0) });

    // ---- VectorDrawable ----
    n.class("Landroid/graphics/drawable/VectorDrawable;");
    fn tree(h: i64) -> &'static Rc<RefCell<VTree>> { vr(h).unwrap() }
    n.n("nCreateTree", |_, a| Ok(vh(Rc::new(RefCell::new(VTree { root: vn(a.j(0)), vw: 0., vh: 0., alpha: 1., aa: true, ver: 0, seen: Default::default() })))));
    n.n("nCreateTreeFromCopy", |_, a| { let t = tree(a.j(0)).borrow(); Ok(vh(Rc::new(RefCell::new(VTree { root: vn(a.j(2)), vw: t.vw, vh: t.vh, alpha: t.alpha, aa: t.aa, ver: 0, seen: Default::default() })))) });
    n.n("nSetRendererViewportSize", |_, a| { let mut t = tree(a.j(0)).borrow_mut(); t.vw = a.f(2); t.vh = a.f(3); Ok(0) });
    n.n("nSetRootAlpha", |_, a| { let mut t = tree(a.j(0)).borrow_mut(); let c = t.alpha != a.f(2); t.alpha = a.f(2); t.ver += c as u32; Ok(c as u64) });
    n.n("nGetRootAlpha", |_, a| Ok(tree(a.j(0)).borrow().alpha.to_bits() as u64));
    n.n("nSetAntiAlias", |_, a| { tree(a.j(0)).borrow_mut().aa = a.z(2); Ok(0) });
    n.n("nSetAllowCaching", |_, _| Ok(0));
    n.n("nSetName", |_, _| Ok(0));
    n.n("nDraw", |vm, a| {
        let b = recti(vm, a.r(6));
        let f = flt(a.j(4));
        cv(a.j(2)).emit(Op::Custom(Rc::new(VdOp { t: tree(a.j(0)).clone(), b, f, mir: a.z(7) })));
        Ok(1)
    });
    n.n("nCreateGroup()J", |_, _| Ok(node_of(VKind::Group([0., 0., 0., 1., 1., 0., 0.], vec![]))));
    n.n("nCreateGroup(J)J", |_, a| Ok(node_of(VKind::Group(*gp(a.j(0)), vec![]))));
    n.n("nCreateClipPath()J", |_, _| Ok(node_of(VKind::Clip)));
    n.n("nCreateClipPath(J)J", |_, a| { let s = vn(a.j(0)); let h = node_of(VKind::Clip); let d = vn(h as i64); d.path = s.path.clone(); d.pd = s.pd.as_ref().map(|p| p.copy()); Ok(h) });
    n.n("nCreateFullPath()J", |_, _| Ok(node_of(VKind::Full(Box::new(Full { sw: 0., sc: 0, sa: 1., fc: 0, fa: 1., t0: 0., t1: 1., to: 0., cap: 0, join: 0, miter: 4., eo: 0, fg: None, sg: None })))));
    n.n("nCreateFullPath(J)J", |_, a| { let s = vn(a.j(0)); let h = node_of(VKind::Full(Box::new(fp(a.j(0)).clone()))); let d = vn(h as i64); d.path = s.path.clone(); d.pd = s.pd.as_ref().map(|p| p.copy()); Ok(h) });
    n.n("nAddChild", |_, a| { let c = vn(a.j(2)) as *mut VNode; if let VKind::Group(_, v) = &mut vn(a.j(0)).k { v.push(c); } Ok(0) });
    n.n("nSetPathString", |vm, a| { let s = vm.str_get(a.r(2)); let d = PathData::parse(&s); let v = vn(a.j(0)); v.path = Rc::new(d.path); v.pd = None; Ok(0) });
    n.n("nSetPathData", |_, a| { let d = unsafe { &*(a.j(2) as usize as *const PathData) }; vn(a.j(0)).path = Rc::new(d.path.clone()); Ok(0) });
    n.n("nGetGroupProperties", |vm, a| { for (i, v) in gp(a.j(0)).iter().enumerate() { vm.heap.w32(a.r(2), 8 + i as u32 * 4, v.to_bits()); } Ok(1) });
    n.n("nUpdateGroupProperties", |_, a| { *gp(a.j(0)) = [a.f(2), a.f(3), a.f(4), a.f(5), a.f(6), a.f(7), a.f(8)]; Ok(0) });
    n.n("nGetFullPathProperties", |vm, a| { let f = fp(a.j(0)); let v = [f.sw.to_bits(), f.sc, f.sa.to_bits(), f.fc, f.fa.to_bits(), f.t0.to_bits(), f.t1.to_bits(), f.to.to_bits(), f.cap as u32, f.join as u32, f.miter.to_bits(), f.eo as u32]; for (i, x) in v.iter().enumerate() { vm.heap.w32(a.r(2), 8 + i as u32 * 4, *x); } Ok(1) });
    n.n("nUpdateFullPathProperties", |_, a| { let f = fp(a.j(0)); f.sw = a.f(2); f.sc = a.u(3); f.sa = a.f(4); f.fc = a.u(5); f.fa = a.f(6); f.t0 = a.f(7); f.t1 = a.f(8); f.to = a.f(9); f.miter = a.f(10); f.cap = a.i(11); f.join = a.i(12); f.eo = a.i(13); Ok(0) });
    fn sh(h: i64) -> Option<Rc<Shader>> { crate::part(h) }
    n.n("nUpdateFullPathFillGradient", |_, a| { fp(a.j(0)).fg = sh(a.j(2)); Ok(0) });
    n.n("nUpdateFullPathStrokeGradient", |_, a| { fp(a.j(0)).sg = sh(a.j(2)); Ok(0) });
    macro_rules! g { ($g:expr, $s:expr, $i:expr) => { n.n($g, |_, a| Ok(gp(a.j(0))[$i].to_bits() as u64)); n.n($s, |_, a| { gp(a.j(0))[$i] = a.f(2); Ok(0) }); } }
    g!("nGetRotation", "nSetRotation", 0); g!("nGetPivotX", "nSetPivotX", 1); g!("nGetPivotY", "nSetPivotY", 2); g!("nGetScaleX", "nSetScaleX", 3); g!("nGetScaleY", "nSetScaleY", 4); g!("nGetTranslateX", "nSetTranslateX", 5); g!("nGetTranslateY", "nSetTranslateY", 6);
    macro_rules! p { ($g:expr, $s:expr, $f:ident) => { n.n($g, |_, a| Ok(fp(a.j(0)).$f.to_bits() as u64)); n.n($s, |_, a| { fp(a.j(0)).$f = a.f(2); Ok(0) }); } }
    p!("nGetStrokeWidth", "nSetStrokeWidth", sw); p!("nGetStrokeAlpha", "nSetStrokeAlpha", sa); p!("nGetFillAlpha", "nSetFillAlpha", fa); p!("nGetTrimPathStart", "nSetTrimPathStart", t0); p!("nGetTrimPathEnd", "nSetTrimPathEnd", t1); p!("nGetTrimPathOffset", "nSetTrimPathOffset", to);
    n.n("nGetStrokeColor", |_, a| Ok(fp(a.j(0)).sc as u64));
    n.n("nSetStrokeColor", |_, a| { fp(a.j(0)).sc = a.u(2); Ok(0) });
    n.n("nGetFillColor", |_, a| Ok(fp(a.j(0)).fc as u64));
    n.n("nSetFillColor", |_, a| { fp(a.j(0)).fc = a.u(2); Ok(0) });

    n.class("Landroid/graphics/drawable/AnimatedVectorDrawable;");
    fn vs(h: i64) -> std::cell::RefMut<'static, VSet> { vr::<VsRc>(h).unwrap().borrow_mut() }
    n.n("nCreateAnimatorSet", |_, _| Ok(vh::<VsRc>(Rc::new(RefCell::new(VSet { a: vec![], tree: None, start: None, rev: false, lis: 0, id: 0, running: false, total: 0, jump: false })))));
    n.n("nSetVectorDrawableTarget", |_, a| { vs(a.j(0)).tree = Some(tree(a.j(2)).clone()); Ok(0) });
    fn ph(h: Hold) -> NRes { Ok(crate::handle(Pvh { h, fd: vec![], id: vec![] })) }
    n.n("nCreateGroupPropertyHolder", |_, a| ph(Hold::Group(a.j(0), a.i(2), a.f(3), a.f(4))));
    n.n("nCreatePathPropertyHolder", |_, a| ph(Hold::Path(a.j(0), a.i(2), a.f(3), a.f(4))));
    n.n("nCreatePathColorPropertyHolder", |_, a| ph(Hold::Color(a.j(0), a.i(2), a.u(3), a.u(4))));
    n.n("nCreatePathDataPropertyHolder", |_, a| ph(Hold::Data(a.j(0), pd(a.j(2)).copy(), pd(a.j(4)).copy())));
    n.n("nCreateRootAlphaPropertyHolder", |_, a| ph(Hold::Alpha(tree(a.j(0)).clone(), a.f(2), a.f(3))));
    n.n("nSetPropertyHolderData(J[FI)V", |vm, a| { unsafe { &mut *(a.j(0) as usize as *mut Pvh) }.fd = fa(vm, a.r(2)); Ok(0) });
    n.n("nSetPropertyHolderData(J[II)V", |vm, a| { unsafe { &mut *(a.j(0) as usize as *mut Pvh) }.id = (0..vm.heap.len(a.r(2))).map(|i| vm.heap.r32(a.r(2), 8 + i * 4)).collect(); Ok(0) });
    n.n("nAddAnimator", |_, a| {
        let (p, it) = unsafe { (*Box::from_raw(a.j(2) as usize as *mut Pvh), if a.j(4) == 0 { Interp::Linear } else { *Box::from_raw(a.j(4) as usize as *mut Interp) }) };
        let (delay, dur, rep) = (a.j(6).max(0) as u64 * 1_000_000, a.j(8).max(0) as u64 * 1_000_000, a.i(10));
        let mut s = vs(a.j(0));
        s.total = s.total.max(delay + dur * (rep.max(0) as u64 + 1));
        s.a.push(Va { p, it, delay, dur, rep, mode: a.i(11) });
        Ok(0)
    });
    fn go(vm: &mut Vm, a: A, rev: bool) -> NRes {
        let r = vr::<VsRc>(a.j(0)).unwrap().clone();
        let g = vm.global(a.r(2));
        let old = { let mut s = r.borrow_mut(); let o = s.lis; s.lis = g; s.id = a.i(3); s.start = None; s.rev = rev; s.running = true; s.jump = false; o };
        vm.drop_global(old);
        if !vm.ext.fw.anims.vs.iter().any(|x| Rc::ptr_eq(x, &r)) { vm.ext.fw.anims.vs.push(r); }
        super::view::rt_schedule(vm);
        Ok(0)
    }
    n.n("nStart", |vm, a| go(vm, a, false));
    n.n("nReverse", |vm, a| go(vm, a, true));
    n.n("nEnd", |vm, a| { let r = vr::<VsRc>(a.j(0)).unwrap().clone(); let mut s = r.borrow_mut(); let t = s.total; if s.running { s.jump = true; let _ = s.step(t + 1); } drop(s); super::view::rt_schedule(vm); Ok(0) });
    n.n("nReset", |vm, a| { let r = vr::<VsRc>(a.j(0)).unwrap().clone(); let mut s = r.borrow_mut(); s.running = false; s.rev = false; for x in s.a.iter_mut().rev() { x.apply(0.); } if let Some(t) = &s.tree { t.borrow_mut().ver += 1; } drop(s); super::view::rt_schedule(vm); Ok(0) });

    // ---- android.graphics.Interpolator (scroll cache fading) ----
    n.class("Landroid/graphics/Interpolator;");
    struct Kf { n: usize, k: Vec<(i32, Vec<f32>, Vec<f32>)>, rep: f32, mir: bool }
    fn kf(h: i64) -> &'static mut Kf { unsafe { &mut *(h as usize as *mut Kf) } }
    n.n("nativeConstructor", |_, a| Ok(crate::handle(Kf { n: a.u(0) as usize, k: vec![(0, vec![], vec![]); a.u(1) as usize], rep: 1., mir: false })));
    n.n("nativeDestructor", |_, a| { crate::free::<Kf>(a.j(0)); Ok(0) });
    n.n("nativeReset", |_, a| { *kf(a.j(0)) = Kf { n: a.u(2) as usize, k: vec![(0, vec![], vec![]); a.u(3) as usize], rep: 1., mir: false }; Ok(0) });
    n.n("nativeSetKeyFrame", |vm, a| { let v = fa(vm, a.r(4)); let b = if a.r(5) == 0 { vec![] } else { fa(vm, a.r(5)) }; kf(a.j(0)).k[a.u(2) as usize] = (a.i(3), v, b); Ok(0) });
    n.n("nativeSetRepeatMirror", |_, a| { let k = kf(a.j(0)); k.rep = a.f(2); k.mir = a.z(3); Ok(0) });
    n.n("nativeTimeToValues", |vm, a| {
        let k = kf(a.j(0));
        let t = a.i(2);
        let (r, i, f) = if k.k.is_empty() || t <= k.k[0].0 { (1, 0, 0.) } else if t >= k.k[k.k.len() - 1].0 { (2, k.k.len() - 1, 0.) } else { let i = k.k.iter().position(|x| x.0 > t).unwrap() - 1; (0, i, (t - k.k[i].0) as f32 / (k.k[i + 1].0 - k.k[i].0) as f32) };
        if a.r(3) != 0 { for j in 0..k.n { let v = if f == 0. { k.k[i].1[j] } else { k.k[i].1[j] + (k.k[i + 1].1[j] - k.k[i].1[j]) * f }; vm.heap.w32(a.r(3), 8 + j as u32 * 4, v.to_bits()); } }
        // NORMAL = 0, FREEZE_START = 1, FREEZE_END = 2
        Ok(r)
    });
}
