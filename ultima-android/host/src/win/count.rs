//! Pages of our own program file and of the libraries of Windows. Most of them are needed once, while everything starts, but they stay in the working set
//! until somebody says that they may go: 19 of the 27 MB of the home screen. Those that go are not lost. Windows keeps them as long as it has room, the libraries
//! for other programs anyway, and one that is touched again is back within a microsecond.
//! All of that is done by the watchdog's thread, a page at a time, so it uses nothing of the program's heap (`super::quiet`).
use super::api::*;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Pages there when somebody looked last: of our program, of all the libraries
static SEEN: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
/// What is not needed at this moment is to go: 1 when there is an occasion, 2 soon, because nobody waits for anything
static WANT: AtomicUsize = AtomicUsize::new(0);
pub fn want(soon: bool) { WANT.fetch_max(1 + soon as usize, Relaxed); }

/// Every half a second, `turn` counts them
pub fn turn(turn: u32) {
    static LAST: AtomicUsize = AtomicUsize::new(0);
    let (w, last) = (WANT.load(Relaxed), LAST.load(Relaxed));
    let since = turn as usize - last;
    // the first time is worth the most: nobody starts a second time
    let drop = w == 2 && since >= if last == 0 { 6 } else { 20 } || w == 1 && since >= 60;
    if drop { WANT.store(0, Relaxed); LAST.store(turn as usize, Relaxed); }
    // the first line about memory comes after ten seconds, and then one every half a minute at most
    if drop || turn == 18 || turn % 58 == 0 { look(drop); }
}
fn look(drop: bool) {
    let (mut l, mut need, mut n) = ([0 as H; 512], 0, [0usize; 2]);
    unsafe {
        if K32EnumProcessModules(GetCurrentProcess(), l.as_mut_ptr(), std::mem::size_of_val(&l) as u32, &mut need) == 0 { return; }
        let own = GetModuleHandleW(std::ptr::null());
        for &m in &l[..(need as usize / 8).min(l.len())] {
            // (somebody may have unloaded it meanwhile: then this says no, and there are no pages)
            let mut i = Module::default();
            if K32GetModuleInformation(GetCurrentProcess(), m, &mut i, std::mem::size_of::<Module>() as u32) == 0 { continue; }
            let (mut p, end) = (i.base, i.base + i.size as usize);
            let mut v = [[0usize; 2]; 256];
            while p < end {
                let c = ((end - p) / 4096).min(v.len());
                if c == 0 { break; }
                for (j, x) in v[..c].iter_mut().enumerate() { *x = [p + j * 4096, 0]; }
                if K32QueryWorkingSetEx(GetCurrentProcess(), v.as_mut_ptr(), (c * 16) as u32) == 0 { break; }
                n[(m != own) as usize] += v[..c].iter().filter(|x| x[1] & 1 != 0).count();
                // Only what is still as it is in the file (bit 15: more than one program can have the page). Where something was written the page is ours alone,
                // and Windows would have to put it on the disk.
                let mut j = 0;
                while drop && j < c {
                    let k = j + v[j..c].iter().take_while(|x| x[1] & 0x8001 == 0x8001).count();
                    if k > j { super::mem::forget(p + j * 4096, (k - j) * 4096); }
                    j = k + 1;
                }
                p += c * 4096;
            }
        }
    }
    for k in 0..2 { SEEN[k].store(n[k], Relaxed); }
}
/// The last count in words; nothing before the first one
pub fn said() -> String {
    let mb = |k: usize| (SEEN[k].load(Relaxed) + 128) >> 8;
    if SEEN[0].load(Relaxed) == 0 { return String::new(); }
    format!(", from files: program {}, libraries of Windows {}", mb(0), mb(1))
}
