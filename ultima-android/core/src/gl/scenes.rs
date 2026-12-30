//! Small pictures for tests: here their sums are compared with stored ones, tools/gl/harness compares the same pictures
//! with those of Mesa.
pub const SIZE: i64 = 96;
pub trait Calls { fn call(&mut self, n: &str, i: &[i64], f: &[f32]) -> u64; }
pub type Scene = (&'static str, u8, fn(&mut dyn Calls), /* sum of our own picture */ u64);

fn program(g: &mut dyn Calls, v: &str, f: &str) -> i64 {
    let p = g.call("glCreateProgram", &[], &[]) as u32 as i64;
    for (k, s) in [(0x8b31, v), (0x8b30, f)] {
        let h = g.call("glCreateShader", &[k], &[]) as u32 as i64;
        let c = std::ffi::CString::new(s).unwrap();
        let q = c.as_ptr() as usize as i64;
        g.call("glShaderSource", &[h, 1, &q as *const i64 as usize as i64, 0], &[]);
        g.call("glCompileShader", &[h], &[]);
        g.call("glAttachShader", &[p, h], &[]);
    }
    for (k, n) in [c"a", c"b", c"c"].iter().enumerate() { g.call("glBindAttribLocation", &[p, k as i64, n.as_ptr() as usize as i64], &[]); }
    g.call("glLinkProgram", &[p], &[]);
    let mut ok = 0i32;
    g.call("glGetProgramiv", &[p, 0x8b82, &mut ok as *mut i32 as usize as i64], &[]);
    assert!(ok != 0, "does not link: {f}");
    g.call("glUseProgram", &[p], &[]);
    p
}
fn at(g: &mut dyn Calls, p: i64, n: &std::ffi::CStr) -> i64 { g.call("glGetUniformLocation", &[p, n.as_ptr() as usize as i64], &[]) as i32 as i64 }
/// Vertices of `n` numbers each, split into attributes of the given sizes
fn draw(g: &mut dyn Calls, mode: i64, v: &[f32], parts: &[i64]) {
    let n: i64 = parts.iter().sum();
    let mut o = 0;
    for (i, k) in parts.iter().enumerate() {
        g.call("glEnableVertexAttribArray", &[i as i64], &[]);
        g.call("glVertexAttribPointer", &[i as i64, *k, 0x1406, 0, n * 4, unsafe { v.as_ptr().add(o as usize) } as usize as i64], &[]);
        o += k;
    }
    g.call("glDrawArrays", &[mode, 0, v.len() as i64 / n], &[]);
}
fn clear(g: &mut dyn Calls, c: [f32; 4]) { g.call("glClearColor", &[], &c); g.call("glClear", &[0x4500], &[]); }
/// A picture of 16 x 16 with all levels
fn picture(g: &mut dyn Calls, min: i64, mag: i64, wrap: i64) {
    let px: Vec<u8> = (0..256).flat_map(|i| { let (x, y) = (i % 16, i / 16); [(x * 16) as u8, (y * 16) as u8, if (x / 4 + y / 4) % 2 == 0 { 255 } else { 40 }, if x == y { 90 } else { 255 }] }).collect();
    let mut t = 0u32;
    g.call("glGenTextures", &[1, &mut t as *mut u32 as usize as i64], &[]);
    g.call("glBindTexture", &[0x0de1, t as i64], &[]);
    g.call("glTexImage2D", &[0x0de1, 0, 0x1908, 16, 16, 0, 0x1908, 0x1401, px.as_ptr() as usize as i64], &[]);
    g.call("glGenerateMipmap", &[0x0de1], &[]);
    for (k, v) in [(0x2801, min), (0x2800, mag), (0x2802, wrap), (0x2803, wrap)] { g.call("glTexParameteri", &[0x0de1, k, v], &[]); }
}
const V: &str = "attribute vec4 a; attribute vec4 b; varying vec4 v; void main() { gl_Position = a; v = b; }";
const COLOUR: &str = "precision highp float; varying vec4 v; void main() { gl_FragColor = v; }";
const TEX: &str = "precision highp float; varying vec4 v; uniform sampler2D s; uniform vec4 k, m; void main() { gl_FragColor = texture2D(s, v.xy) * k + m; }";

fn triangles(g: &mut dyn Calls) {
    clear(g, [0.2, 0.1, 0., 1.]);
    program(g, V, COLOUR);
    g.call("glEnable", &[0x0b71], &[]);
    g.call("glEnable", &[0x0c11], &[]);
    g.call("glScissor", &[5, 7, 80, 77], &[]);
    let v = [-0.9, -0.8, 0.3, 1., 1., 0., 0., 1., 0.9, -0.5, -0.4, 1., 0., 1., 0., 1., 0.1, 0.95, 0.2, 1., 0., 0., 1., 1., -0.7, 0.9, -0.2, 1., 1., 1., 0., 1., 0.8, 0.7, 0.1, 1.5, 0., 1., 1., 1., -0.2, -0.9, 0.5, 0.8, 1., 0., 1., 1.];
    draw(g, 4, &v, &[4, 4]);
    for k in [0x0b71, 0x0c11] { g.call("glDisable", &[k], &[]); }
}
fn mixing(g: &mut dyn Calls) {
    clear(g, [0.3, 0.6, 0.2, 0.5]);
    program(g, V, COLOUR);
    g.call("glEnable", &[0x0be2], &[]);
    let f = [0, 1, 0x300, 0x301, 0x302, 0x303, 0x304, 0x305, 0x306, 0x307];
    for i in 0..36 {
        let (x, y) = ((i % 6) as f32 / 3. - 1., (i / 6) as f32 / 3. - 1.);
        g.call("glBlendFuncSeparate", &[f[i % 10], f[(i * 7 + 3) % 10], f[(i * 3 + 1) % 10], f[(i + 5) % 10]], &[]);
        g.call("glBlendEquation", &[[0x8006, 0x800a, 0x800b][i / 4 % 3]], &[]);
        let c = |k: f32| [0.9 * k, 0.4, 1. - k, 0.3 + 0.6 * k];
        let mut v = vec![];
        for (dx, dy) in [(0., 0.), (0.3, 0.), (0., 0.3), (0.3, 0.3)] { v.extend([x + dx, y + dy, 0., 1.]); v.extend(c(dx * 3. / 0.9)); }
        draw(g, 5, &v, &[4, 4]);
    }
    g.call("glBlendEquation", &[0x8006], &[]);
    g.call("glDisable", &[0x0be2], &[]);
}
fn pictures(g: &mut dyn Calls) {
    clear(g, [0., 0., 0., 1.]);
    let p = program(g, V, TEX);
    let (k, m) = (at(g, p, c"k"), at(g, p, c"m"));
    for i in 0..9 {
        let (min, mag, wrap) = [(0x2600, 0x2600, 0x2901), (0x2601, 0x2601, 0x2901), (0x2703, 0x2601, 0x812f)][i % 3];
        picture(g, min, mag, wrap);
        g.call("glUniform4f", &[k], &[[1., 0.5, 1.5][i / 3], 1., 0.7, 1.]);
        g.call("glUniform4f", &[m], &[[0., 0.25, -0.25][i / 3], 0., 0., 0.]);
        let (x, y) = ((i % 3) as f32 * 0.66 - 0.98, (i / 3) as f32 * 0.66 - 0.98);
        let s = [0.93, 2.1, 5.3][i / 3];
        let turn = if i == 4 { 0.4 } else { 0. };
        let mut v = vec![];
        for (dx, dy) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] { v.extend([x + dx * 0.6, y + dy * 0.6, 0., 1., (dx + dy * turn) * s + 0.013, (dy - dx * turn) * s - 0.021]); }
        draw(g, 5, &v, &[4, 2]);
    }
}
fn stencil(g: &mut dyn Calls) {
    clear(g, [0., 0., 0.4, 1.]);
    program(g, V, COLOUR);
    g.call("glEnable", &[0x0b90], &[]);
    g.call("glStencilFunc", &[0x207, 1, 255], &[]);
    g.call("glStencilOp", &[0x1e00, 0x1e00, 0x1e01], &[]);
    draw(g, 4, &[-0.8, -0.8, 0., 1., 1., 0., 0., 1., 0.8, -0.8, 0., 1., 1., 0., 0., 1., 0., 0.8, 0., 1., 1., 0., 0., 1.], &[4, 4]);
    g.call("glStencilFunc", &[0x202, 1, 255], &[]);
    g.call("glStencilOp", &[0x1e00, 0x1e00, 0x1e02], &[]);
    g.call("glEnable", &[0x0b44], &[]);
    for f in [0x900, 0x901] { g.call("glFrontFace", &[f], &[]); draw(g, 4, &[-1., 0., 0., 1., 0., 1., 0., 1., 1., -0.4, 0., 1., 0., 1., 1., 1., 0.9, 0.5, 0., 1., 1., 1., 0., 1.], &[4, 4]); }
    g.call("glFrontFace", &[0x901], &[]);
    for k in [0x0b90, 0x0b44] { g.call("glDisable", &[k], &[]); }
}
fn shader(g: &mut dyn Calls) {
    clear(g, [0.; 4]);
    program(g, V, "precision highp float; varying vec4 v; vec3 turn(vec3 c, float a) { mat3 m = mat3(cos(a), sin(a), 0., -sin(a), cos(a), 0., 0., 0., 1.); return m * c; }
        void main() { vec2 p = v.xy * 2.; float s = 0.; for (int i = 0; i < 6; i++) { p = abs(p) / clamp(dot(p, p), .3, 2.) - .7; s += exp(-length(p) * 3.); if (s > 3.) break; }
        vec3 c = turn(vec3(s, fract(s * 2.), .3), v.x); if (v.y > .8) discard; gl_FragColor = vec4(mix(c, normalize(c + .1), smoothstep(-.5, .5, v.x)), 1.); }");
    draw(g, 5, &[-1., -1., 0., 1., -1., -1., 1., -1., 0., 1., 1., -1., -1., 1., 0., 1., -1., 1., 1., 1., 0., 1., 1., 1.], &[4, 2]);
}
fn frames(g: &mut dyn Calls) {
    // a small picture is drawn first, then used
    let (mut t, mut f) = (0u32, 0u32);
    g.call("glGenTextures", &[1, &mut t as *mut u32 as usize as i64], &[]);
    g.call("glBindTexture", &[0x0de1, t as i64], &[]);
    g.call("glTexImage2D", &[0x0de1, 0, 0x1907, 40, 24, 0, 0x1907, 0x8363, 0], &[]);
    for (k, v) in [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812f), (0x2803, 0x812f)] { g.call("glTexParameteri", &[0x0de1, k, v], &[]); }
    g.call("glGenFramebuffers", &[1, &mut f as *mut u32 as usize as i64], &[]);
    g.call("glBindFramebuffer", &[0x8d40, f as i64], &[]);
    g.call("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t as i64, 0], &[]);
    g.call("glViewport", &[0, 0, 40, 24], &[]);
    triangles(g);
    g.call("glBindFramebuffer", &[0x8d40, 0], &[]);
    g.call("glViewport", &[0, 0, SIZE, SIZE], &[]);
    clear(g, [0.5, 0.5, 0.5, 1.]);
    let p = program(g, V, TEX);
    let k = at(g, p, c"k");
    g.call("glUniform4f", &[k], &[1.; 4]);
    draw(g, 5, &[-0.9, -0.7, 0., 1., 0., 0., 0.8, -0.9, 0., 1., 1., 0., -0.6, 0.9, 0., 1., 0., 1., 0.9, 0.6, 0., 1., 1., 1.], &[4, 2]);
}
fn es3(g: &mut dyn Calls) {
    clear(g, [0., 0., 0., 1.]);
    let p = program(g, "#version 300 es\nin vec2 a; layout(std140) uniform B { vec4 c[4]; vec2 d; }; flat out ivec4 v; out vec2 w; void main() { int i = gl_InstanceID; v = ivec4(c[i & 3] * 255.) >> (i / 4); w = a; gl_Position = vec4(a * .2 + vec2(float(i % 4), float(i / 4)) * d - .75, 0., 1.); }",
        "#version 300 es\nprecision highp float; precision highp int; flat in ivec4 v; in vec2 w; out vec4 o; uniform highp usampler2D s; void main() { uvec4 t = texelFetch(s, ivec2(gl_FragCoord.xy) & 7, 0); o = vec4(uvec4(v) ^ t) / 255.; o.a = 1.; if (dot(w, w) > 1.) o.rgb *= .5; }");
    let b: [f32; 20] = [1., 0., 0., 1., 0., 1., 0., 1., 0.2, 0.4, 1., 1., 1., 1., 0., 1., 0.5, 0.5, 0., 0.];
    let mut n = [0u32; 2];
    g.call("glGenBuffers", &[1, n.as_mut_ptr() as usize as i64], &[]);
    g.call("glBindBufferBase", &[0x8a11, 2, n[0] as i64], &[]);
    g.call("glBufferData", &[0x8a11, 80, b.as_ptr() as usize as i64, 0x88e4], &[]);
    let i = g.call("glGetUniformBlockIndex", &[p, c"B".as_ptr() as usize as i64], &[]) as u32 as i64;
    g.call("glUniformBlockBinding", &[p, i, 2], &[]);
    let px: Vec<u8> = (0..256).map(|i| (i * 37 % 64) as u8).collect();
    g.call("glGenTextures", &[1, unsafe { n.as_mut_ptr().add(1) } as usize as i64], &[]);
    g.call("glBindTexture", &[0x0de1, n[1] as i64], &[]);
    for k in [0x2801, 0x2800] { g.call("glTexParameteri", &[0x0de1, k, 0x2600], &[]); }
    g.call("glTexImage2D", &[0x0de1, 0, 0x8d7c, 8, 8, 0, 0x8d99, 0x1401, px.as_ptr() as usize as i64], &[]);
    let v = [-1f32, -1., 1., -1., -1., 1., 1., 1.];
    g.call("glEnableVertexAttribArray", &[0], &[]);
    g.call("glVertexAttribPointer", &[0, 2, 0x1406, 0, 0, v.as_ptr() as usize as i64], &[]);
    g.call("glDrawArraysInstanced", &[5, 0, 4, 16], &[]);
}
fn es1(g: &mut dyn Calls) {
    clear(g, [0.1, 0.1, 0.2, 1.]);
    g.call("glMatrixMode", &[0x1701], &[]);
    g.call("glLoadIdentity", &[], &[]);
    g.call("glFrustumf", &[], &[-1., 1., -1., 1., 2., 20.]);
    g.call("glMatrixMode", &[0x1700], &[]);
    g.call("glLoadIdentity", &[], &[]);
    g.call("glTranslatef", &[], &[0., 0., -4.]);
    g.call("glRotatef", &[], &[40., 0.3, 1., 0.2]);
    for k in [0x0b50, 0x4000, 0x0b71, 0x0b60, 0x0de1] { g.call("glEnable", &[k], &[]); }
    let (l, d, f) = ([0.5f32, 1., 2., 0.], [1f32, 0.8, 0.6, 1.], [0.1f32, 0.1, 0.2, 1.]);
    g.call("glLightfv", &[0x4000, 0x1203, l.as_ptr() as usize as i64], &[]);
    g.call("glLightfv", &[0x4000, 0x1201, d.as_ptr() as usize as i64], &[]);
    g.call("glFogfv", &[0x0b66, f.as_ptr() as usize as i64], &[]);
    g.call("glFogf", &[0x0b65], &[0x2601 as f32]);
    g.call("glFogf", &[0x0b63], &[3.]);
    g.call("glFogf", &[0x0b64], &[6.]);
    picture(g, 0x2601, 0x2601, 0x2901);
    g.call("glTexEnvi", &[0x2300, 0x2200, 0x2100], &[]);
    let v = [-1f32, -1., 0.5, 1., -1., 0.5, -1., 1., -0.5, 1., 1., -0.5];
    let t = [0f32, 0., 2., 0., 0., 2., 2., 2.];
    for k in [0x8074, 0x8078] { g.call("glEnableClientState", &[k], &[]); }
    g.call("glVertexPointer", &[3, 0x1406, 0, v.as_ptr() as usize as i64], &[]);
    g.call("glTexCoordPointer", &[2, 0x1406, 0, t.as_ptr() as usize as i64], &[]);
    g.call("glNormal3f", &[], &[0., 0.45, 0.89]);
    g.call("glDrawArrays", &[5, 0, 4], &[]);
}
pub const SCENES: &[Scene] = &[("triangles", 2, triangles, 0xbb8e41333e9ea8b), ("mixing", 2, mixing, 0x71055f79e7a199a5), ("pictures", 2, pictures, 0x3eb78eba3179ef54), ("stencil", 2, stencil, 0xb54a3d2d0d933ed8), ("shader", 2, shader, 0x76f8bf5e635a5dfb), ("frames", 2, frames, 0xca60c1d0089a69ab), ("es3", 3, es3, 0xa787e40a426781d), ("es1", 1, es1, 0xb638af31aeaad464)];
/// FNV-1a
pub fn sum(p: &[u8]) -> u64 { p.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3)) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gl::{api, tex::F, Context, Surface};
    struct Mine(Box<Context>);
    impl Calls for Mine { fn call(&mut self, n: &str, i: &[i64], f: &[f32]) -> u64 { let mut a = api::A::default(); for (k, v) in i.iter().enumerate() { a.i[k] = *v as u64; } a.f[..f.len()].copy_from_slice(f); api::call(&mut self.0, api::find(n).unwrap_or_else(|| panic!("no {n}")), &a) } }
    #[test]
    fn pictures_stay_as_they_are() {
        let mut bad = vec![];
        for (n, ver, f, want) in SCENES {
            let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(SIZE as i32, SIZE as i32, F::Rgba8, true, true)));
            let mut c = Box::new(Context::new(*ver, None));
            c.attach(Some(s.clone()), Some(s));
            let mut g = Mine(c);
            f(&mut g);
            let mut p = vec![0u8; (SIZE * SIZE * 4) as usize];
            g.call("glReadPixels", &[0, 0, SIZE, SIZE, 0x1908, 0x1401, p.as_mut_ptr() as usize as i64], &[]);
            assert_eq!(g.call("glGetError", &[], &[]) as u32, 0, "{n}");
            if sum(&p) != *want { bad.push(format!("{n}: {:#x}", sum(&p))); }
        }
        assert!(bad.is_empty(), "other pictures than before (if that is meant, compare them with Mesa and change the sums): {bad:?}");
    }
    /// Engines that draw with several pictures at once send the number of the picture with each corner. Where all corners say the same, the triangle goes the
    /// quick way; with numbers that are only nearly the same it goes the long one, and what comes out has to be the same but for rounding.
    #[test]
    fn which_picture_is_known() {
        const VS: &str = "attribute vec4 a; attribute vec4 b; attribute vec4 c; varying vec4 v; varying vec4 k; void main() { gl_Position = a; v = b; k = c; }";
        const FS: &str = "precision highp float; varying vec4 v; varying vec4 k; uniform sampler2D s[3]; uniform float l[3];
            vec4 one(vec2 p) { if (v.w < 0.5) return texture2D(s[0], p, l[0]); else if (v.w < 1.5) return texture2D(s[1], p, l[1]); else if (v.w < 2.5) return texture2D(s[2], p, l[2]); }
            void main() { gl_FragColor = k * one(v.xy); }";
        let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(SIZE as i32, SIZE as i32, F::Rgba8, true, true)));
        let mut c = Box::new(Context::new(2, None));
        c.attach(Some(s.clone()), Some(s));
        let mut g = Mine(c);
        // near, linear between two levels, and the nearest level
        for (i, (min, mag)) in [(0x2600, 0x2600), (0x2703, 0x2601), (0x2701, 0x2601)].into_iter().enumerate() { g.call("glActiveTexture", &[0x84c0 + i as i64], &[]); picture(&mut g, min, mag, 0x812f); }
        let p = program(&mut g, VS, FS);
        let f = g.0.s().pr[&(p as u32)].linked.as_ref().unwrap().frag.clone();
        assert!(f.quick.is_none() && f.picks.as_ref().is_some_and(|p| p.quick.len() == 3 && p.quick.iter().all(|q| q.is_some())));
        for (i, (n, b)) in [(c"s[0]", 0.), (c"s[1]", 0.4), (c"s[2]", -0.3)].into_iter().enumerate() {
            let l = at(&mut g, p, n); g.call("glUniform1i", &[l, i as i64], &[]);
            let l = at(&mut g, p, std::ffi::CString::new(format!("l[{i}]")).unwrap().as_c_str()); g.call("glUniform1f", &[l], &[b]);
        }
        let mix = program(&mut g, VS, "precision highp float; varying vec4 v; varying vec4 k; uniform sampler2D s; void main() { vec4 c = texture2D(s, v.xy); gl_FragColor = k * mix(c, vec4(0.9, k.g, 0.3, c.a), v.w); }");
        let f = g.0.s().pr[&(mix as u32)].linked.as_ref().unwrap().frag.clone();
        assert!(f.quick.is_none() && f.picks.as_ref().is_some_and(|p| p.quick[0].is_some()));
        // a colour times its own alpha; `max` keeps the other one on the long way
        let [own, long] = ["v.w", "max(v.w, -9.0)"].map(|a| program(&mut g, VS, &format!("precision highp float; varying vec4 v; varying vec4 k; uniform sampler2D s; void main() {{ vec4 c = texture2D(s, v.xy) * k; c.rgb *= {a}; gl_FragColor = c * 0.5; }}")));
        let two = |g: &Mine, p: i64| g.0.s().pr[&(p as u32)].linked.as_ref().unwrap().frag.quick.is_some_and(|q| q.vz[0] != crate::gl::exec::NOWHERE && q.vz[3] == crate::gl::exec::NOWHERE);
        assert!(two(&g, own) && !two(&g, long));
        for (prog, many) in [(p, 3), (mix, 2), (own, 3)] { g.call("glUseProgram", &[prog], &[]); for which in 0..many { for (size, turn, far) in [(0.9f32, 0f32, 1f32), (0.9, 0.5, 1.), (0.11, 0., 1.), (0.16, 0.4, 1.), (0.05, 0., 1.), (0.3, 0., 1.8)] {
            let mut draw = |off: f32| {
                if prog == own { g.call("glUseProgram", &[if off == 0. { own } else { long }], &[]); }
                clear(&mut g, [0.1, 0.2, 0.3, 1.]);
                let v: Vec<f32> = [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)].iter().enumerate().flat_map(|(i, (x, y))| {
                    let (x, y): (f32, f32) = (*x, *y);
                    let w = if y > 0. { far } else { 1. };
                    [(x * turn.cos() - y * turn.sin()) * size * w, (x * turn.sin() + y * turn.cos()) * size * w, 0., w, x * 0.45 + 0.5, y * 0.45 + 0.5, 0., which as f32 + if prog == own { i as f32 * 0.2 - which as f32 * 0.9 } else if i % 2 == 1 { off } else { 0. }, 1. - i as f32 * 0.2, 0.5, 0.25, 1.]
                }).collect();
                super::draw(&mut g, 5, &v, &[4, 4, 4]);
                let mut p = vec![0u8; (SIZE * SIZE * 4) as usize];
                g.call("glReadPixels", &[0, 0, SIZE, SIZE, 0x1908, 0x1401, p.as_mut_ptr() as usize as i64], &[]);
                assert_eq!(g.call("glGetError", &[], &[]) as u32, 0);
                p
            };
            let (a, b) = (draw(0.), draw(if prog == p { 0.01 } else { 0.002 }));
            let d = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).collect::<Vec<_>>();
            // a pixel exactly between two texels may take either one
            let far_off = d.chunks(4).filter(|d| d.iter().any(|d| *d > 4)).count();
            assert!(far_off <= 12, "picture {which}, size {size}, turned by {turn}, {far}, program {prog}: {far_off} pixels differ, by up to {}", d.iter().max().unwrap());
            assert!(prog == own || a.chunks(4).any(|p| p[0] > 100), "picture {which}, size {size}: nothing is there");
        } } }
    }
    /// What is compared may come out of a picture and not from the corners: then nobody knows it for a whole triangle.
    #[test]
    fn a_picture_that_is_asked() {
        const VS: &str = "attribute vec4 a; attribute vec4 b; attribute vec4 c; varying vec4 v; varying vec4 k; void main() { gl_Position = a; v = b; k = c; }";
        for body in ["float a = texture2D(s, v.xy).a; gl_FragColor = a < 0.5 ? texture2D(t, v.xy) : k * texture2D(u, v.xy);", "float a = texture2D(s, v.xy).r; if (a > 0.3) gl_FragColor = k * texture2D(t, v.xy); else gl_FragColor = texture2D(u, v.xy);", "gl_FragColor = gl_FrontFacing ? texture2D(t, v.xy) : k * texture2D(u, v.xy);", "gl_FragColor = gl_FragCoord.x < 1.0 ? texture2D(t, v.xy) : k * texture2D(u, v.xy);"] {
            let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(SIZE as i32, SIZE as i32, F::Rgba8, true, true)));
            let mut c = Box::new(Context::new(2, None));
            c.attach(Some(s.clone()), Some(s));
            let mut g = Mine(c);
            let p = program(&mut g, VS, &format!("precision highp float; varying vec4 v; varying vec4 k; uniform sampler2D s; uniform sampler2D t; uniform sampler2D u; void main() {{ {body} }}"));
            let f = g.0.s().pr[&(p as u32)].linked.as_ref().unwrap().frag.clone();
            assert!(f.quick.is_none() && f.picks.is_none(), "{body}");
        }
    }
    fn mine(ver: u8) -> Mine {
        let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(SIZE as i32, SIZE as i32, F::Rgba8, true, true)));
        let mut c = Box::new(Context::new(ver, None));
        c.attach(Some(s.clone()), Some(s));
        Mine(c)
    }
    fn read(g: &mut Mine) -> Vec<u8> { let mut p = vec![0u8; (SIZE * SIZE * 4) as usize]; g.call("glReadPixels", &[0, 0, SIZE, SIZE, 0x1908, 0x1401, p.as_mut_ptr() as usize as i64], &[]); p }
    /// What is only there to be made smaller afterwards: renderbuffers with four samples that go into a texture and are given up then, or
    /// a texture that says it has four samples. The picture is the same, and renderbuffers hold memory only while their contents are needed.
    #[test]
    fn what_nobody_needs_any_more() {
        let make = |g: &mut Mine, f: &str| -> i64 { let mut n = 0u32; g.call(f, &[1, &mut n as *mut u32 as usize as i64], &[]); n as i64 };
        let give_up = |g: &mut Mine, at: &[u32]| { g.call("glDiscardFramebufferEXT", &[0x8d40, at.len() as i64, at.as_ptr() as usize as i64], &[]); };
        let held = |g: &Mine, n: i64| g.0.s().ren[&(n as u32)].lv.is_some();
        let mut seen = vec![];
        for ext in [false, true] {
            let mut g = mine(3);
            let t = make(&mut g, "glGenTextures");
            g.call("glBindTexture", &[0x0de1, t], &[]);
            g.call("glTexImage2D", &[0x0de1, 0, 0x8058, SIZE, SIZE, 0, 0x1908, 0x1401, 0], &[]);
            let (f, into, col, deep) = (make(&mut g, "glGenFramebuffers"), make(&mut g, "glGenFramebuffers"), make(&mut g, "glGenRenderbuffers"), make(&mut g, "glGenRenderbuffers"));
            g.call("glBindFramebuffer", &[0x8d40, f], &[]);
            for (r, q) in [(col, 0x8058), (deep, 0x88f0)] { g.call("glBindRenderbuffer", &[0x8d41, r], &[]); g.call("glRenderbufferStorageMultisampleEXT", &[0x8d41, 4, q, SIZE, SIZE], &[]); }
            for at in [0x8d00, 0x8d20] { g.call("glFramebufferRenderbuffer", &[0x8d40, at, 0x8d41, deep], &[]); }
            if ext {
                g.call("glFramebufferTexture2DMultisampleEXT", &[0x8d40, 0x8ce0, 0x0de1, t, 0, 4], &[]);
                let mut n = 0i32;
                g.call("glGetFramebufferAttachmentParameteriv", &[0x8d40, 0x8ce0, 0x8d6c, &mut n as *mut i32 as usize as i64], &[]);
                assert_eq!(n, 4);
            } else { g.call("glFramebufferRenderbuffer", &[0x8d40, 0x8ce0, 0x8d41, col], &[]); }
            assert_eq!(g.call("glCheckFramebufferStatus", &[0x8d40], &[]), 0x8cd5);
            triangles(&mut g);
            if ext { give_up(&mut g, &[0x8d00, 0x8d20]); g.call("glFlush", &[], &[]); } else {
                g.call("glBindFramebuffer", &[0x8d40, into], &[]);
                assert!(held(&g, col) && held(&g, deep));
                g.call("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t, 0], &[]);
                g.call("glBindFramebuffer", &[0x8ca8, f], &[]);
                g.call("glBlitFramebuffer", &[0, 0, SIZE, SIZE, 0, 0, SIZE, SIZE, 0x4000, 0x2600], &[]);
                g.call("glBindFramebuffer", &[0x8d40, f], &[]);
                // depth and stencil are one: half of it is not enough
                give_up(&mut g, &[0x8ce0, 0x8d00]);
                assert!(!held(&g, col) && held(&g, deep));
                give_up(&mut g, &[0x821a]);
            }
            assert!(!held(&g, col) && !held(&g, deep));
            // whoever goes on after he gave it up gets it again
            if !ext {
                clear(&mut g, [0.2, 0.4, 0.6, 1.]);
                give_up(&mut g, &[0x8ce0, 0x8d00, 0x8d20]);
                g.call("glEnable", &[0x0b71], &[]);
                draw(&mut g, 4, &[-1., -1., 0., 1., 1., 0., 0., 1., 1., -1., 0., 1., 1., 0., 0., 1., -1., 1., 0., 1., 1., 0., 0., 1.], &[4, 4]);
                g.call("glDisable", &[0x0b71], &[]);
                let p = read(&mut g);
                assert!(held(&g, col) && held(&g, deep));
                let at = |x: usize, y: usize| { let k = (y * SIZE as usize + x) * 4; [p[k], p[k + 1], p[k + 2], p[k + 3]] };
                assert_eq!((at(4, 4), at(90, 90)), ([255, 0, 0, 255], [51, 102, 153, 255]));
            }
            g.call("glBindFramebuffer", &[0x8d40, into], &[]);
            g.call("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t, 0], &[]);
            seen.push(read(&mut g));
            assert_eq!(g.call("glGetError", &[], &[]) as u32, 0);
        }
        assert!(seen[0] == seen[1] && seen[0].iter().any(|b| *b != 0));
    }
    /// A picture with little in it is written while a draw call that is not carried out yet still looks at it: that one sees what was there before, the copy
    /// has all that there was, and knows which parts are empty.
    #[test]
    fn written_while_somebody_looks() {
        const N: usize = 512;
        for (f, bpp) in [(0x1906i64, 1usize), (0x1908, 4)] {
            let mut g = mine(3);
            picture(&mut g, 0x2600, 0x2600, 0x812f);
            let want = std::cell::RefCell::new(vec![0u8; N * N * bpp]);
            g.call("glPixelStorei", &[0x0cf5, 1], &[]);
            g.call("glTexImage2D", &[0x0de1, 0, f, N as i64, N as i64, 0, f, 0x1401, 0], &[]);
            let p = program(&mut g, V, TEX);
            let (k, m) = (at(&mut g, p, c"k"), at(&mut g, p, c"m"));
            g.call("glUniform4f", &[k], &[1.; 4]);
            g.call("glUniform4f", &[m], &[0.; 4]);
            let put = |g: &mut Mine, x: usize, y: usize, w: usize, h: usize, v: u8| {
                let px: Vec<u8> = (0..w * h * bpp).map(|i| if v == 0 { 0 } else { v ^ (i % 7) as u8 }).collect();
                for j in 0..h { want.borrow_mut()[((y + j) * N + x) * bpp..][..w * bpp].copy_from_slice(&px[j * w * bpp..][..w * bpp]); }
                g.call("glTexSubImage2D", &[0x0de1, 0, x as i64, y as i64, w as i64, h as i64, f, 0x1401, px.as_ptr() as usize as i64], &[]);
            };
            let quad = [-1., -1., 0., 1., 0., 0., 1., -1., 0., 1., 1., 0., -1., 1., 0., 1., 0., 1., 1., 1., 0., 1., 1., 1.];
            put(&mut g, 0, 0, N, 64, 200);
            clear(&mut g, [0.; 4]);
            draw(&mut g, 5, &quad, &[4, 2]);
            let before = read(&mut g);
            clear(&mut g, [0.; 4]);
            draw(&mut g, 5, &quad, &[4, 2]);
            // over what is there, at the end, across the edge of a part, and nothing but zeros
            put(&mut g, 0, 0, N, 40, 90);
            put(&mut g, N - 9, N - 3, 9, 3, 150);
            put(&mut g, 100, 199, 60, 90, 77);
            put(&mut g, 0, 300, N, 50, 0);
            assert!(read(&mut g) == before, "the draw call saw what came later");
            let t = g.0.bound(0);
            let l = g.0.s().tex[&t].level(0, 0).unwrap().clone();
            assert!(l.px[..N * N * bpp] == want.borrow()[..], "the copy is not complete");
            assert!(l.used.count_ones() < 32 && l.used >> 38 & 7 == 0, "{:b}", l.used);
            assert!(l.copy().px[..] == l.px[..]);
            drop(l);
            // all of it at once
            draw(&mut g, 5, &quad, &[4, 2]);
            put(&mut g, 0, 0, N, N, 33);
            assert!(g.0.s().tex[&t].level(0, 0).unwrap().px[..N * N * bpp] == want.borrow()[..]);
            // a call that is not right changes nothing
            draw(&mut g, 5, &quad, &[4, 2]);
            g.call("glTexSubImage2D", &[0x0de1, 0, 1, 0, N as i64, N as i64, f, 0x1401, want.borrow().as_ptr() as usize as i64], &[]);
            assert_eq!(g.call("glGetError", &[], &[]) as u32, 0x501);
            assert!(g.0.s().tex[&t].level(0, 0).unwrap().px[..N * N * bpp] == want.borrow()[..]);
        }
    }
    /// Lines of a frame that somebody asks for in any order are those of the whole picture, also where its last tiles are not complete, and nothing shines through a solid one.
    #[test]
    fn line_by_line() {
        use crate::gl::{show::Frame, surf, Shown};
        for (h, solid) in [(200, false), (200, true), (64, true), (30, true), (129, false)] {
            let make = || -> Frame {
                let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(100, h, F::Rgba8, true, true)));
                let mut c = Box::new(Context::new(2, None));
                c.attach(Some(s.clone()), Some(s.clone()));
                let mut g = Mine(c);
                clear(&mut g, [0.1, 0.2, 0.3, 0.25]);
                program(&mut g, V, COLOUR);
                draw(&mut g, 4, &[-1., -1., 0., 1., 1., 0., 0., 0.5, 1., -0.9, 0., 1., 0., 1., 0., 0.2, 0., 1., 0., 1., 0., 0., 1., 1.], &[4, 4]);
                match surf(&s).swap() { Shown::Frame(f) => { f.solid.set(solid); f } _ => panic!("no frame") }
            };
            let (all, f) = (make().whole(), make());
            let mut y = 7;
            for _ in 0..600 { y = (y * 37 + 11) % h; f.line(y, |l| assert!(*l == all[y as usize * 100..][..100], "line {y} of {h}")); }
            for y in 0..h { f.line(y, |l| assert!(*l == all[y as usize * 100..][..100], "line {y} of {h}")); }
            assert_eq!(all.iter().all(|p| p >> 24 == 255), solid);
        }
    }
    /// A frame that is seen through the hole of a window: whole rows of its tiles are drawn right into the screen, everything else goes there line by line, and it is the same.
    #[test]
    fn seen_through_a_hole() {
        use crate::gfx::{canvas::{Ren, Target, Under}, geom::{IRect, Matrix, Rect}, paint::*};
        use crate::gl::{surf, Shown};
        let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(90, 200, F::Rgba8, true, true)));
        let mut c = Box::new(Context::new(2, None));
        c.attach(Some(s.clone()), Some(s.clone()));
        let mut g = Mine(c);
        clear(&mut g, [0.1, 0.2, 0.3, 0.25]);
        program(&mut g, V, COLOUR);
        draw(&mut g, 4, &[-1., -1., 0., 1., 1., 0., 0., 0.5, 1., -0.9, 0., 1., 0., 1., 0., 0.2, 0., 1., 0., 1., 0., 0., 1., 1.], &[4, 4]);
        let Shown::Frame(f) = surf(&s).swap() else { panic!("no frame") };
        f.solid.set(true);
        let b = std::rc::Rc::new(Bmp::drawn(std::rc::Rc::new(f), true));
        let all = b.gl.as_ref().unwrap().whole();
        const W: usize = 100;
        for fmt in [Fmt::Rgba, Fmt::Rgb565] {
            // from line `t` to line `e` of the screen, where the frame begins at 5, 3
            let paint = |t: i32, e: i32, wait: Option<u32>| -> Vec<u8> {
                let mut px = vec![7u8; W * 210 * fmt.bpp()];
                let part = IRect::new(0, t, W as i32, e);
                let mut r = Ren::new(Target { p: px.as_mut_ptr(), w: W as i32, h: 210, stride: W * fmt.bpp(), fmt }, part).part(part, wait);
                r.under = Some(Under::Own(vec![(IRect::new(5, 3, 95, 203), Shader { kind: Kind::Image(b.clone(), 0, 0), local: Matrix::ID, lut: vec![], tile: 0 })]));
                r.clip_rect(&Rect::new(5., 3., 95., 203.), 1);
                r.color(0, CLEAR);
                r.settle();
                px
            };
            let parts = |cuts: &[i32], wait: Option<u32>| -> Vec<Vec<u8>> { cuts.windows(2).map(|c| paint(c[0], c[1], wait)[c[0] as usize * W * fmt.bpp()..c[1] as usize * W * fmt.bpp()].to_vec()).collect() };
            for wait in [None, Some(0xff20_4060)] {
                let (rows, lines) = (parts(&[3, 131, 203], wait).concat(), parts(&[3, 4, 40, 100, 202, 203], wait).concat());
                assert!(rows == lines, "{wait:?}");
                if fmt == Fmt::Rgba { for y in 0..200 { for x in 0..90 { let k = (y * W + x + 5) * 4; assert_eq!(rows[k..k + 4], all[y * 90 + x].to_le_bytes()); } } }
                if let Some(v) = wait { if fmt == Fmt::Rgba { assert_eq!(rows[..4], v.to_le_bytes(), "beside the hole"); } }
            }
        }
    }
    /// A plane of a video as a texture, narrower than its lines are long: read back, copied, made smaller, and written to, as any other.
    #[test]
    fn planes_are_textures() {
        use crate::gl::tex::Level;
        let shot = crate::h264::Shot::made(96, 80, [0, 0, 96, 80], |p, x, y| if p == 0 { (x + y) as u8 } else { 90 });
        let (o, st) = shot.plane(0);
        let mut g = Mine(Box::new(Context::new(3, None)));
        let mut n = [0u32; 3];
        g.call("glGenTextures", &[2, n.as_mut_ptr() as usize as i64], &[]);
        g.call("glGenFramebuffers", &[1, &mut n[2] as *mut u32 as usize as i64], &[]);
        g.call("glBindTexture", &[0x0de1, n[0] as i64], &[]);
        // (its last line ends with the last pixel that is seen)
        g.0.s().tex.get_mut(&n[0]).unwrap().set(0, 0, Some(Level::lent(F::R8, 40, 80, st, shot.clone(), o)));
        g.call("glBindFramebuffer", &[0x8d40, n[2] as i64], &[]);
        g.call("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, n[0] as i64, 0], &[]);
        g.call("glBindTexture", &[0x0de1, n[1] as i64], &[]);
        g.call("glCopyTexImage2D", &[0x0de1, 0, 0x1908, 0, 0, 40, 80, 0], &[]);
        g.call("glGenerateMipmap", &[0x0de1], &[]);
        g.call("glBindTexture", &[0x0de1, n[0] as i64], &[]);
        g.call("glGenerateMipmap", &[0x0de1], &[]);
        let one = [200u8; 4];
        g.call("glTexSubImage2D", &[0x0de1, 0, 39, 79, 1, 1, 0x1903, 0x1401, one.as_ptr() as usize as i64], &[]);
        let mut b = [0u8; 4];
        g.call("glReadPixels", &[39, 79, 1, 1, 0x1908, 0x1401, b.as_mut_ptr() as usize as i64], &[]);
        assert_eq!((b, g.call("glGetError", &[], &[])), ([200, 0, 0, 255], 0));
        let t = g.0.s().tex.get(&n[1]).unwrap();
        assert_eq!(crate::gl::tex::pixel(t.level(0, 0).unwrap(), 39, 79, 0).map(|v| (v * 255.).round() as i32), [118, 0, 0, 255]);
        assert_eq!(shot.px[o + 79 * st + 39], 118, "the video itself stays as it is");
    }
    /// Planes of a video in three textures and a shader that makes colours of them: found out without drawing anything, and
    /// what the compositor makes of the picture then is what the shader would have made of it.
    #[test]
    fn videos_are_recognised() {
        use crate::gfx::paint::{Bmp, Fmt};
        use crate::gl::{show::Frame, surf, tex::Level, Shown};
        let shot = crate::h264::Shot::made(96, 80, [2, 4, 88, 72], |p, x, y| match p { 0 => 40 + (x + y) as u8, 1 => 90 + x as u8, _ => 160 - y as u8 });
        const FS: &str = "precision highp float; varying vec4 v; uniform sampler2D p, q, r; uniform mat3 m; void main() { vec3 c = vec3(texture2D(p, v.xy).r, texture2D(q, v.zy).r, texture2D(r, v.zy).r); c -= vec3(O, 0.5, 0.5); gl_FragColor = vec4(m * c, 1.0); }";
        let run = |fs: &str, m: [f32; 9], quad: &[f32]| -> Frame {
            let s = std::rc::Rc::new(std::cell::UnsafeCell::new(Surface::new(88, 72, F::Rgba8, true, true)));
            let mut c = Box::new(Context::new(2, None));
            c.attach(Some(s.clone()), Some(s.clone()));
            let mut g = Mine(c);
            clear(&mut g, [0.; 4]);
            let p = program(&mut g, V, fs);
            for k in 0..3 {
                let mut t = 0u32;
                g.call("glGenTextures", &[1, &mut t as *mut u32 as usize as i64], &[]);
                g.call("glActiveTexture", &[0x84c0 + k], &[]);
                g.call("glBindTexture", &[0x0de1, t as i64], &[]);
                for (a, v) in [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812f), (0x2803, 0x812f)] { g.call("glTexParameteri", &[0x0de1, a, v], &[]); }
                let (o, st) = shot.plane(k as usize);
                let half = (k > 0) as usize;
                g.0.s().tex.get_mut(&t).unwrap().set(0, 0, Some(Level::lent(F::L8, 96 >> half, 80 >> half, st, shot.clone(), o)));
                let l = at(&mut g, p, [c"p", c"q", c"r"][k as usize]);
                g.call("glUniform1i", &[l, k], &[]);
            }
            let l = at(&mut g, p, c"m");
            if l >= 0 { g.call("glUniformMatrix3fv", &[l, 1, 0, m.as_ptr() as usize as i64], &[]); }
            draw(&mut g, 5, quad, &[4, 4]);
            assert_eq!(g.call("glGetError", &[], &[]) as u32, 0);
            match surf(&s).swap() { Shown::Frame(f) => f, _ => panic!("no frame") }
        };
        // the part from (2, 4) on that is 88 by 72 samples big, the right way up
        let quad = |l: f32, t: f32, r: f32, b: f32| -> Vec<f32> { [(-1f32, 1f32, l, t), (1., 1., r, t), (-1., -1., l, b), (1., -1., r, b)].iter().flat_map(|(x, y, u, v)| [*x, *y, 0., 1., *u, *v, *u, 0.]).collect() };
        let whole = quad(2. / 96., 4. / 80., 90. / 96., 76. / 80.);
        let kinds = [((false, false), [1.164, 1.164, 1.164, 0., -0.392, 2.017, 1.596, -0.813, 0.]), ((false, true), [1.164, 1.164, 1.164, 0., -0.213, 2.112, 1.793, -0.533, 0.]), ((true, false), [1., 1., 1., 0., -0.344, 1.772, 1.402, -0.714, 0.]), ((true, true), [1., 1., 1., 0., -0.1873, 1.8556, 1.5748, -0.4681, 0.])];
        for (want, m) in kinds {
            let fs = FS.replace('O', if want.0 { "0.0" } else { "16.0 / 255.0" });
            let f = run(&fs, m, &whole);
            let (s, part, full, wide) = f.planes().expect("not recognised");
            assert_eq!((part, full, wide), ([2, 4, 88, 72], want.0, want.1));
            let (a, b) = (f.whole(), Bmp::video(s.part(part, full, wide)));
            assert_eq!((b.fmt == Fmt::Yuv, b.w, b.h), (true, 88, 72));
            // chroma is mixed in one of them and not in the other: the slopes are gentle
            for y in 0..72 { for x in 0..88 { let (p, q) = (a[y * 88 + x], b.get(&[], x as i32, y as i32)); for i in [0, 8, 16] { let (p, q) = ((p >> i & 255) as i32, (q >> i & 255) as i32); assert!((p - q).abs() < 5, "{x} {y}: {p} {q}"); } } }
        }
        let (m, fs) = (kinds[1].1, FS.replace('O', "16.0 / 255.0"));
        for (fs, q) in [(fs.replace("m * c", "c.xxx"), whole.clone()), (fs.replace("m * c", "m * c.xzy"), whole.clone()), (fs.clone(), quad(0.9, 0.1, 0.1, 0.9)), (fs.clone(), quad(0.1, 0.9, 0.9, 0.1)), (fs.clone(), whole.iter().enumerate().map(|(i, v)| if i % 8 == 0 { v * 0.5 } else { *v }).collect())] {
            assert!(run(&fs, m, &q).planes().is_none(), "{fs}");
        }
    }
}
