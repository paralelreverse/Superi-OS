// Some texts follow Android (Apache-2.0), see NOTICE
//! The compositor and everything that produces pixels for it.
//!
//! There is no framebuffer. A window is not a buffer but a render tree that is
//! replayed, clipped to what changed, back to front: a band of lines at a time,
//! which the host shows at once. Only content that arrives as pixels (video,
//! lockCanvas) owns memory.
use super::graphics::*;
use super::os::*;
use super::proof;
use crate::gfx::canvas::*;
use crate::gfx::damage::*;
use crate::gfx::geom::*;
use crate::gfx::paint::*;
use crate::heap::*;
use crate::natives::lang::err;
use crate::vm::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

#[derive(Default)]
pub enum Content { #[default] None, Root(Rc<RefCell<Node>>), Buf(Rc<Bmp>), Color([f32; 3]) }
#[derive(Default)]
pub struct Surf { pub name: String, pub id: u64, pub x: f32, pub y: f32, pub w: i32, pub h: i32, pub z: i32, pub alpha: f32, pub sx: f32, pub sy: f32, pub flags: u32, pub parent: Option<Weak<RefCell<Surf>>>, pub rel: Option<(Weak<RefCell<Surf>>, i32)>, pub crop: Option<IRect>, pub c: Content, pub dead: bool, pub dirty: bool, locked: Option<Rc<Bmp>>, /* when it was locked, or its last picture came */ at: u64, /* canvases that are out: each of them gives the Surface's own handle back once more */ held: Vec<i64>, pub frames: u64, pub st: u32, /* the time that belongs to the picture */ pub stamp: i64, /* an ImageReader empties it */ pub line: Option<Box<super::hard::Line>> }
impl Surf {
    pub fn opaque(&self) -> bool { self.flags & OPAQUE != 0 }
    /// One that is not on the screen by itself
    pub fn aside(vm: &mut Vm, name: &str, w: i32, h: i32) -> Surf { vm.ext.fw.surf_id += 1; Surf { name: name.into(), id: vm.ext.fw.surf_id, w, h, alpha: 1., sx: 1., sy: 1., ..Default::default() } }
}
pub type SurfRc = Rc<RefCell<Surf>>;
const HIDDEN: u32 = 4;
const OPAQUE: u32 = 2;
/// Nobody may take a picture of it (WindowManager.LayoutParams.FLAG_SECURE)
const SECRET: u32 = 0x80;
fn sf(h: i64) -> &'static SurfRc { unsafe { &*(h as usize as *const SurfRc) } }
/// The end of a Surface's handle. Java forgets the number (`mNativeObject`) only after this, and in between another thread may take it from there: a decoder
/// that stops, for one. So the window goes at once, but until this thread comes here again, or is over, the number leads to one that is dead (its id is 0).
fn let_go(vm: &mut Vm, h: i64) {
    let me = vm.t().id;
    let old = std::mem::take(&mut vm.ext.fw.gone);
    let (keep, go): (Vec<_>, Vec<_>) = old.into_iter().partition(|g| g.0 != me && vm.threads.get(g.0 as usize).is_some_and(|t| t.is_some()));
    vm.ext.fw.gone = keep;
    vm.ext.fw.gone.push((me, h));
    for g in go { crate::free::<SurfRc>(g.1); }
    drop(std::mem::replace(unsafe { &mut *(h as usize as *mut SurfRc) }, Rc::new(RefCell::new(Surf { dead: true, ..Default::default() }))));
}

/// `held`: the host could not take the last change. `band`: the lines that are drawn. `grab`: somebody wants all of it.
/// `turn`: how the device is held, in quarters from the way it was made; `w` and `h` are what one sees then. `wait`: it was
/// just turned, and until then nothing is shown, so that nobody sees windows that have the old size.
pub struct Screen { pub w: i32, pub h: i32, pub dpi: i32, pub fmt: Fmt, pub seq: u32, pub damage: IRect, pub on: bool, pub held: bool, /* until when a device without a window shows nothing */ pub empty: u64, pub turn: i32, pub wait: u64, band: Vec<u8>, grab: Grab, /* the graphics card has put the last picture into the window */ straight: bool, /* what lies above the picture of the graphics card; None: not drawn since it changed */ above: Option<Rc<crate::gl::host::Above>>, /* whose picture that was */ front: Option<Weak<RefCell<Surf>>>, /* how often it was looked for what changed */ pub round: u32, /* for tests: what a host has seen so far */ proof: Option<Box<proof::Proof>> }
#[derive(Default)]
enum Grab { #[default] No, Wanted, Done(Vec<u32>) }
/// Lines that are drawn at a time
const BAND: i32 = 128;
impl Default for Screen { fn default() -> Screen { Screen { w: 540, h: 960, dpi: 240, fmt: Fmt::Rgba, seq: 0, damage: IRect::default(), on: true, held: false, empty: 0, turn: 0, wait: 0, band: vec![], grab: Grab::No, straight: false, above: None, front: None, round: 0, proof: None } } }
impl Screen {
    pub fn set(&mut self, w: i32, h: i32, dpi: i32, fmt: Fmt) { *self = Screen { w, h, dpi, fmt, ..Default::default() }; self.damage = IRect::new(0, 0, w, h); }
    /// Width and height the way it was made
    pub fn made(&self) -> (i32, i32) { if self.turn & 1 != 0 { (self.h, self.w) } else { (self.w, self.h) } }
}
/// The device is held another way. What is on the screen stays until the windows have drawn themselves in their new size.
pub fn turn(vm: &mut Vm, r: i32) {
    let until = vm.host.now() + 2_500_000_000;
    let s = &mut vm.ext.fw.screen;
    if r & 3 == s.turn { return; }
    if (r ^ s.turn) & 1 != 0 { (s.w, s.h) = (s.h, s.w); }
    s.turn = r & 3;
    let (w, h) = (s.w, s.h);
    s.damage = IRect::new(0, 0, w, h);
    if s.seq != 0 { s.wait = until; }
    // a picture that nobody has fetched yet has the old shape
    if let Grab::Done(_) = s.grab { s.grab = Grab::Wanted; }
    vm.ext.fw.stack.clear();
    vm.host.turned(w, h);
    rt_schedule(vm);
}
/// The screen has another size, as a window has. (ProtOS) What is on it stays until the windows have drawn themselves in their new size.
pub fn resize(vm: &mut Vm, w: i32, h: i32, dpi: i32) {
    let until = vm.host.now() + 1_000_000_000;
    let s = &mut vm.ext.fw.screen;
    if (s.w, s.h, s.dpi) == (w, h, dpi) { return; }
    (s.w, s.h, s.dpi) = (w, h, dpi);
    s.damage = IRect::new(0, 0, w, h);
    if s.seq != 0 { s.wait = until; }
    if let Grab::Done(_) = s.grab { s.grab = Grab::Wanted; }
    vm.ext.fw.stack.clear();
    vm.host.turned(w, h);
    rt_schedule(vm);
}
pub fn grab(vm: &mut Vm) -> Option<Vec<u32>> {
    let s = &mut vm.ext.fw.screen;
    match std::mem::take(&mut s.grab) {
        Grab::Done(v) => Some(v),
        _ => { s.grab = Grab::Wanted; s.damage = IRect::new(0, 0, s.w, s.h); rt_schedule(vm); None }
    }
}

/// Ask for a compositor pass at the next frame.
pub fn rt_schedule(vm: &mut Vm) {
    let l = vm.ext.fw.main_looper;
    if l == 0 || vm.ext.fw.rt_at != 0 { return; }
    let at = super::pulse::next(vm);
    vm.ext.fw.rt_at = at;
    vm.ext.fw.loopers[l as usize].timers.push((at, 0));
    for t in vm.threads.iter_mut().flatten() { if t.wait == Wait::Poll(l) && t.wake_at > at { t.wake_at = at; } }
}
/// Runs on the main looper when the frame timer fires.
pub fn rt_frame(vm: &mut Vm) {
    vm.ext.fw.rt_at = 0;
    let now = vm.host.now();
    // an app paints into the buffer that is shown: nobody should see half of a picture, so wait a moment until it is whole
    if vm.ext.fw.surfs.iter().filter_map(|w| w.upgrade()).any(|s| { let m = s.borrow(); m.locked.is_some() && m.st == 0 && !m.dead && now < m.at + 100_000_000 }) { return rt_schedule(vm); }
    let at = vm.ext.fw.pulse.moment(now);
    super::anim::tick(vm, at);
    compose(vm);
    if vm.ext.fw.anims.moving() { rt_schedule(vm); }
}
/// The app has just drawn everything that there is: nothing is left of what the compositor was to do until now.
fn rt_over(vm: &mut Vm) {
    if vm.ext.fw.rt_at == 0 || vm.ext.fw.rt_at > vm.host.now() { return; }
    vm.ext.fw.rt_at = 0;
    let l = vm.ext.fw.main_looper as usize;
    vm.ext.fw.loopers[l].timers.retain(|t| t.1 != 0);
}

struct Vis { s: SurfRc, r: IRect, x: f32, y: f32, sx: f32, sy: f32, a: f32, clip: IRect, /* one can see through the window, but what is in it covers the whole screen (`look`) */ page: std::cell::Cell<bool> }
/// What one can see on the screen, or on this display of an app, the lowest first
fn flatten(vm: &Vm, board: Option<&SurfRc>, full: &IRect) -> Vec<Vis> {
    let live: Vec<SurfRc> = vm.ext.fw.surfs.iter().filter_map(|w| w.upgrade()).filter(|s| !s.borrow().dead).collect();
    let mut out = vec![];
    fn parent(s: &SurfRc) -> Option<SurfRc> { s.borrow().parent.as_ref().and_then(|p| p.upgrade()) }
    fn stack(s: &SurfRc) -> Option<SurfRc> { let b = s.borrow(); match &b.rel { Some((r, _)) => r.upgrade(), None => b.parent.as_ref().and_then(|p| p.upgrade()) } }
    fn walk(s: &SurfRc, live: &[SurfRc], full: &IRect, out: &mut Vec<Vis>, depth: u32) {
        if depth > 16 { return; }
        // geometry follows parents even when stacking is relative
        let (mut x, mut y, mut sx, mut sy, mut a, mut clip) = (0f32, 0f32, 1f32, 1f32, 1f32, *full);
        let mut chain = vec![s.clone()];
        while let Some(p) = parent(chain.last().unwrap()) { if chain.len() > 16 { break; } chain.push(p); }
        for c in chain.iter().rev() {
            let c = c.borrow();
            if c.flags & HIDDEN != 0 || c.dead { return; }
            x += c.x * sx; y += c.y * sy; sx *= c.sx; sy *= c.sy; a *= c.alpha;
            if let Some(k) = &c.crop { clip = clip.sect(&IRect::of(&Rect::new(x + k.l as f32 * sx, y + k.t as f32 * sy, x + k.r as f32 * sx, y + k.b as f32 * sy))); }
        }
        let mut kids: Vec<(i32, SurfRc)> = live.iter().filter(|c| !Rc::ptr_eq(c, s) && stack(c).map_or(false, |p| Rc::ptr_eq(&p, s))).map(|c| { let b = c.borrow(); (b.rel.as_ref().map_or(b.z, |r| r.1), c.clone()) }).collect();
        kids.sort_by_key(|k| k.0);
        for (z, k) in &kids { if *z < 0 { walk(k, live, full, out, depth + 1); } }
        {
            let b = s.borrow();
            let r = IRect::of(&Rect::new(x, y, x + b.w as f32 * sx, y + b.h as f32 * sy)).sect(&clip);
            if !matches!(b.c, Content::None) && !r.empty() && a > 0. { out.push(Vis { s: s.clone(), r, x, y, sx, sy, a, clip, page: Default::default() }); }
        }
        for (z, k) in &kids { if *z >= 0 { walk(k, live, full, out, depth + 1); } }
    }
    if let Some(b) = board { walk(b, &live, full, &mut out, 0); return out; }
    let aside = |s: &SurfRc| vm.ext.fw.boards.iter().any(|b| b.s.as_ptr() == Rc::as_ptr(s));
    let mut roots: Vec<(i32, SurfRc)> = live.iter().filter(|s| stack(s).is_none() && !aside(s)).map(|s| (s.borrow().z, s.clone())).collect();
    roots.sort_by_key(|r| r.0);
    for (_, r) in &roots { walk(r, &live, full, &mut out, 0); }
    out
}
/// A display that an app has made for itself (tinydroid/Boards.java), the surface that gets its pictures, and what was on the last one
pub struct Board { s: Weak<RefCell<Surf>>, to: Option<SurfRc>, was: Vec<(u64, u64, IRect, u32)> }
/// Something is new on a display of an app: all that lies there goes into its surface as one picture, and one can see through where nothing is.
fn boards(vm: &mut Vm) {
    let mut all = std::mem::take(&mut vm.ext.fw.boards);
    all.retain(|b| b.s.strong_count() > 0);
    for b in &mut all {
        let (Some(s), Some(to)) = (b.s.upgrade(), b.to.clone()) else { continue };
        let full = { let s = s.borrow(); IRect::new(0, 0, s.w, s.h) };
        let vis = flatten(vm, Some(&s), &full);
        let now: Vec<_> = vis.iter().map(|v| { let mut s = v.s.borrow_mut(); s.dirty = false; (s.id, s.frames, v.r, v.a.to_bits()) }).collect();
        if full.empty() || to.borrow().dead || now == b.was && !vm.ext.fw.anims.moving() { continue; }
        b.was = now;
        let p = Bmp::new(full.r, full.b, Fmt::Rgba);
        for (i, v) in vis.iter().enumerate() {
            let clip = if matches!(v.s.borrow().c, Content::Root(_)) { v.clip } else { v.r };
            if clip.empty() { continue; }
            let mut r = Ren::new(Target { p: p.px.borrow_mut().as_mut_ptr(), w: p.w, h: p.h, stride: p.stride(), fmt: Fmt::Rgba }, clip);
            r.under = Some(Under::Own(holes(&vis, i)));
            v.draw(&mut r);
            if let Content::Buf(b) = &v.s.borrow().c { if let Some(f) = &b.gl { f.rest(); } }
        }
        queue(vm, &to, Rc::new(p));
    }
    vm.ext.fw.boards = all;
}
/// A window as it was on the last picture: where, how it is put there, and everything that it painted, which may be more than its size
#[derive(Clone, Copy)]
pub struct Shown { id: u64, r: IRect, x: f32, y: f32, how: (f32, f32, f32, bool, u8), all: IRect }
impl Vis {
    /// Is this a window, or a part of one, that must not be in a picture of the screen?
    fn secret(&self) -> bool { let mut s = Some(self.s.clone()); while let Some(w) = s { let b = w.borrow(); if b.flags & SECRET != 0 { return true; } let p = b.parent.as_ref().and_then(|p| p.upgrade()); drop(b); s = p; } false }
    /// The same window for such a picture: black in its place if it is secret
    fn black(&self) -> Vis {
        let s = if self.secret() { let b = self.s.borrow(); Rc::new(RefCell::new(Surf { name: b.name.clone(), id: b.id, w: b.w, h: b.h, c: Content::Color([0.; 3]), alpha: 1., sx: 1., sy: 1., ..Default::default() })) } else { self.s.clone() };
        Vis { s, r: self.r, x: self.x, y: self.y, sx: self.sx, sy: self.sy, a: self.a, clip: self.clip, page: Default::default() }
    }
    fn shown(&self) -> Shown { let b = self.s.borrow(); Shown { id: b.id, r: self.r, x: self.x, y: self.y, how: (self.sx, self.sy, self.a, b.opaque(), match &b.c { Content::None => 0, Content::Root(_) => 1, Content::Buf(_) => 2, Content::Color(_) => 3 }), all: IRect::default() } }
    /// Everything that is in it
    fn draw(&self, r: &mut Ren) {
        let b = self.s.borrow();
        if self.a < 1. && !matches!(b.c, Content::Color(_)) { r.save_layer(None, (self.a * 255. + 0.5) as u8, None); }
        r.op(&Op::Concat(Box::new(Matrix::translate(self.x, self.y).mul(&Matrix::scale(self.sx, self.sy)))));
        match &b.c {
            Content::Root(n) => r.node(n),
            Content::Buf(q) => r.image(q, &Rect::new(0., 0., q.w as f32, q.h as f32), &Rect::new(0., 0., b.w as f32, b.h as f32), None),
            Content::Color(c) => r.rect(&Rect::new(0., 0., b.w as f32, b.h as f32), &Paint { color: hue(c, self.a), ..Default::default() }),
            Content::None => {}
        }
        while r.restore() {}
    }
    /// Is this all that one can see of `part`?
    fn hides(&self, part: &IRect) -> bool { if self.page.get() { return true; } let b = self.s.borrow(); b.opaque() && self.a >= 1. && matches!(b.c, Content::Root(_) | Content::Buf(_)) && self.r.sect(part) == *part }
}
/// Look through all windows for what is not as it was on the last picture. Returns the things that they are made of, what has to be painted anyway, and
/// whether anything has changed that is not only the next frame of a game or a video.
fn look(vm: &mut Vm, vis: &[Vis], full: &IRect) -> (Vec<Item>, Vec<IRect>, bool) {
    let mut now: Vec<Shown> = vis.iter().map(|v| v.shown()).collect();
    let last = std::mem::take(&mut vm.ext.fw.stack);
    let mut more = vec![std::mem::take(&mut vm.ext.fw.screen.damage).sect(full)];
    let was = |id: u64| last.iter().find(|o| o.id == id);
    // windows that have left, and windows in another order
    for o in &last { if !now.iter().any(|n| n.id == o.id) { more.push(o.r.union(&o.all).sect(full)); } }
    let (a, b): (Vec<u64>, Vec<u64>) = (last.iter().map(|o| o.id).filter(|i| now.iter().any(|n| n.id == *i)).collect(), now.iter().map(|n| n.id).filter(|i| was(*i).is_some()).collect());
    if a != b { more.push(*full); }
    more.retain(|r| !r.empty());
    let sc = &mut vm.ext.fw.screen;
    sc.round = sc.round.wrapping_add(1).max(1);
    let mut w = Walk::new(sc.round);
    w.photos(full);
    let mut frames = vec![];
    let none = IRect::default();
    // of what a window hides that covers the screen only pictures count: it may have holes for them
    let first = vis.iter().rposition(|v| v.hides(full)).unwrap_or(0);
    for (i, (v, n)) in vis.iter().zip(now.iter_mut()).enumerate() {
        let mut s = v.s.borrow_mut();
        let o = was(n.id);
        let same = o.is_some_and(|o| o.how == n.how);
        let new = std::mem::take(&mut s.dirty);
        let or = o.map_or(none, |o| o.r);
        if let Content::Root(t) = &s.c {
            if i < first { continue; }
            let mut p = Place::ZERO;
            p.concat(&Matrix::translate(v.x, v.y));
            p.concat(&Matrix::scale(v.sx, v.sy));
            n.all = w.node(t, &p, v.clip, if same { None } else { Some(none) });
            v.page.set(std::mem::take(&mut w.page) && v.a >= 1.);
            // it is black where it paints nothing
            if !same { w.say(or.union(&o.map_or(none, |o| o.all)), v.r.union(&n.all), (0, 0), OTHER); } else if s.opaque() { w.say(or, v.r, (0, 0), PLAIN); }
        } else {
            let still = same && o.is_some_and(|o| (o.x, o.y, o.r) == (v.x, v.y, v.r));
            let k = if new || !still { OTHER } else { SOME };
            let of_card = matches!(&s.c, Content::Buf(b) if b.gl.is_some());
            if new && still && of_card { frames.push(Item { old: or, new: v.r, d: (0, 0), kind: k }); } else { w.say(or, v.r, (0, 0), k); }
        }
    }
    w.end();
    super::graphics::near(vm, std::mem::take(&mut w.near), std::mem::take(&mut w.under));
    for r in super::sysui::places(vm) { w.say(r, r, (0, 0), SOME); }
    vm.ext.fw.stack = now;
    let drawn = !more.is_empty() || w.items.iter().any(|i| i.kind == OTHER || i.d != (0, 0) || i.old != i.new);
    w.items.append(&mut frames);
    (w.items, more, drawn)
}
/// Show what changed. Returns true if anything did.
pub fn compose(vm: &mut Vm) -> bool {
    use super::ledger::{ticks, COPY, HAND, LOOK, PAINT};
    if !vm.ext.fw.boards.is_empty() { boards(vm); }
    if vm.ext.fw.screen.wait != 0 { if vm.host.now() < vm.ext.fw.screen.wait { rt_schedule(vm); return false; } vm.ext.fw.screen.wait = 0; }
    let from = if vm.ext.fw.pulse.cost.is_some() { vm.host.spent() } else { 0 };
    let (start, mut inked) = (crate::gl::show::now(), 0);
    let began = ticks();
    let full = IRect::new(0, 0, vm.ext.fw.screen.w, vm.ext.fw.screen.h);
    let vis = flatten(vm, None, &full);
    let (items, more, drawn) = look(vm, &vis, &full);
    let new = plan(&items, &full, &more, true);
    vm.ext.fw.ledger.add(LOOK, began);
    if new.paint.is_empty() && new.copy.is_empty() { return false; }
    crate::gfx::again::turn();
    // all nodes say now that they are on this picture: whoever does not show it has to remember what is missing
    let all = new.paint.iter().chain(&new.copy).fold(IRect::default(), |a, r| a.union(r));
    if let Grab::Wanted = vm.ext.fw.screen.grab {
        let mut p = vec![0u32; (full.w() * full.h()) as usize];
        let open = if vis.iter().any(|v| v.secret()) { Some(vis.iter().map(|v| v.black()).collect::<Vec<_>>()) } else { None };
        if open.is_some() { vm.log(4, "tinydroid", "black in this picture: a window that wants none taken of it"); }
        paint(vm, open.as_deref().unwrap_or(&vis), &full, p.as_mut_ptr() as *mut u8, full.w() as usize * 4, Fmt::Rgba);
        for x in &mut p { *x |= 0xff00_0000; }
        vm.ext.fw.screen.grab = Grab::Done(p);
    }
    // no window: an app is about to come or to go. What was there before looks better than nothing, but not for ever
    if vis.is_empty() {
        let now = vm.host.now();
        let s = &mut vm.ext.fw.screen;
        if s.empty == 0 { s.empty = now + 4_000_000_000; }
        if s.seq != 0 || now < s.empty { s.damage = all; return false; }
    }
    if !vm.host.ready() { let s = &mut vm.ext.fw.screen; s.damage = all; s.held = true; return false; }
    if drawn { vm.ext.fw.screen.above = None; }
    let from_card = ticks();
    if straight(vm, &vis, &full) { vm.ext.fw.ledger.add(HAND, from_card); let sc = &mut vm.ext.fw.screen; sc.straight = true; sc.seq += 1; super::pulse::there(vm, from); return true; }
    // the host has not seen what went into its window by itself
    let known = !std::mem::take(&mut vm.ext.fw.screen.straight) && proof::how() != proof::How::Full;
    let fmt = vm.ext.fw.screen.fmt;
    let until = vm.ext.fw.pulse.until();
    vm.host.hold(until);
    let size = |v: &[IRect]| v.iter().map(|r| r.w() as u64 * r.h() as u64).sum::<u64>();
    let moving = !new.copy.is_empty() || size(&new.paint) * 8 > size(&[full]);
    let sheets = if fmt != Fmt::Rgba { None } else if proof::hosts() { vm.ext.fw.screen.proof.get_or_insert_with(Default::default).kept(full.w(), full.h(), moving) } else { vm.host.kept(full.w(), full.h(), moving) };
    if let Some(s) = sheets {
        // memory for parts that nobody needs now
        vm.ext.fw.screen.band = vec![];
        let mut new = new;
        let a = ticks();
        match s.last.filter(|_| known) {
            None => new = Plan { paint: vec![full], ..Default::default() },
            Some(l) if l == s.to as *const u8 => unsafe { shift(s.to, s.stride, 4, new.v, &new.copy) },
            Some(l) => unsafe { bring(l, s.to, s.stride, 4, &full, &new) },
        }
        vm.ext.fw.ledger.add(COPY, a);
        let (a, a0) = (ticks(), crate::gl::show::now());
        let l: Option<Vec<Sheet>> = if vm.ext.fw.crew.wanted(size(&new.paint)) { new.paint.iter().map(|r| Sheet::of(vm, &vis, r)).collect() } else { None };
        ink(vm, &vis, &new.paint, l.as_ref().map(|l| l.iter().collect::<Vec<_>>()).as_deref(), s.to, s.stride, fmt, s.turned);
        let l = &mut vm.ext.fw.ledger;
        l.add(PAINT, a);
        inked += crate::gl::show::now() - a0;
        l.px += size(&new.paint);
        l.gone += size(&new.copy);
        let a = ticks();
        let changed = few(new.paint.iter().chain(&new.copy).copied().collect());
        if proof::hosts() {
            vm.ext.fw.screen.proof.as_mut().unwrap().there(&changed);
            if proof::on() { bands(vm, &vis, &changed, fmt, false); prove(vm, &vis, &full, &new); }
        } else { vm.host.there(&changed); }
        vm.ext.fw.ledger.add(HAND, a);
    } else {
        // there is nothing to copy from
        let parts = if !known { vec![full] } else { few(if new.copy.is_empty() { new.paint } else { plan(&items, &full, &more, false).paint }) };
        inked += bands(vm, &vis, &parts, fmt, true);
        if proof::on() { prove(vm, &vis, &full, &Plan { paint: parts, ..Default::default() }); }
    }
    done();
    for v in &vis { if let Content::Buf(b) = &v.s.borrow().c { if let Some(f) = &b.gl { f.rest(); } } }
    vm.ext.fw.screen.seq += 1;
    if let Some(c) = &mut vm.ext.fw.pulse.cost { c.main.push((((crate::gl::show::now() - start) / 1000) as u32, (inked / 1000) as u32)); }
    super::pulse::there(vm, from);
    // photos that have just gone from the screen, while it moves: whoever keeps the memory looks too seldom for that
    if !vm.ext.fw.photos.is_empty() && !vm.ext.fw.game && crate::hands::near() { let now = vm.host.now(); super::graphics::leave(vm, now); }
    true
}
/// Paint these parts and give them to the host, some lines at a time. `seen`: the picture for tests gets them, too. Returns the ns
/// that painting took.
fn bands(vm: &mut Vm, vis: &[Vis], parts: &[IRect], fmt: Fmt, seen: bool) -> u64 {
    use super::ledger::{ticks, HAND, PAINT};
    let mut inked = 0;
    let mut band = std::mem::take(&mut vm.ext.fw.screen.band);
    for (i, r) in parts.iter().enumerate() {
        // lines of a picture for Windows start at multiples of four bytes
        let stride = r.w() as usize * fmt.bpp() + 3 & !3;
        let mut t = r.t;
        let a0 = crate::gl::show::now();
        let sheet = if vm.ext.fw.crew.wanted(r.w() as u64 * r.h() as u64) { Sheet::of(vm, vis, r) } else { None };
        inked += crate::gl::show::now() - a0;
        while t < r.b {
            let part = IRect::new(r.l, t, r.r, (t + BAND).min(r.b));
            let n = stride * part.h() as usize;
            let (a, a0) = (ticks(), crate::gl::show::now());
            if band.len() < n { band.resize(n, 0); }
            ink(vm, vis, &[part], sheet.as_ref().map(|s| [s]).as_ref().map(|s| &s[..]), band.as_mut_ptr().wrapping_sub(part.t as usize * stride + part.l as usize * fmt.bpp()), stride, fmt, false);
            vm.ext.fw.ledger.add(PAINT, a);
            inked += crate::gl::show::now() - a0;
            let a = ticks();
            vm.host.show(r, &part, &band[..n], stride, i + 1 < parts.len());
            vm.ext.fw.ledger.add(HAND, a);
            if proof::on() && seen { let s = &mut vm.ext.fw.screen; let (w, h) = (s.w, s.h); s.proof.get_or_insert_with(Default::default).show(w, h, fmt, &part, &band[..n], stride); }
            t = part.b;
        }
        vm.ext.fw.ledger.px += r.w() as u64 * r.h() as u64;
    }
    vm.ext.fw.screen.band = band;
    inked
}
/// Is it the picture that would have been painted all at once?
fn prove(vm: &mut Vm, vis: &[Vis], full: &IRect, new: &Plan) {
    let Some(mut p) = vm.ext.fw.screen.proof.take() else { return };
    // nobody relies on what a page hides
    for v in vis { v.page.set(false); }
    let (stride, fmt) = p.line();
    let mut want = vec![0u8; stride * full.h() as usize];
    paint(vm, vis, full, want.as_mut_ptr(), stride, fmt);
    if let Some(s) = p.compare(want) {
        let s = format!("{s}; {new:?}; windows {}", vis.iter().map(|v| format!("{} {:?}", v.s.borrow().name, v.r)).collect::<Vec<_>>().join(", "));
        vm.log(6, "paint", &s);
        if proof::how() == proof::How::Must { panic!("a picture is wrong"); }
    }
    vm.ext.fw.screen.proof = Some(p);
}
/// A picture of the graphics card that covers the screen goes into the window without coming here. What lies above it is drawn once,
/// and the card puts it there every time.
fn straight(vm: &mut Vm, vis: &[Vis], full: &IRect) -> bool {
    let Some(i) = vis.iter().rposition(|v| matches!(&v.s.borrow().c, Content::Buf(b) if b.gl.is_some())) else { return false };
    let v = &vis[i];
    let b = match &v.s.borrow().c { Content::Buf(b) => b.clone(), _ => return false };
    // one with holes shows what is below, and that is nothing if it is the lowest
    let Some(f) = b.gl.as_ref().and_then(|f| f.distant(i == 0)) else { return false };
    if v.r.sect(full) != *full || v.a < 1. { crate::gl::host::mixed(f); return false; }
    if !vm.ext.fw.screen.straight && !crate::gl::host::front(f) { return false; }
    let a = match &vm.ext.fw.screen.above { Some(a) => a.clone(), None => { let a = Rc::new(above(vm, &vis[i + 1..], full)); vm.ext.fw.screen.above = Some(a.clone()); a } };
    let there = crate::gl::host::present(f, &a);
    vm.ext.fw.screen.front = if there { Some(Rc::downgrade(&v.s)) } else { None };
    if let Some(n) = crate::gl::host::note() { vm.log(5, "gl", n); }
    there
}
/// The next picture of a game whose last one went into the window by itself, and nothing else has changed: it goes the same way as soon as
/// it is there, and nobody waits for the main thread. False: that is for the compositor.
pub fn at_once(vm: &mut Vm, s: &SurfRc) -> bool {
    let c = &vm.ext.fw.screen;
    if !vm.ext.fw.game || !c.straight || !c.damage.empty() || c.wait != 0 || !matches!(c.grab, Grab::No) || !c.front.as_ref().is_some_and(|f| f.as_ptr() == Rc::as_ptr(s)) { return false; }
    let Some(a) = c.above.clone() else { return false };
    let b = match &s.borrow().c { Content::Buf(b) => b.clone(), _ => return false };
    let Some(f) = b.gl.as_ref().and_then(|f| f.distant(true)) else { return false };
    if !vm.host.ready() { return false; }
    let from = if vm.ext.fw.pulse.cost.is_some() { vm.host.spent() } else { 0 };
    let t = super::ledger::ticks();
    let there = crate::gl::host::present(f, &a);
    vm.ext.fw.ledger.add(super::ledger::HAND, t);
    if let Some(n) = crate::gl::host::note() { vm.log(5, "gl", n); }
    if !there { return false; }
    s.borrow_mut().dirty = false;
    vm.ext.fw.screen.seq += 1;
    super::pulse::there(vm, from);
    true
}
/// Everything above a picture: windows with a hole for it, and what the system says
fn above(vm: &mut Vm, vis: &[Vis], full: &IRect) -> crate::gl::host::Above {
    let (w, h, stride) = (full.w(), full.h(), full.w() as usize * 4);
    let mut o = crate::gl::host::Above { id: vm.ext.fw.screen.round as u64 + 1, w, h, ..Default::default() };
    let mut band = vec![0u32; w as usize * BAND as usize];
    let mut t = 0;
    while t < full.b {
        let part = IRect::new(0, t, full.r, (t + BAND).min(full.b));
        band.fill(0);
        let p = (band.as_mut_ptr() as *mut u8).wrapping_sub(t as usize * stride);
        for v in vis {
            let clip = v.clip.sect(&v.r).sect(&part);
            let b = v.s.borrow();
            if clip.empty() || v.a <= 0. || matches!(b.c, Content::None) { continue; }
            // without pictures for the holes they stay empty
            let mut r = Ren::new(Target { p, w, h, stride, fmt: Fmt::Rgba }, clip);
            v.draw(&mut r);
        }
        let mut r = Ren::new(Target { p, w, h, stride, fmt: Fmt::Rgba }, part);
        super::sysui::draw(vm, &mut r, &part);
        r.settle();
        let l = &band[..w as usize * part.h() as usize];
        if let Some(k) = l.iter().position(|p| *p != 0) {
            // the lines in between count, too
            if o.px.is_empty() { o.t = t + k as i32 / w; o.px.extend_from_slice(&l[(o.t - t) as usize * w as usize..]); } else { o.px.resize((t - o.t) as usize * w as usize, 0); o.px.extend_from_slice(l); }
            let last = l.iter().rposition(|p| *p != 0).unwrap() as i32 / w;
            o.b = t + last + 1;
            o.px.truncate((o.b - o.t) as usize * w as usize);
        }
        t = part.b;
    }
    o
}
/// What is dimmed behind a dialog has one colour that lets something through: no layer is needed for that.
fn hue(c: &[f32; 3], a: f32) -> u32 { let q = |v: f32| (v.clamp(0., 1.) * 255.) as u32; ((a.clamp(0., 1.) * 255. + 0.5) as u32) << 24 | q(c[0]) << 16 | q(c[1]) << 8 | q(c[2]) }
/// Draw a part of the screen into memory that may hold anything.
fn paint(vm: &mut Vm, vis: &[Vis], part: &IRect, px: *mut u8, stride: usize, fmt: Fmt) {
    let (w, h) = (vm.ext.fw.screen.w, vm.ext.fw.screen.h);
    // where the corner of the screen would be
    let p = px.wrapping_sub(part.t as usize * stride + part.l as usize * fmt.bpp());
    // skip whatever a covering opaque window hides
    let first = vis.iter().rposition(|v| v.hides(part)).unwrap_or(0);
    // where nothing is it is black. That and the backgrounds of windows and lists mostly disappear below something else
    let mut wait = Some(0);
    for (i, v) in vis.iter().enumerate().skip(first) {
        let clip = v.r.sect(part);
        let clip = if matches!(v.s.borrow().c, Content::Root(_)) { v.clip.sect(part) } else { clip };
        if clip.empty() { continue; }
        let b = v.s.borrow();
        if let Content::Buf(q) = &b.c {
            // a frame of OpenGL that covers what is below goes straight to where it is seen
            if let (Some(f), true) = (&q.gl, q.opaque.get() && v.a >= 1. && v.sx == 1. && v.sy == 1. && (b.w, b.h) == (q.w, q.h) && v.x.fract() == 0. && v.y.fract() == 0. && matches!(fmt, Fmt::Rgba | Fmt::Rgb565) && !(i + 1 < vis.len() && r_covers(&vis[i + 1..], &clip))) {
                let (x, y) = (v.x as i32, v.y as i32);
                if clip != *part { Ren::new(Target { p, w, h, stride, fmt }, clip).part(*part, wait).settle(); }
                wait = None;
                f.paint([clip.l - x, clip.t - y, clip.r - x, clip.b - y], p.wrapping_offset(y as isize * stride as isize + x as isize * fmt.bpp() as isize), stride as isize, if fmt == Fmt::Rgba { crate::gl::tex::F::Rgba8 } else { crate::gl::tex::F::Rgb565 });
                continue;
            }
        }
        let mut r = Ren::new(Target { p, w, h, stride, fmt }, clip).part(*part, wait);
        r.under = Some(Under::Own(holes(vis, i)));
        v.draw(&mut r);
        vm.ext.fw.draw_ops += r.ops as u64;
        wait = r.left();
    }
    let mut r = Ren::new(Target { p, w, h, stride, fmt }, *part).part(*part, wait);
    super::sysui::draw(vm, &mut r, part);
    r.settle();
}

/// Media below the first drawn window still shows through its holes.
fn holes(vis: &[Vis], i: usize) -> Vec<(IRect, Shader)> { vis[..i].iter().filter_map(|u| match &u.s.borrow().c { Content::Buf(b) => Some((IRect::of(&Rect::new(u.x, u.y, u.x + u.s.borrow().w as f32 * u.sx, u.y + u.s.borrow().h as f32 * u.sy)), Shader { kind: Kind::Image(b.clone(), 0, 0), local: Matrix::ID, lut: vec![], tile: 0 })), _ => None }).collect() }

// ---- several painters ----
// A big picture is painted by several threads. This one goes through the windows and writes down what is to be done (gfx/canvas.rs, Tape): letters, outlines, gradients and
// shadows are made then, and all that is counted or kept belongs to it alone. Then the picture is painted in strips from that, by this thread and the helpers of gl/pool.rs, who
// only read it, and it waits until they are done: so nothing changes meanwhile and nothing has to be copied.
#[derive(Clone, Copy, PartialEq)]
enum Strips { /* big pictures */ Big, /* never */ No, /* every one, for tests */ All, /* the same, and each is painted once more by this thread alone and compared */ Check }
/// TINYDROID_STRIPS=0, all or check
fn strips() -> Strips { static H: std::sync::OnceLock<Strips> = std::sync::OnceLock::new(); *H.get_or_init(|| match std::env::var("TINYDROID_STRIPS").as_deref() { Ok("0") => Strips::No, Ok("all") => Strips::All, Ok("check") => Strips::Check, _ => Strips::Big }) }
/// More helpers than that only wait for memory. And so much work (ns) is worth waking them: that takes 20 to 60 us, and all of them together work half as much
/// again as one alone. After so long without a big picture they leave.
const PAINTERS: usize = 3;
const WORTH: u64 = 1_200_000;
const STAY: u64 = 3_000_000_000;
/// Pixels in a strip, as far as that goes, and its lines at least
const STRIP: i32 = 24 << 10;
const LINES: i32 = 16;
/// Who helps and when they did so last, and how long one alone needs for a thousand pixels of the last pictures, in ns
#[derive(Default)]
pub struct Crew { pool: Option<Rc<crate::gl::pool::Pool>>, /* of each helper, for layers */ mem: [std::sync::Mutex<Vec<u32>>; PAINTERS], at: u64, rate: u64, /* pictures that were painted together */ n: u32 }
impl Crew {
    /// `ns` of work went into so many pixels. Several who are at it together stand in each other's way, how much depends on the picture: it says little about one alone
    /// unless it is far from what is known.
    fn learn(&mut self, px: u64, ns: u64, together: bool) {
        if px <= 4096 { return; }
        let r = if together { ns * 2 / 3 } else { ns } * 1000 / px;
        if self.rate == 0 || !together && self.n != 0 { self.rate = r; } else if !together || r < self.rate / 2 || r > self.rate * 2 { self.rate = (self.rate * 3 + r) / 4; }
        self.n = if together { self.n + 1 } else { 0 };
    }
    /// Is it better not to paint so many pixels alone? Where that is not clear one picture is, now and then, to see what it takes.
    fn wanted(&self, px: u64) -> bool {
        let ns = px * if self.rate == 0 { 4000 } else { self.rate } / 1000;
        match strips() { Strips::No => false, Strips::Big => ns >= WORTH && (ns >= 2 * WORTH || self.n & 31 != 31), _ => true }
    }
}
/// Helpers without anything to do leave. Returns how long that is still to come.
pub fn part_ways(vm: &mut Vm, now: u64) -> u64 {
    let c = &mut vm.ext.fw.crew;
    if c.pool.is_none() { return u64::MAX; }
    if now < c.at + STAY { return c.at + STAY - now; }
    c.pool = None;
    c.mem = Default::default();
    u64::MAX
}
/// What a part of the screen consists of, written down: for each window where it is, what is below its holes, and what is in it
struct Sheet { r: IRect, l: Vec<(IRect, Vec<(IRect, Shader)>, Tape)> }
/// While several read it nobody counts, and whoever wrote it waits.
unsafe impl Sync for Sheet {}
impl Sheet {
    /// None: something in there can only be painted by this thread.
    fn of(vm: &mut Vm, vis: &[Vis], r: &IRect) -> Option<Sheet> {
        let (w, h) = (vm.ext.fw.screen.w, vm.ext.fw.screen.h);
        let new = |clip: IRect| Ren::new(Target { p: std::ptr::null_mut(), w, h, stride: 0, fmt: Fmt::Rgba }, clip).part(clip, None).taped();
        let first = vis.iter().rposition(|v| v.hides(r)).unwrap_or(0);
        let mut l = vec![];
        for (i, v) in vis.iter().enumerate().skip(first) {
            let clip = if matches!(v.s.borrow().c, Content::Root(_)) { v.clip.sect(r) } else { v.r.sect(r) };
            if clip.empty() { continue; }
            if matches!(&v.s.borrow().c, Content::Buf(q) if q.gl.is_some()) { return None; }
            let under = holes(vis, i);
            if !under.iter().all(|u| u.1.shared()) { return None; }
            let mut q = new(clip);
            v.draw(&mut q);
            vm.ext.fw.draw_ops += q.ops as u64;
            l.push((clip, under, q.tape()));
        }
        let mut q = new(*r);
        super::sysui::draw(vm, &mut q, r);
        l.push((*r, vec![], q.tape()));
        l.iter().all(|t| t.2.ready()).then_some(Sheet { r: *r, l })
    }
    /// Paint a part of it. `p`: where the corner of the screen would be
    fn paint(&self, part: &IRect, t: impl Fn() -> Target) {
        // where nothing is it is black
        let mut wait = Some(0);
        for (clip, under, tape) in &self.l {
            let clip = clip.sect(part);
            if clip.empty() { continue; }
            let mut r = Ren::new(t(), clip).part(*part, wait);
            r.under = Some(Under::Lent(&under[..]));
            r.follow(tape);
            wait = r.left();
        }
        Ren::new(t(), *part).part(*part, wait).settle();
    }
}
/// Paint parts of sheets, all at once: `at` says where the corner of the screen would be. `turned`: red and blue change places. Returns the work of everybody, in ns.
fn together(vm: &mut Vm, parts: &[(&Sheet, IRect)], at: *mut u8, stride: usize, fmt: Fmt, turned: bool) -> u64 {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
    let (w, h) = (vm.ext.fw.screen.w, vm.ext.fw.screen.h);
    vm.ext.fw.crew.at = vm.host.now();
    let pool = vm.ext.fw.crew.pool.get_or_insert_with(crate::gl::pool::shared).clone();
    let mut jobs = vec![];
    for (s, r) in parts {
        // all of them about as high as each other: then what one of them needed is enough for the next
        let n = (STRIP / r.w().max(1)).max(LINES);
        let k = (r.h().max(0) + n - 1) / n;
        jobs.extend((0..k).map(|i| (*s, IRect::new(r.l, r.t + r.h() * i / k, r.r, r.t + r.h() * (i + 1) / k))));
    }
    // whatever is packed of what they will use comes back now, while they sleep
    for (_, r) in parts { if r.b > r.t { crate::gfx::paint::need(at.wrapping_add(r.t as usize * stride) as usize + r.l as usize * fmt.bpp(), (r.b - r.t - 1) as usize * stride + r.w().max(0) as usize * fmt.bpp()); } }
    let mem = &vm.ext.fw.crew.mem;
    for m in mem { let m = m.lock().unwrap(); crate::gfx::paint::need(m.as_ptr() as usize, m.capacity() * 4); }
    let (next, work, at, jobs) = (AtomicUsize::new(0), AtomicU64::new(0), at as usize, &jobs[..]);
    let most = PAINTERS.min(pool.helpers());
    pool.with(most, (most + 1).min(jobs.len()), &|_, who| {
        let t0 = crate::gl::show::now();
        let mut any = false;
        while let Some((s, r)) = jobs.get(next.fetch_add(1, Relaxed)) {
            if !any && who > 0 { lend(&mut mem[who - 1].lock().unwrap()); }
            any = true;
            s.paint(r, || Target { p: at as *mut u8, w, h, stride, fmt });
            // it is still in the cache of the processor
            if turned { for y in r.t..r.b { let p = (at as *mut u8).wrapping_add(y as usize * stride + r.l as usize * 4); unsafe { crate::gfx::fit::turn(p, p, r.w() as usize); } } }
        }
        if any && who > 0 { lend(&mut mem[who - 1].lock().unwrap()); }
        if any { work.fetch_add(crate::gl::show::now() - t0, Relaxed); }
    });
    work.into_inner()
}
/// Paint these parts of the screen, `at` is where its corner would be. `sheets`: they are written down already
fn ink(vm: &mut Vm, vis: &[Vis], parts: &[IRect], sheets: Option<&[&Sheet]>, at: *mut u8, stride: usize, fmt: Fmt, turned: bool) {
    let px = parts.iter().map(|r| r.w() as u64 * r.h() as u64).sum();
    let t0 = crate::gl::show::now();
    let ns = if let Some(s) = sheets {
        let l: Vec<(&Sheet, IRect)> = s.iter().copied().zip(parts.iter().copied()).collect();
        let w = together(vm, &l, at, stride, fmt, turned);
        if strips() == Strips::Check { for r in parts { alike(vm, vis, r, at, stride, fmt, turned); } }
        w
    } else {
        for r in parts {
            let mut t = r.t;
            while t < r.b {
                let part = IRect::new(r.l, t, r.r, (t + BAND).min(r.b));
                let p = |y: i32| at.wrapping_add(y as usize * stride + part.l as usize * fmt.bpp());
                paint(vm, vis, &part, p(part.t), stride, fmt);
                if turned { for y in part.t..part.b { unsafe { crate::gfx::fit::turn(p(y), p(y), part.w() as usize); } } }
                t = part.b;
            }
        }
        crate::gl::show::now() - t0
    };
    vm.ext.fw.crew.learn(px, ns, sheets.is_some());
}
/// Is it what one thread alone would have painted?
fn alike(vm: &mut Vm, vis: &[Vis], r: &IRect, at: *mut u8, stride: usize, fmt: Fmt, turned: bool) {
    let n = r.w() as usize * fmt.bpp();
    let mut want = vec![0u8; n * r.h() as usize];
    paint(vm, vis, r, want.as_mut_ptr(), n, fmt);
    if turned { for l in want.chunks_exact_mut(n) { let p = l.as_mut_ptr(); unsafe { crate::gfx::fit::turn(p, p, r.w() as usize); } } }
    let (mut k, mut b) = (0, IRect::new(i32::MAX, i32::MAX, 0, 0));
    for (y, l) in (r.t..r.b).zip(want.chunks_exact(n)) {
        let is = unsafe { std::slice::from_raw_parts(at.wrapping_add(y as usize * stride + r.l as usize * fmt.bpp()) as *const u8, n) };
        if is == l { continue; }
        for (x, (p, q)) in (r.l..r.r).zip(is.chunks_exact(fmt.bpp()).zip(l.chunks_exact(fmt.bpp()))) { if p != q { k += 1; b = IRect::new(b.l.min(x), b.t.min(y), b.r.max(x + 1), b.b.max(y + 1)); } }
    }
    if k == 0 { return; }
    vm.log(6, "paint", &format!("WRONG in strips: {k} pixels in {b:?} of {r:?}; windows {}", vis.iter().map(|v| format!("{} {:?}", v.s.borrow().name, v.r)).collect::<Vec<_>>().join(", ")));
    if proof::how() == proof::How::Must { panic!("a picture is wrong"); }
}

/// Is there a window above that covers all of this? Then it has a hole, and what is below is asked for twice.
fn r_covers(above: &[Vis], c: &IRect) -> bool { above.iter().any(|v| matches!(v.s.borrow().c, Content::Root(_)) && v.r.sect(c) == *c) }

/// HardwareRenderer state: which tree goes to which surface.
struct Proxy { root: Rc<RefCell<Node>>, surf: Option<SurfRc>, stopped: bool, opaque: bool, cb: u32, done: u32, frame: u64, seen: Vec<Rc<RefCell<Observer>>> }
/// Somebody who wants to know how long each frame took (FrameMetrics): the WeakReference to him, what he has not fetched yet, and how much of that was thrown away
struct Observer { weak: u32, q: VecDeque<Vec<u64>>, lost: u64 }
fn px(h: i64) -> &'static mut Proxy { unsafe { &mut *(h as usize as *mut Proxy) } }
fn unref_root(p: &Proxy) { if let Some(s) = &p.surf { let mut b = s.borrow_mut(); if let Content::Root(n) = &b.c { if Rc::ptr_eq(n, &p.root) { b.c = Content::None; } } } }

fn native_of(vm: &Vm, o: Ref, f: &str) -> i64 { if o == 0 { 0 } else { vm.get_field(o, f) as i64 } }
/// Push a finished buffer into a surface; for a SurfaceTexture tell its listener.
pub fn queue(vm: &mut Vm, s: &SurfRc, b: Rc<Bmp>) { let now = vm.host.now() as i64; queue_at(vm, s, b, now) }
/// The same with the time that its producer gave it: apps that work on videos go by that
pub fn queue_at(vm: &mut Vm, s: &SurfRc, b: Rc<Bmp>, stamp: i64) {
    // (released a moment ago)
    if s.borrow().id == 0 { return; }
    vm.hurry(-8);
    if let Some(f) = &b.yuv { f.look(); }
    let now = vm.host.now();
    let reader = { let mut m = s.borrow_mut(); m.stamp = stamp; m.frames += 1; m.line.as_mut().map(|l| { l.add(b.clone(), stamp); l.weak }) };
    if let Some(w) = reader { return tell(vm, w, "Landroid/media/ImageReader;", "postEventFromNative(Ljava/lang/Object;)V", "mListenerHandler"); }
    let st = { let mut m = s.borrow_mut(); m.c = Content::Buf(b); m.dirty = true; m.at = now; if m.st != 0 { vm.ext.fw.pictures += 1; } if m.w == 0 { if let Content::Buf(b) = &m.c { let (w, h) = (b.w, b.h); m.w = w; m.h = h; } } m.st };
    if st != 0 { tell(vm, st, "Landroid/graphics/SurfaceTexture;", "postEventFromNative(Ljava/lang/ref/WeakReference;)V", "mOnFrameAvailableHandler"); } else { rt_schedule(vm); }
}
/// There is something new for the object behind this weak reference. The thread of its handler hears of it, without a detour
/// over the main thread, which may be busy.
fn tell(vm: &mut Vm, weak: u32, class: &'static str, f: &'static str, handler: &str) {
    let g = vm.globals[weak as usize];
    let o = if g == 0 { 0 } else { vm.heap.r32(g, vm.heap.referent_off) };
    if o == 0 { return; }
    let h = vm.get_field(o, handler) as Ref;
    // nobody listens
    if h == 0 { return; }
    let q = vm.get_field(h, "mQueue") as Ref;
    let l = if q == 0 { 0 } else { vm.get_field(q, "mPtr") as u32 };
    let l = if l == 0 || l as usize >= vm.ext.fw.loopers.len() { vm.ext.fw.main_looper } else { l };
    let g = vm.global(g);
    vm.ext.fw.loopers[l as usize].cbs.push_back(Cb::Call(g, class, f, vec![]));
    wake_looper(vm, l);
}
/// What the app has to do with the places in a texture (from the lower left corner) of a picture that is `turn` quarters from upright and has its first line at the top
fn place(turn: u8) -> [f32; 16] {
    let mut m = [0.; 16];
    (m[10], m[15]) = (1., 1.);
    for (i, v) in match turn { 0 => [(0, 1.), (5, -1.), (13, 1.), (13, 1.)], 1 => [(4, -1.), (12, 1.), (1, -1.), (13, 1.)], 2 => [(0, -1.), (12, 1.), (5, 1.), (5, 1.)], _ => [(4, 1.), (1, 1.), (1, 1.), (1, 1.)] } { m[i] = v; }
    m
}
/// getTransformMatrix of a SurfaceTexture
pub fn matrix(s: &Surf) -> [f32; 16] { place(match &s.c { Content::Buf(b) => b.yuv.as_ref().map_or(0, |f| f.turn), _ => 0 }) }
/// Nobody plays into this texture any more. What it shows stays, but small: a whole picture of a
/// video that was scrolled away takes most of a megabyte, and feeds keep the textures of many videos.
pub fn rest(s: &SurfRc) {
    let mut s = s.borrow_mut();
    if s.st == 0 { return; }
    let t = match &s.c { Content::Buf(b) if b.yuv.is_some() => { let (w, h) = ((b.w / 4).max(1), (b.h / 4).max(1)); let t = Bmp::new(w, h, Fmt::Rgb565); { let mut d = t.px.borrow_mut(); for y in 0..h { for x in 0..w { t.set(&mut d, x, y, b.get(&[], (x * 4 + 1).min(b.w - 1), (y * 4 + 1).min(b.h - 1))); } } } t } _ => return };
    s.c = Content::Buf(Rc::new(t));
}
/// There is one buffer for what is shown and what comes next, so a thread that paints starts only when its last picture was
/// on the screen, as on a phone whose buffers are all in use. The main thread is the one that brings it there: it goes on.
fn wait(vm: &mut Vm, s: &SurfRc) -> Result<(), Trap> {
    let now = vm.host.now();
    let late = { let m = s.borrow(); m.st == 0 && m.dirty && now < m.at + 60_000_000 };
    let l = vm.ext.fw.main_looper as usize;
    if !late || l == 0 || vm.ext.fw.loopers[l].tid == vm.t().id { return Ok(()); }
    let at = super::pulse::next(vm) + 500_000;
    vm.t().wake_at = at;
    Err(Trap::Block(Wait::Sleep))
}
fn lock(vm: &mut Vm, s: &SurfRc, canvas: Ref) -> NRes {
    let b = { let mut m = s.borrow_mut(); let (w, h) = (m.w.max(1), m.h.max(1)); let b = match &m.c { Content::Buf(b) if b.w == w && b.h == h => b.clone(), _ => Rc::new(Bmp::new(w, h, Fmt::Rgba)) }; m.locked = Some(b.clone()); m.at = vm.host.now(); b };
    let c = vm.get_field(canvas, "mNativeCanvasWrapper") as i64;
    cv(c).set(Some(b));
    Ok(1)
}
fn unlock(vm: &mut Vm, s: &SurfRc, canvas: Ref) { let c = vm.get_field(canvas, "mNativeCanvasWrapper") as i64; cv(c).set(None); let b = s.borrow_mut().locked.take(); if let Some(b) = b { queue(vm, s, b); } }

// ---- regions ----
fn rg(h: i64) -> &'static mut Vec<IRect> { unsafe { &mut *(h as usize as *mut Vec<IRect>) } }
pub fn region(_vm: &Vm, h: i64) -> Vec<IRect> { rg(h).clone() }
/// 0 difference, 1 intersect, 2 union, 3 xor, 4 reverse difference, 5 replace
fn rop(a: &[IRect], b: &[IRect], op: i32) -> Vec<IRect> {
    if op == 5 { return b.to_vec(); }
    let mut ys: Vec<i32> = a.iter().chain(b).flat_map(|r| [r.t, r.b]).collect();
    ys.sort();
    ys.dedup();
    let mut out: Vec<IRect> = vec![];
    for y in ys.windows(2) {
        let mut xs: Vec<i32> = a.iter().chain(b).filter(|r| r.t <= y[0] && r.b >= y[1]).flat_map(|r| [r.l, r.r]).collect();
        xs.sort();
        xs.dedup();
        let at = |v: &[IRect], x: i32| v.iter().any(|r| r.t <= y[0] && r.b >= y[1] && r.l <= x && r.r > x);
        let mut row: Vec<IRect> = vec![];
        for x in xs.windows(2) {
            let (i, j) = (at(a, x[0]), at(b, x[0]));
            if match op { 0 => i && !j, 1 => i && j, 2 => i || j, 3 => i != j, _ => j && !i } { match row.last_mut() { Some(l) if l.r == x[0] => l.r = x[1], _ => row.push(IRect::new(x[0], y[0], x[1], y[1])) } }
        }
        // merge with an identical band above
        let k = out.len();
        if !row.is_empty() && k >= row.len() && out[k - row.len()..].iter().zip(&row).all(|(p, q)| p.l == q.l && p.r == q.r && p.b == q.t) && (k == row.len() || out[k - row.len() - 1].t != out[k - row.len()].t) { for r in &mut out[k - row.len()..] { r.b = y[1]; } } else { out.extend(row); }
    }
    out
}
fn rb(v: &[IRect]) -> IRect { v.iter().fold(IRect::default(), |a, b| a.union(b)) }

pub fn register(n: &mut Nats) {
    // Room for the shadow around a window: none is drawn here. But with room for one a window is not opaque any more, whatever its background says (ViewRootImpl.setView,
    // WindowStateAnimator): one that has a shadow and is still fading in shows what is below it, not black.
    n.class("Landroid/view/WindowManager$LayoutParams;");
    n.n("setSurfaceInsets", |vm, a| {
        let (p, r) = (a.r(0), vm.get_field(a.r(1), "mRenderNode") as Ref);
        let h = native_of(vm, r, "mNativeRenderNode");
        // PixelFormat.OPAQUE, TRANSLUCENT
        if h != 0 && node(h).borrow().z() != 0. && vm.get_field(p, "format") as i32 == -1 { vm.set_field(p, "format", -3i32 as u32 as u64); }
        Ok(0)
    });
    n.class("Landroid/view/SurfaceSession;");
    n.n("nativeCreate", |_, _| Ok(1));
    n.n("nativeDestroy", |_, _| Ok(0));
    n.n("nativeKill", |_, _| Ok(0));

    n.class("Landroid/view/SurfaceControl;");
    n.n("nativeCreate", |vm, a| {
        // session, name, w, h, format, flags, parent, metadata
        let name = vm.str_get(a.r(1));
        vm.ext.fw.surf_id += 1;
        let s = Surf { name, id: vm.ext.fw.surf_id, w: a.i(2), h: a.i(3), alpha: 1., sx: 1., sy: 1., flags: match a.u(5) & 0x400 { 0 => 0, _ => OPAQUE } | if a.u(5) & 4 != 0 { HIDDEN } else { 0 } | a.u(5) & SECRET, parent: if a.j(6) == 0 { None } else { Some(Rc::downgrade(sf(a.j(6)))) }, ..Default::default() };
        let rc = Rc::new(RefCell::new(s));
        vm.ext.fw.surfs.retain(|w| w.strong_count() > 0);
        vm.ext.fw.surfs.push(Rc::downgrade(&rc));
        Ok(crate::handle(rc))
    });
    n.n("nativeCopyFromSurfaceControl", |_, a| Ok(crate::handle(sf(a.j(0)).clone())));
    n.n("nativeReadFromParcel", |_, _| Ok(0));
    n.n("nativeWriteToParcel", |_, _| Ok(0));
    n.n("nativeRelease", |vm, a| { let s = unsafe { *Box::from_raw(a.j(0) as usize as *mut SurfRc) }; drop(s); rt_schedule(vm); Ok(0) });
    n.n("nativeDisconnect", |_, _| Ok(0));
    n.n("nativeGetHandle", |_, a| Ok(sf(a.j(0)).borrow().id));
    n.n("nativeCreateTransaction", |_, _| Ok(crate::handle(0u8)));
    n.n("nativeGetNativeTransactionFinalizer", |_, _| Ok(crate::finalizer::<u8>()));
    n.n("nativeApplyTransaction", |vm, _| { rt_schedule(vm); Ok(0) });
    for s in ["nativeMergeTransaction", "nativeSetAnimationTransaction", "nativeSetEarlyWakeup", "nativeSetEarlyWakeupStart", "nativeSetEarlyWakeupEnd", "nativeSetTransparentRegionHint", "nativeSetColorTransform", "nativeSetColorSpaceAgnostic", "nativeSetFrameRateSelectionPriority", "nativeSetCornerRadius", "nativeSetBackgroundBlurRadius", "nativeSetLayerStack", "nativeClearContentFrameStats", "nativeGetContentFrameStats", "nativeClearAnimationFrameStats", "nativeGetAnimationFrameStats", "nativeSetDisplaySurface", "nativeSetDisplayLayerStack", "nativeSetDisplayProjection", "nativeSetDisplaySize", "nativeDeferTransactionUntil", "nativeDeferTransactionUntilSurface", "nativeSeverChildren", "nativeSetOverrideScalingMode", "nativeSetInputWindowInfo", "nativeSetMetadata", "nativeSyncInputWindows", "nativeSetShadowRadius", "nativeSetGlobalShadowSettings", "nativeSetFrameRate", "nativeSetFixedTransformHint", "nativeSetGeometry", "nativeAcquireFrameRateFlexibilityToken", "nativeReleaseFrameRateFlexibilityToken", "nativeGetProtectedContentSupport", "nativeWriteTransactionToParcel", "nativeReadTransactionFromParcel"] { n.n(s, |_, _| Ok(0)); }
    n.n("nativeSetLayer", |_, a| { let mut s = sf(a.j(2)).borrow_mut(); s.z = a.i(4); s.rel = None; Ok(0) });
    n.n("nativeSetRelativeLayer", |_, a| { let r = Rc::downgrade(sf(a.j(4))); sf(a.j(2)).borrow_mut().rel = Some((r, a.i(6))); Ok(0) });
    n.n("nativeSetPosition", |_, a| { let mut s = sf(a.j(2)).borrow_mut(); s.x = a.f(4); s.y = a.f(5); Ok(0) });
    n.n("nativeSetSize", |vm, a| { { let mut s = sf(a.j(2)).borrow_mut(); s.w = a.i(4); s.h = a.i(5); } super::gl::resized(vm); Ok(0) });
    n.n("nativeSetAlpha", |_, a| { sf(a.j(2)).borrow_mut().alpha = a.f(4); Ok(0) });
    n.n("nativeSetMatrix", |_, a| { let mut s = sf(a.j(2)).borrow_mut(); s.sx = a.f(4); s.sy = a.f(7); Ok(0) });
    n.n("nativeSetColor", |vm, a| { let c = [0, 1, 2].map(|i| f32::from_bits(vm.heap.r32(a.r(4), 8 + i * 4))); let mut s = sf(a.j(2)).borrow_mut(); s.c = Content::Color(c); s.dirty = true; Ok(0) });
    n.n("nativeSetFlags", |_, a| { let (f, m) = (a.u(4), a.u(5)); let map = |v: u32| (if v & 1 != 0 { HIDDEN } else { 0 }) | (v & (OPAQUE | SECRET)); let mut s = sf(a.j(2)).borrow_mut(); s.flags = s.flags & !map(m) | map(f) & map(m); Ok(0) });
    n.n("nativeSetWindowCrop", |_, a| { let r = IRect::new(a.i(4), a.i(5), a.i(6), a.i(7)); sf(a.j(2)).borrow_mut().crop = if r.empty() { None } else { Some(r) }; Ok(0) });
    n.n("nativeReparent", |_, a| { let mut s = sf(a.j(2)).borrow_mut(); if a.j(4) == 0 { s.dead = true; s.parent = None; } else { s.dead = false; s.parent = Some(Rc::downgrade(sf(a.j(4)))); } Ok(0) });
    n.n("nativeReparentChildren", |_, _| Ok(0));
    n.n("nativeMirrorSurface", |_, _| Ok(0));
    n.n("nativeGetPhysicalDisplayIds", |vm, _| Ok(vm.arr_longs(&[0]) as u64));

    n.class("Ltinydroid/Boards;");
    n.n("into", |vm, a| {
        let s = sf(native_of(vm, a.r(0), "mNativeObject")).clone();
        let to = match native_of(vm, a.r(1), "mNativeObject") { 0 => None, h => Some(sf(h).clone()) };
        let all = &mut vm.ext.fw.boards;
        match all.iter_mut().find(|b| b.s.as_ptr() == Rc::as_ptr(&s)) { Some(b) => (b.to, b.was) = (to, vec![]), None => all.push(Board { s: Rc::downgrade(&s), to, was: vec![] }) }
        rt_schedule(vm);
        Ok(0)
    });

    n.class("Landroid/view/Surface;");
    n.n("nativeCreateFromSurfaceControl", |_, a| Ok(crate::handle(sf(a.j(0)).clone())));
    n.n("nativeGetFromSurfaceControl", |_, a| { let s = sf(a.j(2)); if a.j(0) != 0 && Rc::ptr_eq(sf(a.j(0)), s) { return Ok(a.j(0) as u64); } Ok(crate::handle(s.clone())) });
    n.n("nativeCreateFromSurfaceTexture", |vm, a| { let h = native_of(vm, a.r(0), "mSurfaceTexture"); if h == 0 { return Err(Trap::New("Ljava/lang/IllegalArgumentException;", "SurfaceTexture has already been released".into())); } Ok(crate::handle(sf(h).clone())) });
    n.n("nativeRelease", |vm, a| { if a.j(0) == 0 { return Ok(0); } { let mut s = sf(a.j(0)).borrow_mut(); if let Some(i) = s.held.iter().position(|h| *h == a.j(0)) { s.held.swap_remove(i); return Ok(0); } } let_go(vm, a.j(0)); Ok(0) });
    n.n("nativeIsValid", |_, a| Ok(!sf(a.j(0)).borrow().dead as u64));
    n.n("nativeGetWidth", |_, a| Ok(sf(a.j(0)).borrow().w as u64));
    n.n("nativeGetHeight", |_, a| Ok(sf(a.j(0)).borrow().h as u64));
    n.n("nativeGetNextFrameNumber", |_, a| Ok(sf(a.j(0)).borrow().frames + 1));
    for s in ["nativeIsConsumerRunningBehind", "nativeAllocateBuffers", "nativeSetScalingMode", "nativeForceScopedDisconnect", "nativeAttachAndQueueBufferWithColorSpace", "nativeSetSharedBufferModeEnabled", "nativeSetAutoRefreshEnabled", "nativeSetFrameRate", "nativeReadFromParcel", "nativeWriteToParcel"] { n.n(s, |_, _| Ok(0)); }
    n.n("nativeLockCanvas", |vm, a| { let s = sf(a.j(0)).clone(); wait(vm, &s)?; lock(vm, &s, a.r(2))?; if a.r(3) != 0 { let r = IRect::new(0, 0, s.borrow().w, s.borrow().h); set_recti(vm, a.r(3), &r); } s.borrow_mut().held.push(a.j(0)); Ok(a.j(0) as u64) });
    n.n("nativeUnlockCanvasAndPost", |vm, a| { let s = sf(a.j(0)).clone(); unlock(vm, &s, a.r(2)); Ok(0) });

    n.class("Landroid/graphics/SurfaceTexture;");
    n.n("nativeInit", |vm, a| {
        // this, isDetached, texName, singleBuffer, weakSelf
        let g = vm.global(a.r(4));
        let s: SurfRc = Rc::new(RefCell::new(Surf { st: g, ..Surf::aside(vm, "SurfaceTexture", 1, 1) }));
        if a.u(1) == 0 { let id = vm.ext.fw.surf_id; super::gl::egl(vm).tex.insert(id, a.u(2)); }
        let h = crate::handle(s);
        vm.set_field(a.r(0), "mSurfaceTexture", h);
        vm.set_field(a.r(0), "mProducer", h);
        Ok(0)
    });
    fn st(vm: &Vm, a: A) -> Option<&'static SurfRc> { let h = vm.get_field(a.r(0), "mSurfaceTexture") as i64; if h == 0 { None } else { Some(sf(h)) } }
    n.n("nativeSetDefaultBufferSize", |vm, a| { if let Some(s) = st(vm, a) { { let mut s = s.borrow_mut(); s.w = a.i(1); s.h = a.i(2); } super::gl::resized(vm); } Ok(0) });
    n.n("nativeGetTransformMatrix", |vm, a| { let m = st(vm, a).map_or(place(0), |s| matrix(&s.borrow())); for (i, v) in m.iter().enumerate() { vm.heap.w32(a.r(1), 8 + i as u32 * 4, v.to_bits()); } Ok(0) });
    n.n("nativeGetTimestamp", |vm, a| Ok(st(vm, a).map_or(0, |s| { let id = s.borrow().id; super::gl::egl(vm).shot.get(&id).map_or(0, |s| s.1) })));
    n.n("nativeUpdateTexImage", |vm, a| { if let Some(s) = st(vm, a) { let s = s.clone(); super::gl::update_tex(vm, &s); } Ok(0) });
    n.n("nativeReleaseTexImage", |_, _| Ok(0));
    n.n("nativeDetachFromGLContext", |vm, a| { if let Some(s) = st(vm, a) { let id = s.borrow().id; super::gl::egl(vm).tex.remove(&id); } Ok(0) });
    n.n("nativeAttachToGLContext", |vm, a| { if let Some(s) = st(vm, a) { let id = s.borrow().id; super::gl::egl(vm).tex.insert(id, a.u(1)); } Ok(0) });
    fn st_free(vm: &mut Vm, a: A) -> NRes { let h = vm.get_field(a.r(0), "mSurfaceTexture") as i64; if h != 0 { let s = unsafe { *Box::from_raw(h as usize as *mut SurfRc) }; let g = std::mem::take(&mut s.borrow_mut().st); let id = s.borrow().id; super::gl::egl(vm).forget(id); s.borrow_mut().dead = true; s.borrow_mut().c = Content::None; vm.drop_global(g); vm.set_field(a.r(0), "mSurfaceTexture", 0); vm.set_field(a.r(0), "mProducer", 0); } Ok(0) }
    n.n("nativeRelease", st_free);
    n.n("nativeFinalize", st_free);
    n.n("nativeIsReleased", |vm, a| Ok((vm.get_field(a.r(0), "mSurfaceTexture") == 0) as u64));

    n.class("Landroid/view/TextureView;");
    n.n("nCreateNativeWindow", |vm, a| { let h = native_of(vm, a.r(1), "mSurfaceTexture"); if h != 0 { let c = crate::handle(sf(h).clone()); vm.set_field(a.r(0), "mNativeWindow", c); } Ok(0) });
    n.n("nDestroyNativeWindow", |vm, a| { let h = vm.get_field(a.r(0), "mNativeWindow") as i64; if h != 0 { unsafe { drop(Box::from_raw(h as usize as *mut SurfRc)) } vm.set_field(a.r(0), "mNativeWindow", 0); } Ok(0) });
    // somebody else may draw while the view goes, and its window with it
    n.n("nLockCanvas", |vm, a| { if a.j(0) == 0 { return Ok(0); } let s = sf(a.j(0)).clone(); lock(vm, &s, a.r(2)) });
    n.n("nUnlockCanvasAndPost", |vm, a| { if a.j(0) == 0 { let c = vm.get_field(a.r(2), "mNativeCanvasWrapper") as i64; if c != 0 { cv(c).set(None); } return Ok(0); } let s = sf(a.j(0)).clone(); unlock(vm, &s, a.r(2)); Ok(0) });
    n.class("Landroid/view/TextureLayer;");
    type TexRc = Rc<RefCell<Tex>>;
    fn tl(h: i64) -> &'static TexRc { super::anim::vr(h).unwrap() }
    n.n("nPrepare", |_, a| { let mut t = tl(a.j(0)).borrow_mut(); t.w = a.i(2); t.h = a.i(3); t.ver += 1; Ok(1) });
    n.n("nSetLayerPaint", |_, a| { let mut t = tl(a.j(0)).borrow_mut(); if a.j(2) == 0 { t.alpha = 255; t.mode = SRC_OVER; } else { let p = &pt(a.j(2)).p; t.alpha = (p.color >> 24) as u8; t.mode = p.mode; } t.ver += 1; Ok(0) });
    n.n("nSetTransform", |_, a| { let mut t = tl(a.j(0)).borrow_mut(); t.m = if a.j(2) == 0 { Matrix::ID } else { *mx(a.j(2)) }; t.ver += 1; Ok(0) });
    n.n("nSetSurfaceTexture", |vm, a| { let h = native_of(vm, a.r(2), "mSurfaceTexture"); tl(a.j(0)).borrow_mut().src = if h == 0 { None } else { Some(sf(h).clone()) }; Ok(0) });
    n.n("nUpdateSurfaceTexture", |vm, a| {
        let mut t = tl(a.j(0)).borrow_mut();
        let Some((b, id, n, at)) = t.src.as_ref().and_then(|s| { let s = s.borrow(); match &s.c { Content::Buf(b) => Some((b.clone(), s.id, s.frames, s.stamp)), _ => None } }) else { return Ok(0) };
        t.bmp = Some(b);
        t.ver += 1;
        // the app asks for the time of the picture that it sees now
        super::gl::egl(vm).shot.insert(id, (n as u32, at as u64));
        Ok(0)
    });

    n.class("Landroid/graphics/HardwareRenderer;");
    n.n("nCreateRootRenderNode", |_, _| { let mut n = Node::new("root"); n.clip = false; Ok(crate::handle(Rc::new(RefCell::new(n)))) });
    n.n("nCreateProxy", |_, a| Ok(crate::handle(Proxy { root: node(a.j(2)).clone(), surf: None, stopped: false, opaque: !a.z(0), cb: 0, done: 0, frame: 0, seen: vec![] })));
    n.n("nDeleteProxy", |vm, a| { let p = *unsafe { Box::from_raw(px(a.j(0))) }; unref_root(&p); vm.drop_global(p.cb); vm.drop_global(p.done); rt_schedule(vm); Ok(0) });
    n.n("nSetSurface", |vm, a| { let p = px(a.j(0)); unref_root(p); let h = native_of(vm, a.r(2), "mNativeObject"); p.surf = if h == 0 { None } else { Some(sf(h).clone()) }; Ok(0) });
    n.n("nSetOpaque", |_, a| { px(a.j(0)).opaque = a.z(2); Ok(0) });
    n.n("nSetStopped", |vm, a| { let p = px(a.j(0)); p.stopped = a.z(2); if p.stopped { unref_root(p); rt_schedule(vm); } Ok(0) });
    n.n("nPause", |_, _| Ok(0));
    n.n("nLoadSystemProperties", |_, _| Ok(0));
    n.n("nIsDrawingEnabled", |_, _| Ok(1));
    for s in ["disableVsync", "preload", "setupShadersDiskCache", "nRotateProcessStatsBuffer", "nSetProcessStatsBuffer", "nSetName", "nSetLightGeometry", "nSetLightAlpha", "nSetWideGamut", "nRegisterAnimatingRenderNode", "nRegisterVectorDrawableAnimator", "nInvokeFunctor", "nBuildLayer", "nPushLayerUpdate", "nCancelLayerUpdate", "nDetachSurfaceTexture", "nDestroyHardwareResources", "nTrimMemory", "nOverrideProperty", "nFence", "nStopDrawing", "nNotifyFramePending", "nDumpProfileInfo", "nAddRenderNode", "nRemoveRenderNode", "nDrawRenderNode", "nSetContentDrawBounds", "nSetPictureCaptureCallback", "nSetHighContrastText", "nHackySetRTAnimationsEnabled", "nSetDebuggingEnabled", "nSetIsolatedProcess", "nSetContextPriority", "nAllocateBuffers", "nSetForceDark", "nSetDrawingEnabled"] { n.n(s, |_, _| Ok(0)); }
    n.n("nGetRenderThreadTid", |_, _| Ok(1));
    n.n("nDestroy", |vm, a| { unref_root(px(a.j(0))); rt_schedule(vm); Ok(0) });
    n.n("nCreateTextureLayer", |_, _| Ok(super::anim::vh::<TexRc>(Rc::new(RefCell::new(Tex { alpha: 255, mode: SRC_OVER, ..Default::default() })))));
    n.n("nSetFrameCallback", |vm, a| { let g = if a.r(2) == 0 { 0 } else { vm.global(a.r(2)) }; let p = px(a.j(0)); vm.drop_global(p.cb); p.cb = g; Ok(0) });
    n.n("nSetFrameCompleteCallback", |vm, a| { let g = if a.r(2) == 0 { 0 } else { vm.global(a.r(2)) }; let p = px(a.j(0)); vm.drop_global(p.done); p.done = g; Ok(0) });
    n.n("nAddObserver", |_, a| { if let Some(o) = super::anim::vr::<Rc<RefCell<Observer>>>(a.j(2)) { px(a.j(0)).seen.push(o.clone()); } Ok(0) });
    n.n("nRemoveObserver", |_, a| { if let Some(o) = super::anim::vr::<Rc<RefCell<Observer>>>(a.j(2)) { px(a.j(0)).seen.retain(|x| !Rc::ptr_eq(x, o)); } Ok(0) });
    n.n("nSyncAndDrawFrame", |vm, a| {
        let p = px(a.j(0));
        let began = vm.host.now();
        // SYNC_LOST_SURFACE_REWARD_IF_FOUND | SYNC_CONTEXT_IS_STOPPED
        let s = match &p.surf { Some(s) if !s.borrow().dead => s.clone(), _ => return Ok(2) };
        if p.stopped { return Ok(4); }
        p.frame += 1;
        // a surface that no window shows: whoever has the other end of it (ImageReader, SurfaceTexture) gets a picture
        let aside = { let b = s.borrow(); (b.line.is_some() || b.st != 0).then_some((b.w, b.h)) };
        if let Some((w, h)) = aside {
            if w > 0 && h > 0 {
                let b = Bmp::new(w, h, Fmt::Rgba);
                { let mut r = Ren::new(Target { p: b.px.borrow_mut().as_mut_ptr(), w, h, stride: b.stride(), fmt: Fmt::Rgba }, IRect::new(0, 0, w, h)); if p.opaque { r.op(&Op::Color(0xff000000, SRC_OVER)); } r.node(&p.root); }
                queue(vm, &s, Rc::new(b));
            }
        } else {
            { let mut b = s.borrow_mut(); if !matches!(&b.c, Content::Root(n) if Rc::ptr_eq(n, &p.root)) { b.c = Content::Root(p.root.clone()); } if p.opaque { b.flags |= OPAQUE; } else { b.flags &= !OPAQUE; } b.frames += 1; }
            let now = vm.host.now();
            let at = vm.ext.fw.pulse.moment(now);
            super::anim::tick(vm, at);
            compose(vm);
            rt_over(vm);
            if vm.ext.fw.anims.moving() { rt_schedule(vm); }
        }
        if !p.seen.is_empty() {
            // what the thread of the window knows of this frame, when it was given to be drawn, and when that was over
            let (r, n, end) = (a.r(2), a.i(3).max(0) as u32, vm.host.now());
            let mut v: Vec<u64> = (0..n.min(9)).map(|i| vm.heap.r64(r, 8 + i * 8)).collect();
            v.resize(9, began);
            v.extend([began, began, began, end, end]);
            for o in &p.seen {
                let weak = { let mut o = o.borrow_mut(); if o.q.len() >= 4 { o.q.pop_front(); o.lost += 1; } o.q.push_back(v.clone()); o.weak };
                let w = vm.globals[weak as usize];
                let o = vm.heap.r32(w, vm.heap.referent_off);
                if o == 0 { continue; }
                let (g, l) = (vm.global(o), vm.ext.fw.main_looper as usize);
                vm.ext.fw.loopers[l].cbs.push_back(Cb::Call(g, "Landroid/graphics/HardwareRendererObserver;", "notifyDataAvailable()V", vec![]));
                wake_looper(vm, l as u32);
            }
        }
        // one-shot callbacks: frame draw, then frame complete
        let (c, d, f) = (std::mem::take(&mut p.cb), std::mem::take(&mut p.done), p.frame);
        let l = vm.ext.fw.main_looper as usize;
        if c != 0 { vm.ext.fw.loopers[l].cbs.push_back(Cb::Call(c, "Landroid/graphics/HardwareRenderer$FrameDrawingCallback;", "onFrameDraw(J)V", vec![f as u32, (f >> 32) as u32])); }
        if d != 0 { vm.ext.fw.loopers[l].cbs.push_back(Cb::Call(d, "Landroid/graphics/HardwareRenderer$FrameCompleteCallback;", "onFrameComplete(J)V", vec![f as u32, (f >> 32) as u32])); }
        if c | d != 0 { wake_looper(vm, l as u32); }
        Ok(0)
    });
    n.n("nCopySurfaceInto", |vm, a| {
        // surface, l, t, r, b, bitmap : PixelCopy
        let h = native_of(vm, a.r(0), "mNativeObject");
        let b = bmp(a.j(5));
        let mut r = Ren::new(Target { p: b.px.borrow_mut().as_mut_ptr(), w: b.w, h: b.h, stride: b.stride(), fmt: b.fmt }, IRect::new(0, 0, b.w, b.h));
        if h == 0 { return Ok(3); }
        let s = sf(h).borrow();
        let c = IRect::new(a.i(1), a.i(2), a.i(3), a.i(4));
        let c = if c.empty() { IRect::new(0, 0, s.w, s.h) } else { c };
        r.op(&Op::Concat(Box::new(Matrix::scale(b.w as f32 / c.w().max(1) as f32, b.h as f32 / c.h().max(1) as f32).mul(&Matrix::translate(-c.l as f32, -c.t as f32)))));
        match &s.c { Content::Root(n) => r.node(n), Content::Buf(q) => r.image(q, &Rect::new(0., 0., q.w as f32, q.h as f32), &Rect::new(0., 0., s.w as f32, s.h as f32), None), _ => return Ok(3) }
        b.dirty();
        Ok(0)
    });
    n.n("nCopyLayerInto", |_, a| {
        // renderer, layer, bitmap: TextureView.getBitmap
        let Some(t) = super::anim::vr::<Rc<RefCell<Tex>>>(a.j(2)) else { return Ok(0) };
        let (src, old) = { let t = t.borrow(); (t.src.clone(), t.bmp.clone()) };
        let q = match &src { Some(s) => match &s.borrow().c { Content::Buf(b) => Some(b.clone()), _ => old }, None => old };
        let (b, Some(q)) = (bmp(a.j(4)), q) else { return Ok(0) };
        let mut r = Ren::new(Target { p: b.px.borrow_mut().as_mut_ptr(), w: b.w, h: b.h, stride: b.stride(), fmt: b.fmt }, IRect::new(0, 0, b.w, b.h));
        r.image(&q, &Rect::new(0., 0., q.w as f32, q.h as f32), &Rect::new(0., 0., b.w as f32, b.h as f32), None);
        b.dirty();
        Ok(1)
    });
    n.n("nCreateHardwareBitmap", |vm, a| {
        let (w, h) = (a.i(2), a.i(3));
        let b = Bmp::new(w, h, Fmt::Rgba);
        { let mut r = Ren::new(Target { p: b.px.borrow_mut().as_mut_ptr(), w, h, stride: b.stride(), fmt: Fmt::Rgba }, IRect::new(0, 0, w, h)); r.node(node(a.j(0))); }
        b.hard.set(true);
        new_bitmap(vm, b, -1, None, false)
    });
    n.class("Landroid/graphics/HardwareRendererObserver;");
    n.n("nCreateObserver", |vm, a| {
        // (what holds him must not keep his window)
        let c = vm.boot("Ljava/lang/ref/WeakReference;");
        let w = vm.heap.new_obj(c);
        vm.heap.wref(w, vm.heap.referent_off, a.r(0));
        let weak = vm.global(w);
        Ok(super::anim::vh(Rc::new(RefCell::new(Observer { weak, q: VecDeque::new(), lost: 0 }))))
    });
    // how many frames he has missed, or -1: there is nothing more
    n.n("nGetNextBuffer", |vm, a| {
        let Some(o) = super::anim::vr::<Rc<RefCell<Observer>>>(a.j(0)) else { return Ok(u32::MAX as u64) };
        let mut o = o.borrow_mut();
        let Some(v) = o.q.pop_front() else { return Ok(u32::MAX as u64) };
        for (i, x) in v.iter().take(vm.heap.len(a.r(2)) as usize).enumerate() { vm.heap.w64(a.r(2), 8 + i as u32 * 8, *x); }
        Ok(std::mem::take(&mut o.lost))
    });

    // ---- Region ----
    n.class("Landroid/graphics/Region;");
    n.n("nativeConstructor", |_, _| Ok(crate::handle(Vec::<IRect>::new())));
    n.n("nativeDestructor", |_, a| { crate::free::<Vec<IRect>>(a.j(0)); Ok(0) });
    n.n("nativeSetRegion", |_, a| { *rg(a.j(0)) = rg(a.j(2)).clone(); Ok(0) });
    n.n("nativeSetRect", |_, a| { let r = IRect::new(a.i(2), a.i(3), a.i(4), a.i(5)); *rg(a.j(0)) = if r.empty() { vec![] } else { vec![r] }; Ok(!r.empty() as u64) });
    n.n("nativeSetPath", |_, a| {
        let clip = rb(rg(a.j(4)));
        let p = path(a.j(2));
        let c = IRect::of(&p.bounds()).sect(&clip);
        let mut v = vec![];
        if let Some(r) = p.as_rect() { v = vec![IRect::of(&r)]; } else if !c.empty() {
            let m = crate::gfx::raster::Mask::of(&p.flatten(&Matrix::ID, 0.25), p.even_odd, &c);
            for y in c.t..c.b { let mut st = None; for x in c.l..=c.r { let on = x < c.r && m.at(x, y) > 127; match (on, st) { (true, None) => st = Some(x), (false, Some(q)) => { v.push(IRect::new(q, y, x, y + 1)); st = None; } _ => {} } } }
        }
        v = rop(&v, rg(a.j(4)), 1);
        let ok = !v.is_empty();
        *rg(a.j(0)) = v;
        Ok(ok as u64)
    });
    n.n("nativeGetBounds", |vm, a| { let b = rb(rg(a.j(0))); set_recti(vm, a.r(2), &b); Ok(!b.empty() as u64) });
    n.n("nativeGetBoundaryPath", |_, a| { let mut p = Path::default(); for r in rg(a.j(0)).iter() { p.rect(&r.f(), true); } *path(a.j(2)) = p; Ok(!rg(a.j(0)).is_empty() as u64) });
    fn op(h: i64, x: &[IRect], y: &[IRect], o: i32) -> NRes { let v = rop(x, y, o); let ok = !v.is_empty(); *rg(h) = v; Ok(ok as u64) }
    n.n("nativeOp(JIIIII)Z", |_, a| { let s = rg(a.j(0)).clone(); let r = IRect::new(a.i(2), a.i(3), a.i(4), a.i(5)); op(a.j(0), &s, if r.empty() { &[] } else { std::slice::from_ref(&r) }, a.i(6)) });
    n.n("nativeOp(JLandroid/graphics/Rect;JI)Z", |vm, a| { let r = recti(vm, a.r(2)); let y = rg(a.j(3)).clone(); op(a.j(0), &[r], &y, a.i(5)) });
    n.n("nativeOp(JJJI)Z", |_, a| { let (x, y) = (rg(a.j(2)).clone(), rg(a.j(4)).clone()); op(a.j(0), &x, &y, a.i(6)) });
    n.n("nativeEquals", |_, a| Ok((rg(a.j(0)) == rg(a.j(2))) as u64));
    n.n("nativeToString", |vm, a| { let s = format!("SkRegion({})", rg(a.j(0)).iter().map(|r| format!("({},{},{},{})", r.l, r.t, r.r, r.b)).collect::<String>()); Ok(vm.str_new(&s) as u64) });
    n.n("nativeCreateFromParcel", |vm, a| { let p = vm.get_field(a.r(0), "mNativePtr") as i64; let v = super::os::parcel_get::<Vec<IRect>>(p).unwrap_or_default(); Ok(crate::handle(v)) });
    n.n("nativeWriteToParcel", |vm, a| { let p = vm.get_field(a.r(2), "mNativePtr") as i64; super::os::parcel_put(p, Rc::new(rg(a.j(0)).clone())); Ok(1) });
    fn me(vm: &Vm, r: Ref) -> &'static mut Vec<IRect> { rg(vm.get_field(r, "mNativeRegion") as i64) }
    n.n("isEmpty", |vm, a| Ok(me(vm, a.r(0)).is_empty() as u64));
    n.n("isRect", |vm, a| Ok((me(vm, a.r(0)).len() == 1) as u64));
    n.n("isComplex", |vm, a| Ok((me(vm, a.r(0)).len() > 1) as u64));
    n.n("contains", |vm, a| Ok(me(vm, a.r(0)).iter().any(|r| r.l <= a.i(1) && r.r > a.i(1) && r.t <= a.i(2) && r.b > a.i(2)) as u64));
    n.n("quickContains(IIII)Z", |vm, a| { let v = me(vm, a.r(0)); Ok((v.len() == 1 && v[0].l <= a.i(1) && v[0].t <= a.i(2) && v[0].r >= a.i(3) && v[0].b >= a.i(4)) as u64) });
    n.n("quickReject(IIII)Z", |vm, a| Ok(rb(me(vm, a.r(0))).sect(&IRect::new(a.i(1), a.i(2), a.i(3), a.i(4))).empty() as u64));
    n.n("quickReject(Landroid/graphics/Region;)Z", |vm, a| { let o = rb(me(vm, a.r(1))); Ok(rb(me(vm, a.r(0))).sect(&o).empty() as u64) });
    fn moved(vm: &mut Vm, a: A, to: Ref) -> NRes { let v: Vec<IRect> = me(vm, a.r(0)).iter().map(|r| IRect::new(r.l + a.i(1), r.t + a.i(2), r.r + a.i(1), r.b + a.i(2))).collect(); *me(vm, if to == 0 { a.r(0) } else { to }) = v; Ok(0) }
    fn scaled(vm: &mut Vm, a: A, to: Ref) -> NRes { let s = a.f(1); let f = |v: i32| (v as f32 * s + 0.5) as i32; let v: Vec<IRect> = me(vm, a.r(0)).iter().map(|r| IRect::new(f(r.l), f(r.t), f(r.r), f(r.b))).collect(); *me(vm, if to == 0 { a.r(0) } else { to }) = v; Ok(0) }
    // (the short ones have nothing where the other region would be)
    n.n("translate(II)V", |vm, a| moved(vm, a, 0)); n.n("translate(IILandroid/graphics/Region;)V", |vm, a| moved(vm, a, a.r(3)));
    n.n("scale(F)V", |vm, a| scaled(vm, a, 0)); n.n("scale(FLandroid/graphics/Region;)V", |vm, a| scaled(vm, a, a.r(2)));
    n.class("Landroid/graphics/RegionIterator;");
    n.n("nativeConstructor", |_, a| { let mut v = rg(a.j(0)).clone(); v.reverse(); Ok(crate::handle(v)) });
    n.n("nativeDestructor", |_, a| { crate::free::<Vec<IRect>>(a.j(0)); Ok(0) });
    n.n("nativeNext", |vm, a| match rg(a.j(0)).pop() { Some(r) => { set_recti(vm, a.r(2), &r); Ok(1) } None => Ok(0) });

    // ---- Picture ----
    n.class("Landroid/graphics/Picture;");
    struct Pic { ops: Rc<Vec<Op>>, w: i32, h: i32, rec: i64 }
    fn pc(h: i64) -> &'static mut Pic { unsafe { &mut *(h as usize as *mut Pic) } }
    n.n("nativeConstructor", |_, a| { let (o, w, h) = if a.j(0) == 0 { (Rc::new(vec![]), 0, 0) } else { let p = pc(a.j(0)); (p.ops.clone(), p.w, p.h) }; Ok(crate::handle(Pic { ops: o, w, h, rec: 0 })) });
    n.n("nativeDestructor", |_, a| { crate::free::<Pic>(a.j(0)); Ok(0) });
    n.n("nativeGetWidth", |_, a| Ok(pc(a.j(0)).w as u64));
    n.n("nativeGetHeight", |_, a| Ok(pc(a.j(0)).h as u64));
    n.n("nativeBeginRecording", |_, a| { let p = pc(a.j(0)); p.w = a.i(2); p.h = a.i(3); p.rec = crate::handle(Cv::recorder(p.w, p.h)) as i64; Ok(p.rec as u64) });
    n.n("nativeEndRecording", |_, a| { let p = pc(a.j(0)); if p.rec != 0 { p.ops = Rc::new(cv(p.rec).rec.replace(vec![]).unwrap_or_default()); p.rec = 0; } Ok(0) });
    struct PicOp(Rc<Vec<Op>>);
    impl Draw for PicOp { fn ver(&self) -> u32 { crate::gfx::damage::versions(&self.0) as u32 } fn key(&self) -> u64 { Rc::as_ptr(&self.0) as u64 } fn draw(&self, r: &mut Ren) { let d = r.depth(); r.save(); r.play(&self.0); while r.depth() > d { r.restore(); } } }
    n.n("nativeDraw", |_, a| { cv(a.j(0)).emit(Op::Custom(Rc::new(PicOp(pc(a.j(2)).ops.clone())))); Ok(0) });
    n.n("nativeWriteToStream", |_, _| Ok(0));

    n.class("Landroid/graphics/Camera;");
    // 4x3 affine state in the Java object is not used: keep it here
    #[derive(Clone)]
    struct Cam { m: Vec<[f32; 12]>, loc: (f32, f32, f32) }
    fn cam(vm: &Vm, r: Ref) -> &'static mut Cam { unsafe { &mut *(vm.get_field(r, "native_instance") as usize as *mut Cam) } }
    const ID: [f32; 12] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];
    fn mul(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] { let mut r = [0.; 12]; for i in 0..3 { for j in 0..4 { r[i * 4 + j] = (0..3).map(|k| a[i * 4 + k] * b[k * 4 + j]).sum::<f32>() + if j == 3 { a[i * 4 + 3] } else { 0. }; } } r }
    fn pre(vm: &Vm, r: Ref, b: [f32; 12]) { let c = cam(vm, r); let l = c.m.last_mut().unwrap(); *l = mul(l, &b); }
    fn rx(d: f32) -> [f32; 12] { let (s, c) = d.to_radians().sin_cos(); [1., 0., 0., 0., 0., c, -s, 0., 0., s, c, 0.] }
    fn ry(d: f32) -> [f32; 12] { let (s, c) = d.to_radians().sin_cos(); [c, 0., -s, 0., 0., 1., 0., 0., s, 0., c, 0.] }
    fn rz(d: f32) -> [f32; 12] { let (s, c) = d.to_radians().sin_cos(); [c, -s, 0., 0., s, c, 0., 0., 0., 0., 1., 0.] }
    n.n("nativeConstructor", |vm, a| { let h = crate::handle(Cam { m: vec![ID], loc: (0., 0., -8.) }); vm.set_field(a.r(0), "native_instance", h); Ok(0) });
    n.n("nativeDestructor", |vm, a| { crate::free::<Cam>(vm.get_field(a.r(0), "native_instance") as i64); vm.set_field(a.r(0), "native_instance", 0); Ok(0) });
    n.n("save", |vm, a| { let c = cam(vm, a.r(0)); let l = *c.m.last().unwrap(); c.m.push(l); Ok(0) });
    n.n("restore", |vm, a| { let c = cam(vm, a.r(0)); if c.m.len() > 1 { c.m.pop(); } Ok(0) });
    n.n("translate", |vm, a| { pre(vm, a.r(0), [1., 0., 0., a.f(1), 0., 1., 0., a.f(2), 0., 0., 1., a.f(3)]); Ok(0) });
    n.n("rotateX", |vm, a| { pre(vm, a.r(0), rx(a.f(1))); Ok(0) });
    n.n("rotateY", |vm, a| { pre(vm, a.r(0), ry(a.f(1))); Ok(0) });
    n.n("rotateZ", |vm, a| { pre(vm, a.r(0), rz(a.f(1))); Ok(0) });
    n.n("rotate", |vm, a| { pre(vm, a.r(0), rx(a.f(1))); pre(vm, a.r(0), ry(a.f(2))); pre(vm, a.r(0), rz(a.f(3))); Ok(0) });
    n.n("setLocation", |vm, a| { cam(vm, a.r(0)).loc = (a.f(1), a.f(2), a.f(3)); Ok(0) });
    n.n("getLocationX", |vm, a| Ok(cam(vm, a.r(0)).loc.0.to_bits() as u64));
    n.n("getLocationY", |vm, a| Ok(cam(vm, a.r(0)).loc.1.to_bits() as u64));
    n.n("getLocationZ", |vm, a| Ok(cam(vm, a.r(0)).loc.2.to_bits() as u64));
    n.n("dotWithNormal", |_, a| Ok(a.f(3).to_bits() as u64));
    fn cm(c: &Cam) -> Matrix {
        // project the z = 0 plane; the camera sits loc.2 inches away at 72 units per inch, y up
        let m = c.m.last().unwrap();
        let d = -c.loc.2 * 72.;
        let (a, b, tx) = (m[0], -m[1], m[3]);
        let (e, f, ty) = (-m[4], m[5], -m[7]);
        let (g, h, tz) = (m[8], -m[9], m[11]);
        Matrix([a, b, tx, e, f, ty, g / d, h / d, 1. + tz / d])
    }
    n.n("nativeGetMatrix", |vm, a| { let m = cm(cam(vm, a.r(0))); let w = m.0[8]; let mut m = m; if w != 0. { for v in m.0.iter_mut() { *v /= w; } } *mx(a.j(1)) = m; Ok(0) });
    n.n("nativeApplyToCanvas", |vm, a| { let m = cm(cam(vm, a.r(0))); cv(a.j(1)).emit(Op::Concat(Box::new(m))); Ok(0) });
}
