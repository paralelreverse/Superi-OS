//! Sound out of native code: OpenSL ES and AAudio, both on top of the mixer in fw/audio.rs.
//!
//! Every player has a thread of its own, made by libc, on which the application is asked for more. The thread's program
//! is one function of this file: it waits, goes on in the application's callback, and comes back behind it.
use super::hle::*;
use super::proc::*;
use crate::fw::audio::Voice;
use crate::vm::*;
use std::collections::{HashMap, VecDeque};

fn w32(p: u64, v: u32) { if p != 0 { unsafe { (p as usize as *mut u32).write_unaligned(v) } } }
fn w64(p: u64, v: u64) { if p != 0 { unsafe { (p as usize as *mut u64).write_unaligned(v) } } }
fn r32(p: u64) -> u32 { unsafe { (p as usize as *const u32).read_unaligned() } }
fn r64(p: u64) -> u64 { unsafe { (p as usize as *const u64).read_unaligned() } }
fn data<'a>(p: u64, n: usize) -> &'a [u8] { if p == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p as usize as *const u8, n) } } }

#[derive(Default)]
pub struct Sound {
    /// interface identifiers: the pointer that stands for a name
    ids: HashMap<u64, &'static str>,
    /// tables of functions, by the name of the interface
    tables: HashMap<&'static str, u64>,
}
/// Something that plays. `call`/`user`: the application's callback; `ends`: where the buffers that it gave end, in frames
#[derive(Default)]
struct Player {
    voice: Option<Voice>, frame: u32, rate: u32, on: bool, call: u64, user: u64, ends: VecDeque<u64>, done: u32, thread: u32, asked: bool, dead: bool, /* its thread is in the application's callback */ inside: bool,
    // OpenSL ES
    end: u64, end_user: u64, end_itf: u64, mask: u32, level: i32, mute: bool, pan: i32, itf: u64, speed: u32, head: bool,
    // a file instead of buffers: whether it plays again and again, all of it is decoded, the frame at which the count of the voice began
    tune: Option<crate::fw::tunes::Tune>, bad: bool, again: bool, all: bool, zero: u64,
    // a file that is not heard but written into the application's buffers: those that wait, what was decoded for the next one, how much is through
    room: Option<VecDeque<(u64, usize)>>, rest: Vec<i16>,
    // AAudio: the callback fills `buf` with `burst` frames
    a: bool, state: i32, burst: u32, buf: Vec<u8>, cap: u32, fmt: u32, ch: u32, base: u64, busy: bool,
}
fn player(h: u64) -> &'static mut Player { unsafe { &mut *(h as usize as *mut Player) } }
fn stub(vm: &mut Vm, n: &str) -> u64 { vm.proc().stubs + id(n).unwrap() as u64 * 8 }
fn wake(vm: &mut Vm, p: &Player) { if p.thread != 0 { for t in vm.threads.iter_mut().flatten() { if t.id == p.thread && t.wait == Wait::Sleep { t.wake_at = 0; } } } }
/// Go on in libc and let it make the player's thread; `Ok(0)` is what the application sees in the end.
fn start_thread(vm: &mut Vm, c: &mut Ctx, h: u64) -> NRes {
    let f = sym(vm, "pthread_create")?;
    c.cpu.sp -= 32;
    let sp = c.cpu.sp;
    w64(sp + 8, c.cpu.x[30]);
    c.cpu.x[1] = 0;
    c.cpu.x[2] = stub(vm, "<sound begin>");
    c.cpu.x[3] = h;
    c.cpu.x[30] = f;
    c.tail = stub(vm, "<sound begun>");
    Ok(sp)
}
fn volume(p: &Player) {
    let l = if p.mute || p.level <= -9600 { 0.0 } else { 10f32.powf(p.level as f32 / 2000.0) };
    let (a, b) = if p.pan >= 0 { (1.0 - p.pan as f32 / 1000.0, 1.0) } else { (1.0, 1.0 + p.pan as f32 / 1000.0) };
    if let Some(v) = &p.voice { v.volume(l * a, l * b); }
}
/// Whoever takes a player away waits until the application's callback has ended: right after that it frees what the callback works with. None: now.
/// A callback that waits for this very thread would never end, on Android neither; here that lasts half a second.
fn settle(vm: &mut Vm, c: &mut Ctx, p: &mut Player) -> Option<Trap> {
    p.on = false;
    if !p.inside || p.thread == vm.t().id { return None; }
    let now = vm.host.now();
    let until = match c.pend { Pend::Until(t) => t, _ => now + 500_000_000 };
    if now >= until { return None; }
    c.pend = Pend::Until(until);
    vm.t().wake_at = now + 1_000_000;
    Some(Trap::Block(Wait::Sleep))
}
/// The program of a player's thread
fn turn(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let h = r64(c.cpu.sp);
    let p = player(h);
    p.thread = vm.t().id;
    p.inside = false;
    let sleep = |vm: &mut Vm, at: u64| { vm.t().wake_at = at; Err(Trap::Block(Wait::Sleep)) };
    if p.dead {
        // back to libc, which ends the thread
        c.cpu.x[30] = r64(c.cpu.sp + 8);
        c.cpu.sp += 16;
        vm.t().wake_at = u64::MAX;
        unsafe { drop(Box::from_raw(p)) }
        return Ok(0);
    }
    let now = vm.host.now();
    if p.a {
        // what the callback has written, and whether it wants to go on
        if std::mem::take(&mut p.busy) {
            if let Some(v) = &p.voice { v.feed(vm, &p.buf); }
            if c.cpu.x[0] as i32 != 0 { p.on = false; p.state = 10; if let Some(v) = &p.voice { v.run(vm, false); } }
        }
        if !p.on || p.call == 0 { return sleep(vm, u64::MAX); }
        let Some(v) = &p.voice else { return sleep(vm, u64::MAX) };
        let (heard, given, _) = v.count(vm);
        let ahead = given - heard;
        let want = 2 * p.burst as u64;
        if ahead > want { return sleep(vm, now + (ahead - want) * 1_000_000_000 / p.rate as u64 + 100_000); }
        p.busy = true;
        p.buf.resize((p.burst * p.frame) as usize, 0);
        c.cpu.x[1] = p.user;
        c.cpu.x[2] = p.buf.as_mut_ptr() as usize as u64;
        c.cpu.x[3] = p.burst as u64;
        c.cpu.x[30] = p.call;
        c.tail = stub(vm, "<sound turn>");
        p.inside = true;
        vm.t().wake_at = u64::MAX;
        return Ok(h);
    }
    if !p.on { return sleep(vm, u64::MAX); }
    if let (Some(room), Some(t)) = (&mut p.room, &mut p.tune) {
        let Some(&(at, n)) = room.front() else { return sleep(vm, u64::MAX) };
        let mut out = vec![];
        while p.rest.len() * 2 < n && !p.all { if t.next(vm, &mut out) { p.rest.extend_from_slice(&out); } else { p.all = true; } }
        let k = p.rest.len().min(n / 2);
        if k == 0 {
            // everything was handed out
            p.on = false;
            if p.end == 0 || p.mask & 1 == 0 { return sleep(vm, u64::MAX); }
            (c.cpu.x[1], c.cpu.x[2], c.cpu.x[30]) = (p.end_user, 1, p.end);
            c.tail = stub(vm, "<sound turn>");
            p.inside = true;
            vm.t().wake_at = u64::MAX;
            return Ok(p.end_itf);
        }
        // what is left of the last buffer is silence
        unsafe { std::ptr::copy_nonoverlapping(p.rest.as_ptr() as *const u8, at as usize as *mut u8, k * 2); std::ptr::write_bytes((at as usize + k * 2) as *mut u8, 0, n - k * 2); }
        p.rest.drain(..k);
        room.pop_front();
        p.done += 1;
        p.base += k as u64;
        if p.call == 0 { return sleep(vm, now); }
        (c.cpu.x[1], c.cpu.x[30]) = (p.user, p.call);
        c.tail = stub(vm, "<sound turn>");
        p.inside = true;
        vm.t().wake_at = u64::MAX;
        return Ok(p.itf);
    }
    let Some(v) = &p.voice else { return sleep(vm, u64::MAX) };
    if let Some(t) = &mut p.tune {
        let mut out = vec![];
        loop {
            let (heard, given, _) = v.count(vm);
            // a quarter of a second ahead
            if given - heard > p.rate as u64 / 4 { return sleep(vm, now + 100_000_000); }
            if !p.all {
                if t.next(vm, &mut out) { v.feed(vm, unsafe { std::slice::from_raw_parts(out.as_ptr() as *const u8, out.len() * 2) }); continue; }
                if p.again && given > 0 { t.seek(vm, 0); continue; }
                p.all = true;
            }
            if given > heard { return sleep(vm, now + (given - heard) * 1_000_000_000 / p.rate as u64 + 100_000); }
            // it has come to its end, and rests there
            v.run(vm, false);
            p.on = false;
            if p.end == 0 || p.mask & 1 == 0 { return sleep(vm, u64::MAX); }
            c.cpu.x[1] = p.end_user;
            c.cpu.x[2] = 1;
            c.cpu.x[30] = p.end;
            c.tail = stub(vm, "<sound turn>");
            p.inside = true;
            vm.t().wake_at = u64::MAX;
            return Ok(p.end_itf);
        }
    }
    let (heard, _, _) = v.count(vm);
    match p.ends.front() {
        Some(e) if *e <= heard => {
            p.ends.pop_front();
            p.done += 1;
            if p.call == 0 { return sleep(vm, now); }
            c.cpu.x[1] = p.user;
            c.cpu.x[30] = p.call;
            c.tail = stub(vm, "<sound turn>");
            p.inside = true;
            vm.t().wake_at = u64::MAX;
            Ok(p.itf)
        }
        Some(e) => { let at = now + (*e - heard) * 1_000_000_000 / p.rate.max(1) as u64 + 100_000; sleep(vm, at) }
        None => sleep(vm, u64::MAX),
    }
}

// ---- OpenSL ES ----
const NO: u64 = 12; // SL_RESULT_FEATURE_UNSUPPORTED
/// An object is a block with a pointer to its functions, its kind, and what is behind it.
const ENGINE: u64 = 1; const MIX: u64 = 2; const PLAYER: u64 = 3;
/// The functions of an interface in the order of its table; the names here are only ours.
const TABLES: &[(&str, &[&str])] = &[
    ("SL_IID_OBJECT", &["Realize", "Resume", "GetState", "GetInterface", "RegisterCallback", "AbortAsync", "Destroy", "SetPriority", "GetPriority", "SetLoss"]),
    ("SL_IID_ENGINE", &["no", "no", "CreateAudioPlayer", "no", "no", "no", "no", "CreateOutputMix", "no", "no", "zero1", "no", "zero0", "no", "zero1"]),
    ("SL_IID_PLAY", &["SetPlayState", "GetPlayState", "GetDuration", "GetPosition", "PlayCallback", "SetMask", "GetMask", "yes", "yes", "zero0", "yes", "zero0"]),
    ("SL_IID_BUFFERQUEUE", &["Enqueue", "Clear", "QueueState", "QueueCallback"]),
    ("SL_IID_VOLUME", &["SetLevel", "GetLevel", "GetMax", "SetMute", "GetMute", "yes", "zero0", "SetPan", "GetPan"]),
    ("SL_IID_PLAYBACKRATE", &["SetRate", "GetRate", "yes", "RateProps", "RateProps1", "RateRange"]),
    ("SL_IID_ANDROIDCONFIGURATION", &["yes", "no", "no", "yes"]),
    ("SL_IID_EFFECTSEND", &["yes", "zero1", "yes", "zero0", "yes", "zero1"]),
    ("SL_IID_SEEK", &["SetPosition", "SetLoop", "zero0"]),
    ("SL_IID_METADATAEXTRACTION", &["MetaCount", "MetaKeySize", "MetaKey", "MetaValueSize", "MetaValue", "yes", "yes"]),
    ("SL_IID_PREFETCHSTATUS", &["Enough", "Full", "yes", "yes", "zero0", "yes", "zero0"]),
];
/// Data of libOpenSLES: `SL_IID_PLAY` and its like are pointers, so each gets something to point at.
pub fn constant(vm: &mut Vm, name: &str) -> u64 {
    if !name.starts_with("SL_IID_") { return 0; }
    let n: &'static str = Box::leak(name.to_string().into_boxed_str());
    let p = g_alloc(16, 16);
    unsafe { std::ptr::write_bytes(p as usize as *mut u8, 0, 16); }
    w32(p, vm.proc().sound.ids.len() as u32 + 1);
    vm.proc().sound.ids.insert(p, n);
    p
}
fn table(vm: &mut Vm, name: &'static str) -> Option<u64> {
    if let Some(t) = vm.proc().sound.tables.get(name) { return Some(*t); }
    let l = TABLES.iter().find(|t| t.0 == name)?.1;
    let p = g_alloc(l.len() as u64 * 8 + 8, 16);
    for (i, f) in l.iter().enumerate() { let a = stub(vm, &format!("<sl {f}>")); w64(p + i as u64 * 8, a); }
    vm.proc().sound.tables.insert(name, p);
    Some(p)
}
/// An interface of an object: functions, kind of object, player
fn face(vm: &mut Vm, name: &'static str, kind: u64, h: u64) -> Option<u64> { let t = table(vm, name)?; let p = g_alloc(32, 16); w64(p, t); w64(p + 8, kind); w64(p + 16, h); Some(p) }
fn of(c: &Ctx) -> &'static mut Player { player(r64(c.cpu.x[0] + 16)) }

const META: [&str; 6] = ["AndroidPcmFormatNumChannels", "AndroidPcmFormatSampleRate", "AndroidPcmFormatBitsPerSample", "AndroidPcmFormatContainerSize", "AndroidPcmFormatChannelMask", "AndroidPcmFormatEndianness"];
/// The head of an SLMetadataInfo: size of the data behind it, how it is written, its language
fn meta(to: u64, code: u32, n: u32) { w32(to, n); w32(to + 4, code); w64(to + 8, u64::from_le_bytes(*b"en\0\0\0\0\0\0")); w64(to + 16, 0); }

pub fn functions(r: &mut dyn Table) {
    macro_rules! x { ($c:ident, $i:expr) => { $c.cpu.x[$i] } }
    // sp: player, address to go back to
    r.f("<sound begin>", |vm, c| { let (h, lr) = (x!(c, 0), x!(c, 30)); c.cpu.sp -= 16; w64(c.cpu.sp, h); w64(c.cpu.sp + 8, lr); c.cpu.x[30] = stub(vm, "<sound turn>"); Ok(h) });
    r.f("<sound turn>", turn);
    r.f("<sound begun>", |_, c| { c.cpu.x[30] = r64(c.cpu.sp + 8); c.cpu.sp += 32; Ok(0) });

    r.f("slCreateEngine", |vm, c| { let e = face(vm, "SL_IID_OBJECT", ENGINE, 0).unwrap(); w64(x!(c, 0), e); Ok(0) });
    r.f("slQueryNumSupportedEngineInterfaces", |_, c| { w32(x!(c, 0), 1); Ok(0) });
    r.f("slQuerySupportedEngineInterfaces", |_, _| Ok(2));
    r.f("<sl yes>", |_, _| Ok(0));
    r.f("<sl no>", |_, _| Ok(NO));
    // the answer "nothing" in the first or second argument
    r.f("<sl zero0>", |_, c| { w32(x!(c, 1), 0); Ok(0) });
    r.f("<sl zero1>", |_, c| { w32(x!(c, 2), 0); Ok(0) });
    r.f("<sl Realize>", |_, c| Ok(if r64(x!(c, 0) + 8) == PLAYER && of(c).bad { 11 } else { 0 }));
    // sufficient data; Android never says that there is too much, and engines wait for just this answer
    r.f("<sl Enough>", |_, c| { w32(x!(c, 1), 2); Ok(0) });
    r.f("<sl Full>", |_, c| { unsafe { *(x!(c, 1) as usize as *mut i16) = 1000; } Ok(0) });
    r.f("<sl Resume>", |_, _| Ok(0));
    r.f("<sl RegisterCallback>", |_, _| Ok(0));
    r.f("<sl AbortAsync>", |_, _| Ok(0));
    r.f("<sl SetPriority>", |_, _| Ok(0));
    r.f("<sl GetPriority>", |_, c| { w32(x!(c, 1), 0); w32(x!(c, 2), 0); Ok(0) });
    r.f("<sl SetLoss>", |_, _| Ok(0));
    r.f("<sl GetState>", |_, c| { w32(x!(c, 1), 2); Ok(0) }); // realized
    r.f("<sl GetInterface>", |vm, c| {
        let (o, out) = (x!(c, 0), x!(c, 2));
        w64(out, 0);
        let Some(n) = vm.proc().sound.ids.get(&x!(c, 1)).copied() else { return Ok(2) };
        let n = if n == "SL_IID_ANDROIDSIMPLEBUFFERQUEUE" { "SL_IID_BUFFERQUEUE" } else { n };
        let (kind, h) = (r64(o + 8), r64(o + 16));
        if n == "SL_IID_OBJECT" { w64(out, o); return Ok(0); }
        let fits = match kind { ENGINE => n == "SL_IID_ENGINE", MIX => n == "SL_IID_VOLUME", _ => n != "SL_IID_ENGINE" };
        if !fits { return Ok(NO); }
        let Some(p) = face(vm, n, kind, h) else { vm.log(4, "OpenSLES", &format!("no interface {n}")); return Ok(NO) };
        if n == "SL_IID_BUFFERQUEUE" { player(h).itf = p; }
        w64(out, p);
        Ok(0)
    });
    r.f("<sl Destroy>", |vm, c| {
        if r64(x!(c, 0) + 8) != PLAYER { return Ok(0); }
        let p = of(c);
        if let Some(t) = settle(vm, c, p) { return Err(t); }
        if let Some(v) = p.voice.take() { v.close(vm); }
        if let Some(t) = p.tune.take() { t.close(vm); }
        p.dead = true;
        // without a thread nobody else looks at it
        if !p.asked { unsafe { drop(Box::from_raw(p)) } } else { wake(vm, p); }
        w64(x!(c, 0) + 8, 0);
        Ok(0)
    });
    r.f("<sl CreateOutputMix>", |vm, c| { let e = face(vm, "SL_IID_OBJECT", MIX, crate::handle(Player::default())).unwrap(); w64(x!(c, 1), e); Ok(0) });
    r.f("<sl CreateAudioPlayer>", |vm, c| {
        let (out, src, to) = (x!(c, 1), x!(c, 2), x!(c, 3));
        w64(out, 0);
        let (loc, f) = (r64(src), r64(src + 8));
        if loc != 0 && matches!(r32(loc), 1 | 0x8000_07bc) {
            // a file, by its name or as an open one
            let t = if r32(loc) == 1 {
                let n = unsafe { cstr(r64(loc + 8)) };
                let n = n.strip_prefix("file://").unwrap_or(&n).to_string();
                let size = vm.ext.files.stat(&n, true).map_or(0, |s| s.size as u64);
                vm.ext.files.open(&n, 0, 0).ok().and_then(|fd| { let t = crate::fw::tunes::Tune::open(vm, fd, 0, size); let _ = vm.ext.files.close(fd); t })
            } else {
                let (fd, at, n) = (r32(loc + 4) as i32, r64(loc + 8), r64(loc + 16));
                let n = if n as i64 >= 0 { n } else { vm.ext.files.fstat(fd).map_or(0, |s| s.size as u64).saturating_sub(at) };
                crate::fw::tunes::Tune::open(vm, fd, at, n)
            };
            let i = t.as_ref().map_or(Default::default(), |t| t.info());
            // into buffers of the application: that is how games have their sounds decoded
            let room = if to != 0 && r64(to) != 0 && matches!(r32(r64(to)), 6 | 0x8000_07bd) { Some(VecDeque::new()) } else { None };
            let voice = t.as_ref().filter(|_| room.is_none()).map(|_| Voice::new(vm, i.rate, i.ch, 2));
            let h = crate::handle(Player { bad: t.is_none(), voice, tune: t, room, rate: i.rate.max(1), speed: 1000, frame: i.ch * 2, ..Default::default() });
            let e = face(vm, "SL_IID_OBJECT", PLAYER, h).unwrap();
            w64(out, e);
            return Ok(0);
        }
        // otherwise samples from a queue of buffers
        if loc == 0 || f == 0 || !matches!(r32(loc), 6 | 0x8000_07bd) || !matches!(r32(f), 2 | 4) { return Ok(9); }
        let (ch, rate, bits) = (r32(f + 4), r32(f + 8) / 1000, r32(f + 12));
        let float = r32(f) == 4 && r32(f + 28) == 3;
        let fmt = match (bits, float) { (8, _) => 3, (16, _) => 2, (32, true) => 4, _ => return Ok(9) };
        if !(1..=8).contains(&ch) || !(4000..=192_000).contains(&rate) { return Ok(9); }
        let v = Voice::new(vm, rate, ch, fmt);
        let p = Player { voice: Some(v), rate, speed: 1000, frame: ch * bits / 8, ..Default::default() };
        let h = crate::handle(p);
        let e = face(vm, "SL_IID_OBJECT", PLAYER, h).unwrap();
        w64(out, e);
        Ok(0)
    });
    // ---- playing ----
    r.f("<sl SetPlayState>", |vm, c| {
        let (p, s, h) = (of(c), x!(c, 1) as u32, r64(x!(c, 0) + 16));
        p.on = s == 3;
        p.head = s == 1;
        if s == 1 { p.base = 0; if let (Some(t), Some(v)) = (&mut p.tune, &p.voice) { t.seek(vm, 0); v.clear(vm); p.all = false; p.zero = v.count(vm).0; } }
        if s == 1 && p.room.is_some() { if let Some(t) = &mut p.tune { t.seek(vm, 0); } p.all = false; p.rest.clear(); }
        if let Some(v) = &p.voice { v.run(vm, p.on); }
        if p.on && !p.asked { p.asked = true; return start_thread(vm, c, h); }
        wake(vm, p);
        Ok(0)
    });
    r.f("<sl GetPlayState>", |_, c| { let p = of(c); w32(x!(c, 1), if p.on { 3 } else if p.head { 1 } else { 2 }); Ok(0) });
    r.f("<sl GetDuration>", |_, c| { let n = of(c).tune.as_ref().map(|t| t.info()).filter(|i| i.frames > 0); w32(x!(c, 1), n.map_or(u32::MAX, |i| (i.frames * 1000 / i.rate as u64) as u32)); Ok(0) });
    r.f("<sl SetPosition>", |vm, c| {
        let (p, ms) = (of(c), x!(c, 1) as u32 as u64);
        if let (Some(t), Some(v)) = (&mut p.tune, &p.voice) { let at = t.seek(vm, ms * p.rate as u64 / 1000); v.clear(vm); p.all = false; p.zero = v.count(vm).0.wrapping_sub(at); }
        wake(vm, p);
        Ok(0)
    });
    r.f("<sl GetPosition>", |vm, c| { let p = of(c); if p.room.is_some() { w32(x!(c, 1), (p.base * 1000 / (p.frame / 2).max(1) as u64 / p.rate.max(1) as u64) as u32); return Ok(0); } let mut n = p.voice.as_ref().map_or(0, |v| v.count(vm).0).wrapping_sub(p.zero); if let Some(i) = p.tune.as_ref().map(|t| t.info()) { if p.again && i.frames > 0 { n %= i.frames; } } w32(x!(c, 1), (n * 1000 / p.rate.max(1) as u64) as u32); Ok(0) });
    r.f("<sl PlayCallback>", |_, c| { let p = of(c); p.end = x!(c, 1); p.end_user = x!(c, 2); p.end_itf = x!(c, 0); Ok(0) });
    r.f("<sl SetMask>", |_, c| { of(c).mask = x!(c, 1) as u32; Ok(0) });
    r.f("<sl GetMask>", |_, c| { w32(x!(c, 1), of(c).mask); Ok(0) });
    // what a file is made of: numbers with the names that Android has for them
    r.f("<sl MetaCount>", |_, c| { w32(x!(c, 1), if of(c).tune.is_some() { META.len() as u32 } else { 0 }); Ok(0) });
    r.f("<sl MetaKeySize>", |_, c| Ok(match META.get(x!(c, 1) as u32 as usize) { Some(k) => { w32(x!(c, 2), k.len() as u32 + 29); 0 } None => 2 }));
    r.f("<sl MetaValueSize>", |_, c| Ok(if (x!(c, 1) as u32 as usize) < META.len() { w32(x!(c, 2), 32); 0 } else { 2 }));
    r.f("<sl MetaKey>", |_, c| {
        let (Some(k), size, to) = (META.get(x!(c, 1) as u32 as usize), x!(c, 2) as u32 as usize, x!(c, 3)) else { return Ok(2) };
        if to == 0 || size < k.len() + 25 { return Ok(2); }
        meta(to, 1, k.len() as u32 + 1);
        unsafe { std::ptr::copy_nonoverlapping(k.as_ptr(), (to + 24) as usize as *mut u8, k.len()); *((to + 24) as usize as *mut u8).add(k.len()) = 0; }
        Ok(0)
    });
    r.f("<sl MetaValue>", |_, c| {
        let (i, size, to) = (x!(c, 1) as u32 as usize, x!(c, 2) as u32, x!(c, 3));
        if i >= META.len() || to == 0 || size < 28 { return Ok(2); }
        let f = of(c).tune.as_ref().map_or(Default::default(), |t| t.info());
        meta(to, 0, 4);
        w32(to + 24, [f.ch, f.rate, 16, 16, if f.ch == 1 { 4 } else { 3 }, 2][i]);
        Ok(0)
    });
    // ---- the queue ----
    r.f("<sl Enqueue>", |vm, c| {
        let p = of(c);
        let (at, n) = (x!(c, 1), x!(c, 2) as u32 as usize);
        if let Some(r) = &mut p.room { if at == 0 || n < 2 { return Ok(2); } r.push_back((at, n)); wake(vm, p); return Ok(0); }
        let Some(v) = &p.voice else { return Ok(1) };
        v.feed(vm, data(at, n));
        let e = v.count(vm).1;
        p.ends.push_back(e);
        wake(vm, p);
        Ok(0)
    });
    r.f("<sl Clear>", |vm, c| { let p = of(c); if let Some(v) = &p.voice { v.clear(vm); } p.ends.clear(); if let Some(r) = &mut p.room { r.clear(); } Ok(0) });
    r.f("<sl QueueState>", |vm, c| { let p = of(c); let heard = p.voice.as_ref().map_or(0, |v| v.count(vm).0); let n = p.room.as_ref().map_or_else(|| p.ends.iter().filter(|e| **e > heard).count(), |r| r.len()); w32(x!(c, 1), n as u32); w32(x!(c, 1) + 4, p.done); Ok(0) });
    r.f("<sl QueueCallback>", |_, c| { let p = of(c); p.call = x!(c, 1); p.user = x!(c, 2); if p.itf == 0 { p.itf = x!(c, 0); } Ok(0) });
    // ---- volume and speed ----
    r.f("<sl SetLevel>", |_, c| { let p = of(c); p.level = (x!(c, 1) as i16 as i32).min(0); volume(p); Ok(0) });
    r.f("<sl GetLevel>", |_, c| { let p = of(c); unsafe { *(x!(c, 1) as usize as *mut i16) = p.level as i16; } Ok(0) });
    r.f("<sl GetMax>", |_, c| { unsafe { *(x!(c, 1) as usize as *mut i16) = 0; } Ok(0) });
    r.f("<sl SetMute>", |_, c| { let p = of(c); p.mute = x!(c, 1) as u32 != 0; volume(p); Ok(0) });
    r.f("<sl GetMute>", |_, c| { w32(x!(c, 1), of(c).mute as u32); Ok(0) });
    r.f("<sl SetPan>", |_, c| { let p = of(c); p.pan = (x!(c, 1) as i16 as i32).clamp(-1000, 1000); volume(p); Ok(0) });
    r.f("<sl GetPan>", |_, c| { let p = of(c); unsafe { *(x!(c, 1) as usize as *mut i16) = p.pan as i16; } Ok(0) });
    r.f("<sl SetRate>", |vm, c| { let p = of(c); p.speed = (x!(c, 1) as i16 as i32).max(1) as u32; if let Some(v) = &p.voice { v.rate(vm, p.rate * p.speed / 1000); } Ok(0) });
    r.f("<sl GetRate>", |_, c| { let p = of(c); unsafe { *(x!(c, 1) as usize as *mut i16) = p.speed as i16; } Ok(0) });
    r.f("<sl RateProps>", |_, c| { w32(x!(c, 1), 2); Ok(0) });
    r.f("<sl RateProps1>", |_, c| { w32(x!(c, 2), 2); Ok(0) });
    r.f("<sl RateRange>", |_, c| { for (i, v) in [(2, 500i16), (3, 2000), (4, 1)] { if x!(c, i) != 0 { unsafe { *(x!(c, i) as usize as *mut i16) = v; } } } w32(x!(c, 5), 2); Ok(0) });
    r.f("<sl SetLoop>", |_, c| { of(c).again = x!(c, 1) as u32 != 0; Ok(0) });

    // ---- AAudio ----
    const BAD: u64 = -898i32 as u32 as u64;
    const NULL: u64 = -885i32 as u32 as u64;
    r.f("AAudio_createStreamBuilder", |_, c| { w64(x!(c, 0), crate::handle(Player { a: true, state: 2, ..Default::default() })); Ok(0) });
    r.f("AAudioStreamBuilder_delete", |_, c| { if x!(c, 0) == 0 { return Ok(NULL); } unsafe { drop(Box::from_raw(player(x!(c, 0)))) } Ok(0) });
    for n in ["DeviceId", "SharingMode", "PerformanceMode", "Usage", "ContentType", "InputPreset", "SessionId", "AllowedCapturePolicy", "PrivacySensitive"] { r.f(Box::leak(format!("AAudioStreamBuilder_set{n}").into_boxed_str()), |_, _| Ok(0)); }
    r.f("AAudioStreamBuilder_setSampleRate", |_, c| { player(x!(c, 0)).rate = x!(c, 1) as u32; Ok(0) });
    for n in ["AAudioStreamBuilder_setChannelCount", "AAudioStreamBuilder_setSamplesPerFrame"] { r.f(n, |_, c| { player(x!(c, 0)).ch = x!(c, 1) as u32; Ok(0) }); }
    r.f("AAudioStreamBuilder_setFormat", |_, c| { player(x!(c, 0)).fmt = x!(c, 1) as u32; Ok(0) });
    r.f("AAudioStreamBuilder_setDirection", |_, c| { player(x!(c, 0)).mask = x!(c, 1) as u32; Ok(0) });
    r.f("AAudioStreamBuilder_setBufferCapacityInFrames", |_, c| { player(x!(c, 0)).cap = x!(c, 1) as u32; Ok(0) });
    r.f("AAudioStreamBuilder_setFramesPerDataCallback", |_, c| { player(x!(c, 0)).burst = x!(c, 1) as u32; Ok(0) });
    r.f("AAudioStreamBuilder_setDataCallback", |_, c| { let p = player(x!(c, 0)); p.call = x!(c, 1); p.user = x!(c, 2); Ok(0) });
    r.f("AAudioStreamBuilder_setErrorCallback", |_, _| Ok(0));
    r.f("AAudioStreamBuilder_openStream", |vm, c| {
        let b = player(x!(c, 0));
        if b.mask == 1 { return Ok(-889i32 as u32 as u64); } // nothing to record from
        let rate = if b.rate == 0 { crate::fw::audio::RATE } else { b.rate };
        let ch = if b.ch == 0 { 2 } else { b.ch };
        let fmt = if b.fmt == 0 { 2 } else { b.fmt };
        if !matches!(fmt, 1 | 2) || ch > 8 || !(4000..=192_000).contains(&rate) { return Ok(-883i32 as u32 as u64); }
        let v = Voice::new(vm, rate, ch, if fmt == 1 { 2 } else { 4 });
        let burst = if b.burst > 0 { b.burst } else { rate / 100 };
        let p = Player { a: true, voice: Some(v), rate, ch, fmt, frame: ch * if fmt == 1 { 2 } else { 4 }, call: b.call, user: b.user, burst, cap: b.cap.max(burst * 4), level: (burst * 2) as i32, state: 2, ..Default::default() };
        w64(x!(c, 1), crate::handle(p));
        Ok(0)
    });
    r.f("AAudioStream_requestStart", |vm, c| {
        let h = x!(c, 0);
        let p = player(h);
        p.on = true; p.state = 4;
        if let Some(v) = &p.voice { v.run(vm, true); }
        if p.call != 0 && !p.asked { p.asked = true; return start_thread(vm, c, h); }
        wake(vm, p);
        Ok(0)
    });
    fn halt(vm: &mut Vm, c: &mut Ctx, state: i32) -> NRes { let p = player(c.cpu.x[0]); p.on = false; p.state = state; if let Some(v) = &p.voice { v.run(vm, false); } Ok(0) }
    r.f("AAudioStream_requestPause", |vm, c| halt(vm, c, 6));
    r.f("AAudioStream_requestStop", |vm, c| halt(vm, c, 10));
    r.f("AAudioStream_requestFlush", |vm, c| { let p = player(x!(c, 0)); if let Some(v) = &p.voice { v.clear(vm); } p.state = 8; Ok(0) });
    r.f("AAudioStream_release", |vm, c| { if x!(c, 0) == 0 { return Ok(NULL); } let p = player(x!(c, 0)); if let Some(t) = settle(vm, c, p) { return Err(t); } p.state = 11; if let Some(v) = p.voice.take() { v.close(vm); } Ok(0) });
    r.f("AAudioStream_close", |vm, c| {
        if x!(c, 0) == 0 { return Ok(NULL); }
        let p = player(x!(c, 0));
        if let Some(t) = settle(vm, c, p) { return Err(t); }
        if let Some(v) = p.voice.take() { v.close(vm); }
        p.dead = true;
        if !p.asked { unsafe { drop(Box::from_raw(p)) } } else { wake(vm, p); }
        Ok(0)
    });
    r.f("AAudioStream_getState", |_, c| Ok(player(x!(c, 0)).state as u64));
    r.f("AAudioStream_waitForStateChange", |_, c| { let p = player(x!(c, 0)); w32(x!(c, 2), p.state as u32); Ok(0) });
    // int write(stream, buffer, frames, nanoseconds): waits for room
    r.f("AAudioStream_write", |vm, c| {
        let p = player(x!(c, 0));
        let (at, n, wait) = (x!(c, 1), x!(c, 2) as i32, x!(c, 3) as i64);
        if n < 0 { return Ok(BAD); }
        let Some(v) = &p.voice else { return Ok(-895i32 as u32 as u64) };
        let (heard, given, _) = v.count(vm);
        let room = (p.level as u64).max(p.burst as u64).saturating_sub(given - heard);
        let now = vm.host.now();
        let until = match c.pend { Pend::Until(t) => t, _ => now.saturating_add(wait.max(0) as u64) };
        if room == 0 && n > 0 && wait > 0 && now < until && p.on {
            c.pend = Pend::Until(until);
            vm.t().wake_at = until.min(now + p.burst as u64 * 500_000_000 / p.rate as u64);
            return Err(Trap::Block(Wait::Sleep));
        }
        let k = room.min(n as u64);
        v.feed(vm, data(at, (k * p.frame as u64) as usize));
        Ok(k)
    });
    r.f("AAudioStream_read", |_, _| Ok(-890i32 as u32 as u64));
    macro_rules! ag { ($($n:expr, $p:ident => $v:expr;)*) => { $(r.f(concat!("AAudioStream_get", $n), |_, c| { let $p = player(x!(c, 0)); let _ = &$p; Ok(($v) as u32 as u64) });)* } }
    ag! { "SampleRate", p => p.rate; "ChannelCount", p => p.ch; "SamplesPerFrame", p => p.ch; "Format", p => p.fmt; "FramesPerBurst", p => p.burst; "FramesPerDataCallback", p => if p.call != 0 { p.burst } else { 0 }; "BufferCapacityInFrames", p => p.cap; "BufferSizeInFrames", p => p.level;
        "DeviceId", _p => 1; "SharingMode", _p => 1; "PerformanceMode", _p => 10; "Direction", _p => 0; "SessionId", _p => -1i32; "Usage", _p => 1; "ContentType", _p => 2; "InputPreset", _p => 6; "AllowedCapturePolicy", _p => 1; }
    r.f("AAudioStream_setBufferSizeInFrames", |_, c| { let p = player(x!(c, 0)); p.level = (x!(c, 1) as i32).clamp(p.burst as i32, p.cap as i32); Ok(p.level as u64) });
    r.f("AAudioStream_getXRunCount", |vm, c| Ok(player(x!(c, 0)).voice.as_ref().map_or(0, |v| v.count(vm).2 as u64)));
    r.f("AAudioStream_getFramesWritten", |vm, c| Ok(player(x!(c, 0)).voice.as_ref().map_or(0, |v| v.count(vm).1)));
    r.f("AAudioStream_getFramesRead", |vm, c| Ok(player(x!(c, 0)).voice.as_ref().map_or(0, |v| v.count(vm).0)));
    r.f("AAudioStream_getTimestamp", |vm, c| { let n = player(x!(c, 0)).voice.as_ref().map_or(0, |v| v.count(vm).0); if n == 0 { return Ok(-895i32 as u32 as u64); } w64(x!(c, 2), n); w64(x!(c, 3), vm.host.now()); Ok(0) });
    for n in ["AAudioStream_isMMapUsed", "AAudioStream_isPrivacySensitive"] { r.f(n, |_, _| Ok(0)); }
    r.f("AAudio_convertResultToText", |_, c| Ok(if x!(c, 0) as i32 == 0 { b"AAUDIO_OK\0".as_ptr() } else { b"AAUDIO_ERROR\0".as_ptr() } as usize as u64));
    r.f("AAudio_convertStreamStateToText", |_, _| Ok(b"AAUDIO_STREAM_STATE\0".as_ptr() as usize as u64));
}
