//! Translated code against the interpreter: random pieces of programs with random registers, and
//! everything has to be the same afterwards. TRIALS and SEED from outside make it longer or other.
use super::*;
use std::sync::{Mutex, MutexGuard};
#[cfg(unix)]
#[path = "../../../../host/src/unix/code.rs"]
mod code;
#[cfg(windows)]
#[path = "../../../../host/src/win/code.rs"]
mod code;

static ONE: Mutex<()> = Mutex::new(());
/// The translator for one test at a time
fn start(less: bool) -> MutexGuard<'static, ()> {
    let g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    static mut DONE: bool = false;
    unsafe { if !DONE { DONE = true; code::provide(4 << 20, false, 0).unwrap(); #[cfg(unix)] code::catch(11); #[cfg(windows)] code::catch(); } }
    // other tests go on interpreting
    off();
    let j = jit().unwrap();
    j.often = 0;
    j.all = true;
    unsafe { EXACT = true; }
    let v3 = !less && std::arch::is_x86_feature_detected!("avx2");
    j.has = (v3, v3, v3);
    crowd(false);
    never();
    j.s.len = USUAL.min(j.all_of);
    j.flush();
    j.stubs();
    j.slow.clear();
    g
}
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng { Rng(seed | 1) }
    pub fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) }
    fn below(&mut self, n: u64) -> u64 { (self.next() >> 32) * n >> 32 }
    fn pick<T: Copy>(&mut self, l: &[T]) -> T { l[self.below(l.len() as u64) as usize] }
}
fn env(n: &str, d: u64) -> u64 { std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }

/// Whole numbers near the edges as often as any others
fn int(r: &mut Rng) -> u64 { let k = r.next(); match k & 15 { 0 => 0, 1 => u64::MAX, 2 => 1 << (k >> 8 & 63), 3 => (1u64 << (k >> 8 & 63)).wrapping_sub(1), 4 => i32::MIN as i64 as u64, 5 => 0x8000_0000, 6 => i64::MIN as u64, 7 => i64::MAX as u64, 8 => k >> 32 & 255, 9 => !(k >> 32 & 255), 10 => k >> 32, 11 => 0xffff_ffff, _ => r.next() } }
fn single(r: &mut Rng) -> u32 { let k = r.next(); match k & 15 { 0 => 0, 1 => 0x8000_0000, 2 => 0x7f80_0000, 3 => 0xff80_0000, 4 => 0x7fc0_0000 | k as u32 >> 12, 5 => 0xffc0_0000, 6 => 0x7f80_0000 | (k >> 40) as u32 & 0x3f_ffff | 1, 7 => k as u32 >> 9 | (k as u32) << 31, 8 => ((k >> 32) as i32 as f32).to_bits(), 9 => (k >> 40) as i16 as f32 as u32, 10 => ((k >> 40) as i16 as f32 * 0.5).to_bits(), 11 => 1f32.to_bits(), 12 => 0x4f00_0000 | (k >> 20) as u32 & 0x8000_0001, _ => ((r.next() as i32 as f64 / 65536.) as f32).to_bits() } }
fn double(r: &mut Rng) -> u64 { let k = r.next(); match k & 15 { 0 => 0, 1 => 1 << 63, 2 => 0x7ff << 52, 3 => 0xfff << 52, 4 => 0x7ff8 << 48 | k >> 20, 5 => 0xfff8 << 48, 6 => 0x7ff << 52 | k >> 14 | 1, 7 => k >> 12 | k << 63, 8 => ((k >> 8) as i64 as f64).to_bits(), 9 => ((k >> 40) as i16 as f64 * 0.5).to_bits(), 10 => 1f64.to_bits(), 11 => 0x43e0 << 48, 12 => 0x41e0 << 48, 13 => 0xc3e0 << 48, _ => (r.next() as i64 as f64 / 1048576.).to_bits() } }
fn vector(r: &mut Rng) -> [u64; 2] { let mut two = |r: &mut Rng| match r.below(4) { 0 => double(r), 1 => single(r) as u64 | (single(r) as u64) << 32, 2 => int(r), _ => { let k = r.next(); let e = [0u8, 1, 0x7f, 0x80, 0xff, 0xfe]; let mut b = [0u8; 8]; for (j, b) in b.iter_mut().enumerate() { *b = if k >> j & 1 != 0 { e[(k >> (8 + j * 4)) as usize % 6] } else { r.next() as u8 }; } u64::from_le_bytes(b) } }; let a = two(r); [a, if r.below(4) == 0 { 0 } else { two(r) }] }

/// Kinds of instructions: the bits that are fixed, and those that may be anything
pub const KINDS: &[(&str, u32, u32)] = &[
    ("adr", 0x1000_0000, 0xe0ff_ffff), ("addsub imm", 0x1100_0000, 0xe07f_ffff), ("logic imm", 0x1200_0000, 0xe07f_ffff), ("mov wide", 0x1280_0000, 0xe07f_ffff), ("bitfield", 0x1300_0000, 0xe07f_ffff), ("extr", 0x1380_0000, 0x805f_ffff),
    ("logic reg", 0x0a00_0000, 0xe0ff_ffff), ("addsub reg", 0x0b00_0000, 0xe0df_ffff), ("addsub ext", 0x0b20_0000, 0xe01f_ffff), ("adc", 0x1a00_0000, 0xe01f_03ff), ("ccmp", 0x3a40_0000, 0xc01f_fbef), ("csel", 0x1a80_0000, 0xc01f_f7ff), ("mul", 0x1b00_0000, 0x80ff_ffff), ("div and shifts", 0x1ac0_0000, 0x801f_3fff), ("one operand", 0x5ac0_0000, 0x8000_1fff),
    ("fp two", 0x1e20_0800, 0x005f_f3ff), ("fp one", 0x1e20_4000, 0x0047_83ff), ("fp one", 0x1e20_4000, 0x0047_83ff), ("fcmp", 0x1e20_2000, 0x005f_03f8), ("fcsel", 0x1e20_0c00, 0x005f_f3ff), ("fccmp", 0x1e20_0400, 0x005f_f3ff), ("fmov imm", 0x1e20_1000, 0x005f_e01f), ("fmadd", 0x1f00_0000, 0x007f_ffff), ("fp int", 0x1e20_0000, 0x805f_03ff), ("fp fixed", 0x1e00_0000, 0x805b_ffff),
    ("vector three", 0x0e20_0400, 0x60df_fbff), ("vector three", 0x0e20_0400, 0x60df_fbff), ("vector long", 0x0e20_0000, 0x60df_f3ff), ("vector misc", 0x0e20_0800, 0x60c1_f3ff), ("vector misc", 0x0e20_0800, 0x60c1_f3ff), ("vector across", 0x0e30_0800, 0x60c1_f3ff), ("vector copy", 0x0e00_0400, 0x601f_7bff), ("permute", 0x0e00_0800, 0x40df_73ff), ("ext", 0x2e00_0000, 0x401f_7bff), ("tbl", 0x0e00_0000, 0x401f_73ff), ("vector imm", 0x0f00_0400, 0x6007_fbff), ("vector shift", 0x0f00_0400, 0x607f_fbff), ("vector shift", 0x0f00_0400, 0x607f_fbff), ("vector element", 0x0f00_0000, 0x60ff_fbff),
    ("scalar three", 0x5e20_0400, 0x20df_fbff), ("scalar misc", 0x5e20_0800, 0x20c1_f3ff), ("scalar pair", 0x5e30_0800, 0x20c1_f3ff), ("scalar copy", 0x5e00_0400, 0x001f_03ff), ("scalar shift", 0x5f00_0400, 0x207f_fbff), ("scalar element", 0x5f00_0000, 0x20ff_fbff), ("aes", 0x4e28_4800, 0x0000_33ff), ("sha", 0x5e00_0000, 0x001f_73ff),
    ("load uimm", 0x3900_0000, 0xc4c0_1fff), ("load imm9", 0x3800_0000, 0xc4df_ffff), ("load reg", 0x3820_0800, 0xc4df_f3ff), ("load reg", 0x3820_4800, 0xc4df_b3ff), ("pair", 0x2800_0000, 0xc5c7_ffff), ("exclusive", 0x0800_0000, 0xc0df_ffff), ("atomic", 0x3820_0000, 0xc0df_f3ff), ("structs", 0x0c00_0000, 0x40df_ffff), ("lane structs", 0x0d00_0000, 0x40ff_ffff), ("literal", 0x1800_0000, 0xc400_001f),
    ("tpidr", 0xd51b_d040, 0x0020_001f), ("nzcv", 0xd51b_4200, 0x0020_001f), ("barrier", 0xd503_309f, 0x0000_0f60), ("zva", 0xd50b_7420, 0x0000_001f),
];
/// Registers that hold addresses (and the index), and the counter of loops: only memory instructions may change them.
const KEEP: u32 = 0xff80_0000 & !(3 << 29);
const BASES: [u32; 4] = [26, 27, 28, 31];
/// Does the interpreter know this instruction?
fn known(i: u32, at: u64, literal: bool) -> bool {
    thread_local! { static M: Vec<u64> = vec![0; 2048]; }
    M.with(|m| { let mut c = Cpu::default(); let a = m.as_ptr() as u64 + 8192; for b in 26..29 { c.x[b] = a; } c.sp = a; c.pc = at + 4; if literal { return true; } table()[(i >> 21) as usize](&mut c, i); c.stop.is_none() })
}
/// A random instruction that the interpreter knows
pub fn instruction(r: &mut Rng, k: usize, at: u64) -> u32 {
    loop {
        let (name, fix, free) = KINDS[k];
        let mut i = fix | r.next() as u32 & free;
        let mem = matches!(name, "load uimm" | "load imm9" | "load reg" | "pair" | "exclusive" | "atomic" | "structs" | "lane structs" | "zva");
        if mem {
            let b = r.pick(&BASES);
            if name == "zva" { i = i & !31 | r.pick(&[26, 27, 28]); } else { i = i & !(31 << 5) | b << 5; }
            if name == "load reg" || matches!(name, "structs" | "lane structs") { i = i & !(31 << 16) | if name == "load reg" || i >> 23 & 1 != 0 { r.pick(&[25, 31]) << 16 } else { 0 }; }
            // what is unpredictable is not tested
            let (t, n, m, t2) = (i & 31, i >> 5 & 31, i >> 16 & 31, i >> 10 & 31);
            if i >> 26 & 1 == 0 && (t == n || name == "pair" && (t2 == n || t == t2)) && n != 31 { continue; }
            if name == "exclusive" && (m == t || m == n || i >> 21 & 1 != 0 && (i >> 31 == 0 || t2 == m || t == t2)) { continue; }
            if i >> 26 & 1 != 0 && name == "pair" && t == t2 { continue; }
        }
        let f = info::info(i, at);
        if f.k != info::K::Op { continue; }
        if f.w & KEEP & !(if mem { 1 << (i >> 5 & 31) } else { 0 }) != 0 { continue; }
        // does the interpreter know it? Registers with addresses that hold for this question
        if known(i, at, name == "literal") { return i; }
    }
}
const HALF: usize = 1 << 14;
pub struct Lab { pub code: Vec<u32>, pub mem: Vec<u8>, pub base: u64, pub at: u64 }
impl Lab {
    pub fn new() -> Lab { let code = vec![0u32; 4096]; let at = (code.as_ptr() as u64 + 4095) & !4095; let mem = vec![0u8; HALF * 2 + 64]; let base = (mem.as_ptr() as u64 + 63 & !63) + HALF as u64; Lab { code, mem, base, at } }
    fn put(&mut self, w: &[u32]) { for (k, w) in w.iter().enumerate() { unsafe { *((self.at + k as u64 * 4) as *mut u32) = *w; } } }
}
pub fn state(r: &mut Rng, l: &Lab) -> Cpu {
    let mut c = Cpu::default();
    for k in 0..31 { c.x[k] = int(r); }
    for k in 0..32 { c.v[k] = vector(r); }
    c.x[23] = 1 + r.below(4);
    c.x[24] = 0;
    c.x[25] = r.below(64);
    for k in [26, 27, 28] { c.x[k] = l.base + r.below(256); }
    c.sp = l.base + r.below(16) * 16;
    c.set_nzcv((r.next() as u32) << 28);
    c.tpidr = r.next();
    c.excl = if r.below(2) == 0 { c.x[26] } else { 0 };
    // half of the time there is still what was read
    c.seen = if r.below(2) == 0 { unsafe { (c.x[26] as usize as *const [u64; 2]).read_unaligned() } } else { [r.next(), r.next()] };
    c.pc = l.at;
    c
}
fn words(w: &[u32]) -> String { w.iter().map(|w| format!("{w:08x}")).collect::<Vec<_>>().join(" ") }
/// Everything that differs
fn differ(a: &Cpu, b: &Cpu) -> String {
    let mut o = String::new();
    for k in 0..32 { if a.x[k] != b.x[k] { o.push_str(&format!("x{k}: {:x}, not {:x}\n", b.x[k], a.x[k])); } }
    for k in 0..32 { if a.v[k] != b.v[k] { o.push_str(&format!("v{k}: {:016x}_{:016x}, not {:016x}_{:016x}\n", b.v[k][1], b.v[k][0], a.v[k][1], a.v[k][0])); } }
    for (n, x, y) in [("sp", a.sp, b.sp), ("pc", a.pc, b.pc), ("nzcv", a.nzcv() as u64, b.nzcv() as u64), ("tpidr", a.tpidr, b.tpidr), ("excl", a.excl, b.excl), ("fpcr", a.fpcr as u64, b.fpcr as u64), ("fpsr", a.fpsr as u64, b.fpsr as u64)] { if x != y { o.push_str(&format!("{n}: {y:x}, not {x:x}\n")); } }
    o
}
/// Run code from the same state both ways. `slices`: with how many instructions at a time
fn compare(l: &mut Lab, c: &Cpu, w: &[u32], slices: u32) -> Result<(), String> {
    l.put(w);
    let m0 = l.mem.clone();
    let mut a = c.clone();
    let sa = loop { match a.interpret(100_000) { (Stop::Budget, _) => return Err("does not end".into()), (s, _) => break s } };
    let m1 = std::mem::replace(&mut l.mem, vec![]);
    l.mem = m1;
    let after = l.mem.clone();
    l.mem.copy_from_slice(&m0);
    let j = jit().unwrap();
    j.forget(l.at, l.at + 16384);
    // all programs are at the same address: what raised the alarm there again and again says nothing about this one
    (j.odd, j.calm, j.more) = (HashMap::new(), None, false);
    j.greedy = c.tpidr & 1 != 0;
    let mut b = c.clone();
    let mut n = 0;
    let sb = loop { match run(&mut b, slices) { (Stop::Budget, _) => { n += 1; if n > 1_000_000 { return Err("translation does not end".into()); } } (s, _) => break s } };
    let mut d = differ(&a, &b);
    if sa != sb { d.push_str(&format!("stops with {sb:?}, not {sa:?}\n")); }
    if l.mem != after { let k = l.mem.iter().zip(&after).position(|(x, y)| x != y).unwrap(); d.push_str(&format!("memory at {:x} (base {:x}): {:02x}, not {:02x}\n", l.mem.as_ptr() as u64 + k as u64, l.base, l.mem[k], after[k])); }
    l.mem.copy_from_slice(&after);
    if d.is_empty() { Ok(()) } else { Err(d) }
}
const HLT: u32 = 0xd440_0000;
fn check(l: &mut Lab, c: &Cpu, w: &[u32], slices: u32, what: &str) {
    let mem = l.mem.clone();
    if let Err(e) = compare(l, c, w, slices) {
        // which of the instructions is it? Leave out one after the other
        let mut w = w.to_vec();
        let mut e = e;
        let nop = 0xd503_201fu32;
        for k in 0..w.len() - 1 { let old = std::mem::replace(&mut w[k], nop); if old == nop { continue; } l.mem.copy_from_slice(&mem); match compare(l, c, &w, slices) { Err(x) if x != "does not end" => e = x, _ => w[k] = old } }
        let left: Vec<u32> = w.iter().copied().filter(|w| *w != nop).collect();
        let mut r = String::new();
        for i in left.iter().take(6) { let (d, n, m, a) = (i & 31, i >> 5 & 31, i >> 16 & 31, i >> 10 & 31); r.push_str(&format!("  {i:08x}: x{d} {:x} x{n} {:x} x{m} {:x}; v{d} {:x?} v{n} {:x?} v{m} {:x?} v{a} {:x?}\n", c.x[d as usize], c.x[n as usize], c.x[m as usize], c.v[d as usize], c.v[n as usize], c.v[m as usize], c.v[a as usize])); }
        panic!("{what}: {}\n{r}flags before {:x}, fpcr {:x}\n{e}", words(&left), c.nzcv() >> 28, c.fpcr);
    }
}

/// Every kind of instruction by itself
fn singles(less: bool, fpcr: bool) { singles_(less, fpcr, false) }
fn singles_(less: bool, fpcr: bool, many: bool) {
    let _g = start(less);
    crowd(many);
    let mut r = Rng(env("SEED", 0x9e37_79b9_7f4a_7c15) | 1);
    let mut l = Lab::new();
    let trials = env("TRIALS", 1_000) as usize;
    let only = std::env::var("ONLY").unwrap_or_default();
    for (k, x) in KINDS.iter().enumerate() {
        if !only.is_empty() && x.0 != only { continue; }
        for _ in 0..trials {
            let i = instruction(&mut r, k, l.at);
            for _ in 0..2 {
                let mut c = state(&mut r, &l);
                if fpcr { c.fpcr = (r.next() as u32) & 0x03c0_0000; }
                check(&mut l, &c, &[i, HLT], 1000, x.0);
            }
        }
    }
    // SLOW=1: what has no translation
    if std::env::var("SLOW").is_ok() { let mut v: Vec<u32> = jit().unwrap().slow.keys().copied().collect(); v.sort(); for i in v { println!("slow {i:08x}"); } }
}
#[test]
fn one_by_one() { singles(false, false); }
/// The same when several threads of the program may run at the same time
#[test]
fn one_by_one_in_a_crowd() { singles_(false, false, true); }
#[test]
fn one_by_one_old_processor() { singles(true, false); }
#[test]
fn one_by_one_other_numbers() { singles(false, true); }

/// What is translated only when it has been reached often enough, as it is for apps
fn slowly(often: u32) { let j = jit().unwrap(); (j.all, j.often) = (false, often); ALL.enough.store(j.enough(), Relaxed); }
/// Pieces of programs with branches and loops, in slices of any size. `late`: the interpreter goes from block to block until one has been there often enough
fn pieces(less: bool, late: bool) {
    let _g = start(less);
    let mut r = Rng(env("SEED", 0x1234_5678_9abc_def1) | 1);
    let mut l = Lab::new();
    for _ in 0..env("TRIALS", 1_000) * 20 {
        if late { slowly(1 + r.below(40) as u32); }
        let n = 1 + r.below(20) as usize;
        let around = r.below(2) == 0;
        let few = [r.below(KINDS.len() as u64) as usize, r.below(KINDS.len() as u64) as usize, r.below(KINDS.len() as u64) as usize];
        let mut w: Vec<u32> = vec![];
        for k in 0..n {
            let at = l.at + k as u64 * 4;
            if r.below(5) == 0 {
                // forward, over a few instructions
                let d = 1 + r.below((n - k) as u64) as u32;
                let t = r.below(23) as u32;
                w.push(match r.below(5) { 0 | 1 => 0x5400_0000 | d << 5 | r.below(16) as u32, 2 => 0x3400_0000 | (r.next() as u32 & 0x8100_0000) | d << 5 | t, 3 => 0x3600_0000 | (r.next() as u32 & 0x81f8_0000) | d << 5 | t, _ => 0x1400_0000 | d });
            } else { let k = if r.below(3) == 0 { r.below(KINDS.len() as u64) as usize } else { r.pick(&few) }; w.push(loop { let i = instruction(&mut r, k, at); if KINDS[k].0 != "literal" { break i; } if r.below(2) == 0 { break 0xd503_201f; } }); }
        }
        // x23 times
        if around { w.push(0xd100_06f7 | 1 << 29); let d = w.len() as i32; w.push(0x5400_0001 | (-d as u32 & 0x7ffff) << 5); }
        w.push(HLT);
        let c = state(&mut r, &l);
        let s = if r.below(2) == 0 { 1 + r.below(30) as u32 } else { 10_000 };
        check(&mut l, &c, &w, s, "piece");
    }
}
#[test]
fn programs() { pieces(false, false); }
#[test]
fn programs_old_processor() { pieces(true, false); }
#[test]
fn programs_that_warm_up() { pieces(false, true); }
/// Vectors in few registers, so that one instruction often goes on with what another one has made: products and sums of them, both halves of what is
/// made narrower, one lane against all. The translator does some of these together, or keeps what it may need again.
fn few(less: bool) {
    let _g = start(less);
    let mut r = Rng(env("SEED", 0x0f1e_2d3c_4b5a_6978) | 1);
    let mut l = Lab::new();
    let all: Vec<usize> = KINDS.iter().enumerate().filter(|k| matches!(k.1.0, "vector three" | "vector long" | "vector misc" | "vector copy" | "permute" | "tbl" | "vector shift" | "vector element" | "structs" | "one operand" | "logic reg" | "vector imm" | "vector across" | "ext")).map(|k| k.0).collect();
    for _ in 0..env("TRIALS", 1_000) * 20 {
        let regs = 2 + r.below(20);
        let mut w: Vec<u32> = vec![];
        for _ in 0..2 + r.below(24) {
            let at = l.at + w.len() as u64 * 4;
            let last = w.last().copied().unwrap_or(0);
            let k = r.pick(&all);
            let mut i = match r.below(10) {
                // smull, smlal, smlsl and those without a sign, of lanes and with one lane
                0..=2 => r.pick(&[0x0e60_c000u32, 0x0e60_8000, 0x0e60_a000, 0x0f40_a000, 0x0f40_2000, 0x0f40_6000]) | r.next() as u32 & 0x603f_0800 & if r.below(2) == 0 { !0 } else { 0x1fff_ffff },
                // xtn, sqxtun, sqxtn, uqxtn, shrn, rshrn, sqshrn, sqrshrn, sqshrun, sqrshrun, uqshrn, uqrshrn
                3 => r.pick(&[0x0e21_2800u32, 0x2e21_2800, 0x0e21_4800, 0x2e21_4800]) | (r.next() as u32 & 1) << 22,
                4 => r.pick(&[0x0f00_8400u32, 0x0f00_8c00, 0x0f00_9400, 0x0f00_9c00, 0x2f00_8400, 0x2f00_8c00, 0x2f00_9400, 0x2f00_9c00]) | (8 + r.below(24) as u32) << 16,
                // the same again for the upper half
                5 | 6 if last >> 31 == 0 && last >> 25 & 7 == 7 => last | 1 << 30,
                // clz after rbit, into the same register or another one
                7 if last & 0x7fff_fc00 == 0x5ac0_0000 => last & 0x8000_0000 | if r.below(2) == 0 { last & 31 } else { r.below(23) as u32 } | (last & 31) << 5 | 0x5ac0_1000,
                _ => instruction(&mut r, k, at),
            };
            // the fields of the registers, but not those of addresses and constants
            if i >> 25 & 7 == 7 {
                i = i & !0x3ff | r.below(regs) as u32 | (r.below(regs) as u32) << 5;
                if i >> 24 & 15 == 14 && i >> 21 & 1 != 0 && i >> 10 & 3 != 2 || i >> 24 & 15 == 15 && i >> 10 & 1 == 0 { i = i & !(15 << 16) | (r.below(regs) as u32 & 15) << 16; }
            }
            let f = info::info(i, at);
            if f.k == info::K::Op && (f.w & KEEP == 0 || i >> 25 & 7 == 6) && known(i, at, false) { w.push(i); }
        }
        // what the interpreter does not know ends it
        w.push(HLT);
        let c = state(&mut r, &l);
        check(&mut l, &c, &w, 10_000, "few");
    }
}
/// Where the lowest bit is, in another register than the one that rbit makes and that gets something new later: into the next block, out of the unit,
/// and past an instruction that the interpreter does
#[test]
fn lowest_bit_elsewhere() {
    let _g = start(false);
    let mut r = Rng(0x51_7e57 | 1);
    let mut l = Lab::new();
    let mrs = 0xd53b_d040 | 11; // mrs x11, tpidr_el0
    for k in 0..400 {
        // rbit x9, x1; clz x10, x9; (mrs x11); movz x9, 5; add x12, x10, x9; the same around, x23 times
        let mut w = vec![0xdac0_0029u32, 0xdac0_112a];
        if k & 1 != 0 { w.push(mrs); }
        w.extend([0xd280_00a9, 0x8b09_014c]);
        if k & 2 != 0 { w.push(0xf100_06f7); let d = w.len() as i32 - 1; w.push(0x5400_0001 | (-d as u32 - 1 & 0x7ffff) << 5); }
        w.push(HLT);
        let c = state(&mut r, &l);
        check(&mut l, &c, &w, if k & 4 != 0 { 1 + r.below(12) as u32 } else { 10_000 }, "lowest bit");
    }
}
#[test]
fn few_registers() { few(false); }
#[test]
fn few_registers_old_processor() { few(true); }
/// The table of goals: everything is found again, however often it grows and whatever goes, also what is too far away for it
#[test]
fn goals() {
    let mut r = Rng::new(77);
    let (mut t, mut old, mut want) = (Tab::new(), vec![], std::collections::BTreeMap::new());
    assert_eq!(t.find(4096), None);
    for k in 0..20_000u32 {
        let pc = if r.below(100) == 0 { r.below(1 << 45) << 2 } else { 0x7f00_0000_0000 + (r.below(1 << 24) << 2) };
        t.enter(pc, FIXED as u32 + k, &mut old);
        want.insert(pc, FIXED as u32 + k);
        if k % 4999 == 0 { t.retain(|h| h % 3 != 0); want.retain(|_, h| *h % 3 != 0); }
    }
    assert!(!old.is_empty() && !t.more.is_empty());
    for (pc, h) in &want { assert_eq!(t.find(*pc), Some(*h)); }
    for _ in 0..20_000 { let pc = 0x7f00_0000_0000 + (r.below(1 << 24) << 2); assert_eq!(t.find(pc), want.get(&pc).copied()); }
}
/// What one hand has counted goes to the first one, and is added to what that has counted itself.
#[test]
fn counts_that_move() {
    let _g = start(false);
    let j = jit().unwrap();
    crowd(true);
    { let _l = lock(); for k in 0..2 { j.equip(k, false); } }
    let (a, b, m) = (OWN[0].counts.load(Relaxed), OWN[1].counts.load(Relaxed), j.slots - 1);
    let key = |k: u64| count_key(0x7f00_1234_0000 + k * 4, k % 7 == 0);
    unsafe {
        for k in 0..300 {
            for (t, n) in [(a, k % 5), (b, k % 11 + 4)] { for i in 0..n { match count_again(t, m, key(k)) { Some(x) => assert_eq!(x as u64, i), None => { assert_eq!(i, 0); count_first(t, m, key(k)); } } } }
        }
        crowd(false);
        assert!(OWN[1].counts.load(Relaxed).is_null());
        let bad = (0..300).filter(|k| count_of(a, m, key(*k)) as u64 != k % 5 + k % 11 + 4).count();
        // two of them may want the same place
        assert!(bad < 12, "{bad}");
    }
}

/// Memory that is not there, and jumps to nowhere: the same fault at the same instruction with the same registers
/// The end of a page behind which there is one that belongs to nobody
fn edge() -> u64 {
    #[cfg(unix)]
    extern "C" { fn mmap(a: usize, n: usize, p: i32, f: i32, fd: i32, o: i64) -> usize; fn mprotect(a: usize, n: usize, p: i32) -> i32; }
    #[cfg(windows)]
    extern "system" { fn VirtualAlloc(a: usize, n: usize, t: u32, p: u32) -> usize; }
    #[cfg(unix)]
    return unsafe { let p = mmap(0, 8192, 3, 0x22, -1, 0); mprotect(p + 4096, 4096, 0); p as u64 + 4096 };
    #[cfg(windows)]
    return unsafe { let p = VirtualAlloc(0, 65536, 0x2000, 4); VirtualAlloc(p, 4096, 0x1000, 4); p as u64 + 4096 };
}
#[test]
fn faults() {
    let _g = start(false);
    let mut r = Rng(env("SEED", 0x0dd_ba11) | 1);
    let mut l = Lab::new();
    let edge = edge();
    let kinds: Vec<usize> = KINDS.iter().enumerate().filter(|k| matches!(k.1.0, "load uimm" | "load imm9" | "load reg" | "pair" | "exclusive" | "atomic" | "structs" | "lane structs" | "zva")).map(|k| k.0).collect();
    let plain: Vec<usize> = KINDS.iter().enumerate().filter(|k| matches!(k.1.0, "addsub imm" | "addsub reg" | "logic reg" | "csel" | "fp two" | "vector three" | "mul" | "bitfield")).map(|k| k.0).collect();
    let (mut fell, mut went) = (0, 0);
    for _ in 0..env("TRIALS", 1_000) * 10 {
        let mut w: Vec<u32> = (0..r.below(6)).map(|k| { let p = r.pick(&plain); instruction(&mut r, p, l.at + k * 4) }).collect();
        let mut c = state(&mut r, &l);
        let m0 = l.mem.clone();
        let bad = match r.below(8) { 0 => r.below(4096), 1 => edge + r.below(4096), 2 => edge - r.below(20), 3 => 0x7fff_ffff_f000 + r.below(4096), 4 => (r.next() | 1) << 56 | l.base, 5 => u64::MAX - r.below(100), 6 => r.next(), _ => 0x0080_0000_0000_0000 | r.next() >> 9 };
        let mut skip = (0u32, 0u32);
        if r.below(6) == 0 {
            // to an address without code
            c.x[22] = bad;
            for w in w.iter_mut() { if *w & 31 == 22 { *w = 0xd503_201f; } }
            w.push(r.pick(&[0xd61f_0000u32, 0xd63f_0000, 0xd65f_0000]) | 22 << 5);
            if bad & 0x00ff_ffff_ffff_ffff == l.base { continue; }
        } else {
            let k = r.pick(&kinds);
            let i = instruction(&mut r, k, l.at + w.len() as u64 * 4);
            let n = if KINDS[k].0 == "zva" { i & 31 } else { i >> 5 & 31 } as usize;
            c.wsp(n, bad);
            let f = info::info(i, 0);
            // what a load has brought before it fell is anybody's guess
            skip = (f.w & !(1 << n), f.vw);
            w.push(i);
        }
        w.push(HLT);
        l.put(&w);
        let page = unsafe { std::slice::from_raw_parts_mut((edge - 4096) as *mut u8, 4096) };
        page.fill(0x5a);
        let mut a = c.clone();
        let sa = a.interpret(1000).0;
        l.mem.copy_from_slice(&m0);
        page.fill(0x5a);
        jit().unwrap().forget(l.at, l.at + 16384);
        let mut b = c.clone();
        let sb = run(&mut b, 1000).0;
        l.mem.copy_from_slice(&m0);
        if matches!(sa, Stop::Fault(_)) { fell += 1; for k in 0..31 { if skip.0 >> k & 1 != 0 { b.x[k] = a.x[k]; } } for k in 0..32 { if skip.1 >> k & 1 != 0 { b.v[k] = a.v[k]; } } } else { went += 1; }
        // flags that nobody asks for afterwards are not kept for the report
        if matches!(sa, Stop::Fault(_)) { b.set_nzcv(a.nzcv()); }
        let d = differ(&a, &b);
        assert!(sa == sb && d.is_empty(), "{} with {bad:x}: {sb:x?}, not {sa:x?}\n{d}", words(&w));
    }
    assert!(env("TRIALS", 1_000) < 1_000 || fell > 1000 && went > 500, "{fell} faults, {went} without");
}
/// Code that changes: after IC IVAU the new one runs, and direct jumps from elsewhere find it.
#[test]
fn changes() {
    let _g = start(false);
    let mut l = Lab::new();
    // f: movz x0, #k; ret at +0x100; the main program calls it, writes a new one, calls it again
    let f = |k: u32| [0xd280_0000 | k << 5, 0xd65f_03c0];
    for round in 0..200u32 {
        let main = [0xaa1e_03fcu32, 0x9400_003f, 0xaa00_03e1, 0xb900_0062, 0xd50b_7523, 0x9400_003b, 0xaa1c_03fe, HLT];
        l.put(&main);
        unsafe { let p = (l.at + 0x100) as *mut u32; *p = f(round)[0]; *p.add(1) = f(round)[1]; }
        jit().unwrap().forget(l.at + 0x100, l.at + 0x108);
        let mut c = Cpu::default();
        c.sp = l.base;
        c.pc = l.at;
        c.x[2] = f(round + 1000)[0] as u64;
        c.x[3] = l.at + 0x100;
        assert_eq!(run(&mut c, 10_000).0, Stop::Hle(0));
        assert_eq!((c.x[1], c.x[0]), (round as u64, round as u64 + 1000));
    }
    assert!(jit().unwrap().stats.gone >= 200);
}

/// Threads that do the same things to the same memory at the same time, each in its own thread of this computer, half of them interpreted: nothing gets lost.
#[test]
fn a_crowd() {
    let _g = start(false);
    crowd(true);
    // x0: counters, x1: how often, x2: one
    let ldxr = [0xc85f_7c03u32, 0x9100_0463, 0xc804_7c03, 0x35ff_ffa4, 0xf100_0421, 0x54ff_ff61, HLT]; // ldxr x3; add; stxr w4; cbnz; subs; b.ne
    let small = [0x085f_7c03u32, 0x1100_0463, 0x0804_fc03, 0x35ff_ffa4, 0xf100_0421, 0x54ff_ff61, HLT]; // ldxrb w3; add; stlxrb w4; ...
    let lse = [0xf822_0004u32, 0xf100_0421, 0x54ff_ffc1, HLT]; // ldadd x2, x4, [x0]
    let cas = [0xf940_0003u32, 0x9100_0465, 0xaa03_03e6, 0xc8e3_fc05, 0xeb06_007f, 0x54ff_ff61, 0xf100_0421, 0x54ff_ff21, HLT]; // ldr x3; add x5; mov x6, x3; casal x3, x5; cmp x3, x6; b.ne; ...
    let pair = [0xc87f_1003u32, 0x9100_0463, 0x9100_0484, 0xc825_1003, 0x35ff_ff85, 0xf100_0421, 0x54ff_ff41, HLT]; // ldxp x3, x4; add; add; stxp w5; cbnz; ...
    // a lock at x0 (ldaxr, stxr, stlr) and behind it what it guards
    let lock = [0x885f_fc03u32, 0x35ff_ffe3, 0x8804_7c02, 0x35ff_ffa4, 0xf940_0405, 0x9100_04a5, 0xf900_0405, 0x889f_fc1f, 0xf100_0421, 0x54ff_fee1, HLT];
    const EACH: u64 = 40_000;
    let mut l = Lab::new();
    for (name, w, at, per) in [("ldxr", &ldxr[..], 0, 1u64), ("ldxrb", &small[..], 0, 1), ("ldadd", &lse[..], 0, 1), ("cas", &cas[..], 0, 1), ("ldxp", &pair[..], 1, 1), ("lock", &lock[..], 1, 1)] {
        l.put(w);
        let j = jit().unwrap();
        j.forget(l.at, l.at + 16384);
        let p = (l.base + 15) & !15;
        unsafe { (p as usize as *mut [u64; 2]).write_volatile([0, 0]); }
        let pc = l.at;
        std::thread::scope(|s| for k in 0..4usize {
            s.spawn(move || {
                i_am(k);
                let mut c = Cpu::default();
                c.x[0] = p; c.x[1] = EACH; c.x[2] = 1; c.pc = pc;
                // slices of different length, so that they come out at different places
                loop { let (s, _) = if k == 3 { c.interpret(777) } else { run(&mut c, 1000 + 300 * k as u32) }; match s { Stop::Budget => {} s => { assert_eq!(s, Stop::Hle(0), "{name}"); break } } }
            });
        });
        let v = unsafe { (p as usize as *const [u64; 2]).read_volatile() }[at];
        let want = 4 * EACH * per;
        assert_eq!(if name == "ldxrb" { v & 255 } else { v }, if name == "ldxrb" { want & 255 } else { want }, "{name}");
    }
    // Peterson's lock for two needs a fence and nothing else: x2 is me, x3 the other one
    let peter = [0x5280_0024u32, 0xb822_5804, 0xb900_0803, 0xd503_3bbf, 0xb863_5805, 0x3400_0085, 0xb940_0805, 0x6b03_00bf, 0x54ff_ff80, 0xb940_0c05, 0x1100_04a5, 0xb900_0c05, 0xd503_3bbf, 0xb822_581f, 0xf100_0421, 0x54ff_fe21, HLT];
    l.put(&peter);
    invalidate(l.at, 16384);
    let (p, pc) = ((l.base + 15) & !15, l.at);
    unsafe { (p as usize as *mut [u64; 2]).write_volatile([0, 0]); }
    std::thread::scope(|s| for k in 0..2usize { s.spawn(move || {
        i_am(k);
        let mut c = Cpu::default();
        (c.x[0], c.x[1], c.x[2], c.x[3], c.pc) = (p, 200_000, k as u64, 1 - k as u64, pc);
        loop { match run(&mut c, 5000).0 { Stop::Budget => {} s => { assert_eq!(s, Stop::Hle(0)); break } } }
    }); });
    assert_eq!(unsafe { ((p + 12) as usize as *const u32).read_volatile() }, 400_000);
    crowd(false);
}
/// Code that was made while one thread ran is right for several as soon as they come, and for one again when they go; and they may come and go often.
#[test]
fn a_crowd_that_comes_and_goes() {
    let _g = start(false);
    let mut l = Lab::new();
    // a lock at x0 (ldaxr, stxr, stlr) and behind it what it guards: x1 times
    l.put(&[0x885f_fc03u32, 0x35ff_ffe3, 0x8804_7c02, 0x35ff_ffa4, 0xf940_0405, 0x9100_04a5, 0xf900_0405, 0x889f_fc1f, 0xf100_0421, 0x54ff_fee1, HLT]);
    let (p, pc) = ((l.base + 15) & !15, l.at);
    unsafe { (p as usize as *mut [u64; 2]).write_volatile([0, 0]); }
    let go = move |k: usize, n: u64| {
        i_am(k);
        let mut c = Cpu::default();
        (c.x[0], c.x[1], c.x[2], c.pc) = (p, n, 1, pc);
        loop { match run(&mut c, 1000 + 300 * k as u32).0 { Stop::Budget => {} s => { assert_eq!(s, Stop::Hle(0)); break } } }
    };
    let mut want = 0;
    for round in 0..6u64 {
        go(0, 500);
        crowd(true);
        std::thread::scope(|s| for k in 0..4usize { s.spawn(move || go(k, 20_000)); });
        crowd(false);
        go(0, 500);
        want += 81_000;
        assert_eq!(unsafe { ((p + 8) as usize as *const u64).read_volatile() }, want, "round {round}");
        // the first time something had to go
        if round == 0 { assert!(jit().unwrap().stats.gone > 0); }
    }
    let gone = jit().unwrap().stats.gone;
    crowd(true);
    crowd(false);
    assert_eq!(jit().unwrap().stats.gone, gone);
}
/// Somebody throws code away while others run it.
#[test]
fn a_crowd_and_changes() {
    let _g = start(false);
    crowd(true);
    let mut l = Lab::new();
    // adds up to x1 in a loop with a call to the other end of the page and back
    let w = [0x9100_0463u32, 0xaa1e_03e5, 0x9400_00fe, 0xaa05_03fe, 0xf100_0421, 0x54ff_ff61, HLT];
    l.put(&w);
    unsafe { let q = (l.at + 0x400) as usize as *mut u32; *q = 0x9100_0484; *q.add(1) = 0xd65f_03c0; }
    let (pc, stop) = (l.at, std::sync::atomic::AtomicBool::new(false));
    std::thread::scope(|s| {
        let v: Vec<_> = (0..3usize).map(|k| s.spawn(move || {
            i_am(k + 1);
            for _ in 0..40 {
                let mut c = Cpu::default();
                (c.x[1], c.pc) = (20_000, pc);
                loop { match run(&mut c, 3000).0 { Stop::Budget => {} s => { assert_eq!(s, Stop::Hle(0)); break } } }
                assert_eq!((c.x[3], c.x[4]), (20_000, 20_000));
            }
        })).collect();
        let stop = &stop;
        s.spawn(move || { i_am(0); let mut n = 0; while !stop.load(std::sync::atomic::Ordering::Relaxed) { n += 1; if n % 7 == 0 { let _own = lock(); jit().unwrap().flush(); } else { invalidate(pc, 8); } std::thread::sleep(std::time::Duration::from_micros(300)); } });
        for h in v { h.join().unwrap(); }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    crowd(false);
}
/// Several at once, and most of it is interpreted from one block to the next, while one of them says all the time that it has written code, and somebody
/// throws everything away: nobody waits for ever, and what they make is right.
#[test]
fn a_crowd_that_strolls() {
    let _g = start(false);
    crowd(true);
    let mut l = Lab::new();
    // x1 times through eight short functions that lie all over the place, each of them with a way around an instruction
    let mut w = vec![0xaa1e_03e5u32];
    for k in 0..8u32 { let at = 1 + k; w.push(0x9400_0000 | (0x40 + k * 0x40 - at)); }
    w.extend([0xf100_0421, 0x54ff_fee1, HLT]);
    l.put(&w);
    // tbz x1, #k, +8; add x3, x3, #1; add x4, x4, #1; ret
    for k in 0..8u64 { unsafe { let q = (l.at + 0x100 + k * 0x100) as usize as *mut u32; for (i, v) in [0x3600_0041 | (k as u32 % 4) << 19, 0x9100_0463, 0x9100_0484, 0xd65f_03c0].into_iter().enumerate() { *q.add(i) = v; } } }
    // ic ivau, x6; subs; b.ne
    unsafe { let q = (l.at + 0xc00) as usize as *mut u32; for (i, v) in [0xd50b_7526u32, 0xf100_0421, 0x54ff_ffc1, HLT].into_iter().enumerate() { *q.add(i) = v; } }
    let (pc, stop) = (l.at, std::sync::atomic::AtomicBool::new(false));
    // x3: how often a bit of the numbers from n to 1 was set
    let want = |n: u64| (1..=n).map(|x| 2 * (x & 15).count_ones() as u64).sum::<u64>();
    for often in [3u32, 200, 5000] {
        slowly(often);
        stop.store(false, Relaxed);
        std::thread::scope(|s| {
            let v: Vec<_> = (0..4usize).map(|k| s.spawn(move || {
                i_am(k + 1);
                for round in 0..12u64 {
                    let mut c = Cpu::default();
                    let n = 3_000 + round * 7;
                    (c.x[1], c.x[6], c.pc) = (n, pc + 0x100 + (round % 8) * 0x100, if k == 3 { pc + 0xc00 } else { pc });
                    if k == 3 { c.x[1] = 300; }
                    loop { match run(&mut c, 3000 + 500 * k as u32).0 { Stop::Budget => {} s => { assert_eq!(s, Stop::Hle(0)); break } } }
                    if k < 3 { assert_eq!((c.x[3], c.x[4]), (want(n), n * 8)); }
                }
            })).collect();
            let stop = &stop;
            s.spawn(move || { i_am(0); let mut n = 0; while !stop.load(Relaxed) { n += 1; if n % 7 == 0 { let _held = lock(); jit().unwrap().flush(); } else { invalidate(pc, 8); } std::thread::sleep(std::time::Duration::from_micros(300)); } });
            for h in v { h.join().unwrap(); }
            stop.store(true, Relaxed);
        });
    }
    crowd(false);
}
/// There is so little room that what was made first has to go again and again, while others lead to it and use it: six thousand functions, each of which
/// goes on with one that lies anywhere else.
fn round_and_round(hands: usize, often: u32) {
    let _g = start(false);
    crowd(hands > 1);
    let j = jit().unwrap();
    j.s.len = FIXED + PART + 2 * LONGEST;
    j.flush();
    if often > 0 { slowly(often); }
    const N: usize = 6000;
    let mut r = Rng::new(5);
    // one ring of all of them
    let mut ring: Vec<usize> = (0..N).collect();
    for k in (1..N).rev() { ring.swap(k, r.below(k as u64 + 1) as usize); }
    let place = |k: usize| 1 + k * 5;
    let mut code = vec![0u32; 1 + N * 5];
    code[0] = HLT;
    for (q, k) in ring.iter().enumerate() {
        let (p, to) = (place(*k), place(ring[(q + 1) % N]));
        // add x3, x3, #a; ldrb w4, [x5], #1; subs x1, x1, #1; b.eq the end; b the next one
        code[p..p + 5].copy_from_slice(&[0x9100_0063 | (*k as u32 & 0xfff) << 10, 0x3840_14a4, 0xf100_0421, 0x5400_0000 | (-(p as i32 + 3) as u32 & 0x7_ffff) << 5, 0x1400_0000 | (to as i32 - (p as i32 + 4)) as u32 & 0x3ff_ffff]);
    }
    let (at, edge) = (code.as_ptr() as u64, edge());
    let sum = |q: usize, n: usize| (q..q + n).map(|q| ring[q % N] as u64 & 0xfff).sum::<u64>();
    let go = |me: usize| {
        i_am(me);
        let mut r = Rng::new(99 + me as u64);
        for _ in 0..300 {
            // the page is long enough for the first ones; now and then the last one of them reaches for what is behind it
            let (q, n, short) = (r.below(N as u64) as usize, 1 + r.below(3000) as usize, r.below(4) == 0);
            let m = if short { r.below(n as u64) as usize } else { n };
            let mut c = Cpu::default();
            (c.x[1], c.x[5], c.pc) = (n as u64, edge - m as u64, at + place(ring[q]) as u64 * 4);
            let s = loop { match run(&mut c, 100 + r.below(20_000) as u32).0 { Stop::Budget => {} s => break s } };
            if short {
                assert_eq!((s, c.pc, c.x[5], c.x[1]), (Stop::Fault(edge), at + (place(ring[(q + m) % N]) as u64 + 1) * 4, edge, (n - m) as u64));
                assert_eq!(c.x[3], sum(q, m + 1));
            } else { assert_eq!((s, c.x[3], c.x[5], c.x[1]), (Stop::Hle(0), sum(q, n), edge, 0)); }
        }
    };
    let before = j.stats.parts;
    if hands == 1 { go(0); } else { std::thread::scope(|s| for k in 0..hands { let go = &go; s.spawn(move || go(k)); }); }
    let j = jit().unwrap();
    // (what has to go too soon has to come more often the next time, so in the end hardly any does)
    assert!(j.stats.parts > before + if often > 0 { 3 } else { 10 } && j.held() <= j.s.len, "{} {}", j.press, j.report());
    // what the list says is where it says
    let (split, top, free) = (j.split, j.top, j.free);
    for k in 0..j.regions.len() {
        let u = &j.regions[k];
        let (a, e) = (u.at as usize, (u.at + u.len) as usize);
        assert!(if k < split { a >= free && e <= j.s.len } else { e <= top } && top <= free);
        assert_eq!((j.region(a), j.region(e - 1)), (Some(k), Some(k)));
        let mut n = Notes { b: &j.notes, p: u.note as usize + REGS };
        for _ in 0..n.num() { n.num(); }
        // (with other changed registers than at the place before, there is a third one)
        for _ in 0..n.num() { n.num(); if n.num() >> 3 & 1 != 0 { n.num(); } }
        assert_eq!(n.p, u.note as usize + u.notes as usize);
    }
    invalidate(at, code.len() as u64 * 4);
    assert_eq!((j.regions.len(), j.split), (0, 0));
    crowd(false);
}
#[test]
fn little_room() { round_and_round(1, 0); }
#[test]
fn little_room_and_warming_up() { round_and_round(1, 3); }
#[test]
fn little_room_for_a_crowd() { round_and_round(4, 0); }
#[test]
fn little_room_for_a_crowd_that_strolls() { round_and_round(4, 5); }
/// Which instructions of a library are left to the interpreter? CODE=<file with the bytes of its .text>; each kind once, with how often it is there.
///     llvm-objcopy --dump-section .text=/tmp/text libx.so; CODE=/tmp/text cargo test --profile quick -p tinydroid-core left_over -- --ignored --nocapture
#[test]
#[ignore]
fn left_over() {
    let _g = start(false);
    struct One(u32);
    impl Look for One { fn count(&self, _: u64) -> u32 { 0 } fn word(&mut self, pc: u64) -> Option<u32> { match pc { 4096 => Some(self.0), 4100 => Some(HLT), _ => None } } }
    let b = std::fs::read(std::env::var("CODE").expect("CODE=<file>")).unwrap();
    let (mut seen, mut left) = (HashMap::<u32, bool>::new(), HashMap::<String, (u32, u32)>::new());
    let j = jit().unwrap();
    for w in b.chunks_exact(4) {
        let i = u32::from_le_bytes(w.try_into().unwrap());
        if !matches!(info::info(i, 4096).k, info::K::Op) { continue; }
        // the numbers of the registers hardly matter
        let key = if i >> 25 & 7 == 7 { i & !0x3ff } else { i & 0xffe0_fc00 };
        let slow = *seen.entry(key).or_insert_with(|| unit(4096, &mut One(i), &j.st, j.s.rx as u64 + 65536, j.has, false, false, true, false).is_none_or(|u| !u.slow.is_empty()));
        if slow { left.entry(class(i)).or_insert((0, i)).0 += 1; }
    }
    let mut v: Vec<_> = left.into_values().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    for (n, i) in v { println!("left {n} {i:08x}"); }
}
