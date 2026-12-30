// Some texts follow Android (Apache-2.0), see NOTICE
//! EGL: contexts, windows and frames, and the way from Java to the renderer in `crate::gl`. Native code comes in through
//! `a64/gl.rs` and shares all of this: a thread has one current context, whoever made it.
use super::graphics::bmp;
use super::view::{queue_at, Content, SurfRc};
use crate::gfx::paint::*;
use crate::gl::api::{self, A as Args};
use crate::gl::parse::Dim;
use crate::gl::show::Frame;
use crate::gl::tex::{Level, Planes, F};
use crate::gl::{host, surf, Context, Shown, Store, Surface, SurfaceRc};
use crate::heap::Ref;
use crate::natives::lang::err;
use crate::vm::*;
use crate::class::ACC_STATIC;
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::rc::Rc;

/// What `eglCreateWindowSurface` and others gave out. `nat`: the native window with a size of its own
pub struct Sf { pub rc: SurfaceRc, pub win: Option<SurfRc>, pub nat: crate::a64::ndk::Held, cfg: u32, /* not before this moment the next frame */ at: u64, tries: u32, tex: u32, /* the time that belongs to the next frame, if the app has said it */ pub stamp: Option<i64> }
/// What an image of EGL is made of: a texture, by its name, or a picture from elsewhere
#[derive(Clone)]
pub enum Image { Tex(u32), Hard(Rc<super::hard::Hard>) }
#[derive(Clone, Copy, Default)]
pub struct Cur { pub ctx: u64, pub draw: u64, pub read: u64 }
#[derive(Default)]
pub struct Egl {
    pub ctxs: HashMap<u64, Box<Context>>, pub surfs: HashMap<u64, Sf>, pub cur: HashMap<u32, Cur>, errs: HashMap<u32, u32>, next: u64, told: u64, hot: Option<(u32, *mut Context)>, gone: Vec<u64>,
    plans: Map<u32, Rc<Plan>>, /* texture of a SurfaceTexture, by the number of its surface */ pub tex: HashMap<u64, u32>, /* number and time of the picture in it */ pub shot: HashMap<u64, (u32, u64)>, /* places in the application's memory that lead to functions */ pub stubs: HashMap<u32, u64>, pub page: (u64, u64), pub strs: HashMap<u32, u64>, pub images: HashMap<u64, Image>, said: bool, pub frames: u64, pub show: u64,
}
impl Egl { pub fn forget(&mut self, surface: u64) { self.tex.remove(&surface); self.shot.remove(&surface); } }
pub fn egl(vm: &mut Vm) -> &'static mut Egl { &mut vm.proc().gl }
pub const SUCCESS: u32 = 0x3000;
pub const BAD_ALLOC: u32 = 0x3003;
pub const BAD_ATTRIBUTE: u32 = 0x3004;
pub const BAD_CONFIG: u32 = 0x3005;
pub const BAD_CONTEXT: u32 = 0x3006;
pub const BAD_NATIVE_WINDOW: u32 = 0x300b;
pub const BAD_PARAMETER: u32 = 0x300c;
pub const BAD_SURFACE: u32 = 0x300d;
pub const EXTENSIONS: &str = "EGL_KHR_image EGL_KHR_image_base EGL_KHR_gl_texture_2D_image EGL_KHR_fence_sync EGL_KHR_wait_sync EGL_KHR_surfaceless_context EGL_KHR_create_context EGL_ANDROID_image_native_buffer EGL_ANDROID_get_native_client_buffer EGL_ANDROID_presentation_time EGL_ANDROID_recordable EGL_KHR_no_config_context EGL_KHR_get_all_proc_addresses EGL_ANDROID_native_fence_sync";

// ---- configurations: colours, alpha, depth, stencil, samples ----
const CFG: [[i32; 7]; 14] = [[8, 8, 8, 0, 0, 0, 0], [8, 8, 8, 0, 16, 0, 0], [8, 8, 8, 0, 24, 0, 0], [8, 8, 8, 0, 24, 8, 0], [8, 8, 8, 8, 0, 0, 0], [8, 8, 8, 8, 16, 0, 0], [8, 8, 8, 8, 24, 0, 0], [8, 8, 8, 8, 24, 8, 0], [5, 6, 5, 0, 0, 0, 0], [5, 6, 5, 0, 16, 0, 0], [5, 6, 5, 0, 24, 0, 0], [5, 6, 5, 0, 24, 8, 0], [8, 8, 8, 0, 24, 8, 4], [8, 8, 8, 8, 24, 8, 4]];
pub fn config(id: u32, a: i32) -> Option<i32> {
    let c = CFG.get(id.wrapping_sub(1) as usize)?;
    Some(match a {
        0x3020 => c[0] + c[1] + c[2] + c[3], 0x3021 => c[3], 0x3022 => c[2], 0x3023 => c[1], 0x3024 => c[0], 0x3025 => c[4], 0x3026 => c[5], 0x3027 => 0x3038, 0x3028 => id as i32, 0x3031 => c[6], 0x3032 => (c[6] > 0) as i32,
        0x3033 => 0x405, 0x3040 | 0x3042 => 0x45, 0x303f => 0x308e, 0x302a | 0x302c => 4096, 0x302b => 4096 * 4096, 0x302e => if c[3] > 0 { 1 } else if c[0] == 5 { 4 } else { 2 }, 0x302d | 0x3142 | 0x3147 | 0x3339 => 1, 0x3029 | 0x302f | 0x3034 | 0x3035..=0x303a | 0x303d | 0x303e | 0x3041 | 0x3057 => if a == 0x3034 { 0x3038 } else { 0 }, 0x303b => 0, 0x303c => 1,
        _ => return None,
    })
}
/// The numbers of the configurations that fit, the best one first
pub fn choose(want: &[(i32, i32)]) -> Vec<u32> {
    let ok = |id: u32| want.iter().all(|(a, v)| *v == -1 || match a { 0x3020..=0x3026 | 0x3031 | 0x3032 => config(id, *a).unwrap() >= *v, 0x3033 | 0x3040 | 0x3042 => config(id, *a).unwrap() & v == *v & 0x445 && v & !0x44f == 0, 0x3027 | 0x3028 | 0x302e | 0x303f => config(id, *a) == Some(*v), _ => true });
    let mut v: Vec<u32> = (1..=CFG.len() as u32).filter(|i| ok(*i)).collect();
    let bits = |id: u32| -> i32 { [0x3024, 0x3023, 0x3022, 0x3021].iter().filter(|a| want.iter().any(|w| w.0 == **a && w.1 > 0)).map(|a| config(id, *a).unwrap()).sum() };
    v.sort_by_key(|i| (-bits(*i), config(*i, 0x3020), config(*i, 0x3031), config(*i, 0x3025), config(*i, 0x3026), *i));
    v
}

// ---- contexts and surfaces ----
pub fn fail(vm: &mut Vm, e: u32) -> u64 { let t = vm.t().id; egl(vm).errs.insert(t, e); 0 }
pub fn forget(vm: &mut Vm) { let t = vm.t().id; let e = egl(vm); if !e.errs.is_empty() { e.errs.remove(&t); } }
pub fn error(vm: &mut Vm) -> u32 { let t = vm.t().id; egl(vm).errs.remove(&t).unwrap_or(SUCCESS) }
pub fn current(vm: &mut Vm) -> Cur { let t = vm.t().id; egl(vm).cur.get(&t).copied().unwrap_or_default() }
/// The context of the thread that runs
#[inline]
pub fn context(vm: &mut Vm) -> Option<&'static mut Context> {
    let t = vm.t().id;
    let e = egl(vm);
    if let Some((h, c)) = e.hot { if h == t { return Some(unsafe { &mut *c }); } }
    let c = *e.cur.get(&t)?;
    // as on a phone, a frame gets its memory when something is drawn into it, in the size that the window has by then: an app that asks for the size after the device was turned, and draws once, relies on that
    if let Some(s) = e.surfs.get(&c.draw) { if surf(&s.rc).fresh() { fit(s); } }
    let c: *mut Context = &mut **e.ctxs.get_mut(&c.ctx)?;
    e.hot = Some((t, c));
    Some(unsafe { &mut *c })
}
/// A window has another size now: whoever draws there finds out with the next call.
pub fn resized(vm: &mut Vm) { egl(vm).hot = None; }
/// Who draws, if somebody has set that: the line gl=gpu, gl=cpu or gl=auto (see tinydroid.Setelan). And do the pictures of the graphics card go into the window by themselves? straight=0: no
fn chosen(vm: &mut Vm) { let b = vm.ext.files.slurp("/data/system/prefs").unwrap_or_default(); for l in String::from_utf8_lossy(&b).lines() { if let Some(v) = l.strip_prefix("gl=") { host::setting(v.trim()); } if let Some(v) = l.strip_prefix("straight=") { host::alone(v.trim() != "0"); } } }
pub fn create_context(vm: &mut Vm, share: u64, ver: i32) -> u64 {
    if !matches!(ver, 1..=3) { return fail(vm, BAD_CONFIG); }
    if egl(vm).next == 0 { chosen(vm); }
    let e = egl(vm);
    if share != 0 && !e.ctxs.contains_key(&share) { return fail(vm, BAD_CONTEXT); }
    e.next += 1;
    let h = 0x1000 + e.next * 16;
    let with = e.ctxs.get(&share).map(|c| &**c);
    let mut c = Box::new(Context::new(ver as u8, with));
    if let Some(m) = host::join(&mut c, with, || vm.host.gl()) {
        // what follows "!" is for the user, in the language of the device
        let (why, say) = m.split_once('!').unwrap_or((&m, ""));
        vm.log(5, "gl", why);
        if !say.is_empty() { crate::fw::sysui::toast(vm, say, 6000); }
    }
    // what has nothing of its own in common with the other one is not what was asked for
    if with.is_some_and(|w| w.gpu.is_some()) && c.gpu.is_none() { return fail(vm, BAD_ALLOC); }
    // whoever asks a phone for version 2 gets the newest one that can do the same, and there are games that count on that. Others go on as they are: with version 3
    // they would draw in other ways, which may cost our own renderer more
    if c.gpu.is_none() && ver == 2 && host::game() { c.ver = 3; }
    egl(vm).ctxs.insert(h, c);
    h
}
pub fn destroy_context(vm: &mut Vm, h: u64) -> u64 { let e = egl(vm); if !e.ctxs.contains_key(&h) { return fail(vm, BAD_CONTEXT); } e.gone.push(h); sweep(vm); 1 }
/// What was destroyed goes when no thread uses it any more.
fn sweep(vm: &mut Vm) {
    let e = egl(vm);
    let used: Vec<u64> = e.cur.values().flat_map(|c| [c.ctx, c.draw, c.read]).collect();
    let (go, stay): (Vec<u64>, Vec<u64>) = e.gone.drain(..).partition(|h| !used.contains(h));
    e.gone = stay;
    for h in go { e.ctxs.remove(&h); if let Some(s) = e.surfs.remove(&h) { if let Some(w) = s.win { leave(vm, &w); } } }
    egl(vm).hot = None;
    if egl(vm).ctxs.is_empty() { crate::gl::show::leave(); }
}
/// A window without its surface keeps the last picture, but as pixels: textures and threads may go.
fn leave(_vm: &mut Vm, w: &SurfRc) { let b = match &w.borrow().c { Content::Buf(b) => b.clone(), _ => return }; if let Some(f) = &b.gl { f.whole(); } }
fn size(s: &Sf) -> (i32, i32) { if s.nat.get() != 0 { return crate::a64::ndk::window_size(s.nat.get()); } match &s.win { Some(w) => { let w = w.borrow(); (w.w, w.h) } None => { let s = surf(&s.rc); (s.w, s.h) } } }
fn surface(vm: &mut Vm, cfg: u32, win: Option<SurfRc>, nat: u64, w: i32, h: i32) -> u64 {
    let c = match CFG.get(cfg.wrapping_sub(1) as usize) { Some(c) => c, None => return fail(vm, BAD_CONFIG) };
    let f = if c[3] > 0 { F::Rgba8 } else if c[0] == 5 { F::Rgb565 } else { F::Rgb8 };
    let rc = Rc::new(UnsafeCell::new(Surface::new(w, h, f, c[4] > 0, c[5] > 0)));
    let e = egl(vm);
    e.next += 1;
    let h = 0x2000 + e.next * 16;
    e.surfs.insert(h, Sf { rc, win, nat: crate::a64::ndk::Held::new(nat), cfg, at: 0, tries: 0, tex: 0, stamp: None });
    h
}
pub fn create_window(vm: &mut Vm, cfg: u32, win: SurfRc, nat: u64) -> u64 {
    if win.borrow().dead { return fail(vm, BAD_NATIVE_WINDOW); }
    // a window has one producer: whoever was there before and is not in use any more makes room
    let old: Vec<u64> = egl(vm).surfs.iter().filter(|s| s.1.win.as_ref().map_or(false, |w| Rc::ptr_eq(w, &win))).map(|s| *s.0).collect();
    if old.iter().any(|h| !egl(vm).gone.contains(h)) && old.iter().any(|h| egl(vm).cur.values().any(|c| c.draw == *h)) { return fail(vm, BAD_ALLOC); }
    let h = surface(vm, cfg, Some(win), nat, 1, 1);
    if h != 0 { let s = &egl(vm).surfs[&h]; let (w, hh) = size(s); *surf(&s.rc) = Surface { ..Surface::new(w, hh, surf(&s.rc).f, surf(&s.rc).z, surf(&s.rc).st) }; }
    h
}
pub fn create_pbuffer(vm: &mut Vm, cfg: u32, w: i32, h: i32) -> u64 { surface(vm, cfg, None, 0, w.max(1), h.max(1)) }
pub fn destroy_surface(vm: &mut Vm, h: u64) -> u64 { let e = egl(vm); if !e.surfs.contains_key(&h) { return fail(vm, BAD_SURFACE); } e.gone.push(h); sweep(vm); 1 }
/// Does this thread draw? Then it stays on the first hand (hands.rs): a context of OpenGL belongs to one thread of this computer.
pub fn draws(vm: &mut Vm, t: u32) -> bool { egl(vm).cur.contains_key(&t) }
pub fn make_current(vm: &mut Vm, draw: u64, read: u64, ctx: u64) -> u64 {
    if let Some(c) = vm.ctx() { c.tied = ctx != 0; }
    let t = vm.t().id;
    let e = egl(vm);
    e.hot = None;
    if ctx != 0 && !e.ctxs.contains_key(&ctx) { return fail(vm, BAD_CONTEXT); }
    for s in [draw, read] { if s != 0 && !e.surfs.contains_key(&s) { return fail(vm, BAD_SURFACE); } }
    if let Some(old) = e.cur.get(&t) { if let Some(c) = e.ctxs.get_mut(&old.ctx) { c.flush(); if old.ctx != ctx { c.attach(None, None); } } }
    if ctx == 0 { e.cur.remove(&t); } else {
        if e.cur.iter().any(|c| *c.0 != t && c.1.ctx == ctx) { return fail(vm, 0x3002); }
        e.cur.insert(t, Cur { ctx, draw, read });
        let get = |h: u64| e.surfs.get(&h).map(|s| { fit(s); s.rc.clone() });
        let (d, r) = (get(draw), get(read));
        e.ctxs.get_mut(&ctx).unwrap().attach(d, r);
    }
    sweep(vm);
    1
}
/// The window may have another size by now.
fn fit(s: &Sf) { let (w, h) = size(s); let q = surf(&s.rc); if s.win.is_some() && w > 0 && h > 0 && (w, h) != (q.w, q.h) { let (k, n) = (q.keep, q.frames); *q = Surface::new(w, h, q.f, q.z, q.st); q.keep = k; q.frames = n; } }
pub fn query_surface(vm: &mut Vm, h: u64, a: i32) -> Option<i32> {
    let s = match egl(vm).surfs.get(&h) { Some(s) => s, None => { fail(vm, BAD_SURFACE); return None; } };
    let q = surf(&s.rc);
    let (w, hh) = if s.win.is_some() { size(s) } else { (q.w, q.h) };
    Some(match a { 0x3057 => w, 0x3056 => hh, 0x3028 => s.cfg as i32, 0x3093 => if q.keep { 0x3094 } else { 0x3095 }, 0x3086 => 0x3084, 0x3058 => 0, 0x3090 | 0x3091 => 10000, 0x3092 => 10000, 0x3080 | 0x3081 => 0x305c, 0x3099 => 0x309a, 0x313d => 0, _ => { fail(vm, BAD_ATTRIBUTE); return None; } })
}
pub fn surface_attrib(vm: &mut Vm, h: u64, a: i32, v: i32) -> u64 { match egl(vm).surfs.get(&h) { Some(s) => { if a == 0x3093 { surf(&s.rc).keep = v == 0x3094; } 1 } None => fail(vm, BAD_SURFACE) } }
/// A frame is finished: it goes to the screen, and the thread waits until the one before it has been seen.
pub fn swap(vm: &mut Vm, h: u64) -> NRes {
    let e = egl(vm);
    let s = match e.surfs.get_mut(&h) { Some(s) => s, None => return Ok(fail(vm, BAD_SURFACE)) };
    let rc = s.rc.clone();
    let win = match &s.win { Some(w) => w.clone(), None => { if let Some(c) = context(vm) { c.last = None; c.dirty = true; if c.gpu.is_some() { host::swap(c, &rc, false); return Ok(1); } } surf(&rc).swap(); return Ok(1); } };
    if win.borrow().dead { return Ok(fail(vm, BAD_NATIVE_WINDOW)); }
    if !vm.ext.fw.game && vm.ext.fw.big < 400 { big(vm, &win); }
    let e = egl(vm);
    let s = e.surfs.get_mut(&h).unwrap();
    let now = vm.host.now();
    let every = vm.ext.fw.pulse.every();
    let late = { let w = win.borrow(); match &w.line { Some(l) => l.full(now), None => w.st == 0 && w.dirty } };
    // a little later than the beat, so that the compositor comes first
    let until = if now < s.at { s.at + 300_000 } else if late && s.tries < 8 { now + 1_000_000 } else { 0 };
    if until > now && until - now < 4 * every { s.tries += (now >= s.at) as u32; vm.t().wake_at = until; return Err(Trap::Block(Wait::Sleep)); }
    s.tries = 0;
    let q = surf(&s.rc);
    let far = context(vm).filter(|c| c.gpu.is_some());
    let shown = match far { Some(c) => host::swap(c, &rc, true), None => q.swap() };
    let solid = win.borrow().opaque() || !q.f.alpha();
    let (w, hh) = (q.w, q.h);
    fit(s);
    // another size: its memory is new
    if (q.w, q.h) != (w, hh) { if let Some(c) = context(vm) { if c.gpu.is_some() { host::attach(c); } } }
    e.frames += 1;
    if crate::gl::rec::on() && surf(&rc).card.is_none() { crate::gl::rec::swap(w, hh); }
    let b = match shown {
        Shown::Frame(f) => match as_video(&f) { Some(b) => Some(b), None => { f.solid.set(solid); Some(Bmp::drawn(Rc::new(f), solid)) } },
        Shown::Pixels(l) => { let mut px = l.px.take(); px.truncate((w * hh * 4) as usize); if solid { for p in px.chunks_exact_mut(4) { p[3] = 255; } } let b = Bmp::with(w, hh, Fmt::Rgba, px); b.opaque.set(solid); Some(b) }
        Shown::Nothing => None,
    };
    if api::watch() & 8 != 0 { tell(vm); }
    if let Some(c) = context(vm) { c.last = None; c.dirty = true; if let Some(m) = c.labels.pop() { vm.log(6, "gl", &m); } }
    let stamp = egl(vm).surfs.get_mut(&h).and_then(|s| s.stamp.take()).unwrap_or(now as i64);
    if let Some(b) = b { queue_at(vm, &win, Rc::new(b), stamp); super::view::at_once(vm, &win); }
    let at = super::pulse::next(vm);
    if let Some(s) = egl(vm).surfs.get_mut(&h) { s.at = at; }
    Ok(1)
}
/// Pictures that fill the screen, one after the other: is this a game that did not say so? Java looks twice.
fn big(vm: &mut Vm, w: &SurfRc) {
    let (w, s) = (w.borrow(), &vm.ext.fw.screen);
    if w.st != 0 || (w.w as i64 * w.h as i64) * 10 < (s.w as i64 * s.h as i64) * 9 { return; }
    vm.ext.fw.big += 1;
    if !matches!(vm.ext.fw.big, 40 | 300) { return; }
    let l = vm.ext.fw.main_looper;
    if l == 0 { return; }
    let r = vm.str_new("");
    let g = vm.global(r);
    vm.ext.fw.loopers[l as usize].cbs.push_back(super::os::Cb::Call(g, "Ltinydroid/Setelan;", "look(Ljava/lang/String;)V", vec![]));
    super::os::wake_looper(vm, l);
}
/// A frame that shows a picture of a video and nothing else is that picture: the compositor puts videos on the screen for much less.
fn as_video(f: &Frame) -> Option<Bmp> {
    if let Some((s, r, full, wide)) = f.planes() { return Some(Bmp::video(s.part(r, full, wide))); }
    let (t, r) = f.only()?;
    let b = t.other.as_ref()?.downcast_ref::<Rc<Bmp>>()?;
    let v = b.yuv.as_ref()?;
    // the texture has it as it was coded, however it is held
    let (w, h) = (v.crop[2] as f32, v.crop[3] as f32);
    let [l, tp, r, bt] = [r[0] * w, r[1] * h, r[2] * w, r[3] * h].map(|x| (x + 0.5).max(0.) as usize);
    if r < l + 16 || bt < tp + 16 { return None; }
    Some(Bmp::video(v.part([v.crop[0] + l, v.crop[1] + tp, (r - l).min(v.crop[2]), (bt - tp).min(v.crop[3])], v.full, v.bt709)))
}
/// What the last sixty frames cost, for TINYDROID_GL=time
fn tell(vm: &mut Vm) {
    use std::sync::atomic::Ordering::Relaxed;
    let e = egl(vm);
    if e.frames % 60 != 0 { return; }
    let now = vm.host.now();
    if e.told == 0 { e.told = now; }
    let (ns, t) = (crate::gl::show::NS.swap(0, Relaxed), crate::gl::show::TILES.swap(0, Relaxed));
    if context(vm).is_some_and(|c| c.gpu.is_some()) {
        let (calls, draws) = context(vm).map_or((0, 0), |c| (std::mem::take(&mut c.calls), std::mem::take(&mut c.draws)));
        let s = format!("frame of {:.1} ms on the graphics card: {} draw calls of {}, {:.2} ms until it was fetched", (now - e.told) as f64 / 60e6, draws / 60, calls / 60, host::waited() as f64 / 60e6);
        e.told = now;
        return vm.log(4, "gl", &s);
    }
    let (calls, draws, prims, kb, dns) = context(vm).map_or((0, 0, 0, 0, 0), |c| { let kb = c.s().tex.values().map(|t| t.lv.iter().flatten().map(|l| l.px.len()).sum::<usize>()).sum::<usize>() >> 10; let r = (std::mem::take(&mut c.calls), std::mem::take(&mut c.draws), std::mem::take(&mut c.prims), kb, std::mem::take(&mut c.dns)); r });
    let s = format!("frame of {:.1} ms: {:.2} ms in {} tiles, {:.2} ms in {} draw calls of {}, {} triangles; textures {kb} KiB", (now - e.told) as f64 / 60e6, ns as f64 / 60e6, t / 60, dns as f64 / 60e6, draws / 60, calls / 60, prims / 60);
    e.told = now;
    vm.log(4, "gl", &s);
}
/// What OpenGL holds, for the script command `gl`: the pictures of each kind, the biggest first, how much of each lies in memory unpacked, how much is packed, and what that takes (`look`).
#[cfg(feature = "trace")]
pub fn holds(vm: &mut Vm, look: &dyn Fn(usize, usize) -> [usize; 3]) -> String {
    let e = egl(vm);
    let mut seen = std::collections::HashSet::new();
    let mut all: Vec<(&str, String, usize, [usize; 3])> = vec![];
    let mut add = |seen: &mut std::collections::HashSet<usize>, kind: &'static str, what: String, p: *const u8, n: usize| if n > 0 && seen.insert(p as usize) { all.push((kind, what, n, look(p as usize, n))); };
    let of = |l: &Level| format!("{:?} {}x{}x{}", l.f, l.w, l.h, l.d);
    for (h, c) in &e.ctxs {
        let s = c.s();
        for (n, t) in &s.tex { for (i, l) in t.lv.iter().enumerate() { if let Some(l) = l { add(&mut seen, "texture", format!("{n}.{i} {} x{}", of(l), Rc::strong_count(l)), l.px.as_ptr(), l.px.len()); } } }
        for (n, r) in &s.ren { if let Some(l) = &r.lv { add(&mut seen, "renderbuffer", format!("{n} {} samples {}", of(l), r.samples), l.px.as_ptr(), l.px.len()); } }
        for (n, b) in &s.buf { add(&mut seen, "buffer", format!("{n}"), b.d.as_ptr(), b.d.capacity()); }
        if let Some(p) = &c.pass { add(&mut seen, "recording", format!("context {h:x}"), p.vtx.as_ptr() as *const u8, p.vtx.capacity() * 4); }
    }
    for (h, s) in &e.surfs {
        let q = surf(&s.rc);
        for (k, l) in [("pixels", &q.px), ("depth", &q.deep)] { if let Some(l) = l { add(&mut seen, "surface", format!("{h:x} {k} {}", of(l)), l.px.as_ptr(), l.px.len()); } }
        let shown = s.win.as_ref().and_then(|w| match &w.borrow().c { Content::Buf(b) => b.gl.clone(), _ => None });
        for p in q.pass.iter().chain(shown.as_ref().map(|f| &f.pass)) {
            add(&mut seen, "recording", format!("surface {h:x}"), p.vtx.as_ptr() as *const u8, p.vtx.capacity() * 4);
            for t in p.draws.iter().flat_map(|d| &d.tex) { for l in &t.hold { add(&mut seen, "held", of(l), l.px.as_ptr(), l.px.len()); } }
        }
    }
    all.sort_by_key(|x| std::cmp::Reverse(x.2));
    let mut o = String::new();
    for k in ["texture", "held", "renderbuffer", "surface", "buffer", "recording"] { let v: Vec<_> = all.iter().filter(|x| x.0 == k).collect(); let s = |f: &dyn Fn(&(&str, String, usize, [usize; 3])) -> usize| v.iter().map(|x| f(x)).sum::<usize>() >> 10; o += &format!("{k}: {} with {} KiB, open {}, packed {} into {}; ", v.len(), s(&|x| x.2), s(&|x| x.3[0]), s(&|x| x.3[1]), s(&|x| x.3[2])); }
    let k = crate::gl::COPIED.each_ref().map(|c| c.swap(0, std::sync::atomic::Ordering::Relaxed));
    o += &format!("written while somebody still looked at it, since the last time: {} copied, {} KiB, {} made anew, {} KiB", k[0], k[2] >> 10, k[1], k[3] >> 10);
    for x in all.iter().take(40) { o += &format!("\n  {} {}: {} KiB, open {}, packed {} into {}", x.0, x.1, x.2 >> 10, x.3[0] >> 10, x.3[1] >> 10, x.3[2] >> 10); }
    o
}
/// Threads take their contexts with them.
pub fn thread_gone(vm: &mut Vm, t: u32) { let e = egl(vm); e.errs.remove(&t); if let Some(c) = e.cur.remove(&t) { if let Some(c) = e.ctxs.get_mut(&c.ctx) { c.attach(None, None); } e.hot = None; } }

// ---- pictures that come from elsewhere ----
/// The moment that belongs to the next picture of a window
pub fn moment(vm: &mut Vm, s: u64, t: i64) -> u64 { match egl(vm).surfs.get_mut(&s) { Some(s) => { s.stamp = Some(t); 1 } None => fail(vm, BAD_SURFACE) } }
/// Put what a SurfaceTexture shows into its texture.
pub fn update_tex(vm: &mut Vm, s: &SurfRc) {
    let (id, n, b, at) = { let s = s.borrow(); (s.id, s.frames, match &s.c { Content::Buf(b) => b.clone(), _ => return }, s.stamp) };
    // the time belongs to the picture, not to the question
    egl(vm).shot.insert(id, (n as u32, at as u64));
    let n = match egl(vm).tex.get(&id) { Some(n) => *n, None => return };
    let c = match context(vm) { Some(c) => c, None => return };
    into_tex(c, &b, n, 4);
}
/// A picture becomes a texture: what `kind` is bound to under the name `n` (see Context::bound).
pub fn into_tex(c: &mut Context, b: &Rc<Bmp>, n: u32, kind: usize) {
    c.dirty = true;
    if c.gpu.is_some() {
        // the app turns it, with the matrix of the SurfaceTexture
        let level; let b = match &b.yuv { Some(f) if f.turn != 0 => { level = Rc::new(Bmp::video(f.turned(0))); &level } _ => b };
        let mut px = vec![0u32; (b.w * b.h) as usize];
        for (y, o) in px.chunks_exact_mut(b.w.max(1) as usize).enumerate() { b.line(y as i32, o); }
        return host::picture(c, n, b.w, b.h, unsafe { std::slice::from_raw_parts(px.as_ptr() as *const u8, px.len() * 4) });
    }
    let n = c.known(n, kind);
    let t = c.s().tex.get_mut(&n).unwrap();
    t.snap = None;
    if let (Some(f), 4) = (&b.yuv, kind) {
        f.look();
        let [cl, ct, cw, ch] = f.crop;
        let p = std::array::from_fn(|k| { let (o, st) = f.plane(k); let h = (k > 0) as usize; unsafe { f.px.as_ptr().add(o + (ct >> h) * st + (cl >> h)) } });
        let st = std::array::from_fn(|k| f.plane(k).1);
        t.yuv = Some((Planes { p, st, k: Yuv::of(f).floats() }, cw as i32, ch as i32, Rc::new(b.clone())));
        t.lv.clear();
        return;
    }
    t.yuv = None;
    let mut l = Level::new(F::Rgba8, b.w as usize, b.h as usize, 1);
    match &b.gl { Some(f) => f.paint([0, 0, b.w, b.h], l.px.as_mut_ptr(), l.row as isize, F::Rgba8), None => { let mut o = vec![0u32; b.w as usize]; for y in 0..b.h { b.line(y, &mut o); for (x, p) in o.iter().enumerate() { let o = l.at(x, y as usize, 0); l.px[o..o + 4].copy_from_slice(&p.to_le_bytes()); } } } }
    if kind == 4 { t.dim = Dim::Ext; }
    t.set(0, 0, Some(l));
}

// ---- functions of GLES and GL10 in Java ----
#[derive(Clone, Copy, PartialEq)]
enum P { Int, Long, Float, /* bytes of an element; an offset follows */ Arr(u8), Buf, Str, Strs }
struct Plan { k: usize, p: Vec<P>, ret: u8, own: u8, name: String, inst: bool }
/// Functions whose arguments are others than in C
const OWN: &[(&str, &str)] = &[("glShaderSource", "(ILjava/lang/String;)V"), ("glGetShaderInfoLog", ""), ("glGetProgramInfoLog", ""), ("glGetShaderSource", "(I)"), ("glGetActiveAttrib", "(II["), ("glGetActiveAttrib", "(IIL"), ("glGetActiveUniform", "(II["), ("glGetActiveUniform", "(IIL"), ("glGetActiveUniformBlockName", "(II)"), ("glGetTransformFeedbackVarying", "(II["), ("glGetTransformFeedbackVarying", "(IIL"), ("glMapBufferRange", ""), ("glGetBufferPointerv", "")];
fn plan(vm: &mut Vm, m: u32) -> Rc<Plan> {
    let name = String::from_utf8_lossy(vm.mname(m)).into_owned();
    let name = if name.starts_with("_gl") { name[1..].to_string() } else { name };
    let d = String::from_utf8_lossy(&vm.mdesc(m)).into_owned();
    let inst = vm.mth(m).access() & crate::class::ACC_STATIC == 0;
    let own = OWN.iter().position(|(n, s)| *n == name && d.starts_with(s)).map_or(0, |k| k as u8 + 1);
    let base = name.strip_suffix("Bounds").unwrap_or(&name);
    let k = api::find(base).unwrap_or(usize::MAX);
    let mut p = vec![];
    let s = d.as_bytes();
    let mut i = 1;
    while s[i] != b')' {
        match s[i] {
            b'J' => p.push(P::Long), b'F' => p.push(P::Float),
            b'[' if s[i + 1] == b'L' => { p.push(P::Strs); while s[i] != b';' { i += 1; } }
            b'[' => { p.push(P::Arr(match s[i + 1] { b'B' | b'Z' => 1, b'S' | b'C' => 2, b'J' | b'D' => 8, _ => 4 })); i += 2; }
            b'L' => { let e = d[i..].find(';').unwrap() + i; p.push(if d[i..e].ends_with("String") { P::Str } else { P::Buf }); i = e; }
            _ => p.push(P::Int),
        }
        i += 1;
    }
    let ret = s[i + 1];
    if k == usize::MAX && own == 0 && !name.starts_with('_') { vm.log(5, "gl", &format!("missing: {name}")); }
    let r = Rc::new(Plan { k, p, ret, own, name, inst });
    egl(vm).plans.insert(m, r.clone());
    r
}
/// The natives of the classes for OpenGL ES and EGL
pub fn library(vm: &mut Vm, m: u32, a: A) -> Option<NRes> {
    let d = vm.cls(vm.mth(m).class).desc().to_vec();
    if d.starts_with(b"Landroid/opengl/GLES") || &d[..] == b"Lcom/google/android/gles_jni/GLImpl;" { return Some(java(vm, m, a)); }
    let ours = if d.starts_with(b"Landroid/filterfw/core/") { "Ltinydroid/Effects;" } else if &d[..] == b"Lcom/google/android/gles_jni/EGLImpl;" { "Ltinydroid/Egl10;" } else if d.starts_with(b"Landroid/opengl/EGL") { "Ltinydroid/Egl;" } else { return None };
    let to = match vm.ext.fw.java.get(&m) { Some(t) => *t, None => {
        let n = String::from_utf8_lossy(vm.mname(m)).into_owned();
        // classes with statics share one class of ours
        if n == "_nativeClassInit" && !d.ends_with(b"EGL14;") && !d.ends_with(b"EGLImpl;") { return Some(Ok(0)); }
        let d = String::from_utf8_lossy(&vm.mdesc(m)).into_owned();
        let d = if vm.mth(m).access() & ACC_STATIC != 0 { d } else { format!("({}{}", String::from_utf8_lossy(vm.cls(vm.mth(m).class).desc()), &d[1..]) };
        let c = vm.boot(ours);
        let t = vm.try_method(c, &n, &d)?;
        vm.ext.fw.java.insert(m, t);
        t
    } };
    let (c, t) = (vm.mth(to).class, vm.t());
    if let Err(e) = vm.ensure_init(t, c) { return Some(Err(e)); }
    if vm.mname(m) != b"eglGetError" { forget(vm); }
    let n: usize = vm.mshorty(to)[1..].iter().map(|c| if matches!(c, b'J' | b'D') { 2 } else { 1 }).sum();
    let args: Vec<u32> = (0..n).map(|i| a.u(i)).collect();
    Some(Err(Trap::call(to, &args)))
}
/// A native method of one of the classes GLES10 to GLES32 or GLImpl
fn java(vm: &mut Vm, m: u32, a: A) -> NRes {
    let p = match egl(vm).plans.get(&m) { Some(p) => p.clone(), None => plan(vm, m) };
    if p.k == usize::MAX && p.own == 0 { return Ok(0); }
    let c = match context(vm) { Some(c) => c, None => { if !std::mem::replace(&mut egl(vm).said, true) { vm.log(6, "libEGL", "call to OpenGL ES API with no current context (logged once per process)"); } return Ok(0); } };
    if p.own != 0 { return own(vm, c, &p, a); }
    let mut x = Args::default();
    let (mut i, mut fl, mut s) = (0, 0, p.inst as usize);
    let mut keep: Vec<std::ffi::CString> = vec![];
    let mut list: Vec<u64> = vec![];
    // answers go to a safe place first: the array may be too short for them
    let asks = p.name.starts_with("glGet") || p.name.starts_with("glGen");
    let mut back: Option<(Ref, usize, usize)> = None;
    let mut tmp = [0u64; 64];
    let mut room = usize::MAX;
    for q in &p.p {
        match q {
            P::Int => { x.i[i] = a.i(s) as i64 as u64; i += 1; s += 1; }
            P::Long => { x.i[i] = a.j(s) as u64; i += 1; s += 2; }
            P::Float => { x.f[fl] = a.f(s); fl += 1; s += 1; }
            P::Arr(z) => {
                let (r, o) = (a.r(s), a.i(s + 1));
                s += 2;
                if r != 0 {
                    let n = vm.heap.len(r) as i64;
                    if o < 0 || o as i64 > n { return err("Ljava/lang/IllegalArgumentException;", "offset < 0 or beyond the array"); }
                    room = (n - o as i64) as usize;
                    let at = unsafe { vm.heap.ptr(r).add(8 + o as usize * *z as usize) };
                    if asks && back.is_none() && room * (*z as usize) < 512 { let b = room * *z as usize; unsafe { std::ptr::copy_nonoverlapping(at, tmp.as_mut_ptr() as *mut u8, b); } back = Some((r, 8 + o as usize * *z as usize, b)); x.i[i] = tmp.as_mut_ptr() as usize as u64; } else { x.i[i] = at as usize as u64; }
                }
                i += 1;
            }
            P::Buf => { let r = a.r(s); x.i[i] = if r == 0 { 0 } else { super::buf_at(vm, r) as usize as u64 }; i += 1; s += 1; }
            P::Str => { let r = a.r(s); let t = if r == 0 { String::new() } else { vm.str_get(r) }; keep.push(std::ffi::CString::new(t).unwrap_or_default()); x.i[i] = keep.last().unwrap().as_ptr() as usize as u64; i += 1; s += 1; }
            P::Strs => { let r = a.r(s); for k in 0..if r == 0 { 0 } else { vm.heap.len(r) } { let t = vm.str_get(vm.heap.r32(r, 8 + k * 4)); keep.push(std::ffi::CString::new(t).unwrap_or_default()); list.push(keep.last().unwrap().as_ptr() as usize as u64); } x.i[i] = list.as_ptr() as usize as u64; i += 1; s += 1; }
        }
    }
    // more than the array holds
    let n = &p.name;
    let need = if n.starts_with("glDelete") || n.starts_with("glGen") && !n.ends_with("Mipmap") { x.n(0).max(0) as usize } else if let Some(r) = n.strip_prefix("glUniform") { let k = if r.starts_with("Matrix") { let d: Vec<usize> = r.bytes().filter(|b| b.is_ascii_digit()).map(|b| (b - b'0') as usize).collect(); d[0] * d.last().unwrap() } else { r.bytes().next().map_or(1, |b| b.wrapping_sub(b'0') as usize) }; if r.ends_with('v') { x.n(1).max(0) as usize * k } else { 0 } } else { 0 };
    if room != usize::MAX && need > room { return err("Ljava/lang/IllegalArgumentException;", "length - offset < count < needed"); }
    let r = api::call(c, p.k, &x);
    if let Some((r, o, n)) = back { unsafe { std::ptr::copy_nonoverlapping(tmp.as_ptr() as *const u8, vm.heap.ptr(r).add(o), n); } }
    Ok(match p.ret { b'V' => 0, b'Z' => (r as u8 != 0) as u64, b'L' => if r < 4096 { 0 } else { let t = unsafe { std::ffi::CStr::from_ptr(r as usize as *const _) }.to_string_lossy().into_owned(); vm.str_new(&t) as u64 }, b'J' => r, _ => r as u32 as u64 })
}
fn own(vm: &mut Vm, c: &mut Context, p: &Plan, a: A) -> NRes {
    let s = p.inst as usize;
    let call = |c: &mut Context, n: &str, v: &[u64]| { let mut x = Args::default(); x.i[..v.len()].copy_from_slice(v); api::call(c, api::find(n).unwrap(), &x) };
    let mut buf = vec![0u8; 256];
    let (id, ix) = (a.u(s) as u64, a.u(s + 1) as u64);
    let text = |vm: &mut Vm, b: &[u8]| { let n = b.iter().position(|c| *c == 0).unwrap_or(b.len()); let t = String::from_utf8_lossy(&b[..n]).into_owned(); Ok(vm.str_new(&t) as u64) };
    match &p.name[..] {
        "glShaderSource" => { let r = a.r(s + 1); if r == 0 { return err("Ljava/lang/IllegalArgumentException;", "string == null"); } let t = std::ffi::CString::new(vm.str_get(r).replace('\0', " ")).unwrap(); let q = t.as_ptr() as usize as u64; call(c, "glShaderSource", &[id, 1, &q as *const u64 as usize as u64, 0]); Ok(0) }
        n @ ("glGetShaderInfoLog" | "glGetProgramInfoLog" | "glGetShaderSource") => { buf.resize(1 << 16, 0); let (q, z) = (buf.as_mut_ptr() as usize as u64, buf.len() as u64); call(c, n, &[id, z, 0, q]); text(vm, &buf) }
        n @ ("glGetActiveAttrib" | "glGetActiveUniform" | "glGetTransformFeedbackVarying") => {
            let mut v = [0u32; 2];
            call(c, n, &[id, ix, 256, 0, &mut v[0] as *mut u32 as usize as u64, &mut v[1] as *mut u32 as usize as u64, buf.as_mut_ptr() as usize as u64]);
            let arr = matches!(p.p[2], P::Arr(_));
            for k in 0..2 {
                if arr { let (r, o) = (a.r(s + 2 + k * 2), a.u(s + 3 + k * 2)); if r != 0 && o < vm.heap.len(r) { vm.heap.w32(r, 8 + o * 4, v[k]); } } else { let r = a.r(s + 2 + k); if r != 0 { unsafe { (super::buf_at(vm, r) as *mut u32).write_unaligned(v[k]); } } }
            }
            text(vm, &buf)
        }
        "glGetActiveUniformBlockName" => { call(c, "glGetActiveUniformBlockName", &[id, ix, 256, 0, buf.as_mut_ptr() as usize as u64]); text(vm, &buf) }
        n => {
            // memory of a buffer object as a direct buffer
            let (at, len) = if n == "glMapBufferRange" { (call(c, n, &[id, ix, a.u(s + 2) as u64, a.u(s + 3) as u64]), a.u(s + 2)) } else { let mut q = 0u64; let mut z = 0u32; call(c, n, &[id, ix, &mut q as *mut u64 as usize as u64]); call(c, "glGetBufferParameteriv", &[id, 0x9120, &mut z as *mut u32 as usize as u64]); (q, z) };
            if at == 0 { return Ok(0); }
            let k = vm.boot("Ljava/nio/DirectByteBuffer;");
            super::os::mk(vm, k, "(JI)V", &[at as u32, (at >> 32) as u32, len])
        }
    }
}

// ---- what the Java side of EGL asks for (java/tinydroid/Egl.java) ----
/// The native half of a Surface or of a SurfaceTexture
fn window(vm: &mut Vm, o: Ref) -> Option<SurfRc> {
    if o == 0 { return None; }
    let k = vm.heap.class_of(o);
    let f = if vm.find_field(k, b"mSurfaceTexture", None).is_some() { "mSurfaceTexture" } else { "mNativeObject" };
    if vm.find_field(k, f.as_bytes(), None).is_none() { return None; }
    let h = vm.get_field(o, f);
    if h == 0 { None } else { Some(unsafe { &*(h as usize as *const SurfRc) }.clone()) }
}
fn pairs(vm: &Vm, r: Ref, off: i32) -> Vec<(i32, i32)> { let mut v = vec![]; if r == 0 { return v; } let n = vm.heap.len(r) as i32; let mut i = off.max(0); while i + 1 < n { let k = vm.heap.r32(r, 8 + i as u32 * 4) as i32; if k == 0x3038 { break; } v.push((k, vm.heap.r32(r, 12 + i as u32 * 4) as i32)); i += 2; } v }
pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Egl;");
    n.n("error", |vm, _| Ok(error(vm) as u64));
    n.n("fail", |vm, a| { fail(vm, a.u(0)); Ok(0) });
    n.n("choose", |vm, a| { let v = choose(&pairs(vm, a.r(0), a.i(1))); let v: Vec<i32> = v.into_iter().map(|x| x as i32).collect(); Ok(vm.arr_ints(&v) as u64) });
    n.n("config", |vm, a| Ok(match config(a.u(0), a.i(1)) { Some(v) => v as u32 as u64, None => { fail(vm, BAD_ATTRIBUTE); i32::MIN as u32 as u64 } }));
    n.n("context", |vm, a| Ok(create_context(vm, a.j(0) as u64, a.i(2))));
    n.n("destroyContext", |vm, a| Ok(destroy_context(vm, a.j(0) as u64)));
    n.n("window", |vm, a| match window(vm, a.r(1)) { Some(w) => Ok(create_window(vm, a.u(0), w, 0)), None => Ok(fail(vm, BAD_NATIVE_WINDOW)) });
    n.n("pbuffer", |vm, a| Ok(create_pbuffer(vm, a.u(0), a.i(1), a.i(2))));
    n.n("destroySurface", |vm, a| Ok(destroy_surface(vm, a.j(0) as u64)));
    n.n("make", |vm, a| Ok(make_current(vm, a.j(0) as u64, a.j(2) as u64, a.j(4) as u64)));
    n.n("swap", |vm, a| swap(vm, a.j(0) as u64));
    n.n("moment", |vm, a| Ok(moment(vm, a.j(0) as u64, a.j(2))));
    n.n("query", |vm, a| Ok(query_surface(vm, a.j(0) as u64, a.i(2)).map_or(i32::MIN, |v| v) as u32 as u64));
    n.n("attrib", |vm, a| Ok(surface_attrib(vm, a.j(0) as u64, a.i(2), a.i(3))));
    n.n("current", |vm, a| { let c = current(vm); Ok(match a.i(0) { 0 => c.ctx, 1 => c.draw, _ => c.read }) });
    n.n("version", |vm, a| Ok(egl(vm).ctxs.get(&(a.j(0) as u64)).map_or(0, |c| c.asked as u64)));

    n.class("Landroid/opengl/GLUtils;");
    fn format(vm: &Vm, r: Ref) -> Option<(&'static Rc<Bmp>, u32, u32)> { if r == 0 { return None; } let b = bmp(vm.get_field(r, "mNativePtr") as i64); if b.px.is_empty() { return None; } Some(match b.fmt { Fmt::Rgba => (b, 0x1908, 0x1401), Fmt::Rgb565 => (b, 0x1907, 0x8363), Fmt::A8 => (b, 0x1906, 0x1401), Fmt::Argb4444 => (b, 0x1908, 0x8033), Fmt::F16 => (b, 0x1908, 0x140b), _ => return None }) }
    n.n("native_getInternalFormat", |vm, a| Ok(format(vm, a.r(0)).map_or(u32::MAX, |f| f.1) as u64));
    n.n("native_getType", |vm, a| Ok(format(vm, a.r(0)).map_or(u32::MAX, |f| f.2) as u64));
    fn upload(vm: &mut Vm, b: &Rc<Bmp>, f: impl FnOnce(&mut Context, u64)) -> NRes { let c = match context(vm) { Some(c) => c, None => return Ok(0) }; if c.gpu.is_some() { let p = b.px.borrow(); host::upload(c, |c| f(c, p.as_ptr() as usize as u64)); return Ok(0); } let old = (std::mem::replace(&mut c.unpack, Store { align: 1, ..Default::default() }), std::mem::take(&mut c.unpackb)); let p = b.px.borrow(); f(c, p.as_ptr() as usize as u64); (c.unpack, c.unpackb) = old; Ok(0) }
    // target, level, internal format, bitmap, type, border
    n.n("native_texImage2D", |vm, a| { let (b, f, t) = match format(vm, a.r(3)) { Some(f) => f, None => return Ok(u32::MAX as u64) }; let i = if a.i(2) < 0 { f } else { a.u(2) }; let t = if a.i(4) < 0 { t } else { a.u(4) }; let (g, l) = (a.u(0), a.i(1)); upload(vm, b, |c, p| { let mut x = Args::default(); x.i[..9].copy_from_slice(&[g as u64, l as u64, i as u64, b.w as u64, b.h as u64, 0, f as u64, t as u64, p]); api::call(c, api::find("glTexImage2D").unwrap(), &x); }) });
    // target, level, x, y, bitmap, format, type
    n.n("native_texSubImage2D", |vm, a| { let (b, f, t) = match format(vm, a.r(4)) { Some(f) => f, None => return Ok(u32::MAX as u64) }; let (g, l, x, y) = (a.u(0), a.i(1), a.i(2), a.i(3)); upload(vm, b, |c, p| { let mut z = Args::default(); z.i[..9].copy_from_slice(&[g as u64, l as u64, x as u64, y as u64, b.w as u64, b.h as u64, f as u64, t as u64, p]); api::call(c, api::find("glTexSubImage2D").unwrap(), &z); }) });
}
