//! What the numbers in DEX files stand for.
//!
//! Code names a class, a method or a field by its number in the file it comes from. What that is follows from names, and the answers are kept here: for a class
//! or a method the number of its record + 1, for an instance field its offset, for a static field its place (`Slots` in class.rs) once its class is initialized.
//! An app asks for some hundred thousand of them while it opens, and goes on with a part of that. So what nobody has asked for in a while is forgotten. Whoever
//! needs it after all finds it out again, in about a microsecond, and it is the same as before: a name that a loader has led to a class leads to that one for good.
//!
//! All numbers of all files stand in one row (`Dex::first`). A hash of the place in it says in which line of the table the answer is. A line is 16 words, what a
//! processor fetches at once. A word has the rest of the hash, the answer, and in the last two bits whether it was used since the last turn, and before that one.
//! When a line is full, whoever was not used for longest goes. The table gets larger when many are new since the last turn, for they push others out, and smaller
//! when most of it is not in use.
//!
//! In front of it is a small table with the answers of late, where the interpreter looks first. It is emptied at every turn, so that the other one hears of all
//! who are used; near.rs writes down who they are.
use crate::class::*;
use crate::dex::Dex;
use crate::vm::*;

/// What a number in a DEX file is of
pub const TYPE: usize = 0;
pub const METHOD: usize = 1;
/// Instance fields and static ones have the same numbers in a file, but not here.
pub const FIELD: usize = 2;
pub const STATIC: usize = 3;

const FRONT: u32 = 13;
/// Until the app is there the one in front is small: almost everybody is asked for once then, but whoever is asked for again is so soon
const EARLY: u32 = 11;
/// 16 KB at least, 512 KB at most
const LEAST: u32 = 8;
const MOST: u32 = 13;

#[derive(Clone, Copy)]
#[repr(align(64))]
struct Line([u32; 16]);
const ODD: u32 = 0x9e37_79b1;
/// ODD * BACK = 1
const BACK: u32 = { let (mut x, mut k) = (ODD, 0); while k < 5 { x = x.wrapping_mul(2u32.wrapping_sub(ODD.wrapping_mul(x))); k += 1; } x };

pub struct Answers {
    front: Box<[(u32, u32)]>, shift: u32,
    lines: Box<[Line]>,
    /// so many bits have the places in the row, and the numbers of lines (`most`: at most)
    key: u32, line: u32, most: u32,
    /// the first place in the row that is free
    next: u32,
    /// so many answers have come since the last turn
    new: u32,
}
#[inline(always)]
fn place(k: u32, shift: u32) -> usize { (k.wrapping_mul(ODD) >> shift) as usize }
/// Which word has `want` in its upper bits, and an answer below them, where numbers up to `end` fit?
#[inline(always)]
fn find(l: &[u32; 16], want: u32, end: u32) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        // 0 < (word ^ want) < end, four at a time: there is only a comparison with signs
        let (w, e, one) = (_mm_set1_epi32(want as i32), _mm_set1_epi32((end - 1 ^ 1 << 31) as i32), _mm_set1_epi32(i32::MAX));
        let four = |i: usize| _mm_cmpgt_epi32(e, _mm_add_epi32(_mm_xor_si128(_mm_loadu_si128(l.as_ptr().add(i * 4) as *const __m128i), w), one));
        let m = _mm_movemask_epi8(_mm_packs_epi16(_mm_packs_epi32(four(0), four(1)), _mm_packs_epi32(four(2), four(3))));
        if m == 0 { None } else { Some(m.trailing_zeros() as usize) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    slow(l, want, end)
}
#[cfg(any(test, not(target_arch = "x86_64")))]
fn slow(l: &[u32; 16], want: u32, end: u32) -> Option<usize> { l.iter().position(|w| (w ^ want).wrapping_sub(1) < end - 1) }

impl Answers {
    pub fn new() -> Answers {
        #[allow(unused_mut)]
        let mut a = Answers { front: vec![(0, 0); 1 << EARLY].into(), shift: 32 - EARLY, lines: vec![Line([0; 16]); 1 << LEAST].into(), key: 20, line: LEAST, most: MOST, next: 1, new: 0 };
        // for tests: so small that everything is forgotten again and again
        #[cfg(feature = "trace")]
        if let Some(n) = std::env::var("TINYDROID_ANSWERS").ok().and_then(|n| n.parse().ok()) { a.most = n; a.size(a.key, n); }
        a
    }
    #[cfg(feature = "trace")]
    pub fn places(&self) -> Vec<(usize, usize)> { vec![(self.lines.as_ptr() as usize, self.lines.len() * 64)] }
    #[cfg(feature = "trace")]
    pub fn front(&self) -> Vec<(usize, usize)> { vec![(self.front.as_ptr() as usize, self.front.len() * 8)] }
    pub fn report(&self) -> String {
        let n = |f: fn(u32) -> bool| self.lines.iter().flat_map(|l| l.0).filter(|w| *w != 0 && f(*w & 3)).count();
        format!("answers {} ({} of late, {} just before) in {} KiB, for {} numbers", n(|_| true), n(|a| a == 3), n(|a| a == 1), self.lines.len() >> 4, self.next - 1)
    }
    /// The places of one more file in the row: from where on those of its classes, methods and fields are, and once more those of the fields
    pub fn room(&mut self, n: [u32; 4]) -> [u32; 4] {
        let first = n.map(|n| { let at = self.next; self.next = at.checked_add(n).expect("too many DEX files"); at });
        let key = 32 - self.next.leading_zeros();
        if key > self.key { self.size(key, self.line); }
        first
    }
    /// The line of place k, and what its word begins with
    #[inline(always)]
    fn at(&self, k: u32) -> (usize, u32) { let h = k.wrapping_mul(ODD) << 32 - self.key; ((h >> 32 - self.line) as usize, h << self.line) }
    /// So much has room below that, with the two bits
    #[inline(always)]
    fn end(&self) -> u32 { 1 << 32 + self.line - self.key }
    #[inline]
    fn get(&mut self, k: u32) -> u32 {
        let ((l, want), end) = (self.at(k), self.end());
        let l = &mut self.lines[l].0;
        match find(l, want, end) { Some(i) => { l[i] |= 3; (l[i] & end - 1) >> 2 } None => 0 }
    }
    fn put(&mut self, k: u32, v: u32) {
        // large numbers want more room, and that is there when there are more lines
        while v >= self.end() >> 2 { if self.line >= self.most.max(MOST) { return; } self.size(self.key, self.line + 1); }
        let room = self.lines.len() as u32 * 16;
        if self.line < self.most { if self.new >= room / 2 { self.size(self.key, self.line + 1); } } else if self.new >= room / 4 { self.turn(); }
        self.new += 1;
        self.set(k, v, 3);
    }
    /// It takes an empty place, or that of whoever was not used for longest, unless that one was used later than this.
    fn set(&mut self, k: u32, v: u32, age: u32) {
        let ((l, want), end, from) = (self.at(k), self.end(), self.new as usize);
        let l = &mut self.lines[l].0;
        let i = find(l, want, end).unwrap_or_else(|| (0..16).map(|i| i + from & 15).min_by_key(|i| if l[*i] == 0 { 0 } else { 1 + (l[*i] & 3) }).unwrap());
        if l[i] & 3 <= age { l[i] = want | v << 2 | age; }
    }
    /// The same answers in so many lines, for places with so many bits
    fn size(&mut self, key: u32, line: u32) {
        let (rest, was) = (self.key - self.line, (self.key, self.line));
        let old = std::mem::replace(&mut self.lines, vec![Line([0; 16]); 1 << line].into());
        (self.key, self.line) = (key, line);
        for (i, l) in old.iter().enumerate() {
            for w in l.0.into_iter().filter(|w| *w != 0) {
                let h = (i as u32) << rest | w >> 32 - rest;
                let (k, v) = (h.wrapping_mul(BACK) & !0 >> 32 - was.0, (w & !0 >> rest) >> 2);
                if v < self.end() >> 2 { self.set(k, v, w & 3); }
            }
        }
    }
    /// Those that are not asked for from now on are the first ones to go, after the next time.
    pub fn turn(&mut self) {
        let (mut used, mut top) = (0, 0);
        let end = self.end();
        for w in self.lines.iter_mut().flat_map(|l| &mut l.0) {
            if *w & 3 != 0 { used += 1; top = top.max(*w & end - 1); }
            *w = *w & !3 | *w >> 1 & 1;
        }
        let (new, room) = (std::mem::take(&mut self.new) as usize, self.lines.len() * 16);
        if used * 3 < room && new * 4 < room && top < end / 2 && self.line > LEAST.min(self.most) { self.size(self.key, self.line - 1); }
        self.front.fill((0, 0));
    }
    /// The app is there: from now on it pays to have more in front.
    pub fn wide(&mut self) { (self.front, self.shift) = (vec![(0, 0); 1 << FRONT].into(), 32 - FRONT); }
}
impl Vm {
    /// What number i of this kind in this file stands for, see above. 0: nobody has asked for it, or not for a while. `resolve_type` and the others know
    #[inline(always)]
    pub fn known(&mut self, d: &'static Dex, kind: usize, i: u32) -> u32 {
        let k = d.first[kind] + i;
        let s = place(k, self.answers.shift);
        debug_assert!(s < self.answers.front.len());
        let e = unsafe { *self.answers.front.get_unchecked(s) };
        if e.0 == k { e.1 } else { self.ask(d, kind, i, k, s) }
    }
    #[inline(never)]
    fn ask(&mut self, d: &'static Dex, kind: usize, i: u32, k: u32, s: usize) -> u32 {
        let v = self.answers.get(k);
        if v != 0 { self.keep(d, kind, i, k, s, v); }
        v
    }
    /// The same for whoever is only curious: near.rs does not hear of it
    pub fn heard(&mut self, d: &'static Dex, kind: usize, i: u32) -> u32 {
        let k = d.first[kind] + i;
        let e = self.answers.front[place(k, self.answers.shift)];
        if e.0 == k { e.1 } else { self.answers.get(k) }
    }
    /// The answer is v, and who asks for it next finds it at once.
    pub fn learn(&mut self, d: &'static Dex, kind: usize, i: u32, v: u32) {
        let k = d.first[kind] + i;
        self.answers.put(k, v);
        self.keep(d, kind, i, k, place(k, self.answers.shift), v);
    }
    #[inline(always)]
    fn keep(&mut self, d: &'static Dex, kind: usize, i: u32, k: u32, s: usize, v: u32) {
        self.answers.front[s] = (k, v);
        if self.near.on { self.used(d, kind, i, v); }
    }
    /// Whose records are in use because of that? (Where an instance field lies nobody asks its class.)
    #[inline(never)]
    fn used(&mut self, d: &'static Dex, kind: usize, i: u32, v: u32) {
        match kind {
            TYPE => self.mark(v - 1, NONE),
            METHOD => self.mark(NONE, v - 1),
            STATIC => { let c = self.heard(d, TYPE, d.field_id(i).0); if c != 0 { self.mark(c - 1, NONE); } }
            _ => {}
        }
    }
    /// The method that this number stands for, if its class is there
    pub fn meant(&mut self, d: &'static Dex, i: u32) -> Option<MethodId> {
        match self.heard(d, METHOD, i) { 0 => { self.there(d, d.method_id(i).0)?; self.resolve_method(d, i).ok() } m => Some(m - 1) }
    }
    /// The class that this type stands for, if it is there: it is not loaded for this
    pub fn there(&mut self, d: &'static Dex, t: u32) -> Option<ClassId> {
        let c = self.heard(d, TYPE, t);
        if c != 0 { return Some(c - 1); }
        let s = d.type_desc(t);
        let h = crate::dex::hash_bytes(s);
        self.find_loaded(s, h, d.loader).or_else(|| self.find_loaded(s, h, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn few(key: u32, line: u32) -> Answers { let mut a = Answers::new(); (a.most, a.next) = (MOST, 1 << key - 1); a.lines = vec![Line([0; 16]); 1 << line].into(); (a.key, a.line) = (key, line); a }
    #[test]
    fn a_word_is_found() {
        let mut x = 1u32;
        let mut next = || { x = x.wrapping_mul(0x5851_f42d).wrapping_add(0x1405_7b7f).rotate_left(11); x };
        for n in 0..200_000 {
            let end = 1u32 << 12 + next() % 19;
            let want = next() & !(end - 1);
            let l: [u32; 16] = std::array::from_fn(|_| match next() % 5 { 0 => 0, 1 => want | next() & end - 1, 2 => want, 3 => want ^ end, _ => next() });
            assert_eq!(find(&l, want, end), slow(&l, want, end), "{n}: {l:x?} {want:x} {end:x}");
        }
        assert_eq!(ODD.wrapping_mul(BACK), 1);
    }
    #[test]
    fn answers_stay_right() {
        // whatever is asked for, in whatever order, and however large the table becomes: the answer is right, or there is none
        for (key, line, most) in [(20, 3, 3), (21, 8, 10), (24, 9, 13), (23, 1, 5), (30, 12, 13)] {
            let mut a = few(key, line);
            a.most = most;
            let of = |k: u32| 1 + (k.wrapping_mul(0x85eb_ca6b) >> 7) % ((1 << 30 + line - key).min(1 << 17) - 1);
            let (mut x, mut hits) = (7u32, 0);
            for n in 0..400_000u32 {
                x = x.wrapping_mul(0x5851_f42d).wrapping_add(0x1405_7b7f);
                // some hundred all the time, and others
                let k = 1 + if n % 4 != 0 { (x >> 9) % 60 * 977 } else { (x >> 3) % ((1 << key) - 1) };
                match a.get(k) { 0 => a.put(k, of(k)), v => { assert_eq!(v, of(k), "{k} of {key} {line}"); hits += 1; } }
                if n % 50_000 == 49_999 { a.turn(); }
            }
            assert!(hits > 250_000, "{hits} {key} {line}");
            assert!(a.line <= most);
        }
    }
    #[test]
    fn it_grows_and_shrinks() {
        let mut a = few(22, LEAST);
        // three thousand fit, thirty thousand want more
        for k in 1..=3000 { a.put(k, k); }
        assert!((1..=3000).filter(|k| a.get(*k) == *k).count() > 2950 && a.line <= LEAST + 1);
        for k in 1..=30_000 { if a.get(k) == 0 { a.put(k, k); } }
        assert!((1..=30_000).filter(|k| a.get(*k) == *k).count() > 29_000 && (LEAST + 3..=LEAST + 4).contains(&a.line), "{}", a.line);
        // most of them are not needed any more
        for _ in 0..6 { a.turn(); for k in 1..=2000 { if a.get(k) == 0 { a.put(k, k); } } }
        assert!(a.line <= LEAST + 1 && (1..=2000).all(|k| a.get(k) == k));
        // more files: the places have more bits, and nothing is lost
        let first = a.room([1000, 9 << 20, 1000, 1000]);
        assert!(a.key == 24 && first[1] == first[0] + 1000 && (1..=2000).filter(|k| a.get(*k) == *k).count() > 1990);
        // a number that is too large for the room there is
        a.put(first[3], 1 << 18);
        assert!(a.get(first[3]) == 1 << 18 && a.get(5) == 5);
        a.put(first[2], 1 << 27);
        assert_eq!(a.get(first[2]), 0);
    }
    #[test]
    fn who_is_in_use_stays() {
        let mut a = few(24, LEAST);
        a.most = LEAST;
        // a thousand all the time, and a hundred thousand one after the other
        for k in 1..=1000 { a.put(k, k); }
        let mut lost = 0;
        for n in 0..100_000u32 { let k = 1 + n % 1000; if a.get(k) == 0 { lost += 1; a.put(k, k); } a.put(5000 + n, 9); }
        assert!(lost < 1000, "{lost}");
    }
}
