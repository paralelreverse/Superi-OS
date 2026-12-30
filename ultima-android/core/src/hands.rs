//! More than one processor for native code.
//!
//! The device is made for one thread of this computer. Whoever holds the big lock may touch it, and that is nearly always the first hand,
//! the thread that everything began in. But an app that computes needs nothing of the device in that time. So while native code runs the
//! lock is free, and further hands take the threads of the app that compute: a thread that has used up a turn without wanting anything is
//! `out` from then on, any hand may go on with it. What needs only the table of threads and memory (futexes, clocks, sleep) the hands do
//! themselves, under the lock. For everything else, Java above all, and OpenGL, windows and sound, which belong to the first thread, it comes home.
//!
//! They come when there is work for them: native code has computed for a while and somebody else waited for the processor (`full`). When none of it
//! has been out for some time, or the first hand is about to sleep, that is over (`over`): the others sleep, there is no lock, and what saves
//! memory has the device for itself again. Most apps do without them most of the time.
use crate::a64::cpu::Stop;
use crate::a64::hle;
use crate::a64::jit;
use crate::a64::proc::{self, Ctx, Pend};
use crate::vm::*;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicU8, Ordering::*};
use std::sync::{Condvar, Mutex, MutexGuard, TryLockError};

/// With the first one and the helpers below, which have the last numbers
pub const MOST: usize = jit::HANDS;
/// Threads that draw (gl/pool.rs) are no hands, but the host has to know them, too: they have the numbers behind all of these
pub const PAINTERS: usize = 15;
static BIG: Mutex<()> = Mutex::new(());
/// Hands without work sleep here until `MORE` is another number. Not with the big lock: whoever has that would not see that a hand which has been
/// woken waits for it (`WANT`), and as long as Java keeps him busy he gives it to nobody.
static BED: Mutex<()> = Mutex::new(());
static WORK: Condvar = Condvar::new();
static mut HOLD: [Option<MutexGuard<'static, ()>>; MOST] = [const { None }; MOST];
/// How many wait for the lock, how many have nothing to do, how many there are besides the first
static WANT: AtomicU32 = AtomicU32::new(0);
static IDLE: AtomicU32 = AtomicU32::new(0);
static THERE: AtomicU32 = AtomicU32::new(0);
/// Something for the first hand to do; it sleeps and has to be woken
static CALL: AtomicBool = AtomicBool::new(false);
static ASLEEP: AtomicBool = AtomicBool::new(false);
/// Something for the others
static MORE: AtomicU32 = AtomicU32::new(0);
/// Until when each of them sleeps if nobody wakes it; u64::MAX: it is awake, or has no reason to wake up by itself
static UNTIL: [AtomicU64; MOST] = [const { AtomicU64::new(u64::MAX) }; MOST];
/// How many run code of the program at this moment, without the first
static RUN: AtomicU32 = AtomicU32::new(0);
static DEVICE: AtomicPtr<Vm> = AtomicPtr::new(std::ptr::null_mut());
/// How many of them (not counting the first) are in a call of the system that takes long: the kernel uses memory of the app then
static AWAY: AtomicU32 = AtomicU32::new(0);
/// How many there may be with the first, and when they come
static LIMIT: AtomicU32 = AtomicU32::new(0);
static WHEN: AtomicU8 = AtomicU8::new(0);
/// The last time that a thread went out or was on another hand
static LAST: AtomicU64 = AtomicU64::new(0);
/// How often they came, and for how long altogether; when the present crowd began
static CROWDS: AtomicU32 = AtomicU32::new(0);
static SPAN: AtomicU64 = AtomicU64::new(0);
static BEGAN: AtomicU64 = AtomicU64::new(0);
/// For `report`, of each hand in ns: in code of the program, waiting for the lock, without work
static TIMES: [[AtomicU64; 3]; MOST] = [const { [const { AtomicU64::new(0) }; 3] }; MOST];
fn spent<R>(what: usize, f: impl FnOnce() -> R) -> R { let t = clock(); let r = f(); TIMES[jit::me()][what].fetch_add(clock() - t, Relaxed); r }
fn clock() -> u64 { let v = DEVICE.load(Relaxed); if v.is_null() { 0 } else { let h: *const dyn Host = unsafe { &*(*v).host }; unsafe { (*h).now() } } }
static BELL: Mutex<Option<fn()>> = Mutex::new(None);
static GREET: Mutex<Option<fn(usize)>> = Mutex::new(None);
/// So long a turn of a thread may be on a hand while others wait for one
const TURN: u64 = 1_000_000;
/// How long somebody who has nothing to do looks around before he goes to sleep: waking up takes longer than most pauses in a picture
const LOOK: u64 = 40_000;
/// They come when native code that could be elsewhere has had this much more of the time than a quarter of it, while somebody else waited.
const LOAD: u64 = 40_000_000;
/// And go when nobody has been out for so long. When they come at every chance: as soon as whoever they came for has had the time to go out.
const QUIET: u64 = 200_000_000;
const HASTE: u64 = 300_000;

/// When do they come: as they are needed, at every chance and only as long as it lasts (tests want them to come and go), or at the first chance and for good?
#[derive(Clone, Copy, PartialEq)]
pub enum When { Needed = 0, Chance = 1, Always = 2 }
/// The host says how many there may be, with the first one: with fewer than two everything is as if there were no such thing.
pub fn allow(n: usize, w: When) {
    AWAKE.store(if std::thread::available_parallelism().is_ok_and(|p| p.get() >= n.min(MOST - HELPERS)) { 200_000 } else { 0 }, SeqCst);
    LIMIT.store(n.min(MOST - HELPERS) as u32, SeqCst); WHEN.store(w as u8, SeqCst);
}
fn when(w: When) -> bool { WHEN.load(Relaxed) == w as u8 }
/// Do tests want to see everything that can happen as often as possible?
pub fn eager() -> bool { when(When::Chance) }

/// The host says how to wake the first thread out of its sleep.
pub fn bell(f: fn()) { *BELL.lock().unwrap() = Some(f); }
/// And it may want to know each of the others: `f` is called in their threads, with the number, before they do anything.
pub fn greet(f: fn(usize)) { *GREET.lock().unwrap() = Some(f); }
/// This thread is number `k` from now on, as far as the host is concerned.
pub fn hello(k: usize) { let g = *GREET.lock().unwrap(); if let Some(f) = g { f(k); } }
#[inline(always)]
pub fn many() -> bool { jit::many() }

/// They touch nothing of the app at the moment: they sleep, or wait for the lock.
static OFF: [AtomicBool; MOST + PAINTERS] = [const { AtomicBool::new(false) }; MOST + PAINTERS];
static HUSH: AtomicBool = AtomicBool::new(false);
/// `f` only waits. Whoever makes others stand still (`hush`) need not do that with this one, which does not come back in the middle of it.
fn off<R>(f: impl FnOnce() -> R) -> R { off_as(jit::me(), f) }
/// The same for whoever has number `k`
pub fn off_as<R>(k: usize, f: impl FnOnce() -> R) -> R {
    if !cfg!(windows) { return f(); }
    let o = &OFF[k];
    o.store(true, SeqCst);
    let r = f();
    loop {
        o.store(false, SeqCst);
        if !HUSH.load(SeqCst) { return r; }
        o.store(true, SeqCst);
        let mut n = 0u32;
        while HUSH.load(Relaxed) { n += 1; if n < 200 { std::hint::spin_loop(); } else { std::thread::yield_now(); } }
    }
}
/// A helper waits for the system in `f`, which touches nothing but the stack.
pub fn calm<R>(f: impl FnOnce() -> R) -> R { off(f) }
/// `f` learns who is off, and all of those stay so until it is done. One at a time may do this, and it may not wait for anybody.
pub fn hush<R>(f: impl FnOnce(&dyn Fn(usize) -> bool) -> R) -> R { HUSH.store(true, SeqCst); let r = f(&|k| OFF[k].load(SeqCst)); HUSH.store(false, SeqCst); r }

/// The lock comes free between two turns of Java, which are a tenth of a ms long as a rule, and only for a moment. Whoever sleeps until then is not there in time:
/// the first hand waited for him to wake up behind each turn, 20 us, a fifth of what the main thread had for a picture. So he stays awake for a while.
fn queue() -> MutexGuard<'static, ()> {
    let n = AWAKE.load(Relaxed);
    let t = if n != 0 { Some(std::time::Instant::now()) } else { None };
    while let Some(t) = t {
        for _ in 0..20 {
            for _ in 0..8 { std::hint::spin_loop(); }
            match BIG.try_lock() { Ok(g) => return g, Err(TryLockError::Poisoned(e)) => return e.into_inner(), _ => {} }
        }
        if t.elapsed().as_nanos() as u64 > n { break; }
    }
    BIG.lock().unwrap_or_else(|e| e.into_inner())
}
/// How long, in ns. Not at all where there are fewer processors than hands: he would keep the one that has the lock from going on.
static AWAKE: AtomicU64 = AtomicU64::new(0);
#[allow(static_mut_refs)]
fn take() {
    let g = match BIG.try_lock() { Ok(g) => g, _ => {
        let since = &SINCE[jit::me()];
        since.store(clock().max(1), SeqCst);
        let g = spent(1, || off(|| { WANT.fetch_add(1, SeqCst); let g = queue(); WANT.fetch_sub(1, SeqCst); g }));
        let ns = clock().saturating_sub(since.swap(0, SeqCst));
        #[cfg(feature = "trace")]
        WAITED[(jit::me() != 0) as usize][(64 - (ns / 1000).leading_zeros()).min(15) as usize].fetch_add(1, Relaxed);
        g
    } };
    unsafe { HOLD[jit::me()] = Some(g); }
    WHO.store(jit::me() as u32 + 1, SeqCst);
}
#[allow(static_mut_refs)]
fn leave() { WHO.store(0, SeqCst); unsafe { HOLD[jit::me()] = None; } }
/// Since when each of them has been waiting for the lock; 0: he is not
static SINCE: [AtomicU64; MOST] = [const { AtomicU64::new(0) }; MOST];
/// For `report`: how often the first hand, and any of the others, has waited for less than 1, 2, 4 ... us
#[cfg(feature = "trace")]
static WAITED: [[AtomicU32; 16]; 2] = [const { [const { AtomicU32::new(0) }; 16] }; 2];
/// Who has the lock, counted from 1; 0: nobody
static WHO: AtomicU32 = AtomicU32::new(0);
/// While `f` runs others may touch the device; it must not. Afterwards the thread that runs here is the same as before.
#[inline(never)]
pub fn free<R>(vm: &mut Vm, f: impl FnOnce() -> R) -> R {
    // The compiler takes a `&mut` for a promise that nobody else changes what is behind it: it would find nothing to restore, and whoever called
    // us would go on with what he had read before. So the device leaves its sight here.
    let vm: *mut Vm = std::hint::black_box(vm);
    unsafe {
        let keep = ((*vm).cur, (*vm).cm, (*vm).since);
        leave();
        let r = f();
        take();
        let vm = std::hint::black_box(vm);
        ((*vm).cur, (*vm).cm, (*vm).since) = keep;
        r
    }
}
/// Code of the program, on the first hand
pub fn run<R>(vm: &mut Vm, f: impl FnOnce() -> R) -> R { free(vm, || spent(0, f)) }
/// The same for somebody who has no device at hand, such as the driver of a graphics card: a call that takes long. Without others it is just that call.
pub fn aside<R>(f: impl FnOnce() -> R) -> R {
    let v = DEVICE.load(Relaxed);
    if !many() || v.is_null() { return f(); }
    if jit::me() == 0 { return free(unsafe { &mut *v }, f); }
    AWAY.fetch_add(1, SeqCst);
    let r = free(unsafe { &mut *v }, f);
    AWAY.fetch_sub(1, SeqCst);
    r
}
/// For whoever has the lock, or is the only one: nobody else runs code of the app or a call of the system for it.
pub fn alone() -> bool { (!many() || THERE.load(SeqCst) == IDLE.load(SeqCst)) && !helped() }
/// The first hand has the lock and waits until the others have come out of the app's code, which they do after less than a ms, to take it. If this is true
/// nobody runs code of the app or a call of the system for it before the lock is free again.
pub fn still() -> bool {
    let t = clock();
    while many() && RUN.load(SeqCst) + AWAY.load(SeqCst) > 0 { if clock() - t > 50_000_000 { return false; } std::thread::yield_now(); }
    true
}
/// The same without those who run code of the app. That hears about pages that are not there, the kernel does not.
pub fn near() -> bool { !many() || AWAY.load(SeqCst) == 0 }
/// The other way round: code of the program has touched memory that somebody has to see to first, and what he looks at belongs to whoever has the
/// lock. That may be the one who asks.
#[allow(static_mut_refs)]
pub fn under<R>(f: impl FnOnce() -> R) -> R {
    // the one that has it lent, counted from 1
    static LENT: AtomicU32 = AtomicU32::new(0);
    let me = jit::me() as u32 + 1;
    if !many() || unsafe { HOLD[jit::me()].is_some() } || LENT.load(SeqCst) == me { return f(); }
    WANT.fetch_add(1, SeqCst);
    let mut n = 0u32;
    let r = loop {
        let g = match BIG.try_lock() { Ok(g) => Some(g), Err(TryLockError::Poisoned(e)) => Some(e.into_inner()), Err(TryLockError::WouldBlock) => None };
        if let Some(g) = g {
            unsafe { HOLD[jit::me()] = Some(g); }
            WHO.store(me, SeqCst);
            WANT.fetch_sub(1, SeqCst);
            let r = f();
            leave();
            return r;
        }
        // Whoever has it may be waiting until nobody runs translated code any more (jit::Alone), and this may be in the middle of some. He does nothing
        // else until we are out of there, so we may go on as if we had the lock; one at a time.
        let by = jit::waits_for(jit::me());
        if by != 0 && by == WHO.load(SeqCst) && LENT.compare_exchange(0, me, SeqCst, SeqCst).is_ok() { break f(); }
        n += 1;
        if n < 200 { std::hint::spin_loop(); } else { std::thread::yield_now(); }
    };
    LENT.store(0, SeqCst);
    WANT.fetch_sub(1, SeqCst);
    r
}
/// The first hand has nothing to do for a while: `f` sleeps, unless somebody has called already. Others may touch the device meanwhile, and may ring.
pub fn sleep(f: impl FnOnce()) {
    if !many() { return f(); }
    ASLEEP.store(true, SeqCst);
    if !CALL.load(SeqCst) { spent(2, || aside(|| off(f))); }
    ASLEEP.store(false, SeqCst);
}

/// Native code has had a whole slice of `ns` on the only hand. When that goes on while somebody else waits, there is work for more of them.
#[cold]
pub fn full(vm: &mut Vm, c: &mut Ctx, ns: u64) {
    let n = LIMIT.load(Relaxed) as usize;
    if n < 2 || many() { return; }
    let t = vm.t();
    if !may(vm, t, c) { return; }
    let now = vm.host.now();
    if when(When::Needed) {
        let me = t.id;
        if !vm.threads.iter().flatten().any(|o| o.id != me && !o.dead && !o.held && (o.wait == Wait::None || o.wake_at <= now)) { return; }
        let (load, at) = vm.load;
        let load = load.saturating_sub((now - at) / 4) + ns;
        vm.load = (load, now);
        if load < LOAD { return; }
    }
    vm.load = (0, now);
    start(vm, n);
}
/// A native thread has computed since `begun` and now waits for another one, or has woken one. The threads of a decoder do that ten times in a picture, and none of them ever
/// gets to the end of a slice. If another one of that kind could go on at this very moment there is work for more of them, too.
///
/// Not if the main thread has much to do: it goes first anyway, and as long as Java has the lock whoever wants something every half ms waits for it more than he computes.
/// So what it has had counts against them.
pub fn short(vm: &mut Vm, c: &mut Ctx, begun: u64) {
    let n = LIMIT.load(Relaxed) as usize;
    if n < 2 || many() || !when(When::Needed) { return; }
    let now = vm.host.now();
    let ns = now.saturating_sub(begun);
    if ns < SHORT { return; }
    c.burst = now;
    let t = vm.t();
    let me = t.id;
    if !may(vm, t, c) { return; }
    let ctx = &vm.proc().ctx;
    let ready = |o: &Thread| o.id != me && o.id != vm.main_tid && !o.dead && !o.held && (o.wait == Wait::None || o.wake_at <= now) && ctx.get(&o.id).is_some_and(|c| c.burst + LATELY > now && !c.tied);
    if !vm.threads.iter().flatten().any(|o| ready(o)) { return; }
    let main = vm.threads[vm.main_tid as usize].as_ref().map_or(0, |t| t.ns);
    let (load, at, had) = vm.bursts;
    let load = load.saturating_sub((now - at) / 4 + main.saturating_sub(had)) + ns;
    vm.bursts = (load, now, main);
    if load < LOAD { return; }
    vm.bursts.0 = 0;
    start(vm, n);
}
/// Whoever computes for less than this is not worth the way to another hand
const SHORT: u64 = 20_000;
/// So long ago somebody may have had such a burst to be one of them
const LATELY: u64 = 50_000_000;
/// So many hands from now on, with the first. To be called by it, between two steps.
fn start(vm: &mut Vm, n: usize) {
    if many() || !jit::on() || vm.trace != 0 { return; }
    vm.host.crowd(true);
    crate::ghost::crowd(true);
    DEVICE.store(vm, SeqCst);
    let now = vm.host.now();
    (CALL.store(false, SeqCst), LAST.store(now, SeqCst), BEGAN.store(now, SeqCst));
    // who of them wakes up by himself looks whether there is a crowd as soon as he has the lock: so that comes first
    take();
    jit::crowd(true);
    for k in THERE.load(SeqCst) as usize + 1..n {
        let v = vm as *mut Vm as usize;
        let r = std::thread::Builder::new().name(format!("hand {k}")).stack_size(4 << 20).spawn(move || work(v, k));
        if let Err(e) = r { vm.log(5, "tinydroid", &format!("hand {k}: {e}")); break; }
        THERE.fetch_add(1, SeqCst);
    }
    if CROWDS.fetch_add(1, SeqCst) == 0 { vm.log(4, "tinydroid", &format!("{} hands", THERE.load(SeqCst) + 1)); }
}
/// The first hand looks between two turns: is one enough again? Then there is no lock any more from now on. Threads that are out only wait, and wake up at home.
pub fn over(vm: &mut Vm, now: u64) -> bool {
    if THERE.load(SeqCst) != IDLE.load(SeqCst) || when(When::Always) || now < LAST.load(SeqCst) + if when(When::Needed) { QUIET } else { HASTE } { return false; }
    if vm.threads.iter().flatten().any(|t| t.on != 0 || t.out && !t.dead && !t.held && (t.wait == Wait::None || t.wake_at <= now)) { return false; }
    for t in vm.threads.iter_mut().flatten() { if t.out { t.out = false; t.slept = true; } }
    SPAN.fetch_add(now.saturating_sub(BEGAN.load(SeqCst)), SeqCst);
    jit::crowd(false);
    crate::ghost::crowd(false);
    leave();
    true
}
/// How often there were several, and for how many ms altogether
pub fn report(vm: &Vm) -> Option<String> {
    let n = CROWDS.load(Relaxed);
    if n == 0 { return None; }
    let ns = SPAN.load(Relaxed) + if many() { vm.host.now() - BEGAN.load(Relaxed) } else { 0 };
    let l = TIMES.iter().take(THERE.load(Relaxed) as usize + 1).map(|t| format!("{} + {} + {}", t[0].load(Relaxed) / 1_000_000, t[1].load(Relaxed) / 1_000_000, t[2].load(Relaxed) / 1_000_000)).collect::<Vec<_>>().join(", ");
    #[cfg(feature = "trace")]
    let l = format!("{l}; waited for less than 1, 2, 4 ... us: {}", WAITED.iter().map(|h| h.iter().map(|n| n.load(Relaxed).to_string()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" / "));
    Some(format!("{} hands came {n} times, for {} ms; computing + waiting for the lock + idle: {l}", THERE.load(Relaxed) + 1, ns / 1_000_000))
}
/// The others stop wherever they are and never touch anything again: this process is about to end.
#[allow(static_mut_refs)]
pub fn halt() {
    if !many() || jit::me() != 0 { return; }
    // they come out of the program's code to take the lock, and that nobody gives back
    if unsafe { HOLD[0].is_none() } { take(); }
    let t = std::time::Instant::now();
    while RUN.load(SeqCst) > 0 && t.elapsed().as_millis() < 500 { std::thread::yield_now(); }
}
/// May this thread go on elsewhere? Not the one of the windows, and none that draws or stands in for another one.
fn may(vm: &Vm, t: &Thread, c: &Ctx) -> bool { t.id != vm.main_tid && !c.tied && c.deputy == 0 && c.of == 0 && c.held.is_empty() && c.sigpend == 0 && !t.held && !t.dying }
/// The thread that runs on the first hand computes. Somebody else goes on with it, and this one has time for what only it can do. False: it stays.
pub fn send(vm: &mut Vm, c: &mut Ctx) -> bool {
    let t = vm.t();
    if !c.tied && crate::fw::gl::draws(vm, t.id) { c.tied = true; }
    if !may(vm, t, c) { return false; }
    c.hot = true;
    t.out = true;
    t.far = t.far.max(vm.hnow.saturating_sub(3_000_000));
    LAST.store(vm.host.now(), Relaxed);
    more();
    true
}
/// There is work for a hand.
pub fn more() {
    MORE.fetch_add(1, SeqCst);
    // whoever has just looked and is about to sleep has the bed at the moment
    if IDLE.load(SeqCst) > 0 { drop(BED.lock()); WORK.notify_one(); }
}
/// Somebody who is out wants to go on at this time. If there is a hand without work that does not know yet, it is told.
pub fn mind(at: u64) { if at != u64::MAX && idle() && UNTIL.iter().all(|u| u.load(SeqCst) > at) { more(); } }
/// The first hand is wanted.
pub fn call() {
    if CALL.swap(true, SeqCst) { return; }
    if ASLEEP.load(SeqCst) { if let Some(f) = *BELL.lock().unwrap() { f(); } }
}
/// So many threads that are out have been woken, and one that is at home: the hands that go on with them may be asleep.
pub fn woken(vm: &Vm, out: usize, home: bool) {
    if !many() { return; }
    for _ in 0..out { more(); }
    if home && vm.t().on != 0 { call(); }
}
/// Has it been called since it was asked last?
pub fn called() -> bool { many() && CALL.load(Relaxed) && CALL.swap(false, SeqCst) }
/// Is there a hand without work?
pub fn idle() -> bool { IDLE.load(Relaxed) > 0 }
/// Between two turns: if others have been waiting for the lock, let one of them have it.
pub fn breathe(vm: &mut Vm) {
    if WANT.load(Relaxed) == 0 { return; }
    let now = vm.host.now();
    let since = SINCE.iter().map(|s| s.load(Relaxed)).filter(|s| *s != 0).min().unwrap_or(now);
    // Whoever has given up looking and sleeps is not there within a few us, and could miss one turn after the other, for a whole second on a busy computer.
    // So the longer he has waited, the longer he is waited for: an eighth of that
    let most = (now.saturating_sub(since) / 8).clamp(5_000, 5_000_000);
    let h: *const dyn Host = &*vm.host;
    free(vm, || {
        let w = WANT.load(SeqCst);
        loop {
            for _ in 0..100 { if WANT.load(Relaxed) < w { return; } std::hint::spin_loop(); }
            let t = unsafe { (*h).now() }.saturating_sub(now);
            if t > most { return; }
            // he may need this very processor
            if t > 20_000 { std::thread::yield_now(); }
        }
    });
}
/// The first hand has nothing to do, others have: look around for a moment before it goes to sleep. True if somebody has called.
pub fn linger(vm: &mut Vm, until: u64) -> bool {
    if called() { return true; }
    if THERE.load(Relaxed) == IDLE.load(Relaxed) { return false; }
    let end = (vm.host.now() + LOOK).min(until);
    let h: *const dyn Host = &*vm.host;
    spent(2, || free(vm, || off(|| loop { for _ in 0..60 { if CALL.load(Relaxed) { return; } std::hint::spin_loop(); } if unsafe { (*h).now() } >= end { return; } })));
    called()
}

/// What a hand does.
fn work(vm: usize, k: usize) {
    jit::i_am(k);
    hello(k);
    let vm = unsafe { &mut *(vm as *mut Vm) };
    // it may be that numbers are handled in another way in a new thread
    take();
    loop {
        // without a crowd nothing may be touched here, and it may have ended whenever the lock was free
        if !many() || vm.exit_code.is_some() { rest(MORE.load(SeqCst), None); continue; }
        let now = vm.host.now();
        match pick(vm, now) { (Some(t), until) => { mind(until); turn(vm, t, k as u8, u64::MAX) } (None, until) => idle_(vm, MORE.load(SeqCst), now, until) }
    }
}
/// The lock goes, and comes back when somebody has had work since `seen` or the time is over.
fn rest(seen: u32, ns: Option<u64>) {
    IDLE.fetch_add(1, SeqCst);
    leave();
    spent(2, || off(|| {
        let (g, same) = (BED.lock().unwrap_or_else(|e| e.into_inner()), |_: &mut ()| MORE.load(SeqCst) == seen);
        match ns { Some(n) => drop(WORK.wait_timeout_while(g, std::time::Duration::from_nanos(n), same)), None => drop(WORK.wait_while(g, same)) }
    }));
    take();
    IDLE.fetch_sub(1, SeqCst);
}
fn idle_(vm: &mut Vm, seen: u32, now: u64, until: u64) {
    // look around first
    let end = (now + LOOK).min(until);
    let h: *const dyn Host = &*vm.host;
    IDLE.fetch_add(1, SeqCst);
    leave();
    spent(2, || off(|| loop { for _ in 0..60 { if MORE.load(Relaxed) != seen { return; } std::hint::spin_loop(); } if unsafe { (*h).now() } >= end { return; } }));
    take();
    IDLE.fetch_sub(1, SeqCst);
    // under the lock nobody can add anything unseen
    if !many() || MORE.load(SeqCst) != seen { return; }
    let now = vm.host.now();
    if until <= now { return; }
    UNTIL[jit::me()].store(until, SeqCst);
    rest(seen, if until == u64::MAX { None } else { Some(until - now) });
    UNTIL[jit::me()].store(u64::MAX, SeqCst);
}
/// Who is out, waits for a hand and has had the least time. Otherwise: when the first of them wants to go on
fn pick(vm: &mut Vm, now: u64) -> (Option<&'static mut Thread>, u64) {
    let (mut best, mut least, mut until) = (0, u64::MAX, u64::MAX);
    for (i, t) in vm.threads.iter_mut().enumerate() {
        let Some(t) = t else { continue };
        if !t.out || t.on != 0 || t.dead || t.held { continue; }
        if t.wait != Wait::None {
            if t.wake_at <= now { t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = false; t.slept = true; } else { t.slept = true; until = until.min(t.wake_at); continue; }
        }
        if t.slept { t.slept = false; t.far = t.far.max(vm.hnow.saturating_sub(3_000_000)); }
        if t.far < least { least = t.far; best = i as u32; }
    }
    if best != 0 { vm.hnow = vm.hnow.max(least); }
    (if best != 0 { Some(vm.thread(best)) } else { None }, until)
}
/// Back to the first hand, with what it has to do for this thread
fn home(vm: &mut Vm, t: &mut Thread) { t.out = false; t.slept = true; if vm.next == 0 { vm.next = t.id; } call(); }
/// The first hand has nothing else to do and all the others are busy: it goes on with one of those who are out, until somebody calls or `until`.
pub fn help(vm: &mut Vm, id: u32, until: u64) {
    let t = vm.thread(id);
    if t.wait != Wait::None { t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = false; }
    turn(vm, t, FIRST, until);
    // the others may have gone to sleep meanwhile, because there was nobody else: it is theirs again
    let Some(Some(t)) = vm.threads.get(id as usize) else { return };
    if t.out && !t.dead { if t.wait == Wait::None { more(); } else { mind(t.wake_at); } }
}
/// `Thread::on` when the first hand helps
const FIRST: u8 = u8::MAX;
/// Go on with a thread until its turn is over, it waits, or it wants something that only the first hand can do. `k`: which hand this is, for others who look
/// for something to do; 0 if none of them would take it anyway.
fn turn(vm: &mut Vm, t: &'static mut Thread, k: u8, until: u64) {
    t.on = k;
    vm.cur = t;
    let start = vm.host.now();
    vm.since = start;
    let c = vm.ctx().unwrap();
    let p = vm.proc();
    let told = &mut unsafe { &mut *(&mut vm.ext.fw as *mut crate::fw::Fw) }.ledger;
    use crate::fw::ledger::{self, ticks};
    let mut calls = 0u32;
    loop {
        if c.sigpend != 0 || vm.exit_code.is_some() || !may(vm, t, c) { home(vm, t); break; }
        // somebody who calls us all the time never gets to the end of what he may compute, and others wait for a hand, too
        calls += 1;
        if calls & 15 == 0 { let now = vm.host.now(); if now - start > TURN || now >= until || k == FIRST && CALL.load(Relaxed) { break; } }
        let from = if told.on { ticks() } else { 0 };
        let (s, used) = if many() { RUN.fetch_add(1, SeqCst); free(vm, || { let r = spent(0, || c.cpu.run(200_000)); RUN.fetch_sub(1, SeqCst); r }) } else { c.cpu.run(200_000) };
        // somebody may have collected meanwhile, and called everybody an old one: what this one gets hold of from now on has to be looked at the next time
        t.fresh = true;
        if told.on { told.arm(t.id, from); }
        c.insns += used as u64;
        p.count += used as u64;
        match s {
            Stop::Budget => { let now = vm.host.now(); if now - start > TURN || now >= until || k == FIRST && CALL.load(Relaxed) { break; } }
            Stop::Svc if simple(c.cpu.x[8]) => {
                let nr = c.cpu.x[8];
                let a = [c.cpu.x[0], c.cpu.x[1], c.cpu.x[2], c.cpu.x[3], c.cpu.x[4], c.cpu.x[5]];
                let from = if told.on { ticks() } else { 0 };
                let r = proc::kernel(vm, c, nr, a);
                if told.on { told.add(ledger::KERNEL, from); }
                // there is room in a pipe again, or somebody has closed one: others may wait for that
                if vm.ext.files.stirred { crate::natives::io::wake_io(vm); }
                match r {
                    Ok(v) => { if nr != 139 { c.pend = Pend::None; } c.cpu.w(0, v); }
                    // a signal that came before it began to wait ends that: the first hand sees to it
                    Err(Trap::Block(w)) => { c.cpu.pc -= 4; if c.sigpend & !c.sigmask != 0 { home(vm, t); } else { t.wait = w; } break; }
                    // it was done meanwhile (`errand`): ask again
                    Err(Trap::Yield) => { c.cpu.pc -= 4; break; }
                    Err(x) => { c.trap = Some(x); home(vm, t); break; }
                }
            }
            Stop::Hle(n) if n != 0 && easy(n) => {
                p.hle_calls += 1;
                #[cfg(feature = "trace")]
                hle::holders::call(c);
                let from = if told.on { ticks() } else { 0 };
                let r = crate::a64::trap::catch(|| hle::get(n)(vm, c));
                if told.on { told.add(ledger::OWN, from); }
                match r {
                    Some(Ok(v)) => { c.pend = Pend::None; c.cpu.w(0, v); c.cpu.pc = c.cpu.x[30]; if c.tail != 0 { c.cpu.x[30] = c.tail; c.tail = 0; } }
                    Some(Err(Trap::Block(w))) => { c.cpu.pc -= 4; if c.sigpend & !c.sigmask != 0 { home(vm, t); } else { t.wait = w; } break; }
                    // whatever it is, the first hand does it once more and sees to the rest
                    r => { if r.is_none() { crate::a64::trap::said(); } c.due = Some(s); home(vm, t); break; }
                }
            }
            s => { c.due = Some(s); home(vm, t); break; }
        }
    }
    let now = vm.host.now();
    let used = now - start;
    t.ns += used;
    t.far += used;
    t.on = 0;
    LAST.store(now, Relaxed);
}
/// The thread of this moment waits for a lock in the middle of something that nobody can put off. Whoever has it may be a thread that has to wait
/// for its turn on this very hand, perhaps because it wants something that only this one can do: everybody who is in native code gets one here.
pub fn others(vm: &mut Vm) {
    let keep = (vm.cur, vm.cm, vm.since, vm.next);
    let (me, now) = (vm.t().id, vm.host.now());
    let l: Vec<u32> = vm.threads.iter().flatten().filter(|t| t.id != me && !t.out && t.on == 0 && !t.dead && !t.held && (t.wait == Wait::None || t.wake_at <= now)).map(|t| t.id).collect();
    for id in l {
        // they may have ended meanwhile
        let Some(Some(t)) = vm.threads.get(id as usize) else { continue };
        let (fp, out) = (t.fp, t.out || t.on != 0);
        if out || !vm.proc().ctx.get(&id).is_some_and(|c| c.trap.is_none() && c.frames.last().is_some_and(|f| f.vmfp == fp)) { continue; }
        let t = vm.thread(id);
        if t.wait != Wait::None { t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = false; }
        (vm.cur, vm.since) = (t, vm.host.now());
        proc::nudge(vm);
    }
    (vm.cur, vm.cm, vm.since, vm.next) = keep;
    if many() { free(vm, std::thread::yield_now); }
}
/// System calls that touch nothing but memory, files and the table of threads
fn simple(nr: u64) -> bool { matches!(nr, 56 | 57 | 62 | 63 | 67 | 79 | 80 | 98 | 101 | 113..=115 | 124 | 135 | 169 | 172 | 178 | 215 | 216 | 222 | 226 | 233) }
/// Functions of ours that do so, by number
fn easy(n: u16) -> bool {
    static T: std::sync::OnceLock<Vec<bool>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        const L: &[&str] = &["memcpy", "memmove", "memset", "memcmp", "memchr", "strlen", "strnlen", "strcmp", "strncmp", "strchr", "strrchr", "malloc", "free", "calloc", "realloc", "reallocarray", "memalign", "aligned_alloc", "posix_memalign", "valloc", "pvalloc", "malloc_usable_size",
            "arc4random", "arc4random_buf", "arc4random_uniform", "getentropy", "__system_property_get", "__system_property_find", "__system_property_read", "__system_property_serial", "__system_property_area_serial", "GetEnv", "ExceptionCheck", "ExceptionClear", "PushLocalFrame", "PopLocalFrame", "DeleteLocalRef", "NewLocalRef", "NewGlobalRef", "DeleteGlobalRef", "IsSameObject", "GetVersion", "GetArrayLength"];
        let mut v = vec![];
        for n in L { if let Some(i) = hle::id(n) { let i = i as usize; if v.len() <= i { v.resize(i + 1, false); } v[i] = true; } }
        v
    }).get(n as usize).copied().unwrap_or(false)
}

// ---- long natives ----
// All threads of Java share the first hand, so a native that takes 20 ms, such as decoding a picture, would stop the main thread of the app for as long.
// What such a native computes goes to a helper, and only the thread of Java that has asked for it waits. The helpers know nothing of the device: a job
// owns all that it needs, copies of what was in the heap of Java, and what it makes is handed over. They come with the first job and go when there has been
// none for a while.
/// So many at most; with two processors one
const HELPERS: usize = 2;
const LEAVE: std::time::Duration = std::time::Duration::from_secs(5);
/// Whoever waits is woken when it is done. If that should get lost, he looks for himself.
const AGAIN: u64 = 20_000_000;
type Out = Box<dyn std::any::Any + Send>;
type Job = Box<dyn FnOnce() -> Option<Out> + Send>;
/// Who has asked (a thread of Java), the number of the job, and what came of it: None if it broke. `kept`: he will ask for that
struct Asked { who: u32, job: u64, out: Option<Option<Out>>, kept: bool }
struct Pit { /* its number, is it a short one, and what to do */ jobs: std::collections::VecDeque<(u64, bool, Job)>, asked: Vec<Asked>, there: [bool; HELPERS], idle: usize, last: u64 }
static PIT: Mutex<Pit> = Mutex::new(Pit { jobs: std::collections::VecDeque::new(), asked: vec![], there: [false; HELPERS], idle: 0, last: 0 });
static DIG: Condvar = Condvar::new();
/// Something is done that nobody has looked at
static RIPE: AtomicBool = AtomicBool::new(false);
/// Jobs that wait or are being done
static OPEN: AtomicU32 = AtomicU32::new(0);
/// How many have been in their thread long enough to be known to the host
static GREETED: AtomicU32 = AtomicU32::new(0);
fn pit() -> MutexGuard<'static, Pit> { PIT.lock().unwrap_or_else(|e| e.into_inner()) }
/// Does somebody compute for a native at this moment? He may ask for memory and look at pages at any time.
pub fn helped() -> bool { OPEN.load(SeqCst) != 0 }
/// None instead of a panic, where those can be caught
fn sure<T>(f: impl FnOnce() -> T) -> Option<T> { crate::a64::trap::tried(f) }
/// Do this for the native that runs, on a helper if it is `long`. The native returns the error that this one answers then, and is run again from its start
/// when the job is done: before it does anything else it has to ask `back`. Ok: it was done at once. None: it broke.
pub fn ship<T: Send + 'static>(vm: &mut Vm, long: bool, f: impl FnOnce() -> T + Send + 'static) -> Result<Option<T>, Trap> {
    let most = if long { helpers(vm) } else { 0 };
    if most == 0 {
        // with a clock that only knows work (TINYDROID_CLOCK=work) there are no helpers. What they would do is told apart, because no picture waits for it
        let from = if long && vm.steady && vm.ext.fw.pulse.cost.is_some() { vm.host.spent() } else { 0 };
        let r = sure(f);
        if from != 0 { let d = vm.host.spent() - from; if let Some(c) = &mut vm.ext.fw.pulse.cost { c.last += d; c.away += d; } }
        return Ok(r);
    }
    match give(vm, most, true, Box::new(move || sure(f).map(|v| Box::new(v) as Out))) {
        Ok(()) => { vm.t().nstate = 1; Err(Trap::Block(Wait::Job)) }
        Err(f) => Ok(f().and_then(|o| o.downcast::<T>().ok()).map(|o| *o)),
    }
}
/// How many there may be. Tests that count units of work want the same thing to happen every time.
fn helpers(vm: &Vm) -> usize { match LIMIT.load(Relaxed) { _ if vm.slice != 0 => 0, n => (n as usize).saturating_sub(1).min(HELPERS) } }
/// A helper does this for the thread of Java that runs, which is woken then. If it does not want to know what came of it (`kept`), it is done before all that waits: it is short.
/// `f` comes back if there is nobody for it.
fn give(vm: &mut Vm, most: usize, kept: bool, f: Job) -> Result<(), Job> {
    let (now, main) = (vm.host.now(), vm.t().id == vm.main_tid);
    let mut p = staff(vm, most);
    // the main thread does not stand in a queue
    if p.there.iter().all(|t| !t) || main && !p.jobs.is_empty() { return Err(f); }
    let t = vm.t();
    // one that this number had before, of a thread that is no more
    p.asked.retain(|a| a.who != t.id);
    let job = p.last + 1;
    p.asked.push(Asked { who: t.id, job, out: None, kept });
    put(p, !kept, f);
    t.wake_at = now + AGAIN;
    Ok(())
}
/// One more helper comes if all of them are at work and there may be more.
fn staff(vm: &mut Vm, most: usize) -> MutexGuard<'static, Pit> {
    vm.host.crowd(true);
    let mut p = pit();
    if p.idle <= p.jobs.len() { if let Some(k) = (0..most).find(|k| !p.there[*k]) { p.there[k] = true; drop(p); if !hire(k) { pit().there[k] = false; } p = pit(); } }
    p
}
/// It is the next one, behind others that are short, or the last one.
fn put(mut p: MutexGuard<'static, Pit>, short: bool, f: Job) {
    p.last += 1;
    let job = p.last;
    if !short { p.jobs.push_back((job, false, f)); } else { let k = p.jobs.iter().take_while(|j| j.1).count(); p.jobs.insert(k, (job, true, f)); }
    OPEN.fetch_add(1, SeqCst);
    drop(p);
    DIG.notify_one();
}
/// A helper does this as soon as he can, and nobody waits for it. False: there is none.
pub fn ahead(vm: &mut Vm, f: Box<dyn FnOnce() + Send>) -> bool {
    let most = helpers(vm);
    if most == 0 { return false; }
    let p = staff(vm, most);
    if p.there.iter().all(|t| !t) { return false; }
    put(p, true, Box::new(move || sure(f).map(|()| Box::new(()) as Out)));
    true
}
/// What the file system wants to have done before it can answer the native that has just asked it (`Fs::errand`). The native returns what this says, and is run again from its start.
pub fn errand(vm: &mut Vm, f: Box<dyn FnOnce() + Send>) -> Trap {
    let f: Job = Box::new(move || sure(f).map(|()| Box::new(()) as Out));
    let n = helpers(vm);
    match if n == 0 { Err(f) } else { give(vm, n, false, f) } { Ok(()) => Trap::Block(Wait::Job), Err(f) => { f(); Trap::Yield } }
}
/// What `ship` was asked for the last time this native ran. Ok(None): it runs for the first time.
pub fn back<T: 'static>(vm: &mut Vm) -> Result<Option<Option<T>>, Trap> {
    let now = vm.host.now();
    let t = vm.t();
    if t.nstate == 0 { return Ok(None); }
    let mut p = pit();
    let Some(k) = p.asked.iter().position(|a| a.who == t.id) else { t.nstate = 0; return Ok(None) };
    if p.asked[k].out.is_none() { t.wake_at = now + AGAIN; return Err(Trap::Block(Wait::Job)); }
    t.nstate = 0;
    t.wake_at = u64::MAX;
    Ok(Some(p.asked.swap_remove(k).out.flatten().and_then(|o| o.downcast::<T>().ok()).map(|o| *o)))
}
/// Between two turns: whoever waits for something that is done goes on.
#[inline(always)]
pub fn landed(vm: &mut Vm) -> bool { RIPE.load(Relaxed) && land(vm) }
#[cold]
fn land(vm: &mut Vm) -> bool {
    RIPE.store(false, SeqCst);
    let (mut any, mut out) = (false, false);
    pit().asked.retain(|a| a.out.is_none() || match vm.threads.get_mut(a.who as usize) {
        Some(Some(t)) if !t.dead => { if t.wait == Wait::Job { (t.wait, t.wake_at) = (Wait::None, u64::MAX); any = true; out |= t.out; } a.kept }
        _ => false,
    });
    // one that another hand goes on with
    if out { more(); }
    any
}
fn hire(k: usize) -> bool {
    let n = GREETED.load(SeqCst);
    if std::thread::Builder::new().name(format!("helper {k}")).stack_size(1 << 20).spawn(move || dig(k)).is_err() { return false; }
    // until the host knows it, it must not meet a page that is on its way back
    while cfg!(windows) && GREETED.load(SeqCst) == n { std::thread::yield_now(); }
    true
}
fn dig(k: usize) {
    jit::i_am(MOST - HELPERS + k);
    hello(jit::me());
    GREETED.fetch_add(1, SeqCst);
    let mut p = pit();
    loop {
        let Some((job, _, f)) = p.jobs.pop_front() else {
            p.idle += 1;
            let r = off(|| DIG.wait_timeout_while(p, LEAVE, |p| p.jobs.is_empty()).unwrap_or_else(|e| e.into_inner()));
            p = r.0;
            p.idle -= 1;
            if r.1.timed_out() { p.there[k] = false; return; }
            continue;
        };
        drop(p);
        let out = f();
        p = pit();
        // the thread that wanted it may be gone, and another one have its number
        let left = match p.asked.iter_mut().find(|a| a.job == job) { Some(a) => { a.out = Some(out); None } None => Some(out) };
        drop(p);
        drop(left);
        OPEN.fetch_sub(1, SeqCst);
        RIPE.store(true, SeqCst);
        // not only when it sleeps: it may be about to, and a bell that has rung is heard then
        CALL.store(true, SeqCst);
        if let Some(f) = *BELL.lock().unwrap() { f(); }
        p = pit();
    }
}
