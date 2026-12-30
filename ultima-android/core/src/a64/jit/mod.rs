//! Code of apps, translated into code of this machine while it runs.
//!
//! The interpreter counts how often it comes to a block. What comes often enough is translated
//! together with the blocks around it that have been seen (gen.rs) and runs from then on. Ways out
//! lead to `run` at first, which looks for the code at the other end and makes the jump direct.
//! Goals that only a register knows are found through a table.
//!
//! The memory for the code is there twice, once to write and once to execute; nobody may do both
//! in the same place. The host provides it. Without it, and in the browser, everything is
//! interpreted as before.
pub mod gen;
pub mod info;
pub mod vec;
pub mod x86;
#[cfg(test)]
pub(crate) mod test;
use super::cpu::*;
use super::trap::{self, Regs};
use gen::*;
use std::collections::HashMap;
use std::mem::offset_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Mutex, MutexGuard, TryLockError};
use x86::*;

/// Memory for code: `rw` and `rx` show the same bytes. `drop` takes the pages in a range of `rw` out of our memory
/// (they stay in `rx`), or, if `all`, their contents too.
#[derive(Clone, Copy)]
pub struct Space { pub rw: usize, pub rx: usize, pub len: usize, pub drop: fn(usize, usize, bool), /* faults of the processor's arithmetic reach us */ pub traps: bool }
/// How often a block has to be reached before it is worth translating, as long as there is little code
const OFTEN: u32 = 60;
/// With every so many bytes of code twice as often, `MOST` times at most: what comes now and then in a big app would fill the memory
/// and never pay for its translation. That costs about as much as it takes to interpret a block five hundred times.
const STEP: usize = 256 << 10;
const MOST: u32 = 3;
/// What the longest unit can take
const LONGEST: usize = 96 << 10;
/// When there is no room for that any more, so many bytes of code go at once: the oldest ones. What is still in use of them comes back soon.
const PART: usize = 384 << 10;
const COUNTS: usize = 1 << 14;
/// The first bytes of the space are for what every unit uses.
const FIXED: usize = 4096;

/// A piece of the program that is translated: where from, how far, where its code is, and where in `notes` the rest is, with how many bytes
struct Region { lo: u64, wide: u32, at: u32, len: u32, note: u32, notes: u16, careful: bool, /* right only as long as one thread runs at a time */ lone: bool, dead: bool }
impl Region { fn hi(&self) -> u64 { self.lo + self.wide as u64 } }
/// Numbers in as few bytes as they need
fn num(b: &mut Vec<u8>, mut v: u64) { while v > 127 { b.push(v as u8 | 128); v >>= 7; } b.push(v as u8); }
/// What is written down about a unit: which registers of the guest those of this machine hold, the ways out as distances
/// from one to the next, and the places where the code may stop, with the address of the guest, what the flags are, and which registers `Cpu` does
/// not know about if those are others than at the place before.
struct Notes<'a> { b: &'a [u8], p: usize }
impl Notes<'_> {
    fn num(&mut self) -> u64 { let (mut v, mut s) = (0u64, 0); loop { let x = self.b[self.p] as u64; self.p += 1; v |= (x & 127) << s; if x < 128 { return v; } s += 7; } }
}
const REGS: usize = HOSTS.len() + VHOSTS.len();
#[derive(Clone, Copy, Default, Debug)]
pub struct Stats { pub units: u64, pub ins: u64, pub bytes: u64, pub flushes: u64, pub gone: u64, pub trips: u64, pub looks: u64, pub ends: u64, pub stops: u64, pub links: u64, pub traps: u64, pub faults: u64, pub ns: u64, pub walked: u64, pub entries: u64, pub parts: u64, pub ago: u64 }
pub struct Jit {
    s: Space, /* bytes that the host has for us */ all_of: usize,
    /// The next unit goes to `top`, and there is nothing from there to `free`. When the space is full it goes on from the start, where the oldest
    /// ones are; `high` is as far as it has ever come.
    top: usize, free: usize, high: usize,
    st: Stubs,
    /// Goals: guest address and host address; open addressing. The second table is for code that handles numbers with care.
    tabs: [Tab; 2],
    /// The same for those that were looked for last, each at a place that its address says; for each thread of this computer that runs code
    near: Vec<[Vec<[u64; 2]>; 2]>,
    /// Tables that had become too small, for those who still look into them
    old: Vec<Vec<u64>>,
    /// How many places there are to count in, for each hand
    slots: usize,
    /// In the order in which they were made. The first `split` ones are from the last time around and lie behind `free`, the others in front of `top`.
    regions: Vec<Region>,
    split: usize,
    /// When old ones had to go the last time, and how many times twice as often is often because they have to go too often
    turned: Option<std::time::Instant>, press: u32,
    notes: Vec<u8>,
    has: (bool, bool, bool),
    traps: bool,
    /// How many pages of `rw` may be in memory although nobody writes to them
    touched: u32,
    pub often: u32,
    pub step: usize,
    /// Translate also what has not run yet (for tests).
    pub all: bool,
    /// Give registers to everything that is used at all (for tests).
    pub greedy: bool,
    pub stats: Stats,
    pub slow: HashMap<u32, u32>,
    /// Instructions with numbers that raise the alarm of the processor (see `alarm`), and how often they did; when some were taken out last, and
    /// whether others wait for that
    odd: HashMap<u64, u32>, calm: Option<std::time::Instant>, more: bool,
}
/// So often an instruction may raise the alarm before the interpreter gets it for good
const ALARMS: u32 = 4;
/// Each place has where the code is, from the start of the space, and which goal it is, in instructions from `base`: 32 bits
/// each. That is enough for 16 GiB around the first goal, and all libraries are close together. Should one be somewhere
/// else, `more` has it, and translated code asks us. In front of the places stand `base` and the mask, so that whoever knows where
/// the table is knows all of it: others look into it while we add something.
struct Tab { t: Vec<u64>, used: usize, more: std::collections::HashMap<u64, u32> }
const HEAD: usize = 8;
/// Places behind the last one, so that a search never has to go on at the start; the very last stays empty.
const SPARE: usize = 32;
const MIX: u32 = 0x9e37_79b1;
#[inline(always)]
fn slot(key: u32, mask: u32) -> usize { (key.wrapping_mul(MIX) >> 12 & mask) as usize }
/// Where the code for `pc` is, 0 if there is none; None if that is too far away for the table to know.
#[inline(always)]
unsafe fn probe(tab: u64, base: u64, mask: u32, pc: u64) -> Option<u32> {
    let d = pc.wrapping_sub(base);
    if d >> 34 != 0 || d & 3 != 0 { return None; }
    let key = (d >> 2) as u32;
    let mut p = (tab as usize as *const AtomicU64).add(slot(key, mask));
    loop { let e = (*p).load(Acquire); if e >> 32 == 0 { return Some(0); } if e as u32 == key { return Some((e >> 32) as u32); } p = p.add(1); }
}
impl Tab {
    fn new() -> Tab { Tab { t: vec![], used: 0, more: Default::default() } }
    fn places(n: usize, base: u64) -> Vec<u64> { let mut t = vec![0; HEAD + n + SPARE]; (t[0], t[1]) = (base, n as u64 - 1); t }
    fn find(&self, pc: u64) -> Option<u32> {
        if self.t.is_empty() { return None; }
        match unsafe { probe(self.t.as_ptr().add(HEAD) as u64, self.t[0], self.t[1] as u32, pc) } { Some(0) => None, None => self.more.get(&pc).copied(), a => a }
    }
    /// `old`: gets the table that was too small. Others may be looking into it at this moment.
    fn enter(&mut self, pc: u64, at: u32, old: &mut Vec<Vec<u64>>) {
        if self.t.is_empty() { self.t = Self::places(256, pc.saturating_sub(8 << 30) & !3); }
        let d = pc.wrapping_sub(self.t[0]);
        if d >> 34 != 0 || d & 3 != 0 { self.more.insert(pc, at); return; }
        let key = (d >> 2) as u32;
        loop {
            let n = self.t.len() - HEAD - SPARE;
            // (most of those who ask find nothing, and that takes long in a table that is nearly full)
            if self.used * 8 < n * 5 {
                let mut k = HEAD + slot(key, n as u32 - 1);
                while self.t[k] >> 32 != 0 && self.t[k] as u32 != key { k += 1; }
                if k + 1 < self.t.len() { if self.t[k] == 0 { self.used += 1; } unsafe { &*(self.t.as_ptr().add(k) as *const AtomicU64) }.store(key as u64 | (at as u64) << 32, Release); return; }
            }
            self.build(n * 2, old);
        }
    }
    /// The same goals in a table of another size
    fn build(&mut self, n: usize, old: &mut Vec<Vec<u64>>) {
        let base = self.t[0];
        let was = std::mem::replace(&mut self.t, Self::places(n, base));
        self.used = 0;
        for e in &was[HEAD..] { if *e != 0 { self.enter(base + (*e as u32 as u64) * 4, (*e >> 32) as u32, old); } }
        old.push(was);
    }
    fn retain(&mut self, f: impl Fn(u32) -> bool) {
        self.more.retain(|_, a| f(*a));
        if self.t.is_empty() { return; }
        for e in self.t[HEAD..].iter_mut() { if *e != 0 && !f((*e >> 32) as u32) { *e = 0; } }
        self.build(self.t.len() - HEAD - SPARE, &mut vec![]);
    }
}
/// How often blocks were reached that have no translation, for as many as there is room for: part of the address and how often. Each has two places
/// where it may be, and there it takes turns off others that come less often, until one of them is gone. Every hand has a table of its own.
/// What is in there has no translation: whoever makes one takes it out of all of them (or it is found out when the count is high enough).
#[inline(always)]
fn count_at(key: u64, mask: usize) -> (usize, u32) { let h = key.wrapping_mul(0x9e37_79b9_7f4a_7c15); ((h >> 46) as usize & mask, (h >> 14) as u32 & 0xffff_0000) }
/// The same address may be translated in two ways.
#[inline(always)]
fn count_key(pc: u64, careful: bool) -> u64 { pc >> 2 | (careful as u64) << 62 }
/// Once more, if it is known: how often it was there before
#[inline(always)]
unsafe fn count_again(t: *const AtomicU32, mask: usize, key: u64) -> Option<u32> {
    let (k, tag) = count_at(key, mask);
    for k in [k, k ^ 1] { let e = (*t.add(k)).load(Relaxed); if (e ^ tag) >> 16 == 0 && e & 0xffff != 0 { if e & 0xffff != 0xffff { (*t.add(k)).store(e + 1, Relaxed); } return Some(e & 0xffff); } }
    None
}
/// It is not known: does it get a place?
#[inline(always)]
unsafe fn count_first(t: *const AtomicU32, mask: usize, key: u64) {
    let (k, tag) = count_at(key, mask);
    let (a, b) = ((*t.add(k)).load(Relaxed), (*t.add(k ^ 1)).load(Relaxed));
    let (k, e) = if a & 0xffff <= b & 0xffff { (k, a) } else { (k ^ 1, b) };
    (*t.add(k)).store(if e & 0xffff > 1 { e - 1 } else { tag | 1 }, Relaxed);
}
unsafe fn count_of(t: *const AtomicU32, mask: usize, key: u64) -> u32 { let (k, tag) = count_at(key, mask); for k in [k, k ^ 1] { let e = (*t.add(k)).load(Relaxed); if (e ^ tag) >> 16 == 0 && e & 0xffff != 0 { return e & 0xffff; } } 0 }
unsafe fn count_set(t: *const AtomicU32, mask: usize, key: u64, n: u32) { let (k, tag) = count_at(key, mask); for k in [k, k ^ 1] { let e = (*t.add(k)).load(Relaxed); if (e ^ tag) >> 16 == 0 && e & 0xffff != 0 { (*t.add(k)).store(if n == 0 { 0 } else { tag | n }, Relaxed); } } }
// ---- several threads of this computer (crate::hands) ----
/// So many may run translated code at the same time.
pub const HANDS: usize = 10;
/// Are there more than one? Then what belongs to all of them is behind `LOCK`, and threads of the program count on what an Arm promises them
/// about memory that they share.
#[inline(always)]
pub fn many() -> bool { ALL.many.load(Relaxed) }
/// What belongs to all of them and hardly ever changes. Two processors wait for each other when one writes into the 64 bytes that the other one reads or
/// writes; so this stands by itself, and so does what each of them writes all the time (`Own`).
#[repr(align(128))]
struct All {
    many: AtomicBool,
    /// Somebody wants to be alone, and what has been there since the last time that somebody was: everything that translated code has been told
    /// about where goals are is worth nothing when this number is another one.
    gate: AtomicBool, era: AtomicU32,
    /// Who that is, counted from 1
    alone: AtomicU32,
    /// Where the tables of goals are; null: there is none yet
    tabs: [AtomicPtr<u64>; 2],
    /// A block is translated when it was reached so often.
    enough: AtomicU32,
}
static ALL: All = All { many: AtomicBool::new(false), gate: AtomicBool::new(false), era: AtomicU32::new(1), alone: AtomicU32::new(0), tabs: [const { AtomicPtr::new(null_mut()) }; 2], enough: AtomicU32::new(OFTEN) };
#[repr(align(128))]
struct Own {
    /// Runs translated code or looks into the tables, and with which registers. What he may be looking at stays until this is null.
    inside: AtomicPtr<Cpu>,
    /// How often it has come to blocks without a translation (`count_at`)
    counts: AtomicPtr<AtomicU32>,
    trips: AtomicU64, looks: AtomicU64, ends: AtomicU64, stops: AtomicU64, walked: AtomicU64,
}
static OWN: [Own; HANDS] = [const { Own { inside: AtomicPtr::new(null_mut()), counts: AtomicPtr::new(null_mut()), trips: AtomicU64::new(0), looks: AtomicU64::new(0), ends: AtomicU64::new(0), stops: AtomicU64::new(0), walked: AtomicU64::new(0) } }; HANDS];
/// Only its owner writes there.
#[inline(always)]
fn more(x: &AtomicU64, n: u64) { x.store(x.load(Relaxed) + n, Relaxed); }
#[repr(align(128))]
struct Lone(Mutex<()>);
static LOCK: Lone = Lone(Mutex::new(()));
fn lock() -> Option<MutexGuard<'static, ()>> { if many() { Some(LOCK.0.lock().unwrap_or_else(|e| e.into_inner())) } else { None } }
/// Which of them am I? 0 is the one that everything began in.
thread_local! { static ME: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[inline(always)]
pub fn me() -> usize { ME.with(|m| m.get()) }
pub fn i_am(k: usize) { ME.with(|m| m.set(k)); }
/// Who waits until this hand is out of its translated code? Counted from 1; 0: nobody does, or it is in none.
pub fn waits_for(k: usize) -> u32 { if OWN[k].inside.load(SeqCst).is_null() || !ALL.gate.load(SeqCst) { 0 } else { ALL.alone.load(SeqCst) } }
/// Behind the lock: wait until nobody runs translated code. Nobody begins to until this goes. Whoever is inside comes out after a slice at most.
struct Alone;
impl Alone {
    fn new() -> Alone {
        if many() {
            ALL.alone.store(me() as u32 + 1, SeqCst);
            ALL.gate.store(true, SeqCst);
            for (k, x) in OWN.iter().enumerate() { let mut n = 0; while k != me() && !x.inside.load(SeqCst).is_null() { n += 1; if n < 200 { std::hint::spin_loop(); } else { std::thread::yield_now(); } } }
        }
        Alone
    }
}
impl Drop for Alone { fn drop(&mut self) { ALL.era.fetch_add(1, SeqCst); ALL.gate.store(false, SeqCst); } }
/// Have there ever been several? From the first time on all code is made for them; that is right for one, too, and coming and going costs nothing then.
static EVER: AtomicBool = AtomicBool::new(false);
/// There are more than one from now on, or no longer. To be called while nobody else runs any.
pub fn crowd(on: bool) {
    if many() == on { return; }
    let Some(j) = jit() else { ALL.many.store(on, SeqCst); return };
    if on && !EVER.swap(true, SeqCst) {
        // of what there is, only what shares memory with others was made in another way
        let mut any = false;
        for r in j.regions.iter_mut().filter(|r| r.lone) { r.dead = true; any = true; j.stats.gone += 1; }
        if any { j.unlink(); }
    }
    ALL.many.store(on, SeqCst);
    // they begin with nothing the next time, and the first one goes on with what they have counted
    if !on { for q in j.near[1..].iter_mut().flatten() { *q = vec![]; } for o in &OWN[1..] { j.hand_over(o); } }
}
#[cfg(test)]
pub fn never() { EVER.store(false, SeqCst); }
static mut J: Option<Box<Jit>> = None;
/// 0: not decided, 1: off, 2: on
static mut ON: u8 = 0;
static mut OFFER: Option<fn() -> Result<(), &'static str>> = None;
static mut WHY: Option<&'static str> = None;
/// The host knows how to get memory for code. It is asked when native code runs for the first time.
pub fn offer(f: fn() -> Result<(), &'static str>) { unsafe { OFFER = Some(f); } }
#[cold]
fn first() -> bool { unsafe { match OFFER { Some(f) => if let Err(e) = f() { WHY = Some(e); }, None => {} } if ON == 0 { ON = 1; } ON == 2 } }
/// Why there is no translation, once
pub fn why() -> Option<&'static str> { unsafe { let w = WHY; WHY = None; w } }
/// Bytes of memory that hold code
pub fn held() -> usize { jit().map_or(0, |j| j.held()) }
pub fn report() -> String { jit().map_or("jit: off".into(), |j| j.report()) }
#[allow(static_mut_refs)]
pub fn jit() -> Option<&'static mut Jit> { unsafe { J.as_deref_mut() } }
#[inline(always)]
pub fn on() -> bool { match unsafe { ON } { 2 => true, 1 => false, _ => first() } }
pub fn has_aes() -> bool { std::arch::is_x86_feature_detected!("aes") && std::arch::is_x86_feature_detected!("pclmulqdq") }

/// The host has memory for code. `less`: do not use what this processor has beyond x86-64-v2 (for tests).
pub fn provide(s: Space, less: bool) {
    use std::arch::is_x86_feature_detected as f;
    let v3 = !less && f!("avx2") && f!("bmi1") && f!("bmi2") && f!("lzcnt");
    let mut j = Box::new(Jit { s, all_of: s.len, top: 0, free: s.len, high: 0, st: Stubs::default(), tabs: [Tab::new(), Tab::new()], near: (0..HANDS).map(|_| [vec![], vec![]]).collect(), old: vec![], slots: COUNTS, regions: vec![], split: 0, turned: None, press: 0, notes: vec![], has: (v3, v3, v3 && f!("fma")), traps: s.traps, touched: 0, often: OFTEN, step: STEP, all: false, greedy: false, stats: Stats::default(), slow: Default::default(), odd: HashMap::new(), calm: None, more: false });
    j.stubs();
    if j.all_of > USUAL { j.room(unsafe { GAME }); }
    unsafe { J = Some(j); ON = 2; }
}
/// Bytes of code that ordinary apps get; a game gets all of the space. What is not used does not take memory.
pub const USUAL: usize = 3 << 20;
static mut GAME: bool = false;
/// A game runs: its code is worth translating sooner, and there is room for more of it. Or no longer.
pub fn game(on: bool) { unsafe { GAME = on; } if let Some(j) = jit() { j.room(on); } }
/// Interpret from now on.
pub fn off() { unsafe { ON = 1; } }
pub fn again() { unsafe { if J.is_some() { ON = 2; } } }

fn field(o: usize) -> Mem { at(RBP, o as i32 - BIAS) }
/// What the processor does with numbers inside of translated code: `invalid` is not masked, so that we hear of it
const QUICK: u32 = 0x1f00;
const PLAIN: u32 = 0x1f80;

/// What the translator may know about the program: what is there, and what has been reached at least `least` times
struct Seen<'a> { mask: usize, careful: bool, least: u32, page: u64, odd: &'a HashMap<u64, u32> }
impl Look for Seen<'_> {
    /// By all hands together
    fn count(&self, pc: u64) -> u32 {
        let c = OWN.iter().map(|o| o.counts.load(Relaxed)).filter(|t| !t.is_null()).map(|t| unsafe { count_of(t, self.mask, count_key(pc, self.careful)) }).sum::<u32>();
        if c < self.least { 0 } else { c.min(0xffff) }
    }
    fn odd(&self, pc: u64) -> bool { !self.odd.is_empty() && self.odd.get(&pc).is_some_and(|n| *n >= ALARMS) }
    /// Pages that were read once are there until the translation is done.
    fn word(&mut self, pc: u64) -> Option<u32> { if pc >> 12 == self.page && pc & 3 == 0 { return Some(unsafe { *(pc as usize as *const u32) }); } let w = trap::word(pc)?; self.page = pc >> 12; Some(w) }
}

impl Jit {
    fn room(&mut self, game: bool) {
        if self.all_of <= USUAL { return; }
        // what is there already stays, so there is no way back to less than that
        let usual = if cfg!(feature = "trace") { std::env::var("TINYDROID_CODE").ok().and_then(|v| v.parse::<usize>().ok()).map_or(USUAL, |k| (k << 10).max(FIXED + PART + LONGEST)) } else { USUAL };
        self.s.len = if game { self.all_of } else { usual.max(self.held() + LONGEST).min(self.all_of) };
        if self.split == 0 { self.free = self.s.len; }
        // big engines have a lot of code that runs a few times for each picture: none of it should wait for long, however much is there already
        (self.often, self.step) = if game { (OFTEN / 5, usize::MAX) } else { (OFTEN, STEP) };
        if game && self.slots < COUNTS << 4 { let _alone = Alone::new(); for o in &OWN { self.free(o); } self.slots = COUNTS << 4; }
        ALL.enough.store(self.enough(), Relaxed);
    }
    /// The place where a hand counts goes away.
    fn free(&self, o: &Own) { let t = o.counts.swap(null_mut(), SeqCst); if !t.is_null() { drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(t, self.slots)) }); } }
    /// What this one has counted is for the first hand from now on, as far as there is room for it. Nobody else is there.
    fn hand_over(&self, o: &Own) {
        let (t, to) = (o.counts.load(Relaxed), OWN[0].counts.load(Relaxed));
        if !t.is_null() && !to.is_null() {
            let at = |t: *mut AtomicU32, k: usize| unsafe { &*t.add(k) };
            for k in 0..self.slots {
                let e = at(t, k).load(Relaxed);
                if e & 0xffff < 4 { continue; }
                let same = |x: u32| (x ^ e) >> 16 == 0 && x & 0xffff != 0;
                let (a, b) = (at(to, k).load(Relaxed), at(to, k ^ 1).load(Relaxed));
                let (q, x) = if same(a) || !same(b) && a & 0xffff <= b & 0xffff { (k, a) } else { (k ^ 1, b) };
                if same(x) { at(to, q).store(e & 0xffff_0000 | ((e & 0xffff) + (x & 0xffff)).min(0xffff), Relaxed); } else if x & 0xffff < e & 0xffff { at(to, q).store(e, Relaxed); }
            }
        }
        self.free(o);
    }
    /// What a hand needs before it can go anywhere without asking
    fn equip(&mut self, me: usize, careful: bool) {
        let q = &mut self.near[me][careful as usize];
        if q.is_empty() { *q = vec![[0, self.st.far]; NEAR as usize / 4 + 1]; }
        if OWN[me].counts.load(Relaxed).is_null() { OWN[me].counts.store(Box::into_raw((0..self.slots).map(|_| AtomicU32::new(0)).collect::<Box<[AtomicU32]>>()) as *mut AtomicU32, Release); }
    }
    /// Everybody may know where the tables are now.
    fn publish(&self) { for (t, p) in self.tabs.iter().zip(&ALL.tabs) { p.store(if t.t.is_empty() { null_mut() } else { t.t.as_ptr() as *mut u64 }, Release); } }
    fn rx(&self, at: usize) -> u64 { (self.s.rx + at) as u64 }
    fn put(&mut self, at: usize, b: &[u8]) { assert!(at + b.len() <= self.s.len); unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), (self.s.rw + at) as *mut u8, b.len()); } }
    /// Code and constants that are there once
    fn stubs(&mut self) {
        let pool = vec::pool();
        let mut b: Vec<u8> = vec![];
        for p in &pool { b.extend(p[0].to_le_bytes()); b.extend(p[1].to_le_bytes()); }
        self.put(0, &b);
        self.st.pool = self.rx(0);
        let start = b.len();
        let mut a = Asm::new(self.rx(start), self.has.0, self.has.1);
        let mx = |a: &mut Asm, load: bool, m: Rm| a.sse(N, 1, 0xae, false, if load { 2 } else { 3 }, m, 0);
        // enter(cpu, code)
        self.st.enter = a.here();
        for r in [RBP, RBX, 12, 13, 14, 15] { a.push(r); }
        // 16 bytes are for whoever needs a register more (`Gen::lend`)
        a.alu_i(SUB, true, RSP, 24);
        a.lea(true, RBP, at(RDI, BIAS));
        a.store(true, field(offset_of!(Cpu, land)), RSP);
        mx(&mut a, true, field(offset_of!(Cpu, mx)).into());
        a.mov(false, LEFT, field(offset_of!(Cpu, left)));
        a.jmp_r(RSI);
        // back to who called, with a reason in rax
        self.st.leave = a.here();
        a.mov(true, RSP, field(offset_of!(Cpu, land)));
        a.store(false, field(offset_of!(Cpu, left)), LEFT);
        mx(&mut a, true, field(offset_of!(Cpu, mx0)).into());
        a.alu_i(ADD, true, RSP, 24);
        for r in [15, 14, 13, 12, RBX, RBP] { a.pop(r); }
        a.ret();
        // ways out: called, so that the return address says from where
        let leave = self.st.leave;
        let way = |a: &mut Asm, why: u64| { let p = a.here(); a.pop(RAX); a.store(true, field(offset_of!(Cpu, site)), RAX); a.movi(RAX, why); a.jmp(leave); p };
        self.st.miss = way(&mut a, MISS);
        self.st.intp = way(&mut a, INTP);
        self.st.brk = way(&mut a, BRK);
        // rax is an address of the guest: find the code for it
        let none = a.here();
        a.store(true, field(offset_of!(Cpu, pc)), RAX);
        a.movi(RAX, LOOKUP);
        a.jmp(leave);
        let far = a.here();
        self.st.far = far;
        a.mov(true, RCX, RAX);
        a.alu(SUB, true, RCX, field(offset_of!(Cpu, base)));
        a.mov(true, RDX, RCX);
        a.shift_i(SHR, true, RDX, 34);
        a.jcc(NE, none);
        a.test8_i(Rm::R(RCX), 3);
        a.jcc(NE, none);
        a.shift_i(SHR, true, RCX, 2);
        a.imul_i(false, RDX, RCX, MIX as i32);
        a.shift_i(SHR, false, RDX, 12);
        a.alu(AND, false, RDX, field(offset_of!(Cpu, mask)));
        a.shift_i(SHL, true, RDX, 3);
        a.alu(ADD, true, RDX, field(offset_of!(Cpu, tab)));
        let again = a.here();
        a.alu(CMP, false, RCX, at(RDX, 0));
        let no = a.jcc8(NE);
        a.mov(false, RDX, at(RDX, 4));
        a.test(false, RDX, RDX);
        a.jcc(E, none);
        a.movi(RCX, self.s.rx as u64);
        a.alu(ADD, true, RDX, RCX);
        // remember it
        a.push(RDX);
        a.mov(false, RCX, RAX);
        a.alu_i(AND, false, RCX, NEAR);
        a.mov(true, RDX, field(offset_of!(Cpu, near)));
        a.store(true, idx(RDX, RCX, 2, 0), RAX);
        a.pop(RAX);
        a.store(true, idx(RDX, RCX, 2, 8), RAX);
        a.jmp_r(RAX);
        a.to8(no);
        a.alu_i(CMP, false, at(RDX, 4), 0);
        a.jcc(E, none);
        a.alu_i(ADD, true, RDX, 8);
        a.jmp(again);
        self.st.disp = a.here();
        goal(&mut a, far);
        // the flags after comparing numbers with a point, to where the others go; the second for exchanged operands
        for turn in [false, true] {
            let p = a.here();
            if turn { self.st.fsaver = p } else { self.st.fsave = p }
            // sign, zero, parity, carry are bits 7, 6, 2, 0 of ah: unordered 45, less 01, equal 40, greater 00
            a.lahf();
            a.shift_i(SHR, false, RAX, 8);
            a.alu_i(AND, false, RAX, 0x45);
            let mut j = vec![];
            for (k, v) in [(0x40, 0x4000), (if turn { 0 } else { 1 }, 0x8100), (0x45, 1), (if turn { 1 } else { 0 }, 0)] { a.alu_i(CMP, false, RAX, k); a.movi(RCX, v); j.push(a.jcc8(E)); }
            for x in j { a.to8(x); }
            a.store16(field(offset_of!(Cpu, jf)), RCX);
            a.ret();
        }
        // the interpreter does the instruction at rsi
        self.st.slow = a.here();
        // the stack is right for a call here: two return addresses are on it
        a.lea(true, RDI, at(RBP, -BIAS));
        mx(&mut a, true, field(offset_of!(Cpu, mx0)).into());
        a.store(false, field(offset_of!(Cpu, left)), LEFT);
        a.movi(RAX, slow as extern "sysv64" fn(*mut Cpu, u64) -> u64 as usize as u64);
        a.call_r(RAX);
        mx(&mut a, true, field(offset_of!(Cpu, mx)).into());
        a.mov(false, LEFT, field(offset_of!(Cpu, left)));
        a.test(false, RAX, RAX);
        let j = a.jcc8(NE);
        a.ret();
        a.to8(j);
        a.movi(RAX, STOPPED);
        a.jmp(leave);
        let b = a.b;
        assert!(start + b.len() <= FIXED);
        self.put(start, &b);
        self.top = FIXED;
        (self.s.drop)(0, FIXED, false);
    }
    /// The jump or call at `at` leads somewhere else from now on. Its five bytes lie in one word (Gen::leave), and that is written at once: another
    /// thread that runs there sees the old or the new one.
    fn patch(&mut self, at: usize, op: u8, d: i32) {
        let (w, k) = ((self.s.rw + at) & !7, (at & 7) * 8);
        let m = 0xff_ffff_ffffu64 << k;
        let v = (op as u64 | (d as u32 as u64) << 8) << k;
        let w = unsafe { &*(w as *const std::sync::atomic::AtomicU64) };
        let old = w.load(std::sync::atomic::Ordering::Relaxed);
        w.store(old & !m | v, std::sync::atomic::Ordering::Release);
    }
    /// Something was written. What is in memory twice counts twice, so the side for writing goes away now and then.
    fn touch(&mut self) { self.touched += 1; if self.touched >= 32 { self.touched = 0; (self.s.drop)(0, self.held(), false); } }
    /// Forget all code.
    pub fn flush(&mut self) {
        let _alone = Alone::new();
        self.regions = vec![];
        self.notes = vec![];
        (self.split, self.turned, self.press) = (0, None, 0);
        for o in &OWN { let t = o.counts.load(Relaxed); if !t.is_null() { for k in 0..self.slots { unsafe { (*t.add(k)).store(0, Relaxed); } } } }
        self.tabs = [Tab::new(), Tab::new()];
        self.publish();
        for q in self.near.iter_mut().flatten() { q.fill([0, self.st.far]); }
        self.old.clear();
        (self.s.drop)(FIXED, self.held().saturating_sub(FIXED), true);
        (self.top, self.free, self.high) = (FIXED, self.s.len, 0);
        self.stats.flushes += 1;
        ALL.enough.store(self.enough(), Relaxed);
    }
    /// The instruction at `pc` has made something that is no number (infinity times zero, say). The processor tells us so that we can give the answer
    /// that an Arm gives, but that takes thousands of its steps. Some engines do that all the time, on purpose: what does it again and again is
    /// left to the interpreter from then on, in a new translation.
    fn alarm(&mut self, pc: u64) {
        let n = self.odd.entry(pc).or_default();
        *n += 1;
        if *n == ALARMS { self.more = true; }
        // that takes a moment, so not for each of them
        if !self.more || self.calm.is_some_and(|t| t.elapsed().as_millis() < 700) { return; }
        (self.more, self.calm) = (false, Some(std::time::Instant::now()));
        let mut l: Vec<u64> = self.odd.iter().filter(|x| *x.1 >= ALARMS).map(|x| *x.0).collect();
        l.sort_unstable();
        let odd = std::mem::take(&mut self.odd);
        let mut any = false;
        for r in self.regions.iter_mut().filter(|r| !r.dead && !r.careful) {
            let k = l.partition_point(|p| *p < r.lo);
            // one that knows about them already stays: it has been made after the last of these
            if k < l.len() && l[k] < r.hi() && l[k..].iter().take_while(|p| **p < r.hi()).any(|p| odd[p] < 1 << 30) { r.dead = true; any = true; self.stats.gone += 1; }
        }
        self.odd = odd;
        for p in l { self.odd.insert(p, 1 << 30); }
        if any { self.unlink(); }
    }
    /// How often is often enough by now?
    fn enough(&self) -> u32 { ((self.often as u64) << ((self.held() / self.step).min(MOST as usize) as u32 + self.press)).min(60_000) as u32 }
    /// There is room for the longest unit at `top`.
    fn clear(&mut self) {
        let around = self.top + LONGEST > self.s.len;
        if !around && self.top + LONGEST <= self.free { return; }
        // at the end: all that is left from the last time around, and the first ones of this time
        let (split, to) = (self.split, if around { FIXED } else { self.free } + PART);
        let mut any = false;
        for (k, r) in self.regions.iter_mut().enumerate() {
            if k >= split && !around { break; }
            if !r.dead && (around && k < split || (r.at as usize) < to) { r.dead = true; any = true; self.stats.ago += 1; }
        }
        if any { self.unlink(); self.stats.parts += 1; }
        if around { (self.high, self.top, self.split) = (self.high.max(self.top), FIXED, self.regions.len()); }
        self.free = if self.split > 0 { self.regions[0].at as usize - 8 } else { self.s.len };
        // when they hardly had the time to be of use, those that come now have to be reached more often
        let now = std::time::Instant::now();
        if let Some(t) = self.turned.replace(now) { match (now - t).as_millis() { 0..2000 => self.press = (self.press + 1).min(6), 2000..8000 => {} _ => self.press = self.press.saturating_sub(1) } }
    }
    fn translate(&mut self, pc: u64, careful: bool, all: bool) -> Option<u32> {
        let t = std::time::Instant::now();
        self.clear();
        // in front of it stands where its part of the program starts: whoever comes out of it asks for that
        self.top = (self.top + 8 + 15) & !15;
        let mut look = Seen { mask: self.slots - 1, careful, least: if self.often > 8 { (self.enough() / 16).max(2) } else { 1 }, page: u64::MAX, odd: &self.odd };
        let u = unit(pc, &mut look, &self.st, self.rx(self.top), self.has, careful || !self.traps, all, self.greedy, many() || EVER.load(Relaxed))?;
        let at = self.top;
        assert!(at + u.code.len() <= self.s.len, "a unit of {} bytes", u.code.len());
        self.put(at - 8, &u.lo.to_le_bytes());
        self.put(at, &u.code);
        self.top += u.code.len();
        let b = &mut self.notes;
        let note = b.len() as u32;
        if b.capacity() - b.len() < 4096 { b.reserve_exact(64 << 10); }
        let of = |m: &[u8; 32], h: &u8| m.iter().position(|x| x == h).unwrap_or(255) as u8;
        b.extend(HOSTS.iter().map(|h| of(&u.map, h)));
        b.extend(VHOSTS.iter().map(|h| of(&u.vmap, h)));
        num(b, u.outs.len() as u64);
        debug_assert!(u.hi - u.lo < 1 << 32);
        let mut p = 0;
        for o in &u.outs { num(b, (*o - p) as u64); p = *o; }
        num(b, u.traps.len() as u64);
        let (mut p, mut q, mut m) = (0u32, 0i64, 0u32);
        for t in &u.traps {
            let k = (t.pc.wrapping_sub(u.lo) / 4) as i64;
            let d = k - q;
            num(b, (t.at - p) as u64);
            num(b, ((d << 1 ^ d >> 63) as u64) << 4 | ((t.dirty != m) as u64) << 3 | t.fl as u64);
            if t.dirty != m { num(b, t.dirty as u64); m = t.dirty; }
            p = t.at;
            q = k;
        }
        let notes = (b.len() - note as usize) as u16;
        for (g, o) in &u.entries {
            self.tabs[careful as usize].enter(*g, at as u32 + *o, &mut self.old);
            for o in &OWN { let t = o.counts.load(Relaxed); if !t.is_null() { unsafe { count_set(t, self.slots - 1, count_key(*g, careful), 0); } } }
        }
        self.publish();
        // nobody else is there: nobody looks into the old ones, because everybody asks anew where the table is whenever he comes
        if !many() { self.old.clear(); }
        ALL.enough.store(self.enough(), Relaxed);
        let host = at as u32 + u.entries.iter().find(|e| e.0 == pc).unwrap().1;
        for i in &u.slow { *self.slow.entry(*i).or_default() += 1; }
        self.stats.entries += u.entries.len() as u64;
        self.stats.units += 1;
        self.stats.ins += u.ins as u64;
        self.stats.bytes += u.code.len() as u64;
        self.regions.push(Region { lo: u.lo, wide: (u.hi - u.lo) as u32, at: at as u32, len: u.code.len() as u32, note, notes, careful, lone: u.lone, dead: false });
        self.stats.ns += t.elapsed().as_nanos() as u64;
        self.touch();
        Some(host)
    }
    /// The unit with the code at this place
    fn region(&self, at: usize) -> Option<usize> {
        let (l, from) = if at < self.top { (&self.regions[self.split..], self.split) } else { (&self.regions[..self.split], 0) };
        let k = l.partition_point(|r| r.at as usize <= at);
        if k == 0 { return None; }
        let r = &l[k - 1];
        if at < r.at as usize + r.len as usize { Some(from + k - 1) } else { None }
    }
    /// The code of the guest in [a, e) changes or goes away.
    pub fn forget(&mut self, a: u64, e: u64) {
        let mut any = false;
        for k in 0..self.regions.len() {
            let r = &mut self.regions[k];
            if r.dead || r.hi() <= a || r.lo >= e { continue; }
            r.dead = true;
            any = true;
            self.stats.gone += 1;
        }
        if any { self.unlink(); }
    }
    /// Nothing leads to units that are dead any more.
    fn unlink(&mut self) {
        let _alone = Alone::new();
        let mut dead: Vec<(u32, u32)> = self.regions.iter().filter(|r| r.dead).map(|r| (r.at, r.len)).collect();
        dead.sort_unstable();
        let is = |h: u32| { let k = dead.partition_point(|d| d.0 <= h); k > 0 && h - dead[k - 1].0 < dead[k - 1].1 };
        for q in self.near.iter_mut().flatten() { q.fill([0, self.st.far]); }
        self.old.clear();
        for t in self.tabs.iter_mut() { t.retain(|h| !is(h)); }
        self.publish();
        let miss = self.st.miss;
        for r in self.regions.iter().filter(|r| !r.dead) {
            let mut n = Notes { b: &self.notes, p: r.note as usize + REGS };
            let mut o = 0;
            for _ in 0..n.num() {
                o += n.num() as usize;
                // reading is for the other side: every page that is touched here counts twice
                let (p, w) = (self.s.rx + r.at as usize + o - 5, self.s.rw + r.at as usize + o - 5);
                unsafe {
                    if *(p as *const u8) != 0xe9 { continue; }
                    let here = self.s.rx as u64 + (r.at as usize + o) as u64;
                    let to = here.wrapping_add((((p + 1) as *const i32).read_unaligned()) as i64 as u64);
                    if is(to.wrapping_sub(self.s.rx as u64) as u32) { *(w as *mut u8) = 0xe8; ((w + 1) as *mut i32).write_unaligned(miss.wrapping_sub(here) as i32); }
                }
            }
        }
        // the places of dead units are used again when it is their turn; what was written down about them goes when there is much of it
        self.split -= self.regions[..self.split].iter().filter(|r| r.dead).count();
        self.regions.retain(|r| !r.dead);
        let n = self.regions.iter().map(|r| r.notes as usize).sum::<usize>();
        if self.notes.len() > n + n / 4 + (16 << 10) {
            let mut l = Vec::with_capacity(n + (32 << 10));
            for r in self.regions.iter_mut() { let p = r.note as usize; r.note = l.len() as u32; l.extend_from_slice(&self.notes[p..p + r.notes as usize]); }
            self.notes = l;
        }
    }
    /// The way out whose call returns to `site` leads to this address of the guest. Behind the call stands how far that is from the start of the
    /// unit's part of the program, and how far the place is from the start of its code.
    fn goal(&self, site: u64) -> (u64, usize) {
        let at = (site - self.s.rx as u64) as usize;
        unsafe {
            let p = (self.s.rx + at) as *const i32;
            let (d, back) = (p.read_unaligned(), p.add(1).read_unaligned());
            (((site as usize - back as usize - 8) as *const u64).read().wrapping_add(d as i64 as u64), at)
        }
    }
    pub fn report(&self) -> String {
        let mut s = self.stats;
        for o in &OWN { for (n, x) in [(&mut s.trips, &o.trips), (&mut s.looks, &o.looks), (&mut s.ends, &o.ends), (&mut s.stops, &o.stops), (&mut s.walked, &o.walked)] { *n += x.load(Relaxed); } }
        let mut v: Vec<(String, u32)> = vec![];
        for (i, n) in &self.slow { let k = class(*i); match v.iter_mut().find(|x| x.0 == k) { Some(x) => x.1 += n, None => v.push((k, *n)) } }
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        format!("jit: {} units there, {} KiB of {} in use, {} KiB of tables, {} times are often; translated {} units with {} ways in, {} instructions into {} KiB in {} ms; {} flushes, {} units forgotten, {} thrown out in {} parts, {} links, {} trips, {} searches, {} slices, {} stops, {} traps, {} faults, {} blocks interpreted\n  left to the interpreter: {}", self.regions.len(), self.held() >> 10, self.s.len >> 10, self.tables() >> 10, self.enough(), s.units, s.entries, s.ins, s.bytes >> 10, s.ns / 1_000_000, s.flushes, s.gone, s.ago, s.parts, s.links, s.trips, s.looks, s.ends, s.stops, s.traps, s.faults, s.walked, v.iter().take(40).map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "))
    }
    fn tables(&self) -> usize { (self.tabs[0].t.len() + self.tabs[1].t.len()) * 8 + self.near.iter().flatten().map(|q| q.len()).sum::<usize>() * 16 + OWN.iter().filter(|o| !o.counts.load(Relaxed).is_null()).count() * self.slots * 4 + self.regions.capacity() * std::mem::size_of::<Region>() + self.notes.capacity() }
    /// Every unit: where its instructions start and end, where its code runs, and the code (for looking at it)
    pub fn units(&self) -> Vec<(u64, u64, u64, Vec<u8>)> { self.regions.iter().map(|r| (r.lo, r.hi(), self.s.rx as u64 + r.at as u64, unsafe { std::slice::from_raw_parts((self.s.rx + r.at as usize) as *const u8, r.len as usize) }.to_vec())).collect() }
    /// Which unit an address of this machine belongs to, for measuring
    pub fn place(&self, ip: u64) -> Option<String> { let at = ip.wrapping_sub(self.s.rx as u64); if at >= self.s.len as u64 { return None; } Some(match self.region(at as usize) { Some(k) => format!("{:x}", self.regions[k].lo), None => "common".into() }) }
    /// Bytes of code that take memory
    pub fn held(&self) -> usize { (self.top.max(self.high) + 4095) & !4095 }
}
/// What an instruction is, without its registers
fn class(i: u32) -> String { format!("{:08x}", if i >> 25 & 7 == 7 { if i >> 24 & 15 == 15 { i & 0xffc0_fc00 } else { i & 0xffe0_fc00 } } else { i & 0xffe0_fc00 }) }

/// Tests count instructions and not time.
pub(crate) static mut EXACT: bool = false;
/// Called by translated code: one instruction that has no translation. Not 0 if something came up.
extern "sysv64" fn slow(c: *mut Cpu, pc: u64) -> u64 {
    let c = unsafe { &mut *c };
    let i = unsafe { *(pc as usize as *const u32) };
    c.flags_in();
    c.pc = pc + 4;
    c.busy = 1;
    table()[(i >> 21) as usize](c, i);
    c.busy = 0;
    c.flags_out();
    // about what it takes, compared with what is translated
    if unsafe { !EXACT } { c.left -= 30; }
    c.stop.is_some() as u64
}
impl Cpu {
    /// Flags from where translated code keeps them, and back
    #[inline] fn flags_in(&mut self) { let f = self.jf; self.n = f >> 15 & 1 != 0; self.z = f >> 14 & 1 != 0; self.c = f >> 8 & 1 == 0; self.vf = f & 1 != 0; }
    #[inline] fn flags_out(&mut self) { self.jf = (self.n as u16) << 15 | (self.z as u16) << 14 | (!self.c as u16) << 8 | self.vf as u16; }
}

/// The interpreter has come to the end of a block: does it go on with the next one? Not if there is a translation of that, or ought to be one, or if
/// somebody wants to be alone. Whoever asks is inside, and what `Cpu` knows about the tables is true.
#[inline(always)]
pub(super) fn further(c: &mut Cpu) -> bool {
    if ALL.gate.load(Relaxed) || c.halt { return false; }
    let (pc, t) = (c.pc, c.counts as usize as *const AtomicU32);
    c.blocks += 1;
    unsafe {
        let key = count_key(pc, c.careful);
        if let Some(n) = count_again(t, c.cmask as usize, key) { return n < ALL.enough.load(Relaxed); }
        if (*(c.near as usize as *const [u64; 2]).add((pc as u32 & NEAR as u32) as usize / 4))[0] == pc || probe(c.tab, c.base, c.mask, pc) != Some(0) { return false; }
        count_first(t, c.cmask as usize, key);
    }
    true
}
/// Like `Cpu::interpret`, but what runs often gets translated. `n` and the second result are a measure of time, so that
/// threads get equal parts of it: one instruction that is translated, a tenth of one that is interpreted.
pub fn run(c: &mut Cpu, n: u32) -> (Stop, u32) {
    let j = jit().unwrap();
    let crowd = many();
    let me = if crowd { me() } else { 0 };
    let own = &OWN[me];
    c.stop = None;
    c.busy = 0;
    c.left = n as i32;
    let used = |c: &Cpu| (n as i64 - c.left as i64).max(1) as u32;
    let enter: extern "sysv64" fn(*mut Cpu, u64) -> u64 = unsafe { std::mem::transmute(j.st.enter as usize) };
    // a way out that leads to where we go on, and when that was
    let mut link: Option<(usize, u32)> = None;
    // tests count exactly
    let (one, work) = if j.all { (1, 0) } else { (10, 1000) };
    loop {
        if c.left <= 0 { return (Stop::Budget, used(c)); }
        // other ways to handle numbers than the usual one are for code that looks after them
        let careful = c.fpcr & 0x07ff_9f00 != 0;
        let kind = careful as usize;
        // Whoever says that he is inside before he looks at the gate finds it open or is seen, and until he is out nothing goes away that he may look into.
        own.inside.store(c, if crowd { SeqCst } else { Relaxed });
        if crowd && ALL.gate.load(SeqCst) { own.inside.store(null_mut(), Release); drop(lock()); continue; }
        // All of this without the lock: mostly it goes on where somebody has been a moment ago, or where it has to be interpreted
        let (tab, counts, near) = (ALL.tabs[kind].load(Acquire), own.counts.load(Relaxed), &mut j.near[me][kind]);
        let q = (c.pc as u32 & NEAR as u32) as usize / 4;
        let mut to = 0;
        let mut walk = false;
        if !tab.is_null() && !counts.is_null() && !near.is_empty() && c.pc != 0 {
            unsafe { (c.base, c.mask, c.tab) = (*tab, *tab.add(1) as u32, tab.add(HEAD) as u64); }
            (c.near, c.counts, c.cmask, c.careful) = (near.as_ptr() as u64, counts as u64, j.slots as u32 - 1, careful);
            if near[q][0] == c.pc { to = near[q][1]; } else {
                let (enough, key) = (ALL.enough.load(Relaxed), count_key(c.pc, careful));
                match unsafe { count_again(counts, j.slots - 1, key) } {
                    Some(n) => walk = n < enough,
                    None => match unsafe { probe(c.tab, c.base, c.mask, c.pc) } {
                        Some(0) => if enough != 0 { unsafe { count_first(counts, j.slots - 1, key); } walk = true; },
                        Some(t) => { to = j.s.rx as u64 + t as u64; near[q] = [c.pc, to]; }
                        None => {}
                    }
                }
            }
        }
        if walk {
            link = None;
            (c.halt, c.blocks) = (false, 1);
            let (s, k) = c.stroll((c.left / one).max(1) as u32);
            own.inside.store(null_mut(), Release);
            more(&own.walked, c.blocks as u64);
            c.left -= k as i32 * one;
            match s { Stop::Budget => continue, s => return (s, used(c)) }
        }
        if to == 0 {
            own.inside.store(null_mut(), Release);
            let held = lock();
            j.equip(me, careful);
            let mut t = j.tabs[kind].find(c.pc);
            let (counts, key) = (own.counts.load(Relaxed), count_key(c.pc, careful));
            if t.is_none() {
                let n = unsafe { count_again(counts, j.slots - 1, key) };
                if n.unwrap_or(0) >= j.enough() {
                    let ins = j.stats.ins;
                    t = j.translate(c.pc, careful, j.all);
                    c.left -= (j.stats.ins - ins) as i32 * work;
                    // not possible: that is asked again when it has come as often once more
                    if t.is_none() { unsafe { count_set(counts, j.slots - 1, key, 0); } }
                } else if n.is_none() { unsafe { count_first(counts, j.slots - 1, key); } }
            } else { unsafe { count_set(counts, j.slots - 1, key, 0); } }
            let Some(t) = t else {
                // one block
                link = None;
                drop(held);
                more(&own.walked, 1);
                let l = c.left.max(1) as u32;
                let (s, k) = c.walk(l);
                c.left -= k as i32 * one;
                match s { Stop::Budget => continue, s => return (s, used(c)) }
            };
            to = j.s.rx as u64 + t as u64;
            j.near[me][kind][q] = [c.pc, to];
            let t = &j.tabs[kind].t;
            (c.base, c.mask, c.tab) = (t[0], t[1] as u32, unsafe { t.as_ptr().add(HEAD) } as u64);
            c.near = j.near[me][kind].as_ptr() as u64;
            // nobody can be alone as long as we have the lock
            own.inside.store(c, SeqCst);
        }
        // from now on without coming by here, if what leads there is still what it was
        if let Some((at, when)) = link.take() {
            own.inside.store(null_mut(), Release);
            let _held = lock();
            // (and so is what we have found)
            if when != ALL.era.load(Relaxed) { continue; }
            j.patch(at - 5, 0xe9, to.wrapping_sub(j.s.rx as u64 + at as u64) as i32);
            j.stats.links += 1;
            j.touch();
            own.inside.store(c, SeqCst);
        }
        c.mx0 = PLAIN;
        c.mx = if careful { mxcsr(c.fpcr) } else if j.traps { QUICK } else { PLAIN };
        c.flags_out();
        let (from, had) = (c.pc, c.left);
        let r = enter(c, to);
        // what the code says about its ways out is there as long as we are inside
        let way = if matches!(r, MISS | BRK | INTP) { j.goal(c.site) } else { (0, 0) };
        let when = ALL.era.load(Relaxed);
        own.inside.store(null_mut(), Release);
        c.flags_in();
        more(&own.trips, 1);
        match r {
            MISS => { c.pc = way.0; link = Some((way.1, when)); }
            LOOKUP => more(&own.looks, 1),
            BRK => {
                c.pc = way.0;
                more(&own.ends, 1);
                // so little was left that not even one turn was possible: these few are interpreted
                if c.pc == from && had < 400 { c.left = had; let (s, k) = c.walk(had as u32); c.left -= k as i32; if s != Stop::Budget { return (s, used(c)); } }
            }
            INTP | REDO => {
                if r == INTP { c.pc = way.0; more(&own.stops, 1); }
                else { let _held = lock(); j.alarm(c.pc); link = None; }
                c.left -= one;
                let (s, _) = c.interpret(1);
                if s != Stop::Budget { return (s, used(c)); }
            }
            _ => {
                // the interpreter stopped inside of a unit; the address is that of the next instruction
                if c.busy != 0 { c.busy = 0; c.stop = Some(Stop::Fault(trap::address())); }
                let s = c.stop.take().unwrap();
                if matches!(s, Stop::Undef(_) | Stop::Fault(_) | Stop::Brk(_)) { c.pc -= 4; }
                return (s, used(c));
            }
        }
    }
}
/// A fault inside of translated code, whose state is in `Cpu` now: do that instruction again.
const REDO: u64 = 6;
/// How the guest wants numbers to be handled, in the words of this machine
fn mxcsr(f: u32) -> u32 { PLAIN | [0, 2, 1, 3][(f >> 22 & 3) as usize] << 13 | if f >> 24 & 1 != 0 { 0x8040 } else { 0 } }

/// Nobody could help with a fault: if it happened in translated code, bring the registers of the guest to where they
/// belong and leave.
pub fn fault(r: &mut Regs) -> bool {
    let c = OWN[me()].inside.load(Relaxed);
    if c.is_null() { return false; }
    let c = unsafe { &mut *c };
    let Some(j) = jit() else { return false };
    let at = r.ip.wrapping_sub(j.s.rx as u64) as usize;
    if at >= j.s.len {
        // in a function of the interpreter that translated code called
        if c.busy == 0 || c.land.wrapping_sub(r.gp[4]) > 64 << 20 { return false; }
        j.stats.faults += 1;
        // the count is where the call put it
        r.gp[LEFT as usize] = c.left as u64;
        r.gp[5] = c as *mut Cpu as u64 + BIAS as u64;
        r.gp[0] = STOPPED;
        r.ip = j.st.leave;
        r.flags &= !0x400;
        return true;
    }
    // Another hand may be adding a unit; who runs translated code never has the lock. But whoever has it may be waiting until nobody runs any (`Alone`),
    // which this one does: then nothing changes until we are out.
    let _own = if !many() { None } else {
        let mut n = 0u32;
        loop {
            if ALL.gate.load(SeqCst) { break None; }
            match LOCK.0.try_lock() {
                Ok(g) => break Some(g),
                Err(TryLockError::Poisoned(e)) => break Some(e.into_inner()),
                Err(TryLockError::WouldBlock) => { n += 1; if n < 200 { std::hint::spin_loop(); } else { std::thread::yield_now(); } }
            }
        }
    };
    let Some(k) = j.region(at) else { return false };
    let u = &j.regions[k];
    let off = at as u32 - u.at;
    // which instruction is it? The last one that starts there or before: copies may come before the part that faults
    let mut n = Notes { b: &j.notes, p: u.note as usize + REGS };
    for _ in 0..n.num() { n.num(); }
    let (mut p, mut q, mut m) = (0u32, 0i64, 0u32);
    let mut hit = None;
    for _ in 0..n.num() {
        p += n.num() as u32;
        if p > off { break; }
        let x = n.num();
        let z = x >> 4;
        if x >> 3 & 1 != 0 { m = n.num() as u32; }
        q += (z >> 1) as i64 ^ -((z & 1) as i64);
        hit = Some((q, x & 7, m));
    }
    let Some((q, fl, dirty)) = hit else { return false };
    let regs = &j.notes[u.note as usize..][..REGS];
    // (the others may hold anything)
    for (k, (h, g)) in HOSTS.iter().zip(regs).enumerate() { if dirty >> k & 1 != 0 { let v = r.gp[*h as usize]; if *g == 31 { c.sp = v } else { c.x[*g as usize] = v } } }
    c.left = r.gp[LEFT as usize] as i32;
    for (k, (h, g)) in VHOSTS.iter().zip(&regs[HOSTS.len()..]).enumerate() { if dirty >> (k + HOSTS.len()) & 1 != 0 { c.v[*g as usize] = unsafe { *r.xmm.add(*h as usize) }; } }
    // flags of this machine: carry 0, zero 6, sign 7, overflow 11
    let f = r.flags;
    let bit = |k: u32| (f >> k & 1) as u16;
    match fl {
        1 | 2 => c.jf = bit(7) << 15 | bit(6) << 14 | (bit(0) ^ (fl == 2) as u16) << 8 | bit(11),
        3 | 4 => { let (less, equal, no) = (bit(0), bit(6), bit(2)); c.jf = if no != 0 { 1 } else if equal != 0 { 0x4000 } else if (less != 0) == (fl == 3) { 0x8100 } else { 0 }; }
        _ => {}
    }
    c.pc = u.lo.wrapping_add((q as u64).wrapping_mul(4));
    j.stats.traps += 1;
    r.gp[5] = c as *mut Cpu as u64 + BIAS as u64;
    r.gp[0] = REDO;
    r.ip = j.st.leave;
    r.flags &= !0x400;
    true
}
/// The guest changes the memory in [a, a + n), or gives it back: translations of code in there are not true any more.
pub fn invalidate(a: u64, n: u64) {
    let Some(j) = jit() else { return };
    // the interpreter may be on its way from one block to the next (`further`), and whoever has the lock may be waiting until nobody is inside
    OWN[if many() { me() } else { 0 }].inside.store(null_mut(), Release);
    let _held = lock();
    j.forget(a, a.saturating_add(n));
}
