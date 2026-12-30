//! From DEX to x86-64, one method at a time.
//!
//! What a method keeps in its registers stays in registers of this machine as long as there is room. It goes to the frame only when somebody
//! else may look there: before calls, when the room is needed, and on the ways out. A state (`St`) says where everything is. A place that can
//! be reached in several ways has a state of its own, and whoever goes there arranges things as it says. The ways out are data, not code: a
//! list of what the frame still lacks, which `land` (mod.rs) reads if somebody takes one.
//!
//! In the better kind of translation small methods lie inside of those that call them. Their registers have numbers as if their frame were there,
//! behind that of the caller, and so do their places in memory. The frame itself is only written when somebody may look at it.
use super::*;
use crate::dex::*;
use super::kept::{self, Kind};
use crate::regmap::{each, insn_len, targets, Flow};
use std::rc::Rc;

pub struct Made { pub code: Vec<u8>, /* number of an instruction << 18 | where its code is */ pub ways: Vec<u32>, /* number of a call << 16 | its cell */ pub sites: Vec<u32>, /* all cells */ pub cells: Vec<u16>, pub more: More, pub cold: u32, pub ins: u32, /* for tests: where each instruction begins */ pub marks: Vec<(u32, u32)> }

const ABOVE: u8 = crate::a64::jit::x86::A;
const LESS: u8 = crate::a64::jit::x86::L;
/// Registers for values, by number: 0 to 7 are these, 8 to 21 are xmm2 to xmm15. The first six of each kind bring arguments.
pub const GP: [u8; 8] = [RSI, RDI, 8, 9, 10, 11, RBP, 12];
const ORDER: [u8; 22] = [6, 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21];
/// For a moment: rax and xmm0
const TMP: u8 = 30;
const TMPX: u8 = 31;
/// The number that this machine knows a register by
fn n(r: u8) -> u8 { match r { 0..=7 => GP[r as usize], 8..=21 => r - 6, TMP => RAX, _ => 0 } }
fn isx(r: u8) -> bool { r > 7 && r != TMP }
fn numb(m: u8) -> u8 { GP.iter().position(|x| *x == m).unwrap() as u8 }

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum At { R(u8), K(i64) }
use At::*;
/// A value that is in a register, or known: that of register v of the method, or of v and the next one. `dirty`: the frame does not have it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
struct Ent { v: u16, wide: bool, dirty: bool, at: At }
impl Ent { fn hits(&self, v: u16, wide: bool) -> bool { self.v <= v + wide as u16 && v <= self.v + self.wide as u16 } }
/// Where things are at some place in the code. What is not here is in the frame, or nobody needs it.
#[derive(Clone, Default, Debug)]
struct St {
    e: Vec<Ent>,
    /// registers that cannot be null, and those with an object of exactly this class
    solid: Vec<u16>, exact: Vec<(u16, ClassId)>,
    /// what the frames say already, three bits for each method, the outermost first. 1: which method it is, 2: where the next frame begins, 4: where the
    /// method is called whose code lies in here
    head: u32,
}
impl St {
    fn busy(&self) -> u32 { self.e.iter().fold(0, |b, e| match e.at { R(r) => b | 1 << r, _ => b }) }
    /// Forget what this register had.
    fn kill(&mut self, v: u16, wide: bool) {
        let z = v + wide as u16;
        self.e.retain(|e| !e.hits(v, wide));
        self.solid.retain(|x| *x != v && *x != z);
        self.exact.retain(|x| x.0 != v && x.0 != z);
    }
}

/// Four bytes that say how far it is: from their end, or from a table
#[derive(Clone, Copy)]
enum Jump { Rel(usize), Tab(usize, usize) }
use Jump::*;
/// Somebody who goes to a block further on. `sure`: always, when he comes to this place.
/// Without jumps it is the interpreter: it has taken over somewhere before, and may go on in the code behind the next call.
struct Edge { s: St, j: Vec<Jump>, sure: bool }
/// Somebody who has something to do on the way to a place: this goes to the frame, that to other registers, and then to `at`
struct Late { j: Vec<Jump>, out: Vec<Ent>, to: Vec<(u8, From, bool)>, at: usize }
#[derive(Clone, Copy, PartialEq)]
enum From { R(u8), K(i64), M(u16) }
/// An operand as DEX has it, and as this machine wants it
#[derive(Clone, Copy)]
enum Y { V(u32), I(i64) }
#[derive(Clone, Copy)]
enum Op { Rm(Rm), I(i32) }
enum Xop { Rm(Rm), K(i64) }
/// What happens rarely lies behind everything else: a jump from j leads there, and it goes on at `back`.
struct Slow { j: usize, back: usize, what: What }
enum What { Obj(u8, u32), Miss(u32, u32), Cast(u32, u32), Inst(u8, u32), Big(u8, usize), Arr { d: u8, c: u32, n: Op, x: u32 }, Fits { a: u8, v: u8, site: u32, x: u32 }, Lock(u8, u32), Unlock(u8, u32), Hash(u8) }

/// How a loop uses a register of the method: how often, as what kind of number, does it write it, does it read it before its first call?
struct Use { v: u16, wide: bool, n: u32, x: u32, g: u32, written: bool, early: bool, odd: bool }
struct Loop { uses: Vec<Use>, call: bool, homes: Vec<(u16, u8)>, last: usize }

/// A method, and how far we are with it
struct Lv {
    m: MethodId, dex: &'static Dex, c: &'static [u16], nr: u32, ins: u32, base: u32, flow: Flow,
    /// what can only end with an exception is left to the interpreter
    cold: Vec<bool>,
    /// can this block be reached at all?
    seen: Vec<bool>,
    /// the register with `this`, if that is always there
    this: u16,
    /// registers that only one instruction writes, with a constant
    fixed: Vec<Option<(bool, i64)>>,
    /// for each block: where it is (+ 1), what it expects, who goes there, does an exception lead there, is it the head of a loop, which loop is it in?
    label: Vec<u32>, want: Vec<Option<Rc<St>>>, edges: Vec<Vec<Edge>>, hand: Vec<bool>, loops: Vec<Option<Loop>>, inner: Vec<u32>,
    /// does it call anybody?
    calls: bool, count: u32,
    not: (u32, u32),
    /// If it lies in another one: its number, where the result goes, who returns with a jump, and what is there at the last return
    id: u16, to: Option<(u16, bool)>, rets: Vec<Edge>, fall: Option<St>,
}
/// A method while the code of one that it calls is made, inside of it
struct Up { lv: Lv, ps: Vec<u32>, sets: Vec<u64>, n: usize, pc: u32, b: usize, /* what it needs when that is done, or throws */ keep: Vec<u64> }
/// So long may the code of a method be that lies in another one, in one that does so itself, and so on; and all of them together
const SMALL: [usize; 4] = [48, 40, 32, 24];
const ALL: usize = 500;

struct Gen<'a> {
    a: Asm, vm: &'a mut Vm, st: Stubs,
    s: St, live: bool,
    /// registers that the instruction at hand uses
    pin: u32,
    lv: Lv,
    /// The methods around the one at hand, the outermost first
    up: Vec<Up>, more: More, extra: usize, hot: bool,
    /// methods that cannot lie in here
    nope: Vec<MethodId>,
    /// the cells of calls, and of which method and instruction they are
    cells: Vec<(MethodId, u32, u32)>, sites: Vec<u32>,
    /// The block at hand: its instructions, what is needed before each of them, and how many of them are done, with the one at hand
    ps: Vec<u32>, sets: Vec<u64>, n: usize, pc: u32, b: usize,
    snaps: Map<(u16, Vec<Ent>), u32>, exits: Map<(u32, u32), u32>, outs: Vec<(Vec<Jump>, u32)>,
    late: Vec<Late>, backs: Vec<(St, usize, Vec<Jump>)>, slow: Vec<Slow>, wayst: Vec<(u32, usize)>, ways: Vec<u32>, pool: Vec<(usize, u64, bool)>,
    cold: u32, marks: Vec<(u32, u32)>,
    /// loops for whose beginning too much was taken for granted
    weak: Vec<u32>, tired: bool, again: bool,
    /// the instructions that gave away the registers
    loud: Vec<u32>,
}

fn m(v: u16) -> Mem { at(RBX, v as i32 * 4) }
/// The memory at an object of the Java heap whose address is in a register
fn hp(r: u8, d: u32) -> Mem { idx(13, r, 0, d as i32) }
/// Does an instruction read, does it write numbers with a point?
fn point(op: u8) -> (bool, bool) {
    match op { 0x2d..=0x30 | 0x87 | 0x88 | 0x8a | 0x8b => (true, false), 0x82 | 0x83 | 0x85 | 0x86 => (false, true), 0x7f | 0x80 | 0x89 | 0x8c | 0xa6..=0xaf | 0xc6..=0xcf => (true, true), _ => (false, false) }
}
/// Does it need a function that takes all registers?
fn calls(op: u8) -> bool { matches!(op, 0x24..=0x26 | 0x6e..=0x72 | 0x74..=0x78 | 0xaa | 0xaf | 0xca | 0xcf) }
fn constant(c: &[u16], p: usize) -> Option<(u32, bool, i64)> {
    let (i, u) = (c[p], |k: usize| c[p + k] as u64);
    let aa = (i >> 8) as u32;
    Some(match i as u8 {
        0x12 => (aa & 15, false, (i as i16 >> 12) as i64),
        0x13 => (aa, false, u(1) as i16 as i64),
        0x14 => (aa, false, (u(1) | u(2) << 16) as i32 as i64),
        0x15 => (aa, false, (u(1) << 16) as i32 as i64),
        0x16 => (aa, true, u(1) as i16 as i64),
        0x17 => (aa, true, (u(1) | u(2) << 16) as i32 as i64),
        0x18 => (aa, true, (u(1) | u(2) << 16 | u(3) << 32 | u(4) << 48) as i64),
        0x19 => (aa, true, (u(1) << 48) as i64),
        _ => return None,
    })
}

/// `quiet`: calls that turned out to be done in place
fn level(vm: &mut Vm, m: MethodId, base: u32, quiet: &[u32]) -> Option<Lv> {
    let inner = base != 0;
    let x = vm.mth(m);
    let dex = vm.dex(x.dex as u32);
    dex.need_code(x.code);
    let ci = dex.code(x.code);
    if ci.insns_size > 16000 || ci.insns_size == 0 { return None; }
    let c: &'static [u16] = unsafe { std::slice::from_raw_parts(dex.data.as_ptr().add(ci.insns_off as usize) as *const u16, ci.insns_size as usize) };
    let (nr, ins) = (ci.regs as u32, ci.ins as u32);
    // how often is each register written? The arguments are there from the beginning.
    let mut writes = vec![0u32; nr as usize + 2];
    for v in nr - ins..nr { writes[v as usize] = 1; }
    let (mut tg, mut starts, mut p) = (vec![], vec![], 0);
    while p < c.len() {
        starts.push(p);
        targets(c, p, &mut tg);
        if !matches!(c[p], 0x100 | 0x200 | 0x300) { each(c, p, &mut |v, wide, w| if w && v + 1 < writes.len() { writes[v] += 1; writes[v + 1] += wide as u32; }); }
        p += insn_len(c, p);
    }
    if tg.iter().any(|t| *t >= c.len()) { return None; }
    let mut fixed = vec![None; nr as usize + 1];
    for &p in &starts { if let Some((v, wide, k)) = constant(c, p) { let v = v as usize; if v + (wide as usize) < nr as usize && writes[v] == 1 && (!wide || writes[v + 1] == 1) { fixed[v] = Some((wide, k)); } } }
    let mut cold = vec![false; c.len() + 1];
    for &p in starts.iter().rev() {
        let i = c[p];
        let on = |d: i32| d > 0 && cold[((p as i32 + d) as usize).min(c.len())];
        cold[p] = match i as u8 {
            0x27 => true,
            0x00 if i != 0 => false,
            0x0e..=0x11 | 0x2a..=0x2c => false,
            0x28 => on((i as i16 >> 8) as i32),
            0x29 => on(c[p + 1] as i16 as i32),
            0x32..=0x3d => on(c[p + 1] as i16 as i32) && cold[(p + 2).min(c.len())],
            _ => cold[(p + insn_len(c, p)).min(c.len())],
        };
    }
    if cold[0] { return None; }
    // (who only calls on the way to an exception calls nobody here)
    let call = starts.iter().any(|&p| !cold[p] && !matches!(c[p], 0x100 | 0x200 | 0x300) && calls(c[p] as u8) && !quiet.contains(&(p as u32)));
    let flow = Flow::new(vm, m, true).0;
    let nb = flow.at.len() - 1;
    let mut hand = vec![false; nb];
    // the frame of a method inside another one is written before anything can be caught in it, and the interpreter goes on
    if !inner { for t in &flow.tries { for h in &t.2 { hand[flow.num[*h as usize] as usize - 1] = true; } } }
    let (mut seen, mut todo) = (vec![false; nb], (0..nb).filter(|b| hand[*b]).collect::<Vec<_>>());
    todo.push(0);
    while let Some(b) = todo.pop() { if !seen[b] && !cold[flow.at[b] as usize] { seen[b] = true; todo.extend(flow.goes(b).iter().map(|s| *s as usize)); } }
    let (loops, inner) = loops(&flow, c, &seen, base, nr, quiet);
    let this = if x.access() & ACC_STATIC == 0 && ins > 0 && writes[(nr - ins) as usize] == 1 { (base + nr - ins) as u16 } else { u16::MAX };
    Some(Lv { m, dex, c, nr, ins, base, flow, cold, seen, this, fixed, label: vec![0; nb], want: vec![None; nb], edges: (0..nb).map(|_| vec![]).collect(), hand, loops, inner, calls: call, count: starts.len() as u32, not: if cfg!(feature = "trace") { not(vm, m) } else { (0, 0) }, id: 0, to: None, rets: vec![], fall: None })
}

/// The loops of a method, by their first blocks, and for each block the smallest one around it
fn loops(f: &Flow, c: &[u16], seen: &[bool], base: u32, nr: u32, quiet: &[u32]) -> (Vec<Option<Loop>>, Vec<u32>) {
    let nb = seen.len();
    let mut l: Vec<(usize, usize)> = vec![];
    for b in 0..nb { if seen[b] { for s in f.goes(b) { let s = *s as usize; if s <= b { match l.iter_mut().find(|x| x.0 == s) { Some(x) => x.1 = x.1.max(b), None => l.push((s, b)) } } } } }
    // what is jumped back from belongs to it, wherever it lies
    let mut more = l.len() < 200;
    while more { more = false; for i in 0..l.len() { for j in 0..l.len() { if l[j].0 > l[i].0 && l[j].0 <= l[i].1 && l[j].1 > l[i].1 { l[i].1 = l[j].1; more = true; } } } }
    let (mut depth, mut inner) = (vec![0u32; nb], vec![u32::MAX; nb]);
    l.sort_by_key(|x| std::cmp::Reverse(x.1 - x.0));
    for (h, e) in &l { for b in *h..=*e { depth[b] += 1; inner[b] = *h as u32; } }
    let mut out: Vec<Option<Loop>> = (0..nb).map(|_| None).collect();
    let mut work = 0;
    for (h, e) in l {
        let mut lp = Loop { uses: vec![], call: false, homes: vec![], last: e };
        work += f.at[e + 1] - f.at[h];
        if work > 200_000 { lp.call = true; out[h] = Some(lp); continue; }
        let mut place = vec![usize::MAX; nr as usize + 2];
        for b in (h..=e).filter(|b| seen[*b]) {
            let weight = 1u32 << ((depth[b].saturating_sub(depth[h])).min(4) * 3);
            let (mut p, end) = (f.at[b] as usize, f.at[b + 1] as usize);
            while p < end {
                let op = c[p] as u8;
                let (px, pw) = point(op);
                let whole = matches!(op, 0x31..=0x3d | 0x7b..=0x7e | 0x81 | 0x82 | 0x83..=0x86 | 0x8d..=0xa5 | 0xb0..=0xc5 | 0xd0..=0xe2);
                let first = b == h && !lp.call;
                each(c, p, &mut |v, wide, written| {
                    if v >= nr as usize { return; }
                    // a call reads pairs as two halves
                    let call = matches!(op, 0x24 | 0x25 | 0x6e..=0x78);
                    if place[v] == usize::MAX { if call { return; } place[v] = lp.uses.len(); lp.uses.push(Use { v: (base + v as u32) as u16, wide, n: 0, x: 0, g: 0, written: false, early: false, odd: false }); }
                    let u = &mut lp.uses[place[v]];
                    if u.wide != wide { if call { return; } u.odd = true; }
                    u.n = u.n.saturating_add(weight);
                    if if written { pw } else { px } { u.x = u.x.saturating_add(weight); } else if whole { u.g = u.g.saturating_add(weight); }
                    u.written |= written;
                    u.early |= first && !written;
                });
                lp.call |= calls(op) && !quiet.contains(&(p as u32));
                p += insn_len(c, p);
            }
        }
        // one and the same register, now alone and now half of a pair
        for i in 0..lp.uses.len() { let u = &lp.uses[i]; if u.wide { let k = place[u.v as usize - base as usize + 1]; if k != usize::MAX { lp.uses[i].odd = true; lp.uses[k].odd = true; } } }
        out[h] = Some(lp);
    }
    (out, inner)
}

/// `hot`: the better kind, with methods inside and guesses which class comes to a call
pub fn unit(vm: &mut Vm, m: MethodId, st: &Stubs, top: usize, hot: bool) -> Option<Made> {
    let (mut weak, mut quiet, mut nope, mut cells, mut asked, mut turn) = (vec![], vec![], vec![], vec![], false, 0);
    while turn < 12 {
        let lv = level(vm, m, 0, &quiet)?;
        kept::again(vm);
        let at = vm.dj.rx + top as u64;
        let mut g = Gen {
            a: Asm::new(at, false, st.bmi), vm, st: *st, s: St::default(), live: false, pin: 0, lv,
            up: vec![], more: More::default(), extra: 0, hot: hot && turn < 8, nope, cells, sites: vec![],
            ps: vec![], sets: vec![], n: 0, pc: 0, b: 0, snaps: Map::default(), exits: Map::default(), outs: vec![], late: vec![], backs: vec![], slow: vec![], wayst: vec![], ways: vec![], pool: vec![],
            cold: 0, marks: vec![], weak, tired: turn > 5, again: false, loud: vec![],
        };
        g.start();
        g.body()?;
        g.rest();
        turn += 1;
        // what was not taken for a call has to be none
        if quiet.iter().any(|p| g.loud.contains(p)) { quiet.retain(|p| !g.loud.contains(p)); g.again = true; }
        if g.again { (weak, nope, cells) = (g.weak, g.nope, g.cells); continue; }
        if !asked {
            // Which calls are none? Without them a loop can keep more in registers, and the method may need no look at the stack.
            asked = true;
            let l = g.silent();
            if !l.is_empty() { (quiet, weak, nope, cells) = (l, vec![], g.nope, g.cells); continue; }
        }
        return g.finish();
    }
    None
}

/// For tests: TINYDROID_DEX_NOT=<part of a name>:<from>-<to> leaves these instructions of that method to the interpreter
fn not(vm: &Vm, m: MethodId) -> (u32, u32) {
    static W: std::sync::OnceLock<Option<(String, u32, u32)>> = std::sync::OnceLock::new();
    let w = W.get_or_init(|| { let s = std::env::var("TINYDROID_DEX_NOT").ok()?; let (n, r) = s.rsplit_once(':')?; let (a, b) = r.split_once('-')?; Some((n.into(), u32::from_str_radix(a, 16).ok()?, u32::from_str_radix(b, 16).ok()?)) });
    match w { Some((n, a, b)) if vm.mpretty(m).contains(n.as_str()) => (*a, *b), _ => (0, 0) }
}

impl Gen<'_> {
    /// The calls that turned out to be none, if it makes a difference
    fn silent(&self) -> Vec<u32> {
        let (l, c) = (&self.lv, self.lv.c);
        if !l.calls { return vec![]; }
        let mut out = vec![];
        for b in 0..l.seen.len() { if l.seen[b] {
            let (mut p, end) = (l.flow.at[b] as usize, l.flow.at[b + 1] as usize);
            while p < end { if calls(c[p] as u8) && !matches!(c[p], 0x100 | 0x200 | 0x300) && !self.loud.contains(&(p as u32)) { out.push(p as u32); } p += insn_len(c, p); }
        } }
        let loops = || l.loops.iter().enumerate().any(|(h, x)| matches!(x, Some(x) if x.call && !x.uses.is_empty() && !self.loud.iter().any(|p| (l.flow.at[h]..l.flow.at[x.last + 1]).contains(p))));
        if self.loud.is_empty() || loops() { out } else { vec![] }
    }
    // ---- what is where ----
    fn slot(&self, v: u32) -> u16 { (self.lv.base + v) as u16 }
    /// The method around the one at hand that this register belongs to
    fn owner(&self, v: u16) -> &Up { self.up.iter().rev().find(|u| v as u32 >= u.lv.base).unwrap() }
    /// Does anybody read this register after the instruction at hand?
    fn lives(&self, v: u16) -> bool {
        let has = |s: &[u64], v: usize| v / 64 < s.len() && s[v / 64] >> (v % 64) & 1 != 0;
        if v as u32 >= self.lv.base { let w = self.lv.flow.w; has(&self.sets[self.n * w..][..w], (v as u32 - self.lv.base) as usize) } else { let u = self.owner(v); has(&u.keep, (v as u32 - u.lv.base) as usize) }
    }
    fn alive(&self, v: u16, wide: bool) -> bool { self.lives(v) || wide && self.lives(v + 1) }
    /// Forget what nobody needs any more.
    fn trim(&mut self) {
        let mut s = std::mem::take(&mut self.s);
        self.tidy(&mut s);
        self.s = s;
    }
    fn tidy(&self, s: &mut St) {
        s.e.retain(|e| self.alive(e.v, e.wide));
        s.solid.retain(|v| self.lives(*v));
        s.exact.retain(|x| self.lives(x.0));
    }
    /// Is this object there for sure?
    fn sure(&self, v: u16) -> bool { v == self.lv.this || self.s.solid.contains(&v) || self.up.iter().any(|u| u.lv.this == v) }
    /// The class of this object, if it is known
    fn kind(&self, v: u16) -> Option<ClassId> { self.s.exact.iter().find(|x| x.0 == v).map(|x| x.1) }
    fn know(&self, s: &St, v: u16, wide: bool) -> Option<Ent> {
        if let Some(e) = s.e.iter().find(|e| e.v == v && e.wide == wide) { return Some(*e); }
        let lv = if v as u32 >= self.lv.base { &self.lv } else { &self.owner(v).lv };
        match lv.fixed.get((v as u32 - lv.base) as usize) { Some(Some((w, k))) if *w == wide => Some(Ent { v, wide, dirty: false, at: K(*k) }), _ => None }
    }
    fn from(&self, s: &St, v: u16, wide: bool) -> From { match self.know(s, v, wide) { Some(Ent { at: R(r), .. }) => From::R(r), Some(Ent { at: K(k), .. }) => From::K(k), None => From::M(v) } }
    fn con(&self, v: u32, wide: bool) -> Option<i64> { match self.know(&self.s, self.slot(v), wide) { Some(Ent { at: K(k), .. }) => Some(k), _ => None } }
    fn val(&self, y: Y, wide: bool) -> Option<i64> { match y { Y::I(k) => Some(k), Y::V(v) => self.con(v, wide) } }
    /// To memory
    fn put(&mut self, to: Mem, wide: bool, x: At) {
        match x {
            R(r) if isx(r) => self.a.sse(if wide { PF2 } else { PF3 }, 1, 0x11, false, n(r), to, 0),
            R(r) => self.a.store(wide, to, n(r)),
            K(k) if !wide || k as i32 as i64 == k => self.a.store_i(wide, to, k as i32),
            K(k) => { self.a.store_i(false, to, k as i32); self.a.store_i(false, Mem { d: to.d + 4, ..to }, (k >> 32) as i32); }
        }
    }
    /// Into a register. The flags may change.
    fn get(&mut self, r: u8, wide: bool, x: From) {
        let p = if wide { PF2 } else { PF3 };
        match x {
            From::R(s) if s == r => {}
            From::R(s) => match (isx(r), isx(s)) {
                (false, false) => self.a.mov(wide, n(r), n(s)),
                (true, true) => self.a.sse(N, 1, 0x28, false, n(r), n(s), 0),
                (true, false) => self.a.sse(P66, 1, 0x6e, wide, n(r), n(s), 0),
                (false, true) => self.a.sse(P66, 1, 0x7e, wide, n(s), n(r), 0),
            },
            From::M(v) => if isx(r) { self.a.sse(p, 1, 0x10, false, n(r), m(v), 0) } else { self.a.mov(wide, n(r), m(v)) },
            From::K(0) => if isx(r) { self.a.sse(N, 1, 0x57, false, n(r), n(r), 0) } else { self.a.alu(XOR, false, n(r), n(r)) },
            From::K(k) => if isx(r) { self.xop(p, 0x10, n(r), Xop::K(k), wide) } else { self.a.movi(n(r), if wide { k as u64 } else { k as u32 as u64 }) },
        }
    }
    /// Many values to new places at once, as if nobody came first
    fn moves(&mut self, mut l: Vec<(u8, From, bool)>) {
        l.retain(|x| x.1 != From::R(x.0));
        while let Some(any) = l.iter().find(|x| matches!(x.1, From::R(_))).map(|x| x.0) {
            // first those whose place nobody reads any more
            match l.iter().position(|x| matches!(x.1, From::R(_)) && !l.iter().any(|y| y.1 == From::R(x.0))) {
                Some(i) => { let x = l.swap_remove(i); self.get(x.0, x.2, x.1); }
                None => {
                    // the rest goes round in a ring
                    let t = if isx(any) { TMPX } else { TMP };
                    self.get(t, true, From::R(any));
                    for x in l.iter_mut() { if x.1 == From::R(any) { x.1 = From::R(t); } }
                }
            }
        }
        for (r, f, w) in l { self.get(r, w, f); }
    }
    /// How far away is the next one who reads something of this register?
    fn far(&self, r: u8) -> u32 {
        let mut best = u32::MAX;
        for e in self.s.e.iter().filter(|e| e.at == R(r)) {
            let mut d = if self.home(e.v).is_some() { 60 } else { 200 };
            for (i, p) in self.ps[self.n..].iter().take(if e.v as u32 >= self.lv.base { 60 } else { 0 }).enumerate() {
                let mut hit = false;
                each(self.lv.c, *p as usize, &mut |v, _, w| hit |= !w && self.slot(v as u32) == e.v);
                if hit { d = i as u32; break; }
            }
            best = best.min(d * 2 + !e.dirty as u32);
        }
        best
    }
    /// A register that is free, or made so
    fn free(&mut self, x: bool) -> u8 {
        let no = self.s.busy() | self.pin;
        let r = ORDER.iter().copied().find(|r| isx(*r) == x && no >> r & 1 == 0).unwrap_or_else(|| {
            let r = (0..22).filter(|r| isx(*r) == x && self.pin >> r & 1 == 0).max_by_key(|r| self.far(*r)).unwrap();
            for i in 0..self.s.e.len() { let e = self.s.e[i]; if e.at == R(r) && e.dirty { self.put(m(e.v), e.wide, e.at); } }
            self.s.e.retain(|e| e.at != R(r));
            r
        });
        self.pin |= 1 << r;
        r
    }
    /// Somebody wants these registers of the method in another way than they were written: that goes through the frame.
    fn fit(&mut self, v: u16, wide: bool) {
        let l: Vec<Ent> = self.s.e.iter().filter(|e| e.hits(v, wide) && (e.v, e.wide) != (v, wide)).copied().collect();
        for e in l { if e.dirty { self.put(m(e.v), e.wide, e.at); } self.s.e.retain(|x| *x != e); }
    }
    /// The register that v is in, of the kind that is wanted. A constant is brought each time.
    fn place(&mut self, v: u32, wide: bool, x: bool) -> u8 {
        let v = self.slot(v);
        self.fit(v, wide);
        let f = self.from(&self.s, v, wide);
        if let From::R(r) = f { self.pin |= 1 << r; if isx(r) == x { return r; } }
        let r = self.free(x);
        self.get(r, wide, f);
        if let From::K(_) = f { return r; }
        match self.s.e.iter_mut().find(|e| e.v == v) { Some(e) => e.at = R(r), None => self.s.e.push(Ent { v, wide, dirty: false, at: R(r) }) }
        r
    }
    /// The same, of whatever kind it is
    fn any(&mut self, v: u32, wide: bool) -> u8 { let x = matches!(self.from(&self.s, self.slot(v), wide), From::R(r) if isx(r)); self.place(v, wide, x) }
    fn src(&mut self, y: Y, wide: bool) -> Op {
        if let Some(k) = self.val(y, wide) { if k as i32 as i64 == k { return Op::I(k as i32); } }
        let Y::V(v) = y else { unreachable!() };
        let s = self.slot(v);
        self.fit(s, wide);
        // read once more and never again: from the frame
        if self.know(&self.s, s, wide).is_none() && !self.alive(s, wide) { return Op::Rm(Rm::M(m(s))); }
        Op::Rm(Rm::R(n(self.place(v, wide, false))))
    }
    fn xsrc(&mut self, v: u32, wide: bool) -> Xop {
        let s = self.slot(v);
        self.fit(s, wide);
        match self.from(&self.s, s, wide) { From::K(k) if k != 0 => Xop::K(k), From::M(_) if !self.alive(s, wide) => Xop::Rm(Rm::M(m(s))), _ => Xop::Rm(Rm::R(n(self.place(v, wide, true)))) }
    }
    fn xop(&mut self, p: u8, op: u8, r: u8, y: Xop, wide: bool) {
        match y {
            Xop::Rm(y) => self.a.sse(p, 1, op, false, r, y, 0),
            Xop::K(k) => { let a = self.a.here(); self.a.sse(p, 1, op, false, r, Rm::P(a), 0); self.pool.push((self.a.len() - 4, if wide { k as u64 } else { k as u32 as u64 }, wide)); }
        }
    }
    fn alu(&mut self, op: u8, w: bool, d: u8, y: Op) { match y { Op::Rm(r) => self.a.alu(op, w, d, r), Op::I(k) => self.a.alu_i(op, w, d, k) } }
    /// May the new value of v take the place of what is in r?
    fn mine(&self, r: u8, v: u16, wide: bool) -> bool { self.s.e.iter().all(|e| e.at != R(r) || e.hits(v, wide) || !self.alive(e.v, e.wide)) }
    /// The register that v has in the loop around here
    fn home(&self, v: u16) -> Option<u8> { let (lv, b) = if v as u32 >= self.lv.base { (&self.lv, self.b) } else { let u = self.owner(v); (&u.lv, u.b) }; let h = lv.inner[b]; if h == u32::MAX { return None; } lv.loops[h as usize].as_ref()?.homes.iter().find(|x| x.0 == v).map(|x| x.1) }
    /// Does the next one who reads v want it where numbers with a point are?
    fn wants(&self, v: u16) -> bool {
        for p in self.ps[self.n..].iter().take(24) {
            let (mut hit, mut gone) = (false, false);
            each(self.lv.c, *p as usize, &mut |r, _, w| if self.slot(r as u32) == v { if w { gone = true } else { hit = true } });
            if hit { return point(self.lv.c[*p as usize] as u8).0; }
            if gone { return false; }
        }
        matches!(self.home(v), Some(r) if isx(r))
    }
    /// A register for the new value of a. One of `old`, which this instruction has read, will do if nobody needs what is in it. There must not be a way out after this.
    fn dst(&mut self, a: u32, wide: bool, x: bool, old: &[u8]) -> u8 {
        let v = self.slot(a);
        if let Some(h) = self.home(v).filter(|h| isx(*h) == x) {
            if old.contains(&h) && self.mine(h, v, wide) { return h; }
            if (self.s.busy() | self.pin) >> h & 1 == 0 { self.pin |= 1 << h; return h; }
        }
        for r in old { if isx(*r) == x && self.mine(*r, v, wide) { return *r; } }
        self.free(x)
    }
    fn kill(&mut self, v: u16, wide: bool) { self.s.kill(v, wide); }
    /// From now on a is what is in r.
    fn def(&mut self, a: u32, wide: bool, r: u8) {
        let v = self.slot(a);
        self.s.e.retain(|e| e.at != R(r));
        self.kill(v, wide);
        if self.alive(v, wide) { self.s.e.push(Ent { v, wide, dirty: true, at: R(r) }); }
    }
    fn defk(&mut self, a: u32, wide: bool, k: i64) {
        let v = self.slot(a);
        self.kill(v, wide);
        if self.alive(v, wide) { self.s.e.push(Ent { v, wide, dirty: true, at: K(k) }); }
    }
    /// The frame gets everything.
    fn sync(&mut self) { for i in 0..self.s.e.len() { let e = self.s.e[i]; if e.dirty { self.put(m(e.v), e.wide, e.at); self.s.e[i].dirty = false; } } }
    /// Somebody else has used the registers.
    fn forget(&mut self) { self.s.e.retain(|e| matches!(e.at, K(_))); }

    // ---- ways out ----
    /// The number of the way out that lets the interpreter go on at pc (why = 0), ends the slice there (1), or says that it was the wrong class (2)
    fn exit(&mut self, pc: u32, why: u32, s: &St) -> u32 {
        let mut d: Vec<Ent> = s.e.iter().filter(|e| e.dirty).copied().collect();
        d.sort_unstable();
        let next = self.snaps.len() as u32;
        let k = *self.snaps.entry((self.lv.id, d)).or_insert(next);
        let next = self.exits.len() as u32;
        *self.exits.entry((pc | why << 14, k)).or_insert(next)
    }
    /// The same, for the instruction and the state at hand
    fn away(&mut self, why: u32) -> u32 { let s = std::mem::take(&mut self.s); let x = self.exit(self.pc, why, &s); self.s = s; x }
    fn outs(&mut self, j: usize) { let x = self.away(0); self.outs.push((vec![Rel(j)], x)); }
    /// If cc: the interpreter does this instruction, and says what is wrong with it.
    fn out(&mut self, cc: u8) { let j = self.a.jcc_(cc); self.outs(j); }
    /// This instruction makes something. If the collector wants to work, that comes first.
    fn pause(&mut self) { self.a.alu8_i(CMP, heapf(offset_of!(Heap, gc_request)), 0); let j = self.a.jcc_(NE); let x = self.away(1); self.outs.push((vec![Rel(j)], x)); }
    /// This instruction ends with an exception.
    fn fail(&mut self) { let j = self.a.jmp_(); self.outs(j); self.live = false; }
    /// The interpreter takes over here.
    fn leave(&mut self) { self.deep(); self.fail(); let s = std::mem::take(&mut self.s); self.pass(s, self.n - 1); }
    /// What is at hand cannot be done by a method that lies in another one: once more, without that.
    fn deep(&mut self) { if !self.up.is_empty() { let m = self.lv.m; self.never(m); } }
    fn never(&mut self, m: MethodId) { if !self.nope.contains(&m) { self.nope.push(m); } self.again = true; }
    /// Nobody translates the rest of this block, from its instruction k on, but the interpreter goes that way, and it may come back further on.
    /// So what is known there has to be true for it, too.
    fn pass(&mut self, s: St, k: usize) {
        let keep = std::mem::replace(&mut self.s, s);
        self.forget();
        for e in self.s.e.iter_mut() { e.dirty = false; }
        self.s.head = 3;
        let mut l = vec![];
        for p in &self.ps[k..] { each(self.lv.c, *p as usize, &mut |v, wide, w| if w { l.push((v as u32, wide)) }); }
        for (v, wide) in l { self.kill(self.slot(v), wide); }
        let s = std::mem::replace(&mut self.s, keep);
        for b in self.lv.flow.goes(self.b).to_vec() { self.edge(vec![], self.lv.flow.at[b as usize] as usize, &s, false); }
    }
    /// An object that is about to be used is there.
    fn solid(&mut self, v: u32, r: u8) {
        let v = self.slot(v);
        if self.sure(v) { return; }
        self.a.test(false, n(r), n(r));
        self.out(E);
        for i in 0..self.s.e.len() { let e = self.s.e[i]; if e.at == R(r) && !self.s.solid.contains(&e.v) { self.s.solid.push(e.v); } }
    }

    // ---- from block to block ----
    fn block(&self, p: usize) -> usize { self.lv.flow.num[p] as usize - 1 }
    fn patch(&mut self, j: &[Jump], to: usize) { for j in j { let (p, d) = match *j { Rel(p) => (p, to as i64 - p as i64 - 4), Tab(p, t) => (p, to as i64 - t as i64) }; self.a.b[p..p + 4].copy_from_slice(&(d as i32).to_le_bytes()); } }
    fn here(&mut self, j: &[Jump]) { let to = self.a.len(); self.patch(j, to); }
    fn label(&self, b: usize) -> u64 { self.a.at + self.lv.label[b] as u64 - 1 }
    /// What of a state somebody needs behind the beginning of block b
    fn cut(&self, s: &St, b: usize) -> St {
        let w = self.lv.flow.w;
        let l = &self.lv.flow.live[b * w..][..w];
        let has = |v: u16| if (v as u32) < self.lv.base { self.lives(v) } else { let v = (v as u32 - self.lv.base) as usize; v / 64 < w && l[v / 64] >> (v % 64) & 1 != 0 };
        St { e: s.e.iter().filter(|e| has(e.v) || e.wide && has(e.v + 1)).copied().collect(), solid: s.solid.iter().filter(|v| has(**v)).copied().collect(), exact: s.exact.iter().filter(|x| has(x.0)).copied().collect(), head: s.head }
    }
    /// Would somebody with this state have nothing to do?
    fn fits(&self, s: &St, want: &St) -> bool {
        let same = |e: &Ent, w: &Ent| e.v == w.v && e.wide == w.wide;
        s.e.iter().all(|e| !e.dirty || want.e.iter().any(|w| same(e, w) && w.dirty)) && want.e.iter().all(|w| matches!(w.at, K(_)) || s.e.iter().any(|e| same(e, w) && e.at == w.at))
    }
    /// Arrange things as the place wants them where this leads to.
    fn conform(&mut self, s: &St, want: &St) { let (out, to) = self.plan(s, want); self.arrange(out, to); }
    /// What has to be done for that: this goes to the frame, that to other registers
    fn plan(&self, s: &St, want: &St) -> (Vec<Ent>, Vec<(u8, From, bool)>) {
        (s.e.iter().filter(|e| e.dirty && !want.e.iter().any(|w| e.v == w.v && e.wide == w.wide && w.dirty)).copied().collect(),
            want.e.iter().filter_map(|w| match w.at { R(r) => Some((r, self.from(s, w.v, w.wide), w.wide)), _ => None }).collect())
    }
    fn arrange(&mut self, out: Vec<Ent>, to: Vec<(u8, From, bool)>) { for e in out { self.put(m(e.v), e.wide, e.at); } self.moves(to); }
    /// Everybody who comes to this place, and who falls into it if somebody does, brings the state `want`. Where the place is
    fn meet(&mut self, want: St, es: Vec<Edge>) -> usize {
        if self.live { let s = std::mem::take(&mut self.s); self.conform(&s, &want); }
        // if nobody falls into it, one of those who jump can have that place
        let odd = |g: &Self, e: &Edge| !g.fits(&e.s, &want);
        let first = if self.live { None } else { es.iter().position(|e| e.sure && odd(self, e)).or_else(|| es.iter().position(|e| odd(self, e))) };
        let (mut direct, mut late) = (vec![], vec![]);
        for (i, e) in es.into_iter().enumerate() {
            if self.fits(&e.s, &want) { direct.extend(e.j); }
            else if Some(i) == first { self.here(&e.j); self.conform(&e.s, &want); }
            else { late.push(e); }
        }
        let at = self.a.len();
        self.here(&direct);
        for e in late { let (out, to) = self.plan(&e.s, &want); self.late.push(Late { j: e.j, out, to, at }); }
        self.s = want;
        self.live = true;
        at
    }
    /// Who jumps to `to`, with state s
    fn edge(&mut self, j: Vec<Jump>, to: usize, s: &St, sure: bool) {
        let b = self.block(to);
        let s = self.cut(s, b);
        if j.is_empty() && (self.lv.cold[to] || self.lv.label[b] != 0) {
            if !self.lv.cold[to] && !self.holds(&s, b) { self.weak.push(b as u32); self.again = true; }
        }
        else if self.lv.cold[to] { let x = self.exit(to as u32, 0, &s); self.outs.push((j, x)); }
        else if self.lv.label[b] != 0 { self.backs.push((s, b, j)); }
        else { self.lv.edges[b].push(Edge { s, j, sure }); }
    }
    /// Is it true what was taken for granted at the beginning of a block?
    fn holds(&self, s: &St, b: usize) -> bool {
        let want = self.lv.want[b].as_ref().unwrap();
        want.head & !s.head == 0 && want.solid.iter().all(|v| s.solid.contains(v)) && want.exact.iter().all(|x| s.exact.contains(x))
            && want.e.iter().all(|w| matches!(w.at, R(_)) || matches!(self.know(s, w.v, w.wide), Some(e) if e.at == w.at))
    }
    /// Back to a block that is there already, from state `self.s`. The end of a slice is looked for here.
    fn back(&mut self, b: usize) {
        let want = self.lv.want[b].clone().unwrap();
        let s = self.cut(&self.s, b);
        if !self.holds(&s, b) { self.weak.push(b as u32); self.again = true; }
        self.conform(&s, &want);
        self.a.alu_i(SUB, false, 14, 1);
        let l = self.label(b);
        self.a.jcc(G, l);
        let j = self.a.jmp_();
        let x = self.exit(self.lv.flow.at[b], 1, &want);
        self.outs.push((vec![Rel(j)], x));
    }
    fn goto(&mut self, to: usize) {
        let b = self.block(to);
        if !self.lv.cold[to] && self.lv.label[b] != 0 { self.back(b); }
        else if b == self.b + 1 { return; }
        else { let j = self.a.jmp_(); let s = self.s.clone(); self.edge(vec![Rel(j)], to, &s, true); }
        self.live = false;
    }
    /// If cc, to `to`; `s` is the state there, if it is not the same as here
    fn branch(&mut self, cc: u8, to: usize, s: Option<St>) {
        let s = s.unwrap_or_else(|| self.s.clone());
        let b = self.block(to);
        if !self.lv.cold[to] && self.lv.label[b] != 0 {
            let j = self.a.jcc_(cc ^ 1);
            let keep = std::mem::replace(&mut self.s, s);
            self.back(b);
            self.a.to(j);
            self.s = keep;
        } else { let j = self.a.jcc_(cc); self.edge(vec![Rel(j)], to, &s, false); }
    }
    /// What is known whichever way one comes
    fn common(&self, ss: &[St]) -> St {
        let Some(first) = ss.first() else { return St::default() };
        St {
            e: first.e.iter().filter(|e| matches!(e.at, K(_)) && ss[1..].iter().all(|s| matches!(self.know(s, e.v, e.wide), Some(o) if o.at == e.at))).copied().collect(),
            solid: first.solid.iter().filter(|v| ss[1..].iter().all(|s| s.solid.contains(v))).copied().collect(),
            exact: first.exact.iter().filter(|x| ss[1..].iter().all(|s| s.exact.contains(x))).copied().collect(),
            head: ss.iter().fold(!0, |h, s| h & s.head),
        }
    }
    /// The state of a block that several come to, or that somebody will come back to. The first `real` of them come from code, the others from the interpreter.
    fn want(&self, b: usize, all: &[St], real: usize) -> St {
        let ss = &all[..real];
        if ss.is_empty() { return St::default(); }
        let lp = self.lv.loops.get(b).and_then(|l| l.as_ref());
        let (weak, call) = (lp.is_some() && (self.tired || self.weak.contains(&(b as u32))), lp.map_or(false, |l| l.call));
        let wr = |v: u16| lp.map_or(false, |l| l.uses.iter().any(|u| u.written && (u.v == v || u.wide && u.v + 1 == v)) || l.uses.is_empty());
        let mut w = St::default();
        let known = self.common(all);
        if !weak { w = St { e: vec![], solid: known.solid.iter().copied().filter(|v| !wr(*v)).collect(), exact: known.exact.iter().copied().filter(|x| !wr(x.0)).collect(), head: known.head }; }
        let mut vs: Vec<(u16, bool)> = vec![];
        for s in ss { for e in &s.e { if !vs.contains(&(e.v, e.wide)) { vs.push((e.v, e.wide)); } } }
        if let Some(l) = lp { for u in &l.uses { if !u.odd && (!l.call || u.early) && self.alive(u.v, u.wide) && !vs.contains(&(u.v, u.wide)) { vs.push((u.v, u.wide)); } } }
        // how much it is worth, v, wide, kind, dirty, the register that it has
        let mut l: Vec<(u32, u16, bool, bool, bool, u8)> = vec![];
        for (v, wide) in vs {
            if ss.iter().any(|s| s.e.iter().any(|e| e.hits(v, wide) && (e.v, e.wide) != (v, wide))) { continue; }
            // what is only there so that its object stays has its place in the frame, not in a register that a loop could use
            let read = |v: u16| { let v = (v as u32 - self.lv.base) as usize; self.lv.flow.read[b * self.lv.flow.w + v / 64] >> (v % 64) & 1 != 0 };
            if lp.is_some() && v as u32 >= self.lv.base && !read(v) && !(wide && read(v + 1)) { continue; }
            let es: Vec<Option<Ent>> = ss.iter().map(|s| self.know(s, v, wide)).collect();
            let written = wr(v) || wide && wr(v + 1);
            let dirty = es.iter().flatten().any(|e| e.dirty) && !call || written;
            if !(lp.is_some() && (weak || written)) {
                if let Some(Ent { at: K(k), .. }) = es[0] { if all.iter().all(|s| matches!(self.know(s, v, wide), Some(e) if e.at == K(k))) { w.e.push(Ent { v, wide, dirty, at: K(k) }); continue; } }
            }
            let have = es.iter().flatten().count();
            let u = lp.and_then(|l| l.uses.iter().find(|u| u.v == v && u.wide == wide && !u.odd));
            let worth = match u { Some(u) if !call || u.early => 1000 + u.n.min(1 << 20), _ if call => continue, _ if have * 2 > ss.len() => have as u32, _ => continue };
            let from = es.iter().flatten().find_map(|e| match e.at { R(r) => Some(r), _ => None });
            let x = match u { Some(u) if u.x != u.g => u.x > u.g, _ => from.map_or_else(|| self.wants(v), isx) };
            l.push((worth, v, wide, x, dirty, from.filter(|r| isx(*r) == x).unwrap_or(TMP)));
        }
        l.sort_by_key(|c| std::cmp::Reverse(c.0));
        let mut room = if lp.is_some() { [6, 12] } else { [7, 13] };
        l.retain(|c| { let n = &mut room[c.3 as usize]; *n -= 1; *n >= 0 });
        let mut busy = 0u32;
        // whoever has a register keeps it, unless somebody worth more has it, too
        for c in l.iter_mut() { if c.5 != TMP { if busy >> c.5 & 1 == 0 { busy |= 1 << c.5; } else { c.5 = TMP; } } }
        for (_, v, wide, x, dirty, r) in l {
            let r = if r != TMP { r } else { let r = ORDER.iter().copied().find(|r| isx(*r) == x && busy >> r & 1 == 0).unwrap(); busy |= 1 << r; r };
            w.e.push(Ent { v, wide, dirty, at: R(r) });
        }
        w
    }
    /// The beginning of a block: everybody who comes from before arranges things in the same way.
    fn arrive(&mut self, b: usize) {
        let p = self.lv.flow.at[b];
        let (mut ps, mut sets) = (std::mem::take(&mut self.ps), std::mem::take(&mut self.sets));
        self.lv.flow.rows(self.lv.c, b, &mut ps, &mut sets);
        (self.ps, self.sets, self.n, self.b, self.pin) = (ps, sets, 0, b, 0);
        if self.live { self.trim(); }
        let (es, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.lv.edges[b]).into_iter().partition(|e| !e.j.is_empty());
        let (hand, head) = (self.lv.hand[b], self.lv.loops[b].is_some());
        if self.lv.cold[p as usize] { return; }
        if !self.live && es.is_empty() && !hand && !head {
            if !others.is_empty() { let l: Vec<St> = others.into_iter().map(|e| e.s).collect(); let s = self.common(&l); self.pass(s, 0); }
            return;
        }
        let mut ss: Vec<St> = vec![];
        if self.live { ss.push(self.s.clone()); }
        ss.extend(es.iter().map(|e| e.s.clone()));
        let real = ss.len();
        ss.extend(others.into_iter().map(|e| e.s));
        // an exception brings everything in the frame, and nothing is known
        let want = if hand { St { head: ss.iter().fold(3, |h, s| h & s.head), ..St::default() } } else if head || ss.len() > 1 { self.want(b, &ss, real) } else { ss.pop().unwrap() };
        if let Some(l) = self.lv.loops[b].as_mut() { l.homes = want.e.iter().filter_map(|e| match e.at { R(r) => Some((e.v, r)), _ => None }).collect(); }
        let at = self.meet(want.clone(), es);
        self.lv.label[b] = at as u32 + 1;
        if self.up.is_empty() && (b == 0 || hand || head) { if want.e.iter().any(|e| matches!(e.at, R(_))) { self.wayst.push((p, b)); } else { self.mark(p); } }
        self.lv.want[b] = Some(Rc::new(want));
    }
    /// Whoever comes from outside with everything in the frame may go on here.
    fn mark(&mut self, p: u32) { if self.up.is_empty() { self.ways.push(p << 18 | self.a.len() as u32); } }

    // ---- beginning and end ----
    fn start(&mut self) {
        if self.lv.calls { self.a.alu(CMP, true, RBX, field(offset_of!(Dj, lim))); self.a.jcc(ABOVE, self.st.grow); }
        // the first six arguments are in registers
        let w = self.lv.flow.w;
        let live = |g: &Self, v: u32| g.lv.flow.live[v as usize / 64] >> (v % 64) & 1 != 0 && (v as usize) / 64 < w;
        let (mut v, mut k) = (self.lv.nr - self.lv.ins, 0);
        let mut tys = self.vm.mshorty(self.lv.m)[1..].to_vec();
        if self.vm.mth(self.lv.m).access() & ACC_STATIC == 0 { tys.insert(0, b'L'); }
        for t in tys {
            let wide = matches!(t, b'J' | b'D');
            if k < 6 && (live(self, v) || wide && live(self, v + 1)) { let e = Ent { v: self.slot(v), wide, dirty: true, at: R(if matches!(t, b'F' | b'D') { 8 + k } else { k }) }; self.s.e.push(e); }
            v += 1 + wide as u32;
            k += 1;
        }
        self.poison(0, self.lv.nr, k);
        if self.lv.calls {
            self.a.alu_i(SUB, false, 14, 2);
            let j = self.a.jcc_(LE);
            let s = self.s.clone();
            let x = self.exit(0, 1, &s);
            self.outs.push((vec![Rel(j)], x));
        }
        self.live = true;
    }
    /// For tests: a register that nobody has written holds something that is no object, so whoever believes that there is one is found out. (`most`:
    /// so many arguments there are; those behind the sixth lie in memory already)
    fn poison(&mut self, base: u32, nr: u32, most: u8) {
        if !cfg!(feature = "trace") || !self.vm.heap.check { return; }
        let mut end = nr;
        if most > 6 {
            end = nr - self.lv.ins;
            let mut tys = self.vm.mshorty(self.lv.m)[1..].to_vec();
            if self.vm.mth(self.lv.m).access() & ACC_STATIC == 0 { tys.insert(0, b'L'); }
            for t in &tys[..6] { end += 1 + matches!(t, b'J' | b'D') as u32; }
        }
        for v in base..base + end { self.a.store_i(false, m(v as u16), 0xdddd_ddddu32 as i32); }
    }
    fn body(&mut self) -> Option<()> {
        for b in 0..self.lv.seen.len() {
            if !self.lv.seen[b] && !self.live { continue; }
            self.arrive(b);
            while self.live && self.n < self.ps.len() {
                self.pc = self.ps[self.n];
                self.n += 1;
                self.pin = 0;
                if cfg!(feature = "trace") && self.vm.dj.dump { self.marks.push((self.pc | (self.up.len() as u32) << 16, self.a.len() as u32)); }
                if self.lv.cold[self.pc as usize] { self.fail(); break; }
                if self.pc >= self.lv.not.0 && self.pc < self.lv.not.1 { self.leave(); break; }
                // for tests: leave anywhere
                if cfg!(feature = "trace") && self.vm.dj.every != 0 && !matches!(self.lv.c[self.pc as usize] as u8, 0x0a..=0x0c) { self.a.alu_i(SUB, false, field(offset_of!(Dj, test)), 1); self.out(LE); }
                self.ins();
                self.trim();
            }
        }
        if self.live { None } else { Some(()) }
    }
    /// Those who have something to do on their way to a block
    fn rest(&mut self) {
        for l in std::mem::take(&mut self.late) { self.here(&l.j); self.arrange(l.out, l.to); let at = self.a.at + l.at as u64; self.a.jmp(at); }
        for (s, b, j) in std::mem::take(&mut self.backs) { self.here(&j); self.s = s; self.back(b); }
    }
    fn finish(mut self) -> Option<Made> {
        for s in std::mem::take(&mut self.slow) {
            self.here(&[Rel(s.j)]);
            let back = self.a.at + s.back as u64;
            match s.what {
                What::Obj(d, c) => { self.made(c); self.a.call(self.st.obj); self.a.mov(false, d, RAX); }
                What::Miss(site, m) => { self.a.movi(RCX, site as u64); if self.far_() { let x = self.link(Kind::Method, m); self.a.mov(false, RDX, x); } else { self.a.movi(RDX, m as u64); } self.a.call(self.st.miss); }
                What::Cast(c, x) => { self.cls(RCX, c); self.a.call(self.st.isa); let j = self.a.jcc_(E); self.outs.push((vec![Rel(j)], x)); }
                What::Inst(d, c) => { self.cls(RCX, c); self.a.call(self.st.isa); self.a.mov(false, d, RAX); }
                What::Arr { d, c, n, x } => { match n { Op::Rm(r) => self.a.mov(false, RAX, r), Op::I(k) => self.a.movi(RAX, k as u32 as u64) } self.made(c); self.a.call(self.st.arr); let j = self.a.jcc_(E); self.outs.push((vec![Rel(j)], x)); self.a.mov(false, d, RAX); }
                What::Fits { a, v, site, x } => { self.a.mov(false, RAX, a); self.a.mov(false, RCX, v); self.a.movi(RDX, site as u64); self.a.call(self.st.fits); let j = self.a.jcc_(E); self.outs.push((vec![Rel(j)], x)); }
                What::Lock(o, x) | What::Unlock(o, x) => { let f = if let What::Lock(..) = s.what { self.st.lock } else { self.st.unlock }; self.a.mov(false, RAX, o); self.a.call(f); let j = self.a.jcc_(E); self.outs.push((vec![Rel(j)], x)); }
                What::Hash(o) => { self.a.mov(false, RAX, o); self.a.call(self.st.hash); }
                What::Big(x, k) => { self.a.sse(N, 1, 0x28, false, 0, x, 0); self.a.call(self.st.big[k]); }
            }
            self.a.jmp(back);
        }
        for (p, b) in std::mem::take(&mut self.wayst) {
            self.mark(p);
            let w = self.lv.want[b].clone().unwrap();
            for e in &w.e { if let R(r) = e.at { self.get(r, e.wide, From::M(e.v)); } }
            let l = self.label(b);
            self.a.jmp(l);
        }
        self.ways.sort_unstable();
        // the ways out: a call, and behind it which instruction, and how far back the list begins of what the frame lacks
        let mut snaps: Vec<(u16, Vec<Ent>)> = vec![(0, vec![]); self.snaps.len()];
        for (e, k) in std::mem::take(&mut self.snaps) { snaps[k as usize] = e; }
        let mut exits: Vec<(u32, u32, u32)> = std::mem::take(&mut self.exits).into_iter().map(|((p, s), k)| (k, p, s)).collect();
        exits.sort_unstable();
        let mut lists = vec![usize::MAX; snaps.len()];
        let mut sites = vec![0; exits.len()];
        for (k, p, s) in exits {
            let s = s as usize;
            if lists[s] == usize::MAX || self.a.len() - lists[s] > 60_000 { lists[s] = self.a.len(); self.list(snaps[s].0, &snaps[s].1); }
            sites[k as usize] = self.a.len();
            self.a.call(self.st.out);
            let far = self.a.len() - lists[s];
            self.a.u16(p as u16);
            self.a.u16(far as u16);
        }
        for (j, x) in std::mem::take(&mut self.outs) { self.patch(&j, sites[x as usize]); }
        // constants
        let mut there: Vec<(u64, bool, usize)> = vec![];
        for (p, k, wide) in std::mem::take(&mut self.pool) {
            let at = match there.iter().find(|x| x.0 == k && x.1 == wide) {
                Some(x) => x.2,
                None => { while (self.a.here() & if wide { 7 } else { 3 }) != 0 { self.a.u8(0xcc); } let at = self.a.len(); if wide { self.a.u64(k); } else { self.a.u32(k as u32); } there.push((k, wide, at)); at }
            };
            self.patch(&[Rel(p)], at);
        }
        if self.a.len() >= 1 << 18 { return None; }
        self.sites.sort_unstable();
        Some(Made { code: self.a.b, ways: self.ways, sites: self.sites, cells: self.cells.iter().map(|c| c.2 as u16).collect(), more: self.more, cold: self.cold, ins: self.lv.count, marks: self.marks })
    }
    /// What `land` reads: how many, in which method it is, and for each the register or the kind of constant (29: a byte, 30: four, 31: eight), 32 if it is wide, 64 if the number of its place takes two bytes
    fn list(&mut self, id: u16, l: &[Ent]) {
        self.a.u16(l.len() as u16);
        self.a.u16(id);
        for e in l {
            let k = match e.at { R(r) => r, K(k) if k as i8 as i64 == k => 29, K(k) if k as i32 as i64 == k => 30, _ => 31 };
            let big = e.v > 255;
            self.a.u8(k | (e.wide as u8) << 5 | (big as u8) << 6);
            if big { self.a.u16(e.v); } else { self.a.u8(e.v as u8); }
            if let K(v) = e.at { match k { 29 => self.a.u8(v as u8), 30 => self.a.u32(v as u32), _ => self.a.u64(v as u64) } }
        }
    }

    // ---- arithmetic ----
    fn mv(&mut self, d: u32, s: u32, wide: bool) {
        let (dv, sv) = (self.slot(d), self.slot(s));
        if d == s { return; }
        if !self.alive(dv, wide) { return self.kill(dv, wide); }
        if let Some(k) = self.con(s, wide) { return self.defk(d, wide, k); }
        self.fit(sv, wide);
        let r = match self.from(&self.s, sv, wide) { From::R(r) => r, _ => { let x = self.wants(dv); self.place(s, wide, x) } };
        let (sure, exact) = (self.sure(sv), self.kind(sv));
        // both are in the same register until one of them changes
        self.kill(dv, wide);
        self.s.e.push(Ent { v: dv, wide, dirty: true, at: R(r) });
        if sure { self.s.solid.push(dv); }
        if let Some(c) = exact { self.s.exact.push((dv, c)); }
    }
    /// add sub and or xor, and mul (0xff), of whole numbers
    fn bin(&mut self, op: u8, w: bool, a: u32, mut x: Y, mut y: Y) {
        const MUL: u8 = 0xff;
        let (cx, cy) = (self.val(x, w), self.val(y, w));
        if let (Some(p), Some(q)) = (cx, cy) {
            let k = match op { ADD => p.wrapping_add(q), SUB => p.wrapping_sub(q), AND => p & q, OR => p | q, XOR => p ^ q, _ => p.wrapping_mul(q) };
            return self.defk(a, w, if w { k } else { k as i32 as i64 });
        }
        if cx.is_some() && op != SUB { std::mem::swap(&mut x, &mut y); }
        let v = self.slot(a);
        let Y::V(xv) = x else { return self.rsub(w, a, cx.unwrap(), y) };
        if cx.is_some() && op == SUB { return self.rsub(w, a, cx.unwrap(), y); }
        let k = self.val(y, w);
        match (op, k) {
            (ADD | SUB | OR | XOR, Some(0)) | (AND, Some(-1)) | (MUL, Some(1)) => return if a == xv { } else { self.mv(a, xv, w) },
            (MUL, Some(k)) if k > 1 && k & (k - 1) == 0 => return self.shift(SHL, w, a, xv, Y::I(k.trailing_zeros() as i64)),
            _ => {}
        }
        let mut rx = self.place(xv, w, false);
        let mut y = self.src(y, w);
        // where y is can be written, where x is cannot
        if let (Op::Rm(Rm::R(q)), true) = (&y, op != SUB) { let q = numb(*q); if !self.mine(rx, v, w) && self.mine(q, v, w) { y = Op::Rm(Rm::R(n(rx))); rx = q; } }
        let d = self.dst(a, w, false, &[rx]);
        let (rd, rs) = (n(d), n(rx));
        match (op, y) {
            (ADD, Op::Rm(Rm::R(r))) if d != rx => self.a.lea(w, rd, idx(rs, r, 0, 0)),
            (ADD, Op::I(k)) if d != rx => self.a.lea(w, rd, at(rs, k)),
            (SUB, Op::I(k)) if d != rx && k != i32::MIN => self.a.lea(w, rd, at(rs, -k)),
            (MUL, Op::I(k)) => self.a.imul_i(w, rd, rs, k),
            (MUL, Op::Rm(r)) => { if d != rx { self.a.mov(w, rd, rs); } self.a.imul(w, rd, r); }
            (_, y) => { if d != rx { self.a.mov(w, rd, rs); } self.alu(op, w, rd, y); }
        }
        self.def(a, w, d);
    }
    /// A constant minus something
    fn rsub(&mut self, w: bool, a: u32, k: i64, y: Y) {
        let Y::V(y) = y else { unreachable!() };
        let r = self.place(y, w, false);
        let d = self.dst(a, w, false, &[r]);
        if d == r { self.a.g3(NEG, w, n(d)); if k as i32 as i64 == k { if k != 0 { self.a.alu_i(ADD, w, n(d), k as i32); } } else { self.a.movi(RAX, k as u64); self.a.alu(ADD, true, n(d), RAX); } }
        else { self.get(d, w, From::K(k)); self.a.alu(SUB, w, n(d), n(r)); }
        self.def(a, w, d);
    }
    fn shift(&mut self, op: u8, w: bool, a: u32, x: u32, y: Y) {
        let bits = if w { 63 } else { 31 };
        if let Some(k) = self.val(y, false) {
            let k = (k & bits) as u32;
            if let Some(p) = self.con(x, w) {
                return self.defk(a, w, match (op, w) { (SHL, true) => p << k, (SAR, true) => p >> k, (_, true) => (p as u64 >> k) as i64, (SHL, _) => ((p as i32) << k) as i64, (SAR, _) => (p as i32 >> k) as i64, _ => (p as u32 >> k) as i32 as i64 });
            }
            if k == 0 { return if a != x { self.mv(a, x, w) }; }
            let r = self.place(x, w, false);
            let d = self.dst(a, w, false, &[r]);
            if op == SHL && k == 1 && d != r { self.a.lea(w, n(d), idx(n(r), n(r), 0, 0)); } else { if d != r { self.a.mov(w, n(d), n(r)); } self.a.shift_i(op, w, n(d), k as u8); }
            return self.def(a, w, d);
        }
        let Y::V(y) = y else { unreachable!() };
        let c = self.place(y, false, false);
        if self.a.bmi {
            let r = self.place(x, w, false);
            let d = self.dst(a, w, false, &[r, c]);
            self.a.shiftx(op, w, n(d), n(r), n(c));
            return self.def(a, w, d);
        }
        self.a.mov(false, RCX, n(c));
        let r = self.place(x, w, false);
        let d = self.dst(a, w, false, &[r]);
        if d != r { self.a.mov(w, n(d), n(r)); }
        self.a.shift(op, w, n(d));
        self.def(a, w, d);
    }
    fn div(&mut self, w: bool, rem: bool, a: u32, x: u32, y: Y) {
        if let Some(k) = self.val(y, w) {
            if k == 0 { return self.fail(); }
            if let Some(p) = self.con(x, w) { return self.defk(a, w, match (w, rem) { (true, false) => p.wrapping_div(k), (true, _) => p.wrapping_rem(k), (_, false) => (p as i32).wrapping_div(k as i32) as i64, _ => (p as i32).wrapping_rem(k as i32) as i64 }); }
            return self.divk(w, rem, a, x, k);
        }
        let Y::V(y) = y else { unreachable!() };
        let c = self.place(y, w, false);
        self.a.mov(w, RCX, n(c));
        self.a.test(w, RCX, RCX);
        self.out(E);
        let r = self.place(x, w, false);
        self.a.mov(w, RAX, n(r));
        // the processor does not like the smallest number divided by -1
        self.a.alu_i(CMP, w, RCX, -1);
        let j = self.a.jcc8(NE);
        if rem { self.a.alu(XOR, false, RDX, RDX); } else { self.a.g3(NEG, w, RAX); }
        let end = self.a.jmp8();
        self.a.to8(j);
        self.a.cqo(w);
        self.a.g3(IDIV, w, RCX);
        self.a.to8(end);
        let d = self.dst(a, w, false, &[r, c]);
        self.a.mov(w, n(d), if rem { RDX } else { RAX });
        self.def(a, w, d);
    }
    /// Division by a constant, with a multiplication instead (Hacker's Delight, chapter 10)
    fn divk(&mut self, w: bool, rem: bool, a: u32, x: u32, k: i64) {
        if k == 1 || k == -1 { return if rem { self.defk(a, w, 0) } else if k == -1 { self.rsub(w, a, 0, Y::V(x)) } else if a != x { self.mv(a, x, w) }; }
        let bits: u8 = if w { 64 } else { 32 };
        let r = self.place(x, w, false);
        let (rs, u) = (n(r), k.unsigned_abs() & if w { !0 } else { 0xffff_ffff });
        if u.is_power_of_two() {
            // numbers below zero are rounded up
            let s = u.trailing_zeros() as u8;
            self.a.mov(w, RAX, rs);
            if s > 1 { self.a.shift_i(SAR, w, RAX, bits - 1); }
            self.a.shift_i(SHR, w, RAX, bits - s);
            self.a.alu(ADD, w, RAX, rs);
            if rem { if s < 32 { self.a.alu_i(AND, w, RAX, (-1i64 << s) as i32); } else { self.a.shift_i(SHR, w, RAX, s); self.a.shift_i(SHL, w, RAX, s); } }
            else { self.a.shift_i(SAR, w, RAX, s); if k < 0 { self.a.g3(NEG, w, RAX); } }
        } else {
            let (mul, s) = magic(k, bits as u32);
            if w { self.a.movi(RAX, mul as u64); self.a.g3(IMUL, true, rs); } else { self.a.movsx(2, true, RDX, rs); self.a.imul_i(true, RDX, RDX, mul as i32); self.a.shift_i(SHR, true, RDX, 32); }
            if k > 0 && mul < 0 { self.a.alu(ADD, w, RDX, rs); } else if k < 0 && mul > 0 { self.a.alu(SUB, w, RDX, rs); }
            if s > 0 { self.a.shift_i(SAR, w, RDX, s as u8); }
            self.a.mov(w, RAX, RDX);
            self.a.shift_i(SHR, w, RAX, bits - 1);
            self.a.alu(ADD, w, RAX, RDX);
            if rem { if k as i32 as i64 == k { self.a.imul_i(w, RAX, RAX, k as i32); } else { self.a.movi(RCX, k as u64); self.a.imul(w, RAX, RCX); } }
        }
        let d = self.dst(a, w, false, &[r]);
        if !rem { self.a.mov(w, n(d), RAX); } else { if d != r { self.a.mov(w, n(d), rs); } self.a.alu(SUB, w, n(d), RAX); }
        self.def(a, w, d);
    }
    fn un(&mut self, op: u8, w: bool, a: u32, x: u32) {
        if let Some(p) = self.con(x, w) { let k = if op == NEG { p.wrapping_neg() } else { !p }; return self.defk(a, w, if w { k } else { k as i32 as i64 }); }
        let r = self.place(x, w, false);
        let d = self.dst(a, w, false, &[r]);
        if d != r { self.a.mov(w, n(d), n(r)); }
        self.a.g3(op, w, n(d));
        self.def(a, w, d);
    }
    /// add sub mul div rem and or xor shl shr ushr
    fn int(&mut self, k: u8, w: bool, a: u32, x: u32, y: Y) {
        match k { 3 | 4 => self.div(w, k == 4, a, x, y), 8..=10 => self.shift([SHL, SAR, SHR][k as usize - 8], w, a, x, y), _ => self.bin([ADD, SUB, 0xff, 0, 0, AND, OR, XOR][k as usize], w, a, Y::V(x), y) }
    }
    /// Numbers with a point. Their order is kept: if both are NaN, the first one comes out.
    fn fl(&mut self, op: u8, dbl: bool, a: u32, x: u32, y: u32) {
        let r = self.place(x, dbl, true);
        let y = self.xsrc(y, dbl);
        let d = self.dst(a, dbl, true, &[r]);
        self.get(d, dbl, From::R(r));
        self.xop(if dbl { PF2 } else { PF3 }, op, n(d), y, dbl);
        self.def(a, dbl, d);
    }
    /// Compare whole numbers. True if they have changed places.
    fn cmp(&mut self, w: bool, x: Y, y: Y) -> bool {
        if self.val(x, w).is_some() && self.val(y, w).is_none() { self.cmp(w, y, x); return true; }
        let Y::V(xv) = x else { unreachable!() };
        let s = self.slot(xv);
        self.fit(s, w);
        let mem = self.know(&self.s, s, w).is_none() && !self.alive(s, w);
        match (self.val(y, w), y) {
            (Some(k), _) if k as i32 as i64 == k => {
                if mem { self.a.alu_i(CMP, w, m(s), k as i32); return false; }
                let r = n(self.place(xv, w, false));
                if k == 0 { self.a.test(w, r, r); } else { self.a.alu_i(CMP, w, r, k as i32); }
            }
            (_, Y::V(y)) if mem => { let r = self.place(y, w, false); self.a.alu_m(CMP, w, m(s), n(r)); }
            _ => { let r = self.place(xv, w, false); let y = self.src(y, w); self.alu(CMP, w, n(r), y); }
        }
        false
    }
    /// The comparison at hand is only for the branch behind it: which kind (as from if-eqz on), and where to?
    fn fused(&mut self, a: u32) -> Option<(usize, usize)> {
        let p = *self.ps.get(self.n)? as usize;
        let i = self.lv.c[p];
        let (v, w) = ((a) as usize, self.lv.flow.w);
        if !(0x38..=0x3d).contains(&(i as u8)) || (i >> 8) as u32 != a || self.sets[(self.n + 1) * w + v / 64] >> (v % 64) & 1 != 0 { return None; }
        self.n += 1;
        self.kill(self.slot(a), false);
        Some((i as usize & 0xff) - 0x38).map(|k| (k, (p as i32 + self.lv.c[p + 1] as i16 as i32) as usize))
    }
    /// -1, 0, 1 from flags: `up` minus `down`
    fn three(&mut self, a: u32, up: u8, down: u8) {
        self.a.setcc(up, RAX);
        self.a.setcc(down, RCX);
        self.a.movzx(0, RAX, RAX);
        self.a.movzx(0, RCX, RCX);
        self.a.alu(SUB, false, RAX, RCX);
        self.got(a, false);
    }
    /// Yes or no is in eax, for whoever comes next.
    fn truth(&mut self) {
        let Some(a) = self.result() else { return };
        self.yes(a);
    }
    fn yes(&mut self, a: u32) {
        match self.fused(a) { Some((k, t)) => { self.a.test(false, RAX, RAX); self.branch([E, NE, LESS, GE, G, LE][k], t, None); } None => self.got(a, false) }
    }
    /// What is in rax is for a.
    fn got(&mut self, a: u32, wide: bool) {
        let v = self.slot(a);
        if !self.alive(v, wide) { return self.kill(v, wide); }
        let x = self.wants(v);
        let d = self.dst(a, wide, x, &[]);
        self.get(d, wide, From::R(TMP));
        self.def(a, wide, d);
    }

    // ---- memory ----
    /// `ty` as in a descriptor, but i and j may be numbers with a point, too
    fn load(&mut self, ty: u8, x: Mem, a: u32, old: &[u8]) {
        let (v, wide) = (self.slot(a), matches!(ty, b'J' | b'D' | b'j'));
        if !self.alive(v, wide) { return self.kill(v, wide); }
        let fp = matches!(ty, b'F' | b'D') || matches!(ty, b'i' | b'j') && self.wants(v);
        let d = self.dst(a, wide, fp, old);
        let r = n(d);
        match ty {
            b'Z' => self.a.movzx(0, r, x), b'B' => self.a.movsx(0, false, r, x), b'S' => self.a.movsx(1, false, r, x), b'C' => self.a.movzx(1, r, x),
            _ if fp => self.a.sse(if wide { PF2 } else { PF3 }, 1, 0x10, false, r, x, 0),
            _ => self.a.mov(wide, r, x),
        }
        self.def(a, wide, d);
    }
    fn store(&mut self, ty: u8, x: Mem, v: u32) {
        let wide = matches!(ty, b'J' | b'D' | b'j');
        if let Some(k) = self.con(v, wide) { return match ty { b'Z' | b'B' => self.a.store8_i(x, k as u8), b'S' | b'C' => self.a.store16_i(x, k as u16), _ => self.put(x, wide, K(k)) }; }
        match ty {
            b'Z' | b'B' => { let r = self.place(v, false, false); self.a.store8(x, n(r)); }
            b'S' | b'C' => { let r = self.place(v, false, false); self.a.store16(x, n(r)); }
            _ => { let r = self.any(v, wide); self.put(x, wide, R(r)); }
        }
    }
    /// The object in r has a new reference.
    fn card(&mut self, r: u8) { self.a.mov(false, RCX, n(r)); self.card_at(); }
    /// The array in r has a new reference at x: a long one has cards for its elements (`heap::LONG`).
    fn card_of(&mut self, r: u8, x: Mem) {
        self.a.mov(false, RCX, n(r));
        self.a.alu_i(CMP, false, hp(n(r), 4), crate::heap::LONG as i32);
        let few = self.a.jcc8(BE);
        self.a.lea(true, RCX, x);
        self.a.alu(SUB, true, RCX, 13);
        self.a.alu_i(ADD, true, RCX, crate::heap::CARD as i32);
        self.a.to8(few);
        self.card_at();
    }
    fn card_at(&mut self) { self.a.shift_i(SHR, false, RCX, CARD_SHIFT as u8); self.a.alu(ADD, true, RCX, heapf(offset_of!(Heap, cards))); self.a.store8_i(at(RCX, 0), 1); }
    /// Where this element of an array is. Array and index are looked after; rax may be a part of the address.
    fn elem(&mut self, a: u32, i: u32, sh: u8) -> Mem {
        let r = self.place(a, false, false);
        self.solid(a, r);
        if let Some(k) = self.con(i, false).filter(|k| (0..1 << 24).contains(k)) {
            self.a.alu_i(CMP, false, hp(n(r), 4), k as i32);
            self.out(BE);
            return hp(n(r), 8 + ((k as u32) << sh));
        }
        let i = self.place(i, false, false);
        self.a.lea(true, RAX, idx(13, n(r), 0, 0));
        self.a.alu(CMP, false, n(i), at(RAX, 4));
        self.out(AE);
        idx(RAX, n(i), sh, 8)
    }
    /// The class of the object in r, to eax
    fn class(&mut self, r: u8) { self.a.mov(false, RAX, hp(n(r), 0)); self.a.shift_i(SHR, false, RAX, H_CLASS_SHIFT as u8); }

    // ---- numbers and addresses of this process ----
    /// Is this for a file? Then the code may name nothing that another process has somewhere else: it looks that up in a table in front of it (kept.rs).
    fn far_(&self) -> bool { self.vm.dj.far }
    /// Where the table says it
    fn link(&mut self, kind: Kind, id: u32) -> Rm { Rm::P(kept::link(self.vm, kind, id)) }
    /// If nobody has filled this place yet the interpreter does the instruction at hand.
    fn known_(&mut self, wide: bool, kind: Kind, id: u32) { let x = self.link(kind, id); self.a.alu_i(CMP, wide, x, 0); self.out(E); }
    /// Class c to a register. It may be NONE if it has not come yet.
    fn cls(&mut self, r: u8, c: ClassId) { if self.far_() { let x = self.link(Kind::Class, c); self.a.mov(false, r, x); } else { self.a.movi(r, c as u64); } }
    /// Is the class in eax this one?
    fn is(&mut self, c: ClassId) { if self.far_() { let x = self.link(Kind::Class, c); self.a.alu(CMP, false, RAX, x); } else { self.a.alu_i(CMP, false, RAX, c as i32); } }
    /// The first word of an object of class c, which rax loses for a file
    fn head(&mut self, to: Mem, c: ClassId) { if self.far_() { let x = self.link(Kind::Head, c); self.a.mov(false, RAX, x); self.a.store(false, to, RAX); } else { self.a.store_i(false, to, (c << H_CLASS_SHIFT) as i32); } }
    /// The class of `head`, to ecx
    fn made(&mut self, c: ClassId) { if self.far_() { let x = self.link(Kind::Head, c); self.a.mov(false, RCX, x); self.a.shift_i(SHR, false, RCX, H_CLASS_SHIFT as u8); } else { self.a.movi(RCX, c as u64); } }
    /// The number of a method to memory. For a file rax loses what it has.
    fn says(&mut self, to: Mem, m: MethodId) { if self.far_() { let x = self.link(Kind::Method, m); self.a.mov(false, RAX, x); self.a.store(false, to, RAX); } else { self.a.store_i(false, to, m as i32); } }
    /// Where static field f is, to rcx: `p`
    fn stat(&mut self, f: Field, p: u64, kind: Kind) { if self.far_() { let x = Rm::P(kept::field(self.vm, kind, f)); self.a.mov(true, RCX, x); self.a.test(true, RCX, RCX); self.out(E); } else { self.a.movi(RCX, p); } }

    // ---- names ----
    /// Is this class there already? Then what it has can be looked up without waking anybody.
    fn there(&mut self, d: &'static Dex, t: u32) -> bool { self.vm.there(d, t).is_some() }
    fn method(&mut self, d: &'static Dex, i: u32) -> u32 { self.vm.meant(d, i).map_or(0, |m| m + 1) }
    fn field(&mut self, d: &'static Dex, i: u32, st: bool) -> Option<Field> { self.vm.there(d, d.field_id(i).0)?; self.vm.resolve_field(d, i).ok().filter(|f| f.is_static() == st) }
    /// A static method or field of `owner` is meant, by the name of type t, which may be a class below it: what is between them may have one of its own with the same name some
    /// other time. A file has to know that the code relies on it.
    fn by_way(&mut self, t: u32, owner: ClassId) { if self.far_() { let c = self.ty(self.lv.dex, t); if c != 0 && c - 1 != owner { kept::layout(self.vm, c - 1); } } }
    /// Can there be no classes below this one?
    fn last(&self, c: ClassId) -> bool { let k = self.vm.cls(c); if k.is_array() { let e = self.vm.cls(k.elem()); e.prim != 0 || self.last(k.elem()) } else { k.access() & ACC_FINAL != 0 } }
    fn ty(&mut self, d: &'static Dex, i: u32) -> u32 { if !self.there(d, i) { return 0; } self.vm.resolve_type(d, i).map_or(0, |c| c + 1) }
    /// Can an object of this class (+ 1) be made without a function? And is the class ready?
    fn makes(&self, c: u32) -> (bool, bool) {
        if c == 0 { return (false, false); }
        let k = self.vm.cls(c - 1);
        let ready = k.status == Status::Initialized;
        (ready && k.access() & (ACC_ABSTRACT | ACC_INTERFACE) == 0 && k.flags & (CF_FINALIZABLE | CF_FINREF) != CF_FINALIZABLE && self.vm.heap.layouts[c as usize - 1].size <= LARGE, ready)
    }

    // ---- calls ----
    /// A function does this instruction, with the registers of the method in memory, and writes `to`.
    fn one(&mut self, to: Option<(u32, bool)>) {
        self.deep();
        self.sync();
        if self.s.head & 1 == 0 { let m = self.lv.m; self.says(m0(F_METHOD), m); self.s.head |= 1; }
        self.shout();
        self.a.movi(RDX, self.pc as u64);
        self.a.call(self.st.one);
        self.a.test(false, RAX, RAX);
        self.out(NE);
        self.forget();
        if let Some((v, w)) = to { self.kill(self.slot(v), w); }
    }
    /// The instruction behind a call that is done in place wants the result: which register is it for?
    fn result(&mut self) -> Option<u32> {
        let i = self.lv.c[*self.ps.get(self.n)? as usize];
        if !(0x0a..=0x0c).contains(&(i as u8)) { return None; }
        self.n += 1;
        Some((i >> 8) as u32)
    }
    /// The call at hand is a real one, and all registers are lost.
    fn shout(&mut self) { let pc = self.up.first().map_or(self.pc, |u| u.pc); self.loud.push(pc); }
    /// The cell of the instruction at hand, the one that it had when this was translated before
    fn cell(&mut self) -> u32 {
        let (m, pc) = (self.lv.m, self.pc);
        let k = match self.cells.iter().find(|c| c.0 == m && c.1 == pc) {
            Some(c) => c.2,
            None => { let k = if self.far_() { kept::cell(self.vm, m, pc) } else { cell(self.vm, m, pc) }; self.cells.push((m, pc, k)); k }
        };
        if self.up.is_empty() { self.sites.push(pc << 16 | k); }
        k
    }
    fn invoke(&mut self, kind: u8, range: bool) {
        let (pc, c) = (self.pc as usize, self.lv.c);
        let i = c[pc];
        let r = self.method(self.lv.dex, c[pc + 1] as u32);
        if r == 0 { self.cold += 1; return self.leave(); }
        let mut mm = r - 1;
        let count = if range { i >> 8 } else { i >> 12 } as usize;
        let list = c[pc + 2] as u32 | (i as u32 >> 8 & 15) << 16;
        let arg = |k: usize| if range { c[pc + 2] as u32 + k as u32 } else { list >> (k * 4) & 15 };
        if count > 64 { return self.leave(); }
        let vm: *mut Vm = self.vm;
        let vm = unsafe { &mut *vm };
        let x = vm.mth(mm);
        if kind == 1 {
            let sup = vm.cls(vm.mth(self.lv.m).class).sup;
            if vm.cls(x.class).is_interface() { if x.access() & ACC_ABSTRACT != 0 { mm = vm.select(sup, mm); } } else if x.bits & M_VIRTUAL != 0 { mm = vm.select(sup, mm); }
        }
        let x = vm.mth(mm);
        if kind == 3 && vm.cls(x.class).status != Status::Initialized { self.cold += 1; return self.leave(); }
        if kind == 3 { self.by_way(self.lv.dex.method_id(c[pc + 1] as u32).0, x.class); }
        // register, wide, with a point
        let (mut args, mut k) = (vec![], 0);
        if kind != 3 { args.push((arg(0), false, false)); k = 1; }
        for t in &vm.mshorty(mm)[1..] {
            let wide = matches!(t, b'J' | b'D');
            if k + wide as usize >= count || wide && arg(k + 1) != arg(k) + 1 { return self.leave(); }
            args.push((arg(k), wide, matches!(t, b'F' | b'D')));
            k += 1 + wide as usize;
        }
        if k != count { return self.leave(); }
        let mut o = 0;
        if kind != 3 {
            if self.con(arg(0), false).is_some() { return self.fail(); }
            o = self.place(arg(0), false, false);
            self.solid(arg(0), o);
        }
        if (kind == 0 || kind == 4) && x.access() & (ACC_PRIVATE | ACC_FINAL) == 0 && vm.cls(x.class).access() & ACC_FINAL == 0 {
            if let Some(k) = self.kind(self.slot(arg(0))) { mm = vm.select(k, mm); }
            else if x.access() & ACC_ABSTRACT == 0 && x.bits & M_OVER == 0 && !vm.cls(x.class).is_interface() {
                // nobody overrides it, so far
                if !self.more.sure.contains(&mm) { self.more.sure.push(mm); }
            } else {
                let site = self.cell();
                let j = vm.dj.j.as_ref().unwrap();
                let (k, cell) = (j.cells[site as usize].class, j.cells.at(site));
                let k = if self.far_() { kept::seen(self.vm, site) } else { k };
                let j = vm.dj.j.as_ref().unwrap();
                self.class(o);
                if self.hot && k != NONE && j.poly[site as usize] == 0 {
                    // there has only been one class
                    self.is(k);
                    let j = self.a.jcc_(NE);
                    let x = self.away(2);
                    self.outs.push((vec![Rel(j)], x));
                    mm = vm.select(k, mm);
                    // Code goes on if that was right. Otherwise the interpreter does, and it may come back to code further on: behind this
                    // call nobody can count on more than before, whatever the method would tell.
                    let (before, n) = (self.s.clone(), self.n);
                    self.direct(mm, kind, &args, o, Some(k));
                    // it never comes back, but another one would
                    if !self.live { self.deep(); return self.pass(before, n); }
                    let to = if self.n > n { let i = self.lv.c[self.ps[n] as usize]; Some((self.slot(i as u32 >> 8), i & 0xff == 0x0b)) } else { None };
                    self.s.solid = before.solid;
                    self.s.exact = before.exact;
                    if let Some((v, wide)) = to {
                        self.s.solid.retain(|x| *x != v && *x != v + wide as u16);
                        self.s.exact.retain(|x| x.0 != v && x.0 != v + wide as u16);
                        if let Some(i) = self.s.e.iter().position(|e| e.v == v && e.wide == wide && matches!(e.at, K(_))) { let K(k) = self.s.e[i].at else { unreachable!() }; let r = self.free(false); self.get(r, wide, From::K(k)); let i = self.s.e.iter().position(|e| e.v == v && e.wide == wide).unwrap(); self.s.e[i].at = R(r); }
                    }
                    return;
                } else {
                    self.a.alu(CMP, false, RAX, Rm::P(cell));
                    let j = self.a.jcc_(NE);
                    self.a.mov(false, RCX, Rm::P(cell + 4));
                    self.a.alu(ADD, true, RCX, field(offset_of!(Dj, recs)));
                    self.slow.push(Slow { j, back: self.a.len(), what: What::Miss(site, mm) });
                    return self.call(&args, None, None);
                }
            }
        }
        self.direct(mm, kind, &args, o, None);
    }
    /// A call of just this method. `k`: the class of the object, whose register is o, if it is known only for this call
    fn direct(&mut self, mm: MethodId, kind: u8, args: &[(u32, bool, bool)], o: u8, k: Option<ClassId>) {
        let vm: *mut Vm = self.vm;
        let vm = unsafe { &mut *vm };
        let x = vm.mth(mm);
        if x.flags & MF_CHECKED == 0 { analyse(vm, mm); }
        let f = x.flags;
        if f & (MF_GETTER | MF_SETTER | MF_NOP) != 0 && kind != 3 {
            let (off, ty) = (x.nat & 0xff_ffff, (x.nat >> 24) as u8);
            if self.far_() && f & (MF_GETTER | MF_SETTER) != 0 { kept::layout(self.vm, x.class); }
            if f & MF_GETTER != 0 { if let Some(d) = self.result() { self.load(ty, hp(n(o), off), d, &[o]); } }
            else if f & MF_SETTER != 0 { let v = args[1].0; self.store(ty, hp(n(o), off), v); if matches!(ty, b'L' | b'[') && self.con(v, false) != Some(0) { self.card(o); } }
            return;
        }
        if self.known(mm, args) { return; }
        if kind == 2 && x.class == vm.k.string && f & MF_CTOR != 0 && !self.twins(args[0].0) {
            // a string is made by another method, and takes the place of the object that is there for it
            let to = crate::natives::lang::string_factory(vm, mm);
            if vm.cls(vm.mth(to).class).status == Status::Initialized { let rec = rec_of(vm, to); if vm.dj.j.as_ref().unwrap().recs[rec as usize].code != self.st.redo { return self.call(&args[1..], Some(rec), Some(args[0].0)); } }
        }
        if f & (MF_NATIVE | MF_OVERRIDE) != 0 && f & (MF_HOOK | MF_SYNC | MF_ABSTRACT) == 0 && x.nat != 0 {
            let (leaf, quick) = vm.nats.kind(x.nat);
            if leaf || quick { return self.quick(mm, args, vm.nats.fns[x.nat as usize - 1], quick, vm.mshorty(mm)[0]); }
        }
        if let Some(lv) = self.small(mm) { return self.inside(mm, lv, args, k); }
        let rec = rec_of(vm, mm);
        self.call(args, Some(rec), None);
    }

    // ---- methods inside others ----
    /// May the code of this method lie inside that of the one at hand? It has to be small, go only forward, and all that it needs has to be there.
    fn small(&mut self, m: MethodId) -> Option<Lv> {
        let l = self.up.len();
        // one that calls itself lies in itself once
        if !self.hot || l >= SMALL.len() || self.nope.contains(&m) || self.up.iter().map(|u| u.lv.m).chain([self.lv.m]).filter(|x| *x == m).count() > 1 { return None; }
        let x = self.vm.mth(m);
        if x.code == 0 || x.flags & (MF_NATIVE | MF_OVERRIDE | MF_ABSTRACT | MF_HOOK | MF_SYNC) != 0 || x.ins() > 6 { return None; }
        let d = self.vm.dex(x.dex as u32);
        d.need_code(x.code);
        let ci = d.code(x.code);
        let base = self.lv.base + self.lv.nr + HDR;
        if ci.insns_size as usize > SMALL[l] || self.extra + ci.insns_size as usize > ALL || base + ci.regs as u32 + HDR > SLACK - 8 { return None; }
        let lv = level(self.vm, m, base, &[])?;
        if lv.not != (0, 0) || lv.loops.iter().any(|l| l.is_some()) { return None; }
        for b in 0..lv.seen.len() { if lv.seen[b] {
            let (mut p, e) = (lv.flow.at[b] as usize, lv.flow.at[b + 1] as usize);
            while p < e { if !lv.cold[p] && !self.easy(d, lv.c, p) { return None; } p += insn_len(lv.c, p); }
        } }
        Some(lv)
    }
    /// Can this instruction be done without a function that wants to see the frame, and without the interpreter?
    fn easy(&mut self, d: &'static Dex, c: &[u16], p: usize) -> bool {
        let (i, u) = (c[p], if p + 1 < c.len() { c[p + 1] as u32 } else { 0 });
        match i as u8 {
            0x00 => i == 0,
            0x0d | 0x1d | 0x1e | 0x24..=0x26 | 0x2b | 0x2c | 0xaa | 0xaf | 0xca | 0xcf | 0xfa..=0xff => false,
            0x1a => d.r_strings.get(u) != 0,
            0x1b => d.r_strings.get(u | (c[p + 2] as u32) << 16) != 0,
            0x1c => { let c = self.ty(d, u); c != 0 && unsafe { *self.vm.mirrors.at(c - 1) } != 0 }
            0x1f | 0x20 | 0x23 => self.ty(d, u) != 0,
            0x22 => { let c = self.ty(d, u); self.makes(c).0 }
            0x52..=0x5f => self.field(d, u, false).is_some(),
            0x60..=0x6d => self.field(d, u, true).is_some_and(|f| self.vm.cls(f.class()).status == Status::Initialized),
            op @ (0x6e..=0x72 | 0x74..=0x78) => { let m = self.method(d, u); m != 0 && (op != 0x71 && op != 0x77 || self.vm.cls(self.vm.mth(m - 1).class).status == Status::Initialized) }
            _ => true,
        }
    }
    /// The code of a method goes here, instead of a call.
    fn inside(&mut self, m: MethodId, mut lv: Lv, args: &[(u32, bool, bool)], k: Option<ClassId>) {
        let w = self.lv.flow.w;
        let mut keep = self.sets[self.n * w..][..w].to_vec();
        self.lv.flow.caught(self.lv.c, self.pc as usize, &mut keep);
        // its registers get what is in ours
        let (mut v, mut new, mut solid, mut exact) = (lv.nr - lv.ins, vec![], vec![], vec![]);
        for (a, wide, x) in args {
            let live = |v: u32| lv.flow.live[v as usize / 64] >> (v % 64) & 1 != 0;
            if live(v) || *wide && live(v + 1) {
                let (s, to) = (self.slot(*a), (lv.base + v) as u16);
                self.fit(s, *wide);
                let at = match self.from(&self.s, s, *wide) { From::R(r) => { self.pin |= 1 << r; R(r) } From::K(k) => K(k), From::M(_) => R(self.place(*a, *wide, *x)) };
                new.push(Ent { v: to, wide: *wide, dirty: true, at });
                if self.sure(s) { solid.push(to); }
                if let Some(k) = self.kind(s).or(if v == lv.nr - lv.ins { k } else { None }) { exact.push((to, k)); }
            }
            v += 1 + *wide as u32;
        }
        let ret = self.vm.mshorty(m)[0];
        if ret != b'V' { lv.to = self.result().map(|a| (self.slot(a), matches!(ret, b'J' | b'D'))).filter(|x| self.alive(x.0, x.1)); }
        self.more.inner.push(Inner { m, base: lv.base, up: self.lv.id, pc: self.pc as u16 });
        lv.id = self.more.inner.len() as u16;
        self.extra += lv.c.len();
        self.s.e.extend(new);
        self.s.solid.extend(solid);
        self.s.exact.extend(exact);
        self.s.head &= self.outer(self.up.len());
        let lv = std::mem::replace(&mut self.lv, lv);
        self.up.push(Up { lv, ps: std::mem::take(&mut self.ps), sets: std::mem::take(&mut self.sets), n: self.n, pc: self.pc, b: self.b, keep });
        self.poison(self.lv.base, self.lv.nr, 0);
        let ok = self.body();
        let u = self.up.pop().unwrap();
        let lv = std::mem::replace(&mut self.lv, u.lv);
        (self.ps, self.sets, self.n, self.pc, self.b, self.pin) = (u.ps, u.sets, u.n, u.pc, u.b, 0);
        if ok.is_none() { self.never(m); self.live = false; return; }
        // everybody who returns comes here
        if let Some(s) = lv.fall { self.s = s; self.live = true; self.trim(); }
        let mut es = lv.rets;
        if es.is_empty() { return; }
        for e in es.iter_mut() { self.tidy(&mut e.s); }
        let mut ss: Vec<St> = vec![];
        if self.live { ss.push(self.s.clone()); }
        ss.extend(es.iter().map(|e| e.s.clone()));
        let want = if ss.len() == 1 { ss.pop().unwrap() } else { let n = ss.len(); self.want(usize::MAX, &ss, n) };
        self.meet(want, es);
    }
    /// What stays of `St::head` when a method inside of number l begins, or ends
    fn outer(&self, l: usize) -> u32 { (4 << (3 * l)) - 1 }
    /// The method at hand lies in another one, and returns there.
    fn returns(&mut self, v: Option<(u32, bool)>) {
        let mut got = None;
        if let (Some((v, wide)), Some((to, _))) = (v, self.lv.to) {
            let s = self.slot(v);
            self.fit(s, wide);
            let at = match self.from(&self.s, s, wide) { From::R(r) => R(r), From::K(k) => K(k), From::M(_) => R(self.any(v, wide)) };
            got = Some((Ent { v: to, wide, dirty: true, at }, self.sure(s), self.kind(s)));
        }
        let (base, mut s) = (self.lv.base, std::mem::take(&mut self.s));
        s.e.retain(|e| (e.v as u32) < base);
        s.solid.retain(|v| (*v as u32) < base);
        s.exact.retain(|x| (x.0 as u32) < base);
        s.head &= self.outer(self.up.len() - 1);
        if let Some((_, w)) = self.lv.to { let to = self.lv.to.unwrap().0; s.kill(to, w); }
        if let Some((e, sure, kind)) = got { s.e.push(e); if sure { s.solid.push(e.v); } if let Some(k) = kind { s.exact.push((e.v, k)); } }
        if self.lv.seen[self.b + 1..].iter().any(|s| *s) { let j = self.a.jmp_(); self.lv.rets.push(Edge { s, j: vec![Rel(j)], sure: true }); } else { self.lv.fall = Some(s); }
        self.live = false;
    }
    /// Somebody may look: the frames say which methods these are, and where they are.
    fn frames(&mut self) {
        let l = self.up.len();
        for k in 0..=l {
            let lv = if k < l { &self.up[k].lv } else { &self.lv };
            let (base, nr, m) = (lv.base, lv.nr, lv.m);
            let word = |f: u32| at(RBX, (base as i32 + f as i32 - HDR as i32) * 4);
            let has = self.s.head >> (3 * k) & 7;
            if has & 1 == 0 { self.says(word(F_METHOD), m); }
            if k == l { self.a.store_i(false, word(F_PC), self.pc as i32); } else if has & 4 == 0 { self.a.store_i(false, word(F_PC), self.up[k].pc as i32); }
            // F_PREV of the next one, and no flags
            if has & 2 == 0 { self.a.store_i(true, word(HDR + nr + F_PREV), (nr + HDR) as i32); }
        }
        self.s.head = self.outer(l) & !(4 << (3 * l));
    }
    /// Can another register of the method have the same object?
    fn twins(&self, v: u32) -> bool {
        let (c, mut p) = (self.lv.c, 0);
        while p < c.len() {
            let i = c[p];
            let (d, s) = match i as u8 { 0x07 => (i >> 8 & 15, i >> 12), 0x08 => (i >> 8, c[p + 1]), 0x09 => (c[p + 1], c[p + 2]), _ => { p += insn_len(c, p); continue; } };
            if d as u32 == v || s as u32 == v { return true; }
            p += insn_len(c, p);
        }
        false
    }
    /// A native method that is a leaf, or nearly (`may` it fail, or make something?): nobody else can look meanwhile, so there is no frame.
    fn quick(&mut self, mm: MethodId, args: &[(u32, bool, bool)], f: NativeFn, may: bool, ret: u8) {
        for (v, wide, _) in args { self.fit(self.slot(*v), *wide); }
        if self.far_() { self.known_(true, Kind::Native, mm); }
        if may { self.pause(); }
        self.shout();
        // functions leave these two registers alone
        let stays = |e: &Ent| matches!(e.at, K(_) | R(6) | R(7));
        for i in 0..self.s.e.len() { let e = self.s.e[i]; if e.dirty && !stays(&e) && (may || self.alive(e.v, e.wide)) { self.put(m(e.v), e.wide, e.at); self.s.e[i].dirty = false; } }
        let d = (self.lv.base + self.lv.nr + HDR) as i32 * 4 + 12;
        let mut k = 0;
        for (v, wide, _) in args {
            let to = at(RBX, d + k * 4);
            match self.from(&self.s, self.slot(*v), *wide) { From::R(r) => self.put(to, *wide, R(r)), From::K(k) => self.put(to, *wide, K(k)), From::M(v) => { self.a.mov(*wide, RDX, m(v)); self.a.store(*wide, to, RDX); } }
            k += 1 + *wide as i32;
        }
        if self.far_() { let x = self.link(Kind::Native, mm); self.a.mov(true, RSI, x); } else { self.a.movi(RSI, f as usize as u64); }
        self.a.lea(true, RDX, at(RBX, d));
        self.a.call(if may { self.st.leafq } else { self.st.leaf });
        self.s.e.retain(stays);
        if may { self.out(NE); }
        match ret { b'Z' => self.truth(), b'V' => {} _ => if let Some(a) = self.result() { self.got(a, matches!(ret, b'J' | b'D')) } }
    }
    /// Methods that take this machine a few instructions. False: it has to be called.
    fn known(&mut self, mm: MethodId, args: &[(u32, bool, bool)]) -> bool {
        let vm: *mut Vm = self.vm;
        let vm = unsafe { &mut *vm };
        let x = vm.mth(mm);
        let c = vm.cls(x.class).desc();
        if !c.starts_with(b"Ljava/lang/") && c != b"Lsun/misc/Unsafe;" { return false; }
        let (name, sh, native) = (vm.mname(mm), vm.mshorty(mm), x.flags & (MF_NATIVE | MF_OVERRIDE) != 0);
        let v = |k: usize| args[k].0;
        match &c[if c[1] == b'j' { 11 } else { 1 }..c.len() - 1] {
            b"String" if native => match name {
                b"length" | b"isEmpty" | b"charAt" => { let o = self.place(v(0), false, false); self.string(name, o, v(args.len() - 1)); }
                b"hashCode" => {
                    let o = self.place(v(0), false, false);
                    self.a.mov(false, RAX, hp(n(o), vm.heap.str_count_off + 4));
                    self.a.test(false, RAX, RAX);
                    let j = self.a.jcc_(E);
                    self.slow.push(Slow { j, back: self.a.len(), what: What::Hash(n(o)) });
                    if let Some(a) = self.result() { self.got(a, false); }
                }
                b"equals" => {
                    let (o, y) = (self.place(v(0), false, false), self.place(v(1), false, false));
                    self.a.mov(false, RAX, n(o));
                    self.a.mov(false, RCX, n(y));
                    self.a.call(self.st.equal);
                    self.truth();
                }
                _ => return false,
            },
            b"Object" if name == b"getClass" => {
                let o = self.place(v(0), false, false);
                let Some(a) = self.result() else { return true };
                self.class(o);
                if self.far_() { self.a.mov(true, RCX, field(offset_of!(Dj, mirrors))); } else { self.a.movi(RCX, vm.mirrors.table() as u64); }
                self.a.mov(false, RDX, RAX);
                self.a.shift_i(SHR, false, RDX, 8);
                self.a.mov(true, RCX, idx(RCX, RDX, 3, 0));
                self.a.movzx(0, RDX, RAX);
                self.a.mov(false, RAX, idx(RCX, RDX, 2, 0));
                self.a.test(false, RAX, RAX);
                // whoever is the first one to ask has the object made
                self.n -= 1;
                self.out(E);
                self.n += 1;
                self.got(a, false);
                let r = self.slot(a);
                if self.lives(r) { self.s.solid.push(r); }
            }
            b"Class" if native && name == b"isInstance" => {
                let (o, y) = (self.place(v(0), false, false), self.place(v(1), false, false));
                self.a.alu(XOR, false, RAX, RAX);
                self.a.test(false, n(y), n(y));
                let null = self.a.jcc8(E);
                self.class(y);
                self.a.mov(false, RCX, hp(n(o), vm.k.o_class.id));
                // (that a class is one of itself is not in the table)
                self.a.alu(CMP, false, RAX, RCX);
                self.a.movi(RAX, 1);
                let same = self.a.jcc8(E);
                self.class(y);
                self.a.call(self.st.isa);
                self.a.to8(same);
                self.a.to8(null);
                self.truth();
            }
            b"Float" | b"Double" if native && matches!(name, b"floatToRawIntBits" | b"intBitsToFloat" | b"doubleToRawLongBits" | b"longBitsToDouble") => if let Some(a) = self.result() { self.mv(a, v(0), args[0].1); },
            b"Thread" if name == b"currentThread" => {
                self.a.mov(true, RAX, field(offset_of!(Dj, t)));
                self.a.mov(false, RAX, at(RAX, offset_of!(Thread, peer) as i32));
                if let Some(a) = self.result() { self.got(a, false); }
            }
            b"ref/Reference" if native && matches!(name, b"get" | b"getReferent") => {
                let o = self.place(v(0), false, false);
                if let Some(a) = self.result() { self.load(b'L', hp(n(o), vm.heap.referent_off), a, &[o]); }
            }
            b"Math" | b"StrictMath" => return self.math(name, sh, args),
            b"sun/misc/Unsafe" if native => return self.unsafe_(name, sh, args),
            _ => return false,
        }
        true
    }
    fn math(&mut self, name: &[u8], sh: &[u8], args: &[(u32, bool, bool)]) -> bool {
        let Some(&(v, ..)) = args.first() else { return false }; // random()
        let ty = sh[1];
        let w = matches!(ty, b'J' | b'D');
        match (name, ty) {
            (b"sqrt", b'D') => {
                let Some(a) = self.result() else { return true };
                let y = self.xsrc(v, true);
                let d = self.dst(a, true, true, &[]);
                self.a.sse(N, 1, 0x57, false, n(d), n(d), 0);
                self.xop(PF2, 0x51, n(d), y, true);
                self.def(a, true, d);
            }
            (b"floor" | b"ceil" | b"rint", b'D') if self.st.sse4 => {
                let Some(a) = self.result() else { return true };
                let r = self.place(v, true, true);
                let d = self.dst(a, true, true, &[r]);
                self.a.sse(P66, 3, 0x0b, false, n(d), n(r), 1);
                self.a.u8(match name { b"floor" => 9, b"ceil" => 10, _ => 8 });
                self.def(a, true, d);
            }
            (b"abs", b'I' | b'J') => {
                let Some(a) = self.result() else { return true };
                let r = self.place(v, w, false);
                self.a.mov(w, RAX, n(r));
                self.a.g3(NEG, w, RAX);
                self.a.cmov(S, w, RAX, n(r));
                self.got(a, w);
            }
            (b"abs", b'F' | b'D') => {
                let Some(a) = self.result() else { return true };
                let r = self.place(v, w, true);
                self.a.sse(N, 1, 0x28, false, 0, Rm::P(self.st.signs[w as usize]), 0);
                self.a.sse(N, 1, 0x55, false, 0, n(r), 0);
                let d = self.dst(a, w, true, &[r]);
                self.a.sse(N, 1, 0x28, false, n(d), 0, 0);
                self.def(a, w, d);
            }
            (b"max" | b"min", b'I' | b'J') => {
                let Some(a) = self.result() else { return true };
                let (x, y) = (self.place(v, w, false), self.place(args[1].0, w, false));
                self.a.mov(w, RAX, n(x));
                self.a.alu(CMP, w, RAX, n(y));
                self.a.cmov(if name == b"max" { LESS } else { G }, w, RAX, n(y));
                self.got(a, w);
            }
            _ => return false,
        }
        true
    }
    /// Fields and elements by their distance: this machine reads and writes them at once, and nobody else runs meanwhile.
    fn unsafe_(&mut self, name: &[u8], sh: &[u8], args: &[(u32, bool, bool)]) -> bool {
        let get = name.starts_with(b"get") && sh.len() == 3 && sh[1..] == *b"LJ";
        let put = name.starts_with(b"put") && sh.len() == 4 && sh[..3] == *b"VLJ";
        let cas = name.starts_with(b"compareAndSwap") && sh.len() == 5;
        if !get && !put && !cas { return false; }
        // where: rdx, and the lower half of the distance
        let o = self.place(args[1].0, false, false);
        let off = match self.con(args[2].0, true) { Some(k) if (0..1 << 24).contains(&k) => Some(k as u32), _ => { let r = self.place(args[2].0, true, false); self.a.mov(false, RCX, n(r)); None } };
        if off.is_none() { self.a.alu(ADD, true, RCX, 13); }
        self.a.lea(true, RDX, match off { Some(k) => hp(n(o), k), None => idx(RCX, n(o), 0, 0) });
        let p = at(RDX, 0);
        if get { if let Some(a) = self.result() { self.load(sh[0], p, a, &[o]); } return true; }
        let v = args[3].0;
        if put { self.store(sh[3], p, v); if sh[3] == b'L' && self.con(v, false) != Some(0) { self.card(o); } return true; }
        let w = sh[3] == b'J';
        let (e, v) = (self.place(v, w, false), self.place(args[4].0, w, false));
        self.a.alu(XOR, false, RAX, RAX);
        self.a.alu_m(CMP, w, p, n(e));
        let j = self.a.jcc8(NE);
        self.a.store(w, p, n(v));
        if sh[3] == b'L' { self.card(o); }
        self.a.movi(RAX, 1);
        self.a.to8(j);
        self.truth();
        true
    }
    fn string(&mut self, name: &[u8], o: u8, i: u32) {
        let (co, da) = (self.vm.heap.str_count_off, self.vm.heap.str_data_off);
        if name == b"charAt" {
            let i = self.place(i, false, false);
            self.a.mov(false, RAX, hp(n(o), co));
            self.a.lea(true, RCX, hp(n(o), da));
            self.a.shift_i(SHR, false, RAX, 1);
            // the lowest bit went to the carry: two bytes for a letter
            self.a.setcc(B, RDX);
            self.a.alu(CMP, false, n(i), RAX);
            self.out(AE);
            self.a.test8_i(Rm::R(RDX), 1);
            let j = self.a.jcc8(NE);
            self.a.movzx(0, RAX, idx(RCX, n(i), 0, 0));
            let e = self.a.jmp8();
            self.a.to8(j);
            self.a.movzx(1, RAX, idx(RCX, n(i), 1, 0));
            self.a.to8(e);
        } else {
            self.a.mov(false, RAX, hp(n(o), co));
            self.a.shift_i(SHR, false, RAX, 1);
            if name == b"isEmpty" { self.a.alu_i(CMP, false, RAX, 1); self.a.setcc(B, RAX); self.a.movzx(0, RAX, RAX); }
        }
        if name == b"isEmpty" { self.truth(); } else if let Some(d) = self.result() { self.got(d, false); }
    }
    /// A call. Without a record it is in rcx already. `made`: the register that gets the string, which is the result.
    fn call(&mut self, args: &[(u32, bool, bool)], rec: Option<u32>, made: Option<u32>) {
        let (w, st) = (self.lv.flow.w, self.st);
        self.shout();
        let code = rec.map_or(0, |r| self.vm.dj.j.as_ref().unwrap().recs[r as usize].code);
        for (v, wide, _) in args { self.fit(self.slot(*v), *wide); }
        // if somebody else ends such a call, they look at all registers
        if code == st.redo || made.is_some() { self.sync(); }
        if code == st.redo {
            // the interpreter makes this call each time
            self.deep();
            let j = self.a.jmp_();
            self.outs(j);
            self.forget();
            self.s.head |= 3;
            return self.mark(self.pc + 3);
        }
        // For a file: who is called may not be known there yet. Then the interpreter makes the call (`Kind::Rec`), or, where the arguments could not be found again,
        // it does the whole instruction.
        let to = rec.map(|r| self.vm.dj.j.as_ref().unwrap().recs[r as usize].m);
        let sure = [st.nativev, st.native4, st.leafv].contains(&code) || args.len() > 6 || made.is_some();
        let kind = if sure { Kind::Sure } else { Kind::Rec };
        if let (true, true, Some(to)) = (self.far_(), sure, to) { self.known_(true, kind, to); }
        // functions find their arguments in memory
        let slow = [st.nativev, st.native4, st.leafv].contains(&code);
        // what is needed when it comes back, or when an exception comes instead
        let mut need = self.sets[self.n * w..][..w].to_vec();
        self.lv.flow.caught(self.lv.c, self.pc as usize, &mut need);
        let has = |g: &Self, v: u16| if (v as u32) < g.lv.base { g.lives(v) } else { let v = (v as u32 - g.lv.base) as usize; v / 64 < w && need[v / 64] >> (v % 64) & 1 != 0 };
        for i in 0..self.s.e.len() { let e = self.s.e[i]; if e.dirty && (has(self, e.v) || e.wide && has(self, e.v + 1)) { self.put(m(e.v), e.wide, e.at); self.s.e[i].dirty = false; } }
        self.frames();
        let d = (self.lv.base + self.lv.nr + HDR) as i32 * 4;
        if made.is_some() { self.a.store_i(false, at(RBX, d + (F_FLAGS as i32 - HDR as i32) * 4), FF_STRINIT as i32); }
        let (mut l, mut at_, mut far) = (vec![], 0, false);
        for (k, (v, wide, x)) in args.iter().enumerate() {
            let f = self.from(&self.s, self.slot(*v), *wide);
            if !slow && k < 6 { l.push((if *x { 8 + k } else { k } as u8, f, *wide)); }
            else {
                let to = match rec {
                    Some(r) => at(RBX, d + at_ * 4 + self.vm.dj.j.as_ref().unwrap().recs[r as usize].off as i32),
                    None => { if !far { self.a.mov(false, RAX, at(RCX, offset_of!(Rec, off) as i32)); far = true; } idx(RBX, RAX, 0, d + at_ * 4) }
                };
                match f { From::R(r) => self.put(to, *wide, R(r)), From::K(k) => self.put(to, *wide, K(k)), From::M(v) => { self.a.mov(*wide, RDX, m(v)); self.a.store(*wide, to, RDX); } }
            }
            at_ += 1 + *wide as i32;
        }
        self.moves(l);
        if let (true, Some(to)) = (self.far_(), to) { let x = self.link(kind, to); self.a.mov(true, RCX, x); }
        else if let Some(r) = rec { let a = self.vm.dj.j.as_ref().unwrap().recs.at(r); self.a.movi(RCX, a); }
        self.a.alu_i(ADD, true, RBX, d);
        if slow { self.a.call(st.native); } else { self.a.call_r(at(RCX, 0)); }
        self.a.alu_i(SUB, true, RBX, d);
        self.forget();
        for e in self.s.e.iter_mut() { e.dirty = false; }
        if let Some(v) = made { let v = self.slot(v); self.a.store(false, m(v), RAX); self.kill(v, false); self.s.solid.push(v); self.s.head &= !(2 << (3 * self.up.len())); }
        self.mark(self.pc + 3);
    }

    // ---- instructions ----
    fn ins(&mut self) {
        let (pc, c) = (self.pc as usize, self.lv.c);
        let i = c[pc];
        let op = i as u8;
        let u = |k: usize| c[pc + k];
        let (aa, a4, b4) = ((i >> 8) as u32, (i >> 8 & 15) as u32, (i >> 12) as u32);
        let u1 = if pc + 1 < c.len() { u(1) } else { 0 };
        let (bb, cc) = ((u1 & 255) as u32, (u1 >> 8) as u32);
        let long = |k: usize| u(k) as u32 | (u(k + 1) as u32) << 16;
        let to = |d: i32| (pc as i32 + d) as usize;
        const IF: [u8; 6] = [E, NE, LESS, GE, G, LE];
        const TY: [u8; 7] = *b"ijLZBCS";
        if let Some((v, wide, k)) = constant(c, pc) { return self.defk(v, wide, k); }
        match op {
            0x00 => if i != 0 { self.live = false; },
            0x01 | 0x07 => self.mv(a4, b4, false),
            0x02 | 0x08 => self.mv(aa, u1 as u32, false),
            0x03 | 0x09 => self.mv(u1 as u32, u(2) as u32, false),
            0x04 => self.mv(a4, b4, true),
            0x05 => self.mv(aa, u1 as u32, true),
            0x06 => self.mv(u1 as u32, u(2) as u32, true),
            0x0a => self.yes(aa),
            0x0c => self.got(aa, false),
            0x0b => self.got(aa, true),
            0x0d => {
                let d = self.dst(aa, false, false, &[]);
                self.a.mov(true, RCX, field(offset_of!(Dj, t)));
                let e = at(RCX, offset_of!(Thread, exc) as i32);
                self.a.mov(false, n(d), e);
                self.a.store_i(false, e, 0);
                self.def(aa, false, d);
            }
            0x0e..=0x11 if !self.up.is_empty() => self.returns(if op == 0x0e { None } else { Some((aa, op == 0x10)) }),
            0x0e..=0x11 => {
                if op != 0x0e { let (v, wide) = (self.slot(aa), op == 0x10); self.fit(v, wide); let f = self.from(&self.s, v, wide); self.get(TMP, wide, f); }
                self.a.ret();
                self.live = false;
            }
            0x1a | 0x1b => {
                let ix = if op == 0x1a { u1 as u32 } else { long(1) };
                let s = self.lv.dex.r_strings.get(ix);
                if s == 0 { self.cold += 1; return self.one(Some((aa, false))); }
                if self.far_() {
                    // (file and number do not fit into one word: the book knows whose string it is)
                    let x = kept::string(self.vm, self.lv.dex.id, ix);
                    self.a.mov(false, RAX, Rm::P(x));
                    self.a.test(false, RAX, RAX);
                    self.out(E);
                    return self.there_is(aa, Rm::R(RAX));
                }
                let key = (self.lv.dex.id, ix);
                let j = self.vm.dj.j.as_mut().unwrap();
                let k = match j.litmap.get(&key) { Some(k) => *k, None => { let k = j.lits.push(s); j.strs.push(key); j.litmap.insert(key, k); k } };
                let from = j.lits.at(k);
                self.there_is(aa, Rm::P(from));
            }
            0x1c => {
                let c = self.ty(self.lv.dex, u1 as u32);
                if c == 0 || unsafe { *self.vm.mirrors.at(c - 1) } == 0 { self.cold += 1; return self.one(Some((aa, false))); }
                if self.far_() { let x = self.link(Kind::Mirror, c - 1); self.a.mov(true, RCX, x); self.a.test(true, RCX, RCX); self.out(E); } else { self.a.movi(RCX, self.vm.mirrors.at(c - 1) as u64); }
                self.there_is(aa, Rm::M(at(RCX, 0)));
            }
            0x1d | 0x1e => {
                let o = self.place(aa, false, false);
                self.solid(aa, o);
                let h = hp(n(o), 0);
                self.a.mov(false, RAX, h);
                let j;
                if op == 0x1d {
                    self.a.test_m(RAX, field(offset_of!(Dj, free)));
                    j = self.a.jcc_(NE);
                    self.a.alu(OR, false, RAX, field(offset_of!(Dj, lock)));
                } else {
                    self.a.mov(false, RCX, RAX);
                    self.a.alu_i(AND, false, RCX, (H_OWNER_MASK | H_FAT) as i32);
                    self.a.alu(CMP, false, RCX, field(offset_of!(Dj, lock)));
                    j = self.a.jcc_(NE);
                    self.a.alu(XOR, false, RAX, RCX);
                }
                self.a.store(false, h, RAX);
                let x = self.away(0);
                self.slow.push(Slow { j, back: self.a.len(), what: if op == 0x1d { What::Lock(n(o), x) } else { What::Unlock(n(o), x) } });
            }
            0x26 => self.one(None),
            0x1f => {
                let c = self.ty(self.lv.dex, u1 as u32);
                if c == 0 { self.cold += 1; return self.one(None); }
                let c = c - 1;
                if self.con(aa, false).is_some() || c == self.vm.k.object { return; }
                let v = self.slot(aa);
                if let Some(k) = self.kind(v) { if k == c || self.vm.instance_of(k, c) { return; } }
                let o = self.place(aa, false, false);
                let null = if self.sure(v) { None } else { self.a.test(false, n(o), n(o)); Some(self.a.jcc8(E)) };
                self.class(o);
                self.is(c);
                let j = self.a.jcc_(NE);
                if self.last(c) { self.outs(j); } else { let x = self.away(0); self.slow.push(Slow { j, back: self.a.len(), what: What::Cast(c, x) }); }
                if let Some(e) = null { self.a.to8(e); }
            }
            0x20 => {
                let c = self.ty(self.lv.dex, u1 as u32);
                if c == 0 { self.cold += 1; return self.one(Some((a4, false))); }
                let c = c - 1;
                // (whether an object is of a class that nobody has asked for here is not known)
                if self.far_() { let x = self.link(Kind::Class, c); self.a.alu_i(CMP, false, x, -1); self.out(E); }
                let o = self.place(b4, false, false);
                if let Some((k, t)) = self.fused(a4) {
                    // only the branch wants to know it
                    let yes = k == 1;
                    if k > 1 { self.a.alu(XOR, false, RAX, RAX); }
                    self.a.test(false, n(o), n(o));
                    if yes {
                        let no = self.a.jcc_(E);
                        self.class(o);
                        self.is(c);
                        self.branch(E, t, None);
                        if !self.last(c) {
                            self.cls(RCX, c);
                            self.a.call(self.st.isa);
                            self.branch(NE, t, None);
                        }
                        self.a.to(no);
                    } else if k == 0 {
                        self.branch(E, t, None);
                        self.class(o);
                        self.is(c);
                        if self.last(c) { self.branch(NE, t, None); return; }
                        let j = self.a.jcc_(E);
                        self.cls(RCX, c);
                        self.a.call(self.st.isa);
                        self.branch(E, t, None);
                        self.a.to(j);
                    } else {
                        // less, greater: nobody writes that, but it means something
                        let e = self.a.jcc8(E);
                        self.class(o);
                        self.cls(RCX, c);
                        self.a.call(self.st.isa);
                        self.a.to8(e);
                        self.a.test(false, RAX, RAX);
                        self.branch(IF[k], t, None);
                    }
                    return;
                }
                let d = self.free(false);
                self.a.alu(XOR, false, n(d), n(d));
                self.a.test(false, n(o), n(o));
                let e = self.a.jcc8(E);
                self.class(o);
                self.is(c);
                if self.last(c) { let j = self.a.jcc8(NE); self.a.movi(n(d), 1); self.a.to8(j); }
                else {
                    let j = self.a.jcc_(NE);
                    self.a.movi(n(d), 1);
                    self.slow.push(Slow { j, back: self.a.len(), what: What::Inst(n(d), c) });
                }
                self.a.to8(e);
                self.def(a4, false, d);
            }
            0x21 => { let o = self.place(b4, false, false); self.solid(b4, o); self.load(b'I', hp(n(o), 4), a4, &[o]); }
            0x22 => {
                let c = self.ty(self.lv.dex, u1 as u32);
                let v = self.slot(aa);
                let (easy, ready) = self.makes(c);
                if !easy {
                    if !ready { self.cold += 1; }
                    self.one(Some((aa, false)));
                    return self.s.solid.push(v);
                }
                let c = c - 1;
                if self.far_() { self.known_(false, Kind::Head, c); }
                self.pause();
                let d = self.dst(aa, false, false, &[]);
                let size = (self.vm.heap.layouts[c as usize].size + 3) & !3;
                self.a.mov(false, n(d), heapf(offset_of!(Heap, bump)));
                self.a.lea(false, RCX, at(n(d), size as i32));
                self.a.alu(CMP, false, RCX, heapf(offset_of!(Heap, limit)));
                let j = self.a.jcc_(ABOVE);
                self.a.store(false, heapf(offset_of!(Heap, bump)), RCX);
                self.head(hp(n(d), 0), c);
                self.slow.push(Slow { j, back: self.a.len(), what: What::Obj(n(d), c) });
                self.def(aa, false, d);
                self.s.solid.push(v);
                self.s.exact.push((v, c));
            }
            0x23 => {
                let c = self.ty(self.lv.dex, u1 as u32);
                let v = self.slot(a4);
                if c == 0 { self.cold += 1; self.one(Some((a4, false))); return self.s.solid.push(v); }
                let c = c - 1;
                if self.far_() { self.known_(false, Kind::Head, c); }
                self.pause();
                let sh = self.vm.heap.layouts[c as usize].shift;
                let most = (LARGE as i64 - 8) >> sh;
                let k = self.con(b4, false);
                let many = match k { Some(k) => Op::I(k as i32), None => { let r = self.place(b4, false, false); Op::Rm(Rm::R(n(r))) } };
                let d = self.dst(a4, false, false, &[]);
                let mut js = vec![];
                match (k, many) {
                    (Some(k), _) if !(0..=most).contains(&k) => js.push(self.a.jmp_()),
                    (Some(k), _) => { self.a.mov(false, n(d), heapf(offset_of!(Heap, bump))); self.a.lea(false, RCX, at(n(d), ((8 + (k << sh) + 3) & !3) as i32)); }
                    (_, Op::Rm(Rm::R(r))) => {
                        self.a.alu_i(CMP, false, r, most as i32);
                        js.push(self.a.jcc_(ABOVE));
                        self.a.mov(false, n(d), heapf(offset_of!(Heap, bump)));
                        if sh > 1 { self.a.lea(false, RCX, idx(n(d), r, sh, 8)); } else {
                            // rounded up to four bytes
                            self.a.lea(false, RCX, if sh == 0 { at(r, 11) } else { idx(r, r, 0, 11) });
                            self.a.alu_i(AND, false, RCX, -4);
                            self.a.alu(ADD, false, RCX, n(d));
                        }
                    }
                    _ => unreachable!(),
                }
                if js.is_empty() || k.is_none() {
                    self.a.alu(CMP, false, RCX, heapf(offset_of!(Heap, limit)));
                    js.push(self.a.jcc_(ABOVE));
                    self.a.store(false, heapf(offset_of!(Heap, bump)), RCX);
                    self.head(hp(n(d), 0), c);
                    match many { Op::Rm(Rm::R(r)) => self.a.store(false, hp(n(d), 4), r), Op::I(k) => if k != 0 { self.a.store_i(false, hp(n(d), 4), k) }, _ => {} }
                }
                let x = self.away(0);
                for j in js { self.slow.push(Slow { j, back: self.a.len(), what: What::Arr { d: n(d), c, n: many, x } }); }
                self.def(a4, false, d);
                self.s.solid.push(v);
                self.s.exact.push((v, c));
            }
            0x24 | 0x25 => { self.one(None); self.a.mov(true, RAX, field(offset_of!(Dj, val))); }
            0x28 => self.goto(to((i as i16 >> 8) as i32)),
            0x29 => self.goto(to(u1 as i16 as i32)),
            0x2a => self.goto(to(long(1) as i32)),
            0x2b => {
                let p = to(long(1) as i32);
                let at32 = |k: usize| (c[k] as u32 | (c[k + 1] as u32) << 16) as i32;
                let (many, first) = (c[p + 1] as usize, at32(p + 2));
                if many == 0 { return; }
                let r = self.place(aa, false, false);
                self.a.lea(false, RCX, at(n(r), first.wrapping_neg()));
                self.a.alu_i(CMP, false, RCX, many as i32);
                let end = self.a.jcc_(AE);
                let l = self.a.lea_(RAX);
                self.a.movsx(2, true, RCX, idx(RAX, RCX, 2, 0));
                self.a.alu(ADD, true, RCX, RAX);
                self.a.jmp_r(RCX);
                self.a.to(l);
                let tab = self.a.len();
                let mut by: Vec<(usize, Vec<Jump>)> = vec![];
                for k in 0..many { let t = to(at32(p + 4 + k * 2)); let j = Tab(self.a.len(), tab); self.a.u32(0); match by.iter_mut().find(|x| x.0 == t) { Some(x) => x.1.push(j), None => by.push((t, vec![j])) } }
                let s = self.s.clone();
                for (t, j) in by { self.edge(j, t, &s, true); }
                self.a.to(end);
            }
            0x2c => {
                let p = to(long(1) as i32);
                let many = c[p + 1] as usize;
                let at32 = |k: usize| (c[k] as u32 | (c[k + 1] as u32) << 16) as i32;
                let v: Vec<(i32, usize)> = (0..many).map(|k| (at32(p + 2 + k * 2), to(at32(p + 2 + (many + k) * 2)))).collect();
                let r = self.place(aa, false, false);
                self.sparse(n(r), &v);
            }
            0x2d..=0x30 => {
                let (dbl, g) = (op > 0x2e, op & 1 == 0);
                let (x, y) = if g { (cc, bb) } else { (bb, cc) };
                let r = self.place(x, dbl, true);
                let y = self.xsrc(y, dbl);
                self.xop(if dbl { P66 } else { N }, 0x2e, n(r), y, dbl);
                match self.fused(aa) {
                    Some((0, t)) => { let j = self.a.jcc_(P_); self.branch(E, t, None); self.a.to(j); }
                    Some((1, t)) => { self.branch(P_, t, None); self.branch(NE, t, None); }
                    Some((k, t)) => self.branch(if g { [ABOVE, BE, B, AE] } else { [B, AE, ABOVE, BE] }[k - 2], t, None),
                    None => if g { self.three(aa, B, ABOVE) } else { self.three(aa, ABOVE, B) },
                }
            }
            0x31 => {
                let turned = self.cmp(true, Y::V(bb), Y::V(cc));
                match self.fused(aa) {
                    Some((k, t)) => self.branch(if turned { [E, NE, G, LE, LESS, GE][k] } else { IF[k] }, t, None),
                    None => if turned { self.three(aa, LESS, G) } else { self.three(aa, G, LESS) },
                }
            }
            0x32..=0x37 => {
                let k = op as usize - 0x32;
                let turned = self.cmp(false, Y::V(a4), Y::V(b4));
                self.branch(if turned { [E, NE, G, LE, LESS, GE][k] } else { IF[k] }, to(u1 as i16 as i32), None);
            }
            0x38..=0x3d => {
                self.cmp(false, Y::V(aa), Y::I(0));
                let v = self.slot(aa);
                let mut s = None;
                if op == 0x39 { let mut t = self.s.clone(); t.solid.push(v); s = Some(t); }
                self.branch(IF[op as usize - 0x38], to(u1 as i16 as i32), s);
                if op == 0x38 { self.s.solid.push(v); }
            }
            0x44..=0x4a => { let ty = TY[op as usize - 0x44]; let x = self.elem(bb, cc, ty_shift(ty.to_ascii_uppercase())); self.load(ty, x, aa, &[]); }
            0x4d if self.con(aa, false) != Some(0) => {
                let (a, v) = (self.place(bb, false, false), self.place(aa, false, false));
                self.solid(bb, a);
                // may it be there?
                let sure = match self.kind(self.slot(bb)) { Some(ac) => { let e = self.vm.cls(ac).elem(); e == self.vm.k.object || matches!(self.kind(self.slot(aa)), Some(k) if k == e || self.vm.instance_of(k, e)) } None => false };
                if !sure {
                    let site = self.cell();
                    let cell = self.vm.dj.j.as_ref().unwrap().cells.at(site);
                    let vs = self.slot(aa);
                    let null = if self.sure(vs) { None } else { self.a.test(false, n(v), n(v)); Some(self.a.jcc8(E)) };
                    let x = self.away(0);
                    let mut js = vec![];
                    for (r, at) in [(a, cell), (v, cell + 4)] { self.class(r); self.a.alu(CMP, false, RAX, Rm::P(at)); js.push(self.a.jcc_(NE)); }
                    if let Some(e) = null { self.a.to8(e); }
                    for j in js { self.slow.push(Slow { j, back: self.a.len(), what: What::Fits { a: n(a), v: n(v), site, x } }); }
                }
                let x = self.elem(bb, cc, 2);
                self.a.store(false, x, n(v));
                self.card_of(a, x);
            }
            0x4b..=0x51 => { let ty = TY[op as usize - 0x4b]; let x = self.elem(bb, cc, ty_shift(ty.to_ascii_uppercase())); self.store(ty, x, aa); }
            0x52..=0x5f => {
                let get = op < 0x59;
                let Some(f) = self.field(self.lv.dex, u1 as u32, false) else { self.cold += 1; return self.one(get.then_some((a4, op == 0x53))) };
                let (off, ty) = (f.off(), f.ty());
                if self.far_() { kept::layout(self.vm, f.class()); }
                if self.con(b4, false).is_some() { return self.fail(); }
                if matches!(ty, b'J' | b'D') != matches!(op, 0x53 | 0x5a) { return self.leave(); }
                let o = self.place(b4, false, false);
                self.solid(b4, o);
                if get { self.load(ty, hp(n(o), off), a4, &[o]); } else { self.store(ty, hp(n(o), off), a4); if op == 0x5b && self.con(a4, false) != Some(0) { self.card(o); } }
            }
            0x60..=0x6d => {
                let get = op < 0x67;
                let Some(f) = self.field(self.lv.dex, u1 as u32, true).filter(|f| self.vm.cls(f.class()).status == Status::Initialized) else { self.cold += 1; return self.one(get.then_some((aa, op == 0x61))) };
                self.by_way(self.lv.dex.field_id(u1 as u32).0, f.class());
                let ty = f.ty();
                let wide = matches!(ty, b'J' | b'D');
                if wide != matches!(op, 0x61 | 0x68) { return self.leave(); }
                let place = self.vm.cls(f.class()).statics() + f.off();
                let p = self.vm.slots.at(place) as u64;
                if get { self.stat(f, p, Kind::Static); return self.load(match ty { b'F' | b'D' | b'J' => ty, _ => b'I' }, at(RCX, 0), aa, &[]); }
                let con = self.con(aa, wide);
                // whoever writes a reference tells the collector, and has to find how, too
                let kind = if op == 0x69 { Kind::Holder } else { Kind::Static };
                if let Some(k) = con { self.stat(f, p, kind); self.put(at(RCX, 0), wide, K(match ty { b'Z' => k & 0xff, b'B' => k as i8 as i64, b'C' => k & 0xffff, b'S' => k as i16 as i64, _ => k })); }
                else if matches!(ty, b'Z' | b'B' | b'C' | b'S') {
                    let r = n(self.place(aa, false, false));
                    match ty { b'Z' => self.a.movzx(0, RAX, r), b'B' => self.a.movsx(0, false, RAX, r), b'C' => self.a.movzx(1, RAX, r), _ => self.a.movsx(1, false, RAX, r) }
                    self.stat(f, p, kind);
                    self.a.store(false, at(RCX, 0), RAX);
                } else { let r = self.any(aa, wide); self.stat(f, p, kind); self.put(at(RCX, 0), wide, R(r)); }
                if op == 0x69 && con != Some(0) {
                    // the collector wants to hear of it once
                    if self.far_() { let x = kept::field(self.vm, kind, f); self.a.mov(true, RCX, Rm::P(x + 8)); } else { self.a.movi(RCX, self.vm.slots.flag(place) as u64); }
                    self.a.alu8_i(CMP, at(RCX, 0), 0);
                    let j = self.a.jcc8(NE);
                    if self.far_() { let x = kept::field(self.vm, kind, f); self.a.mov(false, RCX, Rm::P(x + 16)); } else { self.a.movi(RCX, place as u64); }
                    self.a.call(self.st.dirty);
                    self.a.to8(j);
                }
            }
            0x6e..=0x72 => self.invoke(op - 0x6e, false),
            0x74..=0x78 => self.invoke(op - 0x74, true),
            0x7b | 0x7c => self.un(if op == 0x7b { NEG } else { NOT }, false, a4, b4),
            0x7d | 0x7e => self.un(if op == 0x7d { NEG } else { NOT }, true, a4, b4),
            0x7f | 0x80 => {
                let dbl = op == 0x80;
                let r = self.place(b4, dbl, true);
                let d = self.dst(a4, dbl, true, &[r]);
                self.get(d, dbl, From::R(r));
                self.a.sse(N, 1, 0x57, false, n(d), Rm::P(self.st.signs[dbl as usize]), 0);
                self.def(a4, dbl, d);
            }
            0x81 => {
                if let Some(k) = self.con(b4, false) { return self.defk(a4, true, k); }
                let Op::Rm(x) = self.src(Y::V(b4), false) else { unreachable!() };
                let old = if let Rm::R(r) = x { vec![numb(r)] } else { vec![] };
                let d = self.dst(a4, true, false, &old);
                self.a.movsx(2, true, n(d), x);
                self.def(a4, true, d);
            }
            0x82 | 0x83 | 0x85 | 0x86 => {
                let (from, dbl) = (op > 0x84, op == 0x83 || op == 0x86);
                if let Some(k) = self.con(b4, from) { return self.defk(a4, dbl, if dbl { (k as f64).to_bits() as i64 } else { (k as f32).to_bits() as i32 as i64 }); }
                let Op::Rm(x) = self.src(Y::V(b4), from) else { unreachable!() };
                let d = self.dst(a4, dbl, true, &[]);
                self.a.sse(N, 1, 0x57, false, n(d), n(d), 0);
                self.a.sse(if dbl { PF2 } else { PF3 }, 1, 0x2a, from, n(d), x, 0);
                self.def(a4, dbl, d);
            }
            0x84 => {
                if let Some(k) = self.con(b4, true) { return self.defk(a4, false, k as i32 as i64); }
                let Op::Rm(x) = self.src(Y::V(b4), true) else { unreachable!() };
                let old = if let Rm::R(r) = x { vec![numb(r)] } else { vec![] };
                let d = self.dst(a4, false, false, &old);
                self.a.mov(false, n(d), x);
                self.def(a4, false, d);
            }
            0x87 | 0x88 | 0x8a | 0x8b => {
                let (l, dbl) = (matches!(op, 0x88 | 0x8b), op > 0x89);
                let r = n(self.place(b4, dbl, true));
                self.a.sse(if dbl { PF2 } else { PF3 }, 1, 0x2c, l, RAX, r, 0);
                // this is what comes out of everything that has no place in it
                if l { self.a.movi(RCX, 1 << 63); self.a.alu(CMP, true, RAX, RCX); } else { self.a.alu_i(CMP, false, RAX, i32::MIN); }
                let j = self.a.jcc_(E);
                self.slow.push(Slow { j, back: self.a.len(), what: What::Big(r, dbl as usize * 2 + l as usize) });
                self.got(a4, l);
            }
            0x89 | 0x8c => {
                let from = op == 0x8c;
                let y = self.xsrc(b4, from);
                let d = self.dst(a4, !from, true, &[]);
                self.a.sse(N, 1, 0x57, false, n(d), n(d), 0);
                self.xop(if from { PF2 } else { PF3 }, 0x5a, n(d), y, from);
                self.def(a4, !from, d);
            }
            0x8d..=0x8f => {
                if let Some(k) = self.con(b4, false) { return self.defk(a4, false, match op { 0x8d => k as i8 as i64, 0x8e => k as u16 as i64, _ => k as i16 as i64 }); }
                let r = self.place(b4, false, false);
                let d = self.dst(a4, false, false, &[r]);
                match op { 0x8d => self.a.movsx(0, false, n(d), n(r)), 0x8e => self.a.movzx(1, n(d), n(r)), _ => self.a.movsx(1, false, n(d), n(r)) }
                self.def(a4, false, d);
            }
            0x90..=0x9a => self.int(op - 0x90, false, aa, bb, Y::V(cc)),
            0xb0..=0xba => self.int(op - 0xb0, false, a4, a4, Y::V(b4)),
            0x9b..=0xa5 => self.int(op - 0x9b, true, aa, bb, Y::V(cc)),
            0xbb..=0xc5 => self.int(op - 0xbb, true, a4, a4, Y::V(b4)),
            0xaa | 0xaf => self.one(Some((aa, op == 0xaf))),
            0xca | 0xcf => self.one(Some((a4, op == 0xcf))),
            0xa6..=0xa9 | 0xab..=0xae | 0xc6..=0xc9 | 0xcb..=0xce => {
                const OPS: [u8; 4] = [0x58, 0x5c, 0x59, 0x5e];
                let (k, a, x, y) = if op < 0xb0 { (op - 0xa6, aa, bb, cc) } else { (op - 0xc6, a4, a4, b4) };
                self.fl(OPS[k as usize % 5], k > 4, a, x, y);
            }
            // the second of them is a constant minus something
            0xd0..=0xd7 => { let k = u1 as i16 as i64; if op == 0xd1 { self.bin(SUB, false, a4, Y::I(k), Y::V(b4)) } else { self.int(op - 0xd0, false, a4, b4, Y::I(k)) } }
            0xd8..=0xe2 => { let k = (u1 as i16 >> 8) as i64; if op == 0xd9 { self.bin(SUB, false, aa, Y::I(k), Y::V(bb)) } else { self.int(op - 0xd8, false, aa, bb, Y::I(k)) } }
            _ => self.leave(),
        }
    }
    /// An object that is known to be there comes from memory.
    fn there_is(&mut self, a: u32, x: Rm) {
        let d = self.dst(a, false, false, &[]);
        self.a.mov(false, n(d), x);
        self.def(a, false, d);
        let v = self.slot(a);
        self.s.solid.push(v);
    }
    fn sparse(&mut self, r: u8, v: &[(i32, usize)]) {
        if v.len() <= 4 { for (k, t) in v { self.a.alu_i(CMP, false, r, *k); self.branch(E, *t, None); } return; }
        let h = v.len() / 2;
        self.a.alu_i(CMP, false, r, v[h].0);
        let j = self.a.jcc_(GE);
        self.sparse(r, &v[..h]);
        let e = self.a.jmp_();
        self.a.to(j);
        self.sparse(r, &v[h..]);
        self.a.to(e);
    }
}
/// A word in front of the registers of the method
fn m0(f: u32) -> Mem { at(RBX, (f as i32 - HDR as i32) * 4) }
/// What to multiply with instead of dividing by d, and how far to shift the upper half then
fn magic(d: i64, bits: u32) -> (i64, u32) {
    let two = 1u128 << (bits - 1);
    let ad = d.unsigned_abs() as u128 & (two * 2 - 1);
    let t = two + (d < 0) as u128;
    let anc = t - 1 - t % ad;
    let mut p = bits - 1;
    let (mut q1, mut r1, mut q2, mut r2) = (two / anc, two % anc, two / ad, two % ad);
    loop {
        p += 1;
        (q1, r1) = (q1 * 2, r1 * 2);
        if r1 >= anc { q1 += 1; r1 -= anc; }
        (q2, r2) = (q2 * 2, r2 * 2);
        if r2 >= ad { q2 += 1; r2 -= ad; }
        let delta = ad - r2;
        if q1 >= delta && !(q1 == delta && r1 == 0) { break; }
    }
    let k = (q2 + 1) as i64;
    let k = if bits == 32 { k as i32 as i64 } else { k };
    (if d < 0 { k.wrapping_neg() } else { k }, p - bits)
}
#[test]
fn division_without_dividing() {
    let mut r = 0x1234_5678_9abc_def1u64;
    let mut next = || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
    let ds = [2i64, 3, 5, 6, 7, 9, 10, 11, 12, 25, 60, 100, 125, 255, 625, 1000, 1009, 3600, 10000, 65535, 86400, 1000003, 0x7fffffff, 715827883];
    for d in ds.iter().flat_map(|d| [*d, -*d]).chain((0..200).map(|_| 0)) {
        let d = if d == 0 { (next() as i32 >> (next() % 29)) as i64 } else { d };
        if d.unsigned_abs() < 2 || d.unsigned_abs().is_power_of_two() { continue; }
        for bits in [32, 64] {
            let (k, s) = magic(d, bits);
            for i in 0..400 {
                let x = match i { 0 => 0, 1 => -1, 2 => 1, 3 => i64::MIN, 4 => i64::MAX, 5 => i32::MIN as i64, 6 => i32::MAX as i64, 7 => d, 8 => -d, 9 => d - 1, 10 => 1 - d, _ => next() as i64 >> (next() % 63) };
                let x = if bits == 32 { x as i32 as i64 } else { x };
                let mut q = (x as i128 * k as i128 >> bits) as i64;
                if d > 0 && k < 0 { q = q.wrapping_add(x); } else if d < 0 && k > 0 { q = q.wrapping_sub(x); }
                if bits == 32 { q = q as i32 as i64; }
                q >>= s;
                q += (q < 0) as i64;
                assert_eq!(q, if bits == 32 { (x as i32).wrapping_div(d as i32) as i64 } else { x.wrapping_div(d) }, "{x} / {d} in {bits} bits");
            }
        }
    }
}
