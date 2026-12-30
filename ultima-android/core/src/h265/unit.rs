//! One coding tree unit: how it is divided, its motion, its samples.
use super::pixels as px;
use super::tables::*;
use super::*;

/// Decode the next unit. Some(true): more of the slice follows. None: that makes no sense.
pub fn decode(p: &mut Pic, s: &mut Slice) -> Option<bool> {
    let lay = s.lay.clone();
    let (at, all) = (s.at, lay.rs.len());
    let rs = lay.rs[at] as usize;
    let (x, y) = (rs % p.cw, rs / p.cw);
    let (left, sync) = (lay.left[x] as usize, s.pps.sync);
    let alike = |p: &Pic, x: usize, y: usize| (p.sl[y * p.cw + x] == s.num, lay.tile[lay.ts[y * p.cw + x] as usize] == lay.tile[at]);
    let both = |a: (bool, bool)| a.0 && a.1;
    s.near = [x > 0 && both(alike(p, x - 1, y)), y > 0 && both(alike(p, x, y - 1)), y > 0 && x + 1 < p.cw && both(alike(p, x + 1, y - 1)), x > 0 && y > 0 && both(alike(p, x - 1, y - 1))];
    let cross = |a: (bool, bool)| !s.h.off && (a.0 || s.h.across) && (a.1 || s.pps.across_tiles);
    s.cross = [x > 0 && cross(alike(p, x - 1, y)), y > 0 && cross(alike(p, x, y - 1))];
    // where the arithmetic code begins anew
    if at == 0 || lay.tile[at] != lay.tile[at - 1] { s.c.cx = entropy::contexts(s.h.table, s.h.qp); s.prev = s.h.qp; }
    else if sync && x == left { s.c.cx = match &s.row { Some(r) if s.near[2] => **r, _ => entropy::contexts(s.h.table, s.h.qp) }; s.prev = s.h.qp; }
    p.sl[rs] = s.num;
    if s.h.sao[0] || s.h.sao[1] { p.sao[rs] = if s.near[0] && s.c.bit(SAO_MERGE) == 1 { p.sao[rs - 1] } else if s.near[1] && s.c.bit(SAO_MERGE) == 1 { p.sao[rs - p.cw] } else { sao(&mut s.c, s.h.sao) }; }
    let log = s.sps.ctb;
    s.qp = s.prev;
    tree(p, s, x << log, y << log, log, 0)?;
    if sync && x == left + 1 { s.row = Some(Box::new(s.c.cx)); }
    if s.c.over() { return None; }
    let end = s.c.last();
    s.at += 1;
    if end || s.at >= all { return Some(false); }
    if lay.tile[s.at] != lay.tile[at] || sync && { let x = lay.rs[s.at] as usize % p.cw; x == lay.left[x] as usize } { if !s.c.last() { return None; } s.c.again(); }
    Some(true)
}
fn sao(c: &mut Cabac, on: [bool; 2]) -> Sao {
    let mut o = Sao::default();
    for k in 0..3 {
        if !on[(k > 0) as usize] { continue; }
        // 1: by brightness, 2: by the shape of the surroundings
        o.kind[k] = if k == 2 { o.kind[1] } else if c.bit(SAO_TYPE) == 0 { 0 } else { 1 + c.raw() as u8 };
        if o.kind[k] == 0 { continue; }
        let mut v = [0i8; 4];
        for v in &mut v { *v = c.ones(7) as i8; }
        if o.kind[k] == 1 { for v in &mut v { if *v != 0 && c.raw() == 1 { *v = -*v; } } o.class[k] = c.raws(5) as u8; }
        else { v[2] = -v[2]; v[3] = -v[3]; o.class[k] = if k == 2 { o.class[1] } else { c.raws(2) as u8 }; }
        o.off[k] = v;
    }
    o
}
fn fill<T: Copy>(v: &mut [T], w4: usize, at: usize, w: usize, h: usize, x: T) { for r in 0..h { v[at + r * w4..][..w].fill(x); } }
/// Order of decoding of the 4x4 blocks in a unit
#[inline(always)] fn z(x: usize, y: usize) -> u32 { const T: [u8; 16] = [0, 1, 4, 5, 16, 17, 20, 21, 64, 65, 68, 69, 80, 81, 84, 85]; T[x >> 2 & 15] as u32 | (T[y >> 2 & 15] as u32) << 1 }
/// Is there something at (x, y) that the block at `from` may look at?
#[inline(always)] fn avail(p: &Pic, s: &Slice, from: (usize, usize), x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || x as usize >= p.sps.w || y as usize >= p.sps.h { return false; }
    let log = p.sps.ctb;
    let (x, y) = (x as usize, y as usize);
    match ((x >> log) as i32 - (from.0 >> log) as i32, (y >> log) as i32 - (from.1 >> log) as i32) { (0, 0) => z(x, y) <= z(from.0, from.1), (-1, 0) => s.near[0], (0, -1) => s.near[1], (1, -1) => s.near[2], (-1, -1) => s.near[3], _ => false }
}
fn tree(p: &mut Pic, s: &mut Slice, x: usize, y: usize, log: u32, depth: u32) -> Option<()> {
    let n = 1 << log;
    let (w, h) = (p.sps.w, p.sps.h);
    let split = if log == p.sps.cb { false } else if x + n <= w && y + n <= h {
        let deeper = |a: bool, i: usize| (a && p.md[i] >> 6 > depth as u8) as usize;
        let (l, t) = (avail(p, s, (x, y), x as i32 - 1, y as i32), avail(p, s, (x, y), x as i32, y as i32 - 1));
        let k = deeper(l, if l { p.i((x >> 2) - 1, y >> 2) } else { 0 }) + deeper(t, if t { p.i(x >> 2, (y >> 2) - 1) } else { 0 });
        s.c.bit(SPLIT_CU + k) == 1
    } else { true };
    // here begins a group of blocks for which the quantiser is guessed together
    if let Some(d) = s.pps.delta { if log + d >= p.sps.ctb {
        let m = (1 << p.sps.ctb) - 1;
        let a = if x & m != 0 { p.qp[p.i((x >> 2) - 1, y >> 2)] as i32 } else { s.prev };
        let b = if y & m != 0 { p.qp[p.i(x >> 2, (y >> 2) - 1)] as i32 } else { s.prev };
        s.base = (a + b + 1) >> 1;
        s.qp = s.base;
        s.told = false;
    } }
    if split {
        let k = n / 2;
        for (dx, dy) in [(0, 0), (k, 0), (0, k), (k, k)] { if x + dx < w && y + dy < h { tree(p, s, x + dx, y + dy, log - 1, depth + 1)?; } }
        return Some(());
    }
    block(p, s, x, y, log, depth)
}
/// A coding block while it is being decoded
struct Cu { x: usize, y: usize, log: u32, intra: bool, raw: bool, /* four parts with a mode each */ four: bool, modes: [u8; 4], cmode: u8, /* how often the transform may be divided, and if it has to be once */ depth: u32, must: bool }
/// How a block of motion is cut in two: at which quarter, and is the cut upright. (4, _): not at all; (0, _): in four
type Cut = (usize, bool);
fn block(p: &mut Pic, s: &mut Slice, x: usize, y: usize, log: u32, depth: u32) -> Option<()> {
    let n = 1usize << log;
    let (n4, w4, at) = (n >> 2, p.w4, p.i(x >> 2, y >> 2));
    let raw = s.pps.bypass && s.c.bit(BYPASS) == 1;
    let mut u = Cu { x, y, log, intra: true, raw, four: false, modes: [1; 4], cmode: 1, depth: 0, must: false };
    let keep = if raw { RAW } else { 0 };
    if s.h.kind != 2 {
        let near = |f: &dyn Fn(usize) -> bool| { let mut k = 0; if avail(p, s, (x, y), x as i32 - 1, y as i32) && f(p.i((x >> 2) - 1, y >> 2)) { k += 1; } if avail(p, s, (x, y), x as i32, y as i32 - 1) && f(p.i(x >> 2, (y >> 2) - 1)) { k += 1; } k };
        let k = near(&|i| p.fl[i] & SKIP != 0);
        if s.c.bit(SKIP_FLAG + k) == 1 {
            fill(&mut p.fl, w4, at, n4, n4, SKIP | keep);
            fill(&mut p.md, w4, at, n4, n4, 1 | (depth as u8) << 6);
            mark(p, s, x, y, n, n, LEFT_T, TOP_T);
            part(p, s, &u, x, y, n, n, 0, (4, false), true, depth)?;
            fill(&mut p.qp, w4, at, n4, n4, s.qp as i8);
            s.prev = s.qp;
            return Some(());
        }
        u.intra = s.c.bit(PRED_MODE) == 1;
    }
    let mut cut: Cut = (4, false);
    let small = log == p.sps.cb;
    if u.intra { if small { u.four = s.c.bit(PART_MODE) == 0; } }
    else if s.c.bit(PART_MODE) == 0 {
        let flat = s.c.bit(PART_MODE + 1) == 1;
        cut = if small { if flat || log == 3 || s.c.bit(PART_MODE + 2) == 1 { (2, !flat) } else { (0, false) } }
            else if !p.sps.amp || s.c.bit(PART_MODE + 3) == 1 { (2, !flat) }
            else { (if s.c.raw() == 0 { 1 } else { 3 }, !flat) };
    }
    fill(&mut p.fl, w4, at, n4, n4, if u.intra { INTRA | keep } else { keep });
    let mut coded = true;
    if u.intra {
        if s.h.kind != 2 || p.keep { fill(&mut p.mv, w4, at, n4, n4, STILL); }
        if let (Some((bl, bc, lo, hi, smooth)), false) = (p.sps.pcm, u.four) { if log >= lo && log <= hi && s.c.last() {
            fill(&mut p.md, w4, at, n4, n4, 1 | (depth as u8) << 6);
            if !smooth { fill(&mut p.fl, w4, at, n4, n4, INTRA | RAW); }
            mark(p, s, x, y, n, n, LEFT_T, TOP_T);
            let mut b = Bits::plain(s.c.bytes((n * n * bl as usize + n * n / 2 * bc as usize).div_ceil(8))?);
            for c in 0..3 { let k = (c > 0) as usize; let (o, st) = p.f.plane(c); let l = if c == 0 { bl } else { bc }; for r in 0..n >> k { for q in &mut p.f.px[o + ((y >> k) + r) * st + (x >> k)..][..n >> k] { *q = (b.u(l) << (8 - l)) as u8; } } }
            fill(&mut p.qp, w4, at, n4, n4, s.qp as i8);
            s.prev = s.qp;
            return Some(());
        } }
        modes(p, s, &mut u, depth);
        u.depth = p.sps.depth[1] + u.four as u32;
    } else {
        fill(&mut p.md, w4, at, n4, n4, 1 | (depth as u8) << 6);
        let mut merged = false;
        let (h, q) = (n / 2, n / 4);
        match cut {
            (4, _) => merged = part(p, s, &u, x, y, n, n, 0, cut, false, depth)?,
            (0, _) => for (i, (dx, dy)) in [(0, 0), (h, 0), (0, h), (h, h)].into_iter().enumerate() { part(p, s, &u, x + dx, y + dy, h, h, i, cut, false, depth)?; },
            (k, true) => { part(p, s, &u, x, y, k * q, n, 0, cut, false, depth)?; part(p, s, &u, x + k * q, y, n - k * q, n, 1, cut, false, depth)?; }
            (k, false) => { part(p, s, &u, x, y, n, k * q, 0, cut, false, depth)?; part(p, s, &u, x, y + k * q, n, n - k * q, 1, cut, false, depth)?; }
        }
        coded = merged || s.c.bit(ROOT_CBF) == 1;
        u.depth = p.sps.depth[0];
        u.must = u.depth == 0 && cut.0 != 4;
    }
    if coded { transform(p, s, &u, x, y, x, y, log, 0, 0, [true; 2])?; } else { mark(p, s, x, y, n, n, LEFT_T, TOP_T); }
    fill(&mut p.qp, w4, at, n4, n4, s.qp as i8);
    s.prev = s.qp;
    Some(())
}
/// A block of the transform or of the motion begins here: remember its left and upper edge for the filter.
fn mark(p: &mut Pic, s: &Slice, x: usize, y: usize, w: usize, h: usize, left: u8, top: u8) {
    if s.h.off { return; }
    let m = (1 << p.sps.ctb) - 1;
    let i = p.i(x >> 2, y >> 2);
    if x & 7 == 0 && (x & m != 0 || s.cross[0]) { for r in 0..h >> 2 { p.fl[i + r * p.w4] |= left; } }
    if y & 7 == 0 && (y & m != 0 || s.cross[1]) { for f in &mut p.fl[i..i + (w >> 2)] { *f |= top; } }
}

// ---- intra prediction ----
/// The directions of an intra block: three likely ones from the neighbours, or one of the others
fn modes(p: &mut Pic, s: &mut Slice, u: &mut Cu, depth: u32) {
    let k = if u.four { 4 } else { 1 };
    let n = (1usize << u.log) >> u.four as usize;
    let mut likely = [false; 4];
    for l in &mut likely[..k] { *l = s.c.bit(PREV_INTRA) == 1; }
    for i in 0..k {
        let (x, y) = (u.x + (i & 1) * n, u.y + (i >> 1) * n);
        let l = if avail(p, s, (x, y), x as i32 - 1, y as i32) { p.md[p.i((x >> 2) - 1, y >> 2)] & 63 } else { 1 };
        // not from another row of units, so that nobody has to remember that
        let t = if y & ((1 << p.sps.ctb) - 1) != 0 && avail(p, s, (x, y), x as i32, y as i32 - 1) { p.md[p.i(x >> 2, (y >> 2) - 1)] & 63 } else { 1 };
        let mut c = if l == t { if l < 2 { [0, 1, 26] } else { [l, 2 + (l + 29) % 32, 2 + (l - 1) % 32] } } else { [l, t, if l != 0 && t != 0 { 0 } else if l != 1 && t != 1 { 1 } else { 26 }] };
        let m = if likely[i] { c[s.c.ones(2) as usize] } else { let mut m = s.c.raws(5) as u8; c.sort(); for c in c { m += (m >= c) as u8; } m };
        u.modes[i] = m;
        let a = p.i(x >> 2, y >> 2);
        fill(&mut p.md, p.w4, a, n >> 2, n >> 2, m | (depth as u8) << 6);
    }
    u.cmode = u.modes[0];
    if s.c.bit(CHROMA_MODE) == 1 { let m = [0, 26, 10, 1][s.c.raws(2) as usize]; u.cmode = if m == u.modes[0] { 34 } else { m }; }
}
/// Predict a block of a plane from the samples around it; (x, y): its place in the picture, `log`: its size in the plane
fn intra(p: &mut Pic, s: &Slice, c: usize, x: usize, y: usize, log: u32, mode: u8) {
    let (n, k) = (1usize << log, (c > 0) as usize);
    let big = n << k;
    let (o, st) = p.f.plane(c);
    let here = o + (y >> k) * st + (x >> k);
    let (xi, yi) = (x as i32, y as i32);
    let have = |dx: i32, dy: i32| avail(p, s, (x, y), xi + dx, yi + dy);
    let b = big as i32;
    // the samples in one line, from below left over the corner to above right
    let mut e = [128u8; 129];
    let below = if have(-1, b) { (p.sps.h - y - big).min(big) >> k } else { 0 };
    let after = if have(b, -1) { (p.sps.w - x - big).min(big) >> k } else { 0 };
    let (left, top, corner) = (have(-1, 0), have(0, -1), have(-1, -1));
    // the row above is as it was before the filters
    let edge = y & ((1 << p.sps.ctb) - 1) == 0 && p.lay.cols == 1;
    let mut parts: [(usize, usize, bool); 64] = [(0, 0, false); 64];
    let mut np = 0;
    let mut add = |a: usize, b: usize, ok: bool| if a < b { parts[np] = (a, b, ok); np += 1; };
    if !s.pps.constrained {
        add(0, n - below, false); add(n - below, n, true); add(n, 2 * n, left); add(2 * n, 2 * n + 1, corner); add(2 * n + 1, 3 * n + 1, top); add(3 * n + 1, 3 * n + 1 + after, true); add(3 * n + 1 + after, 4 * n + 1, false);
    } else {
        // only what is intra itself counts: 4x4 for 4x4
        let u = 4 >> k;
        let is = |x: usize, y: usize| p.fl[p.i(x >> 2, y >> 2)] & INTRA != 0;
        for i in 0..2 * n / u { let r = 2 * n - (i + 1) * u; let ok = if r >= n { r - n < below } else { left }; add(i * u, (i + 1) * u, ok && is(x - 1, y + (r << k))); }
        add(2 * n, 2 * n + 1, corner && is(x - 1, y - 1));
        for i in 0..2 * n / u { let q = i * u; let ok = if q >= n { q - n < after } else { top }; add(2 * n + 1 + q, 2 * n + 1 + q + u, ok && is(x + (q << k), y - 1)); }
    }
    let d: &[u8] = &p.f.px;
    let first = parts[..np].iter().position(|a| a.2);
    if first.is_some() {
        for &(a, b, ok) in &parts[..np] {
            if !ok { continue; }
            if a < 2 * n { for i in a..b { e[i] = d[here + (2 * n - 1 - i) * st - 1]; } }
            else {
                let from = if a == 2 * n { (x >> k) - 1 } else { (x >> k) + a - (2 * n + 1) };
                let row = if edge { &p.top[c][from..] } else { &d[o + ((y >> k) - 1) * st + from..] };
                e[a..b].copy_from_slice(&row[..b - a]);
            }
        }
        // what is missing looks like its neighbour
        let f = first.unwrap();
        let a = parts[f].0;
        let v = e[a];
        e[..a].fill(v);
        for &(a, b, ok) in &parts[f..np] { if !ok { let v = e[a - 1]; e[a..b].fill(v); } }
    }
    px::intra(&mut p.f.px, here, st, log, mode, &mut e, c == 0, p.sps.strong);
}

// ---- transform ----
fn transform(p: &mut Pic, s: &mut Slice, u: &Cu, x: usize, y: usize, xb: usize, yb: usize, log: u32, depth: u32, blk: usize, up: [bool; 2]) -> Option<()> {
    let split = if log <= p.sps.tb_max && log > p.sps.tb && depth < u.depth && !(u.four && depth == 0) { s.c.bit(SPLIT_TU + 5 - log as usize) == 1 } else { log > p.sps.tb_max || (u.four || u.must) && depth == 0 };
    let mut cbf = up;
    if log > 2 { for c in &mut cbf { *c = *c && s.c.bit(CBF_CHROMA + depth as usize) == 1; } } else if depth == 0 { cbf = [false; 2]; }
    if split {
        if log < 3 { return None; }
        let h = 1 << (log - 1);
        for (i, (dx, dy)) in [(0, 0), (h, 0), (0, h), (h, h)].into_iter().enumerate() { transform(p, s, u, x + dx, y + dy, x, y, log - 1, depth + 1, i, cbf)?; }
        return Some(());
    }
    let luma = if u.intra || depth > 0 || cbf[0] || cbf[1] { s.c.bit(CBF_LUMA + (depth == 0) as usize) == 1 } else { true };
    let n = 1usize << log;
    mark(p, s, x, y, n, n, LEFT_T, TOP_T);
    if luma || cbf[0] || cbf[1] {
        if s.pps.delta.is_some() && !s.told {
            let mut v = if s.c.bit(QP_DELTA) == 1 { 1 } else { 0 };
            if v == 1 { while v < 5 && s.c.bit(QP_DELTA + 1) == 1 { v += 1; } }
            if v == 5 { v += s.c.golomb(0).min(99) as i32; }
            if v != 0 && s.c.raw() == 1 { v = -v; }
            s.told = true;
            s.qp = (s.base + v).rem_euclid(52);
        }
    }
    if luma { let a = p.i(x >> 2, y >> 2); for r in 0..n >> 2 { for f in &mut p.fl[a + r * p.w4..][..n >> 2] { *f |= CODED; } } }
    let mode = u.modes[if u.four { let h = 1 << (u.log - 1); (x >= u.x + h) as usize + 2 * (y >= u.y + h) as usize } else { 0 }];
    if u.intra { intra(p, s, 0, x, y, log, mode); }
    if luma { residue(p, s, u, 0, x, y, log, mode)?; }
    // the chroma of four small blocks comes with the last of them
    let (cx, cy, cl) = if log > 2 { (x, y, log - 1) } else if blk == 3 { (xb, yb, 2) } else { return Some(()) };
    for c in 1..3 {
        if u.intra { intra(p, s, c, cx, cy, cl, u.cmode); }
        if cbf[c - 1] { residue(p, s, u, c, cx, cy, cl, u.cmode)?; }
    }
    Some(())
}
/// Read the coefficients of a block and add what they mean.
fn residue(p: &mut Pic, s: &mut Slice, u: &Cu, c: usize, x: usize, y: usize, log: u32, mode: u8) -> Option<()> {
    let k = (c > 0) as usize;
    let skip = s.pps.tskip && !u.raw && log == 2 && s.c.bit(TSKIP + k) == 1;
    let scan = if u.intra && (log == 2 || log == 3 && c == 0) { match mode { 6..=14 => 2, 22..=30 => 1, _ => 0 } } else { 0 };
    let q = if c == 0 { s.qp } else { chroma_qp((s.qp + s.h.cqp[c - 1]).clamp(0, 57)) };
    let sps = p.sps.clone();
    let lists = if sps.lists.is_some() { s.pps.lists.as_ref().or(sps.lists.as_ref()) } else { None };
    let b = entropy::Block { log, chroma: c > 0, scan, hide: s.pps.hide && !u.raw, scale: STEP[q as usize % 6] << (q / 6), raw: u.raw, list: lists.map(|l| { let l = &l.0[log as usize - 2][c + if u.intra { 0 } else { 3 }]; (&l.0, l.1) }) };
    let co = &mut s.co.co;
    let (w, h) = entropy::residual(&mut s.c, &b, co)?;
    let (o, st) = p.f.plane(c);
    let at = o + (y >> k) * st + (x >> k);
    px::add(&mut p.f.px, at, st, log, co, w, h, if u.raw { px::Way::Raw } else if skip { px::Way::Skip } else if log == 2 && c == 0 && u.intra { px::Way::Sine } else { px::Way::Cosine });
    Some(())
}

// ---- motion ----
/// One part of a block that has a motion of its own. Is it said to be that of a neighbour?
fn part(p: &mut Pic, s: &mut Slice, u: &Cu, x: usize, y: usize, w: usize, h: usize, i: usize, cut: Cut, skip: bool, depth: u32) -> Option<bool> {
    let merge = skip || s.c.bit(MERGE_FLAG) == 1;
    let a = At { u: (u.x, u.y, 1 << u.log), x, y, w, h, i, cut };
    let mut m;
    if merge {
        let k = if s.h.merge > 1 && s.c.bit(MERGE_IDX) == 1 { 1 + s.c.ones(s.h.merge as u32 - 2) as usize } else { 0 };
        m = merged(p, s, a, k);
        // the smallest blocks come from one picture only
        if w + h == 12 && m.rf[0] >= 0 && m.rf[1] >= 0 { m.rf[1] = -1; m.id[1] = 255; m.mv[1] = [0; 2]; }
    } else {
        // 0: the first list, 1: the second, 2: both
        let lists = if s.h.kind == 1 { 0 } else if w + h != 12 && s.c.bit(INTER_IDC + depth as usize) == 1 { 2 } else { s.c.bit(INTER_IDC + 4) };
        m = STILL;
        for l in 0..2 {
            if lists != 2 && lists != l as u32 { continue; }
            let most = s.h.nref[l] as u32 - 1;
            let mut r = 0;
            while r < most && r < 2 && s.c.bit(REF_IDX + r as usize) == 1 { r += 1; }
            if r == 2 { r += s.c.ones(most - 2); }
            let d = if l == 1 && s.h.mvd0 && lists == 2 { [0; 2] } else { difference(&mut s.c) };
            let second = s.c.bit(MVP) == 1;
            let g = guess(p, s, &a, l, r as usize, second);
            m.mv[l] = [g[0].wrapping_add(d[0]), g[1].wrapping_add(d[1])];
            m.rf[l] = r as i8;
            m.id[l] = s.refs[l][r as usize].id;
        }
    }
    let at = p.i(x >> 2, y >> 2);
    fill(&mut p.mv, p.w4, at, w >> 2, h >> 2, m);
    if i > 0 { mark(p, s, x, y, w, h, if x > u.x { LEFT_P } else { 0 }, if y > u.y { TOP_P } else { 0 }); }
    predict(p, s, &m, x, y, w, h);
    Some(merge)
}
fn difference(c: &mut Cabac) -> [i16; 2] {
    let a = [c.bit(MVD0), c.bit(MVD0)];
    let b = [a[0] == 1 && c.bit(MVD1) == 1, a[1] == 1 && c.bit(MVD1) == 1];
    std::array::from_fn(|i| { if a[i] == 0 { return 0; } let v = if b[i] { c.golomb(1).wrapping_add(2) as i32 } else { 1 }; (if c.raw() == 1 { v.wrapping_neg() } else { v }) as i16 })
}
/// Where a part is: its block, and which part of it
#[derive(Clone, Copy)]
struct At { u: (usize, usize, usize), x: usize, y: usize, w: usize, h: usize, i: usize, cut: Cut }
impl At {
    /// The motion of a neighbour
    fn look(&self, p: &Pic, s: &Slice, x: i32, y: i32) -> Option<Mv> {
        let (ux, uy, n) = self.u;
        let inside = x >= ux as i32 && y >= uy as i32 && x < (ux + n) as i32 && y < (uy + n) as i32;
        if inside { if self.cut.0 == 0 && self.i == 1 && y >= (uy + self.h) as i32 && x < (ux + self.w) as i32 { return None; } }
        else if !avail(p, s, (self.x, self.y), x, y) { return None; }
        let i = p.i(x as usize >> 2, y as usize >> 2);
        if p.fl[i] & INTRA != 0 { return None; }
        Some(p.mv[i])
    }
}
/// Motion number `want` of the list of those that neighbours in space and time have
fn merged(p: &Pic, s: &Slice, a: At, want: usize) -> Mv {
    let lv = s.pps.merge;
    // all parts of a small block share one list if units are to be decoded at the same time
    let a = if lv > 2 && a.u.2 == 8 { At { u: a.u, x: a.u.0, y: a.u.1, w: 8, h: 8, i: 0, cut: (4, false) } } else { a };
    let (x, y, w, h) = (a.x as i32, a.y as i32, a.w as i32, a.h as i32);
    let look = |nx: i32, ny: i32| if x >> lv == nx >> lv && y >> lv == ny >> lv { None } else { a.look(p, s, nx, ny) };
    let mut l = [STILL; 6];
    let mut n = 0;
    let half = a.i == 1 && !matches!(a.cut.0, 0 | 4);
    let a1 = if half && a.cut.1 { None } else { look(x - 1, y + h - 1) };
    if let Some(m) = a1 { l[n] = m; n += 1; }
    let b1 = if half && !a.cut.1 { None } else { look(x + w - 1, y - 1) };
    if let Some(m) = b1 { if a1 != b1 { l[n] = m; n += 1; } }
    if n > want { return l[want]; }
    let b0 = look(x + w, y - 1);
    if let Some(m) = b0 { if b0 != b1 { l[n] = m; n += 1; } }
    let a0 = look(x - 1, y + h);
    if let Some(m) = a0 { if a0 != a1 { l[n] = m; n += 1; } }
    if n < 4 { let b2 = look(x - 1, y - 1); if let Some(m) = b2 { if b2 != a1 && b2 != b1 { l[n] = m; n += 1; } } }
    if n > want { return l[want]; }
    let most = s.h.merge;
    let two = s.h.kind == 0;
    if n < most {
        let mut m = STILL;
        for k in 0..1 + two as usize { if let Some(v) = past(p, s, &a, k, 0) { m.mv[k] = v; m.rf[k] = 0; m.id[k] = s.refs[k][0].id; } }
        if m.rf != [-1; 2] { l[n] = m; n += 1; }
    }
    if n > want { return l[want]; }
    if two && n > 1 && n < most {
        // the first half of one and the second half of another
        let k = n;
        for (i, j) in [(0, 1), (1, 0), (0, 2), (2, 0), (1, 2), (2, 1), (0, 3), (3, 0), (1, 3), (3, 1), (2, 3), (3, 2)].into_iter().take(k * (k - 1)) {
            let (a, b) = (l[i], l[j]);
            if a.rf[0] >= 0 && b.rf[1] >= 0 && (a.id[0] != b.id[1] || a.mv[0] != b.mv[1]) {
                l[n] = Mv { mv: [a.mv[0], b.mv[1]], rf: [a.rf[0], b.rf[1]], id: [a.id[0], b.id[1]] };
                n += 1;
                if n == most { break; }
            }
        }
    }
    if n > want { return l[want]; }
    // no motion, from one picture after the other
    let refs = if two { s.h.nref[0].min(s.h.nref[1]) } else { s.h.nref[0] };
    let r = if want - n < refs { want - n } else { 0 };
    let mut m = STILL;
    for k in 0..1 + two as usize { m.rf[k] = r as i8; m.id[k] = s.refs[k][r].id; }
    m
}
/// A vector over `td` pictures, stretched to `tb`
fn stretch(v: [i16; 2], td: i32, tb: i32) -> [i16; 2] {
    let (td, tb) = (td.clamp(-128, 127), tb.clamp(-128, 127));
    if td == 0 { return v; }
    let f = ((tb * ((16384 + (td.abs() >> 1)) / td) + 32) >> 6).clamp(-4096, 4095);
    v.map(|v| { let m = f * v as i32; (m.signum() * ((m.abs() + 127) >> 8)).clamp(-32768, 32767) as i16 })
}
/// The motion that a finished picture has at the same place, or a little below right of it
fn past(p: &Pic, s: &Slice, a: &At, l: usize, r: usize) -> Option<[i16; 2]> {
    let col = s.col.as_ref()?;
    let k = col.f.motion.get()?.downcast_ref::<Moves>()?;
    let to = &s.refs[l][r];
    let at = |x: usize, y: usize| -> Option<[i16; 2]> {
        let m = k.mv.get((y >> 4) * k.w + (x >> 4))?;
        let from = match (m.rf[0] >= 0, m.rf[1] >= 0) { (false, false) => return None, (false, true) => 1, (true, false) => 0, _ => if s.past { l } else { s.h.col.0 as usize } };
        let (poc, long) = *k.ids.get(m.id[from] as usize)?;
        if long != to.long { return None; }
        let (td, tb) = (col.f.poc.wrapping_sub(poc), s.poc.wrapping_sub(to.poc));
        Some(if long || td == tb { m.mv[from] } else { stretch(m.mv[from], td, tb) })
    };
    let (x, y) = (a.x + a.w, a.y + a.h);
    if y >> p.sps.ctb == a.y >> p.sps.ctb && y < p.sps.h && x < p.sps.w { if let Some(v) = at(x, y) { return Some(v); } }
    at(a.x + a.w / 2, a.y + a.h / 2)
}
/// Guess a vector into picture `r` of list `l`: the first or the second of what the neighbours suggest.
fn guess(p: &Pic, s: &Slice, a: &At, l: usize, r: usize, second: bool) -> [i16; 2] {
    let (x, y, w, h) = (a.x as i32, a.y as i32, a.w as i32, a.h as i32);
    let to = &s.refs[l][r];
    let same = |m: &Mv| [l, 1 - l].into_iter().find(|k| m.rf[*k] >= 0 && m.id[*k] == to.id).map(|k| m.mv[k]);
    let other = |m: &Mv| [l, 1 - l].into_iter().find(|k| m.rf[*k] >= 0 && p.ids[m.id[*k] as usize].1 == to.long).map(|k| { let (poc, long) = p.ids[m.id[k] as usize]; if long || m.id[k] == to.id { m.mv[k] } else { stretch(m.mv[k], s.poc.wrapping_sub(poc), s.poc.wrapping_sub(to.poc)) } });
    let left = [a.look(p, s, x - 1, y + h), a.look(p, s, x - 1, y + h - 1)];
    let above = [a.look(p, s, x + w, y - 1), a.look(p, s, x + w - 1, y - 1), a.look(p, s, x - 1, y - 1)];
    let mut va = left.iter().flatten().find_map(same).or_else(|| left.iter().flatten().find_map(other));
    let mut vb = above.iter().flatten().find_map(same);
    if left.iter().all(|m| m.is_none()) {
        if vb.is_some() { va = vb; }
        vb = above.iter().flatten().find_map(other);
    }
    let mut c = [[0; 2]; 3];
    let mut n = 0;
    if let Some(v) = va { c[n] = v; n += 1; }
    if let Some(v) = vb { if va != vb { c[n] = v; n += 1; } }
    if n < 2 && second as usize >= n { if let Some(v) = past(p, s, a, l, r) { c[n] = v; } }
    c[second as usize]
}
/// Fetch the samples that a motion points at.
fn predict(p: &mut Pic, s: &mut Slice, m: &Mv, x: usize, y: usize, w: usize, h: usize) {
    let size = (p.sps.w as i32, p.sps.h as i32);
    let Room { a, b, .. } = &mut *s.co;
    for c in 0..3 {
        let k = (c > 0) as usize;
        let (x, y, w, h) = (x >> k, y >> k, w >> k, h >> k);
        let (o, st) = p.f.plane(c);
        let at = o + y * st + x;
        let both = m.rf[0] >= 0 && m.rf[1] >= 0;
        let get = |l: usize, d: &mut [i16; 4096]| px::fetch(d, &s.refs[l][m.rf[l] as usize].f, c, size, x as i32, y as i32, m.mv[l], w, h);
        let l = (m.rf[0] < 0) as usize;
        if !both && !s.h.weighted && px::copy(&mut p.f.px, at, &s.refs[l][m.rf[l] as usize].f, c, size, x as i32, y as i32, m.mv[l], w, h) { continue; }
        get(l, a);
        if both { get(1, b); }
        let d = &mut p.f.px[at..];
        if s.h.weighted {
            let log = s.h.log[k] + 6;
            let wt = |l: usize| { let w = &s.wt[l][m.rf[l] as usize]; (w.w[c], w.o[c]) };
            if both { let (p, q) = (wt(0), wt(1)); px::weigh2(d, st, a, b, w, h, log, [p.0, q.0], p.1 + q.1); } else { let v = wt(l); px::weigh(d, st, a, w, h, log, v.0, v.1); }
        } else if both { px::mean(d, st, a, b, w, h); } else { px::put(d, st, a, w, h); }
    }
}
