// How small pages of a Java heap get with core/src/pack/heap.rs and how long that takes, and better codes for it. The pages come from the script command
// `salin <folder>`: java.bin and java.idx.
//     rustc --edition 2021 -O tools/dev/kemas-java.rs -o target/kemas-java
//     target/kemas-java <folder>...                    bytes, us to pack and us to open for each app: the general way and this one
//     target/kemas-java -s <folder>...                 the codes are made from every other app and measured with the rest: what they are worth for an app that they do not know
//     target/kemas-java -t core/src/pack/heap_codes.rs <folder>...    makes the codes from these apps and writes them down
// The dictionary of an app is made from every fourth sixteen KB of it, and only the rest is measured. FIRST=1: from the first quarter of its heap.
#[path = "../../core/src/pack/mod.rs"]
#[allow(dead_code, unused_imports)]
mod pack;
use pack::heap::*;
use pack::{PAGE, SLACK, TOP};
use std::time::Instant;
/// How often which symbol came where: numbers of literals, distances, lengths, literals
type Hist = [Vec<Vec<f64>>; 4];
fn none() -> Hist { [vec![vec![0.0; SYMS]; 16], vec![vec![0.0; SYMS]; 160], vec![vec![0.0; SYMS]; 80], vec![vec![0.0; 256]; 1024]] }
/// The best lengths up to `top` (package-merge). Every symbol gets a code, whether it was seen or not
fn lengths(h: &[f64], top: usize, least: f64) -> Vec<u8> {
    let n = h.len();
    let s: f64 = h.iter().sum::<f64>().max(1.0);
    let mut it: Vec<(f64, Vec<usize>)> = (0..n).map(|i| (h[i] + s * least, vec![i])).collect();
    it.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut p = it.clone();
    for _ in 1..top {
        let mut q: Vec<_> = p.chunks_exact(2).map(|c| (c[0].0 + c[1].0, [c[0].1.clone(), c[1].1.clone()].concat())).collect();
        q.extend(it.iter().cloned());
        q.sort_by(|a, b| a.0.total_cmp(&b.0));
        p = q;
    }
    let mut l = vec![0u8; n];
    for x in &p[..2 * n - 2] { for i in &x.1 { l[*i] += 1; } }
    l
}
fn cost(h: &[f64]) -> f64 { let s: f64 = h.iter().sum(); h.iter().filter(|x| **x > 0.0).map(|c| c * (s / c).log2()).sum() }
/// Which places share a code? Begins with the places that are least like the others
fn cluster(h: &[Vec<f64>], k: usize) -> Vec<u8> {
    let price = |x: &[f64], t: &[f64]| { let s: f64 = t.iter().sum(); x.iter().zip(t).filter(|(a, _)| **a > 0.0).map(|(a, b)| a * (s / b).log2()).sum::<f64>() };
    let some = |x: &[f64]| x.iter().map(|v| v + 0.02).collect::<Vec<_>>();
    let mut c: Vec<usize> = (0..h.len()).collect();
    c.sort_by(|a, b| h[*b].iter().sum::<f64>().total_cmp(&h[*a].iter().sum::<f64>()));
    let mut t = vec![some(&h[c[0]])];
    while t.len() < k {
        let far = |i: usize| t.iter().map(|t| price(&h[i], t)).fold(f64::MAX, f64::min) - cost(&h[i]);
        let i = *c.iter().take(200).max_by(|a, b| far(**a).total_cmp(&far(**b))).unwrap();
        t.push(some(&h[i]));
    }
    let mut m = vec![0u8; h.len()];
    for _ in 0..25 {
        for (i, x) in h.iter().enumerate() { m[i] = (0..k).map(|j| (price(x, &t[j]), j)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1 as u8; }
        t = vec![vec![0.02; h[0].len()]; k];
        for (i, x) in h.iter().enumerate() { for (a, b) in t[m[i] as usize].iter_mut().zip(x) { *a += b; } }
    }
    m
}
fn start() -> Codes {
    let flat = |n: usize| { let mut l = [0u8; SYMS]; for (i, v) in l[..n].iter_mut().enumerate() { *v = if i < 16 { 5 } else { 6 }; } l };
    Codes { ml: [0; 16], mo: [0; 160], mm: [0; 80], ll: [flat(33); 4], lo: [flat(SYMS); 4], lm: [flat(32); 6], mb: [0, 4, 8, 12].map(|p| [p; 256]), lb: [[8; 256]; NB] }
}
fn fit(h: &Hist) -> Codes {
    let mut c = start();
    let one = |h: &[Vec<f64>], k: usize, n: usize, top: usize, least: f64| {
        let m = cluster(h, k);
        let l: Vec<Vec<u8>> = (0..k).map(|j| { let mut t = vec![0.0; n]; for (i, x) in h.iter().enumerate() { if m[i] as usize == j { for (a, b) in t.iter_mut().zip(x) { *a += b; } } } let mut l = lengths(&t, top, least); l.resize(h[0].len(), 0); l }).collect();
        (m, l)
    };
    let put = |l: Vec<Vec<u8>>, to: &mut [[u8; SYMS]]| for (a, b) in to.iter_mut().zip(l) { a.copy_from_slice(&b); };
    // (a page has no more than 4096 literals or bytes to copy)
    let (m, l) = one(&h[0], 4, 33, TOP, 2e-5); c.ml.copy_from_slice(&m); put(l, &mut c.ll);
    let (m, l) = one(&h[1], 4, SYMS, TOP, 2e-5); c.mo.copy_from_slice(&m); put(l, &mut c.lo);
    let (m, l) = one(&h[2], 6, 32, TOP, 2e-5); c.mm.copy_from_slice(&m); put(l, &mut c.lm);
    // each place in the word has four codes of its own, so that a literal can say which code the next one has
    for p in 0..4 { let (m, l) = one(&h[3][p * 256..(p + 1) * 256], 4, 256, LT, 1e-5); for v in 0..256 { c.mb[p][v] = (p * 4) as u8 + m[v]; } for j in 0..4 { c.lb[p * 4 + j].copy_from_slice(&l[j]); } }
    c
}
fn room<T>() -> Box<T> { unsafe { Box::<T>::new_zeroed().assume_init() } }
type Page = (Vec<u8>, u32);
struct App { name: String, raw: Vec<Page>, own: Box<Own>, ms: f64 }
// (the room in `Own` is only written by `unpack`, and nobody unpacks while the codes are made)
unsafe impl Sync for App {}
fn app(f: &str) -> App {
    let (d, ix) = (std::fs::read(format!("{f}/java.bin")).unwrap(), std::fs::read(format!("{f}/java.idx")).unwrap());
    let n = d.len() / PAGE;
    let first = std::env::var("FIRST").is_ok();
    let one = |j: usize| -> Page { let mut x = d[j * PAGE..(j + 1) * PAGE].to_vec(); x.resize(PAGE + SLACK, 0); (x, u32::from_le_bytes(ix[j * 4..j * 4 + 4].try_into().unwrap()) << 12) };
    let (some, raw): (Vec<usize>, Vec<usize>) = (0..n).partition(|i| if first { *i < n / 4 } else { i / 4 % 4 == 0 });
    let (mut g, mut own): (Box<Gather>, Box<Own>) = (room(), room());
    let k = some.len().min(SOME);
    for j in 0..k { let p = one(some[j * some.len() / k]); unsafe { turn(p.0.as_ptr(), g.pages[j].as_mut_ptr(), p.1); } }
    let t = Instant::now();
    gather(&mut g, k, &mut own);
    // no app counts for more than six megabytes
    App { name: f.trim_end_matches('/').rsplit('/').next().unwrap().into(), raw: raw.iter().step_by(1 + raw.len() / 1536).map(|j| one(*j)).collect(), own, ms: t.elapsed().as_secs_f64() * 1e3 }
}
fn learn(apps: &[&App]) -> Codes {
    let mut md = start();
    for _ in 0..5 {
        let mut t: Box<Tables> = room();
        md.tables(&mut t);
        let c = Codec { m: &md, t: &t };
        let hs: Vec<Hist> = std::thread::scope(|s| (0..4).map(|th| s.spawn(move || {
            let (mut h, mut o, mut k) = (none(), vec![0u8; PAGE * 2], room::<Work>());
            for a in apps.iter().skip(th).step_by(4) {
                ready(&a.own, &mut k);
                for (p, base) in &a.raw { unsafe {
                    let mut p = p.clone();
                    turn(p.as_ptr(), p.as_mut_ptr(), *base);
                    best_with(c, p.as_ptr(), o.as_mut_ptr(), PAGE * 3 / 2, &mut k, 8, &mut |f, x, v| h[f][x][v] += 1.0);
                } }
            }
            h
        })).collect::<Vec<_>>().into_iter().map(|x| x.join().unwrap()).collect());
        let mut h = none();
        for x in &hs { for f in 0..4 { for (a, b) in h[f].iter_mut().zip(&x[f]) { for (a, b) in a.iter_mut().zip(b) { *a += b; } } } }
        md = fit(&h);
    }
    md
}
/// Bytes of a page, us to pack it, us to open it
fn time(raw: &[Page], n: usize, mut f: impl FnMut(&[Page], *mut u8) -> usize, mut g: impl FnMut(&[u8], u32, *mut u8)) -> [f64; 3] {
    let (mut o, mut b, mut out) = (vec![0u8; PAGE * 6], vec![0u8; PAGE * 4 + SLACK], vec![]);
    let all = raw.len() / n;
    let t = Instant::now();
    for p in raw.chunks_exact(n) { let l = f(p, o.as_mut_ptr()); out.push(o[..l + SLACK].to_vec()); }
    let a = t.elapsed().as_secs_f64() * 1e6 / (all * n) as f64;
    let mut u = f64::MAX;
    for _ in 0..3 { let t = Instant::now(); for (x, p) in out.iter().zip(raw.chunks_exact(n)) { g(x, p[0].1, b.as_mut_ptr()); } u = u.min(t.elapsed().as_secs_f64() * 1e6 / all as f64); }
    for (x, p) in out.iter().zip(raw.chunks_exact(n)) { g(x, p[0].1, b.as_mut_ptr()); for (j, p) in p.iter().enumerate() { assert!(b[j * PAGE..(j + 1) * PAGE] == p.0[..PAGE], "wrong"); } }
    [out.iter().map(|x| x.len() - SLACK).sum::<usize>() as f64 / (all * n) as f64, a, u]
}
fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let split = a[0] == "-s";
    let to = (a[0] == "-t").then(|| a[1].clone());
    a.drain(..if to.is_some() { 2 } else { split as usize });
    a.sort();
    let mut apps: Vec<App> = std::thread::scope(|s| a.iter().map(|a| s.spawn(move || app(a))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
    let ways: Vec<Codes> = if to.is_some() { vec![learn(&apps.iter().collect::<Vec<_>>()); 2] } else if split { (0..2).map(|k| learn(&apps.iter().skip(1 - k).step_by(2).collect::<Vec<_>>())).collect() } else { vec![CODES.clone(); 2] };
    if let Some(to) = to {
        let f = |x: &[u8]| x.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ");
        let g = |x: &mut dyn Iterator<Item = &[u8]>| x.map(|v| format!("\n        [{}],", f(v))).collect::<String>();
        let m = &ways[0];
        std::fs::write(to, format!("//! Made by tools/dev/kemas-java.rs from the Java heaps of {} apps. What was packed with other codes cannot be read with these.\nuse super::heap::Codes;\npub static CODES: Codes = Codes {{\n    ml: [{}],\n    mo: [{}],\n    mm: [{}],\n    ll: [{}\n    ],\n    lo: [{}\n    ],\n    lm: [{}\n    ],\n    mb: [{}\n    ],\n    lb: [{}\n    ],\n}};\n", a.len(), f(&m.ml), f(&m.mo), f(&m.mm), g(&mut m.ll.iter().map(|x| &x[..])), g(&mut m.lo.iter().map(|x| &x[..])), g(&mut m.lm.iter().map(|x| &x[..])), g(&mut m.mb.iter().map(|x| &x[..])), g(&mut m.lb.iter().map(|x| &x[..])))).unwrap();
    }
    println!("{:14}{:^19}{:^19}{:^19}{:^19}", "", "pack", "press, all four", "quick", "best");
    let (mut sum, mut w, mut q, mut k) = ([0.0; 12], room::<pack::Work>(), room::<pack::Seqs>(), room::<Work>());
    let n = apps.len() as f64;
    for (i, a) in apps.iter_mut().enumerate() { unsafe {
        let md = &ways[i % 2];
        let mut t: Box<Tables> = room();
        md.tables(&mut t);
        let c = Codec { m: md, t: &t };
        let own: *mut Own = &mut *a.own;
        let turned = |p: &Page| { let mut b = [0u8; PAGE + SLACK]; turn(p.0.as_ptr(), b.as_mut_ptr(), p.1); b };
        let mut open = |x: &[u8], base: u32, o: *mut u8| { unpack_with(c, own, x.as_ptr()); turn(page(own), o, base); };
        let most = PAGE * 3 / 2;
        let mut r = vec![];
        r.extend(time(&a.raw, 1, |p, o| pack::pack(p[0].0.as_ptr(), o, most).unwrap(), |x, _, o| pack::unpack(x.as_ptr(), o)));
        r.extend(time(&a.raw, 4, |p, o| { let mut b = [0u8; PAGE * 4 + SLACK]; for j in 0..4 { b[j * PAGE..(j + 1) * PAGE].copy_from_slice(&p[j].0[..PAGE]); } pack::press(b.as_ptr(), 4, o, PAGE * 5, &mut *w).unwrap() }, |x, _, o| pack::unpack_many(x.as_ptr(), o, 4, 4, &mut *q)));
        r.extend(time(&a.raw, 1, |p, o| pack::bytes::pack(Some(&*own), turned(&p[0]).as_ptr(), o, most).unwrap(), |x, base, o| { pack::bytes::unpack(x.as_ptr(), page(own) as *mut u8); turn(page(own), o, base); }));
        ready(&*own, &mut k);
        r.extend(time(&a.raw, 1, |p, o| best_with(c, turned(&p[0]).as_ptr(), o, most, &mut k, 8, &mut |_, _, _| {}).unwrap(), &mut open));
        println!("{:14}{}  dictionary {:.0} ms", a.name, r.chunks(3).map(|r| format!("{:6.0} {:5.0} {:4.1} |", r[0], r[1], r[2])).collect::<String>(), a.ms);
        for (s, v) in sum.iter_mut().zip(r) { *s += v / n; }
    } }
    println!("{:14}{}", "mean", sum.chunks(3).map(|r| format!("{:6.0} {:5.0} {:4.1} |", r[0], r[1], r[2])).collect::<String>());
}
