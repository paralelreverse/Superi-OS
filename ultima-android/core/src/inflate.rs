// Parts follow libdeflate (MIT), see NOTICE
//! Deflate, unpacked in one go. A quarter of the first start of an app was unpacking its DEX files. What comes piece by piece, from an app or from the network,
//! goes through `natives::io::Inf`; here all of the input is there already, and that allows eight bytes of it at a time, and three letters without looking again.
//! What is damaged gives None or fewer bytes, never more than that.

/// An entry of a table: how many bits the code has (8), how many follow it (5), what it is (3), a letter, a length, a distance or where the second table begins (16)
const LETTER: u32 = 0;
const BASE: u32 = 1 << 13;
const END: u32 = 2 << 13;
const MORE: u32 = 3 << 13;
const BAD: u32 = 4 << 13;
const KIND: u32 = 7 << 13;
const LIT: u32 = 11;
const DIST: u32 = 8;
/// What the longest codes need at most (zlib's `enough`: 2342 and 402)
const LITS: usize = 2400;
const DISTS: usize = 420;
const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_MORE: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_MORE: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

fn letter(s: usize) -> u32 { match s { 0..=255 => LETTER | (s as u32) << 16, 256 => END, 257..=285 => BASE | (LEN_BASE[s - 257] as u32) << 16 | (LEN_MORE[s - 257] as u32) << 8, _ => BAD } }
fn distance(s: usize) -> u32 { if s < 30 { BASE | (DIST_BASE[s] as u32) << 16 | (DIST_MORE[s] as u32) << 8 } else { BAD } }
fn plain(s: usize) -> u32 { (s as u32) << 16 }
/// The table for these lengths of codes: the first `root` bits say it, or where to look with the ones behind them
fn table(t: &mut [u32], root: u32, lens: &[u8], of: fn(usize) -> u32) -> Option<()> {
    let mut count = [0u32; 16];
    for l in lens { count[*l as usize] += 1; }
    count[0] = 0;
    let (mut next, mut code, mut left) = ([0u32; 16], 0, 1i32);
    for l in 1..16 { left = (left << 1) - count[l] as i32; if left < 0 { return None; } code = (code + count[l - 1]) << 1; next[l] = code; }
    let size = 1usize << root;
    t[..size].fill(BAD);
    let each = |go: &mut dyn FnMut(usize, u32, usize) -> Option<()>| { let mut next = next; for (s, l) in lens.iter().enumerate() { let l = *l as u32; if l == 0 { continue; } let c = next[l as usize]; next[l as usize] += 1; go(s, l, (c.reverse_bits() >> (32 - l)) as usize)?; } Some(()) };
    if count[root as usize + 1..].iter().any(|n| *n != 0) {
        // how long are the longest ones behind each beginning?
        each(&mut |_, l, c| { if l > root { let e = &mut t[c & (size - 1)]; *e = MORE | (*e >> 8 & 31).max(l - root) << 8; } Some(()) })?;
        let mut at = size;
        for i in 0..size { if t[i] & KIND == MORE { let n = 1 << (t[i] >> 8 & 31); t[i] |= (at as u32) << 16; t.get_mut(at..at + n)?.fill(BAD); at += n; } }
    }
    each(&mut |s, l, c| {
        let e = of(s) | l;
        if l <= root { for k in (c..size).step_by(1 << l) { t[k] = e; } return Some(()); }
        let m = t[c & (size - 1)];
        let (from, n) = ((m >> 16) as usize, 1usize << (m >> 8 & 31));
        for k in (c >> root..n).step_by(1 << (l - root)) { t[from + k] = e; }
        Some(())
    })
}

struct Bits<'a> { src: &'a [u8], at: usize, /* up to here somebody has seen to it that the input is there */ there: usize, bits: u64, n: u32 }
impl Bits<'_> {
    /// At least 56 bits, or all that are left
    #[inline(always)]
    fn fill(&mut self) {
        if self.at + 8 <= self.there {
            self.bits |= u64::from_le(unsafe { (self.src.as_ptr().add(self.at) as *const u64).read_unaligned() }) << self.n;
            self.at += (63 - self.n >> 3) as usize;
            self.n |= 56;
        } else { self.slow(); }
    }
    #[cold]
    fn slow(&mut self) {
        // a piece of input at a time, so that a lazily mapped file is not read ahead
        if self.there < self.src.len() { let e = (self.there + (64 << 10)).min(self.src.len()); crate::mem::all(&self.src[self.there..e]); self.there = e; return self.fill(); }
        while self.n < 56 && self.at < self.src.len() { self.bits |= (self.src[self.at] as u64) << self.n; self.at += 1; self.n += 8; }
    }
    #[inline(always)]
    fn drop(&mut self, k: u32) -> Option<()> { if k > self.n { return None; } self.bits >>= k; self.n -= k; Some(()) }
    /// No more than 16
    fn take(&mut self, k: u32) -> Option<u32> { self.fill(); let v = self.bits as u32 & (1 << k) - 1; self.drop(k)?; Some(v) }
}

/// As far as somebody can look back
const BACK: usize = 32 << 10;
const PIECE: usize = 256 << 10;
/// A copy may write so much more than it should, and a letter comes before it
const SLACK: usize = 258 + 16;
/// Unpacks `src` and gives it away in pieces, each with how much of the input has been used by then. How much there was in all; None if it is damaged or `give` says no.
pub fn inflate(src: &[u8], mut give: impl FnMut(&[u8], usize) -> bool) -> Option<u64> {
    let mut b = Bits { src, at: 0, there: 0, bits: 0, n: 0 };
    let mut out = vec![0u8; BACK + PIECE + SLACK];
    // `o` begins with what was given away before, `from` bytes of it
    let (mut o, mut from, mut all) = (0usize, 0usize, 0u64);
    let (mut lit, mut dist) = ([0u32; LITS], [0u32; DISTS]);
    macro_rules! give { () => { {
        if o > from && !give(&out[from..o], b.at - (b.n >> 3) as usize) { return None; }
        all += (o - from) as u64;
        if o > BACK { out.copy_within(o - BACK..o, 0); o = BACK; }
        from = o;
    } } }
    loop {
        let last = b.take(1)?;
        match b.take(2)? {
            0 => {
                b.drop(b.n & 7)?;
                b.at -= (b.n >> 3) as usize;
                (b.bits, b.n) = (0, 0);
                let (n, not) = (b.take(16)?, b.take(16)?);
                if n != !not & 0xffff { return None; }
                b.at -= (b.n >> 3) as usize;
                (b.bits, b.n) = (0, 0);
                let mut n = n as usize;
                while n > 0 {
                    if o >= BACK + PIECE { give!(); }
                    let k = n.min(BACK + PIECE - o);
                    let part = src.get(b.at..b.at + k)?;
                    crate::mem::all(part);
                    out[o..o + k].copy_from_slice(part);
                    (o, b.at, n) = (o + k, b.at + k, n - k);
                }
                b.there = b.there.max(b.at);
                if last == 1 { break; }
                continue;
            }
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                table(&mut lit, LIT, &l, letter)?;
                table(&mut dist, DIST, &[5; 32], distance)?;
            }
            2 => {
                let (nl, nd, nc) = (b.take(5)? as usize + 257, b.take(5)? as usize + 1, b.take(4)? as usize + 4);
                let mut l = [0u8; 19];
                for k in &[16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15][..nc] { l[*k] = b.take(3)? as u8; }
                let mut t = [0u32; 128];
                table(&mut t, 7, &l, plain)?;
                let (mut l, mut k) = ([0u8; 320], 0);
                while k < nl + nd {
                    b.fill();
                    let e = t[b.bits as usize & 127];
                    if e & KIND == BAD { return None; }
                    b.drop(e & 255)?;
                    let (v, n) = match e >> 16 { 16 => (*l.get(k.checked_sub(1)?)?, 3 + b.take(2)?), 17 => (0, 3 + b.take(3)?), 18 => (0, 11 + b.take(7)?), v => (v as u8, 1) };
                    if k + n as usize > nl + nd { return None; }
                    l[k..k + n as usize].fill(v);
                    k += n as usize;
                }
                table(&mut lit, LIT, &l[..nl], letter)?;
                table(&mut dist, DIST, &l[nl..nl + nd], distance)?;
            }
            _ => return None,
        }
        loop {
            if o >= BACK + PIECE { give!(); }
            b.fill();
            let mut e = lit[b.bits as usize & (1 << LIT) - 1];
            // (out has room for `SLACK` bytes behind o)
            macro_rules! put { () => { { b.drop(e & 255)?; unsafe { *out.get_unchecked_mut(o) = (e >> 16) as u8; } o += 1; } } }
            if e & KIND == LETTER {
                put!();
                e = lit[b.bits as usize & (1 << LIT) - 1];
                if e & KIND == LETTER { put!(); e = lit[b.bits as usize & (1 << LIT) - 1]; if e & KIND == LETTER { put!(); continue; } }
                b.fill();
            }
            if e & KIND == MORE {
                e = lit[(e >> 16) as usize + (b.bits >> LIT) as usize % (1 << (e >> 8 & 31))];
                if e & KIND == LETTER { put!(); continue; }
            }
            if e & KIND != BASE { if e & KIND == END { b.drop(e & 255)?; break; } return None; }
            let more = |b: &Bits, e: u32| ((e >> 16) + ((b.bits >> (e & 255)) as u32 & (1 << (e >> 8 & 31)) - 1)) as usize;
            let n = more(&b, e);
            b.drop((e & 255) + (e >> 8 & 31))?;
            let mut e = dist[b.bits as usize & (1 << DIST) - 1];
            if e & KIND == MORE { e = dist[(e >> 16) as usize + (b.bits >> DIST) as usize % (1 << (e >> 8 & 31))]; }
            if e & KIND != BASE { return None; }
            let d = more(&b, e);
            b.drop((e & 255) + (e >> 8 & 31))?;
            if d > o { return None; }
            debug_assert!(o + SLACK <= out.len() && n <= 258);
            // eight bytes at a time, up to seven too many: they are written again, or nobody looks at them
            unsafe {
                let to = out.as_mut_ptr().add(o);
                if d >= 8 { let of = to.sub(d); let mut k = 0; while k < n { (to.add(k) as *mut u64).write_unaligned((of.add(k) as *const u64).read_unaligned()); k += 8; } }
                else if d == 1 { std::ptr::write_bytes(to, *to.sub(1), n); }
                else { for k in 0..n { *to.add(k) = *to.add(k).sub(d); } }
            }
            o += n;
        }
        if last == 1 { break; }
    }
    give!();
    let _ = (o, from);
    Some(all)
}
/// All of it. None if it is damaged or has more than `most` bytes
pub fn whole(src: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    v.try_reserve_exact(most.min(src.len().saturating_mul(1032))).ok()?;
    inflate(src, |b, _| { let fits = v.len() + b.len() <= most; if fits { v.extend_from_slice(b); } fits })?;
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn next(s: &mut u64) -> u64 { *s ^= *s << 13; *s ^= *s >> 7; *s ^= *s << 17; *s }
    /// Texts of several kinds: noise, few letters, copies from near and far, runs
    fn text(s: &mut u64, n: usize) -> Vec<u8> {
        let mut v = Vec::with_capacity(n + 300);
        while v.len() < n {
            let (r, k) = (next(s), next(s) as usize % 300 + 1);
            match r % 5 {
                0 => for _ in 0..k { v.push(next(s) as u8) },
                1 => for _ in 0..k * 4 { let x = next(s); v.push(b"etaoinshr"[(x % 9).min(x >> 8 & 15).min(8) as usize]) },
                2 if !v.is_empty() => { let d = next(s) as usize % v.len().min(BACK) + 1; for _ in 0..k { v.push(v[v.len() - d]) } }
                3 if !v.is_empty() => { let d = next(s) as usize % v.len().min(9) + 1; for _ in 0..k { v.push(v[v.len() - d]) } }
                _ => { let x = r as u8; v.resize(v.len() + k, x) }
            }
        }
        v.truncate(n);
        v
    }
    #[test]
    fn same_as_it_was() {
        let mut s = 88172645463325252;
        for i in 0..60 {
            let n = match i { 0 => 0, 1 => 1, 2..=40 => next(&mut s) as usize % 20_000, _ => next(&mut s) as usize % 1_500_000 };
            let t = text(&mut s, n);
            for level in [0, 1, 6, 9] { let z = miniz_oxide::deflate::compress_to_vec(&t, level); assert!(whole(&z, n).as_deref() == Some(&t[..]), "{i} {level} {n}"); if n > 0 { assert!(whole(&z, n - 1).is_none()); } }
        }
    }
    /// Damaged input ends, with whatever, and what is cut off is noticed.
    #[test]
    fn damaged() {
        let mut s = 1234567;
        for i in 0..400 {
            let n = next(&mut s) as usize % 30_000 + 100;
            let t = text(&mut s, n);
            let z = miniz_oxide::deflate::compress_to_vec(&t, [1, 6][i % 2]);
            assert!(whole(&z[..next(&mut s) as usize % z.len()], n).is_none());
            let mut y = z.clone();
            for _ in 0..next(&mut s) % 5 + 1 { let k = next(&mut s) as usize % y.len(); y[k] ^= 1 << (next(&mut s) % 8); }
            let old = miniz_oxide::inflate::decompress_to_vec_with_limit(&y, 1 << 22).ok();
            let new = whole(&y, 1 << 22);
            // (codes that are not complete were refused at once before, now only when somebody uses what is missing)
            if old.is_some() { assert!(old == new); }
            let r: Vec<u8> = (0..200).map(|_| next(&mut s) as u8).collect();
            let old = miniz_oxide::inflate::decompress_to_vec_with_limit(&r, 1 << 22).ok();
            let new = whole(&r, 1 << 22);
            if old.is_some() { assert!(old == new); }
        }
    }
    /// How fast: TINYDROID_ZIP=<an apk> cargo test --profile quick -p tinydroid-core inflate::tests::speed -- --nocapture
    #[test]
    fn speed() {
        let Ok(p) = std::env::var("TINYDROID_ZIP") else { return };
        let b: &'static [u8] = Box::leak(std::fs::read(p).unwrap().into_boxed_slice());
        let z = crate::zip::Zip::parse(b, "x").unwrap();
        for i in 1.. {
            let Some(e) = z.entry(&if i == 1 { "classes.dex".into() } else { format!("classes{i}.dex") }) else { break };
            let (src, mut best) = (z.raw(&e), [f64::MAX; 2]);
            for _ in 0..7 {
                let t = std::time::Instant::now();
                let mut inf = crate::natives::io::Inf::new(true);
                let (mut buf, mut at) = (vec![0u8; 256 << 10], 0);
                loop { let (c, _, done) = inf.run(&src[at..], &mut buf).unwrap(); at += c; if done { break; } }
                best[0] = best[0].min(t.elapsed().as_secs_f64());
                let t = std::time::Instant::now();
                assert_eq!(inflate(src, |_, _| true), Some(e.size as u64));
                best[1] = best[1].min(t.elapsed().as_secs_f64());
            }
            println!("{i}: {} bytes, {:.1} ms before, {:.1} ms now: {:.0} and {:.0} MB/s", e.size, best[0] * 1e3, best[1] * 1e3, e.size as f64 / best[0] / 1e6, e.size as f64 / best[1] / 1e6);
        }
    }
}
