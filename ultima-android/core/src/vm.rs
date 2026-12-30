// Parts follow rustc-hash (Apache-2.0), some texts Android (Apache-2.0), see NOTICE
//! The virtual machine state: threads, monitors, strings, roots, scheduler.
//!
//! Everything runs on one OS thread. Java threads are green threads whose
//! frames live in small growable buffers, native methods are leaf functions,
//! and whatever would block or call back into Java is expressed as a `Trap`.
//! That makes a thread cost about a kilobyte, needs no locks or atomics, and
//! is the same code natively and in WebAssembly.
use crate::class::*;
use crate::dex::*;
use crate::heap::*;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

#[derive(Default)]
pub struct Fx(u64);
impl Hasher for Fx {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, b: &[u8]) { for &c in b { self.write_u64(c as u64) } }
    fn write_u32(&mut self, v: u32) { self.write_u64(v as u64) }
    fn write_usize(&mut self, v: usize) { self.write_u64(v as u64) }
    fn write_u64(&mut self, v: u64) { self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95); }
}
pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;
/// How far somebody has got who looks at all roots part by part (`Vm::some_roots`): which table, and where in it
#[derive(Clone, Copy, Default, PartialEq)]
pub struct RootAt { pub table: u8, pub i: u32, pub j: u32 }
impl RootAt { pub const END: RootAt = RootAt { table: 7, i: 0, j: 0 }; }
pub type Set<K> = HashSet<K, BuildHasherDefault<Fx>>;

pub const T_CLASS: u32 = 1;
pub const T_CALL: u32 = 2;
pub const T_EXC: u32 = 4;
pub const T_NATIVE: u32 = 8;
pub const T_GC: u32 = 16;
pub const T_THREAD: u32 = 32;
pub const T_JNI: u32 = 1 << 8;
pub const T_SVC: u32 = 1 << 9;
pub const T_STEP: u32 = 1 << 10;
/// native methods that take longer than 3 ms: nothing else goes on meanwhile
pub const T_SLOW: u32 = 1 << 11;

// ---- native interface ----
pub type NRes = Result<u64, Trap>;
pub type NativeFn = fn(&mut Vm, A) -> NRes;
pub type ContFn = fn(&mut Vm, &[u32], Result<u64, Ref>) -> NRes;

/// Arguments of a native method: 32-bit slots, long and double take two.
#[derive(Clone, Copy)]
pub struct A(pub *const u32);
impl A {
    #[inline(always)] pub fn r(&self, i: usize) -> Ref { unsafe { *self.0.add(i) } }
    #[inline(always)] pub fn u(&self, i: usize) -> u32 { unsafe { *self.0.add(i) } }
    #[inline(always)] pub fn i(&self, i: usize) -> i32 { unsafe { *self.0.add(i) as i32 } }
    #[inline(always)] pub fn z(&self, i: usize) -> bool { unsafe { *self.0.add(i) != 0 } }
    #[inline(always)] pub fn f(&self, i: usize) -> f32 { f32::from_bits(self.u(i)) }
    #[inline(always)] pub fn j(&self, i: usize) -> i64 { unsafe { (self.0.add(i) as *const i64).read_unaligned() } }
    #[inline(always)] pub fn d(&self, i: usize) -> f64 { f64::from_bits(self.j(i) as u64) }
}

pub struct Call {
    pub m: MethodId,
    pub args: Vec<u32>,
    pub cont: Option<ContFn>,
    pub st: Vec<u32>,
    pub refs: u32, // bit i: st[i] is a reference
    pub catch: bool,
    pub retry: bool,
    pub by: MethodId, // the native method that calls, for stack traces, unless it has a frame of its own
}
pub enum Trap {
    Throw(Ref),
    New(&'static str, String),
    Call(Box<Call>),
    Init(ClassId, MethodId),
    Block(Wait),
    Yield,
    Exit(i32),
}
impl Trap {
    pub fn call(m: MethodId, args: &[u32]) -> Trap {
        Trap::Call(Box::new(Call { m, args: args.to_vec(), cont: None, st: vec![], refs: 0, catch: false, retry: false, by: NONE }))
    }
    pub fn then(self, f: ContFn, st: &[u32], refs: u32) -> Trap {
        match self { Trap::Call(mut c) => { c.cont = Some(f); c.st = st.to_vec(); c.refs = refs; Trap::Call(c) } t => t }
    }
    pub fn catching(self) -> Trap { match self { Trap::Call(mut c) => { c.catch = true; Trap::Call(c) } t => t } }
    pub fn retry(self) -> Trap { match self { Trap::Call(mut c) => { c.retry = true; Trap::Call(c) } t => t } }
}

#[derive(Default)]
pub struct Nats {
    pub fns: Vec<NativeFn>,
    /// those that translated code may call without a frame, by number: `l` and `q` below
    leaf: Set<u32>, quick: Set<u32>,
    map: Map<u32, (u32, bool)>,
    classes: Set<u32>,
    /// a bit for some of the hash of each name, without what may stand behind it: most methods of a class with natives are none
    names: Vec<u64>,
    cur: &'static str,
}
impl Nats {
    pub fn class(&mut self, d: &'static str) { self.cur = d; self.classes.insert(hash_bytes(d.as_bytes())); }
    fn named(&mut self, n: &str) { let h = hash_bytes(n.split('(').next().unwrap().as_bytes()); self.names.resize(1 << 10, 0); self.names[(h >> 6 & 1023) as usize] |= 1 << (h & 63); }
    fn key(c: &[u8], n: &[u8], s: &[u8]) -> u32 {
        let mut h = hash_bytes(c);
        for &b in n.iter().chain(s) { h = (h ^ b as u32).wrapping_mul(0x0100_0193); }
        h
    }
    /// `name` or `name(sig)ret`
    pub fn n(&mut self, name: &'static str, f: NativeFn) {
        let k = Self::key(self.cur.as_bytes(), name.as_bytes(), b"");
        self.fns.push(f);
        self.map.insert(k, (self.fns.len() as u32 - 1, false));
        self.named(name);
    }
    /// A leaf: it waits for nobody, does not ask who called or who runs, makes no objects, and cannot fail.
    pub fn l(&mut self, name: &'static str, f: NativeFn) { self.n(name, f); self.leaf.insert(self.fns.len() as u32); }
    /// The same, but it may make objects, and it may fail, as long as it has not done anything by then.
    pub fn q(&mut self, name: &'static str, f: NativeFn) { self.n(name, f); self.quick.insert(self.fns.len() as u32); }
    /// `nat` of a method: is it one of `l`, or of `q`?
    pub fn kind(&self, nat: u32) -> (bool, bool) { (self.leaf.contains(&nat), self.quick.contains(&nat)) }
    /// run `f` before the Java body
    pub fn hook(&mut self, name: &'static str, f: NativeFn) {
        let k = Self::key(self.cur.as_bytes(), name.as_bytes(), b"");
        self.fns.push(f);
        self.map.insert(k, (self.fns.len() as u32 - 1, true));
        self.named(name);
    }
    /// Is there something for the class whose name has this hash?
    pub fn has_class(&self, h: u32) -> bool { self.classes.contains(&h) }
    pub fn find(&self, c: &[u8], name: &[u8], sig: impl Fn() -> Vec<u8>) -> Option<(u32, bool)> {
        let h = hash_bytes(name);
        if self.names[(h >> 6 & 1023) as usize] >> (h & 63) & 1 == 0 { return None; }
        self.map.get(&Self::key(c, name, &sig())).or_else(|| self.map.get(&Self::key(c, name, b""))).copied()
    }
}

// ---- threads ----
pub const HDR: u32 = 5;
/// How many words before this one the frame of the caller begins
pub const F_PREV: u32 = 0;
/// Beside the one above: translated code writes both at once
pub const F_FLAGS: u32 = 1;
pub const F_METHOD: u32 = 2;
pub const F_PC: u32 = 3;
pub const F_LOCK: u32 = 4;
pub const FK_DEX: u32 = 0;
pub const FK_NATIVE: u32 = 1;
pub const FK_CONT: u32 = 2;
pub const FK_BASE: u32 = 3;
pub const FK_MASK: u32 = 3;
pub const FF_RETRY: u32 = 4;
pub const FF_CLINIT: u32 = 8;
pub const FF_LOCKED: u32 = 16;
pub const FF_CATCH: u32 = 32;
/// A call of a service of the system that takes longer than others wait for it (front.rs `serve`)
pub const FF_LONG: u32 = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wait { None, Monitor(Ref), Cond(Ref), Sleep, Park, Init(ClassId), Poll(u32), Io(i32, bool), Futex(u64), Job, Never }

pub struct Thread {
    /// stands still while another one runs a signal handler in its name
    pub held: bool,
    /// its uncaught exception is being handled
    pub dying: bool,
    pub id: u32,
    pub peer: Ref,
    pub stack: *mut u32,
    pub cap: u32,
    pub fp: u32,
    pub sp: u32,
    pub ret: u64,
    pub ret_ref: bool,
    pub exc: Ref,
    pub wait: Wait,
    pub wake_at: u64,
    pub wseq: u64,
    pub signaled: bool,
    pub nstate: u32,
    pub saved: u32,
    pub interrupted: bool,
    pub permit: bool,
    pub dead: bool,
    /// as on Linux: -20 much time, 19 hardly any
    pub nice: i32,
    /// time used, weighed by the above; who has the least runs next
    pub vrt: u64,
    /// The same on the other hands, not weighed. What somebody has had there he has taken from nobody at home, so it does not count when he is back:
    /// one that had computed for a tenth of a second waited for more than one behind a main thread that never slept.
    pub far: u64,
    pub slept: bool,
    pub name: String,
    pub insns: u64,
    /// time on the processor
    pub ns: u64,
    pub result: Option<Result<u64, Ref>>, // for host calls
    pub host: bool,
    /// Somebody had access to it since the last collection. Otherwise its frames lead to old objects only.
    pub fresh: bool,
    /// It runs native code that computes: any hand may go on with it (hands.rs). And which one does at the moment
    pub out: bool, pub on: u8,
}
/// The scheduler looks at every thread each time, so they lie together and not wherever there was room.
pub struct Slot(std::ptr::NonNull<Thread>);
impl std::ops::Deref for Slot { type Target = Thread; #[inline(always)] fn deref(&self) -> &Thread { unsafe { self.0.as_ref() } } }
impl std::ops::DerefMut for Slot { #[inline(always)] fn deref_mut(&mut self) -> &mut Thread { unsafe { self.0.as_mut() } } }
/// Places in `isa_cache`
pub const ISA: usize = 2048;
const STACK0: u32 = 256;
const STACK_MAX: u32 = 1 << 18;

const OOM: &str = "Ljava/lang/OutOfMemoryError;";
fn alloc_words(n: u32) -> *mut u32 { Box::leak(vec![0u32; n as usize].into_boxed_slice()).as_mut_ptr() }
unsafe fn free_words(p: *mut u32, n: u32) { drop(Box::from_raw(std::slice::from_raw_parts_mut(p, n as usize))) }

impl Thread {
    #[inline(always)]
    pub fn w(&self, i: u32) -> &mut u32 { unsafe { &mut *self.stack.add(i as usize) } }
    #[inline(always)]
    pub fn reg(&self, i: u32) -> &mut u32 { self.w(self.fp + HDR + i) }
    /// Make room for `n` more words. False on overflow.
    #[inline]
    pub fn ensure(&mut self, n: u32) -> bool {
        if self.sp + n + 32 <= self.cap { return true; }
        self.grow(n)
    }
    #[cold]
    fn grow(&mut self, n: u32) -> bool {
        let mut c = self.cap * 2;
        while self.sp + n + 32 > c { c *= 2; }
        if c > STACK_MAX { return false; }
        let p = alloc_words(c);
        unsafe {
            std::ptr::copy_nonoverlapping(self.stack, p, self.sp as usize);
            free_words(self.stack, self.cap);
        }
        self.stack = p;
        self.cap = c;
        true
    }
    pub fn shrink(&mut self) {
        let mut c = self.cap;
        while c > STACK0 && (self.sp + 64) * 2 < c { c /= 2; }
        if c < self.cap {
            let p = alloc_words(c);
            unsafe {
                std::ptr::copy_nonoverlapping(self.stack, p, self.sp as usize);
                free_words(self.stack, self.cap);
            }
            self.stack = p;
            self.cap = c;
        }
    }
}

pub struct Mon { pub owner: u32, pub count: u32 }

pub struct Loader { pub obj: Ref }

#[derive(Default, Clone, Copy)]
pub struct ClassOffs {
    pub id: u32, pub access: u32, pub super_class: u32, pub component: u32, pub def_idx: u32, pub status: u32,
    pub class_flags: u32, pub prim: u32, pub loader: u32, pub iftable: u32, pub name: u32,
}
#[derive(Default)]
pub struct Known {
    pub object: ClassId, pub class: ClassId, pub string: ClassId, pub throwable: ClassId, pub thread: ClassId,
    pub object_arr: ClassId, pub string_arr: ClassId, pub class_arr: ClassId,
    pub z_arr: ClassId, pub b_arr: ClassId, pub c_arr: ClassId, pub s_arr: ClassId, pub i_arr: ClassId, pub j_arr: ClassId, pub f_arr: ClassId, pub d_arr: ClassId,
    pub prims: [ClassId; 9], // Z B C S I J F D V
    pub boxes: [ClassId; 9],
    pub box_off: [u32; 9],
    pub cloneable: ClassId,
    pub o_class: ClassOffs,
    pub thr_msg: u32, pub thr_cause: u32, pub thr_bt: u32, pub thr_st: u32, pub thr_supp: u32,
    pub th_peer: u32, pub th_name: u32, pub th_daemon: u32, pub th_lock: u32, pub th_group: u32, pub th_prio: u32, pub th_block: u32,
    pub ref_queue: u32, pub ref_next: u32, pub ref_pending: u32, pub fin_zombie: u32,
    pub sb_value: u32, pub sb_count: u32,
    pub main_group: Ref, pub sys_group: Ref,
}

/// Services of the platform the VM is running on.
/// Where a new picture goes, and where the last one is: None if nobody has all of it. It may be the same place. Lines from top to bottom, four bytes for a
/// pixel, the first one red, or blue if `turned`.
#[derive(Clone, Copy)]
pub struct Sheets { pub to: *mut u8, pub last: Option<*const u8>, pub stride: usize, pub turned: bool }
pub trait Host {
    fn now(&self) -> u64; // monotonic nanoseconds
    fn wall_ms(&self) -> i64;
    /// Processor time of this process in ns, for measuring; 0 if unknown
    fn spent(&self) -> u64 { 0 }
    fn log(&mut self, prio: i32, tag: &str, msg: &str);
    fn random(&mut self, b: &mut [u8]);
    /// Mapped file data that will hardly be needed again.
    fn forget(&mut self, _d: &'static [u8]) {}
    /// Resident memory in KiB, and what of it is pages of files; cheap enough to ask ten times a second; 0 if unknown.
    fn resident(&self) -> (u64, u64) { (0, 0) }
    /// memory statistics for reports, in KiB: (resident, private)
    fn rss_kb(&self) -> (u64, u64) { (0, 0) }
    /// For people: KiB that this process has for itself, as the tools of the computer say it, and what of files is in memory beside that because there is room. (0, 0): not known
    fn shown(&self) -> (u64, u64) { (0, 0) }
    /// Bytes written so far: to the disk, and to files that are only in memory
    fn written(&self) -> (u64, u64) { (0, 0) }
    /// The beat of the monitor for about `hz` pictures a second (0: no wish; `game`: exactly so many): a moment at which it is a good time to begin one, the time to
    /// the next, and the time between two pictures of the monitor itself. None: any grid will do. (`fw::pulse::fit` knows which one is best.)
    fn beat(&mut self, _hz: u32, _game: bool) -> Option<(u64, u64, u64)> { None }
    /// The picture that comes next (`show`) should not be seen before this moment, or things move unevenly. It is nearly always over already.
    fn hold(&mut self, _until: u64) {}
    /// What there is to say about the way of the last `n` pictures into the window (fw/ledger.rs); 0: count from now on
    fn way(&mut self, _n: u32) -> String { String::new() }
    /// The device was turned: from the next picture on it is so big.
    fn turned(&mut self, _w: i32, _h: i32) {}
    /// What the memory is made of, as far as this side can tell: some words for the log
    fn parts(&self) -> String { String::new() }
    /// How many pages somebody had to come back for so far, and how long that took altogether (ns); it takes no time to ask
    fn opened(&self) -> (u64, u64) { (0, 0) }
    /// A game runs: it is smooth that counts now, and no longer how much memory it takes. Or no longer.
    fn game(&mut self, _on: bool) {}
    /// Threads of an app are about to run at the same time (hands.rs): somebody has to be able to wake the first one, and a page that comes back has to be whole
    /// before anybody sees it.
    fn crowd(&mut self, _on: bool) {}
    /// Can a picture be taken now? Until it can, what changes gathers.
    fn ready(&mut self) -> bool { true }
    /// New pixels for `part` of the screen, `stride` bytes a line. The parts of one rectangle come from top to bottom and together make
    /// `all`. `more`: there are other rectangles in the same picture. Nobody should see it without them.
    fn show(&mut self, _all: &crate::gfx::geom::IRect, _part: &crate::gfx::geom::IRect, _px: &[u8], _stride: usize, _more: bool) {}
    /// Memory for a whole picture, where a host has that: all that has not changed or has only gone somewhere else is copied from the last picture and not
    /// painted. `moving`: get some if there is none. None: the picture comes through `show`, in parts. Whoever has asked has to make a picture there
    /// and say so with `there`.
    fn kept(&mut self, _w: i32, _h: i32, _moving: bool) -> Option<Sheets> { None }
    /// The picture is whole, and these parts of it are not as they were.
    fn there(&mut self, _changed: &[crate::gfx::geom::IRect]) {}
    /// A font of this computer for a script that the image has none for: its bytes, and which one in a collection
    fn font(&mut self, _script: &str) -> Option<(&'static [u8], usize)> { None }
    /// The driver of the graphics card, or why there is none
    fn gl(&mut self) -> Result<Box<dyn crate::gl::host::Driver>, String> { Err("no driver for it here".into()) }
    /// Does anybody want to hear the device?
    fn listening(&self) -> bool { false }
    /// 48 kHz stereo, just played.
    fn audio(&mut self, _pcm: &[i16]) {}
    /// The browser of this computer shows web pages (fw/web.rs, tinydroid.WebEngine): a line that says what is wanted. False: there is none.
    fn web(&mut self, _cmd: &str) -> bool { false }
    /// The next thing it has said: the number of a page, and a message of the DevTools protocol.
    fn web_said(&mut self) -> Option<(u32, String)> { None }
    /// Private memory of its processes in KiB
    fn web_kb(&self) -> u64 { 0 }
    /// A program that is not a part of this process (see `adb::exec`)
    fn launch(&mut self, _p: &Program) -> Result<Box<dyn Prog>, i32> { Err(13) }
    // network: no network unless the platform offers one
    /// Addresses of a name; EAGAIN while the answer is on its way.
    fn resolve(&mut self, _h: &str) -> Result<Vec<Vec<u8>>, i32> { Err(2) }
    /// The addresses of the servers that are asked for them, with commas between them
    fn servers(&mut self) -> String { String::new() }
    fn net_socket(&mut self, _family: i32, _ty: i32) -> Result<i32, i32> { Err(13) }
    fn net_connect(&mut self, _h: i32, _ip: &[u8], _port: u16) -> Result<(), i32> { Err(101) }
    /// `to` is for datagrams.
    fn net_send(&mut self, _h: i32, _b: &[u8], _to: Option<(&[u8], u16)>) -> Result<usize, i32> { Err(32) }
    /// Bytes read, and for datagrams where they came from.
    fn net_recv(&mut self, _h: i32, _b: &mut [u8], _peek: bool) -> Result<(usize, Option<(Vec<u8>, u16)>), i32> { Err(107) }
    /// How much is there to read right now?
    fn net_avail(&mut self, _h: i32) -> usize { 0 }
    /// Does it carry datagrams?
    fn net_udp(&mut self, _h: i32) -> bool { false }
    /// The address of a socket for datagrams, within the device: whoever sends something there from inside of the device is heard. `share`: not alone there
    fn net_bind(&mut self, _h: i32, _ip: &[u8], _port: u16) -> Result<(), i32> { Ok(()) }
    fn net_share(&mut self, _h: i32) {}
    fn net_name(&mut self, _h: i32, _peer: bool) -> Option<(Vec<u8>, u16)> { None }
    fn net_shut(&mut self, _h: i32, _how: i32) {}
    fn net_poll(&mut self, _h: i32) -> u16 { 0 }
    /// The error a connection ended with, 0 if there is none.
    fn net_error(&mut self, _h: i32) -> i32 { 111 }
    fn net_close(&mut self, _h: i32) {}
    /// For how long there has been no traffic, in ns
    fn net_quiet(&mut self) -> u64 { 1_000_000_000 }
    /// Bytes and packets that came, bytes and packets that went, since the start
    fn net_count(&mut self) -> [u64; 4] { [0; 4] }
    /// What is kept about accounts, where no app gets to: `put` is written, without it what is there comes back. None: nothing, or no place for it
    fn vault(&mut self, _name: &str, _put: Option<&[u8]>) -> Option<Vec<u8>> { None }
    /// Another number for each program: what one has translated is nothing for the other. None: nothing is kept
    fn build(&self) -> Option<u64> { None }
    /// Files with code in the same place. What comes back is how long the file is that was mapped; None: it did not work
    #[cfg(target_arch = "x86_64")]
    fn shelf(&mut self, _name: &str, _what: crate::dj::kept::Shelf) -> Option<usize> { None }
    /// Does the host tell when something has happened to a socket? Then nobody has to look again and again.
    fn net_belled(&mut self) -> bool { false }
    /// Has something happened to any of them since the last question?
    fn net_rang(&mut self) -> bool { false }
}

/// A program to start: its file, its folder, arguments, environment, places in the files that have another name (two each: name, place), and archives with the folders in
/// which their libraries are seen (two each)
pub struct Program { pub path: String, pub cwd: String, /* in whose name: nothing for the app itself, "shell", or an app (`run-as`) */ pub who: String, pub args: Vec<String>, pub env: Vec<String>, pub names: Vec<String>, pub libs: Vec<String> }
/// One that runs, until it is dropped
pub trait Prog {
    /// For its input: how much was taken, None if it reads no more
    fn put(&mut self, b: &[u8]) -> Option<usize>;
    fn shut(&mut self);
    /// What it has written, on output 0 or errors 1; None: nothing will come any more
    fn get(&mut self, k: usize) -> Option<Vec<u8>>;
    /// Nobody reads that any more: the program hears so when it writes there.
    fn leave(&mut self, k: usize);
    fn code(&mut self) -> Option<i32>;
}

pub struct Vm {
    pub heap: Heap,
    pub host: Box<dyn Host>,
    pub dexes: Vec<Box<Dex>>,
    pub boot_dexes: Vec<u32>,
    pub indexes: Vec<crate::dex::Index>, // 0 = boot class path
    pub facts: crate::facts::Later,
    pub classes: Arena<Class>,
    pub mirrors: Arena<Ref>, // their java.lang.Class objects
    pub class_map: ClassMap,
    pub no_file: Set<u32>, // hashes of the names of those classes of the platform that no file has: proxies and the like
    pub aliases: Map<u64, Vec<ClassId>>, // found through another loader than their own
    pub words: Words,
    pub slots: Slots,
    pub loading: Vec<(u32, u32)>,
    pub nloaded: u32,
    pub methods: Arena<Method>,
    pub sigs: Hashes,
    pub made: Arena<u32>, // for all methods of all classes, see `Method`
    pub listed: Vec<(u32, u32)>, // for `define`: the methods of a class
    /// where `make` was last: whose methods, which of the two lists, behind which one, and its number in the file
    pub walk: std::cell::Cell<(u32, u32, usize, u32)>,
    pub lays: std::cell::UnsafeCell<[Laid; LAYS]>,
    pub arrays: Map<ClassId, ClassId>, // the class of arrays of a class
    pub loaders: Vec<Loader>,
    pub nats: Nats,
    pub k: Known,
    pub array_ifs: [ClassId; 2],
    /// Classes whose initialisers run, and the threads that run them
    pub initing: Vec<(ClassId, u32)>,
    pub finalize_sig: u32,
    pub isa_cache: Box<[(ClassId, ClassId, bool)]>,
    pub imt: Box<[(ClassId, MethodId, MethodId)]>,
    pub answers: crate::answers::Answers,
    pub near: crate::near::Near,

    pub threads: Vec<Option<Slot>>,
    /// Places for threads that nobody has
    room: Vec<std::ptr::NonNull<Thread>>,
    pub cur: *mut Thread,
    pub next_seq: u64,
    /// The least used time (Thread::vrt) of late, and the same on the other hands (Thread::far)
    pub vnow: u64,
    pub hnow: u64,
    /// Who got the lock or the signal the running thread gave away: it goes next. Otherwise a
    /// thread that gives a lock back only to take it again at once would never let others in.
    pub next: u32,
    pub hints: u32,
    /// the main thread goes first (front.rs); the clock of this run does not go by itself, so nothing may depend on it
    pub fr: crate::front::Front, pub steady: bool,
    /// when this turn is over, as the processor counts, or in ns where it does not; u64::MAX: only what was done counts
    pub due: u64,
    /// who had the turn before the main thread
    pub last: u32,
    /// for tests: how much a thread may do at a time (0: as usual)
    pub slice: i32,
    /// how much native code has had of the only processor lately while others waited, and when that was (hands.rs)
    pub load: (u64, u64),
    /// the same for native threads that compute for a short while and then wait for each other; and what the main thread had had until then
    pub bursts: (u64, u64, u64),
    /// When the next thread wants to run that does not just look whether something has come in from the network
    pub calm: u64,
    pub main_tid: u32,
    pub monitors: Map<Ref, Mon>,

    pub strs: Vec<Ref>, /* intern table */ str_sums: Vec<u16>,
    pub nstrs: u32,
    /// `run` came back in the middle of the collector's work, though nobody else had anything to do
    pub more: bool,
    pub new_strs: Vec<(u32, u32)>, // (dex, idx) resolved since the last cycle
    pub new_interned: Vec<Ref>,
    pub new_mirrors: Vec<ClassId>, // since the last cycle
    pub globals: Vec<Ref>,
    pub free_globals: Vec<u32>,
    /// for each of them how many owners it has had: that is how a handle is known whose owner has given it back (a64/jni.rs)
    pub serials: Vec<u8>,
    /// loaders of apps that do not know a class whose name a thread is asking for: thread, hash of the name, loader, and the frame that wants the class (loader.rs)
    pub refused: Vec<(u32, u32, u32, u32)>,
    pub pending_refs: Ref,
    /// References to objects that wait for their finalizer, found dead since the last change and before; when the older ones go
    pub finals: [Ref; 2], pub finals_at: u64,
    pub exit_code: Option<i32>,
    pub trace: u32,
    pub missing: Map<String, u32>,
    pub regmaps: crate::regmap::Maps,
    pub props: Vec<(String, String)>,
    /// more memory of our own is in use than there should be
    pub tight: bool,
    /// or it is half of that, and what is new and large need not wait until it is cold
    pub full: bool,
    /// when the thread that runs now began to
    pub since: u64,
    pub insns: u64,
    pub soft_clear: bool,
    pub polls: u32,
    pub cm: MethodId, // native method being called
    #[cfg(target_arch = "x86_64")]
    pub dj: crate::dj::Dj,
    pub ext: crate::Ext,
}

impl Vm {
    pub fn new(host: Box<dyn Host>) -> Box<Vm> {
        let mut vm = Box::new(Vm {
            heap: Heap::new(), host, dexes: vec![], boot_dexes: vec![], indexes: vec![], facts: Default::default(), classes: Arena::new(), mirrors: Arena::steady(4096), class_map: ClassMap::new(), no_file: Set::default(),
            aliases: Map::default(), words: Words::new(), slots: Slots::new(), loading: vec![], nloaded: 0, methods: Arena::new(), sigs: Hashes::new(), made: Arena::new(), listed: vec![], walk: Default::default(), lays: Default::default(), arrays: Map::default(),
            loaders: vec![Loader { obj: 0 }], nats: Nats::default(), k: Known::default(), array_ifs: [NONE; 2], initing: vec![],
            finalize_sig: Vm::sig_of("finalize", "()V"),
            isa_cache: vec![(NONE, NONE, false); ISA].into(), imt: vec![(NONE, NONE, NONE); 8192].into(), answers: crate::answers::Answers::new(), near: crate::near::Near::new(),
            threads: vec![None], room: vec![], cur: std::ptr::null_mut(), next_seq: 1, vnow: 0, hnow: 0, next: 0, hints: 0, fr: Default::default(), steady: false, due: u64::MAX, last: 0, slice: 0, load: (0, 0), bursts: (0, 0, 0), calm: 0, main_tid: 1, monitors: Map::default(),
            strs: vec![0; 1024], str_sums: vec![0; 1024], nstrs: 0, more: false, new_strs: vec![], new_interned: vec![], new_mirrors: vec![], globals: vec![0], free_globals: vec![], serials: vec![0], refused: vec![],
            pending_refs: 0, finals: [0; 2], finals_at: u64::MAX, exit_code: None, trace: 0, missing: Map::default(), regmaps: Default::default(), props: vec![], tight: false, full: false, since: 0, insns: 0,
            soft_clear: false, polls: 0, cm: NONE, #[cfg(target_arch = "x86_64")] dj: Default::default(), ext: Default::default(),
        });
        crate::natives::register(&mut vm.nats);
        vm
    }
    #[inline(always)]
    pub fn t(&self) -> &'static mut Thread { let t = unsafe { &mut *self.cur }; t.fresh = true; t }
    pub fn log(&mut self, prio: i32, tag: &str, msg: &str) {
        if self.ext.adb.is_some() { let (ms, tid) = (self.host.wall_ms(), if self.cur.is_null() || self.t().id == self.main_tid { 4321 } else { self.t().id }); self.ext.adb.as_mut().unwrap().log.add(ms, tid, prio, tag, msg); }
        self.host.log(prio, tag, msg)
    }

    pub fn add_dex(&mut self, data: &'static [u8], name: &str, loader: u32) -> u32 {
        let id = self.dexes.len() as u32;
        let mut d = Box::new(Dex::open(data, name.to_string(), id, loader));
        d.first = self.answers.room([d.n_types, d.n_methods, d.n_fields, d.n_fields]);
        self.dexes.push(d);
        if loader == 0 { self.boot_dexes.push(id); }
        id
    }

    /// Create the primitive, array and core classes.
    pub fn bootstrap(&mut self) {
        crate::near::boot(self);
        // number 0 of these means that there is none, and place 0 that `make` was nowhere yet
        self.made.push(0, false);
        self.methods.push(Method { class: 0, code: 0, nat: 0, bits: 0, didx: 0, dex: 0, at: 0, flags: 0 }, false);
        // filler classes for holes in kept regions
        let f = self.new_class(b"<filler>", NONE, NONE, 0, false);
        self.heap.layouts.put(f as usize, Layout { kind: K_PRIM, shift: 0, nrefs: 0, size: 8, refs: std::ptr::null() });
        let f4 = self.new_class(b"<filler4>", NONE, NONE, 0, false);
        self.heap.filler = f;
        self.heap.filler4 = f4;
        for (i, t) in b"ZBCSIJFDV".iter().enumerate() {
            let c = self.new_class(Box::leak(Box::new([*t])), NONE, NONE, 0, false);
            let k = self.cls(c);
            k.prim = *t;
            k.set_access(ACC_PUBLIC | ACC_FINAL | ACC_ABSTRACT);
            k.status = Status::Initialized;
            self.k.prims[i] = c;
        }
        self.k.object = self.boot("Ljava/lang/Object;");
        let cl = self.boot("Ljava/lang/Cloneable;");
        let se = self.boot("Ljava/io/Serializable;");
        self.k.cloneable = cl;
        self.array_ifs = [cl, se];
        self.k.class = self.boot("Ljava/lang/Class;");
        self.k.string = self.boot("Ljava/lang/String;");
        let c = self.k.class;
        let o = |vm: &Vm, n: &str| vm.field_off(c, n);
        self.k.o_class = ClassOffs {
            id: o(self, "classSize"), access: o(self, "accessFlags"), super_class: o(self, "superClass"), component: o(self, "componentType"),
            def_idx: o(self, "dexClassDefIndex"), status: o(self, "status"), class_flags: o(self, "classFlags"), prim: o(self, "primitiveType"),
            loader: o(self, "classLoader"), iftable: o(self, "ifTable"), name: o(self, "name"),
        };
        let s = self.k.string;
        self.heap.str_count_off = self.field_off(s, "count");
        self.heap.str_data_off = self.end(s);
        self.k.throwable = self.boot("Ljava/lang/Throwable;");
        self.k.thread = self.boot("Ljava/lang/Thread;");
        let ob = self.k.object;
        self.k.object_arr = self.array_of(ob);
        self.k.string_arr = self.array_of(s);
        self.k.class_arr = self.array_of(c);
        let p = self.k.prims;
        let mut arrs = [0; 8];
        for i in 0..8 { arrs[i] = self.array_of(p[i]); }
        self.k.z_arr = arrs[0]; self.k.b_arr = arrs[1]; self.k.c_arr = arrs[2]; self.k.s_arr = arrs[3];
        self.k.i_arr = arrs[4]; self.k.j_arr = arrs[5]; self.k.f_arr = arrs[6]; self.k.d_arr = arrs[7];
        for (i, n) in ["Boolean", "Byte", "Character", "Short", "Integer", "Long", "Float", "Double"].iter().enumerate() {
            let b = self.boot(&format!("Ljava/lang/{n};"));
            self.k.boxes[i] = b;
            self.k.box_off[i] = self.field_off(b, "value");
        }
        let t = self.k.throwable;
        self.k.thr_msg = self.field_off(t, "detailMessage");
        self.k.thr_cause = self.field_off(t, "cause");
        self.k.thr_bt = self.field_off(t, "backtrace");
        self.k.thr_st = self.field_off(t, "stackTrace");
        self.k.thr_supp = self.field_off(t, "suppressedExceptions");
        let t = self.k.thread;
        self.k.th_peer = self.field_off(t, "nativePeer");
        self.k.th_block = self.field_off(t, "parkBlocker");
        self.k.th_name = self.field_off(t, "name");
        self.k.th_daemon = self.field_off(t, "daemon");
        self.k.th_lock = self.field_off(t, "lock");
        self.k.th_group = self.field_off(t, "group");
        self.k.th_prio = self.field_off(t, "priority");
        let r = self.boot("Ljava/lang/ref/Reference;");
        self.k.ref_queue = self.field_off(r, "queue");
        self.k.ref_next = self.field_off(r, "queueNext");
        self.k.ref_pending = self.field_off(r, "pendingNext");
        let r = self.boot("Ljava/lang/ref/FinalizerReference;");
        self.k.fin_zombie = self.field_off(r, "zombie");
        let r = self.boot("Ljava/lang/AbstractStringBuilder;");
        self.k.sb_value = self.field_off(r, "value");
        self.k.sb_count = self.field_off(r, "count");
    }

    // ---- strings ----
    #[inline(always)]
    pub fn str_len(&self, s: Ref) -> u32 { self.heap.r32(s, self.heap.str_count_off) >> 1 }
    #[inline(always)]
    pub fn str_wide(&self, s: Ref) -> bool { self.heap.r32(s, self.heap.str_count_off) & 1 != 0 }
    #[inline(always)]
    pub fn str_bytes(&self, s: Ref) -> &'static [u8] {
        unsafe { std::slice::from_raw_parts(self.heap.ptr(s).add(self.heap.str_data_off as usize), self.str_len(s) as usize) }
    }
    #[inline(always)]
    pub fn str_units(&self, s: Ref) -> &'static [u16] {
        unsafe { std::slice::from_raw_parts(self.heap.ptr(s).add(self.heap.str_data_off as usize) as *const u16, self.str_len(s) as usize) }
    }
    #[inline(always)]
    pub fn str_at(&self, s: Ref, i: u32) -> u16 {
        if self.str_wide(s) { self.heap.r16(s, self.heap.str_data_off + i * 2) } else { self.heap.r8(s, self.heap.str_data_off + i) as u16 }
    }
    fn str_alloc(&mut self, n: u32, wide: bool) -> Ref {
        let r = self.heap.alloc(self.heap.str_data_off + (n << wide as u32));
        self.heap.set_hdr(r, self.k.string << H_CLASS_SHIFT);
        self.heap.w32(r, self.heap.str_count_off, n << 1 | wide as u32);
        r
    }
    pub fn str_latin1(&mut self, b: &[u8]) -> Ref {
        let r = self.str_alloc(b.len() as u32, false);
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), self.heap.ptr(r).add(self.heap.str_data_off as usize), b.len()) }
        r
    }
    pub fn str_utf16(&mut self, u: &[u16]) -> Ref {
        if u.iter().all(|&c| c < 256) {
            let r = self.str_alloc(u.len() as u32, false);
            let p = unsafe { self.heap.ptr(r).add(self.heap.str_data_off as usize) };
            for (i, &c) in u.iter().enumerate() { unsafe { *p.add(i) = c as u8 } }
            return r;
        }
        let r = self.str_alloc(u.len() as u32, true);
        unsafe { std::ptr::copy_nonoverlapping(u.as_ptr() as *const u8, self.heap.ptr(r).add(self.heap.str_data_off as usize), u.len() * 2) }
        r
    }
    pub fn str_mutf8(&mut self, b: &[u8]) -> Ref {
        if b.iter().all(|&c| c < 0x80) { return self.str_latin1(b); }
        let mut v = Vec::with_capacity(b.len());
        mutf8_to_utf16(b, &mut v);
        self.str_utf16(&v)
    }
    pub fn str_new(&mut self, s: &str) -> Ref {
        if s.is_ascii() { return self.str_latin1(s.as_bytes()); }
        let v: Vec<u16> = s.encode_utf16().collect();
        self.str_utf16(&v)
    }
    pub fn str_get(&self, s: Ref) -> String {
        if s == 0 { return "null".into(); }
        if self.str_wide(s) { String::from_utf16_lossy(self.str_units(s)) } else { self.str_bytes(s).iter().map(|&c| c as char).collect() }
    }
    pub fn str_to16(&self, s: Ref) -> Vec<u16> {
        if self.str_wide(s) { self.str_units(s).to_vec() } else { self.str_bytes(s).iter().map(|&c| c as u16).collect() }
    }
    pub fn str_hash(&self, s: Ref) -> u32 {
        let mut h = 0u32;
        if self.str_wide(s) { for &c in self.str_units(s) { h = h.wrapping_mul(31).wrapping_add(c as u32) } }
        else { for &c in self.str_bytes(s) { h = h.wrapping_mul(31).wrapping_add(c as u32) } }
        h
    }
    pub fn str_eq(&self, a: Ref, b: Ref) -> bool {
        if a == b { return true; }
        // strings are always stored in the narrowest form
        let (x, y) = (self.heap.r32(a, self.heap.str_count_off), self.heap.r32(b, self.heap.str_count_off));
        if x != y { return false; }
        if x & 1 != 0 { self.str_units(a) == self.str_units(b) } else { self.str_bytes(a) == self.str_bytes(b) }
    }
    pub fn intern(&mut self, s: Ref) -> Ref {
        if (self.nstrs as usize + 1) * 4 > self.strs.len() * 3 {
            let (old, sums) = (std::mem::take(&mut self.strs), std::mem::take(&mut self.str_sums));
            let live = old.iter().filter(|&&r| r > 1).count();
            let n = ((live + 1) * 2).next_power_of_two().max(1024);
            (self.strs, self.str_sums) = (vec![0; n], vec![0; n]);
            self.nstrs = live as u32;
            // (nobody has to look at thousands of strings for that, which may be packed, unless there are so many that the sums do not say where they go)
            for (r, k) in old.into_iter().zip(sums) { if r > 1 { let k = if n <= 1 << 16 { k as u32 } else { self.str_sum(r) }; self.intern_put(r, k) } }
            // (steps.rs: all of them have another place now)
            if self.heap.steps.phase == crate::steps::Phase::Mark { (self.heap.steps.texts, self.heap.steps.mute) = (self.strs.len() as u32, vec![]); }
            if self.heap.moves.on { self.heap.moves.texts = self.strs.len() as u32; }
        }
        let m = self.strs.len() - 1;
        let h = self.str_sum(s);
        let mut i = h as usize & m;
        let mut hole = usize::MAX;
        while self.strs[i] != 0 {
            let r = self.strs[i];
            if r == 1 { if hole == usize::MAX { hole = i } } else if self.str_sums[i] == h as u16 && self.str_eq(r, s) { return r; }
            i = (i + 1) & m;
        }
        if hole != usize::MAX { i = hole } else { self.nstrs += 1 }
        (self.strs[i], self.str_sums[i]) = (s, h as u16);
        self.new_interned.push(s);
        if self.heap.steps.phase == crate::steps::Phase::Mark { self.heap.steps.mute.push((i as u32, s)); }
        s
    }
    /// Where a string belongs in the table; its lower half is kept there, so that others need not be read to see that they are something else
    fn str_sum(&self, s: Ref) -> u32 { self.str_hash(s).wrapping_mul(0x9e37_79b1) >> 7 }
    fn intern_put(&mut self, s: Ref, sum: u32) {
        let m = self.strs.len() - 1;
        let mut i = sum as usize & m;
        while self.strs[i] != 0 { i = (i + 1) & m; }
        (self.strs[i], self.str_sums[i]) = (s, sum as u16);
    }

    // ---- arrays ----
    pub fn arr_bytes(&mut self, b: &[u8]) -> Ref {
        let r = self.heap.new_arr(self.k.b_arr, b.len() as u32);
        self.heap.bytes(r).copy_from_slice(b);
        r
    }
    /// A part of a byte array that an app has named. Wrong numbers are its mistake, and it is told so.
    pub fn cut(&self, r: Ref, off: u32, len: u32) -> Result<&'static mut [u8], Trap> {
        if r == 0 { return Err(Trap::New("Ljava/lang/NullPointerException;", "array == null".into())); }
        let b = self.heap.bytes(r);
        let (n, o, e) = (b.len(), off as usize, off as usize + len as usize);
        if e > n { return Err(Trap::New("Ljava/lang/ArrayIndexOutOfBoundsException;", format!("length={n}; regionStart={}; regionLength={}", off as i32, len as i32))); }
        Ok(&mut b[o..e])
    }
    pub fn arr_ints(&mut self, b: &[i32]) -> Ref {
        let r = self.heap.new_arr(self.k.i_arr, b.len() as u32);
        for (i, v) in b.iter().enumerate() { self.heap.w32(r, 8 + i as u32 * 4, *v as u32); }
        r
    }
    pub fn arr_longs(&mut self, b: &[i64]) -> Ref {
        let r = self.heap.new_arr(self.k.j_arr, b.len() as u32);
        for (i, v) in b.iter().enumerate() { self.heap.w64(r, 8 + i as u32 * 8, *v as u64); }
        r
    }
    pub fn arr_refs(&mut self, c: ClassId, b: &[Ref]) -> Ref {
        let r = self.heap.new_arr(c, b.len() as u32);
        for (i, v) in b.iter().enumerate() { self.heap.aset(r, i as u32, *v); }
        r
    }
    pub fn arr_strs(&mut self, b: &[String]) -> Ref {
        let r = self.heap.new_arr(self.k.string_arr, b.len() as u32);
        for (i, v) in b.iter().enumerate() { let s = self.str_new(v); self.heap.aset(r, i as u32, s); }
        r
    }

    // ---- fields by name (slow paths only) ----
    /// A field that a class of this file or one above it in the same file has itself: numbers are compared, no names are read
    pub fn field_of(&self, d: &'static Dex, c: ClassId, i: u32) -> Option<Field> {
        let (of, ty, name) = d.field_id(i);
        let mut s = c;
        while s != NONE {
            let k = self.cls(s);
            if k.dex() != d.id { return None; }
            // the class that is named there has it under this very number, if it has it
            // (where they lie is asked next anyway; each of the two lists goes up)
            let f = if k.nf == 0 { None } else if d.class_def(k.def()).type_idx == of {
                self.laid(s, |l| { let (a, b) = l.f.split_at(l.sf as usize); a.binary_search_by_key(&i, |x| x.didx()).ok().or_else(|| b.binary_search_by_key(&i, |x| x.didx()).ok().map(|k| k + a.len())) }).map(|k| k as u32)
            } else { self.own_field(k, |x| { let (_, t, n) = d.field_id(x); n == name && t == ty }).map(|x| x.0) };
            if let Some(f) = f { return Some(self.field_at(s, f)); }
            // constants of interfaces come before what is above
            if !self.declared(s).is_empty() { return None; }
            s = k.sup;
        }
        None
    }
    /// A field by its name, for native code, which asks for the same ones all the time
    fn named(&self, c: ClassId, name: &str) -> Field {
        thread_local! { static LAST: std::cell::RefCell<[(ClassId, usize, Field); 256]> = const { std::cell::RefCell::new([(NONE, 0, Field::NONE); 256]) }; }
        let at = ((c as usize).wrapping_mul(0x9e37_79b1) ^ (name.as_ptr() as usize).wrapping_mul(0x85eb_ca6b)) >> 7 & 255;
        let was = LAST.with(|l| l.borrow()[at]);
        if was.0 == c && was.1 == name.as_ptr() as usize && was.2.class() < self.classes.len() && self.fname(was.2) == name.as_bytes() { return was.2; }
        let f = self.find_field(c, name.as_bytes(), None).unwrap_or_else(|| panic!("no field {} in {}", name, self.cls(c).name()));
        LAST.with(|l| l.borrow_mut()[at] = (c, name.as_ptr() as usize, f));
        f
    }
    pub fn get_field(&self, o: Ref, name: &str) -> u64 {
        let c = self.heap.class_of(o);
        let x = self.named(c, name);
        self.load(o, x.off(), x.ty())
    }
    pub fn set_field(&mut self, o: Ref, name: &str, v: u64) {
        let c = self.heap.class_of(o);
        let x = self.named(c, name);
        self.store(o, x.off(), x.ty(), v);
    }
    #[inline]
    pub fn load(&self, o: Ref, off: u32, ty: u8) -> u64 {
        match ty {
            b'Z' => self.heap.r8(o, off) as u64,
            b'B' => self.heap.r8(o, off) as i8 as i32 as u32 as u64,
            b'S' => self.heap.r16(o, off) as i16 as i32 as u32 as u64,
            b'C' => self.heap.r16(o, off) as u64,
            b'J' | b'D' => self.heap.r64(o, off),
            _ => self.heap.r32(o, off) as u64,
        }
    }
    #[inline]
    pub fn store(&self, o: Ref, off: u32, ty: u8, v: u64) {
        match ty {
            b'Z' | b'B' => self.heap.w8(o, off, v as u8),
            b'S' | b'C' => self.heap.w16(o, off, v as u16),
            b'J' | b'D' => self.heap.w64(o, off, v),
            b'L' | b'[' => self.heap.wref(o, off, v as u32),
            _ => self.heap.w32(o, off, v as u32),
        }
    }
    pub fn static_get(&self, x: Field) -> u64 {
        let k = self.cls(x.class());
        if !k.placed() { return 0; }
        let s = self.slots.at(k.statics() + x.off());
        unsafe { if matches!(x.ty(), b'J' | b'D') { (s as *const u64).read_unaligned() } else { *s as u64 } }
    }
    pub fn static_set(&mut self, x: Field, v: u64) {
        self.place_statics(x.class());
        let at = self.cls(x.class()).statics() + x.off();
        let s = self.slots.at(at);
        unsafe { if matches!(x.ty(), b'J' | b'D') { (s as *mut u64).write_unaligned(v) } else { *s = v as u32 } }
        if x.is_ref() { self.slots.wrote(at); }
    }
    pub fn static_by_name(&self, c: ClassId, n: &str) -> Field {
        self.find_field(c, n.as_bytes(), None).unwrap_or_else(|| panic!("no static {} in {}", n, self.cls(c).name()))
    }

    // ---- boxing ----
    pub fn prim_index(t: u8) -> usize { b"ZBCSIJFDV".iter().position(|&c| c == t).unwrap_or(8) }
    pub fn box_val(&mut self, t: u8, v: u64) -> Ref {
        if t == b'L' || t == b'[' { return v as Ref; }
        if t == b'V' { return 0; }
        let i = Self::prim_index(t);
        let r = self.heap.new_obj(self.k.boxes[i]);
        self.store(r, self.k.box_off[i], t, v);
        r
    }
    /// Unbox `o` for a target primitive type, applying widening. None if impossible.
    pub fn unbox_to(&self, o: Ref, t: u8) -> Option<u64> {
        if o == 0 { return None; }
        let c = self.heap.class_of(o);
        let i = self.k.boxes[..8].iter().position(|&b| b == c)?;
        let from = b"ZBCSIJFD"[i];
        let v = self.load(o, self.k.box_off[i], from);
        Self::widen(from, t, v)
    }
    pub fn widen(from: u8, to: u8, v: u64) -> Option<u64> {
        if from == to { return Some(v); }
        let i = v as u32 as i32;
        Some(match (from, to) {
            (b'B', b'S' | b'I') | (b'S' | b'C', b'I') => v,
            (b'B' | b'S' | b'C' | b'I', b'J') => i as i64 as u64,
            (b'B' | b'S' | b'C' | b'I', b'F') => (i as f32).to_bits() as u64,
            (b'B' | b'S' | b'C' | b'I', b'D') => (i as f64).to_bits(),
            (b'J', b'F') => (v as i64 as f32).to_bits() as u64,
            (b'J', b'D') => (v as i64 as f64).to_bits(),
            (b'F', b'D') => (f32::from_bits(v as u32) as f64).to_bits(),
            _ => return None,
        })
    }

    // ---- handles held by native code ----
    /// 0 stands for null; every other slot that holds nothing is free.
    pub fn global(&mut self, r: Ref) -> u32 {
        if r == 0 { return 0; }
        if let Some(i) = self.free_globals.pop() { self.globals[i as usize] = r; return i; }
        self.globals.push(r);
        self.serials.push(0);
        self.globals.len() as u32 - 1
    }
    pub fn drop_global(&mut self, i: u32) {
        let Some(r) = self.globals.get_mut(i as usize) else { return };
        if std::mem::take(r) != 0 { self.serials[i as usize] = self.serials[i as usize].wrapping_add(1); self.free_globals.push(i); }
    }

    // ---- monitors ----
    /// Does any thread have it?
    pub fn locked(&self, r: Ref) -> bool { let h = self.heap.hdr(r); if h & H_FAT == 0 { h & H_OWNER_MASK != 0 } else { self.monitors.get(&r).is_some_and(|m| m.count > 0) } }
    #[inline]
    pub fn lock(&mut self, tid: u32, r: Ref) -> bool {
        let h = self.heap.hdr(r);
        if h & (H_OWNER_MASK | H_FAT) == 0 && tid < 128 {
            self.heap.set_hdr(r, h | tid << H_OWNER_SHIFT);
            return true;
        }
        self.lock_slow(tid, r, h)
    }
    #[inline(never)]
    fn lock_slow(&mut self, tid: u32, r: Ref, h: u32) -> bool {
        if h & H_FAT == 0 {
            let o = (h & H_OWNER_MASK) >> H_OWNER_SHIFT;
            self.monitors.insert(r, Mon { owner: o, count: (o != 0) as u32 });
            self.heap.set_hdr(r, h & !H_OWNER_MASK | H_FAT);
        }
        let m = self.monitors.get_mut(&r).unwrap();
        if m.count == 0 { m.owner = tid; m.count = 1; return true; }
        if m.owner == tid { m.count += 1; return true; }
        false
    }
    #[inline]
    pub fn unlock(&mut self, tid: u32, r: Ref) -> bool {
        let h = self.heap.hdr(r);
        if h & H_FAT == 0 {
            if (h & H_OWNER_MASK) >> H_OWNER_SHIFT != tid { return false; }
            self.heap.set_hdr(r, h & !H_OWNER_MASK);
            return true;
        }
        self.unlock_slow(tid, r)
    }
    #[inline(never)]
    fn unlock_slow(&mut self, tid: u32, r: Ref) -> bool {
        let m = match self.monitors.get_mut(&r) { Some(m) => m, None => return false };
        if m.owner != tid || m.count == 0 { return false; }
        m.count -= 1;
        if m.count == 0 { self.released(r); }
        true
    }
    /// Wake contenders, and drop the side table entry when nobody needs it.
    fn released(&mut self, r: Ref) {
        let (mut waiters, mut main, strict, mut best, mut least) = (false, false, self.strict(), 0, u64::MAX);
        for t in self.threads.iter_mut().flatten() {
            if t.wait == Wait::Monitor(r) { t.wait = Wait::None; if best == 0 || strict && t.vrt < least { (best, least) = (t.id, t.vrt); } if t.id == self.main_tid { main = true; } }
            if t.wait == Wait::Cond(r) { waiters = true; }
        }
        if self.next == 0 { self.next = best; }
        if main { self.woke(self.main_tid); }
        if !waiters {
            self.monitors.remove(&r);
            self.heap.set_hdr(r, self.heap.hdr(r) & !H_FAT);
        }
    }
    /// Who has this lock? 0: nobody
    pub fn owner(&self, r: Ref) -> u32 { let h = self.heap.hdr(r); if h & H_FAT == 0 { (h & H_OWNER_MASK) >> H_OWNER_SHIFT } else { self.monitors.get(&r).map_or(0, |m| if m.count > 0 { m.owner } else { 0 }) } }
    pub fn holds(&self, tid: u32, r: Ref) -> bool {
        let h = self.heap.hdr(r);
        if h & H_FAT == 0 { (h & H_OWNER_MASK) >> H_OWNER_SHIFT == tid }
        else { self.monitors.get(&r).map_or(false, |m| m.count > 0 && m.owner == tid) }
    }
    /// Release completely for Object.wait, returning the entry count.
    pub fn unlock_all(&mut self, r: Ref) -> u32 {
        let h = self.heap.hdr(r);
        if h & H_FAT == 0 { self.heap.set_hdr(r, h & !H_OWNER_MASK); return 1; }
        let m = self.monitors.get_mut(&r).unwrap();
        let n = m.count;
        m.count = 0;
        self.released(r);
        n
    }
    pub fn relock(&mut self, tid: u32, r: Ref, n: u32) -> bool {
        if !self.lock(tid, r) { return false; }
        for _ in 1..n { self.lock(tid, r); }
        true
    }
    pub fn notify(&mut self, r: Ref, all: bool) {
        loop {
            let mut best: Option<usize> = None;
            for (i, t) in self.threads.iter().enumerate() {
                if let Some(t) = t {
                    if t.wait == Wait::Cond(r) && best.map_or(true, |b| self.threads[b].as_ref().unwrap().wseq > t.wseq) { best = Some(i); }
                }
            }
            match best {
                Some(b) => { let t = self.threads[b].as_mut().unwrap(); t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = true; self.called(b as u32); }
                None => return,
            }
            if !all { return; }
        }
    }

    // ---- threads ----
    pub fn new_thread(&mut self, name: &str) -> u32 {
        let id = match (1..self.threads.len()).find(|&i| self.threads[i].is_none()) {
            Some(i) => i,
            None => { self.threads.push(None); self.threads.len() - 1 }
        } as u32;
        if self.room.is_empty() { self.room.extend(Box::leak(Box::<[std::mem::MaybeUninit<Thread>]>::new_uninit_slice(16)).iter_mut().rev().map(|x| std::ptr::NonNull::from(x).cast())); }
        let t = self.room.pop().unwrap();
        unsafe { t.write(Thread {
            dying: false, id, peer: 0, stack: alloc_words(STACK0), cap: STACK0, fp: 0, sp: HDR, ret: 0, ret_ref: false, exc: 0,
            held: false, wait: Wait::None, wake_at: u64::MAX, wseq: 0, signaled: false, nstate: 0, saved: 0, interrupted: false, permit: false,
            dead: false, nice: 0, vrt: 0, far: 0, slept: true, name: name.to_string(), insns: 0, ns: 0, result: None, host: false, fresh: true, out: false, on: 0,
        }) }
        let t = Slot(t);
        *t.w(F_FLAGS) = FK_BASE;
        *t.w(F_METHOD) = NONE;
        self.threads[id as usize] = Some(t);
        id
    }
    pub fn thread(&self, id: u32) -> &'static mut Thread {
        let t = unsafe { &mut *self.threads[id as usize].as_ref().unwrap().0.as_ptr() };
        t.fresh = true;
        t
    }
    pub fn free_thread(&mut self, id: u32) {
        self.ext.files.fs.gone(id);
        if let Some(t) = self.threads[id as usize].take() { unsafe { free_words(t.stack, t.cap); t.0.drop_in_place(); } self.room.push(t.0); }
        crate::fw::gl::thread_gone(self, id);
        // the next thread with this number starts without one
        for l in self.ext.fw.loopers.iter_mut() { if l.tid == id { l.tid = 0; l.fds = vec![]; l.heard = vec![]; } }
    }
    pub fn wake(&mut self, id: u32) {
        if let Some(Some(t)) = self.threads.get_mut(id as usize) { t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = true; let out = t.out; self.woke(id); crate::hands::woken(self, out as usize, !out); }
    }

    /// Run a method to completion, driving the scheduler. Uses the main thread
    /// when it is idle, else a temporary one that shares its identity.
    pub fn run_method(&mut self, m: MethodId, args: &[u32]) -> Result<u64, String> {
        let mt = self.main_tid;
        let idle = self.threads.get(mt as usize).map_or(false, |t| t.as_ref().map_or(false, |t| t.wait == Wait::Never && t.fp == 0));
        let id = if idle { mt } else { self.new_thread("host-call") };
        let t = self.thread(id);
        t.host = true;
        t.dead = false;
        t.result = None;
        t.wait = Wait::None;
        if !idle && self.threads[mt as usize].is_some() { t.peer = self.thread(mt).peer; }
        crate::interp::push_call(self, t, m, args, FK_BASE);
        loop {
            let nx = self.run(200_000_000);
            if let Some(c) = self.exit_code { return Err(format!("exit {c}")); }
            if self.thread(id).dead {
                let t = self.thread(id);
                let r = t.result.take();
                if idle { t.dead = false; t.wait = Wait::Never; } else { self.free_thread(id); }
                return match r { Some(Ok(v)) => Ok(v), Some(Err(e)) => Err(self.describe(e)), None => Err("no result".into()) };
            }
            if let Some(at) = nx {
                if at == u64::MAX { return Err(format!("deadlock\n{}", self.dump_threads())); }
                let now = self.host.now();
                #[cfg(not(target_arch = "wasm32"))]
                if at > now { std::thread::sleep(std::time::Duration::from_nanos(at - now)); }
                let _ = now;
            }
        }
    }

    /// For how long does the main thread want nothing? 0: it works, or it waits for others who do something for it.
    pub fn pause(&self, now: u64) -> u64 { match self.threads.get(self.main_tid as usize) { Some(Some(t)) if matches!(t.wait, Wait::Poll(_)) => t.wake_at.saturating_sub(now), _ => 0 } }
    /// Run threads until all are idle or `ns` has passed. Returns the time the
    /// next one wants to run (None: work left, u64::MAX: nothing scheduled).
    pub fn run(&mut self, ns: u64) -> Option<u64> {
        let start = self.host.now();
        let mut now = start;
        let (mut asked, mut enough) = (false, false);
        loop {
            if self.exit_code.is_some() { return Some(u64::MAX); }
            if self.ext.files.stirred || self.ext.files.watch.rang.get() || !std::mem::replace(&mut asked, true) && self.host.net_rang() { crate::natives::io::wake_io(self); }
            crate::hands::landed(self);
            if now >= self.finals_at { self.finalize(now); }
            // pick who had the least time for its weight, as Linux does
            let mut pick = 0;
            let (mut next, mut calm) = (u64::MAX, u64::MAX);
            let hint = std::mem::take(&mut self.next);
            // threads that are out are for the other hands; if all of those are busy and there is nothing else to do, one of them comes in
            let many = crate::hands::many() && !crate::hands::over(self, now);
            let (mut spare, mut low, mut late) = (0, u64::MAX, u64::MAX);
            let strict = self.strict();
            let front = if strict { self.front(now) } else { 0 };
            // (whoever was to have the next turn has it after that)
            if strict && front == 0 && self.tidy(now) { self.gc(false); if self.next == 0 { self.next = hint; } now = self.host.now(); continue; }
            let (mut loud, mut noisy, mut soon) = (0, u64::MAX, u64::MAX);
            // a few in a row at most: two threads that keep waking each other are not alone
            if hint != 0 && front == 0 && self.hints < 6 && self.threads.get(hint as usize).map_or(false, |t| t.as_ref().map_or(false, |t| !t.dead && !t.held && !t.out && t.on == 0 && t.wait == Wait::None)) { pick = hint; self.hints += 1; } else {
                self.hints = 0;
                let mut least = u64::MAX;
                for (i, t) in self.threads.iter_mut().enumerate() {
                    let t = match t { Some(t) if !t.dead && !t.held => t, _ => continue };
                    if many && t.out {
                        if t.on == 0 && (t.wait == Wait::None || t.wake_at <= now) && t.far < low { (spare, low) = (i as u32, t.far); }
                        if t.wait != Wait::None { late = late.min(t.wake_at); }
                        continue;
                    }
                    if t.wait != Wait::None {
                        if t.wake_at <= now { if t.id == self.main_tid && self.ext.fw.held.ready == 0 { self.ext.fw.held.ready = if t.wake_at == 0 { now } else { t.wake_at }; } t.wait = Wait::None; t.wake_at = u64::MAX; t.signaled = false; t.slept = true; }
                        else { t.slept = true; next = next.min(t.wake_at); if t.id == self.main_tid || t.nice <= crate::front::LOUD { soon = soon.min(t.wake_at); } if !matches!(t.wait, Wait::Io(-2, _)) { calm = calm.min(t.wake_at); } continue; }
                    }
                    // sleep saves up a little time, not all of it
                    if t.slept { t.slept = false; t.vrt = t.vrt.max(self.vnow.saturating_sub(3_000_000)); }
                    if strict && t.nice <= crate::front::LOUD && t.vrt < noisy { (loud, noisy) = (i as u32, t.vrt); }
                    if t.vrt < least && i as u32 != front { least = t.vrt; pick = i as u32; }
                }
                let other = pick;
                if strict { pick = self.first(loud, front, pick, now); }
                if pick != 0 && pick == other { self.vnow = self.vnow.max(least); }
            }
            if many && pick == 0 {
                if crate::hands::idle() { crate::hands::mind(late); } else { next = next.min(late); }
                if crate::hands::linger(self, next) { continue; }
                // others had the lock meanwhile: one of them may have taken it, or it is not there any more
                let left = self.threads.get(spare as usize).is_some_and(|t| t.as_ref().is_some_and(|t| t.out && t.on == 0 && !t.dead && !t.held && (t.wait == Wait::None || t.wake_at <= now)));
                // whoever has nothing to do may not know about it
                if spare != 0 && left && crate::hands::idle() { crate::hands::more(); } else if spare != 0 && left {
                    crate::hands::help(self, spare, next);
                    now = self.host.now();
                    crate::hands::breathe(self);
                    if now - start > ns { return None; }
                    continue;
                }
            }
            if pick == 0 {
                // an answer may have come in meanwhile
                if self.host.net_rang() { crate::natives::io::wake_io(self); continue; }
                if crate::hands::landed(self) { continue; }
                if self.heap.gc_request { self.gc(false); }
                // nobody waits: old objects are looked at
                if !enough && next > now + 200_000 {
                    let (did, prove) = (self.heap.gc_ns, self.heap.steps.prove != 0);
                    let left = self.gc_step(next);
                    if self.heap.gc_ns != did {
                        // Meanwhile somebody may have got something to do, from another processor: `next` is not true any more, so all of them are asked again. After some
                        // milliseconds that is the end of it, and the host looks whether somebody has touched the screen
                        (now, asked) = (self.host.now(), false);
                        if now - start >= if prove { ns } else { ns.min(3_000_000) } { (enough, self.more) = (true, left && !prove); }
                        continue;
                    }
                }
                self.calm = calm;
                self.all_rest();
                // the others have nothing to do for much longer than this: then they are to go
                if many { next = next.min(now + 50_000_000); }
                return Some(next.min(self.finals_at));
            }
            let t = self.thread(pick);
            self.cur = t;
            self.since = now;
            if pick == self.main_tid { let l = std::mem::take(&mut self.last); let n = &self.threads; self.ext.fw.held.went(now, || n.get(l as usize).and_then(|t| t.as_ref()).map_or(String::new(), |t| t.name.clone())); } else {
                self.last = pick;
                if self.ext.fw.held.ready == 0 && self.threads[self.main_tid as usize].as_ref().is_some_and(|t| t.wait == Wait::None && !t.dead) { self.ext.fw.held.ready = now; }
            }
            self.room(strict && pick == front, now);
            if strict { self.limit(pick, front, now, soon); } else { self.due = u64::MAX; }
            let gc = self.heap.gc_ns;
            crate::interp::run(self, t, if self.slice != 0 { self.slice } else if pick == self.main_tid || pick == front { 60_000 } else { 20_000 });
            self.serve(t);
            if t.dead && !t.host { self.free_thread(pick); }
            if self.heap.gc_request { self.collect(pick); }
            self.gc_between();
            let before = std::mem::replace(&mut now, self.host.now());
            crate::fw::ledger::turn(self, pick, now, now - before, self.heap.gc_ns - gc);
            if let Some(Some(t)) = self.threads.get_mut(pick as usize) {
                t.ns += now - before;
                // what somebody does for the main thread costs him as little as it. That one has turns without asking what it had: it does not run away from the others
                // Of the collector's work he pays a little in each turn, so that whoever makes much garbage does not get more than the others. A long step only happened to come in
                // his turn (on a phone it is another thread's): if he paid for it he would stand still for as long as it takes all others together to get as much
                let spent = now - before - (self.heap.gc_ns - gc).saturating_sub(1_000_000).min(now - before);
                t.vrt += spent * 1024 / WEIGHT[(if pick == front { t.nice.min(-10) } else { t.nice } + 20).clamp(0, 39) as usize];
                if pick == front && pick == self.main_tid { t.vrt = t.vrt.min(self.vnow + 3_000_000); }
            }
            if strict { self.took(pick, front, now - before, now); }
            if many { crate::hands::breathe(self); }
            if now - start > ns { return None; }
        }
    }

    pub fn describe(&mut self, e: Ref) -> String { self.describe_at(e, 0) }
    /// Two exceptions can be each other's cause.
    fn describe_at(&mut self, e: Ref, depth: u32) -> String {
        if e == 0 { return "null".into(); }
        if depth == 16 { return "...".into(); }
        let c = self.heap.class_of(e);
        let mut s = self.cls(c).name();
        let m = self.heap.r32(e, self.k.thr_msg);
        if m != 0 { s.push_str(": "); s.push_str(&self.str_get(m)); }
        // this one makes its message only when somebody asks for it
        if self.cls(c).desc() == b"Landroid/system/ErrnoException;" { let f = self.get_field(e, "functionName") as Ref; if f != 0 { s.push_str(&format!(": {} {}", self.str_get(f), self.get_field(e, "errno") as i32)); } }
        let bt = self.heap.r32(e, self.k.thr_bt);
        if bt != 0 { for l in self.backtrace_lines(bt).iter().take(24) { s.push_str("\n    at "); s.push_str(l); } }
        let ca = self.heap.r32(e, self.k.thr_cause);
        let inner = match self.cls(c).desc() { b"Ljava/lang/ExceptionInInitializerError;" => "exception", b"Ljava/lang/reflect/InvocationTargetException;" => "target", b"Ljava/lang/ClassNotFoundException;" => "ex", _ => "" };
        if !inner.is_empty() {
            let x = self.get_field(e, inner) as Ref;
            if x != 0 && x != ca { s.push_str("\n  Caused by: "); let x = self.describe_at(x, depth + 1); s.push_str(&x); }
        }
        if ca != 0 && ca != e { s.push_str("\n  Caused by: "); let x = self.describe_at(ca, depth + 1); s.push_str(&x); }
        s
    }
    pub fn frame_line(&self, m: MethodId, pc: u32) -> String {
        let x = self.mth(m);
        let k = self.cls(x.class);
        let mut s = format!("{}.{}", k.name(), String::from_utf8_lossy(self.mname(m)));
        if x.code != 0 { s.push_str(&format!(":{}", self.dex(k.dex()).line_for(x.code, pc))); } else { s.push_str(" (native)"); }
        s
    }
    pub fn backtrace_lines(&self, bt: Ref) -> Vec<String> {
        let n = self.heap.len(bt) / 2;
        (0..n).map(|i| self.frame_line(self.heap.r32(bt, 8 + i * 8), self.heap.r32(bt, 12 + i * 8))).collect()
    }
    /// Java stack of the current thread, for messages.
    pub fn stack(&mut self) -> String { let t = self.t(); self.frames(t).into_iter().take(24).map(|(m, p)| format!("\n    at {}", self.frame_line(m, p))).collect() }
    /// (method, pc) of every Java frame, innermost first.
    pub fn frames(&self, t: &Thread) -> Vec<(MethodId, u32)> {
        let mut v = Vec::new();
        let mut fp = t.fp;
        loop {
            let fl = *t.w(fp + F_FLAGS);
            match fl & FK_MASK {
                FK_BASE => break,
                FK_DEX | FK_NATIVE => v.push((*t.w(fp + F_METHOD), *t.w(fp + F_PC))),
                _ => if *t.w(fp + F_METHOD) != NONE { v.push((*t.w(fp + F_METHOD), 0)) }
            }
            fp -= *t.w(fp + F_PREV);
        }
        v
    }
    pub fn dump_threads(&self) -> String {
        let mut s = String::new();
        for t in self.threads.iter().flatten() {
            s.push_str(&format!("\"{}\" id={} {:?} insns={}", t.name, t.id, t.wait, t.insns));
            if crate::hands::many() { s.push_str(&format!(" out={} on={} held={} wake_at={:x} now={:x}", t.out, t.on, t.held, t.wake_at, self.host.now())); }
            s.push('\n');
            for (m, pc) in self.frames(t).iter().take(14) { s.push_str("    at "); s.push_str(&self.frame_line(*m, *pc)); s.push('\n'); }
        }
        s
    }

    // ---- garbage collection ----
    /// Thread `id` has asked for it. If that does not help, the heap is full: the thread hears of it where it makes something, or anywhere if it never comes
    /// by there.
    pub fn collect(&mut self, id: u32) {
        self.gc(false);
        if !self.heap.scarce(0) { return; }
        let t = match self.threads.get(id as usize) { Some(Some(t)) if !t.dead && t.wait == Wait::None => self.thread(id), _ => return };
        if crate::interp::makes(self, t).is_some_and(|m| m || self.heap.brim()) { crate::interp::on_trap(self, t, Trap::New(OOM, "the heap of the app is full".into())); }
    }
    /// An array for whoever may ask for any size. The caller has done nothing yet: he may be called again after a collection.
    pub fn new_array(&mut self, class: ClassId, n: u32) -> Result<Ref, Trap> { self.make_room(class, n)?; Ok(self.heap.new_arr(class, n)) }
    pub fn make_room(&mut self, class: ClassId, n: u32) -> Result<(), Trap> {
        if n as i32 > -1 { match self.heap.room(class, n) { Room::Yes => return Ok(()), Room::Later => return Err(Trap::Yield), Room::No => {} } } else { return Err(Trap::New("Ljava/lang/NegativeArraySizeException;", (n as i32).to_string())); }
        Err(Trap::New(OOM, format!("Failed to allocate a {} byte allocation", (n as u64) << self.heap.layouts[class as usize].shift)))
    }

    /// How much of the heap may be in use before all of it is looked at?
    pub fn full_at(&self, now: u64) -> usize {
        // garbage may grow to half of what lives; to a sixth when memory is short; to more than what lives while a game runs,
        // because everybody waits as long as it takes to find it
        let l = self.heap.live_after_full;
        // a full one takes many beats: not in the middle of a movement, if there is still some room. When memory is short that is when it hurts most
        let later = if self.ext.fw.pulse.busy(now) { l / 8 + (2 << 20) } else { 0 };
        self.heap.least() + if self.ext.fw.game { l + (24 << 20) } else if self.tight { l / 6 + (1 << 20) + later } else { l / 2 + (3 << 20) + later }
    }
    pub fn gc(&mut self, force_full: bool) {
        if !self.ext.unlisted.is_empty() { crate::natives::lang::list_late(self); }
        let (t0, new, moved, pages) = (self.host.now(), self.heap.young_bytes, self.heap.promoted, if self.trace & T_GC != 0 { self.host.opened().0 } else { 0 });
        let (old, l, game) = (self.heap.held(), self.heap.live_after_full, self.ext.fw.game);
        // in the middle of a picture and shortly before the next one there is some more room: a moment later the main thread rests, and that is a better time for it (Vm::tidy)
        let most = self.full_at(t0) + if self.strict() && self.ext.fw.pulse.busy(t0) && (self.fr.works || self.pause(t0) < self.fr.deep) { 2 << 20 } else { 0 };
        // nothing moves in steps: if much more is lost between old objects than there may be garbage, it is time for one that moves them
        let (least, want) = (self.heap.least(), self.heap.want);
        let mut waste = self.heap.steps.phase == crate::steps::Phase::Idle && self.heap.used_regions() * RSIZE as usize > most - (least - l) + l / 2 + (4 << 20) && !self.ext.fw.pulse.busy(t0);
        if waste && !force_full && self.gc_pack() { waste = false; }
        let full = force_full || waste || want > 2 || self.heap.scarce(0) || cfg!(target_arch = "wasm32") && (old > most || want != 0);
        // Above that old objects are looked at in steps that take half of the time, which nobody sees. If new ones come much quicker than that the steps take most of
        // it, and whoever makes them gets on slowly for a while. All of it at once, so that everybody has to wait, only if that does not help either
        let (room, flood) = (most.saturating_sub(least), std::mem::take(&mut self.heap.flood));
        let far = old > most + 2 * room + (16 << 20) || flood && self.heap.steps.press;
        if flood || old > most + room / 2 + (2 << 20) { self.heap.steps.press = true; }
        let last = !full && self.gc_last(far);
        let hp = &mut self.heap as *mut Heap;
        let h = unsafe { &mut *hp };
        if full { self.ext.files.fs.scan(true); }
        // Before somebody hears that the heap is full, whatever only soft references lead to goes: Java promises that, and caches of apps count on it. What waits for its
        // finalizer has not got as much time as usual either
        let short = full && !self.soft_clear && (h.asked.is_some() || h.scarce(0));
        if short { self.soft_clear = true; }
        h.tally.begin(full as usize, t0);
        h.begin(full);
        // strong roots
        self.each_root(full, &mut |r| unsafe { (*hp).mark(*r) });
        h.tally.lap(0, self.host.now());
        if !full { h.scan_cards(); }
        h.drain();
        h.tally.lap(1, self.host.now());
        self.process_refs();
        h.tally.lap(2, self.host.now());
        self.sweep_strings(full);
        h.tally.lap(3, self.host.now());
        // monitors of dead objects
        self.monitors.retain(|&r, _| h.is_live(r));
        h.tally.lap(4, self.host.now());
        // move and fix
        let me = self as *mut Vm;
        h.moving = true;
        h.evacuate(&mut |_h, f| unsafe {
            let hh = &*hp;
            (*hp).tally.lap(5, (*me).host.now());
            (*me).each_root(full, &mut |r| f(hh, r));
            (*me).fix_strings(full, hh);
            // (in a small cycle hardly any of them moves, and no object comes to where another one with a monitor was)
            let moved: Vec<Ref> = (*me).monitors.keys().copied().filter(|&r| hh.fwd(r) != r).collect();
            for r in moved { if let Some(m) = (*me).monitors.remove(&r) { (*me).monitors.insert(hh.fwd(r), m); } }
            (*hp).tally.lap(6, (*me).host.now());
        });
        h.moving = false;
        h.tally.lap(7, self.host.now());
        #[cfg(target_arch = "x86_64")]
        crate::dj::moved(self);
        if self.heap.moves.on { self.gc_wrote(); }
        self.new_strs.clear();
        self.new_interned.clear();
        self.new_mirrors.clear();
        self.slots.seen();
        for t in self.threads.iter_mut().flatten() { t.fresh = false; }
        h.gcs += 1;
        if full {
            h.full_gcs += 1;
            h.live_after_full = h.used_regions() * RSIZE as usize;
            (h.row, h.stuck) = (0, 0);
            let now = self.host.now();
            h.looked(now, now - t0);
            h.trim(if game { 128 } else { 4 });
            for t in self.threads.iter_mut().flatten() { if t.on == 0 { t.shrink(); } }
            (h.mark_stack, h.found_refs) = Default::default();
        } else { h.trim(if game { 128 } else if self.tight { 4 } else { 24 }); }
        if cfg!(feature = "trace") && self.heap.check { self.verify(); }
        // as long as nothing is young
        let ended = last && self.gc_end(far);
        let last = ended || !full && self.gc_steps(h.held(), most, least, far);
        if cfg!(feature = "trace") && self.heap.check && last { self.verify(); }
        if self.pending_refs != 0 { crate::natives::lang::enqueue_refs(self); }
        if short { self.soft_clear = false; for _ in 0..2 { self.finalize(t0); } }
        if full { self.ext.files.fs.scan(false); }
        let dt = self.host.now() - t0;
        self.gc_took(if last { LAST } else { full as usize }, dt);
        let old_ones = self.heap.promoted - moved;
        // (a game would rather wait longer and less often)
        if !full && !last && !game && !self.heap.check { self.heap.learn(dt, new, old_ones); }
        if full { (h.full_at, h.full_ns, h.want, h.steps.sum) = (t0 + dt, dt, 0, 0); }
        if full || last { self.fr.deep = dt; } else { self.fr.cost = dt.max(self.fr.cost - self.fr.cost / 4); }
        if self.trace & T_GC != 0 {
            let s = format!("{} gc #{} {:.2} ms, {} KiB -> {} KiB", if full { "full" } else if last { "last" } else { "minor" }, h.gcs, dt as f64 / 1e6, old >> 10, h.used_regions() * 64) + &format!(", {} KiB moved, {} pages opened", old_ones >> 10, self.host.opened().0 - pages);
            self.log(4, "gc", &s);
        }
    }

    /// The hands of the host go on (host/src/cold.rs). What they pack of the Java heap is noted.
    pub fn cool(&mut self, now: u64, round: u64, rest: bool, most: u64) {
        let h = &mut self.heap as *mut Heap;
        let n = self.heap.regions.len() << RSHIFT;
        crate::seeds::during(h, || self.ext.files.fs.cool(now, round, n, rest, most));
    }
    /// A part of the collector's work has stopped everything for so long.
    pub(crate) fn gc_took(&mut self, sort: usize, dt: u64) {
        self.heap.gc_ns += dt;
        let parts = self.heap.tally.end(sort, dt);
        // (whoever looks at the log wants to know what took so long)
        if self.trace & T_GC != 0 && dt > 2_000_000 {
            let s: Vec<String> = PARTS.iter().zip(parts).filter(|x| x.1 > 200_000).map(|(n, t)| format!("{n} {:.1}", t as f64 / 1e6)).collect();
            let s = format!("{} took {:.2} ms: {}", ["a small one", "a full one", "a step", "the last one"][sort], dt as f64 / 1e6, s.join(", "));
            self.log(4, "gc", &s);
        }
        self.heap.max_pause_ns = self.heap.max_pause_ns.max(dt);
        if self.ext.fw.ledger.on { let l = &mut self.ext.fw.ledger; l.t[crate::fw::ledger::GC] += dt; l.n[crate::fw::ledger::GC] += 1; }
        self.ext.fw.held.collected(sort, dt, parts);
    }
    /// What collections have cost so far, a line for each sort
    pub fn gc_report(&self) -> String {
        let (h, ms) = (&self.heap, |n: u64| n as f64 / 1e6);
        let mut s = format!("gc heap: {} KiB at most, {} KiB now, {} KiB allocated\n", h.peak_regions * 64, h.used_regions() * 64, h.total_alloc >> 10);
        for (i, n) in ["minor", "full", "step", "last"].iter().enumerate() {
            let [k, sum, max] = h.tally.sort[i];
            if k == 0 { continue; }
            s.push_str(&format!("gc {n}: {k}, {:.1} ms, longest {:.2} ms;", ms(sum), ms(max)));
            for (n, t) in PARTS.iter().zip(h.tally.part[i]) { if t != 0 { s.push_str(&format!(" {n} {:.1}", ms(t))); } }
            s.push('\n');
        }
        let m = self.regmaps.made;
        s.push_str(&format!("gc maps of registers: {} made in {:.1} ms, {} kept\n", m.0, ms(m.1), self.regmaps.len()));
        s
    }
    pub(crate) fn verify(&mut self) {
        let (ok, bad) = self.heap.verify();
        for (o, off, v) in bad.iter().take(10) { let s = format!("{} {o:#x} +{off}: dangling {v:#x}: {}", self.cls(self.heap.class_of(*o)).name(), self.heap.place(*o, *v)); self.log(6, "verify", &s); }
        let mut n = 0;
        let mut k = 0;
        self.each_root(true, &mut |r| { k += 1; if *r != 0 && !ok.has(*r) { n += 1; if n < 10 { eprintln!("verify: root number {k} dangles: {:#x}", *r); } } });
        self.heap.scanning = 0;
        if n > 0 { let s = self.owners(&|r| r != 0 && !ok.has(r)); eprint!("{s}"); }
        if n > 0 || !bad.is_empty() { panic!("heap is broken after gc {}: {n} roots, {} fields", self.heap.gcs, bad.len()); }
    }
    /// Which threads have such references, and where
    fn owners(&mut self, bad: &dyn Fn(Ref) -> bool) -> String {
        let mut s = String::new();
        for (i, r) in self.globals.iter().enumerate() { if bad(*r) { s.push_str(&format!("  global reference {i}: {r:#x}\n")); } }
        for (i, c) in self.proc().ctx.iter() { for r in c.locals.iter().filter(|r| bad(**r)) { s.push_str(&format!("  local reference of thread {i}: {r:#x}\n")); } }
        for i in 1..self.threads.len() {
            if self.threads[i].is_none() { continue; }
            let t = self.thread(i as u32);
            for (n, r) in [("peer", t.peer), ("exception", t.exc)] { if bad(r) { s.push_str(&format!("  {n} of thread {}: {r:#x}\n", t.name)); } }
            let (mut fp, mut waits) = (t.fp, false);
            loop {
                let fl = *t.w(fp + F_FLAGS);
                if fl & FK_MASK == FK_BASE { break; }
                if fl & FK_MASK == FK_DEX {
                    let (m, pc) = (*t.w(fp + F_METHOD), *t.w(fp + F_PC));
                    let map = if waits { crate::regmap::after(self, m, pc) } else { crate::regmap::get(self, m, pc) };
                    for v in 0..self.regs(m) { let r = *t.w(fp + HDR + v); if map[v as usize / 32] >> (v % 32) & 1 != 0 && bad(r) { s.push_str(&format!("  v{v} of {} at {pc:#x} ({}) in thread {}: {r:#x}\n", self.mpretty(m), if waits { "waits" } else { "on top" }, t.name)); } }
                }
                waits = fl & (FF_RETRY | crate::interp::FF_STRINIT) == 0;
                fp -= *t.w(fp + F_PREV);
            }
        }
        s
    }
    /// Visit every root slot. In a minor cycle only slots written since the
    /// last one can point to young objects.
    pub(crate) fn each_root(&mut self, full: bool, f: &mut dyn FnMut(&mut Ref)) {
        if full { let mut at = RootAt::default(); while self.some_roots(&mut at, f) {} return; }
        self.new_roots(f);
        for &(d, i) in &self.new_strs {
            let c = &self.dexes[d as usize].r_strings;
            let mut r = c.get(i);
            f(&mut r);
            c.set(i, r);
        }
        self.few_roots(f);
        for r in self.globals.iter_mut() { if *r != 0 { f(r) } }
        for i in 1..self.threads.len() { self.thread_roots(i, false, f); }
        crate::ext_roots(self, false, f);
    }
    /// The next ones of all roots, from `at` on: so few that whoever has little time can look at the clock behind them. False: those were the last.
    pub(crate) fn some_roots(&mut self, at: &mut RootAt, f: &mut dyn FnMut(&mut Ref)) -> bool {
        let i = at.i;
        let (next, end) = match at.table {
            0 => { let e = self.mirrors.len().min(i + 2048); for c in i..e { let r = self.mirrors.get(c); if *r != 0 { f(r); } } (e, self.mirrors.len()) }
            1 => { if i < self.slots.parts() { self.slots.part(i, f); } (i + 1, self.slots.parts()) }
            2 => { if let Some(d) = self.dexes.get(i as usize) { at.j = d.r_strings.part(at.j, 64, f); } (i + (at.j == 0) as u32, self.dexes.len() as u32) }
            3 => { self.few_roots(f); (1, 1) }
            4 => { let e = self.globals.len().min(i as usize + 4096); for r in &mut self.globals[i as usize..e] { if *r != 0 { f(r) } } (e as u32, self.globals.len() as u32) }
            5 => { if (i as usize) < self.threads.len() { self.thread_roots(i as usize, true, f); } (i + 1, self.threads.len() as u32) }
            6 => { crate::ext_roots(self, true, f); (1, 1) }
            _ => return false,
        };
        *at = if next < end { RootAt { i: next, ..*at } } else { RootAt { table: at.table + 1, i: 0, j: 0 } };
        *at != RootAt::END
    }
    pub(crate) fn few_roots(&mut self, f: &mut dyn FnMut(&mut Ref)) {
        for l in self.loaders.iter_mut() { if l.obj != 0 { f(&mut l.obj) } }
        f(&mut self.k.main_group);
        f(&mut self.k.sys_group);
        f(&mut self.pending_refs);
        for r in &mut self.finals { f(r); }
    }
    pub(crate) fn thread_roots(&mut self, i: usize, full: bool, f: &mut dyn FnMut(&mut Ref)) {
        if self.threads[i].is_none() { return; }
        // not by `thread`, which would call it fresh
        let t = unsafe { &mut *self.threads[i].as_ref().unwrap().0.as_ptr() };
        f(&mut t.peer);
        f(&mut t.exc);
        if t.ret_ref { let mut r = t.ret as u32; f(&mut r); t.ret = r as u64; }
        match &mut t.result { Some(Ok(_)) | None => {} Some(Err(e)) => f(e) }
        match &mut t.wait { Wait::Monitor(r) | Wait::Cond(r) => f(r), _ => {} }
        if full || t.fresh { self.frame_roots(t, f) }
    }
    /// The objects of new classes, and the static fields next to which something was written since the last cycle
    pub(crate) fn new_roots(&self, f: &mut dyn FnMut(&mut Ref)) {
        for c in &self.new_mirrors { f(self.mirrors.get(*c)); }
        self.slots.young(f);
    }
    fn frame_roots(&mut self, t: &mut Thread, f: &mut dyn FnMut(&mut Ref)) {
        let mut fp = t.fp;
        // (while things move, they lead to what was there)
        let check = cfg!(feature = "trace") && self.heap.check && !self.heap.moving;
        // the method on top does its instruction when it goes on; the others wait for what they called, unless they have to try again
        let mut waits = false;
        // a native without a frame of its own is above and has called somebody: it may have to begin again after that, so its arguments stay what they are
        let mut asks = false;
        loop {
            let fl = *t.w(fp + F_FLAGS);
            if fl & (FF_LOCKED | crate::interp::FF_NEEDLOCK) != 0 { f(t.w(fp + F_LOCK)); }
            let regs = fp + HDR;
            match fl & FK_MASK {
                FK_BASE => return,
                FK_DEX => {
                    let m = *t.w(fp + F_METHOD);
                    let pc = *t.w(fp + F_PC);
                    let map = if waits && !asks { crate::regmap::after(self, m, pc) } else { crate::regmap::get(self, m, pc) };
                    for (w, bits) in map.iter().enumerate() {
                        let mut b = *bits;
                        while b != 0 {
                            let i = b.trailing_zeros();
                            b &= b - 1;
                            let i = w as u32 * 32 + i;
                            if check { let v = *t.w(regs + i); if v != 0 && self.heap.odd(v) { let l = self.frame_line(m, pc); self.log(6, "verify", &format!("v{i} = {v:#x} in \"{}\" at {l}, instruction {pc:#x}, waits {waits}, flags {fl:#x}", t.name)); } }
                            f(t.w(regs + i));
                        }
                    }
                }
                FK_NATIVE => {
                    let m = *t.w(fp + F_METHOD);
                    let mut i = regs;
                    if self.mth(m).access() & ACC_STATIC == 0 { f(t.w(i)); i += 1; }
                    for &c in &self.mshorty(m)[1..] {
                        if c == b'L' { f(t.w(i)); }
                        i += if c == b'J' || c == b'D' { 2 } else { 1 };
                    }
                }
                _ => {
                    let mut b = *t.w(regs + 2);
                    while b != 0 {
                        let i = b.trailing_zeros();
                        b &= b - 1;
                        if check { let v = *t.w(regs + 4 + i); if v != 0 && self.heap.odd(v) { self.log(6, "verify", &format!("word {i} = {v:#x} that Rust keeps in \"{}\", flags {fl:#x}", t.name)); } }
                        f(t.w(regs + 4 + i));
                    }
                }
            }
            waits = fl & (FF_RETRY | crate::interp::FF_STRINIT) == 0;
            asks = fl & FK_MASK == FK_CONT && *t.w(fp + F_METHOD) != NONE;
            fp -= *t.w(fp + F_PREV);
        }
    }
    pub(crate) fn process_refs(&mut self) {
        let h = unsafe { &mut *(&mut self.heap as *mut Heap) };
        let ro = h.referent_off;
        let clear_soft = self.soft_clear;
        let mut enqueue = Vec::new();
        // soft references survive unless memory is short
        let found = std::mem::take(&mut h.found_refs);
        let mut rest = Vec::new();
        for r in found {
            let c = h.class_of(r);
            if self.cls(c).flags & CF_SOFT != 0 && !clear_soft { let v = h.r32(r, ro); h.mark(v); } else { rest.push(r); }
        }
        h.drain();
        rest.extend(std::mem::take(&mut h.found_refs));
        let mut fin = Vec::new();
        let mut late = Vec::new();
        let mut phantom = Vec::new();
        for r in rest {
            let v = h.r32(r, ro);
            if h.is_live(v) { continue; }
            let fl = self.cls(h.class_of(r)).flags;
            if fl & CF_FINREF != 0 { fin.push(r) }
            else if fl & CF_PHANTOM != 0 { phantom.push(r) }
            else { h.w32(r, ro, 0); enqueue.push(r) }
        }
        for r in fin {
            let v = h.r32(r, ro);
            if v == 0 { continue; }
            // resurrect for finalize()
            h.w32(r, ro, 0);
            h.wlate(r, self.k.fin_zombie, v);
            h.mark(v);
            late.push(r);
        }
        h.drain();
        // referents only reachable from finalizable objects
        for r in std::mem::take(&mut h.found_refs) {
            let v = h.r32(r, ro);
            if h.is_live(v) { continue; }
            if self.cls(h.class_of(r)).flags & CF_PHANTOM != 0 { phantom.push(r) } else { h.w32(r, ro, 0); enqueue.push(r) }
        }
        for r in phantom { if !h.is_live(h.r32(r, ro)) { h.w32(r, ro, 0); enqueue.push(r); } }
        // a circular pendingNext list is what ReferenceQueue.add expects
        for (l, ring) in [(enqueue, &mut self.pending_refs), (late, &mut self.finals[0])] {
            for r in l {
                if h.r32(r, self.k.ref_queue) == 0 || h.r32(r, self.k.ref_pending) != 0 { continue; }
                let p = std::mem::replace(ring, r);
                if p == 0 { h.wlate(r, self.k.ref_pending, r); } else {
                    h.wlate(r, self.k.ref_pending, h.r32(p, self.k.ref_pending));
                    h.wlate(p, self.k.ref_pending, r);
                }
                h.mark(r);
            }
        }
        if self.finals[0] != 0 && self.finals_at == u64::MAX { self.finals_at = self.host.now() + self.grace(); }
        h.drain();
    }
    /// Many apps keep only the FileDescriptor of a ParcelFileDescriptor or a stream, whose finalizer closes it. The collector here comes more often than the one of a phone, which
    /// may take seconds to find out: so finalizers wait for one or two times this long.
    fn grace(&self) -> u64 { if self.tight { 300_000_000 } else { 1_000_000_000 } }
    /// What was dropped a while ago is finalized now.
    fn finalize(&mut self, now: u64) {
        let [young, old] = self.finals;
        self.finals = [0, young];
        self.finals_at = if young != 0 { now + self.grace() } else { u64::MAX };
        if old != 0 { self.pending_refs = old; crate::natives::lang::enqueue_refs(self); }
    }
    /// All of it, for somebody who asks for it: a ring of references, or 0
    pub fn finals_all(&mut self) -> Ref {
        self.finals_at = u64::MAX;
        let ([a, b], o) = (std::mem::take(&mut self.finals), self.k.ref_pending);
        if a == 0 || b == 0 { return a | b; }
        let (x, y) = (self.heap.r32(a, o), self.heap.r32(b, o));
        self.heap.wref(a, o, y); self.heap.wref(b, o, x);
        a
    }
    pub(crate) fn sweep_strings(&mut self, full: bool) {
        if full {
            for s in self.strs.iter_mut() { if *s > 1 && !self.heap.is_live(*s) { *s = 1; } }
        } else {
            let m = self.strs.len() - 1;
            for k in 0..self.new_interned.len() {
                let s = self.new_interned[k];
                if self.heap.is_live(s) { continue; }
                let mut i = (self.str_hash(s).wrapping_mul(0x9e37_79b1) >> 7) as usize & m;
                while self.strs[i] != 0 { if self.strs[i] == s { self.strs[i] = 1; break; } i = (i + 1) & m; }
                self.new_interned[k] = 0;
            }
        }
    }
    fn fix_strings(&mut self, full: bool, h: &Heap) {
        if full { for s in self.strs.iter_mut() { if *s > 1 { let n = h.fwd(*s); if n != *s { *s = n; } } } return; }
        let m = self.strs.len() - 1;
        for k in 0..self.new_interned.len() {
            let s = self.new_interned[k];
            if s == 0 { continue; }
            let n = h.fwd(s);
            if self.heap.moves.on { self.heap.point_text(n); }
            let mut i = (self.str_hash(n).wrapping_mul(0x9e37_79b1) >> 7) as usize & m;
            while self.strs[i] != 0 { if self.strs[i] == s { self.strs[i] = n; break; } i = (i + 1) & m; }
        }
    }
    /// Collect everything, drop caches, return memory: what an idle device wants.
    pub fn trim_memory(&mut self) {
        self.soft_clear = true;
        self.gc(true);
        self.soft_clear = false;
        self.gc(true);
        self.heap.trim(0);
        self.ext.files.fs.reclaim(true, u64::MAX);
    }
}
/// Shares of the processor for each niceness from -20 to 19: 1024 for 0, and with every step a quarter more or a fifth less.
const WEIGHT: [u64; 40] = {
    let mut t = [0; 40];
    let mut i = 0;
    while i < 40 {
        let (five, four) = (5u64.pow(20u32.abs_diff(i)), 4u64.pow(20u32.abs_diff(i)));
        let (a, b) = if i < 20 { (five, four) } else { (four, five) };
        t[i as usize] = (1024 * a + b / 2) / b;
        i += 1;
    }
    t
};
impl Vm {
    /// The running thread makes what people see or hear: on a phone it would have a core of its own.
    pub fn hurry(&mut self, nice: i32) { let t = self.t(); if t.nice > nice { t.nice = nice; } }
    /// Thread behind the number that apps see.
    /// The number of this thread, as Linux would say it, the same for Java and native code: that of the main thread is the number of the process
    pub fn tid(&self) -> u32 { let i = self.t().id; if i == self.main_tid { 4321 } else { i } }
    pub fn by_tid(&mut self, tid: i32) -> Option<&mut Thread> { let i = if tid == 0 { self.t().id } else if tid == 4321 { self.main_tid } else { tid as u32 }; self.threads.get_mut(i as usize).and_then(|t| t.as_deref_mut()) }
    /// Where the memory of the runtime itself goes.
    /// Live objects by class, biggest first.
    pub fn histogram(&mut self, n: usize) -> String {
        let (ok, _) = self.heap.verify();
        let mut m: std::collections::HashMap<u32, (u32, u64)> = Default::default();
        for o in ok.all() { let e = m.entry(self.heap.class_of(o)).or_default(); e.0 += 1; e.1 += self.heap.full_size(o) as u64; }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1 .1));
        let t: u64 = v.iter().map(|x| x.1 .1).sum();
        let mut s = format!("{} KiB in {} classes\n", t >> 10, v.len());
        for (c, (k, b)) in v.into_iter().take(n) { s.push_str(&format!("{:>8} KiB {k:>7} {}\n", b >> 10, self.cls(c).name())); }
        let mut u = (0u32, 0);
        for d in &self.dexes { u.1 += d.r_strings.bytes(); d.r_strings.for_each(|_| u.0 += 1); }
        s.push_str(&format!("{}; strings of the code {} in {} KiB\n", self.answers.report(), u.0, u.1 >> 10));
        let l = self.heap.layouts.sizes();
        s.push_str(&format!("hashes of methods {} KiB, interface lists {} KiB, statics {} KiB, class map {} KiB, other names {}, layouts {} in {} KiB and {} for the classes\n", self.sigs.bytes() >> 10, self.words.bytes() >> 10, self.slots.bytes() >> 10, self.class_map.bytes() >> 10, self.aliases.len(), l.0, l.2 >> 10, l.1 >> 10));
        let ini = (1..self.classes.len()).filter(|i| self.cls(*i).status == Status::Initialized).count();
        let run = (1..self.methods.len()).filter(|i| { let x = self.mth(*i); x.flags & MF_CHECKED != 0 && x.code != 0 }).count();
        s.push_str(&format!("classes {} (initialised {ini}), methods {} of {} (ran {run}), sizes {} {}", self.classes.len(), self.methods.len(), self.made.len(), std::mem::size_of::<Class>(), std::mem::size_of::<Method>()));
        s
    }
    /// Where the tables of the runtime lie, for the profiler of the host: what it is, address, bytes
    #[cfg(feature = "trace")]
    pub fn places(&self) -> Vec<(&'static str, usize, usize)> {
        let mut o = vec![];
        let mut add = |n: &'static str, l: Vec<(usize, usize)>| for (a, b) in l { if b != 0 { o.push((n, a, b)); } };
        add("classes", self.classes.places(false));
        add("near classes", self.classes.places(true));
        add("mirrors", self.mirrors.places(false));
        add("near mirrors", self.mirrors.places(true));
        add("methods", self.methods.places(false));
        add("near methods", self.methods.places(true));
        add("sigs", self.sigs.places.clone());
        add("made", self.made.places(false));
        add("near made", self.made.places(true));
        add("words", self.words.places());
        add("statics", self.slots.places());
        add("classmap", self.class_map.places());
        add("layouts", self.heap.layouts.places());
        add("isa", vec![(self.isa_cache.as_ptr() as usize, self.isa_cache.len() * 12)]);
        add("front", self.answers.front());
        add("answers", self.answers.places());
        add("imt", vec![(self.imt.as_ptr() as usize, self.imt.len() * 12)]);
        add("strs", vec![(self.strs.as_ptr() as usize, self.strs.capacity() * 4), (self.str_sums.as_ptr() as usize, self.str_sums.capacity() * 2)]);
        add("globals", vec![(self.globals.as_ptr() as usize, self.globals.capacity() * 4), (self.serials.as_ptr() as usize, self.serials.capacity())]);
        for d in &self.dexes { add("r_strings", d.r_strings.places()); }
        for t in self.threads.iter().flatten() { add("stacks", vec![(t.stack as usize, t.cap as usize * 4)]); add("threads", vec![(&**t as *const Thread as usize, std::mem::size_of::<Thread>())]); }
        #[cfg(target_arch = "x86_64")]
        self.dj.places(&mut |n, a, b| add(n, vec![(a, b)]));
        o
    }
    pub fn stats(&self) -> String { format!("classes {} (of {} known), methods {} of {}, regmaps {}, strings interned {}, threads {}", self.nloaded, self.classes.len(), self.methods.len(), self.made.len(), self.regmaps.len(), self.nstrs, self.threads.iter().flatten().count()) }
}
