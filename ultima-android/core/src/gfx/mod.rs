//! 2D graphics without a GPU or HWUI: one row of coverage at a time, straight
//! into the only framebuffer there is.
pub mod again;
pub mod bidi;
pub mod breaks;
pub mod hyphen;
pub mod canvas;
pub mod colour;
pub mod damage;
pub mod dib;
pub mod film;
pub mod font;
pub mod forms;
pub mod fit;
pub mod geom;
pub mod heif;
pub mod image;
pub mod jpeg;
pub mod layout;
#[cfg(test)]
mod moves;
pub mod paint;
pub mod raster;
pub mod script;
pub mod space;
pub mod syllables;
pub mod vp8;
mod vp8tab;
pub mod words;
#[cfg(target_arch = "x86_64")]
mod wide;
