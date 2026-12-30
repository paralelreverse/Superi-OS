// Some texts follow Android (Apache-2.0), see NOTICE
//! What tools of developers want to know about the Java heap: how many objects of a class there are (StrictMode), which ones, and all of it in a file (Debug.dumpHprofData, LeakCanary).
use super::lang::err;
use crate::class::*;
use crate::heap::*;
use crate::vm::*;
use std::collections::HashMap;

/// Only what lives is counted, so everything has to be looked at first. False: that is going to happen now, and the native method is called again behind it.
fn settled(vm: &mut Vm) -> bool {
    let h = &mut vm.heap;
    if h.looked.is_some_and(|k| h.full_gcs > k) { h.looked = None; return true; }
    h.looked = Some(h.full_gcs);
    (h.row, h.want, h.gc_request) = (u32::MAX / 2, 3, true);
    false
}
/// The objects in a region, right behind such a collection
fn region(h: &Heap, i: u32) -> Vec<(Ref, ClassId)> {
    let r = &h.regions[i as usize];
    let (mut o, end, mut l) = (i << RSHIFT, (i << RSHIFT) + r.top, vec![]);
    if r.kind == R_LARGE { return vec![(o, h.class_of(o))]; }
    if !matches!(r.kind, R_YOUNG | R_OLD) { return l; }
    while o < end { let c = h.class_of(o); if c != h.filler && c != h.filler4 { l.push((o, c)); } o += h.full_size(o); }
    l
}
fn of(vm: &mut Vm, want: &[ClassId], sub: bool) -> Vec<Vec<Ref>> {
    let l: Vec<(Ref, ClassId)> = (0..vm.heap.regions.len() as u32).flat_map(|i| region(&vm.heap, i)).collect();
    want.iter().map(|w| { let mut same = HashMap::new(); l.iter().filter(|(_, c)| *c == *w || sub && *same.entry(*c).or_insert_with(|| vm.instance_of(*c, *w))).map(|x| x.0).collect() }).collect()
}
fn wanted(vm: &Vm, a: Ref) -> Vec<ClassId> { (0..vm.heap.len(a)).map(|i| vm.heap.aget(a, i)).map(|m| if m == 0 { NONE } else { vm.class_from_mirror(m) }).collect() }

pub fn register(n: &mut Nats) {
    n.class("Ldalvik/system/VMDebug;");
    n.n("countInstancesOfClass", |vm, a| {
        if a.r(0) == 0 { return Ok(0); }
        if !settled(vm) { return Err(Trap::Yield); }
        let c = vm.class_from_mirror(a.r(0));
        Ok(of(vm, &[c], a.z(1))[0].len() as u64)
    });
    n.n("countInstancesOfClasses", |vm, a| {
        if a.r(0) == 0 { return Ok(0); }
        if !settled(vm) { return Err(Trap::Yield); }
        let w = wanted(vm, a.r(0));
        let l = of(vm, &w, a.z(1));
        let c = vm.boot("[J");
        let r = vm.heap.new_arr(c, l.len() as u32);
        for (i, x) in l.iter().enumerate() { vm.heap.w64(r, 8 + i as u32 * 8, x.len() as u64); }
        Ok(r as u64)
    });
    n.n("getInstancesOfClasses", |vm, a| {
        if a.r(0) == 0 { return Ok(0); }
        if !settled(vm) { return Err(Trap::Yield); }
        let w = wanted(vm, a.r(0));
        let l = of(vm, &w, a.z(1));
        let (one, two) = (vm.boot("[Ljava/lang/Object;"), vm.boot("[[Ljava/lang/Object;"));
        let r = vm.heap.new_arr(two, l.len() as u32);
        for (i, x) in l.iter().enumerate() { let q = vm.heap.new_arr(one, x.len() as u32); for (k, o) in x.iter().enumerate() { vm.heap.aset(q, k as u32, *o); } vm.heap.aset(r, i as u32, q); }
        Ok(r as u64)
    });
    n.n("dumpHprofData(Ljava/lang/String;I)V", |vm, a| {
        if !settled(vm) { return Err(Trap::Yield); }
        let name = if a.r(0) == 0 { String::new() } else { vm.str_get(a.r(0)) };
        // a number of a file goes before a name
        let fd = if a.i(1) >= 0 { a.i(1) } else { match crate::a64::proc::open_path(vm, &name, 0o1101, 0o600) { Ok(fd) => fd, Err(e) => return err("Ljava/lang/RuntimeException;", format!("Couldn't dump heap; writing \"{name}\" failed: error {e}")) } };
        let r = Dump { vm: &mut *vm, fd, b: vec![], names: HashMap::new(), body: 0, bad: 0 }.write();
        if a.i(1) < 0 { let _ = vm.ext.files.close(fd); }
        if r == 0 { Ok(0) } else { err("Ljava/lang/RuntimeException;", format!("Couldn't dump heap; writing \"{name}\" failed: error {r}")) }
    });
}

/// The format of hprof as ART writes it: numbers of four bytes for objects, the largest digit first
struct Dump<'a> { vm: &'a mut Vm, fd: i32, b: Vec<u8>, names: HashMap<Vec<u8>, u32>, /* where the part of the heap that is being written begins, if there is one */ body: usize, bad: i32 }
/// The number of a class that has no java.lang.Class object, and that of the letters of a string, which lie in the string itself here
const NO_MIRROR: u32 = 1 << 31;
const LETTERS: u32 = 1 << 30;
const PART: usize = 256 << 10;
fn kind(t: u8) -> u8 { match t { b'Z' => 4, b'C' => 5, b'F' => 6, b'D' => 7, b'B' => 8, b'S' => 9, b'I' => 10, b'J' => 11, _ => 2 } }
impl Dump<'_> {
    fn u1(&mut self, v: u8) { self.b.push(v); }
    fn u2(&mut self, v: usize) { self.b.extend_from_slice(&(v as u16).to_be_bytes()); }
    fn u4(&mut self, v: u32) { self.b.extend_from_slice(&v.to_be_bytes()); }
    fn value(&mut self, t: u8, v: u64) { match ty_size(t) { 1 => self.u1(v as u8), 2 => self.u2(v as u16 as usize), 8 => self.b.extend_from_slice(&v.to_be_bytes()), _ => self.u4(v as u32) } }
    fn flush(&mut self) { let mut k = 0; while k < self.b.len() && self.bad == 0 { match self.vm.ext.files.write(self.fd, &self.b[k..], None) { Ok(n) if n > 0 => k += n, Ok(_) => self.bad = 28, Err(e) => self.bad = e } } self.b.clear(); }
    /// The number of a name, which is written when it comes for the first time: not in the middle of a part of the heap
    fn name(&mut self, s: &[u8]) -> u32 {
        if let Some(n) = self.names.get(s) { return *n; }
        let n = self.names.len() as u32 + 1;
        self.names.insert(s.to_vec(), n);
        self.u1(1); self.u4(0); self.u4(s.len() as u32 + 4); self.u4(n); self.b.extend_from_slice(s);
        n
    }
    fn part(&mut self) { self.flush(); self.u1(0x1c); self.u4(0); self.body = self.b.len(); self.u4(0); }
    fn close(&mut self) { let n = (self.b.len() - self.body - 4) as u32; self.b[self.body..self.body + 4].copy_from_slice(&n.to_be_bytes()); self.flush(); }
    fn next(&mut self) { if self.b.len() > PART { self.close(); self.part(); } }
    fn class(&self, c: ClassId) -> u32 { if c == NONE { return 0; } let m = *self.vm.mirrors.get(c); if m != 0 { m } else { NO_MIRROR | c } }
    fn write(mut self) -> i32 {
        let live: Vec<ClassId> = (0..self.vm.classes.len() as u32).filter(|c| !self.vm.cls(*c).desc().is_empty() && *c != self.vm.heap.filler && *c != self.vm.heap.filler4).collect();
        self.b.extend_from_slice(b"JAVA PROFILE 1.0.3\0");
        self.u4(4);
        let ms = self.vm.host.wall_ms();
        self.b.extend_from_slice(&ms.to_be_bytes());
        // names first: of classes, with dots, and of their fields
        let mut fields: HashMap<ClassId, Vec<(Field, u32)>> = HashMap::new();
        for (i, c) in live.iter().enumerate() {
            let k = self.vm.cls(*c);
            let n = if k.is_array() { String::from_utf8_lossy(k.desc()).replace('/', ".") } else { k.name() };
            let n = self.name(n.as_bytes());
            // (what java.lang.Object has in Android is the head of an object, and here that is not a field)
            let l = if k.sup == NONE { vec![] } else { self.vm.fields_of(*c) };
            let l = l.into_iter().map(|f| { let s = self.vm.fname(f); (f, self.name(s)) }).collect::<Vec<_>>();
            if !l.is_empty() { fields.insert(*c, l); }
            let id = self.class(*c);
            self.u1(2); self.u4(0); self.u4(16); self.u4(i as u32 + 1); self.u4(id); self.u4(0); self.u4(n);
            if self.b.len() > PART { self.flush(); }
        }
        let (value, app) = (self.name(b"value"), self.name(b"app"));
        self.u1(5); self.u4(0); self.u4(12); self.u4(0); self.u4(0); self.u4(0);
        // what holds everything else
        self.part();
        self.u1(0xfe); self.u4(b'A' as u32); self.u4(app);
        for c in &live { let id = self.class(*c); self.u1(5); self.u4(id); self.next(); }
        let mut held: Vec<Ref> = vec![];
        self.vm.few_roots(&mut |r| held.push(*r));
        crate::ext_roots(self.vm, true, &mut |r| held.push(*r));
        held.extend(self.vm.globals.iter());
        for r in held { if r != 0 { self.u1(1); self.u4(r); self.u4(r); self.next(); } }
        for i in 1..self.vm.threads.len() {
            let mut l: Vec<Ref> = vec![];
            self.vm.thread_roots(i, true, &mut |r| l.push(*r));
            let Some(peer) = l.first().copied().filter(|p| *p != 0) else { continue };
            self.u1(8); self.u4(peer); self.u4(i as u32); self.u4(0);
            for r in &l[1..] { if *r != 0 { self.u1(3); self.u4(*r); self.u4(i as u32); self.u4(0); self.next(); } }
        }
        let (string, class) = (self.vm.boot("Ljava/lang/String;"), self.vm.k.class);
        for c in &live {
            let (id, sup) = (self.class(*c), self.class(self.vm.cls(*c).sup));
            let loader = self.vm.loaders.get(self.vm.cls(*c).loader() as usize).map_or(0, |l| l.obj);
            let none = vec![];
            let l = fields.get(c).unwrap_or(&none);
            let size = if self.vm.cls(*c).is_array() || self.vm.cls(*c).prim != 0 { 0 } else { self.vm.heap.layouts[*c as usize].size };
            self.u1(0x20); self.u4(id); self.u4(0); self.u4(sup); self.u4(loader);
            for _ in 0..4 { self.u4(0); }
            self.u4(size); self.u2(0);
            let placed = self.vm.cls(*c).placed();
            let st = l.iter().filter(|f| f.0.is_static() && placed);
            self.u2(st.clone().count());
            for (f, n) in st { let v = self.vm.static_get(*f); self.u4(*n); self.u1(kind(f.ty())); self.value(f.ty(), v); }
            let own = l.iter().filter(|f| !f.0.is_static());
            self.u2(own.clone().count() + (*c == string) as usize);
            for (f, n) in own { self.u4(*n); self.u1(kind(f.ty())); }
            if *c == string { self.u4(value); self.u1(2); }
            self.next();
        }
        // (the values of an object: its own class first, then those above it)
        let mut plans: HashMap<ClassId, Vec<Field>> = HashMap::new();
        for i in 0..self.vm.heap.regions.len() as u32 {
            for (o, c) in region(&self.vm.heap, i) {
                let k = self.vm.cls(c);
                if c == class { continue; }
                if k.is_array() {
                    let (n, e) = (self.vm.heap.len(o), self.vm.cls(k.elem()).prim);
                    let id = self.class(c);
                    if e == 0 { self.u1(0x22); self.u4(o); self.u4(0); self.u4(n); self.u4(id); for j in 0..n { let v = self.vm.heap.aget(o, j); self.u4(v); } } else {
                        self.u1(0x23); self.u4(o); self.u4(0); self.u4(n); self.u1(kind(e));
                        let s = ty_size(e);
                        for j in 0..n { let v = self.vm.load(o, 8 + j * s, e); self.value(e, v); }
                    }
                } else {
                    if !plans.contains_key(&c) { let (mut p, mut s) = (vec![], c); while s != NONE { if let Some(l) = fields.get(&s) { p.extend(l.iter().map(|f| f.0).filter(|f| !f.is_static())); } s = self.vm.cls(s).sup; } plans.insert(c, p); }
                    let id = self.class(c);
                    self.u1(0x21); self.u4(o); self.u4(0); self.u4(id);
                    let at = self.b.len();
                    self.u4(0);
                    for f in &plans[&c] { let v = if c == string && f.off() == self.vm.heap.str_count_off { self.vm.str_len(o) as u64 } else { self.vm.load(o, f.off(), f.ty()) }; self.value(f.ty(), v); }
                    if c == string { self.u4(o | LETTERS); }
                    let n = (self.b.len() - at - 4) as u32;
                    self.b[at..at + 4].copy_from_slice(&n.to_be_bytes());
                    if c == string { let t = self.vm.str_to16(o); self.u1(0x23); self.u4(o | LETTERS); self.u4(0); self.u4(t.len() as u32); self.u1(5); for x in t { self.u2(x as usize); } }
                }
                self.next();
            }
        }
        self.close();
        self.u1(0x2c); self.u4(0); self.u4(0);
        self.flush();
        self.bad
    }
}
