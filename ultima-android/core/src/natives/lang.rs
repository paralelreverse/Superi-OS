// Parts follow Android (Apache-2.0), see NOTICE
//! java.lang and dalvik.system.
use crate::class::*;
use crate::dex::*;
use crate::heap::*;
use crate::vm::*;

const NPE: &str = "Ljava/lang/NullPointerException;";
const IAE: &str = "Ljava/lang/IllegalArgumentException;";
const SIOOBE: &str = "Ljava/lang/StringIndexOutOfBoundsException;";
pub fn err<T>(c: &'static str, m: impl Into<String>) -> Result<T, Trap> { Err(Trap::New(c, m.into())) }

/// Give a VM-made throwable the fields its constructor would have set.
pub fn init_throwable(vm: &mut Vm, e: Ref) {
    if vm.heap.r32(e, vm.k.thr_cause) == 0 { vm.heap.wref(e, vm.k.thr_cause, e); }
    let bt = backtrace(vm, 0);
    vm.heap.wref(e, vm.k.thr_bt, bt);
    let c = vm.boot("Llibcore/util/EmptyArray;");
    if vm.cls(c).status == Status::Initialized {
        let f = vm.static_by_name(c, "STACK_TRACE_ELEMENT");
        let v = vm.static_get(f) as u32;
        vm.heap.wref(e, vm.k.thr_st, v);
    }
}
fn backtrace(vm: &mut Vm, skip_ctor_of: Ref) -> Ref {
    let t = vm.t();
    let mut fr = vm.frames(t);
    // drop fillInStackTrace and the constructors of the exception itself
    let mut i = 0;
    while i < fr.len() {
        let m = vm.mth(fr[i].0);
        let n = vm.mname(fr[i].0);
        let thr = vm.instance_of(m.class, vm.k.throwable);
        if thr && (n == b"fillInStackTrace" || n == b"nativeFillInStackTrace" || (n == b"<init>" && skip_ctor_of == 0)) { i += 1 } else { break }
    }
    fr.drain(..i);
    fr.truncate(256);
    let r = vm.heap.new_arr(vm.k.i_arr, fr.len() as u32 * 2);
    for (i, (m, pc)) in fr.iter().enumerate() {
        vm.heap.w32(r, 8 + i as u32 * 8, *m);
        vm.heap.w32(r, 12 + i as u32 * 8, *pc);
    }
    r
}
fn stack_elements(vm: &mut Vm, fr: &[(MethodId, u32)]) -> Ref {
    let c = vm.boot("Ljava/lang/StackTraceElement;");
    let (od, om, of, ol) = (vm.field_off(c, "declaringClass"), vm.field_off(c, "methodName"), vm.field_off(c, "fileName"), vm.field_off(c, "lineNumber"));
    let ac = vm.array_of(c);
    let arr = vm.heap.new_arr(ac, fr.len() as u32);
    for (i, &(m, pc)) in fr.iter().enumerate() {
        let x = vm.mth(m);
        let k = vm.cls(x.class);
        let e = vm.heap.new_obj(c);
        let n = vm.str_new(&k.name());
        let n = vm.intern(n);
        vm.heap.wref(e, od, n);
        let n = vm.str_mutf8(vm.mname(m));
        let n = vm.intern(n);
        vm.heap.wref(e, om, n);
        let mut line = -2;
        if k.dex() != NONE && x.code != 0 {
            let d = vm.dex(x.dex as u32);
            let s = d.class_def(k.def()).source_idx;
            if s != NO_INDEX { let n = vm.resolve_string(d, s); vm.heap.wref(e, of, n); }
            line = d.line_for(x.code, pc);
        }
        vm.heap.w32(e, ol, line as u32);
        vm.heap.aset(arr, i as u32, e);
    }
    arr
}
/// Java frames of the current thread, without the native method itself.
pub fn callers(vm: &Vm) -> Vec<(MethodId, u32)> {
    let t = vm.t();
    let mut f = vm.frames(t);
    if *t.w(t.fp + F_FLAGS) & FK_MASK == FK_NATIVE && !f.is_empty() { f.remove(0); }
    f
}
pub fn caller_class(vm: &Vm, n: usize) -> Option<ClassId> { callers(vm).get(n).map(|f| vm.mth(f.0).class) }

pub fn loader_id(vm: &mut Vm, obj: Ref) -> u32 {
    if obj == 0 || vm.cls(vm.heap.class_of(obj)).desc() == b"Ljava/lang/BootClassLoader;" { return 0; }
    if let Some(i) = vm.loaders.iter().position(|l| l.obj == obj) { return i as u32; }
    vm.loaders.push(Loader { obj });
    vm.loaders.len() as u32 - 1
}

/// Hand cleared references to java.lang.ref.ReferenceQueue on a new thread.
pub fn enqueue_refs(vm: &mut Vm) {
    let c = vm.boot("Ljava/lang/ref/ReferenceQueue;");
    let m = vm.method(c, "add", "(Ljava/lang/ref/Reference;)V");
    let id = vm.new_thread("refs");
    let t = vm.thread(id);
    let r = std::mem::replace(&mut vm.pending_refs, 0);
    crate::interp::push_call(vm, t, m, &[r], 0);
}
pub fn add_finalizer(vm: &mut Vm, o: Ref) {
    let c = vm.boot("Ljava/lang/ref/FinalizerReference;");
    if vm.cls(c).status != Status::Initialized { return; }
    // while a thread is in the middle of taking one out of the list, new ones wait beside it
    let l = vm.static_by_name(c, "LIST_LOCK");
    let l = vm.static_get(l) as Ref;
    if vm.locked(l) { let g = vm.global(o); vm.ext.unlisted.push(g); return; }
    list_finalizer(vm, c, o);
}
/// Those beside the list go into it before somebody looks for garbage: until then they and all they refer to would stay, also if nobody needs them any more.
pub fn list_late(vm: &mut Vm) {
    let c = vm.boot("Ljava/lang/ref/FinalizerReference;");
    let l = vm.static_by_name(c, "LIST_LOCK");
    let l = vm.static_get(l) as Ref;
    if vm.locked(l) { return; }
    while let Some(g) = vm.ext.unlisted.pop() { let x = vm.globals[g as usize]; vm.drop_global(g); list_finalizer(vm, c, x); }
}
fn list_finalizer(vm: &mut Vm, c: ClassId, o: Ref) {
    let (q, h) = (vm.static_by_name(c, "queue"), vm.static_by_name(c, "head"));
    let r = vm.heap.new_obj(c);
    vm.heap.wref(r, vm.heap.referent_off, o);
    let qv = vm.static_get(q) as u32;
    vm.heap.wref(r, vm.k.ref_queue, qv);
    let head = vm.static_get(h) as u32;
    let (on, op) = (vm.field_off(c, "next"), vm.field_off(c, "prev"));
    vm.heap.wref(r, on, head);
    if head != 0 { vm.heap.wref(head, op, r); }
    vm.static_set(h, r as u64);
}

/// StringFactory method that stands in for a String constructor.
pub fn string_factory(vm: &mut Vm, ctor: MethodId) -> MethodId {
    let d = vm.mdesc(ctor);
    let d = std::str::from_utf8(&d).unwrap();
    let c = vm.boot("Ljava/lang/StringFactory;");
    let sig = d.replace(")V", ")Ljava/lang/String;");
    let n = match &d[..d.len() - 1] {
        "()" => "newEmptyString",
        "([C)" | "([CII)" | "(II[C)" => "newStringFromChars",
        "(Ljava/lang/String;)" => "newStringFromString",
        "(Ljava/lang/StringBuffer;)" => "newStringFromStringBuffer",
        "(Ljava/lang/StringBuilder;)" => "newStringFromStringBuilder",
        "([III)" => "newStringFromCodePoints",
        _ => "newStringFromBytes",
    };
    vm.method(c, n, &sig)
}

pub fn deadline(vm: &Vm, ms: i64, ns: i32) -> u64 {
    if ms == 0 && ns == 0 { return u64::MAX; }
    vm.host.now().saturating_add((ms.max(0) as u64).saturating_mul(1_000_000)).saturating_add(ns.max(0) as u64)
}

fn sindex(vm: &mut Vm, s: Ref, c: u32, from: i32) -> i32 {
    let n = vm.str_len(s) as i32;
    let from = from.max(0);
    if from >= n { return -1; }
    if vm.str_wide(s) {
        let u = vm.str_units(s);
        if c > 0xffff {
            let (h, l) = (0xd800 + ((c - 0x10000) >> 10) as u16, 0xdc00 + ((c - 0x10000) & 0x3ff) as u16);
            return (from..n - 1).find(|&i| u[i as usize] == h && u[i as usize + 1] == l).unwrap_or(-1);
        }
        u[from as usize..].iter().position(|&x| x as u32 == c).map_or(-1, |i| i as i32 + from)
    } else {
        if c > 255 { return -1; }
        vm.str_bytes(s)[from as usize..].iter().position(|&x| x as u32 == c).map_or(-1, |i| i as i32 + from)
    }
}
fn sfind(vm: &Vm, a: Ref, b: Ref, from: i32) -> i32 {
    let (n, m) = (vm.str_len(a) as i32, vm.str_len(b) as i32);
    let from = from.max(0).min(n);
    if m == 0 { return from; }
    if m > n - from { return -1; }
    match (vm.str_wide(a), vm.str_wide(b)) {
        (false, true) => -1,
        (false, false) => {
            let (x, y) = (vm.str_bytes(a), vm.str_bytes(b));
            (from..=n - m).find(|&i| x[i as usize] == y[0] && &x[i as usize..(i + m) as usize] == y).unwrap_or(-1)
        }
        (true, _) => {
            let x = vm.str_units(a);
            (from..=n - m).find(|&i| (0..m).all(|k| x[(i + k) as usize] == vm.str_at(b, k as u32))).unwrap_or(-1)
        }
    }
}
fn region_eq(vm: &Vm, a: Ref, ao: u32, b: Ref, bo: u32, n: u32) -> bool {
    if !vm.str_wide(a) && !vm.str_wide(b) {
        return vm.str_bytes(a)[ao as usize..(ao + n) as usize] == vm.str_bytes(b)[bo as usize..(bo + n) as usize];
    }
    (0..n).all(|i| vm.str_at(a, ao + i) == vm.str_at(b, bo + i))
}
pub fn substring(vm: &mut Vm, s: Ref, off: u32, n: u32) -> Ref {
    if off == 0 && n == vm.str_len(s) { return s; }
    if vm.str_wide(s) { let v = &vm.str_units(s)[off as usize..(off + n) as usize]; vm.str_utf16(v) }
    else { let v = &vm.str_bytes(s)[off as usize..(off + n) as usize]; vm.str_latin1(v) }
}

fn arraycopy(vm: &mut Vm, a: A) -> NRes {
    let (s, sp, d, dp, n) = (a.r(0), a.i(1), a.r(2), a.i(3), a.i(4));
    if s == 0 || d == 0 { return err(NPE, if s == 0 { "src == null" } else { "dst == null" }); }
    let (sc, dc) = (vm.heap.class_of(s), vm.heap.class_of(d));
    let (ls, ld) = (vm.heap.layouts[sc as usize], vm.heap.layouts[dc as usize]);
    if !(ls.kind == K_PRIM || ls.kind == K_ARR) || ls.kind != ld.kind || (ls.kind == K_PRIM && sc != dc) {
        return err("Ljava/lang/ArrayStoreException;", format!("Incompatible types: src={}, dst={}", vm.cls(sc).name(), vm.cls(dc).name()));
    }
    let (sl, dl) = (vm.heap.len(s) as i64, vm.heap.len(d) as i64);
    if sp < 0 || dp < 0 || n < 0 || sp as i64 + n as i64 > sl || dp as i64 + n as i64 > dl {
        return err("Ljava/lang/ArrayIndexOutOfBoundsException;", format!("src.length={sl} srcPos={sp} dst.length={dl} dstPos={dp} length={n}"));
    }
    if ls.kind == K_ARR && sc != dc && n > 0 {
        let e = vm.cls(dc).elem();
        if !vm.instance_of(vm.cls(sc).elem(), e) {
            for i in 0..n as u32 {
                let v = vm.heap.aget(s, sp as u32 + i);
                if v != 0 { let vc = vm.heap.class_of(v); if !vm.instance_of(vc, e) { return err("Ljava/lang/ArrayStoreException;", format!("source[{}] of type {} cannot be stored in destination array", i, vm.cls(vc).name())); } }
                vm.heap.aset(d, dp as u32 + i, v);
            }
            return Ok(0);
        }
    }
    let sh = ls.shift;
    unsafe { std::ptr::copy(vm.heap.ptr(s).add(8 + ((sp as usize) << sh)), vm.heap.ptr(d).add(8 + ((dp as usize) << sh)), (n as usize) << sh); }
    if ls.kind == K_ARR { vm.heap.wrote(d, dp as u32, n as u32); }
    Ok(0)
}

fn for_name(vm: &mut Vm, name: Ref, init: bool, loader: Ref) -> NRes {
    if name == 0 { return err(NPE, "className"); }
    let n = vm.str_get(name);
    let ok = !n.is_empty() && !n.contains('/') && (n.starts_with('[') || !n.ends_with(';'));
    let desc = if n.starts_with('[') { n.replace('.', "/") } else { format!("L{};", n.replace('.', "/")) };
    let l = loader_id(vm, loader);
    let c = if !ok { err("Ljava/lang/ClassNotFoundException;", "") } else { vm.load_class(desc.as_bytes(), l) };
    match c {
        Ok(c) => {
            if init { let t = vm.t(); vm.ensure_init(t, c)?; }
            Ok(vm.mirror(c) as u64)
        }
        Err(Trap::New("Ljava/lang/NoClassDefFoundError;", _)) | Err(Trap::New("Ljava/lang/ClassNotFoundException;", _)) => err("Ljava/lang/ClassNotFoundException;", n),
        Err(e) => Err(crate::loader::by_name(e)),
    }
}

fn thread_of(vm: &Vm, peer: Ref) -> Option<&'static mut Thread> {
    let id = vm.heap.r64(peer, vm.k.th_peer) as u32;
    if id == 0 { return None; }
    vm.threads.get(id as usize).and_then(|t| t.as_ref()).map(|_| vm.thread(id))
}
/// Runs below Thread.run(): reports an uncaught exception and detaches.
pub fn thread_exit(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
    let peer = st[0];
    let tc = vm.k.thread;
    if st[1] == 0 {
        if let Err(e) = r {
            let s = vm.describe(e);
            let n = vm.t().name.clone();
            vm.log(6, "AndroidRuntime", &format!("uncaught in thread \"{n}\": {s}"));
            let m = vm.method(tc, "dispatchUncaughtException", "(Ljava/lang/Throwable;)V");
            return Err(Trap::call(m, &[peer, e]).then(thread_exit, &[peer, 1], 1).catching());
        }
    }
    if st[1] <= 1 {
        let g = vm.heap.r32(peer, vm.k.th_group);
        if g != 0 {
            let c = vm.heap.class_of(g);
            let m = vm.method(c, "threadTerminated", "(Ljava/lang/Thread;)V");
            return Err(Trap::call(m, &[g, peer]).then(thread_exit, &[peer, 2], 1).catching());
        }
    }
    vm.heap.w64(peer, vm.k.th_peer, 0);
    let l = vm.heap.r32(peer, vm.k.th_lock);
    if l == 0 { return Ok(0); }
    let t = vm.t();
    // Whoever has this lock may have seen that this thread lives, and not wait for it yet (Thread.join): he would never hear of it. So he comes first. The second half of
    // Object.wait is what takes a lock and lets a thread stand still until it has it.
    if st[1] <= 2 && !vm.lock(t.id, l) {
        (t.nstate, t.saved) = (1, 1);
        let m = vm.method(vm.k.object, "wait", "(JI)V");
        return Err(Trap::call(m, &[l, 0, 0, 0]).then(thread_exit, &[peer, 3], 1).catching());
    }
    vm.notify(l, true);
    vm.unlock(t.id, l);
    Ok(0)
}
pub fn start_thread(vm: &mut Vm, peer: Ref) -> u32 {
    let n = vm.heap.r32(peer, vm.k.th_name);
    let n = if n != 0 { vm.str_get(n) } else { "Thread".into() };
    let id = vm.new_thread(&n);
    if vm.trace & T_THREAD != 0 { vm.log(3, "thread", &format!("start {id} {n}")); }
    let t = vm.thread(id);
    t.peer = peer;
    t.nice = nice(vm.heap.r32(peer, vm.k.th_prio) as i32);
    vm.heap.w64(peer, vm.k.th_peer, id as u64);
    let run = vm.method(vm.k.thread, "run", "()V");
    let run = vm.select(vm.heap.class_of(peer), run);
    crate::interp::on_trap(vm, t, Trap::call(run, &[peer]).then(thread_exit, &[peer, 0], 1).catching());
    id
}

/// What Android makes of a Java priority from 1 to 10.
fn nice(p: i32) -> i32 { [19, 16, 13, 10, 0, -2, -4, -5, -6, -8][(p - 1).clamp(0, 9) as usize] }
pub fn register(n: &mut Nats) {
    // ---- Object ----
    n.class("Ljava/lang/Object;");
    n.l("identityHashCodeNative", |vm, a| Ok(vm.heap.identity_hash(a.r(0)) as u64));
    n.l("identityHashCode", |vm, a| Ok(vm.heap.identity_hash(a.r(0)) as u64));
    n.q("getClass", |vm, a| Ok(vm.mirror(vm.heap.class_of(a.r(0))) as u64));
    n.n("internalClone", |vm, a| {
        let o = a.r(0);
        let c = vm.heap.class_of(o);
        let l = vm.heap.layouts[c as usize];
        let r = if l.kind == K_PRIM || l.kind == K_ARR { vm.new_array(c, vm.heap.len(o))? } else { vm.heap.new_obj(c) };
        let n = vm.heap.base_size(o, c) as usize;
        unsafe { std::ptr::copy_nonoverlapping(vm.heap.ptr(o).add(4), vm.heap.ptr(r).add(4), n - 4); }
        vm.heap.dirty(r);
        if vm.cls(c).flags & CF_FINALIZABLE != 0 { add_finalizer(vm, r); }
        Ok(r as u64)
    });
    n.n("notify", |vm, a| { if !vm.holds(vm.t().id, a.r(0)) { return err("Ljava/lang/IllegalMonitorStateException;", "object not locked by thread before notify()"); } vm.notify(a.r(0), false); Ok(0) });
    n.n("notifyAll", |vm, a| { if !vm.holds(vm.t().id, a.r(0)) { return err("Ljava/lang/IllegalMonitorStateException;", "object not locked by thread before notifyAll()"); } vm.notify(a.r(0), true); Ok(0) });
    n.n("wait(JI)V", |vm, a| {
        let t = vm.t();
        let o = a.r(0);
        if t.nstate == 0 {
            if !vm.holds(t.id, o) { return err("Ljava/lang/IllegalMonitorStateException;", "object not locked by thread before wait()"); }
            if a.j(1) < 0 { return err(IAE, "timeout arguments out of range"); }
            if t.interrupted { t.interrupted = false; return err("Ljava/lang/InterruptedException;", ""); }
            t.saved = vm.unlock_all(o);
            // waiters keep the monitor entry alive
            if vm.heap.hdr(o) & H_FAT == 0 { vm.monitors.insert(o, Mon { owner: 0, count: 0 }); vm.heap.set_hdr(o, vm.heap.hdr(o) | H_FAT); }
            t.nstate = 1;
            t.wseq = vm.next_seq;
            vm.next_seq += 1;
            t.wake_at = deadline(vm, a.j(1), a.i(3));
            return Err(Trap::Block(Wait::Cond(o)));
        }
        t.wake_at = u64::MAX;
        if !vm.relock(t.id, o, t.saved) { return Err(Trap::Block(Wait::Monitor(o))); }
        if t.interrupted { t.interrupted = false; return err("Ljava/lang/InterruptedException;", ""); }
        Ok(0)
    });

    // ---- String: every hot method is native ----
    n.class("Ljava/lang/String;");
    n.l("length", |vm, a| Ok(vm.str_len(a.r(0)) as u64));
    n.l("isEmpty", |vm, a| Ok((vm.str_len(a.r(0)) == 0) as u64));
    n.q("charAt", |vm, a| {
        let i = a.u(1);
        if i >= vm.str_len(a.r(0)) { return err(SIOOBE, format!("length={}; index={}", vm.str_len(a.r(0)), i as i32)); }
        Ok(vm.str_at(a.r(0), i) as u64)
    });
    n.l("equals", |vm, a| { let (x, y) = (a.r(0), a.r(1)); Ok((y != 0 && vm.heap.class_of(y) == vm.k.string && vm.str_eq(x, y)) as u64) });
    n.l("hashCode", |vm, a| {
        let o = vm.heap.str_count_off + 4;
        let mut h = vm.heap.r32(a.r(0), o);
        if h == 0 { h = vm.str_hash(a.r(0)); vm.heap.w32(a.r(0), o, h); }
        Ok(h as u64)
    });
    n.q("compareTo(Ljava/lang/String;)I", |vm, a| {
        let (x, y) = (a.r(0), a.r(1));
        if y == 0 { return err(NPE, "compareTo(null)"); }
        let (n, m) = (vm.str_len(x), vm.str_len(y));
        for i in 0..n.min(m) { let d = vm.str_at(x, i) as i32 - vm.str_at(y, i) as i32; if d != 0 { return Ok(d as u32 as u64); } }
        Ok((n as i32 - m as i32) as u32 as u64)
    });
    n.q("concat", |vm, a| {
        let (x, y) = (a.r(0), a.r(1));
        if y == 0 { return err(NPE, "string to be concatenated is null"); }
        if vm.str_len(y) == 0 { return Ok(x as u64); }
        if !vm.str_wide(x) && !vm.str_wide(y) { let mut v = vm.str_bytes(x).to_vec(); v.extend_from_slice(vm.str_bytes(y)); return Ok(vm.str_latin1(&v) as u64); }
        let mut v = vm.str_to16(x);
        v.extend(vm.str_to16(y));
        Ok(vm.str_utf16(&v) as u64)
    });
    n.n("intern", |vm, a| Ok(vm.intern(a.r(0)) as u64));
    n.q("doReplace", |vm, a| {
        let s = a.r(0);
        let (f, t) = (a.u(1) as u16, a.u(2) as u16);
        let mut v = vm.str_to16(s);
        for c in v.iter_mut() { if *c == f { *c = t } }
        Ok(vm.str_utf16(&v) as u64)
    });
    n.q("fastSubstring", |vm, a| Ok(substring(vm, a.r(0), a.u(1), a.u(2)) as u64));
    n.q("getCharsNoCheck", |vm, a| {
        let (s, b, e, d, o) = (a.r(0), a.u(1), a.u(2), a.r(3), a.u(4));
        for i in b..e { vm.heap.w16(d, 8 + (o + i - b) * 2, vm.str_at(s, i)); }
        Ok(0)
    });
    n.q("toCharArray", |vm, a| {
        let s = a.r(0);
        let n = vm.str_len(s);
        let r = vm.new_array(vm.k.c_arr, n)?;
        for i in 0..n { vm.heap.w16(r, 8 + i * 2, vm.str_at(s, i)); }
        Ok(r as u64)
    });
    n.l("indexOf(I)I", |vm, a| Ok(sindex(vm, a.r(0), a.u(1), 0) as u32 as u64));
    n.l("indexOf(II)I", |vm, a| Ok(sindex(vm, a.r(0), a.u(1), a.i(2)) as u32 as u64));
    n.q("indexOf(Ljava/lang/String;)I", |vm, a| { if a.r(1) == 0 { return err(NPE, "indexOf(null)"); } Ok(sfind(vm, a.r(0), a.r(1), 0) as u32 as u64) });
    n.q("indexOf(Ljava/lang/String;I)I", |vm, a| { if a.r(1) == 0 { return err(NPE, "indexOf(null)"); } Ok(sfind(vm, a.r(0), a.r(1), a.i(2)) as u32 as u64) });
    n.q("contains", |vm, a| {
        if a.r(1) == 0 { return err(NPE, "contains(null)"); }
        if vm.heap.class_of(a.r(1)) == vm.k.string { return Ok((sfind(vm, a.r(0), a.r(1), 0) >= 0) as u64); }
        let c = vm.heap.class_of(a.r(1));
        let m = vm.method(vm.k.object, "toString", "()Ljava/lang/String;");
        let m = vm.select(c, m);
        Err(Trap::call(m, &[a.r(1)]).then(|vm, st, r| Ok((sfind(vm, st[0], r.unwrap() as u32, 0) >= 0) as u64), &[a.r(0)], 1))
    });
    n.q("startsWith(Ljava/lang/String;I)Z", |vm, a| {
        let (s, p, o) = (a.r(0), a.r(1), a.i(2));
        if p == 0 { return err(NPE, "prefix == null"); }
        let (n, m) = (vm.str_len(s) as i32, vm.str_len(p) as i32);
        Ok((o >= 0 && o <= n - m && region_eq(vm, s, o as u32, p, 0, m as u32)) as u64)
    });
    n.q("startsWith(Ljava/lang/String;)Z", |vm, a| {
        if a.r(1) == 0 { return err(NPE, "prefix == null"); }
        let (n, m) = (vm.str_len(a.r(0)), vm.str_len(a.r(1)));
        Ok((m <= n && region_eq(vm, a.r(0), 0, a.r(1), 0, m)) as u64)
    });
    n.q("endsWith", |vm, a| {
        if a.r(1) == 0 { return err(NPE, "suffix == null"); }
        let (n, m) = (vm.str_len(a.r(0)), vm.str_len(a.r(1)));
        Ok((m <= n && region_eq(vm, a.r(0), n - m, a.r(1), 0, m)) as u64)
    });
    n.class("Ljava/lang/StringFactory;");
    n.q("newStringFromBytes([BIII)Ljava/lang/String;", |vm, a| {
        let (b, hi, o, c) = (a.r(0), a.u(1), a.i(2), a.i(3));
        if b == 0 { return err(NPE, "data == null"); }
        let d = vm.heap.bytes(b);
        if o < 0 || c < 0 || o as usize + c as usize > d.len() { return err(SIOOBE, format!("length={}; regionStart={o}; regionLength={c}", d.len())); }
        let d = &d[o as usize..(o + c) as usize];
        if hi & 0xff == 0 { return Ok(vm.str_latin1(d) as u64); }
        let v: Vec<u16> = d.iter().map(|&x| x as u16 | (hi as u16) << 8).collect();
        Ok(vm.str_utf16(&v) as u64)
    });
    n.q("newStringFromChars(II[C)Ljava/lang/String;", |vm, a| {
        let (o, c, d) = (a.u(0), a.u(1), a.r(2));
        let p = unsafe { std::slice::from_raw_parts(vm.heap.ptr(d).add(8 + o as usize * 2) as *const u16, c as usize) };
        Ok(vm.str_utf16(p) as u64)
    });
    n.q("newStringFromString", |vm, a| {
        let s = a.r(0);
        if s == 0 { return err(NPE, "toCopy == null"); }
        Ok(if vm.str_wide(s) { let v = vm.str_units(s); vm.str_utf16(v) } else { let v = vm.str_bytes(s); vm.str_latin1(v) } as u64)
    });
    n.q("newStringFromBytes([BIILjava/nio/charset/Charset;)Ljava/lang/String;", |vm, a| {
        let (b, o, c, cs) = (a.r(0), a.i(1), a.i(2), a.r(3));
        if b == 0 { return err(NPE, "data == null"); }
        let d = vm.heap.bytes(b);
        if o < 0 || c < 0 || o as usize + c as usize > d.len() { return err(SIOOBE, format!("length={}; regionStart={o}; regionLength={c}", d.len())); }
        let d = d[o as usize..(o + c) as usize].to_vec();
        if cs == 0 { return err(NPE, "charset == null"); }
        let n = vm.get_field(cs, "name") as u32;
        match vm.str_get(n).as_str() {
            "UTF-8" => { let u: Vec<u16> = String::from_utf8_lossy(&d).encode_utf16().collect(); Ok(vm.str_utf16(&u) as u64) }
            "ISO-8859-1" => Ok(vm.str_latin1(&d) as u64),
            "US-ASCII" => { let u: Vec<u16> = d.iter().map(|&c| if c < 128 { c as u16 } else { 0xfffd }).collect(); Ok(vm.str_utf16(&u) as u64) }
            "UTF-16BE" => { let u: Vec<u16> = d.chunks_exact(2).map(|c| (c[0] as u16) << 8 | c[1] as u16).collect(); Ok(vm.str_utf16(&u) as u64) }
            "UTF-16LE" => { let u: Vec<u16> = d.chunks_exact(2).map(|c| (c[1] as u16) << 8 | c[0] as u16).collect(); Ok(vm.str_utf16(&u) as u64) }
            _ => {
                // let the charset's own decoder do it
                let bb = vm.boot("Ljava/nio/ByteBuffer;");
                let w = vm.method(bb, "wrap", "([BII)Ljava/nio/ByteBuffer;");
                Err(Trap::call(w, &[b, o as u32, c as u32]).then(|vm, st, r| {
                    let cc = vm.heap.class_of(st[0]);
                    let m = vm.method(cc, "decode", "(Ljava/nio/ByteBuffer;)Ljava/nio/CharBuffer;");
                    let m = vm.select(cc, m);
                    Err(Trap::call(m, &[st[0], r.unwrap() as u32]).then(|vm, _, r| {
                        let o = r.unwrap() as u32;
                        let m = vm.method(vm.k.object, "toString", "()Ljava/lang/String;");
                        let m = vm.select(vm.heap.class_of(o), m);
                        Err(Trap::call(m, &[o]))
                    }, &[], 0))
                }, &[cs], 1))
            }
        }
    });

    // ---- string builders: append is the hottest path in any UI ----
    n.class("Ljava/lang/AbstractStringBuilder;");
    n.q("append(Ljava/lang/String;)Ljava/lang/AbstractStringBuilder;", |vm, a| sb_append(vm, a.r(0), a.r(1)));

    // ---- System / Runtime ----
    n.class("Ljava/lang/System;");
    n.q("arraycopy(Ljava/lang/Object;ILjava/lang/Object;II)V", arraycopy);
    for s in ["arraycopy([ZI[ZII)V", "arraycopy([BI[BII)V", "arraycopy([CI[CII)V", "arraycopy([SI[SII)V", "arraycopy([II[III)V", "arraycopy([JI[JII)V", "arraycopy([FI[FII)V", "arraycopy([DI[DII)V"] { n.n(s, arraycopy); }
    n.l("currentTimeMillis", |vm, _| Ok(vm.host.wall_ms() as u64));
    n.l("nanoTime", |vm, _| Ok(vm.host.now()));
    n.n("log", |vm, a| { let s = vm.str_get(a.r(1)); vm.log(5, "System", &s); Ok(0) });
    n.n("mapLibraryName", |vm, a| { let s = format!("lib{}.so", vm.str_get(a.r(0))); Ok(vm.str_new(&s) as u64) });
    n.n("specialProperties", |vm, _| { let l = vm.props.iter().find(|p| p.0 == "persist.sys.locale").map_or("en-US".to_string(), |p| p.1.clone()); Ok(vm.arr_strs(&[format!("user.locale={l}"), "user.dir=/".into(), "android.zlib.version=1.2.11".into(), "android.openssl.version=OpenSSL 1.1.1 (compatible)".into(), "java.library.path=/system/lib64:/vendor/lib64".into()]) as u64) });
    n.n("setIn0", |vm, a| { set_static(vm, "in", a.r(0)); Ok(0) });
    n.n("setOut0", |vm, a| { set_static(vm, "out", a.r(0)); Ok(0) });
    n.n("setErr0", |vm, a| { set_static(vm, "err", a.r(0)); Ok(0) });
    n.class("Ljava/lang/Runtime;");
    n.n("nativeExit", |vm, a| crate::fw::os::end(vm, a.i(0), false));
    n.n("nativeGc", |vm, _| { /* and the next marking goes everywhere */ vm.heap.row = u32::MAX / 2; vm.heap.gc_request = true; Ok(0) });
    n.n("runFinalization0", |_, _| Ok(0));
    // Caches of pictures are made an eighth or a quarter as large as the most memory there may be: so ordinary apps hear what a small phone says
    // (dalvik.vm.heapgrowthlimit, os.rs). Whoever needs more gets it all the same.
    n.n("freeMemory", |_, _| Ok(4 << 20));
    n.n("maxMemory", |vm, _| Ok(if vm.ext.fw.game { 512 << 20 } else { (64 << 20).max(vm.heap.used_bytes() as u64 + (8 << 20)) }));
    n.n("totalMemory", |vm, _| Ok(vm.heap.used_bytes() as u64 + (4 << 20)));
    n.n("availableProcessors", |vm, _| Ok(crate::fw::os::cores(vm) as u64));
    n.n("nativeLoad", |vm, a| {
        let f = vm.str_get(a.r(0));
        let l = loader_id(vm, a.r(1));
        crate::load_library(vm, &f, l, a.r(1))
    });

    // ---- Throwable ----
    n.class("Ljava/lang/Throwable;");
    n.n("nativeFillInStackTrace", |vm, _| Ok(backtrace(vm, 0) as u64));
    n.n("nativeGetStackTrace", |vm, a| {
        let b = a.r(0);
        if b == 0 { return Ok(0); }
        let n = vm.heap.len(b) / 2;
        let f: Vec<_> = (0..n).map(|i| (vm.heap.r32(b, 8 + i * 8), vm.heap.r32(b, 12 + i * 8))).collect();
        Ok(stack_elements(vm, &f) as u64)
    });

    // ---- Thread ----
    n.class("Ljava/lang/Thread;");
    n.l("currentThread", |vm, _| Ok(vm.t().peer as u64));
    n.l("getNativeTid", |vm, _| Ok(vm.tid() as u64));
    n.n("holdsLock", |vm, a| if a.r(0) == 0 { err(NPE, "object == null") } else { Ok(vm.holds(vm.t().id, a.r(0)) as u64) });
    n.n("interrupt0", |vm, a| {
        if let Some(t) = thread_of(vm, a.r(0)) {
            t.interrupted = true;
            if matches!(t.wait, Wait::Cond(_) | Wait::Sleep | Wait::Park) { t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = true; let id = t.id; vm.called(id); }
        }
        Ok(0)
    });
    n.l("interrupted", |vm, _| { let t = vm.t(); let i = t.interrupted; t.interrupted = false; Ok(i as u64) });
    n.l("isInterrupted", |vm, a| Ok(thread_of(vm, a.r(0)).map_or(false, |t| t.interrupted) as u64));
    n.n("nativeCreate", |vm, a| { start_thread(vm, a.r(0)); Ok(0) });
    n.n("nativeGetStatus", |vm, a| {
        // NEW, RUNNABLE, BLOCKED, WAITING, TIMED_WAITING, TERMINATED
        Ok(match thread_of(vm, a.r(0)) {
            None => if a.z(1) { 5 } else { 0 },
            Some(t) => match t.wait {
                Wait::None => 1,
                Wait::Monitor(_) | Wait::Init(_) => 2,
                Wait::Sleep => 4,
                Wait::Cond(_) | Wait::Park => if t.wake_at == u64::MAX { 3 } else { 4 },
                _ => 1,
            },
        })
    });
    n.n("setNativeName", |vm, a| { let s = vm.str_get(a.r(1)); if let Some(t) = thread_of(vm, a.r(0)) { t.name = s; } Ok(0) });
    n.n("setPriority0", |vm, a| { if let Some(t) = thread_of(vm, a.r(0)) { t.nice = nice(a.i(1)); } Ok(0) });
    n.n("sleep(Ljava/lang/Object;JI)V", |vm, a| {
        let t = vm.t();
        if t.nstate == 0 {
            if t.interrupted { t.interrupted = false; return err("Ljava/lang/InterruptedException;", ""); }
            t.nstate = 1;
            t.wake_at = vm.host.now().saturating_add((a.j(1).max(0) as u64).saturating_mul(1_000_000)).saturating_add(a.i(3).max(0) as u64);
            return Err(Trap::Block(Wait::Sleep));
        }
        t.wake_at = u64::MAX;
        if t.interrupted { t.interrupted = false; return err("Ljava/lang/InterruptedException;", ""); }
        Ok(0)
    });
    n.n("yield", |vm, _| { let t = vm.t(); if t.nstate == 0 { t.nstate = 1; vm.fr.polite = t.id == vm.main_tid; Err(Trap::Yield) } else { Ok(0) } });

    // ---- VMClassLoader, DexFile ----
    n.class("Ljava/lang/VMClassLoader;");
    n.n("findLoadedClass", |vm, a| {
        let l = loader_id(vm, a.r(0));
        if a.r(1) == 0 { return err(NPE, "name"); }
        let n = vm.str_get(a.r(1));
        let d = if n.starts_with('[') { n.replace('.', "/") } else { format!("L{};", n.replace('.', "/")) };
        let h = hash_bytes(d.as_bytes());
        // As in ART, more than the name says: whoever asks loads the class next, so one that a stock loader or those above it have is loaded at once, too. And a name with
        // slashes, which Class.forName refuses, finds its class here (package:jni of Flutter).
        let c = match vm.find_loaded(d.as_bytes(), h, l) { None if l != 0 => crate::loader::stock(vm, d.as_bytes(), h, l)?, c => c };
        Ok(c.map_or(0, |c| vm.mirror(c)) as u64)
    });
    // archives that may hold resources, each of them once
    n.n("getBootClassPathEntries", |vm, _| { let mut v = vm.ext.boot_jars.clone(); v.retain(|j| !j.ends_with("/tinydroid.jar")); v.dedup(); Ok(vm.arr_strs(&v) as u64) });

    // ---- VMStack ----
    n.class("Ldalvik/system/VMStack;");
    n.n("getCallingClassLoader", |vm, _| Ok(caller_class(vm, 1).map_or(0, |c| vm.loaders[vm.cls(c).loader() as usize].obj) as u64));
    n.n("getClosestUserClassLoader", |vm, _| {
        for (m, _) in callers(vm) { let l = vm.cls(vm.mth(m).class).loader(); if l != 0 { return Ok(vm.loaders[l as usize].obj as u64); } }
        Ok(0)
    });
    n.n("getStackClass2", |vm, _| Ok(match caller_class(vm, 2) { Some(c) => vm.mirror(c) as u64, None => 0 }));
    n.n("getThreadStackTrace", |vm, a| {
        let t = match thread_of(vm, a.r(0)) { Some(t) => t, None => return Ok(0) };
        let f = vm.frames(t);
        Ok(stack_elements(vm, &f) as u64)
    });
    n.n("fillStackTraceElements", |vm, a| {
        let t = match thread_of(vm, a.r(0)) { Some(t) => t, None => return Ok(0) };
        let f = vm.frames(t);
        let e = stack_elements(vm, &f);
        let n = vm.heap.len(e).min(vm.heap.len(a.r(1)));
        for i in 0..n { let v = vm.heap.aget(e, i); vm.heap.aset(a.r(1), i, v); }
        Ok(n as u64)
    });

    // ---- VMRuntime ----
    n.class("Ldalvik/system/VMRuntime;");
    n.n("getTargetHeapUtilization", |_, _| Ok(0.75f32.to_bits() as u64));
    n.n("is64Bit", |_, _| Ok(1));
    n.n("getCurrentInstructionSet", |vm, _| Ok(vm.str_new("arm64") as u64));
    n.n("vmInstructionSet", |vm, _| Ok(vm.str_new("arm64") as u64));
    n.n("vmVersion", |vm, _| Ok(vm.str_new("2.1.0") as u64));
    n.n("vmLibrary", |vm, _| Ok(vm.str_new("libart.so") as u64));
    // Libraries look here to tell this Java from the one of old Androids: they search for core-oj.jar.
    n.n("bootClassPath", |vm, _| Ok(vm.str_new("/apex/com.android.art/javalib/core-oj.jar:/apex/com.android.art/javalib/core-libart.jar:/apex/com.android.art/javalib/core-icu4j.jar:/apex/com.android.art/javalib/okhttp.jar:/apex/com.android.art/javalib/bouncycastle.jar:/apex/com.android.art/javalib/apache-xml.jar:/system/framework/framework.jar:/system/framework/ext.jar") as u64));
    n.n("classPath", |vm, _| Ok(vm.str_new("") as u64));
    n.n("properties", |vm, _| Ok(vm.arr_strs(&[]) as u64));
    n.n("getNotifyNativeInterval", |_, _| Ok(384));
    n.n("getFinalizerTimeoutMs", |_, _| Ok(10_000));
    n.n("newUnpaddedArray", |vm, a| { let c = vm.class_from_mirror(a.r(1)); let c = vm.array_of(c); Ok(vm.new_array(c, a.u(2))? as u64) });
    n.n("newNonMovableArray", |vm, a| { let c = vm.class_from_mirror(a.r(1)); let c = vm.array_of(c); vm.make_room(c, a.u(2))?; Ok(vm.heap.new_pinned(c, a.u(2)) as u64) });
    n.n("addressOf", |vm, a| Ok(vm.heap.ptr(a.r(1)) as u64 + 8));
    n.n("runHeapTasks", |_, _| Err(Trap::Block(Wait::Never)));
    n.n("requestConcurrentGC", |vm, _| { vm.heap.gc_request = true; Ok(0) });
    n.n("concurrentGC", |vm, _| { vm.heap.gc_request = true; Ok(0) });
    for s in ["registerNativeAllocation(J)V", "registerNativeAllocation(I)V", "registerNativeFree(J)V", "registerNativeFree(I)V", "notifyNativeAllocationsInternal", "nativeSetTargetHeapUtilization", "setTargetSdkVersionNative", "setDisabledCompatChangesNative",
        "clampGrowthLimit", "clearGrowthLimit", "disableJitCompilation", "startJitCompilation", "startHeapTaskProcessor", "stopHeapTaskProcessor", "trimHeap", "requestHeapTrim", "updateProcessState", "registerAppInfo", "registerSensitiveThread",
        "setHiddenApiExemptions", "setHiddenApiAccessLogSamplingRate", "setDedupeHiddenApiWarnings", "setProcessPackageName", "setProcessDataDirectory", "setSystemDaemonThreadPriority", "preloadDexCaches", "notifyStartupCompleted", "bootCompleted", "resetJitCounters", "isJavaDebuggable", "isNativeDebuggable", "isCheckJniEnabled", "didPruneDalvikCache", "hasBootImageSpaces", "doNotInitializeInAot"] {
        n.n(s, |_, _| Ok(0));
    }
    n.class("Ldalvik/system/VMDebug;");
    for s in ["allowHiddenApiReflectionFrom", "isDebuggerConnected", "isDebuggingEnabled", "getLoadedClassCount", "startAllocCounting", "stopAllocCounting", "getAllocCount", "resetAllocCount", "getHeapSpaceStats", "lastDebuggerActivity"] { n.n(s, |_, _| Ok(0)); }
    n.n("getVmFeatureList", |vm, _| Ok(vm.arr_strs(&[]) as u64));
    // art.gc.gc-count, gc-time, bytes-allocated, bytes-freed, blocking-gc-count, blocking-gc-time and two lists of how often in each time; nobody counts here
    n.n("getRuntimeStatInternal", |vm, _| Ok(vm.str_new("0") as u64));
    n.n("getRuntimeStatsInternal", |vm, _| Ok(vm.arr_strs(&["0"; 8].map(String::from)) as u64));
    n.class("Ldalvik/system/ZygoteHooks;");
    for s in ["startZygoteNoThreadCreation", "stopZygoteNoThreadCreation", "nativePreFork", "nativePostZygoteFork", "nativePostForkChild"] { n.n(s, |_, _| Ok(0)); }

    // ---- references ----
    n.class("Ljava/lang/ref/Reference;");
    n.l("getReferent", |vm, a| Ok(vm.heap.r32(a.r(0), vm.heap.referent_off) as u64));
    n.l("get", |vm, a| Ok(vm.heap.r32(a.r(0), vm.heap.referent_off) as u64));
    n.n("clearReferent", |vm, a| { vm.heap.w32(a.r(0), vm.heap.referent_off, 0); Ok(0) });
    n.class("Ljava/lang/ref/FinalizerReference;");
    n.n("getReferent", |vm, a| Ok(vm.heap.r32(a.r(0), vm.heap.referent_off) as u64));
    n.n("makeCircularListIfUnenqueued", |vm, a| {
        let r = a.r(0);
        // System.runFinalization(): what still waits goes first
        let l = vm.finals_all();
        if l != 0 { let c = vm.boot("Ljava/lang/ref/ReferenceQueue;"); let m = vm.method(c, "add", "(Ljava/lang/ref/Reference;)V"); return Err(Trap::call(m, &[l]).retry()); }
        if vm.heap.r32(r, vm.k.ref_pending) != 0 { return Ok(0); }
        vm.heap.wref(r, vm.k.ref_pending, r);
        Ok(1)
    });

    // ---- small things ----
    n.class("Ljava/lang/Float;");
    n.l("floatToRawIntBits", |_, a| Ok(a.u(0) as u64));
    n.l("floatToIntBits", |_, a| Ok(if a.f(0).is_nan() { 0x7fc0_0000 } else { a.u(0) } as u64));
    n.l("intBitsToFloat", |_, a| Ok(a.u(0) as u64));
    n.class("Ljava/lang/Double;");
    n.l("doubleToRawLongBits", |_, a| Ok(a.j(0) as u64));
    n.l("longBitsToDouble", |_, a| Ok(a.j(0) as u64));
    for c in ["Ljava/lang/Math;", "Ljava/lang/StrictMath;"] {
        n.class(c);
        n.l("sin", |_, a| Ok(a.d(0).sin().to_bits()));
        n.l("cos", |_, a| Ok(a.d(0).cos().to_bits()));
        n.l("tan", |_, a| Ok(a.d(0).tan().to_bits()));
        n.l("asin", |_, a| Ok(a.d(0).asin().to_bits()));
        n.l("acos", |_, a| Ok(a.d(0).acos().to_bits()));
        n.l("atan", |_, a| Ok(a.d(0).atan().to_bits()));
        n.l("exp", |_, a| Ok(a.d(0).exp().to_bits()));
        n.l("log", |_, a| Ok(a.d(0).ln().to_bits()));
        n.l("log10", |_, a| Ok(a.d(0).log10().to_bits()));
        n.l("sqrt", |_, a| Ok(a.d(0).sqrt().to_bits()));
        n.l("cbrt", |_, a| Ok(a.d(0).cbrt().to_bits()));
        n.l("sinh", |_, a| Ok(a.d(0).sinh().to_bits()));
        n.l("cosh", |_, a| Ok(a.d(0).cosh().to_bits()));
        n.l("tanh", |_, a| Ok(a.d(0).tanh().to_bits()));
        n.l("expm1", |_, a| Ok(a.d(0).exp_m1().to_bits()));
        n.l("log1p", |_, a| Ok(a.d(0).ln_1p().to_bits()));
        n.l("floor", |_, a| Ok(a.d(0).floor().to_bits()));
        n.l("ceil", |_, a| Ok(a.d(0).ceil().to_bits()));
        n.l("rint", |_, a| Ok(a.d(0).round_ties_even().to_bits()));
        n.l("atan2", |_, a| Ok(a.d(0).atan2(a.d(2)).to_bits()));
        n.l("pow", |_, a| Ok(jpow(a.d(0), a.d(2)).to_bits()));
        n.l("hypot", |_, a| Ok(a.d(0).hypot(a.d(2)).to_bits()));
        n.l("IEEEremainder", |_, a| { let (x, y) = (a.d(0), a.d(2)); Ok((x - y * (x / y).round_ties_even()).to_bits()) });
    }
    n.class("Ljava/lang/Character;");
    use crate::uchar as u;
    macro_rules! yes { ($n:expr, $c:ident => $e:expr) => { n.l($n, |_, a| { let $c = a.u(0); Ok(($e) as u64) }); } }
    yes!("isDigitImpl", c => u::kind(c) == 9);
    yes!("isLetterImpl", c => matches!(u::kind(c), 1..=5));
    yes!("isLetterOrDigitImpl", c => matches!(u::kind(c), 1..=5 | 9));
    yes!("isAlphabeticImpl", c => u::is(c, u::ALPHABETIC));
    yes!("isIdeographicImpl", c => u::is(c, u::IDEOGRAPHIC));
    yes!("isLowerCaseImpl", c => u::case(c) == 1);
    yes!("isUpperCaseImpl", c => u::case(c) == 2);
    yes!("isTitleCaseImpl", c => u::kind(c) == 3);
    yes!("isSpaceCharImpl", c => matches!(u::kind(c), 12..=14));
    yes!("isWhitespaceImpl", c => matches!(c, 9..=13 | 0x1c..=0x1f) || matches!(u::kind(c), 12..=14) && !matches!(c, 0xa0 | 0x2007 | 0x202f));
    yes!("isDefinedImpl", c => u::kind(c) != 0);
    yes!("isMirroredImpl", c => u::mirrored(c));
    yes!("isIdentifierIgnorableImpl", c => matches!(c, 0..=8 | 0xe..=0x1b | 0x7f..=0x9f) || u::kind(c) == 16);
    yes!("isUnicodeIdentifierStartImpl", c => u::is(c, u::ID_START));
    yes!("isUnicodeIdentifierPartImpl", c => u::is(c, u::ID_PART) || matches!(c, 0..=8 | 0xe..=0x1b | 0x7f..=0x9f) || u::kind(c) == 16);
    // Java's numbers leave out 17, ICU's do not; the caller adds the one again
    n.l("getTypeImpl", |_, a| { let t = u::kind(a.u(0)); Ok(if t > 16 { t - 1 } else { t } as u64) });
    // control characters have no name, but ICU's word for that
    n.n("getNameImpl", |vm, a| { let c = a.u(0); Ok(match u::name(c) { Some(s) => vm.str_new(&s) as u64, None if u::kind(c) == 15 => vm.str_new(&format!("<control-{c:04X}>")) as u64, None => 0 }) });
    n.l("getNumericValueImpl", |_, a| Ok(u::numeric(a.u(0)) as u32 as u64));
    n.l("digitImpl", |_, a| Ok(u::digit(a.u(0), a.u(1)) as u32 as u64));
    n.l("getDirectionalityImpl", |_, a| Ok(u::way_icu(a.u(0)) as u64));
    n.l("toLowerCaseImpl", |_, a| Ok(u::lower(a.u(0)) as u64));
    n.l("toUpperCaseImpl", |_, a| Ok(u::upper(a.u(0)) as u64));
    n.l("toTitleCaseImpl", |_, a| Ok(u::title(a.u(0)) as u64));
    // letter by letter this takes a good part of the time of apps that read a lot of text
    n.class("Ljava/lang/CaseMapper;");
    n.n("toLowerCase", |vm, a| case(vm, a, false));
    n.n("toUpperCase", |vm, a| case(vm, a, true));
    n.class("Ljava/lang/ProcessEnvironment;");
    // a name, its value, the next name
    n.n("environ", |vm, _| {
        let v = crate::a64::proc::environ(vm);
        let v: Vec<Ref> = v.iter().filter_map(|s| s.split_once('=')).flat_map(|(k, v)| [k, v]).map(|s| vm.arr_bytes(s.as_bytes())).collect();
        let c = vm.array_of(vm.k.b_arr);
        Ok(vm.arr_refs(c, &v) as u64)
    });
    n.class("Ljava/util/concurrent/atomic/AtomicLong;");
    n.n("VMSupportsCS8", |_, _| Ok(1));
    n.class("Llibcore/util/NativeAllocationRegistry;");
    n.n("applyFreeFunction", |vm, a| crate::free_native(vm, a.j(0) as u64, a.j(2) as u64));
    n.class("Lorg/apache/harmony/dalvik/ddmc/DdmServer;");
    n.n("nativeSendChunk", |_, _| Ok(0));
    let _ = for_name as fn(&mut Vm, Ref, bool, Ref) -> NRes;
    n.class("Ljava/lang/Class;");
    n.n("classForName", |vm, a| for_name(vm, a.r(0), a.z(1), a.r(2)));
}
fn jpow(x: f64, y: f64) -> f64 {
    if y.is_nan() || (y.is_infinite() && x.abs() == 1.0) { return f64::NAN; }
    x.powf(y)
}
fn set_static(vm: &mut Vm, n: &str, v: Ref) {
    let c = vm.boot("Ljava/lang/System;");
    let f = vm.static_by_name(c, n);
    vm.static_set(f, v as u64);
}
/// `sb.append(String)` on the char[] that AbstractStringBuilder keeps.
fn sb_append(vm: &mut Vm, sb: Ref, s: Ref) -> NRes {
    let s = if s == 0 { vm.str_latin1(b"null") } else { s };
    let (ov, oc) = (vm.k.sb_value, vm.k.sb_count);
    let n = vm.str_len(s);
    let cnt = vm.heap.r32(sb, oc);
    let mut v = vm.heap.r32(sb, ov);
    let cap = vm.heap.len(v);
    if cnt + n > cap {
        let nv = vm.new_array(vm.k.c_arr, (cap * 2 + 2).max(cnt + n))?;
        unsafe { std::ptr::copy_nonoverlapping(vm.heap.ptr(v).add(8), vm.heap.ptr(nv).add(8), cnt as usize * 2); }
        vm.heap.wref(sb, ov, nv);
        v = nv;
    }
    let p = unsafe { vm.heap.ptr(v).add(8 + cnt as usize * 2) as *mut u16 };
    if vm.str_wide(s) { for (i, &c) in vm.str_units(s).iter().enumerate() { unsafe { p.add(i).write_unaligned(c) } } }
    else { for (i, &c) in vm.str_bytes(s).iter().enumerate() { unsafe { p.add(i).write_unaligned(c as u16) } } }
    vm.heap.w32(sb, oc, cnt + n);
    Ok(sb as u64)
}

/// (Locale, String): the same string if nothing changes
fn case(vm: &mut Vm, a: A, up: bool) -> NRes {
    let (l, s) = (a.r(0), a.r(1));
    if l == 0 || s == 0 { return err("Ljava/lang/NullPointerException;", "locale or string is null"); }
    let b = vm.get_field(l, "baseLocale") as Ref;
    let k = if b == 0 { 0 } else { vm.get_field(b, "language") as Ref };
    let lang = if k == 0 { String::new() } else { vm.str_get(k) };
    let own = matches!(&*lang, "tr" | "az" | "lt");
    if !vm.str_wide(s) && !own {
        let d = vm.str_bytes(s);
        if d.is_ascii() {
            if !d.iter().any(|c| if up { c.is_ascii_lowercase() } else { c.is_ascii_uppercase() }) { return Ok(s as u64); }
            let v: Vec<u8> = d.iter().map(|c| if up { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }).collect();
            return Ok(vm.str_latin1(&v) as u64);
        }
    }
    let old = vm.str_to16(s);
    let v = crate::casing::turn(&old, up, &lang);
    if v == old { return Ok(s as u64); }
    Ok(vm.str_utf16(&v) as u64)
}
