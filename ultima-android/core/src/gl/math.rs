// Parts follow the Vector Class Library (Apache-2.0) and Cephes, see NOTICE
//! Functions of one lane, without branches, so that loops over eight of them become vector code. The same
//! results come out on every machine: no fused multiplication, no library of the host.

#[inline(always)] pub fn f(v: u32) -> f32 { f32::from_bits(v) }
#[inline(always)] pub fn b(v: f32) -> u32 { v.to_bits() }
#[inline(always)] pub fn mask(c: bool) -> u32 { (c as u32).wrapping_neg() }
#[inline(always)] pub fn sel(m: u32, x: u32, y: u32) -> u32 { x & m | y & !m }
#[inline(always)] pub fn selv(c: bool, x: f32, y: f32) -> f32 { if c { x } else { y } }
/// Towards zero; whoever calls has made sure that it fits.
#[inline(always)] pub fn int(x: f32) -> i32 { unsafe { x.to_int_unchecked::<i32>() } }
#[inline(always)] pub fn min(x: f32, y: f32) -> f32 { if x < y { x } else { y } }
#[inline(always)] pub fn max(x: f32, y: f32) -> f32 { if x > y { x } else { y } }
/// Also takes what is no number to `lo`.
#[inline(always)] pub fn clamp(x: f32, lo: f32, hi: f32) -> f32 { min(max(x, lo), hi) }
#[inline(always)] pub fn floor(x: f32) -> f32 { x.floor() }
#[inline(always)] pub fn fract(x: f32) -> f32 { x - x.floor() }
#[inline(always)] pub fn sign(x: f32) -> f32 { selv(x > 0., 1., selv(x < 0., -1., 0.)) }
#[inline(always)] pub fn modf(x: f32, y: f32) -> f32 { x - y * (x / y).floor() }
#[inline(always)]
pub fn exp2(x: f32) -> f32 {
    let c = clamp(x, -126., 127.999);
    let i = c.floor();
    let t = c - i;
    // least squares over one octave
    let p = 1. + t * (0.693_147_03 + t * (0.240_229_5 + t * (0.055_484_254 + t * (0.009_677_782 + t * (0.001_244_401_4 + t * 0.000_217_028_4)))));
    let r = p * f(((int(i) + 127) << 23) as u32);
    selv(x < -126., 0., selv(x >= 128., f32::INFINITY, r))
}
#[inline(always)]
pub fn log2(x: f32) -> f32 {
    let u = b(x);
    // mantissa between 1/sqrt 2 and sqrt 2
    let e = (u.wrapping_sub(0x3f35_04f3) as i32) >> 23;
    let m = f(u.wrapping_sub((e << 23) as u32));
    let t = (m - 1.) / (m + 1.);
    let q = t * t;
    let r = e as f32 + t * (2.885_390_1 + q * (0.961_796_7 + q * (0.577_078 + q * (0.412_198_6 + q * 0.320_598_9))));
    selv(x > 0., selv(x == f32::INFINITY, x, r), selv(x == 0., f32::NEG_INFINITY, f32::NAN))
}
#[inline(always)] pub fn exp(x: f32) -> f32 { exp2(x * std::f32::consts::LOG2_E) }
#[inline(always)] pub fn log(x: f32) -> f32 { log2(x) * std::f32::consts::LN_2 }
#[inline(always)] pub fn pow(x: f32, y: f32) -> f32 { let p = y * log2(x); selv(y == 0., 1., exp2(p)) }
/// (sine, cosine)
#[inline(always)]
pub fn sincos(x: f32) -> (f32, f32) {
    let x = clamp(x, -1e7, 1e7);
    let q = (x * std::f32::consts::FRAC_2_PI).round_ties_even();
    let r = ((x - q * 1.570_312_5) - q * 4.837_512_969_97e-4) - q * 7.549_789_948_768_648e-8;
    let z = r * r;
    let s = r + r * z * (-1.666_665_5e-1 + z * (8.332_161e-3 + z * -1.951_529_6e-4));
    let c = 1. - 0.5 * z + z * z * (4.166_664_6e-2 + z * (-1.388_731_6e-3 + z * 2.443_315_7e-5));
    let q = int(q);
    let odd = mask(q & 1 != 0);
    let (s, c) = (sel(odd, b(c), b(s)), sel(odd, b(s), b(c)));
    (f(s ^ ((q as u32 & 2) << 30)), f(c ^ (((q as u32).wrapping_add(1) & 2) << 30)))
}
#[inline(always)] pub fn sin(x: f32) -> f32 { sincos(x).0 }
#[inline(always)] pub fn cos(x: f32) -> f32 { sincos(x).1 }
#[inline(always)] pub fn tan(x: f32) -> f32 { let (s, c) = sincos(x); s / c }
#[inline(always)]
pub fn atan(x: f32) -> f32 {
    let a = x.abs();
    let (far, mid) = (a > 2.414_213_6, a > 0.414_213_57);
    let n = selv(far, -1., selv(mid, a - 1., a));
    let d = selv(far, a, selv(mid, a + 1., 1.));
    let t = n / d;
    let z = t * t;
    let r = selv(far, std::f32::consts::FRAC_PI_2, selv(mid, std::f32::consts::FRAC_PI_4, 0.)) + t + t * z * (-3.333_295e-1 + z * (1.997_771_1e-1 + z * (-1.387_768_6e-1 + z * 8.053_744_5e-2)));
    f(b(r) | b(x) & 0x8000_0000)
}
#[inline(always)]
pub fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let (lo, hi) = (min(ax, ay), max(ax, ay));
    let a = atan(selv(hi == 0., 0., lo / hi));
    let a = selv(ay > ax, std::f32::consts::FRAC_PI_2 - a, a);
    let a = selv(x < 0., std::f32::consts::PI - a, a);
    f(b(a) | b(y) & 0x8000_0000)
}
#[inline(always)]
pub fn asin(x: f32) -> f32 {
    let a = x.abs();
    let big = a > 0.5;
    let z = selv(big, 0.5 * (1. - a), a * a);
    let t = selv(big, z.sqrt(), a);
    let r = t + t * z * (1.666_675_2e-1 + z * (7.495_3e-2 + z * (4.547_002_6e-2 + z * (2.418_131e-2 + z * 4.216_32e-2))));
    let r = selv(big, std::f32::consts::FRAC_PI_2 - 2. * r, r);
    f(b(r) | b(x) & 0x8000_0000)
}
#[inline(always)] pub fn acos(x: f32) -> f32 { std::f32::consts::FRAC_PI_2 - asin(x) }
#[inline(always)] pub fn sinh(x: f32) -> f32 { let e = exp(x); selv(x.abs() < 0.1, x + x * x * x / 6., 0.5 * (e - 1. / e)) }
#[inline(always)] pub fn cosh(x: f32) -> f32 { let e = exp(x.abs()); 0.5 * (e + 1. / e) }
#[inline(always)] pub fn tanh(x: f32) -> f32 { let x = clamp(x, -9.2, 9.2); let e = exp(2. * x); selv(x.abs() < 0.02, x - x * x * x / 3., (e - 1.) / (e + 1.)) }
#[inline(always)] pub fn asinh(x: f32) -> f32 { let a = x.abs(); let r = log(a + (a * a + 1.).sqrt()); f(b(selv(a < 0.02, a - a * a * a / 6., r)) | b(x) & 0x8000_0000) }
#[inline(always)] pub fn acosh(x: f32) -> f32 { log(x + (x * x - 1.).sqrt()) }
#[inline(always)] pub fn atanh(x: f32) -> f32 { selv(x.abs() < 0.02, x + x * x * x / 3., 0.5 * log((1. + x) / (1. - x))) }

pub fn half(v: u32) -> f32 {
    let (s, e, m) = ((v >> 15 & 1) << 31, v >> 10 & 31, v & 0x3ff);
    if e == 0 { return f(b(m as f32 * f(0x3380_0000)) | s); }
    f(s | if e == 31 { 0x7f80_0000 | m << 13 } else { (e + 112) << 23 | m << 13 })
}
pub fn to_half(x: f32) -> u32 {
    let u = b(x);
    let (s, a) = (u >> 16 & 0x8000, u & 0x7fff_ffff);
    if a > 0x7f80_0000 { return s | 0x7e00; }
    if a >= 0x4780_0000 { return s | 0x7c00; }
    if a < 0x3880_0000 { return s | (f(a) * 16_777_216.).round_ties_even() as u32; }
    let r = a - 0x3800_0000;
    // to the nearest, ties to even
    s | ((r + 0xfff + (r >> 13 & 1)) >> 13)
}
/// An unsigned float with `m` bits of mantissa and five of exponent
pub fn small(v: u32, m: u32) -> f32 { half(v << (10 - m)) }
pub fn to_small(x: f32, m: u32) -> u32 { if !(x > 0.) { return if x.is_nan() { (31 << m) | 1 } else { 0 }; } let h = to_half(min(x, 65024.)); let s = 10 - m; (h + (1 << s >> 1)) >> s }
pub fn srgb(v: f32) -> f32 { if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }
pub fn to_srgb(v: f32) -> f32 { if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 } }

#[cfg(test)]
mod tests {
    use super::*;
    /// Compared with the library of the host: how far off at most, absolute or relative to the result
    #[test]
    fn good_enough() {
        let near = |n: &str, x: f32, got: f32, want: f64, tol: f64| { let d = (got as f64 - want).abs() / want.abs().max(1.); assert!(d < tol, "{n}({x}) = {got}, not {want}"); };
        for i in -20000..20000 {
            let x = i as f32 * 0.0037;
            let d = x as f64;
            near("sin", x, sin(x), d.sin(), 3e-7); near("cos", x, cos(x), d.cos(), 3e-7);
            near("atan", x, atan(x), d.atan(), 3e-7);
            if x.abs() < 40. { near("exp", x, exp(x), d.exp(), 4e-6); near("exp2", x, exp2(x), d.exp2(), 3e-7); }
            if x > 0. { near("log2", x, log2(x), d.log2(), 3e-7); near("pow", x, pow(x, 2.3), d.powf(2.3), 4e-6); }
            let u = i as f32 / 20000.;
            near("asin", u, asin(u), (u as f64).asin(), 5e-7); near("acos", u, acos(u), (u as f64).acos(), 5e-7);
            near("atan2", x, atan2(u, x), (u as f64).atan2(d), 5e-7);
            if x.abs() < 8. { near("tanh", x, tanh(x), d.tanh(), 2e-6); near("sinh", x, sinh(x), d.sinh(), 6e-6); }
        }
        assert_eq!((exp2(0.), exp2(1.), exp2(-3.), log2(8.), log2(1.), sin(0.), cos(0.)), (1., 2., 0.125, 3., 0., 0., 1.));
        for h in 0..0x7c00u32 { assert_eq!(to_half(half(h)), h); assert_eq!(to_half(half(h | 0x8000)), h | 0x8000); }
        assert_eq!((to_small(small(1000, 6), 6), to_small(1., 6)), (1000, 15 << 6));
    }
}
