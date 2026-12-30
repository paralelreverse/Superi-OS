//! Lines of photos as they were drawn in the last picture. A photo that comes in slowly, that lies under something that moves, or that is behind a dialog is drawn many
//! times in the same place and size, and only what is mixed with it is another one. So from the second time on its lines are kept, made smaller already: they take no
//! more than the part of the screen where they are, and neither the photo nor the pages that it is packed in are needed for that. As soon as a picture comes without it
//! they go, and so do all of them when nothing moves.
use super::paint::Bmp;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// So many pixels at most: a screen
const MOST: usize = 1 << 20;
/// Smaller ones are quick anyway.
const LEAST: usize = 64 * 64;
#[derive(Clone, Copy, PartialEq)]
struct Key { b: *const Bmp, gen: u32, m: [u32; 6] }
/// Lines `t` to `b` and columns `l` to `r` of one photo; where in `px` each line is, if it is there
struct One { key: Key, of: Weak<Bmp>, l: i32, t: i32, r: i32, b: i32, at: Vec<u32>, px: Vec<u32>, used: u32 }
const NOT: u32 = u32::MAX;
#[derive(Default)]
struct Kept { list: Vec<One>, seen: [Option<(Key, u32)>; 16], next: usize, turn: u32 }
thread_local! {
    static KEPT: RefCell<Kept> = Default::default();
    /// Which of the list is drawn now, and one more
    static ON: Cell<usize> = const { Cell::new(0) };
}
/// Another picture begins.
pub fn turn() {
    super::paint::TURN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    KEPT.with(|k| { let k = &mut *k.borrow_mut(); k.turn = k.turn.wrapping_add(1).max(1); let t = k.turn; k.list.retain(|o| t.wrapping_sub(o.used) <= 2); });
}
/// Nothing moves.
pub fn rest() { KEPT.with(|k| { let k = &mut *k.borrow_mut(); if !k.list.is_empty() { k.list = vec![]; } }); }
/// The part from (l, t) to (r, b) of the canvas is about to be filled with this photo, seen through `m`. True: its lines are all there. Until `end` they come from here.
pub fn begin(p: &Rc<Bmp>, m: &[f32; 9], [l, t, r, b]: [i32; 4]) -> bool {
    if r - l < 16 || b <= t { return false; }
    KEPT.with(|k| {
        let k = &mut *k.borrow_mut();
        let key = Key { b: Rc::as_ptr(p), gen: p.gen.get(), m: std::array::from_fn(|i| m[i].to_bits()) };
        let now = k.turn;
        // Only the thread that turns the pages keeps something. Painters come here, too, and must not touch the counts of an `Rc`
        if now == 0 { return false; }
        if let Some(i) = k.list.iter().position(|o| o.key == key && o.of.strong_count() > 0 && l >= o.l && r <= o.r && t >= o.t && b <= o.b) {
            let o = &mut k.list[i];
            o.used = now;
            p.px.stamp();
            ON.set(i + 1);
            return o.at[(t - o.t) as usize..(b - o.t) as usize].iter().all(|a| *a != NOT);
        }
        // Was it there in the picture before? (One picture is drawn in several parts, and each of them comes here.)
        match k.seen.iter_mut().flatten().find(|s| s.0 == key) {
            None => { k.seen[k.next] = Some((key, now)); k.next = (k.next + 1) % k.seen.len(); return false; }
            Some(s) => { let before = now.wrapping_sub(s.1); if before != 0 { s.1 = now; } if before != 1 { return false; } }
        }
        // all of the photo, as far as it is where somebody may see it: other parts of the picture will ask for the rest
        let line = |v: f32| ((v - m[5]) / m[4]) as i32;
        let (top, end) = (line(0.).min(line(p.h as f32)).saturating_sub(1).max(t - 4096).min(t), line(0.).max(line(p.h as f32)).saturating_add(2).min(b + 4096).max(b));
        let size = |o: &One| (o.r - o.l) as usize * (o.b - o.t) as usize;
        let all = (r - l) as usize * (end - top) as usize;
        k.list.retain(|o| o.key != key);
        if all < LEAST || all + k.list.iter().map(size).sum::<usize>() > MOST { return false; }
        k.list.push(One { key, of: Rc::downgrade(p), l, t: top, r, b: end, at: vec![NOT; (end - top) as usize], px: vec![], used: now });
        ON.set(k.list.len());
        false
    })
}
pub fn end() { let _ = ON.try_with(|o| o.set(0)); }
/// Line y from x on, if this is the photo that `begin` was told about. `make` draws a line from the photo itself: from where on, and to where.
pub fn line(p: &Rc<Bmp>, x: i32, y: i32, out: &mut [u32], make: impl FnOnce(i32, &mut [u32])) -> bool {
    let i = ON.get();
    if i == 0 { return false; }
    KEPT.with(|k| {
        let k = &mut *k.borrow_mut();
        let Some(o) = k.list.get_mut(i - 1) else { return false };
        if o.key.b != Rc::as_ptr(p) || y < o.t || y >= o.b || x < o.l || x as i64 + out.len() as i64 > o.r as i64 { return false; }
        let (w, n) = ((o.r - o.l) as usize, (y - o.t) as usize);
        if o.at[n] == NOT {
            let at = o.px.len();
            // (all at once: a photo that is drawn comes from its top to its end)
            if at == 0 { o.px.reserve_exact(w * o.at.len()); }
            o.px.resize(at + w, 0);
            // (that comes here again)
            ON.set(0);
            make(o.l, &mut o.px[at..]);
            ON.set(i);
            o.at[n] = at as u32;
        }
        let at = o.at[n] as usize + (x - o.l) as usize;
        out.copy_from_slice(&o.px[at..at + out.len()]);
        true
    })
}
#[cfg(test)]
mod tests {
    use super::super::geom::{IRect, Matrix};
    use super::super::paint::{Bmp, Fmt, Kind, Shader};
    use std::rc::Rc;
    /// A painter, who has never turned a page, keeps nothing and counts nothing.
    #[test]
    fn not_for_painters() {
        let b = Rc::new(Bmp::new(300, 420, Fmt::Rgba));
        let m = Matrix([1.7, 0., -3.2, 0., 1.9, 4.4, 0., 0., 1.]);
        for _ in 0..4 { assert!(!super::begin(&b, &m.0, [0, 0, 100, 100])); assert_eq!((Rc::weak_count(&b), super::ON.get()), (0, 0)); }
        for _ in 0..4 { super::turn(); super::begin(&b, &m.0, [0, 0, 100, 100]); super::end(); }
        assert_eq!(Rc::weak_count(&b), 1);
        super::rest();
        assert_eq!(Rc::weak_count(&b), 0);
    }
    /// Drawn in parts, picture after picture, and in between it changes: always as if nothing were kept.
    #[test]
    fn as_new() {
        let mut r = 0x1234_5678_9abc_def1u64;
        let mut next = move || { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r };
        let (w, h) = (300, 420);
        let b = Rc::new(Bmp::with(w, h, Fmt::Rgba, (0..w * h * 4).map(|_| next() as u8).collect()));
        let sh = Shader { kind: Kind::Image(b.clone(), 0, 0), local: Matrix::ID, lut: vec![], tile: 0 };
        let mut kept = 0;
        for picture in 0..60 {
            super::turn();
            if picture % 17 == 16 { for v in b.px.borrow_mut().iter_mut().step_by(7) { *v ^= 0x55; } b.dirty(); }
            let m = if picture % 23 > 18 { Matrix::translate(0.3, picture as f32) } else { Matrix([1.7, 0., -3.2, 0., 1.9, 4.4, 0., 0., 1.]) };
            for (t, e) in [(-2, 60), (60, 61), (61, 226)] {
                for (l, n) in [(-3, 180), (20, 90)] {
                    let _look = sh.need(&m, &IRect::new(l, t, l + n, e), true);
                    kept += (super::ON.get() != 0) as i32;
                    for y in t..e {
                        // spans, as in a round one, and the whole line
                        let (x, k) = if y % 3 == 0 { (l + y.rem_euclid(9), n - 20) } else { (l, n) };
                        let (mut p, mut q) = (vec![0u32; k as usize], vec![1u32; k as usize]);
                        sh.row(&m, x, y, true, &mut p);
                        let on = super::ON.replace(0);
                        sh.row(&m, x, y, true, &mut q);
                        super::ON.set(on);
                        assert!(p == q, "line {y} of picture {picture}");
                    }
                }
            }
            if picture == 40 { super::rest(); }
        }
        assert!(kept > 150, "{kept}");
        super::rest();
    }
}
