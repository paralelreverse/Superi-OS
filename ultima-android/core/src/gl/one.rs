//! OpenGL ES 1.1: matrices, lights, fog and texture environments. What the application has switched on becomes a pair of
//! shaders, which are kept; the rest of the renderer knows shaders only.
use super::api::{r32, w32, Fun, A};
use super::draw::{draw, Source};
use super::math::{b, f};
use super::parse::Dim;
use super::prog::*;
use super::tex::*;
use super::*;

type M4 = [f32; 16];
const ID: M4 = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];
pub const TU: usize = 4;
/// Places of the arrays among the attributes
const NORMAL: usize = 1; const COLOR: usize = 2; const COORD: usize = 3; const PSIZE: usize = 7;
fn mul(a: &M4, b: &M4) -> M4 { std::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum()) }
fn apply(m: &M4, v: [f32; 4]) -> [f32; 4] { std::array::from_fn(|i| (0..4).map(|k| m[k * 4 + i] * v[k]).sum()) }
fn invert(m: &M4) -> Option<M4> {
    let mut a = [[0f64; 8]; 4];
    for r in 0..4 { for c in 0..4 { a[r][c] = m[c * 4 + r] as f64; } a[r][4 + r] = 1.; }
    for c in 0..4 {
        let p = (c..4).max_by(|x, y| a[*x][c].abs().total_cmp(&a[*y][c].abs())).unwrap();
        if a[p][c].abs() < 1e-30 { return None; }
        a.swap(c, p);
        let d = a[c][c];
        for x in a[c].iter_mut() { *x /= d; }
        for r in 0..4 { if r != c { let k = a[r][c]; for x in 0..8 { a[r][x] -= k * a[c][x]; } } }
    }
    Some(std::array::from_fn(|i| a[i % 4][4 + i / 4] as f32))
}
#[derive(Clone, Copy)]
struct Light { on: bool, amb: [f32; 4], dif: [f32; 4], spe: [f32; 4], pos: [f32; 4], dir: [f32; 3], exp: f32, cut: f32, att: [f32; 3] }
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Env { mode: u32, comb: [u32; 2], src: [[u32; 3]; 2], op: [[u32; 3]; 2], scale: [u32; 2] }
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key { light: u8, kind: [u8; 8], colmat: bool, two: bool, fog: u8, alpha: u8, /* kind of picture (0 none, 1 flat, 2 external, 3 cube), what it has (0 all, 1 no alpha, 2 only alpha), how they go together, coordinate of a point instead of its own */ tex: [(u8, u8, Env, bool); TU], flat: bool, clip: u8, point: bool }
pub struct Fixed {
    mode: u32, mv: Vec<M4>, pr: Vec<M4>, tx: [Vec<M4>; TU], client: usize, lighting: bool, lights: [Light; 8], model: [f32; 4], two: bool, mat: [[f32; 4]; 4], shine: f32, colmat: bool,
    fog: bool, fmode: u32, fpar: [f32; 3], fcol: [f32; 4], alpha: bool, afunc: u8, aref: f32, on: [[bool; 3]; TU], env: [Env; TU], ecol: [[f32; 4]; TU], replace: [bool; TU], normalize: bool, clip: [[f32; 4]; 6], clipon: u8, flat: bool, psize: f32, patt: [f32; 3], pmin: f32, pmax: f32, sprite: bool,
    progs: HashMap<Key, Rc<Linked>>, /* what could not be translated: said once, and not tried again at each draw call */ bad: Vec<Key>, last: Option<(Key, Rc<Linked>)>, vals: Vec<u32>, gen: u32, pub crop: HashMap<u32, [i32; 4]>, logic: bool,
}
impl Fixed {
    pub fn new() -> Fixed {
        let l = Light { on: false, amb: [0., 0., 0., 1.], dif: [0., 0., 0., 1.], spe: [0., 0., 0., 1.], pos: [0., 0., 1., 0.], dir: [0., 0., -1.], exp: 0., cut: 180., att: [1., 0., 0.] };
        let mut lights = [l; 8];
        lights[0].dif = [1.; 4];
        lights[0].spe = [1.; 4];
        let env = Env { mode: 0x2100, comb: [0x2100; 2], src: [[0x1702, 0x8578, 0x8576]; 2], op: [[0x300, 0x300, 0x302], [0x302; 3]], scale: [1; 2] };
        Fixed { mode: 0x1700, mv: vec![ID], pr: vec![ID], tx: std::array::from_fn(|_| vec![ID]), client: 0, lighting: false, lights, model: [0.2, 0.2, 0.2, 1.], two: false, mat: [[0.2, 0.2, 0.2, 1.], [0.8, 0.8, 0.8, 1.], [0., 0., 0., 1.], [0., 0., 0., 1.]], shine: 0., colmat: false, fog: false, fmode: 0x800, fpar: [1., 0., 1.], fcol: [0.; 4], alpha: false, afunc: 7, aref: 0., on: [[false; 3]; TU], env: [env; TU], ecol: [[0.; 4]; TU], replace: [false; TU], normalize: false, clip: [[0.; 4]; 6], clipon: 0, flat: false, psize: 1., patt: [1., 0., 0.], pmin: 0., pmax: 1024., sprite: false, progs: HashMap::new(), bad: vec![], last: None, vals: vec![], gen: 0, crop: HashMap::new(), logic: false }
    }
    fn top(&mut self, unit: usize) -> &mut Vec<M4> { match self.mode { 0x1701 => &mut self.pr, 0x1702 => &mut self.tx[unit.min(TU - 1)], _ => &mut self.mv } }
    pub fn enabled(&self, e: u32) -> bool { match e { 0x0b50 => self.lighting, 0x4000..=0x4007 => self.lights[e as usize & 7].on, 0x0b57 => self.colmat, 0x0b60 => self.fog, 0x0bc0 => self.alpha, 0x0ba1 | 0x803a => self.normalize, 0x3000..=0x3005 => self.clipon >> (e & 7) & 1 != 0, 0x8861 => self.sprite, 0x0de1 => self.on[0][0], 0x0bf2 => self.logic, _ => false } }
    pub fn enable(&mut self, e: u32, on: bool, unit: usize) -> bool {
        let u = unit.min(TU - 1);
        match e { 0x0b50 => self.lighting = on, 0x4000..=0x4007 => self.lights[e as usize & 7].on = on, 0x0b57 => self.colmat = on, 0x0b60 => self.fog = on, 0x0bc0 => self.alpha = on, 0x0ba1 | 0x803a => self.normalize = on, 0x3000..=0x3005 => self.clipon = self.clipon & !(1 << (e & 7)) | (on as u8) << (e & 7), 0x8861 => self.sprite = on, 0x0de1 => self.on[u][0] = on, 0x8d65 => self.on[u][1] = on, 0x8513 => self.on[u][2] = on, 0x0bf2 => self.logic = on, 0x0b10 | 0x0b20 | 0x809f | 0x0c60 => {} _ => return false }
        true
    }
}
/// Float values of the state that `glGet` asks for
pub fn ask(c: &Context, e: u32) -> Option<Vec<f32>> {
    let o = c.fixed.as_ref()?;
    let u = c.unit.min(TU - 1);
    Some(match e {
        0x0ba6 => o.mv.last().unwrap().to_vec(), 0x0ba7 => o.pr.last().unwrap().to_vec(), 0x0ba8 => o.tx[u].last().unwrap().to_vec(), 0x0ba0 => vec![o.mode as f32], 0x0ba3 => vec![o.mv.len() as f32], 0x0ba4 => vec![o.pr.len() as f32], 0x0ba5 => vec![o.tx[u].len() as f32], 0x0b00 => c.cur[COLOR].map(f).to_vec(), 0x0b02 => c.cur[NORMAL].map(f)[..3].to_vec(), 0x0b03 => c.cur[COORD + u].map(f).to_vec(),
        0x84e1 => vec![(0x84c0 + o.client) as f32], 0x0bc1 => vec![0x200 as f32 + o.afunc as f32], 0x0bc2 => vec![o.aref], 0x0b11 => vec![o.psize], 0x0b54 => vec![if o.flat { 0x1d00 as f32 } else { 0x1d01 as f32 }], 0x0b66 => o.fcol.to_vec(), 0x0b65 => vec![o.fmode as f32], 0x0b62 => vec![o.fpar[0]], 0x0b63 => vec![o.fpar[1]], 0x0b64 => vec![o.fpar[2]], 0x0b53 => o.model.to_vec(), 0x0b52 => vec![o.two as u32 as f32], 0x0d30 | 0x0d36 => vec![32.], 0x0c50 | 0x0c54 | 0x0c51 | 0x0c52 | 0x0c53 => vec![0x1100 as f32],
        _ => return None,
    })
}

fn comb(k: usize, e: &Env, class: u8) -> String {
    let arg = |a: usize, i: usize| -> String {
        let s = match e.src[a][i] { 0x1702 => format!("t{k}"), 0x8576 => format!("u_e{k}"), 0x8577 => "v_c".into(), 0x8578 => "c".into(), x if (0x84c0..0x84c4).contains(&x) => format!("t{}", x - 0x84c0), _ => "c".into() };
        match (e.op[a][i], a) { (0x300, 0) => format!("{s}.rgb"), (0x301, 0) => format!("(1.0-{s}.rgb)"), (0x302, 0) => format!("vec3({s}.a)"), (0x303, 0) => format!("vec3(1.0-{s}.a)"), (0x303, _) => format!("(1.0-{s}.a)"), _ => format!("{s}.a") }
    };
    if e.mode == 0x8570 {
        let one = |a: usize| -> String {
            let (p, q) = (arg(a, 0), arg(a, 1));
            let half = if a == 0 { "vec3(0.5)" } else { "0.5" };
            let r = match e.comb[a] { 0x1e01 => p, 0x2100 => format!("{p}*{q}"), 0x0104 => format!("{p}+{q}"), 0x8574 => format!("{p}+{q}-{half}"), 0x8575 => format!("mix({q},{p},{})", arg(a, 2)), 0x84e7 => format!("{p}-{q}"), _ => format!("vec3(4.0*dot({p}-{half},{q}-{half}))") };
            if e.scale[a] != 1 { format!("({r})*{}.0", e.scale[a]) } else { r }
        };
        let rgb = one(0);
        if e.comb[0] == 0x86af { return format!("c=clamp(vec4(({rgb}).r),0.0,1.0);"); }
        return format!("c=clamp(vec4({rgb},{}),0.0,1.0);", one(1));
    }
    let t = format!("t{k}");
    match (e.mode, class) {
        (0x1e01, 0) => format!("c={t};"), (0x1e01, 1) => format!("c=vec4({t}.rgb,c.a);"), (0x1e01, _) => format!("c=vec4(c.rgb,{t}.a);"),
        (0x2101, 0) => format!("c=vec4(mix(c.rgb,{t}.rgb,{t}.a),c.a);"), (0x2101, 1) => format!("c=vec4({t}.rgb,c.a);"),
        (0x0be2, 2) => format!("c=vec4(c.rgb,c.a*{t}.a);"), (0x0be2, k2) => format!("c=vec4(mix(c.rgb,u_e{k}.rgb,{t}.rgb),c.a{});", if k2 == 0 { format!("*{t}.a") } else { String::new() }),
        (0x0104, 2) => format!("c=vec4(c.rgb,c.a*{t}.a);"), (0x0104, k2) => format!("c=vec4(clamp(c.rgb+{t}.rgb,0.0,1.0),c.a{});", if k2 == 0 { format!("*{t}.a") } else { String::new() }),
        (_, 1) => format!("c=c*vec4({t}.rgb,1.0);"), (_, 2) => format!("c=c*vec4(1.0,1.0,1.0,{t}.a);"), _ => format!("c=c*{t};"),
    }
}
fn shaders(k: &Key) -> (String, String) {
    use std::fmt::Write;
    let (mut v, mut m) = (String::from("attribute vec4 a_p;attribute vec3 a_n;attribute vec4 a_c;attribute float a_s;uniform mat4 u_mvp;uniform mat4 u_mv;uniform mat4 u_nm;varying vec4 v_c;"), String::from("void main(){gl_Position=u_mvp*a_p;"));
    let mut fr = String::from("precision highp float;varying vec4 v_c;");
    let mut g = String::from("void main(){vec4 c=v_c;");
    let eye = k.light != 0 || k.fog != 0 || k.clip != 0 || k.point;
    if eye { m += "vec4 e=u_mv*a_p;"; }
    if k.light != 0 {
        v += "uniform vec4 u_ma;uniform vec4 u_md;uniform vec4 u_ms;uniform vec4 u_me;uniform vec4 u_mm;uniform float u_sh;uniform float u_no;";
        m += if k.colmat { "vec4 ma=a_c;vec4 md=a_c;" } else { "vec4 ma=u_ma;vec4 md=u_md;" };
        m += "vec3 n=mat3(u_nm[0].xyz,u_nm[1].xyz,u_nm[2].xyz)*a_n;if(u_no>0.5)n=normalize(n);vec3 s=u_me.rgb+ma.rgb*u_mm.rgb;vec3 p=e.xyz/e.w;";
        for i in 0..8 {
            if k.light >> i & 1 == 0 { continue; }
            let _ = write!(v, "uniform vec4 l_a{i};uniform vec4 l_d{i};uniform vec4 l_s{i};uniform vec4 l_p{i};uniform vec4 l_q{i};uniform vec4 l_k{i};");
            let _ = write!(m, "{{float t=1.0;vec3 l;");
            if k.kind[i] == 0 { let _ = write!(m, "l=normalize(l_p{i}.xyz);"); } else { let _ = write!(m, "l=l_p{i}.xyz-p;float d=length(l);l=l/max(d,0.00001);t=1.0/(l_k{i}.x+l_k{i}.y*d+l_k{i}.z*d*d);"); }
            if k.kind[i] == 2 { let _ = write!(m, "float w=dot(-l,normalize(l_q{i}.xyz));t=w<l_k{i}.w?0.0:t*pow(max(w,0.0),l_q{i}.w);"); }
            let _ = write!(m, "float a=max(dot(n,l),0.0);vec3 h=normalize(l+vec3(0.0,0.0,1.0));s+=t*(ma.rgb*l_a{i}.rgb+a*md.rgb*l_d{i}.rgb+(a>0.0?pow(max(dot(n,h),0.0),u_sh):0.0)*u_ms.rgb*l_s{i}.rgb);}}");
        }
        m += "v_c=vec4(clamp(s,0.0,1.0),md.a);";
    } else { m += "v_c=a_c;"; }
    for (i, (kind, class, env, point)) in k.tex.iter().enumerate() {
        if *kind == 0 { continue; }
        let _ = write!(fr, "uniform vec4 u_e{i};");
        let sampler = match kind { 2 => "samplerExternalOES", 3 => "samplerCube", _ => "sampler2D" };
        let _ = write!(fr, "uniform {sampler} s{i};");
        if *point { let _ = write!(g, "vec4 t{i}=texture2D(s{i},gl_PointCoord);"); }
        else { let n = if *kind == 3 { "vec3" } else { "vec2" }; let sw = if *kind == 3 { "xyz" } else { "xy" }; let _ = write!(v, "attribute vec4 a_t{i};uniform mat4 u_t{i};varying {n} v_t{i};"); let _ = write!(m, "v_t{i}=(u_t{i}*a_t{i}).{sw};"); let _ = write!(fr, "varying {n} v_t{i};"); let _ = write!(g, "vec4 t{i}={}(s{i},v_t{i});", if *kind == 3 { "textureCube" } else { "texture2D" }); }
        g += &comb(i, env, *class);
    }
    if k.alpha != 7 { fr += "uniform float u_ref;"; g += match k.alpha { 0 => "discard;", 1 => "if(!(c.a<u_ref))discard;", 2 => "if(abs(c.a-u_ref)>0.002)discard;", 3 => "if(!(c.a<=u_ref))discard;", 4 => "if(!(c.a>u_ref))discard;", 5 => "if(abs(c.a-u_ref)<=0.002)discard;", _ => "if(!(c.a>=u_ref))discard;" }; }
    if k.fog != 0 { v += "varying float v_f;"; m += "v_f=abs(e.z);"; fr += "varying float v_f;uniform vec4 u_fc;uniform vec4 u_fp;"; g += match k.fog { 1 => "float o=(u_fp.z-v_f)/(u_fp.z-u_fp.y);", 2 => "float o=exp(-u_fp.x*v_f);", _ => "float o=u_fp.x*v_f;o=exp(-o*o);" }; g += "c.rgb=mix(u_fc.rgb,c.rgb,clamp(o,0.0,1.0));"; }
    for i in 0..6 { if k.clip >> i & 1 != 0 { let _ = write!(v, "uniform vec4 u_k{i};varying float v_k{i};"); let _ = write!(m, "v_k{i}=dot(u_k{i},e);"); let _ = write!(fr, "varying float v_k{i};"); let _ = write!(g, "if(v_k{i}<0.0)discard;"); } }
    if k.point { v += "uniform vec4 u_ps;uniform vec2 u_pr;"; m += "float d=length(e.xyz);gl_PointSize=clamp(a_s*sqrt(1.0/(u_ps.x+u_ps.y*d+u_ps.z*d*d)),u_pr.x,u_pr.y);"; }
    v += &m;
    v += "}";
    fr += &g;
    fr += "gl_FragColor=c;}";
    // one colour for a whole triangle
    if k.flat { let es3 = |s: &str, frag: bool| format!("#version 300 es\n{}{}", if frag { "precision highp float;out vec4 o_c;\n" } else { "" }, s.replace("precision highp float;", "").replace("attribute", "in").replace("varying vec4 v_c", if frag { "flat in vec4 v_c" } else { "flat out vec4 v_c" }).replace("varying", if frag { "in" } else { "out" }).replace("texture2D(", "texture(").replace("textureCube(", "texture(").replace("gl_FragColor", "o_c")); return (es3(&v, false), es3(&fr, true)); }
    (v, fr)
}
/// The program for the state as it is, and its values
pub fn program(c: &mut Context) -> Option<(Rc<Linked>, &'static [u32], u32, u32)> {
    let arrays = c.v().at;
    let o: &'static mut Fixed = unsafe { &mut *(c.fixed.as_mut().unwrap().as_mut() as *mut Fixed) };
    // sizes of points, and colours without an array, come from the state
    if !arrays[PSIZE].on { c.cur[PSIZE] = [b(o.psize), 0, 0, 0]; }
    if c.dirty || o.last.is_none() {
        let none = Env { mode: 0, comb: [0; 2], src: [[0; 3]; 2], op: [[0; 3]; 2], scale: [0; 2] };
        let mut k = Key { light: 0, kind: [0; 8], colmat: false, two: false, fog: 0, alpha: 7, tex: [(0, 0, none, false); TU], flat: o.flat, clip: o.clipon, point: false };
        if o.lighting { for (i, l) in o.lights.iter().enumerate() { if l.on { k.light |= 1 << i; k.kind[i] = if l.pos[3] == 0. { 0 } else if l.cut >= 180. { 1 } else { 2 }; } } if k.light == 0 { k.light = 1; k.kind[0] = 0; } k.colmat = o.colmat; }
        if o.fog { k.fog = match o.fmode { 0x2601 => 1, 0x800 => 2, _ => 3 }; }
        if o.alpha { k.alpha = o.afunc; }
        for u in 0..TU {
            let on = o.on[u];
            let (kind, unit) = if on[2] { (3, 1) } else if on[1] { (2, 4) } else if on[0] { (1, 0) } else { continue };
            let n = c.units[u][unit];
            let n = c.known(n, unit);
            let t = &c.s().tex[&n];
            // a texture without a picture is as good as switched off
            let class = match t.level(t.base, 0) { Some(l) => match l.f { F::A8 => 2, x if x.alpha() => 0, _ => 1 }, None if t.dim == Dim::Ext && t.yuv.is_some() => 1, None => continue };
            let mut e = o.env[u];
            if e.mode != 0x8570 { e = Env { mode: e.mode, ..none }; }
            k.tex[u] = (kind, class, e, o.sprite && o.replace[u]);
        }
        k.point = true && (o.patt != [1., 0., 0.] || arrays[PSIZE].on || o.psize != 1. || o.sprite);
        if o.last.as_ref().map_or(true, |l| l.0 != k) {
            let ln = match o.progs.get(&k) { Some(l) => l.clone(), None if o.bad.contains(&k) => return None, None => {
                let (vs, fs) = shaders(&k);
                let bound = [("a_p", 0), ("a_n", 1), ("a_c", 2), ("a_t0", 3), ("a_t1", 4), ("a_t2", 5), ("a_t3", 6), ("a_s", 7)].iter().map(|(n, l)| (n.to_string(), *l)).collect();
                let l = compile_shader(&vs, false, 4).and_then(|v| compile_shader(&fs, true, 4).and_then(|f| link(&v, &f, &bound, &[])));
                match l { Ok(l) => { let l = Rc::new(l); o.progs.insert(k.clone(), l.clone()); l } Err(e) => { c.labels.push(format!("fixed function: {e}\n{vs}\n{fs}")); o.bad.push(k); return None; } }
            } };
            o.last = Some((k, ln));
            o.gen = o.gen.wrapping_add(1);
        }
        let ln = &o.last.as_ref().unwrap().1;
        let mv = *o.mv.last().unwrap();
        let mvp = mul(o.pr.last().unwrap(), &mv);
        let inv = invert(&mv).unwrap_or(ID);
        // the inverse, turned over
        let nm: M4 = std::array::from_fn(|i| inv[i % 4 * 4 + i / 4]);
        let mut vals = vec![0u32; ln.nuni];
        for u in &ln.unis {
            let at = u.at as usize;
            let mut put = |v: &[f32]| for (k, x) in v.iter().enumerate() { if k < u.ty.size() { vals[at + k] = b(*x); } };
            let i = u.name.as_bytes().last().map_or(0, |c| c.wrapping_sub(b'0') as usize);
            match &u.name[..] {
                "u_mvp" => put(&mvp), "u_mv" => put(&mv), "u_nm" => put(&nm), "u_ma" => put(&o.mat[0]), "u_md" => put(&o.mat[1]), "u_ms" => put(&o.mat[2]), "u_me" => put(&o.mat[3]), "u_mm" => put(&o.model), "u_sh" => put(&[o.shine]), "u_no" => put(&[o.normalize as u32 as f32]), "u_ref" => put(&[o.aref]), "u_fc" => put(&o.fcol), "u_fp" => put(&o.fpar), "u_ps" => put(&o.patt), "u_pr" => put(&[o.pmin.max(1.), o.pmax]),
                n => match &n[..n.len() - 1] {
                    "u_t" => put(o.tx[i].last().unwrap()), "u_e" => put(&o.ecol[i]), "s" => vals[at] = i as u32, "u_k" => put(&o.clip[i]),
                    "l_a" => put(&o.lights[i].amb), "l_d" => put(&o.lights[i].dif), "l_s" => put(&o.lights[i].spe), "l_p" => put(&o.lights[i].pos), "l_q" => { let l = &o.lights[i]; put(&[l.dir[0], l.dir[1], l.dir[2], l.exp]) } "l_k" => { let l = &o.lights[i]; put(&[l.att[0], l.att[1], l.att[2], l.cut.to_radians().cos()]) } _ => {}
                },
            }
        }
        if vals != o.vals { o.vals = vals; o.gen = o.gen.wrapping_add(1); }
    }
    let l = o.last.as_ref().unwrap();
    Some((l.1.clone(), &o.vals, u32::MAX, o.gen))
}

// ---- the functions ----
macro_rules! st { ($c:ident) => { match $c.fixed.as_mut() { Some(o) => { $c.dirty = true; o } None => return $c.fail(INVALID_OPERATION) } } }
fn x(v: i32) -> f32 { v as f32 / 65536. }
fn fv(p: u64, n: usize, fixed: bool) -> [f32; 4] { std::array::from_fn(|k| if k < n { let v = r32(p, k); if fixed { x(v as i32) } else { f(v) } } else { 0. }) }
fn change(c: &mut Context, m: M4) -> u64 { let u = c.unit; let o = st!(c); let t = o.top(u).last_mut().unwrap(); *t = mul(t, &m); 0 }
fn load(c: &mut Context, m: M4) -> u64 { let u = c.unit; let o = st!(c); *o.top(u).last_mut().unwrap() = m; 0 }
fn mat(p: u64, fixed: bool) -> M4 { std::array::from_fn(|k| { let v = r32(p, k); if fixed { x(v as i32) } else { f(v) } }) }
fn frustum(c: &mut Context, v: [f32; 6]) -> u64 { let [l, r, bo, t, n, fa] = v; if n <= 0. || fa <= 0. || l == r || bo == t || n == fa { return c.fail(INVALID_VALUE); } change(c, [2. * n / (r - l), 0., 0., 0., 0., 2. * n / (t - bo), 0., 0., (r + l) / (r - l), (t + bo) / (t - bo), -(fa + n) / (fa - n), -1., 0., 0., -2. * fa * n / (fa - n), 0.]) }
fn ortho(c: &mut Context, v: [f32; 6]) -> u64 { let [l, r, bo, t, n, fa] = v; if l == r || bo == t || n == fa { return c.fail(INVALID_VALUE); } change(c, [2. / (r - l), 0., 0., 0., 0., 2. / (t - bo), 0., 0., 0., 0., -2. / (fa - n), 0., -(r + l) / (r - l), -(t + bo) / (t - bo), -(fa + n) / (fa - n), 1.]) }
fn rotate(c: &mut Context, a: f32, x: f32, y: f32, z: f32) -> u64 { let l = (x * x + y * y + z * z).sqrt(); if l == 0. { return 0; } let (x, y, z) = (x / l, y / l, z / l); let (s, k) = { let a = (a as f64).to_radians(); (a.sin() as f32, a.cos() as f32) }; let q = 1. - k; change(c, [x * x * q + k, y * x * q + z * s, x * z * q - y * s, 0., x * y * q - z * s, y * y * q + k, y * z * q + x * s, 0., x * z * q + y * s, y * z * q - x * s, z * z * q + k, 0., 0., 0., 0., 1.]) }
fn scale(c: &mut Context, x: f32, y: f32, z: f32) -> u64 { change(c, [x, 0., 0., 0., 0., y, 0., 0., 0., 0., z, 0., 0., 0., 0., 1.]) }
fn translate(c: &mut Context, x: f32, y: f32, z: f32) -> u64 { change(c, [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., x, y, z, 1.]) }
fn cur(c: &mut Context, k: usize, v: [f32; 4]) -> u64 { c.cur[k] = v.map(b); 0 }
fn light(c: &mut Context, l: u32, e: u32, v: [f32; 4]) -> u64 {
    let i = l.wrapping_sub(0x4000) as usize;
    if i > 7 { return c.fail(INVALID_ENUM); }
    let o = st!(c);
    let mv = *o.mv.last().unwrap();
    let l = &mut o.lights[i];
    match e { 0x1200 => l.amb = v, 0x1201 => l.dif = v, 0x1202 => l.spe = v, 0x1203 => l.pos = apply(&mv, v), 0x1204 => { let d = apply(&mv, [v[0], v[1], v[2], 0.]); l.dir = [d[0], d[1], d[2]]; } 0x1205 => l.exp = v[0], 0x1206 => l.cut = v[0], 0x1207 => l.att[0] = v[0], 0x1208 => l.att[1] = v[0], 0x1209 => l.att[2] = v[0], _ => return c.fail(INVALID_ENUM) }
    0
}
fn material(c: &mut Context, e: u32, v: [f32; 4]) -> u64 { let o = st!(c); match e { 0x1200 => o.mat[0] = v, 0x1201 => o.mat[1] = v, 0x1602 => { o.mat[0] = v; o.mat[1] = v; } 0x1202 => o.mat[2] = v, 0x1600 => o.mat[3] = v, 0x1601 => o.shine = v[0], _ => return c.fail(INVALID_ENUM) } 0 }
fn model(c: &mut Context, e: u32, v: [f32; 4]) -> u64 { let o = st!(c); match e { 0x0b53 => o.model = v, 0x0b52 => o.two = v[0] != 0., _ => return c.fail(INVALID_ENUM) } 0 }
fn fog(c: &mut Context, e: u32, v: [f32; 4]) -> u64 { let o = st!(c); match e { 0x0b65 => o.fmode = v[0] as u32, 0x0b62 => o.fpar[0] = v[0], 0x0b63 => o.fpar[1] = v[0], 0x0b64 => o.fpar[2] = v[0], 0x0b66 => o.fcol = v, _ => return c.fail(INVALID_ENUM) } 0 }
fn env(c: &mut Context, t: u32, e: u32, v: [f32; 4]) -> u64 {
    let u = c.unit.min(TU - 1);
    let o = st!(c);
    let i = v[0] as u32;
    if t == 0x8861 { o.replace[u] = i != 0; return 0; }
    let q = &mut o.env[u];
    match e { 0x2200 => q.mode = i, 0x2201 => o.ecol[u] = v, 0x8571 => q.comb[0] = i, 0x8572 => q.comb[1] = i, 0x8580..=0x8582 => q.src[0][e as usize & 3] = i, 0x8588..=0x858a => q.src[1][e as usize & 3] = i, 0x8590..=0x8592 => q.op[0][e as usize & 3] = i, 0x8598..=0x859a => q.op[1][e as usize & 3] = i, 0x8573 => q.scale[0] = i, 0x0d1c => q.scale[1] = i, 0x8501 => {} _ => return c.fail(INVALID_ENUM) }
    0
}
fn count(e: u32) -> usize { match e { 0x1200 | 0x1201 | 0x1202 | 0x1203 | 0x1600 | 0x1602 | 0x0b53 | 0x0b66 | 0x2201 => 4, 0x1204 | 0x8129 => 3, _ => 1 } }
/// Is it a number of its own, even where everything else is fixed point?
fn plain(e: u32) -> bool { matches!(e, 0x0b65 | 0x2200 | 0x8571 | 0x8572 | 0x8580..=0x859a | 0x8862 | 0x0b52) }
fn xv(e: u32, v: u32) -> f32 { if plain(e) { v as f32 } else { x(v as i32) } }
fn xvs(e: u32, p: u64) -> [f32; 4] { std::array::from_fn(|k| if k < count(e) { xv(e, r32(p, k)) } else { 0. }) }
fn array(c: &mut Context, i: usize, n: u32, ty: u32, norm: bool, stride: u32, p: u64) -> u64 { let buf = c.arr; let a = &mut c.v().at[i]; *a = Attrib { on: a.on, n: n as u8, ty, norm, stride, ptr: p, buf, ..Default::default() }; 0 }
fn client(c: &mut Context, e: u32, on: bool) -> u64 { let u = match c.fixed.as_ref() { Some(o) => o.client, None => return c.fail(INVALID_OPERATION) }; let i = match e { 0x8074 => 0, 0x8075 => NORMAL, 0x8076 => COLOR, 0x8078 => COORD + u, 0x8b9c => PSIZE, _ => return c.fail(INVALID_ENUM) }; c.v().at[i].on = on; c.dirty = true; 0 }
fn points(c: &mut Context, e: u32, v: [f32; 4]) -> u64 { let o = st!(c); match e { 0x8126 => o.pmin = v[0], 0x8127 => o.pmax = v[0], 0x8128 => {} 0x8129 => o.patt = [v[0], v[1], v[2]], _ => return c.fail(INVALID_ENUM) } 0 }
/// A rectangle of the window with a part of a texture, without any matrices
fn draw_tex(c: &mut Context, v: [f32; 5]) -> u64 {
    let [px, py, pz, w, h] = v;
    if c.fixed.is_none() { return c.fail(INVALID_OPERATION); }
    let (vw, vh) = match c.complete(c.fd) { Ok(s) => s, Err(_) => return c.fail(INVALID_FRAMEBUFFER) };
    let old = (c.v().clone(), c.view, c.arr, c.cull);
    let z = pz.clamp(0., 1.) * 2. - 1.;
    let g = |x: f32, s: i32| x / s as f32 * 2. - 1.;
    let pos: [f32; 16] = [g(px, vw), g(py, vh), z, 1., g(px + w, vw), g(py, vh), z, 1., g(px, vw), g(py + h, vh), z, 1., g(px + w, vw), g(py + h, vh), z, 1.];
    let mut uv = [[0f32; 8]; TU];
    for u in 0..TU { let n = c.units[u][0]; let n = c.known(n, 0); if let Some(l) = c.s().tex[&n].level(0, 0) { let (tw, th) = (l.w as f32, l.h as f32); let r = c.fixed.as_ref().unwrap().crop.get(&n).copied().unwrap_or([0, 0, l.w as i32, l.h as i32]).map(|v| v as f32); let (a, b, d, e) = (r[0] / tw, r[1] / th, (r[0] + r[2]) / tw, (r[1] + r[3]) / th); uv[u] = [a, b, d, b, a, e, d, e]; } }
    let o = c.fixed.as_mut().unwrap();
    let keep = (std::mem::replace(&mut o.mv, vec![ID]), std::mem::replace(&mut o.pr, vec![ID]), std::mem::replace(&mut o.tx, std::array::from_fn(|_| vec![ID])), std::mem::replace(&mut o.lighting, false));
    c.arr = 0;
    c.view = [0, 0, vw, vh];
    c.cull = false;
    let a = &mut c.v().at;
    for x in a.iter_mut() { x.on = false; }
    a[0] = Attrib { on: true, n: 4, ptr: pos.as_ptr() as usize as u64, ..Default::default() };
    for u in 0..TU { a[COORD + u] = Attrib { on: true, n: 2, ptr: uv[u].as_ptr() as usize as u64, ..Default::default() }; }
    c.dirty = true;
    draw(c, 5, Source::Arrays(0), 4, 1, 0, 0);
    let o = c.fixed.as_mut().unwrap();
    (o.mv, o.pr, o.tx, o.lighting) = keep;
    (*c.v(), c.view, c.arr, c.cull) = old;
    c.dirty = true;
    0
}
macro_rules! six { ($f:ident, $x:expr) => { |c, a| { let v = std::array::from_fn(|k| if $x { x(a.n(k)) } else { a.f[k] }); $f(c, v) } } }

pub static API: &[(&str, Fun)] = &[
    ("glMatrixMode", |c, a| { let m = a.u(0); if !(0x1700..=0x1702).contains(&m) { return c.fail(INVALID_ENUM); } let o = st!(c); o.mode = m; 0 }), ("glLoadIdentity", |c, _| load(c, ID)), ("glLoadMatrixf", |c, a| load(c, mat(a.p(0), false))), ("glLoadMatrixx", |c, a| load(c, mat(a.p(0), true))), ("glMultMatrixf", |c, a| change(c, mat(a.p(0), false))), ("glMultMatrixx", |c, a| change(c, mat(a.p(0), true))),
    ("glPushMatrix", |c, _| { let u = c.unit; let o = st!(c); let s = o.top(u); if s.len() >= 32 { return c.fail(0x503); } let m = *s.last().unwrap(); s.push(m); 0 }), ("glPopMatrix", |c, _| { let u = c.unit; let o = st!(c); let s = o.top(u); if s.len() < 2 { return c.fail(0x504); } s.pop(); 0 }),
    ("glFrustumf", six!(frustum, false)), ("glFrustumx", six!(frustum, true)), ("glOrthof", six!(ortho, false)), ("glOrthox", six!(ortho, true)),
    ("glRotatef", |c, a| rotate(c, a.f[0], a.f[1], a.f[2], a.f[3])), ("glRotatex", |c, a| rotate(c, x(a.n(0)), x(a.n(1)), x(a.n(2)), x(a.n(3)))), ("glScalef", |c, a| scale(c, a.f[0], a.f[1], a.f[2])), ("glScalex", |c, a| scale(c, x(a.n(0)), x(a.n(1)), x(a.n(2)))), ("glTranslatef", |c, a| translate(c, a.f[0], a.f[1], a.f[2])), ("glTranslatex", |c, a| translate(c, x(a.n(0)), x(a.n(1)), x(a.n(2)))),
    ("glColor4f", |c, a| cur(c, COLOR, [a.f[0], a.f[1], a.f[2], a.f[3]])), ("glColor4x", |c, a| cur(c, COLOR, [x(a.n(0)), x(a.n(1)), x(a.n(2)), x(a.n(3))])), ("glColor4ub", |c, a| cur(c, COLOR, std::array::from_fn(|k| (a.u(k) & 255) as f32 / 255.))), ("glNormal3f", |c, a| cur(c, NORMAL, [a.f[0], a.f[1], a.f[2], 1.])), ("glNormal3x", |c, a| cur(c, NORMAL, [x(a.n(0)), x(a.n(1)), x(a.n(2)), 1.])),
    ("glMultiTexCoord4f", |c, a| { let u = (a.u(0) as usize & 31).min(TU - 1); cur(c, COORD + u, [a.f[0], a.f[1], a.f[2], a.f[3]]) }), ("glMultiTexCoord4x", |c, a| { let u = (a.u(0) as usize & 31).min(TU - 1); cur(c, COORD + u, [x(a.n(1)), x(a.n(2)), x(a.n(3)), x(a.n(4))]) }),
    ("glClientActiveTexture", |c, a| { let u = a.u(0).wrapping_sub(0x84c0) as usize; if u >= TU { return c.fail(INVALID_ENUM); } let o = st!(c); o.client = u; 0 }), ("glEnableClientState", |c, a| client(c, a.u(0), true)), ("glDisableClientState", |c, a| client(c, a.u(0), false)),
    ("glVertexPointer", |c, a| array(c, 0, a.u(0), a.u(1), false, a.u(2), a.p(3))), ("glNormalPointer", |c, a| array(c, NORMAL, 3, a.u(0), true, a.u(1), a.p(2))), ("glColorPointer", |c, a| array(c, COLOR, a.u(0), a.u(1), a.u(1) != 0x1406 && a.u(1) != 0x140c, a.u(2), a.p(3))), ("glTexCoordPointer", |c, a| { let u = st!(c).client; array(c, COORD + u, a.u(0), a.u(1), false, a.u(2), a.p(3)) }), ("glPointSizePointerOES", |c, a| array(c, PSIZE, 1, a.u(0), false, a.u(1), a.p(2))),
    ("glLightf", |c, a| light(c, a.u(0), a.u(1), [a.f[0], 0., 0., 0.])), ("glLightx", |c, a| light(c, a.u(0), a.u(1), [x(a.n(2)), 0., 0., 0.])), ("glLightfv", |c, a| light(c, a.u(0), a.u(1), fv(a.p(2), count(a.u(1)), false))), ("glLightxv", |c, a| light(c, a.u(0), a.u(1), fv(a.p(2), count(a.u(1)), true))),
    ("glMaterialf", |c, a| material(c, a.u(1), [a.f[0], 0., 0., 0.])), ("glMaterialx", |c, a| material(c, a.u(1), [x(a.n(2)), 0., 0., 0.])), ("glMaterialfv", |c, a| material(c, a.u(1), fv(a.p(2), count(a.u(1)), false))), ("glMaterialxv", |c, a| material(c, a.u(1), fv(a.p(2), count(a.u(1)), true))),
    ("glLightModelf", |c, a| model(c, a.u(0), [a.f[0], 0., 0., 0.])), ("glLightModelx", |c, a| model(c, a.u(0), [xv(a.u(0), a.u(1)), 0., 0., 0.])), ("glLightModelfv", |c, a| model(c, a.u(0), fv(a.p(1), count(a.u(0)), false))), ("glLightModelxv", |c, a| model(c, a.u(0), xvs(a.u(0), a.p(1)))),
    ("glFogf", |c, a| fog(c, a.u(0), [a.f[0], 0., 0., 0.])), ("glFogx", |c, a| fog(c, a.u(0), [xv(a.u(0), a.u(1)), 0., 0., 0.])), ("glFogfv", |c, a| fog(c, a.u(0), fv(a.p(1), count(a.u(0)), false))), ("glFogxv", |c, a| fog(c, a.u(0), xvs(a.u(0), a.p(1)))),
    ("glTexEnvf", |c, a| env(c, a.u(0), a.u(1), [a.f[0], 0., 0., 0.])), ("glTexEnvi", |c, a| env(c, a.u(0), a.u(1), [a.n(2) as f32, 0., 0., 0.])), ("glTexEnvx", |c, a| env(c, a.u(0), a.u(1), [xv(a.u(1), a.u(2)), 0., 0., 0.])), ("glTexEnvfv", |c, a| env(c, a.u(0), a.u(1), fv(a.p(2), count(a.u(1)), false))), ("glTexEnviv", |c, a| { let p = a.p(2); let v = std::array::from_fn(|k| if k < count(a.u(1)) { r32(p, k) as i32 as f32 / if a.u(1) == 0x2201 { 2147483647. } else { 1. } } else { 0. }); env(c, a.u(0), a.u(1), v) }), ("glTexEnvxv", |c, a| env(c, a.u(0), a.u(1), xvs(a.u(1), a.p(2)))),
    ("glAlphaFunc", |c, a| { let o = st!(c); o.afunc = a.u(0) as u8 & 7; o.aref = a.f[0].clamp(0., 1.); 0 }), ("glAlphaFuncx", |c, a| { let o = st!(c); o.afunc = a.u(0) as u8 & 7; o.aref = x(a.n(1)).clamp(0., 1.); 0 }), ("glShadeModel", |c, a| { let o = st!(c); o.flat = a.u(0) == 0x1d00; 0 }), ("glLogicOp", |_, _| 0),
    ("glPointSize", |c, a| { let v = a.f[0]; if !(v > 0.) { return c.fail(INVALID_VALUE); } let o = st!(c); o.psize = v; 0 }), ("glPointSizex", |c, a| { let v = x(a.n(0)); if v <= 0. { return c.fail(INVALID_VALUE); } let o = st!(c); o.psize = v; 0 }), ("glPointParameterf", |c, a| points(c, a.u(0), [a.f[0], 0., 0., 0.])), ("glPointParameterx", |c, a| points(c, a.u(0), [x(a.n(1)), 0., 0., 0.])), ("glPointParameterfv", |c, a| points(c, a.u(0), fv(a.p(1), count(a.u(0)), false))), ("glPointParameterxv", |c, a| points(c, a.u(0), fv(a.p(1), count(a.u(0)), true))),
    ("glClipPlanef", |c, a| { let v = fv(a.p(1), 4, false); plane(c, a.u(0), v) }), ("glClipPlanex", |c, a| { let v = fv(a.p(1), 4, true); plane(c, a.u(0), v) }),
    ("glClearColorx", |c, a| { c.clear = std::array::from_fn(|k| x(a.n(k))); 0 }), ("glClearDepthx", |c, a| { c.zclear = x(a.n(0)).clamp(0., 1.); 0 }), ("glDepthRangex", |c, a| { c.near = x(a.n(0)).clamp(0., 1.); c.far = x(a.n(1)).clamp(0., 1.); 0 }), ("glLineWidthx", |c, a| { c.line = x(a.n(0)); 0 }), ("glPolygonOffsetx", |c, a| { c.poly = (x(a.n(0)), x(a.n(1))); c.dirty = true; 0 }), ("glSampleCoveragex", |_, _| 0),
    ("glTexParameterx", |c, a| { let k = A { i: std::array::from_fn(|k| if k < 3 { a.i[k] } else { 0 }), ..Default::default() }; super::api::call(c, super::api::find("glTexParameteri").unwrap(), &k) }),
    ("glDrawTexfOES", |c, a| draw_tex(c, std::array::from_fn(|k| a.f[k]))), ("glDrawTexiOES", |c, a| draw_tex(c, std::array::from_fn(|k| a.n(k) as f32))), ("glDrawTexsOES", |c, a| draw_tex(c, std::array::from_fn(|k| a.n(k) as i16 as f32))), ("glDrawTexxOES", |c, a| draw_tex(c, std::array::from_fn(|k| x(a.n(k))))), ("glDrawTexfvOES", |c, a| draw_tex(c, std::array::from_fn(|k| f(r32(a.p(0), k))))), ("glDrawTexivOES", |c, a| draw_tex(c, std::array::from_fn(|k| r32(a.p(0), k) as i32 as f32))),
    ("glGetPointerv", |c, a| { let u = c.fixed.as_ref().map_or(0, |o| o.client); let k = match a.u(0) { 0x808e => 0, 0x808f => NORMAL, 0x8090 => COLOR, 0x8092 => COORD + u, 0x898c => PSIZE, _ => return c.fail(INVALID_ENUM) }; let p = c.v().at[k].ptr; w32(a.p(1), 0, p as u32); w32(a.p(1), 1, (p >> 32) as u32); 0 }),
    ("glGetTexEnviv", |c, a| { let u = c.unit.min(TU - 1); if let Some(o) = &c.fixed { let e = &o.env[u]; w32(a.p(2), 0, match a.u(1) { 0x2200 => e.mode, 0x8571 => e.comb[0], 0x8572 => e.comb[1], _ => 0 }); } 0 }), ("glGetTexEnvfv", |c, a| { let u = c.unit.min(TU - 1); if let Some(o) = &c.fixed { if a.u(1) == 0x2201 { for k in 0..4 { w32(a.p(2), k, b(o.ecol[u][k])); } } else { w32(a.p(2), 0, b(o.env[u].mode as f32)); } } 0 }),
    ("glGetLightfv", |c, a| { if let Some(o) = &c.fixed { let l = &o.lights[a.u(0) as usize & 7]; let v: Vec<f32> = match a.u(1) { 0x1200 => l.amb.to_vec(), 0x1201 => l.dif.to_vec(), 0x1202 => l.spe.to_vec(), 0x1203 => l.pos.to_vec(), 0x1204 => l.dir.to_vec(), 0x1205 => vec![l.exp], 0x1206 => vec![l.cut], k => vec![l.att[(k as usize - 0x1207).min(2)]] }; for (k, x) in v.iter().enumerate() { w32(a.p(2), k, b(*x)); } } 0 }), ("glGetMaterialfv", |c, a| { if let Some(o) = &c.fixed { let v: Vec<f32> = match a.u(1) { 0x1200 => o.mat[0].to_vec(), 0x1201 => o.mat[1].to_vec(), 0x1202 => o.mat[2].to_vec(), 0x1600 => o.mat[3].to_vec(), _ => vec![o.shine] }; for (k, x) in v.iter().enumerate() { w32(a.p(2), k, b(*x)); } } 0 }), ("glGetClipPlanef", |c, a| { if let Some(o) = &c.fixed { for k in 0..4 { w32(a.p(1), k, b(o.clip[(a.u(0) as usize & 7).min(5)][k])); } } 0 }),
];
fn plane(c: &mut Context, e: u32, v: [f32; 4]) -> u64 { let i = e.wrapping_sub(0x3000) as usize; if i > 5 { return c.fail(INVALID_ENUM); } let o = st!(c); let inv = invert(o.mv.last().unwrap()).unwrap_or(ID); o.clip[i] = std::array::from_fn(|k| (0..4).map(|r| v[r] * inv[k * 4 + r]).sum()); 0 }
