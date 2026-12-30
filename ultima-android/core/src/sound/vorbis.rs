// Parts follow stb_vorbis (MIT), see NOTICE
//! Vorbis: the sound of most games. The tables that a file brings along are kept as short as they came.
use super::ogg::Ogg;
use super::*;

/// Bits, the lowest of a byte first. Behind the end there is nothing, and `over` says so.
struct Bits<'a> { d: &'a [u8], pos: usize, over: bool }
impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Bits<'a> { Bits { d, pos: 0, over: false } }
    fn peek(&self) -> u32 {
        let i = self.pos >> 3;
        let v = match self.d.get(i..i + 8) { Some(b) => u64::from_le_bytes(b.try_into().unwrap()), None => { let mut b = [0u8; 8]; for k in 0..8 { b[k] = self.d.get(i + k).copied().unwrap_or(0); } u64::from_le_bytes(b) } };
        (v >> (self.pos & 7)) as u32
    }
    fn skip(&mut self, n: u32) { self.pos += n as usize; if self.pos > self.d.len() * 8 { self.over = true; } }
    fn get(&mut self, n: u32) -> u32 { if n == 0 { return 0; } let v = self.peek() & (u32::MAX >> (32 - n)); self.skip(n); if self.over { 0 } else { v } }
    fn bit(&mut self) -> bool { self.get(1) != 0 }
}
fn ilog(v: u32) -> u32 { 32 - v.leading_zeros() }

/// How many bits the short way of finding a code takes
const FAST: u32 = 8;
struct Book {
    dims: usize, entries: usize,
    /// by the next bits: entry and length, 0 for those that are longer
    fast: Vec<(u16, u8)>,
    /// the longer ones, sorted: code from the top bit, entry, length
    long: Vec<(u32, u16, u8)>,
    /// 0: only numbers; 1: a vector is made of digits; 2: each has its own
    kind: u32, vals: Vec<f32>, digits: usize, sum: bool,
}
impl Book {
    fn read(b: &mut Bits) -> Option<Book> {
        if b.get(24) != 0x564342 { return None; }
        let (dims, entries) = (b.get(16) as usize, b.get(24) as usize);
        if entries > 65536 || dims == 0 && entries > 0 { return None; }
        let mut lens = vec![0u8; entries];
        if b.bit() {
            let (mut i, mut l) = (0, b.get(5) + 1);
            while i < entries { let n = b.get(ilog((entries - i) as u32)) as usize; if i + n > entries || l > 32 || b.over { return None; } lens[i..i + n].fill(l as u8); i += n; l += 1; }
        } else {
            let sparse = b.bit();
            for l in &mut lens { if !sparse || b.bit() { *l = b.get(5) as u8 + 1; } }
        }
        let kind = b.get(4);
        let (mut vals, mut digits, mut sum) = (vec![], 0, false);
        if kind == 1 || kind == 2 {
            let f = |x: u32| { let m = (x & 0x1f_ffff) as f64 * if x >> 31 != 0 { -1. } else { 1. }; (m * 2f64.powi((x >> 21 & 0x3ff) as i32 - 788)) as f32 };
            let (min, step, bits) = (f(b.get(32)), f(b.get(32)), b.get(4) + 1);
            sum = b.bit();
            digits = if kind == 1 { let mut r = (entries as f64).powf(1. / dims as f64).floor() as usize; while (r + 1).checked_pow(dims as u32).map_or(false, |v| v <= entries) { r += 1; } while r > 0 && r.checked_pow(dims as u32).map_or(true, |v| v > entries) { r -= 1; } r } else { entries * dims };
            if digits > 1 << 20 { return None; }
            vals = (0..digits).map(|_| b.get(bits) as f32 * step + min).collect();
        } else if kind != 0 { return None; }
        if b.over { return None; }
        // each entry takes the lowest free code of its length
        let mut fast = vec![(0u16, 0u8); 1 << FAST];
        let mut long = vec![];
        let mut free = [0u32; 33];
        let mut first = true;
        for (e, l) in lens.iter().enumerate() {
            let l = *l as usize;
            if l == 0 { continue; }
            let code = if first { first = false; for i in 1..=l { free[i] = 1 << (32 - i); } 0 } else {
                let mut z = l;
                while z > 0 && free[z] == 0 { z -= 1; }
                if z == 0 { return None; }
                let c = std::mem::take(&mut free[z]);
                for y in z + 1..=l { free[y] = c + (1 << (32 - y)); }
                c
            };
            if l as u32 <= FAST { let r = code.reverse_bits() as usize; for k in (r..1 << FAST).step_by(1 << l) { fast[k] = (e as u16, l as u8); } } else { long.push((code, e as u16, l as u8)); }
        }
        long.sort_unstable();
        Some(Book { dims, entries, fast, long, kind, vals, digits, sum })
    }
    fn code(&self, b: &mut Bits) -> Option<usize> {
        let v = b.peek();
        let (e, l) = self.fast[(v & ((1 << FAST) - 1)) as usize];
        if l != 0 { b.skip(l as u32); return (!b.over).then_some(e as usize); }
        let r = v.reverse_bits();
        let i = self.long.partition_point(|x| x.0 <= r);
        let (c, e, l) = *self.long.get(i.checked_sub(1)?)?;
        if (r ^ c) >> (32 - l) != 0 { b.over = true; return None; }
        b.skip(l as u32);
        (!b.over).then_some(e as usize)
    }
    /// The values of a vector, one after the other
    fn vector(&self, b: &mut Bits, mut put: impl FnMut(usize, f32)) -> bool {
        let Some(e) = self.code(b) else { return false };
        let (mut last, mut q) = (0., e);
        for i in 0..self.dims {
            let v = if self.kind == 1 { let d = q % self.digits.max(1); q /= self.digits.max(1); self.vals.get(d) } else { self.vals.get(e * self.dims + i) };
            let v = v.copied().unwrap_or(0.) + last;
            if self.sum { last = v; }
            put(i, v);
        }
        true
    }
}
struct Floor { parts: Vec<u8>, classes: Vec<(usize, u32, u8, [i16; 8])>, mult: i32, xs: Vec<u16>, order: Vec<u8>, near: Vec<(u8, u8)> }
impl Floor {
    fn read(b: &mut Bits, books: usize) -> Option<Floor> {
        if b.get(16) != 1 { return None; } // the older kind was never in use
        let parts: Vec<u8> = (0..b.get(5)).map(|_| 0).collect::<Vec<u8>>().iter().map(|_| b.get(4) as u8).collect();
        let n = parts.iter().max().map_or(0, |m| *m as usize + 1);
        let mut classes = vec![];
        for _ in 0..n {
            let (dim, sub) = (b.get(3) as usize + 1, b.get(2));
            let master = if sub > 0 { b.get(8) as u8 } else { 0 };
            let mut s = [-1i16; 8];
            for k in 0..1 << sub { s[k] = b.get(8) as i16 - 1; if s[k] >= books as i16 { return None; } }
            if master as usize >= books { return None; }
            classes.push((dim, sub, master, s));
        }
        let (mult, bits) = (b.get(2) as i32 + 1, b.get(4));
        let mut xs = vec![0u16, (1u32 << bits).min(65535) as u16];
        for p in &parts { for _ in 0..classes[*p as usize].0 { xs.push(b.get(bits) as u16); } }
        if b.over || xs.len() > 65 { return None; }
        let mut order: Vec<u8> = (0..xs.len() as u8).collect();
        order.sort_by_key(|i| xs[*i as usize]);
        // for each point the closest ones below and above among those before it
        let near = (0..xs.len()).map(|i| { if i < 2 { return (0, 0); } let (mut l, mut h) = (0, 1); for k in 0..i { if xs[k] < xs[i] && xs[k] >= xs[l] { l = k; } if xs[k] > xs[i] && xs[k] <= xs[h] { h = k; } } (l as u8, h as u8) }).collect();
        Some(Floor { parts, classes, mult, xs, order, near })
    }
    /// The points of the curve; false: this channel is silent
    fn points(&self, b: &mut Bits, books: &[Book], y: &mut [i32; 65]) -> bool {
        if !b.bit() || b.over { return false; }
        let range = [256, 128, 86, 64][self.mult as usize - 1];
        let bits = ilog(range as u32 - 1);
        (y[0], y[1]) = (b.get(bits) as i32, b.get(bits) as i32);
        let mut at = 2;
        for p in &self.parts {
            let (dim, sub, master, s) = &self.classes[*p as usize];
            let mut c = if *sub > 0 { match books[*master as usize].code(b) { Some(v) => v, None => return false } } else { 0 };
            for _ in 0..*dim {
                let k = s[c & ((1 << sub) - 1)];
                c >>= sub;
                y[at] = if k >= 0 { match books[k as usize].code(b) { Some(v) => v as i32, None => return false } } else { 0 };
                at += 1;
            }
        }
        // what was sent is the distance from a line between neighbours
        let mut on = [false; 65];
        (on[0], on[1]) = (true, true);
        for i in 2..self.xs.len() {
            let (l, h) = (self.near[i].0 as usize, self.near[i].1 as usize);
            let p = line(self.xs[l] as i32, y[l], self.xs[h] as i32, y[h], self.xs[i] as i32);
            let (v, up, down) = (y[i], range - p, p);
            if v != 0 {
                (on[l], on[h], on[i]) = (true, true, true);
                y[i] = if v >= 2 * up.min(down) { if up > down { v - down + p } else { p - v + up - 1 } } else if v & 1 != 0 { p - (v + 1) / 2 } else { p + v / 2 };
                y[i] = y[i].clamp(0, range - 1);
            } else { y[i] = p; }
        }
        for i in 0..self.xs.len() { if !on[i] { y[i] = -1; } }
        true
    }
    /// Multiply with the curve
    fn apply(&self, y: &[i32; 65], x: &mut [f32], db: &[f32; 256]) {
        let n = x.len() as i32;
        let (mut lx, mut ly) = (0, y[0] * self.mult);
        for i in &self.order[1..] {
            let i = *i as usize;
            if y[i] < 0 { continue; }
            let (hx, hy) = (self.xs[i] as i32, y[i] * self.mult);
            if hx > lx {
                let (dy, w) = (hy - ly, hx - lx);
                let base = dy / w;
                let (ady, sy) = (dy.abs() - (base * w).abs(), if dy < 0 { base - 1 } else { base + 1 });
                let (mut v, mut e) = (ly, 0);
                for k in lx..hx.min(n) { x[k as usize] *= db[v.clamp(0, 255) as usize]; e += ady; if e >= w { e -= w; v += sy; } else { v += base; } }
            }
            (lx, ly) = (hx, hy);
        }
        for k in lx.min(n)..n { x[k as usize] *= db[ly.clamp(0, 255) as usize]; }
    }
}
fn line(x0: i32, y0: i32, x1: i32, y1: i32, x: i32) -> i32 { let d = y1 - y0; let o = d.abs() * (x - x0) / (x1 - x0).max(1); if d < 0 { y0 - o } else { y0 + o } }
struct Residue { kind: u32, from: usize, to: usize, part: usize, classes: usize, book: u8, books: Vec<[i16; 8]> }
impl Residue {
    fn read(b: &mut Bits, n: usize) -> Option<Residue> {
        let (kind, from, to, part, classes, book) = (b.get(16), b.get(24) as usize, b.get(24) as usize, b.get(24) as usize + 1, b.get(6) as usize + 1, b.get(8) as u8);
        let mut c = [0u32; 64];
        for x in &mut c[..classes] { let l = b.get(3); *x = if b.bit() { b.get(5) << 3 | l } else { l }; }
        let books = c[..classes].iter().map(|c| std::array::from_fn(|k| if c >> k & 1 != 0 { b.get(8) as i16 } else { -1 })).collect::<Vec<[i16; 8]>>();
        if kind > 2 || book as usize >= n || books.iter().flatten().any(|x| *x >= n as i16) || b.over { return None; }
        Some(Residue { kind, from, to, part, classes, book, books })
    }
    /// `v`: the channels of this residue, all of `n` lines; those with `on` get something
    fn decode(&self, b: &mut Bits, books: &[Book], v: &mut [&mut [f32]], on: &[bool], n: usize) {
        let ch = v.len();
        // the last kind has all channels in one vector, taking turns
        let two = self.kind == 2;
        if !on.iter().any(|x| *x) { return; }
        let all = if two { n * ch } else { n };
        let (from, to) = (self.from.min(all), self.to.min(all));
        let parts = (to - from) / self.part;
        let cb = &books[self.book as usize];
        let per = cb.dims.max(1);
        let rows = if two { 1 } else { ch };
        let mut class = vec![0u8; rows * (parts + per)];
        for pass in 0..8 {
            let mut p = 0;
            while p < parts {
                if pass == 0 { for j in 0..rows { if !two && !on[j] { continue; } let Some(mut c) = cb.code(b) else { return }; for i in (0..per).rev() { class[j * (parts + per) + p + i] = (c % self.classes) as u8; c /= self.classes; } } }
                for _ in 0..per {
                    if p >= parts { break; }
                    for j in 0..rows {
                        if !two && !on[j] { continue; }
                        let k = self.books[class[j * (parts + per) + p] as usize][pass];
                        if k < 0 { continue; }
                        let book = &books[k as usize];
                        if book.kind == 0 || book.dims == 0 { continue; }
                        let at = from + p * self.part;
                        let ok = if two {
                            let mut i = at;
                            let end = at + self.part;
                            let mut ok = true;
                            while i < end && ok { let i0 = i; ok = if ch == 2 { let (a, c) = v.split_at_mut(1); let (a, c) = (&mut *a[0], &mut *c[0]); book.vector(b, |d, x| { let q = i0 + d; if q < end { if q & 1 == 0 { a[q >> 1] += x } else { c[q >> 1] += x } } }) } else { book.vector(b, |d, x| { let q = i0 + d; if q < end { v[q % ch][q / ch] += x } }) }; i += book.dims; }
                            ok
                        } else if self.kind == 1 {
                            let (o, mut i, mut ok) = (&mut v[j][at..at + self.part], 0, true);
                            while i < o.len() && ok { let i0 = i; ok = book.vector(b, |d, x| if let Some(y) = o.get_mut(i0 + d) { *y += x }); i += book.dims; }
                            ok
                        } else {
                            let step = self.part / book.dims;
                            let (o, mut ok) = (&mut v[j][at..at + self.part], true);
                            for i in 0..step { if !ok { break; } ok = book.vector(b, |d, x| o[i + d * step] += x); }
                            ok
                        };
                        if !ok { return; }
                    }
                    p += 1;
                }
            }
        }
    }
}
const ORDER: [[u8; 8]; 6] = [[0, 2, 1, 0, 0, 0, 0, 0], [0, 1, 2, 3, 0, 0, 0, 0], [0, 2, 1, 3, 4, 0, 0, 0], [0, 2, 1, 4, 5, 3, 0, 0], [0, 2, 1, 5, 6, 4, 3, 0], [0, 2, 1, 6, 7, 4, 5, 3]];
struct Mapping { pairs: Vec<(u8, u8)>, mux: Vec<u8>, subs: Vec<(u8, u8)> }

/// The inverse transform of `n` lines, which is a cosine transform with the ends folded over
pub struct Mdct { n: usize, tw: Vec<(f32, f32)>, roots: Vec<(f32, f32)> }
impl Mdct {
    pub fn new(n: usize) -> Mdct {
        let m = n / 2;
        let at = |a: f64| (a.cos() as f32, a.sin() as f32);
        Mdct { n, tw: (0..m).map(|i| at(-std::f64::consts::PI * (8 * i + 1) as f64 / (8 * n) as f64)).collect(), roots: (0..m / 2).map(|i| at(-2. * std::f64::consts::PI * i as f64 / m as f64)).collect() }
    }
    /// `x` becomes sum of x[k] cos(pi/n (i+1/2)(k+1/2))
    pub fn cos4(&self, x: &mut [f32], t: &mut Vec<(f32, f32)>) {
        let (n, m) = (self.n, self.n / 2);
        t.clear();
        let sh = usize::BITS - m.trailing_zeros();
        t.resize(m, (0., 0.));
        for i in 0..m { let (a, b) = (x[2 * i], x[n - 1 - 2 * i]); let (c, s) = self.tw[i]; t[if m > 1 { i.reverse_bits() >> sh } else { 0 }] = (a * c - b * s, a * s + b * c); }
        let mut h = 1;
        while h < m {
            let step = m / 2 / h;
            for k in (0..m).step_by(2 * h) {
                let (a, b) = t[k..k + 2 * h].split_at_mut(h);
                for j in 0..h { let (c, s) = self.roots[j * step]; let (br, bi) = b[j]; let (r, i) = (br * c - bi * s, br * s + bi * c); let (ar, ai) = a[j]; a[j] = (ar + r, ai + i); b[j] = (ar - r, ai - i); }
            }
            h *= 2;
        }
        for i in 0..m { let ((a, b), (c, s)) = (t[i], self.tw[i]); x[2 * i] = a * c - b * s; x[n - 1 - 2 * i] = -(a * s + b * c); }
    }
}

pub struct Vorbis {
    i: Info, o: Ogg, first: u64,
    books: Vec<Book>, floors: Vec<Floor>, residues: Vec<Residue>, maps: Vec<Mapping>, modes: Vec<(bool, u8)>,
    bs: [usize; 2], mdct: [Mdct; 2], win: [Vec<f32>; 2], db: Box<[f32; 256]>,
    /// what the last block leaves for the next one, for each channel, already behind the window
    lap: Vec<Vec<f32>>, had: bool,
    /// `prev`: size of the block before, when only packets are asked for
    pos: u64, drop: u64, prev: u64, buf: Vec<u8>, x: Vec<Vec<f32>>, t: Vec<(f32, f32)>,
}
impl Vorbis {
    pub fn open(s: &mut dyn Src, len: u64) -> Option<Vorbis> {
        let mut o = Ogg::new(len);
        let mut p = vec![];
        o.serial = streams(s, len, b"\x01vorbis");
        o.serial?;
        o.packet(s, &mut p)?;
        let id = p.clone();
        o.packet(s, &mut p)?;
        if p.get(..7)? != b"\x03vorbis" { return None; }
        o.packet(s, &mut p)?;
        let mut v = Vorbis::new(&id, &p)?;
        v.first = o.at;
        v.i.frames = o.last(s).max(0) as u64;
        v.o = o;
        Some(v)
    }
    /// From the first and the third packet of a stream
    pub fn new(p: &[u8], setup: &[u8]) -> Option<Vorbis> {
        if p.get(..7)? != b"\x01vorbis" || p.len() < 30 { return None; }
        let (ch, rate, bs) = (p[11] as u32, le32(p, 12), [1usize << (p[28] & 15), 1usize << (p[28] >> 4)]);
        if le32(p, 7) != 0 || !(1..=8).contains(&ch) || !(1000..=384_000).contains(&rate) || bs[0] < 64 || bs[1] > 8192 || bs[0] > bs[1] { return None; }
        if setup.get(..7)? != b"\x05vorbis" { return None; }
        let mut b = Bits::new(&setup[7..]);
        let books = (0..b.get(8) + 1).map(|_| Book::read(&mut b)).collect::<Option<Vec<_>>>()?;
        for _ in 0..b.get(6) + 1 { if b.get(16) != 0 { return None; } }
        let floors = (0..b.get(6) + 1).map(|_| Floor::read(&mut b, books.len())).collect::<Option<Vec<_>>>()?;
        let residues = (0..b.get(6) + 1).map(|_| Residue::read(&mut b, books.len())).collect::<Option<Vec<_>>>()?;
        let mut maps = vec![];
        for _ in 0..b.get(6) + 1 {
            if b.get(16) != 0 { return None; }
            let n = if b.bit() { b.get(4) + 1 } else { 1 };
            let w = ilog(ch - 1);
            let pairs: Vec<(u8, u8)> = if b.bit() { (0..b.get(8) + 1).map(|_| (0u8, 0u8)).collect::<Vec<_>>().iter().map(|_| (b.get(w) as u8, b.get(w) as u8)).collect() } else { vec![] };
            if b.get(2) != 0 || pairs.iter().any(|p| p.0 == p.1 || p.0 as u32 >= ch || p.1 as u32 >= ch) { return None; }
            let mux: Vec<u8> = (0..ch).map(|_| if n > 1 { b.get(4) as u8 } else { 0 }).collect();
            let subs: Vec<(u8, u8)> = (0..n).map(|_| { b.get(8); (b.get(8) as u8, b.get(8) as u8) }).collect();
            if mux.iter().any(|m| *m as u32 >= n) || subs.iter().any(|x| x.0 as usize >= floors.len() || x.1 as usize >= residues.len()) { return None; }
            maps.push(Mapping { pairs, mux, subs });
        }
        let modes: Vec<(bool, u8)> = (0..b.get(6) + 1).map(|_| { let l = b.bit(); b.get(32); (l, b.get(8) as u8) }).collect();
        if !b.bit() || b.over || modes.iter().any(|m| m.1 as usize >= maps.len()) { return None; }
        let win = bs.map(|n| (0..n / 2).map(|i| { let s = ((i as f64 + 0.5) / n as f64 * std::f64::consts::PI).sin(); (std::f64::consts::FRAC_PI_2 * s * s).sin() as f32 }).collect());
        // the curve goes in 256 steps of the same factor up to 1
        let db = Box::new(std::array::from_fn(|i| ((i as f64 - 255.) * 0.062_961_153_9).exp() as f32));
        let mut v = Vorbis { i: Info { rate, ch, frames: 0, bits: 16, mime: "audio/vorbis" }, o: Ogg::default(), first: 0, books, floors, residues, maps, modes, bs, mdct: bs.map(|n| Mdct::new(n / 2)), win, db, lap: vec![vec![]; ch as usize], had: false, pos: 0, drop: 0, prev: 0, buf: vec![], x: vec![vec![]; ch as usize], t: vec![] };
        v.lap.iter_mut().for_each(|l| l.reserve_exact(bs[1] / 2));
        Some(v)
    }
    pub fn reset(&mut self) { for l in &mut self.lap { l.clear(); } self.had = false; }
    /// One packet; what it completes is added to `out`.
    pub fn block(&mut self, p: &[u8], out: &mut Vec<i16>) -> Option<()> {
        let mut b = Bits::new(p);
        if b.bit() { return None; }
        let m = b.get(ilog(self.modes.len() as u32 - 1)) as usize;
        let (long, map) = *self.modes.get(m)?;
        let n = self.bs[long as usize];
        let (before, after) = if long { (b.bit(), b.bit()) } else { (false, false) };
        if b.over { return None; }
        let (h, map) = (n / 2, &self.maps[map as usize]);
        let ch = self.i.ch as usize;
        let mut ys = vec![[0i32; 65]; ch];
        let mut on = [false; 8];
        for c in 0..ch { on[c] = self.floors[map.subs[map.mux[c] as usize].0 as usize].points(&mut b, &self.books, &mut ys[c]); self.x[c].clear(); self.x[c].resize(h, 0.); }
        let heard = on;
        for (a, z) in &map.pairs { if on[*a as usize] || on[*z as usize] { (on[*a as usize], on[*z as usize]) = (true, true); } }
        for (k, sub) in map.subs.iter().enumerate() {
            let mut v: Vec<&mut [f32]> = vec![];
            let mut o = [false; 8];
            for (c, x) in self.x.iter_mut().enumerate() { if map.mux[c] as usize == k { o[v.len()] = on[c]; v.push(x); } }
            let l = v.len();
            if l > 0 { self.residues[sub.1 as usize].decode(&mut b, &self.books, &mut v, &o[..l], h); }
        }
        for (a, z) in map.pairs.iter().rev() {
            let (a, z) = (*a as usize, *z as usize);
            let (l, r) = self.x.split_at_mut(a.max(z));
            let (m, g) = if a < z { (&mut l[a], &mut r[0]) } else { (&mut r[0], &mut l[z]) };
            for (m, g) in m.iter_mut().zip(g.iter_mut()) { (*m, *g) = if *m > 0. { if *g > 0. { (*m, *m - *g) } else { (*m + *g, *m) } } else if *g > 0. { (*m, *m + *g) } else { (*m - *g, *m) }; }
        }
        let _ = heard;
        for c in 0..ch {
            if heard[c] { self.floors[map.subs[map.mux[c] as usize].0 as usize].apply(&ys[c], &mut self.x[c], &self.db); self.mdct[long as usize].cos4(&mut self.x[c], &mut self.t); } else { self.x[c].fill(0.); }
        }
        // the first half of the block is c[h/2..], then -c backwards; the second half -c backwards from h/2, then -c again
        let q = h / 2;
        let left = if long && !before { self.bs[0] / 2 } else { h };
        let right = if long && !after { self.bs[0] / 2 } else { h };
        let (l0, r0) = ((h - left) / 2, h / 2 - right / 2);
        let had = self.had && self.lap[0].len() == left;
        let at = out.len();
        // from where the overlap begins to where the next one does: the middle of the last block to the middle of this one
        let count = left + (h - l0 - left) + r0;
        if had { out.resize(at + count * ch, 0); }
        let wl = &self.win[(left != self.bs[0] / 2) as usize];
        let wr = &self.win[(right != self.bs[0] / 2) as usize];
        for c in 0..ch {
            // with more than two channels the order of the others is that of WAVE
            let to = ORDER[ch.max(3) - 3][c] as usize;
            let to = if ch > 2 { to } else { c };
            let x = &self.x[c];
            let first = |i: usize| if i < q { x[q + i] } else { -x[h + q - 1 - i] };
            let second = |i: usize| if i < q { -x[q - 1 - i] } else { -x[i - q] };
            if had {
                let lap = &self.lap[c];
                let o = &mut out[at + to..];
                for i in 0..left { o[i * ch] = pcm(lap[i] + first(l0 + i) * wl[i]); }
                for i in left..h - l0 { o[i * ch] = pcm(first(l0 + i)); }
                for i in 0..r0 { o[(h - l0 + i) * ch] = pcm(second(i)); }
            }
            let l = &mut self.lap[c];
            l.clear();
            l.extend((0..right).map(|i| second(r0 + i) * wr[right - 1 - i]));
        }
        self.had = true;
        Some(())
    }
}
/// The serial number of the first stream whose first packet begins like that
pub fn streams(s: &mut dyn Src, len: u64, magic: &[u8]) -> Option<u32> {
    let mut at = 0u64;
    let mut h = [0u8; 300];
    while at < len {
        let k = s.read(at, &mut h);
        if k < 28 || &h[..4] != b"OggS" || h[5] & 2 == 0 { return None; }
        let n = 27 + h[26] as usize;
        if h.get(n..n + magic.len()) == Some(magic) { return Some(le32(&h, 14)); }
        at += n as u64 + h[27..n].iter().map(|x| *x as u64).sum::<u64>();
    }
    None
}
impl Decoder for Vorbis {
    fn info(&self) -> Info { self.i }
    fn place(&self) -> u64 { self.o.at }
    fn next(&mut self, s: &mut dyn Src, out: &mut Vec<i16>) -> bool {
        let ch = self.i.ch as usize;
        let mut p = std::mem::take(&mut self.buf);
        let last = self.o.packet(s, &mut p);
        let Some(last) = last else { self.buf = p; return false };
        let n0 = out.len();
        self.block(&p, out);
        self.buf = p;
        let mut n = ((out.len() - n0) / ch) as u64;
        self.pos += n;
        // the last page says where the sound really ends
        if last && self.o.flags & 4 != 0 && self.o.granule >= 0 { let g = self.o.granule as u64; if self.pos > g { let cut = (self.pos - g).min(n); out.truncate(out.len() - cut as usize * ch); n -= cut; self.pos = g; } }
        else if last && self.o.granule >= 0 && self.o.granule as u64 > self.pos { self.pos = self.o.granule as u64; }
        let k = self.drop.min(n);
        out.drain(n0..n0 + k as usize * ch);
        self.drop -= k;
        true
    }
    fn setup(&self, s: &mut dyn Src) -> Option<Vec<Vec<u8>>> {
        let mut o = Ogg::new(self.o.end);
        o.serial = self.o.serial;
        let mut v = vec![vec![]; 3];
        for p in &mut v { o.packet(s, p)?; }
        v.remove(1);
        Some(v)
    }
    fn packet(&mut self, s: &mut dyn Src, out: &mut Vec<u8>) -> Option<u64> {
        let last = self.o.packet(s, out)?;
        // how long it is follows from its size and that of the one before
        let mut b = Bits::new(out);
        let m = if b.bit() { 0 } else { b.get(ilog(self.modes.len() as u32 - 1)) as usize };
        let n = self.bs[self.modes.get(m).map_or(false, |m| m.0) as usize];
        let t = self.pos;
        let before = std::mem::replace(&mut self.prev, n as u64);
        if before != 0 { self.pos += (before + n as u64) / 4; }
        if last && self.o.granule >= 0 { self.pos = self.o.granule as u64; }
        // Android wants to have the number of samples of the page behind it, or that nobody knows
        out.extend_from_slice(&[255; 4]);
        Some(t)
    }
    fn seek(&mut self, s: &mut dyn Src, frame: u64) -> u64 {
        let t = frame.min(self.i.frames);
        self.reset();
        (self.drop, self.prev) = (0, 0);
        let from = match self.o.before(s, self.first, t as i64) {
            // the last packet of that page prepares the first samples behind it
            Some((at, g)) if at > self.first || g == 0 => {
                self.o.go(at);
                let (mut p, mut junk) = (vec![], vec![]);
                while let Some(last) = self.o.packet(s, &mut p) { self.block(&p, &mut junk); junk.clear(); if last { break; } }
                g as u64
            }
            _ => { self.o.go(self.first); 0 }
        };
        self.pos = from;
        self.drop = t - from.min(t);
        t
    }
}
