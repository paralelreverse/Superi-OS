//! An allocator that checks what others trust: is a block given back with the size and alignment it was asked for with, only once, and has
//! nobody written in front of it, behind it, or into it afterwards? Whoever gets that wrong is told so and stopped, because the damage
//! shows much later and somewhere else. Only for tests: TINYDROID_STRICT_HEAP=1, and always in the tests of this crate.
use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::*;

/// What it needs from the system: is it wanted (asked once, without memory; a good moment to say so), and the last words
pub struct Sys { pub on: fn() -> bool, pub end: fn(&str) -> ! }
pub struct Strict<A: GlobalAlloc> { pub inner: A, pub sys: Sys }
const LIVE: u64 = 0x6c69_7665_2062_6c6b;
const DEAD: u64 = 0x6465_6164_2062_6c6b;
const EDGE: u64 = 0xa5a5_5a5a_c3c3_3c3c;
const FREE: u8 = 0xdd;
/// In front of a block, up against it: a mark that depends on the place, the size, the alignment, an edge
#[repr(C)] struct Head { mark: u64, n: usize, al: usize, edge: u64 }
const HEAD: usize = std::mem::size_of::<Head>();
/// Behind it
const TAIL: usize = 16;
static ON: AtomicU8 = AtomicU8::new(0);
/// Blocks that were given back stay for a while, so that somebody who still writes to them is caught: a ring of them, and how much they hold
const LATER: usize = 8192;
const ROOM: usize = 48 << 20;
static mut RING: [usize; LATER] = [0; LATER];
static mut AT: (usize, usize, usize) = (0, 0, 0); // the oldest, how many, how many bytes
static BUSY: AtomicBool = AtomicBool::new(false);

/// Text without memory for it
struct Line { b: [u8; 512], n: usize }
impl std::fmt::Write for Line { fn write_str(&mut self, s: &str) -> std::fmt::Result { let k = s.len().min(self.b.len() - self.n); self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]); self.n += k; Ok(()) } }

impl<A: GlobalAlloc> Strict<A> {
    #[inline]
    fn on(&self) -> bool { match ON.load(Ordering::Relaxed) { 0 => { let y = (self.sys.on)(); ON.store(1 + y as u8, Ordering::Relaxed); y } v => v == 2 } }
    fn end(&self, f: std::fmt::Arguments) -> ! { let mut l = Line { b: [0; 512], n: 0 }; let _ = std::fmt::Write::write_fmt(&mut l, f); (self.sys.end)(std::str::from_utf8(&l.b[..l.n]).unwrap_or("heap: ?\n")) }
    /// Bytes in front of a block, and the layout of all of it
    fn whole(n: usize, al: usize) -> Option<(usize, Layout)> { let al = al.max(16); let front = HEAD.next_multiple_of(al); Some((front, Layout::from_size_align(front.checked_add(n)?.checked_add(TAIL)?, al).ok()?)) }
    unsafe fn make(&self, l: Layout, zero: bool) -> *mut u8 {
        let Some((front, w)) = Self::whole(l.size(), l.align()) else { return std::ptr::null_mut() };
        let b = if zero { self.inner.alloc_zeroed(w) } else { self.inner.alloc(w) };
        if b.is_null() { return b; }
        let p = b.add(front);
        // what is in new memory means nothing, and nobody is to rely on zeros
        if !zero { std::ptr::write_bytes(p, 0xcd, l.size().min(4096)); }
        (p.sub(HEAD) as *mut Head).write(Head { mark: LIVE ^ p as u64, n: l.size(), al: l.align(), edge: EDGE });
        for k in 0..TAIL { *p.add(l.size() + k) = 0xa5 ^ k as u8; }
        p
    }
    /// Is this a block as it should be?
    unsafe fn check(&self, p: *mut u8, l: Layout, what: &str) {
        let h = &*(p.sub(HEAD) as *const Head);
        if h.mark == DEAD ^ p as u64 { self.end(format_args!("heap: block {p:p} of {} bytes was given back already ({what})\n", h.n)); }
        if h.mark != LIVE ^ p as u64 || h.edge != EDGE { self.end(format_args!("heap: {p:p} is no block, or somebody wrote in front of it ({what} of {} bytes): {:x} {:x} {:x} {:x}\n", l.size(), h.mark, h.n, h.al, h.edge)); }
        if h.n != l.size() || h.al != l.align() { self.end(format_args!("heap: block {p:p} has {} bytes with alignment {}, {what} says {} with {}\n", h.n, h.al, l.size(), l.align())); }
        for k in 0..TAIL { if *p.add(h.n + k) != 0xa5 ^ k as u8 { self.end(format_args!("heap: somebody wrote {k} bytes behind block {p:p} of {} bytes ({what})\n", h.n)); } }
    }
    /// A block has waited long enough: did anybody write into it meanwhile?
    unsafe fn leave(&self, p: *mut u8) {
        let h = &*(p.sub(HEAD) as *const Head);
        let (n, al) = (h.n, h.al);
        if h.mark != DEAD ^ p as u64 { self.end(format_args!("heap: the head of block {p:p} was written to after it had been given back: {:x} {:x} {:x}\n", h.mark, h.n, h.al)); }
        let seen = std::slice::from_raw_parts(p, n.min(1 << 16));
        if let Some(k) = seen.iter().position(|b| *b != FREE) { self.end(format_args!("heap: block {p:p} of {n} bytes was written to at {k} after it had been given back: {:x?}\n", &seen[k..(k + 16).min(seen.len())])); }
        let (front, w) = Self::whole(n, al).unwrap();
        (*(p.sub(HEAD) as *mut Head)).mark = 0;
        self.inner.dealloc(p.sub(front), w);
    }
    #[allow(static_mut_refs)]
    unsafe fn later(&self, p: *mut u8, n: usize) {
        std::ptr::write_bytes(p, FREE, n.min(1 << 16));
        (*(p.sub(HEAD) as *mut Head)).mark = DEAD ^ p as u64;
        while BUSY.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() { std::hint::spin_loop(); }
        while AT.1 == LATER || AT.1 > 0 && AT.2 + n > ROOM {
            let q = RING[AT.0] as *mut u8;
            AT.0 = (AT.0 + 1) % LATER;
            AT.1 -= 1;
            AT.2 -= (*(q.sub(HEAD) as *const Head)).n;
            self.leave(q);
        }
        RING[(AT.0 + AT.1) % LATER] = p as usize;
        AT.1 += 1;
        AT.2 += n;
        BUSY.store(false, Ordering::Release);
    }
}
unsafe impl<A: GlobalAlloc> GlobalAlloc for Strict<A> {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { if !self.on() { return self.inner.alloc(l); } self.make(l, false) }
    #[inline]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 { if !self.on() { return self.inner.alloc_zeroed(l); } self.make(l, true) }
    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { if !self.on() { return self.inner.dealloc(p, l); } self.check(p, l, "dealloc"); self.later(p, l.size()); }
    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if !self.on() { return self.inner.realloc(p, l, n); }
        self.check(p, l, "realloc");
        // it always moves: whoever keeps the old place is caught
        let q = self.make(Layout::from_size_align_unchecked(n, l.align()), false);
        if !q.is_null() { std::ptr::copy_nonoverlapping(p, q, n.min(l.size())); self.later(p, l.size()); }
        q
    }
}

#[cfg(test)]
#[global_allocator]
static TESTS: Strict<std::alloc::System> = Strict { inner: std::alloc::System, sys: Sys { on: || true, end: |s| { use std::io::Write; let _ = std::io::stderr().write_all(s.as_bytes()); std::process::abort() } } };
