//! Shaders between the tree and the code that runs: a graph of operations on single 32-bit values, each of which exists once
//! per pixel or vertex ("lane"). What is the same for all lanes (`u`) gets worked out once per draw call. Branches are only
//! there to skip work: whatever they change is chosen afterwards by a mask, so there is no state per lane besides values.
use super::math::*;
use super::parse::{Smp, Ty};
use std::collections::HashMap;
use std::rc::Rc;

pub type V = u32;
pub const NO: V = u32::MAX;
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum O {
    // leaves: k = bits, number of the input, slot of a uniform; Phi: a value that a loop changes
    Const, In, Uni, Phi,
    // memory of uniforms (k = first slot, b = how many) and of block k >> 24 at byte k & 0xffffff, plus a
    UniX, Ubo,
    Mov, Add, Sub, Mul, Div, Min, Max, Abs, Neg, Floor, Ceil, Fract, Trunc, Round, Sqrt, Rsq, Sin, Cos, Tan, Asin, Acos, Atan, Atan2, Sinh, Cosh, Tanh, Asinh, Acosh, Atanh, Exp, Log, Exp2, Log2, Pow, Mod, Sign,
    Mad, // a * b + c, made last
    Lt, Le, Eq, Ne, IsNan, IsInf,
    IAdd, ISub, IMul, IDiv, IRem, UDiv, URem, INeg, IAbs, ISign, IMin, IMax, UMin, UMax, Shl, Shr, Sar, And, Or, Xor, Not,
    ILt, ILe, IEq, INe, ULt, ULe,
    F2I, F2U, I2F, U2F,
    Sel, // a ? b : c, bit by bit
    PackH, UnpackH, // two halves in one word; half k of a word
    TexSize, // of sampler k >> 8, a = level, k & 255 = which one
    Dx, Dy,
    Tex, // k = number of the access
    Texel, // part k of the picture access a
    // only in finished code: a * b - c, c - a * b; go to b + c * 65536 if no lane has a; the same, but only lanes that live count; go there; end lanes
    Msub, Nmad, Jz, Leave, Go, End, /* machine code at a + b * 65536 + c * 65536 * 65536 */ Native,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct N { pub o: O, pub a: V, pub b: V, pub c: V, pub k: u32 }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lod { Auto, Bias(V), Level(V), Grad([V; 6]) }
/// An access to a picture. `c`: place, layer or third coordinate, reference value; `texel`: whole numbers, no filter
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tx { pub samp: u16, pub kind: Smp, pub c: [V; 4], pub lod: Lod, pub off: [i8; 3], pub texel: bool }
#[derive(Clone, Copy, Debug)]
pub enum It { N(V), /* go to the label if no lane has a */ Skip(V, u32), Label(u32), Init(V, V), Top(u32), /* leave the loop if no lane has a */ Exit(V, u32), End(u32), /* a phi and its value for the next round */ Next(V, V), Kill(V), Nop }

/// Numbers of inputs that are not declared
pub const SPECIAL: u32 = 1 << 16;
pub const FRAG_X: u32 = SPECIAL; // x, y, z, 1/w
pub const FRONT: u32 = SPECIAL + 4;
pub const POINT_X: u32 = SPECIAL + 5;
pub const VERTEX_ID: u32 = SPECIAL + 7;
pub const INSTANCE_ID: u32 = SPECIAL + 8;

pub struct Uniform { pub name: String, pub ty: Ty, pub at: u32 }
/// `inst`: name with which its members are found, number of blocks in an array of them
pub struct UBlock { pub name: String, pub size: u32, pub n: u32, pub f: Vec<UField>, pub binding: u32 }
pub struct UField { pub name: String, pub ty: Ty, pub off: u32, pub stride: u32, pub mstride: u32, pub row: bool }
pub struct Io { pub name: Rc<str>, pub ty: Ty, pub flat: bool, pub loc: i32, pub at: u32 }
/// A shader that was read: one of the two halves of a program
#[derive(Default)]
pub struct Stage {
    pub n: Vec<N>, pub u: Vec<bool>, pub order: Vec<It>, pub tx: Vec<Tx>,
    pub uniforms: Vec<Uniform>, pub nuni: u32, /* samplers: slot of the uniform that holds the unit */ pub samplers: Vec<(u32, Smp)>, pub blocks: Vec<UBlock>,
    pub ins: Vec<Io>, pub outs: Vec<Io>, pub nin: u32,
    /// vertices: position, size of a point; fragments: depth
    pub pos: [V; 4], pub psize: V, pub depth: V,
    /// outputs, all parts one after the other
    pub out: Vec<V>,
    pub es3: bool, pub kills: bool, pub form: Option<Form>, pub picks: Option<Picks>,
}
/// A shader that only multiplies and adds: per channel of the result the channel of the picture (4: none) times an input
/// or none, times what is the same for all (`sh`), plus something that is the same for all (`ad`)
#[derive(Clone, Copy, Debug)]
pub struct Form { pub tx: u32, pub u: V, pub v: V, pub t: [u8; 4], pub vy: [V; 4], /* a second one */ pub vz: [V; 4], pub sh: [V; 4], pub ad: [V; 4], /* added to the level of the picture, or NO */ pub bias: V }
/// A shader that is like that as soon as one input is known, which decides which picture is meant: many engines draw with several pictures at once that way.
/// The input, is it a whole number, and what the shader is for 0, 1, 2, ...
pub struct Picks { pub by: u32, pub int: bool, pub form: Vec<Option<Form>> }

/// What an operation makes of plain numbers
pub fn fold(o: O, x: u32, y: u32, z: u32, k: u32) -> Option<u32> {
    let (i, j) = (x as i32, y as i32);
    let g = |v: f32| Some(b(v));
    let t = |c: bool| Some(mask(c));
    match o {
        O::Mov => Some(x), O::Add => g(f(x) + f(y)), O::Sub => g(f(x) - f(y)), O::Mul => g(f(x) * f(y)), O::Div => g(f(x) / f(y)), O::Min => g(min(f(x), f(y))), O::Max => g(max(f(x), f(y))),
        O::Abs => Some(x & 0x7fff_ffff), O::Neg => Some(x ^ 0x8000_0000), O::Floor => g(floor(f(x))), O::Ceil => g(f(x).ceil()), O::Fract => g(fract(f(x))), O::Trunc => g(f(x).trunc()), O::Round => g(f(x).round_ties_even()),
        O::Sqrt => g(f(x).sqrt()), O::Rsq => g(1. / f(x).sqrt()), O::Sin => g(sin(f(x))), O::Cos => g(cos(f(x))), O::Tan => g(tan(f(x))), O::Asin => g(asin(f(x))), O::Acos => g(acos(f(x))), O::Atan => g(atan(f(x))), O::Atan2 => g(atan2(f(x), f(y))),
        O::Sinh => g(sinh(f(x))), O::Cosh => g(cosh(f(x))), O::Tanh => g(tanh(f(x))), O::Asinh => g(asinh(f(x))), O::Acosh => g(acosh(f(x))), O::Atanh => g(atanh(f(x))),
        O::Exp => g(exp(f(x))), O::Log => g(log(f(x))), O::Exp2 => g(exp2(f(x))), O::Log2 => g(log2(f(x))), O::Pow => g(pow(f(x), f(y))), O::Mod => g(modf(f(x), f(y))), O::Sign => g(sign(f(x))), O::Mad => g(f(x) * f(y) + f(z)),
        O::Lt => t(f(x) < f(y)), O::Le => t(f(x) <= f(y)), O::Eq => t(f(x) == f(y)), O::Ne => t(f(x) != f(y)), O::IsNan => t(f(x).is_nan()), O::IsInf => t(f(x).is_infinite()),
        O::IAdd => Some(x.wrapping_add(y)), O::ISub => Some(x.wrapping_sub(y)), O::IMul => Some(x.wrapping_mul(y)),
        O::IDiv => Some(if j == 0 { 0 } else { i.wrapping_div(j) as u32 }), O::IRem => Some(if j == 0 { 0 } else { i.wrapping_rem(j) as u32 }), O::UDiv => Some(if y == 0 { !0 } else { x / y }), O::URem => Some(if y == 0 { 0 } else { x % y }),
        O::INeg => Some(x.wrapping_neg()), O::IAbs => Some(i.wrapping_abs() as u32), O::ISign => Some(i.signum() as u32), O::IMin => Some(i.min(j) as u32), O::IMax => Some(i.max(j) as u32), O::UMin => Some(x.min(y)), O::UMax => Some(x.max(y)),
        O::Shl => Some(x << (y & 31)), O::Shr => Some(x >> (y & 31)), O::Sar => Some((i >> (y & 31)) as u32), O::And => Some(x & y), O::Or => Some(x | y), O::Xor => Some(x ^ y), O::Not => Some(!x),
        O::ILt => t(i < j), O::ILe => t(i <= j), O::IEq => t(x == y), O::INe => t(x != y), O::ULt => t(x < y), O::ULe => t(x <= y),
        O::F2I => Some(f(x) as i32 as u32), O::F2U => Some(if f(x) < 0. { f(x) as i32 as u32 } else { f(x) as u32 }), O::I2F => g(i as f32), O::U2F => g(x as f32),
        O::Sel => Some(sel(x, y, z)),
        O::PackH => Some(to_half(f(x)) | to_half(f(y)) << 16), O::UnpackH => g(half(x >> (k * 16) & 0xffff)),
        _ => None,
    }
}
fn swaps(o: O) -> bool { matches!(o, O::Add | O::Mul | O::Eq | O::Ne | O::IAdd | O::IMul | O::IMin | O::IMax | O::UMin | O::UMax | O::And | O::Or | O::Xor | O::IEq | O::INe) }

/// Where the builder was, to go back there
pub struct Mark { n: usize, order: usize, tx: usize, cse: usize, cur: Vec<V>, log: usize, labels: u32 }
/// Puts a stage together. `cur` holds what every part of every variable is at the moment.
#[derive(Default)]
pub struct Build { pub s: Stage, cse: HashMap<N, V>, seen: Vec<N>, pub cur: Vec<V>, /* what changed, and what it was before */ pub log: Vec<(u32, V)>, pub labels: u32, /* lanes that run here */ pub act: V }
impl Build {
    pub fn new() -> Build { let mut b = Build::default(); b.act = b.con(!0); b }
    pub fn con(&mut self, v: u32) -> V { self.n(O::Const, NO, NO, NO, v) }
    pub fn fl(&mut self, v: f32) -> V { self.con(b(v)) }
    pub fn yes(&mut self) -> V { self.con(!0) }
    pub fn no(&mut self) -> V { self.con(0) }
    pub fn value(&self, v: V) -> Option<u32> { let n = &self.s.n[v as usize]; if n.o == O::Const { Some(n.k) } else { None } }
    fn is(&self, v: V, x: f32) -> bool { self.value(v) == Some(b(x)) }
    pub fn op(&mut self, o: O, a: V) -> V { self.n(o, a, NO, NO, 0) }
    pub fn op2(&mut self, o: O, a: V, b: V) -> V { self.n(o, a, b, NO, 0) }
    pub fn mix(&mut self, c: V, a: V, b: V) -> V { self.n(O::Sel, c, a, b, 0) }
    pub fn and(&mut self, a: V, b: V) -> V { self.op2(O::And, a, b) }
    pub fn or(&mut self, a: V, b: V) -> V { self.op2(O::Or, a, b) }
    pub fn not(&mut self, a: V) -> V { self.op(O::Not, a) }
    /// The value of an operation: a known one, a simpler one, or a new one.
    pub fn n(&mut self, o: O, mut a: V, mut b: V, c: V, k: u32) -> V {
        let val = |s: &Build, v: V| if v == NO { Some(0) } else { s.value(v) };
        if !matches!(o, O::Const | O::In | O::Uni | O::Phi | O::Tex | O::Texel | O::Ubo | O::UniX | O::TexSize | O::Dx | O::Dy) {
            if let (Some(x), Some(y), Some(z)) = (val(self, a), val(self, b), val(self, c)) { if let Some(r) = fold(o, x, y, z, k) { return self.con(r); } }
        }
        if swaps(o) && (self.value(a).is_some() || self.value(b).is_none() && a > b) { std::mem::swap(&mut a, &mut b); }
        let kb = if b == NO { None } else { self.value(b) };
        match o {
            O::Add if self.is(b, 0.) => return a,
            O::Sub if self.is(b, 0.) => return a,
            O::Sub if self.is(a, 0.) => return self.op(O::Neg, b),
            O::Mul if self.is(b, 1.) => return a,
            O::Mul if self.is(b, 0.) => return b,
            O::Mul if self.is(b, -1.) => return self.op(O::Neg, a),
            O::Div if self.is(b, 1.) => return a,
            // exact for powers of two
            O::Div if kb.map_or(false, |v| v & 0x7f_ffff == 0 && (2..253).contains(&(v >> 23 & 255))) => { let r = self.fl(1. / f(kb.unwrap())); return self.op2(O::Mul, a, r); }
            O::Add | O::Sub if self.s.n[b as usize].o == O::Neg => { let x = self.s.n[b as usize].a; return self.op2(if o == O::Add { O::Sub } else { O::Add }, a, x); }
            O::Add if self.s.n[a as usize].o == O::Neg => { let x = self.s.n[a as usize].a; return self.op2(O::Sub, b, x); }
            O::Neg if self.s.n[a as usize].o == O::Neg => return self.s.n[a as usize].a,
            O::Not if self.s.n[a as usize].o == O::Not => return self.s.n[a as usize].a,
            O::Not => { let n = self.s.n[a as usize]; match n.o { O::IEq => return self.op2(O::INe, n.a, n.b), O::INe => return self.op2(O::IEq, n.a, n.b), O::Eq => return self.op2(O::Ne, n.a, n.b), O::Ne => return self.op2(O::Eq, n.a, n.b), O::ILt => return self.op2(O::ILe, n.b, n.a), O::ILe => return self.op2(O::ILt, n.b, n.a), _ => {} } }
            O::IAdd | O::ISub | O::Shl | O::Shr | O::Sar | O::Or | O::Xor if kb == Some(0) => return a,
            O::IMul if kb == Some(1) => return a,
            O::IMul | O::And if kb == Some(0) => return b,
            O::And if kb == Some(!0) => return a,
            O::Or if kb == Some(!0) => return b,
            O::And | O::Or | O::Min | O::Max | O::IMin | O::IMax if a == b => return a,
            O::Pow if self.is(b, 2.) => return self.op2(O::Mul, a, a),
            O::Pow if self.is(b, 1.) => return a,
            O::Sel => {
                if b == c { return b; }
                match self.value(a) { Some(0) => return c, Some(x) if x == !0 => return b, _ => {} }
                match (self.value(b), self.value(c)) { (Some(x), _) if x == !0 => return self.or(a, c), (Some(0), _) => { let n = self.not(a); return self.and(n, c); } (_, Some(0)) => return self.and(a, b), (_, Some(x)) if x == !0 => { let n = self.not(a); return self.or(n, b); } _ => {} }
                let n = self.s.n[a as usize];
                if n.o == O::Not { return self.n(O::Sel, n.a, c, b, 0); }
                // chosen by the same mask before
                let n = self.s.n[c as usize];
                if n.o == O::Sel && n.a == a { return self.n(O::Sel, a, b, n.c, 0); }
            }
            O::Dx | O::Dy if self.s.u[a as usize] => return self.con(0),
            _ => {}
        }
        let n = N { o, a, b, c, k };
        if let Some(v) = self.cse.get(&n) { return *v; }
        let same = |v: V| v == NO || self.s.u[v as usize];
        let u = match o { O::Const | O::Uni => true, O::In | O::Phi | O::Tex | O::Texel | O::Dx | O::Dy => false, _ => same(a) && same(b) && same(c) };
        let v = self.s.n.len() as V;
        self.s.n.push(n);
        self.s.u.push(u);
        if !u && !matches!(o, O::Phi | O::In) { self.s.order.push(It::N(v)); }
        if o != O::Phi { self.cse.insert(n, v); self.seen.push(n); }
        v
    }
    pub fn tex(&mut self, t: Tx) -> [V; 4] {
        let k = match self.s.tx.iter().position(|x| *x == t) { Some(k) => k, None => { self.s.tx.push(t); self.s.tx.len() - 1 } };
        let v = self.n(O::Tex, NO, NO, NO, k as u32);
        [0, 1, 2, 3].map(|i| self.n(O::Texel, v, NO, NO, i))
    }

    // ---- variables ----
    pub fn var(&mut self, n: usize) -> u32 { let z = self.no(); let at = self.cur.len(); self.cur.resize(at + n, z); at as u32 }
    pub fn set(&mut self, i: u32, v: V) { let old = std::mem::replace(&mut self.cur[i as usize], v); if old != v { self.log.push((i, old)); } }
    /// Take back what was changed since `from`: what it is, by variable.
    fn undo(&mut self, from: usize, keep: usize) -> Vec<(u32, V)> {
        let mut new: Vec<(u32, V)> = vec![];
        while self.log.len() > from {
            let (i, old) = self.log.pop().unwrap();
            if (i as usize) < keep { if !new.iter().any(|n| n.0 == i) { new.push((i, self.cur[i as usize])); } }
            self.cur[i as usize] = old;
        }
        new
    }
    /// Values that were made in a part that may have been skipped are not there afterwards.
    fn forget(&mut self, from: usize, all: bool) { let mut keep = vec![]; for n in self.seen.drain(from..) { let v = self.cse[&n]; if !all && self.s.u[v as usize] { keep.push(n); } else { self.cse.remove(&n); } } self.seen.extend(keep); }
    /// What follows, up to `end`, runs where `c` holds.
    pub fn begin(&mut self, c: V) -> Part {
        let act = self.act;
        let p = Part { act, log: self.log.len(), seen: self.seen.len(), keep: self.cur.len(), skip: self.s.order.len(), label: self.labels };
        self.labels += 1;
        self.act = self.and(act, c);
        // the mask itself belongs to what is outside
        let p = Part { seen: self.seen.len(), skip: self.s.order.len(), ..p };
        self.s.order.push(It::Skip(c, p.label));
        p
    }
    pub fn end(&mut self, p: Part) -> Vec<(u32, V)> {
        self.act = p.act;
        // a few operations cost less than asking whether they are needed
        let mut cost = 0;
        for i in &self.s.order[p.skip + 1..] { cost += match i { It::N(v) => match self.s.n[*v as usize].o { O::Tex => 100, O::Pow | O::Sin | O::Cos | O::Exp | O::Log | O::Ubo | O::UniX => 6, _ => 1 }, It::Nop => 0, _ => 100 }; }
        if cost < 12 { self.s.order[p.skip] = It::Nop; } else { self.s.order.push(It::Label(p.label)); }
        self.forget(p.seen, false);
        let new = self.undo(p.log, p.keep);
        self.cur.truncate(p.keep);
        new
    }
    /// After both parts: choose.
    pub fn join(&mut self, c: V, t: Vec<(u32, V)>, e: Vec<(u32, V)>) {
        for (i, x) in &t { let y = e.iter().find(|y| y.0 == *i).map_or(self.cur[*i as usize], |y| y.1); let v = self.mix(c, *x, y); self.set(*i, v); }
        for (i, y) in &e { if !t.iter().any(|x| x.0 == *i) { let x = self.cur[*i as usize]; let v = self.mix(c, x, *y); self.set(*i, v); } }
    }
    pub fn mark(&self) -> Mark { Mark { n: self.s.n.len(), order: self.s.order.len(), tx: self.s.tx.len(), cse: self.seen.len(), cur: self.cur.clone(), log: self.log.len(), labels: self.labels } }
    /// Forget everything since the mark; which variables were changed?
    pub fn rewind(&mut self, m: &Mark) -> Vec<u32> {
        let mut w: Vec<u32> = self.log[m.log..].iter().map(|l| l.0).filter(|i| (*i as usize) < m.cur.len() && self.cur.get(*i as usize) != Some(&m.cur[*i as usize])).collect();
        w.sort();
        w.dedup();
        self.log.truncate(m.log);
        self.forget(m.cse, true);
        self.s.n.truncate(m.n);
        self.s.u.truncate(m.n);
        self.s.order.truncate(m.order);
        self.s.tx.truncate(m.tx);
        self.labels = m.labels;
        self.cur.clone_from(&m.cur);
        w
    }
    /// A value that changes from round to round
    pub fn phi(&mut self) -> V { let k = self.s.n.len() as u32; self.n(O::Phi, NO, NO, NO, k) }
    pub fn forget_loop(&mut self, from: usize) { self.forget(from, false) }
    pub fn seen(&self) -> usize { self.seen.len() }
}
#[derive(Clone, Copy)]
pub struct Part { act: V, log: usize, seen: usize, keep: usize, skip: usize, label: u32 }
