//! Big blocks of the program's heap: photos, what their decoders need in between, files that were read. The allocators keep the pages of what is
//! given back until somebody goes through all of the heap, and while a list full of photos moves there is no time for that: a hundred megabytes
//! that nobody needs. So big blocks give their pages back themselves, and get new ones when they are handed out (cold.rs does it).
use std::alloc::{GlobalAlloc, Layout};
/// Smaller ones come and go for every picture of the screen, and new pages cost more than the memory is worth.
pub const BIG: usize = 1 << 20;
/// From here on it is worth looking whether somebody has locked the pages of a block.
const SOME: usize = 64 << 10;
pub struct Big<A: GlobalAlloc>(pub A);
unsafe impl<A: GlobalAlloc> GlobalAlloc for Big<A> {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { let p = self.0.alloc(l); if l.size() >= SOME && !p.is_null() { return self.made(p, l, false); } p }
    #[inline]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 { if l.size() < BIG { return self.0.alloc_zeroed(l); } let p = self.0.alloc(l); if p.is_null() { p } else { self.made(p, l, true) } }
    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { if l.size() >= BIG { crate::cold::spare(p as usize, l.size()); } self.0.dealloc(p, l) }
    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { if n.max(l.size()) < BIG { return self.0.realloc(p, l, n); } self.other(p, l, n) }
}
impl<A: GlobalAlloc> Big<A> {
    #[cold]
    #[inline(never)]
    unsafe fn made(&self, p: *mut u8, l: Layout, zero: bool) -> *mut u8 { if crate::cold::fresh(p as usize, l.size(), zero) { return p; } self.0.dealloc(p, l); std::ptr::null_mut() }
    /// Another size for a big block
    #[cold]
    #[inline(never)]
    unsafe fn other(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if n <= l.size() { crate::cold::spare(p as usize + n, l.size() - n); return self.0.realloc(p, l, n); }
        let q = self.alloc(Layout::from_size_align_unchecked(n, l.align()));
        if !q.is_null() { std::ptr::copy_nonoverlapping(p, q, l.size()); self.dealloc(p, l); }
        q
    }
}
