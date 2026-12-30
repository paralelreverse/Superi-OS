// Some texts follow Android (Apache-2.0), see NOTICE
//! java.math.NativeBN: arbitrary precision integers.
use super::lang::err;
use crate::vm::*;

#[derive(Default, Clone)]
pub struct Bn { m: Vec<u32>, neg: bool }
fn trim(v: &mut Vec<u32>) { while v.last() == Some(&0) { v.pop(); } }
fn cmp(a: &[u32], b: &[u32]) -> std::cmp::Ordering { a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev())) }
fn add(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() < b.len() { (b, a) } else { (a, b) };
    let mut r = Vec::with_capacity(a.len() + 1);
    let mut c = 0u64;
    for i in 0..a.len() { let s = a[i] as u64 + *b.get(i).unwrap_or(&0) as u64 + c; r.push(s as u32); c = s >> 32; }
    if c != 0 { r.push(c as u32); }
    r
}
fn sub(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut r = Vec::with_capacity(a.len());
    let mut bw = 0i64;
    for i in 0..a.len() { let mut d = a[i] as i64 - *b.get(i).unwrap_or(&0) as i64 - bw; bw = (d < 0) as i64; if d < 0 { d += 1 << 32; } r.push(d as u32); }
    trim(&mut r);
    r
}
fn mul(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut r = vec![0u32; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut c = 0u64;
        for (j, &y) in b.iter().enumerate() { let t = x as u64 * y as u64 + r[i + j] as u64 + c; r[i + j] = t as u32; c = t >> 32; }
        r[i + b.len()] = c as u32;
    }
    trim(&mut r);
    r
}
fn shl(a: &[u32], n: usize) -> Vec<u32> {
    if a.is_empty() { return vec![]; }
    let (w, b) = (n / 32, n % 32);
    let mut r = vec![0; w];
    let mut c = 0u32;
    for &x in a { r.push(if b == 0 { x } else { x << b | c }); c = if b == 0 { 0 } else { x >> (32 - b) }; }
    if c != 0 { r.push(c); }
    r
}
fn shr(a: &[u32], n: usize) -> Vec<u32> {
    let (w, b) = (n / 32, n % 32);
    if w >= a.len() { return vec![]; }
    let mut r: Vec<u32> = (w..a.len()).map(|i| if b == 0 { a[i] } else { a[i] >> b | a.get(i + 1).map_or(0, |x| x << (32 - b)) }).collect();
    trim(&mut r);
    r
}
fn divrem(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp(a, b).is_lt() { return (vec![], a.to_vec()); }
    if b.len() == 1 {
        let mut q = vec![0; a.len()];
        let mut r = 0u64;
        for i in (0..a.len()).rev() { let t = r << 32 | a[i] as u64; q[i] = (t / b[0] as u64) as u32; r = t % b[0] as u64; }
        trim(&mut q);
        let mut r = vec![r as u32];
        trim(&mut r);
        return (q, r);
    }
    // Knuth, algorithm D
    let s = b.last().unwrap().leading_zeros() as usize;
    let b = shl(b, s);
    let mut a = shl(a, s);
    a.push(0);
    let n = b.len();
    let m = a.len() - n;
    let mut q = vec![0u32; m];
    for j in (0..m).rev() {
        let t = (a[j + n] as u64) << 32 | a[j + n - 1] as u64;
        let mut qh = t / b[n - 1] as u64;
        let mut rh = t % b[n - 1] as u64;
        while qh >> 32 != 0 || qh * b[n - 2] as u64 > (rh << 32 | a[j + n - 2] as u64) { qh -= 1; rh += b[n - 1] as u64; if rh >> 32 != 0 { break; } }
        let (mut bw, mut c) = (0i64, 0u64);
        for i in 0..n {
            let p = qh * b[i] as u64 + c;
            c = p >> 32;
            let d = a[i + j] as i64 - bw - (p & 0xffff_ffff) as i64;
            a[i + j] = d as u32;
            bw = (d < 0) as i64;
        }
        let d = a[j + n] as i64 - bw - c as i64;
        a[j + n] = d as u32;
        if d < 0 {
            qh -= 1;
            let mut c = 0u64;
            for i in 0..n { let t = a[i + j] as u64 + b[i] as u64 + c; a[i + j] = t as u32; c = t >> 32; }
            a[j + n] = a[j + n].wrapping_add(c as u32);
        }
        q[j] = qh as u32;
    }
    trim(&mut q);
    a.truncate(n);
    trim(&mut a);
    (q, shr(&a, s))
}
fn bits(a: &[u32]) -> usize { a.last().map_or(0, |x| a.len() * 32 - x.leading_zeros() as usize) }
fn sadd(a: &Bn, b: &Bn) -> Bn {
    if a.neg == b.neg { return Bn { m: add(&a.m, &b.m), neg: a.neg }; }
    match cmp(&a.m, &b.m) { std::cmp::Ordering::Equal => Bn::default(), std::cmp::Ordering::Greater => Bn { m: sub(&a.m, &b.m), neg: a.neg }, _ => Bn { m: sub(&b.m, &a.m), neg: b.neg } }
}
fn modexp(b: &[u32], e: &[u32], m: &[u32]) -> Vec<u32> {
    let mut r = divrem(&[1], m).1;
    let mut b = divrem(b, m).1;
    for i in 0..bits(e) { if e[i / 32] >> (i % 32) & 1 != 0 { r = divrem(&mul(&r, &b), m).1; } b = divrem(&mul(&b, &b), m).1; }
    r
}
fn dec(b: &Bn) -> String {
    if b.m.is_empty() { return "0".into(); }
    let mut p = Vec::new();
    let mut a = b.m.clone();
    while !a.is_empty() { let (q, r) = divrem(&a, &[1_000_000_000]); p.push(*r.first().unwrap_or(&0)); a = q; }
    let mut s = String::new();
    if b.neg { s.push('-'); }
    s.push_str(&p.pop().unwrap().to_string());
    for x in p.iter().rev() { s.push_str(&format!("{x:09}")); }
    s
}
fn bytes_be(a: &[u32]) -> Vec<u8> { let n = (bits(a) + 7) / 8; (0..n).rev().map(|i| (a[i / 4] >> (i % 4 * 8)) as u8).collect() }
fn from_be(b: &[u8]) -> Vec<u32> { let mut v = vec![0u32; (b.len() + 3) / 4]; for (i, &x) in b.iter().rev().enumerate() { v[i / 4] |= (x as u32) << (i % 4 * 8); } trim(&mut v); v }
fn prime(n: &[u32], rounds: usize) -> bool {
    if n.is_empty() || n == [1] { return false; }
    for p in [2u32, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37] { if n == [p] { return true; } if divrem(n, &[p]).1.is_empty() { return false; } }
    let n1 = sub(n, &[1]);
    let s = (0..bits(&n1)).find(|&i| n1[i / 32] >> (i % 32) & 1 != 0).unwrap();
    let d = shr(&n1, s);
    'o: for a in [2u32, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37].iter().take(rounds.clamp(4, 12)) {
        let mut x = modexp(&[*a], &d, n);
        if x == [1] || x == n1 { continue; }
        for _ in 1..s { x = divrem(&mul(&x, &x), n).1; if x == n1 { continue 'o; } }
        return false;
    }
    true
}

pub fn register(n: &mut Nats) {
    fn b(a: A, i: usize) -> &'static mut Bn { unsafe { &mut *(a.j(i * 2) as usize as *mut Bn) } }
    fn at(p: i64) -> &'static mut Bn { unsafe { &mut *(p as usize as *mut Bn) } }
    n.class("Ljava/math/NativeBN;");
    n.n("BN_new", |_, _| Ok(crate::handle(Bn::default())));
    n.n("getNativeFinalizer", |_, _| Ok(crate::finalizer::<Bn>()));
    n.n("BN_free", |_, a| { unsafe { drop(Box::from_raw(b(a, 0))) } Ok(0) });
    n.n("BN_copy", |_, a| { *b(a, 0) = b(a, 1).clone(); Ok(0) });
    n.n("BN_add", |_, a| { *b(a, 0) = sadd(b(a, 1), b(a, 2)); Ok(0) });
    n.n("BN_sub", |_, a| { let mut y = b(a, 2).clone(); y.neg = !y.neg; *b(a, 0) = sadd(b(a, 1), &y); Ok(0) });
    n.n("BN_add_word", |_, a| { let x = sadd(b(a, 0), &Bn { m: if a.u(2) == 0 { vec![] } else { vec![a.u(2)] }, neg: false }); *b(a, 0) = x; Ok(0) });
    n.n("BN_mul", |_, a| { let (x, y) = (b(a, 1).clone(), b(a, 2).clone()); let m = mul(&x.m, &y.m); *b(a, 0) = Bn { neg: x.neg != y.neg && !m.is_empty(), m }; Ok(0) });
    n.n("BN_mul_word", |_, a| { let m = mul(&b(a, 0).m, &[a.u(2)]); b(a, 0).m = m; Ok(0) });
    n.n("BN_mod_word", |_, a| Ok(*divrem(&b(a, 0).m, &[a.u(2)]).1.first().unwrap_or(&0) as u64));
    n.n("BN_div", |_, a| {
        // (dv, rem, m, d): either result may be 0
        let (x, y) = (at(a.j(4)).clone(), at(a.j(6)).clone());
        if y.m.is_empty() { return err("Ljava/lang/ArithmeticException;", "BigInteger divide by zero"); }
        let (q, r) = divrem(&x.m, &y.m);
        if a.j(0) != 0 { *at(a.j(0)) = Bn { neg: x.neg != y.neg && !q.is_empty(), m: q }; }
        if a.j(2) != 0 { *at(a.j(2)) = Bn { neg: x.neg && !r.is_empty(), m: r }; }
        Ok(0)
    });
    n.n("BN_nnmod", |_, a| { let (x, y) = (b(a, 1).clone(), b(a, 2).clone()); let r = divrem(&x.m, &y.m).1; *b(a, 0) = Bn { m: if x.neg && !r.is_empty() { sub(&y.m, &r) } else { r }, neg: false }; Ok(0) });
    n.n("BN_exp", |_, a| { let (x, e) = (b(a, 1).clone(), b(a, 2).clone()); let mut r = vec![1u32]; let k = bits(&e.m); for i in (0..k).rev() { r = mul(&r, &r); if e.m[i / 32] >> (i % 32) & 1 != 0 { r = mul(&r, &x.m); } } *b(a, 0) = Bn { m: r, neg: x.neg && e.m.first().map_or(false, |v| v & 1 != 0) }; Ok(0) });
    n.n("BN_mod_exp", |_, a| { let (x, e, m) = (b(a, 1).clone(), b(a, 2).clone(), b(a, 3).clone()); let r = modexp(&x.m, &e.m, &m.m); *b(a, 0) = Bn { m: if x.neg && e.m.first().map_or(false, |v| v & 1 != 0) && !r.is_empty() { sub(&m.m, &r) } else { r }, neg: false }; Ok(0) });
    n.n("BN_gcd", |_, a| { let (mut x, mut y) = (b(a, 1).m.clone(), b(a, 2).m.clone()); while !y.is_empty() { let r = divrem(&x, &y).1; x = y; y = r; } *b(a, 0) = Bn { m: x, neg: false }; Ok(0) });
    n.n("BN_mod_inverse", |_, a| {
        let m = b(a, 2).clone();
        let (mut r0, mut r1) = (m.clone(), Bn { m: divrem(&b(a, 1).m, &m.m).1, neg: false });
        if b(a, 1).neg && !r1.m.is_empty() { r1.m = sub(&m.m, &r1.m); }
        let (mut t0, mut t1) = (Bn::default(), Bn { m: vec![1], neg: false });
        while !r1.m.is_empty() {
            let (q, r) = divrem(&r0.m, &r1.m);
            let p = mul(&q, &t1.m);
            let t = sadd(&t0, &Bn { neg: !t1.neg && !p.is_empty(), m: p });
            t0 = t1; t1 = t; r0 = r1; r1 = Bn { m: r, neg: false };
        }
        if r0.m != [1] { return err("Ljava/lang/ArithmeticException;", "BigInteger not invertible"); }
        *b(a, 0) = if t0.neg { Bn { m: sub(&m.m, &t0.m), neg: false } } else { t0 };
        Ok(0)
    });
    n.n("BN_shift", |_, a| { let x = b(a, 1).clone(); let k = a.i(4); *b(a, 0) = if k >= 0 { Bn { m: shl(&x.m, k as usize), neg: x.neg } } else { let m = shr(&x.m, (-k) as usize); Bn { neg: x.neg && !m.is_empty(), m } }; Ok(0) });
    n.n("BN_cmp", |_, a| { let (x, y) = (b(a, 0), b(a, 1)); let c = match (x.neg, y.neg) { (false, true) => 1, (true, false) => -1, (n, _) => { let c = cmp(&x.m, &y.m) as i32; if n { -c } else { c } } }; Ok(c as u32 as u64) });
    n.n("BN_set_negative", |_, a| { let x = b(a, 0); x.neg = a.i(2) != 0 && !x.m.is_empty(); Ok(0) });
    n.n("BN_is_bit_set", |_, a| { let (x, i) = (b(a, 0), a.u(2) as usize); Ok((x.m.get(i / 32).map_or(0, |w| w >> (i % 32) & 1)) as u64) });
    n.n("bitLength", |_, a| {
        // two's complement length: a negative power of two needs one bit less
        let x = b(a, 0);
        let n = bits(&x.m);
        if x.neg && n > 0 && x.m.iter().map(|w| w.count_ones()).sum::<u32>() == 1 { return Ok(n as u64 - 1); }
        Ok(n as u64)
    });
    n.n("sign", |_, a| { let x = b(a, 0); Ok(if x.m.is_empty() { 0 } else if x.neg { -1i32 as u32 as u64 } else { 1 }) });
    n.n("longInt", |_, a| { let x = b(a, 0); let v = *x.m.first().unwrap_or(&0) as u64 | (*x.m.get(1).unwrap_or(&0) as u64) << 32; Ok(if x.neg { (v as i64).wrapping_neg() as u64 } else { v }) });
    n.n("putLongInt", |_, a| { let v = a.j(2); let u = v.unsigned_abs(); let mut m = vec![u as u32, (u >> 32) as u32]; trim(&mut m); *b(a, 0) = Bn { m, neg: v < 0 }; Ok(0) });
    n.n("putULongInt", |_, a| { let u = a.j(2) as u64; let mut m = vec![u as u32, (u >> 32) as u32]; trim(&mut m); let neg = a.z(4) && !m.is_empty(); *b(a, 0) = Bn { m, neg }; Ok(0) });
    n.n("BN_bn2dec", |vm, a| { let s = dec(b(a, 0)); Ok(vm.str_new(&s) as u64) });
    n.n("BN_bn2hex", |vm, a| { let x = b(a, 0); let mut s: String = bytes_be(&x.m).iter().map(|b| format!("{b:02X}")).collect(); if s.is_empty() { s = "0".into(); } if x.neg { s.insert(0, '-'); } Ok(vm.str_new(&s) as u64) });
    n.n("BN_dec2bn", |vm, a| { let s = vm.str_get(a.r(2)); let d = s.trim_start_matches('-'); let mut m = Vec::new(); for c in d.as_bytes().chunks(9) { let t = std::str::from_utf8(c).unwrap_or("0"); m = add(&mul(&m, &[10u32.pow(c.len() as u32)]), &[t.parse().unwrap_or(0)]); trim(&mut m); } let neg = s.starts_with('-') && !m.is_empty(); *b(a, 0) = Bn { m, neg }; Ok(s.len() as u64) });
    n.n("BN_hex2bn", |vm, a| { let s = vm.str_get(a.r(2)); let d = s.trim_start_matches('-'); let mut m = Vec::new(); for c in d.as_bytes().rchunks(8) { m.push(u32::from_str_radix(std::str::from_utf8(c).unwrap_or("0"), 16).unwrap_or(0)); } trim(&mut m); let neg = s.starts_with('-') && !m.is_empty(); *b(a, 0) = Bn { m, neg }; Ok(s.len() as u64) });
    n.n("BN_bn2bin", |vm, a| { let v = bytes_be(&b(a, 0).m); Ok(vm.arr_bytes(&v) as u64) });
    n.n("BN_bin2bn", |vm, a| { let m = from_be(&vm.heap.bytes(a.r(0))[..a.u(1) as usize]); let neg = a.z(2) && !m.is_empty(); *at(a.j(3)) = Bn { m, neg }; Ok(0) });
    n.n("twosComp2bn", |vm, a| {
        let v = vm.heap.bytes(a.r(0))[..a.u(1) as usize].to_vec();
        let neg = v.first().map_or(false, |x| x & 0x80 != 0);
        let m = if neg { let i: Vec<u8> = v.iter().map(|x| !x).collect(); add(&from_be(&i), &[1]) } else { from_be(&v) };
        *at(a.j(2)) = Bn { m, neg };
        Ok(0)
    });
    n.n("bn2litEndInts", |vm, a| { let v: Vec<i32> = b(a, 0).m.iter().map(|x| *x as i32).collect(); Ok(vm.arr_ints(&v) as u64) });
    n.n("litEndInts2bn", |vm, a| { let mut m: Vec<u32> = (0..a.u(1)).map(|i| vm.heap.r32(a.r(0), 8 + i * 4)).collect(); trim(&mut m); let neg = a.z(2) && !m.is_empty(); *at(a.j(3)) = Bn { m, neg }; Ok(0) });
    n.n("BN_primality_test", |_, a| Ok(prime(&b(a, 0).m, a.i(2).max(0) as usize) as u64));
    n.n("BN_generate_prime_ex", |vm, a| {
        let n = a.u(2) as usize;
        loop {
            let mut r = vec![0u8; (n + 7) / 8];
            vm.host.random(&mut r);
            let mut m = from_be(&r);
            m.resize((n + 31) / 32, 0);
            m = divrem(&m, &shl(&[1], n)).1;
            m.resize((n + 31) / 32, 0);
            m[0] |= 1;
            m[(n - 1) / 32] |= 1 << ((n - 1) % 32);
            if prime(&m, 8) { *b(a, 0) = Bn { m, neg: false }; return Ok(0); }
        }
    });
}
