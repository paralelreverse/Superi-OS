//! The way back from the browser of the computer. An app opens a page there, to sign in at GitHub, Google and so on, and the answer comes
//! to an address of its own: `com.app:/oauth2redirect?code=...`. The browser asks the system who takes that. So while an answer may come
//! this program does, for the names that the manifest of the app has, if nobody else has them; afterwards the system forgets it again.
//! Whom the browser starts then (`--link ADDRESS`) hands the address to the Tinydroid that runs, or becomes it if none does.
use tinydroid_core::machine::Machine;
use std::sync::atomic::*;

/// How long somebody may take to sign in, in s
const LONG: u64 = 15 * 60;
/// Until when there are names of ours in the system, in s since 1970; 0: there are none
static UNTIL: AtomicU64 = AtomicU64::new(0);
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
fn file(data: &str) -> String { format!("{data}/data/system/schemes") }
/// One line for each: until when, name, APK of the app
fn list(data: &str) -> Vec<(u64, String, String)> { crate::disk::text(file(data)).unwrap_or_default().lines().filter_map(|l| { let mut w = l.splitn(3, ' '); Some((w.next()?.parse().ok()?, w.next()?.to_string(), w.next()?.to_string())) }).collect() }

/// Names that mean something on every computer or phone, whoever takes care of them there
const KNOWN: &str = " http https file ftp ftps sftp ssh telnet mailto tel sms smsto mms mmsto geo maps market intent android-app content data javascript vbscript about blob ws wss view-source chrome edge brave opera firefox res shell search ldap news nntp irc ircs git svn magnet ed2k bitcoin ethereum otpauth webcal calendar xmpp sip sips callto ms-settings tinydroid ";
/// A name that an app may have for itself
fn fit(s: &str) -> bool { (2..=100).contains(&s.len()) && s.as_bytes()[0].is_ascii_alphabetic() && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c)) && !KNOWN.contains(&format!(" {s} ")) && !s.starts_with("ms-") && !s.starts_with("microsoft") && !s.starts_with("windows") }
/// The name of an address that came from outside, if there is nothing in it that does not belong into one
fn name(u: &str) -> Option<String> {
    if u.len() > 8000 || !u.bytes().all(|c| c.is_ascii_graphic() && !b"\"<>\\".contains(&c)) { return None; }
    let s = u.split_once(':')?.0.to_lowercase();
    if fit(&s) { Some(s) } else { None }
}

/// The program starts: what an earlier one has left in the system goes. `again`: only another app comes, and the answer may be for the one before.
pub fn begin(data: &str, again: bool) {
    let l = list(data);
    if l.is_empty() { return; }
    if !again { return end(data); }
    UNTIL.store(l.iter().map(|x| x.0).max().unwrap_or(0), Ordering::Relaxed);
    crate::os::link::listen(data);
}
/// Nobody is waited for any more.
fn end(data: &str) {
    crate::os::link::release(&list(data).into_iter().map(|x| x.1).collect::<Vec<_>>());
    let _ = std::fs::remove_file(file(data));
    UNTIL.store(0, Ordering::Relaxed);
}
/// An app opens a page: "<apk> <name> <name>...", the names that it wants to hear from.
fn expect(data: &str, s: &str) {
    let mut w = s.split(' ').filter(|x| !x.is_empty());
    let Some(apk) = w.next() else { return };
    let mut l = list(data);
    l.retain(|x| x.0 > now());
    let mut want: Vec<String> = w.map(|x| x.to_lowercase()).filter(|x| fit(x)).take(8).collect();
    want.retain(|x| !l.iter().any(|y| y.1 == *x && y.2 != apk));
    let all: Vec<String> = l.iter().map(|x| x.1.clone()).filter(|x| !want.contains(x)).chain(want.iter().cloned()).collect();
    if want.is_empty() { return; }
    let got = crate::os::link::claim(&all, &back(data));
    l.retain(|x| got.contains(&x.1) && !want.contains(&x.1));
    let until = now() + LONG;
    l.extend(want.into_iter().filter(|x| got.contains(x)).map(|x| (until, x, apk.to_string())));
    if l.is_empty() { return; }
    eprintln!("the browser may answer to {}", l.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join(", "));
    let _ = crate::os::private(&file(data), l.iter().map(|x| format!("{} {} {}\n", x.0, x.1, x.2)).collect::<String>().as_bytes());
    UNTIL.store(until, Ordering::Relaxed);
    crate::os::link::listen(data);
}
/// How the browser starts this program: as it was started now, but for what is only for this one process
fn back(data: &str) -> Vec<String> {
    let full = |p: &str| std::path::absolute(p).map_or(p.to_string(), |p| p.to_string_lossy().into_owned());
    let mut v = vec![std::env::current_exe().map_or("tinydroid".into(), |p| p.to_string_lossy().into_owned())];
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--open" | "--script" | "--age" | "--fds" | "--adb-fds" | "--from" | "--died" | "--rose" | "--data" => { a.next(); }
            "--console" => {}
            "--sys" | "--share" | "--app" | "--dex" => { v.push(x); v.push(full(&a.next().unwrap_or_default())); }
            _ => v.push(if !x.starts_with('-') && std::path::Path::new(&x).exists() { full(&x) } else { x }),
        }
    }
    v.push("--data".into());
    v.push(full(data));
    v
}
/// Once in every turn of the device: does an app open a page, has an answer come, has it taken too long?
pub fn turn(m: &mut Machine, data: &str) {
    if m.vm.ext.fw.cmds.iter().any(|c| c.starts_with("kembali ")) {
        let (a, b): (Vec<String>, Vec<String>) = std::mem::take(&mut m.vm.ext.fw.cmds).into_iter().partition(|c| c.starts_with("kembali "));
        m.vm.ext.fw.cmds = b;
        for c in a { expect(data, &c["kembali ".len()..]); }
    }
    let t = UNTIL.load(Ordering::Relaxed);
    if t == 0 { return; }
    if let Some(u) = crate::os::link::come() { arrived(m, data, &u); }
    if now() > t { end(data); }
}
/// An address for one of the apps: it gets it, and is started for that if another one runs now.
pub fn arrived(m: &mut Machine, data: &str, u: &str) {
    match whose(data, u) { Some(a) => { m.tell("Ltinydroid/Atm;", "back(Ljava/lang/String;)V", &format!("{a} {u}")); end(data); } None => eprintln!("an address came that nobody waits for") }
}
fn whose(data: &str, u: &str) -> Option<String> { let n = name(u)?; list(data).into_iter().find(|x| x.1 == n && x.0 >= now()).map(|x| x.2) }
/// An address from the browser for the Tinydroid that runs. Some(true): it has it now. None: nobody waits for this one.
pub fn pass(data: &str, u: &str) -> Option<bool> { whose(data, u)?; Some(crate::os::link::send(data, u)) }
/// The browser has started this process. True: the Tinydroid that runs has the address. Otherwise what to begin with, or None if the address is not for us.
pub fn hand(data: &str, u: &str) -> Result<Option<String>, ()> {
    let Some(a) = whose(data, u) else { return Err(()) };
    if pass(data, u) == Some(true) { return Ok(None); }
    let n = u.split_once(':').ok_or(())?;
    // this process is the one that gets it, so nobody waits any more
    end(data);
    // as Intent.toUri writes it: the address in front, its name and what is asked behind the last "#"
    Ok(Some(format!("{a} intent:{}#Intent;action=android.intent.action.VIEW;category=android.intent.category.BROWSABLE;scheme={};end", n.1, n.0)))
}
#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert_eq!(super::name("com.app.x:/oauth2redirect?code=a%20b&state=1").as_deref(), Some("com.app.x"));
        assert_eq!(super::name("App123://authorize#token").as_deref(), Some("app123"));
        for x in ["https://a.b/", "com.app:/a b", "com.app:/\"--data", "com.app", ":x", "1a:b", "ms-word:x", "com.app:/\n", "com.app:/ü"] { assert_eq!(super::name(x), None, "{x}"); }
        assert_eq!(super::name(&format!("com.app:{}", "a".repeat(8000))), None);
    }
}
