//! FFmpeg inside of apps. A player that brings FFmpeg along decodes H.264 with ARM code of its
//! own: slow here, and on several threads that all keep pictures. FFmpeg finds its decoders in a
//! table, so the entry for H.264 is changed to lead to the decoder of this runtime. Everything
//! else stays the library's: packets, buffers, time stamps, the other codecs.
//!
//! Known: libavcodec 57 (FFmpeg 3.1 to 3.4) as it is published, and a version of it that players
//! bring along, whose AVCodecContext has 16 more bytes near the start.
use super::hle::{self, g_alloc, Table};
use super::proc::*;
use crate::h264::{Decoder, Shot};
use crate::vm::*;
use std::rc::Rc;

/// A library that has been mapped but not used yet: where avcodec_open2 starts, what was there, where
/// av_buffer_create is and whose file it is.
pub struct Lib { open: u64, first: u32, create: u64, path: String }
const H264: u32 = 28;
const NONE: i64 = i64::MIN;
const EAGAIN: u64 = -11i32 as u32 as u64;
// AVCodec
const C_CAPS: u64 = 24;
const C_PRIV: u64 = 96;
const C_INIT: u64 = 144;
const C_DECODE: u64 = 168;
const C_CLOSE: u64 = 176;
const C_FLUSH: u64 = 216;
/// FF_CODEC_CAP frame and slice threads
const THREADS: u32 = 3 << 12;

struct Ctx264 { d: Decoder, nal: usize, busy: bool, info: Vec<(i64, i64, i64, u32)>, next: Option<Rc<Shot>> }

/// A segment of a file was mapped at `va`: is it the code of an FFmpeg we know?
pub fn mapped(vm: &mut Vm, va: u64, off: u64, path: &str) {
    let d = match vm.ext.files.map_file(path) { Some(d) => d, None => return };
    // any file can have such a name, and in an archive it does not begin with the library
    if d.len() < 64 || d[..4] != *b"\x7fELF" { return; }
    let find = || {
        let ph = r64_(d, 32) as usize;
        let n = u16::from_le_bytes([d[56], d[57]]) as usize;
        let seg = (0..n).map(|i| ph + i * 56).find(|p| r32_(d, *p) == 1 && r64_(d, p + 8) & !4095 == off)?;
        let delta = va.wrapping_sub(r64_(d, seg + 16) & !4095);
        let to_file = |v: u64| v.wrapping_sub(r64_(d, seg + 16)).wrapping_add(r64_(d, seg + 8)) as usize;
        let (mut open, mut ver, mut create) = (0, 0, 0);
        for (name, v, _, _) in hle::exports(d) { match &name[..] { "avcodec_open2" => open = v, "avcodec_version" => ver = v, "av_buffer_create" => create = v, _ => {} } }
        if open == 0 || ver == 0 || create == 0 { return None; }
        // mov w0, #low; movk w0, #high, lsl 16
        let (a, b) = (r32_(d, to_file(ver)), r32_(d, to_file(ver).wrapping_add(4)));
        if a >> 21 != 0x5280_0000 >> 21 || b >> 21 != 0x72a0_0000 >> 21 || b >> 5 & 0xffff != 57 { return None; }
        Some((open.wrapping_add(delta), create.wrapping_add(delta)))
    };
    let open = find();
    vm.host.forget(d);
    if let Some((open, create)) = open {
        let first = r32(open);
        patch(vm, open, &[hle::hlt(hle::id("<ffmpeg open>").unwrap())]);
        vm.proc().ff.push(Lib { open, first, create, path: path.into() });
    }
}
fn r32_(d: &[u8], o: usize) -> u32 { d.get(o..o.saturating_add(4)).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())) }
fn r64_(d: &[u8], o: usize) -> u64 { d.get(o..o.saturating_add(8)).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap())) }

/// First use of avcodec_open2: change the table, put the function back the way it was and run it.
fn open(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let at = c.cpu.pc - 4;
    let k = match vm.proc().ff.iter().position(|l| l.open == at) { Some(k) => k, None => return Ok(0) };
    let l = vm.proc().ff.remove(k);
    let segs: Vec<(u64, u64)> = vm.proc().maps.iter().filter(|m| m.2 == l.path).map(|m| (m.0, m.1)).collect();
    let (lo, hi) = (segs.iter().map(|s| s.0).min().unwrap_or(0), segs.iter().map(|s| s.1).max().unwrap_or(0));
    let mut found = 0;
    for (a, b) in segs {
        let mut p = a;
        while p + 240 <= b {
            let n = r64(p);
            if n > lo && n + 5 < hi && r64(p + 16) == (H264 as u64) << 32 && r32(n) == 0x3436_3268 && sl(n + 4, 1)[0] == 0 && r32(p + C_CAPS) & 2 != 0 && r32(p + C_PRIV) > 4096 && [C_INIT, C_DECODE, C_CLOSE].iter().all(|o| { let f = r64(p + o); f > lo && f < hi }) { found = p; }
            p += 8;
        }
    }
    if found != 0 {
        let glue = g_alloc(GLUE.len() as u64 * 4, 16);
        for (i, w) in GLUE.iter().enumerate() { w32(glue + i as u64 * 4, *w); }
        let stubs = vm.proc().stubs;
        let f = |n: &str| stubs + hle::id(n).unwrap() as u64 * 8;
        for (i, a) in [f("<ffmpeg take>"), f("<ffmpeg args>"), l.create, f("<ffmpeg give>")].iter().enumerate() { w64(glue + 0x78 + i as u64 * 8, *a); }
        let (init, close, flush) = (f("<ffmpeg init>"), f("<ffmpeg close>"), f("<ffmpeg flush>"));
        let pg = found & !4095;
        vm.ext.files.fs.mprotect(pg, (found + 232 - pg + 4095 & !4095) as usize, 3);
        w32(found + C_CAPS, r32(found + C_CAPS) & !THREADS);
        w64(found + C_INIT, init);
        w64(found + C_DECODE, glue);
        w64(found + C_CLOSE, close);
        w64(found + C_FLUSH, flush);
        vm.log(4, "native", &format!("H.264 of {} is ours", l.path.rsplit('/').next().unwrap_or("")));
    }
    patch(vm, at, &[l.first]);
    Err(Trap::Yield)
}

/// How far the fields of this AVCodecContext are from where they are published.
fn shift(av: u64) -> u64 { if r32(av + 56) == H264 { 0 } else { 16 } }
fn slot(av: u64) -> u64 { let s = shift(av); r64(av + 72 + s) + r32(r64(av + 16 + s) + C_PRIV) as u64 - 8 }
fn of(av: u64) -> Option<&'static mut Ctx264> { let p = r64(slot(av)); if p == 0 { None } else { Some(unsafe { &mut *(p as usize as *mut Ctx264) }) } }
fn init(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let av = c.cpu.x[0];
    let s = shift(av);
    let mut x = Ctx264 { d: Decoder::new(), nal: 0, busy: false, info: vec![], next: None };
    let (e, n) = (r64(av + 128 + s), r32(av + 136 + s) as u64);
    if e != 0 && n >= 7 {
        let d: &[u8] = sl(e, n);
        if d[0] == 1 {
            let (nal, o) = crate::h264::config(d);
            x.nal = nal;
            x.d.push(&o, 0);
        } else { x.d.push(d, 0); }
        x.d.work(1);
        size(av, s, &x.d);
    }
    w64(slot(av), Box::into_raw(Box::new(x)) as usize as u64);
    w32(av + 176 + s, 0); // YUV 4:2:0
    vm.log(3, "native", "H.264 decoder for FFmpeg");
    Ok(0)
}
fn size(av: u64, s: u64, d: &Decoder) {
    if let Some((w, h, c)) = d.size() { for (o, v) in [(156, c[2]), (160, c[3]), (164, w), (168, h)] { w32(av + o + s, v as u32); } }
}
/// decode(context, frame, got, packet), first half: 1 when there is a picture, described in the frame.
fn take(vm: &mut Vm, c: &mut Ctx) -> NRes {
    vm.hurry(-6);
    let (av, fr, got, pk) = (c.cpu.x[0], c.cpu.x[1], c.cpu.x[2], c.cpu.x[3]);
    let x = match of(av) { Some(x) => x, None => return Ok(EAGAIN) };
    let s = shift(av);
    if !x.busy {
        w32(got, 0);
        let (d, n) = (r64(pk + 24), r32(pk + 32) as u64);
        if d == 0 || n == 0 { x.d.drain(); } else {
            let d: &[u8] = sl(d, n);
            let mut t = r64(pk + 8) as i64;
            if t == NONE { t = r64(pk + 16) as i64; }
            x.info.push((t, r64(pk + 64) as i64, r64(pk + 72) as i64, n as u32));
            if x.info.len() > 64 { x.info.remove(0); }
            // a stream can change from one form to the other
            if x.nal > 0 && !(d.len() > 4 && d[..4] == [0, 0, 0, 1]) { x.d.push(&crate::h264::start_codes(d, x.nal), t); } else { x.d.push(d, t); }
        }
        x.busy = true;
    }
    if !x.d.work(300) { return Err(Trap::Yield); }
    x.busy = false;
    let f = match x.d.frame() { Some(f) => f, None => return Ok(0) };
    let [_, _, w, h] = f.crop;
    size(av, s, &x.d);
    for (o, v) in [(156, w), (160, h)] { w32(av + o + s, v as u32); }
    for (o, v) in [(104, w as u32), (108, h as u32), (116, 0), (120, f.key as u32), (124, if f.key { 1 } else { 2 }), (392, r32(av + 448 + s)), (388, r32(av + 444 + s)), (396, r32(av + 452 + s)), (384, if f.full { 2 } else { r32(av + 456 + s) })] { w32(fr + o, v); }
    w64(fr + 128, r64(av + 272 + s));
    for o in [136, 144] { w64(fr + o, f.pts as u64); }
    if let Some(k) = x.info.iter().position(|i| i.0 == f.pts) { let i = x.info.remove(k); w64(fr + 424, i.1 as u64); w64(fr + 416, i.2 as u64); w32(fr + 448, i.3); }
    x.next = Some(f);
    Ok(1)
}
/// (data, size, free, opaque, read only) for av_buffer_create: the app sees the picture where the decoder made it.
fn args(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let f = match of(c.cpu.x[0]).and_then(|x| x.next.clone()) { Some(f) => f, None => return Ok(0) };
    // without a place for what is not there yet, it has to be there now
    if f.at() == 0 { f.look(); }
    let d = f.at() as u64;
    c.cpu.x[1] = f.bytes() as u64;
    c.cpu.x[2] = vm.proc().stubs + hle::id("<ffmpeg free>").unwrap() as u64 * 8;
    c.cpu.x[3] = Box::into_raw(Box::new(f)) as usize as u64;
    c.cpu.x[4] = 1;
    Ok(d)
}
/// The second half: (context, frame, got, buffer).
fn give(_: &mut Vm, c: &mut Ctx) -> NRes {
    let (av, fr, got, buf) = (c.cpu.x[0], c.cpu.x[1], c.cpu.x[2], c.cpu.x[3]);
    let f = match of(av).and_then(|x| x.next.take()) { Some(f) => f, None => return Ok(0) };
    if buf == 0 { return Ok(-12i32 as u32 as u64); }
    let [l, t, _, _] = f.crop;
    for k in 0..3u64 {
        let z = (k > 0) as usize;
        let (b, st) = f.plane(k as usize);
        w64(fr + k * 8, (f.at() + b + (t >> z) * st + (l >> z)) as u64);
        w32(fr + 64 + k * 4, st as u32);
    }
    w64(fr + 96, fr);
    w64(fr + 288, buf);
    w32(got, 1);
    Ok(0)
}
pub fn functions(r: &mut dyn Table) {
    r.f("<ffmpeg open>", open);
    r.f("<ffmpeg init>", init);
    r.f("<ffmpeg take>", take);
    r.f("<ffmpeg args>", args);
    r.f("<ffmpeg free>", |_, c| { unsafe { drop(Box::from_raw(c.cpu.x[0] as usize as *mut Rc<Shot>)) } Ok(0) });
    r.f("<ffmpeg give>", give);
    r.f("<ffmpeg close>", |_, c| { let p = slot(c.cpu.x[0]); let b = r64(p); if b != 0 { w64(p, 0); unsafe { drop(Box::from_raw(b as usize as *mut Ctx264)) } } Ok(0) });
    r.f("<ffmpeg flush>", |_, c| { if let Some(x) = of(c.cpu.x[0]) { x.d.flush(); x.busy = false; x.next = None; x.info.clear(); } Ok(0) });
}
/// decode(context, frame, got, packet): take, av_buffer_create, give; the packet's size is the
/// answer. The addresses of what it calls follow the code.
const GLUE: [u32; 38] = [
    0xa9bc7bfd, 0x910003fd, 0xa90153f3, 0xa9025bf5, 0xaa0003f3, 0xaa0103f4, 0xaa0203f5, 0xb9402076, 0x580002c9, 0xd63f0120, 0x340001c0, 0x37f801c0, 0xaa1303e0, 0x58000269, 0xd63f0120, 0x58000269, 0xd63f0120, 0xaa0003e3, 0xaa1303e0, 0xaa1403e1,
    0xaa1503e2, 0x580001e9, 0xd63f0120, 0x37f80040, 0x2a1603e0, 0xa9425bf5, 0xa94153f3, 0xa8c47bfd, 0xd65f03c0, 0xd503201f, 0, 0, 0, 0, 0, 0, 0, 0,
];
