//! Writes down everything an application asks for, so that it can be played again without the application: with this
//! renderer to measure it, with another one to compare (`TINYDROID_GL=record=/some/file`, only in builds for debugging).
use super::api::{self, A};
use super::*;
use std::io::Write;

pub struct Rec { out: std::io::BufWriter<std::fs::File>, names: Vec<bool>, ctx: *const Context, strings: Vec<u8> }
fn rec() -> Option<&'static mut Rec> {
    static mut R: Option<Rec> = None;
    static ON: std::sync::Once = std::sync::Once::new();
    // calls only come from one thread
    let r = unsafe { &mut *std::ptr::addr_of_mut!(R) };
    ON.call_once(|| {
        let v = std::env::var("TINYDROID_GL").unwrap_or_default();
        if let Some(p) = v.split(',').find_map(|x| x.strip_prefix("record=")) { *r = std::fs::File::create(p).ok().map(|f| Rec { out: std::io::BufWriter::with_capacity(1 << 16, f), names: vec![], ctx: std::ptr::null(), strings: vec![] }); }
    });
    r.as_mut()
}
pub fn on() -> bool { cfg!(feature = "trace") && rec().is_some() }
unsafe fn text(p: u64) -> &'static [u8] { if p < 4096 { &[] } else { std::ffi::CStr::from_ptr(p as usize as *const _).to_bytes_with_nul() } }
impl Rec {
    fn u32(&mut self, v: u32) { let _ = self.out.write_all(&v.to_le_bytes()); }
    fn u64(&mut self, v: u64) { let _ = self.out.write_all(&v.to_le_bytes()); }
    fn b(&mut self, v: &[u8]) { let _ = self.out.write_all(v); }
    fn context(&mut self, c: &Context) {
        if self.ctx == c as *const _ { return; }
        self.ctx = c;
        let (w, h) = c.draw.as_ref().map_or((0, 0), |s| { let s = surf(s); (s.w, s.h) });
        self.b(&[5]);
        self.u64(c as *const _ as usize as u64); self.u32(c.ver as u32); self.u32(w as u32); self.u32(h as u32);
    }
    /// Vertices that the application keeps in its own memory
    fn arrays(&mut self, c: &Context, first: usize, count: usize) {
        let v = &c.vaos[&c.vao];
        for (i, a) in v.at.iter().enumerate() {
            if !a.on || a.buf != 0 || a.ptr < 4096 { continue; }
            let size = match a.ty { 0x1400 | 0x1401 => 1, 0x1402 | 0x1403 | 0x140b | 0x8d61 => 2, _ => 4 } * a.n as usize;
            let size = if matches!(a.ty, 0x8368 | 0x8d9f) { 4 } else { size };
            let stride = if a.stride == 0 { size } else { a.stride as usize };
            // what lies before the first one is left out, and the last vertex may end where the memory does
            let n = count * stride + size;
            self.b(&[3]);
            self.u32(i as u32); self.u32((first * stride) as u32); self.u32(n as u32);
            self.b(unsafe { std::slice::from_raw_parts((a.ptr as usize + first * stride) as *const u8, n - stride) });
            self.b(&vec![0; stride]);
        }
    }
}
/// Before the call: what its pointers lead to
pub fn before(c: &mut Context, n: &str, a: &A) {
    let Some(r) = rec() else { return };
    r.context(c);
    let i = |k: usize| a.i[k] as u32 as usize;
    if matches!(n, "glTexImage2D" | "glTexSubImage2D" | "glTexImage3D" | "glTexSubImage3D") { let s = c.unpack; r.b(&[4]); for v in [s.align, s.row, s.rows, s.skip[0], s.skip[1], s.skip[2]] { r.u32(v as u32); } }
    if n.starts_with("glDrawArrays") { r.arrays(c, i(1), i(2)); }
    if n.starts_with("glDrawElements") || n == "glDrawRangeElements" {
        let k = if n == "glDrawRangeElements" { 3 } else { 1 };
        let (count, ty, p) = (i(k), i(k + 1), a.i[k + 2]);
        let e = c.vaos[&c.vao].elem;
        let s = c.s();
        let d: *const u8 = if e != 0 { match s.buf.get(&e) { Some(b) => unsafe { b.d.as_ptr().add(p as usize) }, None => return } } else { p as usize as *const u8 };
        let most = (0..count).map(|k| unsafe { match ty { 0x1401 => *d.add(k) as usize, 0x1403 => (d as *const u16).add(k).read_unaligned() as usize, _ => (d as *const u32).add(k).read_unaligned() as usize } }).max().unwrap_or(0);
        r.arrays(c, 0, most + 1);
    }
}
pub fn after(c: &mut Context, k: usize, n: &str, a: &A, ret: u64) {
    let Some(r) = rec() else { return };
    if n == "glUnmapBuffer" || n == "glUnmapBufferOES" { /* written as glBufferSubData by the caller */ }
    if r.names.len() <= k { r.names.resize(k + 1, false); }
    if !std::mem::replace(&mut r.names[k], true) { r.b(&[0]); r.u32(k as u32); r.b(&[n.len() as u8]); r.b(n.as_bytes()); }
    r.b(&[1]);
    r.u32(k as u32);
    r.u64(ret);
    for v in &a.i[..12] { r.u64(*v); }
    for v in &a.f[..8] { r.u32(v.to_bits()); }
    let i = |k: usize| a.i[k] as u32 as usize;
    let mut blobs: Vec<(u8, &[u8])> = vec![];
    let mem = |p: u64, n: usize| -> &'static [u8] { if p < 4096 { &[] } else { unsafe { std::slice::from_raw_parts(p as usize as *const u8, n) } } };
    let d = n.bytes().find(|b| b.is_ascii_digit()).map_or(0, |b| b as usize - 48);
    match n {
        "glShaderSource" => { let s = c.s().sh.get(&(i(0) as u32)).map_or(String::new(), |s| s.src.clone()); r.strings = s.into_bytes(); r.strings.push(0); let s: &[u8] = unsafe { &*(&r.strings[..] as *const [u8]) }; blobs.push((2, s)); }
        "glBufferData" => if a.i[2] > 4095 { blobs.push((2, mem(a.i[2], a.i[1] as usize))) },
        "glBufferSubData" => blobs.push((3, mem(a.i[3], a.i[2] as usize))),
        "glTexImage2D" | "glTexSubImage2D" | "glTexImage3D" | "glTexSubImage3D" if c.unpackb == 0 => {
            let (w, h, dd, fmt, ty, p) = match n { "glTexImage2D" => (3, 4, 0, 6, 7, 8), "glTexSubImage2D" => (4, 5, 0, 6, 7, 8), "glTexImage3D" => (3, 4, 5, 7, 8, 9), _ => (5, 6, 7, 8, 9, 10) };
            if let Some(q) = api::layout(i(fmt) as u32, i(ty) as u32) {
                let s = &c.unpack;
                let row = (if s.row > 0 { s.row } else { i(w) } * q.size()).div_ceil(s.align.max(1)) * s.align.max(1);
                let depth = if dd == 0 { 1 } else { i(dd) };
                let slice = row * if s.rows > 0 { s.rows } else { i(h) };
                if i(w) * i(h) * depth > 0 { blobs.push((p as u8, mem(a.i[p], slice * (depth - 1 + s.skip[2]) + (i(h) - 1 + s.skip[1]) * row + (i(w) + s.skip[0]) * q.size()))); }
            }
        }
        "glCompressedTexImage2D" => blobs.push((7, mem(a.i[7], i(6)))), "glCompressedTexSubImage2D" | "glCompressedTexImage3D" => blobs.push((8, mem(a.i[8], i(7)))), "glCompressedTexSubImage3D" => blobs.push((10, mem(a.i[10], i(9)))),
        "glGetUniformLocation" | "glGetAttribLocation" | "glGetUniformBlockIndex" => blobs.push((1, unsafe { text(a.i[1]) })),
        "glBindAttribLocation" => blobs.push((2, unsafe { text(a.i[2]) })),
        "glDrawElements" | "glDrawElementsInstanced" if c.vaos[&c.vao].elem == 0 => blobs.push((3, mem(a.i[3], i(1) * match i(2) { 0x1401 => 1, 0x1403 => 2, _ => 4 }))),
        "glDrawRangeElements" if c.vaos[&c.vao].elem == 0 => blobs.push((5, mem(a.i[5], i(3) * match i(4) { 0x1401 => 1, 0x1403 => 2, _ => 4 }))),
        "glDrawBuffers" => blobs.push((1, mem(a.i[1], i(0) * 4))),
        "glTexParameterfv" | "glTexParameteriv" | "glClearBufferfv" | "glClearBufferiv" | "glClearBufferuiv" => blobs.push((2, mem(a.i[2], 16))),
        _ if n.starts_with("glGen") && n != "glGenerateMipmap" || n.starts_with("glDelete") && !matches!(n, "glDeleteShader" | "glDeleteProgram" | "glDeleteSync") => blobs.push((1, mem(a.i[1], i(0) * 4))),
        _ if n.starts_with("glUniformMatrix") && n.ends_with("fv") => { let e = if n.as_bytes()[16] == b'x' { n.as_bytes()[17] as usize - 48 } else { d }; blobs.push((3, mem(a.i[3], i(1) * d * e * 4))) }
        _ if n.starts_with("glUniform") && n.ends_with('v') => blobs.push((2, mem(a.i[2], i(1) * d * 4))),
        _ if n.starts_with("glVertexAttrib") && n.ends_with('v') && !n.contains("Get") => blobs.push((1, mem(a.i[1], if n.contains('I') { 16 } else { d * 4 }))),
        _ => {}
    }
    let blobs: Vec<(u8, Vec<u8>)> = blobs.into_iter().map(|b| (b.0, b.1.to_vec())).collect();
    r.b(&[blobs.len() as u8]);
    for (k, b) in blobs { r.b(&[k]); r.u32(b.len() as u32); r.b(&b); }
}
/// Memory that the application wrote into a buffer directly
pub fn mapped(target: u32, off: usize, d: &[u8]) { let Some(r) = rec() else { return }; r.b(&[6]); r.u32(target); r.u32(off as u32); r.u32(d.len() as u32); r.b(d); }
/// The end of a frame
pub fn swap(w: i32, h: i32) { let Some(r) = rec() else { return }; r.b(&[2]); r.u32(w as u32); r.u32(h as u32); let _ = r.out.flush(); }
