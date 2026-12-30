//! What is used often in the tables about classes lies together.
//!
//! A big app loads fifty thousand classes and more, and goes on with a few thousand of them. Whose number follows the one loaded before it lies among those
//! that nobody needs any more, and then all pages of the tables are in use for a tenth of what is on them. So it is written down which classes an app goes
//! on using, `places-<app>`, and which of the platform apps do, `places`, both in data/system, where no app sees them. At the next start those get their
//! numbers, and with them the places of their methods, fields and static fields, from runs of their own (`Arena` in class.rs), whenever they are loaded.
//! The platform has classes with a thousand methods of which an app needs thirty: a method has a record only once it is asked for, and those that were used
//! often lie together.
//! It changes nothing else: no class is loaded for this, and none is looked for.
//!
//! Who is used? The interpreter asks for a class, a method or a static field by its number in the DEX file, and the answers of late are in one small table
//! (answers.rs). It is emptied every few seconds: whoever is used after that is asked for once more, and that is written down. The same goes for what virtual
//! methods are for a class (`imt`), and what a class is (`isa_cache`). After some looks that is enough for one start.
use crate::class::*;
use crate::dex::{rd32, Dex};
use crate::vm::*;

/// After the first picture: so long everything is needed for the first time, and that says nothing
const START: u64 = 6_000_000_000;
/// Then one look after the other: at least so long, and with so much work in it
const LOOK: u64 = 4_000_000_000;
const WORK: u64 = 100_000;
/// Who was there in two of them stays. So many looks have to be over before something is written, and before somebody who was not there counts as missing
const FEW: u32 = 3;
const MANY: u32 = 8;
/// The last look
const LAST: u32 = 18;
/// So many starts may do without a class before it is forgotten
const PATIENCE: u8 = 5;
/// At most so many are written down, classes and methods, for an app and for the platform
const MOST: [usize; 2] = [12000, 24000];
const MOST_BOOT: [usize; 2] = [2500, 6000];
/// The file is written again if one of so many is news.
const PART: usize = 8;
const MAGIC: &[u8; 4] = b"mgt2";

/// Classes (0) or methods (1) of one DEX file, which is known by its checksum: their numbers in it, and how many starts in a row did without them
#[derive(Clone, Debug, PartialEq)]
struct Part { sum: u32, kind: u8, l: Vec<(u16, u8)> }
/// A bit for each class or method: used in this look, in one so far, in two
#[derive(Default)]
struct Seen { now: Vec<u64>, once: Vec<u64>, twice: Vec<u64> }
impl Seen {
    /// A look is over.
    fn turn(&mut self) {
        for w in 0..self.now.len() {
            if self.now[w] == 0 { continue; }
            let x = std::mem::take(&mut self.now[w]);
            if w >= self.once.len() { self.once.resize(w + 1, 0); }
            if w >= self.twice.len() { self.twice.resize(w + 1, 0); }
            self.twice[w] |= self.once[w] & x;
            self.once[w] |= x;
        }
    }
    fn all(l: &[u64]) -> impl Iterator<Item = u32> + '_ { l.iter().enumerate().flat_map(|(w, x)| (0..64).filter(move |b| x >> b & 1 != 0).map(move |b| w as u32 * 64 + b)) }
}
pub struct Near {
    /// Does somebody look? Classes, methods
    pub on: bool, seen: [Seen; 2],
    /// when this look began, and how much was done before; how many are over; after how many the next writing is due; writings so far
    from: u64, had: u64, looks: u32, due: u32, writes: u32,
    /// the app; is its list read? what the files say
    name: String, boot: Vec<Part>, own: Vec<Part>,
}
fn sum(d: &Dex) -> u32 { rd32(d.data, 8) }
fn set(l: &mut Vec<u64>, c: u32) { let w = c as usize >> 6; if w >= l.len() { l.resize(w + 16, 0); } l[w] |= 1 << (c & 63); }
fn has(l: &[u64], c: u32) -> bool { l.get(c as usize >> 6).map_or(false, |w| w >> (c & 63) & 1 != 0) }

impl Near {
    pub fn new() -> Near { Near { on: false, seen: Default::default(), from: 0, had: 0, looks: 0, due: 0, writes: 0, name: String::new(), boot: vec![], own: vec![] } }
    pub fn report(&self) -> String { let n = |l: &[Part]| [0, 1].map(|k| l.iter().filter(|p| p.kind == k).map(|p| p.l.len()).sum::<usize>()); format!("used often before (classes, methods): {:?} of the platform, {:?} of the app; now {:?} in {} looks, written {} times", n(&self.boot), n(&self.own), [0, 1].map(|k| Seen::all(&self.seen[k].twice).count()), self.looks, self.writes) }
}
impl Vm {
    /// These are used: a class, and a method and its class, unless it is NONE
    #[inline(always)]
    pub fn mark(&mut self, c: ClassId, m: MethodId) {
        if !self.near.on { return; }
        if m != NONE { set(&mut self.near.seen[1].now, m); let c = self.mth(m).class; set(&mut self.near.seen[0].now, c); }
        if c != NONE { set(&mut self.near.seen[0].now, c); }
    }
}

/// The files of the platform are there, and no class yet.
pub fn boot(vm: &mut Vm) {
    vm.near.boot = vm.host.vault("places", None).and_then(|b| read(&b)).unwrap_or_default();
    for d in vm.dexes.iter_mut() { apply(&vm.near.boot, d); }
}
/// These files have come. The first ones say which app it is.
pub fn came(vm: &mut Vm, files: &[u32]) {
    if vm.near.name.is_empty() {
        let Some(p) = files.first().map(|d| vm.dexes[*d as usize].name.clone()) else { return };
        vm.near.name = format!("places-{:08x}", crate::dex::hash_bytes(p.split('!').next().unwrap().as_bytes()));
        vm.near.own = vm.host.vault(&vm.near.name, None).and_then(|b| read(&b)).unwrap_or_default();
    }
    for d in files { apply(&vm.near.own, &mut vm.dexes[*d as usize]); }
}
fn apply(l: &[Part], d: &mut Dex) {
    let s = sum(d);
    // for tests: any one of so many was used often
    #[cfg(feature = "trace")]
    if let Some(n) = std::env::var("TINYDROID_NEAR").ok().and_then(|n| n.parse::<u32>().ok()).filter(|n| *n > 0) {
        for (kind, many) in [d.n_classes, d.n_methods].into_iter().enumerate() {
            let mut b = vec![0u64; (many as usize + 63) / 64];
            for i in 0..many { if (i ^ s ^ kind as u32).wrapping_mul(0x9e37_79b1).rotate_left(9) % n == 0 { b[i as usize >> 6] |= 1 << (i & 63); } }
            d.near[kind] = b.into();
        }
        return;
    }
    for p in l.iter().filter(|p| p.sum == s) {
        let n = if p.kind == 0 { d.n_classes } else { d.n_methods };
        let mut b = vec![0u64; (n as usize + 63) / 64];
        for (i, _) in &p.l { if (*i as u32) < n { b[*i as usize >> 6] |= 1 << (i & 63); } }
        d.near[p.kind as usize & 1] = b.into();
    }
}

/// A pause: is a look over?
pub fn step(vm: &mut Vm, now: u64) {
    if vm.ext.fw.screen.seq == 0 { return; }
    let done = vm.insns;
    let n = &mut vm.near;
    if n.from == 0 { n.from = now; return; }
    if !n.on && n.looks == 0 {
        if now < n.from + START { return; }
        (n.on, n.due) = (true, FEW);
        vm.answers.wide();
    } else {
        if now < n.from + LOOK || done - n.had < WORK { return; }
        if n.on { n.looks += 1; for s in &mut n.seen { s.turn(); } }
    }
    (n.from, n.had) = (now, done);
    // this goes on as long as the app does, so that what is not needed any more is forgotten
    vm.answers.turn();
    let n = &mut vm.near;
    if !n.on { return; }
    if n.looks >= n.due { n.due = (n.looks * 5 / 2).min(LAST); write(vm); }
    let n = &mut vm.near;
    if n.looks >= LAST { (n.on, n.seen) = (false, Default::default()); return; }
    vm.imt.fill((NONE, NONE, NONE));
}
fn write(vm: &mut Vm) {
    // code that was translated asks nobody
    #[cfg(target_arch = "x86_64")]
    for m in crate::dj::at_work(vm) { let c = vm.mth(m).class; for (s, i) in vm.near.seen.iter_mut().zip([c, m]) { let l = if has(&s.once, i) { &mut s.twice } else { &mut s.once }; set(l, i); } }
    let missing = vm.ext.fw.pulse.hand != 0 && vm.near.looks >= MANY;
    let mut l: [Vec<Part>; 2] = Default::default();
    for kind in 0..2 {
        let s = &vm.near.seen[kind];
        for i in Seen::all(&s.once) {
            let (dex, at) = if kind == 0 { let k = vm.cls(i); (k.dex(), k.def()) } else { let m = vm.mth(i); (if vm.cls(m.class).dex() == NONE { NONE } else { m.dex as u32 }, m.didx as u32) };
            if dex == NONE || at > 0xffff { continue; }
            let d = vm.dex(dex);
            // once is enough for those who were used often before
            if !has(&s.twice, i) && !d.near(kind, at) { continue; }
            let (l, s) = (&mut l[(d.loader != 0) as usize], sum(d));
            let k = l.iter().position(|p| p.sum == s && p.kind == kind as u8).unwrap_or_else(|| { l.push(Part { sum: s, kind: kind as u8, l: vec![] }); l.len() - 1 });
            l[k].l.push((at as u16, 0));
        }
    }
    let [boot, own] = l;
    // the platform: together with what other apps had of it
    let old = vm.host.vault("places", None).and_then(|b| read(&b)).unwrap_or_default();
    keep(vm, "places", merge(boot, &old, false, MOST_BOOT), &old);
    if !vm.near.name.is_empty() {
        let name = vm.near.name.clone();
        // from the list of the start: how many starts did without a class is counted once in each
        let is = vm.host.vault(&name, None).and_then(|b| read(&b)).unwrap_or_default();
        keep(vm, &name, merge(own, &vm.near.own, missing, MOST), &is);
    }
}
fn keep(vm: &mut Vm, name: &str, new: Vec<Part>, is: &[Part]) { if differs(is, &new) { vm.host.vault(name, Some(&bytes(&new))); vm.near.writes += 1; } }
/// `now`: who was used in this start. If that `count`s, those of `old` that were not are one start further away from it. The most recent ones first, up to `most`
fn merge(now: Vec<Part>, old: &[Part], count: bool, most: [usize; 2]) -> Vec<Part> {
    let mut v = now;
    for o in old {
        let i = v.iter().position(|p| p.sum == o.sum && p.kind == o.kind).unwrap_or_else(|| { v.push(Part { l: vec![], ..*o }); v.len() - 1 });
        let have: std::collections::HashSet<u16> = v[i].l.iter().map(|x| x.0).collect();
        v[i].l.extend(o.l.iter().filter(|x| !have.contains(&x.0)).map(|x| (x.0, x.1 + count as u8)).filter(|x| x.1 <= PATIENCE));
    }
    for (kind, most) in most.into_iter().enumerate() {
        let of = |p: &&mut Part| p.kind == kind as u8;
        let mut age = PATIENCE;
        while v.iter().filter(|p| p.kind == kind as u8).map(|p| p.l.len()).sum::<usize>() > most && age > 0 { for p in v.iter_mut().filter(of) { p.l.retain(|x| x.1 < age); } age -= 1; }
        let mut left = most;
        for p in v.iter_mut().filter(of) { p.l.truncate(left); left -= p.l.len(); p.l.sort_unstable(); }
    }
    v.retain(|p| !p.l.is_empty());
    v
}
/// Does `new` say something else than what is in the file, for so many classes that it is worth writing?
fn differs(old: &[Part], new: &[Part]) -> bool {
    let all = |l: &[Part]| l.iter().flat_map(|p| p.l.iter().map(|x| (p.sum, p.kind, *x))).collect::<std::collections::HashSet<_>>();
    let (o, n) = (all(old), all(new));
    n.difference(&o).count().max(o.len().saturating_sub(n.len())) * PART > n.len()
}
fn bytes(l: &[Part]) -> Vec<u8> {
    let mut b = MAGIC.to_vec();
    for p in l {
        b.extend(p.sum.to_le_bytes());
        b.extend((p.l.len() as u32 | (p.kind as u32) << 24).to_le_bytes());
        for (i, a) in &p.l { b.extend([*i as u8, (*i >> 8) as u8, *a]); }
    }
    b
}
fn read(b: &[u8]) -> Option<Vec<Part>> {
    let mut b = b.strip_prefix(MAGIC)?;
    let mut l = vec![];
    while !b.is_empty() {
        if b.len() < 8 { return None; }
        let (sum, kind, n) = (rd32(b, 0), b[7], rd32(b, 4) as usize & 0xff_ffff);
        b = &b[8..];
        if kind > 1 || n > 1 << 16 || b.len() < n * 3 { return None; }
        l.push(Part { sum, kind, l: b[..n * 3].chunks(3).map(|c| (u16::from_le_bytes([c[0], c[1]]), c[2])).collect() });
        b = &b[n * 3..];
    }
    Some(l)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn part(sum: u32, l: &[(u16, u8)]) -> Part { Part { sum, kind: 0, l: l.to_vec() } }
    #[test]
    fn the_list_comes_back() {
        let l = vec![part(5, &[(1, 0), (65535, 3)]), Part { kind: 1, ..part(5, &[(0, 1)]) }];
        let b = bytes(&l);
        assert_eq!(read(&b).unwrap(), l);
        assert_eq!(read(MAGIC).unwrap(), vec![]);
        // half of one is none, unless it ends where a file does
        for n in 0..b.len() { assert!(read(&b[..n]).map_or(true, |x| x == l[..x.len()])); }
        assert!(read(&b[..b.len() - 1]).is_none() && read(b"mgp1").is_none() && read(b"").is_none());
    }
    #[test]
    fn who_is_not_used_is_forgotten() {
        let old = [part(5, &[(1, 0), (2, 1), (3, PATIENCE)]), part(7, &[(9, 0)])];
        let now = || vec![part(5, &[(2, 0), (4, 0)])];
        assert_eq!(merge(now(), &old, true, [100, 0]), vec![part(5, &[(1, 1), (2, 0), (4, 0)]), part(7, &[(9, 1)])]);
        // too early to say
        assert_eq!(merge(now(), &old, false, [100, 0]), vec![part(5, &[(1, 0), (2, 0), (3, PATIENCE), (4, 0)]), part(7, &[(9, 0)])]);
        // no room for all: those that were needed last stay
        assert_eq!(merge(now(), &old, true, [2, 0]), vec![part(5, &[(2, 0), (4, 0)])]);
        assert_eq!(merge(now(), &old, false, [1, 0]), vec![part(5, &[(2, 0)])]);
    }
    #[test]
    fn only_news_are_written() {
        let l = |n: u16, age| vec![part(1, &(0..n).map(|i| (i, age)).collect::<Vec<_>>())];
        assert!(!differs(&l(80, 0), &l(80, 0)) && !differs(&[], &[]) && differs(&[], &l(1, 0)) && differs(&l(1, 0), &[]));
        assert!(!differs(&l(72, 0), &l(80, 0)) && differs(&l(69, 0), &l(80, 0)) && differs(&l(80, 0), &l(80, 1)) && differs(&l(100, 0), &l(80, 0)));
    }
}
