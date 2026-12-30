//! Functions of the native ABI that are written in Rust: the parts of libc
//! where time goes, and the platform libraries that talk to system services.
use super::blok;
use super::cpu::*;
use super::elfw::{self, Sym};
use super::proc::*;
use crate::ghost;
use crate::vm::*;
use std::collections::HashMap;

pub type HleFn = fn(&mut Vm, &mut Ctx) -> NRes;
struct Reg { fns: Vec<HleFn>, names: HashMap<&'static str, u16>, order: Vec<&'static str>, cur: &'static str }
fn reg() -> &'static Reg {
    struct S(Reg);
    unsafe impl Sync for S {}
    unsafe impl Send for S {}
    static R: std::sync::OnceLock<S> = std::sync::OnceLock::new();
    &R.get_or_init(|| {
        let mut r = Reg { fns: vec![ret], names: HashMap::new(), order: vec!["<return>"], cur: "" };
        r.f("<unimplemented>", unimplemented_);
        // stands in for an ifunc resolver; the word after it is the function's number
        r.f("<resolver>", |vm, c| Ok(vm.proc().stubs + unsafe { *(c.cpu.pc as usize as *const u32) } as u64 * 8));
        libc(&mut r);
        super::jni::functions(&mut r);
        super::ndk::functions(&mut r);
        super::parts::functions(&mut r);
        super::mediandk::functions(&mut r);
        super::pict::functions(&mut r);
        super::activity::functions(&mut r);
        super::sound::functions(&mut r);
        super::gl::functions(&mut r);
        super::ff::functions(&mut r);
        S(r)
    }).0
}
pub trait Table { fn f(&mut self, n: &'static str, f: HleFn); }
impl Table for Reg { fn f(&mut self, n: &'static str, f: HleFn) { let id = self.fns.len() as u16; self.fns.push(f); self.order.push(n); self.names.insert(n, id); let _ = self.cur; } }
pub fn get(n: u16) -> HleFn { if (super::gl::FIRST..NAMED).contains(&n) { return super::gl::call; } reg().fns.get(n as usize).copied().unwrap_or(named) }
pub fn id(n: &str) -> Option<u16> { reg().names.get(n).copied().or_else(|| super::gl::id(n)) }
pub fn name(n: u16) -> &'static str { if n >= super::gl::FIRST { return crate::gl::api::fun((n - super::gl::FIRST) as usize).map_or("?", |f| f.0); } reg().order.get(n as usize).copied().unwrap_or("?") }
fn ret(_: &mut Vm, _: &mut Ctx) -> NRes { Ok(0) }
fn unimplemented_(vm: &mut Vm, c: &mut Ctx) -> NRes { let w = locate(vm, c.cpu.pc - 4); vm.log(5, "native", &format!("unimplemented function at {w}")); Ok(0) }
/// A platform function that exists only by name: say so once, answer 0.
fn named(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let i = unsafe { *((c.cpu.pc - 4) as usize as *const u32) } >> 5 & 0xffff;
    let n = vm.proc().names.get(i as usize - NAMED as usize).cloned().unwrap_or_default();
    if !n.is_empty() { vm.log(4, "native", &format!("{n}: not available")); let k = i as usize - NAMED as usize; vm.proc().names[k] = String::new(); }
    Ok(0)
}
/// Numbers from here on are functions known only by name.
pub const NAMED: u16 = 20000;
pub fn hlt(n: u16) -> u32 { 0xd440_0000 | (n as u32) << 5 }
const RET: u32 = 0xd65f_03c0;

/// Exported names of an ELF file on disk: (name, value, type).
pub fn exports(d: &[u8]) -> Vec<(String, u64, u8, u64)> {
    crate::mem::all(d);
    // what is not there reads as zeros: this is also asked about files of apps
    fn at<const N: usize>(d: &[u8], o: usize) -> [u8; N] { o.checked_add(N).and_then(|e| d.get(o..e)).map_or([0; N], |b| b.try_into().unwrap()) }
    let g16 = |o: usize| u16::from_le_bytes(at(d, o)) as usize;
    let g32 = |o: usize| u32::from_le_bytes(at(d, o)) as usize;
    let g64 = |o: usize| u64::from_le_bytes(at(d, o));
    let (sho, shn) = (g64(40) as usize, g16(60));
    let mut v = vec![];
    if sho > d.len() { return v; }
    for i in 0..shn {
        let s = sho + i * 64;
        if g32(s + 4) != 11 { continue; } // SHT_DYNSYM
        let (o, n) = (g64(s + 24) as usize, g64(s + 32) as usize / 24);
        let str_o = g64(sho + g32(s + 40) * 64 + 24) as usize;
        if o > d.len() || str_o > d.len() { continue; }
        for k in 0..n.min((d.len() - o) / 24) {
            let e = o + k * 24;
            if g16(e + 6) == 0 { continue; }
            let q = str_o + g32(e);
            let Some(z) = d.get(q..).and_then(|b| b.iter().position(|c| *c == 0)) else { continue };
            v.push((String::from_utf8_lossy(&d[q..q + z]).into_owned(), g64(e + 8), d[e + 4] & 15, g64(e + 16)));
        }
    }
    v
}
const STUBS: &[&str] = &["liblog", "libandroid", "libEGL", "libGLESv1_CM", "libGLESv2", "libGLESv3", "libOpenSLES", "libOpenMAXAL", "libaaudio", "libmediandk", "libjnigraphics", "libvulkan", "libnativewindow", "libcamera2ndk", "libsync", "libbinder_ndk"];
/// Contents of a platform library that is ours, made when it is first opened.
pub fn lazy(vm: &mut Vm, path: &str) -> Option<Vec<u8>> {
    let n = path.strip_prefix("/system/lib64/")?.strip_suffix(".so")?;
    if !STUBS.contains(&n) { return None; }
    let d = vm.ext.files.map_file(path)?;
    let mut text: Vec<u8> = vec![];
    let mut data: Vec<u8> = vec![];
    let mut syms = vec![];
    for (name, _, ty, size) in exports(d) {
        // the linker takes a library with __cfi_check for one with checked jumps, and refuses it
        if name.is_empty() || name.starts_with("__cfi_") { continue; }
        if ty == 1 {
            let v = super::mediandk::key(&name).unwrap_or_else(|| super::sound::constant(vm, &name));
            syms.push(Sym { name, off: data.len() as u32, size: size as u32, func: false });
            data.extend(v.to_le_bytes()); data.extend(vec![0u8; (size as usize + 15 & !7).saturating_sub(8)]);
            continue;
        }
        if ty != 2 { continue; }
        let k = match id(&name) { Some(k) => k, None => { let p = vm.proc(); let k = NAMED as usize + p.names.len(); p.names.push(name.clone()); k as u16 } };
        syms.push(Sym { name, off: text.len() as u32, size: 8, func: true });
        text.extend(hlt(k).to_le_bytes());
        text.extend(RET.to_le_bytes());
    }
    // interface identifiers are pointers to distinct objects; self-pointers will do
    vm.host.forget(d);
    // each of the real ones needs these: a library of an app that names only libandroid finds the functions of libc through it
    Some(elfw::build(Some(&format!("{n}.so")), &["libc.so", "libm.so", "libdl.so"], &syms, &text, &data, None))
}
/// Prepare everything the linker is about to look for.
pub fn install(vm: &mut Vm) {
    let r = reg();
    let n = r.fns.len();
    let h: *const dyn Host = &*vm.host;
    unsafe {
        CLOCK = Some(Box::leak(Box::new(move || (*h).now())));
        WALL = Some(Box::leak(Box::new(move || (*h).wall_ms() as u64 * 1_000_000 + (*h).now() % 1_000_000)));
        #[cfg(feature = "trace")]
        let _ = holders::ON.get_or_insert_with(|| std::env::var("TINYDROID_NATIVE").is_ok());
        #[cfg(feature = "trace")]
        let plain = holders::ON != Some(true);
        #[cfg(not(feature = "trace"))]
        let plain = true;
        if plain { let mut v: Vec<Option<Leaf>> = vec![None; n]; for (n, f) in SHORT { v[id(n).unwrap() as usize] = Some(*f); } LEAVES = Box::leak(v.into_boxed_slice()); }
    }
    // one page of entry points, usable as function pointers
    let p = mmap(vm, 0, (n as u64 * 8 + 8 + 4095) & !4095, 3, 0x22, -1, 0).unwrap();
    for i in 0..n { unsafe { let q = (p + i as u64 * 8) as usize as *mut u32; *q = hlt(i as u16); *q.add(1) = RET; } }
    let pr = vm.proc();
    // where handlers of signals return to: mov x8, #139; svc #0
    pr.sigret = p + n as u64 * 8;
    unsafe { let q = pr.sigret as usize as *mut u32; *q = 0xd280_1168; *q.add(1) = 0xd400_0001; }
    pr.stubs = p;
    pr.ret = p;
    pr.park = p;
    // libraries made with Rust ask the program itself for the Java that it runs (ProtOS)
    let ready: Vec<u8> = [hlt(0), RET, hlt(id("JNI_GetCreatedJavaVMs").unwrap()), RET].iter().flat_map(|w| w.to_le_bytes()).collect();
    let e = exe(&ready, &[Sym { name: "JNI_GetCreatedJavaVMs".into(), off: 8, size: 8, func: true }]);
    vm.ext.files.synth.insert("/system/bin/tinydroid".into(), std::rc::Rc::new(e));
    // libc: which of its functions are replaced, and where others are
    let path = "/apex/com.android.runtime/lib64/bionic/libc.so";
    if let Some(d) = vm.ext.files.map_file(path) {
        let mut patch = vec![];
        let mut fns = vec![];
        for (name, v, ty, _) in exports(d) {
            let k = if ty == 2 || ty == 10 { LIBC.iter().position(|n| *n == name).and_then(|_| id(&name)) } else { None };
            if let Some(k) = k { patch.push((v, ty == 10, p + k as u64 * 8)); }
            if WANT.contains(&name.as_str()) { fns.push((name, v)); }
        }
        vm.host.forget(d);
        let pr = vm.proc();
        pr.patch = patch;
        pr.want = fns;
    }
    vm.proc().libc_path = path.into();
}
/// Called when a segment of libc has been mapped at `va` from offset `off`.
pub fn mapped(vm: &mut Vm, va: u64, off: u64, len: u64, exec: bool) {
    // in bionic's libraries addresses equal file offsets plus a per-segment constant
    if off == 0 { vm.proc().libc_base = va; }
    let p = vm.proc();
    let base = p.libc_base;
    if !exec || base == 0 { return; }
    for (v, ifunc, stub) in std::mem::take(&mut p.patch) {
        let a = base + v;
        if a < va || a + 8 > va + len { continue; }
        // a resolver returns the entry point; an ordinary function becomes one. Resolvers are only three instructions long
        let k = ((stub - vm.proc().stubs) / 8) as u32;
        patch(vm, a, &if ifunc { [hlt(2), k] } else { [hlt(k as u16), RET] });
    }
    let p = vm.proc();
    for (n, v) in std::mem::take(&mut p.want) { p.fns.insert(n, base + v); }
}
const WANT: &[&str] = &["pthread_create", "pthread_exit", "__system_property_get", "environ", "exit", "fflush"];

// ---- libc ----
const LIBC: &[&str] = &["memcpy", "memmove", "memset", "memcmp", "memchr", "strlen", "strnlen", "strcmp", "strncmp", "strchr", "strrchr", "malloc", "free", "calloc", "realloc", "memalign", "posix_memalign", "aligned_alloc", "malloc_usable_size", "valloc", "pvalloc", "mallinfo", "mallopt", "malloc_info", "android_mallopt", "reallocarray", "malloc_iterate", "malloc_disable", "malloc_enable", "malloc_backtrace",
    "__system_property_get", "__system_property_find", "__system_property_read", "__system_property_read_callback", "__system_property_foreach", "__system_property_set", "__system_properties_init", "__system_property_serial", "__system_property_area_serial", "android_set_abort_message", "getaddrinfo", "freeaddrinfo", "android_fdsan_exchange_owner_tag", "android_fdsan_close_with_tag", "android_get_device_api_level", "getifaddrs", "freeifaddrs", "getentropy", "arc4random", "arc4random_uniform", "arc4random_buf"];
/// Who holds native memory: TINYDROID_NATIVE=1 and the script command "native" (builds with "trace").
/// Without it, the questions about who holds memory have no answers.
#[cfg(not(feature = "trace"))]
pub mod holders {
    use super::*;
    pub fn on() -> bool { false }
    pub fn report(_: &mut Vm, _: usize) -> String { "built without the feature \"trace\"".into() }
    pub fn pcs(_: &mut Vm, _: usize) -> String { "built without the feature \"trace\"".into() }
}
#[cfg(feature = "trace")]
pub mod holders {
    use super::*;
    pub static mut ON: Option<bool> = None;
    static mut WHO: [u64; 6] = [0; 6];
    static mut LIVE: Option<HashMap<u64, (u64, [u64; 6])>> = None;
    #[allow(static_mut_refs)]
    pub fn call(c: &Ctx) { unsafe {
        if !*ON.get_or_insert_with(|| std::env::var("TINYDROID_NATIVE").is_ok()) { return; }
        WHO = [c.cpu.x[30], 0, 0, 0, 0, 0];
        let mut fp = c.cpu.x[29];
        for i in 1..6 { if fp < 4096 || fp & 7 != 0 || fp < c.cpu.sp || fp > c.cpu.sp + (1 << 20) { break; } WHO[i] = *((fp + 8) as usize as *const u64); fp = *(fp as usize as *const u64); }
    } }
    /// Where native code spends its instructions, sampled every few thousand of them.
    pub static mut PCS: Option<HashMap<(u32, u64), u32>> = None;
    #[allow(static_mut_refs)]
    pub unsafe fn on() -> bool { PCS.is_some() }
    #[allow(static_mut_refs)]
    pub fn sample(t: u32, pc: u64) { unsafe { if let Some(m) = PCS.as_mut() { *m.entry((t, pc & !63)).or_default() += 1; } } }
    #[allow(static_mut_refs)]
    pub fn pcs(vm: &mut Vm, top: usize) -> String {
        let m = unsafe { PCS.replace(HashMap::new()).unwrap_or_default() };
        let t: u32 = m.values().sum();
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        let mut o = format!("{t} samples\n");
        for ((id, pc), k) in v.into_iter().take(top) { let n = vm.threads.get(id as usize).and_then(|t| t.as_ref()).map(|t| t.name.clone()).unwrap_or_default(); o.push_str(&format!("{:5.1}% {n} {}\n", k as f64 * 100. / t.max(1) as f64, locate(vm, pc))); }
        o
    }
    #[allow(static_mut_refs)]
    pub fn add(p: u64, n: u64) { unsafe { if ON == Some(true) { LIVE.get_or_insert_with(HashMap::new).insert(p, (n, WHO)); } } }
    #[allow(static_mut_refs)]
    pub fn del(p: u64) { unsafe { if ON == Some(true) { if let Some(l) = LIVE.as_mut() { l.remove(&p); } } } }
    /// All blocks of the app, for the profiler of the host: the library that asked for it (those that ask for others do not count), address, bytes
    #[allow(static_mut_refs)]
    pub fn places(vm: &mut Vm) -> Vec<(String, usize, usize)> {
        let mut names: HashMap<[u64; 6], String> = HashMap::new();
        let mut o = vec![];
        unsafe { if let Some(l) = LIVE.as_ref() { for (a, (n, w)) in l {
            let who = names.entry(*w).or_insert_with(|| {
                let l: Vec<String> = w.iter().filter(|a| **a != 0).map(|a| locate(vm, *a)).map(|s| s.split('+').next().unwrap_or("").into()).collect();
                l.iter().find(|s| !["libc.so", "libc++_shared.so", "libc++.so"].contains(&s.as_str())).or(l.first()).cloned().unwrap_or_default()
            });
            o.push((format!("app {who}"), *a as usize, *n as usize));
        } } }
        o
    }
    #[allow(static_mut_refs)]
    pub fn report(vm: &mut Vm, top: usize) -> String {
        // what of a block is in memory as it is, neither packed nor empty
        let map = std::fs::File::open("/proc/self/pagemap").ok();
        let there = |a: u64, n: u64| -> u64 {
            use std::io::{Read, Seek};
            let (f, l) = (a >> 12, (a + n - 1) >> 12);
            let mut b = vec![0u8; ((l - f + 1) * 8) as usize];
            let Some(mut m) = map.as_ref() else { return 0 };
            if m.seek(std::io::SeekFrom::Start(f * 8)).is_err() || m.read_exact(&mut b).is_err() { return 0; }
            (f..=l).filter(|p| b[((p - f) * 8 + 7) as usize] & 128 != 0).map(|p| (a + n).min((p + 1) << 12) - a.max(p << 12)).sum()
        };
        let mut m: HashMap<[u64; 6], [u64; 5]> = HashMap::new();
        unsafe { if let Some(l) = LIVE.as_ref() { for (a, (n, w)) in l { let e = m.entry(*w).or_insert([0, 0, u64::MAX, 0, 0]); e[0] += n; e[1] += 1; e[2] = e[2].min(*n); e[3] = e[3].max(*n); if *n > 0 { e[4] += there(*a, *n); } } } }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1[4]));
        let sum = |i: usize| v.iter().map(|x| x.1[i]).sum::<u64>();
        let mut o = format!("native memory: {} KiB, {} KiB open, in {} blocks\n", sum(0) >> 10, sum(4) >> 10, sum(1));
        for (w, [n, k, lo, hi, open]) in v.into_iter().take(top) { let s: Vec<String> = w.iter().filter(|a| **a != 0).map(|a| locate(vm, *a)).collect(); o.push_str(&format!("{:>7} KiB {:>6} open {k:>6} of {lo}..{hi}  {}\n", n >> 10, open >> 10, s.join(" < "))); }
        o
    }
}
const MAGIC: u64 = 0x6d75_6e67_696c_2121;
/// More than that at once is a mistake of the app, and so is an alignment of more than that
const HUGE: u64 = 1 << 38;
const WIDE: u64 = 1 << 24;
/// The 16 bytes before a block that comes from the allocator of the program (blok.rs has no place for it, or is not there). First its size (38 bits), how many times 16 bytes it lies behind the start of what was asked for (21 bits), and which
/// power of two it is aligned to (5 bits): whoever gives it back has to say exactly what was taken. Then a mark that depends on the place.
unsafe fn head(u: u64, n: u64, off: u64, al: u64) { let h = u as usize as *mut u64; *h.sub(2) = n | (off >> 4) << 38 | (al.trailing_zeros() as u64) << 59; *h.sub(1) = MAGIC ^ u; }
/// Bytes of blocks that native code has: each hand counts for itself, and only the sum says something.
#[repr(align(64))]
struct Sum(std::sync::atomic::AtomicI64);
static TAKEN: [Sum; super::trap::PLACES] = [const { Sum(std::sync::atomic::AtomicI64::new(0)) }; super::trap::PLACES];
#[inline(always)]
fn count(n: i64) { let t = &TAKEN[super::trap::mine()].0; t.store(t.load(std::sync::atomic::Ordering::Relaxed) + n, std::sync::atomic::Ordering::Relaxed); }
pub fn taken() -> u64 { TAKEN.iter().map(|t| t.0.load(std::sync::atomic::Ordering::Relaxed)).sum::<i64>().max(0) as u64 }
pub fn g_alloc(n: u64, al: u64) -> u64 {
    if n >= HUGE || al > WIDE { return 0; }
    if n >= ghost::BIG as u64 && al <= 4096 { let a = ghost::block(n as usize) as u64; if a != 0 { count(n as i64); #[cfg(feature = "trace")] holders::add(a, n); return a; } }
    if blok::on() { let (a, k) = blok::alloc(n as usize, al as usize, false); if a != 0 { count(k as i64); #[cfg(feature = "trace")] holders::add(a as u64, n); return a as u64; } }
    let al = al.max(16);
    let total = n + al + 16;
    unsafe {
        let p = std::alloc::alloc(std::alloc::Layout::from_size_align_unchecked(total as usize, 16)) as u64;
        if p == 0 { return 0; }
        let u = (p + 16 + al - 1) & !(al - 1);
        head(u, n, u - p, al);
        count(n as i64);
        #[cfg(feature = "trace")]
        holders::add(u, n);
        u
    }
}
/// What calloc gives is zero to the end of its block, 16 bytes at a time, as with the allocator of a phone: apps read a little further than they asked for (media_kit
/// looks there for the end of a list).
#[inline] fn clean(p: u64, n: u64) { if p != 0 { unsafe { std::ptr::write_bytes(p as usize as *mut u8, 0, if super::blok::strict::on() { n } else { n.max(1) + 15 & !15 } as usize); } } }
/// Large zeroed blocks come straight from fresh pages, which stay untouched.
pub fn g_alloc_zeroed(n: u64) -> u64 {
    if n >= ghost::BIG as u64 { return g_alloc(n, 16); }
    if blok::on() { let (a, k) = blok::alloc(n as usize, 16, true); if a != 0 { count(k as i64); #[cfg(feature = "trace")] holders::add(a as u64, n); return a as u64; } }
    unsafe {
        let p = std::alloc::alloc_zeroed(std::alloc::Layout::from_size_align_unchecked((n + 32) as usize, 16)) as u64;
        if p == 0 { return 0; }
        let u = p + 16;
        head(u, n, 16, 16);
        count(n as i64);
        #[cfg(feature = "trace")]
        holders::add(u, n);
        u
    }
}
/// memset(d, 0, n) that does not make pages resident.
fn clear(vm: &mut Vm, d: u64, n: u64) -> u64 {
    if ghost::blank(d as usize, n as usize) { return d; }
    let (a, e) = ((d + 4095) & !4095, (d + n) & !4095);
    let z = |p: u64, n: u64| unsafe { std::ptr::write_bytes(p as usize as *mut u8, 0, n as usize) };
    if vm.ext.files.fs.zero(a, (e - a) as usize) { z(d, a - d); z(e, d + n - e); } else { z(d, n); }
    d
}
/// Size of a block, how far it lies behind its start, and its alignment
fn g_size(u: u64) -> Option<(u64, u64, u64)> { if blok::inside(u as usize) { return blok::size(u as usize).map(|n| (n as u64, 0, 0)); } if ghost::inside(u as usize) { return ghost::size(u as usize).map(|n| (n as u64, 0, 0)); } unsafe { let h = u as usize as *const u64; if *h.sub(1) != MAGIC ^ u { return None; } let v = *h.sub(2); Some((v & HUGE - 1, (v >> 38 & 0x1f_ffff) << 4, 1 << (v >> 59))) } }
pub fn g_free(u: u64) {
    if u == 0 { return; }
    #[cfg(feature = "trace")]
    holders::del(u);
    if blok::inside(u as usize) { if let Some(n) = blok::free(u as usize) { count(-(n as i64)); } return; }
    if ghost::inside(u as usize) { if let Some(n) = ghost::size(u as usize) { count(-(n as i64)); } }
    if ghost::give(u as usize) { return; }
    if let Some((n, off, al)) = g_size(u) { count(-(n as i64)); unsafe { *(u as usize as *mut u64).sub(1) = 0; std::alloc::dealloc((u - off) as usize as *mut u8, std::alloc::Layout::from_size_align_unchecked((n + al + 16) as usize, 16)); } }
}
fn b<'a>(p: u64, n: u64) -> &'a [u8] { if n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p as usize as *const u8, n as usize) } } }
fn len(p: u64) -> u64 { unsafe { std::ffi::CStr::from_ptr(p as usize as *const _).to_bytes().len() as u64 } }
fn null(c: &Ctx, p: u64) -> Result<(), Trap> { if p < 4096 { Err(Trap::New("Ljava/lang/InternalError;", format!("SIGSEGV at 0x{p:x} in libc, called from 0x{:x}", c.cpu.x[30]))) } else { Ok(()) } }
/// Name service: numbers are read here, names are asked from the host, which knows IPv4 only. `o`: where the arguments of getaddrinfo begin.
fn named_hosts(vm: &mut Vm, c: &mut Ctx, o: usize) -> NRes {
    const UNSPEC: u32 = 0; const INET: u32 = 2; const INET6: u32 = 10;
    let (h, s) = unsafe { (cstr(c.cpu.x[o]), cstr(c.cpu.x[o + 1])) };
    let hints = c.cpu.x[o + 2];
    let at = |o: u64| if hints == 0 { 0 } else { unsafe { *((hints + o) as usize as *const u32) } };
    let (flags, fam, ty, proto) = (at(0), at(4), at(8), at(12));
    if h.is_empty() && s.is_empty() { return Ok(8); } // EAI_NONAME
    if ![UNSPEC, INET, INET6].contains(&fam) { return Ok(5); } // EAI_FAMILY
    let port: u16 = match s.parse() { Ok(p) => p, Err(_) if s.is_empty() => 0, Err(_) if flags & 8 != 0 => return Ok(8), Err(_) => match s.as_str() { "https" => 443, "http" => 80, "domain" => 53, "ftp" => 21, "smtp" => 25, "imap" => 143, "imaps" => 993, "pop3" => 110, "ntp" => 123, "ssh" => 22, _ => return Ok(9) } };
    let mut scope = 0;
    let ips: Vec<Vec<u8>> = if h.is_empty() {
        let any = flags & 1 != 0;
        let mut v = vec![];
        if fam != INET { v.push(if any { vec![0; 16] } else { std::net::Ipv6Addr::LOCALHOST.octets().to_vec() }); }
        if fam != INET6 { v.push(if any { vec![0; 4] } else { vec![127, 0, 0, 1] }); }
        v
    } else if let Some((a, i)) = crate::natives::io::numeric(&h) { if fam == if a.len() == 4 { INET6 } else { INET } { return Ok(8); } scope = i; vec![a] }
    else if flags & 4 != 0 { return Ok(8); } // only a number would have done
    else if h == "localhost" { if fam == INET6 { vec![std::net::Ipv6Addr::LOCALHOST.octets().to_vec()] } else { vec![vec![127, 0, 0, 1]] } }
    else if fam == INET6 { return Ok(7); } // EAI_NODATA
    else { match crate::natives::io::resolve(vm, &h) { Ok(v) => v, Err(11) => return Err(crate::natives::io::look_again(vm, u64::MAX)), Err(_) => vec![] } };
    // who does not say what kind of socket he wants gets an entry for each
    let kinds: Vec<(u32, u32)> = match (ty, proto) { (0, 0) => vec![(1, 6), (2, 17)], (0, 17) => vec![(2, 17)], (0, p) => vec![(1, p)], (1, 0) => vec![(1, 6)], (2, 0) => vec![(2, 17)], k => vec![k] };
    let all: Vec<_> = ips.iter().filter(|i| i.len() == 4 || i.len() == 16).flat_map(|i| kinds.iter().map(move |k| (i, *k))).collect();
    if all.is_empty() { return Ok(7); }
    let mut next = 0;
    for (n, (ip, (ty, proto))) in all.iter().enumerate().rev() {
        let six = ip.len() == 16;
        let name = n == 0 && flags & 2 != 0;
        let size = 48 + 32 + if name { h.len() as u64 + 1 } else { 0 };
        let p = g_alloc(size, 16);
        unsafe {
            std::ptr::write_bytes(p as usize as *mut u8, 0, size as usize);
            let w = p as usize as *mut u32;
            *w.add(1) = if six { INET6 } else { INET }; *w.add(2) = *ty; *w.add(3) = *proto; *w.add(4) = if six { 28 } else { 16 };
            let q = p as usize as *mut u64;
            if name { std::ptr::copy_nonoverlapping(h.as_ptr(), (p + 80) as usize as *mut u8, h.len()); *q.add(3) = p + 80; }
            *q.add(4) = p + 48; *q.add(5) = next;
            let a = (p + 48) as usize as *mut u8;
            *(a as *mut u16) = if six { INET6 } else { INET } as u16;
            a.add(2).copy_from(port.to_be_bytes().as_ptr(), 2);
            a.add(if six { 8 } else { 4 }).copy_from(ip.as_ptr(), ip.len());
            if six { *(a.add(24) as *mut u32) = scope; }
        }
        next = p;
    }
    unsafe { *(c.cpu.x[o + 3] as usize as *mut u64) = next; }
    Ok(0)
}
fn libc(r: &mut dyn Table) {
    macro_rules! x { ($c:ident, $i:expr) => { $c.cpu.x[$i] } }
    r.f("memcpy", |_, c| { let (d, s, n) = (x!(c, 0), x!(c, 1), x!(c, 2)); if n != 0 { null(c, d)?; null(c, s)?; if n >= 256 && ghost::copy(d as usize, s as usize, n as usize) { return Ok(d); } unsafe { std::ptr::copy(s as usize as *const u8, d as usize as *mut u8, n as usize); } } Ok(d) });
    r.f("memmove", |_, c| { let (d, s, n) = (x!(c, 0), x!(c, 1), x!(c, 2)); if n != 0 { null(c, d)?; null(c, s)?; if n >= 256 && ghost::copy(d as usize, s as usize, n as usize) { return Ok(d); } unsafe { std::ptr::copy(s as usize as *const u8, d as usize as *mut u8, n as usize); } } Ok(d) });
    r.f("memset", |vm, c| { let (d, v, n) = (x!(c, 0), x!(c, 1), x!(c, 2)); if n != 0 { null(c, d)?; if v as u8 == 0 && n >= 1 << 16 { return Ok(clear(vm, d, n)); } unsafe { std::ptr::write_bytes(d as usize as *mut u8, v as u8, n as usize); } } Ok(d) });
    fn ord(o: std::cmp::Ordering) -> u64 { o as i8 as i64 as u64 }
    r.f("memcmp", |_, c| { let n = x!(c, 2); if n == 0 { return Ok(0); } null(c, x!(c, 0))?; null(c, x!(c, 1))?; Ok(ord(b(x!(c, 0), n).cmp(b(x!(c, 1), n)))) });
    r.f("memchr", |_, c| { let (p, v, n) = (x!(c, 0), x!(c, 1) as u8, x!(c, 2)); if n == 0 { return Ok(0); } null(c, p)?; for i in 0..n { if unsafe { *((p + i) as usize as *const u8) } == v { return Ok(p + i); } } Ok(0) });
    r.f("strlen", |_, c| { null(c, x!(c, 0))?; Ok(len(x!(c, 0))) });
    r.f("strnlen", |_, c| { let (p, n) = (x!(c, 0), x!(c, 1)); for i in 0..n { if unsafe { *((p + i) as usize as *const u8) } == 0 { return Ok(i); } } Ok(n) });
    r.f("strcmp", |_, c| { let (mut p, mut q) = (x!(c, 0), x!(c, 1)); null(c, p)?; null(c, q)?; unsafe { loop { let (s, t) = (*(p as usize as *const u8), *(q as usize as *const u8)); if s != t || s == 0 { return Ok((s as i32 - t as i32) as u32 as u64); } p += 1; q += 1; } } });
    r.f("strncmp", |_, c| { let (p, q, n) = (x!(c, 0), x!(c, 1), x!(c, 2)); if n != 0 { null(c, p)?; null(c, q)?; } unsafe { for i in 0..n { let (s, t) = (*((p + i) as usize as *const u8), *((q + i) as usize as *const u8)); if s != t || s == 0 { return Ok((s as i32 - t as i32) as u32 as u64); } } } Ok(0) });
    r.f("strchr", |_, c| { let (mut p, v) = (x!(c, 0), x!(c, 1) as u8); null(c, p)?; unsafe { loop { let s = *(p as usize as *const u8); if s == v { return Ok(p); } if s == 0 { return Ok(0); } p += 1; } } });
    r.f("strrchr", |_, c| { let (mut p, v) = (x!(c, 0), x!(c, 1) as u8); null(c, p)?; let mut l = 0; unsafe { loop { let s = *(p as usize as *const u8); if s == v { l = p; } if s == 0 { return Ok(l); } p += 1; } } });
    r.f("malloc", |vm, c| { let n = x!(c, 0); vm.proc().allocs += 1; Ok(g_alloc(n, 16)) });
    r.f("free", |_, c| { g_free(x!(c, 0)); Ok(0) });
    r.f("calloc", |_, c| { let n = x!(c, 0).saturating_mul(x!(c, 1)); if n > 1 << 38 { return Ok(0); } if n >= 1 << 16 { return Ok(g_alloc_zeroed(n)); } let p = g_alloc(n, 16); clean(p, n); Ok(p) });
    r.f("realloc", |_, c| Ok(re(x!(c, 0), x!(c, 1))));
    r.f("reallocarray", |_, c| Ok(match x!(c, 1).checked_mul(x!(c, 2)) { Some(n) => re(x!(c, 0), n), None => 0 }));
    r.f("memalign", |_, c| Ok(if x!(c, 0) > WIDE { 0 } else { g_alloc(x!(c, 1), x!(c, 0).next_power_of_two()) }));
    r.f("aligned_alloc", |_, c| Ok(if x!(c, 0).is_power_of_two() { g_alloc(x!(c, 1), x!(c, 0)) } else { 0 }));
    // 22: what was asked for is no alignment, 12: there is no memory
    r.f("posix_memalign", |_, c| { let al = x!(c, 1); if !al.is_power_of_two() || al < 8 { return Ok(22); } let p = g_alloc(x!(c, 2), al); if p == 0 { return Ok(12); } unsafe { *(x!(c, 0) as usize as *mut u64) = p; } Ok(0) });
    r.f("valloc", |_, c| Ok(g_alloc(x!(c, 0), 4096)));
    r.f("pvalloc", |_, c| Ok(g_alloc(x!(c, 0).saturating_add(4095) & !4095, 4096)));
    r.f("malloc_usable_size", |_, c| Ok(if x!(c, 0) == 0 { 0 } else { g_size(x!(c, 0)).map_or(0, |s| s.0) }));
    r.f("mallinfo", |_, c| { let p = x!(c, 8); if p >= 4096 { unsafe { std::ptr::write_bytes(p as usize as *mut u8, 0, 80); } } Ok(p) });
    for n in ["mallopt", "malloc_info", "malloc_iterate", "malloc_disable", "malloc_enable", "malloc_backtrace"] { r.f(n, |_, _| Ok(1)); }
    r.f("android_mallopt", |_, _| Ok(0));
    r.f("android_set_abort_message", |vm, c| { let s = unsafe { cstr(x!(c, 0)) }; vm.log(6, "native", &format!("abort message: {s}")); Ok(0) });
    r.f("android_get_device_api_level", |_, _| Ok(30));
    r.f("android_fdsan_exchange_owner_tag", |_, _| Ok(0));
    r.f("android_fdsan_close_with_tag", |vm, c| { let _ = super::proc::close(vm, x!(c, 0) as i32); Ok(0) });
    r.f("getentropy", |vm, c| { vm.host.random(unsafe { std::slice::from_raw_parts_mut(x!(c, 0) as usize as *mut u8, x!(c, 1) as usize) }); Ok(0) });
    r.f("arc4random", |vm, _| { let mut b = [0; 4]; vm.host.random(&mut b); Ok(u32::from_le_bytes(b) as u64) });
    // 2048 is the shadow call stack looking for a hiding place, see mmap
    r.f("arc4random_uniform", |vm, c| { let n = x!(c, 0) as u32; // the place of a shadow call stack that was just mapped: see GUARD
        if std::mem::take(&mut vm.proc().scs) || n < 2 { return Ok(0); } let mut b = [0; 4]; vm.host.random(&mut b); Ok((u32::from_le_bytes(b) % n) as u64) });
    r.f("arc4random_buf", |vm, c| { vm.host.random(unsafe { std::slice::from_raw_parts_mut(x!(c, 0) as usize as *mut u8, x!(c, 1) as usize) }); Ok(0) });
    // properties: the pointer of a prop_info is its index plus one, times 128
    fn put(p: u64, s: &str, max: usize) -> u64 { let n = s.len().min(max - 1); unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), p as usize as *mut u8, n); *((p + n as u64) as usize as *mut u8) = 0; } n as u64 }
    r.f("__system_property_get", |vm, c| { let k = unsafe { cstr(x!(c, 0)) }; let v = vm.props.iter().find(|p| p.0 == k).map(|p| p.1.clone()).unwrap_or_default(); Ok(put(x!(c, 1), &v, 92)) });
    r.f("__system_property_find", |vm, c| { let k = unsafe { cstr(x!(c, 0)) }; Ok(vm.props.iter().position(|p| p.0 == k).map_or(0, |i| (i as u64 + 1) * 128)) });
    r.f("__system_property_read", |vm, c| { let i = (x!(c, 0) / 128).wrapping_sub(1) as usize; let (k, v) = match vm.props.get(i) { Some(p) => p.clone(), None => return Ok(0) }; if x!(c, 1) != 0 { put(x!(c, 1), &k, 32); } Ok(put(x!(c, 2), &v, 92)) });
    r.f("__system_property_read_callback", |vm, c| {
        // tail call: callback(cookie, name, value, serial)
        let i = (x!(c, 0) / 128).wrapping_sub(1) as usize;
        let (k, v) = match vm.props.get(i) { Some(p) => p.clone(), None => return Ok(0) };
        let (f, cookie) = (x!(c, 1), x!(c, 2));
        let b = g_alloc((k.len() + v.len() + 2) as u64, 16);
        put(b, &k, 4096);
        let q = b + k.len() as u64 + 1;
        put(q, &v, 4096);
        c.cpu.x[1] = b; c.cpu.x[2] = q; c.cpu.x[3] = 0;
        let lr = c.cpu.x[30];
        // `Ok` sets x0 and jumps to x30, which is the callback itself
        c.cpu.x[16] = lr;
        c.tail = lr;
        c.cpu.x[30] = f;
        Ok(cookie)
    });
    for n in ["__system_property_foreach", "__system_property_set", "__system_properties_init", "__system_property_serial", "__system_property_area_serial"] { r.f(n, |_, _| Ok(0)); }
    r.f("getaddrinfo", |vm, c| named_hosts(vm, c, 0));
    // the same for one network, whose number comes first: there is only one
    r.f("android_getaddrinfofornetwork", |vm, c| named_hosts(vm, c, 1));
    r.f("freeaddrinfo", |_, c| { let mut p = x!(c, 0); while p != 0 { let n = unsafe { *((p + 40) as usize as *const u64) }; g_free(p); p = n; } Ok(0) });
    r.f("getifaddrs", |_, c| { unsafe { *(x!(c, 0) as usize as *mut u64) = 0; } Ok(0) });
    r.f("freeifaddrs", |_, _| Ok(0));
}

// ---- the same functions for the usual cases: native code calls them without anybody noticing (cpu.rs, `leaf`) ----
#[cfg(not(target_arch = "wasm32"))]
fn find(p: u64, v: u8, n: u64) -> u64 { extern "C" { fn memchr(p: *const u8, v: i32, n: usize) -> *const u8; } unsafe { memchr(p as usize as *const u8, v as i32, n.min(1 << 47) as usize) as usize as u64 } }
#[cfg(target_arch = "wasm32")]
fn find(p: u64, v: u8, n: u64) -> u64 { (0..n).find(|i| unsafe { *((p + i) as usize as *const u8) } == v).map_or(0, |i| p + i) }
/// Addresses from which a program has something to read, or which it may write to: the rest gets an answer the long way.
fn ok(p: u64) -> bool { p >= 4096 && p >> 47 == 0 }
/// What takes long uses up more of the slice.
fn time(c: &mut Cpu, n: u64) { c.left = c.left.saturating_sub((n.min(1 << 22) >> 2) as i32); }
fn copy(c: &mut Cpu) -> Option<u64> { let (d, s, n) = (c.x[0], c.x[1], c.x[2]); if n == 0 { return Some(d); } if !ok(d) || !ok(s) || n >= 256 && (ghost::inside(d as usize) || ghost::inside(s as usize)) { return None; } time(c, n); unsafe { std::ptr::copy(s as usize as *const u8, d as usize as *mut u8, n as usize); } Some(d) }
/// realloc
fn re(p: u64, n: u64) -> u64 { if p == 0 { return g_alloc(n, 16); } if n == 0 { g_free(p); return 0; } if blok::inside(p as usize) && n < HUGE { if let Some((o, k)) = blok::resize(p as usize, n as usize) { count(k as i64 - o as i64); return p; } } let o = g_size(p).map_or(0, |s| s.0); if n <= o && n * 2 > o { return p; } let q = g_alloc(n, 16); if q != 0 { let k = if o == 0 { 0 } else { o.min(n) }; unsafe { std::ptr::copy_nonoverlapping(p as usize as *const u8, q as usize as *mut u8, k as usize); } g_free(p); } q }
fn word(p: u64) -> u64 { unsafe { (p as usize as *const u64).read_unaligned() } }
/// The first place, from 0, where s and t differ or both end; at most n
fn part(s: u64, t: u64, n: u64) -> u64 {
    let mut i = 0;
    // eight at a time where that stays inside of a page
    while i < n {
        if n - i >= 8 && (s + i) & 4095 <= 4088 && (t + i) & 4095 <= 4088 {
            let (a, b) = (word(s + i), word(t + i));
            let z = a.wrapping_sub(0x0101_0101_0101_0101) & !a & 0x8080_8080_8080_8080 | a ^ b;
            if z == 0 { i += 8; continue; }
        }
        let (a, b) = unsafe { (*((s + i) as usize as *const u8), *((t + i) as usize as *const u8)) };
        if a != b || a == 0 { return i; }
        i += 1;
    }
    n
}
fn order(s: u64, t: u64, n: u64) -> u64 { let i = part(s, t, n); if i == n { return 0; } unsafe { (*((s + i) as usize as *const u8) as i32 - *((t + i) as usize as *const u8) as i32) as u32 as u64 } }
const SHORT: &[(&str, Leaf)] = &[
    ("memcpy", copy), ("memmove", copy),
    ("memset", |c| { let (d, v, n) = (c.x[0], c.x[1], c.x[2]); if n == 0 { return Some(d); } if !ok(d) || n >= 1 << 16 { return None; } time(c, n); unsafe { std::ptr::write_bytes(d as usize as *mut u8, v as u8, n as usize); } Some(d) }),
    ("memcmp", |c| { let n = c.x[2]; if n == 0 { return Some(0); } if !ok(c.x[0]) || !ok(c.x[1]) { return None; } time(c, n); Some(b(c.x[0], n).cmp(b(c.x[1], n)) as i8 as i64 as u64) }),
    ("memchr", |c| { let (p, v, n) = (c.x[0], c.x[1], c.x[2]); if n == 0 { return Some(0); } if !ok(p) { return None; } Some(find(p, v as u8, n)) }),
    ("strlen", |c| if ok(c.x[0]) { Some(len(c.x[0])) } else { None }),
    ("strcmp", |c| if ok(c.x[0]) && ok(c.x[1]) { Some(order(c.x[0], c.x[1], u64::MAX)) } else { None }),
    ("strncmp", |c| if c.x[2] == 0 { Some(0) } else if ok(c.x[0]) && ok(c.x[1]) { Some(order(c.x[0], c.x[1], c.x[2])) } else { None }),
    ("strchr", |c| { let (p, v) = (c.x[0], c.x[1] as u8); if !ok(p) { return None; } Some(find(p, v, len(p) + 1)) }),
    ("malloc", |c| if c.x[0] < ghost::BIG as u64 { Some(g_alloc(c.x[0], 16)) } else { None }),
    ("free", |c| { if ghost::inside(c.x[0] as usize) { return None; } g_free(c.x[0]); Some(0) }),
    ("realloc", |c| { let (p, n) = (c.x[0], c.x[1]); if ghost::inside(p as usize) || n >= ghost::BIG as u64 { return None; } Some(re(p, n)) }),
    ("calloc", |c| { let n = c.x[0].checked_mul(c.x[1])?; if n >= 1 << 16 { return None; } let p = g_alloc(n, 16); clean(p, n); Some(p) }),
];

/// Variable arguments, from registers or from a va_list.
pub struct Va { gp: Vec<u64>, gi: usize, fp: Vec<u64>, fi: usize, stack: u64 }
impl Va {
    /// After `n` named integer arguments of a variadic function.
    pub fn regs(c: &Ctx, n: usize) -> Va { Va { gp: c.cpu.x[n..8].to_vec(), gi: 0, fp: (0..8).map(|i| c.cpu.v[i][0]).collect(), fi: 0, stack: c.cpu.sp } }
    pub fn list(p: u64) -> Va {
        let r = |o: u64| unsafe { ((p + o) as usize as *const u64).read_unaligned() };
        let (st, gt, vt) = (r(0), r(8), r(16));
        let w = r(24);
        let (go, vo) = (w as u32 as i32 as i64, (w >> 32) as u32 as i32 as i64);
        let g = |top: u64, off: i64, step: i64| -> Vec<u64> { let mut v = vec![]; let mut o = off; while o < 0 { v.push(unsafe { ((top as i64 + o) as usize as *const u64).read_unaligned() }); o += step; } v };
        Va { gp: g(gt, go, 8), gi: 0, fp: g(vt, vo, 16), fi: 0, stack: st }
    }
    pub fn i(&mut self) -> u64 { if self.gi < self.gp.len() { self.gi += 1; self.gp[self.gi - 1] } else { let v = unsafe { (self.stack as usize as *const u64).read_unaligned() }; self.stack += 8; v } }
    pub fn d(&mut self) -> f64 { f64::from_bits(if self.fi < self.fp.len() { self.fi += 1; self.fp[self.fi - 1] } else { let v = unsafe { (self.stack as usize as *const u64).read_unaligned() }; self.stack += 8; v }) }
}
/// printf, as far as log messages need it.
pub fn printf(f: &str, a: &mut Va) -> String {
    let mut o = String::new();
    let b: Vec<char> = f.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] != '%' { o.push(b[i]); i += 1; continue; }
        i += 1;
        let (mut left, mut zero, mut plus, mut alt) = (false, false, false, false);
        while i < b.len() { match b[i] { '-' => left = true, '0' => zero = true, '+' => plus = true, '#' => alt = true, ' ' => {} _ => break } i += 1; }
        let mut w = 0i64;
        if i < b.len() && b[i] == '*' { w = a.i() as i32 as i64; i += 1; } else { while i < b.len() && b[i].is_ascii_digit() { w = w * 10 + b[i] as i64 - 48; i += 1; } }
        let mut prec = -1i64;
        if i < b.len() && b[i] == '.' { i += 1; prec = 0; if i < b.len() && b[i] == '*' { prec = a.i() as i32 as i64; i += 1; } else { while i < b.len() && b[i].is_ascii_digit() { prec = prec * 10 + b[i] as i64 - 48; i += 1; } } }
        let mut l = 0;
        while i < b.len() && matches!(b[i], 'l' | 'h' | 'z' | 'j' | 't' | 'q' | 'L') { l += match b[i] { 'h' => -1, _ => 1 }; i += 1; }
        if i >= b.len() { break; }
        let s = match b[i] {
            'd' | 'i' => { let v = a.i(); let v = if l > 0 { v as i64 } else if l == -1 { v as i16 as i64 } else if l < -1 { v as i8 as i64 } else { v as i32 as i64 }; if plus && v >= 0 { format!("+{v}") } else { v.to_string() } }
            'u' => { let v = a.i(); (if l > 0 { v } else { v as u32 as u64 }).to_string() }
            'x' => { let v = a.i(); let v = if l > 0 { v } else { v as u32 as u64 }; if alt { format!("0x{v:x}") } else { format!("{v:x}") } }
            'X' => { let v = a.i(); format!("{:X}", if l > 0 { v } else { v as u32 as u64 }) }
            'o' => { let v = a.i(); format!("{:o}", if l > 0 { v } else { v as u32 as u64 }) }
            'p' => format!("0x{:x}", a.i()),
            'c' => ((a.i() as u8) as char).to_string(),
            's' => { let p = a.i(); let mut s = if p == 0 { "(null)".to_string() } else if prec >= 0 { let mut v = vec![]; for k in 0..prec as u64 { let c = unsafe { *((p + k) as usize as *const u8) }; if c == 0 { break; } v.push(c); } String::from_utf8_lossy(&v).into_owned() } else { unsafe { cstr(p) } }; if s.len() > 8192 { s = s.chars().take(8192).collect(); } s }
            'f' | 'F' => format!("{:.*}", if prec < 0 { 6 } else { prec as usize }, a.d()),
            'g' | 'G' | 'e' | 'E' | 'a' => { let v = a.d(); if b[i] == 'e' || b[i] == 'E' { format!("{:.*e}", if prec < 0 { 6 } else { prec as usize }, v) } else { format!("{v}") } }
            '%' => "%".into(),
            'm' => "error".into(),
            c => c.to_string(),
        };
        i += 1;
        let n = s.chars().count() as i64;
        let wa = w.abs();
        if n >= wa { o.push_str(&s); } else { let p = (wa - n) as usize; if left || w < 0 { o.push_str(&s); o.extend(std::iter::repeat(' ').take(p)); } else if zero && !s.starts_with("0x") { if let Some(r) = s.strip_prefix('-') { o.push('-'); o.extend(std::iter::repeat('0').take(p)); o.push_str(r); } else { o.extend(std::iter::repeat('0').take(p)); o.push_str(&s); } } else { o.extend(std::iter::repeat(' ').take(p)); o.push_str(&s); } }
    }
    o
}
pub fn patch_libc(_vm: &mut Vm) {}

#[cfg(test)]
mod tests {
    use super::*;
    /// What native code of an app takes it gives back as it is: `strict` looks at every size. Blocks with an alignment of 128 and more had
    /// been given back smaller than they are, and the allocator on Windows stopped the program for that.
    #[test]
    fn blocks_go_back_as_they_came() {
        let mut k = 0x1234_5678_9abc_def1u64;
        let mut next = || { k ^= k << 13; k ^= k >> 7; k ^= k << 17; k };
        let mut l: Vec<(u64, u64, u8)> = vec![];
        for i in 0..20_000u32 {
            if l.len() > 200 || next() % 3 == 0 && !l.is_empty() {
                let (p, n, v) = l.swap_remove(next() as usize % l.len());
                for a in [0, n / 2, n.saturating_sub(1)] { if a < n { assert_eq!(unsafe { *((p + a) as usize as *const u8) }, v, "byte {a} of {n}"); } }
                if next() % 2 == 0 { g_free(p); } else { let q = re(p, n * 2 + 1); assert!(q != 0); if n > 0 { assert_eq!(unsafe { *(q as usize as *const u8) }, v); } g_free(q); }
                continue;
            }
            let (al, n) = (1u64 << next() % 17, next() % if i % 50 == 0 { 300_000 } else { 700 });
            let (p, al) = if next() % 5 == 0 { (g_alloc_zeroed(n), 16) } else { (g_alloc(n, al), al) };
            assert!(p != 0 && p % al == 0);
            assert_eq!(g_size(p).unwrap().0, n);
            unsafe { std::ptr::write_bytes(p as usize as *mut u8, i as u8, n as usize); }
            l.push((p, n, i as u8));
        }
        for (p, ..) in l { g_free(p); }
        assert_eq!(g_alloc(u64::MAX, 16), 0);
        assert_eq!(g_alloc(u64::MAX - 40, 4096), 0);
        assert_eq!(g_alloc(16, 1 << 40), 0);
    }
}
