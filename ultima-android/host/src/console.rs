//! The console: a shell of the device for whoever sits at this computer. On Linux it is the terminal the program was
//! started in, on Windows a window of its own. The shell itself is the one that adb gets (tinydroid_core::adb).
use tinydroid_core::machine::Machine;

pub struct Talk { c: tinydroid_core::adb::Console, k: Keys, over: bool }
impl Talk {
    pub fn new(m: &mut Machine, from: isize) -> Option<Talk> {
        let k = Keys::open(from)?;
        if m.vm.ext.adb.is_none() { crate::adb::on(m); }
        if from == 0 && std::env::args().all(|a| a != "--open") { k.say(format!("Tinydroid's console. Type {} for a list of commands, exit to close the console.\r\n", tinydroid_core::adb::HELP).as_bytes()); }
        Some(Talk { c: Default::default(), k, over: false })
    }
    /// Keys in, text out. Returns how long the loop may sleep, in ns.
    pub fn pump(&mut self, m: &mut Machine) -> u64 {
        if self.over { return u64::MAX; }
        while let Some(b) = self.k.read() { self.c.feed(&b); }
        let (d, out, over) = self.c.run(m);
        if !out.is_empty() { self.k.say(&out); }
        if over { self.over = true; self.k.close(); }
        d
    }
    /// The console belongs to the next process now, or to nobody.
    pub fn leave(&mut self) { if !self.over { self.k.rest(); } }
    #[cfg(unix)]
    pub fn sock(&self) -> Option<(crate::os::sock::Sock, bool)> { if self.over || self.k.end { None } else { Some((0, false)) } }
}

#[cfg(unix)]
struct Keys { old: Option<libc::termios>, end: bool }
#[cfg(unix)]
impl Keys {
    fn open(_: isize) -> Option<Keys> {
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            // from a file or a pipe commands come as they are
            if libc::tcgetattr(0, &mut t) != 0 { return Some(Keys { old: None, end: false }); }
            let old = t;
            t.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            t.c_iflag &= !(libc::ICRNL | libc::IXON);
            libc::tcsetattr(0, libc::TCSANOW, &t);
            Some(Keys { old: Some(old), end: false })
        }
    }
    fn read(&mut self) -> Option<Vec<u8>> {
        let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        if self.end || unsafe { libc::poll(&mut p, 1, 0) } <= 0 { return None; }
        let mut b = vec![0u8; 1024];
        let n = unsafe { libc::read(0, b.as_mut_ptr() as *mut _, b.len()) };
        if n <= 0 { self.end = true; return None; }
        b.truncate(n as usize);
        Some(b)
    }
    fn say(&self, b: &[u8]) { use std::io::Write; let mut o = std::io::stdout(); let _ = o.write_all(b); let _ = o.flush(); }
    fn rest(&mut self) { if let Some(t) = &self.old { unsafe { libc::tcsetattr(0, libc::TCSANOW, t); } } }
    fn close(&mut self) { self.rest(); self.say(b"\r\n"); }
}
#[cfg(windows)]
use crate::os::keys::Keys;
