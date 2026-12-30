//! From the graph to a list of operations: what nobody needs is left out, values get registers.
use super::exec::*;
use super::ir::*;
use std::collections::HashMap;

#[derive(Default)]
pub struct Code {
    /// once per draw call, on the shared values; per lane
    pub pre: Vec<Ins>, pub run: Vec<Ins>, pub tx: Vec<TexIns>,
    pub nreg: usize, /* shared values that `run` needs, and with those that only `pre` needs */ pub nsh: usize, pub nall: usize,
    /// shared values that are known, and those that are uniforms (slot of the program)
    pub known: Vec<(u16, u32)>, pub uni: Vec<(u16, u32)>,
    /// what has to be in registers before
    pub ins: Vec<(u32, u16)>, pub out: Vec<u16>,
    pub quads: bool, pub kills: bool, /* looks at uniforms or blocks while it runs */ pub looks: bool,
    /// keeps the machine code that is part of `run`
    #[cfg(target_arch = "x86_64")]
    pub native: Option<super::jit::Native>,
}
/// How the numbers of a stage are called in the program
pub struct Names<'a> { pub uni: &'a [u32], pub samp: &'a [u16], pub blk: &'a [u8] }

fn operands(s: &Stage, v: V, f: &mut dyn FnMut(V)) {
    let n = &s.n[v as usize];
    if n.o == O::Tex { let t = &s.tx[n.k as usize]; for c in t.c { f(c); } match t.lod { Lod::Auto => {} Lod::Bias(l) | Lod::Level(l) => f(l), Lod::Grad(g) => for l in g { f(l); } } return; }
    if matches!(n.o, O::Const | O::In | O::Uni | O::Phi) { return; }
    for x in [n.a, n.b, n.c] { if x != NO { f(x); } }
}
pub fn compile(s: &Stage, outs: &[V], names: &Names) -> Code {
    let nn = s.n.len();
    // ---- what is needed ----
    let mut live = vec![false; nn];
    let mut todo: Vec<V> = outs.iter().copied().filter(|v| *v != NO).collect();
    for i in &s.order { match i { It::Kill(m) => todo.push(*m), It::Exit(m, _) => todo.push(*m), _ => {} } }
    loop {
        while let Some(v) = todo.pop() { if live[v as usize] { continue; } live[v as usize] = true; operands(s, v, &mut |x| todo.push(x)); }
        for i in &s.order { if let It::Init(p, v) | It::Next(p, v) = i { if live[*p as usize] && !live[*v as usize] { todo.push(*v); } } }
        if todo.is_empty() { break; }
    }
    // ---- how often, and where ----
    let mut uses = vec![0u32; nn];
    let mut block = vec![0u32; nn];
    let mut blk = 0;
    for i in &s.order {
        match i {
            It::N(v) => { block[*v as usize] = blk; if live[*v as usize] { operands(s, *v, &mut |x| uses[x as usize] += 1); } }
            It::Nop => {}
            It::Skip(c, _) | It::Exit(c, _) | It::Kill(c) => { blk += 1; uses[*c as usize] += 1; }
            It::Init(p, v) | It::Next(p, v) => { blk += 1; if live[*p as usize] { uses[*v as usize] += 1; } }
            _ => blk += 1,
        }
    }
    for v in outs { if *v != NO { uses[*v as usize] += 1; } }
    // a product that is only added to something becomes one operation with that
    let mut into = vec![NO; nn];
    for i in &s.order {
        if let It::N(v) = i {
            let n = &s.n[*v as usize];
            if !live[*v as usize] || !matches!(n.o, O::Add | O::Sub) { continue; }
            for x in [n.a, n.b] { let m = x as usize; if s.n[m].o == O::Mul && !s.u[m] && uses[m] == 1 && block[m] == block[*v as usize] && into[m] == NO { into[m] = *v; break; } }
        }
    }
    let fused = |v: V| into[v as usize] != NO;
    let mut parts: HashMap<V, [V; 4]> = HashMap::new();
    for (k, n) in s.n.iter().enumerate() { if n.o == O::Texel && live[k] { parts.entry(n.a).or_insert([NO; 4])[n.k as usize] = k as V; } }
    // skipping a part only makes sense if there is something left in it
    let end = s.order.len();
    let mut loops: Vec<(usize, usize)> = vec![];
    let mut tops: HashMap<u32, usize> = HashMap::new();
    for (p, i) in s.order.iter().enumerate() { match i { It::Top(l) => { tops.insert(*l, p); } It::End(l) => loops.push((tops[l], p)), _ => {} } }
    let mut def = vec![0usize; nn];
    for (p, i) in s.order.iter().enumerate() { match i { It::N(v) => def[*v as usize] = p + 1, It::Init(q, _) => def[*q as usize] = p + 1, _ => {} } }
    for (t, ps) in &parts { for p in ps { if *p != NO { def[*p as usize] = def[*t as usize]; } } }
    let mut last = vec![0usize; nn];
    let mut perm = vec![false; nn];
    {
        let mut touch = |v: V, p: usize| {
            if s.u[v as usize] { perm[v as usize] = true; return; }
            let mut e = p;
            // what is used in a loop and comes from outside has to be there in the next round, too
            for (a, z) in &loops { if p >= *a && p <= *z && def[v as usize] <= *a { e = e.max(*z); } }
            let l = &mut last[v as usize];
            *l = (*l).max(e + 1);
        };
        for (p, i) in s.order.iter().enumerate() {
            match i {
                It::N(v) if live[*v as usize] && !fused(*v) && s.n[*v as usize].o != O::Texel => operands(s, *v, &mut |x| if fused(x) && into[x as usize] == *v { operands(s, x, &mut |y| touch(y, p)) } else { touch(x, p) }),
                It::Skip(c, _) | It::Exit(c, _) | It::Kill(c) => touch(*c, p),
                It::Init(q, v) | It::Next(q, v) if live[*q as usize] => { touch(*v, p); if let It::Next(..) = i { touch(*q, p); } }
                _ => {}
            }
        }
        for v in outs { if *v != NO { touch(*v, end); } }
    }
    // ---- shared values ----
    let mut c = Code::default();
    let mut slot = vec![0u16; nn];
    let mut k = 0u16;
    for want in [true, false] { for v in 0..nn { if live[v] && s.u[v] && perm[v] == want { slot[v] = k; k += 1; } } if want { c.nsh = k as usize; } }
    c.nall = k as usize;
    for v in 0..nn {
        if !live[v] || !s.u[v] { continue; }
        let n = &s.n[v];
        match n.o { O::Const => c.known.push((slot[v], n.k)), O::Uni => c.uni.push((slot[v], names.uni[n.k as usize])), _ => { let g = |x: V| if x == NO { 0 } else { slot[x as usize] }; c.pre.push(ins(n, slot[v], g(n.a), g(n.b), g(n.c), names)); } }
    }
    // ---- registers ----
    let mut free: Vec<bool> = vec![];
    let mut take = |free: &mut Vec<bool>| -> u16 { let k = free.iter().position(|f| *f).unwrap_or_else(|| { free.push(true); free.len() - 1 }); free[k] = false; k as u16 };
    let mut reg = vec![NOWHERE; nn];
    let mut ends: Vec<Vec<V>> = vec![vec![]; end + 2];
    for v in 0..nn { if live[v] && !s.u[v] && last[v] > 0 { ends[last[v]].push(v as V); } }
    for v in 0..nn { if live[v] && s.n[v].o == O::In { reg[v] = take(&mut free); c.ins.push((s.n[v].k, reg[v])); } }
    let mut jumps: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut top: HashMap<u32, usize> = HashMap::new();
    let go = |c: &mut Code, at: usize, to: usize| { c.run[at].b = to as u16; c.run[at].c = (to >> 16) as u16; };
    let plain = |o: O, d: u16, a: u16| Ins { o, k: 0, d, a, b: 0, c: 0 };
    for (p, i) in s.order.iter().enumerate() {
        let e = p + 1;
        let give = |free: &mut Vec<bool>, reg: &Vec<u16>| for v in &ends[e] { if reg[*v as usize] != NOWHERE { free[reg[*v as usize] as usize] = true; } };
        let from = |reg: &Vec<u16>, x: V| if x == NO { SHARED } else if s.u[x as usize] { slot[x as usize] | SHARED } else { reg[x as usize] };
        match i {
            It::N(v) => {
                let n = &s.n[*v as usize];
                if !live[*v as usize] || fused(*v) || n.o == O::Texel { give(&mut free, &reg); continue; }
                if n.o == O::Tex {
                    let t = &s.tx[n.k as usize];
                    let (mode, l) = match t.lod { Lod::Auto => (0, [NO; 6]), Lod::Bias(b) => (1, [b, NO, NO, NO, NO, NO]), Lod::Level(b) => (2, [b, NO, NO, NO, NO, NO]), Lod::Grad(g) => (3, g) };
                    let mut d = [NOWHERE; 4];
                    for (k, q) in parts.get(v).copied().unwrap_or([NO; 4]).into_iter().enumerate() { if q != NO { d[k] = take(&mut free); reg[q as usize] = d[k]; } }
                    c.tx.push(TexIns { samp: names.samp[t.samp as usize], d, c: t.c.map(|x| from(&reg, x)), mode, l: l.map(|x| from(&reg, x)), off: t.off, texel: t.texel });
                    let k = c.tx.len() as u16 - 1;
                    c.run.push(plain(O::Tex, 0, k));
                    // whether neighbours are needed depends on the picture, too
                    give(&mut free, &reg);
                    continue;
                }
                if matches!(n.o, O::Dx | O::Dy) { c.quads = true; }
                if matches!(n.o, O::Ubo | O::UniX) { c.looks = true; }
                let mut x = if n.o == O::Add && fused(n.b) && into[n.b as usize] == *v && !(fused(n.a) && into[n.a as usize] == *v) { let m = &s.n[n.b as usize]; Ins { o: O::Mad, k: 0, d: 0, a: from(&reg, m.a), b: from(&reg, m.b), c: from(&reg, n.a) } }
                    else if matches!(n.o, O::Add | O::Sub) && fused(n.a) && into[n.a as usize] == *v { let m = &s.n[n.a as usize]; Ins { o: if n.o == O::Add { O::Mad } else { O::Msub }, k: 0, d: 0, a: from(&reg, m.a), b: from(&reg, m.b), c: from(&reg, n.b) } }
                    else if n.o == O::Sub && fused(n.b) && into[n.b as usize] == *v { let m = &s.n[n.b as usize]; Ins { o: O::Nmad, k: 0, d: 0, a: from(&reg, m.a), b: from(&reg, m.b), c: from(&reg, n.a) } }
                    else { ins(n, 0, from(&reg, n.a), from(&reg, n.b), from(&reg, n.c), names) };
                // these read their neighbours after the first results are written
                let late = matches!(n.o, O::Dy);
                if !late { give(&mut free, &reg); }
                reg[*v as usize] = take(&mut free);
                if late { give(&mut free, &reg); }
                x.d = reg[*v as usize];
                c.run.push(x);
                continue;
            }
            // a mask that only this would need is not worked out
            It::Skip(m, _) if !live[*m as usize] => {}
            It::Skip(m, l) => { let a = from(&reg, *m); jumps.entry(*l).or_default().push(c.run.len()); c.run.push(plain(O::Jz, 0, a)); }
            It::Exit(m, l) => { let a = from(&reg, *m); jumps.entry(*l | 1 << 31).or_default().push(c.run.len()); c.run.push(plain(O::Leave, 0, a)); }
            It::Label(l) => for at in jumps.remove(l).unwrap_or_default() { if at + 1 == c.run.len() { c.run.pop(); } else { let to = c.run.len(); go(&mut c, at, to); } },
            It::Init(q, v) => if live[*q as usize] { let a = from(&reg, *v); give(&mut free, &reg); reg[*q as usize] = take(&mut free); c.run.push(plain(O::Mov, reg[*q as usize], a)); continue; },
            It::Next(q, v) => if live[*q as usize] { let a = from(&reg, *v); if a != reg[*q as usize] { c.run.push(plain(O::Mov, reg[*q as usize], a)); } },
            It::Top(l) => { top.insert(*l, c.run.len()); }
            It::End(l) => { let at = c.run.len(); c.run.push(plain(O::Go, 0, 0)); go(&mut c, at, top[l]); let to = c.run.len(); for at in jumps.remove(&(*l | 1 << 31)).unwrap_or_default() { go(&mut c, at, to); } }
            It::Kill(m) => { let a = from(&reg, *m); c.run.push(plain(O::End, 0, a)); c.kills = true; }
            It::Nop => {}
        }
        give(&mut free, &reg);
    }
    c.nreg = free.len();
    c.out = outs.iter().map(|v| if *v == NO { NOWHERE } else if s.u[*v as usize] { slot[*v as usize] | SHARED } else { reg[*v as usize] }).collect();
    #[cfg(target_arch = "x86_64")]
    if let Some((run, nreg, n)) = super::jit::compile(&c.run, &c.tx, c.nreg, &c.out) { (c.run, c.nreg, c.native) = (run, nreg, Some(n)); }
    c.pre.shrink_to_fit();
    c.run.shrink_to_fit();
    c
}
fn ins(n: &N, d: u16, a: u16, b: u16, c: u16, names: &Names) -> Ins {
    match n.o {
        O::UniX => Ins { o: n.o, k: 0, d, a, b: names.uni[(n.k & 0xffff) as usize] as u16, c: (n.k >> 16) as u16 },
        O::Ubo => Ins { o: n.o, k: names.blk[(n.k >> 24) as usize], d, a, b: n.k as u16, c: (n.k >> 16) as u16 & 255 },
        O::TexSize => Ins { o: n.o, k: n.k as u8, d, a, b: names.samp[(n.k >> 8) as usize], c: 0 },
        _ => Ins { o: n.o, k: n.k as u8, d, a, b, c },
    }
}
