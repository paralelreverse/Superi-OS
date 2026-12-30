// Some texts follow Android (Apache-2.0), see NOTICE
//! Method handles and VarHandles: the instruction that calls them, invoke-polymorphic, as ART does it. Everything around it is Java code of the platform (java.lang.invoke),
//! also what changes arguments on the way (Transformers): such a handle gets them in an EmulatedStackFrame. invoke-custom is missing, because d8 leaves none in an app.
use super::reflect;
use crate::class::*;
use crate::dex::*;
use crate::heap::*;
use crate::vm::*;

const NPE: &str = "Ljava/lang/NullPointerException;";
const WRONG: &str = "Ljava/lang/invoke/WrongMethodTypeException;";
const UNSUPPORTED: &str = "Ljava/lang/UnsupportedOperationException;";
const FRAME: &str = "Ldalvik/system/EmulatedStackFrame;";
fn err<T>(c: &'static str, s: impl Into<String>) -> Result<T, Trap> { Err(Trap::New(c, s.into())) }

/// The kinds of handles, the numbers of java.lang.invoke.MethodHandle. 2 is a method that runs as it is named: a private one, or a constructor
const VIRTUAL: u32 = 0;
const SUPER: u32 = 1;
const STATIC: u32 = 3;
const INTERFACE: u32 = 4;
const TRANSFORM: u32 = 5;
/// The same for a handle that wants to see the types of its caller, and not have them converted
const AS_CALLED: u32 = 6;
const VAR: u32 = 7;
const VAR_EXACT: u32 = 8;
const GET: u32 = 9;
const SET: u32 = 10;
const GET_STATIC: u32 = 11;

/// What can be done to a variable, in the order of VarHandle.AccessMode
const MODES: [&str; 31] = ["get", "set", "getVolatile", "setVolatile", "getAcquire", "setRelease", "getOpaque", "setOpaque", "compareAndSet", "compareAndExchange", "compareAndExchangeAcquire",
    "compareAndExchangeRelease", "weakCompareAndSetPlain", "weakCompareAndSet", "weakCompareAndSetAcquire", "weakCompareAndSetRelease", "getAndSet", "getAndSetAcquire", "getAndSetRelease", "getAndAdd",
    "getAndAddAcquire", "getAndAddRelease", "getAndBitwiseOr", "getAndBitwiseOrRelease", "getAndBitwiseOrAcquire", "getAndBitwiseAnd", "getAndBitwiseAndRelease", "getAndBitwiseAndAcquire",
    "getAndBitwiseXor", "getAndBitwiseXorRelease", "getAndBitwiseXorAcquire"];

/// The first letter of a type
fn letter(vm: &Vm, c: ClassId) -> u8 { match vm.cls(c).prim { 0 => b'L', p => p } }
fn wide(vm: &Vm, c: ClassId) -> bool { matches!(vm.cls(c).prim, b'J' | b'D') }
fn part(vm: &Vm, o: Ref, name: &str) -> Ref { vm.heap.r32(o, vm.field_off(vm.heap.class_of(o), name)) }
fn put(vm: &Vm, o: Ref, name: &str, v: Ref) { vm.heap.wref(o, vm.field_off(vm.heap.class_of(o), name), v) }

#[derive(Clone, PartialEq)]
struct Sig { ps: Vec<ClassId>, ret: ClassId }
/// What a java.lang.invoke.MethodType says
fn sig(vm: &Vm, t: Ref) -> Sig { let l = part(vm, t, "ptypes"); Sig { ps: (0..vm.heap.len(l)).map(|i| vm.class_from_mirror(vm.heap.aget(l, i))).collect(), ret: vm.class_from_mirror(part(vm, t, "rtype")) } }
fn method_type(vm: &mut Vm, s: &Sig) -> Ref {
    let (c, a) = (vm.boot("Ljava/lang/invoke/MethodType;"), vm.boot("[Ljava/lang/Class;"));
    let l = vm.heap.new_arr(a, s.ps.len() as u32);
    for (i, p) in s.ps.iter().enumerate() { let m = vm.mirror(*p); vm.heap.aset(l, i as u32, m); }
    let r = vm.mirror(s.ret);
    let t = vm.heap.new_obj(c);
    put(vm, t, "ptypes", l);
    put(vm, t, "rtype", r);
    t
}
fn show(vm: &Vm, s: &Sig) -> String { format!("({}){}", s.ps.iter().map(|p| vm.cls(*p).name()).collect::<Vec<_>>().join(","), vm.cls(s.ret).name()) }
fn differ<T>(vm: &Vm, want: &Sig, got: &Sig) -> Result<T, Trap> { err(WRONG, format!("Expected {} but was {}", show(vm, want), show(vm, got))) }

/// A value of one type as another one, the way MethodHandle.asType says it
fn conv(vm: &mut Vm, from: ClassId, to: ClassId, v: u64) -> NRes {
    if from == to { return Ok(v); }
    let (f, t) = (letter(vm, from), letter(vm, to));
    if t == b'V' || f == b'V' { return Ok(0); }
    let no = |vm: &Vm| err(WRONG, format!("Cannot convert {} to {}", vm.cls(from).name(), vm.cls(to).name()));
    let r = match (f, t) {
        (b'L', b'L') => v as Ref,
        (_, b'L') => { if !vm.instance_of(vm.k.boxes[Vm::prim_index(f)], to) { return no(vm); } return Ok(vm.box_val(f, v) as u64); }
        (b'L', _) => {
            if v == 0 { return err(NPE, format!("Expected to unbox a '{}' primitive type but was returned null", vm.cls(to).name())); }
            if let Some(x) = vm.unbox_to(v as Ref, t) { return Ok(x); }
            v as Ref
        }
        _ => return Vm::widen(f, t, v).map_or_else(|| no(vm), Ok),
    };
    if r == 0 { return Ok(0); }
    let c = vm.heap.class_of(r);
    if t == b'L' && vm.instance_of(c, to) { return Ok(v); }
    err("Ljava/lang/ClassCastException;", format!("{} cannot be cast to {}", vm.cls(c).name(), vm.cls(to).name()))
}

// ---- frames for handles written in Java: references in one array, everything else in 4 or 8 bytes of another, what comes back behind the arguments ----
fn frame(vm: &mut Vm, callee: &Sig, args: &[u64], types: [Ref; 2]) -> Ref {
    let (mut nr, mut nb) = (0, 0);
    // (an answer that is nothing has 4 bytes, too, as in ART: the platform's code copies them)
    for p in callee.ps.iter().chain([&callee.ret]) { match letter(vm, *p) { b'L' => nr += 1, _ => nb += if wide(vm, *p) { 8 } else { 4 } } }
    let (c, o, b) = (vm.boot(FRAME), vm.boot("[Ljava/lang/Object;"), vm.boot("[B"));
    let (refs, bytes) = (vm.heap.new_arr(o, nr), vm.heap.new_arr(b, nb));
    let (mut r, mut at) = (0, 8);
    for (p, v) in callee.ps.iter().zip(args) {
        if letter(vm, *p) == b'L' { vm.heap.aset(refs, r, *v as Ref); r += 1; } else if wide(vm, *p) { vm.heap.w64(bytes, at, *v); at += 8; } else { vm.heap.w32(bytes, at, *v as u32); at += 4; }
    }
    let f = vm.heap.new_obj(c);
    for (n, v) in [("callsiteType", types[0]), ("type", types[1]), ("references", refs), ("stackFrame", bytes)] { put(vm, f, n, v); }
    f
}
fn frame_args(vm: &Vm, f: Ref, s: &Sig) -> Vec<u64> {
    let (refs, bytes) = (part(vm, f, "references"), part(vm, f, "stackFrame"));
    let (mut r, mut at) = (0, 8);
    s.ps.iter().map(|p| if letter(vm, *p) == b'L' { r += 1; vm.heap.aget(refs, r - 1) as u64 } else if wide(vm, *p) { at += 8; vm.heap.r64(bytes, at - 8) } else { at += 4; vm.heap.r32(bytes, at - 4) as u64 }).collect()
}
fn frame_ret(vm: &Vm, f: Ref, set: Option<u64>) -> (u64, ClassId) {
    let (c, refs, bytes) = (sig(vm, part(vm, f, "type")).ret, part(vm, f, "references"), part(vm, f, "stackFrame"));
    let end = |n: u32| 8 + vm.heap.len(bytes) - n;
    let v = match (letter(vm, c), set) {
        (b'V', _) => 0,
        (b'L', None) => vm.heap.aget(refs, vm.heap.len(refs) - 1) as u64,
        (b'L', Some(v)) => { vm.heap.aset(refs, vm.heap.len(refs) - 1, v as Ref); v }
        (_, None) => if wide(vm, c) { vm.heap.r64(bytes, end(8)) } else { vm.heap.r32(bytes, end(4)) as u64 },
        (_, Some(v)) => { if wide(vm, c) { vm.heap.w64(bytes, end(8), v) } else { vm.heap.w32(bytes, end(4), v as u32) } v }
    };
    (v, c)
}

/// It has returned: st is the type of what comes back, the type that the caller wants, the frame that the caller has instead (or 0) with the type that it wants besides, and the
/// frame of a handle in Java (or 0).
fn back(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
    let (mut v, mut c) = (r.map_err(Trap::Throw)?, st[0]);
    if st[3] != 0 { (v, c) = frame_ret(vm, st[3], None); }
    let v = conv(vm, c, st[1], v)?;
    if st[2] == 0 { return Ok(v); }
    frame_ret(vm, st[2], Some(v));
    conv(vm, st[1], st[4], v)
}

pub fn invoke_polymorphic(vm: &mut Vm, t: &mut Thread, d: &'static Dex, pc: *const u16) -> Result<(), Trap> {
    let [w0, m, w2, proto] = [0, 1, 2, 3].map(|i| unsafe { *pc.add(i) } as u32);
    let regs = t.fp + HDR;
    let r = |i: u32| if w0 & 0xff == 0xfb { w2 + i } else if i == 4 { w0 >> 8 & 15 } else { w2 >> (i * 4) & 15 };
    let (_, ret, ps) = d.proto(proto);
    let mut s = Sig { ps: vec![], ret: vm.resolve_type(d, ret)? };
    for p in d.params(ps) { s.ps.push(vm.resolve_type(d, p)?); }
    let h = *t.w(regs + r(0));
    if h == 0 { return err(NPE, "Attempt to invoke a method handle or a VarHandle on a null object reference"); }
    let mut k = 1;
    let args: Vec<u64> = s.ps.iter().map(|p| { let v = *t.w(regs + r(k)) as u64; k += 1; if wide(vm, *p) { k += 1; v | (*t.w(regs + r(k - 1)) as u64) << 32 } else { v } }).collect();
    let (c, _, n) = d.method_id(m);
    let v = if d.type_desc(c) == b"Ljava/lang/invoke/VarHandle;" {
        let Some(mode) = MODES.iter().position(|x| x.as_bytes() == d.str(n)) else { return err(UNSUPPORTED, "VarHandle: no such access") };
        let (v, c) = access(vm, t, h, mode, &s.ps, &args)?;
        conv(vm, c, s.ret, v)?
    } else { handle(vm, t, h, d.str(n) == b"invokeExact", s.clone(), args)? };
    // nothing had to be called: on to the next instruction
    t.ret = v;
    t.ret_ref = letter(vm, s.ret) == b'L';
    *t.w(t.fp + F_PC) += 4;
    Ok(())
}
pub fn invoke_custom(vm: &mut Vm, _t: &mut Thread, _d: &'static Dex, _pc: *const u16) -> Result<(), Trap> {
    vm.log(6, "vm", "invoke-custom");
    err(UNSUPPORTED, "invoke-custom")
}

/// Calls a handle, or does at once what it is for. Handles written in Java call others with the frame that they have: then the arguments are in there, and the answer goes there, too.
fn handle(vm: &mut Vm, t: &mut Thread, h: Ref, exact: bool, call: Sig, args: Vec<u64>) -> NRes {
    // (a handle may have a field of its own with the same name)
    let base = vm.boot("Ljava/lang/invoke/MethodHandle;");
    let [kind, own, nominal] = ["handleKind", "type", "nominalType"].map(|n| vm.heap.r32(h, vm.field_off(base, n)));
    let what = vm.heap.r64(h, vm.field_off(base, "artFieldOrMethod"));
    let out = call.ret;
    let passed = if call.ps.len() == 1 && vm.cls(call.ps[0]).desc() == FRAME.as_bytes() { args[0] as Ref } else { 0 };
    let (want, args) = if passed == 0 { (call, args) } else { let s = sig(vm, part(vm, passed, "type")); let a = frame_args(vm, passed, &s); (s, a) };
    let mut to = sig(vm, own);
    if passed == 0 && exact {
        let n = if nominal != 0 { sig(vm, nominal) } else { to.clone() };
        if n != want { return differ(vm, &n, &want); }
    }
    if matches!(kind, TRANSFORM | AS_CALLED) {
        let m = what as u32 - 1;
        let f = if passed != 0 { passed } else {
            if kind == AS_CALLED { to = want.clone(); }
            let args = convert(vm, &want, &to, args)?;
            let from = method_type(vm, &want);
            frame(vm, &to, &args, [from, if kind == AS_CALLED { from } else { own }])
        };
        // (this instruction is longer than other calls: only what comes after a call by us goes on behind it, so there has to be something also if nobody wants an answer)
        return Err(Trap::call(m, &[h, f]).then(back, &[to.ret, out, 0, f], 8));
    }
    let args = convert(vm, &want, &to, args)?;
    let (v, c) = match kind {
        VAR | VAR_EXACT => {
            if args[0] == 0 { return err(NPE, "the VarHandle is null"); }
            let n = vm.mname(what as u32 - 1);
            let Some(mode) = MODES.iter().position(|x| x.as_bytes() == n) else { return err(UNSUPPORTED, String::from_utf8_lossy(n)) };
            access(vm, t, args[0] as Ref, mode, &to.ps[1..], &args[1..])?
        }
        VIRTUAL..=INTERFACE => {
            let mut m = what as u32 - 1;
            if kind == STATIC { let c = vm.mth(m).class; vm.ensure_init(t, c)?; }
            else if vm.mth(m).class == vm.k.string && vm.mth(m).flags & MF_CTOR != 0 { m = super::lang::string_factory(vm, m); }
            else if args[0] == 0 { return err(NPE, format!("Attempt to invoke {} on a null object reference", vm.mpretty(m))); }
            else if matches!(kind, VIRTUAL | INTERFACE) { let c = vm.heap.class_of(args[0] as Ref); m = vm.select(c, m); }
            // the class that asked for it is the type of the first argument
            else if kind == SUPER && vm.cls(vm.mth(m).class).access() & ACC_INTERFACE == 0 { let c = vm.cls(to.ps[0]).sup; m = vm.select(c, m); }
            let mut a = vec![];
            for (p, v) in to.ps.iter().zip(&args) { a.push(*v as u32); if wide(vm, *p) { a.push((*v >> 32) as u32); } }
            return Err(Trap::call(m, &a).then(back, &[to.ret, want.ret, passed, 0, out], 4));
        }
        _ => {
            let (f, set, st) = (Field::of_raw(what), (kind - GET) & 1 == SET - GET, kind >= GET_STATIC);
            if st { vm.ensure_init(t, f.class())?; } else if args[0] == 0 { return err(NPE, "Attempt to access a field of a null object reference"); }
            match (set, st) {
                (false, true) => (vm.static_get(f), to.ret),
                (false, false) => (vm.load(args[0] as Ref, f.off(), f.ty()), to.ret),
                (true, true) => { vm.static_set(f, args[0]); (0, to.ret) }
                (true, false) => { vm.store(args[0] as Ref, f.off(), f.ty(), args[1]); (0, to.ret) }
            }
        }
    };
    let v = conv(vm, c, want.ret, v)?;
    if passed == 0 { return Ok(v); }
    frame_ret(vm, passed, Some(v));
    conv(vm, want.ret, out, v)
}
fn convert(vm: &mut Vm, from: &Sig, to: &Sig, args: Vec<u64>) -> Result<Vec<u64>, Trap> {
    if from.ps.len() != to.ps.len() { return differ(vm, to, from); }
    let mut v = Vec::with_capacity(args.len());
    for (i, a) in args.into_iter().enumerate() { v.push(conv(vm, from.ps[i], to.ps[i], a)?); }
    Ok(v)
}

/// Where a variable is: a field or an element, which is as wide as its letter says, or bytes in memory
enum Place { Static(Field), In(Ref, u32), Item(Ref, u32), At(usize, bool) }
/// Reads or writes the variable of a VarHandle, and says what comes back and of which type. One thread runs at a time, so what is done here is always done at once.
fn access(vm: &mut Vm, t: &mut Thread, h: Ref, mode: usize, ps: &[ClassId], args: &[u64]) -> Result<(u64, ClassId), Trap> {
    let class = |vm: &Vm, n: &str| match part(vm, h, n) { 0 => None, m => Some(vm.class_from_mirror(m)) };
    let var = class(vm, "varType").unwrap();
    if part(vm, h, "accessModesBitMask") >> mode & 1 == 0 { return err(UNSUPPORTED, format!("VarHandle.{} is not there for {}", MODES[mode], vm.cls(var).name())); }
    let mut to: Vec<ClassId> = ["coordinateType0", "coordinateType1"].iter().filter_map(|n| class(vm, n)).collect();
    let at = to.len();
    let news = match mode { 0 | 2 | 4 | 6 => 0, 8..=15 => 2, _ => 1 };
    to.extend(std::iter::repeat(var).take(news));
    let (void, bool_) = (vm.k.prims[Vm::prim_index(b'V')], vm.k.prims[Vm::prim_index(b'Z')]);
    let (to, from) = (Sig { ps: to, ret: void }, Sig { ps: ps.to_vec(), ret: void });
    let a = convert(vm, &from, &to, args.to_vec())?;
    if at > 0 && a[0] == 0 { return err(NPE, "the VarHandle needs an object, and got null"); }
    let ty = letter(vm, var);
    let kind = vm.cls(vm.heap.class_of(h)).desc();
    let place = match kind {
        b"Ljava/lang/invoke/FieldVarHandle;" => {
            let f = Field::of_raw(vm.heap.r64(h, vm.field_off(vm.heap.class_of(h), "artField")));
            if at == 0 { vm.ensure_init(t, f.class())?; Place::Static(f) } else { Place::In(a[0] as Ref, f.off()) }
        }
        b"Ljava/lang/invoke/ArrayElementVarHandle;" => {
            let (o, i) = (a[0] as Ref, a[1] as u32);
            if i >= vm.heap.len(o) { return err("Ljava/lang/ArrayIndexOutOfBoundsException;", format!("length={}; index={}", vm.heap.len(o), i as i32)); }
            if ty == b'L' {
                let e = vm.cls(vm.heap.class_of(o)).elem();
                for v in &a[2..] { if *v != 0 { let c = vm.heap.class_of(*v as Ref); if !vm.instance_of(c, e) { return err("Ljava/lang/ClassCastException;", format!("{} cannot be cast to {}", vm.cls(c).name(), vm.cls(e).name())); } } }
                Place::Item(o, i)
            } else { Place::In(o, 8 + i * ty_size(ty)) }
        }
        _ => {
            let (o, i, n) = (a[0] as Ref, a[1] as u32 as i32 as i64, ty_size(ty) as i64);
            let same = vm.heap.r8(h, vm.field_off(vm.heap.class_of(h), "nativeByteOrder")) != 0;
            let (base, len) = if kind == b"Ljava/lang/invoke/ByteArrayViewVarHandle;" { (vm.heap.ptr(o) as usize + 8, vm.heap.len(o) as i64) } else {
                let b = vm.boot("Ljava/nio/ByteBuffer;");
                let f = |n: &str| vm.field_off(b, n);
                if news > 0 && vm.heap.r8(o, f("isReadOnly")) != 0 { return err("Ljava/nio/ReadOnlyBufferException;", ""); }
                let hb = vm.heap.r32(o, f("hb"));
                (if hb != 0 { vm.heap.ptr(hb) as usize + 8 + vm.heap.r32(o, f("offset")) as usize } else { vm.heap.r64(o, f("address")) as usize }, vm.heap.r32(o, f("limit")) as i64)
            };
            if i < 0 || i + n > len { return err("Ljava/lang/IndexOutOfBoundsException;", format!("Index {i} out of bounds for length {}", (len - n + 1).max(0))); }
            // (arrays begin at any multiple of 4 here, and a phone would only look at the index and the array: so the index it is)
            if mode > 1 && (if kind == b"Ljava/lang/invoke/ByteArrayViewVarHandle;" { i } else { base as i64 + i }) % n != 0 { return err("Ljava/lang/IllegalStateException;", "the place in the buffer is not aligned"); }
            Place::At(base + i as usize, same)
        }
    };
    let turned = |v: u64| match ty_size(ty) { 2 => (v as u16).swap_bytes() as u64, 4 => (v as u32).swap_bytes() as u64, _ => v.swap_bytes() };
    let put = |vm: &mut Vm, v: u64| match place {
        Place::Static(f) => vm.static_set(f, v),
        Place::In(o, off) => vm.store(o, off, ty, v),
        Place::Item(o, i) => vm.heap.aset(o, i, v as Ref),
        Place::At(p, same) => { let v = if same { v } else { turned(v) }; unsafe { match ty_size(ty) { 2 => (p as *mut u16).write_unaligned(v as u16), 4 => (p as *mut u32).write_unaligned(v as u32), _ => (p as *mut u64).write_unaligned(v) } } }
    };
    let old = match place {
        Place::Static(f) => vm.static_get(f),
        Place::In(o, off) => vm.load(o, off, ty),
        Place::Item(o, i) => vm.heap.aget(o, i) as u64,
        Place::At(p, same) => {
            let v = unsafe { match ty_size(ty) { 2 => (p as *const u16).read_unaligned() as u64, 4 => (p as *const u32).read_unaligned() as u64, _ => (p as *const u64).read_unaligned() } };
            let v = if same { v } else { turned(v) };
            if ty == b'S' { v as i16 as i32 as u32 as u64 } else { v }
        }
    };
    let v = &a[at..];
    match mode {
        0 | 2 | 4 | 6 => return Ok((old, var)),
        1 | 3 | 5 | 7 => { put(vm, v[0]); return Ok((0, void)); }
        8..=15 => { let same = old == v[0]; if same { put(vm, v[1]); } return Ok(if (9..=11).contains(&mode) { (old, var) } else { (same as u64, bool_) }); }
        _ => {}
    }
    let new = match mode {
        16..=18 => v[0],
        19..=21 => match ty { b'F' => (f32::from_bits(old as u32) + f32::from_bits(v[0] as u32)).to_bits() as u64, b'D' => (f64::from_bits(old) + f64::from_bits(v[0])).to_bits(), b'J' => old.wrapping_add(v[0]), _ => (old as u32).wrapping_add(v[0] as u32) as u64 },
        22..=24 => old | v[0],
        25..=27 => old & v[0],
        _ => old ^ v[0],
    };
    // a field that is narrower than a register keeps what fits, but one word of a static field has it all
    let new = match ty { b'B' => new as i8 as i32 as u32 as u64, b'S' => new as i16 as i32 as u32 as u64, b'C' => new as u16 as u64, _ => new };
    put(vm, new);
    Ok((old, var))
}

pub fn register(n: &mut Nats) {
    // by reflection there is no type of a call: Android says no as well
    n.class("Ljava/lang/invoke/MethodHandle;");
    for s in ["invoke", "invokeExact"] { n.n(s, |_, _| err(UNSUPPORTED, "MethodHandle.invoke and invokeExact cannot be called by reflection")); }
    n.class("Ljava/lang/invoke/VarHandle;");
    for s in MODES { n.n(s, |_, _| err(UNSUPPORTED, "the methods of a VarHandle cannot be called by reflection")); }
    n.class("Ljava/lang/invoke/MethodHandleImpl;");
    n.n("getMemberInternal", |vm, a| {
        let h = a.r(0);
        let (kind, what) = (part(vm, h, "handleKind"), vm.heap.r64(h, vm.field_off(vm.heap.class_of(h), "artFieldOrMethod")));
        Ok(if kind >= GET { reflect::field_obj(vm, Field::of_raw(what))? } else { reflect::method_obj(vm, what as u32 - 1) } as u64)
    });
}
