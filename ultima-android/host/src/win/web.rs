//! The engine for web pages on Windows: the WebView2 runtime, which comes with Edge and is on every Windows 10 and 11. It runs in
//! processes of its own, and shows a page in a window that lies in ours, exactly where the WebView is on the device.
//!
//! What is said is the same as on Linux: the DevTools protocol goes through CallDevToolsProtocolMethod, and its events come back
//! through receivers. Only what WebView2 does better itself is translated here: dialogs, new windows, addresses of apps, keys.
//! Everything is asynchronous and happens on the thread of the window, inside of its messages: calls only put something into the
//! queue that `said` hands out. The order of the functions is that of WebView2.h; nothing of it is needed at build time.
use super::api::*;
use std::collections::VecDeque;

type P = usize;
type R = i32;
/// The address of a function of an interface
unsafe fn slot(p: P, i: usize) -> usize { *(*(p as *const *const usize)).add(i) }
macro_rules! com { ($p:expr, $i:expr $(, $a:expr => $t:ty)*) => {{ let p: P = $p; let g: unsafe extern "system" fn(P $(, $t)*) -> R = std::mem::transmute(slot(p, $i)); g(p $(, $a)*) }} }
#[repr(C)] #[derive(Clone, Copy, PartialEq)] pub struct Guid(u32, u16, u16, [u8; 8]);
const fn guid(a: u32, b: u16, c: u16, d: u64) -> Guid { Guid(a, b, c, d.to_be_bytes()) }
const UNKNOWN: Guid = guid(0, 0, 0, 0xc000_0000_0000_0046);
const OPTIONS: Guid = guid(0x2fde08a8, 0x1e9a, 0x4766, 0x8c05_95a9_ceb9_d1c5);
const ENVIRONMENT: Guid = guid(0x4e8a3389, 0xc9d8, 0x4bd2, 0xb6b5_124f_ee6c_c14d);
const CONTROLLER: Guid = guid(0x6c4819f3, 0xc9b7, 0x4260, 0x8127_c9f5_bde7_f68c);
const ANSWER: Guid = guid(0x5c4889f0, 0x5ef6, 0x4c5a, 0x952c_d8f1_b92d_0574);
const EVENT: Guid = guid(0xe2fda4be, 0x5456, 0x406c, 0xa261_3d45_2138_362c);
const STARTING: Guid = guid(0x9adbe429, 0xf36d, 0x432b, 0x9ddc_f888_1fbd_76e3);
const WINDOW: Guid = guid(0xd4c185fe, 0xc81c, 0x4989, 0x97af_2d3f_a7ab_5651);
const DIALOG: Guid = guid(0xef381bf9, 0xafa8, 0x4e37, 0x91c4_8ac4_8524_bdfb);
const FAILED: Guid = guid(0x79e0aea4, 0x990b, 0x42d9, 0xaa1d_0fcc_2e5b_c7f1);
const KEYS: Guid = guid(0xb29c7e28, 0xfa79, 0x41a8, 0x8e44_6581_1c76_dcb2);
/// ICoreWebView2Controller3 (how many pixels one of the page has), ICoreWebView2_19 (less memory for a page that nobody sees)
const CONTROLLER3: Guid = guid(0xf9614724, 0x5d2b, 0x41dc, 0xaef7_73d6_2b51_543b);
const VIEW19: Guid = guid(0x6921f954, 0x79b0, 0x437f, 0xa997_c858_1189_7c68);
const NO_SUCH: R = 0x8000_4002u32 as R;

#[link(name = "ole32")]
extern "system" { fn CoInitializeEx(r: usize, how: u32) -> R; fn CoTaskMemFree(p: *mut u16); fn CoTaskMemAlloc(n: usize) -> *mut u16; }
#[link(name = "advapi32")]
extern "system" { fn RegGetValueW(k: isize, sub: *const u16, v: *const u16, f: u32, t: *mut u32, d: *mut u16, n: *mut u32) -> i32; }
#[link(name = "kernel32")]
extern "system" { fn CreateJobObjectW(sa: usize, n: usize) -> H; fn SetInformationJobObject(j: H, class: i32, d: *const u64, n: u32) -> i32; fn AssignProcessToJobObject(j: H, p: H) -> i32; }

// ---- objects of ours: somebody to call when something is done or happens ----
#[repr(C)]
struct Hand { table: *const [usize; 4], refs: u32, id: Guid, page: u32, num: u32, name: &'static str, f: unsafe fn(&Hand, usize, usize) }
static HAND: [usize; 4] = [0; 4];
fn table() -> *const [usize; 4] { static T: std::sync::OnceLock<[usize; 4]> = std::sync::OnceLock::new(); let _ = &HAND; T.get_or_init(|| [query as *const () as usize, more as *const () as usize, less as *const () as usize, invoke as *const () as usize]) }
unsafe extern "system" fn query(t: *mut Hand, g: *const Guid, o: *mut usize) -> R { if o.is_null() { return 0x8000_4003u32 as R; } if *g == UNKNOWN || *g == (*t).id { (*t).refs += 1; *o = t as usize; 0 } else { *o = 0; NO_SUCH } }
unsafe extern "system" fn more(t: *mut Hand) -> u32 { (*t).refs += 1; (*t).refs }
unsafe extern "system" fn less(t: *mut Hand) -> u32 { (*t).refs -= 1; let n = (*t).refs; if n == 0 { drop(Box::from_raw(t)); } n }
unsafe extern "system" fn invoke(t: *mut Hand, a: usize, b: usize) -> R { ((*t).f)(&*t, a, b); 0 }
/// It belongs to whoever gets it: give our own hold on it up with `less` once it was handed over.
fn hand(id: Guid, page: u32, num: u32, name: &'static str, f: unsafe fn(&Hand, usize, usize)) -> *mut Hand { Box::into_raw(Box::new(Hand { table: table(), refs: 1, id, page, num, name, f })) }

/// How the runtime is started: it asks for its switches and its language.
#[repr(C)]
struct Options { table: *const [usize; 11], refs: u32, args: Vec<u16>, lang: Vec<u16> }
unsafe extern "system" fn oquery(t: *mut Options, g: *const Guid, o: *mut usize) -> R { if *g == UNKNOWN || *g == OPTIONS { (*t).refs += 1; *o = t as usize; 0 } else { *o = 0; NO_SUCH } }
unsafe extern "system" fn omore(t: *mut Options) -> u32 { (*t).refs += 1; (*t).refs }
unsafe extern "system" fn oless(t: *mut Options) -> u32 { (*t).refs -= 1; let n = (*t).refs; if n == 0 { drop(Box::from_raw(t)); } n }
/// Text for somebody else, who frees it
unsafe fn give(s: &[u16], o: *mut *mut u16) -> R { let p = CoTaskMemAlloc(s.len() * 2); if p.is_null() { return 0x8007_000eu32 as R; } std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len()); *o = p; 0 }
unsafe extern "system" fn oargs(t: *mut Options, o: *mut *mut u16) -> R { give(&(*t).args, o) }
unsafe extern "system" fn olang(t: *mut Options, o: *mut *mut u16) -> R { give(&(*t).lang, o) }
/// The oldest runtime that this works with: that of the first release
unsafe extern "system" fn oversion(_: *mut Options, o: *mut *mut u16) -> R { give(&wide("86.0.616.0"), o) }
unsafe extern "system" fn osign(_: *mut Options, o: *mut i32) -> R { *o = 0; 0 }
unsafe extern "system" fn oput(_: *mut Options, _: usize) -> R { 0 }
fn options(args: &str, lang: &str) -> *mut Options {
    static T: std::sync::OnceLock<[usize; 11]> = std::sync::OnceLock::new();
    let p = oput as *const () as usize;
    let t = T.get_or_init(|| [oquery as *const () as usize, omore as *const () as usize, oless as *const () as usize, oargs as *const () as usize, p, olang as *const () as usize, p, oversion as *const () as usize, p, osign as *const () as usize, p]);
    Box::into_raw(Box::new(Options { table: t, refs: 1, args: wide(args), lang: wide(lang) }))
}

// ---- what there is ----
struct Page { n: u32, wnd: H, ctl: P, ctl3: P, view: P, view19: P, wait: Vec<String>, /* where it lies on the device: all of it, and what is to be seen */ at: Option<(Rect, Rect)>, seen: bool, put: Option<(Rect, Rect, i64)>, dialog: Option<(P, P)>, made: bool }
struct Web { env: P, again: Option<(String, String)>, pages: Vec<Page>, said: VecDeque<(u32, String)>, job: H, pid: u32, version: String }
struct S { data: String, lang: String, proxy: Option<String>, web: Option<Web>, lib: H, com: bool }
static mut S: S = S { data: String::new(), lang: String::new(), proxy: None, web: None, lib: 0, com: false };
#[allow(static_mut_refs)]
fn s() -> &'static mut S { unsafe { &mut S } }
pub fn home(data: &str, lang: &str, proxy: Option<&str>) { let s = s(); s.data = data.into(); s.lang = lang.into(); s.proxy = proxy.map(|p| p.into()); }
fn page(n: u32) -> Option<&'static mut Page> { s().web.as_mut()?.pages.iter_mut().find(|p| p.n == n) }
fn push(n: u32, m: String) { if let Some(w) = &mut s().web { w.said.push_back((n, m)); super::window::wake(); } }
/// One line in tinydroid.log for whatever does not work
fn bad(what: &str, r: R) -> bool { if r < 0 { eprintln!("web: {what}: {:08x}", r as u32); } r < 0 }
/// It cannot go on: Java shows the way out of it.
fn over(why: &str) { eprintln!("web: {why}"); if let Some(w) = &mut s().web { w.said.clear(); } push(0, "{\"method\":\"Tinydroid.gone\",\"params\":{}}".into()); }
unsafe fn text(p: *mut u16) -> String { if p.is_null() { return String::new(); } let s = plain(p); CoTaskMemFree(p); s }
unsafe fn plain(p: *const u16) -> String { if p.is_null() { return String::new(); } let n = (0..).take_while(|i| *p.add(*i) != 0).count(); String::from_utf16_lossy(std::slice::from_raw_parts(p, n)) }
unsafe fn get(p: P, i: usize) -> String { let mut o: *mut u16 = std::ptr::null_mut(); if com!(p, i, &mut o => *mut *mut u16) < 0 { return String::new(); } text(o) }
unsafe fn flag(p: P, i: usize) -> bool { let mut v = 0i32; com!(p, i, &mut v => *mut i32) >= 0 && v != 0 }
unsafe fn cast(p: P, g: &Guid) -> P { let mut o = 0; if com!(p, 0, g => *const Guid, &mut o => *mut usize) < 0 { 0 } else { o } }
unsafe fn free(p: &mut P) { let p = std::mem::take(p); if p != 0 { com!(p, 2); } }
unsafe fn hold(p: P) -> P { com!(p, 1); p }
/// As JSON has it
fn quote(s: &str) -> String { let mut o = String::from("\""); for c in s.chars() { match c { '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c) } } o.push('"'); o }

/// Where the runtime is: the folder of its version. TINYDROID_WEBVIEW2 names another one, and an empty one there means none.
fn find() -> Option<String> {
    if let Ok(d) = std::env::var("TINYDROID_WEBVIEW2") { return Some(d).filter(|d| !d.is_empty()); }
    let dll = |d: &str| { let p = lib(d); std::fs::metadata(&p).is_ok() };
    let id = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let get = |root: isize, sub: &str, v: &str| -> Option<String> { let mut b = vec![0u16; 1024]; let mut n = 2048u32; if unsafe { RegGetValueW(root, wide(sub).as_ptr(), wide(v).as_ptr(), 2, std::ptr::null_mut(), b.as_mut_ptr(), &mut n) } != 0 { return None; } let s = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]); if s.is_empty() { None } else { Some(s) } };
    const MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const USER: isize = 0x8000_0001u32 as i32 as isize;
    for r in [MACHINE, USER] { for k in ["SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate", "SOFTWARE\\Microsoft\\EdgeUpdate"] {
        if let Some(d) = get(r, &format!("{k}\\ClientState\\{id}"), "EBWebView").filter(|d| dll(d)) { return Some(d); }
        if let (Some(d), Some(v)) = (get(r, &format!("{k}\\Clients\\{id}"), "location"), get(r, &format!("{k}\\Clients\\{id}"), "pv")) { let d = format!("{d}\\{v}"); if dll(&d) { return Some(d); } }
    } }
    None
}
fn lib(d: &str) -> String { format!("{}\\EBWebView\\x64\\EmbeddedBrowserWebView.dll", d.trim_end_matches('\\')) }
/// Nothing that goes on in the background, no cache to speak of. What keeps pages in their place stays as it is.
const THRIFT: &str = "--disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --disable-extensions --disable-default-apps --no-first-run --renderer-process-limit=1 --enable-low-end-device-mode --disk-cache-size=1048576 --media-cache-size=1048576 --disable-gpu-shader-disk-cache --overscroll-history-navigation=0 --disable-features=BackForwardCache,OverscrollHistoryNavigation,SpareRendererForSitePerProcess,Translate,OptimizationHints,MediaRouter,AutofillServerCommunication,msWebOOUI,msPdfOOUI";
fn start(dir: &str) -> bool {
    let t = s();
    // it needs a window with messages
    if super::window::handle() == 0 { eprintln!("web: pages need the window of Tinydroid"); return false; }
    let Some(d) = find() else { eprintln!("web: the WebView2 runtime is not on this computer"); return false };
    unsafe {
        if !t.com { let r = CoInitializeEx(0, 2 | 4); if bad("CoInitializeEx", r) { return false; } t.com = true; }
        if t.lib == 0 { let p = lib(&d); t.lib = LoadLibraryExW(wide(&p).as_ptr(), 0, 8); if t.lib == 0 { eprintln!("web: {p}: error {}", GetLastError()); return false; } }
    }
    let mut args = String::from(THRIFT);
    match t.proxy.as_deref() { Some("") => args.push_str(" --no-proxy-server --host-resolver-rules=\"MAP * ~NOTFOUND\""), Some(p) => args.push_str(&format!(" --proxy-server={}", p.trim_end_matches('/'))), None => {} }
    let _ = std::fs::create_dir_all(dir);
    let version = d.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_string();
    eprintln!("web: WebView2 {version} is the engine for pages");
    t.web = Some(Web { env: 0, again: Some((dir.into(), args)), pages: vec![], said: VecDeque::new(), job: 0, pid: 0, version });
    if environment(true) { return true; }
    t.web = None;
    false
}
/// Ask for it: with our switches, and if it does not want those, without.
fn environment(with: bool) -> bool {
    let t = s();
    let Some(w) = &mut t.web else { return false };
    let Some((dir, args)) = (if with { w.again.clone() } else { w.again.take() }) else { return false };
    unsafe {
        let f = GetProcAddress(t.lib, c"CreateWebViewEnvironmentWithOptionsInternal".as_ptr() as *const u8);
        if f == 0 { eprintln!("web: this runtime has another way in"); return false; }
        // (check that this is allowed, kind of runtime: 0 installed, folder, options, who hears about it)
        let f: unsafe extern "system" fn(bool, i32, *const u16, *mut Options, *mut Hand) -> R = std::mem::transmute(f);
        let o = if with { options(&args, &t.lang) } else { std::ptr::null_mut() };
        let h = hand(ENVIRONMENT, 0, with as u32, "", environment_there);
        let r = f(true, 0, wide(&dir).as_ptr(), o, h);
        less(h);
        if !o.is_null() { oless(o); }
        if bad("CreateWebViewEnvironmentWithOptionsInternal", r) { return with && environment(false); }
    }
    true
}
unsafe fn environment_there(h: &Hand, r: usize, env: usize) {
    if s().web.is_none() { return; }
    if bad("environment", r as R) || env == 0 { if h.num == 0 || !environment(false) { over("the engine did not start"); } return; }
    let Some(w) = &mut s().web else { return };
    w.env = hold(env);
    w.again = None;
    let v = get(env, 5);
    if let Some(v) = v.split(' ').next().filter(|v| !v.is_empty()) { w.version = v.into(); }
    for n in w.pages.iter().map(|p| p.n).collect::<Vec<_>>() { controller(n); }
}
const CLASS: &str = "TinydroidHalaman";
unsafe extern "system" fn message(w: H, m: u32, a: usize, b: isize) -> isize { if m == 0x14 { return 1; } DefWindowProcW(w, m, a, b) }
fn controller(n: u32) {
    let env = s().web.as_ref().map_or(0, |w| w.env);
    let Some(p) = page(n) else { return };
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let name = wide(CLASS);
        let c = WndClass { size: std::mem::size_of::<WndClass>() as u32, style: 0, f: message, cx: 0, wx: 0, inst, icon: 0, cursor: LoadCursorW(0, 32512), back: 0, menu: 0, name: name.as_ptr(), small: 0 };
        RegisterClassExW(&c);
        // a child that leaves others alone; it shows itself once it has a place
        p.wnd = CreateWindowExW(0, name.as_ptr(), std::ptr::null(), 0x4600_0000, 0, 0, 16, 16, super::window::handle(), 0, inst, 0);
        if p.wnd == 0 { over(&format!("no window for the page: error {}", GetLastError())); return; }
        let h = hand(CONTROLLER, n, 0, "", controller_there);
        let r = com!(env, 3, p.wnd => H, h => *mut Hand);
        less(h);
        if bad("CreateCoreWebView2Controller", r) { over("the engine did not make a page"); }
    }
}
/// Events of the protocol that somebody wants to hear
const EVENTS: [&str; 12] = ["Fetch.requestPaused", "Page.frameNavigated", "Page.navigatedWithinDocument", "Page.frameStartedLoading", "Page.frameStoppedLoading", "Page.domContentEventFired", "Page.loadEventFired", "Page.fileChooserOpened", "Runtime.bindingCalled", "Runtime.consoleAPICalled", "Inspector.targetCrashed", "Page.javascriptDialogClosed"];
unsafe fn controller_there(h: &Hand, r: usize, ctl: usize) {
    let Some(p) = page(h.page) else { if ctl != 0 && r as R >= 0 { com!(ctl, 24); } return };
    if bad("controller", r as R) || ctl == 0 { over("the engine did not make a page"); return; }
    let n = p.n;
    p.ctl = hold(ctl);
    p.ctl3 = cast(ctl, &CONTROLLER3);
    let mut v = 0;
    if bad("get_CoreWebView2", com!(ctl, 25, &mut v => *mut usize)) || v == 0 { over("the engine did not make a page"); return; }
    p.view = v;
    p.view19 = cast(v, &VIEW19);
    let mut set = 0;
    if com!(v, 3, &mut set => *mut usize) >= 0 && set != 0 {
        // messages for hosts, its own dialogs, status bar, tools, menus, objects of the host, zoom: we do that ourselves or nobody does
        for i in [6, 8, 10, 12, 14, 16, 18] { bad("settings", com!(set, i, 0 => i32)); }
        com!(set, 2);
    }
    let mut k = 0i64;
    for (i, id, name, f) in [(7, STARTING, "navigation", starting as unsafe fn(&Hand, usize, usize)), (17, STARTING, "frame", starting), (21, DIALOG, "dialogs", dialog), (25, FAILED, "failures", fallen), (44, WINDOW, "windows", another)] { let h = hand(id, n, 0, name, f); bad(name, com!(v, i, h => *mut Hand, &mut k => *mut i64)); less(h); }
    let h = hand(KEYS, n, 0, "keys", key);
    bad("keys", com!(ctl, 19, h => *mut Hand, &mut k => *mut i64));
    less(h);
    for e in EVENTS {
        let mut q = 0;
        if bad(e, com!(v, 42, wide(e).as_ptr() => *const u16, &mut q => *mut usize)) || q == 0 { continue; }
        let h = hand(EVENT, n, 0, e, event);
        bad(e, com!(q, 3, h => *mut Hand, &mut k => *mut i64));
        less(h);
        com!(q, 2);
    }
    if p.ctl3 != 0 { bad("scale", com!(p.ctl3, 31, 0 => i32)); }
    let Some(w) = &mut s().web else { return };
    if w.job == 0 {
        // it goes when we go, whatever happens to us
        let mut pid = 0u32;
        com!(v, 37, &mut pid => *mut u32);
        w.pid = pid;
        w.job = CreateJobObjectW(0, 0);
        let mut l = [0u64; 18];
        l[2] = 0x2000;
        SetInformationJobObject(w.job, 9, l.as_ptr(), 144);
        let q = OpenProcess(0x101, 0, pid);
        if q != 0 { AssignProcessToJobObject(w.job, q); CloseHandle(q); }
    }
    p.made = true;
    push(n, format!("{{\"method\":\"Tinydroid.ready\",\"params\":{{\"version\":{}}}}}", quote(&w.version)));
    for m in std::mem::take(&mut p.wait) { send(n, &m); }
    place(n);
}
unsafe fn event(h: &Hand, _: usize, args: usize) { let j = get(args, 3); push(h.page, format!("{{\"method\":\"{}\",\"params\":{}}}", h.name, if j.is_empty() { "{}" } else { &j })); }
unsafe fn answer(h: &Hand, r: usize, j: usize) {
    let j = plain(j as *const u16);
    push(h.page, if r as R >= 0 { format!("{{\"id\":{},\"result\":{}}}", h.num, if j.is_empty() { "{}" } else { &j }) } else { format!("{{\"id\":{},\"error\":{{\"code\":{},\"message\":{}}}}}", h.num, r as R, quote(&j)) });
}
/// Is this an address that belongs to an app? The engine would ask Windows for a program.
fn foreign(u: &str) -> bool { let k = u.split(':').next().unwrap_or("").to_ascii_lowercase(); !matches!(k.as_str(), "http" | "https" | "file" | "data" | "about" | "blob" | "javascript" | "edge" | "chrome" | "chrome-error" | "") }
/// This has to be answered at once. Whether an app wants to go somewhere itself is asked later, when the page is fetched (Fetch.requestPaused).
unsafe fn starting(h: &Hand, _: usize, a: usize) {
    let u = get(a, 3);
    if !foreign(&u) { return; }
    com!(a, 8, 1 => i32);
    push(h.page, format!("{{\"method\":\"Page.frameRequestedNavigation\",\"params\":{{\"url\":{},\"reason\":\"{}\",\"main\":{}}}}}", quote(&u), if flag(a, 4) { "anchorClick" } else { "scriptInitiated" }, h.name == "navigation"));
}
unsafe fn another(h: &Hand, _: usize, a: usize) {
    com!(a, 6, 1 => i32);
    push(h.page, format!("{{\"method\":\"Page.windowOpen\",\"params\":{{\"url\":{},\"userGesture\":{}}}}}", quote(&get(a, 3)), flag(a, 8)));
}
/// The page waits for an answer: it gets that when Java has one.
unsafe fn dialog(h: &Hand, _: usize, a: usize) {
    let (mut kind, mut d) = (0i32, 0usize);
    com!(a, 4, &mut kind => *mut i32);
    if bad("dialog", com!(a, 10, &mut d => *mut usize)) || d == 0 { return; }
    let Some(p) = page(h.page) else { com!(d, 3); com!(d, 2); return };
    if let Some((a, d)) = p.dialog.take() { com!(d, 3); com!(d, 2); com!(a, 2); }
    p.dialog = Some((hold(a), d));
    push(h.page, format!("{{\"method\":\"Page.javascriptDialogOpening\",\"params\":{{\"url\":{},\"type\":\"{}\",\"message\":{},\"defaultPrompt\":{}}}}}", quote(&get(a, 3)), ["alert", "confirm", "prompt", "beforeunload"][kind.clamp(0, 3) as usize], quote(&get(a, 5)), quote(&get(a, 7))));
}
unsafe fn fallen(h: &Hand, _: usize, a: usize) {
    let mut kind = 0i32;
    com!(a, 3, &mut kind => *mut i32);
    eprintln!("web: a process of the engine has ended ({kind})");
    // the browser itself, the one of the page, one that does not answer, others that come back by themselves
    match kind { 0 => over("the engine has ended"), 1 => push(h.page, "{\"method\":\"Inspector.targetCrashed\",\"params\":{}}".into()), _ => {} }
}
/// Keys that are for the device or for the window, and not for the page
unsafe fn key(_: &Hand, _: usize, a: usize) {
    let (mut kind, mut k, mut l) = (0i32, 0u32, 0i32);
    com!(a, 3, &mut kind => *mut i32);
    com!(a, 4, &mut k => *mut u32);
    com!(a, 5, &mut l => *mut i32);
    if !matches!(k, 0x1b | 0x79 | 0x7a) && !(k == 0x52 && GetKeyState(0x11) < 0) { return; }
    com!(a, 8, 1 => i32);
    PostMessageW(super::window::handle(), match kind { 0 => 0x100, 1 => 0x101, 2 => 0x104, _ => 0x105 }, k as usize, l as isize);
}
/// The rest of a message after a name in it
fn after<'a>(m: &'a str, k: &str) -> Option<&'a str> { m.find(k).map(|i| &m[i + k.len()..]) }
/// {"id":N,"method":"..","params":{..}}, always in this order (WebEngine.say)
fn send(n: u32, m: &str) {
    let Some(p) = page(n) else { return };
    if p.view == 0 { p.wait.push(m.into()); return; }
    let id = after(m, "\"id\":").and_then(|x| x.split(',').next()).and_then(|x| x.parse().ok()).unwrap_or(0);
    let method = after(m, "\"method\":\"").and_then(|x| x.split('"').next()).unwrap_or("");
    let params = after(m, "\"params\":").and_then(|x| x.strip_suffix('}')).unwrap_or("{}");
    unsafe {
        if method == "Page.handleJavaScriptDialog" {
            let Some((a, d)) = p.dialog.take() else { return };
            if params.contains("\"accept\":true") { if let Some(t) = after(params, "\"promptText\":\"") { com!(a, 9, wide(&unquote(t)).as_ptr() => *const u16); } com!(a, 6); }
            com!(d, 3);
            com!(d, 2);
            com!(a, 2);
            return;
        }
        let h = hand(ANSWER, n, id, "", answer);
        let r = com!(p.view, 36, wide(method).as_ptr() => *const u16, wide(params).as_ptr() => *const u16, h => *mut Hand);
        less(h);
        if bad(method, r) { push(n, format!("{{\"id\":{id},\"error\":{{\"code\":{r},\"message\":\"\"}}}}")); }
    }
}
/// Text as it was before it got into JSON, up to its closing quote
fn unquote(s: &str) -> String {
    let mut o: Vec<u16> = vec![];
    let mut c = s.chars();
    while let Some(x) = c.next() {
        match x { '"' => break, '\\' => match c.next() { Some('n') => o.push(10), Some('r') => o.push(13), Some('t') => o.push(9), Some('b') => o.push(8), Some('f') => o.push(12), Some('u') => { let h: String = c.by_ref().take(4).collect(); o.push(u16::from_str_radix(&h, 16).unwrap_or(0xfffd)); } Some(x) => o.extend_from_slice(x.encode_utf16(&mut [0; 2])), None => break }, x => o.extend_from_slice(x.encode_utf16(&mut [0; 2])) }
    }
    String::from_utf16_lossy(&o)
}
/// Put the window of a page where it is on the device now. The window of the program may have another size than the device.
fn place(n: u32) {
    let Some(p) = page(n) else { return };
    if p.ctl == 0 { return; }
    let (Some((_, at)), dev) = (super::window::place(), super::window::device()) else { return };
    unsafe {
        let Some((all, part)) = p.at.filter(|_| p.seen) else {
            if p.put.take().is_some() { ShowWindow(p.wnd, 0); com!(p.ctl, 4, 0 => i32); if p.view19 != 0 { com!(p.view19, 120, 1 => i32); } }
            return;
        };
        let k = (at.r - at.l) as f64 / dev.0.max(1) as f64;
        let x = |v: i32| at.l + (v as f64 * k).round() as i32;
        let y = |v: i32| at.t + (v as f64 * k).round() as i32;
        let (part, all) = (Rect { l: x(part.l), t: y(part.t), r: x(part.r), b: y(part.b) }, Rect { l: x(all.l), t: y(all.t), r: x(all.r), b: y(all.b) });
        // of what is cut off the page knows nothing
        let bounds = Rect { l: all.l - part.l, t: all.t - part.t, r: all.r - part.l, b: all.b - part.t };
        let scale = (k * dev.2 as f64 / 160. * 1000.).round() as i64;
        let old = p.put.replace((part, bounds, scale));
        if old == p.put { return; }
        if old.map_or(true, |o| o.2 != scale) && p.ctl3 != 0 { bad("scale", com!(p.ctl3, 29, scale as f64 / 1000. => f64)); }
        SetWindowPos(p.wnd, 0, part.l, part.t, part.r - part.l, part.b - part.t, 0x10 | if old.is_none() { 0 } else { 4 });
        if old.map_or(true, |o| o.1 != bounds) { bad("place", com!(p.ctl, 6, bounds => Rect)); }
        if old.is_none() { if p.view19 != 0 { com!(p.view19, 120, 0 => i32); } ShowWindow(p.wnd, 8); bad("visible", com!(p.ctl, 4, 1 => i32)); } else { com!(p.ctl, 23); }
    }
}
fn shut(n: u32) {
    let Some(w) = &mut s().web else { return };
    let Some(i) = w.pages.iter().position(|p| p.n == n) else { return };
    let mut p = w.pages.swap_remove(i);
    unsafe {
        if let Some((a, d)) = p.dialog.take() { com!(d, 3); com!(d, 2); com!(a, 2); }
        if p.ctl != 0 { bad("close", com!(p.ctl, 24)); }
        for q in [&mut p.view19, &mut p.view, &mut p.ctl3, &mut p.ctl] { free(q); }
        if p.wnd != 0 { DestroyWindow(p.wnd); }
    }
}
/// See unix/web.rs. Here pages are windows of their own ("own"), and have a place: N, left, top, right, bottom of all of it and then of what is seen, 1 if it is.
pub fn tell(c: &str) -> bool {
    let (k, v) = c.split_once(' ').unwrap_or((c, ""));
    let (n, m) = v.split_once(' ').unwrap_or((v, ""));
    let n = n.parse().unwrap_or(0);
    let t = s();
    match k {
        "there" => return super::window::handle() != 0 && find().is_some(),
        "own" => return true,
        "open" => { if t.web.is_some() { return true; } let d = std::path::absolute(format!("{}{m}", t.data)).map_or(String::new(), |p| p.to_string_lossy().replace('/', "\\")); return start(&d); }
        "quit" => { if let Some(w) = &t.web { for n in w.pages.iter().map(|p| p.n).collect::<Vec<_>>() { shut(n); } } if let Some(mut w) = t.web.take() { unsafe { free(&mut w.env); } /* it saves what pages have stored: the job is only for when we fall */ if w.job != 0 { let mut l = [0u64; 18]; l[2] = 0; unsafe { SetInformationJobObject(w.job, 9, l.as_ptr(), 144); CloseHandle(w.job); } } } }
        _ if t.web.is_none() => return false,
        "page" => { let w = t.web.as_mut().unwrap(); w.pages.push(Page { n, wnd: 0, ctl: 0, ctl3: 0, view: 0, view19: 0, wait: vec![], at: None, seen: false, put: None, dialog: None, made: false }); if w.env != 0 { controller(n); } }
        "send" => if m.contains("\"tinydroid:\\/") { let d = std::path::absolute(&t.data).map_or(t.data.clone(), |p| p.to_string_lossy().into_owned()); send(n, &m.replace("\"tinydroid:\\/", &format!("\"{}/", d.replace('\\', "\\\\")))); } else { send(n, m) },
        "place" => { let v: Vec<i32> = m.split(' ').filter_map(|x| x.parse().ok()).collect(); if let (Some(p), Ok([l, t, r, b, pl, pt, pr, pb, seen])) = (page(n), <[i32; 9]>::try_from(v)) { p.at = Some((Rect { l, t, r, b }, Rect { l: pl, t: pt, r: pr, b: pb })); p.seen = seen != 0 && pr > pl && pb > pt; } place(n); }
        "shut" => shut(n),
        _ => return false,
    }
    true
}
pub fn said() -> Option<(u32, String)> {
    let w = s().web.as_mut()?;
    // the window may have moved in between: another size, turned, the whole monitor
    for n in w.pages.iter().filter(|p| p.put.is_some()).map(|p| p.n).collect::<Vec<_>>() { place(n); }
    let m = w.said.pop_front()?;
    if m.0 == 0 { tell("quit"); }
    Some(m)
}
pub fn end() { tell("quit"); }
/// Private memory of the browser's processes in KiB
pub fn kb() -> u64 {
    let Some(w) = &s().web else { return 0 };
    if w.pid == 0 { return 0; }
    unsafe {
        let l = CreateToolhelp32Snapshot(2, 0);
        if l == BAD { return 0; }
        let mut e: Program = std::mem::zeroed();
        e.size = std::mem::size_of::<Program>() as u32;
        let mut all = vec![];
        let mut more = Process32FirstW(l, &mut e);
        while more != 0 { all.push((e.pid, e.parent)); more = Process32NextW(l, &mut e); }
        CloseHandle(l);
        let mut mine = vec![w.pid];
        let mut i = 0;
        while i < mine.len() { let p = mine[i]; let v: Vec<u32> = all.iter().filter(|x| x.1 == p && !mine.contains(&x.0)).map(|x| x.0).collect(); mine.extend(v); i += 1; }
        mine.iter().map(|p| { let h = OpenProcess(0x1000, 0, *p); if h == 0 { return 0; } let mut c = Counters::default(); c.cb = 80; let r = K32GetProcessMemoryInfo(h, &mut c, 80); CloseHandle(h); if r == 0 { 0 } else { c.private as u64 >> 10 } }).sum()
    }
}
