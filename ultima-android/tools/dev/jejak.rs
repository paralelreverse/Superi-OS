// What policies of packing would do with the pages that an app used: `rustc --edition 2021 -O jejak.rs && ./jejak <file>`. The file comes from the
// script commands `jejak` (begin) and `jejak <file>` (end) of a build with the feature "trace", see `trail` in host/src/cold.rs.
use std::collections::HashMap; use std::convert::TryInto;
#[derive(Clone, Copy)] struct Use { p: u32, w: bool, gc: bool }
struct Trace { ms: Vec<u64>, uses: Vec<Vec<Use>>, size: Vec<u32>, range: Vec<u8>, ids: Vec<u32> }
fn load(f: &str) -> Trace {
    let d = std::fs::read(f).unwrap(); let w: Vec<u64> = d.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
    let n = w[0] as usize; let (mut num, mut size, mut range, mut ids) = (HashMap::new(), vec![], vec![], vec![]);
    let mut add = |i: u32, l: u32| -> u32 { *num.entry(i).or_insert_with(|| { size.push(l); range.push((i >> 18) as u8); ids.push(i); size.len() as u32 - 1 }) };
    for x in &w[1..=n] { add(*x as u32 & 0x3fff_ffff, (*x >> 32) as u32); }
    let (mut ms, mut uses): (Vec<u64>, Vec<Vec<Use>>) = (vec![], vec![]);
    let mut cur: HashMap<u32, (bool, bool)> = HashMap::new();
    let mut flush = |m: Option<u64>, cur: &mut HashMap<u32, (bool, bool)>| if let Some(m) = m { let mut l: Vec<Use> = cur.drain().map(|(p, (w, gc))| Use { p, w, gc }).collect(); l.sort_by_key(|u| u.p); ms.push(m); uses.push(l); };
    let mut at = None;
    for x in &w[1 + n..] { let m = *x >> 32; if at != Some(m) { flush(at, &mut cur); at = Some(m); } let p = add(*x as u32 & 0x3fff_ffff, 1300); let e = cur.entry(p).or_insert((false, true)); e.0 |= x >> 30 & 1 != 0; e.1 &= x >> 31 & 1 != 0; }
    flush(at, &mut cur);
    Trace { ms, uses, size, range, ids }
}
// what things cost, in microseconds
const FAULT: f64 = 4.0; const UNPACK: f64 = 6.0; const PACK: f64 = 22.0; const LOCKC: f64 = 0.7; const DROP: f64 = 0.8;
#[derive(Clone, Copy, PartialEq)] enum St { Open, Lent, Locked, Packed }
#[derive(Clone, Copy)] struct P { st: St, last: f32, /* locked or packed since */ at: f32, /* how long it may rest until it is locked */ keep: f32, gap: f32, dirty: bool, hard: bool }
#[derive(Clone, Copy, Debug)] enum Pol { /* everything unused for so long goes */ Window(f32), /* those that came back after a long time get a short stay; the more often they come the longer */ Trial { short: f32, long: f32, lock: f32 }, /* like now: rounds of so many ms, heat */ Clock { round: f32 } }
struct Out { open: [f64; 5], lent: f64, locked: f64, store: f64, faults: f64, unpacks: f64, packs: f64, cpu: f64, worst: f64 }
fn run(t: &Trace, pol: Pol, nogc: bool) -> Out {
    let n = t.size.len(); let mut s = vec![P { st: St::Open, last: -1.0, at: 0.0, keep: 1.0, gap: 9.0, dirty: true, hard: false }; n];
    for (i, x) in s.iter_mut().enumerate() { x.hard = t.size[i] > 2944; }
    let mut o = Out { open: [0.0; 5], lent: 0.0, locked: 0.0, store: 0.0, faults: 0.0, unpacks: 0.0, packs: 0.0, cpu: 0.0, worst: 0.0 };
    let t0 = t.ms[0] as f32 / 1000.0; let mut heat = vec![3i32; n]; let mut acc = 0f32; let (mut h1, mut h2) = (0usize, n / 2);
    let mut from = 0; while from < t.ms.len() && t.ms[from] < 9000 { from += 1; }
    let mut secs = 0.0;
    for k in 0..t.ms.len() {
        let now = t.ms[k] as f32 / 1000.0 - t0; let dt = if k + 1 < t.ms.len() { (t.ms[k + 1] - t.ms[k]) as f64 / 1000.0 } else { 0.05 }; let count = k >= from;
        let mut cost = 0.0;
        for u in &t.uses[k] {
            if nogc && u.gc { continue; }
            let p = &mut s[u.p as usize]; let gone = now - p.last;
            match p.st {
                St::Open => {}
                St::Lent => { if u.w { p.st = St::Open; p.dirty = true; cost += FAULT; if count { o.faults += 1.0; } } }
                St::Locked => { cost += FAULT; if count { o.faults += 1.0; } p.st = St::Open; if let Pol::Trial { short, long, .. } = pol { p.keep = if gone < long { (p.keep * 2.0).min(long) } else { short }; } heat[u.p as usize] = (heat[u.p as usize] + 3).min(7); }
                St::Packed => {
                    cost += FAULT + UNPACK; if count { o.faults += 1.0; o.unpacks += 1.0; }
                    p.st = if u.w { St::Open } else { St::Lent }; if u.w { p.dirty = true; }
                    if let Pol::Trial { short, long, .. } = pol { p.keep = if gone < long { (p.keep * 2.0).min(long) } else { short }; }
                    heat[u.p as usize] = if u.w { 4 } else { 3 };
                }
            }
            if u.w { p.dirty = true; } p.gap = gone; p.last = now;
        }
        // the policy
        match pol {
            Pol::Window(w) => for i in 0..n { let p = &mut s[i]; if p.hard { continue; } match p.st {
                St::Open if now - p.last > w * 0.5 => { p.st = St::Locked; p.at = now; cost += LOCKC; }
                St::Lent if now - p.last > w * 0.5 => { p.st = St::Packed; cost += DROP; }
                St::Locked if now - p.last > w => { p.st = St::Packed; if p.dirty { cost += PACK; if count { o.packs += 1.0; } p.dirty = false; } else { cost += PACK; } }
                _ => {} } },
            Pol::Trial { lock, .. } => for i in 0..n { let p = &mut s[i]; if p.hard { continue; } match p.st {
                St::Open if now - p.last > p.keep => { p.st = St::Locked; p.at = now; cost += LOCKC; }
                St::Lent if now - p.last > p.keep => { p.st = St::Packed; cost += DROP; }
                St::Locked if now - p.at > lock.max(p.keep) => { p.st = St::Packed; cost += PACK; if count { o.packs += 1.0; } p.dirty = false; }
                _ => {} } },
            Pol::Clock { round } => { acc += n as f32 * dt as f32 * 1000.0 / round; let m = acc as usize; acc -= m as f32;
                for _ in 0..m.min(n) { h1 = (h1 + 1) % n; h2 = (h2 + 1) % n;
                    { let p = &mut s[h2]; if p.st == St::Locked && !p.hard { p.st = St::Packed; cost += PACK; if count { o.packs += 1.0; } p.dirty = false; } }
                    { let used = s[h1].last; let p = &mut s[h1]; let _ = used; match p.st { St::Open => { if heat[h1] > 0 { heat[h1] -= 1; } else if !p.hard { p.st = St::Locked; cost += LOCKC; } } St::Lent => { p.st = St::Packed; cost += DROP; } _ => {} } } } }
        }
        if count { secs += dt; o.cpu += cost; o.worst = o.worst.max(cost / dt);
            for i in 0..n { let p = &s[i]; match p.st { St::Open => o.open[t.range[i] as usize] += dt, St::Lent => { o.lent += dt; o.store += dt * (t.size[i] + 4) as f64; } St::Locked => o.locked += dt, St::Packed => o.store += dt * if t.size[i] == 0 { 0.0 } else { (t.size[i] + 36) as f64 } } } }
    }
    for x in o.open.iter_mut().chain([&mut o.lent, &mut o.locked]) { *x = *x / secs * 4096.0 / 1048576.0; } o.store = o.store / secs / 1048576.0; for x in [&mut o.faults, &mut o.unpacks, &mut o.packs] { *x /= secs; } o.cpu = o.cpu / secs / 10000.0; o.worst /= 10000.0;
    o
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let t = load(&a[1]);
    let ids = t.ids.len(); let mut by = [0usize; 5]; for r in &t.range { by[*r as usize] += 1; }
    println!("{ids} pages (program, java, guest, big: {:?} MiB), {} moments", by.map(|x| x / 256), t.ms.len());
    // how much is used within a time, and what of it is written
    for w in [0.05f64, 0.1, 0.2, 0.5, 1.0, 2.0, 4.0, 8.0] { let mut sum = [0f64; 5]; let (mut wr, mut c) = (0f64, 0f64); let mut k = 0; while k < t.ms.len() { let e = t.ms[k] + (w * 1000.0) as u64; if e > *t.ms.last().unwrap() + 60 { break; } let mut m: HashMap<u32, bool> = HashMap::new(); let mut j = k; while j < t.ms.len() && t.ms[j] < e { for u in &t.uses[j] { *m.entry(u.p).or_default() |= u.w; } j += 1; } for (p, w) in &m { sum[t.range[*p as usize] as usize] += 1.0; if *w { wr += 1.0; } } c += 1.0; k = j.max(k + 1); } println!("within {w:5.2} s: {:6.1} MB (program {:.1}, java {:.1}, guest {:.1}, big {:.1}), written {:.1}", sum.iter().sum::<f64>() / c / 256.0, sum[0] / c / 256.0, sum[1] / c / 256.0, sum[2] / c / 256.0, sum[3] / c / 256.0, wr / c / 256.0); }
    // how long until a page is used again
    let mut last = vec![f64::NAN; t.size.len()]; let mut gaps: Vec<(f64, bool)> = vec![]; for k in 0..t.ms.len() { let now = t.ms[k] as f64 / 1000.0; for u in &t.uses[k] { let l = last[u.p as usize]; if !l.is_nan() { gaps.push((now - l, u.gc)); } last[u.p as usize] = now; } }
    let secs = (t.ms.last().unwrap() - t.ms[0]) as f64 / 1000.0; for g in [0.07, 0.15, 0.3, 0.6, 1.2, 2.5, 5.0, 10.0] { let c = gaps.iter().filter(|x| x.0 > g).count(); let gc = gaps.iter().filter(|x| x.0 > g && x.1).count(); println!("used again after more than {g:5.2} s: {:7.0} pages a second, {:.0} of them by the collector", c as f64 / secs, gc as f64 / secs); }
    let mut show = |name: String, p: Pol, nogc: bool| { let o = run(&t, p, nogc); println!("{name:44} total {:6.1} MB: open {:5.1} (program {:4.1} java {:4.1} guest {:3.1} big {:4.1}) lent {:4.1} locked {:4.1} store {:4.1} | a second: faults {:5.0} unpacked {:5.0} packed {:5.0} | cpu {:4.1}% worst {:4.0}%", o.open.iter().sum::<f64>() + o.lent + o.locked + o.store, o.open.iter().sum::<f64>(), o.open[0], o.open[1], o.open[2], o.open[3], o.lent, o.locked, o.store, o.faults, o.unpacks, o.packs, o.cpu, o.worst); };
    for r in [125.0, 250.0, 500.0, 1000.0, 2000.0] { show(format!("clock, round {r} ms"), Pol::Clock { round: r }, false); }
    for w in [0.25, 0.5, 1.0, 2.0, 4.0] { show(format!("window {w} s"), Pol::Window(w), false); }
    for w in [0.5, 1.0, 2.0] { show(format!("window {w} s, no collector"), Pol::Window(w), true); }
    for (s, l, k) in [(0.1, 2.0, 0.5), (0.1, 4.0, 0.5), (0.1, 4.0, 1.0), (0.1, 8.0, 1.0), (0.25, 4.0, 1.0), (0.25, 8.0, 2.0), (0.1, 4.0, 0.25), (0.1, 2.0, 0.25), (0.05, 2.0, 0.25)] { show(format!("trial {s} s up to {l} s, locked {k} s"), Pol::Trial { short: s, long: l, lock: k }, false); }
}
