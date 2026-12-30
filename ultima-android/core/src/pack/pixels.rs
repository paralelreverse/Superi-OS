//! Pages of photos. Nothing in them is there twice, so `pack` does not get them smaller, but neighbours have nearly the same colour. What is kept is by how much
//! each pixel differs from the one before it: green, red less green, blue less green, and alpha only if it is not the same everywhere. Sixteen such numbers of one
//! kind take as many bits each as the largest of them needs. That is less than half of a page for what a camera took, and quicker than looking for copies.
//!
//! What comes out of a JPEG or a WebP has a brightness for each pixel, but only one colour for two by two of them, and so two neighbours have the same red less green
//! and the same blue less green. Then the two of a pair go apart: the first ones, each by how much it differs from that of the pair before, and what the second ones
//! differ by, which is nothing. That saves half of what the colours take. Where the pairs begin depends on the line, so three ways are tried on a part of the page.
//!
//! Layout: MARK, in the lowest bit whether there is alpha, in the next two how the colours are kept (u16); the first pixel (u32); how many bits, four bits for each sixteen,
//! all of one kind in a row; and then for 32 after 32 pixels, one kind after the other, the lowest bits of the first sixteen (u16), the next ones, and so on, and the second sixteen.
//!
//! Solid photos are mostly kept with 16 bits for a pixel (565). They go the same way, sixteen after sixteen: green, and red and blue as they are or less half of the green,
//! whichever changes less. That is half of the page.
//!
//! Frames of a video that a decoder of the app keeps are planes: a byte for each sample, or two when it has ten bits (`pack_plane`). There a sample is nearly what is above it,
//! too. How long a line is nobody tells us, but the page does: at the right distance it is like itself.
use super::PAGE;
use std::arch::x86_64::*;

/// A page from `pack` never begins like that.
pub const MARK: u16 = 1 << 15;
const GROUPS: usize = PAGE / 64;
type V = __m128i;

/// Is it worth trying? Sixteen pixels say it: none of them lets anything through.
///
/// # Safety
/// `s` points to a page.
pub unsafe fn like(s: *const u8) -> bool { (0..16).all(|i| *s.add(i * 256 + 39) == 255) }
/// The same for pixels of 16 bits: 32 of them next to each other in different places, and most have to be nearly like their neighbour.
///
/// # Safety
/// `s` points to a page.
pub unsafe fn like_565(s: *const u8) -> bool {
    let p = s as *const u16;
    let (mut near, mut same) = (0, 0);
    for i in 0..32 {
        let (a, b) = (p.add(i * 64 + 9).read_unaligned() as i32, p.add(i * 64 + 10).read_unaligned() as i32);
        near += ((a >> 5 & 63).abs_diff(b >> 5 & 63) <= 6 && (a >> 11).abs_diff(b >> 11) <= 3 && (a & 31).abs_diff(b & 31) <= 3) as u32;
        same += (a == b) as u32;
    }
    near >= 24 && same < 28
}
/// In each half: bit j of byte k changes places with bit k of byte j.
#[inline(always)]
unsafe fn turn(x: V) -> V {
    let t = _mm_and_si128(_mm_xor_si128(x, _mm_srli_epi64(x, 7)), _mm_set1_epi64x(0x00aa_00aa_00aa_00aa));
    let x = _mm_xor_si128(x, _mm_xor_si128(t, _mm_slli_epi64(t, 7)));
    let t = _mm_and_si128(_mm_xor_si128(x, _mm_srli_epi64(x, 14)), _mm_set1_epi64x(0x0000_cccc_0000_cccc));
    let x = _mm_xor_si128(x, _mm_xor_si128(t, _mm_slli_epi64(t, 14)));
    let t = _mm_and_si128(_mm_xor_si128(x, _mm_srli_epi64(x, 28)), _mm_set1_epi64x(0x0000_0000_f0f0_f0f0));
    _mm_xor_si128(x, _mm_xor_si128(t, _mm_slli_epi64(t, 28)))
}
/// Bytes of a kind next to each other instead of pixels, and back
#[inline(always)]
unsafe fn apart(a: V, b: V, c: V, d: V) -> [V; 4] {
    let l = _mm_setr_epi8(0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15);
    let (a, b, c, d) = (_mm_shuffle_epi8(a, l), _mm_shuffle_epi8(b, l), _mm_shuffle_epi8(c, l), _mm_shuffle_epi8(d, l));
    let (x, y, z, w) = (_mm_unpacklo_epi32(a, b), _mm_unpacklo_epi32(c, d), _mm_unpackhi_epi32(a, b), _mm_unpackhi_epi32(c, d));
    [_mm_unpacklo_epi64(x, y), _mm_unpackhi_epi64(x, y), _mm_unpacklo_epi64(z, w), _mm_unpackhi_epi64(z, w)]
}
/// The last byte everywhere
#[inline(always)]
unsafe fn end(x: V) -> V { _mm_shuffle_epi8(x, _mm_set1_epi8(15)) }
/// The four kinds of one pixel, each sixteen times
unsafe fn start(p: u32) -> [V; 4] {
    let [r, g, b, a] = p.to_le_bytes();
    [_mm_set1_epi8(g as i8), _mm_set1_epi8(r.wrapping_sub(g) as i8), _mm_set1_epi8(b.wrapping_sub(g) as i8), _mm_set1_epi8(a as i8)]
}

/// Two times sixteen that lie next to each other: the even ones and the odd ones, and back
#[inline(always)]
unsafe fn part(a: V, b: V) -> [V; 2] {
    let l = _mm_setr_epi8(0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5, 7, 9, 11, 13, 15);
    let (a, b) = (_mm_shuffle_epi8(a, l), _mm_shuffle_epi8(b, l));
    [_mm_unpacklo_epi64(a, b), _mm_unpackhi_epi64(a, b)]
}
#[inline(always)]
unsafe fn join(a: V, b: V) -> [V; 2] { [_mm_unpacklo_epi8(a, b), _mm_unpackhi_epi8(a, b)] }
/// By how much each differs from the one before it; `l` is what came before these sixteen
#[inline(always)]
unsafe fn less(v: V, l: V) -> V { _mm_sub_epi8(v, _mm_alignr_epi8(v, l, 15)) }
/// 0, -1, 1, -2, 2 ... are 0, 1, 2, 3, 4 ...
#[inline(always)]
unsafe fn fold(d: V) -> V { _mm_xor_si128(_mm_add_epi8(d, d), _mm_cmpgt_epi8(_mm_setzero_si128(), d)) }
/// How many bits the largest of them needs
#[inline(always)]
unsafe fn bits(z: V) -> usize {
    let m = _mm_cvtsi128_si64(z) as u64 | _mm_extract_epi64(z, 1) as u64;
    let m = m | m >> 32;
    let m = m | m >> 16;
    8 - ((m | m >> 8) as u8).leading_zeros() as usize
}
/// Every pixel by the one before it; pairs that begin at the even ones; or at the odd ones
const EACH: usize = 0;
const EVEN: usize = 1;
const ODD: usize = 2;
/// 32 of one kind, `v`, as what is kept of them. `l`: what came before, the last of it in the last place: all of them, or only the first ones of the pairs.
#[inline(always)]
unsafe fn split(v: [V; 2], l: &mut V, how: usize) -> [V; 2] {
    if how == EACH { let r = [less(v[0], *l), less(v[1], v[0])]; *l = v[1]; return r; }
    let [e, o] = part(v[0], v[1]);
    // the first ones of the pairs, and the second ones
    if how == EVEN { let r = [less(e, *l), _mm_sub_epi8(o, e)]; *l = e; r } else { let r = [less(o, *l), _mm_sub_epi8(e, _mm_alignr_epi8(o, *l, 15))]; *l = o; r }
}

/// `None` if it takes more than `most` bytes.
///
/// # Safety
/// `s` points to a page, `o` to `most` bytes and SLACK.
pub unsafe fn pack(s: *const u8, o: *mut u8, most: usize) -> Option<usize> {
    let first = (s as *const u32).read_unaligned();
    let (q, alpha) = (s as *const V, _mm_set1_epi32(0xff00_0000u32 as i32));
    let mut odd = _mm_setzero_si128();
    for i in 0..PAGE / 16 { odd = _mm_or_si128(odd, _mm_xor_si128(_mm_loadu_si128(q.add(i)), _mm_set1_epi32(first as i32))); }
    let mixed = _mm_movemask_epi8(_mm_cmpeq_epi32(_mm_and_si128(odd, alpha), _mm_setzero_si128())) != 0xffff;
    let many = 3 + mixed as usize;
    let mut p = o.add(6 + many * GROUPS / 2);
    let stop = o as usize + most;
    if p as usize > stop { return None; }
    let load = |g: usize| {
        let q = q.add(g * 4);
        let [r, gr, b, a] = apart(_mm_loadu_si128(q), _mm_loadu_si128(q.add(1)), _mm_loadu_si128(q.add(2)), _mm_loadu_si128(q.add(3)));
        [gr, _mm_sub_epi8(r, gr), _mm_sub_epi8(b, gr), a]
    };
    // every eighth pair of sixteen, without the first pixel, whose neighbour is not there
    let mut cost = [0; 3];
    for g in (2..GROUPS).step_by(16) {
        let (z, a, b) = (load(g - 1), load(g), load(g + 1));
        for k in 1..3 { for (how, c) in cost.iter_mut().enumerate() { let mut l = z[k]; let [x, y] = split([a[k], b[k]], &mut l, how); *c += bits(fold(x)) + bits(fold(y)); } }
    }
    let how = if cost[EVEN] < cost[EACH] || cost[ODD] < cost[EACH] { if cost[EVEN] <= cost[ODD] { EVEN } else { ODD } } else { EACH };
    let mut wide = [[0u8; GROUPS / 2]; 4];
    let mut last = start(first);
    for g in 0..GROUPS / 2 {
        let (a, b) = (load(g * 2), load(g * 2 + 1));
        for k in 0..many {
            let [x, y] = split([a[k], b[k]], &mut last[k], if k == 1 || k == 2 { how } else { EACH });
            let (x, y) = (fold(x), fold(y));
            let (n, m) = (bits(x), bits(y));
            wide[k][g] = (n | m << 4) as u8;
            for (z, n) in [(x, n), (y, m)] {
                _mm_storeu_si128(p as *mut V, _mm_shuffle_epi8(turn(z), _mm_setr_epi8(0, 8, 1, 9, 2, 10, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15)));
                p = p.add(2 * n);
            }
            // (after each kind: that is no more than SLACK behind the end)
            if p as usize > stop { return None; }
        }
    }
    (o as *mut u16).write_unaligned(MARK | mixed as u16 | (how as u16) << 1);
    (o.add(2) as *mut u32).write_unaligned(first);
    for (k, w) in wide[..many].iter().enumerate() { std::ptr::copy_nonoverlapping(w.as_ptr(), o.add(6 + k * GROUPS / 2), GROUPS / 2); }
    Some(p as usize - o as usize)
}
/// The lowest bits of a byte that says which of sixteen bytes there are
static THERE: [[u8; 16]; 9] = { let mut t = [[0; 16]; 9]; let mut n = 0; while n < 9 { let mut i = 0; while i < 2 * n { t[n][i] = 255; i += 1; } n += 1; } t };
/// Each is what all before it add up to.
#[inline(always)]
unsafe fn sums(d: V, l: V) -> V {
    let d = _mm_add_epi8(d, _mm_slli_si128(d, 1));
    let d = _mm_add_epi8(d, _mm_slli_si128(d, 2));
    let d = _mm_add_epi8(d, _mm_slli_si128(d, 4));
    _mm_add_epi8(_mm_add_epi8(d, _mm_slli_si128(d, 8)), end(l))
}
/// In the first word: these are 565
const SMALL: u16 = 8;
/// Sixteens of a page of them
const MANY: usize = PAGE / 32;
#[inline(always)]
unsafe fn half(g: V) -> V { _mm_and_si128(_mm_srli_epi16(g, 1), _mm_set1_epi8(0x7f)) }
/// `pack` for pixels of 16 bits
///
/// # Safety
/// As for `pack`
pub unsafe fn pack_565(s: *const u8, o: *mut u8, most: usize) -> Option<usize> {
    let q = s as *const V;
    let load = |g: usize, less: bool| {
        let (a, b) = (_mm_loadu_si128(q.add(g * 2)), _mm_loadu_si128(q.add(g * 2 + 1)));
        let (five, six) = (_mm_set1_epi16(31), _mm_set1_epi16(63));
        let gr = _mm_packus_epi16(_mm_and_si128(_mm_srli_epi16(a, 5), six), _mm_and_si128(_mm_srli_epi16(b, 5), six));
        let (r, bl) = (_mm_packus_epi16(_mm_srli_epi16(a, 11), _mm_srli_epi16(b, 11)), _mm_packus_epi16(_mm_and_si128(a, five), _mm_and_si128(b, five)));
        if less { let h = half(gr); [gr, _mm_sub_epi8(r, h), _mm_sub_epi8(bl, h)] } else { [gr, r, bl] }
    };
    let mut cost = [0; 2];
    for g in (1..MANY).step_by(8) { for (k, c) in cost.iter_mut().enumerate() { let (z, v) = (load(g - 1, k == 1), load(g, k == 1)); *c += bits(fold(less(v[1], z[1]))) + bits(fold(less(v[2], z[2]))); } }
    let how = cost[1] < cost[0];
    let mut p = o.add(4 + 3 * MANY / 2);
    let stop = o as usize + most;
    if p as usize > stop { return None; }
    let first = (s as *const u16).read_unaligned();
    let mut wide = [[0u8; MANY / 2]; 3];
    // (what comes before the first one is the first one)
    let mut last = load(0, how).map(|v| _mm_shuffle_epi8(v, _mm_setzero_si128()));
    for g in 0..MANY {
        let v = load(g, how);
        for k in 0..3 {
            let z = fold(less(v[k], last[k]));
            last[k] = v[k];
            let n = bits(z);
            wide[k][g / 2] |= (n as u8) << (g % 2 * 4);
            _mm_storeu_si128(p as *mut V, _mm_shuffle_epi8(turn(z), _mm_setr_epi8(0, 8, 1, 9, 2, 10, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15)));
            p = p.add(2 * n);
        }
        if p as usize > stop { return None; }
    }
    (o as *mut u16).write_unaligned(MARK | SMALL | (how as u16) << 1);
    (o.add(2) as *mut u16).write_unaligned(first);
    for (k, w) in wide.iter().enumerate() { std::ptr::copy_nonoverlapping(w.as_ptr(), o.add(4 + k * MANY / 2), MANY / 2); }
    Some(p as usize - o as usize)
}
unsafe fn unpack_565(s: *const u8, o: *mut u8, less: bool) {
    let f = (s.add(2) as *const u16).read_unaligned();
    let (g, r, b) = ((f >> 5 & 63) as i8, (f >> 11) as i8, (f & 31) as i8);
    let h = if less { g >> 1 } else { 0 };
    let mut last = [_mm_set1_epi8(g), _mm_set1_epi8(r.wrapping_sub(h)), _mm_set1_epi8(b.wrapping_sub(h))];
    let wide = s.add(4);
    let mut p = wide.add(3 * MANY / 2);
    for g in 0..MANY {
        for (k, l) in last.iter_mut().enumerate() { *l = sums(next(&mut p, (*wide.add(k * MANY / 2 + g / 2) >> (g % 2 * 4) & 15) as usize), *l); }
        let [gr, r, b] = last;
        let h = if less { half(gr) } else { _mm_setzero_si128() };
        let (r, b, z) = (_mm_add_epi8(r, h), _mm_add_epi8(b, h), _mm_setzero_si128());
        let of = |r: V, g: V, b: V| _mm_or_si128(_mm_or_si128(_mm_slli_epi16(r, 11), _mm_slli_epi16(g, 5)), b);
        let q = (o as *mut V).add(g * 2);
        _mm_storeu_si128(q, of(_mm_unpacklo_epi8(r, z), _mm_unpacklo_epi8(gr, z), _mm_unpacklo_epi8(b, z)));
        _mm_storeu_si128(q.add(1), of(_mm_unpackhi_epi8(r, z), _mm_unpackhi_epi8(gr, z), _mm_unpackhi_epi8(b, z)));
    }
}
/// The next sixteen of n bits, by how much each differs from the one before
#[inline(always)]
unsafe fn next(p: &mut *const u8, n: usize) -> V {
    let x = _mm_and_si128(_mm_loadu_si128(*p as *const V), _mm_loadu_si128(THERE[n.min(8)].as_ptr() as *const V));
    *p = p.add(2 * n);
    let z = turn(_mm_shuffle_epi8(x, _mm_setr_epi8(0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5, 7, 9, 11, 13, 15)));
    _mm_xor_si128(half(z), _mm_sub_epi8(_mm_setzero_si128(), _mm_and_si128(z, _mm_set1_epi8(1))))
}
/// # Safety
/// `s` comes from `pack`, and SLACK bytes behind it can be read; `o` has room for a page.
pub unsafe fn unpack(s: *const u8, o: *mut u8) {
    let head = (s as *const u16).read_unaligned();
    if head & PLANE != 0 { return unpack_plane(s, o, head); }
    if head & SMALL != 0 { return unpack_565(s, o, head & 2 != 0); }
    let (mixed, how) = (head & 1 != 0, (head >> 1 & 3) as usize);
    if mixed { open::<4>(s, o, how) } else { open::<3>(s, o, how) }
}
#[inline(always)]
unsafe fn open<const MANY: usize>(s: *const u8, o: *mut u8, how: usize) {
    let first = (s.add(2) as *const u32).read_unaligned();
    let wide = s.add(6);
    let mut p = wide.add(MANY * GROUPS / 2);
    let mut last = start(first);
    for g in 0..GROUPS / 2 {
        let mut v = [[last[3]; 2]; 4];
        for k in 0..MANY {
            let n = *wide.add(k * GROUPS / 2 + g) as usize;
            let (x, y) = (next(&mut p, n & 15), next(&mut p, n >> 4));
            let l = last[k];
            let a = sums(x, l);
            (v[k], last[k]) = match if k == 1 || k == 2 { how } else { EACH } {
                EACH => { let b = sums(y, a); ([a, b], b) }
                EVEN => (join(a, _mm_add_epi8(y, a)), a),
                _ => (join(_mm_add_epi8(y, _mm_alignr_epi8(a, l, 15)), a), a),
            };
        }
        for h in 0..2 {
            let [gr, r, b, a] = [v[0][h], v[1][h], v[2][h], v[3][h]];
            let (r, b) = (_mm_add_epi8(r, gr), _mm_add_epi8(b, gr));
            let (x, y, z, w) = (_mm_unpacklo_epi8(r, gr), _mm_unpackhi_epi8(r, gr), _mm_unpacklo_epi8(b, a), _mm_unpackhi_epi8(b, a));
            let q = (o as *mut V).add((g * 2 + h) * 4);
            _mm_storeu_si128(q, _mm_unpacklo_epi16(x, z));
            _mm_storeu_si128(q.add(1), _mm_unpackhi_epi16(x, z));
            _mm_storeu_si128(q.add(2), _mm_unpacklo_epi16(y, w));
            _mm_storeu_si128(q.add(3), _mm_unpackhi_epi16(y, w));
        }
    }
}

// ---- planes ----
/// In the first word: a plane. The lowest two bits say what a sample is compared with, and the next one that it has two bytes
const PLANE: u16 = 16;
const WIDE: u16 = 4;
/// With the one before it; with the one above; with what is above plus how much the one before it differs from what is above that. In the first line it is always the one before.
const LEFT: usize = 0;
const ABOVE: usize = 1;
const BOTH: usize = 2;
/// Sixteens of a page
const PARTS: usize = PAGE / 16;
/// The mark, how long a line is, the first sample; then how many bits, four for each sixteen
const FRONT: usize = 6 + PARTS / 2;

/// Is this page part of a plane, and do its samples have two bytes? 32 neighbours in different places say it: most of them have to be nearly the same.
///
/// # Safety
/// `s` points to a page.
pub unsafe fn like_plane(s: *const u8) -> Option<bool> {
    let (mut near, mut same, mut far, mut alike, mut ten) = (0, 0, 0, 0, true);
    for i in 0..32 {
        let v = (s.add(i * 128 + 36) as *const u32).read_unaligned().to_le_bytes();
        near += (v[0].abs_diff(v[1]) <= 12) as u32;
        same += (v[0] == v[1]) as u32;
        let (a, b) = (u16::from_le_bytes([v[0], v[1]]), u16::from_le_bytes([v[2], v[3]]));
        ten &= a < 1024 && b < 1024;
        far += (a.abs_diff(b) <= 48) as u32;
        alike += (a == b) as u32;
    }
    // (numbers below 256 in two bytes each are something else as a rule)
    if ten && far >= 26 && alike < 30 && near < 26 { Some(true) } else if near >= 26 && same < 30 { Some(false) } else { None }
}
/// How long a line is: the distance at which sixteens from the second half of the page are most like what is there
unsafe fn line(s: *const u8) -> usize {
    let (mut best, mut least) = (0, u64::MAX);
    for d in (64..=PAGE / 2).step_by(16) {
        let mut sum = _mm_setzero_si128();
        for k in 0..8 {
            let p = s.add(PAGE / 2 + k * 248);
            sum = _mm_add_epi64(sum, _mm_sad_epu8(_mm_loadu_si128(p as *const V), _mm_loadu_si128(p.sub(d) as *const V)));
        }
        let v = _mm_cvtsi128_si64(sum) as u64 + _mm_extract_epi64(sum, 1) as u64;
        if v < least { (best, least) = (d, v); }
    }
    best
}
#[inline(always)]
unsafe fn load(p: *const u8) -> V { _mm_loadu_si128(p as *const V) }
#[inline(always)]
unsafe fn store(p: *mut u8, v: V) { _mm_storeu_si128(p as *mut V, v) }
/// 0, -1, 1, -2 ... are 0, 1, 2, 3 ..., with two bytes
#[inline(always)]
unsafe fn fold_two(d: V) -> V { _mm_xor_si128(_mm_add_epi16(d, d), _mm_srai_epi16(d, 15)) }
/// `pack` for a plane
///
/// # Safety
/// As for `pack`
pub unsafe fn pack_plane(s: *const u8, o: *mut u8, most: usize, two: bool) -> Option<usize> {
    let d = line(s);
    // what is kept of the sixteen at i, compared like this
    let rest = |i: usize, how: usize| {
        let v = load(s.add(i));
        let b = if two { 2 } else { 1 };
        let less = |a: V, b: V| if two { _mm_sub_epi16(a, b) } else { _mm_sub_epi8(a, b) };
        if i < d || how == LEFT { return less(v, if i == 0 { let f = _mm_set1_epi16((s as *const i16).read_unaligned()); if two { _mm_alignr_epi8(v, f, 14) } else { _mm_alignr_epi8(v, _mm_shuffle_epi8(f, _mm_setzero_si128()), 15) } } else { load(s.add(i - b)) }); }
        let e = less(v, load(s.add(i - d)));
        if how == ABOVE { return e; }
        // at the start of the second line there is nothing before it
        less(e, if i == d { if two { _mm_slli_si128(e, 2) } else { _mm_slli_si128(e, 1) } } else { less(load(s.add(i - b)), load(s.add(i - b - d))) })
    };
    // two sixteens as numbers without a sign; of samples with two bytes first the low bytes of all, then the high ones
    let pair = |i: usize, how: usize| { let (x, y) = (rest(i, how), rest(i + 16, how)); if two { part(fold_two(x), fold_two(y)) } else { [fold(x), fold(y)] } };
    let mut cost = [0; 3];
    for i in (96..PAGE).step_by(160) { for (how, c) in cost.iter_mut().enumerate() { let [x, y] = pair(i, how); *c += bits(x) + bits(y); } }
    let how = if cost[LEFT] <= cost[ABOVE] && cost[LEFT] <= cost[BOTH] { LEFT } else if cost[ABOVE] <= cost[BOTH] { ABOVE } else { BOTH };
    let mut p = o.add(FRONT);
    let stop = o as usize + most;
    if p as usize > stop { return None; }
    for g in 0..PARTS / 2 {
        let v = pair(g * 32, how);
        let mut n = [0; 2];
        for (z, n) in v.into_iter().zip(n.iter_mut()) {
            *n = bits(z);
            store(p, _mm_shuffle_epi8(turn(z), _mm_setr_epi8(0, 8, 1, 9, 2, 10, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15)));
            p = p.add(2 * *n);
        }
        *o.add(6 + g) = (n[0] | n[1] << 4) as u8;
        if p as usize > stop { return None; }
    }
    (o as *mut u16).write_unaligned(MARK | PLANE | if two { WIDE } else { 0 } | how as u16);
    (o.add(2) as *mut u16).write_unaligned(d as u16);
    (o.add(4) as *mut u16).write_unaligned((s as *const u16).read_unaligned());
    Some(p as usize - o as usize)
}
/// The next sixteen of n bits as they were written
#[inline(always)]
unsafe fn raw(p: &mut *const u8, n: usize) -> V {
    let x = _mm_and_si128(load(*p), load(THERE[n.min(8)].as_ptr()));
    *p = p.add(2 * n);
    turn(_mm_shuffle_epi8(x, _mm_setr_epi8(0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5, 7, 9, 11, 13, 15)))
}
/// `sums` with two bytes
#[inline(always)]
unsafe fn sums_two(d: V, l: V) -> V {
    let d = _mm_add_epi16(d, _mm_slli_si128(d, 2));
    let d = _mm_add_epi16(d, _mm_slli_si128(d, 4));
    _mm_add_epi16(_mm_add_epi16(d, _mm_slli_si128(d, 8)), _mm_shuffle_epi8(l, _mm_set1_epi16(0x0f0e)))
}
unsafe fn unpack_plane(s: *const u8, o: *mut u8, head: u16) {
    match ((head & 3) as usize, head & WIDE != 0) {
        (LEFT, false) => plane::<LEFT, false>(s, o),
        (ABOVE, false) => plane::<ABOVE, false>(s, o),
        (_, false) => plane::<BOTH, false>(s, o),
        (LEFT, true) => plane::<LEFT, true>(s, o),
        (ABOVE, true) => plane::<ABOVE, true>(s, o),
        (_, true) => plane::<BOTH, true>(s, o),
    }
}
#[inline(always)]
unsafe fn plane<const HOW: usize, const TWO: bool>(s: *const u8, o: *mut u8) {
    let d = (s.add(2) as *const u16).read_unaligned() as usize;
    let f = _mm_set1_epi16((s.add(4) as *const i16).read_unaligned());
    let mut last = if TWO { f } else { _mm_shuffle_epi8(f, _mm_setzero_si128()) };
    let mut p = s.add(FRONT);
    for g in 0..PARTS / 2 {
        let n = *s.add(6 + g) as usize;
        let (x, y) = (raw(&mut p, n & 15), raw(&mut p, n >> 4));
        let v = if TWO { join(x, y) } else { [x, y] };
        for (k, z) in v.into_iter().enumerate() {
            let i = g * 32 + k * 16;
            let one = _mm_set1_epi8(1);
            let e = if TWO { _mm_xor_si128(_mm_srli_epi16(z, 1), _mm_sub_epi16(_mm_setzero_si128(), _mm_and_si128(z, _mm_set1_epi16(1)))) } else { _mm_xor_si128(half(z), _mm_sub_epi8(_mm_setzero_si128(), _mm_and_si128(z, one))) };
            let add = |a: V, b: V| if TWO { _mm_add_epi16(a, b) } else { _mm_add_epi8(a, b) };
            let v = if HOW == LEFT || i < d { last = if TWO { sums_two(e, last) } else { sums(e, last) }; last } else {
                let up = load(o.add(i - d));
                if HOW == ABOVE { add(e, up) } else {
                    if i == d { last = _mm_setzero_si128(); }
                    last = if TWO { sums_two(e, last) } else { sums(e, last) };
                    add(last, up)
                }
            };
            store(o.add(i), v);
        }
    }
}
