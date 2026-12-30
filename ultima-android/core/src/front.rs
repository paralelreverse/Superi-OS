//! The main thread first.
//!
//! All threads take turns on one processor (vm.rs `run`). On a phone the main thread has one for itself whenever it wants, and so do threads with sound. Here
//! a fair share is not enough: beside ten threads that are busy the main thread would be there for every second picture only. So it goes on as soon as
//! it can, and if it waits for somebody (a lock, a class that is being initialised, the end of a task) that one goes on in its place. The others have
//! what it leaves, which is most of the time in an app that does not need all of it, and a small share if it leaves nothing. Until there is a picture they have a quarter (`OPENS`).
//!
//! Not in games, whose engines share the work among threads of their own, and not where a run has to be the same every time (`Vm::slice`, `Vm::steady`).
use crate::class::*;
use crate::fw::ledger::ticks;
use crate::heap::Ref;
use crate::vm::*;

const MS: u64 = 1_000_000;
/// So far may the front get ahead of the others before one of them has a turn, and how much of its time a moment of theirs makes up for: 1 of 17, and 1 of 5
/// when the main thread has not rested for `LONG`. It is too late for the next picture then in any case, and what it shows may be waiting for them.
const AHEAD: u64 = 8 * MS;
const LONG: u64 = 250 * MS;
/// Before there is a picture nothing can be late yet, and the others get a quarter: on a phone they have processors of their own, and many an app begins something on another
/// thread (finding its modules, reading whether it is locked) and takes for granted that this is over when its first page is made.
const OPENS: u64 = MS;
/// Sound goes before everything, but a thread that only says that it makes some does not get more than half of the time.
pub const LOUD: i32 = -16;
const NOISE: u64 = 8 * MS;

#[derive(Default)]
pub struct Front {
    /// time that the front has had, less what the others had (see `AHEAD`); the same for sound; when the main thread wanted nothing the last time
    ahead: u64, noise: u64, rested: u64,
    /// The main thread lets others go first this once (Thread.yield).
    pub polite: bool,
    /// Classes of what threads park at, and where in them it says who has it (0: nowhere)
    owners: [(ClassId, u32); 8],
    /// ticks of the processor in 1024 ns, and a moment on both clocks (0: not known yet)
    pace: u64, ticks: u64, at: u64,
    /// so many times `late` need not look at the clock, how many that were in a row, and when it did the last time
    asks: u32, row: u32, seen: u64,
    /// Collections: does the front have the turn; has the main thread worked since it rested; bytes that were made before this turn, by the front since then,
    /// and what it needs for a picture; the usual limit, and what it is while the front works; how long a small one takes, and a full one
    pub works: bool, worked: bool, was: u64, made: u64, need: u64, usual: u32, raised: u32, pub cost: u64, pub deep: u64,
}
/// So long is a turn, by the clock: how much a native method does nobody knows before. The front may go on, others are to be out of its way at the next beat.
/// While the main thread waits for a beat nothing but that is in a hurry: whoever wakes it earlier ends his own turn with it.
const TURN: u64 = MS / 2;
const REST: u64 = 2 * MS;
const LEAST: u64 = MS / 20;
const OWN: u64 = 4 * MS;
const GRACE: u64 = MS / 10;
/// Whoever is in a service of the system when his turn is over (`serve`) may go on for so long. So many frames are looked at to find that out, and so much is done until
/// somebody looks again.
const WHOLE: u64 = 3 * MS;
const DEEP: u32 = 32;
const BIT: i32 = 400;
/// For tests: TINYDROID_ALONE=<so many us instead>, and then all that has no lock of its own shows
fn whole() -> u64 { static W: std::sync::OnceLock<u64> = std::sync::OnceLock::new(); *W.get_or_init(|| std::env::var("TINYDROID_ALONE").ok().and_then(|v| v.parse::<u64>().ok()).map_or(WHOLE, |v| v * 1000)) }
/// Looking at the counter of the processor takes as long as a small native method, on some computers. So nobody does behind each of them as long as they come
/// quicker than this (in ticks, about a microsecond), but only behind so many. After longer ones it is worth it every time. A long one may follow a quick one,
/// and then others than the front would be in its way: those look more often.
const QUICK: u64 = 2500;
const ROW: u32 = 16;
const SHORT: u32 = 3;
impl Vm {
    /// Do these rules count?
    #[inline(always)]
    pub fn strict(&self) -> bool { self.slice == 0 && !self.steady && !self.ext.fw.game }
    /// The main thread, or whoever has what it waits for. 0: none of them can go on.
    pub fn front(&mut self, now: u64) -> u32 {
        let mut id = self.main_tid;
        for _ in 0..8 {
            let Some(Some(t)) = self.threads.get(id as usize) else { return 0 };
            if t.dead || t.held || t.out || t.on != 0 { return 0; }
            if t.wait == Wait::None || t.wake_at <= now { return id; }
            let (wait, peer) = (t.wait, t.peer);
            id = self.behind(wait, peer);
            if id == 0 { return 0; }
        }
        0
    }
    /// Which thread has what one waits for? 0: nobody knows
    fn behind(&mut self, wait: Wait, peer: Ref) -> u32 {
        match wait {
            Wait::Monitor(r) => self.owner(r),
            Wait::Init(c) => self.initing.iter().find(|x| x.0 == c).map_or(0, |x| x.1),
            Wait::Park => self.parked_at(peer),
            _ => 0,
        }
    }
    /// The main thread, whoever has what it waits for, whoever has what that one waits for..; and is it a circle, in which nobody ever goes on?
    pub fn chain(&mut self) -> (Vec<u32>, bool) {
        let (mut v, mut id, mut ever) = (vec![], self.main_tid, true);
        while let Some(Some(t)) = self.threads.get(id as usize) {
            if v.contains(&id) { return (v, ever); }
            v.push(id);
            ever &= t.wake_at == u64::MAX;
            let (wait, peer) = (t.wait, t.peer);
            id = self.behind(wait, peer);
        }
        (v, false)
    }
    /// Which thread has what this one (an object) is parked at: a lock of java.util.concurrent, or a task whose result it wants. 0: nobody knows
    fn parked_at(&mut self, peer: Ref) -> u32 {
        if peer == 0 { return 0; }
        let b = self.heap.r32(peer, self.k.th_block);
        if b == 0 { return 0; }
        let c = self.heap.class_of(b);
        let at = (c & 7) as usize;
        if self.fr.owners[at].0 != c || c == 0 {
            let (mut s, mut off) = (c, 0);
            while s != NONE {
                let f = match self.cls(s).desc() { b"Ljava/util/concurrent/locks/AbstractOwnableSynchronizer;" => "exclusiveOwnerThread", b"Ljava/util/concurrent/FutureTask;" => "runner", _ => "" };
                if !f.is_empty() { off = self.field_off(s, f); break; }
                s = self.cls(s).sup;
            }
            self.fr.owners[at] = (c, off);
        }
        let off = self.fr.owners[at].1;
        if off == 0 { return 0; }
        let o = self.heap.r32(b, off);
        if o == 0 { 0 } else { self.heap.r64(o, self.k.th_peer) as u32 }
    }
    /// This thread can go on. If it is the main thread, whoever runs now ends his turn.
    #[inline]
    pub fn woke(&mut self, id: u32) { if id == self.main_tid && self.strict() { self.next = id; if self.ext.fw.held.ready == 0 { self.ext.fw.held.ready = self.host.now(); } } }
    /// The same for a message or a signal to whoever may be the main thread. On a phone it takes a moment until that is there, on another processor, and many an app
    /// relies on it: it posts something and only then sets what that needs. So whoever runs now may go on that long.
    pub fn called(&mut self, id: u32) {
        if id != self.main_tid || !self.strict() { return; }
        let now = self.host.now();
        if self.ext.fw.held.ready == 0 { self.ext.fw.held.ready = now; }
        self.due = self.due.min(if ticks() == 0 { now + GRACE } else { ticks() + (GRACE * self.fr.pace >> 10) });
    }
    /// Who has the next turn: somebody with sound, the front, or `other`, whose turn it is among the rest? Each is 0 if there is none.
    pub fn first(&mut self, loud: u32, front: u32, other: u32, now: u64) -> u32 {
        let opens = self.ext.fw.screen.seq == 0;
        let f = &mut self.fr;
        if front == 0 { f.rested = now; }
        if loud != 0 && f.noise < NOISE { return loud; }
        // whoever has what the main thread waits for has some more time to give it back
        let most = if front != self.main_tid { 2 * AHEAD } else if opens { OPENS } else { AHEAD };
        if front == 0 || other != 0 && (f.ahead >= most || std::mem::take(&mut f.polite)) { other } else { front }
    }
    /// The turn of `id` took `ns`.
    pub fn took(&mut self, id: u32, front: u32, ns: u64, now: u64) {
        let Some(Some(t)) = self.threads.get(id as usize) else { return };
        let (loud, opens, f) = (t.nice <= LOUD, self.ext.fw.screen.seq == 0, &mut self.fr);
        f.noise = if loud { f.noise + ns } else { f.noise.saturating_sub(ns) };
        if id == front { f.ahead = (f.ahead + ns).min(2 * AHEAD); f.worked = true; f.made += self.heap.total_alloc - f.was; } else if !loud { f.ahead = f.ahead.saturating_sub(ns * if opens { 3 } else if now > f.rested + LONG { 4 } else { 16 }); }
    }
    /// A turn begins. `next`: when the main thread or somebody with sound wants to go on
    #[inline]
    pub fn limit(&mut self, id: u32, front: u32, now: u64, next: u64) {
        let ns = (if front == 0 { REST } else if id == front { OWN } else { TURN }).min(next.saturating_sub(now)).max(LEAST);
        if ticks() == 0 { self.due = now + ns; return; }
        let (t, f) = (ticks(), &mut self.fr);
        // how fast the processor counts is measured again and again; a clock that jumped (the computer slept) says nothing
        let d = now.saturating_sub(f.at);
        if f.at == 0 || d > 50 * MS {
            let p = if f.at == 0 || d > 60_000 * MS { 0 } else { (t.wrapping_sub(f.ticks) as u128 * 1024 / d as u128) as u64 };
            if (200..20_000).contains(&p) { f.pace = p; }
            if f.at == 0 || d > 1000 * MS || p == 0 { (f.ticks, f.at) = (t, now); }
            if f.pace == 0 { f.pace = 1024; }
        }
        self.due = t + (ns * f.pace >> 10);
        // the first one of a turn looks
        f.asks = 0;
    }
    /// Small collections come when so much was made. In the turns of the front there is half as much room again: all but few pictures need less than that, and
    /// then nobody collects in the middle of them. Only while something moves: otherwise old objects would be marked (steps.rs) more slowly than new ones come.
    #[inline]
    pub fn room(&mut self, front: bool, now: u64) {
        let more = front && self.ext.fw.pulse.busy(now);
        let (h, f) = (&mut self.heap, &mut self.fr);
        // somebody else has set it (games have more)
        if h.young_limit != f.raised || f.raised == 0 { f.usual = h.young_limit; f.raised = f.usual / 2 * 3; }
        h.young_limit = if more && !h.check { f.raised } else { f.usual };
        (f.works, f.was) = (front, h.total_alloc);
    }
    /// The main thread rests now, with some time until the next beat: is it better to collect at once than in the next picture?
    pub fn tidy(&mut self, now: u64) -> bool {
        let f = &mut self.fr;
        if !std::mem::take(&mut f.worked) { return false; }
        f.need = std::mem::take(&mut f.made).max(f.need - f.need / 8);
        let (need, usual, cost) = (f.need, self.heap.enough(f.usual), f.cost);
        let young = self.heap.young_bytes as u64;
        if self.heap.check || usual == 0 || !self.ext.fw.pulse.busy(now) || self.pause(now) < (2 * cost).max(4 * MS) { return false; }
        young > usual as u64 / 3 && young + need > usual as u64 || self.heap.steps.phase == crate::steps::Phase::Idle && self.heap.held() > self.full_at(now)
    }
    /// Is this turn over? Asked behind native methods; code without them ends by what it has done.
    #[inline(always)]
    pub fn late(&mut self) -> bool {
        if cfg!(target_arch = "x86_64") { if self.fr.asks > 0 { self.fr.asks -= 1; return false; } return self.look(); }
        // here there is only the clock of the host, which takes longer
        self.fr.asks = self.fr.asks.wrapping_add(1);
        self.due != u64::MAX && self.fr.asks & 15 == 0 && self.host.now() >= self.due
    }
    fn look(&mut self) -> bool {
        let (t, f) = (ticks(), &mut self.fr);
        let quick = t.wrapping_sub(f.seen) < QUICK * f.row.max(1) as u64;
        f.row = if !quick { 1 } else if f.works || self.due == u64::MAX { ROW } else { SHORT };
        (f.asks, f.seen) = (f.row - 1, t);
        t >= self.due
    }
    /// The services of the system (java/tinydroid) are written as if nobody else were there. On a phone each has a lock and threads of its own; here the threads of the app go
    /// through them themselves. So nobody is interrupted in the middle of one, as in a kernel that does not interrupt itself: he goes on until he is out of it, or waits for
    /// something. Most are done in a fraction of a millisecond. One that takes longer than `WHOLE` has to look after itself.
    pub fn serve(&mut self, t: &mut Thread) {
        // (the mark is in the frame of that call: the next one from the same place is as good as any other)
        let Some(at) = self.serving(t) else { return };
        if *t.w(at + F_FLAGS) & FF_LONG != 0 { return; }
        let (mut next, mut last, mut spent) = (self.next, self.host.now(), 0);
        self.due = u64::MAX;
        loop {
            self.next = 0;
            // (whoever goes on after a collection has new objects in his frames again)
            if self.heap.gc_request { self.collect(t.id); t.fresh = true; }
            crate::interp::run(self, t, BIT);
            // whoever was woken meanwhile has the next turn
            if next == 0 { next = self.next; }
            let Some(at) = self.serving(t) else { break };
            if self.exit_code.is_some() { break; }
            // The clock goes on while the computer does something else: then no time was used here. So one round counts for a quarter of all at most.
            let now = self.host.now();
            spent += (now - last).min(whole() / 4);
            last = now;
            if spent >= whole() { *t.w(at + F_FLAGS) |= FF_LONG; break; }
        }
        self.next = next;
    }
    /// Is this thread in a service, with nothing of an app on top of it? Where on the stack?
    fn serving(&self, t: &Thread) -> Option<u32> {
        let (dex, all) = self.ext.fw.own;
        if t.dead || t.held || t.out || t.on != 0 || t.wait != Wait::None || all == 0 { return None; }
        let mut fp = t.fp;
        for _ in 0..DEEP {
            let kind = *t.w(fp + F_FLAGS) & FK_MASK;
            if kind == FK_BASE { return None; }
            if kind == FK_DEX || kind == FK_NATIVE {
                let id = self.mth(*t.w(fp + F_METHOD)).class;
                let c = self.cls(id);
                if c.loader() != 0 { return None; }
                if c.dex() == dex && (id == all || self.ext.fw.synth.contains_key(&id)) { return Some(fp); }
            }
            fp -= *t.w(fp + F_PREV);
        }
        None
    }
    /// Nobody wants a turn.
    pub fn all_rest(&mut self) { (self.fr.ahead, self.fr.noise, self.fr.polite) = (0, 0, false); }
}
