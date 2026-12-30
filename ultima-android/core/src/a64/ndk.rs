//! liblog, libandroid and libjnigraphics.
use super::hle::*;
use super::proc::*;
use crate::fw::graphics::bmp;
use crate::ghost;
use crate::gfx::paint::*;
use crate::h264::Frame;
use crate::vm::*;
use std::rc::Rc;

fn w32(p: u64, v: u32) { if p != 0 { unsafe { (p as usize as *mut u32).write_unaligned(v) } } }
fn w64(p: u64, v: u64) { if p != 0 { unsafe { (p as usize as *mut u64).write_unaligned(v) } } }
/// A native window is a surface plus the size its producer asked for.
/// `ghost`: a block for what is drawn; 0 when the producer turned out to write into it itself.
/// `yuv`: pictures of brightness and colour that it fills in turn, `now`: the one that it fills at the moment, `fine`: what it
/// writes in a format of which only a part is kept.
struct Win { s: crate::fw::view::SurfRc, w: i32, h: i32, fmt: i32, refs: u32, lock: Option<Rc<Bmp>>, ghost: usize, own: bool, locked: bool, yuv: Vec<Rc<Frame>>, now: Option<Rc<Frame>>, fine: Vec<u16>, /* full range, BT.709 */ means: Option<(bool, bool)>, /* how many pictures it showed */ sent: u32 }
const RGBX: i32 = 2;
const RGB565: i32 = 4;
/// Three colours of ten bits, and two for the alpha
const RGB10: i32 = 0x2b;
/// The formats for pictures of videos: brightness in one block, then V and U each in one, or both in turns; and with ten bits, U first
const YV12: i32 = 0x3231_5659;
const NV21: i32 = 0x11;
const P010: i32 = 0x36;
fn win(h: u64) -> &'static mut Win { unsafe { &mut *(h as usize as *mut Win) } }
pub fn window_of(vm: &mut Vm, c: &Ctx, surface: u64) -> u64 {
    let o = super::jni::deref(vm, c, surface);
    window_for(vm, o)
}
pub fn window_for(vm: &mut Vm, o: crate::heap::Ref) -> u64 {
    if o == 0 { return 0; }
    let h = vm.get_field(o, "mNativeObject");
    if h == 0 { return 0; }
    window_on(unsafe { &*(h as usize as *const crate::fw::view::SurfRc) }.clone())
}
pub fn window_on(s: crate::fw::view::SurfRc) -> u64 {
    crate::handle(Win { s, w: 0, h: 0, fmt: 1, refs: 1, lock: None, ghost: 0, own: false, locked: false, yuv: vec![], now: None, fine: vec![], means: None, sent: 0 })
}
/// What came in a format with four bytes for a pixel becomes our own.
fn finish(b: &Bmp, fmt: i32) {
    let f: fn(u32) -> u32 = match fmt {
        RGBX => |v| v | 0xff00_0000,
        RGB10 => |v| v >> 2 & 0xff | (v >> 12 & 0xff) << 8 | (v >> 22 & 0xff) << 16 | (v >> 30) * 85 << 24,
        _ => return,
    };
    for p in b.px.borrow_mut().chunks_exact_mut(4) { let v = f(u32::from_le_bytes([p[0], p[1], p[2], p[3]])); p.copy_from_slice(&v.to_le_bytes()); }
}
/// Show pixels produced by native code in a window.
pub fn window_post(vm: &mut Vm, h: u64, b: Bmp) { let s = win(h).s.clone(); crate::fw::view::queue(vm, &s, Rc::new(b)); }
pub fn window_release(h: u64) {
    let w = win(h);
    w.refs -= 1;
    if w.refs > 0 { return; }
    if w.ghost != 0 { ghost::give(w.ghost); }
    // the player is gone, unless it is one that asks for its window anew for each picture
    if w.sent > 1 && (w.ghost != 0 || !w.yuv.is_empty()) { crate::fw::view::rest(&w.s); }
    unsafe { drop(Box::from_raw(w)) }
}
pub fn window_surface(h: u64) -> crate::fw::view::SurfRc { win(h).s.clone() }
/// A window that somebody still needs when the app has given it back, as an EGL surface does
pub struct Held(u64);
impl Held { pub fn new(h: u64) -> Held { if h != 0 { win(h).refs += 1; } Held(h) } pub fn get(&self) -> u64 { self.0 } }
impl Drop for Held { fn drop(&mut self) { if self.0 != 0 { window_release(self.0); } } }
pub fn window_size(h: u64) -> (i32, i32) { let w = win(h); let s = w.s.borrow(); (if w.w > 0 { w.w } else { s.w }, if w.h > 0 { w.h } else { s.h }) }

/// The looper of a thread that has no Java, or that lets native code do the waiting.
fn poll(vm: &mut Vm, c: &mut Ctx, all: bool) -> NRes {
    let l = crate::fw::os::looper_of(vm) as usize;
    let answer = |v: i32| Ok(v as u32 as u64);
    if l == 0 { return answer(-4); }
    let ms = c.cpu.x[0] as i32;
    let now = vm.host.now();
    let until = match c.pend { Pend::Until(t) => t, _ => if ms < 0 { u64::MAX } else { now + ms as u64 * 1_000_000 } };
    vm.ext.files.now = now;
    if let Some(w) = vm.ext.fw.loopers[l].fds.iter().find(|f| vm.ext.files.readable(f.fd)).copied() {
        if w.call != 0 {
            // go on in the callback, which returns to the function after this one
            c.cpu.sp -= 32;
            unsafe { let p = c.cpu.sp as usize as *mut u64; *p = w.fd as u32 as u64; *p.add(1) = all as u64; *p.add(2) = c.cpu.x[30]; }
            c.cpu.x[1] = 1;
            c.cpu.x[2] = w.data;
            c.cpu.x[30] = w.call;
            c.tail = vm.proc().stubs + super::hle::id("<looper callback>").unwrap() as u64 * 8;
            return Ok(w.fd as u32 as u64);
        }
        for (r, v) in [(1, w.fd), (2, 1)] { let p = c.cpu.x[r]; if p != 0 { unsafe { *(p as usize as *mut i32) = v; } } }
        if c.cpu.x[3] != 0 { unsafe { *(c.cpu.x[3] as usize as *mut u64) = w.data; } }
        return answer(w.ident);
    }
    if std::mem::take(&mut vm.ext.fw.loopers[l].woken) { return answer(-1); }
    if now >= until { return answer(-3); }
    let _ = all;
    c.pend = Pend::Until(until);
    vm.t().wake_at = vm.ext.fw.loopers[l].fds.iter().map(|w| vm.ext.files.rings(w.fd)).min().unwrap_or(u64::MAX).min(until);
    Err(Trap::Block(Wait::Poll(l as u32)))
}
pub fn functions(r: &mut dyn Table) {
    macro_rules! x { ($c:ident, $i:expr) => { $c.cpu.x[$i] } }
    r.f("__android_log_write", |vm, c| { let (t, m) = unsafe { (cstr(x!(c, 1)), cstr(x!(c, 2))) }; vm.log(x!(c, 0) as i32, &t, &m); Ok(1) });
    r.f("__android_log_buf_write", |vm, c| { let (t, m) = unsafe { (cstr(x!(c, 2)), cstr(x!(c, 3))) }; vm.log(x!(c, 1) as i32, &t, &m); Ok(1) });
    r.f("__android_log_print", |vm, c| { let (t, f) = unsafe { (cstr(x!(c, 1)), cstr(x!(c, 2))) }; let m = printf(&f, &mut Va::regs(c, 3)); vm.log(x!(c, 0) as i32, &t, &m); Ok(1) });
    r.f("__android_log_vprint", |vm, c| { let (t, f) = unsafe { (cstr(x!(c, 1)), cstr(x!(c, 2))) }; let m = printf(&f, &mut Va::list(x!(c, 3))); vm.log(x!(c, 0) as i32, &t, &m); Ok(1) });
    r.f("__android_log_buf_print", |vm, c| { let (t, f) = unsafe { (cstr(x!(c, 2)), cstr(x!(c, 3))) }; let m = printf(&f, &mut Va::regs(c, 4)); vm.log(x!(c, 1) as i32, &t, &m); Ok(1) });
    r.f("__android_log_assert", |vm, c| { let (t, f) = unsafe { (cstr(x!(c, 1)), cstr(x!(c, 2))) }; let m = printf(&f, &mut Va::regs(c, 3)); vm.log(7, &t, &format!("assertion: {m}")); Err(Trap::New("Ljava/lang/InternalError;", format!("native assertion: {m}"))) });
    r.f("__android_log_is_loggable", |vm, c| Ok((x!(c, 0) as i32 >= vm.proc().least.max(4)) as u64));
    r.f("__android_log_is_loggable_len", |vm, c| Ok((x!(c, 0) as i32 >= vm.proc().least.max(4)) as u64));

    // ---- windows ----
    r.f("ANativeWindow_fromSurface", |vm, c| Ok(window_of(vm, c, x!(c, 1))));
    r.f("ANativeWindow_acquire", |_, c| { win(x!(c, 0)).refs += 1; Ok(0) });
    r.f("ANativeWindow_release", |_, c| { window_release(x!(c, 0)); Ok(0) });
    r.f("ANativeWindow_getWidth", |_, c| Ok(window_size(x!(c, 0)).0 as u64));
    r.f("ANativeWindow_getHeight", |_, c| Ok(window_size(x!(c, 0)).1 as u64));
    r.f("ANativeWindow_getFormat", |_, c| Ok(win(x!(c, 0)).fmt as u64));
    r.f("ANativeWindow_setBuffersGeometry", |_, c| { let w = win(x!(c, 0)); w.w = x!(c, 1) as i32; w.h = x!(c, 2) as i32; match x!(c, 3) as i32 {
        0 => {}
        f @ (1 | RGBX | RGB565 | RGB10 | YV12 | NV21 | P010) => w.fmt = f,
        // there is no such buffer: players try another format then
        _ => return Ok(-22i32 as u32 as u64),
    } Ok(0) });
    // what the colours of its pictures mean: BT.709 or not (bits 16 to 21), all 256 steps or only those from 16 to 235 (bits 27 to 29)
    r.f("ANativeWindow_setBuffersDataSpace", |_, c| { let v = x!(c, 1) as u32; win(x!(c, 0)).means = match v >> 16 & 63 { 0 => None, k => Some((v >> 27 & 7 == 1, !(2..=5).contains(&k))) }; Ok(0) });
    r.f("ANativeWindow_getBuffersDataSpace", |_, c| Ok(match win(x!(c, 0)).means { None => 0, Some((full, wide)) => (if full { 1 } else { 2 }) << 27 | 3 << 22 | (if wide { 1 } else { 4 }) << 16 }));
    r.f("ANativeWindow_lock", |_, c| {
        let w = win(x!(c, 0));
        let (ww, h) = window_size(x!(c, 0));
        if matches!(w.fmt, YV12 | NV21 | P010) {
            // a picture that nobody looks at any more is used again
            let (ww, h) = (ww.max(1) as usize, h.max(1) as usize);
            let line = ww.next_multiple_of(32);
            w.yuv.retain(|f| (f.w, f.h, f.crop[2]) == (line, h, ww));
            let f = match w.yuv.iter().position(|f| Rc::strong_count(f) == 1) { Some(i) => w.yuv.remove(i), None => Frame::empty(line, ww, h) };
            let q = x!(c, 1);
            let mut bits = f.px.as_ptr() as u64;
            if w.fmt == P010 { w.fine.resize(line * (h + h.div_ceil(2)), 0); bits = w.fine.as_mut_ptr() as u64; }
            w32(q, ww as u32); w32(q + 4, h as u32); w32(q + 8, line as u32); w32(q + 12, w.fmt as u32); w64(q + 16, bits);
            w.now = Some(f);
            return Ok(0);
        }
        let f = if w.fmt == RGB565 { Fmt::Rgb565 } else { Fmt::Rgba };
        let q = x!(c, 1);
        let n = ww.max(1) as usize * h.max(1) as usize * 4;
        // most players only put a decoded picture here, and then nothing has to be written (ghost.rs)
        if f == Fmt::Rgba && !w.own && n >= ghost::BIG && ghost::size(w.ghost) != Some(n) { if w.ghost != 0 { ghost::give(w.ghost); } w.ghost = ghost::block(n); }
        w.locked = f == Fmt::Rgba && !w.own && ghost::size(w.ghost) == Some(n);
        let bits = if w.locked { w.ghost as u64 } else { let b = Rc::new(Bmp::new(ww.max(1), h.max(1), f)); let p = b.px.borrow_mut().as_mut_ptr() as u64; w.lock = Some(b); p };
        w32(q, ww as u32); w32(q + 4, h as u32); w32(q + 8, ww as u32); w32(q + 12, w.fmt as u32); w64(q + 16, bits);
        Ok(0)
    });
    r.f("ANativeWindow_unlockAndPost", |vm, c| {
        let w = win(x!(c, 0));
        w.sent += 1;
        if let Some(f) = w.now.take() {
            match w.fmt { NV21 => f.apart(), P010 => f.coarse(&w.fine), _ => {} }
            let (mut p, s) = (f.shot(), w.s.clone());
            if let (Some((full, wide)), Some(p)) = (w.means, Rc::get_mut(&mut p)) { (p.full, p.bt709) = (full, wide); }
            // the one on the screen, the one that comes next and one to write into
            if w.yuv.len() < 3 { w.yuv.push(f); }
            crate::fw::view::queue(vm, &s, Rc::new(Bmp::video(p)));
            return Ok(0);
        }
        if std::mem::take(&mut w.locked) {
            let s = w.s.clone();
            let b = match ghost::whole(w.ghost) { Some(f) => Bmp::video(f), None => {
                // it draws by itself: from now on straight into what is shown
                let (ww, h) = window_size(x!(c, 0));
                let b = Bmp::new(ww.max(1), h.max(1), Fmt::Rgba);
                { let mut p = b.px.borrow_mut(); let n = p.len(); unsafe { std::ptr::copy_nonoverlapping(w.ghost as *const u8, p.as_mut_ptr(), n); } }
                finish(&b, w.fmt);
                ghost::give(w.ghost);
                (w.ghost, w.own) = (0, true);
                b
            } };
            crate::fw::view::queue(vm, &s, Rc::new(b));
            return Ok(0);
        }
        if let Some(b) = w.lock.take() { finish(&b, w.fmt); let s = w.s.clone(); crate::fw::view::queue(vm, &s, b); }
        Ok(0)
    });

    // ---- assets ----
    use crate::fw::assets::Asset;
    fn aset(h: u64) -> &'static mut Asset { unsafe { &mut *(h as usize as *mut Asset) } }
    r.f("AAssetManager_fromJava", |vm, c| { let o = super::jni::deref(vm, c, x!(c, 1)); Ok(if o == 0 { 0 } else { vm.get_field(o, "mObject") }) });
    r.f("AAssetManager_open", |vm, c| { let n = unsafe { cstr(x!(c, 1)) }; Ok(crate::fw::assets::open_native(vm, x!(c, 0), &format!("assets/{n}")).map_or(0, crate::handle)) });
    r.f("AAsset_close", |_, c| { if x!(c, 0) != 0 { unsafe { drop(Box::from_raw(aset(x!(c, 0)))) } } Ok(0) });
    r.f("AAsset_read", |_, c| { let n = aset(x!(c, 0)).read(unsafe { std::slice::from_raw_parts_mut(x!(c, 1) as usize as *mut u8, x!(c, 2) as usize) }); Ok(n as u64) });
    r.f("AAsset_getLength", |_, c| Ok(aset(x!(c, 0)).size));
    r.f("AAsset_getLength64", |_, c| Ok(aset(x!(c, 0)).size));
    r.f("AAsset_getRemainingLength", |_, c| { let a = aset(x!(c, 0)); Ok(a.size - a.pos) });
    r.f("AAsset_getBuffer", |_, c| { let a = aset(x!(c, 0)); if !a.comp { crate::mem::all(a.src); return Ok(a.src.as_ptr() as u64); } if a.whole.is_none() { let mut v = vec![0; a.size as usize]; a.pos = 0; a.read(&mut v); a.whole = Some(v); } Ok(a.whole.as_ref().unwrap().as_ptr() as u64) });
    r.f("AAsset_seek", |_, c| { let a = aset(x!(c, 0)); let o = x!(c, 1) as i64; let p = match x!(c, 2) { 0 => o, 1 => a.pos as i64 + o, _ => a.size as i64 + o }; if p < 0 || p as u64 > a.size { return Ok(u64::MAX); } if a.comp && a.whole.is_none() { let mut v = vec![0; a.size as usize]; a.pos = 0; a.read(&mut v); a.whole = Some(v); } a.pos = p as u64; Ok(p as u64) });
    for n in ["AAsset_openFileDescriptor", "AAsset_openFileDescriptor64"] {
        r.f(n, |vm, c| {
            let a = aset(x!(c, 0));
            let Some((p, at)) = &a.file else { return Ok(u64::MAX) };
            let Ok(fd) = vm.ext.files.open(p, 0, 0) else { return Ok(u64::MAX) };
            w64(x!(c, 1), *at);
            w64(x!(c, 2), a.size);
            Ok(fd as u64)
        });
    }
    r.f("AAsset_seek64", |_, c| { let a = aset(x!(c, 0)); let o = x!(c, 1) as i64; let p = match x!(c, 2) { 0 => o, 1 => a.pos as i64 + o, _ => a.size as i64 + o }; if p < 0 || p as u64 > a.size { return Ok(u64::MAX); } if a.comp && a.whole.is_none() { let mut v = vec![0; a.size as usize]; a.pos = 0; a.read(&mut v); a.whole = Some(v); } a.pos = p as u64; Ok(p as u64) });
    r.f("AAsset_getRemainingLength64", |_, c| { let a = aset(x!(c, 0)); Ok(a.size - a.pos) });
    r.f("AAsset_isAllocated", |_, c| Ok(aset(x!(c, 0)).comp as u64));
    // a folder: the names of its files, and which one comes next
    fn folder(h: u64) -> &'static mut (Vec<std::ffi::CString>, usize) { unsafe { &mut *(h as usize as *mut _) } }
    r.f("AAssetManager_openDir", |_, c| { let v: Vec<std::ffi::CString> = crate::fw::assets::files_in(x!(c, 0), &unsafe { cstr(x!(c, 1)) }).into_iter().filter_map(|n| std::ffi::CString::new(n).ok()).collect(); Ok(Box::into_raw(Box::new((v, 0usize))) as usize as u64) });
    r.f("AAssetDir_getNextFileName", |_, c| { let d = folder(x!(c, 0)); d.1 += 1; Ok(d.0.get(d.1 - 1).map_or(0, |n| n.as_ptr() as usize as u64)) });
    r.f("AAssetDir_rewind", |_, c| { folder(x!(c, 0)).1 = 0; Ok(0) });
    r.f("AAssetDir_close", |_, c| { if x!(c, 0) != 0 { unsafe { drop(Box::from_raw(folder(x!(c, 0)))) } } Ok(0) });

    // ---- loopers: the thread's Java looper ----
    r.f("ALooper_forThread", |vm, _| Ok(crate::fw::os::looper_of(vm) as u64));
    r.f("ALooper_prepare", |vm, _| Ok(match crate::fw::os::looper_of(vm) { 0 => crate::fw::os::new_looper(vm), l => l } as u64));
    for n in ["ALooper_acquire", "ALooper_release"] { r.f(n, |_, _| Ok(0)); }
    r.f("ALooper_wake", |vm, c| { let l = x!(c, 0) as usize; if l < vm.ext.fw.loopers.len() { vm.ext.fw.loopers[l].woken = true; crate::fw::os::wake_looper(vm, l as u32); } Ok(0) });
    // int ALooper_addFd(looper, fd, ident, events, callback, data)
    r.f("ALooper_addFd", |vm, c| {
        let l = x!(c, 0) as usize;
        let w = crate::fw::os::Watch { fd: x!(c, 1) as i32, ident: if x!(c, 4) != 0 { -2 } else { x!(c, 2) as i32 }, call: x!(c, 4), data: x!(c, 5) };
        if l == 0 || l >= vm.ext.fw.loopers.len() { return Ok(u64::MAX); }
        let q = &mut vm.ext.fw.loopers[l].fds;
        q.retain(|f| f.fd != w.fd);
        q.push(w);
        crate::fw::os::wake_looper(vm, l as u32);
        Ok(1)
    });
    r.f("ALooper_removeFd", |vm, c| { let (l, fd) = (x!(c, 0) as usize, x!(c, 1) as i32); if l < vm.ext.fw.loopers.len() { vm.ext.fw.loopers[l].fds.retain(|f| f.fd != fd); } Ok(1) });
    // int ALooper_pollOnce(milliseconds, int* fd, int* events, void** data)
    r.f("ALooper_pollOnce", |vm, c| poll(vm, c, false));
    r.f("ALooper_pollAll", |vm, c| poll(vm, c, true));
    // a callback has come back: 0 means that it does not want to be called again
    r.f("<looper callback>", |vm, c| {
        let (fd, all, back) = unsafe { let p = c.cpu.sp as usize as *const u64; (*p as i32, *p.add(1), *p.add(2)) };
        if x!(c, 0) as i32 == 0 { let l = crate::fw::os::looper_of(vm) as usize; vm.ext.fw.loopers[l].fds.retain(|f| f.fd != fd); }
        c.cpu.sp += 32;
        c.cpu.x[30] = back;
        let _ = all;
        Ok(-2i32 as u32 as u64)
    });

    // ---- bitmaps ----
    fn handle(vm: &mut Vm, c: &Ctx) -> u64 { let o = super::jni::deref(vm, c, c.cpu.x[1]); if o == 0 { 0 } else { vm.get_field(o, "mNativePtr") } }
    fn native(vm: &mut Vm, c: &Ctx) -> Option<&'static Rc<Bmp>> { let h = handle(vm, c); if h == 0 { None } else { crate::fw::graphics::fat(h as i64); Some(bmp(h as i64)) } }
    r.f("AndroidBitmap_getInfo", |vm, c| { let b = match native(vm, c) { Some(b) => b, None => return Ok(u64::MAX) }; let q = x!(c, 2); w32(q, b.w as u32); w32(q + 4, b.h as u32); w32(q + 8, b.stride() as u32); w32(q + 12, match b.fmt { Fmt::Rgba => 1, Fmt::Rgb565 => 4, Fmt::Argb4444 => 7, Fmt::F16 => 9, _ => 8 }); w32(q + 16, if b.opaque.get() { 1 } else { 0 }); Ok(0) });
    // a picture that is recycled meanwhile keeps its pixels until they are given back
    r.f("AndroidBitmap_lockPixels", |vm, c| {
        let Some(b) = native(vm, c) else { return Ok(u64::MAX) };
        let (h, o) = (handle(vm, c), super::jni::deref(vm, c, x!(c, 1)));
        if b.px.is_empty() || vm.get_field(o, "mRecycled") != 0 { return Ok(-2i32 as u32 as u64); }
        vm.ext.fw.locked.push((h, b.clone()));
        b.need(0, b.h);
        if x!(c, 2) != 0 { w64(x!(c, 2), b.px.borrow_mut().as_mut_ptr() as u64); }
        Ok(0)
    });
    r.f("AndroidBitmap_unlockPixels", |vm, c| {
        let h = handle(vm, c);
        if h == 0 { return Ok(u64::MAX); }
        let l = &mut vm.ext.fw.locked;
        match l.iter().rposition(|x| x.0 == h) { Some(i) => l.swap_remove(i).1.dirty(), None => bmp(h as i64).dirty() }
        let (o, b) = (super::jni::deref(vm, c, x!(c, 1)), bmp(h as i64));
        if vm.get_field(o, "mRecycled") != 0 && Rc::strong_count(b) == 1 { b.px.free(); }
        Ok(0)
    });
    r.f("AndroidBitmap_getDataSpace", |_, _| Ok(0));
}
