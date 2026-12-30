// Parts follow Android (Apache-2.0), see NOTICE
//! Touch and keys. Events go straight from the host to the focused window's
//! receiver: no input flinger, no socket pair, no reader thread.
use super::graphics::mx;
use super::os::*;
use crate::gfx::geom::Matrix;
use crate::heap::*;
use crate::vm::*;

const FLD: [&str; 9] = ["x", "y", "pressure", "size", "touchMajor", "touchMinor", "toolMajor", "toolMinor", "orientation"];
/// All that is known of one finger at one moment: nine values that every touch has, and others (wheels, sticks) with their numbers
#[derive(Clone, Default)]
pub struct Co { c: [f32; 9], more: Vec<(u8, f32)> }
impl Co {
    fn get(&self, axis: i32) -> f32 { match axis { 0..=8 => self.c[axis as usize], _ => self.more.iter().find(|m| m.0 as i32 == axis).map_or(0., |m| m.1) } }
    fn set(&mut self, axis: u8, v: f32) {
        if let Some(x) = self.c.get_mut(axis as usize) { *x = v; return; }
        match self.more.binary_search_by_key(&axis, |m| m.0) { Ok(i) => self.more[i].1 = v, Err(i) => if v != 0. && self.more.len() < 21 { self.more.insert(i, (axis, v)); } }
    }
}
#[derive(Clone, Default)]
pub struct Me { pub dev: i32, pub src: i32, disp: i32, pub act: i32, pub abtn: i32, pub flags: i32, pub edge: i32, pub meta: i32, pub btn: i32, pub cls: i32, pub ox: f32, pub oy: f32, px: f32, py: f32, cx: f32, cy: f32, pub down: i64, pub ids: Vec<(i32, i32)>, pub s: Vec<(i64, Vec<Co>)>, id: i32 }
pub fn me(h: i64) -> &'static mut Me { unsafe { &mut *(h as usize as *mut Me) } }
fn coords(vm: &Vm, o: Ref, ox: f32, oy: f32) -> Co {
    let mut c = Co::default();
    for (i, f) in FLD.iter().enumerate() { c.c[i] = f32::from_bits(vm.get_field(o, f) as u32); }
    c.c[0] -= ox;
    c.c[1] -= oy;
    let mut bits = vm.get_field(o, "mPackedAxisBits");
    let v = vm.get_field(o, "mPackedAxisValues") as Ref;
    if v != 0 { for i in 0..bits.count_ones().min(vm.heap.len(v)) { let a = bits.leading_zeros(); bits &= !(1 << (63 - a)); c.set(a as u8, f32::from_bits(vm.heap.r32(v, 8 + i * 4))); } }
    c
}
fn put(vm: &mut Vm, o: Ref, c: &Co, ox: f32, oy: f32) {
    for (i, f) in FLD.iter().enumerate() { let v = c.c[i] + match i { 0 => ox, 1 => oy, _ => 0. }; vm.set_field(o, f, v.to_bits() as u64); }
    if !c.more.is_empty() {
        let mut v = vm.get_field(o, "mPackedAxisValues") as Ref;
        if v == 0 || (vm.heap.len(v) as usize) < c.more.len() { v = vm.heap.new_arr(vm.k.f_arr, c.more.len().next_power_of_two().max(8) as u32); vm.set_field(o, "mPackedAxisValues", v as u64); }
        for (i, m) in c.more.iter().enumerate() { vm.heap.w32(v, 8 + i as u32 * 4, m.1.to_bits()); }
    }
    vm.set_field(o, "mPackedAxisBits", c.more.iter().fold(0, |b, m| b | 1 << (63 - m.0)));
}
fn bad<T>(s: &str) -> Result<T, Trap> { Err(Trap::New("Ljava/lang/IllegalArgumentException;", s.into())) }
impl Me {
    pub fn at(&self, h: i32) -> &(i64, Vec<Co>) { let n = self.s.len(); if h < 0 { &self.s[n - 1] } else { &self.s[(h as usize).min(n - 1)] } }
    pub fn raw(&self, axis: i32, p: i32, h: i32) -> f32 { self.at(h).1.get(p as usize).map_or(0., |c| c.get(axis)) }
    pub fn val(&self, axis: i32, p: i32, h: i32) -> f32 { self.raw(axis, p, h) + match axis { 0 => self.ox, 1 => self.oy, _ => 0. } }
    /// Is there such a finger, and such a moment? i32::MIN is the newest one.
    fn there(&self, p: i32, h: i32) -> Result<(), Trap> {
        if p as u32 as usize >= self.ids.len() { return bad("pointerIndex out of range"); }
        if h != i32::MIN && h as u32 as usize >= self.s.len() - 1 { return bad("historyPos out of range"); }
        Ok(())
    }
    /// Everything goes through a matrix; where the first finger is on the screen stays as it was.
    fn turn(&mut self, m: &Matrix) {
        let (ox, oy) = (self.ox, self.oy);
        let (x, y) = (self.raw(0, 0, -1), self.raw(1, 0, -1));
        let p = m.map(x + ox, y + oy);
        self.ox = p.0 - x;
        self.oy = p.1 - y;
        let zero = m.map(0., 0.);
        if !self.cx.is_nan() && !self.cy.is_nan() { let p = m.map(self.cx + ox, self.cy + oy); self.cx = p.0 - self.ox; self.cy = p.1 - self.oy; }
        for c in self.s.iter_mut().flat_map(|s| s.1.iter_mut()) {
            let p = m.map(c.c[0] + ox, c.c[1] + oy);
            c.c[0] = p.0 - self.ox;
            c.c[1] = p.1 - self.oy;
            // which way the finger lies: 0 is up, clockwise, and it has no front
            let p = m.map(c.c[8].sin(), -c.c[8].cos());
            let r = (p.0 - zero.0).atan2(zero.1 - p.1);
            use std::f32::consts::{FRAC_PI_2, PI};
            c.c[8] = if r < -FRAC_PI_2 { r + PI } else if r > FRAC_PI_2 { r - PI } else { r };
        }
    }
    fn write(&self, p: &mut Parcel) {
        fn i(p: &mut Parcel, v: i32) { p.put(&v.to_le_bytes()); }
        for v in [self.ids.len() as i32, self.s.len() as i32, self.id, self.dev, self.src, self.disp, 32] { i(p, v); }
        p.put(&[0; 32]);
        for v in [self.act, self.abtn, self.flags, self.edge, self.meta, self.btn, self.cls] { i(p, v); }
        for v in [1., 1., self.ox, self.oy, self.px, self.py, self.cx, self.cy] { i(p, v.to_bits() as i32); }
        p.put(&self.down.to_le_bytes());
        for v in &self.ids { i(p, v.0); i(p, v.1); }
        for s in &self.s {
            p.put(&s.0.to_le_bytes());
            for c in &s.1 {
                let all: Vec<(u8, f32)> = c.c.iter().enumerate().filter(|x| *x.1 != 0.).map(|x| (x.0 as u8, *x.1)).chain(c.more.iter().copied()).collect();
                p.put(&all.iter().fold(0u64, |b, m| b | 1 << (63 - m.0)).to_le_bytes());
                for m in all { i(p, m.1.to_bits() as i32); }
            }
        }
    }
    fn read(p: &mut Parcel) -> Option<Me> {
        fn f(p: &mut Parcel) -> f32 { f32::from_bits(p.i32() as u32) }
        let (n, k) = (p.i32(), p.i32());
        if !(1..=16).contains(&n) || !(1..=65535).contains(&k) { return None; }
        let mut m = Me { id: p.i32(), dev: p.i32(), src: p.i32(), disp: p.i32(), ..Default::default() };
        if p.i32() != 32 { return None; }
        for _ in 0..8 { p.i32(); }
        for v in [&mut m.act, &mut m.abtn, &mut m.flags, &mut m.edge, &mut m.meta, &mut m.btn, &mut m.cls] { *v = p.i32(); }
        let scale = (f(p), f(p));
        for v in [&mut m.ox, &mut m.oy, &mut m.px, &mut m.py, &mut m.cx, &mut m.cy] { *v = f(p); }
        m.down = p.i64();
        for _ in 0..n { m.ids.push((p.i32(), p.i32())); }
        for _ in 0..k {
            if p.pos >= p.d.len() { return None; }
            let t = p.i64();
            let mut v = vec![];
            for _ in 0..n {
                let mut bits = p.i64() as u64;
                let mut c = Co::default();
                if bits.count_ones() > 30 { return None; }
                while bits != 0 { let a = bits.leading_zeros(); bits &= !(1 << (63 - a)); c.set(a as u8, f(p)); }
                c.c[0] *= scale.0;
                c.c[1] *= scale.1;
                v.push(c);
            }
            m.s.push((t, v));
        }
        Some(m)
    }
}
const AXES: [&str; 29] = ["X", "Y", "PRESSURE", "SIZE", "TOUCH_MAJOR", "TOUCH_MINOR", "TOOL_MAJOR", "TOOL_MINOR", "ORIENTATION", "VSCROLL", "HSCROLL", "Z", "RX", "RY", "RZ", "HAT_X", "HAT_Y", "LTRIGGER", "RTRIGGER", "THROTTLE", "RUDDER", "WHEEL", "GAS", "BRAKE", "DISTANCE", "TILT", "SCROLL", "RELATIVE_X", "RELATIVE_Y"];

/// The speed of the fingers, reckoned as a phone does: a parabola through where each was in the last 100 ms, but not through a rest of 40 ms.
#[derive(Default)]
struct Vt { m: Vec<(i64, Vec<(i32, f32, f32)>)>, last: i64, now: Vec<i32>, first: i32, v: Vec<(i32, f32, f32)> }
#[derive(Default)]
struct Curve { deg: u32, sure: f32, x: [f32; 5], y: [f32; 5] }
fn vt(h: i64) -> &'static mut Vt { unsafe { &mut *(h as usize as *mut Vt) } }
/// y = b0 + b1 x + b2 x² with the least squares
fn parabola(x: &[f32], y: &[f32]) -> Option<[f32; 3]> {
    let (mut sx, mut sxy, mut sy, mut sx2, mut sx3, mut sx2y, mut sx4) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
    for (x, y) in x.iter().zip(y) { let x2 = x * x; let x3 = x2 * x; sx += x; sx2 += x2; sxy += x * y; sx2y += x2 * y; sy += y; sx3 += x3; sx4 += x3 * x; }
    let n = x.len() as f32;
    let (xx, xy, xx2, x2y, x2x2) = (sx2 - sx * sx / n, sxy - sx * sy / n, sx3 - sx * sx2 / n, sx2y - sx2 * sy / n, sx4 - sx2 * sx2 / n);
    let d = xx * x2x2 - xx2 * xx2;
    if d == 0. { return None; }
    let a = (x2y * xx - xy * xx2) / d;
    let b = (xy * x2x2 - x2y * xx2) / d;
    Some([sy / n - b * sx / n - a * sx2 / n, b, a])
}
impl Vt {
    fn clear(&mut self) { *self = Vt { first: -1, ..Default::default() }; }
    fn add(&mut self, m: &Me) {
        match m.act & 0xff {
            0 | 9 => self.clear(),
            5 => {
                let id = m.ids.get((m.act >> 8 & 0xff) as usize).map_or(-1, |i| i.0);
                self.now.retain(|i| *i != id);
                if self.first == id { self.first = self.now.iter().copied().min().unwrap_or(-1); }
                if let Some(l) = self.m.last_mut() { l.1.retain(|x| x.0 != id); }
            }
            2 | 7 => {}
            // a lifted finger says nothing new about speed
            _ => return,
        }
        for s in &m.s {
            if m.ids.iter().any(|i| self.now.contains(&i.0)) && s.0 >= self.last + 40_000_000 { self.m.clear(); }
            self.last = s.0;
            self.now = m.ids.iter().map(|i| i.0).collect();
            if !self.now.contains(&self.first) { self.first = self.now.iter().copied().min().unwrap_or(-1); }
            let v = m.ids.iter().zip(&s.1).map(|(i, c)| (i.0, c.c[0] + m.ox, c.c[1] + m.oy)).collect();
            if self.m.last().is_some_and(|l| l.0 == s.0) { self.m.pop(); }
            if self.m.len() == 20 { self.m.remove(0); }
            self.m.push((s.0, v));
        }
    }
    fn curve(&self, id: i32) -> Option<Curve> {
        let last = self.m.last()?.0;
        let (mut t, mut x, mut y) = (vec![], vec![], vec![]);
        for s in self.m.iter().rev() {
            let Some(p) = s.1.iter().find(|p| p.0 == id) else { break };
            if last - s.0 > 100_000_000 { break; }
            t.push(-(last - s.0) as f32 * 0.000000001);
            x.push(p.1);
            y.push(p.2);
        }
        let mut c = Curve { sure: 1., ..Default::default() };
        c.x[0] = *x.first()?;
        c.y[0] = y[0];
        match t.len() {
            1 => {}
            2 => if t[1] != 0. { c.deg = 1; c.x[1] = (x[1] - x[0]) / t[1]; c.y[1] = (y[1] - y[0]) / t[1]; }
            _ => if let (Some(a), Some(b)) = (parabola(&t, &x), parabola(&t, &y)) { c.deg = 2; c.x[..3].copy_from_slice(&a); c.y[..3].copy_from_slice(&b); }
        }
        Some(c)
    }
    fn compute(&mut self, units: i32, max: f32) {
        // no limit if it is none
        let max = if max.is_nan() { f32::MAX } else { max.abs() };
        let of = |v: f32| (v * units as f32 / 1000.).clamp(-max, max);
        self.v = self.now.iter().map(|id| { let c = self.curve(*id).unwrap_or_default(); (*id, of(c.x[1]), of(c.y[1])) }).collect();
    }
    fn of(&self, id: i32) -> (f32, f32) { let id = if id == -1 { self.first } else { id }; self.v.iter().find(|v| v.0 == id).map_or((0., 0.), |v| (v.1, v.2)) }
}

/// Something for the main looper to do before it looks at messages.
pub fn deliver(vm: &mut Vm, c: Cb) -> NRes {
    match c {
        Cb::Call(g, cls, sig, extra) => {
            let c = vm.boot(cls);
            let (n, d) = sig.split_at(sig.find('(').unwrap());
            let o = vm.globals[g as usize];
            vm.drop_global(g);
            if o == 0 { return Ok(0); }
            let mut m = vm.method(c, n, d);
            if vm.mth(m).access() & crate::class::ACC_STATIC == 0 { m = vm.select(vm.heap.class_of(o), m); }
            let mut v = vec![o];
            v.extend(extra);
            Err(Trap::call(m, &v))
        }
        Cb::Input(_, e) => {
            let c = vm.boot("Ltinydroid/Wm;");
            let m = vm.method(c, "input", "(IFFJJII)V");
            Err(Trap::call(m, &[e.action as u32, e.x.to_bits(), e.y.to_bits(), e.down as u32, (e.down >> 32) as u32, e.time as u32, (e.time >> 32) as u32, e.key as u32, e.meta as u32]))
        }
        Cb::Vsync(_) => Ok(0),
    }
}
/// Called by the host with a pointer or key event in screen pixels.
pub fn inject(vm: &mut Vm, e: InputEv) {
    let l = vm.ext.fw.main_looper;
    if l == 0 { return; }
    let q = &mut vm.ext.fw.loopers[l as usize].cbs;
    // moves that nobody has looked at yet collapse into the newest one
    if e.action == 2 { if let Some(Cb::Input(_, p)) = q.back_mut() { if p.action == 2 { *p = e; return; } } }
    q.push_back(Cb::Input(0, e));
    wake_looper(vm, l);
}

pub fn register(n: &mut Nats) {
    n.class("Landroid/view/InputChannel;");
    // mPtr is a channel number shared by both ends of the pair
    n.n("nativeOpenInputChannelPair", |vm, _| {
        vm.ext.fw.chans.push(0);
        let id = vm.ext.fw.chans.len() as u64;
        let c = vm.boot("Landroid/view/InputChannel;");
        let (a, b) = (vm.heap.new_obj(c), vm.heap.new_obj(c));
        vm.set_field(a, "mPtr", id);
        vm.set_field(b, "mPtr", id);
        let ac = vm.array_of(c);
        Ok(vm.arr_refs(ac, &[a, b]) as u64)
    });
    n.n("nativeDispose", |_, _| Ok(0));
    n.n("nativeRelease", |_, _| Ok(0));
    n.n("nativeTransferTo", |vm, a| { let v = vm.get_field(a.r(0), "mPtr"); vm.set_field(a.r(1), "mPtr", v); vm.set_field(a.r(0), "mPtr", 0); Ok(0) });
    n.n("nativeDup", |vm, a| { let v = vm.get_field(a.r(0), "mPtr"); vm.set_field(a.r(1), "mPtr", v); Ok(0) });
    n.n("nativeReadFromParcel", |_, _| Ok(0));
    n.n("nativeWriteToParcel", |_, _| Ok(0));
    n.n("nativeGetName", |vm, _| Ok(vm.str_new("channel") as u64));
    n.n("nativeGetToken", |_, _| Ok(0));
    n.class("Landroid/view/InputEventReceiver;");
    n.n("nativeInit", |vm, a| {
        let id = vm.get_field(a.r(1), "mPtr") as usize;
        let g = vm.global(a.r(0));
        if id == 0 || id > vm.ext.fw.chans.len() { return Ok(0); }
        let old = std::mem::replace(&mut vm.ext.fw.chans[id - 1], g);
        vm.drop_global(old);
        Ok(id as u64)
    });
    n.n("nativeDispose", |vm, a| { let i = a.j(0) as usize - 1; let g = std::mem::take(&mut vm.ext.fw.chans[i]); vm.drop_global(g); Ok(0) });
    // a key that no window wanted stands for another one, perhaps
    n.n("nativeFinishInputEvent", |vm, a| {
        let Some(i) = vm.ext.fw.keys.iter().position(|k| k.0 == a.u(2)) else { return Ok(0) };
        let g = vm.ext.fw.keys.remove(i).1;
        let e = vm.globals[g as usize];
        vm.drop_global(g);
        if a.z(3) { return Ok(0); }
        let c = vm.boot("Ltinydroid/Wm;");
        let m = vm.method(c, "refused", "(Landroid/view/KeyEvent;)V");
        Err(Trap::call(m, &[e]))
    });
    // moves of a finger wait until the window begins with its next picture (Wm.moves)
    n.n("nativeConsumeBatchedInputEvents", |vm, a| { let c = vm.boot("Ltinydroid/Wm;"); let m = vm.method(c, "moves", "(JJ)Z"); Err(Trap::call(m, &[a.u(0), a.u(1), a.u(2), a.u(3)])) });
    n.class("Landroid/view/InputEventSender;");
    n.n("nativeInit", |_, _| Ok(1));
    n.n("nativeDispose", |_, _| Ok(0));
    n.class("Ltinydroid/Sys;");
    /// Who listens to the window behind a channel; 0: nobody
    fn ear(vm: &Vm, c: Ref) -> Ref {
        let id = if c == 0 { 0 } else { vm.get_field(c, "mPtr") as usize };
        if id == 0 || id > vm.ext.fw.chans.len() { return 0; }
        let w = vm.globals[vm.ext.fw.chans[id - 1] as usize];
        if w == 0 { 0 } else { vm.heap.r32(w, vm.heap.referent_off) }
    }
    n.n("channel", |vm, a| Ok(if a.r(0) == 0 { 0 } else { vm.get_field(a.r(0), "mPtr") }));
    n.n("moves", |vm, a| {
        let o = ear(vm, a.r(0));
        if o == 0 { return Ok(0); }
        let c = vm.boot("Landroid/view/InputEventReceiver;");
        let m = vm.method(c, "onBatchedInputEventPending", "(I)V");
        let m = vm.select(vm.heap.class_of(o), m);
        Err(Trap::call(m, &[o, a.u(1)]).then(|_, _, _| Ok(1), &[], 0))
    });
    n.n("send", |vm, a| {
        // InputChannel, InputEvent: hand an event to the window behind a channel
        let o = ear(vm, a.r(0));
        if o == 0 { return Ok(0); }
        let c = vm.boot("Landroid/view/InputEventReceiver;");
        let m = vm.method(c, "dispatchInputEvent", "(ILandroid/view/InputEvent;)V");
        vm.ext.fw.seq += 1;
        let s = vm.ext.fw.seq;
        if vm.heap.class_of(a.r(1)) == vm.boot("Landroid/view/KeyEvent;") {
            let g = vm.global(a.r(1));
            if vm.ext.fw.keys.len() == 8 { let old = vm.ext.fw.keys.remove(0).1; vm.drop_global(old); }
            vm.ext.fw.keys.push((s, g));
        }
        Err(Trap::call(m, &[o, s, a.r(1)]).then(|_, _, _| Ok(1), &[], 0))
    });

    // ---- MotionEvent ----
    n.class("Landroid/view/MotionEvent;");
    n.n("nativeInitialize", |vm, a| {
        let cnt = a.i(19);
        if cnt < 1 { return bad("pointerCount must be at least 1"); }
        for (r, s) in [(a.r(20), "pointerProperties"), (a.r(21), "pointerCoords")] {
            if r == 0 { return bad(&format!("{s} array must not be null")); }
            if (vm.heap.len(r) as i32) < cnt { return bad(&format!("{s} array must be large enough to hold all pointers")); }
        }
        let mut ids = vec![];
        let mut cs = vec![];
        for i in 0..cnt as u32 {
            let (p, c) = (vm.heap.aget(a.r(20), i), vm.heap.aget(a.r(21), i));
            if p == 0 || c == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", "pointerCoords".into())); }
            ids.push((vm.get_field(p, "id") as i32, vm.get_field(p, "toolType") as i32));
            cs.push(coords(vm, c, a.f(11), a.f(12)));
        }
        let h = if a.j(0) == 0 { crate::handle(Me::default()) as i64 } else { a.j(0) };
        vm.ext.fw.seq += 1;
        *me(h) = Me { dev: a.i(2), src: a.i(3), disp: a.i(4), act: a.i(5), abtn: 0, flags: a.i(6), edge: a.i(7), meta: a.i(8), btn: a.i(9), cls: a.i(10), ox: a.f(11), oy: a.f(12), px: a.f(13), py: a.f(14), cx: f32::NAN, cy: f32::NAN, down: a.j(15), ids, s: vec![(a.j(17), cs)], id: vm.ext.fw.seq as i32 };
        Ok(h as u64)
    });
    n.n("nativeDispose", |_, a| { unsafe { drop(Box::from_raw(me(a.j(0)))) } Ok(0) });
    n.n("nativeAddBatch", |vm, a| {
        let m = me(a.j(0));
        if a.r(4) == 0 { return bad("pointerCoords array must not be null"); }
        if (vm.heap.len(a.r(4)) as usize) < m.ids.len() { return bad("pointerCoords array must be large enough to hold all pointers"); }
        let mut cs = vec![];
        for i in 0..m.ids.len() as u32 { let c = vm.heap.aget(a.r(4), i); if c == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", "pointerCoords".into())); } cs.push(coords(vm, c, m.ox, m.oy)); }
        m.meta |= a.i(5);
        m.s.push((a.j(2), cs));
        Ok(0)
    });
    n.n("nativeCopy", |_, a| { let mut s = me(a.j(2)).clone(); if !a.z(4) { let l = s.s.len() - 1; s.s.drain(..l); } let h = if a.j(0) == 0 { crate::handle(Me::default()) as i64 } else { a.j(0) }; *me(h) = s; Ok(h as u64) });
    macro_rules! gi { ($g:expr, $f:ident) => { n.n($g, |_, a| Ok(me(a.j(0)).$f as u32 as u64)); }; ($g:expr, $s:expr, $f:ident) => { gi!($g, $f); n.n($s, |_, a| { me(a.j(0)).$f = a.i(2); Ok(0) }); } }
    gi!("nativeGetId", id); gi!("nativeGetDeviceId", dev); gi!("nativeGetSource", "nativeSetSource", src); gi!("nativeGetDisplayId", "nativeSetDisplayId", disp); gi!("nativeGetAction", "nativeSetAction", act); gi!("nativeGetActionButton", "nativeSetActionButton", abtn);
    gi!("nativeGetFlags", "nativeSetFlags", flags); gi!("nativeGetEdgeFlags", "nativeSetEdgeFlags", edge); gi!("nativeGetMetaState", meta); gi!("nativeGetButtonState", "nativeSetButtonState", btn); gi!("nativeGetClassification", cls);
    macro_rules! gf { ($g:expr, $f:ident) => { n.n($g, |_, a| Ok(me(a.j(0)).$f.to_bits() as u64)); } }
    gf!("nativeGetXOffset", ox); gf!("nativeGetYOffset", oy); gf!("nativeGetXPrecision", px); gf!("nativeGetYPrecision", py);
    n.n("nativeGetXCursorPosition", |_, a| { let m = me(a.j(0)); Ok((m.cx + m.ox).to_bits() as u64) });
    n.n("nativeGetYCursorPosition", |_, a| { let m = me(a.j(0)); Ok((m.cy + m.oy).to_bits() as u64) });
    n.n("nativeSetCursorPosition", |_, a| { let m = me(a.j(0)); m.cx = a.f(2) - m.ox; m.cy = a.f(3) - m.oy; Ok(0) });
    n.n("nativeIsTouchEvent", |_, a| { let m = me(a.j(0)); Ok((m.src & 2 != 0 && matches!(m.act & 0xff, 0..=6)) as u64) });
    n.n("nativeOffsetLocation", |_, a| { let m = me(a.j(0)); m.ox += a.f(2); m.oy += a.f(3); Ok(0) });
    n.n("nativeGetDownTimeNanos", |_, a| Ok(me(a.j(0)).down as u64));
    n.n("nativeSetDownTimeNanos", |_, a| { me(a.j(0)).down = a.j(2); Ok(0) });
    n.n("nativeGetPointerCount", |_, a| Ok(me(a.j(0)).ids.len() as u64));
    n.n("nativeGetPointerId", |_, a| { let m = me(a.j(0)); m.there(a.i(2), i32::MIN)?; Ok(m.ids[a.i(2) as usize].0 as u32 as u64) });
    n.n("nativeGetToolType", |_, a| { let m = me(a.j(0)); m.there(a.i(2), i32::MIN)?; Ok(m.ids[a.i(2) as usize].1 as u32 as u64) });
    n.n("nativeFindPointerIndex", |_, a| Ok(me(a.j(0)).ids.iter().position(|i| i.0 == a.i(2)).map_or(u32::MAX as u64, |i| i as u64)));
    n.n("nativeGetHistorySize", |_, a| Ok(me(a.j(0)).s.len() as u64 - 1));
    n.n("nativeGetEventTimeNanos", |_, a| { let m = me(a.j(0)); m.there(0, a.i(2))?; Ok(m.at(a.i(2)).0 as u64) });
    n.n("nativeGetRawAxisValue", |_, a| { let m = me(a.j(0)); m.there(a.i(3), a.i(4))?; Ok(m.raw(a.i(2), a.i(3), a.i(4)).to_bits() as u64) });
    n.n("nativeGetAxisValue", |_, a| { let m = me(a.j(0)); m.there(a.i(3), a.i(4))?; Ok(m.val(a.i(2), a.i(3), a.i(4)).to_bits() as u64) });
    n.n("nativeGetPointerCoords", |vm, a| { let m = me(a.j(0)); m.there(a.i(2), a.i(3))?; if a.r(4) == 0 { return bad("pointerCoords must not be null"); } put(vm, a.r(4), &m.at(a.i(3)).1[a.u(2) as usize], m.ox, m.oy); Ok(0) });
    n.n("nativeGetPointerProperties", |vm, a| { let m = me(a.j(0)); m.there(a.i(2), i32::MIN)?; if a.r(3) == 0 { return bad("pointerProperties must not be null"); } let p = m.ids[a.u(2) as usize]; vm.set_field(a.r(3), "id", p.0 as u32 as u64); vm.set_field(a.r(3), "toolType", p.1 as u32 as u64); Ok(0) });
    n.n("nativeScale", |_, a| { let m = me(a.j(0)); let s = a.f(2); for v in [&mut m.ox, &mut m.oy, &mut m.px, &mut m.py] { *v *= s; } for c in m.s.iter_mut().flat_map(|q| q.1.iter_mut()) { for k in [0, 1, 4, 5, 6, 7] { c.c[k] *= s; } } Ok(0) });
    n.n("nativeTransform", |vm, a| { let t = *mx(vm.get_field(a.r(2), "native_instance") as i64); me(a.j(0)).turn(&t); Ok(0) });
    n.n("nativeAxisToString", |vm, a| { let k = a.u(0); Ok(match k { 0..=28 => vm.str_new(AXES[k as usize]), 32..=47 => vm.str_new(&format!("GENERIC_{}", k - 31)), _ => 0 } as u64) });
    n.n("nativeAxisFromString", |vm, a| {
        let s = vm.str_get(a.r(0));
        let k = match s.strip_prefix("GENERIC_") { Some(n) => n.parse::<i32>().ok().filter(|n| (1..=16).contains(n)).map(|n| n + 31), None => AXES.iter().position(|x| *x == s).map(|i| i as i32) };
        Ok(k.unwrap_or(-1) as u32 as u64)
    });
    n.n("nativeReadFromParcel", |vm, a| {
        let Some(m) = Me::read(pc(vm.get_field(a.r(2), "mNativePtr") as i64)) else { return Err(Trap::New("Ljava/lang/RuntimeException;", "Failed to read MotionEvent parcel.".into())) };
        if a.j(0) == 0 { return Ok(crate::handle(m)); }
        *me(a.j(0)) = m;
        Ok(a.j(0) as u64)
    });
    n.n("nativeWriteToParcel", |vm, a| { me(a.j(0)).write(pc(vm.get_field(a.r(2), "mNativePtr") as i64)); Ok(0) });

    n.class("Landroid/view/VelocityTracker;");
    n.n("nativeInitialize", |_, _| Ok(crate::handle(Vt { first: -1, ..Default::default() })));
    n.n("nativeDispose", |_, a| { unsafe { drop(Box::from_raw(vt(a.j(0)))) } Ok(0) });
    n.n("nativeClear", |_, a| { vt(a.j(0)).clear(); Ok(0) });
    n.n("nativeAddMovement", |vm, a| { let h = vm.get_field(a.r(2), "mNativePtr") as i64; if h != 0 { vt(a.j(0)).add(me(h)); } Ok(0) });
    n.n("nativeComputeCurrentVelocity", |_, a| { vt(a.j(0)).compute(a.i(2), a.f(3)); Ok(0) });
    n.n("nativeGetXVelocity", |_, a| Ok(vt(a.j(0)).of(a.i(2)).0.to_bits() as u64));
    n.n("nativeGetYVelocity", |_, a| Ok(vt(a.j(0)).of(a.i(2)).1.to_bits() as u64));
    n.n("nativeGetEstimator", |vm, a| {
        let v = vt(a.j(0));
        let c = v.curve(if a.i(2) == -1 { v.first } else { a.i(2) });
        let some = c.is_some();
        let c = c.unwrap_or_default();
        for (n, b) in [("xCoeff", c.x), ("yCoeff", c.y)] { let r = vm.get_field(a.r(3), n) as Ref; for i in 0..vm.heap.len(r).min(5) { vm.heap.w32(r, 8 + i * 4, b[i as usize].to_bits()); } }
        vm.set_field(a.r(3), "degree", c.deg as u64);
        vm.set_field(a.r(3), "confidence", c.sure.to_bits() as u64);
        Ok(some as u64)
    });
    super::keys::register(n);
}
