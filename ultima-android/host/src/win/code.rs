//! Memory for translated code on Windows (jit in the core), and what faults have to do with it.
//! It needs nothing but the system, so that the example of the core can use this file, too.
use tinydroid_core::a64::{jit, trap};
use tinydroid_core::gl::jit::{provide as shaders, ROOM};
#[link(name = "kernel32")]
extern "system" {
    fn CreateFileMappingW(f: isize, a: usize, p: u32, hi: u32, lo: u32, name: usize) -> isize;
    fn MapViewOfFileEx(h: isize, a: u32, hi: u32, lo: u32, n: usize, at: usize) -> usize;
    fn UnmapViewOfFile(a: usize) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn VirtualAlloc(a: usize, n: usize, t: u32, p: u32) -> usize;
    fn VirtualFree(a: usize, n: usize, t: u32) -> i32;
    fn VirtualUnlock(a: usize, n: usize) -> i32;
    fn AddVectoredExceptionHandler(f: u32, h: unsafe extern "system" fn(*mut [usize; 2]) -> i32) -> usize;
}
static mut RW: usize = 0;
/// Where translated code runs: made from native code and from Java
static mut RUNS: [(usize, usize); 2] = [(0, 0); 2];
#[allow(dead_code)]
pub fn inside(ip: usize) -> bool { unsafe { *std::ptr::addr_of!(RUNS) }.iter().any(|(a, n)| ip.wrapping_sub(*a) < *n) }
/// Pages [a, a + n) are not written any more for now; with `all` nobody needs their contents.
fn drop_(a: usize, n: usize, all: bool) {
    let (a, e) = (a & !4095, (a + n + 4095) & !4095);
    if e == a { return; }
    // a page that is not locked cannot be unlocked, but the attempt takes it out of the working set
    unsafe { if all { VirtualAlloc(RW + a, e - a, 0x8_0000, 4); } VirtualUnlock(RW + a, e - a); }
}
/// Reserve address space for `len` bytes of code, near `near` if there is room, and some more for shaders. Says why if the system
/// does not want that.
pub fn provide(len: usize, less: bool, near: usize) -> Result<(), &'static str> {
    unsafe {
        let all = len + ROOM;
        // may be executed, read and written; pages come when they are touched
        let h = CreateFileMappingW(-1, 0, 0x40, 0, all as u32, 0);
        if h == 0 { return Err("no memory for code"); }
        let rw = MapViewOfFileEx(h, 2, 0, 0, all, 0);
        // constants are shorter if the code is not far from the libraries of the app
        let mut rx = 0;
        for k in 1..64 { if near < (k + 1) << 24 { break; } rx = MapViewOfFileEx(h, 0x24, 0, 0, all, (near - (k << 24)) & !0xffff); if rx != 0 { break; } }
        if rx == 0 { rx = MapViewOfFileEx(h, 0x24, 0, 0, all, 0); }
        CloseHandle(h);
        if rw == 0 || rx == 0 { if rw != 0 { UnmapViewOfFile(rw); } return Err("the system does not allow translated code"); }
        RW = rw;
        RUNS[0] = (rx, all);
        jit::provide(jit::Space { rw, rx, len, drop: drop_, traps: true }, less);
        shaders(rw + len, rx + len, ROOM);
    }
    Ok(())
}
/// Bytes of translated code: they are in pages that the system calls shared, but they are ours alone
#[allow(dead_code)]
pub fn held() -> usize { jit::held() + tinydroid_core::dj::held() }
/// Exceptions that native code of an app can cause: memory that is not there, and what the processor says about numbers
pub fn ours(code: u32) -> bool { matches!(code, 0xc000_0005 | 0xc000_0006 | 0xc000_008d..=0xc000_0093 | 0xc000_02b4 | 0xc000_02b5) }
/// A fault that is nobody's. True if execution goes on where somebody waits for it. `ctx` is a CONTEXT.
pub unsafe fn resume(ctx: usize, a: usize) -> bool {
    let g = (ctx + 0x78) as *mut u64;
    let ip = (ctx + 0xf8) as *mut u64;
    let fl = (ctx + 0x44) as *mut u32;
    let mut r = trap::Regs { gp: std::array::from_fn(|k| *g.add(k)), ip: *ip, flags: *fl as u64, xmm: (ctx + 0x1a0) as *const [u64; 2] };
    if !trap::fault(&mut r, a as u64) { return false; }
    for (k, v) in r.gp.iter().enumerate() { *g.add(k) = *v; }
    *ip = r.ip;
    *fl = r.flags as u32;
    true
}
/// The frame of `tinydroid_guard` (trap.rs in the core) is asked what to do about a fault in a library that did not help itself. 0: go on where the registers say now,
/// 1: ask the next one
#[no_mangle]
unsafe extern "system" fn tinydroid_fell(r: *const u32, _frame: usize, ctx: usize, _d: usize) -> i32 {
    // with an access that failed comes its address; 0x66: somebody is on his way out already
    let a = if *r == 0xc000_0005 { *((r as usize + 40) as *const usize) } else { 0 };
    if *r.add(1) & 0x66 != 0 || !ours(*r) || !resume(ctx, a) { return 1; }
    0
}
/// Take the faults of a program that has no handler of its own: tests and measuring
#[allow(dead_code)]
pub fn catch() {
    unsafe extern "system" fn fault(p: *mut [usize; 2]) -> i32 {
        let (r, c) = ((*p)[0], (*p)[1]);
        std::arch::asm!("ldmxcsr [{}]", in(reg) &0x1f80u32, options(nostack, readonly));
        let code = *(r as *const u32);
        // with an access that failed comes its address
        if ours(code) && resume(c, if code == 0xc000_0005 { *((r + 40) as *const usize) } else { 0 }) { -1 } else { 0 }
    }
    unsafe { AddVectoredExceptionHandler(1, fault); }
}

// ---- the same for code made from Java (dj in the core), in a place of its own ----
static mut DRW: usize = 0;
#[allow(dead_code)]
fn ddrop(a: usize, n: usize, all: bool) {
    let (a, e) = (a & !4095, (a + n + 4095) & !4095);
    if e == a { return; }
    unsafe { if all { VirtualAlloc(DRW + a, e - a, 0x8_0000, 4); } VirtualUnlock(DRW + a, e - a); }
}
/// Address space behind the code that can run, which files get (`shelf`): nobody else may take it meanwhile
static mut ROOM_: (usize, usize) = (0, 0);
#[allow(dead_code)]
pub fn java(len: usize, more: usize) -> Result<tinydroid_core::dj::Space, &'static str> {
    unsafe {
        let h = CreateFileMappingW(-1, 0, 0x40, 0, len as u32, 0);
        if h == 0 { return Err("no memory for code"); }
        let rw = MapViewOfFileEx(h, 2, 0, 0, len, 0);
        // where is room for all of it in one piece? Without that there are no files
        let (mut rx, mut far) = (0, 0);
        let a = VirtualAlloc(0, len + more, 0x2000, 1);
        if a != 0 { VirtualFree(a, 0, 0x8000); rx = MapViewOfFileEx(h, 0x24, 0, 0, len, a); }
        if rx != 0 && VirtualAlloc(rx + len, more, 0x2000, 1) == rx + len { far = more; ROOM_ = (rx + len, more); }
        if rx == 0 { rx = MapViewOfFileEx(h, 0x24, 0, 0, len, 0); }
        CloseHandle(h);
        if rw == 0 || rx == 0 { if rw != 0 { UnmapViewOfFile(rw); } return Err("the system does not allow translated code"); }
        DRW = rw;
        RUNS[1] = (rx, len + far);
        Ok(tinydroid_core::dj::Space { rw, rx, len, more: far, drop: ddrop })
    }
}
/// A file with code comes to this address, where there is `room`: how long it is. If it does not work the app starts as it did without one.
#[allow(dead_code)]
pub fn shelf(p: &str, at: usize, room: usize) -> Option<usize> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    unsafe {
        // read and execute; others may read, rename and remove it
        let f = std::fs::OpenOptions::new().access_mode(0xa000_0000).share_mode(7).open(p).ok()?;
        let n = f.metadata().ok()?.len() as usize;
        let (from, len) = ROOM_;
        if n == 0 || n > room || at < from || at + n > from + len || at & 0xffff != 0 { return None; }
        let h = CreateFileMappingW(f.as_raw_handle() as isize, 0, 0x20, 0, 0, 0);
        if h == 0 { return None; }
        // what was kept free from here on is given back for a moment, and what is behind the file kept again
        VirtualFree(from, 0, 0x8000);
        let end = (at + n + 0xffff) & !0xffff;
        let v = MapViewOfFileEx(h, 0x24, 0, 0, n, at);
        CloseHandle(h);
        let next = if v == at { end } else { at };
        ROOM_ = if next < from + len && VirtualAlloc(next, from + len - next, 0x2000, 1) == next { (next, from + len - next) } else { (0, 0) };
        if v != at { if v != 0 { UnmapViewOfFile(v); } return None; }
        Some(n)
    }
}
/// Its pages need not be in memory. (What is not locked cannot be unlocked, but the attempt takes it out of the working set.)
#[allow(dead_code)]
pub fn rest(at: usize, n: usize) { unsafe { VirtualUnlock(at, n); } }
#[allow(dead_code)]
pub fn unshelf(at: usize, _n: usize) { unsafe { UnmapViewOfFile(at); } }
