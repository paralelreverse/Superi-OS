// Parts follow BearSSL (MIT), see NOTICE
//! Floating point and Advanced SIMD.
use super::cpu::*;
use super::fast;
use super::fpu::{self, D, H, S};
type V = [u64; 2];

pub fn classify(i: u32) -> H {
    match i >> 24 {
        0x1e | 0x9e => fp,
        0x1f => fp3,
        0x0e | 0x2e | 0x4e | 0x6e => fast::reg,
        0x0f | 0x2f | 0x4f | 0x6f => fast::imm,
        0x5e | 0x7e => vec_reg,
        0x5f | 0x7f => vec_imm,
        _ => undef,
    }
}
fn undef(c: &mut Cpu, i: u32) { c.undef(i) }
/// Lane access: `s` is log2 of the lane size in bytes.
#[inline(always)] fn g(v: &V, s: u32, k: u32) -> u64 { let b = 8 << s; if s == 3 { v[k as usize] } else { let per = 64 / b; (v[(k / per) as usize] >> (k % per * b)) & ((1u64 << b) - 1) } }
#[inline(always)] fn p(v: &mut V, s: u32, k: u32, x: u64) { let b = 8 << s; if s == 3 { v[k as usize] = x } else { let per = 64 / b; let sh = k % per * b; let m = ((1u64 << b) - 1) << sh; let w = &mut v[(k / per) as usize]; *w = *w & !m | (x << sh) & m; } }
#[inline(always)] fn gs(v: &V, s: u32, k: u32) -> i64 { sext(g(v, s, k), 8 << s) as i64 }
#[inline(always)] fn mask(s: u32) -> u64 { if s == 3 { u64::MAX } else { (1 << (8 << s)) - 1 } }
fn sat_s(v: i128, s: u32) -> u64 { let b = 8 << s; v.clamp(-(1i128 << (b - 1)), (1i128 << (b - 1)) - 1) as u64 & mask(s) }
fn sat_u(v: i128, s: u32) -> u64 { let b = 8 << s; v.clamp(0, (1i128 << b) - 1) as u64 }

// ---- numbers with a point: `d` selects double ----
use fpu::{abs as fabs, neg};
fn cmpf(c: &mut Cpu, d: bool, a: u64, b: u64) { let v = fpu::cmp(d, a, b, c.fpcr); c.set_nzcv(v << 28); }
/// A register with a whole number: its value
fn int(v: u64, wide: bool, signed: bool) -> i128 { match (wide, signed) { (true, true) => v as i64 as i128, (true, _) => v as i128, (_, true) => v as i32 as i128, _ => v as u32 as i128 } }
pub fn imm8(d: bool, i: u32) -> u64 {
    let (s, e, m) = ((i >> 7) as u64, i >> 4 & 7, (i & 15) as u64);
    let b6 = e >> 2 & 1;
    if d { s << 63 | (if b6 != 0 { 0x3fc } else { 0x400 } | (e & 3) as u64) << 52 | m << 48 } else { s << 31 | (if b6 != 0 { 0x7c } else { 0x80 } | (e & 3) as u64) << 23 | m << 19 }
}
fn fp(c: &mut Cpu, i: u32) {
    let ty = i >> 22 & 3;
    let (d, n) = (rd(i), rn(i));
    let sf = i >> 31 != 0;
    let dbl = ty == 1;
    let fc = c.fpcr;
    // half precision only knows how to become something else; 2 is for the upper half of a register
    if ty == 3 && (i >> 21 & 1 == 0 || i >> 10 & 31 != 16 || !matches!(i >> 15 & 63, 4 | 5)) || ty == 2 && i >> 16 & 63 != 0x2e && i >> 16 & 63 != 0x2f { return c.undef(i); }
    if i >> 21 & 1 == 0 {
        // fixed point
        let fb = 64 - (i >> 10 & 63);
        if !sf && fb > 32 { return c.undef(i); }
        match i >> 16 & 31 {
            op @ (2 | 3) => c.v[d] = [fpu::from_int(dbl, int(c.x[n], sf, op == 2), fb, fc), 0],
            op @ (24 | 25) => { let r = fpu::to_int(dbl, c.v[n][0], fb, 3, op == 24, sf, fc); c.w(d, r); }
            _ => c.undef(i),
        }
        return;
    }
    let (mut a, mut b) = (c.v[n][0], c.v[rm(i)][0]);
    if ty == 0 { a &= 0xffff_ffff; b &= 0xffff_ffff; }
    match i >> 10 & 3 {
        0 if i >> 10 & 63 == 0 => {
            let (rmode, op) = (i >> 19 & 3, i >> 16 & 7);
            match (rmode, op) {
                (_, 0 | 1) | (0, 4 | 5) => { let r = fpu::to_int(dbl, a, 0, if op >= 4 { 4 } else { rmode }, op & 1 == 0, sf, fc); c.w(d, r); }
                (0, 2 | 3) => c.v[d] = [fpu::from_int(dbl, int(c.x[n], sf, op == 2), 0, fc), 0],
                (0, 6) if sf == dbl => c.w(d, a),
                (0, 7) if sf == dbl => { let v = c.x[n]; c.v[d] = [if sf { v } else { v as u32 as u64 }, 0]; }
                (1, 6) if sf && ty == 2 => { let r = c.v[n][1]; c.w(d, r); }
                (1, 7) if sf && ty == 2 => c.v[d][1] = c.x[n],
                (3, 6) if !sf && dbl => { let r = (f64::from_bits(a) as i64) as i32 as u32 as u64; c.z = f64::from_bits(a) == r as i32 as f64; c.n = false; c.c = false; c.vf = false; c.w(d, r); } // FJCVTZS
                _ => c.undef(i),
            }
        }
        0 if i >> 10 & 31 == 16 => {
            let from = match ty { 0 => S, 1 => D, _ => H };
            let r = match i >> 15 & 63 {
                0 => a, 1 => fabs(dbl, a), 2 => neg(dbl, a), 3 => fpu::sqrt(dbl, a, fc),
                4 if ty != 0 => fpu::convert(from, S, a, false, fc), 5 if ty != 1 => fpu::convert(from, D, a, false, fc), 7 => fpu::convert(from, H, a, false, fc),
                k @ 8..=12 => fpu::whole(dbl, a, Some(k - 8), fc), 14 | 15 => fpu::whole(dbl, a, None, fc),
                _ => return c.undef(i),
            };
            c.v[d] = [r, 0];
        }
        0 if i >> 10 & 15 == 8 => { let b = if i >> 3 & 1 != 0 { 0 } else { b }; cmpf(c, dbl, a, b); }
        0 if i >> 10 & 7 == 4 => c.v[d] = [imm8(dbl, i >> 13 & 255), 0],
        1 => if c.cond(i >> 12 & 15) { cmpf(c, dbl, a, b); } else { c.set_nzcv((i & 15) << 28); },
        2 => {
            let r = match i >> 12 & 15 {
                0 => fpu::mul(dbl, a, b, fc), 1 => fpu::div(dbl, a, b, fc), 2 => fpu::add(dbl, a, b, fc), 3 => fpu::sub(dbl, a, b, fc),
                k @ 4..=7 => fpu::best(dbl, a, b, k & 1 == 0, k > 5, fc), 8 => neg(dbl, fpu::mul(dbl, a, b, fc)),
                _ => return c.undef(i),
            };
            c.v[d] = [r, 0];
        }
        3 => { let r = if c.cond(i >> 12 & 15) { a } else { b }; c.v[d] = [r, 0]; }
        _ => c.undef(i),
    }
}
fn fp3(c: &mut Cpu, i: u32) {
    let dbl = i >> 22 & 3 == 1;
    if i >> 22 & 3 > 1 { return c.undef(i); }
    let (n, m, a) = (c.v[rn(i)][0], c.v[rm(i)][0], c.v[(i >> 10 & 31) as usize][0]);
    let (n, m, a) = if dbl { (n, m, a) } else { (n & 0xffff_ffff, m & 0xffff_ffff, a & 0xffff_ffff) };
    let (o1, o0) = (i >> 21 & 1 != 0, i >> 15 & 1 != 0);
    c.v[rd(i)] = [fpu::fma(dbl, if o0 != o1 { neg(dbl, n) } else { n }, m, if o1 { neg(dbl, a) } else { a }, c.fpcr), 0];
}

pub fn vec_reg(c: &mut Cpu, i: u32) {
    let scalar = i >> 28 & 1 != 0;
    let (q, u, sz) = (i >> 30 & 1, i >> 29 & 1, i >> 22 & 3);
    if i >> 21 & 1 != 0 {
        if i >> 10 & 1 != 0 { return three_same(c, i, scalar, u, sz, i >> 11 & 31); }
        if i >> 11 & 1 == 0 { return three_diff(c, i, scalar, u, sz, i >> 12 & 15); }
        return match i >> 17 & 15 { 0 => two_misc(c, i, scalar, u, sz, i >> 12 & 31), 8 => if scalar { pairwise(c, i, u, sz, i >> 12 & 31) } else { across(c, i, u, sz, i >> 12 & 31) }, 4 if !scalar && q == 1 && u == 0 => aes(c, i), 4 if scalar => sha2r(c, i), _ => c.undef(i) };
    }
    let (n, m, d) = (c.v[rn(i)], c.v[rm(i)], rd(i));
    if i >> 15 & 1 == 0 {
        if scalar { if i >> 10 & 1 != 0 && sz == 0 && u == 0 { let s = (i >> 16 & 31).trailing_zeros(); if s > 3 { return c.undef(i); } c.v[d] = [g(&n, s, i >> 17 + s & (15 >> s)), 0]; return; } return sha3r(c, i); }
        if u == 1 && i >> 10 & 1 == 0 && sz == 0 {
            // EXT
            let k = i >> 11 & 15;
            if q == 1 { let x = (n[1] as u128) << 64 | n[0] as u128; let y = (m[1] as u128) << 64 | m[0] as u128; let r = if k == 0 { x } else { x >> (k * 8) | y << (128 - k * 8) }; c.v[d] = [r as u64, (r >> 64) as u64]; }
            else { let r = if k & 7 == 0 { n[0] } else { n[0] >> (k * 8) | m[0] << (64 - k * 8) }; c.v[d] = [r, 0]; }
            return;
        }
        match i >> 10 & 3 {
            1 | 3 if sz == 0 => return copy(c, i, q, u),
            0 if sz == 0 => {
                // TBL, TBX
                let len = (i >> 13 & 3) + 1;
                let mut t = [0u8; 64];
                for k in 0..len as usize { let v = c.v[(rn(i) + k) & 31]; t[k * 16..k * 16 + 8].copy_from_slice(&v[0].to_le_bytes()); t[k * 16 + 8..k * 16 + 16].copy_from_slice(&v[1].to_le_bytes()); }
                let mut r = if i >> 12 & 1 != 0 { c.v[d] } else { [0; 2] };
                for k in 0..8 << q { let x = g(&m, 0, k); if x < len as u64 * 16 { p(&mut r, 0, k, t[x as usize] as u64); } }
                if q == 0 { r[1] = 0; }
                c.v[d] = r;
                return;
            }
            2 => {
                let cnt = (8u32 << q) >> sz;
                let h = cnt / 2;
                let mut r = [0; 2];
                let part = i >> 14 & 1;
                for k in 0..h {
                    match i >> 12 & 3 {
                        1 => { p(&mut r, sz, k, g(&n, sz, k * 2 + part)); p(&mut r, sz, h + k, g(&m, sz, k * 2 + part)); }
                        2 => { p(&mut r, sz, k * 2, g(&n, sz, k * 2 + part)); p(&mut r, sz, k * 2 + 1, g(&m, sz, k * 2 + part)); }
                        3 => { p(&mut r, sz, k * 2, g(&n, sz, k + part * h)); p(&mut r, sz, k * 2 + 1, g(&m, sz, k + part * h)); }
                        _ => return c.undef(i),
                    }
                }
                c.v[d] = r;
                return;
            }
            _ => {}
        }
    } else if i >> 10 & 1 != 0 && i >> 11 & 15 == 2 && sz == 2 {
        // SDOT, UDOT
        let mut r = c.v[d];
        for k in 0..2 << q { let mut t = g(&r, 2, k) as i64; for j in 0..4 { t += if u == 1 { (g(&n, 0, k * 4 + j) * g(&m, 0, k * 4 + j)) as i64 } else { gs(&n, 0, k * 4 + j) * gs(&m, 0, k * 4 + j) }; } p(&mut r, 2, k, t as u64); }
        if q == 0 { r[1] = 0; }
        c.v[d] = r;
        return;
    }
    c.undef(i)
}
fn copy(c: &mut Cpu, i: u32, q: u32, op: u32) {
    let (d, nn) = (rd(i), rn(i));
    let imm5 = i >> 16 & 31;
    let s = imm5.trailing_zeros();
    if s > 3 { return c.undef(i); }
    let idx = imm5 >> (s + 1);
    let imm4 = i >> 11 & 15;
    let n = c.v[nn];
    if op == 1 { let v = g(&n, s, imm4 >> s); return p(&mut c.v[d], s, idx, v); } // INS element
    match imm4 {
        0 | 1 => { let v = if imm4 == 0 { g(&n, s, idx) } else { c.x[nn] & mask(s) }; let mut r = [0; 2]; for k in 0..(8 << q) >> s { p(&mut r, s, k, v); } c.v[d] = r; }
        3 => { let v = c.x[nn]; p(&mut c.v[d], s, idx, v); }
        5 => { let v = gs(&n, s, idx) as u64; c.wsz(d, v, q == 1); }
        7 => { let v = g(&n, s, idx); c.w(d, v); }
        _ => c.undef(i),
    }
}
fn shl_var(v: i64, sh: i64, s: u32, signed: bool, rnd: bool, sat: bool) -> u64 {
    // shift left by the signed amount in the low byte of the other operand
    let sh = sh as i8 as i32;
    let b = 8 << s;
    let x = if signed { v as i128 } else { (v as u64 & mask(s)) as i128 };
    if sh >= 0 {
        if sh >= b { return if sat && x != 0 { if signed { if x > 0 { sat_s(i128::MAX >> 2, s) } else { sat_s(i128::MIN >> 2, s) } } else { mask(s) } } else { 0 }; }
        let r = x << sh;
        if sat { if signed { sat_s(r, s) } else { sat_u(r, s) } } else { r as u64 & mask(s) }
    } else {
        let k = -sh;
        if k > b { return if signed && x < 0 && !rnd { mask(s) } else { 0 }; }
        let r = if rnd { (x + (1i128 << (k - 1))) >> k } else { x >> k };
        r as u64 & mask(s)
    }
}
fn fp_same(u: u32, a: u32, op: u32, d: bool, x: u64, y: u64, o: u64, fc: u32) -> Option<u64> {
    let t = |b: bool| if b { if d { u64::MAX } else { 0xffff_ffff } } else { 0 };
    let cmp = |x, y| fpu::cmp(d, x, y, fc);
    Some(match (op, u, a) {
        (0x18, 0, a) => fpu::best(d, x, y, a == 0, true, fc),
        (0x19, 0, 0) => fpu::fma(d, x, y, o, fc), (0x19, 0, 1) => fpu::fma(d, neg(d, x), y, o, fc),
        (0x1a, 0, 0) => fpu::add(d, x, y, fc), (0x1a, 0, 1) => fpu::sub(d, x, y, fc), (0x1a, 1, 1) => fabs(d, fpu::sub(d, x, y, fc)),
        (0x1b, 0, 0) => fpu::mulx(d, x, y, fc), (0x1b, 1, 0) => fpu::mul(d, x, y, fc),
        (0x1c, 0, 0) => t(cmp(x, y) == 6), (0x1c, 1, 0) => t(matches!(cmp(x, y), 2 | 6)), (0x1c, 1, 1) => t(cmp(x, y) == 2),
        (0x1d, 1, 0) => t(matches!(cmp(fabs(d, x), fabs(d, y)), 2 | 6)), (0x1d, 1, 1) => t(cmp(fabs(d, x), fabs(d, y)) == 2),
        (0x1e, 0, a) => fpu::best(d, x, y, a == 0, false, fc),
        (0x1f, 0, 0) => fpu::recps(d, x, y, fc), (0x1f, 0, 1) => fpu::rsqrts(d, x, y, fc), (0x1f, 1, 0) => fpu::div(d, x, y, fc),
        _ => return None,
    })
}
/// What becomes of two neighbours: the bigger or smaller one, also if the other is no number, or the sum
fn pairs(op: u32, a: u32) -> Option<fn(bool, u64, u64, u32) -> u64> {
    Some(match (op, a) { (0x18, 0) => |d, x, y, c| fpu::best(d, x, y, true, true, c), (0x18, _) => |d, x, y, c| fpu::best(d, x, y, false, true, c), (0x1a, 0) => fpu::add, (0x1e, 0) => |d, x, y, c| fpu::best(d, x, y, true, false, c), (0x1e, _) => |d, x, y, c| fpu::best(d, x, y, false, false, c), _ => return None })
}
fn three_same(c: &mut Cpu, i: u32, scalar: bool, u: u32, sz: u32, op: u32) {
    let q = i >> 30 & 1;
    let (n, m, d) = (c.v[rn(i)], c.v[rm(i)], rd(i));
    let o = c.v[d];
    let mut r = [0u64; 2];
    if op == 3 && !scalar {
        for k in 0..1 + q as usize { r[k] = match (u, sz) { (0, 0) => n[k] & m[k], (0, 1) => n[k] & !m[k], (0, 2) => n[k] | m[k], (0, _) => n[k] | !m[k], (_, 0) => n[k] ^ m[k], (_, 1) => n[k] & o[k] | m[k] & !o[k], (_, 2) => n[k] & m[k] | o[k] & !m[k], _ => n[k] & !m[k] | o[k] & m[k] }; }
        c.v[d] = r;
        return;
    }
    if op >= 0x18 {
        let (a, dbl) = (sz >> 1, sz & 1 != 0);
        let s = 2 + dbl as u32;
        let cnt = if scalar { 1 } else { (8 << q) >> s };
        // pairwise forms
        if dbl && q == 0 && !scalar { return c.undef(i); }
        if u == 1 && !scalar { if let Some(h) = pairs(op, a) {
            for k in 0..cnt / 2 { p(&mut r, s, k, h(dbl, g(&n, s, k * 2), g(&n, s, k * 2 + 1), c.fpcr)); p(&mut r, s, cnt / 2 + k, h(dbl, g(&m, s, k * 2), g(&m, s, k * 2 + 1), c.fpcr)); }
            c.v[d] = r;
            return;
        } }
        for k in 0..cnt { match fp_same(u, a, op, dbl, g(&n, s, k), g(&m, s, k), g(&o, s, k), c.fpcr) { Some(v) => p(&mut r, s, k, v), None => return c.undef(i) } }
        c.v[d] = r;
        return;
    }
    let s = sz;
    let cnt = if scalar { 1 } else { (8 << q) >> s };
    if q == 0 && s == 3 && !scalar { return c.undef(i); }
    if matches!(op, 0x14 | 0x15 | 0x17) {
        let h = |a: &V, k: u32| -> u64 { match (op, u) { (0x14, 0) => gs(a, s, k * 2).max(gs(a, s, k * 2 + 1)) as u64, (0x14, _) => g(a, s, k * 2).max(g(a, s, k * 2 + 1)), (0x15, 0) => gs(a, s, k * 2).min(gs(a, s, k * 2 + 1)) as u64, (0x15, _) => g(a, s, k * 2).min(g(a, s, k * 2 + 1)), _ => g(a, s, k * 2).wrapping_add(g(a, s, k * 2 + 1)) } };
        for k in 0..cnt / 2 { p(&mut r, s, k, h(&n, k)); p(&mut r, s, cnt / 2 + k, h(&m, k)); }
        c.v[d] = r;
        return;
    }
    let sg = u == 0;
    for k in 0..cnt {
        let (x, y) = (g(&n, s, k), g(&m, s, k));
        let (sx, sy) = (gs(&n, s, k), gs(&m, s, k));
        let t = |b: bool| if b { u64::MAX } else { 0 };
        let (wx, wy) = if sg { (sx as i128, sy as i128) } else { (x as i128, y as i128) };
        let v = match op {
            0 => ((wx + wy) >> 1) as u64, 1 => if sg { sat_s(wx + wy, s) } else { sat_u(wx + wy, s) }, 2 => ((wx + wy + 1) >> 1) as u64,
            4 => ((wx - wy) >> 1) as u64, 5 => if sg { sat_s(wx - wy, s) } else { sat_u(wx - wy, s) },
            6 => t(wx > wy), 7 => t(wx >= wy),
            8 => shl_var(sx, sy, s, sg, false, false), 9 => shl_var(sx, sy, s, sg, false, true), 0xa => shl_var(sx, sy, s, sg, true, false), 0xb => shl_var(sx, sy, s, sg, true, true),
            0xc => wx.max(wy) as u64, 0xd => wx.min(wy) as u64, 0xe => (wx - wy).abs() as u64, 0xf => g(&o, s, k).wrapping_add((wx - wy).abs() as u64),
            0x10 => if sg { x.wrapping_add(y) } else { x.wrapping_sub(y) },
            0x11 => if sg { t(x & y != 0) } else { t(x == y) },
            0x12 => { let z = x.wrapping_mul(y); let w = g(&o, s, k); if sg { w.wrapping_add(z) } else { w.wrapping_sub(z) } }
            0x13 => if sg { x.wrapping_mul(y) } else { let mut z = 0u64; for b in 0..8 { if y >> b & 1 != 0 { z ^= x << b; } } z },
            0x16 => { let z = sx as i128 * sy as i128 * 2; let b = 8 << s; sat_s(if sg { z >> b } else { (z + (1i128 << (b - 1))) >> b }, s) }
            _ => return c.undef(i),
        };
        p(&mut r, s, k, v);
    }
    c.v[d] = r;
}
fn three_diff(c: &mut Cpu, i: u32, scalar: bool, u: u32, s: u32, op: u32) {
    let q = i >> 30 & 1;
    let (n, m, d) = (c.v[rn(i)], c.v[rm(i)], rd(i));
    let o = c.v[d];
    let mut r = [0u64; 2];
    if op == 14 {
        if s == 0 { for k in 0..8 { let (x, y) = (g(&n, 0, k + 8 * q), g(&m, 0, k + 8 * q)); let mut z = 0; for b in 0..8 { if y >> b & 1 != 0 { z ^= x << b; } } p(&mut r, 1, k, z); } }
        else { r = clmul(n[q as usize], m[q as usize]); }
        c.v[d] = r;
        return;
    }
    if s == 3 { return c.undef(i); }
    let cnt = if scalar { 1 } else { 8 >> s };
    let hi = if scalar { 0 } else { q * cnt };
    let sg = u == 0;
    let ex = |v: &V, k: u32| if sg { gs(v, s, k) as i128 } else { g(v, s, k) as i128 };
    if op == 4 || op == 6 {
        // narrowing high half
        let mut r = if q == 1 { [o[0], 0] } else { [0; 2] };
        let b = 8 << s;
        for k in 0..cnt { let (x, y) = (g(&n, s + 1, k), g(&m, s + 1, k)); let mut z = if op == 4 { x.wrapping_add(y) } else { x.wrapping_sub(y) }; if u == 1 { z = z.wrapping_add(1 << (b - 1)); } p(&mut r, s, k + hi, (z & mask(s + 1)) >> b); }
        c.v[d] = r;
        return;
    }
    for k in 0..cnt {
        let w = if sg { gs(&n, s + 1, k) as i128 } else { g(&n, s + 1, k) as i128 };
        let a = if sg { gs(&o, s + 1, k) as i128 } else { g(&o, s + 1, k) as i128 };
        let (x, y) = (ex(&n, k + hi), ex(&m, k + hi));
        let v = match op {
            0 => x + y, 1 => w + y, 2 => x - y, 3 => w - y, 5 => a + (x - y).abs(), 7 => (x - y).abs(), 8 => a + x * y, 10 => a - x * y, 12 => x * y,
            9 => sat_s(a + sext(sat_s(x * y * 2, s + 1), 16 << s) as i64 as i128, s + 1) as i128,
            11 => sat_s(a - sext(sat_s(x * y * 2, s + 1), 16 << s) as i64 as i128, s + 1) as i128,
            13 => sat_s(x * y * 2, s + 1) as i128,
            _ => return c.undef(i),
        };
        p(&mut r, s + 1, k, v as u64);
    }
    c.v[d] = r;
}
fn two_misc(c: &mut Cpu, i: u32, scalar: bool, u: u32, sz: u32, op: u32) {
    let q = i >> 30 & 1;
    let (n, d) = (c.v[rn(i)], rd(i));
    let o = c.v[d];
    let mut r = [0u64; 2];
    let s = sz;
    let cnt = if scalar { 1 } else { (8 << q) >> s };
    let t = |b: bool| if b { u64::MAX } else { 0 };
    let fs = 2 + (sz & 1);
    let dbl = sz & 1 != 0;
    let fcnt = if scalar { 1 } else { (8 << q) >> fs };
    let ft = |b: bool| if b { mask(fs) } else { 0 };
    let fc = c.fpcr;
    let cmp0 = |v: u64| fpu::cmp(dbl, v, 0, fc);
    if op > 11 && !matches!(op, 0x12..=0x14 | 0x16 | 0x17) && dbl && q == 0 && !scalar { return c.undef(i); }
    if s == 3 && (matches!(op, 2 | 6 | 0x13) || op < 12 && !scalar && q == 0) { return c.undef(i); }
    macro_rules! each { ($f:expr) => { for k in 0..cnt { let v = $f(k); p(&mut r, s, k, v); } } }
    macro_rules! feach { ($f:expr) => { for k in 0..fcnt { let v = $f(g(&n, fs, k)); p(&mut r, fs, k, v); } } }
    match (op, u) {
        (0, _) | (1, 0) => { let grp = match (op, u) { (0, 0) => 3, (0, _) => 2, _ => 1 }; if s >= grp { return c.undef(i); } let e = 1 << (grp - s); each!(|k: u32| g(&n, s, k ^ (e - 1))); }
        (2, _) | (6, _) => for k in 0..cnt / 2 { let v = if u == 0 { (gs(&n, s, k * 2) + gs(&n, s, k * 2 + 1)) as u64 } else { g(&n, s, k * 2) + g(&n, s, k * 2 + 1) }; p(&mut r, s + 1, k, if op == 6 { v.wrapping_add(g(&o, s + 1, k)) } else { v }); },
        (3, 0) => each!(|k| sat_s(gs(&o, s, k) as i128 + g(&n, s, k) as i128, s)), (3, _) => each!(|k| sat_u(g(&o, s, k) as i128 + gs(&n, s, k) as i128, s)),
        (4, 0) => each!(|k| { let v = gs(&n, s, k); ((v ^ (v >> 63)).leading_zeros() - (64 - (8 << s)) - 1) as u64 }), (4, _) => each!(|k| (g(&n, s, k).leading_zeros() - (64 - (8 << s))) as u64),
        (5, 0) => for k in 0..8 << q { p(&mut r, 0, k, g(&n, 0, k).count_ones() as u64); },
        (5, _) => for k in 0..1 + q as usize { r[k] = if sz == 0 { !n[k] } else { n[k].reverse_bits().swap_bytes() }; },
        (7, 0) => each!(|k| sat_s((gs(&n, s, k) as i128).abs(), s)), (7, _) => each!(|k| sat_s(-(gs(&n, s, k) as i128), s)),
        (8, 0) => each!(|k| t(gs(&n, s, k) > 0)), (8, _) => each!(|k| t(gs(&n, s, k) >= 0)), (9, 0) => each!(|k| t(g(&n, s, k) == 0)), (9, _) => each!(|k| t(gs(&n, s, k) <= 0)), (10, 0) => each!(|k| t(gs(&n, s, k) < 0)),
        (11, 0) => each!(|k| gs(&n, s, k).wrapping_abs() as u64), (11, _) => each!(|k| g(&n, s, k).wrapping_neg()),
        (0x12, _) | (0x14, _) => {
            if s == 3 { return c.undef(i); }
            let cnt = if scalar { 1 } else { 8 >> s };
            let hi = if scalar { 0 } else { q * cnt };
            if hi != 0 { r = [o[0], 0]; }
            for k in 0..cnt { let v = match (op, u) { (0x12, 0) => g(&n, s + 1, k), (0x12, _) => sat_u(gs(&n, s + 1, k) as i128, s), (_, 0) => sat_s(gs(&n, s + 1, k) as i128, s), _ => sat_u(g(&n, s + 1, k) as i128, s) }; p(&mut r, s, k + hi, v); }
        }
        (0x13, 1) => { let cnt = 8 >> s; for k in 0..cnt { p(&mut r, s + 1, k, g(&n, s, k + q * cnt) << (8 << s)); } }
        (0x16, _) => { // FCVTN, FCVTXN
            if q == 1 && !scalar { r = [o[0], 0]; }
            let hi = if scalar { 0 } else { q };
            if sz > 1 || u == 1 && !dbl { return c.undef(i); }
            if dbl { for k in 0..if scalar { 1 } else { 2 } { p(&mut r, 2, k + hi * 2, fpu::convert(D, S, g(&n, 3, k), u == 1, c.fpcr)); } } else { for k in 0..4 { p(&mut r, 1, k + hi * 4, fpu::convert(S, H, g(&n, 2, k), false, c.fpcr)); } }
        }
        (0x17, 0) if sz < 2 => if dbl { for k in 0..2 { p(&mut r, 3, k, fpu::convert(S, D, g(&n, 2, k + q * 2), false, c.fpcr)); } } else { for k in 0..4 { p(&mut r, 2, k, fpu::convert(H, S, g(&n, 1, k + q * 4), false, c.fpcr)); } },
        (0x18, 0) => feach!(|v| fpu::whole(dbl, v, Some(sz >> 1), fc)), (0x19, 0) => feach!(|v| fpu::whole(dbl, v, Some(2 + (sz >> 1)), fc)), (0x18, _) if sz < 2 => feach!(|v| fpu::whole(dbl, v, Some(4), fc)), (0x19, _) => feach!(|v| fpu::whole(dbl, v, None, fc)),
        (0x1a, _) => feach!(|v| fpu::to_int(dbl, v, 0, sz >> 1, u == 0, dbl, fc)), (0x1b, _) => feach!(|v| fpu::to_int(dbl, v, 0, 2 + (sz >> 1), u == 0, dbl, fc)),
        (0x1c, _) if sz < 2 => feach!(|v| fpu::to_int(dbl, v, 0, 4, u == 0, dbl, fc)),
        (0x1c, _) if sz == 2 && !scalar => feach!(|v| if u == 0 { fpu::urecpe(v as u32) } else { fpu::ursqrte(v as u32) } as u64),
        (0x1d, _) if sz < 2 => feach!(|v| fpu::from_int(dbl, int(v, dbl, u == 0), 0, fc)),
        (0x1d, 0) => feach!(|v| fpu::recpe(dbl, v, fc)), (0x1d, _) => feach!(|v| fpu::rsqrte(dbl, v, fc)),
        (0x0c, 0) => feach!(|v| ft(cmp0(v) == 2)), (0x0c, _) => feach!(|v| ft(matches!(cmp0(v), 2 | 6))), (0x0d, 0) => feach!(|v| ft(cmp0(v) == 6)), (0x0d, _) => feach!(|v| ft(matches!(cmp0(v), 8 | 6))), (0x0e, 0) => feach!(|v| ft(cmp0(v) == 8)),
        (0x0f, 0) => feach!(|v| fabs(dbl, v)), (0x0f, _) => feach!(|v| neg(dbl, v)), (0x1f, 1) if sz > 1 => feach!(|v| fpu::sqrt(dbl, v, fc)), (0x1f, 0) if sz > 1 && scalar => feach!(|v| fpu::recpx(dbl, v, fc)),
        _ => return c.undef(i),
    }
    c.v[d] = r;
}
fn across(c: &mut Cpu, i: u32, u: u32, s: u32, op: u32) {
    let q = i >> 30 & 1;
    let n = c.v[rn(i)];
    if s == 3 || s == 2 && q == 0 { return c.undef(i); }
    let cnt = (8 << q) >> s;
    let sg = u == 0;
    let w = |k: u32| if sg { gs(&n, s, k) } else { g(&n, s, k) as i64 };
    let r = match op {
        3 => (0..cnt).map(w).fold(0i64, |a, b| a.wrapping_add(b)) as u64 & mask((s + 1).min(3)),
        0x0a => if sg { (0..cnt).map(w).max().unwrap() as u64 & mask(s) } else { (0..cnt).map(|k| g(&n, s, k)).max().unwrap() },
        0x1a => if sg { (0..cnt).map(w).min().unwrap() as u64 & mask(s) } else { (0..cnt).map(|k| g(&n, s, k)).min().unwrap() },
        0x1b if sg => (0..cnt).map(|k| g(&n, s, k)).fold(0u64, |a, b| a.wrapping_add(b)) & mask(s),
        0x0c | 0x0f => { if q == 0 || s & 1 != 0 { return c.undef(i); } let h = |a, b| fpu::best(false, a, b, s >> 1 == 0, op == 0x0c, c.fpcr); h(h(n[0] & 0xffff_ffff, n[0] >> 32), h(n[1] & 0xffff_ffff, n[1] >> 32)) }
        _ => return c.undef(i),
    };
    c.v[rd(i)] = [r, 0];
}
fn pairwise(c: &mut Cpu, i: u32, u: u32, sz: u32, op: u32) {
    let n = c.v[rn(i)];
    let dbl = sz & 1 != 0;
    let (x, y) = if dbl { (n[0], n[1]) } else { (n[0] & 0xffff_ffff, n[0] >> 32) };
    let r = match (op, u, sz >> 1) { (0x1b, 0, _) => n[0].wrapping_add(n[1]), (0x0d, 1, 0) => fpu::add(dbl, x, y, c.fpcr), (0x0c | 0x0f, 1, a) => fpu::best(dbl, x, y, a == 0, op == 0x0c, c.fpcr), _ => return c.undef(i) };
    c.v[rd(i)] = [r, 0];
}
pub fn vec_imm(c: &mut Cpu, i: u32) {
    let scalar = i >> 28 & 1 != 0;
    let (q, u) = (i >> 30 & 1, i >> 29 & 1);
    if i >> 10 & 1 == 0 { return by_elem(c, i, scalar, q, u); }
    let immh = i >> 19 & 15;
    if immh == 0 && !scalar { return mod_imm(c, i, q, u); }
    if immh == 0 { return c.undef(i); }
    let s = 31 - immh.leading_zeros();
    let b = 8 << s;
    let v = i >> 16 & 127;
    let (right, left) = (2 * b - v, v - b);
    let op = i >> 11 & 31;
    let (n, d) = (c.v[rn(i)], rd(i));
    let o = c.v[d];
    let mut r = [0u64; 2];
    let cnt = if scalar { 1 } else { (8 << q) >> s };
    let sg = u == 0;
    let sr = |k: u32, rnd: bool| -> u64 { let x = if sg { gs(&n, s, k) as i128 } else { g(&n, s, k) as i128 }; ((if rnd { x + (1i128 << (right - 1)) } else { x }) >> right) as u64 };
    match op {
        0 | 2 | 4 | 6 => for k in 0..cnt { let x = sr(k, op & 4 != 0); p(&mut r, s, k, if op & 2 != 0 { x.wrapping_add(g(&o, s, k)) } else { x }); },
        8 if !sg => for k in 0..cnt { let m = if right == b { 0 } else { mask(s) >> right }; p(&mut r, s, k, g(&o, s, k) & !m | if right == b { 0 } else { g(&n, s, k) >> right }); },
        10 => for k in 0..cnt { let x = g(&n, s, k) << left; p(&mut r, s, k, if sg { x } else { x | g(&o, s, k) & ((1u64 << left) - 1) }); },
        12 if !sg => for k in 0..cnt { p(&mut r, s, k, sat_u((gs(&n, s, k) as i128) << left, s)); },
        14 => for k in 0..cnt { p(&mut r, s, k, if sg { sat_s((gs(&n, s, k) as i128) << left, s) } else { sat_u((g(&n, s, k) as i128) << left, s) }); },
        16..=19 => {
            if s == 3 { return c.undef(i); }
            let cnt = if scalar { 1 } else { 8 >> s };
            let hi = if scalar { 0 } else { q * cnt };
            if hi != 0 { r = [o[0], 0]; }
            for k in 0..cnt {
                let x = if op < 18 && sg || op >= 18 && !sg { g(&n, s + 1, k) as i128 } else { gs(&n, s + 1, k) as i128 };
                let x = (if op & 1 != 0 { x + (1i128 << (right - 1)) } else { x }) >> right;
                p(&mut r, s, k + hi, match (op & !1, sg) { (16, true) => x as u64, (16, false) => sat_u(x, s), (_, true) => sat_s(x, s), _ => sat_u(x, s) });
            }
        }
        20 => { if s == 3 { return c.undef(i); } let cnt = 8 >> s; for k in 0..cnt { let e = k + q * cnt; p(&mut r, s + 1, k, if sg { (gs(&n, s, e) << left) as u64 } else { g(&n, s, e) << left }); } }
        28 | 31 => {
            if s < 2 { return c.undef(i); }
            let dbl = s == 3;
            for k in 0..cnt { let x = g(&n, s, k); p(&mut r, s, k, if op == 28 { fpu::from_int(dbl, int(x, dbl, sg), right, c.fpcr) } else { fpu::to_int(dbl, x, right, 3, sg, dbl, c.fpcr) }); }
        }
        _ => return c.undef(i),
    }
    c.v[d] = r;
}
/// The constant in an instruction and what is to be done with it: 0 put it (or all bits that are not in it), 1 change the register with it, 2 put it
pub fn modified(i: u32) -> Option<(u64, u32)> {
    let (cm, op) = (i >> 12 & 15, i >> 29 & 1);
    let v = ((i >> 16 & 7) << 5 | i >> 5 & 31) as u64;
    let rep32 = |x: u64| x | x << 32;
    let rep16 = |x: u64| { let y = x | x << 16; y | y << 32 };
    Some(match cm {
        0..=7 => (rep32(v << (cm >> 1) * 8), cm & 1), 8..=11 => (rep16(v << (cm >> 1 & 1) * 8), cm & 1),
        12 => (rep32(v << 8 | 0xff), 0), 13 => (rep32(v << 16 | 0xffff), 0),
        14 => (if op == 0 { v * 0x0101_0101_0101_0101 } else { (0..8).fold(0, |a, k| if v >> k & 1 != 0 { a | 0xffu64 << (k * 8) } else { a }) }, 2),
        _ => (if op == 0 { if i >> 11 & 1 != 0 { return None; } rep32(imm8(false, v as u32)) } else { imm8(true, v as u32) }, 2),
    })
}
fn mod_imm(c: &mut Cpu, i: u32, q: u32, op: u32) {
    let (imm, mode) = match modified(i) { Some(x) => x, None => return c.undef(i) };
    let d = rd(i);
    let o = c.v[d];
    let mut r = [0; 2];
    for k in 0..1 + q as usize { r[k] = match (mode, op) { (2, _) | (0, 0) => imm, (0, _) => !imm, (_, 0) => o[k] | imm, _ => o[k] & !imm }; }
    c.v[d] = r;
}
fn by_elem(c: &mut Cpu, i: u32, scalar: bool, q: u32, u: u32) {
    let sz = i >> 22 & 3;
    let op = i >> 12 & 15;
    let (h, l, mb) = (i >> 11 & 1, i >> 21 & 1, i >> 20 & 1);
    let (n, d) = (c.v[rn(i)], rd(i));
    let o = c.v[d];
    let mut r = [0u64; 2];
    if matches!(op, 1 | 5 | 9) && sz >= 2 {
        let dbl = sz == 3;
        let s = sz;
        let m = c.v[(i >> 16 & 31) as usize];
        let e = g(&m, s, if dbl { h } else { h << 1 | l });
        for k in 0..if scalar { 1 } else { (8 << q) >> s } { let x = g(&n, s, k); let v = match op { 1 => fpu::fma(dbl, x, e, g(&o, s, k), c.fpcr), 5 => fpu::fma(dbl, neg(dbl, x), e, g(&o, s, k), c.fpcr), _ => if u == 1 { fpu::mulx(dbl, x, e, c.fpcr) } else { fpu::mul(dbl, x, e, c.fpcr) } }; p(&mut r, s, k, v); }
        c.v[d] = r;
        return;
    }
    if op == 14 && sz == 2 {
        let m = c.v[(i >> 16 & 31) as usize];
        let ix = h << 1 | l;
        r = o;
        for k in 0..2 << q { let mut t = g(&r, 2, k) as i64; for j in 0..4 { t += if u == 1 { (g(&n, 0, k * 4 + j) * g(&m, 0, ix * 4 + j)) as i64 } else { gs(&n, 0, k * 4 + j) * gs(&m, 0, ix * 4 + j) }; } p(&mut r, 2, k, t as u64); }
        if q == 0 { r[1] = 0; }
        c.v[d] = r;
        return;
    }
    let s = sz;
    let (mr, ix) = match s { 1 => (i >> 16 & 15, h << 2 | l << 1 | mb), 2 => (i >> 16 & 31, h << 1 | l), _ => return c.undef(i) };
    let m = c.v[mr as usize];
    let (e, se) = (g(&m, s, ix), gs(&m, s, ix));
    let sg = u == 0;
    match (op, u) {
        (8, 0) | (0, 1) | (4, 1) => for k in 0..(8 << q) >> s { let z = g(&n, s, k).wrapping_mul(e); let w = g(&o, s, k); p(&mut r, s, k, match op { 8 => z, 0 => w.wrapping_add(z), _ => w.wrapping_sub(z) }); },
        (12, 0) | (13, 0) => for k in 0..if scalar { 1 } else { (8 << q) >> s } { let z = gs(&n, s, k) as i128 * se as i128 * 2; let b = 8 << s; p(&mut r, s, k, sat_s(if op == 12 { z >> b } else { (z + (1i128 << (b - 1))) >> b }, s)); },
        (2, _) | (6, _) | (10, _) | (3, 0) | (7, 0) | (11, 0) => {
            let cnt = if scalar { 1 } else { 8 >> s };
            let hi = if scalar { 0 } else { q * cnt };
            for k in 0..cnt {
                let x = if sg { gs(&n, s, k + hi) as i128 * se as i128 } else { g(&n, s, k + hi) as i128 * e as i128 };
                let a = if sg { gs(&o, s + 1, k) as i128 } else { g(&o, s + 1, k) as i128 };
                let q2 = sext(sat_s(x * 2, s + 1), 16 << s) as i64 as i128;
                p(&mut r, s + 1, k, match op { 2 => (a + x) as u64, 6 => (a - x) as u64, 10 => x as u64, 3 => sat_s(a + q2, s + 1), 7 => sat_s(a - q2, s + 1), _ => q2 as u64 });
            }
        }
        _ => return c.undef(i),
    }
    c.v[d] = r;
}
// ---- structure loads and stores ----
pub fn ldst_multi(c: &mut Cpu, i: u32) { if i >> 24 & 1 != 0 || !fast::structs(c, i) { ldst_plain(c, i) } }
pub fn ldst_plain(c: &mut Cpu, i: u32) {
    let (q, load) = (i >> 30 & 1, i >> 22 & 1 != 0);
    let nr = rn(i);
    let base = c.rsp(nr);
    let mut a = base;
    let t = rd(i);
    if i >> 24 & 1 == 0 {
        let s = i >> 10 & 3;
        let (rpt, sel) = match i >> 12 & 15 { 0 => (1, 4), 2 => (4, 1), 4 => (1, 3), 6 => (3, 1), 7 => (1, 1), 8 => (1, 2), 10 => (2, 1), _ => return c.undef(i) };
        let cnt = (8 << q) >> s;
        if sel == 1 {
            for r in 0..rpt { let k = (t + r) & 31; if load { c.v[k] = if q == 1 { c.ld::<V>(a) } else { [c.ld::<u64>(a), 0] }; } else if q == 1 { c.st(a, c.v[k]); } else { c.st(a, c.v[k][0]); } a += 8 << q; }
        } else {
            if load { for r in 0..sel { if q == 0 { c.v[(t + r) & 31][1] = 0; } } }
            for e in 0..cnt { for r in 0..sel { let k = (t + r) & 31; if load { let v = rdl(c, a, s); p(&mut c.v[k], s, e, v); } else { let v = g(&c.v[k], s, e); wrl(c, a, s, v); } a += 1 << s; } }
        }
    } else {
        let sel = ((i >> 13 & 1) << 1 | i >> 21 & 1) as usize + 1;
        let (op, sb, sz) = (i >> 14 & 3, i >> 12 & 1, i >> 10 & 3);
        if op == 3 { // LDnR
            for r in 0..sel { let v = rdl(c, a, sz); let mut x = [0; 2]; for e in 0..(8 << q) >> sz { p(&mut x, sz, e, v); } c.v[(t + r) & 31] = x; a += 1 << sz; }
        } else {
            let (s, ix) = match op { 0 => (0, q << 3 | sb << 2 | sz), 1 => (1, q << 2 | sb << 1 | sz >> 1), _ => if sz & 1 == 0 { (2, q << 1 | sb) } else { (3, q) } };
            for r in 0..sel { let k = (t + r) & 31; if load { let v = rdl(c, a, s); p(&mut c.v[k], s, ix, v); } else { let v = g(&c.v[k], s, ix); wrl(c, a, s, v); } a += 1 << s; }
        }
    }
    if i >> 23 & 1 != 0 { let m = rm(i); let o = if m == 31 { a - base } else { c.x[m] }; c.wsp(nr, base.wrapping_add(o)); }
}
fn rdl(c: &mut Cpu, a: u64, s: u32) -> u64 { match s { 0 => c.ld::<u8>(a) as u64, 1 => c.ld::<u16>(a) as u64, 2 => c.ld::<u32>(a) as u64, _ => c.ld::<u64>(a) } }
fn wrl(c: &mut Cpu, a: u64, s: u32, v: u64) { match s { 0 => c.st(a, v as u8), 1 => c.st(a, v as u16), 2 => c.st(a, v as u32), _ => c.st(a, v) } }

// ---- crypto extension: BoringSSL needs it to be quick ----
#[cfg(target_arch = "x86_64")]
mod x86 {
    use std::arch::x86_64::*;
    type V = [u64; 2];
    fn ld(v: V) -> __m128i { unsafe { std::mem::transmute(v) } }
    fn st(v: __m128i) -> V { unsafe { std::mem::transmute(v) } }
    #[target_feature(enable = "aes")]
    pub unsafe fn aes(op: u32, d: V, n: V) -> V {
        let z = _mm_setzero_si128();
        let n = ld(n);
        st(match op { 4 => _mm_aesenclast_si128(_mm_xor_si128(ld(d), n), z), 5 => _mm_aesdeclast_si128(_mm_xor_si128(ld(d), n), z), 6 => _mm_aesenc_si128(_mm_aesdeclast_si128(n, z), z), _ => _mm_aesimc_si128(n) })
    }
    #[target_feature(enable = "pclmulqdq")]
    pub unsafe fn clmul(a: u64, b: u64) -> V { st(_mm_clmulepi64_si128(ld([a, 0]), ld([b, 0]), 0)) }
}
/// Polynomial product of two 64-bit numbers.
fn clmul(a: u64, b: u64) -> V {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("pclmulqdq") { return unsafe { x86::clmul(a, b) }; }
    // ordinary products with holes in the numbers, so that carries fall into them
    fn low(x: u64, y: u64) -> u64 {
        const M: [u64; 4] = [0x1111_1111_1111_1111, 0x2222_2222_2222_2222, 0x4444_4444_4444_4444, 0x8888_8888_8888_8888];
        let (x, y) = (M.map(|m| x & m), M.map(|m| y & m));
        let mut z = 0;
        for k in 0..4 { let mut t = 0; for j in 0..4 { t ^= x[j].wrapping_mul(y[(k + 4 - j) % 4]); } z |= t & M[k]; }
        z
    }
    [low(a, b), low(a.reverse_bits(), b.reverse_bits()).reverse_bits() >> 1]
}
fn bytes(v: V) -> [u8; 16] { let mut b = [0; 16]; b[..8].copy_from_slice(&v[0].to_le_bytes()); b[8..].copy_from_slice(&v[1].to_le_bytes()); b }
fn from(b: [u8; 16]) -> V { [u64::from_le_bytes(b[..8].try_into().unwrap()), u64::from_le_bytes(b[8..].try_into().unwrap())] }
fn aes(c: &mut Cpu, i: u32) {
    #[cfg(target_arch = "x86_64")]
    if matches!(i >> 12 & 31, 4..=7) && is_x86_feature_detected!("aes") { c.v[rd(i)] = unsafe { x86::aes(i >> 12 & 31, c.v[rd(i)], c.v[rn(i)]) }; return; }
    aes_plain(c, i)
}
fn aes_plain(c: &mut Cpu, i: u32) {
    let (n, d) = (bytes(c.v[rn(i)]), rd(i));
    let o = bytes(c.v[d]);
    let x2 = |b: u8| b << 1 ^ if b & 0x80 != 0 { 0x1b } else { 0 };
    let mut r = [0u8; 16];
    match i >> 12 & 31 {
        4 => for k in 0..16 { let j = (k + 4 * (k % 4)) % 16; r[k] = crate::crypto::sub(o[j] ^ n[j]); },
        5 => for k in 0..16 { let j = (k + 16 - 4 * (k % 4) % 16) % 16; r[k] = crate::crypto::inv_sub(o[j] ^ n[j]); },
        6 => for q in 0..4 { let a = &n[q * 4..q * 4 + 4]; for k in 0..4 { r[q * 4 + k] = x2(a[k]) ^ x2(a[(k + 1) % 4]) ^ a[(k + 1) % 4] ^ a[(k + 2) % 4] ^ a[(k + 3) % 4]; } },
        7 => for q in 0..4 { let a = &n[q * 4..q * 4 + 4]; let m = |b: u8, k: u8| { let (b2, b4, b8) = (x2(b), x2(x2(b)), x2(x2(x2(b)))); match k { 9 => b8 ^ b, 11 => b8 ^ b2 ^ b, 13 => b8 ^ b4 ^ b, _ => b8 ^ b4 ^ b2 } }; for k in 0..4 { r[q * 4 + k] = m(a[k], 14) ^ m(a[(k + 1) % 4], 11) ^ m(a[(k + 2) % 4], 13) ^ m(a[(k + 3) % 4], 9); } },
        _ => return c.undef(i),
    }
    c.v[d] = from(r);
}
fn w4(v: V) -> [u32; 4] { [v[0] as u32, (v[0] >> 32) as u32, v[1] as u32, (v[1] >> 32) as u32] }
fn v4(w: [u32; 4]) -> V { [w[0] as u64 | (w[1] as u64) << 32, w[2] as u64 | (w[3] as u64) << 32] }
fn sha3r(c: &mut Cpu, i: u32) {
    let d = rd(i);
    let (mut x, n, m) = (w4(c.v[d]), w4(c.v[rn(i)]), w4(c.v[rm(i)]));
    match i >> 12 & 7 {
        op @ 0..=2 => { let mut y = n[0]; for e in 0..4 { let t = match op { 0 => (x[1] & x[2]) | (!x[1] & x[3]), 1 => x[1] ^ x[2] ^ x[3], _ => (x[1] & x[2]) | (x[1] & x[3]) | (x[2] & x[3]) }; let v = y.wrapping_add(x[0].rotate_left(5)).wrapping_add(t).wrapping_add(m[e]); y = x[3]; x = [v, x[0], x[1].rotate_left(30), x[2]]; } c.v[d] = v4(x); }
        3 => c.v[d] = v4([x[0] ^ x[2] ^ m[0], x[1] ^ x[3] ^ m[1], x[2] ^ n[0] ^ m[2], x[3] ^ n[1] ^ m[3]]),
        op @ (4 | 5) => {
            let (mut a, mut b) = if op == 4 { (x, n) } else { (n, x) };
            for e in 0..4 {
                let ch = (b[0] & b[1]) ^ (!b[0] & b[2]);
                let maj = (a[0] & a[1]) ^ (a[0] & a[2]) ^ (a[1] & a[2]);
                let t = b[3].wrapping_add(b[0].rotate_right(6) ^ b[0].rotate_right(11) ^ b[0].rotate_right(25)).wrapping_add(ch).wrapping_add(m[e]);
                let s = t.wrapping_add(a[0].rotate_right(2) ^ a[0].rotate_right(13) ^ a[0].rotate_right(22)).wrapping_add(maj);
                let na = a[3].wrapping_add(t);
                a = [s, a[0], a[1], a[2]];
                b = [na, b[0], b[1], b[2]];
            }
            c.v[d] = v4(if op == 4 { a } else { b });
        }
        6 => { let s0 = |v: u32| v.rotate_right(7) ^ v.rotate_right(18) ^ v >> 3; let s1 = |v: u32| v.rotate_right(17) ^ v.rotate_right(19) ^ v >> 10; let _ = s0; let t = [n[1], n[2], n[3], m[0]]; let mut r = [0u32; 4]; for e in 0..4 { let z = if e < 2 { m[2 + e] } else { r[e - 2] }; r[e] = x[e].wrapping_add(t[e]).wrapping_add(s1(z)); } c.v[d] = v4(r); }
        _ => c.undef(i),
    }
}
fn sha2r(c: &mut Cpu, i: u32) {
    let d = rd(i);
    let (x, n) = (w4(c.v[d]), w4(c.v[rn(i)]));
    match i >> 12 & 31 {
        0 => c.v[d] = [n[0].rotate_left(30) as u64, 0],
        1 => { let t = [x[0] ^ n[1], x[1] ^ n[2], x[2] ^ n[3], x[3]]; c.v[d] = v4([t[0].rotate_left(1), t[1].rotate_left(1), t[2].rotate_left(1), t[3].rotate_left(1) ^ t[0].rotate_left(2)]); }
        2 => { let s = |v: u32| v.rotate_right(7) ^ v.rotate_right(18) ^ v >> 3; let t = [x[1], x[2], x[3], n[0]]; let mut r = [0; 4]; for e in 0..4 { r[e] = x[e].wrapping_add(s(t[e])); } c.v[d] = v4(r); }
        _ => c.undef(i),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The quick ways and the plain ones agree.
    #[test]
    fn crypto_instructions() {
        let mut r = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
        for _ in 0..2000 {
            let (a, b) = (next(), next());
            let mut z = 0u128;
            for k in 0..64 { if b >> k & 1 != 0 { z ^= (a as u128) << k; } }
            assert_eq!(clmul(a, b), [z as u64, (z >> 64) as u64]);
            let (d, n) = ([next(), next()], [next(), next()]);
            for op in 4..8 { let mut c = Cpu::default(); c.v[0] = d; c.v[1] = n; aes(&mut c, op << 12 | 1 << 5); let mut e = Cpu::default(); e.v[0] = d; e.v[1] = n; aes_plain(&mut e, op << 12 | 1 << 5); assert_eq!(c.v[0], e.v[0]); }
            let (crc, v) = (next() as u32, next());
            for (poly, bytes) in [(0xedb8_8320u32, 8), (0x82f6_3b78, 4), (0xedb8_8320, 1)] { let mut x = crc; for k in 0..bytes { x ^= (v >> (k * 8)) as u8 as u32; for _ in 0..8 { x = if x & 1 != 0 { x >> 1 ^ poly } else { x >> 1 }; } } assert_eq!(crc32(crc, v, bytes, poly), x); }
        }
    }
}
