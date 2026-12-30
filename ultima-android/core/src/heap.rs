//! Java heap: 64 KiB regions, 4-byte object headers, 4-byte alignment.
//!
//! References are 32-bit offsets, so an object graph is position independent
//! and half the size of a 64-bit one. The collector only runs between
//! bytecodes (see interp.rs), therefore native code may hold raw references
//! freely. Young regions are evacuated on every cycle; old regions are
//! compacted once less than three quarters of them is live, and empty regions
//! are given back to the operating system.

use crate::steps::{Phase, Steps, SMALL};
use std::sync::atomic::{AtomicU64, Ordering::*};
pub type Ref = u32;

// ---- object header: class id << 12 | flags ----
pub const H_FWD: u32 = 1; // moved, the rest is the new address
pub const H_MARK: u32 = 2; // in the browser, elsewhere see `marks`
pub const H_HASH: u32 = 4; // identity hash taken from the address
pub const H_HASHED: u32 = 8; // identity hash stored in the trailing word
pub const H_FAT: u32 = 16; // monitor lives in the side table
pub const H_OWNER_SHIFT: u32 = 5; // 7 bits: thin lock owner
pub const H_OWNER_MASK: u32 = 0x7f << H_OWNER_SHIFT;
pub const H_CLASS_SHIFT: u32 = 12;

pub const RSHIFT: u32 = 16;
pub const RSIZE: u32 = 1 << RSHIFT;
pub const LARGE: u32 = 12 * 1024;
pub const CARD_SHIFT: u32 = 9;
/// Whoever writes to an object marks the card where it begins. An array with more elements than this has regions of its own (`new_arr`), and there it is the card
/// *behind* the one of the element: then only these few are looked at, and not all the pages of an array with 100,000 of them. A mark where the array begins still
/// says that any of them may have changed.
pub const LONG: u32 = (LARGE - 8) / 4;
pub const CARD: u32 = 1 << CARD_SHIFT;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) const RESERVE: usize = 1 << 30;
/// What an app may have, as much as a phone gives to one with `largeHeap`: from there on it gets an OutOfMemoryError. The rest of the address space is for
/// the collector, which copies what lives, and for whoever goes on without asking.
const MOST: usize = 512 << 20;
pub enum Room { Yes, /* collect first, and ask again */ Later, No }

/// Address space of the card table and of the table of first objects in the browser.
pub const CARDS: usize = 2 << (32 - CARD_SHIFT);

/// Bytes of a very big array
const HUGE: usize = 4 << 20;
pub const R_NONE: u8 = 0; // not ours
pub const R_FREE: u8 = 1;
pub const R_YOUNG: u8 = 2;
pub const R_OLD: u8 = 3;
pub const R_LARGE: u8 = 4;
pub const R_LCONT: u8 = 5;

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub kind: u8,
    pub young: bool, // for LARGE: allocated since the last cycle
    pub evac: bool,
    pub clean: bool, // memory known to be zero
    pub pinned: bool, // objects here have a native address
    pub raw: bool,    // marked, but what is dead still lies there (steps.rs)
    pub top: u32,    // bytes used
    pub live: u32,
    pub gone: u32,   // bytes of fillers
    // a bit for each page (seeds.rs): marking does not go into it; marking makes a note of what it refers to
    pub cold: u16,
    pub warm: u16,
}
/// Regions with objects that never move, a bit for each: native code of the app may know where they are, and look at them while somebody else has the lock of
/// the device. One heap is enough for a device, so this need not be a part of it, and the host can ask while it handles a fault.
static STAY: [AtomicU64; RESERVED >> 6] = [const { AtomicU64::new(0) }; RESERVED >> 6];
/// How many regions the address space has room for
const RESERVED: usize = (1 << 30) >> RSHIFT;
fn stays(i: u32, yes: bool) {
    let Some(w) = STAY.get(i as usize >> 6) else { return };
    let b = 1 << (i & 63);
    if yes { w.fetch_or(b, SeqCst); } else if w.load(Relaxed) & b != 0 { w.fetch_and(!b, SeqCst); }
}
/// Does nobody look into region i but whoever has the lock of the device? What is in there moves from time to time, so no address is known elsewhere.
pub fn private(i: usize) -> bool { STAY.get(i >> 6).is_some_and(|w| w.load(SeqCst) & 1 << (i & 63) == 0) }
const NOREGION: Region = Region { kind: R_NONE, young: false, evac: false, clean: false, pinned: false, raw: false, top: 0, live: 0, gone: 0, cold: 0, warm: 0 };

pub const K_OBJ: u8 = 0;
pub const K_PRIM: u8 = 1;
pub const K_ARR: u8 = 2;
pub const K_STR: u8 = 3;
pub const K_REF: u8 = 4; // java.lang.ref.Reference: referent handled apart

/// What the collector has to know about a class.
#[derive(Clone, Copy)]
pub struct Layout {
    pub kind: u8,
    pub shift: u8, // log2 element size for arrays
    pub nrefs: u16,
    pub size: u32, // instance size
    pub refs: *const u16,
}

/// What collections cost, for tests/sampah.sh: number, time and the longest of minor and full ones, of steps and of the ends of marking in steps, and the time of their parts.
#[derive(Default)]
pub struct Tally { pub sort: [[u64; 3]; 4], pub part: [[u64; PARTS.len()]; 4], at: u64, now: usize, /* the parts of this one */ row: [u64; PARTS.len()] }
/// (the last one: roots that did not change, for marking in steps)
pub const PARTS: [&str; 9] = ["roots", "marking", "weak", "strings", "monitors", "moving", "roots again", "repairing", "all roots"];
pub const MINOR: usize = 0;
pub const FULL: usize = 1;
pub const STEP: usize = 2;
pub const LAST: usize = 3;
impl Tally {
    pub fn begin(&mut self, sort: usize, now: u64) { (self.now, self.at) = (sort, now); }
    /// Part k ends now
    pub fn lap(&mut self, k: usize, now: u64) { self.part[self.now][k] += now - self.at; self.row[k] += now - self.at; self.at = now; }
    /// It is over: what its parts took
    pub fn end(&mut self, sort: usize, took: u64) -> [u64; PARTS.len()] { let s = &mut self.sort[sort]; s[0] += 1; s[1] += took; s[2] = s[2].max(took); std::mem::take(&mut self.row) }
}

pub struct Heap {
    pub tally: Tally,
    pub base: usize,
    pub regions: Vec<Region>,
    pub layouts: crate::layouts::Layouts,
    pub(crate) cards: *mut u8,
    /// Where the first object of a card starts, in words from one on; 0 if none does. Only for old regions:
    /// a small cycle visits a few dirty cards, and without this it would have to touch everything before them.
    pub(crate) starts: *mut u8,
    /// A bit for every word of the heap: a live object starts there. The marks lie apart from the objects
    /// so that a full collection only reads most pages: the host can drop what it unpacked for that.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) marks: *mut u32,
    /// For objects that something in a packed page refers to: a bit for 16 bytes, so there is a word for each card; and what is known about the end of each page (seeds.rs)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) seeds: *mut u32,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) tails: *mut crate::seeds::Tail,
    /// and how many objects begin in it
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) counts: *mut u16,
    /// Room for pages that marking looks into (visits.rs). No part of the program's heap: that may be locked at any moment, and whoever fills this has the lock
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) looks: *mut u8,
    /// Pages in a row that were noted since the hands of the host went on
    pub(crate) noting: (u32, u32),
    /// The heap is too small for seeds
    pub(crate) small: bool,
    /// Marking in steps comes to its end: nothing is young, whatever the regions say
    pub(crate) ending: bool,
    /// Is there a region with `cold` or `warm`? Cycles in steps since the last one that looked at everything, and what lived then
    pub(crate) masks: bool,
    pub row: u32,
    pub whole: usize,
    /// When that was, and how long it took with all its steps
    pub whole_at: u64,
    pub whole_ns: u64,
    /// When it is due again though hardly anything is new (steps.rs, `looked`), and in how many times as long as it takes
    pub again: u64, pub rare: u32,
    /// For tests: when pages were packed the last time
    pub chill: u64,
    full: bool,
    pub(crate) bump: u32,
    pub(crate) limit: u32,
    cur: u32, // region being filled with new objects
    pub(crate) old_cur: u32, // region being filled with survivors
    pub(crate) pin_cur: u32,
    pub gc_request: bool,
    pub young_bytes: u32,
    pub young_limit: u32,
    /// How much of that there is before a small cycle comes, of 256 parts: less while most of what is new stays, because all of it has to be moved, and that takes
    /// as long as there is of it. It costs no more in all: whoever stays moves once
    pub share: u32,
    pub live_after_full: usize,
    /// What was in use when marking in steps and sweeping were over: more than what lives, because small holes are not given to anybody
    pub stuck: usize,
    pub since_full: usize,
    pub gcs: u32,
    pub full_gcs: u32,
    pub gc_ns: u64,
    pub max_pause_ns: u64,
    pub promoted: u64,
    pub total_alloc: u64,
    /// how many full collections there had been when somebody asked for one because there is not enough room for what he wants
    pub asked: Option<u32>,
    /// and when somebody wants to go through all objects (natives/dump.rs)
    pub looked: Option<u32>,
    /// what was refused last, and where the next object would have been: whoever asks the same again before anything was made is only repeating himself
    denied: (u32, u32, u32, u64),
    /// `total_alloc` when room was made for a very big array the last time (`clear_first`)
    cleared: u64,
    /// When all of it was looked at the last time, and how long everybody waited at the end of that. Somebody wants it again: 1: soon, 2: now, 3: all of it now, and what lives moves
    /// together. Bytes of pictures there were when they asked for that (fw/graphics.rs), and for a small cycle
    pub full_at: u64, pub full_ns: u64, pub want: u8, pub pixels: (usize, usize),
    /// While somebody waits for a cycle as many have come again: there is no time for steps.
    pub flood: bool,
    pub referent_off: u32,
    pub str_count_off: u32,
    pub str_data_off: u32,
    pub filler: u32,  // class id of the filler array
    pub filler4: u32, // class id of the 4-byte filler
    pub mark_stack: Vec<Ref>,
    pub found_refs: Vec<Ref>,
    /// Where old objects have references to young ones: a minor cycle repairs these and does not look at their cards again.
    slots: Vec<Ref>,
    /// Marking in steps, and the places it leaves for survivors (steps.rs)
    pub steps: Steps,
    /// Regions that become empty one after the other (moves.rs). 1: somebody wants that, 2: this cycle is for it
    pub moves: crate::moves::Moves,
    pub pack: u8,
    pub peak_regions: usize,
    /// Debugging: fill freed regions with garbage and check every reference.
    pub check: bool,
    /// Objects are on their way to other places.
    pub moving: bool,
    pub scanning: Ref,
}

#[cfg(not(target_arch = "wasm32"))]
extern "C" {
    fn mmap(a: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn madvise(a: *mut u8, len: usize, adv: i32) -> i32;
}

/// Where objects begin: a bit for each four bytes of the heap
pub struct Starts(Vec<u64>);
impl Starts {
    pub fn has(&self, r: Ref) -> bool { r & 3 == 0 && self.0.get(r as usize >> 8).is_some_and(|w| w >> (r >> 2 & 63) & 1 != 0) }
    pub fn all(&self) -> impl Iterator<Item = Ref> + '_ { self.0.iter().enumerate().flat_map(|(k, w)| { let mut w = *w; std::iter::from_fn(move || { if w == 0 { return None; } let b = w.trailing_zeros(); w &= w - 1; Some((k as u32) << 8 | b << 2) }) }) }
}
impl Heap {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new() -> Heap {
        unsafe {
            // PROT_READ|WRITE, MAP_PRIVATE|ANON|NORESERVE: address space only
            let base = mmap(std::ptr::null_mut(), RESERVE, 3, 0x4022, -1, 0) as usize;
            let tables = (RESERVE >> CARD_SHIFT << 1) + (RESERVE >> 5) + Heap::TABLES;
            let cards = mmap(std::ptr::null_mut(), tables, 3, 0x4022, -1, 0);
            assert!(base as isize != -1 && cards as isize != -1, "cannot reserve the heap");
            madvise(base as *mut u8, RESERVE, 15); // no transparent huge pages
            madvise(cards, tables, 15);
            let mut h = Heap::empty(base, cards, cards.add(RESERVE >> CARD_SHIFT));
            h.marks = cards.add(RESERVE >> CARD_SHIFT << 1) as *mut u32;
            h.seeds = h.marks.add(RESERVE >> 7);
            h.tails = h.seeds.add(RESERVE >> CARD_SHIFT) as *mut crate::seeds::Tail;
            h.counts = h.tails.add(RESERVE >> crate::seeds::PSHIFT) as *mut u16;
            h.looks = h.counts.add(RESERVE >> crate::seeds::PSHIFT) as *mut u8;
            h.regions.push(NOREGION); // region 0 holds the null reference
            h
        }
    }
    #[cfg(target_arch = "wasm32")]
    pub fn new() -> Heap {
        // one byte per card for all 4 GiB: fresh pages that are only touched where the heap is
        let p = core::arch::wasm32::memory_grow(0, CARDS >> 16);
        assert!(p != usize::MAX, "out of wasm memory");
        Heap::empty(0, (p << 16) as *mut u8, ((p << 16) + CARDS / 2) as *mut u8)
    }
    /// What lies beside it: name, address, bytes
    #[cfg(all(feature = "trace", not(target_arch = "wasm32")))]
    pub fn beside(&self) -> Vec<(&'static str, usize, usize)> {
        let pages = RESERVE >> crate::seeds::PSHIFT;
        vec![("cards", self.cards as usize, RESERVE >> CARD_SHIFT), ("starts", self.starts as usize, RESERVE >> CARD_SHIFT), ("marks", self.marks as usize, RESERVE >> 5), ("seeds", self.seeds as usize, RESERVE >> 7),
            ("tails", self.tails as usize, pages * std::mem::size_of::<crate::seeds::Tail>()), ("counts", self.counts as usize, pages * 2), ("looks", self.looks as usize, crate::visits::KEPT * crate::seeds::LOOK)]
    }
    fn empty(base: usize, cards: *mut u8, starts: *mut u8) -> Heap {
        Heap {
            #[cfg(not(target_arch = "wasm32"))]
            marks: std::ptr::null_mut(),
            #[cfg(not(target_arch = "wasm32"))]
            seeds: std::ptr::null_mut(),
            #[cfg(not(target_arch = "wasm32"))]
            tails: std::ptr::null_mut(),
            #[cfg(not(target_arch = "wasm32"))]
            counts: std::ptr::null_mut(),
            #[cfg(not(target_arch = "wasm32"))]
            looks: std::ptr::null_mut(),
            noting: (0, 0), small: false, ending: false, masks: false, row: 0, whole: 0, whole_at: 0, whole_ns: 0, again: u64::MAX, rare: 0, chill: 0,
            tally: Tally::default(), base, cards, starts, full: false, regions: Vec::new(), layouts: crate::layouts::Layouts::new(), bump: 0, limit: 0, cur: 0, old_cur: 0, pin_cur: 0,
            gc_request: false, young_bytes: 0, young_limit: 1536 << 10, share: 128, live_after_full: 4 << 20, stuck: 0, since_full: 0,
            gcs: 0, full_gcs: 0, gc_ns: 0, max_pause_ns: 0, promoted: 0, total_alloc: 0, asked: None, looked: None, denied: (0, 0, 0, 0), cleared: 0,
            full_at: 0, full_ns: 0, want: 0, pixels: (0, 0), flood: false, referent_off: 0, str_count_off: 4, str_data_off: 12, filler: 0, filler4: 0,
            mark_stack: Vec::new(), found_refs: Vec::new(), slots: Vec::new(), steps: Steps::default(), moves: Default::default(), pack: 0, peak_regions: 0, check: false, moving: false, scanning: 0,
        }
    }

    // ---- raw access ----
    #[inline(always)]
    pub fn ptr(&self, r: Ref) -> *mut u8 { (self.base + r as usize) as *mut u8 }
    #[inline(always)]
    pub fn hdr(&self, r: Ref) -> u32 { unsafe { *(self.ptr(r) as *const u32) } }
    #[inline(always)]
    pub fn set_hdr(&self, r: Ref, v: u32) { unsafe { *(self.ptr(r) as *mut u32) = v } }
    #[inline(always)]
    pub fn class_of(&self, r: Ref) -> u32 { self.hdr(r) >> H_CLASS_SHIFT }
    #[inline(always)]
    pub fn r32(&self, r: Ref, off: u32) -> u32 { unsafe { (self.ptr(r).add(off as usize) as *const u32).read_unaligned() } }
    #[inline(always)]
    pub fn w32(&self, r: Ref, off: u32, v: u32) { unsafe { (self.ptr(r).add(off as usize) as *mut u32).write_unaligned(v) } }
    #[inline(always)]
    pub fn r64(&self, r: Ref, off: u32) -> u64 { unsafe { (self.ptr(r).add(off as usize) as *const u64).read_unaligned() } }
    #[inline(always)]
    pub fn w64(&self, r: Ref, off: u32, v: u64) { unsafe { (self.ptr(r).add(off as usize) as *mut u64).write_unaligned(v) } }
    #[inline(always)]
    pub fn r8(&self, r: Ref, off: u32) -> u8 { unsafe { *self.ptr(r).add(off as usize) } }
    #[inline(always)]
    pub fn w8(&self, r: Ref, off: u32, v: u8) { unsafe { *self.ptr(r).add(off as usize) = v } }
    #[inline(always)]
    pub fn r16(&self, r: Ref, off: u32) -> u16 { unsafe { (self.ptr(r).add(off as usize) as *const u16).read_unaligned() } }
    #[inline(always)]
    pub fn w16(&self, r: Ref, off: u32, v: u16) { unsafe { (self.ptr(r).add(off as usize) as *mut u16).write_unaligned(v) } }
    /// Store a reference into an object: the write barrier marks its card.
    #[inline(always)]
    pub fn wref(&self, r: Ref, off: u32, v: Ref) {
        self.w32(r, off, v);
        self.dirty(r);
    }
    #[inline(always)]
    pub fn dirty(&self, r: Ref) { unsafe { *self.cards.add((r >> CARD_SHIFT) as usize) = 1 } }
    #[inline(always)]
    pub fn len(&self, r: Ref) -> u32 { self.r32(r, 4) }
    #[inline(always)]
    pub fn aget(&self, r: Ref, i: u32) -> Ref { self.r32(r, 8 + i * 4) }
    #[inline(always)]
    pub fn aset(&self, r: Ref, i: u32, v: Ref) { self.w32(r, 8 + i * 4, v); self.dirty(if self.len(r) > LONG { r + 8 + i * 4 + CARD } else { r }); }
    /// The same if nobody knows whether r is an array
    #[inline]
    pub fn wany(&self, r: Ref, off: u32, v: Ref) { if off >= 8 && self.layouts[self.class_of(r) as usize].kind == K_ARR { self.aset(r, (off - 8) / 4, v) } else { self.wref(r, off, v) } }
    /// n elements of this array were written, from the one with the number i on.
    pub fn wrote(&self, r: Ref, i: u32, n: u32) {
        if n == 0 { return; }
        if self.len(r) <= LONG { return self.dirty(r); }
        for c in (r + 8 + i * 4 + CARD) >> CARD_SHIFT..=(r + 4 + (i + n) * 4 + CARD) >> CARD_SHIFT { unsafe { *self.cards.add(c as usize) = 1; } }
    }
    #[inline]
    pub fn bytes(&self, r: Ref) -> &'static mut [u8] {
        let n = (self.len(r) as usize) << self.layouts[self.class_of(r) as usize].shift;
        unsafe { std::slice::from_raw_parts_mut(self.ptr(r).add(8), n) }
    }

    /// Object size without the trailing hash word.
    #[inline(always)]
    pub fn base_size(&self, r: Ref, class: u32) -> u32 {
        let l = unsafe { self.layouts.get_unchecked(class as usize) };
        match l.kind {
            K_OBJ | K_REF => l.size,
            K_STR => {
                let c = self.r32(r, self.str_count_off);
                (self.str_data_off + ((c >> 1) << (c & 1)) + 3) & !3
            }
            _ => (8 + (self.len(r) << l.shift) + 3) & !3,
        }
    }
    #[inline(always)]
    pub fn full_size(&self, r: Ref) -> u32 {
        let h = self.hdr(r);
        self.base_size(r, h >> H_CLASS_SHIFT) + if h & H_HASHED != 0 { 4 } else { 0 }
    }

    // ---- regions ----
    #[cfg(not(target_arch = "wasm32"))]
    fn map_run(&mut self, n: u32) -> u32 {
        let i = self.regions.len() as u32;
        if (i + n) as usize * RSIZE as usize > RESERVE { panic!("java heap exhausted"); }
        for _ in 0..n { self.regions.push(Region { kind: R_FREE, clean: true, ..NOREGION }); }
        i
    }
    #[cfg(target_arch = "wasm32")]
    fn map_run(&mut self, n: u32) -> u32 {
        // grow in steps so that small programs stay small
        let step = n.max(4);
        let i = core::arch::wasm32::memory_grow(0, step as usize);
        if i == usize::MAX { panic!("out of wasm memory"); }
        let i = i as u32;
        while (self.regions.len() as u32) < i { self.regions.push(NOREGION); }
        for _ in 0..step { self.regions.push(Region { kind: R_FREE, clean: true, ..NOREGION }); }
        i
    }
    fn take_run(&mut self, n: u32) -> u32 {
        let mut run = 0;
        let mut found = u32::MAX;
        // rather one that takes memory already than one that was given back
        if n == 1 { if let Some(i) = self.regions.iter().position(|r| r.kind == R_FREE && !r.clean) { found = i as u32; } }
        for i in 0..if found == u32::MAX { self.regions.len() } else { 0 } {
            if self.regions[i].kind == R_FREE { run += 1; if run == n { found = i as u32 + 1 - n; break; } } else { run = 0; }
        }
        if found == u32::MAX { found = self.map_run(n); }
        for i in found..found + n {
            if !self.regions[i as usize].clean {
                unsafe { std::ptr::write_bytes(self.ptr(i << RSHIFT), 0, RSIZE as usize) }
            }
            self.regions[i as usize].clean = false;
        }
        found
    }
    fn new_region(&mut self, kind: u8) -> u32 {
        let i = self.take_run(1);
        let r = &mut self.regions[i as usize];
        r.kind = kind; r.top = 0; r.live = 0; r.gone = 0; r.evac = false; r.pinned = false; r.young = kind == R_YOUNG; r.cold = 0; r.warm = 0;
        stays(i, false);
        self.unnote(i);
        i
    }
    pub(crate) fn unnote(&mut self, i: u32) { unsafe { std::ptr::write_bytes(self.starts.add((i << RSHIFT >> CARD_SHIFT) as usize), 0, (RSIZE >> CARD_SHIFT) as usize) } }
    /// An object starts here. They come in the order of their addresses.
    #[inline(always)]
    pub(crate) fn note(&self, r: Ref) { unsafe { let s = self.starts.add((r >> CARD_SHIFT) as usize); if *s == 0 { *s = ((r & ((1 << CARD_SHIFT) - 1)) >> 2) as u8 + 1; } } }
    /// The same in the middle of a region: there may be one behind it in this card already.
    #[inline(always)]
    pub(crate) fn note_low(&self, r: Ref) { unsafe { let s = self.starts.add((r >> CARD_SHIFT) as usize); let k = ((r & ((1 << CARD_SHIFT) - 1)) >> 2) as u8 + 1; if *s == 0 || *s > k { *s = k; } } }
    pub(crate) fn free_region(&mut self, i: u32) {
        if cfg!(feature = "trace") && self.check { unsafe { std::ptr::write_bytes(self.ptr(i << RSHIFT), 0xdd, RSIZE as usize); } }
        self.regions[i as usize] = Region { kind: R_FREE, ..NOREGION };
        self.no_notes(i);
    }
    /// The pages of a free region go back at once.
    pub(crate) fn give_back(&mut self, i: u32) {
        #[cfg(not(target_arch = "wasm32"))]
        unsafe { madvise(self.ptr(i << RSHIFT), RSIZE as usize, 4); }
        self.regions[i as usize].clean = true;
    }
    /// Give the pages of free regions back, keeping a few for the next burst.
    pub fn trim(&mut self, keep: usize) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut k = 0;
            let mut i = 0;
            while i < self.regions.len() {
                if self.regions[i].kind == R_FREE && !self.regions[i].clean {
                    if k < keep { k += 1; i += 1; continue; }
                    let s = i;
                    while i < self.regions.len() && self.regions[i].kind == R_FREE && !self.regions[i].clean {
                        self.regions[i].clean = true;
                        i += 1;
                    }
                    unsafe { madvise(self.ptr((s as u32) << RSHIFT), (i - s) * RSIZE as usize, 4); }
                } else { i += 1; }
            }
        }
        let _ = keep;
    }

    // ---- allocation ----
    pub fn scarce(&self, more: usize) -> bool { self.used_regions() * RSIZE as usize + more > MOST }
    /// Far too much, and still nobody has noticed
    pub fn brim(&self) -> bool { self.used_regions() * RSIZE as usize > MOST + (128 << 20) }
    /// Is there room for an array of n elements? Small ones are not asked about: a heap that they fill is found out by the collector (`Vm::collect`).
    #[inline]
    pub fn fits(&self, class: u32, n: u32) -> bool { let b = (n as usize) << self.layouts[class as usize].shift; b <= RSIZE as usize || !self.scarce(b) }
    /// Is it so big that the collector may have to come first?
    #[inline]
    pub fn huge(&self, class: u32, n: u32) -> bool { (n as usize) << self.layouts[class as usize].shift >= HUGE }
    /// A very big one, and as much garbage may lie around as was made since the last time: an app that makes one text of 20 MB out of the other would have three of
    /// them before the collector's steps have found the first. All at once takes a few milliseconds if there is not much beside such arrays, less than to fill one.
    fn clear_first(&mut self, b: usize) -> bool {
        const QUICK: usize = 6 << 20;
        if b < HUGE || self.total_alloc - self.cleared < b as u64 { return false; }
        let used = self.used_regions() * RSIZE as usize;
        if used + b < self.live_after_full + self.live_after_full / 2 + (12 << 20) || self.small_regions() * RSIZE as usize > QUICK { return false; }
        (self.cleared, self.want, self.gc_request) = (self.total_alloc, 3, true);
        true
    }
    pub fn room(&mut self, class: u32, n: u32) -> Room {
        if self.clear_first((n as usize) << self.layouts[class as usize].shift) { return Room::Later; }
        if self.fits(class, n) { self.asked = None; return Room::Yes; }
        // no collection makes that much room, or there was one and it was not enough
        if (n as usize) << self.layouts[class as usize].shift > MOST { return Room::No; }
        let now = (class, n, self.bump, self.total_alloc);
        if self.denied == now || self.asked.is_some_and(|k| self.full_gcs > k) { (self.asked, self.denied) = (None, now); return Room::No; }
        (self.want, self.gc_request, self.asked) = (3, true, Some(self.full_gcs));
        Room::Later
    }
    /// Zeroed memory for an object of `size` bytes, header not yet written.
    #[inline(always)]
    pub fn alloc(&mut self, size: u32) -> Ref {
        let size = (size + 3) & !3;
        let p = self.bump;
        if size <= self.limit - p {
            self.bump = p + size;
            return p;
        }
        self.alloc_slow(size)
    }
    #[cold]
    #[inline(never)]
    fn alloc_slow(&mut self, size: u32) -> Ref {
        if size > LARGE {
            let n = (size + RSIZE - 1) >> RSHIFT;
            let i = self.take_run(n);
            for k in 0..n {
                let r = &mut self.regions[(i + k) as usize];
                r.kind = if k == 0 { R_LARGE } else { R_LCONT };
                r.young = true; r.evac = false; r.live = 0;
                r.top = if k == 0 { size } else { 0 };
                stays(i + k, true);
            }
            self.account(size);
            return i << RSHIFT;
        }
        self.close();
        let i = self.new_region(R_YOUNG);
        self.cur = i;
        self.bump = (i << RSHIFT) + size;
        self.limit = (i << RSHIFT) + RSIZE;
        self.account(RSIZE);
        i << RSHIFT
    }
    fn account(&mut self, n: u32) {
        self.young_bytes = self.young_bytes.saturating_add(n);
        self.total_alloc += n as u64;
        let used = self.used_regions();
        if used > self.peak_regions { self.peak_regions = used; }
        if self.young_bytes > self.enough(self.young_limit) { self.gc_request = true; }
    }
    pub fn enough(&self, limit: u32) -> u32 { if self.check { return limit; } (limit as u64 * self.share as u64 >> 8) as u32 }
    /// A small cycle has taken so many ns, `new` bytes were new, and so many of them moved.
    pub fn learn(&mut self, took: u64, new: u32, moved: u64) {
        // one that came early, for another reason, says nothing
        if new < self.enough(self.young_limit) / 2 { return; }
        if took > 2_500_000 && moved > 256 << 10 { self.share = (self.share as u64 * 2_000_000 / took).max(48) as u32; } else if took < 1_500_000 { self.share = (self.share + self.share / 4).min(256); }
    }
    /// It rests: nobody knows what comes next.
    pub fn calm(&mut self) { self.share = self.share.min(128); }
    fn close(&mut self) {
        if self.cur != 0 {
            self.regions[self.cur as usize].top = self.bump - (self.cur << RSHIFT);
            self.cur = 0;
            self.bump = 0;
            self.limit = 0;
        }
    }
    #[inline(always)]
    pub fn new_obj(&mut self, class: u32) -> Ref {
        let size = unsafe { self.layouts.get_unchecked(class as usize).size };
        let r = self.alloc(size);
        self.set_hdr(r, class << H_CLASS_SHIFT);
        r
    }
    pub fn new_arr(&mut self, class: u32, n: u32) -> Ref {
        let l = self.layouts[class as usize];
        // (`alloc` takes what is left of the region if that is enough, but a long one with references has to have its own: its cards)
        let r = if l.kind == K_ARR && n > LONG { self.alloc_slow(8 + (n << l.shift)) } else { self.alloc(8 + (n << l.shift)) };
        self.set_hdr(r, class << H_CLASS_SHIFT);
        self.w32(r, 4, n);
        r
    }
    /// An array that never moves, for direct buffers.
    pub fn new_pinned(&mut self, class: u32, n: u32) -> Ref {
        let l = self.layouts[class as usize];
        let size = (8 + (n << l.shift) + 3) & !3;
        let r = if size > LARGE { self.alloc_slow(size) } else {
            if self.pin_cur == 0 || self.regions[self.pin_cur as usize].top + size > RSIZE || !self.regions[self.pin_cur as usize].pinned {
                self.pin_cur = self.new_region(R_YOUNG);
                self.regions[self.pin_cur as usize].pinned = true;
                stays(self.pin_cur, true);
                self.account(RSIZE);
            }
            let g = &mut self.regions[self.pin_cur as usize];
            let a = (self.pin_cur << RSHIFT) + g.top;
            g.top += size;
            self.note(a);
            a
        };
        self.set_hdr(r, class << H_CLASS_SHIFT);
        self.w32(r, 4, n);
        r
    }
    /// What would be in use if there was no garbage, as far as a cycle in steps can do that
    pub fn least(&self) -> usize { self.live_after_full.max(self.stuck) }
    /// Those with objects of usual size, not those that one big one has for itself
    pub fn small_regions(&self) -> usize { self.regions.iter().filter(|r| matches!(r.kind, R_YOUNG | R_OLD)).count() }
    pub fn used_regions(&self) -> usize { self.regions.iter().filter(|r| r.kind >= R_YOUNG).count() }
    pub fn used_bytes(&self) -> usize {
        self.regions.iter().map(|r| match r.kind { R_YOUNG | R_OLD | R_LARGE => r.top as usize, _ => 0 }).sum::<usize>()
            + if self.cur != 0 { (self.bump - (self.cur << RSHIFT)) as usize } else { 0 }
    }

    // ---- marks ----
    #[cfg(not(target_arch = "wasm32"))]
    #[inline(always)]
    pub(crate) fn marked(&self, r: Ref) -> bool { unsafe { *self.marks.add((r >> 7) as usize) >> (r >> 2 & 31) & 1 != 0 } }
    #[cfg(not(target_arch = "wasm32"))]
    #[inline(always)]
    pub(crate) fn set_mark(&self, r: Ref) { unsafe { *self.marks.add((r >> 7) as usize) |= 1 << (r >> 2 & 31) } }
    #[cfg(not(target_arch = "wasm32"))]
    #[inline(always)]
    fn unmark(&self, _: Ref) {}
    /// The first live object from the object at o on, or `end`
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn next_live(&self, o: Ref, end: Ref) -> Ref {
        let mut i = o >> 2;
        while i < end >> 2 {
            let w = unsafe { *self.marks.add(i as usize / 32) } >> (i & 31);
            if w != 0 { return end.min((i + w.trailing_zeros()) << 2); }
            i = (i | 31) + 1;
        }
        end
    }
    #[cfg(target_arch = "wasm32")]
    #[inline(always)]
    pub(crate) fn marked(&self, r: Ref) -> bool { self.hdr(r) & H_MARK != 0 }
    #[cfg(target_arch = "wasm32")]
    #[inline(always)]
    pub(crate) fn set_mark(&self, r: Ref) { self.set_hdr(r, self.hdr(r) | H_MARK) }
    #[cfg(target_arch = "wasm32")]
    #[inline(always)]
    fn unmark(&self, r: Ref) { self.set_hdr(r, self.hdr(r) & !H_MARK) }
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn next_live(&self, mut o: Ref, end: Ref) -> Ref { while o < end && !self.marked(o) { o += self.full_size(o); } o }
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn drop_marks(&mut self) { self.drop_table(self.marks, 5); }
    /// A bit for each word of the heap (5), or a word for each card (7): all of them go.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn drop_table(&mut self, t: *mut u32, k: u32) { unsafe { madvise(t as *mut u8, (self.regions.len() << (RSHIFT - k)).next_multiple_of(4096), 4); } }
    /// Nothing is looked into any more.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn no_looks(&mut self) { if self.steps.visits.done != 0 { unsafe { madvise(self.looks, (crate::visits::KEPT * crate::seeds::LOOK).next_multiple_of(4096), 4); } } }
    /// All marks go; what they took after a full cycle is given back.
    #[cfg(not(target_arch = "wasm32"))]
    fn unmark_all(&mut self) {
        let one = RSIZE as usize >> 7; // words for a region
        if self.full { self.drop_marks(); return; }
        // while marking goes on in steps, what survived counts as marked
        let on = self.steps.phase == Phase::Mark;
        for (i, r) in self.regions.iter().enumerate() { if r.young && (!on || r.evac) { unsafe { std::ptr::write_bytes(self.marks.add(i * one), 0, one); } } }
    }
    #[cfg(target_arch = "wasm32")]
    fn unmark_all(&mut self) {}

    // ---- collector ----
    #[inline(always)]
    pub(crate) fn is_from(&self, r: Ref) -> bool { self.regions[(r >> RSHIFT) as usize].young }

    /// Mark one object if it belongs to the set being collected.
    #[inline]
    pub fn mark(&mut self, r: Ref) {
        if cfg!(feature = "trace") && self.check && r != 0 { self.sane(r); }
        if r == 0 || !self.is_from(r) || self.lives(r) { return; }
        self.set_mark(r);
        self.mark_stack.push(r);
    }
    pub fn is_live(&self, r: Ref) -> bool { r == 0 || !self.is_from(r) || self.lives(r) }

    /// No object can be there.
    pub fn odd(&self, r: Ref) -> bool {
        let i = (r >> RSHIFT) as usize;
        r & 3 != 0 || i >= self.regions.len() || matches!(self.regions[i].kind, R_FREE | R_LCONT) || self.hdr(r) >> H_CLASS_SHIFT == 0 || (self.hdr(r) >> H_CLASS_SHIFT) as usize >= self.layouts.len()
    }
    #[cold]
    #[inline(never)]
    fn sane(&self, r: Ref) {
        let i = (r >> RSHIFT) as usize;
        if self.odd(r) { let s = self.scanning; panic!("bad reference {r:#x} (region kind {}, header {:#x}) found in object {s:#x} of class {}", self.regions.get(i).map_or(99, |r| r.kind), if i < self.regions.len() { self.hdr(r) } else { 0 }, if s != 0 { self.class_of(s) as i64 } else { -1 }); }
    }
    pub fn place(&self, o: Ref, v: Ref) -> String { let f = |r: Ref| { let g = self.regions[(r >> RSHIFT) as usize]; format!("(kind {} raw {} live {} top {} mark {} header {:#x})", g.kind, g.raw, g.live, g.top, self.marked(r), self.hdr(r)) }; format!("{} {} {:?}", f(o), f(v), self.steps.phase) }
    /// Check that every reference in the heap leads to the start of an object. Tests do this after each collection, so it has to be quick.
    pub fn verify(&mut self) -> (Starts, Vec<(Ref, u32, Ref)>) {
        self.close();
        let mut ok = Starts(vec![0; self.regions.len() << (RSHIFT - 8)]);
        for i in 0..self.regions.len() as u32 { if matches!(self.regions[i as usize].kind, R_YOUNG | R_OLD | R_LARGE) { self.walk(i, |_, o| ok.0[o as usize >> 8] |= 1 << (o >> 2 & 63)); } }
        let mut bad = vec![];
        for o in ok.all() {
            let l = self.layouts[self.class_of(o) as usize];
            match l.kind {
                K_PRIM | K_STR => {}
                K_ARR => for i in 0..self.len(o) { let v = self.aget(o, i); if v != 0 && !ok.has(v) { bad.push((o, i, v)); } },
                k => { for i in 0..l.nrefs as usize { let off = unsafe { *l.refs.add(i) } as u32; let v = self.r32(o, off); if v != 0 && !ok.has(v) { bad.push((o, off, v)); } } if k == K_REF { let v = self.r32(o, self.referent_off); if v != 0 && !ok.has(v) { bad.push((o, self.referent_off, v)); } } }
            }
        }
        (ok, bad)
    }
    /// Something in the heap refers to v. HOW: one of the numbers below.
    #[inline(always)]
    pub(crate) fn see<const HOW: u8>(&mut self, slot: Ref, v: Ref) {
        if cfg!(feature = "trace") && self.check && v != 0 { self.sane(v); }
        if v == 0 { return; }
        if !self.is_from(v) { if HOW == FIND { self.point(slot, v); } else if HOW >= BLACK && !self.lives(v) { self.grey(v); } return; }
        if HOW == OLDER { return; }
        if HOW != ANY { self.slots.push(slot); }
        if !self.lives(v) { self.set_mark(v); self.mark_stack.push(v); }
    }
    /// The Reference r has the referent v.
    #[inline]
    pub(crate) fn see_weak<const HOW: u8>(&mut self, r: Ref, v: Ref) {
        if v == 0 { return; }
        if !self.is_from(v) { if HOW == FIND { self.point(r + self.referent_off, v); } else if HOW >= BLACK && !self.lives(v) { self.steps.refs.push(r); } return; }
        if HOW == OLDER { return; }
        if HOW != ANY { self.slots.push(r + self.referent_off); }
        if !self.lives(v) { self.found_refs.push(r); }
    }
    #[inline]
    pub(crate) fn scan<const HOW: u8>(&mut self, r: Ref, l: Layout) {
        if cfg!(feature = "trace") { self.scanning = r; }
        match l.kind {
            K_PRIM | K_STR => {}
            K_ARR => self.scan_part::<HOW>(r, 0, self.len(r)),
            k => {
                for i in 0..l.nrefs as usize {
                    let s = r + unsafe { *l.refs.add(i) } as u32;
                    let v = self.r32(s, 0);
                    self.see::<HOW>(s, v);
                }
                if k == K_REF { let v = self.r32(r, self.referent_off); self.see_weak::<HOW>(r, v); }
            }
        }
    }
    #[inline]
    pub(crate) fn scan_part<const HOW: u8>(&mut self, r: Ref, from: u32, to: u32) { for i in from..to { let s = r + 8 + i * 4; let v = self.r32(s, 0); self.see::<HOW>(s, v); } }
    /// A reference that is stored while a cycle is at work, after the cards have been looked at
    pub fn wlate(&mut self, r: Ref, off: u32, v: Ref) {
        self.wref(r, off, v);
        self.slots.push(r + off);
        // (what is new tells it where it survives: here is somebody else soon, and what he has is none of ours)
        if self.moves.on && !self.is_from(r) { self.point(r + off, v); }
        if v != 0 && self.steps.phase == Phase::Mark && !self.is_from(v) && !self.lives(v) { self.grey(v); }
    }
    pub fn drain(&mut self) {
        // whoever is next is fetched while the ones before it are looked at: most objects are not in the cache
        let (mut ahead, mut i, mut n) = ([0; AHEAD], 0, 0);
        loop {
            let next = self.mark_stack.pop().unwrap_or(0);
            if next != 0 { fetch(self.ptr(next)); n += 1; } else if n == 0 { return; }
            let r = std::mem::replace(&mut ahead[i], next);
            i = (i + 1) % AHEAD;
            if r == 0 { continue; }
            n -= 1;
            let l = self.layouts[self.class_of(r) as usize];
            let sz = self.full_size(r);
            self.regions[(r >> RSHIFT) as usize].live += sz;
            if self.special(r) { let n = if l.kind == K_ARR { self.len(r) } else { 0 }; self.scan_pages::<ANY>(r, l, 0, n); } else { self.scan::<ANY>(r, l); }
        }
    }
    /// Start a cycle. A full cycle treats every region as young.
    pub fn begin(&mut self, full: bool) {
        self.close();
        self.full = full;
        self.found_refs.clear();
        self.slots.clear();
        if full { self.leave_steps(); self.warm_all(); }
        for r in self.regions.iter_mut() {
            if full || r.young { r.live = 0; }
            r.evac = false;
            if full && matches!(r.kind, R_OLD | R_LARGE | R_LCONT) { r.young = true; }
        }
        if full { self.old_cur = 0; }
    }
    /// Visit old objects that were written to since the last cycle.
    pub fn scan_cards(&mut self) {
        let (on, find) = (self.steps.phase == Phase::Mark, self.moves.on);
        for i in 0..self.regions.len() as u32 {
            let r = self.regions[i as usize];
            if r.young || !(r.kind == R_OLD || r.kind == R_LARGE) || !self.region_dirty(i, r.top) { continue; }
            let one = |h: &mut Heap, o, l| if find { h.scan::<FIND>(o, l) } else if on && h.lives(o) { h.scan::<BLACK>(o, l) } else if !r.raw || h.lives(o) { h.scan::<CARD_>(o, l) };
            if r.kind == R_LARGE {
                let o = i << RSHIFT;
                let first = o >> CARD_SHIFT;
                if unsafe { *self.cards.add(first as usize) } != 0 { let l = self.layouts[self.class_of(o) as usize]; one(self, o, l); continue; }
                // only some elements (`LONG`). The last card may be the first one of somebody else
                let n = if self.layouts[self.class_of(o) as usize].kind == K_ARR { self.len(o) } else { continue };
                for c in first + 1..=(o + 4 + n * 4 + CARD) >> CARD_SHIFT {
                    if unsafe { *self.cards.add(c as usize) } == 0 { continue; }
                    let (from, to) = ((((c - 1) << CARD_SHIFT).max(o + 8) - o - 8) / 4, (((c << CARD_SHIFT) - o - 8) / 4).min(n));
                    if find { self.scan_part::<FIND>(o, from, to) } else if on && self.lives(o) { self.scan_part::<BLACK>(o, from, to) } else if !r.raw || self.lives(o) { self.scan_part::<CARD_>(o, from, to) }
                }
            } else { self.dirty_objects(i, r.top, one); }
        }
    }
    /// The objects of an old region that start in cards that were written to
    #[inline]
    fn dirty_objects(&mut self, i: u32, top: u32, mut f: impl FnMut(&mut Heap, Ref, Layout)) {
        let end = (i << RSHIFT) + top;
        let first = i << RSHIFT >> CARD_SHIFT;
        let n = (top + (1 << CARD_SHIFT) - 1) >> CARD_SHIFT;
        let (mut list, mut k) = ([0u8; (RSIZE >> CARD_SHIFT) as usize], 0);
        for c in 0..n { list[k] = c as u8; k += unsafe { *self.cards.add((first + c) as usize) != 0 && *self.starts.add((first + c) as usize) != 0 } as usize; }
        for j in 0..k {
            if j + 2 < k { let p = self.ptr((first + list[j + 2] as u32) << CARD_SHIFT); for q in 0..4 { fetch(unsafe { p.add(q * 128) }); } }
            let c = first + list[j] as u32;
            let mut o = (c << CARD_SHIFT) + (unsafe { *self.starts.add(c as usize) } as u32 - 1) * 4;
            let stop = ((c + 1) << CARD_SHIFT).min(end);
            while o < stop {
                let l = self.layouts[self.class_of(o) as usize];
                let sz = self.full_size(o);
                f(self, o, l);
                o += sz;
            }
        }
    }
    fn region_dirty(&self, i: u32, top: u32) -> bool {
        let c = (i << RSHIFT >> CARD_SHIFT) as usize;
        let n = if top > RSIZE || self.regions[i as usize].kind == R_LARGE { (top + CARD).div_ceil(CARD) } else { RSIZE >> CARD_SHIFT } as usize;
        unsafe { std::slice::from_raw_parts(self.cards.add(c), n).chunks(64).any(|b| b.iter().fold(0, |a, b| a | b) != 0) }
    }
    #[inline]
    fn walk(&mut self, i: u32, mut f: impl FnMut(&mut Heap, Ref)) {
        let r = self.regions[i as usize];
        let start = i << RSHIFT;
        if r.kind == R_LARGE { f(self, start); return; }
        let end = start + r.top;
        let mut o = start;
        while o < end {
            let sz = self.full_size(o);
            if !r.raw || self.lives(o) { f(self, o); }
            o += sz;
        }
    }
    /// New address of an object after `evacuate`.
    #[inline(always)]
    pub fn fwd(&self, r: Ref) -> Ref {
        if r == 0 { return 0; }
        if unsafe { self.regions.get_unchecked((r >> RSHIFT) as usize).evac } {
            let h = self.hdr(r);
            debug_assert!(h & H_FWD != 0);
            return h & !1;
        }
        r
    }
    pub(crate) fn to_space(&mut self, size: u32) -> Ref {
        if size <= SMALL { let r = self.in_hole(size); if r != 0 { return r; } }
        if self.old_cur != 0 {
            let r = &mut self.regions[self.old_cur as usize];
            if r.top + size <= RSIZE {
                let a = (self.old_cur << RSHIFT) + r.top;
                r.top += size;
                self.note(a);
                return a;
            }
        }
        let i = self.new_region(R_OLD);
        self.old_cur = i;
        self.regions[i as usize].top = size;
        self.note(i << RSHIFT);
        i << RSHIFT
    }
    /// Copy live objects out of sparse regions, then fix every reference.
    /// `roots` must call its argument for each root slot.
    pub fn evacuate(&mut self, roots: &mut dyn FnMut(&mut Heap, &mut dyn FnMut(&Heap, &mut Ref))) {
        let n = self.regions.len() as u32;
        let on = self.steps.phase == Phase::Mark;
        // the region receiving survivors of minor cycles keeps its old contents
        let mut from = if self.old_cur != 0 { (self.old_cur << RSHIFT) + self.regions[self.old_cur as usize].top } else { 0 };
        let mut evac = Vec::new();
        let mut keep = Vec::new();
        for i in 0..n {
            let r = self.regions[i as usize];
            if !r.young { continue; }
            match r.kind {
                R_YOUNG | R_OLD => {
                    if r.live == 0 { self.free_region(i); }
                    else if r.live < RSIZE / 4 * 3 && !r.pinned { self.regions[i as usize].evac = true; evac.push(i); }
                    else { keep.push(i); }
                }
                R_LARGE => {
                    if r.live == 0 {
                        let cnt = (r.top + RSIZE - 1) >> RSHIFT;
                        for k in i..i + cnt { self.free_region(k); }
                    } else { keep.push(i); }
                }
                _ => {}
            }
        }
        let mut fresh = Vec::new();
        for &i in &evac {
            let start = i << RSHIFT;
            let end = start + self.regions[i as usize].top;
            let mut o = self.next_live(start, end);
            while o < end {
                let h = self.hdr(o);
                let sz = self.base_size(o, h >> H_CLASS_SHIFT) + if h & H_HASHED != 0 { 4 } else { 0 };
                let grow = h & (H_HASH | H_HASHED) == H_HASH;
                let prev = self.old_cur;
                let to = self.to_space(if grow { sz + 4 } else { sz });
                if self.old_cur != prev { if prev != 0 { fresh.push((from, (prev << RSHIFT) + self.regions[prev as usize].top)); } from = self.old_cur << RSHIFT; }
                if on { self.set_mark(to); self.regions[(to >> RSHIFT) as usize].live += sz + grow as u32 * 4; }
                self.carry(o, to, h, sz);
                o = self.next_live(o + sz, end);
            }
        }
        if self.old_cur != 0 { fresh.push((from, (self.old_cur << RSHIFT) + self.regions[self.old_cur as usize].top)); }
        self.end_holes(&mut fresh);
        self.peak_regions = self.peak_regions.max(self.used_regions());
        // fix references: roots, dirty old objects, everything that survived
        let mut seen = Vec::new();
        roots(self, &mut |h: &Heap, r: &mut Ref| { let n = h.fwd(*r); if n != *r { *r = n; } if on && n != 0 && !h.lives(n) { h.set_mark(n); seen.push(n); } });
        self.steps.stack.append(&mut seen);
        let mut slots = std::mem::take(&mut self.slots);
        for &s in &slots { let v = self.r32(s, 0); let n = self.fwd(v); if n != v { self.w32(s, 0, n); } }
        if slots.capacity() <= 1 << 14 { slots.clear(); self.slots = slots; }
        for &(s, e) in &fresh { if on { self.fix_range::<true>(s, e); } else { self.fix_range::<false>(s, e); } }
        for &i in &keep {
            let s = i << RSHIFT;
            let g = &mut self.regions[i as usize];
            g.gone = g.top - g.live;
            if self.regions[i as usize].kind == R_LARGE {
                self.unmark(s);
                self.tails(s, s + self.full_size(s));
                if on { self.fix::<true>(s); } else { self.fix::<false>(s); }
            } else if on { self.fix_sweep::<true>(s, s + self.regions[i as usize].top); } else { self.fix_sweep::<false>(s, s + self.regions[i as usize].top); }
        }
        self.unmark_all();
        if self.full { for i in 1..self.regions.len() as u32 { self.noted(i); } self.no_masks(); }
        for &i in &evac { self.free_region(i); }
        for i in 0..self.regions.len() {
            let r = &mut self.regions[i];
            r.young = false;
            if r.kind == R_YOUNG { r.kind = R_OLD; }
        }
        let used = (self.regions.len() << (RSHIFT - CARD_SHIFT)) + 1;
        unsafe { std::ptr::write_bytes(self.cards, 0, used); }
        self.young_bytes = 0;
        self.gc_request = false;
    }
    /// The object at o, with the header h and sz bytes, goes to another place. If somebody has asked for its hash it takes that along, and there is room for it.
    #[inline(always)]
    pub(crate) fn carry(&mut self, o: Ref, to: Ref, h: u32, sz: u32) {
        unsafe { std::ptr::copy_nonoverlapping(self.ptr(o), self.ptr(to), sz as usize); }
        if h & (H_HASH | H_HASHED) == H_HASH {
            self.w32(to, sz, addr_hash(o));
            self.set_hdr(to, h | H_HASHED);
        }
        self.promoted += sz as u64;
        self.set_hdr(o, to | H_FWD);
    }
    fn fix_range<const ON: bool>(&mut self, mut o: Ref, end: Ref) {
        while o < end {
            let sz = self.full_size(o);
            self.unmark(o);
            self.fix::<ON>(o);
            o += sz;
        }
    }
    /// n - 4 bytes of nothing: an array that nobody has, with its header. Nothing is written that is there already.
    pub(crate) fn fill(&mut self, o: Ref, n: u32) {
        let h = if n == 4 { self.filler4 } else { self.filler } << H_CLASS_SHIFT;
        if self.hdr(o) != h { self.set_hdr(o, h); }
        if n > 4 && self.len(o) != n - 8 { self.w32(o, 4, n - 8); }
    }
    /// The same for what lived until now, with zeros in there as far as `e`: garbage takes nearly as much memory as what lives when its page is packed, and zeros take
    /// next to nothing. What was a filler before has them already; the first word belongs to the list of holes.
    pub(crate) fn wipe(&mut self, o: Ref, n: u32, e: Ref) {
        let was = if self.hdr(o) == self.filler << H_CLASS_SHIFT { 8 + self.len(o) } else { 12 };
        self.fill(o, n);
        if was == n { return; }
        let mut a = o + was;
        // a whole page that is packed need not be unpacked for that, not even behind e
        while a < o + n {
            let next = ((a >> crate::seeds::PSHIFT) + 1) << crate::seeds::PSHIFT;
            if (a & 4095 != 0 || next > o + n || !self.blank(a >> crate::seeds::PSHIFT)) && a < e { let e = e.min(o + n).min(next); unsafe { std::ptr::write_bytes(self.ptr(a), 0, (e - a) as usize) } }
            a = next;
        }
    }
    /// Fix a region that stays in place and turn its dead objects into fillers.
    fn fix_sweep<const ON: bool>(&mut self, mut o: Ref, end: Ref) {
        self.unnote(o >> RSHIFT);
        while o < end {
            self.note(o);
            let live = self.next_live(o, end);
            if live > o {
                self.wipe(o, live - o, end);
                self.tails(o, live);
                o = live;
                continue;
            }
            self.unmark(o);
            self.fix::<ON>(o);
            let end = o + self.full_size(o);
            self.tails(o, end);
            o = end;
        }
    }
    /// Repair the references of an object. ON: it has just become old and counts as marked, so what it refers to has to be marked, too.
    #[inline]
    fn fix<const ON: bool>(&mut self, r: Ref) {
        let l = self.layouts[self.class_of(r) as usize];
        let (special, find) = (self.special(r), self.moves.on);
        let mut one = |h: &mut Heap, off: u32| {
            let v = h.r32(r, off);
            let n = h.fwd(v);
            if n != v { h.w32(r, off, n); }
            if special { h.seed_new(r + off, n); }
            if find { h.point(r + off, n); }
            if ON && n != 0 && !h.lives(n) { if off == h.referent_off && l.kind == K_REF { h.steps.refs.push(r); } else { h.grey(n); } }
        };
        match l.kind {
            K_PRIM | K_STR => {}
            K_ARR => for i in 0..self.len(r) { one(self, 8 + i * 4); },
            k => {
                for i in 0..l.nrefs as usize { one(self, unsafe { *l.refs.add(i) } as u32); }
                if k == K_REF { one(self, self.referent_off); }
            }
        }
    }
    pub fn identity_hash(&mut self, r: Ref) -> u32 {
        if r == 0 { return 0; }
        let h = self.hdr(r);
        if h & H_HASHED != 0 { return self.r32(r, self.base_size(r, h >> H_CLASS_SHIFT)); }
        if h & H_HASH == 0 { self.set_hdr(r, h | H_HASH); }
        addr_hash(r)
    }
}
// Who looks at the references of an object (Heap::see):
/// a cycle, for objects of the set being collected
const ANY: u8 = 0;
/// a minor cycle, for an old object: somebody has to repair the slot
const CARD_: u8 = 1;
/// the same, but the object is marked already by the marking in steps, which has to know what it refers to now
const BLACK: u8 = 2;
/// a step: young objects are not its business
pub(crate) const OLDER: u8 = 3;
/// a minor cycle, for an old object, while somebody wants to know who refers to some regions (moves.rs)
const FIND: u8 = 4;
/// Objects that `drain` has asked the memory for
pub(crate) const AHEAD: usize = 8;
#[inline(always)]
pub(crate) fn fetch(_p: *const u8) {
    #[cfg(target_arch = "x86_64")]
    unsafe { std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(_p as *const i8) }
}
#[inline]
fn addr_hash(r: Ref) -> u32 { ((r >> 2).wrapping_mul(0x9e37_79b1) >> 4) | 1 }
