//! Sockets on Windows. Nothing blocks; errors are Linux error numbers.
use super::api::*;
pub type Sock = usize;
type Addr = ([u8; 4], u16);
fn errno(e: i32) -> i32 {
    match e {
        10035 => 11, 10036 => 115, 10037 => 114, 10004 => 4, 10009 | 10038 => 9, 10013 => 13, 10014 => 14, 10022 => 22, 10024 => 24, 10040 => 90, 10047 => 97, 10048 => 98, 10049 => 99,
        10050 => 100, 10051 => 101, 10052 => 102, 10053 => 103, 10054 => 104, 10055 => 105, 10056 => 106, 10057 => 107, 10058 => 32, 10060 => 110, 10061 => 111, 10064 | 10065 => 113,
        _ => 5,
    }
}
fn last() -> i32 { errno(unsafe { WSAGetLastError() }) }
fn sys(r: i32) -> Result<usize, i32> { if r < 0 { Err(last()) } else { Ok(r as usize) } }
fn addr(a: Addr) -> SockAddr { SockAddr { family: 2, port: a.1.to_be(), ip: a.0, zero: [0; 8] } }
pub fn open(udp: bool) -> Result<Sock, i32> {
    let s = unsafe { socket(2, if udp { 2 } else { 1 }, 0) };
    if s == usize::MAX { return Err(last()); }
    let mut on = 1;
    unsafe {
        ioctlsocket(s, 0x8004_667eu32 as i32, &mut on);
        // when nobody listens at the other end of a datagram, Windows lets the next recvfrom fail, whomever that waits for
        // whoever asks something in two pieces would wait for the answer to the first one before the second goes out
        if !udp { let on = 1i32; setsockopt(s, 6, 1, &on, 4); }
        // (and Java's datagrams may always go to everybody in the network: that is how apps look for a server)
        if udp { let on = 1i32; setsockopt(s, 0xffff, 0x20, &on, 4); }
        if udp { let (off, mut n) = (0u32, 0); WSAIoctl(s, 0x9800_000c, &off as *const _ as *const _, 4, std::ptr::null_mut(), 0, &mut n, 0, 0); }
    }
    watch(s);
    Ok(s)
}
// ---- the bell: one event for whatever happens to the sockets of the apps ----
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::*};
static BELL: AtomicIsize = AtomicIsize::new(0);
static RANG: AtomicBool = AtomicBool::new(false);
pub fn bell() -> H { BELL.load(Relaxed) }
/// The same, and there is one afterwards
pub fn have() -> H { if bell() == 0 { BELL.store(unsafe { CreateEventW(0, 0, 0, std::ptr::null()) }, Relaxed); } bell() }
fn watch(s: Sock) {
    have();
    // something to read, room to write, connected, over: each is said once, and again after the call that found nothing
    if bell() != 0 { unsafe { WSAEventSelect(s, bell(), 1 | 2 | 0x10 | 0x20); } }
}
/// Is there anything that could ring?
pub fn belled() -> bool { bell() != 0 }
/// Has it rung since somebody asked last?
pub fn rang() -> bool { bell() != 0 && (unsafe { WaitForSingleObject(bell(), 0) } == 0) | RANG.swap(false, Relaxed) }
/// The loop of the window has heard it, and the event has forgotten it by that.
pub fn heard() { RANG.store(true, Relaxed); }
/// The bell of the other hands (tinydroid_core::hands), if there are any: it has nothing to do with sockets
static HANDS: AtomicIsize = AtomicIsize::new(0);
pub fn hands() -> H { HANDS.load(Relaxed) as H }
pub fn crowd() {
    if hands() != 0 { return; }
    HANDS.store(unsafe { CreateEventW(0, 0, 0, std::ptr::null()) } as isize, Relaxed);
    tinydroid_core::hands::bell(|| unsafe { SetEvent(hands()); });
}
/// Now there is a bell, whether there are sockets or not.
pub fn door() { have(); }
/// Ring it: something is there that nobody would notice otherwise.
pub fn stir() { RANG.store(true, Relaxed); unsafe { SetEvent(have()); } }
/// Sleep so long, or until the bell rings.
pub fn rest(ns: u64) { if hands() != 0 { return tinydroid_core::hands::sleep(|| { let l = [hands(), bell()]; if unsafe { WaitForMultipleObjects(if bell() != 0 { 2 } else { 1 }, l.as_ptr(), 0, ((ns + 999_999) / 1_000_000).min(60_000) as u32) } == 1 { heard(); } }); } if bell() == 0 { std::thread::sleep(std::time::Duration::from_nanos(ns)); } else if unsafe { WaitForSingleObject(bell(), ((ns + 999_999) / 1_000_000).min(60_000) as u32) } == 0 { heard(); } }
/// A connection that takes time is "in progress" here and "would block" there.
pub fn connect(s: Sock, to: Addr) -> Result<(), i32> { let a = addr(to); match sys(unsafe { super::api::connect(s, &a, 16) }) { Ok(_) => Ok(()), Err(11) => Err(115), Err(e) => Err(e) } }
/// Datagrams may come from anybody again.
pub fn part(s: Sock) -> Result<(), i32> { connect(s, ([0; 4], 0)) }
pub fn send(s: Sock, b: &[u8]) -> Result<usize, i32> { super::fs::touch(b.as_ptr(), b.len()); sys(unsafe { super::api::send(s, b.as_ptr(), b.len().min(1 << 30) as i32, 0) }) }
pub fn send_to(s: Sock, b: &[u8], to: Addr) -> Result<usize, i32> { super::fs::touch(b.as_ptr(), b.len()); let a = addr(to); sys(unsafe { sendto(s, b.as_ptr(), b.len() as i32, 0, &a, 16) }) }
pub fn recv(s: Sock, b: &mut [u8], peek: bool) -> Result<(usize, Addr), i32> {
    super::fs::touch(b.as_ptr(), b.len());
    let mut a = addr(([0; 4], 0));
    let mut l = 16;
    match sys(unsafe { recvfrom(s, b.as_mut_ptr(), b.len().min(1 << 30) as i32, if peek { 2 } else { 0 }, &mut a, &mut l) }) {
        Ok(n) => Ok((n, (a.ip, u16::from_be(a.port)))),
        // Whoever has sent nothing yet has no address, so nothing can have come. Linux says just that, Windows calls the question wrong
        Err(22) if name(s).1 == 0 => Err(11),
        // the rest of a datagram is lost, as on Linux
        Err(90) => Ok((b.len(), (a.ip, u16::from_be(a.port)))),
        Err(e) => Err(e),
    }
}
/// What poll says about reading and writing, with the bits of Linux
pub fn ready(s: Sock) -> u16 {
    let mut p = PollFd { fd: s, events: 0x100 | 0x10, revents: 0 };
    if unsafe { WSAPoll(&mut p, 1, 0) } <= 0 { return 0; }
    let r = p.revents as u16;
    // "hung up" is also what it says when the other side has only said its last word: that is something to read
    // on Linux, which hangs up when nothing goes in either direction any more
    let gone = r & 3 == 3;
    (if r & 0x302 != 0 { 1 } else { 0 }) | (if r & 0x10 != 0 { 4 } else { 0 }) | (if r & 1 != 0 { 8 } else { 0 }) | (if gone { 0x10 } else { 0 }) | (if r & 4 != 0 { 0x20 } else { 0 })
}
/// How much there is to read
pub fn avail(s: Sock) -> usize { let mut n = 0u32; unsafe { ioctlsocket(s, 0x4004_667f, &mut n); } n as usize }
/// Does somebody want to connect? Whether a socket waits is something Windows keeps to the process that
/// said it, so nobody calls `accept` without asking here first.
pub fn knock(s: Sock) -> bool { let mut r = FdSet { n: 1, fd: [s; 64] }; unsafe { select(0, &mut r, std::ptr::null_mut(), std::ptr::null_mut(), &[0, 0]) > 0 } }
/// A socket for the process that comes next. Under Wine it would not wait there; make it, so that tests see what Windows does.
pub fn inherit(s: Sock) { unsafe { SetHandleInformation(s as H, 1, 1); if super::wine() { ioctlsocket(s, 0x8004_667eu32 as i32, &mut 0); } } }
/// This socket is ours alone. What is started from here, a dialog or the Explorer, would get it, too, and hold the port and
/// the connection for as long as it lives.
pub fn alone(s: Sock) { unsafe { SetHandleInformation(s as H, 1, 0); } }
/// The same for one that came from the process before. Wine 10 sends nothing through a socket that was not made in the process that
/// asks: a copy of it was.
pub fn adopt(s: Sock) -> Sock {
    alone(s);
    if !super::wine() { return s; }
    let mut i = [0u32; 157];
    unsafe {
        if WSADuplicateSocketW(s, std::process::id(), i.as_mut_ptr()) != 0 { return s; }
        let n = WSASocketW(-1, -1, -1, i.as_ptr(), 0, 1);
        if n == usize::MAX { return s; }
        alone(n);
        closesocket(s);
        n
    }
}
/// The servers that this computer asks for names
pub fn resolvers() -> Vec<[u8; 4]> {
    let f = far("iphlpapi.dll", c"GetNetworkParams");
    if f == 0 { return vec![]; }
    let f: unsafe extern "system" fn(*mut u64, *mut u32) -> u32 = unsafe { std::mem::transmute(f) };
    let (mut b, mut n, mut v) = (vec![0u64; 128], 1024, vec![]);
    unsafe {
        // (111: there is more to say)
        if f(b.as_mut_ptr(), &mut n) == 111 { b.resize(n as usize / 8 + 1, 0); }
        if f(b.as_mut_ptr(), &mut n) != 0 { return v; }
        // FIXED_INFO: two names of 132 bytes and a pointer, then the servers. Each one begins with the place of the next one, and its address in letters follows
        let mut p = (b.as_ptr() as *const u8).add(272);
        while !p.is_null() && v.len() < 3 {
            if let Ok(a) = std::ffi::CStr::from_ptr(p.add(8) as *const _).to_string_lossy().parse::<std::net::Ipv4Addr>() { if !a.is_unspecified() { v.push(a.octets()); } }
            p = *(p as *const *const u8);
        }
    }
    v
}
/// How a connection that was started ended: an error number, 0 if it is there, None while it is on its way.
pub fn connected(s: Sock) -> Option<i32> {
    // WSAPoll kept quiet about refused connections for ten years; select always told
    let one = || FdSet { n: 1, fd: [s; 64] };
    let (mut w, mut e) = (one(), one());
    if unsafe { select(0, std::ptr::null_mut(), &mut w, &mut e, &[0, 0]) } <= 0 { return None; }
    let (mut v, mut l) = (0, 4);
    unsafe { getsockopt(s, 0xffff, 0x1007, &mut v, &mut l); }
    Some(if v != 0 { errno(v) } else if e.n > 0 { 111 } else { 0 })
}
pub fn name(s: Sock) -> Addr { let mut a = addr(([0; 4], 0)); let mut l = 16; unsafe { getsockname(s, &mut a, &mut l); } (a.ip, u16::from_be(a.port)) }
pub fn shut(s: Sock, how: i32) { unsafe { shutdown(s, how); } }
pub fn close(s: Sock) { unsafe { closesocket(s); } }

/// One question to the system. Our heap belongs to the thread that runs the device, so this lives in the system's.
#[repr(C)]
struct Ask { name: [u16; 256], n: std::sync::atomic::AtomicI32, ip: [[u8; 4]; 16] }
unsafe extern "system" fn asker(p: *mut std::ffi::c_void) -> u32 {
    let q = &mut *(p as *mut Ask);
    let mut l: *mut AddrInfo = std::ptr::null_mut();
    let h = AddrInfo { flags: 0, family: 2, ty: 1, proto: 0, len: 0, name: std::ptr::null_mut(), addr: std::ptr::null_mut(), next: std::ptr::null_mut() };
    let mut n = 0;
    if GetAddrInfoW(q.name.as_ptr(), std::ptr::null(), &h, &mut l) == 0 {
        let mut a = l;
        while !a.is_null() && n < 16 { if (*a).family == 2 { q.ip[n] = (*(*a).addr).ip; n += 1; } a = (*a).next; }
        FreeAddrInfoW(l);
    }
    q.n.store(n as i32, std::sync::atomic::Ordering::Release);
    if bell() != 0 { SetEvent(bell()); }
    0
}
static mut ASKED: Vec<(*mut Ask, Box<dyn FnOnce(Vec<Vec<u8>>)>)> = Vec::new();
fn ask(h: &str) -> *mut Ask {
    unsafe {
        let q = HeapAlloc(GetProcessHeap(), 8, std::mem::size_of::<Ask>()) as *mut Ask;
        for (i, c) in h.encode_utf16().take(255).enumerate() { (*q).name[i] = c; }
        (*q).n = std::sync::atomic::AtomicI32::new(-1);
        q
    }
}
unsafe fn answer(p: *mut Ask) -> Option<Vec<Vec<u8>>> { let q = &*p; let n = q.n.load(std::sync::atomic::Ordering::Acquire); if n < 0 { return None; } let v = q.ip[..n as usize].iter().map(|a| a.to_vec()).collect(); HeapFree(GetProcessHeap(), 0, p as *mut u8); Some(v) }
/// Look a name up without waiting: `done` gets the addresses, at the next `answers`.
#[allow(static_mut_refs)]
pub fn lookup(h: &str, done: impl FnOnce(Vec<Vec<u8>>) + Send + 'static) {
    let q = ask(h);
    unsafe { let t = CreateThread(0, 64 << 10, asker, q as *mut _, 0, std::ptr::null_mut()); if t == 0 { HeapFree(GetProcessHeap(), 0, q as *mut u8); done(vec![]); return; } CloseHandle(t); ASKED.push((q, Box::new(done))); }
}
#[allow(static_mut_refs)]
pub fn answers() { unsafe { let mut i = 0; while i < ASKED.len() { match answer(ASKED[i].0) { Some(v) => (ASKED.swap_remove(i).1)(v), None => i += 1 } } } }
pub fn resolve(h: &str) -> Vec<Vec<u8>> { unsafe { let q = ask(h); asker(q as *mut _); answer(q).unwrap_or_default() } }
/// Sleep until there is something on one of these, the bell rings or `ns` are over; true: writing matters, too.
pub fn wait(l: &[(Sock, bool)], ns: u64) {
    let mut p: Vec<_> = l.iter().map(|(s, w)| PollFd { fd: *s, events: 0x100 | if *w { 0x10 } else { 0 }, revents: 0 }).collect();
    let ms = ((ns + 999_999) / 1_000_000).min(1000) as u32;
    // sockets and events cannot be waited for in one call: turn by turn
    let l: Vec<H> = [bell(), hands()].into_iter().filter(|h| *h != 0).collect();
    if !l.is_empty() {
        return tinydroid_core::hands::sleep(|| {
            let mut left = ms;
            loop {
                let n = unsafe { WSAPoll(p.as_mut_ptr(), p.len() as u32, 0) };
                if n > 0 && p.iter().any(|p| p.revents & !4 != 0) { return; }
                let k = left.min(5);
                if let Some(h) = l.get(unsafe { WaitForMultipleObjects(l.len() as u32, l.as_ptr(), 0, k) } as usize) { if *h == bell() { heard(); } return; }
                left -= k;
                if left == 0 { return; }
            }
        });
    }
    // without a socket that is alive it is an error at once and no sleep
    unsafe { if WSAPoll(p.as_mut_ptr(), p.len() as u32, ms as i32) < 0 || p.iter().all(|p| p.revents & 4 != 0) { Sleep(ms.min(20)); } }
}
