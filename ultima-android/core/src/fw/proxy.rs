//! StorageManager.openProxyFileDescriptor: a file whose contents an app makes
//! while somebody reads it. On Android the kernel asks through FUSE; here the
//! thread that reads leaves a question, the app's FuseAppLoop picks it up and
//! the thread goes on when the answer is there.
use crate::natives::io::{errno, new_fd, wake_io};
use crate::vfs::{FKind, OpenFile};
use crate::vm::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

const LOOKUP: i32 = 1;
const OPEN: i32 = 14;
const READ: i32 = 15;
const WRITE: i32 = 16;
const RELEASE: i32 = 18;
const FSYNC: i32 = 20;
/// As much at once, as on Android
const MOST: usize = 128 << 10;
struct Ask { cmd: i32, unique: u64, inode: u64, off: u64, size: u32, data: Vec<u8> }
/// What a thread is waiting for: (command, inode, where it began), how much of it is done
struct Talk { thread: u32, key: (i32, u64, u64), unique: u64, done: usize, answer: Option<(i64, Vec<u8>)> }
/// Between one StorageManager and those who read
#[derive(Default)]
pub struct Lane { asks: RefCell<VecDeque<Ask>>, talks: RefCell<Vec<Talk>>, last: Cell<u64>, /* the buffers that the app gave, by inode */ rooms: RefCell<Vec<(u64, u32)>> }
pub struct Made { lane: Rc<Lane>, inode: u64, pub size: Cell<u64> }
impl Drop for Made { fn drop(&mut self) { self.lane.ask(RELEASE, self.inode, 0, 0, vec![]); } }
impl Lane {
    fn ask(&self, cmd: i32, inode: u64, off: u64, size: u32, data: Vec<u8>) -> u64 {
        let unique = self.last.get() + 1;
        self.last.set(unique);
        self.asks.borrow_mut().push_back(Ask { cmd, unique, inode, off, size, data });
        unique
    }
    fn reply(&self, unique: u64, n: i64, b: Vec<u8>) { if let Some(t) = self.talks.borrow_mut().iter_mut().find(|t| t.unique == unique) { t.answer = Some((n, b)); } }
    /// The answer to a question of this thread, and how much it had before. The question is asked when there is none yet.
    fn hear(&self, thread: u32, key: (i32, u64, u64), more: impl FnOnce() -> (u32, Vec<u8>)) -> Option<(usize, i64, Vec<u8>)> {
        let mut l = self.talks.borrow_mut();
        if let Some(i) = l.iter().position(|t| t.thread == thread) {
            if l[i].key == key { return if l[i].answer.is_some() { let t = l.swap_remove(i); let (n, b) = t.answer.unwrap(); Some((t.done, n, b)) } else { None }; }
            // it gave up waiting for another one
            l.swap_remove(i);
        }
        let (size, data) = more();
        l.push(Talk { thread, key, unique: self.ask(key.0, key.1, key.2, size, data), done: 0, answer: None });
        None
    }
    fn on(&self, thread: u32, key: (i32, u64, u64), done: usize, off: u64, size: u32, data: Vec<u8>) { let unique = self.ask(key.0, key.1, off, size, data); self.talks.borrow_mut().push(Talk { thread, key, unique, done, answer: None }); }
}
/// Pieces of memory that are read or written one after the other, as if they were one
pub type Pieces<'a> = &'a [(*mut u8, usize)];
/// The part from `at` on, `n` bytes of it: `f` gets each piece, and where in the part it is
fn each(l: Pieces, mut at: usize, n: usize, mut f: impl FnMut(*mut u8, usize, usize)) {
    let mut done = 0;
    for (p, k) in l { if at >= *k { at -= *k; continue; } let m = (*k - at).min(n - done); if m == 0 { return; } f(unsafe { p.add(at) }, done, m); done += m; at = 0; }
}
fn made(vm: &Vm, fd: i32) -> Option<(Rc<Made>, u64, i32)> { let f = vm.ext.files.get(fd).ok()?; let f = f.borrow(); match &f.kind { FKind::Made(m) => Some((m.clone(), f.pos, f.flags)), _ => None } }
/// Is this such a file?
pub fn is(vm: &Vm, fd: i32) -> bool { vm.ext.files.get(fd).is_ok_and(|f| matches!(f.borrow().kind, FKind::Made(_))) }
fn moved(vm: &mut Vm, fd: i32, to: u64) { if let Ok(f) = vm.ext.files.get(fd) { f.borrow_mut().pos = to; } }
/// This thread begins something new. What it asked before is of no use to it any more, also if it is the same: it was interrupted while it waited, or had enough
/// without that. Nor is what threads have asked that are gone
fn begin(vm: &mut Vm) {
    let (me, threads) = (vm.t().id, &vm.threads);
    for l in &vm.ext.fw.lanes { l.talks.borrow_mut().retain(|t| t.thread != me && threads.get(t.thread as usize).is_some_and(|t| t.as_ref().is_some_and(|t| !t.dead))); }
}
/// Ok(None): the thread has to wait until something happens and then ask the same again, no longer `new`.
pub fn read(vm: &mut Vm, fd: i32, to: Pieces, at: Option<u64>, new: bool) -> Result<Option<usize>, i32> {
    if new { begin(vm); }
    let (m, pos, flags) = made(vm, fd).ok_or(9)?;
    if flags & 3 == 1 { return Err(9); }
    let (thread, from) = (vm.t().id, at.unwrap_or(pos));
    let want = to.iter().map(|p| p.1).sum::<usize>().min(m.size.get().saturating_sub(from) as usize);
    if want == 0 { return Ok(Some(0)); }
    let key = (READ, m.inode, from);
    let Some((done, n, d)) = m.lane.hear(thread, key, || (want.min(MOST) as u32, vec![])) else { wake_io(vm); return Ok(None) };
    let asked = (want - done).min(MOST);
    let n = if n < 0 { if done == 0 { return Err(-n as i32); } 0 } else { d.len().min(asked) };
    each(to, done, n, |p, at, k| unsafe { std::ptr::copy_nonoverlapping(d[at..at + k].as_ptr(), p, k) });
    let all = done + n;
    if n == asked && all < want { m.lane.on(thread, key, all, from + all as u64, (want - all).min(MOST) as u32, vec![]); wake_io(vm); return Ok(None); }
    if at.is_none() { moved(vm, fd, from + all as u64); }
    Ok(Some(all))
}
pub fn write(vm: &mut Vm, fd: i32, b: Pieces, at: Option<u64>, new: bool) -> Result<Option<usize>, i32> {
    if new { begin(vm); }
    let (m, pos, flags) = made(vm, fd).ok_or(9)?;
    if flags & 3 == 0 { return Err(9); }
    let (thread, from, len) = (vm.t().id, at.unwrap_or(pos), b.iter().map(|p| p.1).sum::<usize>());
    if len == 0 { return Ok(Some(0)); }
    let key = (WRITE, m.inode, from);
    let part = |o: usize| { let mut v = Vec::with_capacity((len - o).min(MOST)); each(b, o, (len - o).min(MOST), |p, _, k| v.extend_from_slice(unsafe { std::slice::from_raw_parts(p, k) })); v };
    let Some((done, n, _)) = m.lane.hear(thread, key, || (len.min(MOST) as u32, part(0))) else { wake_io(vm); return Ok(None) };
    if n < 0 && done == 0 { return Err(-n as i32); }
    let p = (len - done).min(MOST);
    let all = done + (n.max(0) as usize).min(p);
    m.size.set(m.size.get().max(from + all as u64));
    if n as usize == p && all < len { let d = part(all); m.lane.on(thread, key, all, from + all as u64, d.len() as u32, d); wake_io(vm); return Ok(None); }
    if at.is_none() { moved(vm, fd, from + all as u64); }
    Ok(Some(all))
}
pub fn sync(vm: &mut Vm, fd: i32, new: bool) -> Result<Option<usize>, i32> {
    if new { begin(vm); }
    let Some((m, ..)) = made(vm, fd) else { vm.ext.files.fsync(fd); return Ok(Some(0)) };
    match m.lane.hear(vm.t().id, (FSYNC, m.inode, 0), || (0, vec![])) { None => { wake_io(vm); Ok(None) } Some((_, n, _)) if n < 0 => Err(-n as i32), _ => Ok(Some(0)) }
}
/// The same for natives of Java, which run again from their start after they have waited: `nstate` says whether this is the first time.
pub fn native(vm: &mut Vm, f: impl FnOnce(&mut Vm, bool) -> Result<Option<usize>, i32>) -> Result<Result<usize, i32>, Trap> {
    let new = vm.t().nstate == 0;
    match f(vm, new) { Ok(Some(n)) => Ok(Ok(n)), Err(e) => Ok(Err(e)), Ok(None) => { vm.t().nstate = 1; Err(Trap::Block(Wait::Io(-1, false))) } }
}

/// A copy that a thread is making, piece by piece: of what, from where on, how much it has, and the file for it
pub struct Copy { thread: u32, of: Rc<Made>, from: u64, len: u64, done: u64, to: i32 }
/// `len` bytes from `from` on as a file without a name, for those who cannot wait in the middle: maps, and what reads pictures and sound here. None: this is not such
/// a file. The thread waits in between and comes back; whoever gets the file closes it.
pub fn real(vm: &mut Vm, fd: i32, from: u64, len: u64) -> Result<Option<i32>, Result<Trap, i32>> {
    let Some((m, ..)) = made(vm, fd) else { return Ok(None) };
    let (thread, len) = (vm.t().id, len.min(m.size.get().saturating_sub(from)));
    let had = vm.ext.fw.copies.iter().position(|c| c.thread == thread).map(|i| vm.ext.fw.copies.swap_remove(i));
    let mut new = false;
    let mut c = match had {
        Some(c) if Rc::ptr_eq(&c.of, &m) && (c.from, c.len) == (from, len) => c,
        // (it did not come back for the other one)
        had => { new = true; if let Some(c) = had { let _ = vm.ext.files.close(c.to); } Copy { thread, of: m, from, len, done: 0, to: crate::natives::io::memory(vm).map_err(Err)? } }
    };
    let mut b = vec![0u8; MOST.min(len as usize)];
    while c.done < len {
        let n = b.len().min((len - c.done) as usize);
        let r = match read(vm, fd, &[(b.as_mut_ptr(), n)], Some(from + c.done), std::mem::take(&mut new)) {
            Ok(Some(0)) => break,
            Ok(Some(n)) => vm.ext.files.write(c.to, &b[..n], Some(c.done)).map(|_| n),
            Ok(None) => { vm.ext.fw.copies.push(c); return Err(Ok(Trap::Block(Wait::Io(fd, false)))); }
            Err(e) => Err(e),
        };
        match r { Ok(n) => c.done += n as u64, Err(e) => { let _ = vm.ext.files.close(c.to); return Err(Err(e)); } }
    }
    Ok(Some(c.to))
}
/// All of it, for natives of Java. An error of the app's is as if there were nothing in it.
pub fn whole(vm: &mut Vm, fd: i32) -> Result<Option<i32>, Trap> { match real(vm, fd, 0, u64::MAX) { Ok(r) => Ok(r), Err(Ok(t)) => Err(t), Err(Err(_)) => Ok(crate::natives::io::memory(vm).ok()) } }

pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Sys;");
    n.n("made", |vm, a| { let fd = crate::natives::io::fd_int(vm, a.r(0)); Ok(is(vm, fd) as u64) });
    // the number of a new lane, and what FuseAppLoop is given to find it
    n.n("lane", |vm, _| { vm.ext.fw.lanes.push(Rc::default()); Ok(vm.ext.fw.lanes.len() as u64) });
    n.n("laneEnd", |vm, a| { let fd = vm.ext.files.add(OpenFile { kind: FKind::Event(a.u(0) as u64), pos: 0, flags: 2, path: String::new() }); Ok(new_fd(vm, fd) as u64) });
    n.n("laneFile", |vm, a| {
        let (inode, me) = (a.u(1) as u64, vm.t().id);
        let Some(l) = vm.ext.fw.lanes.get(a.u(0) as usize - 1).cloned() else { return Ok(0) };
        if vm.t().nstate == 0 { begin(vm); }
        let t = vm.t();
        // how long it is first, then whether it may be opened
        if t.nstate < 2 {
            t.nstate = 1;
            let Some((_, n, _)) = l.hear(me, (LOOKUP, inode, 0), || (0, vec![])) else { wake_io(vm); return Err(Trap::Block(Wait::Io(-1, false))) };
            if n < 0 { return errno(vm, "open", -n as i32); }
            t.nstate = 2;
            t.wseq = n as u64;
        }
        let Some((_, n, _)) = l.hear(me, (OPEN, inode, 0), || (0, vec![])) else { wake_io(vm); return Err(Trap::Block(Wait::Io(-1, false))) };
        if n < 0 { return errno(vm, "open", -n as i32); }
        let fd = vm.ext.files.add(OpenFile { kind: FKind::Made(Rc::new(Made { lane: l, inode, size: Cell::new(t.wseq) })), pos: 0, flags: a.i(2), path: format!("/mnt/appfuse/{inode}") });
        Ok(new_fd(vm, fd) as u64)
    });

    n.class("Lcom/android/internal/os/FuseAppLoop;");
    fn lane(a: A) -> &'static Rc<Lane> { unsafe { &*(a.j(1) as usize as *const Rc<Lane>) } }
    n.n("native_new", |vm, a| {
        let i = match vm.ext.files.get(a.i(1)).map(|f| match f.borrow().kind { FKind::Event(n) => n as usize, _ => 0 }) { Ok(i) => i, Err(_) => 0 };
        let _ = vm.ext.files.close(a.i(1));
        let Some(l) = i.checked_sub(1).and_then(|i| vm.ext.fw.lanes.get(i)) else { return Ok(0) };
        Ok(crate::handle(l.clone()))
    });
    n.n("native_delete", |_, a| { if a.j(1) != 0 { unsafe { drop(Box::from_raw(a.j(1) as usize as *mut Rc<Lane>)); } } Ok(0) });
    n.n("native_start", |vm, a| {
        if a.j(1) == 0 { return Ok(0); }
        let l = lane(a);
        let Some(q) = l.asks.borrow_mut().pop_front() else { return Err(Trap::Block(Wait::Io(-1, false))) };
        let c = vm.boot("Lcom/android/internal/os/FuseAppLoop;");
        let long = |x: u64| [x as u32, (x >> 32) as u32];
        let ([u, u2], [i, i2], [o, o2]) = (long(q.unique), long(q.inode), long(q.off));
        if q.cmd == OPEN {
            let m = vm.method(c, "onOpen", "(JJ)[B");
            return Err(Trap::call(m, &[a.r(0), u, u2, i, i2]).then(|vm, st, r| {
                let l = unsafe { &*((st[0] as u64 | (st[1] as u64) << 32) as usize as *const Rc<Lane>) };
                let g = vm.global(r.unwrap_or(0) as u32);
                if g != 0 { l.rooms.borrow_mut().push((st[2] as u64, g)); }
                Ok(0)
            }, &[a.u(1), a.u(2), i], 0).retry());
        }
        let room = l.rooms.borrow().iter().find(|r| r.0 == q.inode).map_or(0, |r| r.1);
        let b = match q.cmd { READ if room != 0 => vm.globals[room as usize], WRITE => vm.arr_bytes(&q.data), _ => 0 };
        if q.cmd == RELEASE { l.rooms.borrow_mut().retain(|r| r.0 != q.inode); if room != 0 { vm.drop_global(room); } }
        let m = vm.method(c, "onCommand", "(IJJJI[B)V");
        Err(Trap::call(m, &[a.r(0), q.cmd as u32, u, u2, i, i2, o, o2, q.size, b]).retry())
    });
    fn told(vm: &mut Vm, a: A, n: i64, b: Vec<u8>) -> NRes { if a.j(1) != 0 { lane(a).reply(a.j(3) as u64, n, b); wake_io(vm); } Ok(0) }
    n.n("native_replySimple", |vm, a| told(vm, a, a.i(5) as i64, vec![]));
    n.n("native_replyOpen", |vm, a| told(vm, a, 0, vec![]));
    n.n("native_replyLookup", |vm, a| told(vm, a, a.j(7), vec![]));
    n.n("native_replyGetAttr", |vm, a| told(vm, a, a.j(7), vec![]));
    n.n("native_replyWrite", |vm, a| told(vm, a, a.i(5) as i64, vec![]));
    n.n("native_replyRead", |vm, a| { let b = vm.cut(a.r(6), 0, a.i(5).max(0) as u32)?.to_vec(); told(vm, a, a.i(5) as i64, b) });
}
