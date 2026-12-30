// Some texts follow Android (Apache-2.0), see NOTICE
//! Classes, methods and fields. A class is linked the first time something
//! needs it; its java.lang.Class object is created only when code asks for it.
use crate::answers::{FIELD, METHOD, STATIC, TYPE};
use crate::dex::*;
use crate::heap::*;
use crate::vm::*;
use std::cell::{Cell, UnsafeCell};

pub type ClassId = u32;
pub type MethodId = u32;
pub const NONE: u32 = u32::MAX;

pub const ACC_PUBLIC: u32 = 1;
pub const ACC_PRIVATE: u32 = 2;
pub const ACC_PROTECTED: u32 = 4;
pub const ACC_STATIC: u32 = 8;
pub const ACC_FINAL: u32 = 0x10;
pub const ACC_SYNCHRONIZED: u32 = 0x20;
pub const ACC_NATIVE: u32 = 0x100;
pub const ACC_INTERFACE: u32 = 0x200;
pub const ACC_ABSTRACT: u32 = 0x400;
pub const ACC_CONSTRUCTOR: u32 = 0x10000;

/// Growable storage with stable addresses. The numbers come from two runs, for what is used often and for the rest (near.rs), so that each lies together.
/// Numbers that nobody has got yet lead to zeros. Whoever only looks something up may be the first one who needs a record of it, so they come from `&self`.
pub struct Arena<T> {
    chunks: UnsafeCell<Vec<*mut T>>,
    len: Cell<u32>,
    steady: bool,
    /// the next number of the rest and of those that are used often, and up to where they go
    lanes: Cell<[(u32, u32); 2]>,
    /// the runs of those that are used often, for whoever measures
    #[cfg(feature = "trace")]
    runs: UnsafeCell<Vec<(u32, u32)>>,
}
const ASH: u32 = 8;
/// So many of what is used often lie together at least. What is not needed of it stays pages that nobody has touched.
const RUN: u32 = 2048;
impl<T> Arena<T> {
    pub fn new() -> Self { Arena { chunks: Vec::new().into(), len: Cell::new(0), steady: false, lanes: Cell::new([(0, 0); 2]), #[cfg(feature = "trace")] runs: vec![].into() } }
    /// Room for so many chunks, whose table stays where it is
    pub fn steady(n: usize) -> Self { Arena { chunks: Vec::with_capacity(n).into(), steady: true, ..Self::new() } }
    /// (nobody keeps this for longer than it takes to look at one of them)
    #[inline(always)]
    fn chunks(&self) -> &Vec<*mut T> { unsafe { &*self.chunks.get() } }
    pub fn table(&self) -> *const *mut T { self.chunks().as_ptr() }
    /// Room for so many more numbers, in one piece that begins with a page if it has several chunks, which are full of zeros then
    fn grow(&self, n: u32) {
        let (n, size) = ((n >> ASH) as usize, std::mem::size_of::<T>() << ASH);
        // code knows where the table of a steady one is
        assert!(!self.steady || self.chunks().len() + n <= self.chunks().capacity());
        let p = if n > 1 { (Box::leak(vec![0u64; (n * size + 4096) / 8].into_boxed_slice()).as_mut_ptr() as usize).next_multiple_of(4096) } else { std::mem::ManuallyDrop::new(Vec::<u64>::with_capacity(size / 8)).as_mut_ptr() as usize };
        unsafe { &mut *self.chunks.get() }.extend((0..n).map(|k| (p + k * size) as *mut T));
    }
    /// The first of n numbers in a row. What is there has to be written with `put`.
    pub fn take(&self, n: u32, near: bool) -> u32 {
        if n == 0 { return 0; }
        let mut lanes = self.lanes.get();
        let (at, end) = lanes[near as usize];
        let all = (self.chunks().len() as u32) << ASH;
        if end - at < n {
            // from now on there may be numbers behind those that nobody gets, or has not got yet
            let (a, e) = lanes[0];
            for i in a..e { unsafe { std::ptr::write_bytes(self.at(i), 0, 1); } }
            let size = 1 << ASH;
            if end == all && !near { let more = (n - (end - at)).next_multiple_of(size); self.grow(more); lanes[0].1 += more; }
            else { let more = if near { RUN } else { size }.max(n.next_multiple_of(size)); self.grow(more); lanes[near as usize] = (all, all + more); #[cfg(feature = "trace")] if near { unsafe { &mut *self.runs.get() }.push((all, all + more)); } }
        }
        let l = &mut lanes[near as usize];
        let i = l.0;
        l.0 += n;
        self.len.set(self.len.get().max(l.0));
        self.lanes.set(lanes);
        i
    }
    /// The same numbers as in another one, for more about the same things
    #[inline(always)]
    pub fn follow<U>(&self, o: &Arena<U>) {
        self.len.set(o.len.get());
        if self.chunks().len() < o.chunks().len() {
            // in as many pieces
            let n = (o.chunks().len() - self.chunks().len()) as u32;
            self.grow(n << ASH);
            #[cfg(feature = "trace")]
            unsafe { (*self.runs.get()).clone_from(&*o.runs.get()); }
        }
    }
    #[inline(always)]
    pub fn put(&self, i: u32, v: T) { debug_assert!(i < self.len()); unsafe { self.at(i).write(v) } }
    pub fn push(&self, v: T, near: bool) -> u32 { let i = self.take(1, near); self.put(i, v); i }
    #[inline(always)]
    pub fn at(&self, i: u32) -> *mut T {
        unsafe { (*self.chunks().get_unchecked((i >> ASH) as usize)).add((i & ((1 << ASH) - 1)) as usize) }
    }
    #[inline(always)]
    pub fn get(&self, i: u32) -> &'static mut T { debug_assert!(i < self.len()); unsafe { &mut *self.at(i) } }
    /// Behind the last number that somebody has
    pub fn len(&self) -> u32 { self.len.get() }
    pub fn bytes(&self) -> usize { self.chunks().len() * (std::mem::size_of::<T>() << ASH) }
    #[cfg(feature = "trace")]
    pub fn places(&self, near: bool) -> Vec<(usize, usize)> { self.chunks().iter().enumerate().filter(|(k, _)| unsafe { &*self.runs.get() }.iter().any(|r| (r.0..r.1).contains(&((*k as u32) << ASH))) == near).map(|(_, c)| (*c as usize, std::mem::size_of::<T>() << ASH)).collect() }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Status { Loaded, Initializing, Initialized, Error }

pub const CF_FINALIZABLE: u8 = 1;
pub const CF_SOFT: u8 = 2;
pub const CF_WEAK: u8 = 4;
pub const CF_FINREF: u8 = 8;
pub const CF_PHANTOM: u8 = 16;
pub const CF_REF: u8 = CF_SOFT | CF_WEAK | CF_FINREF | CF_PHANTOM;
pub const CF_PROXY: u8 = 32;
pub const CF_AUTOSTUB: u8 = 64;
/// Some of its methods may be done in Rust.
pub const CF_NATS: u8 = 128;

/// 64 bytes: apps bring tens of thousands. Lists of interfaces lie in `Vm::words`, the
/// java.lang.Class objects in `Vm::mirrors`. There are no tables of virtual methods, see `select`.
pub struct Class {
    name: u64, // where the descriptor is, and in the lower 16 bits how long
    sigs: *const u32, // the hashes of names and descriptors of its methods, see `Method`
    slots: u64, // the place of the first static field in `Vm::slots`; in the upper 18 bits how many words they take
    file: u16, // NO_FILE: no file has it, and then `which` says whether it is an array
    which: u16,
    acc: u16,
    by: u16,
    pub sup: ClassId,
    m0: u32, // where its methods are in `Vm::made`
    list: u32, // where the file tells of its methods, for `make`; the component of an array
    ifs: u32, // its interfaces, 0: none
    pub nd: u16,  // direct methods
    first: u16, // the lowest number in the file of any of its methods
    span: u16, // so many numbers there are from that one up to the highest
    pub nf: u16,  // fields, static ones first
    pub nsf: u16, // static fields
    pub status: Status,
    pub prim: u8, // type character of a primitive class, else 0
    pub flags: u8,
    pub kept: bool, // there may be code for its methods in a file (dj/kept.rs)
    pub pad: u8, // so many bytes behind the last instance field belong to `Layout::size`
}
const NO_FILE: u16 = u16::MAX;
const AN_ARRAY: u16 = 1;
const SLOTS: u32 = 46;
impl Class {
    fn new(desc: &'static [u8], dex: u32, def: u32, loader: u32) -> Class {
        assert!(loader < 1 << 16);
        Class {
            name: (desc.as_ptr() as u64) << 16 | desc.len() as u64, sigs: std::ptr::null(), slots: 0, file: if dex == NONE { NO_FILE } else { dex as u16 }, which: if dex == NONE { 0 } else { def as u16 }, acc: 0, by: loader as u16,
            sup: NONE, m0: 0, list: 0, ifs: 0, nd: 0, first: 0, span: 0, nf: 0, nsf: 0, status: Status::Loaded, prim: 0, flags: 0, kept: false, pad: 0,
        }
    }
    /// The number of its file, or NONE, and which class it is there
    #[inline(always)]
    pub fn dex(&self) -> u32 { if self.file == NO_FILE { NONE } else { self.file as u32 } }
    #[inline(always)]
    pub fn def(&self) -> u32 { if self.file == NO_FILE { NONE } else { self.which as u32 } }
    #[inline(always)]
    pub fn loader(&self) -> u32 { self.by as u32 }
    #[inline(always)]
    pub fn access(&self) -> u32 { self.acc as u32 }
    pub fn set_access(&mut self, a: u32) { self.acc = a as u16; }
    #[inline(always)]
    pub fn is_interface(&self) -> bool { self.access() & ACC_INTERFACE != 0 }
    #[inline(always)]
    pub fn is_array(&self) -> bool { self.file == NO_FILE && self.which == AN_ARRAY }
    /// What an array has, or NONE
    #[inline(always)]
    pub fn elem(&self) -> ClassId { if self.is_array() { self.list } else { NONE } }
    #[inline(always)]
    pub fn desc(&self) -> &'static [u8] { let n = self.name as u16; if n == 0 { return &[]; } unsafe { std::slice::from_raw_parts((self.name >> 16) as usize as *const u8, n as usize) } }
    pub fn name(&self) -> String { pretty(self.desc()) }
    /// The hashes of its methods, and maybe of others that only the file knows
    #[inline(always)]
    fn sigs(&self) -> &'static [u32] { if self.span == 0 { &[] } else { unsafe { std::slice::from_raw_parts(self.sigs, self.span as usize) } } }
    /// The place of its first static field, 0: they have none yet. And how many words there are
    #[inline(always)]
    pub fn statics(&self) -> u32 { (self.slots & (1 << SLOTS) - 1) as u32 }
    pub fn ns(&self) -> u32 { (self.slots >> SLOTS) as u32 }
    /// Among which numbers of its file those of its methods are
    pub fn numbers(&self) -> (u32, u32) { (self.first as u32, self.first as u32 + self.span as u32) }
    /// Have its static fields a place, if there are any?
    #[inline(always)]
    pub fn placed(&self) -> bool { self.statics() != 0 }
}

/// Numbers that stay where they are, one list after the other. Equal lists are mostly stored once.
pub struct Words { chunks: Vec<*mut u32>, used: u32, seen: Box<[(u32, u16)]> }
const WSH: u32 = 13;
impl Words {
    pub fn new() -> Words { Words { chunks: vec![], used: 1 << WSH, seen: vec![(0, 0); 1024].into() } }
    #[cfg(feature = "trace")]
    pub fn places(&self) -> Vec<(usize, usize)> { self.chunks.iter().map(|c| (*c as usize, 4 << WSH)).collect() }
    fn room(&mut self, n: usize) -> u32 {
        assert!(n < 1 << WSH);
        if self.used as usize + n >= 1 << WSH { self.chunks.push(Box::leak(vec![0u32; 1 << WSH].into_boxed_slice()).as_mut_ptr()); self.used = 0; }
        // nothing is at 0
        if self.chunks.len() == 1 && self.used == 0 { self.used = 1; }
        let o = (self.chunks.len() as u32 - 1) << WSH | self.used;
        self.used += n as u32;
        o
    }
    #[inline(always)]
    fn ptr(&self, o: u32) -> *mut u32 { unsafe { self.chunks.get_unchecked((o >> WSH) as usize).add((o & ((1 << WSH) - 1)) as usize) } }
    pub fn get(&self, o: u32, n: u16) -> &'static [u32] { if n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(self.ptr(o), n as usize) } } }
    pub fn add(&mut self, v: &[u32]) -> (u32, u16) {
        if v.is_empty() { return (0, 0); }
        let h = v.iter().fold(v.len() as u32, |h, x| (h ^ x).wrapping_mul(0x9e37_79b1).rotate_left(13)) as usize & (self.seen.len() - 1);
        let (o, n) = self.seen[h];
        if n as usize == v.len() && self.get(o, n) == v { return (o, n); }
        let o = self.room(v.len());
        unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), self.ptr(o), v.len()); }
        self.seen[h] = (o, v.len() as u16);
        (o, v.len() as u16)
    }
    pub fn bytes(&self) -> usize { self.chunks.len() << WSH + 2 }
}
/// The static fields of all classes. Each word of them has a number, its place, from which it is found in one step. 64 words are a card: `refs` says which of them
/// are references, so a full collection looks at nothing else, and a small one only at the cards where one was written since the last.
/// Those of classes that are used often lie together: `lanes` says from where to where there is room for each.
pub struct Slots { base: Vec<*mut u32>, refs: Vec<u64>, flags: Vec<*mut u8>, lanes: [(u32, u32); 2], /* cards */ wrote: Vec<u32> }
/// So many words are in a piece, one page with what the allocator needs
const PIECE: u32 = 1 << PSH;
const PSH: u32 = 10;
const CSH: u32 = 6;
impl Slots {
    // (nothing is at 0)
    pub fn new() -> Slots { Slots { base: vec![std::ptr::null_mut()], refs: vec![0; 1 << PSH - CSH], flags: vec![std::ptr::null_mut()], lanes: [(0, 0); 2], wrote: vec![] } }
    #[cfg(feature = "trace")]
    pub fn places(&self) -> Vec<(usize, usize)> { self.base[1..].iter().map(|p| (*p as usize, 4 << PSH)).collect() }
    /// The first of n places in a row, whose words lie in a row, too
    pub fn add(&mut self, n: u32, near: bool) -> u32 {
        let l = &mut self.lanes[near as usize];
        if l.0 + n > l.1 {
            // behind the last word are the flags of the cards
            let (first, k) = (self.base.len() as u32, (n + 8).div_ceil(PIECE));
            let words = k * PIECE - 4 + (k - 1) * 4;
            let p = Box::leak(vec![0u32; words as usize].into_boxed_slice()).as_mut_ptr();
            *l = (first << PSH, (first + k) * PIECE - 8);
            let end = unsafe { p.add((k * PIECE - 8) as usize) } as *mut u8;
            for i in 0..k { self.base.push(unsafe { p.add((i * PIECE) as usize) }); self.flags.push(unsafe { end.add((i << PSH - CSH) as usize) }); self.refs.extend([0; 1 << PSH - CSH]); }
        }
        l.0 += n;
        l.0 - n
    }
    /// The word with this number
    #[inline(always)]
    pub fn at(&self, i: u32) -> *mut u32 { debug_assert!(i >= PIECE); unsafe { self.base.get_unchecked((i >> PSH) as usize).add((i & PIECE - 1) as usize) } }
    pub fn is_ref(&mut self, i: u32) { self.refs[(i >> CSH) as usize] |= 1 << (i & 63); }
    /// Is its card one that the next small collection looks at?
    #[inline(always)]
    pub fn flag(&self, i: u32) -> *mut u8 { unsafe { self.flags.get_unchecked((i >> PSH) as usize).add((i >> CSH & (1 << PSH - CSH) - 1) as usize) } }
    /// A reference was written there.
    #[inline(always)]
    pub fn wrote(&mut self, i: u32) { let f = self.flag(i); unsafe { if *f == 0 { *f = 1; self.wrote.push(i >> CSH); } } }
    /// The references of the cards that were written
    pub fn young(&self, f: &mut dyn FnMut(&mut Ref)) { for c in &self.wrote { self.card(*c, f); } }
    /// A collection has seen them.
    pub fn seen(&mut self) { for c in std::mem::take(&mut self.wrote) { unsafe { *self.flag(c << CSH) = 0; } } }
    fn card(&self, c: u32, f: &mut dyn FnMut(&mut Ref)) {
        let mut b = self.refs[c as usize];
        while b != 0 { let r = unsafe { &mut *self.at(c << CSH | b.trailing_zeros()) }; b &= b - 1; if *r != 0 { f(r); } }
    }
    /// So many parts there are, and the references in one of them
    pub fn parts(&self) -> u32 { self.base.len() as u32 }
    pub fn part(&self, i: u32, f: &mut dyn FnMut(&mut Ref)) { for c in 0..1 << PSH - CSH { self.card(i << PSH - CSH | c, f); } }
    pub fn bytes(&self) -> usize { self.base.len() * (4 << PSH) + self.refs.len() * 8 }
}
/// Lists of hashes of methods, for classes from files that nobody has facts about, and from none
pub struct Hashes { at: *mut u32, left: usize, all: usize, /* for whoever measures */ #[cfg(feature = "trace")] pub places: Vec<(usize, usize)> }
impl Hashes {
    pub fn new() -> Hashes { Hashes { at: std::ptr::null_mut(), left: 0, all: 0, #[cfg(feature = "trace")] places: vec![] } }
    /// Room for n of them, all 0
    pub fn add(&mut self, n: usize) -> *mut u32 {
        if n > self.left { let room = n.max(4096 - 4); (self.at, self.left) = (Box::leak(vec![0u32; room].into_boxed_slice()).as_mut_ptr(), room); self.all += room * 4; #[cfg(feature = "trace")] self.places.push((self.at as usize, room * 4)); }
        let p = self.at;
        (self.at, self.left) = (unsafe { p.add(n) }, self.left - n);
        p
    }
    pub fn bytes(&self) -> usize { self.all }
}
/// Which classes are there? Open addressing by the hash of the name and the loader: the number of the class, and above it a part of the hash. When the table
/// gets larger each name is read once more.
pub struct ClassMap { t: Vec<u32>, n: usize }
const NUMBER: u32 = (1 << 32 - H_CLASS_SHIFT) - 1;
impl ClassMap {
    pub fn new() -> ClassMap { ClassMap { t: vec![0; 1024], n: 0 } }
    #[cfg(feature = "trace")]
    pub fn places(&self) -> Vec<(usize, usize)> { vec![(self.t.as_ptr() as usize, self.bytes())] }
    #[inline]
    fn at(&self, h: u32) -> usize { (h.wrapping_mul(0x9e37_79b1) >> 7) as usize & (self.t.len() - 1) }
    /// The part of the hash that is kept
    #[inline]
    fn part(h: u32) -> u32 { h.wrapping_mul(0x85eb_ca6b) & !NUMBER }
    fn full(&self) -> bool { self.n * 8 >= self.t.len() * 7 }
    fn insert(&mut self, h: u32, c: ClassId) {
        let mut i = self.at(h);
        while self.t[i] != 0 { i = (i + 1) & (self.t.len() - 1); }
        self.t[i] = Self::part(h) | c;
        self.n += 1;
    }
    pub fn bytes(&self) -> usize { self.t.len() * 4 }
}
pub fn pretty(d: &[u8]) -> String {
    let s = String::from_utf8_lossy(d);
    if s.starts_with('L') && s.ends_with(';') { s[1..s.len() - 1].replace('/', ".") } else { s.replace('/', ".") }
}

pub const MF_OVERRIDE: u16 = 1; // a Rust function replaces the bytecode
pub const MF_GETTER: u16 = 2; // body is `iget; return`
pub const MF_SETTER: u16 = 4;
pub const MF_NOP: u16 = 8; // body is `return-void`
pub const MF_CHECKED: u16 = 16; // fast paths analysed
pub const MF_HOOK: u16 = 32;
pub const MF_WIDE_RET: u16 = 64;
pub const MF_REF_RET: u16 = 128;
pub const MF_SYNC: u16 = 256;
pub const MF_NATIVE: u16 = 512;
pub const MF_ABSTRACT: u16 = 1024;
pub const MF_STATIC: u16 = 2048;
pub const MF_CTOR: u16 = 4096;
pub const MF_VOID: u16 = 8192;
pub const MF_CODE: u16 = 16384; // there is a translation (dj)
pub const MF_REC: u16 = 32768; // `nat` is the number of its record there

/// 24 bytes, for the methods that somebody has asked for: of those that a class has, that is one of four or five. What a record says comes from the DEX file,
/// and the number of registers is in the code.
///
/// The numbers that the methods of a class have in the file lie together, so a class says which one is the first and how many there are up to the last. That is
/// the `place` of a method. Two lists go by it: `Class::sigs`, the hashes of name and descriptor, by which methods are found. That is a piece of the mapped
/// facts about the file (facts.rs), and costs no memory of our own, or, as long as there are none, what was worked out from the names. And, from `Class::m0` on
/// in `Vm::made`, the number of the record, if there is one, with what whoever goes through the classes above another one wants to know. Now and then a number
/// in between is of a method that the class only inherits: then it is not `W_HERE`.
#[derive(Clone, Copy)]
pub struct Method {
    pub class: ClassId,
    pub code: u32, // code_item offset
    pub nat: u32,  // index of the native function + 1, or fast path data
    pub bits: u32, // access flags, M_OVER, M_SURE and M_VIRTUAL, in between the words that the arguments take
    pub didx: u16, // method_id index in the class's dex
    pub dex: u16,  // where didx points; proxies borrow the interface's entry
    pub at: u16, // its place in its class
    pub flags: u16,
}
/// In `Method::bits`, where methods have no access flags: a class that is there overrides it; translated code relies on it that none does
pub const M_OVER: u32 = 0x8000;
pub const M_SURE: u32 = 0x4000;
/// It is a virtual one.
pub const M_VIRTUAL: u32 = 1 << 31;
/// In `Vm::made`, above the number: a class that is there overrides it; only its package sees it; everybody does
const W_OVER: u32 = 1 << 31;
const W_PACKAGE: u32 = 1 << 30;
const W_PUBLIC: u32 = 1 << 29;
/// The class has this method itself; and it is a virtual one
const W_HERE: u32 = 1 << 28;
const W_VIRTUAL: u32 = 1 << 27;
const W_NUMBER: u32 = W_VIRTUAL - 1;
impl Method {
    #[inline(always)]
    pub fn access(&self) -> u32 { self.bits & 0x33fff }
    #[inline(always)]
    pub fn ins(&self) -> u32 { self.bits >> 18 & 0x1fff }
    pub fn with_access(mut self, a: u32) -> Method { self.bits = self.bits & !0x3ffff | a & 0x33fff; self }
}
/// What there is to know about a field: the class, access flags, the type, its number in the file, and the instance offset or, of a static one, where it is among
/// those of the class. Nobody keeps a list of them: it follows from the file (`Vm::laid`), and native code and the objects of java.lang.reflect have all of this in
/// their hands (`raw`, `parts`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Field(u64);
const TYPES: &[u8; 16] = b"ZBSCIJFDL[      ";
/// So far go the instance fields of a class at most, and its static ones
pub const FIELDS_END: u32 = 1 << 17;
/// The access flags that are rare: with this one of them the file has to be asked
const F_MORE: u32 = 0x20;
impl Field {
    pub const NONE: Field = Field(u64::MAX);
    pub fn new(class: ClassId, off: u32, didx: u32, access: u32, ty: u8) -> Field {
        let t = TYPES.iter().position(|x| *x == ty).unwrap() as u64;
        let acc = access & 0x5f | if access & 0x5080 != 0 { F_MORE } else { 0 };
        Field((class as u64) << 44 | (acc as u64) << 37 | t << 33 | (didx as u64) << 17 | off as u64)
    }
    /// As one number, which is never 0
    pub fn raw(self) -> u64 { self.0 }
    pub fn of_raw(x: u64) -> Field { Field(x) }
    /// What there is besides the class and `off`
    pub fn parts(self) -> u32 { (self.0 >> 17) as u32 & (1 << 27) - 1 }
    pub fn of_parts(class: ClassId, parts: u32, off: u32) -> Field { Field((class as u64) << 44 | ((parts & (1 << 27) - 1) as u64) << 17 | (off & FIELDS_END - 1) as u64) }
    #[inline(always)]
    pub fn class(self) -> ClassId { (self.0 >> 44) as u32 }
    /// Instance offset, or which word of the static ones
    #[inline(always)]
    pub fn off(self) -> u32 { self.0 as u32 & FIELDS_END - 1 }
    pub fn didx(self) -> u32 { (self.0 >> 17) as u32 & 0xffff }
    fn at(self, off: u32) -> Field { debug_assert!(off < FIELDS_END); Field(self.0 & !(FIELDS_END as u64 - 1) | off as u64) }
    /// First character of the descriptor
    #[inline(always)]
    pub fn ty(self) -> u8 { TYPES[(self.0 >> 33) as usize & 15] }
    #[inline(always)]
    pub fn is_ref(self) -> bool { self.ty() == b'L' || self.ty() == b'[' }
    #[inline(always)]
    pub fn is_static(self) -> bool { self.0 >> 37 & ACC_STATIC as u64 != 0 }
}

/// The first one of these that is x. Whoever loads a class goes through all methods of those above it for each of its own: eight at a time
#[inline]
fn among(l: &[u32], x: u32) -> Option<usize> {
    let (eights, _) = l.as_chunks::<8>();
    for (k, e) in eights.iter().enumerate() {
        if e.iter().fold(false, |any, y| any | (*y == x)) { return Some(k * 8 + e.iter().position(|y| *y == x).unwrap()); }
    }
    let from = eights.len() * 8;
    l[from..].iter().position(|y| *y == x).map(|k| k + from)
}
/// Where the fields of a class are, the static ones first, how many of those there are and words that they take, the end of the instance fields, and where the
/// file goes on with the methods
#[derive(Default)]
pub struct Laid { c: ClassId, pub f: Vec<Field>, pub sf: u32, words: u32, end: u32, methods: usize }
/// So many classes are remembered. (Number 0 is a filler, which has no fields.)
pub const LAYS: usize = 8;

/// Who sees a method with these access flags, for `Vm::made`
fn seen_by(acc: u32) -> u32 { if acc & ACC_PUBLIC != 0 { W_PUBLIC } else if acc & (ACC_PROTECTED | ACC_PRIVATE) == 0 { W_PACKAGE } else { 0 } }

#[inline]
pub fn ty_size(t: u8) -> u32 {
    match t { b'Z' | b'B' => 1, b'S' | b'C' => 2, b'J' | b'D' => 8, _ => 4 }
}
#[inline]
pub fn ty_shift(t: u8) -> u8 {
    match t { b'Z' | b'B' => 0, b'S' | b'C' => 1, b'J' | b'D' => 3, _ => 2 }
}

impl Vm {
    /// Somebody kept a reference to an object that is gone.
    #[cold]
    #[inline(never)]
    fn stale(&mut self, m: MethodId) -> ! {
        let mut s = format!("stale receiver for {}{}", self.mpretty(m), self.stack());
        let t = self.t();
        let mut fp = t.fp;
        for _ in 0..3 {
            if *t.w(fp + F_FLAGS) & FK_MASK != FK_DEX { break; }
            let (fm, pc) = (*t.w(fp + F_METHOD), *t.w(fp + F_PC));
            let map = crate::regmap::get(self, fm, pc);
            s.push_str(&format!("\n  {} @{pc:04x}", self.mpretty(fm)));
            for i in 0..self.regs(fm) as usize { let v = *t.w(fp + HDR + i as u32); s.push_str(&format!("\n    v{i}={v:x}{}", if map[i / 32] >> (i % 32) & 1 != 0 { if v != 0 && self.heap.class_of(v) >= self.classes.len() { " STALE".to_string() } else if v != 0 { format!(" {}", self.cls(self.heap.class_of(v)).name()) } else { " null".into() } } else { String::new() })); }
            fp -= *t.w(fp + F_PREV);
        }
        panic!("{s}");
    }

    // ---- access helpers ----
    /// Class c, which no file has, gets places for n methods.
    pub fn places_for(&mut self, c: ClassId, n: u32) { let k = self.cls(c); (k.span, k.sigs, k.m0) = (n as u16, self.sigs.add(n as usize), self.made.take(n, false)); }
    /// The method at place i of such a class
    pub fn put_method(&self, c: ClassId, i: u32, x: Method, sig: u32) {
        let k = self.cls(c);
        unsafe { (k.sigs as *mut u32).add(i as usize).write(sig); }
        self.made.put(k.m0 + i, W_HERE | if x.bits & M_VIRTUAL != 0 { W_VIRTUAL } else { 0 } | seen_by(x.access()) | self.methods.push(Method { class: c, at: i as u16, ..x }, false));
    }
    /// The hash of its name and descriptor
    #[inline(always)]
    pub fn sig(&self, m: MethodId) -> u32 { let x = self.mth(m); self.cls(x.class).sigs()[x.at as usize] }
    /// The method at a place of a class that has one there
    #[inline(always)]
    pub fn method_at(&self, c: ClassId, i: u32) -> MethodId { match *self.made.get(self.cls(c).m0 + i) & W_NUMBER { 0 => self.make(c, i), m => m } }
    /// The next place from i on where class k has a method with this hash itself, of those that have all of these W_*
    #[inline]
    fn find_sig(&self, k: &Class, mut i: usize, sig: u32, want: u32) -> Option<u32> {
        let l = k.sigs();
        loop {
            i += among(l.get(i..)?, sig)?;
            if *self.made.get(k.m0 + i as u32) & want == want { return Some(i as u32); }
            i += 1;
        }
    }
    /// The record of a method that nobody has asked for before
    #[inline(never)]
    fn make(&self, c: ClassId, i: u32) -> MethodId {
        let k = self.cls(c);
        let d = self.dex(k.dex());
        let w = self.made.get(k.m0 + i);
        let (idx, list) = (k.first as u32 + i, *w & W_VIRTUAL);
        // whoever wants one after the other does not begin at the front each time
        let was = self.walk.get();
        let (mut o, mut at) = if (was.0, was.1) == (k.m0, list) && was.3 < idx { (was.2, was.3) } else { let mut o = k.list as usize; if list != 0 { ulebs(d.data, &mut o, k.nd as u32 * 3); } (o, 0) };
        // (the numbers of a list say how much further on each is than the one before)
        at += uleb(d.data, &mut o);
        while at < idx { uleb(d.data, &mut o); uleb(d.data, &mut o); at += uleb(d.data, &mut o); }
        let acc = uleb(d.data, &mut o);
        let code = uleb(d.data, &mut o);
        self.walk.set((k.m0, list, o, idx));
        #[cfg(feature = "trace")]
        crate::facts::prove(d, idx, code, acc & ACC_STATIC != 0);
        let (words, ret) = d.mshape(idx);
        let mut flags = 0u16;
        match ret { b'L' => flags |= MF_REF_RET, b'J' => flags |= MF_WIDE_RET, b'V' => flags |= MF_VOID, _ => {} }
        if acc & ACC_STATIC != 0 { flags |= MF_STATIC; }
        if acc & ACC_NATIVE != 0 { flags |= MF_NATIVE | MF_CHECKED; }
        if acc & ACC_ABSTRACT != 0 { flags |= MF_ABSTRACT | MF_CHECKED; }
        // the code of the others, which are only declared so, locks and unlocks itself
        if acc & ACC_SYNCHRONIZED != 0 { flags |= MF_SYNC | MF_CHECKED; }
        if acc & ACC_CONSTRUCTOR != 0 {
            flags |= MF_CTOR;
            // String constructors take the slow path, where they become factory calls
            if acc & ACC_STATIC == 0 && k.desc() == b"Ljava/lang/String;" { flags |= MF_HOOK | MF_CHECKED; }
        }
        let mut nat = 0;
        if k.flags & CF_NATS != 0 {
            let (_, proto, name) = d.method_id(idx);
            if let Some((n, hook)) = self.nats.find(k.desc(), d.str(name), || d.proto_desc(proto)) {
                nat = n + 1;
                flags |= if hook { MF_HOOK } else { MF_OVERRIDE } | MF_CHECKED;
            }
        }
        let bits = acc & 0x33fff | (words + (acc & ACC_STATIC == 0) as u32) << 18 | if list != 0 { M_VIRTUAL } else { 0 } | if *w & W_OVER != 0 { M_OVER } else { 0 };
        #[allow(unused_mut)]
        let mut x = Method { class: c, code, nat, bits, didx: idx as u16, at: i as u16, flags, dex: k.dex() as u16 };
        #[cfg(target_arch = "x86_64")]
        if k.kept { crate::dj::kept::born(self, &mut x); }
        // those that were used often lie together
        let near = if d.near[1].is_empty() { d.near(0, k.def()) } else { d.near(1, idx) };
        let m = self.methods.push(x, near);
        *w |= m;
        m
    }
    #[inline(always)]
    pub fn cls(&self, c: ClassId) -> &'static mut Class { self.classes.get(c) }
    #[inline(always)]
    pub fn mth(&self, m: MethodId) -> &'static mut Method { self.methods.get(m) }
    #[inline(always)]
    pub fn dex(&self, d: u32) -> &'static Dex { unsafe { &*(&**self.dexes.get_unchecked(d as usize) as *const Dex) } }
    #[inline]
    pub fn mdex(&self, m: MethodId) -> &'static Dex { self.dex(self.mth(m).dex as u32) }

    pub fn mname(&self, m: MethodId) -> &'static [u8] {
        let x = self.mth(m);
        let d = self.dex(x.dex as u32);
        d.str(d.method_id(x.didx as u32).2)
    }
    pub fn mdesc(&self, m: MethodId) -> Vec<u8> {
        let x = self.mth(m);
        let d = self.dex(x.dex as u32);
        d.proto_desc(d.method_id(x.didx as u32).1)
    }
    pub fn mshorty(&self, m: MethodId) -> &'static [u8] {
        let x = self.mth(m);
        let d = self.dex(x.dex as u32);
        d.shorty(d.method_id(x.didx as u32).1)
    }
    pub fn mpretty(&self, m: MethodId) -> String {
        format!("{}.{}{}", pretty(self.cls(self.mth(m).class).desc()), String::from_utf8_lossy(self.mname(m)), String::from_utf8_lossy(&self.mdesc(m)))
    }
    pub fn fname(&self, x: Field) -> &'static [u8] {
        let d = self.dex(self.cls(x.class()).dex());
        d.str(d.field_id(x.didx()).2)
    }
    pub fn fdesc(&self, x: Field) -> &'static [u8] {
        let d = self.dex(self.cls(x.class()).dex());
        d.type_desc(d.field_id(x.didx()).1)
    }
    pub fn faccess(&self, x: Field) -> u32 {
        let acc = (x.0 >> 37) as u32 & 0x7f;
        if acc & F_MORE == 0 { return acc; }
        self.own_field(self.cls(x.class()), |i| i == x.didx()).unwrap().1 & 0x50df
    }
    /// Which of its own fields has a number in the file that `is` it, and its access flags. The static ones come first.
    pub fn own_field(&self, k: &Class, is: impl Fn(u32) -> bool) -> Option<(u32, u32)> {
        if k.nf == 0 { return None; }
        let d = self.dex(k.dex());
        let (mut o, mut idx) = (ClassData::new(d, d.class_def(k.def()).data_off).off, 0);
        for i in 0..k.nf as u32 {
            if i == k.nsf as u32 { idx = 0; }
            idx += uleb(d.data, &mut o);
            let acc = uleb(d.data, &mut o);
            if is(idx) { return Some((i, acc)); }
        }
        None
    }
    /// Field i of a class
    pub fn field_at(&self, c: ClassId, i: u32) -> Field { self.laid(c, |l| l.f[i as usize]) }
    /// All of its fields
    pub fn fields_of(&self, c: ClassId) -> Vec<Field> { if self.cls(c).nf == 0 { vec![] } else { self.laid(c, |l| l.f.clone()) } }
    /// Ask where the fields of a class lie. The last few classes are remembered: one that is asked about is soon asked about again. (`f` asks for no other one.)
    pub fn laid<R>(&self, c: ClassId, f: impl FnOnce(&Laid) -> R) -> R {
        let l = unsafe { &mut (&mut *self.lays.get())[c as usize % LAYS] };
        if l.c != c { self.lay_out(c, l); }
        f(l)
    }
    fn lay_out(&self, c: ClassId, l: &mut Laid) {
        let k = self.cls(c);
        let d = self.dex(k.dex());
        let data = ClassData::new(d, d.class_def(k.def()).data_off);
        if l.f.capacity() > 256 { l.f = vec![]; }
        l.f.clear();
        l.c = c;
        let mut o = data.off;
        let (mut idx, mut slot) = (0, 0);
        for i in 0..data.sf + data.inf {
            if i == data.sf { idx = 0; }
            idx += uleb(d.data, &mut o);
            let acc = uleb(d.data, &mut o);
            let ty = d.ftype(idx);
            l.f.push(Field::new(c, if i < data.sf { slot } else { 0 }, idx, acc, ty));
            if i < data.sf { slot += if ty == b'J' || ty == b'D' { 2 } else { 1 }; }
        }
        let own = &mut l.f[data.sf as usize..];
        let mut end = if k.sup != NONE && !k.is_interface() { self.end(k.sup) } else { 4 };
        if !k.is_interface() && !own.is_empty() {
            // fill the hole the superclass left, then widest first. (Nothing lies at 0, where the header is.)
            let hole_end = (end + 3) & !3;
            if hole_end != end {
                for size in [2u32, 1] {
                    for x in own.iter_mut() {
                        if x.off() != 0 || ty_size(x.ty()) != size { continue; }
                        let at = (end + size - 1) & !(size - 1);
                        if at + size <= hole_end { *x = x.at(at); end = at + size; }
                    }
                }
            }
            if own.iter().any(|x| x.off() == 0) {
                end = hole_end;
                for pass in 0..5 {
                    for x in own.iter_mut() {
                        if x.off() != 0 { continue; }
                        let sz = ty_size(x.ty());
                        let want = match pass { 0 => x.is_ref(), 1 => sz == 8, 2 => sz == 4, 3 => sz == 2, _ => sz == 1 };
                        if want { *x = x.at(end.min(FIELDS_END - 1)); end += sz; }
                    }
                }
            }
        }
        (l.sf, l.words, l.end, l.methods) = (data.sf, slot, end, o);
    }
    /// The static fields of a class get their place, before it is initialised.
    pub fn place_statics(&mut self, c: ClassId) {
        let k = self.cls(c);
        if k.ns() == 0 || k.placed() { return; }
        k.slots |= self.slots.add(k.ns(), self.dex(k.dex()).near(0, k.def())) as u64;
        let refs: Vec<u32> = self.laid(c, |l| l.f[..l.sf as usize].iter().filter(|x| x.is_ref()).map(|x| x.off()).collect());
        for o in refs { self.slots.is_ref(k.statics() + o); }
    }

    /// Unpadded end of the instance fields
    pub fn end(&self, c: ClassId) -> u32 { self.heap.layouts[c as usize].size - self.cls(c).pad as u32 }

    // ---- lookup ----
    pub fn find_loaded(&self, desc: &[u8], hash: u32, loader: u32) -> Option<ClassId> {
        let m = &self.class_map;
        let (mut i, part) = (m.at(hash ^ loader), ClassMap::part(hash ^ loader));
        loop {
            let e = m.t[i];
            if e == 0 { break; }
            if e & !NUMBER == part { let c = e & NUMBER; let k = self.cls(c); if k.loader() == loader && k.desc() == desc { return Some(c); } }
            i = (i + 1) & (m.t.len() - 1);
        }
        if self.aliases.is_empty() { return None; }
        self.aliases.get(&((hash as u64) << 32 | loader as u64)).and_then(|v| v.iter().copied().find(|c| self.cls(*c).desc() == desc))
    }
    fn map_class(&mut self, h: u32, c: ClassId) {
        if self.class_map.full() {
            let n = self.class_map.t.len() * 2;
            let old = std::mem::replace(&mut self.class_map, ClassMap { t: vec![0; n], n: 0 });
            for e in old.t { if e != 0 { let k = self.cls(e & NUMBER); self.class_map.insert(hash_bytes(k.desc()) ^ k.loader(), e & NUMBER); } }
        }
        self.class_map.insert(h, c);
    }
    /// A class is found under its own loader; another one may lead to it, too.
    fn enter_class(&mut self, c: ClassId, loader: u32, hash: u32) {
        let k = self.cls(c);
        if k.loader() == loader { self.map_class(hash ^ loader, c); return; }
        self.aliases.entry((hash as u64) << 32 | loader as u64).or_default().push(c);
        // whoever that loader has asked, it need not be one above it: code from a file may take it for one of the app's own
        #[cfg(target_arch = "x86_64")]
        if k.dex() != NONE { crate::dj::kept::defined(self, k.dex(), loader, k.desc()); }
    }
    /// All interfaces of a class, and those it declares itself
    #[inline]
    pub fn interfaces(&self, c: ClassId) -> &'static [ClassId] { let o = self.cls(c).ifs; if o == 0 { &[] } else { self.words.get(o + 1, self.words.get(o, 1)[0] as u16) } }
    pub fn declared(&self, c: ClassId) -> &'static [ClassId] { let o = self.cls(c).ifs; if o == 0 { return &[]; } let n = self.words.get(o, 1)[0]; self.words.get(o + 1 + (n & 0xffff), (n >> 16) as u16) }
    /// One list: how many there are of both, all of them, the declared ones
    pub fn set_interfaces(&mut self, c: ClassId, all: &[ClassId], own: &[ClassId]) {
        if all.is_empty() && own.is_empty() { return; }
        let l: Vec<u32> = std::iter::once(all.len() as u32 | (own.len() as u32) << 16).chain(all.iter().chain(own).copied()).collect();
        self.cls(c).ifs = self.words.add(&l).0;
    }
    /// Registers of a method; 0 if it has no code.
    #[inline(always)]
    pub fn regs(&self, m: MethodId) -> u32 { let x = self.mth(m); if x.code == 0 { 0 } else { let d = self.dex(x.dex as u32); d.need_code(x.code); rd16(d.data, x.code as usize) as u32 } }
    /// The methods of a class as its file has them: first the direct ones, then the virtual ones
    pub fn in_order(&self, c: ClassId) -> Vec<MethodId> { [0, W_VIRTUAL].into_iter().flat_map(|v| self.places_of(c, v)).map(|i| self.method_at(c, i)).collect() }
    /// The places of its own methods, the direct ones (0) or the virtual ones (W_VIRTUAL)
    fn places_of(&self, c: ClassId, v: u32) -> Vec<u32> { let k = self.cls(c); (0..k.span as u32).filter(|i| *self.made.get(k.m0 + i) & (W_HERE | W_VIRTUAL) == W_HERE | v).collect() }
    /// Those of them that somebody has asked for
    pub fn known_methods(&self, k: &Class) -> impl Iterator<Item = MethodId> + '_ { (k.m0..k.m0 + k.span as u32).map(|s| *self.made.get(s) & W_NUMBER).filter(|m| *m != 0) }
    pub fn virt(&self, c: ClassId) -> Vec<MethodId> { self.places_of(c, W_VIRTUAL).into_iter().map(|i| self.method_at(c, i)).collect() }
    /// What a class makes of each of its virtual methods, in order: those of the topmost class come first
    pub fn virtuals(&self, c: ClassId) -> Vec<MethodId> {
        let (mut l, mut s) = (vec![], c);
        while s != NONE { l.push(s); s = self.cls(s).sup; }
        let mut v: Vec<((ClassId, u32), (ClassId, u32))> = vec![];
        for s in l.into_iter().rev() {
            for i in self.places_of(s, W_VIRTUAL) {
                let top = self.topmost(s, i);
                match v.iter_mut().find(|x| top != (s, i) && x.0 == top) { Some(x) => x.1 = (s, i), None => v.push((top, (s, i))) }
            }
        }
        v.into_iter().map(|(_, (c, i))| self.method_at(c, i)).collect()
    }
    pub fn boot(&mut self, desc: &str) -> ClassId {
        match self.load_class(desc.as_bytes(), 0) {
            Ok(c) => c,
            Err(_) => panic!("boot class missing: {desc}"),
        }
    }

    /// Resolve a descriptor in the namespace of `loader`, loading if needed.
    pub fn load_class(&mut self, desc: &[u8], loader: u32) -> Result<ClassId, Trap> {
        let h = hash_bytes(desc);
        if let Some(c) = self.find_loaded(desc, h, loader) { return Ok(c); }
        if desc.is_empty() { return Err(self.no_class(desc)); }
        if desc[0] == b'[' {
            let e = self.load_class(&desc[1..], loader)?;
            let a = self.array_of(e);
            return Ok(a);
        }
        if desc.len() == 1 { return match b"ZBCSIJFDV".iter().position(|c| *c == desc[0]) { Some(i) => Ok(self.k.prims[i]), None => Err(self.no_class(desc)) }; }
        // boot class path first: its files, and what was made here for it
        if self.no_file.contains(&h) { if let Some(c) = self.find_loaded(desc, h, 0) { return Ok(c); } }
        if self.indexes[0].maybe(h) {
            if loader != 0 { if let Some(c) = self.find_loaded(desc, h, 0) { return Ok(c); } }
            if let Some((d, def)) = self.indexes[0].find(&self.dexes, desc, h) { return self.define(d, def, 0, h, true); }
        }
        if loader == 0 { return Err(self.no_class(desc)); }
        crate::loader::load_from(self, desc, h, loader)
    }
    pub fn alias_class(&mut self, c: ClassId, loader: u32) { let h = hash_bytes(self.cls(c).desc()); if loader == 0 { self.no_file.insert(h); } self.enter_class(c, loader, h); }
    pub fn no_class(&mut self, desc: &[u8]) -> Trap {
        Trap::New("Ljava/lang/NoClassDefFoundError;", format!("Class not found: {}", pretty(desc)))
    }

    pub fn array_of(&mut self, e: ClassId) -> ClassId {
        let ec = self.cls(e);
        if let Some(a) = self.arrays.get(&e) { return *a; }
        let mut d = vec![b'['];
        d.extend_from_slice(ec.desc());
        let desc: &'static [u8] = Box::leak(d.into_boxed_slice());
        let obj = self.k.object;
        let near = ec.dex() != NONE && self.dex(ec.dex()).near(0, ec.def());
        let c = self.new_class(desc, NONE, NONE, ec.loader(), near);
        let k = self.cls(c);
        k.set_access((ec.access() & 7) | ACC_FINAL | ACC_ABSTRACT);
        k.sup = obj;
        (k.which, k.list) = (AN_ARRAY, e);
        let ifs = self.array_ifs;
        self.set_interfaces(c, &ifs, &[]);
        k.status = Status::Initialized;
        let (kind, shift) = if ec.prim != 0 { (K_PRIM, ty_shift(ec.prim)) } else { (K_ARR, 2) };
        self.heap.layouts.put(c as usize, Layout { kind, shift, nrefs: 0, size: 8, refs: std::ptr::null() });
        self.arrays.insert(e, c);
        self.enter_class(c, ec.loader(), hash_bytes(desc));
        c
    }
    pub fn new_class(&mut self, desc: &'static [u8], dex: u32, def: u32, loader: u32, near: bool) -> ClassId {
        let c = self.classes.push(Class::new(desc, dex, def, loader), near);
        // (theirs are the same numbers)
        self.mirrors.push(0, near);
        self.heap.layouts.grow(c as usize + 1);
        c
    }

    /// Link a class from a dex file. `h`: the hash of its name; `new`: this loader has just been asked, and it is not there yet
    pub fn define(&mut self, dexid: u32, def: u32, loader: u32, h: u32, new: bool) -> Result<ClassId, Trap> {
        let d = self.dex(dexid);
        let cd = d.class_def(def);
        let desc = d.type_desc(cd.type_idx);
        if self.loading.iter().any(|&(a, b)| a == dexid && b == def) {
            return Err(Trap::New("Ljava/lang/ClassCircularityError;", pretty(desc)));
        }
        self.loading.push((dexid, def));
        let r = self.define2(dexid, def, loader, cd, desc, h, new);
        self.loading.pop();
        r
    }
    /// The class that a type of a file means to this loader. For the loader of the file that is known once somebody has asked.
    fn named_by(&mut self, d: &'static Dex, t: u32, loader: u32) -> Result<ClassId, Trap> { if d.loader == loader { self.resolve_type(d, t) } else { self.load_class(d.type_desc(t), loader) } }
    fn define2(&mut self, dexid: u32, def: u32, loader: u32, cd: ClassDef, desc: &'static [u8], h: u32, new: bool) -> Result<ClassId, Trap> {
        let d = self.dex(dexid);
        // dependencies first: this may trap into Java and be retried
        let had = self.nloaded;
        let sup = if cd.super_idx == NO_INDEX { NONE } else { self.named_by(d, cd.super_idx, loader)? };
        let mut ifs = Vec::new();
        for t in d.params(cd.interfaces_off) { ifs.push(self.named_by(d, t, loader)?); }
        // one of them may have needed this one
        if !new || self.nloaded != had { if let Some(c) = self.find_loaded(desc, h, loader) { return Ok(c); } }

        #[cfg(target_arch = "x86_64")]
        { crate::dj::kept::defined(self, dexid, loader, desc); crate::dj::kept::above(self, dexid, def, sup); }
        let near = d.near(0, def);
        let c = self.new_class(desc, dexid, def, loader, near);
        let k = self.cls(c);
        k.set_access(cd.access);
        k.sup = sup;
        let is_if = k.is_interface();
        if self.nats.has_class(h) { k.flags |= CF_NATS; }

        // ---- interfaces, transitively ----
        let base: &[ClassId] = if sup != NONE { self.interfaces(sup) } else { &[] };
        let mut all: Vec<ClassId> = Vec::new();
        for &i in &ifs {
            for &j in self.interfaces(i).iter().chain(std::iter::once(&i)) {
                if !base.contains(&j) && !all.contains(&j) { all.push(j); }
            }
        }
        if ifs.is_empty() && (sup == NONE || self.declared(sup).is_empty()) { if sup != NONE { k.ifs = self.cls(sup).ifs; } } else if all.is_empty() { self.set_interfaces(c, base, &ifs); } else { let v: Vec<ClassId> = base.iter().copied().chain(all).collect(); self.set_interfaces(c, &v, &ifs); }

        // ---- fields ----
        let data = ClassData::new(d, cd.data_off);
        k.nsf = data.sf as u16;
        k.nf = (data.sf + data.inf) as u16;
        let (words, end, mut o) = if k.nf != 0 { self.laid(c, |l| (l.words, l.end, l.methods)) } else { (0, if sup != NONE && !is_if { self.end(sup) } else { 4 }, data.off) };
        (k.slots, k.pad) = ((words as u64) << SLOTS, (end.wrapping_neg() & 3) as u8);

        // ---- methods ----
        k.nd = data.dm as u16;
        k.list = o as u32;
        let mut l = std::mem::take(&mut self.listed);
        l.clear();
        let mut idx = 0;
        for i in 0..data.dm + data.vm {
            if i == data.dm { idx = 0; }
            idx += uleb(d.data, &mut o);
            let acc = uleb(d.data, &mut o);
            uleb(d.data, &mut o);
            l.push((idx, seen_by(acc) | W_HERE | if i >= data.dm { W_VIRTUAL } else { 0 }));
        }
        if !l.is_empty() {
            // each of the two lists goes up
            let (d0, v0) = (l[0].0, l[(data.dm as usize).min(l.len() - 1)].0);
            let first = d0.min(v0);
            let last = l[(data.dm as usize).max(1) - 1].0.max(l[l.len() - 1].0);
            let span = (last - first + 1).min(u16::MAX as u32);
            l.retain(|x| x.0 - first < span);
            (k.first, k.span, k.m0) = (first as u16, span as u16, self.made.take(span, near));
            k.sigs = match &d.facts { Some(f) => f.sigs_from(first, span), None => { let p = self.sigs.add(span as usize); for x in &l { unsafe { p.add((x.0 - first) as usize).write(d.msig(x.0)); } } p } };
            if l.len() < span as usize { for i in 0..span { self.made.put(k.m0 + i, 0); } }
            for x in &l { self.made.put(k.m0 + x.0 - first, x.1); }
            // whom do they override?
            if data.vm != 0 && !is_if { let sigs = k.sigs(); for x in l.iter().filter(|x| x.1 & W_VIRTUAL != 0) { self.overrides(sup, sigs[(x.0 - first) as usize], c); } }
        }
        self.listed = l;

        // ---- collector layout ----
        let sl = if sup != NONE { self.heap.layouts[sup as usize] } else { self.heap.layouts[c as usize] };
        let mut l = Layout { kind: if sl.kind == K_REF { K_REF } else { K_OBJ }, shift: 0, nrefs: sl.nrefs, size: end + k.pad as u32, refs: sl.refs };
        if desc == b"Ljava/lang/String;" { l.kind = K_STR; }
        let is_reference = desc == b"Ljava/lang/ref/Reference;";
        if is_reference { l.kind = K_REF; }
        let fresh: Vec<Field> = if is_if || data.inf == 0 { vec![] } else { self.laid(c, |l| l.f[data.sf as usize..].iter().filter(|x| x.is_ref()).copied().collect()) };
        let mut v: Vec<u16> = vec![];
        if !fresh.is_empty() {
            v.reserve_exact(sl.nrefs as usize + fresh.len());
            v.extend_from_slice(sl.offs());
            for x in fresh {
                if is_reference && d.str(d.field_id(x.didx()).2) == b"referent" { self.heap.referent_off = x.off(); continue; }
                v.push(x.off() as u16);
            }
            (l.nrefs, l.refs) = (v.len() as u16, v.as_ptr());
        }
        self.heap.layouts.put(c as usize, l);

        // ---- class flags ----
        if sup != NONE { k.flags |= self.cls(sup).flags & (CF_FINALIZABLE | CF_REF); }
        match desc {
            b"Ljava/lang/ref/SoftReference;" => k.flags |= CF_SOFT,
            b"Ljava/lang/ref/WeakReference;" => k.flags |= CF_WEAK,
            b"Ljava/lang/ref/PhantomReference;" => k.flags |= CF_PHANTOM,
            b"Ljava/lang/ref/FinalizerReference;" => k.flags |= CF_FINREF,
            _ => {}
        }
        if sup != NONE && !is_if {
            if let Some(i) = self.find_sig(k, 0, self.finalize_sig, W_HERE | W_VIRTUAL) {
                let m = self.mth(self.method_at(c, i));
                // an empty finalize() does not make a class finalizable
                let empty = m.code != 0 && rd16(d.data, d.code(m.code).insns_off as usize) == 0x0e;
                if empty { k.flags &= !CF_FINALIZABLE } else { k.flags |= CF_FINALIZABLE }
            }
        }
        self.enter_class(c, loader, h);
        self.nloaded += 1;
        if self.trace & T_CLASS != 0 { self.log(3, "class", &format!("load {} from {}", pretty(desc), d.name)); }
        Ok(c)
    }
    pub fn package_of(d: &[u8]) -> &[u8] {
        match d.iter().rposition(|&c| c == b'/') { Some(p) => &d[..p], None => &[] }
    }
    pub fn same_package(&self, a: ClassId, b: ClassId) -> bool {
        let (x, y) = (self.cls(a), self.cls(b));
        x.loader() == y.loader() && Self::package_of(x.desc()) == Self::package_of(y.desc())
    }

    // ---- type tests ----
    pub fn instance_of(&mut self, c: ClassId, t: ClassId) -> bool {
        if c == t || t == self.k.object { return true; }
        let slot = ((c.wrapping_mul(31)) ^ t) as usize & (self.isa_cache.len() - 1);
        let (a, b, r) = self.isa_cache[slot];
        if a == c && b == t { return r; }
        let r = self.instance_of_slow(c, t);
        self.isa_cache[slot] = (c, t, r);
        r
    }
    fn instance_of_slow(&mut self, c: ClassId, t: ClassId) -> bool {
        let k = self.cls(t);
        if k.is_interface() { return self.interfaces(c).contains(&t) || c == t; }
        if k.is_array() {
            let e = self.cls(c).elem();
            if e == NONE { return false; }
            let (x, y) = (self.cls(e), self.cls(k.elem()));
            if x.prim != 0 || y.prim != 0 { return e == k.elem(); }
            return self.instance_of(e, k.elem());
        }
        let mut s = c;
        while s != NONE {
            if s == t { return true; }
            s = self.cls(s).sup;
        }
        false
    }

    // ---- members ----
    pub fn find_method_sig(&self, c: ClassId, sig: u32) -> Option<MethodId> {
        self.find_sig(self.cls(c), 0, sig, W_HERE).map(|i| self.method_at(c, i))
    }
    pub fn sig_of(name: &str, desc: &str) -> u32 {
        let mut h = Sig::default();
        h.add(name.as_bytes());
        h.add(desc.as_bytes());
        h.done()
    }
    /// JVMS-style lookup: class, superclasses, then superinterfaces.
    pub fn lookup_method(&self, c: ClassId, sig: u32) -> Option<MethodId> {
        let mut s = c;
        while s != NONE {
            if let Some(m) = self.find_method_sig(s, sig) { return Some(m); }
            s = self.cls(s).sup;
        }
        let mut best = None;
        for &i in self.interfaces(c) {
            if let Some(m) = self.find_method_sig(i, sig) {
                if self.mth(m).access() & (ACC_STATIC | ACC_PRIVATE) != 0 { continue; }
                match best {
                    None => best = Some(m),
                    Some(b) => {
                        let (bm, mm) = (self.mth(b), self.mth(m));
                        let better = (bm.access() & ACC_ABSTRACT != 0 && mm.access() & ACC_ABSTRACT == 0)
                            || (mm.access() & ACC_ABSTRACT == 0 && self.interfaces(i).contains(&bm.class));
                        if better { best = Some(m) }
                    }
                }
            }
        }
        best
    }
    pub fn method(&self, c: ClassId, name: &str, desc: &str) -> MethodId {
        match self.lookup_method(c, Self::sig_of(name, desc)) {
            Some(m) => m,
            None => panic!("no method {}.{}{}", self.cls(c).name(), name, desc),
        }
    }
    pub fn try_method(&self, c: ClassId, name: &str, desc: &str) -> Option<MethodId> { self.lookup_method(c, Self::sig_of(name, desc)) }
    pub fn find_field(&self, c: ClassId, name: &[u8], ty: Option<&[u8]>) -> Option<Field> {
        let mut s = c;
        while s != NONE {
            let k = self.cls(s);
            if k.nf != 0 {
                let d = self.dex(k.dex());
                if let Some((i, _)) = self.own_field(k, |x| { let (_, t, n) = d.field_id(x); d.str(n) == name && ty.map_or(true, |ty| d.type_desc(t) == ty) }) { return Some(self.field_at(s, i)); }
            }
            for &i in self.declared(s) {
                if let Some(f) = self.find_field(i, name, ty) { return Some(f); }
            }
            s = k.sup;
        }
        None
    }
    pub fn field_off(&self, c: ClassId, name: &str) -> u32 {
        match self.find_field(c, name.as_bytes(), None) {
            Some(f) => f.off(),
            None => panic!("no field {}.{}", self.cls(c).name(), name),
        }
    }

    // ---- constant pool resolution ----
    pub fn resolve_type(&mut self, d: &'static Dex, t: u32) -> Result<ClassId, Trap> {
        let c = self.known(d, TYPE, t);
        if c != 0 { return Ok(c - 1); }
        let c = self.load_class(d.type_desc(t), d.loader)?;
        self.learn(d, TYPE, t, c + 1);
        Ok(c)
    }
    pub fn resolve_field(&mut self, d: &'static Dex, i: u32) -> Result<Field, Trap> {
        let (ci, ti, ni) = d.field_id(i);
        let c = self.resolve_type(d, ci)?;
        match self.field_of(d, c, i).or_else(|| self.find_field(c, d.str(ni), Some(d.type_desc(ti)))) {
            Some(f) => { if !f.is_static() { self.learn(d, FIELD, i, f.off()); } Ok(f) }
            None => Err(Trap::New("Ljava/lang/NoSuchFieldError;", format!("{}.{} {}", self.cls(c).name(), String::from_utf8_lossy(d.str(ni)), pretty(d.type_desc(ti))))),
        }
    }
    /// The offset of the instance field that an instruction means
    #[inline(never)]
    pub fn offset_of(&mut self, d: &'static Dex, i: u32) -> Result<u32, Trap> { let f = self.resolve_field(d, i)?; if f.is_static() { Err(self.unlike(f)) } else { Ok(f.off()) } }
    /// The place of the static field that an instruction means. Its class is initialized for that, and the answer is kept once that is over: then nobody has to ask any more.
    #[inline(never)]
    pub fn place_of(&mut self, t: &Thread, d: &'static Dex, i: u32) -> Result<u32, Trap> {
        let f = self.resolve_field(d, i)?;
        if !f.is_static() { return Err(self.unlike(f)); }
        let k = self.cls(f.class());
        if k.status != Status::Initialized { self.ensure_init(t, f.class())?; }
        let at = k.statics() + f.off();
        if k.status == Status::Initialized { self.learn(d, STATIC, i, at); }
        Ok(at)
    }
    #[cold]
    fn unlike(&self, f: Field) -> Trap { Trap::New("Ljava/lang/IncompatibleClassChangeError;", format!("Expected '{}.{}' to be {}", self.cls(f.class()).name(), String::from_utf8_lossy(self.fname(f)), if f.is_static() { "an instance field rather than a static field" } else { "a static field rather than an instance field" })) }
    pub fn resolve_method(&mut self, d: &'static Dex, i: u32) -> Result<MethodId, Trap> {
        let m = self.known(d, METHOD, i);
        if m != 0 { return Ok(m - 1); }
        let (ci, pi, ni) = d.method_id(i);
        let c = self.resolve_type(d, ci)?;
        let sig = d.msig(i);
        match self.lookup_method(c, sig) {
            Some(m) => { self.learn(d, METHOD, i, m + 1); Ok(m) }
            None => Err(Trap::New("Ljava/lang/NoSuchMethodError;", format!("{}.{}{}", self.cls(c).name(), String::from_utf8_lossy(d.str(ni)), String::from_utf8_lossy(&d.proto_desc(pi))))),
        }
    }
    pub fn resolve_string(&mut self, d: &'static Dex, i: u32) -> Ref {
        let r = d.r_strings.get(i);
        if r != 0 { return r; }
        let s = self.str_mutf8(d.str(i));
        let s = self.intern(s);
        d.r_strings.set(i, s);
        self.new_strs.push((d.id, i));
        s
    }

    /// Class c, below `sup`, has a virtual method with this signature. Whom it overrides is told so.
    pub fn overrides(&mut self, sup: ClassId, sig: u32, c: ClassId) {
        let Some((s, i)) = self.overridden(sup, sig, c) else { return };
        let w = self.made.get(self.cls(s).m0 + i);
        *w |= W_OVER;
        let m = *w & W_NUMBER;
        if m == 0 { return; }
        let x = self.methods.get(m);
        x.bits |= M_OVER;
        #[cfg(target_arch = "x86_64")]
        if x.bits & M_SURE != 0 { x.bits &= !M_SURE; crate::dj::overridden(self, m); }
    }
    /// The virtual method of `sup` or above that a method with this signature in class c overrides: its class, and which one there
    fn overridden(&self, sup: ClassId, sig: u32, c: ClassId) -> Option<(ClassId, u32)> {
        let mut s = sup;
        while s != NONE {
            let k = self.cls(s);
            let mut a = 0;
            while let Some(i) = self.find_sig(k, a, sig, W_HERE | W_VIRTUAL) {
                a = i as usize + 1;
                // package private methods are only overridden inside their package
                if *self.made.get(k.m0 + i) & W_PACKAGE == 0 || self.same_package(s, c) { return Some((s, i)); }
            }
            s = k.sup;
        }
        None
    }
    /// The topmost one of those that virtual method i of class c overrides, or itself: who has the same one takes its place
    fn topmost(&self, mut c: ClassId, mut i: u32) -> (ClassId, u32) {
        loop { let k = self.cls(c); match self.overridden(k.sup, k.sigs()[i as usize], c) { Some(x) => (c, i) = x, None => return (c, i) } }
    }
    /// Implementation of a virtual or interface method for a receiver class. What was found is
    /// kept in one table for all classes; that is as fast as a table for each and takes a
    /// hundredth of the memory.
    #[inline]
    pub fn select(&mut self, rc: ClassId, m: MethodId) -> MethodId {
        let x = self.mth(m);
        if rc == x.class || x.access() & (ACC_PRIVATE | ACC_FINAL) != 0 { return m; }
        let slot = (rc.wrapping_mul(0x9e37_79b1) ^ m.wrapping_mul(0x85eb_ca6b)) as usize >> 7 & (self.imt.len() - 1);
        let (a, b, r) = self.imt[slot];
        if a == rc && b == m { return r; }
        self.select_slow(rc, m, slot)
    }
    #[inline(never)]
    fn select_slow(&mut self, rc: ClassId, m: MethodId, slot: usize) -> MethodId {
        if cfg!(feature = "trace") && rc >= self.classes.len() { self.stale(m); }
        let x = self.mth(m);
        let iface = self.cls(x.class).is_interface();
        let sig = self.sig(m);
        // who overrides it has the same name and descriptor. The other way round that is not so if only a package sees it
        let top = if !iface && x.access() & (ACC_PUBLIC | ACC_PROTECTED | ACC_PRIVATE) == 0 { Some(self.topmost(x.class, x.at as u32)) } else { None };
        let mut res = NONE;
        let mut s = rc;
        'found: while s != NONE && !(s == x.class && !iface) {
            let k = self.cls(s);
            let mut a = 0;
            while let Some(i) = self.find_sig(k, a, sig, W_HERE | W_VIRTUAL | if iface { W_PUBLIC } else { 0 }) {
                a = i as usize + 1;
                if top.map_or(true, |t| self.topmost(s, i) == t) { res = self.method_at(s, i); break 'found; }
            }
            s = k.sup;
        }
        if res == NONE { res = if iface { self.lookup_method(rc, sig).unwrap_or(m) } else { m }; }
        self.mark(rc, res);
        self.imt[slot] = (rc, m, res);
        res
    }

    // ---- java.lang.Class objects ----
    pub fn mirror(&mut self, c: ClassId) -> Ref {
        let k = self.cls(c);
        let r = *self.mirrors.get(c);
        if r != 0 { return r; }
        let sup = if k.sup != NONE && !k.is_interface() { self.mirror(k.sup) } else { 0 };
        let elem = if k.elem() != NONE { self.mirror(k.elem()) } else { 0 };
        let o = self.k.o_class;
        let r = self.heap.new_obj(self.k.class);
        self.heap.w32(r, o.id, c);
        let mut acc = k.access();
        if k.is_array() { acc = (acc & 0xffff) | ACC_FINAL | ACC_ABSTRACT; }
        self.heap.w32(r, o.access, acc);
        self.heap.wref(r, o.super_class, sup);
        self.heap.wref(r, o.component, elem);
        self.heap.w32(r, o.def_idx, k.def());
        self.heap.w32(r, o.status, 0xe0000000);
        if k.flags & CF_FINALIZABLE != 0 { self.heap.w32(r, o.class_flags, 0x80000000); }
        if k.prim != 0 {
            let (code, sh) = match k.prim { b'Z' => (1, 0), b'B' => (2, 0), b'C' => (3, 1), b'S' => (4, 1), b'I' => (5, 2), b'J' => (6, 3), b'F' => (7, 2), b'D' => (8, 3), _ => (9, 0) };
            self.heap.w32(r, o.prim, code | sh << 16);
        }
        let l = self.loaders[k.loader() as usize].obj;
        self.heap.wref(r, o.loader, l);
        *self.mirrors.get(c) = r;
        self.new_mirrors.push(c);
        r
    }
    #[inline(always)]
    pub fn class_from_mirror(&self, r: Ref) -> ClassId { self.heap.r32(r, self.k.o_class.id) }
}
