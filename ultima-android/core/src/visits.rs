//! Marking inside of packed pages, one page after the other.
//!
//! Marking goes from one object to the next, all over the heap. A packed page that it comes to would have to be opened, for one object, and
//! again some moments later for another one: a fault, the kernel and a page that has to be given back each time. So what is marked in there waits until nothing
//! else is left to do. Then the pages come one after the other, from the lowest to the highest and round again: each is unpacked into a buffer, all that waits in it is looked at,
//! and what that leads to in the same page, too. References mostly lead to neighbours, and
//! the last few pages stay in their buffers: these go first, so hardly any page is unpacked twice.
//! The page itself stays as it is: packed. Nobody notices, and no memory is needed but for these buffers and the list of what waits.
//!
//! For everybody else an object that waits here is like one on the stack of steps.rs: it has its mark, and if somebody writes to it the next minor cycle looks at it as well.
//! What sweeping does without opening pages is in `Heap::still` (seeds.rs).
use crate::heap::Ref;
use crate::seeds::*;
use crate::vm::Map;
#[cfg(not(target_arch = "wasm32"))]
use crate::heap::*;

/// In the list of a page: only the rest of an object from the page before waits there
const REST: u32 = u32::MAX;
/// Neighbours refer to each other: so many unpacked pages are kept while marking goes on. Without them each page is unpacked 2.6 times (tests/umpan.sh barn), with 16 once; 512 are no better
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const KEPT: usize = 32;
#[derive(Default)]
pub struct Visits {
    /// For each page the first one that waits: its place in `pool` and one, 0 if there is none; there each of them has the next one
    head: Vec<u32>,
    pool: Vec<(Ref, u32)>,
    /// Places in there that nobody needs any more
    free: u32,
    /// Objects from the pages before that go on in this one
    rest: Map<u32, Tail>,
    /// So many pages have something that waits
    pub left: usize,
    /// The next page to look at
    at: usize,
    now: Vec<Ref>,
    /// The pages that were unpacked last (KEPT of them, in `Heap::looks`): which one is in which place, the place of each page and one, and the place that is next to be used again
    who: Vec<u32>,
    place: Vec<u16>,
    turn: usize,
    /// Those of them that something has come to since: they cost nothing, so they come first
    soon: Vec<u32>,
    /// How many there were, for the log
    pub done: u32,
}
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl Visits {
    #[inline]
    fn page(&mut self, p: u32) -> &mut u32 { if p as usize >= self.head.len() { self.head.resize(p as usize + 1, 0); } let h = &mut self.head[p as usize]; if *h == 0 { self.left += 1; if self.place.get(p as usize).is_some_and(|k| *k != 0) { self.soon.push(p); } } h }
    /// This object has been marked and waits.
    #[inline]
    pub(crate) fn push(&mut self, r: Ref) {
        let h = self.page(r >> PSHIFT);
        let next = *h;
        let k = if self.free != 0 { let k = self.free; self.free = self.pool[k as usize - 1].1; self.pool[k as usize - 1] = (r, next); k } else { self.pool.push((r, next)); self.pool.len() as u32 };
        self.head[(r >> PSHIFT) as usize] = k;
    }
    /// So does this one, from the start of page p on. No page has two such: whoever comes into it from before is alone
    pub(crate) fn go_on(&mut self, p: u32, t: Tail) { let h = self.page(p); if *h == 0 { *h = REST; } let was = self.rest.insert(p, t); if cfg!(feature = "trace") { assert!(was.is_none_or(|w| w.obj == t.obj), "two objects go on in page {p:#x}"); } }
    /// The next page with something in it; that is in `now` then
    fn next(&mut self) -> (u32, Option<Tail>) {
        if let Some(p) = self.soon.pop() { return self.take(p as usize); }
        let n = self.head.len();
        if self.at >= n { self.at = 0; }
        while self.head[self.at] == 0 { self.at = (self.at + 1) % n; }
        self.take(self.at)
    }
    fn take(&mut self, p: usize) -> (u32, Option<Tail>) {
        let mut k = std::mem::take(&mut self.head[p]);
        while k != 0 && k != REST { let (r, next) = self.pool[k as usize - 1]; self.now.push(r); self.pool[k as usize - 1].1 = self.free; self.free = k; k = next; }
        self.left -= 1;
        (p as u32, self.rest.remove(&(p as u32)))
    }
    /// What is in page p, if it is locked or packed
    #[cfg(not(target_arch = "wasm32"))]
    fn see(&mut self, p: u32, room: *mut u8) -> Option<*const u8> {
        if self.place.len() <= p as usize { self.place.resize(p as usize + 1, 0); }
        let k = self.place[p as usize] as usize;
        if k != 0 { if is_open(p) { self.changed(p); return None; } return Some(unsafe { room.add((k - 1) * LOOK) }); }
        let k = if self.who.len() < KEPT { self.who.push(0); self.who.len() - 1 } else { self.turn = (self.turn + 1) % KEPT; self.turn };
        self.changed(self.who[k]);
        let to = unsafe { room.add(k * LOOK) };
        if !look(p, to) { return None; }
        self.done += 1;
        (self.who[k], self.place[p as usize]) = (p, k as u16 + 1);
        Some(to)
    }
    /// Page p is going to be locked again: somebody may have written to it.
    #[inline]
    pub(crate) fn changed(&mut self, p: u32) { if let Some(k) = self.place.get_mut(p as usize) { if *k != 0 { self.who[*k as usize - 1] = 0; *k = 0; } } }
}

#[cfg(target_arch = "wasm32")]
impl crate::heap::Heap { pub(crate) fn visit(&mut self) {} }
#[cfg(not(target_arch = "wasm32"))]
impl Heap {
    /// Everything that waits in the next page. There has to be one.
    pub(crate) fn visit(&mut self) {
        let (p, rest) = self.steps.visits.next();
        let mut todo = std::mem::take(&mut self.steps.visits.now);
        let (lo, hi) = (p << PSHIFT, (p + 1) << PSHIFT);
        // (somebody may have opened it in between)
        let b = self.steps.visits.see(p, self.looks).unwrap_or(self.ptr(lo) as *const u8);
        let warm = self.warm(lo);
        if let Some(t) = rest { self.visit_part(t, p, b, warm, &mut todo); }
        while let Some(o) = todo.pop() {
            if o & SOWN != 0 { self.sown(p, b, |h, o| { h.set_mark(o); todo.push(o); }); continue; }
            // (a header may be all there is of it in this page)
            let at = |a: Ref| if a < hi { unsafe { (b.add((a - lo) as usize) as *const u32).read() } } else { self.r32(a, 0) };
            let h = at(o);
            let c = h >> H_CLASS_SHIFT;
            let Some(&l) = self.layouts.get(c as usize) else { self.broken(o) };
            let size = self.size_by(o, l, at);
            self.regions[(o >> RSHIFT) as usize].live += size + if h & H_HASHED != 0 { 4 } else { 0 };
            if matches!(l.kind, K_PRIM | K_STR) { continue; }
            let t = Tail::new(o, c, o + size);
            if self.regions[(o >> RSHIFT) as usize].kind == R_LARGE { self.tails_as(t, o, o + size); }
            self.visit_part(t, p, b, warm, &mut todo);
        }
        self.steps.visits.now = todo;
    }
    /// What the part of an object in this page refers to
    #[inline]
    fn visit_part(&mut self, t: Tail, p: u32, b: *const u8, warm: bool, todo: &mut Vec<Ref>) {
        let (lo, hi) = (p << PSHIFT, (p + 1) << PSHIFT);
        let weak = if self.layouts[t.class() as usize].kind == K_REF { t.obj + self.referent_off } else { 0 };
        self.slots_of(t, lo, hi, |h, s| {
            let v = unsafe { (b.add((s - lo) as usize) as *const u32).read() };
            if v == 0 { return; }
            let here = v >> PSHIFT == p;
            if !here { if h.is_from(v) { h.too_new(s); return; } if warm { h.sow_one(v); } }
            if h.lives(v) { return; }
            if s == weak { h.steps.refs.push(t.obj); return; }
            if here { h.set_mark(v); todo.push(v); } else if h.warm(v) { h.set_mark(v); h.steps.visits.push(v); } else { h.grey(v); }
        });
        // in pages that are left alone it has seeds
        let mut q = p + 1;
        while t.end > q << PSHIFT { if !self.asleep(q << PSHIFT) { self.steps.visits.go_on(q, t); break; } q += 1; }
    }
}
