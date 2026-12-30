//! Runs shaders: one operation after the other, each for many lanes at once, so that choosing the operation costs little.
//! The loops over eight lanes are written for the compiler, which makes vector code of them; for processors with AVX2 the
//! same source is compiled a second time.
use super::ir::*;
use super::math::*;
use super::tex::*;

/// `d` = o(a, b, c). Bit 15 of a source: from the values that all lanes share.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Ins { pub o: O, pub k: u8, pub d: u16, pub a: u16, pub b: u16, pub c: u16 }
pub const SHARED: u16 = 0x8000;
/// An access to a picture: which one, where to, where from
#[derive(Clone, Copy, Debug)]
pub struct TexIns { pub samp: u16, pub d: [u16; 4], pub c: [u16; 4], pub mode: u8, pub l: [u16; 6], pub off: [i8; 3], pub texel: bool }
pub const NOWHERE: u16 = u16::MAX;
/// What a shader can see besides its registers
pub struct Env<'a> { pub uni: &'a [u32], pub blk: &'a [(*const u8, usize)], pub tex: &'a [*const Snap], /* 1, or -1 if the next line is the one below */ pub up: f32 }

pub fn avx() -> bool {
    #[cfg(target_arch = "x86_64")]
    { static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *A.get_or_init(|| std::env::var_os("TINYDROID_NOAVX").is_none() && std::is_x86_feature_detected!("avx2")); }
    #[cfg(not(target_arch = "x86_64"))]
    false
}
/// `TINYDROID_GL=slow`: everything goes the way it goes on machines without AVX2, to compare pictures.
pub fn slow() -> bool { static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *A.get_or_init(|| std::env::var("TINYDROID_GL").map_or(false, |v| v.split(',').any(|x| x == "slow"))) }
/// So many times eight lanes are worked on at once, at most
pub const STRIDE: usize = 16;
/// Run `code` for `n` times eight lanes. Register r lies at `r * st`, which is `STRIDE` where machine code may be part of it.
/// `q`: in quads, with the second row `q` further on. `live`: lanes that count; false if none is left.
pub unsafe fn run(code: &[Ins], tx: &[TexIns], r: *mut W, s: *const W, n: usize, st: usize, q: usize, live: *mut W, env: &Env, bl: &mut Blocks) -> bool {
    #[cfg(target_arch = "x86_64")]
    if avx() { return run_avx(code, tx, r, s, n, st, q, live, env, bl); }
    run_any(code, tx, r, s, n, st, q, live, env, bl)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn run_avx(code: &[Ins], tx: &[TexIns], r: *mut W, s: *const W, n: usize, st: usize, q: usize, live: *mut W, env: &Env, bl: &mut Blocks) -> bool { go(code, tx, r, s, n, st, q, live, env, bl, |t, a, b| sample_avx(t, a, b)) }
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn sample_avx(t: &Snap, a: &Ask, b: &mut Blocks) { if t.fast && if a.texel { super::fast::texel(t, a) } else { a.off == [0; 3] && { super::fast::sample(t, a, b); true } } { return; } sample(t, a, b) }
unsafe fn run_any(code: &[Ins], tx: &[TexIns], r: *mut W, s: *const W, n: usize, st: usize, q: usize, live: *mut W, env: &Env, bl: &mut Blocks) -> bool { go(code, tx, r, s, n, st, q, live, env, bl, |t, a, b| sample_any(t, a, b)) }
unsafe fn sample_any(t: &Snap, a: &Ask, b: &mut Blocks) { sample(t, a, b) }

#[inline(always)]
unsafe fn go(code: &[Ins], tx: &[TexIns], r: *mut W, s: *const W, n: usize, st: usize, q: usize, live: *mut W, env: &Env, bl: &mut Blocks, look: impl Fn(&Snap, &Ask, &mut Blocks)) -> bool {
    let src = |x: u16| -> Src { if x & SHARED != 0 { Src(s.add((x & !SHARED) as usize), 0) } else { Src(r.add(x as usize * st), 1) } };
    let mut pc = 0;
    let mut turns = 0u32;
    while pc < code.len() {
        let i = *code.get_unchecked(pc);
        pc += 1;
        let d = r.add(i.d as usize * st);
        macro_rules! one { ($x:ident => $e:expr) => { { let p = src(i.a); for j in 0..n { let a = *p.0.add(j * p.1); let mut o = ZERO; let mut k = 0; while k < 8 { let $x = a.0[k]; o.0[k] = $e; k += 1; } *d.add(j) = o; } } } }
        macro_rules! two { ($x:ident, $y:ident => $e:expr) => { { let (p, q) = (src(i.a), src(i.b)); for j in 0..n { let (a, c) = (*p.0.add(j * p.1), *q.0.add(j * q.1)); let mut o = ZERO; let mut k = 0; while k < 8 { let ($x, $y) = (a.0[k], c.0[k]); o.0[k] = $e; k += 1; } *d.add(j) = o; } } } }
        macro_rules! three { ($x:ident, $y:ident, $z:ident => $e:expr) => { { let (p, q, t) = (src(i.a), src(i.b), src(i.c)); for j in 0..n { let (a, c, e) = (*p.0.add(j * p.1), *q.0.add(j * q.1), *t.0.add(j * t.1)); let mut o = ZERO; let mut k = 0; while k < 8 { let ($x, $y, $z) = (a.0[k], c.0[k], e.0[k]); o.0[k] = $e; k += 1; } *d.add(j) = o; } } } }
        macro_rules! f1 { ($x:ident => $e:expr) => { one!(u => { let $x = f(u); b($e) }) } }
        macro_rules! f2 { ($x:ident, $y:ident => $e:expr) => { two!(u, v => { let ($x, $y) = (f(u), f(v)); b($e) }) } }
        match i.o {
            // a stretch of operations that has become machine code, see jit.rs
            #[cfg(target_arch = "x86_64")]
            O::Native => { let f: extern "sysv64" fn(*mut W, *const W, usize) = std::mem::transmute(i.a as usize | (i.b as usize) << 16 | (i.c as usize) << 32); f(r, s, n); }
            O::Mov => one!(x => x),
            O::Add => f2!(x, y => x + y), O::Sub => f2!(x, y => x - y), O::Mul => f2!(x, y => x * y), O::Div => f2!(x, y => x / y), O::Min => f2!(x, y => min(x, y)), O::Max => f2!(x, y => max(x, y)),
            O::Mad => three!(x, y, z => b(f(x) * f(y) + f(z))), O::Msub => three!(x, y, z => b(f(x) * f(y) - f(z))), O::Nmad => three!(x, y, z => b(f(z) - f(x) * f(y))),
            O::Abs => one!(x => x & 0x7fff_ffff), O::Neg => one!(x => x ^ 0x8000_0000),
            O::Floor => f1!(x => floor(x)), O::Ceil => f1!(x => x.ceil()), O::Fract => f1!(x => fract(x)), O::Trunc => f1!(x => x.trunc()), O::Round => f1!(x => x.round_ties_even()), O::Sqrt => f1!(x => x.sqrt()), O::Rsq => f1!(x => 1. / x.sqrt()),
            O::Sin => f1!(x => sin(x)), O::Cos => f1!(x => cos(x)), O::Tan => f1!(x => tan(x)), O::Asin => f1!(x => asin(x)), O::Acos => f1!(x => acos(x)), O::Atan => f1!(x => atan(x)), O::Atan2 => f2!(x, y => atan2(x, y)),
            O::Sinh => f1!(x => sinh(x)), O::Cosh => f1!(x => cosh(x)), O::Tanh => f1!(x => tanh(x)), O::Asinh => f1!(x => asinh(x)), O::Acosh => f1!(x => acosh(x)), O::Atanh => f1!(x => atanh(x)),
            O::Exp => f1!(x => exp(x)), O::Log => f1!(x => log(x)), O::Exp2 => f1!(x => exp2(x)), O::Log2 => f1!(x => log2(x)), O::Pow => f2!(x, y => pow(x, y)), O::Mod => f2!(x, y => modf(x, y)), O::Sign => f1!(x => sign(x)),
            O::Lt => two!(x, y => mask(f(x) < f(y))), O::Le => two!(x, y => mask(f(x) <= f(y))), O::Eq => two!(x, y => mask(f(x) == f(y))), O::Ne => two!(x, y => mask(f(x) != f(y))),
            O::IsNan => one!(x => mask(x & 0x7fff_ffff > 0x7f80_0000)), O::IsInf => one!(x => mask(x & 0x7fff_ffff == 0x7f80_0000)),
            O::IAdd => two!(x, y => x.wrapping_add(y)), O::ISub => two!(x, y => x.wrapping_sub(y)), O::IMul => two!(x, y => x.wrapping_mul(y)),
            O::IDiv => two!(x, y => if y == 0 { 0 } else { (x as i32).wrapping_div(y as i32) as u32 }), O::IRem => two!(x, y => if y == 0 { 0 } else { (x as i32).wrapping_rem(y as i32) as u32 }), O::UDiv => two!(x, y => if y == 0 { !0 } else { x / y }), O::URem => two!(x, y => if y == 0 { 0 } else { x % y }),
            O::INeg => one!(x => x.wrapping_neg()), O::IAbs => one!(x => (x as i32).wrapping_abs() as u32), O::ISign => one!(x => (x as i32).signum() as u32),
            O::IMin => two!(x, y => (x as i32).min(y as i32) as u32), O::IMax => two!(x, y => (x as i32).max(y as i32) as u32), O::UMin => two!(x, y => x.min(y)), O::UMax => two!(x, y => x.max(y)),
            O::Shl => two!(x, y => x << (y & 31)), O::Shr => two!(x, y => x >> (y & 31)), O::Sar => two!(x, y => (x as i32 >> (y & 31)) as u32),
            O::And => two!(x, y => x & y), O::Or => two!(x, y => x | y), O::Xor => two!(x, y => x ^ y), O::Not => one!(x => !x),
            O::ILt => two!(x, y => mask((x as i32) < y as i32)), O::ILe => two!(x, y => mask(x as i32 <= y as i32)), O::IEq => two!(x, y => mask(x == y)), O::INe => two!(x, y => mask(x != y)), O::ULt => two!(x, y => mask(x < y)), O::ULe => two!(x, y => mask(x <= y)),
            O::F2I => one!(x => int(clamp(f(x), -2_147_483_600., 2_147_483_500.)) as u32), O::F2U => one!(x => f(x) as i64 as u32), O::I2F => one!(x => b(x as i32 as f32)), O::U2F => one!(x => b(x as f32)),
            O::Sel => three!(x, y, z => sel(x, y, z)),
            O::PackH => two!(x, y => to_half(f(x)) | to_half(f(y)) << 16), O::UnpackH => { let h = i.k as u32 * 16; one!(x => b(half(x >> h & 0xffff))) }
            O::UniX => { let (at, len) = (i.b as usize, i.c as usize); one!(x => { let k = x as usize; if k < len { *env.uni.get_unchecked(at + k) } else { 0 } }) }
            O::Ubo => { let (p, len) = match env.blk.get(i.k as usize) { Some(b) => *b, None => (std::ptr::null(), 0) }; let at = i.b as usize | (i.c as usize) << 16; one!(x => { let k = at.wrapping_add(x as i32 as usize); if k < len && k + 4 <= len { (p.add(k) as *const u32).read_unaligned() } else { 0 } }) }
            O::TexSize => { let t = &**env.tex.get_unchecked(i.b as usize); let c = i.k; let faces = if t.dim == super::parse::Dim::Cube { 6 } else { 1 }; one!(x => if (x as usize) < t.n { let l = t.lv.get_unchecked(x as usize * faces); (match c { 0 => l.w, 1 => l.h, _ => l.d }) as u32 } else { 0 }) }
            O::Dx => { let p = src(i.a); for j in 0..n { let a = p.at(j); *d.add(j) = wf(&each!(k, a[k | 1] - a[k & !1])); } }
            O::Dy => { let p = src(i.a); for j in 0..n { if q > 0 && j % (2 * q) < q { let (a, c) = (p.at(j), p.at(j + q)); let e = wf(&each!(k, (c[k] - a[k]) * env.up)); *d.add(j) = e; *d.add(j + q) = e; } else if q == 0 { *d.add(j) = ZERO; } } }
            O::Tex => {
                let t = tx.get_unchecked(i.a as usize);
                let which = match t.mode { 0 => Which::Auto(None), 1 => Which::Auto(Some(src(t.l[0]))), 2 => Which::Level(src(t.l[0])), _ => Which::Grad(t.l.map(|l| src(l))) };
                let out = t.d.map(|d| if d == NOWHERE { std::ptr::null_mut() } else { r.add(d as usize * st) });
                look(&**env.tex.get_unchecked(t.samp as usize), &Ask { c: t.c.map(|c| src(c)), which, off: t.off, texel: t.texel, n, q, out }, bl);
            }
            O::Jz | O::Leave => {
                let p = src(i.a);
                let mut any = 0;
                let real = i.o == O::Leave;
                for j in 0..n { let (a, l) = (&*p.0.add(j * p.1), &*live.add(j)); for k in 0..8 { any |= a.0[k] & (l.0[k] | mask(!real)); } }
                turns += real as u32;
                if any == 0 || turns > 1 << 17 { pc = i.b as usize | (i.c as usize) << 16; }
            }
            O::Go => pc = i.b as usize | (i.c as usize) << 16,
            O::End => {
                let p = src(i.a);
                let mut any = 0;
                for j in 0..n { let (a, l) = (&*p.0.add(j * p.1), &mut *live.add(j)); for k in 0..8 { l.0[k] &= !a.0[k]; any |= l.0[k]; } }
                if any == 0 { return false; }
            }
            _ => {}
        }
    }
    true
}
