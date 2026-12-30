//! tinydroid.exe --check: does Windows on this computer do what the program expects of it? What is tried out are the real
//! things in processes of their own: calls that behave differently from one Windows to the next, the test app of the
//! runtime, and changes from one app to another in the real window. All of it uses a storage folder of its own beside
//! the real one, which is deleted at the end. What comes out is a text that says nothing about whom the computer
//! belongs to, so that it can be sent to whoever looks for a mistake.
use super::api::*;
use super::{fs, mem, page, sock, window};
use tinydroid_core::vfs::{Fs, O_CREAT, O_EXCL};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawSocket};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[repr(C)] #[derive(Default)] struct Ram { size: u32, load: u32, v: [u64; 7] }
type Each = unsafe extern "system" fn(H, isize) -> i32;
#[link(name = "user32")]
extern "system" {
    fn GetSystemMetrics(i: i32) -> i32;
    fn EnumWindows(f: Each, p: isize) -> i32;
    fn GetClassNameW(w: H, s: *mut u16, n: i32) -> i32;
    fn GetWindowTextW(w: H, s: *mut u16, n: i32) -> i32;
    fn GetWindowThreadProcessId(w: H, p: *mut u32) -> u32;
    fn IsWindowVisible(w: H) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(m: *mut Ram) -> i32;
    fn GetVolumePathNameW(p: *const u16, o: *mut u16, n: u32) -> i32;
    fn GetVolumeInformationW(r: *const u16, name: *mut u16, n: u32, serial: *mut u32, most: *mut u32, flags: *mut u32, fs: *mut u16, k: u32) -> i32;
    fn GetDriveTypeW(r: *const u16) -> u32;
    fn CreateJobObjectW(sa: usize, n: usize) -> H;
    fn AssignProcessToJobObject(j: H, p: H) -> i32;
    fn TerminateJobObject(j: H, code: u32) -> i32;
    fn SetInformationJobObject(j: H, class: i32, b: *const u64, n: u32) -> i32;
    fn SetErrorMode(m: u32) -> u32;
    fn DeviceIoControl(h: H, code: u32, i: usize, n: u32, o: *mut u64, m: u32, got: *mut u32, ov: usize) -> i32;
    fn OpenThread(a: u32, inherit: i32, id: u32) -> H;
    fn GetThreadPriority(t: H) -> i32;
}
/// Bytes that were written to the disk with this folder since Windows started, by all programs together
fn written(dir: &str) -> Option<u64> {
    let mut b = [0u16; 300];
    if unsafe { GetVolumePathNameW(wide(dir).as_ptr(), b.as_mut_ptr(), 300) } == 0 { return None; }
    let v = text(&b);
    let h = unsafe { CreateFileW(wide(&format!("\\\\.\\{}", v.trim_end_matches('\\'))).as_ptr(), 0, 3, 0, 3, 0, 0) };
    if h == BAD { return None; }
    let (mut o, mut n) = ([0u64; 16], 0);
    let ok = unsafe { DeviceIoControl(h, 0x7_0020, 0, 0, o.as_mut_ptr(), 128, &mut n, 0) } != 0;
    unsafe { CloseHandle(h); }
    if ok { Some(o[1]) } else { None }
}
fn text(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }
fn me() -> std::path::PathBuf { std::env::current_exe().unwrap_or_default() }

// ---- what comes out ----
struct Report { l: Vec<String>, good: u32, bad: u32, hide: Vec<String> }
impl Report {
    fn new(own: &[&str]) -> Report {
        // names and places of whoever sits here
        let mut hide: Vec<String> = own.iter().map(|x| x.to_string()).collect();
        for k in ["USERPROFILE", "USERNAME", "COMPUTERNAME", "USERDOMAIN", "LOCALAPPDATA", "TEMP", "TMP", "OneDrive"] { if let Ok(v) = std::env::var(k) { hide.push(v); } }
        let more: Vec<String> = hide.iter().map(|x| x.replace('\\', "/")).collect();
        hide.extend(more);
        hide.retain(|x| x.chars().count() > 2);
        hide.sort_by_key(|x| std::cmp::Reverse(x.len()));
        hide.dedup();
        Report { l: vec![], good: 0, bad: 0, hide }
    }
    /// Without anything that leads to a person: names are left out, and whatever looks like a path.
    fn clean(&self, s: &str) -> String {
        let mut s: String = s.chars().map(|c| if c < ' ' { ' ' } else { c }).collect();
        for h in &self.hide {
            let h = h.to_lowercase();
            loop { let low = s.to_lowercase(); if low.len() != s.len() { break; } match low.find(&h) { Some(i) if s.is_char_boundary(i) && s.is_char_boundary(i + h.len()) => s.replace_range(i..i + h.len(), "~"), _ => break } }
        }
        let c: Vec<char> = s.chars().collect();
        let (mut o, mut i) = (String::new(), 0);
        while i < c.len() {
            if c[i].is_ascii_alphabetic() && c.get(i + 1) == Some(&':') && matches!(c.get(i + 2), Some('\\' | '/')) && (i == 0 || !c[i - 1].is_alphanumeric()) { while i < c.len() && !matches!(c[i], ' ' | '"' | '\'' | ')' | ',') { i += 1; } o.push('~'); continue; }
            o.push(c[i]);
            i += 1;
        }
        o.chars().take(400).collect()
    }
    fn head(&mut self, s: &str) { self.l.push(String::new()); self.l.push(s.into()); }
    fn note(&mut self, s: &str) { let s = self.clean(s); self.l.push(format!("         {s}")); }
    fn is(&mut self, ok: bool, s: &str) -> bool { let s = self.clean(s); self.l.push(format!("{} {s}", if ok { "[ok]    " } else { "[FAILED]" })); if ok { self.good += 1 } else { self.bad += 1 } ok }
}

// ---- the little window that says how far it is ----
static mut FACE: H = 0;
static mut SAYS: String = String::new();
static mut STOP: bool = false;
#[allow(static_mut_refs)]
unsafe extern "system" fn face(w: H, m: u32, a: usize, b: isize) -> isize {
    match m {
        0x0f => {
            let mut p: Paint = std::mem::zeroed();
            let dc = BeginPaint(w, &mut p);
            let mut r = Rect::default();
            GetClientRect(w, &mut r);
            let k = GetDeviceCaps(dc, 88).max(96);
            let (back, font) = (CreateSolidBrush(0x1c0f0a), CreateFontW(-15 * k / 96, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr()));
            FillRect(dc, &r, back);
            let old = SelectObject(dc, font);
            SetBkMode(dc, 1);
            SetTextColor(dc, 0xffe7db);
            r = Rect { l: r.l + 18 * k / 96, t: r.t + 14 * k / 96, r: r.r - 18 * k / 96, b: r.b };
            DrawTextW(dc, wide(&SAYS).as_ptr(), -1, &mut r, 0x810);
            SelectObject(dc, old);
            DeleteObject(font);
            DeleteObject(back);
            EndPaint(w, &p);
            0
        }
        0x14 => 1,
        0x10 => { STOP = true; 0 }
        _ => DefWindowProcW(w, m, a, b),
    }
}
fn face_up() {
    window::aware();
    unsafe {
        let (inst, name) = (GetModuleHandleW(std::ptr::null()), wide("TinydroidPeriksa"));
        let icon = LoadIconW(inst, 1);
        RegisterClassExW(&WndClass { size: std::mem::size_of::<WndClass>() as u32, style: 3, f: face, cx: 0, wx: 0, inst, icon, cursor: LoadCursorW(0, 32512), back: 0, menu: 0, name: name.as_ptr(), small: icon });
        let d = GetDC(0);
        let k = GetDeviceCaps(d, 88).max(96);
        ReleaseDC(0, d);
        let mut a = Rect::default();
        SystemParametersInfoW(0x30, 0, &mut a, 0);
        FACE = CreateWindowExW(8, name.as_ptr(), wide("Tinydroid self-check").as_ptr(), 0x00ca_0000, a.l + 24 * k / 96, a.t + 24 * k / 96, 470 * k / 96, 330 * k / 96, 0, 0, inst, 0);
        ShowWindow(FACE, 5);
        SetForegroundWindow(FACE);
    }
}
/// Look at messages for so long. False if somebody closed the window: then it all ends.
fn rest(ms: u64) -> bool {
    let e = Instant::now() + Duration::from_millis(ms);
    unsafe {
        loop {
            let mut m = Msg::default();
            while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 { TranslateMessage(&m); DispatchMessageW(&m); }
            let now = Instant::now();
            if now >= e || STOP { return !STOP; }
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), (e - now).as_millis() as u32 + 1, 0x4ff, 4);
        }
    }
}
#[allow(static_mut_refs)]
fn step(r: &Report, s: &str) {
    unsafe {
        SAYS = format!("Tinydroid is checking this computer. That usually takes two minutes.\n\nOther windows will appear and go by themselves: leave them alone.\nYour apps and their data are not touched.\n\n{s}\n\nSo far: {} passed, {} failed\n\nClose this window to stop.", r.good, r.bad);
        InvalidateRect(FACE, std::ptr::null(), 0);
    }
    println!("{s}");
    rest(1);
}

// ---- processes of our own ----
/// Everything that is started belongs to one job, and ends with it.
struct All { job: H, dir: String, sys: String }
impl All {
    fn start(&self, args: &[&str], out: &str) -> std::io::Result<Child> { self.start_with(args, out, &[]) }
    fn start_with(&self, args: &[&str], out: &str, env: &[(&str, &str)]) -> std::io::Result<Child> {
        let f = std::fs::File::create(out)?;
        let c = Command::new(me()).args(args).env_remove("TINYDROID_PID").envs(env.iter().copied()).stdin(Stdio::null()).stdout(f.try_clone()?).stderr(f).spawn()?;
        super::one::give(c.as_raw_handle() as H);
        unsafe { AssignProcessToJobObject(self.job, c.as_raw_handle() as H); }
        Ok(c)
    }
    fn end(&self) { unsafe { TerminateJobObject(self.job, 9); } }
}
/// Wait until it ends: its exit code, None if that took too long. `look` is asked ten times a second; true: enough.
fn wait(c: &mut Child, secs: u64, mut look: impl FnMut(&Child) -> bool) -> Option<i32> {
    let e = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Ok(Some(s)) = c.try_wait() { return Some(s.code().unwrap_or(-1)); }
        if look(c) || Instant::now() > e || !rest(100) { let _ = c.kill(); let _ = c.wait(); return None; }
    }
}
/// Private working set in KiB, as the Task Manager shows it. None where Windows does not tell.
fn private(h: H) -> Option<u64> { let mut c = Counters { cb: 96, ..Default::default() }; if unsafe { K32GetProcessMemoryInfo(h, &mut c, 96) } != 0 && c.pws > 0 { Some(c.pws as u64 >> 10) } else { None } }
fn mb(k: u64) -> String { format!("{:.1} MB", k as f64 / 1024.) }
fn read(p: &str) -> String { crate::disk::read(p).map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned()) }

// ---- the computer ----
pub fn registry(key: &str, name: &str) -> Option<String> {
    let f = far("advapi32.dll", c"RegGetValueW");
    if f == 0 { return None; }
    let f: unsafe extern "system" fn(isize, *const u16, *const u16, u32, *mut u32, *mut u16, *mut u32) -> i32 = unsafe { std::mem::transmute(f) };
    let (mut b, mut n, mut ty) = ([0u16; 256], 512u32, 0u32);
    if unsafe { f(0x8000_0002u32 as i32 as isize, wide(key).as_ptr(), wide(name).as_ptr(), 0xffff, &mut ty, b.as_mut_ptr(), &mut n) } != 0 { return None; }
    Some(if ty == 4 { (b[0] as u32 | (b[1] as u32) << 16).to_string() } else { text(&b) })
}
fn computer(r: &mut Report, data: &str) {
    r.head("Computer");
    let nt = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let mut v = [0u32; 72];
    v[0] = 284;
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"RtlGetVersion".as_ptr() as *const u8);
        if f != 0 { let f: unsafe extern "system" fn(*mut u32) -> i32 = std::mem::transmute(f); f(v.as_mut_ptr()); }
        let wine = GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"wine_get_version".as_ptr() as *const u8);
        let wine = if wine == 0 { String::new() } else { let f: unsafe extern "C" fn() -> *const i8 = std::mem::transmute(wine); format!(", this is Wine {}", std::ffi::CStr::from_ptr(f() as *const _).to_string_lossy()) };
        r.note(&format!("Windows {}{}, {}.{}.{}.{}{wine}", if v[3] >= 22000 { 11 } else { v[1] }, registry(nt, "DisplayVersion").map_or(String::new(), |x| format!(" {x}")), v[1], v[2], v[3], registry(nt, "UBR").unwrap_or_default()));
        r.note(&format!("{}, {} cores", registry("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString").unwrap_or("processor".into()).trim(), std::thread::available_parallelism().map_or(0, |n| n.get())));
        let mut m = Ram { size: 64, ..Default::default() };
        GlobalMemoryStatusEx(&mut m);
        r.note(&format!("RAM {} MB, free {} MB; {} MB more can be reserved", m.v[0] >> 20, m.v[1] >> 20, m.v[3] >> 20));
        let (mut root, mut kind, mut flags) = ([0u16; 300], [0u16; 64], 0);
        let p = std::path::absolute(data).unwrap_or_default().to_string_lossy().into_owned();
        GetVolumePathNameW(wide(&p).as_ptr(), root.as_mut_ptr(), 300);
        GetVolumeInformationW(root.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut flags, kind.as_mut_ptr(), 64);
        let (mut free, mut total) = (0u64, 0u64);
        GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, std::ptr::null_mut());
        let cloud = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(|k| std::env::var(k).ok()).any(|o| !o.is_empty() && p.to_lowercase().starts_with(&o.to_lowercase()));
        r.note(&format!("Disk {} {}, free {} MB of {} MB; deletes as POSIX does: {}; inside of OneDrive: {}; length of the folder's name {}", match GetDriveTypeW(root.as_ptr()) { 2 => "removable", 3 => "fixed", 4 => "network", _ => "other" }, text(&kind), free >> 20, total >> 20, if flags & 0x400 != 0 { "yes" } else { "no" }, if cloud { "yes" } else { "no" }, p.chars().count()));
        let d = GetDC(0);
        let dpi = GetDeviceCaps(d, 88);
        ReleaseDC(0, d);
        let mut a = Rect::default();
        SystemParametersInfoW(0x30, 0, &mut a, 0);
        let f = window::fit();
        r.note(&format!("Screen {}x{}, work area {}x{}, {dpi} dpi, monitors: {}{}; Android's screen {}x{}", GetSystemMetrics(0), GetSystemMetrics(1), a.r - a.l, a.b - a.t, GetSystemMetrics(80), if GetSystemMetrics(0x1000) != 0 { ", remote desktop" } else { "" }, f.0, f.1));
        r.note(&format!("Counter of private RAM (96 bytes): {}", if private(GetCurrentProcess()).is_some() { "there" } else { "missing" }));
    }
    let _ = std::fs::create_dir_all(data);
    let w = format!("{data}\\.coba");
    r.is(std::fs::write(&w, "x").is_ok() && std::fs::remove_file(&w).is_ok(), "the storage folder can be written to");
}

// ---- what somebody has to answer on the network of the test app ----
const CA: &str = include_str!("../../win/check-ca.pem");
fn serve() -> std::io::Result<u16> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let port = l.local_addr()?.port();
    let u = UdpSocket::bind(("127.0.0.1", port))?;
    std::thread::spawn(move || { let mut b = [0u8; 2000]; loop { if let Ok((n, a)) = u.recv_from(&mut b) { let _ = u.send_to(&[b"pong ", &b[..n]].concat(), a); } } });
    std::thread::spawn(move || for s in l.incoming().flatten() { std::thread::spawn(move || { let _ = talk(s); }); });
    Ok(port)
}
fn talk(mut s: TcpStream) -> std::io::Result<()> {
    let mut b: Vec<u8> = vec![];
    let mut k = vec![0u8; 65536];
    loop {
        let e = loop { if let Some(e) = b.windows(4).position(|w| w == b"\r\n\r\n") { break e + 4; } let n = s.read(&mut k)?; if n == 0 { return Ok(()); } b.extend_from_slice(&k[..n]); };
        let h = String::from_utf8_lossy(&b[..e]).into_owned();
        b.drain(..e);
        let n: usize = h.lines().filter_map(|l| l.split_once(':')).find(|x| x.0.eq_ignore_ascii_case("content-length")).and_then(|x| x.1.trim().parse().ok()).unwrap_or(0);
        while b.len() < n { let k2 = s.read(&mut k)?; if k2 == 0 { return Ok(()); } b.extend_from_slice(&k[..k2]); }
        let body: Vec<u8> = b.drain(..n).collect();
        let path = h.split(' ').nth(1).unwrap_or("");
        // as when somebody pulls the plug: nothing is waited for (SO_LINGER, on, 0 seconds)
        if path == "/putus" { let now = 1i32; unsafe { setsockopt(s.as_raw_socket() as usize, 0xffff, 0x80, &now, 4); } return Ok(()); }
        let a: Vec<u8> = if h.starts_with("POST") { body } else { match path { "/hello" => b"halo dari server".to_vec(), "/ca.pem" => CA.into(), "/tidak-ada" | "/akhir" => vec![], _ => vec![0; 2 << 20] } };
        s.write_all(format!("HTTP/1.1 {}\r\nContent-Length: {}\r\n\r\n", if path == "/tidak-ada" { "404 Not Found" } else { "200 OK" }, a.len()).as_bytes())?;
        s.write_all(&a)?;
        if h.contains(" HTTP/1.0") { return Ok(()); }
    }
}

// ---- the runtime ----
/// Run the test app without a window. What failed comes back.
fn suite(r: &mut Report, a: &All, port: u16, name: &str, more: &[&str]) -> Option<Vec<String>> {
    let (apk, log, data) = (format!("{}\\system\\etc\\check\\suite.apk", a.sys), format!("{}\\uji.txt", a.dir), format!("{}\\uji", a.dir));
    let _ = std::fs::remove_dir_all(&data);
    let sig = read(&format!("{}\\system\\etc\\check\\suite.sig", a.sys));
    let (p, s) = (format!("debug.port={port}"), format!("debug.sig={}", sig.trim()));
    let t = Instant::now();
    let mut args = vec!["--sys", &a.sys, "--data", &data, "--net", "--locale", "en-US", "--sim", "id", "--log", "4", "--prop", &p, "--prop", &s, "--prop", "debug.fonts=windows"];
    args.extend(more);
    // (it ends as soon as the last test does; a slow computer needs three minutes for it, and an app that hangs is the only one that takes all of this)
    args.extend([apk.as_str(), "--script", "suite 400000; cold; jit; mem"]);
    let mut c = match a.start(&args, &log) { Ok(c) => c, Err(e) => { r.is(false, &format!("{name}: cannot be started: {e}")); return None; } };
    let (mut most, mut at) = (0, 0u64);
    let code = wait(&mut c, 420, |c| { if let Some(k) = private(c.as_raw_handle() as H) { most = most.max(k); at = k; } false });
    let l = read(&log);
    let (mut good, mut bad, mut skipped) = (0, vec![], vec![]);
    let chrome = super::browser::find().is_some();
    for x in l.lines().filter_map(|x| x.split_once("Suite: ").map(|x| x.1)) {
        if x.contains(": ok (") { good += 1; continue; }
        let Some((n, why)) = x.split_once(": FAILED ") else { continue };
        // these two need something that only the workshop has, and the others Chrome
        if n == "tls" || n == "signature" && sig.is_empty() || !chrome && (n == "what draws web pages has a version" || n == "widgets of an app, and which WebView there is") { skipped.push(n); } else { bad.push(format!("{n}: {why}")); }
    }
    let done = l.contains("Suite: done");
    r.is(done && code == Some(0) && bad.is_empty(), &format!("{name}: {good} parts passed, {} failed, {} skipped ({:.0} seconds){}", bad.len(), skipped.len(), t.elapsed().as_secs_f32(), if !done { ", did not come to its end" } else if code != Some(0) { ", did not end well" } else { "" }));
    for b in bad.iter().take(16) { r.note(b); }
    if !done || code != Some(0) { r.note(&format!("exit code {}", code.map_or("none, it was stopped".into(), |c| format!("{:x}", c)))); for x in l.lines().filter(|x| trouble(x)).take(3) { r.note(x); } }
    if let Some(x) = l.lines().find(|x| x.contains("pages open ")) { let v: Vec<u64> = x.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect(); let i = if v.len() > 6 { v.len().min(2) } else { 0 }; if v.len() > i + 4 { r.note(&format!("memory that is hardly used: {} packed into {}, {} full of zeros", mb(v[i + 2]), mb(v[i + 3]), mb(v[i + 5]))); } }
    if most > 0 { r.note(&format!("private RAM: {} at most, {} at the end", mb(most), mb(at))); }
    if more.is_empty() {
        // code of the app for ARM: translated, or read instruction by instruction, which is slow
        let line = l.lines().find_map(|x| x.split_once(" jit: ").map(|x| x.1)).unwrap_or("off");
        let n: Vec<u64> = line.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
        let why = l.lines().find_map(|x| x.split_once("which is slow: ").map(|x| x.1)).unwrap_or("it is turned off");
        if line.starts_with("off") || n.len() < 9 { r.is(false, &format!("ARM64 code is not translated, only read instruction by instruction (slow): {why}")); } else { r.is(true, &format!("ARM64 code is translated to x86-64: {} instructions in {} ms", n[7], n[9])); }
    }
    Some(bad)
}
fn trouble(l: &str) -> bool { ["crash:", "panicked", "no turn of the device", "the next app ended", "out of memory", "cold memory", "error:", "cannot start"].iter().any(|x| l.contains(x)) }

// ---- the window, and an adb that is connected all the time ----
struct Adb { s: TcpStream, id: u32, b: Vec<u8> }
impl Adb {
    fn put(&mut self, cmd: &[u8; 4], a: u32, b: u32, d: &[u8]) -> Option<()> { let c = u32::from_le_bytes(*cmd); let mut o = vec![]; for v in [c, a, b, d.len() as u32, d.iter().fold(0u32, |x, y| x.wrapping_add(*y as u32)), !c] { o.extend(v.to_le_bytes()); } o.extend_from_slice(d); self.s.write_all(&o).ok() }
    fn get(&mut self, e: Instant) -> Option<([u8; 4], u32, u32, Vec<u8>)> {
        loop {
            let w = |b: &[u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
            if self.b.len() >= 24 { let n = w(&self.b, 3) as usize; if self.b.len() >= 24 + n { let m: Vec<u8> = self.b.drain(..24 + n).collect(); return Some((m[..4].try_into().unwrap(), w(&m, 1), w(&m, 2), m[24..].to_vec())); } }
            let mut k = [0u8; 16384];
            match self.s.read(&mut k) { Ok(0) => return None, Ok(n) => self.b.extend_from_slice(&k[..n]), Err(x) if matches!(x.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => if Instant::now() > e || !rest(1) { return None; }, Err(_) => return None }
        }
    }
    fn new(port: u16) -> Option<Adb> {
        let s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(5)).ok()?;
        s.set_read_timeout(Some(Duration::from_millis(50))).ok()?;
        let mut a = Adb { s, id: 0, b: vec![] };
        a.put(b"CNXN", 0x0100_0001, 1 << 18, b"host::features=cmd\0")?;
        if &a.get(Instant::now() + Duration::from_secs(15))?.0 == b"CNXN" { Some(a) } else { None }
    }
    /// A command line, what it says; None if nobody is there any more.
    fn shell(&mut self, c: &str) -> Option<String> {
        self.id += 1;
        let (id, e) = (self.id, Instant::now() + Duration::from_secs(20));
        self.put(b"OPEN", id, 0, format!("shell:{c}\0").as_bytes())?;
        let mut o = vec![];
        loop { let (k, a, b, d) = self.get(e)?; if b != id { continue; } match &k { b"WRTE" => { o.extend(d); self.put(b"OKAY", id, a, &[])?; } b"CLSE" => { self.put(b"CLSE", id, a, &[])?; return Some(String::from_utf8_lossy(&o).trim().to_string()); } _ => {} } }
    }
}
struct Found { pid: u32, w: H }
unsafe extern "system" fn found(w: H, p: isize) -> i32 {
    let f = &mut *(p as *mut Found);
    let (mut pid, mut b) = (0, [0u16; 32]);
    GetWindowThreadProcessId(w, &mut pid);
    if pid == f.pid && IsWindowVisible(w) != 0 { GetClassNameW(w, b.as_mut_ptr(), 32); if text(&b) == "Tinydroid" { f.w = w; return 0; } }
    1
}
struct Tour { log: String, port: u16, a: Adb, w: H, pid: u32, old: H }
fn window_of(pid: u32) -> H { let mut f = Found { pid, w: 0 }; unsafe { EnumWindows(found, &mut f as *mut _ as isize); } f.w }
/// The process that wrote the last heading of the log
fn latest(log: &str) -> u32 { read(log).lines().rev().find_map(|l| l.split_once(", process ").filter(|x| x.0.starts_with("---- "))?.1.split(':').next()?.parse().ok()).unwrap_or(0) }
/// Wait for the window of another process than `not`.
fn arrival(log: &str, not: u32, secs: u64) -> Option<(u32, H)> { let e = Instant::now() + Duration::from_secs(secs); loop { let p = latest(log); if p != 0 && p != not { let w = window_of(p); if w != 0 { return Some((p, w)); } } if Instant::now() > e || !rest(30) { return None; } } }
impl Tour {
    /// Do something that opens another app: how long until its window is there, has the process before ended, and does adb stay connected? None: no window has come
    fn way(&mut self, pkg: &str, f: impl FnOnce(&mut Tour)) -> Option<(u128, bool, bool)> {
        let t = Instant::now();
        f(self);
        // a start that got stuck has said so in its log by then (`watch`)
        let (pid, w) = arrival(&self.log, self.pid, 100)?;
        let ms = t.elapsed().as_millis();
        let gone = unsafe { WaitForSingleObject(self.old, 10_000) == 0 };
        unsafe { CloseHandle(self.old); self.old = OpenProcess(0x10_1000, 0, pid); }
        (self.pid, self.w) = (pid, w);
        let e = Instant::now() + Duration::from_secs(20);
        let there = loop { match self.a.shell(&format!("pidof {pkg}")) { Some(x) if x == "4321" => break true, None => break false, _ => {} } if Instant::now() > e || !rest(100) { break false; } };
        Some((ms, gone, there))
    }
    /// The same, for the report. False: no use to go on.
    fn go(&mut self, r: &mut Report, what: &str, pkg: &str, f: impl FnOnce(&mut Tour)) -> bool {
        let Some((ms, gone, there)) = self.way(pkg, f) else { r.is(false, &format!("{what}: its window did not appear within 100 seconds")); return false; };
        r.is(gone && there, &format!("{what}: {ms} ms{}{}", if gone { "" } else { ", the process before it did not end" }, if there { ", adb stays connected" } else { ", adb lost its connection" }));
        // the next app needs somebody who opens it
        if !there { match Adb::new(self.port) { Some(a) => { self.a = a; r.note("adb can be connected again"); } None => { r.note("adb cannot be connected again"); return false; } } }
        true
    }
    fn button(&self, i: i32) { let mut c = Rect::default(); unsafe { GetClientRect(self.w, &mut c); let at = ((c.b - 20) << 16 | (c.r * super::window::middle(i) / 100) & 0xffff) as isize; PostMessageW(self.w, 0x201, 1, at); PostMessageW(self.w, 0x202, 0, at); } }
    /// Nothing happens on the screen: how much does the processor have to do?
    fn calm(&self, r: &mut Report, what: &str) {
        let work = || { let mut t = [Time::default(); 4]; let ok = unsafe { let p = t.as_mut_ptr(); GetProcessTimes(self.old, p, p.add(1), p.add(2), p.add(3)) } != 0; let f = |t: Time| ((t.hi as u64) << 32 | t.lo as u64) as f64 / 1e4; ok.then(|| f(t[2]) + f(t[3])) };
        let (a, t) = (work(), Instant::now());
        rest(4000);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        match (a, work()) { (Some(a), Some(b)) => { r.is((b - a) / ms < 0.05, &format!("{what}: {:.0} ms of work in {:.1} seconds, {:.1}% of one core", b - a, ms / 1000., (b - a) / ms * 100.)); } _ => r.note(&format!("{what}: the time of the processor cannot be read")) }
    }
    /// Private memory, and what the title of the window says about it
    fn holds(&self) -> (Option<u64>, Option<u64>) {
        let mut b = [0u16; 100];
        unsafe { GetWindowTextW(self.w, b.as_mut_ptr(), 100); }
        (private(self.old), text(&b).split(", ").last().and_then(|x| x.split(' ').next()?.parse().ok()))
    }
    /// How much an app holds that has come to rest. It gets ten seconds for that; how much it was before and how long it took is told, too
    fn memory(&self, r: &mut Report, what: &str) {
        const MOST: u64 = 50;
        let t = Instant::now();
        let (first, _) = self.holds();
        rest(4000);
        let (mut k, mut own) = self.holds();
        while !super::wine() && k.map(|k| k / 1024).or(own).map_or(false, |m| m > MOST) && t.elapsed().as_secs() < 10 && rest(250) { (k, own) = self.holds(); }
        let s = format!("private RAM {what}: {}, {} MB according to its window{}", k.map_or("Windows does not say".into(), mb), own.map_or("?".into(), |x| x.to_string()), match first { Some(f) => format!("; {:.1} seconds earlier {}", t.elapsed().as_secs_f64(), mb(f)), None => String::new() });
        // Wine does not know what is private
        if super::wine() { r.note(&s); } else { r.is(k.map(|k| k / 1024).or(own).map_or(false, |m| m <= MOST), &s); }
    }
}
/// What `Putar.Main` of the test app says: the last two numbers behind this word
fn told(a: &mut Adb, word: &str) -> Option<(i32, i32)> {
    let l = a.shell("logcat -d -v raw -s Putar:I")?;
    let n: Vec<i32> = l.lines().rev().find_map(|l| l.trim().strip_prefix(word))?.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if let [x, y] = n[..] { Some((x, y)) } else { None }
}
/// A game turns the device while it is played. What the graphics card draws goes straight into the window, which has to follow all the same: otherwise the picture is squeezed,
/// and whoever clicks there hits something else or nothing.
fn turns(r: &mut Report, a: &All) {
    let (data, out) = (format!("{}\\putar", a.dir), format!("{}\\putar.txt", a.dir));
    let log = format!("{data}\\tinydroid.log");
    let _ = std::fs::create_dir_all(format!("{data}\\data\\app"));
    let _ = std::fs::copy(format!("{}\\system\\etc\\check\\suite.apk", a.sys), format!("{data}\\data\\app\\suite.apk"));
    let port = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_or(5586, |a| a.port());
    let what = "a game that turns the screen";
    // whatever draws OpenGL here, even if it is no card
    let mut c = match a.start_with(&["--sys", &a.sys, "--data", &data, "--adb", &port.to_string(), "--game"], &out, &[("TINYDROID_GL", "gpu,direct")]) { Ok(c) => c, Err(e) => { r.is(false, &format!("{what}: {e}")); return; } };
    let mut go = || -> Option<()> {
        let (pid, w) = arrival(&log, 0, 60)?;
        let mut t = Tour { log: log.clone(), port, a: Adb::new(port)?, w, pid, old: unsafe { OpenProcess(0x10_1000, 0, pid) } };
        // the home screen may still be reading what is installed
        let e = Instant::now() + Duration::from_secs(20);
        while !t.a.shell("pm path id.tinydroid.suite")?.contains("package:") { if Instant::now() > e || !rest(200) { return None; } }
        t.way("id.tinydroid.suite", |t| { t.a.shell("am start -n 'id.tinydroid.suite/.Putar$Main'"); })?;
        let e = Instant::now() + Duration::from_secs(30);
        let dev = loop { match told(&mut t.a, "surface ") { Some(s) if s.0 > s.1 => break s, _ => {} } if Instant::now() > e || !rest(200) { return None; } };
        // a few pictures later it is there, and the program has long asked for a processor at full speed (`quick` in mod.rs)
        rest(2000);
        let keen = unsafe { let h = OpenThread(0x800, 0, GetWindowThreadProcessId(t.w, &mut 0)); let p = GetThreadPriority(h); CloseHandle(h); p };
        let (mut c, at, mut bad) = (Rect::default(), super::window::seen(t.w, dev), vec![]);
        unsafe { GetClientRect(t.w, &mut c); }
        for (x, y) in [(50, 50), (4, 10), (96, 90)] {
            t.a.shell("logcat -c");
            let p = ((at.t + (at.b - at.t) * y / 100) << 16 | (at.l + (at.r - at.l) * x / 100) & 0xffff) as isize;
            unsafe { PostMessageW(t.w, 0x201, 1, p); PostMessageW(t.w, 0x202, 0, p); }
            let e = Instant::now() + Duration::from_secs(3);
            let got = loop { let g = told(&mut t.a, "touch "); if g.is_some() || Instant::now() > e || !rest(100) { break g; } };
            let want = (dev.0 * x / 100, dev.1 * y / 100);
            if !got.is_some_and(|g| (g.0 - want.0).abs() < 4 && (g.1 - want.1).abs() < 4) { bad.push(format!("a click at {},{} {}", want.0, want.1, got.map_or("was not felt".into(), |g| format!("was felt at {},{}", g.0, g.1)))); }
        }
        r.is(c.r > c.b && bad.is_empty(), &format!("{what}: {}x{}, its window {}x{}, {}", dev.0, dev.1, c.r, c.b, if bad.is_empty() { "clicks arrive where they should".into() } else { bad.join(", ") }));
        r.is(keen == 1, &format!("while that game moves, the processor is asked to run at full speed{}", if keen == 1 { String::new() } else { format!(": no (priority {keen})") }));
        r.note(if read(&log).contains("goes straight into the window") { "its frames go straight from OpenGL into the window" } else { "on this computer its frames do not go straight into the window" });
        unsafe { PostMessageW(t.w, 0x10, 0, 0); WaitForSingleObject(t.old, 10_000); }
        Some(())
    };
    if go().is_none() { r.is(false, &format!("{what}: it did not come to that")); for x in read(&log).lines().rev().take(4).collect::<Vec<_>>().iter().rev() { r.note(x); } }
    let _ = c.kill();
    let _ = c.wait();
}
/// Do the pictures come as evenly as somebody has chosen? The screen for settings has something that moves all the time.
fn rates(r: &mut Report, a: &mut Adb) {
    a.shell("am start -n id.tinydroid.home/.Atur");
    rest(1500);
    let mut l = vec![];
    let mut fine = true;
    // more than the monitor shows are not drawn, and those that are fit its own beat
    let beat = super::window::monitor().map_or(16_666_667, |m| m.1);
    for n in [30, 60, 90, 120] {
        let most = tinydroid_core::fw::pulse::fit(beat, n, false).map_or(n as f64, |k| 1e9 / (beat * k as u64) as f64);
        a.shell(&format!("fps {n}"));
        rest(500);
        // "180 frames in 3 seconds, 60.0 per second. Time between them: median 16.7 ms, 95% below 17.1 ms, longest 20.2 ms"
        let s = a.shell("laju 3").unwrap_or_default();
        let v: Vec<f64> = s.split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|x| x.trim_end_matches('.').parse().ok()).collect();
        if v.len() < 7 { fine = false; l.push(format!("{n}: could not be measured")); continue; }
        fine &= v[2] > most * 0.9;
        l.push(format!("{n}: {:.0} per second of the {most:.0} that fit the monitor, {:.1} to {:.1} ms between them, {:.1} at most", v[2], v[3], v[5], v[6]));
    }
    r.is(fine, "as many frames per second as chosen");
    for x in l { r.note(&x); }
    a.shell("fps dynamic");
    a.shell("input keyevent 4");
}
fn tour(r: &mut Report, a: &All) {
    let (data, out) = (format!("{}\\jendela", a.dir), format!("{}\\jendela.txt", a.dir));
    let log = format!("{data}\\tinydroid.log");
    let _ = std::fs::create_dir_all(format!("{data}\\data\\app"));
    for n in ["suite", "hello"] { let _ = std::fs::copy(format!("{}\\system\\etc\\check\\{n}.apk", a.sys), format!("{data}\\data\\app\\{n}.apk")); }
    let at = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_or(5585, |a| a.port());
    let port = at.to_string();
    let t = Instant::now();
    let mut first = match a.start(&["--sys", &a.sys, "--data", &data, "--adb", &port], &out) { Ok(c) => c, Err(e) => { r.is(false, &format!("the window cannot be started: {e}")); return; } };
    let up = arrival(&log, 0, 120);
    r.is(up.is_some(), &format!("the home screen appears in its window: {} ms", t.elapsed().as_millis()));
    let ok = up.map_or(false, |(pid, w)| {
        // one connection says something and one says nothing
        let quiet = TcpStream::connect(("127.0.0.1", at));
        let c = Adb::new(at);
        r.is(c.is_some() && quiet.is_ok(), "adb connects to that window");
        let mut t = match c { Some(a) => Tour { log: log.clone(), port: at, a, w, pid, old: unsafe { OpenProcess(0x10_1000, 0, pid) } }, None => return false };
        t.memory(r, "on the home screen");
        t.calm(r, "the home screen at rest");
        rates(r, &mut t.a);
        let open = |c: &str| { let c = c.to_string(); move |t: &mut Tour| { t.a.shell(&format!("am start -n {c}")); } };
        let suite = "id.tinydroid.suite/.Suite";
        if !(t.go(r, "from the home screen to an app", "id.tinydroid.hello", open("id.tinydroid.hello/.MainActivity")) && t.go(r, "back with the Home button", "id.tinydroid.home", |t| t.button(1)) && t.go(r, "to another app", "id.tinydroid.suite", open(suite))) { return false; }
        let e = Instant::now() + Duration::from_secs(300);
        // (without an answer the app has ended in the middle of it)
        let done = loop { match t.a.shell("logcat -d -v raw -s Suite:I") { Some(x) if x.lines().any(|l| l.trim() == "done") => break true, None => { r.note("adb lost its connection: the app stopped halfway"); break false } _ => {} } if Instant::now() > e || !rest(500) { break false; } };
        r.is(done, "the test app runs in the window");
        t.memory(r, "in the test app");
        if !(t.go(r, "straight from one app to another", "id.tinydroid.hello", open("id.tinydroid.hello/.MainActivity")) && t.go(r, "to the home screen again", "id.tinydroid.home", |t| t.button(1)) && t.go(r, "to the app once more", "id.tinydroid.hello", open("id.tinydroid.hello/.MainActivity"))) { return false; }
        // the same way there and back some more times: it once took a second now and then, because the window waited for a picture that nobody had to paint
        let mut ways = [vec![], vec![]];
        for k in 0..12 {
            let w = if k % 2 == 0 { t.way("id.tinydroid.home", |t| t.button(1)) } else { t.way("id.tinydroid.hello", open("id.tinydroid.hello/.MainActivity")) };
            match w { Some((ms, true, true)) => ways[k % 2].push(ms.to_string()), _ => break }
        }
        r.is(ways[1].len() == 6, &format!("six times there and back: to the home screen {} ms, to the app {} ms", ways[0].join(" "), ways[1].join(" ")));
        if ways[1].len() < 6 { return false; }
        // closed with an app in front, which gets a moment to save
        unsafe { PostMessageW(t.w, 0x10, 0, 0); }
        let old = t.old;
        let t0 = Instant::now();
        let mut code = 1;
        let gone = unsafe { while WaitForSingleObject(old, 0) != 0 && t0.elapsed().as_secs() < 10 { if !rest(50) { break; } } GetExitCodeProcess(old, &mut code); WaitForSingleObject(old, 0) == 0 };
        r.is(gone && code == 0, &format!("closing the window ends the program{}", if gone { format!(", code {code}") } else { ": it did not end within 10 seconds".into() }));
        drop(quiet);
        drop(t);
        r.is((0..50).any(|_| TcpListener::bind(("127.0.0.1", at)).is_ok() || !rest(100)), "the port of adb is free again afterwards");
        true
    });
    let l = read(&log);
    let bad: Vec<&str> = l.lines().filter(|x| trouble(x)).collect();
    r.is(ok && bad.is_empty(), &format!("the log of all that: {} lines, {} about trouble", l.lines().count(), bad.len()));
    for x in bad.iter().take(6) { r.note(x); }
    if !ok { for x in l.lines().rev().take(4).collect::<Vec<_>>().iter().rev() { r.note(x); } }
    let _ = first.kill();
    let _ = first.wait();
}

/// What --prop debug.jatuh=<kind>,<seconds> does to a running app: the ways in which a program can break
pub fn break_it(kind: &str) {
    static mut DONE: bool = false;
    #[allow(unconditional_recursion)]
    fn deep(n: usize) -> usize { let a = [n; 512]; if n == 0 { 0 } else { std::hint::black_box(&a)[n % 512].wrapping_add(deep(n + 1)) } }
    unsafe {
        if std::mem::replace(&mut *std::ptr::addr_of_mut!(DONE), true) { return; }
        window::long_enough();
        match kind {
            "panik" => panic!("debug.jatuh"),
            "alamat" => (8 as *mut u32).write_volatile(1),
            "tumpukan" => { std::hint::black_box(deep(1)); }
            "macet" => loop { std::hint::spin_loop() },
            // blocks that go back as something else than they are: nothing happens but a line in the log
            "blok" => {
                use std::alloc::{alloc, dealloc, realloc, Layout};
                let l = |n: usize, a: usize| Layout::from_size_align_unchecked(n, a);
                let v: Vec<*mut u8> = (0..4).map(|_| alloc(l(5000, 16))).collect();
                dealloc(v[0], l(900, 16));
                dealloc(v[1], l(9000, 16));
                dealloc(v[2], l(5000, 16));
                dealloc(v[2], l(5000, 16));
                let q = realloc(v[3], l(1000, 16), 20_000);
                dealloc(q, l(20_000, 16));
            }
            _ => {}
        }
    }
}
/// The question that an app that got stuck leads to: found by the process it belongs to, and answered with yes
unsafe extern "system" fn question(w: H, p: isize) -> i32 {
    let f = &mut *(p as *mut Found);
    let (mut pid, mut b) = (0, [0u16; 32]);
    GetWindowThreadProcessId(w, &mut pid);
    if pid == f.pid && IsWindowVisible(w) != 0 { GetClassNameW(w, b.as_mut_ptr(), 32); if text(&b) == "#32770" { f.w = w; return 0; } }
    1
}
/// An app that breaks or gets stuck is followed by a new process with the same app, at the same place of the monitor.
fn falls(r: &mut Report, a: &All) {
    for (kind, what) in [("alamat", "an app that breaks"), ("tumpukan", "an app that runs out of stack"), ("macet", "an app that is stuck"), ("diam", "an app that does not answer")] {
        if unsafe { STOP } { return; }
        let (data, out) = (format!("{}\\jatuh-{kind}", a.dir), format!("{}\\jatuh-{kind}.txt", a.dir));
        let log = format!("{data}\\tinydroid.log");
        let _ = std::fs::create_dir_all(format!("{data}\\data\\app"));
        let _ = std::fs::copy(format!("{}\\system\\etc\\check\\hello.apk", a.sys), format!("{data}\\data\\app\\hello.apk"));
        let mut c = match a.start(&["--sys", &a.sys, "--data", &data, "--no-adb", "--open", "/data/app/hello.apk", "--prop", &format!("debug.jatuh={kind},2")], &out) { Ok(c) => c, Err(e) => { r.is(false, &format!("{what}: {e}")); return; } };
        let Some((pid, w)) = arrival(&log, 0, 60) else { r.is(false, &format!("{what}: its window did not appear")); let _ = c.kill(); continue; };
        let mut at = Rect::default();
        // somewhere else than where a new window appears
        unsafe { GetWindowRect(w, &mut at); SetWindowPos(w, 0, at.l - 37, at.t, at.r - at.l, at.b - at.t, 0x14); GetWindowRect(w, &mut at); }
        if kind == "macet" || kind == "diam" {
            // nobody can tell before somebody wants something from it
            if kind == "diam" { rest(2500); unsafe { PostMessageW(w, 0x201, 1, 60 << 16 | 60); PostMessageW(w, 0x202, 0, 60 << 16 | 60); } }
            let e = Instant::now() + Duration::from_secs(30);
            let mut f = Found { pid, w: 0 };
            while f.w == 0 && Instant::now() < e && rest(200) { unsafe { EnumWindows(question, &mut f as *mut _ as isize); } }
            r.is(f.w != 0, &format!("{what} is noticed, and its user is asked"));
            if f.w == 0 { let _ = c.kill(); continue; }
            unsafe { PostMessageW(f.w, 0x111, 6, 0); }
        }
        let t = Instant::now();
        let next = arrival(&log, pid, 40);
        let ms = t.elapsed().as_millis();
        let mut b = Rect::default();
        if let Some((_, w)) = next { unsafe { GetWindowRect(w, &mut b); } }
        let l = read(&log);
        let same = l.lines().filter(|x| x.starts_with("---- ") && x.ends_with(": /data/app/hello.apk")).count() == 2;
        // Wine says yes to the 48 KB that are to be left of a full stack (`room` in mod.rs) and leaves 8: that is not enough to say anything
        if next.is_none() && kind == "tumpukan" && super::wine() { r.note(&format!("{what}: cannot be tried, Wine does not leave as much stack as it is asked to")); let _ = c.kill(); let _ = c.wait(); continue; }
        r.is(next.is_some() && same && (b.l, b.t) == (at.l, at.t), &format!("{what} opens again by itself: {}", if next.is_none() { "no".into() } else { format!("{ms} ms{}{}", if same { "" } else { ", but it is not the same app" }, if (b.l, b.t) == (at.l, at.t) { String::new() } else { format!(", but at another place ({}, {} and not {}, {})", b.l, b.t, at.l, at.t) }) }));
        if let Some(x) = l.lines().find(|x| trouble(x)) { r.note(&x.chars().take(300).collect::<String>()); }
        if let Some((p, _)) = next { unsafe { let h = OpenProcess(1 | 0x10_0000, 0, p); if h != 0 { TerminateProcess(h, 0); WaitForSingleObject(h, 5000); CloseHandle(h); } } }
        let _ = c.kill();
        let _ = c.wait();
    }
}

pub fn run(sys: &str, data: &str, file: &str) -> i32 {
    super::console();
    // the devices that it starts have the claim, one after the other; it only sees to it that nobody else gets it in between
    super::one::let_go();
    // what crashes ends at once, without a question to whoever sits there; the processes that are started get this, too
    unsafe { SetErrorMode(3); }
    face_up();
    let (sys, mut data) = (sys.replace('/', "\\"), std::path::absolute(data).map_or(data.into(), |p| p.to_string_lossy().into_owned()));
    if std::fs::create_dir_all(&data).is_err() || std::fs::write(format!("{data}\\.coba"), "").is_err() { if let Ok(l) = std::env::var("LOCALAPPDATA") { data = super::window::elsewhere(&l); let _ = std::fs::create_dir_all(&data); } }
    let _ = std::fs::remove_file(format!("{data}\\.coba"));
    let at = me().parent().map_or(String::new(), |p| p.to_string_lossy().into_owned());
    let mut r = Report::new(&[&data, &sys, &at]);
    // on the same disk as the real one, because disks differ, too
    let n = format!("periksa-{}", std::process::id());
    let dir = [format!("{}\\{n}", std::path::Path::new(&data).parent().map_or(data.clone(), |p| p.to_string_lossy().into_owned())), std::env::temp_dir().join(&n).to_string_lossy().into_owned()].into_iter().find(|d| std::fs::create_dir_all(d).is_ok()).unwrap_or(n);
    let job = unsafe { CreateJobObjectW(0, 0) };
    // the end of this process is the end of all of them
    let mut k = [0u64; 18];
    k[2] = 0x2000;
    unsafe { SetInformationJobObject(job, 9, k.as_ptr(), 144); }
    let a = All { job, dir, sys };
    let mut c = [0u16; 8];
    unsafe { GetLocalTime(&mut c); }
    r.l.push(format!("Self-check of Tinydroid {}, {}-{:02}-{:02} {:02}:{:02}", env!("CARGO_PKG_VERSION"), c[0], c[1], c[3], c[4], c[5]));
    let t0 = Instant::now();
    // for whoever works on it: only the apps that break, or only the game that turns the device
    if let Some(f) = match std::env::var("TINYDROID_PERIKSA").as_deref() { Ok("jatuh") => Some(falls as fn(&mut Report, &All)), Ok("putar") => Some(turns as _), _ => None } { f(&mut r, &a); a.end(); println!("\n{}\n{} passed, {} failed", r.l.join("\n"), r.good, r.bad); let _ = std::fs::remove_dir_all(&a.dir); return r.bad as i32; }
    step(&r, "1 of 5: this computer");
    computer(&mut r, &data);

    step(&r, "2 of 5: what Windows promises");
    r.head("What Windows promises");
    let out = format!("{}\\janji.txt", a.dir);
    match a.start(&["--probe", &a.dir], &out) {
        Ok(mut c) => {
            let code = wait(&mut c, 120, |_| false);
            let l = read(&out);
            for x in l.lines() { match x.split_once('|') { Some(("1", s)) => { r.is(true, s); } Some(("0", s)) => { r.is(false, s); } Some(("-", s)) => r.note(s), _ => {} } }
            if !l.lines().any(|x| x == ".") { let at = l.lines().filter_map(|x| x.strip_prefix("?|")).last().unwrap_or("the beginning").to_string(); r.is(false, &format!("stopped halfway at: {at} (code {})", code.map_or("none".into(), |c| format!("{c:x}")))); for x in l.lines().filter(|x| trouble(x)).take(2) { r.note(x); } }
        }
        Err(e) => { r.is(false, &format!("a new process: {e}")); }
    }
    let port = serve().unwrap_or(0);
    unsafe {
        if !STOP { step(&r, "3 of 5: the test app"); r.head("Runtime"); if suite(&mut r, &a, port, "the test app", &[]).map_or(false, |b| !b.is_empty() && !STOP) { suite(&mut r, &a, port, "the test app once more", &[]); } }
        if !STOP { step(&r, "4 of 5: the test app with little memory"); suite(&mut r, &a, port, "the test app with a budget of 20 MB", &["--budget", "20"]); }
        if !STOP { step(&r, "5 of 5: the window, going from app to app, and adb"); r.head("Window"); tour(&mut r, &a); if !STOP { turns(&mut r, &a); } if !STOP { falls(&mut r, &a); } }
    }
    a.end();
    let stopped = unsafe { STOP };
    r.head(&if stopped { "Stopped before the end.".into() } else { format!("Result: {} passed, {} failed, {:.0} seconds.", r.good, r.bad, t0.elapsed().as_secs_f32()) });
    step(&r, "Done. The report is being written.");
    let mut e = 0;
    while std::fs::remove_dir_all(&a.dir).is_err() && std::path::Path::new(&a.dir).exists() && e < 30 { e += 1; std::thread::sleep(Duration::from_millis(100)); }
    if std::path::Path::new(&a.dir).exists() { r.note(&format!("The temporary folder {} could not be deleted yet; you may delete it.", std::path::Path::new(&a.dir).file_name().unwrap_or_default().to_string_lossy())); }
    let b = r.l.join("\r\n") + "\r\n";
    println!("\n{}", r.l.join("\n"));
    let file = if file.is_empty() { format!("{data}\\check.txt") } else { std::path::absolute(file).map_or(file.into(), |p| p.to_string_lossy().into_owned()) };
    match std::fs::write(&file, b) { Ok(()) => if !stopped { window::explore(&file) }, Err(e) => window::say(&[&format!("The report can't be written: {e}")]) }
    unsafe { DestroyWindow(FACE); }
    if stopped { 2 } else if r.bad == 0 { 0 } else { 1 }
}

// ---- what is tried out in a process of its own, one thing after the other ----
fn yes(ok: bool, s: String) { println!("{}|{s}", ok as i32); }
fn info(s: String) { println!("-|{s}"); }
/// The other side of `sockets`: what a process finds that gets its sockets from the one before.
fn heir(l: &str, s: &str) -> Option<()> {
    let (l, mut c) = unsafe { (TcpListener::from_raw_socket(sock::adopt(l.parse().ok()?) as u64), TcpStream::from_raw_socket(sock::adopt(s.parse().ok()?) as u64)) };
    c.set_read_timeout(Some(Duration::from_millis(300))).ok()?;
    let mut b = [0u8; 4];
    println!("{}", c.read(&mut b).map_or_else(|e| e.raw_os_error().unwrap_or(0), |_| 0));
    c.set_nonblocking(false).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    c.write_all(b"siap").ok()?;
    c.read_exact(&mut b).ok()?;
    c.write_all(&b).ok()?;
    l.set_nonblocking(true).ok()?;
    for _ in 0..1000 { if sock::knock(l.as_raw_socket() as usize) { l.accept().ok()?.0.write_all(b"masuk").ok()?; return Some(()); } std::thread::sleep(Duration::from_millis(10)); }
    None
}
fn sockets(_: &str) {
    let f = || -> std::io::Result<(String, bool, bool)> {
        let l = TcpListener::bind("127.0.0.1:0")?;
        let to = l.local_addr()?;
        let mut c = TcpStream::connect(to)?;
        let s = l.accept()?.0;
        l.set_nonblocking(true)?;
        s.set_nonblocking(true)?;
        for x in [l.as_raw_socket(), s.as_raw_socket()] { sock::inherit(x as usize); }
        let p = Command::new(me()).args(["--probe", &format!("@{},{}", l.as_raw_socket(), s.as_raw_socket())]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
        // closed here, in use there
        drop(l);
        drop(s);
        c.set_read_timeout(Some(Duration::from_secs(15)))?;
        let mut b = [0u8; 4];
        let live = c.read_exact(&mut b).is_ok() && &b == b"siap" && c.write_all(b"halo").is_ok() && c.read_exact(&mut b).is_ok() && &b == b"halo";
        let mut d = TcpStream::connect(to)?;
        d.set_read_timeout(Some(Duration::from_secs(15)))?;
        let mut b = [0u8; 5];
        let more = d.read_exact(&mut b).is_ok() && &b == b"masuk";
        Ok((String::from_utf8_lossy(&p.wait_with_output()?.stdout).trim().to_string(), live, more))
    };
    match f() {
        Ok((w, a, b)) => { yes(a && b, format!("sockets that the next process inherits: {}, {}", if a { "the connection lives on" } else { "THE CONNECTION BREAKS" }, if b { "new ones are accepted" } else { "NO NEW ONES ARE ACCEPTED" })); info(format!("\"do not wait\" is {} (code {w})", if w == "10035" { "inherited with them" } else { "lost on the way" })); }
        Err(e) => yes(false, format!("sockets that are inherited: {e}")),
    }
}
fn network(_: &str) {
    let ip = [127, 0, 0, 1];
    let port = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_or(1, |a| a.port());
    let t = Instant::now();
    let r = sock::open(false).and_then(|s| { let r = sock::connect(s, (ip, port)); let mut e = None; while e.is_none() && t.elapsed().as_secs() < 15 { e = sock::connected(s); std::thread::sleep(Duration::from_millis(2)); } let p = sock::ready(s); sock::close(s); if matches!(r, Ok(()) | Err(115)) { Ok((e, p)) } else { r.map(|_| (e, p)) } });
    yes(matches!(r, Ok((Some(111), _)) | Err(111)), format!("a refused connection is noticed after {} ms ({})", t.elapsed().as_millis(), match r { Ok((e, p)) => format!("code {}, flags {p:x}", e.unwrap_or(0)), Err(e) => format!("code {e} at once") }));
    let r = sock::open(true).and_then(|s| { sock::send_to(s, b"halo", (ip, port))?; std::thread::sleep(Duration::from_millis(100)); let mut b = [0u8; 9]; let r = sock::recv(s, &mut b, false); sock::close(s); Ok(r.map(|x| x.0)) });
    yes(matches!(r, Ok(Err(11))), format!("a datagram that nobody receives does no harm to its socket{}", match r { Ok(Err(11)) => String::new(), Ok(Err(e)) | Err(e) => format!(" (code {e})"), Ok(Ok(n)) => format!(" (there was an answer, {n} bytes)") }));
    let f = || -> std::io::Result<(u16, u16)> {
        let l = TcpListener::bind("127.0.0.1:0")?;
        let c = TcpStream::connect(l.local_addr()?)?;
        let s = l.accept()?.0;
        s.shutdown(std::net::Shutdown::Write)?;
        std::thread::sleep(Duration::from_millis(50));
        let a = sock::ready(c.as_raw_socket() as usize);
        c.shutdown(std::net::Shutdown::Write)?;
        std::thread::sleep(Duration::from_millis(50));
        Ok((a, sock::ready(c.as_raw_socket() as usize)))
    };
    match f() { Ok((a, b)) => yes(a & 1 != 0 && a & 0x18 == 0, format!("the end of a connection by the other side can be read (flags {a:x}, then {b:x})")), Err(e) => yes(false, format!("the end of a connection: {e}")) }
}
fn answer(r: Result<(), u32>) -> String { r.map_or_else(|e| format!("no (code {e})"), |_| "yes".into()) }
fn files(dir: &str) {
    let mut f = fs::HostFs::new(dir, &format!("{dir}\\berkas"));
    let get = |f: &mut fs::HostFs, h: u32| { let mut b = [0u8; 16]; let n = f.read(h, 0, &mut b).unwrap_or(0); String::from_utf8_lossy(&b[..n]).into_owned() };
    let put = |f: &mut fs::HostFs, p: &str, s: &str| -> Result<u32, i32> { let h = f.open(p, 2 | O_CREAT, 0o600)?; f.write(h, 0, s.as_bytes())?; Ok(h) };
    let mut a = || -> Result<bool, i32> { let h = put(&mut f, "/data/a", "satu")?; f.remove("/data/a", None)?; let gone = matches!(f.stat("/data/a", true), Err(2)); let k = f.open("/data/a", 2 | O_CREAT | O_EXCL, 0)?; f.write(k, 0, b"dua")?; let ok = gone && get(&mut f, h) == "satu" && get(&mut f, k) == "dua"; f.close(h); f.close(k); Ok(ok) };
    let r = a();
    yes(r == Ok(true), format!("a file that is open can be deleted, and its name is free at once{}", r.map_or_else(|e| format!(" (error {e})"), |_| String::new())));
    let mut b = || -> Result<bool, i32> { let h = put(&mut f, "/data/lama", "lama")?; let k = put(&mut f, "/data/baru", "baru")?; f.close(k); f.rename("/data/baru", "/data/lama")?; let k = f.open("/data/lama", 0, 0)?; let ok = get(&mut f, h) == "lama" && get(&mut f, k) == "baru"; f.close(h); f.close(k); Ok(ok) };
    let r = b();
    yes(r == Ok(true), format!("a file that is open can be replaced by another one{}", r.map_or_else(|e| format!(" (error {e})"), |_| String::new())));
    // what is mapped: first what Windows says to it, then how we deal with that
    let big = vec![7u8; 600_000];
    let mut c = || -> Result<(String, bool), i32> {
        let mut said = vec![];
        let mut ok = true;
        for (i, n) in ["/data/m0", "/data/m1", "/data/m2"].iter().enumerate() {
            let h = put(&mut f, n, "")?;
            f.write(h, 0, &big)?;
            let p = f.map(h, 0, big.len(), false, true)?;
            let v = |at: usize| unsafe { p.add(at).read_volatile() };
            ok &= v(5) == 7;
            let w = f.host(n);
            match i {
                0 => { said.push(format!("delete: {}", answer(fs::erase(&w)))); if fs::exists(&w) { f.remove(n, None)?; } ok &= f.stat(n, true).is_err(); }
                1 => { said.push(format!("cut: {}", answer(fs::cut(f.fd(h)?, 100)))); f.truncate(h, 100)?; ok &= f.fstat(h)?.size == 100; }
                _ => { let k = put(&mut f, "/data/ganti", "ganti")?; f.close(k); let x = f.host("/data/ganti"); let r = fs::shift(&x, &w); said.push(format!("replace: {}", answer(r))); if r.is_err() { f.rename("/data/ganti", n)?; } ok &= f.stat(n, true)?.size == 5; }
            }
            if i != 1 { ok &= v(599_999) == 7 && v(300_000) == 7; }
            f.unmap(p, big.len());
            f.close(h);
        }
        Ok((said.join(", "), ok))
    };
    match c() { Ok((s, ok)) => { yes(ok, "a file that is mapped into memory can be deleted, cut and replaced".into()); info(format!("what Windows itself says: {s}")); } Err(e) => yes(false, format!("a file that is mapped into memory (error {e})")) }
    let mut d = || -> Result<(String, bool), i32> {
        f.mkdir("/data/map")?;
        f.mkdir("/data/map/dalam")?;
        let h = put(&mut f, "/data/map/dalam/x", "isi")?;
        let (x, y) = (f.host("/data/map"), f.host("/data/map2"));
        let r = fs::shift(&x, &y);
        if r.is_err() { f.rename("/data/map", "/data/map2")?; }
        let k = f.open("/data/map2/dalam/x", 0, 0)?;
        let ok = get(&mut f, k) == "isi" && get(&mut f, h) == "isi" && f.stat("/data/map", true).is_err();
        f.close(h);
        f.close(k);
        Ok((answer(r), ok))
    };
    match d() { Ok((s, ok)) => yes(ok, format!("a folder with an open file in it can be renamed (Windows itself: {s})")), Err(e) => yes(false, format!("a folder with an open file in it cannot be renamed (error {e})")) }
    let mut g = || -> Result<bool, i32> { let mut p = "/data".to_string(); for i in 0..12 { p += &format!("/folder-{i}-dengan-nama-panjang"); f.mkdir(&p)?; } p += "/a:b?*.txt "; let h = put(&mut f, &p, "x")?; f.close(h); let l = f.list(p.rsplit_once('/').unwrap().0)?; f.remove(&p, None)?; Ok(l == ["a:b?*.txt "]) };
    let r = g();
    yes(r == Ok(true), format!("long paths, and names that Windows does not know{}", r.map_or_else(|e| format!(" (error {e})"), |_| String::new())));
    // the same bytes by both ways
    let mut j = || -> Result<bool, i32> { let h = put(&mut f, "/data/s", "")?; f.truncate(h, 300_000)?; let p = f.map(h, 0, 300_000, true, true)?; unsafe { p.add(70_000).write_volatile(9); } let mut b = [0u8; 1]; f.read(h, 70_000, &mut b)?; f.write(h, 80_000, &[8])?; let ok = b[0] == 9 && unsafe { p.add(80_000).read_volatile() } == 8; f.unmap(p, 300_000); f.close(h); Ok(ok) };
    let r = j();
    yes(r == Ok(true), format!("a file that is mapped for writing is the same one that is read{}", r.map_or_else(|e| format!(" (error {e})"), |_| String::new())));
    // caches are marked as temporary, and what leaves them is not
    for d in ["/data/user/0/a", "/data/user/0/a/cache"] { let _ = f.mkdir(d); }
    let mut t = || -> Result<bool, i32> { let v = "/data/user/0/a/cache/v"; let k = |f: &fs::HostFs, p: &str| unsafe { GetFileAttributesW(f.host(p).iter().copied().chain([0]).collect::<Vec<u16>>().as_ptr()) }; let h = put(&mut f, v, "satu")?; f.close(h); let a = k(&f, v); f.rename(v, "/data/v")?; let b = k(&f, "/data/v"); let h = f.open("/data/v", 0, 0)?; let ok = get(&mut f, h) == "satu"; f.close(h); f.remove("/data/v", None)?; Ok(ok && (super::wine() || a & 0x100 != 0) && b & 0x100 == 0) };
    let r = t();
    yes(r == Ok(true), format!("files in a cache are marked as temporary, and not any more once they have left it{}", r.map_or_else(|e| format!(" (error {e})"), |_| String::new())));
    // they are written in a way of their own (keep.rs): whatever is done to them, they hold what every file would
    let mut m = |seed: u32| -> Result<Option<String>, i32> {
        let (mut x, mut want, mut name) = (seed, Vec::<u8>::new(), "/data/user/0/a/cache/acak0".to_string());
        let mut any = |n: u32| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x % n };
        let mut h = put(&mut f, &name, "")?;
        let mut other = f.open(&name, 0, 0)?;
        for step in 0..400 {
            let what = any(16);
            match what {
                // pieces of all sizes, at the end or somewhere
                0..=8 => {
                    let n = [1, 100, 4096, 8192, 20_000, 70_000, 200_000][any(7) as usize] as usize;
                    let at = if what < 7 { want.len() } else { any(want.len() as u32 + 100_000) as usize };
                    let b: Vec<u8> = (0..n).map(|k| (k as u32 * 7 + step) as u8).collect();
                    if at + n > 6 << 20 { f.truncate(h, 0)?; want.clear(); continue; }
                    f.write(h, at as u64, &b)?;
                    if want.len() < at + n { want.resize(at + n, 0); }
                    want[at..at + n].copy_from_slice(&b);
                }
                9 => { let n = any(want.len() as u32 * 5 / 4 + 1) as usize; f.truncate(h, n as u64)?; want.resize(n, 0); }
                10 => { f.close(h); h = f.open(&name, 2, 0)?; }
                11 => { let n = format!("/data/user/0/a/cache/acak{step}"); f.rename(&name, &n)?; name = n; }
                12 => { f.close(other); other = f.open(&name, 0, 0)?; }
                13 => f.turn(step as u64 * 1_000_000_000),
                _ => {
                    let (s, t) = (f.stat(&name, true)?.size, f.fstat(other)?.size);
                    if s != want.len() as u64 || t != s { return Ok(Some(format!("step {step}: {s} and {t} bytes, not {}", want.len()))); }
                    let at = any(want.len() as u32 + 1) as usize;
                    let mut b = vec![0u8; 150_000.min(want.len() - at)];
                    let k = f.read(if what == 14 { h } else { other }, at as u64, &mut b)?;
                    if k != b.len() || b != want[at..at + k] { return Ok(Some(format!("step {step}: the contents differ from {at} on"))); }
                }
            }
        }
        // without a name it is still there for whoever has it open
        f.remove(&name, None)?;
        f.write(h, 0, b"tetap")?;
        if want.len() < 5 { want.resize(5, 0); }
        want[..5].copy_from_slice(b"tetap");
        let mut b = vec![0u8; want.len()];
        let ok = f.read(other, 0, &mut b)? == want.len() && b == want && f.stat(&name, true).is_err();
        f.close(h);
        f.close(other);
        Ok(if ok { None } else { Some("once it is deleted its contents differ".into()) })
    };
    let r = (1..=5).map(|s| m(s * 7919)).find(|r| !matches!(r, Ok(None))).unwrap_or(Ok(None));
    yes(r == Ok(None), format!("after 2000 random steps files in a cache hold the same as ordinary ones{}", match r { Err(e) => format!(" (error {e})"), Ok(Some(s)) => format!(" ({s})"), _ => String::new() }));
    // does Windows keep them away from the disk? Others write as well, so this is only told
    let mut w = || -> Result<Option<String>, i32> {
        let (big, mut o) = (vec![7u8; 1 << 20], vec![]);
        for p in ["/data/user/0/a/cache/foto", "/data/foto"] {
            let Some(n) = written(dir) else { return Ok(None) };
            // like the pictures of a feed (what is longer than disk::BIG goes to the disk from anywhere)
            for k in 0..48 { let h = put(&mut f, &format!("{p}{k}"), "")?; f.write(h, 0, &big)?; f.close(h); }
            std::thread::sleep(Duration::from_secs(8));
            o.push(mb((written(dir).unwrap_or(n) - n) >> 10));
            for k in 0..48 { f.remove(&format!("{p}{k}"), None)?; }
        }
        Ok(Some(o.join(", ordinary files ")))
    };
    if let Ok(Some(s)) = w() { info(format!("48 photos (48 MB) in 8 seconds, what of them came to the disk: cache {s}")); }
}
fn memory(_: &str) {
    const M: usize = 16 << 20;
    let now = || super::usage().2 as i64;
    let bit = |a: usize| { let mut v = 0u8; if page::there(a, 1, &mut v) { v & 1 } else { 9 } };
    let base = now();
    let a = page::reserve(M);
    if a == 0 { return yes(false, "address space".into()); }
    let mut s = vec![bit(a)];
    page::commit(a, M);
    s.push(bit(a));
    for p in (a..a + M).step_by(4096) { unsafe { (p as *mut u64).write_volatile(p as u64); } }
    s.push(bit(a));
    let used = now() - base;
    page::protect(a, M, 0);
    s.push(bit(a));
    let locked = now() - base;
    page::protect(a, M, 3);
    s.push(bit(a));
    let same = (a..a + M).step_by(4096).all(|p| unsafe { (p as *const u64).read_volatile() } == p as u64);
    s.push(bit(a));
    let open = now() - base;
    page::drop(a, M);
    s.push(bit(a));
    let gone = now() - base;
    let m = |k: i64| format!("{:.1}", k as f64 / 1024.);
    // Wine does not count like this
    yes(same && (super::wine() || used > 15 << 10 && gone < 2 << 10), format!("16 MB used and given back: {} MB, locked {} MB, opened {} MB, afterwards {} MB", m(used), m(locked), m(open), m(gone)));
    info(format!("a page is in RAM: {} (reserved, committed, used, locked, opened, read, given back)", s.iter().map(|x| x.to_string()).collect::<String>()));
}
static mut SPOT: usize = 0;
static mut SEEN: u32 = 0;
unsafe extern "system" fn made(w: H, m: u32, a: usize, b: isize) -> isize { if m == 1 { (SPOT as *mut u32).write_volatile(77); SEEN = (SPOT as *const u32).read_volatile(); } DefWindowProcW(w, m, a, b) }
fn faults(dir: &str) {
    let map = || mem::mmap(0, 1 << 16, 3, 0x22, None, 0).unwrap_or(0) as usize;
    let a = map();
    unsafe {
        (a as *mut u32).write_volatile(5);
        yes(a != 0 && (a as *const u32).read_volatile() == 5, "a page appears when it is touched".into());
        // a window procedure that Windows calls from the inside, while CreateWindowEx is at work
        SPOT = map();
        let (inst, name) = (GetModuleHandleW(std::ptr::null()), wide("TinydroidCoba"));
        RegisterClassExW(&WndClass { size: std::mem::size_of::<WndClass>() as u32, style: 0, f: made, cx: 0, wx: 0, inst, icon: 0, cursor: 0, back: 0, menu: 0, name: name.as_ptr(), small: 0 });
        let w = CreateWindowExW(0, name.as_ptr(), name.as_ptr(), 0, 0, 0, 9, 9, 0, 0, inst, 0);
        yes(w != 0 && SEEN == 77, format!("also inside of a call from the window system{}", if w == 0 { format!(" (no window, code {})", GetLastError()) } else { String::new() }));
        DestroyWindow(w);
        // the system does not wait for us: it must say no instead of ending the program
        let p = map();
        let f = std::fs::File::create(format!("{dir}\\coba.bin"));
        let mut n = 0;
        let r = f.as_ref().map_or(0, |f| if WriteFile(f.as_raw_handle() as H, p as *const u8, 4096, &mut n, std::ptr::null_mut()) == 0 { GetLastError() } else { 0 });
        let ok = fs::HostFs::new(dir, &format!("{dir}\\berkas")).open("/data/k", 2 | O_CREAT, 0).is_ok();
        yes(ok && r != 0, format!("the system refuses a page that is not there yet, and nothing breaks (code {r})"));
        // a library may touch what is not there and catch that itself, as drivers of graphics cards do. If it does not, whoever called it for an app does
        use tinydroid_core::a64::trap;
        let (f, g) = (far("kernel32.dll", c"IsBadReadPtr"), GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"RtlCompareMemory".as_ptr() as *const u8) as usize);
        let own = f != 0 && { let f: unsafe extern "system" fn(usize, usize) -> i32 = std::mem::transmute(f); trap::catch(|| f(0x10, 1)) == Some(1) };
        let x = 5u64;
        let ours = g != 0 && { let g: unsafe extern "system" fn(usize, *const u64, usize) -> usize = std::mem::transmute(g); trap::catch(|| g(0x10, &x, 8)).is_none() };
        yes(own && ours, format!("a fault in another library: {}, {}", if own { "it catches it itself" } else { "it does not get it" }, if ours { "or its app gets it" } else { "its app does not get it" }));
    }
}
fn packing(dir: &str) {
    std::env::set_var("TINYDROID_OLD", "0");
    super::page::space();
    crate::cold::start(1);
    const N: usize = 8192;
    let Ok(a) = mem::mmap(0, N * 4096, 3, 0x22, None, 0) else { return yes(false, "room for 32 MB".into()) };
    let a = a as usize;
    // a quarter of it cannot be guessed, but half of that is the same in four pages in a row
    let word = |i: usize, j: usize, seed: u64| { let (i_, seed) = if j % 8 == 0 { (i / 4, 0) } else { (i, seed) }; let mut x = (i_ as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (j as u64) << 7 ^ seed; if j % 4 == 0 { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x } else { (i as u64) << 32 | j as u64 / 16 } };
    let fill = |i: usize, seed: u64| for j in 0..512 { unsafe { ((a + i * 4096) as *mut u64).add(j).write(word(i, j, seed)); } };
    let same = |i: usize, seed: u64| (0..512).all(|j| unsafe { ((a + i * 4096) as *const u64).add(j).read() } == word(i, j, seed));
    let mut seed = vec![0u64; N];
    for i in 0..N { fill(i, 0); }
    let full = super::usage().2;
    let (mut now, mut bad, mut packed, mut small, mut least) = (1u64 << 30, 0, 0, 0, u64::MAX);
    let (mut tp, mut tu) = (0f64, 0f64);
    let mut f = fs::HostFs::new(dir, &format!("{dir}\\berkas"));
    let mut wrote = true;
    for round in 1..=3u64 {
        let t = Instant::now();
        for _ in 0..40 { now += 60_000_000; crate::cold::step(now, 1_000_000_000, 0, true, u64::MAX); }
        tp += t.elapsed().as_secs_f64();
        // and all of it once more, four pages together, as if nobody had asked for it in half a minute
        crate::cold::squeeze(u64::MAX);
        if let Some((k, _, held, _)) = crate::cold::stats() { packed = k[2] / 256; small = held >> 20; }
        least = least.min(super::usage().2);
        // the system reads what is packed right now
        let at = 1000 * round as usize;
        let b = unsafe { std::slice::from_raw_parts((a + at * 4096) as *const u8, 256 * 4096) };
        let mut c = vec![0u8; b.len()];
        wrote &= f.open("/data/padat", 2 | O_CREAT, 0).and_then(|h| { let n = f.write(h, 0, b)?; let m = f.read(h, 0, &mut c)?; f.close(h); Ok(n == b.len() && m == n) }) == Ok(true) && c == b;
        let t = Instant::now();
        for i in 0..N { if !same(i, seed[i]) { bad += 1; } }
        tu += t.elapsed().as_secs_f64();
        for i in (round as usize..N).step_by(3) { seed[i] = round; fill(i, round); }
    }
    let c = crate::cold::stats().map(|x| x.3).unwrap_or_default();
    yes(bad == 0 && wrote && c.packed > 3 * 6000 && c.pressed > 3 * 5000, format!("packing 32 MB three times: {packed} MB into {small} MB, {bad} pages damaged{}", if wrote { "" } else { ", THE FILE IS WRONG" }));
    info(format!("private RAM {}, then {}; packing {:.0} ms, opening {:.0} ms ({} pages)", mb(full), mb(least), tp * 1000., tu * 1000., c.unpacked + c.scanned));
    info(format!("four pages together: {} pages, {} ms", c.pressed, c.pressing / 1000));
    // To Windows a page that is packed looks like one that was never used, and those come sixteen at a time: a new one next to it must leave it alone
    const G: usize = 200;
    let Ok(b) = mem::mmap(0, (G + 1) << 16, 3, 0x22, None, 0) else { return yes(false, "room for 13 MB".into()) };
    let b = (b as usize + 0xffff) & !0xffff;
    let at = |g: usize, k: usize| (b + (g << 16) + k * 4096) as *mut u64;
    for g in 0..G { unsafe { at(g, 9).write_volatile(g as u64 + 1); } }
    let was = crate::cold::stats().map_or(0, |x| x.3.packed);
    for _ in 0..40 { now += 60_000_000; crate::cold::step(now, 1_000_000_000, 0, true, u64::MAX); }
    let packed = crate::cold::stats().map_or(0, |x| x.3.packed) - was;
    let (mut lost, mut old) = (0, 0);
    for g in 0..G {
        unsafe {
            at(g, 2).write_volatile(7);
            if at(g, 9).read_volatile() != g as u64 + 1 { lost += 1; }
            // and what was packed does not come back over what is there now
            at(g, 9).write_volatile(g as u64 + 1000);
            crate::cold::touch(at(g, 9) as usize, 8);
            if at(g, 9).read_volatile() != g as u64 + 1000 || at(g, 2).read_volatile() != 7 { old += 1; }
        }
    }
    yes(lost == 0 && old == 0 && packed >= G as u64, format!("a new page beside a packed one: {packed} packed, {lost} lost what was in them, {old} went back to what was in them before"));
}
/// The same while others are at work: what is locked is packed by a thread that does nothing else, and three more use the pages meanwhile, each of them its own.
/// Once with what an app has mapped and once with blocks of its own, which come back in another way.
fn together(_: &str) {
    const N: usize = 24 << 20;
    crowded("mapped memory", mem::mmap(0, N, 3, 0x22, None, 0).unwrap_or(0) as usize);
    crowded("blocks of the app", tinydroid_core::a64::blok::alloc(N, 16, true).0);
}
fn crowded(what: &str, a: usize) {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};
    const N: usize = 6144;
    static THERE: AtomicUsize = AtomicUsize::new(0);
    static STOP: AtomicUsize = AtomicUsize::new(0);
    static BAD: AtomicU64 = AtomicU64::new(0);
    static USED: AtomicU64 = AtomicU64::new(0);
    if a == 0 { return yes(false, "room for 24 MB".into()); }
    STOP.store(0, SeqCst);
    BAD.store(0, SeqCst);
    USED.store(0, SeqCst);
    crate::cold::aside();
    super::crowd();
    fn word(i: usize, j: usize, seed: u64) -> u64 { let x = (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ seed.wrapping_mul(0xff51_afd7_ed55_8ccd); if j % 4 == 0 { x.rotate_left(j as u32) } else { x >> 40 } }
    let fill = move |i: usize, seed: u64| for j in 0..512 { unsafe { ((a + i * 4096) as *mut u64).add(j).write_volatile(word(i, j, seed)); } };
    let same = move |i: usize, seed: u64| (0..512).all(|j| unsafe { ((a + i * 4096) as *const u64).add(j).read_volatile() } == word(i, j, seed));
    for i in 0..N { fill(i, 0); }
    let mut l = Vec::with_capacity(3);
    let busy = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(2, 4) - 1;
    for k in 1..4usize { l.push(std::thread::spawn(move || {
        super::hand(k);
        let mut seed = vec![0u64; N / 3];
        THERE.fetch_add(1, SeqCst);
        let (mut x, mut n) = (k as u64 * 0x2545_f491_4f6c_dd1d, 0u64);
        let (t, mut part) = (Instant::now(), 0);
        while STOP.load(Relaxed) == 0 {
            x ^= x << 13; x ^= x >> 7; x ^= x << 17;
            // most of the time the same few, as apps do, and now and then any of one quarter, which is another one after a while: the rest is packed until then
            if n & 63 == 0 { part = t.elapsed().as_millis() as usize / 250 % 4; }
            let s = if x & 7 != 0 { (x >> 8) as usize % 64 } else { part * (N / 12) + (x >> 8) as usize % (N / 12) };
            let i = s * 3 + k - 1;
            if !same(i, seed[s]) { BAD.fetch_add(1, Relaxed); }
            if x >> 60 == 0 { seed[s] += 1; fill(i, seed[s]); }
            n += 1;
        }
        USED.fetch_add(n, Relaxed);
        THERE.fetch_sub(1, SeqCst);
        // and then they only keep a processor busy, if there is one for each of them: else this would be about who gets one
        if k > busy { let h = super::HANDS[k].1.swap(0, SeqCst); if h != 0 { unsafe { CloseHandle(h); } } }
        while STOP.load(Relaxed) == 1 { if k > busy { std::thread::sleep(Duration::from_millis(5)); } else { std::hint::spin_loop(); } }
        seed
    }));
        // as long as nobody knows that it is there it may not meet a page that is being filled
        while THERE.load(SeqCst) < k { std::hint::spin_loop(); }
    }
    let was = crate::cold::stats().map(|x| x.3).unwrap_or_default();
    static BASE: AtomicU64 = AtomicU64::new(1 << 40);
    let (base, t) = (BASE.fetch_add(1 << 38, SeqCst), Instant::now());
    // to the packer time goes four times as fast
    let now = || base + 4 * t.elapsed().as_nanos() as u64;
    while t.elapsed() < Duration::from_millis(2500) { crate::cold::step(now(), 125_000_000, 0, false, 4_000_000); std::thread::sleep(Duration::from_millis(1)); }
    STOP.store(1, SeqCst);
    while THERE.load(SeqCst) > 0 { std::thread::yield_now(); }
    let c = crate::cold::stats().map(|x| x.3).unwrap_or_default();
    // how long somebody waits for a page that is packed
    let mut skip = 0;
    let mut wait = || {
        for _ in 0..12 { crate::cold::step(now(), 60_000_000, 0, true, u64::MAX); std::thread::sleep(Duration::from_millis(30)); }
        let was = crate::cold::stats().map_or(0, |x| x.3.unpacked + x.3.scanned + x.3.lent);
        let t = Instant::now();
        for i in (skip..N).step_by(6) { unsafe { ((a + i * 4096) as *const u64).read_volatile(); } if t.elapsed() > Duration::from_secs(1) { break; } }
        let t = t.elapsed();
        skip += 1;
        let n = crate::cold::stats().map_or(0, |x| x.3.unpacked + x.3.scanned + x.3.lent) - was;
        (n, t.as_secs_f64() * 1e6 / n.max(1) as f64)
    };
    let with = wait();
    // and how much of that is only about making them stand still
    let still = || { let t = Instant::now(); let mut n = 0; while n < 400 && t.elapsed() < Duration::from_millis(500) { super::quiet(|| ()); n += 1; } t.elapsed().as_secs_f64() * 1e6 / n as f64 };
    let stop = still();
    STOP.store(2, SeqCst);
    let mut bad = BAD.load(SeqCst);
    for (k, h) in l.into_iter().enumerate() { match h.join() { Ok(seed) => bad += (0..N / 3).filter(|s| !same(s * 3 + k, seed[*s])).count() as u64, Err(_) => bad += 1 } }
    for (_, t) in &super::HANDS[1..4] { let h = t.swap(0, SeqCst); if h != 0 { unsafe { CloseHandle(h); } } }
    let without = wait();
    let (packed, back) = (c.packed - was.packed, c.unpacked + c.lent - was.unpacked - was.lent);
    // (Wine needs milliseconds to stop three threads, Windows a few hundredths of one)
    yes(bad == 0 && packed > 2000 && back > if super::wine() { 100 } else { 1000 }, format!("packing {what} while three other cores use it: {packed} pages packed, {back} opened again, {bad} damaged, used {} times", USED.load(SeqCst)));
    info(format!("opening one page: {:.1} microseconds, {:.1} while {busy} other cores work ({} and {} pages); stopping them: {stop:.1}, and {:.1} if nobody is there", without.1, with.1, without.0, with.0, still()));
}
/// The program's own memory: blocks of all sizes come, grow and go on three threads, and all that time what nobody uses is packed and what is free is given back
fn heap(_: &str) {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};
    static THERE: AtomicUsize = AtomicUsize::new(0);
    static STOP: AtomicUsize = AtomicUsize::new(0);
    static BAD: AtomicU64 = AtomicU64::new(0);
    static MADE: AtomicU64 = AtomicU64::new(0);
    crate::cold::aside();
    super::crowd();
    let mut l = Vec::with_capacity(3);
    for k in 1..4usize {
        l.push(std::thread::spawn(move || {
            super::hand(k);
            THERE.fetch_add(1, SeqCst);
            let mut x = k as u64 * 0x2545_f491_4f6c_dd1d;
            let mut next = move || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
            // the bytes of a block say which one it is
            let of = |v: &Vec<u8>, b: u8| v.iter().all(|y| *y == b);
            let mut v: Vec<(Vec<u8>, u8)> = Vec::new();
            let mut n = 0u64;
            while STOP.load(Relaxed) == 0 {
                let (r, b) = (next(), n as u8 | 1);
                let size = match r % 1000 { 0 => 1_300_000, 1..=9 => 20_000 + (r >> 32) as usize % 200_000, 10..=99 => 1000 + (r >> 32) as usize % 8000, _ => 1 + (r >> 32) as usize % 300 };
                let i = (r >> 16) as usize % 6000;
                if i >= v.len() { v.push((vec![b; size], b)); }
                else if !of(&v[i].0, v[i].1) { BAD.fetch_add(1, Relaxed); v.swap_remove(i); }
                else if r >> 60 < 5 { let w = &mut v[i]; w.0.resize(size, w.1); w.0.shrink_to_fit(); }
                else { v.swap_remove(i); }
                n += 1;
            }
            MADE.fetch_add(n, Relaxed);
            for (b, y) in &v { if !of(b, *y) { BAD.fetch_add(1, Relaxed); } }
            // most of it goes, so that there is something to give back
            v.truncate(500);
            THERE.fetch_sub(1, SeqCst);
            while STOP.load(Relaxed) == 1 { std::hint::spin_loop(); }
        }));
        while THERE.load(SeqCst) < k { std::hint::spin_loop(); }
    }
    let (t, mut n, mut most, mut wrong) = (Instant::now(), 0, 0f64, 0);
    let now = || (1u64 << 42) + 4 * t.elapsed().as_nanos() as u64;
    while t.elapsed() < Duration::from_millis(1500) {
        crate::cold::step(now(), 125_000_000, 0, false, 4_000_000);
        let b = Instant::now();
        super::heap::trim();
        most = most.max(b.elapsed().as_secs_f64() * 1000.);
        n += 1;
        if n % 16 == 0 { wrong += super::heap::proof().2; }
        std::thread::sleep(Duration::from_millis(2));
    }
    STOP.store(1, SeqCst);
    while THERE.load(SeqCst) > 0 { std::thread::yield_now(); }
    super::heap::trim();
    let p = super::heap::proof();
    STOP.store(2, SeqCst);
    let bad = BAD.load(SeqCst) + l.into_iter().map(|h| h.join().is_err() as u64).sum::<u64>();
    for (_, t) in &super::HANDS[1..4] { let h = t.swap(0, SeqCst); if h != 0 { unsafe { CloseHandle(h); } } }
    yes(bad == 0 && wrong + p.2 == 0 && p.1 > 0, format!("the program's own memory: {} blocks by three cores, {bad} damaged, {} pages counted wrongly; {} of {} MB given back", MADE.load(SeqCst), wrong + p.2, p.1 / 256, p.0 / 256));
    info(format!("giving back what is empty: {n} times, {most:.1} ms at most"));
}
fn clock(_: &str) {
    // two looks: the beat goes on, and Windows says when
    let v: Vec<_> = (0..2).map(|_| { std::thread::sleep(Duration::from_millis(40)); super::window::monitor() }).collect();
    info(match v[1] { Some((_, e)) => format!("monitor: {:.2} frames per second according to Windows", 1e9 / e as f64), None => "monitor: Windows does not say how many frames it shows".into() });
    unsafe {
        let mut fine = true;
        let mut h = CreateWaitableTimerExW(0, 0, 2, 0x1f_0003);
        if h == 0 { fine = false; h = CreateWaitableTimerExW(0, 0, 0, 0x1f_0003); }
        let (mut sum, mut most) = (0., 0f64);
        // messages that nobody takes would end every wait at once
        for _ in 0..60 { rest(0); let t = Instant::now(); SetWaitableTimer(h, &-50_000, 0, 0, 0, 0); MsgWaitForMultipleObjectsEx(1, &h, u32::MAX, 0x4ff, 4); let d = t.elapsed().as_secs_f64() * 1000.; sum += d; most = most.max(d); }
        CloseHandle(h);
        yes(sum / 60. > 4. && sum / 60. < 18., format!("a sleep of 5 ms takes {:.1} ms on average, {:.1} ms at most{}", sum / 60., most, if fine { "" } else { " (the clock is coarse)" }));
    }
    let mut v = vec![];
    for _ in 0..3 { let t = Instant::now(); let ok = Command::new(me()).args(["--probe", "@"]).stdin(Stdio::null()).stdout(Stdio::null()).status().is_ok(); v.push(if ok { format!("{}", t.elapsed().as_millis()) } else { "failed".into() }); }
    yes(!v.contains(&"failed".into()), format!("starting a new process: {} ms", v.join(", ")));
}
fn others(_: &str) {
    let n = far("winmm.dll", c"waveOutGetNumDevs");
    let n = if n == 0 { 0 } else { let f: unsafe extern "system" fn() -> u32 = unsafe { std::mem::transmute(n) }; unsafe { f() } };
    if n == 0 { info("sound: there is no device".into()); }
    else {
        // too quiet for anybody to hear
        let quiet = [1i16; 960 * 2];
        // it may take a moment until it is there
        for _ in 0..250 { super::sound::play(&quiet); std::thread::sleep(Duration::from_millis(20)); if super::sound::state().is_none_or(|s| s.0 > 12) { break; } }
        let s = super::sound::state();
        yes(s.map_or(false, |(played, _)| played > 5), format!("sound, devices: {n}, {}", s.map_or("cannot be opened".into(), |(p, w)| format!("{p} pieces played, {w} waiting"))));
        super::sound::stop();
    }
    let ok = unsafe { (0..20).any(|_| { if OpenClipboard(0) != 0 { CloseClipboard(); true } else { Sleep(5); false } }) };
    yes(ok, "the clipboard can be opened".into());
}
/// What signing in needs: something that only this user can open, and a name for addresses that the browser hands to us. Both are gone afterwards.
fn keys(_: &str) {
    let s = super::seal(b"rahasia");
    yes(s.as_ref().is_some_and(|s| !s.windows(7).any(|w| w == b"rahasia") && super::unseal(s).as_deref() == Some(b"rahasia")), "keys of accounts can be sealed for this user of Windows".into());
    let n = ["tinydroid.uji.alamat".to_string()];
    let got = super::link::claim(&n, &["tinydroid.exe".into()]);
    let there = super::link::ours(&n[0]);
    super::link::release(&n);
    yes(got == n && there && !super::link::ours(&n[0]), "an address for the way back from the browser can be registered and removed".into());
}
/// What shows web pages in apps
fn pages(dir: &str) {
    crate::web::home(dir, "en-US", None);
    match crate::web::trial(&format!("{dir}\\halaman")) {
        Ok((exe, v, ms, n)) => { yes(n > 400, format!("Chrome {v} shows a page: {ms} ms")); info(exe); }
        Err(e) if e.is_empty() => info("Chrome is not on this computer, so apps cannot show web pages".into()),
        Err(e) => yes(false, format!("Chrome for web pages: {e}")),
    }
}
pub fn probe(dir: &str) -> i32 {
    if let Some(x) = dir.strip_prefix('@') { return match x.split_once(',') { Some((l, s)) => heir(l, s).is_none() as i32, None => 0 }; }
    let all: [(&str, fn(&str)); 12] = [("sockets", sockets), ("network", network), ("files", files), ("memory", memory), ("pages", faults), ("clock", clock), ("others", others), ("keys", keys), ("web pages", pages), ("packing", packing), ("packing together", together), ("the program's own memory", heap)];
    for (n, f) in all { println!("?|{n}"); f(dir); }
    println!(".");
    0
}
