// Parts follow ICU (Unicode License), see NOTICE
//! ICU's data file, and what lies in it for the languages: trees of names, read in place. Two files have them: the first
//! has what every device needs, the other one the languages of the world (tools/mkimage.py). Only pages that somebody asks for are read.
use crate::vm::Vm;

pub fn w16(d: &[u8], o: usize) -> Option<u32> { crate::mem::at(d, o, 2); Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as u32) }
pub fn w32(d: &[u8], o: usize) -> Option<u32> { crate::mem::at(d, o, 4); Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) }
/// Names are short.
fn cstr(d: &[u8], o: usize) -> Option<&[u8]> { let d = d.get(o..)?; let d = &d[..d.len().min(200)]; crate::mem::all(d); Some(&d[..d.iter().position(|c| *c == 0)?]) }
/// A piece of the data file by its name, such as "region/en.res"
pub fn item(d: &'static [u8], name: &str) -> Option<&'static [u8]> {
    let h = w16(d, 0)? as usize;
    let n = w32(d, h)? as usize;
    let at = |i: usize| -> Option<(&[u8], usize)> { let s = cstr(d, h + w32(d, h + 4 + i * 8)? as usize)?; Some((s.splitn(2, |c| *c == b'/').nth(1)?, h + w32(d, h + 8 + i * 8)? as usize)) };
    let (mut a, mut b) = (0, n);
    while a < b { let m = (a + b) / 2; let (s, o) = at(m)?; match s.cmp(name.as_bytes()) { std::cmp::Ordering::Equal => return d.get(o..), std::cmp::Ordering::Less => a = m + 1, _ => b = m } }
    None
}
/// The files. The second one may be missing in an image: then every language but English and Indonesian is English.
#[derive(Clone, Copy)]
pub struct Data { first: &'static [u8], world: Option<&'static [u8]> }
/// ICU's first data file
pub fn icu(vm: &mut Vm) -> Option<&'static [u8]> {
    thread_local! { static DAT: std::cell::Cell<Option<&'static [u8]>> = const { std::cell::Cell::new(None) }; }
    if DAT.get().is_none() { DAT.set(vm.ext.files.map_file("/apex/com.android.i18n/etc/icu/icudt66l.dat")); }
    DAT.get()
}
/// Both of them
pub fn data(vm: &mut Vm) -> Option<Data> {
    thread_local! { static WORLD: std::cell::Cell<Option<Option<&'static [u8]>>> = const { std::cell::Cell::new(None) }; }
    let first = icu(vm)?;
    if WORLD.get().is_none() { WORLD.set(Some(vm.ext.files.map_file("/apex/com.android.i18n/etc/icu/world66l.dat"))); }
    Some(Data { first, world: WORLD.get().flatten() })
}
impl Data {
    pub fn of(first: &'static [u8], world: Option<&'static [u8]>) -> Data { Data { first, world } }
    pub fn whole(&self) -> bool { self.world.is_some() }
    pub fn item(&self, name: &str) -> Option<&'static [u8]> { item(self.first, name).or_else(|| item(self.world?, name)) }
}

/// `d` from its first word on; `keys`: where its own keys end; `units`: where the strings of 16 bits begin
#[derive(Clone, Copy)]
pub struct Bundle { d: &'static [u8], keys: usize, units: usize, limit: u32, limit16: u32, pool: Option<(&'static [u8], usize, usize)> }
impl Bundle {
    pub fn open(dat: Data, dir: &str, name: &str) -> Option<Bundle> {
        let f = dat.item(&format!("{dir}{name}.res"))?;
        let d = f.get(w16(f, 0)? as usize..)?;
        let n = w32(d, 4)? & 255;
        let top = w32(d, 8)? as usize * 4;
        let att = if n > 5 { w32(d, 24)? } else { 0 };
        let mut b = Bundle { d, keys: if top > 4 + n as usize * 4 { top } else { 0 }, units: top, limit: w32(d, 4)? >> 8 | (att & 0xf000) << 12, limit16: att >> 16, pool: None };
        if att & 4 != 0 && name != "pool" { let p = Bundle::open(dat, dir, "pool")?; b.pool = Some((p.d, 4 + (w32(p.d, 4)? & 255) as usize * 4, p.units)); }
        Some(b)
    }
    fn key(&self, o: u32, wide: bool) -> Option<&[u8]> {
        if wide { return if o & 1 << 31 == 0 { cstr(self.d, o as usize) } else { let p = self.pool?; cstr(p.0, p.1 + (o & 0x7fff_ffff) as usize) }; }
        if (o as usize) < self.keys { cstr(self.d, o as usize) } else { let p = self.pool?; cstr(p.0, p.1 + o as usize - self.keys) }
    }
    pub fn root(&self) -> u32 { w32(self.d, 0).unwrap_or(0) }
    /// What a short number in a list of short ones stands for
    fn short(&self, v: u32) -> u32 { 6 << 28 | if v < self.limit16 { v } else { v - self.limit16 + self.limit } }
    /// The entry of a table
    pub fn get(&self, r: u32, k: &str) -> Option<u32> {
        let o = (r & 0xfff_ffff) as usize;
        let find = |n: usize, key: &dyn Fn(usize) -> Option<u32>, wide: bool| -> Option<usize> { let (mut a, mut b) = (0, n); while a < b { let m = (a + b) / 2; match self.key(key(m)?, wide)?.cmp(k.as_bytes()) { std::cmp::Ordering::Equal => return Some(m), std::cmp::Ordering::Less => a = m + 1, _ => b = m } } None };
        match r >> 28 {
            2 if o != 0 => { let p = o * 4; let n = w16(self.d, p)? as usize; let i = find(n, &|i| w16(self.d, p + 2 + i * 2), false)?; w32(self.d, p + (1 + n + (!n & 1)) * 2 + i * 4) }
            4 if o != 0 => { let p = o * 4; let n = w32(self.d, p)? as usize; let i = find(n, &|i| w32(self.d, p + 4 + i * 4), true)?; w32(self.d, p + 4 + (n + i) * 4) }
            5 => { let p = self.units + o * 2; let n = w16(self.d, p)? as usize; let i = find(n, &|i| w16(self.d, p + 2 + i * 2), false)?; Some(self.short(w16(self.d, p + 2 + (n + i) * 2)?)) }
            _ => None,
        }
    }
    /// How many entries a table or a list has
    pub fn len(&self, r: u32) -> usize {
        let o = (r & 0xfff_ffff) as usize;
        match r >> 28 { 2 if o != 0 => w16(self.d, o * 4), 4 | 8 if o != 0 => w32(self.d, o * 4), 5 | 9 => w16(self.d, self.units + o * 2), 14 => w32(self.d, o * 4), _ => None }.unwrap_or(0) as usize
    }
    /// The entry of a list, or of a table by its place
    pub fn nth(&self, r: u32, i: usize) -> Option<u32> {
        let (o, n) = ((r & 0xfff_ffff) as usize, self.len(r));
        if i >= n { return None; }
        match r >> 28 { 2 => w32(self.d, o * 4 + (1 + n + (!n & 1)) * 2 + i * 4), 4 => w32(self.d, o * 4 + 4 + (n + i) * 4), 8 => w32(self.d, o * 4 + 4 + i * 4), 5 => Some(self.short(w16(self.d, self.units + o * 2 + 2 + (n + i) * 2)?)), 9 => Some(self.short(w16(self.d, self.units + o * 2 + 2 + i * 2)?)), _ => None }
    }
    /// The name of an entry of a table by its place
    pub fn name(&self, r: u32, i: usize) -> Option<&str> {
        let o = (r & 0xfff_ffff) as usize;
        let k = match r >> 28 { 2 => self.key(w16(self.d, o * 4 + 2 + i * 2)?, false), 4 => self.key(w32(self.d, o * 4 + 4 + i * 4)?, true), 5 => self.key(w16(self.d, self.units + o * 2 + 2 + i * 2)?, false), _ => None }?;
        std::str::from_utf8(k).ok()
    }
    pub fn int(&self, r: u32) -> Option<i32> { if r >> 28 == 7 { Some((r << 4) as i32 >> 4) } else { None } }
    /// A number out of a list of them
    pub fn int_at(&self, r: u32, i: usize) -> Option<i32> { if r >> 28 == 14 && i < self.len(r) { Some(w32(self.d, (r & 0xfff_ffff) as usize * 4 + 4 + i * 4)? as i32) } else { None } }
    pub fn text(&self, r: u32) -> Option<String> {
        let o = r & 0xfff_ffff;
        let units = |d: &[u8], p: usize, n: usize| -> Option<String> { Some(String::from_utf16_lossy(&(0..n).map(|i| w16(d, p + i * 2).map(|x| x as u16)).collect::<Option<Vec<u16>>>()?)) };
        match r >> 28 {
            0 if o == 0 => Some(String::new()),
            0 | 3 => { let p = o as usize * 4; units(self.d, p + 4, w32(self.d, p)? as usize) }
            6 => {
                let (d, p) = if o < self.limit { let p = self.pool?; (p.0, p.2 + o as usize * 2) } else { (self.d, self.units + (o - self.limit) as usize * 2) };
                // the length comes first, unless the text ends with a zero
                let f = w16(d, p)?;
                match f { 0xdc00..=0xdfee => units(d, p + 2, (f & 0x3ff) as usize), 0xdfef..=0xdffe => units(d, p + 4, ((f - 0xdfef) << 16 | w16(d, p + 2)?) as usize), 0xdfff => units(d, p + 6, (w16(d, p + 2)? << 16 | w16(d, p + 4)?) as usize), _ => { let mut n = 0; while w16(d, p + n * 2)? != 0 { n += 1; } units(d, p, n) } }
            }
            _ => None,
        }
    }
}

/// Something in a bundle
#[derive(Clone, Copy)]
pub struct Node { pub b: Bundle, pub r: u32 }
impl Node {
    pub fn text(&self) -> Option<String> { self.b.text(self.r) }
    pub fn len(&self) -> usize { self.b.len(self.r) }
    pub fn nth(&self, i: usize) -> Option<Node> { Some(Node { b: self.b, r: self.b.nth(self.r, i)? }) }
    pub fn get(&self, k: &str) -> Option<Node> { Some(Node { b: self.b, r: self.b.get(self.r, k)? }) }
    pub fn name(&self, i: usize) -> Option<&str> { self.b.name(self.r, i) }
    /// A text, or the first one of a list
    pub fn first(&self) -> Option<String> { if self.len() > 0 { self.nth(0)?.text() } else { self.text() } }
    pub fn texts(&self) -> Vec<String> { (0..self.len()).map(|i| self.nth(i).and_then(|x| x.text()).unwrap_or_default()).collect() }
}
/// The bundles of a language in one folder, the one that knows most first, the root of all last
pub struct Chain { all: Vec<Bundle>, /* how many of them come from the language that was asked for; 0: it is not known here */ pub known: usize }
impl Chain {
    /// `name`: such as zh_Hant_TW; `other`: the language of the device, for one that nobody knows
    pub fn open(d: Data, dir: &str, name: &str, other: &str) -> Chain {
        let mut c = Chain { all: vec![], known: 0 };
        c.add(d, dir, name);
        c.known = c.all.len();
        if c.known == 0 && name != "root" && !name.is_empty() { c.add(d, dir, other); if c.all.is_empty() && !d.whole() { c.add(d, dir, "en"); } }
        c.all.extend(Bundle::open(d, dir, "root"));
        c
    }
    fn add(&mut self, d: Data, dir: &str, name: &str) {
        let mut n = name.to_string();
        while !n.is_empty() && n != "root" && self.all.len() < 8 {
            let mut up = n.rsplit_once('_').map_or(String::new(), |x| x.0.trim_end_matches('_').to_string());
            if let Some(b) = Bundle::open(d, dir, &n) {
                let t = |k: &str| b.get(b.root(), k).and_then(|r| b.text(r));
                if let Some(a) = t("%%ALIAS") { n = a; continue; }
                if let Some(p) = t("%%Parent") { up = p; }
                self.all.push(b);
            }
            n = up;
        }
    }
    /// What lies at `path`: in the first bundle that has it. A bundle may say that it lies elsewhere, that is asked for in the language again.
    pub fn find(&self, path: &str) -> Option<Node> { self.all.iter().find_map(|b| self.walk(*b, path, 0)) }
    pub fn text(&self, path: &str) -> Option<String> { self.find(path)?.text() }
    /// The same without the root of all
    pub fn own(&self, path: &str) -> Option<String> { self.all[..self.all.len().max(1) - 1].iter().find_map(|b| self.walk(*b, path, 0))?.text() }
    /// The same, but only the first bundle that has the beginning of the path is asked
    pub fn here(&self, path: &str) -> Option<Node> { let top = path.split('/').next()?; self.walk(*self.all.iter().find(|b| b.get(b.root(), top).is_some())?, path, 0) }
    fn walk(&self, b: Bundle, path: &str, deep: u32) -> Option<Node> {
        let mut r = b.root();
        let mut rest = path;
        loop {
            if r >> 28 == 3 {
                let to = Self::elsewhere(&b, r, rest)?;
                return if deep > 8 { None } else { self.all.iter().find_map(|b| self.walk(*b, &to, deep + 1)) };
            }
            if rest.is_empty() { return Some(Node { b, r }); }
            let (k, more) = rest.split_once('/').unwrap_or((rest, ""));
            r = match b.get(r, k) { Some(x) => x, None if matches!(r >> 28, 8 | 9) => b.nth(r, k.parse().ok()?)?, None => return None };
            rest = more;
        }
    }
    fn elsewhere(b: &Bundle, r: u32, rest: &str) -> Option<String> { let a = b.text(r)?; let a = a.strip_prefix("/LOCALE/")?; Some(if rest.is_empty() { a.to_string() } else { format!("{a}/{rest}") }) }
    /// The tables at `path` in all bundles, and whether it is the one of the root
    pub fn all(&self, path: &str) -> Vec<(Node, bool)> { let mut v = vec![]; self.gather(0, path, &mut v, 0); v }
    fn gather(&self, from: usize, path: &str, v: &mut Vec<(Node, bool)>, deep: u32) {
        for (i, b) in self.all.iter().enumerate().skip(from) {
            let (mut r, mut rest) = (b.root(), path);
            loop {
                // (once something was found, a parent that says where the rest lies means its own language)
                if r >> 28 == 3 { if let Some(to) = Self::elsewhere(b, r, rest).filter(|_| deep < 8) { self.gather(if v.is_empty() { from } else { i }, &to, v, deep + 1); } return; }
                if rest.is_empty() { v.push((Node { b: *b, r }, i + 1 == self.all.len())); break; }
                let (k, more) = rest.split_once('/').unwrap_or((rest, ""));
                let Some(x) = b.get(r, k) else { break };
                (r, rest) = (x, more);
            }
        }
    }
}
/// A bundle that has nothing to do with a language
pub fn plain(d: Data, name: &str) -> Option<Node> { let (dir, n) = name.rsplit_once('/').map_or(("", name), |x| (&name[..x.0.len() + 1], x.1)); let b = Bundle::open(d, dir, n)?; Some(Node { b, r: b.root() }) }
#[cfg(test)]
mod tests {
    use super::*;
    /// Needs a system image: TINYDROID_SYS=<image>
    #[test]
    fn bundles() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        let of = |n: &str| -> &'static [u8] { Box::leak(std::fs::read(format!("{p}/apex/com.android.i18n/etc/icu/{n}66l.dat")).unwrap().into_boxed_slice()) };
        let d = Data::of(of("icudt"), Some(of("world")));
        let say = |n: &str, dir: &str, p: &str| Chain::open(d, dir, n, "en").text(p);
        for (n, dir, p, w) in [("en", "region/", "Countries/US", "United States"), ("id_ID", "region/", "Countries/NL", "Belanda"), ("en", "lang/", "Languages/ar", "Arabic"), ("id", "lang/", "Scripts/Latn", "Latin"), ("de_AT", "region/", "Countries/US", "Vereinigte Staaten"),
            ("zh_TW", "region/", "Countries/US", "美國"), ("zh_CN", "region/", "Countries/US", "美国"), ("xx", "region/", "Countries/US", "United States"), ("de", "", "calendar/gregorian/dayNames/stand-alone/wide/1", "Montag"), ("ja", "", "calendar/gregorian/dayNames/format/short/0", "日")] { assert_eq!(say(n, dir, p).as_deref(), Some(w), "{n} {p}"); }
        assert_eq!(say("en", "region/", "Countries/??"), None);
        assert_eq!(plain(d, "supplementalData").unwrap().get("weekData").unwrap().get("DE").map(|x| (x.b.int_at(x.r, 0), x.b.int_at(x.r, 1))), Some((Some(2), Some(4))));
        // the names of a table and its entries are in the same order
        let t = plain(d, "supplementalData").unwrap().get("timeData").unwrap();
        for i in 0..t.len() { let n = t.name(i).unwrap(); assert_eq!(t.get(n).unwrap().r, t.nth(i).unwrap().r, "{n}"); }
        // an image without the second file
        let d = Data::of(of("icudt"), None);
        for (n, dir, p, w) in [("de_AT", "region/", "Countries/US", "United States"), ("de_AT", "", "calendar/gregorian/dayNames/stand-alone/wide/1", "Monday"), ("id_ID", "", "calendar/gregorian/dayNames/stand-alone/wide/1", "Senin"), ("en_DE", "", "calendar/gregorian/monthNames/format/wide/0", "January")] { assert_eq!(Chain::open(d, dir, n, "de_AT").text(p).as_deref(), Some(w), "{n} {p}"); }
    }
}
