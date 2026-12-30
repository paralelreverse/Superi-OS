//! What the host needs from Windows.
pub mod api;
pub mod browser;
pub mod carry;
pub mod check;
pub mod code;
pub mod count;
pub mod fs;
pub mod gl;
pub mod heap;
pub mod keep;
pub mod keys;
pub mod link;
pub mod mem;
pub mod one;
pub mod page;
pub mod sock;
pub mod sound;
pub mod web;
pub mod window;
use api::*;
use std::sync::atomic::*;

/// Bytes for files that Windows writes to the disk
pub fn written() -> u64 { crate::disk::disk() }
/// Is this Wine? It counts pages of files in another way, which matters when memory is measured there.
pub fn wine() -> bool { static W: AtomicU8 = AtomicU8::new(0); match W.load(Ordering::Relaxed) { 0 => { let w = unsafe { GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"wine_get_version".as_ptr() as *const u8) != 0 }; W.store(1 + w as u8, Ordering::Relaxed); w } w => w == 2 } }

/// A page that nobody may touch was touched: it is packed, or was not needed until now.
unsafe extern "system" fn fault(p: *mut Ptrs) -> i32 {
    let r = &*(*p).rec;
    // translated code has its own way to handle numbers, this program does not
    #[cfg(target_arch = "x86_64")]
    core::arch::asm!("ldmxcsr [{}]", in(reg) &0x1f80u32, options(nostack, readonly));
    let ip = *(((*p).ctx as usize + 0xf8) as *const usize);
    // numbers that are none, in translated code
    if r.code != 0xc000_0005 && r.code != 0xc000_0006 && code::ours(r.code) { return if back(ip) && code::resume((*p).ctx as usize, 0) { -1 } else { 0 }; }
    let ours = || GUARDED.load(Ordering::Relaxed) && (image().contains(&ip) || code::inside(ip));
    // the stack is full: there is just enough left to say so (`room`)
    if r.code == 0xc000_00fd && ours() { last_words(p); }
    if r.n < 2 { return 0; }
    let a = r.info[1];
    if r.code == 0xc000_0006 {
        // a page of a file that did not come: the disk sleeps or the network was away for a moment
        static LAST: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
        if LAST[0].swap(a, Ordering::Relaxed) != a { LAST[1].store(0, Ordering::Relaxed); }
        if LAST[1].fetch_add(1, Ordering::Relaxed) < 30 { Sleep(100); return -1; }
    }
    if r.code != 0xc000_0005 { return 0; }
    // ghost.rs needs the lock of the device to find out, so it is asked last. 8: somebody jumped there, and no page that comes back helps with that
    if r.info[0] != 8 && (crate::cold::fault(a) || heap::fault(a) || mem::fault(a, r.info[0] == 1) || tinydroid_core::ghost::fault(a) || tinydroid_core::ghost::there(a)) { return -1; }
    // whoever is in the middle of the heap or of a table cannot be sent away: nobody else would ever get at it, and everything would stand still
    if heap::mine() || crate::cold::mine() || mem::mine() { last_words(p); }
    // code of an app that touched what is not there
    let back = back(ip);
    if back && code::resume((*p).ctx as usize, a) { return -1; }
    // Nothing in this program catches such a fault, so it is the end. Windows may keep to itself what happens inside of a window procedure that it
    // called, and from translated code it does not find the way to who called that: do not wait for it to ask `last_words`
    if ours() { last_words(p); }
    // a library may help itself. If it does not, Windows asks the frame of the guard, and then `last_words`
    static ONCE: AtomicBool = AtomicBool::new(false);
    if !back && !ONCE.swap(true, Ordering::Relaxed) { let mut m = Mbi::default(); VirtualQuery(ip, &mut m, std::mem::size_of::<Mbi>()); last_line(format_args!("a library at {:x} stumbled at +{:x}, address {a:x}: it may help itself\n", m.alloc, ip.wrapping_sub(m.alloc))); }
    0
}
/// May somebody who fell at `ip` be sent back at once to where the app's code was called? Out of the program, translated code and the C library that memcpy comes
/// from. Not out of a driver: those look at memory that may not be there and catch the fault themselves, and have locks that nobody else would ever give back.
unsafe fn back(ip: usize) -> bool {
    let mut m = Mbi::default();
    if VirtualQuery(ip, &mut m, std::mem::size_of::<Mbi>()) == 0 || m.ty != 0x100_0000 { return true; }
    m.alloc == image().start || CRT.iter().any(|c| c.load(Ordering::Relaxed) == m.alloc)
}
/// Where the C libraries of Windows are
static CRT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static GUARDED: AtomicBool = AtomicBool::new(false);
/// Where the program is
fn image() -> std::ops::Range<usize> { unsafe { let b = GetModuleHandleW(std::ptr::null()) as usize; b..b + *((b + *((b + 0x3c) as *const u32) as usize + 0x50) as *const u32) as usize } }
/// Memory for translated code, for the whole program: 8 MiB are enough for everything that apps run often, only games get all of it.
pub fn translate() -> Result<(), &'static str> { code::provide(64 << 20, std::env::var("TINYDROID_JIT").map_or(false, |v| v == "less"), mem::arena().0) }
/// The same for code made from Java. Address space: how much of it may be used is up to the core.
pub fn java_code() -> Result<tinydroid_core::dj::Space, &'static str> { code::java(32 << 20, 16 << 20) }
pub fn init() {
    unsafe {
        for (k, n) in ["msvcrt.dll", "ucrtbase.dll"].iter().enumerate() { CRT[k].store(GetModuleHandleW(wide(n).as_ptr()) as usize, Ordering::Relaxed); }
        AddVectoredExceptionHandler(1, fault);
        let mut d = [0u8; 512];
        WSAStartup(0x202, d.as_mut_ptr());
    }
    tinydroid_core::hands::greet(hand);
}
/// Text that needs no heap: whoever writes his last words cannot count on it.
struct Words { b: [u8; 2048], n: usize }
static mut WORDS: Words = Words { b: [0; 2048], n: 0 };
impl std::fmt::Write for Words { fn write_str(&mut self, s: &str) -> std::fmt::Result { let n = self.n.min(self.b.len()); let k = s.len().min(self.b.len() - n); self.b[n..n + k].copy_from_slice(&s.as_bytes()[..k]); self.n = n + k; Ok(()) } }
/// Straight into the log
#[allow(static_mut_refs)]
pub fn last_line(f: std::fmt::Arguments) {
    // one at a time, but nobody waits for ever for somebody who stopped in the middle
    static ONE: AtomicBool = AtomicBool::new(false);
    for _ in 0..200 { if !ONE.swap(true, Ordering::Acquire) { break; } unsafe { Sleep(1); } }
    unsafe { WORDS.n = 0; let _ = std::fmt::Write::write_fmt(&mut WORDS, f); let mut g = 0; WriteFile(GetStdHandle(-12i32 as u32), WORDS.b.as_ptr(), WORDS.n.min(2048) as u32, &mut g, std::ptr::null_mut()); }
    ONE.store(false, Ordering::Release);
}
/// The place of whoever asks, for the log
#[inline(never)]
fn here() -> Place { let x = 0usize; Place { rip: here as *const () as usize, rsp: &x as *const usize as usize } }
/// This process cannot go on. If there is a window, the app comes back in a new process (window::rise), or whoever sits in front of it is told.
/// Without the heap and whatever locks are held; and on a thread of its own, because the stack of this one may be full.
pub fn finish(code: u32) -> ! {
    static ONCE: AtomicBool = AtomicBool::new(false);
    static BEGUN: AtomicBool = AtomicBool::new(false);
    unsafe extern "system" fn last(code: *mut std::ffi::c_void) -> u32 {
        BEGUN.store(true, Ordering::Relaxed);
        if !window::rise(code as usize as u32) { window::farewell(); }
        TerminateProcess(GetCurrentProcess(), code as usize as u32);
        0
    }
    unsafe {
        // two threads may break at once: the second one waits for the end
        if ONCE.swap(true, Ordering::Relaxed) { loop { Sleep(1000); } }
        if !FOREIGN.load(Ordering::Relaxed) { crate::card::pardon(); }
        if GUARDED.load(Ordering::Relaxed) && window::alone_here() {
            let t = CreateThread(0, 1 << 20, last, code as usize as *mut _, 0x1_0000, std::ptr::null_mut());
            // a new thread does not begin if somebody has stopped in the middle of loading a library
            if t != 0 && (0..30).any(|_| { Sleep(100); BEGUN.load(Ordering::Relaxed) }) { loop { Sleep(1000); } }
        }
        TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::abort()
}
/// It broke or stands still in a library: that may be the driver of the graphics card (card.rs)
static FOREIGN: AtomicBool = AtomicBool::new(false);
/// Where a thread stands: its place in the program and the return addresses on its stack, by their looks
struct Place { rip: usize, rsp: usize }
impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        unsafe {
            let base = image().start;
            let size = image().len();
            if self.rip >= base && self.rip < base + size { write!(f, "tinydroid+{:x}", self.rip - base)?; } else { write!(f, "{:x}", self.rip)?; }
            f.write_str("; stack:")?;
            let (mut n, mut a) = (0, self.rsp);
            while n < 40 && a < self.rsp + 16384 {
                let mut m = Mbi::default();
                VirtualQuery(a, &mut m, std::mem::size_of::<Mbi>());
                if m.state != 0x1000 { break; }
                let v = *(a as *const usize);
                if v > base + 0x1000 && v < base + size && *((v - 5) as *const u8) == 0xe8 { write!(f, " {:x}", v - base)?; n += 1; }
                a += 8;
            }
        }
        Ok(())
    }
}
/// The last words of the program go to the log, so that a fault on somebody else's computer can be found.
unsafe extern "system" fn last_words(p: *mut Ptrs) -> i32 {
    let r = &*(*p).rec;
    let at = Place { rip: *(((*p).ctx as usize + 0xf8) as *const usize), rsp: *(((*p).ctx as usize + 0x98) as *const usize) };
    FOREIGN.store(!image().contains(&at.rip) && !code::inside(at.rip), Ordering::Relaxed);
    last_line(format_args!("crash: error {:x}, address {:x} ({}), at {at}\n", r.code, if r.n > 1 { r.info[1] } else { 0 }, if r.n > 0 && r.info[0] == 1 { "write" } else { "read" }));
    finish(r.code)
}
/// So much of its stack a thread keeps for the case that it is full: for its last words
fn room() { unsafe { let f = GetProcAddress(GetModuleHandleW(wide("kernel32.dll").as_ptr()), c"SetThreadStackGuarantee".as_ptr() as *const u8); if f != 0 { let f: unsafe extern "system" fn(*mut u32) -> i32 = std::mem::transmute(f); f(&mut (48 << 10)); } } }
/// Several threads of an app are about to run at the same time (tinydroid_core::hands).
pub fn crowd() {
    hand(0);
    sock::crowd();
}
/// Those threads, and others that look into the heap of the program: who each of them is, and a handle
static HANDS: [(AtomicU32, AtomicIsize); KNOWN] = [const { (AtomicU32::new(0), AtomicIsize::new(0)) }; KNOWN];
const KNOWN: usize = tinydroid_core::hands::MOST + tinydroid_core::hands::PAINTERS;
fn hand(k: usize) {
    // the first one stays the same
    if k == 0 && HANDS[0].1.load(Ordering::Relaxed) != 0 { return; }
    let mut h = 0;
    unsafe { let p = GetCurrentProcess(); if DuplicateHandle(p, GetCurrentThread(), p, &mut h, 0, 0, 2) == 0 { page::die("no handle for a thread\n"); } }
    HANDS[k].0.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    // a helper may have had this place before and be gone
    let old = HANDS[k].1.swap(h, Ordering::SeqCst);
    if old != 0 { unsafe { CloseHandle(old); } }
    if k > 0 { room(); }
}
/// Windows cannot put a page with its contents into a process at once: first it is there, with zeros, and then somebody fills it. While `f` does
/// that no other hand runs, or it would see what is not true. `f` may not need anything that one of them can be holding: no lock, no memory of the
/// program's heap, and nothing that would lead to a fault.
pub fn quiet<R>(f: impl FnOnce() -> R) -> R {
    // whoever was there once may be there again: helpers come with a job and go
    if HANDS[0].1.load(Ordering::Relaxed) == 0 { return f(); }
    static ONE: AtomicBool = AtomicBool::new(false);
    let mut n = 0u32;
    while ONE.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() { n += 1; if n < 200 { std::hint::spin_loop(); } else { std::thread::yield_now(); } }
    let me = unsafe { GetCurrentThreadId() };
    let r = tinydroid_core::hands::hush(|off| unsafe {
        let stopped = still(me, off);
        let r = f();
        for h in stopped.iter().filter(|h| **h != 0) { ResumeThread(*h); }
        r
    });
    ONE.store(false, Ordering::Release);
    r
}
/// `f` waits for the system and touches nothing that can be packed, so nobody has to stop this thread meanwhile, which would take until the system is done.
fn calm(f: impl FnOnce()) {
    let me = unsafe { GetCurrentThreadId() };
    match HANDS.iter().position(|h| h.0.load(Ordering::Relaxed) == me) { Some(k) => tinydroid_core::hands::off_as(k, f), None => f() }
}
/// All that are known and not `off` stand still, but for this one.
unsafe fn still(me: u32, off: &dyn Fn(usize) -> bool) -> [H; KNOWN] {
    let mut stopped = [0 as H; KNOWN];
    for (k, h) in HANDS.iter().enumerate() {
        let (i, t) = (h.0.load(Ordering::SeqCst), h.1.load(Ordering::SeqCst));
        if t != 0 && i != me && !off(k) && SuspendThread(t) != u32::MAX { stopped[k] = t; }
    }
    // that was only the wish: a thread stands still when somebody can say where
    let mut c = std::mem::MaybeUninit::<Context>::uninit();
    for h in stopped.iter().filter(|h| **h != 0) { *(c.as_mut_ptr() as *mut u8).add(0x30).cast::<u32>() = 0x10_0001; GetThreadContext(*h, c.as_mut_ptr()); }
    stopped
}
/// The others stop where they are, for good: what they use is about to go.
pub fn stop() { unsafe { still(GetCurrentThreadId(), &|_| false); } }
/// A game runs: this process goes before others, waits are exact to a millisecond, and the monitor stays on. With the process all of that ends.
pub fn game(on: bool) {
    unsafe {
        SetPriorityClass(GetCurrentProcess(), if on { 0x8000 } else { 0x20 });
        SetThreadExecutionState(0x8000_0000 | if on { 3 } else { 0 });
        let f = far("winmm.dll", if on { c"timeBeginPeriod" } else { c"timeEndPeriod" });
        if f != 0 { let f: unsafe extern "system" fn(u32) -> u32 = std::mem::transmute(f); f(1); }
    }
    window::game(on);
}
/// Something moves in the window: then this program needs a processor at its full speed, and Windows gives slow and thrifty ones to whoever is not in front of
/// everything else, on battery most of all. At rest it may decide again.
pub fn quick(on: bool) {
    static IS: AtomicBool = AtomicBool::new(false);
    if IS.swap(on, Ordering::Relaxed) == on { return; }
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(wide("kernel32.dll").as_ptr()), c"SetProcessInformation".as_ptr() as *const u8);
        if f != 0 {
            let f: unsafe extern "system" fn(H, i32, *const u32, u32) -> i32 = std::mem::transmute(f);
            // which of the two are for us to say, the speed and whether clocks may be coarse, and that we want neither. Windows 10 knows only the first one
            if f(GetCurrentProcess(), 4, [1u32, if on { 5 } else { 0 }, 0].as_ptr(), 12) == 0 && on { f(GetCurrentProcess(), 4, [1u32, 1, 0].as_ptr(), 12); }
        }
        SetThreadPriority(GetCurrentThread(), on as i32);
    }
}
/// Does the computer live on its battery now? And does it save?
pub fn battery() -> Option<bool> {
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(wide("kernel32.dll").as_ptr()), c"GetSystemPowerStatus".as_ptr() as *const u8);
        let mut p = [0u8; 12];
        if f == 0 { return None; }
        let f: unsafe extern "system" fn(*mut u8) -> i32 = std::mem::transmute(f);
        if f(p.as_mut_ptr()) != 0 && p[0] == 0 { Some(p[3] != 0) } else { None }
    }
}
/// What this computer is and how it is doing, for the log: how many pictures there are depends on that.
pub fn computer() -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    unsafe {
        let mut v = [0u32; 72];
        v[0] = 284;
        let f = GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"RtlGetVersion".as_ptr() as *const u8);
        if f != 0 { let f: unsafe extern "system" fn(*mut u32) -> i32 = std::mem::transmute(f); f(v.as_mut_ptr()); }
        let name = check::registry("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString").unwrap_or_default();
        let _ = write!(o, "Windows {}.{}.{}; {}, {cores} thread", v[1], v[2], v[3], name.trim());
        // for each of them: its number, how fast it can be, is, and may be at the moment (MHz), and two more
        let (f, mut p) = (far("powrprof.dll", c"CallNtPowerInformation"), vec![0u32; cores * 6]);
        if f != 0 {
            let f: unsafe extern "system" fn(i32, *const u8, u32, *mut u32, u32) -> i32 = std::mem::transmute(f);
            if f(11, std::ptr::null(), 0, p.as_mut_ptr(), cores as u32 * 24) == 0 { let _ = write!(o, " ({} MHz, now {}, limit {})", p[1], p[2], p[3]); }
        }
        if let Some(saves) = battery() { let _ = write!(o, ", on battery{}", if saves { " (saving power)" } else { "" }); }
        let mut m = [0u64; 8];
        m[0] = 64;
        if GlobalMemoryStatusEx(m.as_mut_ptr()) != 0 { let _ = write!(o, "; RAM {} MB, free {} MB", m[1] >> 20, m[2] >> 20); }
        // size, name, what it is, flags, two more names
        let (f, mut d) = (far("user32.dll", c"EnumDisplayDevicesW"), vec![0u16; 420]);
        let mut cards: Vec<String> = vec![];
        if f != 0 {
            let f: unsafe extern "system" fn(*const u16, u32, *mut u16, u32) -> i32 = std::mem::transmute(f);
            for i in 0..16 {
                d.fill(0);
                d[0] = 840;
                if f(std::ptr::null(), i, d.as_mut_ptr(), 0) == 0 { break; }
                let n = String::from_utf16_lossy(d[34..162].split(|c| *c == 0).next().unwrap());
                if d[162] & 1 != 0 && !cards.contains(&n) { cards.push(n); }
            }
        }
        let _ = write!(o, "; {}", cards.join(" + "));
    }
    if let Some((_, e)) = window::monitor() { let _ = write!(o, ", monitor {:.0} Hz", 1e9 / e as f64); }
    o
}
/// From now on somebody looks at a window and not at messages.
pub fn guard() {
    unsafe { SetUnhandledExceptionFilter(last_words); }
    room();
    GUARDED.store(true, Ordering::Relaxed);
    std::panic::set_hook(Box::new(|i| {
        if tinydroid_core::a64::trap::heard(i) { return; }
        last_line(format_args!("{i}\nat {}\n", here()));
        finish(101)
    }));
    // whatever gets stuck leaves nothing but a window that does not react: somebody has to look
    unsafe {
        let p = GetCurrentProcess();
        let mut me = 0;
        if DuplicateHandle(p, GetCurrentThread(), p, &mut me, 0, 0, 2) != 0 { let t = CreateThread(0, 1 << 20, watch, me as *mut _, 0x1_0000, std::ptr::null_mut()); if t != 0 { CloseHandle(t); } }
    }
}
/// Goes up with every turn of the loop.
pub static BEAT: AtomicU32 = AtomicU32::new(0);
/// How often the loop is in something that takes as long as it takes: a wait for whatever comes next, a question to the user
static RESTS: AtomicU32 = AtomicU32::new(0);
pub fn resting<R>(f: impl FnOnce() -> R) -> R { RESTS.fetch_add(1, Ordering::Relaxed); let r = f(); RESTS.fetch_sub(1, Ordering::Relaxed); r }
/// The app that got stuck and was ended for it
pub const STUCK: u32 = 0x5354_434b;
/// 1: the device goes on, but the app in it has not taken for a while what its user does; 2: and he does not want to wait for it any more
pub static MUTE: AtomicU32 = AtomicU32::new(0);
/// Looks after the loop as long as this process has the window: twice a second, and without anything that it could have to wait for.
unsafe extern "system" fn watch(main: *mut std::ffi::c_void) -> u32 {
    let main = main as H;
    let (mut last, mut still, mut said, mut mute, mut turn) = (0, 0u32, 0, 0u32, 0u32);
    while !window::leaving() {
        Sleep(500);
        turn += 1;
        if window::shown() && !wine() { count::turn(turn); }
        // it may answer again while somebody is thinking about it
        if MUTE.load(Ordering::Relaxed) == 0 { mute = 0; } else { if mute % 40 == 0 && window::stuck() { let _ = MUTE.compare_exchange(1, 2, Ordering::Relaxed, Ordering::Relaxed); } mute += 1; }
        let b = BEAT.load(Ordering::Relaxed);
        if b != last || RESTS.load(Ordering::Relaxed) != 0 { last = b; still = 0; continue; }
        still += 1;
        // before the first turn everything is read for the first time, and a virus scanner reads it, too
        let shown = window::shown();
        let most = if shown { 20 } else if b == 0 { 180 } else { 40 };
        // what holds it up for two seconds is worth a line, too
        let slow = shown && still == 4 && said < 30;
        if still % most != 0 && !slow { continue; }
        said += 1;
        static mut CTX: Context = Context([0; 1232]);
        #[allow(static_mut_refs)]
        let c = CTX.0.as_mut_ptr() as usize;
        *((c + 0x30) as *mut u32) = 0x10_0003;
        SuspendThread(main);
        let ok = GetThreadContext(main, c as *mut Context) != 0;
        let at = Place { rip: *((c + 0xf8) as *const usize), rsp: *((c + 0x98) as *const usize) };
        // what stands still does not change its stack; nothing it holds is needed to write this down
        if ok { FOREIGN.store(!image().contains(&at.rip) && !code::inside(at.rip), Ordering::Relaxed); last_line(format_args!("no turn of the device for {} seconds, at {at}\n", still / 2)); }
        ResumeThread(main);
        // it may have got on while somebody was thinking about the answer
        if still % most == 0 && window::stuck() && BEAT.load(Ordering::Relaxed) == b { if shown { finish(STUCK); } TerminateProcess(GetCurrentProcess(), 5); }
    }
    CloseHandle(main);
    0
}
/// A program with windows has no console. Use the one it was started from, unless its output goes to a file.
pub fn console() {
    unsafe {
        let none = |h: H| h == 0 || h == BAD;
        if !none(GetStdHandle(-11i32 as u32)) || !none(GetStdHandle(-12i32 as u32)) || AttachConsole(u32::MAX) == 0 { return; }
        let h = CreateFileW(wide("CONOUT$").as_ptr(), 0xc000_0000, 3, 0, 3, 0, 0);
        if h != BAD { SetStdHandle(-11i32 as u32, h); SetStdHandle(-12i32 as u32, h); }
    }
}
/// Messages go to a file. What was said before stays in it: the next app comes in a process of its own,
/// and whoever looks for a mistake wants to know what the one before had to say.
pub fn log_to(p: &str, what: &str) {
    let full = std::fs::metadata(p).map_or(false, |m| m.len() > 4 << 20);
    if full { unsafe { MoveFileExW(fs::long(p).as_ptr(), fs::long(&format!("{}-old.log", p.trim_end_matches(".log"))).as_ptr(), 1); } }
    let mut t = [0u16; 8];
    // marked as temporary: many short lines, which Windows writes all at once when the last handle is closed
    if !crate::disk::safe() { unsafe { SetFileAttributesW(fs::long(p).as_ptr(), 0x100); } }
    unsafe { let h = CreateFileW(fs::long(p).as_ptr(), 0x12_0114, 7, 0, 4, if crate::disk::safe() { 0x80 } else { 0x100 }, 0); if h != BAD { SetStdHandle(-11i32 as u32, h); SetStdHandle(-12i32 as u32, h); } GetLocalTime(&mut t); }
    if full { eprintln!("(what was before is in tinydroid-old.log)"); }
    eprintln!("---- {}-{:02}-{:02} {:02}:{:02}:{:02}, Tinydroid {}, process {}: {what}", t[0], t[1], t[3], t[4], t[5], t[6], env!("CARGO_PKG_VERSION"), std::process::id());
}
pub fn random(b: &mut [u8]) { fs::touch(b.as_ptr(), b.len()); unsafe { BCryptGenRandom(0, b.as_mut_ptr(), b.len() as u32, 2); } }
#[repr(C)] struct Blob { n: u32, p: *mut u8 }
/// Windows seals something so that only programs of this user on this computer open it, without asking him.
fn crypt(name: &std::ffi::CStr, b: &[u8]) -> Option<Vec<u8>> {
    let (f, free) = (far("crypt32.dll", name), far("kernel32.dll", c"LocalFree"));
    if f == 0 || free == 0 || b.is_empty() { return None; }
    let (mut b, mut k) = (b.to_vec(), b"Tinydroid".to_vec());
    let (i, e, mut o) = (Blob { n: b.len() as u32, p: b.as_mut_ptr() }, Blob { n: k.len() as u32, p: k.as_mut_ptr() }, Blob { n: 0, p: std::ptr::null_mut() });
    unsafe {
        let f: unsafe extern "system" fn(*const Blob, usize, *const Blob, usize, usize, u32, *mut Blob) -> i32 = std::mem::transmute(f);
        let free: unsafe extern "system" fn(*mut u8) -> usize = std::mem::transmute(free);
        if f(&i, 0, &e, 0, 0, 1, &mut o) == 0 || o.p.is_null() { return None; }
        let v = std::slice::from_raw_parts(o.p, o.n as usize).to_vec();
        free(o.p);
        Some(v)
    }
}
pub fn seal(b: &[u8]) -> Option<Vec<u8>> { crypt(c"CryptProtectData", b) }
pub fn unseal(b: &[u8]) -> Option<Vec<u8>> { crypt(c"CryptUnprotectData", b) }
pub fn private(p: &str, b: &[u8]) -> std::io::Result<()> { std::fs::write(p, b) }
pub fn forget(d: &[u8]) { if !mem::is_file(d) { return; } let a = (d.as_ptr() as usize + 4095) & !4095; let e = (d.as_ptr() as usize + d.len()) & !4095; if e > a { mem::discard(a, e - a); } }
fn counters() -> Counters {
    let mut c = Counters::default();
    if wine() {
        // Wine does not tell what is private. Linux does, for whoever knows the number of the process there
        static PID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        if let Some(p) = PID.get_or_init(|| std::env::var("TINYDROID_PID").ok()) {
            let s = std::fs::read_to_string(format!("\\\\?\\unix\\proc\\{p}\\statm")).unwrap_or_default();
            let v: Vec<usize> = s.split(' ').filter_map(|x| x.parse::<usize>().ok()).map(|p| p * 4096).collect();
            if v.len() > 3 { c.ws = v[1]; c.pws = v[1] - v[2].min(v[1]); return c; }
        }
    }
    unsafe {
        // the private part of the working set is known since late versions of Windows 10; before, what was asked for comes close
        c.cb = 96;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, 96) == 0 || c.pws == 0 { c = Counters { cb: 80, ..Default::default() }; K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, 80); c.pws = if c.private == 0 { c.ws } else { c.private.min(c.ws) }; }
    }
    c
}
/// What Windows says about the memory, for the log
pub fn parts() -> String { count::said() }
/// KiB in memory, and what of it is pages of files that can go at any time
pub fn resident() -> (u64, u64) { let c = counters(); let ws = c.ws.max(c.pws); ((ws >> 10) as u64, ((ws - c.pws + mem::filled() * 4096).saturating_sub(code::held()).min(ws) >> 10) as u64) }
/// The number that the Task Manager shows, and the rest of the working set: pages of this program, of Windows' libraries, and of caches (keep.rs). KiB
pub fn shown() -> (u64, u64) { let u = usage(); (u.2, u.3) }
/// Working set, the same, private part of it, the rest; in KiB
pub fn usage() -> (u64, u64, u64, u64) { let c = counters(); let ws = c.ws.max(c.pws); ((ws >> 10) as u64, (ws >> 10) as u64, (c.pws >> 10) as u64, ((ws - c.pws) >> 10) as u64) }
/// What this computer calls its time zone, and minutes east of Greenwich in the last line (core/src/zone.rs)
pub fn zone() -> String {
    // DYNAMIC_TIME_ZONE_INFORMATION in halves of words: minutes, both names and dates with minutes of their own, the name that is the same in every language, and whether nobody wants summer time
    let mut t = [0u16; 216];
    let k = unsafe { GetDynamicTimeZoneInformation(t.as_mut_ptr()) };
    if k == u32::MAX { return String::new(); }
    let n = |i: usize| (t[i] as u32 | (t[i + 1] as u32) << 16) as i32;
    let east = format!("{:+}", -(n(0) + if k == 2 { n(84) } else if k == 1 { n(42) } else { 0 }));
    if t[214] & 255 != 0 { east } else { format!("{}\n{east}", said(&t[86..214])) }
}
fn said(w: &[u16]) -> String { String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]) }
/// What the settings of Windows say about how its user counts: LOCALE_SNAME (0x5c), LOCALE_SSHORTTIME (0x79)
fn counts(what: u32) -> String { let mut b = [0u16; 86]; unsafe { GetLocaleInfoEx(std::ptr::null(), what, b.as_mut_ptr(), 86) }; said(&b) }
/// The languages of this computer, the best one first
pub fn languages() -> String {
    let (mut n, mut len) = (0u32, 0u32);
    let mut b = vec![];
    unsafe {
        // names, not numbers (8)
        if GetUserPreferredUILanguages(8, &mut n, std::ptr::null_mut(), &mut len) != 0 { b.resize(len as usize, 0u16); if GetUserPreferredUILanguages(8, &mut n, b.as_mut_ptr(), &mut len) == 0 { b.clear(); } }
    }
    let v: Vec<String> = b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
    tinydroid_core::machine::languages(&v, &counts(0x5c))
}
/// Has its clock 24 hours? None: as the language has it
pub fn hours() -> Option<bool> { let t = counts(0x79); if t.contains('H') { Some(true) } else if t.contains('h') { Some(false) } else { None } }
/// Where everything is, for looking at the process from outside: name, start, length
pub fn places() -> String {
    let (s, a) = (crate::cold::store(), mem::arena());
    let mut o = String::new();
    for (n, p, l) in [("program heap", heap::lo(), heap::end() - heap::lo()), ("java heap", java(), 1 << 30), ("mappings", a.0, a.1 * 4096), ("packed", s.0, s.1)] { o.push_str(&format!("place {n}: {p:x} {l:x}\n")); }
    o
}
/// Seconds of work so far
pub fn cpu() -> f64 { let mut t = [Time::default(); 4]; unsafe { let p = t.as_mut_ptr(); GetProcessTimes(GetCurrentProcess(), p, p.add(1), p.add(2), p.add(3)); } let f = |t: Time| ((t.hi as u64) << 32 | t.lo as u64) as f64 / 1e7; f(t[2]) + f(t[3]) }
pub fn spent() -> u64 { (cpu() * 1e9) as u64 }
/// The same for this thread alone
pub fn alone() -> u64 { let mut t = [Time::default(); 4]; unsafe { let p = t.as_mut_ptr(); GetThreadTimes(GetCurrentThread(), p, p.add(1), p.add(2), p.add(3)); } t[2..].iter().map(|t| ((t.hi as u64) << 32 | t.lo as u64) * 100).sum() }
pub fn map(p: &str) -> Result<&'static [u8], String> { fs::map(p) }
static mut KEPT: Vec<sock::Sock> = Vec::new();
/// Keep a socket open over `again` and `window::next`: the next process gets the same one.
#[allow(static_mut_refs)]
pub fn inherit(s: sock::Sock) { sock::inherit(s); unsafe { KEPT.push(s); } }
/// The next process has them now; as long as they are open here, too, nobody hears when they are closed.
#[allow(static_mut_refs)]
pub fn handed_over() { unsafe { for s in KEPT.drain(..) { sock::close(s); } } }
/// Start this program again with other arguments. Windows cannot replace a process, so this one waits for the next.
pub fn again(args: &[String]) -> ! {
    use std::os::windows::io::IntoRawHandle;
    match std::env::current_exe().and_then(|p| std::process::Command::new(p).args(args).spawn()) {
        Ok(c) => unsafe { let h = c.into_raw_handle() as H; one::give(h); one::let_go(); handed_over(); mem::give_all(); WaitForSingleObject(h, u32::MAX); let mut c = 1; GetExitCodeProcess(h, &mut c); TerminateProcess(GetCurrentProcess(), c); loop {} },
        Err(e) => { eprintln!("cannot start again: {e}"); std::process::exit(1) }
    }
}

static JAVA: AtomicUsize = AtomicUsize::new(0);
/// Where the Java heap is
pub fn java() -> usize { JAVA.load(Ordering::Relaxed) }
/// The two calls that the core makes itself (heap.rs)
#[no_mangle] extern "C" fn mmap(_: *mut u8, n: usize, _prot: i32, _flags: i32, _fd: i32, _off: i64) -> *mut u8 { match mem::own(n) { Ok(a) => { if java() == 0 { JAVA.store(a as usize, Ordering::Relaxed); } a as usize as *mut u8 } Err(_) => usize::MAX as *mut u8 } }
#[no_mangle] extern "C" fn madvise(a: *mut u8, n: usize, k: i32) -> i32 { if k == 4 { crate::cold::dropped(a as usize, n); mem::discard(a as usize, n); } 0 }
