//! Programs for ARM64 that an app starts (ProcessBuilder, a shell script): each is a process of its own, as in Android. It is this same program once more, without
//! a window and without an app (`--program`). What it is told comes on its input: first what to run, then pieces of what the program reads, each with its length.
//! A piece without anything is the end of that; the end of the pipe itself means that whoever started it is gone, and then it goes, too.
use crate::os::{page, sock};
use tinydroid_core::vm::{Prog, Program};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{fence, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

/// With what this device was started, as far as another process has to know
pub static WITH: OnceLock<Vec<String>> = OnceLock::new();
/// Files of this computer that the device has for this run only: their name there and here. A program of an app sees them, too.
static LENT: Mutex<Vec<String>> = Mutex::new(vec![]);
pub fn lend(name: &str, file: &str) { LENT.lock().unwrap().extend([name.into(), file.into()]); }
/// As much as a pipe of Linux holds
const FULL: usize = 64 << 10;
/// As much is copied at once
const PART: usize = 16 << 10;

/// Bytes on their way between the app and a thread that only copies. On Windows such a thread may not look into the program's heap, where pages can be away or half
/// filled (win/heap.rs): so this lies elsewhere, and nobody who copies needs memory.
struct Pipe { s: Mutex<Ring>, c: Condvar, held: AtomicU32 }
/// `end`: nothing more comes, or nobody wants more; `gone`: whoever had the program has left it
struct Ring { at: usize, n: usize, end: bool, gone: bool, b: [u8; FULL] }
impl Ring {
    /// As much as there is room for
    fn put(&mut self, b: &[u8]) -> usize {
        let n = b.len().min(FULL - self.n);
        let to = (self.at + self.n) % FULL;
        let k = n.min(FULL - to);
        self.b[to..to + k].copy_from_slice(&b[..k]);
        self.b[..n - k].copy_from_slice(&b[k..n]);
        self.n += n;
        n
    }
    fn get(&mut self, b: &mut [u8]) -> usize {
        let n = b.len().min(self.n);
        let k = n.min(FULL - self.at);
        b[..k].copy_from_slice(&self.b[self.at..self.at + k]);
        b[k..n].copy_from_slice(&self.b[..n - k]);
        (self.at, self.n) = ((self.at + n) % FULL, self.n - n);
        n
    }
    fn all(&mut self) -> Vec<u8> { let mut v = vec![0; self.n]; self.get(&mut v); v }
}
impl Pipe { fn end(&self) { self.s.lock().unwrap().end = true; self.c.notify_all(); } }
/// One of those who have it
struct End(*mut Pipe);
unsafe impl Send for End {}
impl End {
    fn new() -> Result<End, i32> {
        let p = page::own(std::mem::size_of::<Pipe>()) as *mut Pipe;
        if p.is_null() { return Err(12); }
        // (the bytes are zeros already)
        unsafe { (&raw mut (*p).c).write(Condvar::new()); (&raw mut (*p).held).write(AtomicU32::new(1)); }
        Ok(End(p))
    }
}
impl Clone for End { fn clone(&self) -> End { self.held.fetch_add(1, Ordering::Relaxed); End(self.0) } }
impl std::ops::Deref for End { type Target = Pipe; fn deref(&self) -> &Pipe { unsafe { &*self.0 } } }
impl Drop for End { fn drop(&mut self) { if self.held.fetch_sub(1, Ordering::Release) == 1 { fence(Ordering::Acquire); page::give(self.0 as *mut u8, std::mem::size_of::<Pipe>()); } } }

struct Running { child: Child, to: End, from: [End; 2] }
fn text(b: &mut Vec<u8>, l: &[String]) { b.extend((l.len() as u32).to_le_bytes()); for s in l { b.extend((s.len() as u32).to_le_bytes()); b.extend(s.as_bytes()); } }
/// What the app writes goes to the program, in pieces
fn feed((to, mut i): (End, ChildStdin)) {
    let mut b = [0u8; 4 + PART];
    loop {
        let (n, end) = { let mut s = to.s.lock().unwrap(); while s.n == 0 && !s.end { s = to.c.wait(s).unwrap(); } let n = s.get(&mut b[4..]); (n, s.end && s.n == 0) };
        sock::stir();
        b[..4].copy_from_slice(&(n as u32).to_le_bytes());
        if n > 0 && i.write_all(&b[..4 + n]).and_then(|_| i.flush()).is_err() { to.end(); return; }
        if end { let _ = i.write_all(&[0; 4]).and_then(|_| i.flush()); break; }
    }
    // the pipe stays open for as long as somebody has this program
    let mut s = to.s.lock().unwrap();
    while !s.gone { s = to.c.wait(s).unwrap(); }
}
/// What the program writes comes back.
fn fetch<R: Read>((p, mut f): (End, R)) {
    let mut b = [0u8; PART];
    'all: loop {
        let n = match f.read(&mut b) { Ok(0) => break, Ok(n) => n, Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue, Err(_) => break };
        let mut at = 0;
        while at < n {
            let mut s = p.s.lock().unwrap();
            while s.n == FULL && !s.end { s = p.c.wait(s).unwrap(); }
            if s.end { break 'all; }
            at += s.put(&b[at..n]);
            drop(s);
            sock::stir();
        }
    }
    p.end();
    sock::stir();
}

pub fn start(p: &Program) -> Result<Box<dyn Prog>, i32> {
    let me = std::env::current_exe().map_err(|_| 2)?;
    sock::door();
    let mut b = vec![0; 4];
    for l in [&vec![p.path.clone(), p.cwd.clone(), p.who.clone()], &p.args, &p.env, &p.names, &p.libs, &LENT.lock().unwrap()] { text(&mut b, l); }
    let n = b.len() as u32 - 4;
    b[..4].copy_from_slice(&n.to_le_bytes());
    let (to, from) = (End::new()?, [End::new()?, End::new()?]);
    let mut c = Command::new(me);
    c.arg("--program").args(WITH.get().into_iter().flatten()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // with these it would write into the files of this process, or among what the program says
    for n in ["TINYDROID_PID", "TINYDROID_CPU", "TINYDROID_HEAP", "TINYDROID_WROTE"] { c.env_remove(n); }
    // (in tests: it looks at its memory, too, but does not say so among what the app reads)
    if std::env::var_os("TINYDROID_STRICT_HEAP").is_some() { c.env("TINYDROID_STRICT_HEAP", "still"); }
    let child = c.spawn().map_err(|_| 11)?;
    page::ours(&child);
    let mut r = Running { child, to, from };
    let (mut i, o, e) = (r.child.stdin.take().unwrap(), r.child.stdout.take().unwrap(), r.child.stderr.take().unwrap());
    // (that is little, and a pipe has room for it)
    i.write_all(&b).and_then(|_| i.flush()).map_err(|_| 11)?;
    if !page::lone(feed, (r.to.clone(), i)) || !page::lone(fetch, (r.from[0].clone(), o)) || !page::lone(fetch, (r.from[1].clone(), e)) { return Err(11); }
    Ok(Box::new(r))
}
impl Prog for Running {
    fn put(&mut self, b: &[u8]) -> Option<usize> { let mut s = self.to.s.lock().unwrap(); if s.end { return None; } let n = s.put(b); self.to.c.notify_all(); Some(n) }
    fn shut(&mut self) { self.to.end(); }
    fn get(&mut self, k: usize) -> Option<Vec<u8>> { let p = &self.from[k]; let mut s = p.s.lock().unwrap(); if s.n == 0 && s.end { return None; } let v = s.all(); p.c.notify_all(); Some(v) }
    fn leave(&mut self, k: usize) { self.from[k].end(); }
    fn code(&mut self) -> Option<i32> {
        let s = self.child.try_wait().ok().flatten()?;
        #[cfg(unix)]
        if let Some(k) = std::os::unix::process::ExitStatusExt::signal(&s) { return Some(128 + k); }
        Some(s.code().unwrap_or(255))
    }
}
impl Drop for Running { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); for p in [&self.to, &self.from[0], &self.from[1]] { let mut s = p.s.lock().unwrap(); (s.end, s.gone) = (true, true); drop(s); p.c.notify_all(); } } }

// ---- the other side ----
fn number(r: &mut impl Read) -> Option<usize> { let mut b = [0u8; 4]; r.read_exact(&mut b).ok()?; Some(u32::from_le_bytes(b) as usize) }
fn piece(r: &mut impl Read, n: usize) -> Option<Vec<u8>> { let mut v = vec![]; (r.take(n as u64).read_to_end(&mut v).ok()? == n).then_some(v) }
fn told(r: &mut impl Read) -> Option<(Program, Vec<String>)> {
    let n = number(r)?;
    let b = piece(r, n)?;
    let mut b = &b[..];
    let mut list = || -> Option<Vec<String>> { (0..number(&mut b)?).map(|_| { let n = number(&mut b)?; piece(&mut b, n).map(|v| String::from_utf8_lossy(&v).into_owned()) }).collect() };
    let mut first = list()?.into_iter();
    Some((Program { path: first.next()?, cwd: first.next()?, who: first.next()?, args: list()?, env: list()?, names: list()?, libs: list()? }, list()?))
}
/// Be the program: does not come back.
pub fn be(m: impl FnOnce(&[String]) -> Result<tinydroid_core::machine::Machine, String>) -> Result<(), String> {
    use tinydroid_core::vfs::{FKind, OpenFile};
    use std::{cell::RefCell, rc::Rc};
    let mut r = std::io::stdin();
    let (p, lent) = told(&mut r).ok_or("nobody says what to run")?;
    let mut m = m(&lent)?;
    *LENT.lock().unwrap() = lent;
    sock::door();
    let input = End::new().map_err(|_| "no memory")?;
    // (nothing is packed in this process, so this one may use the heap)
    fn hear(i: End) {
        let mut r = std::io::stdin();
        loop {
            match number(&mut r).and_then(|n| if n == 0 { Some(vec![]) } else { piece(&mut r, n) }) {
                None => std::process::exit(137),
                Some(b) if b.is_empty() => { i.end(); sock::stir(); }
                Some(b) => { let mut b = &b[..]; while !b.is_empty() { let mut s = i.s.lock().unwrap(); while s.n == FULL { s = i.c.wait(s).unwrap(); } b = &b[s.put(b)..]; drop(s); sock::stir(); } }
            }
        }
    }
    #[cfg(unix)]
    let parent = std::os::unix::process::parent_id();
    if !page::lone(hear, input.clone()) { return Err("no thread".into()); }
    let q: [Rc<RefCell<VecDeque<u8>>>; 3] = Default::default();
    for (k, q) in q.iter().enumerate() { let q = Some(q.clone()); m.vm.ext.files.fds[k] = Some(Rc::new(RefCell::new(OpenFile { kind: if k == 0 { FKind::Chan(q, None) } else { FKind::Chan(None, q) }, pos: 0, flags: (k > 0) as i32, path: String::new() }))); }
    let [i, o, e] = q;
    let (mut i, mut out) = (Some(i), [Some(o), Some(e)]);
    for n in p.names.chunks(2) { m.vm.ext.files.fs.name(&n[0], &n[1]); }
    for l in p.libs.chunks(2) { tinydroid_core::fw::os::show(&mut m.vm, &l[0], &l[1]); }
    // it sees what a program of that user sees
    if !p.who.is_empty() { let w = &m.vm.ext.files.watch; w.shell.set(true); if p.who == "shell" { m.vm.ext.app_uid = tinydroid_core::adb::SHELL as _; } else { *w.user.borrow_mut() = Some(p.who.clone()); } }
    tinydroid_core::a64::proc::program(&mut m.vm, &p)?;
    loop {
        let d = m.step(20_000_000);
        // `hear` does not see the end of the pipe as long as there is something in front of it that the program does not read
        #[cfg(unix)]
        if std::os::unix::process::parent_id() != parent { std::process::exit(137); }
        m.events();
        let mut moved = false;
        for (k, o) in out.iter_mut().enumerate() {
            let b: Vec<u8> = match o { Some(q) if !q.borrow().is_empty() => q.borrow_mut().drain(..).collect(), _ => continue };
            moved = true;
            let ok = if k == 0 { let mut w = std::io::stdout().lock(); w.write_all(&b).and_then(|_| w.flush()) } else { std::io::stderr().lock().write_all(&b) }.is_ok();
            if !ok { *o = None; }
        }
        if let Some(q) = &i { let mut s = input.s.lock().unwrap(); /* what the program does not read stays outside: whoever writes has to wait then */ if s.n > 0 && q.borrow().len() < FULL { q.borrow_mut().extend(s.all()); input.c.notify_all(); moved = true; } if s.end && s.n == 0 { drop(s); i = None; moved = true; } }
        if moved { m.vm.ext.files.stirred = true; if m.vm.exit_code.is_none() { continue; } }
        if let Some(c) = m.vm.exit_code { let _ = std::io::stdout().flush(); std::process::exit(c & 255); }
        if !tinydroid_core::a64::proc::lives(&mut m.vm) { std::process::exit(134); }
        if d > 0 { sock::rest(d.min(1_000_000_000)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Whatever is put in and taken out in pieces of any length comes out as it went in, also around the end of the ring
    #[test]
    fn ring() {
        let e = End::new().unwrap();
        let mut s = e.s.lock().unwrap();
        let (mut last, mut seed, mut want) = (0u8, 7u32, VecDeque::new());
        for _ in 0..4000 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let n = (seed >> 16) as usize % 40000;
            if seed & 1 << 20 != 0 {
                let b: Vec<u8> = (1..=n).map(|k| last.wrapping_add(k as u8)).collect();
                let m = s.put(&b);
                assert_eq!(m, n.min(FULL - want.len()));
                want.extend(&b[..m]);
                last = want.back().copied().unwrap_or(last);
            } else {
                let mut b = vec![0; n];
                let m = s.get(&mut b);
                assert_eq!(m, n.min(want.len()));
                assert!(b[..m].iter().copied().eq(want.drain(..m)));
            }
            assert_eq!(s.n, want.len());
        }
        assert!(s.all().into_iter().eq(want));
    }
}
