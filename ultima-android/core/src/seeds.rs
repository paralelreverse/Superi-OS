//! Marking without the pages that are packed.
//!
//! Before a page of the Java heap is packed it is locked (host/src/cold.rs), and while it is still open `note` sets a bit, a seed, for each object
//! outside of the page that something in it refers to. Marking in steps (steps.rs) leaves pages alone that are packed by then. Whatever begins in them counts as alive
//! (`asleep`), and what has a seed is a root. So what only a dead object in there refers to stays, and what a Reference in there refers to
//! counts as reachable, until everything is looked at again: that happens if somebody asks for it, if there is not enough room, if what lives seems to
//! become more and more, and once in a while.
//!
//! What has to be true whenever marking begins, for a page that is NOTED and still as it was when it was locked:
//! - every object that something in it refers to is old, and has a seed or is in the same page;
//! - it is known which object goes on behind the end of the page (`Tail`): its header is not at hand, but what it has there has to be looked at.
//!
//! The first cannot be said of a page with a reference that was stored since the last minor cycle, so that one goes without being NOTED. Marking does
//! go into it (WARM), sets the seeds itself, and it is NOTED once its region is swept.
//!
//! A seed is for 16 bytes. If two small objects begin there both count as reachable. That is rare, and the seeds, which are in use all the time,
//! take a quarter of what a bit for each place would.
use crate::heap::*;

/// The host: has this page of the heap, counted from its start, the contents that it had when it was locked (1), and is it packed, too (2)?
#[cfg(not(target_arch = "wasm32"))]
static COLD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The host: what page p has goes to `to`, and the page stays locked or packed (false: it is neither); page p is to be zeros, and stays packed (false: it is not packed).
#[cfg(not(target_arch = "wasm32"))]
static HOST: std::sync::OnceLock<(fn(usize, *mut u8) -> bool, fn(usize) -> bool)> = std::sync::OnceLock::new();
/// So much room that takes
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const LOOK: usize = PAGE as usize + crate::pack::SLACK;
/// The heap whose pages may be locked at this moment
#[cfg(not(target_arch = "wasm32"))]
static HEAP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub const PSHIFT: u32 = 12;
const PAGE: u32 = 1 << PSHIFT;
/// Pages of a region
pub const PAGES: u32 = 1 << (RSHIFT - PSHIFT);
/// What is known about the end of a page: the object that goes on behind it (0: none that has references), its class, and where its references end
#[derive(Clone, Copy)]
pub struct Tail { pub(crate) obj: Ref, /* class << 2 | TAILED | NOTED */ what: u32, pub(crate) end: Ref }
impl Tail {
    pub(crate) fn new(obj: Ref, class: u32, end: Ref) -> Tail { Tail { obj, what: class << 2, end } }
    pub(crate) fn class(&self) -> u32 { self.what >> 2 }
}
const NOTED: u32 = 1;
/// the rest of it is true
const TAILED: u32 = 2;
/// In a list of what waits in a page (visits.rs): the objects in there that have a seed do
pub(crate) const SOWN: u32 = 1;
/// Collections in steps in a row that leave out what is packed
const ROW: u32 = 12;
/// So many regions have to be in use before it is worth it, 12 MB: all of a smaller heap is marked in some milliseconds, and the seeds would take memory in every app.
const LEAST: usize = 192;

#[cfg(target_arch = "wasm32")]
impl Heap {
    #[inline(always)] pub(crate) fn asleep(&self, _: Ref) -> bool { false }
    #[inline(always)] pub(crate) fn lives(&self, r: Ref) -> bool { self.marked(r) }
    #[inline(always)] pub(crate) fn special(&self, _: Ref) -> bool { false }
    pub(crate) fn packed(&self, _: Ref) -> bool { false }
    pub(crate) fn scan_pages<const HOW: u8>(&mut self, _: Ref, _: Layout, _: u32, _: u32) {}
    pub(crate) fn no_notes(&mut self, _: u32) {}
    pub(crate) fn no_seeds(&mut self) {}
    pub(crate) fn no_seeds_in(&mut self, _: u32) {}
    pub(crate) fn no_masks(&mut self) {}
    pub(crate) fn choose(&mut self, _: bool) {}
    pub(crate) fn sow(&mut self, _: u32) {}
    pub(crate) fn weed(&mut self, _: u32) {}
    pub(crate) fn thorough(&self, _: u64) -> bool { true }
    pub(crate) fn is_small(&self) -> bool { true }
    pub(crate) fn sweep_between(&mut self, _: u32, _: bool) -> (Ref, Ref, usize) { (0, 0, 0) }
    pub(crate) fn prove_notes(&mut self) {}
    pub(crate) fn warm_all(&mut self) {}
    pub(crate) fn seed_new(&mut self, _: Ref, _: Ref) {}
    pub(crate) fn tails(&mut self, _: Ref, _: Ref) {}
    pub(crate) fn noted(&mut self, _: u32) {}
    #[inline(always)] pub(crate) fn warm(&self, _: Ref) -> bool { false }
    pub(crate) fn still(&self, _: u32) -> u16 { 0 }
    pub(crate) fn blank(&mut self, _: u32) -> bool { false }
}
#[cfg(not(target_arch = "wasm32"))]
pub fn cold_by(f: fn(usize) -> u8) { COLD.store(f as usize, std::sync::atomic::Ordering::Relaxed); }
#[cfg(not(target_arch = "wasm32"))]
pub fn look_by(look: fn(usize, *mut u8) -> bool, blank: fn(usize) -> bool) { let _ = HOST.set((look, blank)); }
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn is_open(p: u32) -> bool { state(p) == 0 }
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn look(p: u32, to: *mut u8) -> bool { state(p) != 0 && HOST.get().is_some_and(|h| h.0(p as usize, to)) }
#[cfg(not(target_arch = "wasm32"))]
fn state(p: u32) -> u8 { let f = COLD.load(std::sync::atomic::Ordering::Relaxed); if f == 0 { 0 } else { let f: fn(usize) -> u8 = unsafe { std::mem::transmute(f) }; f(p as usize) } }
#[cfg(not(target_arch = "wasm32"))]
fn cold(p: u32) -> bool { state(p) == 2 }
/// While `f` runs pages of this heap may be locked: nothing in it changes meanwhile.
#[cfg(not(target_arch = "wasm32"))]
pub fn during(h: *mut Heap, f: impl FnOnce()) { unsafe { (*h).noting = (0, 0); (*h).small = (*h).is_small(); } HEAP.store(h as usize, std::sync::atomic::Ordering::Relaxed); f(); HEAP.store(0, std::sync::atomic::Ordering::Relaxed); }
#[cfg(target_arch = "wasm32")]
pub fn during(_: *mut Heap, f: impl FnOnce()) { f() }
/// Page `p` of the heap is about to be locked, and this is what it contains. The host holds no lock of its own: other pages may be looked at.
/// False: nobody has said whose heap it is, so it has to stay as it is.
#[cfg(not(target_arch = "wasm32"))]
pub fn note(p: usize, b: *const u8) -> bool {
    let h = HEAP.load(std::sync::atomic::Ordering::Relaxed) as *mut Heap;
    if h.is_null() { return false; }
    unsafe { (*h).note_page(p as u32, b); }
    true
}

/// The pages are locked for another reason this time, and none of them is packed: nothing is noted.
#[cfg(not(target_arch = "wasm32"))]
pub fn nothing() { let h = HEAP.load(std::sync::atomic::Ordering::Relaxed) as *mut Heap; if !h.is_null() { unsafe { (*h).small = true; } } }

#[cfg(not(target_arch = "wasm32"))]
impl Heap {
    /// Bytes of address space for the tables
    pub(crate) const TABLES: usize = (RESERVE >> 7) + (RESERVE >> PSHIFT) * (std::mem::size_of::<Tail>() + 2) + (crate::visits::KEPT * LOOK).next_multiple_of(4096);
    #[inline(always)]
    fn tail(&self, p: u32) -> &'static mut Tail { unsafe { &mut *self.tails.add(p as usize) } }
    /// How many objects begin in page p, fillers left out, and one: as it was locked. 0: nobody has counted
    #[inline(always)]
    fn count(&self, p: u32) -> &'static mut u16 { unsafe { &mut *self.counts.add(p as usize) } }
    #[inline(always)]
    fn seed(&self, r: Ref) { unsafe { *self.seeds.add((r >> CARD_SHIFT) as usize) |= 1 << (r >> 4 & 31) } }
    #[inline(always)]
    fn seeded(&self, r: Ref) -> bool { unsafe { *self.seeds.add((r >> CARD_SHIFT) as usize) >> (r >> 4 & 31) & 1 != 0 } }
    #[inline(always)]
    fn bit(r: Ref) -> u16 { 1 << (r >> PSHIFT & (PAGES - 1)) }
    /// Does it begin in a page that this cycle does not go into?
    #[inline(always)]
    pub(crate) fn asleep(&self, r: Ref) -> bool { unsafe { self.regions.get_unchecked((r >> RSHIFT) as usize) }.cold & Self::bit(r) != 0 }
    #[inline(always)]
    pub(crate) fn warm(&self, r: Ref) -> bool { unsafe { self.regions.get_unchecked((r >> RSHIFT) as usize) }.warm & Self::bit(r) != 0 }
    /// Old objects, while and after they are marked
    #[inline(always)]
    pub(crate) fn lives(&self, r: Ref) -> bool { self.marked(r) || self.asleep(r) }
    /// Are there pages in the region of this object that have to be treated in another way?
    #[inline(always)]
    pub(crate) fn special(&self, r: Ref) -> bool { let g = unsafe { self.regions.get_unchecked((r >> RSHIFT) as usize) }; g.cold | g.warm != 0 || g.kind == R_LARGE && self.masks }

    /// Whoever goes there has to wait until its page is unpacked.
    pub(crate) fn packed(&self, r: Ref) -> bool { cold(r >> PSHIFT) }

    // ---- when a page is locked ----
    unsafe fn note_page(&mut self, p: u32, b: *const u8) {
        let i = p >> (RSHIFT - PSHIFT);
        let Some(&g) = self.regions.get(i as usize) else { return };
        *self.tail(p) = Tail { obj: 0, what: 0, end: 0 };
        *self.count(p) = 0;
        self.steps.visits.changed(p);
        self.regions[i as usize].warm &= !Self::bit(p << PSHIFT);
        // In a small heap nobody asks for it, except for a cycle that began when it was bigger: it may still have to know what goes on behind this page (`sow`)
        if self.small && g.cold & Self::bit(p << PSHIFT) == 0 || !matches!(g.kind, R_OLD | R_LARGE | R_LCONT) || g.young { return; }
        let (lo, hi) = (p << PSHIFT, (p + 1) << PSHIFT);
        let mut ok = !self.small;
        // the object that comes from the page before
        let (mut last, mut o) = (Tail { obj: 0, what: 0, end: 0 }, 0);
        if g.kind != R_OLD {
            if g.kind == R_LARGE && lo & (RSIZE - 1) == 0 {
                let l = self.layouts[((b as *const u32).read() >> H_CLASS_SHIFT) as usize];
                let r = lo;
                last = Tail { obj: r, what: (b as *const u32).read() >> H_CLASS_SHIFT << 2, end: if l.kind == K_ARR { r + 8 + (b as *const u32).add(1).read() * 4 } else { r } };
            } else {
                let mut k = i;
                while self.regions[k as usize].kind == R_LCONT { k -= 1; }
                if self.regions[k as usize].young { return; }
                last = self.reach(k << RSHIFT, p);
            }
        } else {
            let end = (i << RSHIFT) + g.top;
            if lo & (RSIZE - 1) != 0 && lo < end { last = self.before(i << RSHIFT, p); }
            // the first one that begins here
            o = self.first(lo, hi.min(end));
            if o >= hi.min(end) { o = 0; }
        }
        if last.obj != 0 { ok &= self.note_part(last, lo, hi, b, g.raw); }
        let end = if g.kind == R_OLD { (i << RSHIFT) + g.top } else { 0 };
        let mut over = if last.end > hi { last } else { Tail { obj: 0, what: 0, end: 0 } };
        let mut n = 1;
        while o != 0 && o < hi.min(end) {
            let at = |a: Ref| if a < hi { (b.add((a - lo) as usize) as *const u32).read() } else { self.r32(a, 0) };
            let h = at(o);
            let c = h >> H_CLASS_SHIFT;
            let l = self.layouts[c as usize];
            let size = self.size_by(o, l, at);
            let t = Tail { obj: o, what: c << 2, end: match l.kind { K_PRIM | K_STR => o, _ => o + size } };
            n += (c != self.filler && c != self.filler4) as u16;
            if t.end != o { ok &= self.note_part(t, lo, hi, b, g.raw); if t.end > hi && (!g.raw || self.lives(o)) { over = t; } }
            o += size + if h & H_HASHED != 0 { 4 } else { 0 };
        }
        // (what comes from the page before says of that one whether it is noted)
        over.what = over.what & !NOTED | TAILED | if ok { NOTED } else { 0 };
        *self.tail(p) = over;
        if g.kind == R_OLD { *self.count(p) = n; }
        self.noting = if self.noting.1 == p { (self.noting.0, p + 1) } else { (p, p + 1) };
    }
    /// Seeds for what the part of an object in this page refers to. False if it may have something that is young.
    unsafe fn note_part(&mut self, t: Tail, lo: Ref, hi: Ref, b: *const u8, raw: bool) -> bool {
        if self.small { return false; }
        // what is dead turns into nothing soon, and may refer to what is not there any more
        if raw && !self.lives(t.obj) { return true; }
        if *self.cards.add((t.obj >> CARD_SHIFT) as usize) != 0 { return false; }
        // (the elements of a long array have cards of their own: `LONG`)
        if self.regions[(t.obj >> RSHIFT) as usize].kind == R_LARGE && ((lo >> CARD_SHIFT) + 1..=hi >> CARD_SHIFT).any(|c| *self.cards.add(c as usize) != 0) { return false; }
        let mut ok = true;
        self.slots_of(t, lo, hi, |h, s| {
            let v = (b.add((s - lo) as usize) as *const u32).read();
            if v == 0 || v >> PSHIFT == lo >> PSHIFT { return; }
            if h.is_from(v) { ok = false; } else { h.seed(v); }
        });
        ok
    }
    /// The places for references that this object has from lo to hi. Its header is not looked at.
    #[inline]
    pub(crate) fn slots_of(&mut self, t: Tail, lo: Ref, hi: Ref, mut f: impl FnMut(&mut Heap, Ref)) {
        let l = self.layouts[(t.what >> 2) as usize];
        match l.kind {
            K_PRIM | K_STR => {}
            K_ARR => { let mut s = lo.max(t.obj + 8); let e = hi.min(t.end); while s < e { f(self, s); s += 4; } }
            k => {
                for i in 0..l.nrefs as usize { let s = t.obj + unsafe { *l.refs.add(i) } as u32; if s >= lo && s < hi { f(self, s); } }
                if k == K_REF { let s = t.obj + self.referent_off; if s >= lo && s < hi { f(self, s); } }
            }
        }
    }
    /// The first object that begins from `o` on (the start of a page), or `end`
    fn first(&self, o: Ref, end: Ref) -> Ref {
        // (the end of what is used may be in the middle of a card)
        if o >= end { return end; }
        let mut c = o >> CARD_SHIFT;
        while c << CARD_SHIFT < end { let k = unsafe { *self.starts.add(c as usize) }; if k != 0 { return end.min((c << CARD_SHIFT) + (k as u32 - 1) * 4); } c += 1; }
        end
    }
    /// Is it true what is written down about the end of page p? It is as long as the page is locked or packed, and for those that have just been noted.
    fn known(&self, p: u32) -> bool { self.tail(p).what & TAILED != 0 && (p >= self.noting.0 && p < self.noting.1 || state(p) != 0) }
    /// What an object is, from its header
    fn tail_of(&self, o: Ref) -> Tail {
        let c = self.class_of(o);
        Tail { obj: o, what: c << 2, end: match self.layouts[c as usize].kind { K_PRIM | K_STR => o, _ => o + self.base_size(o, c) } }
    }
    /// The object that goes on into page p of a region that starts at `s`, where many of them are. If the page before is packed that is known, else it is open.
    fn before(&self, s: Ref, p: u32) -> Tail {
        let lo = p << PSHIFT;
        let mut q = p;
        while q > s >> PSHIFT {
            q -= 1;
            let t = *self.tail(q);
            if self.known(q) { return if t.end > lo { t } else { Tail { obj: 0, what: 0, end: 0 } }; }
            // the last card in which something begins, and there from one to the next
            let mut c = ((q + 1) << PSHIFT >> CARD_SHIFT) - 1;
            while c >= q << PSHIFT >> CARD_SHIFT {
                let k = unsafe { *self.starts.add(c as usize) };
                if k != 0 {
                    let mut o = (c << CARD_SHIFT) + (k as u32 - 1) * 4;
                    loop { let e = o + self.full_size(o); if e > lo { let t = self.tail_of(o); return if t.end > lo { t } else { Tail { obj: 0, what: 0, end: 0 } }; } if e >= lo { return Tail { obj: 0, what: 0, end: 0 }; } o = e; }
                }
                c -= 1;
            }
        }
        Tail { obj: 0, what: 0, end: 0 }
    }
    /// The same for an object that has regions of its own
    fn reach(&self, o: Ref, p: u32) -> Tail {
        let lo = p << PSHIFT;
        let q = o >> PSHIFT;
        let t = if self.known(q) { *self.tail(q) } else { self.tail_of(o) };
        if t.end > lo { t } else { Tail { obj: 0, what: 0, end: 0 } }
    }

    // ---- marking ----
    /// (in tests now and then, to see what is known when it grows)
    pub(crate) fn is_small(&self) -> bool { if self.steps.prove != 0 { self.gcs & 15 < 3 } else { self.used_regions() < LEAST } }
    /// Marking begins: which pages does it leave alone, and which ones does it have to note? `all`: it goes everywhere.
    pub(crate) fn choose(&mut self, all: bool) {
        self.no_masks();
        let small = self.is_small();
        if all { self.no_seeds(); }
        for i in 1..self.regions.len() {
            let g = self.regions[i];
            if g.young || !matches!(g.kind, R_OLD | R_LARGE | R_LCONT) { continue; }
            let (mut c, mut w) = (0u16, 0u16);
            for k in 0..PAGES {
                let p = (i as u32) * PAGES + k;
                if g.kind == R_OLD && k * PAGE >= g.top { break; }
                let s = state(p);
                if s == 0 { continue; }
                // One that is only locked is gone into, but it may be packed at any moment from now on, without being noted again: what is known about it
                // has to stay true, too
                if !all && self.tail(p).what & NOTED != 0 { if s == 2 { c |= 1 << k; } } else { if !small { w |= 1 << k; } self.tail(p).what &= !NOTED; }
            }
            let g = &mut self.regions[i];
            (g.cold, g.warm) = (c, w);
            self.masks |= c | w != 0;
            if g.kind == R_OLD { g.live += c.count_ones() * PAGE; } else if g.kind == R_LARGE && c & 1 != 0 { g.live = g.top; }
        }
    }
    /// For a full cycle, in which everything moves: what was known is not true any more, but it finds out about the pages that nobody writes to.
    pub(crate) fn warm_all(&mut self) {
        self.no_masks();
        self.no_seeds();
        let small = self.is_small();
        for i in 1..self.regions.len() {
            self.no_notes(i as u32);
            for k in 0..PAGES { if !small && self.regions[i].kind >= R_YOUNG && cold(i as u32 * PAGES + k) { self.regions[i].warm |= 1 << k; self.masks = true; } }
        }
    }
    pub(crate) fn no_masks(&mut self) { if self.masks { self.masks = false; for r in self.regions.iter_mut() { (r.cold, r.warm) = (0, 0); } } }
    pub(crate) fn no_seeds(&mut self) { self.drop_table(self.seeds, 7); }
    pub(crate) fn no_seeds_in(&mut self, i: u32) { for c in (i << RSHIFT >> CARD_SHIFT)..((i + 1) << RSHIFT >> CARD_SHIFT) { unsafe { let s = self.seeds.add(c as usize); if *s != 0 { *s = 0; } } } }
    /// Region i is another one from now on.
    pub(crate) fn no_notes(&mut self, i: u32) { for p in i * PAGES..(i + 1) * PAGES { let t = self.tail(p); if t.what != 0 { t.what = 0; } } }
    /// Roots of region i: objects that have a seed, and what those that begin in a page which is left alone have in others.
    pub(crate) fn sow(&mut self, i: u32) {
        let g = self.regions[i as usize];
        if g.young || !matches!(g.kind, R_OLD | R_LARGE | R_LCONT) { return; }
        if g.kind == R_LARGE { let r = i << RSHIFT; if self.seeded(r) && !self.lives(r) { self.grey(r); } }
        if g.kind == R_OLD {
            for p in i * PAGES..i * PAGES + g.top.div_ceil(PAGE) {
                let k = p & (PAGES - 1);
                let c = (p << PSHIFT >> CARD_SHIFT) as usize;
                if g.cold >> k & 1 != 0 || (c..c + (PAGE >> CARD_SHIFT) as usize).all(|c| unsafe { *self.seeds.add(c) } == 0) { continue; }
                // whoever goes there later has what is in a packed page at hand
                if g.warm >> k & 1 != 0 { self.steps.visits.push(p << PSHIFT | SOWN); } else { self.sown(p, self.ptr(p << PSHIFT), |h, o| h.grey(o)); }
            }
        }
        if g.cold == 0 { return; }
        for k in 0..PAGES {
            let p = i * PAGES + k;
            if g.cold >> k & 1 == 0 { continue; }
            let t = *self.tail(p);
            let mut s = (p + 1) << PSHIFT;
            // who begins in a page that is not left alone is looked at if somebody has him
            if t.obj == 0 || t.end <= s || !self.asleep(t.obj) { continue; }
            while s < t.end && !self.asleep(s) {
                self.slots_of(t, s, s + PAGE, |h, s| { let v = h.r32(s, 0); h.see_old(s, v); });
                s += PAGE;
            }
        }
    }
    /// The objects in page p that have a seed and no mark yet; `b`: what is in the page
    pub(crate) fn sown(&mut self, p: u32, b: *const u8, mut f: impl FnMut(&mut Heap, Ref)) {
        let (lo, hi) = (p << PSHIFT, (p + 1) << PSHIFT);
        let end = hi.min((p / PAGES << RSHIFT) + self.regions[(p / PAGES) as usize].top);
        for c in lo >> CARD_SHIFT..hi >> CARD_SHIFT {
            let s = unsafe { *self.seeds.add(c as usize) };
            if s == 0 { continue; }
            let (mut o, e) = (self.first(c << CARD_SHIFT, end), end.min((c + 1) << CARD_SHIFT));
            while o < e {
                let s = s >> (o >> 4 & 31);
                if s == 0 { break; }
                // (its length may be in the next page)
                let at = |a: Ref| if a < hi { unsafe { (b.add((a - lo) as usize) as *const u32).read() } } else { self.r32(a, 0) };
                let h = at(o);
                let c = h >> H_CLASS_SHIFT;
                let Some(&l) = self.layouts.get(c as usize) else { self.broken(o) };
                let n = self.size_by(o, l, at) + if h & H_HASHED != 0 { 4 } else { 0 };
                if s & 1 != 0 && c != self.filler && c != self.filler4 && !self.marked(o) { f(self, o); }
                o += n;
            }
        }
    }
    /// `base_size` for an object of which `at` knows the words
    #[inline(always)]
    pub(crate) fn size_by(&self, o: Ref, l: Layout, at: impl Fn(Ref) -> u32) -> u32 {
        match l.kind {
            K_OBJ | K_REF => l.size,
            K_STR => { let n = at(o + self.str_count_off); (self.str_data_off + ((n >> 1) << (n & 1)) + 3) & !3 }
            _ => (8 + (at(o + 4) << l.shift) + 3) & !3,
        }
    }
    /// Something in a page that is to be noted refers to v, which is old and in another page.
    #[inline(always)]
    pub(crate) fn sow_one(&self, v: Ref) { self.seed(v); }
    #[inline(always)]
    fn see_old(&mut self, slot: Ref, v: Ref) {
        if v == 0 || self.is_from(v) { return; }
        if self.warm(slot) && slot >> PSHIFT != v >> PSHIFT { self.seed(v); }
        if !self.lives(v) { self.grey(v); }
    }
    /// `scan` for an object of a region with such pages (for an array: the elements from..to). HOW is as there.
    pub(crate) fn scan_pages<const HOW: u8>(&mut self, r: Ref, l: Layout, from: u32, to: u32) {
        if cfg!(feature = "trace") { self.scanning = r; }
        match l.kind {
            K_PRIM | K_STR => {}
            K_ARR => {
                if self.regions[(r >> RSHIFT) as usize].kind == R_LARGE && from == 0 { self.tails(r, r + 8 + self.len(r) * 4); }
                let (mut s, end) = (r + 8 + from * 4, r + 8 + to * 4);
                while s < end {
                    let e = end.min((s | (PAGE - 1)) + 1);
                    if !self.asleep(s) { let w = self.warm(s); while s < e { let v = self.r32(s, 0); if w { self.seed_new(s, v); } self.see::<HOW>(s, v); s += 4; } }
                    s = e;
                }
            }
            k => {
                for i in 0..l.nrefs as usize {
                    let s = r + unsafe { *l.refs.add(i) } as u32;
                    if self.asleep(s) { continue; }
                    let v = self.r32(s, 0);
                    self.seed_new(s, v);
                    self.see::<HOW>(s, v);
                }
                // what is in a page that is left alone has a seed: it stays
                let s = r + self.referent_off;
                if k == K_REF && !self.asleep(s) { let v = self.r32(s, 0); self.seed_new(s, v); self.see_weak::<HOW>(r, v); }
            }
        }
    }
    /// Something in a page that is to be noted refers to v.
    #[inline(always)]
    pub(crate) fn seed_new(&mut self, slot: Ref, v: Ref) {
        if v == 0 || !self.warm(slot) || slot >> PSHIFT == v >> PSHIFT { return; }
        if self.moving || self.ending || !self.is_from(v) { self.seed(v); } else { self.too_new(slot); }
    }
    /// The page of this place refers to something young. That may grow old where it is, and then nobody writes to the page and nobody sets a seed: so it is not to
    /// be NOTED this time.
    pub(crate) fn too_new(&mut self, slot: Ref) { self.regions[(slot >> RSHIFT) as usize].warm &= !Self::bit(slot); }
    /// Where the object that begins at o and ends at `end` leaves a page this is written down.
    #[inline]
    pub(crate) fn tails(&mut self, o: Ref, end: Ref) {
        if COLD.load(std::sync::atomic::Ordering::Relaxed) == 0 || o >> PSHIFT == end >> PSHIFT { return; }
        self.tails_as(self.tail_of(o), o, end);
    }
    /// The same, if it is known what it is
    pub(crate) fn tails_as(&mut self, t: Tail, o: Ref, end: Ref) {
        for p in o >> PSHIFT..end >> PSHIFT {
            let e = (p + 1) << PSHIFT;
            let old = self.tail(p).what & NOTED;
            *self.tail(p) = if t.end > e { Tail { what: t.what | TAILED | old, ..t } } else { Tail { obj: 0, what: TAILED | old, end: 0 } };
        }
    }
    /// Region i has been walked through, or nothing changed there: what marking has looked at in its warm pages has seeds.
    pub(crate) fn noted(&mut self, i: u32) {
        let w = std::mem::take(&mut self.regions[i as usize].warm);
        for k in 0..PAGES { if w >> k & 1 != 0 { let t = self.tail(i * PAGES + k); if t.what & TAILED != 0 { t.what |= NOTED; } } }
    }
    /// All that lives is marked. What is dead has no seed: something else will be there.
    pub(crate) fn weed(&mut self, i: u32) {
        let g = self.regions[i as usize];
        for c in (i << RSHIFT >> CARD_SHIFT)..((i + 1) << RSHIFT >> CARD_SHIFT) {
            if g.cold & Self::bit(c << CARD_SHIFT) != 0 { continue; }
            unsafe { let s = self.seeds.add(c as usize); if *s != 0 { let n = *s & self.marks_by_16(c); if n != *s { *s = n; } } }
        }
    }
    /// For each 16 bytes of a card: does an object with a mark begin there?
    fn marks_by_16(&self, c: u32) -> u32 {
        (0..4).fold(0, |all, k| {
            let mut m = unsafe { *self.marks.add((c << (CARD_SHIFT - 7)) as usize + k) };
            m |= m >> 1;
            m = (m | m >> 2) & 0x1111_1111;
            m = (m | m >> 3) & 0x0303_0303;
            m = (m | m >> 6) & 0x000f_000f;
            all | ((m | m >> 12) & 0xff) << (k * 8)
        })
    }
    /// Is it time to look at everything? What is packed has to be worth it, too: that takes a fiftieth of the time at most, unless there is much to be found.
    pub(crate) fn thorough(&self, now: u64) -> bool {
        if self.is_small() { return true; }
        let (r, all) = (self.row, self.whole);
        r >= if self.steps.prove != 0 { 3 } else { ROW } || all == 0 || self.live_after_full > all + all / 4 + (2 << 20) || self.live_after_full > all + all / 16 + (1 << 20) && now > self.whole_at + self.whole_ns * 50
    }

    // ---- sweeping ----
    /// Pages of region i that need not be opened to be swept: as many objects have a mark as began there when it was locked, so nothing in it died.
    pub(crate) fn still(&self, i: u32) -> u16 {
        let (mut m, top) = (0, self.regions[i as usize].top);
        for k in 0..top.div_ceil(PAGE) {
            let p = i * PAGES + k;
            let n = *self.count(p);
            if n == 0 || state(p) == 0 || self.tail(p).what & TAILED == 0 { continue; }
            let w = unsafe { std::slice::from_raw_parts(self.marks.add((p << PSHIFT >> 7) as usize), PAGE as usize >> 7) };
            if w.iter().map(|w| w.count_ones()).sum::<u32>() == n as u32 - 1 { m |= 1 << k; }
        }
        m
    }
    /// Page p is to be nothing but zeros, and all of it belongs to one that is dead. True: that is so now, and it did not have to be unpacked.
    pub(crate) fn blank(&mut self, p: u32) -> bool {
        if state(p) == 0 || !HOST.get().is_some_and(|h| h.1(p as usize)) { return false; }
        *self.count(p) = 1;
        true
    }
    /// `sweep` for a region with pages that were left alone: only what is between them. Whatever begins in them lives.
    pub(crate) fn sweep_between(&mut self, i: u32, lend: bool) -> (Ref, Ref, usize) {
        let g = self.regions[i as usize];
        let (start, end) = (i << RSHIFT, (i << RSHIFT) + g.top);
        let (mut first, mut last, mut sum, mut gone, mut k) = (0, 0, 0, 0, 0);
        while k < PAGES {
            if g.cold >> k & 1 != 0 { k += 1; continue; }
            let a = start + k * PAGE;
            while k < PAGES && g.cold >> k & 1 == 0 { k += 1; }
            let b = (start + k * PAGE).min(end);
            if a >= end { break; }
            let mut o = self.first(a, end);
            // where something begins again that is not looked at here
            let stop = self.first(b, end);
            for c in a >> CARD_SHIFT..(b + (1 << CARD_SHIFT) - 1) >> CARD_SHIFT { unsafe { *self.starts.add(c as usize) = 0; } }
            while o < b {
                self.note(o);
                let live = if self.marked(o) { o } else { self.next_live(o, b) };
                if live == o { let e = o + self.full_size(o); if cfg!(feature = "trace") && self.steps.prove != 0 { assert!(e > o && !self.odd(o), "sweeping comes to {o:#x} ({})", self.place(o, o)); } self.tails(o, e); o = e; continue; }
                let live = if live >= b { stop } else { live };
                let n = live - o;
                self.wipe(o, n, b);
                self.tails(o, live);
                gone += n;
                if lend && n >= 16 && live <= b { if last == 0 { first = o; } else if self.r32(last, 8) != o { self.w32(last, 8, o); } last = o; sum += n as usize; }
                o = live;
            }
        }
        // (there may be more, in the others: then it is swept once too often, if nobody knows better)
        self.regions[i as usize].gone = gone;
        (first, last, sum)
    }

    // ---- for tests ----
    /// Is all of it true, for every page that would be left alone now?
    pub(crate) fn prove_notes(&mut self) {
        for i in 1..self.regions.len() as u32 {
            let g = self.regions[i as usize];
            if g.young || g.raw || !matches!(g.kind, R_OLD | R_LARGE) { continue; }
            let mut o = i << RSHIFT;
            let end = o + g.top;
            while o < end {
                let (t, e) = (self.tail_of(o), o + self.full_size(o));
                let mut p = o >> PSHIFT;
                while p << PSHIFT < e {
                    if self.tail(p).what & NOTED != 0 && state(p) != 0 {
                        let (lo, hi) = (p << PSHIFT, (p + 1) << PSHIFT);
                        self.slots_of(t, lo, hi, |h, s| {
                            let v = h.r32(s, 0);
                            if v == 0 || v >> PSHIFT == p { return; }
                            if h.is_from(v) || !h.seeded(v) { panic!("page {p:#x} is packed, {o:#x} (class {}) has {v:#x} at {s:#x}, and that has no seed (young {}); {}", t.what >> 2, h.is_from(v), h.place(o, v)); }
                        });
                        let has = *self.tail(p);
                        if hi < e { assert!(if t.end > hi { has.obj == o && has.end == t.end && has.what >> 2 == t.what >> 2 } else { has.obj == 0 || has.end <= hi }, "page {p:#x} ends in {o:#x} (class {}) up to {:#x}, not in {:#x} up to {:#x}", t.what >> 2, t.end, has.obj, has.end); }
                        else if hi == e { assert!(has.obj == 0 || has.end <= hi, "page {p:#x} ends with {o:#x}, not in {:#x}", has.obj); }
                    }
                    p += 1;
                }
                o = e;
                if g.kind == R_LARGE { break; }
            }
        }
        // where a seed is there is an object
        for i in 1..self.regions.len() as u32 {
            let g = self.regions[i as usize];
            let mut has = [0u32; (RSIZE >> CARD_SHIFT) as usize];
            let (mut o, end) = (i << RSHIFT, (i << RSHIFT) + if matches!(g.kind, R_OLD | R_LARGE) { g.top } else { 0 });
            while o < end {
                let c = self.class_of(o);
                if c != self.filler && c != self.filler4 { has[((o & (RSIZE - 1)) >> CARD_SHIFT) as usize] |= 1 << (o >> 4 & 31); }
                if g.kind == R_LARGE { break; }
                o += self.full_size(o);
            }
            for (k, has) in has.iter().enumerate() {
                let (c, s) = ((i << RSHIFT) + ((k as u32) << CARD_SHIFT), unsafe { *self.seeds.add((i << RSHIFT >> CARD_SHIFT) as usize + k) });
                assert!(s & !has == 0, "seeds {s:#x} at {c:#x} in a region of kind {}, but objects at {has:#x}", g.kind);
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicU8, Ordering::Relaxed};
    const I: u32 = 40;
    const AT: Ref = I << RSHIFT;
    /// The page that the host has packed, and what it says about it
    static WHICH: AtomicU32 = AtomicU32::new(0);
    static WHAT: AtomicU8 = AtomicU8::new(0);
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn host(p: usize) -> u8 { if p as u32 == WHICH.load(Relaxed) { WHAT.load(Relaxed) } else { 0 } }
    /// A region that begins with `first` bytes of nothing, then a list of four, then five numbers. Where the last two are
    fn heap(first: u32) -> (Heap, Ref, Ref) {
        let mut h = Heap::new();
        let l = |kind| Layout { kind, shift: 2, nrefs: 0, size: 0, refs: std::ptr::null() };
        h.layouts = vec![l(K_PRIM), l(K_ARR), l(K_PRIM)].into();
        while h.regions.len() <= I as usize { let r = h.regions[0]; h.regions.push(r); }
        let (list, them) = (AT + first, AT + first + 24);
        for (o, c, n) in [(AT, 2, (first - 8) / 4), (list, 1, 4), (them, 2, 5)] { h.w32(o, 0, c << H_CLASS_SHIFT); h.w32(o, 4, n); h.note(o); }
        let r = &mut h.regions[I as usize];
        (r.kind, r.top) = (R_OLD, first + 24 + 28);
        h.w32(list, 12, them);
        // (tests say themselves when the heap counts as small: `is_small`)
        h.steps.prove = 1;
        (WHICH.store(AT >> PSHIFT, Relaxed), WHAT.store(0, Relaxed));
        cold_by(host);
        (h, list, them)
    }
    fn lock(h: &mut Heap, small: bool) { h.gcs = if small { 0 } else { 3 }; h.small = h.is_small(); h.noting = (0, 0); assert!(h.small == small); let b = h.ptr(AT) as *const u8; unsafe { h.note_page(AT >> PSHIFT, b) }; WHAT.store(1, Relaxed); }

    /// A cycle leaves a page alone; somebody opens it, and it is locked again when the heap is small. What goes on behind its end has to be looked at all the same
    #[test]
    fn locked_again_in_a_small_heap() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (mut h, list, them) = heap(PAGE - 8);
        lock(&mut h, false);
        WHAT.store(2, Relaxed);
        h.choose(false);
        assert!(h.asleep(list) && !h.lives(them));
        WHAT.store(0, Relaxed);
        lock(&mut h, true);
        h.sow(I);
        assert!(h.lives(them));
    }
    /// A page is locked when all seeds go, and packed right after that
    #[test]
    fn packed_after_the_seeds_went() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // (here they are in different pages)
        let (mut h, list, them) = heap(PAGE - 24);
        lock(&mut h, false);
        assert!(h.seeded(them));
        h.choose(true);
        WHAT.store(2, Relaxed);
        h.choose(false);
        assert!(!h.asleep(list) || h.seeded(them), "nobody knows that {them:#x} is needed");
    }
    /// A page is locked right after something young was stored in it, and a visit finds that. It grows old where it is: the page must not count as noted then
    #[test]
    fn something_young_when_it_is_visited() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        look_by(|_, _| false, |_| false);
        let (mut h, list, _) = heap(PAGE - 24);
        let young = (I + 1) << RSHIFT;
        let mut r = h.regions[0];
        (r.kind, r.young, r.top) = (R_LARGE, true, 28);
        h.regions.push(r);
        h.w32(young, 0, 2 << H_CLASS_SHIFT);
        h.w32(young, 4, 5);
        h.wref(list, 8, young);
        lock(&mut h, false);
        h.choose(true);
        assert!(h.warm(list));
        h.set_mark(list);
        h.steps.visits.push(list);
        while h.steps.visits.left > 0 { h.visit(); }
        h.regions[I as usize + 1].young = false;
        h.noted(I);
        assert!(h.tail(AT >> PSHIFT).what & NOTED == 0 || h.seeded(young), "nobody knows that {young:#x} is needed");
    }
    /// All that lives is found in pages that wait, also what goes on in the next page, and nothing died in the page that has as many marks as objects
    #[test]
    fn visits() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        look_by(|_, _| false, |_| false);
        let (mut h, list, them) = heap(PAGE - 16);
        lock(&mut h, false);
        h.choose(true);
        h.set_mark(list);
        h.steps.visits.push(list);
        assert!(h.still(I) == 0);
        while h.steps.visits.left > 0 { h.visit(); }
        assert!(h.lives(them) && h.seeded(them));
        // the first one is dead
        assert!(h.still(I) == 0);
        h.set_mark(AT);
        assert!(h.still(I) == 1);
    }
    /// Two objects in the 16 bytes of a seed both count, but not what is behind them, nor what is empty. In a packed page they have to wait
    #[test]
    fn two_with_one_seed() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        look_by(|_, _| false, |_| false);
        for warm in [false, true] {
            let (mut h, ..) = heap(64);
            h.unnote(I);
            for (at, c, n) in [(0, 2, 0), (8, 2, 0), (16, 2, 0), (24, h.filler, 0), (32, 2, 1)] { h.w32(AT + at, 0, c << H_CLASS_SHIFT); h.w32(AT + at, 4, n); h.note(AT + at); }
            h.regions[I as usize].top = 44;
            for at in [8, 16] { h.seed(AT + at); }
            (h.masks, h.regions[I as usize].warm) = (warm, warm as u16);
            h.sow(I);
            assert!(h.marked(AT) != warm);
            while h.steps.visits.left > 0 { h.visit(); }
            assert!([0, 8, 16, 24, 32].map(|at| h.marked(AT + at)) == [true, true, true, false, false]);
            h.weed(I);
            assert!([0, 16, 32].map(|at| h.seeded(AT + at)) == [true, true, false]);
        }
    }
    /// An array with thousands of elements begins in the page into which another one goes on: both are looked at to their ends
    #[test]
    fn a_long_one_behind_another() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        look_by(|_, _| false, |_| false);
        let (mut h, list, them) = heap(PAGE - 16);
        // (behind the numbers, with one more object at its end)
        let (long, n) = (them + 28, 3000);
        let last = long + 8 + n * 4;
        for (o, c, n) in [(long, 1, n), (last, 2, 5)] { h.w32(o, 0, c << H_CLASS_SHIFT); h.w32(o, 4, n); h.note(o); }
        h.w32(long, 8 + (n - 1) * 4, last);
        h.regions[I as usize].top = last + 28 - AT;
        lock(&mut h, false);
        h.choose(true);
        for o in [long, list] { h.grey(o); }
        while !(h.steps.stack.is_empty() && h.steps.visits.left == 0) { h.steps.sown = u32::MAX; h.mark_some(u64::MAX, || 0); while h.steps.visits.left > 0 { h.visit(); } }
        assert!(h.lives(them) && h.lives(last));
        assert!(h.regions[I as usize].live == last + 28 - list);
    }
}
