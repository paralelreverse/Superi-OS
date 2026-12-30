//! The functions of OpenGL ES by name, called with their arguments in order: numbers, addresses and handles in `i`,
//! floats in `f`, as on the processors of phones. Native code and Java come in through the same table.
use super::math::*;
use super::parse::{Dim, B};
use super::prog::*;
use super::raster::*;
use super::tex::*;
use super::*;

#[derive(Default)]
pub struct A { pub i: [u64; 16], pub f: [f32; 16] }
impl A {
    #[inline(always)] pub fn u(&self, k: usize) -> u32 { self.i[k] as u32 }
    #[inline(always)] pub fn n(&self, k: usize) -> i32 { self.i[k] as u32 as i32 }
    #[inline(always)] pub fn z(&self, k: usize) -> bool { self.i[k] as u8 != 0 }
    #[inline(always)] pub fn p(&self, k: usize) -> u64 { self.i[k] }
}
pub type Fun = fn(&mut Context, &A) -> u64;

pub fn r32(p: u64, k: usize) -> u32 { if p < 4096 { 0 } else { unsafe { (p as usize as *const u32).add(k).read_unaligned() } } }
pub fn w32(p: u64, k: usize, v: u32) { if p >= 4096 { unsafe { (p as usize as *mut u32).add(k).write_unaligned(v) } } }
fn w64(p: u64, k: usize, v: u64) { if p >= 4096 { unsafe { (p as usize as *mut u64).add(k).write_unaligned(v) } } }
fn r64(p: u64, k: usize) -> u64 { if p < 4096 { 0 } else { unsafe { (p as usize as *const u64).add(k).read_unaligned() } } }
fn text(p: u64) -> String { if p < 4096 { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p as usize as *const _) }.to_string_lossy().into_owned() } }
/// Text into memory of the application: size of it, where to write how long it is, where to write it
pub fn give(s: &str, max: i32, len: u64, to: u64) { let n = s.len().min((max - 1).max(0) as usize); if max > 0 && to >= 4096 { unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), to as usize as *mut u8, n); *(to as usize as *mut u8).add(n) = 0; } } w32(len, 0, n as u32); }

// ---- formats ----
/// How pixels lie in memory that the application gives or wants
pub fn layout(format: u32, ty: u32) -> Option<F> {
    Some(match (format, ty) {
        (_, 0x8363) => F::Rgb565, (_, 0x8033) => F::Rgba4, (_, 0x8034) => F::Rgb5a1, (0x8d99, 0x8368) => F::Rgb10a2ui, (_, 0x8368) => F::Rgb10a2, (_, 0x8c3b) => F::B10f, (_, 0x8c3e) => F::E5,
        (0x1902, 0x1403) => F::D16, (0x1902, 0x1405) => F::D24, (0x1902, 0x1406) => F::D32f, (0x84f9, 0x84fa) => F::D24s8, (0x84f9, 0x8dad) => F::D32s8, (0x1901 | 0x8d48, 0x1401) => F::S8,
        (0x1908 | 0x80e1, 0x1401) => F::Rgba8, (0x1907, 0x1401) => F::Rgb8, (0x1906, 0x1401) => F::A8, (0x1909, 0x1401) => F::L8, (0x190a, 0x1401) => F::La8, (0x1903, 0x1401) => F::R8, (0x8227, 0x1401) => F::Rg8, (0x8c40, 0x1401) => F::Srgb8, (0x8c42, 0x1401) => F::Srgba8,
        (0x1903, 0x1400) => F::R8s, (0x8227, 0x1400) => F::Rg8s, (0x1907, 0x1400) => F::Rgb8s, (0x1908, 0x1400) => F::Rgba8s,
        (0x1903 | 0x1909 | 0x1906, 0x140b | 0x8d61) => F::R16f, (0x8227 | 0x190a, 0x140b | 0x8d61) => F::Rg16f, (0x1907, 0x140b | 0x8d61) => F::Rgb16f, (0x1908, 0x140b | 0x8d61) => F::Rgba16f,
        (0x1903 | 0x1909 | 0x1906, 0x1406) => F::R32f, (0x8227 | 0x190a, 0x1406) => F::Rg32f, (0x1907, 0x1406) => F::Rgb32f, (0x1908, 0x1406) => F::Rgba32f,
        (0x8d94 | 0x8228 | 0x8d98 | 0x8d99, 0x1400..=0x1405) => F::I(match format { 0x8d94 => 1, 0x8228 => 2, 0x8d98 => 3, _ => 4 }, match ty { 0x1400 | 0x1401 => 8, 0x1402 | 0x1403 => 16, _ => 32 }, ty & 1 == 0),
        _ => return None,
    })
}
/// How a texture with this internal format is kept
pub fn stored(internal: u32, format: u32, ty: u32) -> Option<F> {
    Some(match internal {
        0x8229 => F::R8, 0x822b => F::Rg8, 0x8051 => F::Rgb8, 0x8058 | 0x93a1 => F::Rgba8, 0x8c41 => F::Srgb8, 0x8c43 => F::Srgba8, 0x8d62 => F::Rgb565, 0x8056 => F::Rgba4, 0x8057 => F::Rgb5a1, 0x8f94 => F::R8s, 0x8f95 => F::Rg8s, 0x8f96 => F::Rgb8s, 0x8f97 => F::Rgba8s,
        0x803c => F::A8, 0x8040 => F::L8, 0x8045 => F::La8,
        0x8059 => F::Rgb10a2, 0x906f => F::Rgb10a2ui, 0x822d => F::R16f, 0x822f => F::Rg16f, 0x881b => F::Rgb16f, 0x881a => F::Rgba16f, 0x822e => F::R32f, 0x8230 => F::Rg32f, 0x8815 => F::Rgb32f, 0x8814 => F::Rgba32f, 0x8c3a => F::B10f, 0x8c3d => F::E5,
        0x8231..=0x823c => { let k = internal - 0x8231; F::I(if k < 6 { 1 } else { 2 }, 8 << (k % 6 / 2), k & 1 == 0) }
        0x8d70 => F::I(4, 32, false), 0x8d71 => F::I(3, 32, false), 0x8d76 => F::I(4, 16, false), 0x8d77 => F::I(3, 16, false), 0x8d7c => F::I(4, 8, false), 0x8d7d => F::I(3, 8, false), 0x8d82 => F::I(4, 32, true), 0x8d83 => F::I(3, 32, true), 0x8d88 => F::I(4, 16, true), 0x8d89 => F::I(3, 16, true), 0x8d8e => F::I(4, 8, true), 0x8d8f => F::I(3, 8, true),
        0x81a5 => F::D16, 0x81a6 | 0x81a7 => F::D24, 0x8cac => F::D32f, 0x88f0 => F::D24s8, 0x8cad => F::D32s8, 0x8d48 => F::S8,
        // the older way: format and type say it. Brightness and alpha with a point become four floats
        0x1909 | 0x1906 | 0x190a if ty != 0x1401 => if ty == 0x1406 { F::Rgba32f } else { F::Rgba16f },
        0x1902 => match ty { 0x1403 => F::D16, 0x1406 => F::D32f, _ => F::D24 },
        0x1906 | 0x1907 | 0x1908 | 0x1909 | 0x190a | 0x1903 | 0x8227 | 0x80e1 | 0x84f9 | 0x8c40 | 0x8c42 => return layout(if internal == 0x8c40 || internal == 0x8c42 { internal } else { format }, ty),
        1..=4 => return layout(format, ty),
        _ => return None,
    })
}
pub fn compressed(f: u32) -> Option<F> { Some(match f { 0x8d64 => F::Etc1, 0x9274 => F::Etc2, 0x9275 => F::Setc2, 0x9276 => F::Etc2a1, 0x9277 => F::Setc2a1, 0x9278 => F::Etc2a8, 0x9279 => F::Setc2a8, 0x9270 => F::R11, 0x9271 => F::R11s, 0x9272 => F::Rg11, 0x9273 => F::Rg11s, _ => return None }) }
/// Pixels of the application: brightness and alpha know where they belong
fn source(q: F, format: u32, p: *const u8) -> [f32; 4] {
    let c = get(q, p);
    match (format, q) { (0x80e1, F::Rgba8) => [c[2], c[1], c[0], c[3]], (0x1909, F::R16f | F::R32f) => [c[0], c[0], c[0], 1.], (0x1906, F::R16f | F::R32f) => [0., 0., 0., c[0]], (0x190a, F::Rg16f | F::Rg32f) => [c[0], c[0], c[0], c[1]], _ => c }
}
/// Copy `n` bytes, but leave out pages that are empty here and there: big pictures with little in them do not need memory
/// for the rest. Nothing at all is there yet in a `fresh` one. True if something was written.
unsafe fn lay(a: *const u8, o: *mut u8, n: usize, fresh: bool) -> bool {
    let none = |p: *const u8, n: usize| { let s = std::slice::from_raw_parts(p, n); let (h, t) = s.split_at(n & !31); h.chunks_exact(32).all(|c| c == [0; 32]) && t.iter().all(|b| *b == 0) };
    let (mut i, mut any) = (0, false);
    while i < n {
        let m = (4096 - (o as usize + i) % 4096).min(n - i);
        if !(none(a.add(i), m) && (fresh || none(o.add(i), m))) { std::ptr::copy_nonoverlapping(a.add(i), o.add(i), m); any = true; }
        i += m;
    }
    any
}
/// How many bytes a box of pixels takes, from the start to its last one, as `take` and `read_pixels` go through it
fn extent(s: &Store, bpp: usize, w: usize, h: usize, d: usize) -> usize {
    if w * h * d == 0 { return 0; }
    let row = { let n = if s.row > 0 { s.row } else { w } * bpp; let a = s.align.max(1); n.div_ceil(a) * a };
    let slice = row.saturating_mul(if s.rows > 0 { s.rows } else { h });
    slice.saturating_mul(s.skip[2] + d - 1).saturating_add(row.saturating_mul(s.skip[1] + h - 1)).saturating_add((s.skip[0] + w) * bpp)
}
/// Do n bytes from p on lie in the buffer, if one stands in for the memory of the application?
fn inside(c: &Context, buf: u32, p: u64, n: usize) -> bool { buf == 0 || c.s().buf.get(&buf).map_or(true, |b| (p as usize).saturating_add(n) <= b.d.len()) }
/// More than a graphics card would have for one picture
fn huge(f: F, w: usize, h: usize, d: usize) -> bool { let (row, n) = f.rows(w, h); row * n * d > 512 << 20 }
/// Copy a box of pixels from the application into a level. True if none of them lets something through.
unsafe fn take(l: &mut Level, fresh: bool, x: usize, y: usize, z: usize, w: usize, h: usize, d: usize, q: F, format: u32, s: &Store, p: *const u8) -> bool {
    let bpp = q.size();
    let row = { let n = if s.row > 0 { s.row } else { w } * bpp; let a = s.align.max(1); n.div_ceil(a) * a };
    let slice = row * if s.rows > 0 { s.rows } else { h };
    let p = p.add(s.skip[2] * slice + s.skip[1] * row + s.skip[0] * bpp);
    let mut all = !0u32;
    let swap = format == 0x80e1;
    let to = l.f;
    for k in 0..d { for j in 0..h {
        let a = p.add(k * slice + j * row);
        let at = l.at(x, y + j, z + k);
        let o = l.px.as_mut_ptr().add(at);
        if q == to && !swap || matches!((q, to), (F::Rgba8, F::Srgba8) | (F::Rgb8, F::Srgb8)) && !swap {
            if lay(a, o, w * bpp, fresh) { l.uses(at, w * bpp); }
            match to { F::Rgba8 => for i in 0..w { all &= (a.add(i * 4) as *const u32).read_unaligned(); }, F::Rgba4 | F::Rgb5a1 | F::La8 | F::A8 => for i in 0..w { all &= wide(to, if bpp == 1 { *a.add(i) as u32 } else { (a.add(i * 2) as *const u16).read_unaligned() as u32 }); }, _ => {} }
            continue;
        }
        l.uses(at, w * to.size());
        if q == F::Rgba8 && (to == F::Rgba8 || to == F::Rgb8 || to == F::Rgb565) {
            for i in 0..w { let v = (a.add(i * 4) as *const u32).read_unaligned(); let v = if swap { v & 0xff00_ff00 | v >> 16 & 255 | (v & 255) << 16 } else { v }; match to { F::Rgba8 => { all &= v; (o.add(i * 4) as *mut u32).write_unaligned(v); } F::Rgb8 => { *o.add(i * 3) = v as u8; *o.add(i * 3 + 1) = (v >> 8) as u8; *o.add(i * 3 + 2) = (v >> 16) as u8; } _ => put(to, o.add(i * 2), unpack4(v)) } }
        } else if q == F::Rgb8 && to == F::Rgba8 { for i in 0..w { let e = a.add(i * 3); (o.add(i * 4) as *mut u32).write_unaligned(*e as u32 | (*e.add(1) as u32) << 8 | (*e.add(2) as u32) << 16 | 0xff00_0000); }
        } else { for i in 0..w { let c = source(q, format, a.add(i * bpp)); if !(c[3] >= 1.) { all = 0; } let t = if q == F::D24s8 && to == F::D24s8 { (o.add(i * 4) as *mut u32).write_unaligned((a.add(i * 4) as *const u32).read_unaligned()); continue; } else { c }; put(to, o.add(i * to.size()), t); } }
    } }
    all >> 24 == 255
}
/// A plane of a video that comes in one piece is not copied: the texture looks at the picture itself.
fn borrow(to: F, q: F, size: [usize; 3], s: &Store, p: *const u8) -> Option<Level> {
    let [w, h, d] = size;
    if q != to || !matches!(to, F::L8 | F::R8) || d != 1 || w == 0 || h == 0 || s.skip != [0; 3] { return None; }
    let a = s.align.max(1);
    let row = if s.row > 0 { s.row } else { w }.div_ceil(a) * a;
    let (f, at) = crate::ghost::sample(p as usize)?;
    let k = f.which(at)?;
    let (from, st) = f.plane(k);
    let half = (k > 0) as usize;
    if row != st || (at - from) % st + w > st || (at - from) / st + h > f.h >> half { return None; }
    Some(Level::lent(to, w, h, row, f, at))
}
/// Which kind of binding, which face
fn kind_of(target: u32) -> Option<(usize, usize)> { Some(match target { 0x0de1 => (0, 0), 0x8513 => (1, 0), 0x8515..=0x851a => (1, target as usize - 0x8515), 0x806f => (2, 0), 0x8c1a => (3, 0), 0x8d65 => (4, 0), _ => return None }) }
fn texture(c: &mut Context, target: u32) -> Option<(&'static mut Texture, usize)> { let (k, f) = match kind_of(target) { Some(k) => k, None => { c.fail(INVALID_ENUM); return None; } }; let n = c.bound(k); if c.being(n) { c.flush(); } c.dirty = true; c.s().tex.get_mut(&n).map(|t| (t, f)) }
/// Memory of the application, or of the buffer that stands in for it
fn unpacked(c: &Context, p: u64) -> *const u8 { if c.unpackb != 0 { match c.s().buf.get(&c.unpackb) { Some(b) => b.d.as_ptr().wrapping_add(p as usize), None => std::ptr::null() } } else { p as usize as *const u8 } }

pub fn tex_image(c: &mut Context, target: u32, level: i32, internal: u32, size: [i32; 3], format: u32, ty: u32, p: u64) {
    let (q, to) = match (layout(format, ty), stored(internal, format, ty)) { (Some(a), Some(b)) => (a, b), _ => { c.fail(if layout(format, ty).is_none() { INVALID_ENUM } else { INVALID_OPERATION }); return; } };
    if size.iter().any(|s| *s < 0 || *s > MAX as i32) || !(0..=12).contains(&level) { c.fail(INVALID_VALUE); return; }
    let s = c.unpack;
    let src = unpacked(c, p);
    let (t, face) = match texture(c, target) { Some(t) => t, None => return };
    if t.fixed > 0 { c.fail(INVALID_OPERATION); return; }
    let [w, h, d] = size.map(|v| v as usize);
    if huge(to, w, h, d) { c.fail(OUT_OF_MEMORY); return; }
    if !inside(c, c.unpackb, p, extent(&s, q.size(), w, h, d)) { c.fail(INVALID_OPERATION); return; }
    if let Some(l) = borrow(to, q, [w, h, d], &s, src) { t.set(level as usize, face, Some(l)); auto(c, target, level); return; }
    let mut l = Level::new(to, w, h, d).blank();
    if src as usize >= 4096 && w * h * d > 0 { let all = unsafe { take(&mut l, true, 0, 0, 0, w, h, d, q, format, &s, src) }; l.solid.set(all && to.alpha()); }
    t.set(level as usize, face, Some(l));
    auto(c, target, level);
}
fn auto(c: &mut Context, target: u32, level: i32) { if level == 0 { if let Some((k, _)) = kind_of(target) { let n = c.bound(k); if c.s().tex[&n].auto { mipmaps(c, n); } } } }
pub fn tex_sub(c: &mut Context, target: u32, level: i32, at: [i32; 3], size: [i32; 3], format: u32, ty: u32, p: u64) {
    let q = match layout(format, ty) { Some(q) => q, None => { c.fail(INVALID_ENUM); return; } };
    let s = c.unpack;
    let src = unpacked(c, p);
    let (t, face) = match texture(c, target) { Some(t) => t, None => return };
    if at == [0; 3] { if let Some(o) = t.level(level.max(0) as usize, face) {
        let z = size.map(|v| v.max(0) as usize);
        if z == [o.w, o.h, o.d] { if let Some(l) = borrow(o.f, q, z, &s, src) { t.set(level.max(0) as usize, face, Some(l)); auto(c, target, level); return; } }
    } }
    let (f, own) = match t.level(level.max(0) as usize, face) { Some(l) => (l.f, [l.w, l.h, l.d]), None => { c.fail(INVALID_OPERATION); return; } };
    if (0..3).any(|k| at[k] < 0 || size[k] < 0) || (0..3).any(|k| at[k] as usize + size[k] as usize > own[k]) { c.fail(INVALID_VALUE); return; }
    if f.blocks() { c.fail(INVALID_OPERATION); return; }
    if (src as usize) < 4096 || size.contains(&0) { return; }
    if !inside(c, c.unpackb, p, { let [w, h, d] = size.map(|v| v as usize); extent(&s, q.size(), w, h, d) }) { c.fail(INVALID_OPERATION); return; }
    let [x, y, z] = at.map(|v| v as usize);
    let [w, h, d] = size.map(|v| v as usize);
    let whole = [w, h, d] == own;
    // (nothing of the old one stays if all of it is new)
    let Some(l) = t.part(level.max(0) as usize, face, !whole) else { return };
    let all = unsafe { take(l, false, x, y, z, w, h, d, q, format, &s, src) };
    l.solid.set((whole || l.solid.get()) && all && l.f.alpha());
    auto(c, target, level);
}
fn tex_packed(c: &mut Context, target: u32, level: i32, internal: u32, size: [i32; 3], len: i32, p: u64) {
    if (0x8b90..=0x8b99).contains(&internal) { return palette(c, target, level, internal, size, len, p); }
    let f = match compressed(internal) { Some(f) => f, None => { c.fail(INVALID_ENUM); return; } };
    if size.iter().any(|s| *s < 0 || *s > MAX as i32) || !(0..=12).contains(&level) { c.fail(INVALID_VALUE); return; }
    let src = unpacked(c, p);
    let [w, h, d] = size.map(|v| v as usize);
    if huge(f, w, h, d) { c.fail(OUT_OF_MEMORY); return; }
    let mut l = Level::new(f, w, h, d);
    if len as usize != l.slice * d { c.fail(INVALID_VALUE); return; }
    if !inside(c, c.unpackb, p, l.slice * d) { c.fail(INVALID_OPERATION); return; }
    if src as usize >= 4096 { let n = l.slice * d; unsafe { std::ptr::copy_nonoverlapping(src, l.px.as_mut_ptr(), n); } }
    let (t, face) = match texture(c, target) { Some(t) => t, None => return };
    t.set(level as usize, face, Some(l));
}
/// Pictures with a table of colours, from the time of OpenGL ES 1: unpacked at once. A negative level means so many levels in one go.
fn palette(c: &mut Context, target: u32, level: i32, internal: u32, size: [i32; 3], len: i32, p: u64) {
    if !(-12..=0).contains(&level) || size.iter().any(|s| !(0..=MAX as i32).contains(s)) || !inside(c, c.unpackb, p, len.max(0) as usize) || (unpacked(c, p) as usize) < 4096 { c.fail(INVALID_VALUE); return; }
    let k = internal - 0x8b90;
    let (four, q) = (k < 5, [F::Rgb8, F::Rgba8, F::Rgb565, F::Rgba4, F::Rgb5a1][(k % 5) as usize]);
    let d = unsafe { std::slice::from_raw_parts(unpacked(c, p), len.max(0) as usize) };
    let n = if four { 16 } else { 256 };
    let z = q.size();
    let mut at = n * z;
    if d.len() < at { c.fail(INVALID_VALUE); return; }
    for i in 0..=(-level).max(0) as usize {
        let (w, h) = ((size[0] as usize >> i).max(1), (size[1] as usize >> i).max(1));
        let mut l = Level::new(q, w, h, 1);
        for y in 0..h { for x in 0..w { let j = y * w + x; let v = match d.get(at + if four { j / 2 } else { j }) { Some(b) => if four { if j & 1 == 0 { b >> 4 } else { b & 15 } } else { *b }, None => { c.fail(INVALID_VALUE); return; } } as usize; let o = l.at(x, y, 0); l.px[o..o + z].copy_from_slice(&d[v * z..(v + 1) * z]); } }
        at += if four { (w * h).div_ceil(2) } else { w * h };
        let (t, face) = match texture(c, target) { Some(t) => t, None => return };
        t.set(i, face, Some(l));
    }
}
pub fn mipmaps(c: &mut Context, n: u32) {
    let t = match c.s().tex.get_mut(&n) { Some(t) => t, None => return };
    for face in 0..t.faces() {
        let mut l = t.base;
        while let Some(a) = t.level(l, face).cloned() {
            if a.w <= 1 && a.h <= 1 && (t.dim != Dim::D3 || a.d <= 1) || a.f.blocks() || a.w == 0 { break; }
            let s = smaller(&a, t.dim);
            s.solid.set(a.solid.get());
            if t.fixed > 0 && l + 1 >= t.fixed { break; }
            t.set(l + 1, face, Some(s));
            l += 1;
        }
    }
}
fn storage(c: &mut Context, target: u32, levels: i32, internal: u32, size: [i32; 3]) {
    let f = match stored(internal, 0, 0).or_else(|| compressed(internal)) { Some(f) => f, None => { c.fail(INVALID_ENUM); return; } };
    if levels < 1 || size.iter().any(|s| *s < 1 || *s > MAX as i32) { c.fail(INVALID_VALUE); return; }
    if levels > 13 { c.fail(INVALID_OPERATION); return; }
    if huge(f, size[0] as usize, size[1] as usize, size[2] as usize) { c.fail(OUT_OF_MEMORY); return; }
    let (t, _) = match texture(c, target) { Some(t) => t, None => return };
    if t.fixed > 0 { c.fail(INVALID_OPERATION); return; }
    t.lv.clear();
    for l in 0..levels as usize { for i in 0..t.faces() { let [w, h, d] = size.map(|v| v as usize); t.set(l, i, Some(Level::new(f, (w >> l).max(1), (h >> l).max(1), if t.dim == Dim::D3 { (d >> l).max(1) } else { d }).blank())); } }
    t.fixed = levels as usize;
}

// ---- reading what was drawn ----
/// The picture that is read from: size, whether line 0 is the top, and its pixels
fn reading(c: &mut Context) -> Option<(i32, i32, bool, *const Level, usize)> {
    if c.fr == 0 {
        let s = surf(c.read.as_ref()?);
        if s.pass.is_some() || s.px.is_none() { s.real(true); c.last = None; c.dirty = true; }
        let l = s.px.as_ref()?;
        return Some((s.w, s.h, true, l, 0));
    }
    if c.fr == c.fd { c.flush(); }
    let f = c.fbos.get(&c.fr)?;
    let a = f.col[f.from? as usize];
    let (w, h, _) = c.att_size(&a)?;
    match a {
        Att::Render(n) => { let r = c.s().ren.get_mut(&n)?; let (f, w, h) = (r.f, r.w, r.h); let l = r.lv.get_or_insert_with(|| Level::new(f, w, h, 1)); Some((w as i32, h as i32, false, l, 0)) }
        Att::Tex(n, lv, z) => { let t = c.s().tex.get(&n)?; let cube = t.dim == Dim::Cube; Some((w as i32, h as i32, false, &**t.level(lv as usize, if cube { z as usize } else { 0 })?, if cube { 0 } else { z as usize })) }
        _ => None,
    }
}
fn read_pixels(c: &mut Context, x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, p: u64) {
    if w < 0 || h < 0 { c.fail(INVALID_VALUE); return; }
    if c.complete(c.fr).is_err() { c.fail(INVALID_FRAMEBUFFER); return; }
    let to = match layout(format, ty) { Some(f) => f, None => { c.fail(INVALID_ENUM); return; } };
    let (lw, lh, flip, l, z) = match reading(c) { Some(l) => l, None => { c.fail(INVALID_OPERATION); return; } };
    let l = unsafe { &*l };
    let s = c.pack;
    let start = p;
    let p = if c.packb != 0 { match c.s().buf.get_mut(&c.packb) { Some(b) => Rc::make_mut(&mut b.d).as_mut_ptr().wrapping_add(p as usize), None => return } } else { p as usize as *mut u8 };
    if (p as usize) < 4096 { return; }
    let bpp = to.size();
    if !inside(c, c.packb, start, extent(&s, bpp, w as usize, h as usize, 1)) { c.fail(INVALID_OPERATION); return; }
    let row = { let n = if s.row > 0 { s.row } else { w as usize } * bpp; let a = s.align.max(1); n.div_ceil(a) * a };
    for j in 0..h {
        let gy = y + j;
        if gy < 0 || gy >= lh { continue; }
        let sy = if flip { lh - 1 - gy } else { gy } as usize;
        let o = unsafe { p.add((j as usize + s.skip[1]) * row + s.skip[0] * bpp) };
        let (a, e) = (x.max(0), (x + w).min(lw));
        if a >= e { continue; }
        let src = unsafe { l.px.as_ptr().add(l.at(a as usize, sy, z)) };
        if to == F::Rgba8 && l.f == F::Rgba8 && format == 0x1908 { unsafe { std::ptr::copy_nonoverlapping(src, o.add((a - x) as usize * 4), (e - a) as usize * 4); } continue; }
        for i in 0..(e - a) as usize { let v = get(l.f, unsafe { src.add(i * l.f.size()) }); let v = if format == 0x80e1 { [v[2], v[1], v[0], v[3]] } else { v }; put(to, unsafe { o.add(((a - x) as usize + i) * bpp) }, v); }
    }
}
fn copy_tex(c: &mut Context, target: u32, level: i32, internal: Option<u32>, at: [i32; 3], x: i32, y: i32, w: i32, h: i32) {
    if w < 0 || h < 0 || w > MAX as i32 || h > MAX as i32 || !(0..=12).contains(&level) { c.fail(INVALID_VALUE); return; }
    if c.complete(c.fr).is_err() { c.fail(INVALID_FRAMEBUFFER); return; }
    let (lw, lh, flip, l, z) = match reading(c) { Some(l) => l, None => { c.fail(INVALID_OPERATION); return; } };
    // the source may be a level of the same texture
    let l = unsafe { &*l };
    let hold: Vec<u8>;
    let (sf, srow, ssize, sbase) = { let o = z * l.slice; /* (a plane of a video ends with its last line; what has three bytes is read as four) */ hold = l.px[o..(o + l.slice + 4).min(l.px.len())].to_vec(); (l.f, l.row, l.f.size(), &hold) };
    let (t, face) = match texture(c, target) { Some(t) => t, None => return };
    if let Some(i) = internal { let f = match stored(i, i, 0x1401) { Some(f) => f, None => { c.fail(INVALID_ENUM); return; } }; t.set(level.max(0) as usize, face, Some(Level::new(f, w as usize, h as usize, 1))); }
    let d = match t.edit(level.max(0) as usize, face, true) { Some(d) => d, None => { c.fail(INVALID_OPERATION); return; } };
    if at[2].max(0) as usize >= d.d { c.fail(INVALID_VALUE); return; }
    d.solid.set(false);
    for j in 0..h {
        let (gy, dy) = (y + j, at[1] + j);
        if gy < 0 || gy >= lh || dy < 0 || dy as usize >= d.h { continue; }
        let sy = if flip { lh - 1 - gy } else { gy } as usize;
        for i in 0..w {
            let (gx, dx) = (x + i, at[0] + i);
            if gx < 0 || gx >= lw || dx < 0 || dx as usize >= d.w { continue; }
            let p = sbase.as_ptr().wrapping_add(sy * srow + gx as usize * ssize);
            let o = d.at(dx as usize, dy as usize, at[2].max(0) as usize);
            let o = unsafe { d.px.as_mut_ptr().add(o) };
            if sf == d.f { unsafe { std::ptr::copy_nonoverlapping(p, o, ssize); } } else { put(d.f, o, get(sf, p)); }
        }
    }
    auto(c, target, level);
}
fn blit(c: &mut Context, s: [i32; 4], d: [i32; 4], mask: u32, linear: bool) {
    let (sf, sd) = (c.complete(c.fr), c.complete(c.fd));
    let ((dw, dh), (sw, sh)) = match (sd, sf) { (Ok(d), Ok(s)) => (d, s), _ => { c.fail(INVALID_FRAMEBUFFER); return; } };
    c.flush();
    let clip = if c.sci { [c.scis[0], c.scis[1], c.scis[0] + c.scis[2], c.scis[1] + c.scis[3]] } else { [0, 0, dw, dh] };
    let (x0, x1, y0, y1) = (d[0].min(d[2]).max(0).max(clip[0]), d[0].max(d[2]).min(dw).min(clip[2]), d[1].min(d[3]).max(0).max(clip[1]), d[1].max(d[3]).min(dh).min(clip[3]));
    if x0 >= x1 || y0 >= y1 { return; }
    let map = |v: i32, d0: i32, d1: i32, s0: i32, s1: i32| s0 as f32 + (v as f32 + 0.5 - d0 as f32) * (s1 - s0) as f32 / (d1 - d0) as f32;
    let level = |c: &mut Context, a: Att| -> Option<(*mut Level, usize)> { match a { Att::Render(n) => { let r = c.s().ren.get_mut(&n)?; let (f, w, h) = (r.f, r.w, r.h); Some((r.lv.get_or_insert_with(|| Level::new(f, w, h, 1)) as *mut Level, 0)) } Att::Tex(n, l, z) => { let t = c.s().tex.get_mut(&n)?; let cube = t.dim == Dim::Cube; Some((t.edit(l as usize, if cube { z as usize } else { 0 }, true)? as *mut Level, if cube { 0 } else { z as usize })) } _ => None } };
    let mut jobs: Vec<((*mut Level, usize, bool), (*mut Level, usize, bool), bool)> = vec![];
    if mask & 0x4000 != 0 {
        let src = match reading(c) { Some((_, _, fl, l, z)) => (l as *mut Level, z, fl), None => return };
        if c.fd == 0 { let s = surf(c.draw.as_ref().unwrap()); s.real(true); c.last = None; c.dirty = true; jobs.push((src, (s.px.as_mut().unwrap(), 0, true), linear)); }
        else { let f = c.fbos[&c.fd].clone(); for (i, a) in f.col.iter().enumerate() { if *a != Att::None && f.to.get(i).copied().flatten().is_some() { if let Some((l, z)) = level(c, *a) { unsafe { (*l).solid.set(false); } jobs.push((src, (l, z, false), linear)); } } } }
    }
    if mask & 0x500 != 0 && c.fr != 0 && c.fd != 0 {
        let (a, b) = (c.fbos[&c.fr].clone(), c.fbos[&c.fd].clone());
        let (a, b) = if mask & 0x100 != 0 { (a.z, b.z) } else { (a.st, b.st) };
        if let (Some(s), Some(d)) = (level(c, a), level(c, b)) { jobs.push(((s.0, s.1, false), (d.0, d.1, false), false)); }
    }
    for ((sl, sz, sflip), (dl, dz, dflip), lin) in jobs {
        let (sl, dl) = unsafe { (&*sl, &mut *dl) };
        for y in y0..y1 {
            let fy = map(y, d[1], d[3], s[1], s[3]);
            let dy = if dflip { dh - 1 - y } else { y } as usize;
            for x in x0..x1 {
                let fx = map(x, d[0], d[2], s[0], s[2]);
                if fx < 0. || fy < 0. || fx >= sw as f32 || fy >= sh as f32 { continue; }
                let at = |x: i32, y: i32| { let (x, y) = (x.clamp(0, sw - 1) as usize, y.clamp(0, sh - 1)); let y = if sflip { sh - 1 - y } else { y } as usize; unsafe { sl.px.as_ptr().add(sl.at(x, y, sz)) } };
                let o = dl.at(x as usize, dy, dz);
                let o = unsafe { dl.px.as_mut_ptr().add(o) };
                if lin && sl.f.class() != Class::Ints {
                    let (u, v) = (fx - 0.5, fy - 0.5);
                    let (iu, iv) = (u.floor(), v.floor());
                    let (p, q) = (u - iu, v - iv);
                    let g = |x: i32, y: i32| get(sl.f, at(iu as i32 + x, iv as i32 + y));
                    let (a, b, e, h) = (g(0, 0), g(1, 0), g(0, 1), g(1, 1));
                    put(dl.f, o, std::array::from_fn(|k| (a[k] * (1. - p) + b[k] * p) * (1. - q) + (e[k] * (1. - p) + h[k] * p) * q));
                } else { let p = at(fx as i32, fy as i32); if sl.f == dl.f { unsafe { std::ptr::copy_nonoverlapping(p, o, sl.f.size()); } } else { put(dl.f, o, get(sl.f, p)); } }
            }
        }
    }
}

// ---- programs ----
fn linked(c: &Context, p: u32) -> Option<Rc<Linked>> { c.s().pr.get(&p).and_then(|p| p.linked.clone()) }
/// Place and name of a member of an array: "a[3]" -> ("a", 3)
fn indexed(n: &str) -> (&str, u32) { match n.strip_suffix(']').and_then(|s| s.rsplit_once('[')) { Some((b, i)) => (b, i.parse().unwrap_or(u32::MAX)), None => (n, 0) } }
fn uniform_loc(l: &Linked, n: &str) -> i32 {
    let find = |n: &str| l.unis.iter().find(|u| u.name == n && u.block.is_none());
    if let Some(u) = find(n) { return u.loc; }
    let (b, i) = indexed(n);
    match find(b) { Some(u) if i < u.ty.n => u.loc + i as i32, _ => -1 }
}
/// Values for a uniform: `n` numbers for each of `count` elements
fn set_uniform(c: &mut Context, prog: u32, loc: i32, n: usize, count: i32, float: bool, get: &dyn Fn(usize) -> u32) {
    if loc < 0 { return; }
    let p = match c.s().pr.get_mut(&prog) { Some(p) => p, None => { c.fail(INVALID_OPERATION); return; } };
    let l = match &p.linked { Some(l) => l.clone(), None => { c.fail(INVALID_OPERATION); return; } };
    let (u, e) = match l.locs.get(loc as usize) { Some(x) => *x, None => { c.fail(INVALID_OPERATION); return; } };
    let u = &l.unis[u as usize];
    let one = u.ty.one();
    if n != one || count < 0 || count > 1 && u.ty.n == 0 { c.fail(if count < 0 { INVALID_VALUE } else { INVALID_OPERATION }); return; }
    let isf = u.ty.b == B::F;
    if isf != float && u.ty.b != B::Z { c.fail(INVALID_OPERATION); return; }
    let left = (u.ty.n.max(1) - e) as usize;
    let at = u.at as usize + e as usize * one;
    let mut diff = false;
    for k in 0..(count as usize).min(left) * one {
        let v = get(k);
        let v = if u.ty.b == B::Z { mask(if float { f(v) != 0. } else { v != 0 }) } else { v };
        let o = &mut p.vals[at + k];
        if *o != v { *o = v; diff = true; }
    }
    if diff { p.gen = p.gen.wrapping_add(1); c.dirty = true; }
}
fn matrix(c: &mut Context, prog: u32, loc: i32, count: i32, tr: bool, p: u64, cols: usize, rows: usize) {
    if p < 4096 { return; }
    set_uniform(c, prog, loc, cols * rows, count, true, &|k| { let (m, i) = (k / (cols * rows), k % (cols * rows)); let (cc, r) = (i / rows, i % rows); r32(p, m * cols * rows + if tr { r * cols + cc } else { i }) });
}
fn link_program(c: &mut Context, n: u32) {
    let s = c.s();
    let p = match s.pr.get(&n) { Some(p) => p, None => { c.fail(INVALID_VALUE); return; } };
    let half = |frag: bool| p.sh.iter().filter_map(|k| s.sh.get(k)).find(|k| k.frag == frag);
    let r = match (half(false), half(true)) {
        (Some(v), Some(f)) => match (&v.stage, &f.stage) { (Some(v), Some(f)) => link(v, f, &p.bound, &p.xfb), _ => Err("a shader that belongs to it is not compiled".into()) },
        _ => Err("missing a vertex or fragment shader".into()),
    };
    let p = s.pr.get_mut(&n).unwrap();
    p.gen = p.gen.wrapping_add(1);
    match r { Ok(l) => { p.vals = vec![0; l.nuni]; p.linked = Some(Rc::new(l)); p.log.clear(); } Err(e) => { p.linked = None; p.log = format!("ERROR: {e}\n"); } }
    c.dirty = true;
    c.last = None;
    c.vsh = None;
}
fn unref_shader(c: &Context, n: u32) { if let Some(s) = c.s().sh.get_mut(&n) { s.refs = s.refs.saturating_sub(1); if s.gone && s.refs == 0 { c.s().sh.remove(&n); } } }

// ---- questions ----
enum Val { Num(Vec<i64>), Real(Vec<f32>), Yes(Vec<bool>) }
pub const EXT2: &str = "GL_OES_rgb8_rgba8 GL_OES_texture_npot GL_OES_packed_depth_stencil GL_OES_depth24 GL_OES_depth_texture GL_OES_element_index_uint GL_OES_standard_derivatives GL_OES_vertex_array_object GL_OES_mapbuffer GL_EXT_texture_format_BGRA8888 GL_EXT_discard_framebuffer GL_OES_compressed_ETC1_RGB8_texture GL_OES_EGL_image GL_OES_EGL_image_external GL_OES_texture_float GL_OES_texture_half_float GL_OES_texture_float_linear GL_OES_texture_half_float_linear GL_EXT_blend_minmax GL_EXT_shader_texture_lod GL_EXT_sRGB GL_EXT_texture_rg GL_EXT_texture_storage GL_EXT_map_buffer_range GL_EXT_unpack_subimage GL_EXT_instanced_arrays GL_ANGLE_instanced_arrays GL_EXT_color_buffer_half_float GL_EXT_frag_depth GL_OES_required_internalformat GL_NV_pack_subimage GL_OES_surfaceless_context";
/// What only the renderer here can: an attachment never has more than one sample for each pixel in memory, so the texture is all there is.
const OWN2: &str = " GL_EXT_multisampled_render_to_texture";
pub const EXT3: &str = " GL_EXT_color_buffer_float GL_OES_EGL_image_external_essl3 GL_EXT_draw_buffers";
pub const EXT1: &str = "GL_OES_framebuffer_object GL_OES_rgb8_rgba8 GL_OES_texture_npot GL_OES_packed_depth_stencil GL_OES_depth24 GL_OES_vertex_array_object GL_OES_mapbuffer GL_EXT_texture_format_BGRA8888 GL_OES_compressed_ETC1_RGB8_texture GL_OES_EGL_image GL_OES_EGL_image_external GL_OES_draw_texture GL_OES_blend_func_separate GL_OES_blend_subtract GL_OES_blend_equation_separate GL_OES_point_sprite GL_OES_point_size_array GL_OES_texture_env_crossbar GL_OES_element_index_uint GL_OES_stencil_wrap GL_OES_texture_mirrored_repeat GL_OES_read_format GL_OES_compressed_paletted_texture GL_EXT_discard_framebuffer";
fn extensions(c: &Context) -> String { match c.ver { 1 => EXT1.into(), 2 => format!("{EXT2}{OWN2}"), _ => format!("{EXT2}{OWN2}{EXT3}") } }
const FACT: [u32; 15] = [0, 1, 0x300, 0x301, 0x302, 0x303, 0x304, 0x305, 0x306, 0x307, 0x308, 0x8001, 0x8002, 0x8003, 0x8004];
fn factor(e: u32) -> Option<u8> { FACT.iter().position(|f| *f == e).map(|k| k as u8) }
const EQ: [u32; 5] = [0x8006, 0x800a, 0x800b, 0x8007, 0x8008];
const SOP: [u32; 8] = [0x1e00, 0, 0x1e01, 0x1e02, 0x1e03, 0x150a, 0x8507, 0x8508];
fn sop(e: u32) -> Option<u8> { SOP.iter().position(|f| *f == e).map(|k| k as u8) }
const TBIND: [u32; 5] = [0x8069, 0x8514, 0x806a, 0x8c1d, 0x8d67];
fn ask(c: &mut Context, e: u32) -> Option<Val> {
    use Val::*;
    let one = |v: u32| Some(Num(vec![v as i64]));
    if let Some(k) = TBIND.iter().position(|t| *t == e) { return one(c.units[c.unit][k]); }
    let bits = |c: &Context| -> [u32; 6] { let (f, z, s) = if c.fd == 0 { match &c.draw { Some(s) => { let s = surf(s); (s.f, s.z, s.st) } None => (F::Rgba8, true, true) } } else { let f = &c.fbos[&c.fd]; (c.att_size(&f.col[0]).map_or(F::Rgba8, |s| s.2), f.z != Att::None, f.st != Att::None) }; let k = match f { F::Rgb565 => [5, 6, 5, 0], F::Rgba4 => [4; 4], F::Rgb5a1 => [5, 5, 5, 1], F::Rgba16f => [16; 4], f if f.alpha() => [8; 4], _ => [8, 8, 8, 0] }; [k[0], k[1], k[2], k[3], if z { 24 } else { 0 }, if s { 8 } else { 0 }] };
    let st = |i: usize| c.sten[i];
    let m = c.mix[0];
    match e {
        0x0d33 | 0x851c | 0x84e8 => one(MAX as u32), 0x8073 => one(1024), 0x88ff => one(1024), 0x8d6b..=0x8d6c => one(MAX as u32),
        0x8872 | 0x8b4c => one(16), 0x8b4d => one(UNITS as u32), 0x8869 => one(ATTRS as u32), 0x84e2 => one(4), 0x0d31 => one(8), 0x0d32 => one(6), 0x0d36 | 0x0d38 | 0x0d39 => one(32),
        0x8dfb => one(256), 0x8dfd => one(224), 0x8dfc => one(15), 0x8b4a => one(1024), 0x8b49 => one(896), 0x8b4b => one(60), 0x9122 => one(64), 0x9125 => one(60), 0x8a2b | 0x8a2d => one(12), 0x8a2e => one(24), 0x8a2f => one(36), 0x8a30 => one(65536), 0x8a31 | 0x8a33 => one(1024 + 12 * 16384), 0x8a34 => one(16),
        0x8824 | 0x8cdf => one(DRAWS as u32), 0x8d57 => one(4), 0x8c8a => one(64), 0x8c8b | 0x8c80 => one(4), 0x80e9 => one(1 << 20), 0x80e8 => one(1 << 20), 0x8d6d => one(MAX as u32), 0x84fd => Some(Real(vec![15.])), 0x8904 => Some(Num(vec![-8])), 0x8905 => one(7), 0x9111 => Some(Num(vec![0x7fff_ffff])),
        0x821b => one(c.ver as u32), 0x821c => one((c.ver == 1) as u32), 0x821d => one(extensions(c).split(' ').count() as u32),
        0x846d => Some(Real(vec![1., 1024.])), 0x846e => Some(Real(vec![1., 64.])), 0x0b12 => Some(Real(vec![1., 1024.])), 0x0b22 => Some(Real(vec![1., 64.])), 0x0d3a => Some(Num(vec![MAX as i64, MAX as i64])), 0x0d50 => one(4),
        0x86a2 => one(11), 0x86a3 => Some(Num([0x8d64, 0x9274, 0x9275, 0x9276, 0x9277, 0x9278, 0x9279, 0x9270, 0x9271, 0x9272, 0x9273].to_vec())), 0x8df8 | 0x8df9 => one(0), 0x8dfa => Some(Yes(vec![true])), 0x87fe | 0x87ff => one(0),
        0x8b9a => one(0x1401), 0x8b9b => one(0x1908), 0x80a8 | 0x80a9 => one(0), 0x8caa => one(c.fr), 0x8ca6 => one(c.fd), 0x8ca7 => one(c.rb),
        0x0d52..=0x0d55 => { let b = bits(c); one(b[e as usize - 0x0d52]) } 0x0d56 => { let b = bits(c); one(b[4]) } 0x0d57 => { let b = bits(c); one(b[5]) }
        0x8894 => one(c.arr), 0x8895 => { let v = c.v().elem; one(v) } 0x8f36 => one(c.cpr), 0x8f37 => one(c.cpw), 0x88ed => one(c.packb), 0x88ef => one(c.unpackb), 0x8a28 => one(c.ubo), 0x8c8f => one(c.xbuf), 0x85b5 => one(c.vao), 0x8b8d => one(c.prog), 0x84e0 => one(0x84c0 + c.unit as u32), 0x8919 => one(c.usamp[c.unit]), 0x8e25 => one(c.xfb),
        0x0ba2 => Some(Num(c.view.iter().map(|v| *v as i64).collect())), 0x0c10 => Some(Num(c.scis.iter().map(|v| *v as i64).collect())), 0x0b70 => Some(Real(vec![c.near, c.far])), 0x0c22 => Some(Real(c.clear.to_vec())), 0x0b73 => Some(Real(vec![c.zclear])), 0x0b91 => one(c.sclear as u32), 0x8005 => Some(Real(m.k.to_vec())),
        0x0c23 => Some(Yes((0..4).map(|k| m.mask >> k & 1 != 0).collect())), 0x0b72 => Some(Yes(vec![c.zmask])), 0x0b74 => one(0x200 + c.zfunc as u32), 0x0b45 => one(c.cullf), 0x0b46 => one(if c.ccw { 0x901 } else { 0x900 }), 0x0b21 => Some(Real(vec![c.line])), 0x8038 => Some(Real(vec![c.poly.0])), 0x2a00 => Some(Real(vec![c.poly.1])),
        0x80c9 | 0x0be1 => one(FACT[m.c[0] as usize]), 0x80c8 | 0x0be0 => one(FACT[m.c[1] as usize]), 0x80cb => one(FACT[m.a[0] as usize]), 0x80ca => one(FACT[m.a[1] as usize]), 0x8009 => one(EQ[m.eq[0] as usize]), 0x883d => one(EQ[m.eq[1] as usize]),
        0x0b92 => one(0x200 + st(0).func as u32), 0x0b97 => one(st(0).refv as u32), 0x0b93 => one(st(0).rmask as u32), 0x0b98 => one(st(0).wmask as u32), 0x0b94 | 0x0b95 | 0x0b96 => one(SOP[st(0).op[e as usize - 0x0b94] as usize]),
        0x8800 => one(0x200 + st(1).func as u32), 0x8ca3 => one(st(1).refv as u32), 0x8ca4 => one(st(1).rmask as u32), 0x8ca5 => one(st(1).wmask as u32), 0x8801..=0x8803 => one(SOP[st(1).op[e as usize - 0x8801] as usize]),
        0x0d05 => one(c.pack.align as u32), 0x0cf5 => one(c.unpack.align as u32), 0x0cf2 => one(c.unpack.row as u32), 0x806e => one(c.unpack.rows as u32), 0x0cf4 => one(c.unpack.skip[0] as u32), 0x0cf3 => one(c.unpack.skip[1] as u32), 0x806d => one(c.unpack.skip[2] as u32), 0x0d02 => one(c.pack.row as u32), 0x0d04 => one(c.pack.skip[0] as u32), 0x0d03 => one(c.pack.skip[1] as u32),
        0x8192 | 0x84ff => one(0x1100), 0x0c02 => one(if c.fd == 0 { 0x405 } else { c.fbos[&c.fd].from.map_or(0, |k| 0x8ce0 + k as u32) }), 0x8825..=0x8828 => { let k = e as usize - 0x8825; one(if c.fd == 0 { if k == 0 { 0x405 } else { 0 } } else { c.fbos[&c.fd].to.get(k).copied().flatten().map_or(0, |k| 0x8ce0 + k as u32) }) }
        0x8b8b => one(0x1100), 0x8e24 | 0x8e23 => Some(Yes(vec![false])), 0x80aa => Some(Real(vec![1.])), 0x80ab => Some(Yes(vec![false])), 0x82e8 => one(256), 0x0c01 => one(0x405), 0x9143 | 0x9144 | 0x9145 => one(1),
        0x0b90 | 0x0b71 | 0x0be2 | 0x0b44 | 0x0c11 | 0x8037 | 0x0bd0 | 0x809e | 0x80a0 | 0x8d69 | 0x8c89 => { let v = enabled(c, e); Some(Yes(vec![v])) }
        _ => one::ask(c, e).map(Real),
    }
}
fn answer(c: &mut Context, e: u32, p: u64, how: u8) {
    let v = match ask(c, e) { Some(v) => v, None => { c.fail(INVALID_ENUM); return; } };
    let l: Vec<f64> = match &v { Val::Num(v) => v.iter().map(|x| *x as f64).collect(), Val::Real(v) => v.iter().map(|x| *x as f64).collect(), Val::Yes(v) => v.iter().map(|x| *x as u32 as f64).collect() };
    for (k, x) in l.into_iter().enumerate() { match how { b'i' => w32(p, k, if let Val::Real(_) = v { x.round() } else { x } as i64 as u32), b'f' => w32(p, k, b(x as f32)), b'x' => w32(p, k, (x * if let Val::Real(_) = v { 65536. } else { 65536. }) as i64 as i32 as u32), b'l' => w64(p, k, x as i64 as u64), _ => if p >= 4096 { unsafe { *(p as usize as *mut u8).add(k) = (x != 0.) as u8; } } } }
}
fn enabled(c: &Context, e: u32) -> bool { match e { 0x0b71 => c.ztest, 0x0b90 => c.sttest, 0x0be2 => c.mix[0].on, 0x0b44 => c.cull, 0x0c11 => c.sci, 0x8037 => c.poff, 0x0bd0 => c.dither, 0x8d69 => c.restart, 0x8c89 => c.nodraw, _ => c.fixed.as_ref().map_or(false, |f| f.enabled(e)) } }
fn enable(c: &mut Context, e: u32, on: bool) -> u64 {
    match e { 0x0b71 => c.ztest = on, 0x0b90 => c.sttest = on, 0x0be2 => for m in c.mix.iter_mut() { m.on = on; }, 0x0b44 => c.cull = on, 0x0c11 => c.sci = on, 0x8037 => c.poff = on, 0x0bd0 => c.dither = on, 0x8d69 => c.restart = on, 0x8c89 => c.nodraw = on, 0x809e | 0x80a0 | 0x809d | 0x92e0 | 0x8242 => {} _ => { let u = c.unit; if !c.fixed.as_mut().map_or(false, |f| f.enable(e, on, u)) { return c.fail(INVALID_ENUM); } } }
    c.dirty = true;
    0
}
fn string(c: &mut Context, e: u32) -> u64 {
    let s = match e {
        0x1f00 => "Tinydroid".to_string(), 0x1f01 => "Tinydroid".into(),
        0x1f02 => match c.ver { 1 => "OpenGL ES-CM 1.1 Tinydroid".into(), 2 => "OpenGL ES 2.0 Tinydroid".into(), _ => "OpenGL ES 3.0 Tinydroid".into() },
        0x8b8c if c.ver > 1 => if c.ver == 2 { "OpenGL ES GLSL ES 1.00".into() } else { "OpenGL ES GLSL ES 3.00".into() },
        0x1f03 => extensions(c),
        e if e >> 16 == 1 => match extensions(c).split(' ').nth(e as usize & 0xffff) { Some(s) => s.into(), None => return c.fail(INVALID_VALUE) },
        _ => return c.fail(INVALID_ENUM),
    };
    constant(c, e, s)
}
/// A text whose address stays the same
pub fn constant(c: &mut Context, e: u32, s: String) -> u64 { if let Some(x) = c.strs.iter().find(|x| x.0 == e) { return x.1.as_ptr() as usize as u64; } c.strs.push((e, std::ffi::CString::new(s).unwrap_or_default())); c.strs.last().unwrap().1.as_ptr() as usize as u64 }

// ---- objects ----
fn buffer_at(c: &mut Context, t: u32) -> Option<&mut u32> { Some(match t { 0x8892 => &mut c.arr, 0x8893 => &mut c.vaos.get_mut(&c.vao).unwrap().elem, 0x8f36 => &mut c.cpr, 0x8f37 => &mut c.cpw, 0x88eb => &mut c.packb, 0x88ec => &mut c.unpackb, 0x8a11 => &mut c.ubo, 0x8c8e => &mut c.xbuf, _ => return None }) }
fn buffer(c: &mut Context, t: u32) -> Option<&'static mut Buffer> { let n = match buffer_at(c, t) { Some(n) => *n, None => { c.fail(INVALID_ENUM); return None; } }; match c.s().buf.get_mut(&n) { Some(b) if n != 0 => Some(b), _ => { c.fail(INVALID_OPERATION); None } } }
fn names(p: u64, n: i32) -> Vec<u32> { (0..n.max(0) as usize).map(|k| r32(p, k)).collect() }
fn param(t: &mut Samp, e: u32, v: f32) -> Result<bool, u32> {
    let i = v as i32 as u32;
    match e {
        0x2801 => { let (m, l) = match i { 0x2600 => (false, 0), 0x2601 => (true, 0), 0x2700 => (false, 1), 0x2701 => (true, 1), 0x2702 => (false, 2), 0x2703 => (true, 2), _ => return Err(INVALID_ENUM) }; t.min = m; t.mip = l; }
        0x2800 => t.mag = match i { 0x2600 => false, 0x2601 => true, _ => return Err(INVALID_ENUM) },
        0x2802 | 0x2803 | 0x8072 => t.wrap[match e { 0x2802 => 0, 0x2803 => 1, _ => 2 }] = match i { 0x2901 => Wrap::Repeat, 0x812f | 0x2900 | 0x812d => Wrap::Clamp, 0x8370 => Wrap::Mirror, _ => return Err(INVALID_ENUM) },
        0x813a => t.lo = v, 0x813b => t.hi = v,
        0x884c => t.cmp = if i == 0x884e { Some(t.fun) } else { None }, 0x884d => { t.fun = i.wrapping_sub(0x200).min(7) as u8; t.cmp = t.cmp.map(|_| t.fun); }
        _ => return Ok(false),
    }
    Ok(true)
}
fn param_of(t: &Samp, e: u32) -> Option<f32> {
    let w = |w: Wrap| match w { Wrap::Repeat => 0x2901, Wrap::Clamp => 0x812f, Wrap::Mirror => 0x8370 } as f32;
    Some(match e { 0x2801 => (match (t.min, t.mip) { (false, 0) => 0x2600, (true, 0) => 0x2601, (false, 1) => 0x2700, (true, 1) => 0x2701, (false, _) => 0x2702, _ => 0x2703 }) as f32, 0x2800 => if t.mag { 0x2601 as f32 } else { 0x2600 as f32 }, 0x2802 => w(t.wrap[0]), 0x2803 => w(t.wrap[1]), 0x8072 => w(t.wrap[2]), 0x813a => t.lo, 0x813b => t.hi, 0x884c => if t.cmp.is_some() { 0x884e as f32 } else { 0. }, 0x884d => 0x200 as f32 + t.cmp.unwrap_or(3) as f32, _ => return None })
}
fn tex_param(c: &mut Context, target: u32, e: u32, v: f32) -> u64 {
    let (t, _) = match texture(c, target) { Some(t) => t, None => return 0 };
    t.snap = None;
    match param(&mut t.smp, e, v) { Ok(true) => return 0, Err(e) => return c.fail(e), _ => {} }
    let i = v as i32 as u32;
    match e { 0x813c => t.base = i as usize, 0x813d => t.max = i as usize, 0x8e42..=0x8e45 => t.swz[e as usize - 0x8e42] = match i { 0 => 4, 1 => 5, _ => (i.wrapping_sub(0x1903) & 3) as u8 }, 0x8191 => t.auto = v != 0., 0x84fe | 0x8b9d | 0x8a48 | 0x8066 | 0x87ff | 0x93a2 => {} _ => { return c.fail(INVALID_ENUM); } }
    0
}
fn attach(c: &mut Context, target: u32, at: u32, a: Att) -> u64 {
    let n = if target == 0x8ca8 { c.fr } else { c.fd };
    if n == 0 { return c.fail(INVALID_OPERATION); }
    if n == c.fd { c.flush(); }
    c.dirty = true;
    let f = c.fbos.get_mut(&n).unwrap();
    match at { 0x8ce0..=0x8ce7 => { f.col[at as usize - 0x8ce0] = a; if at == 0x8ce0 { f.samples = 0; } } 0x8d00 => f.z = a, 0x8d20 => f.st = a, 0x821a => { f.z = a; f.st = a; } _ => return c.fail(INVALID_ENUM) }
    0
}
fn side(c: &mut Context, face: u32, set: impl Fn(&mut Side)) -> u64 { if !matches!(face, 0x404 | 0x405 | 0x408) { return c.fail(INVALID_ENUM); } if face != 0x405 { set(&mut c.sten[0]); } if face != 0x404 { set(&mut c.sten[1]); } c.dirty = true; 0 }
fn pointer(c: &mut Context, i: usize, n: u32, ty: u32, norm: bool, int: bool, stride: u32, p: u64) -> u64 { let bgra = n == 0x80e1; let _ = bgra; if i >= ATTRS || !(1..=4).contains(&n) { return c.fail(INVALID_VALUE); } let buf = c.arr; let a = &mut c.v().at[i]; *a = Attrib { on: a.on, div: a.div, n: n as u8, ty, norm, int, stride, ptr: p, buf }; 0 }
fn current(c: &mut Context, i: usize, v: [u32; 4]) -> u64 { if i >= ATTRS { return c.fail(INVALID_VALUE); } c.cur[i] = v; 0 }
fn mix(c: &mut Context, k: Option<usize>, set: impl Fn(&mut Mix)) -> u64 { for (i, m) in c.mix.iter_mut().enumerate() { if k.map_or(true, |k| k == i) { set(m); } } c.dirty = true; 0 }
fn render_storage(c: &mut Context, internal: u32, w: i32, h: i32, samples: u32) -> u64 {
    let f = match stored(internal, 0, 0) { Some(f) => f, None => return c.fail(INVALID_ENUM) };
    if w < 0 || h < 0 || w > MAX as i32 || h > MAX as i32 { return c.fail(INVALID_VALUE); }
    c.flush();
    let n = c.rb;
    match c.s().ren.get_mut(&n) { Some(r) => { *r = Render { f, code: internal, w: w as usize, h: h as usize, samples, lv: None }; 0 } None => c.fail(INVALID_OPERATION) }
}
fn active(l: &Linked, k: u32, attr: bool) -> Option<(String, u32, u32)> { if attr { l.attrs.get(k as usize).map(|a| (a.name.clone(), a.ty.n.max(1), enum_of(&a.ty))) } else { l.unis.get(k as usize).map(|u| (if u.ty.n > 0 { format!("{}[0]", u.name) } else { u.name.clone() }, u.ty.n.max(1), enum_of(&u.ty))) } }
fn wiped(c: &mut Context, buf: u32, k: i32, v: [u32; 4], z: Option<f32>, s: Option<u8>) -> u64 { match buf { 0x1800 => super::draw::clear(c, vec![(k as u8, v)], None, None), 0x1801 => super::draw::clear(c, vec![], z, None), 0x1802 => super::draw::clear(c, vec![], None, s), 0x84f9 => super::draw::clear(c, vec![], z, s), _ => return c.fail(INVALID_ENUM) } 0 }
use super::draw::{draw, Source};

macro_rules! uni { ($n:expr, $float:expr) => { |c, a| { let p = c.prog; let v: [u32; 4] = std::array::from_fn(|k| if $float { b(a.f[k]) } else { a.u(k + 1) }); set_uniform(c, p, a.n(0), $n, 1, $float, &|k| v[k]); 0 } } }
macro_rules! univ { ($n:expr, $float:expr) => { |c, a| { let (g, p) = (c.prog, a.p(2)); if p >= 4096 { set_uniform(c, g, a.n(0), $n, a.n(1), $float, &|k| r32(p, k)); } 0 } } }
macro_rules! puni { ($n:expr, $float:expr) => { |c, a| { let v: [u32; 4] = std::array::from_fn(|k| if $float { b(a.f[k]) } else { a.u(k + 2) }); set_uniform(c, a.u(0), a.n(1), $n, 1, $float, &|k| v[k]); 0 } } }
macro_rules! puniv { ($n:expr, $float:expr) => { |c, a| { let p = a.p(3); if p >= 4096 { set_uniform(c, a.u(0), a.n(1), $n, a.n(2), $float, &|k| r32(p, k)); } 0 } } }
macro_rules! mat { ($c:expr, $r:expr) => { |c, a| { let p = c.prog; matrix(c, p, a.n(0), a.n(1), a.z(2), a.p(3), $c, $r); 0 } } }
macro_rules! gen { ($map:ident, $make:expr) => { |c, a| { for k in 0..a.n(0).max(0) as usize { let n = c.s().name(); c.s().$map.insert(n, $make); w32(a.p(1), k, n); } 0 } } }

/// Nothing that our renderer can do; it does not say so either.
fn later(c: &mut Context, _: &A) -> u64 { c.fail(INVALID_OPERATION) }
pub static API: &[(&str, Fun)] = &[
    ("glGetError", |c, _| std::mem::take(&mut c.err) as u64),
    ("glGetString", |c, a| string(c, a.u(0))),
    ("glGetStringi", |c, a| if a.u(0) == 0x1f03 { string(c, 1 << 16 | a.u(1)) } else { c.fail(INVALID_ENUM) }),
    ("glGetIntegerv", |c, a| { answer(c, a.u(0), a.p(1), b'i'); 0 }), ("glGetFloatv", |c, a| { answer(c, a.u(0), a.p(1), b'f'); 0 }), ("glGetBooleanv", |c, a| { answer(c, a.u(0), a.p(1), b'z'); 0 }), ("glGetInteger64v", |c, a| { answer(c, a.u(0), a.p(1), b'l'); 0 }), ("glGetFixedv", |c, a| { answer(c, a.u(0), a.p(1), b'x'); 0 }),
    ("glGetIntegeri_v", |c, a| { let r = c.ubind[a.u(1) as usize % 36]; w32(a.p(2), 0, match a.u(0) { 0x8a28 => r.buf, 0x8a29 => r.off as u32, 0x8a2a => r.len as u32, _ => 0 }); 0 }),
    ("glGetInteger64i_v", |c, a| { let r = c.ubind[a.u(1) as usize % 36]; w64(a.p(2), 0, match a.u(0) { 0x8a28 => r.buf as u64, 0x8a29 => r.off as u64, 0x8a2a => r.len as u64, _ => 0 }); 0 }),
    ("glEnable", |c, a| enable(c, a.u(0), true)), ("glDisable", |c, a| enable(c, a.u(0), false)), ("glIsEnabled", |c, a| enabled(c, a.u(0)) as u64),
    ("glHint", |_, _| 0), ("glFlush", |c, _| { if c.fd != 0 { c.flush(); } 0 }), ("glFinish", |c, _| { if c.fd != 0 { c.flush(); } 0 }),
    ("glViewport", |c, a| { if a.n(2) < 0 || a.n(3) < 0 { return c.fail(INVALID_VALUE); } c.view = [a.n(0), a.n(1), a.n(2).min(MAX as i32), a.n(3).min(MAX as i32)]; c.dirty = true; 0 }),
    ("glScissor", |c, a| { if a.n(2) < 0 || a.n(3) < 0 { return c.fail(INVALID_VALUE); } c.scis = [a.n(0), a.n(1), a.n(2), a.n(3)]; c.dirty = true; 0 }),
    ("glDepthRangef", |c, a| { c.near = clamp(a.f[0], 0., 1.); c.far = clamp(a.f[1], 0., 1.); 0 }), ("glDepthFunc", |c, a| { if a.u(0) & !7 != 0x200 { return c.fail(INVALID_ENUM); } c.zfunc = a.u(0) as u8 & 7; c.dirty = true; 0 }), ("glDepthMask", |c, a| { c.zmask = a.z(0); c.dirty = true; 0 }),
    ("glClearColor", |c, a| { c.clear = std::array::from_fn(|k| a.f[k]); 0 }), ("glClearDepthf", |c, a| { c.zclear = clamp(a.f[0], 0., 1.); 0 }), ("glClearStencil", |c, a| { c.sclear = a.n(0) as u8; 0 }),
    ("glClear", |c, a| { let m = a.u(0); let v = c.clear.map(b); let col = if m & 0x4000 != 0 { (0..DRAWS as u8 * 2).map(|k| (k, v)).collect() } else { vec![] }; let (z, s) = (if m & 0x100 != 0 { Some(c.zclear) } else { None }, if m & 0x400 != 0 { Some(c.sclear) } else { None }); super::draw::clear(c, col, z, s); 0 }),
    ("glClearBufferfv", |c, a| { let v: [u32; 4] = std::array::from_fn(|k| if a.u(0) == 0x1801 && k > 0 { 0 } else { r32(a.p(2), k) }); wiped(c, a.u(0), a.n(1), v, Some(f(v[0])), None) }), ("glClearBufferiv", |c, a| { let v: [u32; 4] = std::array::from_fn(|k| if a.u(0) == 0x1802 && k > 0 { 0 } else { r32(a.p(2), k) }); wiped(c, a.u(0), a.n(1), v, None, Some(v[0] as u8)) }), ("glClearBufferuiv", |c, a| { let v = std::array::from_fn(|k| r32(a.p(2), k)); wiped(c, a.u(0), a.n(1), v, None, None) }), ("glClearBufferfi", |c, a| wiped(c, a.u(0), a.n(1), [0; 4], Some(a.f[0]), Some(a.n(2) as u8))),
    ("glColorMask", |c, a| { let m = (0..4).map(|k| (a.z(k) as u8) << k).sum(); mix(c, None, |x| x.mask = m) }), ("glColorMaski", |c, a| { let m = (0..4).map(|k| (a.z(k + 1) as u8) << k).sum(); mix(c, Some(a.u(0) as usize), |x| x.mask = m) }),
    ("glBlendFunc", |c, a| match (factor(a.u(0)), factor(a.u(1))) { (Some(s), Some(d)) => mix(c, None, |x| { x.c = [s, d]; x.a = [s, d]; }), _ => c.fail(INVALID_ENUM) }), ("glBlendFuncSeparate", |c, a| match (factor(a.u(0)), factor(a.u(1)), factor(a.u(2)), factor(a.u(3))) { (Some(s), Some(d), Some(e), Some(f)) => mix(c, None, |x| { x.c = [s, d]; x.a = [e, f]; }), _ => c.fail(INVALID_ENUM) }),
    ("glBlendFunci", |c, a| match (factor(a.u(1)), factor(a.u(2))) { (Some(s), Some(d)) => mix(c, Some(a.u(0) as usize), |x| { x.c = [s, d]; x.a = [s, d]; }), _ => c.fail(INVALID_ENUM) }), ("glBlendFuncSeparatei", |c, a| match (factor(a.u(1)), factor(a.u(2)), factor(a.u(3)), factor(a.u(4))) { (Some(s), Some(d), Some(e), Some(f)) => mix(c, Some(a.u(0) as usize), |x| { x.c = [s, d]; x.a = [e, f]; }), _ => c.fail(INVALID_ENUM) }),
    ("glBlendEquation", |c, a| match EQ.iter().position(|e| *e == a.u(0)) { Some(e) => mix(c, None, |x| x.eq = [e as u8; 2]), None => c.fail(INVALID_ENUM) }), ("glBlendEquationSeparate", |c, a| match (EQ.iter().position(|e| *e == a.u(0)), EQ.iter().position(|e| *e == a.u(1))) { (Some(e), Some(f)) => mix(c, None, |x| x.eq = [e as u8, f as u8]), _ => c.fail(INVALID_ENUM) }),
    ("glBlendEquationi", |c, a| match EQ.iter().position(|e| *e == a.u(1)) { Some(e) => mix(c, Some(a.u(0) as usize), |x| x.eq = [e as u8; 2]), None => c.fail(INVALID_ENUM) }), ("glBlendColor", |c, a| { let k = std::array::from_fn(|k| a.f[k]); mix(c, None, |x| x.k = k) }),
    ("glEnablei", |c, a| if a.u(0) == 0x0be2 { mix(c, Some(a.u(1) as usize), |x| x.on = true) } else { c.fail(INVALID_ENUM) }), ("glDisablei", |c, a| if a.u(0) == 0x0be2 { mix(c, Some(a.u(1) as usize), |x| x.on = false) } else { c.fail(INVALID_ENUM) }),
    ("glStencilFunc", |c, a| { let (f, r, m) = (a.u(0) as u8 & 7, a.n(1).clamp(0, 255) as u8, a.u(2) as u8); side(c, 0x408, |s| { s.func = f; s.refv = r; s.rmask = m; }) }), ("glStencilFuncSeparate", |c, a| { let (f, r, m) = (a.u(1) as u8 & 7, a.n(2).clamp(0, 255) as u8, a.u(3) as u8); side(c, a.u(0), |s| { s.func = f; s.refv = r; s.rmask = m; }) }),
    ("glStencilMask", |c, a| { let m = a.u(0) as u8; side(c, 0x408, |s| s.wmask = m) }), ("glStencilMaskSeparate", |c, a| { let m = a.u(1) as u8; side(c, a.u(0), |s| s.wmask = m) }),
    ("glStencilOp", |c, a| match (sop(a.u(0)), sop(a.u(1)), sop(a.u(2))) { (Some(x), Some(y), Some(z)) => side(c, 0x408, |s| s.op = [x, y, z]), _ => c.fail(INVALID_ENUM) }), ("glStencilOpSeparate", |c, a| match (sop(a.u(1)), sop(a.u(2)), sop(a.u(3))) { (Some(x), Some(y), Some(z)) => side(c, a.u(0), |s| s.op = [x, y, z]), _ => c.fail(INVALID_ENUM) }),
    ("glCullFace", |c, a| { if !matches!(a.u(0), 0x404 | 0x405 | 0x408) { return c.fail(INVALID_ENUM); } c.cullf = a.u(0); 0 }), ("glFrontFace", |c, a| { c.ccw = a.u(0) == 0x901; 0 }), ("glLineWidth", |c, a| { if !(a.f[0] > 0.) { return c.fail(INVALID_VALUE); } c.line = a.f[0]; 0 }), ("glPolygonOffset", |c, a| { c.poly = (a.f[0], a.f[1]); c.dirty = true; 0 }), ("glSampleCoverage", |_, _| 0),
    ("glPixelStorei", |c, a| { let (e, v) = (a.u(0), a.n(1)); if v < 0 { return c.fail(INVALID_VALUE); } let v = v as usize; match e { 0x0d05 => c.pack.align = v, 0x0cf5 => c.unpack.align = v, 0x0cf2 => c.unpack.row = v, 0x806e => c.unpack.rows = v, 0x0cf4 => c.unpack.skip[0] = v, 0x0cf3 => c.unpack.skip[1] = v, 0x806d => c.unpack.skip[2] = v, 0x0d02 => c.pack.row = v, 0x0d04 => c.pack.skip[0] = v, 0x0d03 => c.pack.skip[1] = v, _ => return c.fail(INVALID_ENUM) } 0 }),
    ("glReadPixels", |c, a| { read_pixels(c, a.n(0), a.n(1), a.n(2), a.n(3), a.u(4), a.u(5), a.p(6)); 0 }), ("glReadBuffer", |c, a| { if c.fr != 0 { let n = c.fr; c.fbos.get_mut(&n).unwrap().from = if a.u(0) == 0 { None } else { Some((a.u(0) & 7) as u8) }; } 0 }),
    // buffers
    ("glGenBuffers", gen!(buf, Buffer::default())), ("glIsBuffer", |c, a| (a.u(0) != 0 && c.s().buf.contains_key(&a.u(0))) as u64),
    ("glDeleteBuffers", |c, a| { for n in names(a.p(1), a.n(0)) { if n == 0 { continue; } c.s().buf.remove(&n); for x in [0x8892, 0x8893, 0x8f36, 0x8f37, 0x88eb, 0x88ec, 0x8a11, 0x8c8e] { let b = buffer_at(c, x).unwrap(); if *b == n { *b = 0; } } for a in c.v().at.iter_mut() { if a.buf == n { a.buf = 0; a.ptr = 0; } } } c.dirty = true; 0 }),
    ("glBindBuffer", |c, a| { let n = a.u(1); if n != 0 { c.s().buf.entry(n).or_default(); if n > c.s().last { c.s().last = n; } } match buffer_at(c, a.u(0)) { Some(b) => { *b = n; 0 } None => c.fail(INVALID_ENUM) } }),
    ("glBindBufferBase", |c, a| { let n = a.u(2); if n != 0 { c.s().buf.entry(n).or_default(); } let (r, i) = (Range { buf: n, off: 0, len: 0 }, a.u(1) as usize); match a.u(0) { 0x8a11 if i < 36 => { c.ubind[i] = r; c.ubo = n; } 0x8c8e if i < 4 => { let x = c.xfb; c.xfbs.get_mut(&x).unwrap().bind[i] = r; c.xbuf = n; } _ => return c.fail(INVALID_ENUM) } c.dirty = true; 0 }),
    ("glBindBufferRange", |c, a| { let n = a.u(2); let (r, i) = (Range { buf: n, off: a.p(3) as usize, len: a.p(4) as usize }, a.u(1) as usize); match a.u(0) { 0x8a11 if i < 36 => { c.ubind[i] = r; c.ubo = n; } 0x8c8e if i < 4 => { let x = c.xfb; c.xfbs.get_mut(&x).unwrap().bind[i] = r; c.xbuf = n; } _ => return c.fail(INVALID_ENUM) } c.dirty = true; 0 }),
    ("glBufferData", |c, a| { let n = a.p(1) as i64; if n < 0 { return c.fail(INVALID_VALUE); } if n > 1 << 30 { return c.fail(OUT_OF_MEMORY); } let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; let p = a.p(2); let n = n as usize; b.usage = a.u(3); b.map = None; b.d = Rc::new(if p >= 4096 { unsafe { std::slice::from_raw_parts(p as usize as *const u8, n) }.to_vec() } else { vec![0; n] }); c.dirty = true; 0 }),
    ("glBufferSubData", |c, a| { let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; let (o, n, p) = (a.p(1) as usize, a.p(2) as usize, a.p(3)); if o.saturating_add(n) > b.d.len() { return c.fail(INVALID_VALUE); } if p >= 4096 { let d = Rc::make_mut(&mut b.d); unsafe { std::ptr::copy_nonoverlapping(p as usize as *const u8, d.as_mut_ptr().add(o), n); } } c.dirty = true; 0 }),
    ("glCopyBufferSubData", |c, a| { let (o, w, n) = (a.p(2) as usize, a.p(3) as usize, a.p(4) as usize); let s = match buffer(c, a.u(0)) { Some(b) => b.d.get(o..o.saturating_add(n)).map(|s| s.to_vec()), None => return 0 }; let d = match buffer(c, a.u(1)) { Some(b) => b, None => return 0 }; match s { Some(s) if w.saturating_add(n) <= d.d.len() => { Rc::make_mut(&mut d.d)[w..w + n].copy_from_slice(&s); c.dirty = true; 0 } _ => c.fail(INVALID_VALUE) } }),
    ("glMapBufferRange", |c, a| { let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; let (o, n) = (a.p(1) as usize, a.p(2) as usize); if o.saturating_add(n) > b.d.len() || b.map.is_some() { return c.fail(INVALID_OPERATION); } b.map = Some((o, n, a.u(3))); c.dirty = true; Rc::make_mut(&mut b.d).as_mut_ptr() as usize as u64 + o as u64 }),
    ("glMapBufferOES", |c, a| { let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; if b.map.is_some() { return c.fail(INVALID_OPERATION); } b.map = Some((0, b.d.len(), 2)); c.dirty = true; Rc::make_mut(&mut b.d).as_mut_ptr() as usize as u64 }),
    ("glUnmapBuffer", |c, a| { let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; if b.map.take().is_none() { return c.fail(INVALID_OPERATION); } c.dirty = true; 1 }), ("glFlushMappedBufferRange", |_, _| 0),
    ("glGetBufferParameteriv", |c, a| { let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; w32(a.p(2), 0, match a.u(1) { 0x8764 => b.d.len() as u32, 0x8765 => b.usage, 0x88bc => b.map.is_some() as u32, 0x911f => b.map.map_or(0, |m| m.2), 0x9120 => b.map.map_or(0, |m| m.1 as u32), 0x9121 => b.map.map_or(0, |m| m.0 as u32), 0x88bb => 0x88b9, _ => return c.fail(INVALID_ENUM) }); 0 }),
    ("glGetBufferParameteri64v", |c, a| { let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; w64(a.p(2), 0, match a.u(1) { 0x8764 => b.d.len() as u64, 0x8765 => b.usage as u64, _ => 0 }); 0 }), ("glGetBufferPointerv", |c, a| { let b = match buffer(c, a.u(0)) { Some(b) => b, None => return 0 }; w64(a.p(2), 0, b.map.map_or(0, |m| b.d.as_ptr() as usize as u64 + m.0 as u64)); 0 }),
    // vertex arrays
    ("glGenVertexArrays", |c, a| { for k in 0..a.n(0).max(0) as usize { let n = c.s().name(); c.vaos.insert(n, Vao::default()); w32(a.p(1), k, n); } 0 }), ("glIsVertexArray", |c, a| (a.u(0) != 0 && c.vaos.contains_key(&a.u(0))) as u64), ("glBindVertexArray", |c, a| { let n = a.u(0); if !c.vaos.contains_key(&n) { return c.fail(INVALID_OPERATION); } c.vao = n; 0 }), ("glDeleteVertexArrays", |c, a| { for n in names(a.p(1), a.n(0)) { if n != 0 { c.vaos.remove(&n); if c.vao == n { c.vao = 0; } } } 0 }),
    ("glEnableVertexAttribArray", |c, a| { let i = a.u(0) as usize; if i >= ATTRS { return c.fail(INVALID_VALUE); } c.v().at[i].on = true; 0 }), ("glDisableVertexAttribArray", |c, a| { let i = a.u(0) as usize; if i >= ATTRS { return c.fail(INVALID_VALUE); } c.v().at[i].on = false; 0 }),
    ("glVertexAttribPointer", |c, a| pointer(c, a.u(0) as usize, a.u(1), a.u(2), a.z(3), false, a.u(4), a.p(5))), ("glVertexAttribIPointer", |c, a| pointer(c, a.u(0) as usize, a.u(1), a.u(2), false, true, a.u(3), a.p(4))), ("glVertexAttribDivisor", |c, a| { let i = a.u(0) as usize; if i >= ATTRS { return c.fail(INVALID_VALUE); } c.v().at[i].div = a.u(1); 0 }),
    ("glVertexAttrib1f", |c, a| current(c, a.u(0) as usize, [a.f[0], 0., 0., 1.].map(b))), ("glVertexAttrib2f", |c, a| current(c, a.u(0) as usize, [a.f[0], a.f[1], 0., 1.].map(b))), ("glVertexAttrib3f", |c, a| current(c, a.u(0) as usize, [a.f[0], a.f[1], a.f[2], 1.].map(b))), ("glVertexAttrib4f", |c, a| current(c, a.u(0) as usize, [a.f[0], a.f[1], a.f[2], a.f[3]].map(b))),
    ("glVertexAttrib1fv", |c, a| current(c, a.u(0) as usize, [r32(a.p(1), 0), 0, 0, b(1.)])), ("glVertexAttrib2fv", |c, a| current(c, a.u(0) as usize, [r32(a.p(1), 0), r32(a.p(1), 1), 0, b(1.)])), ("glVertexAttrib3fv", |c, a| current(c, a.u(0) as usize, [r32(a.p(1), 0), r32(a.p(1), 1), r32(a.p(1), 2), b(1.)])), ("glVertexAttrib4fv", |c, a| current(c, a.u(0) as usize, std::array::from_fn(|k| r32(a.p(1), k)))),
    ("glVertexAttribI4i", |c, a| current(c, a.u(0) as usize, [a.u(1), a.u(2), a.u(3), a.u(4)])), ("glVertexAttribI4ui", |c, a| current(c, a.u(0) as usize, [a.u(1), a.u(2), a.u(3), a.u(4)])), ("glVertexAttribI4iv", |c, a| current(c, a.u(0) as usize, std::array::from_fn(|k| r32(a.p(1), k)))), ("glVertexAttribI4uiv", |c, a| current(c, a.u(0) as usize, std::array::from_fn(|k| r32(a.p(1), k)))),
    ("glGetVertexAttribiv", |c, a| { let i = a.u(0) as usize; if i >= ATTRS { return c.fail(INVALID_VALUE); } let t = c.v().at[i]; let cur = c.cur[i]; match a.u(1) { 0x8622 => w32(a.p(2), 0, t.on as u32), 0x8623 => w32(a.p(2), 0, t.n as u32), 0x8624 => w32(a.p(2), 0, t.stride), 0x8625 => w32(a.p(2), 0, t.ty), 0x886a => w32(a.p(2), 0, t.norm as u32), 0x889f => w32(a.p(2), 0, t.buf), 0x88fe => w32(a.p(2), 0, t.div), 0x88fd => w32(a.p(2), 0, t.int as u32), 0x8626 => for k in 0..4 { w32(a.p(2), k, f(cur[k]) as i32 as u32); }, _ => return c.fail(INVALID_ENUM) } 0 }),
    ("glGetVertexAttribfv", |c, a| { let i = a.u(0) as usize; if i >= ATTRS { return c.fail(INVALID_VALUE); } let t = c.v().at[i]; let cur = c.cur[i]; let g = |v: u32| b(v as f32); match a.u(1) { 0x8622 => w32(a.p(2), 0, g(t.on as u32)), 0x8623 => w32(a.p(2), 0, g(t.n as u32)), 0x8624 => w32(a.p(2), 0, g(t.stride)), 0x8625 => w32(a.p(2), 0, g(t.ty)), 0x886a => w32(a.p(2), 0, g(t.norm as u32)), 0x889f => w32(a.p(2), 0, g(t.buf)), 0x8626 => for k in 0..4 { w32(a.p(2), k, cur[k]); }, _ => return c.fail(INVALID_ENUM) } 0 }),
    ("glGetVertexAttribIiv", |c, a| { let i = a.u(0) as usize % ATTRS; for k in 0..4 { w32(a.p(2), k, c.cur[i][k]); } 0 }), ("glGetVertexAttribIuiv", |c, a| { let i = a.u(0) as usize % ATTRS; for k in 0..4 { w32(a.p(2), k, c.cur[i][k]); } 0 }), ("glGetVertexAttribPointerv", |c, a| { let i = a.u(0) as usize % ATTRS; let p = c.v().at[i].ptr; w64(a.p(2), 0, p); 0 }),
    // drawing
    ("glDrawArrays", |c, a| { if a.n(1) < 0 { return c.fail(INVALID_VALUE); } draw(c, a.u(0), Source::Arrays(a.n(1)), a.n(2), 1, 0, 0); 0 }), ("glDrawElements", |c, a| { draw(c, a.u(0), Source::Elements(a.u(2), a.p(3)), a.n(1), 1, 0, 0); 0 }), ("glDrawRangeElements", |c, a| { draw(c, a.u(0), Source::Elements(a.u(4), a.p(5)), a.n(3), 1, 0, 0); 0 }),
    ("glDrawArraysInstanced", |c, a| { draw(c, a.u(0), Source::Arrays(a.n(1)), a.n(2), a.n(3), 0, 0); 0 }), ("glDrawElementsInstanced", |c, a| { draw(c, a.u(0), Source::Elements(a.u(2), a.p(3)), a.n(1), a.n(4), 0, 0); 0 }),
    ("glDrawElementsBaseVertex", |c, a| { draw(c, a.u(0), Source::Elements(a.u(2), a.p(3)), a.n(1), 1, 0, a.n(4)); 0 }), ("glDrawRangeElementsBaseVertex", |c, a| { draw(c, a.u(0), Source::Elements(a.u(4), a.p(5)), a.n(3), 1, 0, a.n(6)); 0 }), ("glDrawElementsInstancedBaseVertex", |c, a| { draw(c, a.u(0), Source::Elements(a.u(2), a.p(3)), a.n(1), a.n(4), 0, a.n(5)); 0 }),
    ("glMultiDrawArraysEXT", |c, a| { for k in 0..a.n(3).max(0) as usize { draw(c, a.u(0), Source::Arrays(r32(a.p(1), k) as i32), r32(a.p(2), k) as i32, 1, 0, 0); } 0 }), ("glMultiDrawElementsEXT", |c, a| { for k in 0..a.n(4).max(0) as usize { draw(c, a.u(0), Source::Elements(a.u(2), r64(a.p(3), k)), r32(a.p(1), k) as i32, 1, 0, 0); } 0 }),
    // textures
    ("glActiveTexture", |c, a| { let k = a.u(0).wrapping_sub(0x84c0) as usize; if k >= UNITS { return c.fail(INVALID_ENUM); } c.unit = k; 0 }), ("glGenTextures", |c, a| { for k in 0..a.n(0).max(0) as usize { let n = c.s().name(); w32(a.p(1), k, n); } 0 }), ("glIsTexture", |c, a| (a.u(0) != 0 && c.s().tex.contains_key(&a.u(0))) as u64),
    ("glBindTexture", |c, a| { let k = match kind_of(a.u(0)) { Some((k, _)) => k, None => return c.fail(INVALID_ENUM) }; let n = a.u(1); let u = c.unit; if c.units[u][k] != n { c.units[u][k] = n; c.dirty = true; } if n > c.s().last && n < 1 << 31 { c.s().last = n; } if n != 0 { let n = c.known(n, k); let t = c.s().tex.get_mut(&n).unwrap(); let d = [Dim::D2, Dim::Cube, Dim::D3, Dim::Array, Dim::Ext][k]; if t.dim != d { if t.used { return c.fail(INVALID_OPERATION); } *t = Texture::new(d); } } 0 }),
    ("glDeleteTextures", |c, a| { for n in names(a.p(1), a.n(0)) { if n == 0 { continue; } if c.being(n) { c.flush(); } c.s().tex.remove(&n); for u in c.units.iter_mut() { for t in u { if *t == n { *t = 0; } } } } c.dirty = true; 0 }),
    ("glTexImage2D", |c, a| { tex_image(c, a.u(0), a.n(1), a.u(2), [a.n(3), a.n(4), 1], a.u(6), a.u(7), a.p(8)); 0 }), ("glTexImage3D", |c, a| { tex_image(c, a.u(0), a.n(1), a.u(2), [a.n(3), a.n(4), a.n(5)], a.u(7), a.u(8), a.p(9)); 0 }),
    ("glTexSubImage2D", |c, a| { tex_sub(c, a.u(0), a.n(1), [a.n(2), a.n(3), 0], [a.n(4), a.n(5), 1], a.u(6), a.u(7), a.p(8)); 0 }), ("glTexSubImage3D", |c, a| { tex_sub(c, a.u(0), a.n(1), [a.n(2), a.n(3), a.n(4)], [a.n(5), a.n(6), a.n(7)], a.u(8), a.u(9), a.p(10)); 0 }),
    ("glCompressedTexImage2D", |c, a| { tex_packed(c, a.u(0), a.n(1), a.u(2), [a.n(3), a.n(4), 1], a.n(6), a.p(7)); 0 }), ("glCompressedTexImage3D", |c, a| { tex_packed(c, a.u(0), a.n(1), a.u(2), [a.n(3), a.n(4), a.n(5)], a.n(7), a.p(8)); 0 }),
    ("glCompressedTexSubImage2D", |c, a| { packed_sub(c, a.u(0), a.n(1), [a.n(2), a.n(3), 0], [a.n(4), a.n(5), 1], a.n(7), a.p(8)); 0 }), ("glCompressedTexSubImage3D", |c, a| { packed_sub(c, a.u(0), a.n(1), [a.n(2), a.n(3), a.n(4)], [a.n(5), a.n(6), a.n(7)], a.n(9), a.p(10)); 0 }),
    ("glCopyTexImage2D", |c, a| { copy_tex(c, a.u(0), a.n(1), Some(a.u(2)), [0; 3], a.n(3), a.n(4), a.n(5), a.n(6)); 0 }), ("glCopyTexSubImage2D", |c, a| { copy_tex(c, a.u(0), a.n(1), None, [a.n(2), a.n(3), 0], a.n(4), a.n(5), a.n(6), a.n(7)); 0 }), ("glCopyTexSubImage3D", |c, a| { copy_tex(c, a.u(0), a.n(1), None, [a.n(2), a.n(3), a.n(4)], a.n(5), a.n(6), a.n(7), a.n(8)); 0 }),
    ("glTexStorage2D", |c, a| { storage(c, a.u(0), a.n(1), a.u(2), [a.n(3), a.n(4), 1]); 0 }), ("glTexStorage3D", |c, a| { storage(c, a.u(0), a.n(1), a.u(2), [a.n(3), a.n(4), a.n(5)]); 0 }), ("glGenerateMipmap", |c, a| { let k = match kind_of(a.u(0)) { Some((k, _)) => k, None => return c.fail(INVALID_ENUM) }; let n = c.bound(k); if c.being(n) { c.flush(); } mipmaps(c, n); c.dirty = true; 0 }),
    ("glTexParameterf", |c, a| tex_param(c, a.u(0), a.u(1), a.f[0])), ("glTexParameteri", |c, a| tex_param(c, a.u(0), a.u(1), a.n(2) as f32)), ("glTexParameterfv", |c, a| { if a.u(1) == 0x8b9d { return 0; } tex_param(c, a.u(0), a.u(1), f(r32(a.p(2), 0))) }), ("glTexParameteriv", |c, a| { if a.u(1) == 0x8b9d { crop(c, a.p(2)); return 0; } if a.u(1) == 0x8e46 { for k in 0..4 { tex_param(c, a.u(0), 0x8e42 + k, r32(a.p(2), k as usize) as i32 as f32); } return 0; } tex_param(c, a.u(0), a.u(1), r32(a.p(2), 0) as i32 as f32) }),
    ("glGetTexParameteriv", |c, a| { let (t, _) = match texture(c, a.u(0)) { Some(t) => t, None => return 0 }; w32(a.p(2), 0, tex_ask(t, a.u(1)) as i32 as u32); 0 }), ("glGetTexParameterfv", |c, a| { let (t, _) = match texture(c, a.u(0)) { Some(t) => t, None => return 0 }; w32(a.p(2), 0, b(tex_ask(t, a.u(1)))); 0 }),
    ("glGetTexLevelParameteriv", |c, a| { let (t, k) = match texture(c, a.u(0)) { Some(t) => t, None => return 0 }; let l = t.level(a.u(1) as usize, k); w32(a.p(3), 0, l.map_or(0, |l| match a.u(2) { 0x1000 => l.w as u32, 0x1001 => l.h as u32, 0x8071 => l.d as u32, 0x86a1 => l.f.blocks() as u32, 0x1003 => 0x8058, _ => 0 })); 0 }),
    ("glGenSamplers", gen!(samp, Samp::default())), ("glDeleteSamplers", |c, a| { for n in names(a.p(1), a.n(0)) { c.s().samp.remove(&n); for u in c.usamp.iter_mut() { if *u == n { *u = 0; } } } c.dirty = true; 0 }), ("glIsSampler", |c, a| c.s().samp.contains_key(&a.u(0)) as u64), ("glBindSampler", |c, a| { let u = a.u(0) as usize; if u >= UNITS { return c.fail(INVALID_VALUE); } c.usamp[u] = a.u(1); c.dirty = true; 0 }),
    ("glSamplerParameteri", |c, a| samp_param(c, a.u(0), a.u(1), a.n(2) as f32)), ("glSamplerParameterf", |c, a| samp_param(c, a.u(0), a.u(1), a.f[0])), ("glSamplerParameteriv", |c, a| samp_param(c, a.u(0), a.u(1), r32(a.p(2), 0) as i32 as f32)), ("glSamplerParameterfv", |c, a| samp_param(c, a.u(0), a.u(1), f(r32(a.p(2), 0)))),
    ("glGetSamplerParameteriv", |c, a| { if let Some(s) = c.s().samp.get(&a.u(0)) { w32(a.p(2), 0, param_of(s, a.u(1)).unwrap_or(0.) as i32 as u32); } 0 }), ("glGetSamplerParameterfv", |c, a| { if let Some(s) = c.s().samp.get(&a.u(0)) { w32(a.p(2), 0, b(param_of(s, a.u(1)).unwrap_or(0.))); } 0 }),
    // places to draw
    ("glGenFramebuffers", |c, a| { for k in 0..a.n(0).max(0) as usize { let n = c.s().name(); c.fbos.insert(n, Fbo::default()); w32(a.p(1), k, n); } 0 }), ("glIsFramebuffer", |c, a| c.fbos.contains_key(&a.u(0)) as u64),
    ("glDeleteFramebuffers", |c, a| { for n in names(a.p(1), a.n(0)) { if n == 0 { continue; } if c.fd == n { c.flush(); c.fd = 0; } if c.fr == n { c.fr = 0; } c.fbos.remove(&n); } c.dirty = true; c.last = None; 0 }),
    ("glBindFramebuffer", |c, a| { let n = a.u(1); if n != 0 { c.fbos.entry(n).or_default(); if n > c.s().last { c.s().last = n; } } if a.u(0) != 0x8ca8 && c.fd != n { c.flush(); c.fd = n; c.last = None; c.dirty = true; } if a.u(0) != 0x8ca9 { c.fr = n; } 0 }),
    ("glCheckFramebufferStatus", |c, a| { let n = if a.u(0) == 0x8ca8 { c.fr } else { c.fd }; match c.complete(n) { Ok(_) => 0x8cd5, Err(e) => e as u64 } }),
    ("glFramebufferTexture2D", |c, a| { let n = a.u(3); let face = if (0x8515..=0x851a).contains(&a.u(2)) { a.u(2) - 0x8515 } else { 0 }; attach(c, a.u(0), a.u(1), if n == 0 { Att::None } else { Att::Tex(n, a.u(4), face) }) }), ("glFramebufferTexture2DMultisampleEXT", |c, a| { let (n, s) = (a.u(3), a.u(5)); if s > 4 { return c.fail(INVALID_VALUE); } let face = if (0x8515..=0x851a).contains(&a.u(2)) { a.u(2) - 0x8515 } else { 0 }; attach(c, a.u(0), a.u(1), if n == 0 { Att::None } else { Att::Tex(n, a.u(4), face) }); let k = if a.u(0) == 0x8ca8 { c.fr } else { c.fd }; if let (0x8ce0, Some(f)) = (a.u(1), c.fbos.get_mut(&k)) { f.samples = s; } 0 }), ("glFramebufferTextureLayer", |c, a| { let n = a.u(2); attach(c, a.u(0), a.u(1), if n == 0 { Att::None } else { Att::Tex(n, a.u(3), a.u(4)) }) }), ("glFramebufferRenderbuffer", |c, a| { let n = a.u(3); attach(c, a.u(0), a.u(1), if n == 0 { Att::None } else { Att::Render(n) }) }),
    ("glGetFramebufferAttachmentParameteriv", |c, a| { let n = if a.u(0) == 0x8ca8 { c.fr } else { c.fd }; let at = match c.fbos.get(&n) { Some(f) => match a.u(1) { 0x8d00 | 0x821a => f.z, 0x8d20 => f.st, k => f.col[(k & 7) as usize] }, None => { w32(a.p(3), 0, match a.u(2) { 0x8cd0 => 0x8218, 0x8212..=0x8215 => 8, 0x8210 => 0x2601, 0x8211 => 0x8c17, _ => 0 }); return 0; } }; let q = c.att_size(&at).map_or(F::Rgba8, |s| s.2); w32(a.p(3), 0, match (a.u(2), at) { (0x8cd0, Att::None) => 0, (0x8cd0, Att::Render(_)) => 0x8d41, (0x8cd0, _) => 0x1702, (0x8cd1, Att::Render(n) | Att::Tex(n, ..)) => n, (0x8cd2, Att::Tex(_, l, _)) => l, (0x8cd3, Att::Tex(n, _, z)) => if c.s().tex.get(&n).map_or(false, |t| t.dim == Dim::Cube) { 0x8515 + z } else { 0 }, (0x8cd4, Att::Tex(_, _, z)) => z, (0x8d6c, Att::Tex(..)) => if a.u(1) == 0x8ce0 { c.fbos[&n].samples } else { 0 }, (0x8212..=0x8214, _) => if q.class() == Class::Depth { 0 } else { 8 }, (0x8215, _) => if q.alpha() { 8 } else { 0 }, (0x8216, _) => match q { F::D16 => 16, F::D24 | F::D24s8 => 24, F::D32f | F::D32s8 => 32, _ => 0 }, (0x8217, _) => if matches!(q, F::D24s8 | F::D32s8 | F::S8) { 8 } else { 0 }, (0x8210, _) => 0x2601, (0x8211, _) => 0x8c17, _ => 0 }); 0 }),
    ("glGenRenderbuffers", gen!(ren, Render { f: F::Rgba4, code: 0x8056, w: 0, h: 0, samples: 0, lv: None })), ("glIsRenderbuffer", |c, a| c.s().ren.contains_key(&a.u(0)) as u64), ("glBindRenderbuffer", |c, a| { let n = a.u(1); if n != 0 { c.s().ren.entry(n).or_insert(Render { f: F::Rgba4, code: 0x8056, w: 0, h: 0, samples: 0, lv: None }); } c.rb = n; 0 }), ("glDeleteRenderbuffers", |c, a| { c.flush(); for n in names(a.p(1), a.n(0)) { c.s().ren.remove(&n); if c.rb == n { c.rb = 0; } } 0 }),
    ("glRenderbufferStorage", |c, a| render_storage(c, a.u(1), a.n(2), a.n(3), 0)), ("glRenderbufferStorageMultisample", |c, a| render_storage(c, a.u(2), a.n(3), a.n(4), a.u(1))),
    ("glGetRenderbufferParameteriv", |c, a| { let n = c.rb; let r = match c.s().ren.get(&n) { Some(r) => r, None => return c.fail(INVALID_OPERATION) }; w32(a.p(2), 0, match a.u(1) { 0x8d42 => r.w as u32, 0x8d43 => r.h as u32, 0x8d44 => r.code, 0x8d50..=0x8d52 => if r.f.class() == Class::Depth { 0 } else { 8 }, 0x8d53 => if r.f.alpha() { 8 } else { 0 }, 0x8d54 => if r.f.class() == Class::Depth && r.f != F::S8 { 24 } else { 0 }, 0x8d55 => if matches!(r.f, F::S8 | F::D24s8 | F::D32s8) { 8 } else { 0 }, 0x8cab => r.samples, _ => 0 }); 0 }),
    ("glDrawBuffers", |c, a| { let v: Vec<Option<u8>> = names(a.p(1), a.n(0)).into_iter().map(|e| if e == 0 { None } else { Some((e & 7) as u8) }).collect(); c.dirty = true; if c.fd != 0 { let n = c.fd; c.fbos.get_mut(&n).unwrap().to = v; } 0 }), ("glBlitFramebuffer", |c, a| { blit(c, [a.n(0), a.n(1), a.n(2), a.n(3)], [a.n(4), a.n(5), a.n(6), a.n(7)], a.u(8), a.u(9) == 0x2601); 0 }),
    ("glInvalidateFramebuffer", |c, a| { let n = if a.u(0) == 0x8ca8 { c.fr } else { c.fd }; if n != 0 { let w = names(a.p(2), a.n(1)).into_iter().fold(0, |w, e| w | match e { 0x8ce0..=0x8ce7 => 1 << (e - 0x8ce0), 0x8d00 => DEPTH, 0x8d20 => STENCIL, 0x821a => DEPTH | STENCIL, _ => 0 }); c.invalidate(n, w); } 0 }), ("glInvalidateSubFramebuffer", |_, _| 0),
    // shaders
    ("glCreateShader", |c, a| { let frag = match a.u(0) { 0x8b30 => true, 0x8b31 => false, _ => return c.fail(INVALID_ENUM) }; let n = c.s().name(); c.s().sh.insert(n, Shader { frag, ..Default::default() }); n as u64 }), ("glIsShader", |c, a| c.s().sh.contains_key(&a.u(0)) as u64), ("glDeleteShader", |c, a| { let n = a.u(0); if let Some(s) = c.s().sh.get_mut(&n) { if s.refs == 0 { c.s().sh.remove(&n); } else { s.gone = true; } } 0 }),
    ("glShaderSource", |c, a| { let (p, l) = (a.p(2), a.p(3)); let mut s = String::new(); for k in 0..a.n(1).max(0) as usize { let q = r64(p, k); let n = if l >= 4096 { r32(l, k) as i32 } else { -1 }; if n >= 0 { s.push_str(&String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(q as usize as *const u8, n as usize) })); } else { s.push_str(&text(q)); } } match c.s().sh.get_mut(&a.u(0)) { Some(x) => { x.src = s; 0 } None => c.fail(INVALID_VALUE) } }),
    ("glCompileShader", |c, a| { let s = match c.s().sh.get_mut(&a.u(0)) { Some(s) => s, None => return c.fail(INVALID_VALUE) }; match compile_shader(&s.src, s.frag, DRAWS as u32) { Ok(x) => { s.stage = Some(Rc::new(x)); s.ok = true; s.log.clear(); } Err(e) => { s.stage = None; s.ok = false; s.log = e; } } 0 }),
    ("glGetShaderiv", |c, a| { let s = match c.s().sh.get(&a.u(0)) { Some(s) => s, None => return c.fail(INVALID_VALUE) }; w32(a.p(2), 0, match a.u(1) { 0x8b81 => s.ok as u32, 0x8b84 => if s.log.is_empty() { 0 } else { s.log.len() as u32 + 1 }, 0x8b4f => if s.frag { 0x8b30 } else { 0x8b31 }, 0x8b80 => s.gone as u32, 0x8b88 => if s.src.is_empty() { 0 } else { s.src.len() as u32 + 1 }, _ => return c.fail(INVALID_ENUM) }); 0 }),
    ("glGetShaderInfoLog", |c, a| { let s = c.s().sh.get(&a.u(0)).map_or("", |s| &s.log); give(s, a.n(1), a.p(2), a.p(3)); 0 }), ("glGetShaderSource", |c, a| { let s = c.s().sh.get(&a.u(0)).map_or("", |s| &s.src); give(s, a.n(1), a.p(2), a.p(3)); 0 }),
    ("glGetShaderPrecisionFormat", |_, a| { let int = a.u(1) >= 0x8df3; w32(a.p(2), 0, if int { 31 } else { 127 }); w32(a.p(2), 1, if int { 30 } else { 127 }); w32(a.p(3), 0, if int { 0 } else { 23 }); 0 }), ("glReleaseShaderCompiler", |_, _| 0), ("glShaderBinary", |c, _| c.fail(INVALID_ENUM)),
    ("glCreateProgram", |c, _| { let n = c.s().name(); c.s().pr.insert(n, Program::default()); n as u64 }), ("glIsProgram", |c, a| c.s().pr.contains_key(&a.u(0)) as u64),
    ("glDeleteProgram", |c, a| { let n = a.u(0); if n != 0 && n == c.prog { if let Some(p) = c.s().pr.get_mut(&n) { p.gone = true; } return 0; } if let Some(p) = c.s().pr.remove(&n) { for s in p.sh { unref_shader(c, s); } } 0 }),
    ("glAttachShader", |c, a| { let (p, s) = (a.u(0), a.u(1)); let sh = match c.s().sh.get_mut(&s) { Some(s) => s, None => return c.fail(INVALID_VALUE) }; match c.s().pr.get_mut(&p) { Some(p) => { if p.sh.contains(&s) { return c.fail(INVALID_OPERATION); } p.sh.push(s); sh.refs += 1; 0 } None => c.fail(INVALID_VALUE) } }), ("glDetachShader", |c, a| { let (p, s) = (a.u(0), a.u(1)); let was = c.s().pr.get_mut(&p).map_or(false, |p| { let n = p.sh.len(); p.sh.retain(|x| *x != s); p.sh.len() != n }); if was { unref_shader(c, s); } 0 }),
    ("glLinkProgram", |c, a| { link_program(c, a.u(0)); 0 }), ("glValidateProgram", |_, _| 0),
    ("glUseProgram", |c, a| { let n = a.u(0); if n != 0 { match c.s().pr.get(&n) { Some(p) if p.linked.is_some() => {} Some(_) => return c.fail(INVALID_OPERATION), None => return c.fail(INVALID_VALUE) } } if c.prog != n { let old = std::mem::replace(&mut c.prog, n); if c.s().pr.get(&old).map_or(false, |p| p.gone) { if let Some(p) = c.s().pr.remove(&old) { for s in p.sh { unref_shader(c, s); } } } c.dirty = true; } 0 }),
    ("glGetProgramiv", |c, a| { let p = match c.s().pr.get(&a.u(0)) { Some(p) => p, None => return c.fail(INVALID_VALUE) }; let l = p.linked.as_ref(); let long = |v: usize| if v == 0 { 0 } else { v as u32 + 1 }; w32(a.p(2), 0, match a.u(1) { 0x8b82 | 0x8b83 => l.is_some() as u32, 0x8b80 => p.gone as u32, 0x8b84 => long(p.log.len()), 0x8b85 => p.sh.len() as u32, 0x8b86 => l.map_or(0, |l| l.unis.len() as u32), 0x8b87 => l.map_or(0, |l| long(l.unis.iter().map(|u| u.name.len() + 3).max().unwrap_or(0))), 0x8b89 => l.map_or(0, |l| l.attrs.len() as u32), 0x8b8a => l.map_or(0, |l| long(l.attrs.iter().map(|u| u.name.len()).max().unwrap_or(0))), 0x8a36 => l.map_or(0, |l| l.blocks.len() as u32), 0x8a35 => l.map_or(0, |l| long(l.blocks.iter().map(|u| u.name.len()).max().unwrap_or(0))), 0x8c83 => p.xfb.len() as u32, 0x8c76 => long(p.xfb.iter().map(|x| x.len()).max().unwrap_or(0)), 0x8c7f => if p.sep { 0x8c8d } else { 0x8c8c }, 0x8741 | 0x8257 => 0, _ => return c.fail(INVALID_ENUM) }); 0 }),
    ("glGetProgramInfoLog", |c, a| { let s = c.s().pr.get(&a.u(0)).map_or("", |s| &s.log); give(s, a.n(1), a.p(2), a.p(3)); 0 }), ("glGetAttachedShaders", |c, a| { let v = c.s().pr.get(&a.u(0)).map_or(vec![], |p| p.sh.clone()); let n = v.len().min(a.n(1).max(0) as usize); w32(a.p(2), 0, n as u32); for k in 0..n { w32(a.p(3), k, v[k]); } 0 }),
    ("glBindAttribLocation", |c, a| { let n = text(a.p(2)); let l = a.n(1); if let Some(p) = c.s().pr.get_mut(&a.u(0)) { p.bound.insert(n, l); } 0 }), ("glGetAttribLocation", |c, a| { let n = text(a.p(1)); linked(c, a.u(0)).and_then(|l| l.attrs.iter().find(|x| x.name == n).map(|x| x.loc)).unwrap_or(-1) as u32 as u64 }), ("glGetUniformLocation", |c, a| { let n = text(a.p(1)); linked(c, a.u(0)).map_or(-1, |l| uniform_loc(&l, &n)) as u32 as u64 }), ("glGetFragDataLocation", |c, a| { let n = text(a.p(1)); linked(c, a.u(0)).and_then(|l| l.outs.iter().find(|x| x.0 == n).map(|x| x.1)).unwrap_or(-1) as u32 as u64 }),
    ("glGetActiveAttrib", |c, a| { match linked(c, a.u(0)).and_then(|l| active(&l, a.u(1), true)) { Some((n, z, t)) => { give(&n, a.n(2), a.p(3), a.p(6)); w32(a.p(4), 0, z); w32(a.p(5), 0, t); 0 } None => c.fail(INVALID_VALUE) } }), ("glGetActiveUniform", |c, a| { match linked(c, a.u(0)).and_then(|l| active(&l, a.u(1), false)) { Some((n, z, t)) => { give(&n, a.n(2), a.p(3), a.p(6)); w32(a.p(4), 0, z); w32(a.p(5), 0, t); 0 } None => c.fail(INVALID_VALUE) } }),
    ("glUniform1f", uni!(1, true)), ("glUniform2f", uni!(2, true)), ("glUniform3f", uni!(3, true)), ("glUniform4f", uni!(4, true)), ("glUniform1i", uni!(1, false)), ("glUniform2i", uni!(2, false)), ("glUniform3i", uni!(3, false)), ("glUniform4i", uni!(4, false)), ("glUniform1ui", uni!(1, false)), ("glUniform2ui", uni!(2, false)), ("glUniform3ui", uni!(3, false)), ("glUniform4ui", uni!(4, false)),
    ("glUniform1fv", univ!(1, true)), ("glUniform2fv", univ!(2, true)), ("glUniform3fv", univ!(3, true)), ("glUniform4fv", univ!(4, true)), ("glUniform1iv", univ!(1, false)), ("glUniform2iv", univ!(2, false)), ("glUniform3iv", univ!(3, false)), ("glUniform4iv", univ!(4, false)), ("glUniform1uiv", univ!(1, false)), ("glUniform2uiv", univ!(2, false)), ("glUniform3uiv", univ!(3, false)), ("glUniform4uiv", univ!(4, false)),
    ("glProgramUniform1f", puni!(1, true)), ("glProgramUniform2f", puni!(2, true)), ("glProgramUniform3f", puni!(3, true)), ("glProgramUniform4f", puni!(4, true)), ("glProgramUniform1i", puni!(1, false)), ("glProgramUniform1fv", puniv!(1, true)), ("glProgramUniform2fv", puniv!(2, true)), ("glProgramUniform3fv", puniv!(3, true)), ("glProgramUniform4fv", puniv!(4, true)), ("glProgramUniform1iv", puniv!(1, false)), ("glProgramUniformMatrix4fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 4, 4); 0 }),
    ("glUniformMatrix2fv", mat!(2, 2)), ("glUniformMatrix3fv", mat!(3, 3)), ("glUniformMatrix4fv", mat!(4, 4)), ("glUniformMatrix2x3fv", mat!(2, 3)), ("glUniformMatrix2x4fv", mat!(2, 4)), ("glUniformMatrix3x2fv", mat!(3, 2)), ("glUniformMatrix3x4fv", mat!(3, 4)), ("glUniformMatrix4x2fv", mat!(4, 2)), ("glUniformMatrix4x3fv", mat!(4, 3)),
    ("glGetUniformfv", |c, a| { got_uniform(c, a, b'f'); 0 }), ("glGetUniformiv", |c, a| { got_uniform(c, a, b'i'); 0 }), ("glGetUniformuiv", |c, a| { got_uniform(c, a, b'i'); 0 }),
    ("glGetUniformBlockIndex", |c, a| { let n = text(a.p(1)); linked(c, a.u(0)).and_then(|l| l.blocks.iter().position(|b| b.name == n || b.name.strip_suffix("[0]") == Some(&n))).map_or(u32::MAX, |k| k as u32) as u64 }), ("glUniformBlockBinding", |c, a| { match linked(c, a.u(0)).map(|l| match l.blocks.get(a.u(1) as usize) { Some(b) => { b.binding.set(a.u(2)); true } None => false }) { Some(true) => { c.dirty = true; 0 } _ => c.fail(INVALID_VALUE) } }),
    ("glGetActiveUniformBlockiv", |c, a| { let l = match linked(c, a.u(0)) { Some(l) => l, None => return c.fail(INVALID_VALUE) }; let k = match l.blocks.get(a.u(1) as usize) { Some(b) => b, None => return c.fail(INVALID_VALUE) }; w32(a.p(3), 0, match a.u(2) { 0x8a3f => k.binding.get(), 0x8a40 => k.size, 0x8a41 => k.name.len() as u32 + 1, 0x8a42 => k.members.len() as u32, 0x8a43 => { for (i, m) in k.members.iter().enumerate() { w32(a.p(3), i, *m); } return 0; } 0x8a44 => k.vert as u32, 0x8a46 => k.frag as u32, _ => return c.fail(INVALID_ENUM) }); 0 }), ("glGetActiveUniformBlockName", |c, a| { let l = linked(c, a.u(0)); match l.as_ref().and_then(|l| l.blocks.get(a.u(1) as usize)) { Some(k) => { give(&k.name, a.n(2), a.p(3), a.p(4)); 0 } None => c.fail(INVALID_VALUE) } }),
    ("glGetUniformIndices", |c, a| { let l = linked(c, a.u(0)); for k in 0..a.n(1).max(0) as usize { let n = text(r64(a.p(2), k)); let (b, _) = indexed(&n); w32(a.p(3), k, l.as_ref().and_then(|l| l.unis.iter().position(|u| u.name == n || u.name == b)).map_or(u32::MAX, |i| i as u32)); } 0 }),
    ("glGetActiveUniformsiv", |c, a| { let l = match linked(c, a.u(0)) { Some(l) => l, None => return c.fail(INVALID_VALUE) }; for (k, i) in names(a.p(2), a.n(1)).into_iter().enumerate() { let u = match l.unis.get(i as usize) { Some(u) => u, None => return c.fail(INVALID_VALUE) }; let e = u.block; w32(a.p(4), k, match a.u(3) { 0x8a37 => enum_of(&u.ty), 0x8a38 => u.ty.n.max(1), 0x8a39 => u.name.len() as u32 + if u.ty.n > 0 { 4 } else { 1 }, 0x8a3a => e.map_or(u32::MAX, |b| b.0), 0x8a3b => e.map_or(u32::MAX, |b| b.1), 0x8a3c => e.map_or(u32::MAX, |b| b.2), 0x8a3d => e.map_or(u32::MAX, |b| b.3), 0x8a3e => e.map_or(0, |b| b.4 as u32), _ => return c.fail(INVALID_ENUM) }); } 0 }),
    ("glProgramParameteri", |_, _| 0), ("glGetProgramBinary", |c, _| c.fail(INVALID_OPERATION)), ("glProgramBinary", |c, _| c.fail(INVALID_ENUM)), ("glMaxShaderCompilerThreadsKHR", |_, _| 0),
    // questions about what passed, transform feedback, fences
    ("glGenQueries", |c, a| { for k in 0..a.n(0).max(0) as usize { let n = c.s().name(); c.queries.insert(n, (0, false)); w32(a.p(1), k, n); } 0 }), ("glDeleteQueries", |c, a| { for n in names(a.p(1), a.n(0)) { c.queries.remove(&n); } 0 }), ("glIsQuery", |c, a| c.queries.contains_key(&a.u(0)) as u64), ("glBeginQuery", |c, a| { let k = (a.u(0) == 0x8c88) as usize; c.query[k] = a.u(1); c.queries.insert(a.u(1), (0, false)); 0 }), ("glEndQuery", |c, a| { let k = (a.u(0) == 0x8c88) as usize; let n = std::mem::take(&mut c.query[k]); if let Some(q) = c.queries.get_mut(&n) { q.1 = true; } 0 }), ("glGetQueryiv", |c, a| { w32(a.p(2), 0, c.query[(a.u(0) == 0x8c88) as usize]); 0 }), ("glGetQueryObjectuiv", |c, a| { let q = c.queries.get(&a.u(0)).copied().unwrap_or((0, true)); w32(a.p(2), 0, if a.u(1) == 0x8867 { 1 } else { q.0 }); 0 }),
    ("glGenTransformFeedbacks", |c, a| { for k in 0..a.n(0).max(0) as usize { let n = c.s().name(); c.xfbs.insert(n, Xfb::default()); w32(a.p(1), k, n); } 0 }), ("glDeleteTransformFeedbacks", |c, a| { for n in names(a.p(1), a.n(0)) { if n != 0 { c.xfbs.remove(&n); if c.xfb == n { c.xfb = 0; } } } 0 }), ("glIsTransformFeedback", |c, a| (a.u(0) != 0 && c.xfbs.contains_key(&a.u(0))) as u64), ("glBindTransformFeedback", |c, a| { let n = a.u(1); c.xfbs.entry(n).or_default(); c.xfb = n; 0 }), ("glBeginTransformFeedback", |c, a| { let n = c.xfb; let x = c.xfbs.get_mut(&n).unwrap(); x.on = true; x.stop = false; x.mode = a.u(0); x.n = 0; 0 }), ("glEndTransformFeedback", |c, _| { let n = c.xfb; c.xfbs.get_mut(&n).unwrap().on = false; c.dirty = true; 0 }), ("glPauseTransformFeedback", |c, _| { let n = c.xfb; c.xfbs.get_mut(&n).unwrap().stop = true; 0 }), ("glResumeTransformFeedback", |c, _| { let n = c.xfb; c.xfbs.get_mut(&n).unwrap().stop = false; 0 }),
    ("glTransformFeedbackVaryings", |c, a| { let v = (0..a.n(1).max(0) as usize).map(|k| text(r64(a.p(2), k))).collect(); if let Some(p) = c.s().pr.get_mut(&a.u(0)) { p.xfb = v; p.sep = a.u(3) == 0x8c8d; } 0 }), ("glGetTransformFeedbackVarying", |c, a| { let l = linked(c, a.u(0)); match l.as_ref().and_then(|l| l.xfb.get(a.u(1) as usize)) { Some(x) => { give(&x.0, a.n(2), a.p(3), a.p(6)); w32(a.p(4), 0, x.1.n.max(1)); w32(a.p(5), 0, enum_of(&x.1)); 0 } None => c.fail(INVALID_VALUE) } }),
    ("glFenceSync", |c, _| { c.flush(); 0x5359_4e43 }), ("glIsSync", |_, a| (a.p(0) == 0x5359_4e43) as u64), ("glDeleteSync", |_, _| 0), ("glClientWaitSync", |_, _| 0x911a), ("glWaitSync", |_, _| 0), ("glGetSynciv", |_, a| { w32(a.p(4), 0, match a.u(1) { 0x9112 => 0x9116, 0x9113 => 0x9117, 0x9114 => 0x9119, _ => 0 }); w32(a.p(3), 0, 1); 0 }),
    ("glGetInternalformativ", |_, a| { if a.u(2) == 0x9380 { w32(a.p(4), 0, 1); } else if a.u(2) == 0x80a9 { w32(a.p(4), 0, 4); } 0 }), ("glGetGraphicsResetStatus", |_, _| 0),
    // OpenGL ES 3.1: values for programs that are not in use
    ("glProgramUniform2i", puni!(2, false)), ("glProgramUniform3i", puni!(3, false)), ("glProgramUniform4i", puni!(4, false)), ("glProgramUniform1ui", puni!(1, false)), ("glProgramUniform2ui", puni!(2, false)), ("glProgramUniform3ui", puni!(3, false)), ("glProgramUniform4ui", puni!(4, false)), ("glProgramUniform2iv", puniv!(2, false)), ("glProgramUniform3iv", puniv!(3, false)), ("glProgramUniform4iv", puniv!(4, false)), ("glProgramUniform1uiv", puniv!(1, false)), ("glProgramUniform2uiv", puniv!(2, false)), ("glProgramUniform3uiv", puniv!(3, false)), ("glProgramUniform4uiv", puniv!(4, false)), ("glProgramUniformMatrix2fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 2, 2); 0 }), ("glProgramUniformMatrix3fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 3, 3); 0 }), ("glProgramUniformMatrix2x3fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 2, 3); 0 }), ("glProgramUniformMatrix2x4fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 2, 4); 0 }), ("glProgramUniformMatrix3x2fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 3, 2); 0 }), ("glProgramUniformMatrix3x4fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 3, 4); 0 }), ("glProgramUniformMatrix4x2fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 4, 2); 0 }), ("glProgramUniformMatrix4x3fv", |c, a| { matrix(c, a.u(0), a.n(1), a.n(2), a.z(3), a.p(4), 4, 3); 0 }),
    // the rest of 3.1 and 3.2 only the graphics card knows (host.rs)
    ("glDispatchCompute", later), ("glDispatchComputeIndirect", later), ("glDrawArraysIndirect", later), ("glDrawElementsIndirect", later), ("glFramebufferParameteri", later), ("glGetFramebufferParameteriv", later), ("glGetProgramInterfaceiv", later), ("glGetProgramResourceIndex", later), ("glGetProgramResourceName", later), ("glGetProgramResourceiv", later), ("glGetProgramResourceLocation", later), ("glUseProgramStages", later), ("glActiveShaderProgram", later), ("glCreateShaderProgramv", later), ("glBindProgramPipeline", later), ("glDeleteProgramPipelines", later), ("glGenProgramPipelines", later), ("glIsProgramPipeline", later), ("glGetProgramPipelineiv", later), ("glValidateProgramPipeline", later), ("glGetProgramPipelineInfoLog", later), ("glBindImageTexture", later), ("glGetBooleani_v", later), ("glMemoryBarrier", later), ("glMemoryBarrierByRegion", later), ("glTexStorage2DMultisample", later), ("glGetMultisamplefv", later), ("glSampleMaski", later), ("glGetTexLevelParameterfv", later), ("glBindVertexBuffer", later), ("glVertexAttribFormat", later), ("glVertexAttribIFormat", later), ("glVertexAttribBinding", later), ("glVertexBindingDivisor", later), ("glBlendBarrier", later), ("glCopyImageSubData", later), ("glIsEnabledi", later), ("glBlendEquationSeparatei", later), ("glFramebufferTexture", later), ("glPrimitiveBoundingBox", later), ("glReadnPixels", later), ("glGetnUniformfv", later), ("glGetnUniformiv", later), ("glGetnUniformuiv", later), ("glMinSampleShading", later), ("glPatchParameteri", later), ("glTexParameterIiv", later), ("glTexParameterIuiv", later), ("glGetTexParameterIiv", later), ("glGetTexParameterIuiv", later), ("glSamplerParameterIiv", later), ("glSamplerParameterIuiv", later), ("glGetSamplerParameterIiv", later), ("glGetSamplerParameterIuiv", later), ("glTexBuffer", later), ("glTexBufferRange", later), ("glTexStorage3DMultisample", later), ("glBufferStorageEXT", later), ("glDrawArraysInstancedBaseInstanceEXT", later), ("glDrawElementsInstancedBaseInstanceEXT", later), ("glDrawElementsInstancedBaseVertexBaseInstanceEXT", later),
    ("glDebugMessageCallback", |_, _| 0), ("glDebugMessageControl", |_, _| 0), ("glDebugMessageInsert", |_, _| 0), ("glPushDebugGroup", |_, _| 0), ("glPopDebugGroup", |_, _| 0), ("glObjectLabel", |_, _| 0), ("glPushGroupMarkerEXT", |_, _| 0), ("glPopGroupMarkerEXT", |_, _| 0), ("glInsertEventMarkerEXT", |_, _| 0), ("glLabelObjectEXT", |_, _| 0), ("glGetDebugMessageLog", |_, _| 0),
];
fn crop(c: &mut Context, p: u64) { let n = c.bound(0); if let Some(f) = c.fixed.as_mut() { f.crop.insert(n, std::array::from_fn(|k| r32(p, k) as i32)); } }
fn samp_param(c: &mut Context, n: u32, e: u32, v: f32) -> u64 { c.dirty = true; match c.s().samp.get_mut(&n) { Some(s) => match param(s, e, v) { Ok(true) => 0, Ok(false) => c.fail(INVALID_ENUM), Err(e) => c.fail(e) }, None => c.fail(INVALID_OPERATION) } }
fn tex_ask(t: &Texture, e: u32) -> f32 { match e { 0x813c => t.base as f32, 0x813d => t.max as f32, 0x912f => (t.fixed > 0) as u32 as f32, 0x82df => t.fixed as f32, 0x8e42..=0x8e45 => match t.swz[e as usize - 0x8e42] { 4 => 0., 5 => 1., k => (0x1903 + k as u32) as f32 }, 0x8191 => t.auto as u32 as f32, 0x8d68 => 1., e => param_of(&t.smp, e).unwrap_or(0.) } }
fn packed_sub(c: &mut Context, target: u32, level: i32, at: [i32; 3], size: [i32; 3], len: i32, p: u64) {
    let src = unpacked(c, p);
    let (t, face) = match texture(c, target) { Some(t) => t, None => return };
    let l = match t.edit(level.max(0) as usize, face, true) { Some(l) if l.f.blocks() => l, _ => { c.fail(INVALID_OPERATION); return; } };
    let [w, h, d] = size.map(|v| v.max(0) as usize);
    let (row, n) = l.f.rows(w, h);
    if at.iter().any(|a| *a < 0) || at[0] & 3 != 0 || at[1] & 3 != 0 || at[0] as usize + w > l.w || at[1] as usize + h > l.h || at[2] as usize + d > l.d || len as usize != row * n * d || !inside(c, c.unpackb, p, row * n * d) || (src as usize) < 4096 { c.fail(INVALID_VALUE); return; }
    for z in 0..d { for y in 0..n { let o = (at[2] as usize + z) * l.slice + (at[1] as usize / 4 + y) * l.row + at[0] as usize / 4 * l.f.size(); unsafe { std::ptr::copy_nonoverlapping(src.add((z * n + y) * row), l.px.as_mut_ptr().add(o), row); } } }
}
fn got_uniform(c: &mut Context, a: &A, how: u8) {
    let p = match c.s().pr.get(&a.u(0)) { Some(p) => p, None => { c.fail(INVALID_VALUE); return; } };
    let (l, loc) = match (&p.linked, a.n(1)) { (Some(l), n) if n >= 0 && (n as usize) < l.locs.len() => (l, n as usize), _ => { c.fail(INVALID_OPERATION); return; } };
    let (u, e) = l.locs[loc];
    let u = &l.unis[u as usize];
    for k in 0..u.ty.one() { let v = p.vals[u.at as usize + e as usize * u.ty.one() + k]; let isf = u.ty.b == B::F; let v = if u.ty.b == B::Z { v & 1 } else { v }; w32(a.p(2), k, match (how, isf) { (b'f', false) => b(v as i32 as f32), (b'i', true) => f(v).round() as i32 as u32, _ => v }); }
}

/// Number of a function; endings of extensions do not matter, because what they add is part of later versions.
pub fn find(n: &str) -> Option<usize> {
    static M: std::sync::OnceLock<HashMap<&'static str, usize>> = std::sync::OnceLock::new();
    let m = M.get_or_init(|| API.iter().chain(super::one::API).enumerate().map(|(i, f)| (f.0, i)).collect());
    if let Some(k) = m.get(n) { return Some(*k); }
    if !n.starts_with("gl") { return None; }
    let n = match n { "glUnmapBufferOES" => return m.get("glUnmapBuffer").copied(), _ => n };
    for e in ["OES", "EXT", "ANGLE", "KHR", "NV", "APPLE", "IMG", "QCOM"] { if let Some(b) = n.strip_suffix(e) { if let Some(k) = m.get(b) { return Some(*k); } } }
    if n == "glDiscardFramebufferEXT" { return m.get("glInvalidateFramebuffer").copied(); }
    None
}
pub fn fun(k: usize) -> Option<(&'static str, Fun)> { API.get(k).or_else(|| super::one::API.get(k - API.len())).copied() }
/// Call a function by its number.
#[inline]
pub fn call(c: &mut Context, k: usize, a: &A) -> u64 {
    c.calls += 1;
    if c.gpu.is_some() { return super::host::call(c, k, a); }
    let Some((n, f)) = fun(k) else { return 0 };
    if watch() == 0 { return f(c, a); }
    let e = c.err;
    let r = if super::rec::on() {
        if n.starts_with("glUnmapBuffer") { if let Some(b) = buffer(c, a.u(0)) { if let Some(m) = b.map { super::rec::mapped(a.u(0), m.0, &b.d[m.0..m.0 + m.1]); } } }
        super::rec::before(c, n, a);
        let r = f(c, a);
        super::rec::after(c, k, n, a, r);
        r
    } else { f(c, a) };
    if watch() & 2 != 0 || c.err != e { eprintln!("gl: {n}({:x?} {:?}) = {r:x}{}", &a.i[..9], &a.f[..4], if c.err != e { format!(" ERROR {:x}", c.err) } else { String::new() }); }
    if n == "glCompileShader" { if let Some(s) = c.s().sh.get(&(a.i[0] as u32)) { if !s.ok || watch() & 4 != 0 { eprintln!("gl: shader {}: {}\n{}", a.i[0], s.log, s.src); } } }
    if n == "glLinkProgram" { if let Some(p) = c.s().pr.get(&(a.i[0] as u32)) { if p.linked.is_none() { eprintln!("gl: program {}: {}", a.i[0], p.log); } } }
    r
}
/// What to tell about on the standard error output, from the environment: TINYDROID_GL=errors,calls,shaders,time,record=FILE
/// (and `slow`, see exec.rs; `cpu`, `gpu` and `desktop`, see host.rs)
pub fn watch() -> u32 {
    static W: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *W.get_or_init(|| std::env::var("TINYDROID_GL").map_or(0, |v| v.split(',').map(|x| match x { "errors" => 1, "calls" => 3, "shaders" => 5, "time" => 8, _ => (x.starts_with("record=") as u32) << 4 }).fold(0, |a, b| a | b)))
}
