//! Natives of which a device without the hardware needs only a little: they say what there is not.
use crate::heap::*;
use crate::natives::io::{errno, fd_int, inet, wake_io};
use crate::vfs::*;
use crate::vm::*;

/// name, number, flags, address, bits of the network, bytes in a packet
type Net = (&'static str, u32, u32, [u8; 4], u32, u32);
fn nets(vm: &Vm) -> Vec<Net> {
    // up, running and either the loopback or something that can broadcast
    let mut v = vec![("lo", 1, 0x49, [127, 0, 0, 1], 8, 65536)];
    if vm.props.iter().any(|p| p.0 == "tinydroid.net" && p.1 == "true") { v.push(("wlan0", 2, 0x1043, WLAN, 24, 1500)); }
    v
}
/// Move bytes from one descriptor to another without Java seeing them.
fn pass(vm: &mut Vm, name: &str, from: i32, at: Option<u64>, to: i32, n: u64) -> NRes {
    let mut b = vec![0u8; n.min(128 << 10) as usize];
    // to a socket of the machine: only what that takes is read
    let net = vm.ext.files.get(to).ok().and_then(|f| { let f = f.borrow(); if let FKind::Net(h) = f.kind { Some((h, f.flags & O_NONBLOCK != 0)) } else { None } });
    if let (Some((h, nb)), Ok(own)) = (net, vm.ext.files.seek(from, 0, 1)) {
        let from_at = at.unwrap_or(own as u64);
        let k = match vm.ext.files.read(from, &mut b, Some(from_at), &mut |b| b.fill(0)) { Ok(k) => k.unwrap_or(0), Err(e) => return errno(vm, name, e) };
        if k == 0 { return Ok(0); }
        return match vm.host.net_send(h, &b[..k], None) {
            Ok(k) => { if at.is_none() { let _ = vm.ext.files.seek(from, from_at as i64 + k as i64, 0); } Ok(k as u64) }
            Err(EAGAIN) if !nb => Err(crate::natives::io::look_again(vm, u64::MAX)),
            Err(e) => errno(vm, name, e),
        };
    }
    // what an app makes comes one piece at a time
    if crate::fw::proxy::is(vm, from) {
        if !vm.ext.files.room(to) { return if vm.ext.files.get(to).is_ok_and(|f| f.borrow().patient()) { Err(Trap::Block(Wait::Io(to, true))) } else { errno(vm, name, EAGAIN) }; }
        let k = match crate::fw::proxy::native(vm, |vm, new| crate::fw::proxy::read(vm, from, &[(b.as_mut_ptr(), b.len())], at, new))? { Ok(k) => k, Err(e) => return errno(vm, name, e) };
        let r = vm.ext.files.write_whole(to, &b[..k]);
        wake_io(vm);
        return match r { Ok(_) => Ok(k as u64), Err(e) => errno(vm, name, e) };
    }
    let (mut all, mut pos) = (0u64, at);
    while all < n {
        // nothing is taken that nobody has room for
        if !vm.ext.files.room(to) {
            if all > 0 { break; }
            if vm.ext.files.get(to).is_ok_and(|f| f.borrow().patient()) { return Err(Trap::Block(Wait::Io(to, true))); }
            return errno(vm, name, EAGAIN);
        }
        let k = b.len().min((n - all) as usize);
        let k = match vm.ext.files.read(from, &mut b[..k], pos, &mut |b| b.fill(0)) {
            Ok(Some(k)) => k,
            Ok(None) if all > 0 => break,
            Ok(None) => { if vm.ext.files.get(from).map_or(true, |f| f.borrow().flags & O_NONBLOCK != 0) { return errno(vm, name, EAGAIN); } return Err(Trap::Block(Wait::Io(from, false))); }
            Err(e) => return errno(vm, name, e),
        };
        if k == 0 { break; }
        if let Err(e) = vm.ext.files.write_whole(to, &b[..k]) { return errno(vm, name, e); }
        all += k as u64;
        if let Some(p) = &mut pos { *p += k as u64; }
    }
    wake_io(vm);
    Ok(all)
}
/// An offset that is given and taken back, as android.system.Int64Ref
fn slot(vm: &Vm, r: Ref) -> Option<u64> { if r == 0 { None } else { Some(vm.get_field(r, "value")) } }
pub fn register(n: &mut Nats) {
    n.class("Llibcore/io/Linux;");
    n.n("getifaddrs", |vm, _| {
        let c = vm.boot("Landroid/system/StructIfaddrs;");
        let mut v = vec![];
        for (name, _, flags, ip, bits, _) in nets(vm) {
            let mask = (u32::MAX << (32 - bits)).to_be_bytes();
            let o = vm.heap.new_obj(c);
            let s = vm.str_new(name);
            vm.set_field(o, "ifa_name", s as u64);
            vm.set_field(o, "ifa_flags", flags as u64);
            for (f, x) in [("ifa_addr", ip), ("ifa_netmask", mask), ("ifa_broadaddr", std::array::from_fn(|i| ip[i] | !mask[i]))] { if f != "ifa_broadaddr" || flags & 2 != 0 { let a = inet(vm, None, &x); vm.set_field(o, f, a as u64); } }
            v.push(o);
        }
        let a = vm.array_of(c);
        Ok(vm.arr_refs(a, &v) as u64)
    });
    n.n("if_nametoindex", |vm, a| { let s = vm.str_get(a.r(1)); Ok(nets(vm).iter().find(|x| x.0 == s).map_or(0, |x| x.1) as u64) });
    n.n("if_indextoname", |vm, a| { let i = a.u(1); Ok(nets(vm).iter().find(|x| x.1 == i).map_or(0, |x| vm.str_new(x.0)) as u64) });
    n.n("ioctlFlags", |vm, a| { let s = vm.str_get(a.r(2)); match nets(vm).iter().find(|x| x.0 == s) { Some(x) => Ok(x.2 as u64), None => errno(vm, "ioctl", 19) } });
    n.n("ioctlMTU", |vm, a| { let s = vm.str_get(a.r(2)); match nets(vm).iter().find(|x| x.0 == s) { Some(x) => Ok(x.5 as u64), None => errno(vm, "ioctl", 19) } });
    n.n("ioctlInetAddress", |vm, a| { let s = vm.str_get(a.r(3)); match nets(vm).iter().find(|x| x.0 == s) { Some(x) => { let ip = x.3; Ok(inet(vm, None, &ip) as u64) } None => errno(vm, "ioctl", 19) } });
    // (to, from, offset, count)
    n.n("sendfile", |vm, a| { let (to, from) = (fd_int(vm, a.r(1)), fd_int(vm, a.r(2))); let at = slot(vm, a.r(3)); let k = pass(vm, "sendfile", from, at, to, a.j(4).max(0) as u64)?; if let Some(p) = at { vm.set_field(a.r(3), "value", p + k); } Ok(k) });
    // (from, offset, to, offset, count, flags)
    n.n("splice", |vm, a| { let (from, to) = (fd_int(vm, a.r(1)), fd_int(vm, a.r(3))); let at = slot(vm, a.r(2)); let k = pass(vm, "splice", from, at, to, a.j(5).max(0) as u64)?; if let Some(p) = at { vm.set_field(a.r(2), "value", p + k); } Ok(k) });
    n.n("symlink", |vm, a| { let (to, p) = (vm.str_get(a.r(1)), vm.str_get(a.r(2))); match vm.ext.files.fs.symlink(&to, &p) { Ok(()) => Ok(0), Err(e) => errno(vm, "symlink", e) } });
    // better no than a yes that is not true
    n.n("link", |vm, _| errno(vm, "link", EPERM));
    n.n("mkfifo", |vm, a| { let p = vm.str_get(a.r(1)); match vm.ext.files.mkfifo(&p, a.i(2) as u32 & 0o777) { Ok(()) => Ok(0), Err(e) => errno(vm, "mkfifo", e) } });
    n.n("mincore", |vm, _| errno(vm, "mincore", ENOSYS));
    for s in ["execv", "execve"] { n.n(s, |vm, _| errno(vm, "execve", EACCES)); }
    n.n("waitpid", |vm, _| errno(vm, "waitpid", 10));
    n.n("getpgid", |_, _| Ok(4321));

    // no sensors: the first one is not there
    n.class("Landroid/hardware/SystemSensorManager;");
    for s in ["nativeClassInit", "nativeGetSensorAtIndex", "nativeGetDynamicSensors", "nativeIsDataInjectionEnabled", "nativeDestroyDirectChannel"] { n.n(s, |_, _| Ok(0)); }
    n.n("nativeCreate", |_, _| Ok(1));

    // no microphone: how much room a recording would need can be told, making one fails as when the microphone is taken
    n.class("Landroid/media/AudioRecord;");
    n.n("native_get_min_buff_size", |_, a| { let b = match a.i(2) { 3 => 1, 2 => 2, 4 => 4, _ => return Ok(-2i32 as u32 as u64) }; if !(4000..=192_000).contains(&a.i(0)) { return Ok(-2i32 as u32 as u64); } Ok(((a.i(0) / 25).max(256) * a.i(1).max(1) * b) as u64) });
    n.n("native_setup", |_, _| Ok(-20i32 as u32 as u64));
    for s in ["native_finalize", "native_release", "native_stop"] { n.n(s, |_, _| Ok(0)); }
}
