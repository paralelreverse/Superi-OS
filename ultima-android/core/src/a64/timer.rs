//! POSIX timers: libc makes a thread for each one, which waits for the timer's signal and then calls the application.
use super::proc::*;
use crate::vm::*;

fn r32(p: u64) -> u32 { unsafe { (p as usize as *const u32).read_unaligned() } }
fn r64(p: u64) -> u64 { unsafe { (p as usize as *const u64).read_unaligned() } }
fn w32(p: u64, v: u32) { if p != 0 { unsafe { (p as usize as *mut u32).write_unaligned(v) } } }
fn w64(p: u64, v: u64) { if p != 0 { unsafe { (p as usize as *mut u64).write_unaligned(v) } } }
/// The signal that libc keeps for this
const SIGNAL: u32 = 32;
struct Timer { tid: u32, sig: u32, value: u64, at: u64, every: u64 }
/// `mail`: signals for threads that wait for them
#[derive(Default)]
pub struct Timers { list: Vec<Option<Timer>>, mail: Vec<(u32, u32)> }

/// Is it for us? Waiting for signals is, if libc's own one is among them.
pub fn known(nr: u64, set: u64) -> bool { nr != 137 || set != 0 && r64(set) >> (SIGNAL - 1) & 1 != 0 }
fn wake(vm: &mut Vm, tid: u32) { for t in vm.threads.iter_mut().flatten() { if t.id == tid && t.wait == Wait::Sleep { t.wake_at = 0; } } }
/// A signal from one thread to another
pub fn tell(vm: &mut Vm, tid: u32, sig: u32) -> bool { if sig != SIGNAL { return false; } vm.proc().timers.mail.push((tid, sig)); wake(vm, tid); true }
pub fn syscall(vm: &mut Vm, c: &mut Ctx, nr: u64, a: &[u64; 6]) -> NRes {
    let now = vm.host.now();
    let time = super::proc::span;
    let put = |p: u64, v: u64| { w64(p, v / 1_000_000_000); w64(p + 8, v % 1_000_000_000); };
    let t = &mut vm.proc().timers;
    let bad = -22i64 as u64;
    if nr == 107 {
        // clock, struct sigevent { value, signal, how, thread }, number
        let e = a[1];
        let n = if e == 0 { Timer { tid: 0, sig: 14, value: 0, at: 0, every: 0 } } else { Timer { tid: if r32(e + 12) == 4 { r32(e + 16) } else { 0 }, sig: r32(e + 8), value: r64(e), at: 0, every: 0 } };
        let i = t.list.iter().position(|t| t.is_none()).unwrap_or_else(|| { t.list.push(None); t.list.len() - 1 });
        t.list[i] = Some(n);
        w32(a[2], i as u32);
        return Ok(0);
    }
    if nr == 137 {
        if let Some(i) = t.mail.iter().position(|m| m.0 == c.tid) {
            let (_, sig) = t.mail.remove(i);
            for k in 0..16 { w64(a[1] + k * 8, 0); }
            w32(a[1], sig); w32(a[1] + 8, -6i32 as u32);
            return Ok(sig as u64);
        }
        let mut next = u64::MAX;
        for (i, x) in t.list.iter_mut().enumerate() {
            let Some(x) = x else { continue };
            if x.tid != c.tid || x.at == 0 { continue; }
            if now < x.at { next = next.min(x.at); continue; }
            x.at = if x.every == 0 { 0 } else { x.at + ((now - x.at) / x.every + 1) * x.every };
            for k in 0..16 { w64(a[1] + k * 8, 0); }
            w32(a[1], x.sig); w32(a[1] + 8, -2i32 as u32); w32(a[1] + 16, i as u32); w64(a[1] + 24, x.value);
            return Ok(x.sig as u64);
        }
        let until = match c.pend { Pend::Until(t) => t, _ => if a[2] == 0 { u64::MAX } else { now + time(a[2]) } };
        if now >= until { return Ok(-11i64 as u64); }
        c.pend = Pend::Until(until);
        vm.t().wake_at = until.min(next);
        return Err(Trap::Block(Wait::Sleep));
    }
    let Some(slot) = t.list.get_mut(a[0] as u32 as usize) else { return Ok(bad) };
    let Some(x) = slot else { return Ok(bad) };
    let left = if x.at == 0 { 0 } else { x.at.saturating_sub(now).max(1) };
    match nr {
        108 => { put(a[1], x.every); put(a[1] + 16, left); }
        109 => {}
        110 => {
            if a[3] != 0 { put(a[3], x.every); put(a[3] + 16, left); }
            let v = time(a[2] + 16);
            x.every = time(a[2]);
            x.at = if v == 0 { 0 } else if a[1] & 1 != 0 { v } else { now + v };
            let tid = x.tid;
            wake(vm, tid);
        }
        _ => *slot = None,
    }
    Ok(0)
}
