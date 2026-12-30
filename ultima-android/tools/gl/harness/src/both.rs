//! The same calls for Mesa and for our own renderer.
use gl::api::{self, A};
use gl::*;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};

extern "C" { fn dlopen(n: *const c_char, f: i32) -> *mut c_void; fn dlsym(h: *mut c_void, n: *const c_char) -> *mut c_void; }
type Any = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, f32, f32, f32, f32, f32, f32, f32, f32) -> u64;
pub enum Gl { Mesa(HashMap<String, Any>, Box<dyn Fn(&str) -> Any>, Box<dyn Fn()>), Mine(Box<Context>, SurfaceRc) }
/// Is the context that is current the one of Mesa alone?
static ALONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn sym(h: *mut c_void, n: &str) -> *mut c_void { let n = CString::new(n).unwrap(); unsafe { dlsym(h, n.as_ptr()) } }
impl Gl {
    pub fn mesa(ver: i32, w: i32, h: i32) -> Gl {
        unsafe {
            std::env::set_var("EGL_PLATFORM", "surfaceless");
            std::env::set_var("GALLIVM_PERF", "no_brilinear,no_rho_approx");
            let e = dlopen(c"libEGL.so.1".as_ptr(), 2 | 256);
            let g = dlopen(c"libGLESv2.so.2".as_ptr(), 2 | 256);
            assert!(!e.is_null() && !g.is_null());
            let f = |n: &str| -> Any { let p = sym(e, n); assert!(!p.is_null(), "{n}"); std::mem::transmute(p) };
            let c = |n: &str, a: &[u64]| -> u64 { let mut i = [0u64; 14]; i[..a.len()].copy_from_slice(a); f(n)(i[0], i[1], i[2], i[3], i[4], i[5], i[6], i[7], i[8], i[9], i[10], i[11], i[12], i[13], 0., 0., 0., 0., 0., 0., 0., 0.) };
            let d = c("eglGetDisplay", &[0]);
            let (mut a, mut b) = (0i32, 0i32);
            assert!(c("eglInitialize", &[d, &mut a as *mut _ as u64, &mut b as *mut _ as u64]) as u32 != 0);
            c("eglBindAPI", &[0x30a0]);
            let at = [0x3033i32, 1, 0x3040, if ver >= 3 { 0x40 } else if ver == 1 { 1 } else { 4 }, 0x3024, 8, 0x3021, 8, 0x3025, 24, 0x3026, 8, 0x3038];
            let (mut cfg, mut n) = (0u64, 0i32);
            c("eglChooseConfig", &[d, at.as_ptr() as u64, &mut cfg as *mut _ as u64, 1, &mut n as *mut _ as u64]);
            assert!(n > 0);
            let ca = [0x3098i32, ver, 0x3038];
            let ctx = c("eglCreateContext", &[d, cfg, 0, ca.as_ptr() as u64]);
            let sa = [0x3057i32, w, 0x3056, h, 0x3038];
            let s = c("eglCreatePbufferSurface", &[d, cfg, sa.as_ptr() as u64]);
            assert!(c("eglMakeCurrent", &[d, s, s, ctx]) as u32 != 0, "make current");
            let gpa = f("eglGetProcAddress");
            let look = move |n: &str| -> Any { let c = CString::new(n).unwrap(); let mut p = gpa(c.as_ptr() as u64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0., 0., 0., 0., 0., 0., 0., 0.); if p == 0 { p = sym(g, n) as u64; } assert!(p != 0, "{n}"); std::mem::transmute(p) };
            let make = f("eglMakeCurrent");
            Gl::Mesa(HashMap::new(), Box::new(look), Box::new(move || { make(d, s, s, ctx, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0., 0., 0., 0., 0., 0., 0., 0.); }))
        }
    }
    pub fn mine(ver: u8, w: i32, h: i32) -> Gl { let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(w, h, tex::F::Rgba8, true, true))); let mut c = Box::new(Context::new(ver, None)); c.attach(Some(s.clone()), Some(s.clone())); Gl::Mine(c, s) }
    /// Our calls, drawn by the driver behind them (WAY=card instead of our own renderer)
    pub fn card(ver: u8, w: i32, h: i32) -> Gl { gl::host::way("gpu"); let g = Gl::mine(ver, w, h); let Gl::Mine(mut c, s) = g else { unreachable!() }; let m = gl::host::join(&mut c, None, || gl::driver::open(gl::host::desktop())); if let Some(m) = m { println!("{m}"); } assert!(c.gpu.is_some()); c.attach(Some(s.clone()), Some(s.clone())); Gl::Mine(c, s) }
    /// What is compared with Mesa
    pub fn other(ver: u8, w: i32, h: i32) -> Gl { if std::env::var("WAY").is_ok_and(|v| v == "card") && ver > 1 { Gl::card(ver, w, h) } else { Gl::mine(ver, w, h) } }
    pub fn name(&self) -> &'static str { match self { Gl::Mesa(..) => "mesa", _ => "mine" } }
    pub fn call(&mut self, n: &str, i: &[u64], f: &[f32]) -> u64 {
        match self {
            Gl::Mesa(m, look, make) => { if !ALONE.swap(true, std::sync::atomic::Ordering::Relaxed) { make(); } let p = *m.entry(n.into()).or_insert_with(|| look(n)); let mut a = [0u64; 14]; a[..i.len()].copy_from_slice(i); let mut b = [0f32; 8]; b[..f.len()].copy_from_slice(f); unsafe { p(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13], b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]) } }
            Gl::Mine(c, _) => { if c.gpu.is_some() && ALONE.swap(false, std::sync::atomic::Ordering::Relaxed) { gl::host::elsewhere(); } let k = api::find(n).unwrap_or_else(|| panic!("no {n}")); let mut a = A::default(); a.i[..i.len()].copy_from_slice(i); a.f[..f.len()].copy_from_slice(f); api::call(c, k, &a) }
        }
    }
    pub fn i(&mut self, n: &str, i: &[i64]) -> u64 { let v: Vec<u64> = i.iter().map(|x| *x as u64).collect(); self.call(n, &v, &[]) }
    pub fn f(&mut self, n: &str, i: &[i64], f: &[f32]) -> u64 { let v: Vec<u64> = i.iter().map(|x| *x as u64).collect(); self.call(n, &v, f) }
    pub fn gen(&mut self, n: &str) -> i64 { let mut x = 0u32; self.i(n, &[1, &mut x as *mut _ as i64]); x as i64 }
    pub fn err(&mut self) -> u32 { self.i("glGetError", &[]) as u32 }
    pub fn shader(&mut self, kind: i64, src: &str) -> Result<i64, String> {
        let s = self.i("glCreateShader", &[kind]) as u32 as i64;
        let c = CString::new(src).unwrap();
        let p = c.as_ptr() as u64;
        self.i("glShaderSource", &[s, 1, &p as *const _ as i64, 0]);
        self.i("glCompileShader", &[s]);
        let mut ok = 0i32;
        self.i("glGetShaderiv", &[s, 0x8b81, &mut ok as *mut _ as i64]);
        if ok == 0 { let mut b = vec![0u8; 4096]; let mut n = 0i32; self.i("glGetShaderInfoLog", &[s, 4096, &mut n as *mut _ as i64, b.as_mut_ptr() as i64]); return Err(String::from_utf8_lossy(&b[..n as usize]).into()); }
        Ok(s)
    }
    pub fn program(&mut self, vs: &str, fs: &str) -> Result<i64, String> {
        let v = self.shader(0x8b31, vs)?;
        let f = self.shader(0x8b30, fs)?;
        let p = self.i("glCreateProgram", &[]) as u32 as i64;
        self.i("glAttachShader", &[p, v]);
        self.i("glAttachShader", &[p, f]);
        for (k, n) in [c"a_pos", c"a_uv", c"a_col"].iter().enumerate() { self.i("glBindAttribLocation", &[p, k as i64, n.as_ptr() as i64]); }
        self.i("glLinkProgram", &[p]);
        let mut ok = 0i32;
        self.i("glGetProgramiv", &[p, 0x8b82, &mut ok as *mut _ as i64]);
        if ok == 0 { let mut b = vec![0u8; 4096]; let mut n = 0i32; self.i("glGetProgramInfoLog", &[p, 4096, &mut n as *mut _ as i64, b.as_mut_ptr() as i64]); return Err(format!("link: {}", String::from_utf8_lossy(&b[..n as usize]))); }
        Ok(p)
    }
    pub fn loc(&mut self, p: i64, n: &str) -> i64 { let c = CString::new(n).unwrap(); self.i("glGetUniformLocation", &[p, c.as_ptr() as i64]) as i32 as i64 }
    pub fn read(&mut self, w: i32, h: i32) -> Vec<u8> { let mut v = vec![0u8; (w * h * 4) as usize]; self.i("glReadPixels", &[0, 0, w as i64, h as i64, 0x1908, 0x1401, v.as_mut_ptr() as i64]); v }
    pub fn readf(&mut self, w: i32, h: i32) -> Vec<f32> { let mut v = vec![0f32; (w * h * 4) as usize]; self.i("glReadPixels", &[0, 0, w as i64, h as i64, 0x1908, 0x1406, v.as_mut_ptr() as i64]); v }
}
