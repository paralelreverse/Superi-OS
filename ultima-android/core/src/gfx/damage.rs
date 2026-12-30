//! What is different between two pictures of a render tree, and what is only somewhere else.
//!
//! Every command that paints is a thing with a place. The same thing at the same place needs no work. The same thing `d` pixels further is
//! copied, if everything that is there now lies as it lay `d` before. All the rest is painted again.
use super::{canvas::*, geom::*, paint::*};
use std::cell::RefCell;
use std::rc::Rc;
type N = Rc<RefCell<Node>>;

/// One command of a list: what it is, without its place, and where it paints. Numbers are those of the node.
#[derive(Clone)]
pub struct Mark { h: u64, o: (i32, i32), b: IRect, kind: u8, /* its pixels may be others without a new recording */ loose: bool, child: Option<N> }
/// Everywhere, as far as a clip lets it
const ALL: IRect = IRect::new(-30000, -30000, 30000, 30000);
/// Kinds of things: looks like last time, the same but of one colour all over, something else
pub const SOME: u8 = 0; pub const PLAIN: u8 = 1; pub const OTHER: u8 = 2; const SORT: u8 = 3;

/// Where a node was on the last picture it was on. `flat`: parts of its own that are of one colour, `rest`: around everything else that it paints itself
#[derive(Default)]
pub struct Last { pub round: u32, twice: bool, /* what is in the list `ver`: things that change without being recorded again, and children */ loose: bool, kids: bool, h: u64, v: u64, ver: u32, o: (i32, i32), up: IRect, clip: IRect, all: IRect, own: IRect, rest: IRect, flat: Vec<IRect> }
/// A list is replaced by another one. If it was on the last picture it has to stay until the next one: only then can both be compared. That
/// it stays also means that nothing new can have the address of something in it. (`now`: the number of the last picture)
pub fn replaced(n: &mut Node, with: Rc<Vec<Op>>, now: u32) {
    let was = std::mem::replace(&mut n.ops, with);
    n.ver = n.ver.wrapping_add(1);
    let shown = n.last.get_mut().as_ref().is_some_and(|l| l.round == now);
    let old = n.old.get_mut();
    if !shown { *old = None; } else if old.is_none() { *old = Some(was); }
}
/// How often things in a list have changed that change without being recorded again: pixels of pictures, videos, animations
pub fn versions(ops: &[Op]) -> u64 {
    let mut h = H(3);
    fn sh(h: &mut H, s: &Shader) { match &s.kind { super::paint::Kind::Image(b, ..) => { h.n(b.gen.get() as u64); } super::paint::Kind::Compose(a, b, _) => { sh(h, a); sh(h, b); } _ => {} } }
    for o in ops { match o {
        Op::Image(b, ..) | Op::ImageM(b, ..) => { h.n(b.gen.get() as u64); }
        Op::Custom(d) => { h.n(d.ver() as u64); }
        Op::Tex(t) => { h.n(t.borrow().ver as u64); }
        Op::Rect(_, p) | Op::RRect(.., p) | Op::Oval(_, p) | Op::Path(_, p) | Op::Paint(p) | Op::Line(_, p) | Op::Lines(_, p) | Op::Points(_, p) | Op::Text(.., p) => if let Some(s) = &p.shader { sh(&mut h, s); },
        _ => {}
    } }
    h.0
}
/// Is there something before its children that lets nothing through, on all of `s`?
fn covers(ops: &[Op], at: &Place, clip: &IRect, s: &IRect) -> bool {
    let solid = |p: &Paint| plain(p) && p.color >> 24 == 255 && p.mode == SRC_OVER && p.filter.is_none();
    holds(clip, s) && ops.iter().take_while(|o| matches!(o, Op::Save | Op::Restore | Op::Barrier(_) | Op::Color(..) | Op::Paint(_) | Op::Rect(..))).any(|o| match o {
        Op::Color(c, m) => *c >> 24 == 255 && matches!(*m, SRC | SRC_OVER),
        Op::Paint(p) => solid(p),
        Op::Rect(r, p) => solid(p) && holds(&IRect::new(r.l.ceil() as i32, r.t.ceil() as i32, r.r.floor() as i32, r.b.floor() as i32).by(at.o.0, at.o.1), s),
        _ => false,
    })
}
/// All pictures in a list
fn photos(ops: &[Op], f: &mut impl FnMut(&Rc<Bmp>)) {
    fn of(s: &Shader, f: &mut impl FnMut(&Rc<Bmp>)) { match &s.kind { super::paint::Kind::Image(b, ..) => f(b), super::paint::Kind::Compose(a, b, _) => { of(a, f); of(b, f); } _ => {} } }
    for o in ops { match o {
        Op::Image(b, ..) | Op::ImageM(b, ..) => f(b),
        Op::Rect(_, p) | Op::RRect(.., p) | Op::Oval(_, p) | Op::Path(_, p) | Op::Paint(p) => if let Some(s) = &p.shader { of(s, f); },
        _ => {}
    } }
}
fn moves(o: &Op) -> bool { match o { Op::Image(..) | Op::ImageM(..) | Op::Custom(_) | Op::Tex(_) => true, Op::Rect(_, p) | Op::RRect(.., p) | Op::Oval(_, p) | Op::Path(_, p) | Op::Paint(p) | Op::Line(_, p) | Op::Lines(_, p) | Op::Points(_, p) | Op::Text(.., p) => p.shader.as_ref().is_some_and(|s| matches!(s.kind, super::paint::Kind::Image(..) | super::paint::Kind::Compose(..))), _ => false } }

#[derive(Clone, Copy, Debug)]
pub struct Item { pub old: IRect, pub new: IRect, pub d: (i32, i32), pub kind: u8 }

struct H(u64);
impl H {
    fn n(&mut self, v: u64) -> &mut H { self.0 = (self.0 ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15); self.0 ^= self.0 >> 29; self }
    fn f(&mut self, v: f32) -> &mut H { self.n(v.to_bits() as u64) }
    fn r(&mut self, r: &Rect) -> &mut H { self.f(r.l).f(r.t).f(r.r).f(r.b) }
    fn i(&mut self, r: &IRect) -> &mut H { self.n((r.l as u32 as u64) << 32 | r.t as u32 as u64).n((r.r as u32 as u64) << 32 | r.b as u32 as u64) }
    fn m(&mut self, m: &Matrix) -> &mut H { for v in m.0 { self.f(v); } self }
    fn path(&mut self, p: &Path) -> &mut H { for v in &p.v { self.n(*v as u64); } for q in &p.p { self.f(q.0).f(q.1); } self.n(p.even_odd as u64 | (p.inverse as u64) << 1) }
    fn bmp(&mut self, b: &Rc<Bmp>) -> &mut H { self.n(Rc::as_ptr(b) as u64).n(b.gen.get() as u64) }
    fn shader(&mut self, s: &Shader) -> &mut H {
        match &s.kind {
            super::paint::Kind::Linear(a, b) => { self.n(1).f(a.0).f(a.1).f(b.0).f(b.1); }
            super::paint::Kind::Radial(a, r) => { self.n(2).f(a.0).f(a.1).f(*r); }
            super::paint::Kind::Sweep(a) => { self.n(3).f(a.0).f(a.1); }
            super::paint::Kind::Image(b, x, y) => { self.n(4).bmp(b).n((*x as u64) << 8 | *y as u64); }
            super::paint::Kind::Compose(a, b, m) => { self.n(5).shader(a).shader(b).n(*m as u64); }
        }
        for v in &s.lut { self.n(*v as u64); }
        self.m(&s.local).n(s.tile as u64)
    }
    fn filter(&mut self, f: Option<&Filter>) -> &mut H { match f { None => self, Some(Filter::Blend(c, m)) => self.n(6).n((*c as u64) << 8 | *m as u64), Some(Filter::Matrix(m)) => { self.n(7); for v in m { self.f(*v); } self } Some(Filter::Light(a, b)) => self.n(8).n((*a as u64) << 32 | *b as u64) } }
    /// All that has a part in what is painted
    fn paint(&mut self, p: &Paint) -> &mut H {
        self.n((p.color as u64) << 32 | p.flags as u64).n((p.style as u64) << 24 | (p.cap as u64) << 16 | (p.join as u64) << 8 | p.mode as u64).f(p.width).f(p.miter).f(p.blur);
        if let Some(s) = &p.shader { self.shader(s); }
        self.filter(p.filter.as_deref());
        if let Some(e) = &p.effect { self.n(Rc::as_ptr(e) as *const u8 as u64); }
        if let Some((r, x, y, c)) = p.shadow { self.n(9).f(r).f(x).f(y).n(c as u64); }
        self
    }
}
/// One number for all of these
pub fn key(v: &[u64], f: Option<&Filter>) -> u64 { let mut h = H(5); for x in v { h.n(*x); } h.filter(f).0 }
/// How far a shape goes when it is painted like this
fn out(r: Rect, p: &Paint) -> Rect {
    let mut b = Rect::new(r.l.min(r.r), r.t.min(r.b), r.l.max(r.r), r.t.max(r.b)).grow(if p.style != 0 { p.width.max(1.) * 2. } else { 0. } + p.blur * 3. + if p.effect.is_some() { 64. } else { 0. } + 2.);
    if let Some((s, x, y, _)) = p.shadow { let q = b.grow((s * 0.57735 + 0.5) * 3. + 1.); b = b.union(&Rect::new(q.l + x, q.t + y, q.r + x, q.b + y)); }
    b
}
fn plain(p: &Paint) -> bool { p.style == 0 && p.shader.is_none() && p.blur == 0. && p.shadow.is_none() && p.effect.is_none() }

/// The commands of a list that leave something on the screen, in their order. Ends of layers and clips with soft edges are among them.
pub fn marks(ops: &[Op]) -> Vec<Mark> {
    let mut out_ = vec![];
    let mut st: Vec<(Place, IRect, Option<u64>)> = vec![(Place::ZERO, ALL, None)];
    macro_rules! end { () => { let (p, c, l) = st.pop().unwrap(); if let Some(h) = l { out_.push(Mark { h, o: p.o, b: c, kind: PLAIN, loose: false, child: None }); } } }
    for o in ops {
        let (p, c, _) = *st.last().unwrap();
        let mut h = H(17);
        // where it paints, and whether it is of one colour there
        let at = |r: Rect| IRect::of(&p.m.map_rect(&r).grow(if p.m == Matrix::ID { 0. } else { 2. })).by(p.o.0, p.o.1).sect(&c);
        let (b, kind) = match o {
            Op::Save => { st.push((p, c, None)); continue }
            Op::Restore => { if st.len() > 1 { end!(); } continue }
            Op::Layer(b, a, q) => { h.n(20).n(*a as u64); if let Some(q) = q { h.paint(q); } let r = b.map_or(c, |b| at(b)); st.push((p, if r.empty() { IRect::default() } else { r }, Some(h.0))); continue }
            Op::Concat(m) => { st.last_mut().unwrap().0.concat(m); continue }
            Op::SetMatrix(m) => { let q = &mut st.last_mut().unwrap().0; *q = Place::ZERO; q.concat(m); continue }
            Op::Translate(x, y) => { st.last_mut().unwrap().0.concat(&Matrix::translate(*x, *y)); continue }
            Op::Scale(x, y) => { st.last_mut().unwrap().0.concat(&Matrix::scale(*x, *y)); continue }
            Op::ClipRect(r, k) if *k != 0 && p.m.rect_to_rect() => { st.last_mut().unwrap().1 = c.sect(&p.snap(r)); continue }
            Op::ClipRect(r, k) => { h.n(21).r(r).n(*k as u64); (if *k == 0 { c } else { at(r.grow(1.)) }, SOME) }
            Op::ClipPath(q, k) => {
                if *k != 0 && !q.inverse { if let (Some(r), true) = (q.as_rect(), p.m.rect_to_rect()) { st.last_mut().unwrap().1 = c.sect(&p.snap(&r)); continue } }
                h.n(22).path(q).n(*k as u64);
                (if *k == 0 || q.inverse { c } else { at(q.bounds().grow(1.)) }, SOME)
            }
            Op::Color(k, m) => { h.n(1).n((*k as u64) << 8 | *m as u64); (c, PLAIN) }
            Op::Paint(q) => { h.n(2).paint(q); (c, if plain(q) { PLAIN } else { SOME }) }
            Op::Rect(r, q) => {
                h.n(3).r(r).paint(q);
                if plain(q) && p.m == Matrix::ID && [r.l, r.t, r.r, r.b].iter().all(|v| v.fract() == 0. && v.abs() < 30000.) { (IRect::of(r).by(p.o.0, p.o.1).sect(&c), PLAIN) } else { (at(out(*r, q)), SOME) }
            }
            Op::RRect(r, x, y, q) => { h.n(4).r(r).f(*x).f(*y).paint(q); (at(out(*r, q)), SOME) }
            Op::Oval(r, q) => { h.n(5).r(r).paint(q); (at(out(*r, q)), SOME) }
            Op::Path(w, q) => { h.n(6).path(w).paint(q); (if w.inverse { c } else { at(out(w.bounds(), q)) }, SOME) }
            Op::Line(l, q) => { h.n(7); for v in l { h.f(*v); } h.paint(q); (at(out(Rect::new(l[0].min(l[2]), l[1].min(l[3]), l[0].max(l[2]), l[1].max(l[3])), &Paint { style: 1, ..(**q).clone() })), SOME) }
            Op::Lines(l, q) | Op::Points(l, q) => { h.n(8); for v in l.iter() { h.f(*v); } h.paint(q); let mut b = Rect::new(f32::MAX, f32::MAX, f32::MIN, f32::MIN); for v in l.chunks_exact(2) { b = Rect::new(b.l.min(v[0]), b.t.min(v[1]), b.r.max(v[0]), b.b.max(v[1])); } (at(out(b, &Paint { style: 1, ..(**q).clone() })), SOME) }
            Op::Image(b, s, d, q) => { h.n(9).bmp(b).r(s).r(d); if let Some(q) = q { h.paint(q); } (at(q.as_ref().map_or(d.grow(1.), |q| out(*d, &Paint { style: 0, ..(**q).clone() }))), SOME) }
            Op::ImageM(b, m, q) => { h.n(10).bmp(b).m(m); if let Some(q) = q { h.paint(q); } (at(m.map_rect(&Rect::new(0., 0., b.w as f32, b.h as f32)).grow(2.)), SOME) }
            Op::Text(r, x, y, q) => {
                h.n(11).f(r.size).f(r.sx).f(r.skew).f(r.width).f(*x).f(*y).paint(q);
                for g in &r.gs { h.n(g.key()); }
                for f in &r.fonts { h.n((f.0.id as u64) << 2 | (f.1 as u64) << 1 | f.2 as u64); }
                let s = r.size;
                (at(out(Rect::new(x - s, y - s * 1.6, x + r.width.max(r.gs.last().map_or(0., |g| g.x)) + s * 1.6, y + s * 0.9), q)), SOME)
            }
            Op::Node(n) => { h.n(12).n(n.borrow().id); (c, SOME) }
            Op::Tex(t) => { let t = t.borrow(); h.n(13).n(Rc::as_ptr(match &t.bmp { Some(b) => b, None => continue }) as u64).n(t.ver as u64).n((t.alpha as u64) << 8 | t.mode as u64).m(&t.m).n((t.w as u64) << 32 | t.h as u32 as u64); let b = t.bmp.as_ref().unwrap(); let r = if t.w > 0 && t.h > 0 { Rect::new(0., 0., t.w as f32, t.h as f32) } else { Rect::new(0., 0., b.w as f32, b.h as f32) }; (at(t.m.map_rect(&r).grow(1.)), SOME) }
            Op::Custom(d) => { h.n(14).n(d.key()).n(d.ver() as u64); (d.reach().map_or(c, at), SOME) }
            Op::Barrier(on) => { h.n(15).n(*on as u64); (IRect::default(), SORT) }
        };
        if let Op::ClipRect(..) | Op::ClipPath(..) = o { st.last_mut().unwrap().1 = b; }
        out_.push(Mark { h: h.m(&p.m).0, o: p.o, b, kind, loose: moves(o), child: if let Op::Node(n) = o { Some(n.clone()) } else { None } });
    }
    while st.len() > 1 { end!(); }
    out_
}

pub struct Walk { pub round: u32, pub items: Vec<Item>, gone: Vec<N>, /* the screen; photos that are on it, or soon may be, and are not below something that hides all of it; those that will be seen when that goes; how many of the nodes around this one are not simply drawn as they are */ full: IRect, pub near: Vec<Rc<Bmp>>, pub under: Vec<Rc<Bmp>>, /* something has hidden all of it */ pub page: bool, faint: u32 }
impl Walk {
    pub fn new(round: u32) -> Walk { Walk { round, items: vec![], gone: vec![], full: IRect::default(), near: vec![], under: vec![], page: false, faint: 0 } }
    /// Look for photos, too.
    pub fn photos(&mut self, screen: &IRect) { self.full = *screen; }
    /// Around the screen by a sixth of it: a list that is thrown takes four pictures or more for that, and a photo is there in one
    fn around(&self) -> IRect { let (s, x, y) = (&self.full, self.full.w() / 6, self.full.h() / 6); IRect::new(s.l - x, s.t - y, s.r + x, s.b + y) }
    /// One thing: where it was, where it is, how far it has gone
    pub fn say(&mut self, old: IRect, new: IRect, d: (i32, i32), kind: u8) { if !(old.empty() && new.empty()) { self.items.push(Item { old, new, d, kind }); } }
    /// Those that are nowhere any more
    pub fn end(&mut self) { for g in std::mem::take(&mut self.gone) { let n = g.borrow(); if let Some(l) = n.last.borrow_mut().as_mut() { if l.round == self.round.wrapping_sub(1) { self.say(l.all, IRect::default(), (0, 0), OTHER); l.round = 0; } } drop(n); rest(&g, self.round); } }
    /// `up`: the clip outside of this node. `fresh`: what is above has become something else, and has said so for `said`. Returns all that can be seen of it.
    pub fn node(&mut self, rc: &N, p: &Place, up: IRect, fresh: Option<IRect>) -> IRect {
        let n = rc.borrow();
        let mut hold = n.last.borrow_mut();
        let l = &mut **hold.get_or_insert_with(Default::default);
        let (was, again) = (l.round == self.round.wrapping_sub(1) && l.round != 0, l.round == self.round);
        let none = IRect::default();
        if !n.valid || n.alpha <= 0. {
            if was { self.say(l.all, none, (0, 0), OTHER); }
            if !again { l.round = 0; n.seen.set((none, 0, 0)); }
            return none;
        }
        // as Ren::node does it
        let mut q = *p;
        q.concat(&Matrix::translate(n.l as f32, n.t as f32));
        if let Some(s) = &n.stat { q.concat(s); } else if let Some(a) = &n.anim { q.concat(a); }
        q.concat(&n.matrix());
        let whole = q.m == Matrix::ID;
        let size = Rect::new(0., 0., n.w(), n.h());
        let dev = |r: &Rect| IRect::of(&q.m.map_rect(r)).by(q.o.0, q.o.1);
        let (mut clip, mut soft) = (up, none);
        for r in [n.clip.then_some(size), n.clipr.map(|c| c.f())].into_iter().flatten() { if q.m.rect_to_rect() { clip = clip.sect(&q.snap(&r)); } else { clip = clip.sect(&dev(&r.grow(1.))); soft = clip; } }
        let mut round = None;
        if n.clip_outline { match &n.outline {
            Outline::Round(r, rad, _) => { if whole { clip = clip.sect(&r.by(q.o.0, q.o.1)); if *rad > 0. { round = Some((*r, *rad)); } } else { clip = clip.sect(&dev(&r.f().grow(1.))); if *rad > 0. || !q.m.rect_to_rect() { soft = clip; } } }
            _ => {}
        } }
        if let Some((x, y, r)) = n.reveal { clip = clip.sect(&dev(&Rect::new(x - r, y - r, x + r, y + r).grow(1.))); soft = clip; }
        let a = (n.alpha.min(1.) * 255. + 0.5) as u32;
        let special = n.layer != 0 && n.lpaint.as_ref().is_some_and(|p| p.filter.is_some() || p.mode != SRC_OVER || p.color >> 24 != 255);
        let lay = special || (a < 255 && n.overlap && n.ops.len() > 1) || n.layer != 0 && mixes(&n.ops);
        if lay { clip = clip.sect(&dev(&size)); }
        if clip.empty() { clip = none; }
        // what it is, without its place
        let z = n.z();
        let mut h = H(n.id);
        h.m(&q.m).n(a as u64 | (n.clip as u64) << 33 | (n.clip_outline as u64) << 34 | (lay as u64) << 35 | (special as u64) << 36).f(z).n((n.shc.0 as u64) << 32 | n.shc.1 as u64);
        if let Some((x, y, r)) = n.reveal { h.n(1).f(x).f(y).f(r); }
        match &n.outline { Outline::None => {} Outline::Empty => { h.n(2); } Outline::Round(r, k, a) => { h.n(3).i(r).f(*k).f(*a); } Outline::Path(p, a) => { h.n(4).path(p).f(*a); } }
        if let (true, Some(p)) = (special, &n.lpaint) { h.paint(p); }
        // most lists have nothing of that kind, and then nobody has to go through them each time
        if !(was || again) || l.ver != n.ver { (l.loose, l.kids) = n.ops.iter().fold((false, false), |(a, b), o| (a || moves(o), b || matches!(o, Op::Node(_)))); }
        let (v, kids) = (if l.loose { versions(&n.ops) } else { H(3).0 }, l.kids);
        let old_ops = n.old.take();
        let same = was && !l.twice && fresh.is_none() && l.h == h.0;
        let news = if !was && !again || l.ver != n.ver || l.v != v { Some(marks(&n.ops)) } else { None };
        debug_assert_eq!(v, versions(&n.ops));
        let place = |b: &IRect, o: (i32, i32), c: &IRect, m: &Matrix| -> IRect { let r = if *m == Matrix::ID { b.by(o.0, o.1) } else { IRect::of(&m.map_rect(&b.f()).grow(2.)).by(o.0, o.1) }; let r = r.sect(c); if r.empty() { IRect::default() } else { r } };
        let d = (q.o.0 - l.o.0, q.o.1 - l.o.1);
        let mut all = none;
        // its shadow lies outside of its own clip
        if z > 0. { if let Some(r) = match &n.outline { Outline::Round(r, ..) => Some(r.f()), Outline::Path(p, _) => Some(p.bounds()), _ => None } {
            let g = z.min(48.) * 3. * q.m.mean_scale().max(1.) + 6.;
            let r = IRect::of(&q.m.map_rect(&r).grow(g));
            let new = place(&r, q.o, &up, &Matrix::ID);
            if same { self.say(place(&r, l.o, &l.up, &Matrix::ID), new, d, SOME); }
            all = all.union(&new);
        } }
        // of round corners only the corners are something, the rest of the clip lets everything through
        if same {
            if let Some((r, k)) = round { let k = (k.ceil() as i32 + 1).min(r.w().max(r.h())); for c in [IRect::new(r.l, r.t, r.l + k, r.t + k), IRect::new(r.r - k, r.t, r.r, r.t + k), IRect::new(r.l, r.b - k, r.l + k, r.b), IRect::new(r.r - k, r.b - k, r.r, r.b)] { self.say(place(&c, l.o, &l.up, &Matrix::ID), place(&c, q.o, &up, &Matrix::ID), d, SOME); } }
            if !soft.empty() { self.say(l.clip, clip, d, SOME); }
        }
        let (mut flat, mut rest) = (vec![], none);
        if let Some(new) = &news { for k in new.iter().filter(|k| k.child.is_none()) { if k.kind == PLAIN && !k.b.empty() { flat.push(k.b); } else { rest = rest.union(&k.b); } } }
        let own = if news.is_some() { flat.iter().fold(rest, |a, r| a.union(r)) } else { l.own };
        all = all.union(&place(&own, q.o, &clip, &q.m));
        let bare = !lay && a == 255 && soft.empty() && round.is_none() && whole;
        if !self.full.empty() {
            // an app's page may be opaque in a window that is not
            if bare && self.faint == 0 && holds(&all, &self.full) && covers(&n.ops, &q, &clip, &self.full) { self.page = true; self.under = std::mem::take(&mut self.near); }
            // on its way to where somebody sees it
            if l.loose && !place(&own, q.o, &self.around(), &q.m).empty() { photos(&n.ops, &mut |b| if b.px.again() { self.near.push(b.clone()) }); }
        }
        // which of the commands were there before: in the same order, or it is another picture
        let (o0, c0) = (l.o, l.clip);
        let mut pair: Vec<Option<usize>> = vec![];
        if same {
            match &news {
                None if d == (0, 0) && c0 == clip && whole => {
                    for r in &l.flat { let r = place(r, q.o, &clip, &q.m); self.say(r, r, d, PLAIN); }
                    let r = place(&l.rest, q.o, &clip, &q.m);
                    self.say(r, r, d, SOME);
                }
                None => self.say(place(&own, o0, &c0, &q.m), place(&own, q.o, &clip, &q.m), d, SOME),
                Some(new) => {
                    // the list that was there; what has got other pixels meanwhile is not the same any more
                    let ops = old_ops.as_ref().unwrap_or(&n.ops);
                    let mut old = marks(ops);
                    if versions(ops) != l.v { for k in old.iter_mut().filter(|k| k.loose) { k.h = !k.h; } }
                    let old = &old;
                    pair = align(old, new);
                    let mut left = vec![true; old.len()];
                    for (k, p) in new.iter().zip(&pair) {
                        if let Some(i) = p { left[*i] = false; }
                        if k.child.is_some() { continue; }
                        let r = place(&k.b, q.o, &clip, &q.m);
                        match p {
                            Some(i) => { let e = &old[*i]; let f = (k.o.0 - e.o.0, k.o.1 - e.o.1); self.say(place(&e.b, o0, &c0, &q.m), r, (d.0 + f.0, d.1 + f.1), if whole { k.kind } else if f != (0, 0) { OTHER } else { SOME }); }
                            None => self.say(none, r, (0, 0), OTHER),
                        }
                    }
                    for (e, _) in old.iter().zip(&left).filter(|x| *x.1) { match &e.child { Some(c) => self.gone.push(c.clone()), None => self.say(place(&e.b, o0, &c0, &q.m), none, (0, 0), OTHER) } }
                }
            }
        } else {
            // nobody looks into what has become something else: where it was, and where it is now
            if was { for o in old_ops.as_ref().unwrap_or(&n.ops).iter() { if let Op::Node(c) = o { self.gone.push(c.clone()); } } }
        }
        let said = if same { None } else { Some(match fresh { Some(f) => f, None => if was || again { l.all } else { none } }) };
        // children, where they are drawn
        if kids {
            self.faint += !bare as u32;
            let mut kids = news.iter().flatten().enumerate().filter(|k| k.1.child.is_some());
            let mut st = vec![(q, clip)];
            for o in n.ops.iter() {
                let t = st.len() - 1;
                match o {
                    Op::Save => { let s = st[t]; st.push(s); }
                    Op::Layer(b, ..) => { let (p, mut c) = st[t]; if let Some(b) = b { c = c.sect(&IRect::of(&p.m.map_rect(b)).by(p.o.0, p.o.1)); } st.push((p, if c.empty() { none } else { c })); }
                    Op::Restore => if t > 0 { st.pop(); },
                    Op::Concat(m) => st[t].0.concat(m),
                    Op::SetMatrix(m) => { st[t].0 = Place::ZERO; st[t].0.concat(m); }
                    Op::Translate(x, y) => st[t].0.concat(&Matrix::translate(*x, *y)),
                    Op::Scale(x, y) => st[t].0.concat(&Matrix::scale(*x, *y)),
                    Op::ClipRect(r, k) => { let (p, c) = st[t]; st[t].1 = if *k == 0 { c } else if p.m.rect_to_rect() { c.sect(&p.snap(r)) } else { c.sect(&IRect::of(&p.m.map_rect(&r.grow(1.))).by(p.o.0, p.o.1)) }; }
                    Op::ClipPath(w, k) => { let (p, c) = st[t]; if *k != 0 && !w.inverse { st[t].1 = match w.as_rect() { Some(r) if p.m.rect_to_rect() => c.sect(&p.snap(&r)), _ => c.sect(&IRect::of(&p.m.map_rect(&w.bounds().grow(1.))).by(p.o.0, p.o.1)) }; } }
                    Op::Node(c) => {
                        let i = kids.next().map_or(0, |k| k.0);
                        let (p, k) = (st[t].0, if st[t].1.empty() { none } else { st[t].1 });
                        let old = same && (news.is_none() || pair[i].is_some());
                        let f = if old { None } else { Some(said.unwrap_or(none)) };
                        let b = self.node(c, &p, k, f);
                        // it came into a list that is still the same: nobody else says so
                        if same && !old { self.say(none, b, (0, 0), OTHER); }
                        all = all.union(&b);
                    }
                    _ => {}
                }
            }
            self.faint -= !bare as u32;
        }
        // the end of a layer does something wherever the layer is, if it is not only put on top
        if special { all = all.union(&clip); if same { self.say(c0, clip, d, if whole { PLAIN } else { SOME }); } }
        match fresh {
            _ if same => {}
            None => self.say(if was || again { l.all } else { none }, all, (0, 0), OTHER),
            Some(f) => if was && f.union(&l.all) != f { self.say(l.all, none, (0, 0), OTHER); },
        }
        if again { all = all.union(&l.all); }
        n.seen.set((all, 0, 0));
        if news.is_some() { l.flat = flat; l.rest = rest; }
        (l.round, l.twice, l.h, l.v, l.ver, l.o, l.up, l.clip, l.all, l.own) = (self.round, again, h.0, v, n.ver, q.o, up, clip, all, own);
        all
    }
}
/// Nobody will compare with the lists that it and those in it had: they may hold large pictures.
fn rest(n: &N, round: u32) {
    let n = n.borrow();
    if n.last.borrow().as_ref().is_some_and(|l| l.round == round) { return; }
    let old = n.old.take();
    for o in old.iter().flat_map(|o| o.iter()).chain(n.ops.iter()) { if let Op::Node(c) = o { rest(c, round); } }
}
/// For each new one the old one that it was. The order stays, or things that lie on top of each other would be exchanged.
fn align(old: &[Mark], new: &[Mark]) -> Vec<Option<usize>> {
    let mut pair = vec![None; new.len()];
    let most = old.len().min(new.len());
    let a = (0..most).take_while(|i| old[*i].h == new[*i].h).count();
    let b = (0..most - a).take_while(|i| old[old.len() - 1 - i].h == new[new.len() - 1 - i].h).count();
    for i in 0..a { pair[i] = Some(i); }
    for i in 0..b { pair[new.len() - 1 - i] = Some(old.len() - 1 - i); }
    let (mut j, e) = (a, old.len() - b);
    for i in a..new.len() - b { if let Some(k) = (j..e.min(j + 64)).find(|k| old[*k].h == new[i].h) { pair[i] = Some(k); j = k + 1; } }
    // what says where children are sorted by height paints nothing itself, but it changes the order of the others
    let sorts = |k: &Mark| k.kind == SORT;
    if new.iter().zip(&pair).any(|(k, p)| p.is_none() && sorts(k)) || old.iter().filter(|k| sorts(k)).count() != new.iter().filter(|k| sorts(k)).count() { pair.fill(None); }
    pair
}

/// A few rectangles. When there are too many, those two become one that waste the least.
#[derive(Clone, Default, Debug)]
pub struct Area(pub Vec<IRect>);
const MOST: usize = 12;
fn size(r: &IRect) -> i64 { if r.empty() { 0 } else { r.w() as i64 * r.h() as i64 } }
fn holds(a: &IRect, b: &IRect) -> bool { a.l <= b.l && a.t <= b.t && a.r >= b.r && a.b >= b.b }
impl Area {
    pub fn add(&mut self, r: IRect) {
        if r.empty() || self.0.iter().any(|q| holds(q, &r)) { return; }
        self.0.retain(|q| !holds(&r, q));
        self.0.push(r);
        // the new one with one of the others, as long as it costs nothing
        while let Some((i, j, w)) = self.pair() { if w > 0 && self.0.len() <= MOST { break; } let b = self.0.swap_remove(j); let a = self.0.swap_remove(i); let u = a.union(&b); self.0.retain(|q| !holds(&u, q)); self.0.push(u); }
    }
    fn pair(&self) -> Option<(usize, usize, i64)> {
        let mut best = None;
        for j in 1..self.0.len() { for i in 0..j { let (a, b) = (&self.0[i], &self.0[j]); let w = size(&a.union(b)) - size(a) - size(b); if best.is_none_or(|x: (usize, usize, i64)| w < x.2) { best = Some((i, j, w)); } } }
        best
    }
    pub fn cut(&mut self, r: &IRect) {
        if r.empty() { return; }
        let mut out = vec![];
        for q in self.0.drain(..) {
            let s = q.sect(r);
            if s.empty() { out.push(q); continue; }
            for p in [IRect::new(q.l, q.t, q.r, s.t), IRect::new(q.l, s.b, q.r, q.b), IRect::new(q.l, s.t, s.l, s.b), IRect::new(s.r, s.t, q.r, s.b)] { if !p.empty() { out.push(p); } }
        }
        self.0 = out;
    }
    /// The same pixels, but each of them only once: two threads may not paint one pixel, and one need not do it twice.
    pub fn apart(self) -> Vec<IRect> { let mut out: Vec<IRect> = vec![]; for r in self.0 { let mut x = Area(vec![r]); for q in &out { x.cut(q); } out.extend(x.0); } out }
    pub fn area(&self) -> i64 { self.0.iter().map(size).sum() }
}
/// Pixels that belong to one of the two, but not to both
fn differ(a: &IRect, b: &IRect, f: &mut dyn FnMut(IRect)) {
    if a == b { return; }
    let s = a.sect(b);
    if s.empty() { f(*a); f(*b); return; }
    for q in [a, b] { let mut x = Area(vec![*q]); x.cut(&s); for r in x.0 { f(r); } }
}
/// `copy` gets what lies `v` before it, then `paint` is painted.
#[derive(Default, Debug)]
pub struct Plan { pub v: (i32, i32), pub copy: Vec<IRect>, pub paint: Vec<IRect> }
/// `more`: what has to be painted anyway. `moves`: there is a picture to copy from.
pub fn plan(items: &[Item], full: &IRect, more: &[IRect], moves: bool) -> Plan {
    // which way most of the screen has gone
    // (how far, how many pixels of things, where they are now, where they are and were, how many)
    let mut ways: Vec<((i32, i32), i64, IRect, IRect, u32)> = vec![];
    for i in items.iter().filter(|i| i.d != (0, 0) && i.kind != OTHER) {
        let (r, a) = (i.new.sect(&i.old.by(i.d.0, i.d.1)), i.new.union(&i.old));
        let r = if r.empty() { IRect::default() } else { r };
        match ways.iter_mut().find(|w| w.0 == i.d) { Some(w) => { w.1 += size(&r); w.2 = w.2.union(&r); w.3 = w.3.union(&a); w.4 += 1; } None => if ways.len() < 64 { ways.push((i.d, size(&r), r, a, 1)) } }
    }
    let v = if !moves { (0, 0) } else { ways.iter().max_by_key(|w| size(&w.2).min(w.1)).filter(|w| size(&w.2) * 16 > size(full)).map_or((0, 0), |w| w.0) };
    let mut u = Area::default();
    for r in more { u.add(r.sect(full)); }
    // many things that went the same way are one
    for w in ways.iter().filter(|w| w.4 > 16) { u.add(w.3.sect(full)); }
    for i in items {
        if i.kind == PLAIN || i.kind == SOME && i.d == (0, 0) { differ(&i.old, &i.new, &mut |r| u.add(r.sect(full))); }
        else if i.kind == OTHER || !ways.iter().any(|w| w.0 == i.d && w.4 > 16) { u.add(i.old.sect(full)); u.add(i.new.sect(full)); }
    }
    if v == (0, 0) { return Plan { v, copy: vec![], paint: u.apart() }; }
    let to = ways.iter().find(|w| w.0 == v).unwrap().2.sect(&full.by(v.0, v.1));
    let mut no = Area::default();
    for r in more { no.add(r.sect(&to)); no.add(r.by(v.0, v.1).sect(&to)); }
    for i in items {
        let old = i.old.by(v.0, v.1);
        if i.kind == PLAIN || i.kind == SOME && i.d == v { differ(&old, &i.new, &mut |r| no.add(r.sect(&to))); } else { no.add(old.sect(&to)); no.add(i.new.sect(&to)); }
    }
    let mut c = Area(vec![to]);
    for r in &no.0 { c.cut(r); }
    // splinters are painted
    c.0.retain(|r| r.h() >= 8 && r.w() >= 32);
    for r in &c.0 { u.cut(r); }
    let mut p = Area::default();
    for r in u.0 { p.add(r); }
    Plan { v, copy: c.0, paint: p.apart() }
}
/// At most so many rectangles for one picture
pub const FEW: usize = 16;
/// Not too many of them, and one around all if that is hardly larger: each of them takes a way of its own to the window.
pub fn few(v: Vec<IRect>) -> Vec<IRect> {
    let all = v.iter().fold(IRect::default(), |a, r| a.union(r));
    if v.len() > 1 && (v.iter().map(size).sum::<i64>() * 10 >= size(&all) * 9 || v.len() > FEW) { vec![all] } else { v }
}
/// The same from one memory into another: `to` gets what lies `v` before it, and all else that is not painted now what is there in the last picture.
pub unsafe fn bring(last: *const u8, p: *mut u8, stride: usize, bpp: usize, full: &IRect, plan: &Plan) {
    let go = |r: &IRect, v: (i32, i32)| for y in r.t..r.b {
        let at = |x: i32, y: i32| y as usize * stride + x as usize * bpp;
        std::ptr::copy_nonoverlapping(last.add(at(r.l - v.0, y - v.1)), p.add(at(r.l, y)), r.w() as usize * bpp);
    };
    let mut rest = Area(vec![*full]);
    for r in plan.copy.iter().chain(&plan.paint) { rest.cut(r); }
    for r in &rest.0 { go(r, (0, 0)); }
    for r in &plan.copy { go(r, plan.v); }
}
/// The pixels go to where they are wanted, in the same memory, so that nobody writes over what is still needed.
pub unsafe fn shift(p: *mut u8, stride: usize, bpp: usize, v: (i32, i32), to: &[IRect]) {
    let mut l: Vec<IRect> = to.to_vec();
    let (Some(t), Some(b)) = (l.iter().map(|r| r.t).min(), l.iter().map(|r| r.b).max()) else { return };
    l.sort_by_key(|r| if v.0 > 0 { -r.l } else { r.l });
    let line = |y: i32| for r in l.iter().filter(|r| r.t <= y && y < r.b) { let at = |x: i32, y: i32| p.wrapping_offset(y as isize * stride as isize + x as isize * bpp as isize); std::ptr::copy(at(r.l - v.0, y - v.1), at(r.l, y), r.w() as usize * bpp); };
    if v.1 > 0 { for y in (t..b).rev() { line(y); } } else { for y in t..b { line(y); } }
}
