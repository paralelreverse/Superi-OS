// Parts follow Android (Apache-2.0), see NOTICE
//! RenderScript without scripts: allocations, and what every phone brings along to work on them (ScriptIntrinsic*). Most apps blur a picture with it.
//! A script of their own is bitcode for a compiler that is not here: that one says that it could not be loaded, as on a phone where its compiler fails.
use super::graphics::bmp;
use crate::gfx::paint::{Bmp, Fmt};
use crate::heap::Ref;
use crate::vm::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// `n`: numbers in one, each `bytes` long, `float`: what kind; three take the room of four
struct Elem { bytes: usize, n: usize, float: bool }
impl Elem { fn size(&self) -> usize { self.bytes * if self.n == 3 { 4 } else { self.n } } }
struct Kind { e: Rc<Obj>, x: usize, y: usize, z: usize, yuv: u32 }
/// Its own memory, or that of a bitmap
enum Data { Own(RefCell<Vec<u8>>), Of(Rc<Bmp>) }
struct Alloc { t: Rc<Obj>, d: Data }
#[derive(Default)]
struct Script { id: u32, num: RefCell<HashMap<u32, Vec<u8>>>, obj: RefCell<HashMap<u32, Rc<Obj>>> }
enum Obj { Elem(Elem), Kind(Kind), Alloc(Alloc), Script(Script), Other }
/// A connection: which thread waits for messages, and whether it may go
#[derive(Default)]
struct Con { waits: Cell<u32>, over: Cell<bool> }

fn obj(h: i64) -> Option<&'static Rc<Obj>> { if h == 0 { None } else { Some(unsafe { &*(h as usize as *const Rc<Obj>) }) } }
fn con(h: i64) -> &'static Con { unsafe { &*(h as usize as *const Con) } }
impl Obj {
    fn elem(&self) -> &Elem { match self { Obj::Elem(e) => e, Obj::Kind(k) => k.e.elem(), Obj::Alloc(a) => a.t.elem(), _ => &Elem { bytes: 1, n: 1, float: false } } }
    fn dims(&self) -> (usize, usize, usize) { match self { Obj::Kind(k) => (k.x, k.y.max(1), k.z.max(1)), Obj::Alloc(a) => a.t.dims(), _ => (0, 0, 0) } }
    fn yuv(&self) -> u32 { match self { Obj::Kind(k) => k.yuv, Obj::Alloc(a) => a.t.yuv(), _ => 0 } }
    fn row(&self) -> usize { self.dims().0 * self.elem().size() }
    fn with<R>(&self, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        let Obj::Alloc(a) = self else { return None };
        Some(match &a.d { Data::Own(v) => f(&mut v.borrow_mut()), Data::Of(b) => { let r = f(&mut b.px.borrow_mut()); b.dirty(); r } })
    }
    fn bytes(&self) -> Vec<u8> { self.with(|d| d.to_vec()).unwrap_or_default() }
}
fn bitmap(vm: &Vm, r: Ref) -> Option<Rc<Bmp>> { if r == 0 { return None; } let h = vm.get_field(r, "mNativePtr"); if h == 0 { None } else { Some(bmp(h as i64).clone()) } }
fn new(o: Obj) -> NRes { Ok(crate::handle(Rc::new(o))) }
/// The pixels of a bitmap for an allocation of this kind
fn take(b: &Rc<Bmp>, o: &Obj) {
    let px = if b.yuv.is_some() || b.gl.is_some() { super::graphics::convert(b, Fmt::Rgba).px.borrow().to_vec() } else { b.px.borrow().to_vec() };
    o.with(|d| { let n = d.len().min(px.len()); d[..n].copy_from_slice(&px[..n]); });
}

// ---- what they do ----
/// The bell curve that Android takes for a radius
fn bell(radius: f32) -> Vec<f32> {
    let (s, r) = (0.4 * radius + 0.6, radius.ceil() as i32);
    let w: Vec<f32> = (-r..=r).map(|i| (-((i * i) as f32) / (2. * s * s)).exp()).collect();
    let all: f32 = w.iter().sum();
    w.iter().map(|v| v / all).collect()
}
fn blur(src: &[u8], w: usize, h: usize, n: usize, radius: f32) -> Vec<u8> {
    let k = bell(radius.clamp(0.01, 25.));
    let (r, row) = (k.len() / 2, w * n);
    let mut out = vec![0u8; src.len()];
    if w == 0 || h == 0 || src.len() < row * h { return out; }
    // down first, one line of sums at a time, then along it with the ends drawn out
    let (mut line, mut wide) = (vec![0f32; row], vec![0f32; row + 2 * r * n]);
    for y in 0..h {
        line.fill(0.);
        for (i, f) in k.iter().enumerate() {
            let at = (y + i).saturating_sub(r).min(h - 1) * row;
            for (o, v) in line.iter_mut().zip(&src[at..at + row]) { *o += *v as f32 * f; }
        }
        wide[r * n..r * n + row].copy_from_slice(&line);
        for i in 0..r { for c in 0..n { wide[i * n + c] = line[c]; wide[(r + w + i) * n + c] = line[row - n + c]; } }
        line.fill(0.);
        for (i, f) in k.iter().enumerate() { for (o, v) in line.iter_mut().zip(&wide[i * n..i * n + row]) { *o += *v * f; } }
        for (o, v) in out[y * row..][..row].iter_mut().zip(&line) { *o = (*v + 0.5) as u8; }
    }
    out
}
fn floats(b: Option<&Vec<u8>>, n: usize) -> Vec<f32> { let mut v: Vec<f32> = b.map_or(vec![], |b| b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()); v.resize(n, 0.); v }
fn byte(v: f32) -> u8 { (v + 0.5).clamp(0., 255.) as u8 }
/// Each number from those around it; beyond the edge lies what is at the edge
fn convolve(src: &[u8], w: usize, h: usize, n: usize, k: &[f32], side: usize) -> Vec<u8> {
    let half = side / 2;
    let mut out = vec![0u8; src.len()];
    for y in 0..h { for x in 0..w { for c in 0..n {
        let mut s = 0.;
        for j in 0..side { for i in 0..side { s += k[j * side + i] * src[((y + j).saturating_sub(half).min(h - 1) * w + (x + i).saturating_sub(half).min(w - 1)) * n + c] as f32; } }
        out[(y * w + x) * n + c] = byte(s);
    } } }
    out
}
/// Porter and Duff, as they are numbered there; the target has been multiplied by its own opacity
fn blend(op: u32, s: &[u8], d: &mut [u8]) {
    let m = |a: u8, b: u8| (a as u32 * b as u32 + 127) / 255;
    for (s, d) in s.chunks_exact(4).zip(d.chunks_exact_mut(4)) {
        let (sa, da) = (s[3], d[3]);
        for c in 0..4 {
            let (a, b) = (s[c], d[c]);
            d[c] = match op {
                0 => 0, 1 => a as u32, 2 => b as u32, 3 => a as u32 + m(b, 255 - sa), 4 => b as u32 + m(a, 255 - da), 5 => m(a, da), 6 => m(b, sa), 7 => m(a, 255 - da), 8 => m(b, 255 - sa),
                9 => if c == 3 { da as u32 } else { m(a, da) + m(b, 255 - sa) }, 10 => if c == 3 { sa as u32 } else { m(b, sa) + m(a, 255 - da) }, 11 => m(a, 255 - da) + m(b, 255 - sa),
                14 => m(a, b), 34 => a as u32 + b as u32, 35 => (b as u32).saturating_sub(a as u32), _ => b as u32,
            }.min(255) as u8;
        }
    }
}
/// The way between four points in a row
fn cubic(p: [f32; 4], x: f32) -> f32 { p[1] + 0.5 * x * (p[2] - p[0] + x * (2. * p[0] - 5. * p[1] + 4. * p[2] - p[3] + x * (3. * (p[1] - p[2]) + p[3] - p[0]))) }
fn resize(src: &[u8], (w, h): (usize, usize), n: usize, (tw, th): (usize, usize)) -> Vec<u8> {
    let mut out = vec![0u8; tw * th * n];
    let place = |i: usize, of: usize, to: usize| { let p = (i as f32 + 0.5) * of as f32 / to as f32 - 0.5; (p.floor() as i64, p - p.floor()) };
    let at = |x: i64, y: i64, c: usize| src[(y.clamp(0, h as i64 - 1) as usize * w + x.clamp(0, w as i64 - 1) as usize) * n + c] as f32;
    for y in 0..th {
        let (y0, fy) = place(y, h, th);
        for x in 0..tw {
            let (x0, fx) = place(x, w, tw);
            for c in 0..n { let l: [f32; 4] = std::array::from_fn(|j| cubic(std::array::from_fn(|i| at(x0 - 1 + i as i64, y0 - 1 + j as i64, c)), fx)); out[(y * tw + x) * n + c] = byte(cubic(l, fy)); }
        }
    }
    out
}
fn run(s: &Script, slot: u32, from: Option<Rc<Obj>>, to: Option<Rc<Obj>>, only: Option<[usize; 4]>) -> Result<(), String> {
    let (num, held) = (s.num.borrow(), s.obj.borrow());
    // some are given their input beforehand
    let src = from.or_else(|| held.get(&match s.id { 6 | 12 => 0, _ => 1 }).cloned()).ok_or("no input")?;
    let (w, h, _) = src.dims();
    let n = src.elem().size();
    if src.elem().float || src.elem().bytes != 1 { return Err("only bytes".into()); }
    let data = src.bytes();
    if s.id == 9 {
        // how often each value occurs: for each channel, or for a mixture of them
        let out = held.get(&1).ok_or("no output")?;
        let ch = out.elem().n;
        let mut v = vec![0u32; 256 * if ch == 3 { 4 } else { ch }];
        let step = v.len() / 256;
        let dot = num.get(&0).map(|b| floats(Some(b), 4)).unwrap_or(vec![0.299, 0.587, 0.114, 0.]);
        for p in data.chunks_exact(n) { if slot == 1 { let l: f32 = p.iter().zip(&dot).map(|(a, b)| *a as f32 * b).sum(); v[byte(l) as usize * step] += 1; } else { for c in 0..ch.min(n) { v[p[c] as usize * step + c] += 1; } } }
        out.with(|d| for (o, v) in d.chunks_exact_mut(4).zip(&v) { o.copy_from_slice(&v.to_le_bytes()); });
        return Ok(());
    }
    let to = to.ok_or("no output")?;
    let (tw, th, _) = to.dims();
    let tn = to.elem().size();
    if to.elem().bytes != 1 { return Err("only bytes".into()); }
    let mut out = match s.id {
        5 => blur(&data, w, h, n, num.get(&0).map_or(5., |b| floats(Some(b), 1)[0])),
        1 => convolve(&data, w, h, n, &floats(num.get(&0), 9), 3),
        4 => convolve(&data, w, h, n, &floats(num.get(&0), 25), 5),
        2 => {
            // columns one after the other
            let (m, add) = (floats(num.get(&0), 16), floats(num.get(&1), 4));
            let mut o = vec![0u8; w * h * tn];
            for (p, q) in data.chunks_exact(n).zip(o.chunks_exact_mut(tn)) { for (r, q) in q.iter_mut().enumerate() { *q = byte(p.iter().enumerate().map(|(c, v)| m[c * 4 + r] * *v as f32).sum::<f32>() + add[r] * 255.); } }
            o
        }
        3 => { let t = held.get(&0).ok_or("no table")?.bytes(); if t.len() < 1024 || n != 4 { return Err("no table".into()); } data.iter().enumerate().map(|(i, v)| t[(i & 3) << 8 | *v as usize]).collect() }
        7 => { let mut o = to.bytes(); if n != 4 { return Err("only colours".into()); } blend(slot, &data, &mut o); o }
        12 => resize(&data, (w, h), n, (tw, th)),
        6 => {
            // the kind of phone cameras (NV21), or YV12 if the type says so
            let mut o = vec![255u8; tw * th * tn];
            let (sw, sh) = if src.dims().1 > 1 { (w, h) } else { (tw, th) };
            if data.len() < sw * sh * 3 / 2 || tn != 4 { return Err("too little".into()); }
            let half = (sw / 2 + 15) & !15;
            for y in 0..th.min(sh) { for x in 0..tw.min(sw) {
                let l = data[y * sw + x] as i32 - 16;
                let (v, u) = if src.yuv() == 0x3231_5659 { let a = sw * sh + y / 2 * half + x / 2; (data.get(a).copied().unwrap_or(128), data.get(a + half * (sh / 2)).copied().unwrap_or(128)) } else { let a = sw * sh + y / 2 * sw + (x & !1); (data[a], data[a + 1]) };
                let (u, v) = (u as i32 - 128, v as i32 - 128);
                for (c, k) in [l * 298 + v * 409 + 128, l * 298 - u * 100 - v * 208 + 128, l * 298 + u * 516 + 128].into_iter().enumerate() { o[(y * tw + x) * 4 + c] = (k >> 8).clamp(0, 255) as u8; }
            } }
            o
        }
        k => return Err(format!("kind {k}")),
    };
    // a part of it: the rest stays as it was
    if let Some([x0, x1, y0, y1]) = only { let mut o = to.bytes(); for y in y0..y1.min(th) { let (a, b) = ((y * tw + x0.min(tw)) * tn, (y * tw + x1.min(tw)) * tn); if a < b && b <= o.len().min(out.len()) { o[a..b].copy_from_slice(&out[a..b]); } } out = o; }
    to.with(|d| { let k = d.len().min(out.len()); d[..k].copy_from_slice(&out[..k]); });
    Ok(())
}

/// Between an allocation and an array: `put`: into the allocation. The part begins at (x, y) and has h lines of w.
fn part(vm: &mut Vm, id: i64, r: Ref, [x, y, w, h]: [usize; 4], put: bool) {
    let Some(o) = obj(id) else { return };
    if r == 0 { return; }
    let (n, row, high) = (o.elem().size(), o.row(), o.dims().1 * o.dims().2);
    let a = vm.heap.bytes(r);
    o.with(|d| for l in 0..h {
        let (at, k, from) = (((y + l) * row) + x * n, w * n, l * w * n);
        if y + l >= high { break; }
        let k = k.min(row.saturating_sub(x * n)).min(a.len().saturating_sub(from)).min(d.len().saturating_sub(at));
        if put { d[at..at + k].copy_from_slice(&a[from..from + k]); } else { a[from..from + k].copy_from_slice(&d[at..at + k]); }
    });
}
pub fn register(n: &mut Nats) {
    n.class("Landroid/renderscript/RenderScript;");
    n.n("_nInit", |_, _| Ok(0));
    n.n("rsnSystemGetPointerSize", |_, _| Ok(8));
    n.n("nDeviceCreate", |_, _| Ok(1));
    for s in ["nDeviceDestroy", "nDeviceSetConfig", "nContextInitToClient", "rsnContextFinish", "rsnContextSetPriority", "rsnContextSetCacheDir", "rsnContextDump", "rsnContextPause", "rsnContextResume", "rsnAssignName", "rsnAllocationSyncAll", "rsnAllocationGenerateMipmaps", "rsnScriptSetTimeZone"] { n.n(s, |_, _| Ok(0)); }
    for s in ["rsnContextCreate", "rsnContextCreateGL"] { n.n(s, |_, _| Ok(crate::handle(Con::default()))); }
    // the thread for messages waits here until the connection ends: there are none, as only scripts send some
    n.n("nContextPeekMessage", |vm, a| { let c = con(a.j(1)); if c.over.get() { return Ok(0); } let t = vm.t(); c.waits.set(t.id); t.wake_at = u64::MAX; Err(Trap::Block(Wait::Sleep)) });
    n.n("nContextGetUserMessage", |_, _| Ok(0));
    n.n("nContextDeinitToClient", |vm, a| { let c = con(a.j(1)); c.over.set(true); let id = c.waits.get(); for t in vm.threads.iter_mut().flatten() { if t.id == id && t.wait == Wait::Sleep { t.wake_at = 0; } } Ok(0) });
    n.n("rsnContextDestroy", |_, a| { unsafe { drop(Box::from_raw(a.j(1) as usize as *mut Con)) } Ok(0) });
    n.n("rsnObjDestroy", |_, a| { if a.j(3) != 0 { unsafe { drop(Box::from_raw(a.j(3) as usize as *mut Rc<Obj>)) } } Ok(0) });

    // (connection, type of number, meaning, normalised, how many)
    n.n("rsnElementCreate", |_, a| {
        let t = a.j(3);
        let bytes = match t { 1 | 5 | 9 | 13 | 14 | 15 => 2, 2 | 6 | 10 => 4, 3 | 7 | 11 => 8, 16 => 64, 17 => 36, 18 => 16, 1000.. => 8, _ => 1 };
        new(Obj::Elem(Elem { bytes, n: a.u(7).max(1) as usize, float: matches!(t, 1..=3) }))
    });
    n.n("rsnElementCreate2", |vm, a| {
        let l = |r: Ref, k: usize| -> i64 { i64::from_le_bytes(vm.heap.bytes(r)[k * 8..k * 8 + 8].try_into().unwrap()) };
        let many = vm.heap.len(a.r(3)) as usize;
        let size = (0..many).map(|k| obj(l(a.r(3), k)).map_or(0, |o| o.elem().size()) * vm.heap.bytes(a.r(5))[k * 4].max(1) as usize).sum::<usize>();
        new(Obj::Elem(Elem { bytes: size.max(1), n: 1, float: false }))
    });
    n.n("rsnTypeCreate", |_, a| { let Some(e) = obj(a.j(3)) else { return Ok(0) }; new(Obj::Kind(Kind { e: e.clone(), x: a.u(5) as usize, y: a.u(6) as usize, z: a.u(7) as usize, yuv: a.u(10) })) });
    n.n("rsnSamplerCreate", |_, _| new(Obj::Other));
    n.n("rsnScriptKernelIDCreate", |_, _| new(Obj::Other));
    n.n("rsnScriptFieldIDCreate", |_, _| new(Obj::Other));
    n.n("rsnScriptInvokeIDCreate", |_, _| new(Obj::Other));

    fn made(t: &Rc<Obj>) -> Alloc { let (x, y, z) = t.dims(); let n = x * y * z * t.elem().size(); Alloc { t: t.clone(), d: Data::Own(RefCell::new(vec![0; if t.yuv() != 0 { n * 3 / 2 + 64 * y } else { n }])) } }
    n.n("rsnAllocationCreateTyped", |_, a| { let Some(t) = obj(a.j(3)) else { return Ok(0) }; new(Obj::Alloc(made(t))) });
    for s in ["rsnAllocationCreateFromBitmap", "rsnAllocationCreateBitmapBackedAllocation"] {
        n.n(s, |vm, a| {
            let (Some(t), Some(b)) = (obj(a.j(3)), bitmap(vm, a.r(6))) else { return Ok(0) };
            // the bitmap itself, if somebody wants it shared (USAGE_SHARED)
            if a.u(7) & 0x80 != 0 && b.yuv.is_none() && b.gl.is_none() { return new(Obj::Alloc(Alloc { t: t.clone(), d: Data::Of(b) })); }
            let o = Obj::Alloc(made(t));
            take(&b, &o);
            new(o)
        });
    }
    n.n("rsnAllocationCopyFromBitmap", |vm, a| { if let (Some(o), Some(b)) = (obj(a.j(3)), bitmap(vm, a.r(5))) { if !matches!(&**o, Obj::Alloc(Alloc { d: Data::Of(x), .. }) if Rc::ptr_eq(x, &b)) { take(&b, o); } } Ok(0) });
    n.n("rsnAllocationCopyToBitmap", |vm, a| {
        if let (Some(o), Some(b)) = (obj(a.j(3)), bitmap(vm, a.r(5))) {
            if matches!(&**o, Obj::Alloc(Alloc { d: Data::Of(x), .. }) if Rc::ptr_eq(x, &b)) { return Ok(0); }
            let v = o.bytes();
            { let mut d = b.px.borrow_mut(); let k = d.len().min(v.len()); d[..k].copy_from_slice(&v[..k]); }
            b.dirty();
        }
        Ok(0)
    });
    n.n("rsnAllocationGetType", |_, a| Ok(match obj(a.j(3)).map(|o| &**o) { Some(Obj::Alloc(x)) => crate::handle(x.t.clone()), _ => 0 }));
    // (.., where, level, how many, array, bytes, kind, length, padding)
    n.n("rsnAllocationData1D", |vm, a| { line(vm, a, true); Ok(0) });
    n.n("rsnAllocationRead1D", |vm, a| { line(vm, a, false); Ok(0) });
    fn line(vm: &mut Vm, a: A, put: bool) {
        let Some(o) = obj(a.j(3)) else { return };
        let (n, r) = (o.elem().size(), a.r(8));
        if r == 0 { return; }
        let (at, k) = (a.u(5) as usize * n, a.u(7) as usize * n);
        let b = vm.heap.bytes(r);
        o.with(|d| { let k = k.min(b.len()).min(d.len().saturating_sub(at)); if put { d[at..at + k].copy_from_slice(&b[..k]); } else { b[..k].copy_from_slice(&d[at..at + k]); } });
    }
    n.n("rsnAllocationData2D(JJIIIIIILjava/lang/Object;IIIZ)V", |vm, a| { part(vm, a.j(3), a.r(11), [a.u(5) as usize, a.u(6) as usize, a.u(9) as usize, a.u(10) as usize], true); Ok(0) });
    n.n("rsnAllocationRead2D", |vm, a| { part(vm, a.j(3), a.r(11), [a.u(5) as usize, a.u(6) as usize, a.u(9) as usize, a.u(10) as usize], false); Ok(0) });
    n.n("rsnAllocationRead", |vm, a| { if let Some(o) = obj(a.j(3)) { let (r, d) = (a.r(5), o.bytes()); if r != 0 { let b = vm.heap.bytes(r); let k = b.len().min(d.len()); b[..k].copy_from_slice(&d[..k]); } } Ok(0) });
    n.n("rsnAllocationData2D(JJIIIILandroid/graphics/Bitmap;)V", |vm, a| {
        if let (Some(o), Some(b)) = (obj(a.j(3)), bitmap(vm, a.r(9))) {
            let (x, y, n, row, high) = (a.u(5) as usize, a.u(6) as usize, o.elem().size(), o.row(), o.dims().1);
            let (px, st) = (b.px.borrow().to_vec(), b.stride());
            o.with(|d| for l in 0..b.h as usize { if y + l >= high { break; } let (at, k) = ((y + l) * row + x * n, st.min(row.saturating_sub(x * n))); if at + k <= d.len() && (l * st + k) <= px.len() { d[at..at + k].copy_from_slice(&px[l * st..l * st + k]); } });
        }
        Ok(0)
    });
    // from one allocation into another: (.., x, y, level, face, w, h, source, its x, y, ..)
    n.n("rsnAllocationData2D(JJIIIIIIJIIII)V", |_, a| {
        if let (Some(o), Some(s)) = (obj(a.j(3)), obj(a.j(11))) {
            let (v, n, sr, row) = (s.bytes(), o.elem().size(), s.row(), o.row());
            let g = |i: usize| a.u(i) as usize;
            o.with(|d| for l in 0..g(10) { let (t, f, k) = ((g(6) + l) * row + g(5) * n, (g(14) + l) * sr + g(13) * n, g(9) * n); if t + k <= d.len() && f + k <= v.len() { d[t..t + k].copy_from_slice(&v[f..f + k]); } });
        }
        Ok(0)
    });

    n.n("rsnScriptCCreate", |vm, _| { vm.log(5, "RenderScript", "a script of its own: there is no compiler for it"); Ok(0) });
    n.n("rsnScriptIntrinsicCreate", |_, a| new(Obj::Script(Script { id: a.u(3), ..Default::default() })));
    fn keep(a: A, v: Vec<u8>) { if let Some(Obj::Script(s)) = obj(a.j(3)).map(|o| &**o) { s.num.borrow_mut().insert(a.u(5), v); } }
    n.n("rsnScriptSetVarF", |_, a| { keep(a, a.u(6).to_le_bytes().to_vec()); Ok(0) });
    n.n("rsnScriptSetVarI", |_, a| { keep(a, a.u(6).to_le_bytes().to_vec()); Ok(0) });
    n.n("rsnScriptSetVarV", |vm, a| { let b = vm.heap.bytes(a.r(6)).to_vec(); keep(a, b); Ok(0) });
    n.n("rsnScriptSetVarObj", |_, a| { if let Some(Obj::Script(s)) = obj(a.j(3)).map(|o| &**o) { match obj(a.j(6)) { Some(o) => { s.obj.borrow_mut().insert(a.u(5), o.clone()); } None => { s.obj.borrow_mut().remove(&a.u(5)); } } } Ok(0) });
    n.n("rsnScriptBindAllocation", |_, _| Ok(0));
    // (.., which, inputs, output, parameters, {from x, to x, from y, to y, ..})
    n.n("rsnScriptForEach", |vm, a| {
        let Some(Obj::Script(s)) = obj(a.j(3)).map(|o| &**o) else { return Ok(0) };
        let from = if a.r(6) != 0 && vm.heap.len(a.r(6)) > 0 { obj(i64::from_le_bytes(vm.heap.bytes(a.r(6))[..8].try_into().unwrap())).cloned() } else { None };
        let only = if a.r(10) == 0 { None } else { let b = vm.heap.bytes(a.r(10)); let g = |i: usize| b.get(i * 4..i * 4 + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize); Some([g(0), if g(1) == 0 { usize::MAX } else { g(1) }, g(2), if g(3) == 0 { usize::MAX } else { g(3) }]) };
        if let Err(e) = run(s, a.u(5), from, obj(a.j(7)).cloned(), only) { vm.log(5, "RenderScript", &format!("intrinsic {}: {e}", s.id)); }
        Ok(0)
    });
}
#[cfg(test)]
mod tests {
    #[test]
    fn blur_keeps_what_is_even() {
        let v = vec![77u8; 40 * 30 * 4];
        assert_eq!(super::blur(&v, 40, 30, 4, 25.), v);
        // a dot spreads evenly to all sides, and nothing gets lost
        let mut d = vec![0u8; 41 * 41]; d[20 * 41 + 20] = 255;
        let o = super::blur(&d, 41, 41, 1, 3.);
        assert_eq!((o[20 * 41 + 19], o[19 * 41 + 20]), (o[20 * 41 + 21], o[21 * 41 + 20]));
        assert!((o.iter().map(|v| *v as i32).sum::<i32>() - 255).abs() < 12);
    }
}
