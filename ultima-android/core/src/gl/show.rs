//! Finished recordings and how they become pixels: all at once into memory, or a band of lines at a time on the screen.
use super::exec::*;
use super::pool::{self, Pool};
use super::raster::*;
use super::tex::*;
use crate::h264::Shot;
use std::cell::RefCell;
use std::rc::Rc;

/// The threads and what each of them needs. There while somebody draws.
struct Crew { pool: Rc<Pool>, sc: Vec<Scratch> }
thread_local! { static CREW: RefCell<Option<Crew>> = const { RefCell::new(None) }; }
/// Time that went into drawing tiles, in ns of all threads, and how many tiles that were
pub static NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static TILES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Nobody draws any more: threads and their memory go.
pub fn leave() { CREW.with(|c| c.borrow_mut().take()); }
struct Share<'a>(&'a Pass, *mut Scratch, &'a [Option<Out>], Option<Out>, Option<Out>, &'a [u32]);
unsafe impl Sync for Share<'_> {}
/// Draw some tiles of a pass.
pub fn tiles(p: &Pass, which: &[u32], col: &[Option<Out>], z: Option<Out>, st: Option<Out>) -> Vec<u64> {
    CREW.with(|c| {
        let mut c = c.borrow_mut();
        let c = c.get_or_insert_with(|| Crew { pool: pool::shared(), sc: vec![] });
        while c.sc.len() <= c.pool.helpers() { c.sc.push(Scratch::new()); }
        for s in &mut c.sc { s.fit(p); }
        let sh = Share(p, c.sc.as_mut_ptr(), col, z, st, which);
        let sh = &sh;
        let t0 = now();
        c.pool.run(which.len(), &move |i, who| unsafe { let Share(p, sc, col, z, st, which) = sh; tile(p, which[i] as usize, &mut *sc.add(who), col, z.as_ref(), st.as_ref()) });
        NS.fetch_add(now() - t0, std::sync::atomic::Ordering::Relaxed);
        TILES.fetch_add(which.len() as u64, std::sync::atomic::Ordering::Relaxed);
        let mut n = vec![0; p.counts];
        for s in &c.sc { for (a, b) in n.iter_mut().zip(&s.count) { *a += b; } }
        n
    })
}
#[cfg(not(target_arch = "wasm32"))]
pub fn now() -> u64 { thread_local! { static T: std::time::Instant = std::time::Instant::now(); } T.with(|t| t.elapsed().as_nanos() as u64) }
#[cfg(target_arch = "wasm32")]
pub fn now() -> u64 { 0 }

/// A picture for the screen that is not drawn yet. `solid`: whatever its alpha says, nothing shines through
pub struct Frame { pub pass: Pass, pub solid: std::cell::Cell<bool>, /* pairs of rows of tiles that somebody asked for: number, pixels; the last used one at the end */ rows: RefCell<Vec<(i32, Vec<u32>)>>, all: RefCell<Option<Rc<Vec<u32>>>>, /* it is on the graphics card */ far: Option<Rc<super::host::Shot>> }
/// So many rows of tiles are kept: a band of the compositor touches three.
const ROWS: usize = 4;
/// And so many are drawn together
const PAIR: i32 = 2;
impl Frame {
    pub fn new(pass: Pass) -> Frame { Frame { pass, solid: Default::default(), rows: Default::default(), all: Default::default(), far: None } }
    pub fn far(s: Rc<super::host::Shot>) -> Frame { let mut f = Frame::new(Pass::new(s.w, s.h, true, vec![Buf::new(F::Rgba8)], None, None)); f.far = Some(s); f }
    /// It is on the graphics card, and nothing shines through
    pub fn distant(&self, any: bool) -> Option<&super::host::Shot> { self.far.as_deref().filter(|_| any || self.solid.get()) }
    pub fn w(&self) -> i32 { self.pass.w }
    pub fn h(&self) -> i32 { self.pass.h }
    /// Lines and columns in `r`; `p` is where line 0, column 0 would be.
    pub fn paint(&self, r: [i32; 4], p: *mut u8, stride: isize, f: super::tex::F) {
        let r = [r[0].max(0), r[1].max(0), r[2].min(self.pass.w), r[3].min(self.pass.h)];
        if r[0] >= r[2] || r[1] >= r[3] { return; }
        if let Some(s) = &self.far { return s.paint(r, p, stride, f, self.solid.get()); }
        let t = T as i32;
        let which: Vec<u32> = (r[1] / t..(r[3] + t - 1) / t).flat_map(|y| (r[0] / t..(r[2] + t - 1) / t).map(move |x| (y as usize * self.pass.tw + x as usize) as u32)).collect();
        tiles(&self.pass, &which, &[Some(Out { p, stride, f, r })], None, None);
        if self.solid.get() && f == super::tex::F::Rgba8 && self.pass.bufs[0].f.alpha() { for y in r[1]..r[3] { let l = unsafe { std::slice::from_raw_parts_mut(p.offset(y as isize * stride + r[0] as isize * 4) as *mut u32, (r[2] - r[0]) as usize) }; for v in l { *v |= 0xff00_0000; } } }
    }
    /// One line. Those around it are kept for the next question.
    pub fn line<X>(&self, y: i32, f: impl FnOnce(&[u32]) -> X) -> X {
        let (w, t, y) = (self.pass.w as usize, T as i32, y.clamp(0, self.pass.h - 1));
        if let Some(a) = &*self.all.borrow() { return f(&a[y as usize * w..(y as usize + 1) * w]); }
        if let Some(s) = &self.far { return s.line(y, self.solid.get(), f); }
        let mut rows = self.rows.borrow_mut();
        // two rows in one piece are one job: to wake the helpers takes as long as some tiles
        let deep = t * PAIR;
        let k = y / deep;
        let at = match rows.iter().position(|r| r.0 == k) { Some(i) => i, None => {
            let mut px = if rows.len() * PAIR as usize >= ROWS { rows.remove(0).1 } else { vec![] };
            px.resize(w * (PAIR.min(self.pass.th as i32) * t) as usize, 0);
            let y0 = k * deep;
            self.paint([0, y0, self.pass.w, y0 + deep], (px.as_mut_ptr() as *mut u8).wrapping_offset(-(y0 as isize) * w as isize * 4), w as isize * 4, super::tex::F::Rgba8);
            rows.push((k, px));
            rows.len() - 1
        } };
        if at + 1 != rows.len() { let r = rows.remove(at); rows.push(r); }
        let o = (y - k * deep) as usize * w;
        f(&rows.last().unwrap().1[o..o + w])
    }
    /// All of its pixels, for whoever looks at them in any order. From then on they stay.
    pub fn whole(&self) -> Rc<Vec<u32>> {
        let mut a = self.all.borrow_mut();
        if a.is_none() { let w = self.pass.w as usize; let mut px = vec![0u32; w * self.pass.h as usize]; self.paint([0, 0, self.pass.w, self.pass.h], px.as_mut_ptr() as *mut u8, w as isize * 4, super::tex::F::Rgba8); *a = Some(Rc::new(px)); self.rows.borrow_mut().clear(); }
        a.as_ref().unwrap().clone()
    }
    /// Is this picture nothing but an upright rectangle that a shader fills, without anything below it? Then the draw call, and
    /// where its corners are in pictures whose places come from these values of its vertices: left, top, right and bottom, 0 to 1.
    fn upright(&self, of: impl Fn(&Draw) -> Option<Vec<(u16, u16)>>) -> Option<(&Draw, Vec<[f32; 4]>)> {
        let p = &self.pass;
        let no = |q: &Prim| q.draw();
        let n = p.prims.len();
        let di = no(p.prims.last()?);
        let d = &p.draws[di];
        if n < 2 || no(&p.prims[n - 2]) != di || n > 2 && no(&p.prims[n - 3]) == di || d.wipe.is_some() || d.stencil.is_some() || d.query.is_some() || p.bufs.len() != 1 || d.ztest.is_some_and(|f| f != 7) { return None; }
        if d.clip[0] > 0 || d.clip[1] > 0 || d.clip[2] < p.w || d.clip[3] < p.h { return None; }
        // new colours take the place of old ones: also by their alpha, which is one
        let m = &d.mix[0];
        if m.mask & 7 != 7 || m.on && !(m.eq[0] == 0 && matches!(m.c[0], 1 | 4) && matches!(m.c[1], 0 | 5)) { return None; }
        let uv = of(d)?;
        let v: Vec<&[u32]> = p.prims[n - 2..].iter().flat_map(|q| q.v).map(|v| &p.vtx[v as usize..v as usize + HEAD + d.frag.nv]).collect();
        let g = |k: usize, i: usize| f32::from_bits(v[k][i]);
        // two halves that share a diagonal
        let xy = |k: usize| (v[k][0] as i32, v[k][1] as i32);
        let (x0, x1) = ((0..6).map(|k| xy(k).0).min()?, (0..6).map(|k| xy(k).0).max()?);
        let (y0, y1) = ((0..6).map(|k| xy(k).1).min()?, (0..6).map(|k| xy(k).1).max()?);
        if x0 > 128 || y0 > 128 || x1 < p.w * 256 - 128 || y1 < p.h * 256 - 128 { return None; }
        let mut at = [0usize; 4];
        let mut seen = [0u8; 2];
        for k in 0..6 {
            let (x, y) = xy(k);
            if x != x0 && x != x1 || y != y0 && y != y1 || g(k, 3) != g(0, 3) { return None; }
            let c = (x == x1) as usize | ((y == y1) as usize) << 1;
            seen[k / 3] |= 1 << c;
            at[c] = k;
        }
        if seen[0].count_ones() != 3 || seen[1].count_ones() != 3 || !matches!(seen[0] & seen[1], 0b1001 | 0b0110) { return None; }
        let same = |a: f32, b: f32| (a - b).abs() < 1e-4;
        // the rectangle may be bigger than the picture
        let cut = |a: f32, b: f32, p0: i32, p1: i32, n: i32| { let k = (b - a) / (p1 - p0) as f32; (a + k * -p0 as f32, a + k * (n * 256 - p0) as f32) };
        let r = uv.into_iter().map(|(u, w)| {
            let c = at.map(|k| (g(k, HEAD + u as usize), g(k, HEAD + w as usize)));
            if !(same(c[0].0, c[2].0) && same(c[1].0, c[3].0) && same(c[0].1, c[1].1) && same(c[2].1, c[3].1)) { return None; }
            let ((l, r), (t, b)) = (cut(c[0].0, c[1].0, x0, x1, p.w), cut(c[0].1, c[2].1, y0, y1, p.h));
            (l > -0.01 && r < 1.01 && l < r && t > -0.01 && b < 1.01 && t < b).then_some([l, t, r, b])
        }).collect::<Option<Vec<_>>>()?;
        Some((d, r))
    }
    fn shared(&self, d: &Draw, k: u16) -> f32 { f32::from_bits(self.pass.shared[d.shared + (k & !SHARED) as usize]) }
    /// The texture that covers all of this picture, unchanged and the right way up, if there is one, and which part of it.
    /// Players and their filters put videos on the screen like that.
    pub fn only(&self) -> Option<(&Snap, [f32; 4])> {
        let (d, r) = self.upright(|d| {
            let q = d.frag.quick.as_ref()?;
            for i in 0..4 {
                let (sh, ad) = (self.shared(d, q.sh[i]), self.shared(d, q.ad[i]));
                if q.vy[i] != NOWHERE || if i < 3 { q.t[i] as usize != i || sh != 1. || ad != 0. } else { (sh + ad - 1.).abs() > 0.002 } { return None; }
            }
            Some(vec![(q.u, q.v)])
        })?;
        let t = &**d.tex.get(d.frag.quick.as_ref()?.samp as usize)?;
        (t.swz.is_none() && (t.opaque || t.yuv.is_some())).then_some((t, r[0]))
    }
    /// The same for a picture whose three planes are textures of their own, which the shader makes colours of: the picture,
    /// the part of it, and what its colours mean (full range, BT.709).
    pub fn planes(&self) -> Option<(Rc<Shot>, [usize; 4], bool, bool)> {
        let (d, r) = self.upright(|d| { let t = d.frag.three?; t.iter().all(|t| d.tex.get(t.0 as usize).is_some_and(|t| t.n > 0 && t.hold.first().is_some_and(|l| matches!(l.px, Bytes::Lent(..))))).then(|| t.iter().map(|t| (t.1, t.2)).collect()) })?;
        let t = d.frag.three?;
        let mut order = [usize::MAX; 3];
        let mut part = [[0f32; 4]; 3];
        let mut shot: Option<Rc<Shot>> = None;
        for (i, (t, r)) in t.iter().zip(&r).enumerate() {
            let l = &d.tex[t.0 as usize].hold[0];
            let Bytes::Lent(s, at, _) = &l.px else { return None };
            if shot.as_ref().is_some_and(|o| !std::ptr::eq(o.frame(), s.frame())) || d.tex[t.0 as usize].swz.is_some() { return None; }
            shot.get_or_insert_with(|| s.clone());
            let k = s.which(*at)?;
            let (from, st) = s.plane(k);
            let (x, y) = (((at - from) % st) as f32, ((at - from) / st) as f32);
            order[k] = i;
            // in samples of brightness
            part[k] = [x + r[0] * l.w as f32, y + r[1] * l.h as f32, x + r[2] * l.w as f32, y + r[3] * l.h as f32].map(|v| if k > 0 { v * 2. } else { v });
        }
        if order.contains(&usize::MAX) || (0..4).any(|i| (part[0][i] - part[1][i]).abs() > 3. || (part[0][i] - part[2][i]).abs() > 3.) { return None; }
        let (full, wide) = self.meaning(d, order.map(|i| t[i].0))?;
        let [l, tp, r, b] = part[0].map(|v| (v + 0.5).max(0.) as usize);
        (r > l + 16 && b > tp + 16).then(|| (shot.unwrap(), [l, tp, r - l, b - tp], full, wide))
    }
    /// Which colours does this shader make of brightness and the two differences? `at`: which pictures it reads them from
    fn meaning(&self, d: &Draw, at: [u16; 3]) -> Option<(bool, bool)> {
        const TRY: [[u8; 16]; 3] = [[16, 235, 126, 81, 145, 41, 210, 106, 170, 60, 180, 90, 150, 100, 200, 120], [128, 128, 128, 90, 54, 240, 16, 202, 166, 100, 128, 160, 90, 140, 110, 180], [128, 128, 128, 240, 34, 110, 146, 222, 16, 128, 170, 90, 150, 100, 140, 70]];
        let code = &d.frag.code;
        let mut got = [[0f32; 3]; 16];
        for half in 0..2 {
            // pictures of eight samples side by side, each of which one lane looks at
            let mut tex: Vec<Snap> = d.tex.iter().map(|_| Snap::black()).collect();
            for k in 0..3 {
                let mut l = Level::new(F::L8, 8, 1, 1);
                l.px[..8].copy_from_slice(&TRY[k][half * 8..half * 8 + 8]);
                let s = tex.get_mut(at[k] as usize)?;
                s.f = d.tex[at[k] as usize].f;
                s.smp = Samp { min: false, mag: false, mip: 0, wrap: [Wrap::Clamp; 3], ..Default::default() };
                s.lv = vec![Lv { p: l.px.as_ptr(), w: 8, h: 1, d: 1, row: 8, slice: 8 }];
                s.n = 1;
                s.hold = vec![Rc::new(l)];
            }
            let at: Vec<*const Snap> = tex.iter().map(|t| t as *const Snap).collect();
            let mut regs = vec![ZERO; code.nreg.max(1) * STRIDE];
            for (_, r) in &d.frag.inp { regs[*r as usize * STRIDE] = W(std::array::from_fn(|k| ((k as f32 + 0.5) / 8.).to_bits())); }
            let sh: Vec<W> = (0..code.nsh.max(1)).map(|k| W([self.pass.shared.get(d.shared + k).copied().unwrap_or(0); 8])).collect();
            let mut live = W([!0; 8]);
            let env = Env { uni: d.uni.as_ref().map_or(&[], |u| &u[..]), blk: &[], tex: &at, up: 1. };
            unsafe { run(&code.run, &code.tx, regs.as_mut_ptr(), sh.as_ptr(), 1, STRIDE, 0, &mut live, &env, &mut Blocks::new()); }
            let (_, out) = d.frag.col.first()?;
            for k in 0..8 { for c in 0..3 { let r = out[c]; if r == NOWHERE { return None; } got[half * 8 + k][c] = f32::from_bits(if r & SHARED != 0 { sh[(r & !SHARED) as usize] } else { regs[r as usize * STRIDE] }.0[k]).clamp(0., 1.); } }
        }
        [(false, true), (false, false), (true, true), (true, false)].into_iter().find(|(full, wide)| {
            let c = crate::gfx::paint::Yuv::kind(*full, *wide);
            (0..16).all(|k| { let p = c.rgb(TRY[0][k] as i32, TRY[1][k] as i32, TRY[2][k] as i32); (0..3).all(|i| (got[k][i] - (p >> (i * 8) & 255) as f32 / 255.).abs() < 0.022) })
        })
    }
    /// The screen has it: what was kept for the lines can go.
    pub fn rest(&self) { *self.rows.borrow_mut() = vec![]; if let Some(s) = &self.far { s.rest(); } }
}
/// Draw a whole pass into memory.
pub fn all(p: &Pass, col: &[Option<Out>], z: Option<Out>, st: Option<Out>) -> Vec<u64> { let which: Vec<u32> = (0..(p.tw * p.th) as u32).collect(); tiles(p, &which, col, z, st) }
