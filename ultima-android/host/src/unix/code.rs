//! Memory for translated code on Linux (jit in the core), and what faults have to do with it.
//! It needs nothing but the C library, so that tests and examples of the core can use this file, too.
use tinydroid_core::a64::{jit, trap};
use tinydroid_core::gl::jit::{provide as shaders, ROOM};
use std::ffi::{c_char, c_int, c_void};
extern "C" {
    fn mmap(a: *mut c_void, n: usize, p: c_int, f: c_int, fd: c_int, o: i64) -> *mut c_void;
    fn madvise(a: *mut c_void, n: usize, k: c_int) -> c_int;
    fn ftruncate(fd: c_int, n: i64) -> c_int;
    fn fallocate(fd: c_int, mode: c_int, o: i64, n: i64) -> c_int;
    fn memfd_create(name: *const c_char, flags: u32) -> c_int;
    fn sigaction(sig: c_int, new: *const Act, old: *mut Act) -> c_int;
    fn close(fd: c_int) -> c_int;
}
#[repr(C)]
struct Act { f: usize, mask: [u64; 16], flags: c_int, restorer: usize }
const NONE: Act = Act { f: 0, mask: [0; 16], flags: 0, restorer: 0 };

static mut FD: c_int = -1;
static mut RW: usize = 0;
/// Pages [a, a + n) are not written any more for now; with `all` nobody needs their contents.
fn drop_(a: usize, n: usize, all: bool) {
    let (a, e) = (a & !4095, (a + n + 4095) & !4095);
    if e == a { return; }
    // punch a hole, keep the size
    unsafe { if all { fallocate(FD, 3, a as i64, (e - a) as i64); } madvise((RW + a) as *mut c_void, e - a, 4); }
}
/// Reserve address space for `len` bytes of code, near `near` if there is room, and some more for shaders. Says why if the system
/// does not want that.
pub fn provide(len: usize, less: bool, near: usize) -> Result<(), &'static str> {
    unsafe {
        let all = len + ROOM;
        // executable on purpose: newer systems want to hear that
        let mut fd = memfd_create(c"code".as_ptr(), 0x11);
        if fd < 0 { fd = memfd_create(c"code".as_ptr(), 1); }
        if fd < 0 { return Err("no memory for code (memfd)"); }
        if ftruncate(fd, all as i64) != 0 { close(fd); return Err("no memory for code (size)"); }
        let bad = -1isize as *mut c_void;
        let rw = mmap(std::ptr::null_mut(), all, 3, 1, fd, 0);
        // constants are shorter if the code is not far from the libraries of the app
        let rx = mmap((near.max(len * 4) - len * 4) as *mut c_void, all, 5, 1, fd, 0);
        if rw == bad || rx == bad { close(fd); return Err("the system does not allow translated code"); }
        FD = fd;
        RW = rw as usize;
        catch(8);
        catch(7);
        jit::provide(jit::Space { rw: rw as usize, rx: rx as usize, len, drop: drop_, traps: true }, less);
        shaders(rw as usize + len, rx as usize + len, ROOM);
    }
    Ok(())
}
/// Hear about a signal: 7 for memory that a file does not have, 8 for arithmetic, 11 for tests
pub fn catch(sig: c_int) { unsafe { let a = Act { f: signal as *const () as usize, mask: [0; 16], flags: 4 | 0x4000_0000, restorer: 0 }; sigaction(sig, &a, std::ptr::null_mut()); } }
extern "C" fn signal(sig: c_int, info: *const u8, ctx: *mut c_void) {
    unsafe {
        let a = *(info.add(16) as *const usize);
        if resume(ctx, if sig == 8 { 0 } else { a }) { return; }
        // nobody waits for it: the usual end
        sigaction(sig, &NONE, std::ptr::null_mut());
    }
}
/// Where the registers are in a ucontext, in the order of their numbers
const GP: [usize; 16] = [13, 14, 12, 11, 15, 10, 9, 8, 0, 1, 2, 3, 4, 5, 6, 7];
/// A fault that is nobody's. True if execution goes on where somebody waits for it.
pub unsafe fn resume(ctx: *mut c_void, a: usize) -> bool {
    let g = (ctx as usize + 40) as *mut u64;
    let fp = *g.add(23) as *const u8;
    let mut r = trap::Regs { gp: GP.map(|k| *g.add(k)), ip: *g.add(16), flags: *g.add(17), xmm: fp.wrapping_add(160) as *const [u64; 2] };
    if !trap::fault(&mut r, a as u64) { return false; }
    for (k, v) in GP.iter().zip(r.gp) { *g.add(*k) = v; }
    *g.add(16) = r.ip;
    *g.add(17) = r.flags;
    true
}

// ---- the same for code made from Java (dj in the core), in a place of its own ----
static mut DFD: c_int = -1;
static mut DRW: usize = 0;
fn ddrop(a: usize, n: usize, all: bool) {
    let (a, e) = (a & !4095, (a + n + 4095) & !4095);
    if e == a { return; }
    unsafe { if all { fallocate(DFD, 3, a as i64, (e - a) as i64); } madvise((DRW + a) as *mut c_void, e - a, 4); }
}
/// `more`: so much address space stays free behind the code that can run, for files (`shelf`)
pub fn java(len: usize, more: usize) -> Result<tinydroid_core::dj::Space, &'static str> {
    unsafe {
        let mut fd = memfd_create(c"java".as_ptr(), 0x11);
        if fd < 0 { fd = memfd_create(c"java".as_ptr(), 1); }
        if fd < 0 { return Err("no memory for code (memfd)"); }
        if ftruncate(fd, len as i64) != 0 { close(fd); return Err("no memory for code (size)"); }
        let bad = -1isize as *mut c_void;
        let rw = mmap(std::ptr::null_mut(), len, 3, 1, fd, 0);
        // nothing is there, and nobody may touch it (private, anonymous, no memory set aside)
        let all = mmap(std::ptr::null_mut(), len + more, 0, 0x4022, -1, 0);
        let rx = if all == bad { bad } else { mmap(all, len, 5, 0x11, fd, 0) };
        if rw == bad || rx == bad { close(fd); return Err("the system does not allow translated code"); }
        DFD = fd;
        DRW = rw as usize;
        Ok(tinydroid_core::dj::Space { rw: rw as usize, rx: rx as usize, len, more, drop: ddrop })
    }
}
/// A file with code comes to this address, where there is `room`: how long it is. Its pages can be read and executed, and nobody writes them.
pub fn shelf(p: &str, at: usize, room: usize) -> Option<usize> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(p).ok()?;
    let n = f.metadata().ok()?.len() as usize;
    if n == 0 || n > room { return None; }
    if unsafe { mmap(at as *mut c_void, n, 5, 0x12, f.as_raw_fd(), 0) } == at as *mut c_void { return Some(n); }
    // (it may lie where nothing can be executed)
    unshelf(at, n);
    None
}
/// Its pages need not be in memory: whoever wants one gets it again.
pub fn rest(at: usize, n: usize) { unsafe { madvise(at as *mut c_void, n, 4); } }
pub fn unshelf(at: usize, n: usize) { unsafe { mmap(at as *mut c_void, n, 0, 0x4032, -1, 0); } }
