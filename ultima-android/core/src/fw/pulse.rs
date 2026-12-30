//! When the screen gets its pictures.
//!
//! Nothing is drawn that has not changed. The beat says how often in a second there *can* be something new: apps move their
//! things from beat to beat. It is a grid in time, not a pause after the last picture, so that all distances are the same, and where
//! the host knows the monitor it lies on the moments at which that shows a new picture.
//!
//! An app needs longer for some pictures than for others. Each of them belongs to a beat: what moves is drawn where it should be at that
//! moment. If it were seen as soon as it is done, a slow one would come late and the one after it too early, and everything would go in
//! jerks although nearly all pictures are quick enough. So each is seen the same time after its beat. This time (`lead`) is as short as
//! can be for an app that is always quick, and longer for others; a phone takes two or three beats for everything. An app that cannot make
//! so many pictures shows fewer of them, but each at its time. Games are the exception: their players want to see everything at once.
use crate::vm::*;

/// Without a wish there are about so many pictures a second.
const USUAL: u32 = 60;
/// A picture that is done later than this before the monitor takes a new one may be too late for it.
const SAFE: u64 = 3_500_000;
/// After so long without a picture nothing moves any more.
const STILL: u64 = 100_000_000;
/// How many of the last pictures say what the next ones will need
const MANY: usize = 32;
#[derive(Default)]
pub struct Pulse {
    /// chosen: so many a second at most; 0: no wish
    pub rate: u32,
    /// It is for a game: that rate and no other, and no picture waits.
    pub game: bool,
    // a moment of the grid, the time between two beats, that between two pictures of the monitor, when to ask the host again
    at: u64, every: u64, fine: u64, ask: u64,
    /// The beat that the picture in the making belongs to, 0: none yet; how much later it is seen, in pictures of the monitor
    beat: u64, lead: u32,
    // the app is in the middle of one
    work: bool,
    // how much later each of the last ones could have been seen, and how many there were; how many one after the other would have been in time with less
    took: [u8; MANY], n: usize, good: u32,
    // the beat of the last one, and when it was seen
    shown: (u64, u64),
    pub even: Even,
    /// when pictures were there, while somebody measures
    pub seen: Option<Vec<u64>>,
    // when the last picture was there, and how many came one shortly after the other
    last: u64, row: u32,
    // when a picture came the last time that was one of several
    stir: u64,
    /// when somebody touched the screen last
    pub hand: u64,
    /// what they cost, while somebody measures that
    pub cost: Option<Cost>,
}
/// Pictures of something that moves: all of them, those that came sooner or later after their beat than the one before, and those that nobody saw because the
/// next one was there already
#[derive(Default, Clone, Copy)]
pub struct Even { pub all: u32, pub uneven: u32, pub lost: u32 }
/// Processor time of pictures: a computer that is busy with other things changes nothing about it.
#[derive(Default)]
pub struct Cost { /* ns of work that helpers would have done, and that is in none of them */ pub away: u64,
    /// for each picture, in microseconds: work since the one before, and what of it was drawing
    pub each: Vec<(u32, u32)>, pub last: u64,
    /// how long the main thread was busy with each picture itself, in microseconds: everything from looking for what has changed to giving it to the window, and
    /// painting alone. Helpers do a part of that, so this is no work but time
    pub main: Vec<(u32, u32)>,
    /// the first touch that no picture has answered yet, and how long that took for others
    pub touch: u64, pub lag: Vec<u32>,
    /// the beats that pictures belong to, and when they were seen (or would be, on a monitor that goes with the beat)
    pub beats: Vec<(u64, u64)>,
    /// Pictures that took the main thread longer than there was time for them, in microseconds from when it began (ledger.rs), and which one in `each`
    pub late: Vec<(u32, u32)>,
}
impl Pulse {
    /// Whatever moves, nobody has touched it for seconds: a sign that turns for ever, a picture that breathes
    pub fn alone(&self, now: u64) -> bool { self.hand == 0 || now > self.hand + 2_500_000_000 }
    /// Does something move, because somebody pushed it a moment ago or by itself, so that a pause would be seen? One picture that is late does not end it.
    /// Before the first touch nobody has pushed anything: an app that starts is not in a hurry.
    pub fn busy(&self, now: u64) -> bool { self.hand != 0 && now < self.hand + 2_500_000_000 || self.stir != 0 && now < self.stir + 1_000_000_000 }
    pub fn set(&mut self, rate: u32, game: bool) { if (rate, game) != (self.rate, self.game) { *self = Pulse { rate: if rate == 0 { 0 } else { rate.clamp(10, 240) }, game, seen: self.seen.take(), cost: self.cost.take(), ..Default::default() }; } }
    /// When the last picture was there
    pub fn shown(&self) -> u64 { self.last }
    /// Time between two beats, as it is now
    pub fn every(&self) -> u64 { if self.every == 0 { 1_000_000_000 / if self.rate == 0 { USUAL } else { self.rate } as u64 } else { self.every } }
    /// The first beat after `now`
    fn after(&self, now: u64) -> u64 { let e = self.every(); if now >= self.at { self.at + ((now - self.at) / e + 1) * e } else { self.at - (self.at - now - 1) / e * e } }
    /// The monitor's grid moves a little against our clock. Of its beats take the one that is nearest to what would come next.
    fn tune(&mut self, now: u64, at: u64, every: u64, fine: u64) {
        self.fine = fine;
        if self.every == 0 { (self.at, self.every) = (at, every); return; }
        let next = self.after(now) as i64;
        let k = (next - at as i64 + fine as i64 / 2).div_euclid(fine as i64);
        (self.at, self.every) = ((at as i64 + k * fine as i64).max(0) as u64, every);
    }
    /// The app starts to work on the picture for the beat `at`. If it comes too late for that, the picture belongs to a later one. Returns which.
    pub fn begin(&mut self, at: u64, now: u64) -> u64 {
        let e = self.every();
        let b = if now >= at + e { now - (now - at) % e } else { at };
        // nothing has moved for a moment: nobody sees now that the time until pictures are seen becomes another one
        if b > self.beat + STILL { self.lead = (1..self.most()).find(|l| self.late(*l) * 10 < self.count().max(1)).unwrap_or(self.most()); self.good = 0; }
        (self.beat, self.work) = (b, true);
        b
    }
    /// The moment that the picture in the making shows
    pub fn moment(&self, now: u64) -> u64 { if self.beat != 0 && now < self.beat + STILL { self.beat } else { now } }
    /// From when on it may be in the window; 0: at once
    pub fn until(&self) -> u64 { if self.game || self.beat == 0 { 0 } else { self.beat + (self.lead.max(1) - 1) as u64 * self.fine } }
    /// Is the app in the middle of a picture?
    pub fn at_work(&self) -> bool { self.work }
    /// It has come back from that.
    pub fn rest(&mut self) { self.work = false; }
    fn count(&self) -> usize { self.n.min(MANY) }
    /// How many of the last pictures would have been too late with this lead
    fn late(&self, lead: u32) -> usize { self.took[..self.count()].iter().filter(|t| **t as u32 > lead).count() }
    /// The longest lead. Only one picture at a time may wait in the host while another one is drawn. If they are slow there is never more than one.
    fn most(&self) -> u32 { let k = ((self.every + self.fine / 2) / self.fine.max(1)) as u32; 2 * k + 1 + (self.late(k + 1) * 2 > self.count()) as u32 }
    /// The picture is done. When is it seen, and was that in time?
    fn done(&mut self, now: u64) {
        let (b, f) = (self.beat, self.fine);
        if self.game || b == 0 || f == 0 || now >= b + STILL { self.shown = (0, 0); return; }
        let took = (now + SAFE).saturating_sub(b).div_ceil(f).clamp(1, 255) as u32;
        let lead = self.lead.max(1);
        let seen = b + took.max(lead) as u64 * f;
        let (b0, s0) = std::mem::replace(&mut self.shown, (b, seen));
        if s0 != 0 && b < b0 + STILL {
            self.even.all += 1;
            if seen <= s0 { self.even.lost += 1; } else if seen - s0 != b - b0 { self.even.uneven += 1; }
        }
        if let Some(c) = &mut self.cost { c.beats.push((b, seen)); }
        self.took[self.n % MANY] = took as u8;
        self.n += 1;
        self.lead = lead;
        if took >= lead { self.good = 0; } else { self.good += 1; }
        if took > lead { if lead < self.most() && (lead == 1 || self.late(lead) * 10 >= self.count()) { self.lead += 1; } }
        // for some seconds none has needed it
        else if self.good >= 300 { self.lead -= 1; self.good = 0; }
    }
}
/// Every how many-th picture of a monitor that takes `fine` ns for each is best for so many a second (0: no wish)? A game gets what it wants or nothing.
pub fn fit(fine: u64, hz: u32, game: bool) -> Option<u32> {
    let has = 1e9 / fine.max(1) as f64;
    let wish = if hz == 0 { USUAL } else { hz } as f64;
    if game { let n = (has / wish).round(); return if n < 1. || (has / n / wish - 1.).abs() > 0.03 { None } else { Some(n as u32) }; }
    // too few are worse than too many
    let far = |n: u32| { let d = (has / n as f64 / wish).ln(); if d < 0. { d * -1.5 } else { d } };
    (1..=50).min_by(|a, b| far(*a).total_cmp(&far(*b)))
}
/// How even was it? `v`: the beats that pictures belong to, and when they were seen. Returns how many a second there were while something moved, how many of a hundred
/// came too soon or too late for what they show, and how far, in ms, what was seen was from a motion without any steps (the root of the mean square: 4.8 for
/// 60 even pictures a second, 9.6 for 30).
pub fn even(v: &[(u64, u64)]) -> (f64, f64, f64) {
    let (mut time, mut n, mut uneven, mut off) = (0f64, 0u32, 0u32, 0f64);
    let mut one = |s: &[(f64, f64)]| {
        if s.len() < 3 { return; }
        let all: f64 = s[s.len() - 1].1 - s[0].1;
        // while a picture is seen: where it is, and where it should be at the beginning and at the end
        let held = || s.windows(2).map(|w| (w[0].0 - w[0].1, w[0].0 - w[1].1, w[1].1 - w[0].1));
        let mean = held().map(|(p, q, d)| (p + q) / 2. * d).sum::<f64>() / all;
        off += held().map(|(p, q, d)| { let (p, q) = (p - mean, q - mean); (p * p + p * q + q * q) / 3. * d }).sum::<f64>();
        uneven += s.windows(2).filter(|w| ((w[1].1 - w[0].1) - (w[1].0 - w[0].0)).abs() > 1.).count() as u32;
        n += s.len() as u32 - 1;
        time += all;
    };
    let mut s: Vec<(f64, f64)> = vec![];
    for (b, t) in v.iter().map(|x| (x.0 as f64 / 1e6, x.1 as f64 / 1e6)) {
        if let Some(l) = s.last().copied() { if t - l.1 > STILL as f64 / 1e6 || b < l.0 { one(&s); s.clear(); } else if t <= l.1 { s.pop(); } }
        s.push((b, t));
    }
    one(&s);
    if n == 0 { return (0., 0., 0.); }
    (n as f64 * 1000. / time, uneven as f64 * 100. / n as f64, (off / time).sqrt())
}
/// A picture is there. `from`: the processor time when its drawing began
pub fn there(vm: &mut Vm, from: u64) {
    let now = vm.host.now();
    let p = &mut vm.ext.fw.pulse;
    p.row = if now < p.last + 60_000_000 { p.row + 1 } else { 1 };
    p.last = now;
    p.done(now);
    if p.row > 3 { p.stir = now; }
    if let Some(s) = &mut p.seen { s.push(now); }
    super::ledger::there(vm, now);
    if vm.ext.fw.pulse.cost.is_some() { let t = vm.host.spent(); let c = vm.ext.fw.pulse.cost.as_mut().unwrap(); c.each.push(((t.saturating_sub(c.last) / 1000) as u32, (t.saturating_sub(from) / 1000) as u32)); c.last = t; if c.touch != 0 { let l = vm.host.now() - c.touch; c.lag.push((l / 1000) as u32); c.touch = 0; } }
}
/// When the next picture is due
pub fn next(vm: &mut Vm) -> u64 {
    let now = vm.host.now();
    if now >= vm.ext.fw.pulse.ask {
        let (hz, game) = (vm.ext.fw.pulse.rate, vm.ext.fw.pulse.game);
        let b = vm.host.beat(hz, game);
        let p = &mut vm.ext.fw.pulse;
        p.ask = now + 500_000_000;
        match b { Some((at, every, fine)) => p.tune(now, at, every, fine), None => if p.every == 0 { let e = p.every(); (p.at, p.every, p.fine) = (now, e, e); } }
    }
    vm.ext.fw.pulse.after(now)
}
/// The beat that is nearest to a time, for whoever plans ahead
pub fn near(vm: &mut Vm, t: u64) -> u64 { next(vm); let p = &vm.ext.fw.pulse; p.after(t.saturating_sub(p.every() / 2 + 1)) }
/// How many beats there are in a second. It is what the monitor allows, and not always what was chosen.
pub fn speed(vm: &mut Vm) -> u32 { if vm.ext.fw.pulse.every == 0 { next(vm); } (1e9 / vm.ext.fw.pulse.every() as f64).round() as u32 }

/// The beat after the one that a looper has just heard of. A thread that does nothing but count beats (Unity has one, and starts the next
/// picture when it has counted enough) hears every one of them on a phone, where it has a processor of its own. Here it may have
/// waited for others: then it hears those that went by one after the other, or the count is wrong and the game waits for nothing.
/// Threads that do some work for each beat hear of the next one, as everywhere.
pub fn next_for(vm: &mut Vm, l: u32) -> u64 {
    let at = next(vm);
    let e = vm.ext.fw.pulse.every();
    let used = vm.t().ns + vm.host.now().saturating_sub(vm.since);
    let o = &vm.ext.fw.loopers[l as usize];
    if l == vm.ext.fw.main_looper || o.beat == 0 || o.beat + e / 2 >= at || at - o.beat > 12 * e || used - o.spent.min(used) > 1_500_000 { return at; }
    vm.ext.fw.pulse.after(o.beat + e / 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MS: u64 = 1_000_000;
    fn new(rate: u32) -> Pulse { let mut p = Pulse::default(); p.set(rate, false); let e = p.every(); p.tune(1000 * MS, 1000 * MS, e, e); p }
    #[test]
    fn a_start_is_no_movement() {
        let mut p = new(0);
        assert!(!p.busy(100 * MS));
        p.hand = 100 * MS;
        assert!(p.busy(2000 * MS) && !p.busy(2700 * MS));
        p.stir = 2700 * MS;
        assert!(p.busy(3600 * MS) && !p.busy(3800 * MS));
    }
    #[test]
    fn the_grid_is_even() {
        for r in [0, 30, 60, 90, 120] {
            let p = new(r);
            let mut t = 1000 * MS;
            for _ in 0..500 { let n = p.after(t); assert_eq!(n - t, p.every()); assert_eq!(p.after(t + p.every() / 2), n); t = n; }
        }
    }
    #[test]
    fn a_monitor_that_drifts() {
        // 59.94 pictures a second, looked at every half a second
        let e = 16_683_350u64;
        let mut p = new(60);
        let (mut t, mut last) = (1000 * MS, 0);
        for i in 0..6000u64 {
            if i % 30 == 0 { p.tune(t + 3 * MS, 1000 * MS + 5 * MS + (t / e) * e % (e * 7), e, e); }
            let n = p.after(t + 3 * MS);
            if last != 0 && i > 40 { let d = n - last; assert!(d.abs_diff(e) < MS, "{d} after {i}"); }
            last = n; t = n;
        }
    }
    #[test]
    fn every_monitor() {
        let n = |has: f64, hz, game| fit((1e9 / has) as u64, hz, game);
        for (has, every) in [(30., 1), (50., 1), (59.94, 1), (60., 1), (75., 1), (90., 1), (100., 2), (120., 2), (144., 2), (165., 3), (240., 4), (360., 6)] { assert_eq!(n(has, 0, false), Some(every), "{has}"); }
        // no monitor shows more than it can, and half of 60 stays half of 60
        assert_eq!(n(60., 120, false), Some(1));
        assert_eq!(n(60., 30, false), Some(2));
        assert_eq!(n(144., 30, false), Some(5));
        assert_eq!(n(144., 60, true), None);
        assert_eq!(n(120., 60, true), Some(2));
        assert_eq!(n(60., 120, true), None);
    }
    /// An app that needs this long for each picture (in 0.1 ms), one after the other, as soon as it can and may. Pictures a second, how many of a hundred are uneven, how far off
    fn app(p: &mut Pulse, cost: &mut dyn FnMut(u64) -> u64) -> (f64, f64, f64) {
        let (mut t, mut at, mut v) = (1000 * MS, 1000 * MS, vec![]);
        p.cost = Some(Cost::default());
        for i in 0..3000 {
            t = t.max(at);
            let b = p.begin(at, t);
            at = p.after(t);
            t += cost(i) * MS / 10;
            assert!(b <= t);
            p.done(t);
            // a second in which nothing moves
            if i % 500 == 499 { t += 1000 * MS; at = p.after(t); }
        }
        std::mem::swap(&mut v, &mut p.cost.as_mut().unwrap().beats);
        even(&v)
    }
    /// Apps that need more or less of the time that a picture has: without all this the last four have 48 pictures a second with 22 uneven ones, 48 with 32, 48 with 40, 37 with 47
    #[test]
    fn uneven_apps_look_even() {
        let mut s = 7u64;
        let mut about = move |mean: u64, more: u64| { s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); mean - more + (s >> 33) % (2 * more + 1) };
        let mut p = new(0);
        let r = app(&mut p, &mut |_| about(50, 10));
        assert!(r.0 > 59.5 && r.1 < 1. && r.2 < 5., "quick: {r:?}");
        assert_eq!(p.lead, 1);
        let mut p = new(0);
        let r = app(&mut p, &mut |i| about(80, 15) + if i % 6 == 5 { 140 } else { 0 } + if i % 60 == 59 { 350 } else { 0 });
        // one of sixty is allowed to be late: the pause after it is 3 of these ms, whatever the rest does
        assert!(r.0 > 56. && r.1 < 6. && r.2 < 8., "a feed: {r:?}");
        let mut p = new(0);
        let r = app(&mut p, &mut |_| about(140, 40));
        assert!(r.0 > 59. && r.1 < 2. && r.2 < 5.5, "just enough: {r:?}");
        let mut p = new(0);
        let r = app(&mut p, &mut |_| about(200, 40));
        // 50 of 60 beats have a picture: 7.9 is what that is at best
        assert!(r.0 > 49. && r.1 < 3. && r.2 < 8., "too heavy: {r:?}");
        let mut p = new(0);
        let r = app(&mut p, &mut |_| about(270, 50));
        assert!(r.0 > 36. && r.1 < 12. && r.2 < 11., "much too heavy: {r:?}");
        // half as many were chosen: then there is time for all of it
        let mut p = new(30);
        let r = app(&mut p, &mut |_| about(200, 40));
        assert!(r.0 > 29.5 && r.1 < 1. && r.2 < 10., "thirty: {r:?}");
    }
}
