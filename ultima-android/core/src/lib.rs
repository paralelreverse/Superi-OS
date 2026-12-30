#![allow(clippy::all, invalid_reference_casting)]
// for host/src/unix/code.rs, which the tests use
#[cfg(test)]
extern crate self as tinydroid_core;
/// A log that cannot be written (the disk is full, whoever read it is gone) is no reason to end: those of the standard library panic then.
macro_rules! eprintln { ($($a:tt)*) => {{ use std::io::Write as _; let _ = writeln!(std::io::stderr(), $($a)*); }} }
macro_rules! println { ($($a:tt)*) => {{ use std::io::Write as _; let _ = writeln!(std::io::stdout(), $($a)*); }} }
pub mod a64;
pub mod adb;
pub mod answers;
pub mod mem;
pub mod moves;
pub mod casing;
pub mod certs;
pub mod class;
pub mod crypto;
pub mod dex;
#[cfg(target_arch = "x86_64")]
pub mod dj;
pub mod fw;
pub mod gfx;
pub mod ghost;
#[cfg(target_arch = "x86_64")]
pub mod hands;
#[cfg(not(target_arch = "x86_64"))]
#[path = "onehand.rs"]
pub mod hands;
pub mod facts;
pub mod fiber;
pub mod front;
pub mod gl;
pub mod h264;
pub mod h265;
pub mod video;
pub mod heap;
pub mod inflate;
pub mod layouts;
pub mod interp;
pub mod lang;
pub mod loader;
pub mod machine;
pub mod natives;
pub mod near;
pub mod osconst;
#[cfg(feature = "trace")]
pub mod owners;
pub mod pack;
pub mod pty;
pub mod regex;
pub mod regmap;
pub mod robot;
pub mod runtime;
pub mod sound;
pub mod seeds;
pub mod visits;
pub mod steps;
#[cfg(any(test, feature = "trace"))]
pub mod strict;
pub mod uchar;
pub mod vfs;
pub mod vm;
pub mod watch;
pub mod links;
pub mod zip;
pub mod zone;
use class::*;
use heap::*;
use vm::*;

/// Everything above the bare virtual machine.
#[derive(Default)]
pub struct Ext {
    pub annots: Map<u64, u32>,
    pub proxies: Map<ClassId, u32>,
    pub nmem: Map<u64, usize>,
    pub files: vfs::Files,
    /// The language of the device as ICU names it (natives/world.rs)
    pub lang: String,
    pub app_uid: u32,
    /// Objects with a finalizer that could not be put into the list yet (natives/lang.rs)
    pub unlisted: Vec<u32>,
    pub boot_jars: Vec<String>,
    pub fw: fw::Fw,
    pub native: Box<a64::proc::Proc>,
    /// There while ADB is on
    pub adb: Option<Box<adb::Side>>,
}
impl Ext {
    pub fn uid(&self) -> u32 { if self.app_uid == 0 { 1000 } else { self.app_uid } }
}
/// Native object owned by a Java peer through a long.
pub fn handle<T>(v: T) -> u64 { Box::into_raw(Box::new(v)) as u64 }
/// And the end of it. 0 is what a peer has whose constructor threw: its finalizer comes all the same.
pub fn free<T>(p: i64) { if p != 0 { unsafe { drop(Box::from_raw(p as usize as *mut T)) } } }
thread_local! { static ENDS: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(vec![]) }; }
/// The address of a function of ours that Java may call with a number (`free_native`): others are looked for in the app's own libraries.
fn end(f: fn(u64)) -> u64 {
    let f = f as usize as u64;
    ENDS.with(|e| { let mut e = e.borrow_mut(); if !e.contains(&f) { e.push(f); } });
    f
}
/// Address of a function that frees such an object.
pub fn finalizer<T>() -> u64 { fn d<T>(p: u64) { free::<T>(p as i64) } end(d::<T>) }
/// A number for Java that stands for something that is shared. As long as anybody has a part in it nothing else gets the same number: a Paint
/// takes the number of its shader for the shader, and would not notice another one.
pub fn shared<T>(v: std::rc::Rc<T>) -> u64 { std::rc::Rc::into_raw(v) as u64 }
/// A part in what such a number stands for
pub fn part<T>(h: i64) -> Option<std::rc::Rc<T>> { if h == 0 { return None; } let p = h as usize as *const T; unsafe { std::rc::Rc::increment_strong_count(p); Some(std::rc::Rc::from_raw(p)) } }
/// Address of a function that gives up the part that the number has.
pub fn unshare<T>() -> u64 { fn d<T>(p: u64) { unsafe { drop(std::rc::Rc::from_raw(p as usize as *const T)) } } end(d::<T>) }
pub fn ext_roots(vm: &mut Vm, full: bool, f: &mut dyn FnMut(&mut Ref)) {
    let p = vm.proc();
    for (i, c) in p.ctx.iter_mut() {
        // as with the frames: who did not run has nothing new
        if !full && vm.threads.get(*i as usize).map_or(false, |t| t.as_ref().map_or(false, |t| !t.fresh)) { continue; }
        for r in c.locals.iter_mut() { if *r != 0 { f(r); } }
        for l in c.late.iter_mut() { f(&mut l.array); }
        if c.exc != 0 { f(&mut c.exc); }
        if let Some(t) = &mut c.trap { trap_roots(vm, t, f); }
    }
}
/// What a function has answered while its thread went on for somebody else (`proc::nudge`): it waits there for that thread's own turn, and a call into Java has
/// no frame yet.
fn trap_roots(vm: &Vm, t: &mut vm::Trap, f: &mut dyn FnMut(&mut Ref)) {
    match t {
        vm::Trap::Throw(e) => f(e),
        vm::Trap::Call(c) => {
            let mut i = 0;
            if vm.mth(c.m).access() & class::ACC_STATIC == 0 { f(&mut c.args[0]); i = 1; }
            for &k in &vm.mshorty(c.m)[1..] { if k == b'L' { f(&mut c.args[i]); } i += if matches!(k, b'J' | b'D') { 2 } else { 1 }; }
            for (i, r) in c.st.iter_mut().enumerate().take(32) { if c.refs >> i & 1 != 0 { f(r); } }
        }
        _ => {}
    }
}
pub fn register_ext(n: &mut Nats) { loader::register(n); fw::register(n); }
pub fn jni_call(vm: &mut Vm, m: MethodId, a: A) -> Option<NRes> { a64::jni::call_native(vm, m, a) }
pub fn load_library(vm: &mut Vm, f: &str, l: u32, _lo: Ref) -> NRes { a64::jni::load(vm, f, l) }
/// What a NativeAllocationRegistry does at the end: with a function of ours, or one of the app's own library.
pub fn free_native(vm: &mut Vm, f: u64, p: u64) -> NRes {
    if f == 0 || p == 0 { return Ok(0); }
    if !ENDS.with(|e| e.borrow().contains(&f)) { return a64::proc::call(vm, f, &[p], |_, _, _| Ok(0), &[]); }
    let f: fn(u64) = unsafe { std::mem::transmute(f as usize) };
    f(p);
    Ok(0)
}
pub fn nalloc(vm: &mut Vm, n: usize) -> u64 {
    let v = vec![0u64; (n + 7) / 8 + 1].into_boxed_slice();
    let p = Box::into_raw(v) as *mut u64 as u64;
    vm.ext.nmem.insert(p, (n + 7) / 8 + 1);
    p
}
pub fn nfree(vm: &mut Vm, p: u64) {
    if let Some(n) = vm.ext.nmem.remove(&p) { unsafe { drop(Box::from_raw(std::slice::from_raw_parts_mut(p as usize as *mut u64, n))) } }
}
