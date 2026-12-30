// Some texts follow Android (Apache-2.0), see NOTICE
//! The Java Native Interface. References are table indexes, so the collector
//! may move objects under running native code.
use super::hle::*;
use super::proc::*;
use crate::class::*;
use crate::heap::*;
use crate::vm::*;

const LOCAL: u64 = 1;
const GLOBAL: u64 = 2;
const WEAK: u64 = 3;
fn r32(p: u64) -> u32 { unsafe { (p as usize as *const u32).read_unaligned() } }
fn w32(p: u64, v: u32) { unsafe { (p as usize as *mut u32).write_unaligned(v) } }
fn r64(p: u64) -> u64 { unsafe { (p as usize as *const u64).read_unaligned() } }
fn w64(p: u64, v: u64) { unsafe { (p as usize as *mut u64).write_unaligned(v) } }

pub fn local(c: &mut Ctx, r: Ref) -> u64 { if r == 0 { return 0; } c.locals.push(r); (c.locals.len() as u64 - 1) << 3 | LOCAL }
pub fn global(vm: &mut Vm, r: Ref) -> u64 { if r == 0 { return 0; } held(vm, r, GLOBAL) }
/// A handle knows which owner of its place it belongs to: one that was given back stands for nothing, whoever has the place now.
fn held(vm: &mut Vm, r: Ref, kind: u64) -> u64 { let g = vm.global(r); (vm.serials[g as usize] as u64) << 35 | (g as u64) << 3 | kind }
/// The place of such a handle; 0, where there is never anything, if it is not valid any more
fn place(vm: &Vm, h: u64) -> usize { let i = (h >> 3) as u32 as usize; if vm.serials.get(i).is_some_and(|s| *s as u64 == h >> 35) { i } else { 0 } }
/// Android too writes a line and goes on when an app gives something back twice.
fn give_back(vm: &mut Vm, h: u64, kind: u64) -> NRes {
    if h == 0 { return Ok(0); }
    let i = if h & 7 == kind { place(vm, h) } else { 0 };
    if i == 0 || vm.globals[i] == 0 { vm.log(5, "jni", &format!("a reference is given back that is none: {h:#x}")); return Ok(0); }
    vm.drop_global(i as u32);
    Ok(0)
}
pub fn deref(vm: &Vm, c: &Ctx, h: u64) -> Ref {
    let i = (h >> 3) as usize;
    match h & 7 { LOCAL => c.locals.get(i).copied().unwrap_or(0), GLOBAL => vm.globals[place(vm, h)], WEAK => { let w = vm.globals[place(vm, h)]; if w == 0 { 0 } else { vm.heap.r32(w, vm.heap.referent_off) } } _ => 0 }
}
/// Method and field ids point at a small record, in case somebody looks inside.
fn mid(vm: &mut Vm, m: MethodId) -> u64 { let p = vm.proc(); if let Some(a) = p.mids.get(&m) { return *a; } let a = g_alloc(48, 16); unsafe { std::ptr::write_bytes(a as usize as *mut u8, 0, 48); } let x = vm.mth(m); w32(a, 0); w32(a + 4, x.access()); w32(a + 12, x.didx as u32); w32(a + 40, m); w32(a + 44, 0x4d49_4421); p.mids.insert(m, a); a }
fn mid_of(a: u64) -> Result<MethodId, Trap> { if a < 4096 || a & 15 != 0 || r32(a + 44) != 0x4d49_4421 { return Err(Trap::New("Ljava/lang/InternalError;", format!("JNI call with {a:#x}, which is no jmethodID"))); } Ok(r32(a + 40)) }

pub fn setup(vm: &mut Vm) {
    // the two function tables
    let t = g_alloc(8 * 240 + 64 + 32, 16);
    let st = vm.proc().stubs;
    let nul = id("<jni>").unwrap() as u64;
    for i in 0..240 { w64(t + i * 8, st + nul * 8); }
    for (i, n) in NAMES.iter().enumerate() { if let Some(k) = id(n) { w64(t + i as u64 * 8, st + k as u64 * 8); } }
    let j = t + 8 * 240;
    for (i, n) in ["", "", "", "DestroyJavaVM", "AttachCurrentThread", "DetachCurrentThread", "GetEnv", "AttachCurrentThreadAsDaemon"].iter().enumerate() { w64(j + i as u64 * 8, if n.is_empty() { 0 } else { st + id(n).unwrap() as u64 * 8 }); }
    // libraries that know ART look behind these two for its Thread and Runtime: let them find empty ones
    let e = g_alloc_zeroed(80 << 10);
    w64(e, t);
    w64(e + 8, e + 4096);
    w64(e + 16, e + 2048);
    w64(e + 2048, j);
    w64(e + 2056, e + 32768);
    let p = vm.proc();
    p.env = e;
    p.table = t;
    p.jvm = e + 2048;
}
/// The JNIEnv of a thread. Each has its own, as on a phone: a library may put a table of functions of its own into that of its thread, and what
/// this table needs is there for this thread only.
pub(super) fn env(vm: &mut Vm, c: &mut Ctx) -> u64 {
    if c.env == 0 {
        let first = c.tid == vm.main_tid;
        let p = vm.proc();
        c.env = if first { p.env } else if let Some(e) = p.envs.pop() { e } else {
            let e = g_alloc_zeroed(ENV);
            if e == 0 { return p.env; }
            w64(e, p.table);
            w64(e + 8, p.env + 4096);
            w64(e + 16, p.jvm);
            e
        };
    }
    c.env
}
/// What Android 11 has in there takes less than this.
const ENV: u64 = 256;
/// Native code of this thread has fallen: whoever put a table of his own there may be gone without having taken it away.
pub(super) fn env_plain(vm: &mut Vm, c: &Ctx) { if c.env != 0 { w64(c.env, vm.proc().table); } }
/// The thread is over. Its JNIEnv is for the next one: who still has a pointer to it finds the plain functions there, and not somebody else's memory.
pub(super) fn env_back(vm: &mut Vm, c: &Ctx) {
    let p = vm.proc();
    if c.env != 0 && c.env != p.env && c.of == 0 { w64(c.env, p.table); p.envs.push(c.env); }
}
const NAMES: [&str; 233] = ["", "", "", "", "GetVersion", "DefineClass", "FindClass", "FromReflectedMethod", "FromReflectedField", "ToReflectedMethod", "GetSuperclass", "IsAssignableFrom", "ToReflectedField", "Throw", "ThrowNew", "ExceptionOccurred", "ExceptionDescribe", "ExceptionClear", "FatalError", "PushLocalFrame", "PopLocalFrame", "NewGlobalRef", "DeleteGlobalRef", "DeleteLocalRef", "IsSameObject", "NewLocalRef", "EnsureLocalCapacity", "AllocObject", "NewObject", "NewObjectV", "NewObjectA", "GetObjectClass", "IsInstanceOf", "GetMethodID",
    "CallL", "CallLV", "CallLA", "CallZ", "CallZV", "CallZA", "CallB", "CallBV", "CallBA", "CallC", "CallCV", "CallCA", "CallS", "CallSV", "CallSA", "CallI", "CallIV", "CallIA", "CallJ", "CallJV", "CallJA", "CallF", "CallFV", "CallFA", "CallD", "CallDV", "CallDA", "CallV", "CallVV", "CallVA",
    "CallnL", "CallnLV", "CallnLA", "CallnZ", "CallnZV", "CallnZA", "CallnB", "CallnBV", "CallnBA", "CallnC", "CallnCV", "CallnCA", "CallnS", "CallnSV", "CallnSA", "CallnI", "CallnIV", "CallnIA", "CallnJ", "CallnJV", "CallnJA", "CallnF", "CallnFV", "CallnFA", "CallnD", "CallnDV", "CallnDA", "CallnV", "CallnVV", "CallnVA",
    "GetFieldID", "GetL", "GetZ", "GetB", "GetC", "GetS", "GetI", "GetJ", "GetF", "GetD", "SetL", "SetZ", "SetB", "SetC", "SetS", "SetI", "SetJ", "SetF", "SetD", "GetStaticMethodID",
    "CallsL", "CallsLV", "CallsLA", "CallsZ", "CallsZV", "CallsZA", "CallsB", "CallsBV", "CallsBA", "CallsC", "CallsCV", "CallsCA", "CallsS", "CallsSV", "CallsSA", "CallsI", "CallsIV", "CallsIA", "CallsJ", "CallsJV", "CallsJA", "CallsF", "CallsFV", "CallsFA", "CallsD", "CallsDV", "CallsDA", "CallsV", "CallsVV", "CallsVA",
    "GetStaticFieldID", "GetsL", "GetsZ", "GetsB", "GetsC", "GetsS", "GetsI", "GetsJ", "GetsF", "GetsD", "SetsL", "SetsZ", "SetsB", "SetsC", "SetsS", "SetsI", "SetsJ", "SetsF", "SetsD",
    "NewString", "GetStringLength", "GetStringChars", "ReleaseStringChars", "NewStringUTF", "GetStringUTFLength", "GetStringUTFChars", "ReleaseStringUTFChars", "GetArrayLength", "NewObjectArray", "GetObjectArrayElement", "SetObjectArrayElement", "NewArrZ", "NewArrB", "NewArrC", "NewArrS", "NewArrI", "NewArrJ", "NewArrF", "NewArrD",
    "GetElemsZ", "GetElemsB", "GetElemsC", "GetElemsS", "GetElemsI", "GetElemsJ", "GetElemsF", "GetElemsD", "RelElemsZ", "RelElemsB", "RelElemsC", "RelElemsS", "RelElemsI", "RelElemsJ", "RelElemsF", "RelElemsD", "GetRegZ", "GetRegB", "GetRegC", "GetRegS", "GetRegI", "GetRegJ", "GetRegF", "GetRegD", "SetRegZ", "SetRegB", "SetRegC", "SetRegS", "SetRegI", "SetRegJ", "SetRegF", "SetRegD",
    "RegisterNatives", "UnregisterNatives", "MonitorEnter", "MonitorExit", "GetJavaVM", "GetStringRegion", "GetStringUTFRegion", "GetPrimitiveArrayCritical", "ReleasePrimitiveArrayCritical", "GetStringCritical", "ReleaseStringCritical", "NewWeakGlobalRef", "DeleteWeakGlobalRef", "ExceptionCheck", "NewDirectByteBuffer", "GetDirectBufferAddress", "GetDirectBufferCapacity", "GetObjectRefType"];

fn cls(vm: &mut Vm, c: &Ctx, h: u64) -> Result<ClassId, Trap> { let r = deref(vm, c, h); if r == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", "jclass is null".into())); } if vm.heap.class_of(r) != vm.k.class { return Err(Trap::New("Ljava/lang/InternalError;", "an object that is no class was given as jclass".into())); } Ok(vm.class_from_mirror(r)) }
/// Raise a Java exception from inside a JNI function: native code goes on.
fn raise(_vm: &mut Vm, _c: &mut Ctx, cl: &'static str, msg: String) -> NRes {
    // the constructor runs like any call; its object becomes the pending exception
    Err(Trap::New(cl, msg))
}
/// Slots of a call, from varargs, a va_list or a jvalue array.
fn args(vm: &mut Vm, c: &mut Ctx, m: MethodId, mode: u8, at: usize) -> Vec<u32> {
    let sh = vm.mshorty(m);
    let mut v = Vec::with_capacity(sh.len() * 2);
    let mut push = |vm: &Vm, c: &Ctx, t: u8, x: u64, f: bool| match t { b'J' => { v.push(x as u32); v.push((x >> 32) as u32); } b'D' => { v.push(x as u32); v.push((x >> 32) as u32); } b'F' => v.push(if f { (f64::from_bits(x) as f32).to_bits() } else { x as u32 }), b'L' | b'[' => v.push(deref(vm, c, x)), b'Z' => v.push((x as u8 != 0) as u32), b'B' => v.push(x as i8 as i32 as u32), b'C' => v.push(x as u16 as u32), b'S' => v.push(x as i16 as i32 as u32), _ => v.push(x as u32) };
    if mode == 2 { let p = c.cpu.x[at]; for (i, t) in sh[1..].iter().enumerate() { push(vm, c, *t, r64(p + i as u64 * 8), false); } }
    else {
        let mut a = if mode == 0 { Va::regs(c, at) } else { Va::list(c.cpu.x[at]) };
        for t in &sh[1..] { let x = if matches!(*t, b'F' | b'D') { a.d().to_bits() } else { a.i() }; push(vm, c, *t, x, true); }
    }
    v
}
/// Continuation of every call into Java: st = [shorty character, object handed back].
fn returned(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
    let c = vm.ctx().unwrap();
    match r {
        Ok(v) => { let (v, d) = match st[0] as u8 { b'L' => (local(c, v as u32), 0), b'F' | b'D' => (v, v), b'N' => (local(c, st[1]), 0), b'V' => (0, 0), b'Z' => (v & 1, 0), b'I' | b'S' | b'B' => (v as i32 as i64 as u64, 0), _ => (v, 0) }; c.cpu.w(0, v); if matches!(st[0] as u8, b'F' | b'D') { c.cpu.v[0] = [d, 0]; } }
        Err(e) => { c.exc = e; c.cpu.w(0, 0); c.cpu.v[0] = [0, 0]; }
    }
    Ok(0)
}
fn invoke(m: MethodId, a: &[u32], t: u8, o: Ref) -> NRes { Err(Trap::call(m, a).then(returned, &[t as u32, o], 2).catching().retry()) }
/// A class of the system that is ready for use, and a new object of it for native code
pub(super) fn ready(vm: &mut Vm, class: &str) -> Result<ClassId, Trap> { let k = vm.boot(class); let t = vm.t(); vm.ensure_init(t, k)?; Ok(k) }
pub(super) fn make(vm: &mut Vm, k: ClassId, sig: &str, a: &[u32]) -> NRes { let o = vm.heap.new_obj(k); let m = vm.method(k, "<init>", sig); let mut v = vec![o]; v.extend(a); invoke(m, &v, b'N', o) }
fn call(vm: &mut Vm, c: &mut Ctx, t: u8, kind: u8, mode: u8) -> NRes {
    let (mp, at) = if kind == 1 { (c.cpu.x[3], 4) } else { (c.cpu.x[2], 3) };
    let m = mid_of(mp)?;
    if vm.trace & T_JNI != 0 { let s = vm.mpretty(m); vm.log(3, "jni", &format!("call {s}")); }
    if !c.late.is_empty() { settle(vm, c); }
    let mut a = args(vm, c, m, mode, at);
    if kind == 2 {
        let k = vm.mth(m).class;
        let th = vm.t();
        vm.ensure_init(th, k).map_err(|t| t)?;
        return invoke(m, &a, t, 0);
    }
    let o = deref(vm, c, c.cpu.x[1]);
    if o == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", format!("JNI call on null: {}", vm.mpretty(m)))); }
    a.insert(0, o);
    let m = if kind == 1 { m } else { let oc = vm.heap.class_of(o); vm.select(oc, m) };
    invoke(m, &a, t, 0)
}
/// The field that a jfieldID is, if it is one: all that is known about the field is in it
fn fid(vm: &Vm, x: u64) -> Option<Field> { let f = Field::of_raw(x); let d = (x != 0 && f.class() < vm.classes.len()).then(|| vm.cls(f.class()).dex())?; (d != NONE && f.didx() < vm.dex(d).n_fields).then_some(f) }
fn field(vm: &mut Vm, c: &mut Ctx, t: u8, set: bool, st: bool) -> NRes {
    let Some(f) = fid(vm, c.cpu.x[2]) else { return Err(Trap::New("Ljava/lang/InternalError;", format!("JNI access to {:#x}, which is no jfieldID", c.cpu.x[2]))) };
    let ty = f.ty();
    if set {
        let v = match t { b'L' => deref(vm, c, c.cpu.x[3]) as u64, b'F' => c.cpu.v[0][0] as u32 as u64, b'D' => c.cpu.v[0][0], b'Z' => (c.cpu.x[3] as u8 != 0) as u64, b'J' => c.cpu.x[3], b'B' => c.cpu.x[3] as i8 as i32 as u32 as u64, b'S' => c.cpu.x[3] as i16 as i32 as u32 as u64, b'C' => c.cpu.x[3] as u16 as u64, _ => c.cpu.x[3] as u32 as u64 };
        if st { vm.static_set(f, v); } else { let o = deref(vm, c, c.cpu.x[1]); if o == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", "JNI SetField on null".into())); } vm.store(o, f.off(), ty, v); }
        return Ok(0);
    }
    let v = if st { vm.static_get(f) } else { let o = deref(vm, c, c.cpu.x[1]); if o == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", "JNI GetField on null".into())); } vm.load(o, f.off(), ty) };
    if t == b'J' && !st && v != 0 && c.cpu.x[2] == vm.proc().path { crate::fw::graphics::path(v as i64).show(); }
    Ok(match t { b'L' => local(c, v as u32), b'F' | b'D' => { c.cpu.v[0] = [v, 0]; v } b'I' | b'B' | b'S' => v as i32 as i64 as u64, _ => v })
}
fn loader_here(vm: &mut Vm, c: &Ctx) -> u32 {
    // the loader of the innermost Java method that called native code
    for f in c.frames.iter().rev() { match &f.kind { FrameKind::Jni(_, m) => return vm.cls(vm.mth(*m).class).loader(), FrameKind::Host(_, st) => if st.len() > 1 && st[0] == 0x4c4f_4144 { return st[1] as u32; } } }
    0
}
fn member(vm: &mut Vm, c: &mut Ctx, st: bool, method: bool) -> NRes {
    let k = cls(vm, c, c.cpu.x[1])?;
    let (n, s) = unsafe { (cstr(c.cpu.x[2]), cstr(c.cpu.x[3])) };
    let th = vm.t();
    vm.ensure_init(th, k)?;
    if method {
        match vm.try_method(k, &n, &s) { Some(m) if (vm.mth(m).access() & ACC_STATIC != 0) == st => return Ok(mid(vm, m)), _ => {} }
        let e = format!("no {} method \"{}.{n}{s}\"", if st { "static" } else { "non-static" }, vm.cls(k).name());
        return raise(vm, c, "Ljava/lang/NoSuchMethodError;", e);
    }
    match vm.find_field(k, n.as_bytes(), Some(s.as_bytes())) { Some(f) if f.is_static() == st => { if n == "mNativePath" && vm.cls(k).desc() == b"Landroid/graphics/Path;" { vm.proc().path = f.raw(); } Ok(f.raw()) } _ => { let e = format!("no \"{s}\" field \"{n}\" in class \"{}\"", vm.cls(k).name()); raise(vm, c, "Ljava/lang/NoSuchFieldError;", e) } }
}
fn esz(t: u8) -> u32 { match t { b'Z' | b'B' => 0, b'C' | b'S' => 1, b'I' | b'F' => 2, _ => 3 } }
fn arr(vm: &Vm, c: &Ctx, i: usize) -> Result<Ref, Trap> { let r = deref(vm, c, c.cpu.x[i]); if r == 0 { Err(Trap::New("Ljava/lang/NullPointerException;", "JNI array is null".into())) } else { Ok(r) } }
fn alen(vm: &Vm, r: Ref) -> (u32, u32) { let k = vm.heap.class_of(r); let s = vm.heap.layouts[k as usize].shift as u32; (vm.heap.len(r), s) }
fn copy_out(vm: &mut Vm, c: &mut Ctx, copied: usize) -> NRes { let r = arr(vm, c, 1)?; let (n, s) = alen(vm, r); let b = (n as u64) << s; let p = g_alloc(b + 8, 16); unsafe { std::ptr::copy_nonoverlapping(vm.heap.ptr(r).add(8), p as usize as *mut u8, b as usize); } if c.cpu.x[copied] != 0 { unsafe { *(c.cpu.x[copied] as usize as *mut u8) = 1; } } Ok(p) }
fn copy_in(vm: &mut Vm, c: &mut Ctx) -> NRes { let r = arr(vm, c, 1)?; let (n, s) = alen(vm, r); let (p, mode) = (c.cpu.x[2], c.cpu.x[3] as u32); if mode != 2 { unsafe { std::ptr::copy_nonoverlapping(p as usize as *const u8, vm.heap.ptr(r).add(8), (n as usize) << s); } } if mode != 1 { g_free(p); } Ok(0) }
/// A small array that native code got with GetPrimitiveArrayCritical and has given back. In Android that is the array itself and no copy, and there are
/// libraries that write their answer into it after giving it back (xz-java in SDL ports). What they write until they return or call Java still arrives.
pub struct Late { pub array: Ref, at: u64, was: Box<[u8]> }
/// The largest array that is looked at again, and how many at a time
const LATE: (usize, usize) = (256, 4);
fn released(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let r = arr(vm, c, 1)?;
    let (n, s) = alen(vm, r);
    let (at, mode, b) = (c.cpu.x[2], c.cpu.x[3] as u32, (n as usize) << s);
    if mode != 0 || b == 0 || b > LATE.0 { return copy_in(vm, c); }
    let was: Box<[u8]> = unsafe { std::slice::from_raw_parts(at as usize as *const u8, b) }.into();
    unsafe { std::ptr::copy_nonoverlapping(was.as_ptr(), vm.heap.ptr(r).add(8), b); }
    if c.late.len() == LATE.1 { let l = c.late.remove(0); arrive(vm, l); }
    c.late.push(Late { array: r, at, was });
    Ok(0)
}
/// Only the bytes that changed: somebody else may have written the others meanwhile.
fn arrive(vm: &mut Vm, l: Late) {
    let now = unsafe { std::slice::from_raw_parts(l.at as usize as *const u8, l.was.len()) };
    let to = unsafe { vm.heap.ptr(l.array).add(8) };
    if *now != *l.was { for (i, (x, y)) in now.iter().zip(l.was.iter()).enumerate() { if x != y { unsafe { *to.add(i) = *x; } } } }
    g_free(l.at);
}
#[cold]
pub fn settle(vm: &mut Vm, c: &mut Ctx) { for l in std::mem::take(&mut c.late) { arrive(vm, l); } }
fn region(vm: &mut Vm, c: &mut Ctx, set: bool) -> NRes {
    let r = arr(vm, c, 1)?;
    let (n, s) = alen(vm, r);
    let (o, k, p) = (c.cpu.x[2] as i32, c.cpu.x[3] as i32, c.cpu.x[4]);
    if o < 0 || k < 0 || o as i64 + k as i64 > n as i64 { return raise(vm, c, "Ljava/lang/ArrayIndexOutOfBoundsException;", format!("offset={o} length={k} src.length={n}")); }
    unsafe { let q = vm.heap.ptr(r).add(8 + ((o as usize) << s)); let b = (k as usize) << s; if set { std::ptr::copy_nonoverlapping(p as usize as *const u8, q, b); } else { std::ptr::copy_nonoverlapping(q, p as usize as *mut u8, b); } }
    Ok(0)
}
/// Modified UTF-8 of a string.
fn mutf8(vm: &Vm, s: Ref) -> Vec<u8> {
    let mut o = vec![];
    for u in vm.str_to16(s) { let u = u as u32; if u != 0 && u < 0x80 { o.push(u as u8); } else if u < 0x800 { o.push(0xc0 | (u >> 6) as u8); o.push(0x80 | (u & 63) as u8); } else { o.push(0xe0 | (u >> 12) as u8); o.push(0x80 | (u >> 6 & 63) as u8); o.push(0x80 | (u & 63) as u8); } }
    o
}
fn env_out(vm: &mut Vm, c: &mut Ctx, p: u64) { let e = env(vm, c); if p != 0 { w64(p, e); } }

/// Give a thread made by native code its java.lang.Thread.
fn attach_java(vm: &mut Vm, c: &mut Ctx, daemon: bool) -> NRes {
    let t = vm.t();
    let out = c.cpu.x[1];
    if t.peer != 0 { env_out(vm, c, out); return Ok(0); }
    let a = c.cpu.x[2];
    env_out(vm, c, out);
    let name = if a != 0 && r64(a + 8) != 0 { unsafe { cstr(r64(a + 8)) } } else { String::new() };
    java_thread(vm, c, name, daemon, 0, |vm, _| { vm.ctx().unwrap().cpu.w(0, 0); Ok(0) })
}
/// For a function of ours on a thread of native code that needs Java: it goes on when the thread is one of Java's, too.
pub(super) fn with_java(vm: &mut Vm, c: &mut Ctx, what: u32, go: fn(&mut Vm, u32) -> NRes) -> NRes { java_thread(vm, c, String::new(), true, what, go) }
fn java_thread(vm: &mut Vm, c: &mut Ctx, name: String, daemon: bool, what: u32, go: fn(&mut Vm, u32) -> NRes) -> NRes {
    let name = if !name.is_empty() { name } else if c.name.is_empty() { format!("Thread-{}", c.tid) } else { c.name.clone() };
    let tc = vm.k.thread;
    let th = vm.heap.new_obj(tc);
    vm.thread(c.tid).peer = th;
    vm.heap.w64(th, vm.k.th_peer, c.tid as u64);
    let n = vm.str_new(&name);
    let g = vm.k.main_group;
    let m = vm.method(tc, "<init>", "(Ljava/lang/ThreadGroup;Ljava/lang/String;IZ)V");
    let (tid, go) = (c.tid, go as usize);
    Err(Trap::call(m, &[th, g, n, 5, daemon as u32]).then(|vm, st, r| { let p = vm.thread(st[0]).peer; vm.heap.w64(p, vm.k.th_peer, st[0] as u64); if let Err(e) = r { let s = vm.describe(e); vm.log(6, "jni", &format!("attach: {s}")); } let go: fn(&mut Vm, u32) -> NRes = unsafe { std::mem::transmute((st[2] as u64 | (st[3] as u64) << 32) as usize) }; go(vm, st[1]) }, &[tid, what, go as u32, (go as u64 >> 32) as u32], 0).catching().retry())
}

pub fn functions(r: &mut dyn Table) {
    macro_rules! x { ($c:ident, $i:expr) => { $c.cpu.x[$i] } }
    r.f("<jni>", |vm, c| { let w = locate(vm, c.cpu.x[30]); vm.log(6, "jni", &format!("unsupported JNI function called from {w}")); Ok(0) });
    r.f("DestroyJavaVM", |_, _| Ok(0));
    r.f("AttachCurrentThread", |vm, c| attach_java(vm, c, false));
    r.f("AttachCurrentThreadAsDaemon", |vm, c| attach_java(vm, c, true));
    r.f("DetachCurrentThread", |_, _| Ok(0));
    r.f("GetEnv", |vm, c| { if vm.t().peer == 0 { if x!(c, 1) != 0 { w64(x!(c, 1), 0); } return Ok(-2i64 as u64); } let p = x!(c, 1); env_out(vm, c, p); Ok(0) });
    r.f("GetVersion", |_, _| Ok(0x10006));
    r.f("GetJavaVM", |vm, c| { w64(x!(c, 1), vm.proc().jvm); Ok(0) });
    r.f("JNI_GetCreatedJavaVMs", |vm, c| {
        let (all, room, n) = (x!(c, 0), x!(c, 1) as i32, x!(c, 2));
        if all != 0 && room > 0 { w64(all, vm.proc().jvm); }
        if n != 0 { w32(n, 1); }
        Ok(0)
    });
    r.f("DefineClass", |vm, c| raise(vm, c, "Ljava/lang/UnsupportedOperationException;", "DefineClass".into()));
    r.f("FindClass", |vm, c| {
        let n = unsafe { cstr(x!(c, 1)) };
        let d = if n.starts_with('[') { n.clone() } else { format!("L{n};") };
        let mut l = loader_here(vm, c);
        if l == 0 { l = vm.ext.fw.app_loader; }
        c.again = true;
        // that does not run its static initialiser: asking for a member does
        let k = match vm.load_class(d.as_bytes(), l) { Ok(k) => k, Err(Trap::New("Ljava/lang/NoClassDefFoundError;", m)) => return raise(vm, c, "Ljava/lang/NoClassDefFoundError;", m), Err(t) => return Err(t) };
        c.again = false;
        let m = vm.mirror(k);
        Ok(local(c, m))
    });
    r.f("FromReflectedMethod", |vm, c| { let o = deref(vm, c, x!(c, 1)); let m = crate::natives::reflect::method_of(vm, o); Ok(mid(vm, m)) });
    r.f("FromReflectedField", |vm, c| { let o = deref(vm, c, x!(c, 1)); Ok(crate::natives::reflect::field_of(vm, o).raw()) });
    r.f("ToReflectedMethod", |vm, c| { let m = mid_of(x!(c, 2))?; let o = crate::natives::reflect::method_obj(vm, m); Ok(local(c, o)) });
    r.f("ToReflectedField", |vm, c| { let Some(f) = fid(vm, x!(c, 2)) else { return Ok(0) }; let o = crate::natives::reflect::field_obj(vm, f)?; Ok(local(c, o)) });
    r.f("GetSuperclass", |vm, c| { let k = cls(vm, c, x!(c, 1))?; let s = vm.cls(k).sup; if s == NONE || vm.cls(k).is_interface() { return Ok(0); } let m = vm.mirror(s); Ok(local(c, m)) });
    r.f("IsAssignableFrom", |vm, c| { let (a, b) = (cls(vm, c, x!(c, 1))?, cls(vm, c, x!(c, 2))?); Ok(vm.instance_of(a, b) as u64) });
    r.f("Throw", |vm, c| { c.exc = deref(vm, c, x!(c, 1)); Ok(0) });
    r.f("ThrowNew", |vm, c| {
        let k = cls(vm, c, x!(c, 1))?;
        let th = vm.t();
        vm.ensure_init(th, k)?;
        let s = if x!(c, 2) == 0 { 0 } else { let s = unsafe { cstr(x!(c, 2)) }; vm.str_new(&s) };
        let o = vm.heap.new_obj(k);
        let done: ContFn = |vm, st, r| { let c = vm.ctx().unwrap(); c.exc = match r { Ok(_) => st[0], Err(e) => e }; c.cpu.w(0, 0); Ok(0) };
        let t = match vm.find_method_sig(k, Vm::sig_of("<init>", "(Ljava/lang/String;)V")) { Some(m) => Trap::call(m, &[o, s]), None => { let m = vm.method(k, "<init>", "()V"); Trap::call(m, &[o]) } };
        Err(t.then(done, &[o], 1).catching().retry())
    });
    r.f("ExceptionOccurred", |_, c| { let e = c.exc; Ok(local(c, e)) });
    r.f("ExceptionCheck", |_, c| Ok((c.exc != 0) as u64));
    r.f("ExceptionClear", |_, c| { c.exc = 0; Ok(0) });
    // (Android writes it down and leaves it: whoever returns to Java afterwards throws it there)
    r.f("ExceptionDescribe", |vm, c| { if c.exc != 0 { let s = vm.describe(c.exc); vm.log(5, "jni", &s); } Ok(0) });
    r.f("FatalError", |vm, c| { let s = unsafe { cstr(x!(c, 1)) }; vm.log(7, "jni", &s); Err(Trap::New("Ljava/lang/InternalError;", format!("JNI FatalError: {s}"))) });
    r.f("PushLocalFrame", |_, c| { let n = c.locals.len() as u32; c.marks.push(n); Ok(0) });
    r.f("PopLocalFrame", |vm, c| { let r = deref(vm, c, x!(c, 1)); if let Some(n) = c.marks.pop() { c.locals.truncate(n as usize); } Ok(local(c, r)) });
    r.f("NewGlobalRef", |vm, c| { let r = deref(vm, c, x!(c, 1)); Ok(global(vm, r)) });
    r.f("DeleteGlobalRef", |vm, c| give_back(vm, x!(c, 1), GLOBAL));
    r.f("DeleteLocalRef", |_, c| { let h = x!(c, 1); let i = (h >> 3) as usize; if h & 7 == LOCAL && i < c.locals.len() { c.locals[i] = 0; let base = c.frames.last().map_or(1, |f| f.locals).max(c.marks.last().copied().unwrap_or(0) as usize); while c.locals.len() > base && *c.locals.last().unwrap() == 0 { c.locals.pop(); } } Ok(0) });
    r.f("IsSameObject", |vm, c| Ok((deref(vm, c, x!(c, 1)) == deref(vm, c, x!(c, 2))) as u64));
    r.f("NewLocalRef", |vm, c| { let r = deref(vm, c, x!(c, 1)); Ok(local(c, r)) });
    r.f("EnsureLocalCapacity", |_, _| Ok(0));
    r.f("NewWeakGlobalRef", |vm, c| {
        let r = deref(vm, c, x!(c, 1));
        if r == 0 { return Ok(0); }
        let k = vm.boot("Ljava/lang/ref/WeakReference;");
        let w = vm.heap.new_obj(k);
        let m = vm.method(k, "<init>", "(Ljava/lang/Object;)V");
        Err(Trap::call(m, &[w, r]).then(|vm, st, _| { let c = vm.ctx().unwrap(); let g = held(vm, st[0], WEAK); c.cpu.w(0, g); Ok(0) }, &[w], 1).catching().retry())
    });
    r.f("DeleteWeakGlobalRef", |vm, c| give_back(vm, x!(c, 1), WEAK));
    r.f("GetObjectRefType", |vm, c| Ok(if deref(vm, c, x!(c, 1)) == 0 { 0 } else { x!(c, 1) & 7 }));
    r.f("AllocObject", |vm, c| { let k = cls(vm, c, x!(c, 1))?; let th = vm.t(); vm.ensure_init(th, k)?; let o = vm.heap.new_obj(k); Ok(local(c, o)) });
    fn new_object(vm: &mut Vm, c: &mut Ctx, mode: u8) -> NRes {
        let k = cls(vm, c, c.cpu.x[1])?;
        let th = vm.t();
        vm.ensure_init(th, k)?;
        let m = mid_of(c.cpu.x[2])?;
        let mut a = args(vm, c, m, mode, 3);
        if k == vm.k.string {
            // strings come out of the factory
            let m = crate::natives::lang::string_factory(vm, m);
            return invoke(m, &a, b'L', 0);
        }
        let o = vm.heap.new_obj(k);
        a.insert(0, o);
        invoke(m, &a, b'N', o)
    }
    r.f("NewObject", |vm, c| new_object(vm, c, 0));
    r.f("NewObjectV", |vm, c| new_object(vm, c, 1));
    r.f("NewObjectA", |vm, c| new_object(vm, c, 2));
    r.f("GetObjectClass", |vm, c| { let o = deref(vm, c, x!(c, 1)); if o == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", "GetObjectClass(null)".into())); } let k = vm.heap.class_of(o); let m = vm.mirror(k); Ok(local(c, m)) });
    r.f("IsInstanceOf", |vm, c| { let o = deref(vm, c, x!(c, 1)); if o == 0 { return Ok(1); } let k = cls(vm, c, x!(c, 2))?; let oc = vm.heap.class_of(o); Ok(vm.instance_of(oc, k) as u64) });
    r.f("GetMethodID", |vm, c| member(vm, c, false, true));
    r.f("GetStaticMethodID", |vm, c| member(vm, c, true, true));
    r.f("GetFieldID", |vm, c| member(vm, c, false, false));
    r.f("GetStaticFieldID", |vm, c| member(vm, c, true, false));
    macro_rules! calls { ($($t:literal $a:literal $b:literal $c:literal $d:literal $e:literal $f:literal $g:literal $h:literal $i:literal)*) => { $(
        r.f($a, |vm, c| call(vm, c, $t, 0, 0)); r.f($b, |vm, c| call(vm, c, $t, 0, 1)); r.f($c, |vm, c| call(vm, c, $t, 0, 2));
        r.f($d, |vm, c| call(vm, c, $t, 1, 0)); r.f($e, |vm, c| call(vm, c, $t, 1, 1)); r.f($f, |vm, c| call(vm, c, $t, 1, 2));
        r.f($g, |vm, c| call(vm, c, $t, 2, 0)); r.f($h, |vm, c| call(vm, c, $t, 2, 1)); r.f($i, |vm, c| call(vm, c, $t, 2, 2)); )* } }
    calls! {
        b'L' "CallL" "CallLV" "CallLA" "CallnL" "CallnLV" "CallnLA" "CallsL" "CallsLV" "CallsLA"
        b'Z' "CallZ" "CallZV" "CallZA" "CallnZ" "CallnZV" "CallnZA" "CallsZ" "CallsZV" "CallsZA"
        b'B' "CallB" "CallBV" "CallBA" "CallnB" "CallnBV" "CallnBA" "CallsB" "CallsBV" "CallsBA"
        b'C' "CallC" "CallCV" "CallCA" "CallnC" "CallnCV" "CallnCA" "CallsC" "CallsCV" "CallsCA"
        b'S' "CallS" "CallSV" "CallSA" "CallnS" "CallnSV" "CallnSA" "CallsS" "CallsSV" "CallsSA"
        b'I' "CallI" "CallIV" "CallIA" "CallnI" "CallnIV" "CallnIA" "CallsI" "CallsIV" "CallsIA"
        b'J' "CallJ" "CallJV" "CallJA" "CallnJ" "CallnJV" "CallnJA" "CallsJ" "CallsJV" "CallsJA"
        b'F' "CallF" "CallFV" "CallFA" "CallnF" "CallnFV" "CallnFA" "CallsF" "CallsFV" "CallsFA"
        b'D' "CallD" "CallDV" "CallDA" "CallnD" "CallnDV" "CallnDA" "CallsD" "CallsDV" "CallsDA"
        b'V' "CallV" "CallVV" "CallVA" "CallnV" "CallnVV" "CallnVA" "CallsV" "CallsVV" "CallsVA"
    }
    macro_rules! fields { ($($t:literal $a:literal $b:literal $c:literal $d:literal $n:literal $ge:literal $re:literal $gr:literal $sr:literal)*) => { $(
        r.f($a, |vm, c| field(vm, c, $t, false, false)); r.f($b, |vm, c| field(vm, c, $t, true, false)); r.f($c, |vm, c| field(vm, c, $t, false, true)); r.f($d, |vm, c| field(vm, c, $t, true, true));
        if $t != b'L' {
            r.f($n, |vm, c| { let n = c.cpu.x[1] as i32; if n < 0 { return raise(vm, c, "Ljava/lang/NegativeArraySizeException;", n.to_string()); } let _ = esz($t); let e = vm.k.prims[Vm::prim_index($t)]; let k = vm.array_of(e); let o = vm.new_array(k, n as u32)?; Ok(local(c, o)) });
            r.f($ge, |vm, c| copy_out(vm, c, 2)); r.f($re, |vm, c| copy_in(vm, c)); r.f($gr, |vm, c| region(vm, c, false)); r.f($sr, |vm, c| region(vm, c, true));
        } )* } }
    fields! {
        b'L' "GetL" "SetL" "GetsL" "SetsL" "" "" "" "" ""
        b'Z' "GetZ" "SetZ" "GetsZ" "SetsZ" "NewArrZ" "GetElemsZ" "RelElemsZ" "GetRegZ" "SetRegZ"
        b'B' "GetB" "SetB" "GetsB" "SetsB" "NewArrB" "GetElemsB" "RelElemsB" "GetRegB" "SetRegB"
        b'C' "GetC" "SetC" "GetsC" "SetsC" "NewArrC" "GetElemsC" "RelElemsC" "GetRegC" "SetRegC"
        b'S' "GetS" "SetS" "GetsS" "SetsS" "NewArrS" "GetElemsS" "RelElemsS" "GetRegS" "SetRegS"
        b'I' "GetI" "SetI" "GetsI" "SetsI" "NewArrI" "GetElemsI" "RelElemsI" "GetRegI" "SetRegI"
        b'J' "GetJ" "SetJ" "GetsJ" "SetsJ" "NewArrJ" "GetElemsJ" "RelElemsJ" "GetRegJ" "SetRegJ"
        b'F' "GetF" "SetF" "GetsF" "SetsF" "NewArrF" "GetElemsF" "RelElemsF" "GetRegF" "SetRegF"
        b'D' "GetD" "SetD" "GetsD" "SetsD" "NewArrD" "GetElemsD" "RelElemsD" "GetRegD" "SetRegD"
    }
    r.f("GetPrimitiveArrayCritical", |vm, c| { settle(vm, c); copy_out(vm, c, 2) });
    r.f("ReleasePrimitiveArrayCritical", released);
    r.f("GetArrayLength", |vm, c| { let a = arr(vm, c, 1)?; Ok(vm.heap.len(a) as u64) });
    r.f("NewObjectArray", |vm, c| { let k = cls(vm, c, x!(c, 2))?; let n = x!(c, 1) as i32; if n < 0 { return raise(vm, c, "Ljava/lang/NegativeArraySizeException;", n.to_string()); } let init = deref(vm, c, x!(c, 3)); let a = vm.array_of(k); let o = vm.new_array(a, n as u32)?; if init != 0 { for i in 0..n as u32 { vm.heap.aset(o, i, init); } } Ok(local(c, o)) });
    r.f("GetObjectArrayElement", |vm, c| { let a = arr(vm, c, 1)?; let i = x!(c, 2) as i32; let n = vm.heap.len(a); if i < 0 || i as u32 >= n { return raise(vm, c, "Ljava/lang/ArrayIndexOutOfBoundsException;", format!("length={n}; index={i}")); } let v = vm.heap.aget(a, i as u32); Ok(local(c, v)) });
    r.f("SetObjectArrayElement", |vm, c| { let a = arr(vm, c, 1)?; let i = x!(c, 2) as i32; let n = vm.heap.len(a); if i < 0 || i as u32 >= n { return raise(vm, c, "Ljava/lang/ArrayIndexOutOfBoundsException;", format!("length={n}; index={i}")); } let v = deref(vm, c, x!(c, 3)); vm.heap.aset(a, i as u32, v); Ok(0) });

    r.f("NewString", |vm, c| { let u = unsafe { std::slice::from_raw_parts(if x!(c, 2) == 0 { 2 } else { x!(c, 1) as usize } as *const u16, x!(c, 2) as usize) }.to_vec(); let s = vm.str_utf16(&u); Ok(local(c, s)) });
    r.f("NewStringUTF", |vm, c| { let p = x!(c, 1); if p == 0 { return Ok(0); } let b = unsafe { std::ffi::CStr::from_ptr(p as usize as *const _) }.to_bytes().to_vec(); let s = vm.str_mutf8(&b); Ok(local(c, s)) });
    r.f("GetStringLength", |vm, c| { let s = arr(vm, c, 1)?; Ok(vm.str_len(s) as u64) });
    r.f("GetStringUTFLength", |vm, c| { let s = arr(vm, c, 1)?; Ok(mutf8(vm, s).len() as u64) });
    fn chars(vm: &mut Vm, c: &mut Ctx) -> NRes { let s = arr(vm, c, 1)?; let u = vm.str_to16(s); let p = g_alloc(u.len() as u64 * 2 + 2, 16); unsafe { std::ptr::copy_nonoverlapping(u.as_ptr(), p as usize as *mut u16, u.len()); *(p as usize as *mut u16).add(u.len()) = 0; } if c.cpu.x[2] != 0 { unsafe { *(c.cpu.x[2] as usize as *mut u8) = 1; } } Ok(p) }
    r.f("GetStringChars", chars);
    r.f("GetStringCritical", chars);
    r.f("ReleaseStringChars", |_, c| { g_free(x!(c, 2)); Ok(0) });
    r.f("ReleaseStringCritical", |_, c| { g_free(x!(c, 2)); Ok(0) });
    r.f("GetStringUTFChars", |vm, c| { let s = deref(vm, c, x!(c, 1)); if s == 0 { return Ok(0); } let b = mutf8(vm, s); let p = g_alloc(b.len() as u64 + 1, 16); unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), p as usize as *mut u8, b.len()); *(p as usize as *mut u8).add(b.len()) = 0; } if x!(c, 2) != 0 { unsafe { *(x!(c, 2) as usize as *mut u8) = 1; } } Ok(p) });
    r.f("ReleaseStringUTFChars", |_, c| { g_free(x!(c, 2)); Ok(0) });
    r.f("GetStringRegion", |vm, c| { let s = arr(vm, c, 1)?; let (o, n) = (x!(c, 2) as u32 as usize, x!(c, 3) as u32 as usize); let u = vm.str_to16(s); if o + n > u.len() { return raise(vm, c, "Ljava/lang/StringIndexOutOfBoundsException;", format!("offset={o} length={n} string.length()={}", u.len())); } unsafe { std::ptr::copy_nonoverlapping(u[o..].as_ptr(), x!(c, 4) as usize as *mut u16, n); } Ok(0) });
    r.f("GetStringUTFRegion", |vm, c| { let s = arr(vm, c, 1)?; let (o, n) = (x!(c, 2) as u32 as usize, x!(c, 3) as u32 as usize); let u = vm.str_to16(s); if o + n > u.len() { return raise(vm, c, "Ljava/lang/StringIndexOutOfBoundsException;", format!("offset={o} length={n} string.length()={}", u.len())); } if x!(c, 4) == 0 && n == 0 { return Ok(0); } let t = vm.str_utf16(&u[o..o + n]); let b = mutf8(vm, t); unsafe { let p = x!(c, 4) as usize as *mut u8; std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len()); *p.add(b.len()) = 0; } Ok(0) });

    r.f("RegisterNatives", |vm, c| {
        let k = cls(vm, c, x!(c, 1))?;
        for i in 0..x!(c, 3) as u32 as u64 {
            let e = x!(c, 2) + i * 24;
            let (n, s, f) = unsafe { (cstr(r64(e)), cstr(r64(e + 8)), r64(e + 16)) };
            let s = s.strip_prefix('!').unwrap_or(&s).to_string();
            match vm.find_method_sig(k, Vm::sig_of(&n, &s)) {
                Some(m) if vm.mth(m).access() & ACC_NATIVE != 0 => { let f = bare(vm, m, f); vm.proc().natives.insert(m, f); if vm.cls(k).loader() != 0 { vm.mth(m).nat = 0; } }
                _ => { let e = format!("Failed to register native method {}.{n}{s}", vm.cls(k).name()); vm.log(5, "jni", &e); return raise(vm, c, "Ljava/lang/NoSuchMethodError;", e); }
            }
        }
        Ok(0)
    });
    r.f("UnregisterNatives", |_, _| Ok(0));
    r.f("MonitorEnter", |vm, c| { let o = arr(vm, c, 1)?; let t = vm.t().id; if vm.lock(t, o) { Ok(0) } else { Err(Trap::Block(Wait::Monitor(o))) } });
    r.f("MonitorExit", |vm, c| { let o = arr(vm, c, 1)?; let t = vm.t().id; vm.unlock(t, o); Ok(0) });
    r.f("NewDirectByteBuffer", |vm, c| {
        let k = vm.boot("Ljava/nio/DirectByteBuffer;");
        let th = vm.t();
        vm.ensure_init(th, k)?;
        let o = vm.heap.new_obj(k);
        let m = vm.method(k, "<init>", "(JI)V");
        invoke(m, &[o, x!(c, 1) as u32, (x!(c, 1) >> 32) as u32, x!(c, 2) as u32], b'N', o)
    });
    r.f("GetDirectBufferAddress", |vm, c| { let o = deref(vm, c, x!(c, 1)); if o == 0 { return Ok(0); } let k = vm.heap.class_of(o); let b = vm.boot("Ljava/nio/Buffer;"); if !vm.instance_of(k, b) { return Ok(0); } Ok(vm.get_field(o, "address")) });
    r.f("GetDirectBufferCapacity", |vm, c| { let o = deref(vm, c, x!(c, 1)); if o == 0 { return Ok(u64::MAX); } let k = vm.heap.class_of(o); let b = vm.boot("Ljava/nio/Buffer;"); if !vm.instance_of(k, b) { return Ok(u64::MAX); } Ok(vm.get_field(o, "capacity") as u32 as u64) });
}

// ---- from Java to native ----
fn mangle(s: &[u8], o: &mut String) { let t = String::from_utf8_lossy(s); for ch in t.encode_utf16() { match ch as u8 as char { _ if ch > 127 => o.push_str(&format!("_0{ch:04x}")), '/' => o.push('_'), '_' => o.push_str("_1"), ';' => o.push_str("_2"), '[' => o.push_str("_3"), c if c.is_ascii_alphanumeric() => o.push(c), _ => o.push_str(&format!("_0{ch:04x}")) } } }
/// Where the dynamic section of a loaded library is, and what it says
fn section(base: u64) -> u64 {
    let (ph, n) = (base + r64(base + 32), unsafe { ((base + 56) as usize as *const u16).read_unaligned() } as u64);
    (0..n).map(|i| ph + i * 56).filter(|p| r32(*p) == 2).last().map_or(0, |p| base + r64(p + 16))
}
fn dynamic(base: u64) -> impl Iterator<Item = (u64, u64)> {
    let at = section(base);
    (0..).map(move |i| if at == 0 { (0, 0) } else { (r64(at + i * 16), r64(at + i * 16 + 8)) }).take_while(|x| x.0 != 0)
}
/// This library, and those of the app that it needs, and those that these need
fn needed(vm: &mut Vm, base: u64) -> Vec<u64> {
    let names = |b: u64, tag: u64| -> Vec<String> { let s = dynamic(b).find(|x| x.0 == 5).map_or(0, |x| x.1); dynamic(b).filter(|x| x.0 == tag).map(|x| unsafe { cstr(b + s + x.1) }).collect() };
    // somebody may look at such a file without loading it: then its dynamic section is not where it says
    let maps = &vm.proc().maps;
    let loaded = |b: u64, f: &str| { let d = section(b); let mine = |k: i32| maps.iter().any(|m| m.2 == f && m.4 & k != 0 && (k == 4 && m.0 >= b || m.0 <= d && d < m.1)); mine(1) && mine(4) };
    let there: Vec<(String, u64)> = maps.iter().filter(|m| m.2.starts_with("/data/") && m.4 & 1 != 0 && r32(m.0) == 0x464c_457f && loaded(m.0, &m.2))
        .map(|m| (names(m.0, 14).pop().unwrap_or_else(|| m.2.rsplit('/').next().unwrap_or("").to_string()), m.0)).collect();
    let (mut l, mut i) = (vec![base], 0);
    while i < l.len() { for n in names(l[i], 1) { if let Some(x) = there.iter().find(|x| x.0 == n) { if !l.contains(&x.1) { l.push(x.1); } } } i += 1; }
    l
}
/// Find a symbol in a loaded library by reading its dynamic section.
pub fn lookup(base: u64, name: &str) -> Option<u64> {
    let r16 = |p: u64| unsafe { (p as usize as *const u16).read_unaligned() };
    let (mut sym, mut strs, mut gnu, mut sysv) = (0, 0, 0, 0);
    for (t, v) in dynamic(base) { match t { 5 => strs = base + v, 6 => sym = base + v, 0x6fff_fef5 => gnu = base + v, 4 => sysv = base + v, _ => {} } }
    let eq = |i: u64| -> Option<u64> { let e = sym + i * 24; if r16(e + 6) == 0 { return None; } let mut q = strs + r32(e) as u64; for b in name.bytes().chain(std::iter::once(0)) { if unsafe { *(q as usize as *const u8) } != b { return None; } q += 1; } Some(base + r64(e + 8)) };
    if gnu != 0 {
        let h = name.bytes().fold(5381u32, |h, c| h.wrapping_mul(33).wrapping_add(c as u32));
        let (nb, off, bl, sh) = (r32(gnu), r32(gnu + 4), r32(gnu + 8), r32(gnu + 12) & 31);
        if nb == 0 || bl == 0 { return None; }
        let bloom = gnu + 16;
        let w = r64(bloom + (h / 64 % bl) as u64 * 8);
        if w >> (h % 64) & 1 == 0 || w >> ((h >> sh) % 64) & 1 == 0 { return None; }
        let bk = bloom + bl as u64 * 8;
        let ch = bk + nb as u64 * 4;
        let mut i = r32(bk + (h % nb) as u64 * 4);
        if i < off { return None; }
        loop { let x = r32(ch + (i - off) as u64 * 4); if x | 1 == h | 1 { if let Some(a) = eq(i as u64) { return Some(a); } } if x & 1 != 0 { return None; } i += 1; }
    }
    if sysv != 0 {
        let mut h = 0u32;
        for c in name.bytes() { h = (h << 4).wrapping_add(c as u32); let g = h & 0xf000_0000; h ^= g >> 24; h &= !g; }
        let nb = r32(sysv);
        if nb == 0 { return None; }
        let mut i = r32(sysv + 8 + (h % nb) as u64 * 4);
        while i != 0 { if let Some(a) = eq(i as u64) { return Some(a); } i = r32(sysv + 8 + nb as u64 * 4 + i as u64 * 4); }
    }
    None
}
/// In `natives`, beside the address: its code gets only the arguments (@CriticalNative).
const BARE: u64 = 1 << 63;
fn bare(vm: &Vm, m: MethodId, f: u64) -> u64 { if f != 0 && crate::natives::reflect::critical(vm, m) { f | BARE } else { f } }
/// A native method of an app class. None: nobody implements it.
pub fn call_native(vm: &mut Vm, m: MethodId, a: A) -> Option<NRes> {
    if !vm.proc().ready { return None; }
    let fp = vm.t().fp;
    if let Some(c) = vm.ctx() { if c.frames.last().map_or(false, |f| f.vmfp == fp) { return Some(pump(vm, SLICE)); } }
    let f = match vm.proc().natives.get(&m) {
        Some(f) => *f,
        None => {
            let k = vm.cls(vm.mth(m).class);
            let mut n = String::from("Java_");
            mangle(&k.desc()[1..k.desc().len() - 1], &mut n);
            n.push('_');
            mangle(vm.mname(m), &mut n);
            let mut l = n.clone() + "__";
            let d = vm.mdesc(m);
            mangle(&d[1..d.iter().position(|c| *c == b')').unwrap()], &mut l);
            let p = vm.proc();
            let f = p.libs.iter().rev().map(|x| x.1).chain(p.near.iter().copied()).find_map(|b| lookup(b, &n).or_else(|| lookup(b, &l)))?;
            let f = bare(vm, m, f);
            vm.proc().natives.insert(m, f);
            f
        }
    };
    let (f, only) = (f & !BARE, f & BARE != 0);
    let c = match attach(vm) { Ok(c) => c, Err(t) => return Some(Err(t)) };
    if vm.trace & T_JNI != 0 { let s = vm.mpretty(m); let w = locate(vm, f); vm.log(3, "jni", &format!("native {s} -> {w}")); }
    // environment, receiver, then the arguments by the procedure call standard
    let sh = vm.mshorty(m);
    let nl = c.locals.len();
    let st = vm.mth(m).access() & ACC_STATIC != 0;
    let mut i = 0;
    let recv = if st { vm.mirror(vm.mth(m).class) } else { i = 1; a.r(0) };
    let (mut gp, mut fpv, mut stk) = (if only { vec![] } else { vec![env(vm, c), local(c, recv)] }, vec![], vec![]);
    for t in &sh[1..] {
        let v = match t { b'J' | b'D' => { i += 2; a.j(i - 2) as u64 } b'L' | b'[' => { i += 1; local(c, a.r(i - 1)) } b'F' => { i += 1; a.u(i - 1) as u64 } _ => { i += 1; a.i(i - 1) as i64 as u64 } };
        if matches!(t, b'F' | b'D') { if fpv.len() < 8 { fpv.push(v) } else { stk.push(v) } } else if gp.len() < 8 { gp.push(v) } else { stk.push(v) }
    }
    begin(vm, c, f, &gp, &fpv, &stk, FrameKind::Jni(sh[0], m));
    c.frames.last_mut().unwrap().locals = nl;
    c.exc = 0;
    Some(pump(vm, SLICE))
}
/// System.loadLibrary: dlopen, then JNI_OnLoad.
pub fn load(vm: &mut Vm, path: &str, loader: u32) -> NRes {
    // the platform's own libraries are part of this runtime
    if loader == 0 { return Ok(0); }
    open(vm, path, loader)
}
fn open(vm: &mut Vm, path: &str, loader: u32) -> NRes {
    if let Err(e) = start(vm) { vm.log(6, "native", &e); return Ok(vm.str_new(&e) as u64); }
    let fp = vm.t().fp;
    if let Some(c) = vm.ctx() { if c.frames.last().map_or(false, |f| f.vmfp == fp) { return pump(vm, SLICE); } }
    if vm.proc().libs.iter().any(|l| l.0 == path) { return Ok(0); }
    let real = path.to_string();
    let dl = match lookup_dl(vm) { Some(d) => d, None => return Ok(vm.str_new("no dlopen") as u64) };
    let p = g_alloc(real.len() as u64 + 1 + path.len() as u64 + 1, 16);
    unsafe { std::ptr::copy_nonoverlapping(real.as_ptr(), p as usize as *mut u8, real.len()); *((p + real.len() as u64) as usize as *mut u8) = 0; }
    let q = p + real.len() as u64 + 1;
    unsafe { std::ptr::copy_nonoverlapping(path.as_ptr(), q as usize as *mut u8, path.len()); *((q + path.len() as u64) as usize as *mut u8) = 0; }
    vm.log(4, "native", &format!("dlopen {path}"));
    super::proc::call(vm, dl.0, &[p, 2], opened, &[0x4c4f_4144, loader as u64, p, q, dl.1])
}
/// The address of a library that was loaded from this path. It may lead into an APK, a.apk!/lib/arm64-v8a/x.so: then that file is mapped, from where it has the library on.
fn begin_of(vm: &mut Vm, path: &str) -> u64 {
    let (file, off) = match path.split_once("!/") {
        Some((z, n)) => {
            let Some(d) = vm.ext.files.map_file(z) else { return 0 };
            let o = crate::zip::Zip::parse(d, z).and_then(|z| z.entry(n).map(|e| z.offset(&e) as u64));
            vm.ext.files.fs.unmap(d.as_ptr() as *mut u8, d.len());
            if o.is_none() { return 0; }
            (z, o)
        }
        None => (path, None),
    };
    vm.proc().maps.iter().filter(|m| m.2 == file && off.map_or(true, |o| m.3 == o)).map(|m| m.0).min().unwrap_or(0)
}
fn lookup_dl(vm: &mut Vm) -> Option<(u64, u64)> {
    let b = vm.proc().maps.iter().filter(|m| m.2.ends_with("/libdl.so")).map(|m| m.0).min()?;
    Some((lookup(b, "dlopen")?, lookup(b, "dlerror")?))
}
fn opened(vm: &mut Vm, h: u64, st: &[u64]) -> NRes {
    if h == 0 { return super::proc::call(vm, st[4], &[], |vm, e, _| { let s = unsafe { cstr(e) }; vm.log(5, "native", &format!("dlopen failed: {s}")); Ok(vm.str_new(&s) as u64) }, &[0]); }
    let (real, path) = unsafe { (cstr(st[2]), cstr(st[3])) };
    g_free(st[2]);
    let base = begin_of(vm, &real);
    if base == 0 { vm.log(5, "native", &format!("{real} was loaded, but nobody knows where to")); return Ok(0); }
    vm.proc().libs.push((path, base));
    // dlsym looks into what a library needs, too: some apps have small ones in front of a big one
    let all = needed(vm, base);
    let near = &mut vm.proc().near;
    for b in &all[1..] { if !near.contains(b) { near.push(*b); } }
    match all.iter().find_map(|b| lookup(*b, "JNI_OnLoad")) {
        Some(f) => { let j = vm.proc().jvm; super::proc::call(vm, f, &[j, 0], |vm, v, _| {
            let c = vm.ctx().unwrap();
            if c.exc != 0 { let e = std::mem::take(&mut c.exc); return Err(Trap::Throw(e)); }
            if v as i32 == -1 { return Ok(vm.str_new("JNI_ERR returned from JNI_OnLoad") as u64); }
            Ok(0)
        }, &[0x4c4f_4144, st[1]]) }
        None => Ok(0),
    }
}

/// Conscrypt's natives that are not written in Rust: Android's own TLS library
/// answers, loaded the first time somebody needs it. `ours` tells a context made by
/// the Rust side from one of the library's and frees it.
pub fn conscrypt(vm: &mut Vm, m: MethodId, a: A, ours: fn(&mut Vm, u64, bool) -> bool) -> NRes {
    const DIR: &str = "/apex/com.android.conscrypt/lib64/";
    let me = vm.t().id;
    let p = vm.proc();
    if p.tls.0 != 2 {
        // somebody else is loading it: that takes many milliseconds, so there is no point in asking all the time
        if p.tls.0 == 1 && p.tls.1 != me { vm.t().wake_at = vm.host.now() + 300_000; return Err(Trap::Block(Wait::Sleep)); }
        p.tls = (1, me);
        match open(vm, &format!("{DIR}libjavacrypto.so"), 0) {
            Ok(e) => { vm.proc().tls.0 = 2; if e != 0 { let e = vm.str_get(e as u32); vm.log(6, "native", &e); } }
            Err(t @ (Trap::Throw(_) | Trap::New(..))) => { vm.proc().tls.0 = 0; return Err(t); }
            Err(t) => return Err(t),
        }
    }
    // it was under way and goes on: what follows has been done, and the arguments may be as they were before that
    if super::proc::going(vm) { return super::proc::pump(vm, super::proc::SLICE); }
    let base = p.maps.iter().filter(|m| m.2.ends_with("/libcrypt0.so")).map(|m| m.0).min().unwrap_or(0);
    let name = vm.mname(m).to_vec();
    // a digest is a small number on the Rust side
    let at = match &name[..] { b"EVP_DigestSignInit" | b"EVP_DigestVerifyInit" => 1, b"EVP_PKEY_CTX_set_rsa_mgf1_md" | b"EVP_PKEY_CTX_set_rsa_oaep_md" => 2, _ => 0 };
    if at != 0 && base != 0 && (1..7).contains(&a.j(at)) {
        let f = lookup(base, ["EVP_md5", "EVP_sha1", "EVP_sha224", "EVP_sha256", "EVP_sha384", "EVP_sha512"][a.j(at) as usize - 1]).unwrap_or(0);
        let x = super::proc::ask(vm, f, &[])?;
        unsafe { (a.0.add(at) as *mut u64).write_unaligned(x); }
    }
    // an empty context of ours becomes one of the library's
    let new = match &name[..] { b"EVP_DigestSignInit" | b"EVP_DigestVerifyInit" | b"EVP_DigestInit_ex" => "EVP_MD_CTX_create", b"EVP_CipherInit_ex" => "EVP_CIPHER_CTX_new", _ => "" };
    if !new.is_empty() && base != 0 && a.r(0) != 0 {
        let h = vm.get_field(a.r(0), "address");
        if ours(vm, h, false) {
            let f = lookup(base, new).unwrap_or(0);
            let x = super::proc::ask(vm, f, &[])?;
            // others may have called natives meanwhile, and it is this method that says what kind of context that is
            vm.cm = m;
            ours(vm, h, true);
            vm.set_field(a.r(0), "address", x);
        }
    }
    match call_native(vm, m, a) { Some(r) => r, None => { let s = format!("No implementation found for {}", vm.mpretty(m)); Err(Trap::New("Ljava/lang/UnsatisfiedLinkError;", s)) } }
}
