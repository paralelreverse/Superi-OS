//! Terminals (/dev/ptmx, /dev/pts). Whoever has the master is the screen and the keyboard, whoever has the other end is the program behind it. In between is what the
//! kernel does: it collects lines, shows what is typed, and says how large the window is. Our shell edits its lines itself, so with that one the keys go through as they are.
use crate::adb::Pipe;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What `termios` begins with on ARM64: four words of flags, the line discipline, 19 keys
const SIZE: usize = 36;
const IFLAG: usize = 0;
const OFLAG: usize = 4;
const LFLAG: usize = 12;
const ICRNL: u32 = 0o400;
const OPOST_ONLCR: u32 = 5;
const ISIG: u32 = 1;
const ICANON: u32 = 2;
const ECHO: u32 = 8;
/// Where the keys are: interrupt, quit, erase, kill, end
const KEYS: usize = 17;

pub struct Pty {
    pub n: u32, pub inp: Rc<Pipe>, pub out: Rc<Pipe>,
    /// Our shell is at the other end.
    pub shell: Cell<bool>,
    set: RefCell<[u8; SIZE]>, pub size: Cell<[u16; 4]>, line: RefCell<Vec<u8>>, /* somebody has typed the key for the end */ end: Cell<bool>, /* somebody has pressed the key that ends programs */ pub hit: Cell<bool>,
    masters: Cell<u32>, slaves: Cell<u32>, used: Cell<bool>,
}
/// An end of it. It counts for as long as somebody has it open.
pub struct End { pub p: Rc<Pty>, pub master: bool }
impl End { pub fn new(p: &Rc<Pty>, master: bool) -> End { let c = if master { &p.masters } else { p.used.set(true); &p.slaves }; c.set(c.get() + 1); End { p: p.clone(), master } } }
impl Drop for End {
    fn drop(&mut self) {
        let c = if self.master { &self.p.masters } else { &self.p.slaves };
        c.set(c.get() - 1);
        if self.master && c.get() == 0 { self.p.inp.shut.set(true); self.p.out.gone.set(true); }
    }
}
impl Pty {
    pub fn new(n: u32) -> Rc<Pty> {
        let mut t = [0u8; SIZE];
        for (at, v) in [(IFLAG, ICRNL | 0o2000), (OFLAG, OPOST_ONLCR), (8, 0o277), (LFLAG, 0o100000 | 0o1000 | 0o4000 | ISIG | ICANON | ECHO | 0o20 | 0o40)] { t[at..at + 4].copy_from_slice(&v.to_le_bytes()); }
        t[KEYS..].copy_from_slice(&[3, 28, 127, 21, 4, 0, 1, 0, 17, 19, 26, 0, 18, 15, 23, 22, 0, 0, 0]);
        Rc::new(Pty { n, inp: Default::default(), out: Default::default(), shell: Cell::new(false), set: RefCell::new(t), size: Default::default(), line: Default::default(), end: Cell::new(false), hit: Cell::new(false), masters: Cell::new(0), slaves: Cell::new(0), used: Cell::new(false) })
    }
    fn flag(&self, at: usize, f: u32) -> bool { let s = self.set.borrow(); u32::from_le_bytes([s[at], s[at + 1], s[at + 2], s[at + 3]]) & f != 0 }
    /// What a program writes: a new line begins on the left.
    fn show(&self, b: &[u8]) { let nl = self.flag(OFLAG, 4) && self.flag(OFLAG, 1); let mut q = self.out.q.borrow_mut(); for &c in b { if c == b'\n' && nl { q.push_back(b'\r'); } q.push_back(c); } }
    /// Keys. The shell gets what was typed before it was there, too.
    fn keys(&self, b: &[u8]) {
        if self.shell.get() { let mut q = self.inp.q.borrow_mut(); q.extend(self.line.borrow_mut().drain(..)); q.extend(b); return; }
        let (canon, echo, sig, cr) = (self.flag(LFLAG, ICANON), self.flag(LFLAG, ECHO), self.flag(LFLAG, ISIG), self.flag(IFLAG, ICRNL));
        let k: [u8; 5] = self.set.borrow()[KEYS..KEYS + 5].try_into().unwrap();
        let mut line = self.line.borrow_mut();
        for &c in b {
            let c = if c == b'\r' && cr { b'\n' } else { c };
            if c != 0 && sig && (c == k[0] || c == k[1]) { line.clear(); if echo { self.show(if c == k[0] { b"^C" } else { b"^\\" }); } self.hit.set(true); continue; }
            if !canon { if echo { self.show(&[c]); } self.inp.q.borrow_mut().push_back(c); continue; }
            if c == k[2] || c == 8 { if line.pop().is_some() { while line.last().is_some_and(|x| x & 0xc0 == 0x80) { line.pop(); } if echo { self.show(b"\x08 \x08"); } } continue; }
            if c == k[3] { line.clear(); if echo { self.show(b"\r\x1b[K"); } continue; }
            if c == k[4] { if line.is_empty() { self.end.set(true); } else { self.inp.q.borrow_mut().extend(line.drain(..)); } continue; }
            line.push(c);
            if echo { self.show(&[c]); }
            if c == b'\n' { self.inp.q.borrow_mut().extend(line.drain(..)); }
        }
    }
}
impl End {
    pub fn readable(&self) -> bool { if self.master { !self.p.out.q.borrow().is_empty() || self.over() } else { !self.p.inp.q.borrow().is_empty() || self.p.end.get() || self.p.inp.shut.get() } }
    /// The program behind it is gone.
    pub fn over(&self) -> bool { self.master && self.p.used.get() && self.p.slaves.get() == 0 }
    pub fn room(&self) -> bool { (if self.master { &self.p.inp } else { &self.p.out }).q.borrow().len() < crate::adb::ROOM }
    /// None: nothing yet. 5: the other side has hung up.
    pub fn read(&self, b: &mut [u8]) -> Result<Option<usize>, i32> {
        let mut q = (if self.master { &self.p.out } else { &self.p.inp }).q.borrow_mut();
        if q.is_empty() { return if self.over() { Err(5) } else if !self.master && (self.p.end.take() || self.p.inp.shut.get()) { Ok(Some(0)) } else { Ok(None) }; }
        // one line at a time, if lines are what the program wants
        let n = if !self.master && self.p.flag(LFLAG, ICANON) { q.iter().position(|c| *c == b'\n').map_or(q.len(), |i| i + 1) } else { q.len() }.min(b.len());
        for (x, c) in b.iter_mut().zip(q.drain(..n)) { *x = c; }
        Ok(Some(n))
    }
    pub fn write(&self, b: &[u8]) -> Result<usize, i32> {
        if !self.master && self.p.masters.get() == 0 { return Err(5); }
        if !self.room() { return Err(11); }
        let b = &b[..b.len().min(crate::adb::ROOM)];
        if self.master { self.p.keys(b); } else { self.p.show(b); }
        Ok(b.len())
    }
    /// ioctl; `p` leads to what is asked for
    pub fn ioctl(&self, req: u64, p: u64) -> i64 {
        let at = |n: usize| unsafe { std::slice::from_raw_parts_mut(p as usize as *mut u8, n) };
        match req {
            0x5401 => { at(SIZE).copy_from_slice(&*self.p.set.borrow()); 0 }
            0x5402..=0x5404 => { self.p.set.borrow_mut().copy_from_slice(at(SIZE)); if req == 0x5404 { self.p.inp.q.borrow_mut().clear(); } 0 }
            0x540b => { if p != 1 { self.p.inp.q.borrow_mut().clear(); } if p != 0 { self.p.out.q.borrow_mut().clear(); } 0 }
            0x5413 => { for (b, v) in at(8).chunks_mut(2).zip(self.p.size.get()) { b.copy_from_slice(&v.to_ne_bytes()); } 0 }
            0x5414 => { let mut s = [0; 4]; for (b, v) in at(8).chunks(2).zip(&mut s) { *v = u16::from_ne_bytes([b[0], b[1]]); } self.p.size.set(s); 0 }
            0x8004_5430 if self.master => { at(4).copy_from_slice(&self.p.n.to_ne_bytes()); 0 }
            0x4004_5431 if self.master => 0,
            // whose terminal it is, and which program is in front: there is one
            0x540e | 0x5410 | 0x5422 | 0x540a | 0x5409 => 0,
            0x540f | 0x5429 => { at(4).copy_from_slice(&4321u32.to_ne_bytes()); 0 }
            0x541b => { at(4).copy_from_slice(&((if self.master { &self.p.out } else { &self.p.inp }).q.borrow().len() as u32).to_ne_bytes()); 0 }
            _ => -25,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lines() {
        let p = Pty::new(0);
        let (m, s) = (End::new(&p, true), End::new(&p, false));
        let mut b = [0u8; 64];
        assert_eq!(m.write(b"ab\x7fc"), Ok(4));
        assert_eq!(s.read(&mut b), Ok(None));
        assert_eq!(m.write(b"\rnext\n"), Ok(6));
        assert_eq!(s.read(&mut b), Ok(Some(3)));
        assert_eq!(&b[..3], b"ac\n");
        assert_eq!(s.read(&mut b), Ok(Some(5)));
        let n = m.read(&mut b).unwrap().unwrap();
        assert_eq!(&b[..n], b"ab\x08 \x08c\r\nnext\r\n");
        m.write(b"\x04").unwrap();
        assert_eq!(s.read(&mut b), Ok(Some(0)));
        assert_eq!(s.read(&mut b), Ok(None));
        m.write(b"half\x03").unwrap();
        assert!(p.hit.take() && !s.readable());
        drop(s);
        let n = m.read(&mut b).unwrap().unwrap();
        assert_eq!(&b[..n], b"half^C");
        assert_eq!(m.read(&mut b), Err(5));
    }
}
