//! OpenGL ES on the graphics card of the computer: calls go to its driver as they are. Only what a window, a video or an
//! older way of saying things needs becomes something else on the way:
//! - "framebuffer 0" is a framebuffer object with the memory of the surface, and nobody can tell from the answers
//! - textures of videos are ordinary textures here, and shaders are told so
//! - a finished frame is fetched when somebody looks at it (`Shot`), so windows, pages and screenshots stay as they are;
//!   if it is all that can be seen and the host has a window for it, it goes there without being fetched (`present`)
//! Contexts share what the application wants them to share. OpenGL ES 1 stays with our own renderer.
use super::api::{self, constant, r32, w32, A};
use super::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, CStr, CString};
use std::rc::Weak;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

/// What the host knows about the driver of this computer
pub trait Driver {
    /// A context that shares its objects with another one (0: with none); 0 if that is not possible
    fn create(&mut self, share: u64) -> u64;
    fn destroy(&mut self, c: u64);
    /// 0: none
    fn current(&mut self, c: u64) -> bool;
    fn address(&mut self, n: &CStr) -> usize;
    /// Is it OpenGL ES, or the big OpenGL that understands its shaders, too?
    fn es(&self) -> bool;
    /// A picture starts on its way into that window: from here on counts what `show` says. The first thing it does is to change to another context, and there some drivers wait already until
    /// the card is done with the one before
    fn begin(&mut self) {}
    /// Make a context current that draws straight into the window people look at. How big the picture is there; None: no window
    fn window(&mut self, _c: u64) -> Option<(i32, i32)> { None }
    /// What was drawn there is to be seen. `look`: what colour a place of the window has that nobody has seen yet. True: that took a good part of the time between two pictures, so the card
    /// is what the others wait for
    fn show(&mut self, _look: &dyn Fn(i32, i32) -> u32) -> bool { false }
    /// Something for the log
    fn note(&mut self) -> Option<&'static str> { None }
}

// ---- which way ----
/// 0: as it fits, 1: processor, 2: graphics card. What the command line says, and what somebody has set
static WAY: AtomicU8 = AtomicU8::new(0);
static SET: AtomicU8 = AtomicU8::new(0);
static PREFER: AtomicBool = AtomicBool::new(false);
fn named(s: &str) -> Option<u8> { Some(match s { "auto" => 0, "cpu" => 1, "gpu" => 2, _ => return None }) }
pub fn way(s: &str) -> bool { named(s).map(|w| WAY.store(w, Relaxed)).is_some() }
pub fn setting(s: &str) -> bool { named(s).map(|w| SET.store(w, Relaxed)).is_some() }
/// Heavy games are better off with the graphics card. To be called before the first context is made
pub fn prefer_gpu(on: bool) { PREFER.store(on, Relaxed); }
/// Is this a game, that may expect what the drivers of phones do?
pub fn game() -> bool { PREFER.load(Relaxed) }
fn env() -> &'static (u8, bool, bool, bool, bool) { static E: std::sync::OnceLock<(u8, bool, bool, bool, bool)> = std::sync::OnceLock::new(); E.get_or_init(|| { let v = std::env::var("TINYDROID_GL").unwrap_or_default(); (v.split(',').find_map(named).unwrap_or(0), v.split(',').any(|x| x == "desktop"), v.split(',').any(|x| x == "noastc"), v.split(',').any(|x| x == "direct"), v.split(',').any(|x| x == "nodraw")) }) }
/// For tests: the big OpenGL even if there is OpenGL ES
pub fn desktop() -> bool { env().1 }
/// 0: no, 1: if it is a real one, 2: whatever there is
fn wanted() -> u8 { match [WAY.load(Relaxed), env().0, SET.load(Relaxed)].into_iter().find(|w| *w > 0) { Some(1) => 0, Some(_) => 2, None => PREFER.load(Relaxed) as u8 } }

/// May finished pictures go into the window without us? Somebody may have said no (`straight=0`), or the host may have seen that nothing
/// comes of it. For a card that is none there is nothing to gain.
static ALONE: AtomicBool = AtomicBool::new(true);
pub fn alone(on: bool) { ALONE.store(on, Relaxed); }
#[allow(static_mut_refs)]
pub fn direct() -> bool { env().3 || ALONE.load(Relaxed) && unsafe { CARD.as_ref().is_some_and(|c| !c.soft()) } }

/// The graphics card that draws, if one does
#[allow(static_mut_refs)]
pub fn who() -> Option<String> { unsafe { CARD.as_ref().map(|c| c.name.clone()) } }
/// How many pictures there were since the last time, and how often the card did not keep up with them. Mostly not: it has too much to do, and fewer pixels would help
#[allow(static_mut_refs)]
pub fn behind() -> (u32, u32) { unsafe { CARD.as_mut().map_or((0, 0), |c| (std::mem::take(&mut c.lag.seen), std::mem::take(&mut c.lag.late))) } }
/// The same for the log, which asks less often
#[allow(static_mut_refs)]
pub fn lagged() -> (u32, u32) { unsafe { CARD.as_mut().map_or((0, 0), |c| std::mem::take(&mut c.lag.all)) } }
/// Has somebody said that it has to be the graphics card?
pub fn insists() -> bool { wanted() == 2 }

// ---- the driver ----
macro_rules! own { ($($n:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
    /// Functions that are called from here
    #[allow(non_snake_case)] #[derive(Default)] struct Own { $($n: usize),* }
    impl Own { fn load(f: &mut dyn FnMut(&str) -> usize) -> Result<Own, String> { let o = Own { $($n: f(stringify!($n))),* }; $(if o.$n == 0 { return Err(format!("the driver has no {}", stringify!($n))); })* Ok(o) } }
    #[allow(non_snake_case, clippy::too_many_arguments)] impl Card { $(fn $n(&self, $($a: $t),*) $(-> $r)? { unsafe { std::mem::transmute::<usize, unsafe extern "system" fn($($t),*) $(-> $r)?>(self.o.$n)($($a),*) } })* }
} }
own! {
    glGetError() -> u32; glGetString(e: u32) -> *const c_char; glGetStringi(e: u32, i: u32) -> *const c_char; glGetIntegerv(e: u32, p: *mut i32); glEnable(e: u32); glDisable(e: u32); glFlush();
    glGenFramebuffers(n: i32, p: *mut u32); glDeleteFramebuffers(n: i32, p: *const u32); glBindFramebuffer(t: u32, n: u32); glFramebufferRenderbuffer(t: u32, a: u32, k: u32, n: u32); glCheckFramebufferStatus(t: u32) -> u32; glFramebufferTexture2D(t: u32, a: u32, k: u32, n: u32, l: i32);
    glGenRenderbuffers(n: i32, p: *mut u32); glDeleteRenderbuffers(n: i32, p: *const u32); glBindRenderbuffer(t: u32, n: u32); glRenderbufferStorage(t: u32, f: u32, w: i32, h: i32);
    glDrawBuffers(n: i32, p: *const u32); glReadBuffer(e: u32); glInvalidateFramebuffer(t: u32, n: i32, p: *const u32);
    glGenBuffers(n: i32, p: *mut u32); glDeleteBuffers(n: i32, p: *const u32); glBlitFramebuffer(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32, m: u32, l: u32); glFenceSync(k: u32, f: u32) -> usize; glWaitSync(s: usize, f: u32, t: u64); glClientWaitSync(s: usize, f: u32, t: u64) -> u32; glDeleteSync(s: usize); glBindBuffer(t: u32, n: u32); glBufferData(t: u32, n: isize, p: *const u8, u: u32); glMapBufferRange(t: u32, o: isize, n: isize, a: u32) -> *mut u8; glUnmapBuffer(t: u32) -> u8; glGetBufferParameteriv(t: u32, e: u32, p: *mut i32);
    glReadPixels(x: i32, y: i32, w: i32, h: i32, f: u32, t: u32, p: *mut u8); glPixelStorei(e: u32, v: i32); glViewport(x: i32, y: i32, w: i32, h: i32); glScissor(x: i32, y: i32, w: i32, h: i32);
    glActiveTexture(e: u32); glBindTexture(t: u32, n: u32); glTexParameteri(t: u32, e: u32, v: i32); glTexImage2D(t: u32, l: i32, i: i32, w: i32, h: i32, b: i32, f: u32, y: u32, p: *const u8); glTexSubImage2D(t: u32, l: i32, x: i32, y: i32, w: i32, h: i32, f: u32, k: u32, p: *const u8); glTexImage3D(t: u32, l: i32, i: i32, w: i32, h: i32, d: i32, b: i32, f: u32, y: u32, p: *const u8); glTexSubImage3D(t: u32, l: i32, x: i32, y: i32, z: i32, w: i32, h: i32, d: i32, f: u32, k: u32, p: *const u8);
    glShaderSource(s: u32, n: i32, p: *const *const c_char, l: *const i32); glGetShaderiv(s: u32, e: u32, p: *mut i32); glGetShaderInfoLog(s: u32, n: i32, l: *mut i32, p: *mut u8); glLinkProgram(p: u32); glGetProgramiv(p: u32, e: u32, v: *mut i32); glGetProgramInfoLog(s: u32, n: i32, l: *mut i32, p: *mut u8); glGetAttachedShaders(p: u32, n: i32, c: *mut i32, s: *mut u32); glGetUniformLocation(p: u32, n: *const c_char) -> i32; glGetUniformiv(p: u32, l: i32, v: *mut i32);
    glCreateShader(k: u32) -> u32; glCompileShader(s: u32); glDeleteShader(s: u32); glCreateProgram() -> u32; glAttachShader(p: u32, s: u32); glUseProgram(p: u32); glUniform4f(l: i32, x: f32, y: f32, z: f32, w: f32); glDrawArrays(k: u32, a: i32, n: i32); glBlendFunc(s: u32, d: u32); glGenTextures(n: i32, p: *mut u32);
}
/// One function of the application's: where the driver has it, which of its arguments are floats, and what we do instead
#[derive(Clone, Copy)]
struct Entry { at: usize, fl: u16, own: Option<api::Fun> }
struct Card { drv: Box<dyn Driver>, cur: u64, /* the function that runs */ k: usize, f: Vec<Entry>, o: Own, es: bool, ver: (i32, i32), name: String, exts: String, packed: Vec<i32>, bgra: bool, astc: bool, lag: Lag }
/// Does the card keep up? When a picture comes it is asked whether it is done with the one before the last (the last one may still be on its way through the driver although nobody is
/// too slow): the fences of both, the context that they belong to, whether showing the last one took long, how often it was asked, and how often it was not done; both
/// once more for the log
#[derive(Default)]
struct Lag { sync: [usize; 2], of: u64, long: bool, seen: u32, late: u32, all: (u32, u32) }
static mut CARD: Option<Box<Card>> = None;
static mut NONE: bool = false;
// calls only come from one thread
#[allow(static_mut_refs)]
fn card() -> &'static mut Card { unsafe { CARD.as_mut().unwrap() } }
/// Which arguments go into the registers for floats
fn floats(n: &str) -> u16 {
    match n {
        "glClearColor" | "glBlendColor" => 15, "glClearDepthf" | "glLineWidth" | "glSampleCoverage" | "glMinSampleShading" => 1, "glDepthRangef" | "glPolygonOffset" => 3, "glTexParameterf" | "glSamplerParameterf" | "glClearBufferfi" => 4, "glPrimitiveBoundingBox" => 255,
        _ => { let (b, first) = if let Some(b) = n.strip_prefix("glProgramUniform") { (b, 2) } else if let Some(b) = n.strip_prefix("glUniform") { (b, 1) } else if let Some(b) = n.strip_prefix("glVertexAttrib") { (b, 1) } else { return 0 }; match b { "1f" => 1 << first, "2f" => 3 << first, "3f" => 7 << first, "4f" => 15 << first, _ => 0 } }
    }
}
/// Numbers and floats go separate ways here, as on the processors of phones.
#[cfg(not(windows))]
unsafe fn raw(e: &Entry, a: &A) -> u64 { let (i, f) = (&a.i, &a.f); std::mem::transmute::<usize, unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, f32, f32, f32, f32, f32, f32, f32, f32) -> u64>(e.at)(i[0], i[1], i[2], i[3], i[4], i[5], i[6], i[7], i[8], i[9], i[10], i[11], i[12], i[13], i[14], i[15], f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7]) }
/// On Windows each argument has its place, and the first four of them have a register of either kind.
#[cfg(windows)]
unsafe fn raw(e: &Entry, a: &A) -> u64 {
    let mut v = a.i;
    if e.fl != 0 { let (mut i, mut f) = (0, 0); for (k, v) in v.iter_mut().enumerate() { if e.fl >> k & 1 != 0 { *v = a.f[f].to_bits() as u64; f += 1; } else { *v = a.i[i]; i += 1; } } }
    macro_rules! go { ($a:ty, $b:ty, $c:ty, $d:ty) => { std::mem::transmute::<usize, unsafe extern "system" fn($a, $b, $c, $d, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u64>(e.at)(<$a as Slot>::of(v[0]), <$b as Slot>::of(v[1]), <$c as Slot>::of(v[2]), <$d as Slot>::of(v[3]), v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12], v[13], v[14], v[15]) } }
    match e.fl & 15 { 0 => go!(u64, u64, u64, u64), 1 => go!(f32, u64, u64, u64), 2 => go!(u64, f32, u64, u64), 3 => go!(f32, f32, u64, u64), 4 => go!(u64, u64, f32, u64), 6 => go!(u64, f32, f32, u64), 12 => go!(u64, u64, f32, f32), 14 => go!(u64, f32, f32, f32), _ => go!(f32, f32, f32, f32) }
}
#[cfg(windows)] trait Slot { fn of(v: u64) -> Self; }
#[cfg(windows)] impl Slot for u64 { fn of(v: u64) -> u64 { v } }
#[cfg(windows)] impl Slot for f32 { fn of(v: u64) -> f32 { f32::from_bits(v as u32) } }

/// Somebody else has made a context current.
#[allow(static_mut_refs)]
pub fn elsewhere() { if let Some(c) = unsafe { CARD.as_mut() } { c.cur = u64::MAX; } }
impl Card {
    fn now(&mut self, h: u64) { if self.cur != h { self.drv.current(h); self.cur = h; } }
    /// The first context is there and current: look at what it can do.
    fn look(mut drv: Box<dyn Driver>, h: u64) -> Result<Card, String> {
        let es = drv.es();
        let mut find = |n: &str| -> usize {
            for e in ["", "OES", "EXT", "KHR", "ARB", "ANGLE", "NV"] { let p = drv.address(&CString::new(format!("{n}{e}")).unwrap()); if p != 0 { return p; } }
            // names that the big one has without an ending
            for e in ["OES", "EXT"] { if let Some(b) = n.strip_suffix(e) { let p = drv.address(&CString::new(b).unwrap()); if p != 0 { return p; } } }
            0
        };
        let o = Own::load(&mut find)?;
        let mut f = vec![];
        let mut k = 0;
        while let Some((n, ours)) = api::fun(k) {
            let own = [OWN, KINDS, DRAWS_, OBJECTS].into_iter().flatten().find(|x| x.0 == n).map(|x| x.1);
            // what only OpenGL ES 1 has, and notes for tools: answered here
            let own = if k >= api::API.len() || n.contains("Debug") || n.contains("Label") || n.contains("Marker") { Some(ours) } else { own };
            f.push(Entry { at: if own.is_some() && k >= api::API.len() { 0 } else { find(n) }, fl: floats(n), own });
            k += 1;
        }
        let mut c = Card { drv, cur: h, k: 0, f, o, es, ver: (0, 0), name: String::new(), exts: String::new(), packed: vec![], bgra: true, astc: true, lag: Lag::default() };
        let s = |p: *const c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
        let (vendor, renderer, version) = (s(c.glGetString(0x1f00)), s(c.glGetString(0x1f01)), s(c.glGetString(0x1f02)));
        let v = |c: &Card, e: u32| { let mut v = 0; c.glGetIntegerv(e, &mut v); v };
        let (ver, n) = ((v(&c, 0x821b), v(&c, 0x821c)), v(&c, 0x821d));
        c.name = format!("{renderer} ({vendor}), {version}");
        if ver.0 < 3 || !es && ver < (4, 3) { return Err(format!("{} is too old", c.name)); }
        let have: Vec<String> = (0..n.clamp(0, 4096) as u32).map(|k| s(c.glGetStringi(0x1f03, k))).collect();
        let n = v(&c, 0x86a2).clamp(0, 1024) as usize;
        let mut packed = vec![0i32; n + 64];
        c.glGetIntegerv(0x86a3, packed.as_mut_ptr());
        packed.truncate(n);
        c.ver = if es { ver } else { (3, if ver >= (4, 5) { 1 } else { 0 }) };
        // the big one does not list what every OpenGL ES 3 has
        for f in [0x9274, 0x9275, 0x9276, 0x9277, 0x9278, 0x9279, 0x9270, 0x9271, 0x9272, 0x9273, 0x8d64] { if !packed.contains(&f) { packed.push(f); } }
        let has = |n: &str| have.iter().any(|h| h == n);
        let mut exts: Vec<&str> = if es { PLAIN.split(' ').filter(|n| has(n)).collect() } else { api::EXT2.split(' ').chain(api::EXT3.trim().split(' ')).collect() };
        for (n, ask) in ALSO { if !exts.contains(n) && (ask.is_empty() || ask.split(' ').any(&has)) { exts.push(n); } }
        c.exts = exts.join(" ");
        for (e, f) in S3TC { if c.exts.contains(e) { for f in *f { if !packed.contains(f) { packed.push(*f); } } } }
        if c.exts.contains("texture_compression_astc_ldr") { for f in (0x93b0..=0x93bd).chain(0x93d0..=0x93dd) { if !packed.contains(&f) { packed.push(f); } } }
        c.packed = packed;
        c.bgra = !es || has("GL_EXT_texture_format_BGRA8888");
        // `noastc` in TINYDROID_GL: as on cards without it
        c.astc = has("GL_KHR_texture_compression_astc_ldr") && !env().2;
        while c.glGetError() != 0 {}
        Ok(c)
    }
    /// Is it a program that draws with the processor and only looks like a card?
    fn soft(&self) -> bool { ["llvmpipe", "softpipe", "swrast", "SwiftShader", "GDI Generic", "Basic Render"].iter().any(|n| self.name.contains(n)) }
    /// How the pixels of the application lie while we fetch or store some of our own
    fn plain(&self, pack: bool, s: &Store, buf: u32, back: bool) {
        let (d, t) = (Store::default(), if pack { 0x88eb } else { 0x88ec });
        let l: [(u32, usize, usize); 6] = if pack { [(0x0d05, s.align, d.align), (0x0d02, s.row, 0), (0x0d04, s.skip[0], 0), (0x0d03, s.skip[1], 0), (0, 0, 0), (0, 0, 0)] } else { [(0x0cf5, s.align, d.align), (0x0cf2, s.row, 0), (0x806e, s.rows, 0), (0x0cf4, s.skip[0], 0), (0x0cf3, s.skip[1], 0), (0x806d, s.skip[2], 0)] };
        for (e, own, want) in l { if own != want { self.glPixelStorei(e, if back { own } else { want } as i32); } }
        if buf != 0 { self.glBindBuffer(t, if back { buf } else { 0 }); }
    }
}
/// Extensions that need no functions, or only such as we pass on
const PLAIN: &str = "GL_OES_rgb8_rgba8 GL_OES_texture_npot GL_OES_packed_depth_stencil GL_OES_depth24 GL_OES_depth32 GL_OES_depth_texture GL_OES_depth_texture_cube_map GL_OES_element_index_uint GL_OES_standard_derivatives GL_OES_vertex_array_object GL_OES_mapbuffer GL_EXT_texture_format_BGRA8888 GL_EXT_read_format_bgra GL_EXT_discard_framebuffer GL_OES_texture_float GL_OES_texture_half_float GL_OES_texture_float_linear GL_OES_texture_half_float_linear GL_EXT_blend_minmax GL_EXT_shader_texture_lod GL_EXT_sRGB GL_EXT_texture_rg GL_EXT_texture_storage GL_EXT_map_buffer_range GL_EXT_unpack_subimage GL_NV_pack_subimage GL_EXT_instanced_arrays GL_ANGLE_instanced_arrays GL_EXT_draw_instanced GL_EXT_color_buffer_half_float GL_EXT_color_buffer_float GL_EXT_float_blend GL_EXT_frag_depth GL_OES_required_internalformat GL_OES_surfaceless_context GL_EXT_draw_buffers GL_EXT_draw_buffers_indexed GL_OES_draw_buffers_indexed GL_EXT_texture_filter_anisotropic GL_EXT_texture_compression_s3tc GL_EXT_texture_compression_dxt1 GL_EXT_texture_compression_s3tc_srgb GL_NV_sRGB_formats GL_EXT_texture_compression_rgtc GL_EXT_texture_compression_bptc GL_KHR_texture_compression_astc_ldr GL_KHR_texture_compression_astc_hdr GL_KHR_texture_compression_astc_sliced_3d GL_OES_texture_compression_astc GL_EXT_texture_sRGB_decode GL_EXT_texture_sRGB_R8 GL_EXT_texture_norm16 GL_EXT_shader_framebuffer_fetch GL_EXT_shader_framebuffer_fetch_non_coherent GL_EXT_shader_integer_mix GL_EXT_shader_implicit_conversions GL_EXT_shader_io_blocks GL_OES_shader_io_blocks GL_EXT_gpu_shader5 GL_OES_gpu_shader5 GL_OES_sample_shading GL_OES_sample_variables GL_OES_shader_multisample_interpolation GL_OES_shader_image_atomic GL_OES_texture_stencil8 GL_OES_texture_storage_multisample_2d_array GL_EXT_texture_cube_map_array GL_OES_texture_cube_map_array GL_EXT_texture_buffer GL_OES_texture_buffer GL_EXT_copy_image GL_OES_copy_image GL_EXT_geometry_shader GL_OES_geometry_shader GL_EXT_tessellation_shader GL_OES_tessellation_shader GL_EXT_texture_border_clamp GL_OES_texture_border_clamp GL_EXT_draw_elements_base_vertex GL_OES_draw_elements_base_vertex GL_EXT_multi_draw_arrays GL_EXT_occlusion_query_boolean GL_EXT_clip_cull_distance GL_EXT_depth_clamp GL_KHR_context_flush_control GL_EXT_conservative_depth GL_EXT_buffer_storage GL_EXT_base_instance GL_KHR_robustness GL_EXT_robustness GL_KHR_blend_equation_advanced GL_KHR_blend_equation_advanced_coherent GL_EXT_primitive_bounding_box GL_EXT_separate_shader_objects GL_ANDROID_extension_pack_es31a";
/// What is said about it, and what the driver has to have for that. Nothing: we see to it ourselves
const ALSO: &[(&str, &str)] = &[("GL_OES_EGL_image", ""), ("GL_OES_EGL_image_external", ""), ("GL_OES_EGL_image_external_essl3", ""), ("GL_OES_compressed_ETC1_RGB8_texture", ""), ("GL_EXT_texture_compression_s3tc", "GL_EXT_texture_compression_s3tc"), ("GL_EXT_texture_compression_dxt1", "GL_EXT_texture_compression_s3tc"), ("GL_EXT_texture_compression_s3tc_srgb", "GL_EXT_texture_sRGB GL_EXT_texture_compression_s3tc_srgb"), ("GL_EXT_texture_compression_rgtc", "GL_ARB_texture_compression_rgtc GL_EXT_texture_compression_rgtc"), ("GL_EXT_texture_compression_bptc", "GL_ARB_texture_compression_bptc GL_EXT_texture_compression_bptc"), ("GL_KHR_texture_compression_astc_ldr", ""), ("GL_EXT_texture_filter_anisotropic", "GL_EXT_texture_filter_anisotropic GL_ARB_texture_filter_anisotropic"), ("GL_OES_packed_depth_stencil", ""), ("GL_OES_depth24", ""), ("GL_OES_rgb8_rgba8", "")];
const S3TC: &[(&str, &[i32])] = &[("GL_EXT_texture_compression_s3tc", &[0x83f0, 0x83f1, 0x83f2, 0x83f3]), ("GL_EXT_texture_compression_bptc", &[0x8e8c, 0x8e8d, 0x8e8e, 0x8e8f])];

// ---- contexts ----
/// Cards have more units for textures than our renderer, and some engines use the last one.
const MANY: usize = 256;
/// Contexts with the same objects. Each of them says which buffer pixels are read into at the moment.
#[derive(Default)]
pub struct Group { ctxs: RefCell<Vec<(u64, Rc<Cell<u32>>)>>, /* a context of our own, and its framebuffer object: nobody else's settings are in the way */ own: Cell<(u64, u32)>, /* frames go to the window by themselves */ direct: Cell<bool>, /* memory for frames: name, size, format */ spare: RefCell<Vec<(u32, i32, i32, u32)>>, /* buffers for finished frames, and their size */ pool: RefCell<Vec<(u32, usize)>>, shots: RefCell<Vec<Weak<Shot>>>, /* textures of videos */ ext: RefCell<std::collections::HashSet<u32>>, /* shaders that look at videos: their text, what they call them */ sh: RefCell<HashMap<u32, (String, Vec<String>)>>, /* the same for programs: name and place */ pr: RefCell<HashMap<u32, Vec<(String, i32)>>>, /* one texture that stands for another one */ same: RefCell<HashMap<u32, u32>>, /* what lies above the picture in the window */ over: RefCell<Over> }
impl Group {
    /// Some context of these has to be the current one, no matter which. The buffer that is bound in it for reading
    /// Our own context is the current one; its framebuffer object
    fn ours(&self) -> Option<u32> {
        let d = card();
        if self.own.get().0 == 0 {
            let h = d.drv.create(self.ctxs.borrow().first()?.0);
            if h == 0 { return None; }
            d.now(h);
            let mut f = 0;
            d.glGenFramebuffers(1, &mut f);
            self.own.set((h, f));
        }
        d.now(self.own.get().0);
        Some(self.own.get().1)
    }
    fn enter(&self) -> Option<u32> { let l = self.ctxs.borrow(); let d = card(); let c = l.iter().find(|c| c.0 == d.cur).or(l.first())?; d.now(c.0); Some(c.1.get()) }
}
pub struct Gpu { h: u64, g: Rc<Group>, /* memory of surfaces, and the framebuffer object for each */ fbs: Vec<(Weak<Cell<()>>, u32, u32)>, /* what "0" is: for drawing, for reading */ zero: [u32; 2], packb: Rc<Cell<u32>>, /* textures that are bound, for each unit: the flat one, that of a video */ tex: Vec<[u32; 2]>, /* the program in use looks at videos */ video: bool, sized: bool }
impl Drop for Gpu {
    fn drop(&mut self) {
        let d = card();
        if self.g.ctxs.borrow().len() == 1 { for s in self.g.shots.borrow_mut().drain(..) { if let Some(s) = s.upgrade() { s.fetch(); } } }
        self.g.ctxs.borrow_mut().retain(|c| c.0 != self.h);
        if self.g.ctxs.borrow().is_empty() && self.g.own.get().0 != 0 { d.now(0); d.drv.destroy(self.g.own.replace((0, 0)).0); }
        if d.cur == self.h { d.now(0); }
        d.drv.destroy(self.h);
    }
}
/// Make this context one of the graphics card, if that is wanted and possible. What to tell about it, once
#[allow(static_mut_refs)]
pub fn join(c: &mut Context, share: Option<&Context>, get: impl FnOnce() -> Result<Box<dyn Driver>, String>) -> Option<String> {
    let want = wanted();
    if want == 0 || c.ver < 2 || unsafe { NONE } || share.is_some_and(|s| s.gpu.is_none()) { return None; }
    let g = share.and_then(|s| s.gpu.as_ref()).map(|s| (s.g.clone(), s.h));
    let mut say = None;
    let h = if unsafe { CARD.is_none() } {
        let r = get().and_then(|mut drv| { let h = drv.create(0); if h == 0 || !drv.current(h) { return Err("the driver gives no context".into()); } let c = Card::look(drv, h)?; if want == 1 && c.soft() { return Err(format!("{} is no graphics card", c.name)); } Ok((c, h)) });
        match r { Ok((c, h)) => { say = Some(format!("the graphics card draws: {}", c.name)); unsafe { CARD = Some(Box::new(c)); } h } Err(e) => { unsafe { NONE = true; } return Some(format!("the processor draws: {e}")); } }
    } else { let d = card(); let h = d.drv.create(g.as_ref().map_or(0, |g| g.1)); if h == 0 { return Some("the driver gives no further context".into()); } h };
    let d = card();
    let g = g.map_or_else(|| Rc::new(Group::default()), |g| g.0);
    let packb = Rc::new(Cell::new(0));
    g.ctxs.borrow_mut().push((h, packb.clone()));
    // to try it out where there is no window: TINYDROID_GL=direct
    if env().3 { g.direct.set(true); }
    // the big one does on demand what the small one always does
    if !d.es { d.now(h); for e in [0x8642, 0x8861, 0x8db9, 0x884f] { d.glEnable(e); } while d.glGetError() != 0 {} }
    c.gpu = Some(Box::new(Gpu { h, g, fbs: vec![], zero: [0; 2], packb, tex: vec![[0; 2]; MANY], video: false, sized: false }));
    say
}

// ---- surfaces ----
/// Memory of a surface on the card
pub struct Back { g: Rc<Group>, col: u32, deep: u32, tag: Rc<Cell<()>> }
impl Drop for Back { fn drop(&mut self) { if self.g.enter().is_some() { let n = [self.col, self.deep]; card().glDeleteRenderbuffers(if self.deep != 0 { 2 } else { 1 }, n.as_ptr()); } } }
/// Without alpha a surface counts as opaque, also when colours are mixed with what is there.
fn shade(q: &Surface) -> u32 { if q.f.alpha() { 0x8058 } else { 0x8051 } }
fn memory(f: u32, w: i32, h: i32) -> u32 { let d = card(); let (mut was, mut n) = (0, 0); d.glGetIntegerv(0x8ca7, &mut was); d.glGenRenderbuffers(1, &mut n); d.glBindRenderbuffer(0x8d41, n); d.glRenderbufferStorage(0x8d41, f, w, h); d.glBindRenderbuffer(0x8d41, was as u32); n }
/// The framebuffer object that leads to a surface
fn zero(c: &mut Context, s: &SurfaceRc) -> u32 {
    let q = surf(s);
    let g = c.gpu.as_mut().unwrap();
    let d = card();
    if q.card.as_ref().map_or(true, |b| !Rc::ptr_eq(&b.g, &g.g)) {
        q.card = None;
        d.now(g.h);
        let col = memory(shade(q), q.w, q.h);
        q.card = Some(Back { g: g.g.clone(), col, deep: if q.z || q.st { memory(0x88f0, q.w, q.h) } else { 0 }, tag: Rc::new(Cell::new(())) });
    }
    let b = q.card.as_ref().unwrap();
    d.now(g.h);
    g.fbs.retain(|f| f.0.strong_count() > 0 || { d.glDeleteFramebuffers(1, &f.1); false });
    // it may have got other memory for its colours since then
    if let Some(f) = g.fbs.iter_mut().find(|f| f.0.as_ptr() == Rc::as_ptr(&b.tag)) { if f.2 != b.col { d.glBindFramebuffer(0x8ca9, f.1); d.glFramebufferRenderbuffer(0x8ca9, 0x8ce0, 0x8d41, b.col); f.2 = b.col; d.glBindFramebuffer(0x8ca9, if c.fd == 0 { g.zero[0] } else { c.fd }); } return f.1; }
    let mut f = 0;
    d.glGenFramebuffers(1, &mut f);
    d.glBindFramebuffer(0x8d40, f);
    d.glFramebufferRenderbuffer(0x8d40, 0x8ce0, 0x8d41, b.col);
    if b.deep != 0 { if q.z { d.glFramebufferRenderbuffer(0x8d40, 0x8d00, 0x8d41, b.deep); } if q.st { d.glFramebufferRenderbuffer(0x8d40, 0x8d20, 0x8d41, b.deep); } }
    g.fbs.push((Rc::downgrade(&b.tag), f, b.col));
    f
}
/// The surfaces of a context are others now, or have another size: "0" leads there.
pub fn attach(c: &mut Context) {
    let (Some(ds), rs) = (c.draw.clone(), c.read.clone()) else { return };
    let z = [zero(c, &ds), rs.map_or(0, |r| zero(c, &r))];
    let g = c.gpu.as_mut().unwrap();
    g.zero = z;
    let d = card();
    d.now(g.h);
    if !std::mem::replace(&mut g.sized, true) { let s = surf(&ds); d.glViewport(0, 0, s.w, s.h); d.glScissor(0, 0, s.w, s.h); }
    real(c);
}
/// Bind what the application has bound.
fn real(c: &Context) { let (g, d) = (c.gpu.as_ref().unwrap(), card()); d.glBindFramebuffer(0x8ca9, if c.fd == 0 { g.zero[0] } else { c.fd }); d.glBindFramebuffer(0x8ca8, if c.fr == 0 { g.zero[1] } else { c.fr }); }

// ---- frames ----
/// Time that went by until the card had finished what somebody wanted to see, in ns since the last question
static WAITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn waited() -> u64 { WAITED.swap(0, Relaxed) }
/// A finished frame. The card copies it into a buffer while the application goes on; whoever looks at it waits if need be.
pub struct Shot { g: Rc<Group>, /* the picture itself, or a copy of it in a buffer */ col: u32, f: u32, sync: Cell<usize>, buf: u32, size: usize, pub w: i32, pub h: i32, at: Cell<*const u8>, all: RefCell<Option<Vec<u8>>> }
impl Shot {
    /// Line 0 is at the bottom.
    fn px(&self) -> *const u8 {
        if let Some(a) = &*self.all.borrow() { return a.as_ptr(); }
        if self.col != 0 { let mut v = vec![0; (self.w * self.h * 4) as usize]; if self.open().is_some() { card().glReadPixels(0, 0, self.w, self.h, 0x1908, 0x1401, v.as_mut_ptr()); } *self.all.borrow_mut() = Some(v); return self.px(); }
        if self.at.get().is_null() { let t = show::now(); if let Some(old) = self.g.enter() { let d = card(); d.glBindBuffer(0x88eb, self.buf); self.at.set(d.glMapBufferRange(0x88eb, 0, (self.w * self.h * 4) as isize, 1)); d.glBindBuffer(0x88eb, old); } WAITED.fetch_add(show::now() - t, Relaxed); }
        if self.at.get().is_null() { *self.all.borrow_mut() = Some(vec![0; (self.w * self.h * 4) as usize]); return self.px(); }
        self.at.get()
    }
    /// In our own context, with the picture where it is read from, as soon as it is finished
    fn open(&self) -> Option<()> { let f = self.g.ours()?; let d = card(); let s = self.sync.replace(0); if s != 0 { d.glWaitSync(s, 0, u64::MAX); d.glDeleteSync(s); } d.glBindFramebuffer(0x8ca8, f); d.glFramebufferRenderbuffer(0x8ca8, 0x8ce0, 0x8d41, self.col); Some(()) }
    /// So many pixels of a line, counted from the top
    fn row(&self, y: i32) -> &[u32] { unsafe { std::slice::from_raw_parts((self.px() as *const u32).add((self.h - 1 - y) as usize * self.w as usize), self.w as usize) } }
    pub fn line<X>(&self, y: i32, solid: bool, f: impl FnOnce(&[u32]) -> X) -> X { let r = self.row(y); if solid { let v: Vec<u32> = r.iter().map(|v| v | 0xff00_0000).collect(); f(&v) } else { f(r) } }
    pub fn paint(&self, r: [i32; 4], p: *mut u8, stride: isize, f: F, solid: bool) {
        for y in r[1]..r[3] {
            let s = &self.row(y)[r[0] as usize..r[2] as usize];
            let o = p.wrapping_offset(y as isize * stride + r[0] as isize * f.size() as isize);
            unsafe { match f {
                F::Rgba8 if !solid => std::ptr::copy_nonoverlapping(s.as_ptr(), o as *mut u32, s.len()),
                F::Rgba8 => for (o, v) in std::slice::from_raw_parts_mut(o as *mut u32, s.len()).iter_mut().zip(s) { *o = v | 0xff00_0000; },
                _ => for (o, v) in std::slice::from_raw_parts_mut(o as *mut u16, s.len()).iter_mut().zip(s) { *o = ((v & 0xf8) << 8 | (v >> 5 & 0x7e0) | (v >> 19 & 0x1f)) as u16; },
            } }
        }
    }
    pub fn whole(&self, solid: bool) -> Vec<u32> { let mut v = vec![0u32; (self.w * self.h) as usize]; self.paint([0, 0, self.w, self.h], v.as_mut_ptr() as *mut u8, self.w as isize * 4, F::Rgba8, solid); v }
    /// Nobody looks at the moment.
    pub fn rest(&self) { if !self.at.replace(std::ptr::null()).is_null() { if let Some(old) = self.g.enter() { let d = card(); d.glBindBuffer(0x88eb, self.buf); d.glUnmapBuffer(0x88eb); d.glBindBuffer(0x88eb, old); } } }
    /// The contexts are about to go: keep the pixels.
    fn fetch(&self) { if self.all.borrow().is_none() { let v = unsafe { std::slice::from_raw_parts(self.px(), (self.w * self.h * 4) as usize) }.to_vec(); self.rest(); *self.all.borrow_mut() = Some(v); } }
}
impl Drop for Shot { fn drop(&mut self) { if self.col != 0 { let s = self.sync.replace(0); if s != 0 && self.g.enter().is_some() { card().glDeleteSync(s); } self.g.spare.borrow_mut().push((self.col, self.w, self.h, self.f)); return; } self.rest(); self.g.pool.borrow_mut().push((self.buf, self.size)); } }
/// What lies above a picture that goes into the window by itself: some lines of the screen as pixels that have alpha, colours multiplied with it.
#[derive(Default)]
pub struct Above { pub id: u64, /* the screen */ pub w: i32, pub h: i32, /* the first of the lines, and the one behind the last */ pub t: i32, pub b: i32, pub px: Vec<u32> }
/// The same as a texture, and the program that draws it
#[derive(Default)]
struct Over { prog: u32, tex: u32, at: i32, id: u64, bad: bool }
impl Over {
    /// Our own context is the current one, and the window is where it draws.
    fn draw(&mut self, d: &Card, a: &Above, w: i32, h: i32) {
        if self.bad { return; }
        if self.prog == 0 {
            let p = d.glCreateProgram();
            for (k, t) in [(0x8b31, "#version 300 es\nuniform vec4 r;out vec2 t;void main(){vec2 p=vec2(gl_VertexID&1,gl_VertexID>>1);t=p;gl_Position=vec4(mix(r.xy,r.zw,p),0.,1.);}"), (0x8b30, "#version 300 es\nprecision mediump float;uniform sampler2D s;in highp vec2 t;out vec4 c;void main(){c=texture(s,t);}")] {
                let (s, q, n) = (d.glCreateShader(k), t.as_ptr() as *const c_char, t.len() as i32);
                d.glShaderSource(s, 1, &q, &n);
                d.glCompileShader(s);
                d.glAttachShader(p, s);
                d.glDeleteShader(s);
            }
            d.glLinkProgram(p);
            let mut ok = 0;
            d.glGetProgramiv(p, 0x8b82, &mut ok);
            if ok == 0 { self.bad = true; return; }
            self.prog = p;
            self.at = d.glGetUniformLocation(p, c"r".as_ptr());
            d.glGenTextures(1, &mut self.tex);
        }
        d.glBindTexture(0x0de1, self.tex);
        if self.id != a.id {
            self.id = a.id;
            for (e, v) in [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812f), (0x2803, 0x812f)] { d.glTexParameteri(0x0de1, e, v); }
            d.glTexImage2D(0x0de1, 0, 0x8058, a.w, a.b - a.t, 0, 0x1908, 0x1401, a.px.as_ptr() as *const u8);
        }
        d.glViewport(0, 0, w, h);
        d.glEnable(0x0be2);
        d.glBlendFunc(1, 0x0303);
        d.glUseProgram(self.prog);
        let y = |l: i32| 1. - 2. * l as f32 / a.h as f32;
        d.glUniform4f(self.at, -1., y(a.t), 1., y(a.b));
        d.glDrawArrays(5, 0, 4);
        d.glDisable(0x0be2);
        d.glBindTexture(0x0de1, 0);
    }
}
/// Is there a window for a picture of this one? Then the pictures come without a copy from the next one on.
pub fn front(s: &Shot) -> bool {
    let d = card();
    if s.g.ours().is_none() { return false; }
    let there = d.drv.window(s.g.own.get().0).is_some();
    // the same context, but not the same window
    d.cur = u64::MAX;
    s.g.direct.set(there || env().3);
    there && s.col != 0
}
/// Put a frame into the window by itself, with what lies above it. False if that cannot be (yet)
pub fn present(s: &Shot, a: &Above) -> bool {
    let d = card();
    d.drv.begin();
    if s.g.ours().is_none() { return false; }
    let Some((w, h)) = d.drv.window(s.g.own.get().0) else { d.cur = u64::MAX; s.g.direct.set(env().3); return false };
    if s.col == 0 || s.open().is_none() { d.cur = u64::MAX; return false; }
    let own = s.g.own.get().0;
    if d.lag.of != own { d.lag.sync = [0; 2]; d.lag.of = own; }
    let [f, last] = d.lag.sync;
    if f != 0 {
        let late = (d.lag.long || d.glClientWaitSync(f, 0, 0) == 0x911b) as u32;
        d.lag.seen += 1;
        d.lag.late += late;
        d.lag.all = (d.lag.all.0 + 1, d.lag.all.1 + late);
        d.glDeleteSync(f);
    }
    d.glBindFramebuffer(0x8ca9, 0);
    d.glBlitFramebuffer(0, 0, s.w, s.h, 0, 0, w, h, 0x4000, if (w, h) == (s.w, s.h) { 0x2600 } else { 0x2601 });
    if a.b > a.t { s.g.over.borrow_mut().draw(d, a, w, h); }
    let look = |x: i32, y: i32| { let d = card(); let mut p = [0u8; 4]; d.glBindFramebuffer(0x8ca8, 0); d.glReadPixels(x, h - 1 - y, 1, 1, 0x1908, 0x1401, p.as_mut_ptr()); u32::from_le_bytes(p) & 0xff_ffff };
    d.lag.sync = [last, d.glFenceSync(0x9117, 0)];
    d.lag.long = card().drv.show(&look);
    d.cur = u64::MAX;
    true
}
pub fn note() -> Option<&'static str> { card().drv.note() }
/// It does not cover the screen now: pixels are needed again.
pub fn mixed(s: &Shot) { s.g.direct.set(env().3); }
/// The frame is finished. `win`: somebody will see it
pub fn swap(c: &mut Context, s: &SurfaceRc, win: bool) -> Shown {
    let (q, s_) = (surf(s), s);
    q.frames += 1;
    let f = zero(c, s);
    let g = c.gpu.as_ref().unwrap();
    let d = card();
    d.now(g.h);
    if !win { d.glFlush(); return Shown::Nothing; }
    if g.g.direct.get() && !q.keep {
        // the picture goes to whoever shows it, the next one is drawn into other memory
        let k = (q.w, q.h, shade(q));
        let old = { let mut l = g.g.spare.borrow_mut(); let n = l.iter().position(|s| (s.1, s.2, s.3) == k).map(|i| l.swap_remove(i).0); for s in l.iter().filter(|s| (s.1, s.2, s.3) != k) { d.glDeleteRenderbuffers(1, &s.0); } l.retain(|s| (s.1, s.2, s.3) == k); n };
        let new = old.unwrap_or_else(|| memory(k.2, k.0, k.1));
        let col = std::mem::replace(&mut q.card.as_mut().unwrap().col, new);
        let sync = d.glFenceSync(0x9117, 0);
        let s = Rc::new(Shot { g: g.g.clone(), col, f: k.2, sync: Cell::new(sync), buf: 0, size: 0, w: q.w, h: q.h, at: Cell::new(std::ptr::null()), all: Default::default() });
        let l = g.g.clone();
        zero(c, s_);
        d.glFlush();
        l.shots.borrow_mut().retain(|s| s.strong_count() > 0);
        l.shots.borrow_mut().push(Rc::downgrade(&s));
        return Shown::Frame(show::Frame::far(s));
    }
    let n = (q.w * q.h * 4) as usize;
    let mut pool = g.g.pool.borrow_mut();
    let (mut buf, mut size) = (0, n);
    if let Some(k) = pool.iter().position(|b| b.1 == n) { (buf, size) = pool.swap_remove(k); } else { for b in pool.drain(..) { d.glDeleteBuffers(1, &b.0); } }
    drop(pool);
    d.plain(true, &c.pack, 0, false);
    if buf == 0 { d.glGenBuffers(1, &mut buf); d.glBindBuffer(0x88eb, buf); d.glBufferData(0x88eb, n as isize, std::ptr::null(), 0x88e1); } else { d.glBindBuffer(0x88eb, buf); }
    let bound = if c.fr == 0 { g.zero[1] } else { c.fr };
    if bound != f { d.glBindFramebuffer(0x8ca8, f); }
    d.glReadPixels(0, 0, q.w, q.h, 0x1908, 0x1401, std::ptr::null_mut());
    if bound != f { d.glBindFramebuffer(0x8ca8, bound); }
    d.glBindBuffer(0x88eb, c.packb);
    d.plain(true, &c.pack, 0, true);
    d.glFlush();
    let s = Rc::new(Shot { g: g.g.clone(), col: 0, f: 0, sync: Cell::new(0), buf, size, w: q.w, h: q.h, at: Cell::new(std::ptr::null()), all: Default::default() });
    let mut l = g.g.shots.borrow_mut();
    l.retain(|s| s.strong_count() > 0);
    l.push(Rc::downgrade(&s));
    Shown::Frame(show::Frame::far(s))
}

// ---- pictures from elsewhere ----
/// A picture for the texture of a video: lines of RGBA, line 0 first
pub fn picture(c: &mut Context, n: u32, w: i32, h: i32, px: &[u8]) {
    let d = card();
    d.now(c.gpu.as_ref().unwrap().h);
    let u = c.unit;
    let old = unit(c, u)[0];
    d.glBindTexture(0x0de1, n);
    d.plain(false, &c.unpack, c.unpackb, false);
    video(c, n);
    d.glTexImage2D(0x0de1, 0, 0x8058, w, h, 0, 0x1908, 0x1401, px.as_ptr());
    d.plain(false, &c.unpack, c.unpackb, true);
    d.glBindTexture(0x0de1, old);
}
/// A texture that is bound is one for videos: it has no smaller levels and does not repeat.
fn video(c: &Context, n: u32) { if c.gpu.as_ref().unwrap().g.ext.borrow_mut().insert(n) { for (e, v) in [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812f), (0x2803, 0x812f)] { card().glTexParameteri(0x0de1, e, v); } } }
/// Pixels of a bitmap: `f` runs with settings that fit them.
pub fn upload(c: &mut Context, f: impl FnOnce(&mut Context)) {
    let d = card();
    d.now(c.gpu.as_ref().unwrap().h);
    let (s, b) = (c.unpack, c.unpackb);
    d.plain(false, &s, b, false);
    d.glPixelStorei(0x0cf5, 1);
    f(c);
    d.glPixelStorei(0x0cf5, 4);
    d.plain(false, &s, b, true);
}
/// The texture that is bound becomes the same as another one (images of EGL).
pub fn same(c: &mut Context, target: u32, n: u32) {
    let (k, u) = ((target == 0x8d65) as usize, c.unit);
    let t = unit(c, u)[k];
    if t == 0 { return; }
    { let g = c.gpu.as_ref().unwrap(); let from = g.g.same.borrow().get(&n).copied().unwrap_or(n); g.g.same.borrow_mut().insert(t, from); }
    let d = card();
    d.now(c.gpu.as_ref().unwrap().h);
    if k == 0 { d.glBindTexture(0x0de1, truth(c, t)); }
}
/// The name of the texture that is bound, one for videos or a plain one
pub fn bound(c: &mut Context, video: bool) -> u32 { let u = c.unit; unit(c, u)[video as usize] }
/// What is bound to a unit
fn unit(c: &mut Context, u: usize) -> &mut [u32; 2] { &mut c.gpu.as_mut().unwrap().tex[u] }
/// The texture of the driver for a name of the application
fn truth(c: &Context, n: u32) -> u32 { let s = c.gpu.as_ref().unwrap().g.same.borrow(); if s.is_empty() { n } else { s.get(&n).copied().unwrap_or(n) } }

// ---- calls ----
/// Hand a call to the driver.
fn pass(c: &mut Context, a: &A) -> u64 {
    let d = card();
    let e = d.f[d.k];
    if e.at == 0 { return c.fail(INVALID_OPERATION); }
    unsafe { raw(&e, a) }
}
pub fn call(c: &mut Context, k: usize, a: &A) -> u64 {
    let d = card();
    d.now(c.gpu.as_ref().unwrap().h);
    let Some(e) = d.f.get(k) else { return 0 };
    d.k = k;
    let w = api::watch();
    if w & 7 != 0 { return told(c, k, a, w); }
    if let Some(f) = e.own { return f(c, a); }
    if e.at == 0 { return c.fail(INVALID_OPERATION); }
    unsafe { raw(e, a) }
}
/// The same with an eye on errors (TINYDROID_GL=errors,calls,shaders)
fn told(c: &mut Context, k: usize, a: &A, w: u32) -> u64 {
    let d = card();
    let e = d.f[k];
    let n = api::fun(k).map_or("?", |f| f.0);
    let r = if let Some(f) = e.own { f(c, a) } else if e.at == 0 { c.fail(INVALID_OPERATION) } else { unsafe { raw(&e, a) } };
    let err = if n == "glGetError" { 0 } else { d.glGetError() };
    if err != 0 { c.fail(err); }
    if w & 2 != 0 || err != 0 { eprintln!("gl: {n}({:x?} {:?}) = {r:x}{}", &a.i[..9], &a.f[..4], if err != 0 { format!(" ERROR {err:x}") } else { String::new() }); }
    let log = |f: &dyn Fn(*mut u8)| { let mut b = vec![0u8; 8192]; f(b.as_mut_ptr()); let n = b.iter().position(|c| *c == 0).unwrap_or(0); String::from_utf8_lossy(&b[..n]).into_owned() };
    if n == "glCompileShader" { let mut ok = 0; d.glGetShaderiv(a.u(0), 0x8b81, &mut ok); if ok == 0 || w & 4 != 0 { eprintln!("gl: shader {}: {}\n{}", a.u(0), log(&|p| d.glGetShaderInfoLog(a.u(0), 8192, std::ptr::null_mut(), p)), source(c, a.u(0))); } }
    if n == "glLinkProgram" { let mut ok = 0; d.glGetProgramiv(a.u(0), 0x8b82, &mut ok); if ok == 0 { eprintln!("gl: program {}: {}", a.u(0), log(&|p| d.glGetProgramInfoLog(a.u(0), 8192, std::ptr::null_mut(), p))); } }
    r
}
fn source(c: &Context, n: u32) -> String { c.gpu.as_ref().unwrap().g.sh.borrow().get(&n).map_or(String::new(), |s| s.0.clone()) }
fn names(p: u64, n: i32) -> Vec<u32> { (0..n.max(0) as usize).map(|k| r32(p, k)).collect() }
/// With the texture of the video where the driver looks for pictures
fn aside(c: &mut Context, f: impl FnOnce(&mut Context) -> u64) -> u64 { let u = c.unit; let [flat, ext] = *unit(c, u); let d = card(); d.glBindTexture(0x0de1, truth(c, ext)); let r = f(c); d.glBindTexture(0x0de1, truth(c, flat)); r }
/// A function whose first argument says which kind of texture is meant
fn kind(c: &mut Context, a: &A) -> u64 {
    if a.u(0) != 0x8d65 { return pass(c, a); }
    let mut b = A { i: a.i, f: a.f };
    b.i[0] = 0x0de1;
    // the shapes of repeating that videos do not have are errors
    aside(c, |c| pass(c, &b))
}
macro_rules! kinds { ($($n:literal),*) => { [$(($n, |c: &mut Context, a: &A| kind(c, a))),*] } }
/// Draw calls: units that the program looks for videos in get them for this moment.
fn drawn(c: &mut Context, a: &A) -> u64 {
    c.draws += 1;
    // to see what everything but drawing takes: TINYDROID_GL=nodraw
    if env().4 { return 0; }
    if !c.gpu.as_ref().unwrap().video { return pass(c, a); }
    let d = card();
    let l: Vec<usize> = c.gpu.as_ref().unwrap().g.pr.borrow().get(&c.prog).map_or(vec![], |l| l.iter().map(|(_, l)| { let mut u = 0; d.glGetUniformiv(c.prog, *l, &mut u); u.clamp(0, MANY as i32 - 1) as usize }).collect());
    for from in [1, 0] {
        if from == 0 { pass(c, a); }
        for u in &l { let n = unit(c, *u)[from]; d.glActiveTexture(0x84c0 + *u as u32); d.glBindTexture(0x0de1, truth(c, n)); }
    }
    d.glActiveTexture(0x84c0 + c.unit as u32);
    0
}
macro_rules! draws { ($($n:literal),*) => { [$(($n, |c: &mut Context, a: &A| drawn(c, a))),*] } }
/// Only for framebuffer objects: "0" is not to be changed.
fn object(c: &mut Context, a: &A) -> u64 { if (if a.u(0) == 0x8ca8 { c.fr } else { c.fd }) == 0 { return c.fail(INVALID_OPERATION); } pass(c, a) }
macro_rules! objects { ($($n:literal),*) => { [$(($n, |c: &mut Context, a: &A| object(c, a))),*] } }

/// Formats as this driver wants them: how it is kept, how it comes, what kind of numbers
fn format(internal: u32, f: u32, t: u32) -> (u32, u32, u32) {
    let d = card();
    if d.es { return (if internal == 0x80e1 && !d.bgra { 0x1908 } else { internal }, f, t); }
    let t = if t == 0x8d61 { 0x140b } else { t };
    let f = match f { 0x8c40 => 0x1907, 0x8c42 => 0x1908, _ => f };
    let i = match (internal, t) {
        (0x80e1 | 0x93a1, _) => 0x8058, (0x8c40, _) => 0x8c41, (0x8c42, _) => 0x8c43,
        // without a size the big one keeps eight bits, whatever comes
        (0x1908, 0x1406) => 0x8814, (0x1907, 0x1406) => 0x8815, (0x1908, 0x140b) => 0x881a, (0x1907, 0x140b) => 0x881b, (0x1903, 0x1406) => 0x822e, (0x1903, 0x140b) => 0x822d, (0x8227, 0x1406) => 0x8230, (0x8227, 0x140b) => 0x822f,
        (0x1909, 0x1406) => 0x8818, (0x1909, 0x140b) => 0x881e, (0x1906, 0x1406) => 0x8816, (0x1906, 0x140b) => 0x881c, (0x190a, 0x1406) => 0x8819, (0x190a, 0x140b) => 0x881f,
        _ => internal,
    };
    (i, f, t)
}
/// ETC1 is the smaller part of ETC2, and every driver has that. ASTC that a card does not know is kept as plain pixels.
fn packed(f: u32) -> u32 { if f == 0x8d64 { return 0x9274; } match astc::shape(f) { Some(s) if !card().astc => if s.2 { 0x8c43 } else { 0x8058 }, _ => f } }
/// Pictures in ASTC for a card without it. Where the arguments are: format, size, how many bytes, and which
fn astc(c: &mut Context, a: &A, part: bool, deep: bool) -> u64 {
    let k = if part { if deep { 8 } else { 6 } } else { 2 };
    let (w, h, d) = match (part, deep) { (false, _) => (a.n(3), a.n(4), if deep { a.n(5) } else { 1 }), (true, false) => (a.n(4), a.n(5), 1), _ => (a.n(5), a.n(6), a.n(7)) };
    let (f, n, p) = (a.u(k), a.n(if part { k + 1 } else if deep { 7 } else { 6 }).max(0) as usize, a.p(if part { k + 2 } else if deep { 8 } else { 7 }));
    if w < 0 || h < 0 || d < 0 { return c.fail(INVALID_VALUE); }
    let (w, h, d, dv) = (w as usize, h as usize, d as usize, card());
    let one = astc::size(f, w, h);
    if n != one * d { return c.fail(INVALID_VALUE); }
    // out of memory, or out of a buffer
    let lent = c.unpackb != 0;
    let src = if lent { dv.glMapBufferRange(0x88ec, p as isize, n as isize, 1) as *const u8 } else { p as usize as *const u8 };
    let mut px = vec![];
    if src as usize >= 4096 && n > 0 { for k in 0..d { px.extend(astc::picture(f, w, h, unsafe { std::slice::from_raw_parts(src.add(k * one), one) }).unwrap_or_default()); } }
    if lent { dv.glUnmapBuffer(0x88ec); }
    let q = if px.is_empty() { std::ptr::null() } else { px.as_ptr() };
    if part && px.is_empty() { return 0; }
    let (t, l, i, w, h, d) = (a.u(0), a.n(1), packed(f) as i32, w as i32, h as i32, d as i32);
    upload(c, |_| match (part, deep) { (false, false) => dv.glTexImage2D(t, l, i, w, h, 0, 0x1908, 0x1401, q), (false, true) => dv.glTexImage3D(t, l, i, w, h, d, 0, 0x1908, 0x1401, q), (true, false) => dv.glTexSubImage2D(t, l, a.n(2), a.n(3), w, h, 0x1908, 0x1401, q), _ => dv.glTexSubImage3D(t, l, a.n(2), a.n(3), a.n(4), w, h, d, 0x1908, 0x1401, q) });
    0
}
fn own_astc(f: u32) -> bool { !card().astc && astc::shape(f).is_some() }
/// A function with formats among its arguments: `i` kept as, `f` comes as, `t` numbers; 99: none
fn formats(c: &mut Context, a: &A, i: usize, f: usize, t: usize) -> u64 {
    let mut b = A { i: a.i, f: a.f };
    let g = |k: usize| if k < 16 { a.u(k) } else { 0 };
    let (x, y, z) = format(g(i), g(f), g(t));
    for (k, v) in [(i, packed(x)), (f, y), (t, z)] { if k < 16 { b.i[k] = v as u64; } }
    kind(c, &b)
}
/// Pictures with a table of colours are unpacked here.
fn palette(c: &mut Context, a: &A) -> u64 {
    let k = a.u(2) - 0x8b90;
    let (four, (z, f, t)) = (k < 5, [(3usize, 0x1907u32, 0x1401u32), (4, 0x1908, 0x1401), (2, 0x1907, 0x8363), (2, 0x1908, 0x8033), (2, 0x1908, 0x8034)][(k % 5) as usize]);
    if a.p(7) < 4096 || !(-12..=0).contains(&a.n(1)) || !(0..=MAX as i32).contains(&a.n(3)) || !(0..=MAX as i32).contains(&a.n(4)) { return c.fail(INVALID_VALUE); }
    let d = unsafe { std::slice::from_raw_parts(a.p(7) as usize as *const u8, a.n(6).max(0) as usize) };
    let mut at = if four { 16 } else { 256 } * z;
    for i in 0..=(-a.n(1)).max(0) as usize {
        let (w, h) = ((a.u(3) as usize >> i).max(1), (a.u(4) as usize >> i).max(1));
        let n = w * h;
        let mut px = Vec::with_capacity(n * z);
        for j in 0..n { let Some(b) = d.get(at + if four { j / 2 } else { j }) else { return c.fail(INVALID_VALUE) }; let v = if !four { *b } else if j & 1 == 0 { b >> 4 } else { b & 15 } as usize; px.extend_from_slice(&d[v as usize * z..(v as usize + 1) * z]); }
        at += if four { n.div_ceil(2) } else { n };
        upload(c, |_| card().glTexImage2D(0x0de1, i as i32, f as i32, w as i32, h as i32, 0, f, t, px.as_ptr()));
    }
    0
}
/// Shaders that look at videos look at ordinary textures instead; the big OpenGL wants to be told that this is OpenGL ES.
fn translate(s: &str, es: bool) -> Option<(String, Vec<String>)> {
    let ext = s.contains("samplerExternalOES");
    if !ext && (es || s.contains("#version")) { return None; }
    let mut o = String::with_capacity(s.len() + 16);
    if !es && !s.contains("#version") { o.push_str("#version 100\n#line 0\n"); }
    for l in s.lines() { if !(l.trim_start().starts_with('#') && l.contains("GL_OES_EGL_image_external")) { o.push_str(l); } o.push('\n'); }
    let mut names = vec![];
    let word = |c: char| c.is_alphanumeric() || c == '_';
    for p in s.split("uniform").skip(1) {
        let d = p.split(';').next().unwrap_or("");
        let Some((_, l)) = d.split_once("samplerExternalOES") else { continue };
        for n in l.split(',') { let n: String = n.trim_start().chars().take_while(|c| word(*c)).collect(); if !n.is_empty() { names.push(n); } }
    }
    Some((o.replace("samplerExternalOES", "sampler2D"), names))
}
/// Questions about numbers: `how` they are to be written down
fn ask(c: &mut Context, a: &A, how: u8) -> u64 {
    let d = card();
    let v: Vec<i64> = match a.u(0) {
        0x8ca6 => vec![c.fd as i64], 0x8caa => vec![c.fr as i64], 0x8069 | 0x8d67 => { let u = c.unit; vec![unit(c, u)[(a.u(0) == 0x8d67) as usize] as i64] }
        0x821b => vec![d.ver.0 as i64], 0x821c => vec![d.ver.1 as i64], 0x821d => vec![d.exts.split(' ').count() as i64], 0x86a2 => vec![d.packed.len() as i64], 0x86a3 => d.packed.iter().map(|v| *v as i64).collect(),
        // programs that somebody kept would not fit the next driver
        0x87fe | 0x8df9 => vec![0], 0x87ff | 0x8df8 => vec![], 0x8dfa => vec![1], 0x0c02 if c.fr == 0 => vec![0x405], 0x8825 if c.fd == 0 => vec![0x405],
        _ => return pass(c, a),
    };
    for (k, v) in v.into_iter().enumerate() { match how { b'z' => if a.p(1) >= 4096 { unsafe { *(a.p(1) as usize as *mut u8).add(k) = (v != 0) as u8; } }, b'f' => w32(a.p(1), k, (v as f32).to_bits()), b'l' => { w32(a.p(1), k * 2, v as u32); w32(a.p(1), k * 2 + 1, (v >> 32) as u32); } _ => w32(a.p(1), k, v as u32) } }
    0
}
fn string(c: &mut Context, e: u32) -> u64 {
    let d = card();
    let s = |e: u32| unsafe { CStr::from_ptr(d.glGetString(e)) }.to_string_lossy().into_owned();
    let t = match e {
        0x1f00 | 0x1f01 => s(e), 0x1f02 => { let v = s(e); format!("OpenGL ES {}.{} {}", d.ver.0, d.ver.1, v.strip_prefix("OpenGL ES ").and_then(|v| v.split_once(' ')).map_or(&v[..], |v| v.1)) }
        0x8b8c => format!("OpenGL ES GLSL ES {}.{}0", d.ver.0, d.ver.1), 0x1f03 => d.exts.clone(),
        e if e >> 16 == 1 => match d.exts.split(' ').nth(e as usize & 0xffff) { Some(s) => s.into(), None => return c.fail(INVALID_VALUE) },
        _ => return c.fail(INVALID_ENUM),
    };
    constant(c, e, t)
}
/// Names of the parts of a window, as framebuffer objects call them
fn part(e: u32) -> u32 { match e { 0x1800 | 0x0405 | 0x0404 => 0x8ce0, 0x1801 => 0x8d00, 0x1802 => 0x8d20, _ => e } }
fn lose(c: &mut Context, a: &A) -> u64 {
    if (if a.u(0) == 0x8ca8 { c.fr } else { c.fd }) != 0 { return pass(c, a); }
    let l: Vec<u32> = names(a.p(2), a.n(1)).into_iter().map(part).collect();
    let mut b = A { i: a.i, f: a.f };
    b.i[2] = l.as_ptr() as usize as u64;
    pass(c, &b)
}
type Named = (&'static str, api::Fun);
static KINDS: &[Named] = &kinds!["glTexParameterf", "glTexParameteri", "glTexParameterfv", "glTexParameteriv", "glGetTexParameteriv", "glGetTexParameterfv", "glGenerateMipmap", "glGetTexLevelParameteriv", "glGetTexLevelParameterfv", "glCopyTexSubImage2D"];
static DRAWS_: &[Named] = &draws!["glDrawArrays", "glDrawElements", "glDrawRangeElements", "glDrawArraysInstanced", "glDrawElementsInstanced", "glDrawElementsBaseVertex", "glDrawRangeElementsBaseVertex", "glDrawElementsInstancedBaseVertex", "glMultiDrawArraysEXT", "glMultiDrawElementsEXT", "glDrawArraysIndirect", "glDrawElementsIndirect"];
static OBJECTS: &[Named] = &objects!["glFramebufferTexture2D", "glFramebufferTexture2DMultisampleEXT", "glFramebufferTextureLayer", "glFramebufferRenderbuffer", "glFramebufferTexture", "glFramebufferParameteri"];
static OWN: &[Named] = &[
    ("glGetError", |c, _| { let e = std::mem::take(&mut c.err); if e != 0 { e as u64 } else { card().glGetError() as u64 } }),
    ("glGetString", |c, a| string(c, a.u(0))), ("glGetStringi", |c, a| if a.u(0) == 0x1f03 { string(c, 1 << 16 | a.u(1)) } else { c.fail(INVALID_ENUM) }),
    ("glGetIntegerv", |c, a| ask(c, a, b'i')), ("glGetFloatv", |c, a| ask(c, a, b'f')), ("glGetBooleanv", |c, a| ask(c, a, b'z')), ("glGetInteger64v", |c, a| ask(c, a, b'l')),
    ("glPixelStorei", |c, a| { let v = a.n(1).max(0) as usize; match a.u(0) { 0x0d05 => c.pack.align = v, 0x0cf5 => c.unpack.align = v, 0x0cf2 => c.unpack.row = v, 0x806e => c.unpack.rows = v, 0x0cf4 => c.unpack.skip[0] = v, 0x0cf3 => c.unpack.skip[1] = v, 0x806d => c.unpack.skip[2] = v, 0x0d02 => c.pack.row = v, 0x0d04 => c.pack.skip[0] = v, 0x0d03 => c.pack.skip[1] = v, _ => {} } pass(c, a) }),
    ("glBindBuffer", |c, a| { match a.u(0) { 0x88eb => { c.packb = a.u(1); c.gpu.as_ref().unwrap().packb.set(a.u(1)); } 0x88ec => c.unpackb = a.u(1), _ => {} } pass(c, a) }),
    ("glDeleteBuffers", |c, a| { for n in names(a.p(1), a.n(0)) { if n != 0 && n == c.packb { c.packb = 0; c.gpu.as_ref().unwrap().packb.set(0); } if n == c.unpackb { c.unpackb = 0; } } pass(c, a) }),
    ("glMapBufferOES", |c, a| { let d = card(); let mut n = 0; d.glGetBufferParameteriv(a.u(0), 0x8764, &mut n); d.glMapBufferRange(a.u(0), 0, n as isize, 2) as usize as u64 }),
    ("glActiveTexture", |c, a| { let k = a.u(0).wrapping_sub(0x84c0) as usize; if k >= MANY { return c.fail(INVALID_ENUM); } c.unit = k; pass(c, a) }),
    ("glBindTexture", |c, a| {
        let (t, n, u) = (a.u(0), a.u(1), c.unit);
        let d = card();
        match t {
            0x0de1 => { unit(c, u)[0] = n; d.glBindTexture(t, truth(c, n)); }
            // it stays out of the way until somebody draws
            0x8d65 => { unit(c, u)[1] = n; if n != 0 && !c.gpu.as_ref().unwrap().g.ext.borrow().contains(&n) { aside(c, |c| { video(c, n); 0 }); } }
            _ => d.glBindTexture(t, truth(c, n)),
        }
        0
    }),
    ("glDeleteTextures", |c, a| { for n in names(a.p(1), a.n(0)) { if n == 0 { continue; } let g = c.gpu.as_mut().unwrap(); g.g.ext.borrow_mut().remove(&n); g.g.same.borrow_mut().remove(&n); for t in g.tex.iter_mut().flatten() { if *t == n { *t = 0; } } } pass(c, a) }),
    ("glTexImage2D", |c, a| formats(c, a, 2, 6, 7)), ("glTexImage3D", |c, a| formats(c, a, 2, 7, 8)), ("glTexSubImage2D", |c, a| formats(c, a, 99, 6, 7)), ("glTexStorage2D", |c, a| formats(c, a, 2, 99, 99)), ("glTexStorage3D", |c, a| formats(c, a, 2, 99, 99)), ("glCopyTexImage2D", |c, a| formats(c, a, 2, 99, 99)),
    ("glCompressedTexImage2D", |c, a| if own_astc(a.u(2)) { astc(c, a, false, false) } else if (0x8b90..=0x8b99).contains(&a.u(2)) && c.unpackb == 0 { palette(c, a) } else { formats(c, a, 2, 99, 99) }), ("glCompressedTexImage3D", |c, a| if own_astc(a.u(2)) { astc(c, a, false, true) } else { formats(c, a, 2, 99, 99) }), ("glCompressedTexSubImage2D", |c, a| if own_astc(a.u(6)) { astc(c, a, true, false) } else { formats(c, a, 6, 99, 99) }), ("glCompressedTexSubImage3D", |c, a| if own_astc(a.u(8)) { astc(c, a, true, true) } else { pass(c, a) }),
    ("glBindFramebuffer", |c, a| { let n = a.u(1); if a.u(0) != 0x8ca8 { c.fd = n; } if a.u(0) != 0x8ca9 { c.fr = n; } let z = c.gpu.as_ref().unwrap().zero; let d = card(); if n != 0 || z[0] == z[1] { d.glBindFramebuffer(a.u(0), if n == 0 { z[0] } else { n }); } else { real(c); } 0 }),
    ("glDeleteFramebuffers", |c, a| { let mut hit = false; for n in names(a.p(1), a.n(0)) { if n == 0 { continue; } if c.fd == n { c.fd = 0; hit = true; } if c.fr == n { c.fr = 0; hit = true; } } pass(c, a); if hit { real(c); } 0 }),
    ("glCheckFramebufferStatus", |c, a| { let n = if a.u(0) == 0x8ca8 { c.fr } else { c.fd }; if n == 0 { return if c.draw.is_some() { 0x8cd5 } else { 0x8219 }; } pass(c, a) }),
    ("glGetFramebufferAttachmentParameteriv", |c, a| { let n = if a.u(0) == 0x8ca8 { c.fr } else { c.fd }; if n != 0 { return pass(c, a); } let Some(s) = c.draw.as_ref().map(surf) else { return c.fail(INVALID_OPERATION) }; let (z, st) = (a.u(1) == 0x1801, a.u(1) == 0x1802); w32(a.p(3), 0, match a.u(2) { 0x8cd0 => 0x8218, 0x8212..=0x8214 => if z || st { 0 } else { 8 }, 0x8215 => if !z && !st && s.f.alpha() { 8 } else { 0 }, 0x8216 => if z && s.z { 24 } else { 0 }, 0x8217 => if st && s.st { 8 } else { 0 }, 0x8210 => 0x2601, 0x8211 => 0x8c17, _ => 0 }); 0 }),
    ("glDrawBuffers", |c, a| { if c.fd != 0 { return pass(c, a); } let l: Vec<u32> = names(a.p(1), a.n(0)).into_iter().map(part).collect(); card().glDrawBuffers(l.len() as i32, l.as_ptr()); 0 }), ("glReadBuffer", |c, a| { card().glReadBuffer(if c.fr == 0 { part(a.u(0)) } else { a.u(0) }); 0 }),
    ("glInvalidateFramebuffer", |c, a| lose(c, a)), ("glInvalidateSubFramebuffer", |c, a| lose(c, a)),
    ("glShaderSource", |c, a| {
        let (p, l) = (a.p(2), a.p(3));
        let mut s = vec![];
        for k in 0..a.n(1).max(0) as usize { let q = r32(p, k * 2) as u64 | (r32(p, k * 2 + 1) as u64) << 32; let n = if l >= 4096 { r32(l, k) as i32 } else { -1 }; if q >= 4096 { s.extend_from_slice(unsafe { if n >= 0 { std::slice::from_raw_parts(q as usize as *const u8, n as usize) } else { CStr::from_ptr(q as usize as *const _).to_bytes() } }); } }
        let g = c.gpu.as_ref().unwrap();
        let s = String::from_utf8_lossy(&s).replace('\0', " ");
        let new = translate(&s, card().es);
        let t = new.as_ref().map_or(&s, |n| &n.0);
        let (q, n) = (t.as_ptr() as *const c_char, t.len() as i32);
        card().glShaderSource(a.u(0), 1, &q, &n);
        // for whoever asks for it again
        if new.is_some() || api::watch() & 7 != 0 { g.g.sh.borrow_mut().insert(a.u(0), (s, new.map_or(vec![], |n| n.1))); } else { g.g.sh.borrow_mut().remove(&a.u(0)); }
        0
    }),
    ("glGetShaderSource", |c, a| { let s = source(c, a.u(0)); if s.is_empty() { return pass(c, a); } api::give(&s, a.n(1), a.p(2), a.p(3)); 0 }),
    ("glGetShaderiv", |c, a| { let r = pass(c, a); if a.u(1) == 0x8b88 { let s = source(c, a.u(0)); if !s.is_empty() { w32(a.p(2), 0, s.len() as u32 + 1); } } r }),
    ("glLinkProgram", |c, a| {
        let (d, p) = (card(), a.u(0));
        let (mut n, mut l, mut ok) = (0, [0u32; 8], 0);
        d.glGetAttachedShaders(p, 8, &mut n, l.as_mut_ptr());
        d.glLinkProgram(p);
        let g = c.gpu.as_mut().unwrap();
        let names: Vec<String> = { let s = g.g.sh.borrow(); l[..n.clamp(0, 8) as usize].iter().filter_map(|x| s.get(x)).flat_map(|s| s.1.clone()).collect() };
        let mut pr = g.g.pr.borrow_mut();
        pr.remove(&p);
        if !names.is_empty() { d.glGetProgramiv(p, 0x8b82, &mut ok); }
        if ok != 0 {
            let l: Vec<(String, i32)> = names.into_iter().filter_map(|n| { let l = d.glGetUniformLocation(p, CString::new(&n[..]).ok()?.as_ptr()); (l >= 0).then_some((n, l)) }).collect();
            if !l.is_empty() { pr.insert(p, l); }
        }
        if c.prog == p { g.video = pr.contains_key(&p); }
        0
    }),
    ("glUseProgram", |c, a| { let r = pass(c, a); c.prog = a.u(0); let g = c.gpu.as_mut().unwrap(); g.video = g.g.pr.borrow().contains_key(&a.u(0)); r }),
    ("glDeleteProgram", |c, a| { let r = pass(c, a); if a.u(0) != c.prog { c.gpu.as_ref().unwrap().g.pr.borrow_mut().remove(&a.u(0)); } r }),
    ("glDeleteShader", |c, a| pass(c, a)),
    ("glGetActiveUniform", |c, a| { let r = pass(c, a); if let Some(l) = c.gpu.as_ref().unwrap().g.pr.borrow().get(&a.u(0)) { if a.p(6) >= 4096 && a.n(2) > 0 { let n = unsafe { CStr::from_ptr(a.p(6) as usize as *const c_char) }.to_string_lossy(); if l.iter().any(|l| l.0 == n) { w32(a.p(5), 0, 0x8d66); } } } r }),
    ("glGetProgramiv", |c, a| { if matches!(a.u(1), 0x8741) { w32(a.p(2), 0, 0); return 0; } pass(c, a) }), ("glGetProgramBinary", |c, _| c.fail(INVALID_OPERATION)), ("glShaderBinary", |c, _| c.fail(INVALID_ENUM)), ("glProgramParameteri", |c, a| if a.u(1) == 0x8257 { 0 } else { pass(c, a) }),
    ("glGetFixedv", |c, _| c.fail(INVALID_ENUM)), ("glClear", |c, a| pass(c, a)), ("glMaxShaderCompilerThreadsKHR", |_, _| 0),
];
