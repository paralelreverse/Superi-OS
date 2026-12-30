//! Colours, shaders, filters and blend modes. Pixels are premultiplied RGBA.
use super::font::Face;
use super::geom::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[inline(always)]
pub fn mul(a: u32, b: u32) -> u32 { let t = a * b + 128; (t + (t >> 8)) >> 8 }
/// All four channels times a / 255.
#[inline(always)]
pub fn scale(p: u32, a: u32) -> u32 {
    let rb = (p & 0xff00ff) * a + 0x800080;
    let ag = (p >> 8 & 0xff00ff) * a + 0x800080;
    ((rb + (rb >> 8 & 0xff00ff)) >> 8 & 0xff00ff) | ((ag + (ag >> 8 & 0xff00ff)) & 0xff00ff00)
}
#[inline(always)]
pub fn over(d: u32, s: u32) -> u32 { let a = s >> 24; if a == 255 { s } else { s + scale(d, 255 - a) } }
/// ARGB, straight alpha -> pixel
#[inline]
pub fn premul(c: u32) -> u32 { let a = c >> 24; let (r, g, b) = (c >> 16 & 255, c >> 8 & 255, c & 255); if a == 255 { return r | g << 8 | b << 16 | 0xff00_0000; } mul(r, a) | mul(g, a) << 8 | mul(b, a) << 16 | a << 24 }
/// pixel -> ARGB, straight alpha
#[inline]
pub fn unpremul(p: u32) -> u32 { let a = p >> 24; let (r, g, b) = (p & 255, p >> 8 & 255, p >> 16 & 255); if a == 0 { return 0; } if a == 255 { return a << 24 | r << 16 | g << 8 | b; } let f = |v: u32| ((v * 255 + a / 2) / a).min(255); a << 24 | f(r) << 16 | f(g) << 8 | f(b) }

pub const CLEAR: u8 = 0; pub const SRC: u8 = 1; pub const SRC_OVER: u8 = 3; pub const DST_IN: u8 = 6;

/// Porter-Duff and separable modes; numbers are SkBlendMode's.
pub fn blend(m: u8, s: u32, d: u32) -> u32 {
    let (sa, da) = (s >> 24, d >> 24);
    let pd = |fs: u32, fd: u32| -> u32 { let (x, y) = (scale(s, fs), scale(d, fd)); let mut r = 0; for k in 0..4 { r |= ((x >> (k * 8) & 255) + (y >> (k * 8) & 255)).min(255) << (k * 8); } r };
    match m {
        0 => 0, 1 => s, 2 => d, 3 => over(d, s), 4 => over(s, d),
        5 => scale(s, da), 6 => scale(d, sa), 7 => scale(s, 255 - da), 8 => scale(d, 255 - sa),
        9 => pd(da, 255 - sa), 10 => pd(255 - da, sa), 11 => pd(255 - da, 255 - sa), 12 => pd(255, 255),
        13 => { let mut r = 0; for k in 0..4 { r |= mul(s >> (k * 8) & 255, d >> (k * 8) & 255) << (k * 8); } r }
        14 => { let mut r = 0; for k in 0..4 { let (a, b) = (s >> (k * 8) & 255, d >> (k * 8) & 255); r |= (a + b - mul(a, b)) << (k * 8); } r }
        25..=28 => nonsep(m, s, d),
        _ => {
            let (saf, daf) = (sa as f32 / 255., da as f32 / 255.);
            let ra = saf + daf - saf * daf;
            let mut r = ((ra * 255. + 0.5) as u32) << 24;
            for k in 0..3 {
                let (sc, dc) = ((s >> (k * 8) & 255) as f32 / 255., (d >> (k * 8) & 255) as f32 / 255.);
                let plain = sc * (1. - daf) + dc * (1. - saf);
                let v = match m {
                    15 => plain + if 2. * dc <= daf { 2. * sc * dc } else { saf * daf - 2. * (daf - dc) * (saf - sc) },
                    16 => sc + dc - (sc * daf).max(dc * saf),
                    17 => sc + dc - (sc * daf).min(dc * saf),
                    18 => if dc == 0. { sc * (1. - daf) } else if sc >= saf { saf * daf + plain } else { saf * daf.min(dc * saf / (saf - sc)) + plain },
                    19 => if dc >= daf { saf * daf + plain } else if sc == 0. { dc * (1. - saf) } else { saf * (daf - daf.min((daf - dc) * saf / sc)) + plain },
                    20 => plain + if 2. * sc <= saf { 2. * sc * dc } else { saf * daf - 2. * (daf - dc) * (saf - sc) },
                    21 => { let m = if daf > 0. { dc / daf } else { 0. }; if 2. * sc <= saf { dc * (saf + (2. * sc - saf) * (1. - m)) + plain } else { let g = if 4. * dc <= daf { ((16. * m - 12.) * m + 4.) * m } else { m.sqrt() }; dc * saf + daf * (2. * sc - saf) * (g - m) + plain } }
                    22 => sc + dc - 2. * (sc * daf).min(dc * saf),
                    23 => sc + dc - 2. * sc * dc,
                    24 => sc * dc + plain,
                    _ => sc + dc * (1. - saf),
                };
                r |= ((v.clamp(0., ra) * 255. + 0.5) as u32) << (k * 8);
            }
            r
        }
    }
}
fn nonsep(m: u8, s: u32, d: u32) -> u32 {
    let f = |p: u32| { let c = unpremul(p); [(c >> 16 & 255) as f32 / 255., (c >> 8 & 255) as f32 / 255., (c & 255) as f32 / 255.] };
    let (cs, cb) = (f(s), f(d));
    let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let sat = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    let set_lum = |c: [f32; 3], l: f32| { let d = l - lum(c); let mut c = c.map(|v| v + d); let l = lum(c); let n = c[0].min(c[1]).min(c[2]); let x = c[0].max(c[1]).max(c[2]); if n < 0. { c = c.map(|v| l + (v - l) * l / (l - n)); } if x > 1. { c = c.map(|v| l + (v - l) * (1. - l) / (x - l)); } c };
    let set_sat = |c: [f32; 3], s: f32| { let n = c[0].min(c[1]).min(c[2]); let x = c[0].max(c[1]).max(c[2]); if x > n { c.map(|v| (v - n) * s / (x - n)) } else { [0.; 3] } };
    let r = match m { 25 => set_lum(set_sat(cs, sat(cb)), lum(cb)), 26 => set_lum(set_sat(cb, sat(cs)), lum(cb)), 27 => set_lum(cs, lum(cb)), _ => set_lum(cb, lum(cs)) };
    let (sa, da) = ((s >> 24) as f32 / 255., (d >> 24) as f32 / 255.);
    let ra = sa + da - sa * da;
    let mut o = ((ra * 255. + 0.5) as u32) << 24;
    for k in 0..3 { let v = (1. - da) * sa * cs[k] + (1. - sa) * da * cb[k] + sa * da * r[k]; o |= ((v.clamp(0., 1.) * 255. + 0.5) as u32) << (k * 8); }
    o
}

// ---- bitmaps ----
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fmt { A8, Rgb565, Argb4444, Rgba, Yuv, F16 }
impl Fmt { pub fn bpp(self) -> usize { match self { Fmt::A8 | Fmt::Yuv => 1, Fmt::Rgba => 4, Fmt::F16 => 8, _ => 2 } } }
/// Bytes of all pictures together: the collector sees only the small objects of Java they belong to
pub static PIXELS: AtomicUsize = AtomicUsize::new(0);
/// The pixels of a picture, which are counted as long as they are there
#[derive(Default, PartialEq)]
pub struct Px(Vec<u8>);
impl Px { /* the bytes themselves, for something else */ pub fn out(&mut self) -> Vec<u8> { let v = std::mem::take(&mut self.0); PIXELS.fetch_sub(v.len(), Relaxed); v }
    pub fn free(&mut self) { let v = std::mem::take(&mut self.0); if v.capacity() > 0 { PIXELS.fetch_sub(v.len(), Relaxed); crate::mem::leave(v); } } }
impl From<Vec<u8>> for Px { fn from(v: Vec<u8>) -> Px { PIXELS.fetch_add(v.len(), Relaxed); Px(v) } }
impl Drop for Px { fn drop(&mut self) { self.free(); } }
impl std::ops::Deref for Px { type Target = [u8]; #[inline] fn deref(&self) -> &[u8] { &self.0 } }
impl std::ops::DerefMut for Px { #[inline] fn deref_mut(&mut self) -> &mut [u8] { &mut self.0 } }
/// What a photo can be made of once more: the file as it was decoded, and how that was done. A JPEG is thirty times smaller than its pixels, packed they are three times smaller
pub struct Source { d: Arc<Vec<u8>>, make: Make, /* somebody else is at it already */ early: RefCell<Option<Arc<Early>>> }
type Make = Arc<dyn Fn(&[u8]) -> Option<Bmp> + Send + Sync>;
/// Pixels that a helper makes before anybody asks for them
struct Early { at: Mutex<Stage>, done: Condvar }
enum Stage { /* nobody has begun, and whoever comes first does it */ Open, Taken, Here(Option<Vec<u8>>) }
impl Early {
    fn stage(&self) -> MutexGuard<'_, Stage> { self.at.lock().unwrap_or_else(|e| e.into_inner()) }
    /// What has come of it, after a wait if it must be. None: there is nothing, and nobody makes it any more
    fn take(&self) -> Option<Vec<u8>> {
        let mut s = self.stage();
        while let Stage::Taken = *s { s = self.done.wait(s).unwrap_or_else(|e| e.into_inner()); }
        match std::mem::replace(&mut *s, Stage::Here(None)) { Stage::Here(v) => v, _ => None }
    }
}
/// The pixels of a bitmap. Those of a photo that nobody has drawn for a while may be `gone`: whoever asks for them, in whatever way, gets them anew. Who wants to
/// change them takes them out of that for good.
pub struct Pixels { px: RefCell<Px>, from: RefCell<Option<Box<Source>>>, gone: AtomicBool, /* the picture (`TURN`) in which it was asked for the last time */ used: AtomicU32, /* and in which it was right beneath a page that hides it */ under: AtomicU32, /* bytes, wherever they are */ n: std::cell::Cell<usize> }
/// For tests (TINYDROID_PHOTOS=0): small ones, too, and they go as soon as nobody holds them
pub static EAGER: AtomicBool = AtomicBool::new(false);
/// Pictures so far
pub static TURN: AtomicU32 = AtomicU32::new(0);
/// Photos that were let go, those that came back while somebody waited, and how long that took (us); those that a helper had ready in time
pub static AGAIN: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
/// Bytes of pixels that are gone at this moment, and of the files that are kept for that
pub static GONE: AtomicUsize = AtomicUsize::new(0);
pub static KEPT: AtomicUsize = AtomicUsize::new(0);
impl Drop for Source { fn drop(&mut self) { KEPT.fetch_sub(self.d.len(), Relaxed); } }
impl Pixels {
    fn new(v: Vec<u8>) -> Pixels { Pixels { n: std::cell::Cell::new(v.len()), px: RefCell::new(v.into()), from: Default::default(), gone: AtomicBool::new(false), used: AtomicU32::new(TURN.load(Relaxed)), under: AtomicU32::new(TURN.load(Relaxed).wrapping_sub(1 << 20)) } }
    /// Somebody looks at it in this picture.
    pub fn stamp(&self) { self.used.store(TURN.load(Relaxed), Relaxed); }
    #[cfg(test)]
    pub fn is_gone(&self) -> bool { self.gone.load(Relaxed) }
    pub fn cover(&self) { self.under.store(TURN.load(Relaxed), Relaxed); }
    pub fn covered(&self) -> u32 { self.under.load(Relaxed) }
    pub fn used(&self) -> u32 { self.used.load(Relaxed) }
    /// How many bytes they are; nobody has to bring them for that.
    pub fn len(&self) -> usize { if self.gone.load(Relaxed) { self.n.get() } else { unsafe { (&*self.px.as_ptr()).0.len() } } }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
    #[inline]
    fn here(&self) { self.stamp(); if self.gone.load(Acquire) { self.fetch(); } }
    #[cold]
    fn fetch(&self) {
        // several painters may come at once
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if !self.gone.load(Acquire) { return; }
        let t = crate::gl::show::now();
        let v = unsafe { &*self.from.as_ptr() }.as_ref().and_then(|s| s.early.take().and_then(|e| e.take()).or_else(|| Some((s.make)(&s.d)?.px.take().out())));
        self.put(v);
        AGAIN[1].fetch_add(1, Relaxed);
        AGAIN[2].fetch_add((crate::gl::show::now().saturating_sub(t) / 1000) as usize, Relaxed);
    }
    /// They are there again.
    fn put(&self, v: Option<Vec<u8>>) {
        // (it was a picture the first time, so it is one now)
        unsafe { *self.px.as_ptr() = v.filter(|v| v.len() == self.n.get()).unwrap_or_else(|| vec![0; self.n.get()]).into(); }
        GONE.fetch_sub(self.n.get(), Relaxed);
        self.gone.store(false, Release);
    }
    /// Somebody is about to look at a photo whose pixels are gone: this makes them, on whatever thread. None: there is nothing to do, or somebody does it already.
    pub fn early(&self) -> Option<Box<dyn FnOnce() + Send>> {
        if !self.gone.load(Relaxed) { return None; }
        let f = self.from.try_borrow().ok()?;
        let s = f.as_ref()?;
        if s.early.borrow().is_some() { return None; }
        let e = Arc::new(Early { at: Mutex::new(Stage::Open), done: Condvar::new() });
        *s.early.borrow_mut() = Some(e.clone());
        let (d, make, e) = (s.d.clone(), s.make.clone(), Arc::downgrade(&e));
        Some(Box::new(move || {
            // the photo may be gone altogether, or have its pixels by now
            let Some(e) = e.upgrade() else { return };
            { let mut s = e.stage(); if !matches!(*s, Stage::Open) { return; } *s = Stage::Taken; }
            let v = crate::a64::trap::tried(|| make(&d).map(|b| b.px.take().out())).flatten();
            *e.stage() = Stage::Here(v);
            e.done.notify_all();
        }))
    }
    /// Nobody has time for that: it is as if it had not been asked for.
    pub fn late(&self) { if let Ok(Some(s)) = self.from.try_borrow().as_deref() { *s.early.borrow_mut() = None; } }
    /// What a helper has made is taken over. Only between two pictures
    pub fn land(&self) -> bool {
        if !self.gone.load(Relaxed) { return false; }
        let v = {
            let Ok(f) = self.from.try_borrow() else { return false };
            let Some(s) = f.as_ref() else { return false };
            let mut e = s.early.borrow_mut();
            if !e.as_ref().is_some_and(|e| matches!(*e.stage(), Stage::Here(_))) { return false; }
            e.take().and_then(|e| e.take())
        };
        // (it did not work: whoever wants to see it tries once more)
        if v.is_none() { return false; }
        self.put(v);
        self.stamp();
        AGAIN[3].fetch_add(1, Relaxed);
        true
    }
    pub fn borrow(&self) -> std::cell::Ref<'_, Px> { self.here(); self.px.borrow() }
    pub fn borrow_mut(&self) -> std::cell::RefMut<'_, Px> { self.here(); self.forget(); self.px.borrow_mut() }
    /// Only to read
    pub fn as_ptr(&self) -> *const Px { self.here(); self.px.as_ptr() }
    pub fn take(&self) -> Px { std::mem::take(&mut *self.borrow_mut()) }
    /// Nobody needs them any more.
    pub fn free(&self) { self.forget(); if self.gone.swap(false, Relaxed) { GONE.fetch_sub(self.n.get(), Relaxed); } else { self.px.borrow_mut().free(); } }
    /// They stay from now on.
    fn forget(&self) { if let Ok(mut f) = self.from.try_borrow_mut() { *f = None; } }
    /// `make` makes the same pixels of `d` whenever it is asked. Only for a file that is much smaller than what packing them would leave
    pub fn from(&self, d: Vec<u8>, make: Box<dyn Fn(&[u8]) -> Option<Bmp> + Send + Sync>) {
        if !EAGER.load(Relaxed) && (self.len() < 1 << 18 || d.len() > self.len() / 10) { return; }
        let mut d = d;
        d.shrink_to_fit();
        KEPT.fetch_add(d.len(), Relaxed);
        *self.from.borrow_mut() = Some(Box::new(Source { d: d.into(), make: make.into(), early: Default::default() }));
    }
    pub fn again(&self) -> bool { self.from.try_borrow().is_ok_and(|f| f.is_some()) }
    /// Let them go, if they can come back. Only between two pictures, when no other thread looks at them.
    pub fn leave(&self) -> bool {
        if self.gone.load(Relaxed) || !self.again() { return false; }
        let Ok(mut p) = self.px.try_borrow_mut() else { return false };
        self.n.set(p.len());
        p.free();
        GONE.fetch_add(self.n.get(), Relaxed);
        AGAIN[0].fetch_add(1, Relaxed);
        self.gone.store(true, Release);
        true
    }
}
impl Drop for Pixels { fn drop(&mut self) { if *self.gone.get_mut() { GONE.fetch_sub(self.n.get(), Relaxed); } } }
pub struct Bmp { pub yuv: Option<Rc<crate::h264::Shot>>, /* a frame of OpenGL that is drawn when somebody looks */ pub gl: Option<Rc<crate::gl::show::Frame>>, pub w: i32, pub h: i32, pub fmt: Fmt, pub px: Pixels, pub opaque: std::cell::Cell<bool>, pub immutable: std::cell::Cell<bool>, pub gen: std::cell::Cell<u32>, pub premul: std::cell::Cell<bool>, /* it is 565 only to be smaller: the app has asked for more */ pub lean: std::cell::Cell<bool>, /* Config.HARDWARE: an app cannot look at its pixels */ pub hard: std::cell::Cell<bool>, /* what its numbers mean (space.rs): one of ColorSpace.Named, or 100 and more for others */ pub space: std::cell::Cell<u8>, /* bytes that there were before it became smaller (Bitmap.reconfigure) */ pub room: std::cell::Cell<usize>, /* somebody wants it smooth when it is shown small: only remembered */ pub mip: std::cell::Cell<bool> }
/// Whoever packs memory that nobody needs gets to know what is about to be read: first address and bytes. It says whether it stays packed; then `READ` copies whole
/// pages out of there: address, how many, and to where
static NEED: AtomicUsize = AtomicUsize::new(0);
static READ: AtomicUsize = AtomicUsize::new(0);
type Need = fn(usize, usize, bool) -> bool;
type Read = fn(usize, usize, *mut u8);
pub fn need_by(f: Need, r: Read) { READ.store(r as usize, Relaxed); NEED.store(f as usize, Relaxed); }
/// And who is told that a photo is done, or that nobody has drawn it for a while: address, bytes, whether somebody may be about to come for it
static DONE: AtomicUsize = AtomicUsize::new(0);
pub fn done_by(f: fn(usize, usize, bool)) { DONE.store(f as usize, Relaxed); }
/// Somebody else is about to use `n` bytes from here on: what is packed of them comes back now. (Later that would stop everybody who is at work on Windows, for each page)
pub fn need(a: usize, n: usize) { let f = NEED.load(Relaxed); if f != 0 && n > 0 { let f: Need = unsafe { std::mem::transmute(f) }; f(a, n, false); } }
/// The same for small things, of which there are many
pub fn touch<T>(l: &[T]) { let (p, n) = (l.as_ptr() as *const u8, std::mem::size_of_val(l)); if n > 0 { unsafe { for i in (0..n).step_by(4096) { p.add(i).read_volatile(); } p.add(n - 1).read_volatile(); } } }
/// Lines of a packed photo while it is drawn. A list that moves needs each line of a photo once, when it comes in at the edge; so its pages need not come back for
/// that, which takes ten times as long as to unpack them. `of`: where the photo is (0: none is drawn that way), `b` has room for the pages from `at` on, and `has` a
/// bit for each of them that is there: of a photo that is drawn much smaller not every page is looked at.
#[derive(Default)]
struct Band { of: usize, at: usize, has: u64, b: Vec<u8> }
const PAGE: usize = 4096;
/// So many pages at a time: little enough to stay in the cache
const PART: usize = 32;
thread_local! { static BAND: RefCell<Band> = Default::default(); }
/// As long as this is there, `Shader::row` may look into the band.
#[must_use]
pub struct Through(());
impl Drop for Through { fn drop(&mut self) { super::again::end(); let _ = BAND.try_with(|b| { let mut b = b.borrow_mut(); b.of = 0; if b.b.len() > 2 * PART * PAGE { b.b = vec![]; } }); } }
/// Where line `v` begins, of `n` that are read together, in a photo at `px` whose lines take `st` bytes; `up`: the next ones that are asked for lie above.
fn through(px: &[u8], v: usize, n: usize, st: usize, up: bool) -> *const u8 {
    BAND.with(|b| {
        let b = &mut *b.borrow_mut();
        let from = px[v * st..].as_ptr();
        if b.of != px.as_ptr() as usize { return from; }
        let (from, to) = (from as usize, (px.as_ptr() as usize + px.len()).min(px.as_ptr() as usize + (v + n) * st));
        let (a, e) = (from & !(PAGE - 1), (to + PAGE - 1) & !(PAGE - 1));
        let much = (e - a) / PAGE;
        let long = PART.max(much);
        if b.has == 0 || a < b.at || e > b.at + long * PAGE {
            b.at = if up { e.saturating_sub(long * PAGE) } else { a };
            b.has = 0;
            // (who unpacks may write a little too much)
            let room = (long + 2) * PAGE;
            if b.b.len() < room { b.b = vec![0; room]; }
        }
        let to = Band::start(&b.b);
        let f: Read = unsafe { std::mem::transmute(READ.load(Relaxed)) };
        // lines longer than all of this: not worth to remember
        if long > PART { f(a, much, (to + a - b.at) as *mut u8); } else {
            // (what is written too much goes into the page behind)
            let k = (a - b.at) / PAGE;
            let (mut i, e) = (k, k + much);
            while i < e {
                if b.has >> i & 1 != 0 { i += 1; continue; }
                let mut m = i + 1;
                while m < e && b.has >> m & 1 == 0 { m += 1; }
                f(b.at + i * PAGE, m - i, (to + i * PAGE) as *mut u8);
                for q in i..m { b.has |= 1 << q; }
                i = m;
            }
        }
        // as far behind the start of a page as in the photo
        (to + from - b.at) as *const u8
    })
}
impl Band { fn start(b: &[u8]) -> usize { (b.as_ptr() as usize + PAGE - 1) & !(PAGE - 1) } }
impl Bmp {
    /// Lines `a` to `e` are about to be read. A photo that was not on the screen for a while is packed, and its pages come back together for a fraction of what it takes
    /// when each of them has to be missed first. (In a small picture that is soon over)
    pub fn need(&self, a: i32, e: i32) { self.wants(a, e, false); }
    /// A photo that was just decoded, and memory is short: it may be packed right now. It is drawn from there as well, and a list that is thrown gets ten of them in a second.
    pub fn soon(&self) { self.pack(true) }
    /// The same without a wait, for one that is not on the screen any more
    pub fn away(&self) { if !self.px.gone.load(Relaxed) { self.pack(false) } }
    fn pack(&self, wait: bool) {
        // (that is no look at it)
        let (d, f): (&[u8], _) = (unsafe { &*self.px.px.as_ptr() }, DONE.load(Relaxed));
        if d.len() >= 1 << 18 && f != 0 && matches!(self.fmt, Fmt::Rgba | Fmt::Rgb565) { let f: fn(usize, usize, bool) = unsafe { std::mem::transmute(f) }; f(d.as_ptr() as usize, d.len(), wait); }
    }
    /// `lines`: whoever reads them does so line by line, from one end to the other, and asks `through` for each.
    fn wants(&self, a: i32, e: i32, lines: bool) {
        let d: &[u8] = unsafe { &*self.px.as_ptr() };
        let f = NEED.load(Relaxed);
        if d.len() < 1 << 16 || f == 0 { return; }
        let line = |y: i32| (y.clamp(0, self.h) as usize * self.stride()).min(d.len());
        let (a, e) = (line(a), line(e));
        let f: Need = unsafe { std::mem::transmute(f) };
        if a < e && f(d.as_ptr() as usize + a, e - a, lines) { BAND.with(|b| { let mut b = b.borrow_mut(); (b.of, b.has) = (d.as_ptr() as usize, 0); }); }
    }
    pub fn new(w: i32, h: i32, fmt: Fmt) -> Bmp { Bmp::with(w, h, fmt, vec![0; w as usize * h as usize * fmt.bpp()]) }
    pub fn with(w: i32, h: i32, fmt: Fmt, px: Vec<u8>) -> Bmp { Bmp { yuv: None, gl: None, w, h, fmt, px: Pixels::new(px), opaque: std::cell::Cell::new(fmt == Fmt::Rgb565), immutable: Default::default(), gen: Default::default(), premul: std::cell::Cell::new(true), lean: Default::default(), hard: Default::default(), space: Default::default(), room: Default::default(), mip: Default::default() } }
    /// A decoded picture, as it is.
    pub fn video(f: Rc<crate::h264::Shot>) -> Bmp { let (w, h) = f.seen(); let mut b = Bmp::with(w as i32, h as i32, Fmt::Yuv, vec![]); b.opaque.set(true); b.yuv = Some(f); b }
    pub fn drawn(f: Rc<crate::gl::show::Frame>, solid: bool) -> Bmp { let mut b = Bmp::with(f.w(), f.h(), Fmt::Rgba, vec![]); b.opaque.set(solid); b.gl = Some(f); b }
    pub fn stride(&self) -> usize { self.w as usize * self.fmt.bpp() }
    pub fn dirty(&self) { self.gen.set(self.gen.get().wrapping_add(1)); }
    /// Premultiplied pixel.
    #[inline]
    pub fn get(&self, d: &[u8], x: i32, y: i32) -> u32 {
        let i = (y as usize * self.w as usize + x as usize) * self.fmt.bpp();
        if let Some(f) = &self.gl { return f.whole()[i / 4]; }
        match self.fmt {
            Fmt::Rgba => u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]),
            Fmt::A8 => (d[i] as u32) << 24,
            Fmt::F16 => super::space::coarse(&d[i..i + 8]),
            Fmt::Rgb565 => { let v = d[i] as u32 | (d[i + 1] as u32) << 8; from565(v) }
            Fmt::Argb4444 => { let v = d[i] as u32 | (d[i + 1] as u32) << 8; let f = |s: u32| (v >> s & 15) * 17; f(12) | f(8) << 8 | f(4) << 16 | f(0) << 24 }
            Fmt::Yuv => { let f = self.yuv.as_ref().unwrap(); let (x, y, [l, t, w, h]) = (x as usize, y as usize, f.crop); let (x, y) = match f.turn { 0 => (x, y), 1 => (y, h - 1 - x), 2 => (w - 1 - x, h - 1 - y), _ => (w - 1 - y, x) }; let (x, y) = (x + l, y + t); let g = |p: usize| { let (o, st) = f.plane(p); let s = (p > 0) as usize; f.px[o + (y >> s) * st + (x >> s)] as i32 }; Yuv::of(f).rgb(g(0), g(1), g(2)) }
        }
    }
    /// One of its lines, whatever it is made of
    pub fn line(&self, y: i32, o: &mut [u32]) {
        match (&self.yuv, &self.gl) {
            (Some(f), _) => { if y == 0 { f.look(); } Yuv::of(f).row(f, 0x8000, (y as i64) << 16 | 0x8000, 0x10000, o) }
            (_, Some(f)) => f.line(y, |l| o.copy_from_slice(l)),
            _ => { let d = self.px.borrow(); for (x, o) in o.iter_mut().enumerate() { *o = self.get(&d, x as i32, y); } }
        }
    }
    /// All of it in one colour
    pub fn erase(&self, p: u32) {
        let mut d = self.px.borrow_mut();
        if p == 0 { return d.fill(0); }
        let n = self.fmt.bpp();
        if self.w <= 0 || self.h <= 0 || d.len() < n { return; }
        self.set(&mut d, 0, 0, p);
        // twice as much each time
        let mut k = n;
        while k < d.len() { let m = k.min(d.len() - k); d.copy_within(..m, k); k += m; }
    }
    pub fn set(&self, d: &mut [u8], x: i32, y: i32, p: u32) {
        let i = (y as usize * self.w as usize + x as usize) * self.fmt.bpp();
        match self.fmt {
            Fmt::Rgba => d[i..i + 4].copy_from_slice(&p.to_le_bytes()),
            Fmt::A8 => d[i] = (p >> 24) as u8,
            Fmt::Rgb565 => d[i..i + 2].copy_from_slice(&(to565(p) as u16).to_le_bytes()),
            Fmt::Yuv => {}
            Fmt::F16 => super::space::put(&mut d[i..i + 8], super::space::fine(p)),
            Fmt::Argb4444 => { let f = |s: u32| (p >> s & 255) * 15 / 255; d[i..i + 2].copy_from_slice(&((f(0) << 12 | f(8) << 8 | f(16) << 4 | f(24)) as u16).to_le_bytes()) }
        }
    }
}
#[inline] pub fn from565(v: u32) -> u32 { let (r, g, b) = (v >> 11, v >> 5 & 63, v & 31); (r << 3 | r >> 2) | (g << 2 | g >> 4) << 8 | (b << 3 | b >> 2) << 16 | 0xff00_0000 }
#[inline] pub fn to565(p: u32) -> u32 { (p & 0xf8) << 8 | (p >> 13 & 0x7) << 8 | (p >> 10 & 0x7) << 5 | (p >> 19 & 0x1f) }

/// Colours of video: 16.16 factors for luma, V to red, U and V to green, U to blue.
#[derive(Clone, Copy)]
pub struct Yuv { y0: i32, y: i32, rv: i32, gu: i32, gv: i32, bu: i32 }
impl Yuv {
    pub fn of(f: &crate::h264::Shot) -> Yuv { Yuv::kind(f.full, f.bt709) }
    pub fn kind(full: bool, bt709: bool) -> Yuv {
        match (full, bt709) {
            (false, false) => Yuv { y0: 16, y: 76309, rv: 104597, gu: 25675, gv: 53279, bu: 132201 },
            (false, true) => Yuv { y0: 16, y: 76309, rv: 117489, gu: 13975, gv: 34925, bu: 138438 },
            (true, false) => Yuv { y0: 0, y: 65536, rv: 91881, gu: 22554, gv: 46802, bu: 116130 },
            (true, true) => Yuv { y0: 0, y: 65536, rv: 103206, gu: 12276, gv: 30679, bu: 121609 },
        }
    }
    /// Offset and factor of luma, V to red, U and V to green, U to blue
    pub fn floats(&self) -> [f32; 6] { let f = |v: i32| v as f32 / 65536.; [self.y0 as f32, f(self.y), f(self.rv), f(self.gu), f(self.gv), f(self.bu)] }
    #[inline(always)] pub fn rgb(&self, y: i32, u: i32, v: i32) -> u32 {
        let y = (y - self.y0) * self.y + 32768;
        let (u, v) = (u - 128, v - 128);
        let c = |x: i32| (x >> 16).clamp(0, 255) as u32;
        c(y + self.rv * v) | c(y - self.gu * u - self.gv * v) << 8 | c(y + self.bu * u) << 16 | 0xff00_0000
    }
    /// One line of a scaled picture: `sx`, `sy` start in the source, `step` per pixel, 16.16.
    pub fn row(&self, f: &crate::h264::Shot, sx: i64, sy: i64, step: i64, out: &mut [u32]) {
        let [cl, ct, cw, ch] = f.crop;
        let wide = f.seen().0;
        if out.is_empty() { return; }
        // the part of the line that somebody looks at, from an even place on
        let (x, end) = (sx - 32768, (wide as i64 - 1) << 16);
        let lo = (x.clamp(0, end) >> 16) as usize & !1;
        let hi = ((((x + step * out.len() as i64).clamp(0, end)) >> 16) as usize + 2).min(wide);
        ROWS.with(|t| {
            let Rows { lines: hold, rgb, turned } = &mut *t.borrow_mut();
            // two lines of each plane mixed into one
            let mut lines: [&[u8]; 3] = [&[]; 3];
            for ((p, l), (line, kept)) in hold.iter_mut().enumerate().zip(lines.iter_mut().zip(turned)) {
                let s = (p > 0) as u32;
                let (o, st) = f.plane(p);
                let (w, h) = (cw + s as usize >> s, ch + s as usize >> s);
                let (n, count) = if f.turn & 1 != 0 { (h, w) } else { (w, h) };
                let y = ((sy >> s) - 32768).clamp(0, (count as i64 - 1) << 16);
                let (iy, k) = ((y >> 16) as usize, (y >> 8 & 255) as u16);
                let next = (iy + 1).min(count - 1);
                // one sample of chroma more, for the mean with the next one
                let (from, to) = (lo >> s, ((hi + s as usize >> s) + s as usize).min(n));
                let first = o + (ct >> s) * st + (cl >> s);
                // the lines after these come from another place in memory that the processor does not guess
                #[cfg(target_arch = "x86_64")]
                if f.turn == 0 { let far = iy + 2 + (step >> 16) as usize; if far < h { super::wide::soon(&f.px[first + far * st + from..][..to - from]); } }
                let (a, b): (&[u8], &[u8]) = match f.turn {
                    0 => (&f.px[first + iy * st + from..][..to - from], &f.px[first + next * st + from..][..to - from]),
                    // upside down, and from right to left
                    2 => (&f.px[first + (h - 1 - iy) * st + n - to..][..to - from], &f.px[first + (h - 1 - next) * st + n - to..][..to - from]),
                    t => { kept.fill(f, (w, h), first, st, t, iy); (&kept.line(iy)[from..to], &kept.line(next)[from..to]) }
                };
                if k == 0 && f.turn != 2 { *line = a; continue; }
                l.resize(to - from, 0);
                mix(a, b, k, 128, l);
                if f.turn == 2 { l.reverse(); }
                *line = l;
            }
            let n = hi - lo;
            // all of it as it is goes straight to its place
            if step == 0x10000 && x & 0xff00 == 0 && x >= 0 && (x >> 16) as usize == lo && lo + out.len() <= wide { return self.line(&lines[0][..out.len()], lines[1], lines[2], out); }
            if rgb.len() < n { rgb.resize(n, 0); }
            self.line(lines[0], lines[1], lines[2], &mut rgb[..n]);
            pull(&rgb[..n], x - ((lo as i64) << 16), end - ((lo as i64) << 16), step, out);
        })
    }
    /// Colours for one line, whose chroma has half as many samples.
    fn line(&self, y: &[u8], u: &[u8], v: &[u8], out: &mut [u32]) {
        #[cfg(target_arch = "x86_64")]
        let at = unsafe { if super::wide::have() { super::wide::video(self.short(), y, u, v, out) } else { self.sixteens(y, u, v, out) } };
        #[cfg(not(target_arch = "x86_64"))]
        let at = 0;
        #[cfg(target_arch = "x86_64")]
        if super::wide::have() && at < out.len() && out.len() - at <= 48 {
            // the last ones, with more behind them: between the last sample of chroma and the next one is the last one
            let n = out.len() - at;
            let (mut l, mut c, mut o) = ([0u8; 64], [[0u8; 41]; 2], [0u32; 64]);
            l[..n].copy_from_slice(&y[at..at + n]);
            for (c, s) in c.iter_mut().zip([u, v]) { let s = &s[at / 2..]; let k = s.len().min(41); c[..k].copy_from_slice(&s[..k]); c[k..].fill(s[s.len() - 1]); }
            unsafe { super::wide::video(self.short(), &l, &c[0], &c[1], &mut o); }
            out[at..].copy_from_slice(&o[..n]);
            return;
        }
        self.rest(y, u, v, out, at)
    }
    /// What `rest` works with: luma's offset and factor, V to red, U and V to green, U to blue
    #[cfg(target_arch = "x86_64")]
    fn short(&self) -> [i16; 6] { [self.y0 as i16, (self.y >> 3) as i16, (self.rv >> 4) as i16, (self.gu >> 4) as i16, (self.gv >> 4) as i16, (self.bu >> 4) as i16] }
    /// As much of the line as there is in groups of sixteen, with the same numbers as `rest`; returns how much that is. Compilers do not make this of it by themselves.
    #[cfg(target_arch = "x86_64")]
    unsafe fn sixteens(&self, y: &[u8], u: &[u8], v: &[u8], out: &mut [u32]) -> usize {
        use std::arch::x86_64::*;
        let (z, half, y0) = (_mm_setzero_si128(), _mm_set1_epi8(-128), _mm_set1_epi16(self.y0 as i16));
        let k = |v: i32, s: u32| _mm_set1_epi16((v >> s) as i16);
        let (ky, krv, kgu, kgv, kbu) = (k(self.y, 3), k(self.rv, 4), k(self.gu, 4), k(self.gv, 4), k(self.bu, 4));
        let eight = _mm_set1_epi16(8);
        let mut at = 0;
        // chroma: a sample and the mean of it and the next one, in turns
        let wide = |s: &[u8], at: usize| {
            let p = s.as_ptr().add(at / 2);
            let a = |p: *const u8| _mm_unpacklo_epi8(z, _mm_xor_si128(_mm_loadl_epi64(p as *const __m128i), half));
            let a0 = a(p);
            let m = _mm_add_epi16(_mm_srai_epi16(a0, 1), _mm_srai_epi16(a(p.add(1)), 1));
            (_mm_unpacklo_epi16(a0, m), _mm_unpackhi_epi16(a0, m))
        };
        while at + 16 <= out.len().min(y.len()) && at / 2 + 9 <= u.len().min(v.len()) {
            let l = _mm_loadu_si128(y.as_ptr().add(at) as *const __m128i);
            let luma = |l: __m128i| _mm_add_epi16(_mm_mulhi_epi16(_mm_slli_epi16(_mm_sub_epi16(l, y0), 7), ky), eight);
            let (l0, l1) = (luma(_mm_unpacklo_epi8(l, z)), luma(_mm_unpackhi_epi8(l, z)));
            let ((u0, u1), (v0, v1)) = (wide(u, at), wide(v, at));
            let red = |l, v| _mm_srai_epi16(_mm_add_epi16(l, _mm_mulhi_epi16(v, krv)), 4);
            let green = |l, u, v| _mm_srai_epi16(_mm_sub_epi16(_mm_sub_epi16(l, _mm_mulhi_epi16(u, kgu)), _mm_mulhi_epi16(v, kgv)), 4);
            let blue = |l, u| _mm_srai_epi16(_mm_add_epi16(l, _mm_mulhi_epi16(u, kbu)), 4);
            let (r, g, b) = (_mm_packus_epi16(red(l0, v0), red(l1, v1)), _mm_packus_epi16(green(l0, u0, v0), green(l1, u1, v1)), _mm_packus_epi16(blue(l0, u0), blue(l1, u1)));
            let a = _mm_set1_epi8(-1);
            let (rg0, rg1, ba0, ba1) = (_mm_unpacklo_epi8(r, g), _mm_unpackhi_epi8(r, g), _mm_unpacklo_epi8(b, a), _mm_unpackhi_epi8(b, a));
            let o = out.as_mut_ptr().add(at) as *mut __m128i;
            for (i, v) in [_mm_unpacklo_epi16(rg0, ba0), _mm_unpackhi_epi16(rg0, ba0), _mm_unpacklo_epi16(rg1, ba1), _mm_unpackhi_epi16(rg1, ba1)].into_iter().enumerate() { _mm_storeu_si128(o.add(i), v); }
            at += 16;
        }
        at
    }
    fn rest(&self, y: &[u8], u: &[u8], v: &[u8], out: &mut [u32], mut at: usize) {
        // products of 16 bits of which the upper half is kept: four bits after the point remain
        let (ky, krv, kgu, kgv, kbu) = ((self.y >> 3) as i16, (self.rv >> 4) as i16, (self.gu >> 4) as i16, (self.gv >> 4) as i16, (self.bu >> 4) as i16);
        let y0 = self.y0 as i16;
        #[inline(always)] fn hi(a: i16, b: i16) -> i16 { (a as i32 * b as i32 >> 16) as i16 }
        let n = out.len() / 16 * 16;
        let eight = |y: &[u8; 16], cu: &[i16; 16], cv: &[i16; 16]| -> [[u8; 4]; 16] {
            let (mut r, mut g, mut b) = ([0u8; 16], [0u8; 16], [0u8; 16]);
            for k in 0..16 {
                let l = hi((y[k] as i16 - y0) << 7, ky) + 8;
                r[k] = (l + hi(cv[k], krv) >> 4).clamp(0, 255) as u8;
                g[k] = (l - hi(cu[k], kgu) - hi(cv[k], kgv) >> 4).clamp(0, 255) as u8;
                b[k] = (l + hi(cu[k], kbu) >> 4).clamp(0, 255) as u8;
            }
            std::array::from_fn(|k| [r[k], g[k], b[k], 255])
        };
        // between two samples of chroma lies their mean
        let c = |s: &[u8], at: usize| -> [i16; 16] { std::array::from_fn(|k| { let i = at + k; let a = s[(i >> 1).min(s.len() - 1)] as i16; let b = s[(i + 1 >> 1).min(s.len() - 1)] as i16; ((a + b) - 256) << 7 }) };
        let quick = |s: &[u8], at: usize| -> [i16; 16] {
            let h: &[u8; 9] = s[at / 2..at / 2 + 9].try_into().unwrap();
            let mut o = [0i16; 16];
            for k in 0..8 { let (a, b) = (h[k] as i16 - 128, h[k + 1] as i16 - 128); o[2 * k] = a << 8; o[2 * k + 1] = (a + b) << 7; }
            o
        };
        while at < out.len() {
            let mut l = [0u8; 16];
            let m = (out.len() - at).min(16);
            l[..m].copy_from_slice(&y[at..at + m]);
            let whole = at < n && at / 2 + 9 <= u.len();
            let (cu, cv) = if whole { (quick(u, at), quick(v, at)) } else { (c(u, at), c(v, at)) };
            let px = eight(&l, &cu, &cv);
            for (o, p) in out[at..at + m].iter_mut().zip(&px) { *o = u32::from_ne_bytes(*p); }
            at += 16;
        }
    }
}

/// What the lines of a video go through. `turned`: one for each plane
#[derive(Default)]
struct Rows { lines: [Vec<u8>; 3], rgb: Vec<u32>, turned: [Turned; 3] }
thread_local! { static ROWS: RefCell<Rows> = Default::default(); }
/// Nothing is drawn any more for now: what is only there for the next line can go.
pub fn still() { ROWS.with(|r| if let Ok(mut r) = r.try_borrow_mut() { if r.turned[0].n > 0 { r.turned = Default::default(); } }); }
/// Sixteen lines of a video that is shown turned by a quarter. They stand upright in its memory, each sample in another line of it: all sixteen cost hardly more than one.
#[derive(Default)]
struct Turned { of: (u64, usize, u8, usize, usize), n: usize, d: Vec<u8> }
impl Turned {
    /// Line `y` and the next one are about to be read. `first`: the upper left sample of the part to show, which has `w` by `h`
    fn fill(&mut self, f: &crate::h264::Shot, (w, h): (usize, usize), first: usize, st: usize, turn: u8, y: usize) {
        // the last line of these is also the first one of the next ones
        let block = y / 15;
        if self.of == (f.no(), first, turn, h, block + 1) { return; }
        self.of = (f.no(), first, turn, h, block + 1);
        self.n = h;
        self.d.resize(h * 16, 0);
        let y = block * 15;
        let k = (w - y).min(16);
        // clockwise: from the lowest line up, and to the right from line to line; otherwise the other way round
        let px = &f.px[first..first + (h - 1) * st + w];
        let mut i = 0;
        #[cfg(target_arch = "x86_64")]
        if k == 16 { while i + 16 <= h {
            // the last line there goes first here, or the last column
            let (s, d) = (px.as_ptr(), self.d.as_mut_ptr());
            unsafe { if turn == 1 { super::wide::turn(s.add((h - 1 - i) * st + y), -(st as isize), d.add(i), h as isize) } else { super::wide::turn(s.add(i * st + w - y - 16), st as isize, d.add(15 * h + i), -(h as isize)) } }
            i += 16;
        } }
        for i in i..h {
            let row = if turn == 1 { &px[(h - 1 - i) * st + y..][..k] } else { &px[i * st + w - y - k..][..k] };
            for (j, v) in row.iter().enumerate() { let j = if turn == 1 { j } else { k - 1 - j }; self.d[j * h + i] = *v; }
        }
    }
    fn line(&self, y: usize) -> &[u8] { &self.d[(y - (self.of.4 - 1) * 15) * self.n..][..self.n] }
}
/// Bytes of two lines, `k` of 256 parts of the second
fn mix(a: &[u8], b: &[u8], k: u16, half: u16, o: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    let at = if super::wide::have() { unsafe { super::wide::mix(a, b, k, half, o) } } else { 0 };
    #[cfg(not(target_arch = "x86_64"))]
    let at = 0;
    mix_(&a[at..], &b[at..], k, half, &mut o[at..])
}
fn mix_(a: &[u8], b: &[u8], k: u16, half: u16, o: &mut [u8]) { for ((o, a), b) in o.iter_mut().zip(a).zip(b) { *o = ((*a as u16 * (256 - k) + *b as u16 * k + half) >> 8) as u8; } }

// ---- shaders ----
#[derive(Clone)]
pub enum Kind { Linear((f32, f32), (f32, f32)), Radial((f32, f32), f32), Sweep((f32, f32)), Image(Rc<Bmp>, u8, u8), Compose(Rc<Shader>, Rc<Shader>, u8) }
pub struct Shader { pub kind: Kind, pub local: Matrix, pub lut: Vec<u32>, pub tile: u8 }
/// 256 premultiplied samples of a colour ramp. What is mixed is premultiplied, too: between white and nothing there is no black.
pub fn ramp(colors: &[u32], pos: Option<&[f32]>) -> Vec<u32> {
    let n = colors.len();
    let colors: Vec<u32> = colors.iter().map(|c| premul(*c)).collect();
    if n == 0 { return vec![0; 256]; }
    let at = |i: usize| pos.map_or(if n > 1 { i as f32 / (n - 1) as f32 } else { 0. }, |p| p[i]);
    (0..256).map(|k| {
        let t = k as f32 / 255.;
        let mut i = 0;
        while i + 1 < n && at(i + 1) < t { i += 1; }
        if i + 1 >= n || t <= at(0) { return colors[if t <= at(0) { 0 } else { n - 1 }]; }
        let (a, b) = (at(i), at(i + 1));
        let f = if b > a { (t - a) / (b - a) } else { 1. };
        let (x, y) = (colors[i], colors[i + 1]);
        let mut c = 0;
        for s in [0, 8, 16, 24] { let (u, v) = ((x >> s & 255) as f32, (y >> s & 255) as f32); c |= ((u + (v - u) * f + 0.5) as u32) << s; }
        c
    }).collect()
}
#[inline]
fn tile(t: f32, m: u8) -> Option<f32> { Some(match m { 0 => t.clamp(0., 1.), 1 => t - t.floor(), 2 => { let u = t.rem_euclid(2.); if u > 1. { 2. - u } else { u } } _ => return if (0. ..=1.).contains(&t) { Some(t) } else { None } }) }
#[inline]
fn itile(v: i32, n: i32, m: u8) -> i32 { match m { 0 => v.clamp(0, n - 1), 1 => v.rem_euclid(n), 2 => { let u = v.rem_euclid(2 * n); if u >= n { 2 * n - 1 - u } else { u } } _ => if v < 0 || v >= n { -1 } else { v } } }

/// Is it drawn a whole line at a time? (Its colours do not repeat and do not mirror.)
fn upright(b: &Bmp, m: &[f32; 9], filter: bool) -> bool { (b.fmt == Fmt::Rgba || b.fmt == Fmt::Rgb565 || b.fmt == Fmt::A8 && shifted(m)) && b.yuv.is_none() && b.gl.is_none() && m[6] == 0. && m[7] == 0. && m[1] == 0. && m[3] == 0. && (shifted(m) || filter && m[0] > 0.) && b.w > 0 }
/// Only moved, by whole pixels
fn shifted(m: &[f32; 9]) -> bool { m[0] == 1. && m[3] == 0. && m[4] == 1. && m[1] == 0. && m[2].fract() == 0. && m[5].fract() == 0. }
impl Shader {
    /// Can several threads read it at once? What a video still has to decode for it is done now. Frames of OpenGL are drawn when somebody looks, and remember that.
    pub fn shared(&self) -> bool {
        match &self.kind { Kind::Image(b, ..) => { if let Some(f) = &b.yuv { f.ready(); } b.gl.is_none() } Kind::Compose(a, b, _) => a.shared() && b.shared(), _ => true }
    }
    /// `r` is about to be filled with it, line by line.
    pub fn need(&self, inv: &Matrix, r: &IRect, filter: bool) -> Through {
        let m = &inv.0;
        match &self.kind {
            // what the last picture had in the same place
            Kind::Image(b, 0, 0) if matches!(b.fmt, Fmt::Rgba | Fmt::Rgb565) && !shifted(m) && upright(b, m, filter) && super::again::begin(b, m, [r.l, r.t, r.r, r.b]) => {}
            _ => self.wants(inv, r, Some(filter)),
        }
        Through(())
    }
    /// The same before several begin to do that, each with a part of it: they have no lines of the last picture, so the photo itself has to be there.
    pub fn ahead(&self, inv: &Matrix, r: &IRect, filter: bool) { self.wants(inv, r, Some(filter)); drop(Through(())); }
    /// The same for somebody who does not go through it line by line: nothing of it stays packed.
    pub fn back(&self, inv: &Matrix, r: &IRect) { self.wants(inv, r, None); }
    fn wants(&self, inv: &Matrix, r: &IRect, lines: Option<bool>) {
        let m = &inv.0;
        match &self.kind {
            Kind::Image(b, tx, 0) if m[3] == 0. && m[6] == 0. && m[7] == 0. && m[8] == 1. => { let (p, q) = (m[4] * r.t as f32 + m[5], m[4] * r.b as f32 + m[5]); b.wants((p.min(q) as i32).saturating_sub(1), (p.max(q) as i32).saturating_add(2), *tx == 0 && lines.is_some_and(|f| upright(b, m, f))) }
            Kind::Image(b, ..) => b.need(0, b.h),
            _ => {}
        }
    }
    /// Fill `out` with pixels for (x.., y); `inv` maps device to shader space.
    pub fn row(&self, inv: &Matrix, x: i32, y: i32, filter: bool, out: &mut [u32]) {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let m = &inv.0;
        let affine = m[6] == 0. && m[7] == 0.;
        let look = |t: f32| match tile(t, self.tile) { Some(t) => self.lut[(t * 255. + 0.5) as usize], None => 0 };
        match &self.kind {
            Kind::Linear(a, b) => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l = (dx * dx + dy * dy).max(1e-12);
                let g = |p: (f32, f32)| ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l;
                // counted from pixel 0 on, not from where the clip begins: a colour depends only on its place
                let t0 = g(inv.map(0.5, py));
                let st = if affine { (m[0] * dx + m[3] * dy) / l } else { 0. };
                if affine && st.abs() < 1e-7 { let c = look(t0); out.fill(c); return; }
                #[cfg(target_arch = "x86_64")]
                let out = if affine && self.tile == 0 { let four = out.len() & !3; let (a, b) = out.split_at_mut(four); unsafe { let most = if super::wide::have() { four & !7 } else { 0 }; if most > 0 { super::wide::ramp(&self.lut, t0, st, x, &mut a[..most]); } ramp4(&self.lut, t0, st, x + most as i32, &mut a[most..]); } for (i, o) in b.iter_mut().enumerate() { *o = look(t0 + st * (x + (four + i) as i32) as f32); } return; } else { out };
                for (i, o) in out.iter_mut().enumerate() { *o = look(if affine { t0 + st * (x + i as i32) as f32 } else { g(inv.map(px + i as f32, py)) }); }
            }
            Kind::Radial(c, r) => for (i, o) in out.iter_mut().enumerate() { let p = inv.map(px + i as f32, py); *o = look(((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt() / r); },
            Kind::Sweep(c) => for (i, o) in out.iter_mut().enumerate() { let p = inv.map(px + i as f32, py); let t = (p.1 - c.1).atan2(p.0 - c.0) / std::f32::consts::TAU; *o = look(if t < 0. { t + 1. } else { t }); },
            Kind::Image(b, tx, ty) => {
                if let (Some(f), true) = (&b.yuv, affine && m[1] == 0. && m[3] == 0. && m[0] > 0.) {
                    let fix = |v: f32| fixed(v as f64);
                    return Yuv::of(f).row(f, fix(m[0] * 0.5 + m[2]) + fix(m[0]) * x as i64, fix(m[4] * py + m[5]), fix(m[0]), out);
                }
                if let (Some(f), true) = (&b.gl, affine && m[1] == 0. && m[3] == 0. && m[0] > 0.) {
                    let (p, q) = (inv.map(px, py), inv.map(0.5, py));
                    if m[0] == 1. && m[2].fract() == 0. && (p.1 - 0.5).fract() == 0. || !filter { return f.line(p.1.floor() as i32, |l| if m[0] == 1. { shift(l, p.0.floor() as i32, out) } else { for (i, o) in out.iter_mut().enumerate() { *o = l[((q.0 + m[0] * (x + i as i32) as f32) as i32).clamp(0, b.w - 1) as usize]; } }); }
                    let v = (((p.1 - 0.5) * 65536.) as i64).clamp(0, (b.h as i64 - 1) << 16);
                    let step = fixed(m[0] as f64);
                    let (v0, fv, x) = ((v >> 16) as i32, (v >> 8 & 255) as u32, fixed((q.0 - 0.5) as f64) + step * x as i64);
                    if fv == 0 { return f.line(v0, |l| stretch(l, l, 0, x, step, out)); }
                    thread_local! { static L: std::cell::RefCell<Vec<u32>> = Default::default(); }
                    return L.with(|k| { let mut k = k.borrow_mut(); k.clear(); f.line(v0, |l| k.extend_from_slice(l)); f.line(v0 + 1, |l| stretch(&k, l, fv, x, step, out)) });
                }
                let hold;
                let d = match &b.gl { Some(f) => { hold = f.whole(); unsafe { std::slice::from_raw_parts(hold.as_ptr() as *const u8, hold.len() * 4) } } None => { /* several may read at once, so nobody counts */ let s: &[u8] = unsafe { &*b.px.as_ptr() }; s } };
                if d.is_empty() && b.yuv.is_none() || b.w == 0 || b.h == 0 { out.fill(0); return; }
                let fast = b.fmt == Fmt::Rgba;
                let p32 = d.as_ptr() as *const u32;
                let get = |u: i32, v: i32| -> u32 { let (u, v) = (itile(u, b.w, *tx), itile(v, b.h, *ty)); if u < 0 || v < 0 { 0 } else if fast { unsafe { p32.add(v as usize * b.w as usize + u as usize).read_unaligned() } } else { b.get(d, u, v) } };
                let whole = affine && shifted(m);
                let (p0, q0) = (inv.map(px, py), inv.map(0.5, py));
                if *tx == 0 && *ty == 0 && upright(b, m, filter) {
                    if !whole && super::again::line(b, x, y, out, |x, o| self.row(inv, x, y, filter, o)) { return; }
                    // upright and not repeated: whole lines at a time
                    let w = b.w as usize;
                    let v = (((p0.1 - 0.5) * 65536.) as i64).clamp(0, (b.h as i64 - 1) << 16);
                    let step = fixed(m[0] as f64);
                    let (v0, fv, x) = ((v >> 16) as i32, (v >> 8 & 255) as u32, fixed((q0.0 - 0.5) as f64) + step * x as i64);
                    // the line and the next one, wherever they are now
                    let (v0, st) = (if whole { (p0.1.floor() as i32).clamp(0, b.h - 1) } else { v0 }, b.stride());
                    let two = if whole || v0 + 1 >= b.h { 1 } else { 2 };
                    let top = through(d, v0 as usize, two, st, m[4] < 0.);
                    let next = if two == 2 { unsafe { top.add(st) } } else { top };
                    if b.fmt == Fmt::A8 {
                        // the mask of a ripple, in every picture as long as it grows
                        let (l, x) = (unsafe { std::slice::from_raw_parts(top, w) }, p0.0.floor() as i32);
                        let (a, rest) = out.split_at_mut((-x).clamp(0, out.len() as i32) as usize);
                        a.fill((l[0] as u32) << 24);
                        let l = &l[(x.max(0) as usize).min(w - 1)..];
                        for (o, v) in rest.iter_mut().zip(l) { *o = (*v as u32) << 24; }
                        if rest.len() > l.len() { rest[l.len()..].fill((l[l.len() - 1] as u32) << 24); }
                        return;
                    }
                    if fast { let line = |p: *const u8| -> &[u32] { unsafe { std::slice::from_raw_parts(p as *const u32, w) } }; return if whole { shift(line(top), p0.0.floor() as i32, out) } else { stretch(line(top), line(next), fv, x, step, out) }; }
                    #[cfg(target_arch = "x86_64")]
                    if !whole && step >= 0x9000 {
                        // the lines stay as they are, only what is looked at gets its full colours
                        let line = |p: *const u8| -> &[u16] { unsafe { std::slice::from_raw_parts(p as *const u16, w) } };
                        if d.as_ptr() as usize & 1 == 0 && w >= 2 { return pick(line(top), line(next), fv, x, step, out); }
                    }
                    // pictures with 16 bits: the lines that are needed, in full colours
                    thread_local! { static T: std::cell::RefCell<[Vec<u32>; 2]> = Default::default(); }
                    return T.with(|t| {
                        let t = &mut *t.borrow_mut();
                        let mut wide = |k: usize, p: *const u8| { t[k].clear(); t[k].extend(unsafe { std::slice::from_raw_parts(p, w * 2) }.chunks_exact(2).map(|c| from565(c[0] as u32 | (c[1] as u32) << 8))); };
                        if whole { wide(0, top); return shift(&t[0], p0.0.floor() as i32, out); }
                        wide(0, top);
                        wide(1, next);
                        stretch(&t[0], &t[1], fv, x, step, out)
                    });
                }
                for (i, o) in out.iter_mut().enumerate() {
                    let (u, v) = if affine { (q0.0 + m[0] * (x + i as i32) as f32, q0.1 + m[3] * (x + i as i32) as f32) } else { inv.map(px + i as f32, py) };
                    if !filter || whole { *o = get(u.floor() as i32, v.floor() as i32); continue; }
                    let (u, v) = (u - 0.5, v - 0.5);
                    let (iu, iv) = (u.floor(), v.floor());
                    let (fu, fv) = (((u - iu) * 256.) as u32, ((v - iv) * 256.) as u32);
                    let (iu, iv) = (iu as i32, iv as i32);
                    let (a, b2, c, e) = (get(iu, iv), get(iu + 1, iv), get(iu, iv + 1), get(iu + 1, iv + 1));
                    *o = lerp(lerp(a, b2, fu), lerp(c, e, fu), fv);
                }
            }
            Kind::Compose(a, b, md) => {
                let mut t = vec![0u32; out.len()];
                let f = |s: &Shader| s.local.invert().map(|l| l.mul(inv)).unwrap_or(*inv);
                a.row(&f(a), x, y, filter, out);
                b.row(&f(b), x, y, filter, &mut t);
                for (o, s) in out.iter_mut().zip(t) { *o = blend(*md, s, *o); }
            }
        }
    }
}
/// Colours of a ramp that ends with its last one, for as many pixels as `out` has, a multiple of four. The same numbers as one after the other
#[cfg(target_arch = "x86_64")]
unsafe fn ramp4(lut: &[u32], t0: f32, st: f32, x: i32, out: &mut [u32]) {
    use std::arch::x86_64::*;
    assert!(lut.len() >= 256);
    let (z, one, k, h) = (_mm_setzero_ps(), _mm_set1_ps(1.), _mm_set1_ps(255.), _mm_set1_ps(0.5));
    let (a, b) = (_mm_set1_ps(t0), _mm_set1_ps(st));
    let mut n = _mm_add_epi32(_mm_set1_epi32(x), _mm_set_epi32(3, 2, 1, 0));
    for o in out.chunks_exact_mut(4) {
        let t = _mm_add_ps(a, _mm_mul_ps(b, _mm_cvtepi32_ps(n)));
        let i = _mm_cvttps_epi32(_mm_add_ps(_mm_mul_ps(_mm_min_ps(_mm_max_ps(t, z), one), k), h));
        // numbers up to 255 fit into the lower halves
        let q = _mm_cvtsi128_si64(_mm_packs_epi32(i, i)) as u64;
        for j in 0..4 { *o.get_unchecked_mut(j) = *lut.get_unchecked((q >> (16 * j) & 255) as usize); }
        n = _mm_add_epi32(n, _mm_set1_epi32(4));
    }
}
/// 16.16, as far as steps of it can still be added up. (Something that is a million times smaller than its picture has no pixel anyway)
fn fixed(v: f64) -> i64 { ((v * 65536.) as i64).clamp(-1 << 40, 1 << 40) }
/// A line as it is, from pixel `x` on; the ends go on for ever.
fn shift(l: &[u32], x: i32, out: &mut [u32]) {
    let n = l.len() as i32;
    let before = (-x).clamp(0, out.len() as i32) as usize;
    let (a, rest) = out.split_at_mut(before);
    a.fill(l[0]);
    let at = (x.max(0) as usize).min(l.len());
    let k = rest.len().min((n as usize) - at);
    rest[..k].copy_from_slice(&l[at..at + k]);
    rest[k..].fill(l[l.len() - 1]);
}
/// The middle of `stretch`, four pixels at a time: `out` has a multiple of that, and nothing lies outside of `t`.
#[cfg(target_arch = "x86_64")]
unsafe fn some(t: &[u32], mut p: u32, step: u32, out: &mut [u32]) {
    use std::arch::x86_64::*;
    let z = _mm_setzero_si128();
    // a pixel and the next one, sixteen bits for each part, and how much of the second
    let one = |p: u32| { let v = _mm_loadl_epi64(t.as_ptr().add((p >> 16) as usize) as *const __m128i); (_mm_unpacklo_epi8(v, z), _mm_shufflelo_epi16(_mm_cvtsi32_si128((p >> 8 & 255) as i32), 0)) };
    let two = |p: u32, q: u32| {
        let ((a, f), (b, g)) = (one(p), one(q));
        let f = _mm_unpacklo_epi64(f, g);
        _mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(_mm_unpacklo_epi64(a, b), _mm_sub_epi16(_mm_set1_epi16(256), f)), _mm_mullo_epi16(_mm_unpackhi_epi64(a, b), f)), 8)
    };
    for o in out.chunks_exact_mut(4) {
        debug_assert!(((p.wrapping_add(step.wrapping_mul(3))) >> 16) as usize + 1 < t.len());
        let (q, r, s) = (p.wrapping_add(step), p.wrapping_add(step.wrapping_mul(2)), p.wrapping_add(step.wrapping_mul(3)));
        _mm_storeu_si128(o.as_mut_ptr() as *mut __m128i, _mm_packus_epi16(two(p, q), two(r, s)));
        p = p.wrapping_add(step.wrapping_mul(4));
    }
}
/// Two lines of 16 bits mixed and picked from as `stretch` does it, with the same numbers, but only those pixels that are wanted
#[cfg(target_arch = "x86_64")]
fn pick(a: &[u16], b: &[u16], fv: u32, x: i64, step: i64, out: &mut [u32]) {
    use std::arch::x86_64::*;
    let end = (a.len() as i64 - 1) << 16;
    let mix = |a: u32, b: u32, f: u32| { let g = 256 - f; let rb = ((a & 0xff00ff) * g + (b & 0xff00ff) * f) >> 8 & 0xff00ff; let ag = ((a >> 8 & 0xff00ff) * g + (b >> 8 & 0xff00ff) * f) & 0xff00ff00; rb | ag };
    let one = |x: i64| { let p = x.clamp(0, end); let i = (p >> 16) as usize; let k = (i + 1).min(a.len() - 1); let c = |i: usize| mix(from565(a[i] as u32), from565(b[i] as u32), fv); mix(c(i), c(k), (p >> 8 & 255) as u32) };
    let n = out.len();
    let (mut k, mut x) = (0, x);
    while k < n && x < 0 { out[k] = one(x); k += 1; x += step; }
    // those whose right neighbour is there, too
    let mut m = (((end - x).max(0) / step) as usize).min(n - k) & !3;
    if super::wide::have() && a.len() < 65536 { let q = m & !7; unsafe { super::wide::pick(a, b, fv, x, step, &mut out[k..k + q]); } k += q; x += step * q as i64; m -= q; }
    unsafe {
        let (f, g) = (_mm_set1_epi16(fv as i16), _mm_set1_epi16(256 - fv as i16));
        let (five, six) = (_mm_set1_epi16(31), _mm_set1_epi16(63));
        let two = |l: &[u16], i: usize| _mm_cvtsi32_si128((l.as_ptr().add(i) as *const i32).read_unaligned());
        let four = |l: &[u16], i: [usize; 4]| _mm_unpacklo_epi64(_mm_unpacklo_epi32(two(l, i[0]), two(l, i[1])), _mm_unpacklo_epi32(two(l, i[2]), two(l, i[3])));
        let wide5 = |v: __m128i| _mm_or_si128(_mm_slli_epi16(v, 3), _mm_srli_epi16(v, 2));
        let wide6 = |v: __m128i| _mm_or_si128(_mm_slli_epi16(v, 2), _mm_srli_epi16(v, 4));
        for o in out[k..k + m].chunks_exact_mut(4) {
            let p = [x, x + step, x + step * 2, x + step * 3];
            let i = p.map(|p| (p >> 16) as usize);
            debug_assert!(i[3] + 1 < a.len());
            let h = p.map(|p| { let v = (p >> 8 & 255) as i32; v << 16 | (256 - v) });
            let h = _mm_set_epi32(h[3], h[2], h[1], h[0]);
            let (u, v) = (four(a, i), four(b, i));
            let part = |u: __m128i, v: __m128i| _mm_srli_epi32(_mm_madd_epi16(_mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(u, g), _mm_mullo_epi16(v, f)), 8), h), 8);
            let r = part(wide5(_mm_srli_epi16(u, 11)), wide5(_mm_srli_epi16(v, 11)));
            let c = part(wide6(_mm_and_si128(_mm_srli_epi16(u, 5), six)), wide6(_mm_and_si128(_mm_srli_epi16(v, 5), six)));
            let e = part(wide5(_mm_and_si128(u, five)), wide5(_mm_and_si128(v, five)));
            let c = _mm_or_si128(_mm_or_si128(r, _mm_slli_epi32(c, 8)), _mm_or_si128(_mm_slli_epi32(e, 16), _mm_set1_epi32(0xff00_0000u32 as i32)));
            _mm_storeu_si128(o.as_mut_ptr() as *mut __m128i, c);
            x += step * 4;
        }
    }
    k += m;
    while k < n { out[k] = one(x); k += 1; x += step; }
}
/// Two lines mixed (`fv` of 256 of the second), then picked from at `x`, `step` apart, 16.16.
fn stretch(a: &[u32], b: &[u32], fv: u32, x: i64, step: i64, out: &mut [u32]) {
    let n = a.len();
    let end = (n as i64 - 1) << 16;
    if fv == 0 && step == 0x10000 && x & 0xff00 == 0 { return shift(a, (x >> 16) as i32, out); }
    // only the part that is needed
    let (lo, hi) = ((x.clamp(0, end) >> 16) as usize, (((x + step * out.len() as i64).clamp(0, end) >> 16) as usize + 2).min(n));
    let base = (lo as i64) << 16;
    let (a, b) = (&a[lo..hi], &b[lo..hi]);
    if fv == 0 { return pull(a, x - base, end - base, step, out); }
    #[cfg(target_arch = "x86_64")]
    if step >= SPARSE && super::wide::have() { return pull_(a, x - base, end - base, step, out, |i| mix1(a[i], b[i], fv), |p, o| unsafe { let k = o.len() & !7; super::wide::both(a, b, fv, p, step as u32, &mut o[..k]); k }); }
    thread_local! { static T: RefCell<Vec<u32>> = Default::default(); }
    T.with(|t| {
        let mut t = t.borrow_mut();
        if t.len() < a.len() { t.resize(a.len(), 0); }
        let t = &mut t[..a.len()];
        let bytes = |l: &[u32]| unsafe { std::slice::from_raw_parts(l.as_ptr() as *const u8, l.len() * 4) };
        mix(bytes(a), bytes(b), fv as u16, 0, unsafe { std::slice::from_raw_parts_mut(t.as_mut_ptr() as *mut u8, t.len() * 4) });
        pull(t, x - base, end - base, step, out)
    })
}
/// From this step on so few of the pixels of a line are looked at that the others are better not mixed
#[cfg(target_arch = "x86_64")]
const SPARSE: i64 = 0x14000;
/// Four parts of two pixels, `f` of 256 of the second
#[inline(always)]
fn mix1(a: u32, b: u32, f: u32) -> u32 {
    // two lanes of 16 bits for each half of a pixel, all at once
    let wide = |v: u32| { let v = v as u64; (v | v << 24) & 0x00ff_00ff_00ff_00ff };
    let m = (wide(a) * (256 - f as u64) + wide(b) * f as u64) >> 8 & 0x00ff_00ff_00ff_00ff;
    (m | m >> 24) as u32
}
/// Pixels of a line at `x`, `step` apart, 16.16. `end`: the place of its last one; no other than what is asked for has to be in `t`.
fn pull(t: &[u32], x: i64, end: i64, step: i64, out: &mut [u32]) {
    pull_(t, x, end, step, out, |i| t[i], |p, o| {
        #[cfg(target_arch = "x86_64")]
        unsafe { if super::wide::have() { let k = o.len() & !7; super::wide::some(t, p, step as u32, &mut o[..k]); return k; } let k = o.len() & !3; some(t, p, step as u32, &mut o[..k]); k }
        #[cfg(not(target_arch = "x86_64"))]
        { let _ = (p, o); 0 }
    })
}
/// `get`: one pixel of the line; `many`: as many from place `p` on as it can do at once, all of them with a right neighbour
#[inline(always)]
fn pull_(t: &[u32], mut x: i64, end: i64, step: i64, out: &mut [u32], get: impl Fn(usize) -> u32, many: impl Fn(u32, &mut [u32]) -> usize) {
    // (`many` counts places in 32 bits)
    let short = end < 1 << 32;
    let last = t.len() - 1;
    let one = |x: i64| { let p = x.clamp(0, end); let i = (p >> 16) as usize; mix1(get(i), get((i + 1).min(last)), (p >> 8 & 255) as u32) };
    // the two ends with care, what is between without
    let n = out.len();
    let mut k = 0;
    while k < n && x < 0 { out[k] = one(x); k += 1; x += step; }
    let m = if step > 0 && short { (((end - x).max(0) / step) as usize).min(n - k) } else { 0 };
    debug_assert!(m == 0 || (x + step * (m as i64 - 1) >> 16) < last as i64);
    let m = if m > 0 { many(x as u32, &mut out[k..k + m]) } else { 0 };
    k += m;
    x += step * m as i64;
    while k < n { out[k] = one(x); k += 1; x += step; }
}
#[inline(always)]
pub fn lerp(a: u32, b: u32, f: u32) -> u32 {
    if a == b { return a; }
    let g = 256 - f;
    let rb = ((a & 0xff00ff) * g + (b & 0xff00ff) * f) >> 8 & 0xff00ff;
    let ag = ((a >> 8 & 0xff00ff) * g + (b >> 8 & 0xff00ff) * f) & 0xff00ff00;
    rb | ag
}

pub enum Filter { Blend(u32, u8), Matrix([f32; 20]), Light(u32, u32) }
impl Filter {
    /// All of a line
    pub fn line(&self, l: &mut [u32]) {
        // icons in the colour of the theme
        if let Filter::Blend(c, 5) = self { let c = premul(*c); for p in l { *p = scale(c, *p >> 24); } return; }
        // one colour comes often after itself
        let (mut p, mut q) = (0, self.apply(0));
        for v in l { if *v != p { (p, q) = (*v, self.apply(*v)); } *v = q; }
    }
    pub fn apply(&self, p: u32) -> u32 {
        match self {
            Filter::Blend(c, m) => blend(*m, premul(*c), p),
            Filter::Matrix(m) => {
                let c = unpremul(p);
                let v = [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32, (c >> 24) as f32];
                let f = |r: usize| (m[r * 5] * v[0] + m[r * 5 + 1] * v[1] + m[r * 5 + 2] * v[2] + m[r * 5 + 3] * v[3] + m[r * 5 + 4]).clamp(0., 255.) as u32;
                premul(f(3) << 24 | f(0) << 16 | f(1) << 8 | f(2))
            }
            Filter::Light(mu, ad) => { let c = unpremul(p); let mut r = c & 0xff00_0000; for s in [0, 8, 16] { r |= (mul(c >> s & 255, mu >> s & 255) + (ad >> s & 255)).min(255) << s; } premul(r) }
        }
    }
}
/// What a paint does to a path before it is drawn (PathEffect)
pub enum Effect { Dash(Vec<f32>, f32), Corner(f32), /* a small path again and again: how far apart, where the first one is, and shifted, turned or bent */ Stamp(Path, f32, f32, u8), /* pieces of this length, thrown this far off */ Rough(f32, f32), /* the first on what the second makes */ On(Rc<Effect>, Rc<Effect>), Both(Rc<Effect>, Rc<Effect>) }
impl Effect {
    /// The path that is drawn instead, and whether it is filled whatever the paint says. `line`: it would only be drawn as a line.
    pub fn of(&self, p: &Path, line: bool, tol: f32) -> (Path, bool) {
        match self {
            Effect::Dash(v, ph) => (if line { p.dash(v, *ph, tol) } else { p.clone() }, false),
            Effect::Corner(r) => (p.rounded(*r), false),
            Effect::Stamp(s, step, first, how) => (p.stamped(s, *step, *first, *how), true),
            Effect::Rough(len, off) => (p.rough(*len, *off, !line), false),
            Effect::On(a, b) => { let (q, f) = b.of(p, line, tol); let (q, g) = a.of(&q, line && !f, tol); (q, f || g) }
            Effect::Both(a, b) => { let ((mut q, f), (r, g)) = (a.of(p, line, tol), b.of(p, line, tol)); q.add(&r, &Matrix::ID); (q, f && g) }
        }
    }
}

pub const F_AA: u32 = 1; pub const F_FILTER: u32 = 2; pub const F_UNDER: u32 = 8; pub const F_STRIKE: u32 = 16; pub const F_BOLD: u32 = 32; pub const F_LINEAR: u32 = 64; pub const F_SUBPIXEL: u32 = 128;
#[derive(Clone)]
pub struct Paint {
    pub color: u32, pub flags: u32, pub style: u8, pub cap: u8, pub join: u8, pub mode: u8, pub width: f32, pub miter: f32,
    pub shader: Option<Rc<Shader>>, pub filter: Option<Rc<Filter>>, pub effect: Option<Rc<Effect>>, pub blur: f32, pub shadow: Option<(f32, f32, f32, u32)>,
    pub size: f32, pub sx: f32, pub skew: f32, pub letter: f32, pub word: f32, pub align: u8, pub face: Option<Rc<Face>>, pub hyphen: (u8, u8), /* where lines may end: depends on the language */ pub rules: u8, /* the number of its language, as fonts have it (forms.rs) */ pub lang: u8,
    /// Letters of scripts with high signs may take the room they need; widths are not rounded to whole pixels (hinting is off); features of the font that somebody has asked for
    pub tall: bool, pub loose: bool, pub features: Option<Rc<Vec<([u8; 4], u32)>>>,
}
impl Default for Paint {
    fn default() -> Paint { Paint { color: 0xff00_0000, flags: 0, style: 0, cap: 0, join: 0, mode: SRC_OVER, width: 0., miter: 4., shader: None, filter: None, effect: None, blur: 0., shadow: None, size: 12., sx: 1., skew: 0., letter: 0., word: 0., align: 0, face: None, hyphen: (0, 0), rules: 0, lang: 0, tall: false, loose: false, features: None } }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A picture with 16 bits gives the same lines as its copy with 32.
    #[test]
    fn lines_of_565() {
        let (w, h) = (23, 17);
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
        let small: Vec<u8> = (0..w * h * 2).map(|_| next() as u8).collect();
        let full: Vec<u8> = small.chunks(2).flat_map(|c| from565(c[0] as u32 | (c[1] as u32) << 8).to_ne_bytes()).collect();
        let sh = |f: Fmt, d: Vec<u8>| Shader { kind: Kind::Image(Rc::new(Bmp::with(w, h, f, d)), 0, 0), local: Matrix::ID, lut: vec![], tile: 0 };
        let (a, b) = (sh(Fmt::Rgb565, small), sh(Fmt::Rgba, full));
        for m in [Matrix::ID, Matrix::translate(-3., 2.), Matrix::translate(-3.3, 2.6), Matrix::scale(0.37, 0.41), Matrix::scale(2.7, 1.9)] {
            for y in -3..h + 30 {
                let (mut p, mut q) = ([0u32; 61], [0u32; 61]);
                a.row(&m, -5, y, true, &mut p);
                b.row(&m, -5, y, true, &mut q);
                assert_eq!(p, q, "line {y} with {:?}", m.0);
            }
        }
    }
    /// Lines of nothing but coverage, on whole pixels, are those that one gets pixel by pixel.
    #[test]
    fn lines_of_masks() {
        let (w, h) = (23, 17);
        let b = Bmp::with(w, h, Fmt::A8, (0..w * h).map(|i| (i * 37 % 251) as u8).collect());
        let d = b.px.borrow().to_vec();
        let sh = Shader { kind: Kind::Image(Rc::new(b), 0, 0), local: Matrix::ID, lut: vec![], tile: 0 };
        for (dx, dy) in [(0, 0), (-3, 2), (40, -9), (-70, 1), (9, 30)] { for n in [1, 7, 61] { for y in -3..h + 3 {
            let mut p = vec![0u32; n];
            sh.row(&Matrix::translate(dx as f32, dy as f32), -5, y, true, &mut p);
            for (i, v) in p.iter().enumerate() { assert_eq!(*v, (d[((y + dy).clamp(0, h - 1) * w + (i as i32 - 5 + dx).clamp(0, w - 1)) as usize] as u32) << 24, "{i} of line {y} by {dx} {dy}"); }
        } } }
    }
    /// Pixels that were let go are the same ones when somebody asks for them again, and never come back in the place of others.
    #[test]
    fn made_again() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        static MADE: AtomicUsize = AtomicUsize::new(0);
        fn make(d: &[u8]) -> Option<Bmp> { MADE.fetch_add(1, Relaxed); Some(Bmp::with(300, 300, Fmt::Rgba, (0..360_000usize).map(|i| d[i % d.len()] ^ (i / 1000) as u8).collect())) }
        let d: Vec<u8> = (0..997u32).map(|i| (i * 31 >> 3) as u8).collect();
        let new = || { let b = make(&d).unwrap(); b.px.from(d.clone(), Box::new(make)); b };
        let b = new();
        let was = b.px.borrow().to_vec();
        MADE.store(0, Relaxed);
        assert!(!Bmp::new(300, 300, Fmt::Rgba).px.leave(), "nothing to make it of");
        for n in 1..4 {
            assert!(b.px.leave() && !b.px.leave());
            // who wants to know how large it is gets no pixels
            assert_eq!((b.px.len(), b.px.is_empty(), MADE.load(Relaxed)), (360_000, false, n - 1));
            assert!(**b.px.borrow() == was[..]);
            assert_eq!(MADE.load(Relaxed), n);
        }
        // several painters at once
        assert!(b.px.leave());
        struct All(*const Pixels);
        unsafe impl Sync for All {}
        let all = All(&b.px);
        let all = &all;
        std::thread::scope(|s| for _ in 0..4 { let was = &was; s.spawn(move || { let p: &Pixels = unsafe { &*all.0 }; let d: &Px = unsafe { &*p.as_ptr() }; assert!(**d == was[..]); }); });
        assert_eq!(MADE.load(Relaxed), 4);
        // somebody holds them
        { let _d = b.px.borrow(); assert!(!b.px.leave()); }
        // what is changed stays
        assert!(b.px.leave());
        b.px.borrow_mut()[5] ^= 1;
        assert!(!b.px.leave() && !b.px.again() && b.px.borrow()[5] == was[5] ^ 1);
        // nobody makes them only to throw them away
        let b = new();
        assert!(b.px.leave());
        MADE.store(0, Relaxed);
        b.px.free();
        assert_eq!((b.px.len(), MADE.load(Relaxed)), (0, 0));
    }
    /// A helper makes the pixels while somebody may already want them, change them or throw the photo away: whoever is first, they are made once, and they are right.
    #[test]
    fn made_early() {
        fn make(d: &[u8]) -> Option<Bmp> { if d[0] == 0 { return None; } Some(Bmp::with(300, 300, Fmt::Rgba, (0..360_000usize).map(|i| d[i % d.len()] ^ (i / 1000) as u8).collect())) }
        let d: Vec<u8> = (0..997u32).map(|i| (i * 31 >> 3) as u8 | 1).collect();
        let was = make(&d).unwrap().px.borrow().to_vec();
        let b = Bmp::with(300, 300, Fmt::Rgba, was.clone());
        b.px.from(d.clone(), Box::new(make));
        assert!(b.px.early().is_none(), "they are there");
        for n in 0..300u64 {
            assert!(b.px.leave());
            let f = b.px.early().unwrap();
            assert!(b.px.early().is_none(), "one is enough");
            match n % 6 {
                // it was in time
                0 => { f(); assert!(b.px.is_gone() && b.px.land() && !b.px.is_gone() && !b.px.land()); }
                // nobody had time for it, or it comes when all is over
                1 => { drop(f); b.px.late(); assert!(!b.px.land()); }
                2 => { assert!(!b.px.land() && **b.px.borrow() == was[..]); f(); assert!(!b.px.land()); }
                // at the same time
                _ => std::thread::scope(|s| {
                    s.spawn(f);
                    if n % 6 > 3 { std::thread::sleep(std::time::Duration::from_micros(n * 7 % 900)); }
                    assert!(**b.px.borrow() == was[..]);
                }),
            }
            assert!(**b.px.borrow() == was[..]);
        }
        // it goes while a helper is at it
        assert!(b.px.leave());
        let f = b.px.early().unwrap();
        std::thread::scope(|s| { s.spawn(f); drop(b); });
        // the file cannot be read any more: empty, and nobody waits for ever
        let b = Bmp::with(300, 300, Fmt::Rgba, was.clone());
        b.px.from(vec![0; 9], Box::new(make));
        assert!(b.px.leave());
        b.px.early().unwrap()();
        assert!(!b.px.land() && b.px.borrow().iter().all(|v| *v == 0));
    }
    /// A photo that stays packed: its own memory has something else, so a line that was not asked for would be seen.
    #[test]
    fn through_the_pack() {
        static AT: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
        static TIMES: AtomicUsize = AtomicUsize::new(0);
        fn need(a: usize, n: usize, lines: bool) -> bool { let (b, l) = (AT[0].load(Relaxed), AT[2].load(Relaxed)); assert!(b == 0 || a + n <= b || a >= b + l || a >= b && a + n <= b + l); lines && a >= b && a < b + l }
        fn read(a: usize, n: usize, to: *mut u8) {
            let (b, t, l) = (AT[0].load(Relaxed), AT[1].load(Relaxed), AT[2].load(Relaxed));
            assert!(a & (PAGE - 1) == 0 && to as usize & (PAGE - 1) == 0 && a + n * PAGE > b && a < b + l);
            TIMES.fetch_add(1, Relaxed);
            for p in a..a + n * PAGE { unsafe { to.add(p - a).write(if p >= b && p < b + l { ((t + p - b) as *const u8).read() } else { 0x55 }); } }
        }
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
        for (w, h, f) in [(311, 400, Fmt::Rgba), (1080, 130, Fmt::Rgba), (301, 500, Fmt::Rgb565), (40000, 3, Fmt::Rgba)] {
            let real: Vec<u8> = (0..w as usize * h as usize * f.bpp()).map(|_| next() as u8).collect();
            let sh = |d: Vec<u8>| { let b = Rc::new(Bmp::with(w, h, f, d)); (Shader { kind: Kind::Image(b.clone(), 0, 0), local: Matrix::ID, lut: vec![], tile: 0 }, b) };
            let ((a, _), (b, photo)) = (sh(real.clone()), sh(vec![0xa7; real.len()]));
            for m in [Matrix::ID, Matrix::translate(-3., 2.), Matrix::translate(-3.3, 2.6), Matrix::scale(0.37, 0.41), Matrix::scale(1.5, 1.5), Matrix::scale(2.7, 1.9), Matrix([0.8, 0., 3., 0., -1.3, h as f32, 0., 0., 1.])] {
                for (t, e) in [(-5, h + 9), (1, 2), (h / 3, h / 2 + 1)] {
                    let (mut p, mut q) = (vec![0u32; 501], vec![0u32; 501]);
                    let clip = IRect::new(-5, t, 496, e);
                    AT[1].store(real.as_ptr() as usize, Relaxed);
                    AT[2].store(real.len(), Relaxed);
                    AT[0].store(photo.px.borrow().as_ptr() as usize, Relaxed);
                    need_by(need, read);
                    let (was, look) = (TIMES.load(Relaxed), b.need(&m, &clip, true));
                    NEED.store(0, Relaxed);
                    for y in t..e { a.row(&m, -5, y, true, &mut p); b.row(&m, -5, y, true, &mut q); assert!(p == q, "line {y} of {w} x {h} with {:?}", m.0); }
                    drop(look);
                    assert!(TIMES.load(Relaxed) > was);
                    // without it the photo's own memory counts again
                    b.row(&Matrix::ID, 0, 0, true, &mut q);
                    assert!(q[..40].iter().all(|v| *v == if f == Fmt::Rgba { 0xa7a7_a7a7 } else { from565(0xa7a7) }));
                }
            }
        }
        NEED.store(0, Relaxed);
    }
    /// Pixels between two others, four at a time and one after the other
    #[test]
    fn stretched_lines() {
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
        for (n, m) in [(16usize, 40usize), (40, 16), (57, 72), (9, 9)] { for off in [0i64, -90_000, 7_000, 300_000] {
            let l: Vec<u32> = (0..n).map(|_| next() as u32).collect();
            let step = (n as i64 * 65536) / m as i64;
            let mut out = vec![0; m];
            stretch(&l, &l, 0, off, step, &mut out);
            for (k, o) in out.iter().enumerate() {
                let p = (off + step * k as i64).clamp(0, (n as i64 - 1) << 16);
                let (i, f) = ((p >> 16) as usize, (p >> 8 & 255) as u32);
                let (a, b) = (l[i], l[(i + 1).min(n - 1)]);
                for s in [0, 8, 16, 24] { assert_eq!(o >> s & 255, ((a >> s & 255) * (256 - f) + (b >> s & 255) * f) >> 8, "{n} to {m} from {off}, {k}"); }
            }
        } }
    }
    /// A video that is shown turned looks like one that was made upright.
    #[test]
    fn turned_video() {
        let (w, h, crop) = (48usize, 32usize, [4, 2, 40, 28]);
        let v = |x: usize, y: usize| (x * 37 + y * 101 + x * y * 7) as u8;
        let f = crate::h264::Shot::made(w, h, crop, |p, x, y| if p == 0 { v(x, y) } else { 90 + p as u8 * 30 });
        for turn in 1..4u8 {
            let b = Bmp::video(f.turned(turn));
            let (bw, bh) = if turn & 1 != 0 { (28usize, 40usize) } else { (40, 28) };
            assert_eq!((b.w, b.h), (bw as i32, bh as i32));
            // the upper left corner of what is seen: the lower left, lower right, upper right one of what there is
            let from = |x: usize, y: usize| match turn { 1 => (y, 27 - x), 2 => (39 - x, 27 - y), _ => (39 - y, x) };
            let up = Bmp::video(crate::h264::Shot::made(48, 48, [0, 0, bw, bh], |p, x, y| if p > 0 { 90 + p as u8 * 30 } else if x < bw && y < bh { let (x, y) = from(x, y); v(x + 4, y + 2) } else { 0 }));
            for y in 0..bh as i32 { for x in 0..bw as i32 { assert_eq!(b.get(&[], x, y), up.get(&[], x, y), "{turn}: {x} {y}"); } }
            for (sy, step) in [(0x8000i64, 0x10000i64), (0x4_c000, 0x1_8000), (0x100_0000, 0x7000)] { let (mut p, mut q) = (vec![0u32; 20], vec![0u32; 20]); for (b, o) in [(&b, &mut p), (&up, &mut q)] { let f = b.yuv.as_ref().unwrap(); Yuv::of(f).row(f, 0x8000, sy, step, o); } assert_eq!(p, q, "{turn}: {sy}"); }
        }
    }
    /// Lines of video agree with colours worked out one by one.
    #[test]
    fn video_lines() {
        for y in [Yuv { y0: 16, y: 76309, rv: 104597, gu: 25675, gv: 53279, bu: 132201 }, Yuv { y0: 0, y: 65536, rv: 103206, gu: 12276, gv: 30679, bu: 121609 }] {
            let mut r = 0x1234_5678_9abc_def1u64;
            let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
            for w in [2usize, 16, 30, 64, 576] {
                let l: Vec<u8> = (0..w).map(|_| next() as u8).collect();
                let (u, v): (Vec<u8>, Vec<u8>) = ((0..w / 2).map(|_| next() as u8).collect(), (0..w / 2).map(|_| next() as u8).collect());
                let mut out = vec![0; w];
                y.line(&l, &u, &v, &mut out);
                let mut plain = vec![0; w];
                y.rest(&l, &u, &v, &mut plain, 0);
                assert_eq!(out, plain);
                for i in 0..w {
                    let at = |s: &[u8]| { let b = ((i + 1) / 2).min(s.len() - 1); (s[i / 2] as i32 + s[b] as i32) as f32 / 2. };
                    let (yy, uu, vv) = ((l[i] as i32 - y.y0) as f32 * y.y as f32 / 65536., at(&u) - 128., at(&v) - 128.);
                    let want = [yy + vv * y.rv as f32 / 65536., yy - uu * y.gu as f32 / 65536. - vv * y.gv as f32 / 65536., yy + uu * y.bu as f32 / 65536., 255.];
                    for (g, w) in out[i].to_ne_bytes().iter().zip(want) { assert!((*g as f32 - w.clamp(0., 255.)).abs() < 1.2, "{i}: {:?} for {want:?}", out[i].to_ne_bytes()); }
                }
            }
        }
    }    fn dice() -> impl FnMut() -> u64 { let mut r = 0x1234_5678_9abc_def1u64; move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r } }
    /// With and without AVX2, both ways
    fn ways(f: impl Fn(&str)) { f("as it comes"); #[cfg(target_arch = "x86_64")] super::super::wide::without(|| f("without AVX2")); }
    /// Every width, both ends, many steps: two lines, mixed and picked from, are what one gets pixel by pixel.
    #[test]
    fn stretched_anywhere() {
        ways(|how| {
            let mut next = dice();
            for n in (1..36usize).chain([67, 130]) { for m in (1..42usize).chain([99]) {
                let (a, b): (Vec<u32>, Vec<u32>) = ((0..n).map(|_| next() as u32).collect(), (0..n).map(|_| if next() % 9 == 0 { !0 } else { next() as u32 }).collect());
                let step = [0x10000, 1, 0x7000, 0x17fff, 0x18000, 0x2_8123, 0x9_0000, (n as i64 * 65536) / m as i64][next() as usize % 8];
                let off = [0i64, 0x8000, -90_000, 7_000, 300_000, -65536, 0x30000, -0x4_0001][next() as usize % 8];
                let fv = [0u32, 1, 128, 255, 77][next() as usize % 5];
                let mut out = vec![0; m];
                stretch(&a, &b, fv, off, step, &mut out);
                for (k, o) in out.iter().enumerate() {
                    let p = (off + step * k as i64).clamp(0, (n as i64 - 1) << 16);
                    let (i, f) = ((p >> 16) as usize, (p >> 8 & 255) as u32);
                    let j = (i + 1).min(n - 1);
                    for s in [0, 8, 16, 24] {
                        let (l, r) = (((a[i] >> s & 255) * (256 - fv) + (b[i] >> s & 255) * fv) >> 8, ((a[j] >> s & 255) * (256 - fv) + (b[j] >> s & 255) * fv) >> 8);
                        assert_eq!(o >> s & 255, (l * (256 - f) + r * f) >> 8, "{how}: {n} to {m} from {off}, step {step}, {fv} down, {k}");
                    }
                }
            } }
        });
    }
    /// The same from two lines of 16 bits
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn picked_anywhere() {
        ways(|how| {
            let mut next = dice();
            for n in (2..30usize).chain([67, 200]) { for m in (1..42usize).chain([99]) {
                let (a, b): (Vec<u16>, Vec<u16>) = ((0..n).map(|_| next() as u16).collect(), (0..n).map(|_| next() as u16).collect());
                let (x, y): (Vec<u32>, Vec<u32>) = (a.iter().map(|v| from565(*v as u32)).collect(), b.iter().map(|v| from565(*v as u32)).collect());
                let (step, off, fv) = ([0x10000i64, 0x9000, 0x17fff, 0x2_8123, 0x9_0000][next() as usize % 5], [0i64, 0x8000, -90_000, 7_000, 300_000][next() as usize % 5], [0u32, 1, 128, 255, 77][next() as usize % 5]);
                let (mut p, mut q) = (vec![0; m], vec![0; m]);
                pick(&a, &b, fv, off, step, &mut p);
                stretch(&x, &y, fv, off, step, &mut q);
                assert_eq!(p, q, "{how}: {n} to {m} from {off}, step {step}, {fv} down");
            } }
        });
    }
    /// Colours of a ramp, each worked out on its own
    #[test]
    fn ramps() {
        ways(|how| {
            let lut = ramp(&[0xffff_0000, 0x4000_ff00, 0xff12_3456], None);
            let mut next = dice();
            for n in (0..40usize).chain([333]) { for _ in 0..12 {
                let f = |v: u64| (v % 4000) as f32 / 1000. - 2.;
                let (a, b, x) = ((f(next()) * 200., f(next()) * 90.), (f(next()) * 200., f(next()) * 90.), (next() % 300) as i32 - 100);
                let sh = Shader { kind: Kind::Linear(a, b), local: Matrix::ID, lut: lut.clone(), tile: 0 };
                let (mut out, mut one) = (vec![0u32; n], vec![0u32; 1]);
                sh.row(&Matrix::ID, x, 7, false, &mut out);
                for (i, o) in out.iter().enumerate() { sh.row(&Matrix::ID, x + i as i32, 7, false, &mut one); assert_eq!(*o, one[0], "{how}: {n} from {x}, {i}"); }
            } }
        });
    }
    /// Lines of video, turned or not, from anywhere to anywhere, as they come out sample by sample
    #[test]
    fn video_anywhere() {
        ways(|how| {
            let mut next = dice();
            for (w, h, crop) in [(48usize, 32usize, [4usize, 2usize, 40usize, 28usize]), (112, 96, [0, 0, 112, 96]), (64, 64, [2, 0, 35, 33]), (32, 32, [0, 0, 17, 18]), (32, 32, [6, 6, 2, 2])] {
                let salt = next();
                let f = crate::h264::Shot::made(w, h, crop, |p, x, y| { let v = (x as u64 + 1) * 0x9E37_79B9 ^ (y as u64 + 1) * 0x7F4A_7C15 ^ (p as u64) << 9 ^ salt; (v ^ v >> 7 ^ v >> 13) as u8 });
                for turn in 0..4u8 {
                    let f = f.turned(turn);
                    let yuv = Yuv::of(&f);
                    let [cl, ct, cw, ch] = f.crop;
                    let (wide, high) = f.seen();
                    let sample = |p: usize, x: usize, y: usize| { let s = (p > 0) as usize; let (w, h) = (cw + s >> s, ch + s >> s); let (x, y) = match turn { 0 => (x, y), 1 => (y, h - 1 - x), 2 => (w - 1 - x, h - 1 - y), _ => (w - 1 - y, x) }; let (o, st) = f.plane(p); f.px[o + ((ct >> s) + y) * st + (cl >> s) + x] };
                    for _ in 0..160 {
                        let step = [0x10000i64, 0x10000, 0x15555, 0x8000, 0x2_4000, 0x7123][next() as usize % 6];
                        let sx = 0x8000 + [0i64, 0, 0x20000, 0x50000, 0x31234, -0x18000, wide as i64 * 0xc000][next() as usize % 7];
                        let sy = 0x8000 + (next() % ((high as u64 + 4) << 16)) as i64 - 0x20000;
                        let sy = if next() % 3 == 0 { sy & !0xffff | 0x8000 } else { sy };
                        let mut out = vec![0u32; [1, 7, 16, 33, 60, wide][next() as usize % 6]];
                        yuv.row(&f, sx, sy, step, &mut out);
                        let line: [Vec<u8>; 3] = std::array::from_fn(|p| { let s = (p > 0) as usize; let (n, m) = (wide + s >> s, high + s >> s); let y = ((sy >> s) - 32768).clamp(0, (m as i64 - 1) << 16); let (i, k) = ((y >> 16) as usize, (y >> 8 & 255) as u32); (0..n).map(|x| ((sample(p, x, i) as u32 * (256 - k) + sample(p, x, (i + 1).min(m - 1)) as u32 * k + 128) >> 8) as u8).collect() });
                        let mut rgb = vec![0u32; wide];
                        yuv.rest(&line[0], &line[1], &line[2], &mut rgb, 0);
                        for (k, o) in out.iter().enumerate() {
                            let p = (sx - 32768 + step * k as i64).clamp(0, (wide as i64 - 1) << 16);
                            let i = (p >> 16) as usize;
                            assert_eq!(*o, mix1(rgb[i], rgb[(i + 1).min(wide - 1)], (p >> 8 & 255) as u32), "{how}: {w}x{h} turned {turn}, from {sx},{sy}, step {step}, {k}");
                        }
                    }
                }
            }
        });
    }
    /// A line of more than 65,536 pixels, all of it, and steps that no number can hold
    #[test]
    fn very_long_lines() {
        let l: Vec<u32> = (0..70_000u32).map(|k| k / 300 * 0x10101 | 0xff00_0000).collect();
        let b = |w: i32, h: i32, l: &[u32]| Rc::new(Bmp::with(w, h, Fmt::Rgba, l.iter().flat_map(|v| v.to_le_bytes()).collect()));
        let two: Vec<u32> = l.iter().chain(&l).copied().collect();
        let sh = |b: Rc<Bmp>| Shader { kind: Kind::Image(b, 0, 0), local: Matrix::ID, lut: vec![], tile: 0 };
        for (s, y) in [(sh(b(70_000, 1, &l)), 0), (sh(b(70_000, 2, &two)), 0)] { ways(|how| {
            let k = 70_000. / 700.;
            let mut o = vec![0u32; 700];
            s.row(&Matrix::scale(k, 0.7), 0, y, true, &mut o);
            for (i, p) in o.iter().enumerate() { let want = l[((i as f32 + 0.5) * k) as usize]; assert!((p & 255).abs_diff(want & 255) <= 1, "{how} {i}: {p:x} for {want:x}"); }
        }); }
        let t = sh(b(8, 2, &two[..16]));
        for k in [1e6f32, 1e12, 1e16, 1e20, 1e38, f32::INFINITY, f32::NAN, 1e-30] { for m in [Matrix::scale(k, 1.), Matrix::scale(1., k), Matrix::scale(k, k), Matrix::translate(k, k)] { for x in [0, 7, 4000] { let mut o = vec![0u32; 1080]; for f in [true, false] { t.row(&m, x, 1, f, &mut o); } } } }
    }
    /// How long a line takes: cargo test --profile quick -p tinydroid-core speed_of_lines -- --ignored --nocapture
    #[test]
    #[ignore]
    fn speed_of_lines() {
        let mut next = dice();
        let time = |what: &str, n: usize, f: &mut dyn FnMut(i32)| { let mut best = f64::MAX; for _ in 0..12 { let t = std::time::Instant::now(); for y in 0..n { f(y as i32); } best = best.min(t.elapsed().as_nanos() as f64 / n as f64); } println!("{what}: {best:.0} ns a line"); };
        ways(|how| {
            let mut next = dice();
            println!("-- {how}");
            let clip = crate::h264::Shot::made(720, 1280, [0, 0, 720, 1280], |p, x, y| (x * 7 + y * 3 + p * 50) as u8);
            for (what, turn, w) in [("video 720 to 540", 0, 540usize), ("video 720 to 720", 0, 720), ("video, half turned", 2, 540), ("video, turned", 1, 540)] {
                let f = clip.turned(turn);
                let (sw, sh) = f.seen();
                let step = (sw as i64 * 65536) / w as i64;
                let lines = (sh * w / sw) as i32;
                let mut out = vec![0u32; w];
                time(what, lines as usize, &mut |y| Yuv::of(&f).row(&f, step / 2, step * y as i64 + step / 2, step, &mut out));
            }
            #[cfg(target_arch = "x86_64")]
            for (what, w, to) in [("16 bits, 1080 to 480", 1080usize, 480usize), ("16 bits, 640 to 480", 640, 480)] {
                let px: Vec<u16> = (0..w * 256).map(|_| next() as u16).collect();
                let mut out = vec![0u32; to];
                let step = (w as i64 * 65536) / to as i64;
                time(what, 255, &mut |y| { let y = y as usize; pick(&px[y * w..][..w], &px[(y + 1) * w..][..w], 77, step / 2 - 0x8000, step, &mut out) });
            }
            for (what, w, to) in [("photo 1080 to 480", 1080usize, 480usize), ("photo 640 to 480", 640, 480), ("photo 300 to 480", 300, 480)] {
                let px: Vec<u32> = (0..w * 256).map(|_| next() as u32).collect();
                let mut out = vec![0u32; to];
                let step = (w as i64 * 65536) / to as i64;
                time(what, 255, &mut |y| { let y = y as usize; stretch(&px[y * w..][..w], &px[(y + 1) * w..][..w], 77, step / 2 - 0x8000, step, &mut out) });
            }
        });
        let _ = next();
    }
}
