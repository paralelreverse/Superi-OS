//! A finished picture on its way into a window: the colours in the order that windows have, and the size of the window.
//!
//! Nothing in here asks for memory. A thread that is none of the device's does this work (win/carry.rs), and what it uses comes from whoever calls it.

/// Red, green, blue as the device has them, to blue, green, red. Neither has to lie at a multiple of four.
pub unsafe fn turn(from: *const u8, to: *mut u8, n: usize) {
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        let (ga, low) = (_mm_set1_epi32(0xff00_ff00u32 as i32), _mm_set1_epi32(0xff));
        while i + 4 <= n {
            let v = _mm_loadu_si128(from.add(i * 4) as *const __m128i);
            let r = _mm_slli_epi32(_mm_and_si128(v, low), 16);
            let b = _mm_and_si128(_mm_srli_epi32(v, 16), low);
            _mm_storeu_si128(to.add(i * 4) as *mut __m128i, _mm_or_si128(_mm_and_si128(v, ga), _mm_or_si128(r, b)));
            i += 4;
        }
    }
    while i < n {
        let v = (from.add(i * 4) as *const u32).read_unaligned();
        (to.add(i * 4) as *mut u32).write_unaligned(v & 0xff00_ff00 | (v & 0xff) << 16 | v >> 16 & 0xff);
        i += 1;
    }
}
/// The same for pixels with 16 bits, five for red, six for green, five for blue
pub unsafe fn widen(from: *const u8, to: *mut u8, n: usize) {
    for i in 0..n {
        let v = (from.add(i * 2) as *const u16).read_unaligned() as u32;
        let (r, g, b) = (v >> 11, v >> 5 & 63, v & 31);
        (to.add(i * 4) as *mut u32).write_unaligned(0xff00_0000 | (r << 3 | r >> 2) << 16 | (g << 2 | g >> 4) << 8 | b << 3 | b >> 2);
    }
}

/// For one column of the window: where it begins in the picture of the device and how many pixels it takes from there, and how much of the first, of each
/// one in the middle and of the last, of 256 together. A picture that grows takes two at most, one that shrinks all that the column covers.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C)]
struct Span { at: u32, n: u16, first: u16, mid: u16, last: u16 }
fn span(i: i32, from: i32, to: i32) -> Span {
    let (i, from, to) = (i as i64, from as i64, to as i64);
    if to >= from {
        // the middle of this pixel, among the middles of the others
        let p = ((2 * i + 1) * from * 128 / to - 128).max(0);
        let (at, f) = (p >> 8, (p & 255) as u16);
        if at >= from - 1 || f == 0 { return Span { at: at.min(from - 1) as u32, n: 1, first: 256, mid: 0, last: 0 }; }
        return Span { at: at as u32, n: 2, first: 256 - f, mid: 0, last: f };
    }
    let (a, b) = (i * from, (i + 1) * from);
    let (l, r) = (a / to, (b + to - 1) / to);
    let n = (r - l) as u16;
    if n < 2 { return Span { at: l as u32, n: 1, first: 256, mid: 0, last: 0 }; }
    let part = |x: i64| ((x * 256 + from / 2) / from) as u16;
    let (first, mut mid) = (part((l + 1) * to - a), part(to));
    // what is rounded away or added goes to the last one, which must not become less than nothing
    while first as u32 + mid as u32 * (n as u32 - 2) > 256 { mid -= 1; }
    Span { at: l as u32, n, first, mid, last: 256 - first - mid * (n - 2) }
}
#[inline(always)]
fn times(p: u32, k: u32) -> (u32, u32) { ((p & 0xff_00ff) * k, (p >> 8 & 0xff_00ff) * k) }
#[inline(always)]
fn whole(a: u32, b: u32) -> u32 { (a + 0x80_0080) >> 8 & 0xff_00ff | (b + 0x80_0080) & 0xff00_ff00 }

/// Bytes that a picture `to` wide needs
pub fn room(to: i32) -> usize { to.max(0) as usize * (std::mem::size_of::<Span>() + 4 * 4) }
/// Which size the numbers in the memory are for
pub struct Fit { key: (i32, i32, usize) }
impl Fit {
    pub const fn new() -> Fit { Fit { key: (0, 0, 0) } }
    /// Part `r` (left, top, right, bottom) of the picture in its new size. `px`: the one of the device, `step` bytes a line; `out`: where the part goes, `pace` bytes a line;
    /// `mem`: `room` bytes that stay the same from one call to the next, at a multiple of four.
    pub unsafe fn draw(&mut self, mem: *mut u8, px: *const u8, step: usize, from: (i32, i32), to: (i32, i32), r: [i32; 4], out: *mut u8, pace: usize) {
        if from.0 <= 0 || from.1 <= 0 || r[0] >= r[2] || r[1] >= r[3] { return; }
        let all = to.0 as usize;
        let xs = mem as *mut Span;
        if self.key != (from.0, to.0, mem as usize) { self.key = (from.0, to.0, mem as usize); for x in 0..to.0 { xs.add(x as usize).write(span(x, from.0, to.0)); } }
        let xs = std::slice::from_raw_parts(xs.add(r[0] as usize), (r[2] - r[0]) as usize);
        let w = xs.len();
        // two lines of the device in their new width (neighbours, so one lies at an even number and one at an odd one), and the sum of a line of the window
        let rows = mem.add(all * std::mem::size_of::<Span>()) as *mut u32;
        let row = |k: usize| std::slice::from_raw_parts_mut(rows.add(all * k), w);
        let sum = std::slice::from_raw_parts_mut(rows.add(all * 2), w * 2);
        let mut have = [u32::MAX; 2];
        let mut line = |l: u32| -> &[u32] { let k = (l & 1) as usize; if have[k] != l { across(std::slice::from_raw_parts(px.add(l as usize * step) as *const u32, from.0 as usize), xs, row(k)); have[k] = l; } row(k) };
        for y in r[1]..r[3] {
            let s = span(y, from.1, to.1);
            let o = std::slice::from_raw_parts_mut(out.add((y - r[1]) as usize * pace) as *mut u32, w);
            match s.n {
                1 => o.copy_from_slice(line(s.at)),
                2 => { let _ = line(s.at); let b = line(s.at + 1); mix(row((s.at & 1) as usize), b, s.first, s.last, o); }
                n => { for k in 0..n { add(line(s.at + k as u32), if k == 0 { s.first } else if k == n - 1 { s.last } else { s.mid }, k == 0, sum); } done(sum, o); }
            }
        }
    }
}
/// a * j + b * k, of 256 together
fn mix(a: &[u32], b: &[u32], j: u16, k: u16, o: &mut [u32]) {
    let n = o.len().min(a.len()).min(b.len());
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        let (z, half, j, k) = (_mm_setzero_si128(), _mm_set1_epi16(128), _mm_set1_epi16(j as i16), _mm_set1_epi16(k as i16));
        while i + 4 <= n {
            let (p, q) = (_mm_loadu_si128(a.as_ptr().add(i) as *const __m128i), _mm_loadu_si128(b.as_ptr().add(i) as *const __m128i));
            let lo = _mm_add_epi16(_mm_mullo_epi16(_mm_unpacklo_epi8(p, z), j), _mm_mullo_epi16(_mm_unpacklo_epi8(q, z), k));
            let hi = _mm_add_epi16(_mm_mullo_epi16(_mm_unpackhi_epi8(p, z), j), _mm_mullo_epi16(_mm_unpackhi_epi8(q, z), k));
            _mm_storeu_si128(o.as_mut_ptr().add(i) as *mut __m128i, _mm_packus_epi16(_mm_srli_epi16(_mm_add_epi16(lo, half), 8), _mm_srli_epi16(_mm_add_epi16(hi, half), 8)));
            i += 4;
        }
    }
    while i < n { let (p, q) = (times(a[i], j as u32), times(b[i], k as u32)); o[i] = whole(p.0 + q.0, p.1 + q.1); i += 1; }
}
/// One more line, `k` of 256 of it. The sums: four pixels in eight numbers, two of 16 bits in each
fn add(a: &[u32], k: u16, first: bool, sum: &mut [u32]) {
    let n = a.len();
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        let (z, k) = (_mm_setzero_si128(), _mm_set1_epi16(k as i16));
        while i + 4 <= n {
            let p = _mm_loadu_si128(a.as_ptr().add(i) as *const __m128i);
            let to = sum.as_mut_ptr().add(i * 2) as *mut __m128i;
            let (mut lo, mut hi) = (_mm_mullo_epi16(_mm_unpacklo_epi8(p, z), k), _mm_mullo_epi16(_mm_unpackhi_epi8(p, z), k));
            if !first { lo = _mm_add_epi16(lo, _mm_loadu_si128(to)); hi = _mm_add_epi16(hi, _mm_loadu_si128(to.add(1))); }
            _mm_storeu_si128(to, lo);
            _mm_storeu_si128(to.add(1), hi);
            i += 4;
        }
    }
    while i < n { let t = times(a[i], k as u32); let s = &mut sum[i * 2..][..2]; if first { (s[0], s[1]) = t; } else { s[0] += t.0; s[1] += t.1; } i += 1; }
}
fn done(sum: &[u32], o: &mut [u32]) {
    let n = o.len();
    let mut i = 0;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        let half = _mm_set1_epi16(128);
        while i + 4 <= n {
            let p = sum.as_ptr().add(i * 2) as *const __m128i;
            let f = |v| _mm_srli_epi16(_mm_add_epi16(v, half), 8);
            _mm_storeu_si128(o.as_mut_ptr().add(i) as *mut __m128i, _mm_packus_epi16(f(_mm_loadu_si128(p)), f(_mm_loadu_si128(p.add(1)))));
            i += 4;
        }
    }
    while i < n { o[i] = whole(sum[i * 2], sum[i * 2 + 1]); i += 1; }
}
fn across(s: &[u32], xs: &[Span], row: &mut [u32]) {
    for (o, x) in row.iter_mut().zip(xs) {
        let at = x.at as usize;
        if x.n == 1 { *o = s[at]; continue; }
        let (mut a, mut b) = times(s[at], x.first as u32);
        for p in &s[at + 1..at + x.n as usize - 1] { let t = times(*p, x.mid as u32); a += t.0; b += t.1; }
        let t = times(s[at + x.n as usize - 1], x.last as u32);
        *o = whole(a + t.0, b + t.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dice() -> impl FnMut() -> u32 { let mut r = 0x9876_5432_1234_5671u64; move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 16) as u32 } }
    #[test]
    fn colours() {
        let mut next = dice();
        for n in [0usize, 1, 3, 4, 5, 17] {
            let a: Vec<u32> = (0..n).map(|_| next()).collect();
            let mut b = vec![0u32; n];
            unsafe { turn(a.as_ptr() as *const u8, b.as_mut_ptr() as *mut u8, n); }
            for (a, b) in a.iter().zip(&b) { let (a, b) = (a.to_le_bytes(), b.to_le_bytes()); assert_eq!([a[2], a[1], a[0], a[3]], b); }
        }
        let mut b = [0u32; 4];
        unsafe { widen([0xf800u16, 0x07e0, 0x001f, 0xffff].as_ptr() as *const u8, b.as_mut_ptr() as *mut u8, 4); }
        assert_eq!(b, [0xffff_0000, 0xff00_ff00, 0xff00_00ff, 0xffff_ffff]);
    }
    /// Every pixel of a line is shared out completely, and nobody reaches beyond the end.
    #[test]
    fn shares() {
        for from in [1, 2, 7, 100, 480, 854] { for to in [1, 2, 3, 50, 99, 100, 101, 321, 480, 854, 1080, 1921] {
            let mut last = 0;
            for i in 0..to {
                let s = span(i, from, to);
                assert!(s.n >= 1 && s.at + s.n as u32 <= from as u32, "{from} to {to} at {i}: {s:?}");
                let sum = match s.n { 1 => s.first as u32, n => s.first as u32 + s.mid as u32 * (n as u32 - 2) + s.last as u32 };
                assert_eq!(sum, 256, "{from} to {to} at {i}: {s:?}");
                assert!(s.at >= last && s.at <= last + s.n as u32 + from as u32 / to as u32 + 1);
                last = s.at;
            }
        } }
    }
    fn size(px: &[u32], from: (i32, i32), to: (i32, i32), r: [i32; 4]) -> Vec<u32> {
        let mut mem = vec![0u32; room(to.0) / 4];
        let (w, h) = ((r[2] - r[0]) as usize, (r[3] - r[1]) as usize);
        let mut o = vec![0u32; w * h];
        unsafe { Fit::new().draw(mem.as_mut_ptr() as *mut u8, px.as_ptr() as *const u8, from.0 as usize * 4, from, to, r, o.as_mut_ptr() as *mut u8, w * 4); }
        o
    }
    /// One colour stays what it is; a part is the same as that part of the whole; half the size is the mean of four.
    #[test]
    fn sizes() {
        let mut next = dice();
        let from = (40, 24);
        let px: Vec<u32> = (0..from.0 * from.1).map(|_| next()).collect();
        for to in [(40, 24), (20, 12), (13, 9), (39, 23), (41, 25), (97, 60), (7, 50)] {
            let one = size(&vec![0x80ff_1203; px.len()], from, to, [0, 0, to.0, to.1]);
            assert!(one.iter().all(|p| *p == 0x80ff_1203), "{to:?}: {:x}", one[0]);
            let all = size(&px, from, to, [0, 0, to.0, to.1]);
            let r = [to.0 / 3, to.1 / 4, to.0 - 1, to.1 - 2];
            let part = size(&px, from, to, r);
            for y in r[1]..r[3] { for x in r[0]..r[2] { assert_eq!(part[((y - r[1]) * (r[2] - r[0]) + x - r[0]) as usize], all[(y * to.0 + x) as usize], "{to:?} at {x},{y}"); } }
            if to == from { assert_eq!(all, px); }
            if to == (20, 12) { for y in 0..12 { for x in 0..20 { for c in 0..4 {
                let at = |x: i32, y: i32| px[(y * 40 + x) as usize] >> (c * 8) & 255;
                let want = (at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1)) as f32 / 4.;
                assert!(((all[(y * 20 + x) as usize] >> (c * 8) & 255) as f32 - want).abs() <= 1.);
            } } } }
        }
    }
}
