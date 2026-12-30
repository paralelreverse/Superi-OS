// Parts follow Android (Apache-2.0), see NOTICE
//! android.database.sqlite on SQLite itself, plus cursor windows. The file
//! layer below SQLite is the guest's own, so databases live where apps expect
//! them. Everything runs on one operating system thread: a lock that is held
//! by another connection makes the green thread wait, not the process. What
//! the connections of a database with a write-ahead log share lives in plain
//! memory: they are all in here.
use super::lang::err;
use crate::fiber::{self, Fiber};
use crate::heap::*;
use crate::vfs::*;
use crate::vm::*;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::rc::Rc;

#[repr(C)]
struct Vfs { ver: c_int, os_file: c_int, max_path: c_int, next: *mut Vfs, name: *const c_char, data: *mut c_void,
    open: unsafe extern "C" fn(*mut Vfs, *const c_char, *mut File, c_int, *mut c_int) -> c_int, delete: unsafe extern "C" fn(*mut Vfs, *const c_char, c_int) -> c_int,
    access: unsafe extern "C" fn(*mut Vfs, *const c_char, c_int, *mut c_int) -> c_int, full: unsafe extern "C" fn(*mut Vfs, *const c_char, c_int, *mut c_char) -> c_int,
    dl: [usize; 4], random: unsafe extern "C" fn(*mut Vfs, c_int, *mut u8) -> c_int, sleep: unsafe extern "C" fn(*mut Vfs, c_int) -> c_int, time: unsafe extern "C" fn(*mut Vfs, *mut f64) -> c_int, last: usize }
#[repr(C)]
struct Io { ver: c_int, close: unsafe extern "C" fn(*mut File) -> c_int, read: unsafe extern "C" fn(*mut File, *mut u8, c_int, i64) -> c_int, write: unsafe extern "C" fn(*mut File, *const u8, c_int, i64) -> c_int,
    truncate: unsafe extern "C" fn(*mut File, i64) -> c_int, sync: unsafe extern "C" fn(*mut File, c_int) -> c_int, size: unsafe extern "C" fn(*mut File, *mut i64) -> c_int, lock: unsafe extern "C" fn(*mut File, c_int) -> c_int,
    unlock: unsafe extern "C" fn(*mut File, c_int) -> c_int, reserved: unsafe extern "C" fn(*mut File, *mut c_int) -> c_int, control: unsafe extern "C" fn(*mut File, c_int, *mut c_void) -> c_int, sector: unsafe extern "C" fn(*mut File) -> c_int, caps: unsafe extern "C" fn(*mut File) -> c_int,
    map: unsafe extern "C" fn(*mut File, c_int, c_int, c_int, *mut *mut u64) -> c_int, hold: unsafe extern "C" fn(*mut File, c_int, c_int, c_int) -> c_int, barrier: unsafe extern "C" fn(*mut File), unmap: unsafe extern "C" fn(*mut File, c_int) -> c_int }
#[repr(C)]
struct File { io: *const Io, h: u32, level: c_int, id: u64, name: *mut c_char, /* gone when it is closed */ temp: bool, /* a journal: counted in JOURNALS */ journal: bool, /* has the index of the log, and the locks of it that it holds */ shm: bool, reads: u8, writes: u8 }
#[allow(non_camel_case_types)] type sq = *mut c_void;
extern "C" {
    fn sqlite3_vfs_register(v: *mut Vfs, def: c_int) -> c_int;
    fn sqlite3_open_v2(f: *const c_char, db: *mut sq, fl: c_int, vfs: *const c_char) -> c_int;
    fn sqlite3_close_v2(db: sq) -> c_int;
    fn sqlite3_extended_errcode(db: sq) -> c_int;
    fn sqlite3_extended_result_codes(db: sq, on: c_int) -> c_int;
    fn sqlite3_errmsg(db: sq) -> *const c_char;
    fn sqlite3_prepare16_v2(db: sq, sql: *const u16, n: c_int, st: *mut sq, tail: *mut *const c_void) -> c_int;
    fn sqlite3_step(st: sq) -> c_int;
    fn sqlite3_reset(st: sq) -> c_int;
    fn sqlite3_stmt_busy(st: sq) -> c_int;
    fn sqlite3_clear_bindings(st: sq) -> c_int;
    fn sqlite3_finalize(st: sq) -> c_int;
    fn sqlite3_stmt_readonly(st: sq) -> c_int;
    fn sqlite3_bind_parameter_count(st: sq) -> c_int;
    fn sqlite3_bind_null(st: sq, i: c_int) -> c_int;
    fn sqlite3_bind_int64(st: sq, i: c_int, v: i64) -> c_int;
    fn sqlite3_bind_double(st: sq, i: c_int, v: f64) -> c_int;
    fn sqlite3_bind_text16(st: sq, i: c_int, p: *const u16, n: c_int, d: isize) -> c_int;
    fn sqlite3_bind_blob(st: sq, i: c_int, p: *const u8, n: c_int, d: isize) -> c_int;
    fn sqlite3_column_count(st: sq) -> c_int;
    fn sqlite3_column_name16(st: sq, i: c_int) -> *const u16;
    fn sqlite3_column_type(st: sq, i: c_int) -> c_int;
    fn sqlite3_column_int64(st: sq, i: c_int) -> i64;
    fn sqlite3_column_double(st: sq, i: c_int) -> f64;
    fn sqlite3_column_text(st: sq, i: c_int) -> *const u8;
    fn sqlite3_column_blob(st: sq, i: c_int) -> *const u8;
    fn sqlite3_column_bytes(st: sq, i: c_int) -> c_int;
    fn sqlite3_changes(db: sq) -> c_int;
    fn sqlite3_last_insert_rowid(db: sq) -> i64;
    fn sqlite3_create_collation(db: sq, n: *const c_char, enc: c_int, a: *mut c_void, f: Option<unsafe extern "C" fn(*mut c_void, c_int, *const u8, c_int, *const u8) -> c_int>) -> c_int;
    fn sqlite3_create_function_v2(db: sq, n: *const c_char, args: c_int, enc: c_int, a: *mut c_void, f: Option<unsafe extern "C" fn(sq, c_int, *mut sq)>, step: usize, last: usize, gone: usize) -> c_int;
    fn sqlite3_value_text16(v: sq) -> *const u16;
    fn sqlite3_value_bytes16(v: sq) -> c_int;
    fn sqlite3_get_auxdata(c: sq, n: c_int) -> *mut c_void;
    fn sqlite3_set_auxdata(c: sq, n: c_int, p: *mut c_void, gone: Option<unsafe extern "C" fn(*mut c_void)>);
    fn sqlite3_result_int(c: sq, v: c_int);
    fn sqlite3_result_error(c: sq, m: *const c_char, n: c_int);
    fn sqlite3_release_memory(n: c_int) -> c_int;
    fn sqlite3_file_control(db: sq, name: *const c_char, op: c_int, x: *mut c_void) -> c_int;
    fn sqlite3_progress_handler(db: sq, n: c_int, f: Option<unsafe extern "C" fn(*mut c_void) -> c_int>, a: *mut c_void);
    fn sqlite3_busy_handler(db: sq, f: Option<unsafe extern "C" fn(*mut c_void, c_int) -> c_int>, a: *mut c_void) -> c_int;
    fn sqlite3_db_readonly(db: sq, name: *const c_char) -> c_int;
    fn sqlite3_sql(st: sq) -> *const c_char;
    fn sqlite3_test_control(op: c_int, ...) -> c_int;
}
// ---- files ----
static mut FILES: *mut Files = std::ptr::null_mut();
static mut HOST: *mut Box<dyn Host> = std::ptr::null_mut();
static mut VM: *mut Vm = std::ptr::null_mut();
fn fs() -> &'static mut Box<dyn Fs> { unsafe { &mut (*FILES).fs } }
/// Lock state of a database: readers, and who holds the reserved, pending and exclusive locks.
#[derive(Default, Clone, Copy)]
struct Lk { shared: u32, reserved: usize, pending: usize, exclusive: usize }
static mut LOCKS: std::collections::BTreeMap<u64, Lk> = std::collections::BTreeMap::new();
#[allow(static_mut_refs)]
fn lk(id: u64) -> &'static mut Lk { unsafe { LOCKS.entry(id).or_default() } }
/// The index of a write-ahead log: who uses it, its pieces, and its eight locks (how many read, or -1 for one that writes).
#[derive(Default)]
struct Shm { users: u32, parts: Vec<Box<[u64]>>, held: [i32; 8] }
static mut SHMS: std::collections::BTreeMap<u64, Shm> = std::collections::BTreeMap::new();
#[allow(static_mut_refs)]
fn shm(id: u64) -> &'static mut Shm { unsafe { SHMS.entry(id).or_default() } }
/// Which file it is, whatever it is called: one that was deleted and made again is another one.
fn ident(s: Result<Stat, i32>, p: &str) -> u64 { match s { Ok(s) if s.ino != 0 => s.ino, _ => hash(p) } }
fn hash(p: &str) -> u64 { p.bytes().fold(0xcbf2_9ce4_8422_2325, |h, c| (h ^ c as u64).wrapping_mul(0x100_0000_01b3)) }
unsafe fn path(p: *const c_char) -> String { if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() } }
/// Journals that are open, and by how many connections. SQLite is told that nobody can delete those (`f_caps`), so it does not close them after each transaction:
/// opening one for the next is dear on Windows, where it is a changed file that a virus scanner wants to see again.
static mut JOURNALS: std::collections::BTreeMap<u64, u32> = std::collections::BTreeMap::new();
/// A file that was to be opened belongs to a virus scanner for a moment. Who opens a database can come back later, and so can a statement that makes the journal: that comes
/// before the first thing that it writes. For all other files the host waits.
static mut SOON: bool = false;
#[allow(static_mut_refs)]
unsafe extern "C" fn x_open(_v: *mut Vfs, n: *const c_char, f: *mut File, fl: c_int, out: *mut c_int) -> c_int {
    (*f).io = std::ptr::null();
    static mut K: u32 = 0;
    let p = if n.is_null() { K += 1; format!("/data/cache/sqlite-{K}.tmp") } else { path(n) };
    let o = if fl & 1 != 0 { 0 } else { 2 } | if fl & 4 != 0 { O_CREAT } else { 0 };
    let makes = fl & 0x804 == 0x804;
    if fl & 0x100 == 0 && !makes { fs().hasty(); }
    let (mut h, fl) = match fs().open(&p, o, 0o600) { Ok(h) => (h, fl), Err(crate::vfs::SOON) => { SOON = true; return 14; } /* a journal that can only be read would stay open like that */ Err(_) if fl & 2 != 0 && fl & 0x800 == 0 => match fs().open(&p, 0, 0) { Ok(h) => (h, fl & !6 | 1), Err(_) => return 14 }, Err(_) => return 14 };
    let mut id = ident(fs().fstat(h), &p);
    // the journal was opened on the side, and another connection has deleted it since
    if makes && ident(fs().stat(&p, true), &p) != id { fs().close(h); fs().hasty(); match fs().open(&p, o, 0o600) { Ok(k) => { h = k; id = ident(fs().fstat(h), &p); } Err(_) => return 14 } }
    *f = File { io: &IO, h, level: 0, id, name: CString::new(p).unwrap_or_default().into_raw(), temp: fl & 8 != 0, journal: fl & 0x800 != 0, shm: false, reads: 0, writes: 0 };
    if (*f).journal { *JOURNALS.entry(id).or_default() += 1; }
    if !out.is_null() { *out = fl; }
    0
}
#[allow(static_mut_refs)]
unsafe extern "C" fn x_delete(_: *mut Vfs, n: *const c_char, _s: c_int) -> c_int {
    let p = path(n);
    // (it cannot come back later for this: a transaction would fail because of a virus scanner that has the journal for a moment)
    fs().hasty();
    // Another connection has this journal open, and will write into it again: an empty one says the same as none.
    if !JOURNALS.is_empty() && p.ends_with("-journal") && fs().stat(&p, true).is_ok_and(|s| JOURNALS.contains_key(&ident(Ok(s), &p))) {
        if let Ok(h) = fs().open(&p, 2, 0) { let r = fs().truncate(h, 0); fs().close(h); if r.is_ok() { return 0; } }
    }
    match fs().remove(&p, Some(false)) { Ok(()) => 0, Err(ENOENT) => 10 | 23 << 8, Err(_) => 10 | 10 << 8 }
}
/// `k` 0: is it there? One without contents is not: otherwise everybody who reads opens the journal that is empty after each transaction, to look for its first byte.
unsafe extern "C" fn x_access(_: *mut Vfs, n: *const c_char, k: c_int, o: *mut c_int) -> c_int { *o = fs().stat(&path(n), true).is_ok_and(|s| k != 0 || s.size > 0) as c_int; 0 }
unsafe extern "C" fn x_full(_: *mut Vfs, n: *const c_char, l: c_int, o: *mut c_char) -> c_int { let p = norm(&path(n)); if p.len() + 1 > l as usize { return 14; } std::ptr::copy_nonoverlapping(p.as_ptr(), o as *mut u8, p.len()); *o.add(p.len()) = 0; 0 }
unsafe extern "C" fn x_random(_: *mut Vfs, n: c_int, o: *mut u8) -> c_int { (*HOST).random(std::slice::from_raw_parts_mut(o, n as usize)); n }
unsafe extern "C" fn x_sleep(_: *mut Vfs, us: c_int) -> c_int { us }
/// What `localtime` answers: the clock on the wall where the device is, which need not be where the computer is
unsafe extern "C" fn wall(t: *const i64, o: *mut c_int) -> c_int {
    let d = crate::zone::date(*t + crate::zone::offset(&mut *VM, *t));
    for (i, v) in [d[5], d[4], d[3], d[2], d[1] - 1, d[0] - 1900].into_iter().enumerate() { *o.add(i) = v as c_int; }
    0
}
unsafe extern "C" fn x_time(_: *mut Vfs, t: *mut f64) -> c_int { *t = (*HOST).wall_ms() as f64 / 86_400_000. + 2_440_587.5; 0 }
#[allow(static_mut_refs)]
unsafe extern "C" fn f_close(f: *mut File) -> c_int {
    f_unmap(f, 0);
    f_unlock(f, 0);
    let id = (*f).id;
    if LOCKS.get(&id).map_or(false, |l| l.shared == 0 && l.reserved == 0 && l.pending == 0 && l.exclusive == 0) { LOCKS.remove(&id); }
    fs().close((*f).h);
    if (*f).journal { if let Some(k) = JOURNALS.get_mut(&id) { *k -= 1; if *k == 0 { JOURNALS.remove(&id); } } }
    let p = CString::from_raw((*f).name);
    if (*f).temp { let _ = fs().remove(p.to_str().unwrap_or(""), Some(false)); }
    0
}
unsafe extern "C" fn f_read(f: *mut File, b: *mut u8, n: c_int, o: i64) -> c_int { let s = std::slice::from_raw_parts_mut(b, n as usize); match fs().read((*f).h, o as u64, s) { Ok(k) if k == n as usize => 0, Ok(k) => { s[k..].fill(0); 10 | 2 << 8 } Err(_) => 10 | 1 << 8 } }
unsafe extern "C" fn f_write(f: *mut File, b: *const u8, n: c_int, o: i64) -> c_int { match fs().write((*f).h, o as u64, std::slice::from_raw_parts(b, n as usize)) { Ok(k) if k == n as usize => 0, Ok(_) | Err(28) => 13, Err(_) => 10 | 3 << 8 } }
unsafe extern "C" fn f_truncate(f: *mut File, n: i64) -> c_int { match fs().truncate((*f).h, n as u64) { Ok(()) => 0, Err(_) => 10 | 6 << 8 } }
unsafe extern "C" fn f_sync(f: *mut File, _: c_int) -> c_int { fs().fsync((*f).h); 0 }
unsafe extern "C" fn f_size(f: *mut File, o: *mut i64) -> c_int { match fs().fstat((*f).h) { Ok(s) => { *o = s.size as i64; 0 } Err(_) => 10 | 7 << 8 } }
unsafe extern "C" fn f_lock(f: *mut File, want: c_int) -> c_int {
    let me = f as usize;
    let l = lk((*f).id);
    let free = |x: usize| x == 0 || x == me;
    while (*f).level < want {
        match (*f).level {
            0 => { if !free(l.pending) || !free(l.exclusive) { return 5; } l.shared += 1; (*f).level = 1; }
            1 => { if !free(l.reserved) { return 5; } l.reserved = me; (*f).level = 2; }
            _ => { l.pending = me; (*f).level = 3; if l.shared > 1 { return 5; } l.exclusive = me; (*f).level = 4; }
        }
    }
    0
}
unsafe extern "C" fn f_unlock(f: *mut File, want: c_int) -> c_int {
    let me = f as usize;
    let l = lk((*f).id);
    if (*f).level <= want { return 0; }
    if want <= 1 { for x in [&mut l.reserved, &mut l.pending, &mut l.exclusive] { if *x == me { *x = 0; } } }
    if want == 0 && (*f).level >= 1 { l.shared -= 1; }
    (*f).level = want;
    0
}
unsafe extern "C" fn f_reserved(f: *mut File, o: *mut c_int) -> c_int { *o = (lk((*f).id).reserved != 0) as c_int; 0 }
unsafe extern "C" fn f_control(_: *mut File, _: c_int, _: *mut c_void) -> c_int { 12 }
unsafe extern "C" fn f_sector(_: *mut File) -> c_int { 4096 }
unsafe extern "C" fn f_caps(_: *mut File) -> c_int { 0x200 | 0x800 | 0x1000 } // appends are safe, nobody deletes a file that is open, power never fails
/// A piece of the index. On a phone it is mapped from a file next to the database; here that file only has the right size.
unsafe extern "C" fn f_map(f: *mut File, n: c_int, size: c_int, make: c_int, out: *mut *mut u64) -> c_int {
    let x = shm((*f).id);
    if !(*f).shm { (*f).shm = true; x.users += 1; }
    if n as usize >= x.parts.len() {
        if make == 0 { *out = std::ptr::null_mut(); return 0; }
        while x.parts.len() <= n as usize { x.parts.push(vec![0; size as usize / 8].into_boxed_slice()); }
        // (most often it is there since the last time)
        let (p, all) = (path((*f).name) + "-shm", x.parts.len() as u64 * size as u64);
        if fs().stat(&p, true).map_or(true, |s| s.size < all) { fs().hasty(); if let Ok(h) = fs().open(&p, 2 | O_CREAT, 0o600) { let _ = fs().truncate(h, all); fs().close(h); } }
    }
    *out = x.parts[n as usize].as_mut_ptr();
    0
}
/// `how`: 1 let go or 2 take, 4 for reading or 8 for writing
unsafe extern "C" fn f_hold(f: *mut File, at: c_int, n: c_int, how: c_int) -> c_int {
    let x = shm((*f).id);
    let all = at as usize..(at + n) as usize;
    if how & 1 != 0 {
        for i in all { let b = 1 << i; if (*f).reads & b != 0 && how & 4 != 0 { x.held[i] -= 1; (*f).reads &= !b; } if (*f).writes & b != 0 && how & 8 != 0 { x.held[i] = 0; (*f).writes &= !b; } }
    } else if how & 4 != 0 {
        if all.clone().any(|i| (*f).reads & 1 << i == 0 && x.held[i] < 0) { return 5; }
        for i in all { let b = 1 << i; if (*f).reads & b == 0 { x.held[i] += 1; (*f).reads |= b; } }
    } else {
        if all.clone().any(|i| (*f).writes & 1 << i == 0 && x.held[i] != 0) { return 5; }
        for i in all { x.held[i] = -1; (*f).writes |= 1 << i; }
    }
    0
}
unsafe extern "C" fn f_barrier(_: *mut File) { std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst); }
#[allow(static_mut_refs)]
unsafe extern "C" fn f_unmap(f: *mut File, delete: c_int) -> c_int {
    if !(*f).shm { return 0; }
    f_hold(f, 0, 8, 1 | 4);
    f_hold(f, 0, 8, 1 | 8);
    (*f).shm = false;
    let x = shm((*f).id);
    x.users -= 1;
    if x.users == 0 { SHMS.remove(&(*f).id); }
    if delete != 0 { let _ = fs().remove(&(path((*f).name) + "-shm"), Some(false)); }
    0
}
static IO: Io = Io { ver: 2, map: f_map, hold: f_hold, barrier: f_barrier, unmap: f_unmap, close: f_close, read: f_read, write: f_write, truncate: f_truncate, sync: f_sync, size: f_size, lock: f_lock, unlock: f_unlock, reserved: f_reserved, control: f_control, sector: f_sector, caps: f_caps };
#[no_mangle]
pub extern "C" fn sqlite3_os_init() -> c_int {
    let v = Box::leak(Box::new(Vfs { ver: 1, os_file: std::mem::size_of::<File>() as c_int, max_path: 1024, next: std::ptr::null_mut(), name: c"guest".as_ptr(), data: std::ptr::null_mut(), open: x_open, delete: x_delete, access: x_access, full: x_full, dl: [0; 4], random: x_random, sleep: x_sleep, time: x_time, last: 0 }));
    unsafe { sqlite3_vfs_register(v, 1) }
}
#[no_mangle]
pub extern "C" fn sqlite3_os_end() -> c_int { 0 }
/// The slice of a C library that SQLite needs when there is none.
#[cfg(target_arch = "wasm32")]
mod c {
    use super::*;
    use std::alloc::{alloc, dealloc, Layout};
    // the size is kept in front of the block
    #[no_mangle] unsafe extern "C" fn malloc(n: usize) -> *mut u8 { let p = alloc(Layout::from_size_align_unchecked(n + 8, 8)); if p.is_null() { return p; } *(p as *mut usize) = n; p.add(8) }
    #[no_mangle] unsafe extern "C" fn free(p: *mut u8) { if !p.is_null() { let q = p.sub(8); dealloc(q, Layout::from_size_align_unchecked(*(q as *mut usize) + 8, 8)); } }
    #[no_mangle] unsafe extern "C" fn realloc(p: *mut u8, n: usize) -> *mut u8 { if p.is_null() { return malloc(n); } let q = p.sub(8); let r = std::alloc::realloc(q, Layout::from_size_align_unchecked(*(q as *mut usize) + 8, 8), n + 8); if r.is_null() { return r; } *(r as *mut usize) = n; r.add(8) }
    #[no_mangle] unsafe extern "C" fn strcmp(a: *const u8, b: *const u8) -> c_int { let mut i = 0; loop { let (x, y) = (*a.add(i), *b.add(i)); if x != y || x == 0 { return x as c_int - y as c_int; } i += 1; } }
    #[no_mangle] unsafe extern "C" fn strncmp(a: *const u8, b: *const u8, n: usize) -> c_int { for i in 0..n { let (x, y) = (*a.add(i), *b.add(i)); if x != y || x == 0 { return x as c_int - y as c_int; } } 0 }
    #[no_mangle] unsafe extern "C" fn strchr(a: *const u8, c: c_int) -> *const u8 { let mut a = a; loop { if *a == c as u8 { return a; } if *a == 0 { return std::ptr::null(); } a = a.add(1); } }
    #[no_mangle] unsafe extern "C" fn strrchr(a: *const u8, c: c_int) -> *const u8 { let mut a = a; let mut r = std::ptr::null(); loop { if *a == c as u8 { r = a; } if *a == 0 { return r; } a = a.add(1); } }
    #[no_mangle] unsafe extern "C" fn strcspn(a: *const u8, s: *const u8) -> usize { let mut i = 0; while *a.add(i) != 0 { let mut k = 0; while *s.add(k) != 0 { if *s.add(k) == *a.add(i) { return i; } k += 1; } i += 1; } i }
    #[no_mangle] unsafe extern "C" fn strspn(a: *const u8, s: *const u8) -> usize { let mut i = 0; 'o: while *a.add(i) != 0 { let mut k = 0; while *s.add(k) != 0 { if *s.add(k) == *a.add(i) { i += 1; continue 'o; } k += 1; } break; } i }
    #[no_mangle] unsafe extern "C" fn strstr(a: *const u8, s: *const u8) -> *const u8 { let n = CStr::from_ptr(s as _).to_bytes(); let h = CStr::from_ptr(a as _).to_bytes(); if n.is_empty() { return a; } h.windows(n.len()).position(|w| w == n).map_or(std::ptr::null(), |i| a.add(i)) }
    #[no_mangle] unsafe extern "C" fn memchr(a: *const u8, c: c_int, n: usize) -> *const u8 { for i in 0..n { if *a.add(i) == c as u8 { return a.add(i); } } std::ptr::null() }
    #[no_mangle] unsafe extern "C" fn atoi(a: *const u8) -> c_int { CStr::from_ptr(a as _).to_str().ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0) }
    #[no_mangle] extern "C" fn time(p: *mut i64) -> i64 { let t = unsafe { (*HOST).wall_ms() } / 1000; if !p.is_null() { unsafe { *p = t; } } t }
    // `wall` is there for this
    #[no_mangle] extern "C" fn localtime(_: *const i64) -> *mut c_int { std::ptr::null_mut() }
    #[no_mangle] extern "C" fn isdigit(c: c_int) -> c_int { (c as u8).is_ascii_digit() as c_int }
    #[no_mangle] extern "C" fn isalnum(c: c_int) -> c_int { (c as u8).is_ascii_alphanumeric() as c_int }
    #[no_mangle] extern "C" fn isalpha(c: c_int) -> c_int { (c as u8).is_ascii_alphabetic() as c_int }
    #[no_mangle] extern "C" fn isspace(c: c_int) -> c_int { matches!(c, 9..=13 | 32) as c_int }
    #[no_mangle] extern "C" fn tolower(c: c_int) -> c_int { (c as u8).to_ascii_lowercase() as c_int }
    #[no_mangle] extern "C" fn toupper(c: c_int) -> c_int { (c as u8).to_ascii_uppercase() as c_int }
    /// Heap sort: no memory, no recursion.
    #[no_mangle] unsafe extern "C" fn qsort(b: *mut u8, n: usize, z: usize, f: unsafe extern "C" fn(*const u8, *const u8) -> c_int) {
        let sift = |mut i: usize, n: usize| loop { let mut k = 2 * i + 1; if k >= n { return; } if k + 1 < n && f(b.add(k * z), b.add((k + 1) * z)) < 0 { k += 1; } if f(b.add(i * z), b.add(k * z)) >= 0 { return; } std::ptr::swap_nonoverlapping(b.add(i * z), b.add(k * z), z); i = k; };
        for i in (0..n / 2).rev() { sift(i, n); }
        for e in (1..n).rev() { std::ptr::swap_nonoverlapping(b, b.add(e * z), z); sift(0, e); }
    }
}

// ---- cursor windows ----
/// Rows of a query. Cells point into one buffer. `used` counts what the original would have used of its memory: how many rows fit is
/// something that apps notice.
struct Win { name: String, max: usize, used: usize, cols: u32, rows: u32, cells: Vec<(u8, u32, u32)>, data: Vec<u8> }
/// The head of such a window with the places of the first hundred rows, and the places of a hundred more.
const HEAD: usize = 16 + MORE;
const MORE: usize = 404;
const T_NULL: u8 = 0;
const T_INT: u8 = 1;
const T_FLOAT: u8 = 2;
const T_STR: u8 = 3;
const T_BLOB: u8 = 4;
impl Win {
    fn clear(&mut self) { self.rows = 0; self.cols = 0; self.used = HEAD; self.cells.clear(); self.data.clear(); if self.data.capacity() > 64 << 10 { self.data.shrink_to(64 << 10); } }
    fn take(&mut self, n: usize, whole: bool) -> bool { let at = if whole { (self.used + 3) & !3 } else { self.used } + n; if at > self.max { return false; } self.used = at; true }
    fn row(&mut self) -> bool {
        if self.rows > 0 && self.rows % 100 == 0 && !self.take(MORE, true) || !self.take(self.cols as usize * 12, true) { return false; }
        self.cells.resize(self.cells.len() + self.cols as usize, (T_NULL, 0, 0));
        self.rows += 1;
        true
    }
    fn drop_row(&mut self) { if self.rows > 0 { self.rows -= 1; self.cells.truncate((self.rows * self.cols) as usize); } }
    fn put(&mut self, r: u32, c: u32, t: u8, b: &[u8]) -> bool {
        if r >= self.rows || c >= self.cols || matches!(t, T_STR | T_BLOB) && !self.take(b.len() + (t == T_STR) as usize, false) { return false; }
        self.cells[(r * self.cols + c) as usize] = (t, self.data.len() as u32, b.len() as u32);
        self.data.extend_from_slice(b);
        true
    }
    fn at(&self, r: u32, c: u32) -> Option<(u8, &[u8])> { if r >= self.rows || c >= self.cols { return None; } let (t, o, n) = self.cells[(r * self.cols + c) as usize]; Some((t, &self.data[o as usize..(o + n) as usize])) }
}
fn w(p: i64) -> &'static mut Win { unsafe { &mut *(*(p as usize as *const Rc<std::cell::UnsafeCell<Win>>)).get() } }
fn cell(a: A) -> Result<(u8, &'static [u8]), Trap> { let x = w(a.j(0)); match x.at(a.u(2), a.u(3)) { Some(c) => Ok(c), None => Err(Trap::New("Ljava/lang/IllegalStateException;", format!("Couldn't read row {}, col {} from CursorWindow.  Make sure the Cursor is initialized correctly before accessing data from it.", a.i(2), a.i(3)))) } }
fn num(b: &[u8]) -> &str { std::str::from_utf8(b).unwrap_or("").trim() }
/// The number at the start of a text as C reads it: 0x is hexadecimal, 0 is octal.
fn strtoll(s: &str) -> i64 {
    let (neg, s) = match s.as_bytes().first() { Some(b'-') => (true, &s[1..]), Some(b'+') => (false, &s[1..]), _ => (false, s) };
    let (base, s) = if s.len() > 2 && (s.starts_with("0x") || s.starts_with("0X")) && s.as_bytes()[2].is_ascii_hexdigit() { (16, &s[2..]) } else if s.starts_with('0') { (8, s) } else { (10, s) };
    let mut v = 0i128;
    for c in s.chars() { let Some(d) = c.to_digit(base) else { break }; v = (v * base as i128 + d as i128).min(1 << 64); }
    (if neg { -v } else { v }).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}
fn as_long(c: (u8, &[u8])) -> i64 { match c.0 { T_INT => i64::from_le_bytes(c.1.try_into().unwrap()), T_FLOAT => f64::from_le_bytes(c.1.try_into().unwrap()) as i64, T_STR => strtoll(num(c.1)), _ => 0 } }
fn as_double(c: (u8, &[u8])) -> f64 { match c.0 { T_INT => i64::from_le_bytes(c.1.try_into().unwrap()) as f64, T_FLOAT => f64::from_le_bytes(c.1.try_into().unwrap()), T_STR => { let s = num(c.1); (0..=s.len()).rev().filter(|i| s.is_char_boundary(*i)).find_map(|i| s[..i].parse().ok()).unwrap_or(0.) } _ => 0. } }
/// Numbers print the way printf("%g") does: six digits.
fn fmt_g(v: f64) -> String {
    if !v.is_finite() { return if v.is_nan() { "nan" } else if v > 0. { "inf" } else { "-inf" }.into(); }
    let e = format!("{v:.5e}");
    let (m, x) = e.split_once('e').unwrap();
    let x: i32 = x.parse().unwrap();
    let cut = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if (-4..6).contains(&x) { cut(format!("{v:.*}", (5 - x) as usize)) } else { format!("{}e{}{:02}", cut(m.to_string()), if x < 0 { '-' } else { '+' }, x.abs()) }
}

// ---- connections ----
/// `left`: a step that stands aside in the middle, for others to go on; `rows`: how far a window has been filled (first row, all, in the window, is it full)
struct Conn { db: sq, path: String, open: u32, cancel: bool, left: Option<(Box<Step>, Fiber)>, rows: Option<(i32, i32, i32, bool)> }
struct Step { s: sq, r: c_int }
/// So long may a statement work before the others get their turn, in ns; and until when that is for the one that runs
const TURN: u64 = 3_000_000;
static mut END: u64 = 0;
unsafe extern "C" fn work(p: *mut c_void) { let x = p as *mut Step; (*x).r = sqlite3_step((*x).s); }
/// SQLite says every now and then that it is still there. Not 0: it is to stop, and says that it was interrupted.
unsafe extern "C" fn progress(c: *mut c_void) -> c_int {
    let c = c as *const Conn;
    if !std::ptr::read_volatile(&raw const (*c).cancel) && fiber::inside() && (*HOST).now() >= END { fs().hasty(); fiber::aside(); }
    std::ptr::read_volatile(&raw const (*c).cancel) as c_int
}
fn turn(vm: &mut Vm) { unsafe { END = vm.host.now() + TURN; } }
fn cn(p: i64) -> &'static mut Conn { unsafe { &mut *(p as usize as *mut Conn) } }
fn st(a: A) -> sq { a.j(2) as usize as sq }
/// What SQLite calls an error.
fn called(code: c_int) -> &'static str {
    match code {
        2 => " SQLITE_INTERNAL", 3 => " SQLITE_PERM", 4 => " SQLITE_ABORT", 516 => " SQLITE_ABORT_ROLLBACK", 5 => " SQLITE_BUSY", 261 => " SQLITE_BUSY_RECOVERY", 517 => " SQLITE_BUSY_SNAPSHOT", 6 => " SQLITE_LOCKED", 7 => " SQLITE_NOMEM", 9 => " SQLITE_INTERRUPT",
        275 => " SQLITE_CONSTRAINT_CHECK", 787 => " SQLITE_CONSTRAINT_FOREIGNKEY", 1299 => " SQLITE_CONSTRAINT_NOTNULL", 1555 => " SQLITE_CONSTRAINT_PRIMARYKEY", 1811 => " SQLITE_CONSTRAINT_TRIGGER", 2067 => " SQLITE_CONSTRAINT_UNIQUE", 2579 => " SQLITE_CONSTRAINT_ROWID",
        266 => " SQLITE_IOERR_READ", 522 => " SQLITE_IOERR_SHORT_READ", 778 => " SQLITE_IOERR_WRITE", 1546 => " SQLITE_IOERR_TRUNCATE", 1802 => " SQLITE_IOERR_FSTAT", 1032 => " SQLITE_READONLY_DBMOVED",
        _ => match code & 0xff { 1 => " SQLITE_ERROR", 5 => " SQLITE_BUSY", 8 => " SQLITE_READONLY", 10 => " SQLITE_IOERR", 11 => " SQLITE_CORRUPT", 12 => " SQLITE_NOTFOUND", 13 => " SQLITE_FULL", 14 => " SQLITE_CANTOPEN", 15 => " SQLITE_PROTOCOL", 17 => " SQLITE_SCHEMA", 18 => " SQLITE_TOOBIG", 19 => " SQLITE_CONSTRAINT", 20 => " SQLITE_MISMATCH", 21 => " SQLITE_MISUSE", 25 => " SQLITE_RANGE", 26 => " SQLITE_NOTADB", 101 => " SQLITE_DONE", _ => "" },
    }
}
/// The exception for the last error of a connection.
fn fail(c: &Conn, what: &str) -> Trap {
    let (code, msg) = unsafe { (sqlite3_extended_errcode(c.db), path(sqlite3_errmsg(c.db))) };
    fail_code(code, &msg, what)
}
fn fail_code(code: c_int, msg: &str, what: &str) -> Trap {
    macro_rules! k { ($n:literal) => { concat!("Landroid/database/sqlite/", $n, ";") } }
    let k = match code & 0xff {
        10 => k!("SQLiteDiskIOException"), 11 | 26 => k!("SQLiteDatabaseCorruptException"), 19 => k!("SQLiteConstraintException"), 4 => k!("SQLiteAbortException"), 101 => k!("SQLiteDoneException"), 13 => k!("SQLiteFullException"), 21 => k!("SQLiteMisuseException"),
        3 => k!("SQLiteAccessPermException"), 5 => k!("SQLiteDatabaseLockedException"), 6 => k!("SQLiteTableLockedException"), 8 => k!("SQLiteReadOnlyDatabaseException"), 14 => k!("SQLiteCantOpenDatabaseException"), 18 => k!("SQLiteBlobTooBigException"), 25 => k!("SQLiteBindOrColumnIndexOutOfRangeException"),
        7 => k!("SQLiteOutOfMemoryException"), 20 => k!("SQLiteDatatypeMismatchException"), 9 => "Landroid/os/OperationCanceledException;", _ => k!("SQLiteException"),
    };
    let text = if code & 0xff == 9 { String::new() } else { format!("{msg} (code {code}{}){what}", called(code)) };
    Trap::New(k, text)
}
fn again<T>(vm: &mut Vm) -> Result<T, Trap> { let now = vm.host.now(); vm.t().wake_at = now + 5_000_000; Err(Trap::Block(Wait::Sleep)) }
/// SQLite asks whether to try once more to get a lock. Not at once: the others have to go on first, and they do so as soon as this thread
/// sleeps. When it does not ask, waiting is no use (two that wait for each other, or a snapshot that is too old).
static mut BUSY: bool = false;
unsafe extern "C" fn busy(_: *mut c_void, _: c_int) -> c_int { BUSY = true; 0 }
/// Sleep a little and come back, for at most 2.5 seconds as on a phone.
fn wait(vm: &mut Vm, c: &Conn) -> Result<(), Trap> {
    if c.cancel { return Err(fail_code(9, "", "")); }
    let t = vm.t();
    if t.nstate == 0 { t.nstate = 1; t.saved = 0; }
    t.saved += 1;
    if t.saved < 500 { return again(vm); }
    Ok(())
}
/// One step. If another connection holds the lock this green thread sleeps and tries again, and it comes back when a journal takes long to open.
fn step(vm: &mut Vm, c: &mut Conn, s: sq) -> Result<c_int, Trap> {
    unsafe { BUSY = false; SOON = false; if c.left.is_none() && sqlite3_stmt_busy(s) == 0 { fs().patience(vm.t().id); } }
    let from = if cfg!(feature = "trace") && vm.trace & T_SLOW != 0 { vm.host.now() } else { u64::MAX };
    let (mut x, left) = match c.left.take() { Some((x, f)) if x.s == s => (x, fiber::more(f)), _ => { let mut x = Box::new(Step { s, r: 0 }); let f = fiber::run(work, &mut *x as *mut Step as *mut c_void); (x, f) } };
    if let Some(f) = left { c.left = Some((x, f)); return Err(Trap::Yield); }
    let r = std::mem::take(&mut x.r);
    unsafe { fs().hasty(); if SOON && r & 0xff == 14 { SOON = false; sqlite3_reset(s); return Err(super::io::soon(vm)); } }
    if from != u64::MAX { let d = vm.host.now() - from; if d > 2_000_000 { let q = unsafe { path(sqlite3_sql(s)) }; vm.log(4, "slow", &format!("{:.1} ms {}: {}", d as f64 / 1e6, c.path, q.chars().take(200).collect::<String>())); } }
    if r & 0xff == 5 && unsafe { BUSY } { if let Err(e) = wait(vm, c) { unsafe { sqlite3_reset(s); } return Err(e); } }
    Ok(r)
}
unsafe extern "C" fn collate(_: *mut c_void, n: c_int, a: *const u8, m: c_int, b: *const u8) -> c_int {
    let (a, b) = (String::from_utf8_lossy(std::slice::from_raw_parts(a, n as usize)), String::from_utf8_lossy(std::slice::from_raw_parts(b, m as usize)));
    let k = |s: &str| s.chars().flat_map(|c| c.to_lowercase()).map(|c| match c { 'à'..='å' => 'a', 'è'..='ë' => 'e', 'ì'..='ï' => 'i', 'ò'..='ö' => 'o', 'ù'..='ü' => 'u', 'ñ' => 'n', 'ç' => 'c', c => c }).collect::<Vec<char>>();
    k(&a).cmp(&k(&b)).then_with(|| b.cmp(&a)) as c_int
}
/// `text REGEXP pattern`, which the SQLite of Android has from ICU: the whole text has to fit. The pattern is kept as long as the statement asks for the same one.
unsafe extern "C" fn regexp(c: sq, _: c_int, v: *mut sq) {
    use crate::regex::{Matcher, Regex};
    let text = |i: usize| { let p = sqlite3_value_text16(*v.add(i)); (!p.is_null()).then(|| std::slice::from_raw_parts(p, sqlite3_value_bytes16(*v.add(i)) as usize / 2).to_vec()) };
    let Some(t) = text(1) else { return };
    let mut re = sqlite3_get_auxdata(c, 0) as *const Rc<Regex>;
    let mut own = None;
    if re.is_null() {
        let Some(p) = text(0) else { return };
        match Regex::new(&p, 0) {
            Ok(r) => { let r = Rc::new(r); re = own.insert(r); }
            Err((m, _)) => { let m = CString::new(format!("ICU error: uregex_open(): {m}")).unwrap_or_default(); return sqlite3_result_error(c, m.as_ptr(), -1); }
        }
    }
    let (mut m, n) = (Matcher::new((*re).clone()), t.len());
    m.set_input(t, 0, n);
    sqlite3_result_int(c, m.run(true) as c_int);
    unsafe extern "C" fn gone(p: *mut c_void) { drop(Box::from_raw(p as *mut Rc<Regex>)); }
    if let Some(r) = own { sqlite3_set_auxdata(c, 0, Box::into_raw(Box::new(r)) as *mut c_void, Some(gone)); }
}
fn copy_row(x: &mut Win, s: sq, n: c_int, r: u32) -> bool {
    if !x.row() { return false; }
    for i in 0..n {
        let ok = unsafe { match sqlite3_column_type(s, i) {
            3 => { let p = sqlite3_column_text(s, i); let k = sqlite3_column_bytes(s, i); x.put(r, i as u32, T_STR, if k == 0 { &[] } else { std::slice::from_raw_parts(p, k as usize) }) }
            1 => x.put(r, i as u32, T_INT, &sqlite3_column_int64(s, i).to_le_bytes()),
            2 => x.put(r, i as u32, T_FLOAT, &sqlite3_column_double(s, i).to_le_bytes()),
            4 => { let p = sqlite3_column_blob(s, i); let k = sqlite3_column_bytes(s, i); x.put(r, i as u32, T_BLOB, if k == 0 { &[] } else { std::slice::from_raw_parts(p, k as usize) }) }
            _ => x.put(r, i as u32, T_NULL, &[]),
        } };
        if !ok { x.drop_row(); return false; }
    }
    true
}

pub fn register(n: &mut Nats) {
    fn number(a: A, what: &str) -> Result<(u8, &'static [u8]), Trap> { let c = cell(a)?; if c.0 == T_BLOB { return err("Landroid/database/sqlite/SQLiteException;", &format!("Unable to convert BLOB to {what}")); } Ok(c) }
    n.class("Landroid/database/CursorWindow;");
    fn mk(name: String, max: usize) -> u64 { crate::handle(Rc::new(std::cell::UnsafeCell::new(Win { name, max, used: HEAD, cols: 0, rows: 0, cells: vec![], data: vec![] }))) }
    n.n("nativeCreate", |vm, a| { let s = vm.str_get(a.r(0)); let n = a.i(1); if n < HEAD as i32 { return Err(Trap::New("Landroid/database/CursorWindowAllocationException;", format!("Could not allocate CursorWindow '{s}' of size {n} due to error {}.", if n < 0 { -38 } else { -12 }))); } Ok(mk(s, n as usize)) });
    n.n("nativeDispose", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Rc<std::cell::UnsafeCell<Win>>)); } Ok(0) });
    n.n("nativeWriteToParcel", |vm, a| { let r = unsafe { &*(a.j(0) as usize as *const Rc<std::cell::UnsafeCell<Win>>) }.clone(); let p = vm.get_field(a.r(2), "mNativePtr") as i64; crate::fw::os::parcel_put(p, Rc::new(r)); Ok(0) });
    n.n("nativeCreateFromParcel", |vm, a| { let p = vm.get_field(a.r(0), "mNativePtr") as i64; match crate::fw::os::parcel_get::<Rc<std::cell::UnsafeCell<Win>>>(p) { Some(r) => Ok(crate::handle(r)), None => err("Landroid/database/CursorWindowAllocationException;", "Could not create CursorWindow from Parcel due to error -38.") } });
    n.n("nativeGetName", |vm, a| { let s = w(a.j(0)).name.clone(); Ok(vm.str_new(&s) as u64) });
    n.n("nativeClear", |_, a| { w(a.j(0)).clear(); Ok(0) });
    n.n("nativeGetNumRows", |_, a| Ok(w(a.j(0)).rows as u64));
    n.n("nativeSetNumColumns", |_, a| { let x = w(a.j(0)); if (x.rows > 0 || x.cols > 0) && x.cols != a.u(2) { return Ok(0); } x.cols = a.u(2); Ok(1) });
    n.n("nativeAllocRow", |_, a| Ok(w(a.j(0)).row() as u64));
    n.n("nativeFreeLastRow", |_, a| { w(a.j(0)).drop_row(); Ok(0) });
    n.n("nativeGetType", |_, a| Ok(w(a.j(0)).at(a.u(2), a.u(3)).map_or(0, |c| c.0) as u64));
    n.n("nativeGetLong", |_, a| Ok(as_long(number(a, "long")?) as u64));
    n.n("nativeGetDouble", |_, a| Ok(as_double(number(a, "double")?).to_bits()));
    fn text(vm: &mut Vm, a: A) -> Result<Option<Vec<u16>>, Trap> {
        let c = cell(a)?;
        Ok(match c.0 { T_STR => Some(String::from_utf8_lossy(c.1).encode_utf16().collect()), T_INT => Some(as_long(c).to_string().encode_utf16().collect()), T_FLOAT => Some(fmt_g(as_double(c)).encode_utf16().collect()), T_BLOB => { let _ = vm; return Err(Trap::New("Landroid/database/sqlite/SQLiteException;", "Unable to convert BLOB to string".into())); } _ => None })
    }
    n.n("nativeGetString", |vm, a| Ok(match text(vm, a)? { Some(s) => vm.str_utf16(&s) as u64, None => 0 }));
    n.n("nativeCopyStringToBuffer", |vm, a| {
        let s = text(vm, a)?.unwrap_or_default();
        let b = a.r(4);
        let mut d = vm.get_field(b, "data") as Ref;
        if d == 0 || (vm.heap.len(d) as usize) < s.len() { let e = vm.k.prims[Vm::prim_index(b'C')]; let k = vm.array_of(e); d = vm.heap.new_arr(k, s.len().max(64) as u32); vm.set_field(b, "data", d as u64); }
        for (i, c) in s.iter().enumerate() { vm.heap.w16(d, 8 + i as u32 * 2, *c); }
        vm.set_field(b, "sizeCopied", s.len() as u64);
        Ok(0)
    });
    n.n("nativeGetBlob", |vm, a| { let c = cell(a)?; match c.0 { T_BLOB => Ok(vm.arr_bytes(c.1) as u64), T_STR => { let mut v = c.1.to_vec(); v.push(0); Ok(vm.arr_bytes(&v) as u64) } T_NULL => Ok(0), _ => err("Landroid/database/sqlite/SQLiteException;", "INTEGER or FLOAT data in nativeGetBlob") } });
    n.n("nativePutNull", |_, a| Ok(w(a.j(0)).put(a.u(2), a.u(3), T_NULL, &[]) as u64));
    n.n("nativePutLong", |_, a| Ok(w(a.j(0)).put(a.u(4), a.u(5), T_INT, &a.j(2).to_le_bytes()) as u64));
    n.n("nativePutDouble", |_, a| Ok(w(a.j(0)).put(a.u(4), a.u(5), T_FLOAT, &a.j(2).to_le_bytes()) as u64));
    n.n("nativePutString", |vm, a| { let s = vm.str_get(a.r(2)); Ok(w(a.j(0)).put(a.u(3), a.u(4), T_STR, s.as_bytes()) as u64) });
    n.n("nativePutBlob", |vm, a| { let s = vm.heap.bytes(a.r(2)); Ok(w(a.j(0)).put(a.u(3), a.u(4), T_BLOB, s) as u64) });

    n.class("Landroid/database/sqlite/SQLiteGlobal;");
    n.n("nativeReleaseMemory", |_, _| Ok(unsafe { sqlite3_release_memory(1 << 20) } as u64));
    n.class("Landroid/database/sqlite/SQLiteDebug;");
    n.n("nativeGetPagerStats", |_, _| Ok(0));
    n.class("Landroid/database/sqlite/SQLiteConnection;");
    n.n("nativeOpen", |vm, a| {
        // (path, flags, label, trace, profile, lookaside size, lookaside count)
        // 18, 2: it asks this function instead of the one of C
        unsafe { FILES = &mut vm.ext.files; HOST = &mut vm.host; VM = vm; sqlite3_test_control(18, 2, wall as *const c_void); }
        let p = vm.str_get(a.r(0));
        let fl = a.u(1);
        let f = if fl & 0x1000_0000 != 0 { 6 } else if fl & 1 != 0 { 1 } else { 2 };
        let mut db = std::ptr::null_mut();
        let c = CString::new(p.as_str()).unwrap_or_default();
        // nothing has happened yet when somebody else has the file in his hands: the thread comes back in a moment
        unsafe { SOON = false; (*FILES).fs.patience(vm.t().id); }
        let r = unsafe { sqlite3_open_v2(c.as_ptr(), &mut db, f, std::ptr::null()) };
        unsafe { (*FILES).fs.hasty(); if SOON { SOON = false; sqlite3_close_v2(db); return Err(super::io::soon(vm)); } }
        let x = Conn { db, path: p, open: 0, cancel: false, left: None, rows: None };
        if r != 0 { let t = fail(&x, ": Could not open database"); unsafe { sqlite3_close_v2(db); } return Err(t); }
        if f != 1 && unsafe { sqlite3_db_readonly(db, std::ptr::null()) } == 1 { let t = fail_code(8, "not an error", ": Could not open the database in read/write mode."); unsafe { sqlite3_close_v2(db); } return Err(t); }
        unsafe { sqlite3_busy_handler(db, Some(busy), std::ptr::null_mut()); sqlite3_extended_result_codes(db, 1); for n in [c"LOCALIZED", c"UNICODE", c"PHONEBOOK"] { sqlite3_create_collation(db, n.as_ptr(), 1, std::ptr::null_mut(), Some(collate)); } sqlite3_create_function_v2(db, c"regexp".as_ptr(), 2, 1 | 0x800, std::ptr::null_mut(), Some(regexp), 0, 0, 0); }
        let h = crate::handle(x);
        unsafe { sqlite3_progress_handler(db, 1000, Some(progress), h as usize as *mut c_void); }
        Ok(h)
    });
    n.n("nativeClose", |_, a| { let c = unsafe { Box::from_raw(a.j(0) as usize as *mut Conn) }; unsafe { sqlite3_close_v2(c.db); } Ok(0) });
    for k in ["nativeRegisterCustomScalarFunction", "nativeRegisterCustomAggregateFunction", "nativeRegisterLocalizedCollators"] { n.n(k, |_, _| Ok(0)); }
    n.n("nativeCancel", |_, a| { cn(a.j(0)).cancel = true; Ok(0) });
    n.n("nativeResetCancel", |_, a| { cn(a.j(0)).cancel = false; Ok(0) });
    n.n("nativeGetDbLookaside", |_, _| Ok(0));
    n.n("nativePrepareStatement", |vm, a| {
        let c = cn(a.j(0));
        let s = vm.str_to16(a.r(2));
        let mut o = std::ptr::null_mut();
        let r = unsafe { BUSY = false; sqlite3_prepare16_v2(c.db, s.as_ptr(), s.len() as c_int * 2, &mut o, std::ptr::null_mut()) };
        if r != 0 {
            // the schema cannot be checked while somebody else is writing: look again when he is done
            let p = norm(&c.path);
            let l = *lk(ident(fs().stat(&p, true), &p));
            // (this connection itself may be the one that writes: then its statement is wrong, and nobody has to wait for that)
            let mut me: usize = 0;
            unsafe { sqlite3_file_control(c.db, std::ptr::null(), 7, &mut me as *mut usize as *mut c_void); }
            let other = |x: usize| x != 0 && x != me;
            if other(l.pending) || other(l.exclusive) || r & 0xff == 5 && unsafe { BUSY } { wait(vm, c)?; }
            return Err(fail(c, &format!(": , while compiling: {}", String::from_utf16_lossy(&s))));
        }
        c.open += 1;
        Ok(o as usize as u64)
    });
    n.n("nativeFinalizeStatement", |_, a| { cn(a.j(0)).open -= 1; unsafe { sqlite3_finalize(st(a)); } Ok(0) });
    n.n("nativeGetParameterCount", |_, a| Ok(unsafe { sqlite3_bind_parameter_count(st(a)) } as u64));
    n.n("nativeIsReadOnly", |_, a| Ok((unsafe { sqlite3_stmt_readonly(st(a)) } != 0) as u64));
    n.n("nativeGetColumnCount", |_, a| Ok(unsafe { sqlite3_column_count(st(a)) } as u64));
    n.n("nativeGetColumnName", |vm, a| { let p = unsafe { sqlite3_column_name16(st(a), a.i(4)) }; if p.is_null() { return Ok(0); } let mut k = 0; unsafe { while *p.add(k) != 0 { k += 1; } } let s = unsafe { std::slice::from_raw_parts(p, k) }.to_vec(); Ok(vm.str_utf16(&s) as u64) });
    n.n("nativeBindNull", |_, a| { if unsafe { sqlite3_bind_null(st(a), a.i(4)) } != 0 { return Err(fail(cn(a.j(0)), "")); } Ok(0) });
    n.n("nativeBindLong", |_, a| { if unsafe { sqlite3_bind_int64(st(a), a.i(4), a.j(5)) } != 0 { return Err(fail(cn(a.j(0)), "")); } Ok(0) });
    n.n("nativeBindDouble", |_, a| { if unsafe { sqlite3_bind_double(st(a), a.i(4), f64::from_bits(a.j(5) as u64)) } != 0 { return Err(fail(cn(a.j(0)), "")); } Ok(0) });
    n.n("nativeBindString", |vm, a| { let s = vm.str_to16(a.r(5)); if unsafe { sqlite3_bind_text16(st(a), a.i(4), if s.is_empty() { [0u16].as_ptr() } else { s.as_ptr() }, s.len() as c_int * 2, -1) } != 0 { return Err(fail(cn(a.j(0)), "")); } Ok(0) });
    n.n("nativeBindBlob", |vm, a| { let s = vm.heap.bytes(a.r(5)); if unsafe { sqlite3_bind_blob(st(a), a.i(4), s.as_ptr(), s.len() as c_int, -1) } != 0 { return Err(fail(cn(a.j(0)), "")); } Ok(0) });
    n.n("nativeResetStatementAndClearBindings", |_, a| { let r = unsafe { let r = sqlite3_reset(st(a)); if r == 0 { sqlite3_clear_bindings(st(a)) } else { sqlite3_clear_bindings(st(a)); 0 } }; if r != 0 { return Err(fail(cn(a.j(0)), "")); } Ok(0) });
    fn run(vm: &mut Vm, a: A) -> Result<(), Trap> { turn(vm); let r = step(vm, cn(a.j(0)), st(a))?; if r == 100 { return Err(Trap::New("Landroid/database/sqlite/SQLiteException;", "Queries can be performed using SQLiteDatabase query or rawQuery methods only.".into())); } if r != 101 { return Err(fail(cn(a.j(0)), "")); } Ok(()) }
    fn one(vm: &mut Vm, a: A) -> Result<sq, Trap> { turn(vm); let r = step(vm, cn(a.j(0)), st(a))?; if r != 100 { if r == 101 { return Err(fail_code(101, "unknown error", "")); } return Err(fail(cn(a.j(0)), "")); } Ok(st(a)) }
    n.n("nativeExecute", |vm, a| { run(vm, a)?; Ok(0) });
    n.n("nativeExecuteForChangedRowCount", |vm, a| { run(vm, a)?; Ok(unsafe { sqlite3_changes(cn(a.j(0)).db) } as u64) });
    n.n("nativeExecuteForLastInsertedRowId", |vm, a| { run(vm, a)?; let d = cn(a.j(0)).db; Ok(unsafe { if sqlite3_changes(d) > 0 { sqlite3_last_insert_rowid(d) as u64 } else { u64::MAX } }) });
    n.n("nativeExecuteForLong", |vm, a| { let s = one(vm, a)?; Ok(unsafe { if sqlite3_column_count(s) >= 1 { sqlite3_column_int64(s, 0) as u64 } else { u64::MAX } }) });
    n.n("nativeExecuteForString", |vm, a| { let s = one(vm, a)?; unsafe { let p = sqlite3_column_text(s, 0); if p.is_null() { return Ok(0); } let t = String::from_utf8_lossy(std::slice::from_raw_parts(p, sqlite3_column_bytes(s, 0) as usize)).into_owned(); Ok(vm.str_new(&t) as u64) } });
    n.n("nativeExecuteForBlobFileDescriptor", |vm, a| {
        let s = one(vm, a)?;
        let b = unsafe { let p = sqlite3_column_blob(s, 0); if p.is_null() { return Ok(-1i32 as u32 as u64); } std::slice::from_raw_parts(p, sqlite3_column_bytes(s, 0) as usize) };
        match super::io::filled(vm, b) { Ok(fd) => Ok(fd as u32 as u64), Err(_) => err("Ljava/io/IOException;", "no memory for the blob") }
    });
    n.n("nativeExecuteForCursorWindow", |vm, a| {
        let (s, x) = (st(a), w(a.j(4)));
        let (mut start, need, all) = (a.i(6), a.i(7), a.z(8));
        let nc = unsafe { sqlite3_column_count(s) };
        turn(vm);
        let c = cn(a.j(0));
        let (mut total, mut added, mut full);
        match c.rows.take() { Some(r) => (start, total, added, full) = r, None => { x.clear(); x.cols = nc as u32; (total, added, full) = (0, 0, false); } }
        while !full || all {
            // many rows that are quick, one by one
            if total & 255 == 255 && vm.host.now() >= unsafe { END } && c.left.is_none() { if c.cancel { unsafe { sqlite3_reset(s); } return Err(fail_code(9, "", "")); } c.rows = Some((start, total, added, full)); return Err(Trap::Yield); }
            let r = match step(vm, c, s) { Err(Trap::Yield) => { c.rows = Some((start, total, added, full)); return Err(Trap::Yield); } r => r? };
            match r & 0xff {
                100 => {
                    total += 1;
                    if start >= total || full { continue; }
                    let mut ok = copy_row(x, s, nc, added as u32);
                    if !ok && added != 0 && start + added <= need {
                        // the row that was asked for is further on: start again from here
                        x.clear();
                        x.cols = nc as u32;
                        start += added;
                        added = 0;
                        ok = copy_row(x, s, nc, 0);
                    }
                    if ok { added += 1; } else { full = true; }
                }
                101 => break,
                _ => { let t = fail(c, ""); unsafe { sqlite3_reset(s); } return Err(t); }
            }
        }
        unsafe { sqlite3_reset(s); }
        if total > 0 && added == 0 && start < total { return Err(Trap::New("Landroid/database/sqlite/SQLiteBlobTooBigException;", format!("Row too big to fit into CursorWindow requiredPos={need}, totalRows={total}"))); }
        Ok((start as u64) << 32 | total as u32 as u64)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A disk on which a virus scanner has every file for a moment: whoever could come back is told to do so.
    struct Scanned { of: MemFs, who: Option<u32> }
    impl Fs for Scanned {
        fn patience(&mut self, who: u32) { self.who = Some(who); }
        fn hasty(&mut self) { self.who = None; }
        fn open(&mut self, p: &str, f: i32, m: u32) -> Result<u32, i32> { if self.who.take().is_some() { return Err(crate::vfs::SOON); } self.of.open(p, f, m) }
        fn close(&mut self, h: u32) { self.of.close(h) }
        fn read(&mut self, h: u32, o: u64, b: &mut [u8]) -> Result<usize, i32> { self.of.read(h, o, b) }
        fn write(&mut self, h: u32, o: u64, b: &[u8]) -> Result<usize, i32> { self.of.write(h, o, b) }
        fn fstat(&mut self, h: u32) -> Result<Stat, i32> { self.of.fstat(h) }
        fn stat(&mut self, p: &str, f: bool) -> Result<Stat, i32> { self.of.stat(p, f) }
        fn truncate(&mut self, h: u32, n: u64) -> Result<(), i32> { self.of.truncate(h, n) }
        fn list(&mut self, p: &str) -> Result<Vec<String>, i32> { self.of.list(p) }
        fn mkdir(&mut self, p: &str) -> Result<(), i32> { self.of.mkdir(p) }
        fn remove(&mut self, p: &str, d: Option<bool>) -> Result<(), i32> { if self.who.take().is_some() { return Err(crate::vfs::SOON); } self.of.remove(p, d) }
        fn rename(&mut self, a: &str, b: &str) -> Result<(), i32> { self.of.rename(a, b) }
        fn map(&mut self, h: u32, o: u64, n: usize, w: bool, s: bool) -> Result<*mut u8, i32> { self.of.map(h, o, n, w, s) }
        fn unmap(&mut self, p: *mut u8, n: usize) { self.of.unmap(p, n) }
    }
    /// The end of a transaction deletes the journal, and that cannot be asked for again: it waits instead of failing.
    #[test]
    fn a_journal_that_somebody_looks_at() {
        let mut f = Files::new(Box::new(Scanned { of: MemFs::new(), who: None }));
        unsafe { FILES = &mut f; }
        for n in [c"/a.db-journal", c"/a.db-wal"] {
            let p = n.to_str().unwrap();
            let h = f.open(p, 2 | O_CREAT, 0o600).unwrap();
            f.close(h).unwrap();
            f.fs.patience(1);
            assert_eq!(unsafe { x_delete(std::ptr::null_mut(), n.as_ptr(), 0) }, 0, "{p}");
            assert!(f.fs.stat(p, true).is_err());
        }
        unsafe { FILES = std::ptr::null_mut(); }
    }
}
