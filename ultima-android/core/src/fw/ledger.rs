//! Where does the time of a picture go? Counted while a game runs, and in other apps for a few seconds when something moves and the pictures
//! come too slowly. It is told to the log: only somebody's own computer has his processor, his graphics card and his apps.
use crate::heap::PARTS;
use crate::vm::*;
use std::fmt::Write;

/// Kinds of work: code of the app that is translated or interpreted, OpenGL, other functions of the system, calls of the kernel; what has changed
/// on the screen, drawing that, giving it to the window (these three are always counted); the collector
pub const ARM: usize = 0;
pub const GL: usize = 1;
pub const OWN: usize = 2;
pub const KERNEL: usize = 3;
pub const LOOK: usize = 4;
pub const PAINT: usize = 5;
pub const HAND: usize = 6;
pub const GC: usize = 7;
/// Taking over what is in the last picture already
pub const COPY: usize = 8;
const KINDS: usize = 9;
const NAMES: [&str; KINDS] = ["ARM", "OpenGL", "system functions", "kernel", "finding changes", "drawing", "to the window", "GC", "copying"];
/// How long slow pictures are looked at, and how long nobody looks after that
const SPELL: u64 = 5_000_000_000;
const PAUSE: u64 = 20_000_000_000;
/// So often at most
const MANY: u32 = 40;
/// Longer than that between two pictures is a pause and no slow picture.
const STILL: u64 = 150_000_000;
#[derive(Default)]
pub struct Ledger {
    pub on: bool,
    /// ticks of the processor for each kind, and how often
    pub t: [u64; KINDS], pub n: [u64; KINDS],
    /// Pixels that were drawn, and those that have only gone somewhere else
    pub px: u64, pub gone: u64,
    /// for each thread: ticks in code of the app
    each: Vec<(u32, u64)>,
    /// ticks and time when it began, pictures then, time that nobody needed
    t0: u64, at: u64, frames: u32, idle: u64, told: u32,
    /// the same for all threads together, from the scheduler
    ran: Vec<(u32, u64)>,
    /// Pictures that came one after the other: when the last one was there, how many, how long that took altogether, and how long the slowest one of them
    row: Row,
    /// Until when slow pictures are looked at, and from when on that may be again; how often it was told
    until: u64, again: u64, slow: u32,
}
#[derive(Default, Clone, Copy)]
struct Row { last: u64, n: u32, ns: u64, worst: u64, late: u32 }
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn ticks() -> u64 { unsafe { core::arch::x86_64::_rdtsc() } }
#[cfg(not(target_arch = "x86_64"))]
pub fn ticks() -> u64 { 0 }
/// Who had the only turn for too long while something moved, and what that did to the main thread. Always counted: all but a few turns are short.
#[derive(Default)]
pub struct Held {
    /// thread, nice and the last native method in the longest one; how often, how long that one was, time of the collector in all of them
    list: Vec<(String, i32, u32, u32, u64, u64)>,
    /// since when the main thread could run but does not, and the longest time of that; which thread was at it then
    pub ready: u64, waited: u64, who: String,
    /// Collections: how many of each sort and the time they took, the longest pause, what sort that was and what its parts took. How often unused memory was
    /// looked for, packed or given back, time and longest time of that
    gcs: [(u32, u64); 4], pause: u64, which: (usize, [u64; PARTS.len()]), packs: u32, pack: u64, most: (u64, &'static str),
    late: Late,
    at: u64, again: u64, told: u32,
}
/// What the main thread did for pictures that took it longer than there was time. Which pages of an app are slow often depends on what is in them, so the log says in which methods the
/// time went.
#[derive(Default)]
struct Late {
    /// Since the last picture: ns in which the main thread worked, could have worked but somebody else had the turn, waited for somebody; of all of that the collector
    now: [u64; 4],
    /// Where it was at the end of its turns: us, how many methods, and those, the innermost first; the same once more if it waited there for somebody
    trail: Vec<u32>,
    /// Since when it works (0: it does not); since when it waits for somebody, where that is in `trail`, and what the collector took meanwhile
    began: u64, away: u64, from: usize, hid: u64,
    /// Since when it has all that it wants (0: it does not)
    rests: u64,
    /// pages that somebody had come back for by then, and the time that took; when the last picture was there
    pages: (u64, u64), last: u64,
    /// The late ones together: how many, how long they took, the longest, `now` and `pages` of all of them
    n: u32, ns: u64, worst: u64, sum: [u64; 4], opened: (u64, u64),
    /// us for each method: with what it calls, and by itself, and how deep it was at most; the same while it waited
    works: Map<u32, (u32, u32, u32)>, waits: Map<u32, (u32, u32, u32)>,
}
/// The main thread has rested from `rests` on (0: it did not) until it `began` again: is what it did before, `work`, over and done with? If that took longer than a beat
/// it is what the next picture is late for, unless that comes much later
fn idle(rests: u64, began: u64, every: u64, work: u64) -> bool { rests != 0 && began >= rests + if work < every { every / 4 } else { 2 * every } }
/// Set in the first word of an entry: it waited.
const WAITED: u32 = 1 << 31;
/// Words of a picture that is not slow only because of this
const TRAIL: usize = 8 << 10;
impl Late {
    fn turn(&mut self, vm: &Vm, id: u32, now: u64, ns: u64, gc: u64) {
        let Some(Some(t)) = vm.threads.get(vm.main_tid as usize) else { return };
        // it has all that it wants, and rests
        let rests = matches!(t.wait, Wait::Poll(_) | Wait::Never);
        if id != vm.main_tid {
            if rests { return; }
            self.now[3] += gc;
            if t.wait == Wait::None { self.now[1] += ns.saturating_sub(gc); } else { self.hid += gc; }
            return;
        }
        if self.began == 0 { self.began = now - ns.min(now); }
        self.worked(vm, t, now, gc);
        self.began = 0;
        self.rests = if rests { now } else { 0 };
        if !rests && t.wait != Wait::None { (self.away, self.hid) = (now, 0); }
    }
    /// It has worked until now, and whatever it waited for before that was there.
    fn worked(&mut self, vm: &Vm, t: &Thread, now: u64, gc: u64) {
        let us = |ns: u64| (ns / 1000).min(WAITED as u64 - 1) as u32;
        let began = std::mem::replace(&mut self.began, now);
        // It has rested meanwhile: what it did before that has kept nobody waiting. Without this little things add up, a timer here and there or something that moves where nobody
        // sees it, and after a second of that the next picture is called late
        if idle(std::mem::take(&mut self.rests), began, vm.ext.fw.pulse.every(), self.now.iter().sum()) { (self.now, self.away, self.hid, self.pages) = ([0; 4], 0, 0, vm.host.opened()); self.trail.clear(); }
        let since = std::mem::take(&mut self.away);
        if since != 0 {
            let w = began.saturating_sub(since + std::mem::take(&mut self.hid));
            self.now[2] += w;
            // (the last picture may have been there while it waited)
            if self.from + 1 < self.trail.len() { let e = self.from + 2 + self.trail[self.from + 1] as usize; let a = self.trail.len(); self.trail.extend_from_within(self.from..e); self.trail[a] = us(w) | WAITED; }
        }
        let ns = now.saturating_sub(began);
        self.now[0] += ns.saturating_sub(gc);
        self.now[3] += gc;
        self.from = usize::MAX - 1;
        if t.dead || self.trail.len() > TRAIL { return; }
        let l = vm.frames(t);
        self.from = self.trail.len();
        self.trail.push(us(ns));
        self.trail.push(l.len() as u32);
        self.trail.extend(l.iter().map(|x| x.0));
    }
    /// A picture is there; there could be one every `every`.
    fn there(&mut self, now: u64, every: u64, pages: (u64, u64), cost: Option<&mut super::pulse::Cost>) -> Option<Late> {
        let (n, was) = (std::mem::take(&mut self.now), std::mem::replace(&mut self.pages, pages));
        self.from = usize::MAX - 1;
        let d = now - std::mem::replace(&mut self.last, now).min(now);
        let work: u64 = n.iter().sum();
        if d > 1_000_000_000 || work < every + every / 4 { self.trail.clear(); return None; }
        // before it began there may have been a pause
        let d = d.min(work + work / 4);
        let pages = (pages.0.saturating_sub(was.0), pages.1.saturating_sub(was.1));
        self.count(d, n, pages, None);
        // somebody measures: this one alone, too
        let one = cost.map(|c| { c.late.push(((d / 1000) as u32, c.each.len() as u32)); let mut l = Late::default(); l.count(d, n, pages, Some(&self.trail)); l });
        self.trail.clear();
        one
    }
    /// One more late picture, that has left `trail` (or its own)
    fn count(&mut self, d: u64, n: [u64; 4], pages: (u64, u64), trail: Option<&[u32]>) {
        (self.n, self.ns, self.worst) = (self.n + 1, self.ns + d, self.worst.max(d));
        for (s, n) in self.sum.iter_mut().zip(n) { *s += n; }
        self.opened = (self.opened.0 + pages.0, self.opened.1 + pages.1);
        let trail = trail.unwrap_or(&self.trail);
        let mut i = 0;
        while i + 1 < trail.len() {
            let (us, l) = (trail[i], &trail[i + 2..][..trail[i + 1] as usize]);
            i += 2 + l.len();
            let to = if us & WAITED != 0 { &mut self.waits } else { &mut self.works };
            let us = us & !WAITED;
            // (one that calls itself counts once)
            for (k, m) in l.iter().enumerate() { if !l[..k].contains(m) { let e = to.entry(*m).or_default(); e.0 += us; e.2 = e.2.max((l.len() - k) as u32); } }
            if let Some(m) = l.first() { to.entry(*m).or_default().1 += us; }
        }
    }
    fn tell(&self, vm: &Vm) -> String {
        let per = |ns: u64| format!("{:.1}", ns as f64 / 1e6 / self.n as f64);
        let mut s = format!("late frames: {}, {} ms on average, {:.0} at most: main works {}, is ready but waits {}, waits for another thread {}, GC {}", self.n, per(self.ns), self.worst as f64 / 1e6, per(self.sum[0]), per(self.sum[1]), per(self.sum[2]), per(self.sum[3]));
        if self.opened.0 != 0 { let _ = write!(s, "; {} pages opened again, {} ms", self.opened.0 / self.n as u64, per(self.opened.1)); }
        for (l, all, own) in [(&self.works, "main works in", "innermost"), (&self.waits, "main waits in", "")] {
            let sum: u32 = l.values().map(|x| x.1).sum();
            if sum < 2000 * self.n { continue; }
            let mut v: Vec<_> = l.iter().map(|(m, x)| (*m, *x)).collect();
            let part = |us: u32| us as u64 * 100 / sum as u64;
            // what everything goes through says nothing, but for its end: there it happens
            let mut deep: Vec<u32> = v.iter().filter(|x| part(x.1.0) >= 97).map(|x| x.1.2).collect();
            deep.sort_by_key(|d| std::cmp::Reverse(*d));
            let end = deep.get(5).map_or(0, |d| d + 1);
            let mut list = |name: &str, by: fn(&(u32, u32, u32)) -> u32, many: usize, least: u32| {
                v.sort_by_key(|x| (std::cmp::Reverse((part(by(&x.1)), x.1.2)), x.0));
                let w: Vec<String> = v.iter().filter(|x| { let p = part(by(&x.1)); p >= least as u64 && (p < 97 || x.1.2 >= end) }).take(many).map(|x| format!("{} {}%", called(vm, x.0), part(by(&x.1)))).collect();
                if !w.is_empty() { let _ = write!(s, "; {name}: {}", w.join(", ")); }
            };
            if own.is_empty() { list(all, |x| x.0, 10, 15); } else { list(all, |x| x.0, 40, 4); list(own, |x| x.1, 12, 2); }
        }
        s
    }
}
/// A turn longer than this is one that people can see
const LONG: u64 = 4_000_000;
impl Held {
    /// The main thread goes on: `name` had the turn before.
    #[inline]
    pub fn went(&mut self, now: u64, last: impl FnOnce() -> String) { self.late.began = now; let r = std::mem::take(&mut self.ready); if r != 0 && now.saturating_sub(r) > self.waited { self.waited = now - r; self.who = last(); } }
    pub fn collected(&mut self, sort: usize, ns: u64, parts: [u64; PARTS.len()]) {
        self.gcs[sort] = (self.gcs[sort].0 + 1, self.gcs[sort].1 + ns);
        if ns > self.pause { (self.pause, self.which) = (ns, (sort, parts)); }
    }
    pub fn kept(&mut self, ns: u64, what: &'static str) { (self.packs, self.pack) = (self.packs + 1, self.pack + ns); if ns > self.most.0 { self.most = (ns, what); } }
    fn note(&mut self, name: &str, nice: i32, m: u32, ns: u64, gc: u64) {
        match self.list.iter_mut().find(|x| x.0 == name) { Some(x) => { if ns > x.4 { (x.1, x.2, x.4) = (nice, m, ns); } x.3 += 1; x.5 += gc; } None => if self.list.len() < 32 { self.list.push((name.into(), nice, m, 1, ns, gc)) } }
    }
}
/// A turn is over that took `ns`, `gc` of it (or right behind it) for a collection.
#[inline]
pub fn turn(vm: &mut Vm, id: u32, now: u64, ns: u64, gc: u64) {
    if vm.ext.fw.game || !vm.ext.fw.pulse.busy(now) { vm.ext.fw.held.late.began = 0; return; }
    let mut l = std::mem::take(&mut vm.ext.fw.held.late);
    l.turn(vm, id, now, ns, gc);
    vm.ext.fw.held.late = l;
    if ns < LONG { return; }
    let (name, nice) = vm.threads.get(id as usize).and_then(|t| t.as_ref()).map_or(("?", 0), |t| (t.name.as_str(), t.nice));
    vm.ext.fw.held.note(name, nice, vm.cm, ns, gc);
}
/// Class and name of a method, short
fn called(vm: &Vm, m: u32) -> String { if m == crate::class::NONE || m == 0 || m as usize >= vm.methods.len() as usize { return "Java".into(); } let c = vm.cls(vm.mth(m).class).name(); format!("{}.{}", c.rsplit(['.', '/']).next().unwrap_or(&c), String::from_utf8_lossy(vm.mname(m))) }
/// Tell about that, if there is something to tell.
fn held(vm: &mut Vm, now: u64, on: bool) {
    let mut h = std::mem::take(&mut vm.ext.fw.held);
    // somebody measures, and wants to hear about all of them
    let asked = vm.ext.fw.pulse.cost.is_some();
    let k = &mut vm.ext.fw.held;
    (k.at, k.again, k.told, k.ready) = (if on { now } else { 0 }, h.again, h.told, h.ready);
    (k.late.last, k.late.pages, k.late.from, k.late.rests) = (h.late.last, h.late.pages, usize::MAX - 1, h.late.rests);
    if h.at == 0 || now < h.at + SPELL / 3 || (now < h.again || h.told >= MANY) && !asked || vm.ext.fw.game || h.late.n == 0 && h.list.is_empty() && h.waited < LONG && h.pause < LONG && h.most.0 < LONG { return; }
    (k.again, k.told) = (now + PAUSE, h.told + 1);
    h.list.sort_by_key(|x| std::cmp::Reverse(x.4));
    let ms = |t: u64| format!("{:.1}", t as f64 / 1e6);
    let mut s = format!("held up in {:.0} seconds: main is ready but waits {} ms at most{}", (now - h.at) as f64 / 1e9, ms(h.waited), if h.who.is_empty() { String::new() } else { format!(" (after {})", h.who) });
    for x in h.list.iter().take(5) { let _ = write!(s, "; {} (nice {}) {}x up to {} ms in {}{}", x.0.chars().take(24).collect::<String>(), x.1, x.3, ms(x.4), called(vm, x.2), if x.5 != 0 { format!(", GC {} ms", ms(x.5)) } else { String::new() }); }
    const SORTS: [&str; 4] = ["minor", "full", "step", "last"];
    let _ = write!(s, "; GC {} ms", ms(h.gcs.iter().map(|x| x.1).sum()));
    for (n, x) in SORTS.iter().zip(h.gcs).filter(|(_, x)| x.0 != 0) { let _ = write!(s, ", {n} {}x {} ms", x.0, ms(x.1)); }
    let _ = write!(s, ", longest pause {} ms", ms(h.pause));
    if h.pause >= LONG {
        let mut l: Vec<_> = PARTS.iter().zip(h.which.1).filter(|x| x.1 > h.pause / 10).collect();
        l.sort_by_key(|x| std::cmp::Reverse(x.1));
        let _ = write!(s, " ({}: {})", SORTS[h.which.0], l.iter().map(|(n, t)| format!("{n} {}", ms(*t))).collect::<Vec<_>>().join(", "));
    }
    let _ = write!(s, "; packing memory {}x {} ms, {} ms at most ({})", h.packs, ms(h.pack), ms(h.most.0), h.most.1);
    vm.log(5, "tinydroid", &s);
    if h.late.n > 1 { let s = h.late.tell(vm); vm.log(5, "tinydroid", &s); }
}
impl Ledger {
    /// `from` 0: when that began nobody counted yet.
    #[inline(always)]
    pub fn add(&mut self, k: usize, from: u64) { if from != 0 { self.t[k] += ticks().wrapping_sub(from); self.n[k] += 1; } }
    pub fn arm(&mut self, tid: u32, from: u64) {
        if from == 0 { return; }
        let d = ticks().wrapping_sub(from);
        self.t[ARM] += d;
        match self.each.iter_mut().find(|x| x.0 == tid) { Some(x) => x.1 += d, None => self.each.push((tid, d)) }
    }
    pub fn rest(&mut self, ns: u64) { self.idle += ns; }
    /// A picture is there; `every`: one could come so often. Returns true if it is time to look where the time goes.
    pub fn there(&mut self, now: u64, every: u64) -> bool {
        let r = &mut self.row;
        let d = now.saturating_sub(std::mem::replace(&mut r.last, now));
        if d > STILL { if !self.on { *r = Row { last: now, ..Default::default() }; } return false; }
        r.n += 1;
        r.ns += d;
        r.worst = r.worst.max(d);
        r.late += (d > every + every / 2) as u32;
        !self.on && r.n >= 20 && r.ns / r.n as u64 > every + every / 3 && now >= self.again && self.slow < MANY
    }
}
/// Between two steps of the device: is it time to tell?
pub fn tick(vm: &mut Vm, now: u64) {
    let game = vm.ext.fw.game;
    // what holds pictures up is told in the middle of a movement, too, and as soon as it is over
    let (at, busy) = (vm.ext.fw.held.at, !game && vm.ext.fw.pulse.busy(now));
    if busy && at == 0 || at != 0 && (!busy || now > at + 2 * SPELL) { held(vm, now, busy); }
    let l = &mut vm.ext.fw.ledger;
    let on = game || now < l.until;
    if !l.on { if on { begin(vm, now); } return; }
    if game { if now < l.at + if l.told < 6 { 10_000_000_000 } else { 60_000_000_000 } { return; } }
    // nothing moves any more, or it was looked at for long enough
    else if on && now < l.row.last + 2 * STILL { return; }
    let l = std::mem::take(&mut vm.ext.fw.ledger);
    let keep = Ledger { again: now + PAUSE, slow: l.slow, told: l.told, ..Default::default() };
    // in an app that waits itself nothing is slow: a video, or something that turns with thirty pictures a second
    if !game && (l.row.n < 20 || l.idle * 2 > now - l.at) { vm.ext.fw.ledger = keep; return; }
    let ms = (now - l.at) as f64 / 1e6;
    let per = ticks().wrapping_sub(l.t0) as f64 / ms; // ticks in a millisecond
    let count = vm.ext.fw.screen.seq.wrapping_sub(l.frames).max(1);
    let n = count as f64;
    // the collector's own clock counts in ns
    let mut l = l;
    l.t[GC] = (l.t[GC] as f64 / 1e6 * per) as u64;
    let f = |t: u64| t as f64 / per / n;
    let mut s = format!("{:.1} frames per second, {:.1} ms per frame:", n * 1000. / ms, ms / n);
    for k in 0..KINDS { if l.t[k] != 0 { let _ = write!(s, " {} {:.1}", NAMES[k], f(l.t[k])); if matches!(k, GL | OWN | KERNEL) { let _ = write!(s, " ({:.0}x)", l.n[k] as f64 / n); } if k == ARM {
        let mut e = l.each.clone();
        e.sort_by_key(|x| std::cmp::Reverse(x.1));
        let w: Vec<String> = e.iter().take(6).filter(|x| f(x.1) >= 0.05).map(|x| format!("{} {:.1}", vm.threads.get(x.0 as usize).and_then(|t| t.as_ref()).map_or("?".into(), |t| t.name.chars().take(24).collect::<String>()), f(x.1))).collect();
        let _ = write!(s, " [{}]", w.join(", "));
    } if k == PAINT { let _ = write!(s, " ({:.0} thousand pixels, {:.0} thousand moved)", l.px as f64 / n / 1000., l.gone as f64 / n / 1000.); } s.push(','); } }
    // all that threads did, without what is above, is Java
    let mut ran: Vec<(u64, &str)> = vm.threads.iter().flatten().map(|t| (t.ns - l.ran.iter().find(|x| x.0 == t.id).map_or(0, |x| x.1.min(t.ns)), t.name.as_str())).collect();
    let all: u64 = ran.iter().map(|x| x.0).sum();
    let known = l.t.iter().sum::<u64>() as f64 / per;
    ran.sort_by_key(|x| std::cmp::Reverse(x.0));
    let w: Vec<String> = ran.iter().take(6).map(|x| (x.0 as f64 / 1e6 / n, x.1)).filter(|x| x.0 >= 0.1).map(|x| format!("{} {:.1}", x.1.chars().take(24).collect::<String>(), x.0)).collect();
    let _ = write!(s, " Java {:.1}, idle {:.1}; threads: {}", ((all as f64 / 1e6 - known) / n).max(0.), l.idle as f64 / 1e6 / n, w.join(", "));
    let r = l.row;
    if r.n > 0 { let _ = write!(s, "; late {} of {}, {} ms at most", r.late, r.n, r.worst / 1_000_000); }
    let e = std::mem::take(&mut vm.ext.fw.pulse.even);
    if e.all > 0 { let _ = write!(s, "; uneven {} and not seen {} of {}", e.uneven, e.lost, e.all); }
    let (all, late) = crate::gl::host::lagged();
    if all > 0 { let _ = write!(s, "; graphics card late {late} of {all}"); }
    let (w, h) = (vm.ext.fw.screen.w, vm.ext.fw.screen.h);
    let _ = write!(s, "; screen {w}x{h}{}", vm.host.way(count));
    vm.log(5, "tinydroid", &s);
    vm.ext.fw.ledger = Ledger { slow: keep.slow + !game as u32, told: keep.told + game as u32, ..keep };
    if game { begin(vm, now); }
}
/// Count from now on.
fn begin(vm: &mut Vm, now: u64) {
    let _ = (vm.host.way(0), crate::gl::host::lagged());
    vm.ext.fw.pulse.even = Default::default();
    let ran = vm.threads.iter().flatten().map(|t| (t.id, t.ns)).collect();
    let l = &mut vm.ext.fw.ledger;
    *l = Ledger { on: true, told: l.told, slow: l.slow, until: l.until, t0: ticks(), at: now, frames: vm.ext.fw.screen.seq, ran, row: Row { last: now, ..Default::default() }, ..Default::default() };
}
thread_local! { static SINGLE: std::cell::OnceCell<bool> = const { std::cell::OnceCell::new() }; }
/// A picture is there. With TINYDROID_JANK each that is late while `jank` measures is told by itself.
pub fn there(vm: &mut Vm, now: u64) {
    let every = vm.ext.fw.pulse.every();
    if !vm.ext.fw.game {
        let (p, mut l) = (vm.host.opened(), std::mem::take(&mut vm.ext.fw.held.late));
        // it draws in the turn that it has now
        if l.began != 0 { if let Some(Some(t)) = vm.threads.get(vm.main_tid as usize) { l.worked(vm, t, now, 0); } }
        let one = l.there(now, every, p, vm.ext.fw.pulse.cost.as_mut());
        vm.ext.fw.held.late = l;
        if let Some(o) = one { if SINGLE.with(|s| *s.get_or_init(|| std::env::var_os("TINYDROID_JANK").is_some())) { let s = o.tell(vm); vm.log(5, "one", &s); } }
    }
    let l = &mut vm.ext.fw.ledger;
    if l.there(now, every) && !vm.ext.fw.game { vm.ext.fw.ledger.until = now + SPELL; }
}
#[cfg(test)]
mod tests {
    use super::*;
    const MS: u64 = 1_000_000;
    #[test]
    fn pauses() {
        let every = 16_666_667;
        // a little work in each beat; a lot of it, and then nothing for a while
        assert!(idle(101 * MS, 116 * MS, every, MS) && idle(100 * MS, 900 * MS, every, 40 * MS));
        // it has missed a beat and waits for the next one; it has just gone on, or waits for another thread
        assert!(!idle(125 * MS, 133 * MS, every, 25 * MS) && !idle(100 * MS, 101 * MS, every, 10 * MS) && !idle(0, 900 * MS, every, MS));
    }
    /// Looks only when something moves for a while and is slow.
    #[test]
    fn slow_pictures() {
        let run = |gap: &dyn Fn(u64) -> u64| { let mut l = Ledger::default(); let mut t = 1000 * MS; (0..300).any(|i| { t += gap(i) * MS; l.there(t, 16_666_667) }) };
        assert!(!run(&|_| 16));
        assert!(!run(&|_| 500));
        assert!(run(&|_| 40));
        // one late picture among many that are not
        assert!(!run(&|i| if i % 10 == 9 { 33 } else { 16 }));
        // a cursor that blinks, and short movements
        assert!(!run(&|i| if i % 12 == 0 { 900 } else { 30 }));
    }
}
