// Some texts follow Android (Apache-2.0), see NOTICE
//! android.os, android.util and the glue for in-process system services.
//!
//! There is no binder driver. A "remote" interface is a local object, so a
//! system call is a virtual call. `Sys.implement(AbstractStub.class)` lets a
//! service override only the methods it cares about; the VM makes up the rest.
use super::*;
use crate::class::*;
use crate::heap::*;
use crate::natives::io::{fd_int, new_fd};
use crate::natives::lang::err;
use crate::vm::*;
use std::collections::VecDeque;

// ---- parcels ----
#[derive(Default)]
pub struct Parcel { pub d: Vec<u8>, pub pos: usize, objs: Vec<u32>, /* descriptors of its own, which end with it */ fds: Vec<i32>, anys: Vec<Rc<dyn std::any::Any>> }
/// Things that live on the Rust side travel in a parcel as they are, there is no other process to send them to.
pub fn parcel_put(p: i64, x: Rc<dyn std::any::Any>) { let p = pc(p); p.anys.push(x); let i = p.anys.len() as u32 - 1; for v in [ANY, 0, i, 0, 0, 0] { p.put(&v.to_le_bytes()); } }
pub fn parcel_get<T: Clone + 'static>(p: i64) -> Option<T> { let p = pc(p); let b = p.take(24)?; if b[..4] != ANY.to_le_bytes() { return None; } let i = u32::from_le_bytes(b[8..12].try_into().unwrap()); p.anys.get(i as usize)?.downcast_ref::<T>().cloned() }
/// The thing itself instead of another one like it
pub fn parcel_any<T: 'static>(p: i64) -> Option<Rc<T>> { let p = pc(p); let b = p.take(24)?; if b[..4] != ANY.to_le_bytes() { return None; } let i = u32::from_le_bytes(b[8..12].try_into().unwrap()); p.anys.get(i as usize)?.clone().downcast::<T>().ok() }
/// How the data tells where a binder is, and where a thing of the Rust side
const BINDER: u32 = 0x7362_2a85;
const ANY: u32 = 0x616e_2a85;
pub(super) fn pc(p: i64) -> &'static mut Parcel { unsafe { &mut *(p as usize as *mut Parcel) } }
impl Parcel {
    pub(super) fn put(&mut self, b: &[u8]) {
        let e = self.pos + (b.len() + 3 & !3);
        if self.d.len() < e { self.d.resize(e, 0); }
        self.d[self.pos..self.pos + b.len()].copy_from_slice(b);
        self.pos = e;
    }
    fn take(&mut self, n: usize) -> Option<&[u8]> { let e = self.pos.checked_add(n + 3 & !3)?; if e > self.d.len() { return None; } let s = self.pos; self.pos = e; Some(&self.d[s..s + n]) }
    /// An object that lives, by its number
    fn put_binder(&mut self, vm: &mut Vm, r: Ref) { let g = if r == 0 { 0 } else { vm.global(r) }; if g != 0 { self.objs.push(g); } for v in [BINDER, 0, g, 0, 0, 0] { self.put(&v.to_le_bytes()); } }
    fn binder(&mut self, vm: &Vm) -> Ref { { let Some(b) = self.take(24) else { return 0 }; let g = u32::from_le_bytes(b[8..12].try_into().unwrap()); if b[..4] == BINDER.to_le_bytes() && self.objs.contains(&g) { vm.globals[g as usize] } else { 0 } } }
    pub(super) fn i32(&mut self) -> i32 { self.take(4).map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap())) }
    pub(super) fn i64(&mut self) -> i64 { self.take(8).map_or(0, |b| i64::from_le_bytes(b.try_into().unwrap())) }
    fn str16(&mut self, vm: &mut Vm) -> Ref { let n = self.i32(); if n < 0 { return 0; } let v: Vec<u16> = match self.take((n as usize + 1) * 2) { Some(b) => b[..n as usize * 2].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(), None => return 0 }; vm.str_utf16(&v) }
}
fn wstr16(vm: &Vm, p: &mut Parcel, s: Ref) {
    if s == 0 { p.put(&(-1i32).to_le_bytes()); return; }
    let mut v = vm.str_to16(s);
    p.put(&(v.len() as i32).to_le_bytes());
    v.push(0);
    let b: Vec<u8> = v.iter().flat_map(|c| c.to_le_bytes()).collect();
    p.put(&b);
}
/// Marks a descriptor in the data of a parcel
const FILE: u32 = 0x6664_2a85;
/// The ARM64 libraries of an APK
fn libs(z: &crate::zip::Zip) -> impl Iterator<Item = (String, crate::zip::Entry)> + '_ {
    (0..z.count).filter_map(|i| { let e = crate::zip::Entry::at(z.nth(i)); let f = String::from_utf8_lossy(e.name.strip_prefix(b"lib/arm64-v8a/")?).into_owned(); if f.is_empty() { None } else { Some((f, e)) } })
}
fn appear(vm: &mut Vm, z: &crate::zip::Zip, all: Vec<(String, crate::zip::Entry)>, d: &str) { for (f, e) in all { vm.ext.files.lazy.insert(format!("{d}/{f}"), crate::vfs::Lazy { data: z.raw(&e), deflated: e.method != 0, size: e.size as u64, from: (z.path.clone(), z.offset(&e) as u64) }); } }
/// The same in the process of a program: it sees the libraries that the app sees.
pub fn show(vm: &mut Vm, zip: &str, d: &str) { if let Some(z) = crate::zip::Zip::open(vm, zip) { let all = libs(&z).collect(); appear(vm, &z, all, d); } }
/// Live objects lie in the data by their numbers: give those of one kind others.
fn renumber(d: &mut [u8], kind: u32, f: &mut dyn FnMut(u32) -> Option<u32>) {
    let mut i = 0;
    while i + 24 <= d.len() {
        let x = &mut d[i..i + 24];
        if x[..4] == kind.to_le_bytes() && x[4..8] == [0; 4] && x[12..].iter().all(|b| *b == 0) {
            if let Some(n) = f(u32::from_le_bytes(x[8..12].try_into().unwrap())) { x[8..12].copy_from_slice(&n.to_le_bytes()); i += 24; continue; }
        }
        i += 4;
    }
}
fn clear(vm: &mut Vm, p: &mut Parcel) { for g in p.objs.drain(..) { vm.drop_global(g); } p.d = Vec::new(); p.pos = 0; for fd in std::mem::take(&mut p.fds) { let _ = crate::a64::proc::close(vm, fd); } p.anys.clear(); }

// ---- looper ----
pub enum Cb { Vsync(u32), Input(u32, InputEv), Call(u32, &'static str, &'static str, Vec<u32>) }
#[derive(Clone, Copy, Debug)]
/// `down` in ms, `time` in ns
pub struct InputEv { pub action: i32, pub x: f32, pub y: f32, pub down: i64, pub time: i64, pub key: i32, pub meta: i32 }
#[derive(Default)]
pub struct Looper { pub woken: bool, pub polling: bool, pub cbs: VecDeque<Cb>, pub timers: Vec<(u64, u32)>, /* the beat it heard of last, and the work of its thread until then */ pub beat: u64, pub spent: u64, deadline: u64, /* the last picture is just done; what was let through since */ late: bool, early: u32, pub tid: u32, pub fds: Vec<Watch>, /* files that MessageQueue wants to hear about, and what of them: 1 something to read, 2 room to write */ pub heard: Vec<Heard> }
/// A file and not its number: when nobody has it open any more nothing is heard of it, whoever gets the number next. (As epoll does it.)
#[derive(Clone)]
pub struct Heard { fd: i32, of: std::rc::Weak<std::cell::RefCell<crate::vfs::OpenFile>>, what: u32 }
impl Heard { fn here(&self, vm: &Vm) -> bool { self.of.upgrade().is_some_and(|f| vm.ext.files.get(self.fd).is_ok_and(|g| Rc::ptr_eq(&f, &g))) } }
/// A file that native code wants to hear about: from the looper by a call, or by a number.
#[derive(Clone, Copy)]
pub struct Watch { pub fd: i32, pub ident: i32, pub call: u64, pub data: u64 }

pub fn wake_looper(vm: &mut Vm, l: u32) {
    let mut main = false;
    for t in vm.threads.iter_mut().flatten() { if t.wait == Wait::Poll(l) { t.wait = Wait::None; t.wake_at = u64::MAX; main |= t.id == vm.main_tid; } }
    if main { vm.called(vm.main_tid); }
}
/// One more looper, for the current thread; the first place stays empty.
pub fn new_looper(vm: &mut Vm) -> u32 { let tid = vm.t().id; let l = &mut vm.ext.fw.loopers; if l.is_empty() { l.push(Looper::default()); } l.push(Looper { tid, ..Default::default() }); l.len() as u32 - 1 }
/// What a MessageQueue wants to know about a file; nothing: it is no longer interested
fn listen(vm: &mut Vm, l: u32, fd: i32, what: u32) {
    let of = vm.ext.files.get(fd).map(|f| Rc::downgrade(&f));
    let h = &mut vm.ext.fw.loopers[l as usize].heard;
    h.retain(|x| x.fd != fd);
    if let (Ok(of), true) = (of, what != 0) { h.push(Heard { fd, of, what }); }
}
/// The looper of the current thread, 0 if it has none.
pub fn looper_of(vm: &mut Vm) -> u32 { let t = vm.t().id; vm.ext.fw.loopers.iter().rposition(|l| l.tid == t).unwrap_or(0) as u32 }
fn poll_once(vm: &mut Vm, a: A) -> NRes {
    let id = a.j(1) as u32;
    if !vm.ext.fw.loopers[id as usize].fds.is_empty() {
        // a native callback that was interrupted goes on first
        let fp = vm.t().fp;
        if vm.ctx().map_or(false, |c| c.frames.last().map_or(false, |f| f.vmfp == fp)) { return crate::a64::proc::pump(vm, crate::a64::proc::SLICE); }
        vm.ext.files.now = vm.host.now();
        let hit = vm.ext.fw.loopers[id as usize].fds.iter().find(|f| f.call != 0 && vm.ext.files.readable(f.fd)).copied();
        if let Some(Watch { fd, call, data, .. }) = hit { return crate::a64::proc::call(vm, call, &[fd as u64, 1, data], |vm, r, st| { if r as i32 == 0 { vm.ext.fw.loopers[st[0] as usize].fds.retain(|f| f.fd != st[1] as i32); } Ok(0) }, &[id as u64, fd as u64]); }
    }
    if !vm.ext.fw.loopers[id as usize].heard.is_empty() {
        vm.ext.files.now = vm.host.now();
        let mut l = std::mem::take(&mut vm.ext.fw.loopers[id as usize].heard);
        l.retain(|h| h.here(vm));
        vm.ext.fw.loopers[id as usize].heard = l.clone();
        let hit = l.into_iter().find_map(|Heard { fd, what: w, .. }| {
            let r = crate::a64::proc::ready(vm, fd, w & 1 | (w & 2) << 1);
            // (whatever has gone wrong or is over is an error, 4)
            let e = r & 1 | (r & 4) >> 1 | if r & 0x38 != 0 { 4 } else { 0 };
            if e == 0 { None } else { Some((fd, e)) }
        });
        if let Some((fd, e)) = hit {
            let t = vm.t();
            (t.nstate, t.wake_at) = (0, u64::MAX);
            // next time another one comes first
            let h = &mut vm.ext.fw.loopers[id as usize].heard;
            if let Some(i) = h.iter().position(|x| x.fd == fd) { let x = h.remove(i); h.push(x); }
            let c = vm.boot("Landroid/os/MessageQueue;");
            let m = vm.method(c, "dispatchEvents", "(II)I");
            return Err(Trap::call(m, &[a.r(0), fd as u32, e]).then(|vm, st, r| {
                let v = match r { Ok(v) => v as u32, Err(e) => return Err(Trap::Throw(e)) };
                // (what it has closed or taken away meanwhile stays away)
                let h = &mut vm.ext.fw.loopers[st[0] as usize].heard;
                if let Some(i) = h.iter().position(|x| x.fd == st[1] as i32) { if v == 0 { h.remove(i); } else { h[i].what = v; } }
                Ok(0)
            }, &[id, fd as u32], 0));
        }
    }
    let ms = a.i(3);
    let now = vm.host.now();
    let main = id == vm.ext.fw.main_looper;
    // whatever it was doing, that is over
    if main { vm.ext.fw.pulse.rest(); }
    let t = vm.t();
    let l = &mut vm.ext.fw.loopers[id as usize];
    if t.nstate == 0 { l.deadline = if ms < 0 { u64::MAX } else { now + ms as u64 * 1_000_000 }; }
    let first = t.nstate == 0;
    t.nstate = 1;
    l.polling = false;
    // While an app needs longer than a beat for a picture, the next one is always due already. Between two of them it gets
    // the touches that wait or one of the other things, or those would wait for ever.
    // For the same beat the app comes first: what moves by itself is in its picture, too, and there is only one.
    let half = vm.ext.fw.pulse.every() / 2;
    let due = l.timers.iter().enumerate().filter(|x| x.1.0 <= now).min_by_key(|x| x.1.0 + if x.1.1 == 0 { half } else { 0 }).map(|x| x.0);
    let turn = l.late && match l.cbs.front() { None => false, Some(Cb::Input(..)) => l.early < 8, Some(_) => l.early == 0 };
    if let Some(i) = due.filter(|_| !turn) {
        (l.late, l.early) = (true, 0);
        let (mut at, r) = l.timers.swap_remove(i);
        t.wake_at = u64::MAX;
        if main { at = vm.ext.fw.pulse.begin(at, now); } else { (l.beat, l.spent) = (at, t.ns + now.saturating_sub(vm.since)); }
        if r == 0 { super::view::rt_frame(vm); return Ok(0); }
        vm.ext.fw.frames += 1;
        let f = vm.ext.fw.frames;
        let w = vm.globals[r as usize];
        let o = if w == 0 { 0 } else { vm.heap.r32(w, vm.heap.referent_off) };
        if o == 0 { return Ok(0); }
        let c = vm.boot("Landroid/view/DisplayEventReceiver;");
        let m = vm.method(c, "dispatchVsync", "(JJI)V");
        return Err(Trap::call(m, &[o, at as u32, (at >> 32) as u32, 0, 0, f]));
    }
    if let Some(c) = l.cbs.pop_front() {
        (l.late, l.early) = (l.late && due.is_some(), l.early + 1);
        t.wake_at = u64::MAX;
        return crate::fw::input::deliver(vm, c);
    }
    if l.woken { l.woken = false; t.wake_at = u64::MAX; return Ok(0); }
    if ms == 0 || (!first && now >= l.deadline) { t.wake_at = u64::MAX; return Ok(0); }
    l.late = false;
    l.polling = true;
    t.wake_at = l.timers.iter().map(|x| x.0).min().unwrap_or(u64::MAX).min(l.deadline);
    if !l.fds.is_empty() || !l.heard.is_empty() { let at = l.fds.iter().map(|w| w.fd).chain(l.heard.iter().map(|w| w.fd)).map(|fd| vm.ext.files.rings(fd)).min().unwrap_or(u64::MAX); let t = vm.t(); t.wake_at = t.wake_at.min(at); }
    Err(Trap::Block(Wait::Poll(id)))
}
pub fn schedule_vsync(vm: &mut Vm, recv: u32) {
    let (l, g) = vm.ext.fw.receivers[recv as usize];
    let at = super::pulse::next_for(vm, l);
    let lo = &mut vm.ext.fw.loopers[l as usize];
    if lo.timers.iter().any(|x| x.1 == g) { return; }
    lo.timers.push((at, g));
    for t in vm.threads.iter_mut().flatten() { if t.wait == Wait::Poll(l) && t.wake_at > at { t.wake_at = at; } }
}

/// The app ends its process. Atm knows what goes on afterwards in a new one, or whether it is about another process.
pub fn end(vm: &mut Vm, code: i32, kill: bool) -> NRes {
    let c = vm.boot("Ltinydroid/Atm;");
    let m = vm.method(c, "ending", "(Z)Z");
    Err(Trap::call(m, &[kill as u32]).then(|_, st, r| if r.map_or(true, |x| x as u32 & 1 != 0) { Err(Trap::Exit(st[0] as i32)) } else { Ok(0) }, &[code as u32], 0))
}

/// kill(2): programs that the app has started, and this process. Is there one of this number?
pub fn kill(vm: &mut Vm, pid: i32, sig: i32) -> Result<bool, Trap> {
    if crate::adb::exec::kill(vm, pid, sig).is_some() { return Ok(true); }
    if pid == 4321 && matches!(sig, 9 | 15) { end(vm, 128 + sig, true)?; }
    Ok(pid == 4321)
}

/// Number of a user or group that Android has a name for, else -1.
fn user(n: &str) -> i32 {
    if let Some(a) = n.strip_prefix("u0_a").and_then(|x| x.parse::<i32>().ok()) { return 10000 + a; }
    const NAMES: [&str; 20] = ["system", "radio", "bluetooth", "graphics", "input", "audio", "camera", "log", "compass", "mount", "wifi", "adb", "install", "media", "dhcp", "sdcard_rw", "vpn", "keystore", "usb", "drm"];
    match n { "root" => 0, "shell" => 2000, "cache" => 2001, "diag" => 2002, "net_bt_admin" => 3001, "net_bt" => 3002, "inet" => 3003, "net_raw" => 3004, "net_admin" => 3005, "everybody" => 9997, "misc" => 9998, "nobody" => 9999, _ => NAMES.iter().position(|x| *x == n).map_or(-1, |i| 1000 + i as i32) }
}

// ---- services ----
/// Answer for a service method nobody implements.
fn auto(vm: &mut Vm, a: A) -> NRes {
    let m = vm.cm;
    let _ = a;
    if vm.trace & T_NATIVE != 0 || !vm.ext.fw.auto_seen.contains(&m) {
        vm.ext.fw.auto_seen.insert(m);
        if vm.trace & T_NATIVE != 0 { let s = vm.mpretty(m); vm.log(3, "auto", &s); }
    }
    let d = vm.mdesc(m);
    let r = &d[d.iter().position(|c| *c == b')').unwrap() + 1..];
    match r {
        b"Ljava/util/List;" => { let c = vm.boot("Ljava/util/ArrayList;"); mk(vm, c, "()V", &[]) }
        b"Ljava/util/Map;" => { let c = vm.boot("Ljava/util/HashMap;"); mk(vm, c, "()V", &[]) }
        b"Landroid/content/pm/ParceledListSlice;" => { let c = vm.boot("Landroid/content/pm/ParceledListSlice;"); let m = vm.method(c, "emptyList", "()Landroid/content/pm/ParceledListSlice;"); Err(Trap::call(m, &[])) }
        [b'[', ..] => { let c = crate::natives::reflect::signature(vm, m)?.1; Ok(vm.heap.new_arr(c, 0) as u64) }
        _ => Ok(0),
    }
}
/// The class that knows all services. Nobody is interrupted in it or in one of them (front.rs `serve`).
fn services(vm: &mut Vm) -> ClassId { let c = vm.boot("Ltinydroid/Services;"); vm.ext.fw.own = (vm.cls(c).dex(), c); c }
fn implement(vm: &mut Vm, a: A) -> NRes {
    let base = vm.class_from_mirror(a.r(0));
    if vm.ext.fw.own.1 == 0 { services(vm); }
    let t = vm.t();
    vm.ensure_init(t, base)?;
    let c = match vm.ext.fw.synth.get(&base) {
        Some(&c) => c,
        None => {
            let k = vm.cls(base);
            let is_if = k.is_interface();
            let ob = vm.k.object;
            let sup = if is_if { ob } else { base };
            let mut todo: Vec<MethodId> = Vec::new();
            let mut sigs: Vec<u32> = Vec::new();
            let mut ifs = vm.interfaces(base).to_vec();
            if is_if { ifs.push(base); }
            for i in ifs {
                for m in vm.virt(i) {
                    let x = vm.mth(m);
                    if x.access() & ACC_ABSTRACT == 0 || sigs.contains(&vm.sig(m)) { continue; }
                    if let Some(f) = vm.lookup_method(sup, vm.sig(m)) { if vm.mth(f).access() & ACC_ABSTRACT == 0 { continue; } }
                    sigs.push(vm.sig(m));
                    todo.push(m);
                }
            }
            for m in vm.virtuals(sup) { let x = vm.mth(m); if x.access() & ACC_ABSTRACT != 0 && !sigs.contains(&vm.sig(m)) { sigs.push(vm.sig(m)); todo.push(m); } }
            let desc: &'static [u8] = Box::leak(format!("{}$Auto;", String::from_utf8_lossy(&k.desc()[..k.desc().len() - 1])).into_bytes().into_boxed_slice());
            let ctor = vm.find_method_sig(sup, Vm::sig_of("<init>", "()V"));
            let own = [base];
            let c = crate::natives::reflect::synth_class(vm, desc, sup, if is_if { &own } else { &[] }, k.loader(), &todo, ctor, auto);
            vm.cls(c).flags |= CF_AUTOSTUB;
            vm.ext.fw.synth.insert(base, c);
            c
        }
    };
    mk(vm, c, "()V", &[])
}
/// Allocate an object and run a constructor on it.
pub fn mk(vm: &mut Vm, c: ClassId, desc: &str, args: &[u32]) -> NRes {
    let t = vm.t();
    vm.ensure_init(t, c)?;
    let o = vm.heap.new_obj(c);
    let m = vm.method(c, "<init>", desc);
    let mut v = vec![o];
    v.extend_from_slice(args);
    Err(Trap::call(m, &v).then(|_, st, _| Ok(st[0] as u64), &[o], 1))
}

/// Mode for games: smooth pictures are what counts, however much memory that takes. Everything that saves memory rests
/// (machine.rs, cold.rs), translated code gets more room, and drawing gets all the processors there are.
pub fn game(vm: &mut Vm, on: bool) {
    if vm.ext.fw.game == on { return; }
    vm.ext.fw.game = on;
    vm.ext.fw.ram_mb = if on { 4096 } else { 512 };
    // the collector comes less often: it costs as much as there is that lives, not as there is garbage
    if !vm.heap.check { vm.heap.young_limit = if on { 8 << 20 } else { 1536 << 10 }; }
    // for apps that choose by these how good a picture they can afford
    for (k, v) in [("ro.config.low_ram", if on { "false" } else { "true" }), ("dalvik.vm.heapsize", if on { "512m" } else { "64m" }), ("dalvik.vm.heapgrowthlimit", if on { "256m" } else { "64m" })] { set_prop(vm, k, v); }
    #[cfg(target_arch = "x86_64")]
    crate::a64::jit::game(on);
    crate::gl::pool::game(on);
    crate::gl::host::prefer_gpu(on);
    vm.host.game(on);
}
/// Processors that apps see. They make as many threads, each with buffers and a stack of its own, but one thread runs them
/// all: two are enough to share work, more would only cost memory. Games compute in several threads because they expect to.
pub fn cores(vm: &Vm) -> u32 { if vm.ext.fw.game { 4 } else { prop(vm, "tinydroid.cores").and_then(|v| v.parse().ok()).unwrap_or(2).clamp(1, 7) } }
fn prop(vm: &Vm, k: &str) -> Option<String> { vm.props.iter().find(|p| p.0 == k).map(|p| p.1.clone()) }
pub fn set_prop(vm: &mut Vm, k: &str, v: &str) { match vm.props.iter_mut().find(|p| p.0 == k) { Some(p) => p.1 = v.into(), None => vm.props.push((k.into(), v.into())) } }
/// What somebody has set himself, for the processes that follow: "name=value", each with a zero after it.
pub const KEPT: &str = "/data/property/set";
pub fn keep_prop(vm: &mut Vm, k: &str, v: &str) {
    use crate::vfs::*;
    let f = &mut vm.ext.files;
    let old = f.slurp(KEPT).unwrap_or_default();
    let mut all: Vec<u8> = old.split_inclusive(|b| *b == 0).filter(|l| !(l.starts_with(k.as_bytes()) && l.get(k.len()) == Some(&b'='))).flatten().copied().collect();
    all.extend(format!("{k}={v}\0").bytes());
    let _ = f.fs.mkdir("/data/property");
    if let Ok(h) = f.fs.open(KEPT, 1 | O_CREAT | O_TRUNC, 0o600) { let _ = f.fs.write(h, 0, &all); f.fs.close(h); }
}

/// A number for something, always the same on this device and of no use on any other. 64 hex digits
fn id(vm: &mut Vm, what: &str) -> String {
    const SEED: &str = "/data/system/seed";
    let s = match vm.ext.files.slurp(SEED) { Some(s) if s.len() == 32 => s, _ => {
        let mut s = vec![0u8; 32];
        vm.host.random(&mut s);
        if let Ok(f) = vm.ext.files.open(SEED, 0o1101, 0o600) { let _ = vm.ext.files.write(f, &s, None); let _ = vm.ext.files.close(f); }
        s
    } };
    let mut h = crate::crypto::Hash::new(crate::crypto::SHA256);
    h.update(&s);
    h.update(what.as_bytes());
    h.finish().iter().map(|b| format!("{b:02x}")).collect()
}
/// What is kept about the accounts of apps, or new content for it. Null if there is nothing, and for whoever has something of the app's on the stack of his thread.
fn vault(vm: &mut Vm, a: A) -> NRes {
    let t = vm.t();
    if !vm.frames(t).iter().all(|f| vm.cls(vm.mth(f.0).class).loader() == 0) { vm.log(5, "tinydroid", "an app has asked for what is kept about accounts"); return Ok(0); }
    const NAME: &str = "app-accounts";
    let b = if a.r(0) == 0 { None } else { Some(vm.heap.bytes(a.r(0)).to_vec()) };
    let r = vm.host.vault(NAME, b.as_deref()).or_else(|| {
        // a host without a place of its own for this: there is one app only, and it is its own
        let p = format!("/data/system/{NAME}");
        let Some(b) = b else { return vm.ext.files.slurp(&p) };
        let f = vm.ext.files.open(&p, 0o1101, 0o600).ok()?;
        let w = vm.ext.files.write(f, &b, None);
        let _ = vm.ext.files.close(f);
        w.ok().map(|_| vec![])
    });
    Ok(match r { Some(b) => vm.arr_bytes(&b) as u64, None => 0 })
}

pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Accounts;");
    n.n("vault", vault);
    n.class("Ltinydroid/Sys;");
    n.n("implement", implement);
    n.n("id", |vm, a| { let w = vm.str_get(a.r(0)); let s = id(vm, &w); Ok(vm.str_new(&s) as u64) });
    n.n("screen", |vm, _| match super::view::grab(vm) { Some(p) => { let v: Vec<i32> = p.iter().map(|c| (c & 0xff00_ff00 | (c & 0xff) << 16 | c >> 16 & 0xff) as i32).collect(); Ok(vm.arr_ints(&v) as u64) } None => Ok(0) });
    n.n("caller", |vm, a| { let t = vm.t().id; let l = &mut vm.ext.fw.callers; l.retain(|x| x.0 != t); if a.i(0) != 0 { l.push((t, a.i(0))); } Ok(0) });
    n.n("memory", |vm, _| { let (r, p) = vm.host.rss_kb(); let p = match vm.host.shown() { (0, _) => p, own => own.0 }; Ok(vm.arr_longs(&[r as i64, p as i64, (vm.heap.used_bytes() >> 10) as i64, vm.nloaded as i64]) as u64) });
    // a parcel that goes to a file: its live objects are taken out, each leaves its place in the list there
    n.n("seal", |vm, a| {
        let p = pc(vm.get_field(a.r(0), "mNativePtr") as i64);
        if !p.fds.is_empty() || !p.anys.is_empty() { return Ok(0); }
        let objs = std::mem::take(&mut p.objs);
        let mut v = vec![];
        renumber(&mut p.d, BINDER, &mut |g| objs.contains(&g).then(|| { v.push(vm.globals[g as usize]); v.len() as u32 }));
        let c = vm.boot("Ljava/lang/Object;");
        let c = vm.array_of(c);
        let r = vm.arr_refs(c, &v);
        for g in objs { vm.drop_global(g); }
        Ok(r as u64)
    });
    n.n("unseal", |vm, a| {
        let p = pc(vm.get_field(a.r(0), "mNativePtr") as i64);
        let n = vm.heap.len(a.r(1));
        let mut objs = vec![];
        renumber(&mut p.d, BINDER, &mut |k| (k != 0 && k <= n).then(|| match vm.heap.r32(a.r(1), 4 + k * 4) { 0 => 0, r => { let g = vm.global(r); objs.push(g); g } }));
        p.objs.append(&mut objs);
        Ok(0)
    });
    n.n("display", |vm, _| { let s = &vm.ext.fw.screen; let mut v = [s.w, s.h, s.dpi, 0, s.turn]; v[3] = super::pulse::speed(vm) as i32; Ok(vm.arr_ints(&v) as u64) });
    n.n("turn", |vm, a| { super::view::turn(vm, a.i(0)); Ok(0) });
    n.n("resize", |vm, a| { super::view::resize(vm, a.i(0).max(64), a.i(1).max(64), a.i(2).max(80)); Ok(0) });
    n.n("game", |vm, a| { game(vm, a.z(0)); Ok(0) });
    n.n("traffic", |vm, _| { let v = vm.host.net_count().map(|x| x as i64); Ok(vm.arr_longs(&v) as u64) });
    n.n("busy", |vm, _| {
        let (me, main, now) = (vm.t().id, vm.main_tid, vm.host.now());
        Ok(vm.threads.iter().flatten().any(|t| t.id != me && t.id != main && !t.dead && !t.held && (matches!(t.wait, Wait::None | Wait::Job) || t.wake_at <= now)) as u64)
    });
    n.n("loud", |vm, _| { vm.ext.fw.audio.again(); Ok(0) });
    n.n("spoken", |vm, a| { let l = crate::natives::world::spoken(crate::natives::bundle::data(vm), &vm.str_get(a.r(0))); Ok(vm.str_new(&l) as u64) });
    n.n("hours", |vm, a| { super::sysui::hours(vm, a.i(0), a.z(1)); Ok(0) });
    n.n("pulse", |vm, a| { vm.ext.fw.pulse.set(a.u(0), a.z(2)); if std::mem::replace(&mut vm.ext.fw.ui.meter, a.z(1)) != a.z(1) { super::sysui::damage_bar(vm); } vm.ext.fw.ui.at = 0; Ok(0) });
    n.n("stats", |vm, _| { let v = [vm.insns as i64, vm.ext.fw.frames as i64, vm.ext.fw.draw_ops as i64]; Ok(vm.arr_longs(&v) as u64) });
    n.n("host", |vm, a| {
        let s = vm.str_get(a.r(0));
        let (k, v) = s.split_once(' ').unwrap_or((&s, ""));
        match k {
            "bar" => { let b = if vm.props.iter().any(|p| p.0 == "tinydroid.window") { 0 } else { v.parse().unwrap_or(1) }; if vm.ext.fw.ui.bar != b { vm.ext.fw.ui.bar = b; vm.ext.fw.ui.at = 0; super::sysui::damage_bar(vm); } }
            "notes" => { vm.ext.fw.ui.notes = v.parse().unwrap_or(0); super::sysui::damage_bar(vm); }
            "toast" => { let (ms, t) = v.split_once(' ').unwrap_or(("2000", v)); let ms = ms.parse().unwrap_or(2000); let t = t.to_string(); super::sysui::toast(vm, &t, ms); }
            // (the host has texts of its own: around the window, on the page of --serve)
            "language" => { crate::lang::speak(v); vm.ext.fw.cmds.push(s.clone()); }
            // the windows have their new size: show them
            "seen" => { let w = &mut vm.ext.fw.screen.wait; *w = (*w).min(1); }
            _ => vm.ext.fw.cmds.push(s.clone()),
        }
        Ok(0)
    });
    n.n("said", |vm, a| {
        let (en, l) = (vm.str_get(a.r(0)), a.r(2));
        let w: Vec<String> = (0..vm.heap.len(l)).map(|i| vm.str_get(vm.heap.r32(l, 8 + i * 4))).collect();
        let s = crate::lang::fill(if a.z(1) { crate::lang::find(&en) } else { &en }, &w.iter().map(|s| s.as_str()).collect::<Vec<_>>());
        Ok(vm.str_new(&s) as u64)
    });
    n.n("adb", |vm, a| { let (o, e) = (vm.str_get(a.r(2)), vm.str_get(a.r(3))); if let Some(s) = &mut vm.ext.adb { s.said.push((a.u(0), a.i(1), o, e)); } Ok(0) });
    n.n("fits", |vm, a| {
        let p = vm.str_get(a.r(0));
        let (mut some, mut ours) = (false, false);
        for p in p.split(':') { let z = match crate::zip::Zip::open(vm, p) { Some(z) => z, None => continue }; for i in 0..z.count { let e = crate::zip::Entry::at(z.nth(i)); if e.name.starts_with(b"lib/") && e.name.ends_with(b".so") { some = true; ours |= e.name.starts_with(b"lib/arm64-v8a/"); } } }
        Ok((!some || ours) as u64)
    });
    n.n("nativeThread", crate::a64::proc::native_thread);
    n.n("loader", |vm, a| { let l = crate::natives::lang::loader_id(vm, a.r(0)); vm.ext.fw.app_loader = l; Ok(0) });
    n.n("certs", |vm, a| {
        // {scheme as one byte, certificate, ...}
        let p = vm.str_get(a.r(0));
        let (k, v) = match crate::zip::Zip::open(vm, &p).and_then(|z| crate::certs::read(&z)) { Some(x) => x, None => return Ok(0) };
        let c = vm.k.prims[Vm::prim_index(b'B')];
        let c = vm.array_of(c);
        let c = vm.array_of(c);
        let mut r = vec![vm.arr_bytes(&[k as u8])];
        for x in v { r.push(vm.arr_bytes(&x)); }
        Ok(vm.arr_refs(c, &r) as u64)
    });
    n.n("libs(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V", |vm, a| {
        // make the archive's libraries appear in a directory
        let (zip, d) = (vm.str_get(a.r(0)), vm.str_get(a.r(1)));
        let z = match crate::zip::Zip::open(vm, &zip) { Some(z) => z, None => return Ok(0) };
        let all: Vec<_> = libs(&z).collect();
        if a.r(2) != 0 && !all.is_empty() && all.iter().all(|(_, e)| e.method == 0 && z.offset(e) % 4096 == 0) { let p = vm.str_get(a.r(2)); vm.ext.fw.inside.push(format!("{p}!/lib/arm64-v8a")); return Ok(0); }
        appear(vm, &z, all, &d);
        Ok(0)
    });
    n.n("libs(Ljava/lang/String;)[Ljava/lang/String;", |vm, a| {
        let p = vm.str_get(a.r(0));
        let l: Vec<String> = p.split(':').filter_map(|p| crate::zip::Zip::open(vm, p)).flat_map(|z| libs(&z).map(|l| l.0).collect::<Vec<_>>()).collect();
        Ok(vm.arr_strs(&l) as u64)
    });
    // what has changed in the shared storage since the last question
    n.n("stirred", |vm, _| {
        let f = &mut vm.ext.files;
        if !f.watch.stirred() { return Ok(0); }
        let b = f.slurp(crate::watch::LOG);
        if b.is_some() { let _ = f.fs.remove(crate::watch::LOG, Some(false)); }
        let l = f.watch.take(b.map(|b| String::from_utf8_lossy(&b).into_owned()));
        Ok(vm.arr_strs(&l) as u64)
    });
    // the files in a folder: their names, and four numbers for each (kind, size, time in ms, number)
    n.n("folder", |vm, a| {
        let d = vm.str_get(a.r(0));
        let l = match vm.ext.files.fs.list(&d) { Ok(l) => l, Err(_) => return Ok(0) };
        let (mut names, mut v) = (vec![], vec![]);
        for n in l { if let Ok(s) = vm.ext.files.fs.stat(&format!("{d}/{n}"), true) { v.extend([s.mode as i64, s.size as i64, s.mtime, s.ino as i64]); names.push(n); } }
        let (n, v) = (vm.arr_strs(&names), vm.arr_longs(&v));
        let c = vm.boot("[Ljava/lang/Object;");
        Ok(vm.arr_refs(c, &[n, v]) as u64)
    });
    n.n("named", |vm, a| { let (n, at) = (vm.str_get(a.r(0)), vm.str_get(a.r(1))); vm.ext.files.fs.name(&n, &at); Ok(0) });
    n.n("setPackage", |vm, a| { vm.ext.fw.pkg = vm.str_get(a.r(0)); *vm.ext.files.watch.who.borrow_mut() = vm.ext.fw.pkg.clone(); let (p, f) = (vm.ext.fw.pkg.clone(), vm.str_get(a.r(1))); crate::robot::begin(vm, &p, &f); Ok(0) });
    n.n("robot", |vm, _| Ok(crate::robot::refused(vm).map_or(0, |s| vm.str_new(&s)) as u64));
    n.n("eager", |vm, a| { vm.ext.files.watch.eager.set(a.i(0) != 0); Ok(0) });
    n.n("trim", |vm, _| { vm.ext.fw.trim = true; vm.heap.gc_request = true; Ok(0) });

    n.class("Landroid/os/FileObserver$ObserverThread;");
    n.n("init", |vm, _| Ok(vm.ext.files.ear(0) as u64));
    n.n("observe", |vm, a| {
        let e = match vm.ext.files.ear_of(a.i(1)) { Ok(e) => e, Err(_) => return Ok(0) };
        let x = e.borrow_mut().news.pop_front();
        let x = match x { Some(x) => x, None => { vm.t().wake_at = u64::MAX; return Err(Trap::Block(Wait::Io(a.i(1), false))); } };
        let s = if x.name.is_empty() { 0 } else { vm.str_new(&x.name) };
        let m = vm.method(vm.heap.class_of(a.r(0)), "onEvent", "(IILjava/lang/String;)V");
        Err(Trap::call(m, &[a.r(0), x.wd as u32, x.mask, s]).then(|_, _, _| Ok(0), &[], 0).catching().retry())
    });
    n.n("startWatching(I[Ljava/lang/String;I[I)V", |vm, a| {
        for i in 0..vm.heap.len(a.r(2)).min(vm.heap.len(a.r(4))) { let p = vm.str_get(vm.heap.r32(a.r(2), 8 + i * 4)); let w = vm.ext.files.hear(a.i(1), &p, a.u(3)).unwrap_or(-1); vm.heap.w32(a.r(4), 8 + i * 4, w as u32); }
        Ok(0)
    });
    n.n("stopWatching(I[I)V", |vm, a| { for i in 0..vm.heap.len(a.r(2)) { let w = vm.heap.r32(a.r(2), 8 + i * 4) as i32; let _ = vm.ext.files.unhear(a.i(1), w); } Ok(0) });
    n.class("Landroid/webkit/WebViewFactory;");
    n.hook("getProvider()Landroid/webkit/WebViewFactoryProvider;", |vm, _| { let c = vm.boot("Ltinydroid/Web;"); let t = vm.t(); vm.ensure_init(t, c)?; let m = vm.method(c, "get", "()Landroid/webkit/WebViewFactoryProvider;"); Err(Trap::call(m, &[])) });
    // the providers of java.security are made when somebody asks for one (Safe.java, and natives/ssl.rs)
    n.class("Landroid/security/net/config/NetworkSecurityConfigProvider;");
    for s in ["install", "handleNewApplication"] { n.n(s, |vm, a| super::codec::ours(vm, a, "Ltinydroid/Safe;")); }
    // services come from our own registry
    n.class("Landroid/os/ServiceManager;");
    n.hook("getService(Ljava/lang/String;)Landroid/os/IBinder;", |vm, a| { let c = services(vm); let t = vm.t(); vm.ensure_init(t, c)?; let m = vm.method(c, "get", "(Ljava/lang/String;)Landroid/os/IBinder;"); Err(Trap::call(m, &[a.r(0)])) });
    n.hook("getServiceOrThrow(Ljava/lang/String;)Landroid/os/IBinder;", |vm, a| { let c = services(vm); let t = vm.t(); vm.ensure_init(t, c)?; let m = vm.method(c, "get", "(Ljava/lang/String;)Landroid/os/IBinder;"); let n = a.r(0); Err(Trap::call(m, &[n]).then(|vm, st, r| match r { Ok(0) => { let s = vm.str_get(st[0]); Err(Trap::New("Landroid/os/ServiceManager$ServiceNotFoundException;", format!("No service published for: {s}"))) } Ok(v) => Ok(v), Err(e) => Err(Trap::Throw(e)) }, &[n], 1)) });
    n.hook("checkService(Ljava/lang/String;)Landroid/os/IBinder;", |vm, a| { let c = services(vm); let t = vm.t(); vm.ensure_init(t, c)?; let m = vm.method(c, "get", "(Ljava/lang/String;)Landroid/os/IBinder;"); Err(Trap::call(m, &[a.r(0)])) });
    n.hook("waitForService(Ljava/lang/String;)Landroid/os/IBinder;", |vm, a| { let c = services(vm); let t = vm.t(); vm.ensure_init(t, c)?; let m = vm.method(c, "get", "(Ljava/lang/String;)Landroid/os/IBinder;"); Err(Trap::call(m, &[a.r(0)])) });
    n.hook("addService(Ljava/lang/String;Landroid/os/IBinder;)V", |_, _| Ok(0));
    n.class("Landroid/util/Log;");
    n.n("isLoggable", |_, a| Ok((a.i(1) >= 4) as u64));
    n.n("logger_entry_max_payload_native", |_, _| Ok(4068));
    n.n("println_native", |vm, a| {
        if a.i(1) < vm.ext.fw.log_min { return Ok(0); }
        let t = if a.r(2) == 0 { String::new() } else { vm.str_get(a.r(2)) };
        let m = vm.str_get(a.r(3));
        vm.log(a.i(1), &t, &m);
        Ok(m.len() as u64)
    });
    n.class("Landroid/util/EventLog;");
    for s in ["writeEvent", "readEvents", "readEventsOnWrapping"] { n.n(s, |_, _| Ok(0)); }
    n.class("Landroid/util/StatsLog;");
    for s in ["write", "writeImpl", "writeRaw", "logStart", "logStop", "logEvent"] { n.n(s, |_, _| Ok(0)); }
    n.class("Lcom/android/internal/util/StatsLogInternal;");
    n.n("write", |_, _| Ok(0));
    n.class("Lcom/android/internal/util/FrameworkStatsLog;");
    n.n("write", |_, _| Ok(0));
    n.n("write_non_chained", |_, _| Ok(0));
    n.class("Landroid/os/SystemClock;");
    n.n("uptimeMillis", |vm, _| Ok(vm.host.now() / 1_000_000));
    n.n("elapsedRealtime", |vm, _| Ok(vm.host.now() / 1_000_000));
    n.n("elapsedRealtimeNanos", |vm, _| Ok(vm.host.now()));
    fn busy(vm: &Vm) -> u64 { vm.t().ns + vm.host.now().saturating_sub(vm.since) }
    n.n("currentThreadTimeMillis", |vm, _| Ok(busy(vm) / 1_000_000));
    n.n("currentThreadTimeMicro", |vm, _| Ok(busy(vm) / 1000));
    n.n("currentTimeMicro", |vm, _| Ok(vm.host.wall_ms() as u64 * 1000));
    n.class("Landroid/os/SystemProperties;");
    n.n("native_get(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", |vm, a| { let k = vm.str_get(a.r(0)); Ok(match prop(vm, &k) { Some(v) if !v.is_empty() => vm.str_new(&v), _ => a.r(1) } as u64) });
    n.n("native_get_int(Ljava/lang/String;I)I", |vm, a| { let k = vm.str_get(a.r(0)); Ok(prop(vm, &k).and_then(|v| v.parse::<i32>().ok()).unwrap_or(a.i(1)) as u32 as u64) });
    n.n("native_get_long(Ljava/lang/String;J)J", |vm, a| { let k = vm.str_get(a.r(0)); Ok(prop(vm, &k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(a.j(1)) as u64) });
    n.n("native_get_boolean(Ljava/lang/String;Z)Z", |vm, a| { let k = vm.str_get(a.r(0)); Ok(match prop(vm, &k).as_deref() { Some("1" | "y" | "yes" | "on" | "true") => 1, Some("0" | "n" | "no" | "off" | "false") => 0, _ => a.u(1) as u64 }) });
    n.n("native_find", |_, _| Ok(0));
    n.n("native_get(J)Ljava/lang/String;", |vm, _| Ok(vm.str_new("") as u64));
    n.n("native_set", |vm, a| { let (k, v) = (vm.str_get(a.r(0)), if a.r(1) == 0 { String::new() } else { vm.str_get(a.r(1)) }); set_prop(vm, &k, &v); Ok(0) });
    n.n("native_add_change_callback", |_, _| Ok(0));
    n.n("native_report_sysprop_change", |_, _| Ok(0));
    n.class("Landroid/os/GraphicsEnvironment;");
    for s in ["isDebuggable", "setLayerPaths", "setGpuStats", "hintActivityLaunch", "setDriverPathAndSphalLibraries", "setAngleInfo", "getShouldUseAngle", "setDebugLayers", "setDebugLayersGLES", "setInjectLayersPrSetDumpable"] { n.n(s, |_, _| Ok(0)); }
    n.class("Landroid/os/incremental/IncrementalManager;");
    for s in ["nativeIsEnabled", "nativeIsIncrementalPath", "nativeUnsafeGetFileSignature"] { n.n(s, |_, _| Ok(0)); }
    n.class("Llibcore/io/Linux;");
    n.n("setxattr", |_, _| Ok(0));
    n.class("Landroid/app/ActivityThread;");
    for s in ["nPurgePendingResources", "nDumpGraphicsInfo", "nInitZygoteChildHeapProfiling"] { n.n(s, |_, _| Ok(0)); }
    n.class("Landroid/app/Activity;");
    n.n("getDlWarning", |_, _| Ok(0));
    n.class("Landroid/os/SELinux;");
    for s in ["setFSCreateContext", "isSELinuxEnabled", "isSELinuxEnforced", "checkSELinuxAccess", "native_restorecon", "setFileContext"] { n.n(s, |_, _| Ok(1)); }
    n.class("Landroid/os/Trace;");
    for s in ["nativeGetEnabledTags", "nativeSetAppTracingAllowed", "nativeSetTracingEnabled", "nativeTraceBegin", "nativeTraceEnd", "nativeTraceCounter", "nativeAsyncTraceBegin", "nativeAsyncTraceEnd"] { n.n(s, |_, _| Ok(0)); }
    n.class("Landroid/os/Process;");
    for s in ["sendSignal", "sendSignalQuiet"] { n.n(s, |vm, a| kill(vm, a.i(0), a.i(1)).map(|_| 0)); }
    for s in ["setCanSelfBackground", "setThreadGroup", "setThreadGroupAndCpuset", "setProcessGroup", "setThreadScheduler", "getThreadScheduler", "setArgV0", "getProcessGroup", "killProcessGroup", "getPids", "setSwappiness", "enableFreezer", "setProcessFrozen"] { n.n(s, |_, _| Ok(0)); }
    n.n("setThreadPriority(I)V", |vm, a| { vm.t().nice = a.i(0).clamp(-20, 19); Ok(0) });
    n.n("setThreadPriority(II)V", |vm, a| { let v = a.i(1).clamp(-20, 19); match vm.by_tid(a.i(0)) { Some(t) => t.nice = v, None if a.i(0) < 0 => return err("Ljava/lang/IllegalArgumentException;", format!("Given thread {} does not exist", a.i(0))), None => {} } Ok(0) });
    n.n("getThreadPriority", |vm, a| Ok(vm.by_tid(a.i(0)).map_or(0, |t| t.nice) as u32 as u64));
    n.n("getElapsedCpuTime", |vm, _| Ok(vm.host.now() / 1_000_000));
    n.n("getExclusiveCores", |vm, _| Ok(vm.arr_ints(&[]) as u64));
    n.n("getTotalMemory", |vm, _| Ok(vm.ext.fw.ram_mb.max(256) as u64 * (1 << 20)));
    n.n("getFreeMemory", |vm, _| Ok(vm.ext.fw.ram_mb.max(256) as u64 * (1 << 19)));
    n.n("getPss", |vm, _| Ok(vm.host.rss_kb().1 * 1024));
    n.n("getRss", |vm, _| { let r = match vm.host.resident().0 { 0 => vm.host.rss_kb().0, r => r } as i64; Ok(vm.arr_longs(&[r, r / 3, r * 2 / 3, 0]) as u64) });
    for k in ["getUidForName", "getGidForName"] { n.n(k, |vm, a| { let s = if a.r(0) == 0 { String::new() } else { vm.str_get(a.r(0)) }; Ok(user(&s) as u32 as u64) }); }
    n.n("readProcLines", |_, _| Ok(0));
    n.n("readProcFile", |_, _| Ok(0));
    n.n("parseProcLine", |_, _| Ok(0));

    // ---- Binder ----
    n.class("Landroid/os/Binder;");
    n.n("getCallingPid", |_, _| Ok(4321));
    n.n("getCallingUid", |vm, _| { let t = vm.t().id; Ok(vm.ext.fw.callers.iter().find(|x| x.0 == t).map_or(vm.ext.uid(), |x| x.1 as _) as u64) });
    n.n("isHandlingTransaction", |_, _| Ok(0));
    n.n("getNativeBBinderHolder", |_, _| Ok(1));
    n.n("getFinalizer", |_, _| Ok(0));
    n.n("getNativeFinalizer", |_, _| Ok(0));
    for s in ["clearCallingIdentity", "restoreCallingIdentity", "clearCallingWorkSource", "restoreCallingWorkSource", "setCallingWorkSourceUid", "getThreadStrictModePolicy", "setThreadStrictModePolicy", "flushPendingCommands", "blockUntilThreadAvailable", "markVintfStability", "setExtension", "getExtension"] { n.n(s, |_, _| Ok(0)); }
    n.n("getCallingWorkSourceUid", |_, _| Ok(u32::MAX as u64));
    n.class("Lcom/android/internal/os/BinderInternal;");
    for s in ["disableBackgroundScheduling", "setMaxThreads", "handleGc", "joinThreadPool", "nSetBinderProxyCountEnabled", "nSetBinderProxyCountWatermarks", "nGetBinderProxyCount", "getContextObject"] { n.n(s, |_, _| Ok(0)); }

    n.class("Landroid/os/Parcel;");
    n.n("nativeCreate", |_, _| Ok(crate::handle(Parcel::default())));
    n.n("nativeDestroy", |vm, a| { let p = pc(a.j(0)); clear(vm, p); unsafe { drop(Box::from_raw(p)) } Ok(0) });
    n.n("nativeFreeBuffer", |vm, a| { clear(vm, pc(a.j(0))); Ok(0) });
    n.n("nativeDataSize", |_, a| Ok(pc(a.j(0)).d.len() as u64));
    n.n("nativeDataAvail", |_, a| { let p = pc(a.j(0)); Ok(p.d.len().saturating_sub(p.pos) as u64) });
    n.n("nativeDataPosition", |_, a| Ok(pc(a.j(0)).pos as u64));
    n.n("nativeDataCapacity", |_, a| Ok(pc(a.j(0)).d.capacity() as u64));
    n.n("nativeSetDataSize", |_, a| { if a.i(2) >= 0 { let p = pc(a.j(0)); p.d.resize(a.u(2) as usize, 0); p.pos = p.pos.min(p.d.len()); } Ok(0) });
    n.n("nativeSetDataPosition", |_, a| { pc(a.j(0)).pos = a.u(2) as usize; Ok(0) });
    n.n("nativeSetDataCapacity", |_, _| Ok(0));
    n.n("nativePushAllowFds", |_, _| Ok(1));
    n.n("nativeRestoreAllowFds", |_, _| Ok(0));
    n.n("nativeWriteByteArray", |vm, a| { let p = pc(a.j(0)); if a.r(2) == 0 { p.put(&(-1i32).to_le_bytes()); return Ok(0); } let b = vm.cut(a.r(2), a.u(3), a.u(4))?; p.put(&(b.len() as i32).to_le_bytes()); p.put(b); Ok(0) });
    n.n("nativeWriteBlob", |vm, a| { let p = pc(a.j(0)); if a.r(2) == 0 { p.put(&(-1i32).to_le_bytes()); return Ok(0); } let b = vm.cut(a.r(2), a.u(3), a.u(4))?; p.put(&(b.len() as i32).to_le_bytes()); p.put(b); Ok(0) });
    n.n("nativeWriteInt", |_, a| { pc(a.j(0)).put(&a.i(2).to_le_bytes()); Ok(0) });
    n.n("nativeWriteLong", |_, a| { pc(a.j(0)).put(&a.j(2).to_le_bytes()); Ok(0) });
    n.n("nativeWriteFloat", |_, a| { pc(a.j(0)).put(&a.u(2).to_le_bytes()); Ok(0) });
    n.n("nativeWriteDouble", |_, a| { pc(a.j(0)).put(&a.j(2).to_le_bytes()); Ok(0) });
    n.n("nativeWriteString16", |vm, a| { wstr16(vm, pc(a.j(0)), a.r(2)); Ok(0) });
    n.n("nativeWriteString8", |vm, a| { let p = pc(a.j(0)); if a.r(2) == 0 { p.put(&(-1i32).to_le_bytes()); return Ok(0); } let mut b = vm.str_get(a.r(2)).into_bytes(); p.put(&(b.len() as i32).to_le_bytes()); b.push(0); p.put(&b); Ok(0) });
    n.n("nativeWriteStrongBinder", |vm, a| { pc(a.j(0)).put_binder(vm, a.r(2)); Ok(0) });
    n.n("nativeWriteFileDescriptor", |vm, a| { let fd = fd_int(vm, a.r(2)); let p = pc(a.j(0)); let fd = vm.ext.files.get(fd).map(|f| vm.ext.files.add_fd(f)).unwrap_or(-1); p.fds.push(fd); for v in [FILE, 0, fd as u32, 0, 0, 0] { p.put(&v.to_le_bytes()); } Ok(0) });
    n.n("nativeCreateByteArray", |vm, a| { let p = pc(a.j(0)); let n = p.i32(); if n < 0 { return Ok(0); } match p.take(n as usize) { Some(b) => { let b = b.to_vec(); Ok(vm.arr_bytes(&b) as u64) } None => Ok(0) } });
    n.n("nativeReadBlob", |vm, a| { let p = pc(a.j(0)); let n = p.i32(); if n < 0 { return Ok(0); } match p.take(n as usize) { Some(b) => { let b = b.to_vec(); Ok(vm.arr_bytes(&b) as u64) } None => Ok(0) } });
    n.n("nativeReadByteArray", |vm, a| { let p = pc(a.j(0)); let n = p.i32(); if n != a.i(3) { return Ok(0); } match p.take(n as usize) { Some(b) => { vm.heap.bytes(a.r(2))[..n as usize].copy_from_slice(b); Ok(1) } None => Ok(0) } });
    n.n("nativeReadInt", |_, a| Ok(pc(a.j(0)).i32() as u32 as u64));
    n.n("nativeReadLong", |_, a| Ok(pc(a.j(0)).i64() as u64));
    n.n("nativeReadFloat", |_, a| Ok(pc(a.j(0)).i32() as u32 as u64));
    n.n("nativeReadDouble", |_, a| Ok(pc(a.j(0)).i64() as u64));
    n.n("nativeReadString16", |vm, a| Ok(pc(a.j(0)).str16(vm) as u64));
    n.n("nativeReadString8", |vm, a| { let p = pc(a.j(0)); let n = p.i32(); if n < 0 { return Ok(0); } match p.take(n as usize + 1) { Some(b) => { let s = String::from_utf8_lossy(&b[..n as usize]).into_owned(); Ok(vm.str_new(&s) as u64) } None => Ok(0) } });
    n.n("nativeReadStrongBinder", |vm, a| Ok(pc(a.j(0)).binder(vm) as u64));
    n.n("nativeReadFileDescriptor", |vm, a| { let p = pc(a.j(0)); match p.take(24) { Some(b) => { let fd = i32::from_le_bytes(b[8..12].try_into().unwrap()); let nf = vm.ext.files.get(fd).map(|f| vm.ext.files.add_fd(f)).unwrap_or(-1); Ok(new_fd(vm, nf) as u64) } None => Ok(0) } });
    n.n("nativeHasFileDescriptors", |_, a| Ok(!pc(a.j(0)).fds.is_empty() as u64));
    n.n("nativeMarshall", |vm, a| { let q = pc(a.j(0)); if !q.objs.is_empty() || !q.anys.is_empty() { return err("Ljava/lang/RuntimeException;", "Tried to marshall a Parcel that contained Binder objects."); } let b = q.d.clone(); Ok(vm.arr_bytes(&b) as u64) });
    n.n("nativeUnmarshall", |vm, a| { let p = pc(a.j(0)); clear(vm, p); p.d = vm.cut(a.r(2), a.u(3), a.u(4))?.to_vec(); p.pos = p.d.len(); Ok(0) });
    n.n("nativeCompareData", |_, a| Ok(if pc(a.j(0)).d == pc(a.j(2)).d { 0 } else { 1 }));
    n.n("nativeAppendFrom", |vm, a| {
        let (p, s) = (pc(a.j(0)), pc(a.j(2)));
        let (o, n) = (a.u(4) as usize, a.u(5) as usize);
        let Some(mut b) = s.d.get(o..o + n).filter(|_| a.i(4) >= 0 && a.i(5) >= 0).map(|b| b.to_vec()) else { return err("Ljava/lang/IllegalArgumentException;", "") };
        // the binders in this part stay alive as long as this parcel, whatever happens to the source
        renumber(&mut b, BINDER, &mut |g| s.objs.contains(&g).then(|| { let r = vm.globals[g as usize]; let k = vm.global(r); p.objs.push(k); k }));
        renumber(&mut b, ANY, &mut |i| s.anys.get(i as usize).map(|x| { p.anys.push(x.clone()); p.anys.len() as u32 - 1 }));
        renumber(&mut b, FILE, &mut |n| { if !s.fds.contains(&(n as i32)) { return None; } let k = vm.ext.files.get(n as i32).map_or(-1, |f| vm.ext.files.add_fd(f)); p.fds.push(k); Some(k as u32) });
        p.put(&b);
        Ok(0)
    });
    n.n("nativeWriteInterfaceToken", |vm, a| { let p = pc(a.j(0)); p.put(&0u32.to_le_bytes()); p.put(&(-1i32).to_le_bytes()); p.put(&0x5359_5354u32.to_le_bytes()); wstr16(vm, p, a.r(2)); Ok(0) });
    n.n("nativeEnforceInterface", |vm, a| { let p = pc(a.j(0)); p.pos += 12; let s = p.str16(vm); if s == 0 || !vm.str_eq(s, a.r(2)) { return err("Ljava/lang/SecurityException;", "Binder invocation to an incorrect interface"); } Ok(0) });
    n.n("nativeReplaceCallingWorkSourceUid", |_, _| Ok(1));
    n.n("nativeReadCallingWorkSourceUid", |_, _| Ok(u32::MAX as u64));
    n.n("nativeGetBlobAshmemSize", |_, _| Ok(0));
    n.n("getGlobalAllocSize", |_, _| Ok(0));
    n.n("getGlobalAllocCount", |_, _| Ok(0));

    // ---- MessageQueue ----
    n.class("Landroid/os/MessageQueue;");
    n.n("nativeInit", |vm, _| { if vm.ext.fw.loopers.is_empty() { vm.ext.fw.loopers.push(Looper::default()); } let tid = vm.t().id; vm.ext.fw.loopers.push(Looper { tid, ..Default::default() }); let id = vm.ext.fw.loopers.len() as u64 - 1; if vm.ext.fw.main_looper == 0 { vm.ext.fw.main_looper = id as u32; } Ok(id) });
    n.n("nativeDestroy", |_, _| Ok(0));
    n.n("nativePollOnce", poll_once);
    n.n("nativeWake", |vm, a| { let l = a.j(0) as u32; vm.ext.fw.loopers[l as usize].woken = true; wake_looper(vm, l); Ok(0) });
    n.n("nativeIsPolling", |vm, a| Ok(vm.ext.fw.loopers[a.j(0) as usize].polling as u64));
    n.n("nativeSetFileDescriptorEvents", |vm, a| { let l = a.j(0) as u32; listen(vm, l, a.i(2), a.u(3)); wake_looper(vm, l); Ok(0) });

    n.class("Landroid/view/DisplayEventReceiver;");
    n.n("nativeInit", |vm, a| { let g = vm.global(a.r(0)); let l = vm.get_field(a.r(1), "mPtr") as u32; if vm.ext.fw.receivers.is_empty() { vm.ext.fw.receivers.push((0, 0)); } vm.ext.fw.receivers.push((l, g)); Ok(vm.ext.fw.receivers.len() as u64 - 1) });
    n.n("nativeDispose", |vm, a| { let (l, g) = vm.ext.fw.receivers[a.j(0) as usize]; if g != 0 { vm.ext.fw.loopers[l as usize].timers.retain(|t| t.1 != g); vm.drop_global(g); vm.ext.fw.receivers[a.j(0) as usize].1 = 0; } Ok(0) });
    n.n("nativeScheduleVsync", |vm, a| { schedule_vsync(vm, a.j(0) as u32); Ok(0) });

    // the time between two beats as it is, whatever the app is told about the screen (Setelan.hz)
    n.class("Landroid/view/Choreographer;");
    n.n("getRefreshRate()F", |vm, _| Ok((super::pulse::speed(vm) as f32).to_bits() as u64));

    n.class("Landroid/os/Debug;");
    n.n("getMemoryInfo(Landroid/os/Debug$MemoryInfo;)V", |vm, a| { let p = vm.host.rss_kb().1; for (k, v) in [("dalvikPss", (vm.heap.used_bytes() >> 10) as u64), ("nativePss", p / 2), ("otherPss", p / 4)] { vm.set_field(a.r(0), k, v); } Ok(0) });
    n.n("getMemoryInfo(ILandroid/os/Debug$MemoryInfo;)Z", |vm, a| { let p = vm.host.rss_kb().1; vm.set_field(a.r(1), "nativePss", p); Ok(1) });
    n.n("getPss()J", |vm, _| Ok(vm.host.rss_kb().1));
    n.n("getPss(I[J[J)J", |vm, _| Ok(vm.host.rss_kb().1));
    for (s, f) in [("getNativeHeapSize", 32u64 << 20), ("getNativeHeapAllocatedSize", 16 << 20), ("getNativeHeapFreeSize", 16 << 20)] { let _ = f; n.n(s, |_, _| Ok(16 << 20)); }
    n.n("getMemInfo", |_, _| Ok(0));
    n.n("getBinderLocalObjectCount", |_, _| Ok(0));

    // setters called by ObjectAnimator without reflection
    n.class("Landroid/animation/PropertyValuesHolder;");
    fn find(vm: &mut Vm, a: A, sig: &str) -> NRes { let c = vm.class_from_mirror(a.r(0)); let s = vm.str_get(a.r(1)); match vm.try_method(c, &s, sig) { Some(m) => Ok(m as u64 + 1), None => err("Ljava/lang/NoSuchMethodError;", format!("no non-static method {}.{s}{sig}", vm.cls(c).name())) } }
    n.n("nGetIntMethod", |vm, a| find(vm, a, "(I)V"));
    n.n("nGetFloatMethod", |vm, a| find(vm, a, "(F)V"));
    n.n("nGetMultipleIntMethod", |vm, a| { let s = format!("({})V", "I".repeat(a.u(2) as usize)); find(vm, a, &s) });
    n.n("nGetMultipleFloatMethod", |vm, a| { let s = format!("({})V", "F".repeat(a.u(2) as usize)); find(vm, a, &s) });
    fn call(vm: &mut Vm, a: A, args: &[u32]) -> NRes { let o = a.r(0); if o == 0 { return Ok(0); } let m = vm.select(vm.heap.class_of(o), a.j(1) as u32 - 1); let mut v = vec![o]; v.extend_from_slice(args); Err(Trap::call(m, &v)) }
    n.n("nCallIntMethod", |vm, a| call(vm, a, &[a.u(3)]));
    n.n("nCallFloatMethod", |vm, a| call(vm, a, &[a.u(3)]));
    n.n("nCallTwoIntMethod", |vm, a| call(vm, a, &[a.u(3), a.u(4)]));
    n.n("nCallTwoFloatMethod", |vm, a| call(vm, a, &[a.u(3), a.u(4)]));
    n.n("nCallFourIntMethod", |vm, a| call(vm, a, &[a.u(3), a.u(4), a.u(5), a.u(6)]));
    n.n("nCallFourFloatMethod", |vm, a| call(vm, a, &[a.u(3), a.u(4), a.u(5), a.u(6)]));
    n.n("nCallMultipleIntMethod", |vm, a| { let v: Vec<u32> = (0..vm.heap.len(a.r(3))).map(|i| vm.heap.r32(a.r(3), 8 + i * 4)).collect(); call(vm, a, &v) });
    n.n("nCallMultipleFloatMethod", |vm, a| { let v: Vec<u32> = (0..vm.heap.len(a.r(3))).map(|i| vm.heap.r32(a.r(3), 8 + i * 4)).collect(); call(vm, a, &v) });
}
