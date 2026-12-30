// Which 256 combinations core/src/pack/bytes.rs has a byte for, and what that is worth. The pages come from the script command `salin <folder>`: <kind>.bin and <kind>.idx.
//     rustc --edition 2021 -O tools/dev/kemas-bytes.rs -o target/kemas-bytes
//     target/kemas-bytes <folder>...                   for each kind of memory and each app: bytes, us to pack and us to open a page (also when the caches are full of other things):
//                                                      as small as mod.rs or heap.rs can make one page, and this way
//     target/kemas-bytes -s <folder>...                the combinations are chosen from every other app and measured with the rest: what they are worth for an app that they do not know
//     target/kemas-bytes -t core/src/pack/sets.rs <folder>...    chooses them from these apps and writes them down
// The dictionary of a Java heap is made from every fourth sixteen KB of it, and only the rest is measured. No app counts for more than six megabytes.
#[path = "../../core/src/pack/mod.rs"]
#[allow(dead_code)]
mod pack;
use pack::bytes::*;
use pack::{heap, PAGE, SLACK};
use std::collections::BTreeMap;
use std::time::Instant;
const KINDS: [&str; 5] = ["java", "program", "blok", "guest", "big"];
type Count = BTreeMap<[u8; 4], f64>;
fn room<T>() -> Box<T> { unsafe { Box::<T>::new_zeroed().assume_init() } }
/// Pages with SLACK behind them, and where they are in the heap; those of the Java heap are turned, and there is a dictionary
struct App { name: String, kind: usize, page: Vec<(Vec<u8>, u32)>, own: Option<Box<heap::Own>> }
unsafe impl Sync for App {}
fn app(f: &str, kind: usize) -> Option<App> {
    let (d, ix) = (std::fs::read(format!("{f}/{}.bin", KINDS[kind])).ok()?, std::fs::read(format!("{f}/{}.idx", KINDS[kind])).ok()?);
    let n = d.len() / PAGE;
    if n < 64 { return None; }
    let one = |j: usize| { let mut x = d[j * PAGE..(j + 1) * PAGE].to_vec(); x.resize(PAGE + SLACK, 0); let base = u32::from_le_bytes(ix[j * 4..j * 4 + 4].try_into().unwrap()) << 12; if kind == 0 { let y = x.clone(); unsafe { heap::turn(y.as_ptr(), x.as_mut_ptr(), base); } } (x, base) };
    let mut l: Vec<usize> = (0..n).collect();
    let mut own = None;
    if kind == 0 {
        let some: Vec<usize> = l.iter().copied().filter(|i| i / 4 % 4 == 0).collect();
        l.retain(|i| i / 4 % 4 != 0);
        let (mut g, mut o): (Box<heap::Gather>, Box<heap::Own>) = (room(), room());
        let k = some.len().min(heap::SOME);
        for j in 0..k { g.pages[j].copy_from_slice(&one(some[j * some.len() / k]).0[..PAGE]); }
        heap::gather(&mut g, k, &mut o);
        own = Some(o);
    }
    // photos go another way
    let page = l.iter().step_by(1 + l.len() / 1536).map(|j| one(*j)).filter(|p| p.0[..PAGE].iter().any(|b| *b != 0) && !photo(&p.0)).collect();
    Some(App { name: f.trim_end_matches('/').rsplit('/').next().unwrap().into(), kind, page, own })
}
fn photo(p: &[u8]) -> bool { unsafe { pack::picture(p.as_ptr()) == Some(true) } }
/// Other combinations that say this, too, and how many bytes less
fn ways(kind: usize, bits: usize, len: usize, mut f: impl FnMut(usize, usize, usize, usize)) {
    let mut one = |c: usize, less: usize| {
        if kind >= LAST { return f(kind, 0, c, less); }
        for b in bits..=if kind == ANY { 16 } else { 13 } { f(kind, b, c, less); }
        if kind != ANY { for b in bits + 3..=16 { f(ANY, b, c, less); } }
    };
    if len < 14 { for less in 0..=len.min(3) { one(len - less, less); } return; }
    let (r, x) = ((len - 14) / 3, (len - 14) % 3);
    for x in x..3 { one(14 + r * 3 + x, 0); }
    // (a rest by eight less; the shortest ones become 15 and 14)
    for less in 1..=3 { if r >= less { for x in x..3 { one(14 + (r - less) * 3 + x, less); } } else if x == 0 { one(14 + r - less, less); } }
}
/// 256 combinations that say all of this in few bits. It begins with everything that was seen and what could stand for it. Then those that would be missed least go, and
/// at the end others come back for them as long as that makes it less
fn choose(seen: &Count) -> [u32; 256] {
    const FAR: f64 = 1e18;
    let id = |l: usize, k: usize, b: usize, c: usize| ((l * 6 + k) * 17 + b) * LENS + c;
    let mut on = vec![false; id(LITS + 1, 0, 0, 0)];
    let must: Vec<usize> = [1, 2, 4, 8, 16].map(|l| id(l, NONE, 0, 0)).to_vec();
    for m in &must { on[*m] = true; }
    let seen: Vec<([usize; 4], f64)> = seen.iter().map(|(k, v)| (k.map(|x| x as usize), *v)).collect();
    for ([l, k, b, c], _) in &seen { if *k == NONE { on[id(*l, NONE, 0, 0)] = true; } else { ways(*k, *b, *c, |k, b, c, _| { on[id(*l, k, b, c)] = true; on[id(0, k, b, c)] = true; }); } }
    for l in 1..=LITS { on[id(l, NONE, 0, 0)] = true; }
    let all: Vec<usize> = (0..on.len()).filter(|i| on[*i]).collect();
    let (mut loss, mut gain) = (vec![0f64; on.len()], vec![0f64; on.len()]);
    let mut total = [FAR; 2];
    let mut undo: Option<Vec<bool>> = None;
    let mut step = 8;
    for turn in 0.. {
        let n = on.iter().filter(|x| **x).count();
        let last = n <= 256;
        loss.fill(0.0); gain.fill(0.0);
        // literals alone: how many bits, and the combination if one is enough
        let run: Vec<(f64, usize)> = (0..=LITS).map(|l| if l == 0 { (0.0, usize::MAX) } else if on[id(l, NONE, 0, 0)] { (8.0, id(l, NONE, 0, 0)) } else if (1..l).any(|a| on[id(a, NONE, 0, 0)] && on[id(l - a, NONE, 0, 0)]) { (16.0, usize::MAX) } else { (24.0, usize::MAX) }).collect();
        let mut sum = 0.0;
        for ([l, k, b, c], v) in &seen {
            // the best way and the second best, and what the best one needs
            let mut best = [(FAR, [usize::MAX; 2]); 2];
            let mut put = |cost: f64, a: usize, b: usize| if cost < best[0].0 { best = [(cost, [a, b]), best[0]]; } else if cost < best[1].0 { best[1] = (cost, [a, b]); };
            if *k == NONE { put(run[*l].0, run[*l].1, usize::MAX); put(if *l < 2 { FAR } else { 24.0 }, usize::MAX, usize::MAX); } else {
                let cost = |b: usize, c: usize, less: usize| (8 + b + span(c).1) as f64 + less as f64 * 8.0 + if less > 0 { 3.0 } else { 0.0 };
                ways(*k, *b, *c, |k, b, c, less| { let (one, two, x) = (id(*l, k, b, c), id(0, k, b, c), cost(b, c, less)); if on[one] { put(x, one, usize::MAX); } if *l > 0 && on[two] { put(x + run[*l].0, two, run[*l].1); } });
                put(run[*l].0 + (span(*c).0 * 8 + 6) as f64, usize::MAX, usize::MAX);
                if last { ways(*k, *b, *c, |k, b, c, less| { let (one, two, x) = (id(*l, k, b, c), id(0, k, b, c), cost(b, c, less)); if !on[one] && x < best[0].0 { gain[one] += v * (best[0].0 - x); } if *l > 0 && !on[two] && x + run[*l].0 < best[0].0 { gain[two] += v * (best[0].0 - x - run[*l].0); } }); }
            }
            if *k == NONE && !on[id(*l, NONE, 0, 0)] { gain[id(*l, NONE, 0, 0)] += v * (run[*l].0 - 8.0); }
            sum += v * best[0].0;
            for t in best[0].1 { if t != usize::MAX { loss[t] += v * (best[1].0.min(best[0].0 + 60.0) - best[0].0).max(0.01); } }
        }
        for m in &must { loss[*m] = FAR; }
        let mut l: Vec<usize> = all.iter().copied().filter(|i| on[*i]).collect();
        l.sort_by(|a, b| loss[*a].total_cmp(&loss[*b]));
        if !last {
            let gone = (n - 256).min(n / 40 + 1).max(l.iter().take(n - 256).filter(|i| loss[**i] == 0.0).count());
            for i in &l[..gone] { on[*i] = false; }
            continue;
        }
        if total[0] == FAR { total[0] = sum; }
        // that was no good: back, and fewer at a time
        if sum >= total[1] { on = undo.take().unwrap(); if step == 1 { step = 0; } else { step /= 2; total[1] = FAR; continue; } }
        if step == 0 || turn > 3000 {
            eprintln!("  {:.0} bits at first, {:.0} at last, {turn} turns", total[0], total[1].min(sum));
            let l: Vec<usize> = all.iter().copied().filter(|i| on[*i]).collect();
            let mut o: Vec<u32> = l.iter().map(|i| token(i / (6 * 17 * LENS), i / (17 * LENS) % 6, i / LENS % 17, i % LENS)).collect();
            o.resize(256, o[0]);
            return o.try_into().unwrap();
        }
        total[1] = sum;
        let mut g: Vec<usize> = all.iter().copied().filter(|i| !on[*i] && gain[*i] > 0.0).collect();
        g.sort_by(|a, b| gain[*b].total_cmp(&gain[*a]));
        undo = Some(on.clone());
        let mut some = false;
        for (a, b) in g.iter().zip(&l).take(step) { if gain[*a] > loss[*b] { on[*a] = true; on[*b] = false; some = true; } }
        if !some { step = 0; undo = Some(on.clone()); total[1] = sum + 1.0; }
    }
    unreachable!()
}
/// The sets for pages without a dictionary, and with one
fn learn(apps: &[&App]) -> [[u32; 256]; 2] {
    let mut sets = pack::SETS;
    for round in 0..4 {
        for (own, set) in sets.iter_mut().enumerate() {
            let f = Find::new(set);
            let some: Vec<&&App> = apps.iter().filter(|a| a.own.is_some() as usize == own).collect();
            if some.is_empty() { continue; }
            let c: Vec<Count> = std::thread::scope(|s| (0..4).map(|k| { let (f, some) = (&f, &some); s.spawn(move || {
                let (mut c, mut o) = (Count::new(), vec![0u8; PAGE * 3]);
                for (x, a) in some.iter().enumerate() { for (p, _) in a.page.iter().skip((k + 4 - x % 4) % 4).step_by(4) { unsafe { pack_with(f, a.own.as_deref(), p.as_ptr(), o.as_mut_ptr(), PAGE, &mut |a, b, d, e| *c.entry([a as u8, b as u8, d as u8, e as u8]).or_insert(0.0) += 1.0); } } }
                c
            }) }).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
            let mut all = Count::new();
            for c in c { for (k, v) in c { *all.entry(k).or_insert(0.0) += v; } }
            let (n, pages): (f64, usize) = (all.values().sum(), some.iter().map(|a| a.page.len()).sum());
            eprintln!("round {round}, set {own}: {:.0} sequences a page of {} kinds", n / pages as f64, all.len());
            *set = choose(&all);
        }
    }
    sets
}
/// Bytes, us to pack, us to open, us to open when 2 MB of other things were looked at since the last one
fn time(pages: &[(Vec<u8>, u32)], mut f: impl FnMut(&[u8], *mut u8) -> usize, mut g: impl FnMut(&[u8], u32, *mut u8)) -> [f64; 4] {
    let (mut o, mut b, mut out, n) = (vec![0u8; PAGE * 3], vec![0u8; PAGE + SLACK], vec![], pages.len() as f64);
    let t = Instant::now();
    for p in pages { let l = f(&p.0, o.as_mut_ptr()); out.push(o[..l + SLACK].to_vec()); }
    let there = t.elapsed().as_secs_f64() * 1e6 / n;
    let mut hot = f64::MAX;
    for _ in 0..4 { let t = Instant::now(); for (x, p) in out.iter().zip(pages) { g(x, p.1, b.as_mut_ptr()); } hot = hot.min(t.elapsed().as_secs_f64() * 1e6 / n); }
    let (big, mut sum, mut cold, mut m) = (vec![1u8; 6 << 20], 0u64, 0.0, 0.0);
    for (i, (x, p)) in out.iter().zip(pages).enumerate().step_by(1 + pages.len() / 300) {
        for k in (0..2 << 20).step_by(64) { sum += big[i % 3 * (2 << 20) + k] as u64; }
        let t = Instant::now(); g(x, p.1, b.as_mut_ptr()); cold += t.elapsed().as_secs_f64() * 1e6; m += 1.0;
    }
    std::hint::black_box(sum);
    [out.iter().map(|x| x.len() - SLACK).sum::<usize>() as f64 / n, there, hot, cold / m]
}
fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let split = a[0] == "-s";
    let to = (a[0] == "-t").then(|| a[1].clone());
    a.drain(..if to.is_some() { 2 } else { split as usize });
    a.sort();
    let files: Vec<(usize, &String)> = (0..KINDS.len()).flat_map(|k| a.iter().map(move |f| (k, f))).collect();
    let mut apps: Vec<App> = files.iter().filter_map(|(k, f)| app(f, *k)).collect();
    let name = |a: &App| a.name.clone();
    let mut names: Vec<String> = apps.iter().map(name).collect();
    names.sort(); names.dedup();
    let half = |a: &App| names.iter().position(|n| *n == a.name).unwrap() % 2;
    let ways: [[[u32; 256]; 2]; 2] = if to.is_some() { [learn(&apps.iter().collect::<Vec<_>>()); 2] } else if split { [1, 0].map(|k| learn(&apps.iter().filter(|a| half(a) == k).collect::<Vec<_>>())) } else { [pack::SETS; 2] };
    if let Some(to) = to {
        let set = |s: &[u32; 256]| s.chunks(16).map(|r| format!("        {},\n", r.iter().map(|v| format!("0x{v:x}")).collect::<Vec<_>>().join(", "))).collect::<String>();
        std::fs::write(to, format!("//! Made by tools/dev/kemas-bytes.rs from the memory of {} apps. What was packed with others cannot be read with these.\n/// The combinations that have a byte (`bytes::token`), the most useful ones first: without a dictionary, and with one\npub static SETS: [[u32; 256]; 2] = [\n    [\n{}    ],\n    [\n{}    ],\n];\n", names.len(), set(&ways[0][0]), set(&ways[0][1]))).unwrap();
    }
    println!("{:32}{:^30}{:^30}", "bytes, us to pack, us to open, the same after others", "as small as it gets", "quickly");
    let (r, w) = (pack::MODEL.read(), pack::MODEL.write());
    let general = pack::Codec { m: &pack::MODEL, r: &r, w: &w };
    let (mut k, mut hk) = (room::<pack::Work>(), room::<heap::Work>());
    let halves: Vec<usize> = apps.iter().map(half).collect();
    let (mut sum, mut by): (BTreeMap<usize, ([f64; 8], f64)>, BTreeMap<usize, ([f64; 8], f64)>) = Default::default();
    for (x, a) in apps.iter_mut().enumerate() { unsafe {
        let own: *mut heap::Own = a.own.as_mut().map_or(std::ptr::null_mut(), |o| &mut **o);
        let set = &ways[halves[x]][(!own.is_null()) as usize];
        let (f, t) = (Find::new(set), read(set));
        let mut v = vec![];
        let most = PAGE * 3 / 2;
        if own.is_null() {
            v.extend(time(&a.page, |p, o| pack::press_with(&general, p.as_ptr(), 1, o, most, &mut *k, 8, &mut |_, _, _| {}).unwrap(), |s, _, o| pack::unpack_with(&general, s.as_ptr(), o)));
            v.extend(time(&a.page, |p, o| pack_with(&f, None, p.as_ptr(), o, most, &mut |_, _, _, _| {}).unwrap(), |s, _, o| open(&t, s.as_ptr(), o)));
        } else {
            let c = heap::Codec { m: &heap::CODES, t: &*heap::tables(own) };
            let there = heap::page(own) as *mut u8;
            heap::ready(&*own, &mut hk);
            v.extend(time(&a.page, |p, o| heap::best_with(c, p.as_ptr(), o, most, &mut hk, 8, &mut |_, _, _| {}).unwrap(), |s, base, o| { heap::unpack_with(c, own, s.as_ptr()); heap::turn(there, o, base); }));
            v.extend(time(&a.page, |p, o| pack_with(&f, Some(&*own), p.as_ptr(), o, most, &mut |_, _, _, _| {}).unwrap(), |s, base, o| { open(&t, s.as_ptr(), there); heap::turn(there, o, base); }));
        }
        println!("{:8} {:40}{}", KINDS[a.kind], a.name, v.chunks(4).map(|r| format!("{:6.0} {:5.1} {:5.2} {:5.2} |", r[0], r[1], r[2], r[3])).collect::<String>());
        let s = sum.entry(a.kind).or_default();
        let all = v.clone();
        for (s, v) in s.0.iter_mut().zip(v) { *s += v; }
        s.1 += 1.0;
        let w = by.entry(a.kind).or_default();
        for (s, v) in w.0.iter_mut().zip(all) { *s += v * a.page.len() as f64; }
        w.1 += a.page.len() as f64;
    } }
    for (k, (s, n)) in sum { println!("{:8} {:40}{}", KINDS[k], "mean of the apps", s.chunks(4).map(|r| format!("{:6.0} {:5.1} {:5.2} {:5.2} |", r[0] / n, r[1] / n, r[2] / n, r[3] / n)).collect::<String>()); }
    for (k, (s, n)) in by { println!("{:8} {:40}{}", KINDS[k], format!("mean of {n} pages"), s.chunks(4).map(|r| format!("{:6.0} {:5.1} {:5.2} {:5.2} |", r[0] / n, r[1] / n, r[2] / n, r[3] / n)).collect::<String>()); }
}
