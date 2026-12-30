//! Web pages. The engine is the browser that is on this computer: it runs as processes of its own, only while somebody
//! looks at a page, and it speaks the DevTools protocol through a pipe.
//! What to say and what the answers mean is up to Java (tinydroid.WebEngine, tinydroid.WebPage). Here is only what has to
//! be quick: pictures go straight into the bitmap of their page, and what nobody wants to know does not get to Java.
use super::os::{wake_looper, Cb};
use super::*;
use crate::gfx::paint::{Bmp, Fmt};

#[derive(Default)]
pub struct Web { pub on: bool, pics: Vec<(u32, Rc<Bmp>)>, /* a picture for which there was no bitmap yet */ late: Option<(u32, Vec<u8>)>, /* memory of the engine in KiB, and when to ask again */ pub kb: u64, ask: u64 }

/// Events that Java does something with
const WANTED: [&str; 17] = ["Fetch.requestPaused", "Page.frameNavigated", "Page.navigatedWithinDocument", "Page.frameStartedLoading", "Page.frameStoppedLoading", "Page.domContentEventFired", "Page.loadEventFired", "Page.frameRequestedNavigation", "Page.windowOpen", "Page.javascriptDialogOpening", "Page.fileChooserOpened", "Page.screencastFrame", "Runtime.bindingCalled", "Runtime.consoleAPICalled", "Inspector.targetCrashed", "Tinydroid.ready", "Tinydroid.gone"];

/// What the engine has said since the last time goes to the main thread. Returns whether there was anything.
pub fn tick(vm: &mut Vm) -> bool {
    if !vm.ext.fw.web.on { return false; }
    let mut any = false;
    for _ in 0..256 {
        let Some((page, m)) = vm.host.web_said() else { break };
        any |= hear(vm, page, &m);
    }
    any
}
fn hear(vm: &mut Vm, page: u32, m: &str) -> bool {
    let name = m.strip_prefix("{\"method\":\"").and_then(|x| x.split('"').next());
    if let Some(n) = name { if !WANTED.contains(&n) && !vm.props.iter().any(|p| p.0 == "debug.web") { return false; } if n == "Tinydroid.gone" { vm.ext.fw.web = Web::default(); } }
    // a picture: its bytes stay here
    let data = "\"data\":\"";
    if name == Some("Page.screencastFrame") || name.is_none() && m.get(..60.min(m.len())).map_or(false, |x| x.contains("\"result\":{\"data\":\"")) {
        // (a page on paper begins with "%PDF" and is for Java)
        if let Some(a) = m.find(data).map(|i| i + data.len()).filter(|a| !m[*a..].starts_with("JVBERi")) {
            let e = m[a..].find('"').map_or(m.len(), |i| a + i);
            let size = picture(vm, page, m[a..e].as_bytes());
            say(vm, &format!("{page} {}{size}{}", &m[..a], &m[e..]));
            return true;
        }
    }
    say(vm, &format!("{page} {m}"));
    true
}
fn say(vm: &mut Vm, s: &str) {
    let l = vm.ext.fw.main_looper;
    if l == 0 { return; }
    let r = vm.str_new(s);
    let g = vm.global(r);
    vm.ext.fw.loopers[l as usize].cbs.push_back(Cb::Call(g, "Ltinydroid/WebEngine;", "said(Ljava/lang/String;)V", vec![]));
    wake_looper(vm, l);
}
/// Base64, without looking for mistakes: it is the engine that has written it
pub fn base64(s: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(s.len() / 4 * 3);
    let v = |c: u8| match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, _ => 63 } as u32;
    for q in s.split(|c| *c == b'=').next().unwrap_or(&[]).chunks(4) {
        let n = q.iter().fold(0, |n, c| n << 6 | v(*c)) << (6 * (4 - q.len()));
        o.extend_from_slice(&n.to_be_bytes()[1..q.len().max(1)]);
    }
    o
}
/// Put it into its bitmap. If there is none of that size, Java hears how big it has to be ("720 1232") and makes one, and the picture waits for it.
fn picture(vm: &mut Vm, page: u32, s: &[u8]) -> String {
    let d = base64(s);
    vm.ext.fw.web.late = None;
    let Some(i) = crate::gfx::image::info(&d) else { return String::new() };
    if !place(vm, page, &d) { vm.ext.fw.web.late = Some((page, d)); return format!("{} {}", i.w, i.h); }
    String::new()
}
/// Is there a bitmap for it? Then it is in there now.
fn place(vm: &mut Vm, page: u32, d: &[u8]) -> bool {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let Some(i) = crate::gfx::image::info(d) else { return true };
    let Some(b) = vm.ext.fw.web.pics.iter().find(|p| p.0 == page && (p.1.w, p.1.h) == (i.w, i.h) && p.1.fmt == Fmt::Rgba).map(|p| p.1.clone()) else { return false };
    if i.mime == "image/jpeg" {
        // straight into place: that is what these bytes are in memory
        let mut x = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(d), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA));
        if let Err(e) = x.decode_into(&mut b.px.borrow_mut()) { vm.log(5, "tinydroid", &format!("web: a picture of {} bytes: {e:?}", d.len())); return true; }
    } else if let Some(n) = crate::gfx::image::decode(d, 1) { *b.px.borrow_mut() = n.px.take(); } else { return true; }
    b.opaque.set(true);
    b.dirty();
    true
}
/// Memory of the engine's processes in KiB, 0 without one. Asking takes a while, so not more often than every five seconds.
pub fn memory(vm: &mut Vm) -> u64 {
    if !vm.ext.fw.web.on { return 0; }
    let now = vm.host.now();
    if now >= vm.ext.fw.web.ask { vm.ext.fw.web.ask = now + 5_000_000_000; vm.ext.fw.web.kb = vm.host.web_kb(); }
    vm.ext.fw.web.kb
}

pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/WebEngine;");
    n.n("tell", |vm, a| {
        let s = vm.str_get(a.r(0));
        let ok = vm.host.web(&s);
        if s.starts_with("open ") { vm.ext.fw.web.on = ok; vm.ext.fw.web.ask = 0; }
        if s == "quit" { vm.ext.fw.web = Web::default(); }
        Ok(ok as u64)
    });
    // (page, bitmap): from now on its pictures go there; null: nowhere
    n.n("into", |vm, a| {
        let p = a.u(0);
        vm.ext.fw.web.pics.retain(|x| x.0 != p);
        if a.r(1) != 0 { let h = vm.get_field(a.r(1), "mNativePtr") as i64; vm.ext.fw.web.pics.push((p, super::graphics::bmp(h).clone())); }
        if let Some((k, d)) = vm.ext.fw.web.late.take() { if k == p { place(vm, p, &d); } }
        Ok(0)
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_of_every_length() {
        for (a, b) in [("", ""), ("QQ==", "A"), ("QUI=", "AB"), ("QUJD", "ABC"), ("QUJDRA==", "ABCD"), ("+/+/", "\u{fb}\u{ff}\u{bf}")] {
            let b: Vec<u8> = b.chars().map(|c| c as u8).collect();
            assert_eq!(super::base64(a.as_bytes()), b);
        }
    }
}
