//! Opening files on the side. On Windows a virus scanner reads a file that is new to it before anybody gets it, which takes 5 to 25 ms each time on a slow laptop;
//! a hard disk may have to turn first. All threads of Java stand still meanwhile, the one that draws, too. So as soon as this happens here, whoever can come back (`Fs::patience`) has to:
//! he is told `SOON`, a helper opens the file (`Fs::errand`), and the same question finds it open.
use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What the system opened, or the number of its error
pub type Got = Result<isize, u32>;
/// Not yet: the number for `SOON`
pub const LATER: u32 = 0xe000_0001;
/// Which thread asks, if it can come back in a moment. For one question
pub static WHO: AtomicU32 = AtomicU32::new(NOBODY);
pub const NOBODY: u32 = u32::MAX;

/// This takes long.
const SLOW: Duration = Duration::from_millis(1);
/// One that was slow counts for so many that were not; from here on helpers do it; more is not remembered.
const EVEN: u32 = 64;
const WARY: u32 = 100;
const FULL: u32 = 1000;
/// Whoever has not come back for a file that has been open for so long has forgotten it: a signal has led him elsewhere. If a thread ends that is known at once (`gone`).
const GONE: Duration = Duration::from_secs(60);
/// When to look for those, in ns
pub const LOOK: u64 = 61_000_000_000;
/// Longer names than this are opened the usual way.
const NAME: usize = 1000;

/// `who` has asked for `key` and gets what comes of it, nobody else: it may be from before somebody put another file there. `n`: which question that is.
/// However long it takes he waits, for to open a file can change it, and that must not happen twice.
struct Asked { who: u32, key: u64, n: u64, got: Option<(Got, Duration, Instant)> }
struct All { asked: Vec<Asked>, n: u64, jobs: VecDeque<Box<dyn FnOnce() + Send>>, known: BTreeSet<u64>, score: u32,
    /// for the log: how many a helper has opened, how long that took together, and the longest; the same for those that were slow and that nobody could put off
    aside: (u32, Duration, Duration), here: (u32, Duration, Duration) }
static ALL: Mutex<All> = Mutex::new(All { asked: Vec::new(), n: 0, jobs: VecDeque::new(), known: BTreeSet::new(), score: 0, aside: (0, Duration::ZERO, Duration::ZERO), here: (0, Duration::ZERO, Duration::ZERO) });
fn all() -> MutexGuard<'static, All> { ALL.lock().unwrap_or_else(|e| e.into_inner()) }
impl All {
    fn count(&mut self, d: Duration, aside: bool) {
        self.score = if d > SLOW { (self.score + EVEN).min(FULL) } else { self.score.saturating_sub(1) };
        if !aside && d <= SLOW { return; }
        let n = if aside { &mut self.aside } else { &mut self.here };
        *n = (n.0 + 1, n.1 + d, n.2.max(d));
    }
}
/// A number for a name
pub fn key<C: Copy + Into<u32>>(p: &[C]) -> u64 { p.iter().fold(0xcbf2_9ce4_8422_2325, |h, c| { let c: u32 = (*c).into(); (h ^ c as u64).wrapping_mul(0x100_0000_01b3) }) }
/// For tests: opening a file for the first time takes so many ms, and with a ! behind that number no helper does it (TINYDROID_SLOW).
fn slow() -> (u64, bool) { static L: std::sync::OnceLock<(u64, bool)> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("TINYDROID_SLOW").map_or((0, false), |v| (v.trim_end_matches('!').parse().unwrap_or(0), v.ends_with('!')))) }
fn lag() { let ms = slow().0; if ms != 0 { std::thread::sleep(Duration::from_millis(ms)); } }
/// The name lies on the stack while the system looks at it: a page of the heap may be put away at any time while somebody else runs, and the system does not ask for it back.
fn call<C: Copy + Default>(path: &[C], how: [u32; 3], f: fn(*const C, [u32; 3]) -> Got) -> Got {
    let mut b = [C::default(); NAME + 1];
    b[..path.len()].copy_from_slice(path);
    let b = std::hint::black_box(&b);
    tinydroid_core::hands::calm(|| f(b.as_ptr(), how))
}
/// Open `path`, which ends with a zero, by `f`. `name`: its number (`key`). `quick`: that will not take long. Err(LATER): not yet, see above.
pub fn open<C: Copy + Default + Send + 'static>(name: u64, path: &[C], how: [u32; 3], quick: bool, f: fn(*const C, [u32; 3]) -> Got) -> Got {
    let key = how.iter().fold(name, |h, v| (h ^ *v as u64).wrapping_mul(0x100_0000_01b3));
    let mut a = all();
    let who = WHO.load(Relaxed);
    if who != NOBODY {
        if let Some(i) = a.asked.iter().position(|x| x.who == who && x.key == key) {
            if a.asked[i].got.is_none() { return Err(LATER); }
            let (r, d, _) = a.asked.swap_remove(i).got.unwrap();
            a.count(d, true);
            return r;
        }
        if !quick && a.score > WARY && !slow().1 && path.len() <= NAME && !a.known.contains(&name) {
            a.n += 1;
            let n = a.n;
            a.asked.push(Asked { who, key, n, got: None });
            let path = path.to_vec();
            a.jobs.push_back(Box::new(move || {
                let at = Instant::now();
                lag();
                let r = call(&path, how, f);
                let now = Instant::now();
                if let Some(x) = all().asked.iter_mut().find(|x| x.n == n) { x.got = Some((r, now - at, now)); return; }
                if let Ok(h) = r { crate::os::fs::shut(h); }
            }));
            return Err(LATER);
        }
    }
    let known = quick || a.known.contains(&name);
    drop(a);
    let at = Instant::now();
    if !known { lag(); }
    let r = f(path.as_ptr(), how);
    all().count(at.elapsed(), false);
    r
}
/// What a helper has to do before the question that was just answered with LATER can be answered
pub fn errand() -> Option<Box<dyn FnOnce() + Send>> { all().jobs.pop_front() }
/// This file was opened and nobody changes it: the next time it is quick. Or somebody has changed it, or is about to.
pub fn note(name: u64, changed: bool) { let mut a = all(); if changed { a.known.remove(&name); } else { if a.known.len() > 4096 { a.known.clear(); } a.known.insert(name); } }
/// Many files have other names now.
pub fn forget() { all().known.clear(); }
/// Does somebody have to look (`sweep`) in a while?
pub fn waits() -> bool { !all().asked.is_empty() }
/// Files that nobody has come back for are closed.
pub fn sweep() {
    let mut l = vec![];
    all().asked.retain(|x| match x.got { Some((r, _, at)) if at.elapsed() > GONE => { l.extend(r.ok()); false } _ => true });
    for h in l { crate::os::fs::shut(h); }
}
/// This thread is no more: what it has asked for is closed, or will be as soon as it is open.
pub fn gone(who: u32) {
    let mut l = vec![];
    all().asked.retain(|x| if x.who == who { l.extend(x.got.and_then(|g| g.0.ok())); false } else { true });
    for h in l { crate::os::fs::shut(h); }
}
/// For the log
pub fn said() -> String {
    let a = all();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let mut s = String::new();
    if a.aside.0 != 0 { s = format!("; {} files opened on the side, {:.1} ms on average, {:.0} at most", a.aside.0, ms(a.aside.1) / a.aside.0 as f64, ms(a.aside.2)); }
    if a.here.0 != 0 { s.push_str(&format!("; {} files that were slow to open, {:.1} ms on average, {:.0} at most", a.here.0, ms(a.here.1) / a.here.0 as f64, ms(a.here.2))); }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Takes so many ms, and then this is the error.
    fn late(p: *const u8, w: [u32; 3]) -> Got { assert_eq!(unsafe { *p.add(1) }, b'a'); std::thread::sleep(Duration::from_millis(w[0] as u64)); Err(w[1]) }
    #[test]
    fn whoever_can_come_back_does_so_when_files_are_slow() {
        let (k, p) = (key(b"/a"), b"/a\0");
        for _ in 0..2 { assert_eq!(open(k, p, [2, 7, 0], false, late), Err(7)); }
        WHO.store(3, Relaxed);
        assert_eq!(open(k, p, [2, 8, 0], false, late), Err(LATER));
        let job = errand().unwrap();
        // the same question again: it is being done
        assert_eq!(open(k, p, [2, 8, 0], false, late), Err(LATER));
        assert!(errand().is_none() && waits());
        std::thread::spawn(job).join().unwrap();
        assert_eq!(open(k, p, [2, 8, 0], false, late), Err(8));
        // opened before and not changed since: that is quick, and no job for others
        note(k, false);
        assert_eq!(open(k, p, [0, 9, 0], false, late), Err(9));
        note(k, true);
        assert_eq!(open(k, p, [0, 9, 0], false, late), Err(LATER));
        assert_eq!(open(k, p, [0, 9, 0], true, late), Err(LATER));
        errand().unwrap()();
        assert_eq!(open(k, p, [0, 9, 0], false, late), Err(9));
        // two threads ask for the same: each gets its own, and what somebody asked for who is gone nobody gets
        note(k, true);
        assert_eq!(open(k, p, [0, 5, 0], false, late), Err(LATER));
        WHO.store(4, Relaxed);
        assert_eq!(open(k, p, [0, 5, 0], false, late), Err(LATER));
        let (one, two) = (errand().unwrap(), errand().unwrap());
        one();
        assert_eq!(open(k, p, [0, 5, 0], false, late), Err(LATER));
        gone(3);
        two();
        assert_eq!(open(k, p, [0, 5, 0], false, late), Err(5));
        assert!(!waits());
        WHO.store(NOBODY, Relaxed);
    }
}
