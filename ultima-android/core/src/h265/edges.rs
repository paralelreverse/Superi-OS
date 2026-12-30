//! The two filters after a picture is made: the first smooths the edges of blocks, the second (SAO) adds small numbers to samples.
use super::pixels as px;
use super::tables::*;
use super::*;

/// Do two blocks of 4x4 come from different places?
fn moved(a: &Mv, b: &Mv) -> bool {
    let far = |x: [i16; 2], y: [i16; 2]| (x[0] as i32 - y[0] as i32).unsigned_abs() >= 4 || (x[1] as i32 - y[1] as i32).unsigned_abs() >= 4;
    // what is not used has no motion, and 255 for its picture
    let straight = a.id == b.id && !far(a.mv[0], b.mv[0]) && !far(a.mv[1], b.mv[1]);
    !(straight || a.id[0] == b.id[1] && a.id[1] == b.id[0] && !far(a.mv[0], b.mv[1]) && !far(a.mv[1], b.mv[0]))
}
/// How strongly the edge before block `q` is smoothed, 0 to 2
fn strength(p: &Pic, q: usize, o: usize, whole: bool) -> i32 {
    let f = p.fl[q] | p.fl[o];
    if f & INTRA != 0 { 2 } else if whole && f & CODED != 0 { 1 } else { moved(&p.mv[q], &p.mv[o]) as i32 }
}
/// Smooth the edges in a row of units, and that to the row above: first all upright ones, then the others.
pub fn smooth_row(p: &mut Pic, y: usize) {
    let log = p.sps.ctb;
    let (w4, h4) = (p.sps.w >> 2, p.sps.h >> 2);
    let k = log - 2;
    let lines = y << k..((y + 1) << k).min(h4);
    if p.sl[y * p.cw..][..p.cw].iter().all(|s| *s == LOST || p.par[*s as usize].off) { return; }
    let planes = [p.f.plane(0), p.f.plane(1), p.f.plane(2)];
    for upright in [true, false] {
        let (whole, any) = if upright { (LEFT_T, LEFT_T | LEFT_P) } else { (TOP_T, TOP_T | TOP_P) };
        for y4 in lines.clone().step_by(if upright { 1 } else { 2 }) {
            let row = p.i(0, y4);
            let up = if upright || y4 == 0 { 0 } else { p.i(0, y4 - 1) };
            for x4 in (0..w4).step_by(if upright { 2 } else { 1 }) {
                let q = row + x4;
                if p.fl[q] & any == 0 { continue; }
                let o = if upright { q - 1 } else { up + x4 };
                let bs = strength(p, q, o, p.fl[q] & whole != 0);
                if bs == 0 { continue; }
                let par = p.par[p.sl[(y4 >> k) * p.cw + (x4 >> k)] as usize];
                let qp = (p.qp[q] as i32 + p.qp[o] as i32 + 1) >> 1;
                let keep = (p.fl[o] & RAW != 0, p.fl[q] & RAW != 0);
                let (b, t) = (BETA[(qp + par.beta).clamp(0, 51) as usize] as i32, TC[(qp + 2 * (bs - 1) + par.tc).clamp(0, 53) as usize] as i32);
                let st = planes[0].1;
                let (across, along) = if upright { (1, st) } else { (st, 1) };
                if b != 0 && t != 0 { luma(&mut p.f.px, y4 * 4 * st + x4 * 4, across, along, b, t, keep); }
                if bs == 2 && if upright { x4 } else { y4 } & 3 == 0 {
                    for c in 0..2 {
                        let t = TC[(chroma_qp(qp + par.cqp[c]) + 2 + par.tc).clamp(0, 53) as usize] as i32;
                        let (o, st) = planes[c + 1];
                        let (across, along) = if upright { (1, st) } else { (st, 1) };
                        if t != 0 { chroma(&mut p.f.px, o + y4 * 2 * st + x4 * 2, across, along, t, keep); }
                    }
                }
            }
        }
    }
}
/// Four places along an edge; `a` leads across it, `b` along it. `keep`: a side that stays as it is
fn luma(d: &mut [u8], at: usize, a: usize, b: usize, beta: i32, tc: i32, keep: (bool, bool)) {
    let d = &mut d[at - 4 * a..at + 3 * a + 3 * b + 1];
    // eight samples across the edge, at place k along it
    let s: [[i32; 8]; 4] = std::array::from_fn(|k| std::array::from_fn(|i| d[i * a + k * b] as i32));
    let bend = |k: usize| ((s[k][1] - 2 * s[k][2] + s[k][3]).abs(), (s[k][6] - 2 * s[k][5] + s[k][4]).abs());
    let ((p0, q0), (p3, q3)) = (bend(0), bend(3));
    if p0 + q0 + p3 + q3 >= beta { return; }
    let strong = |k: usize, v: i32| 2 * v < beta >> 2 && (s[k][0] - s[k][3]).abs() + (s[k][7] - s[k][4]).abs() < beta >> 3 && (s[k][3] - s[k][4]).abs() < (5 * tc + 1) >> 1;
    if strong(0, p0 + q0) && strong(3, p3 + q3) {
        for (k, v) in s.iter().enumerate() {
            let [p3, p2, p1, p0, q0, q1, q2, q3] = *v;
            let mut set = |i: usize, n: i32| d[i * a + k * b] = n.clamp(v[i] - 2 * tc, v[i] + 2 * tc) as u8;
            if !keep.0 { set(3, (p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3); set(2, (p2 + p1 + p0 + q0 + 2) >> 2); set(1, (2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3); }
            if !keep.1 { set(4, (p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3); set(5, (p0 + q0 + q1 + q2 + 2) >> 2); set(6, (p0 + q0 + q1 + 3 * q2 + 2 * q3 + 4) >> 3); }
        }
        return;
    }
    let side = (beta + (beta >> 1)) >> 3;
    let (ep, eq) = (p0 + p3 < side, q0 + q3 < side);
    for (k, v) in s.iter().enumerate() {
        let [_, p2, p1, p0, q0, q1, q2, _] = *v;
        let n = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
        if n.abs() >= tc * 10 { continue; }
        let n = n.clamp(-tc, tc);
        let h = tc >> 1;
        let mut set = |i: usize, n: i32| d[i * a + k * b] = px::clip(n);
        if !keep.0 { set(3, p0 + n); if ep { set(2, p1 + ((((p2 + p0 + 1) >> 1) - p1 + n) >> 1).clamp(-h, h)); } }
        if !keep.1 { set(4, q0 - n); if eq { set(5, q1 + ((((q2 + q0 + 1) >> 1) - q1 - n) >> 1).clamp(-h, h)); } }
    }
}
fn chroma(d: &mut [u8], at: usize, a: usize, b: usize, tc: i32, keep: (bool, bool)) {
    let d = &mut d[at - 2 * a..at + a + b + 1];
    for k in 0..2 {
        let v = |i: usize| d[i * a + k * b] as i32;
        let (p1, p0, q0, q1) = (v(0), v(1), v(2), v(3));
        let n = ((((q0 - p0) << 2) + p1 - q1 + 4) >> 3).clamp(-tc, tc);
        if !keep.0 { d[a + k * b] = px::clip(p0 + n); }
        if !keep.1 { d[2 * a + k * b] = px::clip(q0 - n); }
    }
}

/// The second filter, for the lines that the first one will not change any more: it ends eight lines above the end of the row.
pub fn sao_row(p: &mut Pic, y: usize) {
    let log = p.sps.ctb;
    let raw = p.sps.pcm.is_some_and(|x| !x.4) || p.bypass;
    // edges between slices and tiles are like all others
    let calm = p.across_tiles && p.par.iter().all(|p| p.across);
    let mut line = std::mem::take(&mut p.line);
    for c in 0..3 {
        let k = (c > 0) as usize;
        let (o, st) = p.f.plane(c);
        let (w, h, sh) = (p.sps.w >> k, p.sps.h >> k, log - k as u32);
        let late = 8 >> k;
        let mut l = (y << sh).saturating_sub(late);
        let end = if y + 1 == p.ch { h } else { ((y + 1) << sh) - late };
        let mut above = std::mem::take(&mut p.above[c]);
        while l < end {
            let cy = l >> sh;
            let stop = end.min((cy + 1) << sh);
            if p.sao[cy * p.cw..][..p.cw].iter().all(|s| s.kind[c] == 0) { above[..w].copy_from_slice(&p.f.px[o + (stop - 1) * st..][..w]); l = stop; continue; }
            for l in l..stop {
                let at = o + l * st;
                line[..w].copy_from_slice(&p.f.px[at..][..w]);
                for cx in 0..p.cw {
                    let s = p.sao[cy * p.cw + cx];
                    if s.kind[c] == 0 { continue; }
                    let (x0, x1) = (cx << sh, ((cx + 1) << sh).min(w));
                    if s.kind[c] == 1 { px::band(&mut p.f.px[at + x0..at + x1], &line[x0..], s.class[c], &s.off[c]); }
                    else {
                        // the two neighbours of each sample: (dx, dy) and the one opposite. At the sides of the unit they belong to others.
                        let (dx, dy) = [(-1i32, 0i32), (0, -1), (-1, -1), (1, -1)][s.class[c] as usize & 3];
                        let ya = if l == cy << sh { dy } else { 0 };
                        let yb = if l + 1 == (cy + 1) << sh || l + 1 == h { -dy } else { 0 };
                        let fine = calm && cx > 0 && cy > 0 && cx + 1 < p.cw && cy + 1 < p.ch;
                        let ok = |a: bool, b: bool, side: i32| fine || p.open(cx, cy, if a { side } else { 0 }, ya) && p.open(cx, cy, if b { side } else { 0 }, yb);
                        let (first, inner, last) = (ok(dx < 0, dx > 0, -1), ok(false, false, 0), ok(dx > 0, dx < 0, 1));
                        let runs = if inner { [(x0 + !first as usize, x1 - !last as usize), (0, 0)] } else { [(x0, x0 + first as usize), (x1 - last as usize, x1)] };
                        for (from, to) in runs {
                            if from >= to { continue; }
                            let (before, rest) = p.f.px.split_at_mut(at + to);
                            let look = |dx: i32, dy: i32| -> &[u8] { let x = (from as i32 + dx) as usize; match dy { -1 => &above[x..], 0 => &line[x..], _ => &rest[st - to + x..] } };
                            px::edge(&mut before[at + from..], &line[from..], look(dx, dy), look(-dx, -dy), &s.off[c]);
                        }
                    }
                    if raw {
                        let row = p.i(0, (l << k) >> 2);
                        for x in (x0..x1).step_by(4 >> k) { if p.fl[row + ((x << k) >> 2)] & RAW != 0 { p.f.px[at + x..][..4 >> k].copy_from_slice(&line[x..][..4 >> k]); } }
                    }
                }
                std::mem::swap(&mut above, &mut line);
            }
            l = stop;
        }
        p.above[c] = above;
    }
    p.line = line;
}
impl Pic {
    /// Can the second filter look over the edge from unit (x, y) to the one at (dx, dy) of it?
    fn open(&self, x: usize, y: usize, dx: i32, dy: i32) -> bool {
        if (dx, dy) == (0, 0) { return true; }
        let (a, b) = (x as i32 + dx, y as i32 + dy);
        if a < 0 || b < 0 || a >= self.cw as i32 || b >= self.ch as i32 { return false; }
        let (i, j) = (y * self.cw + x, b as usize * self.cw + a as usize);
        let (s, t) = (self.sl[i], self.sl[j]);
        if s == LOST || t == LOST { return true; }
        // the later one of two slices says if their edge may be crossed
        (s == t || self.par[s.max(t) as usize].across) && (self.across_tiles || self.lay.tile[self.lay.ts[i] as usize] == self.lay.tile[self.lay.ts[j] as usize])
    }
}
