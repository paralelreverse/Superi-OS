//! The inner loops for x86-64, up to 16 samples at a time. SSE4.1 is there on every one that this program is built for (.cargo/config.toml).
//! Every function first makes sure of what it is going to read and write, once for all lines.
use super::*;
use std::arch::x86_64::*;

#[inline(always)] unsafe fn load(p: *const u8) -> __m128i { _mm_loadu_si128(p as *const __m128i) }
#[inline(always)] unsafe fn low(p: *const u8) -> __m128i { _mm_loadl_epi64(p as *const __m128i) }
#[inline(always)] unsafe fn get(p: *const i16) -> __m128i { _mm_loadu_si128(p as *const __m128i) }
#[inline(always)] unsafe fn set(p: *mut i16, v: __m128i) { _mm_storeu_si128(p as *mut __m128i, v) }
/// Two numbers of 8 bits, or of 16, again and again
#[inline(always)] unsafe fn pair8(a: i16, b: i16) -> __m128i { _mm_set1_epi16((a as u8 as u16 | (b as u8 as u16) << 8) as i16) }
#[inline(always)] unsafe fn pair(a: i16, b: i16) -> __m128i { _mm_set1_epi32((a as u16 as u32 | (b as u16 as u32) << 16) as i32) }
/// Lines of `w` samples from `o` on, `h` of them, are in there.
#[inline(always)] fn sure(len: usize, o: usize, st: usize, w: usize, h: usize) { assert!(h > 0 && o + (h - 1) * st + w <= len); }
/// Write the first w of 8 samples.
#[inline(always)] unsafe fn tail(d: *mut u8, v: __m128i, w: usize) {
    match w { 8.. => _mm_storel_epi64(d as *mut __m128i, v), 4..=7 => { (d as *mut i32).write_unaligned(_mm_cvtsi128_si32(v)); if w == 6 { (d.add(4) as *mut i16).write_unaligned(_mm_extract_epi16::<2>(v) as i16); } } _ => (d as *mut i16).write_unaligned(_mm_extract_epi16::<0>(v) as i16) }
}

pub fn full(d: &mut [i16], s: &[u8], o: usize, st: usize, w: usize, h: usize) {
    let w = w.next_multiple_of(8);
    sure(s.len(), o, st, w, h); sure(d.len(), 0, 64, w, h);
    unsafe { for y in 0..h { for x in (0..w).step_by(8) { set(d.as_mut_ptr().add(y * 64 + x), _mm_slli_epi16::<6>(_mm_cvtepu8_epi16(low(s.as_ptr().add(o + y * st + x))))); } } }
}
pub fn across<const N: usize>(d: &mut [i16], s: &[u8], o: usize, st: usize, w: usize, h: usize, k: &[i16; N]) {
    let w = w.next_multiple_of(8);
    let o = o + 1 - N / 2;
    sure(s.len(), o, st, w + 8, h); sure(d.len(), 0, 64, w, h);
    unsafe {
        // samples next to each other, from 0, 2, 4 and 6 on
        let at = |i: i8| _mm_setr_epi8(i, i + 1, i + 1, i + 2, i + 2, i + 3, i + 3, i + 4, i + 4, i + 5, i + 5, i + 6, i + 6, i + 7, i + 7, i + 8);
        let m: [__m128i; 4] = [at(0), at(2), at(4), at(6)];
        let c: [__m128i; 4] = std::array::from_fn(|i| if i * 2 < N { pair8(k[i * 2], k[i * 2 + 1]) } else { _mm_setzero_si128() });
        for y in 0..h {
            for x in (0..w).step_by(8) {
                let v = load(s.as_ptr().add(o + y * st + x));
                let mut t = _mm_maddubs_epi16(_mm_shuffle_epi8(v, m[0]), c[0]);
                for i in 1..N / 2 { t = _mm_add_epi16(t, _mm_maddubs_epi16(_mm_shuffle_epi8(v, m[i]), c[i])); }
                set(d.as_mut_ptr().add(y * 64 + x), t);
            }
        }
    }
}
pub fn down<const N: usize>(d: &mut [i16], s: &[u8], o: usize, st: usize, w: usize, h: usize, k: &[i16; N]) {
    let w = w.next_multiple_of(8);
    let o = o - (N / 2 - 1) * st;
    sure(s.len(), o, st, w, h + N - 1); sure(d.len(), 0, 64, w, h);
    unsafe {
        let c: [__m128i; 4] = std::array::from_fn(|i| if i * 2 < N { pair8(k[i * 2], k[i * 2 + 1]) } else { _mm_setzero_si128() });
        for x in (0..w).step_by(8) {
            let r = |y: usize| low(s.as_ptr().add(o + y * st + x));
            // lines in pairs; every second result uses the same ones
            let mut l: [__m128i; 8] = std::array::from_fn(|i| if i < N - 1 { r(i) } else { _mm_setzero_si128() });
            for y in 0..h {
                l[N - 1] = r(y + N - 1);
                let mut t = _mm_maddubs_epi16(_mm_unpacklo_epi8(l[0], l[1]), c[0]);
                for i in 1..N / 2 { t = _mm_add_epi16(t, _mm_maddubs_epi16(_mm_unpacklo_epi8(l[i * 2], l[i * 2 + 1]), c[i])); }
                set(d.as_mut_ptr().add(y * 64 + x), t);
                for i in 0..N - 1 { l[i] = l[i + 1]; }
            }
        }
    }
}
pub fn down16<const N: usize>(d: &mut [i16], t: &[i16; 64 * 72], w: usize, h: usize, k: &[i16; N]) {
    let w = w.next_multiple_of(8);
    sure(t.len(), 0, 64, w, h + N - 1); sure(d.len(), 0, 64, w, h);
    unsafe {
        let c: [__m128i; 4] = std::array::from_fn(|i| if i * 2 < N { pair(k[i * 2], k[i * 2 + 1]) } else { _mm_setzero_si128() });
        for x in (0..w).step_by(8) {
            let r = |y: usize| get(t.as_ptr().add(y * 64 + x));
            let mut l: [__m128i; 8] = std::array::from_fn(|i| if i < N - 1 { r(i) } else { _mm_setzero_si128() });
            for y in 0..h {
                l[N - 1] = r(y + N - 1);
                let (mut a, mut b) = (_mm_madd_epi16(_mm_unpacklo_epi16(l[0], l[1]), c[0]), _mm_madd_epi16(_mm_unpackhi_epi16(l[0], l[1]), c[0]));
                for i in 1..N / 2 { a = _mm_add_epi32(a, _mm_madd_epi16(_mm_unpacklo_epi16(l[i * 2], l[i * 2 + 1]), c[i])); b = _mm_add_epi32(b, _mm_madd_epi16(_mm_unpackhi_epi16(l[i * 2], l[i * 2 + 1]), c[i])); }
                // the lower 16 bits of each, as they are
                let m = _mm_set1_epi32(0xffff);
                set(d.as_mut_ptr().add(y * 64 + x), _mm_packus_epi32(_mm_and_si128(_mm_srai_epi32::<6>(a), m), _mm_and_si128(_mm_srai_epi32::<6>(b), m)));
                for i in 0..N - 1 { l[i] = l[i + 1]; }
            }
        }
    }
}
pub fn put(d: &mut [u8], st: usize, a: &Way14, w: usize, h: usize) {
    sure(d.len(), 0, st, w, h); sure(a.len(), 0, 64, w.next_multiple_of(8), h);
    unsafe {
        let half = _mm_set1_epi16(32);
        for y in 0..h { for x in (0..w).step_by(8) { let v = _mm_srai_epi16::<6>(_mm_adds_epi16(get(a.as_ptr().add(y * 64 + x)), half)); tail(d.as_mut_ptr().add(y * st + x), _mm_packus_epi16(v, v), w - x); } }
    }
}
pub fn mean(d: &mut [u8], st: usize, a: &Way14, b: &Way14, w: usize, h: usize) {
    sure(d.len(), 0, st, w, h); sure(a.len(), 0, 64, w.next_multiple_of(8), h);
    unsafe {
        let half = _mm_set1_epi16(64);
        for y in 0..h { for x in (0..w).step_by(8) {
            let v = _mm_adds_epi16(_mm_adds_epi16(get(a.as_ptr().add(y * 64 + x)), get(b.as_ptr().add(y * 64 + x))), half);
            tail(d.as_mut_ptr().add(y * st + x), _mm_packus_epi16(_mm_srai_epi16::<7>(v), v), w - x);
        } }
    }
}

/// Rows become columns.
#[inline(always)] unsafe fn turn8(v: [__m128i; 8]) -> [__m128i; 8] {
    let a: [__m128i; 8] = std::array::from_fn(|i| if i & 1 == 0 { _mm_unpacklo_epi16(v[i / 2], v[i / 2 + 4]) } else { _mm_unpackhi_epi16(v[i / 2], v[i / 2 + 4]) });
    let b: [__m128i; 8] = std::array::from_fn(|i| if i & 1 == 0 { _mm_unpacklo_epi16(a[i / 2], a[i / 2 + 4]) } else { _mm_unpackhi_epi16(a[i / 2], a[i / 2 + 4]) });
    std::array::from_fn(|i| if i & 1 == 0 { _mm_unpacklo_epi16(b[i / 2], b[i / 2 + 4]) } else { _mm_unpackhi_epi16(b[i / 2], b[i / 2 + 4]) })
}
/// Eight numbers of 32 bits
type Two = (__m128i, __m128i);
#[inline(always)] unsafe fn plus2(a: Two, b: Two) -> Two { (_mm_add_epi32(a.0, b.0), _mm_add_epi32(a.1, b.1)) }
#[inline(always)] unsafe fn minus2(a: Two, b: Two) -> Two { (_mm_sub_epi32(a.0, b.0), _mm_sub_epi32(a.1, b.1)) }
/// Transform `cols` columns, of which `rows` lines are not zero. The result is turned: a line for each column. n is at least 8.
pub fn pass(s: &[i16; 1024], d: &mut [i16; 1024], n: usize, cols: usize, rows: usize, shift: u32) {
    assert!(matches!(n, 8 | 16 | 32) && cols <= n && rows <= n);
    let step = 32 / n;
    unsafe {
        let zero = _mm_setzero_si128();
        let (half, sh) = (_mm_set1_epi32(1 << (shift - 1)), _mm_cvtsi32_si128(shift as i32));
        for x in (0..cols).step_by(8) {
            let r = |y: usize| if y < rows { get(s.as_ptr().add(y * n + x)) } else { zero };
            // Results of the lines 0, q, 2q ... are those of a transform of half the size; each round adds the lines in between.
            let mut e = [(zero, zero); 32];
            let q = n / 4;
            {
                let (a, b, c, f) = (r(0), r(2 * q), r(q), r(3 * q));
                let mul = |a: __m128i, b: __m128i, k: __m128i| (_mm_madd_epi16(_mm_unpacklo_epi16(a, b), k), _mm_madd_epi16(_mm_unpackhi_epi16(a, b), k));
                let (e0, e1) = (mul(a, b, pair(64, 64)), mul(a, b, pair(64, -64)));
                let (o0, o1) = (mul(c, f, pair(83, 36)), mul(c, f, pair(36, -83)));
                (e[0], e[1], e[2], e[3]) = (plus2(e0, o0), plus2(e1, o1), minus2(e1, o1), minus2(e0, o0));
            }
            let mut m = 8;
            while m <= n {
                let gap = n / m;
                // lines gap, 3 gap, 5 gap ... in pairs, as far as they have something
                let pairs = (rows.saturating_sub(gap)).div_ceil(4 * gap).min(m / 4);
                let mut l = [(zero, zero); 8];
                for i in 0..pairs { let (a, b) = (r(gap * (4 * i + 1)), r(gap * (4 * i + 3))); l[i] = (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b)); }
                for k in 0..m / 2 {
                    let mut o = (zero, zero);
                    for i in 0..pairs {
                        let c = pair(DCT[gap * (4 * i + 1) * step][k], DCT[gap * (4 * i + 3) * step][k]);
                        o = plus2(o, (_mm_madd_epi16(l[i].0, c), _mm_madd_epi16(l[i].1, c)));
                    }
                    let v = e[k];
                    e[k] = plus2(v, o);
                    e[m - 1 - k] = minus2(v, o);
                }
                m *= 2;
            }
            for y in (0..n).step_by(8) {
                let v: [__m128i; 8] = std::array::from_fn(|i| { let a = e[y + i]; _mm_packs_epi32(_mm_sra_epi32(_mm_add_epi32(a.0, half), sh), _mm_sra_epi32(_mm_add_epi32(a.1, half), sh)) });
                let v = turn8(v);
                for i in 0..8 { if x + i < cols { set(d.as_mut_ptr().add((x + i) * n + y), v[i]); } }
            }
        }
    }
}
pub fn four(s: &[i16; 16], d: &mut [i16; 16], m: &M4, shift: i32) {
    unsafe {
        let r = |y: usize| _mm_loadl_epi64(s.as_ptr().add(y * 4) as *const __m128i);
        let (a, b) = (_mm_unpacklo_epi16(r(0), r(1)), _mm_unpacklo_epi16(r(2), r(3)));
        let (half, sh) = (_mm_set1_epi32(1 << (shift - 1)), _mm_cvtsi32_si128(shift));
        let v: [__m128i; 4] = std::array::from_fn(|i| _mm_sra_epi32(_mm_add_epi32(_mm_add_epi32(_mm_madd_epi16(a, pair(m[0][i], m[1][i])), _mm_madd_epi16(b, pair(m[2][i], m[3][i]))), half), sh));
        let (a, b) = (_mm_packs_epi32(v[0], v[1]), _mm_packs_epi32(v[2], v[3]));
        let (c, e) = (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b));
        set(d.as_mut_ptr(), _mm_unpacklo_epi16(c, e));
        set(d.as_mut_ptr().add(8), _mm_unpackhi_epi16(c, e));
    }
}
pub fn plus(d: &mut [u8], st: usize, r: &[i16; 1024], n: usize) {
    sure(d.len(), 0, st, n, n);
    unsafe {
        if n == 4 {
            for y in 0..4 { let p = d.as_mut_ptr().add(y * st) as *mut i32; let v = _mm_adds_epi16(_mm_cvtepu8_epi16(_mm_cvtsi32_si128(p.read_unaligned())), _mm_loadl_epi64(r.as_ptr().add(y * 4) as *const __m128i)); p.write_unaligned(_mm_cvtsi128_si32(_mm_packus_epi16(v, v))); }
            return;
        }
        for y in 0..n { for x in (0..n).step_by(8) { let p = d.as_mut_ptr().add(y * st + x); let v = _mm_adds_epi16(_mm_cvtepu8_epi16(low(p)), get(r.as_ptr().add(y * n + x))); _mm_storel_epi64(p as *mut __m128i, _mm_packus_epi16(v, v)); } }
    }
}
pub fn level(d: &mut [u8], st: usize, n: usize, v: i16) {
    sure(d.len(), 0, st, n, n);
    unsafe {
        let (a, b) = (_mm_set1_epi8(v.clamp(0, 255) as u8 as i8), _mm_set1_epi8((-(v as i32)).clamp(0, 255) as u8 as i8));
        for y in 0..n {
            let p = d.as_mut_ptr().add(y * st);
            if n == 4 { let q = p as *mut i32; q.write_unaligned(_mm_cvtsi128_si32(_mm_subs_epu8(_mm_adds_epu8(_mm_cvtsi32_si128(q.read_unaligned()), a), b))); continue; }
            if n == 8 { _mm_storel_epi64(p as *mut __m128i, _mm_subs_epu8(_mm_adds_epu8(low(p), a), b)); continue; }
            for x in (0..n).step_by(16) { let q = p.add(x); _mm_storeu_si128(q as *mut __m128i, _mm_subs_epu8(_mm_adds_epu8(load(q), a), b)); }
        }
    }
}
pub fn turn(d: &mut [u8], st: usize, t: &[u8; 1024], n: usize) {
    sure(d.len(), 0, st, n, n);
    unsafe {
        if n == 4 {
            let v = _mm_shuffle_epi8(load(t.as_ptr()), _mm_setr_epi8(0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15));
            let a: [i32; 4] = std::mem::transmute(v);
            for y in 0..4 { (d.as_mut_ptr().add(y * st) as *mut i32).write_unaligned(a[y]); }
            return;
        }
        for y in (0..n).step_by(8) { for x in (0..n).step_by(8) {
            let r = |i: usize| low(t.as_ptr().add((x + i) * n + y));
            let (a, b, c, e) = (_mm_unpacklo_epi8(r(0), r(4)), _mm_unpacklo_epi8(r(1), r(5)), _mm_unpacklo_epi8(r(2), r(6)), _mm_unpacklo_epi8(r(3), r(7)));
            let (f, g, h, i) = (_mm_unpacklo_epi8(a, c), _mm_unpackhi_epi8(a, c), _mm_unpacklo_epi8(b, e), _mm_unpackhi_epi8(b, e));
            let o = [_mm_unpacklo_epi8(f, h), _mm_unpackhi_epi8(f, h), _mm_unpacklo_epi8(g, i), _mm_unpackhi_epi8(g, i)];
            for k in 0..4 { let p = d.as_mut_ptr().add((y + 2 * k) * st + x); _mm_storel_epi64(p as *mut __m128i, o[k]); _mm_storel_epi64(p.add(st) as *mut __m128i, _mm_unpackhi_epi64(o[k], o[k])); }
        } }
    }
}
pub fn blend(d: &mut [u8], s: &[u8], f: u32, n: usize) {
    assert!(d.len() >= n && s.len() > n);
    unsafe {
        let (c, half) = (pair8(32 - f as i16, f as i16), _mm_set1_epi16(16));
        if n == 4 {
            let a = |i: usize| _mm_cvtsi32_si128((s.as_ptr().add(i) as *const i32).read_unaligned());
            let v = _mm_srli_epi16::<5>(_mm_add_epi16(_mm_maddubs_epi16(_mm_unpacklo_epi8(a(0), a(1)), c), half));
            (d.as_mut_ptr() as *mut i32).write_unaligned(_mm_cvtsi128_si32(_mm_packus_epi16(v, v)));
            return;
        }
        for x in (0..n).step_by(8) { let v = _mm_srli_epi16::<5>(_mm_add_epi16(_mm_maddubs_epi16(_mm_unpacklo_epi8(low(s.as_ptr().add(x)), low(s.as_ptr().add(x + 1))), c), half)); _mm_storel_epi64(d.as_mut_ptr().add(x) as *mut __m128i, _mm_packus_epi16(v, v)); }
    }
}

/// Do `f` for 16 samples at a time; the last ones, fewer than 16, through a buffer.
#[inline(always)] unsafe fn each(d: &mut [u8], s: [&[u8]; 3], f: impl Fn(__m128i, __m128i, __m128i) -> __m128i) {
    let n = d.len();
    let s = s.map(|s| s[..n].as_ptr());
    let mut i = 0;
    while i + 16 <= n { _mm_storeu_si128(d.as_mut_ptr().add(i) as *mut __m128i, f(load(s[0].add(i)), load(s[1].add(i)), load(s[2].add(i)))); i += 16; }
    if i < n {
        let t: [[u8; 16]; 3] = std::array::from_fn(|k| { let mut t = [0; 16]; std::ptr::copy_nonoverlapping(s[k].add(i), t.as_mut_ptr(), n - i); t });
        let o: [u8; 16] = std::mem::transmute(f(load(t[0].as_ptr()), load(t[1].as_ptr()), load(t[2].as_ptr())));
        d[i..].copy_from_slice(&o[..n - i]);
    }
}
/// The second filter, by shape: how a sample stands to its two neighbours `a` and `b` says which number is added to it.
pub fn edge(d: &mut [u8], s: &[u8], a: &[u8], b: &[u8], off: &[i8; 4]) {
    unsafe {
        let t = _mm_setr_epi8(off[0], off[1], 0, off[2], off[3], 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
        // numbers without a sign are compared as if they had one
        let (top, two) = (_mm_set1_epi8(-128), _mm_set1_epi8(2));
        each(d, [s, a, b], |s, a, b| {
            let (s, a, b) = (_mm_xor_si128(s, top), _mm_xor_si128(a, top), _mm_xor_si128(b, top));
            let sign = |x: __m128i| _mm_sub_epi8(_mm_cmpgt_epi8(x, s), _mm_cmpgt_epi8(s, x));
            let k = _mm_add_epi8(two, _mm_add_epi8(sign(a), sign(b)));
            _mm_xor_si128(_mm_adds_epi8(s, _mm_shuffle_epi8(t, k)), top)
        });
    }
}
/// The same, by brightness: four of 32 steps from `from` on
pub fn band(d: &mut [u8], s: &[u8], from: u8, off: &[i8; 4]) {
    unsafe {
        let t = _mm_setr_epi8(off[0], off[1], off[2], off[3], 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
        let (top, m, from, most) = (_mm_set1_epi8(-128), _mm_set1_epi8(31), _mm_set1_epi8(from as i8), _mm_set1_epi8(15));
        each(d, [s, s, s], |s, _, _| {
            let k = _mm_min_epu8(_mm_and_si128(_mm_sub_epi8(_mm_and_si128(_mm_srli_epi16::<3>(s), m), from), m), most);
            _mm_xor_si128(_mm_adds_epi8(_mm_xor_si128(s, top), _mm_shuffle_epi8(t, k)), top)
        });
    }
}
