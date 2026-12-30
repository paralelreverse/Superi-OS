//! Turns a piece of a program, as far as it has been seen running, into x86-64 code.
//!
//! A unit is a set of basic blocks that lead to each other, usually a loop or a function without
//! what it calls. The registers that it uses most live in registers of this machine for all of the
//! unit; the others stay in `Cpu`. On the way in they are loaded, on the way out those that may
//! have changed are stored. Between blocks nothing has to be rearranged.
//!
//! What is loaded on a way in is only what somebody may read before it gets a new value, and what may
//! be stored or handed to somebody else before that (`Block::live`). The others hold anything until then.
//!
//! Flags stay where the comparison of this machine leaves them, and go to `Cpu::jf` only if an
//! instruction in between destroys them or somebody outside may look. Blocks that can be reached
//! in more than one way find them there.
use super::super::cpu::*;
use super::info::{info, Info, K};
use super::x86::*;
use std::mem::offset_of;

pub const NOH: u8 = 0xff;
/// Host registers for the guest's; rax, rcx and rdx are free for everything, rbp points into `Cpu`.
pub const HOSTS: [u8; 10] = [RBX, RSI, RDI, 8, 9, 10, 11, 12, 13, 14];
/// What is left of the time slice, in all translated code
pub const LEFT: u8 = 15;
/// xmm0 to xmm3 are free for everything.
pub const VHOSTS: [u8; 12] = [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
/// rbp is this far into `Cpu`, so that short distances reach all of x.
pub const BIAS: i32 = 128;
const fn off(o: usize) -> i32 { o as i32 - BIAS }
fn cpu(o: usize) -> Mem { at(RBP, off(o)) }
/// Where register r is in `Cpu`; 31 is the stack pointer.
fn slot(r: usize) -> Mem { cpu(if r == 31 { offset_of!(Cpu, sp) } else { offset_of!(Cpu, x) + r * 8 }) }
pub fn vslot(r: usize) -> Mem { cpu(offset_of!(Cpu, v) + r * 16) }
fn jf(k: usize) -> Mem { cpu(offset_of!(Cpu, jf) + k) }

/// Jump to the code for the address of the guest in rax: at once if it was looked for lately, else by way of `far`
pub fn goal(a: &mut Asm, far: u64) {
    a.mov(false, RCX, RAX);
    a.alu_i(AND, false, RCX, NEAR);
    a.mov(true, RDX, cpu(offset_of!(Cpu, near)));
    a.alu(CMP, true, RAX, idx(RDX, RCX, 2, 0));
    a.jcc(NE, far);
    a.jmp_r(idx(RDX, RCX, 2, 8));
}
/// Bits of an address that say where it is in the table of the goals looked for last
pub const NEAR: i32 = 0x1ffc;
/// Code that is there once: where it starts.
#[derive(Clone, Copy, Default, Debug)]
pub struct Stubs { pub enter: u64, pub leave: u64, pub miss: u64, pub intp: u64, pub brk: u64, pub disp: u64, pub far: u64, pub fsave: u64, pub fsaver: u64, pub slow: u64, pub pool: u64 }
/// Why the code came back
pub const MISS: u64 = 1;
pub const INTP: u64 = 2;
pub const BRK: u64 = 3;
pub const LOOKUP: u64 = 4;
pub const STOPPED: u64 = 5;

/// The flags of the guest: in jf, or in the flags of this machine as they are after a subtraction
/// (carry the other way around), after anything else, or after ucomis, perhaps with its operands exchanged.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fl { Mem, Sub, Add, Fp, Fpx }
/// A condition of this machine; the other two also ask whether numbers could be compared.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cc { One(u8), /* and ordered */ And(u8), /* or unordered */ Or(u8) }

/// Something made of registers of the guest that may be of use again
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Held { /** A lane of Vm everywhere */ Lane(u32, usize, u32), /** Two lanes of 16 bits in turns: Vm and which, and the other */ Two(usize, u32, usize, u32), /** Halves of the products of lanes of 16 bits: Vn, Vm, and which lane of that one (none: 8) */ Low(usize, usize, u32), /** The lower halves of Vn and Vm */ Both(usize, usize), High(usize, usize, u32, bool) }
impl Held { fn of(&self, r: usize) -> bool { match *self { Held::Lane(_, m, _) => m == r, Held::Two(a, _, b, _) | Held::Low(a, b, _) | Held::Both(a, b) | Held::High(a, b, _, _) => a == r || b == r } } }
#[derive(Clone, Copy)]
struct State { fl: Fl, saved: bool, vz: [u8; 32] }
const CLEAN: State = State { fl: Fl::Mem, saved: true, vz: [0; 32] };
struct Block { /* flags needed by whom its ways out lead to */ ask: [u8; 2], pc: u64, at: usize, n: usize, w: u32, /* where the last instruction leads: elsewhere, and to what follows */ to: [Option<usize>; 2], canon: bool, head: u32, entry: bool, /* flags somebody still needs at its start */ need: u8, dirty: (u64, u32), /* registers that must hold what the guest has in them when it starts */ live: (u64, u32), /* general registers that somebody may read after it */ out: u32, state: State, lab: usize }
struct Ins { i: u32, f: Info }
/// A way out of the unit, written behind it
struct Out { from: Vec<usize>, pc: u64, how: u64, dirty: (u64, u32), fl: Fl, saved: bool, need: u8, hot: bool, /* the registers are not loaded yet */ bare: bool }

/// What translating a unit gives. Places in the code count from its start.
pub struct Unit { pub code: Vec<u8>, pub lo: u64, pub hi: u64, /* guest address, place */ pub entries: Vec<(u64, u32)>, /* places behind a call of `miss` */ pub outs: Vec<u32>, pub traps: Vec<Trap>, pub map: [u8; 32], pub vmap: [u8; 32], pub ins: u32, pub blocks: Vec<(u64, u32)>, pub slow: Vec<u32>, /* only right while nobody else runs */ pub lone: bool }
#[derive(Clone, Copy, Debug)]
pub struct Trap { pub at: u32, pub pc: u64, pub fl: Fl, /* registers of this machine, by their places in HOSTS and then VHOSTS, that `Cpu` does not know about */ pub dirty: u32 }

pub struct Gen {
    pub a: Asm, pub s: Stubs, pub careful: bool, pub fma: bool, /* threads of the program run at the same time: what an Arm promises about shared memory counts */ many: bool, /* some of this would have to be made in another way for them */ lone: bool,
    map: [u8; 32], vmap: [u8; 32],
    ins: Vec<Ins>, bl: Vec<Block>, outs: Vec<Out>, traps: Vec<Trap>, slow: Vec<u32>,
    lo: u64,
    // where we are
    pub pc: u64, pub i: u32, hot: u32, st: State, /* flags needed after this instruction, and those of the past among them */ need: u8, keep: u8,
    dirty: (u64, u32),
    /* number of this instruction, where the block ends, and how many that follow are done already */ at: usize, end: usize, skip: usize,
    /// Instructions further down that were done together with an earlier one
    done: Vec<usize>,
    /// Registers that somebody may read after this block, of all
    out: u32,
    /// What xmm0 to xmm3 hold if nobody has written there since
    held: [Option<Held>; 4],
    // routines of this unit
    /// To store registers: which, and who calls it; to load all; to let the interpreter do one instruction, with the registers that it does not know about yet
    r_st: Vec<((u64, u32), Vec<usize>)>, r_ld: Vec<usize>, r_slow: Vec<((u64, u32), Vec<usize>)>,
    fix: Vec<(usize, usize)>, links: Vec<u32>,
    /// Jumps to where the interpreter does an instruction after all: from, its address, where it goes on, and what `Cpu` does not know about
    odd: Vec<(Vec<usize>, u64, usize, (u64, u32))>, fresh: usize,
}

/// One more who calls the routine for these registers
fn note(l: &mut Vec<((u64, u32), Vec<usize>)>, d: (u64, u32), p: usize) { match l.iter_mut().find(|x| x.0 == d) { Some(x) => x.1.push(p), None => l.push((d, vec![p])) } }
/// What the translator may ask about the program: how often a block was reached, and the words of the code.
pub trait Look { fn count(&self, pc: u64) -> u32; fn word(&mut self, pc: u64) -> Option<u32>; /* is this one better left to the interpreter? */ fn odd(&self, _pc: u64) -> bool { false } }
const MOST: usize = 384;
/// Does it handle numbers with a point? Then it may raise the alarm.
fn point(i: u32) -> bool {
    match i >> 24 {
        0x1e | 0x9e | 0x1f | 0x5e | 0x7e | 0x5f | 0x7f => true,
        0x0e | 0x2e | 0x4e | 0x6e => i >> 21 & 1 != 0 && if i >> 10 & 1 != 0 { i >> 11 & 31 >= 0x18 } else { i >> 11 & 1 != 0 && !matches!(i >> 12 & 31, 0..=0x0b | 0x12..=0x14) },
        0x0f | 0x2f | 0x4f | 0x6f => if i >> 10 & 1 == 0 { matches!(i >> 12 & 15, 1 | 5 | 9) } else { i >> 11 & 31 >= 28 },
        _ => false,
    }
}

pub fn unit(entry: u64, look: &mut dyn Look, s: &Stubs, at: u64, cpuhas: (bool, bool, bool), careful: bool, all: bool, greedy: bool, many: bool) -> Option<Unit> {
    let mut g = Gen { a: Asm::new(at, cpuhas.0, cpuhas.1), s: *s, careful, fma: cpuhas.2, many, lone: false, map: [NOH; 32], vmap: [NOH; 32], ins: vec![], bl: vec![], outs: vec![], traps: vec![], slow: vec![], lo: 0, pc: 0, i: 0, hot: 0, st: CLEAN, need: 0, keep: 0, dirty: (0, 0), at: 0, end: 0, skip: 0, done: vec![], out: !0, held: [None; 4], r_st: vec![], r_ld: vec![], r_slow: vec![], fix: vec![], links: vec![], odd: vec![], fresh: 0 };
    g.a.temps = true;
    g.find(entry, look, all)?;
    g.flags(look);
    g.choose(greedy);
    g.afterwards();
    Some(g.unit())
}

impl Gen {
    /// Collect the blocks that belong to the unit.
    fn find(&mut self, entry: u64, look: &mut dyn Look, all: bool) -> Option<()> {
        use std::collections::BTreeMap;
        let mut m: BTreeMap<u64, Ins> = BTreeMap::new();
        let mut start: std::collections::BTreeSet<u64> = [entry].into();
        let mut again = std::collections::BTreeSet::new();
        let mut work = vec![entry];
        // a way is part of it if it has been taken before
        while let Some(p) = work.pop() {
            let mut pc = p;
            loop {
                if m.contains_key(&pc) || m.len() >= MOST { break; }
                let i = match look.word(pc) { Some(i) => i, None => { if pc == entry { return None; } break } };
                let mut f = info(i, pc);
                if look.odd(pc) { f.slow = true; }
                m.insert(pc, Ins { i, f });
                let next = pc + 4;
                let near = |t: u64| (t.wrapping_sub(entry) as i64).unsigned_abs() < 65536;
                match f.k {
                    K::Op => pc = next,
                    K::Stop => { if look.count(next) > 0 { again.insert(next); work.push(next); } break; }
                    K::Jump(t) => { if near(t) && (look.count(t) > 0 || all) { start.insert(t); work.push(t); } break; }
                    K::Cond(t) => {
                        if near(t) && (look.count(t) > 0 || all) { start.insert(t); work.push(t); }
                        start.insert(next);
                        if look.count(next) > 0 || all { pc = next } else { break }
                    }
                    K::Call(_) => { if look.count(next) > 0 || all { start.insert(next); again.insert(next); work.push(next); } break; }
                    K::Ind => break,
                }
            }
        }
        self.lo = *m.keys().next()?;
        // cut it into blocks, in the order of their addresses
        let mut last: Option<u64> = None;
        for (pc, x) in m {
            let cut = match last { Some(p) => p + 4 != pc || start.contains(&pc) || again.contains(&pc) || !matches!(self.ins.last().unwrap().f.k, K::Op), None => true };
            if cut { self.bl.push(Block { ask: [0; 2], pc, at: self.ins.len(), n: 0, w: 1, to: [None; 2], canon: false, head: 0, entry: pc == entry || again.contains(&pc), need: 0, dirty: (0, 0), live: (0, 0), out: !0, state: CLEAN, lab: 0 }); }
            self.bl.last_mut().unwrap().n += 1;
            self.ins.push(x);
            last = Some(pc);
        }
        // how often, compared with the first
        let top = look.count(entry).max(1);
        for b in &mut self.bl { b.w = (look.count(b.pc) as u64 * 48 / top as u64).clamp(1, 255) as u32; }
        let at: std::collections::HashMap<u64, usize> = self.bl.iter().enumerate().map(|(k, b)| (b.pc, k)).collect();
        let mut preds = vec![0u32; self.bl.len()];
        for k in 0..self.bl.len() {
            let b = &self.bl[k];
            let end = b.pc + b.n as u64 * 4;
            let to = match self.ins[b.at + b.n - 1].f.k { K::Op => [None, at.get(&end).copied()], K::Jump(t) => [at.get(&t).copied(), None], K::Cond(t) => [at.get(&t).copied(), at.get(&end).copied()], _ => [None, None] };
            self.bl[k].to = to;
            for t in to.into_iter().flatten() {
                preds[t] += 1;
                // backwards: a loop, whose turns are counted at its start
                if t <= k { let len: u32 = self.bl[t..=k].iter().map(|b| b.n as u32).sum(); self.bl[t].head = self.bl[t].head.max(len.min(120)); self.bl[t].canon = true; }
            }
        }
        for (k, b) in self.bl.iter_mut().enumerate() {
            if preds[k] != 1 || b.entry { b.canon = true; }
            // a slice ends at the start of a loop, and that is where the next one begins
            if b.head != 0 { b.entry = true; }
        }
        Some(())
    }
    /// Which flags are needed where? Outside of the unit all of them, unless what follows there sets them first.
    fn flags(&mut self, look: &mut dyn Look) {
        let mut seen: Vec<(u64, u8)> = vec![];
        let mut ask = |t: u64, look: &mut dyn Look| -> u8 {
            if let Some(x) = seen.iter().find(|x| x.0 == t) { return x.1; }
            let (mut pc, mut left, mut need) = (t, 15u8, 0u8);
            for _ in 0..24 {
                let i = match look.word(pc) { Some(i) => i, None => { need |= left; left = 0; break } };
                let f = info(i, pc);
                need |= f.fr & left;
                left &= !f.fw;
                if left == 0 { break; }
                match f.k { K::Op => pc += 4, K::Jump(t) => pc = t, _ => break }
            }
            seen.push((t, need | left));
            need | left
        };
        let n = self.bl.len();
        for k in 0..n {
            let b = &self.bl[k];
            let end = b.pc + b.n as u64 * 4;
            let mut way = |w: usize, t: u64| if b.to[w].is_none() { ask(t, look) } else { 0 };
            self.bl[k].ask = match self.ins[b.at + b.n - 1].f.k { K::Op => [0, way(1, end)], K::Jump(t) | K::Call(Some(t)) => [way(0, t), 0], K::Cond(t) => [way(0, t), way(1, end)], _ => [15, 0] };
        }
        loop {
            let mut more = false;
            for k in (0..n).rev() {
                let b = &self.bl[k];
                let mut l = b.to.iter().flatten().fold(b.ask[0] | b.ask[1], |a, t| a | self.bl[*t].need);
                for x in self.ins[b.at..b.at + b.n].iter().rev() { l = l & !x.f.fw | x.f.fr; }
                if l != b.need { self.bl[k].need = l; more = true; }
            }
            if !more { break; }
        }
    }
    /// Choose the registers that get one of this machine, and find out which may differ from `Cpu` where.
    fn choose(&mut self, greedy: bool) {
        // as if all of them had one
        self.flow((!0, !0));
        // general registers and then vectors: how often each is used, and how often it would be loaded and stored on the ways in and out
        let (mut uses, mut ways) = ([0u32; 64], [0u32; 64]);
        let mut add = |t: &mut [u32; 64], g: u64, v: u32, w: u32| { let mut m = g & 0xffff_ffff | (v as u64) << 32; while m != 0 { t[m.trailing_zeros() as usize] += w; m &= m - 1; } };
        for b in &self.bl {
            // the start of a loop is reached from outside only now and then
            if b.entry { add(&mut ways, b.live.0, b.live.1, if b.head != 0 { b.w / 8 + 1 } else { b.w }); }
            let mut d = b.dirty;
            for x in &self.ins[b.at..b.at + b.n] {
                if x.f.slow || x.f.k == K::Stop { add(&mut ways, !0, !0, b.w); add(&mut ways, d.0, d.1, b.w); } else { add(&mut uses, x.f.r as u64, x.f.vr, b.w); add(&mut uses, x.f.w as u64, x.f.vw, b.w); }
                d.0 |= x.f.w as u64;
                d.1 |= x.f.vw;
            }
            // one of two ways that has not been taken yet will hardly be taken often
            let out = match self.ins[b.at + b.n - 1].f.k { K::Op => b.to[1].is_none(), K::Jump(_) => b.to[0].is_none(), K::Cond(_) => { if b.to.iter().any(|t| t.is_none()) { add(&mut ways, d.0, d.1, b.w / 8); } false } _ => true };
            if out { add(&mut ways, d.0, d.1, b.w); }
        }
        // what is used seldom costs less where it is
        if greedy { ways = [0; 64]; }
        let pick = |from: usize, hosts: &[u8], map: &mut [u8]| {
            let mut o: Vec<usize> = (0..32).filter(|r| uses[from + r] > ways[from + r]).collect();
            o.sort_by_key(|r| std::cmp::Reverse(uses[from + r] - ways[from + r]));
            for (h, r) in hosts.iter().zip(o) { map[r] = *h; }
        };
        pick(0, &HOSTS, &mut self.map);
        pick(32, &VHOSTS, &mut self.vmap);
        let m = (self.gmask(), self.vmask());
        for b in &mut self.bl { b.dirty = (b.dirty.0 & m.0, b.dirty.1 & m.1); b.live = (b.live.0 & m.0, b.live.1 & m.1); }
    }
    /// Which of these registers may differ from `Cpu` at the start of each block, and which must hold what the guest has in them?
    fn flow(&mut self, (gm, vm): (u64, u32)) {
        loop {
            let mut more = false;
            for k in 0..self.bl.len() {
                let b = &self.bl[k];
                let mut d = b.dirty;
                for x in &self.ins[b.at..b.at + b.n] { d.0 |= x.f.w as u64 & gm; d.1 |= x.f.vw & vm; }
                for t in b.to.into_iter().flatten() { let c = &mut self.bl[t].dirty; let n = (c.0 | d.0, c.1 | d.1); if n != *c { *c = n; more = true; } }
            }
            if !more { break; }
        }
        let mut own = vec![];
        for b in &self.bl {
            let (mut asks, mut has) = ((0u64, 0u32), (0u64, 0u32));
            for x in &self.ins[b.at..b.at + b.n] {
                asks.0 |= x.f.r as u64 & !has.0;
                asks.1 |= x.f.vr & !has.1;
                has.0 |= x.f.w as u64;
                has.1 |= x.f.vw;
            }
            own.push((asks, has));
        }
        loop {
            let mut more = false;
            for k in (0..self.bl.len()).rev() {
                let b = &self.bl[k];
                let after = b.to.iter().flatten().fold((0, 0), |a, t| (a.0 | self.bl[*t].live.0, a.1 | self.bl[*t].live.1));
                let (asks, has) = own[k];
                let l = ((b.dirty.0 | asks.0 | after.0 & !has.0) & gm, (b.dirty.1 | asks.1 | after.1 & !has.1) & vm);
                if l != b.live { self.bl[k].live = l; more = true; }
            }
            if !more { break; }
        }
    }
    /// Which registers may somebody read after each block? All, if it leads out of the unit.
    fn afterwards(&mut self) {
        let n = self.bl.len();
        let mut at = vec![0u32; n];
        loop {
            let mut more = false;
            for k in (0..n).rev() {
                let b = &self.bl[k];
                let ways = match self.ins[b.at + b.n - 1].f.k { K::Op => b.to[1].is_some(), K::Jump(_) => b.to[0].is_some(), K::Cond(_) => b.to[0].is_some() && b.to[1].is_some(), _ => false };
                let out = if ways { b.to.iter().flatten().fold(0, |a, t| a | at[*t]) } else { !0 };
                let l = self.ins[b.at..b.at + b.n].iter().rev().fold(out, |l, x| if x.f.slow { !0 } else { l & !x.f.w | x.f.r });
                self.bl[k].out = out;
                if l != at[k] { at[k] = l; more = true; }
            }
            if !more { break; }
        }
    }
    fn gmask(&self) -> u64 { (0..32).filter(|r| self.map[*r] != NOH).fold(0, |a, r| a | 1u64 << r) }
    fn vmask(&self) -> u32 { (0..32).filter(|r| self.vmap[*r] != NOH).fold(0, |a, r| a | 1u32 << r) }

    // ---- the code ----
    fn unit(mut self) -> Unit {
        let mut entries = vec![];
        let left = |g: &mut Gen, n: u32| g.a.alu_i(SUB, false, LEFT, n as i32);
        for k in 0..self.bl.len() {
            let (pc, at, n, canon, head, entry) = { let b = &self.bl[k]; (b.pc, b.at, b.n, b.canon, b.head, b.entry) };
            let first = entry && entries.is_empty() && k == 0;
            if first { entries.push((pc, self.a.len() as u32)); self.load(self.bl[k].live); if head == 0 { left(&mut self, n as u32); let j = self.a.jcc_(S); self.outs.push(Out { from: vec![j], pc, how: BRK, dirty: (0, 0), fl: Fl::Mem, saved: true, need: 0, hot: false, bare: false }); } }
            self.bl[k].lab = self.a.len();
            self.hot = self.bl[k].w;
            self.st = if canon { CLEAN } else { self.bl[k].state };
            self.dirty = self.bl[k].dirty;
            if head != 0 { left(&mut self, head); let j = self.a.jcc_(S); self.outs.push(Out { from: vec![j], pc, how: BRK, dirty: self.dirty, fl: Fl::Mem, saved: true, need: 0, hot: false, bare: false }); }
            // the flags that are needed behind each instruction
            let mut l = vec![0u8; n];
            let b = &self.bl[k];
            let mut x = b.to.iter().flatten().fold(b.ask[0] | b.ask[1], |a, t| a | self.bl[*t].need);
            for q in (0..n).rev() { l[q] = x; let f = self.ins[at + q].f; x = x & !f.fw | f.fr; }
            self.skip = 0;
            self.a.forget();
            self.done.clear();
            self.out = self.bl[k].out;
            self.end = at + n;
            for q in 0..n {
                // (done together with the one before it, but it may have changed another register)
                if self.skip > 0 { self.skip -= 1; let f = self.ins[at + q].f; self.dirty.0 |= f.w as u64 & self.gmask(); self.dirty.1 |= f.vw & self.vmask(); continue; }
                if self.done.contains(&(at + q)) { continue; }
                self.at = at + q;
                self.pc = pc + q as u64 * 4;
                self.i = self.ins[at + q].i;
                let f = self.ins[at + q].f;
                self.need = l[q];
                self.keep = if f.fw == 15 { 0 } else { l[q] };
                if q + 1 < n || f.k == K::Op { self.one(f); let e = self.a.len(); for x in self.odd[self.fresh..].iter_mut() { x.2 = e; } if self.fresh < self.odd.len() { self.a.forget(); self.fresh = self.odd.len(); } } else { self.last(k, f); }
                self.dirty.0 |= f.w as u64 & self.gmask();
                self.dirty.1 |= f.vw & self.vmask();
            }
            if self.ins[at + n - 1].f.k == K::Op { self.go(k, 1, pc + n as u64 * 4); }
        }
        // ways in
        for k in 0..self.bl.len() {
            let (pc, n, head, entry) = { let b = &self.bl[k]; (b.pc, b.n, b.head, b.entry) };
            if !entry || entries.iter().any(|e| e.0 == pc) { continue; }
            entries.push((pc, self.a.len() as u32));
            if head == 0 { left(&mut self, n as u32); let j = self.a.jcc_(S); self.outs.push(Out { from: vec![j], pc, how: BRK, dirty: (0, 0), fl: Fl::Mem, saved: true, need: 0, hot: false, bare: true }); }
            self.load(self.bl[k].live);
            let j = self.a.jmp_();
            self.fix.push((j, k));
        }
        // ways out
        let mut o = 0;
        while o < self.outs.len() {
            let x = std::mem::replace(&mut self.outs[o], Out { from: vec![], pc: 0, how: 0, dirty: (0, 0), fl: Fl::Mem, saved: true, need: 0, hot: false, bare: false });
            for j in &x.from { self.a.to(*j); }
            self.leave(&x);
            o += 1;
        }
        for (from, pc, back, d) in std::mem::take(&mut self.odd) {
            for j in from { self.a.to(j); }
            let p = self.a.len() + 1;
            self.a.call(self.a.at);
            note(&mut self.r_slow, d, p);
            self.a.u32(pc.wrapping_sub(self.lo) as u32);
            let b = self.a.at + back as u64;
            self.a.jmp(b);
        }
        // routines
        for (d, who) in std::mem::take(&mut self.r_slow) {
            let at = self.a.len();
            for p in who { self.call_at(p, at); }
            self.store(d);
            self.a.mov(true, RAX, super::x86::at(RSP, 0));
            self.a.movsx(2, true, RSI, super::x86::at(RAX, 0));
            self.a.movi(RCX, self.lo);
            self.a.alu(ADD, true, RSI, RCX);
            self.a.alu_i(ADD, true, super::x86::at(RSP, 0), 4);
            self.a.call(self.s.slow);
            let p = self.a.len() + 1;
            self.a.jmp5(self.a.at);
            self.r_ld.push(p);
        }
        for (d, who) in std::mem::take(&mut self.r_st) {
            let at = self.a.len();
            for p in who { self.call_at(p, at); }
            self.store(d);
            self.a.ret();
        }
        if !self.r_ld.is_empty() {
            let at = self.a.len();
            for p in std::mem::take(&mut self.r_ld) { self.call_at(p, at); }
            self.load((self.gmask(), self.vmask()));
            self.a.ret();
        }
        self.a.constants();
        for (j, k) in std::mem::take(&mut self.fix) { let d = (self.bl[k].lab as i64 - j as i64 - 4) as i32; self.a.b[j..j + 4].copy_from_slice(&d.to_le_bytes()); }
        let hi = self.bl.last().map_or(self.lo, |b| b.pc + b.n as u64 * 4);
        let blocks = self.bl.iter().filter(|b| b.canon).map(|b| (b.pc, b.lab as u32)).collect();
        Unit { lo: self.lo, hi, entries, outs: self.links, traps: self.traps, map: self.map, vmap: self.vmap, ins: self.ins.len() as u32, blocks, slow: self.slow, lone: self.lone, code: self.a.b }
    }
    /// The five bytes of a call or jump end at p + 4: let them lead to `at`.
    fn call_at(&mut self, p: usize, at: usize) { let d = (at as i64 - p as i64 - 4) as i32; self.a.b[p..p + 4].copy_from_slice(&d.to_le_bytes()); }
    /// Tests see to it that the others really do not matter.
    fn load(&mut self, l: (u64, u32)) {
        for r in 0..32 { let h = self.map[r]; if h != NOH { if l.0 >> r & 1 != 0 { self.a.mov(true, h, slot(r)); } else if cfg!(test) { self.a.movi(h, 0xbad0_bad0_bad0 + r as u64); } } }
        for r in 0..32 { let h = self.vmap[r]; if h != NOH { if l.1 >> r & 1 != 0 { self.vload(h, r); } else if cfg!(test) { self.vload(h, (r + 1) & 31); } } }
    }
    fn store(&mut self, d: (u64, u32)) {
        for r in 0..32 { if d.0 >> r & 1 != 0 { let h = self.map[r]; self.a.store(true, slot(r), h); } }
        for r in 0..32 { if d.1 >> r & 1 != 0 { let h = self.vmap[r]; self.vstore(r, h); } }
    }
    pub fn vload(&mut self, h: u8, r: usize) { if self.a.avx { self.a.vex(N, 1, 0x28, false, h, 0, Rm::M(vslot(r)), 0); } else { self.a.sse(N, 1, 0x28, false, h, vslot(r), 0); } }
    pub fn vstore(&mut self, r: usize, h: u8) { if self.a.avx { self.a.vex(N, 1, 0x29, false, h, 0, Rm::M(vslot(r)), 0); } else { self.a.sse(N, 1, 0x29, false, h, vslot(r), 0); } }

    /// Store what may have changed and go where somebody outside of the unit says how it goes on.
    fn leave(&mut self, x: &Out) {
        if !x.saved && x.need != 0 && x.fl != Fl::Mem { let s = std::mem::replace(&mut self.st, State { fl: x.fl, saved: false, vz: [0; 32] }); self.save(); self.st = s; }
        let n = x.dirty.0.count_ones() + x.dirty.1.count_ones();
        if x.bare {} else if n > 3 && !x.hot { let p = self.a.len() + 1; self.a.call(self.a.at); note(&mut self.r_st, x.dirty, p); } else { self.store(x.dirty); }
        // this one becomes a jump some day, while others may run here: its five bytes have to lie in one word
        if x.how == MISS { let k = (self.a.here() & 7) as usize; if k > 3 { self.a.nop(8 - k); } }
        self.a.call(match x.how { MISS => self.s.miss, INTP => self.s.intp, _ => self.s.brk });
        if x.how == MISS { self.links.push(self.a.len() as u32); }
        let d = x.pc.wrapping_sub(self.lo) as u32;
        let back = self.a.len() as u32;
        self.a.u32(d);
        self.a.u32(back);
    }
    /// The block is over; go on at `pc`, which is its way `w`.
    fn go(&mut self, k: usize, w: usize, pc: u64) {
        match self.bl[k].to[w] {
            Some(t) => { self.before(t); if t != k + 1 { let j = self.a.jmp_(); self.fix.push((j, t)); } }
            None => { let x = Out { from: vec![], pc, how: MISS, dirty: self.dirty, fl: self.st.fl, saved: self.st.saved, need: self.bl[k].ask[w], hot: self.bl[k].w >= 24 && self.bl[k].to == [None, None], bare: false }; self.leave(&x); }
        }
    }
    /// What block t expects when it starts
    fn before(&mut self, t: usize) {
        if self.bl[t].canon { if self.bl[t].need != 0 && self.st.fl != Fl::Mem && !self.st.saved { self.save(); } } else { self.bl[t].state = self.st; }
    }
    /// Jump to way w of block k if c holds.
    fn branch(&mut self, k: usize, w: usize, pc: u64, c: Cc) {
        let mut j = vec![];
        let mut skip = None;
        match c { Cc::One(c) => j.push(self.a.jcc_(c)), Cc::Or(c) => { j.push(self.a.jcc_(P_)); j.push(self.a.jcc_(c)); } Cc::And(c) => { skip = Some(self.a.jcc8(P_)); j.push(self.a.jcc_(c)); } }
        if let Some(s) = skip { self.a.to8(s); }
        match self.bl[k].to[w] {
            Some(t) => { if !self.bl[t].canon { self.bl[t].state = self.st; } for j in j { self.fix.push((j, t)); } }
            None => self.outs.push(Out { from: j, pc, how: MISS, dirty: self.dirty, fl: self.st.fl, saved: self.st.saved, need: self.bl[k].ask[w], hot: false, bare: false }),
        }
    }
    /// The instruction at the end of block k, which leads elsewhere
    fn last(&mut self, k: usize, f: Info) {
        let i = self.i;
        let next = self.pc + 4;
        match f.k {
            K::Op => unreachable!(),
            K::Jump(t) => self.go(k, 0, t),
            K::Cond(t) => {
                // blocks that can be reached in several ways want the flags in memory: before the jump, which comes in between
                for w in 0..2 { if let Some(t) = self.bl[k].to[w] { if self.bl[t].canon && self.bl[t].need != 0 && self.st.fl != Fl::Mem && !self.st.saved { self.save(); } } }
                let c = if i >> 29 & 3 == 2 { self.cond(i & 15) } else {
                    let r = rd(i);
                    self.keep = self.need;
                    self.clob();
                    if i >> 25 & 1 == 0 {
                        // cbz, cbnz
                        let w = i >> 31 != 0;
                        if r == 31 { if i >> 24 & 1 == 0 { self.go(k, 0, t); } else { self.go(k, 1, next); } return; }
                        match self.map[r] { NOH => self.a.alu_i(CMP, w, slot(r), 0), h => self.a.test(w, h, h) }
                        Cc::One(if i >> 24 & 1 == 0 { E } else { NE })
                    } else {
                        let b = (i >> 31 << 5 | i >> 19 & 31) as u8;
                        if r == 31 { if i >> 24 & 1 == 0 { self.go(k, 0, t); } else { self.go(k, 1, next); } return; }
                        let m = self.rm(r);
                        match m { Rm::M(m) => self.a.test8_i(Rm::M(Mem { d: m.d + b as i32 / 8, ..m }), 1 << (b & 7)), Rm::R(h) if b < 8 => self.a.test8_i(Rm::R(h), 1 << b), Rm::R(h) if b < 32 => self.a.test_i(false, h, 1 << b), m => { self.a.bt_i(b > 31, m, b); self.branch(k, 0, t, Cc::One(if i >> 24 & 1 == 0 { AE } else { B })); self.go(k, 1, next); return; } }
                        Cc::One(if i >> 24 & 1 == 0 { E } else { NE })
                    }
                };
                self.branch(k, 0, t, c);
                self.go(k, 1, next);
            }
            K::Call(t) => {
                let r = rn(i);
                if t.is_none() { let h = self.src(r, RAX); self.a.mov(true, RAX, h); }
                let h = self.dst(30, RCX);
                self.a.movi(h, next);
                self.put(30, h);
                self.dirty.0 |= self.gmask() & 1 << 30;
                match t { Some(t) => { let x = Out { from: vec![], pc: t, how: MISS, dirty: self.dirty, fl: self.st.fl, saved: self.st.saved, need: self.need, hot: self.bl[k].w >= 16, bare: false }; self.leave(&x) } None => self.away() }
            }
            K::Ind => {
                let r = if i >> 10 & 63 != 0 && i >> 21 & 15 == 2 { 30 } else { rn(i) };
                let h = self.src(r, RAX);
                self.a.mov(true, RAX, h);
                self.away();
            }
            K::Stop => { let x = Out { from: vec![], pc: self.pc, how: INTP, dirty: self.dirty, fl: self.st.fl, saved: self.st.saved, need: 15, hot: false, bare: false }; self.leave(&x); }
        }
    }
    /// To the address in rax
    fn away(&mut self) {
        if self.st.fl != Fl::Mem && !self.st.saved && self.need != 0 { self.a.mov(true, RDX, RAX); self.save(); self.a.mov(true, RAX, RDX); }
        self.store(self.dirty);
        // where nobody has been often one jump for all is enough
        if self.hot >= 8 { goal(&mut self.a, self.s.disp); } else { self.a.jmp(self.s.disp); }
    }

    // ---- registers ----
    /// Xr, not the zero register, as an operand
    pub fn rm(&self, r: usize) -> Rm { debug_assert!(r != 31); match self.map[r] { NOH => Rm::M(slot(r)), h => Rm::R(h) } }
    /// Xr in a register; `t` if it has none
    pub fn src(&mut self, r: usize, t: u8) -> u8 { if r == 31 { self.a.movi(t, 0); return t; } self.srcsp(r, t) }
    pub fn srcsp(&mut self, r: usize, t: u8) -> u8 { match self.map[r] { NOH => { self.a.mov(true, t, slot(r)); t } h => h } }
    /// The zero register needs a real one with a zero in it.
    pub fn rmz(&mut self, r: usize, t: u8) -> Rm { if r == 31 { self.a.movi(t, 0); Rm::R(t) } else { self.rm(r) } }
    /// Where the result for Xr is to be made
    pub fn dst(&self, r: usize, t: u8) -> u8 { if r == 31 || self.map[r] == NOH { t } else { self.map[r] } }
    pub fn dstsp(&self, r: usize, t: u8) -> u8 { if self.map[r] == NOH { t } else { self.map[r] } }
    pub fn put(&mut self, r: usize, h: u8) { if r != 31 { self.putsp(r, h); } }
    pub fn putsp(&mut self, r: usize, h: u8) { if self.map[r] == NOH { self.a.store(true, slot(r), h); } else if self.map[r] != h { self.a.mov(true, self.map[r], h); } }
    pub fn vmap_has(&self, h: u8) -> bool { self.vmap.contains(&h) }
    pub fn vhost(&self, r: usize) -> Option<u8> { match self.vmap[r] { NOH => None, h => Some(h) } }
    /// What is known about the upper part of vector register r: 0 nothing, 1 the upper half is empty, 2 all but the lowest 32 bits.
    pub fn vz(&self, r: usize) -> u8 { self.st.vz[r] }
    /// (whoever changes a register says so)
    pub fn vzset(&mut self, r: usize, v: u8) { self.st.vz[r] = v; for h in self.held.iter_mut() { if h.is_some_and(|h| h.of(r)) { *h = None; } } }
    /// Is this in one of xmm0 to xmm3?
    pub fn holds(&self, h: Held) -> Option<u8> { if !self.a.avx { return None; } (0..4).find(|x| self.held[*x as usize] == Some(h) && self.a.wrote >> x & 1 == 0) }
    /// From now on xmm`x` is that, until somebody writes there
    pub fn hold(&mut self, x: u8, h: Held) { self.held[x as usize] = Some(h); self.a.wrote &= !(1 << x); }
    /// One of the next instructions that can be done together with this one: `want` says yes to it, it changes only Vd and reads what `want` returns,
    /// and nobody in between touches those or can be interrupted, because then it would be done once more.
    pub fn partner(&self, d: usize, want: &dyn Fn(u32) -> Option<u32>) -> Option<u32> {
        let mut written = 1u32 << d;
        for k in self.at + 1..self.end.min(self.at + 16) {
            if self.done.contains(&k) { continue; }
            let x = &self.ins[k];
            if let Some(r) = want(x.i) { return if r & written == 0 { Some(k as u32) } else { None }; }
            if x.f.k != K::Op || x.f.slow || (x.f.vr | x.f.vw) >> d & 1 != 0 || matches!(x.i >> 25 & 15, 4 | 6 | 12 | 14 | 10 | 11) || point(x.i) { return None; }
            written |= x.f.vw;
        }
        None
    }
    /// Does nobody look at Xr any more after the next instruction, whichever way it goes?
    fn dead(&self, r: usize) -> bool {
        for x in &self.ins[(self.at + 2).min(self.end)..self.end] { if x.f.slow || x.f.r >> r & 1 != 0 { return false; } if x.f.w >> r & 1 != 0 { return true; } }
        self.out >> r & 1 == 0
    }
    pub fn word_at(&self, k: u32) -> u32 { self.ins[k as usize].i }
    pub fn is_done(&mut self, k: u32) { self.done.push(k as usize); }

    // ---- flags ----
    /// The next instruction of this machine destroys the flags. May use rax.
    pub fn clob(&mut self) { if self.st.fl != Fl::Mem { if self.keep != 0 && !self.st.saved { self.save(); } self.st.fl = Fl::Mem; self.st.saved = true; } }
    /// Write the flags to jf; those of whole numbers also stay where they are. Uses rax, and rcx after comparisons of numbers with a point.
    fn save(&mut self) {
        match self.st.fl {
            Fl::Mem => return,
            Fl::Fp => { self.a.call(self.s.fsave); self.st.fl = Fl::Mem; self.st.saved = true; return; }
            Fl::Fpx => { self.a.call(self.s.fsaver); self.st.fl = Fl::Mem; self.st.saved = true; return; }
            Fl::Add => { self.a.cmc(); self.st.fl = Fl::Sub; }
            Fl::Sub => {}
        }
        self.a.lahf();
        self.a.setcc(O, RAX);
        self.a.store16(jf(0), RAX);
        self.st.saved = true;
    }
    /// These flags (N, Z, C, V from bit 3 to 0) to where somebody else looks for them
    pub fn put_flags(&mut self, f: u32) { self.a.store16_i(jf(0), ((f >> 3 & 1) << 15 | (f >> 2 & 1) << 14 | (!f >> 1 & 1) << 8 | f & 1) as u16); }
    /// They are there now, and nowhere else.
    pub fn flags_there(&mut self) { self.st.fl = Fl::Mem; self.st.saved = true; }
    pub fn set_fl(&mut self, f: Fl) { self.st.fl = f; self.st.saved = false; }
    /// Bring the flags back from jf. Uses rax.
    fn restore(&mut self) { self.a.movzx(1, RAX, jf(0)); self.a.u8(0x04); self.a.u8(0x7f); self.a.sahf(); self.st.fl = Fl::Sub; self.st.saved = true; }
    /// Is any flag needed after this instruction?
    pub fn wants(&self) -> bool { self.need != 0 }
    /// The condition of this machine for one of the guest that is not "always". May use rax; the flags are ready afterwards.
    pub fn cond(&mut self, c: u32) -> Cc {
        let no = c & 1;
        let one = |v: u8| Cc::One(v ^ no as u8);
        match self.st.fl {
            Fl::Mem => {
                let (k, m) = match c >> 1 & 7 { 0 => (1, 0x40), 1 => { self.a.test8_i(Rm::M(jf(1)), 1); return one(E); } 2 => (1, 0x80), 3 => (0, 1), _ => { self.restore(); return self.cond(c); } };
                self.a.test8_i(Rm::M(jf(k)), m);
                one(NE)
            }
            Fl::Add if c >> 1 & 7 == 4 => { self.a.cmc(); self.st.fl = Fl::Sub; self.cond(c) }
            f @ (Fl::Add | Fl::Sub) => one([E, if f == Fl::Sub { AE } else { B }, S, O, A, GE, G][(c >> 1 & 7) as usize]),
            Fl::Fp => match c & 15 { 0 => Cc::And(E), 1 => Cc::Or(NE), 2 | 5 => Cc::Or(AE), 3 | 4 => Cc::And(B), 6 => Cc::One(P_), 7 => Cc::One(NP), 8 => Cc::Or(A), 9 => Cc::And(BE), 10 => Cc::One(AE), 11 => Cc::One(B), 12 => Cc::One(A), _ => Cc::One(BE) },
            Fl::Fpx => match c & 15 { 0 => Cc::And(E), 1 => Cc::Or(NE), 2 | 5 => Cc::One(BE), 3 | 4 => Cc::One(A), 6 => Cc::One(P_), 7 => Cc::One(NP), 8 => Cc::One(B), 9 => Cc::One(AE), 10 => Cc::And(BE), 11 => Cc::Or(A), 12 => Cc::And(B), _ => Cc::Or(AE) },
        }
    }
    /// Which order of a comparison of numbers with a point is better for who asks next? True: exchanged.
    pub fn next_cond(&self) -> bool {
        for x in self.ins[self.at + 1..self.end].iter() {
            if x.f.fr != 0 { let c = if x.i >> 25 == 0x2a { x.i & 15 } else { x.i >> 12 & 15 }; return matches!(c, 2..=5 | 8 | 9); }
            if x.f.fw != 0 { break; }
        }
        false
    }
    /// Jumps (short ones) that are taken if c does not hold
    pub fn unless(&mut self, c: Cc) -> Vec<usize> {
        match c {
            Cc::One(c) => vec![self.a.jcc8(c ^ 1)],
            Cc::And(c) => vec![self.a.jcc8(P_), self.a.jcc8(c ^ 1)],
            Cc::Or(c) => { let y = self.a.jcc8(P_); let n = self.a.jcc8(c ^ 1); self.a.to8(y); vec![n] }
        }
    }

    // ---- memory ----
    /// The next instruction of this machine may touch memory of the guest that is not there.
    pub fn trap(&mut self) {
        let fl = if self.st.saved { Fl::Mem } else { self.st.fl };
        let mut dirty = 0;
        for r in 0..32 {
            if self.dirty.0 >> r & 1 != 0 { dirty |= 1 << HOSTS.iter().position(|h| *h == self.map[r]).unwrap(); }
            if self.dirty.1 >> r & 1 != 0 { dirty |= 1 << (HOSTS.len() + VHOSTS.iter().position(|h| *h == self.vmap[r]).unwrap()); }
        }
        self.traps.push(Trap { at: self.a.len() as u32, pc: self.pc, fl, dirty });
    }
    /// [Xn or SP + d]; may use rcx
    pub fn ea(&mut self, n: usize, d: i64) -> Mem { let b = self.srcsp(n, RCX); at(b, d as i32) }
    /// [Xn or SP + an extended register]; may use rcx and rdx
    fn ea_x(&mut self, n: usize, m: usize, opt: u32, s: u8) -> Mem {
        let b = self.srcsp(n, RCX);
        if m == 31 { return at(b, 0); }
        let mut x = match opt { 2 => { let r = self.rm(m); self.a.mov(false, RDX, r); RDX } 6 => { let r = self.rm(m); self.a.movsx(2, true, RDX, r); RDX } _ => self.src(m, RDX) };
        let mut s = s;
        if s == 4 { self.a.lea(true, RDX, idx(x, x, 0, 0)); x = RDX; s = 3; }
        idx(b, x, s, 0)
    }
    /// Xn or SP += d, whose old value may be in rcx
    fn bump(&mut self, n: usize, d: i64) { let b = match self.map[n] { NOH => RCX, h => h }; self.a.lea(true, b, at(b, d as i32)); self.putsp(n, b); }
    fn access(&mut self, i: u32, t: usize, m: Mem) {
        let (sz, opc) = ((i >> 30) as u8, i >> 22 & 3);
        if sz == 3 && opc == 2 { return; }
        if opc == 0 { return self.write(sz, t, m); }
        let h = self.dst(t, RAX);
        self.trap();
        match (sz, opc) { (3, _) => self.a.mov(true, h, m), (n, 1) => self.a.movzx(n, h, m), (n, 2) => self.a.movsx(n, true, h, m), (n, _) => self.a.movsx(n, false, h, m) }
        self.put(t, h);
    }
    fn write(&mut self, sz: u8, t: usize, m: Mem) {
        if t == 31 { self.trap(); match sz { 0 => self.a.store8_i(m, 0), 1 => self.a.store16_i(m, 0), n => self.a.store_i(n == 3, m, 0) } return; }
        let h = self.src(t, RAX);
        self.trap();
        match sz { 0 => self.a.store8(m, h), 1 => self.a.store16(m, h), n => self.a.store(n == 3, m, h) }
    }
    fn memory(&mut self) {
        let i = self.i;
        let (t, n) = (rd(i), rn(i));
        let v = i >> 26 & 1 != 0;
        let two = (i >> 10 & 31) as usize;
        match i >> 28 & 3 {
            0 if v => self.structs(),
            0 => {
                let (sz, o2, l, o1) = ((i >> 30) as u8, i >> 23 & 1 != 0, i >> 22 & 1 != 0, i >> 21 & 1 != 0);
                if o1 { return self.call_slow(); }
                if o2 {
                    let m = self.ea(n, 0);
                    if l { let h = self.dst(t, RAX); self.trap(); if sz == 3 { self.a.mov(true, h, m); } else { self.a.movzx(sz, h, m); } self.put(t, h); }
                    // a load that follows must not come before it: an exchange sees to that
                    else if self.many { if t == 31 { self.a.movi(RAX, 0); } else { let h = self.src(t, RAX); if h != RAX { self.a.mov(true, RAX, h); } } self.trap(); self.a.xchg(sz, m, RAX); }
                    else { self.lone = true; self.write(sz, t, m); }
                    return;
                }
                let (excl, seen) = (cpu(offset_of!(Cpu, excl)), cpu(offset_of!(Cpu, seen)));
                if l {
                    let m = self.ea(n, 0);
                    let h = self.dst(t, RAX);
                    let r = if h == m.b { RAX } else { h };
                    self.trap();
                    if sz == 3 { self.a.mov(true, r, m); } else { self.a.movzx(sz, r, m); }
                    self.a.store(true, excl, m.b);
                    self.a.store(true, seen, r);
                    self.put(t, r);
                } else {
                    self.clob();
                    let m = self.ea(n, 0);
                    self.a.movi(RDX, 1);
                    self.a.alu_m(CMP, true, excl, m.b);
                    let j = self.a.jcc8(NE);
                    if self.many {
                        // only if there is still what was read
                        if t == 31 { self.a.movi(RDX, 0); } else { let h = self.src(t, RDX); if h != RDX { self.a.mov(true, RDX, h); } }
                        self.a.mov(true, RAX, seen);
                        self.trap();
                        self.a.cmpxchg(sz, m, RDX);
                        self.a.setcc(NE, RDX);
                        self.a.movzx(0, RDX, Rm::R(RDX));
                    } else {
                        self.lone = true;
                        self.write(sz, t, m);
                        self.a.movi(RDX, 0);
                    }
                    self.a.store_i(true, excl, 0);
                    self.a.to8(j);
                    self.put(rm(i), RDX);
                }
            }
            1 => {
                if i >> 24 & 1 != 0 { let m = self.ea(n, sext((i >> 12 & 0x1ff) as u64, 9) as i64); return self.access(i, t, m); }
                // a constant next to the code
                let a = self.pc.wrapping_add(sext((i >> 5 & 0x7ffff) as u64, 19) << 2);
                if i >> 30 == 3 { return; }
                self.a.movi(RCX, a);
                let m = at(RCX, 0);
                if v { return self.vaccess(2 + (i >> 30), true, t, m); }
                let h = self.dst(t, RAX);
                self.trap();
                match i >> 30 { 0 => self.a.mov(false, h, m), 1 => self.a.mov(true, h, m), _ => self.a.movsx(2, true, h, m) }
                self.put(t, h);
            }
            2 => {
                let (opc, l, mode) = (i >> 30, i >> 22 & 1 != 0, i >> 23 & 3);
                let s = if v { 2 + opc } else { 2 + (opc >> 1) };
                let off = (sext((i >> 15 & 0x7f) as u64, 7) << s) as i64;
                let m = self.ea(n, if mode == 1 { 0 } else { off });
                let m2 = Mem { d: m.d + (1 << s), ..m };
                if v { self.vaccess(s, l, t, m); self.vaccess(s, l, two, m2); }
                else if l {
                    let (h, h2) = (self.dst(t, RAX), self.dst(two, RDX));
                    let one = |g: &mut Gen, h: u8, m: Mem| { g.trap(); if opc == 1 { g.a.movsx(2, true, h, m) } else { g.a.mov(s == 3, h, m) } };
                    // the register with the address is the last to change
                    if h == m.b { one(self, h2, m2); one(self, h, m); } else { one(self, h, m); one(self, h2, m2); }
                    if mode & 1 != 0 && (n == 31 || t != n && two != n) { self.bump(n, off); }
                    self.put(t, h);
                    self.put(two, h2);
                    return;
                } else {
                    let h = if t == 31 { NOH } else { self.src(t, RAX) };
                    let h2 = if two == 31 { NOH } else { self.src(two, RDX) };
                    for (h, m) in [(h, m), (h2, m2)] { self.trap(); if h == NOH { self.a.store_i(s == 3, m, 0); } else { self.a.store(s == 3, m, h); } }
                }
                if mode & 1 != 0 { self.bump(n, off); }
            }
            _ => {
                let sc = if v && i >> 23 & 1 != 0 { 4 } else { i >> 30 };
                let go = |g: &mut Gen, m: Mem| if v { g.vaccess(sc, i >> 22 & 1 != 0, t, m) } else { g.access(i, t, m) };
                if i >> 24 & 1 != 0 { let m = self.ea(n, ((i >> 10 & 0xfff) as i64) << sc); return go(self, m); }
                if i >> 21 & 1 != 0 {
                    if i >> 10 & 3 != 2 { return self.call_slow(); }
                    let m = self.ea_x(n, rm(i), i >> 13 & 7, if i >> 12 & 1 != 0 { sc as u8 } else { 0 });
                    return go(self, m);
                }
                let off = sext((i >> 12 & 0x1ff) as u64, 9) as i64;
                let mode = i >> 10 & 3;
                let m = self.ea(n, if mode == 1 { 0 } else { off });
                go(self, m);
                if mode & 1 != 0 { self.bump(n, off); }
            }
        }
    }

    // ---- all but the last instruction of a block ----
    /// The interpreter does this one.
    pub fn call_slow(&mut self) {
        if self.st.fl != Fl::Mem && !self.st.saved && (self.need | self.keep) != 0 { self.save(); }
        self.slow.push(self.i);
        let p = self.a.len() + 1;
        self.a.call(self.a.at);
        note(&mut self.r_slow, self.dirty, p);
        self.a.u32(self.pc.wrapping_sub(self.lo) as u32);
        self.st = CLEAN;
    }
    /// These jumps are taken when the result is not what the guest expects: the interpreter does the instruction again.
    pub fn later(&mut self, j: Vec<usize>) { self.odd.push((j, self.pc, 0, self.dirty)); }
    /// The next instruction, if it belongs to this block
    pub fn peek(&self) -> Option<u32> { if self.at + 1 < self.end { Some(self.ins[self.at + 1].i) } else { None } }
    pub fn skip_one(&mut self) { self.skip += 1; }
    fn one(&mut self, f: Info) {
        let i = self.i;
        // what looks at flags wants to find them, even if nobody needs them afterwards
        if f.slow { self.keep |= f.fr; return match i >> 25 & 15 { 4 | 6 | 12 | 14 if i >> 26 & 1 != 0 => self.memory(), _ => self.call_slow() }; }
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let sf = i >> 31 != 0;
        match i >> 25 & 15 {
            8 | 9 => match i >> 23 & 7 {
                0 | 1 => { let imm = sext(((i >> 5 & 0x7ffff) << 2 | i >> 29 & 3) as u64, 21); let v = if sf { (self.pc & !0xfff).wrapping_add(imm << 12) } else { self.pc.wrapping_add(imm) };
                    // the lower part of an address, right after its page
                    if let Some(x) = self.peek() { if sf && d != 31 && x >> 22 == 0x91000000 >> 22 && rd(x) == d && rn(x) == d { self.skip_one(); return self.constant(d, v.wrapping_add((x >> 10 & 0xfff) as u64)); } }
                    self.constant(d, v); }
                2 => { let v = ((i >> 10 & 0xfff) << (12 * (i >> 22 & 1))) as i32; self.addsub(sf, i >> 30 & 1 != 0, i >> 29 & 1 != 0, d, n, V::I(v), true); }
                4 => { let k = bitmask(i >> 22 & 1, i >> 16 & 63, i >> 10 & 63).unwrap(); self.logic(sf, i >> 29 & 3, false, d, n, V::K(if sf { k } else { k as u32 as u64 }), true); }
                5 => self.wide(),
                6 => self.bits(),
                _ => {
                    let l = (i >> 10 & 63) as u8;
                    if n == m && n != 31 { self.clob(); let h = self.dst(d, RAX); let r = self.rm(n); if l == 0 { self.a.mov(sf, h, r); } else if self.a.bmi { self.a.rorx(sf, h, r, l); } else { self.a.mov(sf, h, r); self.a.shift_i(ROR, sf, h, l); } return self.put(d, h); }
                    self.clob();
                    let r = self.rmz(m, RAX);
                    self.a.mov(sf, RAX, r);
                    if l != 0 { let s = self.src(n, RDX); self.a.shrd(sf, RAX, s, l); }
                    self.put(d, RAX);
                }
            },
            10 | 11 => self.system(),
            4 | 6 | 12 | 14 => self.memory(),
            5 | 13 => {
                if i >> 28 & 1 == 0 {
                    let (ty, k) = (i >> 22 & 3, (i >> 10 & 63) as u8);
                    if i >> 24 & 1 == 0 { return self.logic(sf, i >> 29 & 3, i >> 21 & 1 != 0, d, n, V::S(m, ty, k), false); }
                    let (sub, fl) = (i >> 30 & 1 != 0, i >> 29 & 1 != 0);
                    if i >> 21 & 1 == 0 { return self.addsub(sf, sub, fl, d, n, V::S(m, ty, k), false); }
                    return self.addsub(sf, sub, fl, d, n, V::X(m, i >> 13 & 7, i >> 10 & 7), true);
                }
                if i >> 24 & 1 != 0 { return self.mul(); }
                match i >> 21 & 7 { 0 => self.adc(), 2 => self.ccmp(), 4 => self.csel(), _ => if i >> 30 & 1 == 0 { self.two() } else { self.oneop() } }
            }
            _ => self.simd(),
        }
    }
    pub fn constant(&mut self, d: usize, v: u64) { if d == 31 { return; } if self.map[d] == NOH && v as i32 as i64 as u64 == v { self.a.store_i(true, slot(d), v as i32); return; } let h = self.dst(d, RAX); self.a.movi(h, v); self.put(d, h); }
    fn wide(&mut self) {
        let i = self.i;
        let (d, sh, sf) = (rd(i), (i >> 21 & 3) * 16, i >> 31 != 0);
        let v = ((i >> 5 & 0xffff) as u64) << sh;
        match i >> 29 & 3 {
            k @ (0 | 2) => {
                // the instructions that follow may change parts of it: only the last form counts
                let mut v = if k == 2 { v } else { !v };
                while let Some(x) = self.ins.get(self.at + 1 + self.skip) {
                    if self.at + 1 + self.skip >= self.end || x.i >> 23 & 0xff != 0xe5 || rd(x.i) != d || x.i >> 31 != i >> 31 { break; }
                    let sh = (x.i >> 21 & 3) * 16;
                    v = v & !(0xffff << sh) | ((x.i >> 5 & 0xffff) as u64) << sh;
                    self.skip += 1;
                }
                self.constant(d, if sf { v } else { v as u32 as u64 })
            }
            _ => {
                if d == 31 { return; }
                self.clob();
                let h = self.dst(d, RAX);
                let r = self.rm(d);
                self.a.mov(sf, h, r);
                match (sf, sh) {
                    (_, 0) => { self.a.alu_i(AND, sf, h, !0xffff); self.a.alu_i(OR, sf, h, v as i32); }
                    (false, _) => { self.a.movzx(1, h, h); self.a.alu_i(OR, false, h, v as u32 as i32); }
                    _ => { self.a.movi(RCX, !(0xffffu64 << sh)); self.a.alu(AND, true, h, RCX); if v != 0 { self.a.movi(RCX, v); self.a.alu(OR, true, h, RCX); } }
                }
                self.put(d, h);
            }
        }
    }
    /// The second operand in a form that fits: made in `t` if it takes work.
    fn operand(&mut self, w: bool, v: V, t: u8) -> Rm {
        match v {
            V::I(k) => { self.a.movi(t, k as i64 as u64); Rm::R(t) }
            V::K(k) => { self.a.movi(t, k); Rm::R(t) }
            V::S(m, _, _) if m == 31 => { self.a.movi(t, 0); Rm::R(t) }
            V::S(m, _, 0) => self.rm(m),
            V::S(m, ty, n) => { let r = self.rm(m); if ty == 3 && self.a.bmi { self.a.rorx(w, t, r, n); } else { self.a.mov(w, t, r); self.a.shift_i([SHL, SHR, SAR, ROR][ty as usize], w, t, n); } Rm::R(t) }
            V::X(m, _, _) if m == 31 => { self.a.movi(t, 0); Rm::R(t) }
            V::X(m, opt, sh) => {
                let r = self.rm(m);
                if sh == 0 && (opt & 3 == 3 || !w && opt & 3 == 2) { return r; }
                match opt { 0 | 1 => self.a.movzx(opt as u8, t, r), 2 => self.a.mov(false, t, r), 4 | 5 => self.a.movsx(opt as u8 & 3, true, t, r), 6 => self.a.movsx(2, true, t, r), _ => self.a.mov(true, t, r) }
                if sh != 0 { self.a.shift_i(SHL, w, t, sh as u8); }
                Rm::R(t)
            }
        }
    }
        /// d = n + v or n - v. `sp`: register 31 means the stack pointer, for d only if the flags are not set.
    fn addsub(&mut self, w: bool, sub: bool, setf: bool, d: usize, n: usize, v: V, sp: bool) {
        let fl = setf && self.wants();
        let spd = sp && !setf;
        let (dst, put): (fn(&Gen, usize, u8) -> u8, fn(&mut Gen, usize, u8)) = if spd { (Gen::dstsp, Gen::putsp) } else { (Gen::dst, Gen::put) };
        if setf && !fl && d == 31 { return; }
        let hd = dst(self, d, RAX);
        if !fl {
            // without flags, and without touching those that are there if that is easy
            let live = self.st.fl != Fl::Mem && self.keep != 0;
            match v {
                V::I(k) => {
                    let k = if sub { k.wrapping_neg() } else { k };
                    let zr = n == 31 && !sp;
                    if zr { let c = k as i64 as u64; return if spd { self.a.movi(hd, c); put(self, d, hd) } else { self.constant(d, if w { c } else { c as u32 as u64 }) }; }
                    if d == n && self.map[n] == NOH && w && !live { self.clob(); self.a.alu_i(ADD, true, slot(n), k); return; }
                    let hn = self.srcsp(n, RAX);
                    if k == 0 { self.a.mov(w, hd, hn); } else if hn == hd && !live { self.clob(); self.a.alu_i(ADD, w, hd, k); } else { self.a.lea(w, hd, at(hn, k)); }
                    return put(self, d, hd);
                }
                V::S(m, 0, s @ 0..=3) if !sub && n != 31 && m != 31 => {
                    if s == 0 && w && self.map[d.min(31)] == NOH && !live && (d == n || d == m) && d != 31 { self.clob(); let h = self.src(if d == n { m } else { n }, RAX); self.a.alu_m(ADD, true, slot(d), h); return; }
                    let hn = self.src(n, RAX);
                    if s == 0 && hd == hn && hd != RAX && !live { self.clob(); let r = self.rm(m); self.a.alu(ADD, w, hd, r); }
                    else { let hm = self.src(m, RDX); self.a.lea(w, hd, idx(hn, hm, s, 0)); }
                    return put(self, d, hd);
                }
                V::X(m, opt, s @ 0..=3) if !sub && m != 31 && (w || opt & 3 != 3) => {
                    let r = self.operand(w, V::X(m, opt, 0), RDX);
                    let x = match r { Rm::R(x) => x, r => { self.a.mov(w, RDX, r); RDX } };
                    let hn = self.srcsp(n, RAX);
                    self.a.lea(w, hd, idx(hn, x, s as u8, 0));
                    return put(self, d, hd);
                }
                _ => {}
            }
        }
        self.clob();
        // comparisons
        if fl && d == 31 {
            if sub {
                if let V::I(k) = v { let h = if sp { self.srcsp(n, RAX) } else { self.src(n, RAX) }; if k == 0 { self.a.test(w, h, h); } else { self.a.alu_i(CMP, w, h, k); } return self.set_fl(Fl::Sub); }
                let r = self.operand(w, v, RDX);
                let h = if sp { self.srcsp(n, RAX) } else { self.src(n, RAX) };
                self.a.alu(CMP, w, h, r);
                return self.set_fl(Fl::Sub);
            }
        }
        let op = if sub { SUB } else { ADD };
        if n == 31 && !sp && sub {
            // d = -v
            let r = self.operand(w, v, RDX);
            let h = if d == 31 { RAX } else { hd };
            self.a.mov(w, h, r);
            self.a.g3(NEG, w, h);
            put(self, d, h);
            if fl { self.set_fl(Fl::Sub); }
            return;
        }
        let k = if let V::I(k) = v { Some(k) } else { None };
        let r = if k.is_none() { self.operand(w, v, RDX) } else { Rm::R(NOH) };
        let hn = if sp { self.srcsp(n, RAX) } else { self.src(n, RAX) };
        let h = if Rm::R(hd) == r && hd != hn { RAX } else { hd };
        if h != hn { self.a.mov(w, h, hn); }
        match k { Some(k) => self.a.alu_i(op, w, h, k), None => self.a.alu(op, w, h, r) }
        put(self, d, h);
        if fl { self.set_fl(if sub { Fl::Sub } else { Fl::Add }); }
    }
    fn logic(&mut self, w: bool, op: u32, not: bool, d: usize, n: usize, v: V, imm: bool) {
        let fl = op == 3 && self.wants();
        let spd = imm && op != 3;
        if op == 3 && !fl && d == 31 { return; }
        let hd = if spd { self.dstsp(d, RAX) } else { self.dst(d, RAX) };
        let put = |g: &mut Gen, h: u8| if spd { g.putsp(d, h) } else { g.put(d, h) };
        if n == 31 && op == 1 {
            if let (V::S(31, ..), false) = (v, not) { return self.constant(d, 0); }
            // a move
            match v { V::K(k) => { self.a.movi(hd, k); return put(self, hd); } V::S(m, _, 0) if m != 31 => { let r = self.rm(m); if not { self.a.mov(w, hd, r); self.a.g3(NOT, w, hd); } else if self.map[d.min(31)] == NOH && !spd && d != 31 && w && matches!(r, Rm::R(_)) { if let Rm::R(h) = r { self.a.store(true, slot(d), h); return; } } else { self.a.mov(w, hd, r); } return put(self, hd); } _ => {} }
        }
        self.clob();
        let x = [AND, OR, XOR, AND][op as usize];
        if let V::K(k) = v {
            // constants of 32 bits, extended with their sign or without
            let short = k as i32 as i64 as u64 == k || !w;
            let half = x == AND;
            let (w, k32) = if short { (w, Some(k as u32 as i32)) } else if half && k >> 31 == 0 { (false, Some(k as i32)) } else if half && k >> 32 == 0 && !fl { (false, Some(k as u32 as i32)) } else { (w, None) };
            let hn = self.src(n, RAX);
            match k32 {
                Some(k) => { if fl && d == 31 { self.a.test_i(w, hn, k); return self.set_fl(Fl::Add); } if hd != hn { self.a.mov(w, hd, hn); } self.a.alu_i(x, w, hd, k); }
                None => { self.a.movi(RDX, k); if fl && d == 31 { self.a.test(w, hn, RDX); return self.set_fl(Fl::Add); } if hd != hn { self.a.mov(w, hd, hn); } self.a.alu(x, w, hd, RDX); }
            }
            put(self, hd);
            if fl { self.set_fl(Fl::Add); }
            return;
        }
        let mut r = self.operand(w, v, RDX);
        if not {
            if x == AND && self.a.bmi && matches!(r, Rm::R(_)) {
                let Rm::R(q) = r else { unreachable!() };
                let s = self.rmz(n, RAX);
                self.a.andn(w, hd, q, s);
                put(self, hd);
                if fl { self.set_fl(Fl::Add); }
                return;
            }
            self.a.mov(w, RDX, r);
            self.a.g3(NOT, w, RDX);
            r = Rm::R(RDX);
        }
        let hn = self.src(n, RAX);
        if fl && d == 31 { match r { Rm::R(q) => self.a.test(w, hn, q), r => { self.a.mov(w, RDX, r); self.a.test(w, hn, RDX); } } return self.set_fl(Fl::Add); }
        if r == Rm::R(hd) { self.a.alu(x, w, hd, hn); } else { if hd != hn { self.a.mov(w, hd, hn); } self.a.alu(x, w, hd, r); }
        put(self, hd);
        if fl { self.set_fl(Fl::Add); }
    }
    /// SBFM, BFM, UBFM
    fn bits(&mut self) {
        let i = self.i;
        let w = i >> 31 != 0;
        let (d, n) = (rd(i), rn(i));
        let (r, s) = (i >> 16 & 63, i >> 10 & 63);
        let sz = if w { 64 } else { 32 };
        if d == 31 { return; }
        let h = self.dst(d, RAX);
        if n == 31 && i >> 29 & 3 != 1 { return self.constant(d, 0); }
        let op = i >> 29 & 3;
        if op != 1 {
            let q = self.rm(n);
            // extensions
            if r == 0 && s < sz - 1 { if let Some(k) = match s { 7 => Some(0), 15 => Some(1), 31 => Some(2), _ => None } { if op == 0 { self.a.movsx(k, w, h, q); } else { self.a.movzx(k, h, q); } return self.put(d, h); } }
            if r == 0 && s == sz - 1 { self.a.mov(w, h, q); return self.put(d, h); }
            // a field that starts and ends with a byte, in memory
            if let (Rm::M(m), true) = (q, op == 2 && s >= r && r & 7 == 0) { if let Some(k) = match s - r { 7 => Some(0), 15 => Some(1), 31 => Some(2), _ => None } { self.a.movzx(k, h, Mem { d: m.d + r as i32 / 8, ..m }); return self.put(d, h); } }
            let live = self.st.fl != Fl::Mem && self.keep != 0;
            if op == 2 && s + 1 == r && live && sz - r == 1 { let x = self.src(n, RDX); self.a.lea(w, h, idx(x, x, 0, 0)); return self.put(d, h); }
        }
        self.clob();
        match op {
            2 => {
                let q = self.rm(n);
                if s == sz - 1 { self.a.mov(w, h, q); self.a.shift_i(SHR, w, h, r as u8); }
                else if s + 1 == r { self.a.mov(w, h, q); self.a.shift_i(SHL, w, h, (sz - r) as u8); }
                else if s >= r {
                    let k = s - r + 1;
                    if s == 31 { self.a.mov(false, h, q); self.a.shift_i(SHR, false, h, r as u8); }
                    else if k < 32 { let nar = !w || s < 32; self.a.mov(!nar, h, q); if r != 0 { self.a.shift_i(SHR, !nar, h, r as u8); } if k == 8 || k == 16 { self.a.movzx((k == 16) as u8, h, h); } else { self.a.alu_i(AND, false, h, ((1u64 << k) - 1) as i32); } }
                    else { self.a.mov(true, h, q); self.a.shift_i(SHL, true, h, (63 - s) as u8); self.a.shift_i(SHR, true, h, (63 - s + r) as u8); }
                } else {
                    let k = s + 1;
                    let l = (sz - r) as u8;
                    if k == 8 || k == 16 { self.a.movzx((k == 16) as u8, h, q); } else if k == 32 { self.a.mov(false, h, q); } else if k < 32 { self.a.mov(false, h, q); self.a.alu_i(AND, false, h, ((1u64 << k) - 1) as i32); } else { self.a.mov(true, h, q); self.a.shift_i(SHL, true, h, (64 - k) as u8); self.a.shift_i(SHR, true, h, (r - s - 1) as u8); return self.put(d, h); }
                    self.a.shift_i(SHL, w, h, l);
                }
            }
            0 => {
                let q = self.rm(n);
                if s == sz - 1 { self.a.mov(w, h, q); self.a.shift_i(SAR, w, h, r as u8); return self.put(d, h); }
                self.a.mov(w, h, q);
                self.a.shift_i(SHL, w, h, (sz - 1 - s) as u8);
                let k = if s >= r { sz - 1 - s + r } else { r - s - 1 };
                if k != 0 { self.a.shift_i(SAR, w, h, k as u8); }
            }
            _ => {
                // into d, whose other bits stay
                let (k, from, to) = if s >= r { (s - r + 1, r, 0) } else { (s + 1, 0, sz - r) };
                let q = self.rmz(n, RDX);
                self.a.mov(w, RDX, q);
                if from != 0 { self.a.shift_i(SHR, w, RDX, from as u8); }
                if k + from < sz && k + to < sz || k + from < sz && to == 0 { if k < 32 { self.a.alu_i(AND, false, RDX, ((1u64 << k) - 1) as i32); } else if k == 32 { self.a.mov(false, RDX, RDX); } else { self.a.shift_i(SHL, true, RDX, (64 - k) as u8); self.a.shift_i(SHR, true, RDX, (64 - k) as u8); } }
                if to != 0 { self.a.shift_i(SHL, w, RDX, to as u8); }
                let c = !((if k == 64 { !0 } else { (1u64 << k) - 1 }) << to);
                let q = self.rm(d);
                if self.map[d] == NOH { self.a.mov(w, h, q); }
                if !w { self.a.alu_i(AND, false, h, c as u32 as i32); } else if c as i32 as i64 as u64 == c { self.a.alu_i(AND, true, h, c as i32); } else if c == 0xffff_ffff { self.a.mov(false, h, h); } else { self.a.movi(RCX, c); self.a.alu(AND, true, h, RCX); }
                self.a.alu(OR, w, h, RDX);
            }
        }
        self.put(d, h);
    }
    fn adc(&mut self) {
        let i = self.i;
        let (w, sub, setf) = (i >> 31 != 0, i >> 30 & 1 != 0, i >> 29 & 1 != 0);
        let (d, n, m) = (rd(i), rn(i), rm(i));
        if self.keep != 0 && !setf && self.st.fl != Fl::Mem && !self.st.saved { self.save(); }
        // the carry where adc or sbb look for it
        match self.st.fl {
            Fl::Fp | Fl::Fpx => { self.save(); self.a.bt_i(false, jf(0), 8); if !sub { self.a.cmc(); } }
            Fl::Mem => { self.a.bt_i(false, jf(0), 8); if !sub { self.a.cmc(); } }
            f => if (f == Fl::Add) == sub { self.a.cmc(); }
        }
        let r = self.rmz(m, RDX);
        let h = self.src(n, RAX);
        self.a.mov(true, RAX, h);
        self.a.alu(if sub { SBB } else { ADC }, w, RAX, r);
        self.put(d, RAX);
        self.st.fl = Fl::Mem;
        self.st.saved = true;
        if setf && self.wants() { self.set_fl(if sub { Fl::Sub } else { Fl::Add }); }
    }
    fn ccmp(&mut self) {
        let i = self.i;
        let (w, sub, c) = (i >> 31 != 0, i >> 30 & 1 != 0, i >> 12 & 15);
        if !self.wants() { return; }
        let cc = if c < 14 { Some(self.cond(c)) } else { None };
        let no = cc.map(|c| self.unless(c));
        let v = if i >> 11 & 1 != 0 { V::I((i >> 16 & 31) as i32) } else { V::S(rm(i), 0, 0) };
        let n = rn(i);
        let k = if let V::I(k) = v { Some(k) } else { None };
        let r = if k.is_none() { self.operand(w, v, RDX) } else { Rm::R(0) };
        let h = self.src(n, RAX);
        if sub { match k { Some(k) => self.a.alu_i(CMP, w, h, k), None => self.a.alu(CMP, w, h, r) } }
        else { self.a.mov(true, RAX, h); match k { Some(k) => self.a.alu_i(ADD, w, RAX, k), None => self.a.alu(ADD, w, RAX, r) } self.a.cmc(); }
        if let Some(no) = no {
            let j = self.a.jmp8();
            for x in no { self.a.to8(x); }
            let f = i & 15;
            self.a.movi(RAX, ((f >> 3 & 1) << 15 | (f >> 2 & 1) << 14 | (!f >> 1 & 1) << 8 | f & 1) as u64);
            self.a.u8(0x04);
            self.a.u8(0x7f);
            self.a.sahf();
            self.a.to8(j);
        }
        self.set_fl(Fl::Sub);
    }
    fn csel(&mut self) {
        let i = self.i;
        let (w, c) = (i >> 31 != 0, i >> 12 & 15);
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let op = (i >> 30 & 1) << 1 | i >> 10 & 1;
        if d == 31 { return; }
        let h = self.dst(d, RAX);
        if c >= 14 { let r = self.rmz(n, RAX); self.a.mov(w, h, r); return self.put(d, h); }
        let cc = self.cond(c);
        if let (31, 31, 1, Cc::One(x)) = (n, m, op, cc) { self.a.setcc(x ^ 1, RAX); self.a.movzx(0, h, RAX); return self.put(d, h); }
        // the other value, changed as the instruction says; without touching the flags
        let r = self.rmz(m, RCX);
        let other = if op == 0 { r } else {
            match (op, r) { (1, Rm::R(q)) => self.a.lea(w, RCX, at(q, 1)), (1, r) => { self.a.mov(w, RCX, r); self.a.lea(w, RCX, at(RCX, 1)); } (_, r) => { self.a.mov(true, RCX, r); self.a.g3(NOT, w, RCX); if op == 3 { self.a.lea(w, RCX, at(RCX, 1)); } } }
            Rm::R(RCX)
        };
        let r = self.rmz(n, RDX);
        match cc {
            Cc::One(x) => {
                if r == Rm::R(h) { self.a.cmov(x ^ 1, w, h, other); }
                else { self.a.mov(w, h, other); self.a.cmov(x, w, h, r); }
                self.put(d, h);
            }
            Cc::And(x) => { self.a.mov(w, RDX, r); self.a.cmov(P_, w, RDX, other); self.a.cmov(x ^ 1, w, RDX, other); self.put(d, RDX); }
            Cc::Or(x) => { self.a.mov(w, RCX, other); self.a.cmov(x, w, RCX, r); self.a.cmov(P_, w, RCX, r); self.put(d, RCX); }
        }
    }
    fn mul(&mut self) {
        let i = self.i;
        let w = i >> 31 != 0;
        let (d, n, m, a) = (rd(i), rn(i), rm(i), (i >> 10 & 31) as usize);
        let sub = i >> 15 & 1 != 0;
        if d == 31 { return; }
        self.clob();
        let h = self.dst(d, RAX);
        match i >> 21 & 7 {
            k @ (2 | 6) => { let r = self.rmz(n, RAX); self.a.mov(true, RAX, r); let r = self.rmz(m, RDX); self.a.g3(if k == 2 { IMUL } else { MUL }, true, r); return self.put(d, RDX); }
            0 => {
                if a == 31 && !sub {
                    let (rn_, rm_) = (self.rmz(n, RAX), self.rmz(m, RDX));
                    if rm_ == Rm::R(h) { self.a.imul(w, h, rn_); } else { self.a.mov(w, h, rn_); self.a.imul(w, h, rm_); }
                    return self.put(d, h);
                }
                let r = self.rmz(n, RAX);
                self.a.mov(w, RAX, r);
                let r = self.rmz(m, RDX);
                self.a.imul(w, RAX, r);
            }
            k => {
                let (rn_, rm_) = (self.rmz(n, RAX), self.rmz(m, RDX));
                if k == 1 { self.a.movsx(2, true, RAX, rn_); self.a.movsx(2, true, RDX, rm_); } else { self.a.mov(false, RAX, rn_); self.a.mov(false, RDX, rm_); }
                self.a.imul(true, RAX, RDX);
            }
        }
        if a == 31 { if sub { self.a.g3(NEG, w, RAX); } if !w { self.a.mov(false, RAX, RAX); } return self.put(d, RAX); }
        if sub {
            let r = self.rm(a);
            if self.map[a] == h && h != NOH && h != RAX { self.a.alu(SUB, w, h, RAX); } else { self.a.g3(NEG, w, RAX); self.a.alu(ADD, w, RAX, r); return self.put(d, RAX); }
        } else {
            match self.map[a] { NOH => { self.a.alu(ADD, w, RAX, slot(a)); return self.put(d, RAX); } q => self.a.lea(w, h, idx(q, RAX, 0, 0)) }
        }
        self.put(d, h);
    }
    fn two(&mut self) {
        let i = self.i;
        let w = i >> 31 != 0;
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let op = i >> 10 & 63;
        if d == 31 { return; }
        match op {
            2 | 3 => {
                self.clob();
                let r = self.rmz(m, RCX);
                self.a.mov(w, RCX, r);
                self.a.movi(RAX, 0);
                self.a.test(w, RCX, RCX);
                let z = self.a.jcc8(E);
                let r = self.rmz(n, RAX);
                self.a.mov(w, RAX, r);
                if op == 2 {
                    let mut end = None;
                    if w {
                        // dividing 64 bits is slow on many machines, and seldom necessary
                        self.a.mov(true, RDX, RAX);
                        self.a.alu(OR, true, RDX, RCX);
                        self.a.shift_i(SHR, true, RDX, 32);
                        let far = self.a.jcc8(NE);
                        self.a.g3(DIV, false, RCX);
                        end = Some(self.a.jmp8());
                        self.a.to8(far);
                    }
                    self.a.alu(XOR, false, RDX, RDX);
                    self.a.g3(DIV, w, RCX);
                    if let Some(e) = end { self.a.to8(e); }
                } else {
                    self.a.alu_i(CMP, w, RCX, -1);
                    let neg = self.a.jcc8(E);
                    self.a.cqo(w);
                    self.a.g3(IDIV, w, RCX);
                    let end = self.a.jmp8();
                    self.a.to8(neg);
                    self.a.g3(NEG, w, RAX);
                    self.a.to8(end);
                }
                self.a.to8(z);
                self.put(d, RAX);
            }
            8..=11 => {
                if self.a.bmi && op != 11 {
                    let c = self.src(m, RCX);
                    let r = self.rmz(n, RAX);
                    let h = self.dst(d, RAX);
                    self.a.shiftx([SHL, SHR, SAR][op as usize - 8], w, h, r, c);
                    return self.put(d, h);
                }
                self.clob();
                let r = self.rmz(m, RCX);
                self.a.mov(false, RCX, r);
                let r = self.rmz(n, RAX);
                self.a.mov(w, RAX, r);
                self.a.shift([SHL, SHR, SAR, ROR][op as usize - 8], w, RAX);
                self.put(d, RAX);
            }
            20..=23 => {
                let c = self.src(m, RDX);
                let r = self.rmz(n, RAX);
                self.a.mov(false, RAX, r);
                self.a.crc32c(op as u8 & 3, RAX, c);
                self.put(d, RAX);
            }
            _ => self.call_slow(),
        }
    }
    fn oneop(&mut self) {
        let i = self.i;
        let w = i >> 31 != 0;
        let (d, n) = (rd(i), rn(i));
        if i >> 16 & 31 == 1 || d == 31 { return; }
        let h = self.dst(d, RAX);
        let op = i >> 10 & 63;
        if n == 31 && op != 4 { return if op == 5 { self.constant(d, if w { 63 } else { 31 }) } else { self.constant(d, 0) }; }
        if n == 31 { return self.constant(d, if w { 64 } else { 32 }); }
        let r = self.rm(n);
        // the place of the lowest bit that is set: rbit and then clz, if nobody else wants what the first one makes
        if let (0, Some(x), true) = (op, self.peek(), self.a.bmi) {
            let e = rd(x);
            if x & !31 == i & 0x8000_0000 | 0x5ac0_1000 | (d as u32) << 5 && e != 31 && (e == d || self.dead(d)) { self.clob(); self.skip_one(); let (h, r) = (self.dst(e, RAX), self.rm(n)); self.a.tzcnt(w, h, r); return self.put(e, h); }
        }
        match op {
            0 => {
                // all bits the other way around: bytes, then halves of halves of bytes
                self.clob();
                self.a.mov(w, RAX, r);
                self.a.bswap(w, RAX);
                for (m, s) in [(0x0f0f_0f0f_0f0f_0f0fu64, 4u8), (0x3333_3333_3333_3333, 2), (0x5555_5555_5555_5555, 1)] {
                    let m = if w { m } else { m as u32 as u64 };
                    self.a.mov(w, RCX, RAX);
                    self.a.shift_i(SHR, w, RCX, s);
                    self.a.movi(RDX, m);
                    self.a.alu(AND, w, RCX, RDX);
                    self.a.alu(AND, w, RAX, RDX);
                    self.a.shift_i(SHL, w, RAX, s);
                    self.a.alu(OR, w, RAX, RCX);
                }
                self.put(d, RAX);
            }
            1 => {
                self.clob();
                self.a.mov(w, RAX, r);
                if !w { self.a.bswap(false, RAX); self.a.shift_i(ROR, false, RAX, 16); } else {
                    self.a.movi(RCX, 0x00ff_00ff_00ff_00ff);
                    self.a.mov(true, RDX, RAX);
                    self.a.alu(AND, true, RDX, RCX);
                    self.a.shift_i(SHR, true, RAX, 8);
                    self.a.alu(AND, true, RAX, RCX);
                    self.a.shift_i(SHL, true, RDX, 8);
                    self.a.alu(OR, true, RAX, RDX);
                }
                self.put(d, RAX);
            }
            2 if w => { self.clob(); self.a.mov(true, h, r); self.a.bswap(true, h); self.a.shift_i(ROR, true, h, 32); self.put(d, h); }
            2 | 3 => { self.a.mov(w, h, r); self.a.bswap(w, h); self.put(d, h); }
            _ => {
                self.clob();
                let mut s = match r { Rm::R(q) => q, r => { self.a.mov(w, RCX, r); RCX } };
                if op == 5 { self.a.mov(w, RCX, s); self.a.shift_i(SAR, w, RCX, if w { 63 } else { 31 }); self.a.alu(XOR, w, RCX, r); s = RCX; }
                if self.a.bmi { self.a.lzcnt(w, RAX, s); } else {
                    // the highest bit; nothing is found in zero
                    let b = if w { 63 } else { 31 };
                    self.a.movi(RDX, 2 * b + 1);
                    self.a.bsr(w, RAX, s);
                    self.a.cmov(E, false, RAX, RDX);
                    self.a.alu_i(XOR, false, RAX, b as i32);
                }
                if op == 5 { self.a.alu_i(SUB, false, RAX, 1); }
                self.put(d, RAX);
            }
        }
    }
    fn system(&mut self) {
        let i = self.i;
        let (l, op0, op1, crn, crm, op2) = (i >> 21 & 1, i >> 19 & 3, i >> 16 & 7, i >> 12 & 15, i >> 8 & 15, i >> 5 & 7);
        let t = rd(i);
        match op0 {
            0 => if crn == 3 && op2 == 2 { self.a.store_i(true, cpu(offset_of!(Cpu, excl)), 0); }
                // dmb and dsb: of what they promise, this processor does all by itself but one thing, that a load does not come before an earlier store
                else if crn == 3 && matches!(op2, 4 | 5) && crm & 3 == 3 { if self.many { self.a.xchg(3, cpu(offset_of!(Cpu, fence)), RAX); } else { self.lone = true; } },
            1 => if (op1, crn, crm, op2) == (3, 7, 4, 1) {
                // zeros for 64 bytes
                self.clob();
                let h = self.src(t, RCX);
                self.a.mov(true, RCX, h);
                self.a.alu_i(AND, true, RCX, -64);
                self.vzero(0);
                for k in 0..4 { self.trap(); self.vmovu_store(at(RCX, k * 16), 0); }
            },
            _ => { let m = cpu(offset_of!(Cpu, tpidr)); if l == 1 { let h = self.dst(t, RAX); self.a.mov(true, h, m); self.put(t, h); } else { let h = self.src(t, RAX); self.a.store(true, m, h); } }
        }
    }
}
/// A second operand: a number, a mask, a shifted register, an extended one
#[derive(Clone, Copy)]
enum V { I(i32), K(u64), S(usize, u32, u8), X(usize, u32, u32) }
