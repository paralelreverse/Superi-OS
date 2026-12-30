//! Applications without Java: android.app.NativeActivity, its input queue, and what else native code asks libandroid for:
//! the events, the configuration, and sensors, of which there are none.
use super::hle::*;
use super::jni::{global, lookup};
use super::proc::*;
use crate::fw::input::Me;
use crate::fw::os::*;
use crate::fw::res::Config;
use crate::heap::Ref;
use crate::vfs::*;
use crate::fw::os::Watch;
use crate::vm::*;
use std::collections::VecDeque;

/// ANativeActivity with its callbacks behind it, and what only the runtime wants to know
#[repr(C)]
struct Act { calls: u64, vm: u64, env: u64, clazz: u64, internal: u64, external: u64, sdk: i32, instance: u64, assets: u64, obb: u64, table: [u64; 16], win: u64, seen: (i32, i32), rect: [i32; 4], size: u64 }
fn act(h: i64) -> &'static mut Act { unsafe { &mut *(h as usize as *mut Act) } }
const START: usize = 0; const RESUME: usize = 1; const SAVE: usize = 2; const PAUSE: usize = 3; const STOP: usize = 4; const DESTROY: usize = 5; const FOCUS: usize = 6;
const WINDOW: usize = 7; const RESIZED: usize = 8; const REDRAW: usize = 9; const NO_WINDOW: usize = 10; const QUEUE: usize = 11; const NO_QUEUE: usize = 12; const RECT: usize = 13; const CONFIG: usize = 14; const MEMORY: usize = 15;
fn text(s: &str) -> u64 { std::ffi::CString::new(s).unwrap_or_default().into_raw() as usize as u64 }
/// A native method is entered again after every interruption: is its guest function still running?
fn resume(vm: &mut Vm) -> Option<NRes> { let fp = vm.t().fp; if vm.ctx().map_or(false, |c| c.frames.last().map_or(false, |f| f.vmfp == fp)) { Some(pump(vm, SLICE)) } else { None } }
fn thrown(vm: &mut Vm) -> NRes { let c = vm.ctx().unwrap(); if c.exc != 0 { let e = std::mem::take(&mut c.exc); return Err(Trap::Throw(e)); } Ok(0) }
fn tell(vm: &mut Vm, h: i64, k: usize, x: &[u64]) -> NRes { tell_then(vm, h, k, x, |vm, _, _| thrown(vm)) }
fn tell_then(vm: &mut Vm, h: i64, k: usize, x: &[u64], after: After) -> NRes {
    let f = act(h).table[k];
    if f == 0 { return Ok(0); }
    let mut v = vec![h as u64];
    v.extend(x);
    call(vm, f, &v, after, &[h as u64])
}
fn give_window(w: u64) { if w != 0 { super::ndk::window_release(w); } }

// ---- events ----
#[derive(Clone, Default)]
struct Key { dev: i32, src: i32, act: i32, code: i32, scan: i32, meta: i32, rep: i32, flags: i32, down: i64, time: i64 }
enum Kind { Key(Key), Motion(Me) }
struct Ev { id: i64, k: Kind }
/// `out`: events that native code holds. `fd` is readable while something waits
struct Queue { weak: u32, home: u32, fd: i32, wait: VecDeque<Box<Ev>>, out: Vec<u64>, reader: u32 }
fn queue(h: u64) -> &'static mut Queue { unsafe { &mut *(h as usize as *mut Queue) } }
fn ev(h: u64) -> &'static Ev { unsafe { &*(h as usize as *const Ev) } }
fn flag(vm: &mut Vm, fd: i32, on: bool) { if let Ok(f) = vm.ext.files.get(fd) { if let FKind::Event(v) = &mut f.borrow_mut().kind { *v = on as u64; } } }
fn send(vm: &mut Vm, h: u64, k: Kind) -> NRes {
    vm.ext.fw.seq += 1;
    let (id, q) = (vm.ext.fw.seq as i64, queue(h));
    q.wait.push_back(Box::new(Ev { id, k }));
    flag(vm, q.fd, true);
    crate::natives::io::wake_io(vm);
    Ok(id as u64)
}
/// Java's side of the queue hears about it on its own thread
fn finish(vm: &mut Vm, h: u64, e: u64, handled: bool) {
    let q = queue(h);
    let Some(i) = q.out.iter().position(|x| *x == e) else { return };
    q.out.swap_remove(i);
    let id = unsafe { Box::from_raw(e as usize as *mut Ev) }.id;
    let w = vm.globals[q.weak as usize];
    let o = if w == 0 { 0 } else { vm.heap.r32(w, vm.heap.referent_off) };
    if o == 0 { return; }
    let g = vm.global(o);
    vm.ext.fw.loopers[q.home as usize].cbs.push_back(Cb::Call(g, "Landroid/view/InputQueue;", "finishInputEvent(JZ)V", vec![id as u32, (id >> 32) as u32, handled as u32]));
    wake_looper(vm, q.home);
}
fn key(e: u64) -> &'static Key { static NONE: Key = Key { dev: 0, src: 0, act: 0, code: 0, scan: 0, meta: 0, rep: 0, flags: 0, down: 0, time: 0 }; match &ev(e).k { Kind::Key(k) => k, _ => &NONE } }
fn motion(e: u64) -> Option<&'static Me> { match &ev(e).k { Kind::Motion(m) => Some(m), _ => None } }

/// Something for the activity to do on the main thread
fn later(vm: &mut Vm, a: u64, sig: &'static str, args: Vec<u32>) {
    let o = vm.globals[(act(a as i64).clazz >> 3) as u32 as usize];
    let g = vm.global(o);
    let l = vm.ext.fw.main_looper;
    let class = if sig == "finish()V" { "Landroid/app/Activity;" } else { "Landroid/app/NativeActivity;" };
    vm.ext.fw.loopers[l as usize].cbs.push_back(Cb::Call(g, class, sig, args));
    wake_looper(vm, l);
}

pub fn register(n: &mut Nats) {
    n.class("Landroid/app/NativeActivity;");
    // this, path, function, queue, internal, obb, external, sdk, assets, state, loader, library path
    n.n("loadNativeCode", |vm, a| {
        if vm.t().nstate == 0 {
            let (path, loader) = (vm.str_get(a.r(1)), crate::natives::lang::loader_id(vm, a.r(10)));
            let e = super::jni::load(vm, &path, loader)?;
            if e != 0 { vm.t().saved = 0; let s = vm.str_get(e as Ref); vm.log(6, "NativeActivity", &s); return Ok(0); }
            vm.t().nstate = 1;
        } else if let Some(r) = resume(vm) { return r; }
        let (path, f) = (vm.str_get(a.r(1)), vm.str_get(a.r(2)));
        let Some(base) = vm.proc().libs.iter().find(|l| l.0 == path).map(|l| l.1) else { return Ok(0) };
        let Some(f) = lookup(base, &f) else { vm.log(6, "NativeActivity", &format!("no function {f} in {path}")); return Ok(0) };
        let s = |vm: &mut Vm, r: Ref| if r == 0 { 0 } else { let s = vm.str_get(r); text(&s) };
        let mut x = Box::new(Act { calls: 0, vm: vm.proc().jvm, env: vm.proc().env, clazz: global(vm, a.r(0)), internal: s(vm, a.r(4)), external: s(vm, a.r(6)), sdk: a.i(7), instance: 0, assets: vm.get_field(a.r(8), "mObject"), obb: s(vm, a.r(5)), table: [0; 16], win: 0, seen: (0, 0), rect: [0; 4], size: 0 });
        x.calls = x.table.as_ptr() as usize as u64;
        let h = Box::into_raw(x) as usize as u64;
        // what the activity saved, in memory of its own
        let (st, len) = if a.r(9) == 0 { (0, 0) } else { let n = vm.heap.len(a.r(9)) as u64; let p = g_alloc(n.max(1), 16); unsafe { std::ptr::copy_nonoverlapping(vm.heap.ptr(a.r(9)).add(8), p as usize as *mut u8, n as usize) }; (p, n) };
        call(vm, f, &[h, st, len], |vm, _, st| { g_free(st[1]); thrown(vm)?; Ok(st[0]) }, &[h, st])
    });
    n.n("getDlError", |vm, _| Ok(vm.str_new("see the log") as u64));
    n.n("unloadNativeCode", |vm, a| { if let Some(r) = resume(vm) { return r; } if a.j(1) == 0 { return Ok(0); } tell(vm, a.j(1), DESTROY, &[]) });
    macro_rules! plain { ($($n:expr, $k:expr;)*) => { $(n.n($n, |vm, a| { if let Some(r) = resume(vm) { return r; } if a.j(1) == 0 { return Ok(0); } tell(vm, a.j(1), $k, &[]) });)* } }
    plain! { "onStartNative", START; "onResumeNative", RESUME; "onPauseNative", PAUSE; "onStopNative", STOP; "onConfigurationChangedNative", CONFIG; "onLowMemoryNative", MEMORY; }
    n.n("onWindowFocusChangedNative", |vm, a| { if let Some(r) = resume(vm) { return r; } tell(vm, a.j(1), FOCUS, &[a.z(3) as u64]) });
    n.n("onSaveInstanceStateNative", |vm, a| {
        if let Some(r) = resume(vm) { return r; }
        let p = &act(a.j(1)).size as *const u64 as usize as u64;
        tell_then(vm, a.j(1), SAVE, &[p], |vm, p, st| { thrown(vm)?; if p == 0 { return Ok(0); } let n = act(st[0] as i64).size as usize; let r = vm.arr_bytes(unsafe { std::slice::from_raw_parts(p as usize as *const u8, n) }); g_free(p); Ok(r as u64) })
    });
    n.n("onSurfaceCreatedNative", |vm, a| {
        if let Some(r) = resume(vm) { return r; }
        let x = act(a.j(1));
        give_window(x.win);
        x.win = super::ndk::window_for(vm, a.r(3));
        if x.win == 0 { return Ok(0); }
        x.seen = super::ndk::window_size(x.win);
        tell(vm, a.j(1), WINDOW, &[x.win])
    });
    n.n("onSurfaceChangedNative", |vm, a| {
        if let Some(r) = resume(vm) { return r; }
        let x = act(a.j(1));
        if x.win == 0 { return Ok(0); }
        let s = super::ndk::window_size(x.win);
        if std::mem::replace(&mut x.seen, s) == s { return Ok(0); }
        tell(vm, a.j(1), RESIZED, &[x.win])
    });
    n.n("onSurfaceRedrawNeededNative", |vm, a| { if let Some(r) = resume(vm) { return r; } let w = act(a.j(1)).win; if w == 0 { return Ok(0); } tell(vm, a.j(1), REDRAW, &[w]) });
    n.n("onSurfaceDestroyedNative", |vm, a| {
        if let Some(r) = resume(vm) { return r; }
        let w = act(a.j(1)).win;
        if w == 0 { return Ok(0); }
        if act(a.j(1)).table[NO_WINDOW] == 0 { act(a.j(1)).win = 0; give_window(w); return Ok(0); }
        tell_then(vm, a.j(1), NO_WINDOW, &[w], |vm, _, st| { let x = act(st[0] as i64); give_window(std::mem::take(&mut x.win)); thrown(vm) })
    });
    n.n("onInputQueueCreatedNative", |vm, a| { if let Some(r) = resume(vm) { return r; } tell(vm, a.j(1), QUEUE, &[a.j(3) as u64]) });
    n.n("onInputQueueDestroyedNative", |vm, a| { if let Some(r) = resume(vm) { return r; } tell(vm, a.j(1), NO_QUEUE, &[a.j(3) as u64]) });
    n.n("onContentRectChangedNative", |vm, a| {
        if let Some(r) = resume(vm) { return r; }
        let x = act(a.j(1));
        x.rect = [a.i(3), a.i(4), a.i(3) + a.i(5), a.i(4) + a.i(6)];
        tell(vm, a.j(1), RECT, &[x.rect.as_ptr() as usize as u64])
    });

    n.class("Landroid/view/InputQueue;");
    n.n("nativeInit", |vm, a| {
        let (weak, home) = (vm.global(a.r(0)), looper_of(vm));
        let fd = vm.ext.files.add(OpenFile { kind: FKind::Event(0), pos: 0, flags: 0, path: String::new() }) as i32;
        Ok(crate::handle(Queue { weak, home, fd, wait: VecDeque::new(), out: vec![], reader: 0 }))
    });
    n.n("nativeDispose", |vm, a| {
        let q = unsafe { Box::from_raw(queue(a.j(0) as u64)) };
        for l in vm.ext.fw.loopers.iter_mut() { l.fds.retain(|f| f.fd != q.fd); }
        for e in &q.out { unsafe { drop(Box::from_raw(*e as usize as *mut Ev)) } }
        let _ = vm.ext.files.close(q.fd);
        vm.drop_global(q.weak);
        Ok(0)
    });
    n.n("nativeSendKeyEvent", |vm, a| {
        let o = a.r(2);
        let i = |f: &str| vm.get_field(o, f) as u32 as i32;
        let ms = |f: &str| vm.get_field(o, f) as i64 * 1_000_000;
        let k = Key { dev: i("mDeviceId"), src: i("mSource"), act: i("mAction"), code: i("mKeyCode"), scan: i("mScanCode"), meta: i("mMetaState"), rep: i("mRepeatCount"), flags: i("mFlags") | if a.z(3) { 0x2000_0000 } else { 0 }, down: ms("mDownTime"), time: ms("mEventTime") };
        send(vm, a.j(0) as u64, Kind::Key(k))
    });
    n.n("nativeSendMotionEvent", |vm, a| { let m = crate::fw::input::me(vm.get_field(a.r(2), "mNativePtr") as i64).clone(); send(vm, a.j(0) as u64, Kind::Motion(m)) });
}

fn config(h: u64) -> &'static mut Config { unsafe { &mut *(h as usize as *mut Config) } }
pub fn functions(r: &mut dyn Table) {
    macro_rules! x { ($c:ident, $i:expr) => { $c.cpu.x[$i] } }
    // ---- the activity ----
    r.f("ANativeActivity_finish", |vm, c| { later(vm, x!(c, 0), "finish()V", vec![]); Ok(0) });
    r.f("ANativeActivity_setWindowFormat", |vm, c| { later(vm, x!(c, 0), "setWindowFormat(I)V", vec![x!(c, 1) as u32]); Ok(0) });
    r.f("ANativeActivity_setWindowFlags", |vm, c| { let (on, off) = (x!(c, 1) as u32, x!(c, 2) as u32); later(vm, x!(c, 0), "setWindowFlags(II)V", vec![on, on | off]); Ok(0) });
    r.f("ANativeActivity_showSoftInput", |vm, c| { later(vm, x!(c, 0), "showIme(I)V", vec![x!(c, 1) as u32]); Ok(0) });
    r.f("ANativeActivity_hideSoftInput", |vm, c| { later(vm, x!(c, 0), "hideIme(I)V", vec![x!(c, 1) as u32]); Ok(0) });

    // ---- the queue ----
    r.f("AInputQueue_attachLooper", |vm, c| {
        let q = queue(x!(c, 0));
        for l in vm.ext.fw.loopers.iter_mut() { l.fds.retain(|f| f.fd != q.fd); }
        let l = x!(c, 1) as usize;
        if l == 0 || l >= vm.ext.fw.loopers.len() { return Ok(0); }
        q.reader = l as u32;
        vm.ext.fw.loopers[l].fds.push(Watch { fd: q.fd, ident: if x!(c, 3) != 0 { -2 } else { x!(c, 2) as i32 }, call: x!(c, 3), data: x!(c, 4) });
        wake_looper(vm, l as u32);
        Ok(0)
    });
    r.f("AInputQueue_detachLooper", |vm, c| { let q = queue(x!(c, 0)); for l in vm.ext.fw.loopers.iter_mut() { l.fds.retain(|f| f.fd != q.fd); } Ok(0) });
    r.f("AInputQueue_hasEvents", |_, c| Ok(!queue(x!(c, 0)).wait.is_empty() as u64));
    r.f("AInputQueue_getEvent", |vm, c| {
        let q = queue(x!(c, 0));
        let e = q.wait.pop_front();
        if q.wait.is_empty() { flag(vm, q.fd, false); }
        let Some(e) = e else { return Ok(-11i32 as u32 as u64) };
        let p = Box::into_raw(e) as usize as u64;
        q.out.push(p);
        unsafe { *(x!(c, 1) as usize as *mut u64) = p; }
        Ok(0)
    });
    r.f("AInputQueue_preDispatchEvent", |vm, c| { let e = x!(c, 1); if key(e).flags & 0x2000_0000 == 0 { return Ok(0); } finish(vm, x!(c, 0), e, false); Ok(1) });
    r.f("AInputQueue_finishEvent", |vm, c| { finish(vm, x!(c, 0), x!(c, 1), x!(c, 2) as i32 != 0); Ok(0) });
    r.f("AInputEvent_getType", |_, c| Ok(match ev(x!(c, 0)).k { Kind::Key(_) => 1, _ => 2 }));
    r.f("AInputEvent_getDeviceId", |_, c| Ok(match &ev(x!(c, 0)).k { Kind::Key(k) => k.dev, Kind::Motion(m) => m.dev } as u32 as u64));
    r.f("AInputEvent_getSource", |_, c| Ok(match &ev(x!(c, 0)).k { Kind::Key(k) => k.src, Kind::Motion(m) => m.src } as u32 as u64));
    r.f("AInputEvent_getDisplayId", |_, _| Ok(0));
    macro_rules! ki { ($($n:expr, $f:ident;)*) => { $(r.f($n, |_, c| Ok(key(x!(c, 0)).$f as u32 as u64));)* } }
    ki! { "AKeyEvent_getAction", act; "AKeyEvent_getFlags", flags; "AKeyEvent_getKeyCode", code; "AKeyEvent_getScanCode", scan; "AKeyEvent_getMetaState", meta; "AKeyEvent_getRepeatCount", rep; }
    r.f("AKeyEvent_getDownTime", |_, c| Ok(key(x!(c, 0)).down as u64));
    r.f("AKeyEvent_getEventTime", |_, c| Ok(key(x!(c, 0)).time as u64));
    macro_rules! mi { ($($n:expr, $f:ident;)*) => { $(r.f($n, |_, c| Ok(motion(x!(c, 0)).map_or(0, |m| m.$f as u32 as u64)));)* } }
    mi! { "AMotionEvent_getAction", act; "AMotionEvent_getFlags", flags; "AMotionEvent_getMetaState", meta; "AMotionEvent_getButtonState", btn; "AMotionEvent_getEdgeFlags", edge; "AMotionEvent_getClassification", cls; "AMotionEvent_getActionButton", abtn; }
    r.f("AMotionEvent_getDownTime", |_, c| Ok(motion(x!(c, 0)).map_or(0, |m| m.down as u64)));
    r.f("AMotionEvent_getEventTime", |_, c| Ok(motion(x!(c, 0)).map_or(0, |m| m.at(-1).0 as u64)));
    r.f("AMotionEvent_getHistoricalEventTime", |_, c| Ok(motion(x!(c, 0)).map_or(0, |m| m.at(x!(c, 1) as i32).0 as u64)));
    r.f("AMotionEvent_getHistorySize", |_, c| Ok(motion(x!(c, 0)).map_or(0, |m| m.s.len() as u64 - 1)));
    r.f("AMotionEvent_getPointerCount", |_, c| Ok(motion(x!(c, 0)).map_or(0, |m| m.ids.len() as u64)));
    r.f("AMotionEvent_getPointerId", |_, c| Ok(motion(x!(c, 0)).and_then(|m| m.ids.get(x!(c, 1) as usize)).map_or(-1, |i| i.0) as u32 as u64));
    r.f("AMotionEvent_getToolType", |_, c| Ok(motion(x!(c, 0)).and_then(|m| m.ids.get(x!(c, 1) as usize)).map_or(0, |i| i.1) as u32 as u64));
    fn answer(c: &mut Ctx, v: f32) -> NRes { c.cpu.v[0] = [v.to_bits() as u64, 0]; Ok(c.cpu.x[0]) }
    r.f("AMotionEvent_getXOffset", |_, c| { let v = motion(x!(c, 0)).map_or(0., |m| m.ox); answer(c, v) });
    r.f("AMotionEvent_getYOffset", |_, c| { let v = motion(x!(c, 0)).map_or(0., |m| m.oy); answer(c, v) });
    for n in ["AMotionEvent_getXPrecision", "AMotionEvent_getYPrecision"] { r.f(n, |_, c| answer(c, 1.0)); }
    // the axis is a number in the name: -1 stands for the argument
    macro_rules! ax { ($($n:expr, $h:expr, $k:expr, $raw:expr;)*) => { $(
        r.f(concat!("AMotionEvent_get", $n), |_, c| { let p = x!(c, 1) as i32; let v = motion(x!(c, 0)).map_or(0., |m| if $raw { m.raw($k, p, -1) } else { m.val($k, p, -1) }); answer(c, v) });
        r.f(concat!("AMotionEvent_getHistorical", $n), |_, c| { let (p, h) = (x!(c, 1) as i32, x!(c, 2) as i32); let v = motion(x!(c, 0)).map_or(0., |m| if $raw { m.raw($k, p, h) } else { m.val($k, p, h) }); answer(c, v) });
    )* } }
    ax! { "RawX", 0, 0, true; "RawY", 0, 1, true; "X", 0, 0, false; "Y", 0, 1, false; "Pressure", 0, 2, false; "Size", 0, 3, false; "TouchMajor", 0, 4, false; "TouchMinor", 0, 5, false; "ToolMajor", 0, 6, false; "ToolMinor", 0, 7, false; "Orientation", 0, 8, false; }
    r.f("AMotionEvent_getAxisValue", |_, c| { let v = motion(x!(c, 0)).map_or(0., |m| m.val(x!(c, 1) as i32, x!(c, 2) as i32, -1)); answer(c, v) });
    r.f("AMotionEvent_getHistoricalAxisValue", |_, c| { let v = motion(x!(c, 0)).map_or(0., |m| m.val(x!(c, 1) as i32, x!(c, 2) as i32, x!(c, 3) as i32)); answer(c, v) });

    // ---- the configuration ----
    r.f("AConfiguration_new", |_, _| Ok(crate::handle(Config::default())));
    r.f("AConfiguration_delete", |_, c| { if x!(c, 0) != 0 { unsafe { drop(Box::from_raw(config(x!(c, 0)))) } } Ok(0) });
    r.f("AConfiguration_fromAssetManager", |_, c| { *config(x!(c, 0)) = crate::fw::assets::config_of(x!(c, 1)); Ok(0) });
    r.f("AConfiguration_copy", |_, c| { *config(x!(c, 0)) = *config(x!(c, 1)); Ok(0) });
    macro_rules! cg { ($($n:expr, $c:ident => $v:expr;)*) => { $(r.f(concat!("AConfiguration_get", $n), |_, c| { let $c = config(x!(c, 0)); Ok(($v) as u64) });)* } }
    cg! { "Mcc", c => c.mcc; "Mnc", c => c.mnc; "Orientation", c => c.orient; "Touchscreen", c => c.touch; "Density", c => c.density; "Keyboard", c => c.kbd; "Navigation", c => c.nav;
        "KeysHidden", c => c.iflags & 3; "NavHidden", c => c.iflags >> 2 & 3; "SdkVersion", c => c.sdk; "ScreenSize", c => c.layout & 15; "ScreenLong", c => c.layout >> 4 & 3; "ScreenRound", c => c.layout2 & 3; "UiModeType", c => c.uimode & 15; "UiModeNight", c => c.uimode >> 4 & 3;
        "ScreenWidthDp", c => c.wdp; "ScreenHeightDp", c => c.hdp; "SmallestScreenWidthDp", c => c.smallest; "LayoutDirection", c => c.layout >> 6 & 3; }
    r.f("AConfiguration_getLanguage", |_, c| { let l = config(x!(c, 0)).lang; unsafe { *(x!(c, 1) as usize as *mut [u8; 2]) = if &l == b"in" { *b"id" } else { l }; } Ok(0) });
    r.f("AConfiguration_getCountry", |_, c| { unsafe { *(x!(c, 1) as usize as *mut [u8; 2]) = config(x!(c, 0)).country; } Ok(0) });
    macro_rules! cs { ($($n:expr, $c:ident, $v:ident => $e:expr;)*) => { $(r.f(concat!("AConfiguration_set", $n), |_, c| { let $c = config(x!(c, 0)); let $v = x!(c, 1); $e; Ok(0) });)* } }
    cs! { "Mcc", c, v => c.mcc = v as u16; "Mnc", c, v => c.mnc = v as u16; "Orientation", c, v => c.orient = v as u8; "Touchscreen", c, v => c.touch = v as u8; "Density", c, v => c.density = v as u16; "Keyboard", c, v => c.kbd = v as u8; "Navigation", c, v => c.nav = v as u8;
        "SdkVersion", c, v => c.sdk = v as u16; "ScreenWidthDp", c, v => c.wdp = v as u16; "ScreenHeightDp", c, v => c.hdp = v as u16; "SmallestScreenWidthDp", c, v => c.smallest = v as u16; }

    // ---- sensors: a manager without any ----
    for n in ["ASensorManager_getInstance", "ASensorManager_getInstanceForPackage", "ASensorManager_createEventQueue"] { r.f(n, |_, _| Ok(4096)); }
    r.f("ASensorManager_getSensorList", |_, c| { if x!(c, 1) != 0 { static NONE: u64 = 0; unsafe { *(x!(c, 1) as usize as *mut u64) = &NONE as *const u64 as usize as u64; } } Ok(0) });
    for n in ["ASensorManager_getDefaultSensor", "ASensorManager_getDefaultSensorEx", "ASensorManager_destroyEventQueue", "ASensorEventQueue_hasEvents", "ASensorEventQueue_getEvents", "ASensor_getName", "ASensor_getVendor", "ASensor_getType", "ASensor_getMinDelay", "ASensor_getStringType"] { r.f(n, |_, _| Ok(0)); }
    for n in ["ASensorEventQueue_enableSensor", "ASensorEventQueue_disableSensor", "ASensorEventQueue_setEventRate", "ASensorEventQueue_registerSensor"] { r.f(n, |_, _| Ok(-22i32 as u32 as u64)); }

    // ---- the beat: a timer at the thread's looper, which calls one waiting function after the other ----
    r.f("AChoreographer_getInstance", |vm, _| Ok(if looper_of(vm) == 0 { 0 } else { 4096 }));
    fn wait(vm: &mut Vm, call: u64, data: u64, ms: u64) -> NRes {
        let l = looper_of(vm);
        if l == 0 { return Ok(0); }
        let at = crate::fw::pulse::next_for(vm, l) + ms * 1_000_000;
        if !vm.proc().beats.contains_key(&l) {
            let fd = vm.ext.files.add(OpenFile { kind: FKind::Timer(0, 0), pos: 0, flags: 0, path: String::new() }) as i32;
            let call = vm.proc().stubs + id("<beat>").unwrap() as u64 * 8;
            vm.ext.fw.loopers[l as usize].fds.push(Watch { fd, ident: -2, call, data: l as u64 });
            vm.proc().beats.insert(l, (fd, VecDeque::new()));
        }
        let b = vm.proc().beats.get_mut(&l).unwrap();
        b.1.push_back((at, call, data));
        set(vm, l);
        Ok(0)
    }
    /// The timer goes off when the next one is due
    fn set(vm: &mut Vm, l: u32) { let b = &vm.proc().beats[&l]; let next = b.1.iter().map(|x| x.0).min().unwrap_or(0); if let Ok(f) = vm.ext.files.get(b.0) { if let FKind::Timer(at, _) = &mut f.borrow_mut().kind { *at = next; } } }
    for n in ["AChoreographer_postFrameCallback", "AChoreographer_postFrameCallback64"] { r.f(n, |vm, c| wait(vm, x!(c, 1), x!(c, 2), 0)); }
    for n in ["AChoreographer_postFrameCallbackDelayed", "AChoreographer_postFrameCallbackDelayed64"] { r.f(n, |vm, c| wait(vm, x!(c, 1), x!(c, 2), x!(c, 3) as u32 as u64)); }
    for n in ["AChoreographer_registerRefreshRateCallback", "AChoreographer_unregisterRefreshRateCallback"] { r.f(n, |_, _| Ok(0)); }
    // called by the looper: descriptor, events, number of the looper
    r.f("<beat>", |vm, c| {
        let l = x!(c, 2) as u32;
        let now = vm.host.now();
        let Some(b) = vm.proc().beats.get_mut(&l) else { return Ok(0) };
        let due = b.1.iter().position(|x| x.0 <= now).and_then(|i| b.1.remove(i));
        set(vm, l);
        let Some((at, call, data)) = due else { return Ok(1) };
        let spent = vm.t().ns + now.saturating_sub(vm.since);
        let o = &mut vm.ext.fw.loopers[l as usize];
        (o.beat, o.spent) = (at, spent);
        c.cpu.sp -= 16;
        unsafe { *(c.cpu.sp as usize as *mut u64) = x!(c, 30); }
        c.cpu.x[1] = data;
        c.cpu.x[30] = call;
        c.tail = vm.proc().stubs + id("<beat over>").unwrap() as u64 * 8;
        Ok(at)
    });
    r.f("<beat over>", |_, c| { c.cpu.x[30] = unsafe { *(c.cpu.sp as usize as *const u64) }; c.cpu.sp += 16; Ok(1) });
}
