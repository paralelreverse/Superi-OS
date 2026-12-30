//! Objects move together a few regions at a time, so that nobody has to wait until all of them have.
//!
//! It begins like every cycle in steps (steps.rs): all that lives is marked, also in what is packed, and what is dead becomes fillers, but no survivor gets a hole.
//! Then the regions with too much of that are chosen, and in steps (Phase::Find) the whole heap and all roots are asked who refers to something in there. What
//! is written meanwhile the next minor cycle tells: it looks at the cards, at classes and strings that changed, and at what survives. Right behind a minor cycle
//! (Phase::Move) nothing is young and nothing is written that was not looked at, so all references to a region are known: its objects go to
//! other places, these references are repaired, and the region is given back. One region takes a fraction of a millisecond, and between two everybody may go on, or it all may be
//! forgotten. Only the stacks and the few other roots that anybody may change without a word are looked at in each step.
//!
//! In the browser everything moves at once, as in `Vm::gc(true)`.
use crate::class::*;
use crate::heap::*;
use crate::steps::*;
use crate::vm::*;

/// A region that is to become empty, and who refers to something in there: places in objects, places of roots that stay where they are, groups of strings in a dex
/// file (they do move), and strings that are in the table
#[derive(Default)]
struct One { region: u32, slots: Vec<Ref>, roots: Vec<usize>, words: Vec<(u32, u32)>, texts: Vec<Ref> }
#[derive(Default)]
pub struct Moves {
    pub on: bool,
    /// For each region: which one of them it is, from one on
    which: Vec<u16>,
    them: Vec<One>,
    /// the next one to move
    next: usize,
    /// how many of the places that refer to it have been made ready
    ready: usize,
    /// where the looking goes on: the region, the element of a big array, the roots, the strings of a dex file, the table of strings
    region: u32, part: u32, roots: RootAt, dex: (u32, u32), pub texts: u32,
    /// Regions that are empty now. Nobody gets them before this round is over: somebody may still have a note about a place in there
    gone: Vec<u32>,
    /// How many there were in all rounds
    pub all: u32,
}
/// So much may be on its way in one round, or the notes would take too much memory. If there is more another round follows.
const ROUND: u32 = 8 << 20;
/// So many objects are visited before they are finalized; more would take too much memory.
const DYING: usize = 16384;
/// ns that it takes to give an empty region back to the system
const BACK: u64 = 60_000;
/// Elements of a big array between two looks at the clock
const PART: u32 = 8192;

impl Heap {
    /// Something refers to v: is that a place that has to be known?
    #[inline(always)]
    pub(crate) fn point(&mut self, slot: Ref, v: Ref) { let k = self.moves.which.get((v >> RSHIFT) as usize).copied().unwrap_or(0); if k != 0 { self.moves.them[k as usize - 1].slots.push(slot); } }
    fn target(&mut self, v: Ref) -> Option<&mut One> { if v < 2 { return None; } let k = *self.moves.which.get((v >> RSHIFT) as usize)?; if k == 0 { None } else { self.moves.them.get_mut(k as usize - 1) } }
    pub(crate) fn point_text(&mut self, s: Ref) { if let Some(o) = self.target(s) { o.texts.push(s); } }
    /// The places for references in an object
    #[inline]
    fn each_slot(&mut self, r: Ref, mut f: impl FnMut(&mut Heap, Ref)) {
        let l = self.layouts[self.class_of(r) as usize];
        match l.kind {
            K_PRIM | K_STR => {}
            K_ARR => for i in 0..self.len(r) { f(self, r + 8 + i * 4); },
            k => {
                for i in 0..l.nrefs as usize { f(self, r + unsafe { *l.refs.add(i) } as u32); }
                if k == K_REF { f(self, r + self.referent_off); }
            }
        }
    }
    /// All of it is swept: which regions are to become empty? The emptiest come first. False: it is not worth it.
    fn pick(&mut self) -> bool {
        let old = self.old_cur as usize;
        if old != 0 && self.regions[old].gone > self.regions[old].top / 4 { self.old_cur = 0; }
        let mut l: Vec<(u32, u32)> = self.regions.iter().enumerate().filter(|(i, r)| *i as u32 != self.old_cur && r.kind == R_OLD && !r.young && !r.pinned).map(|(i, r)| (r.top.saturating_sub(r.gone), i as u32)).filter(|x| x.0 < RSIZE / 4 * 3).collect();
        l.sort_unstable();
        let mut sum = 0;
        l.truncate(l.iter().take_while(|x| { sum += x.0; sum <= ROUND }).count().max(1).min(l.len()).min(u16::MAX as usize - 1));
        let sum: u32 = l.iter().map(|x| x.0).sum();
        // what it brings
        let less = l.len() - ((sum + RSIZE - 1) >> RSHIFT) as usize;
        if less == 0 || less * 128 < self.used_regions() { return false; }
        self.free_gone();
        self.moves = Moves { on: true, which: vec![0; self.regions.len()], region: 1, all: self.moves.all, ..Default::default() };
        for (k, x) in l.iter().enumerate() { self.moves.which[x.1 as usize] = k as u16 + 1; self.moves.them.push(One { region: x.1, ..Default::default() }); }
        true
    }
    /// What refers to them in the heap, until `until`. True: all of it has been looked at.
    fn find_some(&mut self, until: u64, now: impl Fn() -> u64) -> bool {
        while (self.moves.region as usize) < self.regions.len() {
            let i = self.moves.region;
            let g = self.regions[i as usize];
            // (what is young tells it when it becomes old)
            if g.young || !matches!(g.kind, R_OLD | R_LARGE) { self.moves.region += 1; continue; }
            let (mut o, end) = (i << RSHIFT, (i << RSHIFT) + g.top);
            if g.kind == R_LARGE && self.layouts[self.class_of(o) as usize].kind == K_ARR {
                let (from, n) = (self.moves.part, self.len(o));
                let to = (from + PART).min(n);
                for k in from..to { let s = o + 8 + k * 4; let v = self.r32(s, 0); self.point(s, v); }
                self.moves.part = if to < n { to } else { self.moves.region += 1; 0 };
            } else {
                while o < end { let n = self.full_size(o); self.each_slot(o, |h, s| { let v = h.r32(s, 0); h.point(s, v); }); if g.kind == R_LARGE { break; } o += n; }
                self.moves.region += 1;
            }
            if now() >= until { return false; }
        }
        true
    }
    /// Somebody will write to this place soon: if its page is packed it is opened now. True: it was.
    pub(crate) fn open_at(&mut self, s: Ref) -> bool {
        if !self.packed(s) { return false; }
        // (the same is written once more: who only reads gets the page for a moment)
        unsafe { let p = self.ptr(s) as *mut u32; p.write_volatile(p.read_volatile()); }
        true
    }
    /// What is to be finalized comes back to life at the end of marking with all that it leads to, and there everybody waits. So these objects are visited before, as they
    /// are now, and where one is packed its page is opened. Nothing is marked: somebody may still get hold of them. True: that is done.
    pub(crate) fn open_dying(&mut self, until: u64, now: impl Fn() -> u64) -> bool {
        let mut k = 0;
        while let Some(v) = self.steps.dying.pop() {
            if v == 0 || self.is_from(v) || self.lives(v) || self.steps.met.len() >= DYING || self.steps.met.insert(v, ()).is_some() { continue; }
            if self.open_at(v) { k += 3; }
            self.each_slot(v, |h, s| { let c = h.r32(s, 0); /* (what is new is somewhere else by the next step) */ if c != 0 && !h.is_from(c) { h.steps.dying.push(c); } });
            k += 1;
            if k >= 64 { k = 0; if now() >= until { return false; } }
        }
        true
    }
    /// The places that refer to the next region may lie in hundreds of packed pages: these are opened first, until `until`. False: there are more.
    fn open_places(&mut self, until: u64, now: impl Fn() -> u64) -> bool {
        let (k, mut last, mut n) = (self.moves.next, 0, 0u32);
        while let Some(&s) = self.moves.them[k].slots.get(self.moves.ready) {
            self.moves.ready += 1;
            if s >> crate::seeds::PSHIFT == last { continue; }
            last = s >> crate::seeds::PSHIFT;
            if self.regions[(s >> RSHIFT) as usize].kind == R_NONE || !self.open_at(s) { continue; }
            n += 1;
            if n & 15 == 0 && now() >= until { return false; }
        }
        self.moves.ready = 0;
        true
    }
    /// All objects of the region go to other places, and those who are known to refer to them hear of it.
    fn depart(&mut self, one: &One) {
        let i = one.region;
        self.moves.which[i as usize] = 0;
        self.regions[i as usize].evac = true;
        let (mut o, end) = (i << RSHIFT, (i << RSHIFT) + self.regions[i as usize].top);
        let mut new = Vec::with_capacity(1024);
        while o < end {
            let (h, sz) = (self.hdr(o), self.full_size(o));
            let c = h >> H_CLASS_SHIFT;
            if c != self.filler && c != self.filler4 { let to = self.to_space(sz + if h & (H_HASH | H_HASHED) == H_HASH { 4 } else { 0 }); self.carry(o, to, h, sz); new.push(to); }
            o += sz;
        }
        for &s in &one.slots {
            let g = &self.regions[(s >> RSHIFT) as usize];
            // whoever had this place has left it, and his copy has said the same
            if g.evac || g.kind == R_NONE { continue; }
            let v = self.r32(s, 0);
            if v >> RSHIFT == i { self.w32(s, 0, self.fwd(v)); }
        }
        for r in new { self.each_slot(r, |h, s| { let v = h.r32(s, 0); if v == 0 { return; } let n = h.fwd(v); if n != v { h.w32(s, 0, n); } else { h.point(s, v); } }); }
        for &p in &one.roots { let r = unsafe { &mut *(p as *mut Ref) }; if *r >> RSHIFT == i { *r = self.fwd(*r); } }
    }
    /// Nothing is in there any more.
    fn vacate(&mut self, i: u32) {
        self.free_region(i);
        self.no_seeds_in(i);
        self.give_back(i);
        self.regions[i as usize].kind = R_NONE;
        self.moves.gone.push(i);
        self.moves.all += 1;
    }
    fn free_gone(&mut self) { for i in std::mem::take(&mut self.moves.gone) { let r = &mut self.regions[i as usize]; (r.kind, r.clean) = (R_FREE, true); } }
    /// It is over, or something else is more urgent: nobody has any notes now, and what is empty is free.
    pub(crate) fn leave_moves(&mut self) {
        self.free_gone();
        self.moves = Moves::default();
        self.pack = 0;
        if matches!(self.steps.phase, Phase::Find | Phase::Move) { self.steps.phase = Phase::Idle; }
    }
}

impl Vm {
    /// What lives is to move together soon, in steps, while nobody needs the time. False: here that has to be done at once.
    pub fn gc_pack(&mut self) -> bool {
        // (such a small heap takes no longer than a step or two)
        if cfg!(target_arch = "wasm32") || self.heap.used_bytes() < 1 << 20 { return false; }
        if self.heap.pack == 0 { self.heap.pack = 1; }
        true
    }
    /// Everything is swept
    pub(crate) fn gc_pick(&mut self) {
        if self.heap.pick() { self.heap.steps.phase = Phase::Find; self.heap.moves.texts = self.strs.len() as u32; return; }
        let now = self.host.now();
        let h = &mut self.heap;
        let n = h.moves.all;
        h.leave_moves();
        h.live_after_full = h.used_regions() * RSIZE as usize;
        (h.row, h.whole, h.stuck, h.full_at) = (0, h.live_after_full, 0, now);
        h.trim(0);
        if self.trace & T_GC != 0 { let s = format!("moved #{}: {n} regions are empty now, {} KiB in use", self.heap.gcs, self.heap.live_after_full >> 10); self.log(4, "gc", &s); }
        if self.heap.steps.prove != 0 { self.gc_nobody(); }
        for t in self.threads.iter_mut().flatten() { if t.on == 0 { t.shrink(); } }
    }
    /// Ask who refers to the regions that are to become empty.
    pub(crate) fn gc_find(&mut self, until: u64) {
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        { let host = &self.host; if !h.find_some(until, || host.now()) { return; } }
        // classes and their statics
        while h.moves.roots.table < 2 {
            let mut at = h.moves.roots;
            self.some_roots(&mut at, &mut |r| unsafe { if let Some(o) = (*hp).target(*r) { o.roots.push(r as *mut Ref as usize); } });
            h.moves.roots = at;
            if self.host.now() >= until { return; }
        }
        while let Some(d) = self.dexes.get(h.moves.dex.0 as usize) {
            let (n, j) = h.moves.dex;
            let mut next = j;
            for _ in 0..64 { let k = next; next = d.r_strings.part(k, 1, &mut |r| if let Some(o) = unsafe { (*hp).target(*r) } { if o.words.last() != Some(&(n, k)) { o.words.push((n, k)); } }); if next == 0 { break; } }
            h.moves.dex = if next == 0 { (n + 1, 0) } else { (n, next) };
            if self.host.now() >= until { return; }
        }
        while h.moves.texts > 0 {
            let e = h.moves.texts.min(self.strs.len() as u32);
            h.moves.texts = e.saturating_sub(4096);
            for i in h.moves.texts..e { h.point_text(self.strs[i as usize]); }
            if self.host.now() >= until { return; }
        }
        // the pages that were lent for this come back first
        if self.ext.files.fs.back(until.saturating_sub(self.host.now())) { h.steps.phase = Phase::Move; }
    }
    /// A minor cycle is nearly over: what was written since the last one may refer to them, too.
    pub(crate) fn gc_wrote(&mut self) {
        let hp = &mut self.heap as *mut Heap;
        self.new_roots(&mut |r| unsafe { if let Some(o) = (*hp).target(*r) { o.roots.push(r as *mut Ref as usize); } });
        for &(d, i) in &self.new_strs { let l = &self.dexes[d as usize].r_strings; if let (Some(o), Some(k)) = (unsafe { (*hp).target(l.get(i)) }, l.place(i)) { o.words.push((d, k)); } }
    }
    /// Right behind a minor cycle: some regions become empty, or the next one gets nearer to that.
    pub(crate) fn gc_move(&mut self, until: u64) {
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        h.moving = true;
        let mut out = vec![];
        while h.moves.next < h.moves.them.len() {
            { let host = &self.host; if !h.open_places(until, || host.now()) { break; } }
            let one = std::mem::take(&mut h.moves.them[h.moves.next]);
            h.moves.next += 1;
            h.depart(&one);
            let mut fix = |r: &mut Ref| { let n = h.fwd(*r); if n != *r { *r = n; } };
            for &(d, k) in &one.words { self.dexes[d as usize].r_strings.part(k, 1, &mut fix); }
            // (its hash comes from what is in it)
            let m = self.strs.len() - 1;
            for &s in &one.texts {
                let n = h.fwd(s);
                let mut i = (self.str_hash(n).wrapping_mul(0x9e37_79b1) >> 7) as usize & m;
                while self.strs[i] != 0 { if self.strs[i] == s { self.strs[i] = n; break; } i = (i + 1) & m; }
            }
            out.push(one.region);
            // (giving it back takes time, too)
            if self.host.now() + out.len() as u64 * BACK >= until { break; }
        }
        h.tally.lap(5, self.host.now());
        if out.is_empty() { h.moving = false; return; }
        let mut at = RootAt { table: 3, ..Default::default() };
        while self.some_roots(&mut at, &mut |r| unsafe { let n = (*hp).fwd(*r); if n != *r { *r = n; } }) {}
        let moved: Vec<Ref> = self.monitors.keys().copied().filter(|&r| h.fwd(r) != r).collect();
        for r in moved { if let Some(m) = self.monitors.remove(&r) { self.monitors.insert(h.fwd(r), m); } }
        #[cfg(target_arch = "x86_64")]
        crate::dj::moved(self);
        h.tally.lap(6, self.host.now());
        for i in out { h.vacate(i); }
        h.moving = false;
        h.peak_regions = h.peak_regions.max(h.used_regions());
        if h.moves.next == h.moves.them.len() { self.gc_pick(); }
    }
    /// For tests: does anybody still refer to a region that is empty?
    fn gc_nobody(&mut self) {
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        let mut bad = 0;
        let mut look = |h: &Heap, from: Ref, v: Ref| if v > 1 && matches!(h.regions[(v >> RSHIFT) as usize].kind, R_NONE | R_FREE | R_LCONT) { bad += 1; if bad < 12 { eprintln!("moving in steps left {v:#x} behind, which {from:#x} has{}", if from == 0 { String::new() } else { format!(" (class {})", h.class_of(from)) }); } };
        for i in 1..h.regions.len() as u32 {
            let g = h.regions[i as usize];
            if g.young || !matches!(g.kind, R_OLD | R_LARGE) { continue; }
            let (mut o, end) = (i << RSHIFT, (i << RSHIFT) + g.top);
            while o < end { let n = h.full_size(o); h.each_slot(o, |h, s| look(h, o, h.r32(s, 0))); if g.kind == R_LARGE { break; } o += n; }
        }
        self.each_root(true, &mut |r| unsafe { look(&*hp, 0, *r) });
        for &s in &self.strs { look(h, 0, s); }
        for &s in self.monitors.keys() { look(h, 0, s); }
        assert!(bad == 0, "moving in steps left {bad} references behind, in cycle {}", h.gcs);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    const FROM: u32 = 40;
    const NEW: u32 = 41;
    /// A Reference that is new waits in a ring behind one that is old, and says so to the collector. Its place is somebody else's soon, who may have a number there
    /// that looks like the reference: that number stays what it is
    #[test]
    fn numbers_where_something_new_was() {
        let mut h = Heap::new();
        static OFF: [u16; 1] = [4];
        let l = |kind, nrefs, size| Layout { kind, shift: 2, nrefs, size, refs: OFF.as_ptr() };
        h.layouts = vec![l(K_PRIM, 0, 0), l(K_OBJ, 1, 8), l(K_PRIM, 0, 0)].into();
        (h.filler, h.filler4) = (u32::MAX, u32::MAX);
        while h.regions.len() <= NEW as usize { let r = h.regions[0]; h.regions.push(r); }
        let (old, new) = (FROM << RSHIFT, NEW << RSHIFT);
        for (i, kind) in [(FROM, R_OLD), (NEW, R_YOUNG)] { let r = &mut h.regions[i as usize]; (r.kind, r.top, r.young) = (kind, 8, kind == R_YOUNG); h.set_hdr(i << RSHIFT, 1 << H_CLASS_SHIFT); }
        h.moves = Moves { on: true, which: vec![0; h.regions.len()], ..Default::default() };
        h.moves.which[FROM as usize] = 1;
        h.moves.them.push(One { region: FROM, ..Default::default() });
        h.wlate(new, 4, old);
        // it survives somewhere else, and an array of numbers comes to where it was
        let g = &mut h.regions[NEW as usize];
        (g.kind, g.young) = (R_OLD, false);
        h.set_hdr(new, 2 << H_CLASS_SHIFT);
        let one = std::mem::take(&mut h.moves.them[0]);
        h.depart(&one);
        assert!(h.r32(new, 4) == old, "a number became {:#x}", h.r32(new, 4));
    }
    /// Something old that is to be finalized leads to something new. The new one moves or dies before it is visited, and what lies there then is no object
    #[test]
    fn nobody_visits_what_was_new() {
        let mut h = Heap::new();
        static OFF: [u16; 1] = [4];
        let l = |kind, nrefs, size| Layout { kind, shift: 2, nrefs, size, refs: OFF.as_ptr() };
        h.layouts = vec![l(K_PRIM, 0, 0), l(K_OBJ, 1, 8)].into();
        while h.regions.len() <= NEW as usize { let r = h.regions[0]; h.regions.push(r); }
        let (old, new) = (FROM << RSHIFT, NEW << RSHIFT);
        for (i, kind) in [(FROM, R_OLD), (NEW, R_YOUNG)] { let r = &mut h.regions[i as usize]; (r.kind, r.top, r.young) = (kind, 8, kind == R_YOUNG); h.set_hdr(i << RSHIFT, 1 << H_CLASS_SHIFT); }
        // the time is over when 64 have been visited: the last one of them leads to it
        for k in 0..64 { h.set_hdr(old + k * 8, 1 << H_CLASS_SHIFT); h.steps.dying.push(old + k * 8); }
        h.w32(old, 4, new);
        assert!(!h.open_dying(0, || 1));
        h.free_region(NEW);
        h.set_hdr(new, 0xdead_beef);
        assert!(h.open_dying(u64::MAX, || 0));
    }
}
