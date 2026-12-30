// Parts follow HarfBuzz (Old MIT licence), see NOTICE
//! OpenType's tables GSUB, GPOS and GDEF: which glyphs take the place of others, and where they stand to each other.
//! What features a script needs, and in which order, is in forms.rs. The rules are those that the specification leaves
//! open and HarfBuzz has settled: what is skipped, which marks belong to which part of a ligature, how lookups in lookups count.
use super::font::{i16b, u16b, u32b, Font};

/// Kinds of glyphs, and what has become of them
pub const BASE: u8 = 1; pub const LIGATURE: u8 = 2; pub const MARK: u8 = 4; pub const CHANGED: u8 = 8; pub const JOINED: u8 = 16; pub const PARTED: u8 = 32;
/// What a character is to the lookups: nobody sees it, and it may not be looked past in a substitution
pub const UNSEEN: u8 = 1; pub const KEPT: u8 = 2; pub const ZWNJ: u8 = 4; pub const ZWJ: u8 = 8; pub const FILLED: u8 = 16;
/// A glyph on its way. `cl`: the first of the characters that it comes from; `mask`: features that are meant for it; `kind`: see above, and in the high byte the class of a mark;
/// `lig`: a number for the ligature that it is or sits on, `comp`: how many parts it has, or on which of them it sits; `syl`: number and kind of the syllable; `cat`, `pos`: what forms.rs notes; `cc`: the order of marks; `gc`: the kind of the character
#[derive(Clone, Copy, Default, Debug)]
pub struct Glyph { pub c: u32, pub g: u16, pub cl: u32, pub mask: u32, pub kind: u8, pub class: u8, pub lig: u8, pub comp: u8, pub whole: bool, pub seen: u8, pub syl: u8, pub cat: u8, pub pos: u8, pub cc: u8, pub gc: u8 }
impl Glyph {
    pub fn is(&self, k: u8) -> bool { self.kind & k != 0 }
    pub fn unseen(&self) -> bool { self.seen & UNSEEN != 0 && !self.is(CHANGED) }
    /// Which part of a ligature it sits on; 0: on none
    pub fn part(&self) -> u8 { if self.whole { 0 } else { self.comp } }
    fn parts(&self) -> u8 { if self.is(LIGATURE) && self.whole { self.comp } else { 1 } }
}
/// Where a glyph stands, in units of the font: how far the next one is, and how far it is moved; `to`: the glyph that it hangs on, counted from it
#[derive(Clone, Copy, Default, Debug)]
pub struct Place { pub adv: i32, pub base: i32, pub x: i32, pub y: i32, pub to: i32, pub chain: bool }
/// A lookup with what somebody wants of it
#[derive(Clone, Copy, Debug)]
pub struct Look { pub at: usize, pub mask: u32, /* joiners are looked past */ pub zwnj: bool, pub zwj: bool, pub syllable: bool }
/// Where the tables of a font are
#[derive(Clone, Copy, Default)]
pub struct Tables { pub subst: usize, pub place: usize, classes: usize, attach: usize, sets: usize }

/// The text of one font and one script while its lookups are applied
pub struct Work<'a> { pub f: &'a Font, pub t: Tables, pub v: Vec<Glyph>, pub p: Vec<Place>, pub back: bool, i: usize, now: Look, props: u32, pos: bool, deep: u32, /* a broken font could go on for ever: so many lookups may still be tried, and so many glyphs may there be */ left: usize, most: usize, serial: u8 }

fn bits(v: u16) -> usize { v.count_ones() as usize * 2 }
impl<'a> Work<'a> {
    pub fn new(f: &'a Font, t: Tables, v: Vec<Glyph>, back: bool) -> Work<'a> { let n = v.len().max(16); Work { f, t, v, p: vec![], back, i: 0, now: Look { at: 0, mask: 0, zwnj: true, zwj: true, syllable: false }, props: 0, pos: false, deep: 0, left: n.saturating_mul(1024), most: n.saturating_mul(8).max(1 << 14), serial: 0 } }
    fn u(&self, o: usize) -> usize { u16b(self.f.d, o) as usize }
    fn n(&self, o: usize) -> i32 { i16b(self.f.d, o) as i32 }
    /// The font says what kind a glyph is; without that the character does
    pub fn classify(&mut self) {
        for k in 0..self.v.len() {
            let g = self.v[k];
            if self.t.classes == 0 { self.v[k].kind = if g.gc == 6 && g.seen & UNSEEN == 0 { MARK } else { BASE }; } else { (self.v[k].kind, self.v[k].class) = self.kind(g.g); }
        }
    }
    fn kind(&self, g: u16) -> (u8, u8) { match self.f.class(self.t.classes, g) { 1 => (BASE, 0), 2 => (LIGATURE, 0), 3 => (MARK, if self.t.attach != 0 { self.f.class(self.t.attach, g) as u8 } else { 0 }), _ => (0, 0) } }
    /// All that are from one part of the text become one cluster.
    pub fn merge(&mut self, mut a: usize, mut b: usize) {
        if b < a + 2 { return; }
        let v = &mut self.v;
        let c = v[a..b].iter().map(|g| g.cl).min().unwrap();
        while b < v.len() && v[b - 1].cl == v[b].cl { b += 1; }
        while a > 0 && v[a - 1].cl == v[a].cl { a -= 1; }
        for g in &mut v[a..b] { g.cl = c; }
    }

    // ---- which glyphs count ----
    fn counts(&self, g: &Glyph, props: u32) -> bool {
        if g.kind as u32 & 7 & (props & 14) >> 1 != 0 { return false; }
        if g.is(MARK) {
            if props & 16 != 0 { let s = self.t.sets; let i = (props >> 16) as usize; return s != 0 && i < self.u(s + 2) && self.f.covered(s + u32b(self.f.d, s + 4 + i * 4) as usize, g.g).is_some(); }
            if props & 0xff00 != 0 { return props >> 8 & 255 == g.class as u32; }
        }
        true
    }
    /// Looked past (Some(true)), looked past unless it fits (None), or not (Some(false))
    fn past(&self, g: &Glyph, props: u32, around: bool) -> Option<bool> {
        if !self.counts(g, props) { return Some(true); }
        if g.unseen() && (g.seen & ZWNJ == 0 || self.pos || around && self.now.zwnj) && (g.seen & ZWJ == 0 || self.pos || around || self.now.zwj) && (g.seen & KEPT == 0 || self.pos) { None } else { Some(false) }
    }
    /// The next glyph that counts, if it fits. `around`: it is not one of those that change
    fn seek(&self, mut i: usize, ahead: bool, around: bool, syl: u8, fits: Option<&dyn Fn(&Glyph) -> bool>) -> Option<usize> {
        loop {
            if ahead { i += 1; if i >= self.v.len() { return None; } } else { i = i.checked_sub(1)?; }
            let g = &self.v[i];
            let past = self.past(g, self.props, around);
            if past == Some(true) { continue; }
            if (around || g.mask & self.now.mask != 0) && (syl == 0 || syl == g.syl) && fits.map_or(past == Some(false), |f| f(g)) { return Some(i); }
            if past == Some(false) { return None; }
        }
    }
    fn syllable(&self) -> u8 { if self.now.syllable { self.v[self.i].syl } else { 0 } }
    /// The glyphs of a rule from the present one on, and how many parts they have
    fn input(&self, n: usize, fits: &dyn Fn(&Glyph, usize) -> bool) -> Option<(Vec<usize>, u32)> {
        let v = &self.v;
        let first = v[self.i];
        let mut at = vec![self.i];
        let mut parts = first.parts() as u32;
        let mut may = None;
        for k in 1..n {
            let j = self.seek(at[k - 1], true, false, self.syllable(), Some(&|g| fits(g, k)))?;
            at.push(j);
            let g = v[j];
            if first.lig != 0 && first.part() != 0 {
                // marks on another part of a ligature do not join, unless that ligature is looked past itself
                if (first.lig, first.part()) != (g.lig, g.part()) {
                    let skip = *may.get_or_insert_with(|| { let mut j = self.i; loop { if j == 0 || v[j - 1].lig != first.lig { break false; } j -= 1; if v[j].part() == 0 { break self.past(&v[j], self.props, false) == Some(true); } } });
                    if !skip { return None; }
                }
            } else if g.lig != 0 && g.part() != 0 && g.lig != first.lig { return None; }
            parts += g.parts() as u32;
        }
        Some((at, parts))
    }

    // ---- lookups ----
    fn set(&mut self, l: usize) -> (usize, usize) { let (k, f, n) = (self.u(l), self.u(l + 2), self.u(l + 4)); self.props = f as u32 | if f & 16 != 0 { (self.u(l + 6 + n * 2) as u32) << 16 } else { 0 }; (k, n) }
    /// Applies a lookup to the whole text.
    pub fn run(&mut self, l: Look, pos: bool) {
        self.now = l;
        self.pos = pos;
        let (k, n) = self.set(l.at);
        if n == 0 { return; }
        let k = if k == if pos { 9 } else { 7 } { let o = l.at + self.u(l.at + 6); self.u(o + 2) } else { k };
        let props = self.props;
        if !pos && k == 8 {
            self.i = self.v.len();
            while self.i > 0 { self.i -= 1; let g = self.v[self.i]; if g.mask & l.mask != 0 && self.counts(&g, props) { self.once(l.at); } }
            return;
        }
        self.i = 0;
        while self.i < self.v.len() {
            let g = self.v[self.i];
            self.props = props;
            if !(g.mask & l.mask != 0 && self.counts(&g, props) && self.once(l.at)) { self.i += 1; }
        }
    }
    /// Applies it at the present place: the first part of it that fits counts.
    fn once(&mut self, l: usize) -> bool {
        if self.left == 0 || self.v.len() > self.most { return false; }
        self.left -= 1;
        let (k, n) = (self.u(l), self.u(l + 4));
        for i in 0..n {
            let (mut k, mut o) = (k, l + self.u(l + 6 + i * 2));
            if k == if self.pos { 9 } else { 7 } { k = self.u(o + 2); o += u32b(self.f.d, o + 4) as usize; }
            if if self.pos { self.move_(k, o) } else { self.change(k, o) } { return true; }
        }
        false
    }
    /// The lookups of a rule that fits: which of its glyphs, and which lookup
    fn nested(&mut self, mut at: Vec<usize>, end: usize, recs: usize, n: usize) {
        let mut end = end as isize;
        let props = self.props;
        for r in 0..n {
            let (k, l) = (self.u(recs + r * 4), self.u(recs + r * 4 + 2));
            if k >= at.len() || at[k] >= self.v.len() || self.deep >= 6 { continue; }
            let was = self.v.len();
            self.i = at[k];
            let t = if self.pos { self.t.place } else { self.t.subst };
            let list = t + self.u(t + 8);
            if l >= self.u(list) { continue; }
            let l = list + self.u(list + 2 + l * 2);
            self.deep += 1;
            self.set(l);
            let done = self.once(l);
            self.deep -= 1;
            self.props = props;
            let mut d = self.v.len() as isize - was as isize;
            if !done || d == 0 { continue; }
            end += d;
            if end < at[k] as isize { d += at[k] as isize - end; end = at[k] as isize; }
            // the glyphs behind it have other places now, and there are more or fewer
            let mut next = k + 1;
            if d > 0 { for _ in 0..d { at.insert(next, 0); } } else { let less = (-d as usize).min(at.len() - next); at.drain(next..next + less); d = -(less as isize); }
            if d > 0 { next += d as usize; }
            for j in k + 1..next { at[j] = at[j - 1] + 1; }
            for x in &mut at[next..] { *x = (*x as isize + d).max(0) as usize; }
        }
        self.i = (end.max(0) as usize).min(self.v.len());
    }
    /// Rules that look around: 1 by glyph, 2 by class, 3 by lists. `chain`: also at what is before and behind
    fn context(&mut self, o: usize, chain: bool) -> bool {
        let g = self.v[self.i].g;
        let f = self.f;
        match self.u(o) {
            k @ (1 | 2) => {
                let Some(c) = f.covered(o + self.u(o + 2), g) else { return false };
                // tables of classes: before, of the rule, behind
                let cd: [usize; 3] = if k == 1 { [0; 3] } else if chain { [4, 6, 8].map(|x| there(f, o, x)) } else { [0, there(f, o, 4), 0] };
                let sets = o + if k == 1 { 4 } else if chain { 10 } else { 6 };
                let i = if k == 1 { c } else { class(f, cd[1], g) };
                if i >= self.u(sets) || self.u(sets + 2 + i * 2) == 0 { return false; }
                let s = o + self.u(sets + 2 + i * 2);
                for r in 0..self.u(s) {
                    let mut p = s + self.u(s + 2 + r * 2);
                    let (mut nb, mut na) = (0, 0);
                    let mut before = 0;
                    if chain { nb = self.u(p); before = p + 2; p += 2 + nb * 2; }
                    let n = self.u(p);
                    let (count, inner) = if chain { (0, p + 2) } else { (self.u(p + 2), p + 4) };
                    p = inner + n.max(1) * 2 - 2;
                    let after = p + 2;
                    if chain { na = self.u(p); p += 2 + na * 2; }
                    let (count, recs) = if chain { (self.u(p), p + 2) } else { (count, p) };
                    let same = |w: usize, g: &Glyph, v: usize| if k == 1 { g.g as usize == v } else { class(f, cd[w], g.g) == v };
                    if self.rule((nb, &|g, i| same(0, g, at(f, before + i * 2))), (n, &|g, i| same(1, g, at(f, inner + i * 2 - 2))), (na, &|g, i| same(2, g, at(f, after + i * 2))), recs, count) { return true; }
                }
                false
            }
            3 => {
                let (mut nb, mut na, mut p, mut before) = (0, 0, o + 2, 0);
                if chain { nb = self.u(p); before = p + 2; p += 2 + nb * 2; }
                let n = self.u(p);
                let (inner, count) = if chain { (p + 2, 0) } else { (p + 4, self.u(p + 2)) };
                p = inner + n * 2;
                let after = p + 2;
                if chain { na = self.u(p); p += 2 + na * 2; }
                let (count, recs) = if chain { (self.u(p), p + 2) } else { (count, p) };
                let has = |g: &Glyph, q: usize| f.covered(o + at(f, q), g.g).is_some();
                if n == 0 || !has(&self.v[self.i], inner) { return false; }
                self.rule((nb, &|g, i| has(g, before + i * 2)), (n, &|g, i| has(g, inner + i * 2)), (na, &|g, i| has(g, after + i * 2)), recs, count)
            }
            _ => false,
        }
    }
    fn rule(&mut self, before: (usize, &dyn Fn(&Glyph, usize) -> bool), of: (usize, &dyn Fn(&Glyph, usize) -> bool), after: (usize, &dyn Fn(&Glyph, usize) -> bool), recs: usize, count: usize) -> bool {
        if of.0 == 0 || of.0 > 64 { return false; }
        let Some((at, _)) = self.input(of.0, of.1) else { return false };
        let last = *at.last().unwrap();
        let mut j = last;
        for i in 0..after.0 { match self.seek(j, true, true, 0, Some(&|g| after.1(g, i))) { Some(x) => j = x, None => return false } }
        j = self.i;
        for i in 0..before.0 { match self.seek(j, false, true, 0, Some(&|g| before.1(g, i))) { Some(x) => j = x, None => return false } }
        self.nested(at, last + 1, recs, count);
        true
    }

    // ---- substitution ----
    /// Another glyph at `k`; `guess`: its kind, if the font does not say
    fn put(&mut self, k: usize, g: u16, guess: u8, joined: bool, parted: bool) {
        let mut kind = self.v[k].kind | CHANGED;
        if joined { kind = (kind | JOINED) & !PARTED; }
        if parted { kind |= PARTED; }
        if self.t.classes != 0 { let (b, c) = self.kind(g); kind = kind & (CHANGED | JOINED | PARTED) | b; self.v[k].class = c; } else if guess != 0 { kind = kind & (CHANGED | JOINED | PARTED) | guess; }
        (self.v[k].g, self.v[k].kind) = (g, kind);
    }
    fn number(&mut self) -> u8 { self.serial = self.serial % 7 + 1; self.serial }
    fn change(&mut self, k: usize, o: usize) -> bool {
        let g = self.v[self.i];
        let f = self.f;
        match k {
            1 => {
                let Some(c) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let to = if self.u(o) == 1 { g.g.wrapping_add(self.u(o + 4) as u16) } else if c < self.u(o + 4) { self.u(o + 6 + c * 2) as u16 } else { return false };
                self.put(self.i, to, 0, false, false);
                self.i += 1;
            }
            2 => {
                let Some(c) = f.covered(o + self.u(o + 2), g.g) else { return false };
                if c >= self.u(o + 4) { return false; }
                let s = o + self.u(o + 6 + c * 2);
                let n = self.u(s);
                match n {
                    0 => { let j = self.i; if j + 1 < self.v.len() && g.cl < self.v[j + 1].cl && (j == 0 || self.v[j - 1].cl != g.cl) { self.merge(j, j + 2); } self.v.remove(j); }
                    1 => { self.put(self.i, self.u(s + 2) as u16, 0, false, false); self.i += 1; }
                    _ => {
                        let guess = if g.is(LIGATURE) { BASE } else { 0 };
                        self.v.splice(self.i + 1..self.i + 1, (1..n).map(|_| g));
                        for k in 0..n {
                            if g.lig == 0 { let x = &mut self.v[self.i]; (x.comp, x.whole) = (k as u8 & 15, false); }
                            self.put(self.i, self.u(s + 2 + k * 2) as u16, guess, false, true);
                            self.i += 1;
                        }
                    }
                }
            }
            3 => {
                let Some(c) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let s = o + self.u(o + 6 + c * 2);
                if self.u(s) == 0 { return false; }
                self.put(self.i, self.u(s + 2) as u16, 0, false, false);
                self.i += 1;
            }
            4 => {
                let Some(c) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let s = o + self.u(o + 6 + c * 2);
                for r in 0..self.u(s) {
                    let e = s + self.u(s + 2 + r * 2);
                    let n = self.u(e + 2);
                    if n == 1 { self.put(self.i, self.u(e) as u16, 0, false, false); self.i += 1; return true; }
                    if n == 0 || n > 64 { continue; }
                    let Some((at, parts)) = self.input(n, &|g, i| g.g as usize == at(f, e + 2 + i * 2)) else { continue };
                    self.ligate(&at, parts, self.u(e) as u16);
                    return true;
                }
                return false;
            }
            5 | 6 => return self.context(o, k == 6),
            8 => {
                let Some(c) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let nb = self.u(o + 4);
                let na = self.u(o + 6 + nb * 2);
                let subst = o + 8 + (nb + na) * 2;
                if c >= self.u(subst) { return false; }
                let mut j = self.i;
                for i in 0..nb { match self.seek(j, false, true, 0, Some(&|g| f.covered(o + at(f, o + 6 + i * 2), g.g).is_some())) { Some(x) => j = x, None => return false } }
                j = self.i;
                for i in 0..na { match self.seek(j, true, true, 0, Some(&|g| f.covered(o + at(f, o + 8 + (nb + i) * 2), g.g).is_some())) { Some(x) => j = x, None => return false } }
                self.put(self.i, self.u(subst + 2 + c * 2) as u16, 0, false, false);
            }
            _ => return false,
        }
        true
    }
    fn ligate(&mut self, at: &[usize], parts: u32, to: u16) {
        self.merge(self.i, at[at.len() - 1] + 1);
        let first = self.v[at[0]];
        let marks = at[1..].iter().all(|j| self.v[*j].is(MARK));
        let (on_base, of_marks) = (first.is(BASE) && marks, first.is(MARK) && marks);
        let real = !on_base && !of_marks;
        let id = if real { self.number() } else { 0 };
        let (mut last, mut n, mut so_far) = (first.lig, first.parts() as u32, first.parts() as u32);
        if real {
            let x = &mut self.v[at[0]];
            (x.lig, x.comp, x.whole) = (id, parts.min(15) as u8, true);
            if x.gc == 6 { x.gc = 5; }
        }
        self.put(at[0], to, if real { LIGATURE } else { 0 }, true, false);
        // marks between the parts belong to the part before them
        let part = |x: u8, n: u32, so_far: u32| (so_far - n + if x == 0 { n } else { (x as u32).min(n) }).min(15) as u8;
        let mut j = at[0] + 1;
        for &k in &at[1..] {
            while j < k { if real { let x = &mut self.v[j]; (x.comp, x.lig, x.whole) = (part(x.part(), n, so_far), id, false); } j += 1; }
            (last, n) = (self.v[k].lig, self.v[k].parts() as u32);
            so_far += n;
            j += 1;
        }
        if !of_marks && last != 0 {
            while j < self.v.len() && self.v[j].lig == last && self.v[j].part() != 0 { let x = &mut self.v[j]; (x.comp, x.lig, x.whole) = (part(x.part(), n, so_far), id, false); j += 1; }
        }
        for &k in at[1..].iter().rev() { self.v.remove(k); }
        self.i = at[at.len() - 1] + 2 - at.len();
    }

    // ---- positions ----
    fn value(&mut self, k: usize, fmt: u16, o: usize) -> bool {
        let mut p = o;
        let mut any = false;
        for b in 0..4 { if fmt & 1 << b != 0 { let v = self.n(p); p += 2; any |= v != 0; let q = &mut self.p[k]; match b { 0 => q.x += v, 1 => q.y += v, 2 => q.adv += v, _ => {} } } }
        any
    }
    fn anchor(&self, o: usize) -> (i32, i32) { (self.n(o + 2), self.n(o + 4)) }
    fn hang(&mut self, base: usize, mark: (i32, i32), on: (i32, i32)) { let i = self.i; let q = &mut self.p[i]; (q.x, q.y, q.to, q.chain) = (on.0 - mark.0, on.1 - mark.1, base as i32 - i as i32, false); self.i += 1; }
    /// The first glyph before this one that is no mark
    fn below(&self, coverage: usize) -> Option<usize> {
        let v = &self.v;
        let mut j = self.i;
        while j > 0 {
            j -= 1;
            let g = &v[j];
            if g.is(MARK) || g.unseen() { continue; }
            // of several that came from one only the first
            let first = !g.is(PARTED) || g.part() == 0 || j == 0 || v[j - 1].is(MARK) || !v[j - 1].is(PARTED) || g.lig != v[j - 1].lig || g.part() != v[j - 1].part() + 1;
            if coverage != 0 && !first && self.f.covered(coverage, g.g).is_none() { continue; }
            return Some(j);
        }
        None
    }
    fn move_(&mut self, k: usize, o: usize) -> bool {
        let g = self.v[self.i];
        let f = self.f;
        match k {
            1 => {
                let Some(c) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let fmt = self.u(o + 4) as u16;
                if self.u(o) == 1 { self.value(self.i, fmt, o + 6); } else { self.value(self.i, fmt, o + 8 + c * bits(fmt)); }
                self.i += 1;
            }
            2 => {
                let Some(c) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let Some(j) = self.seek(self.i, true, false, self.syllable(), None) else { return false };
                let (a, b) = (self.u(o + 4) as u16, self.u(o + 6) as u16);
                let (za, zb) = (bits(a), bits(b));
                let second = self.v[j].g;
                let r = if self.u(o) == 1 {
                    let s = o + self.u(o + 10 + c * 2);
                    let (mut lo, mut hi) = (0, self.u(s));
                    loop { if lo >= hi { return false; } let m = (lo + hi) / 2; let r = s + 2 + m * (2 + za + zb); let q = self.u(r) as u16; if q == second { break r + 2; } if q < second { lo = m + 1 } else { hi = m } }
                } else {
                    let (x, y) = (class(f, there(f, o, 8), g.g), class(f, there(f, o, 10), second));
                    let (n, m) = (self.u(o + 12), self.u(o + 14));
                    if x >= n || y >= m { return false; }
                    o + 16 + (x * m + y) * (za + zb)
                };
                self.value(self.i, a, r);
                self.value(j, b, r + za);
                self.i = if b != 0 { j + 1 } else { j };
            }
            3 => {
                // letters of a hand that goes on from one to the next
                let cov = o + self.u(o + 2);
                let Some(c) = f.covered(cov, g.g) else { return false };
                let entry = self.u(o + 6 + c * 4);
                if entry == 0 { return false; }
                let Some(a) = self.seek(self.i, false, false, self.syllable(), None) else { return false };
                let Some(c) = f.covered(cov, self.v[a].g) else { return false };
                let exit = self.u(o + 8 + c * 4);
                if exit == 0 { return false; }
                let ((ex, ey), (nx, ny), b) = (self.anchor(o + exit), self.anchor(o + entry), self.i);
                if self.back {
                    let d = ex + self.p[a].x;
                    self.p[a].adv -= d; self.p[a].x -= d;
                    self.p[b].adv = nx + self.p[b].x;
                } else {
                    self.p[a].adv = ex + self.p[a].x;
                    let d = nx + self.p[b].x;
                    self.p[b].adv -= d; self.p[b].x -= d;
                }
                let (child, parent, y) = if self.props & 1 != 0 { (a, b, ny - ey) } else { (b, a, ey - ny) };
                self.turn(child, parent);
                let q = &mut self.p[child];
                (q.chain, q.to, q.y) = (true, parent as i32 - child as i32, y);
                if self.p[parent].to == child as i32 - parent as i32 { self.p[parent].to = 0; self.p[parent].y = 0; }
                self.i += 1;
            }
            4 | 5 => {
                let Some(m) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let Some(j) = self.below(if k == 4 { o + self.u(o + 4) } else { 0 }) else { return false };
                let Some(b) = f.covered(o + self.u(o + 4), self.v[j].g) else { return false };
                let (n, ms, mut bs) = (self.u(o + 6), o + self.u(o + 8), o + self.u(o + 10));
                let mut row = b;
                if k == 5 {
                    // on the part of the ligature that it was written behind
                    bs += self.u(bs + 2 + b * 2);
                    let parts = self.u(bs);
                    if parts == 0 { return false; }
                    let l = self.v[j].lig;
                    row = if l != 0 && l == g.lig && g.part() > 0 { parts.min(g.part() as usize) - 1 } else { parts - 1 };
                }
                return self.attach(j, ms, m, bs, row, n);
            }
            6 => {
                let Some(m) = f.covered(o + self.u(o + 2), g.g) else { return false };
                let all = self.props;
                self.props &= !14;
                let j = self.seek(self.i, false, false, self.syllable(), None);
                self.props = all;
                let Some(j) = j else { return false };
                let b = self.v[j];
                if !b.is(MARK) { return false; }
                let (ga, gb) = (g.part(), b.part());
                if if g.lig == b.lig { g.lig != 0 && ga != gb } else { !(g.lig > 0 && ga == 0 || b.lig > 0 && gb == 0) } { return false; }
                let Some(c) = f.covered(o + self.u(o + 4), b.g) else { return false };
                return self.attach(j, o + self.u(o + 8), m, o + self.u(o + 10), c, self.u(o + 6));
            }
            7 | 8 => return self.context(o, k == 8),
            _ => return false,
        }
        true
    }
    fn attach(&mut self, j: usize, marks: usize, m: usize, bases: usize, row: usize, n: usize) -> bool {
        let class = self.u(marks + 2 + m * 4);
        let a = self.u(bases + 2 + (row * n + class) * 2);
        if class >= n || a == 0 { return false; }
        let (mark, on) = (self.anchor(marks + self.u(marks + 4 + m * 4)), self.anchor(bases + a));
        self.hang(j, mark, on);
        true
    }
    /// Who hung on somebody else before has that one hang on him now.
    fn turn(&mut self, i: usize, parent: usize) {
        let q = self.p[i];
        if q.to == 0 || !q.chain { return; }
        self.p[i].to = 0;
        let j = i as i32 + q.to;
        if j == parent as i32 || j < 0 || j as usize >= self.p.len() { return; }
        self.turn(j as usize, parent);
        let y = self.p[i].y;
        let p = &mut self.p[j as usize];
        (p.y, p.to, p.chain) = (-y, -q.to, true);
    }
    /// The last step: whatever hangs on another glyph gets its place.
    pub fn settle(&mut self) { for i in 0..self.p.len() { self.follow(i, 0); } }
    fn follow(&mut self, i: usize, deep: u32) {
        let Place { to, chain, .. } = self.p[i];
        if to == 0 || deep > 64 { return; }
        self.p[i].to = 0;
        let j = i as i32 + to;
        if j < 0 || j as usize >= self.p.len() { return; }
        let j = j as usize;
        self.follow(j, deep + 1);
        let on = self.p[j];
        let mut x = if chain { 0 } else { on.x };
        if !chain { if self.back { for k in j + 1..=i { x += self.p[k].adv; } } else { for k in j..i { x -= self.p[k].adv; } } }
        self.p[i].x += x;
        self.p[i].y += on.y;
    }
    /// Would a lookup change these glyphs if they stood alone? `free`: rules that want something around them do not count
    pub fn would(f: &Font, looks: &[Look], g: &[u16], free: bool) -> bool { looks.iter().any(|l| Self::would_one(f, l.at, g, free)) }
    fn would_one(f: &Font, l: usize, g: &[u16], free: bool) -> bool {
        let u = |o| at(f, o);
        (0..u(l + 4)).any(|i| {
            let (mut k, mut o) = (u(l), l + u(l + 6 + i * 2));
            if k == 7 { k = u(o + 2); o += u32b(f.d, o + 4) as usize; }
            let has = |p: usize, x: u16| f.covered(p, x);
            match k {
                1 | 2 | 3 => g.len() == 1 && has(o + u(o + 2), g[0]).is_some(),
                4 => has(o + u(o + 2), g[0]).map_or(false, |c| { let s = o + u(o + 6 + c * 2); (0..u(s)).any(|r| { let e = s + u(s + 2 + r * 2); u(e + 2) == g.len() && (1..g.len()).all(|j| u(e + 2 + j * 2) == g[j] as usize) }) }),
                5 | 6 => {
                    let chain = k == 6;
                    let form = u(o);
                    if form == 3 {
                        let mut p = o + 2;
                        let mut around = 0;
                        if chain { around = u(p); p += 2 + around * 2; }
                        let n = u(p);
                        let inner = if chain { p + 2 } else { p + 4 };
                        if chain { around += u(inner + n * 2); }
                        return !(free && around > 0) && n == g.len() && (0..n).all(|j| has(o + u(inner + j * 2), g[j]).is_some());
                    }
                    let Some(c) = has(o + u(o + 2), g[0]) else { return false };
                    let cd = if form == 1 { 0 } else { there(f, o, if chain { 6 } else { 4 }) };
                    let sets = o + if form == 1 { 4 } else if chain { 10 } else { 6 };
                    let i = if form == 1 { c } else { class(f, cd, g[0]) };
                    if i >= u(sets) || u(sets + 2 + i * 2) == 0 { return false; }
                    let s = o + u(sets + 2 + i * 2);
                    (0..u(s)).any(|r| {
                        let mut p = s + u(s + 2 + r * 2);
                        let mut around = 0;
                        if chain { around = u(p); p += 2 + around * 2; }
                        let n = u(p);
                        let inner = if chain { p + 2 } else { p + 4 };
                        if chain { around += u(inner + n.max(1) * 2 - 2); }
                        !(free && around > 0) && n == g.len() && (1..n).all(|j| { let v = u(inner + j * 2 - 2); if form == 1 { v == g[j] as usize } else { v == class(f, cd, g[j]) } })
                    })
                }
                _ => false,
            }
        })
    }
}
/// Where a table lies that another one names; 0: there is none, and then every glyph is of class 0
fn there(f: &Font, o: usize, k: usize) -> usize { match at(f, o + k) { 0 => 0, x => o + x } }
fn class(f: &Font, t: usize, g: u16) -> usize { if t == 0 { 0 } else { f.class(t, g) } }
fn at(f: &Font, o: usize) -> usize { u16b(f.d, o) as usize }
impl Tables {
    pub fn of(f: &Font) -> Tables {
        let gdef = f.table(b"GDEF");
        let to = |k: usize| if gdef == 0 { 0 } else { match u16b(f.d, gdef + k) { 0 => 0, o => gdef + o as usize } };
        Tables { subst: f.subst, place: f.place, classes: to(4), attach: to(10), sets: if gdef != 0 && u16b(f.d, gdef + 2) >= 2 { to(12) } else { 0 } }
    }
}
