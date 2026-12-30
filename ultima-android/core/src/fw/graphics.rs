// Some texts follow Android (Apache-2.0), see NOTICE
//! android.graphics natives bound to our own renderer.
use crate::gfx::canvas::*;
use crate::gfx::geom::*;
use crate::gfx::paint::*;
use crate::gfx::space;
use crate::heap::*;
use crate::natives::lang::err;
use crate::vm::*;
use std::cell::RefCell;
use std::rc::Rc;

pub struct PObj { pub p: Paint, snap: Option<Rc<Paint>> }
pub fn pt(h: i64) -> &'static mut PObj { unsafe { &mut *(h as usize as *mut PObj) } }
pub fn snap(h: i64) -> Rc<Paint> { let o = pt(h); if o.snap.is_none() { o.snap = Some(Rc::new(o.p.clone())); } o.snap.clone().unwrap() }
fn osnap(h: i64) -> Option<Rc<Paint>> { if h == 0 { None } else { Some(snap(h)) } }
pub fn setp(h: i64) -> &'static mut Paint { let o = pt(h); o.snap = None; &mut o.p }
pub fn mx(h: i64) -> &'static mut Matrix { unsafe { &mut *(h as usize as *mut Matrix) } }
fn omx(h: i64) -> Matrix { if h == 0 { Matrix::ID } else { *mx(h) } }
pub fn path(h: i64) -> &'static mut Path { unsafe { &mut *(h as usize as *mut Path) } }
pub fn bmp(h: i64) -> &'static Rc<Bmp> { unsafe { &*(h as usize as *const Rc<Bmp>) } }
pub fn node(h: i64) -> &'static Rc<RefCell<Node>> { unsafe { &*(h as usize as *const Rc<RefCell<Node>>) } }
fn shd(h: i64) -> Option<Rc<Shader>> { crate::part(h) }
pub fn flt(h: i64) -> Option<Rc<Filter>> { crate::part(h) }
pub fn cv(h: i64) -> &'static mut Cv { unsafe { &mut *(h as usize as *mut Cv) } }
pub fn color_long(c: i64) -> u32 {
    if c & 0x3f == 0 { return (c >> 32) as u32; }
    let [r, g, b, a] = space::long(c).map(|v| (v.clamp(0., 1.) * 255. + 0.5) as u32);
    a << 24 | r << 16 | g << 8 | b
}
fn far(vm: &Vm, r: Ref) -> Vec<f32> { (0..vm.heap.len(r)).map(|i| f32::from_bits(vm.heap.r32(r, 8 + i * 4))).collect() }
fn fset(vm: &Vm, r: Ref, i: u32, v: f32) { vm.heap.w32(r, 8 + i * 4, v.to_bits()) }
fn rectf(vm: &Vm, r: Ref) -> Rect { let g = |n: &str| f32::from_bits(vm.get_field(r, n) as u32); Rect::new(g("left"), g("top"), g("right"), g("bottom")) }
pub fn set_rectf(vm: &mut Vm, o: Ref, r: &Rect) { for (n, v) in [("left", r.l), ("top", r.t), ("right", r.r), ("bottom", r.b)] { vm.set_field(o, n, v.to_bits() as u64); } }
pub fn recti(vm: &Vm, r: Ref) -> IRect { let g = |n: &str| vm.get_field(r, n) as u32 as i32; IRect::new(g("left"), g("top"), g("right"), g("bottom")) }
pub fn set_recti(vm: &mut Vm, o: Ref, r: &IRect) { for (n, v) in [("left", r.l), ("top", r.t), ("right", r.r), ("bottom", r.b)] { vm.set_field(o, n, v as u32 as u64); } }

/// A canvas either records or draws into a bitmap.
pub struct Cv { pub rec: Option<Vec<Op>>, /* who wants what was recorded when it goes */ pub heir: Option<Rc<RefCell<Vec<Op>>>>, ren: Option<Ren>, bmp: Option<Rc<Bmp>>, pub w: i32, pub h: i32, st: Vec<(Matrix, IRect)>, /* places whose edges fade: from which state on */ fades: Vec<(usize, Rect)>, /* flags that paints lose and get (PaintFlagsDrawFilter) */ flags: (u32, u32) }
impl Cv {
    pub fn recorder(w: i32, h: i32) -> Cv { Cv { rec: Some(vec![]), heir: None, ren: None, bmp: None, w, h, st: vec![(Matrix::ID, IRect::new(0, 0, w, h))], fades: vec![], flags: (0, 0) } }
    pub fn on(b: Option<Rc<Bmp>>) -> Cv { let mut c = Cv { rec: None, heir: None, ren: None, bmp: None, w: 0, h: 0, st: vec![(Matrix::ID, IRect::default())], fades: vec![], flags: (0, 0) }; c.set(b); c }
    pub fn set(&mut self, b: Option<Rc<Bmp>>) {
        match b {
            Some(b) => { self.w = b.w; self.h = b.h; let t = Target { p: b.px.borrow_mut().as_mut_ptr(), w: b.w, h: b.h, stride: b.stride(), fmt: b.fmt }; self.ren = Some(Ren::new(t, IRect::new(0, 0, b.w, b.h))); self.bmp = Some(b); }
            None => { self.w = 0; self.h = 0; self.ren = None; self.bmp = None; }
        }
        self.st = vec![(Matrix::ID, IRect::new(0, 0, self.w, self.h))];
    }
    pub fn raw(t: Target, clip: IRect) -> Cv { let (w, h) = (t.w, t.h); Cv { rec: None, heir: None, ren: Some(Ren::new(t, clip)), bmp: None, w, h, st: vec![(Matrix::ID, clip)], fades: vec![], flags: (0, 0) } }
    pub fn m(&mut self) -> &mut (Matrix, IRect) { self.st.last_mut().unwrap() }
    /// The same with a paint whose flags the filter of the canvas has changed
    fn filtered(&self, mut o: Op) -> Op {
        let (less, more) = self.flags;
        let f = |p: &mut Rc<Paint>| { let n = p.flags & !less | more; if n != p.flags { let mut q = (**p).clone(); q.flags = n; *p = Rc::new(q); } };
        match &mut o {
            Op::Paint(p) | Op::Rect(_, p) | Op::RRect(.., p) | Op::Oval(_, p) | Op::Path(_, p) | Op::Line(_, p) | Op::Lines(_, p) | Op::Points(_, p) | Op::Text(.., p) => f(p),
            Op::Image(.., p) | Op::ImageM(.., p) => f(p.get_or_insert_with(|| Rc::new(Paint { flags: 0, ..Default::default() }))),
            _ => {}
        }
        o
    }
    pub fn emit(&mut self, o: Op) {
        let o = if self.flags == (0, 0) { o } else { self.filtered(o) };
        match &o {
            Op::Save | Op::Layer(..) => { let s = *self.st.last().unwrap(); self.st.push(s); }
            Op::Restore => { if self.st.len() > 1 { self.st.pop(); } else { return; } }
            Op::Concat(m) => { let s = self.m(); s.0 = s.0.mul(m); }
            Op::SetMatrix(m) => self.m().0 = **m,
            Op::Translate(x, y) => { let s = self.m(); s.0 = s.0.mul(&Matrix::translate(*x, *y)); }
            Op::Scale(x, y) => { let s = self.m(); s.0 = s.0.mul(&Matrix::scale(*x, *y)); }
            Op::ClipRect(r, k) => if *k != 0 { let s = self.m(); s.1 = s.1.sect(&IRect::of(&s.0.map_rect(r))); },
            Op::ClipPath(p, k) => if *k != 0 { let s = self.m(); s.1 = s.1.sect(&IRect::of(&s.0.map_rect(&p.bounds()))); },
            _ => {}
        }
        if let Some(r) = &mut self.rec { r.push(o); } else if let Some(r) = &mut self.ren { r.play(std::slice::from_ref(&o)); if let Some(b) = &self.bmp { b.dirty(); } }
    }
    fn restore_to(&mut self, n: usize) { while self.st.len() > n.max(1) { self.emit(Op::Restore); } }
    fn local_clip(&self) -> Option<IRect> { let s = self.st.last().unwrap(); if s.1.empty() { return None; } s.0.invert().map(|i| IRect::of(&i.map_rect(&s.1.f()))) }
}
impl Drop for Cv { fn drop(&mut self) { if let (Some(h), Some(r)) = (&self.heir, self.rec.take()) { *h.borrow_mut() = r; } } }
/// Pictures that nobody needs any more go only with a cycle of the collector, which does not know how large they are. It is asked for when many
/// have come since the last one: soon if that takes little of the time, in any case before they take much of the memory.
fn crowded(vm: &mut Vm) {
    let (p, now) = (PIXELS.load(std::sync::atomic::Ordering::Relaxed), vm.host.now());
    let h = &mut vm.heap;
    h.pixels.0 = h.pixels.0.min(p);
    h.pixels.1 = h.pixels.1.min(p);
    let more = p - h.pixels.0;
    // (games have as much memory as they want)
    let (most, some, few) = if vm.ext.fw.game { (96 << 20, 24 << 20, 12 << 20) } else { (24 << 20, 6 << 20, 3 << 20) };
    // (they are looked for as quickly as it goes already, and still there are more and more)
    let most = if h.steps.press { most / 2 } else { most };
    if more > most { h.pixels = (p, p); h.flood = h.want > 1 || h.hurries(); h.want = 2; h.gc_request = true; }
    // in steps nobody waits for it, so it may be a sixteenth of the time
    else if more > some && h.want == 0 && now - h.full_at > h.full_ns * 16 { h.pixels = (p, p); h.want = 1; h.gc_request = true; }
    // what was only needed for a moment is found by a small one
    else if p - h.pixels.1 > few { h.pixels.1 = p; h.gc_request = true; }
}
/// A big picture: in which picture of the screen it was drawn last, since when that is so, whether it has ever been, and whether it has gone to the packer since then
pub struct Seen { b: std::rc::Weak<Bmp>, used: u32, at: u64, shown: bool, away: bool }
/// From now on somebody looks whether it is drawn.
fn keep(vm: &mut Vm, b: &Rc<Bmp>) { if b.px.again() || b.px.len() >= 1 << 18 { let now = vm.host.now(); vm.ext.fw.photos.push(Seen { b: Rc::downgrade(b), used: b.px.used(), at: now, shown: false, away: false }); } }
/// So long a photo is left alone that is not drawn while others are, and at least so many pictures; then it is packed, whether somebody reads or not
const AWAY: (u64, u32) = (500_000_000, 10);
/// And so long until its pixels go, if there is a file to make them of again. That is short, because one that is only just beside the screen counts as seen
/// (`Walk::photos`), so none comes and goes with a finger that trembles
const UNSEEN: (u64, u32) = (80_000_000, 4);
/// One that has just been decoded, and that nobody has seen yet, is about to be
const NEW: (u64, u32) = (1_500_000_000, 30);
/// Photos that were not drawn for a while are packed or leave their pixels. What is on the screen stays as long as nothing moves.
pub fn leave(vm: &mut Vm, now: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    let (turn, eager) = (TURN.load(Relaxed), EAGER.load(Relaxed));
    vm.ext.fw.photos.retain_mut(|s| {
        let Some(b) = s.b.upgrade() else { return false };
        b.px.land();
        let old = |t: (u64, u32)| now > s.at + t.0 && turn.wrapping_sub(s.used) >= t.1;
        if eager { b.px.leave(); }
        else if b.px.used() != s.used { (s.used, s.at, s.shown, s.away) = (b.px.used(), now, true, false); }
        else if b.px.again() && old(if s.shown { UNSEEN } else { NEW }) && turn.wrapping_sub(b.px.covered()) >= UNSEEN.1 { b.px.leave(); }
        else if !s.away && old(AWAY) { b.away(); s.away = true; }
        true
    });
}
/// `l` are on the screen, or soon will be: they stay. `under` come when the page above them goes: they stay, too, but may be packed. Those of both that have no pixels get
/// them from helpers, so that the main thread need not wait for that.
pub fn near(vm: &mut Vm, l: Vec<Rc<Bmp>>, under: Vec<Rc<Bmp>>) {
    for b in &under { b.px.cover(); }
    for b in &l { b.px.stamp(); }
    for b in l.iter().chain(&under) { if let Some(f) = b.px.early() { if !crate::hands::ahead(vm, f) { b.px.late(); } } }
}
/// Java Bitmap around a native one.
pub fn new_bitmap(vm: &mut Vm, b: Bmp, density: i32, np: Option<Vec<u8>>, mutable: bool) -> NRes { if vm.full && !mutable { b.soon(); } wrap_bitmap(vm, Rc::new(b), density, np, mutable) }
pub fn wrap_bitmap(vm: &mut Vm, b: Rc<Bmp>, density: i32, np: Option<Vec<u8>>, mutable: bool) -> NRes { wrap_with(vm, b, density, np, 0, mutable) }
fn wrap_with(vm: &mut Vm, b: Rc<Bmp>, density: i32, np: Option<Vec<u8>>, edges: Ref, mutable: bool) -> NRes {
    let c = vm.boot("Landroid/graphics/Bitmap;");
    let (w, h) = (b.w, b.h);
    b.immutable.set(!mutable);
    keep(vm, &b);
    let hd = crate::handle(b);
    crowded(vm);
    let ch = match np { Some(n) => vm.arr_bytes(&n), None => 0 };
    crate::fw::os::mk(vm, c, "(JIIIZ[BLandroid/graphics/NinePatch$InsetStruct;Z)V", &[hd as u32, (hd >> 32) as u32, w as u32, h as u32, density as u32, 1, ch, edges, 1])
}
/// A bitmap that can be stretched, with what lies around what one sees of it (NinePatch.InsetStruct)
pub fn with_edges(vm: &mut Vm, b: Rc<Bmp>, den: i32, np: Option<Vec<u8>>, edges: Option<Vec<u8>>, scale: f32, mutable: bool) -> NRes {
    let (Some(e), Some(_)) = (edges, &np) else { return wrap_bitmap(vm, b, den, np, mutable) };
    struct Then { b: Rc<Bmp>, den: i32, np: Option<Vec<u8>>, mutable: bool }
    let mut v: Vec<u32> = e.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    v[9] &= 255;
    v.push(scale.to_bits());
    let t = crate::handle(Then { b, den, np, mutable });
    let c = vm.boot("Landroid/graphics/NinePatch$InsetStruct;");
    match crate::fw::os::mk(vm, c, "(IIIIIIIIFIF)V", &v) {
        Err(Trap::Call(k)) => { let o = k.st[0]; Err(Trap::Call(k).then(|vm, st, _| { let t = unsafe { *Box::from_raw((st[1] as u64 | (st[2] as u64) << 32) as usize as *mut Then) }; wrap_with(vm, t.b, t.den, t.np, st[0], t.mutable) }, &[o, t as u32, (t >> 32) as u32], 1)) }
        k => { crate::free::<Then>(t as i64); k }
    }
}
/// A generation of its own, by which apps tell pictures apart
pub fn number(vm: &mut Vm, b: &Bmp) { b.gen.set(vm.next_seq as u32); vm.next_seq += 1; }
/// Into a bitmap that there is already (inBitmap)
pub fn into_old(vm: &mut Vm, old: Ref, b: Bmp) -> NRes {
    let h = vm.get_field(old, "mNativePtr") as usize as *mut Rc<Bmp>;
    let (w, hh) = (b.w, b.h);
    // its memory is as large as it was, whatever lies in it now
    let o = unsafe { &*h };
    b.room.set(o.room.get().max(o.px.len()));
    let b = Rc::new(b);
    keep(vm, &b);
    unsafe { *h = b; }
    let c = vm.heap.class_of(old);
    let m = vm.method(c, "reinit", "(IIZ)V");
    Err(Trap::call(m, &[old, w as u32, hh as u32, 1]).then(|_, st, _| Ok(st[0] as u64), &[old], 1))
}
/// Bitmap.Config: 7 is HARDWARE. ARGB_4444 has become ARGB_8888 long ago
pub fn fmt_of(c: i32) -> Fmt { match c { 1 => Fmt::A8, 3 => Fmt::Rgb565, 6 => Fmt::F16, _ => Fmt::Rgba } }
fn cfg_of(b: &Bmp) -> u64 { if b.hard.get() { return 7; } match b.fmt { Fmt::A8 => 1, Fmt::Rgb565 => 3, Fmt::Argb4444 => 4, Fmt::F16 => 6, _ => 5 } }
/// Colours that are not multiplied with alpha (setPremultiplied, inPremultiplied) lie there as they are. Nobody can draw such a picture
pub fn straight(b: &Bmp) {
    if b.opaque.get() || !b.premul.get() { return; }
    match b.fmt {
        Fmt::Rgba => for p in b.px.borrow_mut().chunks_exact_mut(4) { if p[3] != 255 { let c = unpremul(u32::from_le_bytes([p[0], p[1], p[2], p[3]])); p.copy_from_slice(&argb(c).to_le_bytes()); } },
        Fmt::F16 => for p in b.px.borrow_mut().chunks_exact_mut(8) { let [r, g, l, a] = space::floats(p); if a > 0. { space::put(p, [r / a, g / a, l / a, a]); } },
        _ => return,
    }
    b.premul.set(false);
}
/// Its bytes as an app wants to have them: in the colours that Java believes it has
fn own_numbers(vm: &Vm, b: &Rc<Bmp>) -> Rc<Bmp> {
    if b.space.get() == 0 || !matches!(b.fmt, Fmt::Rgba | Fmt::F16) { return b.clone(); }
    let o = convert(b, b.fmt);
    space::turn(&o, &space::Turn::new(space::Space::of(0), super::decoder::space_of(vm, b.space.get())));
    Rc::new(o)
}
/// Red and blue change places
fn argb(c: u32) -> u32 { c & 0xff00_ff00 | c >> 16 & 255 | (c & 255) << 16 }
/// A colour of Java, straight, from a bitmap and into it
fn colour(b: &Bmp, d: &[u8], x: i32, y: i32) -> u32 { let p = b.get(d, x, y); if b.premul.get() { unpremul(p) } else { argb(p) } }
fn paint(b: &Bmp, d: &mut [u8], x: i32, y: i32, c: u32) { b.set(d, x, y, if b.premul.get() { premul(c) } else { argb(c) }) }

/// Decode for BitmapFactory: honours bounds-only, sampling and density scaling.
/// Is this only about the size of a picture?
fn bounds(vm: &mut Vm, opts: Ref) -> bool { opts != 0 && vm.get_field(opts, "inJustDecodeBounds") != 0 }
type Bytes = std::borrow::Cow<'static, [u8]>;
/// What BitmapFactory wants to be done with a picture once it is decoded
struct Wish { np: Option<Vec<u8>>, edges: Option<Vec<u8>>, den: i32, scale: f32, mutable: bool }
type Made = Option<(Wish, crate::gfx::image::Sole)>;
/// The format that a decoder makes of it
fn wanted(cfg: i32, i: &crate::gfx::image::Info) -> Fmt { match cfg { 1 if i.gray => Fmt::A8, 3 if !i.alpha => Fmt::Rgb565, 6 => Fmt::F16, _ if i.deep => Fmt::F16, _ => Fmt::Rgba } }
fn decode_opts(vm: &mut Vm, d: Bytes, opts: Ref, pad: Ref) -> NRes {
    let i = match crate::gfx::image::info(&d) { Some(i) => i, None => { if opts != 0 { vm.set_field(opts, "outWidth", u32::MAX as u64); vm.set_field(opts, "outHeight", u32::MAX as u64); } return Ok(0); } };
    let mut sample = 1;
    let (mut den, mut scale) = (0, 1f32);
    let mut mutable = false;
    let (mut cfg, mut plain) = (5, false);
    let said = space::of(&d);
    let mut label = said.as_ref().map_or(0, |s| super::decoder::number_of(vm, s));
    if opts != 0 {
        sample = (vm.get_field(opts, "inSampleSize") as i32).max(1);
        mutable = vm.get_field(opts, "inMutable") != 0;
        let c = vm.get_field(opts, "inPreferredConfig") as Ref;
        cfg = if c != 0 { vm.get_field(c, "nativeInt") as i32 } else { 0 };
        plain = vm.get_field(opts, "inPremultiplied") == 0;
        if vm.get_field(opts, "inScaled") != 0 { let (d, t, s) = (vm.get_field(opts, "inDensity") as i32, vm.get_field(opts, "inTargetDensity") as i32, vm.get_field(opts, "inScreenDensity") as i32); if d != 0 && t != 0 && d != s { scale = t as f32 / d as f32; den = t; } else { den = d; } }
        let (w, h) = (((i.w / sample).max(1) as f32 * scale + 0.5) as i32, ((i.h / sample).max(1) as f32 * scale + 0.5) as i32);
        vm.set_field(opts, "outWidth", w as u64);
        vm.set_field(opts, "outHeight", h as u64);
        let m = vm.str_new(i.mime);
        vm.set_field(opts, "outMimeType", m as u64);
        // what it is going to be
        let f = wanted(cfg, &i);
        let k = vm.boot("Landroid/graphics/Bitmap$Config;");
        let t = vm.t();
        vm.ensure_init(t, k)?;
        let l = vm.static_by_name(k, "sConfigs");
        let (l, n) = (vm.static_get(l) as Ref, if cfg == 7 { 7 } else { match f { Fmt::A8 => 1, Fmt::Rgb565 => 3, Fmt::F16 => 6, _ => 5 } });
        let c = vm.heap.r32(l, 8 + n * 4);
        vm.set_field(opts, "outConfig", c as u64);
        let c = vm.get_field(opts, "inPreferredColorSpace") as Ref;
        if c != 0 { let h = vm.get_field(c, "mNativePtr") as i64; label = super::decoder::space_at(vm, h); }
        let c = if f == Fmt::A8 || label >= 100 { 0 } else { super::decoder::colours(vm, label, f == Fmt::F16)? };
        vm.set_field(opts, "outColorSpace", c);
        if vm.get_field(opts, "inJustDecodeBounds") != 0 { return Ok(0); }
    }
    let long = i.w as i64 * i.h as i64 > crate::gfx::image::LONG;
    let mut to = wanted(cfg, &i);
    let hard = cfg == 7 && !mutable;
    let (np, edges, thin, plain, tight) = (i.npatch, i.edges, vm.ext.fw.bmp565, plain && i.alpha, vm.full);
    if np.is_some() && to == Fmt::Rgb565 { to = Fmt::Rgba; }
    let make = move |d: &[u8]| -> Option<Bmp> {
        let mut b = crate::gfx::image::decode_as(d, sample, to == Fmt::F16)?;
        if scale != 1. {
            let (w, h) = ((b.w as f32 * scale + 0.5) as i32, (b.h as f32 * scale + 0.5) as i32);
            // no memory for that: no picture
            if !crate::gfx::image::fits(w.max(1), h.max(1)) { return None; }
            b = resize(Rc::new(b), w.max(1), h.max(1));
        }
        if to == Fmt::Rgb565 { b = convert(&b, Fmt::Rgb565); } else if to == Fmt::A8 { b = super::decoder::gray(&b); }
        if thin && b.fmt == Fmt::Rgba && b.opaque.get() && !mutable && b.w as i64 * b.h as i64 > 64 * 64 { b = convert(&b, Fmt::Rgb565); b.lean.set(true); }
        if plain { straight(&b); }
        Some(b)
    };
    let again = crate::gfx::image::quick(&d, i.mime) && (long || EAGER.load(std::sync::atomic::Ordering::Relaxed));
    let work = move |d: Bytes| -> Made {
        let b = make(&d)?;
        b.hard.set(hard);
        b.space.set(label);
        if tight { b.soon(); }
        if again { b.px.from(d.into_owned(), Box::new(make)); }
        Some((Wish { np, edges, den, scale, mutable }, crate::gfx::image::Sole::new(b)))
    };
    // small ones are not copied; a file that is mapped is, because helpers touch nothing but memory of their own
    let r = if long { let d = d.into_owned(); crate::hands::ship(vm, true, move || work(d.into()))?.flatten() } else { work(d) };
    decoded(vm, r, opts, pad)
}
fn decoded(vm: &mut Vm, r: Made, opts: Ref, pad: Ref) -> NRes {
    let Some((w, b)) = r else { return Ok(0) };
    let b = b.own();
    number(vm, &b);
    let mut np = w.np.map(|n| np_device(&n));
    if let Some(n) = &mut np { if w.scale != 1. { np_scale(n, w.scale, b.w, b.h); } if pad != 0 { let g = |o: usize| i32::from_le_bytes(n[o..o + 4].try_into().unwrap()); let r = IRect::new(g(12), g(20), g(16), g(24)); set_recti(vm, pad, &r); } }
    let old = if opts != 0 { vm.get_field(opts, "inBitmap") as Ref } else { 0 };
    if old != 0 { return into_old(vm, old, b); }
    let den = if w.den != 0 { w.den } else { -1 };
    with_edges(vm, Rc::new(b), den, np, w.edges, w.scale, w.mutable)
}
/// The native was here before, and a helper has done its work meanwhile: go on with that.
macro_rules! again { ($vm:ident, $opts:expr, $pad:expr) => { if let Some(r) = crate::hands::back::<Made>($vm)? { return decoded($vm, r.flatten(), $opts, $pad); } } }
/// Are all the lines and colours there that it speaks of?
pub fn np_ok(n: &[u8]) -> bool { n.len() >= 32 && 32 + (n[1] as usize + n[2] as usize + n[3] as usize) * 4 <= n.len() }
/// npTc chunks are big endian in the file.
pub fn np_device(n: &[u8]) -> Vec<u8> {
    let mut v = n.to_vec();
    v[0] = 1;
    let (nx, ny, nc) = (n[1] as usize, n[2] as usize, n[3] as usize);
    for k in 1..(32 + (nx + ny + nc) * 4) / 4 { let o = k * 4; if o + 4 <= v.len() && !(k == 1 || k == 2 || k == 7) { v[o..o + 4].reverse(); } }
    v
}
fn np_scale(v: &mut [u8], s: f32, w: i32, h: i32) {
    let g = |v: &[u8], o: usize| i32::from_le_bytes(v[o..o + 4].try_into().unwrap());
    let mut p = |v: &mut [u8], o: usize, max: i32| { let x = ((g(v, o) as f32 * s + 0.5) as i32).min(max); v[o..o + 4].copy_from_slice(&x.to_le_bytes()); };
    for o in [12, 16, 20, 24] { p(v, o, i32::MAX); }
    let (nx, ny) = (v[1] as usize, v[2] as usize);
    for k in 0..nx { p(v, 32 + k * 4, w); }
    for k in 0..ny { p(v, 32 + (nx + k) * 4, h); }
}
pub fn resize(b: Rc<Bmp>, w: i32, h: i32) -> Bmp {
    let o = Bmp::new(w, h, if b.fmt == Fmt::F16 { Fmt::F16 } else { Fmt::Rgba });
    o.opaque.set(b.opaque.get());
    { let t = Target { p: o.px.borrow_mut().as_mut_ptr(), w, h, stride: o.stride(), fmt: o.fmt }; let mut r = Ren::new(t, IRect::new(0, 0, w, h)); r.image(&b, &Rect::new(0., 0., b.w as f32, b.h as f32), &Rect::new(0., 0., w as f32, h as f32), None); }
    o
}
/// Whoever wants to have the bytes themselves gets what the app has asked for.
pub fn fat(h: i64) {
    let b = bmp(h);
    if !b.lean.get() { return; }
    let n = convert(b, Fmt::Rgba);
    n.opaque.set(true); n.immutable.set(b.immutable.get()); n.gen.set(b.gen.get()); n.premul.set(b.premul.get());
    unsafe { *(h as usize as *mut Rc<Bmp>) = Rc::new(n); }
}
/// The same for a buffer, if it has room for that
fn fat_for(vm: &Vm, h: i64, buf: Ref) { let g = |k| vm.get_field(buf, k); let b = bmp(h); if b.lean.get() && (g("limit").saturating_sub(g("position"))) << g("_elementSizeShift") >= b.w as u64 * b.h as u64 * 4 { fat(h); } }
/// This thread has asked such a picture for its format, and now makes another one like it.
fn like(vm: &mut Vm, b: &Bmp) { if b.fmt == Fmt::Rgb565 && std::mem::take(&mut vm.ext.fw.lean) == vm.t().id + 1 { b.lean.set(true); } }
pub fn convert(b: &Bmp, f: Fmt) -> Bmp { let o = convert_(b, f); if f != Fmt::Rgb565 && f != Fmt::A8 { o.premul.set(b.premul.get()); } if f != Fmt::A8 { o.space.set(b.space.get()); } o }
fn convert_(b: &Bmp, f: Fmt) -> Bmp {
    if b.yuv.is_none() && b.gl.is_none() && b.px.len() == b.stride() * b.h.max(0) as usize {
        // plain pixels: as they are, or the usual one as a line of numbers
        b.need(0, b.h);
        let s = b.px.borrow();
        let px: Option<Vec<u8>> = match (b.fmt, f) {
            (x, y) if x == y => Some(s.to_vec()),
            (Fmt::Rgba, Fmt::A8) => Some(s.chunks_exact(4).map(|p| p[3]).collect()),
            (Fmt::Rgba, Fmt::Rgb565) => Some(crate::gfx::image::thin(&s)),
            _ => None,
        };
        if let Some(px) = px { let o = Bmp::with(b.w, b.h, f, px); if f != Fmt::Rgb565 { o.opaque.set(b.opaque.get()); } return o; }
    }
    let o = Bmp::new(b.w, b.h, f);
    { let s = b.px.borrow(); let mut d = o.px.borrow_mut(); for y in 0..b.h { for x in 0..b.w { let p = b.get(&s, x, y); o.set(&mut d, x, y, p); } } }
    if f != Fmt::Rgb565 { o.opaque.set(b.opaque.get()); }
    o
}
/// Three corners, each with the place in the picture (or the paint's shader) that belongs there. Colours are taken as their mean.
fn triangle(c: &mut Cv, b: Option<&Rc<Bmp>>, p: &Paint, t: [((f32, f32), (f32, f32)); 3], col: Option<[u32; 3]>) {
    let [(a, u), (e, v), (f, w)] = t;
    // from the picture to the canvas: both sides seen from the first corner
    let side = |o: (f32, f32), x: (f32, f32), y: (f32, f32)| Matrix([x.0 - o.0, y.0 - o.0, o.0, x.1 - o.1, y.1 - o.1, o.1, 0., 0., 1.]);
    let to = side(a, e, f);
    if (to.0[0] * to.0[4] - to.0[1] * to.0[3]).abs() < 1e-6 { return; }
    // neighbours share their edges: soft ones would let the ground through
    let mut q = Paint { style: 0, effect: None, shadow: None, flags: p.flags & !F_AA, ..p.clone() };
    if let Some(m) = side(u, v, w).invert().map(|i| to.mul(&i)) {
        if let Some(b) = b { q.shader = Some(Rc::new(Shader { kind: Kind::Image(b.clone(), 0, 0), local: m, lut: vec![], tile: 0 })); }
        else if let Some(s) = &p.shader { q.shader = Some(Rc::new(Shader { kind: s.kind.clone(), local: m.mul(&s.local), lut: s.lut.clone(), tile: s.tile })); }
    }
    if let (Some(k), None) = (col, &q.shader) { let g = |s: u32| k.iter().map(|c| c >> s & 255).sum::<u32>() / 3; q.color = g(24) << 24 | g(16) << 16 | g(8) << 8 | g(0); }
    let mut r = Path::default();
    r.move_to(a.0, a.1); r.line_to(e.0, e.1); r.line_to(f.0, f.1); r.close();
    c.emit(Op::Path(Rc::new(r), Rc::new(q)));
}
/// Nine-patch: stretch the marked spans, keep the rest.
pub fn nine(c: &mut Cv, b: &Rc<Bmp>, n: &[u8], dst: &Rect, p: Option<Rc<Paint>>, sden: i32, bden: i32) {
    let k = if sden != 0 && bden != 0 && sden != bden { sden as f32 / bden as f32 } else { 1. };
    let g = |o: usize| i32::from_le_bytes(n[o..o + 4].try_into().unwrap());
    let (nx, ny) = (n[1] as usize, n[2] as usize);
    let axis = |off: usize, cnt: usize, size: i32, len: f32| -> Vec<(f32, f32, f32, f32)> {
        let mut e: Vec<i32> = vec![0];
        e.extend((0..cnt).map(|i| g(off + i * 4)));
        e.push(size);
        let st: f32 = (0..cnt / 2).map(|i| (e[i * 2 + 2] - e[i * 2 + 1]) as f32).sum();
        let fixed = (size as f32 - st) * k;
        let (fs, ss) = if fixed > len { (len / fixed.max(1e-6) * k, 0.) } else { (k, if st > 0. { (len - fixed) / st } else { 0. }) };
        let mut at = 0.;
        (0..e.len() - 1).map(|i| { let l = (e[i + 1] - e[i]) as f32; let d = l * if i % 2 == 1 { ss } else { fs }; let r = (e[i] as f32, e[i + 1] as f32, at, at + d); at += d; r }).collect()
    };
    let xs = axis(32, nx, b.w, dst.w());
    let ys = axis(32 + nx * 4, ny, b.h, dst.h());
    let snapv = |v: f32| (v + 0.5).floor();
    // what is stretched does not take anything from beside it: from the middle of its first pixel to that of its last
    let only = |a: &(f32, f32, f32, f32)| if (a.3 - a.2 - (a.1 - a.0)).abs() < 0.01 { (a.0, a.1) } else if a.1 - a.0 <= 1. { ((a.0 + a.1) / 2. - 0.001, (a.0 + a.1) / 2. + 0.001) } else { (a.0 + 0.5, a.1 - 0.5) };
    for y in &ys { for x in &xs { if x.0 < x.1 && y.0 < y.1 && x.2 < x.3 && y.2 < y.3 { let (u, v) = (only(x), only(y)); c.emit(Op::Image(b.clone(), Rect::new(u.0, v.0, u.1, v.1), Rect::new(dst.l + snapv(x.2), dst.t + snapv(y.2), dst.l + snapv(x.3), dst.t + snapv(y.3)), p.clone())); } } }
}

/// Blurred further than this nothing looks different, but each of them would take room for all that lies around it
const WIDE: f32 = 300.;
/// Part of a float[]
fn some(vm: &Vm, r: Ref, o: i32, c: i32) -> Result<Vec<f32>, Trap> {
    if r == 0 { return err("Ljava/lang/NullPointerException;", "array == null"); }
    let v = far(vm, r);
    match (usize::try_from(o), usize::try_from(c)) { (Ok(o), Ok(c)) if o + c <= v.len() => Ok(v[o..o + c].to_vec()), _ => err("Ljava/lang/ArrayIndexOutOfBoundsException;", format!("length={}; regionStart={o}; regionLength={c}", v.len())) }
}
fn canvas_draws(n: &mut Nats, cls: &'static str) {
    n.class(cls);
    n.n("nDrawColor(JII)V", |_, a| { cv(a.j(0)).emit(Op::Color(a.u(2), a.i(3) as u8)); Ok(0) });
    n.n("nDrawColor(JJJI)V", |_, a| { cv(a.j(0)).emit(Op::Color(color_long(a.j(4)), a.i(6) as u8)); Ok(0) });
    n.n("nDrawPaint", |_, a| { cv(a.j(0)).emit(Op::Paint(snap(a.j(2)))); Ok(0) });
    n.n("nDrawPoint", |_, a| { cv(a.j(0)).emit(Op::Points(vec![a.f(2), a.f(3)].into(), snap(a.j(4)))); Ok(0) });
    n.n("nDrawPoints", |vm, a| { let v = some(vm, a.r(2), a.i(3), a.i(4))?; cv(a.j(0)).emit(Op::Points(v.into(), snap(a.j(5)))); Ok(0) });
    n.n("nDrawLine", |_, a| { cv(a.j(0)).emit(Op::Line([a.f(2), a.f(3), a.f(4), a.f(5)], snap(a.j(6)))); Ok(0) });
    n.n("nDrawLines", |vm, a| { let v = some(vm, a.r(2), a.i(3), a.i(4))?; cv(a.j(0)).emit(Op::Lines(v.into(), snap(a.j(5)))); Ok(0) });
    n.n("nDrawRect", |_, a| { cv(a.j(0)).emit(Op::Rect(Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), snap(a.j(6)))); Ok(0) });
    n.n("nDrawOval", |_, a| { cv(a.j(0)).emit(Op::Oval(Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), snap(a.j(6)))); Ok(0) });
    n.n("nDrawCircle(JFFFJ)V", |_, a| { let (x, y, r) = (a.f(2), a.f(3), a.f(4)); if r > 0. { cv(a.j(0)).emit(Op::Oval(Rect::new(x - r, y - r, x + r, y + r), snap(a.j(5)))); } Ok(0) });
    n.n("nDrawArc", |_, a| {
        let r = Rect::new(a.f(2), a.f(3), a.f(4), a.f(5));
        let mut p = Path::default();
        if a.f(7).abs() >= 360. { p.oval(&r, true); } else { if a.z(8) { p.move_to((r.l + r.r) / 2., (r.t + r.b) / 2.); } p.arc(&r, a.f(6), a.f(7), false); if a.z(8) { p.close(); } }
        cv(a.j(0)).emit(Op::Path(Rc::new(p), snap(a.j(9))));
        Ok(0)
    });
    n.n("nDrawRoundRect(JFFFFFFJ)V", |_, a| { cv(a.j(0)).emit(Op::RRect(Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), a.f(6), a.f(7), snap(a.j(8)))); Ok(0) });
    n.n("nDrawDoubleRoundRect(JFFFFFFFFFFFFJ)V", |_, a| { let mut p = Path::default(); p.rrect(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), &[(a.f(6), a.f(7)); 4], true); p.rrect(&Rect::new(a.f(8), a.f(9), a.f(10), a.f(11)), &[(a.f(12), a.f(13)); 4], false); cv(a.j(0)).emit(Op::Path(Rc::new(p), snap(a.j(14)))); Ok(0) });
    n.n("nDrawDoubleRoundRect(JFFFF[FFFFF[FJ)V", |vm, a| {
        let rad = |r: Ref| -> [(f32, f32); 4] { let v = far(vm, r); std::array::from_fn(|k| (v.get(k * 2).copied().unwrap_or(0.), v.get(k * 2 + 1).copied().unwrap_or(0.))) };
        let mut p = Path::default();
        p.rrect(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), &rad(a.r(6)), true);
        p.rrect(&Rect::new(a.f(7), a.f(8), a.f(9), a.f(10)), &rad(a.r(11)), false);
        cv(a.j(0)).emit(Op::Path(Rc::new(p), snap(a.j(12))));
        Ok(0)
    });
    n.n("nDrawPath", |_, a| { cv(a.j(0)).emit(Op::Path(Rc::new(path(a.j(2)).clone()), snap(a.j(4)))); Ok(0) });
    n.n("nDrawRegion", |vm, a| { let r = super::view::region(vm, a.j(2)); for q in r { cv(a.j(0)).emit(Op::Rect(q.f(), snap(a.j(4)))); } Ok(0) });
    n.n("nDrawBitmap(JJFFJIII)V", |_, a| {
        let (c, b) = (cv(a.j(0)), bmp(a.j(2)));
        let (x, y, cd, sd, bd) = (a.f(4), a.f(5), a.i(8), a.i(9), a.i(10));
        let s = if cd == bd || cd == 0 || bd == 0 { if sd != 0 && sd != bd && cd == 0 && false { sd as f32 / bd as f32 } else { 1. } } else { cd as f32 / bd as f32 };
        let (w, h) = (b.w as f32, b.h as f32);
        c.emit(Op::Image(b.clone(), Rect::new(0., 0., w, h), Rect::new(x, y, x + w * s, y + h * s), osnap(a.j(6))));
        Ok(0)
    });
    n.n("nDrawBitmap(JJFFFFFFFFJII)V", |_, a| { cv(a.j(0)).emit(Op::Image(bmp(a.j(2)).clone(), Rect::new(a.f(4), a.f(5), a.f(6), a.f(7)), Rect::new(a.f(8), a.f(9), a.f(10), a.f(11)), osnap(a.j(12)))); Ok(0) });
    n.n("nDrawBitmap(J[IIIFFIIZJ)V", |vm, a| {
        let (w, h) = (a.i(7), a.i(8));
        let b = Bmp::new(w, h, Fmt::Rgba);
        { let mut d = b.px.borrow_mut(); for y in 0..h { for x in 0..w { let c = vm.heap.r32(a.r(2), 8 + (a.i(3) + y * a.i(4) + x) as u32 * 4); b.set(&mut d, x, y, premul(if a.z(9) { c } else { c | 0xff00_0000 })); } } }
        let (x, y) = (a.f(5), a.f(6));
        cv(a.j(0)).emit(Op::Image(Rc::new(b), Rect::new(0., 0., w as f32, h as f32), Rect::new(x, y, x + w as f32, y + h as f32), osnap(a.j(10))));
        Ok(0)
    });
    n.n("nDrawBitmapMatrix", |_, a| { cv(a.j(0)).emit(Op::ImageM(bmp(a.j(2)).clone(), Box::new(*mx(a.j(4))), osnap(a.j(6)))); Ok(0) });
    n.n("nDrawBitmapMesh", |vm, a| {
        // canvas, bitmap, cells across, cells down, points, offset, colours, offset, paint
        let (b, mw, mh, o) = (bmp(a.j(2)), a.i(4).max(0) as usize, a.i(5).max(0) as usize, a.u(7) as usize);
        let v = far(vm, a.r(6));
        let at = |k: usize| (v.get(o + k * 2).copied().unwrap_or(0.), v.get(o + k * 2 + 1).copied().unwrap_or(0.));
        let from = |x: usize, y: usize| (x as f32 * b.w as f32 / mw as f32, y as f32 * b.h as f32 / mh as f32);
        let p = osnap(a.j(10)).map_or_else(|| Paint { flags: F_FILTER, ..Default::default() }, |p| (*p).clone());
        for y in 0..mh { for x in 0..mw {
            let q = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)].map(|(x, y)| (at(y * (mw + 1) + x), from(x, y)));
            for t in [[q[0], q[1], q[2]], [q[1], q[3], q[2]]] { triangle(cv(a.j(0)), Some(b), &p, t, None); }
        } }
        Ok(0)
    });
    n.n("nDrawVertices", |vm, a| {
        // canvas, mode, how many numbers, points, offset, places in the texture, offset, colours, offset, indices, offset, how many, paint
        let (mode, n) = (a.i(2), a.u(3) as usize / 2);
        let v = far(vm, a.r(4));
        let tex = if a.r(6) != 0 { far(vm, a.r(6)) } else { vec![] };
        let two = |v: &[f32], o: usize, k: usize| (v.get(o + k * 2).copied().unwrap_or(0.), v.get(o + k * 2 + 1).copied().unwrap_or(0.));
        let (vo, to) = (a.u(5) as usize, a.u(7) as usize);
        let col: Option<Vec<u32>> = if a.r(8) != 0 { let (r, o) = (a.r(8), a.u(9)); Some((0..n as u32).map(|k| vm.heap.r32(r, 8 + (o + k) * 4)).collect()) } else { None };
        let idx: Vec<usize> = if a.r(10) != 0 { let (r, o) = (a.r(10), a.u(11)); (0..a.u(12)).map(|k| vm.heap.r16(r, 8 + (o + k) * 2) as usize).collect() } else { (0..n).collect() };
        let p = snap(a.j(13));
        // mode: 0 three each, 1 a strip, 2 a fan
        let m = idx.len();
        let tri: Vec<[usize; 3]> = match mode { 0 => (0..m / 3).map(|k| [idx[k * 3], idx[k * 3 + 1], idx[k * 3 + 2]]).collect(), 1 => (2..m).map(|k| [idx[k - 2], idx[k - 1], idx[k]]).collect(), _ => (2..m).map(|k| [idx[0], idx[k - 1], idx[k]]).collect() };
        for t in tri {
            if t.iter().any(|k| *k >= n) { continue; }
            let c = col.as_ref().map(|c| t.map(|k| c[k]));
            triangle(cv(a.j(0)), None, &p, t.map(|k| (two(&v, vo, k), if tex.is_empty() { two(&v, vo, k) } else { two(&tex, to, k) })), c);
        }
        Ok(0)
    });
    n.n("nDrawNinePatch", |_, a| {
        // canvas, bitmap, chunk, l, t, r, b, paint, dstDensity, srcDensity
        let ch = unsafe { &*(a.j(4) as usize as *const Vec<u8>) };
        nine(cv(a.j(0)), bmp(a.j(2)), ch, &Rect::new(a.f(6), a.f(7), a.f(8), a.f(9)), osnap(a.j(10)), a.i(12), a.i(13));
        Ok(0)
    });
}

pub fn register(n: &mut Nats) {
    canvas_draws(n, "Landroid/graphics/BaseCanvas;");
    canvas_draws(n, "Landroid/graphics/BaseRecordingCanvas;");
    n.class("Landroid/graphics/DrawFilter;");
    n.n("nativeDestructor", |_, a| { if a.j(0) != 0 { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut (u32, u32))); } } Ok(0) });
    n.class("Landroid/graphics/PaintFlagsDrawFilter;");
    n.n("nativeConstructor", |_, a| Ok(crate::handle((a.u(0), a.u(1)))));
    n.class("Landroid/graphics/Canvas;");
    n.n("nGetNativeFinalizer", |_, _| Ok(crate::finalizer::<Cv>()));
    n.n("nInitRaster", |_, a| Ok(crate::handle(Cv::on(if a.j(0) == 0 { None } else { Some(bmp(a.j(0)).clone()) }))));
    n.n("nSetBitmap", |_, a| { cv(a.j(0)).set(if a.j(2) == 0 { None } else { Some(bmp(a.j(2)).clone()) }); Ok(0) });
    for s in ["nFreeCaches", "nFreeTextLayoutCaches", "nSetCompatibilityVersion"] { n.n(s, |_, _| Ok(0)); }
    n.n("nIsOpaque", |_, a| Ok(cv(a.j(0)).bmp.as_ref().map_or(false, |b| b.opaque.get()) as u64));
    n.n("nGetWidth", |_, a| Ok(cv(a.j(0)).w as u64));
    n.n("nGetHeight", |_, a| Ok(cv(a.j(0)).h as u64));
    n.n("nSave", |_, a| { let c = cv(a.j(0)); let k = c.st.len(); c.emit(Op::Save); Ok(k as u64) });
    n.n("nSaveLayer", |_, a| { let c = cv(a.j(0)); let k = c.st.len(); let b = Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)); c.emit(Op::Layer(if b.empty() { None } else { Some(b) }, 255, osnap(a.j(6)))); Ok(k as u64) });
    n.n("nSaveLayerAlpha", |_, a| { let c = cv(a.j(0)); let k = c.st.len(); let b = Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)); c.emit(Op::Layer(if b.empty() { None } else { Some(b) }, a.i(6).clamp(0, 255) as u8, None)); Ok(k as u64) });
    // edges that fade (View.draw): what is drawn from here on gets thinner there at the end, by what is painted then. All of it together is one layer
    n.n("nSaveUnclippedLayer", |_, a| {
        let c = cv(a.j(0));
        let k = c.st.len();
        c.fades.retain(|f| f.0 < k);
        c.emit(if c.fades.is_empty() { Op::Layer(None, 255, None) } else { Op::Save });
        c.fades.push((k, Rect::new(a.i(2) as f32, a.i(3) as f32, a.i(4) as f32, a.i(5) as f32)));
        Ok(k as u64)
    });
    n.n("nRestoreUnclippedLayer", |_, a| {
        let (c, k) = (cv(a.j(0)), a.i(2).max(1) as usize);
        c.restore_to(k + 1);
        if let Some(i) = c.fades.iter().position(|f| f.0 == k) {
            let r = c.fades[i].1;
            c.fades.truncate(i);
            if c.st.len() > k { let p = snap(a.j(3)); for o in [Op::Save, Op::ClipRect(r, 1), Op::Paint(p), Op::Restore] { c.emit(o); } }
        }
        c.restore_to(k);
        Ok(0)
    });
    n.n("nSetDrawFilter", |_, a| { cv(a.j(0)).flags = if a.j(2) == 0 { (0, 0) } else { *unsafe { &*(a.j(2) as usize as *const (u32, u32)) } }; Ok(0) });
    n.n("nRestore", |_, a| { let c = cv(a.j(0)); if c.st.len() <= 1 { return Ok(0); } c.emit(Op::Restore); Ok(1) });
    n.n("nRestoreToCount", |_, a| { cv(a.j(0)).restore_to(a.u(2) as usize); Ok(0) });
    n.n("nGetSaveCount", |_, a| Ok(cv(a.j(0)).st.len() as u64));
    n.n("nTranslate", |_, a| { cv(a.j(0)).emit(Op::Translate(a.f(2), a.f(3))); Ok(0) });
    n.n("nScale", |_, a| { cv(a.j(0)).emit(Op::Scale(a.f(2), a.f(3))); Ok(0) });
    n.n("nRotate", |_, a| { cv(a.j(0)).emit(Op::Concat(Box::new(Matrix::rotate(a.f(2))))); Ok(0) });
    n.n("nSkew", |_, a| { cv(a.j(0)).emit(Op::Concat(Box::new(Matrix::skew(a.f(2), a.f(3))))); Ok(0) });
    n.n("nConcat", |_, a| { cv(a.j(0)).emit(Op::Concat(Box::new(omx(a.j(2))))); Ok(0) });
    n.n("nSetMatrix", |_, a| { cv(a.j(0)).emit(Op::SetMatrix(Box::new(omx(a.j(2))))); Ok(0) });
    n.n("nGetMatrix", |_, a| { *mx(a.j(2)) = cv(a.j(0)).m().0; Ok(0) });
    n.n("nClipRect", |_, a| { let c = cv(a.j(0)); c.emit(Op::ClipRect(Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), a.i(6) as u8)); Ok(!c.m().1.empty() as u64) });
    n.n("nClipPath", |_, a| { let c = cv(a.j(0)); c.emit(Op::ClipPath(Rc::new(path(a.j(2)).clone()), a.i(4) as u8)); Ok(!c.m().1.empty() as u64) });
    n.n("nGetClipBounds", |vm, a| { let r = cv(a.j(0)).local_clip(); let ok = r.is_some(); set_recti(vm, a.r(2), &r.unwrap_or_default()); Ok(ok as u64) });
    n.n("nQuickReject(JFFFF)Z", |_, a| { let s = *cv(a.j(0)).m(); Ok(IRect::of(&s.0.map_rect(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)))).sect(&s.1).empty() as u64) });
    n.n("nQuickReject(JJ)Z", |_, a| { let s = *cv(a.j(0)).m(); Ok(IRect::of(&s.0.map_rect(&path(a.j(2)).bounds())).sect(&s.1).empty() as u64) });
    n.class("Landroid/graphics/RecordingCanvas;");
    n.n("nCreateDisplayListCanvas", |_, a| Ok(crate::handle(Cv::recorder(a.i(2), a.i(3)))));
    n.n("nResetDisplayListCanvas", |_, a| { *cv(a.j(0)) = Cv::recorder(a.i(4), a.i(5)); Ok(0) });
    n.n("nGetMaximumTextureWidth", |_, _| Ok(4096));
    n.n("nGetMaximumTextureHeight", |_, _| Ok(4096));
    n.n("nFinishRecording", |_, a| { let mut v = cv(a.j(0)).rec.replace(vec![]).unwrap_or_default(); v.shrink_to_fit(); Ok(crate::handle(v)) });
    n.n("nInsertReorderBarrier", |_, a| { cv(a.j(0)).emit(Op::Barrier(a.z(2))); Ok(0) });
    n.n("nDrawRenderNode", |_, a| { cv(a.j(0)).emit(Op::Node(node(a.j(2)).clone())); Ok(0) });
    n.n("nDrawTextureLayer", |_, a| { if let Some(t) = super::anim::vr::<Rc<RefCell<Tex>>>(a.j(2)) { cv(a.j(0)).emit(Op::Tex(t.clone())); } Ok(0) });
    n.n("nDrawWebViewFunctor", |_, _| Ok(0));
    n.n("nCallDrawGLFunction", |_, _| Ok(0));

    // ---- Paint (the non-text half) ----
    n.class("Landroid/graphics/Paint;");
    n.n("nInit", |_, _| Ok(crate::handle(PObj { p: Paint::default(), snap: None })));
    n.n("nInitWithPaint", |_, a| Ok(crate::handle(PObj { p: pt(a.j(0)).p.clone(), snap: None })));
    n.n("nGetNativeFinalizer", |_, _| Ok(crate::finalizer::<PObj>()));
    n.n("nReset", |_, a| { *setp(a.j(0)) = Paint::default(); Ok(0) });
    n.n("nSet", |_, a| { let s = pt(a.j(2)).p.clone(); *setp(a.j(0)) = s; Ok(0) });
    n.n("nGetFlags", |_, a| Ok(pt(a.j(0)).p.flags as u64));
    n.n("nSetFlags", |_, a| { setp(a.j(0)).flags = a.u(2); Ok(0) });
    macro_rules! flag { ($n:expr, $b:expr) => { n.n($n, |_, a| { let p = setp(a.j(0)); if a.z(2) { p.flags |= $b } else { p.flags &= !$b } Ok(0) }) } }
    flag!("nSetAntiAlias", 1); flag!("nSetFilterBitmap", 2); flag!("nSetDither", 4); flag!("nSetUnderlineText", 8); flag!("nSetStrikeThruText", 16); flag!("nSetFakeBoldText", 32); flag!("nSetLinearText", 64); flag!("nSetSubpixelText", 128);
    n.n("nSetColor(JI)V", |_, a| { setp(a.j(0)).color = a.u(2); Ok(0) });
    n.n("nSetColor(JJJ)V", |_, a| { setp(a.j(0)).color = color_long(a.j(4)); Ok(0) });
    n.n("nSetAlpha", |_, a| { let p = setp(a.j(0)); p.color = p.color & 0xff_ffff | (a.i(2).clamp(0, 255) as u32) << 24; Ok(0) });
    macro_rules! num { ($g:expr, $s:expr, $f:ident, $get:expr, $set:expr) => { n.n($g, |_, a| Ok($get(pt(a.j(0)).p.$f))); n.n($s, |_, a| { setp(a.j(0)).$f = $set(a); Ok(0) }); } }
    num!("nGetStyle", "nSetStyle", style, |v: u8| v as u64, |a: A| a.i(2) as u8);
    num!("nGetStrokeCap", "nSetStrokeCap", cap, |v: u8| v as u64, |a: A| a.i(2) as u8);
    num!("nGetStrokeJoin", "nSetStrokeJoin", join, |v: u8| v as u64, |a: A| a.i(2) as u8);
    macro_rules! some { ($g:expr, $s:expr, $f:ident) => { n.n($g, |_, a| Ok(pt(a.j(0)).p.$f.to_bits() as u64)); n.n($s, |_, a| { if a.f(2) >= 0. { setp(a.j(0)).$f = a.f(2); } Ok(0) }); } }
    some!("nGetStrokeWidth", "nSetStrokeWidth", width);
    some!("nGetStrokeMiter", "nSetStrokeMiter", miter);
    n.n("nSetXfermode", |_, a| { setp(a.j(0)).mode = a.i(2) as u8; Ok(0) });
    n.n("nSetShader", |_, a| { setp(a.j(0)).shader = shd(a.j(2)); Ok(a.j(2) as u64) });
    n.n("nSetColorFilter", |_, a| { setp(a.j(0)).filter = flt(a.j(2)); Ok(a.j(2) as u64) });
    n.n("nSetPathEffect", |_, a| { setp(a.j(0)).effect = if a.j(2) == 0 { None } else { Some(unsafe { &*(a.j(2) as usize as *const Rc<Effect>) }.clone()) }; Ok(a.j(2) as u64) });
    n.n("nSetMaskFilter", |_, a| { setp(a.j(0)).blur = if a.j(2) == 0 { 0. } else { unsafe { *(a.j(2) as usize as *const f32) } }; Ok(a.j(2) as u64) });
    n.n("nSetShadowLayer", |_, a| { let c = color_long(a.j(7)); setp(a.j(0)).shadow = if a.f(2) > 0. { Some((a.f(2).min(WIDE), a.f(3), a.f(4), c)) } else { None }; Ok(0) });
    n.n("nHasShadowLayer", |_, a| Ok(pt(a.j(0)).p.shadow.is_some() as u64));
    n.n("nGetFillPath", |_, a| { let p = &pt(a.j(0)).p; let s = path(a.j(2)); *path(a.j(4)) = if p.style == 0 { s.clone() } else { s.stroke(p.width.max(0.1), p.cap, p.join, p.miter, 0.25) }; Ok(1) });

    n.class("Landroid/graphics/PathEffect;");
    n.n("nativeDestructor", |_, a| { if a.j(0) != 0 { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Rc<Effect>)) } } Ok(0) });
    n.class("Landroid/graphics/DashPathEffect;");
    n.n("nativeCreate", |vm, a| Ok(crate::handle(Rc::new(Effect::Dash(far(vm, a.r(0)), a.f(1))))));
    n.class("Landroid/graphics/CornerPathEffect;");
    n.n("nativeCreate", |_, a| Ok(crate::handle(Rc::new(Effect::Corner(a.f(0))))));
    n.class("Landroid/graphics/PathDashPathEffect;");
    n.n("nativeCreate", |_, a| Ok(crate::handle(Rc::new(Effect::Stamp(path(a.j(0)).clone(), a.f(2), a.f(3), a.i(4) as u8)))));
    n.class("Landroid/graphics/DiscretePathEffect;");
    n.n("nativeCreate", |_, a| Ok(crate::handle(Rc::new(Effect::Rough(a.f(0), a.f(1))))));
    fn eff(h: i64) -> Option<Rc<Effect>> { if h == 0 { None } else { Some(unsafe { &*(h as usize as *const Rc<Effect>) }.clone()) } }
    fn two(a: A, f: fn(Rc<Effect>, Rc<Effect>) -> Effect) -> NRes { Ok(match (eff(a.j(0)), eff(a.j(2))) { (Some(x), Some(y)) => crate::handle(Rc::new(f(x, y))), (Some(x), None) | (None, Some(x)) => crate::handle(x), _ => 0 }) }
    n.class("Landroid/graphics/ComposePathEffect;");
    n.n("nativeCreate", |_, a| two(a, Effect::On));
    n.class("Landroid/graphics/SumPathEffect;");
    n.n("nativeCreate", |_, a| two(a, Effect::Both));
    n.class("Landroid/graphics/MaskFilter;");
    n.n("nativeDestructor", |_, a| { if a.j(0) != 0 { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut f32)) } } Ok(0) });
    n.class("Landroid/graphics/BlurMaskFilter;");
    n.n("nativeConstructor", |_, a| Ok(crate::handle(a.f(0).min(WIDE) * 0.57735 + 0.5)));
    n.class("Landroid/graphics/ColorFilter;");
    n.n("nativeGetFinalizer", |_, _| Ok(crate::unshare::<Filter>()));
    n.class("Landroid/graphics/PorterDuffColorFilter;");
    n.n("native_CreateBlendModeFilter", |_, a| Ok(crate::shared(Rc::new(Filter::Blend(a.u(0), a.i(1) as u8)))));
    n.class("Landroid/graphics/BlendModeColorFilter;");
    n.n("native_CreateBlendModeFilter", |_, a| Ok(crate::shared(Rc::new(Filter::Blend(a.u(0), a.i(1) as u8)))));
    n.class("Landroid/graphics/ColorMatrixColorFilter;");
    n.n("nativeColorMatrixFilter", |vm, a| { let v = far(vm, a.r(0)); Ok(crate::shared(Rc::new(Filter::Matrix(v.try_into().unwrap_or([0.; 20]))))) });
    n.class("Landroid/graphics/LightingColorFilter;");
    n.n("native_CreateLightingFilter", |_, a| Ok(crate::shared(Rc::new(Filter::Light(a.u(0), a.u(1))))));
    // nobody looks for faces here: there are none, and apps show the middle of a photo then
    n.class("Landroid/media/FaceDetector;");
    for f in ["nativeClassInit", "fft_initialize", "fft_detect", "fft_get_face", "fft_destroy"] { n.n(f, |_, _| Ok(0)); }
    n.class("Landroid/graphics/Shader;");
    n.n("nativeGetFinalizer", |_, _| Ok(crate::unshare::<Shader>()));
    fn cols(vm: &Vm, c: Ref, p: Ref) -> Vec<u32> { let v: Vec<u32> = (0..vm.heap.len(c)).map(|i| color_long(vm.heap.r64(c, 8 + i * 8) as i64)).collect(); let ps = if p == 0 { None } else { Some(far(vm, p)) };
        let mut l = ramp(&v, ps.as_deref());
        // colours that sRGB does not have: as they are, behind the others
        let w: Vec<[f32; 4]> = (0..vm.heap.len(c)).map(|i| vm.heap.r64(c, 8 + i * 8) as i64).filter(|c| c & 0x3f != 0).map(space::long).collect();
        if w.len() == v.len() && w.iter().flatten().any(|v| !(-0.001..=1.001).contains(v)) {
            let n = w.len();
            let at = |i: usize| ps.as_ref().map_or(i as f32 / (n - 1).max(1) as f32, |p| p[i]);
            for k in 0..256 {
                let t = k as f32 / 255.;
                let i = (0..n - 1).rev().find(|i| at(*i) <= t).unwrap_or(0);
                let e = (i + 1).min(n - 1);
                let f = if at(e) > at(i) { ((t - at(i)) / (at(e) - at(i))).clamp(0., 1.) } else { 0. };
                l.extend((0..4).map(|j| { let m = |v: &[f32; 4]| if j < 3 { v[j] * v[3] } else { v[3] }; (m(&w[i]) * (1. - f) + m(&w[e]) * f).to_bits() }));
            }
        }
        l }
    n.class("Landroid/graphics/LinearGradient;");
    n.n("nativeCreate", |vm, a| Ok(crate::shared(Rc::new(Shader { kind: Kind::Linear((a.f(3), a.f(4)), (a.f(5), a.f(6))), local: omx(a.j(1)), lut: cols(vm, a.r(7), a.r(8)), tile: a.i(9) as u8 }))));
    n.class("Landroid/graphics/RadialGradient;");
    n.n("nativeCreate", |vm, a| Ok(crate::shared(Rc::new(Shader { kind: Kind::Radial((a.f(2), a.f(3)), a.f(4)), local: omx(a.j(0)), lut: cols(vm, a.r(5), a.r(6)), tile: a.i(7) as u8 }))));
    n.class("Landroid/graphics/SweepGradient;");
    n.n("nativeCreate", |vm, a| Ok(crate::shared(Rc::new(Shader { kind: Kind::Sweep((a.f(2), a.f(3))), local: omx(a.j(0)), lut: cols(vm, a.r(4), a.r(5)), tile: 0 }))));
    n.class("Landroid/graphics/BitmapShader;");
    n.n("nativeCreate", |_, a| Ok(crate::shared(Rc::new(Shader { kind: Kind::Image(bmp(a.j(2)).clone(), a.i(4) as u8, a.i(5) as u8), local: omx(a.j(0)), lut: vec![], tile: 0 }))));
    n.class("Landroid/graphics/ComposeShader;");
    n.n("nativeCreate", |_, a| Ok(match (shd(a.j(2)), shd(a.j(4))) { (Some(x), Some(y)) => crate::shared(Rc::new(Shader { kind: Kind::Compose(x, y, a.i(6) as u8), local: omx(a.j(0)), lut: vec![], tile: 0 })), _ => 0 }));

    // ---- Matrix ----
    n.class("Landroid/graphics/Matrix;");
    n.n("nCreate", |_, a| Ok(crate::handle(omx(a.j(0)))));
    n.n("nGetNativeFinalizer", |_, _| Ok(crate::finalizer::<Matrix>()));
    n.n("nIsIdentity", |_, a| Ok((*mx(a.j(0)) == Matrix::ID) as u64));
    n.n("nIsAffine", |_, a| { let m = mx(a.j(0)).0; Ok((m[6] == 0. && m[7] == 0. && m[8] == 1.) as u64) });
    n.n("nRectStaysRect", |_, a| Ok(mx(a.j(0)).rect_to_rect() as u64));
    n.n("nReset", |_, a| { *mx(a.j(0)) = Matrix::ID; Ok(0) });
    n.n("nSet", |_, a| { *mx(a.j(0)) = omx(a.j(2)); Ok(0) });
    n.n("nSetConcat", |_, a| { *mx(a.j(0)) = omx(a.j(2)).mul(&omx(a.j(4))); Ok(0) });
    n.n("nEquals", |_, a| Ok((*mx(a.j(0)) == *mx(a.j(2))) as u64));
    // the first one is turned round, the second one becomes what comes out
    n.n("nInvert", |_, a| match mx(a.j(0)).invert() { Some(i) => { if a.j(2) != 0 { *mx(a.j(2)) = i; } Ok(1) } None => Ok(0) });
    n.n("nGetValues", |vm, a| { for (i, v) in mx(a.j(0)).0.iter().enumerate() { fset(vm, a.r(2), i as u32, *v); } Ok(0) });
    n.n("nSetValues", |vm, a| { let v = far(vm, a.r(2)); mx(a.j(0)).0.copy_from_slice(&v[..9]); Ok(0) });
    n.n("nMapRadius", |_, a| Ok((a.f(2) * mx(a.j(0)).mean_scale()).to_bits() as u64));
    n.n("nMapRect", |vm, a| { let m = *mx(a.j(0)); let r = m.map_rect(&rectf(vm, a.r(3))); set_rectf(vm, a.r(2), &r); Ok(m.rect_to_rect() as u64) });
    n.n("nMapPoints", |vm, a| {
        // matrix, dst, dstIndex, src, srcIndex, count, isPts
        let m = *mx(a.j(0));
        let s = far(vm, a.r(4));
        for i in 0..a.i(6) as usize { let k = a.i(5) as usize + i * 2; let (x, y) = if a.z(7) { m.map(s[k], s[k + 1]) } else { (m.0[0] * s[k] + m.0[1] * s[k + 1], m.0[3] * s[k] + m.0[4] * s[k + 1]) }; fset(vm, a.r(2), a.u(3) + i as u32 * 2, x); fset(vm, a.r(2), a.u(3) + i as u32 * 2 + 1, y); }
        Ok(0)
    });
    macro_rules! mat { ($k:expr, $s2:expr, $s4:expr, $two:expr, $four:expr) => {
        n.n(concat!("nSet", $k, $s2), |_, a| { *mx(a.j(0)) = $two(a); Ok(0) });
        n.n(concat!("nPre", $k, $s2), |_, a| { let m = mx(a.j(0)); *m = m.mul(&$two(a)); Ok(0) });
        n.n(concat!("nPost", $k, $s2), |_, a| { let m = mx(a.j(0)); *m = $two(a).mul(m); Ok(0) });
        n.n(concat!("nSet", $k, $s4), |_, a| { *mx(a.j(0)) = $four(a); Ok(0) });
        n.n(concat!("nPre", $k, $s4), |_, a| { let m = mx(a.j(0)); *m = m.mul(&$four(a)); Ok(0) });
        n.n(concat!("nPost", $k, $s4), |_, a| { let m = mx(a.j(0)); *m = $four(a).mul(m); Ok(0) });
    } }
    mat!("Translate", "(JFF)V", "(JFF)V", |a: A| Matrix::translate(a.f(2), a.f(3)), |a: A| Matrix::translate(a.f(2), a.f(3)));
    mat!("Scale", "(JFF)V", "(JFFFF)V", |a: A| Matrix::scale(a.f(2), a.f(3)), |a: A| Matrix::scale(a.f(2), a.f(3)).about(a.f(4), a.f(5)));
    mat!("Skew", "(JFF)V", "(JFFFF)V", |a: A| Matrix::skew(a.f(2), a.f(3)), |a: A| Matrix::skew(a.f(2), a.f(3)).about(a.f(4), a.f(5)));
    mat!("Rotate", "(JF)V", "(JFFF)V", |a: A| Matrix::rotate(a.f(2)), |a: A| Matrix::rotate(a.f(2)).about(a.f(3), a.f(4)));
    n.n("nPreConcat", |_, a| { let m = mx(a.j(0)); *m = m.mul(&omx(a.j(2))); Ok(0) });
    n.n("nPostConcat", |_, a| { let m = mx(a.j(0)); *m = omx(a.j(2)).mul(m); Ok(0) });
    n.n("nSetSinCos(JFF)V", |_, a| { *mx(a.j(0)) = Matrix([a.f(3), -a.f(2), 0., a.f(2), a.f(3), 0., 0., 0., 1.]); Ok(0) });
    n.n("nSetSinCos(JFFFF)V", |_, a| { *mx(a.j(0)) = Matrix([a.f(3), -a.f(2), 0., a.f(2), a.f(3), 0., 0., 0., 1.]).about(a.f(4), a.f(5)); Ok(0) });
    n.n("nSetRectToRect", |vm, a| {
        let (s, d) = (rectf(vm, a.r(2)), rectf(vm, a.r(3)));
        if s.empty() { *mx(a.j(0)) = Matrix::ID; return Ok(0); }
        let (mut sx, mut sy) = (d.w() / s.w(), d.h() / s.h());
        let k = a.i(4);
        let (mut tx, mut ty) = (d.l - s.l * sx, d.t - s.t * sy);
        if k != 0 { let m = sx.min(sy); let (fx, fy) = (sx > m, sy > m); sx = m; sy = m; tx = d.l - s.l * m; ty = d.t - s.t * m; let (ex, ey) = (d.w() - s.w() * m, d.h() - s.h() * m); if fx { tx += if k == 2 { ex / 2. } else if k == 3 { ex } else { 0. }; } if fy { ty += if k == 2 { ey / 2. } else if k == 3 { ey } else { 0. }; } }
        *mx(a.j(0)) = Matrix([sx, 0., tx, 0., sy, ty, 0., 0., 1.]);
        Ok(1)
    });
    n.n("nSetPolyToPoly", |vm, a| {
        let (s, d) = (far(vm, a.r(2)), far(vm, a.r(4)));
        let (si, di, k) = (a.u(3) as usize, a.u(5) as usize, a.i(6) as usize);
        let p = |v: &[f32], o: usize, i: usize| (v[o + i * 2], v[o + i * 2 + 1]);
        let unit = |v: &[f32], o: usize| -> Matrix { match k {
            0 => Matrix::ID, 1 => { let q = p(v, o, 0); Matrix::translate(q.0, q.1) }
            2 => { let (a, b) = (p(v, o, 0), p(v, o, 1)); let (dx, dy) = (b.0 - a.0, b.1 - a.1); Matrix([dx, -dy, a.0, dy, dx, a.1, 0., 0., 1.]) }
            3 => { let (a, b, c) = (p(v, o, 0), p(v, o, 1), p(v, o, 2)); Matrix([b.0 - a.0, c.0 - a.0, a.0, b.1 - a.1, c.1 - a.1, a.1, 0., 0., 1.]) }
            _ => { let (a, b, c, e) = (p(v, o, 0), p(v, o, 1), p(v, o, 2), p(v, o, 3)); let (sx, sy) = (a.0 - b.0 + c.0 - e.0, a.1 - b.1 + c.1 - e.1); let (dx1, dx2, dy1, dy2) = (b.0 - c.0, e.0 - c.0, b.1 - c.1, e.1 - c.1); let z = dx1 * dy2 - dx2 * dy1; let (g, h) = if z == 0. { (0., 0.) } else { ((sx * dy2 - dx2 * sy) / z, (dx1 * sy - sx * dy1) / z) }; Matrix([b.0 - a.0 + g * b.0, e.0 - a.0 + h * e.0, a.0, b.1 - a.1 + g * b.1, e.1 - a.1 + h * e.1, a.1, g, h, 1.]) }
        } };
        match unit(&s, si).invert() { Some(i) => { let mut m = unit(&d, di).mul(&i); let w = m.0[8]; if w != 0. && w != 1. { for v in m.0.iter_mut() { *v /= w; } } *mx(a.j(0)) = m; Ok(1) } None => Ok(0) }
    });

    // ---- Path ----
    n.class("Landroid/graphics/Path;");
    n.n("nInit()J", |_, _| Ok(crate::handle(Path::default())));
    n.n("nInit(J)J", |_, a| Ok(crate::handle(path(a.j(0)).clone())));
    n.n("nGetFinalizer", |_, _| Ok(crate::finalizer::<Path>()));
    n.n("nSet", |_, a| { *path(a.j(0)) = path(a.j(2)).clone(); Ok(0) });
    n.n("nReset", |_, a| { *path(a.j(0)) = Path::default(); Ok(0) });
    n.n("nRewind", |_, a| { *path(a.j(0)) = Path::default(); Ok(0) });
    n.n("nIncReserve", |_, _| Ok(0));
    n.n("nGetFillType", |_, a| { let p = path(a.j(0)); Ok(p.even_odd as u64 | (p.inverse as u64) << 1) });
    n.n("nSetFillType", |_, a| { let p = path(a.j(0)); p.even_odd = a.u(2) & 1 != 0; p.inverse = a.u(2) & 2 != 0; Ok(0) });
    n.n("nIsEmpty", |_, a| Ok(path(a.j(0)).is_empty() as u64));
    n.n("nIsConvex", |_, a| { let f = path(a.j(0)).flatten(&Matrix::ID, 0.5); if f.len() != 1 { return Ok(0); } let p = &f[0].0; let n = p.len(); let mut s = 0f32; for i in 0..n { let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]); let k = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0); if k.abs() > 0.01 { if s != 0. && s.signum() != k.signum() { return Ok(0); } s = k; } } Ok(1) });
    n.n("nIsRect", |vm, a| match path(a.j(0)).as_rect() { Some(r) => { if a.r(2) != 0 { set_rectf(vm, a.r(2), &r); } Ok(1) } None => Ok(0) });
    n.n("nComputeBounds", |vm, a| { let r = path(a.j(0)).bounds(); set_rectf(vm, a.r(2), &r); Ok(0) });
    n.n("nMoveTo", |_, a| { path(a.j(0)).move_to(a.f(2), a.f(3)); Ok(0) });
    n.n("nRMoveTo", |_, a| { let p = path(a.j(0)); let l = p.last(); p.move_to(l.0 + a.f(2), l.1 + a.f(3)); Ok(0) });
    n.n("nLineTo", |_, a| { path(a.j(0)).line_to(a.f(2), a.f(3)); Ok(0) });
    n.n("nRLineTo", |_, a| { let p = path(a.j(0)); let l = p.last(); p.line_to(l.0 + a.f(2), l.1 + a.f(3)); Ok(0) });
    n.n("nQuadTo", |_, a| { path(a.j(0)).quad_to(a.f(2), a.f(3), a.f(4), a.f(5)); Ok(0) });
    n.n("nRQuadTo", |_, a| { let p = path(a.j(0)); let l = p.last(); p.quad_to(l.0 + a.f(2), l.1 + a.f(3), l.0 + a.f(4), l.1 + a.f(5)); Ok(0) });
    n.n("nCubicTo", |_, a| { path(a.j(0)).cubic_to(a.f(2), a.f(3), a.f(4), a.f(5), a.f(6), a.f(7)); Ok(0) });
    n.n("nRCubicTo", |_, a| { let p = path(a.j(0)); let l = p.last(); p.cubic_to(l.0 + a.f(2), l.1 + a.f(3), l.0 + a.f(4), l.1 + a.f(5), l.0 + a.f(6), l.1 + a.f(7)); Ok(0) });
    n.n("nArcTo", |_, a| { path(a.j(0)).arc(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), a.f(6), a.f(7), a.z(8)); Ok(0) });
    n.n("nClose", |_, a| { path(a.j(0)).close(); Ok(0) });
    n.n("nAddRect", |_, a| { path(a.j(0)).rect(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), a.i(6) == 0); Ok(0) });
    n.n("nAddOval", |_, a| { path(a.j(0)).oval(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), a.i(6) == 0); Ok(0) });
    n.n("nAddCircle", |_, a| { let (x, y, r) = (a.f(2), a.f(3), a.f(4)); path(a.j(0)).oval(&Rect::new(x - r, y - r, x + r, y + r), a.i(5) == 0); Ok(0) });
    n.n("nAddArc", |_, a| { path(a.j(0)).arc(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), a.f(6), a.f(7), true); Ok(0) });
    n.n("nAddRoundRect(JFFFFFFI)V", |_, a| { path(a.j(0)).rrect(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), &[(a.f(6), a.f(7)); 4], a.i(8) == 0); Ok(0) });
    n.n("nAddRoundRect(JFFFF[FI)V", |vm, a| { let r = far(vm, a.r(6)); path(a.j(0)).rrect(&Rect::new(a.f(2), a.f(3), a.f(4), a.f(5)), &[(r[0], r[1]), (r[2], r[3]), (r[4], r[5]), (r[6], r[7])], a.i(7) == 0); Ok(0) });
    n.n("nAddPath(JJFF)V", |_, a| { let s = path(a.j(2)).clone(); path(a.j(0)).add(&s, &Matrix::translate(a.f(4), a.f(5))); Ok(0) });
    n.n("nAddPath(JJ)V", |_, a| { let s = path(a.j(2)).clone(); path(a.j(0)).add(&s, &Matrix::ID); Ok(0) });
    n.n("nAddPath(JJJ)V", |_, a| { let s = path(a.j(2)).clone(); path(a.j(0)).add(&s, &omx(a.j(4))); Ok(0) });
    n.n("nOffset", |_, a| { path(a.j(0)).transform(&Matrix::translate(a.f(2), a.f(3))); Ok(0) });
    n.n("nSetLastPoint", |_, a| { let p = path(a.j(0)); match p.p.last_mut() { Some(l) => *l = (a.f(2), a.f(3)), None => p.move_to(a.f(2), a.f(3)) } Ok(0) });
    n.n("nTransform(JJJ)V", |_, a| { let mut p = path(a.j(0)).clone(); p.transform(&omx(a.j(2))); *path(if a.j(4) == 0 { a.j(0) } else { a.j(4) }) = p; Ok(0) });
    n.n("nTransform(JJ)V", |_, a| { path(a.j(0)).transform(&omx(a.j(2))); Ok(0) });
    n.n("nOp", |_, a| {
        // unions and xors can be expressed by winding; the others through a fine mask
        let (x, y) = (path(a.j(0)).clone(), path(a.j(2)).clone());
        let r = path_op(&x, &y, a.i(4));
        *path(a.j(5)) = r;
        Ok(1)
    });
    n.n("nApproximate", |vm, a| {
        let c = path(a.j(0)).measure(false);
        let tot: f32 = c.iter().map(|c| c.total()).sum::<f32>().max(1e-9);
        let mut v = vec![];
        let mut b = 0.;
        for k in &c { for (i, p) in k.pts.iter().enumerate() { v.extend([(b + k.len[i]) / tot, p.0, p.1]); } b += k.total(); }
        if v.is_empty() { let l = path(a.j(0)).last(); v = vec![0., l.0, l.1, 1., l.0, l.1]; }
        let r = vm.heap.new_arr(vm.k.f_arr, v.len() as u32);
        for (i, x) in v.iter().enumerate() { fset(vm, r, i as u32, *x); }
        Ok(r as u64)
    });
    n.class("Landroid/graphics/PathMeasure;");
    struct Pm { c: Vec<Contour>, i: usize }
    fn pm(h: i64) -> &'static mut Pm { unsafe { &mut *(h as usize as *mut Pm) } }
    n.n("native_create", |_, a| Ok(crate::handle(Pm { c: if a.j(0) == 0 { vec![] } else { path(a.j(0)).measure(a.z(2)) }, i: 0 })));
    n.n("native_setPath", |_, a| { *pm(a.j(0)) = Pm { c: if a.j(2) == 0 { vec![] } else { path(a.j(2)).measure(a.z(4)) }, i: 0 }; Ok(0) });
    n.n("native_destroy", |_, a| { crate::free::<Pm>(a.j(0)); Ok(0) });
    n.n("native_getLength", |_, a| { let p = pm(a.j(0)); Ok(p.c.get(p.i).map_or(0., |c| c.total()).to_bits() as u64) });
    n.n("native_isClosed", |_, a| { let p = pm(a.j(0)); Ok(p.c.get(p.i).map_or(false, |c| c.closed) as u64) });
    n.n("native_nextContour", |_, a| { let p = pm(a.j(0)); p.i += 1; Ok((p.i < p.c.len()) as u64) });
    n.n("native_getPosTan", |vm, a| { let p = pm(a.j(0)); match p.c.get(p.i) { Some(c) => { let (q, t) = c.at(a.f(2)); if a.r(3) != 0 { fset(vm, a.r(3), 0, q.0); fset(vm, a.r(3), 1, q.1); } if a.r(4) != 0 { fset(vm, a.r(4), 0, t.0); fset(vm, a.r(4), 1, t.1); } Ok(1) } None => Ok(0) } });
    n.n("native_getMatrix", |_, a| { let p = pm(a.j(0)); match p.c.get(p.i) { Some(c) => { let (q, t) = c.at(a.f(2)); let mut m = Matrix::ID; if a.u(5) & 2 != 0 { m = Matrix([t.0, -t.1, 0., t.1, t.0, 0., 0., 0., 1.]); } if a.u(5) & 1 != 0 { m = Matrix::translate(q.0, q.1).mul(&m); } *mx(a.j(3)) = m; Ok(1) } None => Ok(0) } });
    n.n("native_getSegment", |_, a| { let p = pm(a.j(0)); match p.c.get(p.i) { Some(c) => { let (s, e) = (a.f(2).max(0.), a.f(3).min(c.total())); if s >= e { return Ok(0); } c.segment(s, e, path(a.j(4)), a.z(6)); Ok(1) } None => Ok(0) } });

    // ---- Bitmap ----
    n.class("Landroid/graphics/Bitmap;");
    n.n("nativeCreate", |vm, a| {
        // colors, offset, stride, w, h, config, mutable, colorSpace
        let (w, h) = (a.i(3), a.i(4));
        if w as i64 * h as i64 * 4 > 200 << 20 { return err("Ljava/lang/OutOfMemoryError;", format!("Failed to allocate a {w}x{h} bitmap")); }
        let b = Bmp::new(w, h, fmt_of(a.i(5)));
        if b.fmt != Fmt::A8 { b.space.set(super::decoder::space_at(vm, a.j(7))); }
        b.hard.set(a.i(5) == 7);
        // createBitmap(Bitmap, ...): a part of another picture. Whoever names the format means it
        if b.fmt == Fmt::Rgb565 && vm.ext.fw.lean != 0 && { let t = vm.t(); vm.frames(t).iter().take(5).any(|f| vm.mname(f.0) == b"createBitmap" && matches!(&vm.mshorty(f.0)[..], b"LLIIII" | b"LLIIIILZ")) } { like(vm, &b); }
        if a.r(0) != 0 { let mut d = b.px.borrow_mut(); for y in 0..h { for x in 0..w { let c = vm.heap.r32(a.r(0), 8 + (a.i(1) + y * a.i(2) + x) as u32 * 4); b.set(&mut d, x, y, premul(c)); } } }
        b.gen.set(vm.next_seq as u32);
        vm.next_seq += 1;
        new_bitmap(vm, b, -1, None, a.z(6))
    });
    n.n("nativeGetNativeFinalizer", |_, _| Ok(crate::finalizer::<Rc<Bmp>>()));
    n.n("nativeCopy", |vm, a| { let s = bmp(a.j(0)); let b = convert(s, if a.i(2) == 7 && s.fmt == Fmt::F16 { Fmt::F16 } else { fmt_of(a.i(2)) }); b.hard.set(a.i(2) == 7); if s.lean.get() { like(vm, &b); } b.gen.set(vm.next_seq as u32); vm.next_seq += 1; new_bitmap(vm, b, -1, None, a.z(3)) });
    n.n("nativeCopyPreserveInternalConfig", |vm, a| { let s = bmp(a.j(0)); let b = convert(s, s.fmt); b.lean.set(s.lean.get()); new_bitmap(vm, b, -1, None, false) });
    n.n("nativeRecycle", |_, a| { let b = bmp(a.j(0)); if Rc::strong_count(b) == 1 { b.px.free(); } Ok(0) });
    n.n("nativeReconfigure", |_, a| {
        // the same memory, seen in another way
        let h = a.j(0) as usize as *mut Rc<Bmp>;
        let (o, w, hh, f) = (bmp(a.j(0)), a.i(2), a.i(3), fmt_of(a.i(4)));
        let (have, want) = (o.room.get().max(o.px.len()), w.max(0) as usize * hh.max(0) as usize * f.bpp());
        if want > have { return err("Ljava/lang/IllegalArgumentException;", "Bitmap not large enough to support new configuration"); }
        // a canvas or a list of commands that still has the old one goes on with it: its pixels must not go away under its hands
        let mut d = if Rc::strong_count(o) > 1 { let s = o.px.borrow(); s[..want.min(s.len())].to_vec() } else { o.px.borrow_mut().out() };
        d.resize(want, 0);
        let b = Bmp::with(w, hh, f, d);
        b.room.set(have); b.space.set(o.space.get()); b.premul.set(o.premul.get());
        b.opaque.set(f == Fmt::Rgb565 || o.opaque.get() && o.fmt != Fmt::Rgb565);
        b.gen.set(o.gen.get().wrapping_add(1));
        unsafe { *h = Rc::new(b); }
        Ok(0)
    });
    n.n("nativeErase(JI)V", |_, a| { let b = bmp(a.j(0)); b.erase(premul(a.u(2))); b.dirty(); Ok(0) });
    n.n("nativeErase(JJJ)V", |_, a| { let b = bmp(a.j(0));
        if b.fmt == Fmt::F16 { let v = space::long(a.j(4)); let q = if b.premul.get() { v[3] } else { 1. }; let mut p = [0; 8]; space::put(&mut p, [v[0] * q, v[1] * q, v[2] * q, v[3]]); for d in b.px.borrow_mut().chunks_exact_mut(8) { d.copy_from_slice(&p); } }
        else { b.erase(premul(color_long(a.j(4)))); }
        b.dirty();
        Ok(0)
    });
    n.n("nativeRowBytes", |_, a| Ok(bmp(a.j(0)).stride() as u64));
    n.n("nativeConfig", |vm, a| { let b = bmp(a.j(0)); vm.ext.fw.lean = if b.lean.get() { vm.t().id + 1 } else { 0 }; Ok(cfg_of(b)) });
    n.n("nativeGetPixel", |_, a| { let b = bmp(a.j(0)); let d = b.px.borrow(); Ok(colour(b, &d, a.i(2), a.i(3)) as u64) });
    n.n("nativeGetColor", |vm, a| {
        // red, green, blue, alpha from the bottom, 16 bits each
        let b = bmp(a.j(0)); let d = b.px.borrow();
        let mut v = if b.fmt == Fmt::F16 { space::floats(&d[(a.i(3) as usize * b.w as usize + a.i(2) as usize) * 8..]) } else { space::fine(b.get(&d, a.i(2), a.i(3))) };
        if b.premul.get() && v[3] > 0. { for k in 0..3 { v[k] /= v[3]; } }
        if b.space.get() != 0 { let s = super::decoder::space_of(vm, b.space.get()); let o = space::Turn::new(space::Space::of(0), s).of([v[0], v[1], v[2]]); v[..3].copy_from_slice(&o); }
        Ok(v.iter().rev().fold(0, |o, v| o << 16 | space::half(*v) as u64))
    });
    n.n("nativeGetPixels", |vm, a| { let b = bmp(a.j(0)); let d = b.px.borrow(); for y in 0..a.i(8) { for x in 0..a.i(7) { let c = colour(b, &d, a.i(5) + x, a.i(6) + y); vm.heap.w32(a.r(2), 8 + (a.i(3) + y * a.i(4) + x) as u32 * 4, c); } } Ok(0) });
    n.n("nativeSetPixel", |_, a| { let b = bmp(a.j(0)); let mut d = b.px.borrow_mut(); paint(b, &mut d, a.i(2), a.i(3), a.u(4)); b.dirty(); Ok(0) });
    n.n("nativeSetPixels", |vm, a| { let b = bmp(a.j(0)); let mut d = b.px.borrow_mut(); for y in 0..a.i(8) { for x in 0..a.i(7) { let c = vm.heap.r32(a.r(2), 8 + (a.i(3) + y * a.i(4) + x) as u32 * 4); paint(b, &mut d, a.i(5) + x, a.i(6) + y, c); } } b.dirty(); Ok(0) });
    n.n("nativeCopyPixelsToBuffer", |vm, a| { fat_for(vm, a.j(0), a.r(2)); let b = own_numbers(vm, bmp(a.j(0))); let d = b.px.borrow(); let p = super::buf_at(vm, a.r(2)); unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len()); } Ok(0) });
    n.n("nativeCopyPixelsFromBuffer", |vm, a| { fat_for(vm, a.j(0), a.r(2)); let b = bmp(a.j(0)); let mut d = b.px.borrow_mut(); let p = super::buf_at(vm, a.r(2)); unsafe { std::ptr::copy_nonoverlapping(p, d.as_mut_ptr(), d.len()); } drop(d); if b.space.get() != 0 { let s = super::decoder::space_of(vm, b.space.get()); space::turn(b, &space::Turn::new(s, space::Space::of(0))); } b.dirty(); Ok(0) });
    n.n("nativeGenerationId", |_, a| Ok(bmp(a.j(0)).gen.get() as u64));
    n.n("nativeHasAlpha", |_, a| Ok(!bmp(a.j(0)).opaque.get() as u64));
    n.n("nativeSetHasAlpha", |_, a| { let b = bmp(a.j(0)); if b.fmt != Fmt::Rgb565 { b.opaque.set(!a.z(2)); } Ok(0) });
    n.n("nativeIsPremultiplied", |_, a| { let b = bmp(a.j(0)); Ok((b.premul.get() && !b.opaque.get()) as u64) });
    n.n("nativeSetPremultiplied", |_, a| { let b = bmp(a.j(0)); if !b.opaque.get() { b.premul.set(a.z(2)); } Ok(0) });
    n.n("nativeIsImmutable", |_, a| Ok(bmp(a.j(0)).immutable.get() as u64));
    n.n("nativeSetImmutable", |_, a| { bmp(a.j(0)).immutable.set(true); Ok(0) });
    n.n("nativeHasMipMap", |_, a| Ok(bmp(a.j(0)).mip.get() as u64));
    n.n("nativeSetHasMipMap", |_, a| { bmp(a.j(0)).mip.set(a.z(2)); Ok(0) });
    n.n("nativePrepareToDraw", |_, _| Ok(0));
    n.n("nativeGetAllocationByteCount", |_, a| { let b = bmp(a.j(0)); Ok(b.px.len().max(b.room.get()) as u64) });
    n.n("nativeIsSRGB", |_, a| { let b = bmp(a.j(0)); Ok((b.fmt != Fmt::A8 && b.space.get() == space::SRGB) as u64) });
    n.n("nativeIsSRGBLinear", |_, a| Ok((bmp(a.j(0)).space.get() == space::LINEAR) as u64));
    n.n("nativeSetColorSpace", |vm, a| { 
        // the numbers stay, and mean something else now
        let (b, k) = (bmp(a.j(0)), super::decoder::space_at(vm, a.j(2)));
        let was = b.space.replace(k);
        if was != k {
            let (o, n) = (super::decoder::space_of(vm, was), super::decoder::space_of(vm, k));
            space::turn(b, &space::Turn::new(space::Space::of(0), o));
            space::turn(b, &space::Turn::new(n, space::Space::of(0)));
            b.dirty();
        }
        Ok(0)
    });
    n.n("nativeComputeColorSpace", |vm, a| { let b = bmp(a.j(0)); if b.fmt == Fmt::A8 { return Ok(0); } super::decoder::colours(vm, b.space.get(), b.fmt == Fmt::F16) });
    n.n("nativeSameAs", |_, a| { let (x, y) = (bmp(a.j(0)), bmp(a.j(2)));
        // one of them is only packed closer than the app knows: then the other one is, too
        if x.fmt != y.fmt && (x.lean.get() || y.lean.get()) && x.w == y.w && x.h == y.h { return Ok((x.opaque.get() && y.opaque.get() && *convert(x, Fmt::Rgb565).px.borrow() == *convert(y, Fmt::Rgb565).px.borrow()) as u64); }
        Ok((x.w == y.w && x.h == y.h && x.fmt == y.fmt && x.opaque.get() == y.opaque.get() && *x.px.borrow() == *y.px.borrow()) as u64) });
    n.n("nativeExtractAlpha", |vm, a| { let b = bmp(a.j(0)); let b = convert(b, Fmt::A8); if a.r(4) != 0 { vm.heap.w32(a.r(4), 8, 0); vm.heap.w32(a.r(4), 12, 0); } new_bitmap(vm, b, -1, None, true) });
        n.class("Landroid/graphics/BitmapFactory;");
    n.n("nativeIsSeekable", |_, _| Ok(1));
    n.n("nativeDecodeByteArray", |vm, a| { again!(vm, a.r(3), 0); let d = vm.cut(a.r(0), a.u(1), a.u(2))?.to_vec(); decode_opts(vm, d.into(), a.r(3), 0) });
    n.n("nativeDecodeAsset", |vm, a| { again!(vm, a.r(3), a.r(2)); let s = unsafe { &mut *(a.j(0) as usize as *mut super::assets::Asset) }; if !s.comp { let d = s.src; return decode_opts(vm, d.into(), a.r(3), a.r(2)); } s.pos = 0; let mut v = vec![0; s.size as usize]; s.read(&mut v); decode_opts(vm, v.into(), a.r(3), a.r(2)) });
    n.n("nativeDecodeFileDescriptor", |vm, a| {
        again!(vm, a.r(2), a.r(1));
        let own = crate::natives::io::fd_int(vm, a.r(0));
        let copy = super::proxy::whole(vm, own)?;
        let fd = copy.unwrap_or(own);
        let n = vm.ext.files.fstat(fd).map_or(0, |s| s.size);
        let p = vm.ext.files.seek(own, 0, 1).unwrap_or(0);
        let all = (n - p.min(n)) as usize;
        // the size of a picture is at its beginning, only after long notes further back
        let mut k = all.min(if bounds(vm, a.r(2)) { 64 << 10 } else { 64 });
        let mut v = vec![];
        loop {
            let at = v.len();
            v.resize(k, 0);
            let _ = vm.ext.files.read(fd, &mut v[at..], Some(p + at as u64), &mut |_| {});
            if k == all || !crate::gfx::image::maybe(&v) || bounds(vm, a.r(2)) && crate::gfx::image::info(&v).is_some() { break; }
            k = if bounds(vm, a.r(2)) { (k * 4).min(all) } else { all };
        }
        if let Some(c) = copy { let _ = vm.ext.files.close(c); }
        decode_opts(vm, v.into(), a.r(2), a.r(1))
    });
    n.n("nativeDecodeStream", |vm, a| {
        again!(vm, a.r(3), a.r(2));
        // collect the stream through Java, then decode
        fn step(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
            // st: stream, buf, pad, opts, acc handle lo, hi
            let acc = unsafe { &mut *((st[4] as u64 | (st[5] as u64) << 32) as usize as *mut Vec<u8>) };
            let n = match r { Ok(v) => v as i32, Err(_) => -1 };
            if n > 0 { let b = vm.heap.bytes(st[1]); acc.extend_from_slice(&b[..b.len().min(n as usize)]); }
            // who asks for the size does not need the rest of the stream
            let known = n > 0 && acc.len() >= 32768 && (acc.len() / 16384).is_power_of_two() && bounds(vm, st[3]) && crate::gfx::image::info(acc).is_some();
            if n < 0 || known || !crate::gfx::image::maybe(acc) { let d = unsafe { *Box::from_raw(acc) }; return decode_opts(vm, d.into(), st[3], st[2]); }
            let c = vm.boot("Ljava/io/InputStream;");
            let m = vm.method(c, "read", "([BII)I");
            let m = vm.select(vm.heap.class_of(st[0]), m);
            Err(Trap::call(m, &[st[0], st[1], 0, vm.heap.len(st[1])]).then(step, st, 0b1111).catching())
        }
        let buf = if a.r(1) != 0 && vm.heap.len(a.r(1)) >= 1024 { a.r(1) } else { vm.heap.new_arr(vm.k.b_arr, 16384) };
        let h = crate::handle(Vec::<u8>::new());
        step(vm, &[a.r(0), buf, a.r(2), a.r(3), h as u32, (h >> 32) as u32], Ok(0))
    });
    n.class("Landroid/graphics/NinePatch;");
    n.n("isNinePatchChunk", |vm, a| Ok((a.r(0) != 0 && vm.heap.len(a.r(0)) >= 32 && vm.heap.r8(a.r(0), 8) != 0xff) as u64));
    n.n("validateNinePatchChunk", |vm, a| { if a.r(0) == 0 { return err("Ljava/lang/NullPointerException;", "chunk == null"); } let v = vm.heap.bytes(a.r(0)).to_vec(); if !np_ok(&v) { return err("Ljava/lang/RuntimeException;", "Array too small for chunk."); } Ok(crate::handle(v)) });
    n.n("nativeFinalize", |_, a| { crate::free::<Vec<u8>>(a.j(0)); Ok(0) });
    n.n("nativeGetTransparentRegion", |_, _| Ok(0));
    n.class("Landroid/graphics/Color;");
    n.n("nativeRGBToHSV", |vm, a| { let (r, g, b) = (a.i(0) as f32 / 255., a.i(1) as f32 / 255., a.i(2) as f32 / 255.); let (mx, mn) = (r.max(g).max(b), r.min(g).min(b)); let d = mx - mn; let h = if d == 0. { 0. } else if mx == r { 60. * ((g - b) / d).rem_euclid(6.) } else if mx == g { 60. * ((b - r) / d + 2.) } else { 60. * ((r - g) / d + 4.) }; for (i, v) in [h, if mx == 0. { 0. } else { d / mx }, mx].iter().enumerate() { fset(vm, a.r(3), i as u32, *v); } Ok(0) });
    n.n("nativeHSVToColor", |vm, a| { let v = far(vm, a.r(1)); let (h, s, l) = (v[0].rem_euclid(360.) / 60., v[1].clamp(0., 1.), v[2].clamp(0., 1.)); let f = |n: f32| { let k = (n + h) % 6.; l - l * s * k.min(4. - k).clamp(0., 1.) }; let q = |v: f32| (v * 255. + 0.5) as u32; Ok(((a.u(0) & 255) << 24 | q(f(5.)) << 16 | q(f(3.)) << 8 | q(f(1.))) as u64) });

    // ---- RenderNode ----
    n.class("Landroid/graphics/RenderNode;");
    fn nd(a: A) -> std::cell::RefMut<'static, Node> { node(a.j(0)).borrow_mut() }
    n.n("nCreate", |_, _| Ok(crate::handle(Rc::new(RefCell::new(Node::new(""))))));
    n.n("nGetNativeFinalizer", |_, _| Ok(crate::finalizer::<Rc<RefCell<Node>>>()));
    n.n("nGetUniqueId", |_, a| Ok(nd(a).id));
    n.n("nSetDisplayList", |vm, a| { let mut n = nd(a); n.valid = a.j(2) != 0; let ops = if n.valid { *unsafe { Box::from_raw(a.j(2) as usize as *mut Vec<Op>) } } else { vec![] }; crate::gfx::damage::replaced(&mut n, Rc::new(ops), vm.ext.fw.screen.round); Ok(0) });
    n.n("nIsValid", |_, a| Ok(nd(a).valid as u64));
    for s in ["nOutput", "nRequestPositionUpdates", "nSetProjectBackwards", "nSetProjectionReceiver", "nSetUsageHint"] { n.n(s, |_, _| Ok(0)); }
    n.n("nGetUsageSize", |_, a| Ok(std::mem::size_of::<Node>() as u64 + nd(a).ops.len() as u64 * 64));
    n.n("nGetAllocatedSize", |_, a| Ok(std::mem::size_of::<Node>() as u64 + nd(a).ops.len() as u64 * 64));
    macro_rules! prop { ($g:expr, $s:expr, $f:ident, F) => { n.n($g, |_, a| Ok(nd(a).$f.to_bits() as u64)); n.n($s, |_, a| { let mut n = nd(a); let v = a.f(2); let c = n.$f != v; n.$f = v; Ok(c as u64) }); };
        ($g:expr, $s:expr, $f:ident, I) => { n.n($g, |_, a| Ok(nd(a).$f as u32 as u64)); n.n($s, |_, a| { let mut n = nd(a); let v = a.i(2); let c = n.$f != v; n.$f = v; Ok(c as u64) }); };
        ($g:expr, $s:expr, $f:ident, Z) => { n.n($g, |_, a| Ok(nd(a).$f as u64)); n.n($s, |_, a| { let mut n = nd(a); let v = a.z(2); let c = n.$f != v; n.$f = v; Ok(c as u64) }); } }
    prop!("nGetAlpha", "nSetAlpha", alpha, F); prop!("nGetElevation", "nSetElevation", elev, F); prop!("nGetTranslationX", "nSetTranslationX", tx, F); prop!("nGetTranslationY", "nSetTranslationY", ty, F); prop!("nGetTranslationZ", "nSetTranslationZ", tz, F);
    prop!("nGetRotation", "nSetRotation", rot, F); prop!("nGetRotationX", "nSetRotationX", rx, F); prop!("nGetRotationY", "nSetRotationY", ry, F); prop!("nGetScaleX", "nSetScaleX", sx, F); prop!("nGetScaleY", "nSetScaleY", sy, F); prop!("nGetCameraDistance", "nSetCameraDistance", cam, F);
    prop!("nGetLeft", "nSetLeft", l, I); prop!("nGetTop", "nSetTop", t, I); prop!("nGetRight", "nSetRight", r, I); prop!("nGetBottom", "nSetBottom", b, I);
    prop!("nGetClipToBounds", "nSetClipToBounds", clip, Z); prop!("nGetClipToOutline", "nSetClipToOutline", clip_outline, Z); prop!("nHasOverlappingRendering", "nSetHasOverlappingRendering", overlap, Z);
    n.n("nSetLeftTopRightBottom", |_, a| { let mut n = nd(a); let v = (a.i(2), a.i(3), a.i(4), a.i(5)); let c = (n.l, n.t, n.r, n.b) != v; n.l = v.0; n.t = v.1; n.r = v.2; n.b = v.3; Ok(c as u64) });
    n.n("nOffsetLeftAndRight", |_, a| { let mut n = nd(a); n.l += a.i(2); n.r += a.i(2); Ok(1) });
    n.n("nOffsetTopAndBottom", |_, a| { let mut n = nd(a); n.t += a.i(2); n.b += a.i(2); Ok(1) });
    n.n("nGetWidth", |_, a| { let n = nd(a); Ok((n.r - n.l) as u32 as u64) });
    n.n("nGetHeight", |_, a| { let n = nd(a); Ok((n.b - n.t) as u32 as u64) });
    n.n("nSetPivotX", |_, a| { let mut n = nd(a); let y = n.pv.map_or(n.h() / 2., |p| p.1); n.pv = Some((a.f(2), y)); Ok(1) });
    n.n("nSetPivotY", |_, a| { let mut n = nd(a); let x = n.pv.map_or(n.w() / 2., |p| p.0); n.pv = Some((x, a.f(2))); Ok(1) });
    n.n("nGetPivotX", |_, a| { let n = nd(a); Ok(n.pv.map_or(n.w() / 2., |p| p.0).to_bits() as u64) });
    n.n("nGetPivotY", |_, a| { let n = nd(a); Ok(n.pv.map_or(n.h() / 2., |p| p.1).to_bits() as u64) });
    n.n("nIsPivotExplicitlySet", |_, a| Ok(nd(a).pv.is_some() as u64));
    n.n("nResetPivot", |_, a| { nd(a).pv = None; Ok(1) });
    n.n("nHasIdentityMatrix", |_, a| Ok((nd(a).matrix() == Matrix::ID) as u64));
    n.n("nGetTransformMatrix", |_, a| { *mx(a.j(2)) = nd(a).matrix(); Ok(0) });
    n.n("nGetInverseTransformMatrix", |_, a| { *mx(a.j(2)) = nd(a).matrix().invert().unwrap_or_default(); Ok(0) });
    n.n("nSetStaticMatrix", |_, a| { nd(a).stat = if a.j(2) == 0 { None } else { Some(*mx(a.j(2))) }; Ok(1) });
    n.n("nSetAnimationMatrix", |_, a| { nd(a).anim = if a.j(2) == 0 { None } else { Some(*mx(a.j(2))) }; Ok(1) });
    n.n("nGetAnimationMatrix", |_, a| match nd(a).anim { Some(m) => { *mx(a.j(2)) = m; Ok(1) } None => Ok(0) });
    n.n("nSetClipBounds", |_, a| { nd(a).clipr = Some(IRect::new(a.i(2), a.i(3), a.i(4), a.i(5))); Ok(1) });
    n.n("nSetClipBoundsEmpty", |_, a| { nd(a).clipr = None; Ok(1) });
    n.n("nSetLayerType", |_, a| { let mut n = nd(a); let c = n.layer != a.i(2) as u8; n.layer = a.i(2) as u8; Ok(c as u64) });
    n.n("nGetLayerType", |_, a| Ok(nd(a).layer as u64));
    n.n("nSetLayerPaint", |_, a| { nd(a).lpaint = osnap(a.j(2)); Ok(1) });
    n.n("nSetOutlineRoundRect", |_, a| { nd(a).outline = Outline::Round(IRect::new(a.i(2), a.i(3), a.i(4), a.i(5)), a.f(6), a.f(7)); Ok(1) });
    n.n("nSetOutlinePath", |_, a| { nd(a).outline = Outline::Path(Rc::new(path(a.j(2)).clone()), a.f(4)); Ok(1) });
    n.n("nSetOutlineEmpty", |_, a| { nd(a).outline = Outline::Empty; Ok(1) });
    n.n("nSetOutlineNone", |_, a| { nd(a).outline = Outline::None; Ok(1) });
    n.n("nHasShadow", |_, a| { let n = nd(a); Ok((n.z() > 0. && !matches!(n.outline, Outline::None | Outline::Empty)) as u64) });
    n.n("nSetRevealClip", |_, a| { nd(a).reveal = if a.z(2) { Some((a.f(3), a.f(4), a.f(5))) } else { None }; Ok(1) });
    n.n("nGetAmbientShadowColor", |_, a| Ok(nd(a).shc.0 as u64));
    n.n("nSetAmbientShadowColor", |_, a| { nd(a).shc.0 = a.u(2); Ok(1) });
    n.n("nGetSpotShadowColor", |_, a| Ok(nd(a).shc.1 as u64));
    n.n("nSetSpotShadowColor", |_, a| { nd(a).shc.1 = a.u(2); Ok(1) });
    // (nothing is made dark by itself here)
    prop!("nGetAllowForceDark", "nSetAllowForceDark", dark, Z);
}
/// Boolean operation on filled paths: 0 difference, 1 intersect, 2 union, 3 xor, 4 reverse difference.
fn path_op(x: &Path, y: &Path, op: i32) -> Path {
    if let (Some(a), Some(b)) = (x.as_rect(), y.as_rect()) { if op == 1 { let mut p = Path::default(); let r = a.sect(&b); if !r.empty() { p.rect(&r, true); } return p; } }
    let (bx, by) = (x.bounds(), y.bounds());
    if op == 0 && bx.sect(&by).empty() { return x.clone(); }
    if op == 1 && bx.sect(&by).empty() { return Path::default(); }
    // Compose finds out with a square of a hundredth of a pixel whether somebody has touched a shape: a point, and too small for what follows
    if op == 1 { for (p, q, r) in [(x, y, &by), (y, x, &bx)] { if r.w() < 0.25 && r.h() < 0.25 { return if p.contains((r.l + r.r) / 2., (r.t + r.b) / 2.) { q.clone() } else { Path::default() }; } } }
    if op == 2 { let mut p = x.clone(); p.add(y, &Matrix::ID); p.even_odd = false; return p; }
    if op == 3 { let mut p = x.clone(); p.add(y, &Matrix::ID); p.even_odd = true; return p; }
    // difference of a shape and one fully inside it: even-odd is exact
    let inside = |o: &Rect, i: &Rect| o.l <= i.l && o.t <= i.t && o.r >= i.r && o.b >= i.b;
    if op == 0 && inside(&bx, &by) { let mut p = x.clone(); p.add(y, &Matrix::ID); p.even_odd = true; return p; }
    if op == 4 && inside(&by, &bx) { let mut p = y.clone(); p.add(x, &Matrix::ID); p.even_odd = true; return p; }
    // otherwise trace scanline runs at quarter-pixel height
    let u = if op == 1 { bx.sect(&by) } else { bx.union(&by) };
    let s = 4.;
    let m = Matrix::scale(s, s);
    let clip = IRect::of(&m.map_rect(&u));
    if clip.w() as i64 * clip.h() as i64 > 16 << 20 { return x.clone(); }
    let (a, b) = (crate::gfx::raster::Mask::of(&x.flatten(&m, 0.3), x.even_odd, &clip), crate::gfx::raster::Mask::of(&y.flatten(&m, 0.3), y.even_odd, &clip));
    let mut p = Path::default();
    for yy in clip.t..clip.b {
        let mut st = None;
        for xx in clip.l..=clip.r {
            let (i, j) = (a.at(xx, yy) > 127, b.at(xx, yy) > 127);
            let on = xx < clip.r && match op { 0 => i && !j, 1 => i && j, _ => j && !i };
            match (on, st) { (true, None) => st = Some(xx), (false, Some(q)) => { p.rect(&Rect::new(q as f32 / s, yy as f32 / s, xx as f32 / s, (yy + 1) as f32 / s), true); st = None; } _ => {} }
        }
    }
    p
}
