//! May a program use the app in front? A person at the window always may, and is never asked. A program (a script, a shell, a test) taps, types and
//! reads what is on the screen only while an app under development is in front (android:debuggable, which released apps do not have), or a page of
//! Tinydroid itself. Everything that acts for a program comes through here, and there is no option that changes the answer. There is one app in a
//! process: a question of the system that lies above an app (a permission, an installation, a choice of files) belongs to it.
use crate::dex::{rd16, rd32};
use crate::machine::Machine;
use crate::vm::Vm;

/// Our own home screen, which has the settings, too: this name in this place, and nothing else that could be there
const HOME: (&str, &str) = ("id.tinydroid.home", "/system/app/home.apk");
/// Called once, when it is known which app this process is for: its name and its file.
pub fn begin(vm: &mut Vm, pkg: &str, apk: &str) { vm.ext.fw.robot = may(vm, pkg, apk); }
/// May a program use this app, which may not be the one in front?
pub fn may(vm: &mut Vm, pkg: &str, apk: &str) -> bool { (pkg, apk) == HOME || debuggable(vm, apk) }
pub fn why(pkg: &str) -> String { format!("{pkg} is not debuggable. Tinydroid automates only apps under development.") }
/// Why not, in one line; None if it may
pub fn refused(vm: &Vm) -> Option<String> {
    let f = &vm.ext.fw;
    if f.robot { None } else if f.pkg.is_empty() { Some("the device is still starting".into()) } else { Some(why(&f.pkg)) }
}
/// The hands of a program: whoever has them was asked.
pub struct Robot<'a>(&'a mut Machine);
impl Machine { pub fn robot(&mut self) -> Result<Robot<'_>, String> { match refused(&self.vm) { None => Ok(Robot(self)), Some(e) => Err(e) } } }
impl Robot<'_> {
    pub fn touch(&mut self, action: i32, x: f32, y: f32) { self.0.touch(action, x, y) }
    pub fn key(&mut self, action: i32, code: i32) { self.0.key(action, code, 0) }
    pub fn text(&mut self, s: &str) { self.0.text(s) }
    pub fn compose(&mut self, s: &str) { self.0.compose(s) }
    /// Ask the Java side for something about the views of the app
    pub fn tell(&mut self, class: &'static str, method: &'static str, s: &str) { self.0.tell(class, method, s) }
}

/// Is this an app under development? Its manifest says so.
pub fn debuggable(vm: &mut Vm, apk: &str) -> bool { vm.ext.files.map_file(apk).and_then(manifest).is_some_and(|m| flag(&m).unwrap_or(false)) }
/// AndroidManifest.xml. The archive gets no table for this: a big app has tens of thousands of files.
fn manifest(d: &'static [u8]) -> Option<Vec<u8>> {
    let end = (0..=d.len().checked_sub(22)?).rev().take(66000).find(|e| rd32(d, *e) == 0x0605_4b50)?;
    let mut o = rd32(d, end + 16) as usize;
    for _ in 0..rd16(d, end + 10) {
        if o.checked_add(46)? > d.len() || rd32(d, o) != 0x0201_4b50 { return None; }
        let n = rd16(d, o + 28) as usize;
        if d.get(o + 46..o + 46 + n)? == b"AndroidManifest.xml" {
            let (method, small, size, l) = (rd16(d, o + 10), rd32(d, o + 20) as usize, rd32(d, o + 24) as usize, rd32(d, o + 42) as usize);
            if l.checked_add(30)? > d.len() { return None; }
            let at = l + 30 + rd16(d, l + 26) as usize + rd16(d, l + 28) as usize;
            let b = d.get(at..at.checked_add(small)?)?;
            return if method == 0 { Some(b.to_vec()) } else { crate::inflate::whole(b, size) };
        }
        o += 46 + n + rd16(d, o + 30) as usize + rd16(d, o + 32) as usize;
    }
    None
}
/// android:debuggable of <application>, in the binary form that XML has in an app. None: it is no such file. (A name for the value instead of the value itself is no yes.)
fn flag(m: &[u8]) -> Option<bool> {
    let (w16, w32) = (|o: usize| m.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize), |o: usize| m.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize));
    if w16(0)? != 3 { return None; }
    let (mut at, mut names, mut ids) = (w16(2)?, 0, (0, 0));
    // a string of the pool, as far as it has only letters
    let text = |pool: usize, i: usize| -> Option<Vec<u8>> {
        let (start, wide) = (pool + w32(pool + 20)?, w32(pool + 16)? & 0x100 == 0);
        let p = start + w32(pool + w16(pool + 2)? + i * 4)?;
        Some(if wide { (0..w16(p)?.min(64)).map(|k| w16(p + 2 + k * 2).map(|c| c.min(255) as u8)).collect::<Option<_>>()? } else { let n = *m.get(p + 1)? as usize; m.get(p + 2..p + 2 + n)?.to_vec() })
    };
    while let (Some(kind), Some(size)) = (w16(at), w32(at + 4)) {
        if size < 8 { return None; }
        match kind {
            1 => names = at,
            // which attribute of Android a name stands for
            0x180 => ids = (at + 8, (size - 8) / 4),
            0x102 if text(names, w32(at + 20)?)? == b"application" => {
                let (from, each, n) = (at + 16 + w16(at + 24)?, w16(at + 26)?, w16(at + 28)?);
                for a in (0..n).map(|i| from + i * each) { let k = w32(a + 4)?; if k < ids.1 && w32(ids.0 + k * 4)? == 0x0101_000f { return Some(*m.get(a + 15)? == 0x12 && w32(a + 16)? != 0); } }
                return Some(false);
            }
            _ => {}
        }
        at += size;
    }
    Some(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    /// <manifest><application android:label=.. android:debuggable=..>, as aapt2 writes it
    fn made(id: u32, kind: u8, v: u32) -> Vec<u8> {
        let words = ["debuggable", "application", "manifest"];
        let mut pool: Vec<u8> = vec![]; let mut at = vec![];
        for w in words { at.push(pool.len() as u32); pool.extend([w.len() as u8, w.len() as u8]); pool.extend(w.bytes()); pool.push(0); }
        while pool.len() % 4 != 0 { pool.push(0); }
        let w = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let mut m = w(&[0x1c_0001, 28 + 12 + pool.len() as u32, 3, 0, 0x100, 40, 0]); m.extend(w(&at)); m.extend(&pool);
        m.extend(w(&[0x8_0180, 12, id]));
        for (name, attrs) in [(2u32, vec![]), (1, vec![(kind, v)])] {
            m.extend(w(&[0x10_0102, 36 + 20 * attrs.len() as u32, 1, u32::MAX, u32::MAX, name, 0x14_0014, attrs.len() as u32, 0]));
            for (k, v) in attrs { m.extend(w(&[u32::MAX, 0, u32::MAX, 8 | (k as u32) << 24, v])); }
        }
        let mut all = w(&[0x8_0003, 8 + m.len() as u32]); all.extend(m); all
    }
    #[test]
    fn who_is_under_development() {
        assert_eq!(flag(&made(0x0101_000f, 0x12, u32::MAX)), Some(true));
        // false, another attribute of that name, a name for a value
        for (id, k, v) in [(0x0101_000f, 0x12, 0), (0x0101_0010, 0x12, u32::MAX), (0x0101_000f, 1, 0x7f01_0001)] { assert_eq!(flag(&made(id, k, v)), Some(false)); }
        let m = made(0x0101_000f, 0x12, u32::MAX);
        // one that is damaged is no yes, and nobody falls
        for n in 0..m.len() { assert_ne!((n < m.len() - 4).then(|| flag(&m[..n])), Some(Some(true)), "{n}"); }
        for i in 0..m.len() { let mut x = m.clone(); x[i] = 0xff; let _ = flag(&x); }
        assert_eq!(manifest(b"not an archive at all, not even nearly"), None);
    }
}
