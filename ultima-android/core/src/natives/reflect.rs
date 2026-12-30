// Some texts follow Android (Apache-2.0), see NOTICE
//! Reflection, annotations and dynamic proxies.
use super::lang::*;
use crate::class::*;
use crate::dex::*;
use crate::heap::*;
use crate::vm::*;

const NPE: &str = "Ljava/lang/NullPointerException;";
const IAE: &str = "Ljava/lang/IllegalArgumentException;";

/// Not in any file, only in what ART keeps
const ACC_DEFAULT: u32 = 0x40_0000;
fn rcls(vm: &Vm, a: A) -> ClassId { vm.class_from_mirror(a.r(0)) }
fn is_ctor(vm: &Vm, m: MethodId) -> bool { vm.mth(m).flags & MF_CTOR != 0 }

/// java.lang.reflect.Method or Constructor for a VM method.
pub fn method_obj(vm: &mut Vm, m: MethodId) -> Ref {
    let ctor = is_ctor(vm, m);
    let c = vm.boot(if ctor { "Ljava/lang/reflect/Constructor;" } else { "Ljava/lang/reflect/Method;" });
    let x = vm.mth(m);
    let r = vm.heap.new_obj(c);
    let dc = vm.mirror(x.class);
    let ex = vm.boot("Ljava/lang/reflect/Executable;");
    let o = vm.field_off(ex, "artMethod");
    vm.heap.w64(r, o, m as u64 + 1);
    let o = vm.field_off(ex, "accessFlags");
    // the body that an interface has itself is marked in memory only: Method.isDefault looks there
    let own = !ctor && x.access() & (ACC_ABSTRACT | ACC_STATIC | ACC_PRIVATE) == 0 && vm.cls(x.class).access() & ACC_INTERFACE != 0;
    vm.heap.w32(r, o, x.access() | if own { ACC_DEFAULT } else { 0 });
    let o = vm.field_off(ex, "declaringClass");
    vm.heap.wref(r, o, dc);
    let o = vm.field_off(ex, "declaringClassOfOverriddenMethod");
    vm.heap.wref(r, o, dc);
    let o = vm.field_off(ex, "dexMethodIndex");
    vm.heap.w32(r, o, x.didx as u32);
    r
}
pub fn method_of(vm: &mut Vm, r: Ref) -> MethodId {
    let ex = vm.boot("Ljava/lang/reflect/Executable;");
    let o = vm.field_off(ex, "artMethod");
    vm.heap.r64(r, o) as u32 - 1
}
pub fn field_obj(vm: &mut Vm, x: Field) -> Result<Ref, Trap> {
    let t = field_type(vm, x)?;
    let t = vm.mirror(t);
    let c = vm.boot("Ljava/lang/reflect/Field;");
    let dc = vm.mirror(x.class());
    let r = vm.heap.new_obj(c);
    let o = vm.field_off(c, "accessFlags");
    vm.heap.w32(r, o, vm.faccess(x));
    let o = vm.field_off(c, "artFieldIndex");
    vm.heap.w32(r, o, x.parts());
    let o = vm.field_off(c, "declaringClass");
    vm.heap.wref(r, o, dc);
    let o = vm.field_off(c, "offset");
    vm.heap.w32(r, o, x.off());
    let o = vm.field_off(c, "type");
    vm.heap.wref(r, o, t);
    Ok(r)
}
pub fn field_of(vm: &mut Vm, r: Ref) -> Field {
    let c = vm.boot("Ljava/lang/reflect/Field;");
    let [parts, off, of] = ["artFieldIndex", "offset", "declaringClass"].map(|n| vm.heap.r32(r, vm.field_off(c, n)));
    Field::of_parts(vm.class_from_mirror(of), parts, off)
}
pub fn type_of(vm: &mut Vm, d: &'static Dex, desc: &[u8]) -> Result<ClassId, Trap> {
    if desc.len() == 1 { return Ok(vm.k.prims[Vm::prim_index(desc[0])]); }
    vm.load_class(desc, d.loader)
}
fn field_type(vm: &mut Vm, f: Field) -> Result<ClassId, Trap> {
    let d = vm.dex(vm.cls(f.class()).dex());
    type_of(vm, d, vm.fdesc(f))
}
/// Parameter classes and return class.
pub fn signature(vm: &mut Vm, m: MethodId) -> Result<(Vec<ClassId>, ClassId), Trap> {
    let d = vm.mdex(m);
    let (_, r, p) = d.proto(d.method_id(vm.mth(m).didx as u32).1);
    let mut v = Vec::new();
    for t in d.params(p) { v.push(type_of(vm, d, d.type_desc(t))?); }
    Ok((v, type_of(vm, d, d.type_desc(r))?))
}
fn class_array(vm: &mut Vm, v: &[ClassId]) -> Ref {
    let r = vm.heap.new_arr(vm.k.class_arr, v.len() as u32);
    for (i, &c) in v.iter().enumerate() { let m = vm.mirror(c); vm.heap.aset(r, i as u32, m); }
    r
}
fn params_match(vm: &mut Vm, m: MethodId, arr: Ref) -> Result<bool, Trap> {
    let d = vm.mdex(m);
    let (_, _, p) = d.proto(d.method_id(vm.mth(m).didx as u32).1);
    let n = if arr == 0 { 0 } else { vm.heap.len(arr) };
    if d.params(p).count() as u32 != n { return Ok(false); }
    for (i, t) in d.params(p).enumerate() {
        let c = vm.heap.aget(arr, i as u32);
        if c == 0 { return Err(Trap::New(NPE, "parameter type is null".into())); }
        if vm.cls(vm.class_from_mirror(c)).desc() != d.type_desc(t) { return Ok(false); }
    }
    Ok(true)
}
fn obj_array(vm: &mut Vm, cls: &str, v: &[Ref]) -> Ref {
    let c = vm.boot(cls);
    let c = vm.array_of(c);
    vm.arr_refs(c, v)
}

/// Unbox Object[] into argument slots.
fn unpack(vm: &mut Vm, m: MethodId, args: Ref, out: &mut Vec<u32>) -> Result<(), Trap> {
    let (ps, _) = signature(vm, m)?;
    let n = if args == 0 { 0 } else { vm.heap.len(args) };
    if n as usize != ps.len() { return err(IAE, format!("Wrong number of arguments; expected {}, got {}", ps.len(), n)); }
    for (i, &p) in ps.iter().enumerate() {
        let v = vm.heap.aget(args, i as u32);
        let k = vm.cls(p);
        if k.prim != 0 {
            match vm.unbox_to(v, k.prim) {
                Some(x) => { out.push(x as u32); if k.prim == b'J' || k.prim == b'D' { out.push((x >> 32) as u32); } }
                None => return err(IAE, format!("method {} argument {} has type {}, got {}", vm.mpretty(m), i + 1, k.name(), if v == 0 { "null".into() } else { vm.cls(vm.heap.class_of(v)).name() })),
            }
        } else {
            if v != 0 { let c = vm.heap.class_of(v); if !vm.instance_of(c, p) { return err(IAE, format!("method {} argument {} has type {}, got {}", vm.mpretty(m), i + 1, k.name(), vm.cls(c).name())); } }
            out.push(v);
        }
    }
    Ok(())
}
fn wrap_ite(vm: &mut Vm, e: Ref) -> NRes {
    let c = vm.boot("Ljava/lang/reflect/InvocationTargetException;");
    let o = vm.heap.new_obj(c);
    let m = vm.method(c, "<init>", "(Ljava/lang/Throwable;)V");
    Err(Trap::call(m, &[o, e]).then(|_, st, _| Err(Trap::Throw(st[0])), &[o], 1))
}
fn invoke_done(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
    match r { Ok(v) => Ok(vm.box_val(st[0] as u8, v) as u64), Err(e) => wrap_ite(vm, e) }
}
fn new_done(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
    match r { Ok(v) => Ok(if st[0] != 0 { st[0] as u64 } else { v }), Err(e) => wrap_ite(vm, e) }
}
fn method_invoke(vm: &mut Vm, a: A) -> NRes {
    let mut m = method_of(vm, a.r(0));
    let x = vm.mth(m);
    let mut args = Vec::new();
    if x.access() & ACC_STATIC != 0 { let t = vm.t(); vm.ensure_init(t, x.class)?; }
    else {
        let o = a.r(1);
        if o == 0 { return err(NPE, "null receiver"); }
        let c = vm.heap.class_of(o);
        if !vm.instance_of(c, x.class) { return err(IAE, format!("Expected receiver of type {}, but got {}", vm.cls(x.class).name(), vm.cls(c).name())); }
        m = vm.select(c, m);
        args.push(o);
    }
    unpack(vm, m, a.r(2), &mut args)?;
    let ret = vm.mshorty(m)[0];
    // services as an app expects them, see Remote.java
    if x.flags & MF_HOOK != 0 && args.len() == 1 && ret == b'L' && vm.cls(x.class).desc() == b"Landroid/os/ServiceManager;" {
        let c = vm.boot("Ltinydroid/Remote;");
        let t = vm.t();
        vm.ensure_init(t, c)?;
        m = vm.method(c, "get", "(Ljava/lang/String;)Landroid/os/IBinder;");
    }
    Err(Trap::call(m, &args).then(invoke_done, &[ret as u32], 0).catching())
}
fn new_instance(vm: &mut Vm, a: A) -> NRes {
    let m = method_of(vm, a.r(0));
    let c = vm.mth(m).class;
    let k = vm.cls(c);
    if k.access() & ACC_ABSTRACT != 0 { return err("Ljava/lang/InstantiationException;", format!("Can't instantiate abstract class {}", k.name())); }
    let t = vm.t();
    vm.ensure_init(t, c)?;
    let mut args = Vec::new();
    if c == vm.k.string {
        unpack(vm, m, a.r(1), &mut args)?;
        let f = string_factory(vm, m);
        return Err(Trap::call(f, &args).then(new_done, &[0], 0).catching());
    }
    let o = vm.heap.new_obj(c);
    if k.flags & (CF_FINALIZABLE | CF_FINREF) == CF_FINALIZABLE { add_finalizer(vm, o); }
    args.push(o);
    unpack(vm, m, a.r(1), &mut args)?;
    Err(Trap::call(m, &args).then(new_done, &[o], 1).catching())
}
fn field_target(vm: &mut Vm, a: A) -> Result<(Field, Ref), Trap> {
    let x = field_of(vm, a.r(0));
    if x.is_static() { let t = vm.t(); vm.ensure_init(t, x.class())?; return Ok((x, 0)); }
    let o = a.r(1);
    if o == 0 { return err(NPE, "null receiver"); }
    let c = vm.heap.class_of(o);
    if !vm.instance_of(c, x.class()) { return err(IAE, format!("Expected receiver of type {}, but got {}", vm.cls(x.class()).name(), vm.cls(c).name())); }
    Ok((x, o))
}
fn fget(vm: &Vm, x: Field, o: Ref) -> u64 { if o == 0 { vm.static_get(x) } else { vm.load(o, x.off(), x.ty()) } }
fn fset(vm: &mut Vm, x: Field, o: Ref, v: u64) { if o == 0 { vm.static_set(x, v) } else { vm.store(o, x.off(), x.ty(), v) } }
fn field_get_as(vm: &mut Vm, a: A, t: u8) -> NRes {
    let (f, o) = field_target(vm, a)?;
    let ty = f.ty();
    match Vm::widen(ty, t, fget(vm, f, o)) { Some(v) => Ok(v), None => err(IAE, format!("Not a primitive field of type {}", t as char)) }
}
fn field_set_as(vm: &mut Vm, a: A, t: u8, v: u64) -> NRes {
    let (f, o) = field_target(vm, a)?;
    match Vm::widen(t, f.ty(), v) { Some(v) => { fset(vm, f, o, v); Ok(0) } None => err(IAE, "invalid value for field") }
}

// ---- annotations ----
/// Offsets of the annotation items in a set, with their visibility.
fn set_items(d: &Dex, off: u32) -> Vec<u32> {
    if off == 0 { return vec![]; }
    let n = rd32(d.data, off as usize);
    (0..n).map(|i| rd32(d.data, off as usize + 4 + i as usize * 4)).collect()
}
fn class_set(vm: &Vm, c: ClassId) -> (Option<&'static Dex>, u32) {
    let k = vm.cls(c);
    if k.dex() == NONE { return (None, 0); }
    let d = vm.dex(k.dex());
    let o = d.class_def(k.def()).annotations_off;
    (Some(d), if o == 0 { 0 } else { rd32(d.data, o as usize) })
}
/// what: 0 fields, 1 methods, 2 parameters
fn member_set(vm: &Vm, c: ClassId, what: usize, idx: u32) -> (Option<&'static Dex>, u32) {
    let k = vm.cls(c);
    if k.dex() == NONE { return (None, 0); }
    let d = vm.dex(k.dex());
    let o = d.class_def(k.def()).annotations_off as usize;
    if o == 0 { return (Some(d), 0); }
    let n: Vec<usize> = (0..3).map(|i| rd32(d.data, o + 4 + i * 4) as usize).collect();
    let mut p = o + 16;
    for i in 0..what { p += n[i] * 8; }
    for i in 0..n[what] { if rd32(d.data, p + i * 8) == idx { return (Some(d), rd32(d.data, p + i * 8 + 4)); } }
    (Some(d), 0)
}
/// Is this native method marked @CriticalNative? Then its code gets neither the environment nor the class. The mark
/// is one for the build only (visibility 0), so Java does not see it.
pub fn critical(vm: &Vm, m: MethodId) -> bool {
    let x = vm.mth(m);
    if x.access() & ACC_STATIC == 0 { return false; }
    let (Some(d), set) = member_set(vm, x.class, 1, x.didx as u32) else { return false };
    set_items(d, set).into_iter().any(|it| {
        let mut o = it as usize;
        if rd8(d.data, o) != 0 { return false; }
        o += 1;
        d.type_desc(enc_annotation(d.data, &mut o).type_idx) == b"Ldalvik/annotation/optimization/CriticalNative;"
    })
}
fn system_annot(d: &'static Dex, set: u32, desc: &[u8]) -> Option<Annot> {
    for it in set_items(d, set) {
        let mut o = it as usize;
        if rd8(d.data, o) != 2 { continue; }
        o += 1;
        let a = enc_annotation(d.data, &mut o);
        if d.type_desc(a.type_idx) == desc { return Some(a); }
    }
    None
}
fn annot_elem<'a>(d: &Dex, a: &'a Annot, name: &[u8]) -> Option<&'a Val> { a.elems.iter().find(|e| d.str(e.0) == name).map(|e| &e.1) }

/// Java value of an encoded value, given the declared type.
fn to_java(vm: &mut Vm, d: &'static Dex, v: &Val, ty: ClassId) -> Result<Ref, Trap> {
    Ok(match v {
        Val::Byte(x) => vm.box_val(b'B', *x as i32 as u32 as u64),
        Val::Short(x) => vm.box_val(b'S', *x as i32 as u32 as u64),
        Val::Char(x) => vm.box_val(b'C', *x as u64),
        Val::Int(x) => vm.box_val(b'I', *x as u32 as u64),
        Val::Long(x) => vm.box_val(b'J', *x as u64),
        Val::Float(x) => vm.box_val(b'F', x.to_bits() as u64),
        Val::Double(x) => vm.box_val(b'D', x.to_bits()),
        Val::Bool(x) => vm.box_val(b'Z', *x as u64),
        Val::Str(s) => vm.resolve_string(d, *s),
        Val::Type(t) => { let c = type_of(vm, d, d.type_desc(*t))?; vm.mirror(c) }
        Val::Enum(f) | Val::Field(f) => {
            let f = vm.resolve_field(d, *f)?;
            let t = vm.t();
            vm.ensure_init(t, f.class())?;
            vm.static_get(f) as u32
        }
        Val::Method(m) => { let m = vm.resolve_method(d, *m)?; method_obj(vm, m) }
        Val::Annotation(a) => return build_annotation(vm, d, a, (a as *const Annot as usize as u32) ^ 0x8000_0000, true),
        Val::Array(vs) => {
            let e = vm.cls(ty).elem();
            if e == NONE { return Ok(0); }
            let arr = vm.heap.new_arr(ty, vs.len() as u32);
            let k = vm.cls(e);
            for (i, x) in vs.iter().enumerate() {
                let o = to_java(vm, d, x, e)?;
                if k.prim != 0 {
                    let v = vm.unbox_to(o, k.prim).unwrap_or(0);
                    let sh = ty_shift(k.prim);
                    vm.store(arr, 8 + ((i as u32) << sh), k.prim, v);
                } else { vm.heap.aset(arr, i as u32, o); }
            }
            arr
        }
        _ => 0,
    })
}
/// Build (or fetch) the proxy for one annotation. Traps into
/// AnnotationFactory once per annotation, then answers from the cache.
fn build_annotation(vm: &mut Vm, d: &'static Dex, a: &Annot, off: u32, _nested: bool) -> Result<Ref, Trap> {
    // nested annotations have no item offset: key them by content
    let key = if off & 0x8000_0000 != 0 { (d.id as u64) << 32 | (hash_bytes(format!("{a:?}").as_bytes()) | 0x8000_0000) as u64 } else { (d.id as u64) << 32 | off as u64 };
    if let Some(g) = vm.ext.annots.get(&key) { return Ok(vm.globals[*g as usize]); }
    let t = vm.resolve_type(d, a.type_idx)?;
    let mc = vm.boot("Llibcore/reflect/AnnotationMember;");
    let mut members = Vec::new();
    for (n, v) in &a.elems {
        let name = vm.resolve_string(d, *n);
        let m = vm.in_order(t).into_iter().find(|&m| vm.mname(m) == d.str(*n));
        let m = match m { Some(m) => m, None => continue };
        let (_, rt) = signature(vm, m)?;
        let val = to_java(vm, d, v, rt)?;
        // boxed type for primitives, as AnnotationMember expects
        let bt = match vm.cls(rt).prim { 0 | b'V' => rt, p => vm.k.boxes[Vm::prim_index(p)] };
        let mo = method_obj(vm, m);
        let tm = vm.mirror(bt);
        let o = vm.heap.new_obj(mc);
        vm.set_field(o, "name", name as u64);
        vm.set_field(o, "value", val as u64);
        vm.set_field(o, "elementType", tm as u64);
        vm.set_field(o, "definingMethod", mo as u64);
        let tag = if val == 0 { b'!' } else if vm.cls(vm.heap.class_of(val)).is_array() { b'[' } else { b'*' };
        vm.set_field(o, "tag", tag as u64);
        members.push(o);
    }
    let arr = obj_array(vm, "Llibcore/reflect/AnnotationMember;", &members);
    let f = vm.boot("Llibcore/reflect/AnnotationFactory;");
    let th = vm.t();
    vm.ensure_init(th, f)?;
    vm.ensure_init(th, mc)?;
    let m = vm.method(f, "createAnnotation", "(Ljava/lang/Class;[Llibcore/reflect/AnnotationMember;)Ljava/lang/annotation/Annotation;");
    let tm = vm.mirror(t);
    Err(Trap::call(m, &[tm, arr]).then(|vm, st, r| {
        let g = vm.global(r.unwrap() as u32);
        vm.ext.annots.insert(st[0] as u64 | (st[1] as u64) << 32, g);
        Ok(0)
    }, &[key as u32, (key >> 32) as u32], 0).retry())
}
fn annotations(vm: &mut Vm, d: Option<&'static Dex>, set: u32) -> Result<Vec<Ref>, Trap> {
    let mut v = Vec::new();
    let d = match d { Some(d) => d, None => return Ok(v) };
    for it in set_items(d, set) {
        let mut o = it as usize;
        if rd8(d.data, o) != 1 { continue; } // runtime visible only
        o += 1;
        let a = enc_annotation(d.data, &mut o);
        match build_annotation(vm, d, &a, it, false) {
            Ok(r) => if r != 0 { v.push(r) },
            Err(Trap::New("Ljava/lang/NoClassDefFoundError;", _)) => {} // unknown annotation types are skipped
            Err(e) => return Err(e),
        }
    }
    Ok(v)
}
fn find_annotation(vm: &mut Vm, d: Option<&'static Dex>, set: u32, ty: Ref, build: bool) -> Result<Ref, Trap> {
    if ty == 0 { return err(NPE, "annotationClass == null"); }
    let d = match d { Some(d) => d, None => return Ok(0) };
    let want = vm.cls(vm.class_from_mirror(ty)).desc();
    for it in set_items(d, set) {
        let mut o = it as usize;
        if rd8(d.data, o) != 1 { continue; }
        o += 1;
        let mut o2 = o;
        if d.type_desc(uleb(d.data, &mut o2)) != want { continue; }
        if !build { return Ok(1); }
        let a = enc_annotation(d.data, &mut o);
        return build_annotation(vm, d, &a, it, false);
    }
    Ok(0)
}
fn string_values(vm: &mut Vm, d: Option<&'static Dex>, set: u32, desc: &[u8]) -> u64 {
    let d = match d { Some(d) => d, None => return 0 };
    if let Some(a) = system_annot(d, set, desc) {
        if let Some(Val::Array(v)) = annot_elem(d, &a, b"value") {
            let r: Vec<Ref> = v.iter().map(|x| if let Val::Str(s) = x { vm.resolve_string(d, *s) } else { 0 }).collect();
            return vm.arr_refs(vm.k.string_arr, &r) as u64;
        }
    }
    0
}
const SIG: &[u8] = b"Ldalvik/annotation/Signature;";
const INNER: &[u8] = b"Ldalvik/annotation/InnerClass;";

fn exec_set(vm: &mut Vm, a: A) -> (Option<&'static Dex>, u32) { let m = method_of(vm, a.r(0)); let x = vm.mth(m); member_set(vm, x.class, 1, x.didx as u32) }
fn field_set_(vm: &mut Vm, a: A) -> (Option<&'static Dex>, u32) { let x = field_of(vm, a.r(0)); member_set(vm, x.class(), 0, x.didx()) }
fn annot_array(vm: &mut Vm, v: &[Ref]) -> Ref { obj_array(vm, "Ljava/lang/annotation/Annotation;", v) }

fn enclosing(vm: &mut Vm, c: ClassId) -> Result<Option<ClassId>, Trap> {
    let (d, s) = class_set(vm, c);
    let d = match d { Some(d) => d, None => return Ok(None) };
    if let Some(a) = system_annot(d, s, b"Ldalvik/annotation/EnclosingClass;") {
        if let Some(Val::Type(t)) = annot_elem(d, &a, b"value") { return Ok(Some(vm.resolve_type(d, *t)?)); }
    }
    if let Some(a) = system_annot(d, s, b"Ldalvik/annotation/EnclosingMethod;") {
        if let Some(Val::Method(m)) = annot_elem(d, &a, b"value") { return Ok(Some(vm.resolve_type(d, d.method_id(*m).0)?)); }
    }
    Ok(None)
}
fn enclosing_method(vm: &mut Vm, c: ClassId, ctor: bool) -> NRes {
    let (d, s) = class_set(vm, c);
    let d = match d { Some(d) => d, None => return Ok(0) };
    if let Some(a) = system_annot(d, s, b"Ldalvik/annotation/EnclosingMethod;") {
        if let Some(Val::Method(m)) = annot_elem(d, &a, b"value") {
            let m = vm.resolve_method(d, *m)?;
            if is_ctor(vm, m) == ctor { return Ok(method_obj(vm, m) as u64); }
        }
    }
    Ok(0)
}
fn fields_of(vm: &mut Vm, c: ClassId, public: bool) -> NRes {
    let k = vm.cls(c);
    let mut v = Vec::new();
    for f in vm.fields_of(c) {
        if public && vm.faccess(f) & ACC_PUBLIC == 0 { continue; }
        v.push(field_obj(vm, f)?);
    }
    Ok(obj_array(vm, "Ljava/lang/reflect/Field;", &v) as u64)
}
fn fill_iftable(vm: &mut Vm, a: A) -> NRes {
    let r = a.r(0);
    let o = vm.k.o_class.iftable;
    if vm.heap.r32(r, o) != 0 { return Ok(0); }
    let c = vm.class_from_mirror(r);
    let ifs = vm.interfaces(c);
    if ifs.is_empty() { return Ok(0); }
    let arr = vm.heap.new_arr(vm.k.object_arr, ifs.len() as u32 * 2);
    for (i, &x) in ifs.iter().enumerate() { let m = vm.mirror(x); vm.heap.aset(arr, i as u32 * 2, m); }
    vm.heap.wref(r, o, arr);
    Ok(0)
}

// ---- proxies ----
fn proxy_call(vm: &mut Vm, a: A) -> NRes {
    let m = vm.cm;
    let x = vm.mth(m);
    let this = a.r(0);
    let arr = vm.globals[vm.ext.proxies[&x.class] as usize];
    let mo = vm.heap.aget(vm.heap.aget(arr, 0), x.at as u32 - 1);
    let sh = vm.mshorty(m);
    let mut args = 0;
    if sh.len() > 1 {
        args = vm.heap.new_arr(vm.k.object_arr, sh.len() as u32 - 1);
        let mut s = 1;
        for (i, &t) in sh[1..].iter().enumerate() {
            let v = if t == b'J' || t == b'D' { s += 2; a.j(s - 2) as u64 } else { s += 1; a.u(s - 1) as u64 };
            let b = vm.box_val(t, v);
            vm.heap.aset(args, i as u32, b);
        }
    }
    let pc = vm.boot("Ljava/lang/reflect/Proxy;");
    let h = vm.heap.r32(this, vm.field_off(pc, "h"));
    if h == 0 { return err(NPE, "proxy without handler"); }
    let ic = vm.boot("Ljava/lang/reflect/InvocationHandler;");
    let im = vm.method(ic, "invoke", "(Ljava/lang/Object;Ljava/lang/reflect/Method;[Ljava/lang/Object;)Ljava/lang/Object;");
    let t = vm.select(vm.heap.class_of(h), im);
    Err(Trap::call(t, &[h, this, mo, args]).then(proxy_done, &[m, sh[0] as u32], 0).catching())
}
fn proxy_done(vm: &mut Vm, st: &[u32], r: Result<u64, Ref>) -> NRes {
    match r {
        Ok(v) => {
            let t = st[1] as u8;
            match t {
                b'V' => Ok(0),
                b'L' => {
                    let (_, rt) = signature(vm, st[0])?;
                    let o = v as u32;
                    if o != 0 { let c = vm.heap.class_of(o); if !vm.instance_of(c, rt) { return err("Ljava/lang/ClassCastException;", format!("{} cannot be cast to {}", vm.cls(c).name(), vm.cls(rt).name())); } }
                    Ok(v)
                }
                _ => match vm.unbox_to(v as u32, t) { Some(x) => Ok(x), None => if v == 0 { err(NPE, "proxy returned null for a primitive") } else { err("Ljava/lang/ClassCastException;", "proxy result") } },
            }
        }
        Err(e) => {
            let c = vm.heap.class_of(e);
            let (re, er) = (vm.boot("Ljava/lang/RuntimeException;"), vm.boot("Ljava/lang/Error;"));
            if vm.instance_of(c, re) || vm.instance_of(c, er) { return Err(Trap::Throw(e)); }
            let x = vm.mth(st[0]);
            let arr = vm.globals[vm.ext.proxies[&x.class] as usize];
            let ts = vm.heap.aget(vm.heap.aget(arr, 1), x.at as u32 - 1);
            for i in 0..if ts == 0 { 0 } else { vm.heap.len(ts) } {
                let t = vm.class_from_mirror(vm.heap.aget(ts, i));
                if vm.instance_of(c, t) { return Err(Trap::Throw(e)); }
            }
            let uc = vm.boot("Ljava/lang/reflect/UndeclaredThrowableException;");
            let o = vm.heap.new_obj(uc);
            let m = vm.method(uc, "<init>", "(Ljava/lang/Throwable;)V");
            Err(Trap::call(m, &[o, e]).then(|_, st, _| Err(Trap::Throw(st[0])), &[o], 1))
        }
    }
}
/// Make a class whose methods all run `f`.
pub fn synth_class(vm: &mut Vm, desc: &'static [u8], sup: ClassId, ifs: &[ClassId], loader: u32, ms: &[MethodId], ctor: Option<MethodId>, f: NativeFn) -> ClassId {
    let c = vm.new_class(desc, NONE, NONE, loader, false);
    vm.nats.fns.push(f);
    let nat = vm.nats.fns.len() as u32;
    let k = vm.cls(c);
    let s = vm.cls(sup);
    k.set_access(ACC_PUBLIC | ACC_FINAL | 0x1000);
    k.sup = sup;
    k.pad = s.pad;
    k.flags = s.flags & (CF_FINALIZABLE | CF_REF);
    let l = vm.heap.layouts[sup as usize];
    vm.heap.layouts.put(c as usize, l);
    let mut all: Vec<ClassId> = vm.interfaces(sup).to_vec();
    for &i in ifs { for &j in vm.interfaces(i).iter().chain(std::iter::once(&i)) { if !all.contains(&j) { all.push(j); } } }
    vm.set_interfaces(c, &all, ifs);
    vm.places_for(c, ctor.is_some() as u32 + ms.len() as u32);
    if let Some(m) = ctor {
        let x = vm.mth(m);
        // what `nat` says may be about the code of the other one
        let (nat, flags) = if x.flags & MF_REC != 0 { (0, x.flags & !(MF_REC | MF_CODE)) } else { (x.nat, x.flags & !MF_CODE) };
        vm.put_method(c, 0, Method { nat, flags, ..*x }.with_access(x.access() & !(ACC_PROTECTED | ACC_PRIVATE) | ACC_PUBLIC), vm.sig(m));
        k.nd = 1;
    }
    for (i, &m) in ms.iter().enumerate() {
        let x = vm.mth(m);
        vm.overrides(sup, vm.sig(m), c);
        vm.put_method(c, k.nd as u32 + i as u32, Method { code: 0, nat, flags: (x.flags & (MF_WIDE_RET | MF_REF_RET | MF_VOID)) | MF_OVERRIDE | MF_CHECKED, ..*x }.with_access(ACC_PUBLIC | ACC_FINAL), vm.sig(m));
    }
    k.status = Status::Initialized;
    vm.alias_class(c, loader);
    c
}

pub fn register(n: &mut Nats) {
    n.class("Ljava/lang/Class;");
    n.n("getNameNative", |vm, a| { let s = vm.cls(rcls(vm, a)).name(); let s = prim_name(&s).unwrap_or(s); let r = vm.str_new(&s); let r = vm.intern(r); Ok(r as u64) });
    n.n("getPrimitiveClass", |vm, a| {
        let s = vm.str_get(a.r(0));
        let i = ["boolean", "byte", "char", "short", "int", "long", "float", "double", "void"].iter().position(|p| *p == s);
        match i { Some(i) => Ok(vm.mirror(vm.k.prims[i]) as u64), None => err("Ljava/lang/ClassNotFoundException;", s) }
    });
    n.n("isAssignableFrom", |vm, a| {
        if a.r(1) == 0 { return err(NPE, "cls"); }
        let (t, s) = (rcls(vm, a), vm.class_from_mirror(a.r(1)));
        if vm.cls(t).prim != 0 || vm.cls(s).prim != 0 { return Ok((t == s) as u64); }
        Ok(vm.instance_of(s, t) as u64)
    });
    n.n("isInstance", |vm, a| { if a.r(1) == 0 { return Ok(0); } let t = rcls(vm, a); let c = vm.heap.class_of(a.r(1)); Ok(vm.instance_of(c, t) as u64) });
    n.n("getInterfacesInternal", |vm, a| { let v = vm.declared(rcls(vm, a)).to_vec(); if v.is_empty() { return Ok(0); } Ok(class_array(vm, &v) as u64) });
    for h in ["getPublicMethodsInternal", "getPublicFieldsRecursive", "findInterfaceMethod", "getPublicMethodRecursive"] { n.hook(h, fill_iftable); }
    n.n("getDeclaredMethodsUnchecked", |vm, a| {
        let mut v = Vec::new();
        for m in vm.in_order(rcls(vm, a)) {
            let x = vm.mth(m);
            if x.flags & MF_CTOR != 0 || (a.z(1) && x.access() & ACC_PUBLIC == 0) { continue; }
            v.push(method_obj(vm, m));
        }
        Ok(obj_array(vm, "Ljava/lang/reflect/Method;", &v) as u64)
    });
    n.n("getDeclaredConstructorsInternal", |vm, a| {
        let k = vm.cls(rcls(vm, a));
        let mut v = Vec::new();
        for m in vm.in_order(rcls(vm, a)).into_iter().take(k.nd as usize) {
            let x = vm.mth(m);
            if x.flags & MF_CTOR == 0 || x.access() & ACC_STATIC != 0 || (a.z(1) && x.access() & ACC_PUBLIC == 0) { continue; }
            v.push(method_obj(vm, m));
        }
        Ok(obj_array(vm, "Ljava/lang/reflect/Constructor;", &v) as u64)
    });
    n.n("getDeclaredConstructorInternal", |vm, a| {
        let k = vm.cls(rcls(vm, a));
        for m in vm.in_order(rcls(vm, a)).into_iter().take(k.nd as usize) {
            let x = vm.mth(m);
            if x.flags & MF_CTOR == 0 || x.access() & ACC_STATIC != 0 { continue; }
            if params_match(vm, m, a.r(1))? { return Ok(method_obj(vm, m) as u64); }
        }
        Ok(0)
    });
    n.n("getDeclaredMethodInternal", |vm, a| {
        if a.r(1) == 0 { return err(NPE, "name == null"); }
        let name = vm.str_get(a.r(1));
        let k = vm.cls(rcls(vm, a));
        let mut best = NONE;
        // prefer virtual methods, then non-synthetic ones, like ART
        let mut all = vm.in_order(rcls(vm, a));
        all.rotate_left(k.nd as usize);
        for m in all {
            let x = vm.mth(m);
            if x.flags & MF_CTOR != 0 || vm.mname(m) != name.as_bytes() || !params_match(vm, m, a.r(2))? { continue; }
            if x.access() & 0x1000 == 0 { return Ok(method_obj(vm, m) as u64); }
            if best == NONE { best = m; }
        }
        Ok(if best == NONE { 0 } else { method_obj(vm, best) as u64 })
    });
    n.n("getDeclaredFieldsUnchecked", |vm, a| fields_of(vm, rcls(vm, a), a.z(1)));
    n.n("getDeclaredFields", |vm, a| fields_of(vm, rcls(vm, a), false));
    n.n("getPublicDeclaredFields", |vm, a| fields_of(vm, rcls(vm, a), true));
    n.n("getDeclaredField", |vm, a| {
        if a.r(1) == 0 { return err(NPE, "name == null"); }
        let s = vm.str_get(a.r(1));
        let k = vm.cls(rcls(vm, a));
        if k.nf != 0 {
            let d = vm.dex(k.dex());
            if let Some((i, _)) = vm.own_field(k, |x| d.str(d.field_id(x).2) == s.as_bytes()) { let f = vm.field_at(rcls(vm, a), i); return Ok(field_obj(vm, f)? as u64); }
        }
        err("Ljava/lang/NoSuchFieldException;", format!("No field {} in class {}", s, k.name()))
    });
    n.n("getPublicFieldRecursive", |vm, a| {
        let s = vm.str_get(a.r(1));
        match vm.find_field(rcls(vm, a), s.as_bytes(), None) { Some(f) if vm.faccess(f) & ACC_PUBLIC != 0 => Ok(field_obj(vm, f)? as u64), _ => Ok(0) }
    });
    n.n("getEnclosingClass", |vm, a| Ok(match enclosing(vm, rcls(vm, a))? { Some(c) => vm.mirror(c) as u64, None => 0 }));
    n.n("getDeclaringClass", |vm, a| {
        let c = rcls(vm, a);
        let (d, s) = class_set(vm, c);
        let d = match d { Some(d) => d, None => return Ok(0) };
        if let Some(x) = system_annot(d, s, b"Ldalvik/annotation/EnclosingClass;") {
            if let Some(Val::Type(t)) = annot_elem(d, &x, b"value") {
                let i = system_annot(d, s, INNER);
                if i.as_ref().map_or(false, |i| matches!(annot_elem(d, i, b"name"), Some(Val::Null))) { return Ok(0); }
                let c = vm.resolve_type(d, *t)?;
                return Ok(vm.mirror(c) as u64);
            }
        }
        Ok(0)
    });
    n.n("getEnclosingConstructorNative", |vm, a| enclosing_method(vm, rcls(vm, a), true));
    n.n("getEnclosingMethodNative", |vm, a| enclosing_method(vm, rcls(vm, a), false));
    n.n("getInnerClassFlags", |vm, a| {
        let (d, s) = class_set(vm, rcls(vm, a));
        if let Some(d) = d { if let Some(x) = system_annot(d, s, INNER) { if let Some(Val::Int(f)) = annot_elem(d, &x, b"accessFlags") { return Ok(*f as u32 as u64); } } }
        Ok(a.u(1) as u64)
    });
    n.n("getInnerClassName", |vm, a| {
        let (d, s) = class_set(vm, rcls(vm, a));
        if let Some(d) = d { if let Some(x) = system_annot(d, s, INNER) { if let Some(Val::Str(f)) = annot_elem(d, &x, b"name") { return Ok(vm.resolve_string(d, *f) as u64); } } }
        Ok(0)
    });
    n.n("isAnonymousClass", |vm, a| {
        let (d, s) = class_set(vm, rcls(vm, a));
        if let Some(d) = d { if let Some(x) = system_annot(d, s, INNER) { return Ok(matches!(annot_elem(d, &x, b"name"), Some(Val::Null)) as u64); } }
        Ok(0)
    });
    n.n("getDeclaredClasses", |vm, a| {
        let (d, s) = class_set(vm, rcls(vm, a));
        let mut v = Vec::new();
        if let Some(d) = d { if let Some(x) = system_annot(d, s, b"Ldalvik/annotation/MemberClasses;") { if let Some(Val::Array(ts)) = annot_elem(d, &x, b"value") { for t in ts { if let Val::Type(t) = t { v.push(vm.resolve_type(d, *t)?); } } } } }
        Ok(class_array(vm, &v) as u64)
    });
    n.n("getSignatureAnnotation", |vm, a| { let (d, s) = class_set(vm, rcls(vm, a)); Ok(string_values(vm, d, s, SIG)) });
    n.n("getDeclaredAnnotation", |vm, a| { let (d, s) = class_set(vm, rcls(vm, a)); Ok(find_annotation(vm, d, s, a.r(1), true)? as u64) });
    n.n("isDeclaredAnnotationPresent", |vm, a| { let (d, s) = class_set(vm, rcls(vm, a)); Ok(find_annotation(vm, d, s, a.r(1), false)? as u64) });
    n.n("getDeclaredAnnotations", |vm, a| { let (d, s) = class_set(vm, rcls(vm, a)); let v = annotations(vm, d, s)?; Ok(annot_array(vm, &v) as u64) });
    n.n("newInstance", |vm, a| {
        let c = rcls(vm, a);
        let k = vm.cls(c);
        if k.access() & (ACC_ABSTRACT | ACC_INTERFACE) != 0 || k.prim != 0 || k.is_array() { return err("Ljava/lang/InstantiationException;", format!("{} cannot be instantiated", k.name())); }
        let t = vm.t();
        vm.ensure_init(t, c)?;
        if c == vm.k.string { return Ok(vm.str_latin1(b"") as u64); }
        let m = match vm.find_method_sig(c, Vm::sig_of("<init>", "()V")) { Some(m) => m, None => return err("Ljava/lang/InstantiationException;", format!("{} has no zero argument constructor", k.name())) };
        let o = vm.heap.new_obj(c);
        if k.flags & (CF_FINALIZABLE | CF_FINREF) == CF_FINALIZABLE { add_finalizer(vm, o); }
        Err(Trap::call(m, &[o]).then(|_, st, _| Ok(st[0] as u64), &[o], 1))
    });

    n.class("Ljava/lang/reflect/Executable;");
    n.n("getMethodNameInternal", |vm, a| { let m = method_of(vm, a.r(0)); let r = vm.str_mutf8(vm.mname(m)); Ok(vm.intern(r) as u64) });
    n.n("getMethodReturnTypeInternal", |vm, a| { let m = method_of(vm, a.r(0)); let (_, r) = signature(vm, m)?; Ok(vm.mirror(r) as u64) });
    n.n("getParameterTypesInternal", |vm, a| { let m = method_of(vm, a.r(0)); let (p, _) = signature(vm, m)?; if p.is_empty() { return Ok(0); } Ok(class_array(vm, &p) as u64) });
    n.n("getParameterCountInternal", |vm, a| { let m = method_of(vm, a.r(0)); Ok(vm.mshorty(m).len() as u64 - 1) });
    n.n("compareMethodParametersInternal", |vm, a| {
        let (x, y) = (method_of(vm, a.r(0)), method_of(vm, a.r(1)));
        let (x, y) = (vm.mdesc(x), vm.mdesc(y));
        let cut = |v: &Vec<u8>| v[..v.iter().position(|&c| c == b')').unwrap()].to_vec();
        Ok(cut(&x).cmp(&cut(&y)) as i32 as u32 as u64)
    });
    n.n("getAnnotationNative", |vm, a| { let (d, s) = exec_set(vm, a); Ok(find_annotation(vm, d, s, a.r(1), true)? as u64) });
    n.n("isAnnotationPresentNative", |vm, a| { let (d, s) = exec_set(vm, a); Ok(find_annotation(vm, d, s, a.r(1), false)? as u64) });
    n.n("getDeclaredAnnotationsNative", |vm, a| { let (d, s) = exec_set(vm, a); let v = annotations(vm, d, s)?; Ok(annot_array(vm, &v) as u64) });
    n.n("getSignatureAnnotation", |vm, a| { let (d, s) = exec_set(vm, a); Ok(string_values(vm, d, s, SIG)) });
    n.n("getParameterAnnotationsNative", |vm, a| {
        let m = method_of(vm, a.r(0));
        let x = vm.mth(m);
        let n = vm.mshorty(m).len() as u32 - 1;
        let (d, l) = member_set(vm, x.class, 2, x.didx as u32);
        let mut out = Vec::new();
        let have = if l == 0 { 0 } else { rd32(d.unwrap().data, l as usize) };
        for i in 0..n {
            let v = if i < have { let s = rd32(d.unwrap().data, l as usize + 4 + i as usize * 4); annotations(vm, d, s)? } else { vec![] };
            out.push(annot_array(vm, &v));
        }
        if l == 0 { return Ok(0); }
        let c = vm.boot("Ljava/lang/annotation/Annotation;");
        let c = vm.array_of(c);
        let c = vm.array_of(c);
        Ok(vm.arr_refs(c, &out) as u64)
    });
    n.n("getParameters0", |_, _| Ok(0));

    n.class("Ljava/lang/reflect/Method;");
    n.n("invoke", method_invoke);
    n.n("getExceptionTypes", throws);
    n.n("getDefaultValue", |vm, a| {
        let m = method_of(vm, a.r(0));
        let x = vm.mth(m);
        let (d, s) = class_set(vm, x.class);
        let d = match d { Some(d) => d, None => return Ok(0) };
        if let Some(an) = system_annot(d, s, b"Ldalvik/annotation/AnnotationDefault;") {
            if let Some(Val::Annotation(v)) = annot_elem(d, &an, b"value") {
                if let Some(v) = annot_elem(d, v, vm.mname(m)) { let (_, rt) = signature(vm, m)?; return Ok(to_java(vm, d, v, rt)? as u64); }
            }
        }
        Ok(0)
    });
    n.class("Ljava/lang/reflect/Constructor;");
    n.n("newInstance0", new_instance);
    n.n("getExceptionTypes", throws);
    n.n("newInstanceFromSerialization", |vm, a| {
        // run the constructor of a superclass on an instance of the subclass
        let (cc, ac) = (vm.class_from_mirror(a.r(0)), vm.class_from_mirror(a.r(1)));
        let t = vm.t();
        vm.ensure_init(t, ac)?;
        let m = vm.method(cc, "<init>", "()V");
        let o = vm.heap.new_obj(ac);
        Err(Trap::call(m, &[o]).then(|_, st, _| Ok(st[0] as u64), &[o], 1))
    });

    n.class("Ljava/lang/reflect/Field;");
    n.n("getNameInternal", |vm, a| { let f = field_of(vm, a.r(0)); let r = vm.str_mutf8(vm.fname(f)); Ok(vm.intern(r) as u64) });
    n.n("getArtField", |vm, a| Ok(field_of(vm, a.r(0)).raw()));
    n.n("get", |vm, a| { let (f, o) = field_target(vm, a)?; let v = fget(vm, f, o); Ok(vm.box_val(f.ty(), v) as u64) });
    n.n("set", |vm, a| {
        let (f, o) = field_target(vm, a)?;
        let ty = f.ty();
        let v = a.r(2);
        if ty == b'L' || ty == b'[' {
            if v != 0 { let t = field_type(vm, f)?; let c = vm.heap.class_of(v); if !vm.instance_of(c, t) { return err(IAE, format!("field {} has type {}, got {}", String::from_utf8_lossy(vm.fname(f)), vm.cls(t).name(), vm.cls(c).name())); } }
            fset(vm, f, o, v as u64);
            return Ok(0);
        }
        match vm.unbox_to(v, ty) { Some(x) => { fset(vm, f, o, x); Ok(0) } None => if v == 0 { err(NPE, "null value for a primitive field") } else { err(IAE, "wrong type for a primitive field") } }
    });
    n.n("getInt", |vm, a| field_get_as(vm, a, b'I'));
    n.n("getLong", |vm, a| field_get_as(vm, a, b'J'));
    n.n("getBoolean", |vm, a| field_get_as(vm, a, b'Z'));
    n.n("getByte", |vm, a| field_get_as(vm, a, b'B'));
    n.n("getChar", |vm, a| field_get_as(vm, a, b'C'));
    n.n("getShort", |vm, a| field_get_as(vm, a, b'S'));
    n.n("getFloat", |vm, a| field_get_as(vm, a, b'F'));
    n.n("getDouble", |vm, a| field_get_as(vm, a, b'D'));
    n.n("setInt", |vm, a| field_set_as(vm, a, b'I', a.u(2) as u64));
    n.n("setLong", |vm, a| field_set_as(vm, a, b'J', a.j(2) as u64));
    n.n("setBoolean", |vm, a| field_set_as(vm, a, b'Z', a.u(2) as u64));
    n.n("setByte", |vm, a| field_set_as(vm, a, b'B', a.u(2) as u64));
    n.n("setChar", |vm, a| field_set_as(vm, a, b'C', a.u(2) as u64));
    n.n("setShort", |vm, a| field_set_as(vm, a, b'S', a.u(2) as u64));
    n.n("setFloat", |vm, a| field_set_as(vm, a, b'F', a.u(2) as u64));
    n.n("setDouble", |vm, a| field_set_as(vm, a, b'D', a.j(2) as u64));
    n.n("getAnnotationNative", |vm, a| { let (d, s) = field_set_(vm, a); Ok(find_annotation(vm, d, s, a.r(1), true)? as u64) });
    n.n("isAnnotationPresentNative", |vm, a| { let (d, s) = field_set_(vm, a); Ok(find_annotation(vm, d, s, a.r(1), false)? as u64) });
    n.n("getDeclaredAnnotations", |vm, a| { let (d, s) = field_set_(vm, a); let v = annotations(vm, d, s)?; Ok(annot_array(vm, &v) as u64) });
    n.n("getSignatureAnnotation", |vm, a| { let (d, s) = field_set_(vm, a); Ok(string_values(vm, d, s, SIG)) });

    n.class("Ljava/lang/reflect/Parameter;");
    n.n("getAnnotationNative", |vm, a| {
        let m = method_of(vm, a.r(0));
        let x = vm.mth(m);
        let (d, l) = member_set(vm, x.class, 2, x.didx as u32);
        if l == 0 || a.u(1) >= rd32(d.unwrap().data, l as usize) { return Ok(0); }
        let s = rd32(d.unwrap().data, l as usize + 4 + a.u(1) as usize * 4);
        Ok(find_annotation(vm, d, s, a.r(2), true)? as u64)
    });
    n.class("Ljava/lang/reflect/Array;");
    n.n("createObjectArray", |vm, a| { let c = vm.class_from_mirror(a.r(0)); if a.i(1) < 0 { return err("Ljava/lang/NegativeArraySizeException;", a.i(1).to_string()); } let c = vm.array_of(c); Ok(vm.new_array(c, a.u(1))? as u64) });
    n.n("createMultiArray", |vm, a| {
        let c = vm.class_from_mirror(a.r(0));
        let n = vm.heap.len(a.r(1));
        let dims: Vec<i32> = (0..n).map(|i| vm.heap.r32(a.r(1), 8 + i * 4) as i32).collect();
        if let Some(d) = dims.iter().find(|d| **d < 0) { return err("Ljava/lang/NegativeArraySizeException;", d.to_string()); }
        let mut t = c;
        for _ in 0..n { t = vm.array_of(t); }
        fn mk(vm: &mut Vm, t: ClassId, d: &[i32]) -> Ref {
            // the parts are not held by anybody yet: no collection in between
            if !vm.heap.fits(t, d[0] as u32) { return 0; }
            let r = vm.heap.new_arr(t, d[0] as u32);
            if d.len() > 1 { let e = vm.cls(t).elem(); for i in 0..d[0] as u32 { let x = mk(vm, e, &d[1..]); if x == 0 { return 0; } vm.heap.aset(r, i, x); } }
            r
        }
        vm.make_room(t, dims[0] as u32)?;
        match mk(vm, t, &dims) { 0 => err("Ljava/lang/OutOfMemoryError;", format!("Failed to allocate an array of {dims:?}")), r => Ok(r as u64) }
    });

    n.class("Ljava/lang/reflect/Proxy;");
    n.n("generateProxy", |vm, a| {
        let name = vm.str_get(a.r(0));
        let l = loader_id(vm, a.r(2));
        let desc: &'static [u8] = Box::leak(format!("L{};", name.replace('.', "/")).into_bytes().into_boxed_slice());
        let ifs: Vec<ClassId> = (0..vm.heap.len(a.r(1))).map(|i| vm.class_from_mirror(vm.heap.aget(a.r(1), i))).collect();
        let mut ms = Vec::new();
        for i in 0..vm.heap.len(a.r(3)) { let m = method_of(vm, vm.heap.aget(a.r(3), i)); ms.push(m); }
        let pc = vm.boot("Ljava/lang/reflect/Proxy;");
        let ctor = vm.find_method_sig(pc, Vm::sig_of("<init>", "(Ljava/lang/reflect/InvocationHandler;)V"));
        let c = synth_class(vm, desc, pc, &ifs, l, &ms, ctor, proxy_call);
        vm.cls(c).flags |= CF_PROXY;
        let hold = vm.arr_refs(vm.k.object_arr, &[a.r(3), a.r(4)]);
        let g = vm.global(hold);
        vm.ext.proxies.insert(c, g);
        Ok(vm.mirror(c) as u64)
    });
}
fn throws(vm: &mut Vm, a: A) -> NRes {
    let (d, s) = exec_set(vm, a);
    let mut v = Vec::new();
    if let Some(d) = d { if let Some(x) = system_annot(d, s, b"Ldalvik/annotation/Throws;") { if let Some(Val::Array(ts)) = annot_elem(d, &x, b"value") { for t in ts { if let Val::Type(t) = t { v.push(vm.resolve_type(d, *t)?); } } } } }
    Ok(class_array(vm, &v) as u64)
}
fn prim_name(s: &str) -> Option<String> {
    Some(match s { "Z" => "boolean", "B" => "byte", "C" => "char", "S" => "short", "I" => "int", "J" => "long", "F" => "float", "D" => "double", "V" => "void", _ => return None }.into())
}
