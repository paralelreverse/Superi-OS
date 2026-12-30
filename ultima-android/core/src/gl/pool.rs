//! A few threads of the system that help with drawing: tiles of OpenGL, and strips of big pictures on the screen (fw/view.rs). They come with the first
//! big picture, sleep when there is nothing to do, and leave with the last one who wants them. In a browser there are none.
use crate::a64::trap::tried;
use crate::hands;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::*;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

type Job = *const (dyn Fn(usize, usize) + Sync);
#[derive(Clone, Copy)]
struct Ptr(Job);
unsafe impl Send for Ptr {}
#[derive(Default)]
struct State { turn: u64, job: Option<Ptr>, n: usize, /* so many helpers may come */ most: usize, quit: bool }
#[derive(Default)]
struct Shared { s: Mutex<State>, done: Condvar, next: AtomicUsize, /* helpers that are at it; changes only while `s` is held */ busy: AtomicUsize, /* one of them has broken */ broken: AtomicBool }
/// Whoever sleeps looks at nothing but this until it is another number. The rest is in the heap, where a page may just be on its way back out of a packed one:
/// on Windows all who are awake are stopped while that happens, and those who sleep need not be.
static NEWS: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());
fn ring() { *NEWS.0.lock().unwrap() += 1; NEWS.1.notify_all(); }
pub struct Pool { sh: Arc<Shared>, th: Vec<std::thread::JoinHandle<()>> }
impl Pool {
    /// `n` helpers besides the caller
    pub fn new(n: usize) -> Pool {
        let n = n.min(hands::PAINTERS);
        let sh = Arc::new(Shared::default());
        let mut th = vec![];
        if n > 0 { hands::hello(0); }
        sh.busy.store(n, Ordering::SeqCst);
        for k in 0..n {
            let s = sh.clone();
            // drawing needs little stack, and what is not touched costs nothing
            if let Ok(t) = std::thread::Builder::new().name(format!("gl {k}")).stack_size(256 << 10).spawn(move || help(&s, k + 1)) { th.push(t); } else { ready(&sh); }
        }
        // until the host knows them, they must not meet a page that is on its way back
        let mut s = sh.s.lock().unwrap();
        while sh.busy.load(Ordering::SeqCst) > 0 { s = sh.done.wait(s).unwrap(); }
        drop(s);
        Pool { sh, th }
    }
    pub fn helpers(&self) -> usize { self.th.len() }
    /// Do `f(job, who)` for all jobs up to n; back when all are done.
    pub fn run(&self, n: usize, f: &(dyn Fn(usize, usize) + Sync)) { self.with(self.th.len(), n, f) }
    /// The same with `most` helpers. Who wakes up when all jobs are taken is too late, and nobody waits for him.
    pub fn with(&self, most: usize, n: usize, f: &(dyn Fn(usize, usize) + Sync)) {
        if n == 0 { return; }
        if n == 1 || most == 0 || self.th.is_empty() { for i in 0..n { f(i, 0); } return; }
        self.sh.next.store(0, Ordering::Relaxed);
        { let mut s = self.sh.s.lock().unwrap(); s.turn += 1; s.n = n; s.most = most; s.job = Some(Ptr(unsafe { std::mem::transmute::<*const (dyn Fn(usize, usize) + Sync + '_), Job>(f) })); }
        ring();
        // whatever happens to this one: `f` has to stay as long as somebody is at it
        let mine = tried(|| work(&self.sh, n, f, 0));
        if mine.is_none() { self.sh.next.store(n, Ordering::Relaxed); }
        // from here on nobody begins with it
        self.sh.s.lock().unwrap().job = None;
        // what is left is short as a rule, and to be woken takes longer
        let mut k = 0;
        while self.sh.busy.load(Ordering::Acquire) > 0 && k < 4000 { k += 1; std::hint::spin_loop(); }
        let mut s = self.sh.s.lock().unwrap();
        while self.sh.busy.load(Ordering::SeqCst) > 0 { s = self.sh.done.wait(s).unwrap(); }
        drop(s);
        // as if this one had done all of it alone
        if self.sh.broken.swap(false, Ordering::SeqCst) || mine.is_none() { let what = crate::a64::trap::said(); panic!("a painter: {what}"); }
    }
}
fn work(sh: &Shared, n: usize, f: &(dyn Fn(usize, usize) + Sync), who: usize) { loop { let i = sh.next.fetch_add(1, Ordering::Relaxed); if i >= n { return; } f(i, who); } }
fn help(sh: &Shared, who: usize) {
    let me = hands::MOST + who - 1;
    hands::hello(me);
    ready(sh);
    let (mut turn, mut heard) = (0, 0);
    loop {
        let job = { let s = sh.s.lock().unwrap(); if s.quit { return; } if s.turn == turn { None } else { turn = s.turn; let j = s.job.filter(|_| who <= s.most).map(|j| (j, s.n)); if j.is_some() { sh.busy.fetch_add(1, Ordering::SeqCst); } j } };
        if let Some((job, n)) = job { if tried(|| work(sh, n, unsafe { &*job.0 }, who)).is_none() { sh.broken.store(true, Ordering::SeqCst); sh.next.store(n, Ordering::Relaxed); } ready(sh); continue; }
        heard = hands::off_as(me, || { let mut n = NEWS.0.lock().unwrap(); while *n == heard { n = NEWS.1.wait(n).unwrap(); } *n });
    }
}
fn ready(sh: &Shared) { let _s = sh.s.lock().unwrap(); if sh.busy.fetch_sub(1, Ordering::SeqCst) == 1 { sh.done.notify_one(); } }
impl Drop for Pool { fn drop(&mut self) { self.sh.s.lock().unwrap().quit = true; ring(); for t in self.th.drain(..) { let _ = t.join(); } } }
/// While a game runs, all processors draw; otherwise some stay free for whatever else the computer does.
pub fn game(on: bool) { ALL.store(on, Ordering::Relaxed); }
static ALL: AtomicBool = AtomicBool::new(false);
/// How many helpers make sense here
pub fn helpers() -> usize {
    if cfg!(target_arch = "wasm32") { return 0; }
    // (Linux reads files to answer that)
    static MAY: OnceLock<(Option<usize>, usize)> = OnceLock::new();
    let (wish, all) = *MAY.get_or_init(|| (std::env::var("TINYDROID_GLTHREADS").ok().and_then(|v| v.parse().ok()), std::thread::available_parallelism().map_or(0, |n| n.get() - 1)));
    wish.unwrap_or(all.min(if ALL.load(Ordering::Relaxed) { 15 } else { 3 }))
}
/// The one crew that everybody uses: the host knows each of them by its number, so there cannot be two. It is there as long as somebody keeps it.
pub fn shared() -> Rc<Pool> {
    thread_local! { static ONE: RefCell<Weak<Pool>> = const { RefCell::new(Weak::new()) }; }
    ONE.with(|o| { let mut o = o.borrow_mut(); if let Some(p) = o.upgrade() { return p; } let p = Rc::new(Pool::new(helpers())); *o = Rc::downgrade(&p); p })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every job is done once and before `with` is back, however short the turns are and whoever comes too late for them.
    #[test]
    fn all_jobs_once() {
        let p = Pool::new(3);
        for turn in 0..20_000usize {
            let (n, most) = (turn % 9, turn / 9 % 4);
            let did: Vec<AtomicUsize> = (0..n).map(|_| AtomicUsize::new(0)).collect();
            p.with(most, n, &|i, who| { assert!(who <= most); did[i].fetch_add(1, Ordering::Relaxed); if turn % 64 == 0 { std::thread::yield_now(); } });
            assert!(did.iter().all(|d| d.load(Ordering::Relaxed) == 1), "turn {turn}");
        }
    }
    /// Somebody breaks while he paints: whoever waits hears of it, and nobody waits for ever. Afterwards the others go on.
    #[test]
    fn one_breaks() {
        let p = Pool::new(3);
        for turn in 0..200usize {
            let (n, bad) = (8, turn % 8);
            let done = AtomicUsize::new(0);
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.with(3, n, &|i, _| { std::thread::sleep(std::time::Duration::from_micros(50)); if i == bad { panic!("a painter breaks, as it should"); } done.fetch_add(1, Ordering::SeqCst); })));
            assert!(r.is_err());
            let was = done.load(Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_micros(200));
            assert_eq!(was, done.load(Ordering::SeqCst), "somebody was still at it");
            let all = AtomicUsize::new(0);
            p.run(20, &|_, _| { all.fetch_add(1, Ordering::SeqCst); });
            assert_eq!(all.load(Ordering::SeqCst), 20);
        }
    }
    /// Two who need one get the same, and it leaves with the last of them.
    #[test]
    fn one_crew() {
        let (a, b) = (shared(), shared());
        assert!(Rc::ptr_eq(&a, &b));
        let w = Rc::downgrade(&a);
        drop((a, b));
        assert!(w.upgrade().is_none());
        shared().run(5, &|_, _| {});
    }
}
