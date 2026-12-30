#![cfg_attr(windows, windows_subsystem = "windows")]
//! Native front end.
//!
//!   tinydroid.exe                                        a window (Windows)
//!   tinydroid --serve 8080 [--net] [--app a.apk ...]     use it in a browser window
//!   tinydroid app.apk --script "wait 2000; tap 360 640; shot a.png; mem"     headless
/// A log that cannot be written (the disk is full, whoever read it is gone) is no reason to end: those of the standard library panic then.
macro_rules! eprintln { ($($a:tt)*) => {{ use std::io::Write as _; let _ = writeln!(std::io::stderr(), $($a)*); }} }
macro_rules! println { ($($a:tt)*) => {{ use std::io::Write as _; let _ = writeln!(std::io::stdout(), $($a)*); }} }
mod own;
mod old;
mod ahead;
mod parts;
mod prog;
mod adb;
mod big;
mod cold;
mod console;
mod disk;
mod fonts;
mod link;
mod net;
mod one;
#[cfg(unix)]
#[path = "unix/mod.rs"]
mod os;
#[cfg(windows)]
#[path = "win/mod.rs"]
mod os;
mod roam;
mod serve;
mod web;
mod card;
mod vault;
#[cfg(all(feature = "trace", unix))]
mod prof;
#[cfg(all(feature = "trace", unix))]
#[global_allocator]
static A: prof::Prof = prof::Prof;
#[cfg(all(not(feature = "trace"), unix))]
#[global_allocator]
static A: big::Big<std::alloc::System> = big::Big(std::alloc::System);
use tinydroid_core::gfx::geom::IRect;
use tinydroid_core::machine::*;
use tinydroid_core::vm::*;
use tinydroid_core::tr;

/// Where the picture goes
#[derive(Clone)]
enum View { Nowhere, Page(std::rc::Rc<std::cell::RefCell<serve::Serve>>, (i32, i32)), Window }
struct H { data: String, /* a file with code that is being written (vault.rs) */ shelf: Option<std::fs::File>, t0: std::time::Instant, seen: std::cell::Cell<(u64, u64)>, quiet: i32, net: net::Net, sound: std::rc::Rc<std::cell::RefCell<Sound>>, view: View, fonts: fonts::Fonts }
/// The test app has said that it is done.
static SUITE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// What the device plays, on its way to the window
#[derive(Default)]
struct Sound { on: bool, pcm: Vec<i16>, file: String }
/// A clock for measuring (TINYDROID_CLOCK=work): it goes while this process works, and what would be waited for is there at once. So it is all
/// the same what else the computer does. 0: the usual clock; otherwise ns that were skipped
static SKIPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn skipped() -> u64 { SKIPPED.load(std::sync::atomic::Ordering::Relaxed) }
impl Host for H {
    fn turned(&mut self, w: i32, h: i32) { match &mut self.view { View::Nowhere => {} View::Page(_, s) => *s = (w, h), View::Window => os::window::turned(w, h) } }
    fn game(&mut self, on: bool) { os::game(on) }
    fn crowd(&mut self, on: bool) { if on { os::crowd() } }
    fn ready(&mut self) -> bool { match &self.view { View::Nowhere => true, View::Page(w, _) => w.borrow().ready(), View::Window => os::window::ready() } }
    fn show(&mut self, all: &IRect, part: &IRect, px: &[u8], stride: usize, _more: bool) { match &self.view { View::Nowhere => {} View::Page(w, s) => w.borrow_mut().show(*s, all, part, px, stride), View::Window => os::window::show(all, part, px, stride, _more) } }
    #[cfg(windows)]
    fn kept(&mut self, w: i32, h: i32, moving: bool) -> Option<Sheets> { if let View::Window = self.view { os::window::kept(w, h, moving) } else { None } }
    #[cfg(unix)]
    fn kept(&mut self, w: i32, h: i32, _moving: bool) -> Option<Sheets> { if let View::Window = self.view { os::window::kept(w, h) } else { None } }
    fn there(&mut self, changed: &[IRect]) { if let View::Window = self.view { os::window::there(changed) } }
    #[cfg(windows)]
    fn way(&mut self, n: u32) -> String { if let View::Window = self.view { os::window::way(n) } else { String::new() } }
    #[cfg(windows)]
    fn beat(&mut self, hz: u32, game: bool) -> Option<(u64, u64, u64)> { if let View::Window = self.view { os::window::beat(self.now(), hz, game) } else { None } }
    #[cfg(windows)]
    fn hold(&mut self, until: u64) { if let View::Window = self.view { os::window::hold(until.saturating_sub(if until == 0 { 0 } else { self.now() })) } }
    fn gl(&mut self) -> Result<Box<dyn tinydroid_core::gl::host::Driver>, String> { card::begin(tinydroid_core::gl::host::insists())?; let d = os::gl::open(tinydroid_core::gl::host::desktop())?; cold::thaw(); Ok(d) }
    fn listening(&self) -> bool { self.sound.borrow().on }
    fn font(&mut self, script: &str) -> Option<(&'static [u8], usize)> { self.fonts.find(script) }
    fn audio(&mut self, pcm: &[i16]) { self.sound.borrow_mut().pcm.extend_from_slice(pcm) }
    /// While a computer sleeps, the clock of Windows goes on and that of Linux stands still. Apps know the latter:
    /// hours that nobody saw pass do not count, or everything that was to happen in them would happen at once.
    fn now(&self) -> u64 {
        if skipped() != 0 { return os::spent() + skipped(); }
        let t = self.t0.elapsed().as_nanos() as u64;
        let (last, mut lost) = self.seen.get();
        if cfg!(windows) && last != 0 && t > last + 60_000_000_000 { lost += t - last; }
        self.seen.set((t, lost));
        t - lost + 1_000_000_000
    }
    fn spent(&self) -> u64 { os::spent() }
    fn wall_ms(&self) -> i64 { if skipped() != 0 { return 1_798_200_000_000 + (self.now() / 1_000_000) as i64; } std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64 }
    fn log(&mut self, p: i32, tag: &str, m: &str) { if (tag == "Suite" && m == "done") || (tag == "Uji" && m.starts_with("done, ")) { SUITE.store(true, std::sync::atomic::Ordering::Relaxed); } if p >= self.quiet { use std::io::Write; let s = format!("{:7.3} {} {}: {}\n", self.t0.elapsed().as_secs_f64(), b"??VDIWEF"[p as usize & 7] as char, tag, m); let _ = std::io::stderr().write_all(s.as_bytes()); } }
    fn random(&mut self, b: &mut [u8]) { os::random(b) }
    fn forget(&mut self, d: &'static [u8]) { os::forget(d) }
    fn resident(&self) -> (u64, u64) { os::resident() }
    fn parts(&self) -> String { cold::parts() + &os::parts() + &ahead::said() }
    fn opened(&self) -> (u64, u64) { cold::opened() }
    fn rss_kb(&self) -> (u64, u64) { let m = os::usage(); (m.0, m.1) }
    fn shown(&self) -> (u64, u64) { os::shown() }
    fn written(&self) -> (u64, u64) { (os::written(), disk::ram()) }
    fn launch(&mut self, p: &tinydroid_core::vm::Program) -> Result<Box<dyn tinydroid_core::vm::Prog>, i32> { prog::start(p) }
    fn resolve(&mut self, h: &str) -> Result<Vec<Vec<u8>>, i32> { self.net.resolve(h) }
    fn servers(&mut self) -> String { self.net.servers() }
    fn net_socket(&mut self, _f: i32, ty: i32) -> Result<i32, i32> { self.net.socket(ty) }
    fn net_connect(&mut self, h: i32, ip: &[u8], port: u16) -> Result<(), i32> { self.net.connect(h, ip, port) }
    fn net_send(&mut self, h: i32, b: &[u8], to: Option<(&[u8], u16)>) -> Result<usize, i32> { self.net.send(h, b, to) }
    fn net_recv(&mut self, h: i32, b: &mut [u8], peek: bool) -> Result<(usize, Option<(Vec<u8>, u16)>), i32> { self.net.recv(h, b, peek) }
    fn net_avail(&mut self, h: i32) -> usize { self.net.avail(h) }
    fn net_udp(&mut self, h: i32) -> bool { self.net.udp(h) }
    fn net_bind(&mut self, h: i32, ip: &[u8], port: u16) -> Result<(), i32> { self.net.bind(h, ip, port) }
    fn net_share(&mut self, h: i32) { self.net.share(h) }
    fn net_name(&mut self, h: i32, peer: bool) -> Option<(Vec<u8>, u16)> { self.net.name(h, peer) }
    fn net_shut(&mut self, h: i32, how: i32) { self.net.shut(h, how) }
    fn net_poll(&mut self, h: i32) -> u16 { self.net.poll(h) }
    fn net_error(&mut self, h: i32) -> i32 { self.net.error(h) }
    fn net_close(&mut self, h: i32) { self.net.close(h) }
    fn net_quiet(&mut self) -> u64 { self.net.quiet() }
    fn net_count(&mut self) -> [u64; 4] { self.net.count }
    fn vault(&mut self, name: &str, put: Option<&[u8]>) -> Option<Vec<u8>> { vault::keep(&self.data, name, put) }
    fn build(&self) -> Option<u64> { vault::program() }
    #[cfg(target_arch = "x86_64")]
    fn shelf(&mut self, name: &str, what: tinydroid_core::dj::kept::Shelf) -> Option<usize> { vault::shelf(&self.data, &mut self.shelf, name, what) }
    fn web(&mut self, cmd: &str) -> bool { web::tell(cmd) }
    fn web_said(&mut self) -> Option<(u32, String)> { web::said() }
    fn web_kb(&self) -> u64 { web::kb() }
    fn net_belled(&mut self) -> bool { self.net.rang || os::sock::belled() }
    fn net_rang(&mut self) -> bool { std::mem::take(&mut self.net.rang) | os::sock::rang() }
}
pub const JARS: &[&str] = &["/apex/com.android.art/javalib/core-oj.jar", "/apex/com.android.art/javalib/core-libart.jar", "/apex/com.android.art/javalib/core-icu4j.jar", "/apex/com.android.art/javalib/okhttp.jar", "/apex/com.android.art/javalib/bouncycastle.jar", "/apex/com.android.art/javalib/apache-xml.jar",
    "/system/framework/ext.jar", "/system/framework/framework.jar", "/system/framework/telephony-common.jar", "/system/framework/voip-common.jar", "/system/framework/ims-common.jar", "/system/framework/framework-atb-backward-compatibility.jar",
    "/apex/com.android.conscrypt/javalib/conscrypt.jar", "/apex/com.android.media/javalib/updatable-media.jar", "/apex/com.android.mediaprovider/javalib/framework-mediaprovider.jar", "/apex/com.android.os.statsd/javalib/framework-statsd.jar", "/apex/com.android.permission/javalib/framework-permission.jar", "/apex/com.android.sdkext/javalib/framework-sdkextensions.jar", "/apex/com.android.wifi/javalib/framework-wifi.jar", "/apex/com.android.tethering/javalib/framework-tethering.jar"];
/// Every DEX of the boot class path, in place inside the mapped jars.
fn boot(sys: &str, own: &str) -> Result<Vec<(String, &'static [u8])>, String> {
    let mut v = vec![("/system/framework/tinydroid.jar".to_string(), os::map(own)?)];
    // an image made by tools/mkimage.py has the platform code laid out by profile
    let d = format!("{sys}/system/framework");
    if std::path::Path::new(&format!("{d}/classes.dex")).exists() { for i in 1.. { let p = format!("{d}/classes{}.dex", if i == 1 { String::new() } else { i.to_string() }); if !std::path::Path::new(&p).exists() { break; } v.push(("/system/framework/framework.jar".into(), os::map(&p)?)); #[cfg(feature = "lazy")] if std::env::var("TINYDROID_WATCH").map_or(false, |w| p.ends_with(&w)) { os::fs::WATCH.store(v.last().unwrap().1.as_ptr() as usize, std::sync::atomic::Ordering::Relaxed); } } return Ok(v); }
    for j in JARS {
        let d = os::map(&format!("{sys}{j}"))?;
        let z = tinydroid_core::zip::Zip::parse(d, j).ok_or(format!("{j}: not a jar"))?;
        for i in 1.. {
            let n = if i == 1 { "classes.dex".to_string() } else { format!("classes{i}.dex") };
            match z.entry(&n) { Some(e) => v.push((j.to_string(), if e.method == 0 { z.raw(&e) } else { Box::leak(z.read(&n).unwrap().into_owned().into_boxed_slice()) })), None => break }
        }
    }
    Ok(v)
}
/// Folders that every phone has. Who deletes one of them does not get it back, unless all are gone.
pub fn folders(data: &str) { let r = format!("{data}/storage/emulated/0"); if !std::path::Path::new(&format!("{r}/Download")).exists() { for d in ["Download", "Pictures", "DCIM", "Movies", "Music", "Documents"] { let _ = std::fs::create_dir_all(format!("{r}/{d}")); } } }
/// Where a file of the shared storage lies on this computer.
pub fn outside(data: &str, share: &str, guest: &str) -> Option<String> {
    let p = tinydroid_core::vfs::norm(guest);
    let r = p.strip_prefix("/sdcard").or_else(|| p.strip_prefix("/storage/emulated/0"))?;
    if !r.is_empty() && !r.starts_with('/') { return None; }
    Some(match r.strip_prefix("/Computer") { Some(k) if !share.is_empty() && (k.is_empty() || k.starts_with('/')) => format!("{share}{k}"), _ => format!("{data}/storage/emulated/0{r}") })
}
/// The browser has started this process with an address. False: another one has it now, or nobody waits for it.
fn linked(o: &mut Opt) -> bool {
    let Some(u) = &o.link else { return true };
    match link::hand(&o.data, u) { Ok(None) => false, Ok(a) => { o.open = a; true } Err(()) => { eprintln!("nobody waits for this address"); false } }
}
/// Start over in the same process with another app. Nothing of the old one stays in memory.
fn become_(open: &str, script: &str, age: f64, keep: Option<String>, m: &mut Machine, adb: &mut Option<adb::Adb>, talk: &mut Option<console::Talk>) -> ! {
    tinydroid_core::hands::halt();
    if let Some(t) = talk { t.leave(); }
    let mut v: Vec<String> = ["--open", open, "--script", script, "--age"].iter().map(|x| x.to_string()).collect();
    v.push(age.to_string());
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() { if ["--open", "--script", "--age", "--fds", "--adb-fds"].contains(&x.as_str()) { a.next(); } else if x == "--link" { break; } else { v.push(x); } }
    if let Some(k) = keep { v.push("--fds".into()); v.push(k); }
    if let Some(a) = adb { a.finish(m); v.push("--adb-fds".into()); v.push(a.keep()); }
    leave(m);
    os::again(&v)
}
/// The last thing before another process goes on, or none.
fn leave(m: &mut Machine) { tinydroid_core::adb::exec::end(&mut m.vm); card::end(); web::end(); m.vm.ext.files.fs.sync(); std::env::set_var("TINYDROID_WROTE", disk::keep()); }
/// How much went to the disk
fn wrote() -> String { format!("written to the disk: {:.1} MB; only in RAM: {:.1} MB", os::written() as f64 / 1048576., disk::ram() as f64 / 1048576.) }
#[cfg(windows)]
const FIRST: &str = "  (nothing)        a window with the home screen; --offline: without network\n  --check [FILE]   try out whether everything works on this computer; what comes out is a text\n";
#[cfg(not(windows))]
const FIRST: &str = "";
const HELP: &str = "  --serve PORT     show the screen at http://localhost:PORT
  --app FILE       install an APK for this run (repeatable); APKs in storage/data/app stay.
                   An archive (.xapk .apks .apkm .zip) is installed for good, a folder with base.apk and its parts is used where it is
  --net            let apps use the network of this computer
  --proxy URL      reach it through an HTTP proxy
  --share DIR      a folder of this computer that apps see as /sdcard/Computer
  --sim CC         a SIM card from this country, e.g. id or my, to try apps with (default: no card)
  --adb [PORT]     let adb of this computer connect to port 5555 or another one; --no-adb: do not
  --budget MB      give file pages back and pack unused memory above this (default 50)
  --no-pack        never pack memory
  --no-jit         never translate native code of apps, only interpret it (as TINYDROID_JIT=0 does)
  --safe-writes    caches of apps on the disk instead of in memory, and data goes to the disk when an app asks for it
  --fps N          frames per second: 30, 60, 90, 120 or another number; dynamic: as there is something new, up to 60
  --gl gpu|cpu     who draws OpenGL: the graphics card of this computer or the processor; auto: as it fits
  --game           mode for games for whatever runs: no limit for memory, 60 frames per second; --no-game: never. Without either it is on for games
  --landscape      hold the device lying, for apps that do not mind
  --link ADDRESS   from the browser of this computer: an address for an app that waits for one (always the last option)
  --console        a shell of the device, for commands such as fps, laju, game, putar, pm, am, input (bantuan lists them)
  --size WxH --dpi N --locale id-ID --565
  --sys DIR --data DIR     system image and storage
  --script \"...\"  headless: wait ms; tap x y; swipe x y x y ms; key n; text s; rotate 0|1; shot f.png; mem.
                   What touches or reads an app (tap, swipe, key, text ...) works for apps under development (android:debuggable)
  --log 2..7       least important message to print";
struct Opt { link: Option<String>, speaks: Option<String>, console: bool, window: bool, #[cfg(unix)] name: String, #[cfg(unix)] id: String, #[cfg(unix)] view: Option<String>, #[cfg(windows)] from: isize, #[cfg(windows)] died: Option<String>, #[cfg(windows)] rose: Option<u32>, nopack: bool, program: bool, adb: Option<u16>, afds: Option<String>, serve: Option<u16>, fds: Option<String>, proxy: Option<String>, apk: String, apps: Vec<String>, open: Option<String>, age: f64, share: String, script: String, cfg: Config, trace: u32, sys: String, data: String, dex: String, quiet: i32, stats: bool }
/// The kinds of --trace, by name
fn traces(v: &str) -> u32 { v.split(',').map(|t| match t { "class" => T_CLASS, "call" => T_CALL, "exc" => T_EXC, "native" => T_NATIVE, "gc" => T_GC, "thread" => T_THREAD, "jni" => T_JNI, "svc" => T_SVC, "step" => T_STEP, "slow" => T_SLOW, _ => 0 }).fold(0, |x, y| x | y) }
fn main() {
    // a panic that nobody waits for ends all of it, whichever thread it is in
    let tell = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| if !tinydroid_core::a64::trap::heard(i) { tell(i); std::process::abort() }));
    os::init();
    #[cfg(all(feature = "trace", unix))]
    if std::env::var("TINYDROID_HEAP").is_ok() { prof::begin(); }
    #[cfg(feature = "trace")]
    if std::env::var_os("TINYDROID_USED").is_some() { tinydroid_core::dex::used::ON.store(true, std::sync::atomic::Ordering::Relaxed); }
    let mut o = Opt { link: None, speaks: None, console: false, window: cfg!(windows), #[cfg(unix)] name: "Android".into(), #[cfg(unix)] id: "org.ultima.Android".into(), #[cfg(unix)] view: None, #[cfg(windows)] from: 0, #[cfg(windows)] died: None, #[cfg(windows)] rose: None, nopack: false, program: false, adb: None, afds: None, serve: None, fds: None, proxy: None, apk: String::new(), apps: vec![], open: None, age: 0., share: String::new(), script: "wait 3000; shot /tmp/shot.png; mem".into(), cfg: Config::default(), trace: 0, sys: String::new(), data: String::new(), dex: String::new(), quiet: 4, stats: false };
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let mut raw: Vec<String> = vec![];
    let mut noadb = false;
    let mut jit = std::env::var("TINYDROID_JIT").map_or(true, |v| v != "0");
    #[cfg(windows)]
    let (mut pick, mut off, mut check, mut probe) = (None, false, None, None);
    while i < a.len() {
        let v = a.get(i + 1).cloned().unwrap_or_default();
        i += 2;
        match a[i - 2].as_str() {
            "--size" => { let (w, h) = v.split_once('x').unwrap(); o.cfg.w = w.parse().unwrap(); o.cfg.h = h.parse().unwrap(); }
            "--program" => { o.program = true; i -= 1; }
            "--no-pack" => { o.nopack = true; i -= 1; }
            "--no-jit" => { jit = false; i -= 1; }
            "--safe-writes" => { disk::SAFE.store(true, std::sync::atomic::Ordering::Relaxed); i -= 1; }
            "--adb" => match v.parse() { Ok(p) => o.adb = Some(p), Err(_) => { o.adb = Some(5555); i -= 1; } },
            "--no-adb" => { noadb = true; i -= 1; }
            // a window on the desktop, what it is called, and a file that somebody wants to see in it
            #[cfg(unix)]
            "--window" => { o.window = true; i -= 1; }
            #[cfg(unix)]
            "--name" => o.name = v,
            #[cfg(unix)]
            "--id" => o.id = v,
            #[cfg(unix)]
            "--view" => o.view = Some(v),
            "--adb-fds" => o.afds = Some(v),
            #[cfg(windows)]
            "--from" => o.from = v.parse().unwrap_or(0),
            #[cfg(windows)]
            "--died" => o.died = Some(v),
            #[cfg(windows)]
            "--rose" => o.rose = os::window::risen(&v),
            #[cfg(windows)]
            "--pick" => pick = Some(v),
            #[cfg(windows)]
            "--check" => check = Some(if v.is_empty() || v.starts_with("--") { i -= 1; String::new() } else { v }),
            #[cfg(windows)]
            "--probe" => probe = Some(v),
            #[cfg(windows)]
            "--offline" => { off = true; i -= 1; }
            "--dpi" => o.cfg.dpi = v.parse().unwrap(),
            "--fps" => o.cfg.props.push(("tinydroid.fps".into(), v.parse::<u32>().unwrap_or(0).to_string())),
            "--console" => { o.console = true; i -= 1; }
            "--game" | "--no-game" => { o.cfg.props.push(("tinydroid.game".into(), if a[i - 2] == "--game" { "on" } else { "off" }.into())); i -= 1; }
            "--landscape" => { o.cfg.props.push(("tinydroid.rotate".into(), "1".into())); i -= 1; }
            "--script" => o.script = v,
            "--sys" => o.sys = v,
            "--data" => o.data = v,
            "--share" => o.share = v,
            // these are for tests, and a package does not know them
            "--dex" if cfg!(feature = "trace") => o.dex = v,
            "--log" => o.quiet = v.parse().unwrap(),
            "--locale" => o.speaks = Some(v),
            "--sim" => o.cfg.sim = if v == "none" { String::new() } else { v.to_lowercase() },
            "--budget" => o.cfg.budget_mb = v.parse().unwrap(),
            "--app" => o.apps.push(v),
            "--open" => o.open = Some(v),
            // it comes from outside: whatever stands behind it is a part of it and no option
            "--link" => { o.link = Some(a[i - 1..].join(" ")); break; }
            "--age" => o.age = v.parse().unwrap(),
            "--net" => { o.cfg.net = true; i -= 1; }
            // (what an app under development or a test asks for; what the device says about itself is not to be chosen)
            "--prop" => { let (k, x) = v.split_once('=').unwrap_or((&v, "")); if !k.starts_with("debug.") && !k.starts_with("log.") { eprintln!("--prop sets debug.* and log.*, and nothing else"); std::process::exit(2); } o.cfg.props.push((k.into(), x.into())); }
            "--serve" => o.serve = Some(v.parse().unwrap()),
            "--fds" => o.fds = Some(v),
            "--proxy" => o.proxy = Some(v),
            "--565" => { o.cfg.rgb565 = true; i -= 1; }
            "--gl" => if !tinydroid_core::gl::host::way(&v) { eprintln!("--gl gpu|cpu|auto"); std::process::exit(2); }
            "--stats" if cfg!(feature = "trace") => { o.stats = true; i -= 1; }
            "--trace" if cfg!(feature = "trace") => o.trace = traces(&v),
            "--raw" if cfg!(feature = "trace") => { raw = a[i - 1..].to_vec(); break; }
            "--help" | "-h" => { println!("tinydroid [options] [app.apk]\n{FIRST}{HELP}"); return; }
            s if s.starts_with("--") => { eprintln!("unknown option {s}\n{FIRST}{HELP}"); std::process::exit(2); }
            s => { o.apk = s.into(); i -= 1; }
        }
    }
    // the system image lies next to the program, or at the top of the source tree
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    let home = [exe.clone(), exe.join("../.."), ".".into()].into_iter().find(|d| d.join("image/system").exists()).unwrap_or(exe);
    let at = |p: &str| home.join(p).to_string_lossy().into_owned();
    if o.data.is_empty() { o.data = at("storage"); }
    #[cfg(windows)]
    {
        tinydroid_core::lang::speak(&language(&o));
        if let Some(d) = pick { std::process::exit(os::window::helper(&d, o.from, &o.apps)); }
        if let Some(d) = probe { std::process::exit(os::check::probe(&d)); }
        o.window = o.serve.is_none() && raw.is_empty() && !o.program && !a.iter().any(|x| x == "--script");
        if !o.window { os::console(); } else { o.cfg.net = !off; if o.adb.is_none() { o.adb = Some(5555); } }
    }
    if noadb { o.adb = None; }
    #[cfg(target_arch = "x86_64")]
    if jit { tinydroid_core::a64::jit::offer(os::translate); tinydroid_core::dj::offer(os::java_code); }
    let _ = jit;
    #[cfg(windows)]
    if o.window && o.sys.is_empty() && !home.join("image/system").exists() { let me = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or("tinydroid.exe".into()); os::window::say(&[&tr!("The folder \"image\" is missing. It belongs next to {0}.", me), &tr!("Extract the whole ZIP file to a folder first, then start {0} from there.", me)]); std::process::exit(1); }
    if o.sys.is_empty() { o.sys = at("image"); }
    #[cfg(unix)]
    os::one::at(&o.data);
    one::claim(&mut o, !raw.is_empty() || a.iter().any(|x| x == "--script"));
    let mended = if o.dex.is_empty() && !o.program { own::mend(&o.sys) } else { None };
    if let Some((_, Err(e))) = &mended {
        // in English where it goes to a terminal or a log
        let t = |tr: fn(&'static str) -> &'static str| [tr("The folder \"image\" is from another version of ProtOS and can't be adapted:").to_string(), e.clone(), tr("Extract the ZIP of this version into a new, empty folder, and move only the folder \"storage\" there.").to_string()];
        eprintln!("{}", t(|x| x).join("\n"));
        #[cfg(windows)]
        if o.window { os::window::say(&t(tinydroid_core::lang::find).each_ref().map(|x| x.as_str())); }
        std::process::exit(1);
    }
    if let Some((v, Ok(()))) = mended { let _ = own::WAS.set(v); }
    #[cfg(windows)]
    if let Some(f) = check { std::process::exit(os::check::run(&o.sys, &o.data, &f)); }
    if o.dex.is_empty() { let own = format!("{}/system/framework/tinydroid.dex", o.sys); o.dex = if std::path::Path::new(&own).exists() { own } else { at("target/tinydroid.dex") }; }
    #[cfg(windows)]
    let window = o.window;
    if let Err(e) = run(o, raw) {
        eprintln!("error: {e}");
        #[cfg(windows)]
        if window { os::window::say(&[tr!("ProtOS can't start."), &e]); }
        std::process::exit(1);
    }
}
/// The languages of the device, for what is said before there is one: those for this run, those that were chosen in its settings, or those of this computer. (Its folder may be another one
/// than the one beside the program: `window_first`.)
#[cfg(windows)]
fn language(o: &Opt) -> String {
    let var = |k| std::env::var(k).ok();
    let set = [var("TINYDROID_DATA"), Some(o.data.clone()), var("LOCALAPPDATA").map(|l| os::window::elsewhere(&l))].into_iter().flatten().find_map(|d| disk::text(format!("{d}/data/system/prefs")).ok()).unwrap_or_default();
    o.speaks.clone().or_else(|| set.lines().find_map(|l| l.strip_prefix("languages=")).map(String::from)).unwrap_or_else(os::languages)
}
/// Does this line stand in the settings of the device?
fn chosen(data: &str, line: &str) -> bool { disk::text(format!("{data}/data/system/prefs")).is_ok_and(|s| s.lines().any(|l| l == line)) }
/// TINYDROID_GC=<KiB>: collect after so much, and look at every reference. TINYDROID_SLICE=<units of work>: let a thread run only so far at a time.
/// TINYDROID_STEPS=<microseconds>: mark old objects in steps of that length all the time, and mark everything once more at each end to see that nothing was missed.
/// TINYDROID_HANDS=<n>: so many threads of this computer for native code at most, when it computes for long (as without it, but then there are up to four);
/// <n>!: whenever it computes at all, and never for longer; <n>+: from the first time on for good; 1: never.
fn stress(m: &mut Machine, data: &str) {
    use tinydroid_core::hands::{allow, When};
    // the others take processors that somebody else may want: not all of them. A clock that only goes while this process works would not know what to say
    let n = if skipped() != 0 || chosen(data, "cores=1") { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(4) };
    let (n, w) = match std::env::var("TINYDROID_HANDS") { Ok(v) => (v.trim_end_matches(['!', '+']).parse().unwrap_or(n), if v.ends_with('!') { When::Chance } else if v.ends_with('+') { When::Always } else { When::Needed }), Err(_) => (n, When::Needed) };
    allow(n, w);
    if n > 1 { cold::aside(); }
    if let Ok(k) = std::env::var("TINYDROID_GC") { m.vm.heap.check = true; m.vm.heap.young_limit = k.parse::<u32>().unwrap_or(256) << 10; }
    if let Ok(k) = std::env::var("TINYDROID_STEPS") { m.vm.heap.steps.prove = k.parse::<u64>().unwrap_or(100).max(1) * 1000; }
    if let Ok(k) = std::env::var("TINYDROID_SLICE") { m.vm.slice = k.parse().unwrap_or(0); }
    m.vm.steady = skipped() != 0;
}
fn run(mut o: Opt, raw: Vec<String>) -> Result<(), String> {
    if std::env::var("TINYDROID_CLOCK").map_or(false, |v| v == "work") { SKIPPED.store(1_000_000_000, std::sync::atomic::Ordering::Relaxed); }
    if let Ok(k) = std::env::var("TINYDROID_WROTE") { disk::resume(&k); }
    // (the settings lie in its folder)
    #[cfg(windows)]
    if o.window { window_first(&mut o)?; }
    #[cfg(unix)]
    if o.window {
        let (w, h, d) = os::window::open(&o.data, &o.id, &o.name, (420, 780))?;
        (o.cfg.w, o.cfg.h, o.cfg.dpi) = (w, h, d);
        o.cfg.props.push(("tinydroid.window".into(), "1".into()));
    }
    // (a program, or another app of the same device, comes later than that)
    if o.age == 0. && !o.program { old::adopt(&o.data); }
    // language, time zone and clock are those of this computer, unless somebody has chosen others for the device or just for this time
    o.cfg.here(os::languages(), os::zone(), os::hours(), &disk::text(format!("{}/data/system/prefs", o.data)).unwrap_or_default());
    if let Some(l) = &o.speaks { o.cfg.locale = l.clone(); }
    // the settings of the device can say so, too
    if chosen(&o.data, "safe=1") { disk::SAFE.store(true, std::sync::atomic::Ordering::Relaxed); }
    // (a program may start others)
    let _ = prog::WITH.set({
        let mut v: Vec<String> = [("--sys", &o.sys), ("--data", &o.data), ("--share", &o.share), ("--locale", o.speaks.as_ref().unwrap_or(&String::new()))].into_iter().filter(|x| !x.1.is_empty()).flat_map(|x| [x.0.to_string(), x.1.clone()]).collect();
        // (only a program for tests knows this option; one of a package ends when it reads it, and finds the file by itself)
        if cfg!(feature = "trace") { v.extend(["--dex".into(), o.dex.clone()]); }
        if let Some(p) = &o.proxy { v.extend(["--proxy".into(), p.clone()]); }
        if o.cfg.net { v.push("--net".into()); }
        v
    });
    if o.program {
        return prog::be(|lent| {
            let host = Box::new(H { data: o.data.clone(), shelf: None, t0: std::time::Instant::now(), seen: Default::default(), /* its output is that of the program */ quiet: 8, net: net::Net::new(o.cfg.net, o.proxy.clone()), sound: Default::default(), view: View::Nowhere, fonts: Default::default() });
            let mut fs = os::fs::HostFs::new(&o.sys, &o.data);
            if !o.share.is_empty() { let _ = fs.share(&o.share); }
            for x in lent.chunks(2) { fs.bind(&x[0], &x[1]); }
            let mut m = Machine::new(host, Box::new(fs), &boot(&o.sys, &o.dex)?, &o.cfg)?;
            stress(&mut m, &o.data);
            Ok(m)
        });
    }
    if let Some(v) = own::WAS.get() { eprintln!("the image was of version {v}, now it is of {}", env!("CARGO_PKG_VERSION")); }
    #[cfg(unix)]
    if !linked(&mut o) { return Ok(()); }
    link::begin(&o.data, o.age != 0. || o.link.is_some());
    let _ = std::fs::create_dir_all(format!("{}/data/cache", o.data));
    o.cfg.cache = "/data/cache".into();
    // what was set with setprop: after a change of apps all of it, after a new start what begins with "persist."
    let set = format!("{}{}", o.data, tinydroid_core::fw::os::KEPT);
    if let Ok(s) = disk::text(&set) {
        let l: Vec<&str> = s.split_terminator('\0').filter(|l| o.age != 0. || l.starts_with("persist.")).collect();
        if o.age == 0. { let _ = std::fs::write(&set, l.iter().map(|l| format!("{l}\0")).collect::<String>()); }
        for (k, v) in l.iter().filter_map(|l| l.split_once('=')) { o.cfg.props.push((k.into(), v.into())); }
    }
    web::home(&o.data, o.cfg.locale.split(',').next().unwrap_or(""), if o.cfg.net { o.proxy.as_deref() } else { Some("") });
    let t0 = std::time::Instant::now() - std::time::Duration::from_secs_f64(o.age);
    let sound = std::rc::Rc::new(std::cell::RefCell::new(Sound::default()));
    let page = match o.serve { Some(p) => Some(match o.fds.as_deref().and_then(serve::Serve::resume) { Some(w) => w, None => { println!("http://localhost:{p}/"); serve::Serve::new(p)? } }), None => None };
    let page = page.map(|mut w| { w.data = o.data.clone(); std::rc::Rc::new(std::cell::RefCell::new(w)) });
    let view = match &page { Some(w) => View::Page(w.clone(), (o.cfg.w, o.cfg.h)), None if o.window => View::Window, None => View::Nowhere };
    let host = Box::new(H { data: o.data.clone(), shelf: None, t0, seen: Default::default(), quiet: o.quiet, net: net::Net::new(o.cfg.net, o.proxy.clone()), sound: sound.clone(), view, fonts: Default::default() });
    let mut fs = os::fs::HostFs::new(&o.sys, &o.data);
    if !o.share.is_empty() { if let Err(e) = fs.share(&o.share) { eprintln!("--share: {e}"); } }
    let mut guest = String::new();
    // files that are there for this run only do not take the place of what is installed
    let mut lent = vec![];
    let mut lend = |fs: &mut os::fs::HostFs, a: &str, n: &str| -> String {
        let v = parts::lend(a, n);
        // an archive was unpacked by the first process, those that follow have the app
        if o.open.is_some() && parts::archive(a.as_ref()) { return String::new(); }
        for (g, h) in &v { if let (Some((d, _)), false) = (g.rsplit_once('/'), g.starts_with("/data/")) { let _ = std::fs::create_dir_all(format!("{}{d}", o.data)); } prog::lend(g, h); fs.bind(g, h); }
        lent.push(v[0].0.rsplit('/').next().unwrap_or("").to_string());
        v[0].0.clone()
    };
    if !o.apk.is_empty() { guest = lend(&mut fs, &o.apk, "base"); }
    for a in &o.apps { let p = std::path::Path::new(a); let mut n = p.file_stem().map_or("app".into(), |x| x.to_string_lossy().into_owned()); if n == "base" { n = p.parent().and_then(|x| x.file_name()).map_or(n, |x| x.to_string_lossy().into_owned()); } lend(&mut fs, a, &n); }
    if !lent.is_empty() { o.cfg.props.push(("tinydroid.lent".into(), lent.join("/"))); }
    if let Some(g) = &o.open { guest = g.clone(); }
    card::of(&o.data, guest.split(' ').next().unwrap_or(""));
    if !raw.is_empty() {
        // plain runtime: --raw LMain; file.dex
        let mut b = boot(&o.sys, &o.dex)?;
        for d in &raw[1..] { b.push((d.clone(), os::map(d)?)); }
        let mut m = Machine::new(host, Box::new(fs), &b, &o.cfg)?;
        if !o.nopack { cold::start(m.vm.heap.base); }
        m.vm.trace = o.trace;
        stress(&mut m, &o.data);
        println!("runtime up in {:?}, {} insns, {} classes, heap {} KiB", t0.elapsed(), m.vm.insns, m.vm.nloaded, m.vm.heap.used_bytes() >> 10);
        #[cfg(target_arch = "x86_64")]
        let kept = std::env::var_os("TINYDROID_KEPT").is_some();
        #[cfg(target_arch = "x86_64")]
        if kept { let _ = std::fs::create_dir_all(format!("{}/data/system", o.data)); tinydroid_core::dj::kept::alone(&mut m.vm); }
        let c = m.vm.boot(Box::leak(raw[0].clone().into_boxed_str()));
        let k = m.vm.method(c, "main", "()I");
        let t = std::time::Instant::now();
        let r = m.vm.run_method(k, &[]);
        println!("result {:?} in {:?}, {} insns, {} classes, heap {} KiB", r.map(|v| v as i32), t.elapsed(), m.vm.insns, m.vm.nloaded, m.vm.heap.used_bytes() >> 10);
        if std::env::var_os("TINYDROID_GC_COUNT").is_some() { print!("{}", m.vm.gc_report()); #[cfg(unix)] println!("gc memory: {} KiB at most", os::most()); }
        #[cfg(target_arch = "x86_64")]
        if kept { tinydroid_core::dj::kept::whole(&mut m.vm); }
        #[cfg(target_arch = "x86_64")]
        if kept || std::env::var_os("TINYDROID_DEX_COUNT").is_some() { println!("{}", tinydroid_core::dj::report(&m.vm)); }
        return Ok(());
    }
    os::page::space();
    let b = boot(&o.sys, &o.dex)?;
    let mut m = Machine::new(host, Box::new(fs), &b, &o.cfg)?;
    if !o.nopack { cold::start(m.vm.heap.base); }
    m.vm.trace = o.trace;
    stress(&mut m, &o.data);
    // adb: connections go through the change to another app
    let kept = o.afds.as_deref().and_then(|k| adb::Adb::resume(k, &mut m));
    let mut adb: Option<adb::Adb> = kept.or_else(|| { let p = o.adb?; match adb::Adb::new(p, &mut m) { Ok(a) => { if o.age == 0. { adb::Adb::hello(p); } Some(a) } Err(e) => { eprintln!("{e}"); None } } });
    m.open(&guest)?;
    let cmds: Vec<String> = o.script.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).flat_map(roam::parts).collect();
    let at = std::cell::Cell::new(0usize);
    if o.window { return window(o, m, guest, t0, sound, adb); }
    // names of the windows that were drawn, for "until"
    let drawn = std::cell::RefCell::new(String::new());
    // where one could tap, for "jelajah"
    let spots = std::cell::RefCell::new(String::new());
    let mut opened: Option<Vec<u32>> = None;
    // when the first of them was there, and the work until then
    let first = std::cell::Cell::new((0u64, 0u64));
    let mut run_for = |m: &mut Machine, ms: u64, until_idle: bool| {
        let end = m.vm.host.now() + ms * 1_000_000;
        loop {
            // (as in a window)
            let d = m.step(8_000_000);
            link::turn(m, &o.data);
            one::look(m);
            for e in m.events() {
                if let Event::Other(s) = &e { if s.starts_with("spots ") { *spots.borrow_mut() = s.clone(); continue; } }
                println!("{:7.3} {:?}", t0.elapsed().as_secs_f64(), e);
                if let Event::Drawn(n) = &e { drawn.borrow_mut().push_str(n); if first.get().1 == 0 { first.set((m.vm.host.now(), os::spent())); } }
                let to = match e { Event::Home => String::new(), Event::Open(x) => x, _ => continue };
                // one app at a time: the next one gets a process without any past
                let left = end.saturating_sub(m.vm.host.now()) / 1_000_000;
                let rest = std::iter::once(format!("wait {left}")).chain(cmds[at.get() + 1..].iter().cloned()).collect::<Vec<_>>().join("; ");
                become_(&to, &rest, t0.elapsed().as_secs_f64(), None, m, &mut adb, &mut None);
            }
            let d = adb.as_mut().map_or(d, |a| d.min(a.pump(m)));
            let now = m.vm.host.now();
            if now >= end || m.vm.exit_code.is_some() { break; }
            if d > 0 {
                if until_idle && d > 300_000_000 { break; }
                if skipped() != 0 { SKIPPED.fetch_add(d.min(end - now), std::sync::atomic::Ordering::Relaxed); continue; }
                match &adb { Some(a) => a.sleep(d.min(end - now)), None => os::sock::rest(d.min(1_000_000_000).min(end - now)) }
            }
        }
    };
    if let Some(w) = page {
        // interactive: the screen is a page on this computer
        let mut next = std::time::Instant::now();
        let mut talk = if o.console { console::Talk::new(&mut m, 0) } else { None };
        loop {
            let d = m.step(8_000_000);
            link::turn(&mut m, &o.data);
            one::look(&mut m);
            for e in m.events() {
                let to = match e { Event::Home => String::new(), Event::Open(x) => x, Event::Keyboard(b) => { w.borrow_mut().tell(&format!("keyboard {}", b as i32)); continue; } Event::Crash(s) => { eprintln!("crash: {s}"); fell(&mut m, Some((&guest, &s))); continue; } Event::Drawn(_) => { fell(&mut m, None); continue; } Event::Other(s) if s.starts_with("fps ") || s.starts_with("typing ") || s.starts_with("caret ") || s.starts_with("url http") || s.starts_with("language ") => { w.borrow_mut().tell(&s); continue; } Event::Other(s) if s.starts_with("reveal ") => { if let Some(p) = outside(&o.data, &o.share, &s[7..]) { println!("{p}"); } continue; } Event::Other(s) if s == "pick" => { let t = tr!("Put the .apk file into {0}/data/app", o.data); tinydroid_core::fw::sysui::toast(&mut m.vm, &t, 5000); continue; } _ => continue };
                become_(&to, "", t0.elapsed().as_secs_f64(), w.borrow().keep(), &mut m, &mut adb, &mut talk);
            }
            if m.vm.exit_code.is_some() { become_("", "", t0.elapsed().as_secs_f64(), w.borrow().keep(), &mut m, &mut adb, &mut talk); }
            w.borrow_mut().pump(&mut m);
            let to = w.borrow_mut().open.take();
            if let Some(a) = to { become_(&a, "", t0.elapsed().as_secs_f64(), w.borrow().keep(), &mut m, &mut adb, &mut talk); }
            { let mut s = sound.borrow_mut(); s.on = w.borrow().listening(); if s.pcm.len() >= 960 || !s.on { if s.on { w.borrow_mut().hear(&s.pcm); } s.pcm.clear(); } }
            let now = std::time::Instant::now();
            if now >= next { next = now + std::time::Duration::from_secs(1); let s = os::usage(); let web = tinydroid_core::fw::web::memory(&mut m.vm); w.borrow_mut().tell(&format!("mem {}{}", tr!("{0} MB RAM, {1} MB of it can't be released", (s.0 + 512) >> 10, (s.2 + 512) >> 10), if web == 0 { String::new() } else { format!("; {}", tr!("browser for web pages: {0} MB", (web + 512) >> 10)) })); }
            let d = adb.as_mut().map_or(d, |a| d.min(a.pump(&mut m)));
            let d = talk.as_mut().map_or(d, |t| d.min(t.pump(&mut m)));
            if d > 0 {
                #[allow(unused_mut)]
                let mut l = adb.as_ref().map_or(vec![], |a| a.socks());
                #[cfg(unix)]
                l.extend(talk.as_ref().and_then(|t| t.sock()));
                w.borrow().sleep(d.min(1_000_000_000), l);
            }
        }
    }
    let mem = |m: &mut Machine, tag: &str| { let s = os::usage(); println!("{:7.3} mem {tag}: rss {} KiB, pss {} KiB, private dirty {} KiB, file {} KiB, java heap {} KiB, {} classes, {} insns, {} threads, {} pictures of video, {} changes of the screen, {} video pictures, {} KiB of photos{}", t0.elapsed().as_secs_f64(), s.0, s.1, s.2, s.3, m.vm.heap.used_bytes() >> 10, m.vm.nloaded, m.vm.insns, m.vm.threads.iter().flatten().count(), tinydroid_core::h264::alive().0, m.vm.ext.fw.screen.seq, m.vm.ext.fw.pictures, tinydroid_core::gfx::paint::PIXELS.load(std::sync::atomic::Ordering::Relaxed) >> 10, tinydroid_core::machine::photos()); let web = tinydroid_core::fw::web::memory(&mut m.vm); if web != 0 { println!("{:7.3} mem {tag}: and {web} KiB private in the browser that shows web pages", t0.elapsed().as_secs_f64()); } };
    for (i, c) in cmds.iter().map(|s| s.as_str()).enumerate() {
        at.set(i);
        let w: Vec<&str> = c.split_whitespace().collect();
        let f = |i: usize| w.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.);
        // the hands of a script. They are a program's, not a person's: for an app under development, or it ends here
        macro_rules! hand { () => { match m.robot() { Ok(r) => r, Err(e) => { leave(&mut m); return Err(format!("{}: {e}", w[0])); } } } }
        match w[0] {
            "wait" => run_for(&mut m, f(1) as u64, false),
            // what is in this APK (java/tinydroid/Box.java)? As soon as it is written down, this is done
            "learn" => {
                let i = format!("{}/data/system/box/info", o.data);
                let _ = std::fs::remove_file(&i);
                // before the main thread listens, nobody hears it
                while m.vm.ext.fw.main_looper == 0 && t0.elapsed().as_secs() < 60 { run_for(&mut m, 20, false); }
                m.tell("Ltinydroid/Box;", "learn(Ljava/lang/String;)V", w.get(1).copied().unwrap_or(""));
                let e = std::time::Instant::now() + std::time::Duration::from_secs(120);
                while !std::path::Path::new(&i).exists() && std::time::Instant::now() < e { run_for(&mut m, 50, false); }
                run_for(&mut m, 100, false);
            }
            // the test app (tests/suite), for as long as it takes
            "suite" => { let e = std::time::Instant::now() + std::time::Duration::from_millis(f(1) as u64); while !SUITE.load(std::sync::atomic::Ordering::Relaxed) && std::time::Instant::now() < e { run_for(&mut m, 100, false); } run_for(&mut m, 300, false); }
            "idle" => run_for(&mut m, f(1).max(1000.) as u64, true),
            // until a window with this in its name has been drawn, or so many ms
            "until" => { let e = m.vm.host.now() + f(2).max(1000.) as u64 * 1_000_000; while m.vm.host.now() < e && !drawn.borrow().contains(w[1]) { run_for(&mut m, 50, false); } drawn.borrow_mut().clear(); }
            "tap" => { hand!().touch(0, f(1), f(2)); run_for(&mut m, 60, false); hand!().touch(1, f(1), f(2)); run_for(&mut m, 300, false); }
            "press" => { hand!().touch(0, f(1), f(2)); run_for(&mut m, f(3) as u64, false); }
            // how long until the picture of a finger that comes at any moment is there, whatever the device does just then: "jari <many> <x y> <x y> <from> <to>": a tap on the
            // first place gives it work, `from` to `to` ms later one comes to the second
            "jari" => {
                let (n, mut v) = (f(1).max(1.) as u64, vec![]);
                for k in 0..n {
                    let t0 = m.vm.host.now();
                    hand!().touch(0, f(2), f(3)); run_for(&mut m, 30, false); hand!().touch(1, f(2), f(3));
                    let at = t0 + ((f(6) + (f(7) - f(6)) * k as f32 / n as f32) * 1e6) as u64;
                    while m.vm.host.now() < at { let left = at - m.vm.host.now(); run_for(&mut m, left.div_ceil(1_000_000), false); }
                    let seq = m.vm.ext.fw.screen.seq;
                    hand!().touch(0, f(4), f(5));
                    while m.vm.ext.fw.screen.seq == seq && m.vm.host.now() < at + 1_000_000_000 { run_for(&mut m, 0, false); }
                    v.push((m.vm.host.now() - at) as f64 / 1e6);
                    hand!().touch(1, f(4), f(5));
                    while m.vm.host.now() < t0 + 2_300_000_000 { run_for(&mut m, 50, false); }
                }
                let all = v.iter().map(|t| format!("{t:.1}")).collect::<Vec<_>>().join(" ");
                v.sort_by(f64::total_cmp);
                println!("{:7.3} jari {n}: median {:.1} ms, worst {:.1} ms: {all}", t0.elapsed().as_secs_f64(), v[v.len() / 2], v[v.len() - 1]);
            }
            "release" => { hand!().touch(1, f(1), f(2)); run_for(&mut m, 50, false); }
            "swipe" => { let n = (f(5).max(50.) / 16.) as i32; hand!().touch(0, f(1), f(2)); for k in 1..=n { run_for(&mut m, 16, false); let t = k as f32 / n as f32; hand!().touch(2, f(1) + (f(3) - f(1)) * t, f(2) + (f(4) - f(2)) * t); } hand!().touch(1, f(3), f(4)); run_for(&mut m, 30, false); if opened.is_some() { run_for(&mut m, 600, false); if !opened.as_ref().is_some_and(|t| roam::other(&mut m, t, &mut run_for)) { opened = None; } } }
            // somebody who does not know the app: so many taps, swipes, words and keys at random, always the same ones for the same number. "jelajah <many> <number> <package>"
            "jelajah" => { hand!(); roam::roam(&mut m, &w[1..], &spots, &mut run_for); }
            // taps on something and presses back afterwards, if there was something that opened: "open <x> <y>" ... "back"
            // another app, as from the home screen; one that is in front already stays as it is
            "app" => { m.tell("Ltinydroid/Look;", "app(Ljava/lang/String;)V", w.get(1).copied().unwrap_or("")); run_for(&mut m, 100, false); }
            "open" => { hand!(); opened = roam::open(&mut m, f(1), f(2), &mut run_for); }
            "back" => if opened.take().is_some_and(|t| roam::other(&mut m, &t, &mut run_for)) { hand!().key(0, 4); hand!().key(1, 4); run_for(&mut m, 700, false); },
            // the main thread of the app waits for something that never comes, as when two threads wait for each other
            "diam" => m.hush(),
            "key" => { hand!().key(0, f(1) as i32); hand!().key(1, f(1) as i32); run_for(&mut m, 100, false); }
            "text" => { hand!().text(c[4..].trim()); run_for(&mut m, 100, false); }
            // what an input method is working on
            "compose" => { hand!().compose(c[7..].trim()); run_for(&mut m, 100, false); }
            "fps" => { m.fps(f(1) as u32); run_for(&mut m, 50, false); }
            "game" => { m.game(w.get(1).copied().unwrap_or("on")); run_for(&mut m, 50, false); }
            // held another way, for apps that do not mind
            "rotate" => { m.turn(w.get(1).copied().unwrap_or("")); run_for(&mut m, 100, false); }
            "hold" => { hand!().key(0, f(1) as i32); run_for(&mut m, f(2) as u64, false); hand!().key(1, f(1) as i32); run_for(&mut m, 30, false); }
            "views" => { hand!().tell("Ltinydroid/Look;", "views(Ljava/lang/String;)V", c[5..].trim()); run_for(&mut m, 100, false); }
            "trim" => m.vm.trim_memory(),
            // what a phone says when its memory gets short: 5, 10 and 15 are for the app in front
            "short" => { m.tell("Ltinydroid/Am;", "shortage(Ljava/lang/String;)V", w.get(1).copied().unwrap_or("15")); run_for(&mut m, 100, false); }
            "gc" => m.vm.gc(true),
            "hist" => println!("{}", m.vm.histogram(f(1).max(20.) as usize)),
            "dexes" => { let mut v: Vec<(u32, String)> = (1..m.vm.classes.len()).filter_map(|i| { let k = m.vm.cls(i); if k.loader() == 0 && k.dex() != u32::MAX && k.desc().first() == Some(&b'L') { Some((k.dex(), String::from_utf8_lossy(k.desc()).into_owned())) } else { None } }).collect(); v.sort(); for (d, n) in v { println!("dex {d} {n}"); } }
            "profile" => {
                // classes that were loaded and methods that ran, as a startup profile for d8
                let mut v = vec![];
                for i in 1..m.vm.classes.len() {
                    let k = m.vm.cls(i);
                    if k.loader() != 0 || k.desc().first() != Some(&b'L') || k.dex() == u32::MAX { continue; }
                    let d = String::from_utf8_lossy(k.desc()).into_owned();
                    for x in m.vm.in_order(i) { if m.vm.mth(x).flags & tinydroid_core::class::MF_CHECKED != 0 { v.push(format!("SL{};->{}{}", &d[1..d.len() - 1], String::from_utf8_lossy(m.vm.mname(x)), String::from_utf8_lossy(&m.vm.mdesc(x)))); } }
                    v.push(d);
                }
                v.sort(); v.dedup();
                println!("{:7.3} profile: {} classes and methods", t0.elapsed().as_secs_f64(), v.len());
                std::fs::write(w[1], v.join("\n") + "\n").map_err(|e| e.to_string())?;
            }
            // for tools/arrange.py: the strings and the code of the platform that somebody has read (TINYDROID_USED=1), with the checksum of the DEX file they are in
            #[cfg(feature = "trace")]
            "used" => {
                let mut l = tinydroid_core::dex::used::all();
                // (the interpreter goes from one method to the next without asking for that)
                for i in 1..m.vm.classes.len() { for x in m.vm.in_order(i) { let x = m.vm.mth(x); if x.flags & tinydroid_core::class::MF_CHECKED != 0 && x.code != 0 && x.dex != u16::MAX { l.push((x.dex as u32, true, x.code)); } } }
                (l.sort(), l.dedup());
                let v: Vec<String> = l.into_iter().filter(|x| m.vm.dexes[x.0 as usize].loader == 0).map(|(d, c, at)| format!("{} {:08x} {at:x}", if c { 'c' } else { 's' }, tinydroid_core::dex::rd32(m.vm.dexes[d as usize].data, 8))).collect();
                println!("{:7.3} used: {}", t0.elapsed().as_secs_f64(), v.len());
                std::fs::write(w[1], v.join("\n") + "\n").map_err(|e| e.to_string())?;
            }
            "cold" => match cold::stats() { Some((k, b, h, c)) => println!("{:7.3} pages open {} KiB, locked {} KiB, packed {} KiB into {} ({} held), zero {} KiB; {c:?}, {} ms, loop {} ms, all {} ms", t0.elapsed().as_secs_f64(), k[0] * 4, k[1] * 4, k[2] * 4, b >> 10, h >> 10, k[3] * 4, m.cooled() / 1_000_000, os::alone() / 1_000_000, os::spent() / 1_000_000), None => println!("no packing of cold memory") },
            #[cfg(feature = "trace")]
            "pemilik" => println!("{}", m.vm.keepers(if f(1) > 0. { f(1) as u64 } else { 1024 } << 10, if f(2) > 0. { f(2) as usize } else { 16 })),
            // what the stacks of native code keep: below the place where a thread stands is only what it once had there
            #[cfg(all(feature = "trace", target_os = "linux"))]
            "stacks" => {
                let maps: Vec<(usize, usize)> = std::fs::read_to_string("/proc/self/maps").unwrap_or_default().lines().filter_map(|l| { let (a, b) = l.split(' ').next()?.split_once('-')?; Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?)) }).collect();
                let mut sum = std::collections::BTreeMap::<&str, [usize; 7]>::new();
                let mut worst = vec![];
                for (n, sp, rests, gone) in tinydroid_core::a64::proc::stands(&mut m.vm) {
                    let sp = sp as usize & !4095;
                    let Some(&(a, e)) = maps.iter().find(|m| sp >= m.0 && sp < m.1) else { continue };
                    let e = e.min(sp + (1 << 20));
                    let (o, p) = ((cold::open_bytes(a, sp - a), cold::open_bytes(sp, e - sp)), (cold::packed_bytes(a, sp - a), cold::packed_bytes(sp, e - sp)));
                    let k = sum.entry(if gone { "over" } else if rests { "in Java" } else { "in native code" }).or_default();
                    for (x, v) in k.iter_mut().zip([1, o.0, p.0 .0, p.0 .1, o.1, p.1 .0, p.1 .1]) { *x += v; }
                    worst.push((o.0 + p.0 .1, n, o.0, p.0 .0));
                }
                for (k, v) in sum { println!("{:7.3} stacks of threads {k}: {}; below: open {} KiB, packed {} into {}; above: open {} KiB, packed {} into {}", t0.elapsed().as_secs_f64(), v[0], v[1] >> 10, v[2] >> 10, v[3] >> 10, v[4] >> 10, v[5] >> 10, v[6] >> 10); }
                worst.sort_by(|a, b| b.cmp(a));
                println!("  most below: {}", worst.iter().take(12).map(|w| format!("{} {}+{}", w.1, w.2 >> 10, w.3 >> 10)).collect::<Vec<_>>().join(", "));
            }
            #[cfg(feature = "trace")]
            "gl" => println!("{:7.3} gl: {}", t0.elapsed().as_secs_f64(), tinydroid_core::fw::gl::holds(&mut m.vm, &|a, n| { let p = cold::packed_bytes(a, n); [cold::open_bytes(a, n), p.0, p.1] })),
            #[cfg(feature = "trace")]
            "say" => println!("== {}", w[1..].join(" ")),
            #[cfg(feature = "trace")]
            "pacu" => cold::PACE.store(w.get(1).and_then(|n| n.parse().ok()).unwrap_or(0), std::sync::atomic::Ordering::Relaxed),
            #[cfg(feature = "trace")]
            "ongkos" => print!("{}", cold::price()),
            #[cfg(feature = "trace")]
            "jejak" => cold::trail(w.get(1).copied(), m.vm.host.now()),
            #[cfg(feature = "trace")]
            "salin" => cold::dump(w.get(1).unwrap_or(&"/tmp/salin")),
            // the tables about classes: how much there is of each, and how much of that is in memory
            #[cfg(feature = "trace")]
            "tabel" => {
                let mut l: Vec<(&str, [usize; 2])> = vec![];
                let open = cold::open_pages();
                let mut pages = std::collections::HashSet::new();
                for (n, a, b) in m.vm.places() {
                    if matches!(n, "stacks" | "threads" | "globals") { continue; }
                    let k = l.iter().position(|x| x.0 == n).unwrap_or_else(|| { l.push((n, [0; 2])); l.len() - 1 });
                    l[k].1[0] += b;
                    // what shares a page with others counts for the first of them
                    for p in a >> 12..=(a + b - 1) >> 12 { if (open.contains(&p) || cold::state(p << 12).map_or(true, |s| s.0 != 0)) && pages.insert(p) { l[k].1[1] += 4096; } }
                }
                let t = l.iter().fold([0; 2], |t, x| [t[0] + x.1[0], t[1] + x.1[1]]);
                println!("{:7.3} tabel{}: {:.1} MB, open {:.1} MB; {}\n  {}", t0.elapsed().as_secs_f64(), w.get(1).map_or(String::new(), |n| format!(" {n}")), t[0] as f64 / 1048576., t[1] as f64 / 1048576., l.iter().map(|(n, x)| format!("{n} {}/{}", x[1] >> 10, x[0] >> 10)).collect::<Vec<_>>().join(", "), m.vm.near.report());
            }
            #[cfg(all(feature = "trace", unix, target_pointer_width = "64"))]
            "lubang" => print!("{}{}", cold::holes(), tinydroid_core::a64::blok::report()),
            #[cfg(feature = "trace")]
            "isi" => {
                // what the memory is made of at this moment
                let k: Vec<u8> = m.vm.heap.regions.iter().map(|r| if r.pinned { 6 } else { r.kind }).collect();
                let (rss, files) = os::resident();
                println!("{:7.3} isi: rss {:.1}, files {:.1}\n{}", t0.elapsed().as_secs_f64(), rss as f64 / 1024.0, files as f64 / 1024.0, cold::exact(&k, &["none", "free", "young", "old", "large", "large", "pinned"]));
                println!("{}", tinydroid_core::machine::made_of(&mut m.vm, rss, files, 0));
            }
            // what takes memory besides the places whose pages are packed: tables with a name first, then whatever else is mapped
            #[cfg(all(feature = "trace", target_os = "linux"))]
            "rest" => {
                let there = |a: usize, n: usize| { let (lo, hi) = (a & !4095, a + n + 4095 & !4095); let mut v = vec![0u8; (hi - lo) / 4096]; if unsafe { libc::mincore(lo as *mut _, hi - lo, v.as_mut_ptr()) } == 0 { v.iter().filter(|x| **x & 1 != 0).count() * 4 } else { 0 } };
                let (known, not) = (m.vm.heap.beside(), cold::grounds());
                let l: Vec<String> = known.iter().map(|(n, a, k)| format!("{n} {}", there(*a, *k))).collect();
                println!("{:7.3} rest, KiB beside the Java heap: {}", t0.elapsed().as_secs_f64(), l.join(", "));
                let text = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
                let mut l: Vec<(usize, usize, usize, String)> = vec![];
                for s in text.lines() {
                    let w: Vec<&str> = s.split_whitespace().collect();
                    if let Some((a, b)) = w[0].split_once('-').and_then(|(a, b)| Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?))) { l.push((a, b, 0, format!("{} {}", w[1], w[5..].join(" ")))); }
                    else if w[0] == "Anonymous:" { l.last_mut().unwrap().2 = w[1].parse().unwrap_or(0); }
                }
                l.retain(|x| x.2 != 0 && !not.iter().any(|(a, n)| x.0 < a + n && *a < x.1));
                println!("{} KiB in {} places that are not packed", l.iter().map(|x| x.2).sum::<usize>(), l.len());
                // neighbours of the same size are of the same kind, stacks for instance
                let mut by = std::collections::BTreeMap::<(usize, String), (usize, usize, usize)>::new();
                for (a, b, k, n) in &l { let e = by.entry((b - a, n.clone())).or_insert((0, 0, *a)); e.0 += 1; e.1 += k; }
                let mut v: Vec<_> = by.into_iter().collect();
                v.sort_by_key(|x| std::cmp::Reverse(x.1 .1));
                for ((n, s), (k, kib, a)) in v.iter().take(40) { println!("  {kib:7} KiB in {k:4} x {:9} KiB from {a:x} {s}", n >> 10); }
            }
            "kept" => { let k = m.kept(); println!("{:7.3} memory given back {} times, {:.1} ms in all, at most {} KiB since the last time", t0.elapsed().as_secs_f64(), k.0, k.1 as f64 / 1e6, k.2); }
            "top" => {
                // which threads the time goes to
                let look = |m: &Machine| -> std::collections::HashMap<u32, (String, u64)> { m.vm.threads.iter().flatten().map(|t| (t.id, (t.name.clone(), t.ns))).collect() };
                let a = look(&m);
                run_for(&mut m, f(1) as u64, false);
                let mut v: Vec<(String, u64)> = look(&m).into_iter().map(|(i, (n, t))| (n, t - a.get(&i).map_or(0, |x| x.1.min(t)))).collect();
                v.sort_by_key(|x| std::cmp::Reverse(x.1));
                println!("{:7.3} top: {}", t0.elapsed().as_secs_f64(), v.iter().take(16).map(|(n, t)| format!("{n} {:.1}%", *t as f64 / f(1) as f64 / 1e4)).collect::<Vec<_>>().join(", "));
            }
            "rate" => {
                // how smooth: changes of the screen, video pictures, time between them, work done
                let (s, c0, k0, p0) = (std::time::Instant::now(), os::cpu(), m.kept(), m.vm.ext.fw.pictures);
                let mut at = vec![0f64];
                let mut long = 0f64;
                let mut seen = m.vm.ext.fw.screen.seq;
                while s.elapsed().as_millis() < f(1) as u128 { let a = s.elapsed().as_secs_f64(); run_for(&mut m, 1, false); let b = s.elapsed().as_secs_f64(); long = long.max(b - a); let n = m.vm.ext.fw.screen.seq; if n != seen { seen = n; at.push(b); } }
                let t = s.elapsed().as_secs_f64();
                let mut g: Vec<f64> = at.windows(2).map(|w| (w[1] - w[0]) * 1e3).collect();
                g.sort_by(|a, b| a.total_cmp(b));
                let q = |p: f64| g.get((g.len() as f64 * p) as usize).copied().unwrap_or(0.);
                let k = m.kept();
                println!("{:7.3} rate: {:.1} changes of the screen a second (time between: half under {:.0} ms, 95% under {:.0} ms, longest {:.0} ms), {:.1} video pictures a second, longest step {:.0} ms, cpu {:.0}%, memory at most {} KiB, given back {} times in {:.0} ms", t0.elapsed().as_secs_f64(), g.len() as f64 / t, q(0.5), q(0.95), g.last().unwrap_or(&0.), (m.vm.ext.fw.pictures - p0) as f64 / t, long * 1e3, (os::cpu() - c0) / t * 100., k.2, k.0 - k0.0, (k.1 - k0.1) as f64 / 1e6);
            }
            // jank on .. jank off [name]: the work that each picture took. A picture that needs more than a beat of 60 a second cannot be in time
            "jank" => match w.get(1) {
                Some(&"on") => m.vm.ext.fw.pulse.cost = Some(tinydroid_core::fw::pulse::Cost { last: os::spent(), ..Default::default() }),
                _ => if let Some(c) = m.vm.ext.fw.pulse.cost.take() {
                    let (mut a, n) = (c.each.iter().map(|x| x.0 as f64 / 1e3).collect::<Vec<_>>(), c.each.len().max(1) as f64);
                    // how even it looks: pulse.rs
                    let even = tinydroid_core::fw::pulse::even(&c.beats);
                    a.sort_by(|a, b| a.total_cmp(b));
                    println!("{:7.3} jank {}: {} pictures, ms of work for each: mean {:.2}, half {:.2}, 95% {:.2}, worst {:.2}; drawing {:.2}; late {}; together {:.0} ms; from a touch to the next picture: mean {:.1} ms, worst {:.1}; seen {:.1} a second, {:.0}% uneven, {:.1} ms off; for helpers {:.0} ms; overdue {}, over 50 ms {}, longest {:.1} ms", t0.elapsed().as_secs_f64(), w.get(2).unwrap_or(&"-"), c.each.len(), a.iter().sum::<f64>() / n, a.get(a.len() / 2).unwrap_or(&0.), a.get(a.len() * 95 / 100).unwrap_or(&0.), a.last().unwrap_or(&0.), c.each.iter().map(|x| x.1 as f64 / 1e3).sum::<f64>() / n, a.iter().filter(|x| **x > 1e3 / 60.).count(), a.iter().sum::<f64>(), c.lag.iter().sum::<u32>() as f64 / 1e3 / c.lag.len().max(1) as f64, *c.lag.iter().max().unwrap_or(&0) as f64 / 1e3, even.0, even.1, even.2, c.away as f64 / 1e6, c.late.len(), c.late.iter().filter(|t| t.0 > 50_000).count(), c.late.iter().max().map_or(0, |t| t.0) as f64 / 1e3);
                    if std::env::var("TINYDROID_JANK").is_ok() { println!("{}", c.each.iter().enumerate().map(|(i, x)| format!("{:.1}/{:.1}{}", x.0 as f64 / 1e3, x.1 as f64 / 1e3, c.late.iter().find(|t| t.1 == i as u32).map_or(String::new(), |t| format!("/{:.1}", t.0 as f64 / 1e3)))).collect::<Vec<_>>().join(" ")); }
                    let of = |f: fn(&(u32, u32)) -> u32| { let mut v: Vec<f64> = c.main.iter().map(|x| f(x) as f64 / 1e3).collect(); v.sort_by(|a, b| a.total_cmp(b)); format!("mean {:.2}, 95% {:.2}, 99% {:.2}, worst {:.2}", v.iter().sum::<f64>() / v.len().max(1) as f64, v.get(v.len() * 95 / 100).unwrap_or(&0.), v.get(v.len() * 99 / 100).unwrap_or(&0.), v.last().unwrap_or(&0.)) };
                    println!("{:7.3} main {}: ms of the main thread for each picture on its way to the screen: {}; painting: {}", t0.elapsed().as_secs_f64(), w.get(2).unwrap_or(&"-"), of(|x| x.0), of(|x| x.1));
                },
            },
            // until there is nothing to do, or so many ms: what the start took
            "start" => {
                run_for(&mut m, f(1).max(1000.) as u64, true);
                let (t, c, q) = (first.get().0, first.get().1, os::spent());
                let ms = |t: u64| t.saturating_sub(1_000_000_000) as f64 / 1e6;
                println!("{:7.3} start: first picture after {:.0} ms with {:.0} ms of work, quiet after {:.0} ms with {:.0} ms of work", t0.elapsed().as_secs_f64(), ms(t), c as f64 / 1e6, ms(m.vm.host.now()), q as f64 / 1e6);
            }
            "reclaim" => { let t = std::time::Instant::now(); let r = os::fs::reclaim(true, u64::MAX); println!("{:7.3} reclaimed {} KiB of zeros in {:?}", t0.elapsed().as_secs_f64(), r.1 >> 10, t.elapsed()); }
            "shot" => {
                let end = std::time::Instant::now() + std::time::Duration::from_secs(1);
                let px = loop { let p = m.grab(); if p.is_some() || std::time::Instant::now() > end { break p; } run_for(&mut m, 1, false); };
                let (sw, sh) = (m.size().0 as usize, m.size().1 as usize);
                let px = match px { Some(p) => p, None => { println!("nothing drawn yet"); continue; } };
                let d = tinydroid_core::gfx::image::encode_png(sw, sh, false, &|x, y| px[y * sw + x]);
                std::fs::write(w[1], d).map_err(|e| e.to_string())?;
                println!("{:7.3} saved {}", t0.elapsed().as_secs_f64(), w[1]);
            }
            "mem" => { mem(&mut m, c[3..].trim()); if std::env::var_os("TINYDROID_GC_COUNT").is_some() { print!("{}", m.vm.gc_report()); } }
            "io" => println!("{:7.3} {}{}", t0.elapsed().as_secs_f64(), wrote(), disk::report(f(1).max(12.) as usize)),
            // from now on what is heard goes to a file; "wav" alone ends that
            "wav" => {
                let mut s = sound.borrow_mut();
                if let Some(f) = w.get(1) { s.pcm.clear(); s.on = true; s.file = f.to_string(); } else {
                    s.on = false;
                    let d: Vec<u8> = s.pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
                    s.pcm = vec![];
                    let mut h = b"RIFF".to_vec();
                    h.extend((36 + d.len() as u32).to_le_bytes());
                    h.extend(b"WAVEfmt ");
                    for v in [16u32, 1 | 2 << 16, 48000, 192_000, 4 | 16 << 16] { h.extend(v.to_le_bytes()); }
                    h.extend(b"data");
                    h.extend((d.len() as u32).to_le_bytes());
                    h.extend(d);
                    let _ = std::fs::write(&s.file, h);
                }
            }
            "jit" => println!("{:7.3} {}{}\n{}", t0.elapsed().as_secs_f64(), tinydroid_core::a64::jit::report(), tinydroid_core::hands::report(&m.vm).map_or(String::new(), |s| format!("\n  {s}")), { #[cfg(target_arch = "x86_64")] println!("{}", tinydroid_core::dj::report(&m.vm)); tinydroid_core::a64::proc::tally(&mut m.vm) }),
            #[cfg(unix)]
            "maps" => os::maps(),
            #[cfg(windows)]
            "maps" => println!("{}", os::places()),
            #[cfg(feature = "lazy")]
            "lazy" => { let mut v = tinydroid_core::mem::list(); v.sort_by_key(|x| std::cmp::Reverse(x.2)); let m = std::fs::read_to_string("/proc/self/maps").unwrap_or_default(); println!("{:7.3} lazy: {} of {} KiB read", t0.elapsed().as_secs_f64(), tinydroid_core::mem::usage().1 >> 10, tinydroid_core::mem::usage().0 >> 10); for (b, n, f) in v.iter().take(24) { let nm = m.lines().find(|l| l.starts_with(&format!("{b:x}-"))).and_then(|l| l.rsplit('/').next()).unwrap_or("?"); println!("  {:>7} of {:>7} KiB {nm}", f >> 10, n >> 10); } }
            #[cfg(unix)]
            "smaps" => { let _ = std::fs::write(w[1], std::fs::read_to_string("/proc/self/smaps").unwrap_or_default()); }
            // from here on, as --trace
            #[cfg(feature = "trace")]
            "trace" => m.vm.trace = traces(w.get(1).unwrap_or(&"")),
            #[cfg(feature = "trace")]
            "native" => println!("{}", tinydroid_core::a64::hle::holders::report(&mut m.vm, c[6..].trim().parse().unwrap_or(40))),
            #[cfg(feature = "trace")]
            "pcs" => { tinydroid_core::a64::hle::holders::pcs(&mut m.vm, 0); run_for(&mut m, f(1) as u64, false); println!("{}", tinydroid_core::a64::hle::holders::pcs(&mut m.vm, 60)); }
            #[cfg(all(unix, feature = "trace", target_arch = "x86_64"))]
            "siapa" => { let on = w.get(1) == Some(&"on"); let l = if on { vec![] } else { let mut l: Vec<(String, usize, usize)> = m.vm.places().into_iter().map(|(n, a, b)| (n.into(), a, b)).collect(); l.extend(tinydroid_core::a64::hle::holders::places(&mut m.vm)); l }; prof::siapa(on, &std::env::var("TINYDROID_SIAPA").unwrap_or("/tmp/siapa.txt".into()), &|ip| tinydroid_core::dj::place(&m.vm, ip), &|| l.clone()) }
            #[cfg(all(feature = "trace", unix))]
            "cpu" => { prof::VM.store(&mut *m.vm, std::sync::atomic::Ordering::Relaxed); prof::cpu(w.get(1) == Some(&"on"), &std::env::var("TINYDROID_CPU").unwrap_or("/tmp/cpu.txt".into()), &|ip| { #[cfg(target_arch = "x86_64")] { tinydroid_core::dj::place(&m.vm, ip) } #[cfg(not(target_arch = "x86_64"))] { let _ = ip; None } }); if w.get(1) != Some(&"on") { prof::java(&|k| m.vm.mpretty(k), f(2).max(40.) as usize); } }
            #[cfg(unix)]
            "malloc" => {
                let show = |w: &str| { let i = unsafe { libc::mallinfo2() }; let st = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default(); let mut on = false; let mut r = 0u64; for l in st.lines() { if l.contains('-') && l.contains(" rw") { on = l.ends_with("[heap]"); } if on && l.starts_with("Rss:") { r += l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap(); } } println!("{:7.3} malloc {w}: heap rss {} KiB; brk {} KiB, used {} KiB, free {} KiB; mapped {} KiB in {}", t0.elapsed().as_secs_f64(), r, i.arena >> 10, i.uordblks >> 10, i.fordblks >> 10, i.hblkhd >> 10, i.hblks); };
                show("now"); if c.contains("trim") { unsafe { libc::malloc_trim(0); } show("trimmed"); }
            }
            #[cfg(all(feature = "trace", unix))]
            "heap" => { println!("{:7.3} live allocations {} KiB", t0.elapsed().as_secs_f64(), prof::LIVE.load(std::sync::atomic::Ordering::Relaxed) >> 10); if let Ok(p) = std::env::var("TINYDROID_HEAP") { prof::dump(&p); } }
            "poke" => {
                // poke a.b.Class field value: change a static field of an app, to switch its own logging on
                let vm = &mut m.vm;
                let d = format!("L{};", w[1].replace('.', "/"));
                let l = vm.ext.fw.app_loader;
                let k = (1..vm.classes.len()).filter(|i| vm.cls(*i).desc() == d.as_bytes()).last().or_else(|| vm.load_class(d.as_bytes(), l).ok());
                if let Some(k) = k { let _ = vm.init_class(k); }
                match k.and_then(|k| vm.find_field(k, w[2].as_bytes(), None)) { Some(x) => vm.static_set(x, f(3) as i64 as u64), None => println!("{} is not loaded", w[1]) }
            }
            "threads" => { println!("{}", m.vm.dump_threads()); println!("{}", tinydroid_core::a64::proc::stacks(&mut m.vm)); }
            x => return Err(format!("unknown command {x}")),
        }
        if let Some(c) = m.vm.exit_code { println!("exit {c}"); break; }
    }
    if o.stats { println!("{}", m.vm.stats()); }
    leave(&mut m);
    #[cfg(windows)]
    os::window::end(0);
    #[cfg(not(windows))]
    Ok(())
}

/// A game that a graphics card has drawn before gets as many pixels as one will see of it: all of the monitor's if it filled that last time, or those of a window that is bigger
/// than usual. How many, if that is so.
#[cfg(windows)]
fn sharp(o: &Opt, data: &str) -> Option<(i32, i32, i32)> {
    if std::env::args().any(|a| a == "--size") { return None; }
    let app = o.open.as_deref()?.split(' ').next()?;
    let what = disk::text(format!("{data}/data/system/apps/{}.txt", app.get(1..)?.replace('/', "-"))).ok()?;
    let set = disk::text(format!("{data}/data/system/prefs")).ok()?;
    let (pkg, has) = (what.lines().nth(1)?, |k: &str| set.lines().any(|l| l == k));
    card::of(data, app);
    let lies = set.lines().find_map(|l| l.strip_prefix(&format!("sharp.{pkg}=")))? == "2";
    if has("gl=cpu") || has("game=off") || !card::trusted() { return None; }
    let most = (if has(&format!("full.{pkg}=1")) { os::window::most() } else { os::window::shows(lies) })?;
    // the card could not keep up with so many (`Setelan.heavy`), maybe only while the computer lived on its battery
    let slow = |k: &str| set.lines().find_map(|l| l.strip_prefix(&format!("{k}.{pkg}="))?.parse::<i32>().ok());
    let slow = slow("heavy").into_iter().chain(os::battery().and_then(|_| slow("heavy-battery"))).min();
    match slow { Some(n) if most.0 >= n => os::window::less(n), _ => Some(most) }
}
/// Before anything is read: which folder, and which size?
#[cfg(windows)]
fn window_first(o: &mut Opt) -> Result<(), String> {
    use os::window as w;
    w::aware();
    w::inherit(o.from);
    // whoever hands its window over has chosen the folder already: an app must not look for itself in another one
    let same = if o.from != 0 { std::env::var("TINYDROID_DATA").ok().filter(|d| std::path::Path::new(d).is_dir()) } else { None };
    if let Some(d) = same { o.data = d; } else {
        // a folder that belongs to all users cannot be written to. One that somebody looks at just now (a scanner for viruses) can, a moment later
        let can = |d: &str| std::fs::create_dir_all(format!("{d}/data/cache")).is_ok() && std::fs::write(format!("{d}/data/cache/.w"), "").is_ok();
        if !(0..8).any(|k| { if k > 0 { std::thread::sleep(std::time::Duration::from_millis(60)); } can(&o.data) }) { if let Ok(l) = std::env::var("LOCALAPPDATA") { o.data = w::elsewhere(&l); } }
    }
    std::fs::create_dir_all(format!("{}/data/cache", o.data)).map_err(|e| format!("{}: {e}", o.data))?;
    let d = std::path::absolute(&o.data).map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    std::env::set_var("TINYDROID_DATA", &d);
    if o.link.is_some() { o.data = d.clone(); }
    if !linked(o) { std::process::exit(0); }
    os::log_to(&format!("{d}\\tinydroid.log"), o.open.as_deref().filter(|x| !x.is_empty()).unwrap_or("the home screen"));
    os::guard();
    if o.quiet == 4 { o.quiet = 5; }
    if o.cfg.net { o.cfg.net = disk::text(format!("{d}\\network")).map_or(true, |s| s.trim() != "0"); }
    if !std::env::args().any(|a| a == "--size") { let (x, y, z) = w::fit(); o.cfg.w = x; o.cfg.h = y; if !std::env::args().any(|a| a == "--dpi") { o.cfg.dpi = z; } }
    if let Some((x, y, z)) = sharp(o, &d) { o.cfg.w = x; o.cfg.h = y; o.cfg.dpi = z; }
    w::open(o.cfg.w, o.cfg.h, o.cfg.net);
    w::dots(o.cfg.dpi);
    Ok(())
}
/// Where the rest of it can be read. (Without the heap: `farewell`)
fn details() -> &'static str { tr!("The details are in the storage folder, in the file tinydroid.log.") }
/// An app has crashed (which, why; without a reason it did not answer any more and opens again): its process ends in a moment, so the next one, which is the home screen, tells the user.
fn fell(m: &mut Machine, what: Option<(&str, &str)>) {
    const SAY: &str = "TINYDROID_SAY";
    if let Some((app, why)) = what {
        let at = app.split(' ').next().unwrap_or("");
        // what it is called on the home screen, if that has ever looked into it
        let known = at.get(1..).and_then(|k| m.vm.ext.files.slurp(&format!("/data/system/apps/{}.txt", k.replace('/', "-")))).and_then(|t| String::from_utf8_lossy(&t).lines().nth(2).map(String::from)).filter(|n| !n.is_empty());
        let n = known.as_deref().unwrap_or_else(|| at.rsplit('/').next().unwrap_or("").trim_end_matches(".apk"));
        let n = if n.is_empty() { tr!("The home screen") } else { n };
        // (core/src/a64/proc.rs; everything else is an exception of Java, in English on every phone)
        let why = why.strip_prefix("it closed itself, code ").map_or(why.into(), |c| tr!("it closed itself (code {0})", c));
        let t = if why.is_empty() { tr!("{0} didn't respond and was opened again.", n) } else { tr!("{0} has stopped: {1}.", n, why.chars().take(140).collect::<String>().replace('\0', "")) };
        std::env::set_var(SAY, format!("{t} {}", details()));
    } else if let Ok(t) = std::env::var(SAY) { std::env::remove_var(SAY); tinydroid_core::fw::sysui::toast(&mut m.vm, &t, 9000); }
}
/// The app in a window of the desktop (unix/window.rs). When it is left, the window goes.
#[cfg(unix)]
fn window(o: Opt, mut m: Machine, guest: String, t0: std::time::Instant, sound: std::rc::Rc<std::cell::RefCell<Sound>>, mut adb: Option<adb::Adb>) -> Result<(), String> {
    use os::window::{self as w, Ask};
    use std::time::Instant;
    sound.borrow_mut().on = true;
    let mut close: Option<Instant> = None;
    let end = |m: &mut Machine| -> ! { leave(m); w::quit() };
    let go = |to: &str, m: &mut Machine, adb: &mut Option<adb::Adb>| -> ! { w::leave(); become_(to, "", t0.elapsed().as_secs_f64(), None, m, adb, &mut None) };
    let mut view = o.view.clone().filter(|_| o.age == 0.);
    let mut ears = os::sound::Ears::new(&o.name, &o.id);
    loop {
        let d = m.step(8_000_000);
        link::turn(&mut m, &o.data);
        for e in m.events() {
            match e {
                // it has nothing more to show, or somebody has gone back from its first page
                Event::Home => end(&mut m),
                Event::Open(x) => go(&x, &mut m, &mut adb),
                Event::Drawn(_) => { fell(&mut m, None); if let Some(f) = view.take() { m.tell("Ltinydroid/Box;", "see(Ljava/lang/String;)V", &f); } }
                Event::Crash(s) => { eprintln!("crash: {s}"); if o.age == 0. && t0.elapsed().as_secs() > 5 { fell(&mut m, Some((&guest, &s))); go(&guest, &mut m, &mut adb); } leave(&mut m); w::leave(); std::process::exit(10) }
                Event::Other(s) if s.starts_with("typing ") => w::typing(s.ends_with('1')),
                Event::Other(s) if s.starts_with("shape ") => w::shape(match &s[6..] { "1" => Some(false), "2" => Some(true), _ => None }),
                Event::Other(s) if s.starts_with("clip ") => w::copied(&s[5..]),
                Event::Other(s) if s.starts_with("url ") => os::tell::page(&s[4..]),
                Event::Other(s) if s.starts_with("note ") => os::tell::note(&s[5..], &o.name, &o.id),
                Event::Other(s) if s.starts_with("reveal ") => { os::tell::say("reveal", &s[7..]); }
                _ => {}
            }
        }
        for a in w::asks() {
            match a {
                Ask::Size(x, y, z) => m.resize(x, y, z),
                Ask::View(f) => m.tell("Ltinydroid/Box;", "see(Ljava/lang/String;)V", &f),
                Ask::Clip(t) => m.tell("Ltinydroid/Misc$Clip;", "outside(Ljava/lang/String;)V", &t),
                // the app gets the time to save, as if somebody had pressed Home
                Ask::Close => { if close.is_some() { end(&mut m); } close = Some(Instant::now()); m.key(0, 3, 0); m.key(1, 3, 0); }
            }
        }
        if close.is_some_and(|c| { let t = c.elapsed().as_millis(); t > 2500 || t > 250 && d > 80_000_000 }) || m.vm.exit_code.is_some() { end(&mut m); }
        if !w::pump(&mut m) { leave(&mut m); w::leave(); std::process::exit(1); }
        { let mut s = sound.borrow_mut(); if !s.pcm.is_empty() { ears.play(&s.pcm); s.pcm.clear(); } ears.look(); }
        let d = adb.as_mut().map_or(d, |a| d.min(a.pump(&mut m)));
        if d > 0 { w::sleep(d.min(if close.is_some() { 20_000_000 } else { 1_000_000_000 }), adb.as_ref().map_or(vec![], |a| a.socks())); }
    }
}
#[cfg(windows)]
fn window(o: Opt, mut m: Machine, guest: String, t0: std::time::Instant, sound: std::rc::Rc<std::cell::RefCell<Sound>>, mut adb: Option<adb::Adb>) -> Result<(), String> {
    use os::window::{self as w, Ask};
    sound.borrow_mut().on = true;
    let mut next = std::time::Instant::now();
    // the graphics card has drawn this game, 1 while the device stood, 2 while it lay; and for so many seconds it has had too few pixels for its window
    let (mut drawn, mut coarse) = (0u32, 0u32);
    // it has more pixels than usual, and for so many seconds, less those when it did, the card has not kept up
    let (mut behind, mut heavy) = (0u32, false);
    let mut close: Option<std::time::Instant> = None;
    // what became of the app before this one
    let mut died = o.died.as_ref().map(|c| tr!("The app stopped while opening (code {0}).", c)).or_else(|| Some(match (o.rose? == os::STUCK, o.open.is_some()) {
        (true, true) => tr!("The app got stuck and was opened again."), (true, false) => tr!("The app got stuck."),
        (false, true) => tr!("The app stopped because of an error and was opened again."), (false, false) => tr!("The app stopped because of an error."),
    }.to_string()));
    let mut talk = if o.console { console::Talk::new(&mut m, o.from) } else { None };
    // what this process was started with, without what was for it alone
    let same = || { let (mut v, mut a) = (vec![], std::env::args().skip(1)); while let Some(x) = a.next() { if ["--open", "--age", "--from", "--adb-fds", "--died", "--rose"].contains(&x.as_str()) { a.next(); } else if x == "--link" { break; } else { v.push(x); } } v };
    {
        let old = ["--age".to_string(), t0.elapsed().as_secs_f64().max(1.).to_string()];
        let app = [&["--open".to_string(), guest.clone()], &old[..], &same()].concat();
        w::remember((!guest.is_empty()).then_some(&app[..]), &[&old[..], &same()].concat());
    }
    let go = |to: &str, m: &mut Machine, adb: &mut Option<adb::Adb>| -> ! {
        let from = w::ms();
        tinydroid_core::hands::halt();
        let mut v = vec!["--open".to_string(), to.into(), "--age".into(), t0.elapsed().as_secs_f64().to_string()];
        v.extend(same());
        if let Some(a) = adb { a.finish(m); v.push("--adb-fds".into()); v.push(a.keep()); }
        leave(m);
        std::env::set_var("TINYDROID_LEFT", format!("{from} {}", w::ms()));
        w::next(&v)
    };
    let end = |m: &mut Machine| -> ! { leave(m); w::quit() };
    let break_it = o.cfg.props.iter().find(|p| p.0 == "debug.jatuh").and_then(|p| p.1.split_once(',')).and_then(|(k, s)| Some((k.to_string(), s.parse::<f64>().ok()?)));
    w::run(&mut || {
        if let Some((k, s)) = &break_it { if o.died.is_none() && o.rose.is_none() && w::shown() && t0.elapsed().as_secs_f64() - o.age > *s { if k == "diam" { m.hush(); } else { os::check::break_it(k); } } }
        let d = m.step(8_000_000);
        link::turn(&mut m, &o.data);
        one::look(&mut m);
        for e in m.events() {
            match e {
                Event::Home if close.is_some() => end(&mut m),
                Event::Home => go("", &mut m, &mut adb),
                Event::Open(x) => go(&x, &mut m, &mut adb),
                Event::Drawn(_) => { w::drawn(); fell(&mut m, None); if let Some(c) = died.take() { tinydroid_core::fw::sysui::toast(&mut m.vm, &format!("{c} {}", details()), 8000); } }
                Event::Crash(s) => { eprintln!("crash: {s}"); fell(&mut m, Some((&guest, &s))); }
                Event::Other(s) if s.starts_with("mute ") => os::MUTE.store(s.ends_with('1') as u32, std::sync::atomic::Ordering::Relaxed),
                Event::Other(s) if s == "pick" => w::pick(None),
                Event::Other(s) if s.starts_with("fps ") => w::fps(s[4..].parse().unwrap_or(0)),
                Event::Other(s) if s.starts_with("penuh ") => w::full(s.ends_with('1')),
                Event::Other(s) if s.starts_with("typing ") => w::typing(s.ends_with('1')),
                Event::Other(s) if s.starts_with("caret ") => { let v: Vec<i32> = s.split(' ').filter_map(|n| n.parse().ok()).collect(); if let [l, t, r, b] = v[..] { w::caret(l, t, r, b); } }
                Event::Other(s) if s.starts_with("chosen ") => w::chosen(match &s[7..] { "on" => 1, "off" => 2, _ => 0 }),
                Event::Other(s) if s.starts_with("reveal ") => if let Some(p) = outside(&o.data, &o.share, &s[7..]) { w::explore(&p) },
                Event::Other(s) if s.starts_with("url http") => { let u = &s[4..]; if w::yes(&format!("{}\n\n{}", tr!("An app wants to open this page in the browser:"), u.chars().take(300).collect::<String>())) { let _ = std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", u]).spawn(); } }
                Event::Other(s) if s.starts_with("language ") => w::bar_changed(),
                _ => {}
            }
        }
        for a in w::asks() {
            match a {
                Ask::Install(p) => go(&p, &mut m, &mut adb),
                Ask::Link(u) => link::arrived(&mut m, &o.data, &u),
                Ask::Say(t) => { tinydroid_core::fw::sysui::toast(&mut m.vm, &t, 5000); }
                Ask::Fps(n) => m.fps(n),
                Ask::Turn => m.turn(""),
                Ask::Meter => m.tell("Ltinydroid/Setelan;", "meter(Ljava/lang/String;)V", ""),
                Ask::Full(on) => {
                    let (x, y) = m.size();
                    let card = on && w::playing() && w::grows(x, y) && tinydroid_core::gl::host::who().is_some();
                    m.tell("Ltinydroid/Setelan;", "full(Ljava/lang/String;)V", if card { "1 gpu" } else if on { "1" } else { "0" });
                    if card && w::most().map_or(false, |s| s.0 > o.cfg.w) { tinydroid_core::fw::sysui::toast(&mut m.vm, tr!("The next time you open this game, its picture will be as sharp as the monitor. F11 brings the window back."), 6000); }
                }
                Ask::Game(how) => m.game(how),
                Ask::Net => { let on = !o.cfg.net; let _ = std::fs::write(format!("{}\\network", std::env::var("TINYDROID_DATA").unwrap_or_default()), if on { "1" } else { "0" }); go(&guest, &mut m, &mut adb) }
                // an app in front gets the time to save, as if somebody had pressed Home
                Ask::Close => { if guest.is_empty() || close.is_some() { end(&mut m); } close = Some(std::time::Instant::now()); m.key(0, 3, 0); m.key(1, 3, 0); }
            }
        }
        // the app does not answer any more, and its user does not want to wait for it
        if os::MUTE.load(std::sync::atomic::Ordering::Relaxed) == 2 { fell(&mut m, Some((&guest, ""))); go(&guest, &mut m, &mut adb); }
        // the home screen and its settings stay in this process, so nobody says that they have saved; but then nothing is left to do for a while
        if close.is_some_and(|c| { let t = c.elapsed().as_millis(); t > 2500 || t > 250 && d > 80_000_000 }) { end(&mut m); }
        if m.vm.exit_code.is_some() { if close.is_some() { end(&mut m); } go("", &mut m, &mut adb); }
        w::pump(&mut m);
        { let mut s = sound.borrow_mut(); if !s.pcm.is_empty() { os::sound::play(&s.pcm); s.pcm.clear(); } }
        let now = std::time::Instant::now();
        if now >= next && w::shown() && w::playing() && tinydroid_core::gl::host::who().is_some() {
            let (x, y) = m.size();
            coarse = if w::coarse() { coarse + 1 } else { 0 };
            let n = drawn.max(if x > y { 2 } else { 1 });
            if n > drawn || coarse == 8 { drawn = n; m.tell("Ltinydroid/Setelan;", "card(Ljava/lang/String;)V", &format!("{n}{}", if coarse == 8 { " coarse" } else { "" })); }
            let (seen, late) = tinydroid_core::gl::host::behind();
            // (with 56 pictures a second it is smooth enough, and without any there is nothing to say)
            behind = if late * 2 > seen && seen < 56 { behind + 1 } else { behind.saturating_sub((seen > 0) as u32) };
            if behind == 30 && !heavy && x.min(y) > w::fit().0 { heavy = true; m.tell("Ltinydroid/Setelan;", "heavy(Ljava/lang/String;)V", &format!("{}{}", x.min(y), if os::battery().is_some() { " battery" } else { "" })); }
        }
        if now >= next { next = now + std::time::Duration::from_secs(1); let s = os::usage(); let web = tinydroid_core::fw::web::memory(&mut m.vm); w::title(&format!("Tinydroid{}, {} MB RAM{}", if w::playing() { format!(", {}", tr!("game mode")) } else { String::new() }, (s.2 + 512) >> 10, if web == 0 { String::new() } else { format!(" + web {} MB", (web + 512) >> 10) })); }
        // messages wake this loop up, sockets do not: look often while somebody is connected
        let d = adb.as_mut().map_or(d, |a| { let t = a.pump(&mut m); if a.busy() { d.min(t).min(15_000_000) } else { d } });
        let d = talk.as_mut().map_or(d, |t| d.min(t.pump(&mut m)));
        d.min(if close.is_some() { 20_000_000 } else { 1_000_000_000 })
    })
}
