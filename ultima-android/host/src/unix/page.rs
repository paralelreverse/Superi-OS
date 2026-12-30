//! Pages of memory on Linux, for cold.rs.
use crate::cold::{dropped, fault, look, touch, PART};
use tinydroid_core::pack::PAGE;
use std::sync::atomic::*;

/// /proc/self/mem: the way to locked pages
static MEM: AtomicI32 = AtomicI32::new(-1);
static mut OLD: std::mem::MaybeUninit<libc::sigaction> = std::mem::MaybeUninit::uninit();
extern "C" { fn sbrk(n: isize) -> *mut u8; }

/// System calls without the C library, which would lead back to here, and with errno untouched.
unsafe fn raw(n: libc::c_long, a: usize, b: usize, c: usize, d: usize) -> isize {
    let r: isize;
    #[cfg(target_arch = "x86_64")]
    std::arch::asm!("syscall", inlateout("rax") n as isize => r, in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, out("rcx") _, out("r11") _);
    #[cfg(target_arch = "aarch64")]
    std::arch::asm!("svc 0", in("x8") n, inlateout("x0") a as isize => r, in("x1") b, in("x2") c, in("x3") d);
    r
}
/// This thread. The kernel is asked only once: the lock of cold.rs is taken for each page that somebody comes back for
pub fn me() -> i32 {
    std::thread_local! { static ME: std::cell::Cell<i32> = const { std::cell::Cell::new(0) }; }
    ME.with(|m| { if m.get() == 0 { m.set(unsafe { raw(libc::SYS_gettid, 0, 0, 0, 0) as i32 }); } m.get() })
}
pub fn die(s: &str) -> ! { unsafe { raw(libc::SYS_write, 2, s.as_ptr() as usize, s.len(), 0); libc::abort() } }
/// Address space that costs nothing until it is written.
pub fn grab(n: usize) -> usize { let p = unsafe { libc::mmap(std::ptr::null_mut(), n, 3, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0) }; if p == libc::MAP_FAILED { 0 } else { p as usize } }
/// The same, but `commit` is called before a part of it is used.
pub fn reserve(n: usize) -> usize { grab(n) }
#[inline(always)]
pub fn commit(_a: usize, _n: usize) -> bool { true }
/// 0 nobody may use it, 1 read, 3 read and write
pub fn protect(a: usize, n: usize, p: i32) -> bool { unsafe { raw(libc::SYS_mprotect, a, n, p as usize, 0) == 0 } }
/// Which of n pages take memory? Bit 0 of a byte for each.
pub fn there(a: usize, n: usize, out: *mut u8) -> bool { unsafe { raw(libc::SYS_mincore, a, n * PAGE, out as usize, 0) == 0 } }
/// Which of n pages have contents of their own, and not those of a file? At most 512 at a time.
pub fn written(a: usize, n: usize, out: *mut u8) -> bool { kinds(a, n, out, 1) }
/// Which of n pages in a private mapping still are those of the file, although they might have been written to?
pub fn whole(a: usize, n: usize, out: *mut u8) -> bool { kinds(a, n, out, 2) }
fn kinds(a: usize, n: usize, out: *mut u8, want: u8) -> bool {
    static MAP: AtomicI32 = AtomicI32::new(-1);
    unsafe {
        if MAP.load(Ordering::Relaxed) < 0 { MAP.store(raw(libc::SYS_openat, libc::AT_FDCWD as usize, c"/proc/self/pagemap".as_ptr() as usize, (libc::O_RDONLY | libc::O_CLOEXEC) as usize, 0) as i32, Ordering::Relaxed); }
        let mut v = [0u64; 512];
        if raw(libc::SYS_pread64, MAP.load(Ordering::Relaxed) as usize, v.as_mut_ptr() as usize, n * 8, a / PAGE * 8) != n as isize * 8 { return false; }
        // present, and neither of a file nor shared; or present, and just that
        for i in 0..n { *out.add(i) = if v[i] >> 63 == 0 { 0 } else { ((v[i] >> 61 & 1) as u8 + 1 == want) as u8 }; }
    }
    true
}
/// Where the guest's mappings are, and how many pages of that place are in use
pub fn guest() -> (usize, usize) { super::fs::arena() }
/// The same for the heap that the guest has reserved a place for itself
pub fn cage() -> (usize, usize) { super::fs::cage() }
/// The contents are not needed any more. Who may use the pages does not change.
pub fn drop(a: usize, n: usize) { unsafe { raw(libc::SYS_madvise, a, n, libc::MADV_DONTNEED as usize, 0); } }
/// The same for open pages that are going to be used again
pub fn blank(a: usize, n: usize) { drop(a, n); }
/// Open pages become zeros.
pub fn zero(a: usize, n: usize) -> bool { drop(a, n); true }
/// Open pages are going to be written to, all of them.
#[inline(always)]
pub fn ask(_a: usize, _n: usize) -> bool { true }
/// Pages that were locked and dropped may be used again: zeros.
pub fn renew_all(a: usize, n: usize) -> bool { protect(a, n, 3) }
/// Contents of a locked page
pub fn peek(a: usize, b: *mut u8) -> bool { unsafe { raw(libc::SYS_pread64, MEM.load(Ordering::Relaxed) as usize, b as usize, PAGE, a) == PAGE as isize } }
/// The same for a thread that may do so while others work, after `show` with the lock of cold.rs; `hide`: it did not come to anything
pub fn copy(a: usize, b: *mut u8) -> bool { peek(a, b) }
#[inline(always)]
pub fn show(_a: usize) {}
#[inline(always)]
pub fn hide(_a: usize) {}
/// This program ends when we do. (Here it finds out by itself)
pub fn ours(_: &std::process::Child) {}
/// `f(x)` on a thread of its own that is not known to anybody else
pub fn lone<T: Send + 'static>(f: fn(T), x: T) -> bool { std::thread::Builder::new().stack_size(128 << 10).spawn(move || f(x)).is_ok() }
/// `n` bytes, zeros, that are not in the program's heap; null: there are none
pub fn own(n: usize) -> *mut u8 { let p = unsafe { libc::mmap(std::ptr::null_mut(), n, 3, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) }; if p == libc::MAP_FAILED { std::ptr::null_mut() } else { p as *mut u8 } }
pub fn give(p: *mut u8, n: usize) { unsafe { libc::munmap(p as *mut _, n); } }
/// Somebody who does `f` for ever, on a thread of his own that is not known to anybody else and takes hardly any memory
pub fn thread(f: fn()) -> bool {
    extern "C" fn go(f: *mut c_void) -> *mut c_void { let f: fn() = unsafe { std::mem::transmute(f) }; f(); std::ptr::null_mut() }
    unsafe {
        let (mut a, mut t) = (std::mem::zeroed(), 0);
        libc::pthread_attr_init(&mut a);
        libc::pthread_attr_setstacksize(&mut a, 256 << 10);
        libc::pthread_attr_setdetachstate(&mut a, libc::PTHREAD_CREATE_DETACHED);
        let ok = libc::pthread_create(&mut t, &a, go, f as *mut c_void) == 0;
        libc::pthread_attr_destroy(&mut a);
        if ok { libc::pthread_setname_np(t, c"packer".as_ptr()); }
        ok
    }
}
/// Open a locked page with these contents. The kernel may write to a locked page: nobody sees it before it is complete.
pub fn bring(a: usize, b: *const u8, p: i32, _alone: bool) -> bool { unsafe { raw(libc::SYS_pwrite64, MEM.load(Ordering::Relaxed) as usize, b as usize, PAGE, a) == PAGE as isize && protect(a, PAGE, p) } }
/// The contents of n locked pages, which stay locked
pub fn fill(a: usize, b: *const u8, n: usize, _alone: bool) -> bool { unsafe { raw(libc::SYS_pwrite64, MEM.load(Ordering::Relaxed) as usize, b as usize, n * PAGE, a) == (n * PAGE) as isize } }
/// Open a locked page that was dropped: zeros.
pub fn renew(a: usize, p: i32) -> bool { protect(a, PAGE, p) }
/// Pages come by themselves when they are touched.
pub const LAZY: bool = false;
/// Are these open pages not there because they have to be asked for? Never on Linux.
#[inline(always)]
pub fn missing(_a: usize, _n: usize) -> bool { false }
pub fn heap_end() -> usize { unsafe { sbrk(0) as usize } }
/// Where the program's heap starts, if everything that cold.rs needs is there.
pub fn prepare() -> Option<usize> {
    unsafe {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let lo = maps.lines().find(|l| l.ends_with("[heap]")).and_then(|l| usize::from_str_radix(l.split('-').next()?, 16).ok())?;
        let mem = libc::open(c"/proc/self/mem".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if mem < 0 { return None; }
        // can the kernel reach a locked page for us? Some systems do not allow it
        let t = grab(PAGE);
        protect(t, PAGE, 0);
        let v = 0x5au8;
        let ok = raw(libc::SYS_pwrite64, mem as usize, &v as *const _ as usize, 1, t) == 1;
        libc::munmap(t as *mut _, PAGE);
        if !ok { libc::close(mem); return None; }
        MEM.store(mem, Ordering::Relaxed);
        // the end of the heap moves down only when `settle` hears about it, and big blocks stay in it
        libc::mallopt(-3, 32 << 20);
        libc::mallopt(-1, i32::MAX);
        // one heap for all threads: what they asked for elsewhere could not be packed
        libc::mallopt(-8, 1);
        Some(lo)
    }
}
/// Address space for memory without contents (ghost.rs in the core)
pub fn space() {
    blocks();
    const LEN: usize = 1 << 30;
    let p = unsafe { libc::mmap(std::ptr::null_mut(), LEN, 0, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0) };
    if p == libc::MAP_FAILED { return; }
    catch();
    GHOST.store(p as usize, Ordering::Relaxed);
    tinydroid_core::ghost::provide(tinydroid_core::ghost::Space { lo: p as usize, len: LEN, open: |a, n| { protect(a, n, 3); }, close: |a, n| { crate::cold::gone(a, n); drop(a, n); protect(a, n, 0); }, own: |a, n| { TOP.fetch_max(a + n, Ordering::Relaxed); crate::cold::guest(a, n, 3, false, true); } });
}
static GHOST: AtomicUsize = AtomicUsize::new(0);
static TOP: AtomicUsize = AtomicUsize::new(0);
/// Where that is, and how many pages of it can be packed: big blocks of the app
pub fn ghosts() -> (usize, usize) { let l = GHOST.load(Ordering::Relaxed); (l, TOP.load(Ordering::Relaxed).saturating_sub(l) / PAGE) }
/// The same for its other blocks (a64/blok.rs in the core)
fn blocks() {
    const LEN: usize = 1 << 30;
    const SPAN: usize = 64 << 10;
    let p = unsafe { libc::mmap(std::ptr::null_mut(), LEN + SPAN, 0, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0) };
    if p == libc::MAP_FAILED { return; }
    let lo = (p as usize).next_multiple_of(SPAN);
    BLOK.store(lo, Ordering::Relaxed);
    tinydroid_core::a64::blok::provide(tinydroid_core::a64::blok::Space { lo, len: LEN, open: |a, n| { if !protect(a, n, 3) { return false; } BLOKS.fetch_max(a + n, Ordering::Relaxed); crate::cold::guest(a, n, 3, false, true); true }, empty: crate::cold::vacate, table: reserve, grow: commit });
}
static BLOK: AtomicUsize = AtomicUsize::new(0);
static BLOKS: AtomicUsize = AtomicUsize::new(0);
/// Where they are, and how many pages of that place are in use
pub fn bloks() -> (usize, usize) { let l = BLOK.load(Ordering::Relaxed); (l, BLOKS.load(Ordering::Relaxed).saturating_sub(l) / PAGE) }
/// Hear about faults from now on.
pub fn catch() {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::Relaxed) { return; }
    unsafe {
        let mut s: libc::sigaction = std::mem::zeroed();
        s.sa_sigaction = segv as *const () as usize;
        // making the contents of a page can take the decoder of video, which needs a real stack and may meet a packed page itself
        s.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER;
        #[allow(static_mut_refs)]
        libc::sigaction(libc::SIGSEGV, &s, OLD.as_mut_ptr());
    }
}
/// The last words: the address nobody could help with, the place in the program, and who called whom. Without asking for memory.
#[cold]
unsafe fn fell(a: usize, ctx: *mut libc::c_void) {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::Relaxed) { return; }
    extern "C" { fn backtrace(b: *mut *mut c_void, n: c_int) -> c_int; fn backtrace_symbols_fd(b: *const *mut c_void, n: c_int, f: c_int); }
    #[cfg(target_arch = "x86_64")]
    let ip = (*(ctx as *const libc::ucontext_t)).uc_mcontext.gregs[libc::REG_RIP as usize] as usize;
    #[cfg(not(target_arch = "x86_64"))]
    let ip = { let _ = ctx; 0usize };
    let mut l = [0u8; 80];
    let mut n = 0;
    let mut hex = |s: &str, v: usize| { for c in s.bytes() { l[n] = c; n += 1; } for k in (0..12).rev() { l[n] = b"0123456789abcdef"[v >> (k * 4) & 15]; n += 1; } };
    hex("tinydroid: no memory at ", a);
    hex(", code at ", ip);
    hex(", thread ", me() as usize);
    l[n] = b'\n';
    raw(libc::SYS_write, 2, l.as_ptr() as usize, n + 1, 0);
    let mut b = [std::ptr::null_mut(); 40];
    let n = backtrace(b.as_mut_ptr(), 40);
    backtrace_symbols_fd(b.as_ptr(), n, 2);
}
extern "C" fn segv(_: i32, i: *mut libc::siginfo_t, _ctx: *mut libc::c_void) {
    unsafe {
        let a = (*i).si_addr() as usize;
        #[cfg(all(feature = "trace", target_arch = "x86_64"))]
        crate::prof::asked(a, _ctx);
        #[cfg(all(feature = "trace", target_arch = "x86_64"))]
        let _by = crate::prof::by(_ctx);
        // ghost.rs needs the lock of the device to find out, so it is asked last
        if fault(a) || tinydroid_core::ghost::fault(a) || tinydroid_core::ghost::there(a) { return; }
        // code of an app that touched what is not there
        #[cfg(target_arch = "x86_64")]
        if super::code::resume(_ctx, a) { return; }
        // not ours: whoever was asked before gets the next try. Whoever has to find out why wants to know where it was
        fell(a, _ctx);
        #[allow(static_mut_refs)]
        libc::sigaction(libc::SIGSEGV, OLD.as_ptr(), std::ptr::null_mut());
    }
}

// ---- C functions that hand memory to the kernel ----
use libc::{c_int, c_void, iovec, off_t, size_t, sockaddr, socklen_t, ssize_t};
fn ret(r: isize) -> isize { if r < 0 && r > -4096 { unsafe { *libc::__errno_location() = -r as i32; } -1 } else { r } }
unsafe fn raw6(n: libc::c_long, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> isize { libc::syscall(n, a, b, c, d, e, f) as isize }
#[no_mangle] unsafe extern "C" fn read(f: c_int, b: *mut c_void, n: size_t) -> ssize_t { touch(b as usize, n); ret(raw(libc::SYS_read, f as usize, b as usize, n, 0)) }
/// Something that the kernel reads. What is big goes in parts: not all of it has to be there at the same time.
unsafe fn parts(b: usize, n: usize, f: impl Fn(usize, usize) -> isize) -> ssize_t {
    let mut k = 0;
    loop {
        let m = (n - k).min(PART);
        look(b + k, m);
        let r = f(b + k, m);
        if r < 0 && k > 0 { return k as isize; }
        if r < 0 || r as usize != m || k + m == n { return ret(if r < 0 { r } else { (k + r as usize) as isize }); }
        k += m;
    }
}
#[no_mangle] unsafe extern "C" fn write(f: c_int, b: *const c_void, n: size_t) -> ssize_t { parts(b as usize, n, |b, n| raw(libc::SYS_write, f as usize, b, n, 0)) }
#[no_mangle] unsafe extern "C" fn pread(f: c_int, b: *mut c_void, n: size_t, o: off_t) -> ssize_t { touch(b as usize, n); ret(raw(libc::SYS_pread64, f as usize, b as usize, n, o as usize)) }
#[no_mangle] unsafe extern "C" fn pwrite(f: c_int, b: *const c_void, n: size_t, o: off_t) -> ssize_t { let a = b as usize; parts(a, n, |b, n| raw(libc::SYS_pwrite64, f as usize, b, n, o as usize + b - a)) }
#[no_mangle] unsafe extern "C" fn pread64(f: c_int, b: *mut c_void, n: size_t, o: off_t) -> ssize_t { pread(f, b, n, o) }
#[no_mangle] unsafe extern "C" fn pwrite64(f: c_int, b: *const c_void, n: size_t, o: off_t) -> ssize_t { pwrite(f, b, n, o) }
unsafe fn each(v: *const iovec, n: c_int) { touch(v as usize, n.max(0) as usize * std::mem::size_of::<iovec>()); for k in 0..n.max(0) as usize { let x = *v.add(k); touch(x.iov_base as usize, x.iov_len); } }
#[no_mangle] unsafe extern "C" fn readv(f: c_int, v: *const iovec, n: c_int) -> ssize_t { each(v, n); ret(raw(libc::SYS_readv, f as usize, v as usize, n as usize, 0)) }
#[no_mangle] unsafe extern "C" fn writev(f: c_int, v: *const iovec, n: c_int) -> ssize_t { each(v, n); ret(raw(libc::SYS_writev, f as usize, v as usize, n as usize, 0)) }
#[no_mangle] unsafe extern "C" fn recvfrom(f: c_int, b: *mut c_void, n: size_t, g: c_int, a: *mut sockaddr, l: *mut socklen_t) -> ssize_t { touch(b as usize, n); raw6(libc::SYS_recvfrom, f as usize, b as usize, n, g as usize, a as usize, l as usize) }
#[no_mangle] unsafe extern "C" fn recv(f: c_int, b: *mut c_void, n: size_t, g: c_int) -> ssize_t { recvfrom(f, b, n, g, std::ptr::null_mut(), std::ptr::null_mut()) }
#[no_mangle] unsafe extern "C" fn sendto(f: c_int, b: *const c_void, n: size_t, g: c_int, a: *const sockaddr, l: socklen_t) -> ssize_t { touch(b as usize, n); raw6(libc::SYS_sendto, f as usize, b as usize, n, g as usize, a as usize, l as usize) }
#[no_mangle] unsafe extern "C" fn send(f: c_int, b: *const c_void, n: size_t, g: c_int) -> ssize_t { sendto(f, b, n, g, std::ptr::null(), 0) }
/// The desktop is talked to with these two (unix/window.rs). Its library would ask the kernel itself, past this place: Cargo.toml tells it not to. (ProtOS)
unsafe fn letter(m: *const libc::msghdr) {
    touch(m as usize, std::mem::size_of::<libc::msghdr>());
    let m = &*m;
    each(m.msg_iov, m.msg_iovlen as c_int);
    touch(m.msg_control as usize, m.msg_controllen as usize);
    touch(m.msg_name as usize, m.msg_namelen as usize);
}
#[no_mangle] unsafe extern "C" fn sendmsg(f: c_int, m: *const libc::msghdr, g: c_int) -> ssize_t { letter(m); ret(raw(libc::SYS_sendmsg, f as usize, m as usize, g as usize, 0)) }
#[no_mangle] unsafe extern "C" fn recvmsg(f: c_int, m: *mut libc::msghdr, g: c_int) -> ssize_t { letter(m); ret(raw(libc::SYS_recvmsg, f as usize, m as usize, g as usize, 0)) }
#[no_mangle] unsafe extern "C" fn readlink(p: *const libc::c_char, b: *mut libc::c_char, n: size_t) -> ssize_t { touch(b as usize, n); ret(raw(libc::SYS_readlinkat, libc::AT_FDCWD as usize, p as usize, b as usize, n)) }
#[no_mangle] unsafe extern "C" fn mincore(a: *mut c_void, n: size_t, v: *mut u8) -> c_int { touch(v as usize, n / PAGE + 1); ret(raw(libc::SYS_mincore, a as usize, n, v as usize, 0)) as c_int }
#[no_mangle] unsafe extern "C" fn madvise(a: *mut c_void, n: size_t, k: c_int) -> c_int {
    let r = ret(raw(libc::SYS_madvise, a as usize, n, k as usize, 0)) as c_int;
    // the kernel takes the last page as a whole
    if k == libc::MADV_DONTNEED && r == 0 { dropped(a as usize, n.next_multiple_of(PAGE)); }
    r
}
