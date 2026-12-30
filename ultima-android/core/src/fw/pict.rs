// Parts follow Android (Apache-2.0), see NOTICE
//! Pictures beyond a plain bitmap: those that move (AnimatedImageDrawable, Movie), parts of large ones (BitmapRegionDecoder),
//! and the ways out: files (Bitmap.compress, YuvImage) and parcels.
use super::graphics::*;
use super::os::{mk, parcel_get, parcel_put};
use super::*;
use crate::gfx::canvas::{Draw, Op, Ren};
use crate::gfx::film::Film;
use crate::gfx::geom::*;
use crate::gfx::image::{Sole, LONG};
use crate::gfx::paint::*;
use crate::natives::lang::err;

type Rest = fn(&mut Vm, Vec<u8>, &[u32], Ref) -> NRes;
/// All of an InputStream, read through Java piece by piece; then `rest` with it, with `st`, of which `refs` tells the objects, and with what the stream has thrown.
pub fn slurp(vm: &mut Vm, stream: Ref, buf: Ref, st: &[u32], refs: u32, rest: Rest) -> NRes {
    struct Acc { d: Vec<u8>, refs: u32, rest: Rest }
    fn step(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
        let acc = (st[2] as u64 | (st[3] as u64) << 32) as usize as *mut Acc;
        let (n, bad) = match r { Ok(v) => (v as i32, 0), Err(e) => (-1, e) };
        if n < 0 { let a = unsafe { *Box::from_raw(acc) }; return (a.rest)(vm, a.d, &st[4..], bad); }
        let a = unsafe { &mut *acc };
        let b = vm.heap.bytes(st[1]);
        a.d.extend_from_slice(&b[..b.len().min(n as usize)]);
        // what is no picture is not read to its end
        if !crate::gfx::image::maybe(&a.d) { let a = unsafe { *Box::from_raw(acc) }; return (a.rest)(vm, a.d, &st[4..], 0); }
        let c = vm.boot("Ljava/io/InputStream;");
        let m = vm.method(c, "read", "([BII)I");
        let m = vm.select(vm.heap.class_of(st[0]), m);
        Err(Trap::call(m, &[st[0], st[1], 0, vm.heap.len(st[1])]).then(step, st, 0b11 | a.refs << 4).catching())
    }
    let buf = if buf != 0 && vm.heap.len(buf) >= 1024 { buf } else { vm.heap.new_arr(vm.k.b_arr, 16384) };
    let h = crate::handle(Acc { d: vec![], refs, rest });
    let mut s = vec![stream, buf, h as u32, (h >> 32) as u32];
    s.extend(st);
    step(vm, &s, Ok(0))
}
/// Into an OutputStream, through Java piece by piece. Answers true, or false if the stream does not take it.
pub fn pour(vm: &mut Vm, out: Ref, d: Vec<u8>) -> NRes {
    fn step(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
        let p = (st[3] as u64 | (st[4] as u64) << 32) as usize as *mut Vec<u8>;
        let (d, at) = (unsafe { &*p }, st[2] as usize);
        if r.is_err() || at >= d.len() { unsafe { drop(Box::from_raw(p)) } return Ok(r.is_ok() as u64); }
        let n = (d.len() - at).min(vm.heap.len(st[1]) as usize);
        vm.heap.bytes(st[1])[..n].copy_from_slice(&d[at..at + n]);
        let c = vm.boot("Ljava/io/OutputStream;");
        let m = vm.method(c, "write", "([BII)V");
        let m = vm.select(vm.heap.class_of(st[0]), m);
        Err(Trap::call(m, &[st[0], st[1], 0, n as u32]).then(step, &[st[0], st[1], (at + n) as u32, st[3], st[4]], 0b11).catching())
    }
    let buf = vm.heap.new_arr(vm.k.b_arr, d.len().clamp(1, 65536) as u32);
    let h = crate::handle(d);
    step(vm, &[out, buf, 0, h as u32, (h >> 32) as u32], Ok(0))
}
/// What an asset holds
fn asset(h: i64) -> Vec<u8> { let s = unsafe { &mut *(h as usize as *mut super::assets::Asset) }; s.pos = 0; let mut v = vec![0; s.size as usize]; s.read(&mut v); v }
/// What a file holds from where it stands
pub fn file(vm: &mut Vm, fd: Ref) -> Result<Vec<u8>, Trap> {
    let own = crate::natives::io::fd_int(vm, fd);
    let copy = super::proxy::whole(vm, own)?;
    let fd = copy.unwrap_or(own);
    let n = vm.ext.files.fstat(fd).map_or(0, |s| s.size);
    let p = vm.ext.files.seek(own, 0, 1).unwrap_or(0);
    let mut v = vec![];
    for k in [64, usize::MAX] {
        let at = v.len();
        v.resize(k.min((n - p.min(n)) as usize), 0);
        let _ = vm.ext.files.read(fd, &mut v[at..], Some(p + at as u64), &mut |_| {});
        if !crate::gfx::image::maybe(&v) { break; }
    }
    if let Some(c) = copy { let _ = vm.ext.files.close(c); }
    Ok(v)
}

/// An AnimatedImageDrawable: how large it wants to be, which part of it is wanted, what an app draws over every frame
struct Moving { film: Film, w: i32, h: i32, crop: Option<IRect>, over: Over, alpha: u8, filter: Option<Rc<Filter>>, mirror: bool, run: bool, fresh: bool, again: i32, left: i32, /* its own time in ms, the time of the last look, and when the next frame comes */ now: i64, seen: i64, next: i64 }
#[derive(Clone, Default)]
struct Over(Rc<RefCell<Vec<Op>>>);
impl Draw for Over { fn ver(&self) -> u32 { crate::gfx::damage::versions(&self.0.borrow()) as u32 } fn draw(&self, r: &mut Ren) { let d = r.depth(); r.save(); r.play(&self.0.borrow()); while r.depth() > d { r.restore(); } } }
impl Moving {
    /// Bring it to this moment: how long until the next frame, 0 if it stands still, -1 if it has just ended.
    fn on(&mut self, t: i64) -> i64 {
        if !self.run { return 0; }
        if self.fresh { self.fresh = false; self.film.rewind(); self.left = self.again; self.now = 0; self.seen = t; self.next = self.film.next().unwrap_or(0) as i64; return self.next.max(1); }
        self.now += t - self.seen;
        self.seen = t;
        if self.now >= self.next {
            let mut ms = self.film.next();
            if ms.is_none() && self.film.count > 1 && self.left != 0 { self.left -= (self.left > 0) as i32; self.film.rewind(); ms = self.film.next(); }
            let Some(ms) = ms else { self.run = false; return -1 };
            let at = self.next;
            self.next += ms as i64;
            // nobody has looked for a while: go on from here, do not run after it
            if self.now >= self.next { self.now = at; }
        }
        (self.next - self.now).max(1)
    }
    fn draw(&mut self, c: &mut Cv) {
        let Some(b) = self.film.shown() else { return };
        let (all, size) = (Rect::new(0., 0., b.w as f32, b.h as f32), self.crop.unwrap_or(IRect::new(0, 0, self.w, self.h)));
        let (kx, ky) = (b.w as f32 / self.w.max(1) as f32, b.h as f32 / self.h.max(1) as f32);
        let src = self.crop.map_or(all, |r| Rect::new(r.l as f32 * kx, r.t as f32 * ky, r.r as f32 * kx, r.b as f32 * ky));
        let to = Rect::new(0., 0., size.w() as f32, size.h() as f32);
        let p = Rc::new(Paint { flags: F_FILTER, color: (self.alpha as u32) << 24, filter: self.filter.clone(), ..Default::default() });
        c.emit(Op::Save);
        if self.mirror { c.emit(Op::Translate(to.r, 0.)); c.emit(Op::Scale(-1., 1.)); }
        if self.over.0.borrow().is_empty() { c.emit(Op::Image(b, src, to, Some(p))); } else {
            // the app's own drawing belongs to the frame
            c.emit(Op::Layer(Some(to), 255, Some(p)));
            c.emit(Op::Image(b, src, to, None));
            c.emit(Op::Custom(Rc::new(self.over.clone())));
            c.emit(Op::Restore);
        }
        c.emit(Op::Restore);
    }
}
/// A Movie: the frames, how long the one that is shown lasts, and where it is
struct Reel { film: Film, end: i64, at: i64 }
/// A picture of which only parts are wanted
struct Whole { d: std::sync::Arc<Vec<u8>>, w: i32, h: i32 }
/// For each part the whole picture has to be decoded, and the parts come in a row: the last one is kept until nobody has wanted a part of it for a while.
pub struct Look { of: i64, sample: i32, b: Rc<Bmp>, at: u64 }
const KEEP: usize = 48 << 20;
const WHILE: u64 = 2_000_000_000;
/// Returns how soon it wants to look again.
pub fn rest(vm: &mut Vm, now: u64) -> u64 { match &vm.ext.fw.look { Some(l) if now < l.at + WHILE => l.at + WHILE - now, Some(_) => { vm.ext.fw.look = None; u64::MAX } None => u64::MAX } }
fn whole(vm: &mut Vm, d: Vec<u8>, class: &'static str) -> NRes {
    let Some(i) = crate::gfx::image::info(&d).filter(|i| i.mime != "image/gif") else { return err("Ljava/io/IOException;", "Image format not supported") };
    let h = crate::handle(Whole { d: d.into(), w: i.w, h: i.h });
    let c = vm.boot(class);
    mk(vm, c, "(J)V", &[h as u32, (h >> 32) as u32])
}
fn movie(vm: &mut Vm, d: Vec<u8>) -> NRes {
    let Some(film) = Film::new(d.into()) else { return Ok(0) };
    let h = crate::handle(Reel { film, end: 0, at: 0 });
    let c = vm.boot("Landroid/graphics/Movie;");
    mk(vm, c, "(J)V", &[h as u32, (h >> 32) as u32])
}
/// A bitmap that a parcel carries: the pixels themselves, for they do not leave this process
#[derive(Clone)]
struct Sent { b: Rc<Bmp>, density: i32 }

pub fn register(n: &mut Nats) {
    n.class("Landroid/graphics/Bitmap;");
    n.n("nativeCompress", |vm, a| {
        // bitmap, format (JPEG, PNG, WEBP, lossy, lossless), quality, stream, a small array
        let v = match crate::hands::back::<Option<Vec<u8>>>(vm)? { Some(v) => v, None => {
            let b = bmp(a.j(0));
            let (w, h, solid, kind, quality) = (b.w as usize, b.h as usize, b.opaque.get(), a.i(2), a.i(3));
            if b.fmt == Fmt::A8 || w == 0 || h == 0 || kind == 0 && (w > 65535 || h > 65535) { return Ok(0); }
            // whoever draws on it meanwhile does not change what is written
            let b = Sole::copy(b);
            crate::hands::ship(vm, (w * h) as i64 > LONG, move || {
                let d = b.px.borrow();
                let get = |x: usize, y: usize| b.get(&d, x as i32, y as i32);
                match kind { 0 => Some(crate::gfx::jpeg::encode(w, h, quality, &get)), 1 => Some(crate::gfx::image::encode_png(w, h, solid, &get)), _ => crate::gfx::image::encode_webp(w, h, solid, &get) }
            })?
        } };
        match v.flatten() { Some(v) => pour(vm, a.r(4), v), None => Ok(0) }
    });
    n.n("nativeWriteToParcel", |vm, a| {
        let b = bmp(a.j(0));
        // who can still change it keeps his own
        let b = if b.immutable.get() { b.clone() } else { Rc::new(convert(b, b.fmt)) };
        let p = vm.get_field(a.r(3), "mNativePtr") as i64;
        parcel_put(p, Rc::new(Sent { b, density: a.i(2) }));
        Ok(1)
    });
    n.n("nativeCreateFromParcel", |vm, a| {
        let p = vm.get_field(a.r(0), "mNativePtr") as i64;
        let Some(s) = parcel_get::<Sent>(p) else { return err("Ljava/lang/RuntimeException;", "Could not read bitmap from parcel blob.") };
        let free = !s.b.immutable.get();
        let b = if free { let c = convert(&s.b, s.b.fmt); number(vm, &c); Rc::new(c) } else { s.b };
        wrap_bitmap(vm, b, s.density, None, free)
    });
    n.n("nativeCopyAshmem", |vm, a| { let s = bmp(a.j(0)); let b = convert(s, s.fmt); number(vm, &b); new_bitmap(vm, b, -1, None, false) });
    n.n("nativeCopyAshmemConfig", |vm, a| { let b = convert(bmp(a.j(0)), fmt_of(a.i(2))); number(vm, &b); new_bitmap(vm, b, -1, None, false) });
    n.class("Landroid/graphics/YuvImage;");
    n.n("nativeCompressToJpeg", |vm, a| {
        // data, format, w, h, offsets, strides, quality, stream, a small array
        let (w, h) = (a.u(2) as usize, a.u(3) as usize);
        let g = |r: Ref, k: u32| vm.heap.r32(r, 8 + k * 4) as usize;
        let (o, s) = (g(a.r(4), 0), g(a.r(5), 0));
        let (oc, sc) = if a.i(1) == 17 { (g(a.r(4), 1), g(a.r(5), 1)) } else { (0, 0) };
        let d = &*vm.heap.bytes(a.r(0));
        let at = |k: usize| d.get(k).copied().unwrap_or(0) as f32;
        let nv21 = a.i(1) == 17;
        let v = crate::gfx::jpeg::encode(w, h, a.i(6), &|x, y| {
            let (l, u, v) = if nv21 { let c = oc + y / 2 * sc + x / 2 * 2; (at(o + y * s + x), at(c + 1), at(c)) } else { let c = o + y * s + x / 2 * 4; (at(c + x % 2 * 2), at(c + 1), at(c + 3)) };
            let (u, v) = (u - 128., v - 128.);
            let q = |v: f32| (v + 0.5).clamp(0., 255.) as u32;
            q(l + 1.402 * v) | q(l - 0.344136 * u - 0.714136 * v) << 8 | q(l + 1.772 * u) << 16 | 0xff00_0000
        });
        pour(vm, a.r(7), v)
    });

    // ---- parts of large pictures ----
    fn wh(h: i64) -> &'static mut Whole { unsafe { &mut *(h as usize as *mut Whole) } }
    fn part(vm: &mut Vm, a: A, reuse: bool) -> NRes {
        // decoder, x, y, w, h, options
        let s = wh(a.j(0));
        let (opts, mut sample, mut fmt, mut free) = (a.r(6), 1, Fmt::Rgba, false);
        if opts != 0 {
            sample = (vm.get_field(opts, "inSampleSize") as i32).max(1);
            free = vm.get_field(opts, "inMutable") != 0;
            let c = vm.get_field(opts, "inPreferredConfig") as Ref;
            if c != 0 { fmt = fmt_of(vm.get_field(c, "nativeInt") as i32); }
        }
        // (Java lets only one thread at a time come here with a decoder, and nobody ends it meanwhile)
        let now = vm.host.now();
        let made = match crate::hands::back::<Option<Sole>>(vm)? { Some(r) => Some(r), None => match &vm.ext.fw.look {
            Some(l) if l.of == a.j(0) && l.sample == sample => None,
            _ => { vm.ext.fw.look = None; let d = s.d.clone(); Some(crate::hands::ship(vm, s.w as i64 * s.h as i64 > LONG, move || crate::gfx::image::decode(&d, sample).map(Sole::new))?) }
        } };
        let b = match (made, &mut vm.ext.fw.look) {
            (Some(r), look) => { let Some(b) = r.flatten() else { return Ok(0) }; let b = Rc::new(b.own()); *look = if b.px.borrow().len() <= KEEP { Some(Look { of: a.j(0), sample, b: b.clone(), at: now }) } else { None }; b }
            (_, Some(l)) => { l.at = now; l.b.clone() }
            _ => return Ok(0),
        };
        let (w, h) = ((a.i(4) / sample).max(1), (a.i(5) / sample).max(1));
        if !crate::gfx::image::fits(w, h) { return Ok(0); }
        // what lies beside the picture stays empty
        let o = Bmp::new(w, h, Fmt::Rgba);
        let (x0, y0) = (a.i(2) / sample, a.i(3) / sample);
        let r = IRect::new(x0, y0, x0 + w, y0 + h).sect(&IRect::new(0, 0, b.w, b.h));
        { let (s, mut d) = (b.px.borrow(), o.px.borrow_mut()); for y in r.t..r.b { let (f, t, n) = (((y * b.w + r.l) * 4) as usize, (((y - y0) * w + r.l - x0) * 4) as usize, (r.w().max(0) * 4) as usize); d[t..t + n].copy_from_slice(&s[f..f + n]); } }
        let label = match crate::gfx::space::of(&wh(a.j(0)).d) { Some(s) => super::decoder::number_of(vm, &s), None => 0 };
        o.space.set(label);
        o.opaque.set(b.opaque.get() && r == IRect::new(x0, y0, x0 + w, y0 + h));
        let o = if fmt == Fmt::A8 || fmt == Fmt::Rgb565 && o.opaque.get() { convert(&o, fmt) } else { o };
        number(vm, &o);
        if opts != 0 {
            let i = crate::gfx::image::info(&s.d).map_or("", |i| i.mime);
            let m = vm.str_new(i);
            for (k, v) in [("outWidth", w as u32), ("outHeight", h as u32), ("outMimeType", m)] { vm.set_field(opts, k, v as u64); }
        }
        let old = if reuse && opts != 0 { vm.get_field(opts, "inBitmap") as Ref } else { 0 };
        if old != 0 { return into_old(vm, old, o); }
        new_bitmap(vm, o, -1, None, free)
    }
    n.class("Landroid/graphics/BitmapRegionDecoder;");
    const PART: &str = "Landroid/graphics/BitmapRegionDecoder;";
    n.n("nativeNewInstance([BIIZ)Landroid/graphics/BitmapRegionDecoder;", |vm, a| { let v = vm.cut(a.r(0), a.u(1), a.u(2))?.to_vec(); whole(vm, v, PART) });
    n.n("nativeNewInstance(Ljava/io/FileDescriptor;Z)Landroid/graphics/BitmapRegionDecoder;", |vm, a| { let v = file(vm, a.r(0))?; whole(vm, v, PART) });
    n.n("nativeNewInstance(Ljava/io/InputStream;[BZ)Landroid/graphics/BitmapRegionDecoder;", |vm, a| slurp(vm, a.r(0), a.r(1), &[], 0, |vm, d, _, _| whole(vm, d, PART)));
    n.n("nativeNewInstance(JZ)Landroid/graphics/BitmapRegionDecoder;", |vm, a| { let v = asset(a.j(0)); whole(vm, v, PART) });
    n.n("nativeDecodeRegion", |vm, a| part(vm, a, true));
    n.n("nativeGetWidth", |_, a| Ok(wh(a.j(0)).w as u64));
    n.n("nativeGetHeight", |_, a| Ok(wh(a.j(0)).h as u64));
    n.n("nativeClean", |vm, a| { if vm.ext.fw.look.as_ref().is_some_and(|l| l.of == a.j(0)) { vm.ext.fw.look = None; } crate::free::<Whole>(a.j(0)); Ok(0) });

    // ---- pictures that move ----
    n.class("Landroid/graphics/drawable/AnimatedImageDrawable;");
    fn mv(h: i64) -> &'static mut Moving { unsafe { &mut *(h as usize as *mut Moving) } }
    n.n("nCreate", |vm, a| {
        // ImageDecoder (native), ImageDecoder (if it has something to draw over the frames), w, h, colorSpace, extended, crop
        if let Some(e) = super::decoder::failed(vm, a.j(0)) { return super::decoder::broken(vm, 1, "Failed to read the picture", e, 0); }
        let Some(film) = Film::new(super::decoder::taken(a.j(0)).into()) else { return err("Ljava/io/IOException;", "could not decode the picture") };
        let (w, h) = (a.i(3), a.i(4));
        let crop = if a.r(8) != 0 { Some(recti(vm, a.r(8))) } else { None };
        let again = film.again;
        let m = crate::handle(Moving { film, w, h, crop, over: Over::default(), alpha: 255, filter: None, mirror: false, run: false, fresh: false, again, left: again, now: 0, seen: 0, next: 0 });
        if a.r(2) == 0 { return Ok(m); }
        let size = mv(m as i64).crop.unwrap_or(IRect::new(0, 0, w, h));
        // what the app draws is recorded once
        let mut c = Cv::recorder(size.w(), size.h());
        c.heir = Some(mv(m as i64).over.0.clone());
        post_process(vm, a.r(2), crate::handle(c), &[m as u32, (m >> 32) as u32], |_, st, r| {
            let m = st[0] as u64 | (st[1] as u64) << 32;
            if r.is_err() { unsafe { drop(Box::from_raw(mv(m as i64))) } }
            Ok(m)
        })
    });
    n.n("nGetNativeFinalizer", |_, _| Ok(crate::finalizer::<Moving>()));
    n.n("nNativeByteSize", |_, a| Ok(mv(a.j(0)).film.bytes() as u64));
    n.n("nDraw", |vm, a| { let t = (vm.host.now() / 1_000_000) as i64; let m = mv(a.j(0)); let next = m.on(t); m.draw(cv(a.j(2))); Ok(next as u64) });
    n.n("nSetAlpha", |_, a| { mv(a.j(0)).alpha = a.i(2).clamp(0, 255) as u8; Ok(0) });
    n.n("nGetAlpha", |_, a| Ok(mv(a.j(0)).alpha as u64));
    n.n("nSetColorFilter", |_, a| { mv(a.j(0)).filter = flt(a.j(2)); Ok(0) });
    n.n("nSetMirrored", |_, a| { mv(a.j(0)).mirror = a.z(2); Ok(0) });
    n.n("nIsRunning", |_, a| Ok(mv(a.j(0)).run as u64));
    n.n("nStart", |_, a| { let m = mv(a.j(0)); let new = !m.run; if new { m.run = true; m.fresh = true; } Ok(new as u64) });
    n.n("nStop", |_, a| Ok(std::mem::replace(&mut mv(a.j(0)).run, false) as u64));
    n.n("nGetRepeatCount", |_, a| Ok(mv(a.j(0)).again as u32 as u64));
    n.n("nSetRepeatCount", |_, a| { let m = mv(a.j(0)); m.again = a.i(2); m.left = a.i(2); Ok(0) });
    // the end is told by the answer of nDraw
    n.n("nSetOnAnimationEndListener", |_, _| Ok(0));

    n.class("Landroid/graphics/Movie;");
    fn re(vm: &Vm, r: Ref) -> &'static mut Reel { unsafe { &mut *(vm.get_field(r, "mNativeMovie") as usize as *mut Reel) } }
    n.n("decodeByteArray", |vm, a| { let v = vm.cut(a.r(0), a.u(1), a.u(2))?.to_vec(); movie(vm, v) });
    n.n("nativeDecodeAsset", |vm, a| { let v = asset(a.j(0)); movie(vm, v) });
    n.n("nativeDecodeStream", |vm, a| slurp(vm, a.r(0), 0, &[], 0, |vm, d, _, _| movie(vm, d)));
    n.n("nativeDestructor", |_, a| { if a.j(0) != 0 { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Reel)) } } Ok(0) });
    n.n("width", |vm, a| Ok(re(vm, a.r(0)).film.w as u64));
    n.n("height", |vm, a| Ok(re(vm, a.r(0)).film.h as u64));
    n.n("duration", |vm, a| Ok(re(vm, a.r(0)).film.long as u64));
    n.n("isOpaque", |vm, a| Ok(re(vm, a.r(0)).film.shown().is_some_and(|b| b.opaque.get()) as u64));
    n.n("setTime", |vm, a| {
        let m = re(vm, a.r(0));
        let t = (a.i(1).max(0) as i64).min(m.film.long as i64);
        if t < m.at || m.end == 0 { m.film.rewind(); m.end = 0; }
        m.at = t;
        let mut new = false;
        while m.end <= t { match m.film.next() { Some(ms) => { m.end += ms as i64; new = true; } None => break } }
        Ok(new as u64)
    });
    n.n("nDraw", |vm, a| { let m = re(vm, a.r(0)); if let Some(b) = m.film.shown() { let (x, y, w, h) = (a.f(3), a.f(4), b.w as f32, b.h as f32); let p = if a.j(5) == 0 { None } else { Some(snap(a.j(5))) }; cv(a.j(1)).emit(Op::Image(b, Rect::new(0., 0., w, h), Rect::new(x, y, x + w, y + h), p)); } Ok(0) });
}
/// Let an app draw over a picture (ImageDecoder.setPostProcessor): `cvh` is the canvas, which goes with its Java object. Then `then` with `st`.
pub fn post_process(vm: &mut Vm, decoder: Ref, cvh: u64, st: &[u32], then: fn(&mut Vm, &[u32], Result<u64, Ref>) -> NRes) -> NRes {
    fn call(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
        // st: decoder, canvas, whose turn it is then (lo, hi), and what that wants to know
        if let Err(e) = r { return Err(Trap::Throw(e)); }
        let c = vm.boot("Landroid/graphics/ImageDecoder;");
        let m = vm.method(c, "postProcessAndRelease", "(Landroid/graphics/Canvas;)I");
        Err(Trap::call(m, &[st[0], st[1]]).then(done, &st[1..], 1).catching())
    }
    fn done(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
        let f: fn(&mut Vm, &[u32], Result<u64, Ref>) -> NRes = unsafe { std::mem::transmute((st[1] as u64 | (st[2] as u64) << 32) as usize) };
        let bad = r.err();
        let v = f(vm, &st[3..], r);
        match bad { Some(e) => Err(Trap::Throw(e)), None => v }
    }
    let c = vm.boot("Landroid/graphics/Canvas;");
    let t = vm.t();
    vm.ensure_init(t, c)?;
    let o = vm.heap.new_obj(c);
    let m = vm.method(c, "<init>", "(J)V");
    let f = then as usize as u64;
    let mut s = vec![decoder, o, f as u32, (f >> 32) as u32];
    s.extend(st);
    Err(Trap::call(m, &[o, cvh as u32, (cvh >> 32) as u32]).then(call, &s, 0b11))
}
