//! The program's heap on Windows: one stretch of address space, so that cold.rs can pack what
//! nobody uses. (The heap of the system is shared with its own libraries, which must not meet
//! locked pages.) Doug Lea's allocator does the bookkeeping.
use super::api::*;
use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::*;
/// Only address space: pages come when they are needed. (Photos that the collector has not found yet are in here, too.)
pub const SPACE: usize = 4 << 30;
static LO: AtomicUsize = AtomicUsize::new(0);
static END: AtomicUsize = AtomicUsize::new(0);
struct Core;
unsafe impl dlmalloc::Allocator for Core {
    fn alloc(&self, n: usize) -> (*mut u8, usize, u32) {
        unsafe {
            if LO.load(Ordering::Relaxed) == 0 { let p = VirtualAlloc(0, SPACE, 0x2000, 1); if p == 0 { return (std::ptr::null_mut(), 0, 0); } LO.store(p, Ordering::Relaxed); END.store(p, Ordering::Relaxed); }
            let p = END.load(Ordering::Relaxed);
            if p + n > LO.load(Ordering::Relaxed) + SPACE || VirtualAlloc(p, n, 0x1000, 4) == 0 { return (std::ptr::null_mut(), 0, 0); }
            END.store(p + n, Ordering::Relaxed);
            (p as *mut u8, n, 0)
        }
    }
    fn remap(&self, _: *mut u8, _: usize, _: usize, _: bool) -> *mut u8 { std::ptr::null_mut() }
    fn free_part(&self, _: *mut u8, _: usize, _: usize) -> bool { false }
    fn free(&self, _: *mut u8, _: usize) -> bool { false }
    fn can_release_part(&self, _: u32) -> bool { false }
    fn allocates_zeros(&self) -> bool { true }
    fn page_size(&self) -> usize { 4096 }
}
pub struct Heap;
static mut D: dlmalloc::Dlmalloc<Core> = dlmalloc::Dlmalloc::new_with_allocator(Core);
/// Which thread is at work in there; 0: none
static BUSY: AtomicU32 = AtomicU32::new(0);
struct Turn;
impl Turn {
    fn new() -> Turn {
        let me = unsafe { GetCurrentThreadId() };
        // something in there has stopped in the middle, and its last words ask for memory: that would be a wait without an end
        if BUSY.load(Ordering::Relaxed) == me { super::last_line(format_args!("heap: used from inside itself, at {}\n", super::here())); super::finish(134); }
        let mut n = 0u32;
        while BUSY.compare_exchange_weak(0, me, Ordering::Acquire, Ordering::Relaxed).is_err() { n += 1; if n % 256 == 0 { unsafe { SwitchToThread(); } } else { std::hint::spin_loop(); } }
        Turn
    }
}
impl Drop for Turn { fn drop(&mut self) { BUSY.store(0, Ordering::Release); } }
/// Is this thread in the middle of it?
pub fn mine() -> bool { BUSY.load(Ordering::Relaxed) == unsafe { GetCurrentThreadId() } }
/// Nobody in this program goes on without a small block. `std` would end it without a word, and so nobody would come after it.
#[cold]
fn none(l: Layout) { if l.size() < 1 << 20 { super::last_line(format_args!("heap: the system has no memory for {} bytes, at {}\n", l.size(), super::here())); super::finish(134); } }
/// What a block says about itself: how much fits into it, and whether somebody has it. dlmalloc compares the former with what it is told, and
/// ends the program in the middle of its work if they are too far apart; so it is always told what the block says, and we compare.
unsafe fn block(p: *mut u8) -> (usize, bool) { let h = *((p as usize - 8) as *const usize); ((h & !7).wrapping_sub(8), h & 2 != 0) }
/// The most that a block can have on top of what was asked for
const OVER: usize = 71;
/// How many blocks somebody has in each page, so that `trim` finds the pages without any and need not go from block to block through all of the heap: most of
/// it is locked or packed, and to look at a page like that brings it back. A block counts as 64 bytes longer than it is: in there a free one behind it, and there
/// is never more than one between two that are used, keeps what it says about itself. (A page has room for 128 blocks at most.)
static mut USED: [u8; SPACE / 4096] = [0; SPACE / 4096];
/// Nobody has a block in there, and the page was given back.
const GONE: u8 = 255;
/// Up to here the heap has been used so far.
static HIGH: AtomicUsize = AtomicUsize::new(0);
/// Somebody gets this block of n bytes, or gives it back.
#[inline]
unsafe fn count(p: *mut u8, n: usize, more: bool) {
    let u = &raw mut USED as *mut u8;
    let lo = LO.load(Ordering::Relaxed);
    let e = p as usize + n + 64;
    if more && e > HIGH.load(Ordering::Relaxed) { HIGH.store(e, Ordering::Relaxed); }
    for i in (p as usize - 16 - lo) / 4096..=((e - 1 - lo) / 4096).min(SPACE / 4096 - 1) { let v = u.add(i); *v = if !more { *v - 1 } else if *v == GONE { 1 } else { *v + 1 }; }
}
/// A block that is given back cannot be what it is said to be. That is a mistake of ours, but not a reason to end:
/// one that nobody has, or that is smaller than it should be, is left alone; one that is only bigger goes back as what it is.
#[cold]
fn wrong(p: *mut u8, l: Layout, n: usize, used: bool) {
    static TOLD: AtomicU32 = AtomicU32::new(0);
    if TOLD.fetch_add(1, Ordering::Relaxed) >= 20 { return; }
    super::last_line(format_args!("heap: block {p:p} of {} bytes, aligned to {}, was given back; it {}, at {}\n", l.size(), l.align(), if !used { "is free already" } else if n < l.size() { "is smaller" } else { "is bigger" }, super::here()));
}
#[allow(static_mut_refs)]
unsafe impl GlobalAlloc for Heap {
    #[inline(never)]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { let p = { let _t = Turn::new(); let p = D.malloc(l.size(), l.align()); if !p.is_null() { count(p, block(p).0, true); } p }; if p.is_null() { none(l); } p }
    #[inline(never)]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 { let p = { let _t = Turn::new(); let p = D.calloc(l.size(), l.align()); if !p.is_null() { count(p, block(p).0, true); } p }; if p.is_null() { none(l); } p }
    #[inline(never)]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let (n, used) = {
            let _t = Turn::new();
            let (n, used) = block(p);
            if used && n >= l.size() { count(p, n, false); D.free(p, n, l.align()); if n <= l.size() + OVER { return; } }
            (n, used)
        };
        wrong(p, l, n, used);
    }
    #[inline(never)]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, to: usize) -> *mut u8 {
        let (n, used, fits, q) = {
            let _t = Turn::new();
            let (n, used) = block(p);
            let fits = used && n >= l.size() && n <= l.size() + OVER;
            let q = if fits { D.realloc(p, n, l.align(), to) } else { D.malloc(to, l.align()) };
            if !q.is_null() { if fits { count(p, n, false); } count(q, block(q).0, true); }
            if !fits && !q.is_null() { std::ptr::copy_nonoverlapping(p, q, l.size().min(to)); if used && n >= l.size() { count(p, n, false); D.free(p, n, l.align()); } }
            (n, used, fits, q)
        };
        if q.is_null() { none(Layout::from_size_align_unchecked(to, l.align())); }
        if !fits { wrong(p, l, n, used); }
        q
    }
}
#[cfg(not(feature = "trace"))]
#[global_allocator]
static A: crate::big::Big<Heap> = crate::big::Big(Heap);
/// In tests every block is looked at if somebody wants that.
#[cfg(feature = "trace")]
#[global_allocator]
static A: crate::big::Big<tinydroid_core::strict::Strict<Heap>> = crate::big::Big(tinydroid_core::strict::Strict { inner: Heap, sys: tinydroid_core::strict::Sys { on: || unsafe { GetEnvironmentVariableW(wide_static(), std::ptr::null_mut(), 0) != 0 }, end: |s| { super::last_line(format_args!("{s}at {}\n", super::here())); super::finish(134) } } });
/// TINYDROID_STRICT_HEAP, written down where no memory is needed for it
#[cfg(feature = "trace")]
fn wide_static() -> *const u16 { const S: &[u8] = b"TINYDROID_STRICT_HEAP\0"; static N: [u16; S.len()] = { let (mut o, mut i) = ([0u16; S.len()], 0); while i < S.len() { o[i] = S[i] as u16; i += 1; } o }; N.as_ptr() }
pub fn lo() -> usize { LO.load(Ordering::Relaxed) }
pub fn end() -> usize { END.load(Ordering::Relaxed) }
/// A page in here that was given back is used again.
pub fn fault(a: usize) -> bool { a >= lo() && a < end() && unsafe { VirtualAlloc(a & !4095, 4096, 0x1000, 4) != 0 } }
/// Give the pages inside of free blocks back. A block starts with its size at +8: bit 0 says that
/// the one before is in use, bit 1 that this one is. What a free block keeps for itself is in its
/// first 64 bytes; its size is repeated behind its end. (dlmalloc 0.2.13; the version is pinned.)
pub fn trim() -> usize {
    let _t = Turn::new();
    let (l, u) = (lo(), &raw mut USED as *mut u8);
    // the first page has no block before it, and at the end of the last one the allocator has something of its own
    let e = (HIGH.load(Ordering::Relaxed).min(end().saturating_sub(4096)).saturating_sub(l)) / 4096;
    let (mut i, mut n) = (1, 0);
    while i < e {
        let mut k = 0;
        unsafe { while i + k < e && *u.add(i + k) == 0 { *u.add(i + k) = GONE; k += 1; } }
        if k > 0 { n += k * 4096; super::page::drop_open(l + i * 4096, k * 4096); }
        i += k + 1;
    }
    n
}
/// For the self check: from block to block through all of the heap. How many pages it has, how many of them were given back, and for how many `USED` is wrong
pub fn proof() -> (usize, usize, usize) {
    let t = super::page::reserve(SPACE / 4096) as *mut u8;
    if t.is_null() || !super::page::commit(t as usize, SPACE / 4096) { return (0, 0, 1); }
    let r = {
        let _t = Turn::new();
        let (l, e) = (lo(), end());
        let mut p = l;
        while p + 64 < e {
            let head = unsafe { *((p + 8) as *const usize) };
            let size = head & !7;
            if size < 32 || p + size > e { break; }
            if head & 2 != 0 { for i in (p - l) / 4096..=((p + size + 71 - l) / 4096).min(SPACE / 4096 - 1) { unsafe { *t.add(i) += 1; } } }
            p += size;
        }
        let (n, u) = ((e - l) / 4096, &raw const USED as *const u8);
        let of = |i: usize| unsafe { (*u.add(i), *t.add(i)) };
        (n, (0..n).filter(|i| of(*i).0 == GONE).count(), (0..n).filter(|i| { let (is, want) = of(*i); is != want && !(is == GONE && want == 0) }).count())
    };
    unsafe { VirtualFree(t as usize, 0, 0x8000); }
    r
}
