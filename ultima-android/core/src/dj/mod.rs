//! Java code, translated into code of this machine while it runs.
//!
//! The interpreter stays, and whenever anybody else can look, everything lies where it expects it: a frame has the same words, the registers
//! of the method are in memory, and `F_PC` says where the interpreter goes on. So exceptions, the collector, stack traces and threads need
//! nothing new. In between, translated code (gen.rs) keeps values in registers of the machine; each way out has a list of what the frame
//! still lacks, and `land` writes that. Code leaves for whatever it does not know, for exceptions, and at the end of a slice; `go` brings
//! threads in again at the next place that has a translation.
//!
//! Methods get hot by samples: the interpreter works in small portions, and whoever is at work when one ends is counted.
//! Code calls code through records (`Rec`), one for each method that is called: where its code is, or who does the call instead.
//!
//! A call: the record in rcx, where the registers of the called method begin in rbx, and the first six arguments in registers, by their
//! numbers: whole numbers and references in `GP`, those with a point from xmm2 on. The others are in memory, `Rec::off` behind rbx. The one who
//! calls has written F_PREV and F_FLAGS of the new frame and F_METHOD and F_PC of his own. The way back is on the machine's stack. Who returns
//! leaves rbx as it was, and the result in rax, whatever kind it is; all other registers are lost.
pub mod gen;
pub mod kept;
mod warm;
pub use warm::ahead;
use crate::a64::jit::x86::*;
use crate::answers::{FIELD, METHOD, STATIC, TYPE};
use crate::class::*;
use crate::heap::*;
use crate::interp::*;
use crate::vm::*;
use std::mem::offset_of;

/// Memory for code: `rw` and `rx` show the same bytes. `drop` takes pages in a range of `rw` out of our memory, or, if `all`, their contents too.
/// Behind `rx` and its `len` there are `more` bytes that nobody uses: files with code come there (kept.rs).
#[derive(Clone, Copy)]
pub struct Space { pub rw: usize, pub rx: usize, pub len: usize, pub more: usize, pub drop: fn(usize, usize, bool) }
/// One for each method that translated code calls or that is translated
#[repr(C)]
pub struct Rec {
    /// where to go for a call
    pub code: u64,
    /// where arguments go that have no register, in bytes from where the registers of the method would begin
    pub off: u32,
    pub m: MethodId,
    /// offset of the field of an accessor; otherwise how often it was called without having code, or had to leave it.
    /// Of a native method both of these are the address of the function.
    pub x: u32,
    pub unit: u32,
}
const REC: u32 = std::mem::size_of::<Rec>() as u32;
/// Which class was here last, and the record of the method that it has
#[repr(C)]
pub struct Cell { class: u32, rec: u32 }
/// Something that code reads, too. It lies in front of the code, so that code can name it by its distance. It is written where it can be (rw).
struct Tab<T, const N: usize = MOST> { rw: *mut T, rx: u64, n: usize }
impl<T, const N: usize> Tab<T, N> {
    fn new(s: &Space, at: usize) -> Self { Tab { rw: (s.rw + at) as *mut T, rx: (s.rx + at) as u64, n: 0 } }
    fn push(&mut self, x: T) -> u32 { assert!(self.n < N); unsafe { self.rw.add(self.n).write(x); } self.n += 1; self.n as u32 - 1 }
    /// Where code finds it
    fn at(&self, i: u32) -> u64 { self.rx + i as u64 * std::mem::size_of::<T>() as u64 }
    fn len(&self) -> usize { self.n }
    fn pages(&self) -> usize { (self.n * std::mem::size_of::<T>() + 4095) & !4095 }
}
impl<T, const N: usize> std::ops::Index<usize> for Tab<T, N> { type Output = T; fn index(&self, i: usize) -> &T { assert!(i < N); unsafe { &*self.rw.add(i) } } }
impl<T, const N: usize> std::ops::IndexMut<usize> for Tab<T, N> { fn index_mut(&mut self, i: usize) -> &mut T { assert!(i < N); unsafe { &mut *self.rw.add(i) } } }
/// Words behind a frame that are there without asking
pub const SLACK: u32 = 104;
const MOST: usize = 1 << 16;
/// Where the code begins, behind the tables
const LINKS: usize = MOST * (std::mem::size_of::<Rec>() + std::mem::size_of::<Cell>() + std::mem::size_of::<Ref>());
const CODE: usize = LINKS + kept::LINKS * 4;
/// Most code as long as nobody asks for more
const CAP: usize = 4 << 20;
/// Units of work between two samples
const CHUNK: i32 = 2000;
/// So much work within a second makes an app one that needs translation: a tenth of what the interpreter can do
const BUSY: u64 = 10_000_000;
const DEAD: u32 = u32::MAX - 1;
const MANY: usize = 1024;

// why code came back
const RET: u64 = 0;
const INTERP: u64 = 1;
const YIELD: u64 = 2;
const CALL: u64 = 3;
const TRAP: u64 = 4;
const OVER: u64 = 5;
const OUT: u64 = 6;
const REDO: u64 = 7;
const GUESS: u64 = 8;

/// A method whose code lies inside that of its caller, and what frames would say: where its registers are (in words behind those of the outermost one),
/// which of these calls it (0: the outermost, k + 1: number k), and where
pub struct Inner { m: MethodId, base: u32, up: u16, pc: u16 }
/// What only few pieces of code have: methods inside, and those of which it is taken for granted that nobody overrides them
#[derive(Default)]
pub struct More { inner: Vec<Inner>, sure: Vec<MethodId> }
struct Unit {
    m: MethodId, at: u32, len: u32, /* the DEX file of the method and its number there: whoever goes through all units is not to look at all of the methods */ id: (u16, u16),
    /// the first `ways` of them: number of an instruction << 18 | where its code is; behind these: number of a call << 16 | the cell that it uses
    list: List, ways: u32, more: Option<Box<More>>,
    cold: u16, again: u8, /* the better kind of translation */ hot: bool, /* slices that ended there */ hits: u8, /* wrong guesses */ fails: u8,
    /// Has anybody come here since somebody last wanted to know? As long as nobody has, calls come by `go` or `code`, which say so (`link`).
    used: bool, /* since it was made */ ever: bool, /* so many looks ago somebody came for the last time */ idle: u8, /* others may call the code itself */ open: bool, /* no longer there: its place is free */ dead: bool,
    /// all cells that the code names, two in a word; how many
    cells: List, ncells: u16,
    /// it lies in a file: which one << 16 | which piece of it; otherwise NONE
    kept: u32,
}
impl Unit {
    fn ways(&self) -> &[u32] { &self.list.get()[..self.ways as usize] }
    fn sites(&self) -> &[u32] { &self.list.get()[self.ways as usize..] }
}
/// The lists of the units lie together (`Pool`): the first one is looked at whenever somebody comes to the code, and there are thousands of them, of a few words each.
#[derive(Clone, Copy)]
struct List { p: std::ptr::NonNull<u32>, n: u32 }
impl Default for List { fn default() -> List { List { p: std::ptr::NonNull::dangling(), n: 0 } } }
impl List { fn get(&self) -> &[u32] { unsafe { std::slice::from_raw_parts(self.p.as_ptr(), self.n as usize) } } }
/// Blocks that are filled from the front. A place that is given back waits for a list of the same length, rounded up to eight bytes
#[derive(Default)]
struct Pool { blocks: Vec<Box<[u32]>>, used: usize, free: Map<u32, Vec<std::ptr::NonNull<u32>>> }
impl Pool {
    const BLOCK: usize = 4096 - 8;
    fn put(&mut self, l: &[u32]) -> List {
        if l.is_empty() { return List::default(); }
        let n = l.len().next_multiple_of(2);
        let p = match self.free.get_mut(&(n as u32)).and_then(|f| f.pop()) { Some(p) => p, None => {
            if self.blocks.last().map_or(true, |b| self.used + n > b.len()) { self.blocks.push(vec![0; n.max(Self::BLOCK)].into()); self.used = 0; }
            self.used += n;
            unsafe { std::ptr::NonNull::new_unchecked(self.blocks.last_mut().unwrap().as_mut_ptr().add(self.used - n)) }
        } };
        unsafe { std::ptr::copy_nonoverlapping(l.as_ptr(), p.as_ptr(), l.len()); }
        List { p, n: l.len() as u32 }
    }
    fn give(&mut self, l: List) { if l.n != 0 { self.free.entry(l.n.next_multiple_of(2)).or_default().push(l.p); } }
}
#[derive(Default, Clone, Copy)]
pub struct Stubs {
    /// can shift without rcx, can round numbers with a point
    pub bmi: bool, pub sse4: bool,
    pub enter: u64, pub out: u64, pub call: u64, pub redo: u64, pub grow: u64, pub nop: u64, pub one: u64, pub isa: u64, pub fits: u64, pub obj: u64, pub arr: u64, pub dirty: u64, pub miss: u64,
    /// native methods: arguments in memory; in registers of any kind; few, and in those for whole numbers. Those that are leaves: the function in rsi; as a method
    pub native: u64, pub nativev: u64, pub native4: u64, pub leaf: u64, pub leafv: u64, pub leafq: u64,
    pub hash: u64, pub equal: u64, pub lock: u64, pub unlock: u64,
    /// numbers with a point that are too big: float or double (+ 2), to int or long (+ 1)
    pub big: [u64; 4],
    pub gets: [u64; 6], pub sets: [u64; 7],
    /// the highest bit of a float, and of a double
    pub signs: [u64; 2],
}
impl Stubs {
    /// Where all of them are, and what the processor can do
    fn places(&self, rx: u64) -> Vec<u64> {
        let mut l = vec![self.bmi as u64 | (self.sse4 as u64) << 1];
        l.extend([self.enter, self.out, self.call, self.redo, self.grow, self.nop, self.one, self.isa, self.fits, self.obj, self.arr, self.dirty, self.miss, self.native, self.nativev, self.native4, self.leaf, self.leafv, self.leafq, self.hash, self.equal, self.lock, self.unlock].iter().chain(&self.big).chain(&self.gets).chain(&self.sets).chain(&self.signs).map(|a| a - rx));
        l
    }
}
#[derive(Default, Clone, Copy, Debug)]
pub struct Stats { pub units: u64, pub ins: u64, pub bytes: u64, pub ns: u64, pub flushes: u64, pub enters: u64, pub interp: u64, pub calls: u64, pub misses: u64, pub ones: u64, pub yields: u64, pub again: u64, pub hot: u64, pub inner: u64, pub stale: u64, pub fails: u64, pub drops: u64, pub sweeps: u64, pub full: u64, pub ahead: u64, pub later: u64, pub longest: u64, pub waited: u64 }
/// What translated code looks at itself lies here, in the `Vm`.
#[repr(C)]
#[derive(Default)]
pub struct Dj {
    /// Where the registers of a method that calls others may begin at most
    lim: u64,
    /// The first record and the first cell, as code sees them, and a byte for each cell: have there been other classes, too?
    recs: u64,
    cells: u64,
    poly: u64,
    rx: u64,
    /// class and method: record of what the class has there, for sites that see several
    many: u64,
    /// `Vm::isa_cache`
    isa: u64,
    /// the machine's stack when code was entered
    sp: u64,
    val: u64,
    regs: u64,
    rec: u64,
    /// The piece of code that was left last
    unit: u32,
    t: u64,
    left: i32,
    /// What the thread at work writes into an object that it locks, and what must not be there by then
    lock: u32,
    free: u32,
    /// `one` wants code to be left for this reason
    why: u32,
    /// How often did code become wrong because of a new class? Then, and when the code at work was entered
    born: u32,
    seen: u32,
    /// The registers with values, by their numbers, when code was left
    save: [u64; 22],
    /// For tests: leave after so many instructions; how many that are at most
    test: i32,
    every: u32,
    /// write down what is made (TINYDROID_DEX_DUMP=<folder>)
    dump: bool,
    /// count which natives and which other instructions functions do (TINYDROID_DEX_COUNT)
    count: bool,
    trap: Option<Trap>,
    /// 0: not asked yet, 1: off, 2: there, 3: not yet
    state: u8,
    depth: u32,
    /// units of work until the next sample
    tick: i32,
    /// what the slice has behind that, while the interpreter works; below zero: it is to do one instruction and come back
    rest: i32,
    /// so much of it was taken back from what it could still do until the sample
    lent: i32,
    /// the second that is looked at: when it began, and how much was done before
    from: u64,
    had: u64,
    /// what `room` said
    room: usize,
    /// The translator works in a pause: nobody waits. Otherwise a picture waits, that after `shown`: since when, and for how long the translator had it already
    calm: bool,
    shown: u64,
    began: u64,
    took: u64,
    /// what earlier starts have learned (warm.rs)
    pub warm: warm::Warm,
    /// where the objects of classes are (`Vm::mirrors`), for code in files; what is there of these files; the one that is being made
    mirrors: u64,
    pub kept: kept::Kept,
    book: Option<Box<kept::Book>>,
    /// the translator works for that at the moment
    far: bool,
    j: Option<Box<State>>,
}
struct State {
    s: Space, cap: usize, /* what the tables of files take */ linked: usize, /* the end of what was ever used, and how much of it is code that is there */ top: usize, used: usize, /* where the first method was, or may be */ first: usize,
    /// where each unit begins, in this order, and places between them that are free: where, and how long; numbers of units and cells that are free, and how many units name a cell
    order: Vec<(u32, u32)>, holes: Vec<(u32, u32)>, spare: Vec<u32>, loose: Vec<u32>, refs: Vec<u16>, /* when `look` was there */ looked: u64, st: Stubs, recs: Tab<Rec>, cells: Tab<Cell>, lits: Tab<Ref>, links: Tab<u32, { kept::LINKS }>, strs: Vec<(u32, u32)>,
    units: Vec<Unit>, pool: Pool, poly: Vec<u8>, /* so many slices have to end in code until it is made better */ hot: u32, others: Map<MethodId, u32>, /* a record for calls that find no room for one */ extra: Option<u32>, litmap: Map<(u32, u32), u32>, counts: Vec<(u32, u32)>, many: Vec<[u32; 4]>, often: u32, step: usize, all: bool, stats: Stats, why: Map<(MethodId, u32), u32>, natives: Map<MethodId, u32>, done: Map<u8, u32>,
    /// places in code where somebody came in lately: method, instruction, address, or 0 if there is no way in (`come`). Empty again whenever a piece of code comes or goes
    doors: Vec<(MethodId, u32, u64)>,
}
static mut OFFER: Option<fn() -> Result<Space, &'static str>> = None;
/// The host knows how to get memory for code. It is asked when a method is hot for the first time.
pub fn offer(f: fn() -> Result<Space, &'static str>) { unsafe { OFFER = Some(f); } }

fn field(o: usize) -> Mem { at(15, (offset_of!(Vm, dj) + o) as i32) }
fn heapf(o: usize) -> Mem { at(15, (offset_of!(Vm, heap) + o) as i32) }

/// Run the frame on top for a while.
pub fn go(vm: &mut Vm, t: &mut Thread, budget: &mut i32) -> Stop {
    if vm.dj.state != 2 || cfg!(feature = "trace") && vm.trace & T_CALL != 0 {
        // small apps are done before it is worth anything: they do not pay for it
        if vm.dj.state == 1 || vm.dj.state == 3 && !busy(vm) || cfg!(feature = "trace") && vm.trace & T_CALL != 0 || !first(vm) { return unsafe { exec(vm, t, budget) }; }
    }
    let m = *t.w(t.fp + F_METHOD);
    let f = vm.mth(m).flags;
    let mut chunk = vm.dj.tick;
    if f & MF_CODE == 0 && vm.dj.j.as_ref().unwrap().all { translate(vm, m, false); }
    if vm.mth(m).flags & MF_CODE != 0 {
        match come(vm, m, *t.w(t.fp + F_PC)) {
            Some(at) => { let s = code(vm, t, at, budget); if !matches!(s, Stop::Switch) || *budget <= 0 || !plain(vm, t) { return s; } chunk = vm.dj.tick; }
            // only as far as to the next place where code can take over
            None => if vm.mth(m).flags & MF_CODE != 0 { chunk = 1 },
        }
    }
    let all = chunk.min(*budget);
    let mut b = all;
    (vm.dj.rest, vm.dj.lent) = (*budget - all, 0);
    let s = unsafe { exec(vm, t, &mut b) };
    *budget = b + vm.dj.rest;
    // coming and going is work, too
    vm.dj.tick -= all - b - vm.dj.lent + 4;
    if vm.dj.tick <= 0 { vm.dj.tick = CHUNK; sample(vm, t); }
    if b <= 0 && *budget > 0 { if let Stop::Yield = s { return Stop::Switch; } }
    s
}
/// Can the interpreter go on at once with the frame on top, without anybody looking around first?
#[inline(always)]
fn plain(vm: &mut Vm, t: &Thread) -> bool {
    *t.w(t.fp + F_FLAGS) & (FK_MASK | FF_NEEDLOCK) == FK_DEX && vm.mth(*t.w(t.fp + F_METHOD)).flags & MF_CODE == 0
        && t.wait == Wait::None && !t.dead && vm.exit_code.is_none() && !vm.heap.gc_request && vm.next == 0 && !vm.late()
}
/// The interpreter has come to a method with code, by a call or because it returns there: that runs at once. None: the interpreter goes on with whatever frame
/// is on top now. `left` is what it may still do until the next sample; what code does is taken from the rest of the slice.
pub(crate) fn over(vm: &mut Vm, t: &mut Thread, left: &mut i32) -> Option<Stop> {
    if vm.dj.state != 2 || vm.dj.rest < 0 || cfg!(feature = "trace") && vm.trace & T_CALL != 0 { return Some(Stop::Switch); }
    let m = *t.w(t.fp + F_METHOD);
    let Some(at) = come(vm, m, *t.w(t.fp + F_PC)) else {
        if vm.mth(m).flags & MF_CODE == 0 { return Some(Stop::Switch); }
        // the interpreter goes on, as far as to the next place where code can take over
        let more = (*left - 1).max(0);
        (*left, vm.dj.rest, vm.dj.lent) = (*left - more, vm.dj.rest + more, vm.dj.lent + more);
        return None;
    };
    let mut all = *left + vm.dj.rest;
    let s = code(vm, t, at, &mut all);
    // coming and going is work, too
    *left = (*left - 4).min(all);
    vm.dj.rest = all - *left;
    if matches!(s, Stop::Switch) && *left > 0 && plain(vm, t) { None } else { Some(s) }
}
/// Has the interpreter had a lot to do lately?
fn busy(vm: &mut Vm) -> bool {
    if vm.since > vm.dj.from + 1_000_000_000 { vm.dj.from = vm.since; vm.dj.had = vm.insns; }
    vm.insns - vm.dj.had > BUSY
}
#[cold]
fn first(vm: &mut Vm) -> bool {
    let how = std::env::var("TINYDROID_DEX").unwrap_or_default();
    if vm.dj.state == 0 && how.is_empty() { vm.dj.state = 3; return false; }
    vm.dj.state = 1;
    if how == "0" { return false; }
    let s = match unsafe { OFFER } { Some(f) => match f() { Ok(s) => s, Err(e) => { vm.log(5, "vm", &format!("Java code is only interpreted: {e}")); return false; } }, None => return false };
    let num = |k: &str, d: u32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    // address space only: what is not used takes no memory
    let recs = MOST * REC as usize;
    let mut j = Box::new(State {
        s, cap: if vm.dj.room == 0 { CAP } else { vm.dj.room }.min(num("TINYDROID_DEX_CAP", u32::MAX) as usize).min(s.len - CODE), linked: 0, top: 0, used: 0, first: 0, order: vec![], holes: vec![], spare: vec![], loose: vec![], refs: vec![0; MOST], looked: 0, st: Stubs::default(), recs: Tab::new(&s, 0), cells: Tab::new(&s, recs), lits: Tab::new(&s, recs + MOST * std::mem::size_of::<Cell>()), links: Tab::new(&s, LINKS), strs: vec![],
        units: vec![], pool: Pool::default(), poly: vec![0; MOST], hot: num("TINYDROID_DEX_HOT", 6), others: Map::default(), extra: None, litmap: Map::default(), counts: vec![(0, 0); 2048], many: vec![[NONE; 4]; MANY], often: num("TINYDROID_DEX_OFTEN", 2), step: num("TINYDROID_DEX_STEP", 384) as usize * 1024, all: how == "all", stats: Stats::default(), why: Map::default(), natives: Map::default(), done: Map::default(), doors: vec![(NONE, 0, 0); DOORS],
    });
    let (code, st) = stubs((s.rx + CODE) as u64, vm.heap.str_count_off, vm.heap.str_data_off);
    j.put(CODE, &code);
    j.st = st;
    j.lazy();
    j.top = CODE + code.len();
    j.first = (j.top + 4095) & !4095;
    if cfg!(feature = "trace") { vm.dj.every = num("TINYDROID_DEX_LEAVE", 0); vm.dj.dump = std::env::var_os("TINYDROID_DEX_DUMP").is_some(); vm.dj.count = std::env::var_os("TINYDROID_DEX_COUNT").is_some(); }
    vm.dj.rx = s.rx as u64;
    vm.dj.recs = j.recs.at(0);
    vm.dj.cells = j.cells.at(0);
    vm.dj.poly = j.poly.as_mut_ptr() as u64;
    vm.dj.many = j.many.as_ptr() as u64;
    vm.dj.isa = vm.isa_cache.as_ptr() as u64;
    vm.dj.mirrors = vm.mirrors.table() as u64;
    vm.dj.j = Some(j);
    vm.dj.tick = CHUNK;
    vm.dj.state = 2;
    kept::begun(vm);
    true
}
impl State {
    /// The first record of all is for calls from files of what is not known yet: the interpreter makes them.
    fn lazy(&mut self) { let k = self.recs.push(Rec { code: self.st.redo, off: 12, m: NONE, x: 0, unit: NONE }); assert!(k == kept::LAZY); }
    fn put(&mut self, at: usize, b: &[u8]) { assert!(at + b.len() <= self.s.len); unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), (self.s.rw + at) as *mut u8, b.len()); } }
    /// How often is often enough by now?
    fn enough(&self) -> u32 { ((self.often as u64) << (self.used / self.step).min(12)).min(60_000) as u32 }
    /// Which unit is the last one that begins at this place or before it?
    fn at(&self, at: u64) -> Option<usize> { let k = self.order.partition_point(|u| u.0 as u64 <= at); if k == 0 { None } else { Some(self.order[k - 1].1 as usize) } }
    /// A cell that nobody uses
    fn cell(&mut self) -> u32 { self.loose.pop().unwrap_or_else(|| self.cells.push(Cell { class: NONE, rec: 0 })) }
    /// Where there is room for so much code, and up to where
    fn place(&self, n: usize) -> (usize, usize) {
        match self.holes.iter().find(|h| h.1 as usize >= n) { Some(h) => (h.0 as usize, (h.0 + h.1) as usize), None => ((self.top + 15) & !15, self.s.len) }
    }
    /// The code from `at` on is there.
    fn take(&mut self, at: usize, n: usize, unit: u32) {
        let k = self.order.partition_point(|u| (u.0 as usize) < at);
        self.order.insert(k, (at as u32, unit));
        self.used += n;
        match self.holes.iter().position(|h| h.0 as usize == at) {
            Some(h) => { let (_, l) = self.holes[h]; let n = ((n + 15) & !15) as u32; if l < n + 256 { self.holes.remove(h); } else { self.holes[h] = (at as u32 + n, l - n); } }
            None => self.top = at + n,
        }
    }
    /// Nobody may come in where they did before without asking.
    fn shut(&mut self) { self.doors.fill((NONE, 0, 0)); }
    /// A unit goes, and nobody is in it. Afterwards `gaps` has to see where there is room.
    fn drop_(&mut self, k: usize) {
        self.shut();
        let u = &mut self.units[k];
        if std::mem::replace(&mut u.dead, true) { return; }
        self.spare.push(k as u32);
        self.stats.drops += 1;
        (u.ways, u.more) = (0, None);
        let list = std::mem::take(&mut u.list);
        // what is in a file stays there
        if u.kept != NONE { return; }
        self.used -= u.len as usize;
        self.pool.give(list);
        let cells = std::mem::take(&mut u.cells);
        for i in 0..u.ncells as usize {
            let c = (cells.get()[i / 2] >> (i % 2 * 16)) as usize & 0xffff;
            self.refs[c] -= 1;
            if self.refs[c] == 0 { self.cells[c] = Cell { class: NONE, rec: 0 }; self.poly[c] = 0; self.loose.push(c as u32); }
        }
        self.pool.give(cells);
    }
    fn gaps(&mut self) {
        let units = &self.units;
        self.order.retain(|o| !units[o.1 as usize].dead);
        let old = std::mem::take(&mut self.holes);
        let mut at = self.first;
        for (a, k) in &self.order {
            if *a as usize >= at + 256 { self.holes.push((at as u32, *a - at as u32)); }
            at = (*a as usize + units[*k as usize].len as usize + 15) & !15;
        }
        // behind the last one is what `top` is for
        let end = std::mem::replace(&mut self.top, at.max(self.first));
        let gone = |a: usize, e: usize| if e > a { (self.s.drop)(a, e - a, true); };
        for h in &self.holes { let (a, e) = whole(h); if !old.iter().any(|o| { let (x, y) = whole(o); x <= a && y >= e }) { gone(a, e); } }
        gone((self.top + 4095) & !4095, (end + 4095) & !4095);
        self.count();
    }
    /// Count what takes memory.
    fn count(&self) { unsafe { HELD = ((self.top - CODE + 4095) & !4095) - self.holes.iter().map(|h| { let (a, e) = whole(h); e - a }).sum::<usize>() + self.recs.pages() + self.cells.pages() + self.lits.pages() + self.linked; } }
}
/// The whole pages in a hole
fn whole(h: &(u32, u32)) -> (usize, usize) { let (a, e) = ((h.0 as usize + 4095) & !4095, (h.0 + h.1) as usize & !4095); (a, e.max(a)) }
static mut HELD: usize = 0;
/// Bytes of code that take memory
pub fn held() -> usize { unsafe { HELD } }
/// So much code may be there at a time. Games may have more.
pub fn room(vm: &mut Vm, bytes: usize) { vm.dj.room = bytes; if let Some(j) = vm.dj.j.as_mut() { j.cap = bytes.min(j.s.len - CODE); } }
#[cfg(feature = "trace")]
impl Dj {
    pub fn places(&self, f: &mut dyn FnMut(&'static str, usize, usize)) {
        let Some(j) = self.j.as_ref() else { return };
        fn v<T>(l: &[T]) -> (usize, usize) { (l.as_ptr() as usize, std::mem::size_of_val(l)) }
        for (n, (a, b)) in [("dj units", v(&j.units)), ("dj poly", v(&j.poly)), ("dj refs", v(&j.refs)), ("dj counts", v(&j.counts)), ("dj many", v(&j.many)), ("dj order", v(&j.order)), ("dj strs", v(&j.strs)), ("dj litmap", (0, 0))] { f(n, a, b); }
        for b in &j.pool.blocks { let (a, b) = v(b); f("dj lists", a, b); }
        for u in &j.units { if let Some(m) = &u.more { f("dj more", &**m as *const More as usize, std::mem::size_of::<More>()); } }
    }
}
pub fn report(vm: &Vm) -> String {
    let Some(j) = vm.dj.j.as_ref() else { return "java: only interpreted".into() };
    let s = &j.stats;
    let mut o = format!("java: {} methods translated, {} instructions into {} KiB in {} ms ({} KiB in use, {} samples are often); {} records, {} sites, {} strings; {} ways in, {} calls of what has no code, {} slices, {} other methods at a site, {} instructions done by functions, {} times left to the interpreter, {} again, {} hot, {} methods inside others, {} wrong guesses, {} times out of date, {} flushes, {} pieces thrown away in {} times, {} times no room, {} translated in pauses, {} put off, the longest {:.2} ms, a picture waited {:.2} ms at most", s.units, s.ins, s.bytes >> 10, s.ns / 1_000_000, j.used >> 10, j.enough(), j.recs.len(), j.cells.len(), j.lits.len(), s.enters, s.calls, s.yields, s.misses, s.ones, s.interp, s.again, s.hot, s.inner, s.fails, s.stale, s.flushes, s.drops, s.sweeps, s.full, s.ahead, s.later, s.longest as f64 / 1e6, s.waited as f64 / 1e6);
    o.push_str(&vm.dj.warm.report());
    o.push_str(&vm.dj.kept.report());
    fn most<K: Copy>(m: &Map<K, u32>, n: usize, f: impl Fn(K) -> String) -> String { let mut w: Vec<_> = m.iter().map(|(k, n)| (*n, *k)).collect(); w.sort_by_key(|x| std::cmp::Reverse(x.0)); w.iter().take(n).map(|(n, k)| format!(" {} {n},", f(*k))).collect() }
    if !j.why.is_empty() { o.push_str(&format!("\n  left to the interpreter:{}", most(&j.why, 12, |k| format!("{} @{:x}", vm.mpretty(k.0), k.1)))); }
    if !j.done.is_empty() { o.push_str(&format!("\n  done by functions:{}", most(&j.done, 16, |k| format!("{k:02x}")))); }
    if !j.natives.is_empty() { o.push_str(&format!("\n  natives:{}", most(&j.natives, 40, |k| vm.mpretty(k)))); }
    o
}
/// Which unit is it whose code lies there, from the first of all tables on?
fn find(vm: &Vm, at: u64) -> Option<usize> { let j = vm.dj.j.as_ref()?; if at < j.s.len as u64 { j.at(at) } else { vm.dj.kept.unit(at) } }
/// Which method an address of this machine belongs to, for measuring
pub fn place(vm: &Vm, ip: u64) -> Option<String> {
    let j = vm.dj.j.as_ref()?;
    let at = ip.wrapping_sub(j.s.rx as u64);
    if at >= (j.s.len + j.s.more) as u64 { return None; }
    Some(match find(vm, at) { Some(k) if at < (j.units[k].at + j.units[k].len) as u64 => vm.mpretty(j.units[k].m), _ => format!("common +{at:x}") })
}

/// The methods at work, the innermost first, for measuring. `ip` and `regs`: where the machine is, and the registers of the method if that is
/// translated code. Called in the middle of anything: it only reads.
#[cfg(feature = "trace")]
pub fn chain(vm: &Vm, ip: u64, regs: u64, out: &mut [u32]) -> usize {
    if vm.cur.is_null() { return 0; }
    let t = unsafe { &*vm.cur };
    let (mut fp, mut n) = (t.fp, 0);
    if let Some(j) = vm.dj.j.as_ref() {
        let at = ip.wrapping_sub(j.s.rx as u64);
        if at < (j.s.len + j.s.more) as u64 && regs > t.stack as u64 + HDR as u64 * 4 && regs < t.stack as u64 + t.cap as u64 * 4 {
            fp = ((regs - t.stack as u64) / 4) as u32 - HDR;
            // the frame of the method at work says late whose it is
            if let Some(k) = find(vm, at) { out[0] = j.units[k].m; n = 1; let d = *t.w(fp + F_PREV); if d == 0 || d > fp { return n; } fp -= d; }
        }
    }
    while n < out.len() && fp + HDR < t.cap {
        let k = *t.w(fp + F_FLAGS) & FK_MASK;
        if k == FK_BASE { break; }
        let m = *t.w(fp + F_METHOD);
        if m < vm.methods.len() { out[n] = m; n += 1; }
        let d = *t.w(fp + F_PREV);
        if d == 0 || d > fp { break; }
        fp -= d;
    }
    n
}
fn sample(vm: &mut Vm, t: &Thread) {
    if *t.w(t.fp + F_FLAGS) & FK_MASK != FK_DEX { return; }
    let mut m = *t.w(t.fp + F_METHOD);
    let x = vm.mth(m);
    if kept::asleep(vm, x) { kept::wake(vm, m, true); return; }
    if vm.mth(m).flags & MF_CODE != 0 {
        // it has just been called: the caller did the work
        let p = t.fp - *t.w(t.fp + F_PREV);
        if *t.w(p + F_FLAGS) & FK_MASK != FK_DEX { return; }
        m = *t.w(p + F_METHOD);
        if vm.mth(m).flags & MF_CODE != 0 { return; }
    }
    // a second without much to do: what comes now and then is not worth memory
    if vm.since > vm.dj.from + 1_000_000_000 { let little = vm.insns - vm.dj.had < BUSY / 2; vm.dj.from = vm.since; vm.dj.had = vm.insns; if little { vm.dj.j.as_mut().unwrap().counts.fill((0, 0)); } }
    // long ones have to be worth their place
    let x = vm.mth(m);
    let long = if x.code == 0 { 0 } else { crate::dex::rd32(vm.dexes[x.dex as usize].data, x.code as usize + 12) };
    let j = vm.dj.j.as_mut().unwrap();
    let n = (j.enough() as u64 * (1 + long as u64 / 256)).min(200_000) as u32;
    let e = &mut j.counts[(m.wrapping_mul(0x9e37_79b1) >> 21) as usize];
    if e.0 != m { if e.1 > 0 { e.1 -= 1; return; } *e = (m, 0); }
    e.1 += 1;
    if e.1 >= n { e.1 = 0; translate(vm, m, false); }
}
/// A slice has ended in code. Whoever is at work then again and again is worth a better translation, and so is who calls it.
fn warm(vm: &mut Vm, t: &Thread) {
    let mut fp = t.fp;
    for _ in 0..2 {
        if *t.w(fp + F_FLAGS) & FK_MASK != FK_DEX { return; }
        let m = *t.w(fp + F_METHOD);
        let x = vm.methods.get(m);
        if x.flags & MF_CODE != 0 && !kept::asleep(vm, x) {
            let j = vm.dj.j.as_mut().unwrap();
            let u = &mut j.units[j.recs[x.nat as usize].unit as usize];
            u.hits = u.hits.saturating_add(1);
            if !u.hot && u.hits as u32 >= j.hot { translate(vm, m, true); }
        }
        fp -= *t.w(fp + F_PREV);
    }
}
/// A class overrides this method, the first one that does. What relies on it that nobody does is not used any more, and whoever is in it leaves it.
pub fn overridden(vm: &mut Vm, m: MethodId) {
    let d = &mut vm.dj;
    let Some(j) = d.j.as_mut() else { return };
    for k in 0..j.units.len() {
        let u = &j.units[k];
        if u.dead || !u.more.as_ref().map_or(false, |x| x.sure.contains(&m)) { continue; }
        d.born = d.born.wrapping_add(1);
        let x = vm.methods.get(u.m);
        if x.flags & MF_CODE == 0 || j.recs[x.nat as usize].unit != k as u32 { continue; }
        x.flags &= !MF_CODE;
        let r = &mut j.recs[x.nat as usize];
        // it was worth it before: again at the next call
        (r.code, r.x) = (j.st.call, u32::MAX / 2);
        j.stats.stale += 1;
    }
}
/// The cell that the call at pc used when this method was translated last
fn site(vm: &Vm, m: MethodId, pc: u32) -> Option<u32> {
    let x = vm.mth(m);
    if x.flags & MF_REC == 0 { return None; }
    let j = vm.dj.j.as_ref()?;
    let s = j.units.get(j.recs[x.nat as usize].unit as usize)?.sites();
    s.binary_search_by_key(&pc, |s| s >> 16).ok().map(|k| s[k] & 0xffff)
}

/// A cell for the call at pc: the one that it had, but none of a file: those are not given back. What that one has seen is not lost.
fn cell(vm: &mut Vm, m: MethodId, pc: u32) -> u32 {
    let old = site(vm, m, pc);
    let j = vm.dj.j.as_mut().unwrap();
    match old {
        Some(k) if (k as usize) < j.cells.len() => k,
        Some(k) => { let c = &j.cells[k as usize]; let c = Cell { class: c.class, rec: c.rec }; let n = j.cell(); j.cells[n as usize] = c; j.poly[n as usize] = j.poly[k as usize]; n }
        None => j.cell(),
    }
}

/// The code for this place in a method that is translated
fn way(vm: &Vm, m: MethodId, pc: u32) -> Option<u64> {
    let j = vm.dj.j.as_ref().unwrap();
    let u = &j.units[j.recs[vm.mth(m).nat as usize].unit as usize];
    let w = u.ways();
    let k = w.binary_search_by_key(&pc, |w| w >> 18).ok()?;
    Some(j.s.rx as u64 + u.at as u64 + (w[k] & 0x3ffff) as u64)
}

/// Somebody comes to this place in a method: where is its code? None: there is none, or none for this place.
#[inline(always)]
fn come(vm: &mut Vm, m: MethodId, pc: u32) -> Option<u64> {
    if vm.mth(m).flags & MF_CODE == 0 { return None; }
    let d = unsafe { *vm.dj.j.as_ref().unwrap().doors.get_unchecked(door(m, pc)) };
    if d.0 == m && d.1 == pc { return (d.2 != 0).then_some(d.2); }
    come_(vm, m, pc)
}
const DOORS: usize = 256;
fn door(m: MethodId, pc: u32) -> usize { (m.wrapping_mul(K1) ^ pc.wrapping_mul(K2)) as usize >> 24 }
#[inline(never)]
fn come_(vm: &mut Vm, m: MethodId, pc: u32) -> Option<u64> {
    if !kept::coded(vm, m) { return None; }
    link(vm, m);
    let at = way(vm, m, pc);
    vm.dj.j.as_mut().unwrap().doors[door(m, pc)] = (m, pc, at.unwrap_or(0));
    at
}

/// The record of a method, made if there is none
fn rec_of(vm: &mut Vm, m: MethodId) -> u32 {
    let x = vm.mth(m);
    if x.flags & MF_CHECKED == 0 { analyse(vm, m); }
    let f = x.flags;
    if f & MF_REC != 0 { return x.nat; }
    let body = x.code != 0 && f & (MF_NATIVE | MF_OVERRIDE | MF_ABSTRACT | MF_GETTER | MF_SETTER | MF_NOP | MF_HOOK) == 0;
    let j = vm.dj.j.as_mut().unwrap();
    if !body { if let Some(r) = j.others.get(&m) { return *r; } }
    let st = j.st;
    let ctor = x.class == vm.k.string && f & MF_CTOR != 0 && f & MF_STATIC == 0;
    let (mut off, mut fx, mut fu, mut code) = (12, 0, u32::MAX, st.redo);
    if f & (MF_GETTER | MF_SETTER) != 0 {
        fx = x.nat & 0xff_ffff;
        let ty = (x.nat >> 24) as u8;
        code = if f & MF_GETTER != 0 { st.gets[match ty { b'Z' => 0, b'B' => 1, b'S' => 2, b'C' => 3, b'J' | b'D' => 5, _ => 4 }] } else { st.sets[match ty { b'Z' | b'B' => 0, b'S' | b'C' => 1, b'J' => 3, b'L' | b'[' => 4, b'F' => 5, b'D' => 6, _ => 2 }] };
    } else if f & MF_NOP != 0 { code = st.nop; }
    else if ctor || f & (MF_HOOK | MF_ABSTRACT) != 0 || f & MF_SYNC != 0 && !body { }
    else if f & (MF_NATIVE | MF_OVERRIDE) != 0 {
        let s = vm.mshorty(m);
        let few = s.len() - (f & MF_STATIC != 0) as usize <= 4 && !s[1..].iter().any(|t| matches!(t, b'J' | b'D' | b'F'));
        code = if !few { st.nativev } else if vm.nats.kind(x.nat).0 { st.leafv } else { st.native4 };
        if x.nat != 0 { let p = vm.nats.fns[x.nat as usize - 1] as usize as u64; (fx, fu) = (p as u32, (p >> 32) as u32); }
    }
    else if x.code != 0 { code = st.call; }
    if body {
        let nr = vm.regs(m);
        off = if HDR + nr > SLACK - 8 { 0 } else { nr - x.ins() } * 4;
    }
    let j = vm.dj.j.as_mut().unwrap();
    let r = j.recs.push(Rec { code, off, m, x: fx, unit: fu });
    if body { x.nat = r; x.flags |= MF_REC; } else { j.others.insert(m, r); }
    r
}

/// Somebody has come to this method: it is used, and from now on others may call its code without coming by.
#[inline(always)]
fn link(vm: &mut Vm, m: MethodId) {
    let j = vm.dj.j.as_mut().unwrap();
    let r = vm.methods.get(m).nat as usize;
    let u = &mut j.units[j.recs[r].unit as usize];
    if !u.used { (u.used, u.ever) = (true, true); if u.open { let at = u.at; j.recs[r].code = j.s.rx as u64 + at as u64; } }
}
/// The tables have no more room: that takes long, or never comes.
fn full(j: &State) -> bool { j.top + (512 << 10) > j.s.len || j.recs.len() + 2048 > MOST || j.cells.len() - j.loose.len() + 4096 > MOST - kept::CELLS || j.lits.len() + 4096 > MOST }
/// Who is used? From now on whoever comes to a method says so once. Those to whom nobody came since the last time are idle for one more.
fn look(vm: &mut Vm) {
    let j = vm.dj.j.as_mut().unwrap();
    j.looked = vm.since;
    j.shut();
    for k in 0..j.units.len() {
        let u = &mut j.units[k];
        if u.dead || u.kept != NONE { continue; }
        if !std::mem::take(&mut u.used) { u.idle = u.idle.saturating_add(1); continue; }
        u.idle = 0;
        let x = vm.methods.get(u.m);
        if x.flags & MF_CODE != 0 && j.recs[x.nat as usize].unit == k as u32 { let c = j.st.call; j.recs[x.nat as usize].code = c; }
    }
}
/// Throw away what `which` says, and what nobody can come to any more. Nobody is in code: nobody returns into it.
fn sweep(vm: &mut Vm, which: impl Fn(&Unit) -> bool) {
    let j = vm.dj.j.as_mut().unwrap();
    for k in 0..j.units.len() {
        let u = &j.units[k];
        if u.dead { continue; }
        let x = vm.methods.get(u.m);
        if x.flags & MF_REC != 0 && j.recs[x.nat as usize].unit == k as u32 {
            // what is in a file takes no room
            if x.flags & MF_CODE != 0 && (u.kept != NONE || !which(u)) { continue; }
            vm.dj.warm.keep(x, u.hot, u.ever, u.hits);
            x.flags &= !MF_CODE;
            let c = j.st.call;
            let r = &mut j.recs[x.nat as usize];
            // out of date: it was worth it before
            if r.x < u32::MAX / 2 { r.x = 0; }
            (r.code, r.unit) = (c, NONE);
        }
        if u.kept != NONE { kept::left(&mut vm.dj.kept, k as u32, u.kept); }
        j.drop_(k);
    }
    j.stats.sweeps += 1;
    j.gaps();
}
/// Is there room for one more method? What nobody came to for a while goes, the longest first. If all of it is in use there is none: to throw away what is
/// needed again a moment later costs more than to interpret what comes now.
fn room_(vm: &mut Vm) -> bool {
    let j = vm.dj.j.as_ref().unwrap();
    let (most, inside) = (j.cap - j.cap / 16, vm.dj.depth > 0);
    if full(j) { if inside { return false; } flush(vm); return true; }
    if j.used > j.cap / 2 && vm.since > j.looked + WHILE { look(vm); }
    let j = vm.dj.j.as_ref().unwrap();
    if j.used <= most { return true; }
    if inside { return false; }
    let mut n = [0usize; 256];
    for u in j.units.iter().filter(|u| !u.dead && !u.used && u.kept == NONE) { n[u.idle as usize] += u.len as usize; }
    let (mut k, mut gone) = (255, n[255]);
    while k > 1 && gone < j.cap / 4 { k -= 1; gone += n[k]; }
    if gone < j.cap / 16 { vm.dj.j.as_mut().unwrap().stats.full += 1; return false; }
    sweep(vm, |u| !u.used && u.idle as usize >= k);
    true
}
/// The methods whose code was used since somebody last wanted to know
pub fn at_work(vm: &Vm) -> Vec<MethodId> { vm.dj.j.as_ref().map_or(vec![], |j| j.units.iter().filter(|u| !u.dead && u.used).map(|u| u.m).collect()) }
/// So long is a while: a list goes through all its kinds of rows meanwhile
const WHILE: u64 = 2_000_000_000;
/// Within pictures the translator gets so much time of each, in ns; one that takes this long is late anyway, and gets it again
const SHARE: u64 = 700_000;
const LATE: u64 = 50_000_000;
/// How long will this one take? By what others took
fn price(vm: &Vm, m: MethodId, hot: bool) -> u64 {
    let x = vm.mth(m);
    let n = crate::dex::rd32(vm.dexes[x.dex as usize].data, x.code as usize + 12) as u64;
    let s = &vm.dj.j.as_ref().unwrap().stats;
    // so many ns for each instruction, of about two units
    let each = if s.ins > 2000 { s.ns / s.ins } else { 2000 };
    4000 + n * each / 2 * if hot { 2 } else { 1 }
}
/// May a picture wait for this translation? Otherwise it is done in the next pause.
fn may(vm: &mut Vm, m: MethodId, hot: bool) -> bool {
    if vm.dj.calm || vm.dj.j.as_ref().unwrap().all { return true; }
    let (now, last) = (vm.since, vm.ext.fw.pulse.shown());
    if vm.dj.shown != last || now > vm.dj.began + LATE { (vm.dj.shown, vm.dj.began, vm.dj.took) = (last, now, 0); }
    // (long ones take half as long again as they are expected to.) No pictures come: somebody waits for the first one, and that comes sooner this way
    if now > last + 2 * LATE || vm.dj.took + price(vm, m, hot) / 2 * 3 < SHARE || vm.dj.took == 0 && warm::overdue(vm, m) { return true; }
    warm::later(vm, m, hot);
    false
}
/// `hot`: small methods lie inside of it, and calls lead where they always led
fn translate(vm: &mut Vm, m: MethodId, hot: bool) -> bool {
    let x = vm.mth(m);
    if x.code == 0 || x.flags & (MF_NATIVE | MF_OVERRIDE | MF_ABSTRACT) != 0 { return false; }
    // a file may have it: that takes no time
    if x.flags & MF_CODE == 0 && kept::wake(vm, m, false) { return true; }
    if !may(vm, m, hot) || !room_(vm) { return false; }
    let x = vm.mth(m);
    let r = rec_of(vm, m);
    if x.flags & MF_REC == 0 { return false; }
    let j = vm.dj.j.as_mut().unwrap();
    let old = j.recs[r as usize].unit;
    if old == DEAD { return false; }
    let (again, was) = j.units.get(old as usize).map_or((0, false), |o| (o.again.saturating_add(1), o.hot));
    let hot = hot || was || j.hot == 0;
    let t0 = std::time::Instant::now();
    // how long the code will be is only known when it is there; if it does not fit it is made again for the end
    let n = crate::dex::rd32(vm.dexes[x.dex as usize].data, x.code as usize + 12) as usize;
    let ((mut top, end), st) = (j.place(256 + n * if hot { 40 } else { 16 }), j.st);
    let mut u = gen::unit(vm, m, &st, top, hot);
    if u.as_ref().map_or(false, |u| u.code.len() > end - top) { top = (vm.dj.j.as_ref().unwrap().top + 15) & !15; u = gen::unit(vm, m, &st, top, hot); }
    let j = vm.dj.j.as_mut().unwrap();
    let Some(u) = u else {
        // what is there already is good enough
        if x.flags & MF_CODE != 0 { j.units[old as usize].hot = true; } else { j.recs[r as usize].unit = DEAD; }
        return false;
    };
    j.put(top, &u.code);
    if cfg!(feature = "trace") && vm.dj.dump { dump(vm, m, &u, top); }
    let j = vm.dj.j.as_mut().unwrap();
    let k = j.spare.pop().unwrap_or(j.units.len() as u32);
    j.take(top, u.code.len(), k);
    j.count();
    (j.s.drop)(top, u.code.len(), false);
    let (used, call) = (!vm.dj.calm, j.st.call);
    let rec = &mut j.recs[r as usize];
    (rec.unit, rec.x, rec.code) = (k, 0, call);
    // a frame that is too big, or with a lock, is made by `code`
    let open = x.flags & MF_SYNC == 0 && HDR + vm.methods.get(m).ins().max(crate::dex::rd16(vm.dexes[x.dex as usize].data, x.code as usize) as u32) <= SLACK - 8;
    // what was made in a pause has to show first that it is used
    if open && used { rec.code = (j.s.rx + top) as u64; }
    j.stats.units += 1;
    j.stats.ins += u.ins as u64;
    j.stats.bytes += u.code.len() as u64;
    j.stats.hot += hot as u64;
    j.stats.inner += u.more.inner.len() as u64;
    for s in &u.more.sure { vm.methods.get(*s).bits |= M_SURE; }
    let (ways, mut list) = (u.ways.len() as u32, u.ways);
    list.extend(u.sites);
    let more = if u.more.inner.is_empty() && u.more.sure.is_empty() { None } else { Some(Box::new(u.more)) };
    for c in &u.cells { j.refs[*c as usize] += 1; }
    let new = Unit { m, id: (x.dex, x.didx), at: top as u32, len: u.code.len() as u32, list: j.pool.put(&list), ways, more, cold: u.cold.min(9999) as u16, again, hot, hits: 0, fails: 0, used, ever: used, idle: 0, open, dead: false, cells: j.pool.put(&u.cells.chunks(2).map(|c| c[0] as u32 | (*c.get(1).unwrap_or(&0) as u32) << 16).collect::<Vec<_>>()), ncells: u.cells.len() as u16, kept: NONE };
    if k as usize == j.units.len() { j.units.push(new); } else { j.units[k as usize] = new; }
    x.flags |= MF_CODE;
    j.shut();
    // the one before it, if nobody can be in there
    if (old as usize) < j.units.len() && old != k && vm.dj.depth == 0 { let of = j.units[old as usize].kept; if of != NONE && !j.units[old as usize].dead { kept::left(&mut vm.dj.kept, old, of); } j.drop_(old as usize); j.gaps(); }
    vm.dj.warm.fresh += 1;
    let j = vm.dj.j.as_mut().unwrap();
    let ns = t0.elapsed().as_nanos() as u64;
    j.stats.ns += ns;
    j.stats.longest = j.stats.longest.max(ns);
    if vm.dj.calm { j.stats.ahead += 1; } else { vm.dj.took += ns; if vm.since < vm.dj.shown + 2 * LATE { j.stats.waited = j.stats.waited.max(vm.dj.took); } }
    true
}
/// The code of a method, for objdump -D -b binary -m i386:x86-64, and where each instruction of the method begins in it
#[cold]
fn dump(vm: &Vm, m: MethodId, u: &gen::Made, top: usize) {
    let to = format!("{}/{}", std::env::var("TINYDROID_DEX_DUMP").unwrap_or_default(), vm.mpretty(m).replace(['/', ' '], ".") + &format!(".{}", vm.dj.j.as_ref().unwrap().units.len()));
    let l: String = u.marks.iter().map(|(pc, at)| format!("{pc:04x} {at:x}\n")).collect();
    let _ = (std::fs::write(format!("{to}.bin"), &u.code), std::fs::write(format!("{to}.txt"), format!("{:x}\n{l}", vm.dj.rx + top as u64)));
}
/// Forget all code. Nobody returns into it: that is only done when nobody is there.
fn flush(vm: &mut Vm) {
    let j = vm.dj.j.as_mut().unwrap();
    for u in std::mem::take(&mut j.units) { if u.dead { continue; } let x = vm.methods.get(u.m); if x.flags & MF_CODE != 0 { vm.dj.warm.keep(x, u.hot, u.ever, u.hits); } x.flags &= !MF_CODE; }
    j.shut();
    j.pool = Pool::default();
    (j.order, j.holes, j.spare, j.loose, j.used, j.looked) = Default::default();
    for r in 1..j.recs.len() { let x = vm.methods.get(j.recs[r].m); if x.flags & MF_REC != 0 { x.flags &= !MF_REC; x.nat = 0; } }
    (j.others, j.litmap, j.extra) = Default::default();
    j.strs.clear();
    j.counts.fill((0, 0));
    j.many.fill([NONE; 4]);
    let n = j.cells.n;
    j.poly[..n].fill(0);
    j.refs[..n].fill(0);
    (j.recs.n, j.cells.n, j.lits.n) = (0, 0, 0);
    (j.s.drop)(0, CODE, true);
    (j.s.drop)(j.first, j.top.saturating_sub(j.first), true);
    j.lazy();
    j.top = j.first;
    j.count();
    j.stats.flushes += 1;
    kept::flushed(vm);
}
/// Objects were moved: strings that code uses have other addresses.
pub fn moved(vm: &mut Vm) {
    let Some(j) = vm.dj.j.as_mut() else { return };
    for (k, (d, i)) in j.strs.iter().enumerate() { j.lits[k] = vm.dexes[*d as usize].r_strings.get(*i); }
    kept::moved(vm);
}

/// Where the registers of a method that calls others may begin at most: there is room for it, and for whoever it calls without a look at this
fn lim(t: &Thread) -> u64 { (t.stack as u64 + t.cap as u64 * 4).wrapping_sub(3 * SLACK as u64 * 4) }
/// Room for the arguments of a call. It is not cleared: that would take longer than most of what is done with it.
type Words = std::mem::MaybeUninit<[u32; 256]>;
/// The arguments of a call, word for word: the first six are in registers, the others from p on
fn unload<'a>(vm: &Vm, m: MethodId, p: *const u32, w: &'a mut Words) -> &'a [u32] { unload_(vm, vm.mth(m).access() & ACC_STATIC == 0, vm.mshorty(m), p, w) }
/// The same: is there an object, and the types
fn unload_<'a>(vm: &Vm, object: bool, shorty: &[u8], p: *const u32, w: &'a mut Words) -> &'a [u32] {
    let (mut k, mut n) = (0, 0);
    let to = w.as_mut_ptr() as *mut u32;
    let mut one = |wide: bool, point: bool| {
        assert!(n + 1 < 256);
        let v = if k < 6 { vm.dj.save[if point { 8 + k } else { k }] } else { unsafe { p.add(n).read() as u64 | if wide { (p.add(n + 1).read() as u64) << 32 } else { 0 } } };
        unsafe { to.add(n).write(v as u32); if wide { to.add(n + 1).write((v >> 32) as u32); } }
        n += 1 + wide as usize;
        k += 1;
    };
    if object { one(false, false); }
    for t in &shorty[1..] { one(matches!(t, b'J' | b'D'), matches!(t, b'F' | b'D')); }
    unsafe { std::slice::from_raw_parts(to, n) }
}
/// How many words are the arguments of a method?
fn words(vm: &Vm, m: MethodId) -> usize { (vm.mth(m).access() & ACC_STATIC == 0) as usize + vm.mshorty(m)[1..].iter().map(|t| 1 + matches!(t, b'J' | b'D') as usize).sum::<usize>() }
/// Put the arguments of the call that the frame on top makes where its instruction has them: somebody does it again.
fn back(vm: &Vm, t: &Thread, w: &[u32]) {
    let x = vm.mth(*t.w(t.fp + F_METHOD));
    let (d, pc) = (vm.dexes[x.dex as usize].data, *t.w(t.fp + F_PC));
    let c = |k: u32| crate::dex::rd16(d, x.code as usize + 16 + (pc + k) as usize * 2) as u32;
    let (i, r) = (c(0), c(2));
    for (k, v) in w.iter().enumerate() { *t.reg(if i & 0xff < 0x74 { (r | (i >> 8 & 15) << 16) >> (k * 4) & 15 } else { r + k as u32 }) = *v; }
}
/// Code was left at one of its ways out. Behind the call there are the instruction that comes next and why, and how far back the list of values begins
/// that the frame lacks.
fn land(vm: &mut Vm, t: &mut Thread) -> u64 {
    unsafe {
        let j = vm.dj.j.as_ref().unwrap();
        let at = vm.dj.val - j.s.rx as u64;
        let k = find(vm, at).unwrap();
        let u = &j.units[k];
        let (p, far) = (rd16_(vm.dj.val), rd16_(vm.dj.val + 2));
        let r = vm.dj.regs as *mut u32;
        let mut q = vm.dj.val - far as u64;
        let (n, mut i) = (rd16_(q), rd16_(q + 2) as usize);
        q += 4;
        for _ in 0..n {
            let k = *(q as *const u8);
            let big = k & 64 != 0;
            let v = if big { rd16_(q + 1) as usize } else { *((q + 1) as *const u8) as usize };
            q += 2 + big as u64;
            let x = match k & 31 {
                29 => { q += 1; *((q - 1) as *const i8) as i64 as u64 }
                30 => { q += 4; ((q - 4) as *const i32).read_unaligned() as i64 as u64 }
                31 => { q += 8; ((q - 8) as *const u64).read_unaligned() }
                r => vm.dj.save[r as usize],
            };
            if k & 32 != 0 { (r.add(v) as *mut u64).write_unaligned(x); } else { *r.add(v) = x as u32; }
        }
        let fp = ((vm.dj.regs - t.stack as u64) / 4) as u32 - HDR;
        *t.w(fp + F_METHOD) = u.m;
        // methods that lie inside have no frames yet: these are made now, the innermost first
        let (mut m, mut pc) = (u.m, p as u32 & 0x3fff);
        t.fp = fp;
        if i != 0 {
            let l = &u.more.as_ref().unwrap().inner;
            (m, t.fp) = (l[i - 1].m, fp + l[i - 1].base);
            while i != 0 {
                let x = &l[i - 1];
                let (at, up) = (fp + x.base, fp + if x.up == 0 { 0 } else { l[x.up as usize - 1].base });
                (*t.w(at + F_PREV), *t.w(at + F_FLAGS), *t.w(at + F_METHOD), *t.w(at + F_PC)) = (at - up, FK_DEX, x.m, pc);
                (pc, i) = (x.pc as u32, x.up as usize);
            }
        }
        t.sp = t.fp + HDR + vm.regs(m);
        vm.dj.unit = k as u32;
        // `one` has said why already, and where
        let why = std::mem::take(&mut vm.dj.why) as u64;
        if why != 0 { return why; }
        *t.w(fp + F_PC) = pc;
        match p >> 14 { 0 => INTERP, 1 => YIELD, _ => GUESS }
    }
}
/// Another class came to a call than the only one there had ever been.
fn guess(vm: &mut Vm, t: &Thread) {
    // code from a file did not know the class yet that it had seen there
    if kept::refill(vm, vm.dj.unit as usize) { return; }
    let (m, pc) = (*t.w(t.fp + F_METHOD), *t.w(t.fp + F_PC));
    let s = site(vm, m, pc);
    let j = vm.dj.j.as_mut().unwrap();
    if let Some(s) = s { j.poly[s as usize] = 1; }
    j.stats.fails += 1;
    let u = &mut j.units[vm.dj.unit as usize];
    u.fails = u.fails.saturating_add(1);
    let m = u.m;
    // is that still the code that is used?
    if u.fails > 10 && vm.methods.get(m).flags & MF_CODE != 0 && j.recs[vm.methods.get(m).nat as usize].unit == vm.dj.unit { u.fails = 0; translate(vm, m, true); }
}
unsafe fn rd16_(p: u64) -> u16 { (p as *const u16).read_unaligned() }
/// The ways back into the frames below, the outermost first, as far as they go on in code: at most `most` of them.
fn ways(vm: &Vm, t: &Thread, most: usize, out: &mut [std::mem::MaybeUninit<u64>]) -> usize {
    let (mut fp, mut n) = (t.fp, 0);
    while n < most && *t.w(fp + F_FLAGS) == FK_DEX {
        let p = fp - *t.w(fp + F_PREV);
        if *t.w(p + F_FLAGS) & FK_MASK != FK_DEX { break; }
        let m = *t.w(p + F_METHOD);
        let x = vm.mth(m);
        if x.flags & MF_CODE == 0 || kept::asleep(vm, x) { break; }
        let Some(w) = way(vm, m, *t.w(p + F_PC) + 3) else { break };
        // it is the way behind a call if rbx is put back just before it
        let d = (fp - p) * 4;
        let (a, b) = unsafe { (((w - 7) as *const [u8; 7]).read(), ((w - 4) as *const [u8; 4]).read()) };
        out[n].write(if a[..3] == [0x48, 0x81, 0xeb] && a[3..] == d.to_le_bytes() { w - 7 } else if d < 128 && b == [0x48, 0x83, 0xeb, d as u8] { w - 4 } else { break });
        n += 1;
        fp = p;
    }
    out[..n].reverse();
    n
}

/// Run translated code, and what it asks for, until the thread needs something else.
fn code(vm: &mut Vm, t: &mut Thread, mut to: u64, budget: &mut i32) -> Stop {
    let enter: extern "sysv64" fn(*mut Vm, u64, u64, u64, *const u64, u64) -> u64 = unsafe { std::mem::transmute(vm.dj.j.as_ref().unwrap().st.enter as usize) };
    // (not cleared: `ways` says how many of them it has written)
    let (mut below, mut deep) = (std::mem::MaybeUninit::<[u64; 32]>::uninit(), 0);
    loop {
        if !t.ensure(2 * SLACK) { overflow(vm, t); return Stop::Switch; }
        // the result of a call is taken over by the instruction behind it
        t.ret_ref = false;
        // the frame of whoever is called next begins like this
        *t.w(t.sp + F_PREV) = t.sp - t.fp;
        *t.w(t.sp + F_FLAGS) = FK_DEX;
        let n = if deep == 0 { 0 } else { ways(vm, t, deep, unsafe { std::slice::from_raw_parts_mut(below.as_mut_ptr() as *mut std::mem::MaybeUninit<u64>, 32) }) };
        let regs = unsafe { t.stack.add((t.fp + HDR) as usize) } as u64;
        let d = &mut vm.dj;
        if cfg!(feature = "trace") && d.every != 0 && d.test <= 0 { d.test = 1 + ((vm.insns as u32 ^ *budget as u32).wrapping_mul(K1) >> 8) as i32 % d.every as i32; }
        d.lim = lim(t);
        d.t = t as *mut Thread as u64;
        (d.lock, d.free) = if t.id < 128 { (t.id << H_OWNER_SHIFT, H_OWNER_MASK | H_FAT) } else { (!0, !0) };
        d.left = *budget;
        let seen = std::mem::replace(&mut d.seen, d.born);
        d.depth += 1;
        let r = enter(vm, to, regs, t.ret, below.as_ptr() as *const u64, n as u64);
        let d = &mut vm.dj;
        d.depth -= 1;
        d.seen = seen;
        *budget = d.left;
        let j = d.j.as_mut().unwrap();
        j.stats.enters += 1;
        // where the frame begins that rbx belongs to
        let at = ((d.regs - t.stack as u64) / 4) as u32 - HDR;
        vm.dj.unit = NONE;
        let r = match r {
            OUT => land(vm, t),
            CALL | REDO | OVER => { t.sp = at; t.fp = at - *t.w(at + F_PREV); r }
            // a function has said it already
            TRAP | INTERP | YIELD => r,
            _ => { t.fp = at; r }
        };
        match r {
            RET => {
                let f = vm.mth(*t.w(t.fp + F_METHOD)).flags;
                let v = if f & MF_VOID != 0 { 0 } else { vm.dj.val };
                let prev = t.fp - *t.w(t.fp + F_PREV);
                let fl = *t.w(t.fp + F_FLAGS);
                if fl & !FF_LOCKED != FK_DEX || *t.w(prev + F_FLAGS) & FK_MASK != FK_DEX { pop_deliver(vm, t, v, f & MF_REF_RET != 0); return Stop::Switch; }
                if fl != FK_DEX { let o = *t.w(t.fp + F_LOCK); vm.unlock(t.id, o); }
                t.sp = t.fp;
                t.fp = prev;
                t.ret = v;
                t.ret_ref = f & MF_REF_RET != 0;
                *t.w(prev + F_PC) += 3;
                let m = *t.w(prev + F_METHOD);
                if vm.next != 0 { return Stop::Switch; }
                match come(vm, m, *t.w(prev + F_PC)) { Some(w) => to = w, None => return Stop::Switch }
                // it goes down the stack: the next ones need not come here
                deep = (deep * 2 + 1).min(31);
            }
            YIELD => {
                vm.dj.j.as_mut().unwrap().stats.yields += 1;
                if *budget > 0 && !vm.late() { return Stop::Switch; }
                warm(vm, t);
                return Stop::Yield;
            }
            CALL => {
                // a method without code: its frame, as the interpreter makes it
                let k = ((vm.dj.rec - vm.dj.recs) / REC as u64) as usize;
                let j = vm.dj.j.as_mut().unwrap();
                j.stats.calls += 1;
                let (to_, off) = (j.recs[k].m, j.recs[k].off);
                let mut w = Words::uninit();
                let w = unload(vm, to_, (vm.dj.regs + off as u64) as *const u32, &mut w);
                let n = w.len() as u32;
                let nr = vm.regs(to_);
                if !t.ensure(HDR + nr) { overflow(vm, t); return Stop::Switch; }
                let nfp = t.sp;
                // the caller may want the result for a string that is there already
                let made = *t.w(nfp + F_FLAGS) & FF_STRINIT;
                *t.w(nfp + F_PREV) = nfp - t.fp;
                *t.w(nfp + F_METHOD) = to_;
                *t.w(nfp + F_PC) = 0;
                for i in 0..n { *t.w(nfp + HDR + nr - n + i) = w[i as usize]; }
                let (mut fl, mut lk) = (FK_DEX, 0);
                let x = vm.mth(to_);
                if x.flags & MF_SYNC != 0 {
                    lk = if x.access() & ACC_STATIC != 0 { vm.mirror(x.class) } else { w[0] };
                    fl = if vm.lock(t.id, lk) { FF_LOCKED } else { FF_NEEDLOCK };
                }
                *t.w(nfp + F_FLAGS) = fl | made;
                *t.w(nfp + F_LOCK) = lk;
                t.fp = nfp;
                t.sp = nfp + HDR + nr;
                *budget -= 8;
                if *budget <= 0 { return Stop::Yield; }
                if fl & FF_NEEDLOCK != 0 { return Stop::Switch; }
                let j = vm.dj.j.as_mut().unwrap();
                // called from hot code: it does not take long to be hot itself
                let n = j.enough().saturating_mul(1 + crate::dex::rd32(vm.dexes[x.dex as usize].data, x.code as usize + 12) / 256);
                let there = kept::coded(vm, to_);
                let rec = &mut vm.dj.j.as_mut().unwrap().recs[k];
                rec.x += 1;
                if !there && !(rec.x > n.saturating_mul(16) && rec.unit != DEAD && { rec.x = 0; translate(vm, to_, false) }) { return Stop::Switch; }
                link(vm, to_);
                match way(vm, to_, 0) { Some(w) => to = w, None => return Stop::Switch }
            }
            TRAP => { let x = vm.dj.trap.take().unwrap(); return Stop::Trap(x); }
            OVER => { overflow(vm, t); return Stop::Switch; }
            _ => {
                if r == REDO {
                    // the interpreter has to make this call
                    let k = ((vm.dj.rec - vm.dj.recs) / REC as u64) as usize;
                    let (to, off) = { let rec = &vm.dj.j.as_ref().unwrap().recs[k]; (rec.m, rec.off) };
                    let p = (vm.dj.regs + off as u64) as *const u32;
                    let mut w = Words::uninit();
                    let w = if to != NONE { unload(vm, to, p, &mut w) } else {
                        // code from a file did not know whom it calls: by the next time it may
                        if let Some(u) = find(vm, vm.dj.val.wrapping_sub(vm.dj.rx)) { kept::refill(vm, u); }
                        let (object, types) = kept::called(vm, *t.w(t.fp + F_METHOD), *t.w(t.fp + F_PC));
                        unload_(vm, object, types, p, &mut w)
                    };
                    back(vm, t, w);
                }
                let m = *t.w(t.fp + F_METHOD);
                if r == GUESS { guess(vm, t); }
                let j = vm.dj.j.as_mut().unwrap();
                j.stats.interp += 1;
                if cfg!(feature = "trace") { *j.why.entry((m, *t.w(t.fp + F_PC))).or_default() += 1; }
                // whose code was it? That of a method may lie inside that of its caller.
                let m = j.units.get(vm.dj.unit as usize).map_or(m, |u| u.m);
                again(vm, m);
                let mut b = 1.min(*budget);
                let rest = std::mem::replace(&mut vm.dj.rest, -1);
                let s = unsafe { exec(vm, t, &mut b) };
                vm.dj.rest = rest;
                *budget -= 1 - b;
                if b <= 0 { if let Stop::Yield = s { return Stop::Switch; } }
                return s;
            }
        }
    }
}
/// Code had to ask for something that was not known when it was made. If that comes often, make it again.
fn again(vm: &mut Vm, m: MethodId) {
    let j = vm.dj.j.as_mut().unwrap();
    let r = vm.methods.get(m).nat as usize;
    let x = vm.methods.get(m);
    if x.flags & MF_CODE == 0 || x.flags & MF_REC == 0 || j.recs[r].unit == NONE { return; }
    let rec = &mut j.recs[r];
    rec.x += 1;
    let (n, k) = (rec.x, rec.unit as usize);
    // code from a file: what it lacked may be there by now. Asked less and less often
    if j.units[k].kept != NONE && n.is_power_of_two() && kept::refill(vm, k) { return; }
    let j = vm.dj.j.as_mut().unwrap();
    let rec = &mut j.recs[r];
    let u = &mut j.units[rec.unit as usize];
    if u.cold > 0 && rec.x > 200u32 << (u.again * 2).min(16) && u.again < 6 { rec.x = 0; j.stats.again += 1; translate(vm, m, false); }
}

// ---- functions that code calls ----
#[repr(C)]
struct Pair(u64, u64);
/// Room for the frames of a method and of those that it calls: more of it. Where its registers are now; 0: there is no more
extern "sysv64" fn grow(vm: *mut Vm, regs: u64, rec: *const Rec) -> u64 {
    unsafe {
        let vm = &mut *vm;
        let t = &mut *(vm.dj.t as *mut Thread);
        let old = t.stack as u64;
        // with the arguments
        t.sp = ((regs - old) / 4) as u32 + vm.regs((*rec).m);
        if !t.ensure(3 * SLACK) { return 0; }
        vm.dj.lim = lim(t);
        regs - old + t.stack as u64
    }
}
/// The thread, as others want to see it while a function does what a call wants: the caller is on top.
unsafe fn caller(vm: &mut Vm, regs: u64) -> &'static mut Thread {
    let t = &mut *(vm.dj.t as *mut Thread);
    t.sp = ((regs - t.stack as u64) / 4) as u32 - HDR;
    t.fp = t.sp - *t.w(t.sp + F_PREV);
    t
}
/// A native method; its arguments are 12 bytes behind `regs`. The second result is 0, or why code has to be left.
extern "sysv64" fn native(vm: *mut Vm, rec: *const Rec, regs: u64) -> Pair {
    unsafe {
        let vm = &mut *vm;
        let t = caller(vm, regs);
        let (m, sp, old) = ((*rec).m, vm.dj.sp, t.stack);
        if cfg!(feature = "trace") && vm.dj.count { *vm.dj.j.as_mut().unwrap().natives.entry(m).or_default() += 1; }
        // it makes a string for `new String(...)`
        let made = *t.w(t.sp + F_FLAGS) & FF_STRINIT;
        let r = call_native(vm, m, crate::vm::A((regs + 12) as *const u32));
        // others may have run meanwhile
        (vm.dj.sp, vm.dj.t, vm.dj.lim) = (sp, t as *mut Thread as u64, lim(t));
        match r {
            Ok(v) => {
                t.nstate = 0;
                if vm.heap.gc_request || vm.next != 0 || vm.late() || t.stack != old || vm.dj.seen != vm.dj.born {
                    deliver(vm, t, made, v, vm.mth(m).flags & MF_REF_RET != 0);
                    return Pair(v, YIELD);
                }
                // whoever is called next finds the beginning of its frame there
                *t.w(t.sp + F_PREV) = t.sp - t.fp;
                *t.w(t.sp + F_FLAGS) = FK_DEX;
                Pair(v, 0)
            }
            Err(mut e) => {
                // it will be called again, or somebody looks at the caller: its registers have the arguments
                let mut w = [0; 256];
                let n = words(vm, m);
                std::ptr::copy_nonoverlapping((t.stack.add(t.sp as usize + HDR as usize + 3)) as *const u32, w.as_mut_ptr(), n);
                if made == 0 { back(vm, t, &w[..n]); }
                if !matches!(e, Trap::Block(_) | Trap::Yield) { t.nstate = 0; }
                // the interpreter knows what to do then
                if made != 0 { t.nstate = 0; return Pair(0, INTERP); }
                if let Trap::Call(c) = &mut e { c.by = m; }
                vm.dj.trap = Some(e);
                Pair(0, TRAP)
            }
        }
    }
}
/// The same for a call that did not know that it leads to a native method: the arguments are in registers.
extern "sysv64" fn nativev(vm: *mut Vm, rec: *const Rec, regs: u64) -> Pair {
    unsafe {
        let v = &mut *vm;
        let mut w = Words::uninit();
        let w = unload(v, (*rec).m, (regs + 12) as *const u32, &mut w);
        std::ptr::copy_nonoverlapping(w.as_ptr(), (regs + 12) as *mut u32, w.len());
        native(vm, rec, regs)
    }
}
/// A native method that is a leaf, or nearly: nobody else can look meanwhile. The second result: it fails, or wants something, and has to be called again as others are.
extern "sysv64" fn leaf(vm: *mut Vm, f: NativeFn, args: *const u32) -> Pair { match f(unsafe { &mut *vm }, crate::vm::A(args)) { Ok(v) => Pair(v, 0), Err(_) => Pair(0, 1) } }
extern "sysv64" fn leafq(vm: *mut Vm, f: NativeFn, args: *const u32) -> Pair { let vm = unsafe { &mut *vm }; match f(vm, crate::vm::A(args)) { Ok(v) => Pair(v, (vm.late() as u64) << 32), Err(_) => Pair(0, 1) } }
extern "sysv64" fn hash(vm: *mut Vm, s: u32) -> u32 { let vm = unsafe { &mut *vm }; let h = vm.str_hash(s); vm.heap.w32(s, vm.heap.str_count_off + 4, h); h }
/// 0: somebody else has it
extern "sysv64" fn lock(vm: *mut Vm, o: u32) -> u32 { let vm = unsafe { &mut *vm }; let id = unsafe { (*(vm.dj.t as *const Thread)).id }; vm.lock(id, o) as u32 }
/// 0: it was not ours
extern "sysv64" fn unlock(vm: *mut Vm, o: u32) -> u32 { let vm = unsafe { &mut *vm }; let id = unsafe { (*(vm.dj.t as *const Thread)).id }; vm.unlock(id, o) as u32 }
extern "sysv64" fn isa(vm: *mut Vm, c: u32, t: u32) -> u32 { if t == NONE { return 0; } unsafe { &mut *vm }.instance_of(c, t) as u32 }
/// A static field at this place has got a reference.
extern "sysv64" fn dirty(vm: *mut Vm, at: u32) { unsafe { &mut *vm }.slots.wrote(at) }
extern "sysv64" fn obj(vm: *mut Vm, c: u32) -> u32 { unsafe { &mut *vm }.heap.new_obj(c) }
/// An array. 0: the interpreter has to say what is wrong.
extern "sysv64" fn arr(vm: *mut Vm, c: u32, n: u32) -> u32 { let h = unsafe { &mut (*vm).heap }; if n as i32 >= 0 && h.fits(c, n) { h.new_arr(c, n) } else { 0 } }
/// May v be an element of a? 0: no. This place in the code knows both classes from now on.
extern "sysv64" fn fits(vm: *mut Vm, a: u32, v: u32, site: u32) -> u32 {
    let vm = unsafe { &mut *vm };
    let (ac, vc) = (vm.heap.class_of(a), vm.heap.class_of(v));
    let e = vm.cls(ac).elem();
    if e != vc && e != vm.k.object && !vm.instance_of(vc, e) { return 0; }
    let j = vm.dj.j.as_mut().unwrap();
    j.cells[site as usize] = Cell { class: ac, rec: vc };
    // where elements of many classes come, all of them are found in the table for sites that see several: no class has such a number
    j.many[(ac.wrapping_mul(K1) ^ vc.wrapping_mul(K2)) as usize >> 22] = [ac | OF_ARRAY, vc, 0, 0];
    1
}
const OF_ARRAY: u32 = 1 << 31;
const K1: u32 = 0x9e37_79b1;
const K2: u32 = 0x85eb_ca6b;
/// Another class than the first one at a call: which method does it have?
extern "sysv64" fn miss(vm: *mut Vm, class: u32, m: u32, site: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    // code from a file does not know the method yet: the interpreter makes this call
    if m == NONE { return vm.dj.recs + (kept::LAZY * REC) as u64; }
    let to = vm.select(class, m);
    let j = vm.dj.j.as_mut().unwrap();
    if j.recs.len() + 64 > MOST {
        // the tables are full until everything is thrown away (`translate`): one record serves all, and the interpreter makes the call
        let rec = Rec { code: j.st.redo, off: 12, m: to, x: 0, unit: u32::MAX };
        let k = match j.extra { Some(k) => { j.recs[k as usize] = rec; k } None => { let k = j.recs.push(rec); j.extra = Some(k); k } };
        return vm.dj.recs + (k * REC) as u64;
    }
    let r = rec_of(vm, to);
    let j = vm.dj.j.as_mut().unwrap();
    j.stats.misses += 1;
    // the first one stays at the site, all others are found in the table
    if j.cells[site as usize].class == NONE { j.cells[site as usize].rec = r * REC; j.cells[site as usize].class = class; } else { j.poly[site as usize] = 1; }
    j.many[(class.wrapping_mul(K1) ^ m.wrapping_mul(K2)) as usize >> 22] = [class, m, r * REC, 0];
    vm.dj.recs + (r * REC) as u64
}
/// One instruction that has no translation or was not resolved. 0: done; otherwise why code has to be left, and `land` will find that, too.
extern "sysv64" fn one(vm: *mut Vm, r: *mut u32, pc: u32) -> u64 {
    unsafe {
        let vm = &mut *vm;
        let (sp, t) = (vm.dj.sp, vm.dj.t);
        let w = instruction(vm, r, pc);
        (vm.dj.sp, vm.dj.t, vm.dj.lim) = (sp, t, lim(&*(t as *const Thread)));
        vm.dj.why = w as u32;
        w
    }
}
unsafe fn instruction(vm: &mut Vm, r: *mut u32, pc: u32) -> u64 {
    {
        let m = *r.sub((HDR - F_METHOD) as usize);
        let x = vm.mth(m);
        let dex = vm.dex(x.dex as u32);
        let p = (dex.data.as_ptr().add(x.code as usize + 16) as *const u16).add(pc as usize);
        vm.dj.j.as_mut().unwrap().stats.ones += 1;
        let i = *p;
        let op = i as u8;
        if cfg!(feature = "trace") && vm.dj.count { *vm.dj.j.as_mut().unwrap().done.entry(op).or_default() += 1; }
        let (aa, a4, b4, u1) = ((i >> 8) as usize, (i >> 8 & 15) as usize, (i >> 12) as usize, *p.add(1) as u32);
        // a new class can make the code wrong that has called this: it is left before anything is done
        macro_rules! tri { ($e:expr) => { match $e { Ok(v) => { if vm.dj.seen != vm.dj.born { return YIELD; } v } Err(_) => return INTERP } } }
        macro_rules! l { ($k:expr) => { (r.add($k) as *mut u64).read_unaligned() } }
        macro_rules! wl { ($k:expr, $v:expr) => { (r.add($k) as *mut u64).write_unaligned($v) } }
        match op {
            0x1a => { *r.add(aa) = vm.resolve_string(dex, u1); again(vm, m); }
            0x1b => { *r.add(aa) = vm.resolve_string(dex, u1 | (*p.add(2) as u32) << 16); again(vm, m); }
            0x1c => { let c = tri!(vm.resolve_type(dex, u1)); *r.add(aa) = vm.mirror(c); again(vm, m); }
            0x1f => { let o = *r.add(aa); if o != 0 { let c = tri!(vm.resolve_type(dex, u1)); let k = vm.heap.class_of(o); if k != c && !vm.instance_of(k, c) { return INTERP; } again(vm, m); } }
            0x20 => { let o = *r.add(b4); let v = if o == 0 { false } else { let c = tri!(vm.resolve_type(dex, u1)); let k = vm.heap.class_of(o); k == c || vm.instance_of(k, c) }; *r.add(a4) = v as u32; again(vm, m); }
            0x22 => {
                if vm.heap.gc_request { return YIELD; }
                let c = tri!(vm.resolve_type(dex, u1));
                let k = vm.cls(c);
                if k.status != Status::Initialized { if k.status != Status::Initializing || vm.ensure_init(&*(vm.dj.t as *const Thread), c).is_err() { return INTERP; } }
                if k.access() & (ACC_ABSTRACT | ACC_INTERFACE) != 0 { return INTERP; }
                let o = vm.heap.new_obj(c);
                if k.flags & (CF_FINALIZABLE | CF_FINREF) == CF_FINALIZABLE { crate::natives::lang::add_finalizer(vm, o); }
                *r.add(aa) = o;
                again(vm, m);
            }
            0x23 => {
                if vm.heap.gc_request { return YIELD; }
                let c = tri!(vm.resolve_type(dex, u1));
                let n = *r.add(b4);
                if (n as i32) < 0 || !vm.heap.fits(c, n) || vm.heap.huge(c, n) { return INTERP; }
                *r.add(a4) = vm.heap.new_arr(c, n);
            }
            0x24 | 0x25 => {
                if vm.heap.gc_request { return YIELD; }
                let c = tri!(vm.resolve_type(dex, u1));
                let n = if op == 0x25 { aa } else { b4 } as u32;
                let a = vm.heap.new_arr(c, n);
                let mut w = *p.add(2) as u32 | (a4 as u32) << 16;
                for k in 0..n { let v = if op == 0x25 { *r.add(*p.add(2) as usize + k as usize) } else { let v = *r.add(w as usize & 15); w >>= 4; v }; vm.heap.w32(a, 8 + k * 4, v); }
                vm.heap.dirty(a);
                vm.dj.val = a as u64;
            }
            0x26 => {
                let a = *r.add(aa);
                if a == 0 { return INTERP; }
                let p = p.offset((u1 | (*p.add(2) as u32) << 16) as i32 as isize);
                let (w, n) = (*p.add(1) as usize, *p.add(2) as usize | (*p.add(3) as usize) << 16);
                if n > vm.heap.len(a) as usize || n * w > vm.heap.bytes(a).len() { return INTERP; }
                std::ptr::copy_nonoverlapping(p.add(4) as *const u8, vm.heap.ptr(a).add(8), n * w);
            }
            0x52..=0x5f => {
                let o = *r.add(b4);
                let off = match vm.known(dex, FIELD, u1) { 0 => tri!(vm.offset_of(dex, u1)), off => off };
                if o == 0 { return INTERP; }
                match op {
                    0x52 | 0x54 => *r.add(a4) = vm.heap.r32(o, off),
                    0x53 => wl!(a4, vm.heap.r64(o, off)),
                    0x55 => *r.add(a4) = vm.heap.r8(o, off) as u32,
                    0x56 => *r.add(a4) = vm.heap.r8(o, off) as i8 as i32 as u32,
                    0x57 => *r.add(a4) = vm.heap.r16(o, off) as u32,
                    0x58 => *r.add(a4) = vm.heap.r16(o, off) as i16 as i32 as u32,
                    0x59 => vm.heap.w32(o, off, *r.add(a4)),
                    0x5a => vm.heap.w64(o, off, l!(a4)),
                    0x5b => vm.heap.wref(o, off, *r.add(a4)),
                    0x5c | 0x5d => vm.heap.w8(o, off, *r.add(a4) as u8),
                    _ => vm.heap.w16(o, off, *r.add(a4) as u16),
                }
                again(vm, m);
            }
            0x60..=0x6d => {
                let at = match vm.known(dex, STATIC, u1) {
                    0 => {
                        let f = tri!(vm.resolve_field(dex, u1));
                        // whoever begins to initialize a class is the interpreter
                        if !matches!(vm.cls(f.class()).status, Status::Initialized | Status::Initializing) { return INTERP; }
                        match vm.place_of(&*(vm.dj.t as *const Thread), dex, u1) { Ok(at) => at, Err(_) => return INTERP }
                    }
                    at => at,
                };
                let s = vm.slots.at(at);
                let v = *r.add(aa);
                match op {
                    0x60 | 0x62..=0x66 => *r.add(aa) = *s,
                    0x61 => wl!(aa, (s as *const u64).read_unaligned()),
                    0x67 => *s = v,
                    0x68 => (s as *mut u64).write_unaligned(l!(aa)),
                    0x69 => { *s = v; vm.slots.wrote(at); }
                    0x6a => *s = v & 0xff,
                    0x6b => *s = v as i8 as i32 as u32,
                    0x6c => *s = v & 0xffff,
                    _ => *s = v as i16 as i32 as u32,
                }
                again(vm, m);
            }
            0xaa => { let (b, c) = (u1 as usize & 255, u1 as usize >> 8); *r.add(aa) = (f32::from_bits(*r.add(b)) % f32::from_bits(*r.add(c))).to_bits() }
            0xaf => { let (b, c) = (u1 as usize & 255, u1 as usize >> 8); let v = f64::from_bits(l!(b)) % f64::from_bits(l!(c)); wl!(aa, v.to_bits()) }
            0xca => *r.add(a4) = (f32::from_bits(*r.add(a4)) % f32::from_bits(*r.add(b4))).to_bits(),
            0xcf => { let v = f64::from_bits(l!(a4)) % f64::from_bits(l!(b4)); wl!(a4, v.to_bits()) }
            _ => return INTERP,
        }
        0
    }
}

/// What all code shares.
///
/// Registers: rbx the registers of the method, r13 the Java heap, r14 what is left of the slice, r15 the `Vm`. rax, rcx, rdx, xmm0 and xmm1 are for a
/// moment, all others hold values.
fn stubs(rx: u64, count: u32, data: u32) -> (Vec<u8>, Stubs) {
    let mut a = Asm::new(rx, false, false);
    let mut s = Stubs { bmi: is_x86_feature_detected!("bmi2"), sse4: is_x86_feature_detected!("sse4.1"), signs: [rx, rx + 16], ..Default::default() };
    for _ in 0..4 { a.u32(1 << 31); }
    for _ in 0..2 { a.u64(1 << 63); }
    let save = |k: u8| field(offset_of!(Dj, save) + k as usize * 8);
    let keep = |a: &mut Asm| { for k in 0..8 { a.store(true, save(k), gen::GP[k as usize]); } for k in 8..22 { a.sse(PF2, 1, 0x11, false, k - 6, save(k), 0); } };
    let load = |a: &mut Asm| { for k in 0..8 { a.mov(true, gen::GP[k as usize], save(k)); } for k in 8..22 { a.sse(PF2, 1, 0x10, false, k - 6, save(k), 0); } };
    // functions want rsp to be a multiple of 16, and nobody knows what it is here
    let call = |a: &mut Asm, f: usize| {
        a.push(RSP);
        a.push_m(at(RSP, 0));
        a.alu_i(AND, true, RSP, -16);
        // (always as long as this: where all of it lies does not depend on where the program is, and code in files relies on that)
        a.u8(0x48);
        a.u8(0xb8);
        a.u64(f as u64);
        a.call_r(RAX);
        a.mov(true, RSP, at(RSP, 8));
    };
    // enter(vm, code, registers, result of a call, ways back into the frames below, how many)
    s.enter = a.here();
    for r in [RBP, RBX, 12, 13, 14, 15] { a.push(r); }
    a.mov(true, 15, RDI);
    a.store(true, field(offset_of!(Dj, sp)), RSP);
    a.mov(true, RBX, RDX);
    a.mov(true, RAX, RCX);
    a.mov(true, 13, heapf(offset_of!(Heap, base)));
    a.mov(false, 14, field(offset_of!(Dj, left)));
    a.test(true, 9, 9);
    let many = a.jcc8(NE);
    a.call_r(RSI);
    let home = a.here();
    a.movi(RCX, RET);
    // why is in ecx
    let leave = a.here();
    a.store(true, field(offset_of!(Dj, val)), RAX);
    a.store(true, field(offset_of!(Dj, regs)), RBX);
    a.store(false, field(offset_of!(Dj, left)), 14);
    a.mov(false, RAX, RCX);
    a.mov(true, RSP, field(offset_of!(Dj, sp)));
    for r in [15, 14, 13, 12, RBX, RBP] { a.pop(r); }
    a.ret();
    a.to8(many);
    a.movi(RDX, home);
    a.push(RDX);
    let next = a.here();
    a.push_m(at(8, 0));
    a.alu_i(ADD, true, 8, 8);
    a.alu_i(SUB, true, 9, 1);
    a.jcc(NE, next);
    a.jmp_r(RSI);
    // a way out: what it means lies behind the call
    s.out = a.here();
    keep(&mut a);
    a.pop(RAX);
    a.movi(RCX, OUT);
    a.jmp(leave);
    // a method without code, and one that only the interpreter can call
    for why in [CALL, REDO] {
        if why == CALL { s.call = a.here() } else { s.redo = a.here() }
        keep(&mut a);
        a.store(true, field(offset_of!(Dj, rec)), RCX);
        // where the call is
        if why == REDO { a.mov(true, RAX, at(RSP, 0)); }
        a.movi(RCX, why);
        a.jmp(leave);
    }
    s.grow = a.here();
    keep(&mut a);
    a.store(true, field(offset_of!(Dj, rec)), RCX);
    a.mov(true, RDI, 15);
    a.mov(true, RSI, RBX);
    a.mov(true, RDX, RCX);
    call(&mut a, grow as extern "sysv64" fn(*mut Vm, u64, *const Rec) -> u64 as usize);
    a.test(true, RAX, RAX);
    let over = a.jcc_(E);
    a.mov(true, RBX, RAX);
    load(&mut a);
    a.mov(true, RCX, field(offset_of!(Dj, rec)));
    a.jmp_r(at(RCX, 0));
    a.to(over);
    a.movi(RCX, OVER);
    a.jmp(leave);
    let words = |a: &mut Asm| for k in 0..4 { a.store(false, at(RBX, 12 + k * 4), gen::GP[k as usize]); };
    type F = extern "sysv64" fn(*mut Vm, *const Rec, u64) -> Pair;
    for (k, f) in [native as F, nativev as F].into_iter().enumerate() {
        if k == 0 { s.native4 = a.here(); words(&mut a); s.native = a.here(); } else { s.nativev = a.here(); keep(&mut a); }
        a.alu_i(SUB, false, 14, 2);
        a.mov(true, RDI, 15);
        a.mov(true, RSI, RCX);
        a.mov(true, RDX, RBX);
        call(&mut a, f as usize);
        a.test(true, RDX, RDX);
        let bad = a.jcc8(NE);
        a.ret();
        a.to8(bad);
        a.mov(false, RCX, RDX);
        a.jmp(leave);
    }
    // the function in rsi, where its arguments are in rdx. Not equal: it has to be called again in another way
    s.leaf = a.here();
    a.mov(true, RDI, 15);
    call(&mut a, leaf as extern "sysv64" fn(*mut Vm, NativeFn, *const u32) -> Pair as usize);
    a.test(false, RDX, RDX);
    a.ret();
    // for those that may take long: if the turn is over by the clock, the next jump back or call finds that nothing is left of it
    s.leafq = a.here();
    a.mov(true, RDI, 15);
    call(&mut a, leafq as extern "sysv64" fn(*mut Vm, NativeFn, *const u32) -> Pair as usize);
    a.mov(true, RCX, RDX);
    a.shift_i(SHR, true, RCX, 32);
    let on = a.jcc8(E);
    a.movi(14, 1);
    a.to8(on);
    a.test(false, RDX, RDX);
    a.ret();
    s.leafv = a.here();
    words(&mut a);
    a.mov(true, RSI, at(RCX, offset_of!(Rec, x) as i32));
    a.lea(true, RDX, at(RBX, 12));
    a.jmp(s.leaf);
    // accessors
    let place = |a: &mut Asm| { a.mov(false, RAX, at(RCX, offset_of!(Rec, x) as i32)); a.alu(ADD, true, RAX, 13); idx(RAX, RSI, 0, 0) };
    for k in 0..6 {
        s.gets[k] = a.here();
        let m = place(&mut a);
        match k { 0 => a.movzx(0, RAX, m), 1 => a.movsx(0, false, RAX, m), 2 => a.movsx(1, false, RAX, m), 3 => a.movzx(1, RAX, m), 4 => a.mov(false, RAX, m), _ => a.mov(true, RAX, m) }
        a.ret();
    }
    for k in 0..7 {
        s.sets[k] = a.here();
        let m = place(&mut a);
        match k { 0 => a.store8(m, RDI), 1 => a.store16(m, RDI), 2 | 4 => a.store(false, m, RDI), 3 => a.store(true, m, RDI), 5 => a.sse(PF3, 1, 0x11, false, 3, m, 0), _ => a.sse(PF2, 1, 0x11, false, 3, m, 0) }
        if k == 4 { a.mov(false, RCX, RSI); a.shift_i(SHR, false, RCX, CARD_SHIFT as u8); a.alu(ADD, true, RCX, heapf(offset_of!(Heap, cards))); a.store8_i(at(RCX, 0), 1); }
        a.ret();
    }
    s.nop = a.here();
    a.ret();
    // the number of the instruction in edx
    s.one = a.here();
    a.store(false, at(RBX, (F_PC as i32 - HDR as i32) * 4), RDX);
    a.mov(true, RDI, 15);
    a.mov(true, RSI, RBX);
    call(&mut a, one as extern "sysv64" fn(*mut Vm, *mut u32, u32) -> u64 as usize);
    a.ret();
    // what is too big for a whole number becomes the biggest or the smallest one, and what is no number 0
    for k in 0..4 {
        s.big[k] = a.here();
        let top = if k & 1 == 0 { 1u64 << 31 } else { 1 << 63 };
        a.sse(N, 1, 0x57, false, 1, 1u8, 0);
        a.sse(if k > 1 { P66 } else { N }, 1, 0x2e, false, 0, 1u8, 0);
        let nan = a.jcc8(P_);
        let up = a.jcc8(crate::a64::jit::x86::A);
        a.movi(RAX, top);
        a.ret();
        a.to8(up);
        a.movi(RAX, top - 1);
        a.ret();
        a.to8(nan);
        a.alu(XOR, false, RAX, RAX);
        a.ret();
    }
    // these leave the registers alone that hold values
    let quiet = |a: &mut Asm, f: usize, args: &[(u8, u8)]| {
        let p = a.here();
        keep(a);
        for (d, s) in args { a.mov(true, *d, *s); }
        a.mov(true, RDI, 15);
        call(a, f);
        load(a);
        p
    };
    // eax: a class, ecx: is it one of those? Not equal: yes
    let slow = quiet(&mut a, isa as extern "sysv64" fn(*mut Vm, u32, u32) -> u32 as usize, &[(RSI, RAX), (RDX, RCX)]);
    a.test(false, RAX, RAX);
    a.ret();
    // as `instance_of` begins
    s.isa = a.here();
    a.imul_i(false, RDX, RAX, 31);
    a.alu(XOR, false, RDX, RCX);
    a.alu_i(AND, false, RDX, ISA as i32 - 1);
    a.imul_i(false, RDX, RDX, std::mem::size_of::<(ClassId, ClassId, bool)>() as i32);
    a.alu(ADD, true, RDX, field(offset_of!(Dj, isa)));
    a.alu(CMP, false, RAX, at(RDX, offset_of!((ClassId, ClassId, bool), 0) as i32));
    a.jcc(NE, slow);
    a.alu(CMP, false, RCX, at(RDX, offset_of!((ClassId, ClassId, bool), 1) as i32));
    a.jcc(NE, slow);
    a.movzx(0, RAX, at(RDX, offset_of!((ClassId, ClassId, bool), 2) as i32));
    a.test(false, RAX, RAX);
    a.ret();
    // array eax, value ecx, site edx
    let slow = quiet(&mut a, fits as extern "sysv64" fn(*mut Vm, u32, u32, u32) -> u32 as usize, &[(RSI, RAX), (8, RDX), (RDX, RCX), (RCX, 8)]);
    a.test(false, RAX, RAX);
    a.ret();
    s.fits = a.here();
    a.push(RSI);
    a.push(RDI);
    a.push(RAX);
    a.mov(false, RSI, idx(13, RAX, 0, 0));
    a.mov(false, RDI, idx(13, RCX, 0, 0));
    for r in [RSI, RDI] { a.shift_i(SHR, false, r, H_CLASS_SHIFT as u8); }
    a.imul_i(false, RAX, RSI, K1 as i32);
    a.push(RDX);
    a.imul_i(false, RDX, RDI, K2 as i32);
    a.alu(XOR, false, RAX, RDX);
    a.pop(RDX);
    a.shift_i(SHR, false, RAX, 22);
    a.shift_i(SHL, false, RAX, 4);
    a.alu(ADD, true, RAX, field(offset_of!(Dj, many)));
    a.alu_i(OR, false, RSI, OF_ARRAY as i32);
    a.alu(CMP, false, RSI, at(RAX, 0));
    let x = a.jcc8(NE);
    a.alu(CMP, false, RDI, at(RAX, 4));
    let y = a.jcc8(NE);
    // (not equal: it may be there)
    a.pop(RAX);
    a.pop(RDI);
    a.pop(RSI);
    a.test(false, RAX, RAX);
    a.ret();
    a.to8(x);
    a.to8(y);
    a.pop(RAX);
    a.pop(RDI);
    a.pop(RSI);
    a.jmp(slow);
    // class ecx, how many eax
    s.arr = quiet(&mut a, arr as extern "sysv64" fn(*mut Vm, u32, u32) -> u32 as usize, &[(RSI, RCX), (RDX, RAX)]);
    a.test(false, RAX, RAX);
    a.ret();
    // a string in eax
    s.hash = quiet(&mut a, hash as extern "sysv64" fn(*mut Vm, u32) -> u32 as usize, &[(RSI, RAX)]);
    a.ret();
    // an object in eax. Equal: no
    s.lock = quiet(&mut a, lock as extern "sysv64" fn(*mut Vm, u32) -> u32 as usize, &[(RSI, RAX)]);
    a.test(false, RAX, RAX);
    a.ret();
    s.unlock = quiet(&mut a, unlock as extern "sysv64" fn(*mut Vm, u32) -> u32 as usize, &[(RSI, RAX)]);
    // somebody waited for it: it is their turn soon
    a.alu_i(CMP, false, at(15, offset_of!(Vm, next) as i32), 0);
    let j = a.jcc8(E);
    a.alu(XOR, false, 14, 14);
    a.to8(j);
    a.test(false, RAX, RAX);
    a.ret();
    // Strings eax and ecx: 1 in eax if they are equal, and the flags say so, too. All other registers stay.
    s.equal = a.here();
    a.alu(CMP, false, RAX, RCX);
    let same = a.jcc_(E);
    a.test(false, RCX, RCX);
    let null = a.jcc_(E);
    a.mov(false, RDX, idx(13, RAX, 0, 0));
    a.alu(XOR, false, RDX, idx(13, RCX, 0, 0));
    a.shift_i(SHR, false, RDX, H_CLASS_SHIFT as u8);
    let other = a.jcc_(NE);
    // the length, and whether a letter takes two bytes: that is so only if it has to be
    a.mov(false, RDX, idx(13, RAX, 0, count as i32));
    a.alu(CMP, false, RDX, idx(13, RCX, 0, count as i32));
    let long = a.jcc_(NE);
    a.lea(true, RAX, idx(13, RAX, 0, data as i32));
    a.lea(true, RCX, idx(13, RCX, 0, data as i32));
    a.push(RSI);
    a.mov(false, RSI, RDX);
    a.shift_i(SHR, false, RSI, 1);
    let j = a.jcc8(AE);
    a.alu(ADD, false, RSI, RSI);
    a.to8(j);
    let mut no = vec![];
    for n in [8, 4, 1] {
        let next = a.here();
        a.alu_i(SUB, false, RSI, n);
        let j = a.jcc8(crate::a64::jit::x86::L);
        match n { 1 => { a.movzx(0, RDX, at(RAX, 0)); a.alu8(CMP, RDX, at(RCX, 0)); } _ => { a.mov(n == 8, RDX, at(RAX, 0)); a.alu(CMP, n == 8, RDX, at(RCX, 0)); } }
        no.push(a.jcc_(NE));
        a.alu_i(ADD, true, RAX, n);
        a.alu_i(ADD, true, RCX, n);
        a.jmp(next);
        a.to8(j);
        a.alu_i(ADD, false, RSI, n);
    }
    a.pop(RSI);
    a.to(same);
    a.movi(RAX, 1);
    a.test(false, RAX, RAX);
    a.ret();
    for j in no { a.to(j); }
    a.pop(RSI);
    for j in [null, other, long] { a.to(j); }
    a.alu(XOR, false, RAX, RAX);
    a.ret();
    // an object of class ecx
    s.obj = quiet(&mut a, obj as extern "sysv64" fn(*mut Vm, u32) -> u32 as usize, &[(RSI, RCX)]);
    a.ret();
    // class ecx has a new reference in its static fields
    s.dirty = quiet(&mut a, dirty as extern "sysv64" fn(*mut Vm, u32) as usize, &[(RSI, RCX)]);
    a.ret();
    // class eax, method edx at site ecx: record to rcx
    let slow = quiet(&mut a, miss as extern "sysv64" fn(*mut Vm, u32, u32, u32) -> u64 as usize, &[(RSI, RAX)]);
    a.mov(true, RCX, RAX);
    a.ret();
    s.miss = a.here();
    a.push(RSI);
    a.mov(true, RSI, field(offset_of!(Dj, cells)));
    a.alu_i(CMP, false, idx(RSI, RCX, 3, 0), NONE as i32);
    let none = a.jcc8(E);
    a.mov(true, RSI, field(offset_of!(Dj, poly)));
    a.store8_i(idx(RSI, RCX, 0, 0), 1);
    a.push(RDI);
    a.imul_i(false, RSI, RAX, K1 as i32);
    a.imul_i(false, RDI, RDX, K2 as i32);
    a.alu(XOR, false, RSI, RDI);
    a.shift_i(SHR, false, RSI, 22);
    a.shift_i(SHL, false, RSI, 4);
    a.alu(ADD, true, RSI, field(offset_of!(Dj, many)));
    a.alu(CMP, false, RAX, at(RSI, 0));
    let x = a.jcc8(NE);
    a.alu(CMP, false, RDX, at(RSI, 4));
    let y = a.jcc8(NE);
    a.mov(false, RCX, at(RSI, 8));
    a.alu(ADD, true, RCX, field(offset_of!(Dj, recs)));
    a.pop(RDI);
    a.pop(RSI);
    a.ret();
    a.to8(x);
    a.to8(y);
    a.pop(RDI);
    a.to8(none);
    a.pop(RSI);
    a.jmp(slow);
    (a.b, s)
}
