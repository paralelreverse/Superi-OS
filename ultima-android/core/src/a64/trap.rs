//! Faults that are nobody's. Native code of an app may touch memory that is not there or jump to
//! where nothing is; that has to stop the code, not this process. Whoever runs such code does it
//! inside of `guard`. The host's fault handler first asks everybody who may bring the page
//! (ghost.rs, cold.rs), then `fault`, which changes the registers so that the handler returns to
//! the place where `guard` was called.
//!
//! Only frames of the interpreter and of simple functions lie in between, which own nothing.
use crate::vm::{NRes, NativeFn, Trap, Vm, A};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Registers at the place of a fault, those for numbers in the order that the processor gives them.
#[cfg(target_arch = "x86_64")]
pub struct Regs { pub gp: [u64; 16], pub ip: u64, pub flags: u64, pub xmm: *const [u64; 2] }
#[cfg(target_arch = "x86_64")]
use super::jit::{me, HANDS};
#[cfg(not(target_arch = "x86_64"))]
const HANDS: usize = 1;
#[cfg(not(target_arch = "x86_64"))]
fn me() -> usize { 0 }
/// A place of its own for each thread that runs native code: its number as a hand. Tests run side by side, each one with a first hand of its own.
#[cfg(not(test))]
pub(super) const PLACES: usize = HANDS;
#[cfg(not(test))]
#[inline(always)]
pub(super) fn mine() -> usize { me() }
#[cfg(test)]
pub(super) const PLACES: usize = 512;
#[cfg(test)]
pub(super) fn mine() -> usize { static NEXT: AtomicU64 = AtomicU64::new(0); thread_local! { static ME: usize = NEXT.fetch_add(1, Relaxed) as usize % PLACES; } ME.with(|m| *m) }
/// The address of the last fault that somebody took, for each thread that runs native code
static AT: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
/// Where the stack of the innermost `guard` is; 0 without one
#[allow(dead_code)]
static LAND: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
pub fn address() -> u64 { AT[mine()].load(Relaxed) }

#[cfg(target_arch = "x86_64")]
const FELL: u64 = 0x6661_6c6c_656e_2121;
#[cfg(target_arch = "x86_64")]
extern "sysv64" { fn tinydroid_guard(f: extern "sysv64" fn(u64, u64) -> u64, a: u64, b: u64, save: *const AtomicU64) -> u64; fn tinydroid_guard1(f: extern "C" fn(u64) -> u64, a: u64, b: u64, save: *const AtomicU64) -> u64; fn tinydroid_land(); }
// Windows asks the frames on a stack one after the other, the innermost first. Whoever runs inside of a guard, the driver of a graphics card, say, has had his chance
// to help himself when it comes to this one (`tinydroid_fell` in the host's win/code.rs). For that it has to know what lies on the stack here.
#[cfg(all(target_arch = "x86_64", windows))]
core::arch::global_asm!(
    ".globl tinydroid_guard", ".def tinydroid_guard", ".scl 2", ".type 32", ".endef", ".seh_proc tinydroid_guard", "tinydroid_guard:",
    "push rbp", ".seh_pushreg rbp", "push rbx", ".seh_pushreg rbx", "push r12", ".seh_pushreg r12", "push r13", ".seh_pushreg r13",
    "push r14", ".seh_pushreg r14", "push r15", ".seh_pushreg r15", "push rcx", ".seh_stackalloc 8",
    ".seh_handler tinydroid_fell, @except", ".seh_endprologue",
    // (the nop: a way back that lies at `tinydroid_land` would count as part of the end)
    "mov [rcx], rsp", "mov rax, rdi", "mov rdi, rsi", "mov rsi, rdx", "call rax", "nop",
    ".globl tinydroid_land", "tinydroid_land:",
    "pop rcx", "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp", "ret",
    ".seh_endproc",
);
#[cfg(all(target_arch = "x86_64", not(windows)))]
core::arch::global_asm!(
    ".globl tinydroid_guard", "tinydroid_guard:",
    "push rbp", "push rbx", "push r12", "push r13", "push r14", "push r15", "push rcx",
    "mov [rcx], rsp", "mov rax, rdi", "mov rdi, rsi", "mov rsi, rdx", "call rax",
    ".globl tinydroid_land", "tinydroid_land:",
    "pop rcx", "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp", "ret",
);
// The same for a function of the system's own kind with one argument: where the kinds differ, nobody has to save ten registers for numbers once more
#[cfg(all(target_arch = "x86_64", not(windows)))]
core::arch::global_asm!(".globl tinydroid_guard1", "tinydroid_guard1:", "jmp tinydroid_guard");
#[cfg(all(target_arch = "x86_64", windows))]
core::arch::global_asm!(
    ".globl tinydroid_guard1", ".def tinydroid_guard1", ".scl 2", ".type 32", ".endef", ".seh_proc tinydroid_guard1", "tinydroid_guard1:",
    "push rbp", ".seh_pushreg rbp", "push rbx", ".seh_pushreg rbx", "push r12", ".seh_pushreg r12", "push r13", ".seh_pushreg r13",
    "push r14", ".seh_pushreg r14", "push r15", ".seh_pushreg r15", "push rcx", ".seh_stackalloc 8", "mov [rcx], rsp", "sub rsp, 32", ".seh_stackalloc 32",
    ".seh_handler tinydroid_fell, @except", ".seh_endprologue",
    // (whoever falls comes back at `tinydroid_land`, where the 32 bytes are not on the stack any more)
    "mov rcx, rsi", "call rdi", "nop",
    "add rsp, 32", "pop rcx", "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp", "ret",
    ".seh_endproc",
);
/// f(a, b), or None if that touched memory that is not there: then `address` says which.
#[cfg(target_arch = "x86_64")]
pub fn guard(f: extern "sysv64" fn(u64, u64) -> u64, a: u64, b: u64) -> Option<u64> {
    let land = &LAND[mine()];
    let old = land.load(Relaxed);
    let r = unsafe { tinydroid_guard(f, a, b, land) };
    land.store(old, Relaxed);
    if r == FELL { None } else { Some(r) }
}

// ---- panics ----
// A place in a list that does not exist, a number that does not fit: `catch` and `method` stop that, too, where the program was built to unwind. It
// happens inside of the function that they call, because nothing unwinds through code that has no tables for it.
/// What the panic said that was stopped last
static SAID: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// How many wait for a panic, for each thread that runs native code
static HELD: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
/// The first question of whoever is told about a panic: does somebody wait for one of this thread? If not it has to end the program: a thread that ends
/// alone leaves a device that stands still.
pub fn heard(i: &dyn std::fmt::Display) -> bool {
    if !cfg!(panic = "unwind") || HELD[mine()].load(Relaxed) == 0 && !TRIED.with(|t| t.get()) { return false; }
    *SAID.lock().unwrap_or_else(|e| e.into_inner()) = i.to_string().replace("panicked at", "panic at").replace('\n', " ");
    true
}
/// What a panic said that made `catch` or `method` answer None; empty: it was a fault
pub fn said() -> String { std::mem::take(&mut SAID.lock().unwrap_or_else(|e| e.into_inner())) }
thread_local! { static TRIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// The same for a thread that helps, whichever it is: it runs no native code and has no number in the lists above, or shares one with the first thread. None: a panic
pub fn tried<T>(f: impl FnOnce() -> T) -> Option<T> {
    let old = TRIED.with(|t| t.replace(true));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    TRIED.with(|t| t.set(old));
    r.ok()
}
#[inline(always)]
fn held<T>(_k: usize, f: impl FnOnce() -> T) -> Option<T> {
    #[cfg(not(panic = "unwind"))]
    return Some(f());
    #[cfg(panic = "unwind")]
    {
        let h = &HELD[_k];
        let old = h.load(Relaxed);
        h.store(old + 1, Relaxed);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        h.store(old, Relaxed);
        r.ok()
    }
}

/// Any function in a guard. What it owns when it falls is lost.
#[cfg(target_arch = "x86_64")]
pub fn catch<T>(f: impl FnOnce() -> T) -> Option<T> {
    #[repr(C)]
    struct D<F, T>(Option<F>, Option<T>, usize);
    // a function of this kind that calls nothing may use memory below its stack, which Windows overwrites with every fault that somebody helps with
    #[inline(never)]
    fn call<T, F: FnOnce() -> T>(f: F, k: usize) -> Option<T> { held(k, f) }
    extern "sysv64" fn go<T, F: FnOnce() -> T>(d: u64, _: u64) -> u64 { let d = unsafe { &mut *(d as *mut D<F, T>) }; let f = d.0.take().unwrap(); d.1 = call(f, d.2); 0 }
    let k = mine();
    let mut d = D(Some(f), None, k);
    fn of<T, F: FnOnce() -> T>(_: &D<F, T>) -> extern "sysv64" fn(u64, u64) -> u64 { go::<T, F> }
    let old = HELD[k].load(Relaxed);
    let r = guard(of(&d), &mut d as *mut _ as u64, 0);
    // a fault goes past those who count
    HELD[k].store(old, Relaxed);
    r?;
    d.1
}
/// The same for a method that Java calls, thousands of times for each picture. None: it fell.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn method(f: NativeFn, vm: &mut Vm, a: A) -> Option<NRes> {
    struct D(NativeFn, *mut Vm, A, usize, u64, Option<Trap>);
    extern "C" fn go(d: u64) -> u64 { let d = unsafe { &mut *(d as *mut D) }; match held(d.3, || (d.0)(unsafe { &mut *d.1 }, d.2)) { Some(Ok(v)) => { d.4 = v; 0 } Some(Err(e)) => { d.5 = Some(e); 1 } None => FELL } }
    let k = mine();
    let mut d = D(f, vm, a, k, 0, None);
    let (land, h) = (&LAND[k], &HELD[k]);
    let (old, n) = (land.load(Relaxed), h.load(Relaxed));
    let r = unsafe { tinydroid_guard1(go, &mut d as *mut D as u64, 0, land) };
    land.store(old, Relaxed);
    match r { 0 => Some(Ok(d.4)), 1 => Some(Err(d.5.take().unwrap())), _ => { h.store(n, Relaxed); None } }
}
#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
pub fn method(f: NativeFn, vm: &mut Vm, a: A) -> Option<NRes> { Some(f(vm, a)) }
#[cfg(not(target_arch = "x86_64"))]
pub fn catch<T>(f: impl FnOnce() -> T) -> Option<T> { Some(f()) }

/// Nobody could help with a fault at `a`. True if the registers now lead to where somebody waits for it.
#[cfg(target_arch = "x86_64")]
pub fn fault(r: &mut Regs, a: u64) -> bool {
    let me = mine();
    if super::jit::fault(r) { AT[me].store(a, Relaxed); return true; }
    let l = LAND[me].load(Relaxed);
    // another thread has another stack
    if l == 0 || l.wrapping_sub(r.gp[4]) > 64 << 20 { return false; }
    AT[me].store(a, Relaxed);
    r.gp[4] = l;
    r.gp[0] = FELL;
    r.ip = tinydroid_land as usize as u64;
    r.flags &= !0x400;
    true
}

/// Can these four bytes be read?
pub fn word(p: u64) -> Option<u32> {
    if p & 3 != 0 || p.wrapping_sub(0x1000) >= (1 << 47) - 0x1000 { return None; }
    catch(|| unsafe { (p as usize as *const u32).read_volatile() })
}
