//! Runs functions of an arm64 library without relocations and says how long they take.
//! a64 <lib.so> <symbols of nm> <answers: name rounds sum ms> [name ...]
//! JIT=0 only interprets, JIT=less does without what is newer than x86-64-v2.
use tinydroid_core::a64::cpu::*;
#[cfg(all(unix, target_arch = "x86_64"))]
#[path = "../../host/src/unix/code.rs"]
mod code;
#[cfg(windows)]
#[path = "../../host/src/win/code.rs"]
mod code;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_arch = "x86_64")]
    { let j = std::env::var("JIT").unwrap_or_default(); if j != "0" { code::provide(8 << 20, j == "less", 0).unwrap(); } }
    #[cfg(all(unix, target_arch = "x86_64"))]
    code::catch(11);
    #[cfg(windows)]
    code::catch();
    let d = std::fs::read(&a[0]).unwrap();
    // offsets in the file are addresses, so it can be used as it is
    let mut m = vec![0u8; d.len() + 8192];
    let at = (m.as_ptr() as usize + 4095) & !4095;
    let o = at - m.as_ptr() as usize;
    m[o..o + d.len()].copy_from_slice(&d);
    let syms: std::collections::HashMap<String, u64> = std::fs::read_to_string(&a[1]).unwrap().lines().filter_map(|l| { let w: Vec<&str> = l.split_whitespace().collect(); Some((w.get(2)?.to_string(), u64::from_str_radix(w[0], 16).ok()?)) }).collect();
    let mut buf = vec![0u64; (2 << 20) / 8 + 512];
    let b = (buf.as_mut_ptr() as usize + 4095) & !4095;
    let mut stack = vec![0u64; 1 << 17];
    let end = [0xd440_0000u32, 0];
    let mut bad = 0;
    for l in std::fs::read_to_string(&a[2]).unwrap().lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        if a.len() > 3 && !a[3..].iter().any(|x| x == w[0]) { continue; }
        unsafe { std::ptr::write_bytes(b as *mut u8, 0, 2 << 20); }
        let mut c = Cpu::default();
        c.x[0] = b as u64;
        c.x[1] = w[1].parse().unwrap();
        c.x[30] = end.as_ptr() as usize as u64;
        c.sp = (stack.as_mut_ptr() as usize as u64 + (1 << 20)) & !15;
        c.pc = at as u64 + syms[&format!("b_{}", w[0])];
        // work, not time: others may use the processor, too
        extern "C" { fn clock() -> std::ffi::c_long; }
        let t = unsafe { clock() };
        let mut n = 0u64;
        let s = loop { let (s, k) = c.run(50_000); n += k as u64; if s != Stop::Budget { break s; } };
        let ms = (unsafe { clock() } - t).max(1) as f64 / if cfg!(windows) { 1. } else { 1e3 };
        let ok = s == Stop::Hle(0) && format!("{:016x}", c.x[0]) == w[2];
        if !ok { bad += 1; }
        println!("{:10} {:9.1} ms {:7.0} million a second, {:6.1} times as long as native {}", w[0], ms, n as f64 / ms / 1e3, ms / w[3].parse::<f64>().unwrap(), if ok { "" } else { "WRONG" });
        #[cfg(target_arch = "x86_64")]
        if std::env::var("V").is_ok() { if let Some(j) = tinydroid_core::a64::jit::jit() { println!("{}", j.report()); } }
        #[cfg(target_arch = "x86_64")]
        if let (Ok(d), Some(j)) = (std::env::var("DUMP"), tinydroid_core::a64::jit::jit()) { for (lo, hi, run, b) in j.units() { let n = format!("{d}/{}-{:x}-{:x}-{run:x}", w[0], lo.wrapping_sub(at as u64), hi.wrapping_sub(at as u64)); std::fs::write(n, b).unwrap(); } }
        if s != Stop::Hle(0) { println!("    {s:x?} at {:x}", c.pc.wrapping_sub(at as u64)); }
    }
    std::process::exit(bad);
}
