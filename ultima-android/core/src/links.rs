//! Symbolic links that apps make. Neither the disk of a Windows computer nor the memory of a browser has them, and on Linux one that leads to a path of the device would
//! lead somewhere else on the computer. So they are kept here, as a table, and written down in a file; the storage below never hears of them. Without any, nothing is asked.
use crate::vfs::*;
use std::collections::BTreeMap;

const FILE: &str = "/data/system/links";
/// More than that in a row go round in circles.
const MOST: usize = 40;
pub const ELOOP: i32 = 40;
/// Whoever opens something with this wants no link.
pub const O_NOFOLLOW: i32 = 0o100000;

/// `size`: how much of the file is in the table already
#[derive(Default)]
pub struct Links { map: BTreeMap<String, String>, size: u64 }

/// The one name that a place has here. Like `watch::canon`, but with the name of the storage that apps are told.
fn canon(p: &str) -> String { let p = crate::watch::canon(p); match p.strip_prefix("/data/data") { Some(r) if r.is_empty() || r.starts_with('/') => format!("/data/user/0{r}"), _ => p } }

impl Links {
    /// What the file has that is not known yet: another process of this device may have made some.
    pub fn read(&mut self, fs: &mut dyn Fs) {
        let Ok(h) = fs.open(FILE, 0, 0) else { return };
        let n = fs.fstat(h).map_or(0, |s| s.size);
        if n < self.size { *self = Links::default(); }
        let mut b = vec![0; (n - self.size) as usize];
        let k = fs.read(h, self.size, &mut b).unwrap_or(0);
        fs.close(h);
        let mut lines = 0;
        // link, target; without a target there is none any more
        for l in b[..k].split_inclusive(|c| *c == b'\n').filter(|l| l.ends_with(b"\n")) {
            self.size += l.len() as u64;
            lines += 1;
            let l = String::from_utf8_lossy(&l[..l.len() - 1]);
            match l.split_once('\0') { Some((p, t)) => { self.map.insert(p.into(), t.into()); } None => { self.map.remove(&*l); } }
        }
        if lines > 1000 + 2 * self.map.len() { self.anew(fs); }
    }
    fn anew(&mut self, fs: &mut dyn Fs) {
        let all: String = self.map.iter().map(|(p, t)| format!("{p}\0{t}\n")).collect();
        let part = format!("{FILE}.new");
        let Ok(h) = fs.open(&part, O_CREAT | O_TRUNC | 1, 0o600) else { return };
        let r = fs.write(h, 0, all.as_bytes());
        fs.close(h);
        if r == Ok(all.len()) && fs.rename(&part, FILE).is_ok() { self.size = all.len() as u64; }
    }
    fn note(&mut self, fs: &mut dyn Fs, l: &str) -> Result<(), i32> {
        // what somebody else has added comes first
        self.read(fs);
        let h = fs.open(FILE, O_CREAT | 1, 0o600)?;
        let r = fs.write(h, self.size, l.as_bytes());
        fs.close(h);
        self.size += r? as u64;
        Ok(())
    }
    #[cfg(test)]
    pub fn all(&self) -> Vec<String> { self.map.keys().cloned().collect() }
    pub fn none(&self) -> bool { self.map.is_empty() }
    /// Where this path leads; `last`: also if it is a link itself.
    pub fn way(&self, p: &str, last: bool) -> Result<String, i32> {
        let mut p = canon(p);
        for _ in 0..MOST {
            let next = p.match_indices('/').map(|x| x.0).skip(1).chain(last.then_some(p.len())).find_map(|i| {
                let t = self.map.get(&p[..i])?;
                Some(if t.starts_with('/') { format!("{t}{}", &p[i..]) } else { format!("{}/{t}{}", p[..i].rsplit_once('/')?.0, &p[i..]) })
            });
            match next { Some(n) => p = canon(&n), None => return Ok(p) }
        }
        Err(ELOOP)
    }
    // ---- all of these want a path that `way` has gone ----
    pub fn get(&self, p: &str) -> Option<&str> { self.map.get(p).map(|t| &t[..]) }
    fn under<'a>(&'a self, d: &str) -> impl Iterator<Item = &'a String> + 'a { let d = format!("{}/", d.trim_end_matches('/')); self.map.range(d.clone()..).map(|x| x.0).take_while(move |p| p.starts_with(&d)) }
    pub fn any_in(&self, d: &str) -> bool { self.under(d).next().is_some() }
    pub fn list(&self, d: &str) -> Vec<String> { let n = d.trim_end_matches('/').len() + 1; self.under(d).map(|p| &p[n..]).filter(|n| !n.contains('/')).map(|n| n.to_string()).collect() }
    pub fn stat(&self, p: &str) -> Option<Stat> { let t = self.map.get(p)?; Some(Stat { mode: S_LNK | 0o777, size: t.len() as u64, mtime: 0, ino: p.bytes().fold(1 << 50, |h: u64, c| h.wrapping_mul(31).wrapping_add(c as u64) & 0xffff_ffff | 1 << 50), nlink: 1 }) }
    pub fn add(&mut self, fs: &mut dyn Fs, p: &str, to: &str) -> Result<(), i32> {
        if p.contains(['\0', '\n']) || to.contains(['\0', '\n']) { return Err(EINVAL); }
        self.note(fs, &format!("{p}\0{to}\n"))?;
        self.map.insert(p.into(), to.into());
        Ok(())
    }
    pub fn remove(&mut self, fs: &mut dyn Fs, p: &str) -> Result<(), i32> { self.note(fs, &format!("{p}\n"))?; self.map.remove(p); Ok(()) }
    /// A link, or a folder with links in it, has another name now; one that had this name before is gone.
    pub fn moved(&mut self, fs: &mut dyn Fs, a: &str, b: &str) -> Result<(), i32> {
        let l: Vec<String> = self.map.get_key_value(a).map(|x| x.0.clone()).into_iter().chain(self.under(a).cloned()).collect();
        let mut s = if self.map.contains_key(b) { format!("{b}\n") } else { String::new() };
        for p in &l { s += &format!("{p}\n{b}{}\0{}\n", &p[a.len()..], self.map[p]); }
        if s.is_empty() { return Ok(()); }
        self.note(fs, &s)?;
        self.map.remove(b);
        for p in l { if let Some(t) = self.map.remove(&p) { self.map.insert(format!("{b}{}", &p[a.len()..]), t); } }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links() {
        let mut m = MemFs::new();
        for d in ["/data", "/data/system", "/data/user", "/data/user/0", "/data/user/0/a", "/data/user/0/a/lib"] { let _ = m.mkdir(d); }
        let mut f = Named::new(Box::new(m));
        let put = |f: &mut Named, p: &str, s: &str| { let h = f.open(p, O_CREAT | 1, 0o600).unwrap(); f.write(h, 0, s.as_bytes()).unwrap(); f.close(h); };
        let get = |f: &mut Named, p: &str| -> Result<String, i32> { let h = f.open(p, 0, 0)?; let mut b = [0; 99]; let n = f.read(h, 0, &mut b)?; f.close(h); Ok(String::from_utf8_lossy(&b[..n]).into_owned()) };
        put(&mut f, "/data/data/a/lib/libz.so.1.3", "zlib");
        assert_eq!(f.symlink("libz.so.1.3", "/data/user/0/a/lib/libz.so.1"), Ok(()));
        assert_eq!(f.symlink("libz.so.1", "/data/user/0/a/lib/libz.so"), Ok(()));
        assert_eq!(f.symlink("x", "/data/user/0/a/lib/libz.so"), Err(EEXIST));
        assert_eq!(f.symlink("/data/user/0/a/lib", "/data/user/0/a/usr"), Ok(()));
        assert_eq!(f.symlink("x", "/data/user/0/none/x"), Err(ENOENT));
        // through both of them, through the folder, and by the other name of the storage
        for p in ["/data/user/0/a/lib/libz.so", "/data/user/0/a/usr/libz.so", "/data/data/a/usr/../usr/libz.so.1.3"] { assert_eq!(get(&mut f, p).as_deref(), Ok("zlib"), "{p}"); }
        assert_eq!(f.readlink("/data/data/a/usr/libz.so").as_deref(), Ok("libz.so.1"));
        assert_eq!(f.readlink("/data/data/a/lib/libz.so.1.3"), Err(EINVAL));
        assert_eq!(f.stat("/data/user/0/a/usr", true).unwrap().mode & 0o170000, S_DIR);
        assert_eq!(f.stat("/data/user/0/a/usr", false).unwrap().mode & 0o170000, S_LNK);
        assert_eq!(f.open("/data/user/0/a/lib/libz.so", O_NOFOLLOW, 0), Err(ELOOP));
        assert_eq!(f.open("/data/user/0/a/lib/libz.so", O_CREAT | O_EXCL | 1, 0), Err(EEXIST));
        let mut l = f.list("/data/user/0/a/usr").unwrap();
        l.sort();
        assert_eq!(l, ["libz.so", "libz.so.1", "libz.so.1.3"]);
        // one that leads nowhere: what is written there gets that name; round in circles
        f.symlink("new", "/data/user/0/a/lib/to").unwrap();
        assert_eq!(get(&mut f, "/data/user/0/a/lib/to"), Err(ENOENT));
        put(&mut f, "/data/user/0/a/lib/to", "hello");
        assert_eq!(get(&mut f, "/data/user/0/a/lib/new").as_deref(), Ok("hello"));
        f.symlink("b", "/data/user/0/a/c").unwrap();
        f.symlink("c", "/data/user/0/a/b").unwrap();
        assert_eq!(f.stat("/data/user/0/a/b", true).err(), Some(ELOOP));
        // the folder gets another name, and what leads there by its old name leads nowhere
        f.rename("/data/user/0/a/lib", "/data/user/0/a/lib64").unwrap();
        assert_eq!(get(&mut f, "/data/user/0/a/lib64/libz.so").as_deref(), Ok("zlib"));
        assert_eq!(get(&mut f, "/data/user/0/a/usr/libz.so"), Err(ENOENT));
        // a file takes the place of a link, and a link that of a file
        f.rename("/data/user/0/a/lib64/new", "/data/user/0/a/lib64/libz.so.1").unwrap();
        assert_eq!(get(&mut f, "/data/user/0/a/lib64/libz.so").as_deref(), Ok("hello"));
        assert_eq!(f.readlink("/data/user/0/a/lib64/libz.so.1"), Err(EINVAL));
        f.rename("/data/user/0/a/lib64/to", "/data/user/0/a/lib64/libz.so.1").unwrap();
        assert_eq!(f.readlink("/data/user/0/a/lib64/libz.so.1").as_deref(), Ok("new"));
        // a folder with links is not empty; without them it is
        for n in ["libz.so.1", "libz.so.1.3"] { f.remove(&format!("/data/user/0/a/lib64/{n}"), Some(false)).unwrap(); }
        assert_eq!(f.remove("/data/user/0/a/lib64", Some(true)), Err(ENOTEMPTY));
        assert_eq!(f.remove("/data/user/0/a/lib64/libz.so", Some(true)), Err(ENOTDIR));
        f.remove("/data/user/0/a/lib64/libz.so", None).unwrap();
        f.remove("/data/user/0/a/lib64", Some(true)).unwrap();
        // the next process knows them, too
        let l = f.again();
        assert_eq!(l, ["/data/user/0/a/b", "/data/user/0/a/c", "/data/user/0/a/usr"]);
    }
}
