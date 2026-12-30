//! Digests, HMAC, AES and a CSPRNG shim, written out from the standards.
#[derive(Clone)]
pub struct Hash { kind: u8, h: [u64; 8], buf: Vec<u8>, len: u64 }
pub const MD5: u8 = 1;
pub const SHA1: u8 = 2;
pub const SHA224: u8 = 3;
pub const SHA256: u8 = 4;
pub const SHA384: u8 = 5;
pub const SHA512: u8 = 6;
pub fn hash_len(k: u8) -> usize { [0, 16, 20, 28, 32, 48, 64][k as usize] }

fn primes(n: usize) -> Vec<u64> { let mut v: Vec<u64> = vec![]; let mut c = 2; while v.len() < n { if v.iter().all(|p| c % p != 0) { v.push(c); } c += 1; } v }
/// First 64 fractional bits of the k-th root of p, by integer bisection.
fn frac_root(p: u64, k: u32) -> u64 {
    // find floor(p^(1/k) * 2^64) with 256-bit arithmetic on u64 limbs
    fn mul(a: &[u64], b: &[u64]) -> Vec<u64> { let mut r = vec![0u64; a.len() + b.len()]; for i in 0..a.len() { let mut c = 0u128; for j in 0..b.len() { let t = a[i] as u128 * b[j] as u128 + r[i + j] as u128 + c; r[i + j] = t as u64; c = t >> 64; } r[i + b.len()] = c as u64; } r }
    let (mut lo, mut hi) = (0u128, (p as u128 + 1) << 64);
    while hi - lo > 1 {
        let m = lo + (hi - lo) / 2;
        let x = [m as u64, (m >> 64) as u64];
        let mut r = x.to_vec();
        for _ in 1..k { r = mul(&r, &x); }
        // compare with p << (64*k)
        let top: Vec<u64> = r[k as usize..].to_vec();
        let ge = top[1..].iter().any(|v| *v != 0) || top[0] >= p;
        if ge { hi = m } else { lo = m }
    }
    lo as u64
}
struct Tables { k512: [u64; 80], h512: [u64; 8], h384: [u64; 8], md5: [u32; 64] }
fn tables() -> &'static Tables {
    static T: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let p = primes(80);
        let mut t = Tables { k512: [0; 80], h512: [0; 8], h384: [0; 8], md5: [0; 64] };
        for i in 0..80 { t.k512[i] = frac_root(p[i], 3); }
        for i in 0..8 { t.h512[i] = frac_root(p[i], 2); t.h384[i] = frac_root(p[i + 8], 2); }
        for i in 0..64 { t.md5[i] = ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32; }
        t
    })
}
impl Hash {
    pub fn new(kind: u8) -> Hash {
        let t = tables();
        let mut h = [0u64; 8];
        match kind {
            MD5 | SHA1 => for (i, v) in [0x67452301u64, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0].iter().enumerate() { h[i] = *v },
            SHA224 => for i in 0..8 { h[i] = t.h384[i] & 0xffff_ffff },
            SHA256 => for i in 0..8 { h[i] = t.h512[i] >> 32 },
            SHA384 => h = t.h384,
            _ => h = t.h512,
        }
        Hash { kind, h, buf: Vec::new(), len: 0 }
    }
    pub fn block(&self) -> usize { if self.kind >= SHA384 { 128 } else { 64 } }
    pub fn update(&mut self, mut d: &[u8]) {
        self.len += d.len() as u64;
        let b = self.block();
        if !self.buf.is_empty() {
            let k = (b - self.buf.len()).min(d.len());
            self.buf.extend_from_slice(&d[..k]);
            d = &d[k..];
            if self.buf.len() < b { return; }
            let x = std::mem::take(&mut self.buf);
            self.go(&x);
        }
        while d.len() >= b { self.go(&d[..b]); d = &d[b..]; }
        self.buf.extend_from_slice(d);
    }
    pub fn finish(mut self) -> Vec<u8> {
        let bits = self.len * 8;
        let b = self.block();
        let l = if b == 128 { 16 } else { 8 };
        let mut p = vec![0x80u8];
        while (self.buf.len() + p.len() + l) % b != 0 { p.push(0); }
        if l == 16 { p.extend([0; 8]); }
        p.extend(if self.kind == MD5 { bits.to_le_bytes() } else { bits.to_be_bytes() });
        self.update(&p);
        let mut o = Vec::new();
        for v in self.h { match self.kind { MD5 => o.extend((v as u32).to_le_bytes()), SHA384 | SHA512 => o.extend(v.to_be_bytes()), _ => o.extend((v as u32).to_be_bytes()) } }
        o.truncate(hash_len(self.kind));
        o
    }
    fn go(&mut self, b: &[u8]) {
        match self.kind {
            MD5 => {
                let t = &tables().md5;
                let m: Vec<u32> = b.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
                let h: Vec<u32> = self.h.iter().map(|x| *x as u32).collect();
                let (mut a, mut x, mut c, mut d) = (h[0], h[1], h[2], h[3]);
                const S: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
                // four rounds (RFC 1321, 3.4), each with words from its own place on in its own steps
                for (k, (from, by)) in [(0, 1), (1, 5), (5, 3), (0, 7)].into_iter().enumerate() {
                    for i in 0..16 {
                        let mix = match k { 0 => x & c | !x & d, 1 => x & d | c & !d, 2 => x ^ c ^ d, _ => c ^ (x | !d) };
                        let sum = a.wrapping_add(mix).wrapping_add(m[(from + by * i) % 16]).wrapping_add(t[k * 16 + i]);
                        (a, x, c, d) = (d, x.wrapping_add(sum.rotate_left(S[k][i % 4])), x, c);
                    }
                }
                for (i, v) in [a, x, c, d].iter().enumerate() { self.h[i] = h[i].wrapping_add(*v) as u64; }
            }
            SHA1 => {
                let mut w = [0u32; 80];
                for i in 0..16 { w[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()); }
                for i in 16..80 { w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1); }
                let mut h: [u32; 5] = std::array::from_fn(|i| self.h[i] as u32);
                for i in 0..80 {
                    let (f, k) = match i / 20 { 0 => (h[1] & h[2] | !h[1] & h[3], 0x5a827999), 1 => (h[1] ^ h[2] ^ h[3], 0x6ed9eba1), 2 => (h[1] & h[2] | h[1] & h[3] | h[2] & h[3], 0x8f1bbcdc), _ => (h[1] ^ h[2] ^ h[3], 0xca62c1d6u32) };
                    let t = h[0].rotate_left(5).wrapping_add(f).wrapping_add(h[4]).wrapping_add(w[i]).wrapping_add(k);
                    h = [t, h[0], h[1].rotate_left(30), h[2], h[3]];
                }
                for i in 0..5 { self.h[i] = (self.h[i] as u32).wrapping_add(h[i]) as u64; }
            }
            SHA224 | SHA256 => {
                let t = &tables().k512;
                let mut w = [0u32; 64];
                for i in 0..16 { w[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()); }
                for i in 16..64 { let (x, y) = (w[i - 15], w[i - 2]); w[i] = (y.rotate_right(17) ^ y.rotate_right(19) ^ y >> 10).wrapping_add(w[i - 7]).wrapping_add(x.rotate_right(7) ^ x.rotate_right(18) ^ x >> 3).wrapping_add(w[i - 16]); }
                let mut h: [u32; 8] = std::array::from_fn(|i| self.h[i] as u32);
                for i in 0..64 {
                    let s1 = h[4].rotate_right(6) ^ h[4].rotate_right(11) ^ h[4].rotate_right(25);
                    let t1 = h[7].wrapping_add(s1).wrapping_add(h[4] & h[5] ^ !h[4] & h[6]).wrapping_add((t[i] >> 32) as u32).wrapping_add(w[i]);
                    let s0 = h[0].rotate_right(2) ^ h[0].rotate_right(13) ^ h[0].rotate_right(22);
                    let t2 = s0.wrapping_add(h[0] & h[1] ^ h[0] & h[2] ^ h[1] & h[2]);
                    h = [t1.wrapping_add(t2), h[0], h[1], h[2], h[3].wrapping_add(t1), h[4], h[5], h[6]];
                }
                for i in 0..8 { self.h[i] = (self.h[i] as u32).wrapping_add(h[i]) as u64; }
            }
            _ => {
                let t = &tables().k512;
                let mut w = [0u64; 80];
                for i in 0..16 { w[i] = u64::from_be_bytes(b[i * 8..i * 8 + 8].try_into().unwrap()); }
                for i in 16..80 { let (x, y) = (w[i - 15], w[i - 2]); w[i] = (y.rotate_right(19) ^ y.rotate_right(61) ^ y >> 6).wrapping_add(w[i - 7]).wrapping_add(x.rotate_right(1) ^ x.rotate_right(8) ^ x >> 7).wrapping_add(w[i - 16]); }
                let mut h = self.h;
                for i in 0..80 {
                    let s1 = h[4].rotate_right(14) ^ h[4].rotate_right(18) ^ h[4].rotate_right(41);
                    let t1 = h[7].wrapping_add(s1).wrapping_add(h[4] & h[5] ^ !h[4] & h[6]).wrapping_add(t[i]).wrapping_add(w[i]);
                    let s0 = h[0].rotate_right(28) ^ h[0].rotate_right(34) ^ h[0].rotate_right(39);
                    let t2 = s0.wrapping_add(h[0] & h[1] ^ h[0] & h[2] ^ h[1] & h[2]);
                    h = [t1.wrapping_add(t2), h[0], h[1], h[2], h[3].wrapping_add(t1), h[4], h[5], h[6]];
                }
                for i in 0..8 { self.h[i] = self.h[i].wrapping_add(h[i]); }
            }
        }
    }
}
#[derive(Clone)]
pub struct Hmac { i: Hash, o: Hash }
impl Hmac {
    pub fn new(k: u8, key: &[u8]) -> Hmac {
        let (mut i, mut o) = (Hash::new(k), Hash::new(k));
        let b = i.block();
        let mut k2 = if key.len() > b { let mut h = Hash::new(k); h.update(key); h.finish() } else { key.to_vec() };
        k2.resize(b, 0);
        i.update(&k2.iter().map(|x| x ^ 0x36).collect::<Vec<_>>());
        o.update(&k2.iter().map(|x| x ^ 0x5c).collect::<Vec<_>>());
        Hmac { i, o }
    }
    pub fn update(&mut self, d: &[u8]) { self.i.update(d) }
    pub fn finish(mut self) -> Vec<u8> { let x = self.i.finish(); self.o.update(&x); self.o.finish() }
}

// ---- AES ----
fn gmul(mut a: u8, mut b: u8) -> u8 { let mut r = 0; while b != 0 { if b & 1 != 0 { r ^= a; } a = a << 1 ^ if a & 0x80 != 0 { 0x1b } else { 0 }; b >>= 1; } r }
pub fn sub(b: u8) -> u8 { sbox().0[b as usize] }
pub fn inv_sub(b: u8) -> u8 { sbox().1[b as usize] }
fn sbox() -> &'static ([u8; 256], [u8; 256]) {
    static T: std::sync::OnceLock<([u8; 256], [u8; 256])> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let (mut s, mut i) = ([0u8; 256], [0u8; 256]);
        for x in 0..256usize {
            let inv = if x == 0 { 0 } else { (1..=255u8).find(|y| gmul(x as u8, *y) == 1).unwrap() };
            let v = inv ^ inv.rotate_left(1) ^ inv.rotate_left(2) ^ inv.rotate_left(3) ^ inv.rotate_left(4) ^ 0x63;
            s[x] = v;
            i[v as usize] = x as u8;
        }
        (s, i)
    })
}
#[derive(Clone)]
pub struct Aes { rk: Vec<[u8; 16]> }
impl Aes {
    pub fn new(key: &[u8]) -> Aes {
        let s = &sbox().0;
        let nk = key.len() / 4;
        let nr = nk + 6;
        let mut w: Vec<[u8; 4]> = key.chunks(4).map(|c| c.try_into().unwrap()).collect();
        let mut rc = 1u8;
        for i in nk..4 * (nr + 1) {
            let mut t = w[i - 1];
            if i % nk == 0 { t = [s[t[1] as usize] ^ rc, s[t[2] as usize], s[t[3] as usize], s[t[0] as usize]]; rc = gmul(rc, 2); }
            else if nk > 6 && i % nk == 4 { t = t.map(|x| s[x as usize]); }
            let p = w[i - nk];
            w.push([p[0] ^ t[0], p[1] ^ t[1], p[2] ^ t[2], p[3] ^ t[3]]);
        }
        Aes { rk: w.chunks(4).map(|c| { let mut r = [0; 16]; for i in 0..16 { r[i] = c[i / 4][i % 4]; } r }).collect() }
    }
    pub fn enc(&self, b: &mut [u8; 16]) {
        let s = &sbox().0;
        let n = self.rk.len() - 1;
        for i in 0..16 { b[i] ^= self.rk[0][i]; }
        for r in 1..=n {
            let t: [u8; 16] = std::array::from_fn(|i| s[b[(i + (i % 4) * 4) % 16] as usize]);
            if r < n { for c in 0..4 { let x = &t[c * 4..c * 4 + 4]; let a = x[0] ^ x[1] ^ x[2] ^ x[3]; for i in 0..4 { let y = x[i] ^ x[(i + 1) % 4]; b[c * 4 + i] = x[i] ^ a ^ (y << 1 ^ if y & 0x80 != 0 { 0x1b } else { 0 }); } } } else { *b = t; }
            for i in 0..16 { b[i] ^= self.rk[r][i]; }
        }
    }
    pub fn dec(&self, b: &mut [u8; 16]) {
        let s = &sbox().1;
        let n = self.rk.len() - 1;
        for i in 0..16 { b[i] ^= self.rk[n][i]; }
        for r in (0..n).rev() {
            let t: [u8; 16] = std::array::from_fn(|i| s[b[(i + 16 - (i % 4) * 4) % 16] as usize]);
            *b = t;
            for i in 0..16 { b[i] ^= self.rk[r][i]; }
            if r > 0 { let t = *b; for c in 0..4 { for i in 0..4 { let g = |k: usize, m| gmul(t[c * 4 + (i + k) % 4], m); b[c * 4 + i] = g(0, 14) ^ g(1, 11) ^ g(2, 13) ^ g(3, 9); } } }
        }
    }
    pub fn ctr(&self, iv: &mut [u8; 16], d: &mut [u8], inc32: bool) {
        for c in d.chunks_mut(16) {
            let mut k = *iv;
            self.enc(&mut k);
            for (x, y) in c.iter_mut().zip(k) { *x ^= y; }
            for i in (if inc32 { 12 } else { 0 }..16).rev() { iv[i] = iv[i].wrapping_add(1); if iv[i] != 0 { break; } }
        }
    }
    /// AES-GCM; returns the tag. `d` is processed in place.
    pub fn gcm(&self, nonce: &[u8], ad: &[u8], d: &mut [u8], seal: bool) -> [u8; 16] {
        let mut h = [0u8; 16];
        self.enc(&mut h);
        let h = u128::from_be_bytes(h);
        let mul = |mut x: u128| { let mut z = 0u128; let mut v = h; while x != 0 { if x >> 127 != 0 { z ^= v; } x <<= 1; v = v >> 1 ^ if v & 1 != 0 { 0xe1u128 << 120 } else { 0 }; } z };
        let gh = |parts: &[&[u8]]| { let mut y = 0u128; for p in parts { for c in p.chunks(16) { let mut b = [0u8; 16]; b[..c.len()].copy_from_slice(c); y = mul(y ^ u128::from_be_bytes(b)); } } y };
        let mut j0 = [0u8; 16];
        if nonce.len() == 12 { j0[..12].copy_from_slice(nonce); j0[15] = 1; } else { let l = ((nonce.len() as u128) * 8).to_be_bytes(); j0 = gh(&[nonce, &l]).to_be_bytes(); }
        let mut c = j0;
        for i in (12..16).rev() { c[i] = c[i].wrapping_add(1); if c[i] != 0 { break; } }
        let l = (((ad.len() as u128) * 8) << 64 | (d.len() as u128) * 8).to_be_bytes();
        let tag;
        if seal { self.ctr(&mut c, d, true); tag = gh(&[ad, d, &l]); } else { tag = gh(&[ad, d, &l]); self.ctr(&mut c, d, true); }
        let mut e = j0;
        self.enc(&mut e);
        (tag ^ u128::from_be_bytes(e)).to_be_bytes()
    }
}
#[cfg(test)]
mod t {
    use super::*;
    fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
    fn h(k: u8, s: &str) -> String { let mut x = Hash::new(k); x.update(s.as_bytes()); hex(&x.finish()) }
    #[test]
    fn vectors() {
        assert_eq!(h(MD5, "abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(h(SHA1, "abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(h(SHA256, "abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(h(SHA224, "abc"), "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7");
        assert_eq!(&h(SHA512, "abc")[..32], "ddaf35a193617abacc417349ae204131");
        assert_eq!(&h(SHA384, "abc")[..32], "cb00753f45a35e8bb5a03d699ac65007");
        let mut m = Hmac::new(SHA256, b"Jefe"); m.update(b"what do ya want for nothing?");
        assert_eq!(hex(&m.finish()), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        let key: Vec<u8> = (0..16).collect();
        let mut b: [u8; 16] = std::array::from_fn(|i| (i * 17) as u8);
        let a = Aes::new(&key); a.enc(&mut b);
        assert_eq!(hex(&b), "69c4e0d86a7b0430d8cdb78070b4c55a");
        a.dec(&mut b);
        assert_eq!(hex(&b), "00112233445566778899aabbccddeeff");
        let t = Aes::new(&[0; 16]).gcm(&[0; 12], &[], &mut [], true);
        assert_eq!(hex(&t), "58e2fccefa7e3061367f1d57a4e7455a");
        let mut d = [0u8; 16];
        let t = Aes::new(&[0; 16]).gcm(&[0; 12], &[], &mut d, true);
        assert_eq!((hex(&d), hex(&t)), ("0388dace60b6a392f328c2b971b2fe78".into(), "ab6e47d42cec13bdf53a67b21257bddf".into()));
    }
}
