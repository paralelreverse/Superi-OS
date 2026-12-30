//! Lines of pixels with AVX2, for processors that have it (`gl::exec::avx`). Each of these gives the same numbers, bit for bit, as the plain
//! way in `paint.rs` and `canvas.rs`, which stays for all others; the tests there compare both.
use std::arch::x86_64::*;

/// Is it there? `TINYDROID_NOAVX` says no.
#[inline(always)]
pub fn have() -> bool {
    #[cfg(test)]
    if OFF.with(|o| o.get()) { return false; }
    crate::gl::exec::avx()
}
#[cfg(test)]
thread_local! { static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// The same as on a processor without it
#[cfg(test)]
pub fn without<X>(f: impl FnOnce() -> X) -> X { OFF.with(|o| o.set(true)); let x = f(); OFF.with(|o| o.set(false)); x }

/// Bytes of `a` and `b`, `k` of 256 parts of the second, `half` is added before the lower bits go. Returns how many: all, or none if there are not even 32
#[target_feature(enable = "avx2")]
pub unsafe fn mix(a: &[u8], b: &[u8], k: u16, half: u16, o: &mut [u8]) -> usize {
    let n = a.len().min(b.len()).min(o.len());
    if n < 32 { return 0; }
    let (z, k, half) = (_mm256_setzero_si256(), _mm256_set1_epi16(k as i16), _mm256_set1_epi16(half as i16));
    let mut i = 0;
    loop {
        let (u, v) = (_mm256_loadu_si256(a.as_ptr().add(i) as *const __m256i), _mm256_loadu_si256(b.as_ptr().add(i) as *const __m256i));
        // 256 a + (b - a) k: what is too big for 16 bits on the way comes back
        let f = |high: __m256i, a: __m256i, b: __m256i| _mm256_srli_epi16(_mm256_add_epi16(_mm256_add_epi16(high, half), _mm256_mullo_epi16(_mm256_sub_epi16(b, a), k)), 8);
        let l = f(_mm256_unpacklo_epi8(z, u), _mm256_unpacklo_epi8(u, z), _mm256_unpacklo_epi8(v, z));
        let h = f(_mm256_unpackhi_epi8(z, u), _mm256_unpackhi_epi8(u, z), _mm256_unpackhi_epi8(v, z));
        _mm256_storeu_si256(o.as_mut_ptr().add(i) as *mut __m256i, _mm256_packus_epi16(l, h));
        if i + 32 == n { return n; }
        // the last ones once more with some of those before them
        i = (i + 32).min(n - 32);
    }
}
/// These bytes are needed soon.
#[inline(always)]
pub fn soon(s: &[u8]) { for c in s.chunks(64) { unsafe { _mm_prefetch::<_MM_HINT_T0>(c.as_ptr() as *const i8) } } }
/// Four pairs of neighbours: at these places, both of the first two in the lower half
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn pairs(t: *const u32, i: [usize; 4]) -> __m256i {
    let two = |a: usize, b: usize| _mm_castpd_si128(_mm_loadh_pd(_mm_castsi128_pd(_mm_loadl_epi64(t.add(a) as *const __m128i)), t.add(b) as *const f64));
    // first all left ones, then all right ones
    _mm256_shuffle_epi32::<0xd8>(_mm256_inserti128_si256::<1>(_mm256_castsi128_si256(two(i[0], i[1])), two(i[2], i[3])))
}
/// How much of the right one, for each part of pixels 0 1 4 5 and 2 3 6 7, out of the places of all eight
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn shares(p: __m256i) -> (__m256i, __m256i) {
    let x = _mm256_setr_epi8(1, -1, 1, -1, 1, -1, 1, -1, 5, -1, 5, -1, 5, -1, 5, -1, 1, -1, 1, -1, 1, -1, 1, -1, 5, -1, 5, -1, 5, -1, 5, -1);
    let y = _mm256_setr_epi8(9, -1, 9, -1, 9, -1, 9, -1, 13, -1, 13, -1, 13, -1, 13, -1, 9, -1, 9, -1, 9, -1, 9, -1, 13, -1, 13, -1, 13, -1, 13, -1);
    (_mm256_shuffle_epi8(p, x), _mm256_shuffle_epi8(p, y))
}
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn eight(p: u32, step: u32) -> (__m256i, __m256i) {
    let k = _mm256_mullo_epi32(_mm256_set1_epi32(step as i32), _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7));
    (_mm256_add_epi32(_mm256_set1_epi32(p as i32), k), _mm256_set1_epi32(step.wrapping_mul(8) as i32))
}
#[inline(always)]
fn places(p: u32, step: u32) -> [usize; 8] { std::array::from_fn(|k| (p.wrapping_add(step.wrapping_mul(k as u32)) >> 16) as usize) }
/// The middle of `stretch`: `out` has a multiple of eight, and all places and their right neighbours are in `t`.
#[target_feature(enable = "avx2")]
pub unsafe fn some(t: &[u32], mut p: u32, step: u32, out: &mut [u32]) {
    let z = _mm256_setzero_si256();
    let (mut at, more) = eight(p, step);
    let t = t.as_ptr();
    for o in out.chunks_exact_mut(8) {
        let i = places(p, step);
        let (x, y) = (pairs(t, [i[0], i[1], i[4], i[5]]), pairs(t, [i[2], i[3], i[6], i[7]]));
        let (fx, fy) = shares(at);
        let f = |v: __m256i, f: __m256i| _mm256_srli_epi16(_mm256_add_epi16(_mm256_unpacklo_epi8(z, v), _mm256_mullo_epi16(_mm256_sub_epi16(_mm256_unpackhi_epi8(v, z), _mm256_unpacklo_epi8(v, z)), f)), 8);
        _mm256_storeu_si256(o.as_mut_ptr() as *mut __m256i, _mm256_packus_epi16(f(x, fx), f(y, fy)));
        p = p.wrapping_add(step.wrapping_mul(8));
        at = _mm256_add_epi32(at, more);
    }
}
/// The same from two lines, `fv` of 256 parts of the second, of which only what is wanted is mixed
#[target_feature(enable = "avx2")]
pub unsafe fn both(a: &[u32], b: &[u32], fv: u32, mut p: u32, step: u32, out: &mut [u32]) {
    let z = _mm256_setzero_si256();
    let v = _mm256_set1_epi16(fv as i16);
    let (mut at, more) = eight(p, step);
    let (a, b) = (a.as_ptr(), b.as_ptr());
    for o in out.chunks_exact_mut(8) {
        let i = places(p, step);
        let (fx, fy) = shares(at);
        let four = |i: [usize; 4], f: __m256i| {
            let (u, w) = (pairs(a, i), pairs(b, i));
            let down = |high: __m256i, a: __m256i, b: __m256i| _mm256_srli_epi16(_mm256_add_epi16(high, _mm256_mullo_epi16(_mm256_sub_epi16(b, a), v)), 8);
            let l = down(_mm256_unpacklo_epi8(z, u), _mm256_unpacklo_epi8(u, z), _mm256_unpacklo_epi8(w, z));
            let r = down(_mm256_unpackhi_epi8(z, u), _mm256_unpackhi_epi8(u, z), _mm256_unpackhi_epi8(w, z));
            down2(l, r, f)
        };
        let (x, y) = (four([i[0], i[1], i[4], i[5]], fx), four([i[2], i[3], i[6], i[7]], fy));
        _mm256_storeu_si256(o.as_mut_ptr() as *mut __m256i, _mm256_packus_epi16(x, y));
        p = p.wrapping_add(step.wrapping_mul(8));
        at = _mm256_add_epi32(at, more);
    }
}
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn down2(l: __m256i, r: __m256i, f: __m256i) -> __m256i { _mm256_srli_epi16(_mm256_add_epi16(_mm256_slli_epi16(l, 8), _mm256_mullo_epi16(_mm256_sub_epi16(r, l), f)), 8) }

/// A line of video in groups of 32 and one of sixteen, with the numbers of `Yuv::rest`. `c`: offset and factor of luma, V to red, U and V to green, U to blue. Returns how much that is
#[target_feature(enable = "avx2")]
pub unsafe fn video(c: [i16; 6], y: &[u8], u: &[u8], v: &[u8], out: &mut [u32]) -> usize {
    let [y0, ky, krv, kgu, kgv, kbu] = c.map(|v| _mm256_set1_epi16(v));
    let (eight, half, solid) = (_mm256_set1_epi16(8), _mm_set1_epi8(-128), _mm256_set1_epi16(0xff00u16 as i16));
    // chroma: a sample and the mean of it and the next one, in turns
    let wide = |s: *const u8| {
        let a = |p: *const u8| _mm_unpacklo_epi8(_mm_setzero_si128(), _mm_xor_si128(_mm_loadl_epi64(p as *const __m128i), half));
        let a0 = a(s);
        let m = _mm_add_epi16(_mm_srai_epi16(a0, 1), _mm_srai_epi16(a(s.add(1)), 1));
        _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(_mm_unpacklo_epi16(a0, m)), _mm_unpackhi_epi16(a0, m))
    };
    let (n, m) = (out.len().min(y.len()), u.len().min(v.len()));
    let mut at = 0;
    let z = _mm256_setzero_si256();
    // pixels 0..8 and 16..24, and those between and behind them, as they lie when bytes become numbers of 16 bits
    let twice = |s: *const u8| {
        let a = |p: *const u8| _mm256_slli_epi16(_mm256_cvtepi8_epi16(_mm_xor_si128(_mm_loadu_si128(p as *const __m128i), half)), 8);
        let a0 = a(s);
        let m = _mm256_add_epi16(_mm256_srai_epi16(a0, 1), _mm256_srai_epi16(a(s.add(1)), 1));
        (_mm256_unpacklo_epi16(a0, m), _mm256_unpackhi_epi16(a0, m))
    };
    while at + 32 <= n && at / 2 + 17 <= m {
        let l = _mm256_loadu_si256(y.as_ptr().add(at) as *const __m256i);
        let luma = |l: __m256i| _mm256_add_epi16(_mm256_mulhi_epi16(_mm256_slli_epi16(_mm256_sub_epi16(l, y0), 7), ky), eight);
        let (l0, l1) = (luma(_mm256_unpacklo_epi8(l, z)), luma(_mm256_unpackhi_epi8(l, z)));
        let ((u0, u1), (v0, v1)) = (twice(u.as_ptr().add(at / 2)), twice(v.as_ptr().add(at / 2)));
        let red = |l, v| _mm256_srai_epi16(_mm256_add_epi16(l, _mm256_mulhi_epi16(v, krv)), 4);
        let green = |l, u, v| _mm256_srai_epi16(_mm256_sub_epi16(_mm256_sub_epi16(l, _mm256_mulhi_epi16(u, kgu)), _mm256_mulhi_epi16(v, kgv)), 4);
        let blue = |l, u| _mm256_srai_epi16(_mm256_add_epi16(l, _mm256_mulhi_epi16(u, kbu)), 4);
        let (r, g, b, a) = (_mm256_packus_epi16(red(l0, v0), red(l1, v1)), _mm256_packus_epi16(green(l0, u0, v0), green(l1, u1, v1)), _mm256_packus_epi16(blue(l0, u0), blue(l1, u1)), _mm256_set1_epi8(-1));
        let (rg0, rg1, ba0, ba1) = (_mm256_unpacklo_epi8(r, g), _mm256_unpackhi_epi8(r, g), _mm256_unpacklo_epi8(b, a), _mm256_unpackhi_epi8(b, a));
        let (p0, p1, p2, p3) = (_mm256_unpacklo_epi16(rg0, ba0), _mm256_unpackhi_epi16(rg0, ba0), _mm256_unpacklo_epi16(rg1, ba1), _mm256_unpackhi_epi16(rg1, ba1));
        let o = out.as_mut_ptr().add(at) as *mut __m256i;
        _mm256_storeu_si256(o, _mm256_permute2x128_si256::<0x20>(p0, p1));
        _mm256_storeu_si256(o.add(1), _mm256_permute2x128_si256::<0x20>(p2, p3));
        _mm256_storeu_si256(o.add(2), _mm256_permute2x128_si256::<0x31>(p0, p1));
        _mm256_storeu_si256(o.add(3), _mm256_permute2x128_si256::<0x31>(p2, p3));
        at += 32;
    }
    while at + 16 <= n && at / 2 + 9 <= m {
        let l = _mm256_cvtepu8_epi16(_mm_loadu_si128(y.as_ptr().add(at) as *const __m128i));
        let l = _mm256_add_epi16(_mm256_mulhi_epi16(_mm256_slli_epi16(_mm256_sub_epi16(l, y0), 7), ky), eight);
        let (u, v) = (wide(u.as_ptr().add(at / 2)), wide(v.as_ptr().add(at / 2)));
        let top = _mm256_set1_epi16(255);
        let end = |v: __m256i| _mm256_min_epi16(_mm256_max_epi16(_mm256_srai_epi16(v, 4), z), top);
        let r = end(_mm256_add_epi16(l, _mm256_mulhi_epi16(v, krv)));
        let g = end(_mm256_sub_epi16(_mm256_sub_epi16(l, _mm256_mulhi_epi16(u, kgu)), _mm256_mulhi_epi16(v, kgv)));
        let b = end(_mm256_add_epi16(l, _mm256_mulhi_epi16(u, kbu)));
        let (rg, ba) = (_mm256_or_si256(r, _mm256_slli_epi16(g, 8)), _mm256_or_si256(b, solid));
        let (p, q) = (_mm256_unpacklo_epi16(rg, ba), _mm256_unpackhi_epi16(rg, ba));
        let o = out.as_mut_ptr().add(at) as *mut __m256i;
        _mm256_storeu_si256(o, _mm256_permute2x128_si256::<0x20>(p, q));
        _mm256_storeu_si256(o.add(1), _mm256_permute2x128_si256::<0x31>(p, q));
        at += 16;
    }
    at
}

/// Sixteen lines of sixteen bytes, `st` apart, become columns: byte `j` of line `i` goes to byte `i` of line `j`, those `to` apart
pub unsafe fn turn(s: *const u8, st: isize, d: *mut u8, to: isize) {
    let mut r: [__m128i; 16] = std::array::from_fn(|i| _mm_loadu_si128(s.offset(i as isize * st) as *const __m128i));
    // a line and the one eight further on, in turns: after four times everything is where it belongs
    for _ in 0..4 { r = std::array::from_fn(|i| if i & 1 == 0 { _mm_unpacklo_epi8(r[i / 2], r[i / 2 + 8]) } else { _mm_unpackhi_epi8(r[i / 2], r[i / 2 + 8]) }); }
    for (j, r) in r.iter().enumerate() { _mm_storeu_si128(d.offset(j as isize * to) as *mut __m128i, *r); }
}

/// a b / 255, rounded, for sixteen numbers
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn times(a: __m256i, b: __m256i) -> __m256i { _mm256_mulhi_epu16(_mm256_add_epi16(_mm256_mullo_epi16(a, b), _mm256_set1_epi16(128)), _mm256_set1_epi16(257)) }
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn split(v: __m256i) -> (__m256i, __m256i) { let z = _mm256_setzero_si256(); (_mm256_unpacklo_epi8(v, z), _mm256_unpackhi_epi8(v, z)) }
/// The alpha of each pixel in all four of its parts
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn alpha(v: __m256i) -> __m256i { _mm256_shufflehi_epi16::<0xff>(_mm256_shufflelo_epi16::<0xff>(v)) }
/// Eight numbers for coverage, each for the four parts of a pixel, as `split` has them
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn cover(k: u64) -> (__m256i, __m256i) {
    let v = _mm256_cvtepu8_epi32(_mm_cvtsi64_si128(k as i64));
    let v = _mm256_or_si256(v, _mm256_slli_epi32::<16>(v));
    (_mm256_unpacklo_epi32(v, v), _mm256_unpackhi_epi32(v, v))
}
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn over(p: *mut u32, lo: __m256i, hi: __m256i) {
    let all = _mm256_set1_epi16(255);
    let (dl, dh) = split(_mm256_loadu_si256(p as *const __m256i));
    let d = _mm256_packus_epi16(times(dl, _mm256_sub_epi16(all, alpha(lo))), times(dh, _mm256_sub_epi16(all, alpha(hi))));
    _mm256_storeu_si256(p as *mut __m256i, _mm256_add_epi8(d, _mm256_packus_epi16(lo, hi)));
}
#[inline(always)]
unsafe fn cov8(cov: &[u8], i: usize) -> u64 { (cov.as_ptr().add(i) as *const u64).read_unaligned() }
/// `tint` of canvas.rs in groups of eight. Returns how many
#[target_feature(enable = "avx2")]
pub unsafe fn tint(p: *mut u32, cov: &[u8], c: u32) -> usize {
    let n = cov.len() & !7;
    let v = _mm256_set1_epi32(c as i32);
    let ((lo, hi), solid) = (split(v), c >> 24 == 255);
    let mut i = 0;
    while i < n {
        let k = cov8(cov, i);
        if k == !0 { if solid { _mm256_storeu_si256(p.add(i) as *mut __m256i, v); } else { over(p.add(i), lo, hi); } }
        else if k != 0 { let (a, b) = cover(k); over(p.add(i), times(lo, a), times(hi, b)); }
        i += 8;
    }
    n
}
/// `pour` of canvas.rs
#[target_feature(enable = "avx2")]
pub unsafe fn pour(p: *mut u32, s: &[u32], cov: &[u8]) -> usize {
    let n = cov.len().min(s.len()) & !7;
    let top = _mm256_set1_epi32(0xff00_0000u32 as i32);
    let mut i = 0;
    while i < n {
        let k = cov8(cov, i);
        if k != 0 {
            let v = _mm256_loadu_si256(s.as_ptr().add(i) as *const __m256i);
            if k == !0 && _mm256_testc_si256(v, top) != 0 { _mm256_storeu_si256(p.add(i) as *mut __m256i, v); } else if _mm256_testz_si256(v, v) == 0 {
                let (lo, hi) = split(v);
                if k == !0 { over(p.add(i), lo, hi); } else { let (a, b) = cover(k); over(p.add(i), times(lo, a), times(hi, b)); }
            }
        }
        i += 8;
    }
    n
}
/// `quick::mix` of canvas.rs: `fs` and `fd` say how much of the new and of the old one remains, as there
#[target_feature(enable = "avx2")]
pub unsafe fn meet(p: *mut u32, s: &[u32], step: usize, cov: &[u8], mode: u8, (fs, fd): (u8, u8)) -> usize {
    let n = cov.len() & !7;
    let (z, all, one) = (_mm256_setzero_si256(), _mm256_set1_epi16(255), _mm256_set1_epi16(256));
    let part = |v: __m256i, k: u8, o: __m256i| match k { 0 => z, 1 => v, 2 => times(v, alpha(o)), _ => times(v, _mm256_sub_epi16(all, alpha(o))) };
    let colour = _mm256_set1_epi32(s[0] as i32);
    let mut i = 0;
    while i < n {
        let k = cov8(cov, i);
        if k != 0 {
            let s = if step == 0 { colour } else { _mm256_loadu_si256(s.as_ptr().add(i) as *const __m256i) };
            let d = _mm256_loadu_si256(p.add(i) as *const __m256i);
            let ((sl, sh), (dl, dh)) = (split(s), split(d));
            let mut r = if mode == 13 { _mm256_packus_epi16(times(sl, dl), times(sh, dh)) } else { _mm256_packus_epi16(_mm256_add_epi16(part(sl, fs, dl), part(dl, fd, sl)), _mm256_add_epi16(part(sh, fs, dh), part(dh, fd, sh))) };
            if k != !0 {
                let (a, b) = cover(k);
                let (a, b) = (_mm256_add_epi16(a, _mm256_srli_epi16::<7>(a)), _mm256_add_epi16(b, _mm256_srli_epi16::<7>(b)));
                let (rl, rh) = split(r);
                let mix = |d: __m256i, r: __m256i, f: __m256i| _mm256_srli_epi16::<8>(_mm256_add_epi16(_mm256_mullo_epi16(d, _mm256_sub_epi16(one, f)), _mm256_mullo_epi16(r, f)));
                r = _mm256_packus_epi16(mix(dl, rl, a), mix(dh, rh, b));
            }
            _mm256_storeu_si256(p.add(i) as *mut __m256i, r);
        }
        i += 8;
    }
    n
}
/// `ramp4` of paint.rs, eight at a time: `out` has a multiple of that
#[target_feature(enable = "avx2")]
pub unsafe fn ramp(lut: &[u32], t0: f32, st: f32, x: i32, out: &mut [u32]) {
    assert!(lut.len() >= 256);
    let (z, one, k, h) = (_mm256_setzero_ps(), _mm256_set1_ps(1.), _mm256_set1_ps(255.), _mm256_set1_ps(0.5));
    let (a, b) = (_mm256_set1_ps(t0), _mm256_set1_ps(st));
    let mut n = _mm256_add_epi32(_mm256_set1_epi32(x), _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7));
    for o in out.chunks_exact_mut(8) {
        let t = _mm256_add_ps(a, _mm256_mul_ps(b, _mm256_cvtepi32_ps(n)));
        let i = _mm256_cvttps_epi32(_mm256_add_ps(_mm256_mul_ps(_mm256_min_ps(_mm256_max_ps(t, z), one), k), h));
        let i = _mm_packus_epi32(_mm256_castsi256_si128(i), _mm256_extracti128_si256::<1>(i));
        let q = _mm_cvtsi128_si64(_mm_packus_epi16(i, i)) as u64;
        for j in 0..8 { *o.get_unchecked_mut(j) = *lut.get_unchecked((q >> (8 * j) & 255) as usize); }
        n = _mm256_add_epi32(n, _mm256_set1_epi32(8));
    }
}
/// The middle of `pick` of paint.rs, from place `x` on: two lines of 16 bits, `fv` of 256 parts of the second. `out` has a multiple of eight, and all right neighbours are there
#[target_feature(enable = "avx2")]
pub unsafe fn pick(a: &[u16], b: &[u16], fv: u32, mut x: i64, step: i64, out: &mut [u32]) {
    let (f, g) = (_mm256_set1_epi16(fv as i16), _mm256_set1_epi16(256 - fv as i16));
    let (five, six) = (_mm256_set1_epi16(31), _mm256_set1_epi16(63));
    let two = |l: *const u16, i: &[usize; 8]| { let v = |k: usize| (l.add(i[k]) as *const i32).read_unaligned(); _mm256_setr_epi32(v(0), v(1), v(2), v(3), v(4), v(5), v(6), v(7)) };
    let wide5 = |v: __m256i| _mm256_or_si256(_mm256_slli_epi16(v, 3), _mm256_srli_epi16(v, 2));
    let wide6 = |v: __m256i| _mm256_or_si256(_mm256_slli_epi16(v, 2), _mm256_srli_epi16(v, 4));
    // the places are below 65536 here, so 32 bits without a sign hold them
    let (mut at, more) = eight(x as u32, step as u32);
    for o in out.chunks_exact_mut(8) {
        let i: [usize; 8] = std::array::from_fn(|k| (x + step * k as i64 >> 16) as usize);
        let h = _mm256_and_si256(_mm256_srli_epi32(at, 8), _mm256_set1_epi32(255));
        let h = _mm256_or_si256(_mm256_slli_epi32(h, 16), _mm256_sub_epi32(_mm256_set1_epi32(256), h));
        let (u, v) = (two(a.as_ptr(), &i), two(b.as_ptr(), &i));
        let part = |u: __m256i, v: __m256i| _mm256_srli_epi32(_mm256_madd_epi16(_mm256_srli_epi16(_mm256_add_epi16(_mm256_mullo_epi16(u, g), _mm256_mullo_epi16(v, f)), 8), h), 8);
        let r = part(wide5(_mm256_srli_epi16(u, 11)), wide5(_mm256_srli_epi16(v, 11)));
        let c = part(wide6(_mm256_and_si256(_mm256_srli_epi16(u, 5), six)), wide6(_mm256_and_si256(_mm256_srli_epi16(v, 5), six)));
        let e = part(wide5(_mm256_and_si256(u, five)), wide5(_mm256_and_si256(v, five)));
        let c = _mm256_or_si256(_mm256_or_si256(r, _mm256_slli_epi32(c, 8)), _mm256_or_si256(_mm256_slli_epi32(e, 16), _mm256_set1_epi32(0xff00_0000u32 as i32)));
        _mm256_storeu_si256(o.as_mut_ptr() as *mut __m256i, c);
        x += step * 8;
        at = _mm256_add_epi32(at, more);
    }
}
/// `n` pixels of one colour, at least eight
#[target_feature(enable = "avx2")]
pub unsafe fn dye(p: *mut u32, n: usize, c: u32) {
    let v = _mm256_set1_epi32(c as i32);
    let mut i = 0;
    while i + 8 <= n { _mm256_storeu_si256(p.add(i) as *mut __m256i, v); i += 8; }
    _mm256_storeu_si256(p.add(n - 8) as *mut __m256i, v);
}
/// `wide` of canvas.rs: a colour that lets something through on top of `n` pixels, in groups of eight. Returns how many
#[target_feature(enable = "avx2")]
pub unsafe fn veil(p: *mut u32, n: usize, c: u32) -> usize {
    let (v, a) = (_mm256_set1_epi32(c as i32), _mm256_set1_epi16(255 - (c >> 24) as i16));
    let n = n & !7;
    let mut i = 0;
    while i < n {
        let (l, h) = split(_mm256_loadu_si256(p.add(i) as *const __m256i));
        _mm256_storeu_si256(p.add(i) as *mut __m256i, _mm256_add_epi8(_mm256_packus_epi16(times(l, a), times(h, a)), v));
        i += 8;
    }
    n
}
