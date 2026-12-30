//! Who takes addresses with a name of their own, for Windows: keys of this user in the registry, there as long as an answer may come.
//! What is ours has a mark, and nothing without it is ever changed.
use super::api::*;

/// The mark
const MARK: &str = "Tinydroid";
const USER: isize = 0x8000_0001u32 as i32 as isize;
const ALL: isize = 0x8000_0000u32 as i32 as isize;
struct Reg { create: unsafe extern "system" fn(isize, *const u16, u32, usize, u32, u32, usize, *mut isize, *mut u32) -> i32, open: unsafe extern "system" fn(isize, *const u16, u32, u32, *mut isize) -> i32, set: unsafe extern "system" fn(isize, *const u16, u32, u32, *const u8, u32) -> i32, get: unsafe extern "system" fn(isize, *const u16, usize, *mut u32, *mut u8, *mut u32) -> i32, close: unsafe extern "system" fn(isize) -> i32, cut: unsafe extern "system" fn(isize, *const u16) -> i32 }
fn reg() -> Option<Reg> {
    let f = |n: &std::ffi::CStr| Some(far("advapi32.dll", n)).filter(|x| *x != 0);
    unsafe { Some(Reg { create: std::mem::transmute(f(c"RegCreateKeyExW")?), open: std::mem::transmute(f(c"RegOpenKeyExW")?), set: std::mem::transmute(f(c"RegSetValueExW")?), get: std::mem::transmute(f(c"RegQueryValueExW")?), close: std::mem::transmute(f(c"RegCloseKey")?), cut: std::mem::transmute(f(c"RegDeleteTreeW")?) }) }
}
impl Reg {
    /// Is there such a key, and does it have our mark?
    fn look(&self, root: isize, p: &str) -> Option<bool> {
        let mut k = 0;
        unsafe {
            if (self.open)(root, wide(p).as_ptr(), 0, 0x2_0019, &mut k) != 0 { return None; }
            let r = (self.get)(k, wide(MARK).as_ptr(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0;
            (self.close)(k);
            Some(r)
        }
    }
    fn put(&self, p: &str, v: &[(&str, &str)]) -> bool {
        let mut k = 0;
        unsafe {
            if (self.create)(USER, wide(p).as_ptr(), 0, 0, 0, 0x2_0006, 0, &mut k, std::ptr::null_mut()) != 0 { return false; }
            let ok = v.iter().all(|(n, s)| { let s = wide(s); (self.set)(k, wide(n).as_ptr(), 0, 1, s.as_ptr() as *const u8, s.len() as u32 * 2) == 0 });
            (self.close)(k);
            ok
        }
    }
}
/// Be the one for these names, all but those that somebody has already. Returns which.
pub fn claim(names: &[String], start: &[String]) -> Vec<String> {
    let Some(r) = reg() else { return vec![] };
    let mut l = vec![];
    for x in start { super::window::quote(&mut l, x); }
    let cmd = format!("{} --link \"%1\"", String::from_utf16_lossy(&l).replace('%', "%%"));
    names.iter().filter(|n| r.look(ALL, n) != Some(false) && { let p = format!("Software\\Classes\\{n}"); r.put(&p, &[(MARK, "1"), ("", &format!("URL:{n}")), ("URL Protocol", "")]) && r.put(&format!("{p}\\shell\\open\\command"), &[("", &cmd)]) }).cloned().collect()
}
/// Is this name there, with our mark?
pub fn ours(n: &str) -> bool { reg().is_some_and(|r| r.look(USER, &format!("Software\\Classes\\{n}")) == Some(true)) }
pub fn release(names: &[String]) { if let Some(r) = reg() { for n in names { let p = format!("Software\\Classes\\{n}"); if r.look(USER, &p) == Some(true) { unsafe { (r.cut)(USER, wide(&p).as_ptr()); } } } } }
/// It comes as a message to the window.
pub fn listen(_data: &str) {}
pub fn come() -> Option<String> { None }
pub fn send(data: &str, u: &str) -> bool { super::one::tell(super::one::LINK, &format!("{data}\n{u}")) }
