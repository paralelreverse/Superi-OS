// Some texts follow Android (Apache-2.0), see NOTICE
//! Runtime.exec and ProcessBuilder. There are no other processes: what an app starts is a job of the same
//! shell that adb talks to, with pipes that Java reads and writes like any other. A job sees what a program
//! of an app sees: its own user, and nothing that only the shell of adb may do.
use super::sh::{Fds, Io, Sh};
use super::*;
use crate::natives::io::wake_io;
use crate::vfs::{FKind, Fd, OpenFile};
use crate::pty::Pty;
use crate::vm::{Nats, NRes, Trap, Vm, Wait, A};

type Queue = Rc<RefCell<VecDeque<u8>>>;
/// The end of a pipe that a job has. However often the shell passes it on, it counts once: a pipe is closed when nobody else has the queue.
pub struct End(Queue);
/// As much as a pipe of Linux holds
const FULL: usize = 64 << 10;
/// Writes to a queue that a file descriptor reads; false if nobody has it open any more.
pub async fn put(cx: &Cx, e: &End, b: &[u8]) -> bool {
    let q = &e.0;
    for c in b.chunks(16 << 10) {
        cx.until(|| if q.borrow().len() < FULL || Rc::strong_count(q) == 1 { Some(()) } else { None }).await;
        if Rc::strong_count(q) == 1 { return false; }
        q.borrow_mut().extend(c);
        wake_io(cx.vm());
    }
    true
}
/// Some bytes, nothing once the other side has closed.
pub async fn take(cx: &Cx, e: &End, n: usize) -> Vec<u8> { let q = &e.0; cx.until(|| if !q.borrow().is_empty() || Rc::strong_count(q) == 1 { Some(()) } else { None }).await; let mut q = q.borrow_mut(); let k = n.min(q.len()); q.drain(..k).collect() }

/// `code`: how it ended, less than 0 is the signal that did it. `native`: a child of native code, which waits for it itself. `tty`: the terminal in front of it.
pub struct Proc { pid: u32, cx: Cx, job: Option<Job>, code: Rc<Cell<Option<i32>>>, native: bool, tty: Option<Rc<Pty>> }
const HUP: i32 = 1;
const INT: i32 = 2;
const TERM: i32 = 15;

/// Programs that a phone does not have, or that are not for apps
pub fn hidden(n: &str) -> bool { matches!(n, "fps" | "game" | "gl" | "inti" | "web" | "putar" | "laju" | "bantuan" | "start" | "stop") }
/// May a program of an app do this? The answer of a phone if not: exit code and complaint.
pub fn refused(name: &str, a: &[String]) -> Option<(i32, String)> {
    let w = |i: usize| a.get(i).map_or("", |x| x.as_str());
    let deny = |s: String| Some((255, s));
    match name {
        "fps" | "game" | "gl" | "inti" | "web" | "putar" | "laju" | "bantuan" => Some((127, format!("/system/bin/sh: {}: inaccessible or not found\n", a[0]))),
        "input" | "monkey" | "uiautomator" | "svc" | "content" | "appops" | "ime" | "run-as" | "start" | "stop" => deny(format!("{name}: Permission denied\n")),
        "reboot" => Some((1, "reboot: Operation not permitted\n".into())),
        "screencap" => Some((1, "Capturing failed.\n".into())),
        "setprop" => Some((1, format!("setprop: failed to set property '{}' to '{}'\n", w(1), w(2)))),
        "dumpsys" => deny(format!("Permission Denial: can't dump {} from pid=4321, uid=10085 due to missing android.permission.DUMP permission\n", if w(1).is_empty() { "services" } else { w(1) })),
        "cmd" if w(1) != "package" => deny(format!("cmd: Failure calling service {}: Operation not permitted\n", w(1))),
        "cmd" | "pm" => { let k = if name == "cmd" { 2 } else { 1 }; if matches!(w(k), "" | "list" | "path" | "has-feature" | "get-install-location" | "get-max-users" | "resolve-activity" | "query-activities") { None } else { deny(format!("\nException occurred while executing '{}':\njava.lang.SecurityException: Neither user 10085 nor current process has the permission for this\n", w(k))) } }
        "am" => if matches!(w(1), "" | "start" | "start-activity" | "broadcast" | "startservice" | "start-service" | "stopservice" | "get-current-user" | "to-uri" | "to-intent-uri") { None } else { deny(format!("\nException occurred while executing '{}':\njava.lang.SecurityException: Permission Denial: {} from pid=4321, uid=10085\n", w(1), w(1))) },
        "settings" if matches!(w(1), "put" | "delete" | "reset") => deny("\nException occurred while executing:\njava.lang.SecurityException: Permission denial: writing to settings requires:android.permission.WRITE_SECURE_SETTINGS\n".into()),
        _ => None,
    }
}
/// Can this be started? An error number if not.
fn there(cx: &Cx, prog: &str, cwd: &str) -> Result<(), i32> {
    let n = prog.rsplit('/').next().unwrap_or("");
    let known = !hidden(n) && cmds::file(cx, n);
    if !prog.contains('/') { return if known { Ok(()) } else { Err(2) }; }
    if known && ["/system/bin/", "/vendor/bin/", "/bin/"].iter().any(|d| prog.strip_prefix(d) == Some(n)) { return Ok(()); }
    let p = crate::vfs::norm(&if prog.starts_with('/') { prog.into() } else { format!("{cwd}/{prog}") });
    cmds::stat(cx, &p, true)?;
    // scripts are read by the shell, programs get a process of their own
    let f = &mut cx.vm().ext.files;
    let fd = f.open(&p, 0, 0)?;
    let mut b = [0u8; 20];
    let r = f.read(fd, &mut b, Some(0), &mut |_| {});
    let _ = f.close(fd);
    match r { Ok(Some(n)) if n > 1 && &b[..2] == b"#!" => Ok(()), Ok(Some(20)) if &b[..5] == b"\x7fELF\x02" && b[18] == 183 => Ok(()), Ok(Some(_)) if &b[..4] == b"\x7fELF" => Err(8), _ => Err(13) }
}
/// What the shell makes of an open file. It gets a number of its own there, so that it outlives the one that the app has.
fn io_of(vm: &mut Vm, cx: &Cx, f: &Fd, out: bool) -> Io {
    match &f.borrow().kind {
        FKind::Log(p) => Io::Say(*p),
        FKind::Chan(r, w) => (if out { w } else { r }).clone().map_or(Io::Null, |q| Io::Queue(Rc::new(End(q)))),
        FKind::File(_) => { let n = vm.ext.files.add_fd(f.clone()); let (at, app) = { let f = f.borrow(); (f.pos, f.flags & crate::vfs::O_APPEND != 0) }; Io::File(Rc::new(File { cx: cx.clone(), fd: n }), Rc::new(Cell::new(at)), app) }
        FKind::Pty(e) if out => Io::Tty(e.p.out.clone()),
        _ => Io::Null,
    }
}
/// The number of the next program
pub fn number(vm: &mut Vm) -> u32 { let pid = vm.next_seq as u32 % 20_000 + 5000; vm.next_seq += 1; pid }
fn add(vm: &mut Vm, p: Proc) { vm.ext.adb.get_or_insert_with(Default::default).jobs.push(p); }

// ---- children of native code (a64/child.rs) ----
/// Can this be started from there? An error number if not
pub fn able(vm: &mut Vm, prog: &str, dir: &str) -> Result<(), i32> { let cx = Conn::new().cx; let p = if prog.contains('/') { prog.to_string() } else { format!("./{prog}") }; *cx.0.own.borrow_mut() = Some(VecDeque::new()); Probe { vm }.with(&cx, |cx| there(cx, &p, dir)) }
/// One that has ended without becoming a program
pub fn over(vm: &mut Vm, pid: u32, code: i32) -> Result<(), i32> { add(vm, Proc { pid, cx: Conn::new().cx, job: None, code: Rc::new(Cell::new(Some(code))), native: true, tty: None }); let me = vm.t().id; bell(vm, me); Ok(()) }
pub fn launch(vm: &mut Vm, pid: u32, argv: Vec<String>, env: Vec<String>, dir: String, f: [Option<Fd>; 3]) -> Result<(), i32> {
    let cx = Conn::new().cx;
    cx.0.next.set(pid << 12);
    cx.0.loose.set(true);
    *cx.0.own.borrow_mut() = Some(VecDeque::new());
    let tty = match &f[0] { Some(f) => f.borrow().tty().filter(|e| !e.master).map(|e| e.p.clone()), None => None };
    let mut io = |k: usize| f[k].as_ref().map_or(Io::Null, |x| io_of(vm, &cx, x, k > 0));
    let mut fd = Fds { i: io(0), o: io(1), e: io(2) };
    // (the same file twice has one place where writing goes on)
    if let (Some(a), Some(b)) = (&f[1], &f[2]) { if Rc::ptr_eq(a, b) { fd.e = fd.o.clone(); } }
    let code: Rc<Cell<Option<i32>>> = Default::default();
    let (c, k, t) = (cx.clone(), code.clone(), tty.clone());
    // its end of the terminal is open for as long as it runs
    let held = tty.as_ref().map(|p| crate::pty::End::new(p, false));
    let job: Job = Box::pin(async move {
        let mut sh = Sh::new(c);
        sh.environment(env);
        sh.cwd = crate::vfs::norm(&dir);
        let r = match &t { Some(t) => super::sh::terminal(&mut sh, argv, t, fd).await, None => cmds::run(&mut sh, argv, fd).await };
        drop(held);
        k.set(Some(sh.over.unwrap_or(r) & 255));
    });
    add(vm, Proc { pid, cx, job: Some(job), code, native: true, tty });
    Ok(())
}
/// The child that somebody waits for: `who` as waitpid has it. None: there is no such child; Some(None): it still runs. `keep`: somebody else asks again
pub fn ended(vm: &mut Vm, who: i32, keep: bool) -> Option<Option<(u32, i32)>> {
    let l = &mut vm.ext.adb.as_mut()?.jobs;
    let mine = |p: &Proc| p.native && (who == -1 || who == 0 || p.pid == who.unsigned_abs());
    if !l.iter().any(mine) { return None; }
    let Some(i) = l.iter().position(|p| mine(p) && p.job.is_none() && p.code.get().is_some()) else { return Some(None) };
    let r = (l[i].pid, l[i].code.get().unwrap());
    if !keep { l.remove(i); }
    Some(Some(r))
}
/// kill(2) for a program that the app has started, or for all that belong to it. None: it is none of these.
pub fn kill(vm: &mut Vm, who: i32, sig: i32) -> Option<i64> {
    let p = vm.ext.adb.as_mut()?.jobs.iter_mut().find(|p| who != -1 && p.pid == who.unsigned_abs())?;
    // to stop and go on, a change of the window, and what nobody hears
    if matches!(sig, 0 | 17..=23 | 28) || p.job.is_none() { return Some(0); }
    p.code.set(Some(-sig));
    let (j, native) = (p.job.take(), p.native);
    drop(j);
    wake_io(vm);
    if native { let me = vm.t().id; bell(vm, me); }
    Some(0)
}
/// SIGCHLD, if the app listens for it. `me`: the thread that has ended somebody, or 0
fn bell(vm: &mut Vm, me: u32) {
    const CHLD: u32 = 17;
    if vm.cur.is_null() || !vm.proc().sigs.get(&CHLD).is_some_and(|h| h[0] > 1) { return; }
    let to = crate::a64::signal::any(vm, vm.main_tid, CHLD);
    crate::a64::signal::send(vm, me, to, CHLD);
}

/// java.lang.UNIXProcess.forkAndExec(program, arguments, count, environment, count, directory, descriptors, redirectErrorStream)
fn start(vm: &mut Vm, a: A) -> NRes {
    let text = |vm: &Vm, r: u32| -> Vec<String> { if r == 0 { return vec![]; } let b = vm.heap.bytes(r); let b = b.strip_suffix(&[0]).unwrap_or(b); if b.is_empty() { vec![] } else { b.split(|c| *c == 0).map(|x| String::from_utf8_lossy(x).into_owned()).collect() } };
    let prog = text(vm, a.r(1)).concat();
    let mut argv = vec![prog.clone()];
    // arguments may be empty, so the count says how many there are
    let block = vm.heap.bytes(a.r(2)).to_vec();
    argv.extend(block.split(|c| *c == 0).take(a.u(3) as usize).map(|x| String::from_utf8_lossy(x).into_owned()));
    let env = if a.r(4) == 0 { None } else { Some(text(vm, a.r(4))) };
    let dir = if a.r(6) == 0 { vm.proc().cwd.clone() } else { text(vm, a.r(6)).concat() };
    let (fds, joined) = (a.r(7), a.z(8));
    let cx = Conn::new().cx;
    let me = vm.t().id;
    cx.0.shell.set(vm.ext.fw.callers.iter().any(|c| c.0 == me && c.1 == SHELL as i32));
    // only what looks at the virtual machine alone is used until the job runs
    let say = |e: i32| crate::natives::lang::err("Ljava/io/IOException;", format!("error={e}, {}", strerror(e)));
    let mut probe = Probe { vm };
    if let Err(e) = probe.with(&cx, |cx| { if !dir.is_empty() && !cmds::dir(cx, &dir) { return Err(2); } there(cx, &prog, &dir) }) { return say(e); }
    let vm = probe.vm;
    if vm.ext.adb.is_none() { vm.ext.adb = Some(Default::default()); }
    // our ends of the three pipes
    let mut end = |vm: &mut Vm, i: u32, out: bool| -> Result<Io, i32> {
        let at = 8 + i * 4;
        let fd = vm.heap.r32(fds, at) as i32;
        // a file that Java has opened for this stays Java's. The number must not come back: it would be taken for our end of a pipe, and closed a second time
        // when the program is over, whatever has that number by then
        vm.heap.w32(fds, at, u32::MAX);
        if fd >= 0 { let f = vm.ext.files.get(fd)?; return Ok(io_of(vm, &cx, &f, out)); }
        let q: Queue = Default::default();
        let k = if out { FKind::Chan(Some(q.clone()), None) } else { FKind::Chan(None, Some(q.clone())) };
        let n = vm.ext.files.add(OpenFile { kind: k, pos: 0, flags: if out { 0 } else { 1 }, path: String::new() });
        vm.heap.w32(fds, at, n as u32);
        Ok(Io::Queue(Rc::new(End(q))))
    };
    let io = (|| { let i = end(vm, 0, false)?; let o = end(vm, 1, true)?; let e = if joined { o.clone() } else { end(vm, 2, true)? }; Ok(Fds { i, o, e }) })();
    let fd: Fds = match io { Ok(f) => f, Err(e) => return say(e) };
    let pid = number(vm);
    cx.0.next.set(pid << 12);
    *cx.0.own.borrow_mut() = Some(VecDeque::new());
    let code: Rc<Cell<Option<i32>>> = Default::default();
    let (c, k) = (cx.clone(), code.clone());
    let who = if cx.0.shell.get() { "shell" } else { "u0_a85" };
    // what the app has set for itself its programs have, too
    let mut own: Vec<String> = [("USER", who), ("LOGNAME", who), ("PATH", "/system/bin:/system/xbin")].map(|(n, v)| format!("{n}={v}")).into();
    if !cx.0.shell.get() { own.extend(crate::a64::proc::environ(vm)); }
    let job: Job = Box::pin(async move {
        let mut sh = Sh::new(c);
        match env { Some(v) => sh.environment(v), None => sh.inherit(own) }
        sh.cwd = if dir.is_empty() { "/".into() } else { crate::vfs::norm(&dir) };
        let r = cmds::run(&mut sh, argv, fd).await;
        k.set(Some(sh.over.unwrap_or(r) & 255));
    });
    if vm.trace & crate::vm::T_NATIVE != 0 { vm.log(3, "exec", &format!("{pid}: {prog}")); }
    vm.ext.adb.as_mut().unwrap().jobs.push(Proc { pid, cx, job: Some(job), code, native: false, tty: None });
    Ok(pid as u64)
}
/// A program for ARM64, with a process of its own: what it reads and writes is handed on until it is over. Its exit code
pub async fn program(cx: &Cx, path: String, cwd: String, args: Vec<String>, env: Vec<String>, fd: Fds) -> i32 {
    let f = &mut cx.vm().ext.files;
    let dirs: Vec<String> = env.iter().filter_map(|e| e.strip_prefix("LD_LIBRARY_PATH=")).flat_map(|v| v.split(':')).chain(path.rsplit_once('/').map(|x| x.0)).filter(|d| !d.is_empty()).map(|d| d.to_string()).collect();
    let (names, libs) = (f.fs.names(), f.archives());
    cx.system(|vm| vm.ext.files.unpack_for(&path, &dirs));
    let who = if cx.app() { String::new() } else { cx.vm().ext.files.watch.user.borrow().clone().unwrap_or("shell".into()) };
    let p = crate::vm::Program { path, cwd, who, args, env, names, libs };
    let r = match cx.vm().host.launch(&p) { Ok(r) => r, Err(e) => { fd.e.write(cx, format!("/system/bin/sh: {}: {}\n", p.path, strerror(e)).as_bytes()).await; return 126; } };
    let r = RefCell::new(r);
    let input = async { loop { let b = fd.i.read(cx, 16 << 10).await; let mut b = &b[..]; if b.is_empty() { break; } while !b.is_empty() { match cx.until(|| match r.borrow_mut().put(b) { Some(0) => None, x => Some(x) }).await { Some(n) => b = &b[n..], None => return } } } r.borrow_mut().shut(); };
    let gone = Cell::new(false);
    let copy = async |k: usize, to: &Io| while let Some(b) = cx.until(|| match r.borrow_mut().get(k) { Some(b) if b.is_empty() => None, x => Some(x) }).await { if !to.write(cx, &b).await { if k == 0 { gone.set(true); } r.borrow_mut().leave(k); break; } };
    let (mut input, mut o, mut e) = (Some(Box::pin(input)), Some(Box::pin(copy(0, &fd.o))), Some(Box::pin(copy(1, &fd.e))));
    std::future::poll_fn(|w| {
        if input.as_mut().is_some_and(|f| f.as_mut().poll(w).is_ready()) { input = None; }
        if o.as_mut().is_some_and(|f| f.as_mut().poll(w).is_ready()) { o = None; }
        if e.as_mut().is_some_and(|f| f.as_mut().poll(w).is_ready()) { e = None; }
        // (what it has said last may still be on its way when it is over.) If nobody reads what it writes that ends it, as SIGPIPE would
        if o.is_none() && e.is_none() || gone.get() { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    }).await;
    cx.vm().ext.files.fs.links();
    for _ in 0..if gone.get() { 1 } else { 1000 } { if let Some(c) = r.borrow_mut().code() { if c > 127 { cx.vm().log(5, "exec", &format!("{} ended with {c}", p.path)); } return c; } cx.sleep(2_000_000).await; }
    128 + 13
}
/// All that apps have started ends here: another one is about to take the place of this one.
pub fn end(vm: &mut Vm) { let j = vm.ext.adb.as_mut().map(|s| std::mem::take(&mut s.jobs)); drop(j); }
/// `Cx` reaches everything through the machine, which a native method does not have; for questions about files a machine around the same virtual machine will do.
struct Probe<'a> { vm: &'a mut Vm }
impl Probe<'_> { fn with<T>(&mut self, cx: &Cx, f: impl FnOnce(&Cx) -> T) -> T { cx.0.vm.set(self.vm); let r = f(cx); cx.0.vm.set(std::ptr::null_mut()); r } }

/// Let the jobs go on. Returns when to come back, in ns from now.
pub fn tick(m: &mut Machine) -> u64 {
    let mut jobs = match &mut m.vm.ext.adb { Some(s) if !s.jobs.is_empty() => std::mem::take(&mut s.jobs), _ => return u64::MAX };
    let mut next = u64::MAX;
    let mut w = Context::from_waker(Waker::noop());
    let mut rang = false;
    for p in jobs.iter_mut() {
        p.cx.0.m.set(m);
        if let (Some(t), Some(_)) = (&p.tty, &p.job) {
            // somebody has closed the window, or pressed Ctrl-C (our shell looks for that itself)
            if t.inp.shut.get() { p.code.set(Some(-HUP)); p.job = None; } else if t.hit.take() && !t.shell.get() { p.code.set(Some(-INT)); p.job = None; }
            if p.job.is_none() { rang |= p.native; wake_io(&mut m.vm); }
        }
        m.vm.ext.files.watch.shell.set(!p.cx.app());
        for _ in 0..16 {
            p.cx.0.moved.set(false);
            p.cx.0.wake.set(u64::MAX);
            let done = p.job.as_mut().map(|j| j.as_mut().poll(&mut w).is_ready());
            if done == Some(true) { p.job = None; }
            for fd in p.cx.0.shut.take() { let _ = m.vm.ext.files.close(fd); }
            if done.is_none() { break; }
            // its ends of the pipes are closed with it
            if p.job.is_none() { p.code.set(p.code.get().or(Some(-TERM))); wake_io(&mut m.vm); rang |= p.native; next = 0; break; }
            if p.tty.is_some() && p.cx.0.moved.get() { wake_io(&mut m.vm); }
            if !p.cx.0.moved.get() { let at = p.cx.0.wake.get(); if at != u64::MAX { next = next.min(at.saturating_sub(m.vm.host.now())); } break; }
            next = 0;
        }
    }
    m.vm.ext.files.watch.shell.set(false);
    if let Some(s) = &mut m.vm.ext.adb { jobs.append(&mut s.jobs); s.jobs = jobs; }
    if rang { bell(&mut m.vm, 0); }
    next
}
pub fn register(n: &mut Nats) {
    n.class("Ljava/lang/UNIXProcess;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("forkAndExec", start);
    // the thread that waits for the end of a program is also the one that asks the services for it: the
    // thread that started it may be the main thread, and is likely to wait, too
    n.n("waitForProcessExit", |vm, a| {
        let pid = a.u(1);
        let p = match vm.ext.adb.as_mut().and_then(|s| s.jobs.iter_mut().find(|p| p.pid == pid)) { Some(p) => p, None => return Ok(128 + TERM as u64) };
        if p.cx.0.own.borrow().as_ref().is_some_and(|q| !q.is_empty()) {
            // first the class: if it is not ready, all of this is done again
            let c = vm.boot("Ltinydroid/Adb;");
            let t = vm.t();
            vm.ensure_init(t, c)?;
            let s = vm.ext.adb.as_mut().and_then(|s| s.jobs.iter_mut().find(|p| p.pid == pid)).and_then(|p| p.cx.0.own.borrow_mut().as_mut()?.pop_front()).unwrap_or_default();
            let s = vm.str_new(&s);
            let m = vm.method(c, "run", "(Ljava/lang/String;)V");
            return Err(Trap::call(m, &[s]).then(|_, _, _| Ok(0), &[], 0).catching().retry());
        }
        match p.code.get() {
            Some(c) => { vm.ext.adb.as_mut().unwrap().jobs.retain(|p| p.pid != pid); Ok(if c < 0 { 128 - c } else { c } as u64) }
            None => { let t = vm.t(); t.wake_at = u64::MAX; Err(Trap::Block(Wait::Io(-1, false))) }
        }
    });
    n.n("destroyProcess", |vm, a| {
        let pid = a.u(0);
        let j = vm.ext.adb.as_mut().and_then(|s| s.jobs.iter_mut().find(|p| p.pid == pid)).and_then(|p| { p.code.set(p.code.get().or(Some(-TERM))); p.job.take() });
        drop(j);
        wake_io(vm);
        Ok(0)
    });
}
