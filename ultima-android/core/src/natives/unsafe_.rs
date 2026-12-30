//! sun.misc.Unsafe, libcore.io.Memory and friends.
use super::lang::*;
use crate::class::*;
use crate::heap::*;
use crate::vm::*;

#[inline(always)]
/// An address that is about to be read.
fn g(a: i64, n: usize) -> *mut u8 { crate::mem::need(a as usize as *const u8, n); p(a) }
fn p(a: i64) -> *mut u8 { a as usize as *mut u8 }
fn arr(vm: &Vm, r: Ref, i: i64) -> *mut u8 { unsafe { vm.heap.ptr(r).add(8 + i as usize) } }

unsafe fn swap_copy(src: *const u8, dst: *mut u8, n: usize, w: usize, swap: bool) {
    if !swap { std::ptr::copy(src, dst, n * w); return; }
    for i in 0..n { for b in 0..w { *dst.add(i * w + b) = *src.add(i * w + w - 1 - b); } }
}
macro_rules! peek_arr { ($n:expr, $w:expr) => { |vm: &mut Vm, a: A| -> NRes { unsafe { swap_copy(g(a.j(0), a.i(4) as usize * $w), arr(vm, a.r(2), a.i(3) as i64 * $w), a.i(4) as usize, $w, a.z(5)); } Ok(0) } } }
macro_rules! poke_arr { ($n:expr, $w:expr) => { |vm: &mut Vm, a: A| -> NRes { unsafe { swap_copy(arr(vm, a.r(2), a.i(3) as i64 * $w), p(a.j(0)), a.i(4) as usize, $w, a.z(5)); } Ok(0) } } }

pub fn register(n: &mut Nats) {
    n.class("Lsun/misc/Unsafe;");
    n.n("getArrayBaseOffsetForComponentType", |_, _| Ok(8));
    n.n("getArrayIndexScaleForComponentType", |vm, a| { let c = vm.class_from_mirror(a.r(0)); let k = vm.cls(c).prim; Ok(if k == 0 { 4 } else { ty_size(k) as u64 }) });
    n.n("addressSize", |_, _| Ok(8));
    n.n("pageSize", |_, _| Ok(4096));
    n.n("allocateInstance", |vm, a| { let c = vm.class_from_mirror(a.r(1)); let t = vm.t(); vm.ensure_init(t, c)?; Ok(vm.heap.new_obj(c) as u64) });
    n.n("allocateMemory", |vm, a| Ok(crate::nalloc(vm, a.j(1) as usize)));
    n.n("freeMemory", |vm, a| { crate::nfree(vm, a.j(1) as u64); Ok(0) });
    n.n("setMemory", |_, a| { unsafe { std::ptr::write_bytes(p(a.j(1)), a.u(5) as u8, a.j(3) as usize) } Ok(0) });
    n.n("copyMemory", |_, a| { unsafe { std::ptr::copy(g(a.j(1), a.j(5) as usize), p(a.j(3)), a.j(5) as usize) } Ok(0) });
    n.n("copyMemoryToPrimitiveArray", |vm, a| { unsafe { std::ptr::copy(g(a.j(1), a.j(6) as usize), vm.heap.ptr(a.r(3)).add(a.j(4) as usize), a.j(6) as usize) } Ok(0) });
    n.n("copyMemoryFromPrimitiveArray", |vm, a| { unsafe { std::ptr::copy(vm.heap.ptr(a.r(1)).add(a.j(2) as usize), p(a.j(4)), a.j(6) as usize) } Ok(0) });
    n.n("loadFence", |_, _| Ok(0));
    n.n("storeFence", |_, _| Ok(0));
    n.n("fullFence", |_, _| Ok(0));
    n.n("compareAndSwapInt", |vm, a| { let (o, f) = (a.r(1), a.j(2) as u32); if vm.heap.r32(o, f) == a.u(4) { vm.heap.w32(o, f, a.u(5)); Ok(1) } else { Ok(0) } });
    n.n("compareAndSwapObject", |vm, a| { let (o, f) = (a.r(1), a.j(2) as u32); if vm.heap.r32(o, f) == a.u(4) { vm.heap.wany(o, f, a.u(5)); Ok(1) } else { Ok(0) } });
    n.n("compareAndSwapLong", |vm, a| { let (o, f) = (a.r(1), a.j(2) as u32); if vm.heap.r64(o, f) == a.j(4) as u64 { vm.heap.w64(o, f, a.j(6) as u64); Ok(1) } else { Ok(0) } });
    for s in ["getInt(Ljava/lang/Object;J)I", "getIntVolatile", "getObject", "getObjectVolatile", "getFloat(Ljava/lang/Object;J)F", "getObjectAcquire"] { n.n(s, |vm, a| Ok(vm.heap.r32(a.r(1), a.j(2) as u32) as u64)); }
    for s in ["getLong(Ljava/lang/Object;J)J", "getLongVolatile", "getDouble(Ljava/lang/Object;J)D"] { n.n(s, |vm, a| Ok(vm.heap.r64(a.r(1), a.j(2) as u32))); }
    n.n("getBoolean", |vm, a| Ok(vm.heap.r8(a.r(1), a.j(2) as u32) as u64));
    n.n("getByte(Ljava/lang/Object;J)B", |vm, a| Ok(vm.heap.r8(a.r(1), a.j(2) as u32) as i8 as i32 as u32 as u64));
    n.n("getChar(Ljava/lang/Object;J)C", |vm, a| Ok(vm.heap.r16(a.r(1), a.j(2) as u32) as u64));
    n.n("getShort(Ljava/lang/Object;J)S", |vm, a| Ok(vm.heap.r16(a.r(1), a.j(2) as u32) as i16 as i32 as u32 as u64));
    for s in ["putInt(Ljava/lang/Object;JI)V", "putIntVolatile", "putOrderedInt", "putFloat(Ljava/lang/Object;JF)V"] { n.n(s, |vm, a| { vm.heap.w32(a.r(1), a.j(2) as u32, a.u(4)); Ok(0) }); }
    for s in ["putObject", "putObjectVolatile", "putOrderedObject", "putObjectRelease"] { n.n(s, |vm, a| { vm.heap.wany(a.r(1), a.j(2) as u32, a.u(4)); Ok(0) }); }
    for s in ["putLong(Ljava/lang/Object;JJ)V", "putLongVolatile", "putOrderedLong", "putDouble(Ljava/lang/Object;JD)V"] { n.n(s, |vm, a| { vm.heap.w64(a.r(1), a.j(2) as u32, a.j(4) as u64); Ok(0) }); }
    for s in ["putBoolean", "putByte(Ljava/lang/Object;JB)V"] { n.n(s, |vm, a| { vm.heap.w8(a.r(1), a.j(2) as u32, a.u(4) as u8); Ok(0) }); }
    for s in ["putChar(Ljava/lang/Object;JC)V", "putShort(Ljava/lang/Object;JS)V"] { n.n(s, |vm, a| { vm.heap.w16(a.r(1), a.j(2) as u32, a.u(4) as u16); Ok(0) }); }
    // raw addresses
    n.n("getByte(J)B", |_, a| Ok(unsafe { *g(a.j(1), 1) } as i8 as i32 as u32 as u64));
    n.n("getInt(J)I", |_, a| Ok(unsafe { (g(a.j(1), 4) as *const u32).read_unaligned() } as u64));
    n.n("getLong(J)J", |_, a| Ok(unsafe { (g(a.j(1), 8) as *const u64).read_unaligned() }));
    n.n("getChar(J)C", |_, a| Ok(unsafe { (p(a.j(1)) as *const u16).read_unaligned() } as u64));
    n.n("getShort(J)S", |_, a| Ok(unsafe { (p(a.j(1)) as *const i16).read_unaligned() } as i32 as u32 as u64));
    n.n("getFloat(J)F", |_, a| Ok(unsafe { (p(a.j(1)) as *const u32).read_unaligned() } as u64));
    n.n("getDouble(J)D", |_, a| Ok(unsafe { (p(a.j(1)) as *const u64).read_unaligned() }));
    n.n("putByte(JB)V", |_, a| { unsafe { *p(a.j(1)) = a.u(3) as u8 } Ok(0) });
    n.n("putInt(JI)V", |_, a| { unsafe { (p(a.j(1)) as *mut u32).write_unaligned(a.u(3)) } Ok(0) });
    n.n("putFloat(JF)V", |_, a| { unsafe { (p(a.j(1)) as *mut u32).write_unaligned(a.u(3)) } Ok(0) });
    n.n("putLong(JJ)V", |_, a| { unsafe { (p(a.j(1)) as *mut u64).write_unaligned(a.j(3) as u64) } Ok(0) });
    n.n("putDouble(JD)V", |_, a| { unsafe { (p(a.j(1)) as *mut u64).write_unaligned(a.j(3) as u64) } Ok(0) });
    n.n("putChar(JC)V", |_, a| { unsafe { (p(a.j(1)) as *mut u16).write_unaligned(a.u(3) as u16) } Ok(0) });
    n.n("putShort(JS)V", |_, a| { unsafe { (p(a.j(1)) as *mut u16).write_unaligned(a.u(3) as u16) } Ok(0) });
    n.n("park", |vm, a| {
        let t = vm.t();
        if t.nstate == 0 {
            if t.permit || t.interrupted { t.permit = false; return Ok(0); }
            let (abs, time) = (a.z(1), a.j(2));
            if abs || time != 0 {
                let now = vm.host.now();
                let ns = if abs { (time - vm.host.wall_ms()).max(0) as u64 * 1_000_000 } else { time.max(0) as u64 };
                if ns == 0 { return Ok(0); }
                t.wake_at = now.saturating_add(ns);
            }
            t.nstate = 1;
            return Err(Trap::Block(Wait::Park));
        }
        t.wake_at = u64::MAX;
        t.permit = false;
        Ok(0)
    });
    n.n("unpark", |vm, a| {
        if a.r(1) == 0 { return Ok(0); }
        let id = vm.heap.r64(a.r(1), vm.k.th_peer) as u32;
        if id == 0 { let o = vm.field_off(vm.k.thread, "unparkedBeforeStart"); vm.heap.w8(a.r(1), o, 1); return Ok(0); }
        if !matches!(vm.threads.get(id as usize), Some(Some(_))) { return Ok(0); }
        let t = vm.thread(id);
        if t.wait == Wait::Park { t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = true; if vm.next == 0 { vm.next = id; } vm.woke(id); } else { t.permit = true; }
        Ok(0)
    });

    n.class("Llibcore/io/Memory;");
    n.n("peekByte", |_, a| Ok(unsafe { *g(a.j(0), 1) } as i8 as i32 as u32 as u64));
    n.n("peekShortNative", |_, a| Ok(unsafe { (g(a.j(0), 2) as *const i16).read_unaligned() } as i32 as u32 as u64));
    n.n("peekIntNative", |_, a| Ok(unsafe { (g(a.j(0), 4) as *const u32).read_unaligned() } as u64));
    n.n("peekLongNative", |_, a| Ok(unsafe { (g(a.j(0), 8) as *const u64).read_unaligned() }));
    n.n("pokeByte", |_, a| { unsafe { *p(a.j(0)) = a.u(2) as u8 } Ok(0) });
    n.n("pokeShortNative", |_, a| { unsafe { (p(a.j(0)) as *mut u16).write_unaligned(a.u(2) as u16) } Ok(0) });
    n.n("pokeIntNative", |_, a| { unsafe { (p(a.j(0)) as *mut u32).write_unaligned(a.u(2)) } Ok(0) });
    n.n("pokeLongNative", |_, a| { unsafe { (p(a.j(0)) as *mut u64).write_unaligned(a.j(2) as u64) } Ok(0) });
    n.n("peekByteArray", |vm, a| { unsafe { std::ptr::copy(g(a.j(0), a.i(4) as usize), arr(vm, a.r(2), a.i(3) as i64), a.i(4) as usize) } Ok(0) });
    n.n("pokeByteArray", |vm, a| { unsafe { std::ptr::copy(arr(vm, a.r(2), a.i(3) as i64), p(a.j(0)), a.i(4) as usize) } Ok(0) });
    n.n("peekCharArray", peek_arr!(0, 2)); n.n("peekShortArray", peek_arr!(0, 2));
    n.n("peekIntArray", peek_arr!(0, 4)); n.n("peekFloatArray", peek_arr!(0, 4));
    n.n("peekLongArray", peek_arr!(0, 8)); n.n("peekDoubleArray", peek_arr!(0, 8));
    n.n("pokeCharArray", poke_arr!(0, 2)); n.n("pokeShortArray", poke_arr!(0, 2));
    n.n("pokeIntArray", poke_arr!(0, 4)); n.n("pokeFloatArray", poke_arr!(0, 4));
    n.n("pokeLongArray", poke_arr!(0, 8)); n.n("pokeDoubleArray", poke_arr!(0, 8));
    n.n("memmove", |vm, a| {
        // (dst, dstOffset, src, srcOffset, count): arrays or direct buffers
        let at = |vm: &Vm, o: Ref, off: i32| -> *mut u8 {
            let l = vm.heap.layouts[vm.heap.class_of(o) as usize];
            if l.kind == K_PRIM { arr(vm, o, off as i64) } else { unsafe { p(vm.get_field(o, "address") as i64).add(off as usize) } }
        };
        let (d, s) = (at(vm, a.r(0), a.i(1)), at(vm, a.r(2), a.i(3)));
        crate::mem::need(s, a.j(4) as usize);
        unsafe { std::ptr::copy(s, d, a.j(4) as usize) }
        Ok(0)
    });
    n.n("unsafeBulkGet", |vm, a| {
        // (dst, dstOffset, byteCount, src[], srcOffset, sizeof, swap)
        let w = a.i(5) as usize;
        let sh = vm.heap.layouts[vm.heap.class_of(a.r(0)) as usize].shift;
        unsafe { swap_copy(arr(vm, a.r(3), a.i(4) as i64), arr(vm, a.r(0), (a.i(1) as i64) << sh), a.i(2) as usize / w, w, a.z(6)); }
        Ok(0)
    });
    n.n("unsafeBulkPut", |vm, a| {
        // (dst[], dstOffset, byteCount, src, srcOffset, sizeof, swap)
        let w = a.i(5) as usize;
        let sh = vm.heap.layouts[vm.heap.class_of(a.r(3)) as usize].shift;
        unsafe { swap_copy(arr(vm, a.r(3), (a.i(4) as i64) << sh), arr(vm, a.r(0), a.i(1) as i64), a.i(2) as usize / w, w, a.z(6)); }
        Ok(0)
    });
    let _ = err::<()> as fn(&'static str, String) -> Result<(), Trap>;
}
