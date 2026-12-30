//! Writes x86-64 machine code.
#![allow(dead_code)]

pub const RAX: u8 = 0;
pub const RCX: u8 = 1;
pub const RDX: u8 = 2;
pub const RBX: u8 = 3;
pub const RSP: u8 = 4;
pub const RBP: u8 = 5;
pub const RSI: u8 = 6;
pub const RDI: u8 = 7;
/// No index
pub const NOX: u8 = 0xff;

/// An address: base + index << scale + distance
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mem { pub b: u8, pub x: u8, pub s: u8, pub d: i32 }
pub fn at(b: u8, d: i32) -> Mem { Mem { b, x: NOX, s: 0, d } }
pub fn idx(b: u8, x: u8, s: u8, d: i32) -> Mem { Mem { b, x, s, d } }
/// The operand that may be a register, memory, or something at a fixed place near the code.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rm { R(u8), M(Mem), P(u64) }
impl From<u8> for Rm { fn from(r: u8) -> Rm { Rm::R(r) } }
impl From<Mem> for Rm { fn from(m: Mem) -> Rm { Rm::M(m) } }
use Rm::*;

// conditions
pub const O: u8 = 0;
pub const NO: u8 = 1;
pub const B: u8 = 2;
pub const AE: u8 = 3;
pub const E: u8 = 4;
pub const NE: u8 = 5;
pub const BE: u8 = 6;
pub const A: u8 = 7;
pub const S: u8 = 8;
pub const NS: u8 = 9;
pub const P_: u8 = 10;
pub const NP: u8 = 11;
pub const L: u8 = 12;
pub const GE: u8 = 13;
pub const LE: u8 = 14;
pub const G: u8 = 15;
// two operands
pub const ADD: u8 = 0;
pub const OR: u8 = 1;
pub const ADC: u8 = 2;
pub const SBB: u8 = 3;
pub const AND: u8 = 4;
pub const SUB: u8 = 5;
pub const XOR: u8 = 6;
pub const CMP: u8 = 7;
// shifts
pub const ROL: u8 = 0;
pub const ROR: u8 = 1;
pub const SHL: u8 = 4;
pub const SHR: u8 = 5;
pub const SAR: u8 = 7;
// one operand of group 3
pub const NOT: u8 = 2;
pub const NEG: u8 = 3;
pub const MUL: u8 = 4;
pub const IMUL: u8 = 5;
pub const DIV: u8 = 6;
pub const IDIV: u8 = 7;

/// `at` is where b[0] will be when it runs.
pub struct Asm { pub b: Vec<u8>, pub at: u64, /* what this processor has: */ pub avx: bool, pub bmi: bool, pub last: Last,
    /// Constants that this code reads: they come behind it (`constants`). Which are read where, and how many bytes follow that place in the instruction
    pub lits: Vec<[u64; 2]>, reads: Vec<(usize, usize, usize)>,
    /// Which of xmm0 to xmm15 have been written lately, or may have been
    pub wrote: u16,
    /// What rax, rcx and rdx hold: the 8 bytes at this distance from rbp, too. True as long as the code ends at `known`: whoever writes
    /// an instruction that does not say what it changes (`since`) ends it.
    slots: [Option<i32>; 3], known: usize, /* only for code that reaches `Cpu` in no other way */ pub temps: bool }
/// `Rm::P(LIT + k)`: constant number k of this code
const LIT: u64 = 1 << 62;
/// The newest vector instruction: where it starts, its operands, its end, and the register that it makes (none: 0xff)
#[derive(Clone, Copy)]
pub struct Last { from: usize, modrm: usize, end: usize, reg: u8, /* the register is in the prefix */ v: bool }
pub const NOTHING: Last = Last { from: 0, modrm: 0, end: 0, reg: 0xff, v: false };
/// Prefixes of vector instructions
pub const N: u8 = 0;
pub const P66: u8 = 0x66;
pub const PF3: u8 = 0xf3;
pub const PF2: u8 = 0xf2;

impl Asm {
    pub fn new(at: u64, avx: bool, bmi: bool) -> Asm { Asm { b: Vec::with_capacity(4096), at, avx, bmi, last: NOTHING, lits: vec![], reads: vec![], wrote: !0, slots: [None; 3], known: 0, temps: false } }
    pub fn lit(&mut self, v: [u64; 2]) -> Rm { let k = self.lits.iter().position(|x| *x == v).unwrap_or_else(|| { self.lits.push(v); self.lits.len() - 1 }); P(LIT + k as u64) }
    fn now(&self) -> [Option<i32>; 3] { if self.temps && self.known == self.len() { self.slots } else { [None; 3] } }
    /// From somewhere else one may come here, too.
    pub fn forget(&mut self) { self.slots = [None; 3]; self.wrote = !0; }
    /// An instruction has been written that changes only this register (0xff: none) and nothing in `Cpu`
    fn since(&mut self, was: [Option<i32>; 3], d: u8) { self.slots = was; if d < 3 { self.slots[d as usize] = None; } self.known = self.len(); }
    /// The same thing in a register, if it is known to be there
    fn better(&self, s: Rm) -> Rm { if let M(Mem { b: RBP, x: NOX, d, .. }) = s { if let Some(k) = self.now().iter().position(|x| *x == Some(d)) { return R(k as u8); } } s }
    /// The code is complete: put the constants behind it. It starts at a multiple of 16.
    pub fn constants(&mut self) {
        if self.lits.is_empty() { return; }
        while self.len() & 15 != 0 { self.int3(); }
        let from = self.len();
        for v in std::mem::take(&mut self.lits) { self.u64(v[0]); self.u64(v[1]); }
        for (p, k, n) in std::mem::take(&mut self.reads) { let d = (from + k * 16 - p - 4 - n) as u32; self.b[p..p + 4].copy_from_slice(&d.to_le_bytes()); }
    }
    #[inline] pub fn len(&self) -> usize { self.b.len() }
    pub fn here(&self) -> u64 { self.at + self.b.len() as u64 }
    #[inline] pub fn u8(&mut self, v: u8) { self.b.push(v); }
    pub fn u16(&mut self, v: u16) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn u32(&mut self, v: u32) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn u64(&mut self, v: u64) { self.b.extend_from_slice(&v.to_le_bytes()); }
    /// The rest of an instruction after its opcode; `n` bytes of a constant follow.
    fn modrm(&mut self, reg: u8, rm: Rm, n: usize) {
        let g = (reg & 7) << 3;
        match rm {
            R(r) => self.u8(0xc0 | g | r & 7),
            P(a) if a >= LIT && a < LIT + 4096 => { self.u8(g | 5); self.reads.push((self.len(), (a - LIT) as usize, n)); self.u32(0); }
            P(a) => { self.u8(g | 5); let d = a.wrapping_sub(self.here() + 4 + n as u64) as i64; debug_assert!(d as i32 as i64 == d); self.u32(d as u32); }
            M(m) => {
                let b = m.b & 7;
                let md = if m.d == 0 && b != 5 { 0 } else if m.d as i8 as i32 == m.d { 0x40 } else { 0x80 };
                if m.x == NOX && b != 4 { self.u8(md | g | b); } else { self.u8(md | g | 4); self.u8(m.s << 6 | if m.x == NOX { 4 } else { m.x & 7 } << 3 | b); }
                if md == 0x40 { self.u8(m.d as u8); } else if md == 0x80 { self.u32(m.d as u32); }
            }
        }
    }
    /// `map`: 0 one byte, 1 0F, 2 0F 38, 3 0F 3A. `byte`: the registers are bytes.
    fn enc(&mut self, pre: u8, map: u8, op: u8, w: bool, reg: u8, rm: Rm, n: usize, byte: bool) {
        if pre != 0 { self.u8(pre); }
        let (x, b) = match rm { R(r) => (0, r), M(m) => (if m.x == NOX { 0 } else { m.x }, m.b), P(_) => (0, 0) };
        let rex = (w as u8) << 3 | (reg >> 3) << 2 | (x >> 3) << 1 | b >> 3;
        if rex != 0 || byte && (reg > 3 || matches!(rm, R(r) if r > 3)) { self.u8(0x40 | rex); }
        if map != 0 { self.u8(0x0f); }
        if map == 2 { self.u8(0x38); } else if map == 3 { self.u8(0x3a); }
        self.u8(op);
        self.modrm(reg, rm, n);
    }
    // ---- moves ----
    pub fn mov(&mut self, w: bool, d: u8, s: impl Into<Rm>) {
        let from = s.into();
        let (was, s) = (self.now(), self.better(from));
        if s != R(d) || !w { self.enc(0, 0, 0x8b, w, d, s, 0, false); self.since(was, d); }
        if let (true, true, M(Mem { b: RBP, x: NOX, d: slot, .. })) = (w, d < 3, from) { self.slots[d as usize] = Some(slot); self.known = self.len(); }
    }
    pub fn store(&mut self, w: bool, m: impl Into<Rm>, s: u8) {
        let (was, m) = (self.now(), m.into());
        self.enc(0, 0, 0x89, w, s, m, 0, false);
        self.since(was, if let R(d) = m { d } else { 0xff });
        if let M(Mem { b: RBP, x, d, .. }) = m { for k in 0..3 { if x != NOX || self.slots[k] == Some(d) { self.slots[k] = None; } } if w && s < 3 && x == NOX { self.slots[s as usize] = Some(d); } }
    }
    /// Exchange 1 << sz bytes, so that nobody comes between; also a fence for everything before and after. Leaves the flags alone.
    pub fn xchg(&mut self, sz: u8, m: Mem, r: u8) { self.enc(if sz == 1 { P66 } else { 0 }, 0, if sz == 0 { 0x86 } else { 0x87 }, sz == 3, r, M(m), 0, sz == 0); }
    /// Put r there if it is still what rax says (then "equal"), and nobody comes between
    pub fn cmpxchg(&mut self, sz: u8, m: Mem, r: u8) { self.u8(0xf0); self.enc(if sz == 1 { P66 } else { 0 }, 1, if sz == 0 { 0xb0 } else { 0xb1 }, sz == 3, r, M(m), 0, sz == 0); }
    pub fn store8(&mut self, m: Mem, s: u8) { self.enc(0, 0, 0x88, false, s, M(m), 0, true); }
    pub fn store16(&mut self, m: Mem, s: u8) { self.enc(P66, 0, 0x89, false, s, M(m), 0, false); }
    /// A 32-bit constant, extended with its sign for 64 bits
    pub fn store_i(&mut self, w: bool, m: Mem, v: i32) { self.enc(0, 0, 0xc7, w, 0, M(m), 4, false); self.u32(v as u32); }
    pub fn store8_i(&mut self, m: Mem, v: u8) { self.enc(0, 0, 0xc6, false, 0, M(m), 1, false); self.u8(v); }
    pub fn store16_i(&mut self, m: Mem, v: u16) { self.enc(P66, 0, 0xc7, false, 0, M(m), 2, false); self.u16(v); }
    /// A constant; leaves the flags alone.
    pub fn movi(&mut self, d: u8, v: u64) { let was = self.now(); self.movi_(d, v); self.since(was, d); }
    fn movi_(&mut self, d: u8, v: u64) {
        if v >> 32 == 0 { if d > 7 { self.u8(0x41); } self.u8(0xb8 | d & 7); self.u32(v as u32); }
        else if v as i32 as i64 as u64 == v { self.enc(0, 0, 0xc7, true, 0, R(d), 4, false); self.u32(v as u32); }
        else if { let o = v.wrapping_sub(self.here() + 7) as i64; o as i32 as i64 == o } { self.enc(0, 0, 0x8d, true, d, P(v), 0, false); }
        else { self.u8(0x48 | d >> 3); self.u8(0xb8 | d & 7); self.u64(v); }
    }
    pub fn lea(&mut self, w: bool, d: u8, m: Mem) { let was = self.now(); self.enc(0, 0, 0x8d, w, d, M(m), 0, false); self.since(was, d); }
    /// Extension of 8 (n 0), 16 (1) or 32 bits (2) to 64 (w) or 32
    pub fn movzx(&mut self, n: u8, d: u8, s: impl Into<Rm>) { let was = self.now(); let s = s.into(); match n { 0 => self.enc(0, 1, 0xb6, false, d, s, 0, matches!(s, R(_))), 1 => self.enc(0, 1, 0xb7, false, d, s, 0, false), _ => self.enc(0, 0, 0x8b, false, d, s, 0, false) }; self.since(was, d); }
    pub fn movsx(&mut self, n: u8, w: bool, d: u8, s: impl Into<Rm>) { let was = self.now(); let s = s.into(); match n { 0 => self.enc(0, 1, 0xbe, w, d, s, 0, matches!(s, R(_))), 1 => self.enc(0, 1, 0xbf, w, d, s, 0, false), _ => if w { self.enc(0, 0, 0x63, true, d, s, 0, false) } else { self.enc(0, 0, 0x8b, false, d, s, 0, false) } }; self.since(was, d); }
    pub fn push(&mut self, r: u8) { if r > 7 { self.u8(0x41); } self.u8(0x50 | r & 7); }
    pub fn pop(&mut self, r: u8) { if r > 7 { self.u8(0x41); } self.u8(0x58 | r & 7); }
    pub fn push_m(&mut self, m: Mem) { self.enc(0, 0, 0xff, false, 6, M(m), 0, false); }
    // ---- arithmetic ----
    pub fn alu(&mut self, op: u8, w: bool, d: u8, s: impl Into<Rm>) { let was = self.now(); let s = s.into(); self.enc(0, 0, op << 3 | 3, w, d, self.better(s), 0, false); self.since(was, if op == CMP { 0xff } else { d }); }
    pub fn alu_m(&mut self, op: u8, w: bool, m: impl Into<Rm>, s: u8) { self.enc(0, 0, op << 3 | 1, w, s, m.into(), 0, false); }
    pub fn alu_i(&mut self, op: u8, w: bool, d: impl Into<Rm>, v: i32) {
        let (was, d) = (self.now(), d.into());
        self.alu_i_(op, w, d, v);
        match d { R(r) => self.since(was, if op == CMP { 0xff } else { r }), M(Mem { b, .. }) if b != RBP => self.since(was, 0xff), _ => {} }
    }
    fn alu_i_(&mut self, op: u8, w: bool, d: Rm, v: i32) {
        if v as i8 as i32 == v { self.enc(0, 0, 0x83, w, op, d, 1, false); self.u8(v as u8); }
        else if d == R(0) { if w { self.u8(0x48); } self.u8(op << 3 | 5); self.u32(v as u32); }
        else { self.enc(0, 0, 0x81, w, op, d, 4, false); self.u32(v as u32); }
    }
    /// A byte in memory and a constant
    pub fn alu8_i(&mut self, op: u8, m: Mem, v: u8) { self.enc(0, 0, 0x80, false, op, M(m), 1, false); self.u8(v); }
    /// A byte of a register and one somewhere else
    pub fn alu8(&mut self, op: u8, d: u8, s: impl Into<Rm>) { self.enc(0, 0, op << 3 | 2, false, d, s.into(), 0, true); }
    pub fn test(&mut self, w: bool, a: u8, b: u8) { let was = self.now(); self.enc(0, 0, 0x85, w, b, R(a), 0, false); self.since(was, 0xff); }
    pub fn test_m(&mut self, a: u8, m: Mem) { self.enc(0, 0, 0x85, false, a, M(m), 0, false); }
    pub fn test_i(&mut self, w: bool, a: impl Into<Rm>, v: i32) { let a = a.into(); if a == R(0) { if w { self.u8(0x48); } self.u8(0xa9); } else { self.enc(0, 0, 0xf7, w, 0, a, 4, false); } self.u32(v as u32); }
    pub fn test8_i(&mut self, a: Rm, v: u8) { self.enc(0, 0, 0xf6, false, 0, a, 1, matches!(a, R(_))); self.u8(v); }
    pub fn g3(&mut self, op: u8, w: bool, a: impl Into<Rm>) { self.enc(0, 0, 0xf7, w, op, a.into(), 0, false); }
    pub fn imul(&mut self, w: bool, d: u8, s: impl Into<Rm>) { let was = self.now(); let s = s.into(); self.enc(0, 1, 0xaf, w, d, self.better(s), 0, false); self.since(was, d); }
    pub fn imul_i(&mut self, w: bool, d: u8, s: impl Into<Rm>, v: i32) { self.enc(0, 0, 0x69, w, d, s.into(), 4, false); self.u32(v as u32); }
    pub fn shift_i(&mut self, op: u8, w: bool, d: impl Into<Rm>, n: u8) { let (was, d) = (self.now(), d.into()); if n == 1 { self.enc(0, 0, 0xd1, w, op, d, 0, false); } else { self.enc(0, 0, 0xc1, w, op, d, 1, false); self.u8(n); } if let R(r) = d { self.since(was, r); } }
    /// by CL
    pub fn shift(&mut self, op: u8, w: bool, d: u8) { self.enc(0, 0, 0xd3, w, op, R(d), 0, false); }
    pub fn shrd(&mut self, w: bool, d: u8, s: u8, n: u8) { self.enc(0, 1, 0xac, w, s, R(d), 1, false); self.u8(n); }
    pub fn cqo(&mut self, w: bool) { if w { self.u8(0x48); } self.u8(0x99); }
    pub fn setcc(&mut self, c: u8, d: u8) { self.enc(0, 1, 0x90 | c, false, 0, R(d), 0, true); }
    pub fn cmov(&mut self, c: u8, w: bool, d: u8, s: impl Into<Rm>) { let was = self.now(); let s = s.into(); self.enc(0, 1, 0x40 | c, w, d, self.better(s), 0, false); self.since(was, d); }
    pub fn bt_i(&mut self, w: bool, a: impl Into<Rm>, n: u8) { self.enc(0, 1, 0xba, w, 4, a.into(), 1, false); self.u8(n); }
    pub fn bswap(&mut self, w: bool, d: u8) { let r = (w as u8) << 3 | d >> 3; if r != 0 { self.u8(0x40 | r); } self.u8(0x0f); self.u8(0xc8 | d & 7); }
    pub fn bsr(&mut self, w: bool, d: u8, s: u8) { self.enc(0, 1, 0xbd, w, d, R(s), 0, false); }
    pub fn lzcnt(&mut self, w: bool, d: u8, s: u8) { self.enc(PF3, 1, 0xbd, w, d, R(s), 0, false); }
    pub fn tzcnt(&mut self, w: bool, d: u8, s: impl Into<Rm>) { self.enc(PF3, 1, 0xbc, w, d, s.into(), 0, false); }
    pub fn crc32c(&mut self, n: u8, d: u8, s: u8) { let w = n == 3; if n == 1 { self.u8(0x66); } self.enc(PF2, 2, if n == 0 { 0xf0 } else { 0xf1 }, w, d, R(s), 0, n == 0); }
    /// Nothing, in so many bytes (1 to 4)
    pub fn nop(&mut self, n: usize) { self.b.extend_from_slice(match n { 1 => &[0x90][..], 2 => &[0x66, 0x90], 3 => &[0x0f, 0x1f, 0x00], _ => &[0x0f, 0x1f, 0x40, 0x00] }); }
    pub fn lahf(&mut self) { self.u8(0x9f); }
    pub fn sahf(&mut self) { self.u8(0x9e); }
    pub fn cmc(&mut self) { self.u8(0xf5); }
    /// Shifts of BMI2, which leave the flags alone: `op` SHL, SHR or SAR of s by the number in n
    pub fn shiftx(&mut self, op: u8, w: bool, d: u8, s: impl Into<Rm>, n: u8) { let was = self.now(); let s = s.into(); self.vex(match op { SHL => P66, SHR => PF2, _ => PF3 }, 2, 0xf7, w, d, n, self.better(s), 0); self.since(was, d); }
    pub fn rorx(&mut self, w: bool, d: u8, s: impl Into<Rm>, n: u8) { let was = self.now(); let s = s.into(); self.vex(PF2, 3, 0xf0, w, d, 0, self.better(s), 1); self.u8(n); self.since(was, d); }
    /// d = !a & b
    pub fn andn(&mut self, w: bool, d: u8, a: u8, b: impl Into<Rm>) { self.vex(N, 2, 0xf2, w, d, a, b.into(), 0); }
    // ---- control ----
    pub fn ret(&mut self) { self.u8(0xc3); }
    pub fn int3(&mut self) { self.u8(0xcc); }
    fn rel(&mut self, a: u64) { let d = a.wrapping_sub(self.here() + 4) as i64; debug_assert!(d as i32 as i64 == d); self.u32(d as u32); }
    pub fn jmp(&mut self, a: u64) { let d = a.wrapping_sub(self.here() + 2) as i64; if d as i8 as i64 == d { self.u8(0xeb); self.u8(d as u8); } else { self.u8(0xe9); self.rel(a); } }
    /// Always five bytes
    pub fn jmp5(&mut self, a: u64) { self.u8(0xe9); self.rel(a); }
    pub fn call(&mut self, a: u64) { self.wrote = !0; self.u8(0xe8); self.rel(a); }
    pub fn jcc(&mut self, c: u8, a: u64) { let d = a.wrapping_sub(self.here() + 2) as i64; if d as i8 as i64 == d { self.u8(0x70 | c); self.u8(d as u8); } else { self.u8(0x0f); self.u8(0x80 | c); self.rel(a); } }
    pub fn jmp_r(&mut self, a: impl Into<Rm>) { self.enc(0, 0, 0xff, false, 4, a.into(), 0, false); }
    pub fn call_r(&mut self, a: impl Into<Rm>) { self.enc(0, 0, 0xff, false, 2, a.into(), 0, false); }
    /// Jumps whose goal is not known yet: what they return goes to `to`, or `to8` for the short ones.
    pub fn jcc_(&mut self, c: u8) -> usize { self.u8(0x0f); self.u8(0x80 | c); self.u32(0); self.len() - 4 }
    pub fn jmp_(&mut self) -> usize { self.u8(0xe9); self.u32(0); self.len() - 4 }
    pub fn to(&mut self, j: usize) { self.last = NOTHING; self.forget(); let d = (self.len() - j - 4) as u32; self.b[j..j + 4].copy_from_slice(&d.to_le_bytes()); }
    /// The address of something that comes later: `to` is for it, too.
    pub fn lea_(&mut self, d: u8) -> usize { self.u8(0x48 | d >> 3 << 2); self.u8(0x8d); self.u8((d & 7) << 3 | 5); self.u32(0); self.len() - 4 }
    pub fn jcc8(&mut self, c: u8) -> usize { self.u8(0x70 | c); self.u8(0); self.len() - 1 }
    pub fn jmp8(&mut self) -> usize { self.u8(0xeb); self.u8(0); self.len() - 1 }
    pub fn to8(&mut self, j: usize) { self.last = NOTHING; self.forget(); let d = self.len() - j - 1; assert!(d < 128); self.b[j] = d as u8; }
    // ---- vectors ----
    pub fn sse(&mut self, pre: u8, map: u8, op: u8, w: bool, reg: u8, rm: impl Into<Rm>, n: usize) { self.enc(pre, map, op, w, reg, rm.into(), n, false); }
    /// `v`: the first operand of three; `n` bytes of a constant follow.
    pub fn vex(&mut self, pre: u8, map: u8, op: u8, w: bool, reg: u8, v: u8, rm: Rm, n: usize) {
        let (x, b) = match rm { R(r) => (0, r), M(m) => (if m.x == NOX { 0 } else { m.x }, m.b), P(_) => (0, 0) };
        let pp = match pre { P66 => 1, PF3 => 2, PF2 => 3, _ => 0 };
        let made = match (map, op) { (1, 0x7e) if pre == P66 => 0xff, (1, 0x11 | 0x13 | 0x17 | 0x29 | 0xd6 | 0x2e | 0x50 | 0x2c) | (2, 0xf2..=0xf7) | (3, 0x14..=0x16 | 0xf0) => 0xff, (1, 0x71..=0x73) => v, _ => reg };
        if made < 16 { self.wrote |= 1 << made; }
        let was = self.now();
        let from = self.len();
        let v = (!v & 15) << 3 | pp;
        if map == 1 && !w && x < 8 && b < 8 { self.u8(0xc5); self.u8((!reg >> 3 & 1) << 7 | v); }
        else { self.u8(0xc4); self.u8((!reg >> 3 & 1) << 7 | (!x >> 3 & 1) << 6 | (!b >> 3 & 1) << 5 | map); self.u8((w as u8) << 7 | v); }
        self.u8(op);
        let m = self.len();
        self.modrm(reg, rm, n);
        // (some make a general register)
        if !matches!((map, op, rm), (1, 0x7e, R(_)) if pre == P66) && !matches!((map, op, rm), (1, 0x50 | 0x2c | 0x2d | 0xd7, _) | (3, 0x14..=0x16, R(_)) | (3, 0xf0, _) | (2, 0xf2..=0xf7, _)) { self.slots = was; self.known = self.len() + n; }
        self.last = Last { from, modrm: m, end: self.len() + n, reg: made, v: map == 1 && matches!(op, 0x71..=0x73) };
    }
    /// Let the instruction that has just been written make its result in d instead of s, which nobody needs. False if that is not possible.
    pub fn instead(&mut self, d: u8, s: u8) -> bool {
        let l = self.last;
        if l.reg != s || l.end != self.len() { return false; }
        let two = self.b[l.from] == 0xc5;
        if l.v { let k = l.from + if two { 1 } else { 2 }; self.b[k] = self.b[k] & !0x78 | (!d & 15) << 3; }
        else { self.b[l.from + 1] = self.b[l.from + 1] & 0x7f | (!d >> 3 & 1) << 7; self.b[l.modrm] = self.b[l.modrm] & 0xc7 | (d & 7) << 3; }
        self.last.reg = d;
        self.wrote |= 1 << d;
        true
    }
}
