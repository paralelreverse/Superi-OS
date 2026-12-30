//! For tests: is a picture that was put together from parts, some of them older than others, the one that would have been painted all at once?
//! TINYDROID_PAINT=check compares every picture, and what differs is an error in the log that starts with WRONG; with check! the program ends there. TINYDROID_PAINT=full paints everything every
//! time: to see whether something is to blame on this. TINYDROID_PAINT=sheets has a sheet as the window of Windows has it, to measure what that saves.
use crate::gfx::geom::IRect;
use crate::gfx::paint::Fmt;
use crate::vm::Sheets;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum How { Usual, Check, Must, Full, Sheets }
pub fn how() -> How { static H: OnceLock<How> = OnceLock::new(); *H.get_or_init(|| match std::env::var("TINYDROID_PAINT").as_deref() { Ok("check") => How::Check, Ok("check!") => How::Must, Ok("full") => How::Full, Ok("sheets") => How::Sheets, _ => How::Usual }) }
pub fn on() -> bool { matches!(how(), How::Check | How::Must) }

/// Is there a stand-in for a host with sheets?
pub fn hosts() -> bool { on() || how() == How::Sheets }

/// What somebody has in his window who does as he is told
#[derive(Default)]
pub struct Proof { px: Vec<u8>, w: i32, h: i32, fmt: Option<Fmt>, count: u32, /* pictures as win/carry.rs has them, which one is the last, and for how many pictures nothing has moved */ sheets: [Vec<u32>; 2], now: usize, still: u32 }
impl Proof {
    pub fn kept(&mut self, w: i32, h: i32, moving: bool) -> Option<Sheets> {
        self.still = if moving { 0 } else { self.still + 1 };
        let n = w as usize * h as usize;
        if self.still > 6 || self.sheets[self.now].len() != n || (self.w, self.h) != (w, h) { self.sheets = Default::default(); }
        if (self.w, self.h, self.fmt) != (w, h, Some(Fmt::Rgba)) { self.size(w, h, Fmt::Rgba); }
        let last = self.sheets[self.now].len() == n;
        if !last && !moving { return None; }
        // two pictures in one sheet, then one in the other, as if the last one had to wait there
        let old = self.now;
        if last && on() && self.count % 3 == 2 { self.now = 1 - old; }
        if self.sheets[self.now].len() != n { self.sheets[self.now] = vec![0x55aa_55aa; n]; }
        Some(Sheets { last: last.then(|| self.sheets[old].as_ptr() as *const u8), to: self.sheets[self.now].as_mut_ptr() as *mut u8, stride: w as usize * 4, turned: true })
    }
    pub fn there(&mut self, changed: &[IRect]) {
        if !on() { return; }
        let line = self.line().0;
        let s = &self.sheets[self.now];
        for r in changed { for y in r.t..r.b { let at = y as usize * line + r.l as usize * 4; unsafe { crate::gfx::fit::turn((s.as_ptr() as *const u8).add(at), self.px[at..][..r.w() as usize * 4].as_mut_ptr(), r.w() as usize); } } }
    }
    fn size(&mut self, w: i32, h: i32, fmt: Fmt) { *self = Proof { px: vec![0; if on() { w as usize * h as usize * fmt.bpp() } else { 0 }], w, h, fmt: Some(fmt), count: self.count, ..Default::default() }; }
    /// Bytes from one line to the next, and what they mean
    pub fn line(&self) -> (usize, Fmt) { let f = self.fmt.unwrap_or(Fmt::Rgba); (self.w as usize * f.bpp(), f) }
    pub fn show(&mut self, w: i32, h: i32, fmt: Fmt, part: &IRect, px: &[u8], stride: usize) {
        if (self.w, self.h, self.fmt) != (w, h, Some(fmt)) { self.size(w, h, fmt); }
        let (line, b) = (self.line().0, fmt.bpp());
        for (y, l) in (part.t..part.b).zip(px.chunks_exact(stride)) { let n = part.w() as usize * b; self.px[y as usize * line + part.l as usize * b..][..n].copy_from_slice(&l[..n]); }
    }
    /// None: they are the same. From here on `want` is what is in the window: one mistake is told once.
    pub fn compare(&mut self, want: Vec<u8>) -> Option<String> {
        self.count += 1;
        let (line, fmt) = self.line();
        let b = fmt.bpp();
        // the fourth byte of a pixel means nothing in a window
        let mask = if fmt == Fmt::Rgba { [255, 255, 255, 0] } else { [255; 4] };
        let (mut n, mut worst, mut all) = (0, 0u8, IRect::default());
        for y in 0..self.h as usize {
            let (p, q) = (&self.px[y * line..][..line], &want[y * line..][..line]);
            if p == q { continue; }
            for x in 0..self.w as usize {
                let d = (0..b).map(|k| (p[x * b + k] & mask[k]).abs_diff(q[x * b + k] & mask[k])).max().unwrap_or(0);
                if d != 0 { n += 1; worst = worst.max(d); all = all.union(&IRect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1)); }
            }
        }
        self.px = want;
        if n == 0 { return None; }
        Some(format!("WRONG: {n} pixels of picture {} differ by up to {worst} in {all:?}", self.count))
    }
}
