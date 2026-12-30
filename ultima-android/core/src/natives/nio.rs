//! java.nio.file and the selectable channels.
use super::io::*;
use super::lang::err;
use crate::a64::proc::{chmod, fchmod, may, open_path, stat_path};
use crate::heap::*;
use crate::vfs::*;
use crate::vm::*;

fn cstr(p: i64) -> String { if p == 0 { return String::new(); } unsafe { std::ffi::CStr::from_ptr(p as usize as *const _) }.to_string_lossy().into_owned() }
/// UnixException(errno)
fn fail<T>(vm: &mut Vm, e: i32) -> Result<T, Trap> {
    if e == crate::vfs::SOON { return Err(super::io::soon(vm)); }
    let c = vm.boot("Lsun/nio/fs/UnixException;");
    let o = vm.heap.new_obj(c);
    let m = vm.method(c, "<init>", "(I)V");
    Err(Trap::call(m, &[o, e as u32]).then(|_, st, _| Err(Trap::Throw(st[0])), &[o], 1))
}
/// What a socket says when the system refuses something: an IOException of the kind that apps look for
fn refuse<T>(vm: &mut Vm, e: i32) -> Result<T, Trap> {
    if e == crate::vfs::SOON { return Err(super::io::soon(vm)); }
    let k = match e { 71 => "Ljava/net/ProtocolException;", 98 | 99 => "Ljava/net/BindException;", 107 | 110 | 111 => "Ljava/net/ConnectException;", 113 => "Ljava/net/NoRouteToHostException;", _ => "Ljava/net/SocketException;" };
    err(k, why(e))
}
macro_rules! ux { ($vm:expr, $e:expr) => { match $e { Ok(v) => v, Err(e) => return fail($vm, e) } } }
fn attrs(vm: &mut Vm, o: Ref, s: Stat) {
    let (sec, ns) = ((s.mtime.div_euclid(1000)) as u64, (s.mtime.rem_euclid(1000) * 1_000_000) as u64);
    let uid = vm.ext.uid() as u64;
    for (f, v) in [("st_mode", s.mode as u64), ("st_ino", s.ino), ("st_dev", 1), ("st_rdev", 0), ("st_nlink", s.nlink as u64), ("st_uid", uid), ("st_gid", uid), ("st_size", s.size), ("st_atime_sec", sec), ("st_atime_nsec", ns), ("st_mtime_sec", sec), ("st_mtime_nsec", ns), ("st_ctime_sec", sec), ("st_ctime_nsec", ns), ("st_birthtime_sec", sec)] { vm.set_field(o, f, v); }
}
/// What `poll` reports for a descriptor.
fn ready(vm: &mut Vm, fd: i32, ev: u32) -> u32 { match vm.ext.files.get(fd) { Err(_) => 0x20, Ok(f) => match f.borrow().kind { FKind::Net(h) => vm.host.net_poll(h) as u32 & (ev | 0x18), _ => (if vm.ext.files.readable(fd) { ev & 1 } else { 0 }) | (if f.borrow().room() { ev & 4 } else { 0 }) } } }
/// Wait until `f` returns something other than zero, or for `ms` (negative: forever).
fn wait(vm: &mut Vm, ms: i64, f: &mut dyn FnMut(&mut Vm) -> u64) -> NRes {
    let n = f(vm);
    let now = vm.host.now();
    let t = vm.t();
    if t.nstate == 0 { t.nstate = 1; t.wseq = if ms < 0 { u64::MAX } else { now + ms as u64 * 1_000_000 }; }
    if n > 0 || now >= t.wseq { t.wake_at = u64::MAX; return Ok(n); }
    let until = t.wseq;
    Err(look_again(vm, until))
}
fn net(vm: &Vm, fd: i32) -> Option<i32> { vm.ext.files.get(fd).ok().and_then(|f| if let FKind::Net(h) = f.borrow().kind { Some(h) } else { None }) }
/// To the other side of a connection, by way of the machine or within the device
fn send(vm: &mut Vm, fd: i32, b: &[u8]) -> Result<usize, i32> { match net(vm, fd) { Some(h) => vm.host.net_send(h, b, None), None => { let r = vm.ext.files.write(fd, b, None); wake_io(vm); r } } }
/// From there. 0 bytes are the end, EAGAIN: nothing yet
fn recv(vm: &mut Vm, fd: i32, b: &mut [u8]) -> Result<usize, i32> { match net(vm, fd) { Some(h) => vm.host.net_recv(h, b, false).map(|r| r.0), None => { let r = vm.ext.files.read(fd, b, None, &mut |_| {}); if vm.ext.files.stirred { wake_io(vm); } r?.ok_or(EAGAIN) } } }

/// (the server, the descriptor for who comes, his address goes into this array): 1, or -2 if nobody is there and it does not wait
fn accept(vm: &mut Vm, server: Ref, new: Ref, who: Ref) -> NRes {
    let fd = fd_int(vm, server);
    // first the class, everything is done again if it is not ready
    let c = vm.boot("Ljava/net/InetSocketAddress;");
    let t = vm.t();
    vm.ensure_init(t, c)?;
    match vm.ext.files.unix_accept(fd, 0) {
        Ok(Some(n)) => {
            let k = vm.heap.class_of(new);
            vm.heap.w32(new, vm.field_off(k, "descriptor"), n as u32);
            let (ip, port) = vm.ext.files.tcp_end(n, true).unwrap_or(([127, 0, 0, 1], 0));
            let o = vm.heap.new_obj(c);
            let ip = inet(vm, None, &ip);
            let m = vm.method(c, "<init>", "(Ljava/net/InetAddress;I)V");
            Err(Trap::call(m, &[o, ip, port as u32]).then(|vm, st, _| { vm.heap.aset(st[1], 0, st[0]); Ok(1) }, &[o, who], 3))
        }
        Ok(None) if vm.ext.files.get(fd).is_ok_and(|f| !f.borrow().patient()) => Ok(-2i32 as u32 as u64),
        Ok(None) => { let t = vm.t(); t.wake_at = u64::MAX; Err(Trap::Block(Wait::Io(fd, false))) }
        Err(e) => refuse(vm, e),
    }
}

pub fn register(n: &mut Nats) {
    n.class("Lsun/nio/fs/UnixNativeDispatcher;");
    n.n("init", |_, _| Ok(0)); // no *at functions: Java then uses plain paths
    n.n("getcwd", |vm, _| Ok(vm.arr_bytes(b"/") as u64));
    n.n("strerror", |vm, a| { let s = why(a.i(0)); Ok(vm.arr_bytes(s.as_bytes()) as u64) });
    n.n("open0", |vm, a| { vm.ext.files.patient = Some(vm.t().id); let r = open_path(vm, &cstr(a.j(0)), a.i(2) & (3 | O_CREAT | O_EXCL | O_TRUNC | O_APPEND), a.u(3)); Ok(ux!(vm, r) as u32 as u64) });
    n.n("dup", |vm, a| { let f = ux!(vm, vm.ext.files.get(a.i(0))); Ok(vm.ext.files.add_fd(f) as u64) });
    n.n("close", |vm, a| { let _ = crate::a64::proc::close(vm, a.i(0)); Ok(0) });
    n.n("read", |vm, a| { let b = unsafe { std::slice::from_raw_parts_mut(a.j(1) as usize as *mut u8, a.i(3).max(0) as usize) }; let r = vm.ext.files.read(a.i(0), b, None, &mut |_| {}); Ok(ux!(vm, r).unwrap_or(0) as u64) });
    n.n("write", |vm, a| { if !vm.ext.files.room(a.i(0)) { return Err(Trap::Block(Wait::Io(a.i(0), true))); } let b = unsafe { std::slice::from_raw_parts(a.j(1) as usize as *const u8, a.i(3).max(0) as usize) }; let r = vm.ext.files.write(a.i(0), b, None); Ok(ux!(vm, r) as u64) });
    fn stat(vm: &mut Vm, a: A, follow: bool) -> NRes { let r = stat_path(vm, &cstr(a.j(0)), follow); let s = ux!(vm, r); attrs(vm, a.r(2), s); Ok(0) }
    n.n("stat0", |vm, a| stat(vm, a, true));
    n.n("lstat0", |vm, a| stat(vm, a, false));
    n.n("fstat", |vm, a| { let r = vm.ext.files.fstat(a.i(0)); let s = ux!(vm, r); attrs(vm, a.r(1), s); Ok(0) });
    n.n("access0", |vm, a| { let r = may(vm, &cstr(a.j(0)), a.i(2)); ux!(vm, r); Ok(0) });
    n.n("chmod0", |vm, a| { let r = chmod(vm, &cstr(a.j(0)), a.u(2)); ux!(vm, r); Ok(0) });
    n.n("fchmod", |vm, a| { let r = fchmod(vm, a.i(0), a.u(1)); ux!(vm, r); Ok(0) });
    n.n("mkdir0", |vm, a| { let t = vm.t().id; vm.ext.files.fs.patience(t); let r = vm.ext.files.fs.mkdir(&cstr(a.j(0))); ux!(vm, r); Ok(0) });
    n.n("rmdir0", |vm, a| { let t = vm.t().id; vm.ext.files.fs.patience(t); let r = vm.ext.files.fs.remove(&cstr(a.j(0)), Some(true)); ux!(vm, r); Ok(0) });
    n.n("unlink0", |vm, a| { let t = vm.t().id; vm.ext.files.fs.patience(t); let r = vm.ext.files.fs.remove(&cstr(a.j(0)), Some(false)); ux!(vm, r); Ok(0) });
    n.n("rename0", |vm, a| { let t = vm.t().id; vm.ext.files.fs.patience(t); let r = vm.ext.files.fs.rename(&cstr(a.j(0)), &cstr(a.j(2))); ux!(vm, r); Ok(0) });
    n.n("readlink0", |vm, a| { let p = cstr(a.j(0)); let r = match crate::a64::proc::proc_link(vm, &p) { Some(s) => Ok(s), None => vm.ext.files.fs.readlink(&p) }; let s = ux!(vm, r); Ok(vm.arr_bytes(s.as_bytes()) as u64) });
    n.n("realpath0", |vm, a| { let p = cstr(a.j(0)); let r = stat_path(vm, &p, true); ux!(vm, r); let p = vm.ext.files.real(&p); Ok(vm.arr_bytes(p.as_bytes()) as u64) });
    n.n("utimes0", |vm, a| { let r = vm.ext.files.fs.set_mtime(&cstr(a.j(0)), a.j(4) / 1000); ux!(vm, r); Ok(0) });
    n.n("symlink0", |vm, a| { let r = vm.ext.files.fs.symlink(&cstr(a.j(0)), &cstr(a.j(2))); ux!(vm, r); Ok(0) });
    for k in ["link0", "mknod0"] { n.n(k, |vm, _| fail(vm, 1)); }
    for k in ["chown0", "lchown0", "fchown", "futimes", "fclose"] { n.n(k, |_, _| Ok(0)); }
    n.n("opendir0", |vm, a| { let r = vm.ext.files.list(&cstr(a.j(0))); let mut v = ux!(vm, r); v.reverse(); Ok(crate::handle(v)) });
    n.n("readdir", |vm, a| { let v = unsafe { &mut *(a.j(0) as usize as *mut Vec<String>) }; Ok(match v.pop() { Some(s) => vm.arr_bytes(s.as_bytes()) as u64, None => 0 }) });
    n.n("closedir", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Vec<String>)); } Ok(0) });
    for k in ["getpwuid", "getgrgid"] { n.n(k, |vm, _| Ok(vm.arr_bytes(b"u0_a85") as u64)); }
    for k in ["getpwnam0", "getgrnam0"] { n.n(k, |vm, _| Ok(vm.ext.uid() as u64)); }
    n.n("statvfs0", |vm, a| { let (f, t) = vm.ext.files.fs.space(); for (k, v) in [("f_frsize", 4096), ("f_blocks", t / 4096), ("f_bfree", f / 4096), ("f_bavail", f / 4096)] { vm.set_field(a.r(2), k, v); } Ok(0) });
    for k in ["pathconf0", "fpathconf"] { n.n(k, |_, _| Ok(255)); }
    n.class("Lsun/nio/fs/LinuxNativeDispatcher;");
    n.n("init", |_, _| Ok(0));
    n.n("setmntent0", |_, _| Ok(1));
    n.n("getmntent", |_, _| Ok(-1i32 as u32 as u64));
    n.n("endmntent", |_, _| Ok(0));
    for k in ["fgetxattr0", "flistxattr", "fremovexattr0", "fsetxattr0"] { n.n(k, |vm, _| fail(vm, 95)); }
    n.class("Lsun/nio/fs/UnixCopyFile;");
    n.n("transfer", |vm, a| {
        let mut b = vec![0u8; 64 << 10];
        loop { if !vm.ext.files.room(a.i(0)) { return Err(Trap::Block(Wait::Io(a.i(0), true))); } let r = vm.ext.files.read(a.i(1), &mut b, None, &mut |_| {}); let k = ux!(vm, r).unwrap_or(0); if k == 0 { return Ok(0); } let r = vm.ext.files.write_whole(a.i(0), &b[..k]); ux!(vm, r); }
    });
    // folders that somebody watches (WatchService): inotify, and two ends of a line by which the one who waits is called
    n.class("Lsun/nio/fs/LinuxWatchService;");
    n.n("eventSize", |_, _| Ok(16));
    n.n("eventOffsets", |vm, _| Ok(vm.arr_ints(&[0, 4, 8, 12, 16]) as u64));
    n.n("inotifyInit", |vm, _| Ok(vm.ext.files.ear(0) as u64));
    n.n("inotifyAddWatch", |vm, a| { let r = vm.ext.files.hear(a.i(0), &cstr(a.j(1)), a.u(3)); Ok(ux!(vm, r) as u64) });
    n.n("inotifyRmWatch", |vm, a| { let r = vm.ext.files.unhear(a.i(0), a.i(1)); ux!(vm, r); Ok(0) });
    n.n("configureBlocking", |vm, a| { let f = ux!(vm, vm.ext.files.get(a.i(0))); let mut f = f.borrow_mut(); if a.z(1) { f.flags &= !O_NONBLOCK } else { f.flags |= O_NONBLOCK } Ok(0) });
    n.n("socketpair", |vm, a| {
        let q: [std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<u8>>>; 2] = Default::default();
        for i in 0..2 { let fd = vm.ext.files.add(OpenFile { kind: FKind::Chan(Some(q[i].clone()), Some(q[1 - i].clone())), pos: 0, flags: 2, path: String::new() }); vm.heap.w32(a.r(0), 8 + i as u32 * 4, fd as u32); }
        Ok(0)
    });
    n.n("poll", |vm, a| wait(vm, -1, &mut |vm| [a.i(0), a.i(1)].into_iter().filter(|fd| ready(vm, *fd, 1) != 0).count() as u64));
    n.class("Lsun/nio/ch/FileKey;");
    n.n("init", |vm, a| { let fd = fd_int(vm, a.r(1)); let s = vm.ext.files.fstat(fd).unwrap_or_default(); vm.set_field(a.r(0), "st_dev", 1); vm.set_field(a.r(0), "st_ino", s.ino); Ok(0) });

    // ---- channels ----
    n.class("Lsun/nio/ch/IOUtil;");
    n.n("makePipe", |vm, a| {
        let q = std::rc::Rc::new(std::cell::RefCell::new(Default::default()));
        let fl = if a.z(0) { 0 } else { O_NONBLOCK };
        let r = vm.ext.files.add(OpenFile { kind: FKind::Chan(Some(q.clone()), None), pos: 0, flags: fl, path: String::new() });
        let w = vm.ext.files.add(OpenFile { kind: FKind::Chan(None, Some(q)), pos: 0, flags: fl | 1, path: String::new() });
        Ok((r as u64) << 32 | w as u64)
    });
    n.n("drain", |vm, a| { let mut b = [0u8; 128]; let mut any = false; while let Ok(Some(k)) = vm.ext.files.read(a.i(0), &mut b, None, &mut |_| {}) { if k == 0 { break; } any = true; } Ok(any as u64) });
    n.n("fdLimit", |_, _| Ok(32768));
    n.n("randomBytes", |vm, a| { let r = a.r(0); let mut b = vec![0u8; vm.heap.len(r) as usize]; vm.host.random(&mut b); for (i, x) in b.iter().enumerate() { vm.heap.w8(r, 8 + i as u32, *x); } Ok(1) });
    n.class("Lsun/nio/ch/Net;");
    for (k, v) in [("pollinValue", 1), ("polloutValue", 4), ("pollerrValue", 8), ("pollhupValue", 16), ("pollnvalValue", 32), ("pollconnValue", 4)] { let f: NativeFn = match v { 1 => |_, _| Ok(1), 4 => |_, _| Ok(4), 8 => |_, _| Ok(8), 16 => |_, _| Ok(16), _ => |_, _| Ok(32) }; n.n(k, f); }
    n.n("isExclusiveBindAvailable", |_, _| Ok(-1i32 as u32 as u64));
    // the address that means any is one of IPv6 in Android, and a channel that knows only IPv4 refuses it
    n.n("isIPv6Available0", |_, _| Ok(1));
    n.n("setIntOption0", |vm, a| { let fd = fd_int(vm, a.r(0)); if a.i(2) == 1 && matches!(a.i(3), 2 | 15) && a.i(4) != 0 { if let Some(h) = net(vm, fd) { vm.host.net_share(h); } } vm.ext.files.set_option(fd, a.i(2), a.i(3), a.u(4) as u64); Ok(0) });
    // programs make buffers as large as they are told that those of the machine are. Linux says twice what it was asked for, and with `a.z(1)` that is taken back
    n.n("getIntOption0", |vm, a| {
        let fd = fd_int(vm, a.r(0));
        let n = vm.ext.files.option(fd, a.i(2), a.i(3));
        Ok(match (a.i(2), a.i(3)) { (1, 7 | 8) => n.unwrap_or(106496) << !a.z(1) as u32, (1, 13) => n.unwrap_or(-1i32 as u32 as u64), _ => n.unwrap_or(0) })
    });
    for k in ["canIPv6SocketJoinIPv4Group0", "canJoin6WithIPv4Group0", "initIDs", "joinOrDrop4", "joinOrDrop6", "setInterface4", "setInterface6", "getInterface4", "getInterface6"] { n.n(k, |_, _| Ok(0)); }
    // (descriptor, prefer IPv6, exclusive, address, port)
    n.n("bind0", |vm, a| { let fd = fd_int(vm, a.r(0)); let ip = if a.r(3) == 0 { vec![0; 4] } else { inet_bytes(vm, a.r(3)) }; match crate::a64::proc::bind(vm, fd, &ip, a.u(4) as u16) { Ok(()) => Ok(0), Err(e) => refuse(vm, e) } });
    n.n("listen", |vm, a| { let fd = fd_int(vm, a.r(0)); match crate::a64::proc::listen(vm, fd) { Ok(()) => Ok(0), Err(e) => refuse(vm, e) } });
    fn name(vm: &mut Vm, a: A, peer: bool) -> (Vec<u8>, u16) { let fd = fd_int(vm, a.r(0)); crate::a64::proc::end_of(vm, fd, peer).unwrap_or((vec![0; 4], 0)) }
    n.n("shutdown", |vm, a| { let fd = fd_int(vm, a.r(0)); if let Some(h) = net(vm, fd) { vm.host.net_shut(h, a.i(1)); } Ok(0) });
    n.n("localPort", |vm, a| Ok(name(vm, a, false).1 as u64));
    n.n("remotePort", |vm, a| Ok(name(vm, a, true).1 as u64));
    n.n("localInetAddress", |vm, a| { let i = name(vm, a, false).0; Ok(inet(vm, None, &i) as u64) });
    n.n("remoteInetAddress", |vm, a| { let i = name(vm, a, true).0; Ok(inet(vm, None, &i) as u64) });
    n.n("socket0", |vm, a| { let k = match vm.host.net_socket(2, if a.z(1) { 1 } else { 2 }) { Ok(h) => FKind::Net(h), Err(e) => return refuse(vm, e) }; Ok(vm.ext.files.add(OpenFile { kind: k, pos: 0, flags: 2, path: String::new() }) as u64) });
    // 1: connected, -2: under way
    n.n("connect0", |vm, a| {
        let fd = fd_int(vm, a.r(1));
        let ip = inet_bytes(vm, a.r(2));
        let f = match vm.ext.files.get(fd) { Ok(f) => f, Err(e) => return refuse(vm, e) };
        let h = if let FKind::Net(h) = f.borrow().kind { h } else { return refuse(vm, 88) };
        vm.ext.files.trail.add(format!("connect {ip:?} port {}", a.u(3) as u16));
        if crate::a64::proc::inside(vm, fd, &ip, a.u(3) as u16) { return Ok(1); }
        match vm.host.net_connect(h, &ip, a.u(3) as u16) {
            Ok(()) => Ok(1),
            Err(EAGAIN) | Err(115) => { if f.borrow().flags & O_NONBLOCK != 0 { return Ok(-2i32 as u32 as u64); } Err(look_again(vm, u64::MAX)) }
            Err(e) => refuse(vm, e),
        }
    });
    for k in ["blockOrUnblock4", "blockOrUnblock6"] { n.n(k, |_, _| Ok(-2i32 as u32 as u64)); }
    n.n("poll", |vm, a| { let (fd, ev) = (fd_int(vm, a.r(0)), a.u(1) & 0xffff); wait(vm, a.j(2), &mut |vm| ready(vm, fd, ev) as u64) });
    n.class("Lsun/nio/ch/DatagramChannelImpl;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("disconnect0", |vm, a| { let fd = fd_int(vm, a.r(0)); if let Some(h) = net(vm, fd) { let _ = vm.host.net_connect(h, &[], 0); } Ok(0) });
    // (this, the descriptor, place, how much fits, connected): how much came, -2 for nothing yet; `sender` says from whom
    n.n("receive0", |vm, a| {
        let fd = fd_int(vm, a.r(1));
        // first the class, everything is done again if it is not ready
        let c = vm.boot("Ljava/net/InetSocketAddress;");
        let t = vm.t();
        vm.ensure_init(t, c)?;
        let f = match vm.ext.files.get(fd) { Ok(f) => f, Err(e) => return refuse(vm, e) };
        let (h, nb) = { let f = f.borrow(); (if let FKind::Net(h) = f.kind { h } else { return refuse(vm, 88) }, f.flags & O_NONBLOCK != 0) };
        let b = unsafe { std::slice::from_raw_parts_mut(a.j(2) as usize as *mut u8, a.i(4).max(0) as usize) };
        match vm.host.net_recv(h, b, false) {
            Ok((n, from)) => {
                let (ip, port) = from.unwrap_or((vec![0; 4], 0));
                let o = vm.heap.new_obj(c);
                let ip = inet(vm, None, &ip);
                let m = vm.method(c, "<init>", "(Ljava/net/InetAddress;I)V");
                Err(Trap::call(m, &[o, ip, port as u32]).then(|vm, st, _| { vm.set_field(st[1], "sender", st[0] as u64); Ok(st[2] as u64) }, &[o, a.r(0), n as u32], 2))
            }
            Err(EAGAIN) => if nb { Ok(-2i32 as u32 as u64) } else { Err(look_again(vm, u64::MAX)) },
            Err(e) => refuse(vm, e),
        }
    });
    // (this, prefers IPv6, the descriptor, place, how much, to whom)
    n.n("send0", |vm, a| {
        let fd = fd_int(vm, a.r(2));
        let Some(h) = net(vm, fd) else { return refuse(vm, 88) };
        let ip = inet_bytes(vm, a.r(6));
        let b = unsafe { std::slice::from_raw_parts(a.j(3) as usize as *const u8, a.i(5).max(0) as usize) };
        match vm.host.net_send(h, b, Some((&ip, a.u(7) as u16))) { Ok(n) => Ok(n as u64), Err(EAGAIN) => Ok(-2i32 as u32 as u64), Err(e) => refuse(vm, e) }
    });
    n.class("Lsun/nio/ch/DatagramDispatcher;");
    fn some(vm: &mut Vm, fd: i32, r: Result<usize, i32>) -> NRes {
        match r { Ok(n) => Ok(n as u64), Err(EAGAIN) if vm.ext.files.get(fd).is_ok_and(|f| f.borrow().flags & O_NONBLOCK == 0) => Err(look_again(vm, u64::MAX)), Err(EAGAIN) => Ok(-2i64 as u64), Err(e) => refuse(vm, e) }
    }
    // a datagram is one piece, in however many parts it comes
    fn parts(a: A) -> Vec<(usize, usize)> { (0..a.i(3).max(0) as usize).map(|i| unsafe { let p = (a.j(1) as usize as *const u64).add(i * 2); (*p as usize, *p.add(1) as usize) }).collect() }
    n.n("read0", |vm, a| { let fd = fd_int(vm, a.r(0)); let b = unsafe { std::slice::from_raw_parts_mut(a.j(1) as usize as *mut u8, a.i(3).max(0) as usize) }; let r = recv(vm, fd, b); some(vm, fd, r) });
    n.n("readv0", |vm, a| {
        let (fd, p) = (fd_int(vm, a.r(0)), parts(a));
        let mut b = vec![0u8; p.iter().map(|p| p.1).sum::<usize>().min(65536)];
        let r = recv(vm, fd, &mut b);
        if let Ok(n) = r { let mut b = &b[..n]; for (at, k) in p { let (x, y) = b.split_at(k.min(b.len())); unsafe { std::ptr::copy_nonoverlapping(x.as_ptr(), at as *mut u8, x.len()); } b = y; } }
        some(vm, fd, r)
    });
    n.n("write0", |vm, a| { let fd = fd_int(vm, a.r(0)); let b = unsafe { std::slice::from_raw_parts(a.j(1) as usize as *const u8, a.i(3).max(0) as usize) }; let r = send(vm, fd, b); some(vm, fd, r) });
    n.n("writev0", |vm, a| { let fd = fd_int(vm, a.r(0)); let b: Vec<u8> = parts(a).into_iter().flat_map(|(p, n)| unsafe { std::slice::from_raw_parts(p as *const u8, n) }.iter().copied()).collect(); let r = send(vm, fd, &b); some(vm, fd, r) });
    n.class("Lsun/nio/ch/ServerSocketChannelImpl;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("accept0", |vm, a| accept(vm, a.r(1), a.r(2), a.r(3)));
    n.class("Lsun/nio/ch/SocketChannelImpl;");
    n.n("checkConnect", |vm, a| {
        let fd = fd_int(vm, a.r(0));
        let r = wait(vm, if a.z(1) { -1 } else { 0 }, &mut |vm| ready(vm, fd, 4) as u64)?;
        if r == 0 { return Ok(0); }
        if r & 8 != 0 { let e = net(vm, fd).map_or(111, |h| vm.host.net_error(h)); return refuse(vm, if e == 0 { 111 } else { e }); }
        Ok(1)
    });
    n.n("initIDs", |_, _| Ok(0));
    n.class("Lsun/nio/ch/PollArrayWrapper;");
    n.n("poll0", |vm, a| {
        // struct pollfd { int fd; short events, revents; }
        let (p, k) = (a.j(1) as usize, a.i(3).max(0) as usize);
        wait(vm, a.j(4), &mut |vm| { let mut c = 0; for i in 0..k { unsafe { let q = (p + i * 8) as *mut u32; let fd = *q as i32; let ev = *q.add(1) & 0xffff; let r = if fd < 0 { 0 } else { ready(vm, fd, ev) }; *q.add(1) = ev | r << 16; if r != 0 { c += 1; } } } c })
    });
    n.n("interrupt(I)V", |vm, a| { let _ = vm.ext.files.write(a.i(0), &[1], None); wake_io(vm); Ok(0) });

    // ---- AsynchronousSocketChannel: threads that wait for an epoll ----
    n.class("Lsun/nio/ch/EPoll;");
    n.n("eventSize", |_, _| Ok(16)); n.n("eventsOffset", |_, _| Ok(0)); n.n("dataOffset", |_, _| Ok(8));
    n.n("epollCreate", |vm, _| Ok(vm.ext.files.add(OpenFile { kind: FKind::Epoll(vec![]), pos: 0, flags: 0, path: String::new() }) as u64));
    // (epoll, what to do, descriptor, events): an error number
    n.n("epollCtl", |vm, a| { let r = crate::a64::proc::epoll_ctl(vm, a.i(0), a.u(1) as u64, a.i(2), a.u(3), a.u(2) as u64); wake_io(vm); Ok(r.err().unwrap_or(0) as u64) });
    n.n("epollWait", |vm, a| {
        let (fd, p, most) = (a.i(0), a.j(1) as usize, a.i(3).max(1) as usize);
        wait(vm, -1, &mut |vm| { let l = crate::a64::proc::epoll_ready(vm, fd, most).unwrap_or_default(); for (i, (ev, d)) in l.iter().enumerate() { unsafe { ((p + i * 16) as *mut u32).write_unaligned(*ev); ((p + i * 16 + 8) as *mut u64).write_unaligned(*d); } } l.len() as u64 })
    });
    n.class("Lsun/nio/ch/EPollPort;");
    n.n("socketpair", |vm, a| {
        let q: [std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<u8>>>; 2] = Default::default();
        for i in 0..2 { let fd = vm.ext.files.add(OpenFile { kind: FKind::Chan(Some(q[i].clone()), Some(q[1 - i].clone())), pos: 0, flags: 2, path: String::new() }); vm.heap.w32(a.r(0), 8 + i as u32 * 4, fd as u32); }
        Ok(0)
    });
    n.n("interrupt(I)V", |vm, a| { let _ = vm.ext.files.write(a.i(0), &[1], None); wake_io(vm); Ok(0) });
    n.n("drain1", |vm, a| { let _ = vm.ext.files.read(a.i(0), &mut [0], None, &mut |_| {}); Ok(0) });
    n.n("close0", |vm, a| { let _ = crate::a64::proc::close(vm, a.i(0)); wake_io(vm); Ok(0) });
    n.class("Lsun/nio/ch/UnixAsynchronousServerSocketChannelImpl;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("accept0", |vm, a| accept(vm, a.r(1), a.r(2), a.r(3)));
    n.class("Lsun/nio/ch/UnixAsynchronousSocketChannelImpl;");
    n.n("checkConnect", |vm, a| { let fd = a.i(0); let r = ready(vm, fd, 4); if r & 8 == 0 { return Ok(0); } let e = net(vm, fd).map_or(111, |h| vm.host.net_error(h)); refuse(vm, if e == 0 { 111 } else { e }) });

    // ---- java.net sockets ----
    n.class("Ljava/net/SocketInputStream;");
    n.n("socketRead0", |vm, a| {
        // (this, fd, byte[], offset, length, timeout); 0 bytes mean the end
        let fd = fd_int(vm, a.r(1));
        let ms = if a.i(5) <= 0 { -1 } else { a.i(5) as i64 };
        if wait(vm, ms, &mut |vm| ready(vm, fd, 1) as u64)? == 0 { return err("Ljava/net/SocketTimeoutException;", "Read timed out"); }
        let b = unsafe { std::slice::from_raw_parts_mut(part(vm, a.r(2), a.i(3), a.i(4))?, a.i(4).max(0) as usize) };
        match recv(vm, fd, b) {
            Ok(n) => Ok(n as u64),
            Err(EAGAIN) => Err(look_again(vm, u64::MAX)),
            Err(EBADF) => err("Ljava/net/SocketException;", "Socket closed"),
            Err(104) => err("Lsun/net/ConnectionResetException;", "Connection reset"),
            Err(e) => err("Ljava/net/SocketException;", why(e)),
        }
    });
    n.class("Ljava/net/SocketOutputStream;");
    n.n("socketWrite0", |vm, a| {
        let fd = fd_int(vm, a.r(1));
        let t = vm.t();
        if t.nstate == 0 { t.nstate = 1; t.saved = 0; }
        loop {
            let at = vm.t().saved as usize;
            let all = a.i(4).max(0) as usize;
            if at >= all { return Ok(0); }
            let b = unsafe { std::slice::from_raw_parts(part(vm, a.r(2), a.i(3), all as i32)?.add(at), all - at) };
            match send(vm, fd, b) {
                Ok(n) => vm.t().saved += n as u32,
                Err(EAGAIN) => return Err(look_again(vm, u64::MAX)),
                Err(EBADF) => return err("Ljava/net/SocketException;", "Socket closed"),
                Err(e) => return err("Ljava/net/SocketException;", why(e)),
            }
        }
    });
}
