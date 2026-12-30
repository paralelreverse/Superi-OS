//! Sockets of the machine we run on. Nothing here ever blocks: a call that
//! cannot finish answers EAGAIN or EINPROGRESS and the green thread tries again.
use crate::os::sock::{self, Sock};
use tinydroid_core::vfs::{v4, WLAN};
use std::collections::{HashMap, VecDeque};

const EAGAIN: i32 = 11;
const EINPROGRESS: i32 = 115;
#[derive(PartialEq, Clone, Copy, Debug)]
enum St { New, Connecting, Asking(usize), Open, Dead(i32) }
struct S { fd: Sock, udp: bool, st: St, to: (Vec<u8>, u16), req: Vec<u8>, ans: Vec<u8>, /* datagrams: its address within the device, may others have it too, and what came from there */ at: Option<At>, share: bool, mail: VecDeque<(At, Vec<u8>)>, /* and the socket of the computer is connected, too */ out: bool }
type At = ([u8; 4], u16);
/// Datagrams that nobody fetches are lost, as with a kernel that has no room for more
const ROOM: usize = 212_992;
/// The computer, as it is called in the emulator of Android Studio: apps under development have this address of their server in their settings. 127.0.0.1 is the
/// device itself, and nothing of the computer can be reached there (`adb reverse` makes an exception: tinydroid_core::adb).
const COMPUTER: [u8; 4] = [10, 0, 2, 2];
/// A name server that runs on the computer, which most Linux systems have. Its own address begins with 127, too, so it gets the one of the name server in that emulator.
const NAMES: [u8; 4] = [10, 0, 2, 3];
/// Where that is on the network of the computer, and how somebody is called who comes from there. `asks`: that name server
fn outside(ip: [u8; 4], asks: Option<[u8; 4]>) -> [u8; 4] { match ip { COMPUTER => [127, 0, 0, 1], NAMES => asks.unwrap_or(ip), _ => ip } }
fn inside(from: At, asks: Option<[u8; 4]>) -> [u8; 4] { if from.0[0] != 127 { from.0 } else if from.1 == 53 && asks == Some(from.0) { NAMES } else { COMPUTER } }
/// Is that an address of the device itself?
fn here(ip: [u8; 4]) -> bool { ip[0] == 127 || ip == [0; 4] || ip == WLAN }
type Answers = std::sync::Arc<std::sync::Mutex<HashMap<String, Option<Vec<Vec<u8>>>>>>;
/// With a proxy, names stay names: each one gets an address of its own from
/// 198.18.0.0/15, and the proxy is asked for the name behind it.
#[derive(Default)]
pub struct Net { /* something has come from within the device */ pub rang: bool, pub on: bool, pub proxy: Option<(String, u16)>, s: Vec<Option<S>>, names: Vec<String>, dns: Answers, /* the name server on this computer */ asks: Option<[u8; 4]>, /* the last traffic */ at: Option<std::time::Instant>, /* bytes and packets that came, bytes and packets that went */ pub count: [u64; 4] }
impl Net {
    pub fn new(on: bool, proxy: Option<String>) -> Net {
        let proxy = proxy.and_then(|p| { let p = p.trim_start_matches("http://").trim_end_matches('/'); let (h, n) = p.rsplit_once(':')?; Some((h.rsplit('@').next()?.to_string(), n.parse().ok()?)) });
        Net { on, proxy, ..Default::default() }
    }
    pub fn resolve(&mut self, h: &str) -> Result<Vec<Vec<u8>>, i32> {
        if h == "localhost" { return Ok(vec![vec![127, 0, 0, 1]]); }
        if !self.on { return Err(2); }
        self.busy();
        if self.proxy.is_some() { let i = self.names.iter().position(|n| n == h).unwrap_or_else(|| { self.names.push(h.into()); self.names.len() - 1 }) + 1; return Ok(vec![vec![198, 18, (i >> 8) as u8, i as u8]]); }
        sock::answers();
        let mut d = self.dns.lock().unwrap();
        match d.get(h) {
            Some(Some(v)) => { let v = v.clone(); d.remove(h); if v.is_empty() { Err(2) } else { Ok(v) } }
            Some(None) => Err(EAGAIN),
            // the answer may come at once, and wants to write down what it is
            None => { d.insert(h.into(), None); drop(d); let (n, t) = (h.to_string(), self.dns.clone()); sock::lookup(h, move |r| { t.lock().unwrap().insert(n, Some(r)); }); Err(EAGAIN) }
        }
    }
    /// Whom the computer asks for names. (With a proxy nobody here asks for any.)
    pub fn servers(&mut self) -> String {
        if !self.on || self.proxy.is_some() { return String::new(); }
        let mut l = sock::resolvers();
        self.asks = l.iter().copied().find(|a| a[0] == 127);
        for a in &mut l { if a[0] == 127 { *a = NAMES; } }
        l.dedup();
        l.iter().map(|a| std::net::Ipv4Addr::from(*a).to_string()).collect::<Vec<_>>().join(",")
    }
    fn way(&mut self, ip: [u8; 4]) -> [u8; 4] { if ip == NAMES && self.asks.is_none() { self.servers(); } outside(ip, self.asks) }
    pub fn socket(&mut self, ty: i32) -> Result<i32, i32> {
        let udp = ty & 15 == 2;
        let fd = sock::open(udp)?;
        let s = S { fd, udp, st: St::New, to: (vec![0; 4], 0), req: vec![], ans: vec![], at: None, share: false, mail: VecDeque::new(), out: false };
        let i = self.s.iter().position(|x| x.is_none()).unwrap_or_else(|| { self.s.push(None); self.s.len() - 1 });
        self.s[i] = Some(s);
        Ok(i as i32)
    }
    /// How long ago the last traffic was, in ns
    pub fn quiet(&self) -> u64 { self.at.map_or(u64::MAX, |t| t.elapsed().as_nanos() as u64) }
    fn busy(&mut self) { self.at = Some(std::time::Instant::now()); }
    fn s(&mut self, h: i32) -> Result<&mut S, i32> { self.s.get_mut(h as usize).and_then(|x| x.as_mut()).ok_or(9) }
    /// No address: a socket for datagrams is not connected any more
    pub fn connect(&mut self, h: i32, ip: &[u8], port: u16) -> Result<(), i32> {
        if ip.is_empty() { let s = self.s(h)?; if s.udp { s.st = St::New; s.req.clear(); s.part(); } return Ok(()); }
        let ip = v4(ip).ok_or(101)?;
        // somebody in the device
        if let Some(to) = self.near(h, Some((&ip, port))) { self.known(h)?; let s = self.s(h)?; s.part(); (s.to, s.st) = ((to.0.to_vec(), to.1), St::Open); return Ok(()); }
        // nobody in the device: a datagram goes nowhere, and a connection is refused. (The socket has an address from then on)
        if here(ip) { if !self.s(h)?.udp { return Err(111); } self.known(h)?; let s = self.s(h)?; s.part(); (s.to, s.st) = ((ip.to_vec(), port), St::Open); return Ok(()); }
        // without the internet it is as on a phone in the airplane: there are sockets, and nothing can be reached
        if !self.on { return Err(101); }
        let name = if ip[..2] == [198, 18] { self.names.get(((ip[2] as usize) << 8 | ip[3] as usize).wrapping_sub(1)).cloned() } else { None };
        let proxy = self.proxy.clone();
        self.busy();
        if self.s(h)?.udp { self.known(h)?; }
        let there = self.way(ip);
        let s = self.s(h)?;
        // a socket for datagrams may choose another one at any time
        if s.udp { s.st = St::New; }
        if s.st == St::New {
            s.to = (ip.to_vec(), port);
            let ip = there;
            let a = match (&proxy, &name) {
                (Some(_), None) if s.udp => return Err(101),
                (Some((p, n)), _) if ip != [127, 0, 0, 1] => { let to = name.unwrap_or_else(|| format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])); s.req = format!("CONNECT {to}:{port} HTTP/1.1\r\nHost: {to}:{port}\r\n\r\n").into_bytes(); (sock::resolve(p).first().and_then(|a| v4(a)).ok_or(101)?, *n) }
                _ => (ip, port),
            };
            s.out = s.udp;
            match sock::connect(s.fd, a) { Ok(_) => s.st = if s.req.is_empty() { St::Open } else { St::Asking(0) }, Err(EINPROGRESS) => s.st = St::Connecting, Err(e) => { s.st = St::Dead(e); return Err(e); } }
        }
        s.go();
        match s.st { St::Open => Ok(()), St::Dead(e) => Err(e), _ => Err(EINPROGRESS) }
    }
    pub fn send(&mut self, h: i32, b: &[u8], to: Option<(&[u8], u16)>) -> Result<usize, i32> {
        let n = self.put(h, b, to)?;
        self.count[2] += n as u64; self.count[3] += n.div_ceil(1400) as u64;
        Ok(n)
    }
    fn put(&mut self, h: i32, b: &[u8], to: Option<(&[u8], u16)>) -> Result<usize, i32> {
        if let Some(to) = self.near(h, to) { return self.post(h, b, to); }
        let on = self.on;
        let s = self.s(h)?;
        let udp = s.udp;
        let at = match to { Some((ip, p)) if s.udp => Some((v4(ip).ok_or(101)?, p)), None if s.udp && s.st == St::Open => v4(&s.to.0).map(|ip| (ip, s.to.1)), _ => None };
        if at.is_some_and(|a| here(a.0)) { return Ok(b.len()); }
        if !on { return Err(101); }
        self.busy();
        // others in the device can answer to it, too
        if udp { self.known(h)?; }
        if let (Some(_), Some((ip, p))) = (to, at) { let to = (self.way(ip), p); return sock::send_to(self.s(h)?.fd, b, to); }
        let s = self.s(h)?;
        s.go();
        match s.st { St::Open => sock::send(s.fd, b), St::Dead(e) => Err(e), St::New => Err(107), _ => Err(EAGAIN) }
    }
    pub fn recv(&mut self, h: i32, b: &mut [u8], peek: bool) -> Result<(usize, Option<(Vec<u8>, u16)>), i32> {
        let asks = self.asks;
        let s = self.s(h)?;
        if let Some((from, d)) = if peek { s.mail.front().cloned() } else { s.mail.pop_front() } { let n = d.len().min(b.len()); b[..n].copy_from_slice(&d[..n]); return Ok((n, Some((from.0.to_vec(), from.1)))); }
        s.go();
        if !s.udp { match s.st { St::Open => {} St::Dead(e) => return Err(e), St::New => return Err(107), _ => return Err(EAGAIN) } }
        let (n, a) = sock::recv(s.fd, b, peek)?;
        let from = if s.udp { Some((inside(a, asks).to_vec(), a.1)) } else { None };
        self.busy();
        if !peek { self.count[0] += n as u64; self.count[1] += n.div_ceil(1400) as u64; }
        Ok((n, from))
    }
    pub fn poll(&mut self, h: i32) -> u16 {
        let s = match self.s(h) { Ok(s) => s, Err(_) => return 0x20 };
        s.go();
        match s.st { St::Dead(_) => return 0x1d, St::New if !s.udp => return 0x14, St::Connecting | St::Asking(_) => return 0, _ => {} }
        sock::ready(s.fd) | !s.mail.is_empty() as u16
    }
    pub fn error(&mut self, h: i32) -> i32 { match self.s(h) { Ok(S { st: St::Dead(e), .. }) => *e, Ok(_) => 0, Err(e) => e } }
    pub fn avail(&mut self, h: i32) -> usize { match self.s(h) { Ok(s) => { if let Some(m) = s.mail.front() { return m.1.len(); } s.go(); if s.udp || s.st == St::Open { sock::avail(s.fd) } else { 0 } } Err(_) => 0 } }
    pub fn udp(&mut self, h: i32) -> bool { self.s(h).map_or(false, |s| s.udp) }
    pub fn name(&mut self, h: i32, peer: bool) -> Option<(Vec<u8>, u16)> {
        let s = self.s(h).ok()?;
        if peer { return if s.st == St::Open { Some(s.to.clone()) } else { None }; }
        if let Some(a) = s.at { let ip = if s.st == St::Open && a.0 == [0; 4] { if s.to.0[0] == 127 { [127, 0, 0, 1] } else { WLAN } } else { a.0 }; return Some((ip.to_vec(), a.1)); }
        let a = sock::name(s.fd);
        // on its way to the computer it is the device
        Some((if a.0[0] == 127 { WLAN } else { a.0 }.to_vec(), a.1))
    }
    // ---- datagrams within the device: apps that are their own server (games, casting). Nothing of that is seen on the network of the computer. ----
    pub fn share(&mut self, h: i32) { if let Ok(s) = self.s(h) { s.share = true; } }
    pub fn bind(&mut self, h: i32, ip: &[u8], port: u16) -> Result<(), i32> {
        let ip = v4(ip).ok_or(99)?;
        let s = self.s(h)?;
        if s.at.is_some() { return Err(22); }
        let share = s.share;
        let taken = |n: &Net, p: u16, all: bool| n.s.iter().flatten().any(|s| s.at.is_some_and(|a| a.1 == p && (all || !(share && s.share) && (a.0 == ip || a.0 == [0; 4] || ip == [0; 4]))));
        let port = if port != 0 { if taken(self, port, false) { return Err(98); } port } else {
            let from = 32768 + (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.subsec_nanos()) >> 8) % 28000;
            (0..28000).map(|k| (32768 + (from - 32768 + k) % 28000) as u16).find(|p| !taken(self, *p, true)).ok_or(98)?
        };
        self.s(h)?.at = Some((ip, port));
        Ok(())
    }
    /// Whoever sends something has an address
    fn known(&mut self, h: i32) -> Result<At, i32> { if self.s(h)?.at.is_none() { self.bind(h, &[0; 4], 0)?; } Ok(self.s(h)?.at.unwrap()) }
    /// The address, if it is one where somebody in the device listens. None given: the one it is connected with
    fn near(&mut self, h: i32, to: Option<(&[u8], u16)>) -> Option<At> {
        let s = self.s(h).ok()?;
        if !s.udp { return None; }
        let to = match to { Some((ip, p)) => (v4(ip)?, p), None if s.st == St::Open => (v4(&s.to.0)?, s.to.1), None => return None };
        if !here(to.0) { return None; }
        let to = if to.0 == [0; 4] { ([127, 0, 0, 1], to.1) } else { to };
        self.box_of(to).map(|_| to)
    }
    fn box_of(&self, to: At) -> Option<usize> { self.s.iter().rposition(|s| s.as_ref().is_some_and(|s| s.at.is_some_and(|a| a.1 == to.1 && (a.0 == to.0 || a.0 == [0; 4])))) }
    fn post(&mut self, h: i32, b: &[u8], to: At) -> Result<usize, i32> {
        if b.len() > 65507 { return Err(90); }
        let from = self.known(h)?;
        let from = (if from.0 == [0; 4] { to.0 } else { from.0 }, from.1);
        let Some(s) = self.box_of(to).and_then(|i| self.s[i].as_mut()) else { return Ok(b.len()) };
        // who is connected hears only the other side
        let hears = s.st != St::Open || v4(&s.to.0) == Some(from.0) && s.to.1 == from.1;
        if hears && s.mail.iter().map(|m| m.1.len() + 256).sum::<usize>() + b.len() <= ROOM { s.mail.push_back((from, b.to_vec())); self.rang = true; }
        Ok(b.len())
    }
    pub fn shut(&mut self, h: i32, how: i32) { if let Ok(s) = self.s(h) { sock::shut(s.fd, how); } }
    pub fn close(&mut self, h: i32) { if let Some(x) = self.s.get_mut(h as usize) { if let Some(s) = x.take() { sock::close(s.fd); } } }
}
impl S {
    /// Datagrams may come to the socket of the computer from anybody again. (One that was never connected must not be asked for that:
    /// Windows calls it an error, and says from then on that the socket is broken.)
    fn part(&mut self) { if std::mem::take(&mut self.out) { let _ = sock::part(self.fd); } }
    /// Finish the connection as far as possible right now.
    fn go(&mut self) {
        if self.st == St::Connecting {
            self.st = match sock::connected(self.fd) { None => return, Some(0) => if self.req.is_empty() { St::Open } else { St::Asking(0) }, Some(e) => St::Dead(e) };
        }
        while let St::Asking(n) = self.st {
            if n < self.req.len() { match sock::send(self.fd, &self.req[n..]) { Ok(k) => { self.st = St::Asking(n + k); continue; } Err(EAGAIN) => return, Err(e) => { self.st = St::Dead(e); return; } } }
            // the answer ends with an empty line; not a byte more may be taken
            let mut b = [0u8; 1];
            match sock::recv(self.fd, &mut b, false).map(|r| r.0) {
                Ok(1) => { self.ans.push(b[0]); if self.ans.ends_with(b"\r\n\r\n") { self.st = if self.ans.get(9..12) == Some(b"200") { St::Open } else { St::Dead(111) }; } else if self.ans.len() > 8192 { self.st = St::Dead(111); } }
                Ok(_) => self.st = St::Dead(104),
                Err(EAGAIN) => return,
                Err(e) => self.st = St::Dead(e),
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whose_address() {
        let own = Some([127, 0, 0, 53]);
        assert_eq!((outside(COMPUTER, own), outside(NAMES, own), outside(NAMES, None), outside([9, 9, 9, 9], own)), ([127, 0, 0, 1], [127, 0, 0, 53], NAMES, [9, 9, 9, 9]));
        // the name server, something else on the computer, and somebody else's name server
        assert_eq!((inside(([127, 0, 0, 53], 53), own), inside(([127, 0, 0, 53], 99), own), inside(([9, 9, 9, 9], 53), own)), (NAMES, COMPUTER, [9, 9, 9, 9]));
        // offline there is none
        assert_eq!(Net::new(false, None).servers(), "");
        for a in Net::new(true, None).servers().split(',').filter(|a| !a.is_empty()) { assert!(!a.starts_with("127.") && a.parse::<std::net::Ipv4Addr>().is_ok(), "{a}"); }
    }
}
