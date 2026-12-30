//! Pages of memory on Windows, for cold.rs. A page that is not needed is given back completely
//! ("decommitted"), so what the system counts as ours is what we really use.
use super::api::*;
use tinydroid_core::pack::PAGE;
use std::sync::atomic::*;
const NOACCESS: u32 = 1;
const READONLY: u32 = 2;
const READWRITE: u32 = 4;
const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const DECOMMIT: u32 = 0x4000;
/// A page has to be asked for before it can be used: `fault` in mem.rs does that for what is mapped.
pub const LAZY: bool = true;
pub fn me() -> i32 { unsafe { GetCurrentThreadId() as i32 } }
/// The end, and where that was: somebody has to find it in the log.
pub fn die(s: &str) -> ! { super::last_line(format_args!("{}, at {}\n", s.trim_end(), super::here())); super::finish(134) }
pub fn grab(n: usize) -> usize { unsafe { VirtualAlloc(0, n, RESERVE | COMMIT, READWRITE) } }
pub fn reserve(n: usize) -> usize { unsafe { VirtualAlloc(0, n, RESERVE, NOACCESS) } }
pub fn commit(a: usize, n: usize) -> bool { unsafe { VirtualAlloc(a, n, COMMIT, READWRITE) != 0 } }
/// 0 nobody may use it, 1 read, 3 read and write
pub fn protect(a: usize, n: usize, p: i32) -> bool { let mut o = 0; unsafe { VirtualProtect(a, n, if p == 3 { READWRITE } else if p == 1 { READONLY } else { NOACCESS }, &mut o) != 0 } }
/// Which of n pages take memory? Bit 0 of a byte for each.
pub fn there(a: usize, n: usize, out: *mut u8) -> bool {
    let mut v = [[0usize; 2]; 128];
    let mut i = 0;
    while i < n {
        let k = (n - i).min(128);
        for j in 0..k { v[j] = [a + (i + j) * PAGE, 0]; }
        if unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), v.as_mut_ptr(), (k * 16) as u32) } == 0 { return false; }
        for j in 0..k { unsafe { *out.add(i + j) = v[j][1] as u8 & 1; } }
        i += k;
    }
    true
}
pub fn drop(a: usize, n: usize) { unsafe { VirtualFree(a, n, DECOMMIT); } }
/// The contents of open pages are not needed any more, but the pages stay ours: whoever uses them next gets others from the kernel, without a fault that
/// comes to us. (DiscardVirtualMemory does the same and takes 0.42 ms for a megabyte, this 0.12.)
pub fn blank(a: usize, n: usize) { zero(a, n); }
/// Open pages become zeros.
pub fn zero(a: usize, n: usize) -> bool { drop(a, n); commit(a, n) }
/// Open pages are going to be written to, all of them.
pub fn ask(a: usize, n: usize) -> bool { commit(a, n) }
/// Pages that were locked and dropped may be used again: zeros.
pub fn renew_all(a: usize, n: usize) -> bool { commit(a, n) }
pub fn peek(a: usize, b: *mut u8) -> bool { let mut o = 0; unsafe { if VirtualProtect(a, PAGE, READONLY, &mut o) == 0 { return false; } std::ptr::copy_nonoverlapping(a as *const u8, b, PAGE); } true }
/// The same for a thread that may do so while others work: `show`, with the lock of cold.rs, lets everybody read the page, which does not change it;
/// `copy` may find that it is not there any more; `hide`: it did not come to anything
pub fn show(a: usize) { protect(a, PAGE, 1); }
pub fn hide(a: usize) { protect(a, PAGE, 0); }
pub fn copy(a: usize, b: *mut u8) -> bool { let mut n = 0; unsafe { ReadProcessMemory(GetCurrentProcess(), a, b, PAGE, &mut n) != 0 && n == PAGE } }
/// `f(x)` on a thread of its own that is not known to anybody else. So it may not look into the program's heap (heap.rs), and nothing of `x` lies in there;
/// a thread of the standard library begins and ends with a look into it.
pub fn lone<T: Send + 'static>(f: fn(T), x: T) -> bool {
    unsafe extern "system" fn go<T>(p: *mut std::ffi::c_void) -> u32 { let (f, x) = (p as *mut (fn(T), T)).read(); HeapFree(GetProcessHeap(), 0, p as *mut u8); f(x); 0 }
    unsafe {
        let p = HeapAlloc(GetProcessHeap(), 0, std::mem::size_of::<(fn(T), T)>()) as *mut (fn(T), T);
        if p.is_null() { return false; }
        p.write((f, x));
        let t = CreateThread(0, 128 << 10, go::<T>, p as *mut _, 0x1_0000, std::ptr::null_mut());
        if t == 0 { std::mem::drop(p.read()); HeapFree(GetProcessHeap(), 0, p as *mut u8); return false; }
        CloseHandle(t);
        true
    }
}
/// This program ends when we do, whatever happens to us: the system gives our handles back then, and with the last one of this job it ends all that is in it.
pub fn ours(c: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" { fn CreateJobObjectW(sa: usize, n: usize) -> H; fn SetInformationJobObject(j: H, class: i32, d: *const u64, n: u32) -> i32; fn AssignProcessToJobObject(j: H, p: H) -> i32; }
    static JOB: std::sync::OnceLock<H> = std::sync::OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe { let j = CreateJobObjectW(0, 0); let mut k = [0u64; 18]; k[2] = 0x2000; SetInformationJobObject(j, 9, k.as_ptr(), 144); j });
    if job != 0 { unsafe { AssignProcessToJobObject(job, c.as_raw_handle() as H); } }
}
/// `n` bytes, zeros, that are not in the program's heap; null: there are none
pub fn own(n: usize) -> *mut u8 { unsafe { VirtualAlloc(0, n, COMMIT | RESERVE, READWRITE) as *mut u8 } }
pub fn give(p: *mut u8, _n: usize) { unsafe { VirtualFree(p as usize, 0, 0x8000); } }
/// Somebody who does `f` for ever, on a thread of his own that is not known to anybody else and takes hardly any memory
pub fn thread(f: fn()) -> bool {
    unsafe extern "system" fn go(f: *mut std::ffi::c_void) -> u32 { let f: fn() = std::mem::transmute(f); f(); 0 }
    unsafe { let t = CreateThread(0, 256 << 10, go, f as *mut _, 0x1_0000, std::ptr::null_mut()); if t != 0 { CloseHandle(t); } t != 0 }
}
/// Open a page that was given back, with these contents. No other thread of the app sees it before it is complete; `alone`: none of them would look.
pub fn bring(a: usize, b: *const u8, p: i32, alone: bool) -> bool { all(alone, || put(a, b, 1) && (p & 2 != 0 || protect(a, PAGE, p))) }
/// The same for n pages in a row, which may be written to afterwards. As in `bring`, only threads outside of the app could see them before they are complete.
pub fn fill(a: usize, b: *const u8, n: usize, alone: bool) -> bool { all(alone, || put(a, b, n)) }
fn all(alone: bool, f: impl FnOnce() -> bool) -> bool { if alone { f() } else { super::quiet(f) } }
fn put(a: usize, b: *const u8, n: usize) -> bool { unsafe { if VirtualAlloc(a, n * PAGE, COMMIT, READWRITE) == 0 { return false; } std::ptr::copy_nonoverlapping(b, a as *mut u8, n * PAGE); } true }
pub fn renew(a: usize, p: i32) -> bool { unsafe { VirtualAlloc(a, PAGE, COMMIT, if p & 2 != 0 { READWRITE } else { READONLY }) != 0 } }
/// n pages from here on are open for everybody: were they not there because nobody had asked for them?
pub fn missing(a: usize, n: usize) -> bool {
    let mut m = Mbi::default();
    unsafe { VirtualQuery(a, &mut m, std::mem::size_of::<Mbi>()) != 0 && m.state == RESERVE && VirtualAlloc(a, (n * PAGE).min(m.base + m.size - a), COMMIT, READWRITE) != 0 }
}
/// Where the guest's mappings are, and how many pages of that place are in use
pub fn guest() -> (usize, usize) { super::mem::arena() }
/// The same for the heap that the guest has reserved a place for itself
pub fn cage() -> (usize, usize) { super::mem::cage() }
pub fn written(a: usize, n: usize, out: *mut u8) -> bool { there(a, n, out) }
pub fn heap_end() -> usize { super::heap::end() }
pub fn prepare() -> Option<usize> { Some(super::heap::lo()) }
/// Address space for memory without contents (ghost.rs in the core)
pub fn space() {
    blocks();
    const LEN: usize = 1 << 30;
    let lo = reserve(LEN);
    if lo == 0 { return; }
    GHOST.store(lo, Ordering::Relaxed);
    tinydroid_core::ghost::provide(tinydroid_core::ghost::Space { lo, len: LEN, open: |a, n| { unsafe { VirtualAlloc(a, n, COMMIT, READWRITE); } }, close: |a, n| { crate::cold::gone(a, n); drop(a, n); }, own: |a, n| { TOP.fetch_max(a + n, Ordering::Relaxed); crate::cold::guest(a, n, 3, false, true); } });
}
static GHOST: AtomicUsize = AtomicUsize::new(0);
static TOP: AtomicUsize = AtomicUsize::new(0);
/// Where that is, and how many pages of it can be packed: big blocks of the app
pub fn ghosts() -> (usize, usize) { let l = GHOST.load(Ordering::Relaxed); (l, TOP.load(Ordering::Relaxed).saturating_sub(l) / PAGE) }
/// The same for its other blocks (a64/blok.rs in the core)
fn blocks() {
    const LEN: usize = 1 << 30;
    // on Windows it starts at 64 KiB anyway
    let lo = reserve(LEN);
    if lo == 0 { return; }
    BLOK.store(lo, Ordering::Relaxed);
    tinydroid_core::a64::blok::provide(tinydroid_core::a64::blok::Space { lo, len: LEN, open: |a, n| { if !commit(a, n) { return false; } BLOKS.fetch_max(a + n, Ordering::Relaxed); crate::cold::guest(a, n, 3, false, true); true }, empty: crate::cold::vacate, table: reserve, grow: commit });
}
static BLOK: AtomicUsize = AtomicUsize::new(0);
static BLOKS: AtomicUsize = AtomicUsize::new(0);
/// Where they are, and how many pages of that place are in use
pub fn bloks() -> (usize, usize) { let l = BLOK.load(Ordering::Relaxed); (l, BLOKS.load(Ordering::Relaxed).saturating_sub(l) / PAGE) }
pub fn catch() {}
/// Pages of the program's heap that hold nothing: gone until somebody writes to them.
/// The packer hears about it first: it may be opening a page for somebody at this moment, and that would not be there any more.
pub fn drop_open(a: usize, n: usize) { crate::cold::dropped(a, n); drop(a, n); }
