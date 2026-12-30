//! Memory that nobody has looked at for a while stays in the process, but packed: a third of its
//! size. It is what phones do with zram for all processes together; done from the inside it needs
//! no privileges, and it knows the memory it deals with: the program's heap (classes, native
//! blocks, pictures), the Java heap, what native code has mapped (stacks, data of libraries), and its big blocks.
//!
//! Two hands go round over the pages. The first takes away the right to access a page. Whoever
//! still needs the page gets a fault, `fault` gives the right back, and the page is left alone for
//! some rounds. The second hand follows half a round later: what is still locked was not used in
//! all that time, so it packs it and drops the page. The next access unpacks it.
//!
//! Most of what comes back is looked at once: a class, a list, a file that is written out. So a page is only lent at first:
//! it may be read, its packed copy stays, and a moment later it is dropped again without any work. Who comes back for it soon,
//! or writes to it, gets it for good.
//!
//! What nobody has asked for in half a minute is packed once more, now four pages together and as small as it gets (`press`): that takes
//! a millisecond, and three times as long to undo, so it waits until there is time, and pages that come and go never get there.
//!
//! The kernel does not take faults when a system call reads or writes locked memory, it returns
//! an error. So whoever hands memory to the kernel opens its pages first (`touch`); on Linux the C
//! functions through which buffers get there are ours (unix/page.rs).
//!
//! One thread runs the device, but the C library may start others (name lookups). A page
//! therefore opens only when its contents are complete, and a lock guards the tables. Nothing in
//! here may touch the heap itself, or allocate.
//!
//! Where there is another processor the second hand has a thread of its own (`follow`): packing is what takes most of the time. The first one stays
//! with the device, which knows when nobody is in a call of the system with memory that may not go away. What the second one packs nobody may use
//! at that time, whether it does so here or there.
use crate::os::page;
use tinydroid_core::pack::{heap, done, pack, press, sum, unpack, unpack_many, Seqs, Work, MANY, PAGE, SLACK};
use std::sync::atomic::*;

const RANGE: usize = 1 << 18; // pages for each of the two heaps, for the guest's mappings, for its big blocks (ghost.rs), for the heap that it has reserved a place for itself, and for its other blocks (a64/blok.rs)
const RANGES: usize = 6;
/// Where blocks of the app are: what is between them need not be kept
const BLOK: usize = 5;
// what a page is, in the low two bits
const OPEN: u8 = 0;
const LOCKED: u8 = 1;
const PACKED: u8 = 2;
const EMPTY: u8 = 3; // locked, nothing but zeros
/// Above that: how many rounds the first hand passes an open page by.
const HEAT: u8 = 4;
const HOTTEST: u8 = 7 * HEAT;
const HOT: u8 = 0x1c; // the bits of the heat
/// Above that a photo comes back although it could be drawn from what is packed: in one round of the first hand somebody has wanted it more often.
const OFTEN: u8 = 5 * HEAT;
/// So many pages of it for each time that it is drawn
const GENTLE: usize = 128;
/// Pages of the guest: may only be read; come back from a file when they are dropped; are looked after at all.
const RO: u8 = 0x20;
const FILE: u8 = 0x40;
const MINE: u8 = 0x80;
const FLAGS: u8 = RO | FILE | MINE;
/// Pages of the heaps and of big blocks, which are never read-only by themselves: lent. Nobody wrote to them so far, and they are
/// still in the store.
const COPY: u8 = RO;
/// So many of them may be there at the same time.
const OUT: usize = 2048;
/// So long may one step pack: half of the time between two pictures. What is left has to wait for the next one.
const DOSE: std::time::Duration = std::time::Duration::from_millis(8);
/// So many pages are remembered that were needed when a rest ended.
const WOKE: usize = 2048;
/// So many of them come back at a time, and so long after the ones before: that is a sixth of a picture's time.
const SOME: usize = 256;
const EVERY: u64 = 8_000_000;
/// So long somebody has to come for a photo that was just decoded
const WAIT: u64 = 300_000_000;
/// And for so long is learned which ones those are.
const LEARN: u64 = 400_000_000;
/// Neighbours that come back with one call
const ROW: usize = 16;
const GUEST: usize = 2 * RANGE;
/// Can page i be lent?
#[inline(always)]
fn lends(i: usize) -> bool { !matches!(i / RANGE, 2 | 4) }
/// What a fault costs besides what is done about it: the way into the kernel, to us, and back. Measured (`price`): a page that was only
/// locked is back after about 4 us, one that was packed after 12 to 17, and its lock makes others wait: with four threads at once three to four times as long
const FAULT: u64 = 4_000;
/// Pages that do not get smaller than this stay as they are.
const MOST: usize = 2944;

// ---- the packed pages: chunks that are filled from the front with places as long as what is in them. What goes leaves a hole; `tidy` moves what is left
// of the emptiest chunk to the others. A place starts with a word about it and the numbers of its pages, one or up to MANY ----
const CHUNK: usize = 32 << 10;
const CHUNKS: usize = 1 << 13;
const NONE: u16 = u16::MAX;
/// Where a page is: the place in units of four bytes, and above that which one of the pages there it is.
const WHERE: u32 = (1 << 26) - 1;
#[derive(Clone, Copy)]
struct Chunk { fill: u16, dead: u16, next: u16 }
struct Store { mem: *mut u8, chunks: *mut Chunk, top: u16, spare: u16, open: [u16; 4], bytes: usize, held: usize, dead: usize, busy: [u32; MANY], group: (u32, usize), four: *mut u8, seqs: *mut Seqs }
/// What packs pages of the Java heap once there are MANY_JAVA of them (`own_way`): a dictionary, among other things. It never changes and never goes away
static OWN: AtomicPtr<heap::Own> = AtomicPtr::new(std::ptr::null_mut());
/// 8 MB. Less than that would hardly save what the dictionary and its tables take, 140 KB
const MANY_JAVA: usize = 2048;
/// Is page i one of the Java heap, and is there a dictionary?
fn own(i: usize) -> Option<&'static heap::Own> { if i / RANGE != 1 { return None; } unsafe { OWN.load(Ordering::Acquire).as_ref() } }
/// Where page i is in the Java heap
fn base(i: usize) -> u32 { (i % RANGE * PAGE) as u32 }
/// Packs page i, whose contents are at `s`, on its own and quickly
unsafe fn small(i: usize, s: *mut u8, o: *mut u8, most: usize) -> Option<usize> { match own(i) { Some(w) => heap::quick(w, s, base(i), o, most), None => pack(s, o, most) } }

/// The word: length in units of four bytes (12 bits), how many pages less one (2), which of them are still here (4), whether there was no use in pressing it (1), second in which somebody last asked for one (13)
#[derive(Clone, Copy)]
struct Head(u32);
const TRIED: u32 = 1 << 18;
impl Head {
    fn size(self) -> usize { (self.0 & 0xfff) as usize * 4 }
    fn n(self) -> usize { (self.0 >> 12 & 3) as usize + 1 }
    fn live(self) -> u32 { self.0 >> 14 & 15 }
    /// For how many seconds has nobody asked?
    fn age(self, sec: u32) -> u32 { sec.wrapping_sub(self.0 >> 19) & 0x1fff }
    fn tried(self) -> bool { self.0 & TRIED != 0 }
    /// How much of the place is lost if only these pages are left in it? One of four may be missing for free
    fn lost(self, live: u32) -> usize { let (r, n) = (live.count_ones() as usize, self.n()); if r * 3 >= n * 2 { 0 } else { self.size() * (n - r) / n } }
}
impl Store {
    unsafe fn ch(&self, i: u16) -> &'static mut Chunk { &mut *self.chunks.add(i as usize) }
    unsafe fn place(&self, at: u32) -> *mut u8 { self.mem.add((at & WHERE) as usize * 4) }
    unsafe fn head(&self, at: u32) -> Head { Head((self.place(at) as *const u32).read()) }
    /// Somebody asked for it now
    unsafe fn touch(&self, at: u32, sec: u32) { let p = self.place(at) as *mut u32; p.write(p.read() & 0x7ffff | sec << 19); }
    /// Room for so many bytes: where, u32::MAX if there is none
    unsafe fn room(&mut self, size: usize) -> u32 {
        let fits = |s: &Store, i: u16| i != NONE && s.ch(i).fill as usize + size <= CHUNK - SLACK;
        let k = match (0..self.open.len()).find(|k| fits(self, self.open[*k])) { Some(k) => k, None => {
            // the fullest one is closed
            let k = (0..self.open.len()).max_by_key(|k| if self.open[*k] == NONE { usize::MAX } else { self.ch(self.open[*k]).fill as usize }).unwrap();
            let mut i = self.spare;
            if i != NONE { self.spare = self.ch(i).next; } else { if self.top as usize >= CHUNKS { return u32::MAX; } i = self.top; self.top += 1; }
            // the system has no memory left: then this page stays as it is
            if !page::commit(self.mem as usize + i as usize * CHUNK, CHUNK) { self.ch(i).next = self.spare; self.spare = i; return u32::MAX; }
            *self.ch(i) = Chunk { fill: 0, dead: 0, next: NONE };
            self.held += CHUNK;
            self.open[k] = i;
            k
        } };
        let i = self.open[k];
        let c = self.ch(i);
        let at = (i as usize * CHUNK + c.fill as usize) / 4;
        c.fill += size as u16;
        self.bytes += size;
        at as u32
    }
    /// Place for n bytes of the pages `who`. `best`: they do not get any smaller
    unsafe fn put(&mut self, who: &[u32], d: *const u8, n: usize, sec: u32, best: bool) -> u32 {
        let k = who.len();
        let size = (4 + 4 * k + n + 3) & !3;
        let at = self.room(size);
        if at == u32::MAX { return at; }
        let p = self.place(at) as *mut u32;
        // (`press` has nothing to offer to a page of a photo)
        p.write((size / 4) as u32 | (k as u32 - 1) << 12 | ((1 << k) - 1) << 14 | if best || k == 1 && done(d) { TRIED } else { 0 } | sec << 19);
        for (j, w) in who.iter().enumerate() { p.add(1 + j).write(*w); }
        std::ptr::copy_nonoverlapping(d, p.add(1 + k) as *mut u8, n);
        at
    }
    /// The contents of a page. SLACK bytes behind it may be written, too. `all`: the others of its place will be needed next
    unsafe fn get(&mut self, at: u32, to: *mut u8, all: bool) {
        let (h, p, k) = (self.head(at), self.place(at), (at >> 26) as usize);
        let d = p.add(4 + 4 * h.n());
        if h.n() == 1 {
            if heap::ours(d) { heap::unpack(OWN.load(Ordering::Acquire), d, base((p.add(4) as *const u32).read() as usize), to); } else { unpack(d, to); }
            return;
        }
        if self.group.0 != at & WHERE || self.group.1 <= k {
            let want = if all { h.n() } else { k + 1 };
            unpack_many(d, self.four, h.n(), want, self.seqs);
            self.group = (at & WHERE, want);
        }
        std::ptr::copy_nonoverlapping(self.four.add(k * PAGE), to, PAGE);
    }
    /// A page does not need what is there any more.
    unsafe fn free(&mut self, at: u32) { let h = self.head(at); self.leave(at & WHERE, h.live() & !(1 << (at >> 26))); }
    /// Only the pages `live` of this place are still needed.
    unsafe fn leave(&mut self, at: u32, live: u32) {
        let (h, p) = (self.head(at), self.place(at) as *mut u32);
        p.write(h.0 & !(15 << 14) | live << 14);
        for b in self.busy.iter_mut() { if *b & WHERE == at { *b = u32::MAX; } }
        let more = h.lost(live) - h.lost(h.live());
        self.dead += more;
        self.bytes -= more;
        if live == 0 && self.group.0 == at { self.group.0 = u32::MAX; }
        let i = (at as usize * 4 / CHUNK) as u16;
        let c = self.ch(i);
        c.dead += more as u16;
        if c.dead == c.fill {
            self.dead -= c.fill as usize;
            // nothing is left in it
            if self.open.contains(&i) { (c.fill, c.dead) = (0, 0); return; }
            c.next = self.spare;
            self.spare = i;
            self.held -= CHUNK;
            page::drop(self.mem as usize + i as usize * CHUNK, CHUNK);
        }
    }
    /// The chunk with the biggest holes, if they are worth it
    unsafe fn worst(&self) -> u16 {
        let mut b = (CHUNK / 32, NONE);
        for i in 0..self.top { let c = self.ch(i); if c.dead as usize > b.0 && c.dead < c.fill && !self.open.contains(&i) { b = (c.dead as usize, i); } }
        b.1
    }
}

/// A big block of the app that holds a picture of a video, as its own decoder keeps some for each player: such a block is used as a whole or not at all. So all of it is locked
/// at once, and opens at once when somebody comes for it, which costs one fault instead of fifty. That is cheap enough to ask twice a second, and what nobody wants in that
/// time goes to the packer: players that wait give their memory back within a second or so.
#[derive(Clone, Copy, Default)]
struct Frame { i: usize, /* pages; 0: nothing here */ n: usize, /* does it look like a picture, and is it locked to see whether somebody comes? */ picture: bool, asked: bool, /* when to look again (`clock`) */ at: u64, /* how many pages were locked, and how long it is left alone after somebody came: only for what is no picture */ locked: usize, pause: u64 }
/// So many of them are looked after. Others are pages like all others
const FRAMES: usize = 64;
/// Blocks from here on, in pages (ghost.rs has none that is smaller)
const LARGE: usize = tinydroid_core::ghost::BIG / PAGE;
struct Cold {
    lo: [usize; RANGES], n: [usize; RANGES],
    st: *mut u8, at: *mut u32,
    first: usize, second: usize, // the hands
    walked: usize, seen: (u64, u64, u64), slow: u64, // since the last look at how well it goes
    warm: u8, swept: u64, // for so many rounds a page that somebody came back for is left alone; the part of `pain` that the collector had
    pain: u64, since: u64, // what all of this has cost the app since then (ns), and when that was
    last: u64,
    buf: *mut u8, inc: *mut u8, // a packed or unpacked page; which pages are there
    store: Store,
    count: Count,
    odd: (usize, i32, u32),
    redo: usize, // the next page of the Java heap that may have been packed before there was a dictionary; usize::MAX: none, or there is no dictionary yet
    third: usize, old: bool, wait: u64, born: std::time::Instant, work: *mut u8, // where `press` is on its way round, whether it has met something on it that will be old enough some time, when it is to look again; memory it works with
    out: [u32; OUT], lent: usize, tail: usize, mark: usize, // the pages that are lent, how many there were, how many of them are back, and how many there were a step ago
    here: [u32; RANGES], was: [u32; RANGES], // pages in memory that the first hand has met on its way round so far, and those of the last one
    eager: [(usize, usize, u64); 16], // blocks that go first: from which page on, how many are left, and from when on (`clock`)
    woke: [u32; WOKE], wokes: usize, learn: u64, wakes: u32, due: [u32; WOKE], dues: (usize, usize), due_at: u64, // what was needed when the last rest ended, until when that is written down (0: it is not), and how many rests there were; what was needed the last time, which part of that has not come back yet, and when the next ones do
    frames: [Frame; FRAMES], // pictures that a decoder of the app keeps
    owe: usize, hand: (usize, usize), toil: u64, busy: u64, // of the second hand on its own thread: so many pages it has to look at, those from here to there it packs at this moment, how long it has worked (ns), and how long in this round, without what `press` took
}
/// Since the start: faults on locked pages, pages packed, unpacked, lent to the collector, lent to others, dropped as empty, not worth it; steps of the hands; back before anybody asked, at the end of a rest; pressed, taken out of the middle of what was pressed, us that pressing took.
#[derive(Clone, Copy, Default, Debug)]
pub struct Count { pub faults: u64, pub packed: u64, pub unpacked: u64, pub scanned: u64, /* seen by the collector, but not opened */ pub looked: u64, pub lent: u64, pub empty: u64, pub hard: u64, pub steps: u64, pub slow: u64, pub woken: u64, pub read: u64, pub pressed: u64, pub apart: u64, pub pressing: u64, /* ms of the thread that packs */ pub toil: u64, /* us that all of this has cost whoever uses the memory: faults, and the steps */ pub pain: u64 }

static mut C: *mut Cold = std::ptr::null_mut();
static ON: AtomicBool = AtomicBool::new(false);
static LOCK: AtomicI32 = AtomicI32::new(0);
/// The collector is at work: it needs every page, but only once, and most of them only to read.
static SCAN: AtomicBool = AtomicBool::new(false);
/// One step of a collection that takes many: the pages it was lent come back with the next step of the hands, or at the end.
pub fn peek(on: bool) { if ON.load(Ordering::Relaxed) { SCAN.store(on, Ordering::Relaxed); } }
pub fn scan(on: bool) {
    if !ON.load(Ordering::Relaxed) { return; }
    SCAN.store(on, Ordering::Relaxed);
    if on { return; }
    hold();
    unsafe { let c = &mut *C; c.collect(c.lent); }
    release();
}

/// The same in parts: pages that lie alone take as long as a system call each, and there can be more than a thousand of them. For at most `most` ns; true: none are left.
pub fn back(most: u64) -> bool {
    if !ON.load(Ordering::Relaxed) { return true; }
    hold();
    let all = unsafe { let c = &mut *C; c.collect_for(c.lent, std::time::Duration::from_nanos(most)) };
    release();
    all
}

/// How many threads are in a function of the C library that hands its own memory to the kernel, files that a name is looked up in for instance, and
/// since when a step has had to wait for that. The kernel does not ask us for a page: it says EFAULT, and the name does not exist. `malloc` only reads
/// the head of a block that fits, so a page may still be lent, for reading, when the kernel writes to it.
static BLIND: AtomicU32 = AtomicU32::new(0);
static SINCE: AtomicU64 = AtomicU64::new(0);
/// Names of a network that is not there take half a minute: nobody waits that long with packing. By then the files have been read.
const PATIENCE: u64 = 5_000_000_000;
/// From now on, until this is dropped, whoever needs a page gets it for good, and nothing is locked.
#[cfg_attr(windows, allow(dead_code))]
pub struct Blind;
#[cfg_attr(windows, allow(dead_code))]
pub fn blind() -> Blind {
    BLIND.fetch_add(1, Ordering::SeqCst);
    if on() { hold(); unsafe { let c = &mut *C; c.collect(c.lent); } release(); }
    Blind
}
impl Drop for Blind { fn drop(&mut self) { BLIND.fetch_sub(1, Ordering::SeqCst); } }

fn hold() {
    let me = page::me();
    if LOCK.load(Ordering::Relaxed) == me { page::die("cold memory: touched the heap while holding its lock\n"); }
    // whoever has it may not have a processor at the moment
    if LOCK.compare_exchange(0, me, Ordering::Acquire, Ordering::Relaxed).is_ok() { return; }
    WAITS.fetch_add(1, Ordering::Relaxed);
    let mut n = 0u32;
    while LOCK.compare_exchange_weak(0, me, Ordering::Acquire, Ordering::Relaxed).is_err() { n += 1; if n < 200 { std::hint::spin_loop(); } else { std::thread::yield_now(); } }
    WAITS.fetch_sub(1, Ordering::Relaxed);
}
/// So many threads wait for the lock.
static WAITS: AtomicU32 = AtomicU32::new(0);
/// Can nobody but whoever asks for page i touch it now? For most of the Java heap that is so: only he who has the lock of the device goes there. On Windows
/// the others need not stop for such a page while it is filled, and that takes five times as long as all the rest.
fn private(i: usize) -> bool { i / RANGE == 1 && tinydroid_core::heap::private((i % RANGE * PAGE) >> tinydroid_core::heap::RSHIFT) }
/// For whoever takes the lock again and again: between two times those who wait get it. Without this he is always faster than they are
fn after_others() { let mut n = 0; while WAITS.load(Ordering::Relaxed) != 0 && n < 2000 { n += 1; std::hint::spin_loop(); } hold(); }
fn release() { LOCK.store(0, Ordering::Release); }
/// Is this thread in the middle of the tables? If it left them now nobody else would ever get at them.
pub fn mine() -> bool { on() && LOCK.load(Ordering::Relaxed) == page::me() }
impl Cold {
    /// Number of the page at this address
    fn index(&self, a: usize) -> Option<usize> { (0..RANGES).find(|k| a >= self.lo[*k] && a - self.lo[*k] < self.n[*k] * PAGE).map(|k| k * RANGE + (a - self.lo[k]) / PAGE) }
    fn addr(&self, i: usize) -> usize { self.lo[i / RANGE] + i % RANGE * PAGE }
    /// Let everybody use page i. False if it has been open for some time.
    unsafe fn open(&mut self, i: usize) -> bool {
        #[cfg(feature = "trace")]
        if TRAIL.on() { if let Some(r) = self.step_on(i) { return r; } }
        let s = self.st.add(i);
        let f = *s & FLAGS;
        if i >= GUEST && f & MINE == 0 { return false; }
        if lends(i) && f & COPY != 0 {
            // somebody writes to it after all
            self.store.free(*self.at.add(i));
            if !page::protect(self.addr(i), PAGE, 3) { page::die("cold memory: cannot open pages\n"); }
            *s = f & !COPY | if SCAN.load(Ordering::Relaxed) { 0 } else { self.warm } | OPEN;
            return true;
        }
        let p = if f & RO != 0 { 1 } else { 3 };
        let heat = if SCAN.load(Ordering::Relaxed) { 0 } else { HEAT };
        if self.learn != 0 && *s & 3 != OPEN && heat != 0 && f & FILE == 0 && self.wokes < WOKE { self.again(i); }
        match *s & 3 {
            OPEN => {
                // what is mapped fills its pages itself. Nobody else knows about blocks of the app
                if page::LAZY && i >= GUEST && i / RANGE != BLOK { return false; }
                // never used so far, or given back: Windows wants to be asked for every page
                let mut n = 1;
                while n < 16 && (i + n) % 16 != 0 && *s.add(n) & (MINE | 3) == f & MINE | OPEN { n += 1; }
                if page::missing(self.addr(i), n) { return true; }
                // Another thread was faster. If that was not it, the next tries come from the same thread with the same address; two threads can meet at
                // a page twice, but hardly more often without a fault anywhere else in between
                let me = page::me();
                self.odd = (i, me, if (self.odd.0, self.odd.1) == (i, me) { self.odd.2 + 1 } else { 0 });
                return self.odd.2 < 3;
            }
            // threads that draw can meet at the same page, many times: that says nothing about the next time
            LOCKED | EMPTY | PACKED if self.odd.1 != 0 => { self.odd.1 = 0; return self.open(i); }
            LOCKED if self.all_of_it(i) => {}
            LOCKED => {
                self.pain += FAULT;
                // what follows was locked with it and is often needed next; it stays under watch
                let mut n = 1;
                while n < 8 && (i + n) % RANGE != 0 && i % RANGE + n < self.n[i / RANGE] && *s.add(n) & !HOT == f | LOCKED { *s.add(n) = f | OPEN; n += 1; }
                if !page::protect(self.addr(i), n * PAGE, p) { for k in 0..n { if !page::protect(self.addr(i + k), PAGE, p) && k == 0 { page::die("cold memory: cannot open pages\n"); } } }
                *s = f | ((*s & HOT) + if heat != 0 { self.warm } else { 0 }).min(HOTTEST) | OPEN;
                self.count.faults += 1;
            }
            EMPTY => {
                if !page::renew(self.addr(i), p) { page::die("cold memory: cannot open pages\n"); }
                *s = f | heat | OPEN;
                self.count.faults += 1;
            }
            // Pages of a picture come back with their neighbours: whoever reads it or writes the next one there needs them, too, and a fault costs ten times as much as what is in the page
            _ if heat != 0 && self.frame(i).is_some_and(|k| self.frames[k].picture) => {
                let t = std::time::Instant::now();
                let k = self.frame(i).unwrap();
                let (from, to) = (self.frames[k].i, self.frames[k].i + self.frames[k].n);
                let (mut a, mut e) = (i, i + 1);
                while a > from && a % ROW != 0 && *self.st.add(a - 1) & (FLAGS | 3) == f | PACKED { a -= 1; }
                while e < to && e % ROW != 0 && *self.st.add(e) & (FLAGS | 3) == f | PACKED { e += 1; }
                self.bring(a, e - a, 3);
                for j in a..e { *self.st.add(j) = f | HOTTEST | OPEN; }
                self.count.unpacked += (e - a) as u64;
                self.pain += FAULT + t.elapsed().as_nanos() as u64;
            }
            _ => {
                let t = std::time::Instant::now();
                let at = *self.at.add(i);
                let (h, sec) = (self.store.head(at), self.sec());
                self.store.get(at, self.buf, heat == 0);
                // the collector comes back again and again: then these pages are not as cold as they seemed to be, and are packed alone the next time
                let often = h.n() > 1 && heat == 0 && (8..self.long()).contains(&h.age(sec));
                let look = lends(i) && (heat == 0 && !often || heat != 0 && *s & HOT == 0) && BLIND.load(Ordering::SeqCst) == 0;
                if !often { self.store.touch(at, sec); }
                // the kernel may write to a locked page: nobody sees it before it is complete
                if !page::bring(self.addr(i), self.buf, if look { 1 } else { p }, private(i)) { page::die("cold memory: cannot bring a page back\n"); }
                if look {
                    // who comes again within three rounds needs it; the collector does not count
                    *s = f | COPY | if heat == 0 { *s & HOT } else { self.warm } | OPEN;
                    if heat == 0 { self.count.scanned += 1; } else { self.count.lent += 1; }
                    if self.lent - self.tail >= OUT { self.collect(self.tail + 1); }
                    self.out[self.lent % OUT] = i as u32;
                    self.lent += 1;
                    let took = FAULT + t.elapsed().as_nanos() as u64;
                    self.pain += took;
                    if heat == 0 { self.swept += took; }
                    return true;
                }
                self.store.free(at);
                if h.n() > 1 { self.count.apart += 1; }
                *s = f | if heat != 0 { (self.warm + HEAT).min(HOTTEST) } else { 0 } | OPEN;
                if heat != 0 { self.count.unpacked += 1; } else { self.count.scanned += 1; }
                let took = FAULT + t.elapsed().as_nanos() as u64;
                self.pain += took;
                if heat == 0 { self.swept += took; }
            }
        }
        true
    }
    fn frame(&self, i: usize) -> Option<usize> { if i / RANGE != 3 { return None; } self.frames.iter().position(|f| f.n != 0 && i >= f.i && i - f.i < f.n) }
    /// Somebody needs page i, which is locked. If it is in a picture all of that opens, as far as it is only locked
    unsafe fn all_of_it(&mut self, i: usize) -> bool {
        let Some(k) = self.frame(i) else { return false };
        let f = self.frames[k];
        if !f.picture { return false; }
        self.each(f.i, f.n, |s| s & 3 == LOCKED, 3, |s| s & FLAGS | HOTTEST | OPEN);
        self.frames[k].asked = false;
        if *self.st.add(i) & 3 != OPEN { return false; }
        self.count.faults += 1;
        self.pain += FAULT;
        true
    }
    /// All pages among these n that `is` says get other rights, and `to` says what they are then. How many were there?
    unsafe fn each(&mut self, i: usize, n: usize, is: impl Fn(u8) -> bool, p: i32, to: impl Fn(u8) -> u8) -> usize {
        let (mut k, mut sum) = (0, 0);
        while k < n {
            let mut m = 0;
            while k + m < n && is(*self.st.add(i + k + m)) { m += 1; }
            if m != 0 && page::protect(self.addr(i + k), m * PAGE, p) { for j in k..k + m { let s = self.st.add(i + j); *s = to(*s); } sum += m; }
            k += m.max(1);
        }
        sum
    }
    /// Is this a picture? Some pages of it say so, as far as they are open. What has only one colour says nothing, and what is packed already leaves it as it was.
    unsafe fn pictured(&self, f: &Frame) -> bool {
        let (mut yes, mut no) = (0, 0);
        for k in 0..12 {
            let i = f.i + f.n * (2 * k + 1) / 24;
            if *self.st.add(i) & (COPY | 3) != OPEN { continue; }
            match tinydroid_core::pack::picture(self.addr(i) as *const u8) { Some(true) => yes += 1, Some(false) => no += 1, None => {} }
        }
        if yes + no < 3 { f.picture && no == 0 } else { yes >= no * 3 }
    }
    /// Looks after the pictures. True if there is something for the packer. `all`: the hands rest, so blocks with anything else in them are asked, too. Those open page by page, as
    /// always, and who needs one is asked half as often each time: a decoder has megabytes to work with besides its pictures, and one that waits does not need them.
    unsafe fn watch(&mut self, round: u64, all: bool) -> bool {
        let (now, wait, mut work) = (self.clock(), (round / 4).clamp(200_000_000, 600_000_000), false);
        for k in 0..FRAMES {
            let mut f = self.frames[k];
            if f.n == 0 || now < f.at { continue; }
            f.at = now + wait;
            if f.asked && !f.picture && (f.i..f.i + f.n).filter(|i| *self.st.add(*i) & 3 == LOCKED).count() * 4 < f.locked * 3 {
                self.each(f.i, f.n, |s| s & 3 == LOCKED, 3, |s| s & FLAGS | HEAT | OPEN);
                f.pause = (f.pause * 2).clamp(1_000_000_000, 8_000_000_000);
                (f.asked, f.at) = (false, now + f.pause);
            } else if f.asked {
                // nobody came
                match self.eager.iter().position(|q| q.1 == 0) { Some(q) => { self.eager[q] = (f.i, f.n, 0); (f.asked, work) = (false, true); } None => f.at = now + wait / 8 }
            } else {
                // (what its owner writes there may be something else than what was there before)
                f.picture = self.pictured(&f);
                if f.picture || all {
                    self.upset(f.i, f.n);
                    // nearly all of it is packed: the hands see to the rest
                    f.locked = self.each(f.i, f.n, |s| s & (COPY | 3) == OPEN && s & (MINE | RO) == MINE, 0, |s| s & FLAGS | LOCKED);
                    f.asked = f.locked != 0;
                }
            }
            self.frames[k] = f;
        }
        work
    }
    /// The contents of `m` pages from i on, at most ROW, none of them open, come back together. Whoever calls says in `st` that they are.
    unsafe fn bring(&mut self, i: usize, m: usize, p: i32) {
        let room = self.buf.add(PAGE * 4);
        let mut j = 0;
        while j < m {
            let mut q = j;
            while q < m && *self.st.add(i + q) & 3 == PACKED { self.store.get(*self.at.add(i + q), room.add((q - j) * PAGE), false); self.store.free(*self.at.add(i + q)); q += 1; }
            // (no more than ROW: they are in one region of the heap, or in two)
            if q > j { if !page::fill(self.addr(i + j), room, q - j, private(i + j) && private(i + q - 1)) { page::die("cold memory: cannot bring pages back\n"); } j = q; } else { if page::LAZY && *self.st.add(i + j) & 3 == EMPTY && !page::renew(self.addr(i + j), 3) { page::die("cold memory: cannot open pages\n"); } j += 1; }
        }
        // nobody sees them before all of them are complete
        if !page::protect(self.addr(i), m * PAGE, p) { page::die("cold memory: cannot open pages\n"); }
    }
    /// All pages from i to e are going to be read now: like `open` for each of them, but in larger parts.
    unsafe fn need(&mut self, mut i: usize, e: usize) {
        let t = std::time::Instant::now();
        while i <= e {
            let f = *self.st.add(i) & FLAGS;
            if *self.st.add(i) & 3 == OPEN { i += 1; continue; }
            let mut m = 1;
            // those that are only locked need no room on the way
            let most = if *self.st.add(i) & 3 == LOCKED { usize::MAX } else { ROW };
            while m < most && i + m <= e && *self.st.add(i + m) & FLAGS == f && if most == ROW { *self.st.add(i + m) & 3 != OPEN } else { *self.st.add(i + m) & 3 == LOCKED } { m += 1; }
            self.bring(i, m, 3);
            for j in i..i + m { let s = self.st.add(j); *s = f | ((*s & HOT) + self.warm).min(HOTTEST) | OPEN; }
            self.count.unpacked += m as u64;
            i += m;
        }
        self.pain += t.elapsed().as_nanos() as u64;
    }
    /// A rest is over: what was needed the last times comes back a few hundred pages at a time, for a quarter of what it costs page by page, and in the order in which it
    /// was needed. All at once would take twenty milliseconds, and somebody waits for the first picture.
    unsafe fn wake(&mut self, now: u64) {
        // each page once, where it came first
        let mut l = [0u64; WOKE];
        let n = self.wokes;
        for (k, i) in self.woke[..n].iter().enumerate() { l[k] = (*i as u64) << 32 | k as u64; }
        l[..n].sort_unstable();
        let mut m = 0;
        for k in 0..n { if k == 0 || l[k] >> 32 != l[k - 1] >> 32 { l[m] = l[k] << 32 | l[k] >> 32; m += 1; } }
        l[..m].sort_unstable();
        for (d, i) in self.due.iter_mut().zip(&l[..m]) { *d = *i as u32; }
        (self.dues, self.wokes, self.learn, self.wakes) = ((0, m), 0, now + LEARN, self.wakes.wrapping_add(1));
        self.go_on(now);
    }
    /// The next ones of them
    unsafe fn go_on(&mut self, now: u64) {
        let (from, to) = (self.dues.0, self.dues.1.min(self.dues.0 + SOME));
        (self.dues.0, self.due_at) = (to, now + EVERY);
        let mut l = [0u32; SOME];
        let n = to - from;
        l[..n].copy_from_slice(&self.due[from..to]);
        l[..n].sort_unstable();
        // Who came unasked does not say whether he was needed. So an eighth of them has to ask each time, and who does not is forgotten
        let asks = |i: usize, k: u32| (i ^ i >> 3) as u32 & 7 == k & 7;
        let mut k = 0;
        while k < n {
            let i = l[k] as usize;
            k += 1;
            if i % RANGE >= self.n[i / RANGE] || asks(i, self.wakes) { continue; }
            let f = *self.st.add(i) & FLAGS;
            if i >= GUEST && f & MINE == 0 || f & FILE != 0 { continue; }
            self.again(i);
            if *self.st.add(i) & 3 == OPEN { continue; }
            // neighbours that are remembered, too
            let mut m = 1;
            while m < ROW && k < n && l[k] as usize == i + m && (i + m) % RANGE != 0 && !asks(i + m, self.wakes) && *self.st.add(i + m) & FLAGS == f && *self.st.add(i + m) & 3 != OPEN { self.again(i + m); k += 1; m += 1; }
            self.bring(i, m, if f & RO != 0 { 1 } else { 3 });
            for j in 0..m { *self.st.add(i + j) = f | HEAT | OPEN; }
            self.count.woken += m as u64;
        }
    }
    /// It is wanted the next time, too.
    fn again(&mut self, i: usize) { if self.wokes < WOKE { self.woke[self.wokes] = i as u32; self.wokes += 1; } }
    /// Is there something of page i in the store? Then `at` says where. For pages that stay open it is the sum of what could not be packed.
    unsafe fn has(&self, i: usize) -> bool { let s = *self.st.add(i); s & 3 == PACKED || lends(i) && s & (COPY | 3) == COPY | OPEN }
    /// `collect`, a few at a time, until so much time is over. True: all of that is back.
    unsafe fn collect_for(&mut self, to: usize, most: std::time::Duration) -> bool {
        let t = std::time::Instant::now();
        while self.tail < to { self.collect(to.min(self.tail + 16)); if t.elapsed() >= most { break; } }
        self.tail >= to
    }
    /// What was lent before number `to` comes back: if nobody wrote to it, what the store has is still true.
    unsafe fn collect(&mut self, to: usize) {
        while self.tail < to {
            // neighbours were lent one after the other: one call for all of them
            let i = self.out[self.tail % OUT] as usize;
            let mut n = 0;
            while self.tail < to && self.out[self.tail % OUT] as usize == i + n && (i + n) / RANGE == i / RANGE { self.tail += 1; if *self.st.add(i + n) & (COPY | 3) != COPY | OPEN { break; } *self.st.add(i + n) = *self.st.add(i + n) & !(COPY | 3) | PACKED; n += 1; }
            if n == 0 { continue; }
            if !page::protect(self.addr(i), n * PAGE, 0) { page::die("cold memory: cannot lock pages\n"); }
            page::drop(self.addr(i), n * PAGE);
        }
    }
    /// Pages i.. lost their contents.
    unsafe fn forget(&mut self, i: usize, n: usize) {
        self.upset(i, n);
        for i in i..i + n { let s = self.st.add(i); if lends(i) && *s & COPY != 0 { *s = *s & !(COPY | 3) | PACKED; } if *s & 3 == PACKED { self.store.free(*self.at.add(i)); } if *s & 3 != OPEN { *s = *s & FLAGS | if *s & FILE == 0 { EMPTY } else if page::LAZY { OPEN } else { LOCKED }; } }
    }
    /// These pages are not what they were before, or are locked anew. What `follow` has read of them does not count any more
    #[inline(always)]
    fn upset(&mut self, i: usize, n: usize) { if i < self.hand.1 && i + n > self.hand.0 { self.hand = (0, 0); } }
    /// There is no picture any more in these pages
    fn lose(&mut self, i: usize, n: usize) { for f in self.frames.iter_mut() { if f.i < i + n && f.i + f.n > i { *f = Default::default(); } } }
    /// How far the places of the guest are in use by now
    fn theirs(&mut self) { self.n[2] = page::guest().1.min(RANGE); self.n[3] = page::ghosts().1.min(RANGE); let (a, n) = page::cage(); self.lo[4] = a; self.n[4] = n.min(RANGE); self.n[BLOK] = page::bloks().1.min(RANGE); }
    fn all(&self) -> usize { self.n.iter().sum() }
    /// The hands count the pages of all of them, one after the other.
    fn place(&self, mut h: usize) -> (usize, usize) { let mut k = 0; while k < RANGES - 1 && h >= self.n[k] { h -= self.n[k]; k += 1; } (k * RANGE + h, self.n[k] - h) }
    unsafe fn lock_pages(&mut self, i: usize, n: usize, rest: bool) {
        self.upset(i, n);
        let less = if rest { 3 } else { 1 };
        if i >= GUEST { if (0..n).all(|k| *self.st.add(i + k) & MINE == 0) || !page::written(self.addr(i), n, self.inc) { return; } } else if !page::there(self.addr(i), n, self.inc) { return; }
        self.here[i / RANGE] += std::slice::from_raw_parts(self.inc, n).iter().filter(|v| **v & 1 != 0).count() as u32;
        // What a page of the Java heap refers to is noted as long as it is open (seeds.rs): nobody can change it after that without a fault. This may look at
        // other pages, so it is done without the lock
        let java = i / RANGE == 1;
        let mut noted = [false; 512];
        if java {
            let mut any = false;
            for k in 0..n { let s = *self.st.add(i + k); noted[k] = *self.inc.add(k) & 1 != 0 && s & (COPY | 3) == OPEN && s & HOT < HEAT * less; any |= noted[k]; }
            if any {
                release();
                for k in 0..n { if noted[k] { noted[k] = tinydroid_core::seeds::note(i % RANGE + k, self.addr(i + k) as *const u8); } }
                hold();
                self.upset(i, n);
            }
        }
        let mut from = usize::MAX;
        for k in 0..=n {
            let mut take = false;
            // so long ago that it does not count any more
            if k < n && *self.st.add(i + k) & 3 == PACKED && *self.st.add(i + k) & HOT != 0 { *self.st.add(i + k) -= HEAT; }
            if k < n && *self.inc.add(k) & 1 != 0 {
                let s = self.st.add(i + k);
                if *s & 3 == OPEN && (i < GUEST || *s & MINE != 0) && !(lends(i) && *s & COPY != 0) { if *s & HOT >= HEAT * less { *s -= HEAT * less; } else if !java || noted[k] { *s = *s & FLAGS | LOCKED; take = true; } }
            }
            if take { if from == usize::MAX { from = k; } } else if from != usize::MAX { if !page::protect(self.addr(i + from), (k - from) * PAGE, 0) { page::die("cold memory: cannot lock pages\n"); } from = usize::MAX; }
        }
    }
    unsafe fn pack_pages(&mut self, i: usize, n: usize) {
        // drop pages in runs: one call for many
        let mut from = usize::MAX;
        let (sec, soon) = (self.sec(), self.soon());
        for k in 0..=n {
            let mut gone = false;
            if k < n && *self.st.add(i + k) & 3 == LOCKED {
                let s = self.st.add(i + k);
                let buf = self.buf;
                let mut same = 0;
                if page::peek(self.addr(i + k), buf) {
                    if i / RANGE == BLOK { tinydroid_core::a64::blok::holes(self.addr(i + k), buf); }
                    if std::slice::from_raw_parts(buf as *const u64, PAGE / 8).iter().all(|v| *v == 0) && *s & FILE == 0 { *s = *s & FLAGS | EMPTY; gone = true; self.count.empty += 1; }
                    // photos do not get smaller, and they do not change: who was tried before is known by the sum of its contents
                    else if { same = sum(buf); same == *self.at.add(i + k) } {}
                    else if let Some(l) = small(i + k, buf, buf.add(PAGE + SLACK), MOST) {
                        let at = self.store.put(&[(i + k) as u32], buf.add(PAGE + SLACK), l, sec, false);
                        if at != u32::MAX { *self.at.add(i + k) = at; *s = *s & FLAGS | PACKED; gone = true; self.count.packed += 1; self.wait = self.wait.min(soon); }
                    }
                }
                if !gone { if !page::protect(self.addr(i + k), PAGE, if *s & RO != 0 { 1 } else { 3 }) { page::die("cold memory: cannot open pages\n"); } *s = *s & FLAGS | HOTTEST | OPEN; *self.at.add(i + k) = same; self.count.hard += 1; }
            }
            if gone { if from == usize::MAX { from = k; } } else if from != usize::MAX { page::drop(self.addr(i + from), (k - from) * PAGE); from = usize::MAX; }
        }
    }
    /// Seconds since the start, as they are written down in a place
    fn sec(&self) -> u32 { self.born.elapsed().as_secs() as u32 & 0x1fff }
    /// ns since the start
    fn clock(&self) -> u64 { self.born.elapsed().as_nanos() as u64 }
    /// When what is packed now will be old
    fn soon(&self) -> u64 { self.clock() + self.long() as u64 * 1_000_000_000 }
    /// So many of them make a page old
    fn long(&self) -> u32 { OLD.load(Ordering::Relaxed) }
    /// Move what is left in the chunk with the biggest holes to others. Of four pages that were packed together two are missing by now: then the others are
    /// packed alone. False if there is nothing to do.
    unsafe fn tidy(&mut self) -> bool {
        let i = self.store.worst();
        if i == NONE { return false; }
        let (mut a, e, mut split) = (i as usize * CHUNK, i as usize * CHUNK + self.store.ch(i).fill as usize, 0);
        while a < e {
            // it was given back with the last one, and what comes after that is not there any more
            if self.store.ch(i).dead == self.store.ch(i).fill { break; }
            let at = (a / 4) as u32;
            let (h, p) = (self.store.head(at), self.store.place(at) as *const u32);
            a += h.size();
            let mut live = h.live();
            if live == 0 { continue; }
            if h.lost(live) == 0 {
                let to = self.store.room(h.size());
                if to == u32::MAX { return false; }
                std::ptr::copy_nonoverlapping(p as *const u8, self.store.place(to), h.size());
                for k in 0..h.n() { if live >> k & 1 != 0 { *self.at.add(p.add(1 + k).read() as usize) = to | (k as u32) << 26; } }
                live = 0;
            } else {
                // somebody may be waiting: the next call goes on with the same chunk
                if split == 2 { return true; }
                split += 1;
                for k in 0..h.n() {
                    if live >> k & 1 == 0 { continue; }
                    self.store.get(at | (k as u32) << 26, self.buf, true);
                    let who = p.add(1 + k).read();
                    // it did fit when it was packed alone the first time
                    let Some(l) = small(who as usize, self.buf, self.buf.add(PAGE + SLACK), PAGE) else { return false };
                    let to = self.store.put(&[who], self.buf.add(PAGE + SLACK), l, h.0 >> 19, false);
                    if to == u32::MAX { return false; }
                    *self.at.add(who as usize) = to;
                    live &= !(1 << k);
                    self.store.leave(at, live);
                }
                continue;
            }
            self.store.leave(at, live);
        }
        true
    }
    /// The next pages that are packed alone and that nobody has asked for in a long time, up to MANY of them, not far from each other. None: once round. Less than
    /// two: go on, somebody may be waiting for the lock. Those of the Java heap can be some that were pressed together before there was a dictionary, and one is enough
    unsafe fn cold_ones(&mut self, l: &mut [u32; MANY]) -> Option<usize> {
        let (sec, long, mut n) = (self.sec(), self.long(), 0);
        for _ in 0..2048 {
            if self.third >= RANGES * RANGE { return None; }
            let i = self.third;
            let least = if n > 0 && own(l[0] as usize).is_some() { 1 } else { 2 };
            if i % RANGE >= self.n[i / RANGE] { self.third = (i / RANGE + 1) * RANGE; if n >= least { return Some(n); } n = 0; continue; }
            if n > 0 && i - l[0] as usize >= 128 { if n >= least { return Some(n); } n = 0; }
            self.third += 1;
            if *self.st.add(i) & 3 != PACKED { continue; }
            let h = self.store.head(*self.at.add(i));
            if h.n() > 1 && own(i).is_none() || h.tried() { continue; }
            if h.age(sec) < long { self.old = true; continue; }
            l[n] = i as u32;
            n += 1;
            if n == MANY { return Some(n); }
        }
        if n == 1 && own(l[0] as usize).is_none() { self.third = l[0] as usize; }
        Some(n)
    }
    /// How many pages did it get to?
    unsafe fn walk(&mut self, second: bool, n: usize, rest: bool, dose: std::time::Duration) -> usize {
        let (all_of, t, mut n) = (n, std::time::Instant::now(), n);
        while n > 0 && (!second || t.elapsed() < dose) {
            let all = self.all();
            let mut h = if second { self.second } else { self.first };
            if h >= all { h = 0; if !second { self.was = std::mem::take(&mut self.here); } }
            let (i, room) = self.place(h);
            // packing one page takes up to 30 microseconds
            let k = n.min(room).min(if !second { 512 } else if dose < DOSE { 16 } else { 128 });
            if second { self.pack_pages(i, k); self.second = h + k; } else { self.lock_pages(i, k, rest); self.first = h + k; }
            n -= k;
            // somebody on another hand may be waiting for a page
            if tinydroid_core::hands::many() || tinydroid_core::hands::helped() || HELP.load(Ordering::Relaxed) == THERE { release(); hold(); }
        }
        all_of - n
    }
}

// ---- the second hand on a thread of its own ----
/// So many pages in a row it takes at a time.
const LOAD: usize = 16;
/// Room for one of them when it is packed
const SLOT: usize = MOST + 512;
/// There is only one processor; it may begin when there is something to do; it has begun.
const NEVER: u8 = 0;
const SOON: u8 = 1;
const THERE: u8 = 2;
static HELP: AtomicU8 = AtomicU8::new(NEVER);
/// There is more than one processor for this program.
pub fn aside() { if HELP.load(Ordering::Relaxed) == NEVER { HELP.store(SOON, Ordering::Relaxed); } }
/// Does the second hand have a thread of its own? It gets one the first time that somebody asks.
fn helped() -> bool {
    match HELP.load(Ordering::Relaxed) { NEVER => return false, THERE => return true, _ => {} }
    let ok = page::thread(follow);
    HELP.store(if ok { THERE } else { NEVER }, Ordering::Relaxed);
    ok
}
/// It sleeps until somebody rings.
static BELL: (std::sync::Mutex<bool>, std::sync::Condvar) = (std::sync::Mutex::new(false), std::sync::Condvar::new());
fn ring() { *BELL.0.lock().unwrap_or_else(|e| e.into_inner()) = true; BELL.1.notify_one(); }
fn follow() {
    let room = page::grab(PAGE + SLACK + LOAD * SLOT);
    if room == 0 { page::die("cold memory: no room for the packer\n"); }
    // when `squeezing` has more to do
    let mut next: Option<std::time::Instant> = None;
    loop {
        {
            let mut g = BELL.0.lock().unwrap_or_else(|e| e.into_inner());
            while !*g {
                g = match next.map(|n| n.saturating_duration_since(std::time::Instant::now())) {
                    None => BELL.1.wait(g).unwrap_or_else(|e| e.into_inner()),
                    Some(d) if d.is_zero() => break,
                    Some(d) => BELL.1.wait_timeout(g, d).unwrap_or_else(|e| e.into_inner()).0,
                };
            }
            *g = false;
        }
        let t = std::time::Instant::now();
        while unsafe { portion(room as *mut u8, (room + PAGE + SLACK) as *mut u8) } {}
        for _ in 0..200 { after_others(); let more = ON.load(Ordering::Relaxed) && unsafe { let c = &mut *C; c.store.dead * 24 > c.store.held && c.tidy() }; release(); if !more { break; } }
        let busy = t.elapsed().as_nanos() as u64;
        // (not only when something is old: whatever is packed before that takes twice the room)
        if unsafe { own_way() } { next = Some(std::time::Instant::now()); }
        // what is only about getting smaller still comes last, and gets an eighth of the time
        if next.is_none_or(|n| std::time::Instant::now() >= n) {
            next = match squeezing(4_000_000, true) { u64::MAX => None, n => Some(std::time::Instant::now() + std::time::Duration::from_nanos(n.max(28_000_000))) };
        }
        hold();
        unsafe { (*C).toil += t.elapsed().as_nanos() as u64; (*C).busy += busy; }
        release();
    }
}
/// The next pages that are still locked. Reading and packing them happens without the lock, so whoever needs one of them, or any other, need not wait
/// for that: he gets it, and what was made of it is thrown away. False if there is nothing left to do.
unsafe fn portion(buf: *mut u8, out: *mut u8) -> bool {
    #[derive(Clone, Copy)]
    enum Is { Not, Locked, Zero, Hard(u32), Small(usize) }
    after_others();
    let mut looks = 0;
    let (i, n) = loop {
        let c = &mut *C;
        let all = c.all();
        if !ON.load(Ordering::Relaxed) || STILL.load(Ordering::Relaxed) || all == 0 { c.owe = 0; c.eager = Default::default(); }
        // (whoever has come back for a page of these has it open, and it stays so)
        let now = c.clock();
        if let Some(q) = c.eager.iter_mut().find(|q| q.1 != 0 && q.2 <= now) {
            let (i, n) = (q.0, q.1.min(LOAD));
            *q = (i + n, q.1 - n, 0);
            break (i, n);
        }
        if c.owe == 0 { release(); return false; }
        if c.second >= all { c.second = 0; }
        let (i, room) = c.place(c.second);
        let k = room.min(c.owe).min(512);
        let j = (0..k).find(|j| *c.st.add(i + j) & 3 == LOCKED).unwrap_or(k);
        let n = (k - j).min(LOAD);
        c.second += j + n;
        c.owe -= j + n;
        if n > 0 { break (i + j, n); }
        looks += 1;
        if looks % 8 == 0 { release(); after_others(); }
    };
    let c = &mut *C;
    let (a, st) = (c.addr(i), c.st);
    let mut is = [Is::Not; LOAD];
    let mut was = [(0u8, 0u32); LOAD];
    for k in 0..n { let s = *st.add(i + k); if s & 3 == LOCKED { is[k] = Is::Locked; was[k] = (s, *c.at.add(i + k)); page::show(a + k * PAGE); } }
    c.hand = (i, i + n);
    release();
    for k in 0..n {
        if !matches!(is[k], Is::Locked) { continue; }
        // somebody has come back for it: that is seen without the lock, too
        if st.add(i + k).read_volatile() & 3 != LOCKED || !page::copy(a + k * PAGE, buf) { is[k] = Is::Not; continue; }
        if i / RANGE == BLOK { tinydroid_core::a64::blok::holes(a + k * PAGE, buf); }
        is[k] = if was[k].0 & FILE == 0 && std::slice::from_raw_parts(buf as *const u64, PAGE / 8).iter().all(|v| *v == 0) { Is::Zero }
            else { let s = sum(buf); if s == was[k].1 { Is::Hard(s) } else { small(i + k, buf, out.add(k * SLOT), MOST).map_or(Is::Hard(s), Is::Small) } };
    }
    after_others();
    let c = &mut *C;
    let sure = c.hand == (i, i + n);
    let (sec, soon) = (c.sec(), c.soon());
    c.hand = (0, 0);
    let mut from = usize::MAX;
    for k in 0..=n {
        let mut gone = false;
        if k < n && was[k].0 != 0 && *st.add(i + k) & 3 == LOCKED {
            let s = st.add(i + k);
            let mut open = None;
            match is[k] {
                Is::Zero if sure => { *s = *s & FLAGS | EMPTY; gone = true; c.count.empty += 1; }
                Is::Small(l) if sure => {
                    let at = c.store.put(&[(i + k) as u32], out.add(k * SLOT), l, sec, false);
                    if at != u32::MAX { *c.at.add(i + k) = at; *s = *s & FLAGS | PACKED; gone = true; c.count.packed += 1; c.wait = c.wait.min(soon); } else { open = Some(0); }
                }
                Is::Hard(v) if sure => open = Some(v),
                _ => page::hide(a + k * PAGE),
            }
            // what is not there any more is no page of ours: somebody is about to say so
            if let Some(v) = open { if page::protect(a + k * PAGE, PAGE, if *s & RO != 0 { 1 } else { 3 }) { *s = *s & FLAGS | HOTTEST | OPEN; *c.at.add(i + k) = v; c.count.hard += 1; } }
        }
        if gone { if from == usize::MAX { from = k; } } else if from != usize::MAX { page::drop(a + from * PAGE, (k - from) * PAGE); from = usize::MAX; }
    }
    release();
    true
}

/// For measurements: which pages are used in which moment (`trail`). While it goes on nothing is packed; every 50 ms or so all pages are locked,
/// and whoever is the first to need one of them writes that down.
#[cfg(feature = "trace")]
struct Trail { at: AtomicUsize, n: AtomicUsize, since: AtomicU64, slot: AtomicU64 }
#[cfg(feature = "trace")]
static TRAIL: Trail = Trail { at: AtomicUsize::new(0), n: AtomicUsize::new(0), since: AtomicU64::new(0), slot: AtomicU64::new(0) };
#[cfg(feature = "trace")]
const STEPS: usize = 48 << 20;
#[cfg(feature = "trace")]
impl Trail {
    fn on(&self) -> bool { self.since.load(Ordering::Relaxed) != 0 }
    fn add(&self, v: u64) { let k = self.n.fetch_add(1, Ordering::Relaxed); if k < STEPS / 8 { unsafe { (self.at.load(Ordering::Relaxed) as *mut u64).add(k).write(v); } } }
}
#[cfg(feature = "trace")]
impl Cold {
    /// Somebody needs page i. What it was before does not matter here, only when that was. He may read it at first; whoever comes back wants to write
    unsafe fn step_on(&mut self, i: usize) -> Option<bool> {
        let s = self.st.add(i);
        let theirs = i >= GUEST && *s & RO != 0;
        let again = *s & (3 | HOT) == HEAT | OPEN && !theirs && !(lends(i) && *s & COPY != 0);
        TRAIL.add(TRAIL.slot.load(Ordering::Relaxed) << 32 | (SCAN.load(Ordering::Relaxed) as u64) << 31 | (again as u64) << 30 | i as u64);
        // somebody else was faster: whoever comes may do everything then, that is not what this is about
        if *s & 3 == OPEN && !again && !theirs && !(lends(i) && *s & COPY != 0) && (i < GUEST || *s & MINE != 0) { return Some(page::protect(self.addr(i), PAGE, 3)); }
        if *s & 3 != LOCKED && !again { return None; }
        if !page::protect(self.addr(i), PAGE, if again { 3 } else { 1 }) { page::die("cold memory: cannot open pages\n"); }
        *s = *s & FLAGS | if again { 2 * HEAT } else { HEAT } | OPEN;
        self.odd.1 = 0;
        Some(true)
    }
    unsafe fn stamp(&mut self, now: u64) {
        TRAIL.slot.store((now - TRAIL.since.load(Ordering::Relaxed)) / 1_000_000, Ordering::Relaxed);
        self.collect(self.lent);
        tinydroid_core::seeds::nothing();
        for r in 0..RANGES { let mut i = 0; while i < self.n[r] { let k = (self.n[r] - i).min(512); for j in 0..k { let s = self.st.add(r * RANGE + i + j); if *s & 3 == OPEN { *s &= !HOT; } } self.lock_pages(r * RANGE + i, k, false); i += k; } }
    }
}
/// `on`: begin. Else write down what was seen: a word for the number of pages in memory and what they take when they are packed, for each of them its
/// number and that size; then the moment in ms and the page (bit 31: it was the collector, bit 30: it was written to) for each use
#[cfg(feature = "trace")]
pub fn trail(path: Option<&str>, now: u64) {
    if !self::on() { return; }
    let c = unsafe { &mut *C };
    let Some(path) = path else {
        if TRAIL.at.load(Ordering::Relaxed) == 0 { TRAIL.at.store(page::grab(STEPS), Ordering::Relaxed); }
        TRAIL.n.store(0, Ordering::Relaxed);
        relax();
        TRAIL.since.store(now, Ordering::Relaxed);
        return;
    };
    // what may only be read because of this is as it was before
    hold();
    for r in 0..RANGES { for i in 0..c.n[r] { let i = r * RANGE + i; let s = unsafe { *c.st.add(i) }; if s & 3 == OPEN && s & RO == 0 && (i < GUEST || s & MINE != 0) && s & HOT != 0 { page::protect(c.addr(i), PAGE, 3); } } }
    TRAIL.since.store(0, Ordering::Relaxed);
    release();
    let n = TRAIL.n.load(Ordering::Relaxed).min(STEPS / 8);
    let mut o: Vec<u64> = vec![0];
    let mut two = vec![0u8; 2 * PAGE + 2 * SLACK];
    for r in 0..RANGES { for i in 0..c.n[r] {
        let i = r * RANGE + i;
        let mut v = 0u8;
        hold();
        let l = unsafe { match *c.st.add(i) & 3 {
            _ if c.has(i) => { let h = c.store.head(*c.at.add(i)); Some(h.size() / h.n()) }
            EMPTY => None,
            _ if (i < GUEST || *c.st.add(i) & MINE != 0) && page::there(c.addr(i), 1, &mut v) && v & 1 != 0 => { let (a, b) = two.split_at_mut(PAGE + SLACK); if page::peek(c.addr(i), a.as_mut_ptr()) { Some(if a[..PAGE].iter().all(|x| *x == 0) { 0 } else { pack(a.as_ptr(), b.as_mut_ptr(), PAGE - 64).unwrap_or(PAGE) }) } else { None } }
            _ => None,
        } };
        release();
        if let Some(l) = l { o.push((l as u64) << 32 | i as u64); }
    } }
    o[0] = o.len() as u64 - 1;
    o.extend_from_slice(unsafe { std::slice::from_raw_parts(TRAIL.at.load(Ordering::Relaxed) as *const u64, n) });
    let _ = std::fs::write(path, unsafe { std::slice::from_raw_parts(o.as_ptr() as *const u8, o.len() * 8) });
    println!("{n} uses of pages written down");
}

/// Get ready. `java` is where the Java heap starts.
pub fn start(java: usize) {
    unsafe {
        let lo = match page::prepare() { Some(a) => a, None => return };
        let c = page::grab(std::mem::size_of::<Cold>() + PAGE) as *mut Cold;
        let (st, at, buf, store, chunks) = (page::grab(RANGE * RANGES), page::grab(RANGE * RANGES * 4), page::grab(PAGE * (4 + ROW) + SLACK), page::reserve(CHUNKS * CHUNK), page::grab(CHUNKS * std::mem::size_of::<Chunk>()));
        let (four, seqs, work) = (page::grab(MANY * PAGE + SLACK), page::grab(std::mem::size_of::<Seqs>()), page::grab(WORK));
        if let Some(s) = std::env::var("TINYDROID_OLD").ok().and_then(|s| s.parse().ok()) { OLD.store(s, Ordering::Relaxed); }
        if let Some(s) = std::env::var("TINYDROID_JAVA").ok().and_then(|s| s.parse().ok()) { JAVA.store(s, Ordering::Relaxed); }
        if c.is_null() || [st, at, buf, store, chunks, four, seqs, work].contains(&0) { return; }
        c.write(Cold {
            lo: [lo, java, page::guest().0, page::ghosts().0, 0, page::bloks().0], n: [0; RANGES], st: st as *mut u8, at: at as *mut u32, first: 0, second: 0, walked: 0, seen: (0, 0, 0), slow: 1, warm: 3 * HEAT, swept: 0, pain: 0, since: 0, last: 0, buf: buf as *mut u8, inc: (buf + PAGE * 3) as *mut u8,
            store: Store { mem: store as *mut u8, chunks: chunks as *mut Chunk, top: 0, spare: NONE, open: [NONE; 4], bytes: 0, held: 0, dead: 0, busy: [u32::MAX; MANY], group: (u32::MAX, 0), four: four as *mut u8, seqs: seqs as *mut Seqs }, count: Count::default(), odd: (0, 0, 0), redo: usize::MAX, third: 0, old: false, wait: 0, born: std::time::Instant::now(), work: work as *mut u8, out: [0; OUT], lent: 0, tail: 0, mark: 0, here: [0; RANGES], was: [0; RANGES], eager: [(0, 0, 0); 16], woke: [0; WOKE], wokes: 0, learn: 0, wakes: 0, due: [0; WOKE], dues: (0, 0), due_at: 0, frames: [Frame::default(); FRAMES], owe: 0, hand: (0, 0), toil: 0, busy: 0,
        });
        C = c;
        // for tools that ask who holds the memory
        if std::env::var_os("TINYDROID_PLACES").is_some() { eprintln!("places heap {lo:x} java {java:x} guest {:x} store {store:x} st {st:x} at {at:x}", page::guest().0); }
        page::catch();
        tinydroid_core::seeds::cold_by(cold);
        tinydroid_core::seeds::look_by(glance, blank);
        ON.store(true, Ordering::Release);
        tinydroid_core::mem::spare_by(spare);
        tinydroid_core::gfx::paint::need_by(need, read);
        tinydroid_core::gfx::paint::done_by(soon);
        // blocks that the app has already
        let (a, n) = page::bloks();
        if n > 0 { guest(a, n * PAGE, 3, false, true); }
    }
}
/// Page p of the Java heap: has it the contents that it had when it was locked (1), and is it packed, too (2)?
fn cold(p: usize) -> u8 {
    if !on() || STILL.load(Ordering::Relaxed) { return 0; }
    let c = unsafe { &*C };
    if p >= c.n[1] { return 0; }
    let s = unsafe { *c.st.add(RANGE + p) };
    if s & 3 >= PACKED || s & (COPY | 3) == COPY | OPEN { 2 } else { (s & 3 == LOCKED) as u8 }
}
/// What page p of the Java heap has, for the collector, which wants to see it once: the page stays as it is. False if it is open. SLACK bytes behind it may be written, too.
fn glance(p: usize, to: *mut u8) -> bool {
    if !on() || STILL.load(Ordering::Relaxed) { return false; }
    let c = unsafe { &mut *C };
    if p >= c.n[1] { return false; }
    let t = std::time::Instant::now();
    // On Windows the memory at `to` may not be there yet. Whoever brings it looks into the table of mappings (mem.rs), which is in the program's heap, and a page of that may
    // be locked: so it has to come before the lock is taken
    for k in [0, PAGE - 1, PAGE + SLACK - 1] { unsafe { to.add(k).write_volatile(0); } }
    hold();
    let ok = unsafe {
        let i = RANGE + p;
        if c.has(i) { c.store.get(*c.at.add(i), to, true); true } else { match *c.st.add(i) & 3 { EMPTY => { std::ptr::write_bytes(to, 0, PAGE); true } LOCKED => page::peek(c.addr(i), to), _ => false } }
    };
    if ok { c.count.looked += 1; let took = t.elapsed().as_nanos() as u64; c.pain += took; c.swept += took; }
    release();
    ok
}
/// Page p of the Java heap is to be zeros from now on: if it is packed, what is packed goes. False if it is not.
fn blank(p: usize) -> bool {
    if !on() || STILL.load(Ordering::Relaxed) { return false; }
    let c = unsafe { &mut *C };
    if p >= c.n[1] { return false; }
    hold();
    let ok = unsafe { *c.st.add(RANGE + p) & 3 == PACKED };
    if ok { unsafe { c.forget(RANGE + p, 1); } }
    release();
    ok
}
/// No packing any more, and nothing that was packed.
#[cfg(windows)]
pub fn end() { if ON.swap(false, Ordering::Relaxed) { unsafe { page::drop((*C).store.mem as usize, CHUNKS * CHUNK); } } }
/// `f` makes others stand still for good: none of them may be in the middle of the tables then.
#[cfg(windows)]
pub fn alone(f: impl FnOnce()) { hold(); f(); release(); }
/// Nothing is packed any more on the other thread: somebody is about to give everything away.
#[cfg(windows)]
pub fn halt() { if on() { hold(); HELP.store(NEVER, Ordering::Relaxed); unsafe { ((*C).owe, (*C).hand) = (0, (0, 0)); } release(); } }
/// Somebody is about to read all of this, a photo that is drawn. What is packed comes back for a fraction of what a fault for each page would cost.
/// True: most of that is packed, or about to be, and stays so, and whoever wants it asks `read` for one part after the other. Only if he says that he can do so (`lines`).
fn need(a: usize, n: usize, lines: bool) -> bool {
    if n == 0 || !on() || STILL.load(Ordering::Relaxed) { return false; }
    #[cfg(feature = "trace")]
    if TRAIL.on() { return false; }
    let c = unsafe { &mut *C };
    let (Some(i), Some(e)) = (c.index(a), c.index(a + n - 1)) else { return false };
    if i / RANGE != e / RANGE || !lends(i) { return false; }
    let l = unsafe { std::slice::from_raw_parts(c.st.add(i), e + 1 - i) };
    if l.iter().all(|s| s & 3 == OPEN) { return false; }
    // Who draws the same again and again, as a photo that fades in, is better off with the pages. They come a few at a time, in one picture after the other
    let (closed, often) = l.iter().filter(|s| *s & 3 != OPEN).fold((0, 0), |t, s| (t.0 + 1, t.1 + (s & HOT > OFTEN) as usize));
    // (what is only locked is there with one call: a new photo that is seen now)
    let through = lines && closed * 8 > l.len() && l.iter().filter(|s| *s & 3 == LOCKED).count() * 2 < closed;
    let (from, to) = match l.iter().position(|s| *s & 3 != OPEN) { Some(k) if through => (i + k, e.min(i + k + GENTLE)), _ => (i, e) };
    if through && often * 2 < closed { return true; }
    hold();
    unsafe { c.need(from, to); }
    release();
    through
}
/// Nobody may need the pages of this block for now, although it is new: whoever wants to use it has `WAIT` to say so, by a fault. Then they go to the packer, before anybody
/// else's. Without `wait` they go now: nobody has looked at them for a while. What is packed of them already stays so.
fn soon(a: usize, n: usize, wait: bool) {
    if !on() || STILL.load(Ordering::Relaxed) || HELP.load(Ordering::Relaxed) != THERE || BLIND.load(Ordering::SeqCst) != 0 { return; }
    #[cfg(feature = "trace")]
    if TRAIL.on() { return; }
    let c = unsafe { &mut *C };
    let (a, e) = ((a + PAGE - 1) & !(PAGE - 1), (a + n) & !(PAGE - 1));
    let (Some(i), Some(l)) = (c.index(a), c.index(e.wrapping_sub(PAGE))) else { return };
    if e <= a || i / RANGE != l / RANGE || !matches!(i / RANGE, 0 | 3) { return; }
    hold();
    unsafe {
        let Some(q) = c.eager.iter().position(|q| q.1 == 0) else { release(); return };
        let all = std::slice::from_raw_parts_mut(c.st.add(i), l + 1 - i);
        if !wait {
            let (mut k, mut any) = (0, false);
            while k < all.len() {
                let m = all[k..].iter().take_while(|s| **s & (COPY | 3) == OPEN).count();
                if m > 0 && page::protect(a + k * PAGE, m * PAGE, 0) { c.upset(i + k, m); for s in &mut all[k..k + m] { *s = *s & FLAGS | LOCKED; } any = true; }
                k += m.max(1);
            }
            if any { c.eager[q] = (i, all.len(), c.clock()); }
        }
        // new ones only: nothing of them is anywhere else
        else if all.iter().all(|s| *s & (COPY | 3) == OPEN) && page::protect(a, e - a, 0) {
            c.upset(i, all.len());
            for s in all.iter_mut() { *s = *s & FLAGS | LOCKED; }
            c.eager[q] = (i, all.len(), c.clock() + WAIT);
        }
    }
    release();
}
/// What n pages from `a` on hold, after `need`; they stay as they are.
fn read(a: usize, n: usize, to: *mut u8) {
    let c = unsafe { &mut *C };
    let t = std::time::Instant::now();
    // (not in the heap: the pages of `to` may be locked themselves)
    let mut one = std::mem::MaybeUninit::<[u64; (PAGE + SLACK) / 8]>::uninit();
    for k in 0..n {
        let p = a + k * PAGE;
        let mut from = p as *const u8;
        if let Some(i) = c.index(p) {
            hold();
            unsafe {
                let s = c.st.add(i);
                if *s & 3 == PACKED && on() {
                    let at = *c.at.add(i);
                    from = one.as_ptr() as *const u8;
                    c.store.get(at, one.as_mut_ptr() as *mut u8, false);
                    c.store.touch(at, c.sec());
                    *s = *s & !HOT | ((*s & HOT) + HEAT).min(HOTTEST);
                    c.count.read += 1;
                } else if *s & 3 == LOCKED && on() && page::peek(p, one.as_mut_ptr() as *mut u8) { from = one.as_ptr() as *const u8; c.count.read += 1; }
            }
            release();
        }
        unsafe { std::ptr::copy_nonoverlapping(from, to.add(k * PAGE), PAGE); }
    }
    hold();
    c.pain += t.elapsed().as_nanos() as u64;
    release();
}
/// Somebody may not use address `a`. True if he may now.
pub fn fault(a: usize) -> bool {
    if !ON.load(Ordering::Relaxed) { return false; }
    let c = unsafe { &mut *C };
    match c.index(a) { Some(i) => { hold(); let ok = unsafe { c.open(i) }; release(); ok } None => false }
}
/// Everything opens and stays open: the graphics card draws, its driver hands memory of games to the kernel without asking
/// us, and with games as heavy as that nobody counts megabytes.
static STILL: AtomicBool = AtomicBool::new(false);
pub fn thaw() {
    if !ON.load(Ordering::Relaxed) || STILL.swap(true, Ordering::Relaxed) { return; }
    let c = unsafe { &mut *C };
    for h in 0..c.all() { unsafe { let (i, _) = c.place(h); if *c.st.add(i) & 3 != OPEN || lends(i) && *c.st.add(i) & COPY != 0 { hold(); c.open(i); if *c.st.add(i) & COPY != 0 && lends(i) { c.open(i); } release(); } } }
}
/// Pages that are about to be read or written by the kernel
#[inline]
pub fn touch(a: usize, n: usize) {
    tinydroid_core::ghost::touch(a, n);
    if !ON.load(Ordering::Relaxed) || n == 0 { return; }
    let c = unsafe { &mut *C };
    if c.index(a).is_none() && c.index(a + n - 1).is_none() { return; }
    let mut p = a & !(PAGE - 1);
    hold();
    // what is lent may only be read
    while p < a + n { if let Some(i) = c.index(p) { unsafe { if *c.st.add(i) & 3 != OPEN { c.open(i); } if lends(i) && *c.st.add(i) & (COPY | 3) == COPY | OPEN { c.open(i); }
        #[cfg(feature = "trace")]
        if TRAIL.on() && *c.st.add(i) & (3 | HOT) == HEAT | OPEN { c.open(i); }
    } } p += PAGE; }
    release();
}
/// Somebody is about to give pages from `a` to `e` contents, zeros, without a look at what they had: only up to the first one that is packed,
/// whose contents would be lost. That may be the one at `a`, if it was used and packed since somebody fell there.
#[cfg(windows)]
pub fn unpacked(a: usize, e: usize) -> usize {
    if !on() { return e; }
    hold();
    let c = unsafe { &*C };
    let mut p = a;
    while p < e && !c.index(p).is_some_and(|i| unsafe { *c.st.add(i) } & 3 != OPEN) { p += PAGE; }
    release();
    p.min(e)
}
/// So many bytes at a time can be looked at.
pub const PART: usize = OUT / 2 * PAGE;
/// Pages that the kernel is about to read, at most PART
#[cfg_attr(windows, allow(dead_code))]
pub fn look(a: usize, n: usize) {
    tinydroid_core::ghost::touch(a, n);
    if !ON.load(Ordering::Relaxed) || n == 0 { return; }
    let c = unsafe { &mut *C };
    if c.index(a).is_none() && c.index(a + n - 1).is_none() { return; }
    let mut p = a & !(PAGE - 1);
    hold();
    while p < a + n { if let Some(i) = c.index(p) { unsafe { if *c.st.add(i) & 3 != OPEN { c.open(i); } } } p += PAGE; }
    release();
}
/// Whole pages of a big block, by what they are: those that are locked, packed or lent forget their contents and open, `open(from, bytes)` is for
/// all others. False if there is not enough memory.
fn runs(a: usize, e: usize, open: impl Fn(usize, usize) -> bool) -> bool {
    let mut ok = true;
    hold();
    unsafe {
        let c = &mut *C;
        let is = |c: &Cold, p: usize| c.index(p).is_some_and(|i| { let s = *c.st.add(i); s & 3 != OPEN || lends(i) && s & COPY != 0 });
        let mut p = a;
        while p < e {
            let s = is(c, p);
            let mut q = p + PAGE;
            while q < e && is(c, q) == s { q += PAGE; }
            if s {
                let mut x = p;
                while x < q { let i = c.index(x).unwrap(); c.forget(i, 1); let s = c.st.add(i); *s = *s & FLAGS | HEAT | OPEN; x += PAGE; }
                page::drop(p, q - p);
                ok &= page::renew_all(p, q - p);
            } else { ok &= open(p, q - p); }
            p = q;
        }
    }
    release();
    ok
}
/// A big block is about to be given back: its pages are free from now on, and not when somebody finds the time to go through the heap. A photo is
/// some megabytes, and what its decoder needs in between is as much again.
pub fn spare(p: usize, n: usize) {
    // the allocator writes a few words to both ends of what is free
    let (a, e) = ((p + 64 + PAGE - 1) & !(PAGE - 1), (p + n).saturating_sub(64) & !(PAGE - 1));
    if e <= a || !on() || STILL.load(Ordering::Relaxed) { return; }
    runs(a, e, |a, n| { page::blank(a, n); true });
}
/// Open pages, or pages that were packed, on which there is no block of the app any more (blok.rs)
pub fn vacate(a: usize, n: usize) { if on() { runs(a, a + n, |a, n| { page::blank(a, n); true }); } else { page::blank(a, n); } }
/// A big block was just handed out, and what was in there does not matter: whoever fills it need not ask for one page after the other. `zero`: it
/// is to be zeros, which are not written; so what nobody writes to takes no memory. False if there is not enough of it.
pub fn fresh(p: usize, n: usize, zero: bool) -> bool {
    let (a, e) = ((p + PAGE - 1) & !(PAGE - 1), (p + n) & !(PAGE - 1));
    if zero { unsafe { if e <= a { std::ptr::write_bytes(p as *mut u8, 0, n); return true; } std::ptr::write_bytes(p as *mut u8, 0, a - p); std::ptr::write_bytes(e as *mut u8, 0, p + n - e); } }
    if e <= a { return true; }
    let open = |a, k| if zero { page::zero(a, k) } else { n < crate::big::BIG || page::ask(a, k) };
    if on() { runs(a, e, open) } else { open(a, e - a) }
}
/// The C library gave memory at the end of its heap back, or the heaps grew.
pub fn settle(java: Option<usize>) {
    if !ON.load(Ordering::Relaxed) { return; }
    unsafe {
        let c = &mut *C;
        let n = (page::heap_end().saturating_sub(c.lo[0]) / PAGE).min(RANGE);
        hold();
        if n < c.n[0] { c.upset(n, c.n[0] - n); }
        for i in n..c.n[0] { let s = c.st.add(i); if c.has(i) { c.store.free(*c.at.add(i)); } *s = OPEN; }
        c.n[0] = n;
        if let Some(j) = java { c.n[1] = c.n[1].max((j / PAGE).min(RANGE)); }
        c.theirs();
        release();
    }
}
/// How many times slower than they could the hands go round, for measurements; 0: as it turns out to be good
#[cfg(feature = "trace")]
pub static PACE: AtomicU64 = AtomicU64::new(0);
/// For measurements: what it takes to open one page, by what it was before, in microseconds: for one thread while nobody else does anything, for one while three
/// others are busy, and for each of four that do the same with pages of their own. The contents are those of the Java heap of the app that runs. And what the hands take
/// for one page. Before that the packer has to be done with what it has.
#[cfg(feature = "trace")]
pub fn price() -> String {
    const N: usize = 1536;
    if !on() || STILL.load(Ordering::Relaxed) { return "no packing of cold memory\n".into(); }
    for _ in 0..200 { hold(); let owe = unsafe { (*C).owe }; release(); if owe == 0 { break; } std::thread::sleep(std::time::Duration::from_millis(5)); }
    let c = unsafe { &mut *C };
    let mut room = vec![1u8; (N * 2 + 2) * PAGE];
    settle(None);
    let a = (room.as_mut_ptr() as usize + PAGE - 1) & !(PAGE - 1);
    let Some(at) = c.index(a).filter(|i| c.index(a + (N * 2 - 1) * PAGE) == Some(i + N * 2 - 1) && lends(*i)) else { return "the block is not where pages are packed\n".into() };
    let mut one = vec![0u8; PAGE + SLACK];
    let (mut k, mut n) = (0, 0);
    for _ in 0..4 { for i in RANGE..RANGE + c.n[1] {
        if k == N * 2 { break; }
        let mut v = 0u8;
        hold();
        let ok = unsafe { if c.has(i) { c.store.get(*c.at.add(i), one.as_mut_ptr(), false); true } else { *c.st.add(i) & 3 != EMPTY && page::there(c.addr(i), 1, &mut v) && v & 1 != 0 && page::peek(c.addr(i), one.as_mut_ptr()) } };
        release();
        // (what does not get smaller stays open: this is about the others)
        if !ok || one[..PAGE].iter().all(|x| *x == 0) { continue; }
        let mut out = vec![0u8; PAGE + SLACK];
        if unsafe { pack(one.as_ptr(), out.as_mut_ptr(), MOST) }.is_none() { continue; }
        unsafe { std::ptr::copy_nonoverlapping(one.as_ptr(), (a + k * PAGE) as *mut u8, PAGE); }
        k += 1;
        n = n.max(k);
    } }
    if k < N * 2 { return format!("the Java heap has only {n} pages to try this with\n"); }
    let mut o = String::new();
    // `gap`: only every second page, so that no neighbour comes along
    let ready = |packed: bool, known: bool, gap: bool| unsafe {
        for i in 0..N * 2 { ((a + i * PAGE) as *mut u8).write_volatile(((a + i * PAGE) as *const u8).read_volatile()); }
        let c = &mut *C;
        hold();
        let mut t = [0f64; 2];
        let s = std::time::Instant::now();
        if gap { for i in (0..N * 2).step_by(2) { *c.st.add(at + i) = LOCKED; page::protect(a + i * PAGE, PAGE, 0); } } else { for i in 0..N { *c.st.add(at + i) = LOCKED; } for i in (0..N).step_by(64) { page::protect(a + i * PAGE, 64 * PAGE, 0); } }
        t[0] = s.elapsed().as_secs_f64() * 1e6 / N as f64;
        let s = std::time::Instant::now();
        if packed { c.pack_pages(at, if gap { N * 2 } else { N }); if known { for i in 0..N * 2 { let s = c.st.add(at + i); if *s & 3 == PACKED { *s |= HEAT; } } } }
        t[1] = s.elapsed().as_secs_f64() * 1e6 / N as f64;
        release();
        t
    };
    let run = |threads: usize, busy: usize, write: bool, gap: bool, far: bool| -> f64 {
        let (go, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
        std::thread::scope(|s| {
            for _ in 0..busy { s.spawn(|| { go.fetch_add(1, Ordering::SeqCst); while !stop.load(Ordering::Relaxed) { std::hint::spin_loop(); } }); }
            let l: Vec<_> = (0..threads).map(|t| { let go = &go; s.spawn(move || {
                go.fetch_add(1, Ordering::SeqCst);
                while go.load(Ordering::SeqCst) < threads + busy { std::hint::spin_loop(); }
                let b = std::time::Instant::now();
                let m = N / threads;
                // one after the other, or here and there: 617 has nothing in common with the number of pages
                for j in 0..m { let i = t * m + if far { j * 617 % m } else { j }; let p = (a + i * if gap { 2 } else { 1 } * PAGE + 64) as *mut u8; unsafe { let v = p.read_volatile(); if write { p.write_volatile(v); } } }
                b.elapsed().as_secs_f64() * 1e6 / m as f64
            }) }).collect();
            let v: Vec<f64> = l.into_iter().map(|h| h.join().unwrap_or(0.)).collect();
            stop.store(true, Ordering::Relaxed);
            v.iter().sum::<f64>() / v.len() as f64
        })
    };
    let mut hands = [vec![], vec![], vec![]];
    for (name, packed, known, write, gap, far) in [("locked, alone", false, false, false, true, true), ("locked, neighbours come along", false, false, false, false, false), ("packed, lent", true, false, false, true, true), ("packed, lent and then written to", true, false, true, true, true), ("packed, back for good", true, true, false, true, true)] {
        let mut l = vec![];
        for (threads, busy) in [(1, 0), (1, 3), (4, 0)] {
            let mut v: Vec<f64> = (0..5).map(|_| {
                let t = ready(packed, known, gap);
                hands[0].push(t[0]);
                if packed { hands[1].push(t[1]); }
                let r = run(threads, busy, write, gap, far);
                if packed && !known && !write { hold(); let c = unsafe { &mut *C }; let (s, m) = (std::time::Instant::now(), c.lent - c.tail); unsafe { c.collect(c.lent); } hands[2].push(s.elapsed().as_secs_f64() * 1e6 / m.max(1) as f64); release(); }
                r
            }).collect();
            v.sort_by(|x, y| x.total_cmp(y));
            l.push(v[2]);
        }
        o.push_str(&format!("{name}: {:.1} us, with three busy {:.1}, four at once {:.1}\n", l[0], l[1], l[2]));
    }
    let mut mid = |k: usize| { hands[k].sort_by(|x, y| x.total_cmp(y)); hands[k][hands[k].len() / 2] };
    o.push_str(&format!("the hands: locking {:.1}, packing {:.1}, taking back what was lent {:.1}\n", mid(0), mid(1), mid(2)));
    // all of them are pages like any other again
    for i in 0..N * 2 { unsafe { let p = (a + i * PAGE) as *mut u8; p.write_volatile(p.read_volatile()); } }
    drop(room);
    o
}
/// Move the hands: once round in `round` nanoseconds, or slower if much is needed again soon.
/// `most`: somebody waits for a picture, and that is all the time there is (in ns)
pub fn step(now: u64, round: u64, java: usize, rest: bool, most: u64) {
    if !ON.load(Ordering::Relaxed) || STILL.load(Ordering::Relaxed) { return; }
    if BLIND.load(Ordering::SeqCst) == 0 { SINCE.store(0, Ordering::Relaxed); } else {
        let since = SINCE.load(Ordering::Relaxed);
        if since == 0 { SINCE.store(now.max(1), Ordering::Relaxed); }
        if since == 0 || now < since + PATIENCE { return; }
    }
    let helped = helped();
    settle(Some(java));
    #[cfg(feature = "trace")]
    if TRAIL.on() { hold(); unsafe { (*C).stamp(now); } release(); return; }
    unsafe {
        let c = &mut *C;
        if now > c.learn { c.learn = 0; }
        let t = std::time::Instant::now();
        hold();
        let all = c.all();
        let was = c.slow;
        if c.walked >= all {
            let (p, u, l) = (c.count.packed - c.seen.0, c.count.unpacked - c.seen.1, c.count.lent - c.seen.2);
            // memory that is short is worth some work: a page that comes back costs ten microseconds
            c.slow = if u > p / 2 + 64 { (c.slow * 2).min(if round < 1_000_000_000 { 2.max(c.slow) } else { 8 }) } else if u < p / 4 + 64 { (c.slow / 2).max(1) } else { c.slow };
            // An app that needs all of its memory at this moment gets nothing out of this: what goes comes back, and no less is there in the
            // end. Then it is not to take more than an eighth of the time.
            if u + l > p / 2 + 64 && c.pain > (now - c.since) / 8 { c.slow = (was * 2).min(16); } else if u + l > p / 2 + 64 && c.pain > (now - c.since) / 16 { c.slow = c.slow.max(was); }
            // Where the second hand has a processor to itself a page that comes back has cost the app little, and it was away for a while all the same. So
            // it goes as fast as that is cheap: for the app, and for the other processor. What the collector opens does not count: it needs nearly as many
            // pages when the hands are slow. Only if that and all the rest take a quarter of the time they give way as well.
            if helped {
                let time = (now - c.since).max(1);
                let cost = c.pain.saturating_sub(c.swept);
                // An app that is far above the budget pays a tenth of the time however slow they are, most of it for what it needs every few seconds. As long as
                // nobody touches it a sixth is not too much
                let (much, little) = if round <= tinydroid_core::machine::FAR { (6, 8) } else { (10, 16) };
                c.slow = if cost > time / much || c.pain > time / 4 || c.busy > time / 5 { (was + was / 2 + 1).min(16) } else if cost < time / little && c.busy < time / 8 { (was * 3 / 4).max(1) } else { was };
            }
            #[cfg(feature = "trace")]
            if PACE.load(Ordering::Relaxed) != 0 { c.slow = PACE.load(Ordering::Relaxed); }
            c.seen = (c.count.packed, c.count.unpacked, c.count.lent);
            c.count.pain += c.pain / 1000;
            (c.walked, c.pain, c.swept, c.since, c.busy) = (0, 0, 0, now, 0);
        }
        let short = round < 1_000_000_000 && !rest;
        let round = if rest { round } else { round * c.slow };
        // Where memory is short the hands go round several times a second, and an app does not need everything in each of these rounds: what somebody came
        // back for is left alone for a second, however many rounds that is
        c.warm = if short { 1_000_000_000u64.div_ceil(round).clamp(1, 7) as u8 } else { 3 } * HEAT;
        let dt = (now - c.last).min(round / 3);
        if c.last == 0 || now - c.last > round * 2 { c.second = (c.first + all / 2) % all.max(1); }
        c.last = now;
        // what was lent a step ago or earlier; what there is no time for has to wait for the next step
        let to = if rest { c.lent } else { c.mark };
        c.collect_for(to, DOSE.min(std::time::Duration::from_nanos(most)));
        c.mark = c.lent;
        let n = (all as u128 * dt as u128 / round.max(1) as u128) as usize;
        // when there is nothing left it is better to wait once more than to take it from others
        let dose = if round <= 125_000_000 { DOSE * 2 } else { DOSE };
        // the hands stay as far apart as they are; where time is short they go in small steps, and both of them count. The first hand does not look at the
        // clock while it takes one: what a page of the Java heap refers to is written down before it is locked, and that takes up to ten microseconds
        let few = if most == u64::MAX { 512 } else { 64 };
        let (part, mut left) = if most == u64::MAX { (n, n) } else { (128, n) };
        let dose = dose.min(std::time::Duration::from_nanos(most));
        // the other one follows as fast as it can
        while helped && left > 0 {
            let k = c.walk(false, left.min(few), rest, dose);
            c.walked += k;
            c.owe = (c.owe + k).min(all);
            left -= k;
            if t.elapsed() >= dose { left = 0; }
        }
        while left > 0 {
            let k = c.walk(true, left.min(part), rest, dose.saturating_sub(if most == u64::MAX { Default::default() } else { t.elapsed() }));
            c.walk(false, k, rest, dose);
            c.walked += k;
            left -= k;
            if k < part || most == u64::MAX || t.elapsed() >= dose { break; }
        }
        // holes take a sixteenth at the most, and half of that when there is time
        for _ in 0..24 { if helped || c.store.dead * if rest { 32 } else { 16 } < c.store.held || t.elapsed().as_nanos() as u64 >= most.min(4_000_000) || !c.tidy() { break; } }
        c.count.steps += 1;
        c.pain += t.elapsed().as_nanos() as u64;
        let work = c.watch(round, false) && helped || c.owe != 0;
        release();
        if work { ring(); }
    }
}
/// The hands rest, because an app needs all it has at this moment. That is not true of players that wait, whose pictures are most of it as a rule.
pub fn frames() {
    if !on() || STILL.load(Ordering::Relaxed) || BLIND.load(Ordering::SeqCst) != 0 || !helped() { return; }
    #[cfg(feature = "trace")]
    if TRAIL.on() { return; }
    hold();
    let work = unsafe { let c = &mut *C; let t = std::time::Instant::now(); let work = c.watch(1_000_000_000, true); c.pain += t.elapsed().as_nanos() as u64; work };
    release();
    if work { ring(); }
}
/// What nobody has asked for in a long time is packed as small as it gets, for at most `most` ns. Says after how many that is to go on (u64::MAX: when
/// there is more). Where the second hand has its own thread, that is where this happens.
pub fn squeeze(most: u64) -> u64 { if HELP.load(Ordering::Relaxed) == THERE { u64::MAX } else { squeezing(most, false) } }
fn squeezing(most: u64, aside: bool) -> u64 {
    // nothing is packed any more, or not here
    let over = || !on() || STILL.load(Ordering::Relaxed) || aside && HELP.load(Ordering::Relaxed) != THERE;
    if over() { return u64::MAX; }
    #[cfg(feature = "trace")]
    if TRAIL.on() { return 1_000_000_000; }
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::Acquire) { return 100_000_000; }
    let t = std::time::Instant::now();
    let (mut last, mut used, mut again) = (0, false, 0);
    unsafe {
        let c = &mut *C;
        // the pages as they are, what comes out, and what `press` needs
        let (raw, out, work) = (c.work, c.work.add(MANY * PAGE + SLACK), c.work.add((2 * MANY + 1) * PAGE + 2 * SLACK) as *mut Work);
        let mut ready = false;
        if c.redo != usize::MAX { used = true; if redo(most, raw, out) { again = 1; } }
        while again == 0 {
            let one = t.elapsed().as_nanos() as u64;
            if one + last * 3 / 2 > most { break; }
            let mut l = [0u32; MANY];
            after_others();
            if over() { release(); again = u64::MAX; break; }
            let now = c.clock();
            if now < c.wait { again = if c.wait == u64::MAX { c.wait } else { c.wait - now }; release(); break; }
            let Some(n) = c.cold_ones(&mut l) else {
                // Once round. What was too young will be old enough some time; other than that only what is packed from now on counts
                c.wait = if c.old { now + (c.long() as u64 * 500_000_000).max(50_000_000) } else { u64::MAX };
                (c.third, c.old) = (0, false);
                release();
                continue;
            };
            let own = if n > 0 { own(l[0] as usize) } else { None };
            if n < 2 && own.is_none() { release(); continue; }
            let (mut was, mut age, mut size) = (0, u32::MAX, [0; MANY]);
            let sec = c.sec();
            for k in 0..n {
                let at = *c.at.add(l[k] as usize);
                let h = c.store.head(at);
                size[k] = h.size() / h.n();
                was += h.size();
                age = age.min(h.age(sec));
                c.store.get(at, raw.add(k * PAGE), false);
                c.store.busy[k] = at;
            }
            release();
            // nobody waits for this: the pages can be used meanwhile, and if somebody writes to one of them all of it was for nothing
            used = true;
            if let Some(own) = own {
                // each on its own, and none waits until all are done
                let k = &mut *(work as *mut heap::Work);
                if !std::mem::replace(&mut ready, true) { heap::ready(own, k); }
                for (j, i) in l[..n].iter().enumerate() {
                    let r = heap::best(own, raw.add(j * PAGE), base(*i as usize), out, size[j] * 31 / 32, k);
                    after_others();
                    if !over() && c.store.busy[j] == *c.at.add(*i as usize) && c.has(*i as usize) {
                        let a = c.at.add(*i as usize);
                        let at = match r { Some(r) => c.store.put(&[*i], out, r, sec.wrapping_sub(age), true), None => u32::MAX };
                        if at == u32::MAX { let p = c.store.place(*a) as *mut u32; p.write(p.read() | TRIED); } else {
                            // the others that were pressed together with it are still what they were
                            let busy = c.store.busy;
                            c.store.free(*a);
                            (*a, c.store.busy) = (at, busy);
                            c.count.pressed += 1;
                        }
                    }
                    c.store.busy[j] = u32::MAX;
                    release();
                }
                if over() { again = u64::MAX; break; }
                last = t.elapsed().as_nanos() as u64 - one;
                continue;
            }
            let r = press(raw, n, out, was * 15 / 16, work);
            // (that was the same memory)
            ready = false;
            after_others();
            if over() { release(); again = u64::MAX; break; }
            if (0..n).all(|k| c.store.busy[k] == *c.at.add(l[k] as usize) && c.has(l[k] as usize)) {
                let at = match r { Some(r) => c.store.put(&l[..n], out, r, sec.wrapping_sub(age), false), None => u32::MAX };
                for (k, i) in l[..n].iter().enumerate() {
                    let a = c.at.add(*i as usize);
                    if at == u32::MAX { let p = c.store.place(*a) as *mut u32; p.write(p.read() | TRIED); } else { c.store.free(*a); *a = at | (k as u32) << 26; c.count.pressed += 1; }
                }
            }
            c.store.busy = [u32::MAX; MANY];
            release();
            last = t.elapsed().as_nanos() as u64 - one;
        }
        if used {
            page::blank(c.work as usize, WORK);
            // on its own thread the second hand does that next
            while !aside && (t.elapsed().as_nanos() as u64) < most { after_others(); let more = c.store.dead * 32 > c.store.held && c.tidy(); release(); if !more { break; } }
            c.count.pressing += t.elapsed().as_micros() as u64;
        }
    }
    BUSY.store(false, Ordering::Release);
    again
}
/// Memory that `squeeze` works with: it is given back every time
const WORK: usize = ((2 * MANY + 1) * PAGE + 2 * SLACK + if std::mem::size_of::<Work>() > std::mem::size_of::<heap::Work>() { std::mem::size_of::<Work>() } else { std::mem::size_of::<heap::Work>() } + PAGE - 1) & !(PAGE - 1);
/// Makes the dictionary for the Java heap (pack/heap.rs) once enough of it is packed, from pages all over it. Takes some 40 ms, so this is only for the thread
/// that nobody waits for; what was packed before then follows (`redo`). True: it is there now, and was not before.
unsafe fn own_way() -> bool {
    if !OWN.load(Ordering::Relaxed).is_null() { return false; }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let c = &mut *C;
    after_others();
    let (n, now, many) = (c.n[1], c.clock(), JAVA.load(Ordering::Relaxed));
    release();
    if !on() || STILL.load(Ordering::Relaxed) || n < many || now < NEXT.load(Ordering::Relaxed) { return false; }
    // (without the lock: this only counts)
    let is = |i: usize| c.st.add(RANGE + i).read_volatile() & 3 == PACKED;
    let all = (0..n).filter(|i| is(*i)).count();
    if all < many { NEXT.store(now + 500_000_000, Ordering::Relaxed); return false; }
    let size = |n: usize| (n + PAGE - 1) & !(PAGE - 1);
    let (gs, os) = (size(std::mem::size_of::<heap::Gather>()), size(std::mem::size_of::<heap::Own>()));
    let (g, o) = (page::grab(gs), page::grab(os));
    if g == 0 || o == 0 { NEXT.store(u64::MAX, Ordering::Relaxed); return false; }
    let (gather, own) = (&mut *(g as *mut heap::Gather), &mut *(o as *mut heap::Own));
    let (mut k, mut seen, mut one) = (0, 0, [0u8; PAGE + SLACK]);
    for i in 0..n {
        if k == heap::SOME { break; }
        if !is(i) { continue; }
        seen += 1;
        if seen * heap::SOME.min(all) <= k * all { continue; }
        after_others();
        let there = on() && is(i);
        if there { c.store.get(*c.at.add(RANGE + i), one.as_mut_ptr(), false); }
        release();
        if there { heap::turn(one.as_ptr(), gather.pages[k].as_mut_ptr(), base(i)); k += 1; }
    }
    heap::gather(gather, k, own);
    page::drop(g, gs);
    after_others();
    OWN.store(own, Ordering::Release);
    // what was pressed already is looked at again
    (c.third, c.wait, c.redo) = (0, 0, 0);
    release();
    true
}
/// What was packed the general way before there was a dictionary takes twice the room, and an app that is always busy would keep it like that for minutes: `best` is slow
/// and waits until pages are old. So once, right after the dictionary was made, all of it is packed again the quick way, some 30 us a page. For at most `most` ns; true: there is more.
unsafe fn redo(most: u64, raw: *mut u8, out: *mut u8) -> bool {
    let (c, t) = (&mut *C, std::time::Instant::now());
    loop {
        after_others();
        if !on() || STILL.load(Ordering::Relaxed) { release(); return false; }
        let end = c.n[1].min(c.redo.saturating_add(2048));
        let general = |c: &Cold, i: usize| *c.st.add(i) & 3 == PACKED && { let at = *c.at.add(i); let h = c.store.head(at); h.n() > 1 || !heap::ours(c.store.place(at).add(8)) };
        while c.redo < end && !general(c, RANGE + c.redo) { c.redo += 1; }
        if c.redo >= c.n[1] { c.redo = usize::MAX; release(); return false; }
        if c.redo == end { release(); continue; }
        let i = RANGE + c.redo;
        c.redo += 1;
        let at = *c.at.add(i);
        let h = c.store.head(at);
        c.store.get(at, raw, false);
        c.store.busy[0] = at;
        release();
        // (it may be used meanwhile, as in `squeezing`)
        let l = small(i, raw, out, h.size() / h.n() * 31 / 32);
        after_others();
        if let Some(l) = l.filter(|_| on() && c.store.busy[0] == *c.at.add(i) && c.has(i)) {
            let to = c.store.put(&[i as u32], out, l, h.0 >> 19, false);
            if to != u32::MAX { c.store.free(at); *c.at.add(i) = to; }
        }
        c.store.busy[0] = u32::MAX;
        release();
        if t.elapsed().as_nanos() as u64 >= most { return true; }
    }
}
/// So many packed pages of the Java heap make a dictionary worth it. TINYDROID_JAVA changes it, for tests
static JAVA: AtomicUsize = AtomicUsize::new(MANY_JAVA);
/// After so many seconds a page is old. TINYDROID_OLD changes it, for tests
static OLD: AtomicU32 = AtomicU32::new(30);
/// Somebody touches the screen after a rest.
pub fn wake(now: u64) {
    if !ON.load(Ordering::Relaxed) || STILL.load(Ordering::Relaxed) { return; }
    hold();
    unsafe { (*C).wake(now); }
    release();
}
/// Between two turns of the device: is there more to come back after that?
pub fn go_on(now: u64) {
    if !ON.load(Ordering::Relaxed) || STILL.load(Ordering::Relaxed) { return; }
    let c = unsafe { &*C };
    if c.eager.iter().any(|q| q.1 != 0) { let t = c.clock(); if c.eager.iter().any(|q| q.1 != 0 && q.2 <= t) { ring(); } }
    if c.dues.0 >= c.dues.1 || now < c.due_at { return; }
    hold();
    unsafe { (*C).go_on(now); }
    release();
}
/// For a while nothing is to be packed: whoever needs what is only locked need not ask for it page by page.
pub fn relax() {
    if !on() { return; }
    unsafe {
        let c = &mut *C;
        for r in 0..RANGES {
            let mut i = 0;
            while i < c.n[r] {
                let f = *c.st.add(r * RANGE + i) & !HOT;
                if f & 3 != LOCKED { i += 1; continue; }
                hold();
                let mut n = 0;
                while i + n < c.n[r] && n < 4096 && *c.st.add(r * RANGE + i + n) & !HOT == f { *c.st.add(r * RANGE + i + n) = f & !3 | HEAT | OPEN; n += 1; }
                if n > 0 && !page::protect(c.addr(r * RANGE + i), n * PAGE, if f & RO != 0 { 1 } else { 3 }) { page::die("cold memory: cannot open pages\n"); }
                release();
                i += n.max(1);
            }
        }
    }
}
/// Pages that somebody has come back for so far, and the time that took (ns)
pub fn opened() -> (u64, u64) { if !on() { return (0, 0); } let c = unsafe { &*C }; let n = &c.count; (n.faults + n.unpacked + n.lent + n.scanned, n.pain * 1000 + c.pain) }
/// For the log: what is in memory by place, as the first hand has seen it on its last way round, and what is packed of it; and what keeps it from being less: how
/// many pages come back since the last time, what that costs, and how much slower the hands go round because of that
pub fn parts() -> String {
    if !on() || STILL.load(Ordering::Relaxed) { return String::new(); }
    let c = unsafe { &*C };
    let mb = |p: usize| (p * PAGE + (1 << 19)) >> 20;
    let mut o = String::new();
    for (r, name) in ["program heap", "Java heap", "libraries and stacks of the app", "big blocks", "Dart heap", "blocks of the app"].iter().enumerate() {
        let packed = (0..c.n[r]).filter(|i| unsafe { *c.st.add(r * RANGE + i) } & 3 == PACKED).count();
        let there = c.was[r].max(c.here[r]) as usize;
        if mb(there + packed) != 0 { o.push_str(&format!("{name} {}{}, ", mb(there), if mb(packed) != 0 { format!(" (+{} packed)", mb(packed)) } else { String::new() })); }
    }
    o.push_str(&format!("room for what is packed {}", (c.store.held + (1 << 19)) >> 20));
    static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    let (n, ns) = opened();
    let now = c.born.elapsed().as_millis() as u64;
    let [t, k, w] = std::array::from_fn(|i| { let v = [now, n, ns][i]; v - LAST[i].swap(v, Ordering::Relaxed).min(v) });
    if t > 0 { o.push_str(&format!(", {} pages a second opened again ({:.1}% of the time), {}x slower", k * 1000 / t, w as f64 / t as f64 / 1e4, c.slow)); }
    o
}
/// The same, counted at this moment and page by page, which takes milliseconds: for the script command `isi`. MiB of each place: used within the last rounds,
/// used before that, lent, locked, packed, given back as zeros. `kinds`: what sort of region each 64 KiB of the Java heap are, and the names of those
#[cfg(feature = "trace")]
pub fn exact(kinds: &[u8], names: &[&str]) -> String {
    if !on() { return String::new(); }
    let c = unsafe { &mut *C };
    c.theirs();
    let mb = |p: usize| format!("{:.1}", p as f64 * PAGE as f64 / 1048576.0);
    let mut o = String::new();
    let mut sum = 0;
    let mut sorts = vec![[0usize; 2]; names.len()];
    for (r, name) in ["program", "java", "guest", "big", "cage", "blok"].iter().enumerate() {
        let mut n = [0usize; 6];
        let mut i = 0;
        // how much of the store is for these
        let mut size = 0;
        hold();
        for i in r * RANGE..r * RANGE + c.n[r] { unsafe { if c.has(i) { let h = c.store.head(*c.at.add(i)); size += h.size() / h.n(); } } }
        release();
        while i < c.n[r] {
            let k = (c.n[r] - i).min(512);
            let ok = unsafe { if r < 2 { page::there(c.lo[r] + i * PAGE, k, c.inc) } else { page::written(c.lo[r] + i * PAGE, k, c.inc) } };
            for j in 0..k {
                let (s, there) = unsafe { (*c.st.add(r * RANGE + i + j), ok && *c.inc.add(j) & 1 != 0) };
                if r == 1 { if let Some(t) = kinds.get((i + j) / 16).and_then(|x| sorts.get_mut(*x as usize)) { t[0] += there as usize; t[1] += (s & 3 == PACKED) as usize; } }
                match s & 3 { PACKED => n[4] += 1, EMPTY => n[5] += 1, _ if !there => {} LOCKED => n[3] += 1, _ if lends(r * RANGE) && s & COPY != 0 => n[2] += 1, _ => n[(s & HOT == 0) as usize] += 1 }
            }
            i += k;
        }
        sum += n[..4].iter().sum::<usize>();
        o.push_str(&format!("{name}: hot {} cool {} lent {} locked {}, packed {} zero {}, takes {:.1}\n", mb(n[0]), mb(n[1]), mb(n[2]), mb(n[3]), mb(n[4]), mb(n[5]), size as f64 / 1048576.0));
        if r == 1 { for (t, name) in sorts.iter().zip(names) { if t[0] + t[1] != 0 { o.push_str(&format!("  {name}: {} there, {} packed\n", mb(t[0]), mb(t[1]))); } } }
    }
    let pressed = (0..RANGES).flat_map(|r| (r * RANGE..r * RANGE + c.n[r])).filter(|i| unsafe { c.has(*i) && c.store.head(*c.at.add(*i)).n() > 1 }).count();
    let kinds = (RANGE..RANGE + c.n[1]).filter(|i| unsafe { c.has(*i) }).fold([[0usize; 2]; 3], |mut a, i| { let at = unsafe { *c.at.add(i) }; let h = unsafe { c.store.head(at) }; let k = if unsafe { heap::ours(c.store.place(at).add(4 + 4 * h.n())) } && h.n() == 1 { 1 + h.tried() as usize } else { 0 }; a[k][0] += 1; a[k][1] += h.size() / h.n(); a });
    if kinds[1][0] + kinds[2][0] > 0 { o.push_str(&format!("java heap: {}\n", ["the general way", "with the dictionary", "with it, as small as it gets"].iter().zip(kinds).map(|(n, k)| format!("{n} {} in {:.1} MB ({} bytes a page)", k[0], k[1] as f64 / 1048576.0, k[1] / k[0].max(1))).collect::<Vec<_>>().join(", "))); }
    o.push_str(&format!("store {:.1} ({:.1} used, {:.1} holes; {} pages pressed), all of these {}", c.store.held as f64 / 1048576.0, c.store.bytes as f64 / 1048576.0, c.store.dead as f64 / 1048576.0, pressed, mb(sum + c.store.held / PAGE)));
    o
}
/// For measurements: the contents of all packed pages, a file for each place, and next to it the numbers of the pages there (<place>.idx, u32). <place>-open: those that are
/// open although nobody has asked for them in a while
#[cfg(feature = "trace")]
pub fn dump(folder: &str) {
    if !on() { return; }
    let _ = std::fs::create_dir_all(folder);
    let c = unsafe { &mut *C };
    for (r, name) in ["program", "java", "guest", "big", "cage", "blok"].iter().enumerate() {
        let (mut b, mut at): (Vec<u8>, Vec<u8>) = (vec![], vec![]);
        let mut one = vec![0u8; PAGE + SLACK];
        for i in 0..c.n[r] {
            hold();
            let ok = unsafe { *c.st.add(r * RANGE + i) & 3 == PACKED };
            if ok { unsafe { c.store.get(*c.at.add(r * RANGE + i), one.as_mut_ptr(), true); } }
            release();
            if ok { b.extend_from_slice(&one[..PAGE]); at.extend_from_slice(&(i as u32).to_le_bytes()); }
        }
        let _ = std::fs::write(format!("{folder}/{name}.idx"), &at);
        let _ = std::fs::write(format!("{folder}/{name}.bin"), &b);
        // and those that are open although nobody has asked for them in a while: most of them could not be packed
        b.clear(); at.clear();
        for i in (0..c.n[r]).step_by(512) {
            let (k, a) = ((c.n[r] - i).min(512), c.lo[r] + i * PAGE);
            if !unsafe { if r < 2 { page::there(a, k, c.inc) } else { page::written(a, k, c.inc) } } { continue; }
            for j in 0..k {
                if unsafe { *c.inc.add(j) & 1 == 0 || *c.st.add(r * RANGE + i + j) & (3 | HOT) != OPEN } { continue; }
                b.extend_from_slice(unsafe { std::slice::from_raw_parts((a + j * PAGE) as *const u8, PAGE) });
                at.extend_from_slice(&((i + j) as u32).to_le_bytes());
            }
        }
        let _ = std::fs::write(format!("{folder}/{name}-open.idx"), &at);
        let _ = std::fs::write(format!("{folder}/{name}-open.bin"), &b);
    }
}
/// The same for the holes in the program's heap: what the allocator of glibc keeps of it, and in which pages. Goes from block to block
#[cfg(all(feature = "trace", unix, target_pointer_width = "64"))]
pub fn holes() -> String {
    if !on() { return String::new(); }
    let c = unsafe { &*C };
    let (lo, hi) = (c.lo[0] + 15 & !15, page::heap_end());
    let word = |a: usize| unsafe { (a as *const usize).read() };
    let (mut p, mut used, mut free, mut nu, mut nf, mut small) = (lo, 0, 0, 0usize, 0usize, 0usize);
    // bytes of holes in each page
    let mut gone = vec![0u16; (hi - lo) / PAGE + 1];
    let mut sizes = [[0usize; 2]; 64];
    while p + 16 < hi {
        let n = word(p + 8) & !7;
        if n < 32 || n & 15 != 0 || p + n > hi { return format!("holes: the heap cannot be read at {p:x} (size {n:x})\n"); }
        let live = p + n + 16 > hi || word(p + n + 8) & 1 != 0;
        let k = if n <= 512 { n / 32 } else { 16 + (n / 512).ilog2() as usize * 2 };
        if live { used += n; nu += 1; sizes[k][0] += n; if n <= 1024 { small += 1; } } else {
            free += n; nf += 1; sizes[k][1] += n;
            let (mut a, e) = (p + 16, p + n);
            while a < e { let m = (PAGE - (a - lo) % PAGE).min(e - a); gone[(a - lo) / PAGE] += m as u16; a += m; }
        }
        p += n;
    }
    let mut o = format!("holes: {} KiB in {nu} blocks ({small} up to 1 KiB), {} KiB in {nf} holes\n", used >> 10, free >> 10);
    let mut by = [[0usize; 2]; 3];
    for (i, g) in gone.iter().enumerate() { if let Some(s) = c.index(lo + i * PAGE).map(|i| unsafe { *c.st.add(i) } & 3) { let k = match s { PACKED => 1, EMPTY => 2, _ => 0 }; by[k][0] += *g as usize; by[k][1] += (*g as usize > PAGE - 64) as usize; } }
    o.push_str(&format!("of the holes {} KiB in open pages ({} pages are only that), {} KiB in packed ones ({} only that), {} KiB in empty ones\n", by[0][0] >> 10, by[0][1], by[1][0] >> 10, by[1][1], by[2][0] >> 10));
    for (k, [u, f]) in sizes.iter().enumerate() { if u + f != 0 { o.push_str(&format!("  {:>7}: {:>6} KiB used {:>6} KiB free\n", if k < 17 { k * 32 } else { 512 << (k - 16) / 2 }, u >> 10, f >> 10)); } }
    o
}
/// (pages open, locked, packed, empty), bytes of packed pages, bytes held for them, counters
pub fn stats() -> Option<([usize; 4], usize, usize, Count)> {
    if !ON.load(Ordering::Relaxed) { return None; }
    unsafe {
        let c = &*C;
        let mut k = [0; 4];
        for r in 0..RANGES { for i in 0..c.n[r] { let s = *c.st.add(r * RANGE + i); if r < 2 || s & MINE != 0 { k[(s & 3) as usize] += 1; } } }
        Some((k, c.store.bytes, c.store.held, Count { slow: c.slow, toil: c.toil / 1_000_000, pain: c.count.pain + c.pain / 1000, ..c.count }))
    }
}

/// For the profiler: in which place does this address lie, and what is with its page? None if nobody looks after it.
#[allow(dead_code)]
pub fn state(a: usize) -> Option<(usize, u8)> { if !on() { return None; } unsafe { let c = &*C; c.index(a).map(|i| (i / RANGE, *c.st.add(i))) } }
/// Which pages of the program's heap are open? For whoever is going to open others by looking for what is on them
#[cfg(feature = "trace")]
pub fn open_pages() -> std::collections::HashSet<usize> { if !on() { return Default::default(); } unsafe { let c = &*C; let v = (0..c.n[0]).filter(|i| *c.st.add(*i) & 3 == OPEN).map(|i| c.addr(i) >> 12); v.collect() } }
/// The places whose pages are packed, and the store: address, bytes
#[cfg(feature = "trace")]
pub fn grounds() -> Vec<(usize, usize)> { if !on() { return vec![]; } unsafe { let c = &*C; (0..RANGES).map(|r| (c.lo[r], c.n[r] * PAGE)).chain([(c.store.mem as usize, CHUNKS * CHUNK)]).collect() } }
/// How much of these bytes takes memory as it is?
pub fn open_bytes(a: usize, n: usize) -> usize {
    let there = |p: usize| { let mut v = 0u8; page::there(p & !(PAGE - 1), 1, &mut v) && v & 1 != 0 };
    let c = if ON.load(Ordering::Relaxed) { Some(unsafe { &*C }) } else { None };
    (a..a + n).step_by(PAGE).map(|p| if there(p) && c.and_then(|c| c.index(p)).map_or(true, |i| unsafe { *c.unwrap().st.add(i) & 3 < PACKED }) { PAGE.min(n) } else { 0 }).sum::<usize>().min(n)
}

/// How much of them is packed, and how many bytes that takes
#[cfg(feature = "trace")]
pub fn packed_bytes(a: usize, n: usize) -> (usize, usize) {
    if !on() { return (0, 0); }
    let c = unsafe { &*C };
    let mut r = (0, 0);
    hold();
    for p in (a & !(PAGE - 1)..a + n).step_by(PAGE) { unsafe { if let Some(i) = c.index(p) { if *c.st.add(i) & 3 == PACKED { let h = c.store.head(*c.at.add(i)); r.0 += PAGE; r.1 += h.size() / h.n(); } } } }
    release();
    r
}

/// Where the packed pages are
#[cfg(windows)]
pub fn store() -> (usize, usize) { if on() { unsafe { ((*C).store.mem as usize, CHUNKS * CHUNK) } } else { (0, 0) } }
/// These pages lost their contents, and what is packed of them goes, too.
pub fn dropped(a: usize, n: usize) {
    if !ON.load(Ordering::Relaxed) { return; }
    let c = unsafe { &mut *C };
    for k in 0..RANGES {
        let (x, y) = (a.max(c.lo[k]), (a + n).min(c.lo[k] + c.n[k] * PAGE));
        if x < y { hold(); unsafe { c.forget(k * RANGE + (x - c.lo[k]) / PAGE, (y - x) / PAGE); } release(); }
    }
}

// ---- what the guest has mapped ----
fn pages(a: usize, n: usize) -> impl Iterator<Item = usize> { let l = unsafe { (*C).lo }; let at = |k: usize| if l[k] != 0 && a >= l[k] && a - l[k] < RANGE * PAGE { Some((k * RANGE, (a - l[k]) / PAGE)) } else { None }; let (s, i, m) = match at(2).or(at(3)).or(at(4)).or(at(BLOK)) { Some((s, i)) => (s, i, n.div_ceil(PAGE).min(RANGE - i)), None => (0, 0, 0) }; s + i..s + i + m }
pub fn on() -> bool { ON.load(Ordering::Relaxed) }
/// The guest may use its pages like this from now on. `file`: a page that is dropped comes back from a
/// file. `look`: its contents are its own, so they can be packed.
pub fn guest(a: usize, n: usize, prot: i32, file: bool, look: bool) {
    if !on() { return; }
    hold();
    unsafe { let c = &mut *C; c.theirs(); let f = if look && prot & 1 != 0 { MINE | if prot & 2 == 0 { RO } else { 0 } | if file { FILE } else { 0 } } else { 0 }; for i in pages(a, n) { c.upset(i, 1); *c.st.add(i) = f | OPEN; }
        if let (Some(i), true) = (c.index(a), n / PAGE >= LARGE) { if i / RANGE == 3 { c.lose(i, n / PAGE); if let Some(k) = c.frames.iter().position(|f| f.n == 0) { c.frames[k] = Frame { i, n: (n / PAGE).min(RANGE - i % RANGE), at: c.clock() + 500_000_000, ..Default::default() }; } } } }
    release();
}
/// Bring everything back that is packed or locked: somebody changes the pages from outside.
pub fn whole(a: usize, n: usize) {
    if !on() { return; }
    hold();
    unsafe { let c = &mut *C; for i in pages(a, n) { if *c.st.add(i) & MINE != 0 && *c.st.add(i) & 3 != OPEN { c.open(i); } } }
    release();
}
/// These pages are not in use any more.
pub fn gone(a: usize, n: usize) {
    if !on() { return; }
    hold();
    unsafe { let c = &mut *C; if let Some(i) = c.index(a) { c.lose(i, n.div_ceil(PAGE)); } for i in pages(a, n) { c.upset(i, 1); let s = c.st.add(i); if c.has(i) { c.store.free(*c.at.add(i)); } *s = OPEN; } }
    release();
}
