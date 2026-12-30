//! glh <what> [names]: compare our renderer with Mesa's.
mod both;
mod es3;
mod exprs;
mod prof;
mod replay;
mod scenes;
use both::*;

pub struct Rng(pub u64);
impl Rng { pub fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 } pub fn n(&mut self, k: u64) -> u64 { (self.next() >> 11) % k } pub fn f(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * ((self.next() >> 20 & 0xfffff) as f32 / 1048575.) } }
pub fn ppm(p: &str, w: i32, h: i32, v: &[u8]) { let mut o = format!("P6 {w} {h} 255\n").into_bytes(); for y in (0..h).rev() { for x in 0..w { let i = ((y * w + x) * 4) as usize; o.extend(&v[i..i + 3]); } } std::fs::write(p, o).unwrap(); }
extern "C" { fn mmap(a: usize, n: usize, p: i32, f: i32, fd: i32, o: i64) -> usize; }
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    // memory for the machine code of shaders; `TINYDROID_GL=slow` does without
    unsafe { let n = 1 << 20; let p = mmap(0, n, 7, 0x22, -1, 0); if p != usize::MAX { gl::jit::provide(p, p, n); } }
    // draw frames in parts even if they are small
    if let Some(n) = std::env::var("MOST").ok().and_then(|v| v.parse().ok()) { gl::draw::MOST.store(n, std::sync::atomic::Ordering::Relaxed); }
    match a.get(0).map(|s| s.as_str()) {
        Some("scenes") => scenes::run(&a[1..]),
        Some("exprs") => exprs::run(&a[1..]),
        Some("es3") => es3::run(&a[1..]),
        Some("probe") => scenes::probe(),
        Some("astc") => es3::blocks(),
        Some("shared") => for (n, ver, f, want) in gl::scenes::SCENES {
            // the scenes that the tests of the runtime use, too
            struct C(Gl);
            impl gl::scenes::Calls for C { fn call(&mut self, n: &str, i: &[i64], f: &[f32]) -> u64 { let v: Vec<u64> = i.iter().map(|x| *x as u64).collect(); self.0.call(n, &v, f) } }
            let w = gl::scenes::SIZE as i32;
            // Mesa has no OpenGL ES 1 here
            let p: Vec<Vec<u8>> = [if *ver == 1 { Gl::mine(1, w, w) } else { Gl::mesa(*ver as i32, w, w) }, Gl::other(*ver, w, w)].into_iter().map(|g| { let mut c = C(g); f(&mut c); let p = c.0.read(w, w); println!("  {n} error {:x}", c.0.err()); p }).collect();
            let (mut n2, mut n24, mut most) = (0, 0, 0);
            for (a, b) in p[0].chunks(4).zip(p[1].chunks(4)) { let d = (0..4).map(|k| (a[k] as i32 - b[k] as i32).abs()).max().unwrap(); n2 += (d > 2) as i32; n24 += (d > 24) as i32; most = most.max(d); }
            for (k, q) in ["mesa", "mine"].iter().zip(&p) { ppm(&format!("/tmp/gl/shared-{n}-{k}.ppm"), w, w, q); }
            println!("{n}: {n2} pixels differ by more than 2, {n24} by more than 24, at most {most}; sum {:#x}{}", gl::scenes::sum(&p[1]), if gl::scenes::sum(&p[1]) == *want { "" } else { " (new)" });
        },
        Some("replay") => replay::run(&a[1..]),
        Some("shader") => { // vertex and fragment shader files: do both compile?
            let (v, f) = (std::fs::read_to_string(&a[1]).unwrap(), std::fs::read_to_string(&a[2]).unwrap());
            for mut g in [Gl::mine(3, 64, 64), Gl::mesa(3, 64, 64)] { println!("{}: {:?}", g.name(), g.program(&v, &f)); }
        }
        _ => println!("glh scenes|exprs|shader"),
    }
}
