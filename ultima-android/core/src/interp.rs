// Some texts follow Android (Apache-2.0), see NOTICE
//! Interpreter. Executes DEX code in place, straight from the mapped file.
//!
//! An instruction either completes or traps; a trapped instruction is simply
//! executed again after whatever it needed (class loading, <clinit>, a lock)
//! has happened. There is no recursion on the host stack, so any thread can
//! be suspended between two instructions, collected, or saved.
use crate::answers::{FIELD, METHOD, STATIC, TYPE};
use crate::class::*;
use crate::dex::*;
use crate::heap::*;
use crate::vm::*;

pub const FF_NEEDLOCK: u32 = 64;
pub const FF_STRINIT: u32 = 128;

pub enum Stop { Yield, Switch, Trap(Trap) }

/// Main loop for one thread until it blocks, dies or uses up its slice.
pub fn run(vm: &mut Vm, t: &mut Thread, budget: i32) {
    let mut budget = budget;
    loop {
        if t.dead || t.wait != Wait::None || vm.exit_code.is_some() { return; }
        let fl = *t.w(t.fp + F_FLAGS);
        if fl & FF_NEEDLOCK != 0 {
            let o = *t.w(t.fp + F_LOCK);
            if vm.lock(t.id, o) { *t.w(t.fp + F_FLAGS) = fl & !FF_NEEDLOCK | FF_LOCKED; }
            else { t.wait = Wait::Monitor(o); return; }
        }
        match fl & FK_MASK {
            FK_BASE => { t.dead = true; return; }
            FK_DEX => {
                let b0 = budget;
                #[cfg(target_arch = "x86_64")]
                let s = crate::dj::go(vm, t, &mut budget);
                #[cfg(not(target_arch = "x86_64"))]
                let s = unsafe { exec(vm, t, &mut budget) };
                let n = (b0 - budget).max(0) as u64;
                t.insns += n;
                vm.insns += n;
                match s {
                    Stop::Yield => return,
                    Stop::Switch => {}
                    Stop::Trap(x) => on_trap(vm, t, x),
                }
            }
            FK_NATIVE => {
                let m = *t.w(t.fp + F_METHOD);
                let r = call_native(vm, m, A(unsafe { t.stack.add((t.fp + HDR) as usize) }));
                match r {
                    Ok(v) => { t.nstate = 0; let rr = vm.mth(m).flags & MF_REF_RET != 0; pop_deliver(vm, t, v, rr) }
                    Err(Trap::Throw(e)) => { t.nstate = 0; pop(vm, t); unwind(vm, t, e) }
                    Err(x) => { if !matches!(x, Trap::Block(_) | Trap::Yield) { t.nstate = 0; } on_trap(vm, t, x) }
                }
            }
            _ => unreachable!("continuation frame on top"),
        }
        if vm.heap.gc_request || budget <= 0 || vm.next != 0 || vm.late() { return; }
    }
}

pub fn call_native(vm: &mut Vm, m: MethodId, a: A) -> NRes {
    let x = vm.mth(m);
    vm.cm = m;
    if x.flags & (MF_NATIVE | MF_OVERRIDE) != 0 && x.nat != 0 {
        let f = unsafe { *vm.nats.fns.get_unchecked(x.nat as usize - 1) };
        if cfg!(feature = "trace") && vm.trace & T_SLOW != 0 {
            let t = vm.host.now();
            let r = match crate::a64::trap::catch(|| f(vm, a)) { Some(r) => r, None => Err(fallen(vm, m)) };
            let d = vm.host.now() - t;
            if d > 3_000_000 {
                let mut s = format!("{:.1} ms [{}] {}", d as f64 / 1e6, vm.t().id, vm.mpretty(m));
                // with the texts it was given, which may be the name of a file
                let mut i = (x.access() & ACC_STATIC == 0) as usize;
                if r.is_ok() { for &c in &vm.mshorty(m)[1..] { if c == b'L' && a.r(i) != 0 && vm.heap.class_of(a.r(i)) == vm.k.string { s.push(' '); s.extend(vm.str_get(a.r(i)).chars().take(200)); } i += if c == b'J' || c == b'D' { 2 } else { 1 }; } }
                vm.log(4, "slow", &s);
            }
            return r;
        }
        return match crate::a64::trap::method(f, vm, a) { Some(r) => r, None => Err(fallen(vm, m)) };
    }
    crate::natives::missing(vm, m, a)
}
/// A native method has touched memory that is not there: an app has given it a handle that is null, or of something that is gone. On a phone the app
/// ends with that; here it gets an error, and who does not catch that ends, too. The device goes on. What the method had in its hands is lost.
#[cold]
fn fallen(vm: &mut Vm, m: MethodId) -> Trap {
    let why = crate::a64::trap::said();
    let s = if why.is_empty() { format!("{} fell at 0x{:x}", vm.mpretty(m), crate::a64::trap::address()) } else { format!("{}: {why}", vm.mpretty(m)) };
    vm.log(6, "native", &s);
    Trap::New("Ljava/lang/InternalError;", s)
}

/// Pop the top frame, releasing its monitor.
pub fn pop(vm: &mut Vm, t: &mut Thread) -> u32 {
    let fl = *t.w(t.fp + F_FLAGS);
    if fl & FF_LOCKED != 0 { let o = *t.w(t.fp + F_LOCK); vm.unlock(t.id, o); }
    t.sp = t.fp;
    t.fp -= *t.w(t.fp + F_PREV);
    fl
}
pub(crate) fn pop_deliver(vm: &mut Vm, t: &mut Thread, v: u64, is_ref: bool) {
    let lk = *t.w(t.fp + F_LOCK);
    let fl = pop(vm, t);
    if fl & FF_CLINIT != 0 { finish_init(vm, lk, Status::Initialized); }
    deliver(vm, t, fl, v, is_ref);
}
fn finish_init(vm: &mut Vm, c: ClassId, s: Status) {
    vm.cls(c).status = s;
    if s == Status::Initialized { vm.ready(c); }
    vm.initing.retain(|x| x.0 != c);
    let mut main = false;
    for t in vm.threads.iter_mut().flatten() { if t.wait == Wait::Init(c) { t.wait = Wait::None; main |= t.id == vm.main_tid; } }
    if main { vm.woke(vm.main_tid); }
}

/// Hand a result to the frame that is now on top.
pub fn deliver(vm: &mut Vm, t: &mut Thread, mut fl: u32, mut v: u64, mut is_ref: bool) {
    loop {
        if fl & FF_RETRY != 0 { return; }
        let top = *t.w(t.fp + F_FLAGS);
        match top & FK_MASK {
            FK_DEX => {
                t.ret = v;
                t.ret_ref = is_ref;
                let pc = *t.w(t.fp + F_PC);
                let m = *t.w(t.fp + F_METHOD);
                let d = vm.mdex(m);
                let i = d.code(vm.mth(m).code).insns_off as usize + pc as usize * 2;
                let op = rd16(d.data, i) & 0xff;
                if fl & FF_STRINIT != 0 { string_init_done(vm, t, m, i, v as u32); }
                *t.w(t.fp + F_PC) = pc + if op == 0xfa || op == 0xfb { 4 } else { 3 };
                return;
            }
            FK_BASE => {
                t.result = Some(Ok(v));
                t.dead = true;
                return;
            }
            FK_NATIVE => {
                is_ref = vm.mth(*t.w(t.fp + F_METHOD)).flags & MF_REF_RET != 0;
                fl = pop(vm, t);
            }
            _ => {
                let ((f, st), by) = (take_cont(t), *t.w(t.fp + F_METHOD));
                fl = pop(vm, t);
                match f(vm, &st, Ok(v)) {
                    Ok(x) => { v = x; is_ref = fl & FF_STRINIT == 0 && returns_ref(vm, t); }
                    Err(x) => { on_trap2(vm, t, still(x, by), fl); return; }
                }
            }
        }
    }
}
/// Does the instruction that is waiting on top of the stack want a reference?
fn returns_ref(vm: &mut Vm, t: &Thread) -> bool {
    match *t.w(t.fp + F_FLAGS) & FK_MASK {
        FK_DEX => {
            // look at the move-result that follows
            let m = *t.w(t.fp + F_METHOD);
            let d = vm.mdex(m);
            let i = d.code(vm.mth(m).code).insns_off as usize + *t.w(t.fp + F_PC) as usize * 2;
            let op = rd16(d.data, i) & 0xff;
            let n = if op == 0xfa || op == 0xfb { 4 } else { 3 };
            rd16(d.data, i + n * 2) & 0xff == 0x0c
        }
        FK_NATIVE => vm.mth(*t.w(t.fp + F_METHOD)).flags & MF_REF_RET != 0,
        _ => false,
    }
}
fn take_cont(t: &mut Thread) -> (ContFn, Vec<u32>) {
    let r = t.fp + HDR;
    let p = *t.w(r) as u64 | (*t.w(r + 1) as u64) << 32;
    let f: ContFn = unsafe { std::mem::transmute(p as usize) };
    let n = *t.w(r + 3);
    (f, (0..n).map(|i| *t.w(r + 4 + i)).collect())
}
/// False: the stack is full, and that is what has to be thrown.
fn push_cont(t: &mut Thread, f: ContFn, st: &[u32], refs: u32, flags: u32) -> bool {
    if !t.ensure(st.len() as u32 + HDR + 8) { return false; }
    let nfp = t.sp;
    *t.w(nfp + F_PREV) = nfp - t.fp;
    *t.w(nfp + F_METHOD) = NONE;
    *t.w(nfp + F_PC) = 0;
    *t.w(nfp + F_FLAGS) = FK_CONT | flags;
    *t.w(nfp + F_LOCK) = 0;
    let r = nfp + HDR;
    let p = f as usize as u64;
    *t.w(r) = p as u32;
    *t.w(r + 1) = (p >> 32) as u32;
    *t.w(r + 2) = refs;
    *t.w(r + 3) = st.len() as u32;
    for (i, v) in st.iter().enumerate() { *t.w(r + 4 + i as u32) = *v; }
    t.fp = nfp;
    t.sp = r + 4 + st.len() as u32;
    true
}

/// Push a frame that will execute `m`.
pub fn push_call(vm: &mut Vm, t: &mut Thread, m: MethodId, args: &[u32], _k: u32) {
    push_call2(vm, t, m, args, 0)
}
/// A call that does not come from an instruction: by reflection, from native code, by the runtime.
pub fn push_call2(vm: &mut Vm, t: &mut Thread, m: MethodId, args: &[u32], flags: u32) {
    let x = vm.mth(m);
    if x.flags & MF_HOOK != 0 && x.nat != 0 {
        let f = vm.nats.fns[x.nat as usize - 1];
        match f(vm, A(args.as_ptr())) {
            Err(e) if matches!(e, Trap::Call(_) | Trap::Throw(_) | Trap::New(..)) => { on_trap2(vm, t, e, flags); return; }
            // nobody would try again later: the Java body it is
            _ => {}
        }
    }
    push_frame(vm, t, m, args, flags)
}
fn push_frame(vm: &mut Vm, t: &mut Thread, m: MethodId, args: &[u32], flags: u32) {
    let x = vm.mth(m);
    if x.flags & MF_ABSTRACT != 0 && x.nat == 0 {
        let s = vm.mpretty(m);
        on_trap(vm, t, Trap::New("Ljava/lang/AbstractMethodError;", s));
        return;
    }
    let native = x.flags & (MF_NATIVE | MF_OVERRIDE) != 0 || x.flags & MF_ABSTRACT != 0;
    let nr = if native { args.len() as u32 } else { vm.regs(m) };
    if !t.ensure(HDR + nr) { overflow(vm, t); return; }
    let nfp = t.sp;
    *t.w(nfp + F_PREV) = nfp - t.fp;
    *t.w(nfp + F_METHOD) = m;
    *t.w(nfp + F_PC) = 0;
    *t.w(nfp + F_LOCK) = 0;
    let mut fl = flags | if native { FK_NATIVE } else { FK_DEX };
    if x.flags & MF_SYNC != 0 {
        fl |= FF_NEEDLOCK;
        *t.w(nfp + F_LOCK) = if x.access() & ACC_STATIC != 0 { vm.mirror(x.class) } else { args[0] };
    }
    *t.w(nfp + F_FLAGS) = fl;
    let r = nfp + HDR + nr - args.len() as u32;
    for (i, v) in args.iter().enumerate() { *t.w(r + i as u32) = *v; }
    t.fp = nfp;
    t.sp = nfp + HDR + nr;
}
pub(crate) fn overflow(vm: &mut Vm, t: &mut Thread) {
    // no room to run a constructor: build the error by hand
    let c = vm.boot("Ljava/lang/StackOverflowError;");
    let e = vm.heap.new_obj(c);
    vm.heap.wref(e, vm.k.thr_cause, e);
    let msg = vm.str_new("stack size 1MB");
    vm.heap.wref(e, vm.k.thr_msg, msg);
    crate::natives::lang::init_throwable(vm, e);
    unwind(vm, t, e);
}

/// Is the thread about to make an object or an array? None: it is not in Java code.
pub fn makes(vm: &mut Vm, t: &Thread) -> Option<bool> {
    let fl = *t.w(t.fp + F_FLAGS);
    if fl & FK_MASK != FK_DEX || fl & FF_NEEDLOCK != 0 { return None; }
    let m = *t.w(t.fp + F_METHOD);
    let d = vm.mdex(m);
    let op = rd16(d.data, d.code(vm.mth(m).code).insns_off as usize + *t.w(t.fp + F_PC) as usize * 2) & 0xff;
    Some(matches!(op, 0x22..=0x25))
}
/// What a native goes on with calls for the same native.
fn still(mut x: Trap, by: MethodId) -> Trap { if let Trap::Call(c) = &mut x { if c.by == NONE { c.by = by; } } x }
pub fn on_trap(vm: &mut Vm, t: &mut Thread, x: Trap) { on_trap2(vm, t, x, 0) }
/// `inherit`: flags of a continuation frame that has just been replaced.
fn on_trap2(vm: &mut Vm, t: &mut Thread, x: Trap, inherit: u32) {
    match x {
        Trap::Throw(e) => unwind(vm, t, e),
        Trap::New(c, msg) => {
            let c = match vm.load_class(c.as_bytes(), 0) { Ok(c) => c, Err(_) => panic!("exception class {c} missing: {msg}") };
            throw_new(vm, t, c, &msg);
        }
        Trap::Call(c) => {
            let keep = inherit & (FF_RETRY | FF_STRINIT);
            let fl = keep | if c.retry { FF_RETRY } else { 0 };
            if let Some(f) = c.cont {
                if !push_cont(t, f, &c.st, c.refs, fl | if c.catch { FF_CATCH } else { 0 }) { return overflow(vm, t); }
                *t.w(t.fp + F_METHOD) = c.by;
                push_call2(vm, t, c.m, &c.args, 0);
            } else { push_call2(vm, t, c.m, &c.args, fl); }
        }
        Trap::Init(c, m) => push_clinit(vm, t, c, m),
        Trap::Block(w) => t.wait = w,
        Trap::Yield => { t.wait = Wait::Sleep; t.wake_at = 0; }
        Trap::Exit(c) => vm.exit_code = Some(c),
    }
}
fn push_clinit(vm: &mut Vm, t: &mut Thread, c: ClassId, m: MethodId) {
    push_call2(vm, t, m, &[], FF_CLINIT | FF_RETRY);
    *t.w(t.fp + F_LOCK) = c;
}
fn rethrow(_vm: &mut Vm, st: &[u32], _r: Result<u64, Ref>) -> NRes { Err(Trap::Throw(st[0])) }

pub fn throw_new(vm: &mut Vm, t: &mut Thread, c: ClassId, msg: &str) {
    let e = vm.heap.new_obj(c);
    let s = if msg.is_empty() { 0 } else { vm.str_new(msg) };
    if !push_cont(t, rethrow, &[e], 1, 0) { return overflow(vm, t); }
    let one = Vm::sig_of("<init>", "(Ljava/lang/String;)V");
    let zero = Vm::sig_of("<init>", "()V");
    match vm.find_method_sig(c, one) {
        Some(m) => push_call2(vm, t, m, &[e, s], 0),
        None => {
            vm.heap.wref(e, vm.k.thr_msg, s);
            match vm.find_method_sig(c, zero) {
                Some(m) => push_call2(vm, t, m, &[e], 0),
                None => { pop(vm, t); crate::natives::lang::init_throwable(vm, e); unwind(vm, t, e); return; }
            }
        }
    }
    if let Err(Trap::Init(c, m)) = vm.ensure_init(t, c) { push_clinit(vm, t, c, m); }
}

/// Find the handler for `e`, popping frames.
pub fn unwind(vm: &mut Vm, t: &mut Thread, mut e: Ref) {
    if vm.trace & T_EXC != 0 {
        let s = vm.describe(e);
        let n = t.name.clone();
        vm.log(4, "throw", &format!("[{}] {}", n, s));
    }
    let ec = vm.heap.class_of(e);
    loop {
        let fl = *t.w(t.fp + F_FLAGS);
        // whoever wanted a class here does not want it any more: the next time all loaders are asked again (loader.rs)
        if !vm.refused.is_empty() && fl & FK_MASK != FK_CONT { vm.refused.retain(|x| x.0 != t.id || x.3 < t.fp); }
        match fl & FK_MASK {
            FK_BASE => {
                if !t.host {
                    let s = vm.describe(e);
                    vm.log(6, "AndroidRuntime", &format!("uncaught in \"{}\": {s}", t.name));
                    if !t.dying && t.peer != 0 {
                        // the handlers of the app get to see it, on this thread
                        t.dying = true;
                        let c = vm.boot("Ljava/lang/Thread;");
                        let m = vm.method(c, "dispatchUncaughtException", "(Ljava/lang/Throwable;)V");
                        let p = t.peer;
                        push_call(vm, t, m, &[p, e], FK_BASE);
                        return;
                    }
                    vm.ext.fw.cmds.push(format!("crash {}", s.lines().next().unwrap_or("")));
                    vm.exit_code = Some(255);
                }
                t.result = Some(Err(e));
                t.dead = true;
                return;
            }
            FK_DEX => {
                let m = *t.w(t.fp + F_METHOD);
                let pc = *t.w(t.fp + F_PC);
                let d = vm.mdex(m);
                let code = vm.mth(m).code;
                if fl & FF_NEEDLOCK == 0 {
                    let h = d.find_handler(code, pc, |ty| {
                        let desc = d.type_desc(ty);
                        let h = hash_bytes(desc);
                        match vm.find_loaded(desc, h, d.loader).or_else(|| vm.find_loaded(desc, h, 0)) {
                            Some(hc) => vm.instance_of(ec, hc),
                            // a class nobody loaded cannot be the type of a live object,
                            // unless it is only known under its defining loader
                            None => is_named(vm, ec, desc),
                        }
                    });
                    if let Some(h) = h {
                        *t.w(t.fp + F_PC) = h;
                        t.exc = e;
                        return;
                    }
                }
                let lk = *t.w(t.fp + F_LOCK);
                pop(vm, t);
                if fl & FF_CLINIT != 0 {
                    finish_init(vm, lk, Status::Error);
                    let er = vm.boot("Ljava/lang/Error;");
                    if !vm.instance_of(ec, er) {
                        let c = vm.boot("Ljava/lang/ExceptionInInitializerError;");
                        let w = vm.heap.new_obj(c);
                        if !push_cont(t, rethrow, &[w], 1, 0) { vm.cls(c).status = Status::Initialized; vm.initing.retain(|x| x.0 != c); return overflow(vm, t); }
                        let m = vm.method(c, "<init>", "(Ljava/lang/Throwable;)V");
                        push_call2(vm, t, m, &[w, e], 0);
                        vm.cls(c).status = Status::Initialized;
                        vm.initing.retain(|x| x.0 != c);
                        return;
                    }
                }
            }
            FK_NATIVE => { pop(vm, t); }
            _ => {
                let catch = fl & FF_CATCH != 0;
                let ((f, st), by) = (take_cont(t), *t.w(t.fp + F_METHOD));
                pop(vm, t);
                if catch {
                    match f(vm, &st, Err(e)) {
                        Ok(v) => { let r = returns_ref(vm, t); deliver(vm, t, fl, v, r); return; }
                        Err(Trap::Throw(x)) => e = x,
                        Err(x) => { on_trap2(vm, t, still(x, by), fl); return; }
                    }
                }
            }
        }
    }
}
fn is_named(vm: &Vm, mut c: ClassId, desc: &[u8]) -> bool {
    while c != NONE { let k = vm.cls(c); if k.desc() == desc { return true; } c = k.sup; }
    false
}

impl Vm {
    /// Class c is initialised now.
    #[inline(always)]
    fn ready(&mut self, _c: ClassId) { #[cfg(target_arch = "x86_64")] crate::dj::kept::ready(self, _c); }
    /// Ok once `c` may be used by thread `t`.
    #[inline]
    pub fn ensure_init(&mut self, t: &Thread, c: ClassId) -> Result<(), Trap> {
        if self.cls(c).status == Status::Initialized { return Ok(()); }
        self.init_slow(t, c)
    }
    #[inline(never)]
    fn init_slow(&mut self, t: &Thread, c: ClassId) -> Result<(), Trap> {
        let k = self.cls(c);
        match k.status {
            Status::Initialized => return Ok(()),
            Status::Initializing => return if self.initing.iter().rev().any(|x| *x == (c, t.id)) { Ok(()) } else { Err(Trap::Block(Wait::Init(c))) },
            Status::Error => return Err(Trap::New("Ljava/lang/NoClassDefFoundError;", format!("Could not initialize class {}", k.name()))),
            _ => {}
        }
        if k.sup != NONE && !k.is_interface() { self.ensure_init(t, k.sup)?; }
        k.status = Status::Initializing;
        self.initing.retain(|x| x.0 != c);
        self.initing.push((c, t.id));
        self.place_statics(c);
        if k.dex() != NONE {
            let d = self.dex(k.dex());
            let cd = d.class_def(k.def());
            if cd.static_values_off != 0 {
                let mut o = cd.static_values_off as usize;
                let n = uleb(d.data, &mut o);
                for i in 0..n {
                    let v = enc_value(d.data, &mut o);
                    let v = match v {
                        Val::Byte(x) => x as i32 as u32 as u64,
                        Val::Short(x) => x as i32 as u32 as u64,
                        Val::Char(x) => x as u64,
                        Val::Int(x) => x as u32 as u64,
                        Val::Long(x) => x as u64,
                        Val::Float(x) => x.to_bits() as u64,
                        Val::Double(x) => x.to_bits(),
                        Val::Bool(x) => x as u64,
                        Val::Str(s) => self.resolve_string(d, s) as u64,
                        Val::Type(t) => match self.resolve_type(d, t) { Ok(c) => self.mirror(c) as u64, Err(e) => { k.status = Status::Loaded; return Err(e); } },
                        _ => 0,
                    };
                    let x = self.laid(c, |l| l.f[i as usize]);
                    self.static_set(x, v);
                }
            }
        }
        if let Some(m) = self.find_method_sig(c, self.clinit_sig()) { return Err(Trap::Init(c, m)); }
        k.status = Status::Initialized;
        self.initing.pop();
        self.ready(c);
        Ok(())
    }
    #[inline]
    fn clinit_sig(&self) -> u32 { static S: std::sync::OnceLock<u32> = std::sync::OnceLock::new(); *S.get_or_init(|| Vm::sig_of("<clinit>", "()V")) }

    pub fn npe(&mut self, what: String) -> Trap { Trap::New("Ljava/lang/NullPointerException;", what) }
}

fn string_init_done(vm: &mut Vm, t: &mut Thread, _m: MethodId, at: usize, v: u32) {
    // `new String(...)` became a factory call: patch every alias of the
    // placeholder object
    let m = *t.w(t.fp + F_METHOD);
    let d = vm.mdex(m);
    let r = if rd16(d.data, at) & 0xff == 0x70 { rd16(d.data, at + 4) & 0xf } else { rd16(d.data, at + 4) };
    let old = *t.reg(r as u32);
    // hardly ever does another register have it, and only then it matters what is in there: to find that out means to read the whole method
    if (0..vm.regs(m)).all(|i| i == r as u32 || *t.reg(i) != old) { *t.reg(r as u32) = v; return; }
    let map = crate::regmap::get(vm, m, *t.w(t.fp + F_PC));
    for i in 0..vm.regs(m) {
        if map[i as usize / 32] >> (i % 32) & 1 != 0 && *t.reg(i) == old { *t.reg(i) = v; }
    }
}

#[cold]
#[inline(never)]
fn aioobe(vm: &Vm, a: Ref, i: u32) -> Trap {
    Trap::New("Ljava/lang/ArrayIndexOutOfBoundsException;", format!("length={}; index={}", vm.heap.len(a), i as i32))
}
#[cold]
#[inline(never)]
fn null_array(vm: &mut Vm, rd: bool) -> Trap { vm.npe(if rd { "Attempt to read from null array".into() } else { "Attempt to write to null array".into() }) }
#[cold]
#[inline(never)]
fn null_field(vm: &mut Vm, d: &'static Dex, idx: u32, rd: bool) -> Trap {
    let (c, t, n) = d.field_id(idx);
    let s = format!("Attempt to {} field '{} {}.{}' on a null object reference", if rd { "read from" } else { "write to" }, pretty(d.type_desc(t)), pretty(d.type_desc(c)), String::from_utf8_lossy(d.str(n)));
    vm.npe(s)
}
#[cold]
#[inline(never)]
fn null_call(vm: &mut Vm, m: MethodId) -> Trap { let s = format!("Attempt to invoke method '{}' on a null object reference", vm.mpretty(m)); vm.npe(s) }
#[cold]
#[inline(never)]
fn cast_err(vm: &mut Vm, o: Ref, c: ClassId) -> Trap {
    let s = format!("{} cannot be cast to {}", vm.cls(vm.heap.class_of(o)).name(), vm.cls(c).name());
    Trap::New("Ljava/lang/ClassCastException;", s)
}
#[cold]
fn div0() -> Trap { Trap::New("Ljava/lang/ArithmeticException;", "divide by zero".into()) }

/// Recognise trivial accessors so that calling them needs no frame.
#[cold]
#[inline(never)]
pub(crate) fn analyse(vm: &mut Vm, m: MethodId) {
    let x = vm.mth(m);
    x.flags |= MF_CHECKED;
    if x.code == 0 || x.nat != 0 { return; }
    let d = vm.mdex(m);
    // most of the time that is known already. Where files are not mapped (mem.rs) the code has to be fetched all the same: nobody asks for it later
    if let Some(empty) = d.facts.as_ref().and_then(|f| f.code(x.didx as u32)) { if empty { x.flags |= MF_NOP; } else if cfg!(any(feature = "lazy", target_arch = "wasm32")) { d.need_code(x.code); } return; }
    d.need_code(x.code);
    let ci = d.code(x.code);
    let c = |i: usize| rd16(d.data, ci.insns_off as usize + i * 2);
    let op = c(0) & 0xff;
    if ci.insns_size == 1 && op == 0x0e { x.flags |= MF_NOP; return; }
    if x.access() & ACC_STATIC != 0 { return; }
    let this = ci.regs - ci.ins;
    if ci.insns_size == 3 && (0x52..=0x58).contains(&op) && c(0) >> 12 == this && ci.ins == 1 {
        let r = c(2);
        if (0x0f..=0x11).contains(&(r & 0xff)) && r >> 8 == (c(0) >> 8 & 0xf) {
            if let Some(f) = vm.resolve_field(d, c(1) as u32).ok().filter(|f| !f.is_static()) {
                x.nat = f.off() | (f.ty() as u32) << 24;
                x.flags |= MF_GETTER;
            }
        }
    } else if ci.insns_size == 3 && (0x59..=0x5f).contains(&op) && c(0) >> 12 == this && c(0) >> 8 & 0xf == this + 1 && c(2) == 0x0e {
        if let Some(f) = vm.resolve_field(d, c(1) as u32).ok().filter(|f| !f.is_static()) {
            x.nat = f.off() | (f.ty() as u32) << 24;
            x.flags |= MF_SETTER;
        }
    }
}

/// Print the registers before every instruction of the methods whose name
/// contains $TINYDROID_TRACE (or, with $TINYDROID_STACK, the calls and the stacks behind them).
#[cfg(feature = "trace")]
#[cold]
#[inline(never)]
unsafe fn step(vm: &mut Vm, m: MethodId, pc: u32, regs: *const u32, t: &mut Thread) {
    static W: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let w = W.get_or_init(|| std::env::var("TINYDROID_TRACE").unwrap_or_default());
    if w.is_empty() { return; }
    static mut HIT: Vec<u8> = Vec::new();
    #[allow(static_mut_refs)]
    let h = &mut HIT;
    if h.len() <= m as usize { h.resize(m as usize + 4096, 0); }
    if h[m as usize] == 0 { let n = vm.mpretty(m); h[m as usize] = if w.split(',').any(|w| n.contains(w)) { 2 } else { 1 }; }
    if h[m as usize] == 1 || pc != 0 && std::env::var_os("TINYDROID_STACK").is_some() { return; }
    let n = vm.mpretty(m);
    let mut s = format!("{} {n} @{pc:04x}", t.id);
    let map = crate::regmap::get(vm, m, pc);
    for i in 0..vm.regs(m) as usize {
        let v = *regs.add(i);
        s.push_str(&format!(" v{i}={v:x}"));
        if v != 0 && map[i / 32] >> (i % 32) & 1 != 0 { let c = vm.heap.class_of(v); if c == vm.k.string { let x = vm.str_get(v); s.push_str(&format!("{:?}", x.chars().take(60).collect::<String>())); } else { s.push_str(&format!("<{}>", vm.cls(c).name())); } }
    }
    // $TINYDROID_STACK=<class>,...: who calls it with an object of such a class
    if pc == 0 { if let Ok(k) = std::env::var("TINYDROID_STACK") { if k == "*" || k.split(',').any(|k| s.contains(&format!("<{k}>"))) { s.push('\n'); s.push_str(&vm.stack()); } else { return; } } }
    vm.log(3, "step", &s);
}

pub(crate) unsafe fn exec(vm: &mut Vm, t: &mut Thread, budget: &mut i32) -> Stop {
    let mut b = *budget;
    let mut regs: *mut u32;
    let mut base: *const u16;
    let mut pc: *const u16;
    let mut dex: &'static Dex;
    let mut me: MethodId;
    macro_rules! load { () => {{
        me = *t.w(t.fp + F_METHOD);
        let x = vm.mth(me);
        dex = vm.dex(x.dex as u32);
        regs = t.stack.add((t.fp + HDR) as usize);
        base = dex.data.as_ptr().add(x.code as usize + 16) as *const u16;
        pc = base.add(*t.w(t.fp + F_PC) as usize);
    }} }
    macro_rules! save { () => { *t.w(t.fp + F_PC) = pc.offset_from(base) as u32 } }
    macro_rules! stop { ($s:expr) => {{ save!(); *budget = b; return $s; }} }
    macro_rules! trap { ($e:expr) => {{ let e = $e; stop!(Stop::Trap(e)) }} }
    macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => trap!(e) } } }
    macro_rules! r { ($i:expr) => { *regs.add($i as usize) } }
    macro_rules! ri { ($i:expr) => { *regs.add($i as usize) as i32 } }
    macro_rules! rf { ($i:expr) => { f32::from_bits(*regs.add($i as usize)) } }
    macro_rules! rl { ($i:expr) => { (regs.add($i as usize) as *const i64).read_unaligned() } }
    macro_rules! rd { ($i:expr) => { (regs.add($i as usize) as *const f64).read_unaligned() } }
    macro_rules! wl { ($i:expr, $v:expr) => { (regs.add($i as usize) as *mut i64).write_unaligned($v) } }
    macro_rules! wd { ($i:expr, $v:expr) => { (regs.add($i as usize) as *mut f64).write_unaligned($v) } }
    macro_rules! u { ($n:expr) => { *pc.add($n) } }
    macro_rules! jump { ($d:expr) => {{
        let d = $d as isize;
        pc = pc.offset(d);
        if d <= 0 { b -= 4; if b <= 0 { stop!(Stop::Yield) } }
    }} }
    // the method on top, which is all in its frame, has code
    macro_rules! code { () => {{
        #[cfg(target_arch = "x86_64")]
        match crate::dj::over(vm, t, &mut b) { None => load!(), Some(s) => { *budget = b; return s } }
        #[cfg(not(target_arch = "x86_64"))]
        { *budget = b; return Stop::Switch }
    }} }
    load!();
    loop {
        let i = *pc;
        let op = i as u8;
        #[cfg(feature = "trace")]
        if vm.trace & T_CALL != 0 { step(vm, me, pc.offset_from(base) as u32, regs, t); }
        macro_rules! aa { () => { (i >> 8) } }
        macro_rules! a4 { () => { (i >> 8 & 0xf) } }
        macro_rules! b4 { () => { (i >> 12) } }
        macro_rules! bb { () => { (u!(1) & 0xff) } }
        macro_rules! cc { () => { (u!(1) >> 8) } }
        macro_rules! bin3 { ($rd:ident, $f:expr) => {{ let (x, y) = ($rd!(bb!()), $rd!(cc!())); let v = $f(x, y); r!(aa!()) = v as u32; pc = pc.add(2); }} }
        macro_rules! bin3l { ($f:expr) => {{ let (x, y) = (rl!(bb!()), rl!(cc!())); let v = $f(x, y); wl!(aa!(), v); pc = pc.add(2); }} }
        macro_rules! bin2 { ($f:expr) => {{ let (x, y) = (ri!(a4!()), ri!(b4!())); let v: i32 = $f(x, y); r!(a4!()) = v as u32; pc = pc.add(1); }} }
        macro_rules! bin2l { ($f:expr) => {{ let (x, y) = (rl!(a4!()), rl!(b4!())); let v: i64 = $f(x, y); wl!(a4!(), v); pc = pc.add(1); }} }
        macro_rules! lit16 { ($f:expr) => {{ let x = ri!(b4!()); let y = u!(1) as i16 as i32; let v: i32 = $f(x, y); r!(a4!()) = v as u32; pc = pc.add(2); }} }
        macro_rules! lit8 { ($f:expr) => {{ let x = ri!(bb!()); let y = (u!(1) as i16 >> 8) as i32; let v: i32 = $f(x, y); r!(aa!()) = v as u32; pc = pc.add(2); }} }
        macro_rules! iff { ($c:expr) => {{ if $c { jump!(u!(1) as i16) } else { pc = pc.add(2) } }} }
        macro_rules! arr { ($rd:expr) => {{
            let a = r!(bb!());
            let ix = r!(cc!());
            if a == 0 { trap!(null_array(vm, $rd)) }
            if ix >= vm.heap.len(a) { trap!(aioobe(vm, a, ix)) }
            (a, ix)
        }} }
        macro_rules! inst { ($rd:expr) => {{
            let o = r!(b4!());
            let off = vm.known(dex, FIELD, u!(1) as u32);
            let off = if off != 0 { off } else { tri!(vm.offset_of(dex, u!(1) as u32)) };
            if o == 0 { trap!(null_field(vm, dex, u!(1) as u32, $rd)) }
            (o, off)
        }} }
        macro_rules! stat { () => {{
            let at = vm.known(dex, STATIC, u!(1) as u32);
            let at = if at != 0 { at } else { tri!(vm.place_of(t, dex, u!(1) as u32)) };
            (at, vm.slots.at(at))
        }} }
        // $kind: 0 virtual, 1 super, 2 direct, 3 static, 4 interface
        macro_rules! invoke { ($kind:expr, $range:expr) => {{
            let c = vm.known(dex, METHOD, u!(1) as u32);
            let mut m = if c != 0 { c - 1 } else { tri!(vm.resolve_method(dex, u!(1) as u32)) };
            let n = if $range { aa!() } else { b4!() } as usize;
            let w = u!(2);
            if $kind != 3 {
                let o = if $range { r!(w) } else { r!(w & 0xf) };
                if o == 0 { trap!(null_call(vm, m)) }
                if $kind == 0 || $kind == 4 { m = vm.select(vm.heap.class_of(o), m); }
                else if $kind == 1 {
                    let x = vm.mth(m);
                    if vm.cls(x.class).is_interface() { if x.access() & ACC_ABSTRACT != 0 { m = vm.select(vm.cls(vm.mth(me).class).sup, m); } }
                    else {
                        let s = vm.cls(vm.mth(me).class).sup;
                        if x.bits & M_VIRTUAL != 0 { m = vm.select(s, m); }
                    }
                }
            }
            let mut x = vm.mth(m);
            if $kind == 3 && vm.cls(x.class).status != Status::Initialized { tri!(vm.ensure_init(t, x.class)) }
            if x.flags & MF_CHECKED == 0 { analyse(vm, m); }
            let mut strinit = 0;
            loop {
                let f = x.flags;
                if f & (MF_GETTER | MF_SETTER | MF_NOP | MF_NATIVE | MF_OVERRIDE | MF_ABSTRACT | MF_SYNC | MF_HOOK) == 0 {
                    // plain bytecode
                    let to = vm.dex(x.dex as u32);
                    let nr = (to.data.as_ptr().add(x.code as usize) as *const u16).read_unaligned() as u32;
                    if t.sp + nr + HDR + 32 > t.cap {
                        save!();
                        if !t.ensure(nr + HDR) { overflow(vm, t); *budget = b; return Stop::Switch; }
                        regs = t.stack.add((t.fp + HDR) as usize);
                    }
                    let nfp = t.sp;
                    let h = t.stack.add(nfp as usize);
                    *h.add(F_PREV as usize) = nfp - t.fp;
                    *h.add(F_METHOD as usize) = m;
                    *h.add(F_PC as usize) = 0;
                    *h.add(F_FLAGS as usize) = FK_DEX | strinit;
                    *h.add(F_LOCK as usize) = 0;
                    let dst = h.add((HDR + nr) as usize - x.ins() as usize);
                    let skip = (strinit != 0) as usize;
                    if $range { for k in skip..n { *dst.add(k - skip) = r!(w as usize + k); } }
                    else {
                        let mut ww = w as u32 | (a4!() as u32) << 16;
                        if skip != 0 { ww >>= 4; }
                        for k in 0..n - skip { *dst.add(k) = r!(ww & 0xf); ww >>= 4; }
                    }
                    save!();
                    t.fp = nfp;
                    t.sp = nfp + HDR + nr;
                    me = m;
                    dex = to;
                    regs = h.add(HDR as usize);
                    base = dex.data.as_ptr().add(x.code as usize + 16) as *const u16;
                    pc = base;
                    b -= 8;
                    if b <= 0 { stop!(Stop::Yield) }
                    if f & MF_CODE != 0 { code!() }
                    break;
                }
                if f & MF_GETTER != 0 {
                    let o = if $range { r!(w) } else { r!(w & 0xf) };
                    t.ret = vm.load(o, x.nat & 0xff_ffff, (x.nat >> 24) as u8);
                    t.ret_ref = f & MF_REF_RET != 0;
                    b -= 2;
                    pc = pc.add(3);
                    break;
                }
                if f & MF_SETTER != 0 {
                    let (o, v) = if $range { (r!(w), if n == 3 { rl!(w + 1) as u64 } else { r!(w + 1) as u64 }) }
                        else { let lo = r!(w >> 4 & 0xf) as u64; (r!(w & 0xf), if n == 3 { lo | (r!(w >> 8 & 0xf) as u64) << 32 } else { lo }) };
                    vm.store(o, x.nat & 0xff_ffff, (x.nat >> 24) as u8, v);
                    b -= 2;
                    pc = pc.add(3);
                    break;
                }
                if f & MF_NOP != 0 && strinit == 0 { b -= 1; pc = pc.add(3); break; }
                // String constructors are factory calls
                if x.class == vm.k.string && f & MF_CTOR != 0 && strinit == 0 && f & MF_STATIC == 0 {
                    m = crate::natives::lang::string_factory(vm, m);
                    x = vm.mth(m);
                    if x.flags & MF_CHECKED == 0 { analyse(vm, m); }
                    if vm.cls(x.class).status != Status::Initialized { tri!(vm.ensure_init(t, x.class)) }
                    strinit = FF_STRINIT;
                    continue;
                }
                // slow kinds: gather the arguments
                if t.sp + 300 > t.cap { save!(); if !t.ensure(300) { overflow(vm, t); *budget = b; return Stop::Switch; } regs = t.stack.add((t.fp + HDR) as usize); }
                let sc = t.stack.add(t.sp as usize + 8);
                let skip = (strinit != 0) as usize;
                if $range { for k in skip..n { *sc.add(k - skip) = r!(w as usize + k); } }
                else {
                    let mut ww = w as u32 | (a4!() as u32) << 16;
                    if skip != 0 { ww >>= 4; }
                    for k in 0..n - skip { *sc.add(k) = r!(ww & 0xf); ww >>= 4; }
                }
                save!();
                if f & MF_HOOK != 0 {
                    let fun = vm.nats.fns[x.nat as usize - 1];
                    if let Err(e) = fun(vm, A(sc)) { *budget = b; return Stop::Trap(e); }
                    let args: Vec<u32> = (0..n - skip).map(|k| *sc.add(k)).collect();
                    push_frame(vm, t, m, &args, strinit);
                    *budget = b;
                    return Stop::Switch;
                }
                if f & (MF_SYNC | MF_ABSTRACT) != 0 {
                    let args: Vec<u32> = (0..n - skip).map(|k| *sc.add(k)).collect();
                    push_frame(vm, t, m, &args, strinit);
                    *budget = b;
                    return Stop::Switch;
                }
                b -= 4;
                match call_native(vm, m, A(sc)) {
                    Ok(v) => {
                        t.nstate = 0;
                        if strinit != 0 { *budget = b; deliver(vm, t, FF_STRINIT, v, true); load!(); if vm.mth(me).flags & MF_CODE != 0 { return Stop::Switch; } }
                        else {
                            t.ret = v;
                            t.ret_ref = f & MF_REF_RET != 0;
                            pc = pc.add(3);
                        }
                        if vm.heap.gc_request || b <= 0 || vm.next != 0 || vm.late() { stop!(Stop::Yield) }
                    }
                    Err(mut e) => {
                        if !matches!(e, Trap::Block(_) | Trap::Yield) { t.nstate = 0; }
                        if let Trap::Call(c) = &mut e { c.by = m; }
                        if strinit != 0 { on_trap2(vm, t, e, FF_STRINIT); *budget = b; return Stop::Switch; }
                        *budget = b;
                        return Stop::Trap(e);
                    }
                }
                break;
            }
        }} }
        macro_rules! ret { ($v:expr, $isref:expr) => {{
            let v: u64 = $v;
            let fl = *t.w(t.fp + F_FLAGS);
            let prev = t.fp - *t.w(t.fp + F_PREV);
            if fl == FK_DEX && *t.w(prev + F_FLAGS) & FK_MASK == FK_DEX {
                t.ret = v;
                t.ret_ref = $isref;
                t.sp = t.fp;
                t.fp = prev;
                load!();
                pc = pc.add(3);
                if vm.mth(me).flags & MF_CODE != 0 { save!(); code!() }
            } else {
                save!();
                *budget = b;
                pop_deliver(vm, t, v, $isref);
                return Stop::Switch;
            }
        }} }
        match op {
            0x00 => pc = pc.add(1),
            0x01 | 0x07 => { r!(a4!()) = r!(b4!()); pc = pc.add(1) }
            0x02 | 0x08 => { r!(aa!()) = r!(u!(1)); pc = pc.add(2) }
            0x03 | 0x09 => { r!(u!(1)) = r!(u!(2)); pc = pc.add(3) }
            0x04 => { let v = rl!(b4!()); wl!(a4!(), v); pc = pc.add(1) }
            0x05 => { let v = rl!(u!(1)); wl!(aa!(), v); pc = pc.add(2) }
            0x06 => { let v = rl!(u!(2)); wl!(u!(1), v); pc = pc.add(3) }
            0x0a | 0x0c => { r!(aa!()) = t.ret as u32; t.ret_ref = false; pc = pc.add(1) }
            0x0b => { wl!(aa!(), t.ret as i64); pc = pc.add(1) }
            0x0d => { r!(aa!()) = t.exc; t.exc = 0; pc = pc.add(1) }
            0x0e => ret!(0, false),
            0x0f => ret!(r!(aa!()) as u64, false),
            0x10 => ret!(rl!(aa!()) as u64, false),
            0x11 => ret!(r!(aa!()) as u64, true),
            0x12 => { r!(a4!()) = (i as i16 >> 12) as i32 as u32; pc = pc.add(1) }
            0x13 => { r!(aa!()) = u!(1) as i16 as i32 as u32; pc = pc.add(2) }
            0x14 => { r!(aa!()) = u!(1) as u32 | (u!(2) as u32) << 16; pc = pc.add(3) }
            0x15 => { r!(aa!()) = (u!(1) as u32) << 16; pc = pc.add(2) }
            0x16 => { wl!(aa!(), u!(1) as i16 as i64); pc = pc.add(2) }
            0x17 => { wl!(aa!(), (u!(1) as u32 | (u!(2) as u32) << 16) as i32 as i64); pc = pc.add(3) }
            0x18 => { let v = (pc.add(1) as *const i64).read_unaligned(); wl!(aa!(), v); pc = pc.add(5) }
            0x19 => { wl!(aa!(), ((u!(1) as u64) << 48) as i64); pc = pc.add(2) }
            0x1a => {
                let s = dex.r_strings.get(u!(1) as u32);
                r!(aa!()) = if s != 0 { s } else { vm.resolve_string(dex, u!(1) as u32) };
                pc = pc.add(2)
            }
            0x1b => { let ix = u!(1) as u32 | (u!(2) as u32) << 16; r!(aa!()) = vm.resolve_string(dex, ix); pc = pc.add(3) }
            0x1c => { let c = tri!(vm.resolve_type(dex, u!(1) as u32)); r!(aa!()) = vm.mirror(c); pc = pc.add(2) }
            0x1d => {
                let o = r!(aa!());
                if o == 0 { trap!(vm.npe("monitor-enter on null".into())) }
                if !vm.lock(t.id, o) { trap!(Trap::Block(Wait::Monitor(o))) }
                pc = pc.add(1)
            }
            0x1e => {
                let o = r!(aa!());
                if o == 0 { trap!(vm.npe("monitor-exit on null".into())) }
                if !vm.unlock(t.id, o) { trap!(Trap::New("Ljava/lang/IllegalMonitorStateException;", "not owner".into())) }
                pc = pc.add(1);
                if vm.next != 0 { stop!(Stop::Yield) }
            }
            0x1f => {
                let o = r!(aa!());
                if o != 0 {
                    let c = tri!(vm.resolve_type(dex, u!(1) as u32));
                    let oc = vm.heap.class_of(o);
                    if oc != c && !vm.instance_of(oc, c) { trap!(cast_err(vm, o, c)) }
                }
                pc = pc.add(2)
            }
            0x20 => {
                let o = r!(b4!());
                let v = if o == 0 { false } else {
                    let c = tri!(vm.resolve_type(dex, u!(1) as u32));
                    let oc = vm.heap.class_of(o);
                    oc == c || vm.instance_of(oc, c)
                };
                r!(a4!()) = v as u32;
                pc = pc.add(2)
            }
            0x21 => {
                let o = r!(b4!());
                if o == 0 { trap!(vm.npe("Attempt to get length of null array".into())) }
                r!(a4!()) = vm.heap.len(o);
                pc = pc.add(1)
            }
            0x22 => {
                if vm.heap.gc_request { stop!(Stop::Yield) }
                let c = vm.known(dex, TYPE, u!(1) as u32);
                let c = if c != 0 { c - 1 } else { tri!(vm.resolve_type(dex, u!(1) as u32)) };
                let k = vm.cls(c);
                if k.status != Status::Initialized { tri!(vm.ensure_init(t, c)) }
                if k.access() & (ACC_ABSTRACT | ACC_INTERFACE) != 0 { trap!(Trap::New("Ljava/lang/InstantiationError;", k.name())) }
                let o = vm.heap.new_obj(c);
                if k.flags & (CF_FINALIZABLE | CF_FINREF) == CF_FINALIZABLE { crate::natives::lang::add_finalizer(vm, o); }
                r!(aa!()) = o;
                pc = pc.add(2)
            }
            0x23 => {
                if vm.heap.gc_request { stop!(Stop::Yield) }
                let c = tri!(vm.resolve_type(dex, u!(1) as u32));
                let n = ri!(b4!());
                match vm.new_array(c, n as u32) { Ok(a) => r!(a4!()) = a, Err(Trap::Yield) => stop!(Stop::Yield), Err(e) => trap!(e) }
                pc = pc.add(2)
            }
            0x24 | 0x25 => {
                if vm.heap.gc_request { stop!(Stop::Yield) }
                let c = tri!(vm.resolve_type(dex, u!(1) as u32));
                let range = op == 0x25;
                let n = if range { aa!() } else { b4!() } as u32;
                let a = vm.heap.new_arr(c, n);
                let mut w = u!(2) as u32 | (a4!() as u32) << 16;
                for k in 0..n {
                    let v = if range { r!(u!(2) as u32 + k) } else { let v = r!(w & 0xf); w >>= 4; v };
                    vm.heap.w32(a, 8 + k * 4, v);
                }
                vm.heap.dirty(a);
                t.ret = a as u64;
                t.ret_ref = true;
                pc = pc.add(3)
            }
            0x26 => {
                let a = r!(aa!());
                if a == 0 { trap!(null_array(vm, false)) }
                let p = pc.offset((u!(1) as u32 | (u!(2) as u32) << 16) as i32 as isize);
                let w = *p.add(1) as usize;
                let n = *p.add(2) as usize | (*p.add(3) as usize) << 16;
                // the width of the table is that of the elements, or this is no dex that a compiler has made
                if n > vm.heap.len(a) as usize || n * w > vm.heap.bytes(a).len() { trap!(aioobe(vm, a, n as u32)) }
                std::ptr::copy_nonoverlapping(p.add(4) as *const u8, vm.heap.ptr(a).add(8), n * w);
                pc = pc.add(3)
            }
            0x27 => {
                let e = r!(aa!());
                if e == 0 { trap!(vm.npe("throw with null exception".into())) }
                trap!(Trap::Throw(e))
            }
            0x28 => jump!(i as i16 >> 8),
            0x29 => jump!(u!(1) as i16),
            0x2a => jump!((u!(1) as u32 | (u!(2) as u32) << 16) as i32),
            0x2b => {
                let p = pc.offset((u!(1) as u32 | (u!(2) as u32) << 16) as i32 as isize);
                let n = *p.add(1) as u32;
                let first = *p.add(2) as u32 | (*p.add(3) as u32) << 16;
                let k = r!(aa!()).wrapping_sub(first);
                if k < n { let d = (p.add(4 + k as usize * 2) as *const i32).read_unaligned(); jump!(d) } else { pc = pc.add(3) }
            }
            0x2c => {
                let p = pc.offset((u!(1) as u32 | (u!(2) as u32) << 16) as i32 as isize);
                let n = *p.add(1) as usize;
                let v = ri!(aa!());
                let keys = p.add(2) as *const i32;
                let (mut lo, mut hi) = (0usize, n);
                let mut d = 3i32;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let k = keys.add(mid).read_unaligned();
                    if k == v { d = keys.add(n + mid).read_unaligned(); break; }
                    if k < v { lo = mid + 1 } else { hi = mid }
                }
                jump!(d)
            }
            0x2d => bin3!(rf, |x: f32, y: f32| if x > y { 1i32 } else if x == y { 0 } else { -1 }),
            0x2e => bin3!(rf, |x: f32, y: f32| if x < y { -1i32 } else if x == y { 0 } else { 1 }),
            0x2f => bin3!(rd, |x: f64, y: f64| if x > y { 1i32 } else if x == y { 0 } else { -1 }),
            0x30 => bin3!(rd, |x: f64, y: f64| if x < y { -1i32 } else if x == y { 0 } else { 1 }),
            0x31 => bin3!(rl, |x: i64, y: i64| (x > y) as i32 - (x < y) as i32),
            0x32 => iff!(r!(a4!()) == r!(b4!())),
            0x33 => iff!(r!(a4!()) != r!(b4!())),
            0x34 => iff!(ri!(a4!()) < ri!(b4!())),
            0x35 => iff!(ri!(a4!()) >= ri!(b4!())),
            0x36 => iff!(ri!(a4!()) > ri!(b4!())),
            0x37 => iff!(ri!(a4!()) <= ri!(b4!())),
            0x38 => iff!(r!(aa!()) == 0),
            0x39 => iff!(r!(aa!()) != 0),
            0x3a => iff!(ri!(aa!()) < 0),
            0x3b => iff!(ri!(aa!()) >= 0),
            0x3c => iff!(ri!(aa!()) > 0),
            0x3d => iff!(ri!(aa!()) <= 0),
            0x44 => { let (a, x) = arr!(true); r!(aa!()) = vm.heap.r32(a, 8 + x * 4); pc = pc.add(2) }
            0x45 => { let (a, x) = arr!(true); wl!(aa!(), vm.heap.r64(a, 8 + x * 8) as i64); pc = pc.add(2) }
            0x46 => { let (a, x) = arr!(true); r!(aa!()) = vm.heap.r32(a, 8 + x * 4); pc = pc.add(2) }
            0x47 => { let (a, x) = arr!(true); r!(aa!()) = vm.heap.r8(a, 8 + x) as u32; pc = pc.add(2) }
            0x48 => { let (a, x) = arr!(true); r!(aa!()) = vm.heap.r8(a, 8 + x) as i8 as i32 as u32; pc = pc.add(2) }
            0x49 => { let (a, x) = arr!(true); r!(aa!()) = vm.heap.r16(a, 8 + x * 2) as u32; pc = pc.add(2) }
            0x4a => { let (a, x) = arr!(true); r!(aa!()) = vm.heap.r16(a, 8 + x * 2) as i16 as i32 as u32; pc = pc.add(2) }
            0x4b => { let (a, x) = arr!(false); vm.heap.w32(a, 8 + x * 4, r!(aa!())); pc = pc.add(2) }
            0x4c => { let (a, x) = arr!(false); vm.heap.w64(a, 8 + x * 8, rl!(aa!()) as u64); pc = pc.add(2) }
            0x4d => {
                let (a, x) = arr!(false);
                let v = r!(aa!());
                if v != 0 {
                    let e = vm.cls(vm.heap.class_of(a)).elem();
                    let vc = vm.heap.class_of(v);
                    if e != vc && e != vm.k.object && !vm.instance_of(vc, e) {
                        let s = format!("{} cannot be stored in an array of type {}", vm.cls(vc).name(), vm.cls(vm.heap.class_of(a)).name());
                        trap!(Trap::New("Ljava/lang/ArrayStoreException;", s))
                    }
                }
                vm.heap.aset(a, x, v);
                pc = pc.add(2)
            }
            0x4e | 0x4f => { let (a, x) = arr!(false); vm.heap.w8(a, 8 + x, r!(aa!()) as u8); pc = pc.add(2) }
            0x50 | 0x51 => { let (a, x) = arr!(false); vm.heap.w16(a, 8 + x * 2, r!(aa!()) as u16); pc = pc.add(2) }
            0x52 | 0x54 => { let (o, f) = inst!(true); r!(a4!()) = vm.heap.r32(o, f); pc = pc.add(2) }
            0x53 => { let (o, f) = inst!(true); wl!(a4!(), vm.heap.r64(o, f) as i64); pc = pc.add(2) }
            0x55 => { let (o, f) = inst!(true); r!(a4!()) = vm.heap.r8(o, f) as u32; pc = pc.add(2) }
            0x56 => { let (o, f) = inst!(true); r!(a4!()) = vm.heap.r8(o, f) as i8 as i32 as u32; pc = pc.add(2) }
            0x57 => { let (o, f) = inst!(true); r!(a4!()) = vm.heap.r16(o, f) as u32; pc = pc.add(2) }
            0x58 => { let (o, f) = inst!(true); r!(a4!()) = vm.heap.r16(o, f) as i16 as i32 as u32; pc = pc.add(2) }
            0x59 => { let (o, f) = inst!(false); vm.heap.w32(o, f, r!(a4!())); pc = pc.add(2) }
            0x5a => { let (o, f) = inst!(false); vm.heap.w64(o, f, rl!(a4!()) as u64); pc = pc.add(2) }
            0x5b => { let (o, f) = inst!(false); vm.heap.wref(o, f, r!(a4!())); pc = pc.add(2) }
            0x5c | 0x5d => { let (o, f) = inst!(false); vm.heap.w8(o, f, r!(a4!()) as u8); pc = pc.add(2) }
            0x5e | 0x5f => { let (o, f) = inst!(false); vm.heap.w16(o, f, r!(a4!()) as u16); pc = pc.add(2) }
            0x60 | 0x62..=0x66 => { let (_, p) = stat!(); r!(aa!()) = *p; pc = pc.add(2) }
            0x61 => { let (_, p) = stat!(); wl!(aa!(), (p as *const i64).read_unaligned()); pc = pc.add(2) }
            0x67 => { let (_, p) = stat!(); *p = r!(aa!()); pc = pc.add(2) }
            0x68 => { let (_, p) = stat!(); (p as *mut i64).write_unaligned(rl!(aa!())); pc = pc.add(2) }
            0x69 => { let (at, p) = stat!(); *p = r!(aa!()); vm.slots.wrote(at); pc = pc.add(2) }
            0x6a => { let (_, p) = stat!(); *p = r!(aa!()) & 0xff; pc = pc.add(2) }
            0x6b => { let (_, p) = stat!(); *p = r!(aa!()) as i8 as i32 as u32; pc = pc.add(2) }
            0x6c => { let (_, p) = stat!(); *p = r!(aa!()) & 0xffff; pc = pc.add(2) }
            0x6d => { let (_, p) = stat!(); *p = r!(aa!()) as i16 as i32 as u32; pc = pc.add(2) }
            0x6e => invoke!(0, false),
            0x6f => invoke!(1, false),
            0x70 => invoke!(2, false),
            0x71 => invoke!(3, false),
            0x72 => invoke!(4, false),
            0x74 => invoke!(0, true),
            0x75 => invoke!(1, true),
            0x76 => invoke!(2, true),
            0x77 => invoke!(3, true),
            0x78 => invoke!(4, true),
            0x7b => { r!(a4!()) = ri!(b4!()).wrapping_neg() as u32; pc = pc.add(1) }
            0x7c => { r!(a4!()) = !r!(b4!()); pc = pc.add(1) }
            0x7d => { let v = rl!(b4!()).wrapping_neg(); wl!(a4!(), v); pc = pc.add(1) }
            0x7e => { let v = !rl!(b4!()); wl!(a4!(), v); pc = pc.add(1) }
            0x7f => { r!(a4!()) = r!(b4!()) ^ 0x8000_0000; pc = pc.add(1) }
            0x80 => { let v = rl!(b4!()) ^ i64::MIN; wl!(a4!(), v); pc = pc.add(1) }
            0x81 => { let v = ri!(b4!()) as i64; wl!(a4!(), v); pc = pc.add(1) }
            0x82 => { r!(a4!()) = (ri!(b4!()) as f32).to_bits(); pc = pc.add(1) }
            0x83 => { let v = ri!(b4!()) as f64; wd!(a4!(), v); pc = pc.add(1) }
            0x84 => { r!(a4!()) = rl!(b4!()) as u32; pc = pc.add(1) }
            0x85 => { r!(a4!()) = (rl!(b4!()) as f32).to_bits(); pc = pc.add(1) }
            0x86 => { let v = rl!(b4!()) as f64; wd!(a4!(), v); pc = pc.add(1) }
            0x87 => { r!(a4!()) = rf!(b4!()) as i32 as u32; pc = pc.add(1) }
            0x88 => { let v = rf!(b4!()) as i64; wl!(a4!(), v); pc = pc.add(1) }
            0x89 => { let v = rf!(b4!()) as f64; wd!(a4!(), v); pc = pc.add(1) }
            0x8a => { r!(a4!()) = rd!(b4!()) as i32 as u32; pc = pc.add(1) }
            0x8b => { let v = rd!(b4!()) as i64; wl!(a4!(), v); pc = pc.add(1) }
            0x8c => { r!(a4!()) = (rd!(b4!()) as f32).to_bits(); pc = pc.add(1) }
            0x8d => { r!(a4!()) = r!(b4!()) as i8 as i32 as u32; pc = pc.add(1) }
            0x8e => { r!(a4!()) = r!(b4!()) as u16 as u32; pc = pc.add(1) }
            0x8f => { r!(a4!()) = r!(b4!()) as i16 as i32 as u32; pc = pc.add(1) }
            0x90 => bin3!(ri, |x: i32, y: i32| x.wrapping_add(y)),
            0x91 => bin3!(ri, |x: i32, y: i32| x.wrapping_sub(y)),
            0x92 => bin3!(ri, |x: i32, y: i32| x.wrapping_mul(y)),
            0x93 => { if r!(cc!()) == 0 { trap!(div0()) } bin3!(ri, |x: i32, y: i32| x.wrapping_div(y)) }
            0x94 => { if r!(cc!()) == 0 { trap!(div0()) } bin3!(ri, |x: i32, y: i32| x.wrapping_rem(y)) }
            0x95 => bin3!(ri, |x: i32, y: i32| x & y),
            0x96 => bin3!(ri, |x: i32, y: i32| x | y),
            0x97 => bin3!(ri, |x: i32, y: i32| x ^ y),
            0x98 => bin3!(ri, |x: i32, y: i32| x.wrapping_shl(y as u32)),
            0x99 => bin3!(ri, |x: i32, y: i32| x.wrapping_shr(y as u32)),
            0x9a => bin3!(ri, |x: i32, y: i32| (x as u32).wrapping_shr(y as u32)),
            0x9b => bin3l!(|x: i64, y: i64| x.wrapping_add(y)),
            0x9c => bin3l!(|x: i64, y: i64| x.wrapping_sub(y)),
            0x9d => bin3l!(|x: i64, y: i64| x.wrapping_mul(y)),
            0x9e => { if rl!(cc!()) == 0 { trap!(div0()) } bin3l!(|x: i64, y: i64| x.wrapping_div(y)) }
            0x9f => { if rl!(cc!()) == 0 { trap!(div0()) } bin3l!(|x: i64, y: i64| x.wrapping_rem(y)) }
            0xa0 => bin3l!(|x: i64, y: i64| x & y),
            0xa1 => bin3l!(|x: i64, y: i64| x | y),
            0xa2 => bin3l!(|x: i64, y: i64| x ^ y),
            0xa3 => { let v = rl!(bb!()).wrapping_shl(r!(cc!())); wl!(aa!(), v); pc = pc.add(2) }
            0xa4 => { let v = rl!(bb!()).wrapping_shr(r!(cc!())); wl!(aa!(), v); pc = pc.add(2) }
            0xa5 => { let v = (rl!(bb!()) as u64).wrapping_shr(r!(cc!())) as i64; wl!(aa!(), v); pc = pc.add(2) }
            0xa6..=0xaa => {
                let (x, y) = (rf!(bb!()), rf!(cc!()));
                let v = match op { 0xa6 => x + y, 0xa7 => x - y, 0xa8 => x * y, 0xa9 => x / y, _ => x % y };
                r!(aa!()) = v.to_bits();
                pc = pc.add(2)
            }
            0xab..=0xaf => {
                let (x, y) = (rd!(bb!()), rd!(cc!()));
                let v = match op { 0xab => x + y, 0xac => x - y, 0xad => x * y, 0xae => x / y, _ => x % y };
                wd!(aa!(), v);
                pc = pc.add(2)
            }
            0xb0 => bin2!(|x: i32, y: i32| x.wrapping_add(y)),
            0xb1 => bin2!(|x: i32, y: i32| x.wrapping_sub(y)),
            0xb2 => bin2!(|x: i32, y: i32| x.wrapping_mul(y)),
            0xb3 => { if r!(b4!()) == 0 { trap!(div0()) } bin2!(|x: i32, y: i32| x.wrapping_div(y)) }
            0xb4 => { if r!(b4!()) == 0 { trap!(div0()) } bin2!(|x: i32, y: i32| x.wrapping_rem(y)) }
            0xb5 => bin2!(|x: i32, y: i32| x & y),
            0xb6 => bin2!(|x: i32, y: i32| x | y),
            0xb7 => bin2!(|x: i32, y: i32| x ^ y),
            0xb8 => bin2!(|x: i32, y: i32| x.wrapping_shl(y as u32)),
            0xb9 => bin2!(|x: i32, y: i32| x.wrapping_shr(y as u32)),
            0xba => bin2!(|x: i32, y: i32| (x as u32).wrapping_shr(y as u32) as i32),
            0xbb => bin2l!(|x: i64, y: i64| x.wrapping_add(y)),
            0xbc => bin2l!(|x: i64, y: i64| x.wrapping_sub(y)),
            0xbd => bin2l!(|x: i64, y: i64| x.wrapping_mul(y)),
            0xbe => { if rl!(b4!()) == 0 { trap!(div0()) } bin2l!(|x: i64, y: i64| x.wrapping_div(y)) }
            0xbf => { if rl!(b4!()) == 0 { trap!(div0()) } bin2l!(|x: i64, y: i64| x.wrapping_rem(y)) }
            0xc0 => bin2l!(|x: i64, y: i64| x & y),
            0xc1 => bin2l!(|x: i64, y: i64| x | y),
            0xc2 => bin2l!(|x: i64, y: i64| x ^ y),
            0xc3 => { let v = rl!(a4!()).wrapping_shl(r!(b4!())); wl!(a4!(), v); pc = pc.add(1) }
            0xc4 => { let v = rl!(a4!()).wrapping_shr(r!(b4!())); wl!(a4!(), v); pc = pc.add(1) }
            0xc5 => { let v = (rl!(a4!()) as u64).wrapping_shr(r!(b4!())) as i64; wl!(a4!(), v); pc = pc.add(1) }
            0xc6..=0xca => {
                let (x, y) = (rf!(a4!()), rf!(b4!()));
                let v = match op { 0xc6 => x + y, 0xc7 => x - y, 0xc8 => x * y, 0xc9 => x / y, _ => x % y };
                r!(a4!()) = v.to_bits();
                pc = pc.add(1)
            }
            0xcb..=0xcf => {
                let (x, y) = (rd!(a4!()), rd!(b4!()));
                let v = match op { 0xcb => x + y, 0xcc => x - y, 0xcd => x * y, 0xce => x / y, _ => x % y };
                wd!(a4!(), v);
                pc = pc.add(1)
            }
            0xd0 => lit16!(|x: i32, y: i32| x.wrapping_add(y)),
            0xd1 => lit16!(|x: i32, y: i32| y.wrapping_sub(x)),
            0xd2 => lit16!(|x: i32, y: i32| x.wrapping_mul(y)),
            0xd3 => { if u!(1) == 0 { trap!(div0()) } lit16!(|x: i32, y: i32| x.wrapping_div(y)) }
            0xd4 => { if u!(1) == 0 { trap!(div0()) } lit16!(|x: i32, y: i32| x.wrapping_rem(y)) }
            0xd5 => lit16!(|x: i32, y: i32| x & y),
            0xd6 => lit16!(|x: i32, y: i32| x | y),
            0xd7 => lit16!(|x: i32, y: i32| x ^ y),
            0xd8 => lit8!(|x: i32, y: i32| x.wrapping_add(y)),
            0xd9 => lit8!(|x: i32, y: i32| y.wrapping_sub(x)),
            0xda => lit8!(|x: i32, y: i32| x.wrapping_mul(y)),
            0xdb => { if u!(1) >> 8 == 0 { trap!(div0()) } lit8!(|x: i32, y: i32| x.wrapping_div(y)) }
            0xdc => { if u!(1) >> 8 == 0 { trap!(div0()) } lit8!(|x: i32, y: i32| x.wrapping_rem(y)) }
            0xdd => lit8!(|x: i32, y: i32| x & y),
            0xde => lit8!(|x: i32, y: i32| x | y),
            0xdf => lit8!(|x: i32, y: i32| x ^ y),
            0xe0 => lit8!(|x: i32, y: i32| x.wrapping_shl(y as u32)),
            0xe1 => lit8!(|x: i32, y: i32| x.wrapping_shr(y as u32)),
            0xe2 => lit8!(|x: i32, y: i32| (x as u32).wrapping_shr(y as u32) as i32),
            0xfa | 0xfb => { save!(); *budget = b; return match crate::natives::mh::invoke_polymorphic(vm, t, dex, pc) { Ok(()) => Stop::Switch, Err(e) => Stop::Trap(e) }; }
            0xfc | 0xfd => { save!(); *budget = b; return match crate::natives::mh::invoke_custom(vm, t, dex, pc) { Ok(()) => Stop::Switch, Err(e) => Stop::Trap(e) }; }
            _ => trap!(Trap::New("Ljava/lang/VerifyError;", format!("bad opcode {:#x} in {}", op, vm.mpretty(me)))),
        }
    }
}
