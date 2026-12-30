// Some texts follow Android (Apache-2.0), see NOTICE
//! android.graphics.ImageDecoder, and what Java is told about the colours of pictures (ColorSpace)
use super::graphics::*;
use super::os::mk;
use super::*;
use crate::gfx::geom::IRect;
use crate::gfx::image::{self, End, Info, Sole, LONG};
use crate::gfx::paint::{Bmp, Fmt};
use crate::gfx::space::{self, Space};
use crate::natives::lang::err;
use std::sync::Arc;

struct Dec { d: Arc<Vec<u8>>, i: Info, /* how the photo was held */ held: u8, /* what the stream has thrown */ thrown: u32 }
fn dc(h: i64) -> &'static mut Dec { unsafe { &mut *(h as usize as *mut Dec) } }
/// The bytes of a picture, for somebody who goes on with them
pub fn taken(h: i64) -> Vec<u8> { let d = std::mem::take(&mut dc(h).d); Arc::try_unwrap(d).unwrap_or_else(|d| d.to_vec()) }
/// What the stream has thrown before its end, if that matters: the first frame of a picture that moves is not there
pub fn failed(vm: &mut Vm, h: i64) -> Option<Ref> { let d = dc(h); if d.thrown != 0 && image::end(&d.d) != End::Whole { Some(vm.globals[d.thrown as usize]) } else { None } }
const EXCEPTION: u32 = 1; const SHORT: u32 = 2; const BAD: u32 = 3;
/// Throw an ImageDecoder.DecodeException
pub fn broken(vm: &mut Vm, kind: u32, text: &str, cause: Ref, source: Ref) -> NRes {
    let c = vm.boot("Landroid/graphics/ImageDecoder$DecodeException;");
    let m = vm.str_new(text);
    match mk(vm, c, "(ILjava/lang/String;Ljava/lang/Throwable;Landroid/graphics/ImageDecoder$Source;)V", &[kind, m, cause, source]) {
        Err(Trap::Call(c)) => { let st = c.st.clone(); Err(Trap::Call(c).then(|_, st, _| Err(Trap::Throw(st[0])), &st, 1)) }
        r => r,
    }
}
fn decoder(vm: &mut Vm, d: Vec<u8>, source: Ref, thrown: Ref) -> NRes {
    let Some(mut i) = image::info(&d) else { return broken(vm, if thrown != 0 { EXCEPTION } else { BAD }, if thrown != 0 { "Failed to create image decoder with message 'could not read'" } else { "Failed to create image decoder with message 'unimplemented'" }, thrown, source) };
    let (held, moves) = (image::held(&d), crate::gfx::film::moves(&d));
    if held >= 5 { std::mem::swap(&mut i.w, &mut i.h); }
    let (w, h, np) = (i.w, i.h, i.npatch.is_some());
    let thrown = if thrown != 0 { vm.global(thrown) } else { 0 };
    let hd = crate::handle(Dec { d: d.into(), i, held, thrown });
    let c = vm.boot("Landroid/graphics/ImageDecoder;");
    mk(vm, c, "(JIIZZ)V", &[hd as u32, (hd >> 32) as u32, w as u32, h as u32, moves as u32, np as u32])
}

/// The number that a bitmap has for a colour space
pub fn number_of(vm: &mut Vm, s: &Space) -> u8 {
    if let Some(n) = s.name() { return n; }
    let l = &mut vm.ext.fw.spaces;
    let k = l.iter().position(|x| x == s).unwrap_or_else(|| { if l.len() < 150 { l.push(s.clone()); } l.len() - 1 });
    100 + k as u8
}
/// android.graphics.ColorSpace for such a number
pub fn colours(vm: &mut Vm, id: u8, deep: bool) -> NRes {
    if id >= 100 {
        let Some(s) = vm.ext.fw.spaces.get(id as usize - 100).cloned() else { return Ok(0) };
        let c = vm.boot("Landroid/graphics/ColorSpace$Rgb$TransferParameters;");
        let [g, a, b, c1, d, e, f] = s.t;
        let args: Vec<u32> = [a, b, c1, d, e, f, g].iter().flat_map(|v| { let b = (*v as f64).to_bits(); [b as u32, (b >> 32) as u32] }).collect();
        let r = mk(vm, c, "(DDDDDDD)V", &args);
        fn second(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
            // numbers that Java does not take: as if there was nothing
            if r.is_err() { return Ok(0); }
            let m: Vec<f32> = st[1..].iter().map(|v| f32::from_bits(*v)).collect();
            let a = vm.heap.new_arr(vm.k.f_arr, 9);
            for k in 0..9 { vm.heap.w32(a, 8 + k * 4, m[(k % 3 * 3 + k / 3) as usize].to_bits()); }
            let n = vm.str_new("Unknown");
            let c = vm.boot("Landroid/graphics/ColorSpace$Rgb;");
            mk(vm, c, "(Ljava/lang/String;[FLandroid/graphics/ColorSpace$Rgb$TransferParameters;)V", &[n, a, st[0]])
        }
        return match r { Err(Trap::Call(c)) => { let mut st = c.st.clone(); st.extend(s.m.map(|v| v.to_bits())); Err(Trap::Call(c).then(second, &st, 1).catching()) } r => r };
    }
    named(vm, match (id, deep) { (space::SRGB, true) => space::EXTENDED, (space::LINEAR, true) => space::LINEAR_EXTENDED, _ => id })
}
pub fn named(vm: &mut Vm, id: u8) -> NRes {
    let c = vm.boot("Landroid/graphics/ColorSpace;");
    let t = vm.t();
    vm.ensure_init(t, c)?;
    let f = vm.static_by_name(c, "sNamedColorSpaces");
    let l = vm.static_get(f) as Ref;
    Ok(if l != 0 && (id as u32) < vm.heap.len(l) { vm.heap.r32(l, 8 + id as u32 * 4) as u64 } else { 0 })
}

pub fn register(n: &mut Nats) {
    n.class("Landroid/graphics/ImageDecoder;");
    n.n("nCreate(JZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;", |vm, a| { let s = unsafe { &mut *(a.j(0) as usize as *mut super::assets::Asset) }; s.pos = 0; let mut v = vec![0; s.size as usize]; s.read(&mut v); decoder(vm, v, a.r(3), 0) });
    n.n("nCreate([BIIZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;", |vm, a| { let v = vm.cut(a.r(0), a.u(1), a.u(2))?.to_vec(); decoder(vm, v, a.r(4), 0) });
    n.n("nCreate(Ljava/nio/ByteBuffer;IIZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;", |vm, a| { let p = super::buf_at(vm, a.r(0)); let v = unsafe { std::slice::from_raw_parts(p, (a.i(2) - a.i(1)).max(0) as usize) }.to_vec(); decoder(vm, v, a.r(4), 0) });
    n.n("nCreate(Ljava/io/FileDescriptor;ZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;", |vm, a| { let v = super::pict::file(vm, a.r(0))?; decoder(vm, v, a.r(2), 0) });
    n.n("nCreate(Ljava/io/InputStream;[BZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;", |vm, a| super::pict::slurp(vm, a.r(0), a.r(1), &[a.r(3)], 1, |vm, d, st, e| decoder(vm, d, st[0], e)));
    n.n("nClose", |vm, a| { let g = dc(a.j(0)).thrown; if g != 0 { vm.drop_global(g); } crate::free::<Dec>(a.j(0)); Ok(0) });
    n.n("nGetMimeType", |vm, a| { let m = dc(a.j(0)).i.mime; Ok(vm.str_new(m) as u64) });
    n.n("nGetColorSpace", |vm, a| { let d = dc(a.j(0)); let id = match space::of(&d.d) { Some(s) => number_of(vm, &s), None => space::SRGB }; colours(vm, id, d.i.deep) });
    n.n("nGetPadding", |vm, a| {
        let r = match &dc(a.j(0)).i.npatch { Some(n) => { let v = np_device(n); let g = |o: usize| i32::from_le_bytes(v[o..o + 4].try_into().unwrap()); IRect::new(g(12), g(20), g(16), g(24)) } None => IRect::new(-1, -1, -1, -1) };
        if a.r(2) != 0 { set_recti(vm, a.r(2), &r); }
        Ok(0)
    });
    n.n("nGetSampledSize", |vm, a| { let d = dc(a.j(0)); let s = a.i(2).max(1); let c = vm.boot("Landroid/util/Size;"); mk(vm, c, "(II)V", &[(d.i.w / s).max(1) as u32, (d.i.h / s).max(1) as u32]) });
    n.n("nDecodeBitmap", |vm, a| {
        // ptr, decoder, doPostProcess, w, h, crop, mutable, allocator, unpremul, conserve, asAlpha, colorSpace, extended
        type Made = (Option<Vec<u8>>, Option<Sole>, End);
        let d = dc(a.j(0));
        let (w, h, post, free, plain) = (a.i(4), a.i(5), a.z(3), a.z(7), a.z(9));
        let mask = a.z(11) && d.i.gray;
        let r = match crate::hands::back::<Made>(vm)? { Some(r) => r, None => {
            if plain && d.i.alpha && (w, h) != (d.i.w, d.i.h) && !(1..=d.i.w.max(d.i.h)).any(|s| ((d.i.w / s).max(1), (d.i.h / s).max(1)) == (w, h)) && !(d.i.mime == "image/webp" && w <= d.i.w && h <= d.i.h) { return err("Ljava/lang/IllegalStateException;", "Cannot scale unpremultiplied pixels!"); }
            if !image::fits(w, h) { return err("Ljava/lang/OutOfMemoryError;", format!("OOM allocating Bitmap with dimensions {w} x {h}")); }
            let s = (d.i.w / w.max(1)).min(d.i.h / h.max(1)).max(1);
            let (crop, np) = (if a.r(6) != 0 { Some(recti(vm, a.r(6))) } else { None }, d.i.npatch.as_ref().filter(|_| !post).map(|n| np_device(n)));
            let thin = !mask && a.z(10);
            let deep = !mask && !thin && (a.z(14) || d.i.deep);
            let small = vm.ext.fw.bmp565 && !mask && !free && !post && matches!(a.i(8), 0 | 3);
            let (held, d_mime, long, thin, d) = (d.held, d.i.mime, d.i.w as i64 * d.i.h as i64 > LONG, thin && !d.i.alpha && !post, d.d.clone());
            let (tight, quick) = (vm.full, image::quick(&d, d_mime));
            let again = (long || crate::gfx::paint::EAGER.load(std::sync::atomic::Ordering::Relaxed)) && !free && !post && !thin && !mask && crop.is_none() && quick;
            crate::hands::ship(vm, long, move || -> Made {
                let end = image::end(&d);
                let b = match image::decode_as(&d, s, deep) {
                    Some(b) => image::upright(b, held),
                    // there was a header, and then nothing that can be shown
                    None if end != End::Whole && image::fits(w, h) => Bmp::new(w, h, Fmt::Rgba),
                    None => return (None, None, End::Bad),
                };
                let mut b = if b.w != w || b.h != h { resize(Rc::new(b), w, h) } else { b };
                if let Some(c) = crop { b = part(&b, c); }
                if thin { b = convert(&b, Fmt::Rgb565); } else if mask { b = gray(&b); }
                // solid, nobody can look at its pixels, and there is something to be won: packed closer, as those of BitmapFactory are
                if small && b.fmt == Fmt::Rgba && b.opaque.get() && np.is_none() && b.w as i64 * b.h as i64 > 128 * 128 { b = convert(&b, Fmt::Rgb565); b.lean.set(true); }
                if tight { b.soon(); }
                if again && end == End::Whole {
                    let to = b.fmt;
                    b.px.from(d.to_vec(), Box::new(move |d| {
                        let b = image::upright(image::decode_as(d, s, deep)?, held);
                        let b = if b.w != w || b.h != h { resize(Rc::new(b), w, h) } else { b };
                        Some(if to == Fmt::Rgb565 { convert(&b, to) } else { b })
                    }));
                }
                (np, Some(Sole::new(b)), end)
            })?
        } };
        let Some((np, Some(b), end)) = r else { let s = vm.get_field(a.r(2), "mSource") as Ref; return broken(vm, BAD, "", 0, s) };
        if end == End::Nothing { let (s, e) = (vm.get_field(a.r(2), "mSource") as Ref, if d.thrown != 0 { vm.globals[d.thrown as usize] } else { 0 }); return broken(vm, if e != 0 { EXCEPTION } else { SHORT }, "", e, s); }
        let b = b.own();
        number(vm, &b);
        // the colours that the app has asked for (setTargetColorSpace), else those of the file
        let label = if a.j(12) != 0 { space_at(vm, a.j(12)) } else { space::of(&d.d).map_or(0, |s| number_of(vm, &s)) };
        if b.fmt != Fmt::A8 { b.space.set(label); }
        // what is there of a picture that is not whole is for those who have said so (OnPartialImageListener); else this throws
        struct Then { b: Rc<Bmp>, np: Option<Vec<u8>>, edges: Option<Vec<u8>>, post: bool, free: bool, plain: bool, hard: bool }
        let hard = !free && !mask && matches!(a.i(8), 0 | 3);
        let t = crate::handle(Then { b: Rc::new(b), np, edges: d.i.edges.clone(), post, free, plain, hard });
        fn finish(vm: &mut Vm, t: Then) -> NRes { if t.plain { straight(&t.b); } t.b.hard.set(t.hard); with_edges(vm, t.b, -1, t.np, t.edges, 1., t.free) }
        fn draw(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
            // st: the decoder, and Then
            let p = (st[1] as u64 | (st[2] as u64) << 32) as usize as *mut Then;
            if let Err(e) = r { unsafe { drop(Box::from_raw(p)) } return Err(Trap::Throw(e)); }
            if unsafe { !(*p).post } { return finish(vm, unsafe { *Box::from_raw(p) }); }
            // the app draws over it, and says whether it can be seen through afterwards
            let c = crate::handle(Cv::on(Some(unsafe { (*p).b.clone() })));
            super::pict::post_process(vm, st[0], c, &[st[1], st[2]], |vm, st, r| {
                let t = unsafe { *Box::from_raw((st[0] as u64 | (st[1] as u64) << 32) as usize as *mut Then) };
                // PixelFormat: 0 as it was, -1 solid, -3 not
                match r {
                    Ok(v) => { match v as i32 { 0 => {} -1 => t.b.opaque.set(true), -3 => t.b.opaque.set(false), v => return err("Ljava/lang/IllegalArgumentException;", format!("Invalid return from PostProcessor: {v}")) } finish(vm, t) }
                    Err(_) => Ok(0),
                }
            })
        }
        let st = [a.r(2), t as u32, (t >> 32) as u32];
        if end == End::Whole { return draw(vm, &st, Ok(0)); }
        let cause = if d.thrown != 0 { vm.globals[d.thrown as usize] } else { 0 };
        let c = vm.boot("Landroid/graphics/ImageDecoder;");
        let m = vm.method(c, "onPartialImage", "(ILjava/lang/Throwable;)V");
        Err(Trap::call(m, &[a.r(2), if cause != 0 { EXCEPTION } else if end == End::Bad { BAD } else { SHORT }, cause]).then(draw, &st, 1).catching())
    });
    n.class("Landroid/graphics/ColorSpace$Rgb;");
    n.n("nativeCreate", |vm, a| {
        // a, b, c, d, e, f, g, and the matrix to XYZ, column by column
        let m = |k: usize| f32::from_bits(vm.heap.r32(a.r(7), 8 + (k % 3 * 3 + k / 3) as u32 * 4));
        Ok(crate::handle(Space { m: std::array::from_fn(m), t: [a.f(6), a.f(0), a.f(1), a.f(2), a.f(3), a.f(4), a.f(5)] }))
    });
    n.n("nativeGetNativeFinalizer", |_, _| Ok(crate::finalizer::<Space>()));
}
pub fn space_of(vm: &Vm, id: u8) -> Space { if id >= 100 { vm.ext.fw.spaces.get(id as usize - 100).cloned().unwrap_or(Space::of(0)) } else { Space::of(id) } }
/// The number for the native side of a ColorSpace.Rgb; 0 is none
pub fn space_at(vm: &mut Vm, h: i64) -> u8 { if h == 0 { space::SRGB } else { let s = unsafe { &*(h as usize as *const Space) }.clone(); number_of(vm, &s) } }
fn part(b: &Bmp, c: IRect) -> Bmp {
    let o = Bmp::new(c.w(), c.h(), b.fmt);
    o.opaque.set(b.opaque.get());
    let r = c.sect(&IRect::new(0, 0, b.w, b.h));
    { let (s, mut d, n) = (b.px.borrow(), o.px.borrow_mut(), b.fmt.bpp()); for y in r.t..r.b { let (f, t, l) = ((y as usize * b.w as usize + r.l as usize) * n, ((y - c.t) as usize * o.w as usize + (r.l - c.l) as usize) * n, r.w().max(0) as usize * n); d[t..t + l].copy_from_slice(&s[f..f + l]); } }
    o
}
/// A grey picture as a mask: how bright it is, is how much is there
pub fn gray(b: &Bmp) -> Bmp { let o = Bmp::new(b.w, b.h, Fmt::A8); { let (s, mut d) = (b.px.borrow(), o.px.borrow_mut()); for y in 0..b.h { for x in 0..b.w { let p = b.get(&s, x, y); o.set(&mut d, x, y, (p >> 8 & 255) << 24); } } } o }
