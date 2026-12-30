//! Files of caches stay in the memory of the system. Whatever a program hands to Windows with WriteFile is on the disk within seconds, also if the file
//! is marked as temporary, stays open or has lost its name. Pages that are changed by way of a view of the file are left alone as long as the view is
//! there and somebody looks at them now and then; after a hundred seconds without a look the system takes them away and writes them. (Measured on
//! Windows 11 24H2 with tests/windows/ssd.c and lama.c: of 48 MB 50 arrive on the disk in the one way, 0.3 within five minutes in the other.)
//!
//! So such files are written by way of views, which stay until the file goes. The system counts that as memory of files, not as ours.
use super::api::*;
use super::fs::{cut, errno, size, write_at};
/// Views of a file begin at multiples of this.
const BLOCK: u64 = 64 << 10;
/// Small pieces that come one after the other wait until there is so much of them: each time a file gets longer the disk makes a note of almost a kilobyte.
const LATE: usize = 128 << 10;
/// So often all of it is looked at, in ns. That takes 9 us for a megabyte.
pub const LOOK: u64 = 20_000_000_000;

/// Pages of a file from `from` to `to`, at `p`
struct View { p: usize, from: u64, to: u64 }
pub struct Kept { views: Vec<View>, /* bytes that the file has */ size: u64, /* what comes behind them and is not in the file yet */ late: Vec<u8>, /* since somebody closed it */ pub written: bool }
fn read(a: usize) { unsafe { (a as *const u8).read_volatile(); } }
impl Kept {
    pub fn new(h: H) -> Kept { Kept { views: vec![], size: size(h), late: vec![], written: false } }
    /// How long the file is for everybody who asks
    pub fn len(&self) -> u64 { self.size + self.late.len() as u64 }
    pub fn waits(&self) -> bool { !self.late.is_empty() }
    pub fn write(&mut self, h: H, off: u64, b: &[u8], at_once: bool) -> Result<(), i32> {
        self.written = true;
        if off == self.len() && b.len() < LATE {
            self.late.extend_from_slice(b);
            return if at_once || self.late.len() >= LATE { self.flush(h) } else { Ok(()) };
        }
        self.flush(h)?;
        self.put(h, off, b)
    }
    /// What waits goes into the file.
    pub fn flush(&mut self, h: H) -> Result<(), i32> { if self.late.is_empty() { return Ok(()); } let b = std::mem::take(&mut self.late); self.put(h, self.size, &b) }
    fn put(&mut self, h: H, off: u64, b: &[u8]) -> Result<(), i32> {
        let end = off + b.len() as u64;
        // (somebody who had the file open before it came into a cache may have written to it, too)
        if end > self.size { self.size = size(h); if end > self.size { cut(h, end).map_err(errno)?; self.size = end; } }
        let mut at = off;
        while at < end {
            let i = match self.views.iter().rposition(|v| v.from <= at && at < v.to) { Some(i) => i, None => match self.show(h, at, end) { Ok(i) => i, /* a disk that cannot be seen like that */ Err(_) => return write_at(h, at, &b[(at - off) as usize..]).map(|_| ()) } };
            let v = &self.views[i];
            let n = (v.to.min(end) - at) as usize;
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr().add((at - off) as usize), (v.p + (at - v.from) as usize) as *mut u8, n); }
            at += n as u64;
        }
        Ok(())
    }
    /// A view from the block with `at` in it on: up to `end`, or to the end of the block if the file is that long
    fn show(&mut self, h: H, at: u64, end: u64) -> Result<usize, i32> {
        let from = at & !(BLOCK - 1);
        let next = self.views.iter().map(|v| v.from).filter(|f| *f > at).min().unwrap_or(u64::MAX);
        let to = end.max(from + BLOCK).min(next).min(self.size);
        let p = super::mem::view(h, from, (to - from) as usize, true)?;
        let to = (to + 4095) & !4095;
        // one of the time when the file was shorter goes: its pages are in the new one before that, so at no moment does nobody need them
        self.views.retain(|v| {
            if v.from < from || v.to > to { return true; }
            let mut a = v.from;
            while a < v.to { read(p + (a - from) as usize); a += 4096; }
            unsafe { UnmapViewOfFile(v.p); }
            false
        });
        self.views.push(View { p, from, to });
        Ok(self.views.len() - 1)
    }
    /// Make the file shorter or longer; `f` does it. No file gets shorter as long as it is seen anywhere.
    pub fn cut(&mut self, h: H, len: u64, f: impl FnOnce() -> Result<(), i32>) -> Result<(), i32> {
        if len < self.size { self.late.clear(); } else { self.flush(h)?; }
        let v: Vec<(u64, u64)> = if len < self.size { self.views.iter().map(|v| (v.from, v.to)).collect() } else { vec![] };
        if len < self.size { self.hide(); }
        let r = f();
        self.size = size(h);
        self.written = true;
        // what is left of it stays in memory
        for (a, b) in v { if a < self.size && !self.views.iter().any(|v| v.from <= a && a < v.to) { if let Ok(i) = self.show(h, a, b.min(self.size)) { self.views[i].look(); } } }
        r
    }
    fn hide(&mut self) { for v in self.views.drain(..) { unsafe { UnmapViewOfFile(v.p); } } }
    /// The file is about to go, and nobody needs what was in it.
    pub fn forget(&mut self) { self.late = vec![]; self.hide(); }
    /// Look at all of it.
    pub fn look(&self) { for v in &self.views { v.look(); } }
}
impl View { fn look(&self) { let mut a = self.p; while a < self.p + (self.to - self.from) as usize { read(a); a += 4096; } } }
impl Drop for Kept { fn drop(&mut self) { self.hide(); } }
