//! Memory without contents. A picture has an address before it is decoded, and a buffer into which
//! an app turned a picture's colours "holds" them although nothing was written: what would be in
//! there is known, so it is enough to remember that. Only when somebody reads or writes such memory
//! directly it gets contents: nobody may touch its pages, and the fault leads to `fault`.
//!
//! Needs a system that tells about faults; without one (in a browser) `on` says no, and everybody
//! does the work at once.
use crate::h264::{Frame, Shot};
use std::collections::BTreeMap;
use std::rc::Rc;

/// What the host has to offer: address space that nobody may use, and what to do with pieces of it.
pub struct Space { pub lo: usize, pub len: usize, /* may be used, zeros */ pub open: fn(usize, usize), /* contents gone, nobody may use it */ pub close: fn(usize, usize), /* an open piece belongs to the app from now on: what it does not use for a while may be packed */ pub own: fn(usize, usize) }
enum What { Picture(*const Frame), Block(Block) }
struct Part { n: usize, open: bool, what: What }
/// Memory of the app that is big enough to hold a picture
struct Block { size: usize, /* what it would hold, and what is being put there line by line */ old: Option<Lines>, new: Option<Lines> }
/// Lines of a picture as RGBA: from which place of it, how many, and how far apart in the block
#[derive(Clone)]
struct Lines { f: Rc<Shot>, x: usize, y: usize, w: usize, rows: usize, stride: usize, k: [i16; 6] }
struct Ghost { s: Space, parts: BTreeMap<usize, Part>, free: BTreeMap<usize, usize>, top: usize }
static mut G: Option<Ghost> = None;
#[allow(static_mut_refs)]
fn g() -> Option<&'static mut Ghost> { unsafe { G.as_mut() } }
const PAGE: usize = 4096;
fn up(n: usize) -> usize { (n + PAGE - 1) & !(PAGE - 1) }

pub fn provide(s: Space) { let top = s.lo; unsafe { G = Some(Ghost { s, parts: BTreeMap::new(), free: BTreeMap::new(), top }); } }
#[inline] pub fn on() -> bool { g().is_some() }
#[inline] pub fn inside(a: usize) -> bool { g().map_or(false, |g| a.wrapping_sub(g.s.lo) < g.s.len) }

impl Ghost {
    fn find(&mut self, n: usize) -> Option<usize> {
        if let Some((a, l)) = self.free.iter().find(|x| *x.1 >= n).map(|x| (*x.0, *x.1)) { self.free.remove(&a); if l > n { self.free.insert(a + n, l - n); } return Some(a); }
        if self.top + n > self.s.lo + self.s.len { return None; }
        self.top += n;
        Some(self.top - n)
    }
    fn leave(&mut self, a: usize, n: usize) {
        let (mut a, mut n) = (a, n);
        if let Some(l) = self.free.remove(&(a + n)) { n += l; }
        if let Some((b, l)) = self.free.range(..a).next_back().map(|x| (*x.0, *x.1)) { if b + l == a { self.free.remove(&b); a = b; n += l; } }
        if a + n == self.top { self.top = a; } else { self.free.insert(a, n); }
    }
    fn at(&mut self, a: usize) -> Option<(usize, &mut Part)> { self.parts.range_mut(..=a).next_back().filter(|(b, p)| a < **b + p.n).map(|(b, p)| (*b, p)) }
}
/// A place for a picture that is to come; 0 if there is none.
pub fn picture(n: usize, f: *const Frame) -> usize {
    let g = match g() { Some(g) => g, None => return 0 };
    let n = up(n);
    // the page behind it stays empty: vector code reads a little too far
    match g.find(n + PAGE) { Some(a) => { g.parts.insert(a, Part { n: n + PAGE, open: false, what: What::Picture(f) }); a } None => 0 }
}
/// From now on it is memory like any other.
pub fn open(a: usize) { if let Some(g) = g() { let f = g.s.open; if let Some((b, p)) = g.at(a) { if !p.open { p.open = true; f(b, p.n); } } } }
/// It is not needed any more. False if it did not come from here.
pub fn give(a: usize) -> bool {
    let g = match g() { Some(g) if a.wrapping_sub(g.s.lo) < g.s.len => g, _ => return false };
    if let Some(p) = g.parts.remove(&a) { if p.open { (g.s.close)(a, p.n); } g.leave(a, p.n); }
    true
}
/// Somebody touched a page that he may not use. True if he may now.
pub fn fault(a: usize) -> bool { inside(a) && crate::hands::under(|| bring(a)) }
fn bring(a: usize) -> bool {
    let (b, what) = match g().unwrap().at(a) { Some((b, p)) => { /* it has its contents: who has locked a page of it since then knows about that */ if p.open { return false; } (b, match &p.what { What::Picture(f) => Some(*f), What::Block(_) => None }) } None => return false };
    match what { Some(f) => unsafe { (*f).look() }, None => real(b) }
    g().unwrap().at(a).map_or(false, |p| p.1.open)
}
/// Nobody knows about a page in here that somebody touched: another hand may have given it its contents while this one was on its way. True if it can be used.
pub fn there(a: usize) -> bool { crate::hands::many() && inside(a) && crate::hands::under(|| g().unwrap().at(a).is_some_and(|p| p.1.open)) }
/// The system is about to read or write these bytes: it does not ask, so they have to be there.
#[inline] pub fn touch(a: usize, n: usize) { if inside(a) && n > 0 { let mut p = a; while p < a + n { fault(p); match g().unwrap().at(p) { Some((b, x)) => p = b + x.n, None => break } } } }

/// The picture that has a sample at this address, and the number of that sample
pub fn sample(a: usize) -> Option<(Rc<Shot>, usize)> {
    if !inside(a) { return None; }
    let (b, f) = match g()?.at(a)? { (b, Part { what: What::Picture(f), .. }) => (b, *f), _ => return None };
    let s = unsafe { (*f).shot() };
    s.look();
    (s.px.len() > a - b).then(|| (s, a - b))
}

// ---- buffers of the app ----
/// Blocks from here on get a place of their own: that is where whole pictures are.
pub const BIG: usize = 800 << 10;
/// Threads of the app run at the same time (hands.rs): blocks are there from the start then, and nothing is only remembered. What makes a page when it
/// is touched could be asked by two at once, and one of them would see half of it.
static mut CROWD: bool = false;
pub fn crowd(on: bool) {
    if !on { unsafe { CROWD = false; } return; }
    let l: Vec<usize> = g().map_or(vec![], |g| g.parts.iter().filter(|p| !p.1.open && matches!(p.1.what, What::Block(_))).map(|p| *p.0).collect());
    for a in l { real(a); }
    unsafe { CROWD = true; }
}
fn crowded() -> bool { unsafe { CROWD } }
/// n bytes that start at a page and read as zeros until somebody writes to them; 0 if there is no place
pub fn block(n: usize) -> usize {
    let g = match g() { Some(g) => g, None => return 0 };
    match g.find(up(n)) { Some(a) => { g.parts.insert(a, Part { n: up(n), open: false, what: What::Block(Block { size: n, old: None, new: None }) }); if crowded() { own(a); } a } None => 0 }
}
/// It has contents of its own from now on, and whoever packs memory looks after it.
fn own(a: usize) { open(a); if let Some(g) = g() { let f = g.s.own; if let Some((b, p)) = g.at(a) { f(b, p.n); } } }
/// How big is the block that starts here?
pub fn size(a: usize) -> Option<usize> { g()?.parts.get(&a).and_then(|p| match &p.what { What::Block(b) => Some(b.size), _ => None }) }
/// All of the block is zeros from now on. False if this is not all of a block.
pub fn blank(a: usize, n: usize) -> bool {
    if crowded() { return false; }
    let g = match g() { Some(g) => g, None => return false };
    let close = g.s.close;
    // the last one to hold a picture gives its memory back (`give`), and that changes `parts`: not while this part is in use
    let gone = match g.parts.get_mut(&a) { Some(Part { n: l, open, what: What::Block(b) }) if n >= b.size => { if std::mem::take(open) { close(a, *l); } (b.old.take(), b.new.take()) } _ => return false };
    drop(gone);
    true
}
/// Give a block its contents.
fn real(a: usize) {
    let (old, new) = match g().and_then(|g| g.parts.get_mut(&a)) { Some(Part { what: What::Block(b), .. }) => (b.old.take(), b.new.take()), _ => return };
    own(a);
    // what came later lies over what was there before
    for l in old.iter().chain(new.iter()) {
        l.f.look();
        for r in 0..l.rows {
            let y = l.y + r;
            let p = |k: usize| { let (b, st) = l.f.plane(k); let s = (k > 0) as usize; &l.f.px[b + (y >> s) * st + (l.x >> s)..] };
            colours(p(0), p(1), p(2), unsafe { std::slice::from_raw_parts_mut((a + r * l.stride) as *mut u8, l.w * 4) }, &l.k);
        }
    }
}
/// What the loop of libyuv makes of a line, eight pixels at a time: factors for luma, its offset, U to blue, V to red, U and V to green
pub fn colours(y: &[u8], u: &[u8], v: &[u8], o: &mut [u8], k: &[i16; 6]) {
    let [cy, off, cub, cvr, cug, cvg] = *k;
    for (((y, u), v), o) in y.chunks_exact(8).zip(u.chunks_exact(4)).zip(v.chunks_exact(4)).zip(o.chunks_exact_mut(32)) {
        let two = |c: &[u8]| { let s = |k: usize| (c[k] ^ 0x80) as i8 as i16; [s(0), s(0), s(1), s(1), s(2), s(2), s(3), s(3)] };
        let (u, v) = (two(u), two(v));
        let (mut r, mut g, mut b) = ([0u8; 8], [0u8; 8], [0u8; 8]);
        for k in 0..8 {
            let l = (y[k] as i16).wrapping_sub(off).wrapping_mul(cy);
            let fit = |x: i16| (x >> 6).clamp(0, 255) as u8;
            r[k] = fit(v[k].wrapping_mul(cvr).saturating_add(l));
            g[k] = fit(u[k].wrapping_mul(cug).saturating_add(v[k].wrapping_mul(cvg)).saturating_add(l));
            b[k] = fit(u[k].wrapping_mul(cub).saturating_add(l));
        }
        for k in 0..8 { o[k * 4..k * 4 + 4].copy_from_slice(&[r[k], g[k], b[k], 255]); }
    }
}
/// The line that was remembered last: storing it is not necessary.
static mut LAST: (usize, usize) = (0, 0);
#[inline] pub fn stored(o: usize) -> bool { unsafe { o >= LAST.0 && o < LAST.1 } }
/// A line of w pixels is about to be written at `o`; it is made from samples at y, u and v. True if it is enough to remember that.
pub fn line(y: usize, u: usize, v: usize, o: usize, w: usize, k: [i16; 6]) -> bool {
    if crowded() { return false; }
    unsafe { LAST = (0, 0); }
    if !inside(o) || !inside(y) || w & 7 != 0 { return false; }
    let (b, f) = match g().unwrap().at(y) { Some((b, Part { what: What::Picture(f), .. })) => (b, unsafe { &**f }), _ => return false };
    let ((_, st), (pu, sc), (pv, _)) = (f.plane(0), f.plane(1), f.plane(2));
    let (x, r) = ((y - b) % st, (y - b) / st);
    if r >= f.h || x + w > st || x & 1 != 0 || u != b + pu + r / 2 * sc + x / 2 || v != b + pv + r / 2 * sc + x / 2 { return false; }
    let ok = put(o, f, x, r, w, k);
    if ok { unsafe { LAST = (o, o + w * 4); } }
    ok
}
fn put(o: usize, f: &Frame, x: usize, r: usize, w: usize, k: [i16; 6]) -> bool {
    // pictures that nobody holds any more go at the end, as in `blank`
    let mut gone = [None, None];
    let g = g().unwrap();
    let close = g.s.close;
    let (a, p) = match g.at(o) { Some(x) => x, None => return false };
    let Part { n, open, what: What::Block(b) } = p else { return false };
    let d = o - a;
    if o + w * 4 > a + b.size { return false; }
    if d == 0 { gone[0] = b.new.replace(Lines { f: f.shot(), x, y: r, w, rows: 1, stride: w * 4, k }); } else {
        let l = b.new.as_mut().filter(|l| std::ptr::eq(l.f.frame(), f) && (l.x, l.w, l.k, l.y + l.rows) == (x, w, k, r));
        match l {
            // the second line tells how far apart they are
            Some(l) if l.rows == 1 && d >= w * 4 || d == l.rows * l.stride => { if l.rows == 1 { l.stride = d; } l.rows += 1; }
            // something else is going on here
            _ => { if *open { gone[0] = b.new.take(); } else { real(a); } return false; }
        }
    }
    let l = b.new.as_ref().unwrap();
    // no other line has room behind this one, and nothing was written between them: that is all there is in this block
    if (l.rows + 1) * l.stride > b.size && (l.stride == w * 4 || !*open) { gone[1] = std::mem::replace(&mut b.old, b.new.take()); if std::mem::take(open) { close(a, *n); } }
    !*open
}
/// memcpy of lines that are only remembered: true if the other block remembers them now.
pub fn copy(d: usize, s: usize, n: usize) -> bool {
    if !inside(s) || !inside(d) { return false; }
    let g = g().unwrap();
    let (l, first) = match g.at(s) { Some((a, Part { open: false, what: What::Block(Block { old: Some(l), new: None, .. }), .. })) => (l.clone(), s - a), _ => return false };
    if first % l.stride != 0 || n % l.stride != 0 && n != l.w * 4 { return false; }
    let (first, rows) = (first / l.stride, n.div_ceil(l.stride));
    if first + rows > l.rows { return false; }
    // memory that has contents is better off without them if all of it is replaced
    let (a, all, open) = match g.at(d) { Some((a, Part { open, what: What::Block(b), .. })) => (a, a == d && n >= b.size, *open), _ => return false };
    if open && !(all && blank(a, n)) { return false; }
    (0..rows).all(|r| put(d + r * l.stride, l.f.frame(), l.x, l.y + first + r, l.w, l.k))
}
/// The picture that all of this block shows
pub fn whole(a: usize) -> Option<Rc<Shot>> {
    match &g()?.parts.get(&a)? { Part { open: false, what: What::Block(Block { old: Some(l), new: None, .. }), .. } if [l.x, l.y, l.w, l.rows] == l.f.crop => Some(l.f.clone()), _ => None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    /// What was closed: from where, how many bytes
    static CLOSED: Mutex<Vec<(usize, usize)>> = Mutex::new(vec![]);
    /// In a process of its own: from `provide` on there are ghosts for everybody.
    #[test]
    fn alone() {
        let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["ghost::tests::last_holder", "--exact", "--ignored", "--nocapture"]).output().unwrap();
        assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("1 passed"), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
    /// A block is the last one that holds a picture and gets the next one: that takes a part out of the list in the middle of it.
    #[test]
    #[ignore]
    fn last_holder() {
        let v = Box::leak(vec![0u8; 16 << 20].into_boxed_slice());
        provide(Space { lo: up(v.as_ptr() as usize), len: 15 << 20, open: |_, _| {}, close: |a, n| CLOSED.lock().unwrap().push((a, n)), own: |_, _| {} });
        let (w, h) = (64, 32);
        let new = |c: u8| Shot::made(w, h, [0, 0, w, h], move |p, x, y| c + (p + x + y) as u8);
        let (a, b) = (new(1), new(9));
        let to = block(w * h * 4);
        let near = block(w * h * 4 + 5 * PAGE);
        open(near);
        let draw = |s: &Shot, rows: usize| (0..rows).all(|r| { let y = s.frame().at(); let p = |k: usize| y + s.frame().plane(k).0 + r / 2 * s.frame().plane(k).1; line(y + r * w, p(1), p(2), to + r * w * 4, w, [1; 6]) });
        let state = |x: usize| { let p = &g().unwrap().parts[&x]; (p.open, p.n) };
        // all of the first, whose player lets go of it; then all of the second
        assert!(draw(&a, h));
        let at = a.frame().at();
        drop(a);
        assert!(g().unwrap().parts.contains_key(&at));
        assert!(draw(&b, h));
        assert!(!g().unwrap().parts.contains_key(&at));
        assert_eq!((state(to), state(near)), ((false, up(w * h * 4)), (true, up(w * h * 4 + 5 * PAGE))));
        assert!(whole(to).is_some_and(|s| std::ptr::eq(s.frame(), b.frame())));
        // half of a third one is given up for the start of a fourth, and the end of that by zeros
        let (c, d) = (new(20), new(30));
        assert!(draw(&c, h / 2));
        drop(c);
        assert!(draw(&d, h / 2));
        drop((b, d));
        assert!(blank(to, w * h * 4));
        assert_eq!((state(to), state(near)), ((false, up(w * h * 4)), (true, up(w * h * 4 + 5 * PAGE))));
        assert_eq!(g().unwrap().parts.len(), 2);
        assert!(CLOSED.lock().unwrap().iter().all(|c| c.0 != to && c.0 != near));
    }
}
