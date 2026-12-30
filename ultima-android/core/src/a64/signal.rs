//! Signals of native code: a fault, an instruction that does not exist or a break point runs the
//! handler that an app has set up for it, as does a signal that a thread sends to itself. The frame on the
//! stack is that of Linux, because handlers look into it, change the registers in it and go on
//! somewhere else.
use super::cpu::*;
use super::proc::*;
use crate::vm::*;

pub const ILL: u32 = 4;
pub const TRAP: u32 = 5;
pub const ABRT: u32 = 6;
pub const SEGV: u32 = 11;
/// siginfo, then ucontext with 4 KiB for vector registers
const SIZE: u64 = 128 + 464 + 4096;
const REGS: u64 = 128 + 176;

fn handler(vm: &mut Vm, sig: u32) -> Option<[u64; 4]> { vm.proc().sigs.get(&sig).copied().filter(|h| h[0] > 1) }
/// The last error that a handler of the app has looked at, how often in a row nothing had changed when it came back, since when,
/// and how far the thread had got then
#[derive(Clone, Copy, Default)]
pub struct Again { of: (u64, u32, u64), n: u32, since: u64, at: u64 }
/// For so long a handler may come back without anything having changed: another thread may be about to do that
const LONG: u64 = 1_000_000_000;
/// Let the app's handler look at what stopped its code. None if it has none, Some(true) if it was no help the last time: then the
/// others should have a turn first.
/// The same may happen any number of times: an app hooks a function with an instruction that does not exist (Threads does it with the
/// one that all C++ exceptions come by), or shuts the same page again and again. Only where nothing at all is done in between there is no end to it.
pub fn fault(vm: &mut Vm, c: &mut Ctx, s: &Stop) -> Option<bool> {
    let (sig, code, addr) = match s { Stop::Fault(a) => (SEGV, 1, *a), Stop::Undef(_) => (ILL, 1, c.cpu.pc), Stop::Brk(_) => (TRAP, 1, c.cpu.pc), _ => return None };
    // one that comes while its own handler runs is the end
    if c.sigmask >> (sig - 1) & 1 != 0 { return None; }
    let h = handler(vm, sig)?;
    let (of, now) = ((c.cpu.pc, sig, addr), vm.host.now());
    if c.sigs.of == of && c.insns.wrapping_sub(c.sigs.at) <= 2 { c.sigs.n += 1; if now > c.sigs.since + LONG { return None; } } else { c.sigs = Again { of, since: now, ..Default::default() }; }
    // on a stack that is full it would fall again and again, for ever
    if !push(vm, c, sig, h, code, addr) { return None; }
    Some(c.sigs.n > 0)
}
const SVC: u32 = 0xd400_0001;
/// Is this thread in the middle of system call `nr`?
fn within(c: &Ctx, nr: u64) -> bool { c.pend != Pend::None && r32(c.cpu.pc) == SVC && c.cpu.x[8] == nr }
/// Signals that are waiting for this thread, which is about to go on.
pub fn pending(vm: &mut Vm, c: &mut Ctx) {
    let p = c.sigpend & !c.sigmask;
    // a call that has got its answer hands it out first, or the handler's own calls would take it
    if p == 0 || c.pend == Pend::Futex(true) { return; }
    let sig = p.trailing_zeros() + 1;
    c.sigpend &= !(1 << (sig - 1));
    let Some(h) = handler(vm, sig) else { return };
    let was = std::mem::replace(&mut c.pend, Pend::None);
    if was != Pend::None && r32(c.cpu.pc) == SVC {
        // a system call that waits begins again after the handler or ends here
        let x = c.cpu.x;
        let again = match x[8] { 124 => true, 21 | 22 | 72 | 73 | 101 | 115 | 133 | 137 => false, 98 if x[3] != 0 => false, _ => h[1] & 0x1000_0000 != 0 };
        if !again {
            let left = match (x[8], was) { (101, Pend::Until(t)) => Some((x[1], t)), (115, Pend::Until(t)) if x[1] & 1 == 0 => Some((x[3], t)), _ => None };
            if let Some((p, t)) = left { if p != 0 { let n = t.saturating_sub(vm.host.now()); w64(p, n / 1_000_000_000); w64(p + 8, n % 1_000_000_000); } }
            c.cpu.x[0] = -4i64 as u64;
            c.cpu.pc += 4;
        }
        push(vm, c, sig, h, -6, 0);
    } else {
        push(vm, c, sig, h, -6, 0);
        // one of our functions goes on waiting after it
        if was != Pend::None { c.held.push((c.cpu.sp, was)); }
    }
}
/// Nobody wants to hear this signal from now on: Linux forgets one that is on its way, too.
pub fn forget(vm: &mut Vm, sig: u32) { for c in vm.proc().ctx.values_mut() { c.sigpend &= !(1 << (sig - 1)); } }
/// A signal for thread `t` from thread `me`, which runs, or from nobody (0). False if nobody handles it.
pub fn send(vm: &mut Vm, me: u32, t: u32, sig: u32) -> bool {
    let bit = 1u64 << (sig - 1);
    let hears = handler(vm, sig).is_some();
    let Some(c) = vm.proc().ctx.get_mut(&t) else { return false };
    if c.deputy != 0 && t != me { let d = c.deputy; return send(vm, me, d, sig); }
    let waited = within(c, 137) && r64(c.cpu.x[0]) & bit != 0;
    let free = c.sigmask & bit == 0;
    if free && !hears && !waited { return false; }
    c.sigpend |= bit;
    if t == me || !free && !waited { return true; }
    let Some(Some(x)) = vm.threads.get(t as usize) else { return true };
    if c.frames.last().map_or(false, |f| f.vmfp == x.fp) {
        // if it waits in native code, that ends now
        if x.wait != Wait::None { vm.wake(t); }
    } else if free && (c.started || t == vm.main_tid || !c.frames.is_empty()) {
        // it is in Java code: another thread runs the handler in its name while it stands still
        c.sigpend &= !bit;
        let mut cpu = c.cpu.clone();
        let (tid, mask, alt) = (c.tid, c.sigmask, c.altstack);
        cpu.pc = vm.proc().ret;
        let mut d = Box::new(Ctx::new(cpu, tid));
        (d.sigmask, d.altstack, d.sigpend, d.of, d.env) = (mask, alt, bit, t, super::jni::env(vm, c));
        let id = new_native(vm);
        vm.proc().ctx.insert(id, d);
        vm.proc().ctx.get_mut(&t).unwrap().deputy = id;
        vm.thread(t).held = true;
    }
    true
}
/// The deputy has done its work for thread `t`.
pub fn relieve(vm: &mut Vm, t: u32, id: u32) {
    let left = vm.proc().ctx.get(&id).map_or(0, |d| d.sigpend);
    if let Some(c) = vm.proc().ctx.get_mut(&t) { if c.deputy == id { c.deputy = 0; c.sigpend |= left; } }
    if let Some(Some(x)) = vm.threads.get_mut(t as usize) { x.held = false; }
}
/// The thread that gets a signal for the whole process: one that waits for it, else this one or another that lets it through.
pub fn any(vm: &mut Vm, me: u32, sig: u32) -> u32 {
    let bit = 1u64 << (sig - 1);
    let main = vm.main_tid;
    let ctx = &vm.proc().ctx;
    if let Some((t, _)) = ctx.iter().find(|(_, c)| within(c, 137) && r64(c.cpu.x[0]) & bit != 0) { return *t; }
    let free = |t: &u32| ctx.get(t).map_or(false, |c| c.sigmask & bit == 0);
    if free(&me) { me } else if free(&main) { main } else { ctx.keys().copied().find(|t| free(t)).unwrap_or(me) }
}
/// sigsuspend: wait with another mask until a handler has run
pub fn suspend(vm: &mut Vm, c: &mut Ctx, mask: u64) -> NRes {
    if c.pend == Pend::None { c.oldmask = Some(std::mem::replace(&mut c.sigmask, mask)); c.pend = Pend::Until(u64::MAX); }
    vm.t().wake_at = if c.sigpend & !c.sigmask != 0 { 0 } else { u64::MAX };
    Err(Trap::Block(Wait::Sleep))
}
/// sigtimedwait: take a signal out of `set` that has come or comes until `end`
pub fn wait(vm: &mut Vm, c: &mut Ctx, set: u64, info: u64, end: u64) -> NRes {
    let p = c.sigpend & r64(set);
    if p != 0 {
        let sig = p.trailing_zeros() + 1;
        c.sigpend &= !(1 << (sig - 1));
        if info != 0 { sl(info, 128).fill(0); w32(info, sig); w32(info + 8, -6i32 as u32); w64(info + 16, 4321 | (vm.ext.uid() as u64) << 32); }
        return Ok(sig as u64);
    }
    if vm.host.now() >= end { return Ok(-11i64 as u64); }
    c.pend = Pend::Until(end);
    vm.t().wake_at = end;
    Err(Trap::Block(Wait::Sleep))
}
/// The handler runs next. False if there is no room for that.
fn push(vm: &mut Vm, c: &mut Ctx, sig: u32, h: [u64; 4], code: i32, addr: u64) -> bool {
    let flags = h[1];
    let (a, n) = c.altstack;
    let top = if flags & 0x0800_0000 != 0 && n != 0 && !(c.cpu.sp > a && c.cpu.sp <= a + n) { a + n } else { c.cpu.sp - 128 };
    let sp = (top - SIZE - 16) & !15;
    if c.cpu.bad(sp) { c.cpu.stop = None; return false; }
    // a stack that is full or gone: then the handler cannot run, and what it was for ends the app
    if super::trap::catch(|| { let mut q = sp; while q < top { unsafe { let p = q as usize as *mut u8; p.write_volatile(p.read_volatile()); } q = (q | 4095) + 1; } }).is_none() { return false; }
    sl(sp, 128 + 464 + 16).fill(0);
    w32(sp, sig);
    w32(sp + 8, code as u32);
    w64(sp + 16, if addr != 0 || code > 0 { addr } else { 4321 | (vm.ext.uid() as u64) << 32 });
    let u = sp + 128;
    w64(u + 16, a); w32(u + 24, if n == 0 { 2 } else { (top == a + n) as u32 }); w64(u + 32, n);
    w64(u + 40, c.oldmask.take().unwrap_or(c.sigmask));
    w64(sp + REGS, addr);
    for i in 0..31 { w64(sp + REGS + 8 + i * 8, c.cpu.x[i as usize]); }
    w64(sp + REGS + 256, c.cpu.sp);
    w64(sp + REGS + 264, c.cpu.pc);
    w64(sp + REGS + 272, c.cpu.nzcv() as u64);
    let f = sp + REGS + 288;
    w32(f, 0x4650_8001); w32(f + 4, 528); w32(f + 8, c.cpu.fpsr); w32(f + 12, c.cpu.fpcr);
    for i in 0..32 { let v = c.cpu.v[i as usize]; w64(f + 16 + i * 16, v[0]); w64(f + 24 + i * 16, v[1]); }
    w64(f + 528, 0);
    // a frame record, so that stacks can be walked through this one
    let r = sp + SIZE;
    w64(r, c.cpu.x[29]); w64(r + 8, c.cpu.pc);
    c.sigmask |= h[3] | if flags & 0x4000_0000 == 0 { 1 << (sig - 1) } else { 0 };
    if flags & 0x8000_0000 != 0 { vm.proc().sigs.insert(sig, [0; 4]); }
    let x = &mut c.cpu;
    x.sp = sp;
    x.x[29] = r;
    x.x[30] = if flags & 0x0400_0000 != 0 { h[2] } else { vm.proc().sigret };
    x.x[0] = sig as u64; x.x[1] = sp; x.x[2] = u;
    x.pc = h[0];
    if vm.trace & T_SVC != 0 { let w = locate(vm, h[0]); vm.log(3, "signal", &format!("{sig} -> {w}")); }
    true
}
/// The handler is done: go on with what is in its frame.
pub fn finish(c: &mut Ctx) -> u64 {
    let sp = c.cpu.sp;
    c.sigmask = r64(sp + 128 + 40);
    c.sigs.at = c.insns;
    for i in 0..31 { c.cpu.x[i as usize] = r64(sp + REGS + 8 + i * 8); }
    c.cpu.set_nzcv(r64(sp + REGS + 272) as u32);
    let f = sp + REGS + 288;
    if r32(f) == 0x4650_8001 { c.cpu.fpsr = r32(f + 8); c.cpu.fpcr = r32(f + 12); for i in 0..32 { c.cpu.v[i as usize] = [r64(f + 16 + i * 16), r64(f + 24 + i * 16)]; } }
    c.cpu.pc = r64(sp + REGS + 264);
    c.cpu.sp = r64(sp + REGS + 256);
    c.pend = Pend::None;
    if let Some(i) = c.held.iter().rposition(|h| h.0 == sp) { c.pend = c.held[i].1; c.held.truncate(i); }
    c.cpu.x[0]
}
