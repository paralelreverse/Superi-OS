//! The programs of a small Linux: what toybox has on a phone, with the options that people and tools use.
use super::sh::{like, num, Fds, Io, Sh};
use super::*;
use crate::vfs::{Stat, S_DIR};
use crate::zone::date;

/// What a process says of itself to itself: here that is the app, and not whoever has the shell
pub fn inner(cx: &Cx, p: &str) -> bool { if cx.app() { return false; } let p = crate::vfs::norm(p); p.strip_prefix("/proc/self/").or(p.strip_prefix("/proc/4321/")).is_some_and(|r| ["fd", "fdinfo", "task", "maps", "smaps", "mem", "environ", "exe", "cwd", "root", "auxv"].contains(&r.split('/').next().unwrap())) || p.starts_with("/dev/fd/") }
pub fn stat(cx: &Cx, p: &str, follow: bool) -> Result<Stat, i32> { if inner(cx, p) { return Err(13); } if ROOTS.contains(&p) { let s = crate::a64::proc::stat_path(cx.vm(), p, follow); return s.or(Ok(Stat { mode: S_DIR | 0o755, size: 4096, mtime: 0, ino: 3, nlink: 2 })); } crate::a64::proc::stat_path(cx.vm(), p, follow) }
/// What lies at the top, wherever it comes from
const ROOTS: [&str; 10] = ["/", "/apex", "/data", "/dev", "/mnt", "/proc", "/sdcard", "/storage", "/system", "/vendor"];
pub fn list(cx: &Cx, p: &str) -> Result<Vec<String>, i32> {
    let mut v = match p { "/" => ROOTS[1..].iter().map(|x| x[1..].to_string()).collect(), "/dev" => ["null", "random", "urandom", "zero"].map(String::from).to_vec(), "/proc" => ["4321", "cpuinfo", "loadavg", "meminfo", "self", "stat", "uptime", "version"].map(String::from).to_vec(), "/proc/self" | "/proc/4321" => ["cmdline", "comm", "limits", "stat", "statm", "status"].map(String::from).to_vec(), p => { let s = stat(cx, p, true)?; if s.mode & S_DIR == 0 || s.mode & 0o170000 != S_DIR { return Err(20); } cx.vm().ext.files.fs.list(p)? } };
    v.sort();
    Ok(v)
}
pub fn dir(cx: &Cx, p: &str) -> bool { stat(cx, p, true).map_or(false, |s| s.mode & 0o170000 == S_DIR) }
pub fn mkdirs(cx: &Cx, p: &str) -> Result<(), i32> {
    if p.is_empty() || p == "/" || dir(cx, p) { return Ok(()); }
    if let Some((d, _)) = p.rsplit_once('/') { mkdirs(cx, d)?; }
    match cx.vm().ext.files.fs.mkdir(p) { Ok(()) | Err(17) => Ok(()), Err(e) => Err(e) }
}
fn remove(cx: &Cx, p: &str) -> Result<(), i32> {
    let s = stat(cx, p, false)?;
    if s.mode & 0o170000 == S_DIR { for n in list(cx, p)? { remove(cx, &format!("{p}/{n}"))?; } return cx.vm().ext.files.fs.remove(p, Some(true)); }
    cx.vm().ext.files.fs.remove(p, Some(false))
}

/// Output of many small pieces
pub struct W<'a> { cx: &'a Cx, o: &'a Io, b: Vec<u8> }
impl<'a> W<'a> {
    pub fn new(cx: &'a Cx, o: &'a Io) -> W<'a> { W { cx, o, b: vec![] } }
    /// False if nobody reads any more.
    pub async fn put(&mut self, s: impl AsRef<[u8]>) -> bool { self.b.extend_from_slice(s.as_ref()); if self.b.len() >= 4096 { self.end().await } else { true } }
    pub async fn end(&mut self) -> bool { let b = std::mem::take(&mut self.b); b.is_empty() || self.o.write(self.cx, &b).await }
}
/// Input line by line
pub struct L { cx: Cx, i: Io, b: Vec<u8>, at: usize, end: bool }
impl L {
    pub fn new(cx: &Cx, i: Io) -> L { L { cx: cx.clone(), i, b: vec![], at: 0, end: false } }
    /// With its end of line, if it has one
    pub async fn next(&mut self) -> Option<Vec<u8>> {
        let mut from = self.at;
        loop {
            if let Some(k) = self.b[from..].iter().position(|c| *c == b'\n') { let r = self.b[self.at..=from + k].to_vec(); self.at = from + k + 1; return Some(r); }
            if self.end { if self.at == self.b.len() { return None; } let r = self.b.split_off(self.at); return Some(r); }
            self.b.drain(..self.at);
            self.at = 0;
            from = self.b.len();
            let d = self.i.read(&self.cx, 16 << 10).await;
            if d.is_empty() { self.end = true; } else { self.b.extend(d); }
        }
    }
}
fn chop(l: &[u8]) -> &[u8] { l.strip_suffix(b"\n").unwrap_or(l) }

/// Options and the rest: single letters, several in one word; the ones in `with` take a value.
pub fn opts(a: &[String], with: &str) -> (Vec<(char, String)>, Vec<String>) {
    let (mut o, mut r) = (vec![], vec![]);
    let mut i = 1;
    while i < a.len() {
        let w = &a[i];
        i += 1;
        if w == "--" { r.extend_from_slice(&a[i..]); break; }
        if w.len() < 2 || !w.starts_with('-') || w[1..].starts_with(|c: char| c.is_ascii_digit()) && !with.contains('0') && !w.starts_with("-1") { r.push(w.clone()); continue; }
        if w.starts_with("--") { o.push(('-', w[2..].to_string())); continue; }
        let mut c = w[1..].char_indices();
        while let Some((k, x)) = c.next() {
            if with.contains(x) { let v = &w[1 + k + x.len_utf8()..]; o.push((x, if v.is_empty() { i += 1; a.get(i - 1).cloned().unwrap_or_default() } else { v.to_string() })); break; }
            o.push((x, String::new()));
        }
    }
    (o, r)
}
pub fn mode_text(m: u32) -> String { let t = match m & 0o170000 { 0o040000 => 'd', 0o120000 => 'l', 0o020000 => 'c', 0o140000 => 's', 0o010000 => 'p', _ => '-' }; std::iter::once(t).chain((0..9).map(|i| if m >> (8 - i) & 1 != 0 { b"rwxrwxrwx"[i] as char } else { '-' })).collect() }
/// What chmod makes of these rights: a number, or u+x,go=r and the like. None: nobody says it like that.
fn rights(s: &str, old: u32) -> Option<u32> {
    if s.starts_with(|c: char| c.is_ascii_digit()) { return u32::from_str_radix(s, 8).ok().filter(|m| *m <= 0o7777); }
    let mut m = old & 0o7777;
    for part in s.split(',') {
        let at = part.find(['+', '-', '='])?;
        let who = part[..at].chars().try_fold(0, |w, c| Some(w | match c { 'u' => 0o700, 'g' => 0o70, 'o' => 7, 'a' => 0o777, _ => return None }))?;
        let who = if at == 0 { 0o777 } else { who };
        let mut how = '+';
        for c in part[at..].chars() {
            let bits = who & match c {
                '+' | '-' => { how = c; continue; }
                '=' => { m &= !who; how = '+'; continue; }
                'r' => 0o444, 'w' => 0o222, 'x' => 0o111, 'X' => if old & 0o170000 == S_DIR || old & 0o111 != 0 { 0o111 } else { 0 },
                's' | 't' => 0,
                _ => return None,
            };
            if how == '+' { m |= bits; } else { m &= !bits; }
        }
    }
    Some(m)
}
/// Seconds east of Greenwich where the device is, at that moment
pub fn zone(cx: &Cx, at: i64) -> i64 { crate::zone::offset(cx.vm(), at) }
fn stamp(cx: &Cx, ms: i64) -> String { let t = ms.div_euclid(1000); let d = date(t + zone(cx, t)); format!("{:04}-{:02}-{:02} {:02}:{:02}", d[0], d[1], d[2], d[3], d[4]) }
fn human(n: u64) -> String { if n < 1024 { return n.to_string(); } let (mut v, mut u) = (n as f64, 0); while v >= 999.5 && u < 4 { v /= 1024.; u += 1; } let u = ["", "K", "M", "G", "T"][u]; if v < 9.95 { format!("{v:.1}{u}") } else { format!("{v:.0}{u}") } }
/// Backslash letters of echo -e and printf
fn unescape(s: &str) -> Vec<u8> {
    let (b, mut o, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        if b[i] != b'\\' || i + 1 == b.len() { o.push(b[i]); i += 1; continue; }
        i += 2;
        let c = match b[i - 1] {
            b'n' => 10, b't' => 9, b'r' => 13, b'a' => 7, b'b' => 8, b'e' => 27, b'f' => 12, b'v' => 11, b'\\' => b'\\',
            b'x' => { let k = b[i..].iter().take(2).take_while(|c| c.is_ascii_hexdigit()).count(); let v = u8::from_str_radix(&s[i..i + k], 16).unwrap_or(0); i += k; v }
            c @ b'0'..=b'7' => { let f = if c == b'0' { i } else { i - 1 }; let k = b[f..].iter().take(3).take_while(|c| (b'0'..=b'7').contains(c)).count(); let v = u32::from_str_radix(&s[f..f + k], 8).unwrap_or(0) as u8; i = f + k; v }
            c => { o.push(b'\\'); c }
        };
        o.push(c);
    }
    o
}
fn printf(a: &[String]) -> Vec<u8> {
    let f = a.first().map_or("", |x| x.as_str());
    let mut args = a.get(1..).unwrap_or(&[]).iter();
    let mut o = vec![];
    loop {
        let (c, mut i, mut used): (Vec<char>, usize, bool) = (f.chars().collect(), 0, false);
        let mut lit = String::new();
        while i < c.len() {
            if c[i] != '%' { lit.push(c[i]); if c[i] == '\\' && i + 1 < c.len() { i += 1; lit.push(c[i]); } i += 1; continue; }
            i += 1;
            if c.get(i) == Some(&'%') { lit.push('%'); i += 1; continue; }
            o.extend(unescape(&std::mem::take(&mut lit)));
            let (mut left, mut zero, mut plus, mut alt, mut w, mut p) = (false, false, false, false, 0usize, None);
            while let Some(x) = c.get(i) { match x { '-' => left = true, '0' => zero = true, '+' => plus = true, '#' => alt = true, ' ' => {} _ => break } i += 1; }
            if c.get(i) == Some(&'*') { w = args.next().and_then(|v| v.parse().ok()).unwrap_or(0).min(1 << 16); i += 1; }
            while let Some(d) = c.get(i).and_then(|x| x.to_digit(10)) { w = (w * 10 + d as usize).min(1 << 16); i += 1; }
            if c.get(i) == Some(&'.') { i += 1; let mut n = 0; while let Some(d) = c.get(i).and_then(|x| x.to_digit(10)) { n = (n * 10 + d as usize).min(1 << 12); i += 1; } p = Some(n); }
            while matches!(c.get(i), Some('l' | 'h' | 'z')) { i += 1; }
            let k = c.get(i).copied().unwrap_or('s');
            i += 1;
            used = true;
            let v = args.next().cloned().unwrap_or_default();
            let n = || if let Some(x) = v.strip_prefix(['\'', '"']) { x.chars().next().map_or(0, |c| c as i64) } else { num(&v).unwrap_or(0) };
            let t: Vec<u8> = match k {
                'd' | 'i' => if plus && n() >= 0 { format!("+{}", n()) } else { n().to_string() }.into(), 'u' => (n() as u64).to_string().into(), 'x' => format!("{}{:x}", if alt { "0x" } else { "" }, n()).into(), 'X' => format!("{}{:X}", if alt { "0X" } else { "" }, n()).into(), 'o' => format!("{:o}", n()).into(),
                'c' => v.chars().next().map_or(String::new(), |c| c.to_string()).into(), 'f' | 'g' | 'e' => format!("{:.*}", p.unwrap_or(6), v.parse::<f64>().unwrap_or(0.)).into(), 'b' => unescape(&v),
                _ => match p { Some(p) => v.chars().take(p).collect::<String>().into(), None => v.clone().into() },
            };
            let l = String::from_utf8_lossy(&t).chars().count();
            let pad = vec![if zero && !left && k != 's' { b'0' } else { b' ' }; w.saturating_sub(l)];
            if left { o.extend(t); o.extend(pad); } else if pad.first() == Some(&b'0') && t.first() == Some(&b'-') { o.push(b'-'); o.extend(pad); o.extend(&t[1..]); } else { o.extend(pad); o.extend(t); }
        }
        o.extend(unescape(&lit));
        if !used || args.len() == 0 { return o; }
    }
}
/// The runtime's regular expressions, for bytes that are text in some way
pub struct Re { m: crate::regex::Matcher }
impl Re {
    /// `ext`: the extended language; in the basic one, brackets and signs need a backslash to mean something.
    pub fn new(p: &str, ext: bool, fold: bool) -> Result<Re, String> {
        let mut o = String::new();
        let c: Vec<char> = p.chars().collect();
        let (mut i, mut set) = (0, false);
        while i < c.len() {
            let x = c[i];
            i += 1;
            if set { if x == '[' && matches!(c.get(i), Some(':')) { let e: String = c[i + 1..].iter().take_while(|c| **c != ':').collect(); i += e.len() + 3; o.push_str(match e.as_str() { "alpha" => "a-zA-Z", "digit" => "0-9", "alnum" => "a-zA-Z0-9", "space" => "\\s", "upper" => "A-Z", "lower" => "a-z", "xdigit" => "0-9a-fA-F", "punct" => "!-/:-@\\[-`{-~", "blank" => " \\t", _ => "" }); continue; } if x == ']' { set = false; } if x == '[' || x == '\\' || x == '&' { o.push('\\'); } o.push(x); continue; }
            match x {
                '[' => { set = true; o.push('['); if c.get(i) == Some(&'^') { o.push('^'); i += 1; } if c.get(i) == Some(&']') { o.push_str("\\]"); i += 1; } }
                '\\' => { let n = c.get(i).copied().unwrap_or('\\'); i += 1; if !ext && "(){}|+?".contains(n) { o.push(n); } else if n == '<' || n == '>' { o.push_str("\\b"); } else { o.push('\\'); o.push(n); } }
                '*' if o.is_empty() => o.push_str("\\*"),
                x if !ext && "(){}|+?".contains(x) => { o.push('\\'); o.push(x); }
                '{' if !c.get(i).map_or(false, |c| c.is_ascii_digit()) => o.push_str("\\{"),
                x => o.push(x),
            }
        }
        let u: Vec<u16> = o.encode_utf16().collect();
        crate::regex::Regex::new(&u, if fold { 2 } else { 0 }).map(|r| Re { m: crate::regex::Matcher::new(Rc::new(r)) }).map_err(|_| format!("bad regex '{p}'"))
    }
    fn set(&mut self, l: &[u8]) { let t: Vec<u16> = String::from_utf8_lossy(l).encode_utf16().collect(); let n = t.len(); self.m.set_input(t, 0, n); }
    pub fn hit(&mut self, l: &[u8]) -> bool { self.set(l); self.m.find_next() }
    /// Start and end of every group, in UTF-16
    fn next(&mut self) -> Option<Vec<i32>> { if self.m.find_next() { Some(self.m.caps.clone()) } else { None } }
    fn text(&self, a: i32, b: i32) -> String { if a < 0 { String::new() } else { String::from_utf16_lossy(&self.m.text[a as usize..b as usize]) } }
}
/// test and [
fn test(cx: &Cx, sh: &Sh, a: &[String], fd: &Fds) -> Result<bool, String> {
    let s: Vec<&str> = a.iter().map(|x| x.as_str()).collect();
    let n = |x: &str| num(x.trim()).ok_or(format!("{x}: bad number"));
    if let Some(i) = s.iter().rposition(|x| *x == "-o") { if i > 0 && i + 1 < s.len() { return Ok(test(cx, sh, &a[..i], fd)? || test(cx, sh, &a[i + 1..], fd)?); } }
    if let Some(i) = s.iter().rposition(|x| *x == "-a") { if i > 0 && i + 1 < s.len() { return Ok(test(cx, sh, &a[..i], fd)? && test(cx, sh, &a[i + 1..], fd)?); } }
    Ok(match s[..] {
        [] => false,
        ["!", ..] if s.len() > 1 => !test(cx, sh, &a[1..], fd)?,
        ["(", .., ")"] => test(cx, sh, &a[1..a.len() - 1], fd)?,
        [x] => !x.is_empty(),
        ["-n", x] => !x.is_empty(), ["-z", x] => x.is_empty(),
        ["-t", x] => match x { "0" | "1" => fd.o.tty(), _ => fd.e.tty() },
        [o, p] => { let r = stat(cx, &sh.path(p), !matches!(o, "-L" | "-h")); let k = r.map_or(0, |s| s.mode & 0o170000); match o { "-e" | "-a" => r.is_ok(), "-r" | "-w" => r.is_ok() && crate::a64::proc::may(cx.vm(), &sh.path(p), if o == "-r" { 4 } else { 2 }).is_ok(), "-x" => r.map_or(false, |s| s.mode & 0o111 != 0) || find(cx, p.rsplit('/').next().unwrap()).as_deref() == Some(p), "-f" => k == 0o100000, "-d" => k == 0o040000, "-s" => r.map_or(false, |s| s.size > 0), "-L" | "-h" => k == 0o120000, "-c" => k == 0o020000, "-b" | "-p" | "-S" => false, _ => return Err(format!("{o}: unexpected operator")) } }
        [x, "=" | "==", y] => x == y, [x, "!=", y] => x != y, [x, "<", y] => x < y, [x, ">", y] => x > y,
        [x, "-eq", y] => n(x)? == n(y)?, [x, "-ne", y] => n(x)? != n(y)?, [x, "-lt", y] => n(x)? < n(y)?, [x, "-le", y] => n(x)? <= n(y)?, [x, "-gt", y] => n(x)? > n(y)?, [x, "-ge", y] => n(x)? >= n(y)?,
        [x, o @ ("-nt" | "-ot"), y] => { let t = |p: &str| stat(cx, &sh.path(p), true).map_or(i64::MIN, |s| s.mtime); if o == "-nt" { t(x) > t(y) } else { t(x) < t(y) } }
        _ => return Err("unexpected operator/operand".into()),
    })
}
const USERS: [(u32, &str); 7] = [(ROOT, "root"), (1000, "system"), (1001, "radio"), (1013, "media"), (1023, "media_rw"), (SHELL, "shell"), (9999, "nobody")];
/// The name of a user
pub fn user(uid: u32) -> String { USERS.iter().find(|u| u.0 == uid).map_or_else(|| if (10000..20000).contains(&uid) { format!("u0_a{}", uid - 10000) } else { uid.to_string() }, |u| u.1.into()) }
/// The user with this name or number
pub fn uid(n: &str) -> Option<u32> { USERS.iter().find(|u| u.1 == n).map(|u| u.0).or_else(|| n.parse().ok()).or_else(|| n.strip_prefix("u0_a")?.parse::<u32>().ok().filter(|k| *k < 10000).map(|k| k + 10000)) }
/// All groups of a user, his own first
fn groups(uid: u32) -> Vec<(u32, String)> {
    let more: &[(u32, &str)] = if uid >= 10000 { &[(3003, "inet"), (9997, "everybody")] } else { &[(1004, "input"), (1007, "log"), (1011, "adb"), (1015, "sdcard_rw"), (1028, "sdcard_r"), (3001, "net_bt_admin"), (3002, "net_bt"), (3003, "inet"), (3006, "net_bw_stats"), (3009, "readproc"), (3011, "uhid")] };
    let mut v = vec![(uid, user(uid))];
    v.extend(more.iter().map(|g| (g.0, g.1.to_string())));
    if (10000..20000).contains(&uid) { v.push((uid + 10000, format!("{}_cache", user(uid)))); v.push((uid + 40000, format!("all_a{}", uid - 10000))); }
    v
}
fn group(g: u32) -> String { match g { 1015 => "sdcard_rw".into(), g => user(g) } }
fn context(uid: u32) -> String { match uid { SHELL => "u:r:shell:s0".into(), 1000 => "u:r:system_app:s0".into(), u => { let k = u.saturating_sub(10000); format!("u:r:untrusted_app:s0:c{},c{},c512,c768", k & 255, 256 + (k >> 8 & 255)) } } }
/// Whose is this file, and which group's? Behind all of them is one user of this computer, so the place decides.
fn owner(p: &str) -> (u32, u32) {
    let p = &crate::vfs::norm(p)[..];
    let under = |d: &str| p.strip_prefix(d).map_or(false, |r| r.starts_with('/'));
    if ["/data/data", "/data/user/0", "/data/user_de/0"].iter().any(|d| under(d)) { (10085, 10085) } else if p == "/sdcard" || under("/sdcard") || under("/storage") { (ROOT, 1015) } else if p == "/data/local" || under("/data/local") { (SHELL, SHELL) } else if p == "/data" || under("/data") { (1000, 1000) } else { (ROOT, ROOT) }
}
const BUILTIN: [&str; 26] = [":", ".", "source", "true", "false", "cd", "pwd", "echo", "printf", "test", "[", "[[", "export", "unset", "set", "shift", "exit", "return", "break", "continue", "read", "exec", "eval", "type", "command", "local"];
const PROGRAMS: [&str; 100] = ["am", "appops", "awk", "base64", "basename", "bugreport", "cal", "cat", "chcon", "chmod", "chown", "chgrp", "clear", "cmd", "cmp", "content", "cp", "cut", "date", "dd", "df", "dirname", "dmesg", "du", "dumpsys", "env", "expr", "file", "find", "free", "getenforce", "getprop", "grep", "egrep", "fgrep", "groups", "head", "hostname", "id", "ime", "input", "kill", "killall", "ln", "logcat", "log", "ls", "md5sum", "mkdir", "mktemp", "monkey", "more", "mount", "mv", "netstat", "nl", "nohup", "pgrep", "pidof", "pkill", "pm", "printenv", "ps", "readlink", "realpath", "reboot", "restorecon", "rev", "rm", "rmdir", "run-as", "screencap", "sed", "seq", "service", "setenforce", "setprop", "settings", "sh", "sha1sum", "sha256sum", "sleep", "sort", "stat", "svc", "sync", "tac", "tail", "tee", "time", "timeout", "top", "touch", "toybox", "tr", "uiautomator", "uname", "uniq", "uptime", "wc"];
const MORE: [&str; 17] = ["game", "gl", "inti", "web", "putar", "which", "whoami", "wm", "xargs", "xxd", "yes", "start", "stop", "umask", "fps", "laju", "bantuan"];
pub fn find(cx: &Cx, n: &str) -> Option<String> { if cx.app() && exec::hidden(n) { None } else if PROGRAMS.contains(&n) || MORE.contains(&n) && n != "umask" { Some(format!("/system/bin/{n}")) } else { None } }
/// Every program that can be started by its name
pub fn names() -> impl Iterator<Item = &'static str> { PROGRAMS.iter().chain(MORE.iter()).copied() }

/// Is there a program with this name in /system/bin? The shell has some of its words there, too.
pub fn file(cx: &Cx, n: &str) -> bool { !n.is_empty() && (find(cx, n).is_some() || matches!(n, "echo" | "printf" | "test" | "[" | "true" | "false" | "pwd")) }
/// Run one command: a word of the shell itself, or a program.
pub async fn run(sh: &mut Sh, a: Vec<String>, fd: Fds) -> i32 {
    let cx = sh.cx.clone();
    let cx = &cx;
    let full = a[0].clone();
    let name = full.rsplit('/').next().unwrap_or("").to_string();
    let known = if full.contains('/') { file(cx, &name) && ["/system/bin/", "/system/xbin/", "/bin/", "/vendor/bin/"].iter().any(|d| full == format!("{d}{name}")) } else { true };
    let say = async |s: String| { fd.o.write(cx, s.as_bytes()).await; 0 };
    let err = async |s: String| { fd.e.write(cx, format!("{name}: {s}\n").as_bytes()).await; 1 };
    if cx.app() { if let Some((c, s)) = exec::refused(&name, &a) { fd.e.write(cx, s.as_bytes()).await; return c; } }
    let mut w = W::new(cx, &fd.o);
    // files that were named, or standard input
    let open = |sh: &Sh, f: &str| -> Result<Io, i32> { if f == "-" { return Ok(fd.i.clone()); } let p = sh.path(f); if dir(cx, &p) { return Err(21); } File::open(cx, &p, 0, 0).map(|f| Io::File(Rc::new(f), Default::default(), false)) };
    if !known {
        // a script
        let p = sh.path(&full);
        if dir(cx, &p) { fd.e.write(cx, format!("/system/bin/sh: {full}: can't execute: Is a directory\n").as_bytes()).await; return 126; }
        // (one that lies in the archive of its app is a file only once somebody has opened it)
        drop(File::open(cx, &p, 0, 0));
        let b = cx.vm().ext.files.slurp(&p);
        // one that is for another program than the shell
        if let Some(l) = b.as_ref().and_then(|b| b.strip_prefix(b"#!")).and_then(|b| b.split(|c| *c == b'\n').next()) {
            let l = String::from_utf8_lossy(l).trim().to_string();
            let (i, o) = l.split_once([' ', '\t']).map_or((&l[..], ""), |(i, o)| (i, o.trim()));
            if !matches!(i.rsplit('/').next(), Some("sh" | "bash" | "env")) && sh.path(i) != p && stat(cx, &sh.path(i), true).is_ok() {
                let v = [i, o].into_iter().filter(|x| !x.is_empty()).map(String::from).chain([p]).chain(a.into_iter().skip(1)).collect();
                return Box::pin(run(sh, v, fd)).await;
            }
        }
        return match b { Some(b) if !b.starts_with(b"\x7fELF") => { let mut s = sh.clone(); s.args = a; let r = s.eval(&String::from_utf8_lossy(&b), fd).await; s.over.unwrap_or(r) } Some(_) => { let env = sh.exported.iter().filter_map(|n| Some(format!("{n}={}", sh.vars.get(n)?))).collect(); exec::program(cx, p, sh.cwd.clone(), a, env, fd).await } None => { fd.e.write(cx, format!("/system/bin/sh: {full}: inaccessible or not found\n").as_bytes()).await; 127 } };
    }
    match name.as_str() {
        // ---- the shell's own words ----
        ":" | "true" | "chcon" | "chown" | "chgrp" | "restorecon" | "sync" | "umask" => 0,
        "false" => 1,
        "pwd" => say(format!("{}\n", sh.cwd)).await,
        "cd" => { let t = match a.get(1).map(|x| x.as_str()) { None => sh.vars.get("HOME").cloned().unwrap_or("/".into()), Some("-") => sh.vars.get("OLDPWD").cloned().unwrap_or("/".into()), Some(d) => d.into() }; let p = sh.path(&t); match stat(cx, &p, true) { Ok(s) if s.mode & 0o170000 == S_DIR => { let o = std::mem::replace(&mut sh.cwd, p); sh.set("OLDPWD", &o); 0 } r => { fd.e.write(cx, format!("/system/bin/sh: cd: {t}: {}\n", strerror(r.err().unwrap_or(20))).as_bytes()).await; 2 } } }
        "echo" => {
            let (mut i, mut nl, mut esc) = (1, true, false);
            while let Some(x) = a.get(i) { if x.len() > 1 && x.starts_with('-') && x[1..].chars().all(|c| "neE".contains(c)) { for c in x[1..].chars() { match c { 'n' => nl = false, 'e' => esc = true, _ => esc = false } } i += 1; } else { break; } }
            let t = a[i.min(a.len())..].join(" ");
            let mut b = if esc { unescape(&t) } else { t.into_bytes() };
            if nl { b.push(b'\n'); }
            fd.o.write(cx, &b).await;
            0
        }
        "printf" => { fd.o.write(cx, &printf(&a[1..])).await; 0 }
        "test" | "[" | "[[" => {
            let mut v = &a[1..];
            if name != "test" { if v.last().map_or(true, |x| x != "]" && x != "]]") { fd.e.write(cx, b"/system/bin/sh: [: missing ]\n").await; return 2; } v = &v[..v.len() - 1]; }
            match test(cx, sh, v, &fd) { Ok(b) => !b as i32, Err(e) => { fd.e.write(cx, format!("/system/bin/sh: {name}: {e}\n").as_bytes()).await; 2 } }
        }
        "export" | "local" | "readonly" => {
            if a.len() == 1 || a[1] == "-p" { for k in sh.exported.clone() { w.put(format!("export {k}={}\n", sh.vars.get(&k).map_or("", |x| x))).await; } w.end().await; return 0; }
            for x in &a[1..] { let (k, v) = x.split_once('=').map_or((x.as_str(), None), |(k, v)| (k, Some(v))); if let Some(v) = v { sh.set(k, v); } if name == "export" { sh.exported.insert(k.into()); } }
            0
        }
        "unset" => { for x in &a[1..] { sh.vars.remove(x); sh.exported.remove(x); } 0 }
        "set" => {
            if a.len() == 1 { for (k, v) in sh.vars.clone() { w.put(format!("{k}={v}\n")).await; } w.end().await; return 0; }
            let mut i = 1;
            while let Some(x) = a.get(i) { if x == "--" { i += 1; sh.args.truncate(1); break; } if x == "-o" || x == "+o" { i += 2; continue; } if let Some(f) = x.strip_prefix('-') { for c in f.chars() { if !sh.flags.contains(c) { sh.flags.push(c); } } } else if let Some(f) = x.strip_prefix('+') { sh.flags.retain(|c| !f.contains(c)); } else { sh.args.truncate(1); break; } i += 1; }
            sh.args.extend_from_slice(a.get(i..).unwrap_or(&[]));
            0
        }
        "shift" => { let n = a.get(1).and_then(|x| x.parse().ok()).unwrap_or(1usize); if n >= sh.args.len() { sh.args.truncate(1); return 1; } sh.args.drain(1..=n); 0 }
        "exit" | "return" => { let c = a.get(1).and_then(|x| x.parse::<i32>().ok()).unwrap_or(sh.status) & 255; if name == "exit" { sh.over = Some(c); } else { sh.back = Some(c); } c }
        "break" | "continue" => { sh.jump = Some((a.get(1).and_then(|x| x.parse().ok()).unwrap_or(1), name == "continue")); 0 }
        "read" => {
            let (_, v) = opts(&a, "pndt");
            let mut l = vec![];
            let mut end = false;
            loop { let b = fd.i.read(cx, 1).await; if b.is_empty() { end = true; break; } if b[0] == b'\n' { break; } l.push(b[0]); }
            let raw = a.iter().any(|x| x == "-r");
            let mut t = String::from_utf8_lossy(&l).into_owned();
            if !raw { t = t.replace('\\', ""); }
            let sep = sh.vars.get("IFS").cloned().unwrap_or(" \t\n".into());
            let v = if v.is_empty() { vec!["REPLY".to_string()] } else { v };
            let mut r = t.trim_start_matches(|c: char| sep.contains(c) && c.is_whitespace()).to_string();
            for (i, k) in v.iter().enumerate() {
                if i + 1 == v.len() { let x = r.trim_end_matches(|c: char| sep.contains(c)).to_string(); sh.set(k, &x); break; }
                let (x, y) = r.split_once(|c: char| sep.contains(c)).map_or((r.clone(), String::new()), |(x, y)| (x.into(), y.trim_start_matches(|c: char| sep.contains(c) && c.is_whitespace()).into()));
                sh.set(k, &x);
                r = y;
            }
            (end && l.is_empty()) as i32
        }
        "eval" => { let t = a[1..].join(" "); sh.eval(&t, fd).await }
        "exec" => { if a.len() == 1 { return 0; } let r = sh.call(a[1..].to_vec(), fd).await; sh.over = Some(r); r }
        "." | "source" => { let p = sh.path(a.get(1).map_or("", |x| x)); match cx.vm().ext.files.slurp(&p) { Some(b) => { let t = String::from_utf8_lossy(&b).into_owned(); sh.eval(&t, fd).await } None => { fd.e.write(cx, format!("/system/bin/sh: .: {p}: No such file or directory\n").as_bytes()).await; 1 } } }
        "command" | "type" | "which" => {
            let v: Vec<&String> = a[1..].iter().filter(|x| !x.starts_with('-')).collect();
            if name == "command" && !a.iter().any(|x| x == "-v" || x == "-V") { if v.is_empty() { return 0; } return sh.call(a[1..].to_vec(), fd).await; }
            let mut r = 0;
            for x in v { if name != "which" && BUILTIN.contains(&x.as_str()) { say(if name == "type" { format!("{x} is a shell builtin\n") } else { format!("{x}\n") }).await; } else if let Some(p) = find(cx, x) { say(if name == "type" { format!("{x} is {p}\n") } else { format!("{p}\n") }).await; } else { r = 1; if name == "type" { say(format!("{x} not found\n")).await; r = 127; } } }
            r
        }
        "sh" => {
            let mut s = sh.clone();
            let mut i = 1;
            let mut cmd = None;
            while let Some(x) = a.get(i) { if x == "-c" { cmd = a.get(i + 1).cloned(); i += 2; break; } if x.starts_with('-') && x.len() > 1 { if x[1..].contains('c') { cmd = a.get(i + 1).cloned(); i += 2; break; } for c in x[1..].chars() { s.flags.push(c); } i += 1; } else { break; } }
            if let Some(c) = cmd { s.args = std::iter::once(a.get(i).cloned().unwrap_or("sh".into())).chain(a.get(i + 1..).unwrap_or(&[]).iter().cloned()).collect(); let r = s.eval(&c, fd).await; return s.over.unwrap_or(r); }
            if let Some(f) = a.get(i) { let p = s.path(f); s.args = a[i..].to_vec(); return match cx.vm().ext.files.slurp(&p) { Some(b) => { let r = s.eval(&String::from_utf8_lossy(&b), fd).await; s.over.unwrap_or(r) } None => { fd.e.write(cx, format!("sh: {f}: No such file or directory\n").as_bytes()).await; 127 } }; }
            super::sh::program(&mut s, fd).await
        }
        "toybox" => { if a.len() == 1 { return say(names().collect::<Vec<_>>().join(" ") + "\n").await; } sh.call(a[1..].to_vec(), fd).await }
        "time" => { let t = cx.vm().host.now(); let r = if a.len() > 1 { sh.call(a[1..].to_vec(), fd.clone()).await } else { 0 }; let s = (cx.vm().host.now() - t) as f64 / 1e9; fd.e.write(cx, format!("    {}m{:05.2}s real     0m00.00s user     0m00.00s system\n", s as i64 / 60, s % 60.).as_bytes()).await; r }
        "nohup" => if a.len() > 1 { sh.call(a[1..].to_vec(), fd).await } else { 1 },
        "timeout" => {
            let (o, r) = opts(&a, "sk");
            let _ = o;
            if r.len() < 2 { return err("needs 2 arguments".into()).await; }
            let ms = secs(&r[0]);
            let c = cx.clone();
            let mut t: Pin<Box<dyn Future<Output = ()>>> = Box::pin(async move { c.sleep(ms).await });
            let mut j = sh.call(r[1..].to_vec(), fd);
            poll_fn(|w| { if let Poll::Ready(r) = j.as_mut().poll(w) { return Poll::Ready(r); } if t.as_mut().poll(w).is_ready() { Poll::Ready(124) } else { Poll::Pending } }).await
        }
        "env" | "printenv" => {
            let mut s = sh.clone();
            let mut i = 1;
            while let Some(x) = a.get(i) { if x == "-i" { s.vars.clear(); } else if let Some((k, v)) = x.split_once('=') { s.set(k, v); s.exported.insert(k.into()); } else { break; } i += 1; }
            if name == "env" && i < a.len() { return s.call(a[i..].to_vec(), fd).await; }
            if let Some(k) = a.get(i) { return match s.vars.get(k) { Some(v) => say(format!("{v}\n")).await, None => 1 }; }
            for k in &s.exported { if let Some(v) = s.vars.get(k) { w.put(format!("{k}={v}\n")).await; } }
            w.end().await;
            0
        }
        "xargs" => {
            let (o, r) = opts(&a, "nIP");
            let n = o.iter().find(|x| x.0 == 'n').and_then(|x| x.1.parse::<usize>().ok()).unwrap_or(usize::MAX);
            let rep = o.iter().find(|x| x.0 == 'I').map(|x| x.1.clone());
            let zero = o.iter().any(|x| x.0 == '0');
            let mut t = vec![];
            loop { let b = fd.i.read(cx, 4096).await; if b.is_empty() { break; } t.extend(b); }
            let t = String::from_utf8_lossy(&t).into_owned();
            let v: Vec<String> = if zero { t.split('\0').filter(|x| !x.is_empty()).map(|x| x.into()).collect() } else if rep.is_some() { t.lines().filter(|x| !x.trim().is_empty()).map(|x| x.trim().into()).collect() } else { t.split_whitespace().map(|x| x.trim_matches(|c| c == '"' || c == '\'').into()).collect() };
            let base = if r.is_empty() { vec!["echo".to_string()] } else { r };
            let none = Fds { i: Io::Null, ..fd.clone() };
            let mut e = 0;
            if let Some(p) = rep { for x in v { let c = base.iter().map(|b| b.replace(&p, &x)).collect(); if sh.call(c, none.clone()).await != 0 { e = 123; } } }
            else if v.is_empty() { if !o.iter().any(|x| x.0 == 'r') { e = sh.call(base, none).await; } }
            else { for c in v.chunks(n.clamp(1, 500)) { let c = base.iter().chain(c).cloned().collect(); if sh.call(c, none.clone()).await != 0 { e = 123; } } }
            e
        }
        // ---- files ----
        "ls" => ls(cx, sh, &a, &fd).await,
        "cat" | "more" | "tee" if name != "tee" => {
            let (_, f) = opts(&a, "");
            let mut r = 0;
            for x in if f.is_empty() { vec!["-".to_string()] } else { f } {
                match open(sh, &x) { Ok(i) => loop { let b = i.read(cx, 16 << 10).await; if b.is_empty() { break; } if !fd.o.write(cx, &b).await { return 141; } }, Err(e) => r = err(format!("{x}: {}", strerror(e))).await }
            }
            r
        }
        "tee" => {
            let (o, f) = opts(&a, "");
            let app = o.iter().any(|x| x.0 == 'a');
            let mut v = vec![];
            for x in f { match File::open(cx, &sh.path(&x), if app { 0o2101 } else { 0o1101 }, 0o666) { Ok(f) => v.push(Io::File(Rc::new(f), Default::default(), app)), Err(e) => { err(format!("{x}: {}", strerror(e))).await; } } }
            loop { let b = fd.i.read(cx, 16 << 10).await; if b.is_empty() { break; } for f in &v { f.write(cx, &b).await; } fd.o.write(cx, &b).await; }
            0
        }
        "mkdir" => {
            let (o, f) = opts(&a, "m");
            let mut r = 0;
            for x in f { let p = sh.path(&x); let e = if o.iter().any(|x| x.0 == 'p') { mkdirs(cx, &p) } else { cx.vm().ext.files.fs.mkdir(&p) }; if let Err(e) = e { r = err(format!("'{x}': {}", strerror(e))).await; } }
            r
        }
        "rm" | "rmdir" => {
            let (o, f) = opts(&a, "");
            let (rec, force) = (o.iter().any(|x| "rR".contains(x.0)), o.iter().any(|x| x.0 == 'f'));
            let mut r = 0;
            for x in f {
                let p = sh.path(&x);
                if ROOTS.contains(&p.as_str()) { r = err(format!("{x}: Operation not permitted")).await; continue; }
                let e = if rec { remove(cx, &p) } else { let d = name == "rmdir"; if !d && dir(cx, &p) { Err(21) } else { cx.vm().ext.files.fs.remove(&p, Some(d)) } };
                if let Err(e) = e { if !(force && e == 2) { r = err(format!("{x}: {}", strerror(e))).await; } }
            }
            r
        }
        "mv" | "cp" => {
            let (o, mut f) = opts(&a, "t");
            if f.len() < 2 { return err("needs 2 arguments".into()).await; }
            let to = f.pop().unwrap();
            let into = dir(cx, &sh.path(&to));
            if f.len() > 1 && !into { return err(format!("'{to}' not directory")).await; }
            let mut r = 0;
            for x in f {
                let p = sh.path(&x);
                let q = if into { format!("{}/{}", sh.path(&to), p.rsplit('/').next().unwrap()) } else { sh.path(&to) };
                if name == "mv" { if let Err(e) = cx.vm().ext.files.fs.rename(&p, &q) { if e != 30 && e != 18 { r = err(format!("bad '{x}': {}", strerror(e))).await; continue; } if let Err(e) = copy(cx, &p, &q, true).await.and_then(|_| remove(cx, &p)) { r = err(format!("bad '{x}': {}", strerror(e))).await; } } continue; }
                let rec = o.iter().any(|x| "rRa".contains(x.0));
                if !rec && dir(cx, &p) { r = err(format!("Skipped dir '{x}'")).await; continue; }
                if let Err(e) = copy(cx, &p, &q, rec).await { r = err(format!("bad '{x}': {}", strerror(e))).await; }
            }
            r
        }
        "touch" => { let (_, f) = opts(&a, "tdr"); let mut r = 0; for x in f { let p = sh.path(&x); let now = cx.vm().host.wall_ms(); if stat(cx, &p, true).is_err() { if let Err(e) = File::open(cx, &p, 0o101, 0o666) { r = err(format!("'{x}': {}", strerror(e))).await; continue; } } let _ = cx.vm().ext.files.fs.set_mtime(&p, now); } r }
        "chmod" => {
            // (-x may be what somebody wants of the files)
            let (o, f): (Vec<&String>, Vec<&String>) = a[1..].iter().partition(|x| x.len() > 1 && x.starts_with('-') && x[1..].chars().all(|c| "Rfv".contains(c)));
            if f.len() < 2 { return err("needs 2 arguments".into()).await; }
            if rights(f[0], 0).is_none() { return err(format!("bad mode '{}'", f[0])).await; }
            let (deep, mut r) = (o.iter().any(|x| x.contains('R')), 0);
            let mut l: Vec<String> = f[1..].iter().map(|x| x.to_string()).collect();
            while let Some(x) = l.pop() {
                let p = sh.path(&x);
                let done = stat(cx, &p, true).and_then(|s| { crate::a64::proc::chmod(cx.vm(), &p, rights(f[0], s.mode).unwrap_or(s.mode))?; Ok(s.mode & 0o170000 == S_DIR) });
                match done {
                    Err(e) => r = err(format!("{x}: {}", strerror(e))).await,
                    // (links in there are left alone)
                    Ok(true) if deep => for n in list(cx, &p).unwrap_or_default() { if stat(cx, &format!("{p}/{n}"), false).is_ok_and(|s| s.mode & 0o170000 != 0o120000) { l.push(format!("{x}/{n}")); } },
                    _ => {}
                }
            }
            r
        }
        "ln" => {
            let (o, mut f) = opts(&a, "");
            if !o.iter().any(|x| x.0 == 's') { return err("Tinydroid's storage has only symbolic links (-s)".into()).await; }
            if f.len() != 2 { return err("needs 2 arguments".into()).await; }
            let (to, x) = (f.remove(0), f.remove(0));
            let mut p = sh.path(&x);
            if dir(cx, &p) && !o.iter().any(|x| x.0 == 'n') { p = format!("{p}/{}", to.trim_end_matches('/').rsplit('/').next().unwrap()); }
            if o.iter().any(|x| x.0 == 'f') { let _ = cx.vm().ext.files.fs.remove(&p, Some(false)); }
            match cx.vm().ext.files.fs.symlink(&to, &p) { Ok(()) => 0, Err(e) => err(format!("cannot create symlink from '{to}' to '{x}': {}", strerror(e))).await }
        }
        "readlink" | "realpath" => { let (o, f) = opts(&a, ""); let mut r = 0; for x in f { let p = sh.path(&x); if name == "readlink" && !o.iter().any(|x| x.0 == 'f') { match cx.vm().ext.files.fs.readlink(&p) { Ok(t) => { say(format!("{t}\n")).await; } Err(_) => r = 1 } } else { say(format!("{}\n", p.strip_prefix("/sdcard").map_or(p.clone(), |x| format!("/storage/emulated/0{x}")))).await; } } r }
        "basename" => { let b = a.get(1).map_or("", |x| x.trim_end_matches('/')).rsplit('/').next().unwrap_or("").to_string(); let b = a.get(2).and_then(|s| b.strip_suffix(s.as_str())).unwrap_or(&b).to_string(); say(format!("{b}\n")).await }
        "dirname" => { let p = a.get(1).map_or("", |x| x.trim_end_matches('/')); say(format!("{}\n", p.rsplit_once('/').map_or(".", |x| if x.0.is_empty() { "/" } else { x.0 }))).await }
        "stat" => {
            let (o, f) = opts(&a, "c");
            let mut r = 0;
            for x in f {
                let p = sh.path(&x);
                let s = match stat(cx, &p, true) { Ok(s) => s, Err(e) => { r = err(format!("'{x}': {}", strerror(e))).await; continue; } };
                let t = s.mtime.div_euclid(1000);
                let z = zone(cx, t);
                let d = date(t + z);
                let when = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}000000 {:+05}", d[0], d[1], d[2], d[3], d[4], d[5], s.mtime.rem_euclid(1000), z / 3600 * 100 + z / 60 % 60);
                let (u, g) = owner(&p);
                let kind = match s.mode & 0o170000 { 0o040000 => "directory", 0o020000 => "character device", _ if s.size == 0 => "regular empty file", _ => "regular file" };
                if let Some((_, f)) = o.iter().find(|x| x.0 == 'c') {
                    let (mut t, mut c) = (String::new(), f.chars());
                    while let Some(k) = c.next() { if k != '%' { t.push(k); continue; } t.push_str(&match c.next().unwrap_or('%') { 'n' => x.clone(), 's' => s.size.to_string(), 'a' => format!("{:o}", s.mode & 0o7777), 'A' => mode_text(s.mode), 'Y' | 'X' | 'Z' => (s.mtime / 1000).to_string(), 'y' | 'x' | 'z' => when.clone(), 'F' => kind.into(), 'u' => u.to_string(), 'g' => g.to_string(), 'U' => user(u), 'G' => group(g), 'i' => s.ino.to_string(), 'h' => s.nlink.to_string(), 'b' => ((s.size + 4095) / 4096 * 8).to_string(), 'B' => "512".into(), 'f' => format!("{:x}", s.mode), '%' => "%".into(), k => format!("%{k}") }); }
                    say(t + "\n").await;
                } else { say(format!("  File: {x}\n  Size: {}\t Blocks: {}\t IO Blocks: 4096\t{kind}\nDevice: fe01h/65025d\t Inode: {}\t Links: {}\nAccess: ({:04o}/{})\tUid: ({u:5}/{:>8})\tGid: ({g:5}/{:>8})\nAccess: {when}\nModify: {when}\nChange: {when}\n", s.size, (s.size + 4095) / 4096 * 8, s.ino, s.nlink, s.mode & 0o7777, mode_text(s.mode), user(u), group(g))).await; }
            }
            r
        }
        "du" => {
            let (o, f) = opts(&a, "d");
            let has = |c| o.iter().any(|x| x.0 == c);
            let depth = if has('s') { 0 } else { o.iter().find(|x| x.0 == 'd').and_then(|x| x.1.parse().ok()).unwrap_or(99) };
            let mut r = 0;
            for x in if f.is_empty() { vec![".".to_string()] } else { f } {
                // folders after what is in them
                let mut st = vec![(x.clone(), 0usize, false)];
                let mut sums: Vec<u64> = vec![];
                if let Err(e) = stat(cx, &sh.path(&x), false) { r = err(format!("{x}: {}", strerror(e))).await; continue; }
                while let Some((n, d, done)) = st.pop() {
                    let p = sh.path(&n);
                    let s = stat(cx, &p, false).unwrap_or_default();
                    let is = s.mode & 0o170000 == S_DIR;
                    if is && !done { sums.push(0); st.push((n.clone(), d, true)); for k in list(cx, &p).unwrap_or_default().into_iter().rev() { st.push((format!("{}/{k}", n.trim_end_matches('/')), d + 1, false)); } cx.turn().await; continue; }
                    let k = if is { sums.pop().unwrap_or(0) + 4 } else { (s.size + 4095) / 4096 * 4 };
                    if let Some(u) = sums.last_mut() { *u += k; }
                    if d <= depth && (is || has('a') || d == 0) { w.put(if has('h') { format!("{}\t{n}\n", human(k * 1024)) } else { format!("{k}\t{n}\n") }).await; }
                }
            }
            w.end().await;
            r
        }
        "df" => {
            let h = a.iter().any(|x| x.starts_with('-') && x.contains('h'));
            let (free, all) = cx.vm().ext.files.fs.space();
            say(if h { format!("Filesystem      Size  Used Avail Use% Mounted on\n/dev/block/dm-0  {:>4} {:>5} {:>5}   0% /\n", human(all), human(all - free), human(free)) } else { format!("Filesystem     1K-blocks     Used Available Use% Mounted on\n/dev/block/dm-0 {:>9} {:>8} {:>9} {:>3}% /data\n", all >> 10, (all - free) >> 10, free >> 10, (all - free) * 100 / all.max(1)) }).await
        }
        "find" => find_files(cx, sh, &a, &fd).await,
        "dd" => {
            let g = |k: &str| a.iter().find_map(|x| x.strip_prefix(k).map(|x| x.to_string()));
            let size = |s: String| { let (n, u) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len())); n.parse::<u64>().unwrap_or(0) * match u.to_lowercase().chars().next() { Some('k') => 1 << 10, Some('m') => 1 << 20, Some('g') => 1 << 30, _ => 1 } };
            let bs = g("bs=").map_or(512, size).max(1);
            let mut left = g("count=").map_or(u64::MAX, |c| size(c).saturating_mul(bs));
            let i = match g("if=") { Some(f) => match open(sh, &f) { Ok(i) => i, Err(e) => return err(format!("{f}: {}", strerror(e))).await }, None => fd.i.clone() };
            if let (Io::File(_, at, _), Some(s)) = (&i, g("skip=")) { at.set(size(s) * bs); }
            let o = match g("of=") { Some(f) => match File::open(cx, &sh.path(&f), if g("conv=").map_or(false, |x| x.contains("notrunc")) || g("seek=").is_some() { 0o101 } else { 0o1101 }, 0o666) { Ok(x) => Io::File(Rc::new(x), Rc::new(Cell::new(g("seek=").map_or(0, size) * bs)), false), Err(e) => return err(format!("{f}: {}", strerror(e))).await }, None => fd.o.clone() };
            let (mut n, t) = (0u64, cx.vm().host.now());
            while left > 0 { let b = i.read(cx, left.min(16 << 10) as usize).await; if b.is_empty() { break; } left -= b.len() as u64; n += b.len() as u64; if !o.write(cx, &b).await { break; } }
            let s = (cx.vm().host.now() - t) as f64 / 1e9;
            fd.e.write(cx, format!("{}+{} records in\n{0}+{1} records out\n{n} bytes ({}) copied, {s:.3} s, {}/s\n", n / bs, (n % bs != 0) as i32, human(n), human((n as f64 / s.max(1e-6)) as u64)).as_bytes()).await;
            0
        }
        "mktemp" => { let (o, f) = opts(&a, "p"); let mut b = [0u8; 5]; cx.vm().host.random(&mut b); let x: String = b.iter().map(|b| (b'a' + b % 26) as char).collect(); let t = f.first().map_or(format!("/data/local/tmp/tmp.{x}"), |t| t.replace("XXXXXX", &x)); let p = sh.path(&t); if o.iter().any(|x| x.0 == 'd') { let _ = mkdirs(cx, &p); } else { drop(File::open(cx, &p, 0o1101, 0o600)); } say(format!("{p}\n")).await }
        "file" => { let mut r = 0; for x in &a[1..] { let p = sh.path(x); let t = if dir(cx, &p) { "directory" } else { let mut b = [0u8; 16]; match File::open(cx, &p, 0, 0) { Ok(f) => { let n = f.read(0, &mut b).unwrap_or(0); match &b[..n] { [] => "empty", [0x7f, b'E', b'L', b'F', 2, ..] => "ELF shared object, 64-bit LSB arm64", [0x7f, b'E', b'L', b'F', ..] => "ELF shared object, 32-bit", [b'P', b'K', 3, 4, ..] => "Zip archive data", [0x89, b'P', b'N', b'G', ..] => "PNG image data", [b'd', b'e', b'x', b'\n', ..] => "Android dex file", [0xff, 0xd8, ..] => "JPEG image data", b if b.iter().all(|c| *c >= 32 || matches!(c, 9 | 10 | 13)) => "ASCII text", _ => "data" } } Err(_) => { r = 1; "cannot open" } } }; say(format!("{x}: {t}\n")).await; } r }
        "cmp" => { let (f, g) = match (open(sh, a.get(1).map_or("", |x| x)), open(sh, a.get(2).map_or("", |x| x))) { (Ok(f), Ok(g)) => (f, g), _ => return err("No such file or directory".into()).await }; let (mut at, mut line) = (0u64, 1); loop { let (x, y) = (f.read(cx, 4096).await, g.read(cx, 4096).await); if let Some(i) = x.iter().zip(&y).position(|(a, b)| a != b) { line += x[..i].iter().filter(|c| **c == b'\n').count(); return say(format!("{} {} differ: char {}, line {line}\n", a[1], a[2], at + i as u64 + 1)).await + 1; } if x.len() != y.len() { return err(format!("EOF on {}", if x.len() < y.len() { &a[1] } else { &a[2] })).await; } if x.is_empty() { return 0; } line += x.iter().filter(|c| **c == b'\n').count(); at += x.len() as u64; } }
        "md5sum" | "sha1sum" | "sha256sum" => {
            let k = match name.as_str() { "md5sum" => crate::crypto::MD5, "sha1sum" => crate::crypto::SHA1, _ => crate::crypto::SHA256 };
            let (o, f) = opts(&a, "");
            let mut r = 0;
            for x in if f.is_empty() { vec!["-".to_string()] } else { f } {
                match open(sh, &x) { Ok(i) => { let mut h = crate::crypto::Hash::new(k); let mut n = 0; loop { let b = i.read(cx, 32 << 10).await; if b.is_empty() { break; } h.update(&b); n += 1; if n % 32 == 0 { cx.turn().await; } } let t: String = h.finish().iter().map(|b| format!("{b:02x}")).collect(); say(if o.iter().any(|x| x.0 == 'b') { format!("{t}\n") } else { format!("{t}  {x}\n") }).await; } Err(e) => r = err(format!("{x}: {}", strerror(e))).await }
            }
            r
        }
        // ---- text ----
        "head" | "tail" => {
            let mut b: Vec<String> = a.clone();
            // -5 is short for -n 5
            for x in b.iter_mut().skip(1) { if x.len() > 1 && x.starts_with('-') && x[1..].chars().all(|c| c.is_ascii_digit()) { *x = format!("-n{}", &x[1..]); } }
            let (o, f) = opts(&b, "nc0");
            let v = |c| o.iter().rev().find(|x| x.0 == c).map(|x| x.1.clone());
            let (n, bytes) = match v('c') { Some(c) => (c, true), None => (v('n').unwrap_or("10".into()), false) };
            let (plus, n) = (n.starts_with('+'), n.trim_start_matches(['+', '-']).parse::<usize>().unwrap_or(10));
            let many = f.len() > 1;
            let mut r = 0;
            for x in if f.is_empty() { vec!["-".to_string()] } else { f } {
                let i = match open(sh, &x) { Ok(i) => i, Err(e) => { r = err(format!("{x}: {}", strerror(e))).await; continue; } };
                if many { w.put(format!("==> {x} <==\n")).await; }
                if name == "head" {
                    if bytes { let mut k = n; while k > 0 { let b = i.read(cx, k.min(16 << 10)).await; if b.is_empty() { break; } k -= b.len(); w.put(&b).await; } }
                    else { let mut l = L::new(cx, i); for _ in 0..n { match l.next().await { Some(x) => { w.put(x).await; } None => break } } }
                    continue;
                }
                if bytes { let mut q: VecDeque<u8> = VecDeque::new(); let mut at = 0; loop { let b = i.read(cx, 16 << 10).await; if b.is_empty() { break; } if plus { let s = (n.max(1) - 1usize).saturating_sub(at).min(b.len()); w.put(&b[s..]).await; at += b.len(); continue; } q.extend(b); while q.len() > n { q.pop_front(); } } let v: Vec<u8> = q.into(); w.put(v).await; }
                else { let mut l = L::new(cx, i.clone()); let mut q: VecDeque<Vec<u8>> = VecDeque::new(); let mut k = 0; while let Some(x) = l.next().await { k += 1; if plus { if k >= n { w.put(x).await; } continue; } q.push_back(x); if q.len() > n { q.pop_front(); } } for x in q { w.put(x).await; } }
                w.end().await;
                if o.iter().any(|x| "fF".contains(x.0)) { if let Io::File(..) = i { while !cx.leaving() { let b = i.read(cx, 16 << 10).await; if b.is_empty() { cx.sleep(300_000_000).await; } else if !fd.o.write(cx, &b).await { break; } } } }
            }
            w.end().await;
            r
        }
        "wc" => {
            let (o, f) = opts(&a, "");
            let has = |c| o.iter().any(|x| x.0 == c);
            let all = o.is_empty();
            let mut r = 0;
            let mut sum = [0u64; 4];
            let many = f.len() > 1;
            let row = |c: [u64; 4], n: &str| { let v: Vec<String> = [(has('l') || all, c[0]), (has('w') || all, c[1]), (has('c') || all, c[2]), (has('m'), c[3])].iter().filter(|x| x.0).map(|x| x.1.to_string()).collect(); let t = v.join(" "); if n == "-" { format!("{t}\n") } else { format!("{t} {n}\n") } };
            for x in if f.is_empty() { vec!["-".to_string()] } else { f } {
                let i = match open(sh, &x) { Ok(i) => i, Err(e) => { r = err(format!("{x}: {}", strerror(e))).await; continue; } };
                let (mut c, mut in_word) = ([0u64; 4], false);
                loop { let b = i.read(cx, 16 << 10).await; if b.is_empty() { break; } c[2] += b.len() as u64; for k in &b { if *k == b'\n' { c[0] += 1; } if *k & 0xc0 != 0x80 { c[3] += 1; } let s = k.is_ascii_whitespace(); if !s && !in_word { c[1] += 1; } in_word = !s; } }
                for k in 0..4 { sum[k] += c[k]; }
                say(row(c, &x)).await;
            }
            if many { say(row(sum, "total")).await; }
            r
        }
        "grep" | "egrep" | "fgrep" => grep(cx, sh, &a, &name, &fd).await,
        "sort" => {
            let (o, f) = opts(&a, "ktTSo");
            let has = |c| o.iter().any(|x| x.0 == c);
            let mut v: Vec<Vec<u8>> = vec![];
            let mut r = 0;
            for x in if f.is_empty() { vec!["-".to_string()] } else { f } { match open(sh, &x) { Ok(i) => { let mut l = L::new(cx, i); while let Some(x) = l.next().await { v.push(chop(&x).to_vec()); } } Err(e) => r = err(format!("{x}: {}", strerror(e))).await } }
            let sep = o.iter().find(|x| x.0 == 't').and_then(|x| x.1.bytes().next());
            let keys: Vec<(usize, usize, bool, bool)> = o.iter().filter(|x| x.0 == 'k').map(|x| { let (a, b) = x.1.split_once(',').unwrap_or((&x.1, "")); let d = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<usize>().ok(); (d(a).unwrap_or(1).max(1), d(b).unwrap_or(usize::MAX), x.1.contains('n') || has('n') || x.1.contains('h'), x.1.contains('r')) }).collect();
            let field = |l: &[u8], a: usize, b: usize| -> Vec<u8> { let p: Vec<&[u8]> = match sep { Some(s) => l.split(|c| *c == s).collect(), None => l.split(|c| c.is_ascii_whitespace()).filter(|x| !x.is_empty()).collect() }; p.iter().skip(a - 1).take(b.saturating_sub(a - 1)).copied().collect::<Vec<_>>().join(&sep.unwrap_or(b' ')) };
            let val = |l: &[u8]| -> f64 { let t = String::from_utf8_lossy(l); let t = t.trim_start(); let e = t.char_indices().take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || *i == 0 && "+-".contains(*c)).map(|x| x.0 + 1).last().unwrap_or(0); t[..e].parse::<f64>().unwrap_or(0.) * match t[e..].chars().next() { Some('K') if has('h') => 1024., Some('M') if has('h') => 1048576., Some('G') if has('h') => 1073741824., _ => 1. } };
            let low = |l: &[u8]| if has('f') { l.to_ascii_lowercase() } else { l.to_vec() };
            let by = |x: &Vec<u8>, y: &Vec<u8>| {
                for (a, b, n, r) in &keys { let (p, q) = (field(x, *a, *b), field(y, *a, *b)); let c = if *n { val(&p).total_cmp(&val(&q)) } else { low(&p).cmp(&low(&q)) }; if c.is_ne() { return if *r { c.reverse() } else { c }; } }
                if !keys.is_empty() && has('s') { return std::cmp::Ordering::Equal; }
                if has('V') { let split = |l: &[u8]| -> Vec<(u64, String)> { String::from_utf8_lossy(l).split_inclusive(|c: char| !c.is_ascii_digit()).map(|p| (p.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(0), p.trim_start_matches(|c: char| c.is_ascii_digit()).into())).collect() }; let c = split(x).cmp(&split(y)); if c.is_ne() { return c; } }
                if has('n') || has('h') { let c = val(x).total_cmp(&val(y)); if c.is_ne() { return c; } }
                low(x).cmp(&low(y)).then_with(|| x.cmp(y))
            };
            v.sort_by(|x, y| if has('r') { by(y, x) } else { by(x, y) });
            if has('u') { v.dedup_by(|x, y| if !keys.is_empty() { keys.iter().all(|k| field(x, k.0, k.1) == field(y, k.0, k.1)) } else if has('n') { val(x) == val(y) } else { low(x) == low(y) }); }
            for mut x in v { x.push(b'\n'); if !w.put(x).await { break; } }
            w.end().await;
            r
        }
        "uniq" => {
            let (o, f) = opts(&a, "fsw");
            let has = |c| o.iter().any(|x| x.0 == c);
            let mut l = L::new(cx, match f.first() { Some(x) => match open(sh, x) { Ok(i) => i, Err(e) => return err(format!("{x}: {}", strerror(e))).await }, None => fd.i.clone() });
            let mut last: Option<(Vec<u8>, usize)> = None;
            loop {
                let n = l.next().await.map(|x| chop(&x).to_vec());
                if let (Some(n), Some(p)) = (&n, &mut last) { if if has('i') { n.eq_ignore_ascii_case(&p.0) } else { *n == p.0 } { p.1 += 1; continue; } }
                if let Some((p, k)) = last.take() { if !(has('d') && k < 2 || has('u') && k > 1) { if has('c') { w.put(format!("{k:7} ")).await; } w.put(&p).await; w.put("\n").await; } }
                match n { Some(n) => last = Some((n, 1)), None => break }
            }
            w.end().await;
            0
        }
        "cut" => {
            let (o, f) = opts(&a, "dfcb");
            let sep = o.iter().find(|x| x.0 == 'd').and_then(|x| x.1.bytes().next()).unwrap_or(b'\t');
            let (by, spec) = match o.iter().find(|x| "fcb".contains(x.0)) { Some(x) => (x.0, x.1.clone()), None => return err("no -cbf".into()).await };
            let rs: Vec<(usize, usize)> = spec.split(',').map(|r| { let (a, b) = r.split_once('-').map_or((r, r), |x| x); (a.parse().unwrap_or(1), b.parse().unwrap_or(usize::MAX)) }).collect();
            let want = |i: usize| rs.iter().any(|r| r.0 <= i && i <= r.1);
            let only = o.iter().any(|x| x.0 == 's');
            for x in if f.is_empty() { vec!["-".to_string()] } else { f } {
                let mut l = L::new(cx, match open(sh, &x) { Ok(i) => i, Err(e) => return err(format!("{x}: {}", strerror(e))).await });
                while let Some(x) = l.next().await {
                    let x = chop(&x);
                    let mut o: Vec<u8> = match by { 'f' => { if !x.contains(&sep) { if only { continue; } x.to_vec() } else { x.split(|c| *c == sep).enumerate().filter(|(i, _)| want(i + 1)).map(|x| x.1).collect::<Vec<_>>().join(&sep) } } 'b' => x.iter().enumerate().filter(|(i, _)| want(i + 1)).map(|x| *x.1).collect(), _ => String::from_utf8_lossy(x).chars().enumerate().filter(|(i, _)| want(i + 1)).map(|x| x.1).collect::<String>().into_bytes() };
                    o.push(b'\n');
                    if !w.put(o).await { break; }
                }
            }
            w.end().await;
            0
        }
        "tr" => {
            let (o, r) = opts(&a, "");
            let has = |c| o.iter().any(|x| x.0 == c);
            let set = |s: &str| -> Vec<u8> {
                let mut s = s.to_string();
                for (k, v) in [("[:upper:]", "A-Z"), ("[:lower:]", "a-z"), ("[:digit:]", "0-9"), ("[:alpha:]", "A-Za-z"), ("[:alnum:]", "0-9A-Za-z"), ("[:space:]", " \\t\\n\\r\\v\\f"), ("[:punct:]", "!-/:-@[-`{-~"), ("[:cntrl:]", "\\000-\\037")] { s = s.replace(k, v); }
                let b = unescape(&s);
                let (mut v, mut i) = (vec![], 0);
                while i < b.len() { if i + 2 < b.len() && b[i + 1] == b'-' { v.extend(b[i]..=b[i + 2]); i += 3; } else { v.push(b[i]); i += 1; } }
                v
            };
            let mut x = set(r.first().map_or("", |x| x));
            if has('c') || has('C') { x = (0..=255u8).filter(|c| !x.contains(c)).collect(); }
            let y = r.get(1).map(|s| set(s));
            let sq = if has('s') { y.clone().unwrap_or(x.clone()) } else { vec![] };
            let mut last = None;
            loop {
                let b = fd.i.read(cx, 16 << 10).await;
                if b.is_empty() { break; }
                let mut o = Vec::with_capacity(b.len());
                for c in b {
                    let k = x.iter().position(|v| *v == c);
                    let c = match (k, &y) { (Some(_), _) if has('d') => continue, (Some(k), Some(y)) if !y.is_empty() => y[k.min(y.len() - 1)], _ => c };
                    if last == Some(c) && sq.contains(&c) { continue; }
                    last = Some(c);
                    o.push(c);
                }
                if !fd.o.write(cx, &o).await { break; }
            }
            0
        }
        "sed" => sed(cx, sh, &a, &fd).await,
        "rev" | "tac" | "nl" => {
            let (_, f) = opts(&a, "");
            let mut v = vec![];
            let mut k = 0;
            for x in if f.is_empty() { vec!["-".to_string()] } else { f } { let mut l = L::new(cx, match open(sh, &x) { Ok(i) => i, Err(e) => return err(format!("{x}: {}", strerror(e))).await }); while let Some(x) = l.next().await { k += 1; match name.as_str() { "tac" => v.push(x), "nl" => { w.put(format!("{k:6}\t")).await; w.put(x).await; } _ => { let t: String = String::from_utf8_lossy(chop(&x)).chars().rev().collect(); w.put(t + "\n").await; } } } }
            for x in v.iter().rev() { w.put(x).await; }
            w.end().await;
            0
        }
        "seq" => { let v: Vec<f64> = a[1..].iter().filter_map(|x| x.parse().ok()).collect(); let (s, d, e) = match v[..] { [e] => (1., 1., e), [s, e] => (s, 1., e), [s, d, e, ..] => (s, d, e), _ => return err("needs 1 argument".into()).await }; let mut x = s; while d != 0. && if d > 0. { x <= e + 1e-9 } else { x >= e - 1e-9 } { if !w.put(format!("{x}\n")).await { break; } x += d; } w.end().await; 0 }
        "yes" => { let t = if a.len() > 1 { a[1..].join(" ") } else { "y".into() } + "\n"; let t = t.repeat(4096 / t.len() + 1); while !cx.leaving() && fd.o.write(cx, t.as_bytes()).await {} 141 }
        "expr" => { let t = a[1..].join(" "); if a.len() == 4 && a[2] == "=" { return say(format!("{}\n", (a[1] == a[3]) as i32)).await + (a[1] != a[3]) as i32; } match super::sh::math(sh, &t) { Ok(v) => { say(format!("{v}\n")).await; (v == 0) as i32 } Err(_) if a.len() == 2 => say(format!("{}\n", a[1])).await, Err(e) => { err(e).await; 2 } } }
        "base64" => {
            let (o, f) = opts(&a, "w");
            let i = match f.first() { Some(x) => match open(sh, x) { Ok(i) => i, Err(e) => return err(format!("{x}: {}", strerror(e))).await }, None => fd.i.clone() };
            const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            if o.iter().any(|x| "dD".contains(x.0)) {
                let (mut n, mut k) = (0u32, 0);
                loop { let b = i.read(cx, 16 << 10).await; if b.is_empty() { break; } let mut v = vec![]; for c in b { if let Some(x) = T.iter().position(|t| *t == c) { n = n << 6 | x as u32; k += 1; if k == 4 { v.extend(&n.to_be_bytes()[1..]); k = 0; n = 0; } } } w.put(v).await; }
                if k > 1 { let n = n << (6 * (4 - k)); w.put(&n.to_be_bytes()[1..k]).await; }
                w.end().await;
                return 0;
            }
            let wrap = o.iter().find(|x| x.0 == 'w').and_then(|x| x.1.parse().ok()).unwrap_or(76usize);
            let (mut rest, mut col): (Vec<u8>, usize) = (vec![], 0);
            loop {
                let b = i.read(cx, 12 << 10).await;
                let end = b.is_empty();
                rest.extend(b);
                let k = if end { rest.len() } else { rest.len() / 3 * 3 };
                let mut v = vec![];
                for c in rest[..k].chunks(3) { let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32; for i in 0..4 { v.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] } else { b'=' }); col += 1; if col == wrap { v.push(b'\n'); col = 0; } } }
                rest.drain(..k);
                w.put(v).await;
                if end { break; }
            }
            if col > 0 { w.put("\n").await; }
            w.end().await;
            0
        }
        "xxd" => { let (o, f) = opts(&a, "lcgs"); let i = match f.first() { Some(x) => match open(sh, x) { Ok(i) => i, Err(e) => return err(format!("{x}: {}", strerror(e))).await }, None => fd.i.clone() }; let mut left = o.iter().find(|x| x.0 == 'l').and_then(|x| num(&x.1)).unwrap_or(i64::MAX) as usize; let (mut b, mut at): (Vec<u8>, usize) = (vec![], 0); loop { let d = i.read(cx, 4096.min(left)).await; let end = d.is_empty(); left -= d.len(); b.extend(d); while b.len() >= 16 || end && !b.is_empty() { let l: Vec<u8> = b.drain(..b.len().min(16)).collect(); if o.iter().any(|x| x.0 == 'p') { w.put(l.iter().map(|c| format!("{c:02x}")).collect::<String>() + "\n").await; } else { let h: String = l.chunks(2).map(|c| c.iter().map(|c| format!("{c:02x}")).collect::<String>() + " ").collect(); w.put(format!("{at:08x}: {h:<40} {}\n", l.iter().map(|c| if (32..127).contains(c) { *c as char } else { '.' }).collect::<String>())).await; } at += l.len(); } if end { break; } } w.end().await; 0 }
        // ---- the computer ----
        "sleep" => { let ns: u64 = a[1..].iter().map(|x| secs(x)).sum(); w.end().await; cx.sleep(ns).await; 0 }
        "date" => {
            let (o, r) = opts(&a, "drD");
            let mut s = cx.vm().host.wall_ms() / 1000;
            if let Some(d) = o.iter().find(|x| x.0 == 'd') { if let Ok(v) = d.1.trim_start_matches('@').parse() { s = v; } }
            if let Some(f) = o.iter().find(|x| x.0 == 'r') { match stat(cx, &sh.path(&f.1), true) { Ok(x) => s = x.mtime / 1000, Err(e) => return err(format!("{}: {}", f.1, strerror(e))).await } }
            let utc = o.iter().any(|x| x.0 == 'u');
            let (z, short) = if utc { (0, "UTC".to_string()) } else { let z = crate::zone::here(cx.vm(), s); (z.off, z.short.clone()) };
            say(strftime(r.iter().find_map(|x| x.strip_prefix('+')).unwrap_or("%a %b %e %H:%M:%S %Z %Y"), s, z, &short) + "\n").await
        }
        "uptime" => { let s = cx.vm().host.now() / 1_000_000_000; let t = cx.vm().host.wall_ms() / 1000; let d = date(t + zone(cx, t)); say(format!(" {:02}:{:02}:{:02} up {} min,  0 users,  load average: 0.10, 0.10, 0.10\n", d[3], d[4], d[5], s / 60)).await }
        "id" => {
            let (o, r) = opts(&a, "");
            let has = |c| o.iter().any(|x| x.0 == c);
            let u = match r.first() { Some(n) => match uid(n) { Some(u) => u, None => return err(format!("no such user '{n}'")).await }, None => sh.uid };
            let g = groups(u);
            let one = |x: &(u32, String)| if has('n') { x.1.clone() } else { x.0.to_string() };
            let full = |x: &(u32, String)| format!("{}({})", x.0, x.1);
            say(if has('Z') { context(u) } else if has('u') || has('g') { one(&g[0]) } else if has('G') { g.iter().map(one).collect::<Vec<_>>().join(" ") } else { format!("uid={0} gid={0} groups={1} context={2}", full(&g[0]), g.iter().map(full).collect::<Vec<_>>().join(","), context(u)) } + "\n").await
        }
        "whoami" => say(user(sh.uid) + "\n").await,
        "groups" => say(groups(sh.uid).into_iter().map(|g| g.1).collect::<Vec<_>>().join(" ") + "\n").await,
        "hostname" => say("tinydroid\n".into()).await,
        "uname" => { let v = [("s", "Linux"), ("n", "localhost"), ("r", "5.4.0-tinydroid"), ("v", "#1 SMP PREEMPT"), ("m", "aarch64"), ("o", "Android")]; let f: String = a[1..].iter().map(|x| x.trim_start_matches('-')).collect(); let f = if f.is_empty() { "s".into() } else if f.contains('a') { "snrvmo".into() } else { f }; say(v.iter().filter(|x| f.contains(x.0)).map(|x| x.1).collect::<Vec<_>>().join(" ") + "\n").await }
        "dmesg" => 0,
        "getenforce" => say("Enforcing\n".into()).await,
        "setenforce" => err(if a.len() < 2 { "needs 0 or 1".into() } else { format!("Couldn't set enforcing status to '{}': Permission denied", a[1]) }).await,
        "clear" => { fd.o.write(cx, b"\x1b[H\x1b[2J").await; 0 }
        "mount" => say("/dev/block/dm-0 on / type ext4 (ro,seclabel,relatime)\n/dev/block/dm-1 on /data type f2fs (rw,seclabel,nosuid,nodev,noatime)\n/dev/fuse on /storage/emulated type fuse (rw,nosuid,nodev,noexec,noatime)\n".into()).await,
        "awk" | "cal" | "netstat" | "bugreport" => err("not in Tinydroid".into()).await,
        _ => match super::droid::run(sh, &a, &name, &fd).await { Some(r) => r, None => { fd.e.write(cx, format!("/system/bin/sh: {}: inaccessible or not found\n", a[0]).as_bytes()).await; 127 } },
    }
}
/// "1.5", "10s", "2m" in ns
fn secs(t: &str) -> u64 { let (n, u) = t.split_at(t.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(t.len())); (n.parse::<f64>().unwrap_or(0.).max(0.) * match u { "ms" => 1e-3, "m" => 60., "h" => 3600., "d" => 86400., _ => 1. } * 1e9) as u64 }
/// `z`: seconds east of Greenwich, `short`: how that zone is written
fn strftime(f: &str, s: i64, z: i64, short: &str) -> String {
    const D: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const M: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let d = date(s + z);
    let (wd, mo) = (D[((s + z).div_euclid(86400) + 4).rem_euclid(7) as usize], M[d[1] as usize - 1]);
    let (mut o, mut c) = (String::new(), f.chars());
    while let Some(k) = c.next() {
        if k != '%' { o.push(k); continue; }
        let mut k = c.next().unwrap_or('%');
        if k == '3' || k == '-' { k = c.next().unwrap_or('N'); }
        o.push_str(&match k {
            'Y' => d[0].to_string(), 'y' => format!("{:02}", d[0] % 100), 'm' => format!("{:02}", d[1]), 'd' => format!("{:02}", d[2]), 'e' => format!("{:2}", d[2]), 'H' => format!("{:02}", d[3]), 'I' => format!("{:02}", (d[3] + 11) % 12 + 1), 'M' => format!("{:02}", d[4]), 'S' => format!("{:02}", d[5]), 'p' => if d[3] < 12 { "AM" } else { "PM" }.into(),
            'F' => format!("{}-{:02}-{:02}", d[0], d[1], d[2]), 'T' => format!("{:02}:{:02}:{:02}", d[3], d[4], d[5]), 'D' => format!("{:02}/{:02}/{:02}", d[1], d[2], d[0] % 100), 'R' => format!("{:02}:{:02}", d[3], d[4]),
            'a' => wd[..3].into(), 'A' => wd.into(), 'b' | 'h' => mo[..3].into(), 'B' => mo.into(), 's' => s.to_string(), 'N' => "000".into(), 'z' => format!("{}{:02}{:02}", if z < 0 { '-' } else { '+' }, z.abs() / 3600, z.abs() / 60 % 60), 'Z' => short.into(), 'n' => "\n".into(), 't' => "\t".into(), 'u' => (((s + z).div_euclid(86400) + 3).rem_euclid(7) + 1).to_string(),
            'j' => { let (mut n, y) = (d[2], d[0]); for m in 1..d[1] { n += [31, if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m as usize - 1]; } format!("{n:03}") }
            'c' => return strftime(&format!("{}%a %b %e %H:%M:%S %Y{}", o.replace('%', "%%"), c.as_str()), s, z, short), k => k.to_string(),
        });
    }
    o
}
pub async fn copy(cx: &Cx, p: &str, q: &str, rec: bool) -> Result<(), i32> {
    if dir(cx, p) {
        if !rec { return Err(21); }
        if format!("{q}/").starts_with(&format!("{p}/")) { return Err(22); }
        mkdirs(cx, q)?;
        for n in list(cx, p)? { Box::pin(copy(cx, &format!("{p}/{n}"), &format!("{q}/{n}"), true)).await?; }
        return Ok(());
    }
    if p == q { return Err(22); }
    let s = stat(cx, p, true)?;
    let f = File::open(cx, p, 0, 0)?;
    let g = File::open(cx, q, 0o1101, s.mode & 0o777)?;
    let mut b = vec![0u8; 32 << 10];
    let mut at = 0;
    loop { let n = f.read(at, &mut b)?; if n == 0 { break; } let mut k = 0; while k < n { k += g.write(at + k as u64, &b[k..n])?; } at += n as u64; if at % (4 << 20) == 0 { cx.turn().await; } }
    Ok(())
}
async fn ls(cx: &Cx, sh: &Sh, a: &[String], fd: &Fds) -> i32 {
    let (o, f) = opts(a, "I");
    let has = |c| o.iter().any(|x| x.0 == c);
    let (long, all) = (has('l') || has('n') || has('g') || has('o'), has('a') || has('A') || has('f'));
    let mut w = W::new(cx, &fd.o);
    let mut r = 0;
    let line = |n: &str, p: &str, s: Result<Stat, i32>| -> String {
        let s = s.unwrap_or_default();
        let mut t = String::new();
        if has('i') { t.push_str(&format!("{} ", s.ino)); }
        if has('s') { t.push_str(&format!("{} ", (s.size + 4095) / 4096 * 4)); }
        if long {
            let (u, g) = owner(p);
            let (u, g) = if has('n') { (u.to_string(), g.to_string()) } else { (user(u), group(g)) };
            t.push_str(&format!("{} {:>2} {u} {g} {:>8} {} ", mode_text(s.mode), s.nlink.max(1), if has('h') { human(s.size) } else { s.size.to_string() }, stamp(cx, s.mtime)));
        }
        t.push_str(n);
        if has('p') && s.mode & 0o170000 == S_DIR || has('F') && s.mode & 0o170000 == S_DIR { t.push('/'); }
        t
    };
    let order = |v: &mut Vec<(String, String, Result<Stat, i32>)>| { if has('t') { v.sort_by_key(|x| std::cmp::Reverse(x.2.map_or(0, |s| s.mtime))); } else if has('S') { v.sort_by_key(|x| std::cmp::Reverse(x.2.map_or(0, |s| s.size))); } else if !has('f') { v.sort_by(|x, y| x.0.cmp(&y.0)); } if has('r') { v.reverse(); } };
    let (mut files, mut dirs) = (vec![], vec![]);
    for x in if f.is_empty() { vec![".".to_string()] } else { f } {
        let p = sh.path(&x);
        match stat(cx, &p, true).or_else(|_| stat(cx, &p, false)) { Ok(s) if s.mode & 0o170000 == S_DIR && !has('d') => dirs.push((x, p)), Ok(s) => files.push((x, p, Ok(s))), Err(e) => { fd.e.write(cx, format!("ls: {x}: {}\n", strerror(e)).as_bytes()).await; r = 1; } }
    }
    order(&mut files);
    let some = !files.is_empty();
    // columns are for people
    let show = |v: &[(String, String, Result<Stat, i32>)]| -> String {
        let l: Vec<String> = v.iter().map(|x| line(&x.0, &x.1, x.2)).collect();
        if long || has('1') || !fd.o.tty() || l.is_empty() { return l.iter().map(|x| format!("{x}\n")).collect(); }
        let wide = l.iter().map(|x| x.chars().count()).max().unwrap() + 2;
        let cols = (80 / wide).max(1);
        let rows = l.len().div_ceil(cols);
        (0..rows).map(|r| (0..cols).filter_map(|c| l.get(c * rows + r)).map(|x| format!("{x:<wide$}")).collect::<String>().trim_end().to_string() + "\n").collect()
    };
    w.put(show(&files)).await;
    let many = dirs.len() + files.len() > 1 || has('R');
    let mut st: Vec<(String, String)> = dirs.into_iter().rev().collect();
    let mut first = !some;
    while let Some((n, p)) = st.pop() {
        let l = match list(cx, &p) { Ok(l) => l, Err(e) => { fd.e.write(cx, format!("ls: {n}: {}\n", strerror(e)).as_bytes()).await; r = 1; continue; } };
        let mut v: Vec<(String, String, Result<Stat, i32>)> = l.into_iter().filter(|x| all || !x.starts_with('.')).map(|x| { let q = format!("{}/{x}", if p == "/" { "" } else { &p }); let s = if long || has('R') || has('t') || has('S') || has('p') || has('F') || has('s') || has('i') { stat(cx, &q, false) } else { Ok(Stat::default()) }; (x, q, s) }).collect();
        order(&mut v);
        if has('a') || has('f') { let up = p.rsplit_once('/').map_or("/", |x| if x.0.is_empty() { "/" } else { x.0 }).to_string(); v.insert(0, ("..".into(), up.clone(), stat(cx, &up, true))); v.insert(0, (".".into(), p.clone(), stat(cx, &p, true))); }
        if many { w.put(format!("{}{n}:\n", if first { "" } else { "\n" })).await; }
        first = false;
        if long { w.put(format!("total {}\n", v.iter().map(|x| x.2.map_or(0, |s| (s.size + 4095) / 4096 * 4)).sum::<u64>())).await; }
        if !w.put(show(&v)).await { return 141; }
        if has('R') { for x in v.iter().rev() { if x.0 != "." && x.0 != ".." && x.2.map_or(false, |s| s.mode & 0o170000 == S_DIR) { st.push((format!("{}/{}", n.trim_end_matches('/'), x.0), x.1.clone())); } } cx.turn().await; }
    }
    w.end().await;
    r
}
async fn find_files(cx: &Cx, sh: &mut Sh, a: &[String], fd: &Fds) -> i32 {
    let k = a[1..].iter().position(|x| x.starts_with('-') || x == "!" || x == "(").map_or(a.len(), |i| i + 1);
    let roots = if k == 1 { vec![".".to_string()] } else { a[1..k].to_vec() };
    let mut w = W::new(cx, &fd.o);
    let (mut max, mut min) = (usize::MAX, 0);
    // alternatives of conditions that all have to be true
    let mut conds: Vec<Vec<(bool, String, Vec<String>)>> = vec![vec![]];
    let (mut i, mut not) = (k, false);
    while i < a.len() {
        let x = a[i].as_str();
        let v = a.get(i + 1).cloned().unwrap_or_default();
        i += 1;
        match x {
            "!" | "-not" => { not = !not; continue; }
            "(" | ")" | "\\(" | "\\)" | "-a" | "-and" | "-xdev" | "-mount" | "-depth" => continue,
            "-o" | "-or" => { conds.push(vec![]); continue; }
            "-maxdepth" => { max = v.parse().unwrap_or(max); i += 1; }
            "-mindepth" => { min = v.parse().unwrap_or(0); i += 1; }
            "-name" | "-iname" | "-path" | "-type" | "-size" | "-newer" | "-mtime" | "-mmin" | "-regex" | "-user" | "-perm" => { conds.last_mut().unwrap().push((not, x[1..].into(), vec![v])); i += 1; }
            "-print" | "-print0" | "-delete" | "-empty" | "-ls" | "-prune" => conds.last_mut().unwrap().push((not, x[1..].into(), vec![])),
            "-exec" | "-ok" => { let e = a[i..].iter().position(|x| x == ";" || x == "+").map_or(a.len(), |e| i + e); conds.last_mut().unwrap().push((not, "exec".into(), a[i..e].to_vec())); i = e + 1; }
            _ => { fd.e.write(cx, format!("find: bad arg '{x}'\n").as_bytes()).await; return 1; }
        }
        not = false;
    }
    let acts = conds.iter().flatten().any(|c| matches!(c.1.as_str(), "print" | "print0" | "delete" | "exec" | "ls"));
    let now = cx.vm().host.wall_ms();
    let mut r = 0;
    let mut st: Vec<(String, usize, bool)> = vec![];
    let after = conds.iter().flatten().any(|c| c.1 == "delete");
    for x in roots.into_iter().rev() { if let Err(e) = stat(cx, &sh.path(&x), false) { fd.e.write(cx, format!("find: '{x}': {}\n", strerror(e)).as_bytes()).await; r = 1; } else { st.push((x, 0, false)); } }
    let mut n = 0;
    while let Some((x, d, seen)) = st.pop() {
        let p = sh.path(&x);
        let s = match stat(cx, &p, false) { Ok(s) => s, Err(_) => continue };
        let is = s.mode & 0o170000 == S_DIR;
        n += 1;
        if n % 256 == 0 { cx.turn().await; }
        let mut prune = false;
        if is && !seen && after && d < max { st.push((x.clone(), d, true)); for k in list(cx, &p).unwrap_or_default().into_iter().rev() { st.push((format!("{}/{k}", x.trim_end_matches('/')), d + 1, false)); } continue; }
        if d >= min {
            for c in &conds {
                let mut ok = true;
                for (not, k, v) in c {
                    let v0 = v.first().map_or("", |x| x);
                    let base = x.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                    let than = |x: i64| match v0.chars().next() { Some('+') => x > v0[1..].parse().unwrap_or(0), Some('-') => x < v0[1..].parse().unwrap_or(0), _ => x == v0.parse().unwrap_or(0) };
                    let t = match k.as_str() {
                        "name" => like(v0, base), "iname" => like(&v0.to_lowercase(), &base.to_lowercase()), "path" => like(v0, &x), "user" | "perm" => true,
                        "type" => match v0 { "d" => is, "f" => s.mode & 0o170000 == 0o100000, "l" => s.mode & 0o170000 == 0o120000, _ => false },
                        "size" => { let (sign, t) = v0.strip_prefix(['+', '-']).map_or(("", v0), |t| (&v0[..1], t)); let (t, u) = t.split_at(t.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(t.len())); let u = match u { "c" => 1, "k" => 1024, "M" => 1 << 20, "G" => 1 << 30, _ => 512 }; let (have, want) = (s.size.div_ceil(u), t.parse().unwrap_or(0u64)); match sign { "+" => have > want, "-" => have < want, _ => have == want } }
                        "newer" => s.mtime > stat(cx, &sh.path(v0), true).map_or(0, |s| s.mtime), "mtime" => than((now - s.mtime) / 86_400_000), "mmin" => than((now - s.mtime) / 60_000),
                        "regex" => Re::new(&format!("^({v0})$"), true, false).map_or(false, |mut r| r.hit(x.as_bytes())),
                        "empty" => if is { list(cx, &p).map_or(false, |l| l.is_empty()) } else { s.size == 0 },
                        "prune" => { prune = true; true }
                        "print" => { w.put(format!("{x}\n")).await; true } "print0" => { w.put(format!("{x}\0")).await; true }
                        "ls" => { w.put(format!("{} {} {} {x}\n", mode_text(s.mode), s.size, stamp(cx, s.mtime))).await; true }
                        "delete" => cx.vm().ext.files.fs.remove(&p, Some(is)).is_ok(),
                        _ => { w.end().await; let c: Vec<String> = v.iter().map(|y| y.replace("{}", &x)).collect(); c.is_empty() || sh.call(c, Fds { i: Io::Null, ..fd.clone() }).await == 0 }
                    };
                    if t == *not { ok = false; break; }
                }
                if ok { if !acts && !prune && !w.put(format!("{x}\n")).await { return 141; } break; }
            }
        }
        if is && !seen && !prune && d < max && !after { for k in list(cx, &p).unwrap_or_default().into_iter().rev() { st.push((format!("{}/{k}", x.trim_end_matches('/')), d + 1, false)); } }
    }
    w.end().await;
    r
}
async fn grep(cx: &Cx, sh: &Sh, a: &[String], name: &str, fd: &Fds) -> i32 {
    let (o, mut f) = opts(a, "eABCmf");
    let has = |c| o.iter().any(|x| x.0 == c);
    let n = |c| o.iter().rev().find(|x| x.0 == c).and_then(|x| x.1.parse::<usize>().ok());
    let mut pats: Vec<String> = o.iter().filter(|x| x.0 == 'e').map(|x| x.1.clone()).collect();
    if pats.is_empty() { if f.is_empty() { fd.e.write(cx, b"grep: no REGEX\n").await; return 2; } pats.push(f.remove(0)); }
    let pats: Vec<String> = pats.iter().flat_map(|p| p.split('\n')).map(|p| p.to_string()).collect();
    let fixed = has('F') || name == "fgrep";
    let mut res = vec![];
    for p in &pats { let p = if fixed { p.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '_' { c.to_string() } else { format!("\\{c}") }).collect() } else { p.clone() }; let p = if has('w') { format!("\\b({p})\\b") } else if has('x') { format!("^({p})$") } else { p }; let ext = fixed || has('E') || has('P') || name == "egrep" || has('w') || has('x'); match Re::new(&p, ext, has('i') || has('y')) { Ok(r) => res.push(r), Err(e) => { fd.e.write(cx, format!("grep: {e}\n").as_bytes()).await; return 2; } } }
    let rec = has('r') || has('R');
    let ctx = n('C').unwrap_or(0);
    let (before, after, max) = (n('B').unwrap_or(ctx), n('A').unwrap_or(ctx), n('m').unwrap_or(usize::MAX));
    if f.is_empty() { f.push(if rec { ".".into() } else { "-".into() }); }
    let named = !has('h') && (has('H') || f.len() > 1 || rec);
    let mut w = W::new(cx, &fd.o);
    let (mut any, mut bad) = (false, false);
    let mut st: Vec<String> = f.into_iter().rev().collect();
    while let Some(x) = st.pop() {
        let p = sh.path(&x);
        if x != "-" && dir(cx, &p) { if rec { for k in list(cx, &p).unwrap_or_default().into_iter().rev() { st.push(format!("{}/{k}", x.trim_end_matches('/'))); } } else { fd.e.write(cx, format!("grep: {x}: Is a directory\n").as_bytes()).await; } continue; }
        let i = if x == "-" { fd.i.clone() } else { match File::open(cx, &p, 0, 0) { Ok(f) => Io::File(Rc::new(f), Default::default(), false), Err(e) => { bad = true; if !has('s') { fd.e.write(cx, format!("grep: {x}: {}\n", strerror(e)).as_bytes()).await; } continue; } } };
        let show = if x == "-" { "(standard input)" } else { &x };
        let mut l = L::new(cx, i);
        let (mut k, mut hits, mut more, mut gap) = (0usize, 0usize, 0usize, false);
        let mut past: VecDeque<(usize, Vec<u8>)> = VecDeque::new();
        while let Some(t) = l.next().await {
            k += 1;
            if k % 2048 == 0 { cx.turn().await; }
            let t = chop(&t).to_vec();
            let hit = res.iter_mut().any(|r| r.hit(&t)) != has('v');
            let head = |k: usize, c: char| format!("{}{}", if named { format!("{show}{c}") } else { String::new() }, if has('n') { format!("{k}{c}") } else { String::new() });
            if hit {
                hits += 1;
                any = true;
                if has('q') { return 0; }
                if has('l') || has('L') { break; }
                if !has('c') {
                    if has('o') { for r in res.iter_mut() { r.set(&t); while let Some(c) = r.next() { if c[1] > c[0] { w.put(format!("{}{}\n", head(k, ':'), r.text(c[0], c[1]))).await; } } } }
                    else {
                        if gap && before + after > 0 && past.front().map_or(k, |x| x.0) > 1 { w.put("--\n").await; }
                        for (n, b) in past.drain(..) { w.put(head(n, '-')).await; w.put(&b).await; w.put("\n").await; }
                        w.put(head(k, ':')).await; w.put(&t).await;
                        if !w.put("\n").await { return 141; }
                        // whoever waits for lines wants them now
                        if matches!(l.i, Io::Pipe(_)) && l.at >= l.b.len() { w.end().await; }
                    }
                    more = after;
                    gap = false;
                }
                if hits >= max { break; }
            } else if more > 0 { more -= 1; w.put(head(k, '-')).await; w.put(&t).await; w.put("\n").await; if more == 0 { gap = true; } }
            else if before > 0 { past.push_back((k, t)); if past.len() > before { past.pop_front(); gap = hits > 0; } } else { gap = true; }
        }
        if has('c') { w.put(format!("{}{hits}\n", if named { format!("{show}:") } else { String::new() })).await; }
        if has('l') && hits > 0 || has('L') && hits == 0 { w.put(format!("{show}\n")).await; }
    }
    w.end().await;
    if bad && !any { 2 } else { !any as i32 }
}
/// s, d, p, q, y, =, a, i, c with addresses; -n -e -E -i
async fn sed(cx: &Cx, sh: &Sh, a: &[String], fd: &Fds) -> i32 {
    enum Ad { Line(usize), Last, Re(Re) }
    enum C { S(Re, Vec<u16>, usize, bool, bool), D, P, Q, Eq, N, Y(Vec<char>, Vec<char>), Text(char, String) }
    struct Cmd { a: Option<Ad>, b: Option<Ad>, not: bool, on: bool, c: C }
    let (o, mut f) = opts(a, "ef");
    let has = |c| o.iter().any(|x| x.0 == c);
    let ext = has('E') || has('r');
    let mut prog: Vec<String> = o.iter().filter(|x| x.0 == 'e').map(|x| x.1.clone()).collect();
    if prog.is_empty() { if f.is_empty() { fd.e.write(cx, b"sed: Needs 1 argument\n").await; return 1; } prog.push(f.remove(0)); }
    let t: Vec<char> = prog.join("\n").chars().collect();
    let mut cs: Vec<Cmd> = vec![];
    let mut i = 0;
    let bad = |m: &str| format!("sed: bad pattern: {m}\n");
    let until = |i: &mut usize, d: char| -> Option<String> { let mut s = String::new(); while *i < t.len() { let c = t[*i]; *i += 1; if c == d { return Some(s); } if c == '\\' && *i < t.len() { if t[*i] == d { s.push(d); } else { s.push('\\'); s.push(if t[*i] == 'n' { 'n' } else { t[*i] }); } *i += 1; continue; } s.push(c); } None };
    let r: Result<(), String> = (|| {
        loop {
            while i < t.len() && (t[i].is_whitespace() || t[i] == ';') { i += 1; }
            if i >= t.len() { return Ok(()); }
            let ad = |i: &mut usize| -> Result<Option<Ad>, String> { match t.get(*i) { Some('$') => { *i += 1; Ok(Some(Ad::Last)) } Some('/') => { *i += 1; let p = until(i, '/').ok_or("no /")?; Ok(Some(Ad::Re(Re::new(&p, ext, false)?))) } Some(c) if c.is_ascii_digit() => { let mut n = 0; while let Some(d) = t.get(*i).and_then(|c| c.to_digit(10)) { n = n * 10 + d as usize; *i += 1; } Ok(Some(Ad::Line(n))) } _ => Ok(None) } };
            let x = ad(&mut i)?;
            let y = if t.get(i) == Some(&',') { i += 1; ad(&mut i)? } else { None };
            while t.get(i) == Some(&' ') { i += 1; }
            let not = t.get(i) == Some(&'!');
            if not { i += 1; }
            let k = *t.get(i).ok_or("no command")?;
            i += 1;
            let c = match k {
                's' => {
                    let d = *t.get(i).ok_or("s")?;
                    i += 1;
                    let (p, r) = (until(&mut i, d).ok_or("unterminated s")?, until(&mut i, d).ok_or("unterminated s")?);
                    let (mut n, mut g, mut pr, mut fold) = (1, false, false, false);
                    while let Some(c) = t.get(i) { match c { 'g' => g = true, 'p' => pr = true, 'i' | 'I' => fold = true, c if c.is_ascii_digit() => n = *c as usize - 48, _ => break } i += 1; }
                    C::S(Re::new(&p, ext, fold)?, r.encode_utf16().collect(), if g && n == 1 { 0 } else { n }, pr, g)
                }
                'y' => { let d = *t.get(i).ok_or("y")?; i += 1; let (p, r) = (until(&mut i, d).ok_or("unterminated y")?, until(&mut i, d).ok_or("unterminated y")?); C::Y(p.chars().collect(), r.chars().collect()) }
                'd' => C::D, 'p' => C::P, 'q' => C::Q, '=' => C::Eq, 'n' => C::N,
                'a' | 'i' | 'c' => { while matches!(t.get(i), Some(' ' | '\\' | '\n')) { i += 1; } let mut s = String::new(); while i < t.len() && t[i] != '\n' { s.push(t[i]); i += 1; } C::Text(k, s) }
                k => return Err(format!("unknown command {k}")),
            };
            cs.push(Cmd { a: x, b: y, not, on: false, c });
        }
    })();
    if let Err(e) = r { fd.e.write(cx, bad(&e).as_bytes()).await; return 1; }
    let place = o.iter().any(|x| x.0 == 'i');
    let mut res = 0;
    if f.is_empty() { f.push("-".into()); }
    let mut n = 0;
    for x in f {
        let p = sh.path(&x);
        let i = if x == "-" { fd.i.clone() } else { match File::open(cx, &p, 0, 0) { Ok(f) if !dir(cx, &p) => Io::File(Rc::new(f), Default::default(), false), r => { fd.e.write(cx, format!("sed: {x}: {}\n", strerror(r.err().unwrap_or(21))).as_bytes()).await; res = 1; continue; } } };
        let tmp = format!("{p}.sed");
        let out = if place && x != "-" { match File::open(cx, &tmp, 0o1101, 0o666) { Ok(f) => Io::File(Rc::new(f), Default::default(), false), Err(e) => { fd.e.write(cx, format!("sed: {x}: {}\n", strerror(e)).as_bytes()).await; res = 1; continue; } } } else { fd.o.clone() };
        if place { n = 0; }
        let mut w = W::new(cx, &out);
        let mut l = L::new(cx, i);
        let mut cur = l.next().await;
        let mut quit = false;
        while let Some(t) = cur {
            cur = l.next().await;
            n += 1;
            let (last, nl) = (cur.is_none(), t.ends_with(b"\n"));
            let mut b = chop(&t).to_vec();
            let (mut keep, mut tail) = (true, String::new());
            for c in cs.iter_mut() {
                let mut m = |a: &mut Ad, b: &[u8]| match a { Ad::Line(k) => *k == n, Ad::Last => last, Ad::Re(r) => r.hit(b) };
                let hit = match (&mut c.a, &mut c.b) {
                    (None, _) => true,
                    (Some(a), None) => m(a, &b),
                    (Some(a), Some(e)) => if c.on { if m(e, &b) || matches!(e, Ad::Line(k) if *k <= n) { c.on = false; } !matches!(e, Ad::Line(k) if *k < n) } else if m(a, &b) { c.on = !matches!(e, Ad::Line(k) if *k <= n) && !(matches!(e, Ad::Last) && last); true } else { false },
                };
                if hit == c.not { continue; }
                match &mut c.c {
                    C::D => { keep = false; break; }
                    C::P => { w.put(&b).await; w.put("\n").await; }
                    C::Q => { quit = true; break; }
                    C::Eq => { w.put(format!("{n}\n")).await; }
                    C::N => {}
                    C::Y(p, r) => b = String::from_utf8_lossy(&b).chars().map(|c| p.iter().position(|x| *x == c).and_then(|i| r.get(i)).copied().unwrap_or(c)).collect::<String>().into_bytes(),
                    C::Text(k, s) => match k { 'a' => { tail.push_str(s); tail.push('\n'); } 'i' => { w.put(format!("{s}\n")).await; } _ => { b = s.clone().into_bytes(); } },
                    C::S(re, rep, nth, pr, all) => {
                        re.set(&b);
                        let (mut out, mut at, mut k, mut done): (Vec<u16>, usize, usize, bool) = (vec![], 0, 0, false);
                        while let Some(c) = re.next() {
                            k += 1;
                            if *nth > k { continue; }
                            out.extend(&re.m.text[at..c[0] as usize]);
                            let g = |i: usize| -> &[u16] { match (c.get(i * 2), c.get(i * 2 + 1)) { (Some(a), Some(b)) if *a >= 0 => &re.m.text[*a as usize..*b as usize], _ => &[] } };
                            let mut j = 0;
                            while j < rep.len() {
                                let ch = rep[j];
                                j += 1;
                                if ch == b'&' as u16 { out.extend(g(0)); } else if ch == b'\\' as u16 && j < rep.len() { let d = rep[j]; j += 1; if (48..58).contains(&d) { out.extend(g(d as usize - 48)); } else if d == b'n' as u16 { out.push(10); } else if d == b't' as u16 { out.push(9); } else { out.push(d); } } else { out.push(ch); }
                            }
                            at = c[1] as usize;
                            done = true;
                            if !*all { break; }
                        }
                        if done { out.extend(&re.m.text[at..]); b = String::from_utf16_lossy(&out).into_bytes(); if *pr { w.put(&b).await; w.put("\n").await; } }
                    }
                }
            }
            if keep && !has('n') { w.put(&b).await; if nl || !last { w.put("\n").await; } }
            if !tail.is_empty() { w.put(&tail).await; }
            if quit { break; }
        }
        w.end().await;
        if place && x != "-" { drop(w); drop(out); drop(l); for fd in cx.0.shut.take() { let _ = cx.vm().ext.files.close(fd); } if let Err(e) = cx.vm().ext.files.fs.rename(&tmp, &p) { fd.e.write(cx, format!("sed: {x}: {}\n", strerror(e)).as_bytes()).await; res = 1; } }
        if quit { break; }
    }
    res
}
