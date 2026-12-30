//! What happens to files, for whoever wants to know: inotify (`FileObserver`, `WatchService`, native code), and the media store, which
//! has to find what apps put into the shared storage without looking at everything again.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};

pub const ACCESS: u32 = 1;
pub const MODIFY: u32 = 2;
pub const ATTRIB: u32 = 4;
pub const CLOSE_WRITE: u32 = 8;
pub const CLOSE_NOWRITE: u32 = 0x10;
pub const OPEN: u32 = 0x20;
pub const MOVED_FROM: u32 = 0x40;
pub const MOVED_TO: u32 = 0x80;
pub const CREATE: u32 = 0x100;
pub const DELETE: u32 = 0x200;
pub const DELETE_SELF: u32 = 0x400;
pub const MOVE_SELF: u32 = 0x800;
const ALL: u32 = 0xfff;
const OVERFLOW: u32 = 0x4000;
/// A watch is gone: because its file is, or because somebody took it away
pub const IGNORED: u32 = 0x8000;
pub const ONLYDIR: u32 = 0x100_0000;
const MASK_CREATE: u32 = 0x1000_0000;
const MASK_ADD: u32 = 0x2000_0000;
pub const ISDIR: u32 = 0x4000_0000;
const ONESHOT: u32 = 0x8000_0000;

/// Something that happened to a watched file, or to one in a watched folder (then with its name there).
#[derive(Clone, PartialEq, Debug)]
pub struct News { pub wd: i32, pub mask: u32, pub cookie: u32, pub name: String }
impl News {
    /// struct inotify_event: the name is filled up with zeros to a multiple of 16
    pub fn size(&self) -> usize { 16 + if self.name.is_empty() { 0 } else { (self.name.len() + 16) & !15 } }
    pub fn put(&self, b: &mut [u8]) -> usize {
        let n = self.size();
        b[..n].fill(0);
        for (i, v) in [self.wd as u32, self.mask, self.cookie, n as u32 - 16].into_iter().enumerate() { b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes()); }
        b[16..16 + self.name.len()].copy_from_slice(self.name.as_bytes());
        n
    }
}
struct Spot { wd: i32, path: String, mask: u32 }
/// An inotify descriptor: what it watches, and what it has not told yet
#[derive(Default)]
pub struct Ear { of: Vec<Spot>, last: i32, pub news: VecDeque<News> }
impl Ear {
    fn hear(&mut self, n: News) {
        // the same again says nothing new
        if self.news.back() == Some(&n) { return; }
        if self.news.len() >= 16384 { if self.news.back().is_some_and(|x| x.mask != OVERFLOW) { self.news.push_back(News { wd: -1, mask: OVERFLOW, cookie: 0, name: String::new() }); } return; }
        self.news.push_back(n);
    }
    /// inotify_add_watch: a file that is watched already keeps its number
    pub fn add(&mut self, path: String, mask: u32) -> Result<i32, i32> {
        if mask & ALL == 0 { return Err(22); }
        if let Some(s) = self.of.iter_mut().find(|s| s.path == path) {
            if mask & MASK_CREATE != 0 { return Err(17); }
            s.mask = if mask & MASK_ADD != 0 { s.mask | mask } else { mask };
            return Ok(s.wd);
        }
        self.last += 1;
        self.of.push(Spot { wd: self.last, path, mask });
        Ok(self.last)
    }
    pub fn remove(&mut self, wd: i32) -> Result<(), i32> {
        let i = self.of.iter().position(|s| s.wd == wd).ok_or(22)?;
        self.of.remove(i);
        self.hear(News { wd, mask: IGNORED, cookie: 0, name: String::new() });
        Ok(())
    }
}

/// How the media store hears of a file: the first letter of a line
pub const APP: u8 = b'c';
pub const SHELL: u8 = b's';
/// The package that has made what follows
const BY: char = 'a';
const CHANGED: u8 = b'm';
const MOVED: u8 = b'r';
/// Everything has to be looked at
const LOST: &str = "*";
/// So many are remembered one by one.
const MANY: usize = 2000;
/// What has changed in the shared storage since the store has asked the last time
struct Seen {
    list: Vec<(u8, String)>,
    /// where a path is in the list, as long as nothing has got another name since
    at: BTreeMap<String, usize>,
    /// how many of them are in the file already (as far as they belong there), and how many lines of the file are from this process. It
    /// is there for those who come later
    saved: usize,
    wrote: usize,
    /// the file has a line with the package of this process
    signed: bool,
    /// not everything is in the list: nobody has asked yet, or it was too much
    lost: bool,
}
/// Where the app and the shell have put something, until the store knows it
pub const LOG: &str = "/data/system/media.log";

/// A file that is open, as far as somebody may want to hear what happens to it
pub struct Held { path: String, write: bool, media: bool, changed: bool }

pub struct Watch {
    ears: RefCell<Vec<Weak<RefCell<Ear>>>>,
    /// somebody listens
    on: Cell<bool>,
    /// somebody has heard something: who waits for it has to look
    pub rang: Cell<bool>,
    cookie: Cell<u32>,
    /// what is done now is done by the shell, and maybe in the name of an app (`run-as`)
    pub shell: Cell<bool>,
    pub user: RefCell<Option<String>>,
    /// the app that runs
    pub who: RefCell<String>,
    /// somebody wants to hear of changes in the store without asking, and when it is to be told
    pub eager: Cell<bool>,
    ring: Cell<u64>,
    seen: RefCell<Seen>,
    held: RefCell<Vec<Option<Box<Held>>>>,
    /// the time, as far as somebody has said it, and when the file has to get what it lacks
    now: Cell<u64>,
    due: Cell<u64>,
}
impl Watch {
    /// Is this path closed to whoever asks? The app that runs is alone in its process and has what a phone would let it have. The shell is the user of that name:
    /// what apps keep, and what the system keeps, belongs to others. `list`: what is in this folder; `write`: something is to change
    pub fn barred(&self, p: &str, list: bool, write: bool) -> bool {
        if !self.shell.get() || !p.contains("data") { return false; }
        let p = canon(p);
        if !within(&p, "/data") { return false; }
        let user = self.user.borrow();
        if let Some(a) = &*user { if within(&p, &format!("/data/data/{a}")) || within(&p, &format!("/data/user_de/0/{a}")) { return false; } }
        // one may go through these, but not look around
        if ["/data", "/data/data", "/data/user", "/data/user_de", "/data/user_de/0", "/data/app", "/data/local"].contains(&&p[..]) { return list || write; }
        if within(&p, "/data/local/tmp") { return write && user.is_some(); }
        if within(&p, "/data/app") { return write; }
        true
    }
}
impl Default for Watch {
    fn default() -> Watch { Watch { ears: Default::default(), on: Cell::new(false), rang: Cell::new(false), cookie: Cell::new(0), shell: Cell::new(false), user: Default::default(), who: Default::default(), eager: Cell::new(false), ring: Cell::new(u64::MAX), seen: RefCell::new(Seen { list: vec![], at: BTreeMap::new(), saved: 0, wrote: 0, signed: false, lost: true }), held: Default::default(), now: Cell::new(0), due: Cell::new(u64::MAX) } }
}
const SHARED: &str = "/storage/emulated/0/";
/// Does the media store want to know of it? What lies in the folders of single apps is nobody else's business.
fn media(p: &str) -> bool { p.strip_prefix(SHARED).is_some_and(|r| !r.is_empty() && !r.starts_with("Android/data/") && !r.starts_with("Android/obb/") && !r.contains(".thumbnails/")) }
/// One name for every file
pub fn canon(p: &str) -> String {
    let p = crate::vfs::norm(p);
    for (a, b) in [("/sdcard", "/storage/emulated/0"), ("/storage/self/primary", "/storage/emulated/0"), ("/data/user/0", "/data/data")] { if let Some(r) = p.strip_prefix(a) { if r.is_empty() || r.starts_with('/') { return format!("{b}{r}"); } } }
    p
}
fn split(p: &str) -> (&str, &str) { match p.rfind('/') { Some(0) => ("/", &p[1..]), Some(i) => (&p[..i], &p[i + 1..]), None => ("/", p) } }
/// Is it this one or one below it?
fn within(p: &str, d: &str) -> bool { p.strip_prefix(d).is_some_and(|r| r.is_empty() || r.starts_with('/')) }

impl Watch {
    // ---- inotify ----
    pub fn ear(&self) -> Rc<RefCell<Ear>> { let e: Rc<RefCell<Ear>> = Default::default(); self.ears.borrow_mut().push(Rc::downgrade(&e)); self.on.set(true); e }
    pub fn on(&self) -> bool { self.on.get() }
    fn each(&self, mut f: impl FnMut(&mut Ear)) {
        let mut l = self.ears.borrow_mut();
        l.retain(|e| match e.upgrade() { Some(e) => { let mut e = e.borrow_mut(); let n = e.news.len(); f(&mut e); if e.news.len() != n { self.rang.set(true); } true } None => false });
        self.on.set(!l.is_empty());
    }
    /// To those who watch the folder (`up`), and to those who watch the file itself (`own`)
    fn tell(&self, p: &str, mask: u32, cookie: u32, up: bool, own: bool) {
        let (dir, name) = split(p);
        self.each(|e| {
            let mut done = vec![];
            for i in 0..e.of.len() {
                let s = &e.of[i];
                let to = if up && s.path == dir { name } else if own && s.path == p { "" } else { continue };
                if s.mask & mask & ALL == 0 { continue; }
                let n = News { wd: s.wd, mask, cookie, name: to.into() };
                if s.mask & ONESHOT != 0 { done.push(s.wd); }
                e.hear(n);
            }
            for wd in done { let _ = e.remove(wd); }
        });
    }
    /// A file is gone, and with it whatever watched it.
    fn gone(&self, p: &str) {
        self.each(|e| for wd in e.of.iter().filter(|s| s.path == p).map(|s| s.wd).collect::<Vec<_>>() {
            if e.of.iter().any(|s| s.wd == wd && s.mask & DELETE_SELF != 0) { e.hear(News { wd, mask: DELETE_SELF, cookie: 0, name: String::new() }); }
            let _ = e.remove(wd);
        });
    }

    // ---- what the media store has to look at ----
    fn note(&self, kind: u8, p: &str) {
        let s = &mut *self.seen.borrow_mut();
        if let Some(&i) = s.at.get(p) {
            // it is known already. Who made it counts more than that it was changed
            if kind == CHANGED || s.list[i].0 == kind { return; }
            if i >= s.saved { s.list[i].0 = kind; return; }
        }
        s.push(kind, p.into());
        s.at.insert(p.into(), s.list.len() - 1);
        if kind != CHANGED { self.soon(); }
        self.chime();
    }
    /// A little later than the last change, so that many files are one piece of news
    fn chime(&self) { if self.eager.get() { self.ring.set(self.now.get() + 300_000_000); } }
    /// Is it time to look at what has changed?
    pub fn rings(&self, now: u64) -> bool { self.now.set(now); now >= self.ring.get() && { self.ring.set(u64::MAX); true } }
    /// How long until then
    pub fn next(&self, now: u64) -> u64 { match self.ring.get() { u64::MAX => u64::MAX, t => t.saturating_sub(now) } }
    fn soon(&self) { if self.due.get() == u64::MAX { self.due.set(self.now.get() + 2_000_000_000); } }
    fn made(&self, p: &str) { self.note(if self.shell.get() { SHELL } else { APP }, p); }
    /// Is it time to write down what is new?
    pub fn due(&self, now: u64) -> bool { self.now.set(now); now >= self.due.get() || self.seen.borrow().list.len() - self.seen.borrow().saved > MANY / 2 }
    /// What the file is to have in addition: who made what, and what has got another name. The store looks at the rest anyway when it
    /// is asked the first time after a start.
    pub fn save(&self) -> Option<String> {
        self.due.set(u64::MAX);
        let s = &mut *self.seen.borrow_mut();
        let mut t = String::new();
        if !s.signed && s.list[s.saved..].iter().any(|x| x.0 == APP) { s.signed = true; s.wrote += 1; t = format!("{BY}{}\n", self.who.borrow()); }
        for (k, p) in &s.list[s.saved..] { if *k != CHANGED { t.push(*k as char); t.push_str(p); t.push('\n'); s.wrote += 1; } }
        s.saved = s.list.len();
        if t.is_empty() { None } else { Some(t) }
    }
    /// What has changed since the last time, one line for each: a letter and the path (for a new name both, with a tab between them). A
    /// star comes first if everything has to be looked at. `file` is what was written down.
    pub fn take(&self, file: Option<String>) -> Vec<String> {
        let s = &mut *self.seen.borrow_mut();
        let mut v: Vec<String> = if std::mem::take(&mut s.lost) { vec![LOST.into()] } else { vec![] };
        // the last lines are in the list, too, and there with what has only changed
        let old: Vec<&str> = file.iter().flat_map(|b| b.lines()).filter(|l| l.len() > 1).collect();
        v.extend(old[..old.len().saturating_sub(s.wrote)].iter().map(|l| l.to_string()));
        if s.list.iter().any(|x| x.0 == APP) { v.push(format!("{BY}{}", self.who.borrow())); }
        v.extend(std::mem::take(&mut s.list).into_iter().map(|(k, p)| format!("{}{p}", k as char)));
        s.at.clear();
        (s.saved, s.wrote, s.signed) = (0, 0, false);
        self.ring.set(u64::MAX);
        self.due.set(u64::MAX);
        v
    }
    /// There is something to ask for.
    pub fn stirred(&self) -> bool { let s = self.seen.borrow(); s.lost || !s.list.is_empty() }

    // ---- what the file system says ----
    /// Its one name, if somebody may want to know what happens there. For everything else this has to be quick.
    pub fn of(&self, p: &str) -> Option<String> { if self.on.get() || p.starts_with("/sdcard") || p.starts_with("/storage/") || p.contains("//") || p.contains("/.") { let c = canon(p); if self.on.get() || media(&c) { return Some(c); } } None }
    pub fn opened(&self, h: u32, c: Option<String>, p: &str, write: bool, new: bool, cut: bool) {
        if c.is_none() && !write { return; }
        let path = c.unwrap_or_else(|| canon(p));
        let m = media(&path);
        if m && new { self.made(&path); }
        if self.on.get() {
            if new { self.tell(&path, CREATE, 0, true, false); } else if cut { self.tell(&path, MODIFY, 0, true, true); }
            self.tell(&path, OPEN, 0, true, true);
        }
        let mut l = self.held.borrow_mut();
        let h = h as usize;
        if l.len() <= h { l.resize_with(h + 1, || None); }
        l[h] = Some(Box::new(Held { path, write, media: m, changed: m && cut }));
    }
    fn with(&self, h: u32, f: impl FnOnce(&mut Held)) { if let Some(Some(x)) = self.held.borrow_mut().get_mut(h as usize) { f(x) } }
    pub fn read(&self, h: u32) { if self.on.get() { self.with(h, |x| self.tell(&x.path, ACCESS, 0, true, true)); } }
    pub fn wrote(&self, h: u32) {
        self.with(h, |x| {
            if x.media && !std::mem::replace(&mut x.changed, true) { self.note(CHANGED, &x.path); }
            if self.on.get() { self.tell(&x.path, MODIFY, 0, true, true); }
        });
    }
    /// It can be written to from now on without a word.
    pub fn mapped(&self, h: u32) { self.with(h, |x| x.changed |= x.media); }
    pub fn closed(&self, h: u32) {
        let x = match self.held.borrow_mut().get_mut(h as usize).and_then(|x| x.take()) { Some(x) => x, None => return };
        if x.media && x.changed { self.note(CHANGED, &x.path); }
        if self.on.get() { self.tell(&x.path, if x.write { CLOSE_WRITE } else { CLOSE_NOWRITE }, 0, true, true); }
    }
    pub fn folder(&self, c: &str) { if media(c) { self.made(c); } if self.on.get() { self.tell(c, CREATE | ISDIR, 0, true, false); } }
    pub fn removed(&self, c: &str, dir: bool) {
        if media(c) { self.note(CHANGED, c); }
        if !self.on.get() { return; }
        if !dir { self.tell(c, ATTRIB, 0, false, true); }
        self.tell(c, DELETE | if dir { ISDIR } else { 0 }, 0, true, false);
        self.gone(c);
    }
    /// `over`: there was a file with the new name.
    pub fn moved(&self, a: &str, b: &str, dir: bool, over: bool) {
        if a == b { return; }
        match (media(a), media(b)) {
            (true, true) => { let s = &mut *self.seen.borrow_mut(); s.push(MOVED, format!("{a}\t{b}")); s.at.clear(); self.soon(); self.chime(); }
            (true, false) => self.note(CHANGED, a),
            (false, true) => self.made(b),
            _ => {}
        }
        for x in self.held.borrow_mut().iter_mut().flatten() { if within(&x.path, a) { x.path = format!("{b}{}", &x.path[a.len()..]); x.media = media(&x.path); } }
        if !self.on.get() { return; }
        self.cookie.set(self.cookie.get() + 1);
        let d = if dir { ISDIR } else { 0 };
        self.tell(a, MOVED_FROM | d, self.cookie.get(), true, false);
        self.tell(b, MOVED_TO | d, self.cookie.get(), true, false);
        if over { if !dir { self.tell(b, ATTRIB, 0, false, true); } self.gone(b); }
        self.each(|e| for s in e.of.iter_mut() { if within(&s.path, a) { s.path = format!("{b}{}", &s.path[a.len()..]); } });
        self.tell(b, MOVE_SELF, 0, false, true);
    }
    pub fn dated(&self, c: &str) { if media(c) { self.note(CHANGED, c); } if self.on.get() { self.tell(c, ATTRIB, 0, true, true); } }
}
impl Seen {
    fn push(&mut self, kind: u8, p: String) {
        if self.list.len() >= MANY {
            // nobody has asked for a long time: then everything has to be looked at, and only who made something is worth remembering
            self.list.drain(..self.saved);
            self.list.retain(|x| x.0 != CHANGED);
            self.at.clear();
            (self.saved, self.wrote, self.signed, self.lost) = (0, 0, false, true);
        }
        self.list.push((kind, p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn all(e: &Rc<RefCell<Ear>>) -> Vec<String> { e.borrow_mut().news.drain(..).map(|n| format!("{}:{:x}:{}", n.wd, n.mask, n.name)).collect() }

    #[test]
    fn hears_what_linux_says() {
        let w = Watch::default();
        assert_eq!(w.of("/data/data/x/a"), None);
        let e = w.ear();
        let d = e.borrow_mut().add(canon("/data/user/0/x"), ALL).unwrap();
        // an old file is written to: that it is cut comes before that it is open
        let c = w.of("/data/data/x/a");
        w.opened(3, c, "", true, false, true);
        w.wrote(3);
        w.wrote(3);
        w.closed(3);
        assert_eq!(all(&e), [format!("{d}:2:a"), format!("{d}:20:a"), format!("{d}:2:a"), format!("{d}:8:a")]);
        // a new one, and one that watches the file itself
        w.opened(3, Some("/data/data/x/b".into()), "", true, true, false);
        w.closed(3);
        assert_eq!(all(&e), [format!("{d}:100:b"), format!("{d}:20:b"), format!("{d}:8:b")]);
        let f = e.borrow_mut().add("/data/data/x/b".into(), MOVE_SELF | DELETE_SELF).unwrap();
        let g = e.borrow_mut().add("/data/data/x/d".into(), ALL).unwrap();
        w.moved("/data/data/x/b", "/data/data/x/d/b", false, false);
        assert_eq!(all(&e), [format!("{d}:40:b"), format!("{g}:80:b"), format!("{f}:800:")]);
        w.removed("/data/data/x/d/b", false);
        assert_eq!(all(&e), [format!("{g}:200:b"), format!("{f}:400:"), format!("{f}:8000:")]);
        w.removed("/data/data/x/d", true);
        assert_eq!(all(&e), [format!("{d}:40000200:d"), format!("{g}:400:"), format!("{g}:8000:")]);
        e.borrow_mut().remove(d).unwrap();
        assert_eq!(all(&e), [format!("{d}:8000:")]);
        assert_eq!(e.borrow_mut().remove(d), Err(22));
        drop(e);
        w.folder("/data/data/x/e");
        assert!(!w.on());
    }

    #[test]
    fn an_event_as_bytes() {
        let n = News { wd: 1, mask: CREATE, cookie: 7, name: "sixteen-letters!".into() };
        let mut b = [9u8; 64];
        assert_eq!((n.size(), n.put(&mut b)), (48, 48));
        assert_eq!((&b[..16], &b[16..33]), (&[1, 0, 0, 0, 0, 1, 0, 0, 7, 0, 0, 0, 32, 0, 0, 0][..], &b"sixteen-letters!\0"[..]));
        assert_eq!(News { name: String::new(), ..n }.size(), 16);
    }

    #[test]
    fn tells_the_store_what_to_look_at() {
        let w = Watch::default();
        *w.who.borrow_mut() = "id.uji".into();
        assert_eq!(w.take(None), ["*"]);
        assert!(!w.stirred());
        let c = |p: &str| w.of(p);
        w.opened(1, c("/sdcard/DCIM/a.jpg"), "", true, true, false);
        w.wrote(1);
        w.closed(1);
        w.shell.set(true);
        w.opened(1, c("/storage/emulated/0/b"), "", true, true, false);
        w.closed(1);
        w.shell.set(false);
        assert_eq!(c("/storage/emulated/0/Android/data/x/f"), None);
        // the file for those who come later has only who made what
        w.dated("/storage/emulated/0/c");
        let made = "aid.uji\nc/storage/emulated/0/DCIM/a.jpg\ns/storage/emulated/0/b\n";
        assert_eq!((w.due(1), w.due(2_000_000_001)), (false, true));
        assert_eq!(w.save().as_deref(), Some(made));
        assert_eq!((w.save(), w.due(9_000_000_000)), (None, false));
        w.moved("/storage/emulated/0/DCIM", "/storage/emulated/0/Foto", true, false);
        w.removed("/storage/emulated/0/b", false);
        // before them, what an earlier process has left there
        let l = w.take(Some(format!("aid.lama\nc/storage/emulated/0/lama\n{made}")));
        assert_eq!(l, ["aid.lama", "c/storage/emulated/0/lama", "aid.uji", "c/storage/emulated/0/DCIM/a.jpg", "s/storage/emulated/0/b", "m/storage/emulated/0/c", "r/storage/emulated/0/DCIM\t/storage/emulated/0/Foto", "m/storage/emulated/0/b"]);
        assert!(!w.stirred() && w.take(None).is_empty());
        // whoever wants to hear of it does so when it is quiet again
        assert!(!w.rings(1));
        w.eager.set(true);
        w.dated("/storage/emulated/0/d");
        assert_eq!((w.rings(200_000_000), w.rings(400_000_000), w.rings(500_000_000)), (false, true, false));
        w.take(None);
        // too much to remember
        w.opened(1, c("/sdcard/satu"), "", true, true, false);
        for i in 0..MANY + 5 { w.dated(&format!("/storage/emulated/0/{i}")); }
        let l = w.take(None);
        assert_eq!((l[0].as_str(), l[2].as_str(), l.len() < 10), ("*", "c/storage/emulated/0/satu", true));
    }
    #[test]
    fn what_a_shell_sees() {
        let w = Watch::default();
        // the app that runs is not asked
        assert!(!w.barred("/data/system/prefs", false, true));
        w.shell.set(true);
        let look = |p: &str| !w.barred(p, false, false);
        for p in ["/system/etc/fonts.xml", "/sdcard/a", "/data", "/data/data", "/data/local/tmp", "/data/local/tmp/a", "/data/app/x.apk", "/database"] { assert!(look(p), "{p}"); }
        for p in ["/data/data/a.b", "/data/user/0/a.b/files", "/data/local/tmp/../../system/x", "//data//system", "/data/system", "/data/cache/x", "/data/user_de/0/a.b"] { assert!(!look(p), "{p}"); }
        assert!(w.barred("/data", true, false) && w.barred("/data/app", true, false) && !w.barred("/data/local/tmp", true, true) && w.barred("/data/app/x", false, true));
        // `run-as`: that app and no other
        *w.user.borrow_mut() = Some("a.b".into());
        assert!(!w.barred("/data/data/a.b/x", true, true) && w.barred("/data/data/a.bc", false, false) && !w.barred("/data/local/tmp/x", false, false) && w.barred("/data/local/tmp/x", false, true));
    }
}
