//! What stands before the pictures: sequence and picture parameter sets, and the headers of slices.
use super::tables::*;
use super::Weight;

/// Bits of a unit without its escape bytes
pub struct Bits(crate::h264::entropy::Bits);
impl Bits {
    pub fn new(d: &[u8]) -> Bits { Bits(crate::h264::entropy::Bits::new(d)) }
    /// Samples that are written as they are
    pub fn plain(d: Vec<u8>) -> Bits { Bits(crate::h264::entropy::Bits::plain(d)) }
    pub fn u(&mut self, n: u32) -> u32 { self.0.u(n) }
    pub fn skip(&mut self, n: u32) { self.0.skip(n) }
    pub fn flag(&mut self) -> bool { self.0.u(1) != 0 }
    pub fn ue(&mut self) -> u32 { self.0.ue() }
    pub fn se(&mut self) -> i32 { self.0.se() }
    /// The bytes from the next whole one on
    pub fn rest(self) -> Option<(Vec<u8>, usize)> { self.0.rest() }
}
/// Bits that a number below `n` takes
pub fn bits_for(n: usize) -> u32 { n.max(1).next_power_of_two().trailing_zeros() }

/// Factors for the quantiser: [size][intra Y, U, V, inter Y, U, V], 8x8 or 4x4 of them line by line, and the first one of the big blocks
#[derive(Clone)]
pub struct Lists(pub [[([u8; 64], u8); 6]; 4]);
/// Short-term references, nearest first: earlier and later pictures, how far away, and if this one uses them
#[derive(Clone, Default)]
pub struct Rps { pub d: [Vec<(i32, bool)>; 2] }
#[derive(Default)]
pub struct Sps {
    pub w: usize, pub h: usize, pub crop: [usize; 4], pub layers: usize, pub poc_bits: u32, pub reorder: usize,
    /// logarithms of sizes: smallest coding block, coding tree unit, smallest and biggest transform; how often a transform is divided, inter and intra
    pub cb: u32, pub ctb: u32, pub tb: u32, pub tb_max: u32, pub depth: [u32; 2],
    pub lists: Option<Box<Lists>>, pub amp: bool, pub sao: bool, /* bits of luma and chroma, smallest and biggest size, are they filtered */ pub pcm: Option<(u32, u32, u32, u32, bool)>,
    pub rps: Vec<Rps>, pub long: Option<Vec<(i32, bool)>>, pub tmvp: bool, pub strong: bool, pub full: bool, pub bt709: bool,
}
#[derive(Default)]
pub struct Pps {
    pub sps: usize, pub dependent: bool, shown: bool, more: u32, pub hide: bool, init: bool, nref: [usize; 2], qp: i32, pub constrained: bool, pub tskip: bool, /* depth of the groups of blocks that say something about the quantiser */ pub delta: Option<u32>,
    pub cqp: [i32; 2], cqps: bool, weighted: [bool; 2], pub bypass: bool, pub tiles: bool, pub sync: bool, cols: Vec<usize>, rows: Vec<usize>, uniform: bool, pub across_tiles: bool, across: bool,
    over: bool, off: bool, beta: i32, tc: i32, pub lists: Option<Box<Lists>>, order: bool, pub merge: u32, pub extra: bool,
}
/// Where the units are: number in the order of the stream -> of the lines and back, and tile of each one (in the order of the stream)
#[derive(Default)]
pub struct Layout { pub rs: Vec<u32>, pub ts: Vec<u32>, pub tile: Vec<u16>, pub cols: usize, /* rows of units in the tallest tile */ pub tall: usize, /* first column of the tile of each column */ pub left: Vec<u16> }
impl Layout {
    pub fn new(s: &Sps, p: &Pps) -> Option<Layout> {
        let (w, h) = (s.w.div_ceil(1 << s.ctb), s.h.div_ceil(1 << s.ctb));
        let cut = |n: usize, v: &[usize]| -> Option<Vec<usize>> {
            // the first column of each tile, and the end
            let k = v.len() + 1;
            if k > n { return None; }
            let mut o = vec![0];
            if p.uniform { for i in 1..=k { o.push(i * n / k); } } else { for x in v { o.push(o.last()? + x); } if *o.last()? >= n { return None; } o.push(n); }
            Some(o)
        };
        let (x, y) = (cut(w, &p.cols)?, cut(h, &p.rows)?);
        let mut l = Layout { ts: vec![0; w * h], cols: x.len() - 1, tall: y.windows(2).map(|a| a[1] - a[0]).max()?, ..Default::default() };
        for a in x.windows(2) { for _ in a[0]..a[1] { l.left.push(a[0] as u16); } }
        for b in y.windows(2) { for a in x.windows(2) {
            let t = l.tile.last().map_or(0, |t| t + 1);
            for r in b[0]..b[1] { for c in a[0]..a[1] { l.ts[r * w + c] = l.rs.len() as u32; l.rs.push((r * w + c) as u32); l.tile.push(t); } }
        } }
        Some(l)
    }
}
/// The header of a slice
#[derive(Default, Clone)]
pub struct Head {
    /// 0 B, 1 P, 2 I; is it shown at all
    pub kind: u8, pub shown: bool, pub lsb: i32, pub rps: Rps, /* number in time or its last bits, how many times that has overflowed, used */ pub long: Vec<(i32, Option<i32>, bool)>,
    pub tmvp: bool, pub sao: [bool; 2], pub nref: [usize; 2], pub order: [Option<Vec<u8>>; 2], pub mvd0: bool, pub table: usize, /* list and place of the picture with the motion */ pub col: (bool, usize),
    pub log: [u32; 2], pub weighted: bool, pub(super) wt: [Vec<Weight>; 2], pub merge: usize, pub qp: i32, pub cqp: [i32; 2], pub off: bool, pub beta: i32, pub tc: i32, pub across: bool,
}

/// Profile and level, which nobody asks for; what does not fit shows later.
fn profile(b: &mut Bits, layers: usize) {
    b.skip(88 + 8);
    let l: Vec<(bool, bool)> = (1..layers).map(|_| (b.flag(), b.flag())).collect();
    if layers > 1 { for _ in layers - 1..8 { b.u(2); } }
    for (p, l) in l { if p { b.skip(88); } if l { b.skip(8); } }
}
fn lists(b: &mut Bits) -> Option<Box<Lists>> {
    let mut l = Lists::usual();
    for s in 0..4 {
        for m in (0..6).step_by(if s == 3 { 3 } else { 1 }) {
            if !b.flag() {
                let d = b.ue() as usize * if s == 3 { 3 } else { 1 };
                l.0[s][m] = if d == 0 { Lists::usual().0[s][m] } else { l.0[s][m.checked_sub(d)?] };
            } else {
                let mut next = 8;
                if s > 1 { next = b.se().wrapping_add(8) & 255; l.0[s][m].1 = next as u8; }
                for i in 0..if s == 0 { 16 } else { 64 } {
                    next = next.wrapping_add(b.se()) & 255;
                    let (x, y) = if s == 0 { DIAG4[i] } else { DIAG8[i] };
                    l.0[s][m].0[if s == 0 { y * 4 + x } else { y * 8 + x } as usize] = next as u8;
                }
            }
        }
    }
    // (32x32 has no chroma here)
    Some(Box::new(l))
}
impl Lists {
    fn usual() -> Lists {
        Lists(std::array::from_fn(|s| std::array::from_fn(|m| {
            let mut t = [16; 64];
            if s > 0 { for i in 0..64 { let (x, y) = DIAG8[i]; t[(y * 8 + x) as usize] = if m < 3 { LIST_INTRA[i] } else { LIST_INTER[i] }; } }
            (t, 16)
        })))
    }
}
fn rps(b: &mut Bits, i: usize, all: &[Rps], slice: bool) -> Option<Rps> {
    let mut r = Rps::default();
    if i > 0 && b.flag() {
        // like another one, with everything a little earlier or later
        let k = if slice { b.ue() as usize + 1 } else { 1 };
        let (sign, d) = (b.flag(), b.ue().min(1 << 16) as i32 + 1);
        if d > 1 << 15 { return None; }
        let d = if sign { -d } else { d };
        let from = all.get(i.checked_sub(k)?)?;
        let old: Vec<i32> = from.d[0].iter().chain(&from.d[1]).map(|x| x.0).chain([0]).collect();
        let mut l: Vec<(i32, bool)> = vec![];
        for o in old { let used = b.flag(); if used || b.flag() { l.push((o + d, used)); } }
        l.sort_by_key(|x| x.0);
        r.d[0] = l.iter().rev().filter(|x| x.0 < 0).copied().collect();
        r.d[1] = l.iter().filter(|x| x.0 > 0).copied().collect();
    } else {
        let n = [b.ue() as usize, b.ue() as usize];
        if n[0] > 16 || n[1] > 16 { return None; }
        for s in 0..2 { let mut at = 0; for _ in 0..n[s] { let d = b.ue().min(1 << 16) as i32 + 1; if d > 1 << 15 { return None; } at += if s == 0 { -d } else { d }; r.d[s].push((at, b.flag())); } }
    }
    if r.d[0].len() + r.d[1].len() > 16 { return None; }
    Some(r)
}
fn hrd(b: &mut Bits, layers: usize) {
    let (n, v) = (b.flag(), b.flag());
    let mut sub = false;
    if n || v { sub = b.flag(); if sub { b.u(19); } b.u(8); if sub { b.u(4); } b.u(15); }
    for _ in 0..layers {
        let fixed = b.flag() || b.flag();
        let mut low = false;
        if fixed { b.ue(); } else { low = b.flag(); }
        let k = if low { 1 } else { b.ue().min(31) + 1 };
        for _ in 0..(n as u32 + v as u32) * k { b.ue(); b.ue(); if sub { b.ue(); b.ue(); } b.u(1); }
    }
}
pub fn sps(b: &mut Bits) -> Option<(usize, Sps)> {
    b.u(4);
    let mut s = Sps { layers: b.u(3) as usize + 1, ..Default::default() };
    if s.layers > 7 { return None; }
    b.u(1);
    profile(b, s.layers);
    let id = b.ue() as usize;
    if id > 15 || b.ue() != 1 { return None; } // 4:2:0
    (s.w, s.h) = (b.ue() as usize, b.ue() as usize);
    let mut c = [0; 4];
    if b.flag() { for v in &mut c { *v = b.ue() as usize; } }
    if b.ue() != 0 || b.ue() != 0 { return None; } // 8 bits
    s.poc_bits = b.ue() + 4;
    if s.poc_bits > 16 { return None; }
    let every = b.flag();
    for _ in if every { 0 } else { s.layers - 1 }..s.layers { b.ue(); s.reorder = b.ue().min(16) as usize; b.ue(); }
    s.cb = b.ue().min(9) + 3;
    s.ctb = s.cb + b.ue().min(9);
    s.tb = b.ue().min(9) + 2;
    s.tb_max = s.tb + b.ue().min(9);
    if s.ctb > 6 || s.ctb < 4 || s.tb_max > 5 || s.tb >= s.cb || s.tb_max > s.ctb { return None; }
    if s.w == 0 || s.h == 0 || s.w > 8192 || s.h > 8192 || (s.w | s.h) & ((1 << s.cb) - 1) != 0 { return None; }
    s.depth = [b.ue().min(4), b.ue().min(4)];
    if b.flag() { s.lists = Some(if b.flag() { lists(b)? } else { Box::new(Lists::usual()) }); }
    s.amp = b.flag();
    s.sao = b.flag();
    if b.flag() {
        let (l, c) = (b.u(4) + 1, b.u(4) + 1);
        let lo = b.ue().min(9) + 3;
        let hi = lo + b.ue().min(9);
        if l > 8 || c > 8 || hi > 5 { return None; }
        s.pcm = Some((l, c, lo, hi, !b.flag()));
    }
    let n = b.ue() as usize;
    if n > 64 { return None; }
    for i in 0..n { let r = rps(b, i, &s.rps, false)?; s.rps.push(r); }
    if b.flag() { let n = b.ue(); if n > 32 { return None; } s.long = Some((0..n).map(|_| (b.u(s.poc_bits) as i32, b.flag())).collect()); }
    s.tmvp = b.flag();
    s.strong = b.flag();
    s.bt709 = crate::video::wide(s.w, s.h);
    if b.flag() {
        if b.flag() && b.u(8) == 255 { b.u(32); }
        if b.flag() { b.u(1); }
        if b.flag() { b.u(3); s.full = b.flag(); if b.flag() { b.u(16); match b.u(8) { 1 => s.bt709 = true, 2 => {} _ => s.bt709 = false } } }
        if b.flag() { b.ue(); b.ue(); }
        b.u(3);
        // a window for the display; it lies in the other one, and nobody follows it
        if b.flag() { for _ in 0..4 { b.ue(); } }
        if b.flag() { b.u(32); b.u(32); if b.flag() { b.ue(); } if b.flag() { hrd(b, s.layers); } }
        if b.flag() { b.u(3); for _ in 0..5 { b.ue(); } }
    }
    // the first of the extensions: tools of other profiles. The others change nothing here.
    if b.flag() && b.flag() { b.u(7); if b.u(9) != 0 { return None; } }
    let [l, r, t, u] = c.map(|v| v.min(8192) * 2);
    if l + r >= s.w || t + u >= s.h { return None; }
    s.crop = [l, t, s.w - l - r, s.h - t - u];
    Some((id, s))
}
pub fn pps(b: &mut Bits) -> Option<(usize, Pps)> {
    let id = b.ue() as usize;
    let mut p = Pps { sps: b.ue() as usize, ..Default::default() };
    if id > 63 || p.sps > 15 { return None; }
    p.dependent = b.flag();
    p.shown = b.flag();
    p.more = b.u(3);
    p.hide = b.flag();
    p.init = b.flag();
    p.nref = [b.ue() as usize + 1, b.ue() as usize + 1];
    p.qp = 26 + b.se().clamp(-26, 25);
    p.constrained = b.flag();
    p.tskip = b.flag();
    p.delta = if b.flag() { Some(b.ue().min(3)) } else { None };
    p.cqp = [b.se().clamp(-12, 12), b.se().clamp(-12, 12)];
    p.cqps = b.flag();
    p.weighted = [b.flag(), b.flag()];
    p.bypass = b.flag();
    p.tiles = b.flag();
    p.sync = b.flag();
    (p.uniform, p.across_tiles) = (true, true);
    if p.tiles {
        let (c, r) = (b.ue() as usize, b.ue() as usize);
        if c > 32 || r > 32 { return None; }
        p.uniform = b.flag();
        (p.cols, p.rows) = (vec![0; c], vec![0; r]);
        if !p.uniform { for v in p.cols.iter_mut().chain(&mut p.rows) { *v = b.ue().min(9999) as usize + 1; } }
        p.across_tiles = b.flag();
    }
    p.across = b.flag();
    if b.flag() { p.over = b.flag(); p.off = b.flag(); if !p.off { p.beta = b.se().clamp(-6, 6) * 2; p.tc = b.se().clamp(-6, 6) * 2; } }
    if b.flag() { p.lists = Some(lists(b)?); }
    p.order = b.flag();
    p.merge = b.ue().min(4) + 2;
    p.extra = b.flag();
    if b.flag() && b.flag() { b.u(7); if p.tskip && b.ue() != 0 || b.flag() || b.flag() || b.ue() != 0 || b.ue() != 0 { return None; } }
    Some((id, p))
}
/// The header of a slice from its kind on. `all`: also what only its contents need.
pub fn head(b: &mut Bits, s: &Sps, p: &Pps, ty: u8, all: bool) -> Option<Head> {
    b.u(p.more);
    let mut h = Head { kind: b.ue().min(3) as u8, shown: true, beta: p.beta, tc: p.tc, off: p.off, ..Default::default() };
    if h.kind > 2 { return None; }
    if p.shown { h.shown = b.flag(); }
    if !matches!(ty, 19 | 20) {
        h.lsb = b.u(s.poc_bits) as i32;
        h.rps = if !b.flag() { rps(b, s.rps.len(), &s.rps, true)? } else { s.rps.get(b.u(bits_for(s.rps.len())) as usize)?.clone() };
        if let Some(l) = &s.long {
            let known = if l.is_empty() { 0 } else { b.ue() as usize };
            let n = known + b.ue() as usize;
            if known > 32 || n > 32 { return None; }
            let mut turns = 0i32;
            for i in 0..n {
                let (lsb, used) = if i < known { *l.get(b.u(bits_for(l.len())) as usize)? } else { (b.u(s.poc_bits) as i32, b.flag()) };
                if i == 0 || i == known { turns = 0; }
                let msb = b.flag();
                if msb { turns = turns.wrapping_add(b.ue() as i32); }
                h.long.push((lsb, if msb { Some(turns) } else { None }, used));
            }
        }
        if s.tmvp { h.tmvp = b.flag(); }
    }
    if !all { return Some(h); }
    if s.sao { h.sao = [b.flag(), b.flag()]; }
    if h.kind != 2 {
        h.nref = p.nref;
        if b.flag() { h.nref[0] = b.ue() as usize + 1; if h.kind == 0 { h.nref[1] = b.ue() as usize + 1; } }
        if h.kind == 1 { h.nref[1] = 0; }
        if h.nref[0] > 15 || h.nref[1] > 15 { return None; }
        let n = h.rps.d.iter().flatten().filter(|x| x.1).count() + h.long.iter().filter(|x| x.2).count();
        if p.order && n > 1 { for x in 0..2 - h.kind as usize { if b.flag() { h.order[x] = Some((0..h.nref[x]).map(|_| b.u(bits_for(n)) as u8).collect()); } } }
        if h.kind == 0 { h.mvd0 = b.flag(); }
        let turned = p.init && b.flag();
        h.table = if (h.kind == 1) != turned { 1 } else { 2 };
        if h.tmvp { h.col.0 = h.kind == 1 || b.flag(); if h.nref[!h.col.0 as usize] > 1 { h.col.1 = b.ue() as usize; } }
        h.weighted = p.weighted[(h.kind == 0) as usize];
        if h.weighted {
            h.log[0] = b.ue().min(7);
            h.log[1] = (h.log[0] as i32).saturating_add(b.se()).clamp(0, 7) as u32;
            for x in 0..2 - h.kind as usize {
                let luma: Vec<bool> = (0..h.nref[x]).map(|_| b.flag()).collect();
                let chroma: Vec<bool> = (0..h.nref[x]).map(|_| b.flag()).collect();
                for i in 0..h.nref[x] {
                    let mut w = Weight { w: [1 << h.log[0], 1 << h.log[1], 1 << h.log[1]], o: [0; 3] };
                    if luma[i] { w.w[0] += b.se().clamp(-128, 127); w.o[0] = b.se().clamp(-128, 127); }
                    if chroma[i] { for c in 1..3 { w.w[c] += b.se().clamp(-128, 127); w.o[c] = (128 + b.se().clamp(-512, 511) - (128 * w.w[c] >> h.log[1])).clamp(-128, 127); } }
                    h.wt[x].push(w);
                }
            }
        }
        h.merge = 5usize.checked_sub(b.ue() as usize)?;
        if h.merge == 0 { return None; }
    }
    h.qp = p.qp.saturating_add(b.se()).clamp(0, 51);
    h.cqp = p.cqp;
    if p.cqps { for c in &mut h.cqp { *c += b.se().clamp(-12, 12); } }
    if p.over && b.flag() { h.off = b.flag(); if !h.off { h.beta = b.se().clamp(-6, 6) * 2; h.tc = b.se().clamp(-6, 6) * 2; } }
    h.across = if p.across && (h.sao[0] || h.sao[1] || !h.off) { b.flag() } else { p.across };
    Some(h)
}
