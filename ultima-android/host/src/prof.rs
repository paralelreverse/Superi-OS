//! Sampling heap profiler: who holds the memory. Enabled by TINYDROID_HEAP=file. And with TINYDROID_STRICT_HEAP=1 every block is
//! looked at when it is given back (tinydroid_core::strict).
use tinydroid_core::strict::{Strict, Sys};
use std::alloc::{GlobalAlloc, Layout};
use std::collections::HashMap;
use std::sync::atomic::*;
extern "C" { fn backtrace(b: *mut *mut std::ffi::c_void, n: i32) -> i32; fn backtrace_symbols_fd(b: *const *mut std::ffi::c_void, n: i32, fd: i32); }
pub struct Prof;
/// The allocator of the system, which believes whatever it is told, behind one that does not
#[allow(non_upper_case_globals)]
static System: crate::big::Big<Strict<std::alloc::System>> = crate::big::Big(Strict { inner: std::alloc::System, sys: Sys { on: || unsafe { let v = libc::getenv(c"TINYDROID_STRICT_HEAP".as_ptr()); let y = !v.is_null(); if y && *v != b's' as _ { let s = "strict heap\n"; libc::write(2, s.as_ptr() as *const _, s.len()); } y }, end: |s| unsafe {
    libc::write(2, s.as_ptr() as *const _, s.len());
    let mut b = [std::ptr::null_mut(); 32];
    let n = backtrace(b.as_mut_ptr(), 32);
    backtrace_symbols_fd(b.as_ptr(), n, 2);
    libc::abort()
} } });
pub static ON: AtomicBool = AtomicBool::new(false);
pub static LIVE: AtomicIsize = AtomicIsize::new(0);
static LEFT: AtomicIsize = AtomicIsize::new(0);
/// One block is looked at for so many bytes that were asked for (TINYDROID_HEAP_STEP)
static STEP: AtomicIsize = AtomicIsize::new(16 << 10);
pub fn begin() { if let Some(n) = std::env::var("TINYDROID_HEAP_STEP").ok().and_then(|s| s.parse().ok()) { STEP.store(n, Ordering::Relaxed); } ON.store(true, Ordering::Relaxed); }
struct T { live: HashMap<usize, (usize, usize)>, stacks: HashMap<Vec<usize>, usize>, list: Vec<Vec<usize>> }
static mut TAB: Option<T> = None;
static BUSY: AtomicBool = AtomicBool::new(false);
fn add(p: usize, n: usize) {
    if LEFT.fetch_sub(n as isize, Ordering::Relaxed) > n as isize || BUSY.swap(true, Ordering::Relaxed) { return; }
    let step = STEP.load(Ordering::Relaxed);
    LEFT.store(step, Ordering::Relaxed);
    unsafe {
        let mut b = [std::ptr::null_mut(); 24];
        let k = backtrace(b.as_mut_ptr(), 24) as usize;
        let s: Vec<usize> = b[2.min(k)..k].iter().map(|x| *x as usize).collect();
        #[allow(static_mut_refs)]
        let t = TAB.get_or_insert_with(|| T { live: HashMap::new(), stacks: HashMap::new(), list: vec![] });
        let id = match t.stacks.get(&s) { Some(i) => *i, None => { t.list.push(s.clone()); t.stacks.insert(s, t.list.len() - 1); t.list.len() - 1 } };
        t.live.insert(p, (n.max(step as usize), id));
    }
    BUSY.store(false, Ordering::Relaxed);
}
fn del(p: usize) { if BUSY.swap(true, Ordering::Relaxed) { return; } unsafe { #[allow(static_mut_refs)] if let Some(t) = TAB.as_mut() { t.live.remove(&p); } } BUSY.store(false, Ordering::Relaxed); }
unsafe impl GlobalAlloc for Prof {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { let p = System.alloc(l); LIVE.fetch_add(l.size() as isize, Ordering::Relaxed); if ON.load(Ordering::Relaxed) { add(p as usize, l.size()); } p }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 { let p = System.alloc_zeroed(l); LIVE.fetch_add(l.size() as isize, Ordering::Relaxed); if ON.load(Ordering::Relaxed) { add(p as usize, l.size()); } p }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed); if ON.load(Ordering::Relaxed) { del(p as usize); } System.dealloc(p, l) }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { if ON.load(Ordering::Relaxed) { del(p as usize); } let q = System.realloc(p, l, n); LIVE.fetch_add(n as isize - l.size() as isize, Ordering::Relaxed); if ON.load(Ordering::Relaxed) { add(q as usize, n); } q }
}
/// Write "bytes addr addr ..." per stack, relative to the program's base.
pub fn dump(path: &str) {
    BUSY.store(true, Ordering::Relaxed);
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let base = usize::from_str_radix(maps.split('-').next().unwrap_or("0"), 16).unwrap_or(0);
    let mut v: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut o = String::new();
    unsafe {
        #[allow(static_mut_refs)]
        if let Some(t) = TAB.as_ref() {
            // second number: what of it is neither packed nor empty
            for (p, (n, id)) in &t.live { let e = v.entry(*id).or_default(); e.0 += n; e.1 += if crate::cold::open_bytes(*p, 1) == 1 && *n <= 4096 * 8 { *n } else { crate::cold::open_bytes(*p, *n).min(*n) }; }
            let mut l: Vec<_> = v.into_iter().collect();
            l.sort_by_key(|x| std::cmp::Reverse(x.1));
            // where the blocks lie, for whoever knows which pages were used: address, bytes (small ones stand for `step`), number of the line above
            let place: HashMap<usize, usize> = l.iter().enumerate().map(|(k, x)| (x.0, k)).collect();
            let mut b: Vec<_> = t.live.iter().collect();
            b.sort();
            let b: String = b.into_iter().map(|(p, (n, id))| format!("{p:x} {n} {}\n", place[id])).collect();
            let _ = std::fs::write(format!("{path}.blok"), b);
            for (id, (n, u)) in l { o.push_str(&format!("{n} {u}")); for a in &t.list[id] { o.push_str(&format!(" {:x}", a.wrapping_sub(base + 1))); } o.push('\n'); }
        }
    }
    let _ = std::fs::write(path, o);
    BUSY.store(false, Ordering::Relaxed);
}

// ---- where the time goes: TINYDROID_CPU=file and the script commands "cpu on" and "cpu off" ----
const MAX: usize = 240_000;
const DEEP: usize = 24;
static N: AtomicUsize = AtomicUsize::new(0);
static TICKS: AtomicBool = AtomicBool::new(false);
/// Work of the thread (ns) between `cpu on` and the last look at it: what one moment stands for
static WORK: AtomicU64 = AtomicU64::new(0);
/// Of which picture since `jank on` each moment is
static mut P: [u32; MAX] = [0; MAX];
/// Whose turn it was on the first hand, or whose the last one
static mut T: [u32; MAX] = [0; MAX];
/// When it was, in microseconds
static mut W: [u32; MAX] = [0; MAX];
static mut S: Vec<[usize; DEEP]> = Vec::new();
/// Java methods at work at each of these moments, the innermost first
const FAR: usize = 64;
static mut M: Vec<[u32; FAR]> = Vec::new();
pub static VM: AtomicPtr<tinydroid_core::vm::Vm> = AtomicPtr::new(std::ptr::null_mut());
extern "C" fn tick(_: i32, _i: *mut libc::siginfo_t, u: *mut std::ffi::c_void) {
    let k = N.fetch_add(1, Ordering::Relaxed);
    if k >= MAX { return; }
    unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t); W[k] = (t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000) as u32; }
    // in the middle of packing nothing of the heap may be touched, and who looks for the callers may do that
    #[cfg(target_arch = "x86_64")]
    if crate::cold::mine() { #[allow(static_mut_refs)] unsafe { if let Some(s) = S.get_mut(k) { s[2] = (*(u as *const libc::ucontext_t)).uc_mcontext.gregs[libc::REG_RIP as usize] as usize; s[3] = BY.load(Ordering::Relaxed); s[0] = 1; s[1] = 1; if k > 0 { P[k] = P[k - 1]; T[k] = T[k - 1]; } } } return; }
    unsafe { let mut b = [std::ptr::null_mut(); DEEP]; let n = backtrace(b.as_mut_ptr(), DEEP as i32) as usize; #[allow(static_mut_refs)] if let Some(s) = S.get_mut(k) { for i in 0..n { s[i] = b[i] as usize; } } }
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let v = VM.load(Ordering::Relaxed);
        if !v.is_null() && !crate::cold::mine() { P[k] = (*v).ext.fw.pulse.cost.as_ref().map_or(0, |c| c.each.len() as u32); T[k] = if (*v).last == 0 { 1 } else { (*v).last }; }
        #[allow(static_mut_refs)]
        if let (false, Some(m)) = (v.is_null() || crate::cold::mine(), M.get_mut(k)) { let g = &(*(u as *const libc::ucontext_t)).uc_mcontext.gregs; tinydroid_core::dj::chain(&*v, g[libc::REG_RIP as usize] as u64, g[libc::REG_RBX as usize] as u64, m); }
    }
}
/// Whoever came for a page that he may not use, while that is seen to: the only caller that `tick` can name then
static BY: AtomicUsize = AtomicUsize::new(0);
pub struct By;
impl Drop for By { fn drop(&mut self) { BY.store(0, Ordering::Relaxed); } }
#[cfg(target_arch = "x86_64")]
pub fn by(u: *mut std::ffi::c_void) -> Option<By> { if !TICKS.load(Ordering::Relaxed) { return None; } BY.store(unsafe { (*(u as *const libc::ucontext_t)).uc_mcontext.gregs[libc::REG_RIP as usize] as usize }, Ordering::Relaxed); Some(By) }
/// Take the place of the program four thousand times a second, as long as it works: one minute of that.
pub fn cpu(on: bool, path: &str, java: &dyn Fn(u64) -> Option<String>) {
    unsafe {
        #[allow(static_mut_refs)]
        if on {
            // not from the heap: its pages may be packed or locked, and a moment may come while that is being done
            fn own<T>() -> Vec<T> { unsafe { let p = libc::mmap(std::ptr::null_mut(), MAX * size_of::<T>(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0); assert!(p != libc::MAP_FAILED); Vec::from_raw_parts(p as *mut T, MAX, MAX) } }
            if S.is_empty() { S = own(); M = own(); } else { S.fill([0; DEEP]); M.fill([0; FAR]); }
            N.store(0, Ordering::Relaxed);
            let mut b = [std::ptr::null_mut(); 4];
            backtrace(b.as_mut_ptr(), 4);
            let mut a: libc::sigaction = std::mem::zeroed();
            a.sa_sigaction = tick as *const () as usize;
            a.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigaction(libc::SIGPROF, &a, std::ptr::null_mut());
        }
        // (a timer of the kernel that looks at the work done comes only every four milliseconds)
        TICKS.store(on, Ordering::Relaxed);
        if on { let me = libc::pthread_self(); let mut c = 0; libc::pthread_getcpuclockid(me, &mut c); WORK.store(0, Ordering::Relaxed); std::thread::spawn(move || { let (mut was, mut first) = (0, 0); while TICKS.load(Ordering::Relaxed) {
            libc::usleep(250);
            let mut t: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(c, &mut t);
            let t = t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64;
            if first == 0 { first = t; }
            WORK.store(t - first, Ordering::Relaxed);
            if t > was + 100_000 { was = t; libc::pthread_kill(me, libc::SIGPROF); }
        } }); return; }
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let base = usize::from_str_radix(maps.split('-').next().unwrap_or("0"), 16).unwrap_or(0);
        let mut o = format!("@ {}\n", WORK.load(Ordering::Relaxed) / N.load(Ordering::Relaxed).max(1) as u64);
        #[allow(static_mut_refs)]
        for (k, s) in S.iter().take(N.load(Ordering::Relaxed)).enumerate() { if s[2] == 0 { continue; }
            // where the moment was: in code made from Java, or from ARM64, or in the program or a library
            #[cfg(target_arch = "x86_64")]
            let w = if java(s[2] as u64).is_some() { 'J' } else if tinydroid_core::a64::jit::jit().is_some_and(|j| j.place(s[2] as u64).is_some()) { 'A' } else { 'P' };
            #[cfg(not(target_arch = "x86_64"))]
            let w = 'P';
            o.push_str(&format!("#{}.{}.{k}.{w}.{} ", P[k], T[k], W[k])); for a in s.iter().take_while(|a| **a != 0) { o.push_str(&format!("{:x} ", a.wrapping_sub(base))); } o.push('\n'); }
        let _ = std::fs::write(path, o);
        // translated code has no names: which units, and how much together?
        #[cfg(target_arch = "x86_64")]
        if let Some(j) = tinydroid_core::a64::jit::jit() {
            let mut v: HashMap<String, u32> = HashMap::new();
            let (mut all, mut inside) = (0, 0);
            #[allow(static_mut_refs)]
            for s in S.iter().take(N.load(Ordering::Relaxed)) { all += 1; if let Some(p) = j.place(s[2] as u64) { inside += 1; *v.entry(p).or_default() += 1; } }
            // TINYDROID_UNITS=<folder>: the code of all units, and where in there the samples are
            if let Ok(d) = std::env::var("TINYDROID_UNITS") {
                let _ = std::fs::create_dir_all(&d);
                let mut l = String::new();
                for (lo, hi, run, code) in j.units() { let _ = std::fs::write(format!("{d}/{run:x}"), &code); l.push_str(&format!("{lo:x} {hi:x} {run:x} {}\n", code.len())); }
                let _ = std::fs::write(format!("{d}/units.txt"), l);
                #[allow(static_mut_refs)]
                let l: String = S.iter().take(N.load(Ordering::Relaxed)).map(|s| format!("{:x}\n", s[2])).collect();
                let _ = std::fs::write(format!("{d}/samples.txt"), l);
            }
            let mut v: Vec<_> = v.into_iter().collect();
            v.sort_by_key(|x| std::cmp::Reverse(x.1));
            println!("{inside} of {all} samples in translated code: {}", v.iter().take(24).map(|(p, n)| format!("{n} {p}")).collect::<Vec<_>>().join(", "));
        }
        let mut v: HashMap<String, u32> = HashMap::new();
        #[allow(static_mut_refs)]
        for s in S.iter().take(N.load(Ordering::Relaxed)) { if let Some(p) = java(s[2] as u64) { *v.entry(p).or_default() += 1; } }
        let mut v: Vec<_> = v.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        println!("{} samples in code made from Java:\n{}", v.iter().map(|x| x.1).sum::<u32>(), v.iter().take(40).map(|(p, n)| format!("  {n} {p}")).collect::<Vec<_>>().join("\n"));
    }
}
// ---- who brings packed and locked pages back: TINYDROID_SIAPA=file and the script commands "siapa on" and "siapa off" ----
static ASKS: AtomicBool = AtomicBool::new(false);
/// Somebody touched `a`, which he may not use at the moment. Writes down who called whom, like `tick`.
#[cfg(target_arch = "x86_64")]
pub fn asked(a: usize, u: *mut std::ffi::c_void) {
    // looking for the callers takes pages of the heap, too
    std::thread_local! { static IN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if !ASKS.load(Ordering::Relaxed) || crate::cold::mine() || IN.get() { return; }
    let Some((place, state)) = crate::cold::state(a) else { return };
    let k = N.fetch_add(1, Ordering::Relaxed);
    if k >= MAX { return; }
    IN.set(true);
    unsafe {
        let ip = (*(u as *const libc::ucontext_t)).uc_mcontext.gregs[libc::REG_RIP as usize] as usize;
        P[k] = (place as u32) << 8 | state as u32;
        #[allow(static_mut_refs)]
        if let Some(s) = S.get_mut(k) {
            (s[0], s[1], s[2]) = (a, 1, ip);
            let mut b = [std::ptr::null_mut(); DEEP];
            let n = backtrace(b.as_mut_ptr(), DEEP as i32) as usize;
            // this function, the handler, the frame of the signal, and the place itself
            for i in 4..n { s[i - 1] = b[i] as usize; }
        }
    }
    IN.set(false);
}
/// The lines of the file: @what, address and bytes of the things that are known; then for each question the address, place, state, and the addresses in the program, the innermost first; code made from Java or ARM64 as `=name`
#[cfg(target_arch = "x86_64")]
pub fn siapa(on: bool, path: &str, java: &dyn Fn(u64) -> Option<String>, places: &dyn Fn() -> Vec<(String, usize, usize)>) {
    unsafe {
        #[allow(static_mut_refs)]
        if on {
            if S.is_empty() { let p = libc::mmap(std::ptr::null_mut(), MAX * size_of::<[usize; DEEP]>(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0); assert!(p != libc::MAP_FAILED); S = Vec::from_raw_parts(p as *mut _, MAX, MAX); } else { S.fill([0; DEEP]); }
            N.store(0, Ordering::Relaxed);
            let mut b = [std::ptr::null_mut(); 4];
            backtrace(b.as_mut_ptr(), 4);
            ASKS.store(true, Ordering::Relaxed);
            return;
        }
        ASKS.store(false, Ordering::Relaxed);
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let base = usize::from_str_radix(maps.split('-').next().unwrap_or("0"), 16).unwrap_or(0);
        let name = |a: usize| -> Option<String> { java(a as u64).or_else(|| tinydroid_core::a64::jit::jit().and_then(|j| j.place(a as u64))) };
        let mut o = String::new();
        for (n, a, b) in places() { o.push_str(&format!("@{} {a:x} {b}\n", n.replace(' ', "_"))); }
        #[allow(static_mut_refs)]
        for (k, s) in S.iter().take(N.load(Ordering::Relaxed)).enumerate() {
            if s[2] == 0 { continue; }
            o.push_str(&format!("{:x} {} {}", s[0], P[k] >> 8, P[k] & 255));
            for a in s[2..].iter().take_while(|a| **a != 0) { match name(*a) { Some(n) => o.push_str(&format!(" ={}", n.replace(' ', "_"))), None => o.push_str(&format!(" {:x}", a.wrapping_sub(base))) } }
            o.push('\n');
        }
        let _ = std::fs::write(path, o);
        println!("{} questions for pages written down, of {}", N.load(Ordering::Relaxed).min(MAX), N.load(Ordering::Relaxed));
    }
}
/// The Java methods of all moments: how often each was the innermost, and how often it was there at all
pub fn java(name: &dyn Fn(u32) -> String, top: usize) {
    let (mut own, mut all): (HashMap<u32, u32>, HashMap<u32, u32>) = Default::default();
    let n = N.load(Ordering::Relaxed).min(MAX);
    #[allow(static_mut_refs)]
    for m in unsafe { M.iter() }.take(n) {
        if m[0] != 0 { *own.entry(m[0]).or_default() += 1; }
        let mut v: Vec<u32> = m.iter().copied().take_while(|x| *x != 0).collect();
        v.sort_unstable();
        v.dedup();
        for x in v { *all.entry(x).or_default() += 1; }
    }
    // TINYDROID_STACKS=<file>: for each moment the number of its picture, the thread, its own number, and the Java methods, innermost first
    if let Ok(f) = std::env::var("TINYDROID_STACKS") {
        let mut names: HashMap<u32, String> = HashMap::new();
        #[allow(static_mut_refs)]
        let o: String = unsafe { M.iter().zip(P.iter().zip(T.iter())) }.take(n).enumerate().map(|(k, (m, (p, t)))| { let mut s = format!("#{p}.{t}.{k}"); for x in m.iter().take_while(|x| **x != 0) { s.push('\t'); s.push_str(names.entry(*x).or_insert_with(|| name(*x))); } s.push('\n'); s }).collect();
        let _ = std::fs::write(f, o);
    }
    for (what, m) in [("innermost", own), ("there", all)] {
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        println!("java, {what}, of {n}:\n{}", v.iter().take(top).map(|(m, k)| format!("  {:5.1}% {}", *k as f64 * 100. / n.max(1) as f64, name(*m))).collect::<Vec<_>>().join("\n"));
    }
}
