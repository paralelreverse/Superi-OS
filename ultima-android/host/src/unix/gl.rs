//! OpenGL ES of this computer through EGL: loaded when somebody wants it, without a window and without a display server.
//! TINYDROID_GL=gpu,direct,window measures how long it takes with one: memory that nobody looks at stands in for it.
use tinydroid_core::gl::host::Driver;
use std::ffi::{c_char, c_void, CStr};

extern "C" { fn dlopen(n: *const c_char, f: i32) -> *mut c_void; fn dlsym(h: *mut c_void, n: *const c_char) -> *mut c_void; }
type P = usize;
struct Lib { get: unsafe extern "C" fn(*const c_char) -> P, make: unsafe extern "C" fn(P, P, P, *const i32) -> P, kill: unsafe extern "C" fn(P, P) -> u32, cur: unsafe extern "C" fn(P, P, P, P) -> u32 }
pub struct Egl { f: Lib, gl: *mut c_void, dpy: P, cfg: P, surf: P, es: bool, pbuffer: unsafe extern "C" fn(P, P, *const i32) -> P, win: P }
/// `big`: the big OpenGL instead of OpenGL ES, to try out how it goes on Windows without the latter
pub fn open(big: bool) -> Result<Box<dyn Driver>, String> {
    unsafe {
        let e = dlopen(c"libEGL.so.1".as_ptr(), 2 | 256);
        let gl = dlopen(if big { c"libGL.so.1".as_ptr() } else { c"libGLESv2.so.2".as_ptr() }, 2 | 256);
        if e.is_null() || gl.is_null() { return Err("no libEGL.so.1 and libGLESv2.so.2 here".into()); }
        macro_rules! f { ($n:literal) => { { let p = dlsym(e, $n.as_ptr()); if p.is_null() { return Err(format!("libEGL has no {:?}", $n)); } std::mem::transmute(p) } } }
        let lib = Lib { get: f!(c"eglGetProcAddress"), make: f!(c"eglCreateContext"), kill: f!(c"eglDestroyContext"), cur: f!(c"eglMakeCurrent") };
        let display: unsafe extern "C" fn(P) -> P = f!(c"eglGetDisplay");
        let init: unsafe extern "C" fn(P, *mut i32, *mut i32) -> u32 = f!(c"eglInitialize");
        let bind: unsafe extern "C" fn(u32) -> u32 = f!(c"eglBindAPI");
        let choose: unsafe extern "C" fn(P, *const i32, *mut P, i32, *mut i32) -> u32 = f!(c"eglChooseConfig");
        let pbuffer: unsafe extern "C" fn(P, P, *const i32) -> P = f!(c"eglCreatePbufferSurface");
        let query: unsafe extern "C" fn(P, i32) -> *const c_char = f!(c"eglQueryString");
        // without a surface (Mesa), a card by itself (NVIDIA), whatever there is
        let mut all: Vec<P> = vec![];
        let far = (lib.get)(c"eglGetPlatformDisplayEXT".as_ptr());
        if far != 0 {
            let far: unsafe extern "C" fn(u32, P, *const i32) -> P = std::mem::transmute(far);
            all.push(far(0x31dd, 0, std::ptr::null()));
            let cards = (lib.get)(c"eglQueryDevicesEXT".as_ptr());
            if cards != 0 { let cards: unsafe extern "C" fn(i32, *mut P, *mut i32) -> u32 = std::mem::transmute(cards); let (mut l, mut n) = ([0; 8], 0); cards(8, l.as_mut_ptr(), &mut n); for d in &l[..n.clamp(0, 8) as usize] { all.push(far(0x313f, *d, std::ptr::null())); } }
        }
        all.push(display(0));
        for dpy in all {
            let (mut a, mut b) = (0, 0);
            if dpy == 0 || init(dpy, &mut a, &mut b) == 0 || bind(if big { 0x30a2 } else { 0x30a0 }) == 0 { continue; }
            let (mut cfg, mut n) = (0, 0);
            // for pbuffers, OpenGL ES 3 or the big one
            let want = [0x3033, 1, 0x3040, if big { 8 } else { 0x40 }, 0x3024, 8, 0x3021, 8, 0x3038];
            if choose(dpy, want.as_ptr(), &mut cfg, 1, &mut n) == 0 || n < 1 { continue; }
            let q = query(dpy, 0x3055);
            let none = !q.is_null() && CStr::from_ptr(q).to_string_lossy().contains("EGL_KHR_surfaceless_context");
            let surf = if none { 0 } else { pbuffer(dpy, cfg, [0x3057, 1, 0x3056, 1, 0x3038].as_ptr()) };
            return Ok(Box::new(Egl { f: lib, gl, dpy, cfg, surf, es: !big, pbuffer, win: 0 }));
        }
        Err("no display of EGL can be used".into())
    }
}
impl Driver for Egl {
    fn create(&mut self, share: u64) -> u64 {
        // the newest first
        let l: &[[i32; 7]] = if self.es { &[[0x3098, 3, 0x30fb, 2, 0x3038, 0, 0], [0x3098, 3, 0x3038, 0, 0, 0, 0]] } else { &[[0x3098, 4, 0x30fb, 6, 0x30fd, 2, 0x3038], [0x3098, 4, 0x30fb, 5, 0x30fd, 2, 0x3038], [0x3038, 0, 0, 0, 0, 0, 0]] };
        l.iter().map(|a| unsafe { (self.f.make)(self.dpy, self.cfg, share as P, a.as_ptr()) }).find(|c| *c != 0).unwrap_or(0) as u64
    }
    fn destroy(&mut self, c: u64) { unsafe { (self.f.kill)(self.dpy, c as P); } }
    fn current(&mut self, c: u64) -> bool { let s = if c == 0 { 0 } else { self.surf }; unsafe { (self.f.cur)(self.dpy, s, s, c as P) != 0 } }
    // a driver has an address for every name; the library only for those that are functions
    fn address(&mut self, n: &CStr) -> usize { unsafe { let p = dlsym(self.gl, n.as_ptr()) as usize; if p != 0 { p } else { (self.f.get)(n.as_ptr()) } } }
    fn es(&self) -> bool { self.es }
    fn window(&mut self, c: u64) -> Option<(i32, i32)> {
        if self.win == 0 {
            if !std::env::var("TINYDROID_GL").is_ok_and(|v| v.split(',').any(|x| x == "window")) { return None; }
            self.win = unsafe { (self.pbuffer)(self.dpy, self.cfg, [0x3057, 1280, 0x3056, 1280, 0x3038].as_ptr()) };
        }
        unsafe { (self.win != 0 && (self.f.cur)(self.dpy, self.win, self.win, c as P) != 0).then_some((1280, 720)) }
    }
}
