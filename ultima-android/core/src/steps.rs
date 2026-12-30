//! Old objects are marked in steps between pictures, so that nothing has to stop until all of them have been looked at. The same is true for all roots: an app
//! with hundreds of thousands of classes and strings waits for them as long as for its objects.
//!
//! A store of a reference marks the card of its object whatever the ages are, and every minor cycle looks at the cards. While marking goes on it
//! does its part of it there and then (heap.rs, BLACK and ON): of a written object that is marked already it marks what it refers to now, the
//! same for roots that may have changed, and what survives counts as marked. So the cards need not be kept, and once no marked object is left to
//! look at (`ready`) the end is one minor cycle, what that has found, and weak references. Nothing moves. What is dead then becomes free
//! region by region; until that is done for a region (`raw`), only its marks tell what lives there. Survivors go into the holes first: without that
//! memory would grow until the next cycle after which what lives moves together: that is for quiet moments (moves.rs, machine.rs), and all at once for when memory is short.
//!
//! In the browser the marks are in the headers, and all cycles are as they were.
use crate::heap::*;
use crate::vm::*;
use crate::class::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase { Idle, Mark, Sweep, /* moves.rs */ Find, Move }
pub struct Steps {
    pub phase: Phase,
    /// Marked, but not looked at
    pub stack: Vec<Ref>,
    /// An array that has been looked at up to there
    part: (Ref, u32),
    /// What waits in packed pages (visits.rs)
    pub visits: crate::visits::Visits,
    /// References whose referents had no mark when they were looked at, and how many of them have been asked again
    pub refs: Vec<Ref>,
    asked: usize,
    /// What is probably to be finalized, and what it leads to: still to be visited, and visited (`open_dying`)
    pub dying: Vec<Ref>,
    pub met: Map<Ref, ()>,
    /// the next region whose seeds are roots (seeds.rs), and the next ones of all other roots
    pub sown: u32,
    roots: RootAt,
    /// How many places of the table of strings have not been asked yet, and those whose string had no mark
    pub texts: u32,
    pub mute: Vec<(u32, Ref)>,
    /// somebody waits for what goes with this cycle
    hurry: bool,
    /// New ones come quicker than there is room for: the steps take most of the time until this cycle is over
    pub press: bool,
    /// the next region to sweep
    at: u32,
    /// ends that were put off because too much was found
    late: u32,
    /// the first hole of each region that has some; they lead to each other
    holes: Vec<Ref>,
    /// bytes in there, and in what is still raw
    room: usize,
    /// bytes between what lives that nobody can have: no hole, or too small a one
    lost: usize,
    /// the hole that is being filled, where survivors of this cycle begin in it, and those in the holes before it
    hole: Ref, end: Ref, from: Ref, next: Ref, full: Vec<(Ref, Ref)>,
    /// the page of the last hole that was asked about, how many this cycle had to unpack for them, and whether it gets no more
    page: u32, dear: u32, shut: bool,
    /// when the last step was over and how long it took
    last: (u64, u64),
    /// what the steps of this cycle have taken so far
    pub sum: u64,
    /// how much may be in use before it all has to be done at once, and how much of that was left at the beginning
    most: usize, wide: usize,
    /// For tests: always at work, so long at a time (ns), and at each end everything is marked once more
    pub prove: u64,
}
impl Default for Steps {
    fn default() -> Steps { Steps { phase: Phase::Idle, stack: vec![], part: (0, 0), visits: Default::default(), refs: vec![], asked: 0, dying: vec![], met: Default::default(), sown: 0, roots: RootAt::END, texts: 0, mute: vec![], hurry: false, press: false, at: 0, late: 0, holes: vec![], room: 0, lost: 0, hole: 0, end: 0, from: 0, next: 0, full: vec![], page: 0, dear: 0, shut: false, last: (0, 0), sum: 0, most: 0, wide: 0, prove: 0 } }
}
const HERE: bool = cfg!(not(target_arch = "wasm32"));
/// Bigger survivors do not look for a hole.
pub const SMALL: u32 = 96;
/// A smaller hole is not worth it.
const HOLE: u32 = 16;
/// Packed pages that a small cycle opens for the holes in them. A new page takes no more memory than one that is unpacked, and no time; the other holes wait for the next cycle.
const DEAR: u32 = 24;
/// Entries of an array between two looks at the clock
const PART: u32 = 2048;
const MS: u64 = 1_000_000;

impl Heap {
    #[inline(always)]
    pub fn grey(&mut self, r: Ref) { if cfg!(feature = "trace") && self.steps.prove != 0 { assert!(!self.odd(r), "marking comes to {r:#x}, where no object is ({})", self.place(r, r)); } self.set_mark(r); self.steps.stack.push(r); }
    /// Is every marked object looked at?
    fn ready(&self) -> bool { let s = &self.steps; s.phase == Phase::Mark && s.stack.is_empty() && s.visits.left == 0 && s.part.0 == 0 && s.sown as usize >= self.regions.len() && s.roots == RootAt::END && s.asked == s.refs.len() && s.dying.is_empty() && s.texts == 0 }
    /// Go on until `until`, or until nothing is left. Young objects are not looked at: they get their mark when they become old.
    pub(crate) fn mark_some(&mut self, until: u64, now: impl Fn() -> u64) -> bool {
        let (mut ahead, mut i, mut n, mut k) = ([0; AHEAD], 0, 0, 0u32);
        loop {
            let (a, from) = self.steps.part;
            if a != 0 {
                let to = (from + PART).min(self.len(a));
                self.scan_part::<OLDER>(a, from, to);
                self.steps.part = if to < self.len(a) { (a, to) } else { (0, 0) };
                k |= 63;
            } else {
                let mut next = self.steps.stack.pop().unwrap_or(0);
                while self.masks && next != 0 && self.warm(next) { self.steps.visits.push(next); next = self.steps.stack.pop().unwrap_or(0); }
                if next != 0 { fetch(self.ptr(next)); n += 1; } else if n == 0 {
                    let i = self.steps.sown;
                    if i as usize >= self.regions.len() { return true; }
                    self.steps.sown += 1;
                    self.sow(i);
                    if now() >= until { return false; }
                    continue;
                }
                let r = std::mem::replace(&mut ahead[i], next);
                i = (i + 1) % AHEAD;
                if r == 0 { continue; }
                n -= 1;
                let Some(&l) = self.layouts.get(self.class_of(r) as usize) else { self.broken(r) };
                // thousands of elements, some of them in packed pages: page by page
                if l.kind == K_ARR && self.special(r) && self.len(r) > PART { self.steps.visits.push(r); k += 1; continue; }
                let sz = self.full_size(r);
                self.regions[(r >> RSHIFT) as usize].live += sz;
                if l.kind == K_ARR && self.len(r) > PART { self.steps.part = (r, 0); } else if self.special(r) { let n = if l.kind == K_ARR { self.len(r) } else { 0 }; self.scan_pages::<OLDER>(r, l, 0, n); } else { self.scan::<OLDER>(r, l); }
            }
            k += 1;
            if k & 63 == 0 && now() >= until { self.steps.stack.extend(ahead.iter().filter(|&&r| r != 0)); return false; }
        }
    }
    /// Somebody has a reference to a place where no object is: what lies there, and who that is
    #[cold]
    pub(crate) fn broken(&self, r: Ref) -> ! {
        let g = |r: Ref| { let g = &self.regions[(r >> RSHIFT) as usize]; format!("kind {} young {} raw {} pinned {} live {} top {:#x}", g.kind, g.young, g.raw, g.pinned, g.live, g.top) };
        let words = |a: Ref, n: u32| (0..n).map(|k| format!("{:08x}", self.r32(a, k * 4))).collect::<Vec<_>>().join(" ");
        eprintln!("the heap is broken at {r:#x} ({}): {} | {}", g(r), words(r.saturating_sub(64).max(RSIZE), 16), words(r, 32));
        for i in 0..self.regions.len() as u32 {
            let q = self.regions[i as usize];
            if !matches!(q.kind, R_OLD | R_LARGE | R_YOUNG) { continue; }
            let (mut o, end) = (i << RSHIFT, (i << RSHIFT) + q.top.min(RSIZE));
            while o < end {
                o = self.next_live(o, end);
                if o >= end { break; }
                if let Some(l) = self.layouts.get(self.class_of(o) as usize) {
                    let has: Vec<u32> = match l.kind { K_PRIM | K_STR => vec![], K_ARR => (0..self.len(o)).filter(|&i| self.aget(o, i) == r).map(|i| 8 + i * 4).collect(), _ => (0..l.nrefs as usize).map(|i| unsafe { *l.refs.add(i) } as u32).filter(|&f| self.r32(o, f) == r).collect() };
                    if !has.is_empty() { eprintln!("  an object of class {} at {o:#x} ({}) has it at {has:?}: {}", self.class_of(o), g(o), words(o, 16)); }
                }
                o += 4;
            }
        }
        panic!("the heap is broken");
    }
    /// Nothing of what the steps did is needed any more: a cycle that moves everything begins.
    pub fn leave_steps(&mut self) {
        if self.steps.phase != Phase::Idle { self.no_marks(); }
        for r in self.regions.iter_mut() { r.raw = false; }
        self.no_masks();
        self.leave_moves();
        #[cfg(not(target_arch = "wasm32"))]
        self.no_looks();
        self.steps = Steps { prove: self.steps.prove, ..Default::default() };
    }
    fn no_marks(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.drop_marks();
    }

    // ---- what is dead becomes free ----
    /// All that lives is marked and nothing is young. Regions without life go now, the others one after the other.
    fn settle(&mut self) {
        let mut live = 0;
        let mut i = 0;
        while i < self.regions.len() {
            let r = self.regions[i];
            let n = if r.kind == R_LARGE { ((r.top + RSIZE - 1) >> RSHIFT) as usize } else { 1 };
            for r in &mut self.regions[i..i + n] { r.young = false; }
            if matches!(r.kind, R_OLD | R_LARGE) {
                if r.live == 0 || r.kind == R_LARGE { self.weed(i as u32); }
                if r.live == 0 { for k in i..i + n { self.free_region(k as u32); } if self.old_cur == i as u32 { self.old_cur = 0; } }
                else if r.kind == R_OLD { self.regions[i].raw = true; live += r.live.min(RSIZE) as usize; }
                else { live += n * RSIZE as usize; for k in i..i + n { self.noted(k as u32); } }
            }
            i += n;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.no_looks();
        self.steps = Steps { phase: Phase::Sweep, prove: self.steps.prove, last: self.steps.last, most: usize::MAX / 8, wide: 1, ..Default::default() };
        self.steps.room = (self.used_regions() * RSIZE as usize).saturating_sub(live);
        self.live_after_full = live;
        // new objects may be put behind what is there: for these the marks say nothing
        for i in [self.old_cur, self.pin_cur] { if i != 0 && self.regions[i as usize].raw { self.sweep(i, false); } }
    }
    /// Go on with it until `until`, or until nothing is left. `swept` has to follow.
    fn sweep_some(&mut self, until: u64, now: impl Fn() -> u64) -> bool {
        while (self.steps.at as usize) < self.regions.len() {
            let i = self.steps.at;
            self.steps.at += 1;
            if self.regions[i as usize].raw { self.sweep(i, true); if now() >= until { return false; } }
        }
        true
    }
    fn swept(&mut self) {
        self.no_marks();
        self.no_masks();
        self.steps.phase = Phase::Idle;
        self.steps.press = false;
        // (not what is in use now: what came since then is mostly garbage again, and with it the limit would rise from cycle to cycle)
        self.stuck = self.live_after_full + self.steps.lost;
    }
    /// A marking has come to its end. When does all of it have to be looked at again, even if hardly anything new is made until then? An app that takes an answer of its
    /// server apart may have a hundred megabytes of it for some seconds. Whoever marks at that moment finds them alive, soon they are packed, and what is packed is left alone
    /// until the heap has grown a lot. So it is soon after it has grown, and less and less often as long as nothing is found.
    pub(crate) fn looked(&mut self, now: u64, took: u64) {
        let (l, was, all) = (self.live_after_full, self.whole, self.row == 0);
        let more = l > was + was / 4 + (4 << 20);
        if all { (self.whole, self.whole_at, self.whole_ns) = (l, now, took); } else if !more { return; }
        self.rare = if more { 16 } else if l + l / 8 < was { 50 } else { (self.rare * 2).clamp(50, 1600) };
        let at = now + (self.whole_ns.max(took) * self.rare as u64).max(4_000 * MS);
        self.again = if all { at } else { self.again.min(at) };
    }
    /// Dead objects of a region become fillers. `lend`: if there is much of that, survivors may have it.
    fn sweep(&mut self, i: u32, lend: bool) {
        self.weed(i);
        self.sweep_(i, lend);
        self.regions[i as usize].raw = false;
        self.noted(i);
    }
    fn sweep_(&mut self, i: u32, lend: bool) {
        let whole = self.regions[i as usize].cold == 0;
        // where nothing died nobody goes, as if it was left alone
        let still = if self.masks { self.still(i) } else { 0 };
        let r = &mut self.regions[i as usize];
        // (when all are to move together nobody goes into the holes)
        let (lend, start) = (lend && self.pack != 2 && !r.pinned && r.live < RSIZE / 4 * 3, i << RSHIFT);
        let (mut o, end, dead) = (start, start + r.top, RSIZE.saturating_sub(r.live) as usize);
        if r.cold | still != 0 {
            r.cold |= still;
            let gone = r.top - r.live.min(r.top);
            let (first, last, sum) = self.sweep_between(i, lend);
            if whole { self.regions[i as usize].gone = gone; }
            return self.lend(first, last, sum, dead);
        }
        // as many fillers as before and all else lives: it need not be looked at
        let same = r.live + r.gone == r.top;
        r.gone = r.top - r.live;
        if same && !lend {
            self.steps.room = self.steps.room.saturating_sub(dead);
            self.steps.lost += dead;
            if self.steps.prove != 0 { while o < end { let c = self.class_of(o); assert!(self.full_size(o) != 0, "nothing at {o:#x} ({}), {:?}", self.place(o, o), self.regions[i as usize]); assert!(self.marked(o) || c == self.filler || c == self.filler4, "something died in a region that is not swept"); o += self.full_size(o); } }
            return;
        }
        let (mut first, mut last, mut sum) = (0, 0, 0);
        self.unnote(i);
        while o < end {
            self.note(o);
            let live = self.next_live(o, end);
            if live == o { let e = o + self.full_size(o); if cfg!(feature = "trace") && self.steps.prove != 0 { assert!(e > o && !self.odd(o), "sweeping comes to {o:#x} ({})", self.place(o, o)); } self.tails(o, e); o = e; continue; }
            let n = live - o;
            self.wipe(o, n, end);
            self.tails(o, live);
            if lend && n >= HOLE {
                if last == 0 { first = o; } else if self.r32(last, 8) != o { self.w32(last, 8, o); }
                last = o;
                sum += n as usize;
            }
            o = live;
        }
        self.lend(first, last, sum, dead);
    }
    /// The holes from `first` to `last`, `sum` bytes, are there for survivors now.
    fn lend(&mut self, first: Ref, last: Ref, sum: usize, dead: usize) {
        if last != 0 { if self.r32(last, 8) != 0 { self.w32(last, 8, 0); } self.steps.holes.push(first); }
        self.steps.room = (self.steps.room + sum).saturating_sub(dead);
        self.steps.lost += dead.saturating_sub(sum);
    }

    // ---- survivors in the holes ----
    /// Room for a small survivor, 0 if there is none
    #[inline]
    pub fn in_hole(&mut self, size: u32) -> Ref {
        if self.steps.shut { return 0; }
        while self.steps.hole + size > self.steps.end { if !self.next_hole() { return 0; } }
        let a = self.steps.hole;
        self.steps.hole += size;
        self.note_low(a);
        a
    }
    fn next_hole(&mut self) -> bool {
        self.end_hole();
        let mut o = self.steps.next;
        if o == 0 { match self.steps.holes.pop() { Some(h) => o = h, None => { self.steps.hole = 0; self.steps.end = 0; return false; } } }
        if o >> crate::seeds::PSHIFT != self.steps.page {
            if self.packed(o) {
                if self.steps.dear == DEAR { let s = &mut self.steps; (s.hole, s.end, s.from, s.next, s.shut) = (0, 0, 0, o, true); return false; }
                self.steps.dear += 1;
            }
            self.steps.page = o >> crate::seeds::PSHIFT;
        }
        let n = 8 + self.len(o);
        let s = &mut self.steps;
        s.room = s.room.saturating_sub(n as usize);
        (s.hole, s.from, s.end) = (o, o, o + n);
        self.steps.next = self.r32(o, 8);
        fetch(self.ptr(self.steps.next));
        true
    }
    /// What is left of the hole becomes a filler again, and what came into it is remembered.
    fn end_hole(&mut self) {
        let (h, e, f) = (self.steps.hole, self.steps.end, self.steps.from);
        if h > f { self.steps.full.push((f, h)); self.regions[(f >> RSHIFT) as usize].gone -= h - f; self.steps.from = h; if e > h { self.fill(h, e - h); self.note_low(h); } }
    }
    /// All survivors have a place: those in holes are in these ranges.
    pub fn end_holes(&mut self, to: &mut Vec<(Ref, Ref)>) { self.end_hole(); to.append(&mut self.steps.full); (self.steps.page, self.steps.dear, self.steps.shut) = (0, 0, false); }
    /// Somebody waits for this cycle
    pub fn hurries(&self) -> bool { self.steps.hurry }
    /// Bytes that are in use, as far as somebody could have them
    pub fn held(&self) -> usize { (self.used_regions() * RSIZE as usize).saturating_sub(self.steps.room) }
}

impl Vm {
    /// Behind a minor cycle, or instead of one that would move everything: `held` is what is in use, `most` what may be, `least` what it would be without
    /// any garbage. `far`: it is so much that the rest has to be done at once. True: a whole cycle was done.
    pub fn gc_steps(&mut self, held: usize, most: usize, least: usize, far: bool) -> bool {
        if !HERE { return false; }
        let want = self.heap.want;
        self.heap.steps.most = most;
        // while an app grows this comes at most once in sixteen times as long as everybody waited at the end of the last time, unless there is no room at all. (With all its
        // steps it takes far longer than that end: in a big app a hundred milliseconds and more instead of two)
        let soon = held > most || held > most.saturating_sub(most.saturating_sub(least) * 3 / 8) && self.host.now() > self.heap.full_at + self.heap.full_ns * 16
            // in a big heap that would be tens of megabytes. Most cycles leave out what is packed there (seeds.rs), so they come sooner, a hundred times as long after the last one
            || !self.ext.fw.game && held > least + self.heap.live_after_full / 16 + (4 << 20) && self.host.now() > self.heap.full_at + self.heap.full_ns * 100 && !self.heap.is_small();
        let due = self.tight && self.host.now() > self.heap.again && !self.heap.is_small();
        match self.heap.steps.phase {
            Phase::Idle => if self.heap.steps.prove != 0 || want != 0 || soon || due || self.heap.pack == 1 {
                if self.heap.pack == 1 || self.heap.steps.prove != 0 && self.heap.gcs & 3 == 0 { self.heap.pack = 2; }
                // (photos go with their objects: every other time)
                self.gc_begin(want > 1 || want == 1 && self.heap.row != 0 || self.heap.pack == 2 || self.heap.scarce(0) || due || self.heap.thorough(self.host.now()));
                self.heap.steps.wide = most.saturating_sub(held);
                self.heap.steps.hurry = want > 1;
                self.heap.tally.lap(8, self.host.now());
                return far && self.gc_end(true);
            },
            Phase::Mark => self.heap.steps.hurry |= want > 1,
            // somebody wants to know what is dead, or there is no time for that now: what has moved is fine where it is
            Phase::Find | Phase::Move => if held > most || want != 0 || far { self.heap.leave_moves(); return self.gc_steps(held, most, least, far); },
            Phase::Sweep => { self.heap.steps.hurry |= want > 1; if far { self.gc_sweep(u64::MAX); self.heap.tally.lap(7, self.host.now()); } }
        }
        false
    }
    /// Old objects are looked at from now on. `all`: also those in what is packed.
    fn gc_begin(&mut self, all: bool) {
        self.heap.want = 0;
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        for r in h.regions.iter_mut() { if !r.young { r.live = 0; } }
        if h.steps.prove != 0 { h.prove_notes(); }
        h.choose(all);
        h.row = if all { 0 } else { h.row + 1 };
        if self.trace & T_GC != 0 {
            let n = h.regions.iter().fold((0, 0), |n, r| (n.0 + r.cold.count_ones(), n.1 + r.warm.count_ones()));
            self.log(4, "gc", &format!("marking {}: {} packed pages are left alone, {} are not", if all { "all" } else { "begins" }, n.0, n.1));
        }
        (h.steps.phase, h.steps.roots, h.steps.texts) = (Phase::Mark, RootAt::default(), self.strs.len() as u32);
    }
    fn gc_sweep(&mut self, until: u64) {
        let (h, host) = (unsafe { &mut *(&mut self.heap as *mut Heap) }, &self.host);
        // (when it all has to be done at once nobody waits for the pages, too: the hands take them back)
        if h.sweep_some(until, || host.now()) && (until == u64::MAX || self.ext.files.fs.back(until.saturating_sub(host.now()))) { h.swept(); if h.pack == 2 { self.gc_pick(); } }
    }
    fn gc_mark(&mut self, until: u64) -> bool {
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        loop {
            { let host = &self.host; if !h.mark_some(until, || host.now()) { return false; } }
            // Every root is looked at once, some whenever there is nothing else to look at. (There are hundreds of thousands: classes, strings, the frames of all
            // threads.) What changes in those that had their turn the minor cycles see, and those that did not change lead to old objects, which do not move
            if h.steps.roots != RootAt::END {
                h.tally.lap(1, self.host.now());
                let mut at = h.steps.roots;
                self.some_roots(&mut at, &mut |r| unsafe { let h = &mut *hp; if *r != 0 && !h.is_from(*r) && !h.lives(*r) { h.grey(*r); } });
                h.steps.roots = at;
                let now = self.host.now();
                h.tally.lap(8, now);
                if now >= until { return false; }
                continue;
            }
            // what waits in packed pages. (Then there may be something in others to look at again, which leads to more pages)
            let mut more = false;
            while h.steps.visits.left > 0 && !more { h.visit(); more = !h.steps.stack.is_empty(); if self.host.now() >= until { return false; } }
            if more { continue; }
            // what only soft references lead to stays, unless memory is short; the others are asked again at the end, if there is no mark by now
            let ro = h.referent_off;
            let mut k = 0;
            while h.steps.asked < h.steps.refs.len() {
                let r = h.steps.refs[h.steps.asked];
                let v = h.r32(r, ro);
                if v != 0 && !h.is_from(v) && !h.lives(v) && (self.soft_clear || self.cls(h.class_of(r)).flags & CF_SOFT == 0) {
                    h.steps.asked += 1;
                    // it will be cleared at the end, where everybody waits, and there can be hundreds in packed pages
                    if h.open_at(r) { k += 3; }
                    if self.cls(h.class_of(r)).flags & CF_FINREF != 0 { h.steps.dying.push(v); }
                } else {
                    if v != 0 && !h.is_from(v) && !h.lives(v) { h.grey(v); }
                    h.steps.refs.swap_remove(h.steps.asked);
                }
                k += 1;
                if k >= 64 { k = 0; if self.host.now() >= until { return false; } }
            }
            { let host = &self.host; if !h.open_dying(until, || host.now()) { return false; } }
            // That a string is in the table keeps nobody alive. Hardly any is without a mark by now, and only these are asked again at the end
            while h.steps.texts > 0 {
                let e = h.steps.texts;
                h.steps.texts = e.saturating_sub(1024);
                for i in h.steps.texts..e { let s = self.strs[i as usize]; if s > 1 && !h.is_from(s) && !h.lives(s) { h.steps.mute.push((i, s)); } }
                if self.host.now() >= until { return false; }
            }
            if h.ready() { return true; }
        }
    }
    /// Right behind a minor cycle: nothing is young, and it has marked what changed. If that leads to too much, there is another try after the next one.
    /// False: that is so.
    pub fn gc_end(&mut self, now: bool) -> bool {
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        h.tally.begin(LAST, self.host.now());
        let t0 = self.host.now();
        let until = if now || h.steps.late >= 8 { u64::MAX } else { t0 + (MS << h.steps.late / 2) };
        if !self.gc_mark(until) { h.steps.late += 1; return false; }
        if self.trace & T_GC != 0 && h.steps.visits.done != 0 { let n = h.steps.visits.done; self.log(4, "gc", &format!("marking looked into {n} packed pages, one after the other")); }
        // from here on it is as in a full cycle that finds all marks there
        for r in h.regions.iter_mut() { if matches!(r.kind, R_OLD | R_LARGE | R_LCONT) { r.young = true; } }
        h.ending = true;
        h.found_refs.clear();
        h.found_refs.append(&mut h.steps.refs);
        h.tally.lap(1, self.host.now());
        self.process_refs();
        h.tally.lap(2, self.host.now());
        for (i, s) in std::mem::take(&mut h.steps.mute) { let t = &mut self.strs[i as usize]; if *t == s && !h.is_live(s) { *t = 1; } }
        h.tally.lap(3, self.host.now());
        self.monitors.retain(|&r, _| h.is_live(r));
        h.tally.lap(4, self.host.now());
        if h.steps.prove != 0 { self.gc_prove(); }
        h.ending = false;
        let steps = h.steps.sum;
        h.settle();
        h.tally.lap(7, self.host.now());
        (h.mark_stack, h.found_refs) = Default::default();
        h.full_at = self.host.now();
        h.full_ns = h.full_at - t0;
        let took = steps + h.full_ns;
        h.looked(h.full_at, took);
        if self.trace & T_GC != 0 { let s = format!("marking took {:.1} ms with all its steps: {} KiB live in {} KiB", took as f64 / 1e6, h.live_after_full >> 10, h.used_regions() * 64); self.log(4, "gc", &s); }
        true
    }
    /// Does the end come with this minor cycle? `far`: it has to
    pub fn gc_last(&self, far: bool) -> bool { HERE && self.heap.steps.phase == Phase::Mark && (far || self.heap.ready()) }
    /// Do a part of the work on old objects: a millisecond, or until `until` if that is sooner (and the end with its minor cycle if that is some time away). True: there is more to do.
    pub fn gc_step(&mut self, until: u64) -> bool {
        if !HERE || self.heap.steps.phase == Phase::Idle && self.heap.pack != 1 { return false; }
        let t0 = self.host.now();
        // these begin with a minor cycle
        let (begin, go) = (self.heap.steps.phase == Phase::Idle, self.heap.steps.phase == Phase::Move);
        if begin || go {
            if until < t0 + 3 * MS && self.heap.steps.prove == 0 { return false; }
            self.gc(false);
            if begin || self.heap.steps.phase != Phase::Move { return self.heap.steps.phase != Phase::Idle; }
        }
        if self.heap.ready() { if until < t0 + 3 * MS { return false; } self.gc(false); return self.heap.steps.phase != Phase::Idle; }
        let until = until.min(self.host.now().max(t0) + if self.heap.steps.press { 2 * MS } else { MS });
        self.ext.files.fs.look(true);
        let t1 = self.host.now();
        self.heap.tally.begin(STEP, t1);
        let part = match self.heap.steps.phase { Phase::Mark => { self.gc_mark(until); 1 } Phase::Find => { self.gc_find(until); 8 } Phase::Move => { self.gc_move(until); 7 } _ => { self.gc_sweep(until); 7 } };
        self.heap.tally.lap(part, self.host.now());
        self.ext.files.fs.look(false);
        let now = self.host.now();
        self.heap.steps.last = (now, now - t0);
        self.heap.steps.sum += now - t0;
        self.gc_took(STEP, now - t1);
        if cfg!(feature = "trace") && self.heap.check && go { self.verify(); }
        self.heap.steps.phase != Phase::Idle
    }
    /// Between two slices, while others wait: a step now and then, so that the work is done when memory gets short.
    #[inline]
    pub fn gc_between(&mut self) {
        // for tests: what is not used is packed almost at once, also beside several hands, unless the kernel is using memory for one of them
        if HERE && self.heap.steps.prove != 0 && crate::hands::near() {
            let now = self.host.now();
            if now > self.heap.chill + 4 * MS { self.heap.chill = now; self.cool(now, 40 * MS, true, u64::MAX); }
        }
        if !HERE || self.heap.steps.phase == Phase::Idle { return; }
        let now = self.host.now();
        let (last, took) = self.heap.steps.last;
        if self.heap.steps.prove != 0 { self.gc_step(now + self.heap.steps.prove); return; }
        // that has time until nobody needs any, but it does not wait for ever
        if matches!(self.heap.steps.phase, Phase::Find | Phase::Move) { if now >= last + took * 12 && !self.ext.fw.pulse.at_work() { self.gc_step(now + 4 * MS); } return; }
        // (turns of the main thread are eight times as long as those of the others: it hardly notices)
        // (When all is marked the end takes longer than a step may, but it must not wait for a pause: an app that makes one big array after the other has none, and the
        // small cycle that the next array brings cannot be the end, because its regions are new. So nothing of it all would become free.)
        if self.heap.steps.press { if now >= last + took / 4 { self.gc_step(now + if self.heap.ready() { 4 } else { 2 } * MS); } return; }
        // the less room is left, the more of the time it gets, up to half of it
        let work = self.ext.fw.pulse.at_work();
        let rest = if self.heap.steps.hurry { 1 + work as usize } else { 4 * self.heap.steps.most.saturating_sub(self.heap.held()) / self.heap.steps.wide.max(1) };
        // not in the middle of a picture as long as there is room enough
        if rest > 2 && work { return; }
        if now >= last + took * rest.clamp(1, 3) as u64 { self.gc_step(now + MS); }
    }

    /// For tests: mark everything that can be reached once more, elsewhere. All of it must have its mark.
    fn gc_prove(&mut self) {
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        let mut seen = vec![0u32; h.regions.len() << (RSHIFT - 7)];
        let mut todo: Vec<Ref> = vec![];
        let mut bad = vec![];
        let mut k = 0;
        let mut look = |h: &Heap, v: Ref, from: Ref, at: u32, todo: &mut Vec<Ref>| {
            if v == 0 || seen[v as usize >> 7] >> (v >> 2 & 31) & 1 != 0 { return; }
            seen[v as usize >> 7] |= 1 << (v >> 2 & 31);
            if !h.lives(v) { bad.push((v, from, at)); }
            todo.push(v);
        };
        self.each_root(true, &mut |r| unsafe { look(&*hp, *r, 0, k, &mut todo); k += 1; });
        while let Some(r) = todo.pop() {
            let l = h.layouts[h.class_of(r) as usize];
            match l.kind {
                K_PRIM | K_STR => {}
                K_ARR => for i in 0..h.len(r) { look(h, h.aget(r, i), r, 8 + i * 4, &mut todo); },
                _ => for i in 0..l.nrefs as usize { let off = unsafe { *l.refs.add(i) } as u32; look(h, h.r32(r, off), r, off, &mut todo); }
            }
        }
        assert!(self.strs.iter().all(|&s| s < 2 || h.lives(s)), "a string that is not there any more is still in the table, in cycle {}", h.gcs);
        if bad.is_empty() { return; }
        for (v, from, at) in bad.iter().take(12) {
            let n = |r: Ref| if r == 0 { "a root".to_string() } else { self.cls(h.class_of(r)).name().to_string() };
            eprintln!("marking in steps missed {} {v:#x}, which {} {from:#x} has at {at}", n(*v), n(*from));
        }
        panic!("marking in steps missed {} objects in cycle {}", bad.len(), h.gcs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// How many ms later the heap is looked at as a whole again, after a marking that found `live` MB and took `took` ms (row 0: it was a whole one)
    fn look(h: &mut Heap, live: usize, row: u32, now: u64, took: u64) -> u64 {
        (h.live_after_full, h.row) = (live << 20, row);
        h.looked(now * MS, took * MS);
        (h.again / MS).saturating_sub(now)
    }
    #[test]
    fn looked_at_again() {
        let mut h = Heap::new();
        // it grows; what is quick has at least four seconds
        assert_eq!(look(&mut h, 20, 0, 0, 100), 4_000);
        assert_eq!(look(&mut h, 60, 0, 1_000, 300), 4_800);
        // the usual: less and less often while nothing is found
        assert_eq!([0, 0, 0, 0, 0, 0, 0].map(|r| look(&mut h, 60, r, 10_000, 200)), [10_000, 20_000, 40_000, 80_000, 160_000, 320_000, 320_000]);
        // one that has left out what is packed changes nothing about that, unless much is new. Then it is as soon as after one that has seen everything
        assert_eq!(look(&mut h, 70, 1, 20_000, 20), 310_000);
        assert_eq!(look(&mut h, 90, 2, 30_000, 20), 4_000);
        // and if a lot of that was garbage it is soon again
        assert_eq!(look(&mut h, 139, 0, 40_000, 450), 7_200);
        assert_eq!(look(&mut h, 56, 0, 50_000, 200), 10_000);
        assert_eq!(look(&mut h, 57, 0, 60_000, 200), 20_000);
    }
}
