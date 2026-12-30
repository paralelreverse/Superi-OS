// Some texts follow Android (Apache-2.0), see NOTICE
//! Sound. Every AudioTrack keeps its samples here. A clock eats them at the right
//! speed, mixes them, and hands the result to the host if somebody listens; nobody
//! listening makes no difference to the app, which only sees time pass.
use super::os::*;
use crate::heap::*;
use crate::natives::lang::err;
use crate::vm::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

pub const RATE: u32 = 48000;
#[derive(PartialEq, Clone, Copy)]
enum St { Stopped, Playing, Paused, Draining }
/// Samples that are all there, one or two for each moment. Several tracks can play them at the same time.
#[derive(Clone, Default)]
pub struct Pcm { pub ch: usize, pub v: Vec<i16> }
impl Pcm {
    fn len(&self) -> usize { self.v.len() / self.ch.max(1) }
    fn get(&self, i: usize) -> Option<[i16; 2]> { if self.ch == 1 { self.v.get(i).map(|v| [*v, *v]) } else { self.v.get(i * 2..i * 2 + 2).map(|v| [v[0], v[1]]) } }
}
pub struct Track {
    rate: u32, own_rate: u32, ch: u32, fmt: u32, cap: usize, st: St,
    q: VecDeque<[i16; 2]>, // stream mode
    fixed: Option<Rc<Pcm>>, // static mode
    at: usize, loops: (usize, usize, i32),
    part: f64, last: [i16; 2], before: [i16; 2], pos: u64, written: u64, vol: [f32; 2], under: u32, dry: bool,
    marker: u32, period: u32, peer: u32, params: u32,
    kind: usize, /* how loud each side was at last: what changes does so within a moment, or it would crack */ loud: Option<[f32; 2]>,
    session: u32, chain: Option<Box<super::effects::Chain>>,
}
#[derive(Default)]
pub struct Audio { pub effects: super::effects::Effects, tracks: Vec<Rc<RefCell<Track>>>, at: u64, session: u32, out: Vec<i16>, /* how loud each kind of sound is: 0 to 1 */ levels: Option<[f32; 12]> }
impl Audio {
    /// The file with the volumes is another one.
    pub fn again(&mut self) { self.levels = None; }
}
/// Steps of each kind, as in java/tinydroid/Loud.java
const MOST: [f32; 12] = [5., 7., 7., 15., 7., 7., 15., 7., 15., 15., 15., 15.];
const MUSIC: usize = 3;
fn levels(vm: &mut Vm) -> [f32; 12] {
    let mut l = [1.; 12];
    if let Some(b) = vm.ext.files.slurp("/data/system/volume") {
        for (i, w) in String::from_utf8_lossy(&b).split_whitespace().take(12).enumerate() { if let Ok(n) = w.parse::<f32>() { let x = (n / MOST[i]).clamp(0., 1.); l[i] = x * x; } }
    }
    l
}
/// Which kind of sound this is for: the numbers of AudioManager.STREAM_*
fn kind(vm: &Vm, attrs: Ref) -> usize {
    if attrs == 0 { return MUSIC; }
    match vm.get_field(attrs, "mUsage") as i32 { 2 => 0, 3 => 8, 4 => 4, 5 | 7..=10 => 5, 6 => 2, 11 => 10, 13 => 1, 16 => 11, _ => MUSIC }
}

fn tr(h: u64) -> &'static Rc<RefCell<Track>> { unsafe { &*(h as usize as *const Rc<RefCell<Track>>) } }
fn of(vm: &Vm, a: A) -> Option<Rc<RefCell<Track>>> { let h = vm.get_field(a.r(0), "mNativeTrackInJavaObj"); if h == 0 { None } else { Some(tr(h).clone()) } }
fn size(fmt: u32) -> usize { match fmt { 3 => 1, 4 => 4, _ => 2 } }
impl Track {
    fn frame(&self) -> usize { self.ch as usize * size(self.fmt) }
    /// Turn raw samples into 16-bit stereo.
    fn conv(&self, d: &[u8], out: &mut dyn FnMut([i16; 2])) {
        let (n, s) = (self.ch as usize, size(self.fmt));
        let get = |p: usize| -> i16 { match self.fmt { 3 => (d[p] as i16 - 128) << 8, 4 => (f32::from_le_bytes(d[p..p + 4].try_into().unwrap()).clamp(-1., 1.) * 32767.) as i16, _ => i16::from_le_bytes([d[p], d[p + 1]]) } };
        for f in 0..d.len() / (n * s) { let l = get(f * n * s); out([l, if n > 1 { get(f * n * s + s) } else { l }]); }
    }
    fn next(&mut self) -> Option<[i16; 2]> {
        match &self.fixed {
            None => self.q.pop_front(),
            Some(d) => {
                if self.loops.2 != 0 && self.at >= self.loops.1 && self.loops.1 > self.loops.0 { self.at = self.loops.0; if self.loops.2 > 0 { self.loops.2 -= 1; } }
                let v = d.get(self.at);
                if v.is_some() { self.at += 1; }
                v
            }
        }
    }
}
/// Let time pass: `n` frames of output are due since last time.
fn advance(vm: &mut Vm) {
    let now = vm.host.now();
    if vm.ext.fw.audio.levels.is_none() && !vm.ext.fw.audio.tracks.is_empty() { let l = levels(vm); vm.ext.fw.audio.levels = Some(l); }
    let au = &mut vm.ext.fw.audio;
    if !au.tracks.iter().any(|t| matches!(t.borrow().st, St::Playing | St::Draining)) { au.at = now; return; }
    // after a pause of the whole machine nothing is caught up
    if now - au.at > 1_000_000_000 { au.at = now - 100_000_000; }
    let n = ((now - au.at) as u128 * RATE as u128 / 1_000_000_000) as usize;
    if n == 0 { return; }
    au.at += n as u64 * 1_000_000_000 / RATE as u64;
    let mut mix = vec![0i32; n * 2];
    let mut say: Vec<(u32, i32)> = vec![];
    let levels = au.levels.unwrap_or([1.; 12]);
    let fx = au.effects.any();
    for t in &au.tracks {
        let mut t = t.borrow_mut();
        if !matches!(t.st, St::Playing | St::Draining) { continue; }
        let step = t.rate as f64 / RATE as f64;
        if fx { let s = t.session; au.effects.chain(s, &mut t.chain); } else { t.chain = None; }
        let p0 = t.pos;
        let goal = t.vol.map(|v| v * levels[t.kind]);
        let mut vol = t.loud.replace(goal).unwrap_or(goal);
        let turn = [(goal[0] - vol[0]) / n as f32, (goal[1] - vol[1]) / n as f32];
        for k in 0..n {
            vol[0] += turn[0]; vol[1] += turn[1];
            t.part += step;
            while t.part >= 1. {
                match t.next() {
                    Some(v) => { t.before = t.last; t.last = v; t.pos += 1; t.part -= 1.; t.dry = false; }
                    None => {
                        t.part = 0.; t.last = [0, 0]; t.before = [0, 0];
                        if t.st == St::Draining || t.fixed.is_some() { t.st = St::Stopped; say.push((t.peer, 7)); } else if !t.dry { t.dry = true; t.under += 1; }
                        break;
                    }
                }
            }
            // between two samples lies a straight line; at the rate of the output there is nothing between them
            if t.chain.is_some() {
                let f = if step == 1. { 1. } else { t.part as f32 };
                let (b, l) = (t.before, t.last);
                let v = t.chain.as_mut().unwrap().pass(std::array::from_fn(|c| b[c] as f32 + (l[c] as f32 - b[c] as f32) * f));
                for c in 0..2 { mix[k * 2 + c] += (v[c] * vol[c]) as i32; }
            }
            else if step == 1. { mix[k * 2] += (t.last[0] as f32 * vol[0]) as i32; mix[k * 2 + 1] += (t.last[1] as f32 * vol[1]) as i32; }
            else { let f = t.part as f32; for c in 0..2 { let (a, b) = (t.before[c] as f32, t.last[c] as f32); mix[k * 2 + c] += ((a + (b - a) * f) * vol[c]) as i32; } }
            if t.st == St::Stopped { break; }
        }
        let p1 = t.pos;
        if t.marker != 0 && p0 < t.marker as u64 && p1 >= t.marker as u64 { say.push((t.peer, 3)); }
        if t.period != 0 && p0 / t.period as u64 != p1 / t.period as u64 { say.push((t.peer, 4)); }
    }
    if vm.host.listening() {
        au.out.clear();
        au.out.extend(mix.iter().map(|v| (*v).clamp(-32768, 32767) as i16));
        let o = std::mem::take(&mut au.out);
        vm.host.audio(&o);
        vm.ext.fw.audio.out = o;
    }
    for (p, what) in say {
        // tell the track's own event handler
        let l = vm.ext.fw.main_looper;
        if l == 0 || p == 0 { continue; }
        let g = vm.globals[p as usize];
        let g2 = vm.global(g);
        vm.ext.fw.loopers[l as usize].cbs.push_back(Cb::Call(g2, "Landroid/media/AudioTrack;", "postEventFromNative(Ljava/lang/Object;IIILjava/lang/Object;)V", vec![what as u32, 0, 0, 0]));
        wake_looper(vm, l);
    }
}
/// Called by the machine; returns when it wants to be called again.
pub fn tick(vm: &mut Vm) -> u64 {
    if vm.ext.fw.audio.tracks.is_empty() { return u64::MAX; }
    advance(vm);
    if vm.ext.fw.audio.tracks.iter().any(|t| matches!(t.borrow().st, St::Playing | St::Draining)) { 10_000_000 } else { u64::MAX }
}
/// Copy samples in; `n` bytes at `p`. Returns bytes taken, or waits for room.
fn write(vm: &mut Vm, a: A, bytes: &dyn Fn(&Vm) -> *const u8, n: usize, block: bool) -> Result<usize, Trap> {
    vm.hurry(-16);
    let t = match of(vm, a) { Some(t) => t, None => {
        // released while this one waited for room: then it is just over
        let th = vm.t();
        if th.nstate != 0 { th.wake_at = u64::MAX; return Ok(th.saved as usize); }
        return Err(Trap::New("Ljava/lang/IllegalStateException;", "Unable to retrieve AudioTrack pointer for write()".into()));
    } };
    advance(vm);
    let d = unsafe { std::slice::from_raw_parts(bytes(vm), n) };
    let th = vm.t();
    if th.nstate == 0 { th.nstate = 1; th.saved = 0; }
    let mut x = t.borrow_mut();
    let x = &mut *x;
    let fb = x.frame();
    if x.fixed.is_some() {
        let mut v = Vec::with_capacity(n / fb * 2);
        x.conv(&d[..n / fb * fb], &mut |f| v.extend(f));
        v.truncate(x.cap.saturating_mul(2));
        let f = Rc::make_mut(x.fixed.as_mut().unwrap());
        let k = v.len().min(f.v.len());
        f.v[..k].copy_from_slice(&v[..k]);
        f.v.extend_from_slice(&v[k..]);
        return Ok(n / fb * fb);
    }
    let done = th.saved as usize;
    let k = x.cap.saturating_sub(x.q.len()).min((n - done) / fb);
    let mut v = std::mem::take(&mut x.q);
    x.conv(&d[done..done + k * fb], &mut |f| v.push_back(f));
    x.q = v;
    x.written += k as u64;
    th.saved += (k * fb) as u32;
    let left = (n - done) / fb - k;
    if left == 0 || !block || x.st != St::Playing { th.wake_at = u64::MAX; return Ok(done + k * fb); }
    // sleep until a good part of the rest fits, and look now and then whether the track is still there
    let need = left.min(x.cap / 4).max(1) as u64;
    th.wake_at = vm.host.now() + (need * 1_000_000_000 / x.rate as u64).min(200_000_000);
    Err(Trap::Block(Wait::Sleep))
}
pub fn register(n: &mut Nats) {
    n.class("Landroid/media/AudioSystem;");
    n.n("native_get_FCC_8", |_, _| Ok(8));
    n.n("getPrimaryOutputSamplingRate", |_, _| Ok(RATE as u64));
    n.n("getPrimaryOutputFrameCount", |_, _| Ok(480));
    n.n("getMinSampleRate", |_, _| Ok(4000));
    n.n("getMaxSampleRate", |_, _| Ok(192000));
    n.n("getOutputLatency", |_, _| Ok(20));
    // is something of this kind to be heard?
    n.n("isStreamActive", |vm, a| { let k = a.i(0) as usize; Ok(vm.ext.fw.audio.tracks.iter().any(|t| { let t = t.borrow(); t.kind == k && !t.dry && matches!(t.st, St::Playing | St::Draining) }) as u64) });
    n.n("newAudioSessionId", |vm, _| { vm.ext.fw.audio.session += 8; Ok(vm.ext.fw.audio.session as u64) });

    n.class("Landroid/media/AudioTrack;");
    n.n("native_get_output_sample_rate", |_, _| Ok(RATE as u64));
    n.n("native_get_min_buff_size", |_, a| {
        let (r, c, f) = (a.i(0), a.i(1), a.u(2));
        if !(4000..=192000).contains(&r) || !matches!(f, 2 | 3 | 4) || !(1..=8).contains(&c) { return Ok(-1i64 as u64); }
        Ok((r as usize / 25 * c as usize * size(f)) as u64)
    });
    n.n("native_is_direct_output_supported", |_, _| Ok(0));
    n.n("native_setup", |vm, a| {
        // this, weak this, attributes, int[] rate, channel mask, index mask, format, bytes, mode, int[] session, track J, offload...
        let r = vm.heap.r32(a.r(3), 8);
        let r = if r == 0 { RATE } else { r };
        vm.heap.w32(a.r(3), 8, r);
        let ch = if a.u(5) != 0 { a.u(5).count_ones() } else { a.u(4).count_ones() }.max(1);
        let fmt = match a.u(6) { 0 | 1 => 2, f => f };
        if !matches!(fmt, 2 | 3 | 4) { return Ok(-17i64 as u64); }
        if vm.heap.r32(a.r(9), 8) == 0 { vm.ext.fw.audio.session += 8; let s = vm.ext.fw.audio.session; vm.heap.w32(a.r(9), 8, s); }
        let peer = vm.global(a.r(1));
        let mut t = Track { rate: r, own_rate: r, ch, fmt, cap: 0, st: St::Stopped, q: VecDeque::new(), fixed: if a.i(8) == 0 { Some(Rc::new(Pcm { ch: 2, v: vec![] })) } else { None }, at: 0, loops: (0, 0, 0), part: 0., last: [0; 2], before: [0; 2], pos: 0, written: 0, vol: [1.; 2], under: 0, dry: false, marker: 0, period: 0, peer, params: 0, kind: kind(vm, a.r(2)), loud: None, session: vm.heap.r32(a.r(9), 8), chain: None };
        t.cap = (a.u(7) as usize / t.frame()).max(r as usize / 50);
        let t = Rc::new(RefCell::new(t));
        vm.ext.fw.audio.tracks.push(t.clone());
        vm.set_field(a.r(0), "mNativeTrackInJavaObj", crate::handle(t));
        Ok(0)
    });
    fn free(vm: &mut Vm, a: A) -> NRes {
        let h = vm.get_field(a.r(0), "mNativeTrackInJavaObj");
        if h == 0 { return Ok(0); }
        vm.set_field(a.r(0), "mNativeTrackInJavaObj", 0);
        let t = *unsafe { Box::from_raw(h as usize as *mut Rc<RefCell<Track>>) };
        vm.ext.fw.audio.tracks.retain(|x| !Rc::ptr_eq(x, &t));
        let p = std::mem::take(&mut t.borrow_mut().peer);
        t.borrow_mut().st = St::Stopped;
        if p != 0 { vm.drop_global(p); }
        Ok(0)
    }
    n.n("native_release", free);
    n.n("native_finalize", free);
    fn with(vm: &mut Vm, a: A, f: impl FnOnce(&mut Track) -> i64) -> NRes { advance(vm); Ok(of(vm, a).map_or(-3, |t| f(&mut t.borrow_mut())) as u64) }
    n.n("native_start", |vm, a| with(vm, a, |t| { if t.st != St::Playing { t.loud = None; } if t.st == St::Stopped { t.pos = 0; t.part = 0.; if t.fixed.as_ref().map_or(false, |f| t.at >= f.len()) { t.at = 0; } } t.st = St::Playing; 0 }));
    n.n("native_stop", |vm, a| with(vm, a, |t| { if t.fixed.is_some() { t.st = St::Stopped; t.at = 0; t.pos = 0; } else if t.st == St::Playing && !t.q.is_empty() { t.st = St::Draining; } else { t.st = St::Stopped; } 0 }));
    n.n("native_pause", |vm, a| with(vm, a, |t| { if t.st != St::Stopped { t.st = St::Paused; } 0 }));
    n.n("native_flush", |vm, a| with(vm, a, |t| { if t.st != St::Playing { t.q.clear(); t.pos = 0; t.written = 0; t.part = 0.; } 0 }));
    n.n("native_reload_static", |vm, a| with(vm, a, |t| { t.at = 0; t.pos = 0; 0 }));
    n.n("native_write_byte", |vm, a| { let r = a.r(1); let o = a.u(2) as usize; write(vm, a, &move |vm| unsafe { vm.heap.ptr(r).add(8 + o) }, a.u(3) as usize, a.z(5)).map(|n| n as u64) });
    n.n("native_write_short", |vm, a| { let r = a.r(1); let o = a.u(2) as usize; write(vm, a, &move |vm| unsafe { vm.heap.ptr(r).add(8 + o * 2) }, a.u(3) as usize * 2, a.z(5)).map(|n| n as u64 / 2) });
    n.n("native_write_float", |vm, a| { let r = a.r(1); let o = a.u(2) as usize; write(vm, a, &move |vm| unsafe { vm.heap.ptr(r).add(8 + o * 4) }, a.u(3) as usize * 4, a.z(5)).map(|n| n as u64 / 4) });
    n.n("native_write_native_bytes", |vm, a| { let r = a.r(1); let o = a.u(2) as usize; if vm.get_field(r, "address") == 0 { return err("Ljava/lang/IllegalArgumentException;", "ByteBuffer is not direct"); } write(vm, a, &move |vm| (vm.get_field(r, "address") as usize + o) as *const u8, a.u(3) as usize, a.z(5)).map(|n| n as u64) });
    n.n("native_get_buffer_size_frames", |vm, a| with(vm, a, |t| t.cap as i64));
    n.n("native_get_buffer_capacity_frames", |vm, a| with(vm, a, |t| t.cap as i64));
    n.n("native_set_buffer_size_frames", |vm, a| with(vm, a, |t| { t.cap = (a.i(1).max(1) as usize).clamp(t.own_rate as usize / 100, t.cap.max(t.own_rate as usize / 100)); t.cap as i64 }));
    n.n("native_setVolume", |vm, a| with(vm, a, |t| { t.vol = [a.f(1).clamp(0., 1.), a.f(2).clamp(0., 1.)]; 0 }));
    n.n("native_set_playback_rate", |vm, a| with(vm, a, |t| { if !(4000..=384000).contains(&a.i(1)) { return -2; } t.rate = a.u(1); 0 }));
    n.n("native_get_playback_rate", |vm, a| with(vm, a, |t| t.rate as i64));
    n.n("native_set_playback_params", |vm, a| {
        // speed changes the pitch too: samples just go by quicker
        let s = f32::from_bits(vm.get_field(a.r(1), "mSpeed") as u32);
        let set = vm.get_field(a.r(1), "mSet") as u32;
        let g = vm.global(a.r(1));
        let old = of(vm, a).map_or(0, |t| { let mut t = t.borrow_mut(); if set & 1 != 0 && s > 0. { t.rate = ((t.own_rate as f32 * s) as u32).max(1); } std::mem::replace(&mut t.params, g) });
        if old != 0 { vm.drop_global(old); }
        Ok(0)
    });
    n.n("native_get_playback_params", |vm, a| {
        let g = of(vm, a).map_or(0, |t| t.borrow().params);
        if g != 0 { return Ok(vm.globals[g as usize] as u64); }
        let c = vm.boot("Landroid/media/PlaybackParams;");
        let o = vm.heap.new_obj(c);
        for (k, v) in [("mSet", 7u64), ("mSpeed", 1f32.to_bits() as u64), ("mPitch", 1f32.to_bits() as u64)] { vm.set_field(o, k, v); }
        Ok(o as u64)
    });
    n.n("native_set_marker_pos", |vm, a| with(vm, a, |t| { t.marker = a.u(1); 0 }));
    n.n("native_get_marker_pos", |vm, a| with(vm, a, |t| t.marker as i64));
    n.n("native_set_pos_update_period", |vm, a| with(vm, a, |t| { t.period = a.u(1); 0 }));
    n.n("native_get_pos_update_period", |vm, a| with(vm, a, |t| t.period as i64));
    n.n("native_set_position", |vm, a| with(vm, a, |t| { t.at = a.u(1) as usize; t.pos = a.u(1) as u64; 0 }));
    n.n("native_get_position", |vm, a| with(vm, a, |t| t.pos as u32 as i64));
    n.n("native_set_loop", |vm, a| with(vm, a, |t| { t.loops = (a.u(1) as usize, a.u(2) as usize, a.i(3)); 0 }));
    n.n("native_get_latency", |vm, a| with(vm, a, |t| 20 + (t.cap as i64 * 1000 / t.rate as i64)));
    n.n("native_get_underrun_count", |vm, a| with(vm, a, |t| t.under as i64));
    n.n("native_get_timestamp", |vm, a| {
        advance(vm);
        let t = match of(vm, a) { Some(t) => t, None => return Ok(-3i64 as u64) };
        if t.borrow().pos == 0 || t.borrow().st == St::Stopped { return Ok(-7i64 as u64); }
        let (p, at) = (t.borrow().pos, vm.ext.fw.audio.at);
        for (i, v) in [p, at].into_iter().enumerate() { vm.heap.w32(a.r(1), 8 + i as u32 * 8, v as u32); vm.heap.w32(a.r(1), 12 + i as u32 * 8, (v >> 32) as u32); }
        Ok(0)
    });
    n.n("native_setOutputDevice", |_, _| Ok(1));
    n.n("native_getPortId", |_, _| Ok(1));
}

/// A track without Java, for OpenSL ES and AAudio (a64/sound.rs)
pub struct Voice(Rc<RefCell<Track>>);
impl Voice {
    /// `fmt` as in AudioFormat: 2 for 16 bits, 3 for 8 bits, 4 for floats
    pub fn new(vm: &mut Vm, rate: u32, ch: u32, fmt: u32) -> Voice {
        advance(vm);
        let t = Rc::new(RefCell::new(Track { rate, own_rate: rate, ch: ch.max(1), fmt, cap: usize::MAX, st: St::Stopped, q: VecDeque::new(), fixed: None, at: 0, loops: (0, 0, 0), part: 0., last: [0; 2], before: [0; 2], pos: 0, written: 0, vol: [1.; 2], under: 0, dry: false, marker: 0, period: 0, peer: 0, params: 0, kind: MUSIC, loud: None, session: 0, chain: None }));
        vm.ext.fw.audio.tracks.push(t.clone());
        Voice(t)
    }
    /// Something short that is all there. `loops`: how often more, -1 for ever
    pub fn of(vm: &mut Vm, p: Rc<Pcm>, rate: u32, loops: i32) -> Voice {
        let v = Voice::new(vm, rate, p.ch as u32, 2);
        { let mut t = v.0.borrow_mut(); t.loops = (0, p.len(), loops); t.fixed = Some(p); }
        v
    }
    pub fn over(&self) -> bool { self.0.borrow().st == St::Stopped }
    pub fn loops(&self, n: i32) { self.0.borrow_mut().loops.2 = n; }
    pub fn feed(&self, vm: &mut Vm, d: &[u8]) {
        advance(vm);
        let mut t = self.0.borrow_mut();
        let (n, mut q) = (t.frame(), std::mem::take(&mut t.q));
        t.conv(&d[..d.len() / n * n], &mut |f| q.push_back(f));
        t.q = q;
        t.written += (d.len() / n) as u64;
    }
    pub fn run(&self, vm: &mut Vm, on: bool) { advance(vm); self.0.borrow_mut().st = if on { St::Playing } else { St::Paused }; }
    pub fn clear(&self, vm: &mut Vm) { advance(vm); let mut t = self.0.borrow_mut(); t.q.clear(); t.written = t.pos; }
    /// Frames that have been heard, that were given, and how often there was nothing to play
    pub fn count(&self, vm: &mut Vm) -> (u64, u64, u32) { advance(vm); let t = self.0.borrow(); (t.pos, t.written, t.under) }
    pub fn volume(&self, l: f32, r: f32) { self.0.borrow_mut().vol = [l, r]; }
    pub fn rate(&self, vm: &mut Vm, r: u32) { advance(vm); self.0.borrow_mut().rate = r; }
    pub fn close(self, vm: &mut Vm) { vm.ext.fw.audio.tracks.retain(|x| !Rc::ptr_eq(x, &self.0)); }
}
