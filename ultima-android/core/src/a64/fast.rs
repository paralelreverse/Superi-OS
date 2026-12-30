// Parts follow FreeBSD (BSD-2-Clause) and libyuv (BSD-3-Clause), see NOTICE
//! Vector instructions, the quick way: one function for every operation and shape, written so
//! that the compiler can use the vector unit of the machine underneath. Tables lead to them;
//! whatever is not here is done lane by lane in simd.rs, which also checks this file (see the
//! test at the end).
use super::cpu::*;
use super::fpu::CARE;
use super::simd;

#[inline(always)] fn v<T: Copy>(c: &Cpu, r: usize) -> T { const { assert!(std::mem::size_of::<T>() == 16) } unsafe { std::mem::transmute_copy(&c.v[r]) } }
#[inline(always)] fn set<T: Copy>(c: &mut Cpu, r: usize, x: T) { const { assert!(std::mem::size_of::<T>() == 16) } c.v[r] = unsafe { std::mem::transmute_copy(&x) }; }
/// The result of an instruction, whose upper half is empty in the 64-bit forms.
#[inline(always)] fn out<const Q: bool, T: Copy>(c: &mut Cpu, r: usize, x: T) { set(c, r, x); if !Q { c.v[r][1] = 0; } }
type Pick = fn(u32, bool) -> Option<H>;

/// Operations on lanes at the same place: (n, m, d) to d, for the sizes that are listed.
macro_rules! same {
    ($($f:ident |$a:ident, $b:ident, $o:ident| $e:expr; $($t:ident $n:literal $sz:literal)*;)*) => { $(
        fn $f(sz: u32, q: bool) -> Option<H> {
            $( if sz == $sz && (q || $n > 2) {
                fn run<const Q: bool>(c: &mut Cpu, i: u32) {
                    let (x, y, z): ([$t; $n], [$t; $n], [$t; $n]) = (v(c, rn(i)), v(c, rm(i)), v(c, rd(i)));
                    let _ = &z;
                    let mut r = [0 as $t; $n];
                    for k in 0..$n { let ($a, $b) = (x[k], y[k]); #[allow(unused_variables)] let $o = z[k]; r[k] = $e; }
                    out::<Q, _>(c, rd(i), r);
                }
                return Some(if q { run::<true> } else { run::<false> });
            } )*
            let _ = (sz, q);
            None
        }
    )* }
}
macro_rules! t { ($e:expr) => { if $e { !0 } else { 0 } } }
macro_rules! diff { ($a:ident, $b:ident) => { if $a > $b { $a.wrapping_sub($b) } else { $b.wrapping_sub($a) } } }
same! {
    add |a, b, _o| a.wrapping_add(b); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    sub |a, b, _o| a.wrapping_sub(b); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    mul |a, b, _o| a.wrapping_mul(b); u8 16 0 u16 8 1 u32 4 2;
    mla |a, b, o| o.wrapping_add(a.wrapping_mul(b)); u8 16 0 u16 8 1 u32 4 2;
    mls |a, b, o| o.wrapping_sub(a.wrapping_mul(b)); u8 16 0 u16 8 1 u32 4 2;
    sqadd |a, b, _o| a.saturating_add(b); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    uqadd |a, b, _o| a.saturating_add(b); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    sqsub |a, b, _o| a.saturating_sub(b); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    uqsub |a, b, _o| a.saturating_sub(b); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    shadd |a, b, _o| (a & b).wrapping_add((a ^ b) >> 1); i8 16 0 i16 8 1 i32 4 2;
    uhadd |a, b, _o| (a & b).wrapping_add((a ^ b) >> 1); u8 16 0 u16 8 1 u32 4 2;
    srhadd |a, b, _o| (a | b).wrapping_sub((a ^ b) >> 1); i8 16 0 i16 8 1 i32 4 2;
    urhadd |a, b, _o| (a | b).wrapping_sub((a ^ b) >> 1); u8 16 0 u16 8 1 u32 4 2;
    shsub |a, b, _o| ((a >> 1).wrapping_sub(b >> 1)).wrapping_sub(!a & b & 1); i8 16 0 i16 8 1 i32 4 2;
    uhsub |a, b, _o| ((a >> 1).wrapping_sub(b >> 1)).wrapping_sub(!a & b & 1); u8 16 0 u16 8 1 u32 4 2;
    cmgt |a, b, _o| t!(a > b); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    cmhi |a, b, _o| t!(a > b); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    cmge |a, b, _o| t!(a >= b); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    cmhs |a, b, _o| t!(a >= b); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    cmeq |a, b, _o| t!(a == b); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    cmtst |a, b, _o| t!(a & b != 0); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    smax |a, b, _o| a.max(b); i8 16 0 i16 8 1 i32 4 2;
    umax |a, b, _o| a.max(b); u8 16 0 u16 8 1 u32 4 2;
    smin |a, b, _o| a.min(b); i8 16 0 i16 8 1 i32 4 2;
    umin |a, b, _o| a.min(b); u8 16 0 u16 8 1 u32 4 2;
    sabd |a, b, _o| diff!(a, b); i8 16 0 i16 8 1 i32 4 2;
    uabd |a, b, _o| diff!(a, b); u8 16 0 u16 8 1 u32 4 2;
    saba |a, b, o| o.wrapping_add(diff!(a, b)); i8 16 0 i16 8 1 i32 4 2;
    uaba |a, b, o| o.wrapping_add(diff!(a, b)); u8 16 0 u16 8 1 u32 4 2;
    // by the signed number in the low byte, to the left or to the right
    sshl |a, b, _o| { let (s, w) = (b as i8 as i32, (std::mem::size_of_val(&a) * 8) as i32); if s >= w { 0 } else if s >= 0 { a << s } else { a >> (-s).min(w - 1) } }; i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    ushl |a, b, _o| { let (s, w) = (b as i8 as i32, (std::mem::size_of_val(&a) * 8) as i32); if s >= w || s <= -w { 0 } else if s >= 0 { a << s } else { a >> -s } }; u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    sqdmulh |a, b, _o| ((a as i64 * b as i64 * 2) >> (std::mem::size_of_val(&a) * 8)).min((1i64 << (std::mem::size_of_val(&a) * 8 - 1)) - 1) as _; i16 8 1;
    sqrdmulh |a, b, _o| ((a as i64 * b as i64 * 2 + (1i64 << (std::mem::size_of_val(&a) * 8 - 1))) >> (std::mem::size_of_val(&a) * 8)).min((1i64 << (std::mem::size_of_val(&a) * 8 - 1)) - 1) as _; i16 8 1;
}
macro_rules! bitwise { ($($f:ident |$a:ident, $b:ident, $o:ident| $e:expr;)*) => { $(
    fn $f(_sz: u32, q: bool) -> Option<H> {
        fn run<const Q: bool>(c: &mut Cpu, i: u32) { let (x, y, z) = (c.v[rn(i)], c.v[rm(i)], c.v[rd(i)]); let _ = &z; let f = |$a: u64, $b: u64, $o: u64| -> u64 { let _ = $o; $e }; c.v[rd(i)] = [f(x[0], y[0], z[0]), if Q { f(x[1], y[1], z[1]) } else { 0 }]; }
        Some(if q { run::<true> } else { run::<false> })
    }
)* } }
bitwise! { and |a, b, o| a & b; bic |a, b, o| a & !b; orr |a, b, o| a | b; orn |a, b, o| a | !b; eor |a, b, o| a ^ b; bsl |a, b, o| a & o | b & !o; bit |a, b, o| a & b | o & !b; bif |a, b, o| a & !b | o & b; }

/// Fused multiply and add. Without the instruction for it, single precision goes by way of
/// doubles, whose product is exact, and only sums right in the middle need care.
#[inline(always)]
fn fma32(a: f32, b: f32, c: f32) -> f32 {
    #[cfg(target_feature = "fma")]
    { return a.mul_add(b, c); }
    #[cfg(not(target_feature = "fma"))]
    {
        let p = a as f64 * b as f64;
        let s = p + c as f64;
        let u = s.to_bits();
        if u & 0x1fff_ffff != 0x1000_0000 || !s.is_finite() || (s - p == c as f64 && s - c as f64 == p) { s as f32 } else { a.mul_add(b, c) }
    }
}
/// Is it no number? Then simd.rs has to say which one comes out, as it does when FPCR asks for something special.
trait Odd: Copy { const POINT: bool = false; fn odd(self) -> bool { false } }
macro_rules! odd { ($($t:ident)*) => { $(impl Odd for $t {})* } }
odd! { u8 u16 u32 u64 i8 i16 i32 i64 }
impl Odd for f32 { const POINT: bool = true; #[inline(always)] fn odd(self) -> bool { self.is_nan() } }
impl Odd for f64 { const POINT: bool = true; #[inline(always)] fn odd(self) -> bool { self.is_nan() } }
#[inline(always)] fn strange<T: Odd>(c: &Cpu, r: &[T]) -> bool { T::POINT && (c.fpcr & CARE != 0 || r.iter().fold(false, |a, v| a | v.odd())) }
/// Floating point on lanes at the same place; sz 0 are singles, 1 doubles.
macro_rules! fsame { ($($f:ident |$a:ident, $b:ident, $o:ident| $e:expr, $d:expr;)*) => { $(
    fn $f(sz: u32, q: bool) -> Option<H> {
        fn s<const Q: bool>(c: &mut Cpu, i: u32) { let (x, y, z): ([f32; 4], [f32; 4], [f32; 4]) = (v(c, rn(i)), v(c, rm(i)), v(c, rd(i))); let mut r = [0f32; 4]; for k in 0..4 { let ($a, $b, $o) = (x[k], y[k], z[k]); let _ = $o; r[k] = $e; } if strange(c, &r) { return simd::vec_reg(c, i); } out::<Q, _>(c, rd(i), r); }
        fn d(c: &mut Cpu, i: u32) { let (x, y, z): ([f64; 2], [f64; 2], [f64; 2]) = (v(c, rn(i)), v(c, rm(i)), v(c, rd(i))); let mut r = [0f64; 2]; for k in 0..2 { let ($a, $b, $o) = (x[k], y[k], z[k]); let _ = $o; r[k] = $d; } if strange(c, &r) { return simd::vec_reg(c, i); } set(c, rd(i), r); }
        match (sz, q) { (0, false) => Some(s::<false>), (0, true) => Some(s::<true>), (1, true) => Some(d), _ => None }
    }
)* } }
fsame! {
    fadd |a, b, o| a + b, a + b; fsub |a, b, o| a - b, a - b; fmul |a, b, o| a * b, a * b; fdiv |a, b, o| a / b, a / b;
    fabd |a, b, o| (a - b).abs(), (a - b).abs();
    fmla |a, b, o| fma32(a, b, o), a.mul_add(b, o); fmls |a, b, o| fma32(-a, b, o), (-a).mul_add(b, o);
}
macro_rules! fcmp { ($($f:ident |$a:ident, $b:ident| $e:expr;)*) => { $(
    fn $f(sz: u32, q: bool) -> Option<H> {
        fn s<const Q: bool>(c: &mut Cpu, i: u32) { if c.fpcr & CARE != 0 { return simd::vec_reg(c, i); } let (x, y): ([f32; 4], [f32; 4]) = (v(c, rn(i)), v(c, rm(i))); let mut r = [0u32; 4]; for k in 0..4 { let ($a, $b) = (x[k], y[k]); r[k] = t!($e); } out::<Q, _>(c, rd(i), r); }
        fn d(c: &mut Cpu, i: u32) { if c.fpcr & CARE != 0 { return simd::vec_reg(c, i); } let (x, y): ([f64; 2], [f64; 2]) = (v(c, rn(i)), v(c, rm(i))); let mut r = [0u64; 2]; for k in 0..2 { let ($a, $b) = (x[k], y[k]); r[k] = t!($e); } set(c, rd(i), r); }
        match (sz, q) { (0, false) => Some(s::<false>), (0, true) => Some(s::<true>), (1, true) => Some(d), _ => None }
    }
)* } }
fcmp! { fcmeq |a, b| a == b; fcmge |a, b| a >= b; fcmgt |a, b| a > b; }
/// Neighbours added up.
fn addp(sz: u32, q: bool) -> Option<H> {
    macro_rules! p { ($t:ident $n:literal) => {{ fn run<const Q: bool>(c: &mut Cpu, i: u32) { let (x, y): ([$t; $n], [$t; $n]) = (v(c, rn(i)), v(c, rm(i))); let mut r = [0 as $t; $n]; let h = if Q { $n / 2 } else { $n / 4 }; for k in 0..h { r[k] = x[2 * k].wrapping_add(x[2 * k + 1]); r[h + k] = y[2 * k].wrapping_add(y[2 * k + 1]); } set(c, rd(i), r); } Some(if q { run::<true> as H } else { run::<false> }) }} }
    match sz { 0 => p!(u8 16), 1 => p!(u16 8), 2 => p!(u32 4), 3 if q => p!(u64 2), _ => None }
}
fn faddp(sz: u32, q: bool) -> Option<H> {
    fn s(c: &mut Cpu, i: u32) { let (x, y): ([f32; 4], [f32; 4]) = (v(c, rn(i)), v(c, rm(i))); let r = [x[0] + x[1], x[2] + x[3], y[0] + y[1], y[2] + y[3]]; if strange(c, &r) { return simd::vec_reg(c, i); } set(c, rd(i), r); }
    fn h(c: &mut Cpu, i: u32) { let (x, y): ([f32; 4], [f32; 4]) = (v(c, rn(i)), v(c, rm(i))); let r = [x[0] + x[1], y[0] + y[1], 0., 0.]; if strange(c, &r) { return simd::vec_reg(c, i); } set(c, rd(i), r); }
    fn d(c: &mut Cpu, i: u32) { let (x, y): ([f64; 2], [f64; 2]) = (v(c, rn(i)), v(c, rm(i))); let r = [x[0] + x[1], y[0] + y[1]]; if strange(c, &r) { return simd::vec_reg(c, i); } set(c, rd(i), r); }
    match (sz, q) { (0, true) => Some(s), (0, false) => Some(h), (1, true) => Some(d), _ => None }
}

/// Lanes that get wider: the half of n (and m) that Q names, to d. For w the first is wide already.
macro_rules! wide {
    ($($f:ident |$a:ident, $b:ident, $o:ident| $e:expr; $first:ident; $($t:ident $w:ident $n:literal $sz:literal)*;)*) => { $(
        fn $f(sz: u32, q: bool) -> Option<H> {
            $( if sz == $sz {
                fn run<const Q: bool>(c: &mut Cpu, i: u32) {
                    let (x, y, z): ([$t; $n * 2], [$t; $n * 2], [$w; $n]) = (v(c, rn(i)), v(c, rm(i)), v(c, rd(i)));
                    let wx: [$w; $n] = v(c, rn(i));
                    let _ = (&x, &wx, &z);
                    let mut r = [0 as $w; $n];
                    let h = if Q { $n } else { 0 };
                    for k in 0..$n { let $a = wide!($first x wx $w k h); let $b = y[h + k] as $w; #[allow(unused_variables)] let $o = z[k]; r[k] = $e; }
                    set(c, rd(i), r);
                }
                return Some(if q { run::<true> } else { run::<false> });
            } )*
            let _ = (sz, q);
            None
        }
    )* };
    (narrow $x:ident $wx:ident $w:ident $k:ident $h:ident) => { $x[$h + $k] as $w };
    (wide $x:ident $wx:ident $w:ident $k:ident $h:ident) => { $wx[$k] };
}
wide! {
    saddl |a, b, _o| a.wrapping_add(b); narrow; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    uaddl |a, b, _o| a.wrapping_add(b); narrow; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    saddw |a, b, _o| a.wrapping_add(b); wide; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    uaddw |a, b, _o| a.wrapping_add(b); wide; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    ssubl |a, b, _o| a.wrapping_sub(b); narrow; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    usubl |a, b, _o| a.wrapping_sub(b); narrow; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    ssubw |a, b, _o| a.wrapping_sub(b); wide; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    usubw |a, b, _o| a.wrapping_sub(b); wide; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    smull |a, b, _o| a.wrapping_mul(b); narrow; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    umull |a, b, _o| a.wrapping_mul(b); narrow; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    smlal |a, b, o| o.wrapping_add(a.wrapping_mul(b)); narrow; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    umlal |a, b, o| o.wrapping_add(a.wrapping_mul(b)); narrow; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    smlsl |a, b, o| o.wrapping_sub(a.wrapping_mul(b)); narrow; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    umlsl |a, b, o| o.wrapping_sub(a.wrapping_mul(b)); narrow; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    sabdl |a, b, _o| diff!(a, b); narrow; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    uabdl |a, b, _o| diff!(a, b); narrow; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
    sabal |a, b, o| o.wrapping_add(diff!(a, b)); narrow; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2;
    uabal |a, b, o| o.wrapping_add(diff!(a, b)); narrow; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2;
}
/// Lanes that get narrower, into the half of d that Q names; the other half is kept or empty.
macro_rules! narrow {
    ($($f:ident |$a:ident, $b:ident, $s:ident| $e:expr; $($w:ident $t:ident $n:literal $sz:literal)*;)*) => { $(
        fn $f(sz: u32, q: bool) -> Option<H> {
            $( if sz == $sz {
                fn run<const Q: bool>(c: &mut Cpu, i: u32) {
                    let (x, y): ([$w; $n], [$w; $n]) = (v(c, rn(i)), v(c, rm(i)));
                    let _ = &y;
                    // shifts say 2 * bits - distance in bits 22 to 16
                    #[allow(unused_variables)] let $s = ((2 * $w::BITS / 2) as u32).wrapping_sub(i >> 16 & 127) & 63;
                    let mut r = [0 as $t; $n];
                    for k in 0..$n { let $a = x[k]; #[allow(unused_variables)] let $b = y[k]; r[k] = $e as $t; }
                    let z: u64 = unsafe { std::mem::transmute_copy(&r) };
                    let d = rd(i);
                    if Q { c.v[d][1] = z; } else { c.v[d] = [z, 0]; }
                }
                return Some(if q { run::<true> } else { run::<false> });
            } )*
            let _ = (sz, q);
            None
        }
    )* }
}
narrow! {
    addhn |a, b, _s| a.wrapping_add(b) >> (std::mem::size_of_val(&a) * 4); u16 u8 8 0 u32 u16 4 1 u64 u32 2 2;
    subhn |a, b, _s| a.wrapping_sub(b) >> (std::mem::size_of_val(&a) * 4); u16 u8 8 0 u32 u16 4 1 u64 u32 2 2;
    raddhn |a, b, _s| a.wrapping_add(b).wrapping_add(1 << (std::mem::size_of_val(&a) * 4 - 1)) >> (std::mem::size_of_val(&a) * 4); u16 u8 8 0 u32 u16 4 1 u64 u32 2 2;
    rsubhn |a, b, _s| a.wrapping_sub(b).wrapping_add(1 << (std::mem::size_of_val(&a) * 4 - 1)) >> (std::mem::size_of_val(&a) * 4); u16 u8 8 0 u32 u16 4 1 u64 u32 2 2;
    xtn |a, _b, _s| a; u16 u8 8 0 u32 u16 4 1 u64 u32 2 2;
    shrn |a, _b, s| a >> s; u16 u8 8 0 u32 u16 4 1 u64 u32 2 2;
    rshrn |a, _b, s| a.wrapping_add(1 << (s - 1)) >> s; u16 u8 8 0 u32 u16 4 1 u64 u32 2 2;
}
macro_rules! clamp { ($f:ident |$a:ident, $s:ident| $e:expr; $($w:ident $t:ident $n:literal $sz:literal $lo:expr, $hi:expr;)*) => {
    fn $f(sz: u32, q: bool) -> Option<H> {
        $( if sz == $sz {
            fn run<const Q: bool>(c: &mut Cpu, i: u32) {
                let x: [$w; $n] = v(c, rn(i));
                #[allow(unused_variables)] let $s = ($w::BITS as u32).wrapping_sub(i >> 16 & 127) & 63;
                let mut r = [0 as $t; $n];
                for k in 0..$n { let $a = x[k]; let y = $e; r[k] = (if y < $lo { $lo } else if y > $hi { $hi } else { y }) as $t; }
                let z: u64 = unsafe { std::mem::transmute_copy(&r) };
                let d = rd(i);
                if Q { c.v[d][1] = z; } else { c.v[d] = [z, 0]; }
            }
            return Some(if q { run::<true> } else { run::<false> });
        } )*
        let _ = (sz, q);
        None
    }
} }
// moved to the right and made to fit; with half of the last place added first when rounding (which cannot overflow in a type one step wider)
clamp! { sqxtn |a, _s| a; i16 i8 8 0 -128, 127; i32 i16 4 1 -32768, 32767; i64 i32 2 2 i32::MIN as i64, i32::MAX as i64; }
clamp! { sqxtun |a, _s| a; i16 u8 8 0 0, 255; i32 u16 4 1 0, 65535; i64 u32 2 2 0, u32::MAX as i64; }
clamp! { uqxtn |a, _s| a; u16 u8 8 0 0, 255; u32 u16 4 1 0, 65535; u64 u32 2 2 0, u32::MAX as u64; }
clamp! { sqshrn |a, s| a >> s; i16 i8 8 0 -128, 127; i32 i16 4 1 -32768, 32767; i64 i32 2 2 i32::MIN as i64, i32::MAX as i64; }
clamp! { sqshrun |a, s| a >> s; i16 u8 8 0 0, 255; i32 u16 4 1 0, 65535; i64 u32 2 2 0, u32::MAX as i64; }
clamp! { uqshrn |a, s| a >> s; u16 u8 8 0 0, 255; u32 u16 4 1 0, 65535; u64 u32 2 2 0, u32::MAX as u64; }
clamp! { sqrshrn |a, s| (a >> s) + (a >> (s - 1) & 1); i16 i8 8 0 -128, 127; i32 i16 4 1 -32768, 32767; i64 i32 2 2 i32::MIN as i64, i32::MAX as i64; }
clamp! { sqrshrun |a, s| (a >> s) + (a >> (s - 1) & 1); i16 u8 8 0 0, 255; i32 u16 4 1 0, 65535; i64 u32 2 2 0, u32::MAX as i64; }
clamp! { uqrshrn |a, s| (a >> s) + (a >> (s - 1) & 1); u16 u8 8 0 0, 255; u32 u16 4 1 0, 65535; u64 u32 2 2 0, u32::MAX as u64; }

/// Shifts by a constant: `l` to the left, `r` to the right.
macro_rules! shift {
    ($($f:ident |$a:ident, $o:ident, $l:ident, $r:ident| $e:expr; $($t:ident $n:literal $sz:literal)*;)*) => { $(
        fn $f(sz: u32, q: bool) -> Option<H> {
            $( if sz == $sz && (q || $n > 2) {
                fn run<const Q: bool>(c: &mut Cpu, i: u32) {
                    let (x, z): ([$t; $n], [$t; $n]) = (v(c, rn(i)), v(c, rd(i)));
                    let _ = &z;
                    let m = i >> 16 & 127;
                    #[allow(unused_variables)] let ($l, $r) = (m.wrapping_sub($t::BITS), (2 * $t::BITS).wrapping_sub(m));
                    let mut r = [0 as $t; $n];
                    for k in 0..$n { let $a = x[k]; #[allow(unused_variables)] let $o = z[k]; r[k] = $e; }
                    out::<Q, _>(c, rd(i), r);
                }
                return Some(if q { run::<true> } else { run::<false> });
            } )*
            let _ = (sz, q);
            None
        }
    )* }
}
// a distance as large as the lane empties it, or leaves copies of its sign
macro_rules! sr { ($a:ident, $r:ident) => { $a >> $r.min((std::mem::size_of_val(&$a) * 8 - 1) as u32) } }
macro_rules! ur { ($a:ident, $r:ident) => { ($a >> ($r - 1)) >> 1 } }
shift! {
    shl |a, _o, l, _r| a << l; u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    sli |a, o, l, _r| a << l | o & !(!0 << l); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    sshr |a, _o, _l, r| sr!(a, r); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    ushr |a, _o, _l, r| ur!(a, r); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    ssra |a, o, _l, r| o.wrapping_add(sr!(a, r)); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    usra |a, o, _l, r| o.wrapping_add(ur!(a, r)); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    srshr |a, _o, _l, r| sr!(a, r).wrapping_add(a >> (r - 1) & 1); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    urshr |a, _o, _l, r| ur!(a, r).wrapping_add(a >> (r - 1) & 1); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    srsra |a, o, _l, r| o.wrapping_add(sr!(a, r).wrapping_add(a >> (r - 1) & 1)); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    ursra |a, o, _l, r| o.wrapping_add(ur!(a, r).wrapping_add(a >> (r - 1) & 1)); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
}
/// Half of n made wider and moved to the left.
macro_rules! long { ($f:ident; $($t:ident $w:ident $n:literal $sz:literal)*) => {
    fn $f(sz: u32, q: bool) -> Option<H> {
        $( if sz == $sz {
            fn run<const Q: bool>(c: &mut Cpu, i: u32) { let x: [$t; $n * 2] = v(c, rn(i)); let l = (i >> 16 & 127).wrapping_sub($t::BITS) & 63; let h = if Q { $n } else { 0 }; let mut r = [0 as $w; $n]; for k in 0..$n { r[k] = (x[h + k] as $w) << l; } set(c, rd(i), r); }
            return Some(if q { run::<true> } else { run::<false> });
        } )*
        None
    }
} }
long! { sshll; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2 }
long! { ushll; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2 }

/// One operand.
macro_rules! one {
    ($($f:ident |$a:ident| $e:expr; $($t:ident $n:literal $sz:literal)*;)*) => { $(
        fn $f(sz: u32, q: bool) -> Option<H> {
            $( if sz == $sz && (q || $n > 2) {
                fn run<const Q: bool>(c: &mut Cpu, i: u32) { let x: [$t; $n] = v(c, rn(i)); let mut r = [0 as $t; $n]; for k in 0..$n { let $a = x[k]; r[k] = $e; } out::<Q, _>(c, rd(i), r); }
                return Some(if q { run::<true> } else { run::<false> });
            } )*
            let _ = (sz, q);
            None
        }
    )* }
}
one! {
    not |a| !a; u8 16 0;
    cnt |a| a.count_ones() as u8; u8 16 0;
    neg |a| a.wrapping_neg(); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    abs |a| a.wrapping_abs(); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    rev16 |a| a.swap_bytes(); u16 8 0;
    rev32b |a| a.swap_bytes(); u32 4 0;
    rev64b |a| a.swap_bytes(); u64 2 0;
    cmgt0 |a| t!(a > 0); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    cmge0 |a| t!(a >= 0); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    cmeq0 |a| t!(a == 0); u8 16 0 u16 8 1 u32 4 2 u64 2 3;
    cmle0 |a| t!(a <= 0); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
    cmlt0 |a| t!(a < 0); i8 16 0 i16 8 1 i32 4 2 i64 2 3;
}
// the same for floating point: sz 0 and 2 are singles, 1 and 3 doubles
macro_rules! fone { ($($f:ident |$a:ident| $s:expr, $d:expr;)*) => { fone! { 0; $($f |$a| $s, $d;)* } }; ($care:expr; $($f:ident |$a:ident| $s:expr, $d:expr;)*) => { $(
    fn $f(sz: u32, q: bool) -> Option<H> {
        fn s<const Q: bool>(c: &mut Cpu, i: u32) { let x: [u32; 4] = v(c, rn(i)); let mut r = [0u32; 4]; for k in 0..4 { let $a = x[k]; r[k] = $s; } if $care > 0 && c.fpcr & CARE != 0 || $care > 1 && r.iter().any(|v| f32::from_bits(*v).is_nan()) { return simd::vec_reg(c, i); } out::<Q, _>(c, rd(i), r); }
        fn d(c: &mut Cpu, i: u32) { let x: [u64; 2] = v(c, rn(i)); let mut r = [0u64; 2]; for k in 0..2 { let $a = x[k]; r[k] = $d; } if $care > 0 && c.fpcr & CARE != 0 || $care > 1 && r.iter().any(|v| f64::from_bits(*v).is_nan()) { return simd::vec_reg(c, i); } set(c, rd(i), r); }
        match (sz & 1, q) { (0, false) => Some(s::<false>), (0, true) => Some(s::<true>), (1, true) => Some(d), _ => None }
    }
)* } }
fone! { fabs |a| a & 0x7fff_ffff, a & !(1 << 63); fneg |a| a ^ 0x8000_0000, a ^ 1 << 63; }
fone! {
    1;
    scvtf |a| (a as i32 as f32).to_bits(), (a as i64 as f64).to_bits(); ucvtf |a| (a as f32).to_bits(), (a as f64).to_bits();
    fcvtzs |a| f32::from_bits(a) as i32 as u32, f64::from_bits(a) as i64 as u64; fcvtzu |a| f32::from_bits(a) as u32, f64::from_bits(a) as u64;
}
fone! { 2; fsqrt |a| f32::from_bits(a).sqrt().to_bits(), f64::from_bits(a).sqrt().to_bits(); }
/// Lanes in groups of 64 bits, the other way around.
fn rev64(sz: u32, q: bool) -> Option<H> {
    macro_rules! r { ($t:ident $n:literal $g:literal) => {{ fn run<const Q: bool>(c: &mut Cpu, i: u32) { let x: [$t; $n] = v(c, rn(i)); let mut r = [0 as $t; $n]; for k in 0..$n { r[k] = x[k ^ $g]; } out::<Q, _>(c, rd(i), r); } Some(if q { run::<true> as H } else { run::<false> }) }} }
    match sz { 0 => rev64b_any(q), 1 => r!(u16 8 3), 2 => r!(u32 4 1), _ => None }
}
fn rev64b_any(q: bool) -> Option<H> { fn run<const Q: bool>(c: &mut Cpu, i: u32) { let x = c.v[rn(i)]; c.v[rd(i)] = [x[0].swap_bytes(), if Q { x[1].swap_bytes() } else { 0 }]; } Some(if q { run::<true> } else { run::<false> }) }
fn rev32(sz: u32, q: bool) -> Option<H> { match sz { 0 => rev32b(0, q), 1 => { fn run<const Q: bool>(c: &mut Cpu, i: u32) { let x: [u32; 4] = v(c, rn(i)); out::<Q, _>(c, rd(i), x.map(|a| a.rotate_left(16))); } Some(if q { run::<true> } else { run::<false> }) } _ => None } }
/// Neighbours added into one wider lane.
macro_rules! addlp { ($f:ident $acc:literal; $($t:ident $w:ident $n:literal $sz:literal)*) => {
    fn $f(sz: u32, q: bool) -> Option<H> {
        $( if sz == $sz {
            fn run<const Q: bool>(c: &mut Cpu, i: u32) { let (x, z): ([$t; $n * 2], [$w; $n]) = (v(c, rn(i)), v(c, rd(i))); let mut r = [0 as $w; $n]; for k in 0..$n { r[k] = (x[2 * k] as $w).wrapping_add(x[2 * k + 1] as $w).wrapping_add(if $acc { z[k] } else { 0 }); } out::<Q, _>(c, rd(i), r); }
            return Some(if q { run::<true> } else { run::<false> });
        } )*
        None
    }
} }
addlp! { saddlp false; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2 }
addlp! { uaddlp false; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2 }
addlp! { sadalp true; i8 i16 8 0 i16 i32 4 1 i32 i64 2 2 }
addlp! { uadalp true; u8 u16 8 0 u16 u32 4 1 u32 u64 2 2 }
/// Half of n made wider with its bits on top.
fn shll(sz: u32, q: bool) -> Option<H> {
    macro_rules! r { ($t:ident $w:ident $n:literal) => {{ fn run<const Q: bool>(c: &mut Cpu, i: u32) { let x: [$t; $n * 2] = v(c, rn(i)); let h = if Q { $n } else { 0 }; let mut r = [0 as $w; $n]; for k in 0..$n { r[k] = (x[h + k] as $w) << $t::BITS; } set(c, rd(i), r); } Some(if q { run::<true> as H } else { run::<false> }) }} }
    match sz { 0 => r!(u8 u16 8), 1 => r!(u16 u32 4), 2 => r!(u32 u64 2), _ => None }
}
/// ZIP, UZP and TRN. `op`: 1 UZP, 2 TRN, 3 ZIP; `part` the second of the pair.
fn permute(op: u32, part: bool, sz: u32, q: bool) -> Option<H> {
    macro_rules! r { ($t:ident $n:literal) => {{
        fn run<const OP: u32, const P: usize, const Q: bool>(c: &mut Cpu, i: u32) {
            let (x, y): ([$t; $n], [$t; $n]) = (v(c, rn(i)), v(c, rm(i)));
            let mut r = [0 as $t; $n];
            let h = if Q { $n / 2 } else { $n / 4 };
            for k in 0..h { match OP { 1 => { r[k] = x[2 * k + P]; r[h + k] = y[2 * k + P]; } 2 => { r[2 * k] = x[2 * k + P]; r[2 * k + 1] = y[2 * k + P]; } _ => { r[2 * k] = x[k + P * h]; r[2 * k + 1] = y[k + P * h]; } } }
            set(c, rd(i), r);
        }
        match (op, part, q) {
            (1, false, false) => Some(run::<1, 0, false> as H), (1, false, true) => Some(run::<1, 0, true>), (1, true, false) => Some(run::<1, 1, false>), (1, true, true) => Some(run::<1, 1, true>),
            (2, false, false) => Some(run::<2, 0, false>), (2, false, true) => Some(run::<2, 0, true>), (2, true, false) => Some(run::<2, 1, false>), (2, true, true) => Some(run::<2, 1, true>),
            (3, false, false) => Some(run::<3, 0, false>), (3, false, true) => Some(run::<3, 0, true>), (3, true, false) => Some(run::<3, 1, false>), (3, true, true) => Some(run::<3, 1, true>), _ => None,
        }
    }} }
    match sz { 0 => r!(u8 16), 1 => r!(u16 8), 2 => r!(u32 4), 3 if q => r!(u64 2), _ => None }
}
fn dup_ins(q: bool, u: bool) -> H {
    // DUP, INS, SMOV, UMOV: the general way is short, only DUP is worth more
    fn run<const Q: bool>(c: &mut Cpu, i: u32) {
        let op = i >> 11 & 15;
        let s = (i >> 16 & 31).trailing_zeros();
        if op > 1 || s > 3 || (s == 3 && !Q) { return simd::vec_reg(c, i); }
        let x = if op == 1 { c.x[rn(i)] } else { let k = (i >> 16 & 31) >> (s + 1) << s; let n: [u8; 16] = v(c, rn(i)); let mut b = [0u8; 8]; for (j, b) in b.iter_mut().enumerate().take(1 << s) { *b = n[k as usize + j]; } u64::from_le_bytes(b) };
        let r = match s { 0 => (x as u8 as u64) * 0x0101_0101_0101_0101, 1 => (x as u16 as u64) * 0x0001_0001_0001_0001, 2 => (x as u32 as u64) * 0x1_0000_0001, _ => x };
        c.v[rd(i)] = [r, if Q { r } else { 0 }];
    }
    if u { simd::vec_reg } else if q { run::<true> } else { run::<false> }
}
/// One lane of m against all of n. `x` is the number of that lane.
macro_rules! elem {
    ($($f:ident |$a:ident, $b:ident, $o:ident| $e:expr; $($t:ident $n:literal $sz:literal $lane:expr)*;)*) => { $(
        fn $f(sz: u32, q: bool) -> Option<H> {
            $( if sz == $sz && (q || $n > 2) {
                fn run<const Q: bool>(c: &mut Cpu, i: u32) { let (mr, x): (usize, usize) = $lane(i); let (n, m, z): ([$t; $n], [$t; $n], [$t; $n]) = (v(c, rn(i)), v(c, mr), v(c, rd(i))); let _ = &z; let $b = m[x]; let mut r = [0 as $t; $n]; for k in 0..$n { let $a = n[k]; #[allow(unused_variables)] let $o = z[k]; r[k] = $e; } if strange(c, &r) { return simd::vec_imm(c, i); } out::<Q, _>(c, rd(i), r); }
                return Some(if q { run::<true> } else { run::<false> });
            } )*
            let _ = (sz, q);
            None
        }
    )* }
}
fn lane16(i: u32) -> (usize, usize) { ((i >> 16 & 15) as usize, ((i >> 11 & 1) << 2 | i >> 20 & 3) as usize) }
fn lane32(i: u32) -> (usize, usize) { ((i >> 16 & 31) as usize, ((i >> 11 & 1) << 1 | i >> 21 & 1) as usize) }
fn lane64(i: u32) -> (usize, usize) { ((i >> 16 & 31) as usize, (i >> 11 & 1) as usize) }
elem! {
    mul_e |a, b, _o| a.wrapping_mul(b); u16 8 1 lane16 u32 4 2 lane32;
    mla_e |a, b, o| o.wrapping_add(a.wrapping_mul(b)); u16 8 1 lane16 u32 4 2 lane32;
    mls_e |a, b, o| o.wrapping_sub(a.wrapping_mul(b)); u16 8 1 lane16 u32 4 2 lane32;
    sqdmulh_e |a, b, _o| ((a as i64 * b as i64 * 2) >> 16).min(32767) as i16; i16 8 1 lane16;
    sqrdmulh_e |a, b, _o| ((a as i64 * b as i64 * 2 + 32768) >> 16).min(32767) as i16; i16 8 1 lane16;
    fmul_s |a, b, _o| a * b; f32 4 2 lane32;
    fmla_s |a, b, o| fma32(a, b, o); f32 4 2 lane32;
    fmls_s |a, b, o| fma32(-a, b, o); f32 4 2 lane32;
    fmul_d |a, b, _o| a * b; f64 2 3 lane64;
    fmla_d |a, b, o| a.mul_add(b, o); f64 2 3 lane64;
    fmls_d |a, b, o| (-a).mul_add(b, o); f64 2 3 lane64;
}
macro_rules! elem_long {
    ($($f:ident |$a:ident, $b:ident, $o:ident| $e:expr; $($t:ident $w:ident $n:literal $sz:literal $lane:expr)*;)*) => { $(
        fn $f(sz: u32, q: bool) -> Option<H> {
            $( if sz == $sz {
                fn run<const Q: bool>(c: &mut Cpu, i: u32) { let (mr, x): (usize, usize) = $lane(i); let (n, m, z): ([$t; $n * 2], [$t; $n * 2], [$w; $n]) = (v(c, rn(i)), v(c, mr), v(c, rd(i))); let _ = &z; let $b = m[x] as $w; let h = if Q { $n } else { 0 }; let mut r = [0 as $w; $n]; for k in 0..$n { let $a = n[h + k] as $w; #[allow(unused_variables)] let $o = z[k]; r[k] = $e; } set(c, rd(i), r); }
                return Some(if q { run::<true> } else { run::<false> });
            } )*
            let _ = (sz, q);
            None
        }
    )* }
}
elem_long! {
    smull_e |a, b, _o| a.wrapping_mul(b); i16 i32 4 1 lane16 i32 i64 2 2 lane32;
    umull_e |a, b, _o| a.wrapping_mul(b); u16 u32 4 1 lane16 u32 u64 2 2 lane32;
    smlal_e |a, b, o| o.wrapping_add(a.wrapping_mul(b)); i16 i32 4 1 lane16 i32 i64 2 2 lane32;
    umlal_e |a, b, o| o.wrapping_add(a.wrapping_mul(b)); u16 u32 4 1 lane16 u32 u64 2 2 lane32;
    smlsl_e |a, b, o| o.wrapping_sub(a.wrapping_mul(b)); i16 i32 4 1 lane16 i32 i64 2 2 lane32;
    umlsl_e |a, b, o| o.wrapping_sub(a.wrapping_mul(b)); u16 u32 4 1 lane16 u32 u64 2 2 lane32;
}

struct Tables { reg: [H; 2048], imm: [H; 2048], two: [H; 512], elem: [H; 256] }
fn tables() -> &'static Tables {
    static T: std::sync::OnceLock<Box<Tables>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = Box::new(Tables { reg: [simd::vec_reg; 2048], imm: [simd::vec_imm; 2048], two: [simd::vec_reg; 512], elem: [simd::vec_imm; 256] });
        for k in 0..2048u32 {
            let (op, b21, sz, u, q) = (k & 63, k >> 6 & 1, k >> 7 & 3, k >> 9 & 1, k >> 10 & 1 != 0);
            let f: Option<H> = if b21 == 1 && op & 1 == 1 {
                let p: Option<Pick> = match (op >> 1, u) {
                    (0, 0) => Some(shadd), (0, _) => Some(uhadd), (1, 0) => Some(sqadd), (1, _) => Some(uqadd), (2, 0) => Some(srhadd), (2, _) => Some(urhadd),
                    (3, _) => match (u, sz) { (0, 0) => Some(and), (0, 1) => Some(bic), (0, 2) => Some(orr), (0, _) => Some(orn), (_, 0) => Some(eor), (_, 1) => Some(bsl), (_, 2) => Some(bit), _ => Some(bif) },
                    (4, 0) => Some(shsub), (4, _) => Some(uhsub), (5, 0) => Some(sqsub), (5, _) => Some(uqsub), (6, 0) => Some(cmgt), (6, _) => Some(cmhi), (7, 0) => Some(cmge), (7, _) => Some(cmhs),
                    (8, 0) => Some(sshl), (8, _) => Some(ushl), (0xc, 0) => Some(smax), (0xc, _) => Some(umax), (0xd, 0) => Some(smin), (0xd, _) => Some(umin),
                    (0xe, 0) => Some(sabd), (0xe, _) => Some(uabd), (0xf, 0) => Some(saba), (0xf, _) => Some(uaba),
                    (0x10, 0) => Some(add), (0x10, _) => Some(sub), (0x11, 0) => Some(cmtst), (0x11, _) => Some(cmeq), (0x12, 0) => Some(mla), (0x12, _) => Some(mls), (0x13, 0) => Some(mul),
                    (0x16, 0) => Some(sqdmulh), (0x16, _) => Some(sqrdmulh), (0x17, 0) => Some(addp),
                    _ => None,
                };
                let fp: Option<Pick> = match (op >> 1, u, sz >> 1) {
                    (0x19, 0, 0) => Some(fmla), (0x19, 0, 1) => Some(fmls), (0x1a, 0, 0) => Some(fadd), (0x1a, 0, 1) => Some(fsub), (0x1a, 1, 0) => Some(faddp), (0x1a, 1, 1) => Some(fabd), (0x1b, 1, 0) => Some(fmul), (0x1f, 1, 0) => Some(fdiv),
                    (0x1c, 0, 0) => Some(fcmeq), (0x1c, 1, 0) => Some(fcmge), (0x1c, 1, 1) => Some(fcmgt), _ => None,
                };
                p.and_then(|p| p(sz, q)).or_else(|| fp.and_then(|p| p(sz & 1, q)))
            } else if b21 == 1 && op & 3 == 0 {
                let p: Option<Pick> = match (op >> 2, u) {
                    (0, 0) => Some(saddl), (0, _) => Some(uaddl), (1, 0) => Some(saddw), (1, _) => Some(uaddw), (2, 0) => Some(ssubl), (2, _) => Some(usubl), (3, 0) => Some(ssubw), (3, _) => Some(usubw),
                    (4, 0) => Some(addhn), (4, _) => Some(raddhn), (6, 0) => Some(subhn), (6, _) => Some(rsubhn), (5, 0) => Some(sabal), (5, _) => Some(uabal), (7, 0) => Some(sabdl), (7, _) => Some(uabdl),
                    (8, 0) => Some(smlal), (8, _) => Some(umlal), (10, 0) => Some(smlsl), (10, _) => Some(umlsl), (12, 0) => Some(smull), (12, _) => Some(umull), _ => None,
                };
                p.and_then(|p| p(sz, q))
            } else if b21 == 1 { Some(two as H) } else if u == 0 && op & 0b100011 == 2 { permute(op >> 2 & 3, op >> 4 & 1 != 0, sz, q) } else if sz == 0 && op & 0b100001 == 1 { Some(dup_ins(q, u != 0)) } else { None };
            if let Some(f) = f { t.reg[k as usize] = f; }
            // shifts by a constant
            let (op, immh) = (k & 31, k >> 5 & 15);
            if immh != 0 {
                let s = 31 - immh.leading_zeros();
                let p: Option<Pick> = match (op, u) {
                    (0, 0) => Some(sshr), (0, _) => Some(ushr), (2, 0) => Some(ssra), (2, _) => Some(usra), (4, 0) => Some(srshr), (4, _) => Some(urshr), (6, 0) => Some(srsra), (6, _) => Some(ursra), (10, 0) => Some(shl), (10, _) => Some(sli),
                    (16, 0) => Some(shrn), (16, _) => Some(sqshrun), (17, 0) => Some(rshrn), (17, _) => Some(sqrshrun), (18, 0) => Some(sqshrn), (18, _) => Some(uqshrn), (19, 0) => Some(sqrshrn), (19, _) => Some(uqrshrn),
                    (20, 0) => Some(sshll), (20, _) => Some(ushll), _ => None,
                };
                if let Some(f) = p.and_then(|p| p(s, q)) { t.imm[k as usize] = f; }
            }
        }
        for k in 0..512u32 {
            let (op, sz, u, q) = (k & 31, k >> 5 & 3, k >> 7 & 1, k >> 8 & 1 != 0);
            let p: Option<Pick> = match (op, u) {
                (0, 0) => Some(rev64), (0, _) => Some(rev32), (1, 0) => Some(rev16), (2, 0) => Some(saddlp), (2, _) => Some(uaddlp), (6, 0) => Some(sadalp), (6, _) => Some(uadalp), (5, 0) => Some(cnt), (5, _) => Some(not),
                (8, 0) => Some(cmgt0), (8, _) => Some(cmge0), (9, 0) => Some(cmeq0), (9, _) => Some(cmle0), (10, 0) => Some(cmlt0), (11, 0) => Some(abs), (11, _) => Some(neg),
                (0x12, 0) => Some(xtn), (0x12, _) => Some(sqxtun), (0x14, 0) => Some(sqxtn), (0x14, _) => Some(uqxtn), (0x13, 1) => Some(shll),
                (0x0f, 0) if sz >= 2 => Some(fabs), (0x0f, _) if sz >= 2 => Some(fneg), (0x1d, 0) if sz < 2 => Some(scvtf), (0x1d, _) if sz < 2 => Some(ucvtf), (0x1b, 0) if sz >= 2 => Some(fcvtzs), (0x1b, _) if sz >= 2 => Some(fcvtzu), (0x1f, 1) if sz >= 2 => Some(fsqrt),
                _ => None,
            };
            if let Some(f) = p.and_then(|p| p(sz, q)) { t.two[k as usize] = f; }
        }
        for k in 0..256u32 {
            let (op, sz, u, q) = (k & 15, k >> 4 & 3, k >> 6 & 1, k >> 7 & 1 != 0);
            let p: Option<Pick> = match (op, u) {
                (8, 0) => Some(mul_e), (0, 1) => Some(mla_e), (4, 1) => Some(mls_e), (12, 0) => Some(sqdmulh_e), (13, 0) => Some(sqrdmulh_e),
                (10, 0) => Some(smull_e), (10, _) => Some(umull_e), (2, 0) => Some(smlal_e), (2, _) => Some(umlal_e), (6, 0) => Some(smlsl_e), (6, _) => Some(umlsl_e),
                (9, 0) if sz == 2 => Some(fmul_s), (1, 0) if sz == 2 => Some(fmla_s), (5, 0) if sz == 2 => Some(fmls_s), (9, 0) if sz == 3 => Some(fmul_d), (1, 0) if sz == 3 => Some(fmla_d), (5, 0) if sz == 3 => Some(fmls_d),
                _ => None,
            };
            if let Some(f) = p.and_then(|p| p(sz, q)) { t.elem[k as usize] = f; }
        }
        t
    })
}
/// 0x0e, 0x2e, 0x4e and 0x6e in the top byte: vectors with registers.
pub fn reg(c: &mut Cpu, i: u32) { tables().reg[(i >> 10 & 63 | (i >> 21 & 7) << 6 | (i >> 29 & 3) << 9) as usize](c, i) }
/// 0x0f, 0x2f, 0x4f and 0x6f: shifts by constants, constants, and single lanes.
pub fn imm(c: &mut Cpu, i: u32) {
    let t = tables();
    if i >> 10 & 1 != 0 { t.imm[(i >> 11 & 31 | (i >> 19 & 15) << 5 | (i >> 29 & 3) << 9) as usize](c, i) } else { t.elem[(i >> 12 & 15 | (i >> 22 & 3) << 4 | (i >> 29 & 3) << 6) as usize](c, i) }
}
fn two(c: &mut Cpu, i: u32) { if i >> 17 & 15 != 0 { return simd::vec_reg(c, i); } tables().two[(i >> 12 & 31 | (i >> 22 & 3) << 5 | (i >> 29 & 3) << 7) as usize](c, i) }

/// LD2 to LD4 and ST2 to ST4 of whole registers.
pub fn structs(c: &mut Cpu, i: u32) -> bool {
    let (q, load, s) = (i >> 30 & 1 != 0, i >> 22 & 1 != 0, i >> 10 & 3);
    let sel = match i >> 12 & 15 { 0 => 4, 4 => 3, 8 => 2, _ => return false };
    macro_rules! go { ($t:ident $n:literal) => { match (sel, q) { (4, false) => many::<$t, $n, 4, false>(c, i, load), (4, _) => many::<$t, $n, 4, true>(c, i, load), (3, false) => many::<$t, $n, 3, false>(c, i, load), (3, _) => many::<$t, $n, 3, true>(c, i, load), (_, false) => many::<$t, $n, 2, false>(c, i, load), _ => many::<$t, $n, 2, true>(c, i, load) } } }
    match s { 0 => go!(u8 16), 1 => go!(u16 8), 2 => go!(u32 4), _ if q => go!(u64 2), _ => return false }
}
fn many<T: Copy + Default, const N: usize, const S: usize, const Q: bool>(c: &mut Cpu, i: u32, load: bool) -> bool {
    let nr = rn(i);
    let base = c.rsp(nr);
    let n = if Q { N } else { N / 2 };
    let len = (n * S * std::mem::size_of::<T>()) as u64;
    // anything unusual about the address is for the plain way
    if !c.plain(base) || !c.plain(base + len) { return false; }
    if i & 0xffff_fc1f == 0x0c9f_0014 { if let Some(l) = remember(c, i, base) { c.wsp(nr, base + l); return true; } }
    let p = base as usize as *mut [T; S];
    let mut r = [[T::default(); N]; S];
    unsafe {
        if load {
            for k in 0..n { let e = p.add(k).read_unaligned(); for j in 0..S { r[j][k] = e[j]; } }
            for j in 0..S { c.v[(rd(i) + j) & 31] = std::mem::transmute_copy(&r[j]); }
        } else {
            for j in 0..S { r[j] = std::mem::transmute_copy(&c.v[(rd(i) + j) & 31]); }
            for k in 0..n { let mut e = [T::default(); S]; for j in 0..S { e[j] = r[j][k]; } p.add(k).write_unaligned(e); }
        }
    }
    if i >> 23 & 1 != 0 { let m = rm(i); let o = if m == 31 { len } else { c.x[m] }; c.wsp(nr, base.wrapping_add(o)); }
    if i & 0xffff_fc1f == 0x0c9f_0014 { colours(c, i); }
    true
}

/// The loop of libyuv that turns lines of video into RGBA, as it is in many libraries.
struct Loop { y: usize, u: usize, v: usize, w: usize, k: [i16; 6] }
/// Is the store before c.pc the one in that loop? Which registers does it use?
fn libyuv(c: &Cpu) -> Option<Loop> {
    // the instructions, and which bits of them count: registers that hold addresses may differ
    const ADDR: u32 = !(31 << 5);
    const LOOP: [(u32, u32); 25] = [
        (0x0cdf_7000, ADDR), (0x0ddf_8001, ADDR), (0x0ddf_9001, ADDR), (0x2e38_1c21, !0), (0x2f08_a400, !0), (0x2e21_3822, !0), (0x6e7a_8400, !0), (0x2e21_1041, !0), (0x4e79_9c00, !0), (0x6e08_4422, !0), (0x0f08_a442, !0), (0x0f08_a421, !0),
        (0x4e7c_9c54, !0), (0x4e7b_9c36, !0), (0x4e7d_9c35, !0), (0x4e7e_9c42, !0), (0x4e60_0e94, !0), (0x4e60_0ed6, !0), (0x4e62_0eb5, !0), (0x4e60_0eb5, !0), (0x2f0a_8694, !0), (0x2f0a_86d6, !0), (0x2f0a_86b5, !0), (0xf100_2000, ADDR & !31), (0x0f07_e7f7, !0),
    ];
    let at = c.pc;
    let word = |k: u64| unsafe { *((at - k * 4) as usize as *const u32) };
    if at < 8192 || word(0) != 0x54ff_fccc || !LOOP.iter().enumerate().all(|(k, (w, m))| word(26 - k as u64) & m == w & m) { return None; }
    let l = Loop { y: rn(word(26)), u: rn(word(25)), v: rn(word(24)), w: rd(word(3)), k: [25, 26, 27, 28, 29, 30].map(|r| c.v[r][0] as i16) };
    let k: [[i16; 8]; 32] = unsafe { std::mem::transmute(c.v) };
    if rn(word(3)) != l.w || (25..=30).any(|r| k[r].iter().any(|x| *x != k[r][0])) || c.v[24][0] != 0x8080_8080_8080_8080 { return None; }
    Some(l)
}
/// Before the store: is it a line of a decoded picture that goes into a buffer of its own? Then it is
/// enough to know that (ghost.rs). Goes on to the last turn of the loop; returns how far the store has got.
fn remember(c: &mut Cpu, _: u32, o: u64) -> Option<u64> {
    use crate::ghost;
    if !ghost::inside(o as usize) { return None; }
    let l = libyuv(c)?;
    let left = c.x[l.w] as i64;
    if left <= 0 { return if ghost::stored(o as usize) { Some(32) } else { None }; }
    let (y, u, v) = (c.x[l.y], c.x[l.u], c.x[l.v]);
    if !ghost::line(y as usize - 8, u as usize - 4, v as usize - 4, o as usize, left as usize + 8, l.k) { return None; }
    let n = (left as u64 - 1) / 8;
    c.x[l.y] = y + n * 8;
    c.x[l.u] = u + n * 4;
    c.x[l.v] = v + n * 4;
    c.x[l.w] -= n * 8;
    Some(32 + n * 32)
}
/// After the store: all turns that are left but one are done at once; the last one is up to the
/// interpreter, which leaves everything as it should be.
fn colours(c: &mut Cpu, st4: u32) {
    let l = match libyuv(c) { Some(l) => l, None => return };
    let o = rn(st4);
    if c.x[l.w] as i64 <= 8 { return; }
    let n = (c.x[l.w] - 1) / 8;
    let (py, pu, pv, po) = (c.x[l.y], c.x[l.u], c.x[l.v], c.x[o]);
    if [py, pu, pv, po, py + n * 8, pu + n * 4, pv + n * 4, po + n * 32].iter().any(|a| c.bad(*a)) { c.stop = None; return; }
    let from = |p: u64, k: u64| unsafe { std::slice::from_raw_parts(p as usize as *const u8, (n * k) as usize) };
    crate::ghost::colours(from(py, 8), from(pu, 4), from(pv, 4), unsafe { std::slice::from_raw_parts_mut(po as usize as *mut u8, n as usize * 32) }, &l.k);
    c.x[l.y] = py + n * 8;
    c.x[l.u] = pu + n * 4;
    c.x[l.v] = pv + n * 4;
    c.x[o] = po + n * 32;
    c.x[l.w] -= n * 8;
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The colours of video come out the same with and without the short cut.
    #[test]
    fn video_colours() {
        let code: [u32; 35] = [0x0f04_e418, 0x4f02_8559, 0x4f00_861a, 0x4f03_87fb, 0x4f03_84dc, 0x6f00_871d, 0x6f01_867e,
            0x0cdf_7000, 0x0ddf_8021, 0x0ddf_9041, 0x2e38_1c21, 0x2f08_a400, 0x2e21_3822, 0x6e7a_8400, 0x2e21_1041, 0x4e79_9c00, 0x6e08_4422, 0x0f08_a442, 0x0f08_a421, 0x4e7c_9c54, 0x4e7b_9c36, 0x4e7d_9c35, 0x4e7e_9c42, 0x4e60_0e94, 0x4e60_0ed6, 0x4e62_0eb5, 0x4e60_0eb5, 0x2f0a_8694, 0x2f0a_86d6, 0x2f0a_86b5, 0xf100_2084, 0x0f07_e7f7, 0x0c9f_0074, 0x54ff_fccc, 0xd440_0000];
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
        // the same loop with an instruction in it that does nothing is not recognised
        let mut plain = code.to_vec();
        plain.insert(32, 0xd503_201f);
        plain[34] = 0x54ff_fcac;
        for w in [1u64, 7, 8, 9, 16, 24, 40, 576, 577, 720] {
            let (y, u, v): (Vec<u8>, Vec<u8>, Vec<u8>) = ((0..w + 16).map(|_| next() as u8).collect(), (0..w + 16).map(|_| next() as u8).collect(), (0..w + 16).map(|_| next() as u8).collect());
            let mut go = |code: &[u32]| {
                let mut o = vec![0u8; w as usize * 4 + 64];
                let mut c = Cpu::default();
                for (r, p) in [(0, y.as_ptr()), (1, u.as_ptr()), (2, v.as_ptr()), (3, o.as_mut_ptr() as *const u8)] { c.x[r] = p as usize as u64; }
                c.x[4] = w;
                c.pc = code.as_ptr() as usize as u64;
                let (s, n) = c.run(1 << 20);
                assert_eq!(s, Stop::Hle(0));
                (o, c.x[0] - y.as_ptr() as usize as u64, c.x[4], c.v, n)
            };
            let (a, b) = (go(&code), go(&plain));
            assert!(a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.3 == b.3, "width {w}");
            if w > 100 { assert!(a.4 * 10 < b.4, "not taken: {} of {}", a.4, b.4); }
        }
    }
    /// Whatever the tables lead to does what simd.rs does lane by lane.
    #[test]
    fn same_as_lane_by_lane() {
        let mut r = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
        // numbers near the edges as often as any others
        let mut lane = |n: &mut dyn FnMut() -> u64| { let k = n(); match k & 7 { 0 => 0, 1 => u64::MAX, 2 => 0x8000_8000_8000_8000, 3 => 0x7fff_7fff_7fff_7fff, 4 => (1.5f32 * (k >> 40) as f32).to_bits() as u64 * 0x1_0000_0001, 5 => ((k >> 30) as f64 * -0.37).to_bits(), _ => n() } };
        let mut hit = std::collections::BTreeSet::new();
        for round in 0..3_000_000u32 {
            let top = [0x0eu32, 0x2e, 0x4e, 0x6e, 0x0f, 0x2f, 0x4f, 0x6f][(next() % 8) as usize];
            let mut i = top << 24 | (next() as u32 & 0xff_ffff);
            // two operands of one register are rare in the wild but have to work
            if round & 7 != 0 && top & 1 == 0 && i >> 21 & 1 != 0 && i >> 10 & 3 == 2 { i &= !(15 << 17); }
            let isreg = top & 1 == 0;
            let f = if isreg { let k = (i >> 10 & 63 | (i >> 21 & 7) << 6 | (i >> 29 & 3) << 9) as usize; let f = tables().reg[k]; if f as usize == two as usize { if i >> 17 & 15 != 0 { continue; } tables().two[(i >> 12 & 31 | (i >> 22 & 3) << 5 | (i >> 29 & 3) << 7) as usize] } else { f } }
                else if i >> 10 & 1 != 0 { tables().imm[(i >> 11 & 31 | (i >> 19 & 15) << 5 | (i >> 29 & 3) << 9) as usize] } else { tables().elem[(i >> 12 & 15 | (i >> 22 & 3) << 4 | (i >> 29 & 3) << 6) as usize] };
            if f as usize == simd::vec_reg as usize || f as usize == simd::vec_imm as usize { continue; }
            let mut a = Cpu::default();
            for r in [rd(i), rn(i), rm(i), (i >> 16 & 15) as usize] { a.v[r] = [lane(&mut next), lane(&mut next)]; a.x[r] = next(); }
            a.x[31] = 0;
            let mut b = a.clone();
            f(&mut a, i);
            if isreg { simd::vec_reg(&mut b, i) } else { simd::vec_imm(&mut b, i) }
            if b.stop.is_some() { continue; }
            hit.insert(f as usize);
            if a.v[rd(i)] != b.v[rd(i)] { panic!("{i:08x}: n {:x?} m {:x?} gives {:x?}, not {:x?}", b.v[rn(i)], b.v[rm(i)], a.v[rd(i)], b.v[rd(i)]); }
            assert_eq!(a.x, b.x);
        }
        assert!(hit.len() > 400, "{} functions", hit.len());
        // the structured loads and stores
        let mut m = vec![0u8; 256];
        for _ in 0..200_000 {
            let i = 0x0c00_0000 | (next() as u32 & 0x40df_ffff) & !(0xf << 12) | [0u32, 4, 8][(next() % 3) as usize] << 12;
            let mut a = Cpu::default();
            for r in 0..32 { a.v[r] = [next(), next()]; a.x[r] = next() & 0xff; }
            a.x[31] = 0;
            for x in m.iter_mut() { *x = next() as u8; }
            let at = m.as_ptr() as usize as u64 + 64;
            a.wsp(rn(i), at);
            let (mut b, m0) = (a.clone(), m.clone());
            if !structs(&mut a, i) { continue; }
            let m1 = std::mem::replace(&mut m, m0);
            let off = m1.as_ptr() as usize as u64 + 64;
            if rn(i) == 31 { b.sp = m.as_ptr() as usize as u64 + 64; } else { b.x[rn(i)] = m.as_ptr() as usize as u64 + 64; }
            simd::ldst_plain(&mut b, i);
            if i >> 22 & 1 != 0 { /* memory is the same, but the first ran on the other copy */ }
            assert!(m == m1, "{i:08x}");
            assert_eq!(a.v, b.v, "{i:08x}");
            let _ = off;
        }
    }
}
