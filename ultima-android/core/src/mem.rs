//! Files bigger than the memory they may use.
//!
//! On a real machine a mapped file costs only the pages that are touched, and
//! the processor finds out which. A web page has no page faults, so there the
//! readers say what they are about to look at. `need` fills in 4 KiB pieces
//! of a lazily mapped file; everywhere else it compiles to nothing.
//!
//! With the `lazy` feature on a normal machine unread pieces are protected
//! instead, which turns a forgotten `need` into a crash with a backtrace.

pub const CHUNK: usize = 12;

/// A block that is smaller than what the allocator takes care of itself (host/src/big.rs), but too big to wait for somebody who goes through the heap: a photo
/// in a list. The host says how its pages are given back.
pub fn leave(v: Vec<u8>) {
    let f = SPARE.load(std::sync::atomic::Ordering::Relaxed);
    if f != 0 && (64 << 10..1 << 20).contains(&v.capacity()) { unsafe { std::mem::transmute::<usize, fn(usize, usize)>(f)(v.as_ptr() as usize, v.capacity()); } }
}
static SPARE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// `f(from, bytes)`: nobody looks at what is in there any more, and then it goes back to the allocator.
pub fn spare_by(f: fn(usize, usize)) { SPARE.store(f as usize, std::sync::atomic::Ordering::Relaxed); }

#[cfg(not(any(feature = "lazy", target_arch = "wasm32")))]
#[inline(always)]
pub fn need(_p: *const u8, _n: usize) {}

/// All of a slice.
#[inline(always)]
pub fn all(d: &[u8]) { need(d.as_ptr(), d.len()) }
#[inline(always)]
pub fn at(d: &[u8], o: usize, n: usize) { need(d.as_ptr().wrapping_add(o), n) }

#[cfg(any(feature = "lazy", target_arch = "wasm32"))]
pub use on::*;
#[cfg(any(feature = "lazy", target_arch = "wasm32"))]
mod on {
    use super::CHUNK;
    /// Where the bytes come from: (source, offset, destination, length).
    pub type Fill = fn(u32, u64, *mut u8, usize);
    pub struct Region { pub base: usize, pub len: usize, have: Vec<u32>, src: u32, fill: Fill, pub filled: usize }
    static mut R: Vec<Region> = Vec::new();
    #[cfg(target_arch = "wasm32")]
    static mut PAGE: [u8; 65536] = [0; 65536];
    /// Announce a region. It must start on a 64 KiB boundary and own whole pages.
    pub fn add(base: usize, len: usize, src: u32, fill: Fill) {
        #[allow(static_mut_refs)]
        unsafe {
            let n = (len + (1 << CHUNK) - 1) >> CHUNK;
            let r = Region { base, len, have: vec![0; n / 32 + 1], src, fill, filled: 0 };
            R.push(r);
            #[cfg(target_arch = "wasm32")]
            { let k = R.len().min(255) as u8; for p in base >> 16..(base + len + 65535) >> 16 { PAGE[p] = k; } }
        }
    }
    #[inline(always)]
    pub fn need(p: *const u8, n: usize) {
        #[cfg(target_arch = "wasm32")]
        unsafe { if PAGE[p as usize >> 16] == 0 { return; } }
        slow(p as usize, n)
    }
    #[inline(never)]
    fn slow(p: usize, n: usize) {
        #[allow(static_mut_refs)]
        unsafe {
            #[cfg(target_arch = "wasm32")]
            let r = { let k = PAGE[p >> 16] as usize; if k < 255 { &mut R[k - 1] } else { match R.iter_mut().find(|r| p >= r.base && p < r.base + r.len) { Some(r) => r, None => return } } };
            #[cfg(not(target_arch = "wasm32"))]
            let r = match R.iter_mut().find(|r| p >= r.base && p < r.base + r.len) { Some(r) => r, None => return };
            let a = (p - r.base) >> CHUNK;
            let b = ((p + n.max(1) - 1).min(r.base + r.len - 1) - r.base) >> CHUNK;
            for c in a..=b {
                if r.have[c >> 5] >> (c & 31) & 1 != 0 { continue; }
                r.have[c >> 5] |= 1 << (c & 31);
                let o = c << CHUNK;
                let k = (r.len - o).min(1 << CHUNK);
                r.filled += k;
                (r.fill)(r.src, o as u64, (r.base + o) as *mut u8, k);
            }
        }
    }
    /// Every region as (address, bytes mapped, bytes present).
    pub fn list() -> Vec<(usize, usize, usize)> { #[allow(static_mut_refs)] unsafe { R.iter().map(|r| (r.base, r.len, r.filled)).collect() } }
    /// (bytes mapped, bytes present)
    pub fn usage() -> (usize, usize) { #[allow(static_mut_refs)] unsafe { R.iter().fold((0, 0), |a, r| (a.0 + r.len, a.1 + r.filled)) } }
}
