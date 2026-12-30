//! What the device plays goes to the sound server of the desktop, through its own player: that way each app has its own volume there, with its name. (ProtOS)
use std::io::Write;
use std::os::fd::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Nobody waits for it, and little of it is on its way.
fn still(f: i32) { unsafe { let n = libc::fcntl(f, libc::F_GETFL); libc::fcntl(f, libc::F_SETFL, n | libc::O_NONBLOCK); libc::fcntl(f, libc::F_SETPIPE_SZ, 32768); } }
pub struct Ears { name: String, id: String, c: Option<Child>, /* somebody outside plays it */ far: bool, last: Instant, rest: Vec<u8>, bad: Option<Instant> }
impl Ears {
    pub fn new(name: &str, id: &str) -> Ears { Ears { name: name.into(), id: id.into(), c: None, far: false, last: Instant::now(), rest: vec![], bad: None } }
    fn begin(&mut self) -> bool {
        if self.c.is_some() || self.far { return true; }
        if let Some(f) = super::tell::sound() { still(f.as_raw_fd()); self.far = super::tell::say("sound", "1"); return self.far; }
        // no sound on this computer: do not try again and again
        if self.bad.is_some_and(|b| b.elapsed() < Duration::from_secs(10)) { return false; }
        let c = Command::new("pacat").args(["--playback", "--raw", "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=60"])
            .args([format!("--client-name={}", self.name), format!("--stream-name={}", self.name), format!("--property=application.id={}", self.id), format!("--property=application.icon_name={}", self.id)])
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        match c {
            Ok(c) => { if let Some(i) = &c.stdin { still(i.as_raw_fd()); } self.c = Some(c); true }
            Err(e) => { eprintln!("no sound: {e}"); self.bad = Some(Instant::now()); false }
        }
    }
    fn end(&mut self) { if std::mem::take(&mut self.far) { super::tell::say("sound", "0"); } if let Some(mut c) = self.c.take() { drop(c.stdin.take()); std::thread::spawn(move || { let _ = c.wait(); }); } self.rest.clear(); }
    /// 48 kHz, left and right in turn. What does not fit is late, and nobody wants to hear it.
    pub fn play(&mut self, pcm: &[i16]) {
        if pcm.iter().any(|x| *x != 0) { self.last = Instant::now(); } else if self.c.is_none() && !self.far { return; }
        if !self.begin() { return; }
        if self.rest.len() < 48000 { self.rest.extend(pcm.iter().flat_map(|x| x.to_le_bytes())); }
        self.push();
    }
    fn push(&mut self) {
        let mut far = super::tell::sound();
        let i: &mut dyn Write = match (self.far, &mut far, &mut self.c) { (true, Some(f), _) => f, (_, _, Some(c)) => match &mut c.stdin { Some(i) => i, None => return }, _ => return };
        // (whole samples only: four bytes)
        while self.rest.len() >= 4 {
            let n = self.rest.len() & !3;
            match i.write(&self.rest[..n]) { Ok(k) if k > 0 => { self.rest.drain(..k); } Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return, _ => { self.end(); self.bad = Some(Instant::now()); return; } }
        }
    }
    /// Nobody plays any more: the sound server need not know this app, and the computer may sleep.
    pub fn look(&mut self) { self.push(); if (self.c.is_some() || self.far) && self.last.elapsed() > Duration::from_secs(3) { self.end(); } }
}
