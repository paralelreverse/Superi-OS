// How small real pages of memory get and how long that takes, and better codes for core/src/pack/mod.rs. The pages come from the script command `salin <folder>`:
//     rustc --edition 2021 -O tools/dev/kemas.rs -o target/kemas
//     target/kemas <folder>...                    ratio and time of what is there, a folder for each app
//     target/kemas -t core/src/pack/codes.rs <folder>...    makes the codes from these apps and writes them down
//     target/kemas -s <folder>...                 makes them from every other app and measures with the rest: what they are worth for an app that they do not know
#[path = "../../core/src/pack/mod.rs"]
#[allow(dead_code, unused_imports)]
mod pack;
use pack::*;
use std::time::Instant;
type One = [f64; SYMS];
type Hist = [Vec<One>; 3];
const PLACES: [usize; 3] = [16, 160, 80];
const CODES: [usize; 3] = [NL, NO, NM];
fn none() -> Hist { PLACES.map(|n| vec![[0.0; SYMS]; n]) }
fn cost(h: &One) -> f64 { let s: f64 = h.iter().sum(); h.iter().filter(|x| **x > 0.0).map(|c| c * (s / c).log2()).sum() }
fn plus(a: &One, b: &One) -> One { let mut c = *a; for (x, y) in c.iter_mut().zip(b) { *x += y; } c }
/// The best lengths up to TOP (package-merge). Every symbol that can come gets a code, whether it was seen or not
fn lengths(h: &One, n: usize) -> [u8; SYMS] {
    let s: f64 = h.iter().sum::<f64>().max(1.0);
    let mut it: Vec<(f64, Vec<usize>)> = (0..n).map(|i| (h[i] + s * 2e-5, vec![i])).collect();
    it.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut p = it.clone();
    for _ in 1..TOP {
        let mut q: Vec<_> = p.chunks_exact(2).map(|c| (c[0].0 + c[1].0, [c[0].1.clone(), c[1].1.clone()].concat())).collect();
        q.extend(it.iter().cloned());
        q.sort_by(|a, b| a.0.total_cmp(&b.0));
        p = q;
    }
    let mut l = [0u8; SYMS];
    for x in &p[..2 * n - 2] { for i in &x.1 { l[*i] += 1; } }
    l
}
/// Which places share a code?
fn cluster(h: &[One], k: usize) -> Vec<u8> {
    let mut g: Vec<(One, Vec<usize>)> = h.iter().enumerate().map(|(i, x)| (*x, vec![i])).collect();
    while g.len() > k {
        let c: Vec<f64> = g.iter().map(|x| cost(&x.0)).collect();
        let mut b = (f64::MAX, 0, 0);
        for i in 0..g.len() { for j in 0..i { let d = cost(&plus(&g[i].0, &g[j].0)) - c[i] - c[j]; if d < b.0 { b = (d, i, j); } } }
        let x = g.swap_remove(b.1);
        g[b.2].0 = plus(&g[b.2].0, &x.0);
        g[b.2].1.extend(x.1);
    }
    let mut m = vec![0u8; h.len()];
    for (i, x) in g.iter().enumerate() { for c in &x.1 { m[*c] = i as u8; } }
    for _ in 0..20 {
        let mut t = vec![[0.02f64; SYMS]; k];
        for (i, x) in h.iter().enumerate() { t[m[i] as usize] = plus(&t[m[i] as usize], x); }
        let s: Vec<f64> = t.iter().map(|x| x.iter().sum()).collect();
        for (i, x) in h.iter().enumerate() { m[i] = (0..k).map(|j| (x.iter().zip(&t[j]).map(|(a, b)| a * (s[j] / b).log2()).sum::<f64>(), j)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1 as u8; }
    }
    m
}
fn fit(h: &Hist) -> Model {
    let mut o: Vec<(Vec<u8>, Vec<[u8; SYMS]>)> = vec![];
    for f in 0..3 {
        let m = cluster(&h[f], CODES[f]);
        let mut t = vec![[0.0; SYMS]; CODES[f]];
        for (i, x) in h[f].iter().enumerate() { t[m[i] as usize] = plus(&t[m[i] as usize], x); }
        o.push((m, t.iter().map(|x| lengths(x, if f == 1 { SYMS - 1 } else { SYMS - 2 })).collect()));
    }
    Model { ml: o[0].0.clone().try_into().unwrap(), mo: o[1].0.clone().try_into().unwrap(), mm: o[2].0.clone().try_into().unwrap(), ll: o[0].1.clone().try_into().unwrap(), lo: o[1].1.clone().try_into().unwrap(), lm: o[2].1.clone().try_into().unwrap() }
}
fn room<T>() -> Box<T> { unsafe { Box::<T>::new_zeroed().assume_init() } }
/// Four pages each, and room behind them
type Four = Vec<u8>;
fn learn(all: &[Four], start: Model) -> Model {
    let mut md = start;
    for _ in 0..4 {
        let (r, w) = (Box::new(md.read()), Box::new(md.write()));
        let c = Codec { m: &md, r: &r, w: &w };
        let hs: Vec<Hist> = std::thread::scope(|s| (0..4).map(|t| s.spawn(move || {
            let (mut h, mut o, mut k) = (none(), vec![0u8; PAGE * 6], room::<Work>());
            for p in all.iter().skip(t).step_by(4) { unsafe {
                // (some have to stay alone)
                for j in 0..4 { press_with(&c, p.as_ptr().add(j * PAGE), 1, o.as_mut_ptr(), PAGE, &mut *k, 8, &mut |f, x, s| h[f][x][s] += 1.0); }
                press_with(&c, p.as_ptr(), 4, o.as_mut_ptr(), PAGE * 4, &mut *k, 8, &mut |f, x, s| h[f][x][s] += 1.0);
            } }
            h
        })).collect::<Vec<_>>().into_iter().map(|x| x.join().unwrap()).collect());
        let mut h = none();
        for x in &hs { for f in 0..3 { for i in 0..PLACES[f] { h[f][i] = plus(&h[f][i], &x[f][i]); } } }
        md = fit(&h);
    }
    md
}
fn measure(name: &str, all: &[Four], c: &Codec) {
    let mut b = vec![0u8; PAGE * 5];
    let (mut k, mut q) = (room::<Work>(), room::<Seqs>());
    let pages = all.len() * 4;
    let mut line = |what: &str, step: usize, n: usize, f: &mut dyn FnMut(*const u8, *mut u8) -> Option<usize>, g: &mut dyn FnMut(*const u8, *mut u8)| {
        let (mut out, mut size, mut kept, mut tried) = (vec![], 0, 0, 0);
        let mut o = vec![0u8; PAGE * 6];
        let t = Instant::now();
        for (i, p) in all.iter().enumerate().step_by(step) { for j in (0..4).step_by(n) { tried += n; if let Some(l) = f(unsafe { p.as_ptr().add(j * PAGE) }, o.as_mut_ptr()) { size += l; kept += n; out.push((i, j, o[..l + SLACK].to_vec())); } } }
        let a = t.elapsed().as_secs_f64() * 1e6 / tried as f64;
        let t = Instant::now();
        for _ in 0..3 { for x in &out { g(x.2.as_ptr(), b.as_mut_ptr()); } }
        let u = t.elapsed().as_secs_f64() * 1e6 / 3.0 / out.len() as f64;
        for x in &out { g(x.2.as_ptr(), b.as_mut_ptr()); assert!(b[..n * PAGE] == all[x.0][x.1 * PAGE..(x.1 + n) * PAGE], "{what}: wrong"); }
        println!("{name:8} {what}: {:.3} : 1, {:.1} % do not fit, {a:.1} us to pack a page, {u:.1} us to unpack", (kept * PAGE) as f64 / size as f64, (tried - kept) as f64 * 100.0 / tried as f64);
    };
    println!("{name:8} {pages} pages");
    unsafe {
        line("quickly    ", 1, 1, &mut |s, o| bytes::pack(None, s, o, 2944), &mut |s, o| bytes::unpack(s, o));
        line("press, all ", 4, 4, &mut |s, o| press_with(c, s, 4, o, 2944 * 4, &mut *k, 8, &mut |_, _, _| {}), &mut |s, o| unpack_many_with(c, s, o, 4, 4, &mut *q));
    }
}
fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let split = a.first().is_some_and(|x| x == "-s");
    let to = (a.first().is_some_and(|x| x == "-t")).then(|| a[1].clone());
    a.drain(..if to.is_some() { 2 } else { split as usize });
    a.sort();
    let (mut some, mut test) = (vec![], vec![]);
    for k in ["program", "java", "guest", "big", "cage"] {
        let mut t = vec![];
        for (i, f) in a.iter().enumerate() {
            let d = std::fs::read(format!("{f}/{k}.bin")).unwrap_or_default();
            let n = d.len() / PAGE / 4;
            // no app counts for more than eight megabytes of a kind
            for g in (0..n).step_by(1 + n / 512) { let mut x = d[g * 4 * PAGE..(g + 1) * 4 * PAGE].to_vec(); x.resize(4 * PAGE + SLACK, 0); if !split || i % 2 == 0 { some.push(x.clone()); } if !split || i % 2 == 1 { t.push(x); } }
        }
        if !t.is_empty() { test.push((k, t)); }
    }
    let mut md = MODEL.clone();
    if split || to.is_some() {
        let flat = |n: usize| { let mut l = [0u8; SYMS]; for (i, v) in l[..n].iter_mut().enumerate() { *v = if i < 24 { 5 } else { 7 }; } l };
        md = learn(&some, Model { ml: [0; 16], mo: [0; 160], mm: [0; 80], ll: [flat(SYMS - 2); NL], lo: [flat(SYMS - 1); NO], lm: [flat(SYMS - 2); NM] });
    }
    if let Some(to) = to {
        let f = |x: &[u8]| x.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ");
        let g = |x: &[[u8; SYMS]]| x.iter().map(|v| format!("\n        [{}],", f(v))).collect::<String>();
        std::fs::write(to, format!("//! Made by tools/dev/kemas.rs from the memory of {} apps. What was packed with other codes cannot be read with these.\nuse super::Model;\npub static MODEL: Model = Model {{\n    ml: [{}],\n    mo: [{}],\n    mm: [{}],\n    ll: [{}\n    ],\n    lo: [{}\n    ],\n    lm: [{}\n    ],\n}};\n", a.len(), f(&md.ml), f(&md.mo), f(&md.mm), g(&md.ll), g(&md.lo), g(&md.lm))).unwrap();
    }
    let (r, w) = (Box::new(md.read()), Box::new(md.write()));
    for (k, t) in &test { measure(k, t, &Codec { m: &md, r: &r, w: &w }); }
}
