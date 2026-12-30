//! The engine for web pages: Chrome or Chromium of this computer without a window, spoken to through a pipe (descriptors 3
//! and 4 of its own, messages in JSON with a zero byte after each). It lives as long as somebody looks at a page. When this
//! process ends, however that happens, the pipe closes and the browser goes, too. Where it is and how the pipes are made
//! differs between systems: os::browser.
//!
//! It has a folder of its own for each app, so it has nothing to do with the browser that somebody uses on this computer. Its
//! protection stays as it is: each site in a process of its own that may do nothing, certificates are checked.
use crate::os::browser::{self, Proc};

struct Page { n: u32, target: String, session: String, /* said before it was there */ wait: Vec<String> }
struct Web { proc: Option<Proc>, buf: Vec<u8>, seen: usize, at: usize, out: Vec<u8>, pages: Vec<Page>, first: Option<String>, made: Vec<(u32, u32, u8)>, id: u32, version: String, gone: bool, up: bool }
struct S { data: String, lang: String, proxy: Option<String>, web: Option<Web>, old: Option<Proc> }
static mut S: S = S { data: String::new(), lang: String::new(), proxy: None, web: None, old: None };
#[allow(static_mut_refs)]
fn s() -> &'static mut S { unsafe { &mut S } }
/// Where the device keeps its files, its language, and how to reach the network ("": not at all)
pub fn home(data: &str, lang: &str, proxy: Option<&str>) {
    #[cfg(windows)]
    if edge() { return crate::os::web::home(data, lang, proxy); }
    let s = s();
    (s.data, s.lang, s.proxy) = (data.into(), lang.into(), proxy.map(|p| p.into()));
}
/// On Windows Edge (WebView2) can show pages, too: only for whoever asks for it with TINYDROID_BROWSER=edge.
#[cfg(windows)]
fn edge() -> bool { static E: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *E.get_or_init(|| std::env::var("TINYDROID_BROWSER").is_ok_and(|b| b.eq_ignore_ascii_case("edge"))) }

/// What makes it small: no processes for graphics and none in reserve, one for all pages of a site, nothing that goes on in the background,
/// hardly a cache on the disk. Nothing of what keeps pages in their place is switched off.
const THRIFT: &[&str] = &["--headless=new", "--remote-debugging-pipe", "--no-first-run", "--no-default-browser-check", "--in-process-gpu", "--disable-gpu", "--renderer-process-limit=1", "--enable-low-end-device-mode",
    "--disable-extensions", "--disable-default-apps", "--disable-component-extensions-with-background-pages", "--disable-background-networking", "--disable-component-update", "--disable-domain-reliability", "--disable-breakpad", "--disable-sync", "--disable-client-side-phishing-detection", "--metrics-recording-only", "--no-pings",
    "--disk-cache-size=1048576", "--media-cache-size=1048576", "--disable-gpu-shader-disk-cache", "--hide-scrollbars", /* a finger that goes to the right is no wish to go back */ "--overscroll-history-navigation=0", /* a finger that comes just after the first picture counts */ "--allow-pre-commit-input", "--password-store=basic", "--use-mock-keychain", "--disable-notifications"];
const OFF: &str = "--disable-features=BackForwardCache,OverscrollHistoryNavigation,SpareRendererForSitePerProcess,Translate,OptimizationHints,OptimizationGuideModelDownloading,MediaRouter,DialMediaRouteProvider,AutofillServerCommunication,InterestFeedContentSuggestions,CertificateTransparencyComponentUpdater,OptimizationTargetPrediction,GlobalMediaControls,AudioServiceOutOfProcess";
fn start(dir: &str, scale: &str) -> Result<Web, String> {
    let exe = browser::find().ok_or("no browser here: Chrome or Chromium would do (TINYDROID_BROWSER=/path/to/it)")?;
    let t = s();
    // the one before it has the same folder: it has to be gone
    if let Some(mut c) = t.old.take() { c.finish(2000); }
    std::fs::create_dir_all(dir).map_err(|e| format!("{dir}: {e}"))?;
    // Its own questions (keep this password? this address?) would wait for ever in a window that nobody sees, and nothing gets to the
    // page meanwhile. No passwords are kept.
    let prefs = format!("{dir}/Default/Preferences");
    if std::fs::metadata(&prefs).is_err() { let _ = std::fs::create_dir_all(format!("{dir}/Default")); let _ = std::fs::write(&prefs, "{\"credentials_enable_service\":false,\"credentials_enable_autosignin\":false,\"profile\":{\"password_manager_enabled\":false,\"password_manager_leak_detection\":false},\"autofill\":{\"profile_enabled\":false,\"credit_card_enabled\":false},\"translate\":{\"enabled\":false}}"); }
    let mut a: Vec<String> = THRIFT.iter().map(|x| x.to_string()).collect();
    a.push(format!("{OFF}{}", browser::OFF));
    browser::more(&mut a);
    a.extend([format!("--user-data-dir={dir}"), format!("--lang={}", t.lang), format!("--force-device-scale-factor={scale}")]);
    match t.proxy.as_deref() {
        // without network for apps there is none for their pages
        Some("") => a.extend(["--no-proxy-server".into(), "--host-resolver-rules=MAP * ~NOTFOUND".into()]),
        Some(p) => a.push(format!("--proxy-server={}", p.trim_end_matches('/'))),
        // the computer, as apps call it (net.rs)
        None => a.push("--host-resolver-rules=MAP 10.0.2.2 127.0.0.1".into()),
    }
    a.push("about:blank".into());
    let p = Proc::start(&exe, &a)?;
    eprintln!("web: {exe} is the engine for pages");
    let mut x = Web { proc: Some(p), buf: vec![], seen: 0, at: 0, out: vec![], pages: vec![], first: None, made: vec![], id: 1_000_000_000, version: String::new(), gone: false, up: false };
    x.own(0, 0, "Browser.getVersion", "{}");
    x.own(0, 1, "Target.setDiscoverTargets", "{\"discover\":true}");
    x.own(0, 2, "Target.getTargets", "{}");
    Ok(x)
}
/// The value of a field, for those that are plain text
fn text<'a>(m: &'a str, k: &str) -> Option<&'a str> { let i = m.find(&format!("\"{k}\":\""))? + k.len() + 4; m[i..].split('"').next() }
impl Web {
    /// Something that Java need not know about: for page `n`, and which step it is
    fn own(&mut self, n: u32, step: u8, method: &str, params: &str) { self.id += 1; self.made.push((self.id, n, step)); let m = format!("{{\"id\":{},\"method\":\"{method}\",\"params\":{params}}}", self.id); self.put(&m); }
    fn put(&mut self, m: &str) { self.out.extend_from_slice(m.as_bytes()); self.out.push(0); self.flush(); }
    fn flush(&mut self) {
        let Some(p) = &mut self.proc else { return };
        let mut n = 0;
        while n < self.out.len() { let k = p.write(&self.out[n..]); if k == 0 { break; } n += k; }
        self.out.drain(..n);
        if self.out.is_empty() { self.out.shrink_to(64 << 10); }
    }
    fn page(&mut self, n: u32) -> Option<&mut Page> { self.pages.iter_mut().find(|p| p.n == n) }
    fn send(&mut self, n: u32, m: &str) {
        let Some(p) = self.page(n) else { return };
        if p.session.is_empty() { p.wait.push(m.into()); return; }
        let m = format!("{},\"sessionId\":\"{}\"}}", m.trim_end().strip_suffix('}').unwrap_or(m), p.session);
        self.put(&m);
    }
    /// A page for `n`: the one that has been there from the start, or a new one. Each has a window: of several in one, only one would be drawn.
    fn add(&mut self, n: u32) {
        self.pages.push(Page { n, target: String::new(), session: String::new(), wait: vec![] });
        if self.up { self.give(n); }
    }
    fn give(&mut self, n: u32) { match self.first.take() { Some(t) => self.attach(n, &t), None => self.own(n, 3, "Target.createTarget", "{\"url\":\"about:blank\",\"newWindow\":true}") } }
    fn attach(&mut self, n: u32, t: &str) { if let Some(p) = self.page(n) { p.target = t.into(); } self.own(n, 4, "Target.attachToTarget", &format!("{{\"targetId\":\"{t}\",\"flatten\":true}}")); }
    /// Read what there is.
    fn fill(&mut self) {
        if self.gone { return; }
        if self.at > 0 { self.buf.drain(..self.at); self.seen -= self.at; self.at = 0; }
        if let Some(p) = &mut self.proc { if !p.read(&mut self.buf, 4 << 20) { self.gone = true; } }
    }
    fn next(&mut self) -> Option<(u32, String)> {
        if !self.out.is_empty() { self.flush(); }
        let mut filled = false;
        loop {
            let Some(e) = self.buf[self.seen..].iter().position(|c| *c == 0).map(|i| self.seen + i) else {
                self.seen = self.buf.len();
                if !filled { filled = true; self.fill(); continue; }
                if self.at == self.buf.len() && self.buf.capacity() > 256 << 10 { (self.buf, self.at, self.seen) = (vec![], 0, 0); }
                return if self.gone { Some((0, "{\"method\":\"Tinydroid.gone\",\"params\":{}}".into())) } else { None };
            };
            let m = String::from_utf8_lossy(&self.buf[self.at..e]).into_owned();
            self.at = e + 1;
            self.seen = self.at;
            if let Some(x) = self.sort(m) { return Some(x); }
        }
    }
    /// Whom does it concern?
    fn sort(&mut self, m: String) -> Option<(u32, String)> {
        if let Some(id) = m.strip_prefix("{\"id\":").and_then(|x| x.split(|c: char| !c.is_ascii_digit()).next()).and_then(|x| x.parse::<u32>().ok()) {
            if let Some(i) = self.made.iter().position(|x| x.0 == id) { let (_, n, step) = self.made.swap_remove(i); return self.done(n, step, &m); }
        }
        if let Some(i) = m.rfind("\"sessionId\":\"") {
            let k = &m[i + 13..];
            let k = &k[..k.find('"').unwrap_or(0)];
            let n = self.pages.iter().find(|p| p.session == k).map(|p| p.n)?;
            return Some((n, m));
        }
        // a window that a page has opened: the page that asked for it has been told (Page.windowOpen), nobody sees this one
        if m.starts_with("{\"method\":\"Target.targetCreated\"") && m.contains("\"openerId\":\"") && m.contains("\"type\":\"page\"") { if let Some(t) = text(&m, "targetId") { let p = format!("{{\"targetId\":\"{t}\"}}"); self.own(0, 1, "Target.closeTarget", &p); } }
        None
    }
    fn done(&mut self, n: u32, step: u8, m: &str) -> Option<(u32, String)> {
        match step {
            0 => { self.version = text(m, "product").and_then(|p| p.split('/').nth(1)).unwrap_or("").into(); None }
            2 => {
                self.first = m.split("{\"targetId\":\"").skip(1).find(|t| t.contains("\"type\":\"page\"")).and_then(|t| t.split('"').next()).map(|t| t.to_string());
                self.up = true;
                for n in self.pages.iter().map(|p| p.n).collect::<Vec<_>>() { self.give(n); }
                None
            }
            3 => { let t = text(m, "targetId")?.to_string(); self.attach(n, &t); None }
            4 => {
                let k = text(m, "sessionId").unwrap_or("").to_string();
                let w = match self.page(n) { Some(p) if !k.is_empty() => { p.session = k; std::mem::take(&mut p.wait) } _ => return None };
                for m in w { self.send(n, &m); }
                Some((n, format!("{{\"method\":\"Tinydroid.ready\",\"params\":{{\"version\":\"{}\"}}}}", self.version)))
            }
            _ => None,
        }
    }
    fn shut(&mut self, n: u32) {
        let Some(i) = self.pages.iter().position(|p| p.n == n) else { return };
        let p = self.pages.swap_remove(i);
        // without any page it would end
        if self.pages.is_empty() && !p.session.is_empty() { self.own(0, 1, "Target.detachFromTarget", &format!("{{\"sessionId\":\"{}\"}}", p.session)); self.own(0, 1, "Target.createTarget", "{\"url\":\"about:blank\",\"newWindow\":true}"); }
        if !p.target.is_empty() { self.own(0, 1, "Target.closeTarget", &format!("{{\"targetId\":\"{}\"}}", p.target)); }
    }
}
/// Do what tinydroid.WebEngine wants: open SCALE FOLDER, page N, send N MESSAGE, place N .., shut N, quit; "there": is there a browser at all?
pub fn tell(c: &str) -> bool {
    #[cfg(windows)]
    if edge() { return crate::os::web::tell(c); }
    let (k, v) = c.split_once(' ').unwrap_or((c, ""));
    let (n, m) = v.split_once(' ').unwrap_or((v, ""));
    let n = n.parse().unwrap_or(0);
    let t = s();
    match (k, &mut t.web) {
        ("there", _) => return browser::find().is_some(),
        ("open", Some(w)) if !w.gone => {}
        ("open", _) => { let d = format!("{}{m}", t.data); match start(&std::path::absolute(&d).map_or(d.clone(), |p| p.to_string_lossy().into_owned()), v.split(' ').next().unwrap_or("1")) { Ok(w) => t.web = Some(w), Err(e) => { eprintln!("web: {e}"); return false; } } }
        ("page", Some(w)) => w.add(n),
        // the engine knows the files of the device by the names they have on this computer
        ("send", Some(w)) => if m.contains("\"tinydroid:\\/") { let d = std::path::absolute(&t.data).map_or(t.data.clone(), |p| p.to_string_lossy().into_owned()); w.send(n, &m.replace("\"tinydroid:\\/", &format!("\"{}/", d.replace('\\', "\\\\").replace('"', "\\\"")))); } else { w.send(n, m) },
        ("shut", Some(w)) => w.shut(n),
        // it saves what pages have stored, and nobody has to wait for that
        ("quit", _) => { if let Some(mut w) = t.web.take() { w.own(0, 1, "Browser.close", "{}"); if let Some(mut p) = w.proc.take() { p.hang_up(); t.old = Some(p); } } }
        _ => return false,
    }
    true
}
pub fn said() -> Option<(u32, String)> {
    #[cfg(windows)]
    if edge() { return crate::os::web::said(); }
    let t = s();
    let m = t.web.as_mut()?.next()?;
    if m.0 == 0 { if let Some(mut p) = t.web.take().and_then(|mut w| w.proc.take()) { p.hang_up(); p.finish(200); eprintln!("web: the engine has ended"); } }
    Some(m)
}
/// Does it work on this computer? A page that calculates and a picture of it, in a folder that nobody needs afterwards (tinydroid.exe --check).
/// Returns where the browser is, its version, how many ms that took, and how many bytes the picture has.
#[cfg(windows)]
pub fn trial(dir: &str) -> Result<(String, String, u128, usize), String> {
    let (exe, t) = (browser::find().ok_or("")?, std::time::Instant::now());
    let mut w = start(dir, "2")?;
    w.add(1);
    w.send(1, "{\"id\":1,\"method\":\"Runtime.evaluate\",\"params\":{\"expression\":\"document.body.textContent=6*7;6*7\"}}");
    w.send(1, "{\"id\":2,\"method\":\"Page.captureScreenshot\",\"params\":{\"format\":\"jpeg\"}}");
    let (mut sum, mut pic, mut why) = (false, 0, "");
    while pic == 0 {
        match w.next() {
            Some((0, _)) => { why = "it ended by itself"; break; }
            Some((_, m)) => { sum |= m.starts_with("{\"id\":1,") && m.contains("\"value\":42"); if m.starts_with("{\"id\":2,") { pic = m.len(); } }
            None => { if t.elapsed().as_secs() >= 40 { why = if w.version.is_empty() { "it does not answer" } else if !sum { "its page does not run" } else { "it draws nothing" }; break; } std::thread::sleep(std::time::Duration::from_millis(5)); }
        }
    }
    let ms = t.elapsed().as_millis();
    let v = std::mem::take(&mut w.version);
    w.own(0, 1, "Browser.close", "{}");
    if let Some(mut p) = w.proc.take() { p.hang_up(); p.finish(5000); }
    if why.is_empty() && !sum { why = "its page calculates wrongly"; }
    if why.is_empty() { Ok((exe, v, ms, pic)) } else { Err(format!("{exe} {v}: {why} ({ms} ms)")) }
}
/// This process ends or becomes another one: the browser goes first, and saves what pages have stored.
pub fn end() { tell("quit"); if let Some(mut p) = s().old.take() { p.finish(1500); } }
/// Memory of its processes that nobody else uses, in KiB
pub fn kb() -> u64 {
    #[cfg(windows)]
    if edge() { return crate::os::web::kb(); }
    s().web.as_ref().and_then(|w| w.proc.as_ref()).map_or(0, |p| browser::kb(p.id()))
}
