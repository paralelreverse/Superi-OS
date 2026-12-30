//! What an instruction reads and writes, and where it leads.
use super::super::cpu::{bitmask, rd, rm, rn, sext};

/// Where execution goes on: with the next instruction, or not only there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum K {
    Op,
    Jump(u64),
    /// One of two ways
    Cond(u64),
    /// Goal, or None if it is in a register; comes back behind it
    Call(Option<u64>),
    /// To what a register says
    Ind,
    /// Only the interpreter knows; what comes next is for the dispatcher to find out.
    Stop,
}
/// Bits for registers: 31 is the stack pointer in `r` and `w`, the zero register is none.
/// Bits for flags: N 8, Z 4, C 2, V 1. What is written may be more than what is meant to be, never less;
/// flags are the other way around: `fw` are those that surely have a new value.
#[derive(Clone, Copy, Debug)]
pub struct Info { pub r: u32, pub w: u32, pub vr: u32, pub vw: u32, pub fr: u8, pub fw: u8, pub k: K, /* no translation: call the interpreter */ pub slow: bool }

fn z(r: usize) -> u32 { if r == 31 { 0 } else { 1 << r } }
fn s(r: usize) -> u32 { 1 << r }
/// The flags that a condition looks at
pub fn cflags(c: u32) -> u8 { match c >> 1 & 7 { 0 => 4, 1 => 2, 2 => 8, 3 => 1, 4 => 6, 5 => 9, 6 => 13, _ => 0 } }
const OP: Info = Info { r: 0, w: 0, vr: 0, vw: 0, fr: 0, fw: 0, k: K::Op, slow: false };
const STOP: Info = Info { r: 0, w: 0, vr: 0, vw: 0, fr: 15, fw: 0, k: K::Stop, slow: false };
/// The interpreter does it, with all flags where it looks for them.
const SLOW: Info = Info { r: 0, w: 0, vr: 0, vw: 0, fr: 15, fw: 0, k: K::Op, slow: true };

pub fn info(i: u32, pc: u64) -> Info {
    let (d, n, m) = (rd(i), rn(i), rm(i));
    let to = |v: u32, b: u32| pc.wrapping_add(sext(v as u64, b) << 2);
    let sf = i >> 31 != 0;
    match i >> 25 & 15 {
        8 | 9 => match i >> 23 & 7 {
            0 | 1 => Info { w: z(d), ..OP },
            2 => if i >> 29 & 1 != 0 { Info { r: s(n), w: z(d), fw: 15, ..OP } } else { Info { r: s(n), w: s(d), ..OP } },
            4 => if bitmask(i >> 22 & 1, i >> 16 & 63, i >> 10 & 63).is_none() || !sf && i >> 22 & 1 != 0 { STOP } else if i >> 29 & 3 == 3 { Info { r: z(n), w: z(d), fw: 15, ..OP } } else { Info { r: z(n), w: s(d), ..OP } },
            5 => if i >> 29 & 3 == 1 || !sf && i >> 22 & 1 != 0 { STOP } else { Info { r: if i >> 29 & 3 == 3 { z(d) } else { 0 }, w: z(d), ..OP } },
            6 => if i >> 29 & 3 == 3 || sf != (i >> 22 & 1 != 0) || !sf && i & 0x20_8000 != 0 { STOP } else { Info { r: z(n) | if i >> 29 & 3 == 1 { z(d) } else { 0 }, w: z(d), ..OP } },
            7 => if i >> 29 & 3 != 0 || i >> 21 & 1 != 0 || sf != (i >> 22 & 1 != 0) || !sf && i >> 15 & 1 != 0 { STOP } else { Info { r: z(n) | z(m), w: z(d), ..OP } },
            _ => STOP,
        },
        10 | 11 => match i >> 29 {
            0 => Info { k: K::Jump(to(i & 0x3ff_ffff, 26)), ..OP },
            4 => Info { w: 1 << 30, k: K::Call(Some(to(i & 0x3ff_ffff, 26))), ..OP },
            1 | 5 => Info { r: z(d), k: K::Cond(if i >> 25 & 1 == 0 { to(i >> 5 & 0x7ffff, 19) } else { to(i >> 5 & 0x3fff, 14) }), ..OP },
            2 if i >> 24 & 3 == 0 && i >> 4 & 1 == 0 => { let t = to(i >> 5 & 0x7ffff, 19); if i & 14 == 14 { Info { k: K::Jump(t), ..OP } } else { Info { fr: cflags(i), k: K::Cond(t), ..OP } } }
            6 => if i >> 25 & 1 != 0 { match i >> 21 & 15 { 0 | 2 => Info { r: if i >> 10 & 63 != 0 && i >> 21 & 15 == 2 { 1 << 30 } else { z(n) }, k: K::Ind, ..OP }, 1 => Info { r: z(n), w: 1 << 30, k: K::Call(None), ..OP }, _ => STOP } } else if i >> 24 & 1 == 0 { if i >> 21 == 0x6a2 && i & 31 == 0 && super::super::cpu::leaf((i >> 5) as u16).is_some() { Info { r: 7, w: 1, fr: 0, ..SLOW } } else if i == 0xd400_0001 { /* svc: one that needs no kernel is answered on the spot, the others end the run there */ Info { r: 0x1ff, w: 1, fr: 0, ..SLOW } } else { STOP } } else { system(i) },
            _ => STOP,
        },
        4 | 6 | 12 | 14 => memory(i),
        5 | 13 => {
            if i >> 28 & 1 == 0 {
                if i >> 24 & 1 == 0 { return if !sf && i >> 15 & 1 != 0 { STOP } else { Info { r: z(n) | z(m), w: z(d), fw: if i >> 29 & 3 == 3 { 15 } else { 0 }, ..OP } }; }
                let fw = if i >> 29 & 1 != 0 { 15 } else { 0 };
                if i >> 21 & 1 == 0 { return if !sf && i >> 15 & 1 != 0 || i >> 22 & 3 == 3 { STOP } else { Info { r: z(n) | z(m), w: z(d), fw, ..OP } }; }
                return if i >> 22 & 3 != 0 || i >> 10 & 7 > 4 { STOP } else { Info { r: s(n) | z(m), w: if fw != 0 { z(d) } else { s(d) }, fw, ..OP } };
            }
            if i >> 24 & 1 != 0 {
                let a = (i >> 10 & 31) as usize;
                return match i >> 21 & 7 { 0 => Info { r: z(n) | z(m) | z(a), w: z(d), ..OP }, 1 | 5 if sf => Info { r: z(n) | z(m) | z(a), w: z(d), ..OP }, 2 | 6 if sf && i >> 15 & 1 == 0 => Info { r: z(n) | z(m), w: z(d), ..OP }, _ => STOP };
            }
            match i >> 21 & 7 {
                0 => if i >> 10 & 63 == 0 { Info { r: z(n) | z(m), w: z(d), fr: 2, fw: if i >> 29 & 1 != 0 { 15 } else { 0 }, ..OP } } else { SLOW },
                2 => Info { r: z(n) | if i >> 11 & 1 == 0 { z(m) } else { 0 }, fr: cflags(i >> 12), fw: 15, ..OP },
                4 => if i >> 29 & 1 != 0 || i >> 11 & 1 != 0 { STOP } else { Info { r: z(n) | z(m), w: z(d), fr: cflags(i >> 12), ..OP } },
                6 => if i >> 29 & 1 != 0 { STOP } else if i >> 30 & 1 == 0 {
                    match i >> 10 & 63 { 2 | 3 | 8..=11 | 16..=23 => Info { r: z(n) | z(m), w: z(d), ..OP }, _ => STOP }
                } else if i >> 16 & 31 == 1 { OP } else {
                    match (i >> 16 & 31, i >> 10 & 63) { (0, 0..=2 | 4 | 5) => Info { r: z(n), w: z(d), ..OP }, (0, 3) if sf => Info { r: z(n), w: z(d), ..OP }, _ => STOP }
                },
                _ => STOP,
            }
        }
        7 | 15 => simd(i),
        _ => STOP,
    }
}
fn system(i: u32) -> Info {
    let (l, op0, op1, crn, crm, op2) = (i >> 21 & 1, i >> 19 & 3, i >> 16 & 7, i >> 12 & 15, i >> 8 & 15, i >> 5 & 7);
    let t = z(rd(i));
    if i >> 22 & 3 != 0 { return STOP; }
    match op0 {
        0 => if crn == 4 { SLOW } else { OP },
        1 => match (op1, crn, crm, op2) { (3, 7, 4, 1) => Info { r: t, ..OP }, (3, 7, 5, 1) | (0, 7, 5, 0) => STOP, _ => OP },
        // the thread's own pointer; the others are seldom
        3 if (op1, crn, crm, op2) == (3, 13, 0, 2) => if l == 1 { Info { w: t, ..OP } } else { Info { r: t, ..OP } },
        _ => if l == 1 { Info { w: t, ..SLOW } } else { STOP },
    }
}
fn memory(i: u32) -> Info {
    let (t, n, m) = (rd(i), rn(i), rm(i));
    let v = i >> 26 & 1 != 0;
    let two = (i >> 10 & 31) as usize;
    match i >> 28 & 3 {
        0 if v => {
            // structures
            if i >> 31 != 0 { return STOP; }
            let regs = if i >> 24 & 1 == 0 { match i >> 12 & 15 { 0 | 2 => 4, 4 | 6 => 3, 7 => 1, 8 | 10 => 2, _ => return STOP } } else { ((i >> 13 & 1) << 1 | i >> 21 & 1) + 1 };
            let l = (0..regs).fold(0, |a, k| a | 1u32 << ((t as u32 + k) & 31));
            let load = i >> 22 & 1 != 0;
            let post = i >> 23 & 1 != 0;
            Info { r: s(n) | if post && m != 31 { s(m) } else { 0 }, w: if post { s(n) } else { 0 }, vr: l, vw: if load { l } else { 0 }, ..OP }
        }
        0 => {
            // exclusive, ordered, compare and swap
            let (sz, o2, l, o1) = (i >> 30, i >> 23 & 1 != 0, i >> 22 & 1 != 0, i >> 21 & 1 != 0);
            if o2 { return if o1 { Info { r: s(n) | z(m) | z(t), w: z(m), ..OP } } else if l { Info { r: s(n), w: z(t), ..OP } } else { Info { r: s(n) | z(t), ..OP } }; }
            if o1 && sz < 2 { return Info { r: s(n), slow: true, ..OP }; }
            if l { Info { r: s(n), w: z(t) | if o1 { z(two) } else { 0 }, ..OP } } else { Info { r: s(n) | z(t) | if o1 { z(two) } else { 0 }, w: z(m), ..OP } }
        }
        1 => if i >> 24 & 1 != 0 { if v || i >> 21 & 1 != 0 || i >> 10 & 3 != 0 { STOP } else { load(i, t, s(n), 0) } } else if v { if i >> 30 == 3 { STOP } else { Info { vw: 1 << t, ..OP } } } else { Info { w: if i >> 30 == 3 { 0 } else { z(t) }, ..OP } },
        2 => {
            let (opc, l) = (i >> 30, i >> 22 & 1 != 0);
            let wb = if i >> 23 & 1 != 0 { s(n) } else { 0 };
            if opc == 3 || !v && opc == 1 && !l { return STOP; }
            if v { let p = 1u32 << t | 1 << two; if l { Info { r: s(n), w: wb, vw: p, ..OP } } else { Info { r: s(n), w: wb, vr: p, ..OP } } }
            else if l { Info { r: s(n), w: wb | z(t) | z(two), ..OP } } else { Info { r: s(n) | z(t) | z(two), w: wb, ..OP } }
        }
        _ => {
            if i >> 24 & 1 != 0 { return load(i, t, s(n), 0); }
            if i >> 21 & 1 == 0 { let md = i >> 10 & 3; return load(i, t, s(n), if md & 1 != 0 { s(n) } else { 0 }); }
            match i >> 10 & 3 {
                2 => if i >> 14 & 1 == 0 { STOP } else { load(i, t, s(n) | z(m), 0) },
                0 if !v => Info { r: s(n) | z(m), w: z(t), slow: i >> 15 & 1 != 0 || i >> 14 & 1 != 0, fr: 0, ..OP },
                1 | 3 if !v && i >> 30 == 3 => Info { r: s(n), w: z(t) | s(n), slow: true, ..OP },
                _ => STOP,
            }
        }
    }
}
/// One register to or from memory: size and direction are in the same bits for all ways to say where.
fn load(i: u32, t: usize, r: u32, w: u32) -> Info {
    let (sz, opc) = (i >> 30, i >> 22 & 3);
    if i >> 26 & 1 != 0 { return if opc & 2 != 0 && sz != 0 { STOP } else if opc & 1 != 0 { Info { r, w, vw: 1 << t, ..OP } } else { Info { r, w, vr: 1 << t, ..OP } }; }
    match (sz, opc) { (_, 0) => Info { r: r | z(t), w, ..OP }, (3, 2) => Info { r, w, ..OP }, (3, 3) | (2, 3) => STOP, _ => Info { r, w: w | z(t), ..OP } }
}
fn simd(i: u32) -> Info {
    let (d, n, m) = (rd(i), rn(i), rm(i));
    let v = Info { vr: 1 << n | 1 << m, vw: 1 << d, ..OP };
    match i >> 24 {
        0x1e | 0x9e => {
            if i >> 21 & 1 == 0 { return if i >> 16 & 31 < 4 { Info { r: z(n), vw: 1 << d, ..OP } } else { Info { vr: 1 << n, w: z(d), ..OP } }; }
            match i >> 10 & 3 {
                0 if i >> 10 & 63 == 0 => match i >> 16 & 7 { 2 | 3 => Info { r: z(n), vw: 1 << d, ..OP }, 7 => Info { r: z(n), vr: 1 << d, vw: 1 << d, ..OP }, 6 if i >> 19 & 3 == 3 => Info { w: z(d), ..SLOW }, _ => Info { vr: 1 << n, w: z(d), ..OP } },
                0 if i >> 10 & 31 == 16 => Info { vr: 1 << n, vw: 1 << d, ..OP },
                0 if i >> 10 & 15 == 8 => Info { vr: 1 << n | 1 << m, fw: 15, ..OP },
                0 => Info { vw: 1 << d, ..OP },
                1 => Info { vr: 1 << n | 1 << m, fr: cflags(i >> 12), fw: 15, ..OP },
                2 => v,
                _ => Info { fr: cflags(i >> 12), ..v },
            }
        }
        0x1f => Info { vr: 1 << n | 1 << m | 1 << (i >> 10 & 31), ..v },
        0x0e | 0x2e | 0x4e | 0x6e if i >> 21 & 1 == 0 && i >> 15 & 1 == 0 && i >> 10 & 1 == 1 => {
            // between the two kinds of registers, or one lane
            match (i >> 29 & 1, i >> 11 & 15) { (1, _) => Info { vr: 1 << n | 1 << d, ..v }, (_, 0) => Info { vr: 1 << n, ..v }, (_, 1) => Info { r: z(n), vr: 0, ..v }, (_, 3) => Info { r: z(n), vr: 1 << d, ..v }, (_, 5 | 7) => Info { vr: 1 << n, w: z(d), ..OP }, _ => STOP }
        }
        // tables of up to four registers
        0x0e | 0x4e if i >> 21 & 7 == 0 && i >> 10 & 0x23 == 0 => Info { vr: (0..(i >> 13 & 3) + 1).fold(1 << m | 1 << d, |a, k| a | 1u32 << (n as u32 + k & 31)), ..v },
        // one lane of 16 bits against all: there only four bits say which register
        0x0f | 0x2f | 0x4f | 0x6f | 0x5f | 0x7f if i >> 10 & 1 == 0 && i >> 22 & 3 == 1 => Info { vr: 1 << n | 1 << (m & 15) | 1 << d, ..v },
        0x0e | 0x2e | 0x4e | 0x6e | 0x0f | 0x2f | 0x4f | 0x6f | 0x5e | 0x7e | 0x5f | 0x7f => Info { vr: 1 << n | 1 << m | 1 << d, ..v },
        _ => STOP,
    }
}
