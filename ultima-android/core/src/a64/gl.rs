//! EGL and OpenGL ES for native code: arguments out of registers, functions by their address.
use super::hle::*;
use super::proc::*;
use crate::fw::gl::*;
use crate::gl::api::{self, A as Args};
use crate::vm::*;

pub type Gl = crate::fw::gl::Egl;
/// Numbers of the functions of OpenGL ES among all native functions
pub const FIRST: u16 = 10000;
pub fn id(n: &str) -> Option<u16> { if n.starts_with("gl") { api::find(n).map(|k| FIRST + k as u16) } else { None } }
/// Which function is it? The number is in the instruction that led here.
pub fn call(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let k = (unsafe { *((c.cpu.pc - 4) as usize as *const u32) } >> 5 & 0xffff) as usize - FIRST as usize;
    let g = match context(vm) { Some(g) => g, None => return Ok(0) };
    let mut a = Args::default();
    a.i[..8].copy_from_slice(&c.cpu.x[..8]);
    // what does not fit into registers lies on the stack
    let sp = c.cpu.sp;
    for i in 0..8 { a.i[8 + i] = r64(sp + i as u64 * 8); }
    for i in 0..8 { a.f[i] = f32::from_bits(c.cpu.v[i][0] as u32); }
    Ok(api::call(g, k, &a))
}
/// A place in the application's memory that leads to a function
pub fn address(vm: &mut Vm, n: &str) -> u64 {
    let k = match id(n).or_else(|| super::hle::id(n)) { Some(k) => k as u32, None => return 0 };
    if let Some(p) = egl(vm).stubs.get(&k) { return *p; }
    if egl(vm).page.0 == egl(vm).page.1 { let p = mmap(vm, 0, 4096, 3, 0x22, -1, 0).unwrap_or(0); if p == 0 { return 0; } egl(vm).page = (p, p + 4096); }
    let p = egl(vm).page.0;
    egl(vm).page.0 += 8;
    w32(p, hlt(k as u16));
    w32(p + 4, 0xd65f_03c0);
    egl(vm).stubs.insert(k, p);
    p
}
fn list(p: u64) -> Vec<(i32, i32)> { let mut v = vec![]; if p < 4096 { return v; } let mut i = 0; while v.len() < 64 { let k = r32(p + i) as i32; if k == 0x3038 { break; } v.push((k, r32(p + i + 4) as i32)); i += 8; } v }
fn out(p: u64, v: i32) { if p >= 4096 { w32(p, v as u32); } }
fn text(vm: &mut Vm, k: u32, s: &str) -> u64 { if let Some(p) = egl(vm).strs.get(&k) { return *p; } let p = g_alloc(s.len() as u64 + 1, 16); sl(p, s.len() as u64).copy_from_slice(s.as_bytes()); sl(p + s.len() as u64, 1)[0] = 0; egl(vm).strs.insert(k, p); p }
/// The functions of EGL: each of them forgets what went wrong in the one before.
struct Fresh<'a>(&'a mut dyn Table);
impl Fresh<'_> {
    fn f<F: Fn(&mut Vm, &mut Ctx) -> NRes + Copy + 'static>(&mut self, n: &'static str, _: F) {
        fn go<F: Fn(&mut Vm, &mut Ctx) -> NRes + Copy + 'static>(vm: &mut Vm, c: &mut Ctx) -> NRes {
            const { assert!(size_of::<F>() == 0) }
            forget(vm);
            // a closure that holds nothing can be made out of nothing
            let f: F = unsafe { std::mem::MaybeUninit::uninit().assume_init() };
            f(vm, c)
        }
        self.0.f(n, go::<F>);
    }
}
pub fn functions(r: &mut dyn Table) {
    macro_rules! x { ($c:ident, $i:expr) => { $c.cpu.x[$i] } }
    r.f("eglGetError", |vm, _| Ok(error(vm) as u64));
    let mut r = Fresh(r);
    fn made(vm: &mut Vm, cfg: u64, nat: u64) -> u64 { if nat < 4096 { return fail(vm, BAD_NATIVE_WINDOW); } let w = super::ndk::window_surface(nat); create_window(vm, cfg as u32, w, nat) }
    for n in ["eglGetDisplay", "eglGetPlatformDisplay", "eglGetPlatformDisplayEXT"] { r.f(n, |_, _| Ok(1)); }
    r.f("eglInitialize", |_, c| { out(x!(c, 1), 1); out(x!(c, 2), 4); Ok(1) });
    for n in ["eglTerminate", "eglWaitGL", "eglWaitNative", "eglWaitClient", "eglSwapInterval", "eglDestroySyncKHR", "eglDestroySync", "eglSignalSyncKHR", "eglSetDamageRegionKHR"] { r.f(n, |_, _| Ok(1)); }
    r.f("eglBindAPI", |vm, c| Ok(if x!(c, 0) as u32 == 0x30a0 { 1 } else { fail(vm, 0x300c) }));
    r.f("eglQueryAPI", |_, _| Ok(0x30a0));
    fn configs(c: &Ctx, v: Vec<u32>, p: u64, n: u64, num: u64) -> NRes { let mut k = v.len(); if p >= 4096 { k = k.min(n as i32 as usize); for i in 0..k { w64(p + i as u64 * 8, v[i] as u64); } } let _ = c; out(num, k as i32); Ok(1) }
    r.f("eglChooseConfig", |_, c| configs(c, choose(&list(x!(c, 1))), x!(c, 2), x!(c, 3), x!(c, 4)));
    r.f("eglGetConfigs", |_, c| configs(c, choose(&[]), x!(c, 1), x!(c, 2), x!(c, 3)));
    r.f("eglGetConfigAttrib", |vm, c| Ok(match config(x!(c, 1) as u32, x!(c, 2) as i32) { Some(v) => { out(x!(c, 3), v); 1 } None => fail(vm, BAD_ATTRIBUTE) }));
    r.f("eglCreateContext", |vm, c| { let v = list(x!(c, 3)); let ver = v.iter().find(|a| a.0 == 0x3098).map_or(1, |a| a.1); Ok(create_context(vm, x!(c, 2), ver)) });
    r.f("eglDestroyContext", |vm, c| Ok(destroy_context(vm, x!(c, 1))));
    r.f("eglCreateWindowSurface", |vm, c| Ok(made(vm, x!(c, 1), x!(c, 2))));
    for n in ["eglCreatePlatformWindowSurface", "eglCreatePlatformWindowSurfaceEXT"] { r.f(n, |vm, c| Ok(made(vm, x!(c, 1), x!(c, 2)))); }
    r.f("eglCreatePbufferSurface", |vm, c| { let v = list(x!(c, 2)); let g = |k: i32| v.iter().find(|a| a.0 == k).map_or(1, |a| a.1); Ok(create_pbuffer(vm, x!(c, 1) as u32, g(0x3057), g(0x3056))) });
    r.f("eglDestroySurface", |vm, c| Ok(destroy_surface(vm, x!(c, 1))));
    r.f("eglMakeCurrent", |vm, c| Ok(make_current(vm, x!(c, 1), x!(c, 2), x!(c, 3))));
    r.f("eglReleaseThread", |vm, _| Ok(make_current(vm, 0, 0, 0)));
    for n in ["eglSwapBuffers", "eglSwapBuffersWithDamageKHR", "eglSwapBuffersWithDamageEXT"] { r.f(n, |vm, c| swap(vm, x!(c, 1))); }
    r.f("eglSurfaceAttrib", |vm, c| Ok(surface_attrib(vm, x!(c, 1), x!(c, 2) as i32, x!(c, 3) as i32)));
    r.f("eglQuerySurface", |vm, c| Ok(match query_surface(vm, x!(c, 1), x!(c, 2) as i32) { Some(v) => { out(x!(c, 3), v); 1 } None => 0 }));
    r.f("eglQueryContext", |vm, c| { let v = match egl(vm).ctxs.get(&x!(c, 1)) { Some(k) => k.asked as i32, None => return Ok(fail(vm, BAD_CONTEXT)) }; out(x!(c, 3), match x!(c, 2) as u32 { 0x3098 => v, 0x3097 => 0x30a0, 0x3086 => 0x3084, _ => 1 }); Ok(1) });
    r.f("eglGetCurrentContext", |vm, _| Ok(current(vm).ctx));
    r.f("eglGetCurrentDisplay", |vm, _| Ok((current(vm).ctx != 0) as u64));
    r.f("eglGetCurrentSurface", |vm, c| { let k = current(vm); Ok(if x!(c, 0) as u32 == 0x305a { k.read } else { k.draw }) });
    r.f("eglQueryString", |vm, c| { let k = x!(c, 1) as u32; let s = match k { 0x3054 => "1.4 Tinydroid", 0x3053 => "Tinydroid", 0x308d => "OpenGL_ES", 0x3055 => EXTENSIONS, _ => return Ok(fail(vm, 0x300c)) }; Ok(text(vm, k, s)) });
    r.f("eglGetProcAddress", |vm, c| { let n = unsafe { cstr(x!(c, 0)) }; let p = address(vm, &n); if p == 0 { vm.log(4, "gl", &format!("eglGetProcAddress: no {n}")); } Ok(p) });
    // fences: everything has happened already
    for n in ["eglCreateSyncKHR", "eglCreateSync"] { r.f(n, |vm, _| { if let Some(g) = context(vm) { g.flush(); } Ok(0x3001) }); }
    for n in ["eglClientWaitSyncKHR", "eglClientWaitSync"] { r.f(n, |_, _| Ok(0x30f6)); }
    for n in ["eglWaitSyncKHR", "eglWaitSync"] { r.f(n, |_, _| Ok(1)); }
    for n in ["eglGetSyncAttribKHR", "eglGetSyncAttrib"] { r.f(n, |_, c| { out(x!(c, 3), 0x30f2); Ok(1) }); }
    r.f("eglDupNativeFenceFDANDROID", |_, _| Ok(u32::MAX as u64));
    r.f("eglPresentationTimeANDROID", |vm, c| Ok(moment(vm, x!(c, 1), x!(c, 2) as i64)));
    // images made of a texture, or of a HardwareBuffer
    r.f("eglGetNativeClientBufferANDROID", |vm, c| Ok(if x!(c, 0) < 4096 { fail(vm, BAD_PARAMETER) } else { x!(c, 0) }));
    for n in ["eglCreateImageKHR", "eglCreateImage"] {
        r.f(n, |vm, c| {
            let i = match x!(c, 2) as u32 { 0x30b1 => Image::Tex(x!(c, 3) as u32), 0x3140 if x!(c, 3) >= 4096 => Image::Hard(super::pict::held(x!(c, 3))), 0x3140 => return Ok(fail(vm, BAD_PARAMETER)), _ => return Ok(fail(vm, BAD_ATTRIBUTE)) };
            let e = egl(vm);
            let h = (1..).map(|k| 0x4000 + k * 16).find(|h| !e.images.contains_key(h)).unwrap();
            e.images.insert(h, i);
            Ok(h)
        });
    }
    for n in ["eglDestroyImageKHR", "eglDestroyImage"] { r.f(n, |vm, c| { egl(vm).images.remove(&x!(c, 1)); Ok(1) }); }
    r.0.f("glEGLImageTargetTexture2DOES", |vm, c| {
        let Some(i) = egl(vm).images.get(&x!(c, 1)).cloned() else { return Ok(0) };
        let Some(g) = context(vm) else { return Ok(0) };
        let n = match i { Image::Tex(n) => n, Image::Hard(h) => {
            let kind = if x!(c, 0) as u32 == 0x8d65 { 4 } else { 0 };
            let n = if g.gpu.is_some() { crate::gl::host::bound(g, kind != 0) } else { g.bound(kind) };
            if n != 0 { into_tex(g, &h.b, n, kind); }
            return Ok(0);
        } };
        if g.gpu.is_some() { crate::gl::host::same(g, x!(c, 0) as u32, n); return Ok(0); }
        g.dirty = true;
        let to = g.bound(if x!(c, 0) as u32 == 0x8d65 { 4 } else { 0 });
        let l = g.s().tex.get(&n).and_then(|t| t.level(0, 0).cloned());
        if let (Some(l), Some(t)) = (l, g.s().tex.get_mut(&to)) { t.lv = vec![Some(l)]; t.snap = None; t.used = true; }
        Ok(0)
    });
}
