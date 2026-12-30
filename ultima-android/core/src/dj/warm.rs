//! What earlier starts have learned, and work for pauses.
//!
//! Every start begins with nothing translated, and the first seconds of an app are those in which everything is wanted for the first time. So which methods
//! were worth it is written down for each app, and for the platform: `warm-<app>` and `warm` in data/system, where no app sees them. At the next
//! start they are translated in pauses (`ahead`), the most used ones first. An app that was never open may bring a profile (assets/dexopt/baseline.prof).
//!
//! A method is known by the checksum of its DEX file and its number in there: of another version of the app nothing is taken over. Only classes that
//! are initialised already are looked at. Nobody loads one for this, and none is initialised.
use super::*;
use std::time::Instant;

/// Four bytes, here as in the file: which DEX file (a number in `sums`), what we know, which method
#[derive(Clone, Copy, PartialEq, Debug)]
struct Known { slot: u8, flags: u8, idx: u16 }
/// It was worth the better kind of translation; so many starts in a row (steps of 2) did without it; in this start it was dealt with
const HOT: u8 = 1;
const MISS: u8 = 2;
const MISSED: u8 = 14;
const DONE: u8 = 16;
/// So many starts may do without a method before it is forgotten
const PATIENCE: u8 = 5;
/// At most so many are written down, for an app and for the platform; so many are taken from a profile that the app brings
const MOST_KNOWN: usize = 6000;
const MOST_BOOT: usize = 2500;
const MOST_BROUGHT: usize = 4000;
/// Translate ahead only up to so much code: from the list, and from a profile, which knows less about this device
const ROOM: usize = 2 << 20;
const ROOM_BROUGHT: usize = 1 << 19;
/// In the file, with the number of DEX files: `light`
const LIGHT: u32 = 1 << 31;
const MAGIC: &[u8; 4] = b"mgp1";
/// So long at a time, at most, or whoever touches the screen would wait
const TURN: u64 = 1_500_000;
/// After so long without a picture the screen rests, and so much code stays then
const QUIET: u64 = 10_000_000_000;
const KEPT: usize = 1 << 19;
/// Time between two times that somebody asks whether the list has to be written: a disk is not there for the same thing every few seconds, so that is only done
/// if one of so many methods is news
const REST: u64 = 5_000_000_000;
/// And later, when most of what an app needs has been seen
const LONG: u64 = 60_000_000_000;
const PART: usize = 8;
/// So long an app has to be open before it says something about what is not needed
const EARLY: u64 = 30_000_000_000;

#[derive(Default)]
pub struct Warm {
    /// 0: nobody has looked yet; 1: there is a list; 2: does the app bring a profile?; 3: that is the list; 4: there is none
    state: u8,
    name: String,
    /// The last start had so little to do that it would not have begun to translate (`busy`): this one does not begin before it has to. Did we begin this time,
    /// and was there a lot to do since? Looked at each second: when that began, and what had been done by then
    light: bool, ours: bool, heavy: bool, from: u64, had: u64,
    /// checksums of the DEX files, and which files these are here (+ 1)
    sums: Vec<u32>, here: Vec<u32>, dexes: usize,
    known: Vec<Known>,
    /// how far we are with them; how many had to be left out, because their class is not there; how much Java had run then
    at: usize, left: u32, ran: u64, /* not the first time */ twice: bool,
    /// put off, because a picture was waiting: since when
    soon: Vec<(MethodId, bool, u64)>,
    /// thrown away, but worth it: file, number, better kind, hits
    gone: Vec<(u16, u16, bool, u8)>,
    /// translations since the list was written, and when that was
    /// when the screen rested, and what went then: file, number, the best at the end
    rested: u64, /* whoever packs memory has to look again */ pub slept: bool, back: Vec<(u16, u16)>,
    pub fresh: u32, /* when the first pause was, and the last time that somebody asked */ first: u64, asked: u64, writes: u32,
}
impl Warm {
    pub fn report(&self) -> String { if self.state == 0 { return String::new(); } format!("\n  learned before: {} methods{}, {} without a class so far; written {} times", self.known.len(), match self.state { _ if self.light => " (it was a small app)", 3 => " (the app brought them)", 4 => " (no list)", _ => "" }, self.left, self.writes) }
    /// The code of this method goes; its name stays.
    pub fn keep(&mut self, x: &Method, hot: bool, ever: bool, hits: u8) { if ever && self.gone.len() < MOST_KNOWN { self.gone.push((x.dex, x.didx, hot, hits)); } }
    /// The number of a DEX file in our list
    fn slot(&mut self, sum: u32) -> Option<u8> {
        let k = self.sums.iter().position(|s| *s == sum).unwrap_or_else(|| { self.sums.push(sum); self.dexes = 0; self.sums.len() - 1 });
        if k < 256 { Some(k as u8) } else { None }
    }
}
/// The checksum of a DEX file
fn sum(d: &crate::dex::Dex) -> u32 { crate::dex::rd32(d.data, 8) }

/// This one has to wait for a pause.
pub fn later(vm: &mut Vm, m: MethodId, hot: bool) {
    let now = vm.since;
    let w = &mut vm.dj.warm;
    match w.soon.iter_mut().find(|s| s.0 == m) { Some(s) => s.1 |= hot, None => if w.soon.len() < 512 { w.soon.push((m, hot, now)); vm.dj.j.as_mut().unwrap().stats.later += 1; } }
}
/// Did it wait for a pause for so long that there will be none?
pub fn overdue(vm: &mut Vm, m: MethodId) -> bool {
    let now = vm.since;
    let w = &mut vm.dj.warm;
    match w.soon.iter().position(|s| s.0 == m && now > s.2 + 3_000_000_000) { Some(k) => { w.soon.remove(k); true } None => false }
}

/// Nobody waits for anything for the next `pause` ns: translate for a small part of that. One method that takes longer is begun if it is done well before the
/// end. Returns when there is more to do, in ns from now: 0 if that is now, u64::MAX for nothing.
pub fn ahead(vm: &mut Vm, pause: u64) -> u64 {
    if vm.dj.state == 1 || vm.dj.depth > 0 || vm.ext.fw.screen.seq == 0 { return u64::MAX; }
    vm.dj.calm = true;
    let t0 = Instant::now();
    let more = work(vm, t0, pause);
    if !more { kept::again_(vm); }
    // there is time for the file that later starts take their code from
    let later = if more { 0 } else { let ns = (pause / 4).min(TURN); if (t0.elapsed().as_nanos() as u64) < ns { kept::idle(vm, ns, pause) } else { 0 } };
    vm.dj.calm = false;
    if later == 0 { return 0; }
    if vm.dj.state != 2 { return later; }
    // the screen rests: then code that did little rests, too, as pages that nobody has
    let (now, last) = (vm.host.now(), vm.ext.fw.pulse.shown().max(vm.ext.fw.pulse.hand));
    let w = &mut vm.dj.warm;
    if w.rested >= last || vm.ext.fw.pulse.hand == 0 { return later; }
    if now < last + QUIET { return later.min(last + QUIET - now); }
    w.rested = now;
    rest(vm);
    later
}
/// What did the least goes, down to `KEPT`, first what was made ahead and never used. When somebody touches the screen again it comes back.
fn rest(vm: &mut Vm) {
    let j = vm.dj.j.as_ref().unwrap();
    if j.used <= KEPT { return; }
    let mut l: Vec<(bool, bool, u8, u32, u32, (u16, u16))> = j.units.iter().filter(|u| !u.dead && u.kept == NONE).map(|u| (u.ever, u.hot, u.hits, u.at, u.len, u.id)).collect();
    l.sort_unstable();
    let (mut much, mut gone) = (j.used - KEPT, std::collections::HashSet::new());
    for x in &l { if much == 0 { break; } much = much.saturating_sub(x.4 as usize); gone.insert(x.3); vm.dj.warm.back.push(x.5); }
    sweep(vm, |u| gone.contains(&u.at));
    vm.dj.warm.slept = true;
}
fn work(vm: &mut Vm, t0: Instant, pause: u64) -> bool {
    let ns = (pause / 4).min(TURN);
    // what the app says about itself counts only when it has become clear that there is a lot to do: small ones do not pay for this
    match vm.dj.warm.state { 0 => return begin(vm), 2 if vm.dj.state == 2 => return brought(vm), _ => {} }
    if vm.dj.state != 2 {
        if vm.dj.warm.state != 1 || vm.dj.warm.light { return false; }
        // the last start was not a small one
        vm.dj.state = 3;
        if !first(vm) { return false; }
        vm.dj.warm.ours = true;
    }
    let (now, done, w) = (vm.since, vm.insns, &mut vm.dj.warm);
    w.heavy |= !w.ours || done - w.had > BUSY && w.had != 0;
    if now > w.from + 1_000_000_000 || w.had == 0 { (w.from, w.had) = (now, done.max(1)); }
    let mut any = false;
    // is there time for this one?
    let mut fits = |vm: &Vm, m: MethodId, hot: bool| {
        let (p, t) = (price(vm, m, hot), t0.elapsed().as_nanos() as u64);
        let r = if t + p <= ns || !any && p <= pause / 4 * 3 { Fits::Now } else if p > TURN && p > pause / 4 * 3 { Fits::Never } else { Fits::Next };
        any |= r == Fits::Now;
        r
    };
    let mut k = 0;
    while let Some(&(m, hot, _)) = vm.dj.warm.soon.get(k) {
        match fits(vm, m, hot) { Fits::Now => { vm.dj.warm.soon.remove(k); translate(vm, m, hot); } Fits::Never => k += 1, Fits::Next => return true }
    }
    // what went at rest, now that somebody is there again
    while vm.ext.fw.pulse.hand > vm.dj.warm.rested {
        let Some(&(d, i)) = vm.dj.warm.back.last() else { break };
        let x = vm.dex(d as u32);
        if let Some(m) = vm.meant(x, i as u32).filter(|m| vm.mth(*m).flags & MF_CODE == 0) { match fits(vm, m, false) { Fits::Now => { translate(vm, m, false); } Fits::Never => {} Fits::Next => return true } }
        vm.dj.warm.back.pop();
    }
    let room = if vm.dj.warm.state == 3 { ROOM_BROUGHT } else { ROOM };
    if vm.dj.warm.at == vm.dj.warm.known.len() && vm.dj.warm.left > 0 && vm.insns > vm.dj.warm.ran + 2_000_000 { (vm.dj.warm.at, vm.dj.warm.left) = (0, 0); }
    places(vm);
    // a profile knows more than this device needs: first those that have run here, then the others
    if vm.dj.warm.state == 3 && vm.dj.warm.at == vm.dj.warm.known.len() && !vm.dj.warm.twice { let w = &mut vm.dj.warm; (w.at, w.left, w.twice) = (0, 0, true); }
    let mut n = 0;
    while vm.dj.warm.at < vm.dj.warm.known.len() {
        let w = &mut vm.dj.warm;
        let (k, i) = (w.known[w.at], w.at);
        n += 1;
        if n & 63 == 0 && t0.elapsed().as_nanos() as u64 > ns { return true; }
        w.ran = vm.insns;
        if k.flags & DONE != 0 { w.at += 1; continue; }
        let Some(m) = find(vm, k) else { let w = &mut vm.dj.warm; w.left += 1; w.at += 1; continue };
        let j = vm.dj.j.as_ref().unwrap();
        if vm.mth(m).flags & MF_CODE == 0 {
            if j.used > room.min(j.cap / 2) { let w = &mut vm.dj.warm; (w.at, w.left) = (w.known.len(), 0); break; }
            match fits(vm, m, false) { Fits::Now => {} Fits::Next => return true, Fits::Never => { let w = &mut vm.dj.warm; w.left += 1; w.at += 1; continue } }
            translate(vm, m, false);
            // what was made better will be again, as soon as its calls have seen somebody
            let (x, j) = (vm.mth(m), vm.dj.j.as_mut().unwrap());
            if k.flags & HOT != 0 && x.flags & MF_CODE != 0 { let most = j.hot.clamp(1, 250) as u8 - 1; j.units[j.recs[x.nat as usize].unit as usize].hits = most; }
        }
        let w = &mut vm.dj.warm;
        w.known[i].flags |= DONE;
        w.at += 1;
    }
    if vm.dj.warm.state == 3 && !vm.dj.warm.twice { return true; }
    let now = vm.host.now();
    if vm.dj.warm.first == 0 { (vm.dj.warm.first, vm.dj.warm.asked) = (now, now); }
    if ns >= 1_000_000 && !any && vm.dj.warm.fresh > 0 && now > vm.dj.warm.asked + ((vm.dj.warm.asked - vm.dj.warm.first) / 4).clamp(REST, LONG) { write(vm, now); vm.dj.warm.asked = now; }
    false
}
/// Is there time for a method in this pause, in the next one, or only in a longer one?
#[derive(PartialEq)]
enum Fits { Now, Next, Never }
/// Which of the DEX files that are here are in the list?
fn places(vm: &mut Vm) {
    if vm.dj.warm.dexes == vm.dexes.len() { return; }
    let have: Vec<u32> = vm.dexes.iter().map(|d| sum(d)).collect();
    let w = &mut vm.dj.warm;
    w.here = w.sums.iter().map(|s| have.iter().position(|h| h == s).map_or(0, |k| k as u32 + 1)).collect();
    w.dexes = have.len();
}
/// All that the list says and that is there, and is it worth the better kind of translation?
pub fn known(vm: &mut Vm) -> Vec<(MethodId, bool)> {
    if vm.dj.warm.state != 1 { return vec![]; }
    places(vm);
    (0..vm.dj.warm.known.len()).filter_map(|i| { let k = vm.dj.warm.known[i]; find(vm, k).map(|m| (m, k.flags & HOT != 0)) }).collect()
}
/// The method, if its class is ready
fn find(vm: &mut Vm, k: Known) -> Option<MethodId> {
    let d = vm.dj.warm.here[k.slot as usize].checked_sub(1)?;
    let (d, i) = (vm.dex(d), k.idx as u32);
    if i >= d.n_methods { return None; }
    let m = vm.meant(d, i)?;
    let x = vm.mth(m);
    if x.code == 0 || x.didx != k.idx || x.dex as u32 != d.id || vm.cls(x.class).status != Status::Initialized { return None; }
    if vm.dj.warm.state == 3 && x.flags & MF_CHECKED == 0 && !vm.dj.warm.twice { return None; }
    Some(m)
}

// ---- the file ----
/// The path of the app at work
fn app(vm: &Vm) -> Option<&str> { vm.dexes.iter().find(|d| d.loader != 0 && d.loader != u32::MAX && d.name.contains('!')).map(|d| d.name.split('!').next().unwrap()) }
fn begin(vm: &mut Vm) -> bool {
    let Some(p) = app(vm) else { return false };
    let name = format!("warm-{:08x}", crate::dex::hash_bytes(p.as_bytes()));
    let own = vm.host.vault(&name, None).and_then(|b| read(&b)).unwrap_or_default();
    let w = &mut vm.dj.warm;
    (w.name, w.state) = (name, if own.1.is_empty() { 2 } else { 1 });
    (w.sums, w.known, w.light) = own;
    true
}
fn read(b: &[u8]) -> Option<(Vec<u32>, Vec<Known>, bool)> {
    if b.len() < 8 || &b[..4] != MAGIC { return None; }
    let n = u32::from_le_bytes(b[4..8].try_into().unwrap());
    let (n, light) = ((n & !LIGHT) as usize, n & LIGHT != 0);
    let b = &b[8..];
    if n > 256 || b.len() < n * 4 || b.len() % 4 != 0 { return None; }
    let (s, k) = b.split_at(n * 4);
    let k: Vec<Known> = k.chunks(4).map(|c| Known { slot: c[0], flags: c[1] & (HOT | MISSED), idx: u16::from_le_bytes([c[2], c[3]]) }).filter(|k| (k.slot as usize) < n).take(MOST_KNOWN).collect();
    Some((s.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect(), k, light))
}
fn bytes(sums: &[u32], k: &[Known], light: bool) -> Vec<u8> {
    let mut b = MAGIC.to_vec();
    b.extend((sums.len() as u32 | if light { LIGHT } else { 0 }).to_le_bytes());
    for s in sums { b.extend(s.to_le_bytes()); }
    for k in k { b.extend([k.slot, k.flags & (HOT | MISSED), k.idx as u8, (k.idx >> 8) as u8]); }
    b
}
/// `now`: what was used in this start, the most used first. If that `count`s, those of `old` that were not are one start further away from it. Otherwise it is too
/// early to say what is not needed, or not much: that stays as it was.
fn merge(now: Vec<Known>, old: &[Known], count: bool, most: usize) -> Vec<Known> {
    let key = |k: &Known| (k.slot as u32) << 16 | k.idx as u32;
    let have: std::collections::HashSet<u32> = now.iter().map(key).collect();
    let mut v = now;
    if !count { let hot: std::collections::HashSet<u32> = old.iter().filter(|k| k.flags & HOT != 0).map(key).collect(); for k in &mut v { if hot.contains(&key(k)) { k.flags |= HOT; } } }
    v.extend(old.iter().filter(|k| !have.contains(&key(k))).filter_map(|k| { let m = (k.flags & MISSED) / MISS + count as u8; (m <= PATIENCE).then_some(Known { flags: k.flags & HOT | m * MISS, ..*k }) }));
    v.truncate(most);
    v
}
/// Does `new` say something else than what is in the file, for so many methods that it is worth writing? In which order they are says little.
fn differs(old: &[Known], new: &[Known]) -> bool {
    let said = |k: &Known| (k.slot, k.flags & (HOT | MISSED), k.idx);
    let have: std::collections::HashSet<_> = old.iter().map(said).collect();
    let more = new.iter().filter(|k| !have.contains(&said(k))).count();
    // as many as are new or say something else, or those that went
    more.max(old.len().saturating_sub(new.len())) * PART > new.len()
}
fn write(vm: &mut Vm, at: u64) {
    let j = vm.dj.j.as_ref().unwrap();
    // better kind, how often a slice ended there, when it was made
    let mut l: Vec<(bool, u8, u32, u16, u16)> = j.units.iter().enumerate().filter(|(_, u)| !u.dead && u.ever).map(|(i, u)| (u.hot, u.hits, i as u32, u.id.0, u.id.1)).collect();
    l.extend(vm.dj.warm.gone.iter().map(|g| (g.2, g.3, u32::MAX, g.0, g.1)));
    l.extend(vm.dj.kept.slept().map(|(d, i, hot)| (hot, 0, u32::MAX, d as u16, i)));
    l.sort_by_key(|x| (std::cmp::Reverse((x.0, x.1)), x.2));
    let mut seen = std::collections::HashSet::new();
    l.retain(|x| seen.insert((x.3, x.4)));
    let sums: Vec<(u32, bool)> = vm.dexes.iter().map(|d| (sum(d), d.loader == 0)).collect();
    let w = &mut vm.dj.warm;
    let mut now = Vec::with_capacity(l.len());
    for x in &l { if let Some(slot) = w.slot(sums[x.3 as usize].0) { now.push(Known { slot, flags: x.0 as u8 * HOT, idx: x.4 }); } }
    // a start in which nobody touched anything says nothing about what is not needed, and neither do the first seconds
    let touched = vm.ext.fw.pulse.hand != 0 && at > w.first + EARLY;
    let boot: Vec<Known> = now.iter().filter(|k| sums.iter().any(|s| s.1 && s.0 == w.sums[k.slot as usize])).copied().collect();
    let (all, old) = (w.sums.clone(), if w.state == 1 { &w.known[..] } else { &[] });
    let (own, light) = (merge(now, old, touched, MOST_KNOWN), !w.heavy);
    // the platform: together with what other apps had of it, whose numbers for the files may be others
    let (osums, okeep, _) = vm.host.vault("warm", None).and_then(|b| read(&b)).unwrap_or_default();
    let here: Vec<Option<usize>> = osums.iter().map(|s| if sums.iter().any(|x| x.1 && x.0 == *s) { all.iter().position(|a| a == s) } else { None }).collect();
    let okeep: Vec<Known> = okeep.iter().filter_map(|k| here[k.slot as usize].map(|s| Known { slot: s as u8, ..*k })).collect();
    let boot = merge(boot, &okeep, false, MOST_BOOT);
    let name = vm.dj.warm.name.clone();
    if !name.is_empty() {
        // the numbers of the files stay the same as long as the app is open, new ones come behind them
        let is = vm.host.vault(&name, None).and_then(|b| read(&b));
        if is.map_or(true, |(s, k, l)| l != light || !all.starts_with(&s) || differs(&k, &own)) { vm.host.vault(&name, Some(&bytes(&all, &own, light))); vm.dj.warm.writes += 1; }
    }
    if differs(&okeep, &boot) { vm.host.vault("warm", Some(&bytes(&all, &boot, false))); vm.dj.warm.writes += 1; }
    vm.dj.warm.fresh = 0;
}

// ---- a profile that the app brings ----
/// This app was never open before: what the platform needed in others, and what the app says about itself
fn brought(vm: &mut Vm) -> bool {
    vm.dj.warm.state = 4;
    let mut l = vec![];
    if let Some(p) = app(vm).map(|p| p.to_string()) {
        if let Some(z) = crate::zip::Zip::open(vm, &p) {
            let prof = z.read("assets/dexopt/baseline.prof").and_then(|b| profile(&b));
            for f in prof.iter().flatten() {
                // the checksum of a file in an APK is that of the archive
                let d = vm.dexes.iter().find(|d| d.loader != 0 && d.n_methods == f.methods && d.name.strip_prefix(&p).and_then(|n| n.strip_prefix('!')).map_or(false, |n| z.entry(n).map_or(false, |e| e.crc == f.sum) || sum(d) == f.sum));
                if let Some(d) = d { let s = sum(d); if let Some(slot) = vm.dj.warm.slot(s) { l.extend(f.hot.iter().map(|(i, late)| (!late, Known { slot, flags: 0, idx: *i }))); } }
            }
        }
    }
    // what is needed after the start first
    l.sort_by_key(|x| x.0);
    l.truncate(MOST_BROUGHT);
    let (sums, boot, _) = vm.host.vault("warm", None).and_then(|b| read(&b)).unwrap_or_default();
    let mut k: Vec<Known> = vec![];
    for b in boot { if let Some(slot) = vm.dj.warm.slot(sums[b.slot as usize]) { k.push(Known { slot, ..b }); } }
    k.extend(l.into_iter().map(|x| x.1));
    if !k.is_empty() { (vm.dj.warm.known, vm.dj.warm.state) = (k, 3); }
    true
}
/// What a profile says about one DEX file: its checksum, how many methods it has, and the hot ones: are they needed after the start?
#[derive(Debug, PartialEq)]
struct Brought { sum: u32, methods: u32, hot: Vec<(u16, bool)> }
/// Baseline Profiles of Android, version 010: for each file first a line about it, then its hot methods, each with the classes that were seen at its calls,
/// the classes to load, and two bits for each method: needed for the start, and after it.
fn profile(b: &[u8]) -> Option<Vec<Brought>> {
    struct R<'a>(&'a [u8]);
    impl<'a> R<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> { if n > self.0.len() { return None; } let (a, b) = self.0.split_at(n); self.0 = b; Some(a) }
        fn u8(&mut self) -> Option<usize> { Some(self.take(1)?[0] as usize) }
        fn u16(&mut self) -> Option<usize> { Some(u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize) }
        fn u32(&mut self) -> Option<usize> { Some(u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize) }
    }
    let mut r = R(b);
    if r.take(8)? != b"pro\x00010\x00" { return None; }
    let (n, size, packed) = (r.u8()?, r.u32()?, r.u32()?);
    if size > 16 << 20 { return None; }
    let body = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(r.take(packed)?, size).ok()?;
    let mut r = R(&body);
    let mut heads = vec![];
    for _ in 0..n { let (name, classes, hot, sum, methods) = (r.u16()?, r.u16()?, r.u32()?, r.u32()?, r.u32()?); r.take(name)?; heads.push((classes, hot, sum as u32, methods)); }
    let mut out = vec![];
    for (classes, hot, sum, methods) in heads {
        let mut h = R(r.take(hot)?);
        let (mut l, mut i) = (vec![], 0);
        while !h.0.is_empty() {
            i += h.u16()?;
            for _ in 0..h.u16()? {
                h.u16()?;
                // 6: classes that are not known, 7: too many
                let k = h.u8()?;
                if k < 6 { for _ in 0..k { h.u8()?; let c = h.u8()?; h.take(c * 2)?; } }
            }
            if i >= methods { return None; }
            l.push(i as u16);
        }
        r.take(classes * 2)?;
        let bits = r.take((methods * 2 + 7) / 8)?;
        let late = |i: usize| { let k = i + methods; bits[k / 8] >> (k % 8) & 1 != 0 };
        out.push(Brought { sum, methods: methods as u32, hot: l.into_iter().map(|i| (i, late(i as usize))).collect() });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A profile of two files, as the build tools of Android write them
    fn made() -> Vec<u8> {
        let mut b = vec![];
        let hot: [&[u8]; 2] = [&[
            /* method 3, seen: at 7 two classes of file 0; at 9 too many; at 12 unknown */ 3, 0, 3, 0, 7, 0, 1, 0, 2, 5, 0, 6, 0, 9, 0, 7, 12, 0, 6,
            /* 3 + 7 */ 7, 0, 0, 0, /* 10 + 290 */ 0x22, 1, 0, 0], &[0, 0, 0, 0]];
        let heads: [(&[u8], u16, u32, u32); 2] = [(b"classes.dex", 2, 0x1234_5678, 301), (b"classes2.dex", 0, 0x9abc_def0, 5)];
        for (k, (n, c, s, m)) in heads.iter().enumerate() { b.extend((n.len() as u16).to_le_bytes()); b.extend(c.to_le_bytes()); b.extend((hot[k].len() as u32).to_le_bytes()); b.extend(s.to_le_bytes()); b.extend(m.to_le_bytes()); b.extend(*n); }
        for (k, (_, c, _, m)) in heads.iter().enumerate() {
            b.extend(hot[k]);
            for i in 0..*c { b.extend((i + 1).to_le_bytes()); }
            let mut bits = vec![0u8; (*m as usize * 2 + 7) / 8];
            // 3 for the start, 10 and 300 after it; in the other file 0 for both
            for i in if k == 0 { vec![3, 301 + 10, 301 + 300] } else { vec![0, 5] } { bits[i / 8] |= 1 << (i % 8); }
            b.extend(bits);
        }
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&b, 6);
        let mut o = b"pro\x00010\x00\x02".to_vec();
        o.extend((b.len() as u32).to_le_bytes());
        o.extend((z.len() as u32).to_le_bytes());
        o.extend(z);
        o
    }
    #[test]
    fn a_profile_is_read() {
        let b = made();
        assert_eq!(profile(&b).unwrap(), vec![Brought { sum: 0x1234_5678, methods: 301, hot: vec![(3, false), (10, true), (300, true)] }, Brought { sum: 0x9abc_def0, methods: 5, hot: vec![(0, true)] }]);
        // half of one, another version, and nonsense are none
        for n in 0..b.len() { assert!(profile(&b[..n]).is_none()); }
        let mut c = b.clone();
        c[6] = b'5';
        assert!(profile(&c).is_none());
        for i in 17..b.len() { let mut c = b.clone(); c[i] ^= 0x55; let _ = profile(&c); }
    }
    #[test]
    fn only_news_are_written() {
        let l: Vec<Known> = (0..160).map(|i| Known { slot: 0, flags: 0, idx: i }).collect();
        let with = |n: usize, flags| l.iter().enumerate().map(|(i, k)| Known { flags: if i < n { flags } else { 0 }, ..*k }).collect::<Vec<_>>();
        assert!(!differs(&l, &l) && !differs(&[], &[]) && differs(&[], &l[..1]) && differs(&l, &[]));
        // another order, and what is only noted while the app is open
        assert!(!differs(&l, &l.iter().rev().copied().collect::<Vec<_>>()) && !differs(&l, &with(160, DONE)));
        assert!(!differs(&l, &with(20, HOT)) && differs(&l, &with(21, HOT)) && differs(&l, &with(21, MISS)));
        assert!(!differs(&l[..140], &l) && differs(&l[..139], &l) && differs(&l, &l[..140]));
    }
    #[test]
    fn the_list_comes_back() {
        let k = |slot, flags, idx| Known { slot, flags, idx };
        let l = vec![k(1, HOT, 65535), k(0, 3 * MISS, 7), k(0, 0, 8)];
        assert_eq!(read(&bytes(&[5, 6], &l, true)).unwrap(), (vec![5, 6], l.clone(), true));
        assert!(read(b"mgp1").is_none() && read(b"").is_none() && read(&bytes(&[5, 6], &l, false)[..17]).is_none());
        // used now, one start more without it, forgotten
        let m = merge(vec![k(0, 0, 8)], &[k(1, HOT, 9), k(0, PATIENCE * MISS, 7), k(0, MISS, 8)], true, 10);
        assert_eq!(m, vec![k(0, 0, 8), k(1, HOT | MISS, 9)]);
        // too early for that
        let m = merge(vec![k(0, 0, 8), k(1, 0, 9)], &[k(1, HOT, 9), k(0, MISS, 7), k(0, MISS, 8)], false, 10);
        assert_eq!(m, vec![k(0, 0, 8), k(1, HOT, 9), k(0, MISS, 7)]);
    }
}
