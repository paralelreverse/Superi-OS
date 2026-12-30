//! One macroblock: its syntax in both codings, its motion, its samples.
use super::pixels::*;
use super::*;

const BX: [usize; 16] = [0, 1, 0, 1, 2, 3, 2, 3, 0, 1, 0, 1, 2, 3, 2, 3];
const BY: [usize; 16] = [0, 0, 1, 1, 0, 0, 1, 1, 2, 2, 3, 3, 2, 2, 3, 3];
/// Decoding order of the 4x4 blocks, by row and column.
const ORDER: [u8; 16] = [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15];
/// Which lists the partitions of B macroblock types 1 to 21 use: bit 0 list 0, bit 1 list 1.
const B_USE: [(u8, u8); 21] = [(1, 1), (2, 2), (3, 3), (1, 1), (1, 1), (2, 2), (2, 2), (1, 2), (1, 2), (2, 1), (2, 1), (1, 3), (1, 3), (2, 3), (2, 3), (3, 1), (3, 1), (3, 2), (3, 2), (3, 3), (3, 3)];
/// Lists and shape (0 8x8, 1 8x4, 2 4x8, 3 4x4) of B sub-macroblock types.
const B_SUB: [(u8, u8); 13] = [(0, 0), (1, 0), (2, 0), (3, 0), (1, 1), (1, 2), (2, 1), (2, 2), (3, 1), (3, 2), (1, 3), (2, 3), (3, 3)];

/// `i` and `u`: what is known about this macroblock and the one above it is there in `Pic::info`.
struct Mb { m: usize, i: usize, u: usize, x: usize, y: usize, a: bool, b: bool, c: bool, d: bool, nz: [[u8; 5]; 5], nc: [[[u8; 3]; 3]; 2] }
/// What the residual of the macroblock looks like.
#[derive(Default, Clone, Copy)]
struct Res { cbp: u32, t8: bool, i16: bool, intra: bool }

/// None: the stream is broken. Some(false): this was the last macroblock of the slice.
pub fn decode(p: &mut Pic, s: &mut Slice) -> Option<bool> {
    // the coefficients are all zero again afterwards, unless the slice is broken: then it is not used any more
    let mut c = std::mem::take(&mut s.co);
    let co = (&mut c[..]).try_into().unwrap();
    let r = if s.pps.cabac { one::<true>(p, s, co) } else { one::<false>(p, s, co) };
    s.co = c;
    r
}

fn one<const C: bool>(p: &mut Pic, s: &mut Slice, co: &mut [i32; 384]) -> Option<bool> {
    let m = s.mb;
    let mw = p.mw;
    let (x, y) = (m % mw, m / mw);
    let (i, u) = ((y & 1) * mw + x, (y & 1 ^ 1) * mw + x);
    let here = |k: usize| p.info[k].sl == s.num;
    let mut mb = Mb { m, i, u, x, y, a: x > 0 && here(i - 1), b: y > 0 && here(u), c: y > 0 && x + 1 < mw && here(u + 1), d: y > 0 && x > 0 && here(u - 1), nz: [[64; 5]; 5], nc: [[[64; 3]; 3]; 2] };
    let (ta, tb) = (if mb.a { p.info[i - 1].ty } else { 0 }, if mb.b { p.info[u].ty } else { 0 });
    if s.kind != 2 {
        let skip = if C { let c = if s.kind == 0 { 11 } else { 24 }; s.c.bit(c + (mb.a && ta & SKIP == 0) as usize + (mb.b && tb & SKIP == 0) as usize) != 0 } else {
            if s.run < 0 { s.run = s.b.ue() as i32; }
            if s.run > 0 { s.run -= 1; true } else { s.run = -1; false }
        };
        if skip {
            let k = &mut p.info[i];
            k.sl = s.num; k.nz = [0; 24]; k.cbp = 0; k.cpm = 0; k.ipm = [2; 8]; k.qp = s.qp as u8; k.mvd = [[[0; 2]; 8]; 2];
            if s.kind == 0 {
                k.ty = SKIP; k.dir = 0; k.grain = 0;
                let v = skip_vector(p, s, &mb);
                set(p, &mb, 0, 0, 0, 4, 4, 0, s.rid[0][0], v);
                set(p, &mb, 1, 0, 0, 4, 4, -1, 255, [0; 2]);
                inter(p, s, &mb, 0, 0, 4, 4);
            } else {
                k.ty = SKIP | DIRECT; k.dir = 15;
                k.grain = 0;
                let whole = direct(p, s, &mb, 15);
                direct_mc(p, s, &mb, 15, whole);
            }
            s.dqp = false;
            return next::<C>(p, s, true);
        }
    }
    // macroblock type: intra ones are numbered from 100
    let t = if C { cabac_type(s, &mb, ta, tb) } else { let t = s.b.ue() as usize; match s.kind { 2 => t + 100, 0 => if t < 5 { t } else { t + 95 }, _ => if t < 23 { t } else { t + 77 } } };
    if t > 125 { return None; }
    { let k = &mut p.info[i]; k.sl = s.num; k.dir = 0; k.mvd = [[[0; 2]; 8]; 2]; }
    if t == 125 {
        let v = if C { s.c.bytes(384)? } else { s.b.bytes(384)?.to_vec() };
        for (c, n, k) in [(0, 16, 0), (1, 8, 256), (2, 8, 320)] { let (o, st) = p.f.plane(c); for r in 0..n { p.f.px[o + (y * n + r) * st + x * n..][..n].copy_from_slice(&v[k + r * n..][..n]); } }
        { let k = &mut p.info[i]; k.ty = PCM; k.nz = [16; 24]; k.cbp = 0x72f; k.cpm = 0; k.ipm = [2; 8]; k.qp = 0; }
        no_motion(p, &mb);
        s.dqp = false;
        return next::<C>(p, s, false);
    }
    borders(p, s, &mut mb, t >= 100);
    let mut r = Res { intra: t >= 100, ..Default::default() };
    if t >= 100 {
        // which neighbours may be predicted from
        let ok = |on: bool, k: usize| on && (!s.pps.constrained || p.info[k].ty & INTRA != 0);
        let av = (ok(mb.a, i.wrapping_sub(1)), ok(mb.b, u), ok(mb.d, u.wrapping_sub(1)), ok(mb.c, u + 1));
        no_motion(p, &mb);
        let mut modes = [2i8; 16];
        let mut m16 = 0;
        if t == 100 {
            if s.pps.t8 { r.t8 = if C { s.c.bit(399 + (ta & T8 != 0) as usize + (tb & T8 != 0) as usize) } else { s.b.u(1) } != 0; }
            // modes of the neighbours: right column of the left one, bottom row of the upper one
            let side = |on: bool, k: usize, i: usize| -> i8 { if !on { return -1; } let q = &p.info[k]; if q.ty & INTRA != 0 { if q.ty & (INTRA4 | INTRA8) != 0 { q.ipm[i] } else { 2 } } else if s.pps.constrained { -1 } else { 2 } };
            let step = if r.t8 { 4 } else { 1 };
            for k in (0..16).step_by(step) {
                let (bx, by) = (BX[k], BY[k]);
                let l = if bx > 0 { modes[by * 4 + bx - 1] } else { side(mb.a, i.wrapping_sub(1), 4 + by) };
                let u = if by > 0 { modes[by * 4 - 4 + bx] } else { side(mb.b, u, bx) };
                let guess = if l < 0 || u < 0 { 2 } else { l.min(u) };
                let v = if (if C { s.c.bit(68) } else { s.b.u(1) }) != 0 { guess } else {
                    // three bits for the other eight, the lowest one first with CABAC
                    let v = if C { (0..3).fold(0, |v, i| v | s.c.bit(69) << i) } else { s.b.u(3) } as i8;
                    if v < guess { v } else { v + 1 }
                };
                for j in 0..step { modes[BY[k + j] * 4 + BX[k + j]] = v; }
            }
        } else { let v = t - 101; m16 = v as i8 & 3; r.i16 = true; r.cbp = (if v >= 12 { 15 } else { 0 }) | (v as u32 / 4 % 3) << 4; }
        let cm = if C {
            let c = |on: bool, k: usize| (on && p.info[k].ty & INTRA != 0 && p.info[k].cpm != 0) as usize;
            s.c.unary(&CHROMA_MODE, c(mb.a, i.wrapping_sub(1)) + c(mb.b, u), 3)
        } else { s.b.ue() };
        if cm > 3 { return None; }
        let cm = cm as u8;
        p.info[i].ty = if r.i16 { INTRA16 } else if r.t8 { INTRA8 | T8 } else { INTRA4 };
        p.info[i].cpm = cm;
        p.info[i].ipm = [modes[12], modes[13], modes[14], modes[15], modes[3], modes[7], modes[11], modes[15]];
        if !r.i16 { r.cbp = coded_pattern::<C>(p, s, &mb, true)?; }
        residual::<C>(p, s, &mut mb, &mut r, co)?;
        // samples
        let lacks = |m: u8| m == 2 && !av.1 || m == 1 && !av.0 || m == 3 && !(av.0 && av.1 && av.2);
        if lacks(cm) || r.i16 && lacks([2, 1, 0, 3][m16 as usize]) { return None; }
        let (o, st) = p.f.plane(0);
        let o = o + y * 16 * st + x * 16;
        swap_top(p, x, y);
        if r.i16 {
            intra16(&mut p.f.px, o, st, m16, av.0, av.1);
            for k in 0..16 { if co[k * 16] != 0 || p.info[i].nz[BY[k] * 4 + BX[k]] != 0 { add4(&mut p.f.px, o + BY[k] * 4 * st + BX[k] * 4, st, &mut co[k * 16..]); } }
        } else if r.t8 {
            for k in 0..4 {
                let (bx, by) = (k & 1, k >> 1);
                let w = (bx > 0 || av.0, by > 0 || av.1, match k { 0 => av.2, 1 => av.1, 2 => av.0, _ => true }, match k { 0 => av.1, 1 => av.3, 2 => true, _ => false });
                let q = o + by * 8 * st + bx * 8;
                let e = soften(&edges::<8>(&p.f.px, q, st, w), w);
                directional::<8>(&mut p.f.px, q, st, modes[by * 8 + bx * 2], &e, (w.0, w.1));
                if r.cbp >> k & 1 != 0 { add8(&mut p.f.px, q, st, &mut co[k * 64..]); }
            }
        } else {
            for k in 0..16 {
                let (bx, by) = (BX[k], BY[k]);
                let tr = if by == 0 { if bx < 3 { av.1 } else { av.3 } } else { bx < 3 && ORDER[by * 4 - 4 + bx + 1] < k as u8 };
                let w = (bx > 0 || av.0, by > 0 || av.1, if bx > 0 && by > 0 { true } else if bx > 0 { av.1 } else if by > 0 { av.0 } else { av.2 }, tr);
                let q = o + by * 4 * st + bx * 4;
                let e = edges::<4>(&p.f.px, q, st, w);
                directional::<4>(&mut p.f.px, q, st, modes[by * 4 + bx], &e, (w.0, w.1));
                if p.info[i].nz[by * 4 + bx] != 0 { add4(&mut p.f.px, q, st, &mut co[k * 16..]); }
            }
        }
        for c in 1..3 { let (o, st) = p.f.plane(c); intra_chroma(&mut p.f.px, o + y * 8 * st + x * 8, st, cm, av.0, av.1); }
        swap_top(p, x, y);
    } else {
        { let k = &mut p.info[i]; k.cpm = 0; k.ipm = [2; 8]; k.ty = 0; }
        let small = motion::<C>(p, s, &mb, t)?;
        r.cbp = coded_pattern::<C>(p, s, &mb, false)?;
        if r.cbp & 15 != 0 && s.pps.t8 && !small && (s.kind == 0 || t != 0 || s.sps.infer8) { r.t8 = if C { s.c.bit(399 + (ta & T8 != 0) as usize + (tb & T8 != 0) as usize) } else { s.b.u(1) } != 0; }
        if r.t8 { p.info[i].ty |= T8; }
        residual::<C>(p, s, &mut mb, &mut r, co)?;
        let (o, st) = p.f.plane(0);
        let o = o + y * 16 * st + x * 16;
        for k in 0..4 {
            if r.cbp >> k & 1 == 0 { continue; }
            if r.t8 { add8(&mut p.f.px, o + (k >> 1) * 8 * st + (k & 1) * 8, st, &mut co[k * 64..]); }
            else { for j in k * 4..k * 4 + 4 { if p.info[i].nz[BY[j] * 4 + BX[j]] != 0 { add4(&mut p.f.px, o + BY[j] * 4 * st + BX[j] * 4, st, &mut co[j * 16..]); } } }
        }
    }
    if r.cbp >> 4 != 0 { for c in 0..2 { let (o, st) = p.f.plane(1 + c); let o = o + y * 8 * st + x * 8; for k in 0..4 { let q = 256 + c * 64 + k * 16; if co[q] != 0 || p.info[i].nz[16 + c * 4 + k] != 0 { add4(&mut p.f.px, o + (k >> 1) * 4 * st + (k & 1) * 4, st, &mut co[q..]); } } } }
    next::<C>(p, s, false)
}
/// The row above is smoothed already, but prediction wants its last line as it was: exchange the piece that it looks at.
fn swap_top(p: &mut Pic, x: usize, y: usize) {
    if y == 0 { return; }
    for c in 0..3 {
        let (o, st) = p.f.plane(c);
        let n = if c == 0 { 16 } else { 8 };
        let (a, b) = ((x * n).saturating_sub(1), (x * n + n + 8).min(st));
        p.f.px[o + (y * n - 1) * st..][a..b].swap_with_slice(&mut p.top[c][a..b]);
    }
}
fn next<const C: bool>(p: &Pic, s: &mut Slice, skipped: bool) -> Option<bool> {
    s.mb += 1;
    if C { if s.c.over() { return None; } return Some(!s.c.last()); }
    if s.b.over() { return None; }
    let _ = p;
    Some(skipped && s.run > 0 || s.b.more())
}
/// mb_type. Those of intra macroblocks are numbered from 100; in P and B slices they stand behind a prefix (9.3.2.5)
fn cabac_type(s: &mut Slice, mb: &Mb, ta: u8, tb: u8) -> usize {
    let c = &mut s.c;
    // the neighbours that are there and are none of the usual ones (9.3.3.1.1.3)
    let near = |usual: u8| (mb.a && ta & usual == 0) as usize + (mb.b && tb & usual == 0) as usize;
    match s.kind {
        2 => 100 + c.symbol(&TYPE_I, near(INTRA4 | INTRA8)),
        0 => match c.symbol(&TYPE_P, 0) { 5 => 100 + c.symbol(&INTRA_IN_P, 0), t => t },
        _ => match c.symbol(&TYPE_B, near(DIRECT)) { 23 => 100 + c.symbol(&INTRA_IN_B, 0), t => t },
    }
}
/// Coefficient counts around the macroblock.
fn borders(p: &Pic, s: &Slice, mb: &mut Mb, intra: bool) {
    let _ = (s, intra);
    if mb.b { let z = &p.info[mb.u].nz; for i in 0..4 { mb.nz[0][i + 1] = z[12 + i]; } for c in 0..2 { for i in 0..2 { mb.nc[c][0][i + 1] = z[16 + c * 4 + 2 + i]; } } }
    if mb.a { let z = &p.info[mb.i - 1].nz; for i in 0..4 { mb.nz[i + 1][0] = z[i * 4 + 3]; } for c in 0..2 { for i in 0..2 { mb.nc[c][i + 1][0] = z[16 + c * 4 + i * 2 + 1]; } } }
}
/// coded_block_pattern: a bit for each quarter of luma, and above them 0 to 2 for chroma
fn coded_pattern<const C: bool>(p: &Pic, s: &mut Slice, mb: &Mb, intra: bool) -> Option<u32> {
    if !C { let v = s.b.ue() as usize; return Some(*if intra { &CBP_I } else { &CBP_P }.get(v)? as u32); }
    // a macroblock that is not there is like one with all of luma and nothing of chroma
    let (a, b) = (if mb.a { p.info[mb.i - 1].cbp as u32 } else { 15 }, if mb.b { p.info[mb.u].cbp as u32 } else { 15 });
    // the quarters here and those next to them, to the left and above: the context counts the empty ones (9.3.3.1.1.4)
    let mut empty = [[false; 3]; 3];
    for k in 0..2 { empty[0][k + 1] = b >> (2 + k) & 1 == 0; empty[k + 1][0] = a >> (2 * k + 1) & 1 == 0; }
    let mut v = 0;
    for k in 0..4 {
        let (x, y) = (k & 1, k >> 1);
        let on = s.c.bit(73 + empty[y + 1][x] as usize + 2 * empty[y][x + 1] as usize);
        empty[y + 1][x + 1] = on == 0;
        v |= on << k;
    }
    // chroma is unary, and each bin asks whether the neighbours have more than what is known so far
    let (a, b) = (a >> 4 & 3, b >> 4 & 3);
    let mut ch = 0;
    while ch < 2 && s.c.bit(77 + 4 * ch as usize + (a > ch) as usize + 2 * (b > ch) as usize) != 0 { ch += 1; }
    Some(v | ch << 4)
}
/// Quantiser and coefficients, scaled on the way.
fn residual<const C: bool>(p: &mut Pic, s: &mut Slice, mb: &mut Mb, r: &mut Res, co: &mut [i32; 384]) -> Option<()> {
    let (i, u) = (mb.i, mb.u);
    let mut flags = r.cbp as u16;
    if r.cbp == 0 && !r.i16 { let k = &mut p.info[i]; k.nz = [0; 24]; k.cbp = 0; k.qp = s.qp as u8; s.dqp = false; return Some(()); }
    let d = if C {
        // it is -26 to 25 (7.4.5), and these are the numbers up to 52
        let v = s.c.unary(&QP_DELTA, s.dqp as usize, 53);
        if v > 52 { return None; }
        signed(v)
    } else { s.b.se() };
    s.dqp = d != 0;
    s.qp = (s.qp + d + 52 * 2) % 52;
    if s.qp < 0 { return None; }
    p.info[i].qp = s.qp as u8;
    let pps = s.pps.clone();
    let (q6, qr) = (s.qp / 6, (s.qp % 6) as usize);
    let none = |v: u8, i: bool| -> usize { if v == 64 { i as usize } else { (v != 0) as usize } };
    let class = |a: u8, b: u8| -> usize { let n = match (a, b) { (64, 64) => 0, (64, b) => b, (a, 64) => a, _ => (a + b + 1) >> 1 }; match n { 0 | 1 => 0, 2 | 3 => 1, 4..=7 => 2, _ => 4 } };
    let ls = &pps.ls4[if r.intra { 0 } else { 3 }][qr];
    // a neighbour's flag for its DC block
    let side = |on: bool, k: usize, bit: u32| -> usize { if on { (p.info[k].cbp >> bit & 1) as usize } else { r.intra as usize } };
    if r.i16 {
        let mut dc = [0i32; 16];
        let mut any = false;
        if C { let c = side(mb.a, i.wrapping_sub(1), 8) + 2 * side(mb.b, u, 8); if s.c.bit(CATS[0].cbf + c) != 0 { any = true; flags |= 1 << 8; cabac_block(&mut s.c, 0, 16, |i, v| dc[ZZ4[i] as usize] = v); } }
        else { any = cavlc_block(&mut s.b, class(mb.nz[1][0], mb.nz[0][1]), 16, |i, v| dc[ZZ4[i] as usize] = v)? != 0; }
        if any {
            for k in 0..2 { let (a, b) = if k == 0 { (1, 4) } else { (4, 1) }; for i in 0..4 { let g = |j: usize| dc[i * b + j * a]; let (x, y, z, w) = (g(0) + g(1), g(0) - g(1), g(2) + g(3), g(2) - g(3)); let o = [x + z, x - z, y - w, y + w]; for j in 0..4 { dc[i * b + j * a] = o[j]; } } }
            let l = ls[0] as i32;
            for k in 0..16 { let v = dc[BY[k] * 4 + BX[k]] * l; co[k * 16] = if q6 >= 6 { v << (q6 - 6) } else { (v + (1 << (5 - q6))) >> (6 - q6) }; }
        }
    }
    for k in 0..4 {
        if r.cbp >> k & 1 == 0 { for j in k * 4..k * 4 + 4 { mb.nz[BY[j] + 1][BX[j] + 1] = 0; } continue; }
        if r.t8 {
            let l8 = &pps.ls8.0[!r.intra as usize][qr];
            let c = &mut co[k * 64..k * 64 + 64];
            if C { let n = cabac_block(&mut s.c, 5, 64, |i, v| { let z = ZZ8[i] as usize; c[z] = ((v * l8[z] as i32) << q6).wrapping_add(32) >> 6; }); for j in k * 4..k * 4 + 4 { mb.nz[BY[j] + 1][BX[j] + 1] = n.min(16); } }
            else { for j in 0..4 { let b = k * 4 + j; let (bx, by) = (BX[b], BY[b]); let n = cavlc_block(&mut s.b, class(mb.nz[by + 1][bx], mb.nz[by][bx + 1]), 16, |i, v| { let z = ZZ8[i * 4 + j] as usize; c[z] = ((v * l8[z] as i32) << q6).wrapping_add(32) >> 6; })?; mb.nz[by + 1][bx + 1] = n; } }
            continue;
        }
        for j in k * 4..k * 4 + 4 {
            let (bx, by) = (BX[j], BY[j]);
            let (a, b) = (mb.nz[by + 1][bx], mb.nz[by][bx + 1]);
            let c = &mut co[j * 16..j * 16 + 16];
            let first = r.i16 as usize;
            let mut put = |i: usize, v: i32| { let z = ZZ4[i + first] as usize; c[z] = ((v * ls[z] as i32) << q6).wrapping_add(8) >> 4; };
            let n = if C { let t = if r.i16 { 1 } else { 2 }; if s.c.bit(CATS[t].cbf + none(a, r.intra) + 2 * none(b, r.intra)) != 0 { cabac_block(&mut s.c, t, 16 - first, &mut put) } else { 0 } } else { cavlc_block(&mut s.b, class(a, b), 16 - first, &mut put)? };
            mb.nz[by + 1][bx + 1] = n;
        }
    }
    let ch = r.cbp >> 4;
    for c in 0..2 {
        if ch == 0 { mb.nc[c] = [[0; 3]; 3]; continue; }
        let qc = QPC[(s.qp + pps.cqp[c]).clamp(0, 51) as usize] as i32;
        let l = &pps.ls4[if r.intra { 1 } else { 4 } + c][(qc % 6) as usize];
        let mut dc = [0i32; 4];
        let any = if C { let k = side(mb.a, i.wrapping_sub(1), 9 + c as u32) + 2 * side(mb.b, u, 9 + c as u32); let on = s.c.bit(CATS[3].cbf + k) != 0; if on { flags |= 1 << (9 + c); cabac_block(&mut s.c, 3, 4, |i, v| dc[i] = v); } on } else { cavlc_block(&mut s.b, 3, 4, |i, v| dc[i] = v)? != 0 };
        if any { let f = [dc[0] + dc[1] + dc[2] + dc[3], dc[0] - dc[1] + dc[2] - dc[3], dc[0] + dc[1] - dc[2] - dc[3], dc[0] - dc[1] - dc[2] + dc[3]]; for k in 0..4 { co[256 + c * 64 + k * 16] = ((f[k] * l[0] as i32) << (qc / 6)) >> 5; } }
    }
    for c in 0..2 {
        if ch != 2 { for i in 1..3 { for j in 1..3 { mb.nc[c][i][j] = 0; } } continue; }
        let qc = QPC[(s.qp + pps.cqp[c]).clamp(0, 51) as usize] as i32;
        let l = &pps.ls4[if r.intra { 1 } else { 4 } + c][(qc % 6) as usize];
        for k in 0..4 {
            let (bx, by) = (k & 1, k >> 1);
            let (a, b) = (mb.nc[c][by + 1][bx], mb.nc[c][by][bx + 1]);
            let q = &mut co[256 + c * 64 + k * 16..][..16];
            let mut put = |i: usize, v: i32| { let z = ZZ4[i + 1] as usize; q[z] = ((v * l[z] as i32) << (qc / 6)).wrapping_add(8) >> 4; };
            mb.nc[c][by + 1][bx + 1] = if C { if s.c.bit(CATS[4].cbf + none(a, r.intra) + 2 * none(b, r.intra)) != 0 { cabac_block(&mut s.c, 4, 15, &mut put) } else { 0 } } else { cavlc_block(&mut s.b, class(a, b), 15, &mut put)? };
        }
    }
    p.info[i].cbp = flags;
    let z = &mut p.info[i].nz;
    for i in 0..4 { for j in 0..4 { z[i * 4 + j] = mb.nz[i + 1][j + 1]; } }
    for c in 0..2 { for i in 0..2 { for j in 0..2 { z[16 + c * 4 + i * 2 + j] = mb.nc[c][i + 1][j + 1]; } } }
    Some(())
}

// ---- motion ----
/// Set reference and vector of an area given in 4x4 blocks.
#[inline(always)]
fn set(p: &mut Pic, mb: &Mb, l: usize, bx: usize, by: usize, w: usize, h: usize, r: i8, id: u8, v: [i16; 2]) {
    let k = &mut p.info[mb.i];
    for y in by..by + h { k.mv[l][y * 4 + bx..][..w].fill(v); }
    for y in by / 2..(by + h + 1) / 2 { for x in bx / 2..(bx + w + 1) / 2 { k.rf[l][y * 2 + x] = r; k.rid[l][y * 2 + x] = id; } }
}
fn no_motion(p: &mut Pic, mb: &Mb) { let k = &mut p.info[mb.i]; k.mv = [[[0; 2]; 16]; 2]; k.rf = [[-1; 4]; 2]; k.rid = [[255; 4]; 2]; }
/// Reference index and vector next to the macroblock or in it; -2 if there is none.
#[inline(always)]
fn near(p: &Pic, mb: &Mb, l: usize, x: isize, y: isize, order: u8) -> (i8, [i16; 2]) {
    let (ok, i) = if y < 0 { if x < 0 { (mb.d, mb.u.wrapping_sub(1)) } else if x < 4 { (mb.b, mb.u) } else { (mb.c, mb.u + 1) } } else if x < 0 { (mb.a, mb.i.wrapping_sub(1)) } else { (x < 4 && ORDER[(y * 4 + x) as usize] < order, mb.i) };
    if !ok { return (-2, [0; 2]); }
    let k = &p.info[i];
    let b = ((y & 3) * 4 + (x & 3)) as usize;
    (k.rf[l][(b >> 3) * 2 + (b >> 1 & 1)], k.mv[l][b])
}
fn mid(a: i16, b: i16, c: i16) -> i16 { a.max(b).min(a.min(b).max(c)) }
/// The predicted vector of a partition `w` blocks wide. `shape`: 1 upper, 2 lower half; 3 left, 4 right half.
fn predict(p: &Pic, mb: &Mb, l: usize, x: usize, y: usize, w: usize, r: i8, shape: u8) -> [i16; 2] {
    let (x, y) = (x as isize, y as isize);
    let o = ORDER[(y * 4 + x) as usize];
    let a = near(p, mb, l, x - 1, y, 16);
    let b = near(p, mb, l, x, y - 1, 16);
    let mut c = near(p, mb, l, x + w as isize, y - 1, o);
    if c.0 == -2 { c = near(p, mb, l, x - 1, y - 1, 16); }
    match shape { 1 if b.0 == r => return b.1, 2 if a.0 == r => return a.1, 3 if a.0 == r => return a.1, 4 if c.0 == r => return c.1, _ => {} }
    if b.0 == -2 && c.0 == -2 && a.0 != -2 { return a.1; }
    match (a.0 == r, b.0 == r, c.0 == r) { (true, false, false) => a.1, (false, true, false) => b.1, (false, false, true) => c.1, _ => [mid(a.1[0], b.1[0], c.1[0]), mid(a.1[1], b.1[1], c.1[1])] }
}
fn skip_vector(p: &Pic, s: &Slice, mb: &Mb) -> [i16; 2] {
    let _ = s;
    let (a, b) = (near(p, mb, 0, -1, 0, 16), near(p, mb, 0, 0, -1, 16));
    if a.0 == -2 || b.0 == -2 || a == (0, [0; 2]) || b == (0, [0; 2]) { return [0; 2]; }
    predict(p, mb, 0, 0, 0, 4, 0, 0)
}
/// Vector difference. `near`: how large those of the neighbours to the left and above are together. The second half of the answer is its own size, for those that come next.
fn diff<const C: bool>(s: &mut Slice, near: [u32; 2]) -> ([i32; 2], [u8; 2]) {
    if !C { return ([s.b.se(), s.b.se()], [0; 2]); }
    let (mut d, mut size) = ([0; 2], [0; 2]);
    for k in 0..2 {
        let mut v = s.c.unary(&MVD[k], match near[k] { 0..=2 => 0, 3..=32 => 1, _ => 2 }, 9) as i32;
        if v == 9 { v += s.c.beyond(3); }
        // whether it is more than 32 is the last thing that anybody asks
        size[k] = v.min(33) as u8;
        d[k] = if v != 0 && s.c.raw() != 0 { -v } else { v };
    }
    (d, size)
}
/// Read and set the motion of an inter macroblock and predict its samples. Returns
/// whether it has partitions smaller than 8x8.
fn motion<const C: bool>(p: &mut Pic, s: &mut Slice, mb: &Mb, t: usize) -> Option<bool> {
    let i = mb.i;
    let bi = s.kind == 1;
    p.info[i].grain = 0;
    if bi && t == 0 {
        p.info[i].ty = DIRECT; p.info[i].dir = 15;
        let whole = direct(p, s, mb, 15);
        direct_mc(p, s, mb, 15, whole);
        return Some(false);
    }
    let lists = if bi { 2 } else { 1 };
    // partitions: (x, y, w, h, lists, shape, 8x8 number)
    let mut parts: [(usize, usize, usize, usize, u8, u8); 4] = [(0, 0, 4, 4, 1, 0); 4];
    let mut n = 1;
    let mut sub = [(1u8, 0u8); 4];
    let eight = if bi { t == 22 } else { t >= 3 };
    let mut dir = 0u8;
    if eight {
        n = 4;
        for k in 0..4 {
            let v = if C { s.c.symbol(if bi { &SUB_B[..] } else { &SUB_P }, 0) } else { s.b.ue() as usize };
            if bi && v == 0 { dir |= 1 << k; }
            sub[k] = if bi { *B_SUB.get(v)? } else if v < 4 { (1, v as u8) } else { return None };
            parts[k] = ((k & 1) * 2, (k >> 1) * 2, 2, 2, sub[k].0, 0);
        }
        if dir != 0 { direct(p, s, mb, dir); }
        p.info[i].dir = dir;
    } else {
        let (a, b, tall, wide) = if bi { let u = B_USE[t - 1]; (u.0, u.1, t > 3 && t & 1 == 1, t > 3 && t & 1 == 0) } else { (1, 1, t == 2, t == 1) };
        if wide { n = 2; parts[0] = (0, 0, 4, 2, a, 1); parts[1] = (0, 2, 4, 2, b, 2); }
        else if tall { n = 2; parts[0] = (0, 0, 2, 4, a, 3); parts[1] = (2, 0, 2, 4, b, 4); }
        else { parts[0].4 = a; }
    }
    // reference numbers
    let mut refs = [[-1i8; 4]; 2];
    for l in 0..lists {
        // neighbours that count for the context: reference above zero, not derived
        let mut g = [[false; 3]; 3];
        if C {
            if mb.b { let q = &p.info[mb.u]; for i in 0..2 { g[0][i + 1] = q.rf[l][2 + i] > 0 && q.dir >> (2 + i) & 1 == 0; } }
            if mb.a { let q = &p.info[i - 1]; for i in 0..2 { g[i + 1][0] = q.rf[l][i * 2 + 1] > 0 && q.dir >> (i * 2 + 1) & 1 == 0; } }
        }
        for k in 0..n {
            let (x, y, w, h, u, _) = parts[k];
            let mut r = -1i8;
            if u >> l & 1 != 0 {
                r = 0;
                if s.nref[l] > 1 && !(t == 4 && !bi) {
                    let v = if C { s.c.unary(&REF_IDX, g[y / 2 + 1][x / 2] as usize + 2 * g[y / 2][x / 2 + 1] as usize, s.nref[l] as u32) } else { s.b.te(s.nref[l] - 1) };
                    if v as usize >= s.nref[l] { return None; }
                    r = v as i8;
                }
            }
            refs[l][k] = r;
            for i in y / 2..(y + h) / 2 { for j in x / 2..(x + w) / 2 { g[i + 1][j + 1] = r > 0; } }
            if dir >> k & 1 == 0 || !eight { let id = if r >= 0 { s.rid[l][r as usize] } else { 255 }; set(p, mb, l, x, y, w, h, r, id, [0; 2]); }
        }
    }
    if !bi { set(p, mb, 1, 0, 0, 4, 4, -1, 255, [0; 2]); }
    // vectors
    let mut small = false;
    for l in 0..lists {
        let mut g = [[[0u8; 2]; 5]; 5];
        if C {
            if mb.b { let q = &p.info[mb.u].mvd[l]; for i in 0..4 { g[0][i + 1] = q[i]; } }
            if mb.a { let q = &p.info[i - 1].mvd[l]; for i in 0..4 { g[i + 1][0] = q[4 + i]; } }
        }
        for k in 0..n {
            let (x, y, w, h, u, shape) = parts[k];
            if u >> l & 1 == 0 { continue; }
            let r = refs[l][k];
            let (pw, ph) = if eight { match sub[k].1 { 0 => (2, 2), 1 => (2, 1), 2 => (1, 2), _ => (1, 1) } } else { (w, h) };
            let mut yy = y;
            while yy < y + h {
                let mut xx = x;
                while xx < x + w {
                    let v = predict(p, mb, l, xx, yy, pw, r, shape);
                    let (a, b) = (g[yy + 1][xx], g[yy][xx + 1]);
                    let (d, q) = diff::<C>(s, [a[0] as u32 + b[0] as u32, a[1] as u32 + b[1] as u32]);
                    let v = [(v[0] as i32 + d[0]) as i16, (v[1] as i32 + d[1]) as i16];
                    for i in yy..yy + ph { for j in xx..xx + pw { g[i + 1][j + 1] = q; } }
                    let q = &mut p.info[i].mv[l];
                    for i in yy..yy + ph { q[i * 4 + xx..][..pw].fill(v); }
                    xx += pw;
                }
                yy += ph;
            }
        }
        if C { p.info[i].mvd[l] = [g[4][1], g[4][2], g[4][3], g[4][4], g[1][4], g[2][4], g[3][4], g[4][4]]; }
    }
    // samples
    p.info[i].grain = (n > 1) as u8;
    for k in 0..n {
        let (x, y, w, h, _, _) = parts[k];
        if eight {
            if dir >> k & 1 != 0 { small |= !s.sps.infer8; direct_mc(p, s, mb, 1 << k, false); continue; }
            let (pw, ph) = match sub[k].1 { 0 => (2, 2), 1 => (2, 1), 2 => (1, 2), _ => (1, 1) };
            small |= sub[k].1 != 0;
            if sub[k].1 != 0 { p.info[i].grain = 2; }
            for yy in (y..y + h).step_by(ph) { for xx in (x..x + w).step_by(pw) { inter(p, s, mb, xx, yy, pw, ph); } }
        } else { inter(p, s, mb, x, y, w, h); }
    }
    Some(small)
}
/// Motion of the picture that comes next, at the same place: 0 if it is from the first reference of
/// its list, 1 if from another one, -1 if there is none; which picture that is; the vector.
fn colocated(s: &Slice, mb: &Mb, x: usize, y: usize) -> (i8, u32, [i16; 2]) {
    let f = &s.refs[1][0];
    let k = match f.motion.get().and_then(|m| m.downcast_ref::<Motion>()) { Some(k) => k, None => return (-1, 0, [0; 2]) };
    let e = mb.m * 4 + (y & 2) + x / 2;
    let r = match k.r.get(e) { None | Some(255) => (-1, 0), Some(r) => ((r & FIRST == 0) as i8, k.ids.get(*r as usize & 63).copied().unwrap_or(0)) };
    (r.0, r.1, k.mv.get(if k.fine { mb.m * 16 + y * 4 + x } else { e }).copied().unwrap_or([0; 2]))
}
/// Derive the motion of the 8x8 blocks in `mask`. True if the whole macroblock moves as one.
fn direct(p: &mut Pic, s: &Slice, mb: &Mb, mask: u8) -> bool {
    let infer = s.sps.infer8;
    let mut one = mask == 15;
    if s.spatial {
        let mut r = [-1i8; 2];
        let mut v = [[0i16; 2]; 2];
        for l in 0..2 {
            let (a, b) = (near(p, mb, l, -1, 0, 0), near(p, mb, l, 0, -1, 0));
            let mut c = near(p, mb, l, 4, -1, 0);
            if c.0 == -2 { c = near(p, mb, l, -1, -1, 0); }
            // the smallest one that is not negative
            r[l] = [a.0, b.0, c.0].into_iter().filter(|r| *r >= 0).min().unwrap_or(-1);
            if r[l] >= 0 {
                let q = r[l];
                v[l] = if b.0 == -2 && c.0 == -2 && a.0 != -2 { a.1 } else { match (a.0 == q, b.0 == q, c.0 == q) { (true, false, false) => a.1, (false, true, false) => b.1, (false, false, true) => c.1, _ => [mid(a.1[0], b.1[0], c.1[0]), mid(a.1[1], b.1[1], c.1[1])] } };
            }
        }
        let zero = r[0] < 0 && r[1] < 0;
        if zero { r = [0; 2]; v = [[0; 2]; 2]; }
        let id = [0, 1].map(|l| if r[l] >= 0 { s.rid[l].get(r[l] as usize).copied().unwrap_or(255) } else { 255 });
        let still = |x: usize, y: usize| { let c = colocated(s, mb, x, y); !s.long[1][0] && c.0 == 0 && c.2[0].abs() <= 1 && c.2[1].abs() <= 1 };
        let moves = !zero && (r[0] == 0 && v[0] != [0; 2] || r[1] == 0 && v[1] != [0; 2]);
        let mut first = None;
        for k in 0..4 {
            if mask >> k & 1 == 0 { continue; }
            let (x, y) = ((k & 1) * 2, (k >> 1) * 2);
            for l in 0..2 { set(p, mb, l, x, y, 2, 2, r[l], id[l], if r[l] >= 0 { v[l] } else { [0; 2] }); }
            if !moves { continue; }
            if infer {
                let z = still(x / 2 * 3, y / 2 * 3);
                if z { for l in 0..2 { if r[l] == 0 { set(p, mb, l, x, y, 2, 2, 0, id[l], [0; 2]); } } }
                if *first.get_or_insert(z) != z { one = false; }
            } else {
                one = false;
                for j in 0..4 { let (bx, by) = (x + (j & 1), y + (j >> 1)); if still(bx, by) { for l in 0..2 { if r[l] == 0 { p.info[mb.i].mv[l][by * 4 + bx] = [0; 2]; } } } }
            }
        }
        return one;
    }
    for k in 0..4 {
        if mask >> k & 1 == 0 { continue; }
        let (x, y) = ((k & 1) * 2, (k >> 1) * 2);
        let c = if infer { colocated(s, mb, x / 2 * 3, y / 2 * 3) } else { colocated(s, mb, x, y) };
        let r = if c.0 < 0 { 0 } else { s.refs[0].iter().position(|f| f.id == c.1).unwrap_or(0) };
        let id = [s.rid[0].get(r).copied().unwrap_or(255), s.rid[1].first().copied().unwrap_or(255)];
        for l in 0..2 { set(p, mb, l, x, y, 2, 2, if l == 0 { r as i8 } else { 0 }, id[l], [0; 2]); }
        let (d, long) = (s.dsf.get(r).copied().unwrap_or(256), s.long[0].get(r).copied().unwrap_or(false));
        for j in 0..4 {
            let (bx, by) = (x + (j & 1), y + (j >> 1));
            let v = if c.0 < 0 { [0; 2] } else if infer { c.2 } else { colocated(s, mb, bx, by).2 };
            let a = if long { v } else { [((d * v[0] as i32 + 128) >> 8) as i16, ((d * v[1] as i32 + 128) >> 8) as i16] };
            let b = if long { [0; 2] } else { [a[0].wrapping_sub(v[0]), a[1].wrapping_sub(v[1])] };
            let q = &mut p.info[mb.i].mv;
            q[0][by * 4 + bx] = a;
            q[1][by * 4 + bx] = b;
        }
    }
    false
}
fn direct_mc(p: &mut Pic, s: &Slice, mb: &Mb, mask: u8, whole: bool) {
    let g = &mut p.info[mb.i].grain;
    if whole { *g = 0; return inter(p, s, mb, 0, 0, 4, 4); }
    *g = if s.sps.infer8 { (*g).max(1) } else { 2 };
    for k in 0..4 {
        if mask >> k & 1 == 0 { continue; }
        let (x, y) = ((k & 1) * 2, (k >> 1) * 2);
        if s.sps.infer8 { inter(p, s, mb, x, y, 2, 2); } else { for j in 0..4 { inter(p, s, mb, x + (j & 1), y + (j >> 1), 1, 1); } }
    }
}
/// Predict an area of 4x4 blocks that has one motion.
fn inter(p: &mut Pic, s: &Slice, mb: &Mb, bx: usize, by: usize, w: usize, h: usize) {
    let (qx, qy) = (mb.x * 4 + bx, mb.y * 4 + by);
    let k = &p.info[mb.i];
    let i8 = (by & 2) + bx / 2;
    let (r, mv) = ([k.rf[0][i8], k.rf[1][i8]], [k.mv[0][by * 4 + bx], k.mv[1][by * 4 + bx]]);
    let f = [0, 1].map(|l| if r[l] >= 0 { s.refs[l].get(r[l] as usize) } else { None });
    let weight = |l: usize| s.wt[l].get(r[l].max(0) as usize).filter(|k| k.on);
    for c in 0..3 {
        let (o, st) = p.f.plane(c);
        let u = if c == 0 { 4 } else { 2 };
        let (x, y, pw, ph) = (qx * u, qy * u, w * u, h * u);
        let log = s.log[(c > 0) as usize];
        // the first one goes to its place at once, the second one is added to it
        let d = &mut Out { d: &mut p.f.px, o: o + y * st + x, st };
        let l = if f[0].is_some() { 0 } else { 1 };
        match f[l] { Some(f) => fetch(d, f, c, x as i32, y as i32, mv[l], pw, ph), None => continue }
        match f[1] {
            Some(f) if l == 0 => {
                let mut b = std::mem::MaybeUninit::<Block>::uninit();
                let b = unsafe { &mut *b.as_mut_ptr() };
                fetch(&mut Out { d: b, o: 0, st: 16 }, f, c, x as i32, y as i32, mv[1], pw, ph);
                let w1 = if s.imp.is_empty() { 32 } else { s.imp[r[0] as usize][r[1] as usize] };
                if w1 != 32 { scale2(d, b, pw, ph, 5, [64 - w1, w1], 0); }
                else if s.imp.is_empty() && !s.wt[0].is_empty() && !s.wt[1].is_empty() && (weight(0).is_some() || weight(1).is_some()) {
                    let (a, z) = (&s.wt[0][r[0] as usize], &s.wt[1][r[1] as usize]);
                    scale2(d, b, pw, ph, log, [a.w[c], z.w[c]], (a.o[c] + z.o[c] + 1) >> 1);
                } else { match pw { 16 => mean::<16>(d, b, ph), 8 => mean::<8>(d, b, ph), 4 => mean::<4>(d, b, ph), _ => mean::<2>(d, b, ph) } }
            }
            _ => if let Some(k) = weight(l) { scale(d, pw, ph, log, k.w[c], k.o[c]); },
        }
    }
}
