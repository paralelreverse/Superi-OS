//! An interpreter for the 64-bit Arm instruction set. Guest addresses are host
//! addresses: there is no address translation and nothing is copied, so a
//! library costs exactly the pages it touches.
use super::simd;

/// Why execution came back to the kernel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stop { Budget, Svc, Hle(u16), Brk(u16), Undef(u32), Fault(u64) }

#[repr(C, align(16))]
#[derive(Clone)]
pub struct Cpu {
    // these two in this order: translated code reaches all but x[31] with short distances
    pub sp: u64,
    pub x: [u64; 32], // x[31] always reads zero
    pub pc: u64,
    pub v: [[u64; 2]; 32],
    pub n: bool, pub z: bool, pub c: bool, pub vf: bool,
    pub tpidr: u64,
    pub fpcr: u32,
    pub fpsr: u32,
    pub excl: u64,
    /// what an exclusive load has read; something to exchange for a fence
    pub seen: [u64; 2],
    pub fence: u64,
    pub stop: Option<Stop>,
    pub now: u64,
    /// The next instruction is being read, which may not be possible.
    fetch: bool,
    // ---- for translated code (jit) ----
    /// flags: N 15, Z 14, not C 8, V 0
    pub jf: u16,
    /// what is left of the slice
    pub left: i32,
    /// where the table of goals is, and how many it has less one
    pub tab: u64,
    pub mask: u32,
    /// what the goals in there count from
    pub base: u64,
    /// the goals that were looked for last
    pub near: u64,
    /// how numbers are handled: in translated code, and everywhere else
    pub mx: u32,
    pub mx0: u32,
    /// the interpreter does an instruction for it
    pub busy: u32,
    /// where this hand counts, and how many places there are less one; which of the two tables this is; how many blocks were interpreted
    pub counts: u64,
    pub cmask: u32,
    pub careful: bool,
    pub blocks: u32,
    /// what it knows about the tables may not be true any more
    pub halt: bool,
    /// its stack when it was entered, and where it left from
    pub land: u64,
    pub site: u64,
}
pub type H = fn(&mut Cpu, u32);
/// A function of ours that needs nothing but the registers and memory: the result for x0, or None if it has to be done the long way (`Stop::Hle`).
pub type Leaf = fn(&mut Cpu) -> Option<u64>;
/// By number; set once, before native code runs
pub static mut LEAVES: &[Option<Leaf>] = &[];
pub fn leaf(n: u16) -> Option<Leaf> { unsafe { let l = LEAVES; l.get(n as usize).copied().flatten() } }
/// Nanoseconds that have passed; set once
pub static mut CLOCK: Option<&'static dyn Fn() -> u64> = None;
/// The same since 1970
pub static mut WALL: Option<&'static dyn Fn() -> u64> = None;
impl Default for Cpu { fn default() -> Cpu { Cpu { x: [0; 32], sp: 0, pc: 0, v: [[0; 2]; 32], n: false, z: false, c: false, vf: false, tpidr: 0, fpcr: 0, fpsr: 0, excl: 0, seen: [0; 2], fence: 0, stop: None, now: 0, fetch: false, jf: 0, left: 0, tab: 0, mask: 0, base: 0, near: 0, mx: 0, mx0: 0, busy: 0, counts: 0, cmask: 0, careful: false, blocks: 0, halt: false, land: 0, site: 0 } } }

#[inline(always)] pub fn bits(i: u32, hi: u32, lo: u32) -> u32 { i >> lo & ((1u32 << (hi - lo + 1)) - 1) }
#[inline(always)] pub fn rd(i: u32) -> usize { (i & 31) as usize }
#[inline(always)] pub fn rn(i: u32) -> usize { (i >> 5 & 31) as usize }
#[inline(always)] pub fn rm(i: u32) -> usize { (i >> 16 & 31) as usize }
#[inline(always)] pub fn sext(v: u64, b: u32) -> u64 { ((v << (64 - b)) as i64 >> (64 - b)) as u64 }

/// Lowest address a program may touch; anything below is a null pointer.
const LOW: u64 = 0x1000;
/// End of the address space. In a web page that is the end of memory.
#[cfg(not(target_arch = "wasm32"))]
#[inline(always)] fn top() -> u64 { 1 << 47 }
#[cfg(target_arch = "wasm32")]
#[inline(always)] fn top() -> u64 { (core::arch::wasm32::memory_size(0) as u64 * 65536) - 16 }
impl Cpu {
    #[inline(always)] pub fn w(&mut self, r: usize, v: u64) { self.x[r] = v; self.x[31] = 0; }
    #[inline(always)] pub fn wsz(&mut self, r: usize, v: u64, sf: bool) { self.w(r, if sf { v } else { v as u32 as u64 }); }
    #[inline(always)] pub fn rsp(&self, r: usize) -> u64 { if r == 31 { self.sp } else { self.x[r] } }
    #[inline(always)] pub fn wsp(&mut self, r: usize, v: u64) { if r == 31 { self.sp = v } else { self.x[r] = v } }
    #[inline(always)] pub fn bad(&mut self, a: u64) -> bool { if a.wrapping_sub(LOW) >= top() - LOW { self.stop = Some(Stop::Fault(a)); return true; } false }
    #[inline(always)] pub fn plain(&self, a: u64) -> bool { a.wrapping_sub(LOW) < top() - LOW }
    /// The address without what programs keep in its top byte, which the processor does not look at
    #[cold] #[inline(never)] fn far(&mut self, a: u64) -> u64 { let b = a & 0x00ff_ffff_ffff_ffff; if b != a && b.wrapping_sub(LOW) < top() - LOW { return b; } self.stop = Some(Stop::Fault(a)); 0 }
    /// Where an address that was just used leads, without its top byte if that says something of its own
    fn home(&self, a: u64) -> u64 { if self.plain(a) { a } else { a & 0x00ff_ffff_ffff_ffff } }
    // memory that is not there faults here (trap.rs): nothing may have changed yet, and nothing may be left out because nobody needs the result
    #[cfg(target_arch = "x86_64")]
    #[inline(always)] pub fn ld<T: Copy + Default>(&mut self, a: u64) -> T { let mut a = a; if a.wrapping_sub(LOW) >= top() - LOW { a = self.far(a); if a == 0 { return T::default(); } } let v = unsafe { (a as usize as *const T).read_volatile() }; std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst); v }
    #[cfg(target_arch = "x86_64")]
    #[inline(always)] pub fn st<T: Copy>(&mut self, a: u64, v: T) { let mut a = a; if a.wrapping_sub(LOW) >= top() - LOW { a = self.far(a); if a == 0 { return; } } unsafe { (a as usize as *mut T).write_volatile(v) } std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst); }
    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)] pub fn ld<T: Copy + Default>(&mut self, a: u64) -> T { if self.bad(a) { return T::default(); } unsafe { (a as usize as *const T).read_unaligned() } }
    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)] pub fn st<T: Copy>(&mut self, a: u64, v: T) { if self.bad(a) { return; } unsafe { (a as usize as *mut T).write_unaligned(v) } }
    pub fn cond(&self, c: u32) -> bool {
        let r = match c >> 1 { 0 => self.z, 1 => self.c, 2 => self.n, 3 => self.vf, 4 => self.c && !self.z, 5 => self.n == self.vf, 6 => self.n == self.vf && !self.z, _ => return true };
        r != (c & 1 != 0)
    }
    pub fn nzcv(&self) -> u32 { (self.n as u32) << 31 | (self.z as u32) << 30 | (self.c as u32) << 29 | (self.vf as u32) << 28 }
    pub fn set_nzcv(&mut self, v: u32) { self.n = v >> 31 & 1 != 0; self.z = v >> 30 & 1 != 0; self.c = v >> 29 & 1 != 0; self.vf = v >> 28 & 1 != 0; }
    #[inline(always)]
    fn addc(&mut self, a: u64, b: u64, ci: u64, sf: bool, flags: bool) -> u64 {
        if sf {
            let (s, c1) = a.overflowing_add(b);
            let (s, c2) = s.overflowing_add(ci);
            if flags { self.n = (s as i64) < 0; self.z = s == 0; self.c = c1 | c2; self.vf = ((a ^ s) & (b ^ s)) >> 63 != 0; }
            s
        } else {
            let t = a as u32 as u64 + b as u32 as u64 + ci;
            let s = t as u32;
            if flags { self.n = (s as i32) < 0; self.z = s == 0; self.c = t >> 32 != 0; self.vf = ((a as u32 ^ s) & (b as u32 ^ s)) >> 31 != 0; }
            s as u64
        }
    }
    fn logic_flags(&mut self, v: u64, sf: bool) { self.n = if sf { (v as i64) < 0 } else { (v as i32) < 0 }; self.z = if sf { v == 0 } else { v as u32 == 0 }; self.c = false; self.vf = false; }
    pub fn undef(&mut self, i: u32) { self.stop = Some(Stop::Undef(i)); }

    /// Execute up to `n` instructions.
    pub fn run(&mut self, n: u32) -> (Stop, u32) {
        #[cfg(target_arch = "x86_64")]
        if super::jit::on() { return super::jit::run(self, n); }
        self.interpret(n)
    }
    /// The same, one by one and without translating anything
    pub fn interpret(&mut self, n: u32) -> (Stop, u32) { self.go(n, 0) }
    /// Not further than to the end of a block
    pub fn walk(&mut self, n: u32) -> (Stop, u32) { self.go(n, 1) }
    /// One block after the other, as long as there is no better way (jit::further)
    #[cfg(target_arch = "x86_64")]
    pub fn stroll(&mut self, n: u32) -> (Stop, u32) { self.go(n, 2) }
    fn go(&mut self, n: u32, how: u32) -> (Stop, u32) {
        self.stop = None;
        #[cfg(target_arch = "x86_64")]
        let used = {
            extern "sysv64" fn steps(c: u64, n: u64) -> u64 { unsafe { &mut *(c as *mut Cpu) }.steps((n >> 2) as u32, n as u32 & 3) as u64 }
            self.fetch = false;
            match super::trap::guard(steps, self as *mut Cpu as u64, (n as u64) << 2 | how as u64) {
                Some(k) => k as u32,
                None => { if self.fetch { self.fetch = false; self.pc += 4; } self.stop = Some(Stop::Fault(super::trap::address())); 1 }
            }
        };
        #[cfg(not(target_arch = "x86_64"))]
        let used = self.steps(n, how);
        match self.stop.take() { None => (Stop::Budget, used), Some(s) => { if matches!(s, Stop::Undef(_) | Stop::Fault(_) | Stop::Brk(_)) { self.pc -= 4; } (s, used) } }
    }
    /// Can there be an instruction? Whoever jumps to nowhere gets a fault for the address he jumped to.
    #[cfg(target_arch = "x86_64")]
    #[inline(never)]
    fn page(&mut self, pc: u64) -> bool {
        if pc & 3 != 0 || self.bad(pc) { self.stop = Some(Stop::Fault(pc)); self.pc = pc + 4; return false; }
        unsafe { (&mut self.fetch as *mut bool).write_volatile(true); (pc as usize as *const u32).read_volatile(); (&mut self.fetch as *mut bool).write_volatile(false); }
        true
    }
    #[inline(always)]
    fn steps(&mut self, n: u32, how: u32) -> u32 {
        let t = table();
        let mut left = n;
        #[cfg(target_arch = "x86_64")]
        let mut page = 1;
        while left != 0 {
            left -= 1;
            let pc = self.pc;
            #[cfg(target_arch = "x86_64")]
            if pc >> 12 != page || pc & 3 != 0 { if !self.page(pc) { break; } page = pc >> 12; }
            let i = unsafe { *(pc as usize as *const u32) };
            self.pc = pc + 4;
            t[(i >> 21) as usize](self, i);
            if self.stop.is_some() { break; }
            if how != 0 && i >> 26 & 7 == 5 && i >> 22 != 0x354 {
                #[cfg(target_arch = "x86_64")]
                if how == 2 && super::jit::further(self) { continue; }
                break;
            }
        }
        n - left
    }
}
pub fn table() -> &'static [H; 2048] {
    static T: std::sync::OnceLock<Box<[H; 2048]>> = std::sync::OnceLock::new();
    T.get_or_init(|| { let mut t: Box<[H; 2048]> = Box::new([undef as H; 2048]); for (i, f) in t.iter_mut().enumerate() { *f = classify((i as u32) << 21); } t })
}
fn undef(c: &mut Cpu, i: u32) { c.undef(i) }
fn classify(i: u32) -> H {
    let op = i >> 21;
    match i >> 25 & 15 {
        8 | 9 => match i >> 23 & 7 {
            0 | 1 => adr,
            2 => match op >> 8 { 0 | 1 => addsub_imm, 2 | 3 => addsub_imm, 6 | 7 => addsub_imm, _ => addsub_imm },
            4 => logic_imm, 5 => mov_wide, 6 => bitfield, 7 => extr, _ => undef,
        },
        10 | 11 => match i >> 29 {
            0 | 4 => if i >> 31 != 0 { bl } else { b },
            1 | 5 => if i >> 25 & 1 == 0 { if i >> 24 & 1 == 0 { cbz } else { cbnz } } else { tbz },
            2 => if i >> 25 & 1 == 0 { bcond } else { undef },
            6 => if i >> 25 & 1 == 0 { if i >> 24 & 1 == 0 { exc } else { system } } else { br },
            _ => undef,
        },
        4 | 6 | 12 | 14 => loadstore(i),
        5 | 13 => dpreg(i),
        7 | 15 => simd::classify(i),
        _ => undef,
    }
}
// ---- immediate ----
fn adr(c: &mut Cpu, i: u32) { let imm = sext(((i >> 5 & 0x7ffff) << 2 | i >> 29 & 3) as u64, 21); let pc = c.pc - 4; let v = if i >> 31 != 0 { (pc & !0xfff).wrapping_add(imm << 12) } else { pc.wrapping_add(imm) }; c.w(rd(i), v); }
fn addsub_imm(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let mut imm = (i >> 10 & 0xfff) as u64;
    if i >> 22 & 1 != 0 { imm <<= 12; }
    let a = c.rsp(rn(i));
    let (b, ci) = if i >> 30 & 1 != 0 { (!imm, 1) } else { (imm, 0) };
    if i >> 29 & 1 != 0 { let r = c.addc(a, b, ci, sf, true); c.w(rd(i), r); }
    else { let r = a.wrapping_add(b).wrapping_add(ci); c.wsp(rd(i), if sf { r } else { r as u32 as u64 }); }
}
/// The number that `n`, `immr` and `imms` stand for (DecodeBitMasks): ones in every element of 2 to 64 bits, turned to the right
pub fn bitmask(n: u32, immr: u32, imms: u32) -> Option<u64> {
    let key = n << 6 | !imms & 0x3f;
    if key < 2 { return None; }
    let size = 1u32 << (31 - key.leading_zeros());
    let (ones, turn) = (imms & (size - 1), immr & (size - 1));
    if ones == size - 1 { return None; }
    let every = u64::MAX / (u64::MAX >> (64 - size));
    Some((every * ((2u64 << ones) - 1)).rotate_right(turn))
}
fn logic_imm(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let m = match bitmask(i >> 22 & 1, i >> 16 & 63, i >> 10 & 63) { Some(m) => m, None => return c.undef(i) };
    let a = c.x[rn(i)];
    let op = i >> 29 & 3;
    let mut r = match op { 0 | 3 => a & m, 1 => a | m, _ => a ^ m };
    if !sf { r = r as u32 as u64; }
    if op == 3 { c.logic_flags(r, sf); c.w(rd(i), r); } else { c.wsp(rd(i), r); }
}
fn mov_wide(c: &mut Cpu, i: u32) {
    let sh = (i >> 21 & 3) * 16;
    let v = ((i >> 5 & 0xffff) as u64) << sh;
    let r = match i >> 29 & 3 { 0 => !v, 2 => v, 3 => c.x[rd(i)] & !(0xffff << sh) | v, _ => return c.undef(i) };
    c.wsz(rd(i), r, i >> 31 != 0);
}
fn bitfield(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let (r, s) = (i >> 16 & 63, i >> 10 & 63);
    let sz = if sf { 64 } else { 32 };
    let a = if sf { c.x[rn(i)] } else { c.x[rn(i)] as u32 as u64 };
    let op = i >> 29 & 3;
    // width of the field and where it goes
    let (w, v, at) = if s >= r { (s - r + 1, a >> r, 0) } else { (s + 1, a, sz - r) };
    let m = if w == 64 { u64::MAX } else { (1u64 << w) - 1 };
    let f = (v & m) << at;
    let o = match op {
        2 => f,
        0 => { let t = sext(v & m, w); t << at }
        1 => c.x[rd(i)] & !(m << at) | f,
        _ => return c.undef(i),
    };
    c.wsz(rd(i), o, sf);
}
fn extr(c: &mut Cpu, i: u32) {
    let l = i >> 10 & 63;
    if i >> 31 != 0 { let r = if l == 0 { c.x[rm(i)] } else { c.x[rm(i)] >> l | c.x[rn(i)] << (64 - l) }; c.w(rd(i), r); }
    else { let t = (c.x[rn(i)] as u32 as u64) << 32 | c.x[rm(i)] as u32 as u64; c.w(rd(i), (t >> (l & 31)) as u32 as u64); }
}
// ---- branches ----
fn b(c: &mut Cpu, i: u32) { c.pc = (c.pc - 4).wrapping_add(sext((i & 0x3ff_ffff) as u64, 26) << 2); }
fn bl(c: &mut Cpu, i: u32) { c.x[30] = c.pc; c.pc = (c.pc - 4).wrapping_add(sext((i & 0x3ff_ffff) as u64, 26) << 2); }
#[inline(always)] fn imm19(i: u32) -> u64 { sext((i >> 5 & 0x7ffff) as u64, 19) << 2 }
fn cbz(c: &mut Cpu, i: u32) { let v = c.x[rd(i)]; if (if i >> 31 != 0 { v } else { v as u32 as u64 }) == 0 { c.pc = (c.pc - 4).wrapping_add(imm19(i)); } }
fn cbnz(c: &mut Cpu, i: u32) { let v = c.x[rd(i)]; if (if i >> 31 != 0 { v } else { v as u32 as u64 }) != 0 { c.pc = (c.pc - 4).wrapping_add(imm19(i)); } }
fn tbz(c: &mut Cpu, i: u32) { let b = i >> 31 << 5 | i >> 19 & 31; if (c.x[rd(i)] >> b & 1) as u32 == i >> 24 & 1 { c.pc = (c.pc - 4).wrapping_add(sext((i >> 5 & 0x3fff) as u64, 14) << 2); } }
fn bcond(c: &mut Cpu, i: u32) { if c.cond(i & 15) { c.pc = (c.pc - 4).wrapping_add(imm19(i)); } }
fn br(c: &mut Cpu, i: u32) {
    let t = c.x[rn(i)];
    match i >> 21 & 15 { // pointer authentication variants behave as the plain ones
        0 | 8 => c.pc = t,
        1 | 9 => { c.x[30] = c.pc; c.pc = t; }
        2 => c.pc = if i >> 10 & 63 != 0 { c.x[30] } else { t },
        _ => c.undef(i),
    }
}
/// What time is it (clock_gettime)? Games ask hundreds of times for each picture, and on a phone they need no kernel for that, either. Clocks that
/// count the work of threads are for the long way.
fn clock(c: &mut Cpu) -> bool {
    let (k, p) = (c.x[0], c.x[1]);
    if p < 4096 || p & 7 != 0 || p >> 47 != 0 { return false; }
    let ns = match (k, unsafe { (CLOCK, WALL) }) { (1 | 4 | 6 | 7, (Some(f), _)) => f(), (0 | 5, (_, Some(f))) => f(), _ => return false };
    c.st(p, [ns / 1_000_000_000, ns % 1_000_000_000]);
    if c.stop.is_none() { c.x[0] = 0; }
    true
}
fn exc(c: &mut Cpu, i: u32) {
    let imm = (i >> 5) as u16;
    if i == 0xd400_0001 && c.x[8] == 113 && clock(c) { return; }
    if i >> 21 & 7 == 2 && i & 31 == 0 { if let Some(f) = leaf(imm) { if let Some(v) = f(c) { c.x[0] = v; return; } } }
    c.stop = Some(match (i >> 21 & 7, i & 31) { (0, 1) => Stop::Svc, (1, 0) => Stop::Brk(imm), (2, 0) => Stop::Hle(imm), _ => Stop::Undef(i) });
}
fn system(c: &mut Cpu, i: u32) {
    let (l, op0, op1, crn, crm, op2) = (i >> 21 & 1, i >> 19 & 3, i >> 16 & 7, i >> 12 & 15, i >> 8 & 15, i >> 5 & 7);
    let t = rd(i);
    if op0 == 0 {
        // hints and most PSTATE writes have no effect here
        if crn == 3 && op2 == 2 { c.excl = 0; }
        if crn == 3 && matches!(op2, 4 | 5) { std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst); }
        if crn == 4 { if op1 == 0 && crm == 0 && op2 == 0 { c.c = !c.c; } }
        return;
    }
    if op0 == 1 {
        // DC ZVA clears a 64 byte block; the other cache operations are moot
        // IC IVAU: somebody has written code
        if op1 == 3 && crn == 7 && crm == 5 && op2 == 1 { c.halt = true; super::jit::invalidate(c.x[t] & !63, 64); }
        if op1 == 3 && crn == 7 && crm == 4 && op2 == 1 { let a = c.x[t] & !63; for k in 0..8 { c.st::<u64>(a + k * 8, 0); } }
        return;
    }
    let reg = op1 << 11 | crn << 7 | crm << 3 | op2;
    const fn r(a: u32, b: u32, c: u32, d: u32) -> u32 { a << 11 | b << 7 | c << 3 | d }
    if l == 1 {
        let v = match (op0, reg) {
            (3, x) if x == r(3, 13, 0, 2) => c.tpidr,
            (3, x) if x == r(3, 13, 0, 3) => 0,
            (3, x) if x == r(3, 4, 2, 0) => c.nzcv() as u64,
            (3, x) if x == r(3, 4, 4, 0) => c.fpcr as u64,
            (3, x) if x == r(3, 4, 4, 1) => c.fpsr as u64,
            (3, x) if x == r(3, 0, 0, 7) => 4,            // DCZID_EL0: 64 bytes
            (3, x) if x == r(3, 0, 0, 1) => 0x8444_c004,  // CTR_EL0
            (3, x) if x == r(3, 14, 0, 0) => 24_000_000,  // CNTFRQ_EL0
            (3, x) if x == r(3, 14, 0, 2) || x == r(3, 14, 0, 1) => { c.now = (c.now + 1).max(unsafe { CLOCK }.map_or(0, |f| f() / 1000 * 24)); c.now }
            (3, x) if x == r(0, 0, 0, 0) => 0x410f_d034,  // MIDR: a plain Cortex-A53
            (3, x) if x >> 11 == 0 => 0,                  // ID registers: nothing optional
            _ => 0,
        };
        c.w(t, v);
    } else {
        let v = c.x[t];
        if reg == r(3, 13, 0, 2) { c.tpidr = v; } else if reg == r(3, 4, 2, 0) { c.set_nzcv(v as u32); } else if reg == r(3, 4, 4, 0) { c.fpcr = v as u32; c.halt = true; } else if reg == r(3, 4, 4, 1) { c.fpsr = v as u32; }
    }
}
// ---- register ----
fn dpreg(i: u32) -> H {
    if i >> 28 & 1 == 0 { return if i >> 24 & 1 == 0 { logic_reg } else if i >> 21 & 1 == 0 { addsub_reg } else { addsub_ext }; }
    if i >> 24 & 1 != 0 { return dp3; }
    match i >> 21 & 7 { 0 => adc, 2 => ccmp, 4 => csel, 6 => if i >> 30 & 1 == 0 { dp2 } else { dp1 }, _ => undef }
}
#[inline(always)]
fn shift(v: u64, ty: u32, n: u32, sf: bool) -> u64 {
    if n == 0 { return v; }
    if sf { match ty { 0 => v << n, 1 => v >> n, 2 => (v as i64 >> n) as u64, _ => v.rotate_right(n) } }
    else { let v = v as u32; (match ty { 0 => v.wrapping_shl(n), 1 => v.wrapping_shr(n), 2 => (v as i32).wrapping_shr(n) as u32, _ => v.rotate_right(n) }) as u64 }
}
fn logic_reg(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let mut m = shift(c.x[rm(i)], i >> 22 & 3, i >> 10 & 63, sf);
    if i >> 21 & 1 != 0 { m = !m; }
    let a = c.x[rn(i)];
    let op = i >> 29 & 3;
    let mut r = match op { 0 | 3 => a & m, 1 => a | m, _ => a ^ m };
    if !sf { r = r as u32 as u64; }
    if op == 3 { c.logic_flags(r, sf); }
    c.w(rd(i), r);
}
fn addsub_reg(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let m = shift(c.x[rm(i)], i >> 22 & 3, i >> 10 & 63, sf);
    let a = c.x[rn(i)];
    let (m, ci) = if i >> 30 & 1 != 0 { (!m, 1) } else { (m, 0) };
    let r = if i >> 29 & 1 != 0 { c.addc(a, m, ci, sf, true) } else { let r = a.wrapping_add(m).wrapping_add(ci); if sf { r } else { r as u32 as u64 } };
    c.w(rd(i), r);
}
#[inline(always)]
fn extend(v: u64, opt: u32, sh: u32) -> u64 { (match opt { 0 => v as u8 as u64, 1 => v as u16 as u64, 2 => v as u32 as u64, 3 => v, 4 => v as i8 as u64, 5 => v as i16 as u64, 6 => v as i32 as u64, _ => v }) << sh }
fn addsub_ext(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let m = extend(c.x[rm(i)], i >> 13 & 7, i >> 10 & 7);
    let a = c.rsp(rn(i));
    let (m, ci) = if i >> 30 & 1 != 0 { (!m, 1) } else { (m, 0) };
    if i >> 29 & 1 != 0 { let r = c.addc(a, m, ci, sf, true); c.w(rd(i), r); } else { let r = a.wrapping_add(m).wrapping_add(ci); c.wsp(rd(i), if sf { r } else { r as u32 as u64 }); }
}
fn adc(c: &mut Cpu, i: u32) {
    if i >> 10 & 63 != 0 {
        // RMIF, SETF8, SETF16
        if i >> 10 & 31 == 1 && i >> 15 & 63 != 0 || i >> 10 & 0x1f == 1 { let v = c.x[rn(i)].rotate_right(i >> 15 & 63) as u32; let m = i & 15; if m & 8 != 0 { c.n = v & 8 != 0; } if m & 4 != 0 { c.z = v & 4 != 0; } if m & 2 != 0 { c.c = v & 2 != 0; } if m & 1 != 0 { c.vf = v & 1 != 0; } return; }
        let v = c.x[rn(i)] as u32;
        let b = if i >> 14 & 1 != 0 { 16 } else { 8 };
        c.n = v >> (b - 1) & 1 != 0; c.z = v << (32 - b) == 0; c.vf = (v >> b ^ v >> (b - 1)) & 1 != 0;
        return;
    }
    let sf = i >> 31 != 0;
    let m = if i >> 30 & 1 != 0 { !c.x[rm(i)] } else { c.x[rm(i)] };
    let ci = c.c as u64;
    let r = c.addc(c.x[rn(i)], m, ci, sf, i >> 29 & 1 != 0);
    c.w(rd(i), r);
}
fn ccmp(c: &mut Cpu, i: u32) {
    if c.cond(i >> 12 & 15) {
        let m = if i >> 11 & 1 != 0 { (i >> 16 & 31) as u64 } else { c.x[rm(i)] };
        let a = c.x[rn(i)];
        if i >> 30 & 1 != 0 { c.addc(a, !m, 1, i >> 31 != 0, true); } else { c.addc(a, m, 0, i >> 31 != 0, true); }
    } else { c.set_nzcv((i & 15) << 28); }
}
fn csel(c: &mut Cpu, i: u32) {
    let r = if c.cond(i >> 12 & 15) { c.x[rn(i)] } else {
        let m = c.x[rm(i)];
        match (i >> 30 & 1, i >> 10 & 3) { (0, 0) => m, (0, _) => m.wrapping_add(1), (_, 0) => !m, _ => m.wrapping_neg() }
    };
    c.wsz(rd(i), r, i >> 31 != 0);
}
fn dp3(c: &mut Cpu, i: u32) {
    let (a, b, d) = (c.x[rn(i)], c.x[rm(i)], c.x[(i >> 10 & 31) as usize]);
    let sub = i >> 15 & 1 != 0;
    let r = match i >> 21 & 7 {
        0 => { let p = a.wrapping_mul(b); return c.wsz(rd(i), if sub { d.wrapping_sub(p) } else { d.wrapping_add(p) }, i >> 31 != 0); }
        1 => { let p = (a as i32 as i64).wrapping_mul(b as i32 as i64) as u64; if sub { d.wrapping_sub(p) } else { d.wrapping_add(p) } }
        5 => { let p = (a as u32 as u64).wrapping_mul(b as u32 as u64); if sub { d.wrapping_sub(p) } else { d.wrapping_add(p) } }
        2 => ((a as i64 as i128 * b as i64 as i128) >> 64) as u64,
        6 => ((a as u128 * b as u128) >> 64) as u64,
        _ => return c.undef(i),
    };
    c.w(rd(i), r);
}
pub fn crc32(mut crc: u32, v: u64, bytes: u32, poly: u32) -> u32 {
    const fn table(poly: u32) -> [u32; 256] { let mut t = [0; 256]; let mut i = 0; while i < 256 { let mut c = i as u32; let mut k = 0; while k < 8 { c = if c & 1 != 0 { c >> 1 ^ poly } else { c >> 1 }; k += 1; } t[i] = c; i += 1; } t }
    static T: [[u32; 256]; 2] = [table(0xedb8_8320), table(0x82f6_3b78)];
    let t = &T[(poly != 0xedb8_8320) as usize];
    for k in 0..bytes { crc = crc >> 8 ^ t[(crc as u8 ^ (v >> (k * 8)) as u8) as usize]; }
    crc
}
fn dp2(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let (a, b) = (c.x[rn(i)], c.x[rm(i)]);
    let op = i >> 10 & 63;
    let r = match op {
        2 => if sf { if b == 0 { 0 } else { a / b } } else if b as u32 == 0 { 0 } else { (a as u32 / b as u32) as u64 },
        3 => if sf { if b == 0 { 0 } else { (a as i64).wrapping_div(b as i64) as u64 } } else if b as u32 == 0 { 0 } else { (a as i32).wrapping_div(b as i32) as u32 as u64 },
        8..=11 => shift(a, op & 3, b as u32 & if sf { 63 } else { 31 }, sf),
        16..=19 => crc32(a as u32, b, 1 << (op & 3), 0xedb8_8320) as u64,
        20..=23 => crc32(a as u32, b, 1 << (op & 3), 0x82f6_3b78) as u64,
        12 => a, // PACGA
        _ => return c.undef(i),
    };
    c.wsz(rd(i), r, sf);
}
fn dp1(c: &mut Cpu, i: u32) {
    let sf = i >> 31 != 0;
    let a = c.x[rn(i)];
    if i >> 16 & 31 == 1 { if rn(i) != 31 && false { c.w(rd(i), a); } return; } // PAC*/AUT*: pointers are never signed
    let r = match (i >> 10 & 63, sf) {
        (0, true) => a.reverse_bits(), (0, false) => (a as u32).reverse_bits() as u64,
        (1, _) => (a & 0x00ff_00ff_00ff_00ff) << 8 | a >> 8 & 0x00ff_00ff_00ff_00ff,
        (2, true) => a.swap_bytes().rotate_left(32), (2, false) => (a as u32).swap_bytes() as u64,
        (3, true) => a.swap_bytes(),
        (4, true) => a.leading_zeros() as u64, (4, false) => (a as u32).leading_zeros() as u64,
        (5, true) => ((a ^ (a as i64 >> 63) as u64).leading_zeros() as u64).wrapping_sub(1), (5, false) => ((a as u32 ^ (a as i32 >> 31) as u32).leading_zeros() as u64).wrapping_sub(1),
        _ => return c.undef(i),
    };
    c.wsz(rd(i), r, sf);
}
// ---- memory ----
fn loadstore(i: u32) -> H {
    let v = i >> 26 & 1 != 0;
    match i >> 28 & 3 {
        0 => if v { simd::ldst_multi } else { exclusive },
        1 => if i >> 24 & 1 != 0 { if v { undef } else { ldapur } } else { literal },
        2 => match (v, i >> 22 & 7) { (false, _) => pair, (true, _) => pair_v },
        _ => if i >> 24 & 1 != 0 { if v { uimm_v } else { match (i >> 30, i >> 22 & 3) { (3, 0) => str_x_u, (3, 1) => ldr_x_u, (2, 0) => str_w_u, (2, 1) => ldr_w_u, (0, 0) => str_b_u, (0, 1) => ldr_b_u, _ => uimm } } } else if i >> 21 & 1 != 0 { regoff } else { imm9 },
    }
}
fn ldr_x_u(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add((i >> 10 & 0xfff) as u64 * 8); let v = c.ld::<u64>(a); c.w(rd(i), v); }
fn str_x_u(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add((i >> 10 & 0xfff) as u64 * 8); c.st(a, c.x[rd(i)]); }
fn ldr_w_u(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add((i >> 10 & 0xfff) as u64 * 4); let v = c.ld::<u32>(a) as u64; c.w(rd(i), v); }
fn str_w_u(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add((i >> 10 & 0xfff) as u64 * 4); c.st(a, c.x[rd(i)] as u32); }
fn ldr_b_u(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add((i >> 10 & 0xfff) as u64); let v = c.ld::<u8>(a) as u64; c.w(rd(i), v); }
fn str_b_u(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add((i >> 10 & 0xfff) as u64); c.st(a, c.x[rd(i)] as u8); }
#[inline(always)]
fn access(c: &mut Cpu, i: u32, a: u64, t: usize) {
    // size and opc give the width, direction and extension
    match (i >> 30, i >> 22 & 3) {
        (0, 0) => c.st(a, c.x[t] as u8), (1, 0) => c.st(a, c.x[t] as u16), (2, 0) => c.st(a, c.x[t] as u32), (3, 0) => c.st(a, c.x[t]),
        (0, 1) => { let v = c.ld::<u8>(a) as u64; c.w(t, v) } (1, 1) => { let v = c.ld::<u16>(a) as u64; c.w(t, v) } (2, 1) => { let v = c.ld::<u32>(a) as u64; c.w(t, v) } (3, 1) => { let v = c.ld::<u64>(a); c.w(t, v) }
        (0, 2) => { let v = c.ld::<i8>(a) as i64 as u64; c.w(t, v) } (1, 2) => { let v = c.ld::<i16>(a) as i64 as u64; c.w(t, v) } (2, 2) => { let v = c.ld::<i32>(a) as i64 as u64; c.w(t, v) }
        (0, 3) => { let v = c.ld::<i8>(a) as i32 as u32 as u64; c.w(t, v) } (1, 3) => { let v = c.ld::<i16>(a) as i32 as u32 as u64; c.w(t, v) }
        (3, 2) => {} // prefetch
        _ => c.undef(i),
    }
}
#[inline(always)]
pub fn access_v(c: &mut Cpu, i: u32, a: u64, t: usize) {
    match (i >> 30, i >> 22 & 3) {
        (0, 0) => c.st(a, c.v[t][0] as u8), (1, 0) => c.st(a, c.v[t][0] as u16), (2, 0) => c.st(a, c.v[t][0] as u32), (3, 0) => c.st(a, c.v[t][0]), (0, 2) => c.st(a, c.v[t]),
        (0, 1) => c.v[t] = [c.ld::<u8>(a) as u64, 0], (1, 1) => c.v[t] = [c.ld::<u16>(a) as u64, 0], (2, 1) => c.v[t] = [c.ld::<u32>(a) as u64, 0], (3, 1) => c.v[t] = [c.ld::<u64>(a), 0], (0, 3) => c.v[t] = c.ld::<[u64; 2]>(a),
        _ => c.undef(i),
    }
}
fn uimm(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add(((i >> 10 & 0xfff) as u64) << (i >> 30)); access(c, i, a, rd(i)); }
fn uimm_v(c: &mut Cpu, i: u32) { let sc = if i >> 23 & 1 != 0 { 4 } else { i >> 30 }; let a = c.rsp(rn(i)).wrapping_add(((i >> 10 & 0xfff) as u64) << sc); access_v(c, i, a, rd(i)); }
fn imm9(c: &mut Cpu, i: u32) {
    let off = sext((i >> 12 & 0x1ff) as u64, 9);
    let n = rn(i);
    let base = c.rsp(n);
    let mode = i >> 10 & 3;
    let a = if mode == 1 { base } else { base.wrapping_add(off) };
    if i >> 26 & 1 != 0 { access_v(c, i, a, rd(i)); } else { access(c, i, a, rd(i)); }
    if mode & 1 != 0 && c.stop.is_none() { c.wsp(n, base.wrapping_add(off)); }
}
fn regoff(c: &mut Cpu, i: u32) {
    let v = i >> 26 & 1 != 0;
    match i >> 10 & 3 {
        2 => {
            let sc = if v && i >> 23 & 1 != 0 { 4 } else { i >> 30 };
            let o = extend(c.x[rm(i)], i >> 13 & 7, if i >> 12 & 1 != 0 { sc } else { 0 });
            let a = c.rsp(rn(i)).wrapping_add(o);
            if v { access_v(c, i, a, rd(i)); } else { access(c, i, a, rd(i)); }
        }
        0 if !v => atomic(c, i),
        1 | 3 if !v && i >> 30 == 3 => { // LDRAA/LDRAB
            let off = sext(((i >> 22 & 1) << 9 | i >> 12 & 0x1ff) as u64, 10) << 3;
            let a = c.rsp(rn(i)).wrapping_add(off);
            let x = c.ld::<u64>(a);
            if i >> 11 & 1 != 0 { c.wsp(rn(i), a); }
            c.w(rd(i), x);
        }
        _ => c.undef(i),
    }
}
fn ldsz(c: &mut Cpu, a: u64, sz: u32) -> u64 { match sz { 0 => c.ld::<u8>(a) as u64, 1 => c.ld::<u16>(a) as u64, 2 => c.ld::<u32>(a) as u64, _ => c.ld::<u64>(a) } }
fn stsz(c: &mut Cpu, a: u64, sz: u32, v: u64) { match sz { 0 => c.st(a, v as u8), 1 => c.st(a, v as u16), 2 => c.st(a, v as u32), _ => c.st(a, v) } }
/// Does only one thread of the program run at a time? Then an exclusive store has to look at nothing but the address, as in translated code.
#[cfg(target_arch = "x86_64")]
fn alone() -> bool { !super::jit::many() }
#[cfg(not(target_arch = "x86_64"))]
fn alone() -> bool { true }
/// `new` for 1 << sz bytes at `a` if there is still `old`, and nobody comes between. What was there
fn swap_if(a: u64, sz: u32, old: u64, new: u64) -> u64 {
    use std::sync::atomic::{Ordering::SeqCst as S, *};
    unsafe { match sz {
        0 => (*(a as usize as *const AtomicU8)).compare_exchange(old as u8, new as u8, S, S).unwrap_or_else(|v| v) as u64,
        1 => (*(a as usize as *const AtomicU16)).compare_exchange(old as u16, new as u16, S, S).unwrap_or_else(|v| v) as u64,
        2 => (*(a as usize as *const AtomicU32)).compare_exchange(old as u32, new as u32, S, S).unwrap_or_else(|v| v) as u64,
        _ => (*(a as usize as *const AtomicU64)).compare_exchange(old, new, S, S).unwrap_or_else(|v| v),
    } }
}
/// The same for two that lie together, of 8 bytes each (sz 3) or 4
fn swap_two(a: u64, sz: u32, old: [u64; 2], new: [u64; 2]) -> [u64; 2] {
    if sz == 2 { let j = |v: [u64; 2]| v[0] as u32 as u64 | v[1] << 32; let v = swap_if(a, 3, j(old), j(new)); return [v as u32 as u64, v >> 32]; }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("cmpxchg16b") {
        use std::sync::atomic::Ordering::SeqCst as S;
        #[target_feature(enable = "cmpxchg16b")]
        unsafe fn go(a: u64, old: u128, new: u128) -> u128 { core::arch::x86_64::cmpxchg16b(a as usize as *mut u128, old, new, S, S) }
        let j = |v: [u64; 2]| v[0] as u128 | (v[1] as u128) << 64;
        if a & 15 == 0 { let v = unsafe { go(a, j(old), j(new)) }; return [v as u64, (v >> 64) as u64]; }
    }
    let p = a as usize as *mut [u64; 2];
    unsafe { let v = p.read_volatile(); if v == old { p.write_volatile(new); } v }
}
fn atomic(c: &mut Cpu, i: u32) {
    let sz = i >> 30;
    let a = c.rsp(rn(i));
    let mut old = ldsz(c, a, sz);
    if c.stop.is_some() { return; }
    let a = c.home(a);
    let s = c.x[rm(i)];
    let b = 8 << sz;
    let m = if b == 64 { u64::MAX } else { (1 << b) - 1 };
    let op = i >> 12 & 7;
    if i >> 15 & 1 != 0 && op == 4 { return c.w(rd(i), old); }
    if i >> 15 & 1 != 0 && op != 0 { return c.undef(i); }
    loop {
        let (so, ss) = (sext(old, b) as i64, sext(s, b) as i64);
        let r = if i >> 15 & 1 != 0 { s } else { match op { 0 => old.wrapping_add(s), 1 => old & !s, 2 => old ^ s, 3 => old | s, 4 => so.max(ss) as u64, 5 => so.min(ss) as u64, 6 => old.max(s & m), _ => old.min(s & m) } };
        let was = swap_if(a, sz, old, r);
        if was == old { break; }
        old = was;
    }
    c.w(rd(i), old);
}
fn exclusive(c: &mut Cpu, i: u32) {
    let sz = i >> 30;
    let (o2, l, o1) = (i >> 23 & 1 != 0, i >> 22 & 1 != 0, i >> 21 & 1 != 0);
    let a = c.rsp(rn(i));
    let (t, t2, s) = (rd(i), (i >> 10 & 31) as usize, rm(i));
    let part = |sz: u32| if sz == 3 { u64::MAX } else { (1 << (8 << sz)) - 1 };
    if o2 {
        // LDAR, STLR
        if !o1 { if l { let v = ldsz(c, a, sz); c.w(t, v); } else { stsz(c, a, sz, c.x[t]); std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst); } return; }
        // CAS
        let mut old = ldsz(c, a, sz);
        if c.stop.is_some() { return; }
        let want = c.x[s] & part(sz);
        if old == want { old = swap_if(c.home(a), sz, want, c.x[t]); }
        return c.w(s, old);
    }
    if o1 {
        // two at a time; without a size that has any (sz 0 and 1) it is CASP
        let (z, w) = if sz & 1 != 0 { (3, 8) } else { (2, 4) };
        // pairs begin with an even register
        if sz < 2 && (s | t) & 1 != 0 { return c.undef(i); }
        if sz >= 2 && !l && c.excl != a { return c.w(s, 1); }
        let v = [ldsz(c, a, z), ldsz(c, a + w, z)];
        if c.stop.is_some() { return; }
        let h = c.home(a);
        let p = part(z);
        if sz >= 2 && l { c.excl = a; c.seen = v; c.w(t, v[0]); c.w(t2, v[1]); }
        else if sz >= 2 { let (old, new) = (if alone() { v } else { c.seen.map(|x| x & p) }, [c.x[t] & p, c.x[t2] & p]); let ok = v == old && swap_two(h, z, old, new) == old; c.excl = 0; c.w(s, !ok as u64); }
        else {
            let want = [c.x[s] & p, c.x[s + 1] & p];
            let v = if v == want { swap_two(h, z, want, [c.x[t] & p, c.x[t + 1] & p]) } else { v };
            c.w(s, v[0]);
            c.w(s + 1, v[1]);
        }
        return;
    }
    if l { let v = ldsz(c, a, sz); if c.stop.is_none() { c.excl = a; c.seen[0] = v; c.w(t, v); } }
    else if c.excl == a {
        let v = ldsz(c, a, sz);
        if c.stop.is_some() { return; }
        let ok = (alone() || v == c.seen[0] & part(sz)) && swap_if(c.home(a), sz, v, c.x[t]) == v;
        c.excl = 0;
        c.w(s, !ok as u64);
    } else { c.w(s, 1); }
}
fn ldapur(c: &mut Cpu, i: u32) { let a = c.rsp(rn(i)).wrapping_add(sext((i >> 12 & 0x1ff) as u64, 9)); access(c, i, a, rd(i)); }
fn literal(c: &mut Cpu, i: u32) {
    let a = (c.pc - 4).wrapping_add(imm19(i));
    let t = rd(i);
    if i >> 26 & 1 != 0 { c.v[t] = match i >> 30 { 0 => [c.ld::<u32>(a) as u64, 0], 1 => [c.ld::<u64>(a), 0], _ => c.ld::<[u64; 2]>(a) }; return; }
    let v = match i >> 30 { 0 => c.ld::<u32>(a) as u64, 1 => c.ld::<u64>(a), 2 => c.ld::<i32>(a) as i64 as u64, _ => return };
    c.w(t, v);
}
fn pair(c: &mut Cpu, i: u32) {
    let opc = i >> 30;
    let sz = if opc == 2 { 3 } else { 2 };
    let off = sext((i >> 15 & 0x7f) as u64, 7) << if opc & 2 != 0 { 3 } else { 2 };
    let n = rn(i);
    let base = c.rsp(n);
    let mode = i >> 23 & 3;
    let a = if mode == 1 { base } else { base.wrapping_add(off) };
    let (t, t2) = (rd(i), (i >> 10 & 31) as usize);
    if i >> 22 & 1 != 0 {
        let (x, y) = if sz == 3 { (c.ld::<u64>(a), c.ld::<u64>(a.wrapping_add(8))) } else if opc == 1 { (c.ld::<i32>(a) as i64 as u64, c.ld::<i32>(a.wrapping_add(4)) as i64 as u64) } else { (c.ld::<u32>(a) as u64, c.ld::<u32>(a.wrapping_add(4)) as u64) };
        if c.stop.is_some() { return; }
        if mode & 1 != 0 { c.wsp(n, base.wrapping_add(off)); }
        c.w(t, x);
        c.w(t2, y);
    } else {
        if sz == 3 { c.st(a, c.x[t]); c.st(a.wrapping_add(8), c.x[t2]); } else { c.st(a, c.x[t] as u32); c.st(a.wrapping_add(4), c.x[t2] as u32); }
        if mode & 1 != 0 && c.stop.is_none() { c.wsp(n, base.wrapping_add(off)); }
    }
}
fn pair_v(c: &mut Cpu, i: u32) {
    let sz = 2 + (i >> 30);
    let off = sext((i >> 15 & 0x7f) as u64, 7) << sz;
    let n = rn(i);
    let base = c.rsp(n);
    let mode = i >> 23 & 3;
    let a = if mode == 1 { base } else { base.wrapping_add(off) };
    let b = a.wrapping_add(1 << sz);
    let (t, t2) = (rd(i), (i >> 10 & 31) as usize);
    if i >> 22 & 1 != 0 { let f = |c: &mut Cpu, a| match sz { 2 => [c.ld::<u32>(a) as u64, 0], 3 => [c.ld::<u64>(a), 0], _ => c.ld::<[u64; 2]>(a) }; c.v[t] = f(c, a); c.v[t2] = f(c, b); }
    else { let f = |c: &mut Cpu, a, t: usize| match sz { 2 => c.st(a, c.v[t][0] as u32), 3 => c.st(a, c.v[t][0]), _ => c.st(a, c.v[t]) }; f(c, a, t); f(c, b, t2); }
    if mode & 1 != 0 && c.stop.is_none() { c.wsp(n, base.wrapping_add(off)); }
}
