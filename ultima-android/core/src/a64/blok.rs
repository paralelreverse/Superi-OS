//! `malloc` for native code of apps. A block is a place in a span of 64 KiB where all places have the same size, at most an eighth more than what was
//! asked for; from 32 KiB on it has spans of its own. Nothing about a block lies beside it: which places are taken says a map of bits elsewhere, so
//! `free` does not touch a page that nobody has used for long, a wrong address does no harm, and whoever packs a page (cold.rs) knows what of it
//! means something (`holes`).
//!
//! The lowest place comes first, so that what is there stays close together. Pages that hold nothing are given back by `sweep`, if nobody has used them
//! since the last time.
//!
//! Several hands come here at the same time without the big lock: each size has a lock, and the spans have one. The order is size, spans, and then
//! that of cold.rs, which only reads the bits and takes no lock in here. The tables lie in memory that is never packed.
use std::sync::atomic::{Ordering::*, *};

/// What the host has to offer: address space that nobody may use so far; `open` lets everybody use a piece of it, zeros (false: there is no memory),
/// `empty` takes the contents of whole pages, which stay open; `table` is
/// a place for the tables, zeros once `grow` was told that a piece of it is going to be used (false: there is no memory).
pub struct Space { pub lo: usize, pub len: usize, pub open: fn(usize, usize) -> bool, pub empty: fn(usize, usize), pub table: fn(usize) -> usize, pub grow: fn(usize, usize) -> bool }
const PAGE: usize = 4096;
const SPAN: usize = 64 << 10;
const EACH: usize = SPAN / PAGE;
/// Eight sizes up to 128 bytes, then eight for each doubling
const SIZES: usize = 72;
/// The biggest of them
const MOST: usize = 32 << 10;
/// Words of bits for a span
const WORDS: usize = SPAN / 16 / 64;
// what a span is; 1.. are the sizes
const NOTHING: u8 = 0;
const FIRST: u8 = 254;
const MORE: u8 = 255;

const fn bytes(c: usize) -> usize { if c < 8 { 16 * (c + 1) } else { (9 + c % 8) << (c / 8 + 3) } }
const fn class(n: usize) -> usize { if n <= 128 { if n == 0 { 0 } else { (n - 1) / 16 } } else { let m = n - 1; let e = m.ilog2() as usize; 8 + (e - 7) * 8 + (m >> (e - 3) & 7) } }
struct Size { size: u32, cap: u32, /* 2^32 / size, a little more */ inv: u64 }
static TABLE: [Size; SIZES] = { let mut t = [const { Size { size: 0, cap: 0, inv: 0 } }; SIZES]; let mut c = 0; while c < SIZES { let s = bytes(c); t[c] = Size { size: s as u32, cap: (SPAN / s) as u32, inv: (1u64 << 32) / s as u64 + 1 }; c += 1; } t };

/// `dirty`: pages without a block that may have contents (`old`: since the last sweep already); `low`: no place is free in the words before that one; `len`: bytes of a block with spans of its own
struct Span { kind: AtomicU8, live: AtomicU16, low: AtomicU16, dirty: AtomicU16, old: AtomicU16, len: AtomicU32 }
#[repr(align(64))]
struct Lock(AtomicBool);
struct Held<'a>(&'a Lock);
impl Lock {
    #[inline]
    fn hold(&self) -> Held<'_> { if self.0.compare_exchange(false, true, Acquire, Relaxed).is_err() { self.wait(); } Held(self) }
    /// Whoever has it may not have a processor at the moment.
    #[cold]
    fn wait(&self) { let mut n = 0u32; while self.0.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() { n += 1; if n < 200 { std::hint::spin_loop(); } else { std::thread::yield_now(); } } }
}
impl Drop for Held<'_> { #[inline] fn drop(&mut self) { self.0.0.store(false, Release); } }

pub struct Blok {
    s: Space, n: usize,
    spans: *const Span, bits: *const [AtomicU64; WORDS],
    /// Spans that have a free place, for each size: by words of spans, then by size; and which of those words are not zero
    room: *const [AtomicU64; SIZES], rooms: *const [AtomicU64; 4],
    locks: *const Lock, pool: Lock,
    /// Spans that are something, and spans with dirty pages
    used: [AtomicU64; 256], soiled: [AtomicU64; 256],
    /// Spans that were opened so far
    top: AtomicUsize,
}
unsafe impl Sync for Blok {}
unsafe impl Send for Blok {}
#[inline] fn get(a: &AtomicU64) -> u64 { a.load(Relaxed) }
/// Pages `from..to` of a span, as bits
#[inline] fn pages(from: usize, to: usize) -> u16 { (((1u32 << to) - 1) & !((1u32 << from) - 1)) as u16 }

impl Blok {
    pub fn new(s: Space) -> Option<Blok> {
        let n = (s.len / SPAN).min(256 * 64);
        let t = |n: usize| match (s.table)(n) { 0 => None, a => Some(a) };
        let (spans, bits, room, rooms, locks) = (t(n * size_of::<Span>())?, t(n * WORDS * 8)?, t(n.div_ceil(64) * SIZES * 8)?, t(SIZES * 32)?, t(SIZES * size_of::<Lock>())?);
        if !(s.grow)(rooms, SIZES * 32) || !(s.grow)(locks, SIZES * size_of::<Lock>()) { return None; }
        Some(Blok { s, n, spans: spans as *const Span, bits: bits as *const _, room: room as *const _, rooms: rooms as *const _, locks: locks as *const Lock, pool: Lock(AtomicBool::new(false)), used: [const { AtomicU64::new(0) }; 256], soiled: [const { AtomicU64::new(0) }; 256], top: AtomicUsize::new(0) })
    }
    #[inline] pub fn inside(&self, a: usize) -> bool { a.wrapping_sub(self.s.lo) < self.n * SPAN }
    #[inline] fn span(&self, i: usize) -> &Span { unsafe { &*self.spans.add(i) } }
    #[inline] fn bit(&self, i: usize) -> &[AtomicU64; WORDS] { unsafe { &*self.bits.add(i) } }
    #[inline] fn lock(&self, c: usize) -> Held<'_> { unsafe { &*self.locks.add(c) }.hold() }
    /// Who looks after span i, and what it is while he does
    fn owner(&self, i: usize) -> (Held<'_>, u8) {
        loop {
            let k = self.span(i).kind.load(Acquire);
            let h = if (1..=SIZES as u8).contains(&k) { self.lock(k as usize - 1) } else { self.pool.hold() };
            let l = self.span(i).kind.load(Relaxed);
            if l == k || matches!((k, l), (NOTHING | FIRST | MORE, NOTHING | FIRST | MORE)) { return (h, l); }
        }
    }
    fn offer(&self, i: usize, c: usize, on: bool) {
        unsafe {
            let (w, t) = (&(*self.room.add(i / 64))[c], &(*self.rooms.add(c))[i / 4096]);
            let v = if on { get(w) | 1 << (i % 64) } else { get(w) & !(1 << (i % 64)) };
            w.store(v, Relaxed);
            let b = 1 << (i / 64 % 64);
            t.store(if v != 0 { get(t) | b } else { get(t) & !b }, Relaxed);
        }
    }
    #[inline]
    fn first(&self, c: usize) -> Option<usize> { unsafe { for (k, t) in (*self.rooms.add(c)).iter().enumerate() { let t = get(t); if t != 0 { let w = k * 64 + t.trailing_zeros() as usize; return Some(w * 64 + get(&(*self.room.add(w))[c]).trailing_zeros() as usize); } } } None }
    /// k spans in a row, the lowest ones. With the lock of the spans.
    fn take(&self, k: usize) -> Option<usize> {
        let (mut i, mut run) = (0, 0);
        while i < self.n {
            let w = get(&self.used[i / 64]) >> (i % 64);
            if w & 1 != 0 { run = 0; i += (!w).trailing_zeros() as usize; continue; }
            run += 1;
            i += 1;
            if run == k { break; }
        }
        if run < k { return None; }
        let (a, top) = (i - k, self.top.load(Relaxed));
        if i > top {
            let more = |t: usize, each: usize, from: usize, to: usize| (self.s.grow)(t + from * each, (to - from) * each);
            if !more(self.spans as usize, size_of::<Span>(), top, i) || !more(self.bits as usize, WORDS * 8, top, i) || !more(self.room as usize, SIZES * 8, top / 64, i.div_ceil(64)) { return None; }
            if !(self.s.open)(self.s.lo + top * SPAN, (i - top) * SPAN) { return None; }
            self.top.store(i, Release);
        }
        for j in a..i { self.used[j / 64].fetch_or(1 << (j % 64), Relaxed); }
        Some(a)
    }
    fn leave(&self, i: usize) { self.span(i).kind.store(NOTHING, Release); self.used[i / 64].fetch_and(!(1 << (i % 64)), Relaxed); }
    fn clean(&self, i: usize, m: u16) -> u16 { let s = self.span(i); let (d, o) = (s.dirty.load(Relaxed), s.old.load(Relaxed)); if d & m != 0 { s.dirty.store(d & !m, Relaxed); s.old.store(o & !m, Relaxed); } d & m }
    fn soil(&self, i: usize, m: u16) { let s = self.span(i); s.dirty.store(s.dirty.load(Relaxed) | m, Relaxed); if get(&self.soiled[i / 64]) >> (i % 64) & 1 == 0 { self.soiled[i / 64].fetch_or(1 << (i % 64), Relaxed); } }

    /// n bytes at a multiple of `al`, which is a power of two: where, and how many there really are. (0, 0) if there is no place here.
    /// `zero`: only big blocks, whose pages are zeros then without being written to.
    pub fn alloc(&self, n: usize, al: usize, zero: bool) -> (usize, usize) {
        if al > SPAN || n > self.n * SPAN { return (0, 0); }
        if n <= MOST && !zero {
            let mut c = class(n.max(if al > 16 { al.min(MOST) } else { 0 }));
            if al > 16 { while c < SIZES && TABLE[c].size as usize & (al - 1) != 0 { c += 1; } }
            if c < SIZES { return self.small(c); }
        }
        let (n, k) = (n.max(1).next_multiple_of(PAGE), n.max(1).div_ceil(SPAN));
        let h = self.pool.hold();
        let Some(i) = self.take(k) else { return (0, 0) };
        for j in 0..k {
            let m = pages(0, ((n - j * SPAN) / PAGE).min(EACH));
            let was = self.clean(i + j, m);
            if zero { self.drop(i + j, was); }
            self.span(i + j).len.store(if j == 0 { n as u32 } else { 0 }, Relaxed);
            self.span(i + j).kind.store(if j == 0 { FIRST } else { MORE }, Release);
        }
        drop(h);
        (self.s.lo + i * SPAN, n)
    }
    #[inline]
    fn small(&self, c: usize) -> (usize, usize) {
        let t = &TABLE[c];
        let _h = self.lock(c);
        let i = match self.first(c) { Some(i) => i, None => match self.fresh(c) { Some(i) => i, None => return (0, 0) } };
        let (s, b) = (self.span(i), self.bit(i));
        let mut w = s.low.load(Relaxed) as usize;
        while get(&b[w]) == u64::MAX { w += 1; }
        let v = get(&b[w]);
        let k = w * 64 + (!v).trailing_zeros() as usize;
        b[w].store(v | 1 << (k % 64), Relaxed);
        s.low.store(w as u16, Relaxed);
        let live = s.live.load(Relaxed) + 1;
        s.live.store(live, Relaxed);
        if live as u32 == t.cap { self.offer(i, c, false); }
        let (at, n) = (k * t.size as usize, t.size as usize);
        if s.dirty.load(Relaxed) != 0 { self.clean(i, pages(at / PAGE, (at + n - 1) / PAGE + 1)); }
        (self.s.lo + i * SPAN + at, n)
    }
    /// Another span for places of size c
    #[cold]
    fn fresh(&self, c: usize) -> Option<usize> {
        let _h = self.pool.hold();
        let i = self.take(1)?;
        let (s, cap) = (self.span(i), TABLE[c].cap as usize);
        // what is behind the last place counts as taken
        for (w, b) in self.bit(i)[..cap.div_ceil(64)].iter().enumerate() { b.store(if cap - w * 64 >= 64 { 0 } else { !0 << (cap - w * 64) }, Relaxed); }
        s.live.store(0, Relaxed);
        s.low.store(0, Relaxed);
        s.kind.store(c as u8 + 1, Release);
        self.offer(i, c, true);
        Some(i)
    }
    /// Is there no block on page p of span i?
    fn bare(&self, i: usize, c: usize, p: usize) -> bool {
        let t = &TABLE[c];
        let (a, e) = (p * PAGE / t.size as usize, ((p * PAGE + PAGE - 1) / t.size as usize + 1).min(t.cap as usize));
        let mut k = a;
        while k < e { let m = (64 - k % 64).min(e - k); if get(&self.bit(i)[k / 64]) >> (k % 64) & (!0 >> (64 - m)) != 0 { return false; } k += m; }
        true
    }
    /// The bytes that are free again; None if this is not the start of a block.
    pub fn free(&self, a: usize) -> Option<usize> {
        let o = a.wrapping_sub(self.s.lo);
        if o >= self.top.load(Acquire) * SPAN { return None; }
        let (i, o) = (o / SPAN, o % SPAN);
        let (h, k) = self.owner(i);
        match k {
            NOTHING | MORE => None,
            FIRST => {
                if o != 0 { return None; }
                let n = self.span(i).len.load(Relaxed) as usize;
                for j in 0..n.div_ceil(SPAN) { self.soil(i + j, pages(0, ((n - j * SPAN) / PAGE).min(EACH))); self.leave(i + j); }
                drop(h);
                Some(n)
            }
            _ => {
                let c = k as usize - 1;
                let (s, t) = (self.span(i), &TABLE[c]);
                let k = (o as u64 * t.inv >> 32) as usize;
                let (w, b) = (&self.bit(i)[k / 64], 1u64 << (k % 64));
                if k * t.size as usize != o || k >= t.cap as usize || get(w) & b == 0 { return None; }
                w.store(get(w) & !b, Relaxed);
                let live = s.live.load(Relaxed);
                s.live.store(live - 1, Relaxed);
                if s.low.load(Relaxed) as usize > k / 64 { s.low.store((k / 64) as u16, Relaxed); }
                if live as u32 == t.cap { self.offer(i, c, true); }
                let mut m = 0;
                for p in o / PAGE..=(o + t.size as usize - 1) / PAGE { if self.bare(i, c, p) { m |= 1 << p; } }
                if m != 0 { self.soil(i, m); }
                Some(t.size as usize)
            }
        }
    }
    /// The block that this address belongs to, and its bytes
    pub fn block(&self, a: usize) -> Option<(usize, usize)> {
        let o = a.wrapping_sub(self.s.lo);
        if o >= self.top.load(Acquire) * SPAN { return None; }
        let (mut i, o) = (o / SPAN, o % SPAN);
        match self.span(i).kind.load(Acquire) {
            NOTHING => None,
            FIRST | MORE => { while i > 0 && self.span(i).kind.load(Acquire) == MORE { i -= 1; } let (b, n) = (self.s.lo + i * SPAN, self.span(i).len.load(Relaxed) as usize); (a - b < n).then_some((b, n)) }
            c => { let t = &TABLE[c as usize - 1]; let k = (o as u64 * t.inv >> 32) as usize; (k < t.cap as usize && get(&self.bit(i)[k / 64]) >> (k % 64) & 1 != 0).then(|| (self.s.lo + i * SPAN + k * t.size as usize, t.size as usize)) }
        }
    }
    pub fn size(&self, a: usize) -> Option<usize> { self.block(a).filter(|b| b.0 == a).map(|b| b.1) }
    /// Can the block have n bytes where it is, without holding on to much more than that? How many it had and has then.
    pub fn resize(&self, a: usize, n: usize) -> Option<(usize, usize)> {
        let o = self.size(a)?;
        if o <= MOST && self.span((a - self.s.lo) / SPAN).kind.load(Relaxed) != FIRST { return (n <= o && n * 2 > o).then_some((o, o)); }
        let _h = self.pool.hold();
        let i = (a - self.s.lo) / SPAN;
        let m = n.next_multiple_of(PAGE);
        if n <= MOST || m > o.next_multiple_of(SPAN) || m.next_multiple_of(SPAN) < o { return None; }
        // both ends are in the last span
        let (j, base) = ((m - 1) / SPAN, (m - 1) / SPAN * SPAN);
        let (p, q) = ((o - base) / PAGE, (m - base) / PAGE);
        if q > p { self.clean(i + j, pages(p, q)); } else if q < p { self.soil(i + j, pages(q, p)); }
        self.span(i).len.store(m as u32, Relaxed);
        Some((o, m))
    }
    fn drop(&self, i: usize, m: u16) { let mut p = 0; while p < EACH { if m >> p & 1 == 0 { p += 1; continue; } let q = p + (m >> p).trailing_ones() as usize; (self.s.empty)(self.s.lo + i * SPAN + p * PAGE, (q - p) * PAGE); p = q; } }
    /// Pages without a block that nobody has used since the last time are given back, and spans without one are there for any size again.
    pub fn sweep(&self) {
        for w in 0..self.top.load(Relaxed).div_ceil(64) {
            let mut f = get(&self.soiled[w]);
            while f != 0 {
                let i = w * 64 + f.trailing_zeros() as usize;
                f &= f - 1;
                let (_h, k) = self.owner(i);
                let s = self.span(i);
                let (d, go) = (s.dirty.load(Relaxed), s.dirty.load(Relaxed) & s.old.load(Relaxed));
                self.drop(i, go);
                s.dirty.store(d & !go, Relaxed);
                s.old.store(d & !go, Relaxed);
                if d == go { self.soiled[w].fetch_and(!(1 << (i % 64)), Relaxed); }
                if (1..=SIZES as u8).contains(&k) && s.live.load(Relaxed) == 0 { self.offer(i, k as usize - 1, false); let _p = self.pool.hold(); self.leave(i); }
            }
        }
    }
    /// `b` is a copy of the page at `a`: zeros where no block is. Takes no lock: nobody can write to the page meanwhile, so whoever gets a place on it
    /// now does so afterwards, and what was packed is thrown away then.
    pub unsafe fn holes(&self, a: usize, b: *mut u8) {
        let o = a.wrapping_sub(self.s.lo);
        if o >= self.top.load(Acquire) * SPAN { return; }
        let (i, p) = (o / SPAN, o % SPAN);
        match self.span(i).kind.load(Acquire) {
            NOTHING => std::ptr::write_bytes(b, 0, PAGE),
            FIRST | MORE => {}
            c => {
                let t = &TABLE[c as usize - 1];
                let n = t.size as usize;
                let (mut k, e) = (p / n, ((p + PAGE - 1) / n + 1).min(t.cap as usize));
                let taken = |k: usize| get(&self.bit(i)[k / 64]) >> (k % 64) & 1 != 0;
                while k < e {
                    if taken(k) { k += 1; continue; }
                    let from = k;
                    while k < e && !taken(k) { k += 1; }
                    let (x, y) = ((from * n).max(p) - p, (k * n).min(p + PAGE) - p);
                    std::ptr::write_bytes(b.add(x), 0, y - x);
                }
            }
        }
    }
    /// For measurements: blocks and bytes of each size, what is free on their pages, and pages that wait to be given back
    pub fn report(&self) -> String {
        let mut by = [[0usize; 3]; SIZES + 1];
        let mut dirty = 0;
        for i in 0..self.top.load(Relaxed) {
            let s = self.span(i);
            dirty += s.dirty.load(Relaxed).count_ones() as usize;
            match s.kind.load(Acquire) {
                NOTHING | MORE => {}
                FIRST => { let b = &mut by[SIZES]; b[0] += 1; b[1] += s.len.load(Relaxed) as usize; }
                k => { let c = k as usize - 1; let b = &mut by[c]; b[0] += s.live.load(Relaxed) as usize; b[1] += s.live.load(Relaxed) as usize * bytes(c); b[2] += (0..EACH).filter(|p| !self.bare(i, c, *p)).count() * PAGE; }
            }
        }
        let sum = |k: usize| by.iter().map(|b| b[k]).sum::<usize>();
        let mut o = format!("blok: {} blocks, {} KiB; small ones {} KiB on {} KiB of pages; {} pages without a block; {} spans\n", sum(0), sum(1) >> 10, (sum(1) - by[SIZES][1]) >> 10, sum(2) >> 10, dirty, self.top.load(Relaxed));
        for (c, b) in by.iter().enumerate() { if b[0] != 0 { o.push_str(&format!("  {:>6}: {:>7} blocks {:>6} KiB on {:>6} KiB\n", if c < SIZES { bytes(c).to_string() } else { "bigger".into() }, b[0], b[1] >> 10, b[2] >> 10)); } }
        o
    }
}

// ---- the one of this program ----
static mut B: Option<Blok> = None;
#[allow(static_mut_refs)]
#[inline(always)]
fn b() -> Option<&'static Blok> { unsafe { B.as_ref() } }
/// Before anybody else runs. Without it there is nothing in here, and `malloc` asks the allocator of the program.
pub fn provide(s: Space) { unsafe { B = Blok::new(s); } strict::ask(); }
#[inline] pub fn on() -> bool { b().is_some() }
#[inline] pub fn inside(a: usize) -> bool { b().is_some_and(|b| b.inside(a)) }
/// Where the block is, and how many bytes count for it
#[inline] pub fn alloc(n: usize, al: usize, zero: bool) -> (usize, usize) { let Some(b) = b() else { return (0, 0) }; if strict::on() { return strict::alloc(b, n, al, zero); } b.alloc(n, al, zero) }
#[inline] pub fn free(a: usize) -> Option<usize> { let b = b()?; if strict::on() { return strict::free(b, a); } b.free(a) }
#[inline] pub fn size(a: usize) -> Option<usize> { let b = b()?; if strict::on() { return strict::size(b, a); } b.size(a) }
#[inline] pub fn resize(a: usize, n: usize) -> Option<(usize, usize)> { if strict::on() { return None; } b()?.resize(a, n) }
pub unsafe fn holes(a: usize, to: *mut u8) { if let Some(b) = b() { b.holes(a, to); } }
pub fn report() -> String { b().map_or(String::new(), |b| b.report()) }
/// From time to time, in ns: twice as long as between two pictures or more, so that what comes and goes with each of them stays.
pub fn sweep(now: u64) { static LAST: AtomicU64 = AtomicU64::new(0); if let Some(b) = b() { if now.wrapping_sub(LAST.load(Relaxed)) > 100_000_000 { LAST.store(now, Relaxed); b.sweep(); } } }

/// TINYDROID_STRICT_HEAP=1, as in strict.rs: a block has 16 bytes or more in front of it and as many behind that nobody may write to, and what was given back
/// waits for a while, so that somebody who still writes to it is caught.
pub mod strict {
    use super::Blok;
    use std::collections::VecDeque;
    use std::sync::{atomic::*, Mutex};
    static ON: AtomicBool = AtomicBool::new(false);
    static LATER: Mutex<(VecDeque<(usize, usize)>, usize)> = Mutex::new((VecDeque::new(), 0));
    const LIVE: u64 = 0x6c69_7665_2062_6c6b;
    const DEAD: u64 = 0x6465_6164_2062_6c6b;
    const EDGE: u8 = 0xa5;
    const GONE: u8 = 0xdd;
    const SEEN: usize = 1 << 16;
    pub fn ask() { ON.store(std::env::var_os("TINYDROID_STRICT_HEAP").is_some(), Ordering::Relaxed); }
    #[inline(always)] pub fn on() -> bool { ON.load(Ordering::Relaxed) }
    fn end(s: String) -> ! { eprintln!("heap: {s}"); std::process::abort() }
    fn word(a: usize) -> *mut u64 { a as *mut u64 }
    /// In front: a mark that depends on the place, and the size; an edge fills the rest up to the block. Behind it nothing but edge
    pub fn alloc(b: &Blok, n: usize, al: usize, zero: bool) -> (usize, usize) {
        let front = al.max(16);
        let (p, all) = b.alloc(n + front + 16, al, false);
        if p == 0 { return (0, 0); }
        let u = p + front;
        unsafe {
            std::ptr::write_bytes(p as *mut u8, EDGE, front);
            std::ptr::write_bytes(u as *mut u8, if zero { 0 } else { 0xcd }, if zero { n } else { n.min(4096) });
            std::ptr::write_bytes((u + n) as *mut u8, EDGE, all - front - n);
            word(u - 16).write(LIVE ^ u as u64);
            word(u - 8).write(n as u64);
        }
        (u, all)
    }
    /// The block that starts at u for the app: where it does for us, all of its bytes, and those the app knows about
    fn known(b: &Blok, u: usize) -> Option<(usize, usize, usize)> {
        let (p, all) = b.block(u)?;
        if u & 15 != 0 || u < p + 16 { return None; }
        let (m, n) = unsafe { (word(u - 16).read(), word(u - 8).read() as usize) };
        if m == DEAD ^ u as u64 { return None; }
        if m != LIVE ^ u as u64 || n > all { // an address in the middle of a block is no block
            if (p + 16..p + 32).contains(&u) { end(format!("somebody wrote in front of block {u:x}: {m:x} {n:x}")); }
            return None;
        }
        Some((p, all, n))
    }
    pub fn size(b: &Blok, u: usize) -> Option<usize> { known(b, u).map(|k| k.2) }
    pub fn free(b: &Blok, u: usize) -> Option<usize> {
        let (p, all, n) = known(b, u)?;
        unsafe {
            let is = |a: usize, e: usize, v: u8| std::slice::from_raw_parts(a as *const u8, e - a).iter().position(|x| *x != v);
            if is(p, u - 16, EDGE).is_some() { end(format!("somebody wrote in front of block {u:x} of {n} bytes")); }
            if let Some(k) = is(u + n, p + all, EDGE) { end(format!("somebody wrote {k} bytes behind block {u:x} of {n} bytes")); }
            std::ptr::write_bytes(u as *mut u8, GONE, n.min(SEEN));
            word(u - 16).write(DEAD ^ u as u64);
            let mut l = LATER.lock().unwrap();
            l.0.push_back((p, u));
            l.1 += all;
            while l.0.len() > 8192 || l.1 > 16 << 20 {
                let Some((p, u)) = l.0.pop_front() else { break };
                let n = word(u - 8).read() as usize;
                l.1 -= b.size(p).unwrap_or(0);
                if word(u - 16).read() != DEAD ^ u as u64 { end(format!("the head of block {u:x} was written to after it had been given back")); }
                if let Some(k) = is(u, u + n.min(SEEN), GONE) { end(format!("block {u:x} of {n} bytes was written to at {k} after it had been given back")); }
                b.free(p);
            }
        }
        Some(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn table(n: usize) -> usize { let v = vec![0u64; n / 8 + 16].leak(); (v.as_ptr() as usize).next_multiple_of(64) }
    fn made(n: usize) -> Blok {
        let v = vec![0u8; n + SPAN].leak();
        // what is opened a second time or emptied while somebody uses it is seen by its contents
        Blok::new(Space { lo: (v.as_ptr() as usize).next_multiple_of(SPAN), len: n, open: |_, _| true, empty: |a, n| unsafe { std::ptr::write_bytes(a as *mut u8, 0, n) }, table, grow: |_, _| true }).unwrap()
    }
    fn fill(a: usize, n: usize, v: u8) { unsafe { std::ptr::write_bytes(a as *mut u8, v, n); } }
    fn is(a: usize, n: usize, v: u8) -> bool { unsafe { std::slice::from_raw_parts(a as *const u8, n) }.iter().all(|x| *x == v) }
    #[test]
    fn sizes_waste_an_eighth_at_most() {
        for n in 1..=MOST { let s = bytes(class(n)); assert!(s >= n && s % 16 == 0 && (s - n < 16 || (s - n) * 8 <= n), "{n} gets {s}"); }
        for c in 0..SIZES { assert_eq!(class(bytes(c)), c); for o in 0..SPAN { assert_eq!(o as u64 * TABLE[c].inv >> 32, (o / bytes(c)) as u64); } }
        assert_eq!((bytes(SIZES - 1), class(0)), (MOST, 0));
    }
    /// Blocks are where nobody else is, keep what is in them, and everything is gone in the end; with several threads that give back what others took.
    #[test]
    fn many_at_once() {
        let b = made(256 << 20);
        let shared: std::sync::Mutex<Vec<(usize, usize, u8)>> = Default::default();
        let stop = AtomicBool::new(false);
        std::thread::scope(|t| {
            let l: Vec<_> = (1..5u64).map(|s| { let (b, shared) = (&b, &shared); t.spawn(move || {
                let mut k = s * 0x9e37_79b9_7f4a_7c15;
                let mut next = || { k ^= k << 13; k ^= k >> 7; k ^= k << 17; k as usize };
                let mut mine: Vec<(usize, usize, u8)> = vec![];
                for _ in 0..60_000 {
                    match next() % 8 {
                        0..=2 => {
                            let n = match next() % 100 { 0 => next() % 400_000, 1..=5 => next() % 40_000, _ => next() % 600 };
                            let al = if next() % 10 == 0 { 1 << next() % 17 } else { 16 };
                            let zero = n > SPAN && next() % 2 == 0;
                            let (a, all) = b.alloc(n, al, zero);
                            assert!(a != 0 && a % al == 0 && all >= n && b.size(a) == Some(all));
                            if zero { assert!(is(a, n, 0)); }
                            let v = next() as u8;
                            fill(a, n, v);
                            mine.push((a, n, v));
                        }
                        4 if !mine.is_empty() => { let i = next() % mine.len(); let (a, n, v) = mine[i]; let m = n + n / 3; if let Some((_, all)) = b.resize(a, m) { assert!(all >= m && is(a, n, v)); fill(a, m, v); mine[i].1 = m; } }
                        5 if !mine.is_empty() => { let x = mine.swap_remove(next() % mine.len()); shared.lock().unwrap().push(x); }
                        6 => { let x = shared.lock().unwrap().pop(); mine.extend(x); }
                        _ if !mine.is_empty() => { let (a, n, v) = mine.swap_remove(next() % mine.len()); assert!(is(a, n, v)); if n > 16 { assert_eq!(b.free(a + 8), None); } assert!(b.free(a).is_some()); }
                        _ => {}
                    }
                }
                shared.lock().unwrap().extend(mine);
            }) }).collect();
            t.spawn(|| while !stop.load(Relaxed) { b.sweep(); std::thread::yield_now(); });
            let l: Vec<_> = l.into_iter().map(|h| h.join()).collect();
            stop.store(true, Relaxed);
            assert!(l.iter().all(|r| r.is_ok()));
        });
        for (a, n, v) in shared.into_inner().unwrap() { assert!(is(a, n, v)); assert!(b.free(a).is_some()); }
        b.sweep();
        b.sweep();
        assert!((0..256).all(|w| get(&b.used[w]) == 0 && get(&b.soiled[w]) == 0));
        assert!(is(b.s.lo, b.top.load(Relaxed) * SPAN, 0), "a page was not given back");
    }
    #[test]
    fn what_is_wrong_does_no_harm() {
        let b = made(4 << 20);
        let (x, y) = (b.alloc(24, 16, false).0, b.alloc(100_000, 16, false).0);
        for a in [0, x + 8, x + 32, y + 4096, y + SPAN, y + 3 * SPAN, b.s.lo + (4 << 20), usize::MAX] { assert_eq!(b.free(a), None, "{a:x}"); }
        assert_eq!((b.free(x), b.free(x)), (Some(32), None));
        assert!(b.free(y).is_some() && b.free(y).is_none());
        assert_eq!(b.alloc(5 << 20, 16, false), (0, 0));
        // the lowest place comes first
        let l: Vec<usize> = (0..300).map(|_| b.alloc(200, 16, false).0).collect();
        b.free(l[250]);
        b.free(l[3]);
        assert_eq!((b.alloc(200, 16, false).0, b.alloc(200, 16, false).0), (l[3], l[250]));
    }
    #[test]
    fn a_packed_page_keeps_only_its_blocks() {
        let b = made(16 << 20);
        for n in [16, 24, 48, 144, 700, 3000, 5000, 20_000] {
            let l: Vec<(usize, usize)> = (0..200).map(|_| b.alloc(n, 16, false)).collect();
            for (a, all) in &l { fill(*a, *all, 0xee); }
            for x in l.iter().step_by(3) { b.free(x.0); }
            let mut p = [0u8; PAGE];
            for page in l.iter().map(|x| x.0 & !(PAGE - 1)) {
                unsafe { std::ptr::copy_nonoverlapping(page as *const u8, p.as_mut_ptr(), PAGE); b.holes(page, p.as_mut_ptr()); }
                for (k, v) in p.iter().enumerate() { if b.block(page + k).is_some() { assert_eq!(*v, 0xee); } else { assert_eq!(*v, 0, "{n}: {k}"); } }
            }
            for x in l { b.free(x.0); }
        }
    }
    /// Each in a process of its own, because the first mistake ends it.
    #[test]
    fn strict_finds_mistakes() {
        for (how, says) in [("0", "1 passed"), ("1", "wrote 0 bytes behind block"), ("2", "in front of block"), ("3", "written to at 5 after")] {
            let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["a64::blok::tests::mistake", "--exact", "--ignored", "--nocapture"]).env("BLOK_MISTAKE", how).output().unwrap();
            let s = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            assert!(s.contains(says) && o.status.success() == (how == "0"), "{how}: {s}");
        }
    }
    #[test]
    #[ignore]
    fn mistake() {
        let Ok(how) = std::env::var("BLOK_MISTAKE") else { return };
        let b = made(64 << 20);
        for n in [0, 1, 24, 200, 5000, 70_000] { for al in [16, 64, 4096] {
            let (u, _) = strict::alloc(&b, n, al, false);
            assert!(u != 0 && u % al == 0 && strict::size(&b, u) == Some(n));
            fill(u, n, 1);
            let at = |a: usize| unsafe { *(a as *mut u8) = 7 };
            if how == "1" { at(u + n); }
            if how == "2" { at(u - 1 - 8 * (al == 64) as usize); }
            assert!(strict::free(&b, u).is_some() && strict::free(&b, u).is_none());
            if how == "3" && n > 5 { at(u + 5); }
        } }
        for _ in 0..9000 { let u = strict::alloc(&b, 40, 16, false).0; strict::free(&b, u); }
    }
    /// `cargo test --profile quick -p tinydroid-core blok -- --ignored --nocapture`: ns for malloc and free together
    #[test]
    #[ignore]
    fn how_long() {
        let b = made(512 << 20);
        let run = |name: &str, take: &dyn Fn(usize) -> usize, give: &dyn Fn(usize, usize)| {
            let mut k = 88172645463325252u64;
            let mut next = || { k ^= k << 13; k ^= k >> 7; k ^= k << 17; k as usize };
            let mut l: Vec<(usize, usize)> = (0..200_000).map(|_| { let n = 16 + next() % 200; (take(n), n) }).collect();
            let t = std::time::Instant::now();
            for _ in 0..5_000_000 { let n = 16 + next() % 200; give(take(n), n); }
            let a = t.elapsed();
            let t = std::time::Instant::now();
            for _ in 0..5_000_000 { let i = next() % l.len(); let n = 16 + next() % 200; give(l[i].0, l[i].1); l[i] = (take(n), n); }
            println!("{name}: {:.1} ns one after the other, {:.1} ns among 200000 blocks", a.as_nanos() as f64 / 5e6, t.elapsed().as_nanos() as f64 / 5e6);
        };
        // the allocator of these tests looks at every block, so not that one; with a head in front as it was before
        extern "C" { fn malloc(n: usize) -> usize; fn free(a: usize); }
        run("system", &|n| unsafe { let p = malloc(n + 32); *(p as *mut [usize; 2]) = [n, p]; p }, &|a, _| unsafe { *(a as *mut usize).add(1) = 0; free(a) });
        run("blok", &|n| b.alloc(n, 16, false).0, &|a, _| { b.free(a); });
        // what a packer needs to know of a page whose blocks are half gone, and what it would cost to write zeros into each block that goes
        let l: Vec<usize> = (0..100_000).map(|_| b.alloc(64, 16, false).0).collect();
        for x in l.iter().step_by(2) { b.free(*x); }
        let mut p = [1u8; PAGE];
        let t = std::time::Instant::now();
        for x in l.iter().step_by(64) { unsafe { b.holes(x & !(PAGE - 1), p.as_mut_ptr()); } }
        println!("holes: {:.0} ns for a page", t.elapsed().as_nanos() as f64 / l.len().div_ceil(64) as f64);
        let t = std::time::Instant::now();
        for x in l.iter().step_by(2) { fill(std::hint::black_box(*x), 64, 0); }
        println!("zeros: {:.1} ns for a block of 64 bytes that is not packed", t.elapsed().as_nanos() as f64 / (l.len() / 2) as f64);
    }
}
