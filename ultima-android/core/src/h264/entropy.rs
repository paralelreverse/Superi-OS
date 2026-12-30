// Parts follow HM, the reference software of H.265 (BSD-3-Clause), see NOTICE
//! Bits, Exp-Golomb codes, code words of variable length and the arithmetic decoder,
//! with the coefficient readers built on them.
use super::tables::*;

/// A NAL unit without its escape bytes.
#[derive(Default)]
pub struct Bits { d: Vec<u8>, p: usize, end: usize }
impl Bits {
    pub fn new(nal: &[u8]) -> Bits {
        let mut d = Vec::with_capacity(nal.len() + 16);
        let mut z = 0;
        for &b in nal { if z >= 2 && b == 3 { z = 0; continue; } z = if b == 0 { z + 1 } else { 0 }; d.push(b); }
        // the last one bit is not data
        let end = d.iter().rposition(|b| *b != 0).map_or(0, |i| i * 8 + 7 - d[i].trailing_zeros() as usize);
        d.extend([0; 16]);
        Bits { d, p: 0, end }
    }
    /// Bits that have no escape bytes
    pub fn plain(mut d: Vec<u8>) -> Bits { let end = d.len() * 8; d.extend([0; 16]); Bits { d, p: 0, end } }
    pub fn more(&self) -> bool { self.p < self.end }
    pub fn over(&self) -> bool { self.p > self.end + 8 }
    #[inline(always)] pub fn peek(&self) -> u32 { let i = (self.p >> 3).min(self.d.len() - 8); (u64::from_be_bytes(self.d[i..i + 8].try_into().unwrap()) << (self.p & 7) >> 32) as u32 }
    #[inline(always)] pub fn skip(&mut self, n: u32) { self.p += n as usize; }
    #[inline(always)] pub fn u(&mut self, n: u32) -> u32 { if n == 0 { return 0; } let v = self.peek() >> (32 - n); self.p += n as usize; v }
    #[inline(always)] pub fn ue(&mut self) -> u32 {
        let v = self.peek();
        let z = v.leading_zeros();
        if z < 16 { self.p += z as usize * 2 + 1; return (v >> (31 - 2 * z)) - 1; }
        if z >= 32 { self.p += 32; return u32::MAX >> 1; }
        self.p += z as usize + 1;
        (1u32 << z).wrapping_sub(1).wrapping_add(self.u(z)) & 0x7fff_ffff
    }
    #[inline(always)] pub fn se(&mut self) -> i32 { signed(self.ue()) }
    pub fn te(&mut self, max: usize) -> u32 { if max > 1 { self.ue() } else { 1 - self.u(1) } }
    /// Which word of a table comes next; None if none of them does
    #[inline(always)] pub fn code(&mut self, t: &Codes) -> Option<usize> {
        let v = self.peek();
        let z = v.leading_zeros().min(15);
        let (n, len) = t[(z << 3 | v << z >> 28 & 7) as usize];
        self.p += len as usize;
        if len != 0 { Some(n as usize) } else { None }
    }
    pub fn align(&mut self) { self.p = self.p + 7 & !7; }
    /// All bytes, and where the next whole one is
    pub fn rest(mut self) -> Option<(Vec<u8>, usize)> { self.align(); if self.p > self.end + 8 { return None; } Some((self.d, self.p / 8)) }
    /// Raw bytes from here on.
    pub fn bytes(&mut self, n: usize) -> Option<&[u8]> { self.align(); let i = self.p / 8; self.p += n * 8; self.d.get(i..i + n) }
}

/// Numbers with a sign: 0, 1, -1, 2, -2 and so on (table 9-3)
#[inline(always)] pub fn signed(k: u32) -> i32 { let half = (k >> 1) as i32; if k & 1 != 0 { half + 1 } else { -half } }

/// The arithmetic decoder with its contexts: state * 2 + most probable symbol.
pub struct Cabac { d: Vec<u8>, p: usize, range: u32, value: u32, need: i32, pub cx: [u8; 1024] }
impl Default for Cabac { fn default() -> Cabac { Cabac { d: vec![], p: 0, range: 0, value: 0, need: 0, cx: [0; 1024] } } }
static NEXT: [[u8; 128]; 2] = {
    // [the less probable symbol came][state * 2 + mps]
    let mut t = [[0; 128]; 2];
    let mut i = 0;
    while i < 128 {
        let (s, m) = (i as u8 >> 1, i as u8 & 1);
        t[0][i] = (if s < 62 { s + 1 } else { s }) << 1 | m;
        t[1][i] = NEXT_LPS[s as usize] << 1 | if s == 0 { 1 - m } else { m };
        i += 1;
    }
    t
};
impl Cabac {
    pub fn start(&mut self, b: &mut Bits, table: usize, qp: i32) {
        for (c, (m, n)) in self.cx.iter_mut().zip(&CTX[table]) { let p = ((*m as i32 * qp >> 4) + *n as i32).clamp(1, 126); *c = if p <= 63 { (63 - p as u8) << 1 } else { (p as u8 - 64) << 1 | 1 }; }
        self.p = b.p / 8;
        self.d = std::mem::take(&mut b.d);
        self.begin();
    }
    fn begin(&mut self) { self.range = 510; self.value = (self.byte() << 8) | self.byte(); self.need = -8; }
    #[inline(always)] fn byte(&mut self) -> u32 { let v = self.d.get(self.p).copied().unwrap_or(0); self.p += 1; v as u32 }
    pub fn over(&self) -> bool { self.p > self.d.len() + 8 }
    #[inline(always)] pub fn bit(&mut self, c: usize) -> u32 {
        let cx = &mut self.cx[c & 1023];
        let s = *cx;
        let lps = LPS[(s >> 1 & 63) as usize][(self.range >> 6 & 3) as usize] as u32;
        self.range -= lps;
        let sc = self.range << 7;
        if self.value < sc {
            *cx = NEXT[0][s as usize & 127];
            if sc < 256 << 7 { self.range = sc >> 6; self.value <<= 1; self.need += 1; if self.need == 0 { self.need = -8; self.value |= self.byte(); } }
            (s & 1) as u32
        } else {
            *cx = NEXT[1][s as usize & 127];
            let n = lps.leading_zeros() - 23;
            self.value = (self.value - sc) << n;
            self.range = lps << n;
            self.need += n as i32;
            if self.need >= 0 { self.value |= self.byte() << self.need; self.need -= 8; }
            (s & 1 ^ 1) as u32
        }
    }
    #[inline(always)] pub fn raw(&mut self) -> u32 {
        self.value <<= 1;
        self.need += 1;
        if self.need >= 0 { self.need = -8; self.value |= self.byte(); }
        let sc = self.range << 7;
        if self.value >= sc { self.value -= sc; 1 } else { 0 }
    }
    /// Bins until they are one of the bin strings of `t`: the value that it stands for. `near`: what the neighbours add to the context of the first one
    pub fn symbol(&mut self, t: &[Bin], mut near: usize) -> usize {
        let mut k = 0;
        loop {
            let b = &t[k];
            let v = if b.cx == END { self.last() as usize } else { self.bit(b.cx as usize + near) as usize };
            if b.to[v] < 0 { return !b.to[v] as usize; }
            k = b.to[v] as usize;
            near = 0;
        }
    }
    /// A number written as so many ones and a zero, which is left out behind `most` of them (9.3.2.1, 9.3.2.2). `cx`: one of the rows of contexts
    #[inline(always)] pub fn unary(&mut self, cx: &[u16; 7], near: usize, most: u32) -> u32 {
        if self.bit(cx[0] as usize + near) == 0 { return 0; }
        let mut n = 1;
        while n < most && self.bit(cx[n.min(6) as usize] as usize) != 0 { n += 1; }
        n
    }
    /// What is beyond the largest unary part (9.3.2.3): the ones say how many bits more than `k` there are, and what these start from.
    /// Coefficients and vectors have 16 bits, so more than 16 is an error, and what comes out does not matter.
    #[inline(always)] pub fn beyond(&mut self, k: u32) -> i32 {
        let mut n = k;
        while n < 16 && self.raw() != 0 { n += 1; }
        let from = (1 << n) - (1 << k);
        from + (0..n).fold(0, |v, _| v << 1 | self.raw() as i32)
    }
    pub fn last(&mut self) -> bool {
        self.range -= 2;
        let sc = self.range << 7;
        if self.value >= sc { return true; }
        if sc < 256 << 7 { self.range = sc >> 6; self.value <<= 1; self.need += 1; if self.need == 0 { self.need = -8; self.value |= self.byte(); } }
        false
    }
    /// Raw samples follow the end of the arithmetic code.
    pub fn bytes(&mut self, n: usize) -> Option<Vec<u8>> {
        // nine bits were read ahead and end the code; the bytes loaded beyond them are given back
        let i = (self.p * 8 - 7 + (self.need + 8) as usize + 7) / 8;
        let v = self.d.get(i..i + n)?.to_vec();
        self.p = i + n;
        self.begin();
        Some(v)
    }
}

/// Table numbers of a residual block: coded_block_flag, significance map, last, levels.
#[derive(Clone, Copy)]
pub struct Cat { pub cbf: usize, pub sig: usize, pub last: usize, pub abs: usize }
pub static CATS: [Cat; 6] = [
    Cat { cbf: 85, sig: 105, last: 166, abs: 227 }, Cat { cbf: 89, sig: 120, last: 181, abs: 237 }, Cat { cbf: 93, sig: 134, last: 195, abs: 247 },
    Cat { cbf: 97, sig: 149, last: 210, abs: 257 }, Cat { cbf: 101, sig: 152, last: 213, abs: 266 }, Cat { cbf: 1012, sig: 402, last: 417, abs: 426 },
];
/// Levels of one block after its coded_block_flag. `put(position, level)`; returns how many.
#[inline(always)]
pub fn cabac_block(c: &mut Cabac, cat: usize, n: usize, mut put: impl FnMut(usize, i32)) -> u8 {
    let t = CATS[cat];
    let mut at = [0u8; 64];
    let mut k = 0;
    let mut i = 0;
    while i < n - 1 {
        let (s, l) = if cat == 5 { (SIG8[i] as usize, LAST8[i] as usize) } else { (i, i) };
        if c.bit(t.sig + s) != 0 { at[k] = i as u8; k += 1; if c.bit(t.last + l) != 0 { i = usize::MAX; break; } }
        i += 1;
    }
    if i != usize::MAX { at[k] = n as u8 - 1; k += 1; }
    let (mut one, mut big) = (0usize, 0usize);
    for j in (0..k).rev() {
        let mut v = 1;
        if c.bit(t.abs + if big != 0 { 0 } else { (one + 1).min(4) }) != 0 {
            let x = t.abs + 5 + big.min(if cat == 3 { 3 } else { 4 });
            v = 2;
            while v < 15 && c.bit(x) != 0 { v += 1; }
            if v == 15 { v += c.beyond(0); }
            big += 1;
        } else { one += 1; }
        put(at[j] as usize, if c.raw() != 0 { -v } else { v });
    }
    k as u8
}

/// One block of coefficients. `class`: 0 to 2 by the neighbours, 3 for chroma DC, 4 if the neighbours have many.
/// Returns their number, or None if the code is broken.
#[inline(always)]
pub fn cavlc_block(b: &mut Bits, class: usize, n: usize, mut put: impl FnMut(usize, i32)) -> Option<u8> {
    let (total, ones) = match TOKENS.get(class) {
        Some(t) => { let v = b.code(t)?; (v & 31, v >> 5) }
        // four bits for one coefficient less than there are, and two for the ones; 3 is a block without any
        None => match b.u(6) as usize { 3 => (0, 0), v => (v / 4 + 1, v % 4) },
    };
    if total == 0 { return Some(0); }
    if total > n || ones > total { return None; }
    let mut lev = [0i32; 16];
    let mut sl = (total > 10 && ones < 3) as u32;
    for i in 0..total {
        if i < ones { lev[i] = 1 - 2 * b.u(1) as i32; continue; }
        let z = b.peek().leading_zeros();
        if z > 25 { return None; }
        b.skip(z + 1);
        let mut c = (z.min(15) << sl) as i32;
        let size = if z == 14 && sl == 0 { 4 } else if z >= 15 { z - 3 } else { sl };
        if size > 0 { c += b.u(size) as i32; }
        if z >= 15 && sl == 0 { c += 15; }
        if z >= 16 { c += (1 << (z - 3)) - 4096; }
        if i == ones && ones < 3 { c += 2; }
        let v = if c & 1 == 0 { (c + 2) >> 1 } else { (-c - 1) >> 1 };
        lev[i] = v;
        if sl == 0 { sl = 1; }
        if v.abs() > 3 << (sl - 1) && sl < 6 { sl += 1; }
    }
    let mut zeros = if total < n { b.code(&ZEROS[total - 1 + if n == 4 { 15 } else { 0 }])? } else { 0 };
    let mut p = zeros + total;
    if p > n { return None; }
    for i in 0..total {
        p -= 1;
        put(p, lev[i]);
        if zeros > 0 && i + 1 < total {
            let r = b.code(&RUNS[zeros.min(7) - 1])?;
            if r > zeros { return None; }
            zeros -= r;
            p -= r;
        }
    }
    Some(total as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Whatever 16 bits come, they begin with the word that the standard says, and only very many zeros are no word
    #[test]
    fn code_words() {
        let mut b = Bits::plain((0..=u16::MAX).flat_map(|v| v.to_be_bytes()).collect());
        let lines: Vec<usize> = (0..17).flat_map(|all| (0..=all.min(3)).map(move |ones| ones << 5 | all)).collect();
        let all = TOKEN_WORDS.iter().zip(&TOKENS).map(|t| (t, true)).chain(ZERO_WORDS.iter().zip(&ZEROS).chain(RUN_WORDS.iter().zip(&RUNS)).map(|t| (t, false)));
        for ((words, t), token) in all {
            let words: Vec<&str> = words.split(' ').collect();
            for v in 0..=u16::MAX {
                let bits = format!("{v:016b}");
                let want = words.iter().position(|w| bits.starts_with(w));
                b.p = v as usize * 16;
                assert_eq!(b.code(t), want.map(|n| if token { lines[n] } else { n }), "{bits}, {words:?}");
                assert_eq!(b.p - v as usize * 16, want.map_or(0, |n| words[n].len()));
                assert!(want.is_some() || v < 128, "{bits}, {words:?}");
            }
        }
    }
    /// The arithmetic encoder (9.3.4), with the whole number in memory: the last nine bits of what is known of it are at `at`
    struct Pen { bits: Vec<u8>, at: usize, range: u32, cx: [u8; 1024] }
    impl Pen {
        fn put(&mut self, low: u32, range: u32) {
            self.bits.resize(self.at + 9, 0);
            let (mut k, mut c) = (self.at + 9, low);
            while c != 0 { k -= 1; c += self.bits[k] as u32; self.bits[k] = c as u8 & 1; c >>= 1; }
            self.range = range;
            while self.range < 256 { self.range *= 2; self.at += 1; }
        }
        fn bit(&mut self, c: usize, v: bool) {
            if c == END as usize { return if v { self.put(self.range - 2, 2) } else { self.put(0, self.range - 2) }; }
            let s = self.cx[c] as usize;
            let lps = LPS[s >> 1][(self.range >> 6 & 3) as usize] as u32;
            let less = v != (s & 1 != 0);
            self.cx[c] = NEXT[less as usize][s];
            if less { self.put(self.range - lps, lps) } else { self.put(0, self.range - lps) }
        }
        fn raw(&mut self, v: bool) { self.at += 1; self.put(if v { self.range } else { 0 }, self.range); }
    }
    /// ctxIdx of the bin number `i` as the standard says it in words (9.3.3.1.2)
    fn context(offset: usize, b: &[u8], i: usize) -> usize {
        let on = |k: usize| b[k] == b'1';
        offset + match (offset, i) {
            (3 | 17 | 32, 1) => return 276,
            (3, 2) => 3, (3, 3) => 4, (3, 4) => if on(3) { 5 } else { 6 }, (3, 5) => if on(3) { 6 } else { 7 }, (3, 6) => 7,
            (17 | 32, 2) => 1, (17 | 32, 3) => 2, (17 | 32, 4) => if on(3) { 2 } else { 3 }, (17 | 32, 5 | 6) => 3,
            (14, 2) => if on(1) { 3 } else { 2 },
            (27, 1) => 3, (27, 2) => if on(1) { 4 } else { 5 }, (27, 3..) => 5,
            (36, 2) => if on(1) { 2 } else { 3 }, (36, 3..) => 3,
            (40 | 47, 1..) => (i + 2).min(6), (54, 1..) => (i + 3).min(5), (60, 1..) => (i + 1).min(3), (64, 1..) => 3,
            _ => i,
        }
    }
    /// All syntax elements that have bin strings, one after the other as in a slice
    #[test]
    fn bin_strings() {
        let mut c = Cabac::default();
        c.start(&mut Bits::plain(vec![0; 2]), 1, 30);
        let mut p = Pen { bits: vec![], at: 0, range: 510, cx: c.cx };
        let mut x = 1u32;
        let mut any = |n: usize| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as usize % n };
        let trees = [(I_WORDS, 3, &TYPE_I[..]), (P_WORDS, 14, &TYPE_P), (I_WORDS, 17, &INTRA_IN_P), (B_WORDS, 27, &TYPE_B), (I_WORDS, 32, &INTRA_IN_B), (SUB_P_WORDS, 21, &SUB_P), (SUB_B_WORDS, 36, &SUB_B)];
        let rows = [(40, &MVD[0], 9), (47, &MVD[1], 9), (54, &REF_IDX, 32), (60, &QP_DELTA, 53), (64, &CHROMA_MODE, 3)];
        let mut said = vec![];
        for k in 0..20000 {
            // which element, what the neighbours add, its value, and for vectors what is beyond the 9 ones, and the sign
            let (e, near) = (any(12), any(3));
            if let Some((words, offset, _)) = trees.get(e) {
                let words: Vec<&str> = words.split(' ').collect();
                let v = loop { let v = any(words.len()); if words[v] != "na" && (words[v] != "11" || *words != *I_WORDS.split(' ').collect::<Vec<_>>()) { break v; } };
                for (i, b) in words[v].bytes().enumerate() { p.bit(context(*offset, words[v].as_bytes(), i) + if i == 0 { near } else { 0 }, b == b'1'); }
                said.push((e, near, v as i32));
            } else {
                let (offset, _, most) = rows[e - 7];
                let n = if any(2) == 0 { any(4) } else { any(most + 1) }.min(most);
                for i in 0..(n + 1).min(most) { p.bit(context(offset, &[], i) + if i == 0 { near } else { 0 }, i < n); }
                let mut v = n as i32;
                if e < 9 && n == 9 {
                    let bits = any(16);
                    let more = any(1 << bits) as i32;
                    v += more;
                    // formula 9-6 with k = 3
                    let (mut s, mut k) = (more, 3);
                    while s >= 1 << k { p.raw(true); s -= 1 << k; k += 1; }
                    p.raw(false);
                    while k > 0 { k -= 1; p.raw(s >> k & 1 != 0); }
                }
                said.push((e, near, v));
            }
            if k % 16 == 0 { p.bit(276, false); }
        }
        // I_PCM ends the arithmetic code
        p.bit(3, true); p.bit(276, true);
        let bytes = p.bits.chunks(8).map(|b| b.iter().enumerate().fold(0, |v, (i, b)| v | b << (7 - i))).collect();
        c.start(&mut Bits::plain(bytes), 1, 30);
        for (k, (e, near, v)) in said.into_iter().enumerate() {
            let got = if let Some((_, _, t)) = trees.get(e) { c.symbol(t, near) as i32 } else { let (_, cx, most) = rows[e - 7]; let n = c.unary(cx, near, most as u32) as i32; if e < 9 && n == 9 { n + c.beyond(3) } else { n } };
            assert_eq!(got, v, "number {k}, element {e}");
            if k % 16 == 0 { assert!(!c.last()); }
        }
        assert_eq!(c.symbol(&TYPE_I, 0), 25);
    }
}
