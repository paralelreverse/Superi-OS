//! The grammar of GLSL ES 1.00 and 3.00: from words to a tree.
use super::lex::*;
use std::collections::HashSet;
use std::rc::Rc;

/// What a variable is made of
#[derive(Clone, PartialEq, Debug)]
pub enum B { Void, F, I, U, Z, Smp(Smp), S(Rc<Struct>) }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dim { D2, D3, Cube, Array, Ext }
/// A sampler: which kind of picture, compared with a reference, and the type of what comes out (f, i or u)
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Smp { pub dim: Dim, pub shadow: bool, pub out: u8 }
#[derive(PartialEq, Debug)]
pub struct Struct { pub name: Rc<str>, pub f: Vec<(Rc<str>, Ty)> }
/// `c` columns (1: no matrix) of `r` rows, `n` of them if it is an array
#[derive(Clone, PartialEq, Debug)]
pub struct Ty { pub b: B, pub c: u8, pub r: u8, pub n: u32 }
impl Ty {
    pub const fn new(b: B, r: u8) -> Ty { Ty { b, c: 1, r, n: 0 } }
    pub fn mat(c: u8, r: u8) -> Ty { Ty { b: B::F, c, r, n: 0 } }
    pub fn of(&self) -> Ty { Ty { n: 0, ..self.clone() } }
    /// Number of 32-bit values; a sampler counts as one
    pub fn size(&self) -> usize { self.one() * self.n.max(1) as usize }
    pub fn one(&self) -> usize { match &self.b { B::Void => 0, B::S(s) => s.f.iter().map(|f| f.1.size()).sum(), _ => self.c as usize * self.r as usize } }
    pub fn scalar(&self) -> bool { self.n == 0 && self.c == 1 && self.r == 1 && !matches!(self.b, B::S(_) | B::Void | B::Smp(_)) }
    pub fn plain(&self) -> bool { self.n == 0 && !matches!(self.b, B::S(_) | B::Void | B::Smp(_)) }
    pub fn name(&self) -> String {
        let s = match &self.b {
            B::Void => "void".into(), B::S(s) => s.name.to_string(),
            B::Smp(s) => format!("{}sampler{}{}", match s.out { b'i' => "i", b'u' => "u", _ => "" }, match s.dim { Dim::D2 => "2D", Dim::D3 => "3D", Dim::Cube => "Cube", Dim::Array => "2DArray", Dim::Ext => "ExternalOES" }, if s.shadow { "Shadow" } else { "" }),
            b if self.c > 1 => { let _ = b; if self.c == self.r { format!("mat{}", self.c) } else { format!("mat{}x{}", self.c, self.r) } }
            b => { let (p, one) = match b { B::F => ("", "float"), B::I => ("i", "int"), B::U => ("u", "uint"), _ => ("b", "bool") }; if self.r == 1 { one.into() } else { format!("{p}vec{}", self.r) } }
        };
        if self.n > 0 { format!("{s}[{}]", self.n) } else { s }
    }
}
/// The types that have a word of their own
pub fn builtin_type(n: &str) -> Option<Ty> {
    let t = |b: B, r: u8| Some(Ty::new(b, r));
    let (b, rest) = match n { "void" => return t(B::Void, 0), "float" => return t(B::F, 1), "int" => return t(B::I, 1), "uint" => return t(B::U, 1), "bool" => return t(B::Z, 1), "samplerExternalOES" => return t(B::Smp(Smp { dim: Dim::Ext, shadow: false, out: b'f' }), 1),
        _ if n.starts_with("vec") => (B::F, &n[3..]), _ if n.starts_with("ivec") => (B::I, &n[4..]), _ if n.starts_with("uvec") => (B::U, &n[4..]), _ if n.starts_with("bvec") => (B::Z, &n[4..]),
        _ if n.starts_with("mat") => { let k = |c: u8| if (b'2'..=b'4').contains(&c) { Some(c - b'0') } else { None }; let r = n[3..].as_bytes(); return match r { [c] => Some(Ty::mat(k(*c)?, k(*c)?)), [c, b'x', r] => Some(Ty::mat(k(*c)?, k(*r)?)), _ => None }; }
        _ => {
            let (out, r) = if let Some(r) = n.strip_prefix("isampler") { (b'i', r) } else if let Some(r) = n.strip_prefix("usampler") { (b'u', r) } else { (b'f', n.strip_prefix("sampler")?) };
            let (r, shadow) = match r.strip_suffix("Shadow") { Some(r) if out == b'f' => (r, true), _ => (r, false) };
            let dim = match r { "2D" => Dim::D2, "3D" if !shadow => Dim::D3, "Cube" => Dim::Cube, "2DArray" => Dim::Array, _ => return None };
            return t(B::Smp(Smp { dim, shadow, out }), 1);
        }
    };
    match rest { "2" => t(b, 2), "3" => t(b, 3), "4" => t(b, 4), _ => None }
}

pub enum E {
    Num(T), Bool(bool), Var(Rc<str>), Un(&'static str, Box<X>), /* before, up */ Inc(bool, bool, Box<X>), Bin(&'static str, Box<X>, Box<X>), Set(&'static str, Box<X>, Box<X>), Cond(Box<X>, Box<X>, Box<X>),
    Call(Rc<str>, Vec<X>), Make(Spec, Vec<X>), Dot(Box<X>, Rc<str>), Idx(Box<X>, Box<X>), Len(Box<X>),
}
pub struct X { pub e: E, pub line: u32 }
pub enum Named { Ty(Ty), Name(Rc<str>), Def(Rc<str>, Vec<D>) }
/// An array has a size or, `Some(None)`, takes it from its contents
pub type Arr = Option<Option<Box<X>>>;
pub struct Spec { pub b: Named, pub arr: Arr, pub line: u32 }
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Store { #[default] None, Const, Attribute, Varying, Uniform, In, Out, Inout }
#[derive(Default)]
pub struct Q { pub store: Store, pub flat: bool, pub loc: Option<Box<X>>, pub binding: Option<Box<X>>, pub row: bool, pub invariant: bool }
/// A declaration: one type, several names
pub struct D { pub q: Q, pub ty: Spec, pub names: Vec<(Rc<str>, Arr, Option<X>)>, pub line: u32 }
pub enum S { Decl(D), Do(X), Block(Vec<S>), If(X, Box<S>, Option<Box<S>>), For(Box<S>, Option<X>, Option<X>, Box<S>), While(X, Box<S>), DoWhile(Box<S>, X), Switch(X, Vec<S>), Case(Option<X>, u32), Break(u32), Continue(u32), Return(Option<X>, u32), Discard(u32), Empty }
pub struct Param { pub store: Store, pub ty: Spec, pub name: Rc<str>, pub arr: Arr }
pub struct Fun { pub ret: Spec, pub name: Rc<str>, pub params: Vec<Param>, pub body: Vec<S>, pub proto: bool, pub line: u32 }
pub struct Block { pub name: Rc<str>, pub inst: Option<(Rc<str>, Arr)>, pub q: Q, pub f: Vec<D>, pub line: u32 }
pub enum Top { Decl(D), Fun(Rc<Fun>), Block(Block) }

struct P { v: Vec<Tok>, i: usize, types: HashSet<Rc<str>>, es3: bool, deep: u32 }
type R<X> = Result<X, Err>;
const DEEP: u32 = 200;
impl P {
    fn t(&self) -> &T { &self.v[self.i].t }
    fn nth(&self, k: usize) -> &T { self.v.get(self.i + k).map_or(&T::End, |t| &t.t) }
    fn line(&self) -> u32 { self.v[self.i].line }
    fn show(&self) -> String { match self.t() { T::Id(s) => s.to_string(), T::P(s) => s.to_string(), T::I(n) => n.to_string(), T::U(n) => format!("{n}u"), T::F(n) => n.to_string(), T::End => "end of the source".into() } }
    fn next(&mut self) -> T { let t = self.v[self.i].t.clone(); if self.i + 1 < self.v.len() { self.i += 1; } t }
    fn is(&self, p: &str) -> bool { matches!(self.t(), T::P(q) if *q == p) }
    fn at(&mut self, p: &str) -> bool { if self.is(p) { self.i += 1; true } else { false } }
    fn need(&mut self, p: &str) -> R<()> { if self.at(p) { Ok(()) } else { fail(self.line(), format!("'{}' : syntax error, expected '{p}'", self.show())) } }
    fn word(&self, w: &str) -> bool { matches!(self.t(), T::Id(s) if &**s == w) }
    fn at_word(&mut self, w: &str) -> bool { if self.word(w) { self.i += 1; true } else { false } }
    fn name(&mut self) -> R<Rc<str>> { match self.t() { T::Id(s) => { let s = s.clone(); if builtin_type(&s).is_some() { return fail(self.line(), format!("'{s}' : syntax error")); } self.i += 1; Ok(s) } _ => fail(self.line(), format!("'{}' : syntax error, expected a name", self.show())) } }
    fn is_type(&self, k: usize) -> bool { matches!(self.nth(k), T::Id(s) if &**s == "struct" || self.types.contains(s) || builtin_type(s).is_some()) }
    fn arr(&mut self) -> R<Arr> { if !self.at("[") { return Ok(None); } if self.at("]") { return Ok(Some(None)); } let x = self.expr()?; self.need("]")?; Ok(Some(Some(Box::new(x)))) }
    fn spec(&mut self) -> R<Spec> {
        let line = self.line();
        self.precision();
        let b = if self.at_word("struct") {
            let n = if self.is("{") { "".into() } else { self.name()? };
            if !n.is_empty() { self.types.insert(n.clone()); }
            self.need("{")?;
            let f = self.fields()?;
            Named::Def(n, f)
        } else {
            match self.next() { T::Id(s) => match builtin_type(&s) { Some(t) => Named::Ty(t), None if self.types.contains(&s) => Named::Name(s), None => { self.i -= 1; return fail(line, format!("'{s}' : unknown type")); } }, _ => { self.i -= 1; return fail(line, format!("'{}' : syntax error, expected a type", self.show())); } }
        };
        let arr = self.arr()?;
        Ok(Spec { b, arr, line })
    }
    fn fields(&mut self) -> R<Vec<D>> {
        let mut f = vec![];
        while !self.at("}") {
            let line = self.line();
            let q = self.quals()?;
            let ty = self.spec()?;
            let mut names = vec![];
            loop { let n = self.name()?; let a = self.arr()?; names.push((n, a, None)); if !self.at(",") { break; } }
            self.need(";")?;
            f.push(D { q, ty, names, line });
        }
        Ok(f)
    }
    fn precision(&mut self) -> bool { self.at_word("highp") || self.at_word("mediump") || self.at_word("lowp") }
    fn quals(&mut self) -> R<Q> {
        let mut q = Q::default();
        loop {
            if self.precision() { continue; }
            let s = match self.t() { T::Id(s) => s.clone(), _ => break };
            match &*s {
                "const" => { if q.store == Store::None { q.store = Store::Const; } }
                "attribute" if !self.es3 => q.store = Store::Attribute,
                "varying" if !self.es3 => q.store = Store::Varying,
                "uniform" => q.store = Store::Uniform,
                "in" => q.store = if q.store == Store::Out { Store::Inout } else { Store::In },
                "out" => q.store = Store::Out,
                "inout" => q.store = Store::Inout,
                "flat" => q.flat = true,
                "smooth" | "centroid" | "sample" if self.es3 => {}
                "invariant" => q.invariant = true,
                "layout" => {
                    self.i += 1;
                    self.need("(")?;
                    loop {
                        let n = match self.next() { T::Id(n) => n, _ => return fail(self.line(), "'layout' : syntax error") };
                        let x = if self.at("=") { Some(Box::new(self.cond()?)) } else { None };
                        match &*n { "location" => q.loc = x, "binding" => q.binding = x, "row_major" => q.row = true, "column_major" => q.row = false, _ => {} }
                        if !self.at(",") { break; }
                    }
                    self.need(")")?;
                    continue;
                }
                _ => break,
            }
            self.i += 1;
        }
        Ok(q)
    }
    fn decl(&mut self, q: Q, ty: Spec, line: u32) -> R<D> {
        let mut names = vec![];
        if !self.is(";") {
            loop {
                let n = self.name()?;
                let a = self.arr()?;
                let init = if self.at("=") { Some(self.init()?) } else { None };
                names.push((n, a, init));
                if !self.at(",") { break; }
            }
        }
        self.need(";")?;
        Ok(D { q, ty, names, line })
    }
    fn init(&mut self) -> R<X> { self.set() }

    // ---- expressions ----
    fn x(e: E, line: u32) -> X { X { e, line } }
    pub fn expr(&mut self) -> R<X> {
        let mut a = self.set()?;
        while self.is(",") { let l = self.line(); self.i += 1; let b = self.set()?; a = Self::x(E::Bin(",", Box::new(a), Box::new(b)), l); }
        Ok(a)
    }
    fn set(&mut self) -> R<X> {
        self.deep += 1;
        if self.deep > DEEP { return fail(self.line(), "expression too deep"); }
        let a = self.cond()?;
        let l = self.line();
        let o = match self.t() { T::P(o @ ("=" | "+=" | "-=" | "*=" | "/=" | "%=" | "<<=" | ">>=" | "&=" | "^=" | "|=")) => *o, _ => { self.deep -= 1; return Ok(a); } };
        self.i += 1;
        let b = self.set()?;
        self.deep -= 1;
        Ok(Self::x(E::Set(&o[..o.len() - 1], Box::new(a), Box::new(b)), l))
    }
    fn cond(&mut self) -> R<X> {
        let c = self.bin(0)?;
        if !self.is("?") { return Ok(c); }
        let l = self.line();
        self.i += 1;
        let a = self.expr()?;
        self.need(":")?;
        let b = self.set()?;
        Ok(Self::x(E::Cond(Box::new(c), Box::new(a), Box::new(b)), l))
    }
    fn bin(&mut self, least: u8) -> R<X> {
        let mut a = self.unary()?;
        loop {
            let (o, p) = match self.t() { T::P(o) => (*o, match *o { "*" | "/" | "%" => 11, "+" | "-" => 10, "<<" | ">>" => 9, "<" | ">" | "<=" | ">=" => 8, "==" | "!=" => 7, "&" => 6, "^" => 5, "|" => 4, "&&" => 3, "^^" => 2, "||" => 1, _ => 0 }), _ => return Ok(a) };
            if p == 0 || p <= least { return Ok(a); }
            let l = self.line();
            self.i += 1;
            let b = self.bin(p)?;
            a = Self::x(E::Bin(o, Box::new(a), Box::new(b)), l);
        }
    }
    fn unary(&mut self) -> R<X> {
        let l = self.line();
        self.deep += 1;
        if self.deep > DEEP { return fail(l, "expression too deep"); }
        let r = match self.t() {
            T::P(o @ ("+" | "-" | "!" | "~")) => { let o = *o; self.i += 1; let a = self.unary()?; Self::x(E::Un(o, Box::new(a)), l) }
            T::P(o @ ("++" | "--")) => { let up = *o == "++"; self.i += 1; let a = self.unary()?; Self::x(E::Inc(true, up, Box::new(a)), l) }
            _ => self.post()?,
        };
        self.deep -= 1;
        Ok(r)
    }
    fn args(&mut self) -> R<Vec<X>> {
        let mut v = vec![];
        if self.at(")") { return Ok(v); }
        if self.word("void") && self.nth(1) == &T::P(")") { self.i += 2; return Ok(v); }
        loop { v.push(self.set()?); if !self.at(",") { break; } }
        self.need(")")?;
        Ok(v)
    }
    fn post(&mut self) -> R<X> {
        let l = self.line();
        let mut a = match self.t().clone() {
            T::I(_) | T::U(_) | T::F(_) => { let t = self.next(); Self::x(E::Num(t), l) }
            T::P("(") => { self.i += 1; let x = self.expr()?; self.need(")")?; x }
            T::Id(s) => {
                if &*s == "true" || &*s == "false" { self.i += 1; Self::x(E::Bool(&*s == "true"), l) }
                else if self.is_type(0) && !(self.types.contains(&s) && !matches!(self.nth(1), T::P("(" | "["))) { let t = self.spec()?; self.need("(")?; let v = self.args()?; Self::x(E::Make(t, v), l) }
                else { self.i += 1; if self.at("(") { let v = self.args()?; Self::x(E::Call(s, v), l) } else { Self::x(E::Var(s), l) } }
            }
            _ => return fail(l, format!("'{}' : syntax error", self.show())),
        };
        loop {
            let l = self.line();
            if self.at("[") { let i = self.expr()?; self.need("]")?; a = Self::x(E::Idx(Box::new(a), Box::new(i)), l); }
            else if self.at(".") {
                let n = match self.next() { T::Id(n) => n, _ => return fail(l, "'.' : syntax error") };
                if &*n == "length" && self.at("(") { self.need(")")?; a = Self::x(E::Len(Box::new(a)), l); } else { a = Self::x(E::Dot(Box::new(a), n), l); }
            }
            else if self.is("++") || self.is("--") { let up = self.is("++"); self.i += 1; a = Self::x(E::Inc(false, up, Box::new(a)), l); }
            else { return Ok(a); }
        }
    }

    // ---- statements ----
    /// Does a declaration start here?
    fn declares(&self) -> bool {
        match self.t() {
            T::Id(s) => match &**s {
                "const" | "highp" | "mediump" | "lowp" | "struct" | "uniform" | "in" | "out" | "flat" | "invariant" | "layout" | "attribute" | "varying" => true,
                _ if self.is_type(0) => match self.nth(1) { T::Id(_) => true, T::P("[") => { let (mut k, mut d) = (1, 0); loop { match self.nth(k) { T::P("[") => d += 1, T::P("]") => { d -= 1; if d == 0 { break; } } T::End => return false, _ => {} } k += 1; } !matches!(self.nth(k + 1), T::P("(")) } _ => false },
                _ => false,
            },
            _ => false,
        }
    }
    fn block(&mut self) -> R<Vec<S>> { let mut v = vec![]; while !self.at("}") { if *self.t() == T::End { return fail(self.line(), "syntax error, unexpected end"); } v.push(self.stmt()?); } Ok(v) }
    fn stmt(&mut self) -> R<S> {
        self.deep += 1;
        if self.deep > DEEP { return fail(self.line(), "statements too deep"); }
        let r = self.stmt_();
        self.deep -= 1;
        r
    }
    fn stmt_(&mut self) -> R<S> {
        let l = self.line();
        if self.at("{") { return Ok(S::Block(self.block()?)); }
        if self.at(";") { return Ok(S::Empty); }
        if self.word("precision") { self.i += 1; self.precision(); self.next(); self.need(";")?; return Ok(S::Empty); }
        if self.declares() { let q = self.quals()?; let t = self.spec()?; return Ok(S::Decl(self.decl(q, t, l)?)); }
        let w = match self.t() { T::Id(s) => s.clone(), _ => "".into() };
        Ok(match &*w {
            "if" => { self.i += 1; self.need("(")?; let c = self.expr()?; self.need(")")?; let a = self.stmt()?; let b = if self.at_word("else") { Some(Box::new(self.stmt()?)) } else { None }; S::If(c, Box::new(a), b) }
            "for" => {
                self.i += 1;
                self.need("(")?;
                let init = self.stmt()?;
                let c = if self.is(";") { None } else if self.declares() { return fail(l, "'for' : a declaration as condition is not supported") } else { Some(self.expr()?) };
                self.need(";")?;
                let s = if self.is(")") { None } else { Some(self.expr()?) };
                self.need(")")?;
                S::For(Box::new(init), c, s, Box::new(self.stmt()?))
            }
            "while" => { self.i += 1; self.need("(")?; let c = self.expr()?; self.need(")")?; S::While(c, Box::new(self.stmt()?)) }
            "do" => { self.i += 1; let b = self.stmt()?; if !self.at_word("while") { return fail(self.line(), "'do' : expected 'while'"); } self.need("(")?; let c = self.expr()?; self.need(")")?; self.need(";")?; S::DoWhile(Box::new(b), c) }
            "switch" if self.es3 => { self.i += 1; self.need("(")?; let c = self.expr()?; self.need(")")?; self.need("{")?; S::Switch(c, self.block()?) }
            "case" if self.es3 => { self.i += 1; let c = self.expr()?; self.need(":")?; S::Case(Some(c), l) }
            "default" if self.es3 => { self.i += 1; self.need(":")?; S::Case(None, l) }
            "break" => { self.i += 1; self.need(";")?; S::Break(l) }
            "continue" => { self.i += 1; self.need(";")?; S::Continue(l) }
            "discard" => { self.i += 1; self.need(";")?; S::Discard(l) }
            "return" => { self.i += 1; let x = if self.is(";") { None } else { Some(self.expr()?) }; self.need(";")?; S::Return(x, l) }
            _ => { let x = self.expr()?; self.need(";")?; S::Do(x) }
        })
    }
    fn top(&mut self) -> R<Vec<Top>> {
        let mut out = vec![];
        while *self.t() != T::End {
            let line = self.line();
            if self.at(";") { continue; }
            if self.at_word("precision") { self.precision(); match self.next() { T::Id(s) if builtin_type(&s).is_some() => {} _ => return fail(line, "'precision' : syntax error") } self.need(";")?; continue; }
            // invariant gl_Position;
            if self.word("invariant") && matches!(self.nth(1), T::Id(n) if builtin_type(n).is_none() && !matches!(&**n, "varying" | "in" | "out" | "centroid" | "flat" | "smooth" | "highp" | "mediump" | "lowp" | "uniform") && !self.types.contains(n)) { while !self.at(";") { if *self.t() == T::End { break; } self.i += 1; } continue; }
            let q = self.quals()?;
            if self.at(";") { continue; } // layout(std140) uniform;
            // uniform Name { ... } name;
            if matches!(q.store, Store::Uniform | Store::In | Store::Out) && matches!(self.t(), T::Id(_)) && matches!(self.nth(1), T::P("{")) && !self.word("struct") {
                let name = self.name()?;
                if q.store != Store::Uniform { return fail(line, format!("'{name}' : blocks of varyings are not supported")); }
                self.need("{")?;
                let f = self.fields()?;
                let inst = if self.is(";") { None } else { let n = self.name()?; Some((n, self.arr()?)) };
                self.need(";")?;
                out.push(Top::Block(Block { name, inst, q, f, line }));
                continue;
            }
            let ty = self.spec()?;
            if matches!(self.t(), T::Id(_)) && matches!(self.nth(1), T::P("(")) {
                let name = self.name()?;
                self.need("(")?;
                let mut params = vec![];
                if !self.at(")") {
                    if self.word("void") && self.nth(1) == &T::P(")") { self.i += 2; } else {
                        loop {
                            let q = self.quals()?;
                            let ty = self.spec()?;
                            let name = if matches!(self.t(), T::Id(_)) { self.name()? } else { "".into() };
                            let arr = self.arr()?;
                            params.push(Param { store: q.store, ty, name, arr });
                            if !self.at(",") { break; }
                        }
                        self.need(")")?;
                    }
                }
                let proto = self.at(";");
                let body = if proto { vec![] } else { self.need("{")?; self.block()? };
                out.push(Top::Fun(Rc::new(Fun { ret: ty, name, params, body, proto, line })));
                continue;
            }
            out.push(Top::Decl(self.decl(q, ty, line)?));
        }
        Ok(out)
    }
}
pub fn parse(s: Source) -> Result<Vec<Top>, Err> { let es3 = s.version >= 300; P { v: s.toks, i: 0, types: HashSet::new(), es3, deep: 0 }.top() }
