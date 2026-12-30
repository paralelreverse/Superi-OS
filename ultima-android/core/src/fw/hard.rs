// Some texts follow Android (Apache-2.0), see NOTICE
//! Pictures that go from hand to hand: ImageReader, whose surface an app empties by itself, and HardwareBuffer, which names
//! one picture for whoever wants it: Java, native code, OpenGL. Nothing is copied before somebody looks at the pixels.
use super::graphics::{bmp, convert, wrap_bitmap};
use super::os::{mk, parcel_any, parcel_put};
use super::view::*;
use super::*;
use crate::gfx::paint::*;
use crate::natives::lang::err;
use std::collections::VecDeque;

/// Numbers of formats, on which HardwareBuffer, PixelFormat and ImageFormat agree
pub const RGBA: i32 = 1;
const RGBX: i32 = 2;
const RGB: i32 = 3;
const RGB565: i32 = 4;
const BLOB: i32 = 0x21;
const PRIVATE: i32 = 0x22;
pub const YUV: i32 = 0x23;

/// Native code holds one by its address and counts who does (`acquire` and `release` of AHardwareBuffer are those of Rc).
pub struct Hard { pub b: Rc<Bmp>, pub fmt: i32, pub usage: u64, copy: RefCell<Vec<u8>> }
impl Hard {
    /// A picture that is there. Everybody can read it, and OpenGL can draw with it.
    pub fn of(b: Rc<Bmp>, usage: u64) -> Rc<Hard> { let fmt = match b.fmt { Fmt::Yuv => YUV, Fmt::Rgb565 => RGB565, Fmt::A8 => BLOB, _ => RGBA }; Rc::new(Hard { b, fmt, usage: usage | 0x103, copy: Default::default() }) }
    pub fn can(w: i32, h: i32, layers: i32, fmt: i32) -> bool { layers == 1 && w > 0 && h > 0 && match fmt { RGBA | RGBX | RGB565 => w <= 8192 && h <= 8192, BLOB => h == 1 && w <= 64 << 20, _ => false } }
    pub fn new(w: i32, h: i32, layers: i32, fmt: i32, usage: u64) -> Option<Rc<Hard>> {
        if !Hard::can(w, h, layers, fmt) { return None; }
        let b = Bmp::new(w, h, match fmt { RGB565 => Fmt::Rgb565, BLOB => Fmt::A8, _ => Fmt::Rgba });
        if fmt == RGBX { b.opaque.set(true); }
        Some(Rc::new(Hard { b: Rc::new(b), fmt, usage, copy: Default::default() }))
    }
    /// Where its pixels are, and how many bytes each of them and each line has. Frames of videos and of OpenGL are copied for that.
    pub fn bits(&self) -> (*mut u8, usize, usize) {
        let mut p = self.b.px.borrow_mut();
        if !p.is_empty() { return (p.as_mut_ptr(), self.b.fmt.bpp(), self.b.stride()); }
        let mut c = self.copy.borrow_mut();
        if c.is_empty() { *c = pixels(&self.b, RGBA); }
        (c.as_mut_ptr(), 4, self.b.w as usize * 4)
    }
}
/// All pixels in one of the formats for colours, line after line without gaps
fn pixels(b: &Bmp, fmt: i32) -> Vec<u8> {
    let (w, h) = (b.w.max(0) as usize, b.h.max(0) as usize);
    let mut l = vec![0u32; w];
    let mut o = Vec::with_capacity(w * h * match fmt { RGB => 3, RGB565 => 2, _ => 4 });
    for y in 0..h {
        b.line(y as i32, &mut l);
        for p in &l { match fmt { RGB => o.extend(&p.to_le_bytes()[..3]), RGB565 => o.extend((to565(*p) as u16).to_le_bytes()), _ => o.extend(p.to_le_bytes()) } }
    }
    o
}
/// The HardwareBuffer of a Java object
pub fn hard(vm: &Vm, o: Ref) -> Option<&'static Rc<Hard>> { let h = if o == 0 { 0 } else { vm.get_field(o, "mNativeObject") }; if h == 0 { None } else { Some(unsafe { &*(h as usize as *const Rc<Hard>) }) } }
fn hb(h: i64) -> &'static Rc<Hard> { unsafe { &*(h as usize as *const Rc<Hard>) } }
fn java(vm: &mut Vm, h: Rc<Hard>) -> NRes { let c = vm.boot("Landroid/hardware/HardwareBuffer;"); let t = vm.t(); vm.ensure_init(t, c)?; let h = crate::handle(h); mk(vm, c, "(J)V", &[h as u32, (h >> 32) as u32]) }

/// What waits for an ImageReader. `out`: how many the app has; `weak`: the reader for its events; `seen`: when it was here last
pub struct Line { fmt: i32, max: u32, usage: u64, out: u32, q: VecDeque<(Rc<Bmp>, i64)>, pub weak: u32, seen: u64 }
impl Line {
    fn room(&self) -> usize { self.max.clamp(1, 3) as usize + 1 }
    /// Whoever fills it waits for whoever empties it, as long as somebody still comes to do that.
    pub fn full(&self, now: u64) -> bool { self.q.len() >= self.room() && now < self.seen + 500_000_000 }
    pub fn add(&mut self, b: Rc<Bmp>, at: i64) {
        // the threads and textures of OpenGL are not there for long
        if let Some(f) = &b.gl { f.whole(); }
        while self.q.len() >= self.room() { self.q.pop_front(); }
        self.q.push_back((b, at));
    }
}
/// An Image of an ImageReader
struct Img { b: Rc<Bmp>, fmt: i32, usage: u64, copy: Vec<u8> }
fn img(vm: &Vm, o: Ref) -> Result<&'static mut Img, Trap> { let h = vm.get_field(o, "mNativeBuffer"); if h == 0 { return Err(Trap::New("Ljava/lang/IllegalStateException;", "Image is already released".into())); } Ok(unsafe { &mut *(h as usize as *mut Img) }) }
fn reader(vm: &Vm, o: Ref) -> Option<&'static SurfRc> { let h = vm.get_field(o, "mNativeContext"); if h == 0 { None } else { Some(unsafe { &*(h as usize as *const SurfRc) }) } }
/// Where the parts of a picture are: address, bytes, from line to line, from pixel to pixel
fn planes(i: &mut Img) -> Vec<(u64, usize, usize, usize)> {
    if let (Some(f), YUV) = (&i.b.yuv, i.fmt) {
        let [l, t, _, h] = f.crop;
        return (0..3).map(|k| {
            let s = (k > 0) as usize;
            let (at, st) = f.plane(k);
            let from = at + (t >> s) * st + (l >> s);
            let end = at + st * (f.h + s >> s);
            (unsafe { f.px.as_ptr().add(from) } as u64, ((h + s >> s) * st).min(end - from), st, 1)
        }).collect();
    }
    let n = match i.fmt { RGB => 3, RGB565 => 2, _ => 4 };
    let (w, h) = (i.b.w as usize, i.b.h as usize);
    let p = i.b.px.borrow();
    let same = !p.is_empty() && i.b.fmt == match i.fmt { RGB565 => Fmt::Rgb565, RGB => Fmt::A8, _ => Fmt::Rgba };
    if !same && i.copy.is_empty() { i.copy = pixels(&i.b, i.fmt); }
    vec![(if same { p.as_ptr() } else { i.copy.as_ptr() } as u64, w * h * n, w * n, n)]
}

pub fn register(n: &mut Nats) {
    n.class("Landroid/media/ImageReader;");
    n.n("nativeClassInit", |_, _| Ok(0));
    n.n("nativeInit", |vm, a| {
        // this, weak self, width, height, format, how many the app can have at a time, usage
        let (weak, seen, mut s) = (vm.global(a.r(1)), vm.host.now(), Surf::aside(vm, "ImageReader", a.i(2), a.i(3)));
        s.line = Some(Box::new(Line { fmt: a.i(4), max: a.u(5), usage: a.j(6) as u64, out: 0, q: VecDeque::new(), weak, seen }));
        let h = crate::handle(Rc::new(RefCell::new(s)));
        vm.set_field(a.r(0), "mNativeContext", h);
        Ok(0)
    });
    n.n("nativeClose", |vm, a| {
        let h = vm.get_field(a.r(0), "mNativeContext");
        if h == 0 { return Ok(0); }
        vm.set_field(a.r(0), "mNativeContext", 0);
        let s = unsafe { *Box::from_raw(h as usize as *mut SurfRc) };
        let l = { let mut s = s.borrow_mut(); s.dead = true; s.line.take() };
        if let Some(l) = l { vm.drop_global(l.weak); }
        Ok(0)
    });
    n.n("nativeGetSurface", |vm, a| { let Some(s) = reader(vm, a.r(0)) else { return Ok(0) }; let h = crate::handle(s.clone()); let c = vm.boot("Landroid/view/Surface;"); mk(vm, c, "(J)V", &[h as u32, (h >> 32) as u32]) });
    n.n("nativeImageSetup", |vm, a| {
        // 0: here it is, 1: there is none, 2: the app has as many as it said
        let Some(s) = reader(vm, a.r(0)) else { return Ok(1) };
        let mut s = s.borrow_mut();
        let Some(l) = s.line.as_mut() else { return Ok(1) };
        l.seen = vm.host.now();
        if l.out >= l.max { return Ok(2); }
        let Some((b, at)) = l.q.pop_front() else { return Ok(1) };
        if l.fmt == YUV && b.yuv.is_none() { let m = format!("The producer output buffer format 0x{:x} doesn't match the ImageReader's configured buffer format 0x23.", if b.fmt == Fmt::Rgb565 { RGB565 } else { RGBA }); return Err(Trap::New("Ljava/lang/UnsupportedOperationException;", m)); }
        l.out += 1;
        let h = crate::handle(Img { b, fmt: l.fmt, usage: l.usage, copy: vec![] });
        for (k, v) in [("mNativeBuffer", h), ("mTimestamp", at as u64), ("mTransform", 0), ("mScalingMode", 0)] { vm.set_field(a.r(1), k, v); }
        Ok(0)
    });
    fn back(vm: &mut Vm, o: Ref) { let now = vm.host.now(); if let Some(s) = reader(vm, o) { if let Some(l) = s.borrow_mut().line.as_mut() { l.out = l.out.saturating_sub(1); l.seen = now; } } }
    n.n("nativeReleaseImage", |vm, a| { let h = vm.get_field(a.r(1), "mNativeBuffer"); if h != 0 { unsafe { drop(Box::from_raw(h as usize as *mut Img)) } vm.set_field(a.r(1), "mNativeBuffer", 0); back(vm, a.r(0)); } Ok(0) });
    // the picture goes on without its reader
    n.n("nativeDetachImage", |vm, a| { back(vm, a.r(0)); Ok(0) });
    n.n("nativeDiscardFreeBuffers", |_, _| Ok(0));

    n.class("Landroid/media/ImageReader$SurfaceImage;");
    n.n("nativeGetWidth", |vm, a| Ok(img(vm, a.r(0))?.b.w as u64));
    n.n("nativeGetHeight", |vm, a| Ok(img(vm, a.r(0))?.b.h as u64));
    n.n("nativeGetFormat", |vm, a| Ok(img(vm, a.r(0))?.fmt as u64));
    n.n("nativeGetHardwareBuffer", |vm, a| { let i = img(vm, a.r(0))?; let h = Hard::of(i.b.clone(), i.usage); java(vm, h) });
    n.n("nativeCreatePlanes", |vm, a| {
        // image, how many, format of the reader
        let i = img(vm, a.r(0))?;
        let l = if a.u(1) == 0 || i.fmt == PRIVATE { vec![] } else { planes(i) };
        let at: Vec<i64> = l.iter().flat_map(|p| [p.0 as i64, p.1 as i64]).collect();
        let mut st = vec![a.r(0)];
        for p in &l { st.extend([p.2 as u32, p.3 as u32]); }
        let (c, arr) = (vm.boot("Ltinydroid/Codec;"), vm.arr_longs(&at));
        let m = vm.method(c, "views", "([J)[Ljava/nio/ByteBuffer;");
        let t = vm.t();
        vm.ensure_init(t, c)?;
        Err(Trap::call(m, &[arr]).then(|vm, st, r| {
            let l = match r { Ok(l) => l as Ref, Err(e) => return Err(Trap::Throw(e)) };
            let c = vm.boot("Landroid/media/ImageReader$SurfaceImage$SurfacePlane;");
            let mut v = vec![];
            for k in 0..vm.heap.len(l) {
                let o = vm.heap.new_obj(c);
                let b = vm.heap.r32(l, 8 + k * 4);
                for (n, x) in [("this$1", st[0]), ("mRowStride", st[1 + k as usize * 2]), ("mPixelStride", st[2 + k as usize * 2]), ("mBuffer", b)] { vm.set_field(o, n, x as u64); }
                v.push(o);
            }
            let c = vm.array_of(c);
            Ok(vm.arr_refs(c, &v) as u64)
        }, &st, 1))
    });

    n.class("Landroid/hardware/HardwareBuffer;");
    n.n("nCreateHardwareBuffer", |_, a| Ok(Hard::new(a.i(0), a.i(1), a.i(3), a.i(2), a.j(4) as u64).map_or(0, crate::handle)));
    n.n("nIsSupported", |_, a| Ok(Hard::can(a.i(0), a.i(1), a.i(3), a.i(2)) as u64));
    n.n("nGetNativeFinalizer", |_, _| Ok(crate::finalizer::<Rc<Hard>>()));
    n.n("nGetWidth", |_, a| Ok(hb(a.j(0)).b.w as u64));
    n.n("nGetHeight", |_, a| Ok(hb(a.j(0)).b.h as u64));
    n.n("nGetFormat", |_, a| Ok(hb(a.j(0)).fmt as u64));
    n.n("nGetLayers", |_, _| Ok(1));
    n.n("nGetUsage", |_, a| Ok(hb(a.j(0)).usage));
    n.n("nWriteHardwareBufferToParcel", |vm, a| { let p = vm.get_field(a.r(2), "mNativePtr") as i64; parcel_put(p, hb(a.j(0)).clone()); Ok(0) });
    n.n("nReadHardwareBufferFromParcel", |vm, a| { let p = vm.get_field(a.r(0), "mNativePtr") as i64; Ok(parcel_any::<Hard>(p).map_or(0, crate::handle)) });

    n.class("Landroid/graphics/Bitmap;");
    n.n("nativeGetHardwareBuffer", |vm, a| { let b = bmp(a.j(0)); let h = Hard::of(if b.fmt == Fmt::F16 { Rc::new(convert(b, Fmt::Rgba)) } else { b.clone() }, 0); java(vm, h) });
    n.n("nativeWrapHardwareBufferBitmap", |vm, a| match hard(vm, a.r(0)).cloned() { Some(h) if h.b.fmt != Fmt::A8 => { h.b.hard.set(true); wrap_bitmap(vm, h.b.clone(), -1, None, false) }, Some(_) => Ok(0), None => err("Ljava/lang/IllegalStateException;", "This HardwareBuffer has been closed and cannot be used.") });
}
