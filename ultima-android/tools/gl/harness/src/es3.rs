//! What only OpenGL ES 3 has: formats, layers, several targets, copies between framebuffers, feedback.
use crate::both::Gl;
use crate::{ppm, Rng};

const N: i32 = 64;
const V: &str = "#version 300 es\nin vec2 a_pos; out vec2 v; void main() { v = a_pos * .5 + .5; gl_Position = vec4(a_pos, 0., 1.); }";
const Q: [f32; 8] = [-1., -1., 1., -1., -1., 1., 1., 1.];
fn quad(g: &mut Gl) { g.i("glBindBuffer", &[0x8892, 0]); g.i("glEnableVertexAttribArray", &[0]); g.i("glVertexAttribPointer", &[0, 2, 0x1406, 0, 0, Q.as_ptr() as i64]); g.i("glDrawArrays", &[5, 0, 4]); }
fn prog(g: &mut Gl, f: &str) -> i64 { let p = g.program(V, &format!("#version 300 es\nprecision highp float; precision highp int; precision highp sampler3D; precision highp sampler2DArray; precision highp usampler2D; precision highp isampler2D; precision highp sampler2DShadow; in vec2 v; {f}")).unwrap_or_else(|e| panic!("{}: {e}", g.name())); g.i("glUseProgram", &[p]); p }
fn tex(g: &mut Gl, kind: i64, filter: i64) -> i64 { let t = g.gen("glGenTextures"); g.i("glBindTexture", &[kind, t]); for (k, v) in [(0x2801, filter), (0x2800, filter), (0x2802, 0x812f), (0x2803, 0x812f)] { g.i("glTexParameteri", &[kind, k, v]); } t }
fn show(g: &mut Gl) { prog(g, "uniform sampler2D s; out vec4 o; void main() { o = texture(s, v); }"); quad(g); }

/// Blocks at random, as every compressed format
fn packed(g: &mut Gl, r: &mut Rng, f: i64, big: bool) {
    let n = if big { 16 } else { 8 };
    let d: Vec<u8> = (0..16 * 16 * n).map(|_| r.next() as u8).collect();
    tex(g, 0x0de1, 0x2600);
    g.i("glCompressedTexImage2D", &[0x0de1, 0, f, 64, 64, 0, d.len() as i64, d.as_ptr() as i64]);
    show(g);
}
/// Numbers at random in one of the formats, stretched a little
fn plain(g: &mut Gl, r: &mut Rng, inner: i64, f: i64, ty: i64, size: usize, filter: i64) {
    let d: Vec<u8> = match ty {
        0x1406 => (0..16 * 16 * size / 4).flat_map(|_| r.f(-0.3, 1.4).to_le_bytes()).collect(),
        0x140b => (0..16 * 16 * size / 2).flat_map(|_| ((r.next() % 0x3c00) as u16).to_le_bytes()).collect(),
        _ => (0..16 * 16 * size).map(|_| r.next() as u8).collect(),
    };
    tex(g, 0x0de1, filter);
    g.i("glPixelStorei", &[0x0cf5, 1]);
    g.i("glTexImage2D", &[0x0de1, 0, inner, 16, 16, 0, f, ty, d.as_ptr() as i64]);
    g.i("glPixelStorei", &[0x0cf5, 4]);
    show(g);
}
fn target(g: &mut Gl, inner: i64, f: i64, ty: i64) -> (i64, i64) { let t = tex(g, 0x0de1, 0x2600); g.i("glTexImage2D", &[0x0de1, 0, inner, N as i64, N as i64, 0, f, ty, 0]); let b = g.gen("glGenFramebuffers"); g.i("glBindFramebuffer", &[0x8d40, b]); g.i("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t, 0]); (b, t) }
fn back(g: &mut Gl) { g.i("glBindFramebuffer", &[0x8d40, 0]); }
const SMOOTH: &str = "out vec4 o; void main() { o = vec4(v, .3 + .5 * v.x * v.y, .4 + .6 * v.y); }";

type S = (String, Box<dyn Fn(&mut Gl, &mut Rng)>);
fn list() -> Vec<S> {
    let mut l: Vec<S> = vec![];
    macro_rules! s { ($n:expr, $f:expr) => { l.push(($n.into(), Box::new($f))) } }
    for (n, f, big) in [("etc2 rgb", 0x9274, false), ("etc2 srgb", 0x9275, false), ("etc2 a1", 0x9276, false), ("etc2 srgb a1", 0x9277, false), ("etc2 rgba", 0x9278, true), ("etc2 srgb rgba", 0x9279, true), ("eac r", 0x9270, false), ("eac r signed", 0x9271, false), ("eac rg", 0x9272, true), ("eac rg signed", 0x9273, true)] { s!(n, move |g, r| packed(g, r, f, big)); }
    // Godot keeps its picture on the last of them
    if std::env::var("WAY").is_ok_and(|v| v == "card") { s!("unit 63", |g, r| { g.i("glActiveTexture", &[0x84ff]); let d: Vec<u8> = (0..256).map(|_| r.next() as u8).collect(); tex(g, 0x0de1, 0x2600); g.i("glTexImage2D", &[0x0de1, 0, 0x1908, 8, 8, 0, 0x1908, 0x1401, d.as_ptr() as i64]); let p = prog(g, "uniform sampler2D s; out vec4 o; void main() { o = texture(s, v); }"); let l = g.loc(p, "s"); g.i("glUniform1i", &[l, 63]); quad(g); g.i("glActiveTexture", &[0x84c0]); }); }
    // cards without ASTC get what we have unpacked: WAY=card TINYDROID_GL=noastc
    if std::env::var("WAY").is_ok_and(|v| v == "card") { for k in 0..56u32 { let f = 0x93b0 + k % 14 + k / 14 % 2 * 32; let (w, h, s) = gl::astc::shape(f).unwrap(); s!(format!("astc {w}x{h}{} {}", if s { " srgb" } else { "" }, k / 28), move |g, r| { for _ in 0..k { r.next(); } let mut d = vec![]; let mut px = [[0u8; 4]; 144]; while d.len() < gl::astc::size(f, 64, 64) { let b: [u8; 16] = std::array::from_fn(|_| (r.next() >> 9) as u8); gl::astc::block(&b, w, h, s, &mut px); if px[..w * h] != vec![[255, 0, 255, 255]; w * h][..] || r.next() % 16 == 0 { d.extend(b); } } tex(g, 0x0de1, 0x2600); g.i("glCompressedTexImage2D", &[0x0de1, 0, f as i64, 64, 64, 0, d.len() as i64, d.as_ptr() as i64]); show(g); }); } }
    for (n, i, f, t, z) in [("r8", 0x8229, 0x1903, 0x1401, 1), ("rg8", 0x822b, 0x8227, 0x1401, 2), ("rgb8", 0x8051, 0x1907, 0x1401, 3), ("rgba8", 0x8058, 0x1908, 0x1401, 4), ("srgb8", 0x8c41, 0x1907, 0x1401, 3), ("srgb8a8", 0x8c43, 0x1908, 0x1401, 4), ("rgb565", 0x8d62, 0x1907, 0x8363, 2), ("rgba4", 0x8056, 0x1908, 0x8033, 2), ("rgb5a1", 0x8057, 0x1908, 0x8034, 2),
        ("rgb10a2", 0x8059, 0x1908, 0x8368, 4), ("r11g11b10", 0x8c3a, 0x1907, 0x8c3b, 4), ("rgb9e5", 0x8c3d, 0x1907, 0x8c3e, 4), ("r16f", 0x822d, 0x1903, 0x140b, 2), ("rg16f", 0x822f, 0x8227, 0x140b, 4), ("rgba16f", 0x881a, 0x1908, 0x140b, 8), ("rgba16f from floats", 0x881a, 0x1908, 0x1406, 16), ("r8 signed", 0x8f94, 0x1903, 0x1400, 1), ("rgba8 signed", 0x8f97, 0x1908, 0x1400, 4), ("l8", 0x1909, 0x1909, 0x1401, 1), ("la8", 0x190a, 0x190a, 0x1401, 2), ("a8", 0x1906, 0x1906, 0x1401, 1)] {
        s!(format!("{n} nearest"), move |g, r| plain(g, r, i, f, t, z, 0x2600));
        s!(format!("{n} linear"), move |g, r| plain(g, r, i, f, t, z, 0x2601));
    }
    for (n, i, z, c) in [("r32f", 0x822e, 4, 0x1903), ("rgba32f", 0x8814, 16, 0x1908)] { s!(n, move |g, r| plain(g, r, i, c, 0x1406, z, 0x2600)); }
    s!("srgb target", |g, _| { let (_, _) = target(g, 0x8c43, 0x1908, 0x1401); prog(g, SMOOTH); g.i("glEnable", &[0x0be2]); g.i("glBlendFunc", &[0x302, 0x303]); g.f("glClearColor", &[], &[0.2, 0.7, 0.4, 1.]); g.i("glClear", &[0x4000]); quad(g); g.i("glDisable", &[0x0be2]); back(g); g.i("glDisable", &[0x0be2]); show(g); });
    s!("float target", |g, _| { let (_, _) = target(g, 0x881a, 0x1908, 0x140b); prog(g, "out vec4 o; void main() { o = vec4(v * 3. - 1., 1.7, 1.); }"); quad(g); back(g); prog(g, "uniform sampler2D s; out vec4 o; void main() { vec4 t = texture(s, v); o = vec4(t.rg * .3 + .3, t.b * .5, 1.); }"); quad(g); });
    s!("3d", |g, r| { let d: Vec<u8> = (0..8 * 8 * 8 * 4).map(|_| r.next() as u8).collect(); tex(g, 0x806f, 0x2601); g.i("glTexParameteri", &[0x806f, 0x8072, 0x2901]); g.i("glTexImage3D", &[0x806f, 0, 0x8058, 8, 8, 8, 0, 0x1908, 0x1401, d.as_ptr() as i64]); prog(g, "uniform sampler3D s; out vec4 o; void main() { o = texture(s, vec3(v, v.x * 1.7)); }"); quad(g); });
    s!("layers", |g, r| { let d: Vec<u8> = (0..8 * 8 * 5 * 4).map(|_| r.next() as u8).collect(); tex(g, 0x8c1a, 0x2601); g.i("glTexImage3D", &[0x8c1a, 0, 0x8058, 8, 8, 5, 0, 0x1908, 0x1401, d.as_ptr() as i64]); prog(g, "uniform sampler2DArray s; out vec4 o; void main() { o = texture(s, vec3(v, v.x * 6. - 1.)) * .5 + texelFetch(s, ivec3(ivec2(v * 7.9), 3), 0) * .5; }"); quad(g); });
    s!("integers", |g, r| { let d: Vec<i32> = (0..64).map(|_| (r.next() % 1000) as i32 - 500).collect(); tex(g, 0x0de1, 0x2600); g.i("glTexImage2D", &[0x0de1, 0, 0x8d82, 4, 4, 0, 0x8d99, 0x1404, d.as_ptr() as i64]); prog(g, "uniform isampler2D s; out vec4 o; void main() { ivec4 t = texture(s, v); o = vec4(t & 255) / 255.; }"); quad(g); });
    s!("integer target", |g, _| { let t = tex(g, 0x0de1, 0x2600); g.i("glTexImage2D", &[0x0de1, 0, 0x8d7c, 64, 64, 0, 0x8d99, 0x1401, 0]); let b = g.gen("glGenFramebuffers"); g.i("glBindFramebuffer", &[0x8d40, b]); g.i("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t, 0]); prog(g, "out uvec4 o; void main() { o = uvec4(gl_FragCoord.xy, 77, 200); }"); quad(g); back(g); prog(g, "uniform usampler2D s; out vec4 o; void main() { o = vec4(texture(s, v)) / 255.; }"); quad(g); });
    s!("two targets", |g, _| {
        let (a, b) = (tex(g, 0x0de1, 0x2600), tex(g, 0x0de1, 0x2600));
        for t in [a, b] { g.i("glBindTexture", &[0x0de1, t]); g.i("glTexImage2D", &[0x0de1, 0, 0x8058, 64, 64, 0, 0x1908, 0x1401, 0]); }
        let f = g.gen("glGenFramebuffers"); g.i("glBindFramebuffer", &[0x8d40, f]);
        for (k, t) in [a, b].iter().enumerate() { g.i("glFramebufferTexture2D", &[0x8d40, 0x8ce0 + k as i64, 0x0de1, *t, 0]); }
        let d = [0x8ce0u32, 0x8ce1]; g.i("glDrawBuffers", &[2, d.as_ptr() as i64]);
        let c = [0.9f32, 0.1, 0.2, 1.]; g.i("glClearBufferfv", &[0x1800, 1, c.as_ptr() as i64]);
        prog(g, "layout(location = 0) out vec4 o; layout(location = 1) out vec4 q; void main() { if (v.x + v.y > 1.5) discard; o = vec4(v, 0., 1.); q = vec4(0., v.yx, 1.); }"); quad(g); back(g);
        let p = prog(g, "uniform sampler2D s, t; out vec4 o; void main() { o = v.x < .5 ? texture(s, v) : texture(t, v); }");
        let l = g.loc(p, "t"); g.i("glUniform1i", &[l, 1]); g.i("glActiveTexture", &[0x84c0]); g.i("glBindTexture", &[0x0de1, a]); g.i("glActiveTexture", &[0x84c1]); g.i("glBindTexture", &[0x0de1, b]); g.i("glActiveTexture", &[0x84c0]); quad(g);
    });
    for (n, f) in [("blit nearest", 0x2600), ("blit linear", 0x2601)] { s!(n, move |g, _| { let (b, _) = target(g, 0x8058, 0x1908, 0x1401); prog(g, SMOOTH); quad(g); back(g); g.f("glClearColor", &[], &[0., 0., 0., 1.]); g.i("glClear", &[0x4000]); g.i("glBindFramebuffer", &[0x8ca8, b]); g.i("glBlitFramebuffer", &[3, 5, 50, 60, 60, 2, 7, 43, 0x4000, f]); back(g); }); }
    s!("shadow", |g, _| {
        let t = tex(g, 0x0de1, 0x2601); g.i("glTexImage2D", &[0x0de1, 0, 0x81a6, 64, 64, 0, 0x1902, 0x1405, 0]); g.i("glTexParameteri", &[0x0de1, 0x884d, 0x203]); g.i("glTexParameteri", &[0x0de1, 0x884c, 0x884e]);
        let b = g.gen("glGenFramebuffers"); g.i("glBindFramebuffer", &[0x8d40, b]); g.i("glFramebufferTexture2D", &[0x8d40, 0x8d00, 0x0de1, t, 0]); let d = [0u32]; g.i("glDrawBuffers", &[1, d.as_ptr() as i64]); g.i("glClear", &[0x100]); g.i("glEnable", &[0x0b71]);
        prog(g, "out vec4 o; void main() { gl_FragDepth = v.x * .5 + v.y * .4; o = vec4(1.); }"); quad(g); g.i("glDisable", &[0x0b71]); back(g);
        prog(g, "uniform sampler2DShadow s; out vec4 o; void main() { o = vec4(texture(s, vec3(v, .45)), textureLod(s, vec3(v.yx, .3), 0.), 0., 1.); }"); quad(g);
    });
    s!("sampler", |g, r| { let d: Vec<u8> = (0..256).map(|_| r.next() as u8).collect(); tex(g, 0x0de1, 0x2600); g.i("glTexImage2D", &[0x0de1, 0, 0x1908, 8, 8, 0, 0x1908, 0x1401, d.as_ptr() as i64]); let s = g.gen("glGenSamplers"); for (k, v) in [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x8370), (0x2803, 0x2901)] { g.i("glSamplerParameteri", &[s, k, v]); } g.i("glBindSampler", &[0, s]); prog(g, "uniform sampler2D s; out vec4 o; void main() { o = texture(s, v * 3. - 1.); }"); quad(g); g.i("glBindSampler", &[0, 0]); });
    s!("swizzle", |g, r| { let d: Vec<u8> = (0..256).map(|_| r.next() as u8).collect(); tex(g, 0x0de1, 0x2601); g.i("glTexImage2D", &[0x0de1, 0, 0x1908, 8, 8, 0, 0x1908, 0x1401, d.as_ptr() as i64]); for (k, v) in [(0x8e42, 0x1905), (0x8e43, 0x1906), (0x8e44, 1), (0x8e45, 0x1903)] { g.i("glTexParameteri", &[0x0de1, k, v]); } show(g); });
    s!("feedback", |g, _| {
        let vs = g.shader(0x8b31, "#version 300 es\nin vec2 a_pos; out vec2 w; void main() { w = a_pos.yx * .5 + .1; gl_Position = vec4(0.); gl_PointSize = 1.; }").unwrap();
        let fs = g.shader(0x8b30, "#version 300 es\nprecision highp float; out vec4 o; void main() { o = vec4(1.); }").unwrap();
        let p = g.i("glCreateProgram", &[]) as u32 as i64; for s in [vs, fs] { g.i("glAttachShader", &[p, s]); } g.i("glBindAttribLocation", &[p, 0, c"a_pos".as_ptr() as i64]);
        let n = [c"w".as_ptr()]; g.i("glTransformFeedbackVaryings", &[p, 1, n.as_ptr() as i64, 0x8c8c]); g.i("glLinkProgram", &[p]); g.i("glUseProgram", &[p]);
        let b = g.gen("glGenBuffers"); g.i("glBindBufferBase", &[0x8c8e, 0, b]); g.i("glBufferData", &[0x8c8e, 32, 0, 0x88e8]);
        g.i("glEnable", &[0x8c89]); g.i("glBindBuffer", &[0x8892, 0]); g.i("glEnableVertexAttribArray", &[0]); g.i("glVertexAttribPointer", &[0, 2, 0x1406, 0, 0, Q.as_ptr() as i64]);
        g.i("glBeginTransformFeedback", &[0]); g.i("glDrawArrays", &[0, 0, 4]); g.i("glEndTransformFeedback", &[]); g.i("glDisable", &[0x8c89]); g.i("glBindBufferBase", &[0x8c8e, 0, 0]);
        g.f("glClearColor", &[], &[0., 0., 0., 1.]); g.i("glClear", &[0x4000]); prog(g, SMOOTH); g.i("glBindBuffer", &[0x8892, b]); g.i("glVertexAttribPointer", &[0, 2, 0x1406, 0, 0, 0]); g.i("glDrawArrays", &[5, 0, 4]); g.i("glBindBuffer", &[0x8892, 0]);
    });
    s!("divisor", |g, _| {
        let vs = g.shader(0x8b31, "#version 300 es\nlayout(location = 0) in vec2 a; layout(location = 1) in vec4 c; layout(location = 2) in vec2 o; flat out vec4 v; void main() { v = c; gl_Position = vec4(a * .2 + o, 0., 1.); }").unwrap();
        let fs = g.shader(0x8b30, "#version 300 es\nprecision highp float; flat in vec4 v; out vec4 o; void main() { o = v; }").unwrap();
        let p = g.i("glCreateProgram", &[]) as u32 as i64; for s in [vs, fs] { g.i("glAttachShader", &[p, s]); } g.i("glLinkProgram", &[p]); g.i("glUseProgram", &[p]);
        g.f("glClearColor", &[], &[0.1, 0., 0., 1.]); g.i("glClear", &[0x4000]);
        let c: [u8; 12] = [255, 0, 0, 255, 0, 255, 0, 255, 40, 80, 255, 255]; let o: [f32; 12] = [-0.7, -0.7, -0.2, 0.5, 0.4, -0.1, 0.7, 0.7, -0.6, 0.2, 0.1, -0.6];
        for k in 0..3 { g.i("glEnableVertexAttribArray", &[k]); }
        g.i("glVertexAttribPointer", &[0, 2, 0x1406, 0, 0, Q.as_ptr() as i64]); g.i("glVertexAttribPointer", &[1, 4, 0x1401, 1, 0, c.as_ptr() as i64]); g.i("glVertexAttribPointer", &[2, 2, 0x1406, 0, 0, o.as_ptr() as i64]);
        g.i("glVertexAttribDivisor", &[1, 2]); g.i("glVertexAttribDivisor", &[2, 1]);
        let e = [0u16, 1, 2, 3, 0xffff, 2, 3, 1]; g.i("glEnable", &[0x8d69]); g.i("glDrawElementsInstanced", &[5, 8, 0x1403, e.as_ptr() as i64, 6]); g.i("glDisable", &[0x8d69]);
        for k in 1..3 { g.i("glVertexAttribDivisor", &[k, 0]); g.i("glDisableVertexAttribArray", &[k]); }
    });
    l
}
/// Single blocks of ASTC at random, as Mesa unpacks them and as we do
pub fn blocks() {
    let mut g = Gl::mesa(3, N, N);
    let mut r = Rng(0x1234_5678_9abc_def1);
    let (mut n, mut bad) = (0, 0);
    for k in 0..6000u32 {
        let f = 0x93b0 + k % 14 + k / 14 % 2 * 32;
        let (w, h, srgb) = gl::astc::shape(f).unwrap();
        let b: [u8; 16] = std::array::from_fn(|_| (r.next() >> 9) as u8);
        let mut px = [[0u8; 4]; 144];
        gl::astc::block(&b, w, h, srgb, &mut px);
        if px[..w * h].iter().all(|p| *p == [255, 0, 255, 255]) && k % 8 != 0 { continue; }
        n += 1;
        tex(&mut g, 0x0de1, 0x2600);
        g.i("glCompressedTexImage2D", &[0x0de1, 0, f as i64, w as i64, h as i64, 0, 16, b.as_ptr() as i64]);
        g.i("glViewport", &[0, 0, w as i64, h as i64]);
        show(&mut g);
        let o = g.read(w as i32, h as i32);
        // sRGB comes back as light: only alpha and the two ends can be compared
        let off = (0..w * h).filter(|i| (0..4).any(|c| { let (a, b) = (o[i * 4 + c] as i32, px[*i][c] as i32); if srgb && c < 3 { (a == 0 || a == 255) && (b - a).abs() > 60 } else { (a - b).abs() > 1 } })).count();
        if off > 0 { bad += 1; if bad < 25 { let d = u128::from_le_bytes(b); let m = |a: u32, n: u32| (d >> a) as u32 & ((1 << n) - 1); let i = (0..w * h).find(|i| (0..4).any(|c| (o[i * 4 + c] as i32 - px[*i][c] as i32).abs() > 1)).unwrap_or(0); println!("{w}x{h} srgb {srgb}: {off} pixels; mode {:#x}, parts {}, colours {:#x}, first at {i}: mesa {:?} mine {:?}", m(0, 11), m(11, 2) + 1, if m(11, 2) == 0 { m(13, 4) } else { m(23, 6) }, &o[i * 4..i * 4 + 4], px[i]); } }
    }
    println!("{bad} of {n} blocks differ");
}
pub fn run(a: &[String]) {
    let mut gs = [Gl::mesa(3, N, N), Gl::other(3, N, N)];
    let (mut bad, mut n) = (0, 0);
    for (name, f) in list() {
        if !a.is_empty() && !a.iter().any(|x| name.contains(x.as_str())) { continue; }
        n += 1;
        let p: Vec<(Vec<u8>, u32)> = gs.iter_mut().map(|g| { let mut r = Rng(0x1234_5678_9abc_def1); g.f("glClearColor", &[], &[0.; 4]); g.i("glClear", &[0x4100]); f(g, &mut r); let p = g.read(N, N); (p, g.err()) }).collect();
        let (mut n2, mut most) = (0, 0);
        for (a, b) in p[0].0.chunks(4).zip(p[1].0.chunks(4)) { let d = (0..4).map(|k| (a[k] as i32 - b[k] as i32).abs()).max().unwrap(); n2 += (d > 2) as i32; most = most.max(d); }
        if n2 > 8 || p[0].1 != p[1].1 { bad += 1; println!("FAIL {name}: {n2} of 4096 pixels off by more than 2, at most {most}; errors {:x} {:x}", p[0].1, p[1].1); for (k, q) in ["mesa", "mine"].iter().zip(&p) { ppm(&format!("/tmp/gl/es3-{}-{k}.ppm", name.replace(' ', "_")), N, N, &q.0); } }
        else if std::env::var("V").is_ok() { println!("ok {name}: {n2}, at most {most}"); }
    }
    println!("{bad} of {n} pictures differ");
}
