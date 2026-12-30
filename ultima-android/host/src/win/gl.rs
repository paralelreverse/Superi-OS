//! OpenGL of the graphics card on Windows: opengl32.dll is loaded when somebody wants it, a window that nobody sees gives
//! the contexts something to hold on to. Drivers that have OpenGL ES 3 are asked for that, others for the big OpenGL.
//! A game that fills the screen gets a window of its own inside of ours, where the card draws without us: nobody waits for the card, and
//! no pixel comes back from it. Drivers differ, so after a moment somebody looks whether that window really shows the picture (`Eye`).
//! If not, pictures go the long way again. TINYDROID_GL=direct: also for programs that only look like a card.
use super::api::*;
use tinydroid_core::gl::host::Driver;
use std::ffi::{c_char, CStr};

/// Pixel format: size, version, flags, kind, colour bits, then depth and stencil further on
#[repr(C)] struct Pfd { size: u16, ver: u16, flags: u32, kind: u8, colour: u8, rest: [u8; 6], alpha: u8, more: [u8; 6], depth: u8, stencil: u8, aux: u8, layer: u8, res: u8, masks: [u32; 3] }
type Make = unsafe extern "system" fn(H, usize, *const i32) -> usize;
pub struct Wgl { m: H, dc: H, get: unsafe extern "system" fn(*const u8) -> usize, cur: unsafe extern "system" fn(H, usize) -> i32, kill: unsafe extern "system" fn(usize) -> i32, make: Make, es: bool, /* pixel format */ k: i32, /* since when a picture is on its way into the window, and the one before */ since: [std::time::Instant; 2], swap: unsafe extern "system" fn(H) -> i32, set: unsafe extern "system" fn(H, i32, *const Pfd) -> i32 }
// it is as if it was not there: whoever clicks means the window below, and nobody paints it but the card
unsafe extern "system" fn still(w: H, m: u32, a: usize, b: isize) -> isize { match m { 0x84 => -1, 0x14 => 1, _ => DefWindowProcW(w, m, a, b) } }
/// The window inside of ours: itself, its drawing context, where it is, whether it is to be seen
struct Front { wnd: H, dc: H, at: [i32; 4], on: bool }
static mut FRONT: Front = Front { wnd: 0, dc: 0, at: [0; 4], on: false };
/// Somebody else draws again.
pub fn hide() { unsafe { let f = &mut *std::ptr::addr_of_mut!(FRONT); if f.on { ShowWindow(f.wnd, 0); f.on = false; } } }
fn like() -> Pfd { Pfd { size: std::mem::size_of::<Pfd>() as u16, ver: 1, flags: 0x25, kind: 0, colour: 32, rest: [0; 6], alpha: 8, more: [0; 6], depth: 24, stencil: 8, aux: 0, layer: 0, res: 0, masks: [0; 3] } }

fn gdi(n: &CStr) -> Result<usize, String> { match far("gdi32.dll", n) { 0 => Err(format!("gdi32.dll has no {n:?}")), p => Ok(p) } }
/// `big`: not OpenGL ES even if there is some, to try out how it goes without
pub fn open(big: bool) -> Result<Box<dyn Driver>, String> {
    unsafe {
        let m = LoadLibraryExW(wide("opengl32.dll").as_ptr(), 0, 0x800);
        if m == 0 { return Err("no opengl32.dll here".into()); }
        macro_rules! f { ($n:literal) => { { let p = GetProcAddress(m, $n.as_ptr() as *const u8); if p == 0 { return Err(format!("opengl32.dll has no {:?}", $n)); } std::mem::transmute(p) } } }
        let first: unsafe extern "system" fn(H) -> usize = f!(c"wglCreateContext");
        let mut w = Wgl { m, dc: 0, get: f!(c"wglGetProcAddress"), cur: f!(c"wglMakeCurrent"), kill: f!(c"wglDeleteContext"), make: none, es: !big, k: 0, since: [std::time::Instant::now(); 2], swap: std::mem::transmute(gdi(c"SwapBuffers")?), set: std::mem::transmute(gdi(c"SetPixelFormat")?) };
        let inst = GetModuleHandleW(std::ptr::null());
        let name = wide("Tinydroid OpenGL");
        // a drawing context of its own (CS_OWNDC): it keeps the pixel format for as long as the window is there
        RegisterClassExW(&WndClass { size: std::mem::size_of::<WndClass>() as u32, style: 0x20, f: still, cx: 0, wx: 0, inst, icon: 0, cursor: 0, back: 0, menu: 0, name: name.as_ptr(), small: 0 });
        let wnd = CreateWindowExW(0, name.as_ptr(), name.as_ptr(), 0x8000_0000, 0, 0, 1, 1, 0, 0, inst, 0);
        w.dc = GetDC(wnd);
        if w.dc == 0 { return Err("no window for OpenGL".into()); }
        let choose: unsafe extern "system" fn(H, *const Pfd) -> i32 = std::mem::transmute(gdi(c"ChoosePixelFormat")?);
        // into a window, through OpenGL, two buffers; 32 bits, 24 of depth, 8 of stencil
        let p = like();
        w.k = choose(w.dc, &p);
        if w.k == 0 || (w.set)(w.dc, w.k, &p) == 0 { return Err(format!("no pixel format for OpenGL (error {})", GetLastError())); }
        // functions for better contexts can only be asked for within a simple one
        let c = first(w.dc);
        if c == 0 || (w.cur)(w.dc, c) == 0 { return Err(format!("no driver for OpenGL (error {})", GetLastError())); }
        let make = w.address(c"wglCreateContextAttribsARB");
        let ext = w.address(c"wglGetExtensionsStringARB");
        let l = if ext == 0 { String::new() } else { let ext: unsafe extern "system" fn(H) -> *const c_char = std::mem::transmute(ext); let p = ext(w.dc); if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() } };
        (w.cur)(0, 0);
        (w.kill)(c);
        if make == 0 { return Err("the driver is too old for OpenGL ES 3 (without WGL_ARB_create_context)".into()); }
        w.make = std::mem::transmute::<usize, Make>(make);
        w.es = !big && l.contains("WGL_EXT_create_context_es");
        if w.es { let c = w.create(0); if c == 0 { w.es = false; } else { w.destroy(c); } }
        Ok(Box::new(w))
    }
}
unsafe extern "system" fn none(_: H, _: usize, _: *const i32) -> usize { 0 }
impl Driver for Wgl {
    fn create(&mut self, share: u64) -> u64 {
        // the newest first: version, then the kind (4: OpenGL ES, 2: the big one with everything that is old)
        let l: &[[i32; 7]] = if self.es { &[[0x2091, 3, 0x2092, 2, 0x9126, 4, 0], [0x2091, 3, 0x2092, 1, 0x9126, 4, 0], [0x2091, 3, 0x2092, 0, 0x9126, 4, 0]] } else { &[[0x2091, 4, 0x2092, 6, 0x9126, 2, 0], [0x2091, 4, 0x2092, 5, 0x9126, 2, 0], [0x2091, 4, 0x2092, 3, 0x9126, 2, 0], [0; 7]] };
        l.iter().map(|a| unsafe { (self.make)(self.dc, share as usize, a.as_ptr()) }).find(|c| *c != 0).unwrap_or(0) as u64
    }
    fn destroy(&mut self, c: u64) { unsafe { (self.kill)(c as usize); } }
    fn current(&mut self, c: u64) -> bool { unsafe { (self.cur)(if c == 0 { 0 } else { self.dc }, c as usize) != 0 } }
    // the driver knows what came after 1.1, the library what was there before; small numbers mean no
    fn address(&mut self, n: &CStr) -> usize { unsafe { let p = (self.get)(n.as_ptr() as *const u8); if p > 3 && p != usize::MAX { p } else { GetProcAddress(self.m, n.as_ptr() as *const u8) } } }
    fn es(&self) -> bool { self.es }
    fn begin(&mut self) { self.since = [std::time::Instant::now(), self.since[0]]; }
    fn window(&mut self, c: u64) -> Option<(i32, i32)> {
        if !tinydroid_core::gl::host::direct() { return None; }
        let (up, r) = super::window::place()?;
        let at = [r.l, r.t, r.r - r.l, r.b - r.t];
        unsafe {
            let f = &mut *std::ptr::addr_of_mut!(FRONT);
            let new = f.wnd == 0;
            if new {
                // a child that cannot be clicked on, so that clicks and fingers go to the window it is in
                f.wnd = CreateWindowExW(4, wide("Tinydroid OpenGL").as_ptr(), std::ptr::null(), 0x4c00_0000, at[0], at[1], at[2], at[3], up, 0, GetModuleHandleW(std::ptr::null()), 0);
                if f.wnd == 0 { return None; }
                f.dc = GetDC(f.wnd);
                f.at = at;
                if (self.set)(f.dc, self.k, &like()) == 0 { return None; }
            }
            if f.at != at { SetWindowPos(f.wnd, 0, at[0], at[1], at[2], at[3], 0x14); f.at = at; }
            if (self.cur)(f.dc, c as usize) == 0 { return None; }
            // when a picture is due we know ourselves
            if new { let p = self.address(c"wglSwapIntervalEXT"); if p != 0 { let p: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(p); p(0); } }
        }
        Some((at[2], at[3]))
    }
    fn show(&mut self, look: &dyn Fn(i32, i32) -> u32) -> bool {
        unsafe {
            let f = &mut *std::ptr::addr_of_mut!(FRONT);
            let e = &mut *std::ptr::addr_of_mut!(EYE);
            let t = self.since[0].elapsed();
            let want = e.due(f.at, look);
            let s = std::time::Instant::now();
            (self.swap)(f.dc);
            // it does not wait for the monitor, `window` has said so: for the card, then
            let long = (t + s.elapsed()) * 4 >= self.since[0] - self.since[1];
            if !f.on { ShowWindow(f.wnd, 8); f.on = true; }
            super::window::drew();
            if let Some(want) = want { e.see(f, want); }
            long
        }
    }
    fn note(&mut self) -> Option<&'static str> { unsafe { (*std::ptr::addr_of_mut!(EYE)).say.take() } }
}
/// Does the window show what was drawn into it? Looked at now and then, until it is clear.
struct Eye { n: u32, done: bool, bad: u32, say: Option<&'static str> }
static mut EYE: Eye = Eye { n: 0, done: false, bad: 0, say: None };
const EYES: i32 = 5;
impl Eye {
    /// The colours that a few places of the picture have, if it is time to look
    fn due(&mut self, at: [i32; 4], look: &dyn Fn(i32, i32) -> u32) -> Option<Vec<u32>> {
        self.n += 1;
        if self.done || self.n % 40 != 0 { return None; }
        let v: Vec<u32> = (0..EYES * EYES).map(|k| look((k % EYES * 2 + 1) * at[2] / (EYES * 2), (k / EYES * 2 + 1) * at[3] / (EYES * 2))).collect();
        // a picture with one colour says nothing
        let mut u = v.clone();
        u.sort();
        u.dedup();
        if u.len() < 5 { None } else { Some(v) }
    }
    unsafe fn see(&mut self, f: &Front, want: Vec<u32>) {
        // until the desktop has it
        let p = far("dwmapi.dll", c"DwmFlush");
        if p != 0 { let p: unsafe extern "system" fn() -> i32 = std::mem::transmute(p); p(); p(); }
        let (Ok(get), Ok(under)) = (gdi(c"GetPixel"), match far("user32.dll", c"WindowFromPoint") { 0 => Err(()), p => Ok(p) }) else { self.done = true; return };
        let get: unsafe extern "system" fn(H, i32, i32) -> u32 = std::mem::transmute(get);
        let under: unsafe extern "system" fn(u64) -> H = std::mem::transmute(under);
        let mut o = Point { x: 0, y: 0 };
        ClientToScreen(f.wnd, &mut o);
        let dc = GetDC(0);
        let (mut like, mut unlike, mut seen) = (0, 0, vec![]);
        let top = super::window::handle();
        for (k, w) in want.iter().enumerate() {
            let k = k as i32;
            let (x, y) = (o.x + (k % EYES * 2 + 1) * f.at[2] / (EYES * 2), o.y + (k / EYES * 2 + 1) * f.at[3] / (EYES * 2));
            // another window may lie above ours there
            if under((x as u32 as u64) | (y as u32 as u64) << 32) != top { continue; }
            let c = get(dc, x, y);
            if c == u32::MAX { continue; }
            seen.push(c);
            // colours may be a little different: the desktop has its own idea of them
            let far = (0..3).map(|b| ((c >> (b * 8) & 255) as i32 - (w >> (b * 8) & 255) as i32).abs()).max().unwrap();
            if far < 40 { like += 1; } else { unlike += 1; }
        }
        ReleaseDC(0, dc);
        if like + unlike < 8 { return; }
        if like > unlike { self.done = true; self.say = Some("the picture of the graphics card goes straight into the window"); return; }
        // the next picture may have been there already: what counts is a window that has the same colour everywhere
        seen.sort();
        seen.dedup();
        if seen.len() > 2 { self.bad = 0; if self.n > 2000 { self.done = true; } return; }
        self.bad += 1;
        if self.bad > 2 { self.done = true; tinydroid_core::gl::host::alone(false); hide(); self.say = Some("the window for the graphics card stays empty: its pictures go the long way"); }
    }
}
