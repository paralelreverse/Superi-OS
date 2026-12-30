//! Sounds of files: decoders for java/tinydroid/Tune.java, which MediaPlayer and MediaExtractor use, and
//! SoundPool and ToneGenerator, which are here altogether.
use super::audio::{Pcm, Voice};
use super::os::{wake_looper, Cb};
use crate::heap::Ref;
use crate::natives::io::fd_int;
use crate::sound::*;
use crate::vm::*;
use std::rc::Rc;

/// A part of an open file
struct Part<'a> { f: &'a mut crate::vfs::Files, fd: i32, off: u64, len: u64 }
impl Src for Part<'_> {
    fn read(&mut self, at: u64, b: &mut [u8]) -> usize {
        let n = b.len().min(self.len.saturating_sub(at) as usize);
        let mut k = 0;
        while k < n { match self.f.read(self.fd, &mut b[k..n], Some(self.off + at + k as u64), &mut |_| {}) { Ok(Some(r)) if r > 0 => k += r, _ => break } }
        k
    }
}
pub struct Tune { fd: i32, off: u64, len: u64, d: Box<dyn Decoder>, out: Vec<i16>, at: usize, raw: Vec<u8>, pos: u64 }
impl Tune {
    /// Keeps the file open by itself
    pub fn open(vm: &mut Vm, fd: i32, off: u64, len: u64) -> Option<Tune> {
        let f = vm.ext.files.get(fd).ok()?;
        let fd = vm.ext.files.add_fd(f);
        let r = open(&mut Part { f: &mut vm.ext.files, fd, off, len }, len);
        match r { Some(d) => Some(Tune { fd, off, len, d, out: vec![], at: 0, raw: vec![], pos: 0 }), None => { let _ = vm.ext.files.close(fd); None } }
    }
    /// More than two channels become two.
    pub fn info(&self) -> Info { let i = self.d.info(); Info { ch: i.ch.min(2), ..i } }
    pub fn close(self, vm: &mut Vm) { let _ = vm.ext.files.close(self.fd); }
    /// More samples into `out`, which is emptied first. False: that was all.
    pub fn next(&mut self, vm: &mut Vm, out: &mut Vec<i16>) -> bool {
        out.clear();
        let mut s = Part { f: &mut vm.ext.files, fd: self.fd, off: self.off, len: self.len };
        while out.is_empty() { if !self.d.next(&mut s, out) { return false; } }
        let ch = self.d.info().ch as usize;
        if ch > 2 {
            // the middle on both sides, what is behind a little less, no bass of its own
            for f in 0..out.len() / ch {
                let x = |i: usize| if i < ch { out[f * ch + i] as i32 } else { 0 };
                let (mid, (bl, br)) = if ch == 4 { (0, (x(2), x(3))) } else { (x(2), if ch == 5 { (x(3), x(4)) } else { (x(4), x(5)) }) };
                let (l, r) = (x(0) + (mid + bl) * 7 / 10, x(1) + (mid + br) * 7 / 10);
                out[f * 2] = (l * 6 / 10).clamp(-32768, 32767) as i16;
                out[f * 2 + 1] = (r * 6 / 10).clamp(-32768, 32767) as i16;
            }
            out.truncate(out.len() / ch * 2);
        }
        true
    }
    pub fn seek(&mut self, vm: &mut Vm, frame: u64) -> u64 { self.out.clear(); self.at = 0; self.pos = self.d.seek(&mut Part { f: &mut vm.ext.files, fd: self.fd, off: self.off, len: self.len }, frame); self.pos }
    /// Everything, up to `most` samples, in one or two channels
    pub fn all(mut self, vm: &mut Vm, most: usize) -> (Pcm, u32) {
        let i = self.info();
        let ch = i.ch as usize;
        let (mut v, mut out) = (Vec::with_capacity((i.frames as usize * ch).min(most)), vec![]);
        while v.len() < most && self.next(vm, &mut out) { v.extend_from_slice(&out); }
        v.truncate(most);
        v.shrink_to_fit();
        self.close(vm);
        (Pcm { ch, v }, i.rate)
    }
}
/// A decoder for packets that somebody else has found: what MediaCodec is for sound
struct Packets { d: Kind, out: Vec<i16>, rate: u32, ch: u32 }
enum Kind { Raw, Mp3(Option<mp3::Mp3>), Vorbis(vorbis::Vorbis), Flac(flac::Flac), Opus(Box<opus::Opus>), Aac(Option<super::media::Aac>) }
impl Packets {
    fn new(mime: &str, rate: u32, ch: u32, a: &[u8], b: &[u8]) -> Option<Packets> {
        let d = match mime {
            "audio/raw" => Kind::Raw,
            "audio/mpeg" => Kind::Mp3(None),
            "audio/vorbis" => Kind::Vorbis(vorbis::Vorbis::new(a, b)?),
            "audio/opus" => Kind::Opus(Box::new(if a.is_empty() { opus::Opus::plain(ch as usize) } else { opus::Opus::new(a)? })),
            "audio/flac" => Kind::Flac(flac::Flac::new(a)?),
            "audio/mp4a-latm" => Kind::Aac(if a.is_empty() { None } else { Some(super::media::Aac::new(a)?) }),
            _ => return None,
        };
        Some(Packets { d, out: vec![], rate, ch })
    }
    fn packet(&mut self, mut p: &[u8]) {
        self.out.clear();
        match &mut self.d {
            Kind::Raw => self.out.extend(p.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]))),
            Kind::Mp3(m) => { if m.is_none() { *m = mp3::Mp3::loose(p); } if let Some(m) = m { m.packet(p, &mut self.out); (self.rate, self.ch) = (m.info().rate, m.info().ch); } }
            Kind::Opus(o) => {
                o.block(p, &mut self.out);
                (self.rate, self.ch) = (48000, o.info().ch);
                // what stands before the beginning is not to be heard
                let k = (o.ahead * self.ch as u64).min(self.out.len() as u64);
                self.out.drain(..k as usize);
                o.ahead -= k / self.ch as u64;
            }
            Kind::Flac(f) => { while let Some(n) = f.frame(p, &mut self.out) { p = &p[n..]; } (self.rate, self.ch) = (f.info().rate, f.info().ch); }
            // Android has a number behind each packet
            Kind::Vorbis(v) => { v.block(&p[..p.len().saturating_sub(4)], &mut self.out); (self.rate, self.ch) = (v.info().rate, v.info().ch); }
            Kind::Aac(d) => {
                // with a header of its own for each frame, or without
                while p.len() > 1 {
                    let mut n = p.len();
                    if p[0] == 0xff && p[1] & 0xf6 == 0xf0 && p.len() > 9 {
                        n = ((p[3] as usize & 3) << 11 | (p[4] as usize) << 3 | p[5] as usize >> 5).clamp(7, p.len());
                        if d.is_none() { let (o, i, c) = ((p[2] >> 6) + 1, p[2] >> 2 & 15, (p[2] & 1) << 2 | p[3] >> 6); *d = super::media::Aac::new(&[o << 3 | i >> 1, i << 7 | c << 3]); }
                        let head = if p[1] & 1 == 0 { 9 } else { 7 };
                        if let Some(d) = d { aac(d, &p[head.min(n)..n], &mut self.out); }
                    } else if let Some(d) = d { aac(d, p, &mut self.out); }
                    p = &p[n..];
                }
                if let Some(d) = d { (self.rate, self.ch) = (d.rate, d.ch); }
            }
        }
    }
    fn reset(&mut self) { self.out.clear(); match &mut self.d { Kind::Raw | Kind::Flac(_) => {} Kind::Opus(o) => o.reset(), Kind::Mp3(m) => { if let Some(m) = m { m.reset(); } } Kind::Vorbis(v) => v.reset(), Kind::Aac(d) => { if let Some(d) = d { d.reset(); } } } }
}
fn aac(d: &mut super::media::Aac, p: &[u8], out: &mut Vec<i16>) { let n = out.len(); out.resize(n + 4096, 0); let k = d.decode(p, &mut out[n..]); out.truncate(n + k); }
fn packets(h: i64) -> &'static mut Packets { unsafe { &mut *(h as usize as *mut Packets) } }
fn tune(h: i64) -> &'static mut Tune { unsafe { &mut *(h as usize as *mut Tune) } }

// ---- SoundPool ----
struct Stream { id: i32, sample: i32, v: Voice, prio: i32, vol: (f32, f32), rate: u32, paused: bool, auto: bool }
#[derive(Default)]
struct Pool { most: usize, samples: Vec<(i32, Rc<Pcm>, u32)>, streams: Vec<Stream>, ids: (i32, i32), me: u32, mute: bool }
/// Samples of one sound: a phone has a megabyte for each.
const MOST: usize = 1 << 19;
fn pool(vm: &Vm, a: A) -> Option<&'static mut Pool> { let h = vm.get_field(a.r(0), "mNativeContext"); if h == 0 { None } else { Some(unsafe { &mut *(h as usize as *mut Pool) }) } }
impl Pool {
    fn tidy(&mut self, vm: &mut Vm) { let mut i = 0; while i < self.streams.len() { if self.streams[i].v.over() { self.streams.remove(i).v.close(vm); } else { i += 1; } } }
    fn of(&mut self, id: i32) -> Option<&mut Stream> { self.streams.iter_mut().find(|s| s.id == id) }
    fn stop(&mut self, vm: &mut Vm, id: i32) { if let Some(i) = self.streams.iter().position(|s| s.id == id) { self.streams.remove(i).v.close(vm); } }
}

// ---- ToneGenerator ----
/// What a kind of tone consists of: frequencies, then how long it sounds and pauses in ms, and how often (0: for ever)
fn tone(kind: i32) -> (Vec<f32>, u32, u32, u32) {
    let keys = |k: usize| { let (r, c) = [(3, 1), (0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2), (3, 0), (3, 2), (0, 3), (1, 3), (2, 3), (3, 3)][k]; vec![[697., 770., 852., 941.][r], [1209., 1336., 1477., 1633.][c]] };
    match kind {
        0..=15 => (keys(kind as usize), 1000, 0, 0),
        16 => (vec![425.], 1000, 0, 0),
        17 => (vec![425.], 500, 500, 0),
        18 => (vec![425.], 200, 200, 0),
        19 => (vec![1200.], 200, 0, 1),
        20 => (vec![425.], 200, 200, 3),
        21 | 96 => (vec![950., 1400., 1800.], 330, 1000, 0),
        22 => (vec![425.], 200, 600, 2),
        23 => (vec![425.], 1000, 4000, 0),
        24 => (vec![400., 1200.], 35, 0, 1),
        25 => (vec![1200.], 100, 100, 2),
        26 => (vec![300., 400., 500.], 400, 0, 1),
        27 => (vec![400., 1200.], 200, 0, 1),
        28 => (vec![400., 1200.], 35, 200, 2),
        _ => (vec![1000.], 200, 0, 1),
    }
}
struct Tones { vol: f32, v: Option<Voice> }

pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Tune;");
    n.n("open", |vm, a| { let fd = fd_int(vm, a.r(0)); Ok(Tune::open(vm, fd, a.j(1) as u64, a.j(3) as u64).map_or(0, crate::handle)) });
    n.n("close", |vm, a| { let t = *unsafe { Box::from_raw(a.j(0) as usize as *mut Tune) }; t.close(vm); Ok(0) });
    n.n("info", |vm, a| { let i = tune(a.j(0)).info(); Ok(vm.arr_longs(&[i.rate as i64, i.ch as i64, i.frames as i64, i.bits as i64]) as u64) });
    n.n("mime", |vm, a| { let m = tune(a.j(0)).info().mime; Ok(vm.str_new(m) as u64) });
    n.n("place", |_, a| Ok(tune(a.j(0)).d.place()));
    n.n("seek", |vm, a| Ok(tune(a.j(0)).seek(vm, a.j(2).max(0) as u64)));
    n.n("read", |vm, a| {
        let t = tune(a.j(0));
        if t.at >= t.out.len() { let mut o = std::mem::take(&mut t.out); let more = t.next(vm, &mut o); t.out = o; t.at = 0; if !more && t.out.is_empty() { return Ok(-1i64 as u64); } }
        let b = vm.heap.bytes(a.r(2));
        let k = (t.out.len() - t.at).min(b.len() / 2);
        for (o, v) in b.chunks_exact_mut(2).zip(&t.out[t.at..t.at + k]) { o.copy_from_slice(&v.to_le_bytes()); }
        t.at += k;
        Ok(k as u64)
    });

    // packets, or samples if the file has none
    n.n("setup", |vm, a| {
        let t = tune(a.j(0));
        let Some(v) = t.d.setup(&mut Part { f: &mut vm.ext.files, fd: t.fd, off: t.off, len: t.len }) else { return Ok(0) };
        let r: Vec<Ref> = v.iter().map(|b| vm.arr_bytes(b)).collect();
        let c = vm.k.prims[Vm::prim_index(b'B')];
        let c = vm.array_of(c);
        let c = vm.array_of(c);
        Ok(vm.arr_refs(c, &r) as u64)
    });
    n.n("load", |vm, a| {
        let t = tune(a.j(0));
        let i = t.info();
        let at = if a.z(2) { let mut raw = std::mem::take(&mut t.raw); let r = t.d.packet(&mut Part { f: &mut vm.ext.files, fd: t.fd, off: t.off, len: t.len }, &mut raw); t.raw = raw; r } else {
            let mut o = std::mem::take(&mut t.out);
            let more = t.next(vm, &mut o);
            t.raw.clear();
            for v in &o { t.raw.extend_from_slice(&v.to_le_bytes()); }
            let at = t.pos;
            t.pos += o.len() as u64 / i.ch as u64;
            o.clear();
            t.out = o;
            more.then_some(at)
        };
        Ok(match at { Some(p) => p * 1_000_000 / i.rate as u64, None => { t.raw.clear(); u64::MAX } })
    });
    n.n("size", |_, a| Ok(tune(a.j(0)).raw.len() as u64));
    n.n("copy", |_, a| { let t = tune(a.j(0)); unsafe { std::ptr::copy_nonoverlapping(t.raw.as_ptr(), a.j(2) as usize as *mut u8, t.raw.len()); } Ok(0) });
    n.n("start", |vm, a| {
        let mime = vm.str_get(a.r(0));
        let b = |r: Ref| if r == 0 { vec![] } else { vm.heap.bytes(r).to_vec() };
        Ok(Packets::new(&mime, a.u(1), a.u(2), &b(a.r(3)), &b(a.r(4))).map_or(0, crate::handle))
    });
    n.n("packet", |_, a| { let p = packets(a.j(0)); p.packet(unsafe { std::slice::from_raw_parts(a.j(2) as usize as *const u8, a.u(4) as usize) }); Ok(p.out.len() as u64 * 2) });
    n.n("take", |_, a| { let p = packets(a.j(0)); unsafe { std::ptr::copy_nonoverlapping(p.out.as_ptr() as *const u8, a.j(2) as usize as *mut u8, p.out.len() * 2); } Ok(0) });
    n.n("rate", |_, a| Ok(packets(a.j(0)).rate as u64));
    n.n("channels", |_, a| Ok(packets(a.j(0)).ch as u64));
    n.n("restart", |_, a| { packets(a.j(0)).reset(); Ok(0) });
    n.n("stop", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Packets)) } Ok(0) });

    n.class("Landroid/media/SoundPool;");
    n.n("native_setup", |vm, a| {
        let p = Pool { most: a.i(2).clamp(1, 32) as usize, me: vm.global(a.r(1)), ..Default::default() };
        vm.set_field(a.r(0), "mNativeContext", crate::handle(p));
        Ok(0)
    });
    n.n("native_release", |vm, a| {
        if pool(vm, a).is_none() { return Ok(0); }
        let mut p = *unsafe { Box::from_raw(vm.get_field(a.r(0), "mNativeContext") as usize as *mut Pool) };
        vm.set_field(a.r(0), "mNativeContext", 0);
        for s in p.streams.drain(..) { s.v.close(vm); }
        vm.drop_global(p.me);
        Ok(0)
    });
    n.n("_load", |vm, a| {
        let Some(p) = pool(vm, a) else { return Ok(0) };
        let fd = fd_int(vm, a.r(1));
        let copy = super::proxy::whole(vm, fd)?;
        let t = Tune::open(vm, copy.unwrap_or(fd), a.j(2) as u64, a.j(4) as u64);
        if let Some(c) = copy { let _ = vm.ext.files.close(c); }
        let Some(t) = t else { vm.log(5, "SoundPool", "no decoder for this file"); return Ok(0) };
        let (pcm, rate) = t.all(vm, MOST);
        p.ids.0 += 1;
        let id = p.ids.0;
        p.samples.push((id, Rc::new(pcm), rate));
        // whoever listens hears of it a little later, as if it had been decoded meanwhile
        let l = vm.ext.fw.main_looper;
        if l != 0 {
            let g = vm.globals[p.me as usize];
            let g = vm.global(g);
            vm.ext.fw.loopers[l as usize].cbs.push_back(Cb::Call(g, "Ltinydroid/Player;", "loaded(Ljava/lang/Object;I)V", vec![id as u32]));
            wake_looper(vm, l);
        }
        Ok(id as u64)
    });
    n.n("unload", |vm, a| {
        let Some(p) = pool(vm, a) else { return Ok(0) };
        let id = a.i(1);
        let gone: Vec<i32> = p.streams.iter().filter(|s| s.sample == id).map(|s| s.id).collect();
        for g in gone { p.stop(vm, g); }
        let n = p.samples.len();
        p.samples.retain(|s| s.0 != id);
        Ok((p.samples.len() != n) as u64)
    });
    n.n("_play", |vm, a| {
        let Some(p) = pool(vm, a) else { return Ok(0) };
        let (id, l, r, prio, loops, speed) = (a.i(1), a.f(2), a.f(3), a.i(4), a.i(5), a.f(6));
        let Some((_, pcm, rate)) = p.samples.iter().find(|s| s.0 == id).cloned() else { return Ok(0) };
        p.tidy(vm);
        if p.streams.len() >= p.most {
            // the least important one gives way, and of those the oldest
            let Some(i) = (0..p.streams.len()).min_by_key(|i| p.streams[*i].prio) else { return Ok(0) };
            if p.streams[i].prio > prio { return Ok(0); }
            p.streams.remove(i).v.close(vm);
        }
        let v = Voice::of(vm, pcm, rate, loops);
        let v0 = if p.mute { (0., 0.) } else { (l, r) };
        v.volume(v0.0.clamp(0., 1.), v0.1.clamp(0., 1.));
        v.rate(vm, (rate as f32 * speed.clamp(0.125, 8.)) as u32);
        v.run(vm, true);
        p.ids.1 += 1;
        p.streams.push(Stream { id: p.ids.1, sample: id, v, prio, vol: (l, r), rate, paused: false, auto: false });
        Ok(p.ids.1 as u64)
    });
    n.n("pause", |vm, a| { if let Some(s) = pool(vm, a).and_then(|p| p.of(a.i(1))) { if !s.v.over() { s.paused = true; s.v.run(vm, false); } } Ok(0) });
    n.n("resume", |vm, a| { if let Some(s) = pool(vm, a).and_then(|p| p.of(a.i(1))) { if s.paused || s.auto { (s.paused, s.auto) = (false, false); s.v.run(vm, true); } } Ok(0) });
    n.n("autoPause", |vm, a| { if let Some(p) = pool(vm, a) { p.tidy(vm); for s in &mut p.streams { if !s.paused { s.auto = true; s.v.run(vm, false); } } } Ok(0) });
    n.n("autoResume", |vm, a| { if let Some(p) = pool(vm, a) { for s in &mut p.streams { if s.auto { s.auto = false; s.v.run(vm, true); } } } Ok(0) });
    n.n("stop", |vm, a| { if let Some(p) = pool(vm, a) { p.stop(vm, a.i(1)); } Ok(0) });
    n.n("_setVolume", |vm, a| { if let Some(p) = pool(vm, a) { let m = p.mute; if let Some(s) = p.of(a.i(1)) { s.vol = (a.f(2), a.f(3)); if !m { s.v.volume(s.vol.0.clamp(0., 1.), s.vol.1.clamp(0., 1.)); } } } Ok(0) });
    n.n("_mute", |vm, a| { if let Some(p) = pool(vm, a) { p.mute = a.z(1); let m = p.mute; for s in &p.streams { if m { s.v.volume(0., 0.); } else { s.v.volume(s.vol.0.clamp(0., 1.), s.vol.1.clamp(0., 1.)); } } } Ok(0) });
    n.n("setPriority", |vm, a| { if let Some(s) = pool(vm, a).and_then(|p| p.of(a.i(1))) { s.prio = a.i(2); } Ok(0) });
    n.n("setLoop", |vm, a| { if let Some(s) = pool(vm, a).and_then(|p| p.of(a.i(1))) { s.v.loops(a.i(2)); } Ok(0) });
    n.n("setRate", |vm, a| { if let Some(s) = pool(vm, a).and_then(|p| p.of(a.i(1))) { let r = (s.rate as f32 * a.f(2).clamp(0.125, 8.)) as u32; s.v.rate(vm, r); } Ok(0) });

    n.class("Landroid/media/ToneGenerator;");
    fn tones(vm: &Vm, a: A) -> Option<&'static mut Tones> { let h = vm.get_field(a.r(0), "mNativeContext"); if h == 0 { None } else { Some(unsafe { &mut *(h as usize as *mut Tones) }) } }
    fn quiet(vm: &mut Vm, a: A) { if let Some(v) = tones(vm, a).and_then(|t| t.v.take()) { v.close(vm); } }
    n.n("native_setup", |vm, a| { let h = crate::handle(Tones { vol: a.i(2).clamp(0, 100) as f32 / 100., v: None }); vm.set_field(a.r(0), "mNativeContext", h); Ok(0) });
    fn end(vm: &mut Vm, a: A) -> NRes { quiet(vm, a); let h = vm.get_field(a.r(0), "mNativeContext"); if h != 0 { vm.set_field(a.r(0), "mNativeContext", 0); unsafe { drop(Box::from_raw(h as usize as *mut Tones)) } } Ok(0) }
    n.n("release", end);
    n.n("native_finalize", end);
    n.n("getAudioSessionId", |_, _| Ok(8));
    n.n("stopTone", |vm, a| { quiet(vm, a); Ok(0) });
    n.n("startTone(II)Z", |vm, a| {
        quiet(vm, a);
        let Some(t) = tones(vm, a) else { return Ok(0) };
        let (f, on, off, times) = tone(a.i(1));
        let ms = if a.i(2) < 0 { u32::MAX } else { a.i(2) as u32 };
        const R: u32 = 16000;
        let long = |n: u32| (n as usize * R as usize) / 1000;
        // one round, or less if that is all there is time for; it begins and ends softly
        let on = on.min(ms);
        let mut v: Vec<i16> = (0..long(on)).map(|i| { let e = (i.min(long(on) - 1 - i) as f32 / 80.).min(1.); let x: f32 = f.iter().map(|f| (i as f32 * f * std::f32::consts::TAU / R as f32).sin()).sum(); (x / f.len() as f32 * 16000. * e) as i16 }).collect();
        if f.len() == 1 && off == 0 && times == 0 { let keep = (long(on) as f32 / (R as f32 / f[0])).floor() * (R as f32 / f[0]); v.truncate(keep as usize); }
        v.resize(v.len() + long(off), 0);
        let round = on + off;
        let n = if round == 0 { 0 } else if ms == u32::MAX { if times == 0 { -1 } else { times as i32 - 1 } } else { let k = (ms.div_ceil(round)) as i32 - 1; if times == 0 { k } else { k.min(times as i32 - 1) } };
        let voice = Voice::of(vm, Rc::new(Pcm { ch: 1, v }), R, n);
        voice.volume(t.vol, t.vol);
        voice.run(vm, true);
        t.v = Some(voice);
        Ok(1)
    });
}
