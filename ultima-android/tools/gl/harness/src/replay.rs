//! Plays what `TINYDROID_GL=record=FILE` wrote down, on Mesa and on our own renderer, and compares the pictures.
use crate::both::Gl;
use gl::*;
use std::collections::HashMap;

extern "C" { fn clock_gettime(k: i32, t: *mut [i64; 2]) -> i32; }
/// Time that the processor worked for us, whatever else goes on
fn cpu() -> u64 { let mut t = [0i64; 2]; unsafe { clock_gettime(2, &mut t) }; t[0] as u64 * 1_000_000_000 + t[1] as u64 }
struct R { d: Vec<u8>, p: usize }
impl R {
    fn b(&mut self) -> u8 { self.p += 1; self.d[self.p - 1] }
    fn u32(&mut self) -> u32 { self.p += 4; u32::from_le_bytes(self.d[self.p - 4..self.p].try_into().unwrap()) }
    fn u64(&mut self) -> u64 { self.p += 8; u64::from_le_bytes(self.d[self.p - 8..self.p].try_into().unwrap()) }
    fn s(&mut self, n: usize) -> &'static [u8] { self.p += n; if self.p > self.d.len() { self.p = self.d.len(); return &[]; } let s: &[u8] = &self.d[self.p - n..self.p]; unsafe { &*(s as *const [u8]) } }
}
/// Names of one side: (kind, recorded) -> own. Kinds: t b f r v s q x shader/program = p, uniforms (program << 32 | location)
struct Side { gl: Gl, m: HashMap<(char, u64), u64>, prog: u64, keep: Vec<Vec<u8>>, att: HashMap<u64, Vec<(String, i64)>> }
fn kind(n: &str) -> char { for (k, c) in [("Textures", 't'), ("Buffers", 'b'), ("Framebuffers", 'f'), ("Renderbuffers", 'r'), ("VertexArrays", 'v'), ("Samplers", 's'), ("Queries", 'q'), ("TransformFeedbacks", 'x')] { if n.contains(k) { return if k == "Buffers" && n.contains("Framebuffers") { 'f' } else if k == "Buffers" && n.contains("Renderbuffers") { 'r' } else { c }; } } '?' }
impl Side {
    fn new(gl: Gl) -> Side { Side { gl, m: HashMap::new(), prog: 0, keep: vec![], att: HashMap::new() } }
    fn of(&self, k: char, n: u64) -> u64 { if n == 0 { 0 } else { self.m.get(&(k, n)).copied().unwrap_or(n) } }
    fn call(&mut self, n: &str, ret: u64, mut a: Vec<u64>, f: &[f32], blobs: &[(u8, &'static [u8])]) {
        if n.starts_with("glGen") && n != "glGenerateMipmap" || n == "glGenFramebuffersOES" {
            let k = kind(n);
            for c in blobs[0].1.chunks(4) { let mut x = 0u32; self.gl.call(n, &[1, &mut x as *mut _ as u64], &[]); self.m.insert((k, u32::from_le_bytes(c.try_into().unwrap()) as u64), x as u64); }
            return;
        }
        if n.starts_with("glDelete") && !blobs.is_empty() {
            let k = kind(n);
            for c in blobs[0].1.chunks(4) { let r = u32::from_le_bytes(c.try_into().unwrap()) as u64; let x = self.of(k, r) as u32; self.m.remove(&(k, r)); self.gl.call(n, &[1, &x as *const _ as u64], &[]); }
            return;
        }
        match n {
            "glCreateShader" | "glCreateProgram" => { let r = self.gl.call(n, &a, f) as u32; self.m.insert(('p', ret as u32 as u64), r as u64); return; }
            "glShaderSource" => { let p = blobs[0].1.as_ptr() as u64; let s = self.of('p', a[0]); self.gl.call(n, &[s, 1, &p as *const _ as u64, 0], &[]); return; }
            "glLinkProgram" => {
                let p = self.of('p', a[0]);
                // attributes where the recording had them
                if let Some(l) = self.att.get(&a[0]).cloned() { for (s, i) in l { let c = std::ffi::CString::new(s).unwrap(); self.gl.i("glBindAttribLocation", &[p as i64, i, c.as_ptr() as i64]); } }
                self.gl.call(n, &[p], &[]);
                return;
            }
            "glGetUniformLocation" => { let p = self.of('p', a[0]); let r = self.gl.call(n, &[p, blobs[0].1.as_ptr() as u64], &[]); self.m.insert(('u', a[0] << 32 | ret & 0xffff_ffff), r as u32 as u64); return; }
            "glUseProgram" => self.prog = a[0],
            _ => {}
        }
        if n.starts_with("glGet") || n.starts_with("glIs") || n.starts_with("glCheck") || matches!(n, "glReadPixels" | "glFenceSync" | "glClientWaitSync" | "glWaitSync" | "glDeleteSync" | "glMapBufferRange" | "glMapBufferOES" | "glUnmapBuffer" | "glUnmapBufferOES") { return; }
        for (k, b) in blobs { if b.is_empty() { a[*k as usize] = 0; continue; } self.keep.push(b.to_vec()); a[*k as usize] = self.keep.last().unwrap().as_ptr() as u64; }
        if self.keep.len() > 64 { self.keep.drain(..32); }
        let names: &[(usize, char)] = match n {
            "glBindTexture" => &[(1, 't')], "glBindBuffer" => &[(1, 'b')], "glBindBufferBase" | "glBindBufferRange" => &[(2, 'b')], "glBindFramebuffer" => &[(1, 'f')], "glBindRenderbuffer" => &[(1, 'r')], "glBindVertexArray" => &[(0, 'v')], "glBindSampler" => &[(1, 's')],
            "glFramebufferTexture2D" => &[(3, 't')], "glFramebufferTextureLayer" => &[(2, 't')], "glFramebufferRenderbuffer" => &[(3, 'r')], "glAttachShader" | "glDetachShader" => &[(0, 'p'), (1, 'p')],
            "glCompileShader" | "glDeleteShader" | "glUseProgram" | "glDeleteProgram" | "glBindAttribLocation" | "glUniformBlockBinding" | "glProgramParameteri" => &[(0, 'p')], _ => if n.starts_with("glSamplerParameter") { &[(0, 's')] } else { &[] } };
        for (k, c) in names { a[*k] = self.of(*c, a[*k]); }
        if n.starts_with("glUniform") && n != "glUniformBlockBinding" { if a[0] as u32 == u32::MAX { return; } a[0] = match self.m.get(&('u', self.prog << 32 | a[0] & 0xffff_ffff)) { Some(l) => *l, None => return }; if a[0] as u32 == u32::MAX { return; } }
        self.gl.call(n, &a, f);
    }
    fn attribs(&mut self, p: u64) -> Vec<(String, i64)> {
        let own = self.of('p', p) as i64;
        let mut n = 0i32;
        self.gl.i("glGetProgramiv", &[own, 0x8b89, &mut n as *mut _ as i64]);
        let mut v = vec![];
        for i in 0..n { let (mut s, mut t, mut b) = (0i32, 0u32, [0u8; 128]); self.gl.i("glGetActiveAttrib", &[own, i as i64, 128, 0, &mut s as *mut _ as i64, &mut t as *mut _ as i64, b.as_mut_ptr() as i64]); let l = self.gl.i("glGetAttribLocation", &[own, b.as_ptr() as i64]) as i32 as i64; let e = b.iter().position(|c| *c == 0).unwrap(); v.push((String::from_utf8_lossy(&b[..e]).into(), l)); }
        v
    }
}
fn ppm(name: &str, w: usize, h: usize, p: &[u8]) { let mut o = format!("P6\n{w} {h}\n255\n").into_bytes(); for y in (0..h).rev() { for x in 0..w { o.extend(&p[(y * w + x) * 4..][..3]); } } std::fs::write(format!("/tmp/gl/{name}.ppm"), o).unwrap(); }
/// replay FILE [from] [to] [step]: compares the frames; with MESA=0 it only measures our own renderer.
pub fn run(a: &[String]) {
    let num = |k: usize, d: usize| a.get(k).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (from, to, step) = (num(1, 0), num(2, usize::MAX), num(3, 1));
    let with = std::env::var("MESA").map_or(true, |v| v != "0");
    assert!(std::fs::metadata(&a[0]).unwrap().len() < 1 << 30, "this recording does not fit into memory");
    let mut r = R { d: std::fs::read(&a[0]).unwrap(), p: 0 };
    // the first recordings kept arrays from their beginning
    let old = std::env::var("OLD").is_ok();
    let mut names: HashMap<u32, String> = HashMap::new();
    let (mut mine, mut mesa): (Option<Side>, Option<Side>) = (None, None);
    let mut frame = 0;
    let (mut size, mut arrays, mut unpack) = ((0, 0), vec![], [4u32, 0, 0, 0, 0, 0]);
    let (mut t_mine, mut t_mesa, mut t_tiles, mut count, mut bad) = (0u64, 0u64, 0u64, 0u64, 0);
    let prof = std::env::var("PROF").is_ok();
    let sums = std::env::var("SUM").is_ok();
    // PROF=n: from that frame on
    let start: usize = std::env::var("PROF").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let each = std::env::var("EACH").is_ok();
    let mut before = (0, 0);
    if prof && start <= 1 { crate::prof::start(); }
    while r.p + 200 < r.d.len() {
        match r.b() {
            0 => { let k = r.u32(); let n = r.b() as usize; let s = String::from_utf8_lossy(r.s(n)).into_owned(); names.insert(k, s); }
            5 => { let (_, ver, w, h) = (r.u64(), r.u32(), r.u32() as i32, r.u32() as i32); if mine.is_none() && w > 1 { size = (w, h); println!("context version {ver}, {w}x{h}"); mine = Some(Side::new(Gl::mine(ver as u8, w, h))); if with { mesa = Some(Side::new(Gl::mesa(ver as i32, w, h))); } } }
            4 => { for v in &mut unpack { *v = r.u32(); } }
            3 => { let (i, first, n) = (r.u32(), if old { 0 } else { r.u32() as usize }, r.u32() as usize); arrays.push((i, first, r.s(n))); }
            6 => { let (t, off, n) = (r.u32(), r.u32(), r.u32() as usize); let d = r.s(n); for s in [&mut mine, &mut mesa].into_iter().flatten() { s.gl.i("glBufferSubData", &[t as i64, off as i64, n as i64, d.as_ptr() as i64]); } }
            1 => {
                let k = r.u32();
                let ret = r.u64();
                let i: Vec<u64> = (0..12).map(|_| r.u64()).collect();
                let f: Vec<f32> = (0..8).map(|_| f32::from_bits(r.u32())).collect();
                let nb = r.b();
                let blobs: Vec<(u8, &'static [u8])> = (0..nb).map(|_| { let k = r.b(); let n = r.u32() as usize; (k, r.s(n)) }).collect();
                let n = names[&k].clone();
                for (who, s) in [(0, &mut mine), (1, &mut mesa)] {
                    let Some(s) = s else { continue };
                    let t = cpu();
                    if n.starts_with("glTex") && n.contains("Image") { for (k, v) in [0x0cf5i64, 0x0cf2, 0x806e, 0x0cf4, 0x0cf3, 0x806d].iter().zip(unpack) { if (*k == 0x806e || *k == 0x806d) && v == 0 { continue; } s.gl.i("glPixelStorei", &[*k, v as i64]); } }
                    let mut old = vec![];
                    for (ix, first, d) in &arrays { let i = *ix as i64; let q = |s: &mut Side, e: i64| { let mut v = 0i32; s.gl.i("glGetVertexAttribiv", &[i, e, &mut v as *mut _ as i64]); v as i64 }; let (n, t, st, nm) = (q(s, 0x8623), q(s, 0x8625), q(s, 0x8624), q(s, 0x886a)); let mut b = 0i32; s.gl.i("glGetIntegerv", &[0x8894, &mut b as *mut _ as i64]); s.gl.i("glBindBuffer", &[0x8892, 0]); s.gl.i("glVertexAttribPointer", &[i, n, t, nm, st, d.as_ptr() as i64 - *first as i64]); s.gl.i("glBindBuffer", &[0x8892, b as i64]); old.push(0); }
                    if std::env::var("V").is_ok() { eprintln!("{who} {n} {:x?} {:?} blobs {:?} arrays {:?}", &i[..10], &f[..4], blobs.iter().map(|b| (b.0, b.1.len())).collect::<Vec<_>>(), arrays.iter().map(|a: &(u32, usize, &[u8])| (a.0, a.1, a.2.len())).collect::<Vec<_>>()); }
                    s.call(&n, ret, i.clone(), &f, &blobs);
                    if who == 0 { t_mine += cpu() - t } else { t_mesa += cpu() - t }
                }
                if n == "glLinkProgram" { if let (Some(m), Some(e)) = (&mut mine, &mut mesa) { let l = m.attribs(i[0]); if !l.is_empty() { e.att.insert(i[0], l); let p = i.clone(); e.call(&n, ret, p, &f, &[]); } } }
                if n.starts_with("glDraw") { arrays.clear(); }
            }
            2 => {
                let (w, h) = (r.u32() as i32, r.u32() as i32);
                let Some(m) = &mut mine else { frame += 1; continue };
                let want = frame >= from && frame <= to && (frame - from) % step == 0;
                let sf = match &m.gl { Gl::Mine(_, s) => s.clone(), _ => unreachable!() };
                if (w, h) != size && frame == 0 { println!("frame of {w}x{h}"); }
                let t = cpu();
                let shown = surf(&sf).swap();
                if let Gl::Mine(c, _) = &mut m.gl { c.last = None; c.dirty = true; }
                let px: Option<Vec<u8>> = match &shown { Shown::Frame(f) => if want || !with { let p = f.whole(); Some(p.iter().flat_map(|v| v.to_le_bytes()).collect()) } else { None }, Shown::Pixels(l) => { let l: &tex::Level = l; Some(l.px.to_vec()) } Shown::Nothing => None };
                if want || !with { t_tiles += cpu() - t; count += 1; }
                if sums { if let Some(p) = &px { println!("frame {frame} sum {:#x}", gl::scenes::sum(p)); } }
                if let (true, Some(e)) = (want, &mut mesa) {
                    let t = cpu();
                    let mut fb = 0i32;
                    e.gl.i("glGetIntegerv", &[0x8ca6, &mut fb as *mut _ as i64]);
                    e.gl.i("glBindFramebuffer", &[0x8d40, 0]);
                    let theirs = e.gl.read(w, h);
                    e.gl.i("glBindFramebuffer", &[0x8d40, fb as i64]);
                    t_mesa += cpu() - t;
                    let (w, h) = (w as usize, h as usize);
                    if let Some(p) = px {
                        // ours has its first line on top
                        let mut o = vec![0u8; w * h * 4];
                        for y in 0..h { o[(h - 1 - y) * w * 4..][..w * 4].copy_from_slice(&p[y * w * 4..][..w * 4]); }
                        let (mut n2, mut n24, mut most) = (0, 0, 0);
                        for (a, b) in o.chunks(4).zip(theirs.chunks(4)) { let d = (0..3).map(|k| (a[k] as i32 - b[k] as i32).abs()).max().unwrap(); n2 += (d > 2) as u32; n24 += (d > 24) as u32; most = most.max(d); }
                        println!("frame {frame}: {n2} pixels differ by more than 2, {n24} by more than 24, at most {most}");
                        if n24 as usize > w * h / std::env::var("TOL").ok().and_then(|v| v.parse().ok()).unwrap_or(2000) { bad += 1; if bad <= 4 { ppm(&format!("replay{frame}-mine"), w, h, &o); ppm(&format!("replay{frame}-mesa"), w, h, &theirs); } }
                    } else { println!("frame {frame}: nothing shown"); }
                }
                if each { println!("frame {frame}: calls {:.2} ms, tiles {:.2} ms", (t_mine - before.0) as f64 / 1e6, (t_tiles - before.1) as f64 / 1e6); before = (t_mine, t_tiles); }
                frame += 1;
                if prof && start > 1 && frame == start { crate::prof::start(); }
                if frame > to { break; }
            }
            t => panic!("tag {t} at {}", r.p),
        }
    }
    if std::env::var("PROGS").is_ok() { if let Some(Gl::Mine(c, _)) = mine.as_ref().map(|m| &m.gl) { for (n, p) in &c.s().pr { if let Some(l) = &p.linked { let (v, f) = (&l.vert, &l.frag); println!("program {n}: vertices {} before, {} each; pixels {} before, {} each, {} registers, {} pictures, quick {}", v.pre.len(), v.run.len(), f.code.pre.len(), f.code.run.len(), f.code.nreg, f.code.tx.len(), f.quick.is_some()); } } } }
    if prof { crate::prof::stop(); }
    println!("{frame} frames, {bad} bad ones; calls {:.2} ms, tiles {:.2} ms a frame; Mesa {:.2} ms", t_mine as f64 / 1e6 / frame.max(1) as f64, t_tiles as f64 / 1e6 / count.max(1) as f64, t_mesa as f64 / 1e6 / frame.max(1) as f64);
}
