//! Which registers hold references at a given pc?
//!
//! ART stores this for every method ahead of time. We infer it with a small
//! dataflow pass, only for frames that are on a stack while the collector
//! runs. Bytecode is typed by its opcodes, so three kinds are enough:
//! zero (null or 0), reference, anything else; joining is `max`.
//!
//! A register holds on to its object until something else comes there or the method ends, whether somebody reads it again or not. ART does the
//! same, and programs count on it without knowing: `new Canvas(bitmap).drawOval(..)` reads the address of the native canvas from an object that nobody
//! needs after that, and if it went now, what frees the native one could run before `drawOval` has used it.
//!
//! `Flow` knows which registers are needed after a place, those and what is still read; the translator (dj) uses it, too.
use crate::class::*;
use crate::dex::{rd16, rd32, Dex};
use crate::vm::*;
use std::rc::Rc;

const Z: u8 = 0;
const R: u8 = 1;
const N: u8 = 2;

/// Instruction length in code units, by opcode.
pub static OPLEN: [u8; 256] = {
    let mut t = [1u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = match i {
            0x02 | 0x05 | 0x08 | 0x13 | 0x15 | 0x16 | 0x19 | 0x1a | 0x1c | 0x1f | 0x20 | 0x22 | 0x23 | 0x29 => 2,
            0x03 | 0x06 | 0x09 | 0x14 | 0x17 | 0x1b | 0x24..=0x26 | 0x2a..=0x2c => 3,
            0x18 => 5,
            0x2d..=0x3d | 0x44..=0x6d | 0x90..=0xaf | 0xd0..=0xe2 | 0xfe | 0xff => 2,
            0x6e..=0x72 | 0x74..=0x78 | 0xfc | 0xfd => 3,
            0xfa | 0xfb => 4,
            _ => 1,
        };
        i += 1;
    }
    t
};

/// Length including payload pseudo-instructions.
pub fn insn_len(c: &[u16], pc: usize) -> usize {
    let i = c[pc];
    match i {
        0x0100 => c[pc + 1] as usize * 2 + 4,
        0x0200 => c[pc + 1] as usize * 4 + 2,
        0x0300 => {
            let w = c[pc + 1] as usize;
            let n = c[pc + 2] as usize | (c[pc + 3] as usize) << 16;
            (n * w + 1) / 2 + 4
        }
        _ => OPLEN[(i & 0xff) as usize] as usize,
    }
}

pub fn targets(c: &[u16], pc: usize, out: &mut Vec<usize>) -> bool {
    // pushes branch targets, returns whether control can fall through
    let i = c[pc];
    let op = i & 0xff;
    let at = |d: i32| (pc as i32 + d) as usize;
    match op {
        0x28 => { out.push(at((i as i16 >> 8) as i32)); false }
        0x29 => { out.push(at(c[pc + 1] as i16 as i32)); false }
        0x2a => { out.push(at((c[pc + 1] as u32 | (c[pc + 2] as u32) << 16) as i32)); false }
        0x32..=0x3d => { out.push(at(c[pc + 1] as i16 as i32)); true }
        0x2b | 0x2c => {
            let p = at((c[pc + 1] as u32 | (c[pc + 2] as u32) << 16) as i32);
            let n = c[p + 1] as usize;
            let t = if op == 0x2b { p + 4 } else { p + 2 + n * 2 };
            for k in 0..n { out.push(at((c[t + k * 2] as u32 | (c[t + k * 2 + 1] as u32) << 16) as i32)); }
            true
        }
        0x0e..=0x11 | 0x27 => false,
        _ => true,
    }
}

pub(crate) fn step(c: &[u16], pc: usize, s: &mut [u8]) {
    let i = c[pc];
    let op = (i & 0xff) as u8;
    let a4 = (i >> 8 & 0xf) as usize;
    let b4 = (i >> 12) as usize;
    let aa = (i >> 8) as usize;
    match op {
        0x01 | 0x07 => s[a4] = s[b4],
        0x02 | 0x08 => s[aa] = s[c[pc + 1] as usize],
        0x03 | 0x09 => s[c[pc + 1] as usize] = s[c[pc + 2] as usize],
        0x04 => { s[a4] = N; s[a4 + 1] = N }
        0x05 => { s[aa] = N; s[aa + 1] = N }
        0x06 => { let a = c[pc + 1] as usize; s[a] = N; s[a + 1] = N }
        0x0a => s[aa] = N,
        0x0b | 0x10 if op == 0x0b => { s[aa] = N; s[aa + 1] = N }
        0x0c | 0x0d => s[aa] = R,
        0x12 => s[a4] = if b4 == 0 { Z } else { N },
        0x13 | 0x15 => s[aa] = if c[pc + 1] == 0 { Z } else { N },
        0x14 => s[aa] = if c[pc + 1] | c[pc + 2] == 0 { Z } else { N },
        0x16..=0x19 => { s[aa] = N; s[aa + 1] = N }
        0x1a..=0x1c | 0x22 | 0xfe | 0xff => s[aa] = R,
        0x1f => s[aa] = R,
        0x20 | 0x21 => s[a4] = N,
        0x23 => s[a4] = R,
        0x2d..=0x31 => s[aa] = N,
        0x44 | 0x47..=0x4a => s[aa] = N,
        0x45 => { s[aa] = N; s[aa + 1] = N }
        0x46 => s[aa] = R,
        0x52 | 0x55..=0x58 => s[a4] = N,
        0x53 => { s[a4] = N; s[a4 + 1] = N }
        0x54 => s[a4] = R,
        0x60 | 0x63..=0x66 => s[aa] = N,
        0x61 => { s[aa] = N; s[aa + 1] = N }
        0x62 => s[aa] = R,
        0x7b | 0x7c | 0x7f | 0x82 | 0x84 | 0x85 | 0x87 | 0x8a | 0x8c..=0x8f => s[a4] = N,
        0x7d | 0x7e | 0x80 | 0x81 | 0x83 | 0x86 | 0x88 | 0x89 | 0x8b => { s[a4] = N; s[a4 + 1] = N }
        0x90..=0x9a | 0xa6..=0xaa => s[aa] = N,
        0x9b..=0xa5 | 0xab..=0xaf => { s[aa] = N; s[aa + 1] = N }
        0xb0..=0xba | 0xc6..=0xca => s[a4] = N,
        0xbb..=0xc5 | 0xcb..=0xcf => { s[a4] = N; s[a4 + 1] = N }
        0xd0..=0xd7 => s[a4] = N,
        0xd8..=0xe2 => s[aa] = N,
        _ => {}
    }
}

/// Opcodes with an exceptional exit, as the verifier defines them.
fn throws(op: u8) -> bool {
    matches!(op, 0x1a..=0x27 | 0x44..=0x72 | 0x74..=0x78 | 0x93 | 0x94 | 0x9e | 0x9f | 0xb3 | 0xb4 | 0xbe | 0xbf | 0xd3 | 0xd4 | 0xdb | 0xdc | 0xfa..=0xff)
}
/// The registers that the instruction at pc reads, and after them those that it writes: f(register, two words?, written?)
pub fn each(c: &[u16], pc: usize, f: &mut dyn FnMut(usize, bool, bool)) {
    let i = c[pc];
    let (aa, a4, b4) = ((i >> 8) as usize, (i >> 8 & 15) as usize, (i >> 12) as usize);
    let u = |k: usize| c[pc + k] as usize;
    match i as u8 {
        0x01 | 0x07 => { f(b4, false, false); f(a4, false, true) }
        0x02 | 0x08 => { f(u(1), false, false); f(aa, false, true) }
        0x03 | 0x09 => { f(u(2), false, false); f(u(1), false, true) }
        0x04 => { f(b4, true, false); f(a4, true, true) }
        0x05 => { f(u(1), true, false); f(aa, true, true) }
        0x06 => { f(u(2), true, false); f(u(1), true, true) }
        0x0a | 0x0c | 0x0d | 0x13..=0x15 | 0x1a..=0x1c | 0x22 | 0x60 | 0x62..=0x66 | 0xfe | 0xff => f(aa, false, true),
        0x0b | 0x16..=0x19 | 0x61 => f(aa, true, true),
        0x12 => f(a4, false, true),
        0x0f | 0x11 | 0x1d..=0x1f | 0x26 | 0x27 | 0x2b | 0x2c | 0x38..=0x3d | 0x67 | 0x69..=0x6d => f(aa, false, false),
        0x10 | 0x68 => f(aa, true, false),
        0x24 | 0x6e..=0x72 | 0xfa | 0xfc => { let l = u(2) | a4 << 16; for k in 0..b4.min(5) { f(l >> (k * 4) & 15, false, false); } }
        0x25 | 0x74..=0x78 | 0xfb | 0xfd => for k in 0..aa { f(u(2) + k, false, false); },
        0x2d | 0x2e | 0x44 | 0x46..=0x4a | 0x90..=0x9a | 0xa6..=0xaa => { f(u(1) & 255, false, false); f(u(1) >> 8, false, false); f(aa, false, true) }
        0x45 => { f(u(1) & 255, false, false); f(u(1) >> 8, false, false); f(aa, true, true) }
        0x2f..=0x31 => { f(u(1) & 255, true, false); f(u(1) >> 8, true, false); f(aa, false, true) }
        0x9b..=0xa2 | 0xab..=0xaf => { f(u(1) & 255, true, false); f(u(1) >> 8, true, false); f(aa, true, true) }
        // the distance of a shift is an int
        0xa3..=0xa5 => { f(u(1) & 255, true, false); f(u(1) >> 8, false, false); f(aa, true, true) }
        0x4b | 0x4d..=0x51 => { f(u(1) & 255, false, false); f(u(1) >> 8, false, false); f(aa, false, false) }
        0x4c => { f(u(1) & 255, false, false); f(u(1) >> 8, false, false); f(aa, true, false) }
        0x32..=0x37 | 0x59 | 0x5b..=0x5f => { f(a4, false, false); f(b4, false, false) }
        0x5a => { f(a4, true, false); f(b4, false, false) }
        0x20 | 0x21 | 0x23 | 0x52 | 0x54..=0x58 | 0x7b | 0x7c | 0x7f | 0x82 | 0x87 | 0x8d..=0x8f | 0xd0..=0xd7 => { f(b4, false, false); f(a4, false, true) }
        0x53 | 0x81 | 0x83 | 0x88 | 0x89 => { f(b4, false, false); f(a4, true, true) }
        0x84 | 0x85 | 0x8a | 0x8c => { f(b4, true, false); f(a4, false, true) }
        0x7d | 0x7e | 0x80 | 0x86 | 0x8b => { f(b4, true, false); f(a4, true, true) }
        0xb0..=0xba | 0xc6..=0xca => { f(a4, false, false); f(b4, false, false); f(a4, false, true) }
        0xbb..=0xc2 | 0xcb..=0xcf => { f(a4, true, false); f(b4, true, false); f(a4, true, true) }
        0xc3..=0xc5 => { f(a4, true, false); f(b4, false, false); f(a4, true, true) }
        0xd8..=0xe2 => { f(u(1) & 255, false, false); f(aa, false, true) }
        _ => {}
    }
}
fn add(s: &mut [u64], r: usize, wide: bool) { for r in r..=r + wide as usize { if let Some(x) = s.get_mut(r / 64) { *x |= 1 << (r % 64); } } }
fn del(s: &mut [u64], r: usize, wide: bool) { for r in r..=r + wide as usize { if let Some(x) = s.get_mut(r / 64) { *x &= !(1 << (r % 64)); } } }

/// The blocks of a method, and which registers are needed after the beginning of each.
pub struct Flow {
    /// words in a set of registers
    pub w: usize,
    /// where the blocks begin, in order, and the end of the method
    pub at: Vec<u32>,
    /// for every place: 0, or 1 + the number of the block that begins there
    pub num: Vec<u32>,
    /// a set for each block
    pub live: Vec<u64>,
    /// the same of those that somebody still reads
    pub read: Vec<u64>,
    /// begin, end, handlers
    pub tries: Vec<(u32, u32, Vec<u32>)>,
    /// where the blocks go on: the first of block b is `next[from[b]]`
    next: Vec<u32>,
    from: Vec<u32>,
    /// what is in each register at the beginning of each block
    kind: Vec<u8>,
    /// registers
    nr: usize,
}
impl Flow {
    /// The blocks, and what is in the registers; not what is needed.
    fn blocks(vm: &Vm, m: MethodId) -> (Flow, &'static [u16]) {
        let (d, x) = (vm.mdex(m), vm.mth(m));
        let code = x.code;
        let ci = d.code(code);
        let c = unsafe { std::slice::from_raw_parts(d.data.as_ptr().add(ci.insns_off as usize) as *const u16, ci.insns_size as usize) };
        let n = c.len();
        let nr = ci.regs as usize;
        let w = (nr + 63) / 64;
        let mut tries = vec![];
        let t = ci.insns_off as usize + (n + (n & 1)) * 2;
        for k in 0..ci.tries as usize {
            let s = rd32(d.data, t + k * 8);
            let mut hs = vec![];
            d.handlers_for(code, s, &mut hs);
            tries.push((s, s + rd16(d.data, t + k * 8 + 4) as u32, hs));
        }
        let mut num = vec![0u32; n + 1];
        num[0] = 1;
        let mut tg = vec![];
        let mut p = 0;
        while p < n {
            tg.clear();
            let on = targets(c, p, &mut tg);
            let q = p + insn_len(c, p);
            for &t in &tg { if t < n { num[t] = 1; } }
            if (!on || !tg.is_empty()) && q < n { num[q] = 1; }
            p = q;
        }
        for t in &tries { for h in &t.2 { num[*h as usize] = 1; } }
        let mut at = vec![];
        for p in 0..n { if num[p] != 0 { at.push(p as u32); num[p] = at.len() as u32; } }
        let nb = at.len();
        at.push(n as u32);
        let mut f = Flow { w, at, num, live: vec![], read: vec![], tries, next: vec![], from: vec![], kind: vec![], nr };
        for b in 0..nb {
            f.from.push(f.next.len() as u32);
            let (mut p, e) = (f.at[b] as usize, f.at[b + 1] as usize);
            while p < e {
                let q = p + insn_len(c, p);
                if q >= e {
                    tg.clear();
                    if targets(c, p, &mut tg) && q < n { tg.push(q); }
                    for &t in &tg { if t < n { f.next.push(f.num[t] - 1); } }
                }
                p = q;
            }
        }
        f.from.push(f.next.len() as u32);
        let mut entry = vec![N; nr];
        let mut r = nr - ci.ins as usize;
        if x.access() & ACC_STATIC == 0 { entry[r] = R; r += 1; }
        for &t in &vm.mshorty(m)[1..] {
            if t == b'L' { entry[r] = R; }
            r += if t == b'J' || t == b'D' { 2 } else { 1 };
        }
        // 0 is below all kinds: nobody has got there so far
        let (mut kind, mut seen) = (vec![Z; nb * nr], vec![false; nb]);
        kind[..nr].copy_from_slice(&entry);
        seen[0] = true;
        let mut work = vec![0usize];
        while let Some(b) = work.pop() {
            let mut s = kind[b * nr..][..nr].to_vec();
            let mut to = |b: usize, s: &[u8]| {
                let mut more = !std::mem::replace(&mut seen[b], true);
                for (a, b) in kind[b * nr..][..nr].iter_mut().zip(s) { if *b > *a { *a = *b; more = true; } }
                if more { work.push(b); }
            };
            let (mut p, e) = (f.at[b] as usize, f.at[b + 1] as usize);
            while p < e {
                // only an instruction that can throw leads to a handler: between two of them a register may hold something else for a moment
                if let Some(k) = f.covers(c, p) { for h in &f.tries[k].2 { to(f.num[*h as usize] as usize - 1, &s); } }
                step(c, p, &mut s);
                p += insn_len(c, p);
            }
            for t in f.goes(b) { to(*t as usize, &s); }
        }
        f.kind = kind;
        (f, c)
    }
    /// `both`: also what is still read
    pub fn new(vm: &Vm, m: MethodId, both: bool) -> (Flow, &'static [u16]) {
        let (mut f, c) = Flow::blocks(vm, m);
        let (nb, w) = (f.at.len() - 1, f.w);
        // what a block reads before it writes it, what it writes, and the handlers that its exceptions lead to
        let (mut reads, mut writes, mut hs) = (vec![0u64; nb * w], vec![0u64; nb * w], vec![vec![]; nb]);
        for b in 0..nb {
            let (mut p, e) = (f.at[b] as usize, f.at[b + 1] as usize);
            let (r, wr) = (&mut reads[b * w..][..w], &mut writes[b * w..][..w]);
            while p < e {
                each(c, p, &mut |x, wide, written| if written { add(wr, x, wide) } else { for x in x..=x + wide as usize { if x / 64 < w && wr[x / 64] >> (x % 64) & 1 == 0 { add(r, x, false); } } });
                if let Some(k) = f.covers(c, p) { for h in &f.tries[k].2 { let h = f.num[*h as usize] - 1; if !hs[b].contains(&h) { hs[b].push(h); } } }
                p += insn_len(c, p);
            }
        }
        if both { f.read = f.back(&reads, &writes, &hs); }
        // and now as if somebody would read all that holds an object
        for b in 0..nb { f.keeps(c, f.at[b] as usize, &f.kind[b * f.nr..][..f.nr], &mut reads[b * w..][..w]); }
        f.live = f.back(&reads, &writes, &hs);
        (f, c)
    }
    /// What is needed at the beginning of each block, if this is what they read and write themselves
    fn back(&self, reads: &[u64], writes: &[u64], hs: &[Vec<u32>]) -> Vec<u64> {
        let (nb, w) = (self.at.len() - 1, self.w);
        let mut live = vec![0; nb * w];
        loop {
            let mut more = false;
            for b in (0..nb).rev() {
                for i in 0..w {
                    let mut x = 0;
                    for s in self.goes(b) { x |= live[*s as usize * w + i]; }
                    x = x & !writes[b * w + i] | reads[b * w + i];
                    for h in &hs[b] { x |= live[*h as usize * w + i]; }
                    if x != live[b * w + i] { live[b * w + i] = x; more = true; }
                }
            }
            if !more { return live; }
        }
    }
    /// Where a block goes on, without exceptions
    pub fn goes(&self, b: usize) -> &[u32] { &self.next[self.from[b] as usize..self.from[b + 1] as usize] }
    /// Which part of `tries` an exception of this instruction leads to
    fn covers(&self, c: &[u16], pc: usize) -> Option<usize> {
        if self.tries.is_empty() || !throws(c[pc] as u8) { return None; }
        let k = self.tries.partition_point(|t| t.1 as usize <= pc);
        if self.tries.get(k)?.0 as usize <= pc { Some(k) } else { None }
    }
    /// Add what the handlers need that an exception of this instruction leads to.
    pub fn caught(&self, c: &[u16], pc: usize, s: &mut [u64]) {
        if let Some(k) = self.covers(c, pc) { for h in &self.tries[k].2 { let b = self.num[*h as usize] as usize - 1; for i in 0..self.w { s[i] |= self.live[b * self.w + i]; } } }
    }
    /// The instructions of a block, and what is needed before each of them; the last set is for the end of the block.
    pub fn rows(&self, c: &[u16], b: usize, ps: &mut Vec<u32>, sets: &mut Vec<u64>) {
        let w = self.w;
        ps.clear();
        let (mut p, e) = (self.at[b] as usize, self.at[b + 1] as usize);
        while p < e { ps.push(p as u32); p += insn_len(c, p); }
        sets.clear();
        sets.resize((ps.len() + 1) * w, 0);
        for s in self.goes(b) { for i in 0..w { sets[ps.len() * w + i] |= self.live[*s as usize * w + i]; } }
        for k in (0..ps.len()).rev() {
            let (a, z) = sets.split_at_mut((k + 1) * w);
            let s = &mut a[k * w..];
            s.copy_from_slice(&z[..w]);
            let p = ps[k] as usize;
            each(c, p, &mut |r, wide, written| if written { del(s, r, wide) });
            each(c, p, &mut |r, wide, written| if !written { add(s, r, wide) });
            self.caught(c, p, s);
        }
        let mut s = self.kind[b * self.nr..][..self.nr].to_vec();
        for (k, p) in ps.iter().enumerate() {
            self.keeps(c, *p as usize, &s, &mut sets[k * w..][..w]);
            step(c, *p as usize, &mut s);
        }
    }
    /// Add the registers with objects, but not one that the instruction at pc puts something else into.
    fn keeps(&self, c: &[u16], pc: usize, kind: &[u8], to: &mut [u64]) {
        let mut not = (usize::MAX, false);
        each(c, pc, &mut |r, wide, written| if written { not = (r, wide); });
        let (r, wide) = not;
        for (k, x) in kind.iter().enumerate() { if *x == R && k != r && !(wide && k == r + 1) { add(to, k, false); } }
    }
    /// What is needed by whoever does the instruction at pc. `after`: it is a call that has been made; what is needed when that comes back, or throws.
    /// Before a call that is the same and what it reads: a native method that has to wait is called again, and then translated code has written only
    /// what it needs afterwards, and the arguments (filled-new-array, too, waits for the collector and is done again). In a
    /// register that the next instruction overwrites there may be anything from long ago.
    fn needed(&self, c: &[u16], pc: usize, after: bool) -> Vec<u64> {
        let w = self.w;
        let (mut ps, mut sets) = (vec![], vec![]);
        self.rows(c, self.at.partition_point(|a| *a as usize <= pc) - 1, &mut ps, &mut sets);
        let Some(k) = ps.iter().position(|p| *p as usize == pc) else { return vec![!0; w] };
        if !after && !matches!(c[pc] as u8, 0x24 | 0x25 | 0x6e..=0x72 | 0x74..=0x78 | 0xfa..=0xfd) { return sets[k * w..][..w].to_vec(); }
        let mut s = sets[(k + 1) * w..][..w].to_vec();
        each(c, pc, &mut |r, wide, written| if written { del(&mut s, r, wide) });
        // A native that is asked again finds its arguments there, but translated code has not written an object that only lay around in the register of the result
        if !after { each(c, pc, &mut |r, wide, written| if !written { add(&mut s, r, wide) }); }
        self.caught(c, pc, &mut s);
        s
    }
}

/// Bitmap (32 registers per word) of the registers with references that are needed before the instruction at `pc`. Translated code writes only what is
/// needed to the frame: before a call its arguments and what is needed behind it.
pub fn get(vm: &mut Vm, m: MethodId, pc: u32) -> Rc<[u32]> { find(vm, m, pc, false) }
/// The same while the call at `pc` is under way
pub fn after(vm: &mut Vm, m: MethodId, pc: u32) -> Rc<[u32]> { find(vm, m, pc, true) }
fn find(vm: &mut Vm, m: MethodId, pc: u32, after: bool) -> Rc<[u32]> {
    let key = (m, pc | (after as u32) << 31);
    if let Some(r) = vm.regmaps.get(key) { return r; }
    let t0 = vm.host.now();
    let (f, c) = Flow::new(vm, m, false);
    let (pc, nr) = (pc as usize, f.nr);
    let b = f.at.partition_point(|a| *a as usize <= pc) - 1;
    let mut s = f.kind[b * nr..][..nr].to_vec();
    let mut p = f.at[b] as usize;
    while p < pc { step(c, p, &mut s); p += insn_len(c, p); }
    let need = f.needed(c, pc, after);
    let mut out = vec![0u32; (nr + 31) / 32];
    for (i, k) in s.iter().enumerate() { if *k == R && need[i / 64] >> (i % 64) & 1 != 0 { out[i / 32] |= 1 << (i % 32); } }
    let out: Rc<[u32]> = out.into();
    vm.regmaps.put(key, out.clone());
    let made = &mut vm.regmaps.made;
    (made.0, made.1) = (made.0 + 1, made.1 + vm.host.now().saturating_sub(t0));
    out
}
type Key = (MethodId, u32);
/// What has been found out. Threads wait at the same places again and again, and all of these are asked for whenever marking begins: so only those go that
/// nobody has asked for while as many others came.
#[derive(Default)]
pub struct Maps { new: Map<Key, Rc<[u32]>>, old: Map<Key, Rc<[u32]>>, /* how many had to be made, and how long that took */ pub made: (u32, u64) }
const HALF: usize = 1024;
impl Maps {
    fn get(&mut self, k: Key) -> Option<Rc<[u32]>> {
        if let Some(r) = self.new.get(&k) { return Some(r.clone()); }
        let r = self.old.remove(&k)?;
        self.put(k, r.clone());
        Some(r)
    }
    fn put(&mut self, k: Key, r: Rc<[u32]>) { if self.new.len() >= HALF { self.old = std::mem::take(&mut self.new); } self.new.insert(k, r); }
    pub fn len(&self) -> usize { self.new.len() + self.old.len() }
}
