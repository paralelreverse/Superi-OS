//! The renderer with the little it needs of the core, so that it is built in seconds.
#[path = "../../../../core/src/gl/mod.rs"]
mod gl;
#[path = "../../../../core/src/ghost.rs"]
pub mod ghost;
#[path = "../../../../core/src/video.rs"]
pub mod video;
#[path = "../../../../core/src/h265/mod.rs"]
pub mod h265;
#[path = "../../../../core/src/h264/mod.rs"]
pub mod h264;
/// There is one hand here, and nobody packs memory
pub mod hands {
    pub const MOST: usize = 1;
    pub const PAINTERS: usize = 3;
    pub fn many() -> bool { false }
    pub fn hello(_: usize) {}
    pub fn under<R>(f: impl FnOnce() -> R) -> R { f() }
    pub fn off_as<R>(_: usize, f: impl FnOnce() -> R) -> R { f() }
}
pub mod gfx { pub mod paint {
    /// Which kinds of colours a video can have (as in the core)
    pub struct Yuv([i32; 6]);
    impl Yuv {
        pub fn kind(full: bool, bt709: bool) -> Yuv { Yuv(match (full, bt709) { (false, false) => [16, 76309, 104597, 25675, 53279, 132201], (false, true) => [16, 76309, 117489, 13975, 34925, 138438], (true, false) => [0, 65536, 91881, 22554, 46802, 116130], (true, true) => [0, 65536, 103206, 12276, 30679, 121609] }) }
        pub fn rgb(&self, y: i32, u: i32, v: i32) -> u32 { let k = &self.0; let y = (y - k[0]) * k[1] + 32768; let (u, v) = (u - 128, v - 128); let c = |x: i32| (x >> 16).clamp(0, 255) as u32; c(y + k[2] * v) | c(y - k[3] * u - k[4] * v) << 8 | c(y + k[5] * u) << 16 | 0xff00_0000 }
    }
} }
pub use gl::*;
// the driver of the host knows the core by this name
extern crate self as tinydroid_core;
#[path = "../../../../host/src/unix/gl.rs"]
pub mod driver;

