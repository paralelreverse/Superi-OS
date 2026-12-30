// Parts follow sail-arm, the Arm architecture in the language Sail (BSD-3-Clause-Clear), see NOTICE
//! Numbers with a point exactly as an Arm handles them, for the cases in which this machine does it
//! in another way: what is not a number, and whatever FPCR can ask for (other rounding, no very small
//! numbers, only one kind of NaN). Follows the pseudocode of the architecture, with whole numbers.
//!
//! The functions with an operation in their name take the quick way first.
/// Bits of FPCR that change results: alternative half precision, default NaN, flush to zero, rounding
pub const CARE: u32 = 0x07c0_0000;
const DN: u32 = 1 << 25;
const FZ: u32 = 1 << 24;

/// A format: bits of the fraction, and of the exponent
#[derive(Clone, Copy, PartialEq)]
pub struct Fmt { f: u32, e: u32 }
pub const H: Fmt = Fmt { f: 10, e: 5 };
pub const S: Fmt = Fmt { f: 23, e: 8 };
pub const D: Fmt = Fmt { f: 52, e: 11 };
pub fn fmt(d: bool) -> Fmt { if d { D } else { S } }
impl Fmt {
    fn sign(self) -> u32 { self.f + self.e }
    fn max(self) -> u64 { (1 << self.e) - 1 }
    fn bias(self) -> i32 { (1 << (self.e - 1)) - 1 }
    fn quiet(self) -> u64 { 1 << (self.f - 1) }
    fn inf(self, neg: bool) -> u64 { (neg as u64) << self.sign() | self.max() << self.f }
    fn zero(self, neg: bool) -> u64 { (neg as u64) << self.sign() }
    pub fn nan(self) -> u64 { self.inf(false) | self.quiet() }
    /// The biggest number
    fn most(self, neg: bool) -> u64 { self.inf(neg) - 1 }
    fn of(self, v: f64) -> u64 { if self == D { v.to_bits() } else { (v as f32).to_bits() as u64 } }
}
/// (-1)^neg * m * 2^e, or something else
#[derive(Clone, Copy, PartialEq, Debug)]
enum K { Zero, Num, Inf, Quiet, Loud }
#[derive(Clone, Copy, Debug)]
struct U { k: K, neg: bool, m: u128, e: i32 }
fn open(t: Fmt, v: u64, c: u32) -> U {
    let neg = v >> t.sign() & 1 != 0;
    let (e, f) = (v >> t.f & t.max(), v & ((1 << t.f) - 1));
    if e == t.max() && !(t == H && c >> 26 & 1 != 0) { return U { k: if f == 0 { K::Inf } else if f & t.quiet() != 0 { K::Quiet } else { K::Loud }, neg, m: f as u128, e: 0 }; }
    if e == 0 && (f == 0 || c & FZ != 0 && t != H) { return U { k: K::Zero, neg, m: 0, e: 0 }; }
    let (m, e) = if e == 0 { (f, 1) } else { (f | 1 << t.f, e as i32) };
    U { k: K::Num, neg, m: m as u128, e: e - t.bias() - t.f as i32 }
}
/// Rounding: 0 to the nearest, 1 up, 2 down, 3 to zero as in FPCR; 4 to the nearest, halves away from zero; 5 to odd
fn mode(c: u32) -> u32 { c >> 22 & 3 }
fn up(rm: u32, neg: bool, odd: bool, rest: u128, half: u128) -> bool { match rm { 0 => rest > half || rest == half && odd, 1 => rest != 0 && !neg, 2 => rest != 0 && neg, 3 => false, 4 => rest >= half, _ => rest != 0 && !odd } }
/// m >> n, with the lowest bit set if something was lost
fn jam(m: u128, n: u32) -> u128 { if n == 0 { m } else if n > 127 { (m != 0) as u128 } else { m >> n | (m & ((1 << n) - 1) != 0) as u128 } }
fn round(t: Fmt, neg: bool, m: u128, e: i32, rm: u32, c: u32) -> u64 {
    if m == 0 { return t.zero(neg); }
    let top = e + 127 - m.leading_zeros() as i32;
    let least = 1 - t.bias();
    if top < least && c & FZ != 0 && t != H { return t.zero(neg); }
    let mut q = top.max(least) - t.f as i32;
    let n = q - e;
    let mut v = if n <= 0 { m << -n } else {
        let m = if n > 126 { jam(m, n as u32 - 126) } else { m };
        let n = n.min(126);
        let v = m >> n;
        v + up(rm, neg, v & 1 != 0, m & ((1 << n) - 1), 1 << (n - 1)) as u128
    };
    if v >> (t.f + 1) != 0 { v >>= 1; q += 1; }
    if v >> t.f == 0 { return t.zero(neg) | v as u64; }
    let x = q + t.f as i32 + t.bias();
    let alt = t == H && c >> 26 & 1 != 0;
    if x >= t.max() as i32 + alt as i32 { return if alt { t.zero(neg) | 0x7fff } else if rm == 0 || rm == 4 || rm == 1 && !neg || rm == 2 && neg { t.inf(neg) } else { t.most(neg) }; }
    t.zero(neg) | (x as u64) << t.f | v as u64 & ((1 << t.f) - 1)
}
fn hush(t: Fmt, v: u64, c: u32) -> u64 { if c & DN != 0 { t.nan() } else { v | t.quiet() } }
/// The first of these that is loud, or the first that is quiet
fn nans(t: Fmt, l: &[(U, u64)], c: u32) -> Option<u64> { l.iter().find(|x| x.0.k == K::Loud).or_else(|| l.iter().find(|x| x.0.k == K::Quiet)).map(|x| hush(t, x.1, c)) }
fn norm(m: u128, e: i32) -> (u128, i32) { let n = m.leading_zeros() as i32 - 7; if n >= 0 { (m << n, e - n) } else { (jam(m, -n as u32), e - n) } }
/// a + b, both not zero; `half` says how often to halve the sum before it is rounded
fn plus(t: Fmt, a: (bool, u128, i32), b: (bool, u128, i32), half: i32, c: u32) -> u64 {
    let (ma, ea) = norm(a.1, a.2);
    let (mb, eb) = norm(b.1, b.2);
    let e = ea.max(eb);
    let (ma, mb) = (jam(ma, (e - ea) as u32), jam(mb, (e - eb) as u32));
    let (neg, m) = if a.0 == b.0 { (a.0, ma + mb) } else if ma > mb { (a.0, ma - mb) } else { (b.0, mb - ma) };
    if m == 0 { return t.zero(mode(c) == 2); }
    round(t, neg, m, e - half, mode(c), c)
}
fn soft_add(t: Fmt, a: u64, b: u64, c: u32) -> u64 {
    let (x, y) = (open(t, a, c), open(t, b, c));
    if let Some(v) = nans(t, &[(x, a), (y, b)], c) { return v; }
    match (x.k, y.k) {
        (K::Inf, K::Inf) => if x.neg == y.neg { t.inf(x.neg) } else { t.nan() },
        (K::Inf, _) => t.inf(x.neg), (_, K::Inf) => t.inf(y.neg),
        (K::Zero, K::Zero) => t.zero(if x.neg == y.neg { x.neg } else { mode(c) == 2 }),
        (K::Zero, _) => round(t, y.neg, y.m, y.e, mode(c), c), (_, K::Zero) => round(t, x.neg, x.m, x.e, mode(c), c),
        _ => plus(t, (x.neg, x.m, x.e), (y.neg, y.m, y.e), 0, c),
    }
}
fn soft_sub(t: Fmt, a: u64, b: u64, c: u32) -> u64 { if let Some(v) = nans(t, &[(open(t, a, c), a), (open(t, b, c), b)], c) { return v; } soft_add(t, a, b ^ 1 << t.sign(), c) }
fn soft_mul(t: Fmt, a: u64, b: u64, c: u32) -> u64 {
    let (x, y) = (open(t, a, c), open(t, b, c));
    if let Some(v) = nans(t, &[(x, a), (y, b)], c) { return v; }
    let neg = x.neg != y.neg;
    match (x.k, y.k) { (K::Inf, K::Zero) | (K::Zero, K::Inf) => t.nan(), (K::Inf, _) | (_, K::Inf) => t.inf(neg), (K::Zero, _) | (_, K::Zero) => t.zero(neg), _ => round(t, neg, x.m * y.m, x.e + y.e, mode(c), c) }
}
fn soft_div(t: Fmt, a: u64, b: u64, c: u32) -> u64 {
    let (x, y) = (open(t, a, c), open(t, b, c));
    if let Some(v) = nans(t, &[(x, a), (y, b)], c) { return v; }
    let neg = x.neg != y.neg;
    match (x.k, y.k) {
        (K::Inf, K::Inf) | (K::Zero, K::Zero) => t.nan(), (K::Inf, _) | (_, K::Zero) => t.inf(neg), (K::Zero, _) | (_, K::Inf) => t.zero(neg),
        _ => { let n = x.m.leading_zeros() as i32 - 1; let m = x.m << n; round(t, neg, (m / y.m) << 1 | (m % y.m != 0) as u128, x.e - n - y.e - 1, mode(c), c) }
    }
}
fn soft_sqrt(t: Fmt, a: u64, c: u32) -> u64 {
    let x = open(t, a, c);
    if let Some(v) = nans(t, &[(x, a)], c) { return v; }
    if x.k == K::Zero { return t.zero(x.neg); }
    if x.neg { return t.nan(); }
    if x.k == K::Inf { return t.inf(false); }
    let mut n = x.m.leading_zeros() as i32 - 2;
    if (x.e - n) & 1 != 0 { n -= 1; }
    let m = x.m << n;
    let r = m.isqrt();
    round(t, false, r << 1 | (r * r != m) as u128, (x.e - n) / 2 - 1, mode(c), c)
}
/// a + n * m; for the steps of approximations `half` as in `plus`, and infinity times nothing is a number
fn soft_fma(t: Fmt, a: u64, n: u64, m: u64, half: i32, zero: Option<u64>, c: u32) -> u64 {
    let (z, x, y) = (open(t, a, c), open(t, n, c), open(t, m, c));
    let wild = matches!((x.k, y.k), (K::Inf, K::Zero) | (K::Zero, K::Inf));
    if zero.is_none() && z.k == K::Quiet && wild { return t.nan(); }
    if let Some(v) = nans(t, &[(z, a), (x, n), (y, m)], c) { return v; }
    let neg = x.neg != y.neg;
    if wild { return zero.unwrap_or(t.nan()); }
    let inf = x.k == K::Inf || y.k == K::Inf;
    if z.k == K::Inf { return if inf && z.neg != neg { t.nan() } else { t.inf(z.neg) }; }
    if inf { return t.inf(neg); }
    if x.k == K::Zero || y.k == K::Zero { return if z.k == K::Zero { t.zero(if z.neg == neg { neg } else { mode(c) == 2 }) } else { round(t, z.neg, z.m, z.e - half, mode(c), c) }; }
    let p = (neg, x.m * y.m, x.e + y.e);
    if z.k == K::Zero { return round(t, p.0, p.1, p.2 - half, mode(c), c); }
    plus(t, (z.neg, z.m, z.e), p, half, c)
}

// ---- operations: the quick way if nothing is unusual ----
fn isnan(d: bool, v: u64) -> bool { if d { f64::from_bits(v).is_nan() } else { f32::from_bits(v as u32).is_nan() } }
macro_rules! two { ($n:ident $s:ident |$x:ident, $y:ident| $e:expr) => { #[inline] pub fn $n(d: bool, a: u64, b: u64, c: u32) -> u64 { let r = if d { let ($x, $y) = (f64::from_bits(a), f64::from_bits(b)); ($e).to_bits() } else { let ($x, $y) = (f32::from_bits(a as u32), f32::from_bits(b as u32)); ($e).to_bits() as u64 }; if c & CARE != 0 || isnan(d, r) { $s(fmt(d), a, b, c) } else { r } } } }
two! { add soft_add |x, y| x + y }
two! { sub soft_sub |x, y| x - y }
two! { mul soft_mul |x, y| x * y }
two! { div soft_div |x, y| x / y }
pub fn sqrt(d: bool, a: u64, c: u32) -> u64 { let r = if d { f64::from_bits(a).sqrt().to_bits() } else { f32::from_bits(a as u32).sqrt().to_bits() as u64 }; if c & CARE != 0 || isnan(d, r) { soft_sqrt(fmt(d), a, c) } else { r } }
/// a + n * m
pub fn fma(d: bool, n: u64, m: u64, a: u64, c: u32) -> u64 {
    let r = if d { f64::from_bits(n).mul_add(f64::from_bits(m), f64::from_bits(a)).to_bits() } else { f32::from_bits(n as u32).mul_add(f32::from_bits(m as u32), f32::from_bits(a as u32)).to_bits() as u64 };
    if c & CARE != 0 || isnan(d, r) { soft_fma(fmt(d), a, n, m, 0, None, c) } else { r }
}
pub fn neg(d: bool, a: u64) -> u64 { a ^ 1 << fmt(d).sign() }
pub fn abs(d: bool, a: u64) -> u64 { a & !(1 << fmt(d).sign()) }
fn value(d: bool, a: u64) -> f64 { if d { f64::from_bits(a) } else { f32::from_bits(a as u32) as f64 } }
/// The bigger one (`max`) or the smaller one. With `num` a number is preferred to what is quietly none.
pub fn best(d: bool, a: u64, b: u64, max: bool, num: bool, c: u32) -> u64 {
    let t = fmt(d);
    let (mut a, mut b) = (a, b);
    let (x, y) = (open(t, a, c), open(t, b, c));
    if num && x.k == K::Quiet && y.k != K::Quiet { a = t.inf(max); } else if num && y.k == K::Quiet && x.k != K::Quiet { b = t.inf(max); }
    let (x, y) = (open(t, a, c), open(t, b, c));
    if let Some(v) = nans(t, &[(x, a), (y, b)], c) { return v; }
    if x.k == K::Zero { a = t.zero(x.neg); }
    if y.k == K::Zero { b = t.zero(y.neg); }
    if x.k == K::Zero && y.k == K::Zero { return t.zero(if max { x.neg && y.neg } else { x.neg || y.neg }); }
    if (value(d, a) > value(d, b)) == max { a } else { b }
}
/// N 8, Z 4, C 2, V 1
pub fn cmp(d: bool, a: u64, b: u64, c: u32) -> u32 {
    let (x, y) = if c & FZ != 0 { let f = |v| { let u = open(fmt(d), v, c); if u.k == K::Zero { 0. } else { value(d, v) } }; (f(a), f(b)) } else { (value(d, a), value(d, b)) };
    if x.is_nan() || y.is_nan() { 3 } else if x == y { 6 } else if x < y { 8 } else { 2 }
}
/// Product, where infinity times nothing is two
pub fn mulx(d: bool, a: u64, b: u64, c: u32) -> u64 { let t = fmt(d); let (x, y) = (open(t, a, c), open(t, b, c)); if matches!((x.k, y.k), (K::Inf, K::Zero) | (K::Zero, K::Inf)) { return t.of(if x.neg != y.neg { -2. } else { 2. }); } mul(d, a, b, c) }
/// 2 - a * b and (3 - a * b) / 2, rounded once
pub fn recps(d: bool, a: u64, b: u64, c: u32) -> u64 { let t = fmt(d); soft_fma(t, t.of(2.), neg(d, a), b, 0, Some(t.of(2.)), c) }
pub fn rsqrts(d: bool, a: u64, b: u64, c: u32) -> u64 { let t = fmt(d); soft_fma(t, t.of(3.), neg(d, a), b, 1, Some(t.of(1.5)), c) }
/// From one format to another
pub fn convert(from: Fmt, to: Fmt, v: u64, odd: bool, c: u32) -> u64 {
    let x = open(from, v, c);
    let alt = to == H && c >> 26 & 1 != 0;
    match x.k {
        K::Quiet | K::Loud => {
            if alt { return to.zero(x.neg); }
            if c & DN != 0 { return to.nan(); }
            let f = if from.f > to.f { (x.m as u64) >> (from.f - to.f) } else { (x.m as u64) << (to.f - from.f) };
            to.inf(x.neg) | f | to.quiet()
        }
        K::Inf => if alt { to.zero(x.neg) | 0x7fff } else { to.inf(x.neg) },
        K::Zero => to.zero(x.neg),
        K::Num => round(to, x.neg, x.m, x.e, if odd { 5 } else { mode(c) }, c),
    }
}
/// To a whole number that stays a number with a point. `rm` as in `mode`, None: as FPCR says
pub fn whole(d: bool, a: u64, rm: Option<u32>, c: u32) -> u64 {
    let t = fmt(d);
    let x = open(t, a, c);
    if let Some(v) = nans(t, &[(x, a)], c) { return v; }
    if x.k == K::Zero { return t.zero(x.neg); }
    if x.k == K::Inf || x.e >= 0 { return a; }
    let rm = rm.unwrap_or(mode(c));
    let n = (-x.e) as u32;
    let v = if n > 126 { up(rm, x.neg, false, 1, 2) as u128 } else { let v = x.m >> n; v + up(rm, x.neg, v & 1 != 0, x.m & ((1 << n) - 1), 1 << (n - 1)) as u128 };
    if v == 0 { t.zero(x.neg) } else { round(t, x.neg, v, 0, 0, 0) }
}
/// To a whole number of 32 or 64 bits, after multiplying by 2^fb; what does not fit becomes the nearest that does.
pub fn to_int(d: bool, a: u64, fb: u32, rm: u32, signed: bool, wide: bool, c: u32) -> u64 {
    let x = open(fmt(d), a, c);
    let bits = if wide { 64 } else { 32 };
    let (lo, hi) = if signed { (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1) } else { (0, (1i128 << bits) - 1) };
    let v = match x.k {
        K::Quiet | K::Loud | K::Zero => 0,
        K::Inf => if x.neg { lo } else { hi },
        K::Num => {
            let e = x.e + fb as i32;
            let m = if e >= 0 { if e > 70 { 1 << 100 } else { x.m << e } } else if e < -126 { up(rm, x.neg, false, 1, 2) as u128 } else { let n = -e; let v = x.m >> n; v + up(rm, x.neg, v & 1 != 0, x.m & ((1 << n) - 1), 1 << (n - 1)) as u128 };
            (if x.neg { -(m as i128) } else { m as i128 }).clamp(lo, hi)
        }
    };
    if wide { v as u64 } else { v as u32 as u64 }
}
/// A whole number divided by 2^fb
pub fn from_int(d: bool, v: i128, fb: u32, c: u32) -> u64 { round(fmt(d), v < 0, v.unsigned_abs(), -(fb as i32), mode(c), c & !FZ) }
/// First guess for 1 / a: eight bits are right
pub fn recpe(d: bool, a: u64, c: u32) -> u64 {
    let t = fmt(d);
    let x = open(t, a, c);
    if let Some(v) = nans(t, &[(x, a)], c) { return v; }
    if x.k == K::Inf { return t.zero(x.neg); }
    if x.k == K::Zero { return t.inf(x.neg); }
    let f = a & ((1 << t.f) - 1);
    let e = (a >> t.f & t.max()) as i32;
    // so small that the result does not fit
    if e == 0 && f >> (t.f - 2) == 0 { return if match mode(c) { 0 => true, 1 => !x.neg, 2 => x.neg, _ => false } { t.inf(x.neg) } else { t.most(x.neg) }; }
    let top = 2 * t.bias() - 1;
    if c & FZ != 0 && e >= top { return t.zero(x.neg); }
    // the fraction with 52 bits
    let mut f = f << (52 - t.f);
    let mut e = e;
    if e == 0 { if f >> 51 == 0 { e = -1; f = f << 2 & ((1 << 52) - 1); } else { f = f << 1 & ((1 << 52) - 1); } }
    let s = 0x100 | f >> 44;
    let r = { let a = s * 2 + 1; let b = (1u64 << 19) / a; (b + 1) / 2 };
    let e = top - e;
    let mut f = (r & 0xff) << 44;
    let mut e = e;
    if e == 0 { f = 1 << 51 | f >> 1; } else if e == -1 { f = 1 << 50 | f >> 2; e = 0; }
    t.zero(x.neg) | (e as u64) << t.f | f >> (52 - t.f)
}
fn guess(mut a: u64) -> u64 { a = if a < 256 { a * 2 + 1 } else { (a >> 1 << 1) + 1 << 1 }; let mut b = 512; while a * (b + 1) * (b + 1) < 1 << 28 { b += 1; } (b + 1) / 2 }
/// First guess for 1 / sqrt(a)
pub fn rsqrte(d: bool, a: u64, c: u32) -> u64 {
    let t = fmt(d);
    let x = open(t, a, c);
    if let Some(v) = nans(t, &[(x, a)], c) { return v; }
    if x.k == K::Zero { return t.inf(x.neg); }
    if x.neg { return t.nan(); }
    if x.k == K::Inf { return 0; }
    let mut f = (a & ((1 << t.f) - 1)) << (52 - t.f);
    let mut e = (a >> t.f & t.max()) as i32;
    if e == 0 { while f >> 51 & 1 == 0 { f = f << 1 & ((1 << 52) - 1); e -= 1; } f = f << 1 & ((1 << 52) - 1); }
    let s = if e & 1 == 0 { 0x100 | f >> 44 } else { 0x80 | f >> 45 };
    let e = (3 * t.bias() - 1 - e) >> 1;
    (e as u64) << t.f | (guess(s) & 0xff) << (t.f - 8)
}
/// The same for fractions of 32 bits without a sign
pub fn urecpe(a: u32) -> u32 { if a >> 31 == 0 { return !0; } let a = (a >> 23) as u64 * 2 + 1; let b = (1u64 << 19) / a; ((b + 1) / 2 << 23) as u32 }
pub fn ursqrte(a: u32) -> u32 { if a >> 30 == 0 { return !0; } (guess((a >> 23) as u64) << 23) as u32 }
/// The power of two nearest to 1 / a, for dividing in steps
pub fn recpx(d: bool, a: u64, c: u32) -> u64 { let t = fmt(d); let x = open(t, a, c); if let Some(v) = nans(t, &[(x, a)], c) { return v; } let e = a >> t.f & t.max(); t.zero(x.neg) | (if e == 0 { t.max() - 1 } else { !e & t.max() }) << t.f }
