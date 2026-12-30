//! Where the time goes: `PROF=1 glh replay ...` prints the lines that were running most often (needs addr2line).
use std::sync::atomic::*;
extern "C" { fn setitimer(w: i32, v: *const [i64; 4], o: *mut u8) -> i32; fn sigaction(s: i32, a: *const Act, o: *mut u8) -> i32; }
#[repr(C)] struct Act { f: usize, mask: [u64; 16], flags: i32, rest: usize }
static mut S: [usize; 1 << 17] = [0; 1 << 17];
static N: AtomicUsize = AtomicUsize::new(0);
unsafe extern "C" fn tick(_: i32, _: *mut u8, c: *mut u8) { let i = N.fetch_add(1, Ordering::Relaxed); if i < 1 << 17 { S[i] = *(c.add(40 + 16 * 8) as *const usize); } }
pub fn start() { unsafe { let a = Act { f: tick as *const () as usize, mask: [0; 16], flags: 4 | 0x1000_0000, rest: 0 }; sigaction(27, &a, std::ptr::null_mut()); setitimer(2, &[0, 1000, 0, 1000], std::ptr::null_mut()); } }
pub fn stop() {
    unsafe { setitimer(2, &[0; 4], std::ptr::null_mut()); }
    let n = N.load(Ordering::Relaxed).min(1 << 17);
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let exe = std::env::current_exe().unwrap();
    let base = maps.lines().find(|l| l.ends_with(exe.to_str().unwrap())).map(|l| usize::from_str_radix(l.split('-').next().unwrap(), 16).unwrap()).unwrap();
    let pcs: Vec<String> = (0..n).map(|i| unsafe { format!("{:x}", S[i].wrapping_sub(base)) }).collect();
    std::fs::write("/tmp/gl/prof.pcs", pcs.join("\n")).unwrap();
    println!("{n} samples in /tmp/gl/prof.pcs; exe {}", exe.display());
}
