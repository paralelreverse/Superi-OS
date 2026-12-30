//! The loops that matter most, by hand for processors with AVX2: reading pictures and putting colours into the tile.
//! They give the same results as those in tex.rs and raster.rs, which everybody else uses.
use super::math::clamp;
use super::raster::{How, Side, Writer};
use super::tex::*;
use std::arch::x86_64::*;

/// Can a picture be read here? Whoever makes a `Snap` asks once.
pub fn fits(t: &Snap) -> bool {
    super::exec::avx() && !super::exec::slow() && matches!(t.dim, super::parse::Dim::D2 | super::parse::Dim::Ext) && t.n > 0 && t.yuv.is_none() && t.swz.is_none() && t.f.class() == Class::Bytes && !t.f.blocks()
        && t.smp.wrap[0] != Wrap::Mirror && t.smp.wrap[1] != Wrap::Mirror && t.lv.iter().all(|l| (l.row as i64) * (l.h as i64) < i32::MAX as i64 - 64)
}
#[inline] #[target_feature(enable = "avx2")]
unsafe fn full(u: __m256, m: Wrap, size: f32) -> __m256 {
    let u = if m == Wrap::Repeat { let c = _mm256_min_ps(_mm256_max_ps(u, _mm256_set1_ps(-1e9)), _mm256_set1_ps(1e9)); _mm256_sub_ps(c, _mm256_floor_ps(c)) } else { _mm256_min_ps(_mm256_max_ps(u, _mm256_setzero_ps()), _mm256_set1_ps(1.)) };
    _mm256_mul_ps(u, _mm256_set1_ps(size))
}
/// The texel next to each place
#[inline] #[target_feature(enable = "avx2")]
unsafe fn near(u: __m256, m: Wrap, size: i32) -> __m256i {
    let i = _mm256_cvttps_epi32(_mm256_add_ps(full(u, m, size as f32), _mm256_set1_ps(TIE)));
    let last = _mm256_set1_epi32(size - 1);
    if m == Wrap::Repeat { _mm256_andnot_si256(_mm256_cmpgt_epi32(i, last), i) } else { _mm256_min_epi32(i, last) }
}
/// The two texels around each place, and how much of the second one
#[inline] #[target_feature(enable = "avx2")]
unsafe fn both(u: __m256, m: Wrap, size: i32) -> (__m256i, __m256i, __m256i) {
    let x = _mm256_sub_ps(full(u, m, size as f32), _mm256_set1_ps(0.5));
    let fx = _mm256_floor_ps(x);
    let w = _mm256_cvttps_epi32(_mm256_mul_ps(_mm256_sub_ps(x, fx), _mm256_set1_ps(256.)));
    let i = _mm256_cvttps_epi32(fx);
    let last = _mm256_set1_epi32(size - 1);
    let (z, one) = (_mm256_setzero_si256(), _mm256_set1_epi32(1));
    if m == Wrap::Repeat { (_mm256_blendv_epi8(_mm256_min_epi32(i, last), last, _mm256_cmpgt_epi32(z, i)), _mm256_and_si256(_mm256_add_epi32(i, one), _mm256_cmpgt_epi32(last, i)), w) }
    else { (_mm256_min_epi32(_mm256_max_epi32(i, z), last), _mm256_min_epi32(_mm256_add_epi32(i, one), last), w) }
}
/// Between two times eight 16-bit values, by `w` of 256, rounded
#[inline] #[target_feature(enable = "avx2")]
unsafe fn between(p: __m256i, q: __m256i, w: __m256i) -> __m256i { _mm256_srli_epi16(_mm256_add_epi16(_mm256_add_epi16(_mm256_slli_epi16(p, 8), _mm256_mullo_epi16(_mm256_sub_epi16(q, p), w)), _mm256_set1_epi16(128)), 8) }
const FF: i32 = 0xff00_0000u32 as i32;
#[inline] #[target_feature(enable = "avx2")]
unsafe fn array(at: __m256i) -> [i32; 8] { std::mem::transmute(at) }
/// The same for both halves
#[inline] #[target_feature(enable = "avx2")]
unsafe fn turn(v: __m256i, o: [i8; 16]) -> __m256i { _mm256_shuffle_epi8(v, _mm256_broadcastsi128_si256(_mm_loadu_si128(o.as_ptr() as *const __m128i))) }
/// What two bytes or less hold as four times eight bits, as `wide` does it. `v` may have more in its upper half.
#[inline] #[target_feature(enable = "avx2")]
unsafe fn widen(f: F, v: __m256i) -> __m256i {
    let ff = _mm256_set1_epi32(FF);
    let part = |s: i32, m: i32| _mm256_and_si256(_mm256_srl_epi32(v, _mm_cvtsi32_si128(s)), _mm256_set1_epi32(m));
    let x5 = |s: i32| { let e = part(s, 31); _mm256_or_si256(_mm256_slli_epi32(e, 3), _mm256_srli_epi32(e, 2)) };
    let or = |a, b, c, d| _mm256_or_si256(_mm256_or_si256(a, _mm256_slli_epi32(b, 8)), _mm256_or_si256(_mm256_slli_epi32(c, 16), d));
    match f {
        F::R8 => _mm256_or_si256(turn(v, [0, -1, -1, -1, 4, -1, -1, -1, 8, -1, -1, -1, 12, -1, -1, -1]), ff),
        F::L8 => _mm256_or_si256(turn(v, [0, 0, 0, -1, 4, 4, 4, -1, 8, 8, 8, -1, 12, 12, 12, -1]), ff),
        F::A8 => _mm256_slli_epi32(v, 24),
        F::Rg8 => _mm256_or_si256(turn(v, [0, 1, -1, -1, 4, 5, -1, -1, 8, 9, -1, -1, 12, 13, -1, -1]), ff),
        F::La8 => turn(v, [0, 0, 0, 1, 4, 4, 4, 5, 8, 8, 8, 9, 12, 12, 12, 13]),
        F::Rgb565 => { let g = part(5, 63); or(x5(11), _mm256_or_si256(_mm256_slli_epi32(g, 2), _mm256_srli_epi32(g, 4)), x5(0), ff) }
        F::Rgb5a1 => or(x5(11), x5(6), x5(1), _mm256_and_si256(_mm256_sub_epi32(_mm256_setzero_si256(), part(0, 1)), ff)),
        F::Rgba4 => { let n = or(part(12, 15), part(8, 15), part(4, 15), _mm256_slli_epi32(part(0, 15), 24)); _mm256_or_si256(n, _mm256_slli_epi32(n, 4)) }
        F::Rgb8 => _mm256_or_si256(v, ff),
        _ => v,
    }
}
/// Eight texels side by side
#[inline] #[target_feature(enable = "avx2")]
unsafe fn row(f: F, z: i32, p: *const u8) -> __m256i {
    match z {
        4 => _mm256_loadu_si256(p as *const __m256i),
        3 => _mm256_or_si256(turn(_mm256_set_m128i(_mm_loadu_si128(p.add(12) as *const __m128i), _mm_loadu_si128(p as *const __m128i)), [0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1]), _mm256_set1_epi32(FF)),
        2 => widen(f, _mm256_cvtepu16_epi32(_mm_loadu_si128(p as *const __m128i))),
        _ => widen(f, _mm256_cvtepu8_epi32(_mm_loadl_epi64(p as *const __m128i))),
    }
}
/// Do these places lie side by side?
#[inline] #[target_feature(enable = "avx2")]
unsafe fn beside(at: __m256i, z: i32) -> bool { _mm256_movemask_epi8(_mm256_cmpeq_epi32(at, _mm256_add_epi32(_mm256_broadcastd_epi32(_mm256_castsi256_si128(at)), _mm256_mullo_epi32(lanes(), _mm256_set1_epi32(z))))) == -1 }
#[inline] #[target_feature(enable = "avx2")]
unsafe fn first(at: __m256i) -> isize { _mm_cvtsi128_si32(_mm256_castsi256_si128(at)) as isize }
/// The texels at eight places
#[inline] #[target_feature(enable = "avx2")]
unsafe fn one(f: F, z: i32, p: *const u8, at: __m256i) -> __m256i {
    if beside(at, z) { return row(f, z, p.offset(first(at))); }
    let a = array(at);
    let v: [u32; 8] = match z { 1 => std::array::from_fn(|k| *p.offset(a[k] as isize) as u32), 2 => std::array::from_fn(|k| (p.offset(a[k] as isize) as *const u16).read_unaligned() as u32), _ => std::array::from_fn(|k| (p.offset(a[k] as isize) as *const u32).read_unaligned()) };
    widen(f, std::mem::transmute(v))
}
/// Those and the ones right of them
#[inline] #[target_feature(enable = "avx2")]
unsafe fn two(f: F, z: i32, p: *const u8, at: __m256i) -> (__m256i, __m256i) {
    let a = array(at);
    if z > 2 {
        let g = |i: usize, j: usize| _mm_unpacklo_epi64(_mm_loadl_epi64(p.offset(a[i] as isize) as *const __m128i), _mm_loadl_epi64(p.offset(a[j] as isize) as *const __m128i));
        let (mut x, mut y) = (_mm256_set_m128i(g(4, 5), g(0, 1)), _mm256_set_m128i(g(6, 7), g(2, 3)));
        if z == 3 { let o = [0, 1, 2, -1, 3, 4, 5, -1, 8, 9, 10, -1, 11, 12, 13, -1]; let ff = _mm256_set1_epi32(FF); (x, y) = (_mm256_or_si256(turn(x, o), ff), _mm256_or_si256(turn(y, o), ff)); }
        let (x, y) = (_mm256_castsi256_ps(x), _mm256_castsi256_ps(y));
        return (_mm256_castps_si256(_mm256_shuffle_ps(x, y, 0x88)), _mm256_castps_si256(_mm256_shuffle_ps(x, y, 0xdd)));
    }
    let v: [u32; 8] = if z == 2 { std::array::from_fn(|k| (p.offset(a[k] as isize) as *const u32).read_unaligned()) } else { std::array::from_fn(|k| (p.offset(a[k] as isize) as *const u16).read_unaligned() as u32) };
    let v: __m256i = std::mem::transmute(v);
    (widen(f, v), widen(f, if z == 2 { _mm256_srli_epi32(v, 16) } else { _mm256_srli_epi32(v, 8) }))
}
/// Eight colours of one level
#[inline] #[target_feature(enable = "avx2")]
pub unsafe fn texels(t: &Snap, l: &Lv, u: __m256, v: __m256, linear: bool) -> __m256i {
    let z = t.f.size() as i32;
    let (rows, zs) = (_mm256_set1_epi32(l.row), _mm256_set1_epi32(z));
    if !linear { return one(t.f, z, l.p, _mm256_add_epi32(_mm256_mullo_epi32(near(v, t.smp.wrap[1], l.h), rows), _mm256_mullo_epi32(near(u, t.smp.wrap[0], l.w), zs))); }
    let ((x0, x1, fx), (y0, y1, fy)) = (both(u, t.smp.wrap[0], l.w), both(v, t.smp.wrap[1], l.h));
    let (y0, y1) = (_mm256_mullo_epi32(y0, rows), _mm256_mullo_epi32(y1, rows));
    let x = _mm256_mullo_epi32(x0, zs);
    let (p, q) = (_mm256_add_epi32(x, y0), _mm256_add_epi32(x, y1));
    let w = _mm256_or_si256(fx, fy);
    // exactly in the middle of texels
    if _mm256_testz_si256(w, w) != 0 { return one(t.f, z, l.p, p); }
    if _mm256_movemask_epi8(_mm256_cmpeq_epi32(x1, _mm256_add_epi32(x0, _mm256_set1_epi32(1)))) == -1 {
        if beside(p, z) && beside(q, z) { let (p, q) = (l.p.offset(first(p)), l.p.offset(first(q))); return mix(&[row(t.f, z, p), row(t.f, z, p.offset(z as isize)), row(t.f, z, q), row(t.f, z, q.offset(z as isize))], fx, fy); }
        let ((a, b), (c, d)) = (two(t.f, z, l.p, p), two(t.f, z, l.p, q));
        return mix(&[a, b, c, d], fx, fy);
    }
    let x1 = _mm256_mullo_epi32(x1, zs);
    mix(&[one(t.f, z, l.p, p), one(t.f, z, l.p, _mm256_add_epi32(x1, y0)), one(t.f, z, l.p, q), one(t.f, z, l.p, _mm256_add_epi32(x1, y1))], fx, fy)
}
#[inline] #[target_feature(enable = "avx2")]
unsafe fn mix(p: &[__m256i; 4], fx: __m256i, fy: __m256i) -> __m256i {
    let z = _mm256_setzero_si256();
    let (fx, fy) = (_mm256_or_si256(fx, _mm256_slli_epi32(fx, 16)), _mm256_or_si256(fy, _mm256_slli_epi32(fy, 16)));
    let half = |lo: bool| {
        let c = |v: __m256i| if lo { _mm256_unpacklo_epi8(v, z) } else { _mm256_unpackhi_epi8(v, z) };
        let w = |v: __m256i| if lo { _mm256_unpacklo_epi32(v, v) } else { _mm256_unpackhi_epi32(v, v) };
        let (fx, fy) = (w(fx), w(fy));
        between(between(c(p[0]), c(p[1]), fx), between(c(p[2]), c(p[3]), fx), fy)
    };
    _mm256_packus_epi16(half(true), half(false))
}
/// The same with places as arrays
#[target_feature(enable = "avx2")]
pub unsafe fn texels8(t: &Snap, l: &Lv, u: &Fl, v: &Fl, linear: bool) -> [u32; 8] { std::mem::transmute(texels(t, l, _mm256_loadu_ps(u.as_ptr()), _mm256_loadu_ps(v.as_ptr()), linear)) }

/// Eight lanes that need the same level, or the same two
#[inline] #[target_feature(enable = "avx2")]
unsafe fn level(t: &Snap, u: __m256, v: __m256, lod: __m256) -> Option<__m256i> {
    let small = _mm256_movemask_ps(_mm256_cmp_ps(lod, _mm256_setzero_ps(), _CMP_GT_OQ));
    if small == 0 { return Some(texels(t, &t.lv[0], u, v, t.smp.mag)); }
    if small != 255 { return None; }
    let last = t.n as i32 - 1;
    let same = |d: __m256i| _mm256_movemask_epi8(_mm256_cmpeq_epi32(d, _mm256_broadcastd_epi32(_mm256_castsi256_si128(d)))) == -1;
    match t.smp.mip {
        0 => Some(texels(t, &t.lv[0], u, v, t.smp.min)),
        1 => { let d = _mm256_min_epi32(_mm256_cvttps_epi32(_mm256_min_ps(_mm256_max_ps(_mm256_sub_ps(_mm256_ceil_ps(_mm256_add_ps(lod, _mm256_set1_ps(0.5))), _mm256_set1_ps(1.)), _mm256_setzero_ps()), _mm256_set1_ps(30.))), _mm256_set1_epi32(last)); if same(d) { Some(texels(t, &t.lv[first(d) as usize], u, v, t.smp.min)) } else { None } }
        _ => {
            let x = _mm256_min_ps(_mm256_max_ps(lod, _mm256_setzero_ps()), _mm256_set1_ps(last as f32));
            let d = _mm256_cvttps_epi32(x);
            if !same(d) { return None; }
            let k = first(d) as usize;
            let c = texels(t, &t.lv[k], u, v, t.smp.min);
            let w = _mm256_cvttps_epi32(_mm256_mul_ps(_mm256_sub_ps(x, _mm256_floor_ps(x)), _mm256_set1_ps(256.)));
            Some(if k as i32 == last || _mm256_testz_si256(w, w) != 0 { c } else { between8(c, texels(t, &t.lv[k + 1], u, v, t.smp.min), w) })
        }
    }
}
/// All lanes of an access to a picture
#[target_feature(enable = "avx2")]
pub unsafe fn sample(t: &Snap, a: &Ask, bl: &mut Blocks) {
    let get = |s: &Src, i: usize| _mm256_load_ps(s.0.add(i * s.1) as *const f32);
    let sm = &t.smp;
    let need = t.quads();
    // is the filter all that depends on the size?
    let two = sm.mip == 0 && sm.bias == 0. && sm.lo <= 0. && sm.hi > 0.;
    let base = &t.lv[0];
    let (sw, sh) = (_mm256_set1_ps(base.w as f32), _mm256_set1_ps(base.h as f32));
    for i in 0..a.n {
        let (u, v) = (get(&a.c[0], i), get(&a.c[1], i));
        let c = if !need { texels(t, base, u, v, sm.mag) } else {
            let grads = match &a.which {
                Which::Grad(g) => Some([get(&g[0], i), get(&g[1], i), get(&g[3], i), get(&g[4], i)]),
                Which::Auto(_) if a.q > 0 => {
                    let near = if i % (2 * a.q) < a.q { i } else { i - a.q };
                    let d = |s: &Src, me: __m256| { let (p, q) = (get(s, near), get(s, near + a.q)); (_mm256_sub_ps(_mm256_movehdup_ps(me), _mm256_moveldup_ps(me)), _mm256_sub_ps(_mm256_moveldup_ps(q), _mm256_moveldup_ps(p))) };
                    let ((ux, uy), (vx, vy)) = (d(&a.c[0], u), d(&a.c[1], v));
                    Some([ux, vx, uy, vy])
                }
                _ => None };
            let rho = grads.map(|g| { let e = |x: __m256, y: __m256| { let (p, q) = (_mm256_mul_ps(x, sw), _mm256_mul_ps(y, sh)); _mm256_add_ps(_mm256_mul_ps(p, p), _mm256_mul_ps(q, q)) }; _mm256_max_ps(e(g[0], g[1]), e(g[2], g[3])) });
            let mut lod = [0f32; 8];
            let mut same = None;
            match (rho, &a.which) {
                (Some(r), Which::Auto(None) | Which::Grad(_)) if two => {
                    let m = _mm256_movemask_ps(_mm256_cmp_ps(r, _mm256_set1_ps(1.), _CMP_GT_OQ));
                    if m == 0 { same = Some(sm.mag); } else if m == 255 { same = Some(sm.min); } else { lod = std::array::from_fn(|k| (m >> k & 1) as f32); }
                }
                _ => {
                    if let Some(r) = rho { _mm256_storeu_ps(lod.as_mut_ptr(), _mm256_mul_ps(_mm256_set1_ps(0.5), log2v(_mm256_max_ps(r, _mm256_set1_ps(1e-20))))); }
                    match &a.which { Which::Level(s) => lod = s.at(i), Which::Auto(Some(s)) => { let e = s.at(i); for k in 0..8 { lod[k] += e[k]; } } _ => {} }
                    for k in 0..8 { lod[k] = clamp(lod[k] + sm.bias, sm.lo, sm.hi); }
                }
            }
            if let Some(lin) = same { texels(t, base, u, v, lin) } else {
                if let Some(c) = level(t, u, v, _mm256_loadu_ps(lod.as_ptr())) { c } else {
                let (mut x, mut y) = ([0f32; 8], [0f32; 8]);
                _mm256_storeu_ps(x.as_mut_ptr(), u);
                _mm256_storeu_ps(y.as_mut_ptr(), v);
                match eight(t, x, y, &[0.; 8], Some(&lod), None, [0.; 3], bl) { Col::Bytes(c) => std::mem::transmute(c), _ => _mm256_setzero_si256() }
                }
            }
        };
        let k = _mm256_set1_ps(1. / 255.);
        let m = _mm256_set1_epi32(255);
        let give = |j: usize, v: __m256i| if !a.out[j].is_null() { _mm256_store_ps(a.out[j].add(i) as *mut f32, _mm256_mul_ps(_mm256_cvtepi32_ps(v), k)); };
        give(0, _mm256_and_si256(c, m));
        give(1, _mm256_and_si256(_mm256_srli_epi32(c, 8), m));
        give(2, _mm256_and_si256(_mm256_srli_epi32(c, 16), m));
        give(3, _mm256_srli_epi32(c, 24));
    }
}

/// Four channels between 0 and 1 as bytes
#[inline] #[target_feature(enable = "avx2")]
pub unsafe fn pack(c: [__m256; 4]) -> __m256i {
    let q = |v: __m256| _mm256_cvttps_epi32(_mm256_add_ps(_mm256_mul_ps(_mm256_min_ps(_mm256_max_ps(v, _mm256_setzero_ps()), _mm256_set1_ps(1.)), _mm256_set1_ps(255.)), _mm256_set1_ps(0.5)));
    _mm256_or_si256(_mm256_or_si256(q(c[0]), _mm256_slli_epi32(q(c[1]), 8)), _mm256_or_si256(_mm256_slli_epi32(q(c[2]), 16), _mm256_slli_epi32(q(c[3]), 24)))
}
#[inline] #[target_feature(enable = "avx2")]
unsafe fn div(v: __m256i) -> __m256i { let t = _mm256_add_epi16(v, _mm256_set1_epi16(128)); _mm256_srli_epi16(_mm256_add_epi16(t, _mm256_srli_epi16(t, 8)), 8) }
/// Eight new colours into the picture where `m` is set. False: this kind of mixing is not done here.
#[inline] #[target_feature(enable = "avx2")]
pub unsafe fn put(w: &Writer, s: __m256i, d: *mut u32, m: __m256i) {
    let d = d as *mut __m256i;
    let force = _mm256_set1_epi32(if w.alpha { 0 } else { 0xff00_0000u32 as i32 });
    let a = _mm256_set1_epi32(0xff00_0000u32 as i32);
    let whole = w.mask == !0 || !w.alpha && w.mask == 0xff_ffff;
    let mut how = w.how;
    if whole && !w.gone && matches!(how, How::Over | How::OverA | How::Pre) {
        // clear parts of a picture need nothing, solid ones only a copy
        if _mm256_testz_si256(if how == How::Pre { s } else { _mm256_and_si256(s, a) }, m) != 0 { return; }
        if _mm256_testc_si256(_mm256_and_si256(s, m), _mm256_and_si256(a, m)) != 0 { how = How::Copy; }
    }
    let old = _mm256_loadu_si256(d);
    let new = if how == How::Copy { s } else {
        let z = _mm256_setzero_si256();
        let al = _mm256_shuffle_epi8(s, _mm256_setr_epi8(3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11, 11, 15, 15, 15, 15, 3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11, 11, 15, 15, 15, 15));
        let f = _mm256_set1_epi16(255);
        let half = |lo: bool| {
            let c = |v: __m256i| if lo { _mm256_unpacklo_epi8(v, z) } else { _mm256_unpackhi_epi8(v, z) };
            let (x, y, al) = (c(s), c(old), c(al));
            match how {
                How::Pre => _mm256_add_epi16(x, div(_mm256_mullo_epi16(y, _mm256_sub_epi16(f, al)))),
                How::Add => _mm256_add_epi16(div(_mm256_mullo_epi16(x, al)), y),
                How::OverA => { let r = div(_mm256_add_epi16(_mm256_mullo_epi16(x, al), _mm256_mullo_epi16(y, _mm256_sub_epi16(f, al)))); let q = _mm256_add_epi16(x, div(_mm256_mullo_epi16(y, _mm256_sub_epi16(f, x)))); _mm256_blend_epi16(r, q, 0x88) }
                _ => div(_mm256_add_epi16(_mm256_mullo_epi16(x, al), _mm256_mullo_epi16(y, _mm256_sub_epi16(f, al)))),
            }
        };
        _mm256_packus_epi16(half(true), half(false))
    };
    let new = if w.gone { _mm256_andnot_si256(a, new) } else { new };
    let m = if whole { m } else { _mm256_and_si256(m, _mm256_set1_epi32(w.mask as i32)) };
    _mm256_storeu_si256(d, _mm256_or_si256(_mm256_blendv_epi8(old, new, m), force));
}
/// Colours of `n` times eight pixels from the registers of a shader: `c` says where each channel is
#[target_feature(enable = "avx2")]
pub unsafe fn colours(w: &Writer, c: &[Src; 4], live: *const W, n: usize, x: &[u8], y: &[u8], to: *mut u32) {
    for j in 0..n {
        let m = _mm256_load_si256(live.add(j) as *const __m256i);
        if _mm256_testz_si256(m, m) != 0 { continue; }
        let s = pack(std::array::from_fn(|k| _mm256_load_ps(c[k].0.add(j * c[k].1) as *const f32)));
        put(w, s, to.add(y[j] as usize * super::raster::T + x[j] as usize), m);
    }
}

// ---- shaders that multiply a picture with a colour: a line of a tile at a time ----
const LANES: [i32; 8] = [0, 1, 2, 3, 4, 5, 6, 7];
#[inline] #[target_feature(enable = "avx2")]
unsafe fn lanes() -> __m256i { _mm256_loadu_si256(LANES.as_ptr() as *const __m256i) }
/// Pixels l..r of a line; `s`, `d` and the mask begin at the left of the tile.
#[target_feature(enable = "avx2")]
pub unsafe fn line(w: &Writer, s: *const u32, d: *mut u32, l: i32, r: i32, mk: Option<*const u32>) {
    let mut x = l & !7;
    while x < r {
        let m = match mk { Some(k) => _mm256_loadu_si256(k.add(x as usize) as *const __m256i), None => { let i = _mm256_add_epi32(_mm256_set1_epi32(x), lanes()); _mm256_and_si256(_mm256_cmpgt_epi32(i, _mm256_set1_epi32(l - 1)), _mm256_cmpgt_epi32(_mm256_set1_epi32(r), i)) } };
        put(w, _mm256_loadu_si256(s.add(x as usize) as *const __m256i), d.add(x as usize), m);
        x += 8;
    }
}
/// Every channel times `by` of 256
#[target_feature(enable = "avx2")]
pub unsafe fn times(o: *mut u32, a: usize, e: usize, by: &[u32; 4]) {
    let z = _mm256_setzero_si256();
    let w = _mm256_set1_epi64x((by[0] as u64 | (by[1] as u64) << 16 | (by[2] as u64) << 32 | (by[3] as u64) << 48) as i64);
    let mut x = a;
    while x < e {
        let p = o.add(x) as *mut __m256i;
        let v = _mm256_loadu_si256(p);
        let f = |v: __m256i| _mm256_srli_epi16(_mm256_add_epi16(_mm256_mullo_epi16(v, w), _mm256_set1_epi16(128)), 8);
        _mm256_storeu_si256(p, _mm256_packus_epi16(f(_mm256_unpacklo_epi8(v, z)), f(_mm256_unpackhi_epi8(v, z))));
        x += 8;
    }
}
/// Every channel times a value that changes from pixel to pixel, or two of them, and something more. `c`, `two`, `wp`: planes, see raster.rs
#[target_feature(enable = "avx2")]
pub unsafe fn tint(o: *mut u32, a: usize, e: usize, y: i32, c: &[[f32; 3]; 4], two: &[Option<[f32; 3]>; 4], fixed: &[bool; 4], wp: &[f32; 3], flat: bool, ad: &[f32; 4], alone: bool) {
    let steps = _mm256_cvtepi32_ps(lanes());
    let m = _mm256_set1_epi32(255);
    let k = _mm256_set1_ps(1. / 255.);
    let mut x = a;
    while x < e {
        let xs = _mm256_add_ps(_mm256_set1_ps(x as f32), steps);
        let pl = |c: &[f32; 3]| _mm256_add_ps(_mm256_set1_ps(c[0] + c[2] * y as f32), _mm256_mul_ps(_mm256_set1_ps(c[1]), xs));
        let w = if flat { xs } else { _mm256_div_ps(_mm256_set1_ps(1.), pl(wp)) };
        let p = o.add(x) as *mut __m256i;
        let v = _mm256_loadu_si256(p);
        let v = [v, _mm256_srli_epi32(v, 8), _mm256_srli_epi32(v, 16), _mm256_srli_epi32(v, 24)];
        let r = std::array::from_fn(|i| {
            let q = if flat { pl(&c[i]) } else if fixed[i] { _mm256_set1_ps(c[i][0]) } else { _mm256_mul_ps(pl(&c[i]), w) };
            let q = match &two[i] { Some(c) => _mm256_mul_ps(q, if flat { pl(c) } else { _mm256_mul_ps(pl(c), w) }), None => q };
            let q = if alone { q } else { _mm256_mul_ps(_mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_and_si256(v[i], m)), k), q) };
            _mm256_add_ps(q, _mm256_set1_ps(ad[i]))
        });
        _mm256_storeu_si256(p, pack(r));
        x += 8;
    }
}
#[inline] #[target_feature(enable = "avx2")]
unsafe fn between8(a: __m256i, b: __m256i, f: __m256i) -> __m256i {
    let z = _mm256_setzero_si256();
    let f = _mm256_or_si256(f, _mm256_slli_epi32(f, 16));
    _mm256_packus_epi16(between(_mm256_unpacklo_epi8(a, z), _mm256_unpacklo_epi8(b, z), _mm256_unpacklo_epi32(f, f)), between(_mm256_unpackhi_epi8(a, z), _mm256_unpackhi_epi8(b, z), _mm256_unpackhi_epi32(f, f)))
}
#[inline] #[target_feature(enable = "avx2")]
unsafe fn store(o: *mut u32, v: __m256i, n: usize) { if n >= 8 { _mm256_storeu_si256(o as *mut __m256i, v); } else { let mut b = [0u32; 8]; _mm256_storeu_si256(b.as_mut_ptr() as *mut __m256i, v); std::ptr::copy_nonoverlapping(b.as_ptr(), o, n); } }
/// Two lines of a picture become one, by `f` of 256.
#[target_feature(enable = "avx2")]
pub unsafe fn rows(p: *const u32, q: *const u32, f: u32, n: usize, o: *mut u32) {
    let f = _mm256_set1_epi32(f as i32);
    let mut i = 0;
    while i < n { let k = i.min(n - 8); _mm256_storeu_si256(o.add(k) as *mut __m256i, between8(_mm256_loadu_si256(p.add(k) as *const __m256i), _mm256_loadu_si256(q.add(k) as *const __m256i), f)); i += 8; }
}
/// Pixels between neighbours of one line, `lo` its first one, places in 1/65536. One more is there behind the last one.
#[target_feature(enable = "avx2")]
pub unsafe fn along(buf: *const u32, x: i32, dx: i32, lo: i32, last: i32, inside: bool, o: *mut u32, n: usize) {
    let (d, z, end) = (_mm256_set1_epi32(dx), _mm256_setzero_si256(), _mm256_set1_epi32(last));
    let mut k = 0;
    while k < n {
        // lanes that nobody needs look where the last one does
        let at = _mm256_min_epi32(_mm256_add_epi32(_mm256_set1_epi32(k as i32), lanes()), _mm256_set1_epi32(n as i32 - 1));
        let xx = _mm256_add_epi32(_mm256_set1_epi32(x), _mm256_mullo_epi32(d, at));
        let i = _mm256_srai_epi32(xx, 16);
        let (a, b) = if inside { two(F::Rgba8, 4, buf as *const u8, _mm256_slli_epi32(_mm256_sub_epi32(i, _mm256_set1_epi32(lo)), 2)) } else {
            let g = |i: __m256i| one(F::Rgba8, 4, buf as *const u8, _mm256_slli_epi32(_mm256_sub_epi32(_mm256_min_epi32(_mm256_max_epi32(i, z), end), _mm256_set1_epi32(lo)), 2));
            (g(i), g(_mm256_add_epi32(i, _mm256_set1_epi32(1))))
        };
        store(o.add(k), between8(a, b, _mm256_and_si256(_mm256_srli_epi32(xx, 8), _mm256_set1_epi32(255))), n - k);
        k += 8;
    }
}
/// Straight through a picture, but not along its lines. Outside of it the pixels at its edges count.
#[target_feature(enable = "avx2")]
pub unsafe fn across(p: *const u32, row: i32, size: [i32; 2], x: [i32; 2], d: [i32; 2], linear: bool, inside: bool, o: *mut u32, n: usize) {
    let z = _mm256_setzero_si256();
    let r = _mm256_set1_epi32(row);
    let mut k = 0;
    while k < n {
        let at = _mm256_min_epi32(_mm256_add_epi32(_mm256_set1_epi32(k as i32), lanes()), _mm256_set1_epi32(n as i32 - 1));
        let go = |i: usize| _mm256_add_epi32(_mm256_set1_epi32(x[i]), _mm256_mullo_epi32(_mm256_set1_epi32(d[i]), at));
        let (xs, ys) = (go(0), go(1));
        let (xi, yi) = (_mm256_srai_epi32(xs, 16), _mm256_srai_epi32(ys, 16));
        let back = |v: __m256i, i: usize| if inside { v } else { _mm256_min_epi32(_mm256_max_epi32(v, z), _mm256_set1_epi32(size[i] - 1)) };
        let get = |x: __m256i, y: __m256i| one(F::Rgba8, 4, p as *const u8, _mm256_slli_epi32(_mm256_add_epi32(_mm256_mullo_epi32(y, r), x), 2));
        let v = if !linear { get(back(xi, 0), back(yi, 1)) } else {
            let m = _mm256_set1_epi32(255);
            let (fx, fy) = (_mm256_and_si256(_mm256_srli_epi32(xs, 8), m), _mm256_and_si256(_mm256_srli_epi32(ys, 8), m));
            if inside {
                let i = _mm256_add_epi32(_mm256_mullo_epi32(yi, r), xi);
                let ((a, b), (c, d)) = (two(F::Rgba8, 4, p as *const u8, _mm256_slli_epi32(i, 2)), two(F::Rgba8, 4, p as *const u8, _mm256_slli_epi32(_mm256_add_epi32(i, r), 2)));
                mix(&[a, b, c, d], fx, fy)
            } else {
                let e = _mm256_set1_epi32(1);
                let (x0, x1, y0, y1) = (back(xi, 0), back(_mm256_add_epi32(xi, e), 0), back(yi, 1), back(_mm256_add_epi32(yi, e), 1));
                mix(&[get(x0, y0), get(x1, y0), get(x0, y1), get(x1, y1)], fx, fy)
            }
        };
        store(o.add(k), v, n - k);
        k += 8;
    }
}

/// A line of a picture as four times eight bits per pixel, as far as eight of them are left. Says how many it has done.
#[target_feature(enable = "avx2")]
pub unsafe fn unpack(f: F, z: i32, p: *const u8, o: *mut u32, n: usize) -> usize {
    let mut x = 0;
    while x + 8 + (z == 3) as usize * 2 <= n { _mm256_storeu_si256(o.add(x) as *mut __m256i, row(f, z, p.add(x * z as usize))); x += 8; }
    x
}
/// The other way round for pixels of three bytes
#[target_feature(enable = "avx2")]
pub unsafe fn three(s: *const u32, o: *mut u8, n: usize) -> usize {
    let mut x = 0;
    while x + 10 <= n {
        let v = turn(_mm256_loadu_si256(s.add(x) as *const __m256i), [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1]);
        _mm_storeu_si128(o.add(x * 3) as *mut __m128i, _mm256_castsi256_si128(v));
        _mm_storeu_si128(o.add(x * 3 + 12) as *mut __m128i, _mm256_extracti128_si256(v, 1));
        x += 8;
    }
    x
}

/// Stencil and depth for eight pixels: `n` is their depth, `st` and `zo` what is there. Who passes?
#[inline] #[target_feature(enable = "avx2")]
pub unsafe fn tests(side: Option<&Side>, ztest: Option<u8>, zwrite: bool, st: *mut u8, zo: *mut u32, n: __m256i, mut m: __m256i, write: bool) -> __m256i {
    let all = _mm256_set1_epi32(-1);
    let not = |v| _mm256_xor_si256(v, all);
    let mut zok = all;
    let mut old = all;
    if let Some(f) = ztest {
        old = _mm256_loadu_si256(zo as *const __m256i);
        zok = match f { 1 => _mm256_cmpgt_epi32(old, n), 3 => not(_mm256_cmpgt_epi32(n, old)), 7 => all, 0 => _mm256_setzero_si256(), 2 => _mm256_cmpeq_epi32(n, old), 4 => _mm256_cmpgt_epi32(n, old), 5 => not(_mm256_cmpeq_epi32(n, old)), _ => not(_mm256_cmpgt_epi32(old, n)) };
    }
    if let Some(d) = side {
        let v = _mm256_cvtepu8_epi32(_mm_loadl_epi64(st as *const __m128i));
        let (r, c) = (_mm256_set1_epi32((d.refv & d.rmask) as i32), _mm256_and_si256(v, _mm256_set1_epi32(d.rmask as i32)));
        let pass = match d.func { 0 => _mm256_setzero_si256(), 1 => _mm256_cmpgt_epi32(c, r), 2 => _mm256_cmpeq_epi32(r, c), 3 => not(_mm256_cmpgt_epi32(r, c)), 4 => _mm256_cmpgt_epi32(r, c), 5 => not(_mm256_cmpeq_epi32(r, c)), 6 => not(_mm256_cmpgt_epi32(c, r)), _ => all };
        if write && d.wmask != 0 && d.op != [0; 3] {
            let (one, ff) = (_mm256_set1_epi32(1), _mm256_set1_epi32(255));
            let op = |o: u8| match o { 0 => v, 1 => _mm256_setzero_si256(), 2 => _mm256_set1_epi32(d.refv as i32), 3 => _mm256_min_epi32(_mm256_add_epi32(v, one), ff), 4 => _mm256_max_epi32(_mm256_sub_epi32(v, one), _mm256_setzero_si256()), 5 => _mm256_xor_si256(v, ff), 6 => _mm256_and_si256(_mm256_add_epi32(v, one), ff), _ => _mm256_and_si256(_mm256_sub_epi32(v, one), ff) };
            let new = _mm256_blendv_epi8(op(d.op[0]), _mm256_blendv_epi8(op(d.op[1]), op(d.op[2]), zok), pass);
            let w = _mm256_and_si256(m, _mm256_set1_epi32(d.wmask as i32));
            let new = _mm256_or_si256(_mm256_and_si256(new, w), _mm256_andnot_si256(w, v));
            let b = turn(new, [0, 4, 8, 12, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1]);
            _mm_storel_epi64(st as *mut __m128i, _mm_unpacklo_epi32(_mm256_castsi256_si128(b), _mm256_extracti128_si256(b, 1)));
        }
        m = _mm256_and_si256(m, pass);
    }
    m = _mm256_and_si256(m, zok);
    if write && zwrite && ztest.is_some() { _mm256_storeu_si256(zo as *mut __m256i, _mm256_blendv_epi8(old, n, m)); }
    m
}
/// As in math.rs
#[inline] #[target_feature(enable = "avx2")]
unsafe fn log2v(x: __m256) -> __m256 {
    let u = _mm256_castps_si256(x);
    let e = _mm256_srai_epi32(_mm256_sub_epi32(u, _mm256_set1_epi32(0x3f35_04f3)), 23);
    let m = _mm256_castsi256_ps(_mm256_sub_epi32(u, _mm256_slli_epi32(e, 23)));
    let one = _mm256_set1_ps(1.);
    let t = _mm256_div_ps(_mm256_sub_ps(m, one), _mm256_add_ps(m, one));
    let q = _mm256_mul_ps(t, t);
    let mut p = _mm256_set1_ps(0.320_598_9);
    for k in [0.412_198_6, 0.577_078, 0.961_796_7, 2.885_390_1] { p = _mm256_add_ps(_mm256_set1_ps(k), _mm256_mul_ps(q, p)); }
    let r = _mm256_add_ps(_mm256_cvtepi32_ps(e), _mm256_mul_ps(t, p));
    _mm256_blendv_ps(r, x, _mm256_cmp_ps(x, _mm256_set1_ps(f32::INFINITY), _CMP_EQ_OQ))
}

/// Texels by their numbers; outside there is nothing. False: the lanes look at different levels.
#[target_feature(enable = "avx2")]
pub unsafe fn texel(t: &Snap, a: &Ask) -> bool {
    let z = t.f.size() as i32;
    let less = _mm256_set1_epi32(-1);
    for i in 0..a.n {
        let get = |s: &Src| _mm256_load_si256(s.0.add(i * s.1) as *const __m256i);
        let l = match &a.which { Which::Level(s) => get(s), _ => _mm256_setzero_si256() };
        let k = first(l);
        if _mm256_movemask_epi8(_mm256_cmpeq_epi32(l, _mm256_set1_epi32(k as i32))) != -1 { return false; }
        let c = if k < 0 || k as usize >= t.n { _mm256_setzero_si256() } else {
            let l = &t.lv[k as usize];
            let (x, y) = (_mm256_add_epi32(get(&a.c[0]), _mm256_set1_epi32(a.off[0] as i32)), _mm256_add_epi32(get(&a.c[1]), _mm256_set1_epi32(a.off[1] as i32)));
            let within = |v, n: i32| _mm256_and_si256(_mm256_cmpgt_epi32(v, less), _mm256_cmpgt_epi32(_mm256_set1_epi32(n), v));
            let there = _mm256_and_si256(within(x, l.w), within(y, l.h));
            let at = _mm256_add_epi32(_mm256_mullo_epi32(y, _mm256_set1_epi32(l.row)), _mm256_mullo_epi32(x, _mm256_set1_epi32(z)));
            _mm256_and_si256(one(t.f, z, l.p, _mm256_and_si256(at, there)), there)
        };
        let (m, k) = (_mm256_set1_epi32(255), _mm256_set1_ps(255.));
        let give = |j: usize, v: __m256i| if !a.out[j].is_null() { _mm256_store_ps(a.out[j].add(i) as *mut f32, _mm256_div_ps(_mm256_cvtepi32_ps(v), k)); };
        give(0, _mm256_and_si256(c, m));
        give(1, _mm256_and_si256(_mm256_srli_epi32(c, 8), m));
        give(2, _mm256_and_si256(_mm256_srli_epi32(c, 16), m));
        give(3, _mm256_srli_epi32(c, 24));
    }
    true
}

/// Pixels of one line that is drawn bigger than it is: places in 1/65536, `dx` further each time, but at most one texel.
/// May write up to seven more than `n`. Says how many are done; the rest is too near to the end of the line.
#[target_feature(enable = "avx2")]
pub unsafe fn steps(p: *const u32, x: i32, dx: i32, w: i32, o: *mut u32, n: usize) -> usize {
    let far = _mm256_mullo_epi32(_mm256_set1_epi32(dx), lanes());
    let mut k = 0;
    while k < n {
        let x = x + dx * k as i32;
        let a = x >> 16;
        if a + 8 > w { break; }
        let i = _mm256_sub_epi32(_mm256_srai_epi32(_mm256_add_epi32(_mm256_set1_epi32(x), far), 16), _mm256_set1_epi32(a));
        _mm256_storeu_si256(o.add(k) as *mut __m256i, _mm256_permutevar8x32_epi32(_mm256_loadu_si256(p.add(a as usize) as *const __m256i), i));
        k += 8;
    }
    k.min(n)
}
