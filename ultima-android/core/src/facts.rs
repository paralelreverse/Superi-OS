//! What can be said about the methods and fields of a DEX file once and for all.
//!
//! A class that is loaded needs for each of its methods the hash of its name and descriptor, which are up to a dozen strings in as many places of the file, how many
//! words its arguments take, what it returns, and later whether its code is something that needs no frame. All of that follows from the file alone. So after an app was
//! opened for the first time it is worked out in pauses, a millisecond at a time, and written down next to the index of its classes (`facts-<key>.idx`), once for
//! each version of an app. From then on it is mapped: seven bytes for a method and a field, a twentieth of the DEX files, clean pages of a file that nobody has to
//! read before they are needed. Without the file everything is worked out from the DEX file when it is needed.
use crate::dex::*;
use crate::vm::*;

/// For each method, its hash and two bytes; for each field the first character of its type. They are where the DEX file has them in its lists.
#[derive(Clone, Copy)]
pub struct Facts { sigs: &'static [u8], kinds: &'static [u8], fields: &'static [u8] }
/// In the two bytes: the words of the arguments without `this`, what comes back, and the code
const INS: u16 = 0xff;
const RET: u32 = 8;
const CODE: u32 = 10;
/// The code: not looked at, or not here; it needs a frame; it returns at once; two classes say that they have it
const PLAIN: u16 = 1;
const EMPTY: u16 = 2;
const TWICE: u16 = 3;
/// Behind all of it. Another one if anything here or in `Sig` changes
const END: [u8; 8] = *b"facts  1";
/// After the first picture, and at a time
const START: u64 = 3_000_000_000;
const TURN: u64 = 1_500_000;

impl Facts {
    fn size(d: &Dex) -> usize { (d.n_methods as usize * 6 + d.n_fields as usize).next_multiple_of(4) }
    fn of(d: &Dex, b: &'static [u8]) -> Facts { let (m, f) = (d.n_methods as usize, d.n_fields as usize); Facts { sigs: &b[..m * 4], kinds: &b[m * 4..m * 6], fields: &b[m * 6..m * 6 + f] } }
    #[inline(always)]
    pub fn sig(&self, m: u32) -> u32 { rd32(self.sigs, m as usize * 4) }
    /// The hashes of n methods, from that one on
    pub fn sigs_from(&self, m: u32, n: u32) -> *const u32 { let b = &self.sigs[m as usize * 4..(m + n) as usize * 4]; crate::mem::all(b); assert!(b.as_ptr() as usize % 4 == 0); b.as_ptr() as *const u32 }
    /// The words of the arguments, and the first character of what comes back: only L, J, V, or I for anything else
    #[inline(always)]
    pub fn shape(&self, m: u32) -> (u32, u8) { let k = rd16(self.kinds, m as usize * 2); ((k & INS) as u32, b"ILJV"[(k >> RET & 3) as usize]) }
    /// Does its code need no frame because it does nothing (true), or is there nothing special about it (false)?
    #[inline(always)]
    pub fn code(&self, m: u32) -> Option<bool> { match rd16(self.kinds, m as usize * 2) >> CODE & 3 { PLAIN => Some(false), EMPTY => Some(true), _ => None } }
    #[inline(always)]
    pub fn field(&self, f: u32) -> u8 { rd8(self.fields, f as usize) }
}
impl Dex {
    /// Hash of name and descriptor of method number i
    #[inline]
    pub fn msig(&self, i: u32) -> u32 { match &self.facts { Some(f) => f.sig(i), None => { let (_, p, n) = self.method_id(i); self.sig_hash(n, p) } } }
    /// First character of the type of field number i
    #[inline]
    pub fn ftype(&self, i: u32) -> u8 { match &self.facts { Some(f) => f.field(i), None => self.type_desc(self.field_id(i).1)[0] } }
    /// See `Facts::shape`
    #[inline]
    pub fn mshape(&self, i: u32) -> (u32, u8) { match &self.facts { Some(f) => f.shape(i), None => shape(self.shorty(self.method_id(i).1)) } }
}
fn shape(sh: &[u8]) -> (u32, u8) { (sh[1..].iter().map(|c| 1 + matches!(c, b'J' | b'D') as u32).sum(), match sh[0] { b'L' => b'L', b'J' | b'D' => b'J', b'V' => b'V', _ => b'I' }) }
/// Is there nothing to know about this code, or is it empty? None: it may be one that reads or writes a field, `analyse` has to look which.
fn code(d: &Dex, at: u32, fixed: bool) -> Option<bool> {
    let c = d.code(at);
    let w = |i: usize| rd16(d.data, c.insns_off as usize + i * 2);
    let op = w(0) & 0xff;
    if c.insns_size == 1 && op == 0x0e { return Some(true); }
    if !fixed && c.insns_size == 3 && (0x52..=0x5f).contains(&op) { None } else { Some(false) }
}

/// Work that waits for a pause: groups of files, how far we are in the first one (file, method or class or byte), and what is known of its present file
#[derive(Default)]
pub struct Later { todo: Vec<(Vec<u32>, String)>, file: usize, stage: u8, at: u32, /* what of it is not in the file yet */ buf: Vec<u8>, from: u64, /* bytes in the file so far */ wrote: u64 }

/// These files have come, and this is where the facts about them are kept. A system image can bring those about its own code (`with`).
pub fn came(vm: &mut Vm, files: &[u32], path: String, with: Option<String>) {
    if with.is_some_and(|p| attach(vm, files, &p)) || attach(vm, files, &path) { return; }
    // (what an app has unpacked itself may be another one each time)
    if files.iter().all(|d| vm.dexes[*d as usize].name != "<memory>") { vm.facts.todo.push((files.to_vec(), path)); }
    #[cfg(feature = "trace")]
    if check() { while step(vm, u64::MAX, u64::MAX) == 0 {} }
}
/// For tests: TINYDROID_FAKTA=check has them at once, and compares each one that is used with the DEX file
#[cfg(feature = "trace")]
fn check() -> bool { static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *C.get_or_init(|| std::env::var("TINYDROID_FAKTA").map_or(false, |v| v == "check")) }
/// Is it the same as what the file says? For a class that is loaded
#[cfg(feature = "trace")]
pub fn prove(d: &Dex, m: u32, at: u32, fixed: bool) {
    if !check() { return; }
    let Some(f) = &d.facts else { return };
    let (_, p, n) = d.method_id(m);
    assert!(f.sig(m) == d.sig_hash(n, p) && f.shape(m) == shape(d.shorty(p)), "facts: method {m} of {}", d.name);
    if at != 0 { assert!(f.code(m) == code(d, at, fixed), "facts: code of method {m} of {}", d.name); }
}
fn attach(vm: &mut Vm, files: &[u32], path: &str) -> bool {
    let Some(b) = vm.ext.files.map_file(path) else { return false };
    let n: usize = files.iter().map(|d| Facts::size(&vm.dexes[*d as usize])).sum();
    if b.len() != n + END.len() { return false; }
    crate::mem::at(b, n, END.len());
    if b[n..] != END { return false; }
    let mut o = 0;
    for d in files { let d = &mut vm.dexes[*d as usize]; let k = Facts::size(d); d.facts = Some(Facts::of(d, &b[o..o + k])); o += k; }
    true
}
/// Nobody waits for anything for the next `pause` ns. Returns when there is more to do, in ns from now, u64::MAX for nothing.
pub fn step(vm: &mut Vm, now: u64, pause: u64) -> u64 {
    if vm.facts.todo.is_empty() { return u64::MAX; }
    if now != u64::MAX {
        if vm.ext.fw.screen.seq == 0 { return u64::MAX; }
        if vm.facts.from == 0 { vm.facts.from = now; }
        let due = vm.facts.from + START;
        if now < due { return due - now; }
    }
    // (the clock of the host: that of the standard library ends the program in a browser)
    let (t0, turn) = (vm.host.now(), (pause / 4).min(TURN));
    let mut l = std::mem::take(&mut vm.facts);
    let mut first = true;
    let mut done = false;
    while !done && (std::mem::take(&mut first) || vm.host.now() - t0 < turn) { done = l.some(vm); }
    if done { let f = l.from; l = Later { todo: l.todo.split_off(1), from: f, ..Later::default() }; }
    // (the files that came meanwhile)
    let new = std::mem::take(&mut vm.facts.todo);
    l.todo.extend(new);
    vm.facts = l;
    if vm.facts.todo.is_empty() { u64::MAX } else { 0 }
}
impl Later {
    /// A little of it, a few dozen microseconds. Is the first group done, or is there nothing to be done about it?
    fn some(&mut self, vm: &mut Vm) -> bool {
        let (files, path) = &self.todo[0];
        let part = format!("{path}.new");
        let Some(&id) = files.get(self.file) else {
            // under its name only when all of it is there
            if put(vm, &part, &END, self.wrote) { if vm.ext.files.fs.rename(&part, path).is_ok() { attach(vm, files, path); } else { let _ = vm.ext.files.fs.remove(&part, Some(false)); } }
            return true;
        };
        let d = vm.dex(id);
        let (m, a) = (d.n_methods as usize, self.at);
        match self.stage {
            0 => {
                let e = (a + 256).min(d.n_methods);
                for i in a..e { let (_, p, n) = d.method_id(i); self.buf.extend(d.sig_hash(n, p).to_le_bytes()); }
                if !self.pour(vm, &part, e == d.n_methods) { return true; }
                self.next(e, d.n_methods);
            }
            1 => {
                if a == 0 { self.buf.resize(m * 2, 0); }
                let e = (a + 512).min(d.n_methods);
                for i in a..e {
                    let (ins, ret) = shape(d.shorty(d.method_id(i).1));
                    let k = ins as u16 & INS | match ret { b'L' => 1, b'J' => 2, b'V' => 3, _ => 0 } << RET;
                    self.buf[i as usize * 2..][..2].copy_from_slice(&k.to_le_bytes());
                }
                self.next(e, d.n_methods);
            }
            2 => {
                let e = (a + 32).min(d.n_classes);
                for i in a..e {
                    let c = ClassData::new(d, d.class_def(i).data_off);
                    let (mut o, mut idx) = (c.off, 0);
                    for _ in 0..c.sf + c.inf { uleb(d.data, &mut o); uleb(d.data, &mut o); }
                    for k in 0..c.dm + c.vm {
                        if k == c.dm { idx = 0; }
                        idx += uleb(d.data, &mut o);
                        let (acc, at) = (uleb(d.data, &mut o), uleb(d.data, &mut o));
                        if at == 0 || idx >= d.n_methods { continue; }
                        let b = &mut self.buf[idx as usize * 2..][..2];
                        let was = u16::from_le_bytes([b[0], b[1]]);
                        let c = if was >> CODE & 3 != 0 { TWICE } else { match code(d, at, acc & crate::class::ACC_STATIC != 0) { Some(false) => PLAIN, Some(true) => EMPTY, None => 0 } };
                        b.copy_from_slice(&(was & !(3 << CODE) | c << CODE).to_le_bytes());
                    }
                }
                self.next(e, d.n_classes);
            }
            3 => {
                if !self.pour(vm, &part, true) { return true; }
                self.next(0, 0);
            }
            _ => {
                let e = (a + 1024).min(d.n_fields);
                for i in a..e { self.buf.push(d.type_desc(d.field_id(i).1)[0]); }
                if e == d.n_fields { let n = m * 6 + e as usize; self.buf.resize(self.buf.len() + Facts::size(d) - n, 0); }
                if !self.pour(vm, &part, e == d.n_fields) { return true; }
                self.next(e, d.n_fields);
                if self.stage == 5 {
                    (self.stage, self.file) = (0, self.file + 1);
                    // most of what was read is not needed again soon
                    vm.host.forget(d.data);
                }
            }
        }
        false
    }
    /// A little at a time goes to the file, or all that there is. False: that cannot be done (`put`).
    fn pour(&mut self, vm: &mut Vm, part: &str, all: bool) -> bool {
        if self.buf.len() < 1 << 15 && !all { return true; }
        if !self.buf.is_empty() && !put(vm, part, &self.buf, self.wrote) { return false; }
        self.wrote += self.buf.len() as u64;
        if all { self.buf = vec![]; } else { self.buf.clear(); }
        true
    }
    fn next(&mut self, at: u32, all: u32) { if at == all { (self.stage, self.at) = (self.stage + 1, 0); } else { self.at = at; } }
}
/// Behind the `at` bytes that are in the file, which is not kept open: the app could see that. Another process of the same app may be about to write the same file. Then
/// this one leaves it alone, and what the other one makes of it is there the next time.
fn put(vm: &mut Vm, path: &str, b: &[u8], at: u64) -> bool {
    let there = vm.ext.files.fs.stat(path, true).ok();
    // (what nobody has gone on with for a minute was left behind)
    if at == 0 && there.as_ref().is_some_and(|s| s.size > 0 && vm.host.wall_ms() as i64 - s.mtime < 60_000) || at != 0 && there.map(|s| s.size) != Some(at) { return false; }
    let Ok(fd) = vm.ext.files.open(path, if at == 0 { 0o1101 } else { 1 }, 0o600) else { return false };
    let r = vm.ext.files.write(fd, b, Some(at)) == Ok(b.len());
    let _ = vm.ext.files.close(fd);
    if !r { let _ = vm.ext.files.fs.remove(path, Some(false)); }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Files that were written before stay, so the hash has to stay, too. If it changes on purpose, `END` has to.
    #[test]
    fn hashes_stay() { assert_eq!((END, Vm::sig_of("toString", "()Ljava/lang/String;"), Vm::sig_of("<init>", "()V")), (*b"facts  1", 2268960743, 2148480576)); }
    #[test]
    fn shapes() {
        assert_eq!(shape(b"V"), (0, b'V'));
        assert_eq!(shape(b"LIJLD"), (6, b'L'));
        assert_eq!((shape(b"DZ"), shape(b"JF"), shape(b"ZL"), shape(b"F")), ((1, b'J'), (1, b'J'), (1, b'I'), (0, b'I')));
        let (sigs, kinds): (&'static [u8], &'static [u8]) = (&[1, 0, 0, 0, 2, 0, 0, 0], &[6, 1 | 1 << 2, 255, 3 | 2 << 2]);
        let f = Facts { sigs, kinds, fields: b"ZL" };
        assert_eq!((f.sig(1), f.shape(0), f.code(0), f.shape(1), f.code(1), f.field(1)), (2, (6, b'L'), Some(false), (255, b'V'), Some(true), b'L'));
    }
}
