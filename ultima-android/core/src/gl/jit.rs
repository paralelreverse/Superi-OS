// Parts follow the Vector Class Library (Apache-2.0) and Cephes, see NOTICE
//! Machine code for shaders on x86-64 processors with AVX2. Straight stretches of operations become one function each, which
//! does all of them for eight lanes at a time in registers; pictures, jumps and rare functions stay with `exec.rs`, which
//! calls these functions like one more operation. The results are the same to the last bit.
use super::exec::{Ins, NOWHERE, SHARED, STRIDE};
use super::ir::O;
use super::math::b;
use std::sync::Mutex;

// ---- memory for code: every byte is there twice, to be written and to be run ----
struct Mem { rw: usize, rx: usize, len: usize, /* free pieces: from, bytes */ free: Vec<(usize, usize)> }
static MEM: Mutex<Mem> = Mutex::new(Mem { rw: 0, rx: 0, len: 0, free: vec![] });
/// So much is enough for the shaders of a few hundred programs; pages come when they are used.
pub const ROOM: usize = 1 << 20;
/// Somebody has made room for `len` bytes of code.
pub fn provide(rw: usize, rx: usize, len: usize) { *MEM.lock().unwrap() = Mem { rw, rx, len, free: vec![(0, len)] }; }
/// Bytes that hold code at the moment
pub fn used() -> usize { let m = MEM.lock().unwrap(); m.len - m.free.iter().map(|f| f.1).sum::<usize>() }
/// The functions of one shader; their memory goes back with this.
pub struct Native { at: usize, len: usize }
impl Drop for Native {
    fn drop(&mut self) {
        let mut m = MEM.lock().unwrap();
        let i = m.free.iter().position(|f| f.0 > self.at).unwrap_or(m.free.len());
        m.free.insert(i, (self.at, self.len));
        // neighbours grow together
        let mut i = i.saturating_sub(1);
        while i + 1 < m.free.len() && i < m.free.len() { if m.free[i].0 + m.free[i].1 == m.free[i + 1].0 { m.free[i].1 += m.free[i + 1].1; m.free.remove(i + 1); } else if m.free[i].0 > self.at { break; } else { i += 1; } }
    }
}
fn place(code: &[u8]) -> Option<(Native, usize)> {
    let len = code.len() + 63 & !63;
    let mut m = MEM.lock().unwrap();
    let i = m.free.iter().position(|f| f.1 >= len)?;
    let at = m.free[i].0;
    if m.free[i].1 == len { m.free.remove(i); } else { m.free[i].0 += len; m.free[i].1 -= len; }
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), (m.rw + at) as *mut u8, code.len()); }
    Some((Native { at, len }, m.rx + at))
}

// ---- instructions ----
#[derive(Clone, Copy, PartialEq, Debug)]
enum Rm { Y(u8), /* base register, distance */ M(u8, i32), /* constant of the pool */ P(u16) }
const RDI: u8 = 7;
const RSI: u8 = 6;
#[derive(Default)]
struct Asm { b: Vec<u8>, /* where a distance to the pool belongs, end of that instruction, constant */ fix: Vec<(usize, usize, u16)>, pool: Vec<u32> }
impl Asm {
    fn constant(&mut self, v: u32) -> u16 { self.pool.iter().position(|p| *p == v).unwrap_or_else(|| { self.pool.push(v); self.pool.len() - 1 }) as u16 }
    /// 256 bits; prefix (0, 66, F3, F2 as 0..3), map (0F, 0F38, 0F3A as 1..3), opcode, register, first source, second source
    fn v(&mut self, op: (u8, u8, u8), r: u8, v: u8, m: Rm, imm: Option<u8>) {
        let (pp, map, op) = op;
        let far = matches!(m, Rm::Y(y) if y > 7);
        let nr = (!r >> 3 & 1) << 7;
        let last = (!v & 15) << 3 | 4 | pp;
        if map == 1 && !far { self.b.extend([0xc5, nr | last]); } else { self.b.extend([0xc4, nr | 0x40 | (!far as u8) << 5 | map, last]); }
        self.b.push(op);
        let g = (r & 7) << 3;
        match m {
            Rm::Y(y) => self.b.push(0xc0 | g | y & 7),
            Rm::M(base, d) => if d as i8 as i32 == d { self.b.extend([0x40 | g | base, d as u8]); } else { self.b.push(0x80 | g | base); self.b.extend(d.to_le_bytes()); },
            Rm::P(k) => { self.b.push(g | 5); let at = self.b.len(); self.b.extend([0; 4]); self.fix.push((at, at + 4 + imm.is_some() as usize, k)); }
        }
        if let Some(i) = imm { self.b.push(i); }
    }
}
const LOAD: (u8, u8, u8) = (0, 1, 0x10);
const STORE: (u8, u8, u8) = (0, 1, 0x11);
const ADD: (u8, u8, u8) = (0, 1, 0x58); const MUL: (u8, u8, u8) = (0, 1, 0x59); const SUB: (u8, u8, u8) = (0, 1, 0x5c); const DIV: (u8, u8, u8) = (0, 1, 0x5e);
const MIN: (u8, u8, u8) = (0, 1, 0x5d); const MAX: (u8, u8, u8) = (0, 1, 0x5f);
const AND: (u8, u8, u8) = (0, 1, 0x54); const OR: (u8, u8, u8) = (0, 1, 0x56); const XOR: (u8, u8, u8) = (0, 1, 0x57);
const PADD: (u8, u8, u8) = (1, 1, 0xfe); const PSUB: (u8, u8, u8) = (1, 1, 0xfa); const PMUL: (u8, u8, u8) = (1, 2, 0x40);
const PGT: (u8, u8, u8) = (1, 1, 0x66); const PEQ: (u8, u8, u8) = (1, 1, 0x76);
const SQRT: (u8, u8, u8) = (0, 1, 0x51); const TOINT: (u8, u8, u8) = (2, 1, 0x5b); const TOFLOAT: (u8, u8, u8) = (0, 1, 0x5b); const PABS: (u8, u8, u8) = (1, 2, 0x1e);
const ODD: (u8, u8, u8) = (2, 1, 0x16); const EVEN: (u8, u8, u8) = (2, 1, 0x12);
const LT: u8 = 1; const LE: u8 = 2; const EQ: u8 = 0; const NE: u8 = 4; const UNORD: u8 = 3; const GE: u8 = 13; const GT: u8 = 14;

/// One step of the code to be made. Values are numbered; each is made once.
#[derive(Clone, Copy)]
enum Step { /* d = a op b; may the two change places? */ Two((u8, u8, u8), bool), One((u8, u8, u8)), Cmp(u8), Round(u8), /* shift by a constant: 6 left, 2 right, 4 right with sign */ Shift(u8, u8), /* a ? b : c */ Pick }
struct Do { s: Step, d: u32, a: u32, b: u32, c: u32 }
const NONE: u32 = u32::MAX;
#[derive(Clone, Copy, PartialEq)]
enum Home { Reg(u16), Shared(u16), Pool(u16), /* in between; gets a place if the registers run out */ None }
struct Val { home: Home, uses: Vec<u32>, next: usize, y: u8, dirty: bool, /* somebody behind this stretch wants it */ out: bool }
/// Is this an operation that can be part of a stretch?
fn known(o: O) -> bool {
    matches!(o, O::Mov | O::Add | O::Sub | O::Mul | O::Div | O::Min | O::Max | O::Mad | O::Msub | O::Nmad | O::Abs | O::Neg | O::Floor | O::Ceil | O::Fract | O::Trunc | O::Round | O::Sqrt | O::Rsq | O::Lt | O::Le | O::Eq | O::Ne | O::IsNan | O::IsInf
        | O::IAdd | O::ISub | O::IMul | O::INeg | O::IAbs | O::IMin | O::IMax | O::UMin | O::UMax | O::Shl | O::Shr | O::Sar | O::And | O::Or | O::Xor | O::Not | O::ILt | O::ILe | O::IEq | O::INe | O::ULt | O::ULe | O::F2I | O::I2F | O::Sel | O::Dx
        | O::Exp2 | O::Log2 | O::Exp | O::Log | O::Pow | O::Sin | O::Cos | O::Mod | O::Sign)
}
/// A stretch while its values get numbers
struct Make { a: Asm, vals: Vec<Val>, code: Vec<Do>, /* newest value of a register, of a shared one, of a constant */ regs: Vec<u32>, shared: std::collections::HashMap<u16, u32>, consts: std::collections::HashMap<u16, u32>, /* places behind the registers of the shader: free? */ spare: Vec<bool> }
impl Make {
    fn val(&mut self, home: Home) -> u32 { self.vals.push(Val { home, uses: vec![], next: 0, y: 0xff, dirty: false, out: false }); self.vals.len() as u32 - 1 }
    fn get(&mut self, x: u16) -> u32 {
        if x & SHARED != 0 { let k = x & !SHARED; if let Some(v) = self.shared.get(&k) { return *v; } let v = self.val(Home::Shared(k)); self.shared.insert(k, v); return v; }
        if self.regs[x as usize] == NONE { self.regs[x as usize] = self.val(Home::Reg(x)); }
        self.regs[x as usize]
    }
    fn k(&mut self, bits: u32) -> u32 { let k = self.a.constant(bits); if let Some(v) = self.consts.get(&k) { return *v; } let v = self.val(Home::Pool(k)); self.consts.insert(k, v); v }
    fn f(&mut self, x: f32) -> u32 { self.k(b(x)) }
    fn go(&mut self, s: Step, a: u32, b: u32, c: u32) -> u32 {
        let d = self.val(Home::None);
        let at = self.code.len() as u32;
        for x in [a, b, c] { if x != NONE { self.vals[x as usize].uses.push(at); } }
        self.code.push(Do { s, d, a, b, c });
        d
    }
    fn two(&mut self, o: (u8, u8, u8), a: u32, b: u32) -> u32 { let c = matches!(o, ADD | MUL | AND | OR | XOR | PADD | PMUL | PEQ | (1, 2, 0x39 | 0x3d | 0x3b | 0x3f)); self.go(Step::Two(o, c), a, b, NONE) }
    fn one(&mut self, o: (u8, u8, u8), a: u32) -> u32 { self.go(Step::One(o), a, NONE, NONE) }
    fn cmp(&mut self, k: u8, a: u32, b: u32) -> u32 { self.go(Step::Cmp(k), a, b, NONE) }
    fn pick(&mut self, m: u32, a: u32, b: u32) -> u32 { self.go(Step::Pick, m, a, b) }
    fn round(&mut self, k: u8, a: u32) -> u32 { self.go(Step::Round(k | 8), a, NONE, NONE) }
    fn shift(&mut self, k: u8, n: u8, a: u32) -> u32 { self.go(Step::Shift(k, n), a, NONE, NONE) }
    fn not(&mut self, a: u32) -> u32 { let m = self.k(!0); self.two(XOR, a, m) }
    fn clamp(&mut self, x: u32, lo: f32, hi: f32) -> u32 { let (l, h) = (self.f(lo), self.f(hi)); let t = self.two(MAX, x, l); self.two(MIN, t, h) }
    /// c0 + t * (c1 + t * (c2 + ...)), as math.rs has it
    fn poly(&mut self, t: u32, c: &[f32]) -> u32 { let mut r = self.f(c[c.len() - 1]); for k in c[..c.len() - 1].iter().rev() { let m = self.two(MUL, t, r); let k = self.f(*k); r = self.two(ADD, k, m); } r }
    fn exp2(&mut self, x: u32) -> u32 {
        let c = self.clamp(x, -126., 127.999);
        let i = self.round(1, c);
        let t = self.two(SUB, c, i);
        let p = self.poly(t, &[1., 0.693_147_03, 0.240_229_5, 0.055_484_254, 0.009_677_782, 0.001_244_401_4, 0.000_217_028_4]);
        let e = self.one(TOINT, i); let k = self.k(127); let e = self.two(PADD, e, k); let e = self.shift(6, 23, e);
        let r = self.two(MUL, p, e);
        let (hi, inf, lo, z) = (self.f(128.), self.f(f32::INFINITY), self.f(-126.), self.k(0));
        let m = self.cmp(GE, x, hi); let r = self.pick(m, inf, r);
        let m = self.cmp(LT, x, lo); self.pick(m, z, r)
    }
    fn log2(&mut self, x: u32) -> u32 {
        let k = self.k(0x3f35_04f3); let u = self.two(PSUB, x, k); let e = self.shift(4, 23, u);
        let s = self.shift(6, 23, e); let m = self.two(PSUB, x, s);
        let one = self.f(1.); let n = self.two(SUB, m, one); let d = self.two(ADD, m, one); let t = self.two(DIV, n, d);
        let q = self.two(MUL, t, t);
        let p = self.poly(q, &[2.885_390_1, 0.961_796_7, 0.577_078, 0.412_198_6, 0.320_598_9]);
        let p = self.two(MUL, t, p); let e = self.one(TOFLOAT, e); let r = self.two(ADD, e, p);
        let (z, inf, neg, nan) = (self.k(0), self.f(f32::INFINITY), self.f(f32::NEG_INFINITY), self.f(f32::NAN));
        let m = self.cmp(EQ, x, inf); let r = self.pick(m, x, r);
        let m = self.cmp(EQ, x, z); let w = self.pick(m, neg, nan);
        let m = self.cmp(GT, x, z); self.pick(m, r, w)
    }
    fn sincos(&mut self, x: u32, cos: bool) -> u32 {
        let x = self.clamp(x, -1e7, 1e7);
        let k = self.f(std::f32::consts::FRAC_2_PI); let q = self.two(MUL, x, k); let q = self.round(0, q);
        let mut r = x;
        for k in [1.570_312_5, 4.837_512_969_97e-4, 7.549_789_948_768_648e-8] { let k = self.f(k); let m = self.two(MUL, q, k); r = self.two(SUB, r, m); }
        let z = self.two(MUL, r, r);
        let p = self.poly(z, &[-1.666_665_5e-1, 8.332_161e-3, -1.951_529_6e-4]);
        let rz = self.two(MUL, r, z); let p = self.two(MUL, rz, p); let s = self.two(ADD, r, p);
        let p = self.poly(z, &[4.166_664_6e-2, -1.388_731_6e-3, 2.443_315_7e-5]);
        let zz = self.two(MUL, z, z); let p = self.two(MUL, zz, p);
        let (half, one) = (self.f(0.5), self.f(1.)); let h = self.two(MUL, half, z); let h = self.two(SUB, one, h); let c = self.two(ADD, h, p);
        let q = self.one(TOINT, q);
        let i1 = self.k(1); let o = self.two(AND, q, i1); let odd = self.two(PEQ, o, i1);
        let (v, q) = if cos { (self.pick(odd, s, c), self.two(PADD, q, i1)) } else { (self.pick(odd, c, s), q) };
        let i2 = self.k(2); let g = self.two(AND, q, i2); let g = self.shift(6, 30, g);
        self.two(XOR, v, g)
    }
    fn add(&mut self, i: &Ins) {
        let (x, y) = (self.get(i.a), if matches!(i.o, O::Mov | O::Abs | O::Neg | O::Floor | O::Ceil | O::Fract | O::Trunc | O::Round | O::Sqrt | O::Rsq | O::IsNan | O::IsInf | O::INeg | O::IAbs | O::Not | O::F2I | O::I2F | O::Dx | O::Exp2 | O::Log2 | O::Exp | O::Log | O::Sin | O::Cos | O::Sign) { NONE } else { self.get(i.b) });
        let d = match i.o {
            O::Mov => { if self.vals[x as usize].home == Home::Reg(i.d) { return; } self.one((0, 1, 0x28), x) }
            O::Add => self.two(ADD, x, y), O::Sub => self.two(SUB, x, y), O::Mul => self.two(MUL, x, y), O::Div => self.two(DIV, x, y), O::Min => self.two(MIN, x, y), O::Max => self.two(MAX, x, y),
            O::Mad => { let z = self.get(i.c); let m = self.two(MUL, x, y); self.two(ADD, m, z) }
            O::Msub => { let z = self.get(i.c); let m = self.two(MUL, x, y); self.two(SUB, m, z) }
            O::Nmad => { let z = self.get(i.c); let m = self.two(MUL, x, y); self.two(SUB, z, m) }
            O::Abs => { let m = self.k(0x7fff_ffff); self.two(AND, x, m) } O::Neg => { let m = self.k(0x8000_0000); self.two(XOR, x, m) }
            O::Floor => self.round(1, x), O::Ceil => self.round(2, x), O::Trunc => self.round(3, x), O::Round => self.round(0, x), O::Fract => { let r = self.round(1, x); self.two(SUB, x, r) }
            O::Mod => { let q = self.two(DIV, x, y); let q = self.round(1, q); let q = self.two(MUL, y, q); self.two(SUB, x, q) }
            O::Sqrt => self.one(SQRT, x), O::Rsq => { let s = self.one(SQRT, x); let o = self.f(1.); self.two(DIV, o, s) }
            O::Lt => self.cmp(LT, x, y), O::Le => self.cmp(LE, x, y), O::Eq => self.cmp(EQ, x, y), O::Ne => self.cmp(NE, x, y), O::IsNan => self.cmp(UNORD, x, x),
            O::IsInf => { let m = self.k(0x7fff_ffff); let t = self.two(AND, x, m); let k = self.f(f32::INFINITY); self.two(PEQ, t, k) }
            O::Sign => { let z = self.k(0); let (p, n) = (self.f(1.), self.f(-1.)); let a = self.cmp(LT, z, x); let a = self.two(AND, a, p); let c = self.cmp(LT, x, z); let c = self.two(AND, c, n); self.two(OR, a, c) }
            O::IAdd => self.two(PADD, x, y), O::ISub => self.two(PSUB, x, y), O::IMul => self.two(PMUL, x, y), O::INeg => { let z = self.k(0); self.two(PSUB, z, x) } O::IAbs => self.one(PABS, x),
            O::IMin => self.two((1, 2, 0x39), x, y), O::IMax => self.two((1, 2, 0x3d), x, y), O::UMin => self.two((1, 2, 0x3b), x, y), O::UMax => self.two((1, 2, 0x3f), x, y),
            O::Shl | O::Shr | O::Sar => { let m = self.k(31); let n = self.two(AND, y, m); self.two((1, 2, if i.o == O::Shl { 0x47 } else if i.o == O::Shr { 0x45 } else { 0x46 }), x, n) }
            O::And => self.two(AND, x, y), O::Or => self.two(OR, x, y), O::Xor => self.two(XOR, x, y), O::Not => self.not(x),
            O::ILt => self.two(PGT, y, x), O::ILe => { let t = self.two(PGT, x, y); self.not(t) } O::IEq => self.two(PEQ, x, y), O::INe => { let t = self.two(PEQ, x, y); self.not(t) }
            O::ULt => { let t = self.two((1, 2, 0x3f), x, y); let t = self.two(PEQ, t, x); self.not(t) } O::ULe => { let t = self.two((1, 2, 0x3b), x, y); self.two(PEQ, t, x) }
            O::F2I => { let t = self.clamp(x, -2_147_483_600., 2_147_483_500.); self.one(TOINT, t) } O::I2F => self.one(TOFLOAT, x),
            O::Sel => { let z = self.get(i.c); self.pick(x, y, z) }
            O::Dx => { let (p, q) = (self.one(ODD, x), self.one(EVEN, x)); self.two(SUB, p, q) }
            O::Exp2 => self.exp2(x), O::Log2 => self.log2(x),
            O::Exp => { let k = self.f(std::f32::consts::LOG2_E); let t = self.two(MUL, x, k); self.exp2(t) } O::Log => { let t = self.log2(x); let k = self.f(std::f32::consts::LN_2); self.two(MUL, t, k) }
            O::Pow => { let l = self.log2(x); let p = self.two(MUL, y, l); let e = self.exp2(p); let (z, o) = (self.k(0), self.f(1.)); let m = self.cmp(EQ, y, z); self.pick(m, o, e) }
            O::Sin => self.sincos(x, false), O::Cos => self.sincos(x, true),
            _ => unreachable!(),
        };
        // the last step makes what the register holds from now on
        self.vals[d as usize].home = Home::Reg(i.d);
        self.regs[i.d as usize] = d;
    }
    // ---- registers of the processor ----
    fn addr(&self, h: Home) -> Rm { match h { Home::Reg(r) => Rm::M(RDI, r as i32 * STRIDE as i32 * 32), Home::Shared(k) => Rm::M(RSI, k as i32 * 32), Home::Pool(k) => Rm::P(k), Home::None => unreachable!() } }
    /// A register that may be written; what it held goes to its home if somebody still wants it.
    fn room(&mut self, who: &mut [u32; 16], keep: u16) -> u8 {
        if let Some(y) = (0..16).find(|y| who[*y] == NONE && keep >> y & 1 == 0) { return y as u8; }
        let far = |v: &Val| v.uses.get(v.next).copied().unwrap_or(u32::MAX);
        let y = (0..16).filter(|y| keep >> y & 1 == 0).max_by_key(|y| { let v = &self.vals[who[*y] as usize]; (far(v), !v.dirty) }).unwrap();
        let v = who[y] as usize;
        if self.vals[v].dirty && (self.vals[v].next < self.vals[v].uses.len() || self.vals[v].out) {
            if self.vals[v].home == Home::None { let k = self.spare.iter().position(|f| *f).unwrap_or_else(|| { self.spare.push(true); self.spare.len() - 1 }); self.spare[k] = false; self.vals[v].home = Home::Reg((self.regs.len() + k) as u16); }
            let m = self.addr(self.vals[v].home); self.a.v(STORE, y as u8, 0, m, None);
        }
        self.vals[v].dirty = false;
        self.vals[v].y = 0xff;
        who[y] = NONE;
        y as u8
    }
    fn load(&mut self, who: &mut [u32; 16], v: u32, keep: &mut u16) -> u8 {
        let y = self.vals[v as usize].y;
        if y != 0xff { *keep |= 1 << y; return y; }
        let y = self.room(who, *keep);
        let m = self.addr(self.vals[v as usize].home);
        self.a.v(LOAD, y, 0, m, None);
        self.vals[v as usize].y = y;
        who[y as usize] = v;
        *keep |= 1 << y;
        y
    }
    fn finish(mut self, live: &dyn Fn(u16) -> bool) -> (Asm, usize) {
        for r in 0..self.regs.len() { let v = self.regs[r]; if v != NONE { self.vals[v as usize].out = live(r as u16); } }
        let mut who = [NONE; 16];
        let top = self.a.b.len();
        let code = std::mem::take(&mut self.code);
        for (at, i) in code.iter().enumerate() {
            let at = at as u32;
            let mut keep = 0u16;
            let (mut p, mut q) = (i.a, i.b);
            if let Step::Two(_, true) = i.s { if self.vals[p as usize].y == 0xff && self.vals[q as usize].y != 0xff { std::mem::swap(&mut p, &mut q); } }
            // keep what is in registers already before others come in
            for x in [p, q, i.c] { if x != NONE && self.vals[x as usize].y != 0xff { keep |= 1 << self.vals[x as usize].y; } }
            let single = matches!(i.s, Step::One(_) | Step::Round(_));
            let mem = |s: &Self, x: u32| { let v = &s.vals[x as usize]; v.y == 0xff && v.uses[v.next..].iter().filter(|u| **u > at).count() == 0 };
            // the last operand may stay in memory if this is its only use
            let (mut a, mut c) = (0, 0);
            let m;
            if single { m = if mem(&self, p) { self.addr(self.vals[p as usize].home) } else { Rm::Y(self.load(&mut who, p, &mut keep)) }; }
            else if let Step::Shift(..) = i.s { m = Rm::Y(self.load(&mut who, p, &mut keep)); }
            else {
                a = self.load(&mut who, p, &mut keep);
                if i.c != NONE { c = self.load(&mut who, i.c, &mut keep); }
                m = if mem(&self, q) { self.addr(self.vals[q as usize].home) } else { Rm::Y(self.load(&mut who, q, &mut keep)) };
            }
            for x in [i.a, i.b, i.c] { if x != NONE { let v = &mut self.vals[x as usize]; while v.next < v.uses.len() && v.uses[v.next] <= at { v.next += 1; } } }
            // whose last use this was makes room for the result
            let mut free = 0u16;
            for x in [i.a, i.b, i.c] { if x != NONE { let v = &self.vals[x as usize]; if let (Home::Reg(r), true) = (v.home, v.next == v.uses.len()) { if r as usize >= self.regs.len() { self.spare[r as usize - self.regs.len()] = true; } } if v.y != 0xff && v.next == v.uses.len() && !(v.dirty && v.out) { free |= 1 << v.y; } } }
            for y in 0..16 { if free >> y & 1 != 0 { self.vals[who[y] as usize].y = 0xff; who[y] = NONE; } }
            let v = &self.vals[i.d as usize];
            if v.uses.is_empty() && !v.out { continue; }
            let d = self.room(&mut who, keep & !free);
            match i.s {
                Step::Two(o, _) => self.a.v(o, d, a, m, None),
                Step::One(o) => self.a.v(o, d, 0, m, None),
                Step::Round(k) => self.a.v((1, 3, 0x08), d, 0, m, Some(k)),
                Step::Cmp(k) => self.a.v((0, 1, 0xc2), d, a, m, Some(k)),
                Step::Shift(k, n) => self.a.v((1, 1, 0x72), k, d, m, Some(n)),
                Step::Pick => self.a.v((1, 3, 0x4a), d, c, m, Some(a << 4)),
            }
            who[d as usize] = i.d;
            let v = &mut self.vals[i.d as usize];
            (v.y, v.dirty) = (d, true);
        }
        for y in 0..16 { if who[y] != NONE { let v = &self.vals[who[y] as usize]; if v.dirty && v.out { let m = self.addr(v.home); self.a.v(STORE, y as u8, 0, m, None); } } }
        // add rdi, 32; dec rdx; jnz top; vzeroupper; ret
        self.a.b.extend([0x48, 0x83, 0xc7, 32, 0x48, 0xff, 0xca, 0x0f, 0x85]);
        let d = top as i32 - (self.a.b.len() as i32 + 4);
        self.a.b.extend(d.to_le_bytes());
        self.a.b.extend([0xc5, 0xf8, 0x77, 0xc3]);
        (self.a, self.spare.len())
    }
}
pub fn on() -> bool { super::exec::avx() && !super::exec::slow() && MEM.lock().unwrap().len > 0 }
/// `run` with its straight stretches made into functions, how many registers that takes, and the memory of the functions.
/// `out`: registers that are looked at after the end.
pub fn compile(run: &[Ins], tx: &[super::exec::TexIns], nreg: usize, out: &[u16]) -> Option<(Vec<Ins>, usize, Native)> {
    if !on() || run.len() < 3 { return None; }
    let n = run.len();
    let goal = |i: &Ins| i.b as usize | (i.c as usize) << 16;
    let jumps = |o: O| matches!(o, O::Jz | O::Leave | O::Go);
    // ---- who is wanted after each operation ----
    let words = nreg.div_ceil(64).max(1);
    let mut live = vec![0u64; (n + 1) * words];
    for o in out { if *o != NOWHERE && o & SHARED == 0 { live[n * words + *o as usize / 64] |= 1 << (*o % 64); } }
    loop {
        let mut more = false;
        for p in (0..n).rev() {
            let i = &run[p];
            let mut s = vec![0u64; words];
            if i.o != O::Go { s.copy_from_slice(&live[(p + 1) * words..][..words]); }
            if jumps(i.o) { let g = goal(i); for k in 0..words { s[k] |= live[g * words + k]; } }
            if i.o == O::Tex { for d in tx[i.a as usize].d { if d != NOWHERE { s[d as usize / 64] &= !(1 << (d % 64)); } } } else if !jumps(i.o) && i.o != O::End { s[i.d as usize / 64] &= !(1 << (i.d % 64)); }
            let mut read = |x: u16| if x & SHARED == 0 && (x as usize) < nreg { s[x as usize / 64] |= 1 << (x % 64); };
            match i.o {
                O::Tex => { let t = &tx[i.a as usize]; for x in t.c.iter().chain(&t.l) { read(*x); } }
                O::Go => {}
                O::Jz | O::Leave | O::End | O::UniX | O::Ubo | O::TexSize => read(i.a),
                _ => { read(i.a); read(i.b); read(i.c); }
            }
            if live[p * words..][..words] != s[..] { live[p * words..][..words].copy_from_slice(&s); more = true; }
        }
        if !more { break; }
    }
    // ---- stretches: they end where somebody jumps to ----
    let mut goals = vec![false; n + 1];
    for i in run { if jumps(i.o) { goals[goal(i)] = true; } }
    let mut list = vec![];
    let mut place_of = vec![0u32; n + 1];
    let mut bytes: Vec<u8> = vec![];
    let mut calls = vec![];
    let mut most = nreg;
    let mut p = 0;
    while p < n {
        place_of[p] = list.len() as u32;
        let mut e = p;
        while e < n && known(run[e].o) && (e == p || !goals[e]) { e += 1; }
        if e - p < 2 { list.push(run[p]); p += 1; continue; }
        let mut m = Make { a: Asm::default(), vals: vec![], code: vec![], regs: vec![NONE; nreg], shared: Default::default(), consts: Default::default(), spare: vec![] };
        for i in &run[p..e] { m.add(i); }
        let (a, spare) = m.finish(&|r| live[e * words + r as usize / 64] >> (r % 64) & 1 != 0);
        most = most.max(nreg + spare);
        while bytes.len() % 32 != 0 { bytes.push(0xcc); }
        let at = bytes.len();
        bytes.extend(&a.b);
        while bytes.len() % 32 != 0 { bytes.push(0xcc); }
        let pool = bytes.len();
        for v in &a.pool { for _ in 0..8 { bytes.extend(v.to_le_bytes()); } }
        for (f, end, k) in &a.fix { let d = (pool + *k as usize * 32) as i32 - (at + end) as i32; bytes[at + f..at + f + 4].copy_from_slice(&d.to_le_bytes()); }
        calls.push((list.len(), at));
        list.push(Ins { o: O::Native, k: 0, d: 0, a: 0, b: 0, c: 0 });
        p = e;
    }
    place_of[n] = list.len() as u32;
    if calls.is_empty() { return None; }
    for i in list.iter_mut() { if jumps(i.o) { let g = place_of[goal(i)]; i.b = g as u16; i.c = (g >> 16) as u16; } }
    let (native, rx) = place(&bytes)?;
    for (k, at) in calls { let f = (rx + at) as u64; let i = &mut list[k]; (i.a, i.b, i.c) = (f as u16, (f >> 16) as u16, (f >> 32) as u16); }
    Some((list, most, native))
}
