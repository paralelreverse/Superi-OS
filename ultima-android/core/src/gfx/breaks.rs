// Parts follow ICU (Unicode License) and Android (Apache-2.0), see NOTICE
//! Where a text may be cut: between characters as one sees them, and at the ends of lines. The rules are ICU's; their
//! tables lie in its data file, which the image has anyway, and are read in place. What goes beyond them (addresses,
//! paragraphs with lines of about the same length) behaves like Android's text engine does.
use super::font::unit;
use super::words::{self, ends, which};
use super::hyphen::{cuts, Edit};
use crate::uchar::{w16, w32, Table};

/// The character that ends at `i`, and how many units it takes
fn before(t: &[u16], i: usize) -> (u32, usize) { if i >= 2 && t[i - 1] & 0xfc00 == 0xdc00 && t[i - 2] & 0xfc00 == 0xd800 { unit(t, i - 2) } else { (t[i - 1] as u32, 1) } }


/// One set of rules: a table of states, and one that knows the class of every character.
#[derive(Clone, Copy)]
pub struct Rules { d: &'static [u8], rows: usize, row: usize, head: bool, of: Table }
impl Rules {
    /// `d`: a piece of ICU's data file, from its first byte on
    pub fn open(d: &'static [u8]) -> Option<Rules> {
        if d.len() < 200 { return None; }
        let r = w16(d, 0);
        if w32(d, r) != 0xb1a0 || d[r + 4] != 5 { return None; }
        let (f, t) = (r + w32(d, r + 16), r + w32(d, r + 32));
        Some(Rules { d, rows: f + 16, row: w32(d, f + 4), head: w32(d, f + 8) & 2 != 0, of: Table::new(d, t) })
    }
    fn class(&self, c: u32) -> usize { self.of.get(c) & 0x3fff }
    /// A dictionary should have a look.
    fn spaceless(&self, c: u16) -> bool { self.of.get(c as u32) & 0x4000 != 0 }
    /// The first place after `from` where the rules allow a cut. `from` is such a place itself.
    pub fn next(&self, t: &[u16], from: usize) -> usize {
        if from >= t.len() { return t.len(); }
        let (mut c, n) = unit(t, from);
        let (mut i, mut end) = (from + n, from);
        // places that count only if what comes behind them fits too
        let mut maybe: Vec<(usize, usize)> = vec![];
        let mut r = self.rows + self.row;
        let (mut head, mut over) = (self.head, false);
        loop {
            let k = if head { 2 } else if over { 1 } else { self.class(c) };
            let s = w16(self.d, r + 8 + k * 2);
            r = self.rows + s * self.row;
            let (fits, look) = (w16(self.d, r), w16(self.d, r + 2));
            if fits == 0xffff { if !head { end = i; } } else if fits != 0 { if let Some(m) = maybe.iter().find(|m| m.0 == fits) { return m.1; } }
            if look != 0 { match maybe.iter_mut().find(|m| m.0 == look) { Some(m) => m.1 = i, None => maybe.push((look, i)) } }
            if s == 0 || over { break; }
            if head { head = false; continue; }
            if i < t.len() { let u = unit(t, i); c = u.0; i += u.1; } else { over = true; }
        }
        if end == from { from + n } else { end }
    }
}

// ---- characters as one sees them ----
#[derive(Clone, Copy, PartialEq, Debug)]
enum K { Other, Cr, Lf, Control, Extend, Join, Flag, Ahead, Behind, L, V, T, Lv, Lvt, Picture }
/// What characters are to their neighbours
#[derive(Clone, Copy)]
pub struct Clusters { r: Rules, k: [K; 32] }
impl Clusters {
    /// The numbers of the classes are ICU's own business: one character of each tells them.
    pub fn new(r: Rules) -> Clusters {
        let mut k = [K::Other; 32];
        for (c, x) in [(13, K::Cr), (10, K::Lf), (0, K::Control), (0x300, K::Extend), (0x488, K::Extend), (0x94d, K::Extend), (0x200d, K::Join), (0x1f1e6, K::Flag), (0x600, K::Ahead), (0x903, K::Behind), (0x1100, K::L), (0x1160, K::V), (0x11a8, K::T), (0xac00, K::Lv), (0xac01, K::Lvt), (0x1f600, K::Picture)] {
            if let Some(p) = k.get_mut(r.class(c)) { *p = x; }
        }
        Clusters { r, k }
    }
    fn kind(&self, c: u32) -> K {
        match c {
            // controls that nobody sees belong to the letter before them
            0xad | 0x61c | 0x180e | 0x200b | 0x200e | 0x200f | 0x202a..=0x202e | 0x2060..=0x206f | 0xfeff | 0xe0000..=0xe007f => K::Extend,
            0xe33 => K::Other,
            _ => self.k.get(self.r.class(c)).copied().unwrap_or(K::Other),
        }
    }
    /// May one stand between the characters at `i`? `adv`: how wide each unit from `s` on is; what has a width stands for itself.
    pub fn cut(&self, t: &[u16], adv: Option<&[f32]>, s: usize, e: usize, i: usize) -> bool {
        if i <= s || i >= e { return true; }
        if t[i] & 0xfc00 == 0xdc00 { return t[i - 1] & 0xfc00 != 0xd800; }
        let ((a, n), (b, _)) = (before(&t[s..], i - s), unit(t, i));
        let (ka, kb) = (self.kind(a), self.kind(b));
        if ka == K::Cr && kb == K::Lf { return false; }
        let stop = |k| matches!(k, K::Control | K::Cr | K::Lf);
        if stop(ka) || stop(kb) { return true; }
        if ka == K::L && matches!(kb, K::L | K::V | K::Lv | K::Lvt) || matches!(ka, K::Lv | K::V) && matches!(kb, K::V | K::T) || matches!(ka, K::Lvt | K::T) && kb == K::T { return false; }
        if adv.map_or(false, |v| v[i - s] != 0.) { return true; }
        if matches!(kb, K::Extend | K::Join | K::Behind) || ka == K::Ahead { return false; }
        if ka == K::Join && kb == K::Picture {
            let mut o = i - n;
            while o > s { let (c, m) = before(&t[s..], o - s); o -= m; match self.kind(c) { K::Extend => {} K::Picture => return false, _ => break } }
        }
        if ka == K::Flag && kb == K::Flag {
            // a font that knows the flag has made one picture of the two
            if adv.is_some() { return false; }
            let mut o = i - n;
            let mut before_it = 0;
            while o > s && before_it < 500 { let (c, m) = before(&t[s..], o - s); if self.kind(c) != K::Flag { break; } o -= m; before_it += 1; }
            return before_it % 2 == 1;
        }
        // in scripts of India two letters with such a sign between them are one
        !(matches!(a, 0x94d | 0x9cd | 0xa4d | 0xacd | 0xb4d | 0xbcd | 0xc4d | 0xccd | 0xd4d | 0xdca | 0xeba | 0x1039 | 0x17d2 | 0x1a60 | 0x1b44 | 0x1bab | 0xa8c4 | 0xa9c0 | 0xaaf6) && a >> 7 == b >> 7 && !matches!(b & 0x7f, 0x64..=0x6f))
    }
    /// Where the caret goes. `op`: 0 after, 1 at or after, 2 before, 3 at or before, 4 at `i` or nowhere (-1)
    pub fn cursor(&self, t: &[u16], adv: Option<&[f32]>, s: usize, e: usize, mut i: usize, op: i32) -> i32 {
        let cut = |i| self.cut(t, adv, s, e, i);
        match op {
            0 | 1 => { if op == 0 && i < e { i += 1; } while !cut(i) { i += 1; } }
            2 | 3 => { if op == 2 && i > s { i -= 1; } while !cut(i) { i -= 1; } }
            _ => if !cut(i) { return -1; }
        }
        i as i32
    }
    /// How far the text goes up to `i`; what lies within one glyph gets an equal share of it. `adv` begins at `base`.
    fn reach(&self, t: &[u16], adv: &[f32], base: usize, s: usize, e: usize, i: usize) -> f32 {
        let (mut x, mut last, mut w) = (0f32, s, 0f32);
        for k in s..i { let a = adv[k - base]; if a != 0. { x += a; last = k; w = a; } }
        if i < e && adv[i - base] == 0. {
            let next = (i + 1..e).find(|k| adv[k - base] != 0.).unwrap_or(e);
            let (mut all, mut after) = (0, 0);
            for k in last..next { if self.cut(t, Some(&adv[s - base..]), s, e, k) { all += 1; if k >= i { after += 1; } } }
            if all > 0 { x -= w * after as f32 / all as f32; }
        }
        x
    }
    /// Where the caret is before unit `i` of `t[s..e]`
    pub fn caret(&self, t: &[u16], adv: &[f32], s: usize, e: usize, i: usize) -> f32 { self.reach(t, adv, s, s, e, i) }
    /// The place for the caret that is nearest to `want`
    pub fn nearest(&self, t: &[u16], adv: &[f32], s: usize, e: usize, want: f32) -> usize {
        let (mut x, mut xl, mut xs, mut last, mut from) = (0f32, 0f32, 0f32, s, s);
        for i in s..e {
            if self.cut(t, Some(adv), s, e, i) { from = last; xs = xl; }
            let w = adv[i - s];
            if w != 0. { last = i; xl = x; x += w; if x > want { break; } }
        }
        let (mut best, mut far) = (from, f32::MAX);
        for i in from..=e {
            if !self.cut(t, Some(adv), s, e, i) { continue; }
            let d = self.reach(t, adv, s, from, e, i) + xs - want;
            if d.abs() < far { far = d.abs(); best = i; }
            if d >= 0. { break; }
        }
        best
    }
}

// ---- lines ----
/// Dictionaries for scripts without spaces, in the order of words.rs
pub type Books = [Option<words::Words>; 4];
/// Places where a line may end: ICU's rules, except inside addresses, where they would cut in the wrong places.
struct Words<'a> { t: &'a [u16], r: Option<Rules>, books: Books, /* more places before the next one, from words without spaces; the nearest one is the last */ more: Vec<usize>, /* a place of the rules, and the one behind it */ b: (usize, usize), last: usize, cur: usize, scan: usize, address: bool, hyphens: bool }
impl<'a> Words<'a> {
    fn new(t: &'a [u16], hyphens: bool, books: Books) -> Words<'a> { Words { t, r: None, books, more: vec![], b: (0, 0), last: 0, cur: 0, scan: 0, address: false, hyphens } }
    /// Rules for the text from `from` on. The answer is the first place behind it.
    fn start(&mut self, from: usize, r: Option<Rules>) -> usize {
        self.r = r;
        let at = if self.address { self.scan } else { from };
        self.b = (at, at);
        self.more.clear();
        if !self.address { self.cur = from; self.last = from; self.scan = from; self.next(); }
        self.cur
    }
    fn after(&mut self, i: usize) -> usize {
        while self.b.1 <= i && self.b.1 < self.t.len() {
            let a = self.b.1;
            if let Some(n) = self.more.pop() { self.b = (a, n); continue; }
            // without rules lines end after spaces
            self.b = (a, match &self.r { Some(r) => r.next(self.t, a), None => (a + 1..self.t.len()).find(|k| self.t[k - 1] == 32 && self.t[*k] != 32).unwrap_or(self.t.len()) });
            self.apart();
        }
        self.b.1
    }
    /// Lines may end between words that have no spaces between them.
    fn apart(&mut self) {
        let (a, e) = self.b;
        let Some(r) = self.r.filter(|_| self.books.iter().any(|b| b.is_some())) else { return };
        let of = |c: u16| which(c).filter(|_| r.spaceless(c));
        let mut i = a;
        while i < e {
            let Some(k) = of(self.t[i]) else { i += 1; continue };
            let n = (i..e).find(|j| of(self.t[*j]) != Some(k)).unwrap_or(e);
            if let Some(b) = &self.books[k] { self.more.extend(ends(b, k, &self.t[i..n]).into_iter().map(|x| x + i)); }
            i = n;
        }
        if self.more.is_empty() { return; }
        self.more.push(e);
        self.more.reverse();
        self.b.1 = self.more.pop().unwrap();
    }
    /// Places that the rules allow and Android does not
    fn good(&self, i: usize) -> bool { i >= self.t.len() || match self.t[i - 1] { 0x2d | 0x58a | 0x5be | 0x1400 | 0x2010 | 0x2013 | 0x2027 | 0x2e17 | 0x2e40 => self.hyphens, 0xad | 0x1039 => false, _ => true } }
    /// Does an address of a page or of a mailbox begin here?
    fn look(&mut self) {
        let mut state = 0; // 1: an @, 2: a colon, 3: one slash behind it, 4: two
        let mut i = self.last;
        while i < self.t.len() && self.t[i] > 32 && self.t[i] <= 0x7e {
            let c = self.t[i];
            state = match (state, c) { (0, 0x40) => 1, (0, 0x3a) => 2, (2 | 3, 0x2f) => state + 1, (2 | 3, _) => 0, _ => state };
            i += 1;
        }
        self.address = state == 1 || state == 4;
        // marks on its last letter belong to it
        if self.address { let n = self.after(i); if self.b.0 != i && i < self.t.len() { i = n; } }
        self.scan = i;
    }
    fn inside(&self) -> usize {
        let is = |c: u16, of: &[u8]| c < 128 && of.contains(&(c as u8));
        let mut p = self.t[self.last];
        for i in self.last + 1..self.scan {
            if is(p, b":=&") || p == 0x2f && i >= self.last + 2 && self.t[i - 2] == 0x2f { return i; }
            let c = self.t[i];
            if p != 0x2d && (is(c, b"~.,-_?#%=&") || c == 0x2f && p != 0x2f && !(i + 1 < self.scan && self.t[i + 1] == 0x2f)) { return i; }
            p = c;
        }
        self.scan
    }
    fn next(&mut self) -> usize {
        self.last = self.cur;
        if self.last >= self.scan { self.look(); }
        self.cur = if self.address { self.inside() } else { let mut i = self.after(self.last); while !self.good(i) { i = self.after(i); } i };
        self.cur
    }
    /// A place inside of an address is a bad one.
    fn bad(&self) -> bool { self.address && self.cur < self.scan }
}
/// A part of the text in one style. `cut`: lines may end in it. `size`: of its letters; `hyphen`: how wide one is; `lang`: how words are cut in the middle (`hyphen::cuts`)
pub struct Part { pub from: usize, pub to: usize, pub cut: bool, pub size: f32, pub rules: u8, pub hyphen: f32, pub lang: u8 }
/// `edit`: if a word goes on in the next line
pub struct Line { pub end: usize, pub width: f32, pub edit: Option<Edit> }
/// What is known of a paragraph. `width`: of a line, by its number; `min`: the smallest of them; `tab`: where the next one leads to;
/// `rules`: by the number in the parts; `full`: hyphenation as Android counts it (0 none, 1 normal, 2 full); `just`: spaces may shrink
pub struct Para<'a> { pub t: &'a [u16], pub adv: &'a [f32], pub parts: &'a [Part], pub width: &'a dyn Fn(usize) -> f32, pub min: f32, pub tab: &'a dyn Fn(f32) -> f32, pub rules: &'a dyn Fn(u8) -> Option<Rules>, pub books: Books, pub full: i32, pub just: bool }
/// Spaces that are not there when a line ends with them
fn gone(c: u16) -> bool { matches!(c, 10 | 32 | 0x1680 | 0x2000..=0x2006 | 0x2008..=0x200a | 0x205f | 0x3000) }
impl Para<'_> {
    /// `plan`: 0 fills one line after the other, 1 looks at the whole paragraph, 2 also at its last line
    pub fn lines(&self, plan: i32) -> Vec<Line> { if self.t.is_empty() { vec![] } else if plan == 0 || self.t.contains(&9) { self.simple() } else { self.fair(plan == 2) } }
    fn simple(&self) -> Vec<Line> {
        let mut v: Vec<Line> = vec![];
        let mut w = Words::new(self.t, self.full != 0, self.books);
        // how long the line is, without and with the spaces at its end
        let (mut line, mut sum) = (0f64, 0f64);
        let mut max = (self.width)(0) as f64;
        // the last word that fits: its end, both lengths there, is that inside of an address?
        let mut word: Option<(usize, f64, f64, bool)> = None;
        let (mut next, mut rules) = (0, None);
        for p in self.parts {
            if rules != Some(p.rules) { next = w.start(p.from, (self.rules)(p.rules)); rules = Some(p.rules); }
            for i in p.from..p.to {
                if self.t[i] == 9 { sum = (self.tab)(sum as f32) as f64; line = sum; } else { sum += self.adv[i] as f64; if !gone(self.t[i]) { line = sum; } }
                if i + 1 != next { continue; }
                if p.cut || next == p.to {
                    let mut done = false;
                    while line > max && !done {
                        if let Some((at, l, s, _)) = word.take() { v.push(Line { end: at, width: l as f32, edit: None }); line -= s; sum -= s; }
                        else {
                            // one word is longer than the line: as many characters as there is room for
                            let from = v.last().map_or(0, |l| l.end);
                            // or up to a soft hyphen: other cuts are not for this way
                            if self.full != 0 {
                                let mut x: Vec<f64> = vec![0.];
                                for k in from..=i { x.push(x[k - from] + self.adv[k] as f64); }
                                let of = |k: usize| self.parts.iter().rev().find(|p| p.from < k).map_or(0., |p| p.hyphen as f64);
                                if let Some((k, e)) = cuts(&self.t[from..=i], 0).into_iter().rev().find(|c| x[c.0] + if c.1.end == 0 { 0. } else { of(from + c.0) } <= max) {
                                    v.push(Line { end: from + k, width: (x[k] + if e.end == 0 { 0. } else { of(from + k) }) as f32, edit: Some(e) });
                                    line -= x[k]; sum -= x[k];
                                    max = (self.width)(v.len()) as f64;
                                    continue;
                                }
                            }
                            let (mut x, mut k) = (self.adv[from] as f64, from + 1);
                            while k <= i { let a = self.adv[k] as f64; if a != 0. && x + a > max { break; } x += a; k += 1; }
                            if k > i { v.push(Line { end: i + 1, width: line as f32, edit: None }); line = 0.; sum = 0.; done = true; } else { v.push(Line { end: k, width: x as f32, edit: None }); line -= x; sum -= x; }
                        }
                        max = (self.width)(v.len()) as f64;
                    }
                    if !done && word.map_or(true, |x| x.3 || !w.bad()) { word = Some((i + 1, line, sum, w.bad())); }
                }
                next = w.next();
            }
        }
        if let Some((at, ..)) = word { if v.last().map_or(0, |l| l.end) != self.t.len() { v.push(Line { end: at, width: line as f32, edit: None }); } }
        v
    }
    /// The way that wastes least: of all places to end a line those with the smallest sum of squares of the empty space
    fn fair(&self, last_too: bool) -> Vec<Line> {
        // the text up to a place, if the line goes on there and if it ends there; the price; spaces so far in both cases
        struct Place { at: usize, on: f64, end: f64, price: f32, spaces: (u32, u32), edit: Option<Edit> }
        let mut c = vec![Place { at: 0, on: 0., end: 0., price: 0., spaces: (0, 0), edit: None }];
        let mut w = Words::new(self.t, self.full != 0, self.books);
        let (mut sum, mut line, mut word, mut spaces, mut space) = (0f64, 0f64, 0f64, (0u32, 0u32), 0f32);
        let (mut next, mut prev, mut rules) = (0, 0, None);
        let mut each = 0f32;
        for p in self.parts {
            let mut price = 0f32;
            if p.cut {
                price = 0.5 * p.size * (self.width)(0) * if self.full == 1 { 4. } else { 1. };
                if self.just { price *= 0.25; } else { each = each.max(price * 2.); }
            }
            if rules != Some(p.rules) { next = w.start(p.from, (self.rules)(p.rules)); rules = Some(p.rules); }
            for i in p.from..p.to {
                if i == next { if p.cut || i + 1 == p.to { prev = next; word = sum; } next = w.next(); }
                let (ch, a) = (self.t[i], self.adv[i]);
                if ch == 32 || ch == 0xa0 { spaces.0 += 1; space = a; }
                sum += a as f64;
                if !gone(ch) { spaces.1 = spaces.0; line = sum; }
                if i + 1 != next { continue; }
                let within = if self.full != 0 && p.cut && !w.address { cuts(&self.t[prev..next], p.lang) } else { vec![] };
                let long = line - word > self.min as f64;
                if long || !within.is_empty() {
                    let mut x = self.adv[prev] as f64;
                    for k in prev + 1..next {
                        let a = self.adv[k];
                        if let Some(e) = within.iter().find(|c| c.0 == k - prev) { c.push(Place { at: k, on: word + x, end: word + x + if e.1.end == 0 { 0. } else { p.hyphen as f64 }, price, spaces: (spaces.1, spaces.1), edit: Some(e.1) }); }
                        else if long && a != 0. { c.push(Place { at: k, on: word + x, end: word + x, price: 1e10, spaces: (spaces.1, spaces.1), edit: None }); }
                        x += a as f64;
                    }
                }
                if p.cut || i + 1 == p.to || self.adv[i + 1] > 0. { c.push(Place { at: i + 1, on: sum, end: line, price: if w.bad() { price } else { 0. }, spaces, edit: None }); }
            }
        }
        let shrink = if self.just { space / 3. } else { 0. };
        // for each place: the price of getting there, where its line begins, how many lines there are
        let mut b: Vec<(f32, u32, u32)> = Vec::with_capacity(c.len());
        b.push((0., 0, 0));
        let mut from = 0;
        for i in 1..c.len() {
            let end = i == c.len() - 1;
            let (mut best, mut prev) = (f32::MAX, 0);
            let mut n = b[from].2;
            let mut width = (self.width)(n as usize);
            let mut left = c[i].end - width as f64;
            let mut hope = 0f32;
            for j in from..i {
                if b[j].2 != n { n = b[j].2; let x = (self.width)(n as usize); if x != width { left = c[i].end - width as f64; hope = 0.; width = x; } }
                if b[j].0 + hope >= best { continue; }
                let d = (c[j].on - left) as f32;
                let (mut waste, mut more) = (0f32, 0f32);
                if (end || !self.just) && d < 0. { waste = 1e12; }
                else if end && !last_too { more = 4. * c[j].price; }
                else { waste = d * d; if d < 0. { if -d < shrink * (c[i].spaces.1 as f32 - c[j].spaces.0 as f32) { waste *= 4.; } else { waste = 1e12; } } }
                if d < 0. { from = j + 1; } else { hope = waste; }
                let s = b[j].0 + waste + more;
                if s <= best { best = s; prev = j; }
            }
            b.push((best + c[i].price + each, prev as u32, b[prev].2 + 1));
        }
        let mut v = vec![];
        let mut i = c.len() - 1;
        while i > 0 { let p = b[i].1 as usize; v.push(Line { end: c[i].at, width: (c[i].end - c[p].on) as f32, edit: c[i].edit }); i = p; }
        v.reverse();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Needs a system image: TINYDROID_SYS=<image>
    fn rules(n: &str) -> Option<Rules> {
        let p = std::env::var("TINYDROID_SYS").ok()?;
        let d: &'static [u8] = Box::leak(std::fs::read(p + "/apex/com.android.i18n/etc/icu/icudt66l.dat").unwrap().into_boxed_slice());
        Some(Rules::open(crate::natives::bundle::item(d, &format!("brkitr/{n}.brk")).unwrap()).unwrap())
    }
    fn u(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
    #[test]
    fn letters() {
        let Some(r) = rules("char") else { return };
        let k = Clusters::new(r);
        let all = |s: &str| { let t = u(s); (0..=t.len()).filter(|i| k.cut(&t, None, 0, t.len(), *i)).collect::<Vec<_>>() };
        assert_eq!(all("abc"), [0, 1, 2, 3]);
        assert_eq!(all("e\u{301}x"), [0, 2, 3]);
        assert_eq!(all("a\r\nb"), [0, 1, 3, 4]);
        // a family, a hand with a colour, two flags
        assert_eq!(all("👨\u{200d}👩\u{200d}👧!"), [0, 8, 9]);
        assert_eq!(all("👍🏽👍"), [0, 4, 6]);
        assert_eq!(all("🇮🇩🇺🇸"), [0, 4, 8]);
        assert_eq!(all("한\u{1112}\u{1161}\u{11ab}"), [0, 1, 4]);
        assert_eq!(all("ก็ขำ"), [0, 2, 3, 4]);
        // without rules of its own the same as ICU says, one after the other
        let t = u("naïve 👨\u{200d}👩\u{200d}👧🇮🇩x");
        let mut i = 0;
        while i < t.len() { let n = r.next(&t, i); assert_eq!(k.cursor(&t, None, 0, t.len(), i, 0), n as i32); i = n; }
        assert_eq!(k.cursor(&t, None, 0, t.len(), t.len() - 1, 2), t.len() as i32 - 5);
        assert_eq!(k.cursor(&t, None, 0, t.len(), t.len() - 2, 4), -1);
    }
    fn lines(s: &str, chars: usize, plan: i32, r: &str) -> Vec<String> { lines_cut(s, chars, plan, r, 0) }
    fn lines_cut(s: &str, chars: usize, plan: i32, r: &str, full: i32) -> Vec<String> {
        let t = u(s);
        let adv: Vec<f32> = t.iter().map(|c| if c & 0xfc00 == 0xdc00 || *c == 0xad { 0. } else { 1. }).collect();
        let r = rules(r);
        let p = Para { t: &t, adv: &adv, parts: &[Part { from: 0, to: t.len(), cut: true, size: 1., rules: 0, hyphen: 1., lang: 1 }], width: &|_| chars as f32, min: chars as f32, tab: &|x| (x / 4.).floor() * 4. + 4., rules: &|_| r, books: Default::default(), full, just: false };
        let mut a = 0;
        p.lines(plan).iter().map(|l| { let s = String::from_utf16_lossy(&t[a..l.end]) + if l.edit.is_some() { "=" } else { "" }; a = l.end; s }).collect()
    }
    #[test]
    fn paragraphs() {
        if rules("line").is_none() { return; }
        assert_eq!(lines("one two three", 7, 0, "line"), ["one two ", "three"]);
        assert_eq!(lines("onetwothree", 4, 0, "line"), ["onet", "woth", "ree"]);
        assert_eq!(lines("a onetwothree", 4, 0, "line"), ["a ", "onet", "woth", "ree"]);
        assert_eq!(lines("onetwothree", 4, 1, "line"), ["onet", "woth", "ree"]);
        // no line ends after a hyphen unless words may be cut
        assert_eq!(lines("well known-thing x", 12, 0, "line"), ["well ", "known-thing ", "x"]);
        // addresses are cut before what separates their parts, but rather not at all
        assert_eq!(lines("see http://a.bc/defgh now", 13, 0, "line"), ["see ", "http://a.bc", "/defgh now"]);
        assert_eq!(lines("バッテリーセーバー", 8, 0, "line"), ["バッテリーセー", "バー"]);
        assert_eq!(lines("漢字。漢字", 2, 0, "line"), ["漢", "字。", "漢字"]);
        // the whole paragraph in view: "aaa bb cc" does not leave one word alone
        assert_eq!(lines("aaa bb cc ddddd", 6, 0, "line"), ["aaa bb ", "cc ", "ddddd"]);
        assert_eq!(lines("aaa bb cc ddddd", 6, 1, "line"), ["aaa ", "bb cc ", "ddddd"]);
        // words that go on in the next line
        assert_eq!(lines_cut("ab\u{ad}c de\u{ad}fg hi\u{ad}jkl", 4, 0, "line", 1), ["ab\u{ad}c ", "de\u{ad}fg ", "hi\u{ad}=", "jkl"]);
        assert_eq!(lines_cut("the hyphenation of words", 10, 0, "line", 2), ["the ", "hyphenatio", "n of words"]);
        assert_eq!(lines_cut("the hyphenation of words", 11, 1, "line", 2), ["the hyphen=", "ation of ", "words"]);
        assert_eq!(lines("the hyphenation of words", 11, 1, "line"), ["the ", "hyphenation ", "of words"]);
        assert_eq!(lines("", 6, 1, "line"), Vec::<String>::new());
        assert_eq!(lines("a\tb", 5, 1, "line"), ["a\tb"]);
    }
    #[test]
    fn widths() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        crate::uchar::open(Box::leak(std::fs::read(p + "/apex/com.android.i18n/etc/icu/icudt66l.dat").unwrap().into_boxed_slice())).unwrap();
        for (c, w) in [('a', 4), ('§', 1), ('é', 1), ('ﾊ', 2), ('Ａ', 3), ('漢', 5), ('한', 5), ('ب', 0), ('😀', 5)] { assert_eq!(crate::uchar::wide(c as u32), w, "{c}"); }
    }
    #[test]
    fn carets() {
        let Some(r) = rules("char") else { return };
        let k = Clusters::new(r);
        // "ffi" as one glyph, 9 wide: a third for each letter
        let t = u("affib");
        let adv = [4., 9., 0., 0., 5.];
        assert_eq!((0..=5).map(|i| k.caret(&t, &adv, 0, 5, i)).collect::<Vec<_>>(), [0., 4., 7., 10., 13., 18.]);
        assert_eq!([0., 3., 6., 8.6, 12., 17., 90.].map(|x| k.nearest(&t, &adv, 0, 5, x)), [0, 1, 2, 3, 4, 5, 5]);
    }
    /// Where lines of a file may end, for a comparison with ICU: TINYDROID_SYS=<image> TINYDROID_WORDS=<file>
    #[test]
    fn spaceless() {
        let (Ok(p), Ok(l)) = (std::env::var("TINYDROID_SYS"), std::env::var("TINYDROID_WORDS")) else { return };
        let map = |n: &str| -> &'static [u8] { Box::leak(std::fs::read(format!("{p}/apex/com.android.i18n/etc/icu/{n}66l.dat")).unwrap().into_boxed_slice()) };
        let (first, world) = (map("icudt"), map("world"));
        crate::uchar::open(first).unwrap();
        let r = Rules::open(crate::natives::bundle::item(first, "brkitr/line.brk").unwrap());
        let books: Books = words::FILES.map(|f| words::Words::open(crate::natives::bundle::item(world, &format!("brkitr/{f}.dict")).unwrap()));
        for l in std::fs::read_to_string(l).unwrap().lines() {
            let t: Vec<u16> = l.encode_utf16().collect();
            let mut w = Words { r, ..Words::new(&t, true, books) };
            let mut i = 0;
            while i < t.len() { i = w.after(i); print!("{i} "); }
            println!("<");
        }
    }
}
