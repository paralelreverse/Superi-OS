//! Conscrypt's NativeCrypto. Digests, HMAC, AES and random numbers are written here;
//! certificates, keys, signatures and TLS itself run in Android's own libjavacrypto,
//! libssl and libcrypto (BoringSSL) as guest code, loaded when first needed.
use super::lang::err;
use crate::class::MethodId;
use crate::crypto::*;
use crate::vm::*;

#[derive(Clone)]
enum Mode { Ecb, Cbc, Ctr }
/// From so many bytes on a helper computes (hands.rs), each about half a millisecond: a digest, a cipher
const SUM: usize = 192 << 10;
const CODE: usize = 16 << 10;
#[derive(Clone)]
struct Cipher { aes: Option<Aes>, iv: [u8; 16], mode: Mode, enc: bool, pad: bool, buf: Vec<u8>, last: Option<[u8; 16]>, cid: u64 }
pub const CLASS: &str = "Lcom/android/org/conscrypt/NativeCrypto;";
/// Contexts made here are marked, the library's own are plain addresses.
const OURS: u64 = 1 << 62;
fn made<T>(x: T) -> u64 { crate::handle(x) | OURS }
fn ours(p: u64) -> bool { p >> 62 == 1 }
fn drop_ctx(p: u64, cipher: bool) { let p = (p & !OURS) as usize; unsafe { if cipher { drop(Box::from_raw(p as *mut Cipher)) } else { drop(Box::from_raw(p as *mut Option<Hash>)) } } }
pub fn library(vm: &mut Vm, m: MethodId, a: A) -> NRes {
    crate::a64::jni::conscrypt(vm, m, a, |vm, h, free| { if ours(h) && free { let c = vm.mname(vm.cm) == b"EVP_CipherInit_ex"; drop_ctx(h, c); } ours(h) })
}
/// Leave the call to the library if it is about an object of the library's.
macro_rules! theirs { ($vm:ident, $a:ident, $h:expr) => { if !ours($h as u64) { let m = $vm.cm; return library($vm, m, $a); } } }
macro_rules! theirs_ref { ($vm:ident, $a:ident, $i:expr) => { let h = $vm.get_field($a.r($i), "address"); theirs!($vm, $a, h) } }
macro_rules! big { ($vm:ident, $a:ident, $p:expr) => { if !(0..4096).contains(&$p) { let m = $vm.cm; return library($vm, m, $a); } } }
fn md(p: i64) -> u8 { p as u8 }
fn nref(vm: &Vm, r: u32) -> usize { (vm.get_field(r, "address") & !OURS) as usize }
fn hctx(vm: &Vm, r: u32) -> &'static mut Option<Hash> { unsafe { &mut *(nref(vm, r) as *mut Option<Hash>) } }
fn cctx(vm: &Vm, r: u32) -> &'static mut Cipher { unsafe { &mut *(nref(vm, r) as *mut Cipher) } }
fn sub(vm: &Vm, r: u32, o: i32, n: i32) -> Result<Vec<u8>, Trap> { Ok(vm.cut(r, o as u32, n as u32)?.to_vec()) }

impl Cipher {
    fn block(&mut self, b: &mut [u8; 16]) {
        let a = self.aes.as_ref().unwrap();
        match (&self.mode, self.enc) {
            (Mode::Ecb, true) => a.enc(b),
            (Mode::Ecb, false) => a.dec(b),
            (Mode::Cbc, true) => { for i in 0..16 { b[i] ^= self.iv[i]; } a.enc(b); self.iv = *b; }
            (Mode::Cbc, false) => { let c = *b; a.dec(b); for i in 0..16 { b[i] ^= self.iv[i]; } self.iv = c; }
            _ => {}
        }
    }
    fn update(&mut self, d: &[u8]) -> Vec<u8> {
        if let Mode::Ctr = self.mode {
            // keep the key stream aligned across calls
            let used = self.buf.len();
            let mut v = vec![0u8; used];
            v.extend_from_slice(d);
            let a = self.aes.as_ref().unwrap();
            let full = v.len() / 16 * 16;
            let start = self.iv;
            let mut iv = start;
            a.ctr(&mut iv, &mut v, false);
            let mut nx = start;
            let mut skip = vec![0u8; full];
            a.ctr(&mut nx, &mut skip, false);
            self.iv = nx;
            let rest = v.len() - full;
            let o = v[used..].to_vec();
            self.buf = vec![0; rest];
            return o;
        }
        self.buf.extend_from_slice(d);
        let mut o = Vec::new();
        while self.buf.len() >= 16 {
            if let Some(l) = self.last.take() { o.extend(l); }
            let mut b: [u8; 16] = self.buf[..16].try_into().unwrap();
            self.buf.drain(..16);
            self.block(&mut b);
            // hold the last plaintext block back until we know about padding
            if !self.enc && self.pad { self.last = Some(b); } else { o.extend(b); }
        }
        o
    }
    fn finish(&mut self) -> Result<Vec<u8>, &'static str> {
        if let Mode::Ctr = self.mode { self.buf.clear(); return Ok(vec![]); }
        if self.enc {
            if !self.pad { return if self.buf.is_empty() { Ok(vec![]) } else { Err("DATA_NOT_MULTIPLE_OF_BLOCK_LENGTH") }; }
            let p = 16 - self.buf.len();
            self.buf.resize(16, p as u8);
            let mut b: [u8; 16] = self.buf[..].try_into().unwrap();
            self.buf.clear();
            self.block(&mut b);
            return Ok(b.to_vec());
        }
        if !self.buf.is_empty() { return Err("WRONG_FINAL_BLOCK_LENGTH"); }
        match self.last.take() {
            None => if self.pad { Err("WRONG_FINAL_BLOCK_LENGTH") } else { Ok(vec![]) },
            Some(b) => { let p = b[15] as usize; if p == 0 || p > 16 || b[16 - p..].iter().any(|x| *x as usize != p) { Err("BAD_DECRYPT") } else { Ok(b[..16 - p].to_vec()) } }
        }
    }
}

/// The next piece (an array, where, how much) for a digest or an HMAC. What is known so far stays where it is until the new state is there.
fn sum<H: Clone + Send + 'static>(vm: &mut Vm, a: A, of: fn(&Vm, A) -> &'static mut Option<H>, add: fn(&mut H, &[u8])) -> NRes {
    let r = match crate::hands::back::<H>(vm)? { Some(r) => r, None => {
        let d = vm.cut(a.r(1), a.u(2), a.u(3))?;
        // one Mac for several threads: on a phone that gives wrong values, but it goes on
        let Some(h) = of(vm, a) else { return Ok(0) };
        if d.len() < SUM { add(h, d); return Ok(0); }
        let (d, mut h) = (d.to_vec(), h.clone());
        crate::hands::ship(vm, true, move || { add(&mut h, &d); h })?
    } };
    let Some(h) = r else { return err("Ljava/lang/IllegalStateException;", "digest") };
    if let Some(x) = of(vm, a) { *x = h; }
    Ok(0)
}
pub fn register(n: &mut Nats) {
    // the providers of the keystore belong in the list before anybody asks for one
    n.class("Lsun/security/jca/ProviderList;");
    n.hook("fromSecurityProperties", |vm, _| {
        let c = match vm.load_class(b"Ltinydroid/Keys;", 0) { Ok(c) => c, Err(_) => return Ok(0) };
        let f = vm.static_by_name(c, "ordered");
        if vm.cls(c).status == crate::class::Status::Initialized && vm.static_get(f) != 0 { return Ok(0); }
        let m = vm.method(c, "providers", "()Ljava/lang/Object;");
        Err(Trap::call(m, &[]))
    });
    n.class(CLASS);
    n.n("clinit", |_, _| Ok(0));
    n.n("EVP_has_aes_hardware", |_, _| Ok(1));
    n.n("RAND_bytes", |vm, a| { let b = vm.heap.bytes(a.r(0)); vm.host.random(b); Ok(0) });
    // what BoringSSL answers for "ALL:!DHE", so that asking does not load it
    n.n("get_cipher_names", |vm, _| {
        let mut v = vec![];
        for k in ["ECDHE_ECDSA", "ECDHE_RSA", "RSA"] {
            let o = if k == "RSA" { String::new() } else { k.replace('_', "-") + "-" };
            for (a, b) in [("CHACHA20_POLY1305_SHA256", "CHACHA20-POLY1305"), ("AES_128_GCM_SHA256", "AES128-GCM-SHA256"), ("AES_256_GCM_SHA384", "AES256-GCM-SHA384"), ("AES_128_CBC_SHA", "AES128-SHA"), ("AES_256_CBC_SHA", "AES256-SHA"), ("3DES_EDE_CBC_SHA", "DES-CBC3-SHA")] {
                // forward secrecy came with ChaCha20 and without triple DES
                if a.starts_with(if k == "RSA" { "CHACHA" } else { "3DES" }) { continue; }
                v.push(format!("TLS_{k}_WITH_{a}"));
                v.push(format!("{o}{b}"));
            }
        }
        for (a, b) in [("ECDHE_PSK_WITH_CHACHA20_POLY1305_SHA256", "ECDHE-PSK-CHACHA20-POLY1305"), ("ECDHE_PSK_WITH_AES_128_CBC_SHA", "ECDHE-PSK-AES128-CBC-SHA"), ("ECDHE_PSK_WITH_AES_256_CBC_SHA", "ECDHE-PSK-AES256-CBC-SHA"), ("PSK_WITH_AES_128_CBC_SHA", "PSK-AES128-CBC-SHA"), ("PSK_WITH_AES_256_CBC_SHA", "PSK-AES256-CBC-SHA")] { v.push(format!("TLS_{a}")); v.push(b.into()); }
        Ok(vm.arr_strs(&v) as u64)
    });
    // digests: the "pointer" is just the algorithm number
    n.n("EVP_get_digestbyname", |vm, a| Ok(match vm.str_get(a.r(0)).to_ascii_lowercase().as_str() { "md5" => MD5, "sha1" => SHA1, "sha224" => SHA224, "sha256" => SHA256, "sha384" => SHA384, "sha512" => SHA512, _ => { let m = vm.cm; return library(vm, m, a) } } as u64));
    n.n("EVP_MD_size", |vm, a| { big!(vm, a, a.j(0)); Ok(hash_len(md(a.j(0))) as u64) });
    n.n("EVP_MD_CTX_create", |_, _| Ok(made::<Option<Hash>>(None)));
    n.n("EVP_MD_CTX_destroy", |vm, a| { theirs!(vm, a, a.j(0)); drop_ctx(a.j(0) as u64, false); Ok(0) });
    n.n("EVP_MD_CTX_cleanup", |vm, a| { theirs_ref!(vm, a, 0); *hctx(vm, a.r(0)) = None; Ok(0) });
    n.n("EVP_MD_CTX_copy_ex", |vm, a| { theirs_ref!(vm, a, 0); *hctx(vm, a.r(0)) = hctx(vm, a.r(1)).clone(); Ok(1) });
    n.n("EVP_DigestInit_ex", |vm, a| { theirs_ref!(vm, a, 0); big!(vm, a, a.j(1)); *hctx(vm, a.r(0)) = Some(Hash::new(md(a.j(1)))); Ok(1) });
    n.n("EVP_DigestUpdate", |vm, a| { theirs_ref!(vm, a, 0); sum(vm, a, |vm, a| hctx(vm, a.r(0)), |h, d| h.update(d)) });
    n.n("EVP_DigestUpdateDirect", |vm, a| { theirs_ref!(vm, a, 0); let d = unsafe { std::slice::from_raw_parts(a.j(1) as usize as *const u8, a.u(3) as usize) }; if let Some(h) = hctx(vm, a.r(0)) { h.update(d); } Ok(0) });
    n.n("EVP_DigestFinal_ex", |vm, a| { theirs_ref!(vm, a, 0); let Some(h) = hctx(vm, a.r(0)).take() else { return Ok(0) }; let h = h.finish(); vm.cut(a.r(1), a.u(2), h.len() as u32)?.copy_from_slice(&h); Ok(h.len() as u64) });
    fn hm(vm: &Vm, r: u32) -> &'static mut Option<Hmac> { unsafe { &mut *(nref(vm, r) as *mut Option<Hmac>) } }
    n.n("HMAC_CTX_new", |_, _| Ok(crate::handle::<Option<Hmac>>(None)));
    n.n("HMAC_CTX_free", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Option<Hmac>)) } Ok(0) });
    n.n("HMAC_Init_ex", |vm, a| { let k = vm.heap.bytes(a.r(1)).to_vec(); *hm(vm, a.r(0)) = Some(Hmac::new(md(a.j(2)), &k)); Ok(0) });
    n.n("HMAC_Update", |vm, a| { sum(vm, a, |vm, a| hm(vm, a.r(0)), |h, d| h.update(d)) });
    n.n("HMAC_UpdateDirect", |vm, a| { let d = unsafe { std::slice::from_raw_parts(a.j(1) as usize as *const u8, a.u(3) as usize) }; if let Some(h) = hm(vm, a.r(0)) { h.update(d); } Ok(0) });
    n.n("HMAC_Final", |vm, a| { let h = hm(vm, a.r(0)).take().map_or(vec![0; 32], |h| h.finish().to_vec()); Ok(vm.arr_bytes(&h) as u64) });
    // ciphers: id = key bits << 8 | mode
    n.n("EVP_get_cipherbyname", |vm, a| {
        let s = vm.str_get(a.r(0)).to_ascii_lowercase();
        let p: Vec<&str> = s.split('-').collect();
        let m = if p.len() != 3 || p[0] != "aes" { 0 } else { match p[2] { "ecb" => 1, "cbc" => 2, "ctr" => 3, _ => 0 } };
        if m == 0 { let m = vm.cm; return library(vm, m, a); }
        Ok(p[1].parse::<u64>().unwrap_or(0) << 8 | m)
    });
    n.n("EVP_CIPHER_iv_length", |vm, a| { if a.j(0) > 1 << 17 { let m = vm.cm; return library(vm, m, a); } Ok(if a.j(0) & 255 == 1 { 0 } else { 16 }) });
    n.n("EVP_CIPHER_CTX_new", |_, _| Ok(made(Cipher { aes: None, iv: [0; 16], mode: Mode::Ecb, enc: true, pad: true, buf: vec![], last: None, cid: 0 })));
    n.n("EVP_CIPHER_CTX_free", |vm, a| { theirs!(vm, a, a.j(0)); drop_ctx(a.j(0) as u64, true); Ok(0) });
    n.n("EVP_CIPHER_CTX_set_padding", |vm, a| { theirs_ref!(vm, a, 0); cctx(vm, a.r(0)).pad = a.z(1); Ok(0) });
    n.n("EVP_CIPHER_CTX_set_key_length", |vm, a| { theirs_ref!(vm, a, 0); Ok(0) });
    n.n("EVP_CIPHER_CTX_block_size", |vm, a| { theirs_ref!(vm, a, 0); Ok(if cctx(vm, a.r(0)).cid & 255 == 3 { 1 } else { 16 }) });
    n.n("get_EVP_CIPHER_CTX_buf_len", |vm, a| { theirs_ref!(vm, a, 0); Ok(cctx(vm, a.r(0)).buf.len() as u64) });
    n.n("get_EVP_CIPHER_CTX_final_used", |vm, a| { theirs_ref!(vm, a, 0); Ok(cctx(vm, a.r(0)).last.is_some() as u64) });
    n.n("EVP_CipherInit_ex", |vm, a| {
        if a.j(1) > 1 << 17 { let m = vm.cm; return library(vm, m, a); }
        theirs_ref!(vm, a, 0);
        let c = cctx(vm, a.r(0));
        if a.j(1) != 0 { c.cid = a.j(1) as u64; c.mode = match c.cid & 255 { 1 => Mode::Ecb, 2 => Mode::Cbc, _ => Mode::Ctr }; }
        if a.r(3) != 0 { c.aes = Some(Aes::new(vm.heap.bytes(a.r(3)))); }
        if a.r(4) != 0 { c.iv.copy_from_slice(&vm.heap.bytes(a.r(4))[..16]); }
        c.enc = a.z(5);
        c.buf.clear();
        c.last = None;
        Ok(0)
    });
    n.n("EVP_CipherUpdate", |vm, a| { theirs_ref!(vm, a, 0); let r = match crate::hands::back::<(Cipher, Vec<u8>)>(vm)? { Some(r) => r, None => {
            let d = sub(vm, a.r(3), a.i(4), a.i(5))?;
            if d.len() < CODE { let o = cctx(vm, a.r(0)).update(&d); vm.cut(a.r(1), a.u(2), o.len() as u32)?.copy_from_slice(&o); return Ok(o.len() as u64); }
            let mut c = cctx(vm, a.r(0)).clone();
            crate::hands::ship(vm, true, move || { let o = c.update(&d); (c, o) })?
        } };
        let Some((c, o)) = r else { return err("Ljava/lang/IllegalStateException;", "cipher") };
        *cctx(vm, a.r(0)) = c;
        vm.cut(a.r(1), a.u(2), o.len() as u32)?.copy_from_slice(&o); Ok(o.len() as u64) });
    n.n("EVP_CipherFinal_ex", |vm, a| {
        theirs_ref!(vm, a, 0);
        match cctx(vm, a.r(0)).finish() {
            Ok(o) => { vm.cut(a.r(1), a.u(2), o.len() as u32)?.copy_from_slice(&o); Ok(o.len() as u64) }
            Err("BAD_DECRYPT") => err("Ljavax/crypto/BadPaddingException;", "error:1e000065:Cipher functions:OPENSSL_internal:BAD_DECRYPT"),
            Err(e) => err("Ljavax/crypto/IllegalBlockSizeException;", format!("error:1e00007b:Cipher functions:OPENSSL_internal:{e}")),
        }
    });
    n.n("EVP_aead_aes_128_gcm", |_, _| Ok(1));
    n.n("EVP_aead_aes_256_gcm", |_, _| Ok(2));
    n.n("EVP_AEAD_max_overhead", |vm, a| { big!(vm, a, a.j(0)); Ok(16) });
    n.n("EVP_AEAD_nonce_length", |vm, a| { big!(vm, a, a.j(0)); Ok(12) });
    fn aead(vm: &mut Vm, a: A, seal: bool) -> NRes {
        // (aead J, key, tagLen, out, outOff, nonce, in, inOff, inLen, ad)
        big!(vm, a, a.j(0));
        let r = match crate::hands::back::<Option<Vec<u8>>>(vm)? { Some(r) => r, None => {
            let key = vm.heap.bytes(a.r(2)).to_vec();
            let tl = a.u(3) as usize;
            if tl > 16 { return err("Ljava/lang/RuntimeException;", "error:1e000074:Cipher functions:OPENSSL_internal:TAG_TOO_LARGE"); }
            let nonce = vm.heap.bytes(a.r(6)).to_vec();
            let mut d = sub(vm, a.r(7), a.i(8), a.i(9))?;
            let ad = if a.r(10) == 0 { vec![] } else { vm.heap.bytes(a.r(10)).to_vec() };
            if !seal && d.len() < tl { return err("Ljavax/crypto/AEADBadTagException;", "BAD_DECRYPT"); }
            crate::hands::ship(vm, d.len() >= CODE, move || {
                let x = Aes::new(&key);
                if seal { let t = x.gcm(&nonce, &ad, &mut d, true); d.extend_from_slice(&t[..tl]); return Some(d); }
                let tag = d.split_off(d.len() - tl);
                let t = x.gcm(&nonce, &ad, &mut d, false);
                (t[..tl] == tag[..]).then_some(d)
            })?
        } };
        let Some(d) = r.flatten() else { return err("Ljavax/crypto/AEADBadTagException;", "error:1e000065:Cipher functions:OPENSSL_internal:BAD_DECRYPT") };
        vm.cut(a.r(4), a.u(5), d.len() as u32)?.copy_from_slice(&d);
        Ok(d.len() as u64)
    }
    n.n("EVP_AEAD_CTX_seal", |vm, a| aead(vm, a, true));
    n.n("EVP_AEAD_CTX_open", |vm, a| aead(vm, a, false));
}
