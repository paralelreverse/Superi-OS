//! How the objects of each class are laid out, for the collector: what kind they are, how large, and where their references lie.
//!
//! It asks at every object that it meets, so all of this is in use all the time. A big app has seventy thousand classes, but no more than some thousand
//! ways to lay one out. So a class has a number of two bytes, and what the numbers stand for lies together.
use crate::heap::{Layout, K_OBJ};
use std::collections::HashMap;

pub struct Layouts {
    /// for each class
    of: Vec<u16>,
    all: Vec<Layout>,
    /// The number of a layout by what is in it, + 1. Open addressing, twice as large as `all`
    find: Vec<u16>,
    /// Classes whose number does not fit, for whom `of` has MANY
    more: HashMap<u32, u32>,
    /// Where the next list of references goes, how many still fit there, and what all of them take
    at: *mut u16, left: usize, lists: usize,
}
const MANY: u16 = u16::MAX;
/// Before a class is linked
const NOTHING: Layout = Layout { kind: K_OBJ, shift: 0, nrefs: 0, size: 4, refs: std::ptr::null() };
impl Layout {
    /// The references: how many bytes behind the beginning of the object they are
    pub fn offs(&self) -> &'static [u16] { if self.nrefs == 0 { &[] } else { unsafe { std::slice::from_raw_parts(self.refs, self.nrefs as usize) } } }
    fn same(&self, o: &Layout) -> bool { (self.kind, self.shift, self.nrefs, self.size) == (o.kind, o.shift, o.nrefs, o.size) && self.offs() == o.offs() }
    fn hash(&self) -> usize {
        let mut h = (self.kind as u64 | (self.shift as u64) << 8 | (self.size as u64) << 16).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for x in self.offs() { h = (h.rotate_left(5) ^ *x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15); }
        (h >> 32) as usize
    }
}
impl std::ops::Index<usize> for Layouts {
    type Output = Layout;
    #[inline(always)]
    fn index(&self, c: usize) -> &Layout { let k = self.of[c]; if k == MANY { return self.far(c); } unsafe { self.all.get_unchecked(k as usize) } }
}
impl Layouts {
    pub fn new() -> Layouts {
        let mut l = Layouts { of: vec![], all: vec![], find: vec![0; 256], more: HashMap::new(), at: std::ptr::null_mut(), left: 0, lists: 0 };
        l.number(NOTHING);
        l
    }
    /// Classes
    pub fn len(&self) -> usize { self.of.len() }
    #[inline(always)]
    pub fn get(&self, c: usize) -> Option<&Layout> { if c < self.of.len() { Some(&self[c]) } else { None } }
    /// # Safety
    /// There is such a class.
    #[inline(always)]
    pub unsafe fn get_unchecked(&self, c: usize) -> &Layout { let k = *self.of.get_unchecked(c); if k == MANY { return self.far(c); } self.all.get_unchecked(k as usize) }
    #[cold]
    #[inline(never)]
    fn far(&self, c: usize) -> &Layout { &self.all[self.more[&(c as u32)] as usize] }
    /// So many classes are there now. Nobody knows anything about the new ones yet.
    pub fn grow(&mut self, n: usize) { if n > self.of.len() { self.of.resize(n, 0); } }
    /// Class c looks like this from now on. The list of its references may lie anywhere: it is copied if nobody has one like it.
    pub fn put(&mut self, c: usize, l: Layout) {
        let k = self.number(l);
        self.of[c] = k.min(MANY as usize) as u16;
        if k >= MANY as usize { self.more.insert(c as u32, k as u32); } else if !self.more.is_empty() { self.more.remove(&(c as u32)); }
    }
    fn number(&mut self, mut l: Layout) -> usize {
        let m = self.find.len() - 1;
        let mut i = l.hash() & m;
        while self.find[i] != 0 { let k = self.find[i] as usize - 1; if self.all[k].same(&l) { return k; } i = (i + 1) & m; }
        l.refs = self.list(l.offs());
        let k = self.all.len();
        self.all.push(l);
        // (what has no room in two bytes is not found again)
        if k + 1 < MANY as usize { self.find[i] = k as u16 + 1; if (k + 1) * 2 > m { self.wider(); } }
        k
    }
    fn wider(&mut self) {
        let m = self.find.len() * 2 - 1;
        self.find = vec![0; m + 1];
        for (k, l) in self.all.iter().enumerate() { let mut i = l.hash() & m; while self.find[i] != 0 { i = (i + 1) & m; } self.find[i] = k as u16 + 1; }
    }
    /// These never go away.
    fn list(&mut self, v: &[u16]) -> *const u16 {
        if v.is_empty() { return std::ptr::null(); }
        if v.len() > self.left { let n = v.len().max(4096 - 8); self.at = Box::leak(vec![0u16; n].into_boxed_slice()).as_mut_ptr(); self.left = n; self.lists += n * 2; }
        let p = self.at;
        unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len()); self.at = p.add(v.len()); }
        self.left -= v.len();
        p
    }
    /// How many there are, what they take for the classes, and what for themselves
    pub fn sizes(&self) -> (usize, usize, usize) { (self.all.len(), self.of.capacity() * 2, self.all.capacity() * std::mem::size_of::<Layout>() + self.find.len() * 2 + self.lists) }
    #[cfg(feature = "trace")]
    pub fn places(&self) -> Vec<(usize, usize)> { vec![(self.of.as_ptr() as usize, self.of.capacity() * 2), (self.all.as_ptr() as usize, self.all.capacity() * std::mem::size_of::<Layout>()), (self.find.as_ptr() as usize, self.find.len() * 2)] }
}
impl From<Vec<Layout>> for Layouts {
    fn from(v: Vec<Layout>) -> Layouts { let mut l = Layouts::new(); l.grow(v.len()); for (c, x) in v.into_iter().enumerate() { l.put(c, x); } l }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::*;
    fn one(kind: u8, size: u32, refs: &'static [u16]) -> Layout { Layout { kind, shift: 0, nrefs: refs.len() as u16, size, refs: refs.as_ptr() } }
    #[test]
    fn those_that_are_the_same_are_there_once() {
        let mut l = Layouts::new();
        l.grow(5);
        assert!(l[4].size == 4 && l[4].kind == K_OBJ && l.get(5).is_none());
        l.put(1, one(K_OBJ, 16, &[4, 8]));
        l.put(2, one(K_OBJ, 16, &[4, 8]));
        l.put(3, one(K_OBJ, 16, &[4, 12]));
        l.put(4, one(K_REF, 16, &[4, 8]));
        assert!(l[1].refs == l[2].refs && l[1].refs != l[3].refs && l[4].kind == K_REF && l[1].kind == K_OBJ);
        assert_eq!((l[2].offs(), l[3].offs()), (&[4u16, 8][..], &[4u16, 12][..]));
        assert_eq!(l.sizes().0, 4);
        // a class that gets another one
        l.put(1, one(K_OBJ, 24, &[]));
        assert!(l[1].size == 24 && l[1].offs().is_empty() && l[2].size == 16);
    }
    /// More than two bytes can count: nobody gets the layout of somebody else
    #[test]
    fn more_than_there_are_numbers() {
        let mut l = Layouts::new();
        l.grow(70_000);
        for c in 0..70_000 { l.put(c, one(K_OBJ, c as u32 * 4 + 8, &[4])); }
        for c in 0..70_000 { assert!(l[c].size == c as u32 * 4 + 8 && l.get(c).unwrap().offs() == [4]); }
        l.put(69_999, one(K_OBJ, 12, &[4]));
        assert!(l[69_999].size == 12 && l[69_998].size == 69_998 * 4 + 8);
        for c in 0..70_000 { l.put(c, one(K_OBJ, 8, &[4])); }
        assert!((0..70_000).all(|c| l[c].size == 8));
    }
}
