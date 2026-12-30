//! What every decoder for pictures has in common: the memory of a picture, the promise of one, and
//! when which of them is decoded.
//!
//! A player asks for pictures long before it shows them, and a decoded picture takes most of a
//! megabyte. So a decoder reads everything twice. At once, but only the headers: they say which
//! pictures there are, in which order they are shown and which ones others are made from. What the
//! player gets is a promise. And later the contents, a little ahead of what somebody looks at;
//! until then a picture is a few kilobytes of packed data.
use crate::ghost;
use std::any::Any;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};


thread_local! { static ALIVE: Cell<(usize, usize)> = Default::default(); }
/// Pictures that take memory now, and their bytes
pub fn alive() -> (usize, usize) { ALIVE.with(|a| a.get()) }
/// So many pictures after the one that is looked at are decoded before their time: some take long. Not after the first one: a feed shows that of the
/// next clip and plays it later, or never. Then the player says which picture it is about to show (`want`).
const LEAD: i32 = 2;
/// Bytes of a NAL unit that hold its header for certain
const HEAD: usize = 2048;
/// Packets of MP4 files have lengths where the decoder wants start codes.
pub fn start_codes(d: &[u8], n: usize) -> Vec<u8> {
    let mut o = Vec::with_capacity(d.len() + 16);
    let mut i = 0;
    while i + n <= d.len() {
        let l = d[i..i + n].iter().fold(0usize, |a, b| a << 8 | *b as usize);
        i += n;
        if l == 0 || i + l > d.len() { break; }
        o.extend([0, 0, 0, 1]);
        o.extend(&d[i..i + l]);
        i += l;
    }
    o
}
thread_local! { static ASIDE: Cell<bool> = const { Cell::new(false) }; }
/// As long as this lives, pictures of this thread have memory like any other: a photo that is decoded on a helper, where nobody else may see them
pub struct Aside(bool);
impl Aside { pub fn new() -> Aside { Aside(ASIDE.replace(true)) } }
impl Drop for Aside { fn drop(&mut self) { ASIDE.set(self.0); } }
/// The memory of a picture. It can have an address before it has contents (see ghost.rs).
#[derive(Default)]
pub struct Px { p: Cell<usize>, n: usize, live: Cell<bool>, /* somebody else owns it */ lent: bool }
impl Px {
    pub fn new(n: usize) -> Px { let mut p = Px::default(); p.n = n; p }
    fn place(&self, f: *const Frame) -> usize { if ASIDE.get() { return self.p.get(); } if self.p.get() == 0 { self.p.set(ghost::picture(self.n, f)); } self.p.get() }
    /// It can be written from now on. What is in there means nothing.
    pub fn open(&self, f: *const Frame) {
        if self.live.replace(true) { return; }
        if self.place(f) != 0 { ghost::open(self.p.get()); } else { self.p.set(Box::into_raw(vec![0u8; self.n].into_boxed_slice()) as *mut u8 as usize); }
        ALIVE.with(|a| a.set((a.get().0 + 1, a.get().1 + self.n)));
    }
    pub fn lend(&self) -> Px { Px { p: self.p.clone(), n: self.n, live: self.live.clone(), lent: true } }
}
impl std::ops::Deref for Px { type Target = [u8]; #[inline(always)] fn deref(&self) -> &[u8] { if self.live.get() { unsafe { std::slice::from_raw_parts(self.p.get() as *const u8, self.n) } } else { &[] } } }
impl std::ops::DerefMut for Px { #[inline(always)] fn deref_mut(&mut self) -> &mut [u8] { if self.live.get() { unsafe { std::slice::from_raw_parts_mut(self.p.get() as *mut u8, self.n) } } else { &mut [] } } }
impl Drop for Px {
    fn drop(&mut self) {
        if self.lent || self.p.get() == 0 { return; }
        if self.live.get() { ALIVE.with(|a| a.set((a.get().0 - 1, a.get().1 - self.n))); }
        if ASIDE.get() || !ghost::give(self.p.get()) { unsafe { drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(self.p.get() as *mut u8, self.n))); } }
    }
}
/// A picture: luma, then the two chroma planes, whole macroblocks. Before `look` there may be nothing in it.
#[derive(Default)]
pub struct Frame {
    pub w: usize, pub h: usize, /* V comes before U */ pub vu: bool,
    /// left, top, width and height of the part to show
    pub crop: [usize; 4],
    pub px: Px,
    pub pts: i64, pub full: bool, pub bt709: bool,
    /// starts the stream anew
    pub key: bool,
    pub poc: i32, pub id: u32,
    /// others are made from it
    pub refd: bool,
    /// place in the order of display, -1 while that is open
    pub(crate) seq: Cell<i32>,
    pub(crate) done: Cell<bool>, /* how many `Shot`s there are */ pub(crate) given: Cell<u32>, pub(crate) core: Weak<RefCell<Core>>,
    /// motion, as later pictures need it to guess theirs: whatever the decoder keeps
    pub motion: OnceCell<Box<dyn Any>>,
}
impl Frame {
    /// Somebody looks at this picture: it has to be there now, and the next ones are due soon.
    pub fn look(&self) {
        let c = match self.core.upgrade() { Some(c) => c, None => return };
        let mut c = match c.try_borrow_mut() { Ok(c) => c, Err(_) => return };
        c.shown = c.shown.max(self.seq.get());
        while !self.done.get() && !c.turn(1 << 20, Some(self)) {}
        if !self.done.get() { c.lost(self); }
        c.rest();
    }
    /// The same, if it is not there yet
    pub fn ready(&self) { if !self.done.get() { self.look(); } }
    /// It is about to be looked at.
    pub fn want(&self) { if let Some(Ok(mut c)) = self.core.upgrade().as_ref().map(|c| c.try_borrow_mut()) { c.wanted = c.wanted.max(self.seq.get()); } }
    /// One more who holds this picture
    pub fn shot(&self) -> Rc<Shot> {
        // every picture lives in an Rc
        let f = unsafe { Rc::increment_strong_count(self); Rc::from_raw(self as *const Frame) };
        let c = self.core.upgrade();
        if f.given.get() == 0 && !f.done.get() { if let Some(Ok(mut c)) = c.as_ref().map(|c| c.try_borrow_mut()) { c.owed += 1; } }
        f.given.set(f.given.get() + 1);
        let (crop, full, bt709) = (f.crop, f.full, f.bt709);
        static NO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Rc::new(Shot { f, c, crop, full, bt709, turn: 0, no: NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed) })
    }
    /// Where the samples are, or will be when somebody reads them. 0: nowhere before `look`.
    pub fn at(&self) -> usize { self.px.place(self) }
    /// Size of all three planes
    pub fn bytes(&self) -> usize { self.px.n }
    /// (offset, stride) of a plane: brightness, U, V
    pub fn plane(&self, p: usize) -> (usize, usize) { let (y, c) = (self.w * self.h, self.w / 2); if p == 0 { return (0, self.w); } (if (p == 1) == self.vu { y + c * self.h.div_ceil(2) } else { y }, c) }
    /// The plane that this sample belongs to
    pub fn which(&self, at: usize) -> Option<usize> { (0..3).filter(|k| at >= self.plane(*k).0).max_by_key(|k| self.plane(*k).0).filter(|_| at < self.px.n) }
    /// A picture of w x h that others fill in, as they do with the format YV12: `line` samples from line to line, V before U
    pub fn empty(line: usize, w: usize, h: usize) -> Rc<Frame> {
        let f = Rc::new(Frame { w: line, h, vu: true, crop: [0, 0, w, h], px: Px::new(line * h + line / 2 * h.div_ceil(2) * 2), bt709: wide(w, h), done: Cell::new(true), ..Default::default() });
        f.px.open(&*f);
        f
    }
    /// V and U came in turns behind the brightness: each in its own plane
    pub fn apart(&self) {
        let ((u, c), (v, _)) = (self.plane(1), self.plane(2));
        let n = c * self.h.div_ceil(2);
        let p = self.px.as_ptr() as *mut u8;
        let both = self.px[v..v + 2 * n].to_vec();
        for (i, x) in both.chunks_exact(2).enumerate() { unsafe { (*p.add(v + i), *p.add(u + i)) = (x[0], x[1]); } }
    }
    /// The same picture with 16 bits for a sample, U and V in turns: the upper eight of them
    pub fn coarse(&self, s: &[u16]) {
        let ((u, c), (v, _), y) = (self.plane(1), self.plane(2), self.w * self.h);
        let p = self.px.as_ptr() as *mut u8;
        for (i, x) in s[..y].iter().enumerate() { unsafe { *p.add(i) = (x >> 8) as u8; } }
        for (i, x) in s[y..][..2 * c * self.h.div_ceil(2)].chunks_exact(2).enumerate() { unsafe { (*p.add(u + i), *p.add(v + i)) = ((x[0] >> 8) as u8, (x[1] >> 8) as u8); } }
    }
}
/// What the colours of a video mean that does not say it: big ones follow BT.709
pub fn wide(w: usize, h: usize) -> bool { let (a, z) = (w.min(h), w.max(h)); a > 576 || z > 720 }
/// A picture in the hands of a player. The decoder stays as long as it owes a picture to somebody.
pub struct Shot { f: Rc<Frame>, c: Option<Rc<RefCell<Core>>>, /* the part to show and what its colours mean: whoever shows it may see that differently from the video */ pub crop: [usize; 4], pub full: bool, pub bt709: bool, /* quarters clockwise until it stands upright: the camera was held so */ pub turn: u8, no: u64 }
impl Shot {
    /// No other one ever has this number, whatever lies at the same address later
    pub fn no(&self) -> u64 { self.no }
    pub fn frame(&self) -> &Frame { &self.f }
    /// Only a part of the picture: left, top, width and height
    pub fn part(&self, r: [usize; 4], full: bool, bt709: bool) -> Rc<Shot> {
        let mut s = self.f.shot();
        // chroma has half as many samples
        let (l, t) = (r[0] & !1, r[1] & !1);
        if let Some(s) = Rc::get_mut(&mut s) { s.crop = [l, t, r[2].min(self.f.w - l), r[3].min(self.f.h - t)]; s.full = full; s.bt709 = bt709; }
        s
    }
    /// The same, to be shown turned by so many quarters
    pub fn turned(&self, turn: u8) -> Rc<Shot> { let mut s = self.part(self.crop, self.full, self.bt709); if let Some(s) = Rc::get_mut(&mut s) { s.turn = turn & 3; } s }
    /// Width and height as it is seen
    pub fn seen(&self) -> (usize, usize) { let [_, _, w, h] = self.crop; if self.turn & 1 != 0 { (h, w) } else { (w, h) } }
}
#[cfg(test)]
impl Shot {
    /// A picture out of nothing: (plane, column, line)
    pub fn made(w: usize, h: usize, crop: [usize; 4], v: impl Fn(usize, usize, usize) -> u8) -> Rc<Shot> {
        let mut rc = Rc::new(Frame { w, h, crop, px: Px::new(w * h * 3 / 2), done: Cell::new(true), ..Default::default() });
        rc.px.open(&*rc);
        let f = Rc::get_mut(&mut rc).unwrap();
        for p in 0..3 { let (o, st) = f.plane(p); let k = (p > 0) as usize; for y in 0..h >> k { for x in 0..w >> k { f.px[o + y * st + x] = v(p, x, y); } } }
        rc.shot()
    }
}
impl std::ops::Deref for Shot { type Target = Frame; fn deref(&self) -> &Frame { &self.f } }
impl Drop for Shot {
    fn drop(&mut self) {
        // seen, or not wanted at all: the next ones are due either way
        let f = &self.f;
        f.given.set(f.given.get() - 1);
        if let Some(Ok(mut c)) = self.c.as_ref().map(|c| c.try_borrow_mut()) { c.shown = c.shown.max(f.seq.get()); if f.given.get() == 0 && !f.done.get() { c.owed -= 1; } c.rest(); }
    }
}
#[derive(Default, Clone, Copy, PartialEq)]
pub enum Job { /* headers, to say what comes */ Plan, #[default] Decode, /* headers, of a picture that nobody needs */ Pass }
/// What a `Reader` tells the others
#[derive(Default)]
pub struct Told {
    pub job: Job, core: Weak<RefCell<Core>>,
    /// pictures that wait for their place in the order of display, that have it, and all as they come in the stream
    pub wait: Vec<Rc<Frame>>, pub out: VecDeque<Rc<Frame>>, due: VecDeque<Rc<Frame>>,
    lost: Vec<Rc<Frame>>,
    /// how many pictures there were, and units that could not be decoded
    pub ids: u32, pub bad: u32,
}
impl Told {
    /// The headers make a promise of a picture.
    pub fn promise(&mut self, mut f: Frame) -> Rc<Frame> { f.core = self.core.clone(); f.seq = Cell::new(-1); let f = Rc::new(f); self.due.push_back(f.clone()); f }
    /// The promise that belongs to picture `ids`, or `other` if there is none. What was promised before and did not come stays grey.
    pub fn promised(&mut self, other: impl FnOnce() -> Frame) -> Rc<Frame> {
        while let Some(f) = self.due.front() { if f.id > self.ids { break; } let f = self.due.pop_front().unwrap(); if f.id == self.ids { return f; } self.lost.push(f); }
        let mut f = other();
        f.seq = Cell::new(-1);
        Rc::new(f)
    }
    /// It is decoded.
    pub fn kept(&mut self, f: &Rc<Frame>) { f.done.set(true); self.out.push_back(f.clone()); }
    /// Hand out pictures in the order of their time until only `keep` are waiting.
    pub fn show(&mut self, keep: usize) {
        while self.wait.len() > keep { let k = (0..self.wait.len()).min_by_key(|i| self.wait[*i].poc).unwrap(); self.out.push_back(self.wait.swap_remove(k)); }
    }
}
/// Somebody who understands the units of a stream. There are two of the same kind in a decoder: one reads the headers in advance, the other one does the work.
pub trait Reader {
    fn told(&mut self) -> &mut Told;
    fn heard(&self) -> &Told;
    /// Another one; if it is to go on with the same stream, it knows the parameter sets.
    fn fresh(&self, same: bool) -> Box<dyn Reader>;
    /// So much of a unit is enough to know its header.
    fn head(&self, _: &[u8]) -> usize { HEAD }
    /// Read a unit; after that there may be a slice to decode.
    fn nal(&mut self, d: &[u8], pts: i64) -> Option<()>;
    /// Is this the first slice of a picture?
    fn first(&self, d: &[u8]) -> bool;
    /// Decode about `n` blocks of 16x16 of the slice. True if nothing of it is left.
    fn step(&mut self, n: &mut usize) -> bool;
    /// The promise that is being kept
    fn now(&self) -> Option<&Rc<Frame>>;
    /// The picture is complete.
    fn finish(&mut self);
    fn size(&self) -> Option<(usize, usize, [usize; 4])>;
}
pub struct Core {
    plan: Box<dyn Reader>, real: Box<dyn Reader>,
    todo: VecDeque<(Vec<u8>, i64, bool)>, // NAL units; the last one of an access unit is marked
    /// places in the order of display that were given out, and the last one that somebody has looked at
    n: i32, shown: i32,
    /// the last one that somebody is about to look at
    wanted: i32,
    /// pictures in other hands that are not decoded yet; nobody brings more input
    owed: usize, closed: bool,
}
pub struct Decoder { c: Rc<RefCell<Core>> }

impl Drop for Decoder { fn drop(&mut self) { self.close(); } }
impl Decoder {
    /// H.264
    pub fn new() -> Decoder { Decoder::with(crate::h264::reader()) }
    /// H.265
    pub fn hevc() -> Decoder { Decoder::with(crate::h265::reader()) }
    fn with(r: Box<dyn Reader>) -> Decoder {
        Decoder { c: Rc::new_cyclic(|w| {
            let mut plan = r.fresh(true);
            plan.told().job = Job::Plan;
            plan.told().core = w.clone();
            RefCell::new(Core { plan, real: r, todo: VecDeque::new(), n: 0, shown: -1, wanted: -1, owed: 0, closed: false })
        }) }
    }
    fn close(&mut self) { let mut c = self.c.borrow_mut(); c.closed = true; c.plan = c.plan.fresh(false); c.rest(); }
    /// One access unit with start codes. Parameter sets alone are fine too.
    pub fn push(&mut self, d: &[u8], pts: i64) {
        let mut at = vec![];
        let mut i = 0;
        while i + 3 <= d.len() { if d[i + 2] > 1 { i += 3; } else if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 { at.push(i + 3); i += 3; } else { i += 1; } }
        let mut c = self.c.borrow_mut();
        for (k, s) in at.iter().enumerate() {
            let mut e = if k + 1 < at.len() { at[k + 1] - 3 } else { d.len() };
            while e > *s && d[e - 1] == 0 { e -= 1; }
            if e <= *s { continue; }
            let h = c.plan.head(&d[*s..e]);
            c.plan.nal(&d[*s..e.min(*s + h)], pts);
            if k + 1 == at.len() { c.plan.finish(); }
            c.todo.push_back((d[*s..e].to_vec(), pts, k + 1 == at.len()));
        }
        c.order();
    }
    /// Size of the pictures to come: whole, and the part to show.
    pub fn size(&self) -> Option<(usize, usize, [usize; 4])> { self.c.borrow().plan.size() }
    /// The next picture in the order of display, or the promise of it
    pub fn frame(&mut self) -> Option<Rc<Shot>> {
        let f = self.c.borrow_mut().plan.told().out.pop_front()?;
        Some(f.shot())
    }
    /// Units that could not be decoded
    pub fn bad(&self) -> u32 { self.c.borrow().real.heard().bad }
    /// Forget everything but the parameter sets (a jump in the stream). Pictures in other hands stay what they are.
    pub fn flush(&mut self) { let n = Decoder::with(self.c.borrow().plan.fresh(true)); *self = n; }
    /// No more input: show what is left.
    pub fn drain(&mut self) { let mut c = self.c.borrow_mut(); c.plan.finish(); c.plan.told().show(0); c.order(); }
    /// Is there something that `work` should do now?
    pub fn due(&self) -> bool { self.c.borrow().next(None) }
    /// Decode up to `n` macroblocks of what is due. True when that is done.
    pub fn work(&mut self, n: usize) -> bool { self.c.borrow_mut().turn(n, None) }
}
impl Core {
    /// Hand on what the headers have told.
    fn order(&mut self) {
        self.real.told().due.append(&mut self.plan.told().due);
        for f in &self.plan.heard().out { if f.seq.get() < 0 { f.seq.set(self.n); self.n += 1; } }
    }
    /// Is there something to do now, or for `f`?
    fn next(&self, f: Option<&Frame>) -> bool {
        let r = self.real.now();
        let due = &self.real.heard().due;
        if let Some(f) = f { return !f.done.get() && (r.is_some() || !self.todo.is_empty()); }
        // the first picture is enough as long as nobody looks at the others
        let end = self.wanted.max(if self.shown <= 0 { 0 } else { self.shown + LEAD });
        let soon = |f: &Rc<Frame>| (0..=end).contains(&f.seq.get()) && !f.done.get();
        r.map_or(false, soon) || due.iter().any(soon) || /* parameters */ due.is_empty() && r.is_none() && !self.todo.is_empty()
    }
    /// Without input, and without anybody who waits for a picture, nothing is needed any more.
    fn rest(&mut self) { if self.closed && self.owed == 0 { self.todo = VecDeque::new(); self.real = self.real.fresh(false); } }
    fn turn(&mut self, mut n: usize, f: Option<&Frame>) -> bool {
        loop {
            if !self.next(f) { return true; }
            let r = &mut self.real;
            if !r.step(&mut n) { return false; }
            if r.now().is_some() && self.todo.front().map_or(false, |t| t.0.is_empty()) {
                self.todo.pop_front();
                r.finish();
                self.kept();
                continue;
            }
            let (d, pts, last) = match self.todo.pop_front() { Some(x) => x, None => return true };
            if d.is_empty() { continue; }
            // the first slice of the next picture
            if r.heard().job == Job::Pass && r.now().is_some() && r.first(&d) { r.finish(); }
            // a picture that came too late for the player, and that no other one is made from
            let t = r.heard();
            if r.now().is_none() && t.due.front().map_or(false, |f| f.id == t.ids + 1 && !f.refd && (0..=self.shown).contains(&f.seq.get()) && Rc::strong_count(f) == 1) { r.told().job = Job::Pass; }
            let h = if r.heard().job == Job::Pass { r.head(&d).min(d.len()) } else { d.len() };
            if r.nal(&d[..h], pts).is_none() { r.told().bad += 1; }
            if last { if r.now().is_some() { self.todo.push_front((vec![], 0, false)); } else { r.told().job = Job::Decode; } }
            self.kept();
        }
    }
    /// Promises that were kept
    fn kept(&mut self) { for f in std::mem::take(&mut self.real.told().out) { if f.given.get() > 0 { self.owed -= 1; } } for f in std::mem::take(&mut self.real.told().lost) { self.lost(&f); } }
    /// There is nothing from which this picture could be made: it stays grey.
    fn lost(&mut self, f: &Frame) { f.px.open(f); unsafe { std::ptr::write_bytes(f.px.p.get() as *mut u8, 128, f.px.n); } f.done.set(true); if f.given.get() > 0 { self.owed -= 1; } }
}
