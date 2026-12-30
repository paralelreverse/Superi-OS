// Parts follow Highway (Apache-2.0) and LLVM (Apache-2.0 with LLVM exception), see NOTICE
//! Vectors and numbers with a point. Whatever is not here is left to the interpreter.
//!
//! Where this machine and the Arm differ about what is not a number (the sign of the one that comes
//! out of 0/0, which of two is handed on) it also raises "invalid operation". So that is not masked
//! while translated code runs: the processor itself tells when the interpreter has to do an
//! instruction (`trap`), and nothing has to be asked otherwise. If the guest changed how numbers are
//! handled (`careful`), or if the system cannot tell us, the results are looked at instead.
use super::super::cpu::*;
use super::gen::*;
use super::x86::*;

pub type Op = (u8, u8, u8); // prefix, map, opcode
const PADD: [Op; 4] = [(P66, 1, 0xfc), (P66, 1, 0xfd), (P66, 1, 0xfe), (P66, 1, 0xd4)];
const PSUB: [Op; 4] = [(P66, 1, 0xf8), (P66, 1, 0xf9), (P66, 1, 0xfa), (P66, 1, 0xfb)];
const PEQ: [Op; 4] = [(P66, 1, 0x74), (P66, 1, 0x75), (P66, 1, 0x76), (P66, 2, 0x29)];
const PGT: [Op; 4] = [(P66, 1, 0x64), (P66, 1, 0x65), (P66, 1, 0x66), (P66, 2, 0x37)];
// signed, then unsigned
const PMAX: [[Op; 3]; 2] = [[(P66, 2, 0x3c), (P66, 1, 0xee), (P66, 2, 0x3d)], [(P66, 1, 0xde), (P66, 2, 0x3e), (P66, 2, 0x3f)]];
const PMIN: [[Op; 3]; 2] = [[(P66, 2, 0x38), (P66, 1, 0xea), (P66, 2, 0x39)], [(P66, 1, 0xda), (P66, 2, 0x3a), (P66, 2, 0x3b)]];
const PADDS: [[Op; 2]; 2] = [[(P66, 1, 0xec), (P66, 1, 0xed)], [(P66, 1, 0xdc), (P66, 1, 0xdd)]];
const PSUBS: [[Op; 2]; 2] = [[(P66, 1, 0xe8), (P66, 1, 0xe9)], [(P66, 1, 0xd8), (P66, 1, 0xd9)]];
const PMOVX: [[Op; 3]; 2] = [[(P66, 2, 0x20), (P66, 2, 0x23), (P66, 2, 0x25)], [(P66, 2, 0x30), (P66, 2, 0x33), (P66, 2, 0x35)]];
const UNPL: [Op; 4] = [(P66, 1, 0x60), (P66, 1, 0x61), (P66, 1, 0x62), (P66, 1, 0x6c)];
const UNPH: [Op; 4] = [(P66, 1, 0x68), (P66, 1, 0x69), (P66, 1, 0x6a), (P66, 1, 0x6d)];
const PAND: Op = (P66, 1, 0xdb);
const PANDN: Op = (P66, 1, 0xdf);
const POR: Op = (P66, 1, 0xeb);
const PXOR: Op = (P66, 1, 0xef);
const PSHUFB: Op = (P66, 2, 0x00);
const PSHUFD: Op = (P66, 1, 0x70);
const PAVG: [Op; 2] = [(P66, 1, 0xe0), (P66, 1, 0xe3)];
const PMULLW: Op = (P66, 1, 0xd5);
const PMULLD: Op = (P66, 2, 0x40);
const PMULHW: Op = (P66, 1, 0xe5);
const PMULHUW: Op = (P66, 1, 0xe4);
const PACKUSWB: Op = (P66, 1, 0x67);
const PACKUSDW: Op = (P66, 2, 0x2b);
const PACKSSWB: Op = (P66, 1, 0x63);
const PACKSSDW: Op = (P66, 1, 0x6b);
const PUNPCKLQDQ: Op = (P66, 1, 0x6c);
const PUNPCKHQDQ: Op = (P66, 1, 0x6d);
const PALIGNR: Op = (P66, 3, 0x0f);
const PBLENDW: Op = (P66, 3, 0x0e);
const SHUFPS: Op = (N, 1, 0xc6);
const MOVQ: Op = (PF3, 1, 0x7e);
const INSERTPS: Op = (P66, 3, 0x21);
const PMADDWD: Op = (P66, 1, 0xf5);
const PMADDUBSW: Op = (P66, 2, 0x04);
const PSADBW: Op = (P66, 1, 0xf6);

/// Constants that the code reads: where each starts, in units of 16 bytes
macro_rules! pool { ($($n:ident $v:expr;)*) => { #[allow(non_camel_case_types, dead_code, clippy::upper_case_acronyms)] #[derive(Clone, Copy)] #[repr(usize)] pub enum C { $($n),*, END } pub fn pool() -> Vec<[u64; 2]> { let mut v = vec![$($v),*]; for k in 0..8 { v.push([((0xffu64 << k) & 0xff) * 0x0101_0101_0101_0101; 2]); } for k in 0..8 { v.push([((0xffu64 >> k) & 0xff) * 0x0101_0101_0101_0101; 2]); } for k in 0..18 { v.push(three(k)); } v } } }
const fn b(x: u64) -> [u64; 2] { [x * 0x0101_0101_0101_0101; 2] }
const fn h(x: u64) -> [u64; 2] { [x * 0x0001_0001_0001_0001; 2] }
const fn w(x: u64) -> [u64; 2] { [x | x << 32; 2] }
pool! {
    S8 b(0x80); S16 h(0x8000); S32 w(0x8000_0000); S64 [1 << 63; 2];
    L16 h(0xff); L32 w(0xffff); L64 [0xffff_ffff; 2];
    O8 b(1); O16 h(1); O32 w(1); O64 [1; 2];
    A32 w(0x7fff_ffff); A64 [!0 >> 1; 2];
    B70 b(0x70); B10 b(0x10); B0F b(0x0f);
    REV64 [0x0001_0203_0405_0607, 0x0809_0a0b_0c0d_0e0f]; REV32 [0x0405_0607_0001_0203, 0x0c0d_0e0f_0809_0a0b]; REV16 [0x0607_0405_0203_0001, 0x0e0f_0c0d_0a0b_0809]; REV64H [0x0100_0302_0504_0706, 0x0908_0b0a_0d0c_0f0e]; REV32H [0x0504_0706_0100_0302, 0x0d0c_0f0e_0908_0b0a];
    BITS [0x0302_0201_0201_0100, 0x0403_0302_0302_0201];
    RBITL [0x0e06_0a02_0c04_0800, 0x0f07_0b03_0d05_0901]; 
    ABSS [0x7fff_ffff, 0]; ABSD [!0 >> 1, 0]; NEGS [0x8000_0000, 0]; NEGD [1 << 63, 0];
    F31 w(0x4f00_0000); F31L w(0x4eff_ffff); FM31 w(0xcf00_0000);
    U4B w(0x4b00_0000); U53 w(0x5300_0000); U53S w(0x5300_0080);
    ONES [!0; 2];
    M255 h(255); M65535 w(65535);
    TWO w(0x4000_0000); TWOD [2f64.to_bits(); 2]; THREE w(0x4040_0000); THREED [3f64.to_bits(); 2]; HALF w(0x3f00_0000); HALFD [0.5f64.to_bits(); 2];
    // the tables of `tbl` with 1 to 4 registers: added to a number, whatever is beyond the end gets the highest bit
    B60 b(0x60); B50 b(0x50); B40 b(0x40);
    // shifts by numbers in lanes: places to add, the smallest, half of the last place, and powers of two, their lower and upper bytes
    B8 b(8); BM8 b(0xf8); H16 h(16); HM16 h(0xfff0); R8 h(0x80); R16 w(0x8000); W32 w(32); POWL [0x8040_2010_0804_0201, 0]; POWH [0, 0x8040_2010_0804_0201];
    // zeros in front of the first one, for half a byte
    CLZ [0x0101_0101_0202_0304, 0]; H8 h(8); W16 w(16);
    Q30 [1 << 30; 2];
    // even bytes and then odd ones, and the same with pairs
    PAIR8 [0x0e0c_0a08_0604_0200, 0x0f0d_0b09_0705_0301]; PAIR16 [0x0d0c_0908_0504_0100, 0x0f0e_0b0a_0706_0302];
    // every fourth byte together, and pairs of bytes there and back
    FOUR8 [0x0d09_0501_0c08_0400, 0x0f0b_0703_0e0a_0602]; FOUR16 [0x0b0a_0302_0908_0100, 0x0f0e_0706_0d0c_0504]; BACK16 [0x0d0c_0908_0504_0100, 0x0f0e_0b0a_0706_0302];
}
const SHL8: usize = C::END as usize;
const SHR8: usize = SHL8 + 8;
/// Which byte of three registers comes from where: nine to take apart (register c, row r at 3 * c + r), nine to put together (row r, register c)
const APART: usize = SHR8 + 8;
const JOIN: usize = APART + 9;
fn three(k: usize) -> [u64; 2] { threes(k, 0) }
/// The same for lanes of 1 << s bytes
fn threes(k: usize, s: usize) -> [u64; 2] {
    let (join, a, b) = (k >= 9, k % 9 / 3, k % 3);
    let mut m = [0x80u8; 16];
    for (j, m) in m.iter_mut().enumerate() { let (e, l) = (j >> s, j & (1 << s) - 1); if join { let g = (a * 16 >> s) + e; if g % 3 == b { *m = ((g / 3) << s | l) as u8; } } else { let g = (3 * e + a) << s | l; if g / 16 == b { *m = (g % 16) as u8; } } }
    [u64::from_le_bytes(m[..8].try_into().unwrap()), u64::from_le_bytes(m[8..].try_into().unwrap())]
}

impl Gen {
    fn k(&self, c: C) -> Rm { Rm::P(self.s.pool + c as u64 * 16) }
    // ---- instructions of this machine, with or without their newer form ----
    /// d = op(s)
    pub fn x2(&mut self, o: Op, d: u8, s: impl Into<Rm>) { let s = s.into(); if self.a.avx { self.a.vex(o.0, o.1, o.2, false, d, 0, s, 0); } else { self.a.sse(o.0, o.1, o.2, false, d, s, 0); } }
    fn x2i(&mut self, o: Op, d: u8, s: impl Into<Rm>, k: u8) { let s = s.into(); if self.a.avx { self.a.vex(o.0, o.1, o.2, false, d, 0, s, 1); } else { self.a.sse(o.0, o.1, o.2, false, d, s, 1); } self.a.u8(k); }
    pub fn movv(&mut self, d: u8, s: impl Into<Rm>) { let s = s.into(); if s != Rm::R(d) { self.x2((N, 1, 0x28), d, s); } }
    /// d = a op b. The old form changes its first operand; xmm3 helps if that is in the way.
    pub fn x3(&mut self, o: Op, d: u8, a: u8, b: impl Into<Rm>) {
        let b = b.into();
        if self.a.avx { return self.a.vex(o.0, o.1, o.2, false, d, a, b, 0); }
        if d != a && b == Rm::R(d) { self.movv(3, b); self.movv(d, a); return self.a.sse(o.0, o.1, o.2, false, d, 3, 0); }
        self.movv(d, a);
        self.a.sse(o.0, o.1, o.2, false, d, b, 0);
    }
    fn x3i(&mut self, o: Op, d: u8, a: u8, b: impl Into<Rm>, k: u8) {
        let b = b.into();
        if self.a.avx { self.a.vex(o.0, o.1, o.2, false, d, a, b, 1); return self.a.u8(k); }
        if d != a && b == Rm::R(d) { self.movv(3, b); self.movv(d, a); self.a.sse(o.0, o.1, o.2, false, d, 3, 1); return self.a.u8(k); }
        self.movv(d, a);
        self.a.sse(o.0, o.1, o.2, false, d, b, 1);
        self.a.u8(k);
    }
    /// Shift by a constant: `op` 2 right, 4 right with the sign, 6 left; lanes of 2, 4, 8 bytes (s 1, 2, 3); 3 and 7 with s 3 are whole bytes.
    fn xsh(&mut self, op: u8, s: u32, d: u8, a: u8, n: u8) {
        let o = 0x70 | s as u8;
        if self.a.avx { self.a.vex(P66, 1, o, false, op, d, Rm::R(a), 1); } else { self.movv(d, a); self.a.sse(P66, 1, o, false, op, d, 1); }
        self.a.u8(n);
    }
    pub fn vzero(&mut self, d: u8) { self.x3(PXOR, d, d, d); }
    pub fn vmovu_store(&mut self, m: Mem, s: u8) { if self.a.avx { self.a.vex(N, 1, 0x11, false, s, 0, Rm::M(m), 0); } else { self.a.sse(N, 1, 0x11, false, s, m, 0); } }
    fn vmovu(&mut self, d: u8, m: Mem) { self.x2((N, 1, 0x10), d, m); }
    /// Between the two kinds of registers: 32 or 64 bits
    fn vfromg(&mut self, w: bool, d: u8, s: u8) { if self.a.avx { self.a.vex(P66, 1, 0x6e, w, d, 0, Rm::R(s), 0); } else { self.a.sse(P66, 1, 0x6e, w, d, s, 0); } }
    fn gfromv(&mut self, w: bool, d: u8, s: u8) { if self.a.avx { self.a.vex(P66, 1, 0x7e, w, s, 0, Rm::R(d), 0); } else { self.a.sse(P66, 1, 0x7e, w, s, d, 0); } }

    // ---- registers of the guest ----
    /// Vr in a register; `t` if it has none
    pub fn vs(&mut self, r: usize, t: u8) -> u8 { match self.vhost(r) { Some(h) => h, None => { self.vload(t, r); t } } }
    fn vm(&self, r: usize) -> Rm { match self.vhost(r) { Some(h) => Rm::R(h), None => Rm::M(vslot(r)) } }
    fn vd(&self, r: usize, t: u8) -> u8 { self.vhost(r).unwrap_or(t) }
    /// The result for Vr is in x. `z` says what is known about its upper part.
    fn vput(&mut self, r: usize, x: u8, z: u8) { match self.vhost(r) { Some(h) => if h != x && (x > 3 || !self.a.instead(h, x)) { self.movv(h, x) }, None => self.vstore(r, x) } self.vzset(r, z); }
    /// The same for a result of which only the lower half counts if not q
    fn vfin(&mut self, r: usize, x: u8, q: bool) { self.vfinz(r, x, q, false) }
    /// `z`: the upper half of x is known to be empty already
    fn vfinz(&mut self, r: usize, x: u8, q: bool, z: bool) { if z { self.vput(r, x, 1) } else if q { self.vput(r, x, 0) } else { let h = self.vd(r, x); self.x2(MOVQ, h, x); self.vput(r, h, 1); } }
    /// The lowest number of s, and nothing above it, in x
    fn low(&mut self, dbl: bool, x: u8, s: Rm) { if dbl { self.x2(MOVQ, x, s) } else if let Rm::M(_) = s { self.x2((PF3, 1, 0x10), x, s) } else { self.x3i(INSERTPS, x, x, s, 0x0e) } }

    /// A register of this machine that nobody in this unit uses
    fn spare(&self) -> Option<u8> { (4..16).find(|h| !self.vmap_has(*h)) }
    /// If there is none: one that is none of these, whose contents wait on the stack until `give_back`
    fn lend(&mut self, not: &[usize]) -> u8 { let h = (4..16).find(|h| not.iter().all(|r| self.vhost(*r) != Some(*h))).unwrap(); self.vmovu_store(at(RSP, 0), h); h }
    fn give_back(&mut self, h: u8) { self.vmovu(h, at(RSP, 0)); }
    /// a, or b in the bytes where the highest bit of m is set (newer processors only)
    fn blendv(&mut self, d: u8, a: u8, b: u8, m: u8) { self.a.vex(P66, 3, 0x4c, false, d, a, Rm::R(b), 1); self.a.u8(m << 4); }

    // ---- memory ----
    /// 1 << s bytes between Vt and memory
    pub fn vaccess(&mut self, s: u32, load: bool, t: usize, m: Mem) {
        if load {
            let x = self.vd(t, 0);
            self.trap();
            match s { 4 => self.vmovu(x, m), 3 => self.x2(MOVQ, x, m), 2 => self.x2((PF3, 1, 0x10), x, m), n => { self.a.movzx(n as u8, RAX, m); self.vfromg(false, x, RAX); } }
            return self.vput(t, x, match s { 4 => 0, 3 => 1, _ => 2 });
        }
        let x = self.vs(t, 0);
        self.trap();
        let o = match s { 4 => return self.vmovu_store(m, x), 3 => (P66, 1, 0xd6), 2 => (PF3, 1, 0x11), 1 => { self.x2i((P66, 3, 0x15), x, m, 0); return; } _ => { self.x2i((P66, 3, 0x14), x, m, 0); return; } };
        self.x2(o, x, m);
    }
    /// LD1 to LD4, ST1 to ST4, single lanes
    pub fn structs(&mut self) {
        let i = self.i;
        let (q, load, post) = (i >> 30 & 1 != 0, i >> 22 & 1 != 0, i >> 23 & 1 != 0);
        let (t, n, m) = (rd(i), rn(i), rm(i));
        let len: i64;
        if i >> 24 & 1 == 0 {
            let r = match i >> 12 & 15 { 2 => 4, 6 => 3, 7 => 1, 10 => 2, _ => 0 };
            let s = i >> 10 & 3;
            let two = i >> 12 & 15 == 8 && (q || self.a.avx && s < 3);
            let many = if self.a.avx && (q || s < 3) { match i >> 12 & 15 { 0 => 4, 4 => 3, _ => 0 } } else { 0 };
            if r == 0 && !two && many == 0 || i >> 31 != 0 { return self.call_slow(); }
            let a = self.ea(n, 0);
            if many != 0 && s == 3 {
                // each register in two pieces
                len = 16 * many as i64;
                for k in 0..many {
                    let t = (t + k) & 31;
                    let (lo, hi) = (Mem { d: a.d + k as i32 * 8, ..a }, Mem { d: a.d + (many + k) as i32 * 8, ..a });
                    if load { let x = self.vd(t, 0); self.trap(); self.x2(MOVQ, x, lo); self.trap(); self.x3((N, 1, 0x16), x, x, hi); self.vput(t, x, 0); }
                    else { let x = self.vs(t, 0); self.trap(); self.x2((P66, 1, 0xd6), x, lo); self.trap(); self.x2((N, 1, 0x17), x, hi); }
                }
            } else if many != 0 {
                let rows = if q { many as i32 } else { (many + 1) as i32 / 2 };
                len = if q { 16 } else { 8 } * many as i64;
                let row = |k: i32| Mem { d: a.d + k * 16, ..a };
                // the last row of three registers of eight bytes is a short one
                let short = |k: i32| many == 3 && !q && k == 1;
                let p = |g: &mut Self, k: usize| if s == 0 { Rm::P(g.s.pool + k as u64 * 16) } else { g.a.lit(threes(k - APART, s as usize)) };
                let reg = |k: usize| (t + k) & 31;
                match (many, load) {
                    (4, true) => {
                        for k in 0..rows { self.trap(); self.vmovu(k as u8, row(k)); }
                        if s < 2 { let m = self.k(if s == 0 { C::FOUR8 } else { C::FOUR16 }); for k in 0..rows as u8 { self.x3(PSHUFB, k, k, m); } }
                        if q {
                            // that needs one more register than there are for everything: one of the four, one that nobody uses, or one whose contents wait
                            // in the place of the first of the four
                            let mut lent = None;
                            let x = match (0..4).find_map(|k| self.vhost(reg(k))).or(self.spare()) { Some(x) => x, None => { self.vstore(reg(0), 4); lent = Some(4); 4 } };
                            self.x3(UNPL[2], x, 0, 1);
                            self.x3(UNPH[2], 0, 0, 1);
                            self.x3(UNPL[2], 1, 2, 3);
                            self.x3(UNPH[2], 2, 2, 3);
                            self.x3(PUNPCKHQDQ, 3, x, 1);
                            self.x3(PUNPCKLQDQ, x, x, 1);
                            // the spare one belongs to one of the four, which gets its own contents last
                            self.x3(PUNPCKLQDQ, 1, 0, 2);
                            self.x3(PUNPCKHQDQ, 2, 0, 2);
                            self.movv(0, x);
                            if let Some(h) = lent { self.vload(h, reg(0)); }
                            for (k, x) in [0u8, 3, 1, 2].into_iter().enumerate() { self.vput(reg(k), x, 0); }
                        } else {
                            self.x3(UNPL[2], 2, 0, 1);
                            self.x3(UNPH[2], 3, 0, 1);
                            self.x2(MOVQ, 0, 2);
                            self.xsh(3, 3, 1, 2, 8);
                            self.x2(MOVQ, 2, 3);
                            self.xsh(3, 3, 3, 3, 8);
                            for k in 0..4 { self.vput(reg(k), k as u8, 1); }
                        }
                    }
                    (4, false) => {
                        let m = self.k(if s == 0 { C::FOUR8 } else { C::BACK16 });
                        for hi in 0..if q { 2 } else { 1 } {
                            let o = if hi == 1 { UNPH[2] } else { UNPL[2] };
                            let (x, y) = (self.vs(reg(0), 0), self.vm(reg(1)));
                            self.x3(o, 0, x, y);
                            let (x, y) = (self.vs(reg(2), 1), self.vm(reg(3)));
                            self.x3(o, 1, x, y);
                            for h in 0..2 { self.x3(if h == 0 { PUNPCKLQDQ } else { PUNPCKHQDQ }, 2, 0, 1); if s < 2 { self.x3(PSHUFB, 2, 2, m); } self.trap(); self.vmovu_store(row(hi * 2 + h), 2); }
                        }
                    }
                    (_, true) => {
                        for k in 0..rows { self.trap(); if short(k) { self.x2(MOVQ, k as u8, row(k)); } else { self.vmovu(k as u8, row(k)); } }
                        for c in 0..3 {
                            let mut lent = None;
                            let x = match self.vhost(reg(c)).or(self.spare()) { Some(x) => x, None => { self.vstore(reg(c), 4); lent = Some(4); 4 } };
                            for k in 0..rows as usize { let m = p(self, APART + 3 * c + k); if k == 0 { self.x3(PSHUFB, x, 0, m); } else { self.x3(PSHUFB, 3, k as u8, m); self.x3(POR, x, x, 3); } }
                            if let Some(h) = lent { self.vload(3, reg(c)); self.vstore(reg(c), x); self.movv(h, 3); self.vzset(reg(c), if q { 0 } else { 1 }); }
                            else { self.vput(reg(c), x, if q { 0 } else { 1 }); }
                        }
                    }
                    (_, false) => {
                        for k in 0..rows {
                            for c in 0..3 { let v = self.vs(reg(c), 1); let m = p(self, JOIN + 3 * k as usize + c); self.x3(PSHUFB, if c == 0 { 0 } else { 1 }, v, m); if c > 0 { self.x3(POR, 0, 0, 1); } }
                            self.trap();
                            if short(k) { self.x2((P66, 1, 0xd6), 0, row(k)); } else { self.vmovu_store(row(k), 0); }
                        }
                    }
                }
            } else if two && !q {
                let (t2, s) = ((t + 1) & 31, s as usize);
                len = 16;
                if load {
                    self.trap();
                    self.vmovu(0, a);
                    if s == 2 { self.x2i(PSHUFD, 0, 0, 0xd8); } else { let k = self.k(if s == 0 { C::PAIR8 } else { C::PAIR16 }); self.x3(PSHUFB, 0, 0, k); }
                    let x = self.vd(t2, 1);
                    self.xsh(3, 3, x, 0, 8);
                    self.vput(t2, x, 1);
                    self.vfin(t, 0, false);
                } else { let (x, y) = (self.vs(t, 0), self.vm(t2)); self.x3(UNPL[s], 1, x, y); self.trap(); self.vmovu_store(a, 1); }
            } else if two {
                // pairs: even ones to the first, odd ones to the second
                let (t2, s) = ((t + 1) & 31, (i >> 10 & 3) as usize);
                len = 32;
                let a2 = Mem { d: a.d + 16, ..a };
                if load {
                    self.trap(); self.vmovu(0, a);
                    self.trap(); self.vmovu(1, a2);
                    self.uzp(s, false, 2, 0, 1);
                    self.uzp(s, true, 0, 0, 1);
                    self.vput(t, 2, 0);
                    self.vput(t2, 0, 0);
                } else {
                    let (x, y) = (self.vs(t, 0), self.vm(t2));
                    self.x3(UNPL[s], 1, x, y);
                    self.x3(UNPH[s], 2, x, y);
                    self.trap(); self.vmovu_store(a, 1);
                    self.trap(); self.vmovu_store(a2, 2);
                }
            } else {
                let s = if q { 4 } else { 3 };
                for k in 0..r { self.vaccess(s, load, (t + k) & 31, Mem { d: a.d + (k << s) as i32, ..a }); }
                len = (r << s) as i64;
            }
        } else {
            // one register: a lane, or the same for all lanes
            let (op, sb, sz) = (i >> 14 & 3, i >> 12 & 1, i >> 10 & 3);
            if i >> 31 != 0 || op == 1 && sz & 1 != 0 || op == 2 && (sz > 1 || sz == 1 && sb != 0) || op == 3 && (!load || sb != 0) { return self.call_slow(); }
            // or up to four registers, one after the other
            let regs = (i >> 13 & 1) << 1 | i >> 21 & 1;
            let a = self.ea(n, 0);
            let (s, lane) = match op { 0 => (0, (q as u32) << 3 | sb << 2 | sz), 1 => (1, (q as u32) << 2 | sb << 1 | sz >> 1), 2 => if sz & 1 == 0 { (2, (q as u32) << 1 | sb) } else { (3, q as u32) }, _ => (sz, 0) };
            len = ((regs + 1) << s) as i64;
            for k in 0..regs as usize + 1 {
                let (t, a) = ((t + k) & 31, Mem { d: a.d + ((k as i32) << s), ..a });
                if op == 3 {
                    let d = self.vd(t, 0);
                    self.trap();
                    if s == 3 && !q { self.x2(MOVQ, d, a); self.vput(t, d, 1); continue; }
                    if self.a.avx { self.x2((P66, 2, [0x78, 0x79, 0x58, 0x59][s as usize]), d, a); self.vfin(t, d, q); continue; }
                    match s { 3 => self.x2(MOVQ, 0, a), 2 => self.x2((PF3, 1, 0x10), 0, a), s => { self.a.movzx(s as u8, RAX, a); self.vfromg(false, 0, RAX); } }
                    self.spread(s, d, 0);
                    self.vfin(t, d, q);
                    continue;
                }
                let x = self.vs(t, 0);
                let o: (u8, Op) = match s { 0 => (0x20, (P66, 3, 0x14)), 1 => (0xc4, (P66, 3, 0x15)), _ => (0x22, (P66, 3, 0x16)) };
                self.trap();
                if load {
                    let map = if s == 1 { 1 } else { 3 };
                    if self.a.avx { self.a.vex(P66, map, o.0, s == 3, x, x, Rm::M(a), 1); } else { self.a.sse(P66, map, o.0, s == 3, x, a, 1); }
                    self.a.u8(lane as u8);
                    self.vput(t, x, 0);
                } else {
                    if self.a.avx { self.a.vex(P66, 3, o.1.2, s == 3, x, 0, Rm::M(a), 1); } else { self.a.sse(P66, 3, o.1.2, s == 3, x, a, 1); }
                    self.a.u8(lane as u8);
                }
            }
        }
        if post {
            let b = self.srcsp(n, RCX);
            if m == 31 { self.a.lea(true, b, at(b, len as i32)); } else { let r = self.src(m, RDX); self.a.lea(true, b, idx(b, r, 0, 0)); }
            self.putsp(n, b);
        }
    }

    // ---- pieces ----
    /// The lowest lane everywhere
    fn spread(&mut self, s: u32, d: u8, x: u8) {
        if self.a.avx { return self.x2((P66, 2, [0x78, 0x79, 0x58, 0x59][s as usize]), d, x); }
        match s {
            0 => { self.vzero(3); self.x3(PSHUFB, d, x, 3); }
            1 => { self.x2i((PF2, 1, 0x70), d, x, 0); self.x2i(PSHUFD, d, d, 0); }
            2 => self.x2i(PSHUFD, d, x, 0),
            _ => self.x3(PUNPCKLQDQ, d, x, x),
        }
    }
    /// Lane k of Vr everywhere, in x, where it may be already
    fn lane_(&mut self, s: u32, x: u8, r: usize, k: u32) -> u8 { let h = Held::Lane(s, r, k); match self.holds(h) { Some(y) => self.movv(x, y), None => self.lane(s, x, r, k) } self.hold(x, h); x }
    /// Lane k of Vr everywhere, in x
    fn lane(&mut self, s: u32, x: u8, r: usize, k: u32) {
        let v = self.vm(r);
        match s {
            3 => { let v = self.vm(r); self.x2i(PSHUFD, x, v, if k == 0 { 0x44 } else { 0xee }); }
            2 => self.x2i(PSHUFD, x, v, k as u8 * 0x55),
            1 => { if k < 4 { self.x2i((PF2, 1, 0x70), x, v, k as u8 * 0x55); self.x2i(PSHUFD, x, x, 0); } else { self.x2i((PF3, 1, 0x70), x, v, (k as u8 & 3) * 0x55); self.x2i(PSHUFD, x, x, 0xaa); } }
            _ => { self.movv(x, v); if k != 0 { self.xsh(3, 3, x, x, k as u8); } self.spread(0, x, x); }
        }
    }
    /// The even lanes of a and then those of b, or the odd ones. May use xmm3, and d must not be b.
    fn uzp(&mut self, s: usize, odd: bool, d: u8, a: u8, b: u8) {
        match s {
            0 | 1 => {
                let t = if d == a { 3 } else { d };
                let u = if t == 3 { b } else { 3 };
                let pack = if s == 0 { PACKUSWB } else { PACKUSDW };
                let k = self.k(if s == 0 { C::L16 } else { C::L32 });
                let one = |g: &mut Self, d: u8, a: u8| if odd { g.xsh(2, s as u32 + 1, d, a, 8 << s) } else { g.x3(PAND, d, a, k) };
                one(self, t, a);
                one(self, u, b);
                self.x3(pack, d, t, u);
            }
            2 => self.x3i(SHUFPS, d, a, b, if odd { 0xdd } else { 0x88 }),
            _ => self.x3(if odd { PUNPCKHQDQ } else { PUNPCKLQDQ }, d, a, b),
        }
    }
    /// Half of Vr made wider, in x: lanes of 1 << s bytes, the upper half if `hi`
    fn widen(&mut self, x: u8, r: usize, s: u32, signed: bool, hi: bool) {
        let o = PMOVX[!signed as usize][s as usize];
        match self.vm(r) { Rm::M(m) => self.x2(o, x, Mem { d: m.d + if hi { 8 } else { 0 }, ..m }), v => if hi { self.x2i(PSHUFD, x, v, 0xee); self.x2(o, x, x); } else { self.x2(o, x, v); } }
    }
    /// Not, by way of xmm3
    fn vnot(&mut self, d: u8, a: u8) { let k = self.k(C::ONES); self.x3(PXOR, d, a, k); }
    /// The result of an operation on numbers is in x: if it is none, let the interpreter do the instruction again.
    /// Registers of the guest must not have changed yet.
    fn check(&mut self, vec: bool, dbl: bool, x: u8) {
        self.clob();
        let j = if vec {
            self.x3i((if dbl { P66 } else { N }, 1, 0xc2), 3, x, x, 3);
            if self.a.avx { self.a.vex(N, 1, 0x50, false, RAX, 0, Rm::R(3), 0); } else { self.a.sse(N, 1, 0x50, false, RAX, 3, 0); }
            self.a.test(false, RAX, RAX);
            self.a.jcc_(NE)
        } else { self.x2((if dbl { P66 } else { N }, 1, 0x2e), x, x); self.a.jcc_(P_) };
        self.later(vec![j]);
    }
    /// An operation of this machine that raises "invalid" when the interpreter has to do it
    fn fop(&mut self, vec: bool, dbl: bool, op: u8, x: u8, a: u8, b: Rm) {
        let pre = match (vec, dbl) { (true, false) => N, (true, true) => P66, (false, false) => PF3, _ => PF2 };
        if self.careful { self.clob(); }
        self.trap();
        self.x3((pre, 1, op), x, a, b);
        if self.careful { self.check(vec, dbl, x); }
    }

    // ---- everything ----
    pub fn simd(&mut self) {
        let i = self.i;
        match i >> 24 {
            0x1e | 0x9e => self.fp(),
            0x1f => self.fp3(),
            0x0e | 0x2e | 0x4e | 0x6e => self.vreg(),
            0x0f | 0x2f | 0x4f | 0x6f => self.vimm(),
            0x5e | 0x7e => self.sreg(),
            0x5f | 0x7f => self.simm(),
            _ => self.call_slow(),
        }
    }
    fn fp(&mut self) {
        let i = self.i;
        let ty = i >> 22 & 3;
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let sf = i >> 31 != 0;
        let dbl = ty == 1;
        if ty > 1 && !(ty == 2 && i >> 16 & 63 == 0x2e || ty == 2 && i >> 16 & 63 == 0x2f) { return self.call_slow(); }
        let z = if dbl { 1 } else { 2 };
        if i >> 21 & 1 == 0 {
            let fb = 64 - (i >> 10 & 63) as u64;
            // times or by a power of two, which changes nothing else
            let scale = |e: u64| if dbl { (1023 + e) << 52 } else { (127 + e) << 23 };
            match i >> 16 & 31 {
                2 | 3 if sf || fb <= 32 => {
                    self.toint(sf, i >> 16 & 1 == 0, dbl, n, 0);
                    self.a.movi(RAX, if dbl { (1023 - fb) << 52 } else { (127 - fb) << 23 });
                    self.vfromg(dbl, 1, RAX);
                    self.x3((if dbl { PF2 } else { PF3 }, 1, 0x59), 0, 0, 1);
                    self.vput(d, 0, z);
                }
                24 | 25 if (sf || fb <= 32) && !self.careful => {
                    self.a.movi(RAX, scale(fb));
                    self.vfromg(dbl, 0, RAX);
                    let v = self.vm(n);
                    self.trap();
                    self.x3((if dbl { PF2 } else { PF3 }, 1, 0x59), 0, 0, v);
                    self.tog(sf, i >> 16 & 1 == 0, dbl, d, 0);
                }
                _ => self.call_slow(),
            }
            return;
        }
        match i >> 10 & 3 {
            0 if i >> 10 & 63 == 0 => {
                let (rmode, op) = (i >> 19 & 3, i >> 16 & 7);
                match (rmode, op) {
                    (_, 0 | 1) => {
                        if self.careful { return self.call_slow(); }
                        let v = self.vs(n, 0);
                        let x = if rmode == 3 { v } else { self.trap(); self.x3i((P66, 3, 0x0a + dbl as u8), 0, 0, v, 8 | [0, 2, 1][rmode as usize]); 0 };
                        self.tog(sf, op == 0, dbl, d, x);
                    }
                    (0, 2 | 3) => { self.toint(sf, op == 2, dbl, n, 0); self.vput(d, 0, z); }
                    (0, 4 | 5) if self.a.avx && !self.careful => { let v = self.vs(n, 0); self.nearest(false, dbl, 0, v); self.tog(sf, op == 4, dbl, d, 0); }
                    (0, 6) => { if sf != dbl { return self.call_slow(); } let h = self.dst(d, RAX); match self.vm(n) { Rm::M(m) => self.a.mov(sf, h, m), Rm::R(x) => self.gfromv(sf, h, x), _ => {} } self.put(d, h); }
                    (0, 7) => { if sf != dbl { return self.call_slow(); } let h = self.src(n, RAX); let x = self.vd(d, 0); self.vfromg(sf, x, h); self.vput(d, x, z); }
                    (1, 6) => { if !sf || ty != 2 { return self.call_slow(); } let h = self.dst(d, RAX); match self.vm(n) { Rm::M(m) => self.a.mov(true, h, Mem { d: m.d + 8, ..m }), Rm::R(x) => { if self.a.avx { self.a.vex(P66, 3, 0x16, true, x, 0, Rm::R(h), 1); } else { self.a.sse(P66, 3, 0x16, true, x, h, 1); } self.a.u8(1); } _ => {} } self.put(d, h); }
                    (1, 7) => { if !sf || ty != 2 { return self.call_slow(); } let h = self.src(n, RAX); let x = self.vs(d, 0); if self.a.avx { self.a.vex(P66, 3, 0x22, true, x, x, Rm::R(h), 1); } else { self.a.sse(P66, 3, 0x22, true, x, h, 1); } self.a.u8(1); self.vput(d, x, 0); }
                    _ => self.call_slow(),
                }
            }
            0 if i >> 10 & 31 == 16 => {
                let x = self.vd(d, 0);
                let v = self.vm(n);
                match i >> 15 & 63 {
                    0 => { self.low(dbl, x, v); self.vput(d, x, z); }
                    1 => { let v = self.vs(n, 0); let k = self.k(if dbl { C::ABSD } else { C::ABSS }); self.x3(PAND, x, v, k); self.vput(d, x, z); }
                    2 => { self.low(dbl, x, v); let k = self.k(if dbl { C::NEGD } else { C::NEGS }); self.x3(PXOR, x, x, k); self.vput(d, x, z); }
                    3 => { self.low(dbl, 0, v); self.fop(false, dbl, 0x51, 0, 0, Rm::R(0)); self.vput(d, 0, z); }
                    4 if dbl => { self.f2f(true, d, v); }
                    5 if ty == 0 => { self.f2f(false, d, v); }
                    12 if self.a.avx && !self.careful => { let v = self.vs(n, 0); self.nearest(false, dbl, 0, v); self.low(dbl, 0, Rm::R(0)); self.vput(d, 0, z); }
                    k @ (8..=11 | 14 | 15) => {
                        if self.careful { return self.call_slow(); }
                        self.low(dbl, 0, v);
                        self.trap();
                        self.x3i((P66, 3, 0x0a + dbl as u8), 0, 0, 0, match k { 8 => 8, 9 => 10, 10 => 9, 11 => 11, _ => 12 });
                        self.vput(d, 0, z);
                    }
                    _ => self.call_slow(),
                }
            }
            0 if i >> 10 & 15 == 8 => {
                let zero = i >> 3 & 1 != 0;
                if !self.wants() { return; }
                self.clob();
                let turn = self.next_cond();
                let o = (if dbl { P66 } else { N }, 1, 0x2e);
                if zero { self.vzero(1); }
                let (a, b) = (n, m);
                if turn { let x = if zero { 1 } else { self.vs(b, 1) }; let v = self.vm(a); self.trap(); self.x2(o, x, v); } else { let x = self.vs(a, 0); let v = if zero { Rm::R(1) } else { self.vm(b) }; self.trap(); self.x2(o, x, v); }
                self.set_fl(if turn { Fl::Fpx } else { Fl::Fp });
            }
            0 if i >> 10 & 7 == 4 => {
                let v = crate::a64::simd::imm8(dbl, i >> 13 & 255);
                let x = self.vd(d, 0);
                self.a.movi(RAX, v);
                self.vfromg(dbl, x, RAX);
                self.vput(d, x, z);
            }
            1 => {
                // a comparison if a condition holds, or these flags
                if !self.wants() { return; }
                let c = i >> 12 & 15;
                let cc = if c < 14 { Some(self.cond(c)) } else { None };
                let a = self.vs(n, 0);
                let v = self.vm(m);
                let no = cc.map(|c| self.unless(c));
                self.trap();
                self.x2((if dbl { P66 } else { N }, 1, 0x2e), a, v);
                let f = self.s.fsave;
                self.a.call(f);
                if let Some(no) = no {
                    let j = self.a.jmp8();
                    for x in no { self.a.to8(x); }
                    self.put_flags(i & 15);
                    self.a.to8(j);
                }
                self.flags_there();
            }
            2 => {
                let op = match i >> 12 & 15 { 0 | 8 => 0x59, 1 => 0x5e, 2 => 0x58, 3 => 0x5c, 4..=7 => return self.fminmax(false, dbl, i >> 12 & 1 != 0, false, d, n, m, true), _ => return self.call_slow() };
                let a = self.vs(n, 0);
                let v = self.vm(m);
                // into its place at once, if that does not hold an operand that may be needed again
                let x = if if self.careful { d != n && d != m } else { d != m || self.a.avx } { self.vd(d, 0) } else { 0 };
                self.fop(false, dbl, op, x, a, v);
                if self.vz(n) < z { let r = Rm::R(x); self.low(dbl, x, r); }
                if i >> 12 & 15 == 8 { let k = self.k(if dbl { C::NEGD } else { C::NEGS }); self.x3(PXOR, x, x, k); }
                self.vput(d, x, z);
            }
            3 => {
                let c = i >> 12 & 15;
                let (a, b) = (self.vm(n), self.vm(m));
                if c >= 14 { self.low(dbl, 0, a); return self.vput(d, 0, z); }
                let cc = self.cond(c);
                self.low(dbl, 0, b);
                let no = self.unless(cc);
                self.low(dbl, 0, a);
                for j in no { self.a.to8(j); }
                self.vput(d, 0, z);
            }
            _ => self.call_slow(),
        }
    }
    /// To the nearest whole number, halves away from zero, in x: a little less than a half more, and then cut off. For newer processors
    fn nearest(&mut self, vec: bool, dbl: bool, x: u8, a: u8) {
        let two = |v: u64| if dbl { [v; 2] } else { [v | v << 32; 2] };
        let (sign, half) = if dbl { (two(1 << 63), two(0x3fdf_ffff_ffff_ffff)) } else { (two(0x8000_0000), two(0x3eff_ffff)) };
        let (sign, half) = (self.a.lit(sign), self.a.lit(half));
        self.movv(1, a);
        self.x3(PAND, 2, 1, sign);
        self.x3(POR, 2, 2, half);
        self.fop(vec, dbl, 0x58, x, 1, Rm::R(2));
        if vec { self.x2i((P66, 3, 8 + dbl as u8), x, x, 11); } else { self.x3i((P66, 3, 0x0a + dbl as u8), x, x, x, 11); }
    }
    /// From double to single (`down`) or back
    fn f2f(&mut self, down: bool, d: usize, v: Rm) {
        self.low(down, 1, v);
        self.vzero(0);
        if self.careful { self.clob(); }
        self.trap();
        self.x3((if down { PF2 } else { PF3 }, 1, 0x5a), 0, 0, 1);
        if self.careful { self.check(false, !down, 0); }
        self.vput(d, 0, if down { 2 } else { 1 });
    }
    /// Xn or Wn as a number, in x
    fn toint(&mut self, sf: bool, signed: bool, dbl: bool, n: usize, x: u8) {
        let r = self.rmz(n, RAX);
        let pre = if dbl { PF2 } else { PF3 };
        let cvt = |g: &mut Self, w: bool, r: Rm| if g.a.avx { g.a.vex(pre, 1, 0x2a, w, x, x, r, 0) } else { g.a.sse(pre, 1, 0x2a, w, x, r, 0) };
        self.vzero(x);
        if signed { return cvt(self, sf, r); }
        if !sf { self.a.mov(false, RAX, r); return cvt(self, true, Rm::R(RAX)); }
        // without a sign: halve what is too big, and keep in mind whether something was lost
        self.clob();
        let r = self.rmz(n, RAX);
        self.a.mov(true, RAX, r);
        self.a.test(true, RAX, RAX);
        let big = self.a.jcc8(S);
        cvt(self, true, Rm::R(RAX));
        let end = self.a.jmp8();
        self.a.to8(big);
        self.a.mov(false, RCX, RAX);
        self.a.alu_i(AND, false, RCX, 1);
        self.a.shift_i(SHR, true, RAX, 1);
        self.a.alu(OR, true, RAX, RCX);
        cvt(self, true, Rm::R(RAX));
        self.x3((pre, 1, 0x58), x, x, x);
        self.a.to8(end);
    }
    /// The number in x, cut off, to Xd or Wd. What does not fit is for the interpreter.
    fn tog(&mut self, sf: bool, signed: bool, dbl: bool, d: usize, x: u8) { self.togr(sf, signed, dbl, x); self.put(d, RAX); }
    fn togr(&mut self, sf: bool, signed: bool, dbl: bool, x: u8) {
        self.clob();
        let pre = if dbl { PF2 } else { PF3 };
        self.trap();
        if self.a.avx { self.a.vex(pre, 1, 0x2c, true, RAX, 0, Rm::R(x), 0); } else { self.a.sse(pre, 1, 0x2c, true, RAX, x, 0); }
        let j = match (sf, signed) {
            // the one number that also means "does not fit"
            (true, true) => { self.a.alu_i(CMP, true, RAX, 1); self.a.jcc_(O) }
            (true, false) => { self.a.test(true, RAX, RAX); self.a.jcc_(S) }
            (false, s) => { if s { self.a.movsx(2, true, RCX, RAX); } else { self.a.mov(false, RCX, RAX); } self.a.alu(CMP, true, RCX, RAX); if s { self.a.mov(false, RAX, RAX); } self.a.jcc_(NE) }
        };
        self.later(vec![j]);
    }
    /// 2 - n * m, or half of 3 - n * m: the steps of approximations
    fn step(&mut self, vec: bool, dbl: bool, half: bool, d: usize, n: usize, m: usize, q: bool) {
        if half && self.careful { return self.call_slow(); }
        let k = self.k(match (half, dbl) { (false, false) => C::TWO, (false, true) => C::TWOD, (_, false) => C::THREE, _ => C::THREED });
        self.movv(0, k);
        let (mut a, mut b) = (self.vs(n, 1), self.vm(m));
        if vec && !q { self.x2(MOVQ, 1, a); a = 1; self.x2(MOVQ, 2, b); b = Rm::R(2); }
        self.clob();
        self.trap();
        self.a.vex(P66, 2, if vec { 0xbc } else { 0xbd }, dbl, 0, a, b, 0);
        if half {
            // half of what is too big may fit: only finite numbers go on, for the others the difference is none
            self.trap();
            self.x3((if vec { if dbl { P66 } else { N } } else if dbl { PF2 } else { PF3 }, 1, 0x5c), 3, 0, 0);
        }
        self.check(vec, dbl, if half { 3 } else { 0 });
        if half { let k = self.k(if dbl { C::HALFD } else { C::HALF }); self.x3((if dbl { P66 } else { N }, 1, 0x59), 0, 0, k); }
        if vec { return self.vfin(d, 0, q); }
        self.low(dbl, 0, Rm::R(0));
        self.vput(d, 0, if dbl { 1 } else { 2 });
    }
    fn fp3(&mut self) {
        let i = self.i;
        let ty = i >> 22 & 3;
        if ty > 1 || !self.fma { return self.call_slow(); }
        let dbl = ty == 1;
        let (d, n, m, a) = (rd(i), rn(i), rm(i), (i >> 10 & 31) as usize);
        let v = self.vm(a);
        self.low(dbl, 0, v);
        let (x, v) = (self.vs(n, 1), self.vm(m));
        let op = match (i >> 21 & 1, i >> 15 & 1) { (0, 0) => 0xb9, (0, _) => 0xbd, (_, 0) => 0xbf, _ => 0xbb };
        self.clob();
        self.trap();
        self.a.vex(P66, 2, op, dbl, 0, x, v, 0);
        // which of several is handed on is another matter than for the other operations
        self.check(false, dbl, 0);
        self.vput(d, 0, if dbl { 1 } else { 2 });
    }
    /// The bigger or the smaller; anything that is no number is for the interpreter. With pairs of lanes the operands are in xmm0 and xmm1.
    fn fminmax(&mut self, vec: bool, dbl: bool, min: bool, pairs: bool, d: usize, n: usize, m: usize, q: bool) {
        if self.careful { return self.call_slow(); }
        self.clob();
        let pre = match (vec, dbl) { (true, false) => N, (true, true) => P66, (false, false) => PF3, _ => PF2 };
        let (a, b) = if pairs { (0, 1) } else { (self.vs(n, 0), self.vs(m, 1)) };
        // zeros with different signs: in both orders, then their common bits or all of them
        let (op, join) = if min { (0x5d, (N, 1, 0x56)) } else { (0x5f, (N, 1, 0x54)) };
        self.trap();
        self.x3i((pre, 1, 0xc2), 3, a, b, 3);
        if vec { self.x2((N, 1, 0x50), RAX, 3); } else { self.gfromv(false, RAX, 3); }
        if vec && !q { self.a.test_i(false, RAX, 3); } else { self.a.test(false, RAX, RAX); }
        let j = self.a.jcc_(NE);
        self.later(vec![j]);
        // the old form needs xmm3 itself when operands are in the way: here they never are
        self.x3((pre, 1, op), 2, a, b);
        if self.a.avx { self.x3((pre, 1, op), 3, b, a); } else { self.movv(3, b); self.a.sse(pre, 1, op, false, 3, a, 0); }
        self.x3(join, 2, 2, 3);
        if vec { return self.vfin(d, 2, q); }
        self.low(dbl, 2, Rm::R(2));
        self.vput(d, 2, if dbl { 1 } else { 2 });
    }
    /// One lane, the way of the vector unit
    fn sreg(&mut self) {
        let i = self.i;
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let (u, sz) = (i >> 29 & 1, i >> 22 & 3);
        if i >> 21 & 1 != 0 {
            if i >> 10 & 1 != 0 {
                let op = i >> 11 & 31;
                if op == 0x10 && sz == 3 { let a = self.vs(n, 0); let v = self.vm(m); self.x3(if u == 0 { PADD[3] } else { PSUB[3] }, 0, a, v); return self.vfin(d, 0, false); }
                if matches!(op, 6 | 7 | 0x11) && sz == 3 { self.compare(op, u, 3, d, n, m); return self.half(d); }
                let (alt, dbl) = (sz >> 1, sz & 1 != 0);
                let z = if dbl { 1 } else { 2 };
                let pre = if dbl { PF2 } else { PF3 };
                match (op, u, alt) {
                    (0x1a, 1, 1) => {
                        let a = self.vs(n, 0);
                        let v = self.vm(m);
                        self.fop(false, dbl, 0x5c, 2, a, v);
                        let k = self.k(if dbl { C::ABSD } else { C::ABSS });
                        self.x3(PAND, 2, 2, k);
                        self.vput(d, 2, z);
                    }
                    (0x1f, 0, _) if self.fma => { self.step(false, dbl, alt != 0, d, n, m, true); }
                    (0x1c, 0, 0) | (0x1c | 0x1d, 1, _) => {
                        let (mut a, mut b) = (self.vs(n, 0), self.vs(m, 1));
                        if op == 0x1d { let k = self.k(if dbl { C::A64 } else { C::A32 }); self.x3(PAND, 0, a, k); a = 0; self.x3(PAND, 1, b, k); b = 1; }
                        self.trap();
                        if u == 0 { self.x3i((pre, 1, 0xc2), 2, a, b, 0); } else { let k = if alt == 0 { 2 } else { 1 }; self.x3i((pre, 1, 0xc2), 2, b, a, if self.a.avx { k | 0x10 } else { k }); }
                        self.low(dbl, 2, Rm::R(2));
                        self.vput(d, 2, z);
                    }
                    _ => self.call_slow(),
                }
                return;
            }
            if i >> 17 & 15 == 0 && i >> 11 & 1 == 1 {
                let op = i >> 12 & 31;
                let dbl = sz & 1 != 0;
                match (op, u) {
                    // SCVTF, UCVTF from the same kind of register
                    (0x1d, 1) if sz == 0 => { match self.vm(n) { Rm::R(x) => self.gfromv(false, RAX, x), v => self.a.mov(false, RAX, v) } self.vzero(0); if self.a.avx { self.a.vex(PF3, 1, 0x2a, true, 0, 0, Rm::R(RAX), 0); } else { self.a.sse(PF3, 1, 0x2a, true, 0, RAX, 0); } self.vput(d, 0, 2); }
                    (0x1d, 1) if sz == 1 && !self.careful => { self.wide2num(false, n); self.low(true, 0, Rm::R(0)); self.vput(d, 0, 1); }
                    (0x1d, _) if sz < 2 && u == 0 => {
                        let v = self.vm(n);
                        if dbl { match v { Rm::R(x) => self.gfromv(true, RAX, x), v => self.a.mov(true, RAX, v) } self.vzero(0); if self.a.avx { self.a.vex(PF2, 1, 0x2a, true, 0, 0, Rm::R(RAX), 0); } else { self.a.sse(PF2, 1, 0x2a, true, 0, RAX, 0); } return self.vput(d, 0, 1); }
                        self.low(false, 0, v);
                        self.x2((N, 1, 0x5b), 0, 0);
                        self.vput(d, 0, 2);
                    }
                    (8..=10, _) if sz == 3 && !(op == 10 && u == 1) => { self.compare0(op, u, 3, d, n); self.half(d); }
                    // FCVTZS, FCVTZU into the same kind of register
                    (0x1b, _) if sz > 1 && !self.careful => { let x = self.vs(n, 0); self.togr(dbl, u == 0, dbl, x); self.vfromg(dbl, 0, RAX); self.vput(d, 0, if dbl { 1 } else { 2 }); }
                    (0x0c | 0x0d, _) | (0x0e, 0) if sz > 1 => {
                        let a = self.vs(n, 1);
                        self.vzero(0);
                        let (x, y, k) = match (op, u) { (0x0c, 0) => (0, a, 1), (0x0c, _) => (0, a, 2), (0x0d, 0) => (a, 0, 0), (0x0d, _) => (a, 0, 2), _ => (a, 0, 1) };
                        self.trap();
                        self.x3i((if dbl { PF2 } else { PF3 }, 1, 0xc2), 2, x, y, if self.a.avx && k != 0 { k | 0x10 } else { k });
                        self.low(dbl, 2, Rm::R(2));
                        self.vput(d, 2, if dbl { 1 } else { 2 });
                    }
                    (0x0b, 1) if sz == 3 => { self.vzero(0); let v = self.vm(n); self.x3(PSUB[3], 0, 0, v); self.vfin(d, 0, false); }
                    _ => self.call_slow(),
                }
                return;
            }
            if i >> 17 & 15 == 8 {
                // ADDP, FADDP, FMAXNMP ...: both lanes of one register
                let op = i >> 12 & 31;
                let dbl = sz & 1 != 0;
                match (op, u) {
                    (0x1b, 0) if sz == 3 => { let v = self.vm(n); self.x2i(PSHUFD, 0, v, 0xee); let v = self.vm(n); self.x3(PADD[3], 0, 0, v); self.vfin(d, 0, false); }
                    (0x0d, 1) if sz < 2 => {
                        let a = self.vs(n, 1);
                        self.x2i(PSHUFD, 2, a, if dbl { 0xee } else { 0x55 });
                        self.fop(false, dbl, 0x58, 0, a, Rm::R(2));
                        self.low(dbl, 0, Rm::R(0));
                        self.vput(d, 0, if dbl { 1 } else { 2 });
                    }
                    _ => self.call_slow(),
                }
                return;
            }
            return self.call_slow();
        }
        if i >> 10 & 63 == 1 && u == 0 && sz == 0 {
            // DUP of one lane
            let s = (i >> 16 & 31).trailing_zeros();
            if s > 3 { return self.call_slow(); }
            let k = (i >> 16 & 31) >> (s + 1);
            match s {
                3 => { let v = self.vm(n); self.x2i(PSHUFD, 0, v, if k == 0 { 0x44 } else { 0xee }); self.vfin(d, 0, false); }
                2 => { let v = self.vs(n, 0); self.x2i(PSHUFD, 0, v, k as u8); self.low(false, 0, Rm::R(0)); self.vput(d, 0, 2); }
                _ => { let v = self.vs(n, 0); self.pextr(s, RAX, v, k as u8); self.vfromg(false, 0, RAX); self.vput(d, 0, 2); }
            }
            return;
        }
        self.call_slow()
    }
    /// Only the lower half of Vr counts.
    fn half(&mut self, r: usize) { let v = self.vs(r, 0); let h = self.vd(r, 0); self.x2(MOVQ, h, v); self.vput(r, h, 1); }
    /// Lane k of x to a register: 1 or 2 bytes, or 4 and 8
    fn pextr(&mut self, s: u32, r: u8, x: u8, k: u8) {
        if s > 1 && k == 0 { return self.gfromv(s == 3, r, x); }
        if self.a.avx { self.a.vex(P66, 3, [0x14, 0x15, 0x16, 0x16][s as usize], s == 3, x, 0, Rm::R(r), 1); } else { self.a.sse(P66, 3, [0x14, 0x15, 0x16, 0x16][s as usize], s == 3, x, r, 1); }
        self.a.u8(k);
    }
    fn pinsr(&mut self, s: u32, x: u8, r: u8, k: u8) {
        let (map, op) = [(3, 0x20), (1, 0xc4), (3, 0x22), (3, 0x22)][s as usize];
        if self.a.avx { self.a.vex(P66, map, op, s == 3, x, x, Rm::R(r), 1); } else { self.a.sse(P66, map, op, s == 3, x, r, 1); }
        self.a.u8(k);
    }
    fn simm(&mut self) {
        let i = self.i;
        let (d, n) = (rd(i), rn(i));
        let (u, immh) = (i >> 29 & 1, i >> 19 & 15);
        if i >> 10 & 1 == 0 {
            // one number times a lane
            let sz = i >> 22 & 3;
            let op = i >> 12 & 15;
            if u != 0 || sz < 2 || !matches!(op, 9 | 1 | 5) || op != 9 && !self.fma { return self.call_slow(); }
            let dbl = sz == 3;
            let (h, l) = (i >> 11 & 1, i >> 21 & 1);
            let m = (i >> 16 & 31) as usize;
            self.lane(sz, 2, m, if dbl { h } else { h << 1 | l });
            let a = self.vs(n, 1);
            if op == 9 { self.fop(false, dbl, 0x59, 0, a, Rm::R(2)); }
            else { let v = self.vm(d); self.low(dbl, 0, v); self.clob(); self.trap(); self.a.vex(P66, 2, if op == 1 { 0xb9 } else { 0xbd }, dbl, 0, a, Rm::R(2), 0); self.check(false, dbl, 0); }
            self.low(dbl, 0, Rm::R(0));
            return self.vput(d, 0, if dbl { 1 } else { 2 });
        }
        let v = i >> 16 & 127;
        if immh & 8 == 0 { return self.call_slow(); }
        let (r, l) = ((128 - v) as u8, (v - 64) as u8);
        let a = self.vs(n, 0);
        match (i >> 11 & 31, u) {
            (0, 1) => { if r > 63 { self.vzero(0) } else { self.xsh(2, 3, 0, a, r) } self.vfin(d, 0, false); }
            (0, 0) => { self.shr(3, true, 0, a, r); self.vfin(d, 0, false); }
            (10, 0) => { self.xsh(6, 3, 0, a, l); self.vfin(d, 0, false); }
            (2, 1) if r < 64 => { self.xsh(2, 3, 0, a, r); let v = self.vm(d); self.x3(PADD[3], 0, 0, v); self.vfin(d, 0, false); }
            _ => self.call_slow(),
        }
    }
    /// CMGT, CMGE, CMHI, CMHS, CMEQ, CMTST
    fn compare(&mut self, op: u32, u: u32, s: usize, d: usize, n: usize, m: usize) {
        let (a, b) = (self.vs(n, 0), self.vs(m, 1));
        match (op, u) {
            (0x11, 1) => self.x3(PEQ[s], 2, a, b),
            (0x11, _) => { self.x3(PAND, 2, a, b); self.vzero(3); self.x3(PEQ[s], 2, 2, 3); self.vnot(2, 2); }
            (6, 0) => self.x3(PGT[s], 2, a, b),
            (7, 0) => { self.x3(PGT[s], 2, b, a); self.vnot(2, 2); }
            (_, _) if s < 3 => {
                // a is not below b if it is the bigger one of the two; it is above if it is not the smaller one
                self.x3(if op == 7 { PMAX[1][s] } else { PMIN[1][s] }, 2, a, b);
                self.x3(PEQ[s], 2, 2, a);
                if op == 6 { self.vnot(2, 2); }
            }
            _ => {
                let k = self.k(C::S64);
                self.x3(PXOR, 2, a, k);
                self.movv(0, b);
                self.x3(PXOR, 1, 0, k);
                if op == 6 { self.x3(PGT[3], 2, 2, 1); } else { self.x3(PGT[3], 2, 1, 2); self.vnot(2, 2); }
            }
        }
        self.vput(d, 2, 0);
    }
    /// The same with zero: above, not below, equal, not above, below
    fn compare0(&mut self, op: u32, u: u32, s: usize, d: usize, n: usize) {
        let a = self.vs(n, 0);
        self.vzero(1);
        match (op, u) {
            (8, 0) => self.x3(PGT[s], 2, a, 1),
            (8, _) => { self.x3(PGT[s], 2, 1, a); self.vnot(2, 2); }
            (9, 0) => self.x3(PEQ[s], 2, a, 1),
            (9, _) => { self.x3(PGT[s], 2, a, 1); self.vnot(2, 2); }
            _ => self.x3(PGT[s], 2, 1, a),
        }
        self.vput(d, 2, 0);
    }
    /// Products of 8, 16 or 32 bits, cut off
    fn mullo(&mut self, s: u32, x: u8, a: u8, b: u8) {
        match s {
            1 => self.x3(PMULLW, x, a, b),
            2 => self.x3(PMULLD, x, a, b),
            _ => {
                // two at a time; x is not one of the operands
                self.xsh(2, 1, 3, a, 8);
                if self.a.avx { self.xsh(2, 1, x, b, 8); self.x3(PMULLW, 3, 3, x); } else { self.movv(x, b); self.a.sse(P66, 1, 0x71, false, 2, x, 1); self.a.u8(8); self.a.sse(P66, 1, 0xd5, false, 3, x, 0); }
                self.xsh(6, 1, 3, 3, 8);
                self.movv(x, a);
                if self.a.avx { self.x3(PMULLW, x, x, b); } else { self.a.sse(P66, 1, 0xd5, false, x, b, 0); }
                let k = self.k(C::L16);
                self.x3(PAND, x, x, k);
                self.x3(POR, x, x, 3);
            }
        }
    }
    /// Products twice as wide of the lanes of 1 << s bytes in one half of Vn and b
    fn mulwide(&mut self, s: u32, signed: bool, hi: bool, x: u8, n: usize, b: Rm, bt: u8) {
        match s {
            0 => { unreachable!() }
            1 => {
                let a = self.vs(n, 1);
                let y = match b { Rm::R(r) => r, m => { self.movv(bt, m); bt } };
                self.x3(PMULLW, 0, a, y);
                self.x3(if signed { PMULHW } else { PMULHUW }, 3, a, y);
                if self.a.avx { self.x3(if hi { UNPH[1] } else { UNPL[1] }, x, 0, 3); } else { self.a.sse(P66, 1, if hi { 0x69 } else { 0x61 }, false, 0, 3, 0); self.movv(x, 0); }
            }
            _ => {
                let v = self.vm(n);
                self.x2i(PSHUFD, 0, v, if hi { 0xfa } else { 0x50 });
                self.x2i(PSHUFD, bt, b, if hi { 0xfa } else { 0x50 });
                self.x3(if signed { (P66, 2, 0x28) } else { (P66, 1, 0xf4) }, x, 0, bt);
            }
        }
    }
    /// Lanes of 2 << s bytes in x cut down to their lower halves, in the lower half of x
    fn narrow(&mut self, s: u32, x: u8) {
        match s {
            0 => { let k = self.k(C::L16); self.x3(PAND, x, x, k); self.x3(PACKUSWB, x, x, x); }
            1 => { let k = self.k(C::L32); self.x3(PAND, x, x, k); self.x3(PACKUSDW, x, x, x); }
            _ => self.x2i(PSHUFD, x, x, 0x08),
        }
    }
    /// Eight bytes in x to the lower half of Vd, whose upper one becomes empty, or to the upper half, and the lower one stays
    fn putn(&mut self, d: usize, x: u8, hi: bool) { if hi { let o = self.vs(d, 1); self.x3(PUNPCKLQDQ, 2, o, x); self.vput(d, 2, 0); } else { self.vfin(d, x, false); } }
    /// The bigger minus the smaller
    fn diff(&mut self, s: usize, u: usize, x: u8, a: u8, b: u8) { self.x3(PMAX[u][s], 3, a, b); self.x3(PMIN[u][s], x, a, b); if self.a.avx { self.x3(PSUB[s], x, 3, x); } else { self.a.sse(P66, 1, PSUB[s].2, false, 3, x, 0); self.movv(x, 3); } }
    /// 8 bits have no shifts of their own; `op` as in `xsh`
    fn sh8(&mut self, op: u8, d: u8, a: u8, n: u8) {
        if n > 7 && op != 4 { return self.vzero(d); }
        let n = n.min(7);
        let m = Rm::P(self.s.pool + (if op == 6 { SHL8 } else { SHR8 } + n as usize) as u64 * 16);
        self.xsh(if op == 4 { 2 } else { op }, 1, d, a, n);
        self.x3(PAND, d, d, m);
        // bring the sign down
        if op == 4 { self.a.movi(RAX, (0x80u64 >> n) * 0x0101_0101); self.vfromg(false, 3, RAX); self.x2i(PSHUFD, 3, 3, 0); self.x3(PXOR, d, d, 3); self.x3(PSUB[0], d, d, 3); }
    }
    /// All lanes to the right by 1 to all of their bits
    fn shr(&mut self, s: u32, signed: bool, d: u8, a: u8, n: u8) {
        let bits = 8u8 << s;
        match (s, signed) {
            (0, _) => self.sh8(if signed { 4 } else { 2 }, d, a, n),
            (3, true) => {
                // from the upper halves, whose shifts know about signs
                if n >= 32 { self.x2i(PSHUFD, 3, a, 0xf5); self.x2i(PSHUFD, d, a, 0xf5); self.xsh(4, 2, 3, 3, 31); self.xsh(4, 2, d, d, (n - 32).min(31)); self.x3i(PBLENDW, d, d, 3, 0xcc); }
                else { self.xsh(4, 2, 3, a, n); self.xsh(2, 3, d, a, n); self.x3i(PBLENDW, d, d, 3, 0xcc); }
            }
            (_, true) => self.xsh(4, s, d, a, n.min(bits - 1)),
            _ => if n >= bits { self.vzero(d) } else { self.xsh(2, s, d, a, n) },
        }
    }

    fn vreg(&mut self) {
        let i = self.i;
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let (q, u, sz) = (i >> 30 & 1 != 0, i >> 29 & 1, i >> 22 & 3);
        let s = sz as usize;
        if i >> 21 & 1 != 0 {
            if i >> 10 & 1 != 0 { return self.same(); }
            if i >> 11 & 1 == 0 { return self.longs(); }
            return match i >> 17 & 15 { 0 => self.misc(), 8 => self.across(), 4 if q && u == 0 && sz == 0 => self.aes(), _ => self.call_slow() };
        }
        if i >> 15 & 1 != 0 { return self.call_slow(); }
        if u == 1 && i >> 10 & 1 == 0 && sz == 0 {
            // EXT
            let k = (i >> 11 & 15) as u8;
            if q { let (a, b) = (self.vm(n), self.vs(m, 1)); self.x3i(PALIGNR, 0, b, a, k); return self.vput(d, 0, 0); }
            if k > 7 { return self.call_slow(); }
            if self.a.avx {
                // several of the same two most often follow each other
                let h = Held::Both(n, m);
                if self.holds(h) != Some(1) { let (a, b) = (self.vs(n, 0), self.vm(m)); self.x3(PUNPCKLQDQ, 1, a, b); self.hold(1, h); }
                let from = self.a.lit([k as u64 * 0x0101_0101_0101_0101 + 0x0706_0504_0302_0100, 0x8080_8080_8080_8080]);
                self.x3(PSHUFB, 0, 1, from);
                return self.vput(d, 0, 1);
            }
            let (a, b) = (self.vs(n, 0), self.vm(m));
            self.x3(PUNPCKLQDQ, 0, a, b);
            self.xsh(3, 3, 0, 0, k);
            return self.vfin(d, 0, false);
        }
        match i >> 10 & 3 {
            1 | 3 if sz == 0 => self.copy(),
            0 if sz == 0 && u == 0 => {
                let len = (i >> 13 & 3) as usize + 1;
                let keep = i >> 12 & 1 != 0;
                if keep && !self.a.avx { return self.call_slow(); }
                let extra = self.spare();
                // numbers beyond the table become ones that this machine turns into zeros
                let k = self.k(C::B70);
                if self.a.avx {
                    // all tables with the lower half of each number, and of what comes out the one that the next two bits say
                    let (b, add) = (self.vm(m), self.k([C::B70, C::B60, C::B50, C::B40][len - 1]));
                    self.movv(1, add);
                    self.x3((P66, 1, 0xdc), 1, 1, b);
                    let look = |g: &mut Self, j: usize, x: u8| { let a = g.vs((n + j) & 31, x); g.x3(PSHUFB, x, a, 1); };
                    match len {
                        1 => look(self, 0, 2),
                        2 => { look(self, 0, 2); look(self, 1, 3); self.xsh(6, 1, 0, 1, 3); self.blendv(2, 2, 3, 0); }
                        3 => { look(self, 1, 2); look(self, 2, 3); self.xsh(6, 1, 0, 1, 3); self.blendv(2, 2, 3, 0); look(self, 0, 3); self.xsh(6, 1, 0, 1, 2); self.blendv(2, 3, 2, 0); }
                        _ => {
                            let lent = if extra.is_none() { Some(self.lend(&[n, (n + 1) & 31, (n + 2) & 31, (n + 3) & 31, m, d])) } else { None };
                            let x = extra.or(lent).unwrap();
                            look(self, 0, 2); look(self, 1, 3); self.xsh(6, 1, 0, 1, 3); self.blendv(2, 2, 3, 0);
                            look(self, 2, 3); look(self, 3, x); self.blendv(3, 3, x, 0);
                            if let Some(h) = lent { self.give_back(h); }
                            self.xsh(6, 1, 0, 1, 2); self.blendv(2, 2, 3, 0);
                        }
                    }
                    if keep { let o = self.vs(d, 0); self.blendv(2, 2, o, 1); }
                    return self.vfin(d, 2, q);
                }
                if len == 1 { let b = self.vm(m); self.movv(1, k); self.x3((P66, 1, 0xdc), 1, 1, b); let a = self.vs(n, 0); let x = if self.a.avx { self.vd(d, 0) } else { 0 }; self.x3(PSHUFB, x, a, 1); return self.vfin(d, x, q); }
                let ten = self.k(C::B10);
                let b = self.vm(m);
                self.movv(1, b);
                self.vzero(2);
                for j in 0..len {
                    self.movv(3, 1);
                    self.x3((P66, 1, 0xdc), 3, 3, k);
                    let t = (n + j) & 31;
                    let a = self.vs(t, 0);
                    if self.a.avx { self.x3(PSHUFB, 0, a, 3); } else { self.movv(0, a); self.a.sse(P66, 2, 0, false, 0, 3, 0); }
                    self.x3(POR, 2, 2, 0);
                    if j + 1 < len { self.x3(PSUB[0], 1, 1, ten); }
                }
                self.vfin(d, 2, q);
            }
            2 if u == 0 => {
                let odd = i >> 14 & 1 != 0;
                if !q && sz == 3 { return self.call_slow(); }
                let (a, b) = (self.vs(n, 0), self.vs(m, 1));
                match i >> 12 & 3 {
                    3 => if q { self.x3(if odd { UNPH[s] } else { UNPL[s] }, 2, a, b); self.vput(d, 2, 0); } else { self.x3(UNPL[s], 2, a, b); if odd { self.xsh(3, 3, 2, 2, 8); } self.vfin(d, 2, false); },
                    1 => {
                        if q { if s < 2 { self.movv(1, b); self.uzp(s, odd, 2, a, 1); } else { self.uzp(s, odd, 2, a, b); } return self.vput(d, 2, 0); }
                        self.x3(PUNPCKLQDQ, 2, a, b);
                        self.movv(1, 2);
                        self.uzp(s, odd, 0, 2, 1);
                        self.vfin(d, 0, false);
                    }
                    2 => {
                        match s {
                            3 => self.x3(if odd { PUNPCKHQDQ } else { PUNPCKLQDQ }, 2, a, b),
                            0 => { let k = self.k(C::L16); if odd { self.xsh(2, 1, 2, a, 8); self.movv(1, b); self.xsh(2, 1, 1, 1, 8); self.xsh(6, 1, 1, 1, 8); } else { self.x3(PAND, 2, a, k); self.xsh(6, 1, 1, b, 8); } self.x3(POR, 2, 2, 1); }
                            _ => { let (l, k) = (s as u32 + 1, 8u8 << s); let mask = if s == 1 { 0xaa } else { 0xcc }; if odd { self.xsh(2, l, 2, a, k); self.x3i(PBLENDW, 2, 2, b, mask); } else { self.xsh(6, l, 1, b, k); self.x3i(PBLENDW, 2, a, 1, mask); } }
                        }
                        self.vfin(d, 2, q);
                    }
                    _ => self.call_slow(),
                }
            }
            _ => self.call_slow(),
        }
    }
    fn copy(&mut self) {
        let i = self.i;
        let (d, n) = (rd(i), rn(i));
        let (q, u) = (i >> 30 & 1 != 0, i >> 29 & 1);
        let s = (i >> 16 & 31).trailing_zeros();
        if s > 3 { return self.call_slow(); }
        let k = (i >> 16 & 31) >> (s + 1);
        let from = (i >> 11 & 15) >> s;
        let get = |g: &mut Self, r: u8, k: u32, sx: Option<bool>| match (g.vm(n), sx) {
            (Rm::M(m), None) => { let m = Mem { d: m.d + (k << s) as i32, ..m }; if s == 3 { g.a.mov(true, r, m) } else { g.a.movzx(s as u8, r, m) } }
            (Rm::M(m), Some(w)) => g.a.movsx(s as u8, w, r, Mem { d: m.d + (k << s) as i32, ..m }),
            (Rm::R(x), sx) => { g.pextr(s, r, x, k as u8); if let Some(w) = sx { g.a.movsx(s as u8, w, r, r); } }
            _ => {}
        };
        if u == 1 {
            let x = self.vs(d, 0);
            if s == 2 { let v = self.vs(n, 1); self.x3i(INSERTPS, x, x, v, (from << 6 | k << 4) as u8); }
            else { get(self, RAX, from, None); self.pinsr(s, x, RAX, k as u8); }
            return self.vput(d, x, 0);
        }
        match i >> 11 & 15 {
            0 => { if s == 3 && !q { return self.call_slow(); } let x = self.vd(d, 0); self.lane(s, x, n, k); self.vfin(d, x, q); }
            1 => {
                if s == 3 && !q { return self.call_slow(); }
                let x = self.vd(d, 0);
                if n == 31 { self.vzero(x); return self.vput(d, x, if q { 0 } else { 1 }); }
                let r = self.src(n, RAX);
                if !q && self.a.avx {
                    // (nothing is above that)
                    if s == 2 { self.vfromg(false, x, r); self.x2i(PSHUFD, x, x, 0x50); }
                    else if s == 1 { self.a.movzx(1, RAX, r); self.vfromg(false, x, RAX); self.x2i((PF2, 1, 0x70), x, x, 0); }
                    else { self.vfromg(false, x, r); let k = self.a.lit([0, 0x8080_8080_8080_8080]); self.x3(PSHUFB, x, x, k); }
                    return self.vput(d, x, 1);
                }
                self.vfromg(s == 3, x, r);
                self.spread(s, x, x);
                self.vfin(d, x, q);
            }
            3 => { let r = self.src(n, RAX); let x = self.vs(d, 0); self.pinsr(s, x, r, k as u8); self.vput(d, x, 0); }
            5 => { if s == 3 || s == 2 && !q { return self.call_slow(); } let h = self.dst(d, RAX); get(self, h, k, Some(q)); self.put(d, h); }
            7 => { if (s == 3) != q { return self.call_slow(); } let h = self.dst(d, RAX); get(self, h, k, None); self.put(d, h); }
            _ => self.call_slow(),
        }
    }
    fn aes(&mut self) {
        let i = self.i;
        let (d, n) = (rd(i), rn(i));
        let o = match i >> 12 & 31 { 4 => 0xdd, 5 => 0xdf, 6 => 0xdc, 7 => 0xdb, _ => return self.call_slow() };
        if !super::has_aes() { return self.call_slow(); }
        let v = self.vm(n);
        match o {
            0xdb => { let x = self.vd(d, 0); self.x2((P66, 2, 0xdb), x, v); self.vput(d, x, 0); }
            0xdc => { let x = self.vd(d, 0); self.movv(0, v); self.vzero(1); self.x3((P66, 2, 0xdf), 0, 0, 1); self.x3((P66, 2, 0xdc), x, 0, 1); self.vput(d, x, 0); }
            _ => {
                let a = self.vs(d, 0);
                self.x3(PXOR, 0, a, v);
                self.vzero(1);
                // most often the mixing of columns follows, which this machine does at the same time
                let next = if o == 0xdd { 0x4e28_6800 } else { 0x4e28_7800 } | (d as u32) << 5 | d as u32;
                if self.peek() == Some(next) { self.skip_one(); let r = if o == 0xdd { (P66, 2, 0xdc) } else { (P66, 2, 0xde) }; self.x3(r, 0, 0, 1); } else { self.x3((P66, 2, o), 0, 0, 1); }
                self.vput(d, 0, 0);
            }
        }
    }
    /// Two registers, lane by lane
    fn same(&mut self) {
        let i = self.i;
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let (q, u, sz, op) = (i >> 30 & 1 != 0, i >> 29 & 1, i >> 22 & 3, i >> 11 & 31);
        let s = sz as usize;
        let us = u as usize;
        if op == 3 {
            // logic
            let (a, b) = (self.vs(n, 0), self.vm(m));
            let x = 2;
            match (u, sz) {
                (0, 0) => self.x3(PAND, x, a, b), (0, 2) => { if n == m { self.movv(x, a) } else { self.x3(POR, x, a, b) } } (1, 0) => { if n == m { self.vzero(x) } else { self.x3(PXOR, x, a, b) } }
                (0, 1) => { let y = self.vs(m, 1); self.x3(PANDN, x, y, Rm::R(a)); }
                (0, _) => { let y = self.vs(m, 1); self.vnot(x, y); self.x3(POR, x, x, a); }
                // a if c, else b, all by way of differences
                (_, k) => { let y = self.vs(m, 1); let o = self.vs(d, 2); match k { 1 => { self.x3(PXOR, 3, a, y); if self.a.avx { self.x3(PAND, 3, 3, o); self.x3(PXOR, x, 3, y); } else { self.a.sse(P66, 1, 0xdb, false, 3, o, 0); self.a.sse(P66, 1, 0xef, false, 3, y, 0); self.movv(x, 3); } }
                    _ => { self.x3(PXOR, 3, a, o); if self.a.avx { self.x3(if k == 2 { PAND } else { PANDN }, 3, if k == 2 { 3 } else { y }, if k == 2 { y } else { 3 }); self.x3(PXOR, x, 3, o); } else { if k == 2 { self.a.sse(P66, 1, 0xdb, false, 3, y, 0); } else { self.movv(0, y); self.a.sse(P66, 1, 0xdf, false, 0, 3, 0); self.movv(3, 0); } self.a.sse(P66, 1, 0xef, false, 3, o, 0); self.movv(x, 3); } } } }
            }
            let z = !q && self.vz(n) != 0 && match (u, sz) { (0, 0 | 1) => true, (0, 2) | (1, 0) => self.vz(m) != 0, (0, _) => false, _ => self.vz(m) != 0 && self.vz(d) != 0 };
            return self.vfinz(d, x, q, z);
        }
        if op >= 0x18 { return self.fsame(); }
        if !q && sz == 3 { return self.call_slow(); }
        let (a, b) = (self.vs(n, 0), self.vs(m, 1));
        let x = 2;
        match op {
            0x10 => self.x3(if u == 0 { PADD[s] } else { PSUB[s] }, x, a, b),
            1 if s < 2 => self.x3(PADDS[us][s], x, a, b),
            5 if s < 2 => self.x3(PSUBS[us][s], x, a, b),
            1 | 5 if s == 2 && self.a.avx => {
                if u == 1 {
                    // as much of a as there is room for beside b; or a, but not less than b
                    if op == 1 { self.vnot(x, b); self.x3(PMIN[1][2], x, x, a); self.x3(PADD[2], x, x, b); } else { self.x3(PMAX[1][2], x, a, b); self.x3(PSUB[2], x, x, b); }
                } else {
                    // the sign is wrong if it is neither that of a nor that of b (of minus b): then it is the biggest number with the sign of a
                    self.x3(if op == 1 { PADD[2] } else { PSUB[2] }, x, a, b);
                    self.x3(PXOR, 3, a, b);
                    let y = 1;
                    self.x3(PXOR, y, a, x);
                    self.x3(if op == 1 { PANDN } else { PAND }, y, 3, y);
                    self.xsh(4, 2, 3, a, 31);
                    let k = self.k(C::A32);
                    self.x3(PXOR, 3, 3, k);
                    self.a.vex(P66, 3, 0x4a, false, x, x, Rm::R(3), 1);
                    self.a.u8(y << 4);
                }
            }
            6 | 7 | 0x11 => { self.compare(op, u, s, d, n, m); if !q { self.half(d); } return; }
            0xc if s < 3 => self.x3(PMAX[us][s], x, a, b),
            0xd if s < 3 => self.x3(PMIN[us][s], x, a, b),
            0xe if s < 3 => self.diff(s, us, x, a, b),
            0xf if s < 3 => { self.diff(s, us, x, a, b); let v = self.vm(d); self.x3(PADD[s], x, x, v); }
            0x12 | 0x13 if s < 3 && !(op == 0x13 && u == 1) => {
                self.mullo(sz, x, a, b);
                if op == 0x12 { let v = self.vs(d, 0); if u == 0 { self.x3(PADD[s], x, x, v); } else if self.a.avx { self.x3(PSUB[s], x, v, x); } else { self.movv(3, v); self.a.sse(P66, 1, PSUB[s].2, false, 3, x, 0); self.movv(x, 3); } }
            }
            // halves of sums and of differences: rounded up by this machine for bytes and pairs of them, without a sign
            0 | 2 | 4 if s < 3 => {
                let (mut a, mut b) = (a, b);
                let bias = if u == 0 && (s == 0 || op != 0) && s < 2 { Some(self.k(if s == 0 { C::S8 } else { C::S16 })) } else { None };
                if let Some(k) = bias { self.x3(PXOR, 0, a, k); self.x3(PXOR, 1, b, k); (a, b) = (0, 1); }
                if op != 0 && s < 2 { self.x3(PAVG[s], x, a, b); }
                else {
                    self.x3(PXOR, 3, a, b);
                    if op == 0 { self.x3(PAND, x, a, b); } else { self.x3(POR, x, a, b); }
                    if s == 0 { self.xsh(2, 1, 3, 3, 1); let k = Rm::P(self.s.pool + (SHR8 + 1) as u64 * 16); self.x3(PAND, 3, 3, k); } else { self.xsh(if u == 0 { 4 } else { 2 }, sz, 3, 3, 1); }
                    self.x3(if op == 0 { PADD[s] } else { PSUB[s] }, x, x, 3);
                }
                // (a - b) / 2 is a less half of the sum, rounded up
                if op == 4 { if !self.a.avx { self.movv(3, a); self.a.sse(P66, 1, PSUB[s].2, false, 3, x, 0); self.movv(x, 3); } else { self.x3(PSUB[s], x, a, x); } }
                else if let Some(k) = bias { self.x3(PXOR, x, x, k); }
            }
            8 | 10 if s < 3 && self.a.avx => self.shvar(s, u == 0, op == 10, x, a, b, q),
            9 | 11 if (s == 1 && !q || s == 2) && self.a.avx => self.shvarsat(s, u == 0, op == 11, x, a, b),
            0x16 if s == 2 && self.a.avx => self.mulh32(u == 1, x, a, b),
            0x14 | 0x15 | 0x17 => {
                // neighbours: the even ones and the odd ones, then as usual
                if op == 0x17 && matches!(s, 1 | 2) {
                    let o = (P66, 2, s as u8);
                    if q { self.x3(o, x, a, b); } else { self.x3(PUNPCKLQDQ, x, a, b); self.x3(o, x, x, x); }
                    return self.vfin(d, x, q);
                }
                if !q { self.x3(PUNPCKLQDQ, 0, a, b); self.movv(1, 0); } else { self.movv(0, a); self.movv(1, b); }
                if op != 0x17 && s == 3 { return self.call_slow(); }
                self.uzp(s, false, 2, 0, 1);
                if s < 2 { self.uzp_all(s, 0, 1); } else { self.uzp(s, true, 0, 0, 1); }
                self.x3(match op { 0x14 => PMAX[us][s], 0x15 => PMIN[us][s], _ => PADD[s] }, x, 2, 0);
            }
            0x16 if s == 1 => {
                // twice the product, its upper half; only the lowest number times itself does not fit
                if u == 1 { self.x3((P66, 2, 0x0b), x, a, b); } else { self.x3(PMULLW, x, a, b); self.x3(PMULHW, 3, a, b); self.xsh(6, 1, 3, 3, 1); self.xsh(2, 1, x, x, 15); self.x3(POR, x, x, 3); }
                let k = self.k(C::S16);
                self.x3(PEQ[1], 0, x, k);
                self.x3(PXOR, x, x, 0);
            }
            8 if s > 1 && u == 1 && self.a.bmi => {
                // by the number in the lowest byte of each lane, to the left or to the right
                self.xsh(6, sz, 1, b, (8u8 << s) - 8);
                if s == 2 { self.xsh(4, 2, 1, 1, 24); } else { self.shr(3, true, 1, 1, 56); }
                self.vzero(2);
                self.x3(PSUB[s], 2, 2, 1);
                let w = s == 3;
                self.a.vex(P66, 2, 0x47, w, 0, a, Rm::R(1), 0);
                let a = self.vs(n, 1);
                self.a.vex(P66, 2, 0x45, w, 2, a, Rm::R(2), 0);
                self.x3(POR, x, 2, 0);
            }
            _ => return self.call_slow(),
        }
        // empty upper halves stay empty, but not if they are compared
        let z = !q && self.vz(n) != 0 && self.vz(m) != 0 && (!matches!(op, 0xf | 0x12) || self.vz(d) != 0) && (matches!(op, 0 | 1 | 2 | 4 | 5 | 0xc..=0x10 | 0x12 | 0x13 | 0x16) || matches!(op, 8 | 0xa) && s == 2);
        self.vfinz(d, x, q, z);
    }
    /// Lanes of a, shifted to the left by the numbers in the lowest bytes of the lanes of b, or to the right if those are negative; `rnd`: rounded. In xmm2;
    /// b may be xmm1 and a xmm0. For newer processors
    fn shvar(&mut self, s: usize, signed: bool, rnd: bool, x: u8, a: u8, b: u8, q: bool) {
        let sg = !signed as usize;
        match s {
            0 => {
                // the result is the upper byte of a product with a power of two; what is out of reach becomes a product with zero
                let (t, e, f) = (self.k(C::POWL), self.k(C::POWH), self.k(C::B8));
                let mut b = b;
                if signed && !rnd { let k = self.k(C::BM8); self.x3(PMAX[0][0], 1, b, k); b = 1; }
                self.x3(PADD[0], 1, b, f);
                let k = self.k(C::B70);
                self.x3(PADDS[1][0], 1, 1, k);
                self.movv(x, t);
                self.x3(PSHUFB, x, x, 1);
                self.movv(3, e);
                self.x3(PSHUFB, 3, 3, 1);
                self.x3(UNPL[0], 1, x, 3);
                self.x3(UNPH[0], 3, x, 3);
                let k = self.k(C::R8);
                let half = |g: &mut Self, x: u8, from: u8, by: u8| { g.x2(PMOVX[sg][0], x, from); g.x3(PMULLW, x, x, by); if rnd { g.x3(PADD[1], x, x, k); } g.xsh(2, 1, x, x, 8); };
                half(self, x, a, 1);
                if q { self.x2i(PSHUFD, 1, a, 0xee); half(self, 1, 1, 3); self.x3(PACKUSWB, x, x, 1); } else { self.x3(PACKUSWB, x, x, x); }
            }
            1 => {
                // in lanes twice as wide by 16 more, and then the upper half
                self.xsh(6, 1, 1, b, 8);
                self.xsh(4, 1, 1, 1, 8);
                if signed && !rnd { let k = self.k(C::HM16); self.x3(PMAX[0][1], 1, 1, k); }
                let k = self.k(C::H16);
                self.x3(PADD[1], 1, 1, k);
                let k = self.k(C::R16);
                let half = |g: &mut Self, x: u8, from: u8, t: u8| { g.x2(PMOVX[sg][1], x, from); g.x2(PMOVX[0][1], t, 1); g.x3((P66, 2, 0x47), x, x, t); if rnd { g.x3(PADD[2], x, x, k); } g.xsh(2, 2, x, x, 16); };
                half(self, x, a, 3);
                if q { self.x2i(PSHUFD, 0, a, 0xee); self.x2i(PSHUFD, 1, 1, 0xee); half(self, 0, 0, 1); self.x3(PACKUSDW, x, x, 0); } else { self.x3(PACKUSDW, x, x, x); }
            }
            _ => {
                self.xsh(6, 2, 1, b, 24);
                self.xsh(4, 2, 1, 1, 24);
                self.shvar32(signed, rnd, x, a);
            }
        }
    }
    /// Lanes of 32 bits: the numbers are in xmm1 already, with all of their bits
    fn shvar32(&mut self, signed: bool, rnd: bool, x: u8, a: u8) {
        // to the right by what is below zero, then to the left by what is above
        self.vzero(3);
        self.x3(PSUB[2], x, 3, 1);
        self.x3(PMAX[0][2], x, x, 3);
        if signed && rnd { let k = self.k(C::W32); self.x3(PMIN[0][2], x, x, k); }
        self.x3(PMAX[0][2], 1, 1, 3);
        self.x3((P66, 2, if signed { 0x46 } else { 0x45 }), 3, a, x);
        // the bit that was shifted out last
        if rnd { let (k, o) = (self.k(C::ONES), self.k(C::O32)); self.x3(PADD[2], x, x, k); self.x3((P66, 2, 0x45), x, a, x); self.x3(PAND, x, x, o); self.x3(PADD[2], 3, 3, x); }
        self.x3((P66, 2, 0x47), x, 3, 1);
    }
    /// The same as far as it fits
    fn shvarsat(&mut self, s: usize, signed: bool, rnd: bool, x: u8, a: u8, b: u8) {
        if s == 2 {
            self.xsh(6, 2, 1, b, 24);
            self.xsh(4, 2, 1, 1, 24);
            self.shvar32(signed, rnd, x, a);
            // is it still the same when it is shifted back? xmm3 is what was shifted to the left, xmm1 how far
            self.x3((P66, 2, if signed { 0x46 } else { 0x45 }), 0, x, 1);
            self.x3(PEQ[2], 0, 0, 3);
            if signed { self.xsh(4, 2, 1, 3, 31); let k = self.k(C::A32); self.x3(PXOR, 1, 1, k); self.blendv(x, 1, x, 0); } else { self.vnot(0, 0); self.x3(POR, x, x, 0); }
            return;
        }
        // in lanes twice as wide, where 16 places to the left are enough to see that it does not fit
        let k = self.k(C::W16);
        self.x2(PMOVX[0][1], 1, b);
        self.xsh(6, 2, 1, 1, 24);
        self.xsh(4, 2, 1, 1, 24);
        self.x3(PMIN[0][2], 1, 1, k);
        self.x2(PMOVX[!signed as usize][1], 0, a);
        self.shvar32(signed, rnd, x, 0);
        if signed { self.x3(PACKSSDW, x, x, x); } else { let k = self.k(C::M65535); self.x3(PMIN[1][2], x, x, k); self.x3(PACKUSDW, x, x, x); }
    }
    /// Twice the products of lanes of 32 bits, their upper halves, perhaps rounded
    fn mulh32(&mut self, rnd: bool, x: u8, a: u8, b: u8) {
        // every second product with all of its 64 bits, twice
        self.x3((P66, 2, 0x28), x, a, b);
        self.xsh(2, 3, 0, a, 32);
        self.xsh(2, 3, 1, b, 32);
        self.x3((P66, 2, 0x28), 0, 0, 1);
        if rnd { let k = self.k(C::Q30); self.x3(PADD[3], x, x, k); self.x3(PADD[3], 0, 0, k); }
        self.x3(PADD[3], x, x, x);
        self.x3(PADD[3], 0, 0, 0);
        self.xsh(2, 3, x, x, 32);
        self.x3i(PBLENDW, x, x, 0, 0xcc);
        let k = self.k(C::S32);
        self.x3(PEQ[2], 0, x, k);
        self.x3(PXOR, x, x, 0);
    }
    /// The odd lanes of a and b, bytes or pairs of them, to a
    fn uzp_all(&mut self, s: usize, a: u8, b: u8) { self.xsh(2, s as u32 + 1, a, a, 8 << s); self.xsh(2, s as u32 + 1, b, b, 8 << s); self.x3(if s == 0 { PACKUSWB } else { PACKUSDW }, a, a, b); }
    /// Numbers with a point, lane by lane
    fn fsame(&mut self) {
        let i = self.i;
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let (q, u, sz, op) = (i >> 30 & 1 != 0, i >> 29 & 1, i >> 22 & 3, i >> 11 & 31);
        let (alt, dbl) = (sz >> 1, sz & 1 != 0);
        if dbl && !q { return self.call_slow(); }
        let pre = if dbl { P66 } else { N };
        if op == 0x1f && u == 0 { return if self.fma { self.step(true, dbl, alt != 0, d, n, m, q) } else { self.call_slow() }; }
        // in the short form the upper halves take part, too: they are empty, and what comes out of them must not disturb
        match (op, u, alt) {
            (0x1a, 0, _) | (0x1b, 1, 0) | (0x1f, 1, 0) | (0x1a, 1, 1) => {
                let (mut a, mut b) = (self.vs(n, 0), self.vm(m));
                if !q { if self.vz(n) == 0 { self.x2(MOVQ, 0, a); a = 0; } if self.vz(m) == 0 { self.x2(MOVQ, 1, b); b = Rm::R(1); } }
                // nothing divided by one is nothing
                if !q && op == 0x1f { let k = self.a.lit([0, 0x3f80_0000_3f80_0000]); self.x2(MOVQ, 1, b); self.x3(POR, 1, 1, k); b = Rm::R(1); }
                self.fop(true, dbl, match op { 0x1a => if alt == 0 { 0x58 } else { 0x5c }, 0x1b => 0x59, _ => 0x5e }, 2, a, b);
                if (op, u) == (0x1a, 1) { let k = self.k(if dbl { C::A64 } else { C::A32 }); self.x3(PAND, 2, 2, k); }
            }
            (0x19, 0, _) if self.fma => {
                let (mut a, mut b) = (self.vs(n, 1), self.vm(m));
                let v = self.vm(d);
                if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); if self.vz(n) == 0 { self.x2(MOVQ, 1, a); a = 1; } if self.vz(m) == 0 { self.x2(MOVQ, 2, b); b = Rm::R(2); } }
                self.clob();
                self.trap();
                self.a.vex(P66, 2, if alt == 0 { 0xb8 } else { 0xbc }, dbl, 0, a, b, 0);
                self.check(true, dbl, 0);
                self.movv(2, 0);
            }
            (0x1a, 1, 0) => {
                let (a, b) = (self.vs(n, 0), self.vs(m, 1));
                if q { self.x3i((pre, 1, 0xc6), 2, a, b, if dbl { 0 } else { 0x88 }); if dbl { self.x3(PUNPCKHQDQ, 0, a, b); } else { self.x3i(SHUFPS, 0, a, b, 0xdd); } }
                else { self.x3((N, 1, 0x14), 2, a, b); self.x2i(PSHUFD, 0, 2, 0xee); self.x2(MOVQ, 2, 2); }
                self.fop(true, dbl, 0x58, 2, 2, Rm::R(0));
            }
            (0x1c | 0x1d, _, _) => {
                if op == 0x1d && u == 0 || op == 0x1c && u == 0 && alt == 1 { return self.call_slow(); }
                let (mut a, mut b) = (self.vs(n, 0), self.vs(m, 1));
                if op == 0x1d { let k = self.k(if dbl { C::A64 } else { C::A32 }); self.x3(PAND, 0, a, k); a = 0; self.x3(PAND, 1, b, k); b = 1; }
                if u == 0 { self.trap(); self.x3i((pre, 1, 0xc2), 2, a, b, 0); }
                else { let k = if alt == 0 { 2 } else { 1 }; self.trap(); self.x3i((pre, 1, 0xc2), 2, b, a, if self.a.avx { k | 0x10 } else { k }); }
            }
            (0x18 | 0x1e, 0, _) => { if !q { let (a, b) = (self.vm(n), self.vm(m)); self.x2(MOVQ, 0, a); self.x2(MOVQ, 1, b); } return self.fminmax(true, dbl, alt == 1, !q, d, n, m, q) }
            _ => return self.call_slow(),
        }
        self.vfin(d, 2, q);
    }
    /// Results or operands twice as wide
    fn longs(&mut self) {
        let i = self.i;
        let (d, n, m) = (rd(i), rn(i), rm(i));
        let (hi, u, sz, op) = (i >> 30 & 1 != 0, i >> 29 & 1, i >> 22 & 3, i >> 12 & 15);
        let s = sz as usize;
        let sg = u == 0;
        if op == 14 {
            if sz != 3 || u != 0 || !super::has_aes() { return self.call_slow(); }
            let (a, b) = (self.vs(n, 0), self.vm(m));
            self.x3i((P66, 3, 0x44), 0, a, b, if hi { 0x11 } else { 0 });
            return self.vput(d, 0, 0);
        }
        if sz == 3 { return self.call_slow(); }
        match op {
            0..=3 => {
                self.widen(1, m, sz, sg, hi);
                let a = if op & 1 == 0 { self.widen(0, n, sz, sg, hi); 0 } else { self.vs(n, 0) };
                let x = self.vd(d, 0);
                self.x3(if op < 2 { PADD[s + 1] } else { PSUB[s + 1] }, x, a, 1);
                return self.vput(d, x, 0);
            }
            4 | 6 => {
                let (a, b) = (self.vs(n, 0), self.vm(m));
                self.x3(if op == 4 { PADD[s + 1] } else { PSUB[s + 1] }, 0, a, b);
                let half = 8u8 << s;
                if u == 1 { self.a.movi(RAX, 1 << (half - 1)); self.vfromg(true, 1, RAX); self.spread(sz + 1, 1, 1); self.x3(PADD[s + 1], 0, 0, 1); }
                match s { 0 => { self.xsh(2, 1, 0, 0, 8); self.x3(PACKUSWB, 0, 0, 0); } 1 => { self.xsh(2, 2, 0, 0, 16); self.x3(PACKUSDW, 0, 0, 0); } _ => self.x2i(PSHUFD, 0, 0, 0x0d) }
                return self.putn(d, 0, hi);
            }
            5 | 7 => {
                let (a, b) = (self.vs(n, 0), self.vs(m, 1));
                self.diff(s, u as usize, 2, a, b);
                if hi { self.x2i(PSHUFD, 2, 2, 0xee); }
                self.x2(PMOVX[1][s], 0, 2);
                if op == 5 { let v = self.vm(d); self.x3(PADD[s + 1], 0, 0, v); }
            }
            8 | 10 | 12 if s == 1 && self.a.avx => return self.product(Product::of(i).unwrap()),
            8 | 10 | 12 => {
                if s == 0 { self.widen(0, n, 0, sg, hi); self.widen(1, m, 0, sg, hi); self.x3(PMULLW, 0, 0, 1); } else { let v = self.vm(m); self.mulwide(sz, sg, hi, 0, n, v, 2); }
                if op == 8 { let v = self.vm(d); self.x3(PADD[s + 1], 0, 0, v); }
                if op == 10 { let v = self.vs(d, 1); self.x3(PSUB[s + 1], 1, v, 0); self.movv(0, 1); }
            }
            _ => return self.call_slow(),
        }
        self.vput(d, 0, 0);
    }
    /// Four numbers in a (not xmm0 or xmm2) as whole numbers, in xmm0, first rounded this way if that is not just cut off
    fn numbers(&mut self, a: u8, how: Option<u8>) {
        // what is no number becomes 0, what is too big the biggest one
        let (hi, lo, max) = (self.k(C::F31L), self.k(C::FM31), self.k(C::F31));
        let mut a = a;
        if let Some(k) = how { self.trap(); self.x2i((P66, 3, 8), 1, a, k); a = 1; }
        self.trap();
        self.x3i((N, 1, 0xc2), 2, a, a, 3);
        self.vnot(2, 2);
        self.x3(PAND, 2, 2, a);
        self.x3((N, 1, 0x5d), 0, 2, hi);
        self.x3((N, 1, 0x5f), 0, 0, lo);
        self.x2((PF3, 1, 0x5b), 0, 0);
        self.movv(1, max);
        self.x3i((N, 1, 0xc2), 2, 1, 2, 2);
        self.xsh(2, 2, 2, 2, 1);
        self.x3(POR, 0, 0, 2);
    }
    /// Both lanes of 64 bits as numbers, in xmm0: the upper and the lower half each as a part of a big number, whose sum is the only thing that is rounded
    fn wide2num(&mut self, signed: bool, n: usize) {
        let a = self.vs(n, 0);
        let (lo, up, less) = (self.a.lit([0x4330_0000_0000_0000; 2]), self.a.lit([if signed { 0x4530_0000_8000_0000 } else { 0x4530_0000_0000_0000 }; 2]), self.a.lit([if signed { 0x4530_0000_8010_0000 } else { 0x4530_0000_0010_0000 }; 2]));
        self.x3i(PBLENDW, 1, a, lo, 0xcc);
        self.xsh(2, 3, 0, a, 32);
        self.x3(PXOR, 0, 0, up);
        self.x3((P66, 1, 0x5c), 0, 0, less);
        self.x3((P66, 1, 0x58), 0, 0, 1);
    }
    /// One operand
    fn misc(&mut self) {
        let i = self.i;
        let (d, n) = (rd(i), rn(i));
        let (q, u, sz, op) = (i >> 30 & 1 != 0, i >> 29 & 1, i >> 22 & 3, i >> 12 & 31);
        let s = sz as usize;
        let dbl = sz & 1 != 0;
        if !q && sz == 3 && !(op == 0x12 || op == 0x14) { return self.call_slow(); }
        let v = self.vm(n);
        match (op, u) {
            (0, 0) => match s { 2 => self.x2i(PSHUFD, 0, v, 0xb1), 0 | 1 => { let k = self.k(if s == 0 { C::REV64 } else { C::REV64H }); let a = self.vs(n, 0); self.x3(PSHUFB, 0, a, k); } _ => return self.call_slow() },
            (0, _) if s < 2 => { let k = self.k(if s == 0 { C::REV32 } else { C::REV32H }); let a = self.vs(n, 0); self.x3(PSHUFB, 0, a, k); }
            (1, 0) if s == 0 => { let k = self.k(C::REV16); let a = self.vs(n, 0); self.x3(PSHUFB, 0, a, k); }
            (2 | 6, _) => {
                match (s, u) {
                    (0, 1) => { let k = self.k(C::O8); let a = self.vs(n, 0); self.x3(PMADDUBSW, 0, a, k); }
                    (0, _) => { let k = self.k(C::O8); self.movv(1, k); self.x3(PMADDUBSW, 0, 1, v); }
                    (1, 0) => { let k = self.k(C::O16); let a = self.vs(n, 0); self.x3(PMADDWD, 0, a, k); }
                    (2, _) if u == 0 => {
                        // (a product with one is the number itself, with its sign)
                        let k = self.k(C::O32);
                        let a = self.vs(n, 1);
                        self.xsh(2, 3, 2, a, 32);
                        self.x3((P66, 2, 0x28), 0, a, k);
                        self.x3((P66, 2, 0x28), 2, 2, k);
                        self.x3(PADD[3], 0, 0, 2);
                    }
                    (1 | 2, 1) => { let a = self.vs(n, 1); let k = self.k(if s == 1 { C::L32 } else { C::L64 }); self.xsh(2, sz + 1, 2, a, 8 << s); self.x3(PAND, 0, a, k); self.x3(PADD[s + 1], 0, 0, 2); }
                    _ => return self.call_slow(),
                }
                if op == 6 { let v = self.vm(d); self.x3(PADD[s + 1], 0, 0, v); }
            }
            (5, 0) if s == 0 => {
                // how many bits: a table for each half of a byte
                let (k, t) = (self.k(C::B0F), self.k(C::BITS));
                let a = self.vs(n, 1);
                self.xsh(2, 1, 2, a, 4);
                self.x3(PAND, 0, a, k);
                self.x3(PAND, 2, 2, k);
                self.movv(1, t);
                self.movv(3, 1);
                if self.a.avx { self.x3(PSHUFB, 0, 1, 0); self.x3(PSHUFB, 2, 1, 2); } else { self.a.sse(P66, 2, 0, false, 1, 0, 0); self.a.sse(P66, 2, 0, false, 3, 2, 0); self.movv(0, 1); self.movv(2, 3); }
                self.x3(PADD[0], 0, 0, 2);
            }
            (5, 1) if s == 0 => { let a = self.vs(n, 0); self.vnot(0, a); }
            (5, 1) if s == 1 => {
                // bits of bytes the other way around, by halves
                let (k, t) = (self.k(C::B0F), self.k(C::RBITL));
                let a = self.vs(n, 1);
                self.xsh(2, 1, 2, a, 4);
                self.x3(PAND, 0, a, k);
                self.x3(PAND, 2, 2, k);
                self.movv(1, t);
                self.movv(3, 1);
                if self.a.avx { self.x3(PSHUFB, 0, 1, 0); self.x3(PSHUFB, 2, 1, 2); } else { self.a.sse(P66, 2, 0, false, 1, 0, 0); self.a.sse(P66, 2, 0, false, 3, 2, 0); self.movv(0, 1); self.movv(2, 3); }
                self.xsh(6, 1, 0, 0, 4);
                self.x3(POR, 0, 0, 2);
            }
            (3, _) if s < 2 => {
                // one with a sign and one without: move the one with it to where the other is
                let k = self.k(if s == 0 { C::S8 } else { C::S16 });
                let a = self.vs(d, 1);
                self.x3(PXOR, 0, a, k);
                self.x3(PADDS[(u == 0) as usize][s], 0, 0, v);
                self.x3(PXOR, 0, 0, k);
            }
            (7, _) if s < 2 => { self.vzero(0); self.x3(PSUBS[0][s], 0, 0, v); if u == 0 { self.x3(PMAX[0][s], 0, 0, v); } }
            (7, _) if s == 2 => {
                // only the smallest number does not fit
                if u == 0 { self.x2((P66, 2, 0x1e), 0, v); } else { self.vzero(0); self.x3(PSUB[2], 0, 0, v); }
                let k = self.k(C::S32);
                self.x3(PEQ[2], 1, 0, k);
                self.x3(PXOR, 0, 0, 1);
            }
            (4, _) if s < 3 && self.a.avx => {
                let mut a = self.vs(n, 1);
                // how many follow that are like the first: those that differ from it, without the first
                if u == 0 { self.vzero(0); self.x3(PGT[s], 0, 0, a); self.x3(PXOR, 1, a, 0); a = 1; }
                let (k, t) = (self.k(C::B0F), self.k(C::CLZ));
                self.xsh(2, 1, 2, a, 4);
                self.x3(PAND, 2, 2, k);
                self.x3(PAND, 0, a, k);
                self.movv(3, t);
                self.x3(PSHUFB, 0, 3, 0);
                self.x3(PSHUFB, 3, 3, 2);
                self.vzero(1);
                self.x3(PEQ[0], 2, 2, 1);
                self.x3(PAND, 0, 0, 2);
                self.x3(PADD[0], 0, 0, 3);
                // the lower half counts if there is nothing in the upper one
                for w in 0..s {
                    let (l, all) = (self.k(if w == 0 { C::L16 } else { C::L32 }), self.k(if w == 0 { C::H8 } else { C::W16 }));
                    self.xsh(2, w as u32 + 1, 2, 0, 8 << w);
                    self.x3(PAND, 1, 0, l);
                    self.x3(PEQ[w + 1], 3, 2, all);
                    self.x3(PAND, 1, 1, 3);
                    self.x3(PADD[w + 1], 0, 1, 2);
                }
                if u == 0 { let k = self.k(C::ONES); self.x3(PADD[s], 0, 0, k); }
            }
            (8 | 9, _) | (10, 0) => { self.compare0(op, u, s, d, n); if !q { self.half(d); } return; }
            (11, 0) if s < 3 => self.x2((P66, 2, 0x1c + s as u8), 0, v),
            (11, 1) => { self.vzero(0); self.x3(PSUB[s], 0, 0, v); }
            (0x12, 0) if s < 2 && !q && self.both(i, d, n, true) => return,
            (0x12, 0) if s < 3 => { self.movv(0, v); self.narrow(sz, 0); return self.putn(d, 0, q); }
            // to half the size, as far as it fits
            (0x12, _) | (0x14, _) if s < 2 => {
                if !q && self.both(i, d, n, false) { return; }
                self.movv(0, v);
                if op == 0x14 && u == 1 { let k = self.k(if s == 0 { C::M255 } else { C::M65535 }); self.x3(if s == 0 { (P66, 2, 0x3a) } else { (P66, 2, 0x3b) }, 0, 0, k); }
                self.x3(match (s, op == 0x14 && u == 0) { (0, true) => PACKSSWB, (0, _) => PACKUSWB, (_, true) => PACKSSDW, _ => PACKUSDW }, 0, 0, 0);
                return self.putn(d, 0, q);
            }
            (0x13, 1) if s < 3 => { self.widen(0, n, sz, false, q); self.xsh(6, sz + 1, 0, 0, 8 << s); return self.vput(d, 0, 0); }
            (0x16, 0) if sz == 1 => { if self.careful { return self.call_slow(); } self.trap(); self.x2((P66, 1, 0x5a), 0, v); return self.putn(d, 0, q); }
            (0x17, 0) if sz == 1 => { if self.careful { return self.call_slow(); } if q { self.x2i(PSHUFD, 0, v, 0xee); } else { self.x2(MOVQ, 0, v); } self.trap(); self.x2((N, 1, 0x5a), 0, 0); return self.vput(d, 0, 0); }
            (0x18, 0) | (0x19, _) => {
                if self.careful { return self.call_slow(); }
                let k = match (op, u, sz >> 1) { (0x18, 0, 0) => 8, (0x18, 0, _) => 10, (0x19, 0, 0) => 9, (0x19, 0, _) => 11, _ => 12 };
                if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); }
                self.trap();
                self.x2i((P66, 3, 8 + dbl as u8), 0, 0, k);
            }
            (0x1d, _) if dbl && sz < 2 && !self.careful => self.wide2num(u == 0, n),
            (0x1d, _) if sz < 2 => {
                if dbl || u == 1 && self.careful { return self.call_slow(); }
                if u == 0 { self.x2((N, 1, 0x5b), 0, v); } else {
                    // both halves apart, put into the lower bits of numbers that are big enough; only the last sum is rounded
                    let (l, a, b, c) = (self.k(C::L32), self.k(C::U4B), self.k(C::U53), self.k(C::U53S));
                    let x = self.vs(n, 1);
                    self.xsh(2, 2, 2, x, 16);
                    self.x3(PAND, 0, x, l);
                    self.x3(POR, 0, 0, a);
                    self.x3(POR, 2, 2, b);
                    self.x3((N, 1, 0x5c), 2, 2, c);
                    self.x3((N, 1, 0x58), 0, 2, 0);
                }
            }
            (0x1b, _) if sz == 3 && !self.careful => {
                let x = self.vs(n, 0);
                self.togr(true, u == 0, true, x);
                self.vfromg(true, 1, RAX);
                let v = self.vm(n);
                self.x2i(PSHUFD, 0, v, 0xee);
                self.togr(true, u == 0, true, 0);
                self.pinsr(3, 1, RAX, 1);
                self.movv(0, 1);
            }
            (0x18, 1) if self.a.avx && sz < 2 && !self.careful => { let v = self.vm(n); if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); } self.nearest(true, dbl, 0, 0); }
            (0x1b, 0) if sz == 2 || sz == 0 && self.a.avx => { if self.careful { return self.call_slow(); } let a = self.vs(n, 1); self.numbers(a, if sz == 2 { None } else { Some(9) }); }
            (0x1a, 0) if (sz == 0 || sz == 2) && self.a.avx => { if self.careful { return self.call_slow(); } let a = self.vs(n, 1); self.numbers(a, Some(if sz == 0 { 8 } else { 10 })); }
            (0x1c, 0) if sz == 0 && self.a.avx && !self.careful => { if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); } self.nearest(true, false, 1, 0); self.numbers(1, None); }
            (0x0c | 0x0d | 0x0e, _) if sz >= 2 => {
                if (op, u) == (0x0e, 1) { return self.call_slow(); }
                let pre = if dbl { P66 } else { N };
                let a = self.vs(n, 1);
                self.vzero(0);
                let g = |g: &mut Self, x: u8, y: u8, k: u8| { g.trap(); g.x3i((pre, 1, 0xc2), 2, x, y, if g.a.avx && k != 0 { k | 0x10 } else { k }) };
                match (op, u) { (0x0c, 0) => g(self, 0, a, 1), (0x0c, _) => g(self, 0, a, 2), (0x0d, 0) => g(self, a, 0, 0), (0x0d, _) => g(self, a, 0, 2), _ => g(self, a, 0, 1) }
                self.movv(0, 2);
            }
            (0x0f, _) if sz >= 2 => { let a = self.vs(n, 0); let k = self.k(match (dbl, u) { (false, 0) => C::A32, (true, 0) => C::A64, (false, _) => C::S32, _ => C::S64 }); self.x3(if u == 0 { PAND } else { PXOR }, 0, a, k); }
            (0x1f, 1) if sz >= 2 => { if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); } if self.careful { self.clob(); } self.trap(); self.x2((if dbl { P66 } else { N }, 1, 0x51), 1, 0); if self.careful { self.check(true, dbl, 1); } self.movv(0, 1); }
            _ => return self.call_slow(),
        }
        self.vfin(d, 0, q);
    }
    /// This one makes the lower half of Vd out of Vn, and soon the same follows for the upper half: do both. `cut`: as it is, not as far as it fits
    fn both(&mut self, i: u32, d: usize, n: usize, cut: bool) -> bool {
        let Some(k) = self.partner(d, &|x| if x & !(31 << 5) == i & !(31 << 5) | 1 << 30 { Some(1 << (x >> 5 & 31)) } else { None }) else { return false };
        let n2 = rn(self.word_at(k));
        self.is_done(k);
        let (s, u) = ((i >> 22 & 3) as usize, i >> 29 & 1);
        let (mut a, mut b) = (self.vs(n, 0), self.vm(n2));
        let signed = i >> 12 & 31 == 0x14 && u == 0;
        if cut || i >> 12 & 31 == 0x14 && u == 1 {
            let k = if cut { self.k(if s == 0 { C::L16 } else { C::L32 }) } else { self.k(if s == 0 { C::M255 } else { C::M65535 }) };
            let o = if cut { PAND } else if s == 0 { (P66, 2, 0x3a) } else { (P66, 2, 0x3b) };
            self.x3(o, 0, a, k);
            let y = self.vs(n2, 1);
            self.x3(o, 1, y, k);
            (a, b) = (0, Rm::R(1));
        }
        self.x3(match (s, signed) { (0, true) => PACKSSWB, (0, _) => PACKUSWB, (_, true) => PACKSSDW, _ => PACKUSDW }, 0, a, b);
        self.vput(d, 0, 0);
        true
    }
    /// All lanes become one number.
    fn across(&mut self) {
        let i = self.i;
        let (d, n) = (rd(i), rn(i));
        let (q, u, sz, op) = (i >> 30 & 1 != 0, i >> 29 & 1, i >> 22 & 3, i >> 12 & 31);
        let s = sz as usize;
        if sz == 3 || sz == 2 && !q { return self.call_slow(); }
        let v = self.vm(n);
        match op {
            0x1b if u == 0 => {
                if s == 0 { if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); } self.vzero(1); self.x3(PSADBW, 0, 0, 1); self.x2i(PSHUFD, 1, 0, 0xee); self.x3(PADD[2], 0, 0, 1); }
                else { if q { self.x2i(PSHUFD, 0, v, 0xee); let v = self.vm(n); self.x3(PADD[s], 0, 0, v); } else { self.movv(0, v); } self.x2i(PSHUFD, 1, 0, 0x55); self.x3(PADD[s], 0, 0, 1); if s == 1 { self.xsh(2, 2, 1, 0, 16); self.x3(PADD[1], 0, 0, 1); } }
            }
            3 if u == 0 && s == 0 => {
                let k = self.k(C::S8);
                let a = self.vs(n, 0);
                self.x3(PXOR, 0, a, k);
                if !q { self.x2(MOVQ, 0, 0); }
                self.vzero(1);
                self.x3(PSADBW, 0, 0, 1);
                self.x2i(PSHUFD, 1, 0, 0xee);
                self.x3(PADD[2], 0, 0, 1);
                self.clob();
                self.gfromv(false, RAX, 0);
                self.a.alu_i(SUB, false, RAX, if q { 2048 } else { 1024 });
                self.a.movzx(1, RAX, RAX);
                self.vfromg(false, 0, RAX);
                return self.vput(d, 0, 2);
            }
            3 if s == 1 => {
                if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); }
                if u == 0 { let k = self.k(C::O16); self.x3(PMADDWD, 0, 0, k); } else { let k = self.k(C::L32); self.xsh(2, 2, 1, 0, 16); self.x3(PAND, 0, 0, k); self.x3(PADD[2], 0, 0, 1); }
                self.x2i(PSHUFD, 1, 0, 0xee);
                self.x3(PADD[2], 0, 0, 1);
                self.x2i(PSHUFD, 1, 0, 0x55);
                self.x3(PADD[2], 0, 0, 1);
                self.low(false, 0, Rm::R(0));
                return self.vput(d, 0, 2);
            }
            3 if s == 2 => {
                self.movv(0, v);
                self.xsh(2, 3, 1, 0, 32);
                if u == 1 { let k = self.k(C::L64); self.x3(PAND, 0, 0, k); } else { let k = self.k(C::O32); self.x3((P66, 2, 0x28), 0, 0, k); self.x3((P66, 2, 0x28), 1, 1, k); }
                self.x3(PADD[3], 0, 0, 1);
                self.x2i(PSHUFD, 1, 0, 0xee);
                self.x3(PADD[3], 0, 0, 1);
                return self.vfin(d, 0, false);
            }
            3 if u == 1 && s == 0 => { if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); } self.vzero(1); self.x3(PSADBW, 0, 0, 1); self.x2i(PSHUFD, 1, 0, 0xee); self.x3(PADD[2], 0, 0, 1); self.low(false, 0, Rm::R(0)); return self.vput(d, 0, 2); }
            0x0a | 0x1a => {
                let o = if op == 0x0a { PMAX[u as usize][s] } else { PMIN[u as usize][s] };
                self.movv(0, v);
                if q { self.x2i(PSHUFD, 1, 0, 0xee); self.x3(o, 0, 0, 1); }
                if s < 3 { self.x2i(PSHUFD, 1, 0, 0x55); self.x3(o, 0, 0, 1); }
                if s < 2 { self.xsh(2, 2, 1, 0, 16); self.x3(o, 0, 0, 1); }
                if s < 1 { self.xsh(2, 1, 1, 0, 8); self.x3(o, 0, 0, 1); }
            }
            _ => return self.call_slow(),
        }
        if s == 1 && self.a.avx { self.vzero(1); self.x3i(PBLENDW, 0, 1, 0, 1); return self.vput(d, 0, 2); }
        self.gfromv(false, RAX, 0);
        if s < 2 { self.a.movzx(s as u8, RAX, RAX); }
        self.vfromg(false, 0, RAX);
        self.vput(d, 0, 2);
    }
    /// Shifts by constants, constants, one lane against all
    fn vimm(&mut self) {
        let i = self.i;
        let (d, n) = (rd(i), rn(i));
        let (q, u) = (i >> 30 & 1 != 0, i >> 29 & 1);
        if i >> 10 & 1 == 0 { return self.elem(); }
        let immh = i >> 19 & 15;
        if immh == 0 { return self.modimm(); }
        let sz = 31 - immh.leading_zeros();
        let s = sz as usize;
        let bits = 8u32 << sz;
        let v = i >> 16 & 127;
        let (r, l) = ((2 * bits - v) as u8, v.wrapping_sub(bits) as u8);
        let op = i >> 11 & 31;
        let sg = u == 0;
        if !q && sz == 3 { return self.call_slow(); }
        match op {
            0 | 2 | 4 | 6 => {
                let a = self.vs(n, 1);
                let quick = op & 4 != 0 && self.rshr(sz, sg, 0, a, r);
                if !quick { self.shr(sz, sg, 0, a, r); }
                if op & 4 != 0 && !quick {
                    // half of the last place more: the bit that was shifted out last
                    let a = self.vs(n, 1);
                    if s == 0 { self.sh8(6, 2, a, 8 - r); self.sh8(2, 2, 2, 7); } else { self.xsh(6, sz, 2, a, (bits - r as u32) as u8); self.xsh(2, sz, 2, 2, bits as u8 - 1); }
                    self.x3(PADD[s], 0, 0, 2);
                }
                if op & 2 != 0 { let v = self.vm(d); self.x3(PADD[s], 0, 0, v); }
                let z = !q && self.vz(n) != 0 && (op & 2 == 0 || self.vz(d) != 0);
                self.vfinz(d, 0, q, z);
            }
            10 => {
                let a = self.vs(n, 1);
                if s == 0 { self.sh8(6, 0, a, l); } else { self.xsh(6, sz, 0, a, l); }
                if !sg && l > 0 {
                    // SLI: the lower bits stay
                    let o = self.vs(d, 1);
                    if s == 0 { self.sh8(6, 2, o, 8 - l); self.sh8(2, 2, 2, 8 - l); } else { self.xsh(6, sz, 2, o, (bits - l as u32) as u8); self.xsh(2, sz, 2, 2, (bits - l as u32) as u8); }
                    self.x3(POR, 0, 0, 2);
                }
                let z = !q && self.vz(n) != 0 && (sg || self.vz(d) != 0);
                self.vfinz(d, 0, q, z);
            }
            8 if !sg => {
                // SRI: the upper bits stay
                if r as u32 == bits { return self.call_slow(); }
                let a = self.vs(n, 1);
                self.shr(sz, false, 0, a, r);
                let o = self.vs(d, 1);
                if s == 0 { self.sh8(2, 2, o, 8 - r); self.sh8(6, 2, 2, 8 - r); } else { self.xsh(2, sz, 2, o, (bits - r as u32) as u8); self.xsh(6, sz, 2, 2, (bits - r as u32) as u8); }
                self.x3(POR, 0, 0, 2);
                self.vfin(d, 0, q);
            }
            16..=19 if s < 3 => {
                // shift, perhaps rounded, then to half the size: as it is, or as far as it fits
                let rnd = op & 1 != 0;
                let plain = op < 18 && sg;
                if !plain && s == 2 { return self.call_slow(); }
                let signed = !(op >= 18 && !sg) && !plain;
                if s == 2 && signed { return self.call_slow(); }
                let half = |g: &mut Self, n: usize, x: u8| {
                    let a = g.vs(n, 1);
                    if rnd && plain && s < 2 { let k = g.a.lit([(1u64 << (r - 1)) * if s == 0 { 0x0001_0001_0001_0001 } else { 0x1_0000_0001 }; 2]); g.x3(PADD[s + 1], x, a, k); g.xsh(2, sz + 1, x, x, r); }
                    else if !rnd || !g.rshr(sz + 1, signed, x, a, r) {
                        g.shr(sz + 1, signed, x, a, r);
                        // (nobody has written to xmm1 if it holds Vn)
                        if rnd { let b = 2 * bits; g.xsh(6, sz + 1, 3, a, (b - r as u32) as u8); g.xsh(2, sz + 1, 3, 3, b as u8 - 1); g.x3(PADD[s + 1], x, x, 3); }
                    }
                    if plain { if s < 2 && (r as u32) < bits { let k = g.k(if s == 0 { C::L16 } else { C::L32 }); g.x3(PAND, x, x, k); } }
                    else if op >= 18 && !sg { let k = g.k(if s == 0 { C::M255 } else { C::M65535 }); g.x3(if s == 0 { (P66, 2, 0x3a) } else { (P66, 2, 0x3b) }, x, x, k); }
                };
                let pack = match (s, op >= 18 && sg) { (0, true) => PACKSSWB, (0, _) => PACKUSWB, (_, true) => PACKSSDW, _ => PACKUSDW };
                half(self, n, 0);
                // the other half of the result most often comes right after this one
                if let Some(k) = if !q && s < 2 { self.partner(d, &|x| if x & !(31 << 5) == i & !(31 << 5) | 1 << 30 { Some(1 << (x >> 5 & 31)) } else { None }) } else { None } {
                    let n2 = rn(self.word_at(k));
                    self.is_done(k);
                    half(self, n2, 2);
                    self.x3(pack, 0, 0, 2);
                    return self.vput(d, 0, 0);
                }
                if s == 2 { self.x2i(PSHUFD, 0, 0, 0x08); } else { self.x3(pack, 0, 0, 0); }
                self.putn(d, 0, q);
            }
            14 if s == 2 => {
                let a = self.vs(n, 1);
                self.xsh(6, 2, 0, a, l);
                self.xsh(if sg { 4 } else { 2 }, 2, 2, 0, l);
                self.x3(PEQ[2], 2, 2, a);
                if sg { self.xsh(4, 2, 1, a, 31); let k = self.k(C::A32); self.x3(PXOR, 1, 1, k); if self.a.avx { self.blendv(0, 1, 0, 2); } else { self.x3(PAND, 0, 0, 2); self.a.sse(P66, 1, PANDN.2, false, 2, 1, 0); self.x3(POR, 0, 0, 2); } }
                else { self.vnot(2, 2); self.x3(POR, 0, 0, 2); }
                self.vfin(d, 0, q);
            }
            28 | 31 if s == 2 && sg && self.a.avx && !self.careful => {
                let v = self.vm(n);
                let k = self.a.lit([(if op == 28 { 127 - r as u64 } else { 127 + r as u64 } << 23) * 0x1_0000_0001; 2]);
                if op == 28 { self.x2((N, 1, 0x5b), 0, v); self.x3((N, 1, 0x59), 0, 0, k); }
                else { if q { self.movv(1, v); } else { self.x2(MOVQ, 1, v); } self.trap(); self.x3((N, 1, 0x59), 1, 1, k); self.numbers(1, None); }
                self.vfin(d, 0, q);
            }
            14 if s < 2 => self.shsat(sz, sg, sg, l, d, n, q),
            12 if s < 2 && !sg => self.shsat(sz, true, false, l, d, n, q),
            20 if s < 3 => { self.widen(0, n, sz, sg, q); if l > 0 { self.xsh(6, sz + 1, 0, 0, l); } self.vput(d, 0, 0); }
            _ => self.call_slow(),
        }
    }
    /// Rounded shift to the right in fewer steps than by the way of `shr`, in x; a stays. False if there is none.
    fn rshr(&mut self, s: u32, signed: bool, x: u8, a: u8, r: u8) -> bool {
        match (s, signed) {
            (1, true) if r < 16 => { let k = self.a.lit([(1u64 << (15 - r)) * 0x0001_0001_0001_0001; 2]); self.x3((P66, 2, 0x0b), x, a, k); }
            (0 | 1, false) => {
                // the last step is the middle between that and zero, rounded up
                let mut a = a;
                if r > 1 { if s == 0 { self.sh8(2, x, a, r - 1) } else { self.xsh(2, 1, x, a, r - 1) } a = x; }
                self.vzero(3);
                self.x3(PAVG[s as usize], x, a, 3);
            }
            (2, _) if r > 1 => { let o = if signed { 4 } else { 2 }; self.xsh(o, 2, x, a, r - 1); let k = self.k(C::ONES); self.x3(PSUB[2], x, x, k); self.xsh(o, 2, x, x, 1); }
            _ => return false,
        }
        true
    }
    /// To the left by l, as far as it fits: in lanes twice as wide. `from`, `to`: with a sign?
    fn shsat(&mut self, sz: u32, from: bool, to: bool, l: u8, d: usize, n: usize, q: bool) {
        let s = sz as usize;
        for hi in 0..1 + q as u8 {
            let x = hi * 2;
            self.widen(x, n, sz, from, hi == 1);
            if l > 0 { self.xsh(6, sz + 1, x, x, l); }
            if s == 1 && !from { let k = self.k(C::M65535); self.x3(PMIN[1][2], x, x, k); }
        }
        self.x3(match (s, to) { (0, true) => PACKSSWB, (0, _) => PACKUSWB, (_, true) => PACKSSDW, _ => PACKUSDW }, 0, 0, if q { 2 } else { 0 });
        self.vfin(d, 0, q);
    }
    fn modimm(&mut self) {
        let i = self.i;
        let d = rd(i);
        let (q, op) = (i >> 30 & 1 != 0, i >> 29 & 1);
        let Some((v, mode)) = crate::a64::simd::modified(i) else { return self.call_slow() };
        if i >> 11 & 1 != 0 { return self.call_slow(); }
        let one = |g: &mut Self, x: u8, v: u64| if v == 0 { g.vzero(x) } else { let k = g.a.lit([v, if q { v } else { 0 }]); g.movv(x, k); };
        match (mode, op) {
            (2, _) | (0, _) => { let x = self.vd(d, 0); let v = if (mode, op) == (0, 1) { !v } else { v }; one(self, x, v); self.vfinz(d, x, q, !q); }
            (_, 0) => { let k = self.a.lit([v; 2]); let o = self.vs(d, 0); self.x3(POR, 0, o, k); self.vfin(d, 0, q); }
            _ => { let k = self.a.lit([!v; 2]); let o = self.vs(d, 0); self.x3(PAND, 0, o, k); self.vfin(d, 0, q); }
        }
    }
    /// One lane of Vm against all of Vn
    fn elem(&mut self) {
        let i = self.i;
        let (d, n) = (rd(i), rn(i));
        let (q, u, sz, op) = (i >> 30 & 1 != 0, i >> 29 & 1, i >> 22 & 3, i >> 12 & 15);
        let (h, l, mb) = (i >> 11 & 1, i >> 21 & 1, i >> 20 & 1);
        let s = sz as usize;
        if matches!(op, 1 | 5 | 9) && sz >= 2 {
            let dbl = sz == 3;
            if u != 0 || dbl && !q || op != 9 && !self.fma { return self.call_slow(); }
            self.lane(sz, 2, (i >> 16 & 31) as usize, if dbl { h } else { h << 1 | l });
            let mut a = self.vs(n, 1);
            if !q && self.vz(n) == 0 { self.x2(MOVQ, 1, a); a = 1; }
            if op == 9 { if !q { self.x2(MOVQ, 2, 2); } self.fop(true, dbl, 0x59, 0, a, Rm::R(2)); }
            else {
                let v = self.vm(d);
                if q { self.movv(0, v); } else { self.x2(MOVQ, 0, v); self.x2(MOVQ, 2, 2); }
                self.clob();
                self.trap();
                self.a.vex(P66, 2, if op == 1 { 0xb8 } else { 0xbc }, dbl, 0, a, Rm::R(2), 0);
                self.check(true, dbl, 0);
            }
            return self.vfin(d, 0, q);
        }
        let (mr, ix) = match sz { 1 => (i >> 16 & 15, h << 2 | l << 1 | mb), 2 => (i >> 16 & 31, h << 1 | l), _ => return self.call_slow() };
        match (op, u) {
            (8, 0) | (0, 1) | (4, 1) => {
                let l = self.lane_(sz, 2, mr as usize, ix);
                let a = self.vs(n, 1);
                if self.a.avx {
                    self.x3(if s == 1 { PMULLW } else { PMULLD }, 1, l, a);
                    match op { 0 => { let v = self.vm(d); self.x3(PADD[s], 1, 1, v); } 4 => { let v = self.vs(d, 0); self.x3(PSUB[s], 1, v, 1); } _ => {} }
                    let z = !q && self.vz(n) != 0 && (op == 8 || self.vz(d) != 0);
                    return self.vfinz(d, 1, q, z);
                }
                self.x3(if s == 1 { PMULLW } else { PMULLD }, 2, 2, a);
                match op { 0 => { let v = self.vm(d); self.x3(PADD[s], 2, 2, v); } 4 => { let v = self.vs(d, 0); if self.a.avx { self.x3(PSUB[s], 2, v, 2); } else { self.movv(1, v); self.a.sse(P66, 1, PSUB[s].2, false, 1, 2, 0); self.movv(2, 1); } } _ => {} }
                self.vfin(d, 2, q);
            }
            (2 | 6 | 10, _) if s == 1 && self.a.avx => self.product(Product::of(i).unwrap()),
            (2 | 6 | 10, _) => {
                self.lane(sz, 2, mr as usize, ix);
                self.mulwide(sz, u == 0, q, 0, n, Rm::R(2), 2);
                if op == 2 { let v = self.vm(d); self.x3(PADD[s + 1], 0, 0, v); }
                if op == 6 { let v = self.vs(d, 1); self.x3(PSUB[s + 1], 1, v, 0); self.movv(0, 1); }
                self.vput(d, 0, 0);
            }
            (12 | 13, 0) if s == 2 && self.a.avx => { self.lane_(2, 2, mr as usize, ix); self.movv(1, 2); let a = self.vs(n, 0); self.mulh32(op == 13, 2, a, 1); self.vfin(d, 2, q); }
            (12 | 13, 0) if s == 1 => {
                let l = if self.a.avx { self.lane_(1, 1, mr as usize, ix) } else { self.lane(1, 1, mr as usize, ix); 1 };
                let a = self.vs(n, 0);
                if op == 13 { self.x3((P66, 2, 0x0b), 2, a, l); } else { self.x3(PMULLW, 2, a, l); self.x3(PMULHW, 3, a, l); self.xsh(6, 1, 3, 3, 1); self.xsh(2, 1, 2, 2, 15); self.x3(POR, 2, 2, 3); }
                let k = self.k(C::S16);
                self.x3(PEQ[1], 0, 2, k);
                self.x3(PXOR, 2, 2, 0);
                self.vfin(d, 2, q);
            }
            _ => self.call_slow(),
        }
    }
}

/// Products of lanes of 16 bits with all of their bits: into Vd, or added to it (`how` 1), or taken from it (2)
#[derive(Clone, Copy)]
struct Product { d: usize, n: usize, m: usize, /* one lane of Vm; 8: each with its own */ ix: u32, hi: bool, signed: bool, how: u8 }
impl Product {
    fn of(i: u32) -> Option<Product> {
        if i >> 22 & 3 != 1 || i >> 31 != 0 { return None; }
        let (d, n, hi, signed) = (rd(i), rn(i), i >> 30 & 1 != 0, i >> 29 & 1 == 0);
        match i >> 24 & 31 {
            14 if i >> 21 & 1 != 0 && i >> 10 & 3 == 0 => Some(Product { d, n, m: rm(i), ix: 8, hi, signed, how: match i >> 12 & 15 { 12 => 0, 8 => 1, 10 => 2, _ => return None } }),
            15 if i >> 10 & 1 == 0 => Some(Product { d, n, m: (i >> 16 & 15) as usize, ix: (i >> 11 & 1) << 2 | (i >> 21 & 1) << 1 | i >> 20 & 1, hi, signed, how: match i >> 12 & 15 { 10 => 0, 2 => 1, 6 => 2, _ => return None } }),
            _ => None,
        }
    }
}
impl Gen {
    /// With AVX. This machine multiplies pairs of lanes and adds the two products at once, so the next one for the same Vd is done here, too.
    fn product(&mut self, p: Product) {
        let half = if p.hi { UNPH[1] } else { UNPL[1] };
        let next = |i: u32| Product::of(i).filter(|q| q.d == p.d && q.hi == p.hi && q.signed && q.how != 0 && (q.ix == 8) == (p.ix == 8)).map(|q| 1u32 << q.n | 1 << q.m);
        if let Some(k) = if p.signed { self.partner(p.d, &next) } else { None } {
            let q = Product::of(self.word_at(k)).unwrap();
            self.is_done(k);
            // one that is taken away comes second
            let (a, b) = if p.how == 2 && q.how != 2 { (q, p) } else { (p, q) };
            let less = b.how == 2 && a.how != 2;
            let c = if a.ix == 8 {
                let (x, y) = (self.vs(a.m, 2), self.vm(b.m));
                self.x3(half, 2, x, y);
                2
            } else {
                let h = Held::Two(a.m, a.ix, b.m, b.ix);
                match self.holds(h) { Some(x) => x, None => {
                    if a.m != b.m { self.lane(1, 2, a.m, a.ix); self.lane(1, 1, b.m, b.ix); self.x3(UNPL[1], 2, 2, 1); }
                    else if a.ix & 1 == 0 && b.ix == a.ix + 1 { let v = self.vm(a.m); self.x2i(PSHUFD, 2, v, a.ix as u8 / 2 * 0x55); }
                    else { let w = |k: u32| (2 * k | (2 * k + 1) << 8) as u64; let k = self.a.lit([(w(a.ix) | w(b.ix) << 16) * 0x1_0000_0001; 2]); let v = self.vs(a.m, 2); self.x3(PSHUFB, 2, v, k); }
                    self.hold(2, h);
                    2
                } }
            };
            // -n * c is (not n) * c + c
            if less { let y = self.vs(b.n, 1); self.vnot(1, y); let x = self.vs(a.n, 0); self.x3(half, 0, x, 1); } else { let (x, y) = (self.vs(a.n, 0), self.vm(b.n)); self.x3(half, 0, x, y); }
            self.x3(PMADDWD, 0, 0, c);
            if less { self.xsh(4, 2, 1, c, 16); self.x3(PADD[2], 0, 0, 1); }
            if p.how != 0 { let v = self.vs(p.d, 1); self.x3(if a.how == 2 { PSUB[2] } else { PADD[2] }, 0, v, 0); }
            return self.vput(p.d, 0, 0);
        }
        let x;
        if p.signed && p.ix < 8 {
            // the other one of each pair is nothing
            let c = self.lane_(1, 2, p.m, p.ix);
            if p.hi { let a = self.vs(p.n, 0); self.vzero(1); self.x3(UNPH[1], 0, a, 1); } else { self.widen(0, p.n, 1, false, false); }
            self.x3(PMADDWD, 0, 0, c);
            x = 0;
        } else {
            let (l, h) = (Held::Low(p.n, p.m, p.ix), Held::High(p.n, p.m, p.ix, p.signed));
            if self.holds(l) != Some(0) || self.holds(h) != Some(3) {
                let c = if p.ix < 8 { self.lane_(1, 2, p.m, p.ix) } else { self.vs(p.m, 2) };
                let a = self.vs(p.n, 1);
                self.x3(PMULLW, 0, a, c);
                self.x3(if p.signed { PMULHW } else { PMULHUW }, 3, a, c);
                self.hold(0, l);
                self.hold(3, h);
            }
            self.x3(half, 1, 0, 3);
            x = 1;
        }
        if p.how != 0 { let y = if x == 0 { 1 } else { 2 }; let v = self.vs(p.d, y); self.x3(if p.how == 2 { PSUB[2] } else { PADD[2] }, x, v, x); }
        self.vput(p.d, x, 0);
    }
}
