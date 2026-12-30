// Some texts follow ANGLE (BSD-3-Clause), see NOTICE
//! From the tree of a shader to the graph: types, names, built-in functions. Functions are put where they are called,
//! loops with a known number of rounds are laid out one round after the other.
use super::ir::*;
use super::lex::{fail, Err, T};
use super::math;
use super::parse::*;
use std::collections::HashMap;
use std::rc::Rc;

type Res<X> = Result<X, Err>;
/// A value: all its parts, one after the other
#[derive(Clone)]
struct R { ty: Ty, v: Vec<V> }
/// Something that can be read and maybe written. `Var`: for every possible place the mask of the lanes it is meant for (none: all)
/// and its parts. `Mem`: uniforms (slots) or a block (bytes)
#[derive(Clone)]
enum Place { Val(Vec<V>), Var(Vec<(Option<V>, Vec<u32>)>), Mem { blk: u32, off: u32, dy: Option<V>, row: bool, lim: (u32, u32) } }
#[derive(Clone, Copy, PartialEq)]
enum Kind { Rw, Ro, /* first slot */ Uni(u32), /* block, byte, rows first */ Ubo(u32, u32, bool), /* one of the blocks of an array; its members come with a name */ Inst(u32) }
#[derive(Clone)]
struct Var { ty: Ty, at: u32, kind: Kind }
struct Ctx { brk: u32, cont: Option<u32> }
const UNIFORMS: u32 = 255;
/// So many operations may come from loops that are laid out
const LONG: usize = 24_000;

pub struct Limits { pub draw_bufs: u32 }
struct L { b: Build, vars: Vec<HashMap<Rc<str>, Var>>, types: Vec<HashMap<Rc<str>, Rc<Struct>>>, funs: HashMap<Rc<str>, Vec<Rc<Fun>>>, frag: bool, es3: bool, ctx: Vec<Ctx>, /* first context of the function that is being read, its mask of lanes that returned, its value */ base: usize, ret: u32, val: (Ty, u32), deep: u32, used: Vec<bool>, all: Vec<Uniform>, io_in: Vec<(Io, bool)>, io_out: Vec<(Io, u32)>, blocks: Vec<UBlock>, bufs: u32, trial: u32 }

fn std140(t: &Ty, row: bool) -> (u32, u32) {
    // size and alignment, sizes of arrays and structures are multiples of 16
    if t.n > 0 { let (s, a) = std140(&t.of(), row); let a = a.max(16); return ((s + a - 1) / a * a * t.n, a); }
    match &t.b {
        B::S(s) => { let (mut o, mut al) = (0, 16); for f in &s.f { let (z, a) = std140(&f.1, row); o = (o + a - 1) / a * a + z; al = al.max(a); } ((o + al - 1) / al * al, al) }
        _ if t.c > 1 => (16 * if row { t.r } else { t.c } as u32, 16),
        _ => match t.r { 1 => (4, 4), 2 => (8, 8), 3 => (12, 16), _ => (16, 16) },
    }
}
fn field140(s: &Struct, k: usize, row: bool) -> u32 { let mut o = 0; for (i, f) in s.f.iter().enumerate() { let (z, a) = std140(&f.1, row); o = (o + a - 1) / a * a; if i == k { return o; } o += z; } o }
/// Byte of every part
fn bytes140(t: &Ty, off: u32, row: bool, out: &mut Vec<u32>) {
    if t.n > 0 { let e = t.of(); let st = std140(t, row).0 / t.n; for i in 0..t.n { bytes140(&e, off + i * st, row, out); } return; }
    match &t.b {
        B::S(s) => for k in 0..s.f.len() { bytes140(&s.f[k].1, off + field140(s, k, row), row, out); },
        _ => for c in 0..t.c as u32 { for r in 0..t.r as u32 { out.push(off + if t.c > 1 { if row { r * 16 + c * 4 } else { c * 16 + r * 4 } } else { r * 4 }); } },
    }
}
fn swizzle(n: &str, r: u8) -> Option<Vec<usize>> {
    if n.is_empty() || n.len() > 4 { return None; }
    for set in ["xyzw", "rgba", "stpq"] { if let Some(v) = n.chars().map(|c| set.find(c)).collect::<Option<Vec<_>>>() { return if v.iter().all(|k| *k < r as usize) { Some(v) } else { None }; } }
    None
}
fn elem(t: &Ty) -> Option<Ty> { if t.n > 0 { Some(t.of()) } else if t.c > 1 { Some(Ty::new(B::F, t.r)) } else if t.r > 1 && t.plain() { Some(Ty::new(t.b.clone(), 1)) } else { None } }
fn count(t: &Ty) -> u32 { if t.n > 0 { t.n } else if t.c > 1 { t.c as u32 } else { t.r as u32 } }

impl L {
    fn r(b: B, v: Vec<V>) -> R { R { ty: Ty::new(b, v.len() as u8), v } }
    fn fr(v: Vec<V>) -> R { L::r(B::F, v) }
    fn find(&self, n: &str) -> Option<&Var> { self.vars.iter().rev().find_map(|s| s.get(n)) }
    fn declare(&mut self, n: Rc<str>, ty: Ty, kind: Kind, v: Option<Vec<V>>, line: u32) -> Res<u32> {
        let at = match kind { Kind::Rw | Kind::Ro => { let at = self.b.var(ty.size()); if let Some(v) = v { for (i, v) in v.into_iter().enumerate() { self.b.cur[at as usize + i] = v; } } at } _ => 0 };
        let global = self.vars.len() == 1;
        let s = self.vars.last_mut().unwrap();
        if !n.is_empty() && s.insert(n.clone(), Var { ty, at, kind }).is_some() && !global { return fail(line, format!("'{n}' : redefinition")); }
        Ok(at)
    }
    fn structure(&mut self, n: &Rc<str>, f: &[D]) -> Res<Rc<Struct>> {
        let mut v = vec![];
        for d in f { let t = self.spec(&d.ty)?; for (n, a, _) in &d.names { let t = self.arr(&t, a, d.line, None)?; v.push((n.clone(), t)); } }
        let s = Rc::new(Struct { name: n.clone(), f: v });
        if !n.is_empty() { self.types.last_mut().unwrap().insert(n.clone(), s.clone()); }
        Ok(s)
    }
    fn spec(&mut self, s: &Spec) -> Res<Ty> {
        let t = match &s.b { Named::Ty(t) => t.clone(), Named::Name(n) => match self.types.iter().rev().find_map(|t| t.get(n)) { Some(s) => Ty { b: B::S(s.clone()), c: 1, r: 1, n: 0 }, None => return fail(s.line, format!("'{n}' : unknown type")) }, Named::Def(n, f) => Ty { b: B::S(self.structure(n, f)?), c: 1, r: 1, n: 0 } };
        self.arr(&t, &s.arr, s.line, Some(0))
    }
    fn arr(&mut self, t: &Ty, a: &Arr, line: u32, unsized_: Option<u32>) -> Res<Ty> {
        match a {
            None => Ok(t.clone()),
            Some(None) => match unsized_ { Some(n) => Ok(Ty { n, ..t.clone() }), None => fail(line, "array size required") },
            Some(Some(x)) => { let r = self.rv(x)?; match (r.ty.scalar() && matches!(r.ty.b, B::I | B::U), self.b.value(r.v[0])) { (true, Some(n)) if n > 0 && n < 1 << 16 => { if t.n > 0 { return fail(line, "arrays of arrays are not supported"); } Ok(Ty { n, ..t.clone() }) } _ => fail(line, "array size must be a constant integer expression greater than zero") } }
        }
    }

    // ---- reading and writing ----
    fn place(&mut self, x: &X) -> Res<(Ty, Place)> {
        match &x.e {
            E::Var(n) => {
                let v = match self.find(n) { Some(v) => v.clone(), None => match self.special(n)? { Some(r) => return Ok((r.ty, Place::Val(r.v))), None => return fail(x.line, format!("'{n}' : undeclared identifier")) } };
                Ok(match v.kind {
                    Kind::Rw => { let p = (v.at..v.at + v.ty.size() as u32).collect(); (v.ty, Place::Var(vec![(None, p)])) }
                    Kind::Ro => { let p = (0..v.ty.size()).map(|i| self.b.cur[v.at as usize + i]).collect(); (v.ty, Place::Val(p)) }
                    Kind::Uni(s) => { let n = v.ty.size() as u32; (v.ty, Place::Mem { blk: UNIFORMS, off: s, dy: None, row: false, lim: (s, n) }) }
                    Kind::Ubo(b, o, row) => { let n = self.blocks[b as usize].size; (v.ty, Place::Mem { blk: b, off: o, dy: None, row, lim: (0, n) }) }
                    Kind::Inst(b) => { let n = self.blocks[b as usize].size; (v.ty, Place::Mem { blk: b, off: 0, dy: None, row: false, lim: (0, n) }) }
                })
            }
            E::Idx(a, i) => {
                let (t, p) = self.place(a)?;
                let e = match elem(&t) { Some(e) => e, None => return fail(x.line, format!("'[' : left of '[' is not of type array, matrix, or vector: {}", t.name())) };
                let i = self.rv(i)?;
                if !i.ty.scalar() || !matches!(i.ty.b, B::I | B::U) { return fail(x.line, "'[' : integer expression required"); }
                let (i, n) = (i.v[0], count(&t));
                let z = e.size() as u32;
                let k = self.b.value(i);
                if let Some(k) = k { if k >= n && !matches!(p, Place::Mem { .. }) { return fail(x.line, format!("'[' : index out of range '{}'", k as i32)); } }
                let p = match p {
                    Place::Mem { blk, off, dy, row, lim } => {
                        let blockarr = blk != UNIFORMS && matches!(a.e, E::Var(ref n) if matches!(self.find(n), Some(Var { kind: Kind::Inst(_), .. })));
                        if blockarr { return match k { Some(k) if k < n => Ok((e, Place::Mem { blk: blk + k, off, dy, row, lim })), _ => fail(x.line, "'[' : blocks need a constant index") }; }
                        // columns and rows of a matrix in a block
                        let st = if blk == UNIFORMS { z } else if t.n > 0 { std140(&t, row).0 / t.n } else if t.c > 1 && !row { 16 } else { 4 };
                        if blk != UNIFORMS && t.n == 0 && t.c > 1 && row { let v = self.load(&t, &Place::Mem { blk, off, dy, row, lim }); return self.pick(&e, v, i, n, z, x.line); }
                        match k {
                            Some(k) => Place::Mem { blk, off: off + k.min(n - 1) * st, dy, row, lim },
                            None if matches!(e.b, B::Smp(_)) => return fail(x.line, "'[' : arrays of samplers need a constant index"),
                            None => { let s = self.b.con(st); let d = self.b.op2(O::IMul, i, s); let d = match dy { Some(y) => self.b.op2(O::IAdd, y, d), None => d }; Place::Mem { blk, off, dy: Some(d), row, lim } }
                        }
                    }
                    Place::Val(v) => return self.pick(&e, v, i, n, z, x.line),
                    Place::Var(alts) => match k {
                        Some(k) => Place::Var(alts.into_iter().map(|(m, c)| (m, c[(k * z) as usize..((k + 1) * z) as usize].to_vec())).collect()),
                        None => { let mut v = vec![]; for (m, c) in alts { for k in 0..n { let kk = self.b.con(k); let is = self.b.op2(O::IEq, i, kk); let is = match m { Some(m) => self.b.and(m, is), None => is }; v.push((Some(is), c[(k * z) as usize..((k + 1) * z) as usize].to_vec())); } } Place::Var(v) }
                    },
                };
                Ok((e, p))
            }
            E::Dot(a, f) => {
                // a member of a named block
                if let E::Var(_) | E::Idx(..) = &a.e {
                    let root = match &a.e { E::Var(n) => Some(n), E::Idx(b, _) => match &b.e { E::Var(n) => Some(n), _ => None }, _ => None };
                    if let Some(Var { kind: Kind::Inst(_), .. }) = root.and_then(|n| self.find(n)) {
                        let (_, p) = self.place(a)?;
                        if let Place::Mem { blk, lim, .. } = p { return match self.blocks[blk as usize].f.iter().find(|m| m.name == **f) { Some(m) => Ok((m.ty.clone(), Place::Mem { blk, off: m.off, dy: None, row: m.row, lim })), None => fail(x.line, format!("'{f}' : no such field in block")) }; }
                    }
                }
                let (t, p) = self.place(a)?;
                if let (B::S(s), 0) = (&t.b, t.n) {
                    let k = match s.f.iter().position(|m| m.0 == *f) { Some(k) => k, None => return fail(x.line, format!("'{f}' : no such field in structure '{}'", s.name)) };
                    let at: usize = s.f[..k].iter().map(|m| m.1.size()).sum();
                    let e = s.f[k].1.clone();
                    let z = e.size();
                    let p = match p { Place::Val(v) => Place::Val(v[at..at + z].to_vec()), Place::Var(a) => Place::Var(a.into_iter().map(|(m, c)| (m, c[at..at + z].to_vec())).collect()), Place::Mem { blk, off, dy, row, lim } => Place::Mem { blk, off: off + if blk == UNIFORMS { at as u32 } else { field140(s, k, row) }, dy, row, lim } };
                    return Ok((e, p));
                }
                if !t.plain() || t.c > 1 || t.r < 2 { return fail(x.line, format!("'.' : cannot apply dot operator to {}", t.name())); }
                let sw = match swizzle(f, t.r) { Some(s) => s, None => return fail(x.line, format!("'{f}' : illegal vector field selection")) };
                let e = Ty::new(t.b.clone(), sw.len() as u8);
                Ok((e, match p { Place::Var(a) => Place::Var(a.into_iter().map(|(m, c)| (m, sw.iter().map(|k| c[*k]).collect())).collect()), p => { let v = self.load(&t, &p); Place::Val(sw.iter().map(|k| v[*k]).collect()) } }))
            }
            _ => { let r = self.rv(x)?; Ok((r.ty, Place::Val(r.v))) }
        }
    }
    /// Element i of a value
    fn pick(&mut self, e: &Ty, v: Vec<V>, i: V, n: u32, z: u32, _line: u32) -> Res<(Ty, Place)> {
        if let Some(k) = self.b.value(i) { let k = k.min(n - 1); return Ok((e.clone(), Place::Val(v[(k * z) as usize..((k + 1) * z) as usize].to_vec()))); }
        // by halves: the depth of the tree matters less than its size
        let mut out = vec![];
        for p in 0..z { let mut r = v[((n - 1) * z + p) as usize]; for k in (0..n - 1).rev() { let kk = self.b.con(k); let is = self.b.op2(O::IEq, i, kk); r = self.b.mix(is, v[(k * z + p) as usize], r); } out.push(r); }
        Ok((e.clone(), Place::Val(out)))
    }
    fn load(&mut self, t: &Ty, p: &Place) -> Vec<V> {
        match p {
            Place::Val(v) => v.clone(),
            Place::Var(a) => {
                let mut r: Vec<V> = a.last().unwrap().1.iter().map(|i| self.b.cur[*i as usize]).collect();
                for (m, c) in a.iter().rev().skip(1) { for (k, i) in c.iter().enumerate() { let v = self.b.cur[*i as usize]; r[k] = self.b.mix(m.unwrap(), v, r[k]); } }
                r
            }
            Place::Mem { blk: UNIFORMS, off, dy, lim, .. } => {
                let mut smp = vec![];
                fn samplers(t: &Ty, out: &mut Vec<bool>) { for _ in 0..t.n.max(1) { match &t.b { B::S(s) => for f in &s.f { samplers(&f.1, out); }, B::Smp(_) => out.push(true), _ => out.extend(vec![false; t.one()]) } } }
                samplers(t, &mut smp);
                (0..t.size() as u32).map(|i| {
                    let s = off + i;
                    match dy {
                        None => { self.used[s as usize] = true; if smp[i as usize] { self.b.con(s) } else { self.b.n(O::Uni, NO, NO, NO, s) } }
                        Some(d) => { for k in lim.0..lim.0 + lim.1 { self.used[k as usize] = true; } let o = self.b.con(s - lim.0); let d = self.b.op2(O::IAdd, *d, o); self.b.n(O::UniX, d, NO, NO, lim.0 | lim.1 << 16) }
                    }
                }).collect()
            }
            Place::Mem { blk, off, dy, row, .. } => {
                let mut o = vec![];
                bytes140(t, *off, *row, &mut o);
                let z = self.b.no();
                let bools = t.b == B::Z;
                o.into_iter().map(|o| { let v = self.b.n(O::Ubo, dy.unwrap_or(z), NO, NO, blk << 24 | o); if bools { self.b.op2(O::INe, v, z) } else { v } }).collect()
            }
        }
    }
    fn store(&mut self, p: &Place, v: &[V], line: u32) -> Res<()> {
        match p {
            Place::Var(a) => {
                for (m, c) in a {
                    for (k, i) in c.iter().enumerate() { if c[..k].contains(i) { return fail(line, "l-value of swizzle cannot have duplicate components"); } let n = match m { Some(m) => { let old = self.b.cur[*i as usize]; self.b.mix(*m, v[k], old) } None => v[k] }; self.b.set(*i, n); }
                }
                Ok(())
            }
            _ => fail(line, "l-value required (can't modify this)"),
        }
    }
    /// Names that the language brings along
    fn special(&mut self, n: &str) -> Res<Option<R>> {
        let int = |s: &mut L, v: u32| Ok(Some(L::r(B::I, vec![s.b.con(v)])));
        let ins = |s: &mut L, k: u32, n: u32| -> Vec<V> { (0..n).map(|i| s.b.n(O::In, NO, NO, NO, k + i)).collect() };
        match n {
            "gl_FragCoord" if self.frag => Ok(Some(L::fr(ins(self, FRAG_X, 4)))),
            "gl_FrontFacing" if self.frag => Ok(Some(L::r(B::Z, ins(self, FRONT, 1)))),
            "gl_PointCoord" if self.frag => Ok(Some(L::fr(ins(self, POINT_X, 2)))),
            "gl_VertexID" if !self.frag && self.es3 => Ok(Some(L::r(B::I, ins(self, VERTEX_ID, 1)))),
            "gl_InstanceID" if !self.frag && self.es3 => Ok(Some(L::r(B::I, ins(self, INSTANCE_ID, 1)))),
            "gl_MaxVertexAttribs" => int(self, 16), "gl_MaxVertexUniformVectors" => int(self, 256), "gl_MaxVaryingVectors" | "gl_MaxVertexOutputVectors" => int(self, 16), "gl_MaxFragmentInputVectors" => int(self, 15), "gl_MaxVertexTextureImageUnits" => int(self, 16), "gl_MaxCombinedTextureImageUnits" => int(self, 32), "gl_MaxTextureImageUnits" => int(self, 16), "gl_MaxFragmentUniformVectors" => int(self, 224),
            "gl_MaxDrawBuffers" => { let n = self.bufs; int(self, n) } "gl_MinProgramTexelOffset" => int(self, -8i32 as u32), "gl_MaxProgramTexelOffset" => int(self, 7),
            _ => Ok(None),
        }
    }

    // ---- expressions ----
    fn cast(&mut self, v: V, from: &B, to: &B) -> V {
        let one = |s: &mut L, x: u32| { let k = s.b.con(x); s.b.and(v, k) };
        match (from, to) {
            (B::F, B::I) => self.b.op(O::F2I, v), (B::F, B::U) => self.b.op(O::F2U, v), (B::F, B::Z) => { let z = self.b.no(); self.b.op2(O::Ne, v, z) }
            (B::I, B::F) => self.b.op(O::I2F, v), (B::U, B::F) => self.b.op(O::U2F, v), (B::I | B::U, B::Z) => { let z = self.b.no(); self.b.op2(O::INe, v, z) }
            (B::Z, B::F) => one(self, math::b(1.)), (B::Z, B::I | B::U) => one(self, 1),
            _ => v,
        }
    }
    /// An integer where a number with a point is wanted: not allowed in the language, but common in shaders that were made on a PC
    fn like(&mut self, r: R, b: &B) -> R { if r.ty.plain() && matches!((&r.ty.b, b), (B::I | B::U, B::F) | (B::I, B::U)) { let v = r.v.iter().map(|v| self.cast(*v, &r.ty.b, b)).collect(); R { ty: Ty { b: b.clone(), ..r.ty }, v } } else { r } }
    fn each(&mut self, o: O, a: &R) -> R { R { ty: a.ty.clone(), v: a.v.iter().map(|v| self.b.op(o, *v)).collect() } }
    fn both(&mut self, o: O, a: &R, b: &R) -> R {
        let n = a.v.len().max(b.v.len());
        let v = (0..n).map(|i| { let (x, y) = (a.v[if a.v.len() == 1 { 0 } else { i }], b.v[if b.v.len() == 1 { 0 } else { i }]); self.b.op2(o, x, y) }).collect();
        R { ty: if a.v.len() >= b.v.len() { a.ty.clone() } else { b.ty.clone() }, v }
    }
    fn dot(&mut self, a: &[V], b: &[V]) -> V { let mut r = NO; for (x, y) in a.iter().zip(b) { let p = self.b.op2(O::Mul, *x, *y); r = if r == NO { p } else { self.b.op2(O::Add, r, p) }; } r }
    fn mul(&mut self, a: &R, b: &R, line: u32) -> Res<R> {
        let col = |r: &R, c: usize| -> Vec<V> { let n = r.ty.r as usize; r.v[c * n..(c + 1) * n].to_vec() };
        let row = |r: &R, k: usize| -> Vec<V> { let n = r.ty.r as usize; (0..r.ty.c as usize).map(|c| r.v[c * n + k]).collect() };
        if a.ty.c > 1 && b.ty.c > 1 {
            if a.ty.c != b.ty.r { return fail(line, format!("'*' : wrong operand types: {} and {}", a.ty.name(), b.ty.name())); }
            let mut v = vec![];
            for c in 0..b.ty.c as usize { for r in 0..a.ty.r as usize { let (x, y) = (row(a, r), col(b, c)); v.push(self.dot(&x, &y)); } }
            return Ok(R { ty: Ty::mat(b.ty.c, a.ty.r), v });
        }
        if a.ty.c > 1 && b.ty.r > 1 { if a.ty.c != b.ty.r { return fail(line, format!("'*' : wrong operand types: {} and {}", a.ty.name(), b.ty.name())); } let v = (0..a.ty.r as usize).map(|r| { let x = row(a, r); self.dot(&x, &b.v) }).collect(); return Ok(L::fr(v)); }
        if b.ty.c > 1 && a.ty.r > 1 { if b.ty.r != a.ty.r { return fail(line, format!("'*' : wrong operand types: {} and {}", a.ty.name(), b.ty.name())); } let v = (0..b.ty.c as usize).map(|c| { let x = col(b, c); self.dot(&a.v, &x) }).collect(); return Ok(L::fr(v)); }
        Ok(self.both(O::Mul, a, b))
    }
    fn arith(&mut self, o: &str, a: R, b: R, line: u32) -> Res<R> {
        let (a, b) = { let (x, y) = (a.ty.b.clone(), b.ty.b.clone()); (self.like(a, &y), self.like(b, &x)) };
        let bad = |a: &R, b: &R| fail(line, format!("'{o}' : wrong operand types - no operation '{o}' exists that takes a left-hand operand of type '{}' and a right operand of type '{}'", a.ty.name(), b.ty.name()));
        if o == "==" || o == "!=" {
            if a.ty != b.ty { return bad(&a, &b); }
            let q = if a.ty.b == B::F { O::Eq } else { O::IEq };
            let mut r = self.b.yes();
            let mut kinds = vec![];
            fn floats(t: &Ty, out: &mut Vec<bool>) { for _ in 0..t.n.max(1) { match &t.b { B::S(s) => for f in &s.f { floats(&f.1, out); }, b => out.extend(vec![*b == B::F; t.one()]) } } }
            floats(&a.ty, &mut kinds);
            let _ = q;
            for i in 0..a.v.len() { let e = self.b.op2(if kinds[i] { O::Eq } else { O::IEq }, a.v[i], b.v[i]); r = self.b.and(r, e); }
            if o == "!=" { r = self.b.not(r); }
            return Ok(L::r(B::Z, vec![r]));
        }
        if !a.ty.plain() || !b.ty.plain() { return bad(&a, &b); }
        let same = a.ty.b == b.ty.b;
        if matches!(o, "&&" | "||" | "^^") { if !same || a.ty.b != B::Z || a.v.len() != 1 || b.v.len() != 1 { return bad(&a, &b); } return Ok(self.both(match o { "&&" => O::And, "||" => O::Or, _ => O::Xor }, &a, &b)); }
        if a.ty.b == B::Z || b.ty.b == B::Z { return bad(&a, &b); }
        let (f, u) = (a.ty.b == B::F, a.ty.b == B::U);
        let fits = a.v.len() == 1 || b.v.len() == 1 || a.ty == b.ty;
        if matches!(o, "<" | ">" | "<=" | ">=") {
            if !same || a.v.len() != 1 || b.v.len() != 1 { return bad(&a, &b); }
            let (x, y, k) = match o { "<" => (a.v[0], b.v[0], 0), ">" => (b.v[0], a.v[0], 0), "<=" => (a.v[0], b.v[0], 1), _ => (b.v[0], a.v[0], 1) };
            let q = match (a.ty.b.clone(), k) { (B::F, 0) => O::Lt, (B::F, _) => O::Le, (B::U, 0) => O::ULt, (B::U, _) => O::ULe, (_, 0) => O::ILt, _ => O::ILe };
            return Ok(L::r(B::Z, vec![self.b.op2(q, x, y)]));
        }
        if matches!(o, "<<" | ">>") { if f || b.ty.b == B::F || b.v.len() != 1 && a.v.len() != b.v.len() { return bad(&a, &b); } return Ok(self.both(if o == "<<" { O::Shl } else if u { O::Shr } else { O::Sar }, &a, &b)); }
        if !same { return bad(&a, &b); }
        if o == "*" && (a.ty.c > 1 || b.ty.c > 1) && a.v.len() != 1 && b.v.len() != 1 { return self.mul(&a, &b, line); }
        if !fits { return bad(&a, &b); }
        let q = match (o, f, u) {
            ("+", true, _) => O::Add, ("-", true, _) => O::Sub, ("*", true, _) => O::Mul, ("/", true, _) => O::Div,
            ("+", ..) => O::IAdd, ("-", ..) => O::ISub, ("*", ..) => O::IMul, ("/", _, false) => O::IDiv, ("/", ..) => O::UDiv, ("%", false, false) => O::IRem, ("%", false, true) => O::URem,
            ("&", false, _) => O::And, ("|", false, _) => O::Or, ("^", false, _) => O::Xor, _ => return bad(&a, &b),
        };
        Ok(self.both(q, &a, &b))
    }
    /// Does it do more than having a value?
    fn acts(&self, x: &X) -> bool { match &x.e { E::Set(..) | E::Inc(..) => true, E::Call(n, a) => self.funs.contains_key(n) || a.iter().any(|x| self.acts(x)), E::Un(_, a) | E::Dot(a, _) | E::Len(a) => self.acts(a), E::Bin(_, a, b) | E::Idx(a, b) => self.acts(a) || self.acts(b), E::Cond(a, b, c) => self.acts(a) || self.acts(b) || self.acts(c), E::Make(_, a) => a.iter().any(|x| self.acts(x)), _ => false } }
    fn cond(&mut self, x: &X) -> Res<V> { let r = self.rv(x)?; if r.ty == Ty::new(B::Z, 1) { Ok(r.v[0]) } else { fail(x.line, "boolean expression expected") } }
    fn rv(&mut self, x: &X) -> Res<R> {
        match &x.e {
            E::Num(T::I(n)) => Ok(L::r(B::I, vec![self.b.con(*n as u32)])),
            E::Num(T::U(n)) => Ok(L::r(B::U, vec![self.b.con(*n)])),
            E::Num(T::F(n)) => Ok(L::fr(vec![self.b.fl(*n)])),
            E::Num(_) => fail(x.line, "number expected"),
            E::Bool(b) => Ok(L::r(B::Z, vec![if *b { self.b.yes() } else { self.b.no() }])),
            E::Var(_) | E::Idx(..) | E::Dot(..) => { let (t, p) = self.place(x)?; let v = self.load(&t, &p); Ok(R { ty: t, v }) }
            E::Un(o, a) => {
                let a = self.rv(a)?;
                if !a.ty.plain() { return fail(x.line, format!("'{o}' : wrong operand type {}", a.ty.name())); }
                match (*o, &a.ty.b) { ("+", B::F | B::I | B::U) => Ok(a), ("-", B::F) => Ok(self.each(O::Neg, &a)), ("-", B::I | B::U) => Ok(self.each(O::INeg, &a)), ("!", B::Z) if a.v.len() == 1 => Ok(self.each(O::Not, &a)), ("~", B::I | B::U) => Ok(self.each(O::Not, &a)), _ => fail(x.line, format!("'{o}' : wrong operand type {}", a.ty.name())) }
            }
            E::Inc(before, up, a) => {
                let (t, p) = self.place(a)?;
                if !t.plain() || t.b == B::Z { return fail(x.line, "'++' : wrong operand type"); }
                let old = R { v: self.load(&t, &p), ty: t.clone() };
                let one = L::r(t.b.clone(), vec![if t.b == B::F { self.b.fl(1.) } else { self.b.con(1) }]);
                let new = self.arith(if *up { "+" } else { "-" }, old.clone(), one, x.line)?;
                self.store(&p, &new.v, x.line)?;
                Ok(if *before { new } else { old })
            }
            E::Bin(",", a, b) => { self.rv(a)?; self.rv(b) }
            E::Bin(o @ ("&&" | "||"), a, b) if self.acts(b) => {
                let a = self.cond(a)?;
                let go = if *o == "&&" { a } else { self.b.not(a) };
                if self.b.value(go) == Some(0) { return Ok(L::r(B::Z, vec![a])); }
                let r = self.b.var(1);
                self.b.set(r, a);
                let p = self.b.begin(go);
                let v = self.cond(b)?;
                self.b.set(r, v);
                let new = self.b.end(p);
                self.b.join(go, new, vec![]);
                Ok(L::r(B::Z, vec![self.b.cur[r as usize]]))
            }
            E::Bin(o, a, b) => { let a = self.rv(a)?; let b = self.rv(b)?; self.arith(o, a, b, x.line) }
            E::Set(o, a, b) => {
                let (t, p) = self.place(a)?;
                let mut r = self.rv(b)?;
                if !o.is_empty() { let old = R { v: self.load(&t, &p), ty: t.clone() }; r = self.arith(o, old, r, x.line)?; }
                let r = self.like(r, &t.b);
                if r.ty != t { return fail(x.line, format!("'assign' : cannot convert from '{}' to '{}'", r.ty.name(), t.name())); }
                self.store(&p, &r.v, x.line)?;
                Ok(r)
            }
            E::Cond(c, a, b) => {
                let c = self.cond(c)?;
                match self.b.value(c) { Some(0) => { let (n, _) = (self.b.mark(), 0); let t = self.rv(a)?.ty; self.b.rewind(&n); let r = self.rv(b)?; return Ok(self.like(r, &t.b)); } Some(_) => return self.rv(a), None => {} }
                if self.acts(a) || self.acts(b) {
                    let p = self.b.begin(c); let x1 = self.rv(a)?; let t = self.b.end(p);
                    let n = self.b.not(c);
                    let p = self.b.begin(n); let y = self.rv(b)?; let e = self.b.end(p);
                    self.b.join(c, t, e);
                    if x1.ty != y.ty { return fail(x.line, "'?:' : mismatching types"); }
                    return Ok(R { v: x1.v.iter().zip(&y.v).map(|(a, b)| self.b.mix(c, *a, *b)).collect(), ty: x1.ty });
                }
                let (a, b) = (self.rv(a)?, self.rv(b)?);
                let (a, b) = { let (p, q) = (a.ty.b.clone(), b.ty.b.clone()); (self.like(a, &q), self.like(b, &p)) };
                if a.ty != b.ty { return fail(x.line, format!("'?:' : no ternary operation exists for '{}' and '{}'", a.ty.name(), b.ty.name())); }
                Ok(R { v: a.v.iter().zip(&b.v).map(|(a, b)| self.b.mix(c, *a, *b)).collect(), ty: a.ty })
            }
            E::Len(a) => { let (t, _) = self.place(a)?; if t.n == 0 { return fail(x.line, "'length' : only for arrays"); } Ok(L::r(B::I, vec![self.b.con(t.n)])) }
            E::Make(s, a) => { let t = self.spec(s)?; let mut v = vec![]; for x in a { v.push(self.rv(x)?); } let auto = matches!(s.arr, Some(None)); self.make(t, auto, v, x.line) }
            E::Call(n, a) => self.call(n, a, x.line),
        }
    }
    fn make(&mut self, t: Ty, auto: bool, a: Vec<R>, line: u32) -> Res<R> {
        if t.n > 0 || auto {
            let e = t.of();
            if !auto && t.n as usize != a.len() || a.is_empty() { return fail(line, "'constructor' : array constructor needs one argument per array element"); }
            let mut v = vec![];
            for x in &a { let x = self.like(x.clone(), &e.b); if x.ty != e { return fail(line, format!("'constructor' : cannot convert parameter from '{}' to '{}'", x.ty.name(), e.name())); } v.extend(x.v); }
            return Ok(R { ty: Ty { n: a.len() as u32, ..e }, v });
        }
        if let B::S(s) = &t.b {
            if s.f.len() != a.len() { return fail(line, "'constructor' : number of constructor parameters does not match the number of structure fields"); }
            let mut v = vec![];
            for (x, f) in a.into_iter().zip(&s.f) { let x = self.like(x, &f.1.b); if x.ty != f.1 { return fail(line, format!("'constructor' : cannot convert parameter from '{}' to '{}'", x.ty.name(), f.1.name())); } v.extend(x.v); }
            return Ok(R { ty: t.clone(), v });
        }
        if !t.plain() || a.is_empty() || a.iter().any(|x| !x.ty.plain()) { return fail(line, "'constructor' : wrong arguments"); }
        let n = t.size();
        if t.c > 1 {
            if a.len() == 1 && a[0].v.len() == 1 { let d = self.cast(a[0].v[0], &a[0].ty.b, &B::F); let z = self.b.no(); return Ok(R { v: (0..n).map(|i| if i / t.r as usize == i % t.r as usize { d } else { z }).collect(), ty: t }); }
            if a.len() == 1 && a[0].ty.c > 1 { let m = &a[0]; let (z, o) = (self.b.no(), self.b.fl(1.)); let (mc, mr) = (m.ty.c as usize, m.ty.r as usize); return Ok(R { v: (0..n).map(|i| { let (c, r) = (i / t.r as usize, i % t.r as usize); if c < mc && r < mr { m.v[c * mr + r] } else if c == r { o } else { z } }).collect(), ty: t }); }
        }
        let mut v = vec![];
        for x in &a { if v.len() >= n && !(a.len() == 1) { return fail(line, "'constructor' : too many arguments"); } for p in &x.v { v.push(self.cast(*p, &x.ty.b, &t.b)); } }
        if a.len() == 1 && v.len() == 1 { v = vec![v[0]; n]; }
        if v.len() < n { return fail(line, "'constructor' : not enough data provided for construction"); }
        v.truncate(n);
        Ok(R { ty: t, v })
    }
    fn call(&mut self, n: &Rc<str>, a: &[X], line: u32) -> Res<R> {
        if let Some(fs) = self.funs.get(n).cloned() {
            // arguments: values, or places for what comes back
            let mut args: Vec<(R, Option<Place>)> = vec![];
            for x in a { let (t, p) = self.place(x)?; let v = self.load(&t, &p); args.push((R { ty: t, v }, Some(p))); }
            let mut want: Vec<Vec<Ty>> = vec![];
            for f in &fs { let mut w = vec![]; for p in &f.params { let t = self.spec(&p.ty)?; w.push(self.arr(&t, &p.arr, f.line, None)?); } want.push(w); }
            let same = |loose: bool| (0..fs.len()).rev().find(|k| want[*k].len() == args.len() && want[*k].iter().zip(&args).all(|(w, a)| *w == a.0.ty || loose && w.plain() && a.0.ty.plain() && w.b == B::F && matches!(a.0.ty.b, B::I | B::U) && w.r == a.0.ty.r) && !fs[*k].proto);
            if let Some(k) = same(false).or_else(|| same(true)) { return self.inline(&fs[k].clone(), &want[k].clone(), args, line); }
            if fs.iter().zip(&want).any(|(f, w)| f.proto && w.len() == args.len() && w.iter().zip(&args).all(|(w, a)| *w == a.0.ty)) { return fail(line, format!("'{n}' : function has no body")); }
        }
        let mut v = vec![];
        for x in a { v.push(self.rv(x)?); }
        let kinds = v.iter().map(|r| r.ty.name()).collect::<Vec<_>>().join(", ");
        match self.builtin(n, v, a, line)? { Some(r) => Ok(r), None => fail(line, format!("'{n}' : no matching overloaded function found ({kinds})")) }
    }
    fn inline(&mut self, f: &Rc<Fun>, want: &[Ty], args: Vec<(R, Option<Place>)>, line: u32) -> Res<R> {
        self.deep += 1;
        if self.deep > 60 { return fail(line, format!("'{}' : recursive function call", f.name)); }
        let rt = self.spec(&f.ret)?;
        let (keep, lim) = (self.b.cur.len(), self.b.log.len());
        let _ = lim;
        // only what is outside of functions can be seen from inside
        let inner: Vec<_> = self.vars.drain(1..).collect();
        let ty_in: Vec<_> = self.types.drain(1..).collect();
        let z = self.b.no();
        let (ret, val) = (self.b.var(1), self.b.var(rt.size()));
        self.vars.push(HashMap::new());
        self.types.push(HashMap::new());
        let mut at = vec![];
        for ((p, t), (r, _)) in f.params.iter().zip(want).zip(&args) {
            let r = self.like(r.clone(), &t.b);
            let v = if p.store == Store::Out { vec![z; t.size()] } else { r.v };
            at.push(self.declare(p.name.clone(), t.clone(), if p.store == Store::Const { Kind::Ro } else { Kind::Rw }, Some(v), f.line)?);
        }
        let old = (std::mem::replace(&mut self.base, self.ctx.len()), std::mem::replace(&mut self.ret, ret), std::mem::replace(&mut self.val, (rt.clone(), val)));
        self.stmts(&f.body)?;
        (self.base, self.ret, self.val) = old;
        self.vars.truncate(1);
        self.types.truncate(1);
        self.vars.extend(inner);
        self.types.extend(ty_in);
        for ((p, t), ((_, place), at)) in f.params.iter().zip(want).zip(args.iter().zip(&at)) {
            if !matches!(p.store, Store::Out | Store::Inout) { continue; }
            let v: Vec<V> = (0..t.size()).map(|i| self.b.cur[*at as usize + i]).collect();
            self.store(place.as_ref().unwrap(), &v, line)?;
        }
        let r = R { v: (0..rt.size()).map(|i| self.b.cur[val as usize + i]).collect(), ty: rt };
        self.b.cur.truncate(keep.max(0));
        let n = self.b.cur.len() as u32;
        // changes of variables that are gone need not be remembered; the places may be used again
        let from = self.b.log.len().min(lim);
        let mut k = from;
        for i in from..self.b.log.len() { if self.b.log[i].0 < n { self.b.log[k] = self.b.log[i]; k += 1; } }
        self.b.log.truncate(k);
        self.deep -= 1;
        Ok(r)
    }

    // ---- built-in functions ----
    fn builtin(&mut self, n: &str, mut a: Vec<R>, ax: &[X], line: u32) -> Res<Option<R>> {
        use O::*;
        if n.starts_with("texture") || n.starts_with("texel") || n.starts_with("shadow2D") { return self.texture(n, a, line); }
        let f1 = match n { "sin" => Sin, "cos" => Cos, "tan" => Tan, "asin" => Asin, "acos" => Acos, "sinh" => Sinh, "cosh" => Cosh, "tanh" => Tanh, "asinh" => Asinh, "acosh" => Acosh, "atanh" => Atanh, "exp" => Exp, "log" => Log, "exp2" => Exp2, "log2" => Log2, "sqrt" => Sqrt, "inversesqrt" => Rsq, "floor" => Floor, "ceil" => Ceil, "fract" => Fract, "trunc" => Trunc, "round" | "roundEven" => Round, "dFdx" | "dFdxFine" | "dFdxCoarse" => Dx, "dFdy" | "dFdyFine" | "dFdyCoarse" => Dy, "abs" => Abs, "sign" => Sign, "isnan" => IsNan, "isinf" => IsInf, _ => Mov };
        let float = |r: &R| r.ty.plain() && r.ty.b == B::F && r.ty.c == 1;
        let len = |r: &R| r.v.len();
        // integers for functions of floats: see `like`
        let ints = matches!(n, "abs" | "sign" | "min" | "max" | "clamp" | "mix");
        let mixed = a.iter().any(|x| x.ty.b == B::F);
        if a.iter().all(|x| x.ty.plain()) && (mixed || !ints) && (f1 != Mov || matches!(n, "mod" | "min" | "max" | "clamp" | "mix" | "step" | "smoothstep" | "pow" | "atan" | "length" | "distance" | "dot" | "cross" | "normalize" | "radians" | "degrees" | "reflect" | "refract")) { let k = a.len(); a = a.into_iter().enumerate().map(|(i, x)| if n == "mix" && i == 2 && k == 3 && x.ty.b == B::Z { x } else { self.like(x, &B::F) }).collect(); }
        let b0 = match a.first() { Some(r) => r.ty.b.clone(), None => return Ok(None) };
        if f1 != Mov && a.len() == 1 {
            if b0 == B::I && matches!(f1, Abs | Sign) { return Ok(Some(self.each(if f1 == Abs { IAbs } else { ISign }, &a[0]))); }
            if !float(&a[0]) { return Ok(None); }
            let mut r = self.each(f1, &a[0]);
            if matches!(f1, IsNan | IsInf) { r.ty.b = B::Z; }
            return Ok(Some(r));
        }
        let fits = |a: &[R]| { let m = a.iter().map(len).max().unwrap(); a.iter().all(|x| x.ty.plain() && x.ty.c == 1 && (len(x) == m || len(x) == 1)) };
        let all = |a: &[R], b: &B| a.iter().all(|x| x.ty.b == *b);
        let k = |s: &mut L, v: f32| L::fr(vec![s.b.fl(v)]);
        Ok(Some(match (n, a.len()) {
            ("radians", 1) if float(&a[0]) => { let c = k(self, std::f32::consts::PI / 180.); self.both(Mul, &a[0], &c) }
            ("degrees", 1) if float(&a[0]) => { let c = k(self, 180. / std::f32::consts::PI); self.both(Mul, &a[0], &c) }
            ("atan", 1) if float(&a[0]) => self.each(Atan, &a[0]),
            ("atan", 2) if fits(&a) && all(&a, &B::F) => self.both(Atan2, &a[0], &a[1]),
            ("pow", 2) if fits(&a) && all(&a, &B::F) => self.both(Pow, &a[0], &a[1]),
            ("mod", 2) if fits(&a) && all(&a, &B::F) => self.both(Mod, &a[0], &a[1]),
            ("modf", 2) if fits(&a) && all(&a, &B::F) => { let t = self.each(Trunc, &a[0]); let (_, p) = self.place(&ax[1])?; self.store(&p, &t.v, line)?; self.both(Sub, &a[0], &t) }
            ("min" | "max", 2) if fits(&a) && all(&a, &b0) => { let o = match (n, &b0) { ("min", B::F) => Min, ("max", B::F) => Max, ("min", B::U) => UMin, ("max", B::U) => UMax, ("min", _) => IMin, _ => IMax }; self.both(o, &a[0], &a[1]) }
            ("clamp", 3) if fits(&a) && all(&a, &b0) => { let (lo, hi) = match b0 { B::F => (Max, Min), B::U => (UMax, UMin), _ => (IMax, IMin) }; let t = self.both(lo, &a[0], &a[1]); self.both(hi, &t, &a[2]) }
            ("mix", 3) if a[2].ty.b == B::Z && len(&a[2]) == len(&a[0]) => R { v: (0..len(&a[0])).map(|i| self.b.mix(a[2].v[i], a[1].v[i], a[0].v[i])).collect(), ty: a[0].ty.clone() },
            ("mix", 3) if fits(&a) && all(&a, &B::F) => { let d = self.both(Sub, &a[1], &a[0]); let d = self.both(Mul, &d, &a[2]); self.both(Add, &d, &a[0]) }
            ("step", 2) if fits(&a) && all(&a, &B::F) => { let c = self.both(Le, &a[0], &a[1]); let o = k(self, 1.); let mut r = self.both(And, &c, &o); r.ty.b = B::F; r }
            ("smoothstep", 3) if fits(&a) && all(&a, &B::F) => {
                let (x, w) = (self.both(Sub, &a[2], &a[0]), self.both(Sub, &a[1], &a[0]));
                let (z, o, two, three) = (k(self, 0.), k(self, 1.), k(self, 2.), k(self, 3.));
                let t = self.both(Div, &x, &w); let t = self.both(Max, &t, &z); let t = self.both(Min, &t, &o);
                let u = self.both(Mul, &t, &two); let u = self.both(Sub, &three, &u); let q = self.both(Mul, &t, &t); self.both(Mul, &q, &u)
            }
            ("length", 1) if float(&a[0]) => { let v = if len(&a[0]) == 1 { self.b.op(Abs, a[0].v[0]) } else { let d = self.dot(&a[0].v, &a[0].v); self.b.op(Sqrt, d) }; L::fr(vec![v]) }
            ("distance", 2) if fits(&a) && all(&a, &B::F) => { let d = self.both(Sub, &a[0], &a[1]); let d = self.dot(&d.v, &d.v); L::fr(vec![self.b.op(Sqrt, d)]) }
            ("dot", 2) if a[0].ty == a[1].ty && float(&a[0]) => L::fr(vec![self.dot(&a[0].v, &a[1].v)]),
            ("cross", 2) if a[0].ty == a[1].ty && float(&a[0]) && len(&a[0]) == 3 => { let (x, y) = (&a[0].v, &a[1].v); let v = (0..3).map(|i| { let (j, l) = ((i + 1) % 3, (i + 2) % 3); let p = self.b.op2(Mul, x[j], y[l]); let q = self.b.op2(Mul, y[j], x[l]); self.b.op2(Sub, p, q) }).collect(); L::fr(v) }
            ("normalize", 1) if float(&a[0]) => { let d = self.dot(&a[0].v, &a[0].v); let t = self.b.fl(1.2e-38); let d = self.b.op2(Max, d, t); let r = L::fr(vec![self.b.op(Rsq, d)]); self.both(Mul, &a[0], &r) }
            ("faceforward", 3) if fits(&a) && all(&a, &B::F) => { let d = self.dot(&a[2].v, &a[1].v); let z = self.b.no(); let c = self.b.op2(Lt, d, z); let m = self.each(Neg, &a[0]); R { v: (0..len(&m)).map(|i| self.b.mix(c, a[0].v[i], m.v[i])).collect(), ty: m.ty } }
            ("reflect", 2) if a[0].ty == a[1].ty && float(&a[0]) => { let d = self.dot(&a[1].v, &a[0].v); let d = L::fr(vec![self.b.op2(Add, d, d)]); let t = self.both(Mul, &a[1], &d); self.both(Sub, &a[0], &t) }
            ("refract", 3) if a[0].ty == a[1].ty && float(&a[0]) && len(&a[2]) == 1 => {
                let (d, e, o, z) = (self.dot(&a[1].v, &a[0].v), a[2].v[0], self.b.fl(1.), self.b.no());
                let dd = self.b.op2(Mul, d, d); let q = self.b.op2(Sub, o, dd); let ee = self.b.op2(Mul, e, e); let q = self.b.op2(Mul, ee, q); let kk = self.b.op2(Sub, o, q);
                let c = self.b.op2(Lt, kk, z); let km = self.b.op2(Max, kk, z); let s = self.b.op(Sqrt, km); let ed = self.b.op2(Mul, e, d); let m = self.b.op2(Add, ed, s);
                let v = (0..len(&a[0])).map(|i| { let x = self.b.op2(Mul, e, a[0].v[i]); let y = self.b.op2(Mul, m, a[1].v[i]); let r = self.b.op2(Sub, x, y); self.b.mix(c, z, r) }).collect();
                L::fr(v)
            }
            ("matrixCompMult", 2) if a[0].ty == a[1].ty && a[0].ty.c > 1 => self.both(Mul, &a[0], &a[1]),
            ("outerProduct", 2) if float(&a[0]) && float(&a[1]) => { let mut v = vec![]; for y in &a[1].v { for x in &a[0].v { v.push(self.b.op2(Mul, *x, *y)); } } R { ty: Ty::mat(len(&a[1]) as u8, len(&a[0]) as u8), v } }
            ("transpose", 1) if a[0].ty.c > 1 => { let (c, r) = (a[0].ty.c as usize, a[0].ty.r as usize); R { ty: Ty::mat(r as u8, c as u8), v: (0..c * r).map(|i| a[0].v[(i % c) * r + i / c]).collect() } }
            ("determinant" | "inverse", 1) if a[0].ty.c > 1 && a[0].ty.c == a[0].ty.r => {
                let m = a[0].v.clone();
                let n1 = a[0].ty.c as usize;
                let (adj, det) = self.adjugate(&m, n1);
                if n == "determinant" { L::fr(vec![det]) } else { let o = self.b.fl(1.); let d = self.b.op2(Div, o, det); R { ty: a[0].ty.clone(), v: adj.into_iter().map(|x| self.b.op2(Mul, x, d)).collect() } }
            }
            ("lessThan" | "lessThanEqual" | "greaterThan" | "greaterThanEqual" | "equal" | "notEqual", 2) if a[0].ty == a[1].ty && fits(&a) => {
                let (x, y) = if n.starts_with('g') { (&a[1], &a[0]) } else { (&a[0], &a[1]) };
                let o = match (n, &b0) { ("equal", B::F) => Eq, ("equal", _) => IEq, ("notEqual", B::F) => Ne, ("notEqual", _) => INe, (_, B::F) if n.ends_with("Equal") => Le, (_, B::F) => Lt, (_, B::U) if n.ends_with("Equal") => ULe, (_, B::U) => ULt, _ if n.ends_with("Equal") => ILe, _ => ILt };
                let mut r = self.both(o, x, y);
                r.ty.b = B::Z;
                r
            }
            ("any" | "all", 1) if b0 == B::Z => { let mut v = a[0].v[0]; for x in &a[0].v[1..] { v = if n == "any" { self.b.or(v, *x) } else { self.b.and(v, *x) }; } L::r(B::Z, vec![v]) }
            ("not", 1) if b0 == B::Z => self.each(Not, &a[0]),
            ("fwidth" | "fwidthFine" | "fwidthCoarse", 1) if float(&a[0]) => { let (x, y) = (self.each(Dx, &a[0]), self.each(Dy, &a[0])); let (x, y) = (self.each(Abs, &x), self.each(Abs, &y)); self.both(Add, &x, &y) }
            ("floatBitsToInt", 1) if b0 == B::F => L::r(B::I, a[0].v.clone()), ("floatBitsToUint", 1) if b0 == B::F => L::r(B::U, a[0].v.clone()),
            ("intBitsToFloat", 1) if b0 == B::I => L::fr(a[0].v.clone()), ("uintBitsToFloat", 1) if b0 == B::U => L::fr(a[0].v.clone()),
            ("packHalf2x16", 1) if len(&a[0]) == 2 => L::r(B::U, vec![self.b.op2(PackH, a[0].v[0], a[0].v[1])]),
            ("unpackHalf2x16", 1) if len(&a[0]) == 1 => { let v = [0, 1].map(|i| self.b.n(UnpackH, a[0].v[0], NO, NO, i)); L::fr(v.to_vec()) }
            ("packSnorm2x16" | "packUnorm2x16", 1) if len(&a[0]) == 2 => {
                let s = n == "packSnorm2x16";
                let (lo, hi, m) = (k(self, if s { -1. } else { 0. }), k(self, 1.), k(self, if s { 32767. } else { 65535. }));
                let t = self.both(Max, &a[0], &lo); let t = self.both(Min, &t, &hi); let t = self.both(Mul, &t, &m); let t = self.each(Round, &t); let t = self.each(F2I, &t);
                let (w, sh) = (self.b.con(0xffff), self.b.con(16));
                let x = self.b.and(t.v[0], w); let y = self.b.op2(Shl, t.v[1], sh);
                L::r(B::U, vec![self.b.or(x, y)])
            }
            ("unpackSnorm2x16" | "unpackUnorm2x16", 1) if len(&a[0]) == 1 => {
                let s = n == "unpackSnorm2x16";
                let sh = self.b.con(16);
                let up = self.b.op2(Shl, a[0].v[0], sh);
                let v = [up, a[0].v[0]].map(|x| { let x = self.b.op2(if s { Sar } else { Shr }, x, sh); let x = self.b.op(if s { I2F } else { U2F }, x); let c = self.b.fl(if s { 1. / 32767. } else { 1. / 65535. }); let x = self.b.op2(Mul, x, c); if s { let m = self.b.fl(-1.); self.b.op2(Max, x, m) } else { x } });
                L::fr(v.to_vec())
            }
            _ => return Ok(None),
        }))
    }
    fn adjugate(&mut self, m: &[V], n: usize) -> (Vec<V>, V) {
        let at = |c: usize, r: usize| m[c * n + r];
        if n == 2 { let neg = |s: &mut L, v| s.b.op(O::Neg, v); let adj = vec![at(1, 1), neg(self, at(0, 1)), neg(self, at(1, 0)), at(0, 0)]; let p = self.b.op2(O::Mul, at(0, 0), at(1, 1)); let q = self.b.op2(O::Mul, at(1, 0), at(0, 1)); return (adj, self.b.op2(O::Sub, p, q)); }
        let mut adj = vec![0; n * n];
        for c in 0..n { for r in 0..n {
            // the matrix without column c and row r
            let sub: Vec<V> = (0..n).filter(|x| *x != c).flat_map(|x| (0..n).filter(|y| *y != r).map(move |y| (x, y))).map(|(x, y)| at(x, y)).collect();
            let d = self.adjugate_det(&sub, n - 1);
            adj[r * n + c] = if (c + r) & 1 != 0 { self.b.op(O::Neg, d) } else { d };
        } }
        let col: Vec<V> = (0..n).map(|r| at(0, r)).collect();
        let row: Vec<V> = (0..n).map(|r| adj[r * n]).collect();
        let det = self.dot(&col, &row);
        (adj, det)
    }
    fn adjugate_det(&mut self, m: &[V], n: usize) -> V { if n == 1 { m[0] } else { self.adjugate(m, n).1 } }
    fn texture(&mut self, n: &str, a: Vec<R>, line: u32) -> Res<Option<R>> {
        let kind = match a.first() { Some(R { ty: Ty { b: B::Smp(s), n: 0, .. }, .. }) => *s, _ => return Ok(None) };
        let slot = match self.b.value(a[0].v[0]) { Some(s) => s, None => return fail(line, format!("'{n}' : which sampler is not known in advance")) };
        let samp = match self.b.s.samplers.iter().position(|s| s.0 == slot) { Some(k) => k, None => { self.b.s.samplers.push((slot, kind)); self.b.s.samplers.len() - 1 } } as u16;
        let dims = match kind.dim { Dim::D2 | Dim::Ext => 2, _ => 3 };
        if n == "textureSize" {
            let l = if a.len() > 1 { a[1].v[0] } else { self.b.no() };
            let c = if matches!(kind.dim, Dim::D3 | Dim::Array) { 3 } else { 2 };
            return Ok(Some(L::r(B::I, (0..c).map(|i| self.b.n(O::TexSize, l, NO, NO, (samp as u32) << 8 | i)).collect())));
        }
        // the parts of the name, whatever the spelling
        let t = n.strip_suffix("EXT").unwrap_or(n);
        let t = t.strip_prefix("texture2D").or_else(|| t.strip_prefix("textureCube")).or_else(|| t.strip_prefix("texture3D")).or_else(|| t.strip_prefix("shadow2D")).or_else(|| t.strip_prefix("texture")).unwrap_or(t);
        let (t, fetch) = match t.strip_prefix("texelFetch") { Some(r) => (r, true), None => (t, false) };
        let (t, proj) = match t.strip_prefix("Proj") { Some(r) => (r, true), None => (t, false) };
        let (t, mode) = if let Some(r) = t.strip_prefix("Lod") { (r, 1) } else if let Some(r) = t.strip_prefix("Grad") { (r, 2) } else { (t, 0) };
        let off = match t { "" => false, "Offset" => true, _ => return Ok(None) };
        let mut a: Vec<R> = a.into_iter().skip(1).collect();
        if a.is_empty() { return Ok(None); }
        if !fetch { let p = self.like(a[0].clone(), &B::F); a[0] = p; }
        let mut p = a[0].v.clone();
        let need = dims + kind.shadow as usize;
        if proj { if p.len() < need + 1 { return Ok(None); } let w = *p.last().unwrap(); p.truncate(need); for x in p.iter_mut() { *x = self.b.op2(O::Div, *x, w); } }
        if p.len() < need || !proj && p.len() > need { return Ok(None); }
        let mut i = 1;
        let mut lod = Lod::Auto;
        if fetch { lod = Lod::Level(if let (Some(l), true) = (a.get(1), kind.dim != Dim::Ext) { i = 2; l.v[0] } else { self.b.no() }); }
        else if mode == 1 { let l = match a.get(1) { Some(l) => self.like(l.clone(), &B::F).v[0], None => return Ok(None) }; lod = Lod::Level(l); i = 2; }
        else if mode == 2 { let (x, y) = match (a.get(1), a.get(2)) { (Some(x), Some(y)) if x.v.len() == y.v.len() && x.v.len() >= if kind.dim == Dim::Array { 2 } else { dims } => (x.v.clone(), y.v.clone()), _ => return Ok(None) }; let z = self.b.no(); let g = |v: &Vec<V>, k: usize| v.get(k).copied().unwrap_or(z); lod = Lod::Grad([g(&x, 0), g(&x, 1), g(&x, 2), g(&y, 0), g(&y, 1), g(&y, 2)]); i = 3; }
        let mut o = [0i8; 3];
        if off { match a.get(i) { Some(r) => for (k, v) in r.v.iter().take(3).enumerate() { o[k] = match self.b.value(*v) { Some(x) => x as i32 as i8, None => return fail(line, format!("'{n}' : offset must be a constant")) }; }, None => return Ok(None) } i += 1; }
        // vertices have no neighbours
        if lod == Lod::Auto { if !self.frag { lod = Lod::Level(self.b.no()); } else if let Some(b) = a.get(i) { let b = self.like(b.clone(), &B::F).v[0]; lod = Lod::Bias(b); } }
        let z = self.b.no();
        let mut c = [z; 4];
        for k in 0..dims { c[k] = p[k]; }
        if kind.shadow { c[3] = p[dims]; }
        let v = self.b.tex(Tx { samp, kind, c, lod, off: o, texel: fetch });
        if kind.shadow { return Ok(Some(L::fr(vec![v[0]]))); }
        Ok(Some(L::r(match kind.out { b'i' => B::I, b'u' => B::U, _ => B::F }, v.to_vec())))
    }

    // ---- statements ----
    /// Lanes that have left: by return, break or continue
    fn left(&mut self) -> V {
        let mut l = if self.ret == NO { self.b.no() } else { self.b.cur[self.ret as usize] };
        for k in self.base..self.ctx.len() { let b = self.b.cur[self.ctx[k].brk as usize]; l = self.b.or(l, b); if let Some(c) = self.ctx[k].cont { let c = self.b.cur[c as usize]; l = self.b.or(l, c); } }
        l
    }
    /// For those who are still there nobody has left.
    fn fresh(&mut self) { let z = self.b.no(); if self.ret != NO { self.b.set(self.ret, z); } for k in self.base..self.ctx.len() { self.b.set(self.ctx[k].brk, z); if let Some(c) = self.ctx[k].cont { self.b.set(c, z); } } }
    fn stmts(&mut self, v: &[S]) -> Res<()> {
        for (i, s) in v.iter().enumerate() {
            let before = self.left();
            self.stmt(s)?;
            let l = self.left();
            if l == before { continue; }
            if self.b.value(l) == Some(!0) { return Ok(()); }
            if i + 1 == v.len() { return Ok(()); }
            let c = self.b.not(l);
            let p = self.b.begin(c);
            self.fresh();
            let r = self.stmts(&v[i + 1..]);
            let new = self.b.end(p);
            self.b.join(c, new, vec![]);
            return r;
        }
        Ok(())
    }
    fn scope<X>(&mut self, f: impl FnOnce(&mut L) -> Res<X>) -> Res<X> { self.vars.push(HashMap::new()); self.types.push(HashMap::new()); let r = f(self); self.vars.pop(); self.types.pop(); r }
    fn stmt(&mut self, s: &S) -> Res<()> {
        match s {
            S::Empty => Ok(()),
            S::Decl(d) => self.local(d),
            S::Do(x) => { self.rv(x)?; Ok(()) }
            S::Block(v) => self.scope(|l| l.stmts(v)),
            S::If(c, a, b) => {
                let c = self.cond(c)?;
                if let Some(v) = self.b.value(c) { if v != 0 { return self.scope(|l| l.stmts(std::slice::from_ref(a))); } if let Some(b) = b { return self.scope(|l| l.stmts(std::slice::from_ref(b))); } return Ok(()); }
                let p = self.b.begin(c);
                self.scope(|l| l.stmts(std::slice::from_ref(a)))?;
                let t = self.b.end(p);
                let mut e = vec![];
                if let Some(b) = b { let n = self.b.not(c); let p = self.b.begin(n); self.scope(|l| l.stmts(std::slice::from_ref(b)))?; e = self.b.end(p); }
                self.b.join(c, t, e);
                Ok(())
            }
            S::For(i, c, st, b) => self.scope(|l| { l.stmt(i)?; l.repeat(c.as_ref(), st.as_ref(), b, false) }),
            S::While(c, b) => self.repeat(Some(c), None, b, false),
            S::DoWhile(b, c) => self.repeat(Some(c), None, b, true),
            S::Switch(x, v) => self.switch(x, v),
            S::Case(_, l) => fail(*l, "'case' : outside of a switch"),
            S::Break(l) => { let y = self.b.yes(); match self.ctx[self.base..].last() { Some(c) => { let b = c.brk; self.b.set(b, y); Ok(()) } None => fail(*l, "'break' : break statement only allowed in switch and loops") } }
            S::Continue(l) => { let y = self.b.yes(); match self.ctx[self.base..].iter().rev().find_map(|c| c.cont) { Some(c) => { self.b.set(c, y); Ok(()) } None => fail(*l, "'continue' : continue statement only allowed in loops") } }
            S::Discard(l) => { if !self.frag { return fail(*l, "'discard' : only in fragment shaders"); } let a = self.b.act; self.b.s.order.push(It::Kill(a)); self.b.s.kills = true; Ok(()) }
            S::Return(x, l) => {
                let (t, at) = self.val.clone();
                match x {
                    Some(x) => { let r = self.rv(x)?; let r = self.like(r, &t.b); if r.ty != t { return fail(*l, format!("'return' : function return is not matching type: {} and {}", r.ty.name(), t.name())); } for (i, v) in r.v.iter().enumerate() { self.b.set(at + i as u32, *v); } }
                    None => if t.b != B::Void { return fail(*l, "'return' : non-void function must return a value"); },
                }
                let y = self.b.yes();
                if self.ret != NO { self.b.set(self.ret, y); }
                Ok(())
            }
        }
    }
    fn local(&mut self, d: &D) -> Res<()> {
        let t = self.spec(&d.ty)?;
        for (n, a, x) in &d.names {
            let init = match x { Some(x) => Some(self.rv(x)?), None => None };
            let t = if a.is_some() { self.arr(&t, a, d.line, init.as_ref().map(|r| r.ty.n))? } else if matches!(d.ty.arr, Some(None)) { Ty { n: init.as_ref().map_or(0, |r| r.ty.n), ..t.clone() } } else { t.clone() };
            if t.b == B::Void { return fail(d.line, format!("'{n}' : illegal use of type 'void'")); }
            let init = match init { Some(r) => { let r = self.like(r, &t.b); if r.ty != t { return fail(d.line, format!("'=' : cannot convert from '{}' to '{}'", r.ty.name(), t.name())); } Some(r.v) } None => { if d.q.store == Store::Const { return fail(d.line, format!("'{n}' : variables with qualifier 'const' must be initialized")); } None } };
            self.declare(n.clone(), t, if d.q.store == Store::Const { Kind::Ro } else { Kind::Rw }, init, d.line)?;
        }
        Ok(())
    }
    fn out_of(&mut self, brk: u32) -> V { let b = self.b.cur[brk as usize]; if self.ret == NO { b } else { let r = self.b.cur[self.ret as usize]; self.b.or(b, r) } }
    /// A loop. `after`: the condition comes after the body.
    fn repeat(&mut self, c: Option<&X>, step: Option<&X>, body: &S, after: bool) -> Res<()> {
        let (brk, cont) = (self.b.var(1), self.b.var(1));
        self.ctx.push(Ctx { brk, cont: Some(cont) });
        let first = self.b.s.n.len();
        let mut rounds = 0;
        let r = loop {
            // as long as it is known in advance that there is one more round for everybody, it is written down
            let test = !(after && rounds == 0);
            let m = self.b.mark();
            let t = match c { Some(c) if test => match self.cond(c) { Ok(t) => t, Err(e) => break Err(e) }, _ => self.b.yes() };
            match self.b.value(t) {
                Some(0) => break Ok(()),
                Some(_) if (c.is_some() || rounds < 1) && rounds < 2048 && self.b.s.n.len() - first < LONG => {}
                _ => { self.b.rewind(&m); break self.around(c, step, body, after && rounds == 0, brk, cont); }
            }
            if let Err(e) = self.scope(|l| l.stmts(std::slice::from_ref(body))) { break Err(e); }
            let out = self.out_of(brk);
            let z = self.b.no();
            self.b.set(cont, z);
            match self.b.value(out) {
                Some(x) if x != 0 => break Ok(()),
                Some(_) => { if let Some(s) = step { if let Err(e) = self.rv(s) { break Err(e); } } rounds += 1; }
                None => {
                    // some have left: a real loop for the others
                    let go = self.b.not(out);
                    let p = self.b.begin(go);
                    self.fresh();
                    let r = match step { Some(s) => self.rv(s).map(|_| ()), None => Ok(()) }.and_then(|_| self.around(c, step, body, false, brk, cont));
                    let new = self.b.end(p);
                    self.b.join(go, new, vec![]);
                    break r;
                }
            }
        };
        self.ctx.pop();
        r
    }
    /// One round of a real loop; the lanes that go on.
    fn round(&mut self, c: Option<&X>, step: Option<&X>, body: &S, after: bool, brk: u32, cont: u32, on: V, label: u32) -> Res<(V, V)> {
        let t = match c { Some(c) if !after => self.cond(c)?, _ => self.b.yes() };
        let act = self.b.and(on, t);
        self.b.s.order.push(It::Exit(act, label));
        let old = std::mem::replace(&mut self.b.act, act);
        self.scope(|l| l.stmts(std::slice::from_ref(body)))?;
        let out = self.out_of(brk);
        let z = self.b.no();
        self.b.set(cont, z);
        let mut next = { let n = self.b.not(out); self.b.and(act, n) };
        if after { let t = self.cond(c.unwrap())?; next = self.b.and(next, t); }
        if let Some(s) = step {
            if self.b.value(out) == Some(0) { self.rv(s)?; } else if self.b.value(out) != Some(!0) { let go = self.b.not(out); let p = self.b.begin(go); self.rv(s)?; let new = self.b.end(p); self.b.join(go, new, vec![]); }
        }
        self.b.act = old;
        Ok((act, next))
    }
    fn around(&mut self, c: Option<&X>, step: Option<&X>, body: &S, after: bool, brk: u32, cont: u32) -> Res<()> {
        self.deep += 1;
        if self.deep > 60 { return fail(0, "loops too deep"); }
        // which variables change from round to round? Try it, until there are no more of them
        let mut w: Vec<u32> = vec![];
        self.trial += 1;
        loop {
            let m = self.b.mark();
            for i in &w { let p = self.b.phi(); self.b.cur[*i as usize] = p; }
            let y = self.b.yes();
            let on = self.b.phi();
            let _ = y;
            // compare with what they are at the beginning of the round
            let start = self.b.cur.clone();
            let log = self.b.log.len();
            self.round(c, step, body, after, brk, cont, on, 0)?;
            let mut ch: Vec<u32> = self.b.log[log..].iter().map(|l| l.0).filter(|i| (*i as usize) < start.len() && self.b.cur[*i as usize] != start[*i as usize]).collect();
            self.b.rewind(&m);
            ch.extend(&w);
            ch.sort();
            ch.dedup();
            if ch.len() == w.len() { break; }
            w = ch;
        }
        self.trial -= 1;
        let label = self.b.labels;
        self.b.labels += 1;
        let on = self.b.phi();
        let act = self.b.act;
        self.b.s.order.push(It::Init(on, act));
        let mut p = vec![];
        for i in &w { let v = self.b.phi(); let old = self.b.cur[*i as usize]; self.b.s.order.push(It::Init(v, old)); self.b.set(*i, v); p.push(v); }
        self.b.s.order.push(It::Top(label));
        let seen = self.b.seen();
        let (act, next) = self.round(c, step, body, after, brk, cont, on, label)?;
        let mut new = vec![(on, next)];
        for (i, q) in w.iter().zip(&p) { let v = self.b.cur[*i as usize]; let v = self.b.mix(act, v, *q); if v != *q { new.push((*q, v)); } }
        // values that are themselves replaced now are read before
        for (q, v) in new.iter_mut() { if self.b.s.n[*v as usize].o == O::Phi && *v != *q { *v = self.b.op(O::Mov, *v); } }
        for (q, v) in new { self.b.s.order.push(It::Next(q, v)); }
        self.b.s.order.push(It::End(label));
        self.b.forget_loop(seen);
        for (i, q) in w.iter().zip(&p) { self.b.set(*i, *q); }
        self.deep -= 1;
        Ok(())
    }
    fn switch(&mut self, x: &X, v: &[S]) -> Res<()> {
        let k = self.rv(x)?;
        if !k.ty.scalar() || !matches!(k.ty.b, B::I | B::U) { return fail(x.line, "'switch' : integer expression expected"); }
        let (brk, fall) = (self.b.var(1), self.b.var(1));
        // labels first: `default` is for whoever none of them fits
        let mut any = self.b.no();
        let mut is = vec![];
        for s in v { match s { S::Case(Some(c), l) => { let c = self.rv(c)?; if self.b.value(c.v[0]).is_none() { return fail(*l, "'case' : constant expression required"); } let e = self.b.op2(O::IEq, k.v[0], c.v[0]); any = self.b.or(any, e); is.push(e); } S::Case(None, _) => is.push(NO), _ => {} } }
        let none = self.b.not(any);
        self.ctx.push(Ctx { brk, cont: None });
        let r = self.scope(|l| {
            let (mut i, mut n) = (0, 0);
            if !v.is_empty() && !matches!(v[0], S::Case(..)) { return fail(x.line, "'switch' : statement before the first label"); }
            while i < v.len() {
                let mut c = l.b.cur[fall as usize];
                while let Some(S::Case(..)) = v.get(i) { let e = if is[n] == NO { none } else { is[n] }; c = l.b.or(c, e); n += 1; i += 1; }
                let e = v[i..].iter().position(|s| matches!(s, S::Case(..))).map_or(v.len(), |k| i + k);
                let out = l.left();
                let go = l.b.not(out);
                let c = l.b.and(c, go);
                if l.b.value(c) != Some(0) {
                    let all = l.b.value(c) == Some(!0);
                    let p = if all { None } else { Some(l.b.begin(c)) };
                    if !all { l.fresh(); }
                    let y = l.b.yes();
                    l.b.set(fall, y);
                    l.stmts(&v[i..e])?;
                    if let Some(p) = p { let new = l.b.end(p); l.b.join(c, new, vec![]); }
                }
                i = e;
            }
            Ok(())
        });
        self.ctx.pop();
        r
    }

    // ---- the outermost level ----
    fn uniform(&mut self, name: String, t: &Ty, at: u32) {
        if let B::S(s) = &t.b {
            for i in 0..t.n.max(1) { let mut o = at + i * t.one() as u32; let p = if t.n > 0 { format!("{name}[{i}]") } else { name.clone() }; for f in &s.f { self.uniform(format!("{p}.{}", f.0), &f.1, o); o += f.1.size() as u32; } }
            return;
        }
        self.all.push(Uniform { name, ty: t.clone(), at });
    }
    fn fields(&mut self, name: &str, t: &Ty, off: u32, row: bool, out: &mut Vec<UField>) {
        let st = if t.n > 0 { std140(t, row).0 / t.n } else { 0 };
        if let B::S(s) = &t.b { for i in 0..t.n.max(1) { let p = if t.n > 0 { format!("{name}[{i}]") } else { name.to_string() }; for (k, f) in s.f.iter().enumerate() { self.fields(&format!("{p}.{}", f.0), &f.1, off + i * st + field140(s, k, row), row, out); } } return; }
        out.push(UField { name: name.into(), ty: t.clone(), off, stride: st, mstride: if t.c > 1 { 16 } else { 0 }, row });
    }
    fn global(&mut self, d: &D) -> Res<()> {
        let t = self.spec(&d.ty)?;
        let store = d.q.store;
        for (n, a, x) in &d.names {
            if n.starts_with("gl_") { continue; } // told again, to give a precision or size
            let input = store == Store::Attribute || store == Store::In || store == Store::Varying && self.frag;
            let output = store == Store::Out || store == Store::Varying && !self.frag;
            if !(input || output || store == Store::Uniform) { let one = D { q: Q { store, ..Default::default() }, ty: Spec { b: Named::Ty(t.of()), arr: None, line: d.line }, names: vec![], line: d.line }; let _ = &one; let init = match x { Some(x) => Some(self.rv(x)?), None => None }; let t = if a.is_some() { self.arr(&t, a, d.line, init.as_ref().map(|r| r.ty.n))? } else if matches!(d.ty.arr, Some(None)) { Ty { n: init.as_ref().map_or(0, |r| r.ty.n), ..t.clone() } } else { t.clone() }; let init = match init { Some(r) => { let r = self.like(r, &t.b); if r.ty != t { return fail(d.line, format!("'=' : cannot convert from '{}' to '{}'", r.ty.name(), t.name())); } Some(r.v) } None => None }; self.declare(n.clone(), t, if store == Store::Const { Kind::Ro } else { Kind::Rw }, init, d.line)?; continue; }
            let t = self.arr(&t, a, d.line, None)?;
            let loc = match &d.q.loc { Some(x) => { let r = self.rv(x)?; self.b.value(r.v[0]).map_or(-1, |v| v as i32) } None => -1 };
            if store == Store::Uniform {
                let at = self.used.len() as u32;
                self.used.resize(at as usize + t.size(), false);
                self.uniform(n.to_string(), &t, at);
                self.declare(n.clone(), t, Kind::Uni(at), None, d.line)?;
            } else if input {
                let at = self.b.s.nin;
                self.b.s.nin += t.size() as u32;
                let v = (0..t.size() as u32).map(|i| self.b.n(O::In, NO, NO, NO, at + i)).collect();
                let flat = d.q.flat || !matches!(t.b, B::F | B::S(_));
                self.io_in.push((Io { name: n.clone(), ty: t.clone(), flat, loc, at }, false));
                // old drivers let shaders write to their attributes
                self.declare(n.clone(), t, Kind::Rw, Some(v), d.line)?;
            } else {
                let at = self.declare(n.clone(), t.clone(), Kind::Rw, None, d.line)?;
                self.io_out.push((Io { name: n.clone(), ty: t, flat: d.q.flat, loc, at: 0 }, at));
            }
        }
        Ok(())
    }
    fn block(&mut self, k: &Block) -> Res<()> {
        let (mut off, mut f) = (0u32, vec![]);
        for d in &k.f {
            let t = self.spec(&d.ty)?;
            for (n, a, _) in &d.names { let t = self.arr(&t, a, d.line, None)?; let row = d.q.row || k.q.row; let (z, al) = std140(&t, row); off = (off + al - 1) / al * al; f.push((n.clone(), t, off, row)); off += z; }
        }
        let size = (off + 15) & !15;
        let first = self.blocks.len() as u32;
        let n = match &k.inst { Some((_, a @ Some(_))) => self.arr(&Ty::new(B::F, 1), a, k.line, None)?.n, _ => 0 };
        let binding = match &k.q.binding { Some(x) => { let r = self.rv(x)?; self.b.value(r.v[0]).unwrap_or(0) } None => 0 };
        for i in 0..n.max(1) {
            // the names that the application sees go down to the last member; those inside of the shader are the members of the block
            let mut list = vec![];
            for (n, t, o, row) in &f { list.push(UField { name: n.to_string(), ty: t.clone(), off: *o, stride: 0, mstride: 0, row: *row }); }
            self.blocks.push(UBlock { name: if n > 0 { format!("{}[{i}]", k.name) } else { k.name.to_string() }, size, n: k.inst.is_some() as u32, f: list, binding: binding + i });
        }
        match &k.inst { Some((name, _)) => { self.declare(name.clone(), Ty { b: B::Void, c: 1, r: 1, n }, Kind::Inst(first), None, k.line)?; } None => for (n, t, o, row) in f { self.declare(n, t, Kind::Ubo(first, o, row), None, k.line)?; } }
        Ok(())
    }
}
/// Read a shader.
pub fn lower(top: &[Top], es3: bool, frag: bool, lim: &Limits) -> Result<Stage, Err> {
    let mut l = L { b: Build::new(), vars: vec![HashMap::new()], types: vec![HashMap::new()], funs: HashMap::new(), frag, es3, ctx: vec![], base: 0, ret: NO, val: (Ty::new(B::Void, 0), 0), deep: 0, used: vec![], all: vec![], io_in: vec![], io_out: vec![], blocks: vec![], bufs: lim.draw_bufs, trial: 0 };
    l.b.s.depth = NO;
    let v4 = Ty::new(B::F, 4);
    let bufs = lim.draw_bufs;
    let mut own = vec![];
    if frag { if !es3 { own.push(("gl_FragColor", v4.clone())); own.push(("gl_FragData", Ty { n: bufs, ..v4.clone() })); } own.push(("gl_FragDepth", Ty::new(B::F, 1))); own.push(("gl_FragDepthEXT", Ty::new(B::F, 1))); } else { own.push(("gl_Position", v4.clone())); own.push(("gl_PointSize", Ty::new(B::F, 1))); }
    let mut at = HashMap::new();
    for (n, t) in own { let k = l.declare(n.into(), t, Kind::Rw, None, 0)?; at.insert(n, k); }
    // told apart from zeros that a shader writes
    let mark = l.b.log.len();
    let range = [0f32, 1., 1.].map(|v| l.b.fl(v)).to_vec();
    let rt = Ty { b: B::S(Rc::new(Struct { name: "gl_DepthRangeParameters".into(), f: ["near", "far", "diff"].iter().map(|n| ((*n).into(), Ty::new(B::F, 1))).collect() })), c: 1, r: 1, n: 0 };
    l.declare("gl_DepthRange".into(), rt, Kind::Ro, Some(range), 0)?;
    let mut main = None;
    for t in top {
        match t {
            Top::Decl(d) => l.global(d)?,
            Top::Block(k) => l.block(k)?,
            Top::Fun(f) => { if &*f.name == "main" && !f.proto { main = Some(f.clone()); } else { l.funs.entry(f.name.clone()).or_default().push(f.clone()); } }
        }
    }
    let main = match main { Some(m) => m, None => return fail(0, "Missing main()") };
    let ret = l.b.var(1);
    l.ret = ret;
    l.scope(|l| l.stmts(&main.body))?;
    let wrote = |l: &L, k: u32| l.b.log[mark..].iter().any(|x| x.0 == k);
    let get = |l: &L, k: u32| l.b.cur[k as usize];
    if frag {
        for n in ["gl_FragDepth", "gl_FragDepthEXT"] { if wrote(&l, at[n]) { l.b.s.depth = get(&l, at[n]); } }
        if !es3 {
            let data = (0..bufs * 4).any(|i| wrote(&l, at["gl_FragData"] + i));
            let (n, k) = if data { (bufs, at["gl_FragData"]) } else { (1, at["gl_FragColor"]) };
            for i in 0..n { if data && !(0..4).any(|c| wrote(&l, k + i * 4 + c)) { continue; } let o = l.b.s.out.len() as u32; for c in 0..4 { let v = get(&l, k + i * 4 + c); l.b.s.out.push(v); } l.b.s.outs.push(Io { name: if data { "gl_FragData" } else { "gl_FragColor" }.into(), ty: v4.clone(), flat: false, loc: i as i32, at: o }); }
        }
    } else {
        l.b.s.pos = [0, 1, 2, 3].map(|i| get(&l, at["gl_Position"] + i));
        l.b.s.psize = if wrote(&l, at["gl_PointSize"]) { get(&l, at["gl_PointSize"]) } else { l.b.fl(1.) };
    }
    for (mut o, k) in std::mem::take(&mut l.io_out) { o.at = l.b.s.out.len() as u32; for i in 0..o.ty.size() as u32 { let v = get(&l, k + i); l.b.s.out.push(v); } l.b.s.outs.push(o); }
    // the names of members of blocks as the application asks for them
    let blocks = std::mem::take(&mut l.blocks);
    for b in blocks {
        let mut f = vec![];
        let p = if b.n > 0 { format!("{}.", b.name.split('[').next().unwrap()) } else { String::new() };
        for m in &b.f { l.fields(&format!("{p}{}", m.name), &m.ty, m.off, m.row, &mut f); }
        l.b.s.blocks.push(UBlock { f, ..b });
    }
    let used = &l.used;
    l.b.s.uniforms = std::mem::take(&mut l.all).into_iter().filter(|u| (0..u.ty.size()).any(|i| used[u.at as usize + i])).collect();
    l.b.s.nuni = used.len() as u32;
    l.b.s.ins = l.io_in.into_iter().map(|x| x.0).collect();
    l.b.s.es3 = es3;
    if frag && l.b.s.outs.len() == 1 && l.b.s.out.len() == 4 && l.b.s.depth == NO && !l.b.s.kills { let o = [0, 1, 2, 3].map(|i| l.b.s.out[i]); l.b.s.form = form(&mut l.b, o); if l.b.s.form.is_none() { l.b.s.picks = picks(&mut l.b, o); } }
    Ok(l.b.s)
}
/// Most shaders multiply a colour of a picture with others and that is it. Is this one of them?
/// (channel, sampling), inputs that are multiplied with each other, factor, what is added: how a value depends on the picture and on the vertices
type Lin = (Option<(u8, u32, V)>, [V; 2], V, V);
fn lin(b: &mut Build, v: V, deep: u32) -> Option<Lin> {
    let n = b.s.n[v as usize];
    let (none, one, no) = (b.fl(0.), b.fl(1.), [NO; 2]);
    if b.s.u[v as usize] { return Some((None, no, none, v)); }
    if deep > 24 { return None; }
    let same = |x: &Lin| x.0.is_none() && x.1 == no;
    match n.o {
        O::In if n.k < SPECIAL => Some((None, [v, NO], one, none)),
        O::Texel => Some((Some((n.k as u8, b.s.n[n.a as usize].k, v)), no, one, none)),
        O::Neg => { let x = lin(b, n.a, deep + 1)?; Some((x.0, x.1, b.op(O::Neg, x.2), b.op(O::Neg, x.3))) }
        O::Mul => {
            let (x, y) = (lin(b, n.a, deep + 1)?, lin(b, n.b, deep + 1)?);
            if same(&x) { return Some((y.0, y.1, b.op2(O::Mul, y.2, x.3), b.op2(O::Mul, y.3, x.3))); }
            if same(&y) { return Some((x.0, x.1, b.op2(O::Mul, x.2, y.3), b.op2(O::Mul, x.3, y.3))); }
            if x.3 != none || y.3 != none || x.0.is_some() && y.0.is_some() { return None; }
            // the first ones come first, so that the same product is the same
            let mut i: Vec<V> = x.1.into_iter().chain(y.1).filter(|v| *v != NO).collect();
            i.sort();
            if i.len() > 2 { return None; }
            i.resize(2, NO);
            Some((x.0.or(y.0), [i[0], i[1]], b.op2(O::Mul, x.2, y.2), none))
        }
        O::Add | O::Sub => {
            let (x, y) = (lin(b, n.a, deep + 1)?, lin(b, n.b, deep + 1)?);
            if !same(&x) && !same(&y) && (x.0.map(|t| t.2) != y.0.map(|t| t.2) || x.1 != y.1) { return None; }
            let k = if same(&x) { &y } else { &x };
            Some((k.0, k.1, b.op2(n.o, x.2, y.2), b.op2(n.o, x.3, y.3)))
        }
        _ => None,
    }
}
/// What `form` says once one input is known: the one that all comparisons depend on is 0, 1, 2, ... up to the number of pictures, or one that mixes something
/// in is 0 or 1 (a colour that is laid over some pictures and not over the others)
fn picks(b: &mut Build, out: [V; 4]) -> Option<Picks> {
    let (many, nn) = (b.s.tx.len(), b.s.n.len());
    if many > 32 || nn > 4000 { return None; }
    // operands were made before what uses them, but for what loops change
    let leaf = |o: O| matches!(o, O::Const | O::In | O::Uni | O::Phi | O::Tex | O::Texel);
    let (mut live, mut asks) = (vec![false; nn], vec![false; nn]);
    for v in out { live[v as usize] = true; }
    let (mut by, mut ins) = (vec![], vec![]);
    for v in (0..nn).rev() {
        if !live[v] || b.s.u[v] { continue; }
        let n = b.s.n[v];
        if n.o == O::In && n.k < SPECIAL { ins.push(v as V); }
        // what a picture, a place on the screen or a loop says is not the same for a whole triangle
        if leaf(n.o) { if asks[v] { if n.o != O::In || n.k >= SPECIAL { return None; } by.push(v as V); } continue; }
        use O::*;
        let ask = asks[v] || matches!(n.o, Lt | Le | Eq | Ne | ILt | ILe | IEq | INe | ULt | ULe | F2I | F2U);
        for x in [n.a, n.b, n.c] { if x != NO { live[x as usize] = true; asks[x as usize] |= ask; } }
    }
    let int = |b: &Build, v: V| { let k = b.s.n[v as usize].k; b.s.ins.iter().find(|i| k >= i.at && k < i.at + i.ty.size() as u32).map_or(false, |i| matches!(i.ty.b, B::I | B::U)) };
    let of = by.first().map_or(false, |v| int(b, *v));
    let mut know = |by: V, int: bool, x: u32| {
        let known = if int { b.con(x) } else { b.fl(x as f32) };
        let mut now: Vec<V> = (0..nn as V).collect();
        now[by as usize] = known;
        for v in 0..nn {
            if !live[v] || b.s.u[v] || leaf(b.s.n[v].o) { continue; }
            let n = b.s.n[v];
            let to = |x: V| if x == NO { NO } else { now[x as usize] };
            let (p, q, r) = (to(n.a), to(n.b), to(n.c));
            now[v] = b.n(n.o, p, q, r, n.k);
        }
        form(b, out.map(|v| now[v as usize]))
    };
    let r = match by[..] {
        // without comparisons: is there one that does it?
        [] => ins.into_iter().take(16).find_map(|v| { let first = know(v, false, 0).filter(|f| f.tx != NO || many == 0)?; Some((v, false, vec![Some(first), know(v, false, 1)])) }),
        [v] if many > 1 => { let i = of; Some((v, i, (0..many as u32).map(|x| know(v, i, x)).collect())) }
        _ => None,
    };
    let (v, int, form) = r?;
    if form.iter().all(|f| f.is_none()) { return None; }
    Some(Picks { by: b.s.n[v as usize].k, int, form })
}
fn form(b: &mut Build, out: [V; 4]) -> Option<Form> {
    let mut r = Form { tx: NO, u: NO, v: NO, t: [4; 4], vy: [NO; 4], vz: [NO; 4], sh: [NO; 4], ad: [NO; 4], bias: NO };
    let none = b.fl(0.);
    for i in 0..4 {
        let (t, vy, sh, ad) = lin(b, out[i], 0)?;
        if let Some((c, k, _)) = t { if r.tx != NO && r.tx != k { return None; } r.tx = k; r.t[i] = c; }
        // the same for all: as a factor of nothing
        let all = t.is_none() && vy[0] == NO;
        (r.vy[i], r.vz[i], r.sh[i], r.ad[i]) = if all { (NO, NO, ad, none) } else { (vy[0], vy[1], sh, ad) };
    }
    if r.tx != NO {
        let t = &b.s.tx[r.tx as usize];
        r.bias = match t.lod { Lod::Auto => NO, Lod::Bias(l) if b.s.u[l as usize] => l, _ => return None };
        if t.off != [0; 3] || t.texel || t.kind.shadow || t.kind.out != b'f' || !matches!(t.kind.dim, Dim::D2 | Dim::Ext) { return None; }
        for k in 0..2 { let n = b.s.n[t.c[k] as usize]; if n.o != O::In || n.k >= SPECIAL { return None; } }
        (r.u, r.v) = (t.c[0], t.c[1]);
    }
    Some(r)
}
