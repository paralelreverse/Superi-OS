//! The driver of the graphics card runs in this process, and nobody knows it beforehand. If it takes the program down with it,
//! that must not happen at every start: a small file says that it is at work, and goes when the program ends as it should.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tinydroid_core::tr;
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);
/// How often it went wrong, and whether a run is under way
fn state(f: &Path) -> (u32, bool) { let s = crate::disk::text(f).unwrap_or_default(); let mut w = s.split_whitespace(); (w.next().and_then(|n| n.parse().ok()).unwrap_or(0), w.next() == Some("run")) }
/// Which app this is about
pub fn of(data: &str, app: &str) { let k: String = app.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '-' }).collect(); *FILE.lock().unwrap() = Some(Path::new(data).join("data/system/gl").join(k.trim_matches('-'))); }
/// The driver is about to come in. `sure`: somebody wants it whatever happened
pub fn begin(sure: bool) -> Result<(), String> {
    let g = FILE.lock().unwrap();
    let Some(f) = g.as_ref() else { return Ok(()) };
    let (mut n, run) = state(f);
    if run { n += 1; }
    if sure { n = 0; }
    // once may be chance (the program was killed, the power went): the next time without it, and then once more with it
    let no = run && !sure || n > 1;
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let _ = std::fs::write(f, format!("{n} {}\n", if no { "rest" } else { "run" }));
    #[cfg(windows)]
    if !no { at(f); }
    if no { Err(format!("Tinydroid ended while the card was at work the last time!{}", tr!("The graphics card isn't used this time, because ProtOS stopped unexpectedly last time."))) } else { Ok(()) }
}
/// Where the file is, for somebody who may not use the heap any more
#[cfg(windows)]
static mut AT: [u16; 1024] = [0; 1024];
#[cfg(windows)]
#[allow(static_mut_refs)]
fn at(f: &Path) { let v = crate::os::fs::long(&f.to_string_lossy()); unsafe { if v.len() <= AT.len() { AT[..v.len()].copy_from_slice(&v); } } }
/// The program ends for a reason that has nothing to do with the driver: that does not count against it.
#[cfg(windows)]
#[allow(static_mut_refs)]
pub fn pardon() { unsafe { if AT[0] != 0 { crate::os::api::DeleteFileW(AT.as_ptr()); } } }
/// Has it always gone well with this app?
#[allow(dead_code)]
pub fn trusted() -> bool { FILE.lock().unwrap().as_ref().map_or(true, |f| state(f) == (0, false)) }
/// This process ends as it should.
pub fn end() { if let Some(f) = FILE.lock().unwrap().as_ref() { if state(f).1 { let _ = std::fs::remove_file(f); } } }

#[cfg(test)]
mod test {
    #[test]
    fn ends() {
        let d = std::env::temp_dir().join(format!("tinydroid-card-{}", std::process::id()));
        super::of(d.to_str().unwrap(), "/data/app/a.b.apk");
        // all is well
        for _ in 0..3 { assert!(super::begin(false).is_ok()); super::end(); }
        // the program falls: one run without, one with it, and when it falls again none any more
        assert!(super::begin(false).is_ok());
        assert!(super::begin(false).is_err()); super::end();
        assert!(super::begin(false).is_ok());
        for _ in 0..3 { assert!(super::begin(false).is_err()); super::end(); }
        // unless somebody insists
        assert!(super::begin(true).is_ok()); super::end(); assert!(super::begin(false).is_ok()); super::end();
        // once by chance, then all is well again
        assert!(super::begin(false).is_ok()); assert!(super::begin(false).is_err()); super::end();
        for _ in 0..3 { assert!(super::begin(false).is_ok()); super::end(); }
        let _ = std::fs::remove_dir_all(d);
    }
}
