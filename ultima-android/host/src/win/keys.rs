//! A console window for a program that has none.
use super::api::*;
use std::sync::mpsc::{channel, Receiver};

pub struct Keys { r: Receiver<Vec<u8>>, out: H }
#[link(name = "kernel32")]
extern "system" {
    fn AllocConsole() -> i32;
    fn FreeConsole() -> i32;
    fn SetConsoleTitleW(s: *const u16) -> i32;
    fn SetConsoleMode(h: H, m: u32) -> i32;
    fn ReadConsoleW(h: H, b: *mut u16, n: u32, r: *mut u32, c: usize) -> i32;
    fn WriteConsoleW(h: H, b: *const u16, n: u32, w: *mut u32, c: usize) -> i32;
}
#[link(name = "user32")]
extern "system" { fn GetWindowThreadProcessId(w: H, pid: *mut u32) -> u32; }
impl Keys {
    /// `from`: the window of the process before this one, which has the console already.
    pub fn open(from: isize) -> Option<Keys> {
        unsafe {
            let mut pid = 0;
            if from != 0 { GetWindowThreadProcessId(from, &mut pid); }
            // with a console, Windows changes where messages go: they belong into the log
            let log = [-11i32 as u32, -12i32 as u32].map(|k| (k, GetStdHandle(k)));
            if pid == 0 || AttachConsole(pid) == 0 {
                if AllocConsole() == 0 { return None; }
                SetConsoleTitleW(wide("Tinydroid console").as_ptr());
            }
            for (k, h) in log { SetStdHandle(k, h); }
            let f = |n: &str| CreateFileW(wide(n).as_ptr(), 0xc000_0000, 3, 0, 3, 0, 0);
            let (i, out) = (f("CONIN$"), f("CONOUT$"));
            if i == BAD || out == BAD { return None; }
            // keys one by one, arrows as terminals send them; colours and moves of the cursor in the output
            if SetConsoleMode(i, 0x280) == 0 { SetConsoleMode(i, 0x80); }
            if SetConsoleMode(out, 7) == 0 { SetConsoleMode(out, 3); }
            let (s, r) = channel();
            let _ = std::thread::Builder::new().stack_size(64 << 10).spawn(move || {
                let mut high = None;
                loop {
                    let mut b = [0u16; 64];
                    let mut n = 0;
                    if ReadConsoleW(i, b.as_mut_ptr(), 64, &mut n, 0) == 0 || n == 0 { break; }
                    let mut v: Vec<u16> = high.take().into_iter().collect();
                    v.extend(&b[..n as usize]);
                    if v.last().is_some_and(|c| (0xd800..0xdc00).contains(c)) { high = v.pop(); }
                    if s.send(String::from_utf16_lossy(&v).into_bytes()).is_err() { break; }
                    super::window::wake();
                }
            });
            Some(Keys { r, out })
        }
    }
    pub fn read(&mut self) -> Option<Vec<u8>> { self.r.try_recv().ok() }
    pub fn say(&self, b: &[u8]) { let v: Vec<u16> = String::from_utf8_lossy(b).encode_utf16().collect(); for c in v.chunks(4096) { let mut n = 0; unsafe { WriteConsoleW(self.out, c.as_ptr(), c.len() as u32, &mut n, 0); } } }
    /// It stays open as long as the next process has it.
    pub fn rest(&mut self) { }
    pub fn close(&mut self) { unsafe { FreeConsole(); } }
}
