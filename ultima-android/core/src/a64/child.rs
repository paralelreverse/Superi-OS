//! fork, execve and wait. There is one process, so a child cannot live beside its parent. But nearly every child does the same: it closes and copies a few descriptors and
//! becomes another program. So the thread that forks does what the child does, with descriptors of its own, until there is a program or an end; then its registers and its
//! stack are what they were, and it goes on as the parent. The program is a job like any other that an app starts (adb/exec.rs). A child that wants more than that is
//! taken back, and fork has failed: that is what it always did before a program came of it.
use super::cpu::Stop;
use super::proc::*;
use crate::adb::exec;
use crate::vfs::Fd;
use crate::vm::*;

const EAGAIN: u64 = -11i64 as u64;
/// ns that a child may have, and all others wait
const LONG: u64 = 1_000_000_000;
/// So much of the stack above the child is put back
const STACK: u64 = 256 << 10;
/// Where bionic keeps the numbers of a thread: the child writes its own there
const SELF: u64 = 64;

/// What a child may do on the way to its program. None of these waits for somebody.
fn harmless(nr: u64) -> bool {
    matches!(nr, 17 | 23..=25 | 29 | 33..=38 | 43..=46 | 48..=50 | 52..=56 | 57 | 61..=64 | 66..=68 | 78..=80 | 88 | 98 | 99 | 113 | 132 | 134 | 135 | 140 | 141 | 144..=149 | 154..=156 | 159 | 160 | 163..=166 | 173 | 174..=177 | 214..=216 | 222 | 226 | 233 | 261 | 276 | 278 | 293 | 436)
}
fn copy(p: u64, n: u64) -> Vec<u8> { let mut v = vec![0u8; n as usize]; if super::trap::catch(|| unsafe { std::ptr::copy_nonoverlapping(p as usize as *const u8, v.as_mut_ptr(), n as usize) }).is_none() { v.clear(); } v }
fn back(p: u64, v: &[u8]) { unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), p as usize as *mut u8, v.len()); } }
/// The variables of the library that this address is in: where they are, and what is in them
fn variables(vm: &mut Vm, pc: u64) -> Vec<(u64, Vec<u8>)> {
    let l = &vm.proc().maps;
    let Some(name) = l.iter().find(|m| m.0 <= pc && pc < m.1).map(|m| m.2.clone()) else { return vec![] };
    // (what lies in an archive has its name and another offset)
    let Some(base) = l.iter().filter(|m| m.2 == name && m.0 <= pc && copy(m.0, 4) == b"\x7fELF").map(|m| m.0).max() else { return vec![] };
    let head = copy(base, 4096);
    let g = |o: usize, n: usize| head.get(o..o + n).map_or(0, |b| b.iter().rev().fold(0u64, |v, c| v << 8 | *c as u64));
    let base = if g(16, 2) == 2 { 0 } else { base };
    let mut v = vec![];
    for i in 0..g(56, 2) as usize {
        let p = g(32, 8) as usize + i * 56;
        // (what is only read once the library is there is none of them, and most of it is large)
        if g(p, 4) == 1 && g(p + 4, 4) & 2 != 0 { let (at, n) = (base + g(p + 16, 8), g(p + 40, 8)); if n < 32 << 20 { let b = copy(at, n); if !b.is_empty() { v.push((at, b)); } } }
    }
    v
}
/// A list of texts that ends with 0
pub(super) fn texts(mut p: u64) -> Vec<String> { let mut v = vec![]; if p == 0 { return v; } loop { let s = r64(p); if s == 0 { return v; } v.push(unsafe { cstr(s) }); p += 8; } }

enum End { Program(Vec<String>, Vec<String>, String, [Option<Fd>; 3]), Over(i32) }
pub fn fork(vm: &mut Vm, c: &mut Ctx, a: &[u64; 6]) -> NRes {
    // a program without a linker has a libc of its own, which keeps them elsewhere: with its variables, or on the stack
    let bionic = vm.proc().linker.0 != 0;
    let (mut own, mut numbers) = (0, vec![]);
    if bionic {
        let at = copy(c.cpu.tpidr.wrapping_add(8), 8);
        if at.is_empty() { return Ok(EAGAIN); }
        own = u64::from_ne_bytes(at.try_into().unwrap());
        numbers = copy(own, SELF);
        if numbers.is_empty() { return Ok(EAGAIN); }
    }
    // up to where the stack of this thread ends
    let (lo, hi) = if c.tid == vm.main_tid { vm.proc().stack } else if bionic { let (b, n) = (r64(own + 32), r64(own + 40)); (b, b.wrapping_add(n)) } else { (0, 0) };
    let sp = c.cpu.sp;
    let stack = copy(sp, if sp >= lo && sp < hi { (hi - sp).min(STACK) } else { 4096 });
    if stack.is_empty() { return Ok(EAGAIN); }
    // What the child writes into its variables is not for the parent: Rust gives each child an environment that way. While others compute on other processors
    // only those of libc are safe to be put back, so they stand still if they can
    let still = crate::hands::still();
    let mut vars = variables(vm, c.cpu.pc);
    let mut fp = c.cpu.x[29];
    for _ in 0..if still { 4 } else { 0 } {
        if fp < sp || fp + 16 > sp + stack.len() as u64 { break; }
        let l = variables(vm, r64(fp + 8));
        // (fork calls clone, so the first ones are libc as well)
        if l.first().is_some_and(|x| vars.first().is_none_or(|y| x.0 != y.0)) { vars.extend(l); break; }
        fp = r64(fp);
    }
    let (cpu, mask, late, alt) = (c.cpu.clone(), c.sigmask, c.sigpend, c.altstack);
    let (cwd, sigs, fds) = (vm.proc().cwd.clone(), vm.proc().sigs.clone(), vm.ext.files.fds.clone());
    let pid = exec::number(vm);
    let word = if a[0] & 0x100_0000 != 0 && a[4] != 0 { let w = r32(a[4]); w32(a[4], pid); Some(w) } else { None };
    if a[1] != 0 { c.cpu.sp = a[1]; }
    c.cpu.w(0, 0);
    let mut over = None;
    let end = child(vm, c, pid, &mut over).or(over.map(End::Over));
    // whatever it had open and nobody else has ends with it
    for f in std::mem::replace(&mut vm.ext.files.fds, fds).into_iter().flatten() { vm.ext.files.end(f, false); }
    vm.ext.files.stirred = true;
    (vm.proc().cwd, vm.proc().sigs) = (cwd, sigs);
    (c.cpu, c.sigmask, c.sigpend, c.altstack, c.pend) = (cpu, mask, late, alt, Pend::None);
    if let Some(w) = word { w32(a[4], w); }
    for (at, was) in vars { let now = copy(at, was.len() as u64); for (i, (a, b)) in was.chunks(8).zip(now.chunks(8)).enumerate() { if a != b { back(at + i as u64 * 8, a); } } }
    back(own, &numbers);
    back(sp, &stack);
    let r = match end { None => return Ok(EAGAIN), Some(End::Program(argv, env, dir, f)) => exec::launch(vm, pid, argv, env, dir, f), Some(End::Over(k)) => exec::over(vm, pid, k) };
    if a[0] & 0x10_0000 != 0 && a[2] != 0 { w32(a[2], pid); }
    Ok(r.map_or(EAGAIN, |_| pid as u64))
}
/// Goes on until there is a program, or the child ends. None: it does something that only a process of its own could do.
/// `over`: it has called exit with this.
fn child(vm: &mut Vm, c: &mut Ctx, pid: u32, over: &mut Option<i32>) -> Option<End> {
    let t0 = vm.host.now();
    let [exit, flush] = ["exit", "fflush"].map(|n| vm.proc().fns.get(n).copied());
    loop {
        // exit would do what the app has left for its own end, to things that the app still needs. Only what was printed comes out
        if over.is_none() && exit == Some(c.cpu.pc) {
            *over = Some(c.cpu.x[0] as i32 & 255);
            (c.cpu.x[0], c.cpu.x[30], c.cpu.pc) = (0, vm.proc().ret, flush?);
        }
        c.pend = Pend::None;
        // (one block after the other, to see that)
        let (s, _) = c.cpu.walk(100_000);
        if vm.host.now() - t0 > LONG { return None; }
        match s {
            Stop::Budget => {}
            Stop::Svc => {
                let a = [c.cpu.x[0], c.cpu.x[1], c.cpu.x[2], c.cpu.x[3], c.cpu.x[4], c.cpu.x[5]];
                let v = match c.cpu.x[8] {
                    93 | 94 => return Some(End::Over(a[0] as i32 & 255)),
                    96 | 172 | 178 | 157 => pid as u64,
                    // it ends itself, as abort does
                    nr @ (129..=131 | 240) if a[0] as u32 == pid => { let k = a[if nr < 131 { 1 } else { 2 }] as i32; if matches!(k, 6 | 9 | 15) { return Some(End::Over(-k)); } return None; }
                    // the names of threads and the like belong to the parent
                    167 => 0,
                    221 => {
                        let (path, mut argv, env, dir) = super::trap::catch(|| (unsafe { cstr(a[0]) }, texts(a[1]), texts(a[2]), vm.proc().cwd.clone()))?;
                        match exec::able(vm, &path, &dir) {
                            Err(e) => { vm.log(3, "exec", &format!("{path}: error {e}")); -(e as i64) as u64 }
                            Ok(()) => { let path = if path.contains('/') { path } else { format!("./{path}") }; if argv.is_empty() { argv.push(path); } else { argv[0] = path; } return Some(End::Program(argv, env, dir, [0, 1, 2].map(|i| vm.ext.files.get(i).ok()))); }
                        }
                    }
                    nr if harmless(nr) => kernel(vm, c, nr, a).ok()?,
                    nr => { vm.log(4, "native", &format!("a child without a program wants system call {nr}: there is no process for it")); return None; }
                };
                c.cpu.w(0, v);
            }
            Stop::Hle(0) => return None,
            Stop::Hle(n) => {
                let f = super::hle::get(n);
                let v = super::trap::catch(|| f(vm, c))?.ok()?;
                c.cpu.w(0, v);
                c.cpu.pc = c.cpu.x[30];
                if c.tail != 0 { c.cpu.x[30] = c.tail; c.tail = 0; }
            }
            s => { let r = report(vm, c, &s); vm.log(5, "native", &format!("a child fell before it had a program: {r}")); return Some(End::Over(-11)); }
        }
    }
}

const ECHILD: u64 = -10i64 as u64;
const NOHANG: u64 = 1;
/// The child that somebody waits for: (its number, how it ended), 0 while none of them has, or an error
fn ended(vm: &mut Vm, c: &mut Ctx, who: i32, opts: u64, keep: bool) -> Result<(u32, i32), NRes> {
    match exec::ended(vm, who, keep) {
        None => Err(Ok(ECHILD)),
        Some(Some(r)) => Ok(r),
        Some(None) if opts & NOHANG != 0 => Ok((0, 0)),
        Some(None) => { c.pend = Pend::Until(u64::MAX); vm.t().wake_at = u64::MAX; Err(Err(Trap::Block(Wait::Io(-1, false)))) }
    }
}
pub fn wait4(vm: &mut Vm, c: &mut Ctx, a: &[u64; 6]) -> NRes {
    let (pid, k) = match ended(vm, c, a[0] as i32, a[2], false) { Ok(r) => r, Err(r) => return r };
    if pid != 0 && a[1] != 0 { w32(a[1], if k < 0 { -k as u32 } else { (k as u32 & 255) << 8 }); }
    if a[3] != 0 { sl(a[3], 144).fill(0); }
    Ok(pid as u64)
}
pub fn waitid(vm: &mut Vm, c: &mut Ctx, a: &[u64; 6]) -> NRes {
    let who = match a[0] { 0 => -1, 1 => a[1] as i32, _ => -(a[1] as i32) };
    let (pid, k) = match ended(vm, c, who, a[3], a[3] & 0x100_0000 != 0) { Ok(r) => r, Err(r) => return r };
    if a[2] != 0 { sl(a[2], 128).fill(0); if pid != 0 { for (at, v) in [(0, 17), (8, if k < 0 { 2 } else { 1 }), (16, pid), (20, vm.ext.uid()), (24, k.unsigned_abs())] { w32(a[2] + at, v); } } }
    Ok(0)
}
