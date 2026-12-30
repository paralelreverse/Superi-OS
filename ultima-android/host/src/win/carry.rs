//! The picture on its way into the window.
//!
//! The device draws into a sheet: a picture in memory that Windows knows, with the colours in the order that windows have. A thread of its own copies
//! what has changed into the window. How long that takes is a matter of Windows and of the driver of the graphics card, which may still be busy with the
//! picture before; the app goes on with its next one meanwhile.
//!
//! A picture that was done quickly is not copied at once if others take longer: every one is seen the same time after the beat that it belongs to (fw/pulse.rs), and
//! until then it waits here. The next one is drawn into a second sheet if it comes meanwhile. What has not changed is copied from one to the other; that, and what has only
//! gone somewhere else, is done by whoever draws (`begin`, fw/view.rs).
//!
//! The thread uses nothing but the sheet and memory that is not part of the program's heap. Pages of that may be packed (cold.rs), and this is none of the
//! hands that are held while one of them comes back.
use super::api::*;
use tinydroid_core::fw::ledger::ticks;
use tinydroid_core::gfx::damage::FEW;
use tinydroid_core::gfx::fit::{room, turn, widen, Fit};
use tinydroid_core::gfx::geom::IRect;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};

/// A picture in memory that Windows can copy into a window: lines from top to bottom, four bytes for each pixel
struct Sheet { dc: H, bmp: H, old: H, px: usize, w: i32, h: i32 }
impl Sheet {
    const NONE: Sheet = Sheet { dc: 0, bmp: 0, old: 0, px: 0, w: 0, h: 0 };
    unsafe fn size(&mut self, w: i32, h: i32) -> bool {
        if self.px != 0 && (self.w, self.h) == (w, h) { return true; }
        self.free();
        if w <= 0 || h <= 0 { return false; }
        let i = Bmi { size: 40, w, h: -h, planes: 1, bits: 32, comp: 0, image: 0, xp: 0, yp: 0, used: 0, imp: 0, mask: [0; 3] };
        let mut px = 0usize;
        let dc = CreateCompatibleDC(0);
        if dc == 0 { return false; }
        let bmp = CreateDIBSection(dc, &i, 0, &mut px, 0, 0);
        if bmp == 0 || px == 0 { DeleteDC(dc); return false; }
        *self = Sheet { old: SelectObject(dc, bmp), dc, bmp, px, w, h };
        true
    }
    unsafe fn free(&mut self) { if self.dc != 0 { SelectObject(self.dc, self.old); DeleteObject(self.bmp); DeleteDC(self.dc); } *self = Sheet::NONE; }
}
/// Rectangles, without memory of the heap
#[derive(Clone, Copy)]
pub struct Parts { n: usize, r: [IRect; FEW] }
impl Parts {
    pub const NONE: Parts = Parts { n: 0, r: [IRect::new(0, 0, 0, 0); FEW] };
    pub fn of(r: IRect) -> Parts { let mut p = Parts::NONE; p.add(r); p }
    pub fn add(&mut self, r: IRect) { if self.n < FEW { self.r[self.n] = r; self.n += 1; } else { self.r[0] = self.r.iter().fold(r, |a, o| a.union(o)); self.n = 1; } }
    pub fn all(&self) -> &[IRect] { &self.r[..self.n] }
}
/// What is to be copied: these parts of the device's picture, which lies at `at` in the window. `cut`: something in the window lies over it. `whole`: at once, even if
/// it has to be scaled and that takes more memory.
#[derive(Clone, Copy)]
pub struct Job { pub wnd: H, pub parts: Parts, pub at: Rect, pub cut: Rect, pub whole: bool }

// whoever draws may write to a sheet as long as there is no job for it, and have the rest while there is none at all (`rest`)
static mut SHEETS: [Sheet; 2] = [Sheet::NONE; 2];
/// The sheet with the newest picture
static mut NOW: usize = 0;
static mut STRIP: Sheet = Sheet::NONE;
static mut FIT: Fit = Fit::new();
/// Memory for `Fit`, and how much
static mut MEM: (usize, usize) = (0, 0);

/// `jobs`: with the sheet and the time (of the fine clock) before which it is not to be seen, the first one first; it stays there until it is copied
struct Belt { jobs: [Option<(Job, usize, i64)>; 2], there: bool }
static BELT: Mutex<Belt> = Mutex::new(Belt { jobs: [None; 2], there: false });
static GO: Condvar = Condvar::new();
static DONE: Condvar = Condvar::new();
/// How often, how long altogether in ns, what of that in ticks of the processor was work of this thread and how many ticks went by, the longest one, and how long
/// pictures have waited for their time
static COUNT: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

fn belt() -> MutexGuard<'static, Belt> { BELT.lock().unwrap_or_else(|e| e.into_inner()) }
/// Wait until this is no longer so.
fn while_(mut f: impl FnMut(&Belt) -> bool) { let mut b = belt(); while f(&b) { b = DONE.wait(b).unwrap_or_else(|e| e.into_inner()); } }
/// Wait until all copies are done.
pub fn rest() { while_(|b| b.jobs[0].is_some()) }
fn clock() -> i64 { let mut t = 0i64; unsafe { QueryPerformanceCounter(&mut t); } t }
fn hz() -> i64 { static HZ: std::sync::OnceLock<i64> = std::sync::OnceLock::new(); *HZ.get_or_init(|| { let mut t = 0i64; unsafe { QueryPerformanceFrequency(&mut t); } t.max(1) }) }
/// The moment of the fine clock in so many ns
pub fn after(ns: u64) -> i64 { clock() + (ns as i128 * hz() as i128 / 1_000_000_000) as i64 }
/// Is there a sheet with something in it?
#[allow(static_mut_refs)]
pub fn there() -> bool { unsafe { SHEETS[NOW].px != 0 } }
/// A new picture begins, for a device of this size: where does it go, and where is the last one (0: there is none)? Into the sheet with the last one, unless that has
/// to wait for its time. None: there is no memory for it.
#[allow(static_mut_refs)]
pub fn begin(dev: (i32, i32)) -> Option<(usize, usize)> {
    unsafe {
        let (now, next) = (NOW, 1 - NOW);
        if SHEETS[now].px == 0 || (SHEETS[now].w, SHEETS[now].h) != dev { free(); return if SHEETS[0].size(dev.0, dev.1) { Some((SHEETS[0].px, 0)) } else { None }; }
        let waits = { let b = belt(); let t = clock(); b.jobs.iter().flatten().any(|j| j.1 == now && j.2 > t + hz() / 1000) };
        if waits {
            while_(|b| b.jobs.iter().flatten().any(|j| j.1 == next));
            if SHEETS[next].size(dev.0, dev.1) { NOW = next; return Some((SHEETS[next].px, SHEETS[now].px)); }
        }
        while_(|b| b.jobs.iter().flatten().any(|j| j.1 == now));
        Some((SHEETS[now].px, SHEETS[now].px))
    }
}
/// A line of colours as the device has them, with 32 or 16 bits for each pixel
unsafe fn line(l: &[u8], to: *mut u8, w: usize) { if l.len() < w * 4 { widen(l.as_ptr(), to, w) } else { turn(l.as_ptr(), to, w) } }
fn fits(dev: (i32, i32), part: &IRect, stride: usize) -> bool { part.l >= 0 && part.t >= 0 && part.r <= dev.0 && part.b <= dev.1 && !part.empty() && stride >= part.w() as usize * 2 }
/// New lines for the sheet with the last picture. False: there is no memory for them.
#[allow(static_mut_refs)]
pub fn lines(dev: (i32, i32), part: &IRect, px: &[u8], stride: usize) -> bool {
    if !fits(dev, part, stride) { return true; }
    rest();
    unsafe {
        let s = &mut SHEETS[NOW];
        if !s.size(dev.0, dev.1) { return false; }
        for (y, l) in (part.t..part.b).zip(px.chunks_exact(stride)) { line(l, (s.px + (y as usize * dev.0 as usize + part.l as usize) * 4) as *mut u8, part.w() as usize); }
    }
    true
}
/// A small change of a picture that stands still goes straight into a window of the same size: nobody keeps a sheet for a clock.
#[allow(static_mut_refs)]
pub fn small(j: &Job, dev: (i32, i32), part: &IRect, px: &[u8], stride: usize) {
    if !fits(dev, part, stride) { return; }
    rest();
    unsafe {
        if !STRIP.size(dev.0, part.h().max(128)) { return; }
        for (y, l) in px.chunks_exact(stride).take(part.h() as usize).enumerate() { line(l, (STRIP.px + y * dev.0 as usize * 4) as *mut u8, part.w() as usize); }
        let dc = GetDC(j.wnd);
        if dc == 0 { return; }
        if j.cut.r > j.cut.l { ExcludeClipRect(dc, j.cut.l, j.cut.t, j.cut.r, j.cut.b); }
        BitBlt(dc, j.at.l + part.l, j.at.t + part.t, part.w(), part.h(), STRIP.dc, 0, 0, COPY);
        // the next lines go to the same place in memory
        GdiFlush();
        ReleaseDC(j.wnd, dc);
    }
}
/// The picture is whole now: into the window with it, but not before this moment of the fine clock.
pub fn go(j: Job, when: i64) {
    let sheet = unsafe { NOW };
    let mut b = belt();
    if !b.there {
        b.there = true;
        // it has to be on time, and does not have much to do
        if std::thread::Builder::new().name("window".into()).stack_size(256 << 10).spawn(work).is_err() { b.there = false; drop(b); unsafe { copy(&j, sheet); } return; }
    }
    // there is always a place: a sheet has at most one job, and `begin` waits for the last one of its own
    let k = b.jobs.iter().position(|j| j.is_none()).unwrap_or(1);
    b.jobs[k] = Some((j, sheet, when));
    GO.notify_one();
}
fn work() {
    // a timer that is exact to a tenth of a millisecond, as far as there is one
    let tick = unsafe { SetThreadPriority(GetCurrentThread(), 1); let t = CreateWaitableTimerExW(0, 0, 2, 0x1f_0003); if t != 0 { t } else { CreateWaitableTimerExW(0, 0, 0, 0x1f_0003) } };
    let mut b = belt();
    loop {
        let Some((mut j, mut sheet, when)) = b.jobs[0] else { b = GO.wait(b).unwrap_or_else(|e| e.into_inner()); continue };
        let early = when - clock();
        if early > hz() / 10_000 {
            drop(b);
            let due = -((early.min(hz() / 10) as i128 * 10_000_000 / hz() as i128) as i64);
            COUNT[5].fetch_add(-due as u64 * 100, Relaxed);
            unsafe { if tick == 0 || SetWaitableTimer(tick, &due, 0, 0, 0, 0) == 0 || WaitForSingleObject(tick, 200) != 0 { Sleep((-due / 10_000) as u32); } }
            b = belt();
        }
        // the one after it is due, too: nobody would see this one
        let mut n = 1;
        if let Some((k, s, w)) = b.jobs[1] { if w <= clock() && k.wnd == j.wnd { (n, sheet) = (2, s); let mut p = j.parts; for r in k.parts.all() { p.add(*r); } j = Job { parts: p, ..k }; } }
        drop(b);
        unsafe { copy(&j, sheet); }
        b = belt();
        b.jobs = if n == 2 { [None; 2] } else { [b.jobs[1], None] };
        DONE.notify_all();
    }
}
/// Copy, and see what that costs.
unsafe fn copy(j: &Job, sheet: usize) {
    let own = || { let mut t = 0u64; QueryThreadCycleTime(GetCurrentThread(), &mut t); t };
    let (a, c, t) = (clock(), own(), ticks());
    let dc = GetDC(j.wnd);
    if dc != 0 { put(dc, j, sheet); GdiFlush(); ReleaseDC(j.wnd, dc); }
    let ns = ((clock() - a).max(0) as i128 * 1_000_000_000 / hz() as i128) as u64;
    for (o, v) in COUNT.iter().zip([1, ns, own().wrapping_sub(c), ticks().wrapping_sub(t)]) { o.fetch_add(v, Relaxed); }
    COUNT[4].fetch_max(ns, Relaxed);
}
/// Since the last time: how many pictures, ms for each, what of it was work of the processor, the longest one, and how long each waited for its time
pub fn cost() -> (u64, f64, f64, f64, f64) {
    let v: [u64; 6] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let each = |k: usize| v[k] as f64 / 1e6 / v[0].max(1) as f64;
    (v[0], each(1), each(1) * (v[2] as f64 / v[3].max(1) as f64).min(1.), v[4] as f64 / 1e6, each(5))
}
/// Somebody wants it at once, such as a window that has to draw itself.
pub fn paint(dc: H, j: &Job) { rest(); unsafe { put(dc, j, NOW); GdiFlush(); } }
#[allow(static_mut_refs)]
unsafe fn put(dc: H, j: &Job, sheet: usize) {
    let (s, a) = (&SHEETS[sheet], j.at);
    if s.px == 0 { return; }
    if j.cut.r > j.cut.l { ExcludeClipRect(dc, j.cut.l, j.cut.t, j.cut.r, j.cut.b); }
    if a.r - a.l <= 0 || a.b - a.t <= 0 { return; }
    for p in j.parts.all() { one(dc, j, sheet, p.sect(&IRect::new(0, 0, s.w, s.h))); }
}
#[allow(static_mut_refs)]
unsafe fn one(dc: H, j: &Job, sheet: usize, p: IRect) {
    let (s, a) = (&SHEETS[sheet], j.at);
    let (w, h, to) = (s.w, s.h, (a.r - a.l, a.b - a.t));
    if p.empty() { return; }
    if to == (w, h) { BitBlt(dc, a.l + p.l, a.t + p.t, p.w(), p.h(), s.dc, p.l, p.t, COPY); return; }
    // another size: what has changed, and the pixels between that and its neighbours
    let low = |v: i32, to: i32, all: i32| (((v - 1) as i64 * to as i64).div_euclid(all as i64) as i32).max(0);
    let high = |v: i32, to: i32, all: i32| (((v + 1) as i64 * to as i64 / all as i64) as i32 + 1).min(to);
    let r = [low(p.l, to.0, w), low(p.t, to.1, h), high(p.r, to.0, w), high(p.b, to.1, h)];
    let many = if j.whole { to.1 } else { to.1.min(64) };
    if !STRIP.size(to.0, many) { return; }
    let n = room(to.0);
    if MEM.1 < n { if MEM.0 != 0 { VirtualFree(MEM.0, 0, 0x8000); } MEM = (VirtualAlloc(0, n, 0x3000, 4), n); if MEM.0 == 0 { MEM.1 = 0; return; } }
    let mut y = r[1];
    while y < r[3] {
        let e = (y + many).min(r[3]);
        FIT.draw(MEM.0 as *mut u8, s.px as *const u8, w as usize * 4, (w, h), to, [r[0], y, r[2], e], (STRIP.px + r[0] as usize * 4) as *mut u8, to.0 as usize * 4);
        BitBlt(dc, a.l + r[0], a.t + y, r[2] - r[0], e - y, STRIP.dc, r[0], 0, COPY);
        // the next lines go to the same place in memory
        GdiFlush();
        y = e;
    }
}
const COPY: u32 = 0xcc_0020;
/// Nothing moves any more: give the memory back.
#[allow(static_mut_refs)]
pub fn free() { rest(); unsafe { for s in SHEETS.iter_mut() { s.free(); } NOW = 0; STRIP.free(); if MEM.0 != 0 { VirtualFree(MEM.0, 0, 0x8000); } MEM = (0, 0); FIT = Fit::new(); } }
/// How many bytes there are at the moment
#[allow(static_mut_refs)]
pub fn bytes() -> usize { unsafe { [&SHEETS[0], &SHEETS[1], &STRIP].iter().map(|s| s.w as usize * s.h as usize * 4).sum::<usize>() + MEM.1 } }
