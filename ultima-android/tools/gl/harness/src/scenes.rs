//! Pictures that both draw: how many pixels differ by more than a little?
use crate::*;
const W: i32 = 200;
const H: i32 = 150;
const VS: &str = "attribute vec4 a_pos;attribute vec2 a_uv;attribute vec4 a_col;varying vec2 v_uv;varying vec4 v_col;uniform mat4 u_m;void main(){gl_Position=u_m*a_pos;v_uv=a_uv;v_col=a_col;gl_PointSize=9.0;}";
const FS_COL: &str = "precision highp float;varying vec4 v_col;varying vec2 v_uv;void main(){gl_FragColor=v_col;}";
const FS_TEX: &str = "precision highp float;varying vec4 v_col;varying vec2 v_uv;uniform sampler2D s_t;void main(){gl_FragColor=v_col*texture2D(s_t,v_uv);}";
const FS_GEN: &str = "precision highp float;varying vec4 v_col;varying vec2 v_uv;uniform sampler2D s_t;void main(){gl_FragColor=v_col*texture2D(s_t,v_uv)+vec4(0.0,0.0,0.0,0.0001);}";
const ID: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];
type V = [f32; 10]; // position 4, uv 2, colour 4

struct S { prog: std::collections::HashMap<&'static str, i64> }
impl S {
    fn new() -> S { S { prog: Default::default() } }
    fn use_(&mut self, g: &mut Gl, fs: &'static str) -> i64 { if let Some(p) = self.prog.get(fs) { let p = *p; g.i("glUseProgram", &[p]); return p; } let p = g.program(VS, fs).unwrap_or_else(|e| panic!("{}: {e}", g.name())); g.i("glUseProgram", &[p]); self.prog.insert(fs, p); let l = g.loc(p, "u_m"); g.i("glUniformMatrix4fv", &[l, 1, 0, ID.as_ptr() as i64]); p }
}
fn arrays(g: &mut Gl, v: &[V]) { let p = v.as_ptr() as i64; for (k, (n, o)) in [(4, 0), (2, 16), (4, 24)].into_iter().enumerate() { g.i("glEnableVertexAttribArray", &[k as i64]); g.i("glVertexAttribPointer", &[k as i64, n, 0x1406, 0, 40, p + o]); } }
fn quad(x0: f32, y0: f32, x1: f32, y1: f32, z: f32, c: [f32; 4]) -> [V; 4] { let v = |x: f32, y: f32, u: f32, t: f32| [x, y, z, 1., u, t, c[0], c[1], c[2], c[3]]; [v(x0, y0, 0., 0.), v(x1, y0, 1., 0.), v(x0, y1, 0., 1.), v(x1, y1, 1., 1.)] }
fn px(x: f32) -> f32 { x / W as f32 * 2. - 1. }
fn py(y: f32) -> f32 { y / H as f32 * 2. - 1. }
fn rnd(r: &mut Rng, s: f32) -> V { let mut v = [0f32; 10]; for k in 0..2 { v[k] = r.f(-s, s); } v[2] = r.f(-0.9, 0.9); v[3] = 1.; for k in 4..6 { v[k] = r.f(-1.5, 2.5); } for k in 6..10 { v[k] = r.f(0., 1.); } v }
fn texture(g: &mut Gl, r: &mut Rng, w: i64, h: i64, internal: i64, format: i64, ty: i64, bpp: usize, params: &[(i64, i64)]) -> i64 {
    let t = g.gen("glGenTextures");
    g.i("glBindTexture", &[0x0de1, t]);
    let n = ((w as usize * bpp + 3) & !3) * h as usize;
    // smooth in one half, wild in the other
    let mut d = vec![0u8; n + 8];
    for (i, b) in d.iter_mut().enumerate() { *b = if i < n / 2 { (i * 7 / 3) as u8 } else { r.next() as u8 }; }
    g.i("glTexImage2D", &[0x0de1, 0, internal, w, h, 0, format, ty, d.as_ptr() as i64]);
    for (k, v) in params { g.i("glTexParameteri", &[0x0de1, *k, *v]); }
    t
}
const NEAREST: &[(i64, i64)] = &[(0x2801, 0x2600), (0x2800, 0x2600), (0x2802, 0x812f), (0x2803, 0x812f)];
const LINEAR: &[(i64, i64)] = &[(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812f), (0x2803, 0x812f)];

fn scene(g: &mut Gl, s: &mut S, n: &str, r: &mut Rng) {
    let clear = |g: &mut Gl| { g.f("glClearColor", &[], &[0.2, 0.3, 0.4, 0.5]); g.i("glClear", &[0x4500]); };
    clear(g);
    let base = n.split(':').next().unwrap();
    match base {
        "clear" => {}
        "scissorclear" => { g.i("glEnable", &[0x0c11]); g.i("glScissor", &[13, 27, 70, 55]); g.f("glClearColor", &[], &[1., 0., 0., 1.]); g.i("glColorMask", &[1, 0, 1, 0]); g.i("glClear", &[0x4000]); }
        "tris" => { s.use_(g, FS_COL); let v: Vec<V> = (0..60).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 60]); }
        "small" => { s.use_(g, FS_COL); let mut v = vec![]; for _ in 0..600 { let a = rnd(r, 1.); for _ in 0..3 { let mut b = a; b[0] += r.f(-0.04, 0.04); b[1] += r.f(-0.04, 0.04); v.push(b); } } arrays(g, &v); g.i("glDrawArrays", &[4, 0, v.len() as i64]); }
        "blend" => {
            s.use_(g, FS_COL);
            let f = [0, 1, 0x300, 0x301, 0x302, 0x303, 0x304, 0x305, 0x306, 0x307, 0x308, 0x8001, 0x8002, 0x8003, 0x8004];
            g.i("glEnable", &[0x0be2]);
            g.f("glBlendColor", &[], &[0.2, 0.5, 0.7, 0.4]);
            let v: Vec<V> = (0..90).map(|_| rnd(r, 1.2)).collect();
            arrays(g, &v);
            for k in 0..30 { let mut p = || f[r.n(15) as usize]; let (a, b, c, mut d) = (p(), p(), p(), p()); if b == 0x308 { continue; } if d == 0x308 { d = 1; } g.i("glBlendFuncSeparate", &[a, b, c, d]); let e = [0x8006, 0x800a, 0x800b, 0x8007, 0x8008]; g.i("glBlendEquationSeparate", &[e[r.n(5) as usize], e[r.n(5) as usize]]); g.i("glDrawArrays", &[4, k * 3, 3]); }
        }
        "over" => { s.use_(g, FS_COL); g.i("glEnable", &[0x0be2]); g.i("glBlendFunc", &[0x302, 0x303]); let v: Vec<V> = (0..60).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 60]); }
        "depth" => { s.use_(g, FS_COL); g.i("glEnable", &[0x0b71]); let v: Vec<V> = (0..150).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); for k in 0..10 { g.i("glDepthFunc", &[[0x201, 0x203, 0x204, 0x206, 0x201, 0x203, 0x207, 0x205][r.n(8) as usize]]); g.i("glDepthMask", &[(r.n(4) != 0) as i64]); g.i("glDrawArrays", &[4, k * 15, 15]); } g.i("glDepthMask", &[1]); }
        "offset" => { s.use_(g, FS_COL); g.i("glEnable", &[0x0b71]); let mut v: Vec<V> = (0..6).map(|_| rnd(r, 1.2)).collect(); for k in 0..3 { for j in 0..4 { v[k + 3][j] = v[k][j]; } } arrays(g, &v); g.i("glDrawArrays", &[4, 0, 3]); g.i("glEnable", &[0x8037]); g.f("glPolygonOffset", &[], &[-1., -2.]); g.i("glDrawArrays", &[4, 3, 3]); }
        "stencil" => {
            s.use_(g, FS_COL);
            g.i("glEnable", &[0x0b90]);
            g.i("glEnable", &[0x0b71]);
            let v: Vec<V> = (0..120).map(|_| rnd(r, 1.2)).collect();
            arrays(g, &v);
            let ops = [0x1e00, 0, 0x1e01, 0x1e02, 0x1e03, 0x150a, 0x8507, 0x8508];
            for k in 0..20 { for f in [0x404, 0x405] { g.i("glStencilFuncSeparate", &[f, 0x200 + r.n(8) as i64, r.n(4) as i64, 0xff]); g.i("glStencilOpSeparate", &[f, ops[r.n(8) as usize], ops[r.n(8) as usize], ops[r.n(8) as usize]]); } g.i("glStencilMask", &[[0xff, 0x3, 0xff][r.n(3) as usize]]); g.i("glDrawArrays", &[4, k * 6, 6]); }
            g.i("glStencilMask", &[0xff]);
        }
        "cull" => { s.use_(g, FS_COL); g.i("glEnable", &[0x0b44]); let v: Vec<V> = (0..60).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glCullFace", &[if r.n(2) == 0 { 0x404 } else { 0x405 }]); g.i("glFrontFace", &[0x900 + r.n(2) as i64]); g.i("glDrawArrays", &[4, 0, 60]); }
        "strip" => { s.use_(g, FS_COL); g.i("glEnable", &[0x0b44]); let v: Vec<V> = (0..40).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glDrawArrays", &[5, 0, 20]); g.i("glDrawArrays", &[6, 20, 12]); let ix: Vec<u16> = (0..12).map(|_| r.n(40) as u16).collect(); g.i("glDrawElements", &[4, 12, 0x1403, ix.as_ptr() as i64]); let ib: Vec<u8> = (0..12).map(|_| r.n(40) as u8).collect(); g.i("glDrawElements", &[5, 12, 0x1401, ib.as_ptr() as i64]); }
        "clip" => { let p = s.use_(g, FS_TEX); let _ = p; texture(g, r, 32, 32, 0x1908, 0x1908, 0x1401, 4, LINEAR); let v: Vec<V> = (0..30).map(|_| { let mut a = rnd(r, 3.); a[3] = r.f(-0.5, 3.); a[2] = r.f(-3., 3.); a }).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 30]); }
        "persp" => { let fs = if n.ends_with('g') { FS_GEN } else { FS_TEX }; s.use_(g, fs); texture(g, r, 64, 64, 0x1908, 0x1908, 0x1401, 4, &[(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x2901), (0x2803, 0x2901)]); let v: Vec<V> = (0..30).map(|_| { let mut a = rnd(r, 1.); let w = r.f(0.5, 3.); for k in 0..3 { a[k] *= w; } a[3] = w; a }).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 30]); }
        "pixquad" => { s.use_(g, FS_COL); for _ in 0..40 { let (x, y) = (r.n(200) as f32 + [0., 0.5][r.n(2) as usize], r.n(150) as f32 + [0., 0.5][r.n(2) as usize]); let (w, h) = (r.n(60) as f32 + [0., 0.5][r.n(2) as usize], r.n(60) as f32); let v = quad(px(x), py(y), px(x + w), py(y + h), 0., [r.f(0., 1.), r.f(0., 1.), r.f(0., 1.), 1.]); arrays(g, &v); g.i("glDrawArrays", &[5, 0, 4]); } }
        "sprite" => {
            let mut it = n.split(':').skip(1);
            let filt = it.next().unwrap_or("n");
            let fs = if it.next() == Some("g") { FS_GEN } else { FS_TEX };
            s.use_(g, fs);
            g.i("glEnable", &[0x0be2]);
            g.i("glBlendFunc", &[0x302, 0x303]);
            let wrap = if filt.len() > 1 { [0x2901, 0x8370][(filt.as_bytes()[1] == b'm') as usize] } else { 0x812f };
            let f = if filt.starts_with('l') { 0x2601 } else { 0x2600 };
            texture(g, r, 31, 45, 0x1908, 0x1908, 0x1401, 4, &[(0x2801, f), (0x2800, f), (0x2802, wrap), (0x2803, wrap)]);
            for i in 0..25 {
                let (x, y) = (r.n(200) as f32, r.n(150) as f32);
                let k = r.f(0.3, 4.);
                let mut v = quad(px(x), py(y), px(x + 31. * if i < 8 { 1. } else { k }), py(y + 45. * if i < 8 { 1. } else { k }), 0., [r.f(0.5, 1.), r.f(0.5, 1.), r.f(0.5, 1.), r.f(0.5, 1.)]);
                if i % 5 == 4 { let a = r.f(0., 6.); for q in v.iter_mut() { let (x, y) = (q[0], q[1]); q[0] = x * a.cos() - y * a.sin(); q[1] = x * a.sin() + y * a.cos(); } }
                if wrap != 0x812f { for q in v.iter_mut() { q[4] = q[4] * 2.5 - 0.7; q[5] = q[5] * 1.7 - 0.3; } }
                if i % 3 == 0 { for q in v.iter_mut() { q[6..10].fill(1.); } }
                if i % 7 == 6 { v[1][6] = 0.; v[2][9] = 0.1; }
                arrays(g, &v);
                g.i("glDrawArrays", &[5, 0, 4]);
            }
        }
        "formats" => {
            let f: &[(i64, i64, usize)] = &[(0x1908, 0x1401, 4), (0x1907, 0x1401, 3), (0x1909, 0x1401, 1), (0x1906, 0x1401, 1), (0x190a, 0x1401, 2), (0x1907, 0x8363, 2), (0x1908, 0x8033, 2), (0x1908, 0x8034, 2), (0x80e1, 0x1401, 4)];
            let fs = if n.ends_with('g') { FS_GEN } else { FS_TEX };
            s.use_(g, fs);
            for (k, (fm, ty, bpp)) in f.iter().enumerate() { for l in 0..2 { texture(g, r, 13, 9, *fm, *fm, *ty, *bpp, if l == 0 { NEAREST } else { LINEAR }); let (x, y) = (k as f32 * 22., 10. + l as f32 * 70.); let v = quad(px(x), py(y), px(x + 20.), py(y + 60.), 0., [1.; 4]); arrays(g, &v); g.i("glDrawArrays", &[5, 0, 4]); } }
        }
        "mip" => {
            let fs = if n.ends_with('g') { FS_GEN } else { FS_TEX };
            s.use_(g, fs);
            for (k, m) in [0x2700, 0x2701, 0x2702, 0x2703].into_iter().enumerate() {
                texture(g, r, 64, 64, 0x1908, 0x1908, 0x1401, 4, &[(0x2801, m), (0x2800, 0x2601), (0x2802, 0x2901), (0x2803, 0x2901)]);
                g.i("glGenerateMipmap", &[0x0de1]);
                // a floor that goes away from us
                let x = k as f32 * 0.5 - 1.;
                let mut v = quad(x, -1., x + 0.48, 1., 0., [1.; 4]);
                for q in v.iter_mut() { q[4] *= 4.; q[5] *= 8.; }
                for i in 2..4 { for j in 0..4 { v[i][j] *= 5.; } }
                if k == 3 { for i in 2..4 { for j in 0..4 { v[i][j] /= 5.; } } }
                arrays(g, &v);
                g.i("glDrawArrays", &[5, 0, 4]);
            }
        }
        "lines" => { s.use_(g, FS_COL); let v: Vec<V> = (0..40).map(|_| rnd(r, 1.1)).collect(); arrays(g, &v); g.i("glDrawArrays", &[1, 0, 20]); g.i("glDrawArrays", &[3, 20, 10]); g.i("glDrawArrays", &[2, 30, 10]); }
        "points" => { s.use_(g, "precision highp float;varying vec4 v_col;varying vec2 v_uv;void main(){gl_FragColor=vec4(gl_PointCoord,v_col.b,1.0);}"); let v: Vec<V> = (0..40).map(|_| rnd(r, 1.)).collect(); arrays(g, &v); g.i("glDrawArrays", &[0, 0, 40]); }
        "discard" => { s.use_(g, "precision highp float;varying vec4 v_col;varying vec2 v_uv;void main(){if(fract(v_uv.x*4.0)<0.3||length(v_uv)>1.2)discard;gl_FragColor=v_col;}"); g.i("glEnable", &[0x0b71]); let v: Vec<V> = (0..60).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 60]); }
        "fragcoord" => { s.use_(g, "precision highp float;varying vec4 v_col;varying vec2 v_uv;void main(){gl_FragColor=vec4(gl_FragCoord.xy/vec2(200.0,150.0),gl_FragCoord.z,gl_FrontFacing?1.0:0.0);}"); let v: Vec<V> = (0..12).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 12]); }
        "deriv" => { s.use_(g, "#extension GL_OES_standard_derivatives:enable\nprecision highp float;varying vec4 v_col;varying vec2 v_uv;void main(){gl_FragColor=vec4(dFdx(v_uv)*20.0+0.5,dFdy(v_uv)*20.0+0.5);}"); let v: Vec<V> = (0..12).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 12]); }
        "vbo" => {
            s.use_(g, FS_COL);
            let v: Vec<V> = (0..64).map(|_| rnd(r, 1.2)).collect();
            let b = g.gen("glGenBuffers");
            g.i("glBindBuffer", &[0x8892, b]);
            g.i("glBufferData", &[0x8892, 64 * 40, v.as_ptr() as i64, 0x88e4]);
            for (k, (n, o)) in [(4, 0), (2, 16), (4, 24)].into_iter().enumerate() { g.i("glEnableVertexAttribArray", &[k as i64]); g.i("glVertexAttribPointer", &[k as i64, n, 0x1406, 0, 40, o]); }
            let ix: Vec<u16> = (0..90).map(|_| r.n(64) as u16).collect();
            let e = g.gen("glGenBuffers");
            g.i("glBindBuffer", &[0x8893, e]);
            g.i("glBufferData", &[0x8893, 180, ix.as_ptr() as i64, 0x88e4]);
            g.i("glDrawElements", &[4, 45, 0x1403, 0]);
            g.i("glBufferSubData", &[0x8892, 400, 400, v.as_ptr() as i64]);
            g.i("glDrawElements", &[4, 45, 0x1403, 90]);
            // colours as bytes, places as shorts
            let q: Vec<[i16; 6]> = (0..12).map(|_| [r.n(60000) as i16, r.n(60000) as i16, 0, 32767, r.next() as i16, r.next() as i16]).collect();
            g.i("glBindBuffer", &[0x8892, 0]);
            g.i("glBindBuffer", &[0x8893, 0]);
            g.i("glVertexAttribPointer", &[0, 4, 0x1402, 1, 12, q.as_ptr() as i64]);
            g.i("glVertexAttribPointer", &[2, 4, 0x1401, 1, 12, q.as_ptr() as i64 + 8]);
            g.i("glDisableVertexAttribArray", &[1]);
            g.f("glVertexAttrib2f", &[1], &[0.5, 0.5]);
            g.i("glDrawArrays", &[4, 0, 12]);
        }
        "fbo" => {
            let t = g.gen("glGenTextures");
            g.i("glBindTexture", &[0x0de1, t]);
            let (fm, ty) = [(0x1908, 0x1401), (0x1907, 0x8363), (0x1908, 0x8033)][n.bytes().last().unwrap() as usize % 3];
            g.i("glTexImage2D", &[0x0de1, 0, fm, 77, 66, 0, fm, ty, 0]);
            for (k, v) in LINEAR { g.i("glTexParameteri", &[0x0de1, *k, *v]); }
            let mut old = 0i32;
            g.i("glGetIntegerv", &[0x8ca6, &mut old as *mut _ as i64]);
            let f = g.gen("glGenFramebuffers");
            g.i("glBindFramebuffer", &[0x8d40, f]);
            g.i("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t, 0]);
            let d = g.gen("glGenRenderbuffers");
            g.i("glBindRenderbuffer", &[0x8d41, d]);
            g.i("glRenderbufferStorage", &[0x8d41, 0x81a5, 77, 66]);
            g.i("glFramebufferRenderbuffer", &[0x8d40, 0x8d00, 0x8d41, d]);
            assert_eq!(g.i("glCheckFramebufferStatus", &[0x8d40]) as u32, 0x8cd5);
            g.i("glViewport", &[0, 0, 77, 66]);
            g.f("glClearColor", &[], &[0., 0.5, 0., 1.]);
            g.i("glClear", &[0x4100]);
            g.i("glEnable", &[0x0b71]);
            s.use_(g, FS_COL);
            let v: Vec<V> = (0..30).map(|_| rnd(r, 1.2)).collect();
            arrays(g, &v);
            g.i("glDrawArrays", &[4, 0, 30]);
            g.i("glBindFramebuffer", &[0x8d40, old as i64]);
            g.i("glDisable", &[0x0b71]);
            g.i("glViewport", &[0, 0, W as i64, H as i64]);
            s.use_(g, FS_TEX);
            let v = quad(-0.9, -0.8, 0.9, 0.8, 0., [1.; 4]);
            arrays(g, &v);
            g.i("glDrawArrays", &[5, 0, 4]);
        }
        "copytex" => { s.use_(g, FS_COL); let v: Vec<V> = (0..12).map(|_| rnd(r, 1.2)).collect(); arrays(g, &v); g.i("glDrawArrays", &[4, 0, 12]); let t = g.gen("glGenTextures"); g.i("glBindTexture", &[0x0de1, t]); g.i("glCopyTexImage2D", &[0x0de1, 0, 0x1908, 10, 20, 64, 64, 0]); for (k, v) in NEAREST { g.i("glTexParameteri", &[0x0de1, *k, *v]); } g.i("glCopyTexSubImage2D", &[0x0de1, 0, 5, 6, 100, 90, 20, 30]); s.use_(g, FS_TEX); let v = quad(px(100.), py(70.), px(164.), py(134.), 0., [1.; 4]); arrays(g, &v); g.i("glDrawArrays", &[5, 0, 4]); }
        "subimage" => { s.use_(g, FS_TEX); texture(g, r, 40, 40, 0x1908, 0x1908, 0x1401, 4, NEAREST); let v = quad(-1., -1., 0., 0., 0., [1.; 4]); arrays(g, &v); g.i("glDrawArrays", &[5, 0, 4]); let d: Vec<u8> = (0..1600).map(|_| r.next() as u8).collect(); g.i("glTexSubImage2D", &[0x0de1, 0, 7, 9, 20, 20, 0x1908, 0x1401, d.as_ptr() as i64]); let w = quad(0., 0., 1., 1., 0., [1.; 4]); arrays(g, &w); g.i("glDrawArrays", &[5, 0, 4]); }
        "cube" => {
            let p = s.use_(g, "precision highp float;varying vec4 v_col;varying vec2 v_uv;uniform samplerCube s_t;void main(){gl_FragColor=textureCube(s_t,v_col.rgb*2.0-1.0);}");
            let _ = p;
            let t = g.gen("glGenTextures");
            g.i("glBindTexture", &[0x8513, t]);
            for f in 0..6 { let d: Vec<u8> = (0..16 * 16 * 4).map(|i| if i % 4 == 3 { 255 } else { (r.next() as u8) / 2 + f * 20 }).collect(); g.i("glTexImage2D", &[0x8515 + f as i64, 0, 0x1908, 16, 16, 0, 0x1908, 0x1401, d.as_ptr() as i64]); }
            for (k, v) in NEAREST { g.i("glTexParameteri", &[0x8513, *k, *v]); }
            let v: Vec<V> = (0..12).map(|_| rnd(r, 1.2)).collect();
            arrays(g, &v);
            g.i("glDrawArrays", &[4, 0, 12]);
        }
        _ => panic!("scene {n}?"),
    }
    let e = g.err();
    if e != 0 { println!("    {} {n}: error {e:#x}", g.name()); }
}
fn reset(g: &mut Gl) {
    for e in [0x0c11, 0x0be2, 0x0b71, 0x0b90, 0x0b44, 0x8037] { g.i("glDisable", &[e]); }
    g.i("glColorMask", &[1, 1, 1, 1]); g.i("glBlendEquation", &[0x8006]); g.i("glDepthFunc", &[0x201]); g.i("glFrontFace", &[0x901]); g.i("glCullFace", &[0x405]); g.i("glStencilOp", &[0x1e00, 0x1e00, 0x1e00]);
    g.i("glViewport", &[0, 0, W as i64, H as i64]);
    for b in [0x8892, 0x8893] { g.i("glBindBuffer", &[b, 0]); }
}
pub const ALL: &[&str] = &["clear", "scissorclear", "pixquad", "tris", "small", "over", "blend", "depth", "offset", "stencil", "cull", "strip", "sprite:n", "sprite:l", "sprite:nr", "sprite:lr", "sprite:nm", "sprite:lm", "sprite:n:g", "sprite:l:g", "sprite:lr:g", "formats", "formats:g", "mip", "mip:g", "persp", "persp:g", "clip", "discard", "fragcoord", "deriv", "vbo", "fbo:a", "fbo:b", "fbo:c", "copytex", "subimage", "cube", "points", "lines"];
pub fn run(a: &[String]) {
    let list: Vec<&str> = if a.is_empty() { ALL.to_vec() } else { a.iter().map(|s| s.as_str()).collect() };
    let mut gs = [Gl::mesa(2, W, H), Gl::other(2, W, H)];
    let mut ss = [S::new(), S::new()];
    let mut fb = [0i64; 2];
    // into a texture first, then into the surface, which stands on its head
    for (k, g) in gs.iter_mut().enumerate() { let t = g.gen("glGenTextures"); g.i("glBindTexture", &[0x0de1, t]); g.i("glTexImage2D", &[0x0de1, 0, 0x1908, W as i64, H as i64, 0, 0x1908, 0x1401, 0]); let f = g.gen("glGenFramebuffers"); g.i("glBindFramebuffer", &[0x8d40, f]); g.i("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t, 0]); let d = g.gen("glGenRenderbuffers"); g.i("glBindRenderbuffer", &[0x8d41, d]); g.i("glRenderbufferStorage", &[0x8d41, 0x88f0, W as i64, H as i64]); g.i("glFramebufferRenderbuffer", &[0x8d40, 0x8d00, 0x8d41, d]); g.i("glFramebufferRenderbuffer", &[0x8d40, 0x8d20, 0x8d41, d]); fb[k] = f; }
    let mut bad = 0;
    for n in list {
        for win in [false, true] {
            for s in ss.iter_mut() { s.prog.clear(); }
            for seed in 0..3u64 {
                let mut im = vec![];
                for (k, g) in gs.iter_mut().enumerate() {
                    g.i("glBindFramebuffer", &[0x8d40, if win { 0 } else { fb[k] }]);
                    reset(g);
                    let mut r = Rng(0x1234_5678_9abc_def1 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ n.len() as u64);
                    for _ in 0..5 { r.next(); }
                    scene(g, &mut ss[k], n, &mut r);
                    im.push(g.read(W, H));
                }
                let (mut off, mut far, mut worst) = (0, 0, 0);
                for (p, q) in im[0].chunks(4).zip(im[1].chunks(4)) { let d = (0..4).map(|k| (p[k] as i32 - q[k] as i32).abs()).max().unwrap(); if d > 2 { off += 1; } if d > 24 { far += 1; } worst = worst.max(d); }
                let ok = off * 1000 <= W * H * 2 && far * 1000 <= W * H;
                if !ok { bad += 1; }
                if !ok || std::env::var("V").is_ok() { println!("{} {n} {} seed {seed}: {off} pixels off by more than 2, {far} by more than 24, at most {worst}", if ok { "ok  " } else { "FAIL" }, if win { "surface" } else { "texture" }); }
                if !ok { let q = n.replace(':', "_"); ppm(&format!("/tmp/gl/{q}-mesa.ppm"), W, H, &im[0]); ppm(&format!("/tmp/gl/{q}-mine.ppm"), W, H, &im[1]); }
            }
        }
    }
    println!("{bad} pictures differ");
}
/// What is where: a few pixels of the surface with coordinates as colours
pub fn probe() {
    for mut g in [Gl::mesa(2, W, H), Gl::other(2, W, H)] {
        let mut s = S::new();
        reset(&mut g);
        for fs in ["precision highp float;varying vec4 v_col;varying vec2 v_uv;void main(){gl_FragColor=vec4(gl_FragCoord.xy/vec2(200.0,150.0),gl_FragCoord.z,gl_FrontFacing?1.0:0.0);}", "#extension GL_OES_standard_derivatives:enable\nprecision highp float;varying vec4 v_col;varying vec2 v_uv;void main(){gl_FragColor=vec4(dFdx(v_uv)*20.0+0.5,dFdy(v_uv)*20.0+0.5);}"] {
            s.use_(&mut g, fs);
            let v = quad(-1., -1., 1., 1., 0.5, [1.; 4]);
            arrays(&mut g, &v);
            g.i("glDrawArrays", &[5, 0, 4]);
            let p = g.read(W, H);
            println!("{}: bottom left {:?}, bottom right {:?}, top left {:?}", g.name(), &p[0..4], &p[(W * 4 - 4) as usize..][..4], &p[(W * (H - 1) * 4) as usize..][..4]);
        }
    }
}
