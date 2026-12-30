// Parts follow bionic (BSD-2-Clause and BSD-3-Clause), see NOTICE
//! libcore.io.Linux, java.io and java.util.zip.
use super::lang::err;
use crate::class::*;
use crate::heap::*;
use crate::vfs::*;
use crate::vm::*;
use std::cell::RefCell;
use std::rc::Rc;

const NPE: &str = "Ljava/lang/NullPointerException;";

/// The call is made again in a moment, or as soon as a helper has done what it needs.
pub fn soon(vm: &mut Vm) -> Trap { if let Some(f) = vm.ext.files.fs.errand() { return crate::hands::errand(vm, f); } let at = vm.host.now() + 2_000_000; vm.t().wake_at = at; Trap::Block(Wait::Io(-1, false)) }
/// `f` empty: for a channel (java.nio), whose natives throw an IOException, since nobody there looks for an ErrnoException
pub fn errno<T>(vm: &mut Vm, f: &str, e: i32) -> Result<T, Trap> {
    if e == crate::vfs::SOON { return Err(soon(vm)); }
    if f.is_empty() { return err("Ljava/io/IOException;", why(e)); }
    let c = vm.boot("Landroid/system/ErrnoException;");
    let o = vm.heap.new_obj(c);
    let s = vm.str_new(f);
    let m = vm.method(c, "<init>", "(Ljava/lang/String;I)V");
    Err(Trap::call(m, &[o, s, e as u32]).then(|_, st, _| Err(Trap::Throw(st[0])), &[o], 1))
}
/// What went wrong, in the words of Android's C library (bionic). The system below may have other numbers, and speaks its own language.
pub fn words(e: i32) -> Option<&'static str> {
    Some(match e {
        1 => "Operation not permitted", 2 => "No such file or directory", 3 => "No such process", 4 => "Interrupted system call", 5 => "I/O error",
        6 => "No such device or address", 7 => "Argument list too long", 8 => "Exec format error", 9 => "Bad file descriptor", 10 => "No child processes",
        11 => "Try again", 12 => "Out of memory", 13 => "Permission denied", 14 => "Bad address", 15 => "Block device required", 16 => "Device or resource busy",
        17 => "File exists", 18 => "Cross-device link", 19 => "No such device", 20 => "Not a directory", 21 => "Is a directory", 22 => "Invalid argument",
        23 => "File table overflow", 24 => "Too many open files", 25 => "Inappropriate ioctl for device", 26 => "Text file busy", 27 => "File too large",
        28 => "No space left on device", 29 => "Illegal seek", 30 => "Read-only file system", 31 => "Too many links", 32 => "Broken pipe",
        33 => "Math argument out of domain of func", 34 => "Math result not representable", 35 => "Resource deadlock would occur", 36 => "File name too long",
        37 => "No record locks available", 38 => "Function not implemented", 39 => "Directory not empty", 40 => "Too many symbolic links encountered",
        75 => "Value too large for defined data type", 84 => "Illegal byte sequence", 88 => "Socket operation on non-socket", 89 => "Destination address required",
        90 => "Message too long", 91 => "Protocol wrong type for socket", 92 => "Protocol not available", 93 => "Protocol not supported",
        94 => "Socket type not supported", 95 => "Operation not supported on transport endpoint", 96 => "Protocol family not supported",
        97 => "Address family not supported by protocol", 98 => "Address already in use", 99 => "Cannot assign requested address", 100 => "Network is down",
        101 => "Network is unreachable", 102 => "Network dropped connection because of reset", 103 => "Software caused connection abort",
        104 => "Connection reset by peer", 105 => "No buffer space available", 106 => "Transport endpoint is already connected",
        107 => "Transport endpoint is not connected", 108 => "Cannot send after transport endpoint shutdown", 109 => "Too many references: cannot splice",
        110 => "Connection timed out", 111 => "Connection refused", 112 => "Host is down", 113 => "No route to host", 114 => "Operation already in progress",
        115 => "Operation now in progress", 116 => "Stale NFS file handle", 122 => "Quota exceeded", 125 => "Operation Canceled", _ => return None
    })
}
pub fn why(e: i32) -> String { words(e).map_or_else(|| format!("Unknown error {e}"), |s| s.into()) }
/// The same for reading and writing: a channel that does not wait says that there is nothing now (IOStatus.UNAVAILABLE)
fn no(vm: &mut Vm, f: &str, e: i32) -> NRes { if f.is_empty() && e == EAGAIN { Ok(-2i32 as u32 as u64) } else { errno(vm, f, e) } }
macro_rules! sys { ($vm:expr, $n:expr, $e:expr) => { match $e { Ok(v) => v, Err(e) => return errno($vm, $n, e) } } }

pub fn fd_int(vm: &Vm, o: Ref) -> i32 { if o == 0 { -1 } else { let c = vm.heap.class_of(o); vm.heap.r32(o, vm.field_off(c, "descriptor")) as i32 } }
/// Memory with a file descriptor: a file without a name
pub fn memory(vm: &mut Vm) -> Result<i32, i32> {
    let id = vm.next_seq;
    vm.next_seq += 1;
    let p = format!("/data/local/tmp/.memfd{id}");
    let _ = vm.ext.files.fs.mkdir("/data/local/tmp");
    let fd = vm.ext.files.open(&p, 2 | O_CREAT, 0o600)?;
    let _ = vm.ext.files.fs.remove(&p, None);
    Ok(fd)
}
/// The same with a size (ashmem)
pub fn shared(vm: &mut Vm, size: u64) -> Result<i32, i32> { let fd = memory(vm)?; let r = match &vm.ext.files.get(fd)?.borrow().kind { FKind::File(h) => { let h = *h; vm.ext.files.fs.truncate(h, size) } _ => Ok(()) }; if r.is_err() { let _ = vm.ext.files.close(fd); } r.map(|_| fd) }
/// The same with something in it
pub fn filled(vm: &mut Vm, b: &[u8]) -> Result<i32, i32> { let fd = shared(vm, b.len() as u64)?; match vm.ext.files.write(fd, b, Some(0)) { Ok(n) if n == b.len() => Ok(fd), r => { let _ = vm.ext.files.close(fd); Err(r.err().unwrap_or(28)) } } }
/// How large it is, if this is such memory
pub fn shared_size(vm: &mut Vm, fd: i32) -> Option<u64> { if !vm.ext.files.get(fd).ok()?.borrow().path.starts_with("/data/local/tmp/.memfd") { return None; } vm.ext.files.fstat(fd).ok().map(|s| s.size) }
/// From now on nobody can write into it who does not do that already. What was taken away does not come back.
pub fn shared_prot(vm: &mut Vm, fd: i32, prot: i32) -> bool { let Ok(f) = vm.ext.files.get(fd) else { return false }; let mut f = f.borrow_mut(); if prot & 2 != 0 { return f.flags & 3 != 0; } f.flags &= !3; true }
pub fn new_fd(vm: &mut Vm, fd: i32) -> Ref {
    let c = vm.boot("Ljava/io/FileDescriptor;");
    let o = vm.heap.new_obj(c);
    let f = vm.field_off(c, "descriptor");
    vm.heap.w32(o, f, fd as u32);
    o
}
fn path(vm: &Vm, r: Ref) -> Result<String, Trap> { if r == 0 { err(NPE, "path == null") } else { Ok(vm.str_get(r)) } }

fn stat_obj(vm: &mut Vm, s: Stat) -> Ref {
    let tc = vm.boot("Landroid/system/StructTimespec;");
    let mut ts = |vm: &mut Vm, ms: i64| { let o = vm.heap.new_obj(tc); vm.set_field(o, "tv_sec", (ms / 1000) as u64); vm.set_field(o, "tv_nsec", (ms % 1000 * 1_000_000) as u64); o };
    let t = ts(vm, s.mtime);
    // everything belongs to who asks: some look whether a folder is their own before they put code there
    let me = vm.ext.uid() as u64;
    let c = vm.boot("Landroid/system/StructStat;");
    let o = vm.heap.new_obj(c);
    for (n, v) in [("st_dev", 1u64), ("st_ino", s.ino), ("st_mode", s.mode as u64), ("st_nlink", s.nlink as u64), ("st_uid", me), ("st_gid", me), ("st_size", s.size), ("st_blksize", 4096), ("st_blocks", (s.size + 511) / 512),
        ("st_mtime", (s.mtime / 1000) as u64), ("st_atime", (s.mtime / 1000) as u64), ("st_ctime", (s.mtime / 1000) as u64), ("st_atim", t as u64), ("st_mtim", t as u64), ("st_ctim", t as u64)] { vm.set_field(o, n, v); }
    o
}
/// Pointer and capacity of a byte[] or a direct ByteBuffer.
pub fn buf_ptr(vm: &Vm, o: Ref) -> *mut u8 {
    let c = vm.heap.class_of(o);
    if vm.heap.layouts[c as usize].kind == K_PRIM { return unsafe { vm.heap.ptr(o).add(8) }; }
    vm.get_field(o, "address") as usize as *mut u8
}
/// The same for `n` bytes from `off` on, for calls that apps make themselves: there may be no array, or a smaller one
pub fn part(vm: &Vm, o: Ref, off: i32, n: i32) -> Result<*mut u8, Trap> {
    if o == 0 { return err(NPE, "buffer == null"); }
    if vm.heap.layouts[vm.heap.class_of(o) as usize].kind == K_PRIM { vm.cut(o, off as u32, n.max(0) as u32)?; }
    Ok(unsafe { buf_ptr(vm, o).offset(off as isize) })
}
/// Is there a socket of the machine among what somebody waits for, and when does the first timer fire?
pub fn watch(f: &crate::vfs::Fd, (net, at): (bool, u64)) -> (bool, u64) {
    match &f.borrow().kind { FKind::Net(_) => (true, at), FKind::Timer(t, _) if *t != 0 => (net, at.min(*t)), FKind::Epoll(l) => l.iter().filter_map(|w| w.of.upgrade()).fold((net, at), |x, f| watch(&f, x)), _ => (net, at) }
}
/// Wait until something may have happened to them, at most until `until`. Whoever writes to a descriptor of ours wakes the thread.
pub fn nap(vm: &mut Vm, on: (bool, u64), until: u64) -> Trap {
    let until = until.min(on.1);
    if on.0 { return look_again(vm, until); }
    vm.t().wake_at = until;
    Trap::Block(Wait::Io(-1, false))
}
/// A thread waits for a socket of the machine. The host says when something has happened to any of them (`net_rang`), and then all
/// look again; now and then they do so anyway. Where the host says nothing they look again and again: often as long as there is
/// traffic, less often later. It does not count as busy (see `Vm::calm`).
pub fn look_again(vm: &mut Vm, until: u64) -> Trap {
    let ms = if vm.host.net_belled() { 250 } else { match vm.host.net_quiet() / 1_000_000 { 0..=299 => 3, 300..=1999 => 5, 2000..=9999 => 10, _ => 25 } };
    let at = until.min(vm.host.now() + ms * 1_000_000);
    vm.t().wake_at = at;
    Trap::Block(Wait::Io(-2, false))
}
pub fn wake_io(vm: &mut Vm) {
    vm.ext.files.stirred = false;
    for h in std::mem::take(&mut vm.ext.files.lost) { vm.host.net_close(h); }
    vm.ext.files.watch.rang.set(false);
    let lp = &vm.ext.fw.loopers;
    let (mut out, mut home) = (0, false);
    for t in vm.threads.iter_mut().flatten() {
        if match t.wait { Wait::Io(..) => true, Wait::Poll(l) => !lp[l as usize].fds.is_empty() || !lp[l as usize].heard.is_empty(), _ => false } { t.wait = Wait::None; t.wake_at = u64::MAX; if t.out { out += 1; } else { home = true; } }
    }
    crate::hands::woken(vm, out, home);
}

/// How much can be read from it right now (FIONREAD).
pub fn avail(vm: &mut Vm, fd: i32) -> Result<u32, i32> {
    let f = vm.ext.files.get(fd)?;
    let f = f.borrow();
    let n = match &f.kind {
        FKind::Net(h) => vm.host.net_avail(*h) as u64,
        FKind::Chan(Some(q), _) => q.borrow().len() as u64,
        FKind::Ear(e) => e.borrow().news.iter().map(|n| n.size() as u64).sum(),
        FKind::File(_) | FKind::Bytes(_) | FKind::Made(_) => vm.ext.files.fstat(fd)?.size.saturating_sub(f.pos),
        _ => 0,
    };
    Ok(n.min(i32::MAX as u64) as u32)
}
/// A map of a file that an app makes: a copy of that part. Nobody would see what is written into it, so that is not possible, as with the kernel's own (FUSE).
fn copied(vm: &mut Vm, name: &str, fd: i32, off: u64, len: usize, write: bool, all: bool) -> Result<Option<u64>, Trap> {
    if !crate::fw::proxy::is(vm, fd) { return Ok(None); }
    if write && all { return errno(vm, name, 19); }
    let c = match crate::fw::proxy::real(vm, fd, off, len as u64) { Ok(Some(c)) => c, Ok(None) => return Ok(None), Err(Ok(t)) => return Err(t), Err(Err(e)) => return errno(vm, name, e) };
    let r = match vm.ext.files.get(c).map(|f| if let FKind::File(h) = f.borrow().kind { h } else { 0 }) { Ok(h) => { let _ = vm.ext.files.fs.truncate(h, len as u64); vm.ext.files.fs.map(h, 0, len, write, false) } Err(e) => Err(e) };
    let _ = vm.ext.files.close(c);
    match r { Ok(p) => Ok(Some(p as u64)), Err(e) => errno(vm, name, e) }
}
fn do_read(vm: &mut Vm, name: &str, fd: i32, p: *mut u8, n: i32, at: Option<u64>) -> NRes {
    let b = unsafe { std::slice::from_raw_parts_mut(p, n.max(0) as usize) };
    let host = &mut *vm.host as *mut dyn Host;
    if let Ok(f) = vm.ext.files.get(fd) { if let FKind::Net(h) = f.borrow().kind { return net_read(vm, name, h, b, f.borrow().flags); } }
    match vm.ext.files.read(fd, b, at, &mut |b| unsafe { (*host).random(b) }) {
        Ok(Some(n)) => Ok(n as u64),
        Ok(None) => {
            let nb = vm.ext.files.get(fd).map_or(true, |f| f.borrow().flags & O_NONBLOCK != 0);
            if nb { return no(vm, name, EAGAIN); }
            Err(Trap::Block(Wait::Io(fd, false)))
        }
        Err(MADE) => match crate::fw::proxy::native(vm, |vm, new| crate::fw::proxy::read(vm, fd, &[(b.as_mut_ptr(), b.len())], at, new))? { Ok(n) => Ok(n as u64), Err(e) => no(vm, name, e) },
        Err(e) => no(vm, name, e),
    }
}
/// Several pieces of a file that an app makes are one question: whoever has some of them already cannot begin anew when the next one takes time.
fn made(vm: &mut Vm, name: &str, fd: i32, w: bool, l: Vec<(*mut u8, usize)>) -> NRes {
    let r = crate::fw::proxy::native(vm, |vm, new| if w { crate::fw::proxy::write(vm, fd, &l, None, new) } else { crate::fw::proxy::read(vm, fd, &l, None, new) })?;
    if w { wake_io(vm); }
    match r { Ok(n) => Ok(n as u64), Err(e) => no(vm, name, e) }
}
fn net_read(vm: &mut Vm, name: &str, h: i32, b: &mut [u8], flags: i32) -> NRes {
    match vm.host.net_recv(h, b, false) {
        Ok((n, _)) => Ok(n as u64),
        Err(EAGAIN) if flags & O_NONBLOCK == 0 => Err(look_again(vm, u64::MAX)),
        Err(e) => no(vm, name, e),
    }
}
fn do_write(vm: &mut Vm, name: &str, fd: i32, p: *const u8, n: i32, at: Option<u64>) -> NRes {
    let b = unsafe { std::slice::from_raw_parts(p, n.max(0) as usize) };
    if let Ok(f) = vm.ext.files.get(fd) {
        let f = f.borrow();
        match f.kind {
            FKind::Log(p) => { let s = String::from_utf8_lossy(b); let s = s.trim_end_matches('\n'); if !s.is_empty() { let s = s.to_string(); drop(f); vm.log(p, if p == 4 { "System.out" } else { "System.err" }, &s); } return Ok(n as u64); }
            FKind::Net(h) => { let nb = f.flags & O_NONBLOCK != 0; drop(f); return match vm.host.net_send(h, b, None) { Ok(n) => Ok(n as u64), Err(EAGAIN) if !nb => Err(look_again(vm, u64::MAX)), Err(e) => no(vm, name, e) }; }
            _ => {}
        }
    }
    let r = match vm.ext.files.write(fd, b, at) { Err(EAGAIN) if vm.ext.files.get(fd).is_ok_and(|f| f.borrow().patient()) => return Err(Trap::Block(Wait::Io(fd, true))), Err(MADE) => match crate::fw::proxy::native(vm, |vm, new| crate::fw::proxy::write(vm, fd, &[(b.as_ptr() as *mut u8, b.len())], at, new))? { Ok(n) => n, Err(e) => return no(vm, name, e) }, Err(e) => return no(vm, name, e), Ok(r) => r };
    wake_io(vm);
    Ok(r as u64)
}
pub fn inet(vm: &mut Vm, host: Option<&str>, ip: &[u8]) -> Ref {
    // an address of the old kind in the clothes of the new one is one of the old kind
    let ip = if ip.len() == 16 && ip[..12] == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255] { &ip[12..] } else { ip };
    let v6 = ip.len() == 16;
    let c = vm.boot(if v6 { "Ljava/net/Inet6Address;" } else { "Ljava/net/Inet4Address;" });
    let o = vm.heap.new_obj(c);
    let hc = vm.boot("Ljava/net/InetAddress$InetAddressHolder;");
    let h = vm.heap.new_obj(hc);
    vm.set_field(h, "family", if v6 { 10 } else { 2 });
    if !v6 { vm.set_field(h, "address", u32::from_be_bytes(ip.try_into().unwrap()) as u64); }
    if let Some(n) = host { let s = vm.str_new(n); vm.set_field(h, "hostName", s as u64); vm.set_field(h, "originalHostName", s as u64); }
    vm.set_field(o, "holder", h as u64);
    if v6 {
        let hc = vm.boot("Ljava/net/Inet6Address$Inet6AddressHolder;");
        let h = vm.heap.new_obj(hc);
        let b = vm.arr_bytes(ip);
        vm.set_field(h, "ipaddress", b as u64);
        vm.set_field(h, "this$0", o as u64);
        vm.set_field(o, "holder6", h as u64);
    }
    o
}
/// An address in digits, as inet_pton reads it: four numbers, where a zero in front means nothing, or the new kind, maybe with an interface behind it
pub fn numeric(h: &str) -> Option<(Vec<u8>, u32)> {
    let old: Vec<&str> = h.split('.').collect();
    if old.len() == 4 && old.iter().all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())) { return old.iter().map(|x| x.trim_start_matches('0')).map(|x| if x.is_empty() { Some(0) } else { x.parse::<u8>().ok() }).collect::<Option<Vec<u8>>>().map(|v| (v, 0)); }
    let (a, scope) = match h.split_once('%') { Some((a, "lo")) => (a, 1), Some((a, "wlan0")) => (a, 2), Some((a, n)) => (a, n.parse().ok()?), None => (h, 0) };
    a.parse::<std::net::Ipv6Addr>().ok().map(|a| (a.octets().to_vec(), scope))
}
fn inet_of(vm: &mut Vm, (ip, scope): (Vec<u8>, u32)) -> Ref {
    let o = inet(vm, None, &ip);
    if scope != 0 && ip.len() == 16 { let h = vm.get_field(o, "holder6") as Ref; if h != 0 { vm.set_field(h, "scope_id", scope as u64); vm.set_field(h, "scope_id_set", 1); } }
    o
}
pub fn inet_bytes(vm: &Vm, o: Ref) -> Vec<u8> {
    let h = vm.get_field(o, "holder") as Ref;
    if vm.get_field(h, "family") == 2 { return (vm.get_field(h, "address") as u32).to_be_bytes().to_vec(); }
    let h = vm.get_field(o, "holder6") as Ref;
    vm.heap.bytes(vm.get_field(h, "ipaddress") as Ref).to_vec()
}

/// Addresses of a name. Without network a phone says no after a moment, and by then its main thread, which is many
/// times as fast as ours, has drawn the page that asked. Some apps lose their error message if it comes before
/// that page. So a no takes 25 ms and waits until the main thread has no message left, for ten seconds at most; for
/// one if that thread waits for something else, maybe for this.
pub fn resolve(vm: &mut Vm, h: &str) -> Result<Vec<Vec<u8>>, i32> {
    let r = vm.host.resolve(h);
    if r != Err(EAGAIN) { vm.ext.files.trail.add(format!("name {h}: {}", match &r { Ok(l) => format!("{} addresses", l.len()), Err(e) => format!("error {e}") })); }
    if r != Err(2) || vm.t().id == vm.main_tid || !vm.props.iter().any(|p| p.0 == "tinydroid.net" && p.1 == "false") { return r; }
    let now = vm.host.now();
    let most = 25_000_000 + match vm.threads[vm.main_tid as usize].as_ref().map_or(Wait::Never, |t| t.wait) { Wait::None => 10, Wait::Poll(_) | Wait::Never => 0, _ => 1 } * 1_000_000_000;
    let l = &mut vm.ext.fw.asked;
    match l.iter().position(|x| x.0 == h) {
        None => { l.push((h.into(), now)); Err(EAGAIN) }
        Some(i) => { let d = now - l[i].1; if d < most { return Err(EAGAIN); } l.swap_remove(i); r }
    }
}
pub fn register(n: &mut Nats) {
    n.class("Landroid/system/OsConstants;");
    n.n("initConstants", |vm, _| {
        let c = vm.boot("Landroid/system/OsConstants;");
        for (k, v) in crate::osconst::OS { if let Some(f) = vm.find_field(c, k.as_bytes(), None) { vm.static_set(f, *v as i64 as u64); } }
        Ok(0)
    });
    n.class("Llibcore/io/Linux;");
    n.n("open", |vm, a| {
        let p = path(vm, a.r(1))?;
        vm.ext.files.patient = Some(vm.t().id);
        let r = crate::a64::proc::open_path(vm, &p, a.i(2), a.u(3)); let fd = sys!(vm, "open", r);
        Ok(new_fd(vm, fd) as u64)
    });
    n.n("close", |vm, a| {
        let fd = fd_int(vm, a.r(1));
        let c = vm.heap.class_of(a.r(1));
        let o = vm.field_off(c, "descriptor");
        vm.heap.w32(a.r(1), o, -1i32 as u32);
        sys!(vm, "close", crate::a64::proc::close(vm, fd));
        Ok(0)
    });
    n.n("android_fdsan_exchange_owner_tag", |_, _| Ok(0));
    n.n("android_fdsan_get_owner_tag", |_, _| Ok(0));
    n.n("android_fdsan_get_tag_type", |vm, _| Ok(vm.str_new("unknown") as u64));
    n.n("android_fdsan_get_tag_value", |_, _| Ok(0));
    n.n("readBytes", |vm, a| { let p = part(vm, a.r(2), a.i(3), a.i(4))?; do_read(vm, "read", fd_int(vm, a.r(1)), p, a.i(4), None) });
    n.n("preadBytes", |vm, a| { let p = part(vm, a.r(2), a.i(3), a.i(4))?; do_read(vm, "pread", fd_int(vm, a.r(1)), p, a.i(4), Some(a.j(5) as u64)) });
    n.n("writeBytes", |vm, a| { let p = part(vm, a.r(2), a.i(3), a.i(4))?; do_write(vm, "write", fd_int(vm, a.r(1)), p, a.i(4), None) });
    n.n("pwriteBytes", |vm, a| { let p = part(vm, a.r(2), a.i(3), a.i(4))?; do_write(vm, "pwrite", fd_int(vm, a.r(1)), p, a.i(4), Some(a.j(5) as u64)) });
    // (fd, buffer, offset, count, flags, address, port)
    n.n("sendtoBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;IIILjava/net/InetAddress;I)I", |vm, a| {
        let p = part(vm, a.r(2), a.i(3), a.i(4))?;
        let fd = fd_int(vm, a.r(1));
        if a.r(6) != 0 { if let Ok(f) = vm.ext.files.get(fd) { if let FKind::Net(h) = f.borrow().kind { let ip = inet_bytes(vm, a.r(6)); let b = unsafe { std::slice::from_raw_parts(p, a.i(4).max(0) as usize) }; return match vm.host.net_send(h, b, Some((&ip, a.u(7) as u16))) { Ok(n) => Ok(n as u64), Err(e) => errno(vm, "sendto", e) }; } } }
        do_write(vm, "sendto", fd, p, a.i(4), None)
    });
    n.n("sendtoBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;IIILjava/net/SocketAddress;)I", |vm, a| { let p = part(vm, a.r(2), a.i(3), a.i(4))?; do_write(vm, "sendto", fd_int(vm, a.r(1)), p, a.i(4), None) });
    n.n("recvfromBytes", |vm, a| {
        let p = part(vm, a.r(2), a.i(3), a.i(4))?;
        let fd = fd_int(vm, a.r(1));
        if a.r(6) != 0 { if let Ok(f) = vm.ext.files.get(fd) { let nb = f.borrow().flags & O_NONBLOCK != 0; if let FKind::Net(h) = f.borrow().kind {
            let b = unsafe { std::slice::from_raw_parts_mut(p, a.i(4).max(0) as usize) };
            return match vm.host.net_recv(h, b, a.i(5) & 2 != 0) {
                Ok((n, from)) => { if let Some((ip, port)) = from { let o = inet(vm, None, &ip); let hd = vm.get_field(a.r(6), "holder") as Ref; vm.set_field(hd, "addr", o as u64); vm.set_field(hd, "port", port as u64); } Ok(n as u64) }
                Err(EAGAIN) if !nb => Err(look_again(vm, u64::MAX)),
                Err(e) => errno(vm, "recvfrom", e),
            };
        } } }
        do_read(vm, "recvfrom", fd, p, a.i(4), None)
    });
    fn vectors(vm: &mut Vm, a: A, w: bool) -> NRes {
        // (fd, buffers, offsets, byte counts): one after the other, stop at the first short one
        let (bs, os, cs) = (a.r(2), a.r(3), a.r(4));
        let mut all = 0;
        let fd = fd_int(vm, a.r(1));
        if crate::fw::proxy::is(vm, fd) { let l = (0..vm.heap.len(bs)).map(|i| (unsafe { buf_ptr(vm, vm.heap.aget(bs, i)).add(vm.heap.r32(os, 8 + i * 4) as usize) }, (vm.heap.r32(cs, 8 + i * 4) as i32).max(0) as usize)).collect(); return made(vm, if w { "writev" } else { "readv" }, fd, w, l); }
        for i in 0..vm.heap.len(bs) {
            let (b, o, c) = (vm.heap.aget(bs, i), vm.heap.r32(os, 8 + i * 4), vm.heap.r32(cs, 8 + i * 4) as i32);
            if c == 0 { continue; }
            let p = unsafe { buf_ptr(vm, b).add(o as usize) };
            let r = if w { do_write(vm, "writev", fd_int(vm, a.r(1)), p, c, None) } else { do_read(vm, "readv", fd_int(vm, a.r(1)), p, c, None) };
            match r { Ok(n) => { all += n; if n < c as u64 { break; } } Err(_) if all > 0 => break, Err(e) => return Err(e) }
        }
        Ok(all)
    }
    n.n("readv", |vm, a| vectors(vm, a, false));
    n.n("writev", |vm, a| vectors(vm, a, true));
    n.n("lseek", |vm, a| Ok(sys!(vm, "lseek", vm.ext.files.seek(fd_int(vm, a.r(1)), a.j(2), a.i(4)))));
    n.n("stat", |vm, a| { let p = path(vm, a.r(1))?; let s = sys!(vm, "stat", crate::a64::proc::stat_path(vm, &p, true)); Ok(stat_obj(vm, s) as u64) });
    n.n("lstat", |vm, a| { let p = path(vm, a.r(1))?; let s = sys!(vm, "lstat", crate::a64::proc::stat_path(vm, &p, false)); Ok(stat_obj(vm, s) as u64) });
    n.n("fstat", |vm, a| { let s = sys!(vm, "fstat", vm.ext.files.fstat(fd_int(vm, a.r(1)))); Ok(stat_obj(vm, s) as u64) });
    n.n("access", |vm, a| { let p = path(vm, a.r(1))?; sys!(vm, "access", crate::a64::proc::may(vm, &p, a.i(2))); Ok(1) });
    n.n("chmod", |vm, a| { let p = path(vm, a.r(1))?; sys!(vm, "chmod", crate::a64::proc::chmod(vm, &p, a.u(2))); Ok(0) });
    n.n("fchmod", |vm, a| { let fd = fd_int(vm, a.r(1)); sys!(vm, "fchmod", crate::a64::proc::fchmod(vm, fd, a.u(2))); Ok(0) });
    n.n("mkdir", |vm, a| { let p = path(vm, a.r(1))?; let t = vm.t().id; vm.ext.files.fs.patience(t); sys!(vm, "mkdir", vm.ext.files.fs.mkdir(&p)); Ok(0) });
    n.n("remove", |vm, a| { let p = path(vm, a.r(1))?; let t = vm.t().id; vm.ext.files.fs.patience(t); sys!(vm, "remove", vm.ext.files.fs.remove(&p, None)); Ok(0) });
    n.n("unlink", |vm, a| { let p = path(vm, a.r(1))?; let t = vm.t().id; vm.ext.files.fs.patience(t); sys!(vm, "unlink", vm.ext.files.fs.remove(&p, Some(false))); Ok(0) });
    n.n("rename", |vm, a| { let p = path(vm, a.r(1))?; let q = path(vm, a.r(2))?; let t = vm.t().id; vm.ext.files.fs.patience(t); sys!(vm, "rename", vm.ext.files.fs.rename(&p, &q)); Ok(0) });
    n.n("readlink", |vm, a| { let p = path(vm, a.r(1))?; let s = sys!(vm, "readlink", match crate::a64::proc::proc_link(vm, &p) { Some(s) => Ok(s), None => vm.ext.files.fs.readlink(&p) }); Ok(vm.str_new(&s) as u64) });
    n.n("realpath", |vm, a| { let p = path(vm, a.r(1))?; sys!(vm, "realpath", crate::a64::proc::stat_path(vm, &p, true)); let s = vm.ext.files.real(&p); Ok(vm.str_new(&s) as u64) });
    for s in ["chown", "lchown", "fchown", "setsockoptLinger", "setsockoptByte", "setsockoptGroupReq", "setsockoptIpMreqn", "madvise", "msync", "mlock", "munlock", "tcdrain", "prctl"] { n.n(s, |_, _| Ok(0)); }
    n.n("ftruncate", |vm, a| { let fd = fd_int(vm, a.r(1)); let f = sys!(vm, "ftruncate", vm.ext.files.get(fd)); let h = if let FKind::File(h) = f.borrow().kind { h } else { return errno(vm, "ftruncate", EINVAL) }; sys!(vm, "ftruncate", vm.ext.files.fs.truncate(h, a.j(2) as u64)); Ok(0) });
    n.n("posix_fallocate", |vm, a| { let fd = fd_int(vm, a.r(1)); sys!(vm, "posix_fallocate", vm.ext.files.reserve(fd, a.j(2) as i64, a.j(4) as i64)); Ok(0) });
    for s in ["fsync", "fdatasync"] { n.n(s, |vm, a| { let fd = fd_int(vm, a.r(1)); match crate::fw::proxy::native(vm, |vm, new| crate::fw::proxy::sync(vm, fd, new))? { Ok(_) => Ok(0), Err(e) => errno(vm, "fsync", e) } }); }
    n.n("dup", |vm, a| { let f = sys!(vm, "dup", vm.ext.files.get(fd_int(vm, a.r(1)))); let fd = vm.ext.files.add_fd(f); Ok(new_fd(vm, fd) as u64) });
    // (Java ends every connection this way: first its number becomes that of something that has ended already, for those who still wait for it, and then it is closed)
    n.n("dup2", |vm, a| { let (fd, t) = (fd_int(vm, a.r(1)), a.i(2)); let f = sys!(vm, "dup2", vm.ext.files.get(fd)); if !(0..32768).contains(&t) { return errno(vm, "dup2", EBADF); } if t != fd { crate::a64::proc::put(vm, f, t as usize); } Ok(new_fd(vm, t) as u64) });
    n.n("fcntlVoid", |vm, a| fcntl(vm, a.r(1), a.i(2), 0));
    n.n("fcntlInt", |vm, a| fcntl(vm, a.r(1), a.i(2), a.i(3)));
    // F_GETLK: nobody is in the way, locks are between processes
    n.n("fcntlFlock", |vm, a| { if matches!(a.i(2), 5 | 12 | 36) && a.r(3) != 0 { vm.set_field(a.r(3), "l_type", 2); } Ok(0) });
    n.n("pipe2", |vm, a| {
        let q = Rc::new(RefCell::new(Default::default()));
        let r = vm.ext.files.add(OpenFile { kind: FKind::Chan(Some(q.clone()), None), pos: 0, flags: a.i(1), path: String::new() });
        let w = vm.ext.files.add(OpenFile { kind: FKind::Chan(None, Some(q)), pos: 0, flags: a.i(1), path: String::new() });
        let (r, w) = (new_fd(vm, r), new_fd(vm, w));
        let c = vm.boot("Ljava/io/FileDescriptor;");
        let c = vm.array_of(c);
        Ok(vm.arr_refs(c, &[r, w]) as u64)
    });
    n.n("socketpair", |vm, a| {
        let (x, y) = (Rc::new(RefCell::new(Default::default())), Rc::new(RefCell::new(Default::default())));
        for (r, i, o) in [(a.r(4), x.clone(), y.clone()), (a.r(5), y, x)] {
            let fd = vm.ext.files.add(OpenFile { kind: FKind::Chan(Some(i), Some(o)), pos: 0, flags: 2, path: String::new() });
            vm.set_field(r, "descriptor", fd as u64);
        }
        Ok(0)
    });
    n.n("memfd_create", |vm, _| { let fd = sys!(vm, "memfd_create", memory(vm)); Ok(new_fd(vm, fd) as u64) });
    n.n("mmap", |vm, a| {
        // (addr J, len J, prot, flags, fd, off J)
        let (len, prot, fl) = (a.j(3) as usize, a.i(5), a.i(6));
        if a.r(7) == 0 || fl & 0x20 != 0 { return Ok(crate::nalloc(vm, len)); }
        let fd = fd_int(vm, a.r(7));
        if let Some(r) = copied(vm, "mmap", fd, a.j(8) as u64, len, prot & 2 != 0, fl & 1 != 0)? { return Ok(r); }
        let f = sys!(vm, "mmap", vm.ext.files.get(fd_int(vm, a.r(7))));
        let b = f.borrow();
        match &b.kind {
            // shared memory that may only be read
            FKind::File(_) if prot & 2 != 0 && fl & 1 != 0 && b.flags & 3 == 0 => errno(vm, "mmap", 13),
            FKind::File(h) => { let h = *h; let r = vm.ext.files.fs.map(h, a.j(8) as u64, len, prot & 2 != 0, fl & 1 != 0); Ok(sys!(vm, "mmap", r) as u64) }
            FKind::Bytes(d) => Ok(d.as_ptr() as u64 + a.j(8) as u64),
            _ => errno(vm, "mmap", 19),
        }
    });
    n.n("munmap", |vm, a| { let p = a.j(1) as u64; if vm.ext.nmem.contains_key(&p) { crate::nfree(vm, p); } else { vm.ext.files.fs.unmap(p as usize as *mut u8, a.j(3) as usize); } Ok(0) });
    n.n("getpid", |_, _| Ok(4321));
    n.n("kill", |vm, a| if crate::fw::os::kill(vm, a.i(1), a.i(2))? { Ok(0) } else { errno(vm, "kill", 3) });
    n.n("getppid", |_, _| Ok(1));
    n.n("gettid", |vm, _| Ok(vm.tid() as u64));
    n.n("getuid", |vm, _| Ok(vm.ext.uid() as u64));
    n.n("geteuid", |vm, _| Ok(vm.ext.uid() as u64));
    n.n("getgid", |vm, _| Ok(vm.ext.uid() as u64));
    n.n("getegid", |vm, _| Ok(vm.ext.uid() as u64));
    n.n("getenv", |vm, a| { let k = path(vm, a.r(1))?; let v = crate::a64::proc::environ(vm).iter().find_map(|s| s.strip_prefix(&k)?.strip_prefix('=').map(String::from)); Ok(v.map_or(0, |v| vm.str_new(&v)) as u64) });
    n.n("environ", |vm, _| { let v = crate::a64::proc::environ(vm); Ok(vm.arr_strs(&v) as u64) });
    // (name, value, may it replace another one?)
    n.n("setenv", |vm, a| {
        let (k, v) = (path(vm, a.r(1))?, path(vm, a.r(2))?);
        if k.is_empty() || k.contains('=') { return errno(vm, "setenv", EINVAL); }
        if a.z(3) || !crate::a64::proc::environ(vm).iter().any(|s| s.strip_prefix(&k).is_some_and(|r| r.starts_with('='))) { crate::a64::proc::set_environ(vm, &k, Some(&v)); }
        Ok(0)
    });
    n.n("unsetenv", |vm, a| { let k = path(vm, a.r(1))?; if k.is_empty() || k.contains('=') { return errno(vm, "unsetenv", EINVAL); } crate::a64::proc::set_environ(vm, &k, None); Ok(0) });
    let pw: NativeFn = |vm, _| {
        let c = vm.boot("Landroid/system/StructPasswd;");
        let o = vm.heap.new_obj(c);
        for (k, v) in [("pw_name", "u0_a1"), ("pw_dir", "/data"), ("pw_shell", "/system/bin/sh")] { let s = vm.str_new(v); vm.set_field(o, k, s as u64); }
        let u = vm.ext.uid() as u64;
        vm.set_field(o, "pw_uid", u);
        vm.set_field(o, "pw_gid", u);
        Ok(o as u64)
    };
    n.n("getpwuid", pw);
    n.n("getpwnam", pw);
    n.n("uname", |vm, _| {
        let c = vm.boot("Landroid/system/StructUtsname;");
        let o = vm.heap.new_obj(c);
        for (k, v) in [("sysname", "Linux"), ("nodename", "localhost"), ("release", "5.4.0-tinydroid"), ("version", "#1 SMP PREEMPT"), ("machine", "aarch64")] { let s = vm.str_new(v); vm.set_field(o, k, s as u64); }
        Ok(o as u64)
    });
    n.n("sysconf", |vm, a| Ok(match a.i(1) { 6 => 100, 39 | 40 => 4096, 96 | 97 => crate::fw::os::cores(vm) as u64, 98 => 65536, 99 => 32768, _ => -1i64 as u64 }));
    n.n("strerror", |vm, a| { let s = why(a.i(1)); Ok(vm.str_new(&s) as u64) });
    n.n("strsignal", |vm, a| { let s = format!("Signal {}", a.i(1)); Ok(vm.str_new(&s) as u64) });
    n.n("gai_strerror", |vm, a| Ok(vm.str_new(match a.i(1) { 2 => "Temporary failure in name resolution", 5 => "ai_family not supported", 8 => "hostname nor servname provided, or not known", _ => "No address associated with hostname" }) as u64));
    n.n("statvfs", statvfs);
    n.n("fstatvfs", statvfs);
    n.n("getxattr", |vm, _| errno(vm, "getxattr", 61));
    n.n("listxattr", |vm, _| Ok(vm.arr_strs(&[]) as u64));
    n.n("umaskImpl", |_, _| Ok(0o77));
    n.n("isatty", |vm, a| { let fd = fd_int(vm, a.r(1)); Ok(crate::vfs::pty_of(&vm.ext.files, fd).is_some() as u64) });
    n.n("inet_pton", |vm, a| {
        let s = path(vm, a.r(2))?;
        Ok(match numeric(&s) { Some(x) if x.1 == 0 && (x.0.len() == 16) == (a.i(1) == 10) => inet_of(vm, x), _ => 0 } as u64)
    });
    n.n("android_getaddrinfo", |vm, a| {
        let h = path(vm, a.r(1))?;
        let c = vm.boot("Ljava/net/InetAddress;");
        let c = vm.array_of(c);
        if let Some(x) = numeric(&h) { let o = inet_of(vm, x); return Ok(vm.arr_refs(c, &[o]) as u64); }
        // only digits would have done (AI_NUMERICHOST)
        if a.r(2) != 0 && vm.get_field(a.r(2), "ai_flags") & 4 != 0 { return gai(vm, "android_getaddrinfo", 8); }
        if h == "ip6-localhost" { let o = inet(vm, None, &std::net::Ipv6Addr::LOCALHOST.octets()); return Ok(vm.arr_refs(c, &[o]) as u64); }
        match resolve(vm, &h) {
            Err(EAGAIN) => Err(look_again(vm, u64::MAX)),
            Ok(v) if !v.is_empty() => { let v: Vec<Ref> = v.iter().map(|ip| inet(vm, Some(&h), ip)).collect(); Ok(vm.arr_refs(c, &v) as u64) }
            _ => gai(vm, "android_getaddrinfo", 7),
        }
    });
    /// The resolver has found nothing.
    fn gai(vm: &mut Vm, what: &str, code: u32) -> NRes {
        let c = vm.boot("Landroid/system/GaiException;");
        let o = vm.heap.new_obj(c);
        let s = vm.str_new(what);
        let m = vm.method(c, "<init>", "(Ljava/lang/String;I)V");
        Err(Trap::call(m, &[o, s, code]).then(|_, st, _| Err(Trap::Throw(st[0])), &[o], 1))
    }
    n.n("getnameinfo", |vm, a| {
        // Inet6Address asks here for its digits; a name for them has only this device itself, there is nobody to ask for others
        if a.r(1) == 0 { return err(NPE, "address == null"); }
        let b = inet_bytes(vm, a.r(1));
        let ip: std::net::IpAddr = match (<[u8; 4]>::try_from(&b[..]), <[u8; 16]>::try_from(&b[..])) { (Ok(x), _) => x.into(), (_, Ok(x)) => x.into(), _ => return gai(vm, "getnameinfo", 5) };
        let (digits, named) = (a.i(2) & 2 != 0, a.i(2) & 4 != 0);
        if !digits && ip.is_loopback() { return Ok(vm.str_new(if b.len() == 4 { "localhost" } else { "ip6-localhost" }) as u64); }
        if !digits && named { return gai(vm, "getnameinfo", 8); }
        let mut s = match ip { std::net::IpAddr::V6(x) if b[..12] == [0; 12] && b[12..14] != [0; 2] => format!("::{}", std::net::Ipv4Addr::from(u32::from_be_bytes(x.octets()[12..].try_into().unwrap()))), ip => ip.to_string() };
        if ip.is_ipv6() { let h = vm.get_field(a.r(1), "holder6") as Ref; match vm.get_field(h, "scope_id") as u32 { 0 => {} 1 => s += "%lo", 2 => s += "%wlan0", n => s += &format!("%{n}") } }
        Ok(vm.str_new(&s) as u64)
    });
    n.n("socket", |vm, a| {
        if a.i(1) == 1 { let fd = vm.ext.files.unix(2); return Ok(new_fd(vm, fd) as u64); }
        let k = match vm.host.net_socket(a.i(1), a.i(2)) { Ok(h) => FKind::Net(h), Err(e) => return errno(vm, "socket", e) };
        let fd = vm.ext.files.add(OpenFile { kind: k, pos: 0, flags: 2, path: String::new() });
        Ok(new_fd(vm, fd) as u64)
    });
    n.n("connect(Ljava/io/FileDescriptor;Ljava/net/InetAddress;I)V", |vm, a| {
        if a.r(2) == 0 { return err(NPE, "address == null"); }
        let ip = inet_bytes(vm, a.r(2));
        let f = sys!(vm, "connect", vm.ext.files.get(fd_int(vm, a.r(1))));
        // (106: already connected, to somebody within the device)
        let h = if let FKind::Net(h) = f.borrow().kind { h } else { return errno(vm, "connect", if matches!(f.borrow().kind, FKind::Chan(..)) { 106 } else { 88 }) };
        vm.ext.files.trail.add(format!("connect {ip:?} port {}", a.u(3) as u16));
        if crate::a64::proc::inside(vm, fd_int(vm, a.r(1)), &ip, a.u(3) as u16) { return Ok(0); }
        match vm.host.net_connect(h, &ip, a.u(3) as u16) {
            Ok(()) => Ok(0),
            Err(EAGAIN) | Err(115) if f.borrow().flags & O_NONBLOCK == 0 => Err(look_again(vm, u64::MAX)),
            Err(e) => errno(vm, "connect", e),
        }
    });
    /// Bytes of an android.system.UnixSocketAddress.
    fn sun_path(vm: &Vm, a: Ref) -> Option<Vec<u8>> { if a == 0 || vm.cls(vm.heap.class_of(a)).desc() != b"Landroid/system/UnixSocketAddress;" { return None; } let p = vm.get_field(a, "sun_path") as Ref; if p == 0 { None } else { Some(vm.heap.bytes(p).to_vec()) } }
    n.n("connect(Ljava/io/FileDescriptor;Ljava/net/SocketAddress;)V", |vm, a| {
        if a.r(2) != 0 && vm.cls(vm.heap.class_of(a.r(2))).desc() == b"Ljava/net/InetSocketAddress;" {
            let h = vm.get_field(a.r(2), "holder") as Ref;
            let (ip, port) = (vm.get_field(h, "addr") as Ref, vm.get_field(h, "port") as u32);
            // (a datagram socket and no port: somebody only wants to know whether there is a way, and Windows calls that a mistake)
            if port == 0 && ip != 0 && inet_bytes(vm, ip).len() == 4 { return Ok(0); }
            let m = vm.method(vm.heap.class_of(a.r(0)), "connect", "(Ljava/io/FileDescriptor;Ljava/net/InetAddress;I)V");
            return Err(Trap::call(m, &[a.r(0), a.r(1), ip, port]));
        }
        let fd = fd_int(vm, a.r(1));
        let r = match sun_path(vm, a.r(2)) { Some(p) => vm.ext.files.unix_connect(fd, &p), None => Err(111) };
        wake_io(vm);
        match r { Ok(()) => Ok(0), Err(e) => errno(vm, "connect", e) }
    });
    n.n("listen", |vm, a| { let fd = fd_int(vm, a.r(1)); match crate::a64::proc::listen(vm, fd) { Ok(()) => Ok(0), Err(e) => errno(vm, "listen", e) } });
    n.n("accept", |vm, a| {
        let fd = fd_int(vm, a.r(1));
        match vm.ext.files.unix_accept(fd, 0) {
            Ok(Some(n)) => {
                // who is it?
                let who = if a.r(2) == 0 { 0 } else { vm.get_field(a.r(2), "holder") as Ref };
                if let (Some((ip, port)), true) = (vm.ext.files.tcp_end(n, true), who != 0) { let o = inet(vm, None, &ip); vm.set_field(who, "addr", o as u64); vm.set_field(who, "port", port as u64); }
                Ok(new_fd(vm, n) as u64)
            }
            Ok(None) if vm.ext.files.get(fd).is_ok_and(|f| !f.borrow().patient()) => errno(vm, "accept", EAGAIN),
            Ok(None) => { let t = vm.t(); t.wake_at = u64::MAX; Err(Trap::Block(Wait::Io(fd, false))) }
            Err(e) => errno(vm, "accept", e),
        }
    });
    n.n("bind(Ljava/io/FileDescriptor;Ljava/net/InetAddress;I)V", |vm, a| {
        if a.r(2) == 0 { return err(NPE, "address == null"); }
        let (fd, ip) = (fd_int(vm, a.r(1)), inet_bytes(vm, a.r(2)));
        match crate::a64::proc::bind(vm, fd, &ip, a.u(3) as u16) { Ok(()) => Ok(0), Err(e) => errno(vm, "bind", e) }
    });
    n.n("bind(Ljava/io/FileDescriptor;Ljava/net/SocketAddress;)V", |vm, a| { let fd = fd_int(vm, a.r(1)); let r = match sun_path(vm, a.r(2)) { Some(p) => vm.ext.files.unix_bind(fd, &p), None => Err(EACCES) }; match r { Ok(()) => Ok(0), Err(e) => errno(vm, "bind", e) } });
    n.n("getsockoptInt", |vm, a| {
        let fd = fd_int(vm, a.r(1));
        if a.i(2) == 1 && a.i(3) == 4 { if let Ok(f) = vm.ext.files.get(fd) { if let FKind::Net(h) = f.borrow().kind { return Ok(vm.host.net_error(h) as u64); } } return Ok(0); }
        if a.i(2) == 1 { if let Some(v) = crate::a64::proc::about(vm, fd, a.i(3)) { return Ok(v as u64); } }
        // programs make buffers as large as they are told that those of the machine are, and Linux says twice what it was asked for
        Ok(match (vm.ext.files.option(fd, a.i(2), a.i(3)), a.i(2) == 1 && matches!(a.i(3), 7 | 8)) { (Some(n), true) => n * 2, (None, true) => 212992, (n, _) => n.unwrap_or(0) })
    });
    n.n("setsockoptInt", |vm, a| { let fd = fd_int(vm, a.r(1)); if a.i(2) == 1 && matches!(a.i(3), 2 | 15) && a.i(4) != 0 { if let Ok(f) = vm.ext.files.get(fd) { if let FKind::Net(h) = f.borrow().kind { vm.host.net_share(h); } } } vm.ext.files.set_option(fd, a.i(2), a.i(3), a.u(4) as u64); Ok(0) });
    n.n("setsockoptTimeval", |vm, a| { let (fd, t) = (fd_int(vm, a.r(1)), a.r(4)); let ms = if t == 0 { 0 } else { vm.get_field(t, "tv_sec") * 1000 + vm.get_field(t, "tv_usec").div_ceil(1000) }; vm.ext.files.set_option(fd, a.i(2), a.i(3), ms); Ok(0) });
    n.n("shutdown", |vm, a| { let fd = fd_int(vm, a.r(1)); if let Ok(f) = vm.ext.files.get(fd) { let h = if let FKind::Net(h) = f.borrow().kind { Some(h) } else { None }; match h { Some(h) => vm.host.net_shut(h, a.i(2)), None => { f.borrow_mut().shut(a.i(2)); wake_io(vm); } } } Ok(0) });
    // (which network goes a datagram to a group through? Nobody has said)
    n.n("getsockoptInAddr", |vm, _| Ok(inet(vm, None, &[0; 4]) as u64));
    n.n("getsockoptLinger", |vm, _| { let c = vm.boot("Landroid/system/StructLinger;"); Ok(vm.heap.new_obj(c) as u64) });
    n.n("getsockoptTimeval", |vm, a| { let (fd, c) = (fd_int(vm, a.r(1)), vm.boot("Landroid/system/StructTimeval;")); let ms = vm.ext.files.option(fd, a.i(2), a.i(3)).unwrap_or(0); let o = vm.heap.new_obj(c); vm.set_field(o, "tv_sec", ms / 1000); vm.set_field(o, "tv_usec", ms % 1000 * 1000); Ok(o as u64) });
    fn sockname(vm: &mut Vm, a: A, peer: bool) -> NRes {
        let fd = fd_int(vm, a.r(1));
        if let Some(n) = vm.ext.files.unix_end(fd, peer) {
            let c = vm.boot("Landroid/system/UnixSocketAddress;");
            let (o, b) = (vm.heap.new_obj(c), vm.arr_bytes(&n));
            vm.set_field(o, "sun_path", b as u64);
            return Ok(o as u64);
        }
        let (ip, port) = match crate::a64::proc::end_of(vm, fd, peer) { Ok(x) => x, Err(e) => return errno(vm, if peer { "getpeername" } else { "getsockname" }, e) };
        let c = vm.boot("Ljava/net/InetSocketAddress;");
        let o = vm.heap.new_obj(c);
        let ip = inet(vm, None, &ip);
        let m = vm.method(c, "<init>", "(Ljava/net/InetAddress;I)V");
        Err(Trap::call(m, &[o, ip, port as u32]).then(|_, st, _| Ok(st[0] as u64), &[o], 1))
    }
    n.n("getsockname", |vm, a| sockname(vm, a, false));
    n.n("getpeername", |vm, a| sockname(vm, a, true));
    n.n("poll", |vm, a| {
        let t = vm.t();
        let arr = a.r(1);
        let (mut cnt, mut on) = (0, (false, u64::MAX));
        for i in 0..vm.heap.len(arr) {
            let p = vm.heap.aget(arr, i);
            // nothing behind the last one
            if p == 0 { break; }
            let fd = fd_int(vm, vm.get_field(p, "fd") as Ref);
            let ev = vm.get_field(p, "events") as u16;
            let re = match vm.ext.files.get(fd) {
                // who waits for this one only waits for ever once somebody has closed it: Android wakes him
                Err(_) if fd < 0 => if (t.nstate != 0 || a.i(2) < 0) && (1..vm.heap.len(arr)).all(|i| vm.heap.aget(arr, i) == 0) { 0x20 } else { 0 },
                Err(_) => 0x20,
                Ok(f) => match { on = watch(&f, on); &f }.borrow().kind { FKind::Net(h) => vm.host.net_poll(h) & (ev | 0x18), _ => (if vm.ext.files.readable(fd) { ev & 1 } else { 0 }) | (if f.borrow().room() { ev & 4 } else { 0 }) },
            };
            vm.set_field(p, "revents", re as u64);
            if re != 0 { cnt += 1; }
        }
        let now = vm.host.now();
        if t.nstate == 0 { t.saved = 0; t.nstate = 1; t.wseq = if a.i(2) < 0 { u64::MAX } else { now + a.i(2) as u64 * 1_000_000 }; }
        if cnt > 0 || now >= t.wseq { t.wake_at = u64::MAX; return Ok(cnt); }
        let until = t.wseq;
        Err(nap(vm, on, until))
    });
    n.n("ioctlInt", |vm, a| { let fd = fd_int(vm, a.r(1)); if a.i(2) != 0x541b { return Ok(0); } match avail(vm, fd) { Ok(n) => { vm.set_field(a.r(3), "value", n as u64); Ok(0) } Err(e) => errno(vm, "ioctl", e) } });
    n.n("getrlimit", |vm, _| { let c = vm.boot("Landroid/system/StructRlimit;"); let o = vm.heap.new_obj(c); vm.set_field(o, "rlim_cur", 32768); vm.set_field(o, "rlim_max", 32768); Ok(o as u64) });

    // ---- android.net.LocalSocket ----
    n.class("Landroid/net/LocalSocketImpl;");
    fn local(vm: &mut Vm, a: A, f: fn(&mut Files, i32, &[u8]) -> Result<(), i32>) -> NRes {
        let mut p = match a.i(3) { 0 => vec![0], 1 => b"/dev/socket/".to_vec(), _ => vec![] };
        p.extend(vm.str_get(a.r(2)).bytes());
        let fd = fd_int(vm, a.r(1));
        let r = f(&mut vm.ext.files, fd, &p);
        wake_io(vm);
        match r { Ok(()) => Ok(0), Err(98) => err("Ljava/io/IOException;", "Address already in use"), Err(_) => err("Ljava/io/IOException;", "Connection refused") }
    }
    n.n("connectLocal", |vm, a| local(vm, a, Files::unix_connect));
    n.n("bindLocal", |vm, a| local(vm, a, Files::unix_bind));
    /// Who said how long he wants to wait (SO_RCVTIMEO, SO_SNDTIMEO) does not wait longer.
    fn limited(vm: &mut Vm, fd: i32, opt: i32, r: NRes) -> NRes {
        if !matches!(r, Err(Trap::Block(_))) { return r; }
        let Some(ms) = vm.ext.files.option(fd, 1, opt).filter(|n| *n != 0) else { return r };
        let (t, now) = (vm.t(), vm.host.now());
        if t.nstate == 0 { t.saved = 0; t.nstate = 1; t.wseq = now + ms * 1_000_000; }
        if now >= t.wseq { t.wake_at = u64::MAX; return err("Ljava/io/IOException;", "Try again"); }
        t.wake_at = t.wseq;
        r
    }
    fn to_eof(r: NRes) -> NRes { match r { Ok(0) => Ok(u32::MAX as u64), Err(Trap::Call(_)) | Err(Trap::Throw(_)) => err("Ljava/io/IOException;", "socket is closed"), r => r } }
    /// Reads, and puts the open files that come with it where the socket finds them (getAncillaryFileDescriptors).
    fn take(vm: &mut Vm, me: Ref, fd: i32, p: *mut u8, n: i32) -> NRes {
        if vm.ext.files.gifts.is_empty() { return do_read(vm, "read", fd, p, n, None); }
        let b = unsafe { std::slice::from_raw_parts_mut(p, n as usize) };
        match vm.ext.files.recv(fd, b) {
            Ok(Some((k, l))) => {
                if !l.is_empty() {
                    let c = vm.boot("Ljava/io/FileDescriptor;");
                    let k = vm.array_of(c);
                    let arr = vm.heap.new_arr(k, l.len() as u32);
                    vm.set_field(me, "inboundFileDescriptors", arr as u64);
                    for (i, f) in l.into_iter().enumerate() { let n = vm.ext.files.add_fd(f); let o = new_fd(vm, n); let arr = vm.get_field(me, "inboundFileDescriptors") as Ref; vm.heap.aset(arr, i as u32, o); }
                }
                Ok(k as u64)
            }
            // (who waits, and what goes wrong, is the same as ever)
            _ => do_read(vm, "read", fd, p, n, None),
        }
    }
    n.n("readba_native", |vm, a| { let p = unsafe { vm.heap.ptr(a.r(1)).add(8 + a.u(2) as usize) }; if a.i(3) == 0 { return Ok(0); } let fd = fd_int(vm, a.r(4)); let r = take(vm, a.r(0), fd, p, a.i(3)); limited(vm, fd, 20, to_eof(r)) });
    n.n("read_native", |vm, a| { static mut B: u8 = 0; let p = &raw mut B; let fd = fd_int(vm, a.r(1)); let r = take(vm, a.r(0), fd, p, 1); let r = to_eof(r); limited(vm, fd, 20, r).map(|r| if r == 1 { unsafe { *p as u64 } } else { r }) });
    // all of it, in however many parts
    fn send(vm: &mut Vm, me: Ref, fd: i32, b: &[u8]) -> NRes {
        if !vm.ext.files.room(fd) { return limited(vm, fd, 21, Err(Trap::Block(Wait::Io(fd, true)))); }
        // open files go with it, once
        let l = vm.get_field(me, "outboundFileDescriptors") as Ref;
        let r = if l != 0 && !b.is_empty() {
            let mut v = vec![];
            for i in 0..vm.heap.len(l) { let o = vm.heap.aget(l, i); let n = fd_int(vm, o); match vm.ext.files.get(n) { Ok(f) => v.push(f), Err(_) => return err("Ljava/io/IOException;", "Bad file descriptor") } }
            vm.set_field(me, "outboundFileDescriptors", 0);
            vm.ext.files.send(fd, b, v)
        } else { vm.ext.files.write_whole(fd, b) };
        wake_io(vm);
        if r.is_ok() { Ok(0) } else { err("Ljava/io/IOException;", "Broken pipe") }
    }
    n.n("writeba_native", |vm, a| { let b = vm.cut(a.r(1), a.u(2), a.u(3))?.to_vec(); let fd = fd_int(vm, a.r(4)); send(vm, a.r(0), fd, &b) });
    n.n("write_native", |vm, a| { let fd = fd_int(vm, a.r(2)); send(vm, a.r(0), fd, &[a.u(1) as u8]) });
    n.n("getPeerCredentials_native", |vm, _| { let c = vm.boot("Landroid/net/Credentials;"); let o = vm.heap.new_obj(c); let m = vm.method(c, "<init>", "(III)V"); let u = vm.ext.app_uid as u32; Err(Trap::call(m, &[o, 4321, u, u]).then(|_, st, _| Ok(st[0] as u64), &[o], 1)) });

    // ---- java.io ----
    n.class("Ljava/io/FileDescriptor;");
    n.n("isSocket", |vm, a| Ok(vm.ext.files.get(a.i(0)).map_or(false, |f| matches!(f.borrow().kind, FKind::Net(_) | FKind::Unix(_))) as u64));
    n.n("sync", |vm, a| { let fd = fd_int(vm, a.r(0)); match crate::fw::proxy::native(vm, |vm, new| crate::fw::proxy::sync(vm, fd, new))? { Ok(_) => Ok(0), Err(_) => err("Ljava/io/SyncFailedException;", "sync failed") } });
    n.class("Ljava/io/FileInputStream;");
    n.n("available0", |vm, a| { let f = vm.get_field(a.r(0), "fd") as Ref; let fd = fd_int(vm, f); Ok(avail(vm, fd).unwrap_or(0) as u64) });
    n.n("skip0", |vm, a| { let f = vm.get_field(a.r(0), "fd") as Ref; let fd = fd_int(vm, f); if vm.ext.files.seek(fd, a.j(1), 1).is_err() { return err("Ljava/io/IOException;", "Illegal seek"); } Ok(a.j(1) as u64) });
    n.class("Ljava/io/UnixFileSystem;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("getBooleanAttributes0", |vm, a| { let p = path(vm, a.r(1))?; Ok(match crate::a64::proc::stat_path(vm, &p, true) { Ok(s) => 1 | if s.mode & 0o170000 == S_DIR { 4 } else if s.mode & 0o170000 == S_REG { 2 } else { 0 }, Err(_) => 0 }) });
    n.n("canonicalize0", |vm, a| { let p = path(vm, a.r(1))?; let s = vm.ext.files.behind(&p).unwrap_or_else(|| vm.ext.files.real(&p)); Ok(vm.str_new(&s) as u64) });
    n.n("getLastModifiedTime0", |vm, a| { let p = fpath(vm, a.r(1)); Ok(crate::a64::proc::stat_path(vm, &p, true).map_or(0, |s| s.mtime as u64)) });
    n.n("getLength0", |vm, a| { let p = fpath(vm, a.r(1)); Ok(crate::a64::proc::stat_path(vm, &p, true).map_or(0, |s| s.size)) });
    fn rights(vm: &mut Vm, f: Ref, new: impl Fn(u32) -> u32) -> NRes { let p = fpath(vm, f); Ok(crate::a64::proc::stat_path(vm, &p, true).and_then(|s| crate::a64::proc::chmod(vm, &p, new(s.mode))).is_ok() as u64) }
    n.n("setPermission0", |vm, a| { let (bits, on) = (a.u(2) * if a.z(4) { 0o100 } else { 0o111 }, a.z(3)); rights(vm, a.r(1), |m| if on { m | bits } else { m & !bits }) });
    n.n("setReadOnly0", |vm, a| rights(vm, a.r(1), |m| m & !0o222));
    n.n("setLastModifiedTime0", |vm, a| { let p = fpath(vm, a.r(1)); Ok(vm.ext.files.fs.set_mtime(&p, a.j(2)).is_ok() as u64) });
    n.n("createFileExclusively0", |vm, a| {
        let p = path(vm, a.r(1))?;
        vm.ext.files.patient = Some(vm.t().id);
        let r = vm.ext.files.open(&p, 2 | O_CREAT | O_EXCL, 0o666);
        vm.ext.files.patient = None;
        match r { Err(crate::vfs::SOON) => Err(soon(vm)), Ok(fd) => { let _ = vm.ext.files.close(fd); Ok(1) } Err(EEXIST) => Ok(0), Err(e) => err("Ljava/io/IOException;", if e == ENOENT { "No such file or directory" } else { "Permission denied" }) }
    });
    n.n("list0", |vm, a| { let p = fpath(vm, a.r(1)); Ok(match vm.ext.files.list(&p) { Ok(v) => vm.arr_strs(&v) as u64, Err(_) => 0 }) });
    n.n("createDirectory0", |vm, a| { let p = fpath(vm, a.r(1)); Ok(vm.ext.files.fs.mkdir(&p).is_ok() as u64) });
    n.n("getSpace0", |vm, a| { let (f, t) = vm.ext.files.fs.space(); Ok(if a.i(2) == 0 { t } else { f }) });
    // java.util.prefs keeps its settings in files with a lock, and a timer writes them every 30 s: what it does not expect there ends the app
    n.class("Ljava/util/prefs/FileSystemPreferences;");
    n.n("chmod", |vm, a| { let p = path(vm, a.r(0))?; Ok(crate::a64::proc::chmod(vm, &p, a.u(1)).err().unwrap_or(0) as u64) });
    n.n("lockFile0", |vm, a| {
        let p = path(vm, a.r(0))?;
        vm.ext.files.patient = Some(vm.t().id);
        match crate::a64::proc::open_path(vm, &p, if a.z(2) { 0 } else { 1 | O_CREAT }, a.u(1)) { Err(SOON) => Err(soon(vm)), r => Ok(vm.arr_ints(&r.map_or_else(|e| [0, e], |fd| [fd, 0])) as u64) }
    });
    n.n("unlockFile0", |vm, a| Ok(crate::a64::proc::close(vm, a.i(0)).err().unwrap_or(0) as u64));
    n.class("Landroid/os/SharedMemory;");
    n.n("nCreate", |vm, a| { let fd = sys!(vm, "SharedMemory", shared(vm, a.u(1) as u64)); Ok(new_fd(vm, fd) as u64) });
    n.n("nGetSize", |vm, a| { let fd = fd_int(vm, a.r(0)); Ok(shared_size(vm, fd).map_or(-1i32 as u32 as u64, |n| n)) });
    n.n("nSetProt", |vm, a| { let fd = fd_int(vm, a.r(0)); Ok(!shared_prot(vm, fd, a.i(1)) as u64) });
    n.class("Landroid/os/MemoryFile;");
    n.n("native_get_size", |vm, a| { let fd = fd_int(vm, a.r(0)); Ok(shared_size(vm, fd).map_or(-1i32 as u32 as u64, |n| n)) });
    // nothing is ever taken away from it
    n.n("native_pin", |_, _| Ok(0));
    // numbers in files are big endian, and every "not a number" is written as the same one
    n.class("Ljava/io/ObjectOutputStream;");
    n.n("floatsToBytes", |vm, a| { let d = vm.heap.bytes(a.r(2)); for k in 0..a.u(4) { let v = vm.heap.r32(a.r(0), 8 + (a.u(1) + k) * 4); let v = if f32::from_bits(v).is_nan() { 0x7fc0_0000 } else { v }; let o = (a.u(3) + k * 4) as usize; d[o..o + 4].copy_from_slice(&v.to_be_bytes()); } Ok(0) });
    n.n("doublesToBytes", |vm, a| { let d = vm.heap.bytes(a.r(2)); for k in 0..a.u(4) { let v = vm.heap.r64(a.r(0), 8 + (a.u(1) + k) * 8); let v = if f64::from_bits(v).is_nan() { 0x7ff8 << 48 } else { v }; let o = (a.u(3) + k * 8) as usize; d[o..o + 8].copy_from_slice(&v.to_be_bytes()); } Ok(0) });
    n.class("Ljava/io/ObjectInputStream;");
    n.n("bytesToFloats", |vm, a| { let s = vm.heap.bytes(a.r(0)); for k in 0..a.u(4) { let o = (a.u(1) + k * 4) as usize; vm.heap.w32(a.r(2), 8 + (a.u(3) + k) * 4, u32::from_be_bytes(s[o..o + 4].try_into().unwrap())); } Ok(0) });
    n.n("bytesToDoubles", |vm, a| { let s = vm.heap.bytes(a.r(0)); for k in 0..a.u(4) { let o = (a.u(1) + k * 8) as usize; vm.heap.w64(a.r(2), 8 + (a.u(3) + k) * 8, u64::from_be_bytes(s[o..o + 8].try_into().unwrap())); } Ok(0) });
    n.class("Ljava/io/ObjectStreamClass;");
    n.n("hasStaticInitializer", |vm, a| { let c = vm.class_from_mirror(a.r(0)); Ok(vm.find_method_sig(c, Vm::sig_of("<clinit>", "()V")).is_some() as u64) });
    n.class("Ljava/io/Console;");
    n.n("istty", |_, _| Ok(0));
    n.n("encoding", |_, _| Ok(0));

    // ---- java.util.zip ----
    n.class("Ljava/util/zip/CRC32;");
    n.n("update(II)I", |_, a| Ok(crc32(a.u(0), &[a.u(1) as u8]) as u64));
    n.n("updateBytes", |vm, a| Ok(crc32(a.u(0), vm.cut(a.r(1), a.u(2), a.u(3))?) as u64));
    n.n("updateByteBuffer", |_, a| Ok(crc32(a.u(0), unsafe { std::slice::from_raw_parts((a.j(1) as usize + a.i(3) as usize) as *const u8, a.i(4) as usize) }) as u64));
    n.class("Ljava/util/zip/Adler32;");
    n.n("update(II)I", |_, a| Ok(adler32(a.u(0), &[a.u(1) as u8]) as u64));
    n.n("updateBytes", |vm, a| Ok(adler32(a.u(0), vm.cut(a.r(1), a.u(2), a.u(3))?) as u64));
    n.n("updateByteBuffer", |_, a| Ok(adler32(a.u(0), unsafe { std::slice::from_raw_parts((a.j(1) as usize + a.i(3) as usize) as *const u8, a.i(4) as usize) }) as u64));
    n.class("Ljava/util/zip/Inflater;");
    fn inf(h: i64) -> &'static mut Inf { unsafe { &mut *(h as usize as *mut Inf) } }
    n.n("init(Z)J", |_, a| Ok(crate::handle(Inf::new(a.z(0)))));
    n.n("end(J)V", |_, a| { crate::free::<Inf>(a.j(0)); Ok(0) });
    n.n("reset(J)V", |_, a| { let i = inf(a.j(0)); *i = Inf::new(i.raw); Ok(0) });
    n.n("getAdler(J)I", |_, a| Ok(inf(a.j(0)).sum() as u64));
    n.n("setDictionary(J[BII)V", |vm, a| if inf(a.j(0)).knows(vm.cut(a.r(2), a.u(3), a.u(4))?) { Ok(0) } else { err("Ljava/lang/IllegalArgumentException;", "") });
    n.n("inflateBytes", |vm, a| {
        // this: buf, off, len, finished, needDict; args: addr J, byte[] b, off, len
        let this = a.r(0);
        let i = inf(a.j(1));
        let (buf, off, len) = (vm.get_field(this, "buf") as Ref, vm.get_field(this, "off") as usize, vm.get_field(this, "len") as usize);
        let input = if buf == 0 { &[][..] } else { &vm.heap.bytes(buf)[off..off + len] };
        let out = vm.cut(a.r(3), a.u(4), a.u(5))?;
        match i.run(input, out) {
            Ok((c, p, done)) => {
                vm.set_field(this, "off", (off + c) as u64);
                vm.set_field(this, "len", (len - c) as u64);
                if done { vm.set_field(this, "finished", 1); }
                if i.at == At::Asks { vm.set_field(this, "needDict", 1); }
                Ok(p as u64)
            }
            Err(()) => err("Ljava/util/zip/DataFormatException;", "invalid stored block lengths"),
        }
    });
    n.class("Ljava/util/zip/Deflater;");
    fn def(h: i64) -> &'static mut Def { unsafe { &mut *(h as usize as *mut Def) } }
    n.n("init(IIZ)J", |_, a| Ok(crate::handle(Def::new(a.i(0), a.z(2)))));
    n.n("end(J)V", |_, a| { crate::free::<Def>(a.j(0)); Ok(0) });
    n.n("reset(J)V", |_, a| { let d = def(a.j(0)); *d = Def::new(d.level, d.raw); Ok(0) });
    n.n("getAdler(J)I", |_, a| Ok(def(a.j(0)).sum as u64));
    n.n("setDictionary(J[BII)V", |vm, a| if def(a.j(0)).knows(vm.cut(a.r(2), a.u(3), a.u(4))?) { Ok(0) } else { err("Ljava/lang/IllegalArgumentException;", "") });
    n.n("deflateBytes", |vm, a| {
        // this: buf, off, len, finish, finished, level; args: addr J, byte[] b, off, len, flush
        let this = a.r(0);
        let d = def(a.j(1));
        let (buf, off, len) = (vm.get_field(this, "buf") as Ref, vm.get_field(this, "off") as u32, vm.get_field(this, "len") as u32);
        // (Java holds a lock of this Deflater all the time, so it cannot end or be used by somebody else meanwhile)
        let (c, k) = match crate::hands::back::<(Def, usize, Vec<u8>)>(vm)? {
            Some(None) => return err("Ljava/lang/InternalError;", "deflate"),
            Some(Some((x, c, o))) => { *d = x; vm.cut(a.r(3), a.u(4), o.len() as u32)?.copy_from_slice(&o); (c, o.len()) }
            None => {
                if vm.get_field(this, "setParams") != 0 { vm.set_field(this, "setParams", 0); d.set(vm.get_field(this, "level") as i32); }
                let flush = if vm.get_field(this, "finish") != 0 { 4 } else { a.i(6) };
                let input = if buf == 0 { &[][..] } else { &*vm.cut(buf, off, len)? };
                let o = vm.cut(a.r(3), a.u(4), a.u(5))?;
                if input.len() <= 16 << 10 || d.full(o.len()) { d.run(input, o, flush) } else {
                    // what a helper works on is his own. Until he is done this one is new: should he fail, an app may still end it
                    let (mut x, i, n) = (std::mem::replace(d, Def::new(d.level, d.raw)), input.to_vec(), o.len());
                    let r = crate::hands::ship(vm, true, move || { let mut o = vec![0; n]; let (c, k) = x.run(&i, &mut o, flush); o.truncate(k); (x, c, o) })?;
                    let Some((x, c, o)) = r else { return err("Ljava/lang/InternalError;", "deflate") };
                    *d = x;
                    vm.cut(a.r(3), a.u(4), o.len() as u32)?.copy_from_slice(&o);
                    (c, o.len())
                }
            }
        };
        vm.set_field(this, "off", off as u64 + c as u64);
        vm.set_field(this, "len", len as u64 - c as u64);
        if d.over() { vm.set_field(this, "finished", 1); }
        Ok(k as u64)
    });
    n.class("Ljava/util/zip/ZipFile;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("open", |vm, a| {
        let p = path(vm, a.r(0))?;
        match crate::zip::Zip::open(vm, &p) { Some(z) => Ok(Box::into_raw(Box::new(z)) as u64), None => err("Ljava/util/zip/ZipException;", format!("error in opening zip file {p}")) }
    });
    fn z(a: A) -> &'static crate::zip::Zip { unsafe { &*(a.j(0) as usize as *const crate::zip::Zip) } }
    fn e(a: A) -> crate::zip::Entry { crate::zip::Entry::at(a.j(0) as usize as *const u8) }
    n.n("close(J)V", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut crate::zip::Zip)) } Ok(0) });
    n.n("getTotal", |_, a| Ok(z(a).count as u64));
    n.n("getFileDescriptor", |_, _| Ok(-1i64 as u64));
    n.n("startsWithLOC", |_, _| Ok(1));
    n.n("getCommentBytes", |vm, a| Ok(match z(a).comment() { [] => 0, c => vm.arr_bytes(c) as u64 }));
    n.n("getZipMessage", |_, _| Ok(0));
    n.n("getEntry(J[BZ)J", |vm, a| {
        let mut name = vm.heap.bytes(a.r(2)).to_vec();
        if let Some(p) = z(a).find(&name) { return Ok(p as u64); }
        if a.z(3) { name.push(b'/'); if let Some(p) = z(a).find(&name) { return Ok(p as u64); } }
        Ok(0)
    });
    n.n("getNextEntry", |_, a| Ok(z(a).nth(a.u(2)) as u64));
    n.n("freeEntry", |_, _| Ok(0));
    n.n("getEntrySize", |_, a| Ok(e(a).size as u64));
    n.n("getEntryCSize", |_, a| Ok(e(a).csize as u64));
    n.n("getEntryCrc", |_, a| Ok(e(a).crc as u64));
    n.n("getEntryTime", |_, a| Ok(e(a).time as u64));
    n.n("getEntryMethod", |_, a| Ok(e(a).method as u64));
    n.n("getEntryFlag", |_, a| Ok(e(a).flags as u64));
    n.n("getEntryBytes", |vm, a| Ok(match crate::zip::Entry::part(a.j(0) as usize as *const u8, a.i(2)) { [] => 0, b => vm.arr_bytes(b) as u64 }));
    n.n("read(JJJ[BII)I", |vm, a| {
        let zp = z(a);
        let x = crate::zip::Entry::at(a.j(2) as usize as *const u8);
        let d = zp.raw(&x);
        let pos = a.j(4) as usize;
        if pos >= d.len() { return Ok(-1i32 as u32 as u64); }
        let k = (d.len() - pos).min(a.u(8) as usize);
        crate::mem::at(d, pos, k);
        vm.cut(a.r(6), a.u(7), k as u32)?.copy_from_slice(&d[pos..pos + k]);
        Ok(k as u64)
    });
    // what checks APKs that are only signed the old way
    n.class("Landroid/util/jar/StrictJarFile;");
    n.n("nativeOpenJarFile", |vm, a| {
        let p = vm.ext.files.get(a.i(1)).map_or(String::new(), |f| f.borrow().path.clone());
        match crate::zip::Zip::open(vm, &p) { Some(z) => Ok(Box::into_raw(Box::new(z)) as u64), None => err("Ljava/io/IOException;", "Invalid file") }
    });
    n.n("nativeClose", |_, a| { if a.j(0) != 0 { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut crate::zip::Zip)) } } Ok(0) });
    fn entry(vm: &mut Vm, z: &crate::zip::Zip, p: *const u8) -> NRes {
        let (e, c) = (crate::zip::Entry::at(p), vm.boot("Ljava/util/zip/ZipEntry;"));
        let name = vm.str_new(&String::from_utf8_lossy(e.name));
        crate::fw::os::mk(vm, c, "(Ljava/lang/String;Ljava/lang/String;JJJII[BJ)V", &[name, 0, e.crc, 0, e.csize, 0, e.size, 0, e.method as u32, e.time, 0, z.offset(&e) as u32, 0])
    }
    n.n("nativeFindEntry", |vm, a| { let n = vm.str_get(a.r(2)); match z(a).find(n.as_bytes()) { Some(p) => entry(vm, z(a), p), None => Ok(0) } });
    // (the archive, the next one, how their names begin)
    n.n("nativeStartIteration", |vm, a| { let p = if a.r(2) == 0 { String::new() } else { vm.str_get(a.r(2)) }; Ok(Box::into_raw(Box::new((z(a), 0u32, p))) as u64) });
    n.n("nativeNextEntry", |vm, a| {
        // it may have to begin again for this, and must not have taken one yet
        let (t, c) = (vm.t(), vm.boot("Ljava/util/zip/ZipEntry;"));
        vm.ensure_init(t, c)?;
        let i = unsafe { &mut *(a.j(0) as usize as *mut (&'static crate::zip::Zip, u32, String)) };
        while i.1 < i.0.count { let p = i.0.nth(i.1); i.1 += 1; if crate::zip::Entry::at(p).name.starts_with(i.2.as_bytes()) { return entry(vm, i.0, p); } }
        unsafe { drop(Box::from_raw(i)); }
        Ok(0)
    });
    n.class("Ljava/util/jar/JarFile;");
    // nobody can change an installed APK behind our back: its entries are not checked against its signature. Other files are.
    n.hook("getInputStream(Ljava/util/zip/ZipEntry;)Ljava/io/InputStream;", |vm, a| { let f = vm.get_field(a.r(0), "name") as Ref; if f != 0 { let f = vm.str_get(f); if !["/data/app/", "/system/", "/apex/"].iter().any(|d| f.starts_with(d)) { return Ok(0); } } let c = vm.boot("Ljava/util/zip/ZipFile;"); let m = vm.method(c, "getInputStream", "(Ljava/util/zip/ZipEntry;)Ljava/io/InputStream;"); Err(Trap::call(m, &[a.r(0), a.r(1)])) });
    n.n("getMetaInfEntryNames", |vm, a| {
        let z = unsafe { &*(vm.get_field(a.r(0), "jzfile") as usize as *const crate::zip::Zip) };
        let v: Vec<String> = (0..z.count).map(|i| crate::zip::Entry::at(z.nth(i))).filter(|e| e.name.len() > 9 && e.name[..9].eq_ignore_ascii_case(b"META-INF/")).map(|e| String::from_utf8_lossy(e.name).into_owned()).collect();
        if v.is_empty() { Ok(0) } else { Ok(vm.arr_strs(&v) as u64) }
    });
}
fn fpath(vm: &Vm, f: Ref) -> String { vm.str_get(vm.get_field(f, "path") as Ref) }
fn fcntl(vm: &mut Vm, f: Ref, cmd: i32, arg: i32) -> NRes {
    let fd = fd_int(vm, f);
    let f = sys!(vm, "fcntl", vm.ext.files.get(fd));
    match cmd {
        0 | 1030 => Ok(vm.ext.files.add_fd(f) as u64),
        3 => Ok(f.borrow().flags as u64),
        4 => { f.borrow_mut().flags = arg; Ok(0) }
        _ => Ok(0),
    }
}
fn statvfs(vm: &mut Vm, _a: A) -> NRes {
    let (f, t) = vm.ext.files.fs.space();
    let c = vm.boot("Landroid/system/StructStatVfs;");
    let o = vm.heap.new_obj(c);
    for (k, v) in [("f_bsize", 4096), ("f_frsize", 4096), ("f_blocks", t / 4096), ("f_bfree", f / 4096), ("f_bavail", f / 4096), ("f_files", 1 << 20), ("f_ffree", 1 << 19), ("f_favail", 1 << 19), ("f_namemax", 255)] { vm.set_field(o, k, v); }
    Ok(o as u64)
}
pub fn crc32(c: u32, b: &[u8]) -> u32 {
    static T: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| { let mut t = [0u32; 256]; for i in 0..256u32 { let mut c = i; for _ in 0..8 { c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 } } t[i as usize] = c; } t });
    let mut c = !c;
    for &x in b { c = t[((c ^ x as u32) & 255) as usize] ^ (c >> 8); }
    !c
}
fn adler32(a: u32, b: &[u8]) -> u32 {
    let (mut x, mut y) = (a & 0xffff, a >> 16);
    for c in b.chunks(5552) { for &v in c { x += v as u32; y += x; } x %= 65521; y %= 65521; }
    y << 16 | x
}
use miniz_oxide::{inflate::stream::{inflate, InflateState}, DataFormat, MZError, MZFlush, MZStatus};
/// Where a stream is: nobody has seen yet how it begins; in the middle; it waits for the dictionary that it was packed with; it has that; what is left is the sum of all
#[derive(PartialEq)]
enum At { Head, Body, Asks, Own, End }
/// What is unpacked piece by piece. The crate knows nothing of dictionaries, so the first and the last bytes of a stream with one are read here (RFC 1950). `edge`: those that have come
pub struct Inf { raw: bool, s: Box<InflateState>, done: bool, at: At, edge: Vec<u8>, sum: u32 }
impl Inf {
    pub fn new(raw: bool) -> Inf { Inf { raw, s: InflateState::new_boxed(if raw { DataFormat::Raw } else { DataFormat::Zlib }), done: false, at: if raw { At::Body } else { At::Head }, edge: vec![], sum: 0 } }
    pub fn run(&mut self, i: &[u8], o: &mut [u8]) -> Result<(usize, usize, bool), ()> {
        if self.done || o.is_empty() || self.at == At::Asks { return Ok((0, 0, self.done)); }
        // a piece of input at a time, so that a lazily mapped file is not read ahead
        let i = &i[..i.len().min(32 << 10)];
        crate::mem::all(i);
        let (mut used, mut w) = (0, 0);
        if self.at == At::Head {
            // two bytes, and four more that say which dictionary it was, if there was one
            let whole = |e: &[u8]| if e.len() > 1 && e[1] & 32 != 0 { 6 } else { 2 };
            while self.edge.len() < whole(&self.edge) {
                let Some(b) = i.get(used) else { return Ok((used, 0, false)) };
                self.edge.push(*b);
                used += 1;
            }
            let e = std::mem::take(&mut self.edge);
            if e.len() == 6 {
                if e[0] & 15 != 8 || u16::from_be_bytes([e[0], e[1]]) % 31 != 0 { return Err(()); }
                (self.at, self.sum) = (At::Asks, u32::from_be_bytes([e[2], e[3], e[4], e[5]]));
                return Ok((used, 0, false));
            }
            self.at = At::Body;
            if inflate(&mut self.s, &e, &mut [], MZFlush::None).status == Err(MZError::Data) { return Err(()); }
        }
        if self.at != At::End {
            let r = inflate(&mut self.s, &i[used..], o, MZFlush::None);
            used += r.bytes_consumed;
            w = r.bytes_written;
            if self.at == At::Own { self.sum = adler32(self.sum, &o[..w]); }
            match r.status {
                Ok(MZStatus::StreamEnd) => if self.at == At::Own { self.at = At::End; } else { self.done = true; },
                Ok(_) | Err(MZError::Buf) => {}
                Err(_) => return Err(()),
            }
        }
        if self.at == At::End {
            while self.edge.len() < 4 && used < i.len() { self.edge.push(i[used]); used += 1; }
            self.done = self.edge.len() == 4;
            if self.done && self.edge != self.sum.to_be_bytes() { return Err(()); }
        }
        Ok((used, w, self.done))
    }
    /// The dictionary: what both sides know goes in as if it had come first, in a block that is not packed. False if this is not the one
    fn knows(&mut self, d: &[u8]) -> bool {
        if !self.raw {
            if self.at != At::Asks || adler32(1, d) != self.sum { return false; }
            (self.at, self.sum, self.s) = (At::Own, 1, InflateState::new_boxed(DataFormat::Raw));
        }
        let d = &d[d.len().saturating_sub(32 << 10)..];
        let n = (d.len() as u16).to_le_bytes();
        let b = [&[0, n[0], n[1], !n[0], !n[1]][..], d].concat();
        let (mut i, mut left, mut o) = (&b[..], d.len(), [0; 4096]);
        while left > 0 {
            let r = inflate(&mut self.s, i, &mut o, MZFlush::None);
            if r.status.is_err() { break; }
            i = &i[r.bytes_consumed..];
            left -= r.bytes_written;
        }
        true
    }
    /// The sum of what has come out, or which dictionary is wanted
    fn sum(&mut self) -> u32 { if self.raw { 0 } else if matches!(self.at, At::Head | At::Body) { self.s.decompressor().adler32().unwrap_or(1) } else { self.sum } }
}
/// `c`: comes with the first bytes. `out`: what did not fit into the app's buffer, from `at` on. `flushed`: which flush was the last thing that happened. `own`: there is a dictionary, so the first and the last bytes are written here
pub struct Def { level: i32, raw: bool, c: Option<Box<miniz_oxide::deflate::core::CompressorOxide>>, out: Vec<u8>, at: usize, flushed: i32, done: bool, sum: u32, own: bool }
impl Def {
    pub fn new(level: i32, raw: bool) -> Def { Def { level, raw, c: None, out: vec![], at: 0, flushed: 0, done: false, sum: 1, own: false } }
    fn packer(level: i32, raw: bool) -> Box<miniz_oxide::deflate::core::CompressorOxide> { use miniz_oxide::deflate::core::*; Box::new(CompressorOxide::new(create_comp_flags_from_zip_params(if level < 0 { 6 } else { level }, !raw as i32, 0))) }
    /// A dictionary goes in as if it had come first, and what comes out of that nobody gets to see. False if it comes too late
    fn knows(&mut self, d: &[u8]) -> bool {
        if self.c.is_some() || self.done { return false; }
        let (mut c, mut b, mut i) = (Def::packer(self.level, true), [0u8; 8192], &d[d.len().saturating_sub(32 << 10)..]);
        loop {
            let r = miniz_oxide::deflate::stream::deflate(&mut c, i, &mut b, MZFlush::Sync);
            i = &i[r.bytes_consumed..];
            if r.bytes_written < b.len() { break; }
        }
        self.c = Some(c);
        if !self.raw {
            self.own = true;
            let h = 0x7820 | match self.level { 0 | 1 => 0u16, 2..=5 => 1, -1 | 6 => 2, _ => 3 } << 6;
            self.out.extend((h + 31 - h % 31).to_be_bytes());
            self.out.extend(adler32(1, d).to_be_bytes());
        }
        true
    }
    fn set(&mut self, level: i32) { self.level = level; if let Some(c) = &mut self.c { c.set_compression_level_raw(if level < 0 { 6 } else { level as u8 }); } }
    fn over(&self) -> bool { self.done && self.out.is_empty() }
    /// Is there already enough for `n` bytes, so that nothing has to be compressed?
    fn full(&self, n: usize) -> bool { self.done || self.out.len() - self.at >= n }
    /// `flush`: 0 only when there is enough of it, 2 and 3 so that everything until now can be read, 4 the end. How much was taken and how much was given
    pub fn run(&mut self, input: &[u8], o: &mut [u8], flush: i32) -> (usize, usize) {
        use miniz_oxide::deflate::stream;
        let (mut used, mut w) = (0, 0);
        loop {
            let k = (self.out.len() - self.at).min(o.len() - w);
            o[w..w + k].copy_from_slice(&self.out[self.at..self.at + k]);
            w += k;
            self.at += k;
            if self.at == self.out.len() { self.out.clear(); self.at = 0; }
            // a second flush with nothing between them has nothing to say: apps ask until that is the answer
            if w == o.len() || self.done || used == input.len() && (flush == 0 || flush != 4 && self.flushed >= flush) { return (used, w); }
            let n = (input.len() - used).min(64 << 10);
            let (mut part, last) = (&input[used..used + n], used + n == input.len());
            let how = match flush { 0 => MZFlush::None, _ if !last => MZFlush::None, 4 => MZFlush::Finish, 3 => MZFlush::Full, _ => MZFlush::Sync };
            let c = self.c.get_or_insert_with(|| Def::packer(self.level, self.raw));
            let mut b = [0u8; 8192];
            loop {
                let r = stream::deflate(c, part, &mut b, how);
                self.out.extend_from_slice(&b[..r.bytes_written]);
                part = &part[r.bytes_consumed..];
                if r.status == Ok(MZStatus::StreamEnd) { self.done = true; }
                if self.done || r.bytes_written < b.len() { break; }
            }
            if self.own { self.sum = adler32(self.sum, &input[used..used + n]); if self.done { self.out.extend(self.sum.to_be_bytes()); } } else if !self.raw { self.sum = c.adler32(); }
            if self.done { self.c = None; }
            used += n;
            self.flushed = if last { flush } else { 0 };
        }
    }
}

pub fn register_nio(n: &mut Nats) {
    n.class("Llibcore/io/AsynchronousCloseMonitor;");
    n.n("signalBlockedThreads", |vm, _| { wake_io(vm); Ok(0) });
    n.class("Lsun/nio/ch/NativeThread;");
    n.n("current", |_, _| Ok(0));
    n.n("signal", |_, _| Ok(0));
    n.n("init", |_, _| Ok(0));
    n.class("Lsun/nio/ch/IOUtil;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("iovMax", |_, _| Ok(1024));
    n.n("fdVal", |vm, a| Ok(fd_int(vm, a.r(0)) as u32 as u64));
    n.n("setfdVal", |vm, a| { vm.set_field(a.r(0), "descriptor", a.u(1) as u64); Ok(0) });
    n.n("configureBlocking", |vm, a| { let fd = fd_int(vm, a.r(0)); if let Ok(f) = vm.ext.files.get(fd) { let mut f = f.borrow_mut(); if a.z(1) { f.flags &= !O_NONBLOCK } else { f.flags |= O_NONBLOCK } } Ok(0) });
    n.class("Lsun/nio/ch/FileChannelImpl;");
    n.n("initIDs", |_, _| Ok(4096));
    n.n("map0", |vm, a| {
        // this, prot (0 ro, 1 rw, 2 private), position J, length J
        let fd = fd_int(vm, vm.get_field(a.r(0), "fd") as Ref);
        let f = sys!(vm, "", vm.ext.files.get(fd));
        let b = f.borrow();
        let (off, len) = (a.j(2) as u64, a.j(4) as usize);
        if let FKind::Made(_) = b.kind { drop(b); return Ok(copied(vm, "", fd, off, len, a.i(1) != 0, a.i(1) == 1)?.unwrap_or(0)); }
        match &b.kind {
            FKind::File(h) => { let h = *h; if a.i(1) == 1 { let s = vm.ext.files.fs.fstat(h).map_or(0, |s| s.size); if s < off + len as u64 { let _ = vm.ext.files.fs.truncate(h, off + len as u64); } } let r = vm.ext.files.fs.map(h, off, len, a.i(1) != 0, a.i(1) == 1); Ok(sys!(vm, "", r) as u64) }
            FKind::Bytes(d) => Ok(d.as_ptr() as u64 + off),
            _ => errno(vm, "", 19),
        }
    });
    n.n("unmap0", |vm, a| { vm.ext.files.fs.unmap(a.j(0) as usize as *mut u8, a.j(2) as usize); Ok(0) });
    n.n("position0", |vm, a| { let fd = fd_int(vm, a.r(1)); let r = if a.j(2) < 0 { vm.ext.files.seek(fd, 0, 1) } else { vm.ext.files.seek(fd, a.j(2), 0) }; Ok(sys!(vm, "", r)) });
    n.n("transferTo0", |_, _| Ok(-4i64 as u64)); // unsupported: Java copies through a buffer
    n.class("Lsun/nio/ch/FileDispatcherImpl;");
    fn rw(vm: &mut Vm, a: A, w: bool, at: Option<u64>) -> NRes {
        let fd = fd_int(vm, a.r(0));
        let p = a.j(1) as usize as *mut u8;
        // a channel that does not wait says that there is nothing now (IOStatus.UNAVAILABLE)
        if vm.ext.files.get(fd).is_ok_and(|f| { let f = f.borrow(); !f.patient() && matches!(f.kind, FKind::Chan(..)) && !if w { f.room() } else { vm.ext.files.readable(fd) } }) { return Ok(-2i32 as u32 as u64); }
        let r = if w { do_write(vm, "", fd, p, a.i(3), at)? } else { let r = do_read(vm, "", fd, p, a.i(3), at)?; if r == 0 && a.i(3) > 0 { return Ok(-1i32 as u32 as u64); } r };
        Ok(r)
    }
    n.n("read0", |vm, a| rw(vm, a, false, None));
    n.n("write0", |vm, a| rw(vm, a, true, None));
    // (descriptor, places and lengths, how many): one after the other, stop at the first short one
    fn rwv(vm: &mut Vm, a: A, w: bool) -> NRes {
        let fd = fd_int(vm, a.r(0));
        if vm.ext.files.get(fd).is_ok_and(|f| { let f = f.borrow(); !f.patient() && matches!(f.kind, FKind::Chan(..)) && !if w { f.room() } else { vm.ext.files.readable(fd) } }) { return Ok(-2i64 as u64); }
        let mut all = 0;
        if crate::fw::proxy::is(vm, fd) { let l = (0..a.i(3).max(0) as usize).map(|i| unsafe { let q = (a.j(1) as usize as *const u64).add(i * 2); (*q as usize as *mut u8, *q.add(1) as usize) }).collect::<Vec<_>>(); let n = l.iter().map(|p| p.1).sum::<usize>(); return made(vm, "", fd, w, l).map(|r| if r == 0 && n > 0 && !w { u64::MAX } else { r }); }
        for i in 0..a.i(3).max(0) as usize {
            let (p, n) = unsafe { let q = (a.j(1) as usize as *const u64).add(i * 2); (*q as usize as *mut u8, *q.add(1) as i32) };
            if n == 0 { continue; }
            // whoever has some already does not wait for more
            if all > 0 && !w && !vm.ext.files.get(fd).is_ok_and(|f| match f.borrow().kind { FKind::Net(h) => vm.host.net_avail(h) > 0, FKind::Chan(..) => vm.ext.files.readable(fd), _ => true }) { break; }
            match if w { do_write(vm, "", fd, p, n, None) } else { do_read(vm, "", fd, p, n, None) } {
                Ok(k) if (k as i32) < 0 => return Ok(if all > 0 { all } else { k as i32 as i64 as u64 }),
                Ok(0) if !w && all == 0 => return Ok(-1i64 as u64),
                Ok(k) => { all += k; if k < n as u64 { break; } }
                Err(_) if all > 0 => { let t = vm.t(); t.wake_at = u64::MAX; break; }
                Err(e) => return Err(e),
            }
        }
        Ok(all)
    }
    n.n("readv0", |vm, a| rwv(vm, a, false));
    n.n("writev0", |vm, a| rwv(vm, a, true));
    n.n("pread0", |vm, a| rw(vm, a, false, Some(a.j(4) as u64)));
    n.n("pwrite0", |vm, a| rw(vm, a, true, Some(a.j(4) as u64)));
    n.n("force0", |vm, a| { let fd = fd_int(vm, a.r(0)); match crate::fw::proxy::native(vm, |vm, new| crate::fw::proxy::sync(vm, fd, new))? { Ok(_) => Ok(0), Err(e) => no(vm, "", e) } });
    n.n("lock0", |_, _| Ok(0));
    n.n("release0", |_, _| Ok(0));
    n.n("size0", |vm, a| { let fd = fd_int(vm, a.r(0)); let s = sys!(vm, "", vm.ext.files.fstat(fd)); Ok(s.size) });
    n.n("truncate0", |vm, a| { let fd = fd_int(vm, a.r(0)); let f = sys!(vm, "", vm.ext.files.get(fd)); let h = if let FKind::File(h) = f.borrow().kind { h } else { return errno(vm, "", EINVAL) }; sys!(vm, "", vm.ext.files.fs.truncate(h, a.j(1) as u64)); Ok(0) });
    n.n("close0", |vm, a| { let fd = fd_int(vm, a.r(0)); let _ = crate::a64::proc::close(vm, fd); Ok(0) });
    n.n("preClose0", |vm, a| { let fd = fd_int(vm, a.r(0)); if vm.ext.files.get(fd).is_ok_and(|f| matches!(f.borrow().kind, FKind::Net(_) | FKind::Unix(_) | FKind::Chan(..))) { crate::a64::proc::put(vm, Files::over(), fd as usize); wake_io(vm); } Ok(0) });
    n.n("closeIntFD", |vm, a| { let _ = crate::a64::proc::close(vm, a.i(0)); Ok(0) });
    n.class("Ljava/nio/MappedByteBuffer;");
    n.n("isLoaded0", |_, _| Ok(1));
    n.n("load0", |_, _| Ok(0));
    n.n("force0", |_, _| Ok(0));
}
