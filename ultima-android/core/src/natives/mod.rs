//! Native methods, written against the same leaf-function interface.
pub mod bn;
pub mod bundle;
pub mod charset;
pub mod dates;
pub mod dump;
pub mod expat;
pub mod icu;
pub mod io;
pub mod lang;
pub mod mh;
pub mod names;
pub mod nio;
pub mod reflect;
pub mod sqlite;
pub mod ssl;
pub mod unsafe_;
pub mod world;
use crate::class::*;
use crate::vm::*;

pub fn register(n: &mut Nats) {
    lang::register(n);
    dump::register(n);
    reflect::register(n);
    unsafe_::register(n);
    mh::register(n);
    io::register(n);
    io::register_nio(n);
    nio::register(n);
    icu::register(n);
    names::register(n);
    world::register(n);
    ssl::register(n);
    sqlite::register(n);
    bn::register(n);
    expat::register(n);
    crate::adb::exec::register(n);
    crate::register_ext(n);
}

/// A native method nobody has written yet: remember it, answer with zero.
pub fn missing(vm: &mut Vm, m: MethodId, a: A) -> NRes {
    let x = vm.mth(m);
    if vm.cls(x.class).loader() != 0 {
        // an app's JNI method
        if let Some(r) = crate::jni_call(vm, m, a) { return r; }
        let s = format!("No implementation found for {}", vm.mpretty(m));
        return Err(Trap::New("Ljava/lang/UnsatisfiedLinkError;", s));
    }
    if vm.cls(x.class).desc() == ssl::CLASS.as_bytes() { return ssl::library(vm, m, a); }
    if let Some(r) = crate::fw::gl::library(vm, m, a) { return r; }
    let s = vm.mpretty(m);
    let n = vm.missing.entry(s.clone()).or_insert(0);
    *n += 1;
    if *n == 1 { vm.log(5, "missing", &s); }
    Ok(0)
}
