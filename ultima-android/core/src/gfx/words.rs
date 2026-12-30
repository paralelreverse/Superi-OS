// Parts follow ICU (Unicode License), see NOTICE
//! Where words end in scripts that put no space between them: Thai, Lao, Khmer and Burmese. Dictionaries know the words;
//! they are ICU's and lie in the file with the data of all languages. The way through the text is ICU's, too.
use crate::uchar::{self, w32};

/// Words as a tree of bytes. `shift`: what is taken from a character to get its byte
#[derive(Clone, Copy)]
pub struct Words { d: &'static [u8], tree: usize, shift: u32 }
/// A place in the tree: where, and how many bytes of a stretch without branches are left
#[derive(Clone, Copy)]
struct Place(usize, usize);

impl Words {
    /// `d`: a piece of ICU's data file, from its first byte on
    pub fn open(d: &'static [u8]) -> Option<Words> { let h = uchar::w16(d, 0); if w32(d, h + 16) & 7 != 0 { return None; } Some(Words { d, tree: h + w32(d, h), shift: w32(d, h + 20) as u32 & 0x1f_ffff }) }
    fn b(&self, o: usize) -> usize { crate::mem::at(self.d, o, 1); self.d[o] as usize }
    /// A number that begins at `o` (its first byte is `lead`, shifted already), and what follows it. `one`, `two`, `three`: first bytes from which on it has more of them
    fn number(&self, lead: usize, o: usize, base: usize, one: usize, two: usize, three: usize) -> (usize, usize) {
        let b = |k| self.b(o + k);
        if lead < one { (lead - base, o) } else if lead < two { (lead - one << 8 | b(0), o + 1) } else if lead < three { (lead - two << 16 | b(0) << 8 | b(1), o + 2) } else if lead == three { (b(0) << 16 | b(1) << 8 | b(2), o + 3) } else { (b(0) << 24 | b(1) << 16 | b(2) << 8 | b(3), o + 4) }
    }
    fn value(&self, o: usize) -> (usize, usize) { self.number(self.b(o) >> 1, o + 1, 0x10, 0x51, 0x6c, 0x7e) }
    fn step(&self, o: usize) -> (usize, usize) { self.number(self.b(o), o + 1, 0, 0xc0, 0xf0, 0xfe) }
    /// One byte further, if there are words that go on with it
    fn next(&self, p: Place, c: usize) -> Option<Place> {
        let Place(mut o, left) = p;
        if left > 0 { return (self.b(o) == c).then_some(Place(o + 1, left - 1)); }
        loop {
            let n = self.b(o);
            o += 1;
            if n >= 0x20 { if n & 1 != 0 { return None; } o = self.value(o - 1).1; continue; }
            if n >= 0x10 { return (self.b(o) == c).then_some(Place(o + 1, n - 0x10)); }
            // a branch: a search by halves, and the last few one after the other
            let mut k = if n == 0 { o += 1; self.b(o - 1) } else { n } + 1;
            while k > 5 { let less = c < self.b(o); let (d, after) = self.step(o + 1); if less { k >>= 1; o = after + d; } else { k -= k >> 1; o = after; } }
            while k > 1 {
                let hit = self.b(o) == c;
                let last = self.b(o + 1) & 1 != 0;
                if hit && last { return Some(Place(o + 1, 0)); }
                let (d, after) = self.value(o + 1);
                if hit { return Some(Place(after + d, 0)); }
                o = after;
                k -= 1;
            }
            return (self.b(o) == c).then_some(Place(o + 1, 0));
        }
    }
    /// The lengths of all words that begin at `i`, and how many characters were looked at
    fn at(&self, t: &[u16], i: usize) -> (Vec<usize>, usize) {
        let (mut v, mut p, mut n) = (vec![], Place(self.tree, 0), 0);
        for c in &t[i..] {
            n += 1;
            let c = match *c as u32 { 0x200d => 0xff, 0x200c => 0xfe, c if c >= self.shift && c - self.shift < 0xfe => (c - self.shift) as usize, _ => break };
            let Some(q) = self.next(p, c) else { break };
            p = q;
            // a word may end here, and nothing may follow it
            if p.1 == 0 && self.b(p.0) >= 0x20 { if v.len() < 20 { v.push(n); } if self.b(p.0) & 1 != 0 { break; } }
        }
        (v, n)
    }
}
/// The number behind a word in a tree of another kind, which begins at `tree`
pub fn find(d: &'static [u8], tree: usize, word: impl Iterator<Item = u8>) -> Option<usize> {
    let w = Words { d, tree, shift: 0 };
    let mut p = Place(tree, 0);
    for c in word { p = w.next(p, c as usize)?; }
    (p.1 == 0 && w.b(p.0) >= 0x20).then(|| w.value(p.0).0)
}
/// Which of the four a character belongs to
pub fn which(c: u16) -> Option<usize> { match c { 0xe01..=0xe7f => Some(0), 0xe80..=0xeff => Some(1), 0x1780..=0x17ff => Some(2), 0x1000..=0x109f | 0xa9e0..=0xa9ff | 0xaa60..=0xaa7f => Some(3), _ => None } }
pub const FILES: [&str; 4] = ["thaidict", "laodict", "khmerdict", "burmesedict"];

/// The places between the words of `t`, which is all in script `k`
pub fn ends(w: &Words, k: usize, t: &[u16]) -> Vec<usize> {
    let e = t.len();
    let mut v = vec![];
    if e < 4 || k == 0 && e == 4 { return v; }
    let last = |c: u16| match k { 0 => c != 0xe31 && !matches!(c, 0xe40..=0xe44), 1 => !matches!(c, 0xec0..=0xec4), 2 => c != 0x17d2, _ => true };
    let first = |c: u16| match k { 0 => matches!(c, 0xe01..=0xe2e | 0xe40..=0xe44), 1 => matches!(c, 0xe81..=0xeae | 0xedc | 0xedd | 0xec0..=0xec4), 2 => matches!(c, 0x1780..=0x17b3), _ => matches!(c, 0x1000..=0x102a) };
    let mut i = 0;
    while i < e {
        let c = w.at(t, i).0;
        // of several words the one is taken behind which two more fit
        let mut n = c.last().copied().unwrap_or(0);
        if c.len() > 1 && i + n < e {
            'one: for a in c.iter().rev() {
                let s = if i + a < e { w.at(t, i + a).0 } else { vec![] };
                let Some(l) = s.last() else { continue };
                n = *a;
                if i + a + l >= e { break; }
                for b in s.iter().rev() { if i + a + b < e && !w.at(t, i + a + b).0.is_empty() { break 'one; } }
            }
        }
        // what is no word goes with a short one before it, up to where the next one may begin
        if i + n < e && n < 3 {
            let (c, near) = w.at(t, i + n);
            if c.is_empty() && (n == 0 || near < 3) {
                let mut m = n + 1;
                while i + m < e && !(last(t[i + m - 1]) && first(t[i + m]) && !w.at(t, i + m).0.is_empty()) { m += 1; }
                n = m;
            }
        }
        while i + n < e && matches!(uchar::kind(t[i + n] as u32), 6..=8) { n += 1; }
        // two signs of Thai that stand behind a word: it is cut short, it is said twice
        if k == 0 && i + n < e && n > 0 && w.at(t, i + n).0.is_empty() {
            let sign = |c: u16| matches!(c, 0xe2f | 0xe46);
            if t[i + n] == 0xe2f && !sign(t[i + n - 1]) { n += 1; }
            if t.get(i + n) == Some(&0xe46) && t[i + n - 1] != 0xe46 { n += 1; }
        }
        i += n;
        if i < e { v.push(i); }
    }
    v
}
